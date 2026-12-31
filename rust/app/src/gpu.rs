//! Padanan `clipx/gpu.py`: probe encoder hardware sebelum diiklankan;
//! CPU tetap fallback. Deteksi: nama GPU Windows (PowerShell CIM,
//! hanya cfg windows) + uji encode 0,1 dtk tiap encoder
//! nvenc/qsv/amf untuk h264/hevc lewat ffmpeg subprocess timeout
//! 5 dtk, kill+reap saat timeout (ADR-016). Cache satu hasil
//! (bounded), thread deteksi satu.

use std::ffi::OsString;
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::config::{self, Error, Result};
use crate::export::py_number;

struct State {
    cache: Option<Value>,
    detecting: bool,
}

fn state() -> &'static (Mutex<State>, Condvar) {
    static STATE: OnceLock<(Mutex<State>, Condvar)> = OnceLock::new();
    STATE.get_or_init(|| {
        (
            Mutex::new(State {
                cache: None,
                detecting: false,
            }),
            Condvar::new(),
        )
    })
}

/// Padanan `enabled`: env `CLIPX_GPU_ENABLED` sesudah load_env.
pub fn enabled() -> bool {
    config::gpu_enabled()
}

/// Padanan `start_detection`: thread daemon sekali; cache ada atau
/// deteksi jalan = tidak ada thread baru.
pub fn start_detection() {
    let (lock, _) = state();
    {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.cache.is_some() || guard.detecting {
            return;
        }
        guard.detecting = true;
    }
    std::thread::spawn(|| {
        let _ = detect(false);
    });
}

/// Jalankan perintah, tunggu maks `timeout`, kill+reap bila lewat.
/// Kembalikan (sukses, stdout).
fn run_timeout(args: &[OsString], timeout: Duration) -> (bool, String) {
    let Some((program, rest)) = args.split_first() else {
        return (false, String::new());
    };
    let mut child = match Command::new(program)
        .args(rest)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return (false, String::new()),
    };
    let stdout_thread = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            buffer
        })
    });
    let deadline = Instant::now() + timeout;
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break false,
        }
    };
    let stdout = stdout_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    (success, String::from_utf8_lossy(&stdout).into_owned())
}

