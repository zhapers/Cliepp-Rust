//! Padanan `clipx/reframe.py`: cut, reframe, burn caption satu pass
//! ffmpeg per clip. Semua fungsi settings/graph mempertahankan
//! bentuk JSON, urutan key, tipe angka, pesan error, dan string
//! filtergraph asli (differential lawan Python di app-cases).
//!
//! Penyimpangan tercatat: meta cutout overlay menerima tier baru
//! low/medium/high/custom selain fast/quality lama (ADR-023);
//! mask layout circle/rounded-rect digambar PNG hand-roll (PIL
//! asli) setara visual; face tracking butuh path model YuNet dari
//! pemanggil (pipeline), tanpa itu fallback center/blur sama pola
//! error asli.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Map, Value};

use crate::captions::{self, BuildAssOptions};
use crate::config::{self, Error, Result};
use crate::export as export_settings;
use crate::face;
use crate::gpu;
use crate::media::{self, VideoInfo};
use crate::timeline;
use crate::vfx;

pub const OUT_W: i64 = 1080;
pub const OUT_H: i64 = 1920;
pub const FORMATS: [(&str, (i64, i64)); 3] = [
    ("9:16", (1080, 1920)),
    ("1:1", (1080, 1080)),
    ("16:9", (1920, 1080)),
];

pub fn format_size(name: &str) -> Option<(i64, i64)> {
    FORMATS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, size)| *size)
}

/// Input ffmpeg tambahan: (path, argumen sebelum `-i`).
pub type ExtraInput = (PathBuf, Vec<String>);

fn num(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn py_g(value: f64) -> String {
    captions::py_g(value)
}

fn py_round(value: f64) -> i64 {
    captions::py_round(value)
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn rect_valid(value: &Value) -> bool {
    let get = |key: &str| num(value.get(key));
    value.is_object()
        && ["x", "y", "w", "h"].iter().all(|k| get(k).is_some())
        && get("x").unwrap() >= 0.0
        && get("y").unwrap() >= 0.0
        && get("w").unwrap() >= 0.05
        && get("h").unwrap() >= 0.05
        && get("x").unwrap() + get("w").unwrap() <= 1.0
        && get("y").unwrap() + get("h").unwrap() <= 1.0
}

fn rect_only(value: &Value) -> Value {
    json!({
        "x": value["x"].clone(), "y": value["y"].clone(),
        "w": value["w"].clone(), "h": value["h"].clone(),
    })
}

/// Padanan `crop_rect`.
pub fn crop_rect(value: Option<&Value>) -> Result<Value> {
    let default = json!({"x": 0.25, "y": 0, "w": 0.5, "h": 1});
    let value = value.unwrap_or(&default);
    if !rect_valid(value) {
        return Err(Error::value("invalid crop rectangle"));
    }
    Ok(rect_only(value))
}

/// Padanan `split_settings`.
pub fn split_settings(value: Option<&Value>) -> Result<Value> {
    let defaults = json!({
        "ratio": 0.35, "swap": false,
        "a": {"x": 0.70, "y": 0.0, "w": 0.30, "h": 0.30},
        "b": {"x": 0.25, "y": 0.0, "w": 0.50, "h": 1.0},
    });
    let Some(value) = value else {
        return Ok(defaults);
    };
    let Some(map) = value.as_object() else {
        return Err(Error::value("split settings need an object"));
    };
    let mut result = defaults.as_object().unwrap().clone();
    for (key, item) in map {
        result.insert(key.clone(), item.clone());
    }
    let ratio = num(result.get("ratio"));
    if ratio.is_none_or(|v| !(0.2..=0.8).contains(&v)) {
        return Err(Error::value("split ratio needs 0.2..0.8"));
    }
    if result["swap"].as_bool().is_none() {
        return Err(Error::value("split swap needs a boolean"));
    }
    for key in ["a", "b"] {
        if !rect_valid(&result[key]) {
            return Err(Error::value(format!("invalid split {key} rectangle")));
        }
    }
    Ok(json!({
        "ratio": result["ratio"].clone(),
        "swap": result["swap"].clone(),
        "a": rect_only(&result["a"]),
        "b": rect_only(&result["b"]),
    }))
}

/// Padanan `transform_settings`.
pub fn transform_settings(value: Option<&Value>) -> Result<Value> {
    let defaults = json!({"scale": 1.0, "x": 0.5, "y": 0.5, "bg": "blur"});
    let Some(value) = value else {
        return Ok(defaults);
    };
    let Some(map) = value.as_object() else {
        return Err(Error::value("transform needs an object"));
    };
    let mut result = defaults.as_object().unwrap().clone();
    for (key, item) in map {
        result.insert(key.clone(), item.clone());
    }
    for (key, low, high) in [("scale", 0.2, 4.0), ("x", 0.0, 1.0), ("y", 0.0, 1.0)] {
        let item = num(result.get(key));
        if item.is_none_or(|v| v < low || v > high) {
            return Err(Error::value(format!(
                "transform {key} needs {}..{}",
                py_g(low),
                py_g(high)
            )));
        }
    }
    if !matches!(result["bg"].as_str(), Some("blur" | "black")) {
        return Err(Error::value("invalid transform bg"));
    }
    Ok(json!({
        "scale": result["scale"].clone(), "x": result["x"].clone(),
        "y": result["y"].clone(), "bg": result["bg"].clone(),
    }))
}

/// Padanan `transform_box`: box piksel video terskala di frame output.
pub fn transform_box(
    src_w: f64,
    src_h: f64,
    out_w: f64,
    out_h: f64,
    t: &Value,
) -> (i64, i64, i64, i64) {
    let cover = (out_w / src_w).max(out_h / src_h);
    let scale = num(t.get("scale")).unwrap_or(1.0);
    let w = (2).max(((src_w * cover * scale / 2.0) + 0.5).floor() as i64 * 2);
    let h = (2).max(((src_h * cover * scale / 2.0) + 0.5).floor() as i64 * 2);
    (
        (num(t.get("x")).unwrap_or(0.5) * out_w - w as f64 / 2.0 + 0.5).floor() as i64,
        (num(t.get("y")).unwrap_or(0.5) * out_h - h as f64 / 2.0 + 0.5).floor() as i64,
        w,
        h,
    )
}

fn hex_color(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|text| {
        text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit())
    })
}

/// Padanan `layout_settings`.
pub fn layout_settings(value: Option<&Value>) -> Result<Value> {
    let full = json!({"x": 0, "y": 0, "w": 1, "h": 1});
    let defaults = json!({
        "template": "custom", "bg": "blur", "color": "#101014", "gap": 0,
        "radius": 0, "border": 0, "border_color": "#ffffff", "motion": "none",
        "panes": [{"src": full.clone(), "dst": full, "shape": "rect", "label": "A"}],
    });
    let Some(value) = value else {
        return Ok(defaults);
    };
    let Some(map) = value.as_object() else {
        return Err(Error::value("layout needs an object"));
    };
    let mut result = Map::new();
    for (key, default) in defaults.as_object().unwrap() {
        result.insert(
            key.clone(),
            map.get(key).cloned().unwrap_or_else(|| default.clone()),
        );
    }
    let template = result["template"].as_str();
    if template.is_none_or(|text| !(1..=80).contains(&text.chars().count())) {
        return Err(Error::value("layout template needs 1..80 characters"));
    }
    for (key, choices) in [
        ("bg", ["blur", "blur_dark", "black", "color"].as_slice()),
        (
            "motion",
            [
                "none",
                "zoom_in",
                "zoom_out",
                "pan_left",
                "pan_right",
                "pulse",
            ]
            .as_slice(),
        ),
    ] {
        if result[key].as_str().is_none_or(|v| !choices.contains(&v)) {
            return Err(Error::value(format!("invalid layout {key}")));
        }
    }
    for (key, limit) in [("gap", 80.0), ("radius", 120.0), ("border", 20.0)] {
        if num(result.get(key)).is_none_or(|v| v < 0.0 || v > limit) {
            return Err(Error::value(format!(
                "layout {key} needs 0..{}",
                py_g(limit)
            )));
        }
    }
    for key in ["color", "border_color"] {
        if !hex_color(result.get(key)) {
            return Err(Error::value(format!("invalid layout {key}")));
        }
    }
    let panes_in = result["panes"].as_array();
    if panes_in.is_none_or(|panes| !(1..=4).contains(&panes.len())) {
        return Err(Error::value("layout needs 1..4 panes"));
    }
    let mut panes = Vec::new();
    for pane in panes_in.unwrap() {
        let Some(pane_map) = pane.as_object() else {
            return Err(Error::value("layout pane needs src and dst rectangles"));
        };
        if !pane_map.contains_key("src") || !pane_map.contains_key("dst") {
            return Err(Error::value("layout pane needs src and dst rectangles"));
        }
        let shape = pane.get("shape").and_then(Value::as_str).unwrap_or("rect");
        let label = pane.get("label").and_then(Value::as_str).unwrap_or("");
        let shape_ok = pane
            .get("shape")
            .is_none_or(|v| matches!(v.as_str(), Some("rect" | "circle")));
        let label_ok = pane
            .get("label")
            .is_none_or(|v| v.as_str().is_some_and(|s| s.chars().count() <= 20));
        if !shape_ok || !label_ok {
            return Err(Error::value("invalid layout pane shape or label"));
        }
        if pane["src"].is_null() || pane["dst"].is_null() {
            return Err(Error::value("layout pane needs rectangles"));
        }
        let mut entry = json!({
            "src": crop_rect(Some(&pane["src"]))?,
            "dst": crop_rect(Some(&pane["dst"]))?,
            "shape": shape, "label": label,
        });
        if let Some(fit) = pane.get("fit") {
            if !matches!(fit.as_str(), Some("cover" | "contain")) {
                return Err(Error::value("invalid pane fit"));
            }
            entry["fit"] = fit.clone();
        }
        if let Some(radius) = pane.get("radius") {
            if num(Some(radius)).is_none_or(|v| !(0.0..=120.0).contains(&v)) {
                return Err(Error::value("pane radius needs 0..120"));
            }
            entry["radius"] = radius.clone();
        }
        if let Some(track) = pane.get("track") {
            let keys_in = track.get("keys").and_then(Value::as_array);
            if !track.is_object() || keys_in.is_none_or(|keys| keys.len() > 600) {
                return Err(Error::value("pane track needs at most 600 keys"));
            }
            let mut keys = Vec::new();
            for key in keys_in.unwrap() {
                let t = num(key.get("t"));
                if !key.is_object() || t.is_none_or(|v| v < 0.0) {
                    return Err(Error::value("track key needs finite t >= 0"));
                }
                let rect = crop_rect(Some(key))?;
                keys.push(json!({
                    "t": key["t"].clone(),
                    "x": rect["x"].clone(), "y": rect["y"].clone(),
                    "w": rect["w"].clone(), "h": rect["h"].clone(),
                }));
            }
            keys.sort_by(|a, b| {
                num(a.get("t"))
                    .unwrap_or(0.0)
                    .total_cmp(&num(b.get("t")).unwrap_or(0.0))
            });
            if keys.windows(2).any(|pair| {
                num(pair[0].get("t")).unwrap_or(0.0) >= num(pair[1].get("t")).unwrap_or(0.0)
            }) {
                return Err(Error::value("track times must be unique"));
            }
            entry["track"] = json!({"keys": keys});
        }
        panes.push(entry);
    }
    result.insert("panes".to_string(), Value::Array(panes));
    Ok(Value::Object(result))
}

pub fn overlay_suffixes(kind: &str) -> &'static [&'static str] {
    match kind {
        "image" => &[".png", ".jpg", ".jpeg", ".webp"],
        "video" => &[".mp4", ".mov", ".mkv", ".webm"],
        _ => &[],
    }
}

fn random_id() -> String {
    let mut bytes = [0u8; 6];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        bytes.copy_from_slice(&nanos.to_le_bytes()[..6]);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Padanan `overlay_settings`: validasi overlay clip; key asing
/// dibuang, id dibuat, waktu detik output 0..kept.
pub fn overlay_settings(value: Option<&Value>, kept: f64, files: bool) -> Result<Value> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(json!([]));
    };
    let Some(items) = value.as_array().filter(|items| items.len() <= 30) else {
        return Err(Error::value("overlays need a list of at most 30 items"));
    };
    fn overlay_num(
        item: &Value,
        key: &str,
        low: f64,
        high: f64,
        default: Option<Value>,
    ) -> Result<Value> {
        let raw = item.get(key).cloned().or(default);
        match raw.as_ref().and_then(|v| num(Some(v))) {
            Some(v) if low <= v && v <= high => Ok(raw.unwrap()),
            _ => Err(Error::value(format!(
                "overlay {key} needs {}..{}",
                py_g(low),
                py_g(high)
            ))),
        }
    }
    let mut result = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for item in items {
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
        if !item.is_object() || !matches!(kind, "text" | "image" | "video") {
            return Err(Error::value("overlay kind needs text, image or video"));
        }
        let oid = match item.get("id") {
            Some(Value::String(id)) if !id.is_empty() => id.clone(),
            _ => random_id(),
        };
        let id_ok = (6..=16).contains(&oid.len())
            && oid
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && !ids.contains(&oid);
        if !id_ok {
            return Err(Error::value("overlay id invalid or duplicated"));
        }
        ids.push(oid.clone());
        let start = overlay_num(item, "start", 0.0, kept, None)?;
        let end_raw = overlay_num(item, "end", 0.0, kept + 1e-3, None)?;
        let end_value = num(Some(&end_raw)).unwrap().min(kept);
        // min(end, kept) asli: tipe kept (float) menang bila end lewat.
        let end = if num(Some(&end_raw)).unwrap() > kept {
            json!(kept)
        } else {
            end_raw
        };
        if end_value <= num(Some(&start)).unwrap() {
            return Err(Error::value("overlay end must be after start"));
        }
        let mut entry = json!({
            "id": oid, "kind": kind, "start": start, "end": end,
            "x": overlay_num(item, "x", 0.0, 1.0, Some(json!(0.5)))?,
            "y": overlay_num(item, "y", 0.0, 1.0, Some(json!(0.5)))?,
            "w": overlay_num(item, "w", 0.02, 1.0, Some(json!(0.5)))?,
            "opacity": overlay_num(item, "opacity", 0.0, 1.0, Some(json!(1)))?,
        });
        if kind == "text" {
            let text = item.get("text").and_then(Value::as_str);
            if text.is_none_or(|text| text.trim().is_empty() || text.chars().count() > 200) {
                return Err(Error::value("overlay text needs 1..200 characters"));
            }
            let color = item
                .get("color")
                .and_then(Value::as_str)
                .unwrap_or("#FFFFFF");
            let font = item.get("font").and_then(Value::as_str).unwrap_or("");
            if item.get("color").is_some_and(|v| !hex_color(Some(v))) {
                return Err(Error::value("overlay color needs #RRGGBB"));
            }
            if item.get("font").is_some_and(|v| {
                v.as_str().is_none_or(|font| {
                    font.chars().count() > 80
                        || font
                            .chars()
                            .any(|c| matches!(c, ',' | '\r' | '\n' | '\\' | '{' | '}'))
                })
            }) {
                return Err(Error::value("invalid overlay font"));
            }
            entry["text"] = json!(text.unwrap());
            entry["size"] = overlay_num(item, "size", 8.0, 500.0, Some(json!(64)))?;
            entry["color"] = json!(color);
            if !font.is_empty() {
                entry["font"] = json!(font);
            }
        } else {
            let path = item.get("path").and_then(Value::as_str);
            let path_ok = path.is_some_and(|path| {
                let candidate = Path::new(path);
                candidate.is_absolute()
                    && candidate
                        .extension()
                        .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
                        .is_some_and(|ext| overlay_suffixes(kind).contains(&ext.as_str()))
            });
            if !path_ok {
                return Err(Error::value(format!(
                    "overlay {kind} needs an absolute path with a supported extension"
                )));
            }
            let path = path.unwrap();
            if files && !Path::new(path).is_file() {
                return Err(Error::value(format!("overlay file not found: {path}")));
            }
            entry["path"] = json!(path);
            if kind == "video" {
                let mute = item.get("mute").cloned().unwrap_or_else(|| json!(false));
                if mute.as_bool().is_none() {
                    return Err(Error::value("overlay mute needs a boolean"));
                }
                entry["src_in"] = overlay_num(item, "src_in", 0.0, 86400.0, Some(json!(0)))?;
                entry["volume"] = overlay_num(item, "volume", 0.0, 2.0, Some(json!(1)))?;
                entry["mute"] = mute;
                if let Some(meta) = item.get("cutout") {
                    // Tier baru ADR-023 + alias lama fast/quality.
                    let model_ok = meta.is_object()
                        && matches!(
                            meta.get("model").and_then(Value::as_str),
                            Some(
                                "fast" | "quality" | "low" | "medium" | "high" | "best" | "custom"
                            )
                        );
                    if !model_ok {
                        return Err(Error::value("invalid cutout metadata"));
                    }
                    let a = num(meta.get("start"));
                    let b = num(meta.get("end"));
                    if a.is_none() || b.is_none() || !(0.0 <= a.unwrap() && a.unwrap() < b.unwrap())
                    {
                        return Err(Error::value("invalid cutout range"));
                    }
                    let cuts = captions::validate_cuts_with(
                        meta.get("cuts").filter(|v| truthy(Some(v))),
                        a.unwrap(),
                        b.unwrap(),
                        0.000001,
                        0.001,
                    )?;
                    entry["cutout"] = json!({
                        "box": crop_rect(meta.get("box"))?,
                        "model": meta["model"].clone(),
                        "start": meta["start"].clone(),
                        "end": meta["end"].clone(),
                        "cuts": cuts,
                    });
                }
            }
        }
        result.push(entry);
    }
    let media = result.iter().filter(|o| o["kind"] != "text").count();
    let videos = result.iter().filter(|o| o["kind"] == "video").count();
    if media > 8 || videos > 3 {
        return Err(Error::value(
            "overlays allow at most 8 media items and 3 videos",
        ));
    }
    Ok(Value::Array(result))
}

