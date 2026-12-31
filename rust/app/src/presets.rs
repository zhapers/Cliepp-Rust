//! Preset layout/split: validator `reframe.layout_settings`/
//! `split_settings`/`crop_rect` + simpan `layout-presets.json`/
//! `split-presets.json` (web.py `_read/_save/_delete_preset`).
//! Sisa reframe (render) wave 6; validator naik wave 2 karena route
//! preset tidak butuh render.

use std::path::Path;
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::config::{self, Error, Result};

static LOCK: Mutex<()> = Mutex::new(());

fn num(value: &Value) -> Option<f64> {
    // type(v) in (int, float): bool bukan angka di Python untuk cek ini
    // (type(True) is bool), serde_json bool bukan number. Aman.
    value.as_f64().filter(|v| v.is_finite())
}

fn rect(value: &Value) -> Option<Map<String, Value>> {
    let map = value.as_object()?;
    let mut out = Map::new();
    for key in ["x", "y", "w", "h"] {
        num(map.get(key)?)?;
        out.insert(key.into(), map[key].clone());
    }
    let get = |k: &str| out[k].as_f64().unwrap_or(0.0);
    if get("x") < 0.0
        || get("y") < 0.0
        || get("w") < 0.05
        || get("h") < 0.05
        || get("x") + get("w") > 1.0
        || get("y") + get("h") > 1.0
    {
        return None;
    }
    Some(out)
}

pub fn crop_rect(value: Option<&Value>) -> Result<Value> {
    let default = json!({"x": 0.25, "y": 0, "w": 0.5, "h": 1});
    let value = value.unwrap_or(&default);
    rect(value)
        .map(Value::Object)
        .ok_or_else(|| Error::Value("invalid crop rectangle".into()))
}

pub fn split_settings(value: Option<&Value>) -> Result<Value> {
    let defaults = json!({"ratio": 0.35, "swap": false,
        "a": {"x": 0.70, "y": 0.0, "w": 0.30, "h": 0.30},
        "b": {"x": 0.25, "y": 0.0, "w": 0.50, "h": 1.0}});
    let Some(value) = value else {
        return Ok(defaults);
    };
    let Some(map) = value.as_object() else {
        return Err(Error::Value("split settings need an object".into()));
    };
    let mut result = defaults.as_object().cloned().unwrap_or_default();
    for (k, v) in map {
        result.insert(k.clone(), v.clone());
    }
    let ratio = num(&result["ratio"])
        .filter(|r| (0.2..=0.8).contains(r))
        .ok_or_else(|| Error::Value("split ratio needs 0.2..0.8".into()))?;
    let _ = ratio;
    if !result["swap"].is_boolean() {
        return Err(Error::Value("split swap needs a boolean".into()));
    }
    let mut out = Map::new();
    out.insert("ratio".into(), result["ratio"].clone());
    out.insert("swap".into(), result["swap"].clone());
    for key in ["a", "b"] {
        let r = rect(&result[key])
            .ok_or_else(|| Error::Value(format!("invalid split {key} rectangle")))?;
        out.insert(key.into(), Value::Object(r));
    }
    Ok(Value::Object(out))
}