fn probe_gpus() -> Vec<Value> {
    // Asli memanggil powershell apa pun OS-nya; di non-Windows gagal
    // senyap. cfg windows menjaga perilaku sama tanpa spawn sia-sia.
    #[cfg(windows)]
    {
        let args: Vec<OsString> = [
            "powershell",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name | ConvertTo-Json -Compress",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let (ok, stdout) = run_timeout(&args, Duration::from_secs(5));
        if ok {
            if let Ok(names) = serde_json::from_str::<Value>(&stdout) {
                let names: Vec<Value> = match names {
                    Value::String(name) => vec![json!(name)],
                    Value::Array(items) => items,
                    _ => Vec::new(),
                };
                return names
                    .iter()
                    .filter_map(Value::as_str)
                    .filter_map(|name| {
                        let lower = name.to_lowercase();
                        let vendor = if lower.contains("nvidia") {
                            "nvidia"
                        } else if lower.contains("amd") || lower.contains("radeon") {
                            "amd"
                        } else if lower.contains("intel") {
                            "intel"
                        } else {
                            return None;
                        };
                        Some(json!({"vendor": vendor, "name": name}))
                    })
                    .collect();
            }
        }
        Vec::new()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

fn probe_encoders() -> Value {
    let mut encoders = json!({"h264": [], "h265": []});
    let Ok(ffmpeg) = config::ffmpeg() else {
        return encoders;
    };
    for (codec, prefix) in [("h264", "h264"), ("h265", "hevc")] {
        for suffix in ["nvenc", "qsv", "amf"] {
            let encoder = format!("{prefix}_{suffix}");
            let mut args = vec![ffmpeg.clone().into_os_string()];
            for part in [
                "-v",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "color=s=256x256:r=30:d=0.1",
                "-an",
                "-c:v",
                &encoder,
                "-f",
                "null",
                "-",
            ] {
                args.push(OsString::from(part));
            }
            let (ok, _) = run_timeout(&args, Duration::from_secs(5));
            if ok {
                encoders[codec].as_array_mut().unwrap().push(json!(encoder));
            }
        }
    }
    encoders
}

/// Padanan `detect`: hasil cache + `enabled` + `active` per codec.
/// Env belum diset = default dari ada/tidaknya encoder, ditulis ke
/// environment proses (bukan .env), sama asli.
pub fn detect(refresh: bool) -> Value {
    let (lock, ready) = state();
    let cache = {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.cache.is_none() || refresh {
            // Probe di luar lock supaya encoder() tidak ikut menunggu
            // lock selama 6x timeout; detecting menandai thread jalan.
            guard.detecting = true;
            drop(guard);
            let probed = json!({"gpus": probe_gpus(), "encoders": probe_encoders()});
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.cache = Some(probed);
            guard.detecting = false;
            ready.notify_all();
            config::load_env();
            if std::env::var_os("CLIPX_GPU_ENABLED").is_none() {
                let any = ["h264", "h265"].iter().any(|codec| {
                    guard.cache.as_ref().unwrap()["encoders"][codec]
                        .as_array()
                        .is_some_and(|values| !values.is_empty())
                });
                std::env::set_var("CLIPX_GPU_ENABLED", any.to_string());
            }
            guard.cache.clone().unwrap()
        } else {
            guard.cache.clone().unwrap()
        }
    };
    config::load_env();
    let enabled = match std::env::var("CLIPX_GPU_ENABLED") {
        Ok(value) => value.to_lowercase() == "true",
        Err(_) => ["h264", "h265"].iter().any(|codec| {
            cache["encoders"][codec]
                .as_array()
                .is_some_and(|values| !values.is_empty())
        }),
    };
    let active = |codec: &str| -> Value {
        if enabled {
            cache["encoders"][codec]
                .as_array()
                .and_then(|values| values.first().cloned())
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        }
    };
    json!({
        "gpus": cache["gpus"],
        "encoders": cache["encoders"],
        "enabled": enabled,
        "active": {"h264": active("h264"), "h265": active("h265")},
    })
}

/// Padanan `save`: bool wajib, simpan ke .env (bukan kredensial).
pub fn save(enabled_value: &Value) -> Result<Value> {
    let Some(enabled) = enabled_value.as_bool() else {
        return Err(Error::value("gpu.enabled needs boolean"));
    };
    config::save_env(&[("CLIPX_GPU_ENABLED".to_string(), enabled.to_string())])?;
    Ok(json!({"enabled": enabled}))
}

/// Padanan `encoder`: encoder aktif codec, atau None. Cache kosong =
/// mulai deteksi, tunggu maks 0,2 dtk seperti asli.
pub fn encoder(codec: &str) -> Option<String> {
    if !matches!(codec, "h264" | "h265") {
        return None;
    }
    let (lock, ready) = state();
    let cache = {
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.cache.is_none() {
            drop(guard);
            start_detection();
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let (guard, _) = ready
                .wait_timeout_while(guard, Duration::from_millis(200), |state| {
                    state.cache.is_none()
                })
                .unwrap_or_else(|e| e.into_inner());
            guard.cache.clone()
        } else {
            guard.cache.clone()
        }
    }?;
    let values = cache["encoders"][codec].as_array()?;
    if enabled() {
        values.first().and_then(Value::as_str).map(str::to_string)
    } else {
        None
    }
}

/// Padanan `options`: argumen encoder hardware.
pub fn options(encoder: &str, bitrate: &Value, ten_bit: bool) -> Vec<String> {
    let flags: &[&str] = if encoder.ends_with("_nvenc") {
        &["-preset", "p4", "-rc", "vbr"]
    } else if encoder.ends_with("_qsv") {
        &["-preset", "medium"]
    } else {
        &["-quality", "balanced"]
    };
    let mut args = vec!["-c:v".to_string(), encoder.to_string()];
    args.extend(flags.iter().map(|s| s.to_string()));
    args.extend([
        "-b:v".to_string(),
        format!("{}M", py_number(bitrate)),
        "-pix_fmt".to_string(),
        if ten_bit { "p010le" } else { "yuv420p" }.to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
    ]);
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_dan_save_validasi() {
        // check.py test_gpu (assertion argumen + bool).
        assert_eq!(
            options("h264_nvenc", &json!(8), false),
            [
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p4",
                "-rc",
                "vbr",
                "-b:v",
                "8M",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac"
            ]
        );
        assert_eq!(
            options("hevc_qsv", &json!(12.5), true)[2..4],
            ["-preset", "medium"]
        );
        assert!(options("hevc_qsv", &json!(12.5), true).contains(&"p010le".to_string()));
        assert_eq!(
            options("h264_amf", &json!(8), false)[2..4],
            ["-quality", "balanced"]
        );
        assert_eq!(
            save(&json!("yes")).unwrap_err().to_string(),
            "gpu.enabled needs boolean"
        );
        assert_eq!(encoder("vp9"), None);
    }
}