/// Padanan `_overlay_graph`: fragmen [ovin] -> [ovout] overlay
/// image/video; input mulai indeks `first`.
pub fn overlay_graph(
    items: &[Value],
    first: i64,
    size: (i64, i64),
    alpha: bool,
) -> (String, Vec<ExtraInput>, Vec<(i64, Value)>) {
    let (w, h) = size;
    let (mut prep, mut chain, mut inputs, mut videos) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut last = "[ovin]".to_string();
    for (n, item) in items.iter().enumerate() {
        let index = first + n as i64;
        let mut source = format!("[{index}:v]");
        let path = PathBuf::from(item["path"].as_str().unwrap_or(""));
        if item["kind"] == "video" {
            let decoder: Vec<String> = if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("webm"))
            {
                vec!["-c:v".to_string(), "libvpx-vp9".to_string()]
            } else {
                Vec::new()
            };
            let mut args = decoder;
            args.extend([
                "-ss".to_string(),
                format!("{:.3}", num(item.get("src_in")).unwrap_or(0.0)),
                "-t".to_string(),
                format!(
                    "{:.3}",
                    num(item.get("end")).unwrap_or(0.0) - num(item.get("start")).unwrap_or(0.0)
                ),
            ]);
            inputs.push((path, args));
            videos.push((index, item.clone()));
            source += &format!(
                "setpts=PTS-STARTPTS+{:.3}/TB,",
                num(item.get("start")).unwrap_or(0.0)
            );
        } else {
            inputs.push((path, Vec::new()));
        }
        let mut step = format!(
            "{source}format=rgba,scale={}:-2",
            (2).max(py_round(w as f64 * num(item.get("w")).unwrap_or(0.5) / 2.0) * 2)
        );
        let opacity = num(item.get("opacity")).unwrap_or(1.0);
        if opacity < 1.0 {
            step += &format!(",colorchannelmixer=aa={}", py_g(opacity));
        }
        prep.push(format!("{step}[ov{n}]"));
        let out = if n == items.len() - 1 {
            "[ovout]".to_string()
        } else {
            format!("[ovb{n}]")
        };
        chain.push(format!(
            "{last}[ov{n}]overlay=x='{}-w/2':y='{}-h/2':eof_action={}:enable='between(t,{:.3},{:.3})'{}{out}",
            py_round(w as f64 * num(item.get("x")).unwrap_or(0.5)),
            py_round(h as f64 * num(item.get("y")).unwrap_or(0.5)),
            if item["kind"] == "video" {
                "pass"
            } else {
                "repeat"
            },
            num(item.get("start")).unwrap_or(0.0),
            num(item.get("end")).unwrap_or(0.0),
            if alpha { ":format=auto" } else { "" }
        ));
        last = out;
    }
    (
        prep.into_iter().chain(chain).collect::<Vec<_>>().join(";"),
        inputs,
        videos,
    )
}

/// Hasil graph overlay/stack: graph, input tambahan, video overlay.
pub type OverlayGraph = (String, Vec<ExtraInput>, Vec<(i64, Value)>);

