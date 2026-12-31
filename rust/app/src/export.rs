//! Padanan `clipx/export.py` (diimpor asli sebagai `export_settings`):
//! validasi setting export bersama API/renderer/estimate, fps sumber,
//! argumen encoding ffmpeg. Nilai JSON dipertahankan tipenya (int vs
//! float) supaya format `f"{bitrate}M"` asli sama persis.

use std::ffi::OsString;
use std::path::{Component, Path};

use serde_json::{json, Value};

use crate::config::{self, Error, Result};
use crate::gpu;
use crate::media;

fn pairs(container: &str) -> Option<&'static [&'static str]> {
    match container {
        "mp4" => Some(&["h264", "h265"]),
        "webm" => Some(&["vp9"]),
        "mkv" => Some(&["h264", "h265", "vp9"]),
        "mov" => Some(&["h264", "prores4444"]),
        _ => None,
    }
}

/// Angka JSON bukan bool (padanan `type(x) in (int, float)` asli).
fn number(value: &Value) -> Option<f64> {
    value.as_f64()
}

/// Format angka seperti Python `str()` untuk bitrate: int apa adanya,
/// float dengan `.0` bila bulat (8.0 -> "8.0", 8.5 -> "8.5").
pub fn py_number(value: &Value) -> String {
    match value {
        Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
        Value::Number(n) => crate::captions::py_float_str(n.as_f64().unwrap_or(0.0)),
        _ => value.to_string(),
    }
}