pub fn layout_settings(value: Option<&Value>) -> Result<Value> {
    let full = json!({"x": 0, "y": 0, "w": 1, "h": 1});
    let defaults = json!({"template": "custom", "bg": "blur", "color": "#101014",
        "gap": 0, "radius": 0, "border": 0, "border_color": "#ffffff",
        "motion": "none",
        "panes": [{"src": full, "dst": full, "shape": "rect", "label": "A"}]});
    let Some(value) = value else {
        return Ok(defaults);
    };
    let Some(map) = value.as_object() else {
        return Err(Error::Value("layout needs an object".into()));
    };
    let mut result = Map::new();
    for (key, default) in defaults.as_object().cloned().unwrap_or_default() {
        result.insert(key.clone(), map.get(&key).cloned().unwrap_or(default));
    }
    let template = result["template"].as_str().unwrap_or("");
    if !(1..=80).contains(&template.chars().count()) {
        return Err(Error::Value(
            "layout template needs 1..80 characters".into(),
        ));
    }
    for (key, choices) in [
        ("bg", &["blur", "blur_dark", "black", "color"][..]),
        (
            "motion",
            &[
                "none",
                "zoom_in",
                "zoom_out",
                "pan_left",
                "pan_right",
                "pulse",
            ][..],
        ),
    ] {
        if !choices.contains(&result[key].as_str().unwrap_or("")) {
            return Err(Error::Value(format!("invalid layout {key}")));
        }
    }
    for (key, limit) in [("gap", 80.0), ("radius", 120.0), ("border", 20.0)] {
        if num(&result[key]).is_none_or(|v| !(0.0..=limit).contains(&v)) {
            return Err(Error::Value(format!(
                "layout {key} needs 0..{}",
                limit as i64
            )));
        }
    }
    for key in ["color", "border_color"] {
        let text = result[key].as_str().unwrap_or("");
        let hex = text.strip_prefix('#').unwrap_or("");
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::Value(format!("invalid layout {key}")));
        }
    }
    let panes_in = result["panes"].as_array().cloned().unwrap_or_default();
    if !(1..=4).contains(&panes_in.len()) {
        return Err(Error::Value("layout needs 1..4 panes".into()));
    }
    let mut panes = Vec::new();
    for pane in &panes_in {
        let Some(pane) = pane.as_object() else {
            return Err(Error::Value(
                "layout pane needs src and dst rectangles".into(),
            ));
        };
        if !pane.contains_key("src") || !pane.contains_key("dst") {
            return Err(Error::Value(
                "layout pane needs src and dst rectangles".into(),
            ));
        }
        let shape = pane.get("shape").and_then(Value::as_str).unwrap_or("rect");
        let label = pane.get("label").and_then(Value::as_str).unwrap_or("");
        if !matches!(shape, "rect" | "circle") || label.chars().count() > 20 {
            return Err(Error::Value("invalid layout pane shape or label".into()));
        }
        if pane["src"].is_null() || pane["dst"].is_null() {
            return Err(Error::Value("layout pane needs rectangles".into()));
        }
        let mut out = Map::new();
        out.insert("src".into(), crop_rect(Some(&pane["src"]))?);
        out.insert("dst".into(), crop_rect(Some(&pane["dst"]))?);
        out.insert("shape".into(), json!(shape));
        out.insert("label".into(), json!(label));
        if let Some(fit) = pane.get("fit") {
            if !matches!(fit.as_str(), Some("cover" | "contain")) {
                return Err(Error::Value("invalid pane fit".into()));
            }
            out.insert("fit".into(), fit.clone());
        }
        if let Some(radius) = pane.get("radius") {
            if num(radius).is_none_or(|v| !(0.0..=120.0).contains(&v)) {
                return Err(Error::Value("pane radius needs 0..120".into()));
            }
            out.insert("radius".into(), radius.clone());
        }
        if let Some(track) = pane.get("track") {
            let keys = track
                .get("keys")
                .and_then(Value::as_array)
                .filter(|k| k.len() <= 600)
                .ok_or_else(|| Error::Value("pane track needs at most 600 keys".into()))?;
            let mut out_keys = Vec::new();
            for key in keys {
                let t = key
                    .get("t")
                    .and_then(num)
                    .filter(|t| *t >= 0.0)
                    .ok_or_else(|| Error::Value("track key needs finite t >= 0".into()))?;
                let _ = t;
                let mut entry = Map::new();
                entry.insert("t".into(), key["t"].clone());
                for (k, v) in crop_rect(Some(key))?
                    .as_object()
                    .cloned()
                    .unwrap_or_default()
                {
                    entry.insert(k, v);
                }
                out_keys.push(Value::Object(entry));
            }
            out_keys.sort_by(|a, b| {
                a["t"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .partial_cmp(&b["t"].as_f64().unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            if out_keys
                .windows(2)
                .any(|w| w[0]["t"].as_f64() == w[1]["t"].as_f64())
            {
                return Err(Error::Value("track times must be unique".into()));
            }
            out.insert("track".into(), json!({"keys": out_keys}));
        }
        panes.push(Value::Object(out));
    }
    result.insert("panes".into(), Value::Array(panes));
    Ok(Value::Object(result))
}

type Validator = fn(Option<&Value>) -> Result<Value>;

fn read_presets(dir: &Path, filename: &str, field: &str, validator: Validator) -> Vec<Value> {
    // _read_presets web.py: file tidak ada -> []; isi invalid -> file
    // diganti nama .bad dan []; nilai divalidasi ulang per entri.
    let path = dir.join(filename);
    if !path.exists() {
        return Vec::new();
    }
    let parsed = config::read_json_file(&path).ok().and_then(|data| {
        let items = data.as_array()?;
        if items.len() > 100 {
            return None;
        }
        let mut out = Vec::new();
        for item in items {
            let id = item.get("id").and_then(Value::as_str)?;
            let name = item.get("name").and_then(Value::as_str)?;
            if !(6..=16).contains(&id.len())
                || !id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                || name.trim().is_empty()
                || name.chars().count() > 40
                || !item.get(field).is_some_and(Value::is_object)
            {
                return None;
            }
            let value = validator(item.get(field)).ok()?;
            out.push(json!({"id": id, "name": name, field: value}));
        }
        Some(out)
    });
    match parsed {
        Some(out) => out,
        None => {
            let _ = std::fs::rename(&path, path.with_extension("bad"));
            Vec::new()
        }
    }
}

pub fn list_presets(dir: &Path, filename: &str, field: &str, kind: &str) -> Value {
    let validator: Validator = if kind == "layout" {
        layout_settings
    } else {
        split_settings
    };
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    json!({"presets": read_presets(dir, filename, field, validator)})
}

pub fn save_preset(
    dir: &Path,
    filename: &str,
    field: &str,
    kind: &str,
    name: &str,
    value: &Value,
) -> Result<Value> {
    let validator: Validator = if kind == "layout" {
        layout_settings
    } else {
        split_settings
    };
    let value = validator(Some(value))?;
    if name.trim().is_empty() {
        return Err(Error::Value("preset name must not be blank".into()));
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut presets = read_presets(dir, filename, field, validator);
    if presets.len() >= 100 {
        return Err(Error::Value(format!("maximum 100 {field} presets")));
    }
    // id uuid4 hex[:12] asli; di sini hash waktu+pid+counter, format sama
    // (pola ai_meta skills).
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        ^ (std::process::id() as u64) << 32
        ^ COUNTER.fetch_add(1, Ordering::Relaxed);
    let id = format!("{:012x}", seed & 0xffff_ffff_ffff);
    let preset = json!({"id": id, "name": name, field: value});
    presets.push(preset.clone());
    config::write_json_atomic(&dir.join(filename), &Value::Array(presets))?;
    Ok(preset)
}

pub fn delete_preset(
    dir: &Path,
    filename: &str,
    field: &str,
    kind: &str,
    preset_id: &str,
) -> Result<Value> {
    let validator: Validator = if kind == "layout" {
        layout_settings
    } else {
        split_settings
    };
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let presets = read_presets(dir, filename, field, validator);
    if !presets
        .iter()
        .any(|p| p.get("id").and_then(Value::as_str) == Some(preset_id))
    {
        // _find web.py: HTTPException 404 "not found"
        return Err(Error::Value("__preset_not_found__".into()));
    }
    let kept: Vec<Value> = presets
        .into_iter()
        .filter(|p| p.get("id").and_then(Value::as_str) != Some(preset_id))
        .collect();
    config::write_json_atomic(&dir.join(filename), &Value::Array(kept))?;
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_default_dan_invalid() {
        let value = layout_settings(Some(&json!({}))).unwrap();
        assert_eq!(value["bg"], "blur");
        assert_eq!(value["panes"][0]["label"], "A");
        assert!(layout_settings(Some(&json!({"bg": "ngawur"}))).is_err());
    }

    #[test]
    fn split_default_dan_ratio() {
        let value = split_settings(Some(&json!({"ratio": 0.4, "swap": true}))).unwrap();
        assert_eq!(value["a"]["x"], 0.7);
        assert!(split_settings(Some(&json!({"ratio": 0.9}))).is_err());
    }
}