/// Padanan `_stack_graph`: stack eksplisit antar-tipe layer.
#[allow(clippy::too_many_arguments)]
pub fn stack_graph(
    order: &[String],
    tl: &Value,
    overlays: &[Value],
    video: &Path,
    branding: &Value,
    passes: &HashMap<String, String>,
    first: i64,
    size: (i64, i64),
) -> Result<OverlayGraph> {
    let (w, h) = size;
    let (mut chains, mut inputs, mut videos) = (Vec::new(), Vec::new(), Vec::new());
    let mut last = "[ovin]".to_string();
    let items: HashMap<&str, &Value> = overlays
        .iter()
        .filter_map(|o| o["id"].as_str().map(|id| (id, o)))
        .collect();
    for (layer, key) in order.iter().enumerate() {
        let out = format!("[stack{layer}]");
        if let Some(pass) = passes.get(key) {
            chains.push(format!("{last}subtitles={pass}{out}"));
        } else if key == "logo" || key == "banner" {
            let section = branding
                .get(if key == "logo" {
                    "watermark"
                } else {
                    "bottom_banner"
                })
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !truthy(section.get("enabled")) {
                continue;
            }
            let path = PathBuf::from(section.get("path").and_then(Value::as_str).unwrap_or(""));
            if !path.is_file() {
                return Err(Error::value(format!(
                    "{key} file not found: {}",
                    config::path_str(&path)
                )));
            }
            inputs.push((path, Vec::new()));
            let index = first + inputs.len() as i64 - 1;
            let (prep, position) = if key == "logo" {
                let width = (1).max(py_round(
                    w.min(h) as f64 * num(section.get("scale")).unwrap_or(0.18),
                ));
                (
                    format!(
                        "scale={width}:{h}:force_original_aspect_ratio=decrease,format=rgba,colorchannelmixer=aa={}",
                        py_g(num(section.get("opacity")).unwrap_or(0.85))
                    ),
                    format!(
                        "x=(W-w)*{}:y=(H-h)*{}",
                        py_g(num(section.get("x")).unwrap_or(0.95)),
                        py_g(num(section.get("y")).unwrap_or(0.05))
                    ),
                )
            } else {
                let top =
                    (0.9 - 2.0 / h as f64).min(0.68f64.max(num(section.get("y")).unwrap_or(0.76)));
                let width = (2).max(
                    (w as f64 * num(section.get("width")).unwrap_or(0.75).min(0.75) / 2.0) as i64
                        * 2,
                );
                let height = (2).max((h as f64 * (0.9 - top) / 2.0) as i64 * 2);
                (
                    format!(
                        "scale={width}:{height}:force_original_aspect_ratio=decrease,format=rgba"
                    ),
                    format!("x=(W-w)/2:y={}", py_round(h as f64 * top)),
                )
            };
            let interval = tl.get("blocks").and_then(|blocks| blocks.get(key));
            let enable = interval
                .map(|interval| {
                    format!(
                        ":enable='between(t,{:.3},{:.3})'",
                        num(interval.get("start")).unwrap_or(0.0),
                        num(interval.get("end")).unwrap_or(0.0)
                    )
                })
                .unwrap_or_default();
            chains.push(format!("[{index}:v]{prep}[stimg{layer}]"));
            chains.push(format!(
                "{last}[stimg{layer}]overlay={position}:eof_action=repeat{enable}{out}"
            ));
        } else if items
            .get(key.as_str())
            .is_some_and(|item| item["kind"] != "text")
        {
            let item = items[key.as_str()].clone();
            let (fragment, added, audible) =
                overlay_graph(&[item], first + inputs.len() as i64, size, false);
            // Ganti label [ov...] -> [st{layer}_ov...], lalu ovin/ovout.
            let mut renamed = String::new();
            let mut rest = fragment.as_str();
            while let Some(open) = rest.find("[ov") {
                renamed += &rest[..open];
                let tail = &rest[open + 1..];
                match tail.find(']') {
                    Some(close) => {
                        renamed += &format!("[st{layer}_{}]", &tail[..close]);
                        rest = &tail[close + 1..];
                    }
                    None => {
                        renamed += &rest[open..];
                        rest = "";
                    }
                }
            }
            renamed += rest;
            let renamed = renamed
                .replace(&format!("[st{layer}_ovin]"), &last)
                .replace(&format!("[st{layer}_ovout]"), &out);
            chains.push(renamed);
            inputs.extend(added);
            videos.extend(audible);
        } else if tl
            .get("tracks")
            .and_then(Value::as_array)
            .is_some_and(|tracks| {
                tracks
                    .iter()
                    .any(|t| t["id"].as_str() == Some(key.as_str()) && t["type"] == "video")
            })
        {
            let track = tl["tracks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["id"].as_str() == Some(key.as_str()))
                .unwrap()
                .clone();
            let segments: Vec<Value> = tl
                .get("segments")
                .and_then(Value::as_array)
                .map(|segments| {
                    segments
                        .iter()
                        .filter(|s| s["track_id"].as_str() == Some(key.as_str()))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if segments.is_empty() {
                continue;
            }
            for (n, segment) in segments.iter().enumerate() {
                let index = first + inputs.len() as i64;
                let duration = timeline::segment_frames(segment) as f64 / timeline::PLAN_FPS as f64;
                let start = num(segment.get("tl_start")).unwrap_or(0.0);
                inputs.push((
                    video.to_path_buf(),
                    vec![
                        "-ss".to_string(),
                        format!("{:.9}", num(segment.get("src_start")).unwrap_or(0.0)),
                        "-t".to_string(),
                        format!(
                            "{:.9}",
                            num(segment.get("src_end")).unwrap_or(0.0)
                                - num(segment.get("src_start")).unwrap_or(0.0)
                        ),
                    ],
                ));
                let effect = match segment["effect"].as_str().unwrap_or("none") {
                    "vivid" => ",eq=contrast=1.08:saturation=1.2".to_string(),
                    "flash" => ",fade=t=in:st=0:d=0.15:color=white".to_string(),
                    "shake" => format!(
                        ",crop=iw-16:ih-16:x='8+8*sin(t*60)*lt(t,0.4)':y='8+8*cos(t*53)*lt(t,0.4)',scale={w}:{h}"
                    ),
                    "slow_zoom" => format!(
                        ",zoompan=z='1+0.08*on/{}':x='iw/2-iw/zoom/2':y='ih/2-ih/zoom/2':d=1:s={w}x{h}:fps=30",
                        timeline::segment_frames(segment)
                    ),
                    _ => String::new(),
                };
                let label = format!("stvideo{layer}_{n}");
                let target = if n == segments.len() - 1 {
                    out.clone()
                } else {
                    format!("[stpart{layer}_{n}]")
                };
                chains.push(format!(
                    "[{index}:v]setpts=(PTS-STARTPTS)/{},fps=30,tpad=stop=-1:stop_mode=clone,\
                     trim=end_frame={},scale={w}:{h}:force_original_aspect_ratio=increase:force_divisible_by=2,\
                     crop={w}:{h},setsar=1{effect},setpts=PTS-STARTPTS+{start:.9}/TB[{label}]",
                    py_g(num(segment.get("speed")).unwrap_or(1.0)),
                    timeline::segment_frames(segment)
                ));
                chains.push(format!(
                    "{last}[{label}]overlay=eof_action=pass:enable='between(t,{start:.9},{:.9})'{target}",
                    start + duration
                ));
                last = target;
                videos.push((
                    index,
                    json!({
                        "path": config::path_str(video),
                        "start": start, "end": start + duration,
                        "volume": segment["volume"].clone(),
                        "mute": truthy(track.get("muted")) || truthy(segment.get("mute")),
                        "speed": segment["speed"].clone(),
                    }),
                ));
            }
        } else {
            continue;
        }
        last = out;
    }
    chains.push(format!("{last}null[ovout]"));
    Ok((chains.join(";"), inputs, videos))
}

fn punch_filter(w: i64, h: i64) -> String {
    let punch = "if(lt(t,0.35),1+0.05*sin(PI*t/0.35),1)";
    format!(
        "scale=w='ceil({w}*({punch})/2)*2':h='ceil({h}*({punch})/2)*2':eval=frame,\
         pad={}:{}:0:0,\
         crop={w}:{h}:x='(ceil({w}*({punch})/2)*2-{w})/2':\
         y='(ceil({h}*({punch})/2)*2-{h})/2'",
        (w as f64 * 1.05 / 2.0).ceil() as i64 * 2,
        (h as f64 * 1.05 / 2.0).ceil() as i64 * 2
    )
}

// PNG hand-roll (stored zlib) untuk mask/border layout: PIL asli
// menggambar ellipse/rounded-rectangle; di sini raster sama bentuk.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_data = kind.to_vec();
    crc_data.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
}

fn write_png(path: &Path, width: i64, height: i64, rgba: bool, pixels: &[u8]) -> Result<()> {
    let channels = if rgba { 4 } else { 1 };
    let mut raw = Vec::with_capacity((width * channels + 1) as usize * height as usize);
    for y in 0..height as usize {
        raw.push(0);
        let row = y * width as usize * channels as usize;
        raw.extend_from_slice(&pixels[row..row + width as usize * channels as usize]);
    }
    // zlib stored blocks (tanpa kompresi; mask kecil, bounded).
    let mut zlib = vec![0x78, 0x01];
    for (index, block) in raw.chunks(65535).enumerate() {
        let last = (index + 1) * 65535 >= raw.len();
        zlib.push(u8::from(last));
        zlib.extend_from_slice(&(block.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &raw {
        a = (a + *byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, if rgba { 6 } else { 0 }, 0, 0, 0]);
    png_chunk(b"IHDR", &ihdr, &mut png);
    png_chunk(b"IDAT", &zlib, &mut png);
    png_chunk(b"IEND", &[], &mut png);
    std::fs::write(path, png).map_err(|e| Error::io(path, &e))
}

fn shape_mask(width: i64, height: i64, circle: bool, radius: f64) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height) as usize];
    for y in 0..height {
        for x in 0..width {
            let inside = if circle {
                let rx = (width - 1) as f64 / 2.0;
                let ry = (height - 1) as f64 / 2.0;
                let dx = if rx > 0.0 { (x as f64 - rx) / rx } else { 0.0 };
                let dy = if ry > 0.0 { (y as f64 - ry) / ry } else { 0.0 };
                dx * dx + dy * dy <= 1.0
            } else if radius <= 0.0 {
                true
            } else {
                let cx = (x as f64).clamp(radius, width as f64 - 1.0 - radius);
                let cy = (y as f64).clamp(radius, height as f64 - 1.0 - radius);
                (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2) <= radius * radius
            };
            if inside {
                pixels[(y * width + x) as usize] = 255;
            }
        }
    }
    pixels
}

fn hex_rgb(text: &str) -> (u8, u8, u8) {
    let parse = |range: std::ops::Range<usize>| {
        u8::from_str_radix(text.get(range).unwrap_or("0"), 16).unwrap_or(0)
    };
    (parse(1..3), parse(3..5), parse(5..7))
}

/// Padanan `_layout_graph`.
#[allow(clippy::too_many_arguments)]
pub fn layout_graph(
    layout: &Value,
    size: (i64, i64),
    source_size: (i64, i64),
    directory: &Path,
    duration: f64,
    alpha: bool,
    micro_zoom: bool,
) -> Result<String> {
    let (w, h) = size;
    let (sw, sh) = source_size;
    let even = |value: f64| (2).max((value / 2.0) as i64 * 2);
    let panes = layout["panes"].as_array().cloned().unwrap_or_default();
    let overlay_format = if alpha { ":format=auto" } else { "" };
    let mut graph = format!(
        "[0:v]settb=AVTB,setpts=PTS-STARTPTS,split={}[bg]{}",
        panes.len() + 1,
        (0..panes.len())
            .map(|i| format!("[s{i}]"))
            .collect::<String>()
    );
    if matches!(layout["bg"].as_str(), Some("blur" | "blur_dark")) {
        let dark = if layout["bg"] == "blur_dark" {
            ",eq=brightness=-0.22:saturation=1.1"
        } else {
            ""
        };
        graph += &format!(
            ";[bg]scale={}:{}:force_original_aspect_ratio=increase,\
             crop={}:{},gblur=sigma=8,scale={w}:{h}{dark},setsar=1[b0]",
            even(w as f64 / 4.0),
            even(h as f64 / 4.0),
            even(w as f64 / 4.0),
            even(h as f64 / 4.0)
        );
    } else {
        let color = if layout["bg"] == "color" {
            layout["color"].as_str().unwrap_or("black")
        } else {
            "black"
        };
        graph +=
            &format!(";[bg]nullsink;color=c={color}:s={w}x{h}:r=30:d={duration:.6},settb=AVTB[b0]");
    }
    let border = py_round(num(layout.get("border")).unwrap_or(0.0) * w as f64 / 1080.0);
    for (i, pane) in panes.iter().enumerate() {
        let keys = pane
            .get("track")
            .and_then(|track| track.get("keys"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let src = if keys.is_empty() {
            pane["src"].clone()
        } else {
            keys[0].clone()
        };
        let dst = &pane["dst"];
        let rw = even(sw as f64 * num(src.get("w")).unwrap_or(0.0));
        let rh = even(sh as f64 * num(src.get("h")).unwrap_or(0.0));
        let mut sx = ((sw as f64 * num(src.get("x")).unwrap_or(0.0) / 2.0) as i64 * 2).to_string();
        let mut sy = ((sh as f64 * num(src.get("y")).unwrap_or(0.0) / 2.0) as i64 * 2).to_string();
        if !keys.is_empty() {
            let x_points: Vec<(f64, f64)> = keys
                .iter()
                .map(|k| {
                    (
                        num(k.get("t")).unwrap_or(0.0),
                        ((sw - rw) as f64).min(num(k.get("x")).unwrap_or(0.0) * sw as f64),
                    )
                })
                .collect();
            let y_points: Vec<(f64, f64)> = keys
                .iter()
                .map(|k| {
                    (
                        num(k.get("t")).unwrap_or(0.0),
                        ((sh - rh) as f64).min(num(k.get("y")).unwrap_or(0.0) * sh as f64),
                    )
                })
                .collect();
            sx = format!(
                "'{}'",
                face::bounded_path_expression(&x_points, (sw - rw) as f64)
            );
            sy = format!(
                "'{}'",
                face::bounded_path_expression(&y_points, (sh - rh) as f64)
            );
        }
        let mut dw = even(w as f64 * num(dst.get("w")).unwrap_or(0.0));
        let mut dh = even(h as f64 * num(dst.get("h")).unwrap_or(0.0));
        let mut dx = (w as f64 * num(dst.get("x")).unwrap_or(0.0) / 2.0) as i64 * 2;
        let mut dy = (h as f64 * num(dst.get("y")).unwrap_or(0.0) / 2.0) as i64 * 2;
        if pane["shape"] == "circle" {
            let side = dw.min(dh);
            dx += ((dw - side) / 4) * 2;
            dy += ((dh - side) / 4) * 2;
            dw = side;
            dh = side;
        }
        if pane.get("fit").and_then(Value::as_str) == Some("contain") {
            let fit = (dw as f64 / rw as f64).min(dh as f64 / rh as f64);
            let fw = even(rw as f64 * fit);
            let fh = even(rh as f64 * fit);
            dx += (dw - fw) / 2;
            dy += (dh - fh) / 2;
            dw = fw;
            dh = fh;
        }
        let r = (py_round(
            num(pane.get("radius")).unwrap_or_else(|| num(layout.get("radius")).unwrap_or(0.0))
                * w as f64
                / 1080.0,
        ) as f64)
            .min(dw as f64 / 2.0)
            .min(dh as f64 / 2.0);
        graph += &format!(
            ";[s{i}]crop={rw}:{rh}:{sx}:{sy},\
             scale={dw}:{dh}:force_original_aspect_ratio=increase:force_divisible_by=2:flags=lanczos,\
             crop={dw}:{dh},setsar=1"
        );
        if micro_zoom && pane["label"] == "gameplay" {
            graph += ",";
            graph += &punch_filter(dw, dh);
        }
        if pane["shape"] == "rect" && r == 0.0 {
            if border != 0 {
                graph += &format!(
                    ",pad={}:{}:{border}:{border}:color={}",
                    dw + border * 2,
                    dh + border * 2,
                    layout["border_color"].as_str().unwrap_or("#ffffff")
                );
            }
            graph += &format!(
                "[a{i}];[b{i}][a{i}]overlay={}:{}:eof_action=repeat{overlay_format}[b{}]",
                dx - border,
                dy - border,
                i + 1
            );
            continue;
        }
        graph += &format!(",format=rgba[p{i}]");
        let mask = directory.join(format!("mask-{i}.png"));
        write_png(
            &mask,
            dw,
            dh,
            false,
            &shape_mask(dw, dh, pane["shape"] == "circle", r),
        )?;
        let dir_name = directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        graph += &format!(
            ";movie={dir_name}/mask-{i}.png,format=gray[m{i}];\
             [p{i}]split[pc{i}][pa{i}];[pa{i}]alphaextract[alpha{i}];\
             [alpha{i}][m{i}]blend=all_mode=multiply[mask{i}];[pc{i}][mask{i}]alphamerge[a{i}]"
        );
        let mut base = format!("b{i}");
        if border != 0 {
            let bw = dw + border * 2;
            let bh = dh + border * 2;
            let (red, green, blue) = hex_rgb(layout["border_color"].as_str().unwrap_or("#ffffff"));
            let shape = shape_mask(
                bw,
                bh,
                pane["shape"] == "circle",
                if r > 0.0 { r + border as f64 } else { 0.0 },
            );
            let mut pixels = vec![0u8; (bw * bh * 4) as usize];
            for (index, alpha_value) in shape.iter().enumerate() {
                pixels[index * 4] = red;
                pixels[index * 4 + 1] = green;
                pixels[index * 4 + 2] = blue;
                pixels[index * 4 + 3] = *alpha_value;
            }
            write_png(
                &directory.join(format!("border-{i}.png")),
                bw,
                bh,
                true,
                &pixels,
            )?;
            graph += &format!(
                ";movie={dir_name}/border-{i}.png,format=rgba[br{i}];\
                 [{base}][br{i}]overlay={}:{}:eof_action=repeat{overlay_format}[back{i}]",
                dx - border,
                dy - border
            );
            base = format!("back{i}");
        }
        graph += &format!(
            ";[{base}][a{i}]overlay={dx}:{dy}:eof_action=repeat{overlay_format}[b{}]",
            i + 1
        );
    }
    graph += &format!(";[b{}]", panes.len());
    if layout["motion"] != "none" {
        let fraction = format!("clip(t/{duration:.6},0,1)");
        if matches!(layout["motion"].as_str(), Some("pan_left" | "pan_right")) {
            let pw = even(w as f64 * 1.12);
            let ph = even(h as f64 * 1.12);
            let pan = if layout["motion"] == "pan_left" {
                format!("(1-{fraction})")
            } else {
                fraction
            };
            graph += &format!(
                "scale={pw}:{ph}:flags=lanczos,\
                 crop={w}:{h}:x='floor((iw-ow)*({pan})/2)*2':y='(ih-oh)/2',"
            );
        } else {
            let zoom = match layout["motion"].as_str() {
                Some("zoom_in") => format!("1+0.12*{fraction}"),
                Some("zoom_out") => format!("1.12-0.12*{fraction}"),
                _ => "1+0.06*(0.5-0.5*cos(2*PI*t/1.5))".to_string(),
            };
            graph += &format!(
                "scale=w='ceil({w}*({zoom})/2)*2':h='ceil({h}*({zoom})/2)*2':eval=frame,\
                 crop={w}:{h},"
            );
        }
    }
    Ok(graph + "null")
}

/// Opsi `filter_graph` (keyword asli).
pub struct FilterOptions<'a> {
    pub ass_name: Option<&'a str>,
    pub x_expr: Option<&'a str>,
    pub size: (i64, i64),
    pub scaled_size: Option<(i64, i64)>,
    pub y: f64,
    pub split: Option<&'a Value>,
    pub source_size: Option<(i64, i64)>,
    pub rect: Option<&'a Value>,
    pub fontsdir: Option<&'a str>,
    pub layout: Option<&'a Value>,
    pub mask_dir: Option<&'a Path>,
    pub duration: f64,
    pub alpha: bool,
    pub transform: Option<&'a Value>,
    pub overlay: &'a str,
    pub crop_keys: Option<&'a Value>,
    pub crop_time: &'a str,
    pub crop_zoom: f64,
    pub micro_zoom: bool,
}

impl Default for FilterOptions<'_> {
    fn default() -> Self {
        FilterOptions {
            ass_name: None,
            x_expr: None,
            size: (OUT_W, OUT_H),
            scaled_size: None,
            y: 0.5,
            split: None,
            source_size: None,
            rect: None,
            fontsdir: None,
            layout: None,
            mask_dir: None,
            duration: 1.0,
            alpha: false,
            transform: None,
            overlay: "",
            crop_keys: None,
            crop_time: "t",
            crop_zoom: 1.0,
            micro_zoom: false,
        }
    }
}

/// Padanan `filter_graph`.
pub fn filter_graph(mode: &str, options: &FilterOptions) -> Result<String> {
    let (w, h) = options.size;
    let mut tail = String::new();
    if let Some(ass_name) = options.ass_name {
        // Escape parser filtergraph + opsi subtitles; path relatif.
        fn escaped(value: &str) -> String {
            let value = value
                .replace('\\', "\\\\")
                .replace(':', "\\:")
                .replace('\'', "\\'");
            value
                .chars()
                .flat_map(|char| {
                    if matches!(char, '\\' | '\'' | '[' | ']' | ',' | ';') {
                        vec!['\\', char]
                    } else {
                        vec![char]
                    }
                })
                .collect()
        }
        tail += &format!(",subtitles={}", escaped(ass_name));
        if let Some(fontsdir) = options.fontsdir {
            tail += &format!(":fontsdir={}", escaped(fontsdir));
        }
    }
    tail += if options.alpha {
        ",format=yuva420p"
    } else {
        ",format=yuv420p"
    };
    // Overlay media di antara video reframe dan burn subtitle (terakhir).
    tail = if !options.overlay.is_empty() {
        format!(
            ",fps=30,setsar=1[ovin];{};[ovout]{}",
            options.overlay,
            &tail[1..]
        )
    } else {
        ",fps=30,setsar=1".to_string() + &tail
    };
    if options.micro_zoom && mode != "layout" {
        tail = ",".to_string() + &punch_filter(w, h) + &tail;
    }

    if mode == "layout" {
        let (Some(source_size), Some(mask_dir)) = (options.source_size, options.mask_dir) else {
            return Err(Error::value(
                "layout needs source dimensions, mask directory and positive duration",
            ));
        };
        if !options.duration.is_finite() || options.duration <= 0.0 {
            return Err(Error::value(
                "layout needs source dimensions, mask directory and positive duration",
            ));
        }
        let layout = layout_settings(options.layout)?;
        return Ok(layout_graph(
            &layout,
            options.size,
            source_size,
            mask_dir,
            options.duration,
            options.alpha,
            options.micro_zoom,
        )? + &tail
            + "[v]");
    }
    if mode == "split" && w <= h {
        let layout = split_settings(options.split)?;
        let Some((sw, sh)) = options.source_size else {
            return Err(Error::value("split layout needs source dimensions"));
        };
        let ha = (2).max(
            (h - 2).min(py_round(h as f64 * num(layout.get("ratio")).unwrap_or(0.35) / 2.0) * 2),
        );
        let mut graph = "[0:v]split=2[sa][sb]".to_string();
        for (key, height) in [("a", ha), ("b", h - ha)] {
            let rect = &layout[key];
            let rw = (2).max((sw as f64 * num(rect.get("w")).unwrap_or(0.0) / 2.0) as i64 * 2);
            let rh = (2).max((sh as f64 * num(rect.get("h")).unwrap_or(0.0) / 2.0) as i64 * 2);
            let x = (sw as f64 * num(rect.get("x")).unwrap_or(0.0) / 2.0) as i64 * 2;
            let y_px = (sh as f64 * num(rect.get("y")).unwrap_or(0.0) / 2.0) as i64 * 2;
            graph += &format!(
                ";[s{key}]crop={rw}:{rh}:{x}:{y_px},\
                 scale={w}:{height}:force_original_aspect_ratio=increase:force_divisible_by=2:flags=lanczos,\
                 crop={w}:{height},setsar=1[p{key}]"
            );
        }
        let order = if truthy(layout.get("swap")) {
            "[pb][pa]"
        } else {
            "[pa][pb]"
        };
        return Ok(graph + &format!(";{order}vstack=inputs=2{tail}[v]"));
    }
    if mode == "source" {
        return Ok(format!("[0:v]crop=trunc(iw/2)*2:trunc(ih/2)*2{tail}[v]"));
    }
    if mode == "scale" {
        return Ok(format!("[0:v]scale={w}:{h}:flags=lanczos{tail}[v]"));
    }
    let crop_keys: Vec<Value> = options
        .crop_keys
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let animated = crop_keys
        .iter()
        .any(|k| k.as_array().is_some_and(|items| items.len() == 4));
    if matches!(mode, "manual" | "face" | "center" | "blur") && animated {
        let Some((sw, sh)) = options.source_size else {
            return Err(Error::value("animated crop needs source dimensions"));
        };
        let base = if mode == "blur" {
            (w as f64 / sw as f64).min(h as f64 / sh as f64)
        } else {
            (w as f64 / sw as f64).max(h as f64 / sh as f64)
        };
        let keys_value = Value::Array(crop_keys.clone());
        let values: Vec<String> = [1usize, 2, 3]
            .iter()
            .map(|axis| {
                face::crop_value_expression(Some(&keys_value), *axis, options.y, options.crop_zoom)
                    .map(|expr| expr.replace("t-", &format!("({})-", options.crop_time)))
            })
            .collect::<Result<Vec<_>>>()?;
        let (x, cy, z) = (&values[0], &values[1], &values[2]);
        let width = format!("ceil({}*({z})/2)*2", face::py_repr_f64(sw as f64 * base));
        let height = format!("ceil({}*({z})/2)*2", face::py_repr_f64(sh as f64 * base));
        let max_zoom = crop_keys
            .iter()
            .map(|k| {
                k.as_array()
                    .filter(|items| items.len() == 4)
                    .and_then(|items| items[3].as_f64())
                    .unwrap_or(options.crop_zoom)
            })
            .fold(f64::MIN, f64::max);
        if mode == "blur" {
            let max_w = (sw as f64 * base * max_zoom / 2.0).ceil() as i64 * 2;
            let max_h = (sh as f64 * base * max_zoom / 2.0).ceil() as i64 * 2;
            return Ok(format!(
                "[0:v]split=2[bg][fg];\
                 [bg]scale={}:{}:force_original_aspect_ratio=increase,\
                 crop={}:{},gblur=sigma=8,scale={w}:{h}[bgb];\
                 [fg]format=rgba,scale=w='{width}':h='{height}':eval=frame:flags=lanczos,\
                 pad={max_w}:{max_h}:0:0:color=black@0:eval=frame[fgd];\
                 [bgb][fgd]overlay=x='floor(({w}-({width}))*({x})/2)*2':\
                 y='floor(({h}-({height}))*({cy})/2)*2':eval=frame{tail}[v]",
                w / 8 * 2,
                h / 8 * 2,
                w / 8 * 2,
                h / 8 * 2
            ));
        }
        return Ok(format!(
            "[0:v]scale=w='{width}':h='{height}':eval=frame:flags=lanczos,\
             pad={}:{}:0:0:eval=frame,\
             crop={w}:{h}:x='floor(clip(({x})*({width})-ow/2,0,({width})-ow)/2)*2':\
             y='floor((({height})-oh)*({cy})/2)*2'{tail}[v]",
            (sw as f64 * base * max_zoom / 2.0).ceil() as i64 * 2,
            (sh as f64 * base * max_zoom / 2.0).ceil() as i64 * 2
        ));
    }
    if matches!(mode, "center" | "face" | "manual") {
        if let Some((sw, sh)) = options.scaled_size {
            return Ok(format!(
                "[0:v]scale={sw}:{sh}:flags=lanczos,\
             crop={w}:{h}:x='{}':y={:.3}{tail}[v]",
                options.x_expr.unwrap_or("(iw-ow)/2"),
                (sh - h) as f64 * options.y
            ));
        }
    }
    if matches!(mode, "face" | "manual") {
        if let Some(x_expr) = options.x_expr {
            return Ok(format!(
                "[0:v]scale=-2:{h}:flags=lanczos,crop={w}:{h}:x='{x_expr}':y=0{tail}[v]"
            ));
        }
    }
    if mode == "center" {
        return Ok(format!(
            "[0:v]scale={w}:{h}:force_original_aspect_ratio=increase:flags=lanczos,\
             crop={w}:{h}{tail}[v]"
        ));
    }
    if mode == "transform" {
        let Some(source_size) = options.source_size else {
            return Err(Error::value("transform needs source dimensions"));
        };
        let t = transform_settings(options.transform)?;
        let (x, y_px, fw, fh) = transform_box(
            source_size.0 as f64,
            source_size.1 as f64,
            w as f64,
            h as f64,
            &t,
        );
        let overlay = format!(
            "overlay={x}:{y_px}{}",
            if options.alpha { ":format=auto" } else { "" }
        );
        if t["bg"] == "black" {
            return Ok(format!(
                "color=c=black:s={w}x{h}:r=30:d={:.6},settb=AVTB[bgb];\
                 [0:v]settb=AVTB,scale={fw}:{fh}:flags=lanczos[fgd];\
                 [bgb][fgd]{overlay}:shortest=1{tail}[v]",
                options.duration
            ));
        }
        return Ok(format!(
            "[0:v]split=2[bg][fg];\
             [bg]scale={}:{}:force_original_aspect_ratio=increase,\
             crop={}:{},gblur=sigma=8,scale={w}:{h}[bgb];\
             [fg]scale={fw}:{fh}:flags=lanczos[fgd];\
             [bgb][fgd]{overlay}{tail}[v]",
            w / 8 * 2,
            h / 8 * 2,
            w / 8 * 2,
            h / 8 * 2
        ));
    }
    let mut foreground = String::new();
    if mode == "free" {
        let box_ = crop_rect(options.rect)?;
        let Some((sw, sh)) = options.source_size else {
            return Err(Error::value("free crop needs source dimensions"));
        };
        let rw = (2).max((sw as f64 * num(box_.get("w")).unwrap_or(0.0) / 2.0) as i64 * 2);
        let rh = (2).max((sh as f64 * num(box_.get("h")).unwrap_or(0.0) / 2.0) as i64 * 2);
        let x = (sw as f64 * num(box_.get("x")).unwrap_or(0.0) / 2.0) as i64 * 2;
        let y_px = (sh as f64 * num(box_.get("y")).unwrap_or(0.0) / 2.0) as i64 * 2;
        foreground = format!("crop={rw}:{rh}:{x}:{y_px},");
    }
    Ok(format!(
        "[0:v]split=2[bg][fg];\
         [bg]scale={}:{}:force_original_aspect_ratio=increase,\
         crop={}:{},gblur=sigma=8,scale={w}:{h}[bgb];\
         [fg]{foreground}scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos[fgd];\
         [bgb][fgd]overlay=(W-w)/2:(H-h)/2{}{tail}[v]",
        w / 8 * 2,
        h / 8 * 2,
        w / 8 * 2,
        h / 8 * 2,
        if options.alpha { ":format=auto" } else { "" }
    ))
}

fn clock_seconds(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    Some(
        parts[0].parse::<i64>().ok()? as f64 * 3600.0
            + parts[1].parse::<i64>().ok()? as f64 * 60.0
            + parts[2].parse::<f64>().ok()?,
    )
}

/// Opsi `render` (keyword asli).
pub struct RenderCall<'a> {
    pub on_progress: Option<&'a (dyn Fn(f64) + Sync)>,
    pub cancel: Option<&'a AtomicBool>,
    pub extra_inputs: &'a [ExtraInput],
    pub audio_label: Option<&'a str>,
    pub total_duration: Option<f64>,
    pub container: &'a str,
    pub alpha: bool,
    pub export: Option<&'a Value>,
    pub cpu: bool,
}

impl Default for RenderCall<'_> {
    fn default() -> Self {
        RenderCall {
            on_progress: None,
            cancel: None,
            extra_inputs: &[],
            audio_label: None,
            total_duration: None,
            container: "mp4",
            alpha: false,
            export: None,
            cpu: false,
        }
    }
}