/// Padanan `settings`: default + validasi penuh, key asing dibuang,
/// urutan key sama asli.
pub fn settings(value: Option<&Value>) -> Result<Value> {
    let defaults = json!({
        "container": "mp4", "codec": "h264", "fps": "source", "bitrate": 8,
        "ten_bit": false, "dest": "", "name": "", "resolution": "1080"
    });
    let Some(value) = value else {
        return Ok(defaults);
    };
    let Some(map) = value.as_object() else {
        return Err(Error::value("export needs an object"));
    };
    let mut result = serde_json::Map::new();
    for (key, default) in defaults.as_object().unwrap() {
        result.insert(
            key.clone(),
            map.get(key).cloned().unwrap_or_else(|| default.clone()),
        );
    }
    let container = result["container"].as_str().unwrap_or("");
    let codec = result["codec"].as_str().unwrap_or("");
    if pairs(container).is_none_or(|allowed| !allowed.contains(&codec)) {
        return Err(Error::value("invalid export container/codec pair"));
    }
    let fps = &result["fps"];
    let fps_ok = fps.as_str() == Some("source")
        || fps.as_i64().is_some_and(|v| matches!(v, 24 | 25 | 30 | 60));
    if !fps_ok {
        return Err(Error::value("export fps needs source, 24, 25, 30 or 60"));
    }
    if !matches!(result["resolution"].as_str(), Some("1080" | "720")) {
        return Err(Error::value("export resolution needs 1080 or 720"));
    }
    let rate = number(&result["bitrate"]);
    if rate.is_none_or(|v| !v.is_finite() || !(1.0..=200.0).contains(&v)) {
        return Err(Error::value("export bitrate needs 1..200 Mbps"));
    }
    let ten_bit = result["ten_bit"].as_bool();
    if ten_bit.is_none()
        || (ten_bit == Some(true) && !matches!(codec, "h265" | "vp9" | "prores4444"))
    {
        return Err(Error::value("10-bit needs h265, vp9 or prores4444"));
    }
    let dest = result["dest"].as_str();
    let dest_ok = dest.is_some_and(|dest| {
        !dest.contains(['\r', '\n', '\0'])
            && (dest.is_empty()
                || (Path::new(dest).is_absolute()
                    && Path::new(dest).is_dir()
                    && !Path::new(dest)
                        .components()
                        .any(|c| c == Component::ParentDir)))
    });
    if !dest_ok {
        return Err(Error::value(
            "export dest needs an existing absolute directory",
        ));
    }
    let name = result["name"].as_str();
    let name_ok = name.is_some_and(|name| {
        name.chars().count() <= 80
            && !name.contains(['/', '\\', ':', '\0', '\r', '\n'])
            && !name.contains("..")
    });
    if !name_ok {
        return Err(Error::value(
            "export name needs a file stem without path separators",
        ));
    }
    let name = name.unwrap();
    // re.sub(r'[^\w .-]', "_", name).strip(" .") — \w Unicode.
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | ' ' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let sanitized = sanitized.trim_matches([' ', '.']).to_string();
    if !name.is_empty() && sanitized.is_empty() {
        return Err(Error::value("empty sanitized export name"));
    }
    let stem = sanitized.split('.').next().unwrap_or("");
    let reserved = matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
    ) || (stem.len() == 4
        && (stem[..3].eq_ignore_ascii_case("COM") || stem[..3].eq_ignore_ascii_case("LPT"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    // Regex asli: nama reserved utuh atau reserved + ".apa pun".
    if reserved && (sanitized.len() == stem.len() || sanitized.as_bytes()[stem.len()] == b'.') {
        return Err(Error::value("reserved export name"));
    }
    result.insert("name".to_string(), json!(sanitized));
    Ok(Value::Object(result))
}

/// Padanan `legacy`: container lama -> setting parsial.
pub fn legacy(container: &str) -> Value {
    json!({
        "container": container,
        "codec": match container {
            "webm" => "vp9",
            "mov" => "prores4444",
            _ => "h264",
        }
    })
}

/// Padanan `source_fps`: ffprobe avg lalu r_frame_rate, fallback 30.
/// Error ffprobe diteruskan dengan path video persis.
pub fn source_fps(video: &Path) -> Result<f64> {
    let ffprobe = config::ffprobe()?;
    let mut args: Vec<OsString> = vec![ffprobe.into_os_string()];
    for part in [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=avg_frame_rate,r_frame_rate",
        "-of",
        "json",
    ] {
        args.push(OsString::from(part));
    }
    args.push(video.as_os_str().to_os_string());
    let raw = media::run_quiet(&args)
        .map_err(|e| Error::Runtime(format!("{}: {e}", config::path_str(video))))?;
    let data: Value = serde_json::from_str(&raw)
        .map_err(|e| Error::Runtime(format!("{}: {e}", config::path_str(video))))?;
    let stream = data
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|streams| streams.first())
        .cloned()
        .unwrap_or_else(|| json!({}));
    for key in ["avg_frame_rate", "r_frame_rate"] {
        if let Some(text) = stream.get(key).and_then(Value::as_str) {
            if let Some((top, bottom)) = text.split_once('/') {
                if let (Ok(top), Ok(bottom)) = (top.parse::<f64>(), bottom.parse::<f64>()) {
                    let rate = top / bottom;
                    if rate.is_finite() && rate > 0.0 && rate <= 240.0 {
                        return Ok(rate);
                    }
                }
            }
        }
    }
    Ok(30.0)
}

/// Padanan `encoding`: argumen codec ffmpeg untuk setting tervalidasi.
pub fn encoding(value: &Value, alpha: bool, hardware: Option<&str>) -> Vec<String> {
    let codec = value["codec"].as_str().unwrap_or("h264");
    let ten = value["ten_bit"].as_bool().unwrap_or(false);
    if let Some(hardware) = hardware {
        if matches!(codec, "h264" | "h265") {
            return gpu::options(hardware, &value["bitrate"], ten);
        }
    }
    let pix = if alpha && codec == "vp9" {
        "yuva420p"
    } else if ten {
        "yuv420p10le"
    } else {
        "yuv420p"
    };
    if codec == "prores4444" {
        return [
            "-c:v",
            "prores_ks",
            "-profile:v",
            "4",
            "-pix_fmt",
            "yuva444p10le",
            "-c:a",
            "pcm_s16le",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
    }
    let mut args: Vec<String> = match codec {
        "h265" => [
            "-c:v",
            "libx265",
            "-preset",
            "veryfast",
            "-x265-params",
            "pools=2:log-level=error",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        "vp9" => [
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "good",
            "-cpu-used",
            "4",
            "-auto-alt-ref",
            "0",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        _ => ["-c:v", "libx264", "-preset", "veryfast"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    };
    // ponytail: VP9 alpha 8-bit di libvpx; alpha menang atas ten_bit (asli).
    args.extend([
        "-b:v".to_string(),
        format!("{}M", py_number(&value["bitrate"])),
        "-pix_fmt".to_string(),
        pix.to_string(),
        "-c:a".to_string(),
        if value["container"].as_str() == Some("webm") {
            "libopus".to_string()
        } else {
            "aac".to_string()
        },
    ]);
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults_dan_validasi() {
        // check.py test_export_settings (subset assertion).
        assert_eq!(settings(None).unwrap()["bitrate"], json!(8));
        assert!(settings(Some(&json!({"container": "webm", "codec": "h264"}))).is_err());
        assert!(settings(Some(&json!({"fps": 23}))).is_err());
        assert!(settings(Some(&json!({"fps": true}))).is_err());
        assert!(settings(Some(&json!({"bitrate": 0}))).is_err());
        assert!(settings(Some(&json!({"bitrate": true}))).is_err());
        assert!(settings(Some(&json!({"ten_bit": true}))).is_err());
        assert!(settings(Some(&json!({"resolution": 1080}))).is_err());
        assert!(settings(Some(&json!({"name": "a/b"}))).is_err());
        assert!(settings(Some(&json!({"name": "CON"}))).is_err());
        assert!(settings(Some(&json!({"name": "con.txt"}))).is_err());
        assert!(settings(Some(&json!({"name": "..."}))).is_err());
        assert_eq!(
            settings(Some(&json!({"name": " halo! dunia "}))).unwrap()["name"],
            json!("halo_ dunia")
        );
        assert_eq!(legacy("webm")["codec"], json!("vp9"));
        assert_eq!(legacy("mov")["codec"], json!("prores4444"));
        assert_eq!(legacy("mp4")["codec"], json!("h264"));
    }

    #[test]
    fn encoding_argumen_persis() {
        let value = settings(None).unwrap();
        assert_eq!(
            encoding(&value, false, None),
            [
                "-c:v", "libx264", "-preset", "veryfast", "-b:v", "8M", "-pix_fmt", "yuv420p",
                "-c:a", "aac"
            ]
        );
        let value = settings(Some(
            &json!({"container": "webm", "codec": "vp9", "bitrate": 8.0}),
        ))
        .unwrap();
        let args = encoding(&value, true, None);
        assert!(args.contains(&"yuva420p".to_string()));
        assert!(args.contains(&"8.0M".to_string()));
        assert!(args.contains(&"libopus".to_string()));
        let value = settings(Some(&json!({"container": "mov", "codec": "prores4444"}))).unwrap();
        assert_eq!(encoding(&value, false, None)[1], "prores_ks");
        // Hardware menang untuk h264/h265 saja.
        let args = encoding(&settings(None).unwrap(), false, Some("h264_nvenc"));
        assert_eq!(args[1], "h264_nvenc");
    }
}
