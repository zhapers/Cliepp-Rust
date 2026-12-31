//! Preset layout/split: simpan `layout-presets.json`/
//! `split-presets.json` (web.py `_read/_save/_delete_preset`).
//! Validator delegasi ke `reframe` (wave 6) supaya satu sumber.

use std::path::Path;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::config::{self, Error, Result};
use crate::reframe;

static LOCK: Mutex<()> = Mutex::new(());

pub fn split_settings(value: Option<&Value>) -> Result<Value> {
    reframe::split_settings(value)
}

pub fn layout_settings(value: Option<&Value>) -> Result<Value> {
    reframe::layout_settings(value)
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