/// Bangun argumen ffmpeg `render` persis asli (script graph sebagai
/// placeholder path). Dipakai differential lawan Python.
#[allow(clippy::too_many_arguments)]
pub fn render_command(
    ffmpeg: &Path,
    video: &Path,
    out_name: &str,
    start: f64,
    duration: f64,
    script: &Path,
    extra_inputs: &[ExtraInput],
    audio_label: Option<&str>,
    export: &Value,
    alpha: bool,
    hardware: Option<&str>,
) -> Vec<String> {
    let mut command: Vec<String> = vec![
        config::path_str(ffmpeg),
        "-hide_banner".into(),
        "-nostdin".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-ss".into(),
        format!("{start:.3}"),
        "-t".into(),
        format!("{duration:.3}"),
        "-i".into(),
        config::path_str(&config::resolve_path(video)),
    ];
    for (path, args) in extra_inputs {
        command.extend(args.iter().cloned());
        command.push("-i".into());
        command.push(config::path_str(&config::resolve_path(path)));
    }
    command.extend([
        "-map".into(),
        "[v]".into(),
        "-map".into(),
        audio_label.unwrap_or("0:a?").to_string(),
    ]);
    command.extend(export_settings::encoding(export, alpha, hardware));
    command.extend([
        "-b:a".into(),
        "192k".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
    ]);
    if matches!(export["container"].as_str(), Some("mp4" | "mov")) {
        command.extend(["-movflags".into(), "+faststart".into()]);
    }
    // FFmpeg 2026 menghapus filter_complex_script; sintaks slash
    // membaca opsi dari file (asli).
    command.extend([
        "-/filter_complex".into(),
        config::path_str(&config::resolve_path(script)),
    ]);
    command.push(out_name.to_string());
    command
}

/// Padanan `render`: satu pass ffmpeg, progress pipe, retry CPU
/// bila encoder GPU gagal sebelum frame pertama.
pub fn render(
    video: &Path,
    out_path: &Path,
    start: f64,
    duration: f64,
    graph: &str,
    call: &RenderCall,
) -> Result<()> {
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
        }
    }
    let value = match call.export {
        Some(export) => export_settings::settings(Some(export))?,
        None => export_settings::settings(Some(&export_settings::legacy(call.container)))?,
    };
    let hardware = if call.cpu {
        None
    } else {
        gpu::encoder(value["codec"].as_str().unwrap_or(""))
    };
    let parent = out_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let script = parent.join(format!(
        "graph-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let outcome = render_inner(
        video,
        out_path,
        start,
        duration,
        graph,
        call,
        &value,
        hardware.as_deref(),
        &script,
        &parent,
    );
    let _ = std::fs::remove_file(&script);
    match outcome {
        Ok(()) => {
            if let Some(on_progress) = call.on_progress {
                on_progress(1.0);
            }
            Ok(())
        }
        Err((error, saw_time, errors)) => {
            let _ = std::fs::remove_file(out_path);
            let gpu_failed =
                hardware.is_some() && !saw_time && error.to_string() != "cancelled" && {
                    let joined = errors.join("\n").to_lowercase();
                    [
                        "nvenc",
                        "qsv",
                        "amf",
                        "error while opening encoder",
                        "no capable devices",
                    ]
                    .iter()
                    .any(|needle| joined.contains(needle))
                };
            if gpu_failed {
                eprintln!(
                    "GPU encoder {} failed; retrying on CPU: {error}",
                    hardware.as_deref().unwrap_or("")
                );
                let retry = RenderCall {
                    cpu: true,
                    export: Some(&value),
                    ..RenderCall {
                        on_progress: call.on_progress,
                        cancel: call.cancel,
                        extra_inputs: call.extra_inputs,
                        audio_label: call.audio_label,
                        total_duration: call.total_duration,
                        container: call.container,
                        alpha: call.alpha,
                        export: None,
                        cpu: false,
                    }
                };
                return render(video, out_path, start, duration, graph, &retry);
            }
            Err(error)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inner(
    video: &Path,
    out_path: &Path,
    start: f64,
    duration: f64,
    graph: &str,
    call: &RenderCall,
    value: &Value,
    hardware: Option<&str>,
    script: &Path,
    parent: &Path,
) -> std::result::Result<(), (Error, bool, Vec<String>)> {
    std::fs::write(script, graph).map_err(|e| (Error::io(script, &e), false, Vec::new()))?;
    let ffmpeg = config::ffmpeg().map_err(|e| (e, false, Vec::new()))?;
    let out_name = out_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let command = render_command(
        &ffmpeg,
        video,
        &out_name,
        start,
        duration,
        script,
        call.extra_inputs,
        call.audio_label,
        value,
        call.alpha,
        hardware,
    );
    let args: Vec<OsString> = command.iter().map(OsString::from).collect();
    let mut child = std::process::Command::new(&args[0])
        .args(&args[1..])
        .current_dir(parent)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            (
                Error::Runtime(format!("{}: {e}", args[0].to_string_lossy())),
                false,
                Vec::new(),
            )
        })?;
    // stdout+stderr digabung asli (STDOUT); di sini dua thread ke
    // channel berbatas 64 baris (ADR-016), cancel dipoll 50 ms.
    let (sender, receiver) = std::sync::mpsc::sync_channel::<String>(64);
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let sender = sender.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines() {
                match line {
                    Ok(line) => {
                        if sender.send(line).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
    }
    drop(sender);
    let mut errors: Vec<String> = Vec::new();
    let mut saw_time = false;
    let mut cancelled = false;
    loop {
        if call.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            cancelled = true;
            let _ = child.kill();
            break;
        }
        match receiver.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(raw) => {
                let line = raw.trim();
                if let Some(rest) = line.strip_prefix("out_time=") {
                    saw_time = true;
                    if let (Some(seconds), Some(on_progress)) =
                        (clock_seconds(rest), call.on_progress)
                    {
                        let total = call.total_duration.unwrap_or(duration);
                        if total > 0.0 {
                            on_progress((seconds / total).clamp(0.0, 0.99));
                        }
                    }
                }
                let progress_line = !line.is_empty()
                    && line.split_once('=').is_some_and(|(key, value)| {
                        !key.is_empty()
                            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                            && !value.chars().any(char::is_whitespace)
                    });
                if !line.is_empty() && !progress_line {
                    errors.push(line.to_string());
                    if errors.len() > 10 {
                        errors.remove(0);
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    // Drain sisa baris yang sudah antre.
                    while let Ok(raw) = receiver.try_recv() {
                        let line = raw.trim();
                        if line.starts_with("out_time=") {
                            saw_time = true;
                        }
                    }
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait();
    if cancelled || call.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err((Error::Runtime("cancelled".to_string()), saw_time, errors));
    }
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            let detail = if errors.is_empty() {
                "no output".to_string()
            } else {
                errors.join("\n")
            };
            Err((
                Error::Runtime(format!(
                    "ffmpeg exited with {}:\n{detail}",
                    status.code().unwrap_or(-1)
                )),
                saw_time,
                errors,
            ))
        }
        Err(error) => Err((Error::Runtime(error.to_string()), saw_time, errors)),
    }
}

/// Padanan `volume_keys_settings`.
pub fn volume_keys_settings(value: Option<&Value>) -> Result<Value> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(json!([]));
    };
    let Some(items) = value.as_array().filter(|items| items.len() <= 200) else {
        return Err(Error::value("volume_keys needs at most 200 keys"));
    };
    let mut keys = Vec::new();
    for key in items {
        let valid = key.as_object().is_some_and(|map| {
            map.len() == 2
                && map.contains_key("t")
                && map.contains_key("gain")
                && num(map.get("t")).is_some()
                && num(map.get("gain")).is_some()
        });
        if !valid {
            return Err(Error::value("volume key needs finite t and gain"));
        }
        let t = num(key.get("t")).unwrap();
        let gain = num(key.get("gain")).unwrap();
        if t < 0.0 || !(0.0..=2.0).contains(&gain) {
            return Err(Error::value(
                "volume key needs source time >= 0 and gain 0..2",
            ));
        }
        keys.push(json!({"t": t, "gain": gain}));
    }
    keys.sort_by(|a, b| {
        num(a.get("t"))
            .unwrap_or(0.0)
            .total_cmp(&num(b.get("t")).unwrap_or(0.0))
    });
    if keys.windows(2).any(|pair| {
        num(pair[1].get("t")).unwrap_or(0.0) - num(pair[0].get("t")).unwrap_or(0.0) < 0.001 - 1e-9
    }) {
        return Err(Error::value(
            "volume keys need distinct times, at least 0.001s apart",
        ));
    }
    Ok(Value::Array(keys))
}

/// Padanan `volume_filters`: gain sumber sebelum cuts.
pub fn volume_filters(keys: &[Value], start: f64) -> String {
    let mut terms = Vec::new();
    for (i, pair) in keys.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        let x = num(a.get("t")).unwrap_or(0.0) - start;
        let y = num(b.get("t")).unwrap_or(0.0) - start;
        let gain = format!(
            "({:.9}+({:.9})*(t-({x:.9}))/{:.9}-1)",
            num(a.get("gain")).unwrap_or(0.0),
            num(b.get("gain")).unwrap_or(0.0) - num(a.get("gain")).unwrap_or(0.0),
            num(b.get("t")).unwrap_or(0.0) - num(a.get("t")).unwrap_or(0.0)
        );
        terms.push(format!(
            "{gain}*gte(t,{x:.9})*{}(t,{y:.9})",
            if i == keys.len() - 2 { "lte" } else { "lt" }
        ));
    }
    if keys.len() == 1 {
        terms = vec![format!(
            "({:.9})*eq(t,{:.9})",
            num(keys[0].get("gain")).unwrap_or(0.0) - 1.0,
            num(keys[0].get("t")).unwrap_or(0.0) - start
        )];
    }
    // ponytail: <= 12 interval linear per filter, <= 200 key (asli).
    terms
        .chunks(12)
        .map(|chunk| format!("volume='1+{}':eval=frame", chunk.join("+")))
        .collect::<Vec<_>>()
        .join(",")
}

/// Padanan `_timeline_graph`.
pub fn timeline_graph(
    video: &Path,
    info: &VideoInfo,
    tl: &Value,
    plan: &Value,
    volume_keys: &[Value],
) -> Result<(String, Vec<ExtraInput>)> {
    let (mut inputs, mut chains) = (Vec::new(), Vec::new());
    let fps = num(plan.get("fps")).unwrap_or(30.0);
    let sw = info.width / 2 * 2;
    let sh = info.height / 2 * 2;
    let audible = media::has_audio(video).unwrap_or(false);
    let main_muted = tl["tracks"]
        .as_array()
        .and_then(|tracks| tracks.iter().find(|t| t["id"] == "trk_main"))
        .is_some_and(|t| truthy(t.get("muted")));
    let runs = plan["runs"].as_array().cloned().unwrap_or_default();
    let (mut previous_v, mut previous_a): (Option<String>, Option<String>) = (None, None);
    for (run_index, run) in runs.iter().enumerate() {
        let i = run["i"].as_i64().unwrap_or(0);
        let segment = tl["segments"]
            .as_array()
            .and_then(|segments| segments.get(i as usize))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let index = inputs.len() as i64 + 1;
        let frames = run["frames"].as_i64().unwrap_or(0);
        let seconds = frames as f64 / fps;
        inputs.push((
            video.to_path_buf(),
            vec![
                "-ss".to_string(),
                format!("{:.9}", num(segment.get("src_start")).unwrap_or(0.0)),
                "-t".to_string(),
                format!(
                    "{:.9}",
                    num(segment.get("src_end")).unwrap_or(0.0)
                        - num(segment.get("src_start")).unwrap_or(0.0)
                ),
            ],
        ));
        let effect = match segment["effect"].as_str().unwrap_or("none") {
            "vivid" => ",eq=contrast=1.08:saturation=1.2".to_string(),
            "flash" => ",fade=t=in:st=0:d=0.15:color=white".to_string(),
            "slow_zoom" => format!(
                ",settb=expr=1/{fps:.8},zoompan=z='1+0.08*on/{frames}':x='iw/2-iw/zoom/2':\
                 y='ih/2-ih/zoom/2':d=1:s={sw}x{sh}:fps={fps:.8},settb=AVTB"
            ),
            "shake" => format!(
                ",crop=iw-16:ih-16:x='8+8*sin(t*60)*lt(t,0.4)':\
                 y='8+8*cos(t*53)*lt(t,0.4)',scale={sw}:{sh}"
            ),
            _ => String::new(),
        };
        chains.push(format!(
            "[{index}:v]setpts=(PTS-STARTPTS)/{},fps={fps:.8},settb=AVTB,\
             tpad=stop=-1:stop_mode=clone,trim=end_frame={frames},\
             scale={sw}:{sh},setsar=1,format=yuv420p{effect}[rv{i}]",
            py_g(num(segment.get("speed")).unwrap_or(1.0))
        ));
        let gain = if truthy(segment.get("mute")) || main_muted {
            0.0
        } else {
            num(segment.get("volume")).unwrap_or(1.0)
        };
        let source = if audible {
            format!("[{index}:a]")
        } else {
            "anullsrc=r=48000:cl=stereo,".to_string()
        };
        let volume = if audible && !volume_keys.is_empty() {
            volume_filters(volume_keys, num(segment.get("src_start")).unwrap_or(0.0))
        } else {
            String::new()
        };
        chains.push(format!(
            "{source}{}aresample=48000,\
             aformat=sample_fmts=fltp:channel_layouts=stereo,asetpts=PTS-STARTPTS,\
             atempo={},volume={},apad,atrim=end={seconds:.9}[ra{i}]",
            if volume.is_empty() {
                String::new()
            } else {
                volume + ","
            },
            py_g(num(segment.get("speed")).unwrap_or(1.0)),
            py_g(gain)
        ));
        let (mut v, mut a) = (format!("rv{i}"), format!("ra{i}"));
        let gap = num(run.get("gap")).unwrap_or(0.0);
        if gap != 0.0 {
            chains.push(format!(
                "color=black:s={sw}x{sh}:r={fps:.8}:d={gap:.9},trim=end_frame={},settb=AVTB[gv{i}]",
                (gap * fps + 0.5).floor() as i64
            ));
            chains.push(format!(
                "anullsrc=r=48000:cl=stereo,atrim=end={gap:.9}[ga{i}]"
            ));
            chains.push(format!(
                "[gv{i}][ga{i}][{v}][{a}]concat=n=2:v=1:a=1[rgv{i}][rga{i}]"
            ));
            v = format!("rgv{i}");
            a = format!("rga{i}");
        }
        if let (Some(prev_v), Some(prev_a)) = (&previous_v, &previous_a) {
            let fade = num(runs[run_index - 1].get("fade")).unwrap_or(0.0);
            if fade != 0.0 {
                let prev_segment = tl["segments"]
                    .as_array()
                    .and_then(|segments| {
                        segments.get(runs[run_index - 1]["i"].as_i64().unwrap_or(0) as usize)
                    })
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let transition = prev_segment
                    .get("transition_out")
                    .and_then(|t| t.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("none");
                chains.push(format!(
                    "[{prev_v}][{v}]xfade=transition={transition}:duration={fade:.9}:\
                     offset={:.9}[jv{i}]",
                    num(run.get("out_start")).unwrap_or(0.0)
                ));
                chains.push(format!(
                    "[{prev_a}][{a}]acrossfade=d={fade:.9}:c1=tri:c2=tri[ja{i}]"
                ));
            } else {
                chains.push(format!(
                    "[{prev_v}][{prev_a}][{v}][{a}]concat=n=2:v=1:a=1[jv{i}][ja{i}]"
                ));
            }
            v = format!("jv{i}");
            a = format!("ja{i}");
        }
        previous_v = Some(v);
        previous_a = Some(a);
    }
    let total = num(plan.get("total")).unwrap_or(0.0);
    chains.push(format!(
        "[{}]trim=end_frame={},setpts=PTS-STARTPTS[tlv]",
        previous_v.unwrap_or_default(),
        py_round(total * fps)
    ));
    chains.push(format!(
        "[{}]apad,atrim=end={total:.9},asetpts=PTS-STARTPTS[tla]",
        previous_a.unwrap_or_default()
    ));
    Ok((chains.join(";") + ";", inputs))
}

pub type ProbeCache = HashMap<String, (f64, bool)>;

fn probe_cached(
    cache: &mut ProbeCache,
    path: &Path,
    fallback_duration: f64,
) -> Result<(f64, bool)> {
    let mtime_ns = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = format!(
        "{}|{mtime_ns}",
        config::path_str(&config::resolve_path(path))
    );
    if let Some(cached) = cache.get(&key) {
        return Ok(*cached);
    }
    let image = path
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
        .is_some_and(|ext| [".png", ".jpg", ".jpeg", ".webp"].contains(&ext.as_str()));
    let value = if image {
        (3.0, false)
    } else if fallback_duration > 0.0 {
        (fallback_duration, media::has_audio(path).unwrap_or(false))
    } else {
        (
            media::probe(path)?.duration,
            media::has_audio(path).unwrap_or(false),
        )
    };
    cache.insert(key, value);
    Ok(value)
}

fn branding_seconds(branding: &Value, key: &str, cache: &mut ProbeCache) -> Result<f64> {
    let section = branding.get(key).cloned().unwrap_or_else(|| json!({}));
    if !truthy(section.get("enabled")) {
        return Ok(0.0);
    }
    let path = PathBuf::from(section["path"].as_str().unwrap_or(""));
    let image = path
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
        .is_some_and(|ext| [".png", ".jpg", ".jpeg", ".webp"].contains(&ext.as_str()));
    if image {
        return Ok(3.0);
    }
    Ok(probe_cached(cache, &path, 0.0)?.0)
}

/// Padanan `_branding_graph`.
#[allow(clippy::too_many_arguments)]
pub fn branding_graph(
    graph: &str,
    branding: &Value,
    video: &Path,
    duration: f64,
    size: (i64, i64),
    probe_cache: Option<&mut ProbeCache>,
    alpha: bool,
    cta_path: Option<&Path>,
    main_audio: bool,
) -> Result<(String, Vec<ExtraInput>, Option<String>, f64)> {
    let outro = branding.get("outro").cloned().unwrap_or_else(|| json!({}));
    let sfx = branding.get("sfx").cloned().unwrap_or_else(|| json!({}));
    let dissolve = truthy(outro.get("enabled")) && outro["transition"] == "dissolve";
    let cta = truthy(outro.get("enabled"))
        && outro
            .get("cta")
            .is_some_and(|cta| truthy(cta.get("enabled")));
    let sounds: Vec<(&str, Value)> = ["hook", "transition", "click"]
        .iter()
        .filter_map(|name| {
            let item = sfx.get(name)?;
            truthy(item.get("enabled")).then(|| (*name, item.clone()))
        })
        .collect();
    let main_gain = num(sfx.get("main_gain")).unwrap_or(1.0);
    let sfx_gain = num(sfx.get("sfx_gain")).unwrap_or(1.0);
    let active = dissolve || cta || !sounds.is_empty() || main_gain != 1.0 || sfx_gain != 1.0;
    if active {
        let mut stripped = Map::new();
        if let Some(map) = branding.as_object() {
            for (key, section) in map {
                let section = match section.as_object() {
                    Some(section) => Value::Object(
                        section
                            .iter()
                            .filter(|(field, _)| field.as_str() != "_range")
                            .map(|(field, value)| (field.clone(), value.clone()))
                            .collect(),
                    ),
                    None => section.clone(),
                };
                stripped.insert(key.clone(), section);
            }
        }
        config::validate_branding(&Value::Object(stripped), None)?;
    }
    let mut owned_cache = ProbeCache::new();
    let cache = match probe_cache {
        Some(cache) => cache,
        None => &mut owned_cache,
    };
    let (mut graph, mut inputs, mut audio, mut total) = legacy_branding_graph(
        graph,
        branding,
        video,
        duration,
        size,
        Some(cache),
        alpha,
        main_audio,
    )?;
    if !active {
        return Ok((graph, inputs, audio, total));
    }
    let intro_duration = branding_seconds(branding, "intro", cache)?;
    let outro_duration = branding_seconds(branding, "outro", cache)?;
    let mut overlap = 0.0;
    if dissolve {
        let (transition, seconds) = vfx::outro_transition_graph(
            duration,
            outro_duration,
            num(outro.get("transition_duration")).unwrap_or(0.75),
            truthy(outro.get("hex")),
            size,
        );
        overlap = seconds;
        let parts: Vec<&str> = ["intro", "main", "outro"]
            .iter()
            .copied()
            .filter(|key| {
                *key == "main"
                    || branding
                        .get(key)
                        .is_some_and(|section| truthy(section.get("enabled")))
            })
            .collect();
        let old = parts
            .iter()
            .map(|key| format!("[{key}v][{key}a]"))
            .collect::<String>()
            + &format!("concat=n={}:v=1:a=1[v][a]", parts.len());
        let tail = if intro_duration != 0.0 {
            ";[introv][introa][joinv][joineda]concat=n=2:v=1:a=1[v][a]"
        } else {
            ";[joinv]null[v];[joineda]anull[a]"
        };
        graph = graph.replace(&old, &(transition + tail));
        total -= overlap;
    }
    let boundary = intro_duration + duration - overlap;
    let mut click_at =
        boundary.max((total - 0.2).min(num(outro.get("click_at")).unwrap_or(total - 1.5)));
    if cta {
        if let Some(cta_path) = cta_path {
            click_at = vfx::cta_ass(
                cta_path,
                size,
                total,
                boundary,
                outro.get("cta").unwrap_or(&json!({})),
                num(outro.get("click_at")),
            )?;
            graph = graph.replace("[v]", "[precta]")
                + &format!(
                    ";[precta]subtitles=filename='{}'[v]",
                    cta_path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                );
        }
    }
    let times: HashMap<&str, f64> = HashMap::from([
        ("hook", intro_duration),
        ("transition", boundary),
        ("click", click_at),
    ]);
    let mut delayed = Vec::new();
    for (name, item) in &sounds {
        inputs.push((
            PathBuf::from(item["path"].as_str().unwrap_or("")),
            Vec::new(),
        ));
        delayed.push((inputs.len() as i64, times[name]));
    }
    if !sounds.is_empty() || main_gain != 1.0 {
        if audio.is_none() {
            if main_audio || media::has_audio(video).unwrap_or(false) {
                audio = Some("[0:a]".to_string());
            } else {
                graph += &format!(";anullsrc=r=48000:cl=stereo,atrim=duration={total:.6}[silent]");
                audio = Some("[silent]".to_string());
            }
        }
        graph += ";";
        graph += &vfx::sfx_mix_graph(
            audio.as_deref().unwrap(),
            &delayed,
            total,
            main_gain,
            sfx_gain,
        )?;
        audio = Some("[vfxa]".to_string());
    }
    Ok((graph, inputs, audio, total))
}

/// Padanan `_legacy_branding_graph`.
#[allow(clippy::too_many_arguments)]
pub fn legacy_branding_graph(
    graph: &str,
    branding: &Value,
    video: &Path,
    duration: f64,
    size: (i64, i64),
    probe_cache: Option<&mut ProbeCache>,
    alpha: bool,
    main_audio: bool,
) -> Result<(String, Vec<ExtraInput>, Option<String>, f64)> {
    let (w, h) = size;
    let mut inputs: Vec<ExtraInput> = Vec::new();
    let mut sections: HashMap<&str, (i64, PathBuf, Value)> = HashMap::new();
    for key in ["watermark", "intro", "outro", "bottom_banner"] {
        let section = branding.get(key).cloned().unwrap_or_else(|| json!({}));
        if truthy(section.get("enabled")) {
            let path = PathBuf::from(section.get("path").and_then(Value::as_str).unwrap_or(""));
            if !path.is_file() {
                return Err(Error::value(format!(
                    "{key} file not found: {}",
                    section.get("path").and_then(Value::as_str).unwrap_or("")
                )));
            }
            let image = key == "outro"
                && path
                    .extension()
                    .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
                    .is_some_and(|ext| [".png", ".jpg", ".jpeg", ".webp"].contains(&ext.as_str()));
            inputs.push((
                path.clone(),
                if image {
                    vec![
                        "-loop".to_string(),
                        "1".to_string(),
                        "-t".to_string(),
                        "3".to_string(),
                    ]
                } else {
                    Vec::new()
                },
            ));
            sections.insert(key, (inputs.len() as i64, path, section));
        }
    }
    if sections.is_empty() {
        return Ok((graph.to_string(), Vec::new(), None, duration));
    }
    let mut graph = graph.strip_suffix("[v]").unwrap_or(graph).to_string() + "[main]";
    let mut main = "main".to_string();
    if let Some((index, _, wm)) = sections.get("watermark") {
        let wm_width = (1).max(py_round(
            w.min(h) as f64 * num(wm.get("scale")).unwrap_or(0.18),
        ));
        let interval = wm.get("_range");
        let enable = interval
            .map(|interval| {
                format!(
                    ":enable='between(t,{:.3},{:.3})'",
                    num(interval.get("start")).unwrap_or(0.0),
                    num(interval.get("end")).unwrap_or(0.0)
                )
            })
            .unwrap_or_default();
        graph += &format!(
            ";[{index}:v]scale={wm_width}:{h}:force_original_aspect_ratio=decrease,\
             format=rgba,colorchannelmixer=aa={}[wm];\
             [main][wm]overlay=x=(W-w)*{}:y=(H-h)*{}:\
             eof_action=repeat{}{enable}[marked]",
            py_g(num(wm.get("opacity")).unwrap_or(0.85)),
            py_g(num(wm.get("x")).unwrap_or(0.95)),
            py_g(num(wm.get("y")).unwrap_or(0.05)),
            if alpha { ":format=auto" } else { "" }
        );
        main = "marked".to_string();
    }
    if let Some((index, _, banner)) = sections.get("bottom_banner") {
        let width = (2)
            .max((w as f64 * num(banner.get("width")).unwrap_or(0.75).min(0.75) / 2.0) as i64 * 2);
        let top = (0.9 - 2.0 / h as f64).min(0.68f64.max(num(banner.get("y")).unwrap_or(0.76)));
        let height = (2).max((h as f64 * (0.9 - top) / 2.0) as i64 * 2);
        let interval = banner.get("_range");
        let enable = interval
            .map(|interval| {
                format!(
                    ":enable='between(t,{:.3},{:.3})'",
                    num(interval.get("start")).unwrap_or(0.0),
                    num(interval.get("end")).unwrap_or(0.0)
                )
            })
            .unwrap_or_default();
        graph += &format!(
            ";[{index}:v]scale={width}:{height}:force_original_aspect_ratio=decrease,format=rgba[banner];\
             [{main}][banner]overlay=x=(W-w)/2:y={}:eof_action=repeat{enable}[bannered]",
            py_round(h as f64 * top)
        );
        main = "bannered".to_string();
    }
    if !sections.contains_key("intro") && !sections.contains_key("outro") {
        return Ok((graph + &format!(";[{main}]null[v]"), inputs, None, duration));
    }
    let mut owned_cache = ProbeCache::new();
    let cache = match probe_cache {
        Some(cache) => cache,
        None => &mut owned_cache,
    };
    let mut parts = Vec::new();
    let mut total = duration;
    for key in ["intro", "main", "outro"] {
        if key != "main" && !sections.contains_key(key) {
            continue;
        }
        let (index, path, seconds) = if key == "main" {
            graph += &format!(";[{main}]setpts=PTS-STARTPTS[mainv]");
            (0i64, video.to_path_buf(), duration)
        } else {
            let (index, path, _) = sections[key].clone();
            let seconds = probe_cached(cache, &path, 0.0)?.0;
            total += seconds;
            graph += &format!(
                ";[{index}:v]scale={w}:{h}:force_original_aspect_ratio=decrease,\
                 pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,fps=30,setsar=1,format=yuv420p,\
                 trim=duration={seconds:.6},setpts=PTS-STARTPTS[{key}v]"
            );
            (index, path, seconds)
        };
        let has_audio = if key == "main" {
            probe_cached(cache, &path, duration)?.1
        } else {
            probe_cached(cache, &path, 0.0)?.1
        };
        if (key == "main" && main_audio) || has_audio {
            graph += &format!(
                ";[{index}:a]aresample=48000,aformat=channel_layouts=stereo,\
                 apad,atrim=duration={seconds:.6},asetpts=PTS-STARTPTS[{key}a]"
            );
        } else {
            graph += &format!(
                ";anullsrc=r=48000:cl=stereo,atrim=duration={seconds:.6},\
                 asetpts=PTS-STARTPTS[{key}a]"
            );
        }
        parts.push(format!("[{key}v][{key}a]"));
    }
    graph += &format!(";{}concat=n={}:v=1:a=1[v][a]", parts.join(""), parts.len());
    Ok((graph, inputs, Some("[a]".to_string()), total))
}

/// Opsi `render_clip` (keyword asli).
pub struct RenderOptions<'a> {
    pub captions: bool,
    pub size: (i64, i64),
    pub style: Option<&'a Value>,
    pub keyframes: Option<&'a Value>,
    pub cancel: Option<&'a AtomicBool>,
    pub zoom: f64,
    pub y: f64,
    pub branding: Option<&'a Value>,
    pub probe_cache: Option<&'a mut ProbeCache>,
    pub split: Option<&'a Value>,
    pub rect: Option<&'a Value>,
    pub layout: Option<&'a Value>,
    pub container: &'a str,
    pub export: Option<&'a Value>,
    pub transform: Option<&'a Value>,
    pub cuts: Option<&'a Value>,
    pub overlays: Option<&'a Value>,
    pub on_progress: Option<&'a (dyn Fn(f64) + Sync)>,
    /// Path model YuNet untuk mode face (pipeline yang resolve).
    pub face_model: Option<&'a Path>,
    /// Folder cache outro generatif (Storage pemanggil).
    pub outro_cache_dir: Option<&'a Path>,
}

impl Default for RenderOptions<'_> {
    fn default() -> Self {
        RenderOptions {
            captions: true,
            size: (OUT_W, OUT_H),
            style: None,
            keyframes: None,
            cancel: None,
            zoom: 1.0,
            y: 0.5,
            branding: None,
            probe_cache: None,
            split: None,
            rect: None,
            layout: None,
            container: "mp4",
            export: None,
            transform: None,
            cuts: None,
            overlays: None,
            on_progress: None,
            face_model: None,
            outro_cache_dir: None,
        }
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn keys_to_value(keys: &[Vec<f64>]) -> Value {
    json!(keys)
}

fn value_to_keys(value: &Value) -> Vec<Vec<f64>> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.as_array().map(|parts| {
                        parts
                            .iter()
                            .map(|part| part.as_f64().unwrap_or(0.0))
                            .collect()
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Padanan `render_clip`.
pub fn render_clip(
    video: &Path,
    info: &VideoInfo,
    clip: &Value,
    words: &[Value],
    out_path: &Path,
    mode: &str,
    options: &mut RenderOptions,
) -> Result<()> {
    let mut size = options.size;
    let mut captions_on = options.captions;
    let mut branding_owned: Option<Value> = options.branding.cloned();
    let mut overlays_owned: Option<Value> = options.overlays.cloned();
    if mode == "source" {
        // ponytail: export plain/source abaikan export.resolution,
        // dimensi sumber dipertahankan (asli).
        size = (info.width / 2 * 2, info.height / 2 * 2);
        captions_on = false;
        branding_owned = Some(json!({}));
        overlays_owned = Some(json!([]));
    }
    let start = num(clip.get("start")).ok_or_else(|| Error::value("'start'"))?;
    let end = num(clip.get("end")).ok_or_else(|| Error::value("'end'"))?;
    let duration = end - start;
    let volume_keys = volume_keys_settings(clip.get("volume_keys"))?;
    let volume_key_items = volume_keys.as_array().cloned().unwrap_or_default();
    let mut cuts: Vec<[f64; 2]> = if duration > 0.0 {
        captions::validate_cuts(options.cuts.or_else(|| clip.get("cuts")), start, end)?
    } else {
        Vec::new()
    };
    let mut rel_cuts: Vec<[f64; 2]> = cuts.iter().map(|c| [c[0] - start, c[1] - start]).collect();
    let mut removed: f64 = cuts.iter().map(|c| c[1] - c[0]).sum();
    let mut kept = duration - removed;
    // Data bg_remove legacy clip sengaja diabaikan (asli).
    let export = match options.export {
        Some(export) => export_settings::settings(Some(export))?,
        None => export_settings::settings(Some(&export_settings::legacy(options.container)))?,
    };
    let container = export["container"].as_str().unwrap_or("mp4").to_string();
    let mut tl: Option<Value> =
        if mode != "source" && clip.get("timeline").is_some_and(|t| !t.is_null()) {
            Some(timeline::settings(
                &clip["timeline"],
                &clip["start"],
                &clip["end"],
            )?)
        } else {
            None
        };
    let mut plan: Option<Value> = None;
    if let Some(timeline_value) = &tl {
        if !cuts.is_empty() || truthy(clip.get("splits")) {
            return Err(Error::value("timeline replaces cuts and splits"));
        }
        match timeline::foldable(timeline_value, Some(&clip["start"]), Some(&clip["end"])) {
            Some(folded) => {
                cuts = folded
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|pair| {
                                pair.as_array().map(|pair| {
                                    [
                                        pair[0].as_f64().unwrap_or(0.0),
                                        pair[1].as_f64().unwrap_or(0.0),
                                    ]
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                tl = None;
                rel_cuts = cuts.iter().map(|c| [c[0] - start, c[1] - start]).collect();
                removed = cuts.iter().map(|c| c[1] - c[0]).sum();
                kept = duration - removed;
            }
            None => {
                // ponytail: timing timeline 30 fps; export 60 fps
                // menggandakan frame (asli).
                let planned = timeline::plan(timeline_value, timeline::PLAN_FPS as f64)?;
                kept = num(planned.get("total")).unwrap_or(0.0);
                plan = Some(planned);
                cuts = Vec::new();
                rel_cuts = Vec::new();
                removed = 0.0;
            }
        }
    }
    if duration <= 0.0 || start < 0.0 {
        return Err(Error::value("clip needs 0 <= start < end"));
    }
    if size.0 < 8 || size.1 < 8 || size.0 % 2 != 0 || size.1 % 2 != 0 {
        return Err(Error::value(
            "output size needs two positive even dimensions >= 8",
        ));
    }
    if options.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Error::Runtime("cancelled".to_string()));
    }
    let (mut zoom, mut y) = (options.zoom, options.y);
    if !matches!(mode, "split" | "free" | "layout" | "transform" | "source")
        && (!zoom.is_finite()
            || !(1.0..=4.0).contains(&zoom)
            || !y.is_finite()
            || !(0.0..=1.0).contains(&y))
    {
        return Err(Error::value("crop needs zoom 1..4 and y 0..1"));
    }
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
        }
    }
    let mut effective = if matches!(
        mode,
        "blur"
            | "center"
            | "face"
            | "manual"
            | "split"
            | "free"
            | "layout"
            | "transform"
            | "source"
    ) {
        mode.to_string()
    } else {
        "blur".to_string()
    };
    let mut keyframes: Vec<Vec<f64>> =
        if matches!(effective.as_str(), "manual" | "face" | "center" | "blur") {
            face::crop_keyframes(options.keyframes)?
        } else {
            Vec::new()
        };
    if let Some(plan_value) = &plan {
        if !keyframes.is_empty() {
            if keyframes.iter().any(|k| k.len() == 4) {
                keyframes = keyframes
                    .into_iter()
                    .map(|k| {
                        if k.len() == 4 {
                            k
                        } else {
                            vec![k[0], k[1], y, zoom]
                        }
                    })
                    .collect();
            }
            let shifted: Vec<Vec<f64>> = keyframes
                .iter()
                .map(|k| {
                    let mut row = vec![k[0] + start];
                    row.extend_from_slice(&k[1..]);
                    row
                })
                .collect();
            keyframes = value_to_keys(&timeline::remap_keys(&keys_to_value(&shifted), plan_value));
        }
    }
    let animated = keyframes.iter().any(|k| k.len() == 4);
    let (w, h) = size;
    let mut layout_owned: Option<Value> = options.layout.cloned();
    if effective == "layout" {
        let mut layout = layout_settings(layout_owned.as_ref())?;
        zoom = 1.0;
        y = 0.5;
        if let Some(plan_value) = &plan {
            if let Some(panes) = layout["panes"].as_array_mut() {
                for pane in panes.iter_mut() {
                    if let Some(keys) = pane
                        .get("track")
                        .and_then(|track| track.get("keys"))
                        .and_then(Value::as_array)
                        .cloned()
                    {
                        let shifted: Vec<Value> = keys
                            .iter()
                            .map(|k| {
                                let mut key = k.clone();
                                key["t"] = json!(num(k.get("t")).unwrap_or(0.0) + start);
                                key
                            })
                            .collect();
                        pane["track"] = json!({
                            "keys": timeline::remap_keys(&Value::Array(shifted), plan_value)
                        });
                    }
                }
            }
        }
        if !rel_cuts.is_empty() {
            if let Some(panes) = layout["panes"].as_array_mut() {
                for pane in panes.iter_mut() {
                    if let Some(keys) = pane
                        .get("track")
                        .and_then(|track| track.get("keys"))
                        .and_then(Value::as_array)
                        .cloned()
                    {
                        let mut deduped: Vec<Value> = Vec::new();
                        for key in keys {
                            let mut key = key;
                            let t = num(key.get("t")).unwrap_or(0.0);
                            key["t"] = json!(t - captions::removed_before(t, &rel_cuts));
                            if let Some(existing) = deduped
                                .iter_mut()
                                .find(|existing| existing["t"] == key["t"])
                            {
                                *existing = key;
                            } else {
                                deduped.push(key);
                            }
                        }
                        pane["track"] = json!({"keys": deduped});
                    }
                }
            }
        }
        layout_owned = Some(layout);
    }
    let mut rect_owned: Option<Value> = options.rect.cloned();
    if effective == "free" {
        rect_owned = Some(crop_rect(rect_owned.as_ref())?);
        zoom = 1.0;
        y = 0.5;
    }
    let mut transform_owned: Option<Value> = options.transform.cloned();
    if effective == "transform" {
        transform_owned = Some(transform_settings(transform_owned.as_ref())?);
        zoom = 1.0;
        y = 0.5;
    }
    let mut split_owned: Option<Value> = options.split.cloned();
    if effective == "split" {
        split_owned = Some(split_settings(split_owned.as_ref())?);
        zoom = 1.0;
        y = 0.5;
        if w > h {
            effective = "blur".to_string();
        }
    }
    if effective == "source" {
        zoom = 1.0;
        y = 0.5;
    }
    let same_aspect = (info.width as f64 / info.height as f64 - w as f64 / h as f64).abs() < 0.001;
    if !animated
        && same_aspect
        && (effective == "blur" || (zoom == 1.0 && matches!(effective.as_str(), "center" | "face")))
    {
        effective = "scale".to_string();
    }
    if !animated
        && zoom == 1.0
        && matches!(effective.as_str(), "center" | "face" | "manual")
        && info.width as f64 / info.height as f64 <= w as f64 / h as f64
    {
        effective = "blur".to_string();
    }
    let mut x_expr: Option<String> = None;
    let mut crop_time = "t".to_string();
    let mut skipped = 0.0;
    for cut in &rel_cuts {
        crop_time += &format!("+{:.9}*gte(t,{:.9})", cut[1] - cut[0], cut[0] - skipped);
        skipped += cut[1] - cut[0];
    }
    if effective == "face" && keyframes.is_empty() {
        let found = match options.face_model {
            Some(model_path) => {
                match face::track(video, info, start, duration, model_path, options.cancel) {
                    Ok(found) => {
                        let mut found: Vec<Vec<f64>> =
                            found.into_iter().map(|k| vec![k[0], k[1]]).collect();
                        if let Some(plan_value) = &plan {
                            let shifted: Vec<Vec<f64>> =
                                found.iter().map(|k| vec![k[0] + start, k[1]]).collect();
                            found = value_to_keys(&timeline::remap_keys(
                                &keys_to_value(&shifted),
                                plan_value,
                            ));
                        }
                        Some(found)
                    }
                    Err(error) if error.to_string() == "cancelled" => return Err(error),
                    Err(error) => {
                        eprintln!("face tracking off: {error}");
                        None
                    }
                }
            }
            None => {
                eprintln!("face tracking off: face model not installed; download YuNet first");
                None
            }
        };
        if let Some(found) = found {
            keyframes = found;
            x_expr = face::keyframe_expression(Some(&keys_to_value(&keyframes)), info, w, h, zoom)?;
        }
        if x_expr.is_none() {
            effective = if zoom > 1.0 { "center" } else { "blur" }.to_string();
        }
    } else if matches!(effective.as_str(), "manual" | "face") {
        x_expr = face::keyframe_expression(Some(&keys_to_value(&keyframes)), info, w, h, zoom)?;
        if x_expr.is_none() && !animated {
            effective = if zoom > 1.0 { "center" } else { "blur" }.to_string();
        }
    }
    if let Some(expr) = &mut x_expr {
        if !rel_cuts.is_empty() {
            *expr = expr.replace("t-", &format!("({crop_time})-"));
        }
    }
    let ass_path = out_path.with_extension("ass");
    let cta_path = out_path.with_extension("cta.ass");
    render_clip_inner(
        video,
        info,
        clip,
        words,
        out_path,
        mode,
        options,
        RenderInner {
            size,
            captions_on,
            branding: branding_owned,
            overlays_input: overlays_owned,
            start,
            end,
            duration,
            volume_key_items,
            cuts,
            rel_cuts,
            removed,
            kept,
            export,
            container,
            tl,
            plan,
            effective,
            keyframes,
            zoom,
            y,
            layout: layout_owned,
            rect: rect_owned,
            transform: transform_owned,
            split: split_owned,
            x_expr,
            crop_time,
            ass_path: ass_path.clone(),
            cta_path: cta_path.clone(),
        },
    )
}

struct RenderInner {
    size: (i64, i64),
    captions_on: bool,
    branding: Option<Value>,
    overlays_input: Option<Value>,
    start: f64,
    end: f64,
    duration: f64,
    volume_key_items: Vec<Value>,
    cuts: Vec<[f64; 2]>,
    rel_cuts: Vec<[f64; 2]>,
    removed: f64,
    kept: f64,
    export: Value,
    container: String,
    tl: Option<Value>,
    plan: Option<Value>,
    effective: String,
    keyframes: Vec<Vec<f64>>,
    zoom: f64,
    y: f64,
    layout: Option<Value>,
    rect: Option<Value>,
    transform: Option<Value>,
    split: Option<Value>,
    x_expr: Option<String>,
    crop_time: String,
    ass_path: PathBuf,
    cta_path: PathBuf,
}

#[allow(clippy::too_many_arguments)]
fn render_clip_inner(
    video: &Path,
    info: &VideoInfo,
    clip: &Value,
    words: &[Value],
    out_path: &Path,
    mode: &str,
    options: &mut RenderOptions,
    inner: RenderInner,
) -> Result<()> {
    let RenderInner {
        size,
        captions_on,
        mut branding,
        overlays_input,
        start,
        end,
        duration,
        volume_key_items,
        cuts,
        rel_cuts,
        removed,
        kept,
        export,
        container,
        tl,
        plan,
        effective,
        keyframes,
        zoom,
        y,
        layout,
        rect,
        transform,
        split,
        x_expr,
        crop_time,
        ass_path,
        cta_path,
    } = inner;
    let (w, h) = size;
    let hook_style = branding
        .as_ref()
        .and_then(|b| b.get("hook"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let blocks = tl
        .as_ref()
        .and_then(|tl| tl.get("blocks"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let empty = json!({});
    let style_input = options.style.unwrap_or(&empty);
    let branding_ref = branding.as_ref().unwrap_or(&empty);
    let anchor = config::caption_anchor(clip, style_input, branding_ref);
    let mut style_owned: Option<Value> = options.style.cloned();
    if truthy(anchor.get("derived")) {
        let mut style = style_owned.clone().unwrap_or_else(|| json!({}));
        style["position"] = anchor["position"].clone();
        style_owned = Some(style);
    }
    let seam = captions::seam_handle_settings(clip, branding_ref);
    // Outro generatif: kartu dibuat dari thumb project.
    let outro_generate = branding
        .as_ref()
        .and_then(|b| b.get("outro"))
        .is_some_and(|outro| {
            truthy(outro.get("enabled"))
                && outro
                    .get("generate")
                    .is_some_and(|generate| truthy(generate.get("enabled")))
                && !truthy(outro.get("path"))
        });
    if outro_generate {
        let directory = out_path
            .parent()
            .and_then(|parent| parent.parent())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let mut thumb = directory.join("thumb.jpg");
        if !thumb.is_file() {
            thumb = video
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("thumb.jpg");
        }
        let mut channel = video
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let metadata = thumb
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("project.json");
        if metadata.is_file() {
            if let Ok(data) = config::read_json_file(&metadata) {
                channel = data
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        Path::new(
                            data.get("source")
                                .and_then(|s| s.get("original"))
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                        )
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_else(|| channel.clone())
                    });
            }
        }
        let outro = branding.as_ref().unwrap()["outro"].clone();
        let fallback_cache = out_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("generated-outros");
        let cache_dir = options.outro_cache_dir.unwrap_or(&fallback_cache);
        let card = vfx::generated_outro(&thumb, &outro, size, &channel, options.cancel, cache_dir)?;
        branding = Some(config::merge_branding(
            branding.as_ref().unwrap(),
            &json!({"outro": {"path": config::path_str(&card)}}),
        ));
    }
    let hook = clip.get("hook").and_then(Value::as_str).unwrap_or("");
    let overlays_value = overlay_settings(
        overlays_input.as_ref().or_else(|| clip.get("overlays")),
        kept,
        true,
    )?;
    let overlays = overlays_value.as_array().cloned().unwrap_or_default();
    let need_ass = (captions_on && !words.is_empty())
        || (truthy(hook_style.get("enabled")) && !hook.trim().is_empty())
        || overlays.iter().any(|o| o["kind"] == "text")
        || (truthy(seam.get("enabled")) && truthy(seam.get("text")));
    let mut fonts: Option<TempDirGuard> = None;
    let mut pass_paths: Vec<PathBuf> = Vec::new();
    let outcome = (|| -> Result<()> {
        let mut ass_name: Option<String> = None;
        let make_fonts = |fonts: &mut Option<TempDirGuard>| -> Result<PathBuf> {
            if let Some(existing) = fonts {
                return Ok(existing.0.clone());
            }
            let parent = out_path.parent().unwrap_or_else(|| Path::new("."));
            let dir = parent.join(format!(
                "fonts-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
            *fonts = Some(TempDirGuard(dir.clone()));
            Ok(dir)
        };
        if effective == "layout" {
            make_fonts(&mut fonts)?;
        }
        if need_ass {
            let caption_words: Vec<Value> = if let Some(plan_value) = &plan {
                let tl_ref = tl.as_ref().unwrap();
                timeline::remap_words(
                    &Value::Array(words.to_vec()),
                    plan_value,
                    tl_ref.get("speakers").unwrap_or(&json!([])),
                    tl_ref.get("breaks").unwrap_or(&json!([])),
                    tl_ref.get("segments").unwrap_or(&json!([])),
                    tl_ref.get("captions"),
                )
                .as_array()
                .cloned()
                .unwrap_or_default()
            } else {
                captions::remap_cuts(words, &cuts)
            };
            let build_options = BuildAssOptions {
                style: style_owned.as_ref(),
                size,
                hook,
                hook_style: Some(&hook_style),
                overlays: Some(&overlays_value),
                seam_handle: Some(&seam),
                tracks: tl.as_ref().and_then(|tl| tl.get("tracks")),
                occurrences: tl.as_ref().and_then(|tl| tl.get("captions")),
                hook_range: blocks.get("hook"),
            };
            captions::build_ass(
                if captions_on { &caption_words } else { &[] },
                &ass_path,
                if plan.is_some() { 0.0 } else { start },
                if plan.is_some() { kept } else { end - removed },
                &build_options,
            )?;
            ass_name = ass_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            let fonts_dir = make_fonts(&mut fonts)?;
            let mut families = vec![
                style_owned
                    .as_ref()
                    .and_then(|s| s.get("font"))
                    .and_then(Value::as_str)
                    .unwrap_or("Arial Black")
                    .to_string(),
                hook_style
                    .get("font")
                    .and_then(Value::as_str)
                    .unwrap_or("Arial")
                    .to_string(),
            ];
            families.extend(
                overlays
                    .iter()
                    .filter_map(|o| o.get("font").and_then(Value::as_str).map(str::to_string)),
            );
            if let Some(caption_styles) = tl
                .as_ref()
                .and_then(|tl| tl.get("captions"))
                .and_then(Value::as_object)
            {
                families.extend(caption_styles.values().filter_map(|entry| {
                    entry
                        .get("style")
                        .and_then(|style| style.get("font"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                }));
            }
            for (index, path) in captions::font_files(&families).iter().enumerate() {
                let target = fonts_dir.join(format!(
                    "{index}-{}",
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ));
                std::fs::copy(path, &target).map_err(|e| Error::io(&target, &e))?;
            }
        }
        let media_items: Vec<Value> = overlays
            .iter()
            .filter(|o| o["kind"] != "text")
            .cloned()
            .collect();
        let mut passes: HashMap<String, String> = HashMap::new();
        let explicit_z = tl.as_ref().is_some_and(|tl| tl.get("z").is_some());
        let stack_branding = branding.clone().unwrap_or_else(|| json!({}));
        if explicit_z {
            timeline::layer_order(tl.as_ref().unwrap(), &overlays_value)?;
            if need_ass {
                let body =
                    std::fs::read_to_string(&ass_path).map_err(|e| Error::io(&ass_path, &e))?;
                let header = body.split("Dialogue:").next().unwrap_or("").to_string();
                let mut groups: Vec<(String, Vec<String>)> = Vec::new();
                let text_ids: HashMap<i64, String> = overlays
                    .iter()
                    .filter(|o| o["kind"] == "text")
                    .enumerate()
                    .map(|(i, o)| (10 + i as i64, o["id"].as_str().unwrap_or("").to_string()))
                    .collect();
                for line in body.split_inclusive('\n') {
                    if !line.starts_with("Dialogue:") {
                        continue;
                    }
                    let fields: Vec<&str> = line.splitn(10, ',').collect();
                    let layer: i64 = fields[0]
                        .split(':')
                        .nth(1)
                        .and_then(|part| part.trim().parse().ok())
                        .unwrap_or(0);
                    let key = if fields.get(3) == Some(&"Hook") {
                        "hook".to_string()
                    } else {
                        text_ids
                            .get(&layer)
                            .cloned()
                            .unwrap_or_else(|| "captions".to_string())
                    };
                    if let Some((_, lines)) = groups.iter_mut().find(|(name, _)| *name == key) {
                        lines.push(line.to_string());
                    } else {
                        groups.push((key, vec![line.to_string()]));
                    }
                }
                let fonts_name = fonts
                    .as_ref()
                    .and_then(|dir| dir.0.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                for (index, (key, lines)) in groups.iter().enumerate() {
                    let stem = ass_path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let path = ass_path.with_file_name(format!("{stem}.pass{index}.ass"));
                    std::fs::write(&path, header.clone() + &lines.join(""))
                        .map_err(|e| Error::io(&path, &e))?;
                    let pass_graph = filter_graph(
                        "scale",
                        &FilterOptions {
                            ass_name: path.file_name().and_then(|name| name.to_str()),
                            fontsdir: Some(&fonts_name),
                            ..FilterOptions::default()
                        },
                    )?;
                    let pass = pass_graph
                        .split(",subtitles=")
                        .nth(1)
                        .and_then(|rest| rest.split(",format=").next())
                        .unwrap_or("")
                        .to_string();
                    passes.insert(key.clone(), pass);
                    pass_paths.push(path);
                }
            }
            ass_name = None;
            if let Some(map) = branding.as_ref().and_then(Value::as_object) {
                branding = Some(Value::Object(
                    map.iter()
                        .filter(|(key, _)| !matches!(key.as_str(), "watermark" | "bottom_banner"))
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect(),
                ));
            }
        } else if blocks.as_object().is_some_and(|map| !map.is_empty()) {
            let mut updated = branding.clone().unwrap_or_else(|| json!({}));
            for (key, section) in [("logo", "watermark"), ("banner", "bottom_banner")] {
                if let Some(range) = blocks.get(key) {
                    let mut section_value =
                        updated.get(section).cloned().unwrap_or_else(|| json!({}));
                    section_value["_range"] = range.clone();
                    updated[section] = section_value;
                }
            }
            branding = Some(updated);
        }
        let branding_value = branding.clone().unwrap_or_else(|| json!({}));
        let mut branded = ["watermark", "intro", "outro", "bottom_banner"]
            .iter()
            .filter(|key| {
                branding_value
                    .get(key)
                    .is_some_and(|section| truthy(section.get("enabled")))
            })
            .count() as i64;
        if let Some(sfx) = branding_value.get("sfx").and_then(Value::as_object) {
            branded += sfx
                .values()
                .filter(|section| section.is_object() && truthy(section.get("enabled")))
                .count() as i64;
        }
        let (mut overlay, mut overlay_inputs, mut overlay_videos) = if media_items.is_empty() {
            (String::new(), Vec::new(), Vec::new())
        } else {
            overlay_graph(&media_items, 1 + branded, size, false)
        };
        let extras: Vec<String> = tl
            .as_ref()
            .and_then(|tl| tl.get("tracks"))
            .and_then(Value::as_array)
            .map(|tracks| {
                tracks
                    .iter()
                    .filter(|t| t["type"] == "video" && t["id"] != "trk_main")
                    .filter_map(|t| t["id"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if explicit_z || !extras.is_empty() {
            let order: Vec<String> = if explicit_z {
                timeline::layer_order(tl.as_ref().unwrap(), &overlays_value)?
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                extras
                    .iter()
                    .cloned()
                    .chain(
                        media_items
                            .iter()
                            .filter_map(|o| o["id"].as_str().map(str::to_string)),
                    )
                    .collect()
            };
            let (stack_overlay, stack_inputs, stack_videos) = stack_graph(
                &order,
                tl.as_ref().unwrap(),
                &overlays,
                video,
                &stack_branding,
                &passes,
                1 + branded,
                size,
            )?;
            overlay = stack_overlay;
            overlay_inputs = stack_inputs;
            overlay_videos = stack_videos;
        }
        let alpha = false;
        let fonts_name = fonts
            .as_ref()
            .and_then(|dir| dir.0.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let keys_value = keys_to_value(&keyframes);
        let mut graph = filter_graph(
            &effective,
            &FilterOptions {
                ass_name: ass_name.as_deref(),
                x_expr: x_expr.as_deref(),
                size,
                scaled_size: Some(face::crop_size(info, w, h, zoom)?),
                y,
                split: split.as_ref(),
                source_size: Some((info.width, info.height)),
                rect: rect.as_ref(),
                fontsdir: fonts_name.as_deref(),
                layout: layout.as_ref(),
                mask_dir: fonts.as_ref().map(|dir| dir.0.as_path()),
                duration: kept,
                alpha,
                transform: transform.as_ref(),
                overlay: &overlay,
                crop_keys: Some(&keys_value),
                crop_time: &crop_time,
                crop_zoom: zoom,
                micro_zoom: truthy(hook_style.get("enabled"))
                    && !hook.trim().is_empty()
                    && hook_style["animation"] == "slam"
                    && truthy(hook_style.get("micro_zoom")),
            },
        )?;
        let (branded_graph, mut inputs, mut audio, total) = branding_graph(
            &graph,
            &branding_value,
            video,
            kept,
            size,
            options.probe_cache.as_deref_mut(),
            alpha,
            Some(&cta_path),
            plan.is_some(),
        )?;
        graph = branded_graph;
        let select = if cuts.is_empty() {
            String::new()
        } else {
            "not(".to_string()
                + &rel_cuts
                    .iter()
                    .map(|c| format!("between(t,{:.6},{:.6})", c[0], c[1]))
                    .collect::<Vec<_>>()
                    .join("+")
                + ")"
        };
        inputs.extend(overlay_inputs);
        let has_main_audio = media::has_audio(video).unwrap_or(false);
        let mixes: Vec<(i64, Value)> = overlay_videos
            .into_iter()
            .filter(|(_, item)| {
                !truthy(item.get("mute"))
                    && media::has_audio(Path::new(item["path"].as_str().unwrap_or("")))
                        .unwrap_or(false)
            })
            .collect();
        if !mixes.is_empty() && (plan.is_some() || audio.is_none() || has_main_audio) {
            // ponytail: audio overlay mix ke clip utama saja (sebelum
            // concat intro/outro); butuh audio utama (asli).
            let mut sources: Vec<String> = if plan.is_some() || has_main_audio {
                vec!["[0:a]".to_string()]
            } else {
                Vec::new()
            };
            let mut chains = Vec::new();
            for (index, item) in &mixes {
                let ms = py_round(num(item.get("start")).unwrap_or(0.0) * 1000.0);
                let speed = if item.get("speed").is_some() {
                    format!(
                        "asetpts=PTS-STARTPTS,atempo={},atrim=end={:.9},",
                        py_g(num(item.get("speed")).unwrap_or(1.0)),
                        num(item.get("end")).unwrap_or(0.0) - num(item.get("start")).unwrap_or(0.0)
                    )
                } else {
                    String::new()
                };
                chains.push(format!(
                    "[{index}:a]{speed}volume={},adelay={ms}|{ms}[ova{index}]",
                    py_g(num(item.get("volume")).unwrap_or(1.0))
                ));
                sources.push(format!("[ova{index}]"));
            }
            graph = graph.replace("[0:a]", "[mixa]");
            graph = chains.join(";")
                + &format!(
                    ";{}amix=inputs={}:normalize=0:duration=first[mixa];",
                    sources.join(""),
                    sources.len()
                )
                + &graph;
            if audio.is_none() {
                audio = Some("[mixa]".to_string());
            }
        }
        if !select.is_empty() {
            let mut head = format!("[0:v]select='{select}',setpts=N/FRAME_RATE/TB[cutv];");
            graph = graph.replace("[0:v]", "[cutv]");
            if has_main_audio {
                head += &format!("[0:a]aselect='{select}',asetpts=N/SR/TB[cuta];");
                graph = graph.replace("[0:a]", "[cuta]");
                if audio.is_none() {
                    audio = Some("[cuta]".to_string());
                }
            }
            graph = head + &graph;
        }
        if !volume_key_items.is_empty() && has_main_audio && plan.is_none() {
            graph = graph.replace("[0:a]", "[keya]");
            graph = format!("[0:a]{}[keya];", volume_filters(&volume_key_items, start)) + &graph;
            if audio.is_none() {
                audio = Some("[keya]".to_string());
            }
        }
        let fps = if export["fps"] == "source" {
            export_settings::source_fps(video)?
        } else {
            num(export.get("fps")).unwrap_or(30.0)
        };
        if let Some(plan_value) = &plan {
            let (mut head, run_inputs) = timeline_graph(
                video,
                info,
                tl.as_ref().unwrap(),
                plan_value,
                &volume_key_items,
            )?;
            let offset = run_inputs.len() as i64;
            graph = renumber_inputs(&graph, offset);
            graph = graph.replace("[0:v]", "[tlv]").replace("[0:a]", "[tla]");
            inputs = run_inputs.into_iter().chain(inputs).collect();
            let muted: Vec<String> = tl
                .as_ref()
                .and_then(|tl| tl.get("tracks"))
                .and_then(Value::as_array)
                .map(|tracks| {
                    tracks
                        .iter()
                        .filter(|t| truthy(t.get("muted")))
                        .filter_map(|t| t["id"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let mut detached = Vec::new();
            let detached_items = tl
                .as_ref()
                .and_then(|tl| tl.get("audio"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for item in &detached_items {
                if muted.contains(&item["track_id"].as_str().unwrap_or("").to_string())
                    || !has_main_audio
                {
                    continue;
                }
                inputs.push((
                    video.to_path_buf(),
                    vec![
                        "-ss".to_string(),
                        format!("{:.9}", num(item.get("src_start")).unwrap_or(0.0)),
                        "-t".to_string(),
                        format!(
                            "{:.9}",
                            num(item.get("src_end")).unwrap_or(0.0)
                                - num(item.get("src_start")).unwrap_or(0.0)
                        ),
                    ],
                ));
                let index = inputs.len();
                let ms = (num(item.get("tl_start")).unwrap_or(0.0) * 1000.0 + 0.5).floor() as i64;
                head += &format!(
                    "[{index}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,\
                     asetpts=PTS-STARTPTS,atempo={},volume={},\
                     adelay={ms}|{ms}[da{index}];",
                    py_g(num(item.get("speed")).unwrap_or(1.0)),
                    py_g(num(item.get("volume")).unwrap_or(1.0))
                );
                detached.push(format!("[da{index}]"));
            }
            if !detached.is_empty() {
                graph = graph.replace("[tla]", "[dtla]");
                head += &format!(
                    "[tla]{}amix=inputs={}:normalize=0:duration=first[dtla];",
                    detached.join(""),
                    1 + detached.len()
                );
            }
            graph = head + &graph;
            if audio.is_none() {
                audio = Some(if detached.is_empty() {
                    "[tla]".to_string()
                } else {
                    "[dtla]".to_string()
                });
            }
        }
        if plan.is_none() {
            graph = graph.replace("fps=30,", &format!("fps={fps:.8},"));
        }
        if truthy(export.get("ten_bit")) && !alpha {
            graph = graph.replace("format=yuv420p", "format=yuv420p10le");
        }
        let scale = if export["resolution"] == "720" && mode != "source" {
            format!(",scale={}:{}:flags=lanczos", w / 3 * 2, h / 3 * 2)
        } else {
            String::new()
        };
        graph = graph.replace("[v]", "[exportframe]")
            + &format!(";[exportframe]fps={fps:.8},setparams=colorspace=bt709{scale}[v]");
        render(
            video,
            out_path,
            start,
            duration,
            &graph,
            &RenderCall {
                on_progress: options.on_progress,
                cancel: options.cancel,
                extra_inputs: &inputs,
                audio_label: audio.as_deref(),
                total_duration: Some(total),
                container: &container,
                alpha,
                export: Some(&export),
                cpu: false,
            },
        )
    })();
    if need_ass {
        let _ = std::fs::remove_file(&ass_path);
    }
    let _ = std::fs::remove_file(&cta_path);
    for path in &pass_paths {
        let _ = std::fs::remove_file(path);
    }
    drop(fonts);
    outcome
}

/// Geser indeks input `[n:` bukan nol sebesar offset (timeline).
fn renumber_inputs(graph: &str, offset: i64) -> String {
    let mut out = String::with_capacity(graph.len());
    let bytes = graph.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'[' {
            let mut end = index + 1;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > index + 1 && end < bytes.len() && bytes[end] == b':' {
                let number: i64 = graph[index + 1..end].parse().unwrap_or(0);
                if number != 0 {
                    out += &format!("[{}:", number + offset);
                    index = end + 1;
                    continue;
                }
            }
        }
        out.push(bytes[index] as char);
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_graph_dasar() {
        // check.py test_filters.
        let blur = filter_graph(
            "blur",
            &FilterOptions {
                ass_name: Some("cap.ass"),
                ..FilterOptions::default()
            },
        )
        .unwrap();
        assert!(blur.contains("overlay=") && blur.contains("gblur"));
        assert!(blur.contains("subtitles=cap.ass") && blur.contains("[v]"));
        let center = filter_graph("center", &FilterOptions::default()).unwrap();
        assert!(center.contains("crop=1080:1920"));
        let face = filter_graph(
            "face",
            &FilterOptions {
                x_expr: Some("clip(t,0,10)"),
                ..FilterOptions::default()
            },
        )
        .unwrap();
        assert!(face.contains("x='clip(t,0,10)'"));
    }

    #[test]
    fn settings_validasi() {
        assert_eq!(crop_rect(None).unwrap()["w"], json!(0.5));
        assert!(crop_rect(Some(&json!({"x": 0.9, "y": 0, "w": 0.5, "h": 1}))).is_err());
        assert_eq!(split_settings(None).unwrap()["ratio"], json!(0.35));
        assert!(split_settings(Some(&json!({"ratio": 0.1}))).is_err());
        assert!(transform_settings(Some(&json!({"scale": 9}))).is_err());
        assert_eq!(
            transform_box(
                1920.0,
                1080.0,
                1080.0,
                1920.0,
                &transform_settings(None).unwrap()
            ),
            (-1167, 0, 3414, 1920)
        );
        assert!(layout_settings(Some(&json!({"panes": []}))).is_err());
        let overlays = overlay_settings(
            Some(&json!([{"kind": "text", "text": "halo", "start": 0, "end": 1}])),
            2.0,
            true,
        )
        .unwrap();
        assert_eq!(overlays[0]["kind"], json!("text"));
        assert!(overlay_settings(
            Some(&json!([{"kind": "text", "text": "", "start": 0, "end": 1}])),
            2.0,
            true
        )
        .is_err());
        let keys = volume_keys_settings(Some(&json!([{"t": 1, "gain": 0.5}, {"t": 2, "gain": 1}])))
            .unwrap();
        assert!(volume_filters(keys.as_array().unwrap(), 0.0).contains("volume='1+"));
    }

    /// Differential lawan Python asli (fixture direkam dari clipx
    /// cf1c833, script evidence gen-differential.py): filtergraph,
    /// volume, export, gpu options, vfx harus cocok persis.
    #[test]
    fn differential_python_fixture() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../app-cases/render-differential.json");
        let data: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let cases = data["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 37);
        let pair = |value: &Value| -> (i64, i64) {
            let items = value.as_array().unwrap();
            (items[0].as_i64().unwrap(), items[1].as_i64().unwrap())
        };
        for case in cases {
            let name = case["name"].as_str().unwrap();
            match case["kind"].as_str().unwrap() {
                "filter_graph" => {
                    let raw = &case["options"];
                    let mask_dir = raw
                        .get("mask_dir")
                        .and_then(Value::as_str)
                        .map(PathBuf::from);
                    let options = FilterOptions {
                        ass_name: raw.get("ass_name").and_then(Value::as_str),
                        x_expr: raw.get("x_expr").and_then(Value::as_str),
                        size: raw.get("size").map(pair).unwrap_or((1080, 1920)),
                        scaled_size: raw.get("scaled_size").map(pair),
                        y: raw.get("y").and_then(Value::as_f64).unwrap_or(0.5),
                        split: raw.get("split"),
                        source_size: raw.get("source_size").map(pair),
                        rect: raw.get("rect"),
                        fontsdir: raw.get("fontsdir").and_then(Value::as_str),
                        layout: raw.get("layout"),
                        mask_dir: mask_dir.as_deref(),
                        duration: raw.get("duration").and_then(Value::as_f64).unwrap_or(1.0),
                        alpha: raw.get("alpha").and_then(Value::as_bool).unwrap_or(false),
                        transform: raw.get("transform"),
                        overlay: raw.get("overlay").and_then(Value::as_str).unwrap_or(""),
                        crop_keys: raw.get("crop_keys"),
                        crop_time: raw.get("crop_time").and_then(Value::as_str).unwrap_or("t"),
                        crop_zoom: raw.get("crop_zoom").and_then(Value::as_f64).unwrap_or(1.0),
                        micro_zoom: raw
                            .get("micro_zoom")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    };
                    let graph = filter_graph(case["mode"].as_str().unwrap(), &options)
                        .unwrap_or_else(|error| panic!("{name}: {error}"));
                    assert_eq!(graph, case["expected"].as_str().unwrap(), "{name}");
                }
                "volume_filters" => {
                    let graph = volume_filters(
                        case["keys"].as_array().unwrap(),
                        case["start"].as_f64().unwrap(),
                    );
                    assert_eq!(graph, case["expected"].as_str().unwrap(), "{name}");
                }
                "export_settings" => {
                    let input = if case["input"].is_null() {
                        None
                    } else {
                        Some(&case["input"])
                    };
                    assert_eq!(
                        crate::export::settings(input).unwrap(),
                        case["expected"],
                        "{name}"
                    );
                }
                "export_encoding" => {
                    let args = crate::export::encoding(
                        &case["settings"],
                        case["alpha"].as_bool().unwrap(),
                        None,
                    );
                    assert_eq!(json!(args), case["expected"], "{name}");
                }
                "gpu_options" => {
                    let args = crate::gpu::options(
                        case["encoder"].as_str().unwrap(),
                        &case["bitrate"],
                        case["ten_bit"].as_bool().unwrap(),
                    );
                    assert_eq!(json!(args), case["expected"], "{name}");
                }
                "vfx_outro_graph" => {
                    let graph = crate::vfx::outro_transition_graph(
                        case["main_duration"].as_f64().unwrap(),
                        case["outro_duration"].as_f64().unwrap(),
                        case["transition_duration"].as_f64().unwrap(),
                        true,
                        (1080, 1920),
                    )
                    .0;
                    assert_eq!(graph, case["expected"].as_str().unwrap(), "{name}");
                }
                "vfx_sfx_graph" => {
                    let sounds: Vec<(i64, f64)> = case["sounds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|item| (item[0].as_i64().unwrap(), item[1].as_f64().unwrap()))
                        .collect();
                    let graph = crate::vfx::sfx_mix_graph(
                        case["audio"].as_str().unwrap(),
                        &sounds,
                        case["duration"].as_f64().unwrap(),
                        case["gain"].as_f64().unwrap(),
                        case["gain"].as_f64().unwrap(),
                    )
                    .unwrap();
                    assert_eq!(graph, case["expected"].as_str().unwrap(), "{name}");
                }
                "vfx_hook_frame" => {
                    let frame = crate::vfx::hook_slam_frame(
                        case["t"].as_f64().unwrap(),
                        case["duration"].as_f64().unwrap(),
                    );
                    let expected = case["expected"].as_array().unwrap();
                    for (actual, want) in [frame.0, frame.1, frame.2].iter().zip(expected.iter()) {
                        assert!(
                            (actual - want.as_f64().unwrap()).abs() < 1e-9,
                            "{name}: {actual} != {want}"
                        );
                    }
                }
                other => panic!("kind tidak dikenal: {other}"),
            }
        }
    }

    /// Bukti render nyata wave 6 (evidence di luar repo):
    /// CLIEPP_RENDER_DIR berisi source.mp4 + yunet.onnx; render 9:16
    /// caption + reframe wajah, lalu 10x render kecil untuk RSS.
    #[test]
    #[ignore]
    fn spike_render_evidence() {
        let dir = PathBuf::from(std::env::var("CLIEPP_RENDER_DIR").unwrap());
        let video = dir.join("source.mp4");
        let info = crate::media::probe(&video).unwrap();
        let clip = json!({"id": "clip01", "start": 0, "end": info.duration,
            "hook": "Bukti render wave 6"});
        let words = vec![
            json!({"w": "Halo", "s": 0.2, "e": 0.8, "i": 0}),
            json!({"w": "dunia", "s": 0.8, "e": 1.4, "i": 1}),
            json!({"w": "caption", "s": 1.6, "e": 2.2, "i": 2}),
            json!({"w": "vertikal", "s": 2.2, "e": 3.0, "i": 3}),
        ];
        let yunet = dir.join("yunet.onnx");
        let out = dir.join("out-9x16.mp4");
        let mut options = RenderOptions {
            face_model: Some(&yunet),
            ..RenderOptions::default()
        };
        render_clip(&video, &info, &clip, &words, &out, "face", &mut options).unwrap();
        let rss = || -> u64 {
            std::fs::read_to_string("/proc/self/status")
                .unwrap()
                .lines()
                .find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse().ok())
                .unwrap_or(0)
        };
        let mut log = format!("rss_start_kb={}\n", rss());
        for index in 0..10 {
            let small = dir.join(format!("rss-{index}.mp4"));
            let mut options = RenderOptions {
                size: (540, 960),
                face_model: Some(&yunet),
                ..RenderOptions::default()
            };
            render_clip(&video, &info, &clip, &words, &small, "face", &mut options).unwrap();
            log += &format!("rss_after_{}_kb={}\n", index + 1, rss());
        }
        std::fs::write(dir.join("rss.txt"), log).unwrap();
    }
}
