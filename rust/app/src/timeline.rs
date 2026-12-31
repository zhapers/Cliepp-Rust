//! Padanan `clipx/timeline.py`: timeline utama tervalidasi dan
//! terkuantisasi frame. Tanpa persistensi/dependensi media.
//!
//! Semua nilai JSON (`serde_json::Value`) dengan bentuk, urutan key,
//! tipe angka (int vs float), urutan validasi, dan pesan error
//! `timeline: ...` sama seperti aslinya. Fungsi selain `settings`/
//! `from_legacy`/`layer_order`/`plan` mengasumsikan input sudah
//! tervalidasi `settings` (sama seperti aslinya).

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use crate::config::{Error, Result};

pub const PLAN_FPS: i64 = 30;

fn error<T>(reason: &str) -> Result<T> {
    Err(Error::value(format!("timeline: {reason}")))
}

fn object<'a>(value: &'a Value, allowed: &str) -> Result<&'a Map<String, Value>> {
    match value.as_object() {
        Some(map) if map.keys().all(|k| allowed.split(' ').any(|a| a == k)) => Ok(map),
        _ => error("object has unknown keys or is not an object"),
    }
}

/// `_number`: int/float JSON (bool bukan), finite, dalam [low, high].
fn number(value: Option<&Value>, low: f64, high: f64, name: &str) -> Result<f64> {
    match value.and_then(Value::as_f64) {
        Some(v) if v.is_finite() && low <= v && v <= high => Ok(v),
        _ => error(&format!("{name} out of range")),
    }
}

fn boolean(value: Option<&Value>) -> Result<bool> {
    match value.and_then(Value::as_bool) {
        Some(b) => Ok(b),
        None => error("expected boolean"),
    }
}

fn array<'a>(
    value: Option<&'a Value>,
    low: usize,
    high: usize,
    name: &str,
) -> Result<&'a Vec<Value>> {
    match value.and_then(Value::as_array) {
        Some(items) if (low..=high).contains(&items.len()) => Ok(items),
        _ => error(&format!("{name} has invalid count")),
    }
}

fn valid_id(text: &str) -> bool {
    (1..=32).contains(&text.len())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn valid_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn fnum(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

fn get_f64(map: &Map<String, Value>, key: &str) -> f64 {
    map.get(key).map_or(0.0, fnum)
}

/// Validasi + normalisasi settings timeline. `start`/`end` nilai JSON
/// angka (bool/string ditolak seperti `_number` asli).
pub fn settings(value: &Value, start: &Value, end: &Value) -> Result<Value> {
    let value = object(
        value,
        "magnet tracks segments audio speakers breaks blocks z captions",
    )?;
    let start = number(Some(start), 0.0, f64::INFINITY, "start")?;
    let end = number(Some(end), start, f64::INFINITY, "end")?;
    if end <= start {
        return error("end must follow start");
    }
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut speaker_ids: BTreeSet<i64> = BTreeSet::new();
    let mut tracks: Vec<Value> = Vec::new();

    fn identity(item: &Map<String, Value>, ids: &mut BTreeSet<String>) -> Result<String> {
        match item.get("id").and_then(Value::as_str) {
            Some(name) if valid_id(name) && !ids.contains(name) => {
                ids.insert(name.to_string());
                Ok(name.to_string())
            }
            _ => error("invalid or duplicate id"),
        }
    }

    for item in array(value.get("tracks"), 1, 12, "tracks")? {
        let item = object(item, "id type name muted locked speaker color")?;
        let kind = item.get("type").and_then(Value::as_str);
        let name = item.get("name").and_then(Value::as_str);
        let kind = match kind {
            Some(k @ ("video" | "text" | "overlay" | "audio")) => k,
            _ => return error("invalid track type or name"),
        };
        let name = match name {
            Some(n) if (1..=40).contains(&n.chars().count()) => n,
            _ => return error("invalid track type or name"),
        };
        let id = identity(item, &mut ids)?;
        let muted_default = kind == "video" && id != "trk_main";
        let muted = boolean(item.get("muted").or(Some(&json!(muted_default))))?;
        let locked = boolean(item.get("locked").or(Some(&json!(false))))?;
        let mut track = Map::new();
        track.insert("id".into(), json!(id));
        track.insert("type".into(), json!(kind));
        track.insert("name".into(), json!(name));
        track.insert("muted".into(), json!(muted));
        track.insert("locked".into(), json!(locked));
        if kind == "text" {
            let speaker = item.get("speaker").and_then(Value::as_i64);
            let speaker = match speaker {
                Some(s) if (1..=6).contains(&s) && !speaker_ids.contains(&s) => s,
                _ => return error("invalid or duplicate text speaker"),
            };
            let color = item.get("color").cloned().unwrap_or(Value::Null);
            if !color.is_null() && !color.as_str().is_some_and(valid_color) {
                return error("invalid text color");
            }
            speaker_ids.insert(speaker);
            track.insert("speaker".into(), json!(speaker));
            track.insert("color".into(), color);
        } else if item.contains_key("speaker") || item.contains_key("color") {
            return error("speaker and color are text-only");
        }
        tracks.push(Value::Object(track));
    }
    let video_ids: Vec<String> = tracks
        .iter()
        .filter(|t| t["type"] == "video")
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();
    if !video_ids.iter().any(|id| id == "trk_main") || !speaker_ids.contains(&1) {
        return error("needs trk_main video and speaker 1 text track");
    }
    // Namespace id track sendiri; segments dan audio berbagi satu.
    ids.clear();
    let magnet = boolean(value.get("magnet").or(Some(&json!(true))))?;
    let audio_tracks: BTreeSet<String> = tracks
        .iter()
        .filter(|t| t["type"] == "audio")
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();

    fn source(
        item: &Map<String, Value>,
        ids: &mut BTreeSet<String>,
        start: f64,
        end: f64,
    ) -> Result<Map<String, Value>> {
        let a = number(item.get("src_start"), start, end, "src_start")?;
        let b = number(item.get("src_end"), start, end, "src_end")?;
        if b - a < 0.1 - 1e-9 {
            return error("source range needs at least 0.1 s");
        }
        let mut out = Map::new();
        out.insert("id".into(), json!(identity(item, ids)?));
        out.insert("src_start".into(), json!(a));
        out.insert("src_end".into(), json!(b));
        out.insert(
            "speed".into(),
            json!(number(
                item.get("speed").or(Some(&json!(1))),
                0.5,
                2.0,
                "speed"
            )?),
        );
        out.insert(
            "volume".into(),
            json!(number(
                item.get("volume").or(Some(&json!(1))),
                0.0,
                2.0,
                "volume"
            )?),
        );
        Ok(out)
    }

    let mut segments: Vec<Value> = Vec::new();
    for item in array(value.get("segments"), 1, 30, "segments")? {
        let item = object(
            item,
            "id src_start src_end speed volume mute effect transition_out gap track_id tl_start",
        )?;
        let mut segment = source(item, &mut ids, start, end)?;
        let track_id = item
            .get("track_id")
            .map(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| Some("trk_main".to_string()));
        let track_id = match track_id {
            Some(id) if video_ids.contains(&id) => id,
            _ => return error("segment needs a video track"),
        };
        if item.contains_key("track_id") {
            segment.insert("track_id".into(), json!(track_id));
        }
        if track_id == "trk_main" {
            if item.contains_key("tl_start") {
                return error("main segment cannot have tl_start");
            }
        } else {
            if !item.contains_key("tl_start") {
                return error("extra segment needs tl_start");
            }
            let tl_start = number(item.get("tl_start"), 0.0, f64::INFINITY, "tl_start")?;
            segment.insert("tl_start".into(), json!(tl_start));
        }
        let effect = item
            .get("effect")
            .map(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| Some("none".to_string()));
        let effect = match effect.as_deref() {
            Some(e @ ("none" | "slow_zoom" | "shake" | "flash" | "vivid")) => e.to_string(),
            _ => return error("invalid effect"),
        };
        let empty = json!({});
        let transition = object(
            item.get("transition_out").unwrap_or(&empty),
            "type duration",
        )?;
        let trans_kind = transition
            .get("type")
            .map(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| Some("none".to_string()));
        let trans_kind = match trans_kind.as_deref() {
            Some(k @ ("none" | "fade" | "fadewhite" | "fadeblack" | "slideleft")) => k.to_string(),
            _ => return error("invalid transition"),
        };
        let gap = number(item.get("gap").or(Some(&json!(0))), 0.0, 10.0, "gap")?;
        if track_id != "trk_main" && (gap != 0.0 || trans_kind != "none") {
            return error("extra segments cannot have gaps or transitions");
        }
        if magnet && gap != 0.0 {
            return error("magnet requires zero gaps");
        }
        let mute = boolean(item.get("mute").or(Some(&json!(false))))?;
        let duration = number(
            transition.get("duration").or(Some(&json!(0.3))),
            0.1,
            2.0,
            "transition duration",
        )?;
        segment.insert("mute".into(), json!(mute));
        segment.insert("effect".into(), json!(effect));
        segment.insert("gap".into(), json!(gap));
        segment.insert(
            "transition_out".into(),
            json!({"type": trans_kind, "duration": duration}),
        );
        segments.push(Value::Object(segment));
    }

    let mut audio: Vec<Value> = Vec::new();
    for item in array(value.get("audio").or(Some(&json!([]))), 0, 20, "audio")? {
        let item = object(item, "id track_id src_start src_end tl_start speed volume")?;
        let track_id = match item.get("track_id").and_then(Value::as_str) {
            Some(id) if audio_tracks.contains(id) => id.to_string(),
            _ => return error("audio needs an audio track"),
        };
        let mut entry = source(item, &mut ids, start, end)?;
        entry.insert("track_id".into(), json!(track_id));
        let tl_start = number(item.get("tl_start"), 0.0, f64::INFINITY, "tl_start")?;
        entry.insert("tl_start".into(), json!(tl_start));
        audio.push(Value::Object(entry));
    }

    let mut speakers: Vec<Value> = Vec::new();
    for span in array(
        value.get("speakers").or(Some(&json!([]))),
        0,
        500,
        "speakers",
    )? {
        let Some(span) = span.as_array().filter(|s| s.len() == 3) else {
            return error("invalid speaker span");
        };
        let Some(speaker) = span[2].as_i64().filter(|s| (1..=6).contains(s)) else {
            return error("invalid speaker span");
        };
        let a = number(Some(&span[0]), 0.0, f64::INFINITY, "speaker start")?;
        let b = number(Some(&span[1]), 0.0, f64::INFINITY, "speaker end")?;
        let prev_end = speakers
            .last()
            .and_then(|s: &Value| s[1].as_f64())
            .unwrap_or(f64::NEG_INFINITY);
        if b <= a || a < prev_end {
            return error("speaker spans must be sorted and non-overlapping");
        }
        speakers.push(json!([a, b, speaker]));
    }

    let mut breaks: Vec<f64> = Vec::new();
    for t in array(value.get("breaks").or(Some(&json!([]))), 0, 500, "breaks")? {
        breaks.push(number(Some(t), 0.0, f64::INFINITY, "break")?);
    }
    if breaks.windows(2).any(|pair| pair[1] <= pair[0]) {
        return error("breaks must be sorted and unique");
    }

    let mut result = Map::new();
    result.insert("magnet".into(), json!(magnet));
    result.insert("tracks".into(), Value::Array(tracks.clone()));
    result.insert("segments".into(), Value::Array(segments.clone()));
    result.insert("audio".into(), Value::Array(audio));
    result.insert("speakers".into(), Value::Array(speakers));
    result.insert(
        "breaks".into(),
        Value::Array(breaks.iter().map(|t| json!(t)).collect()),
    );

    let main: Vec<&Value> = segments
        .iter()
        .filter(|s| {
            s.get("track_id")
                .and_then(Value::as_str)
                .unwrap_or("trk_main")
                == "trk_main"
        })
        .collect();
    if main.is_empty() {
        return error("needs a main segment");
    }
    let total = plan(&Value::Object(result.clone()), PLAN_FPS as f64)?["total"]
        .as_f64()
        .unwrap_or(0.0);
    for track_id in &video_ids {
        if track_id == "trk_main" {
            continue;
        }
        let mut extra: Vec<&Value> = segments
            .iter()
            .filter(|s| s.get("track_id").and_then(Value::as_str) == Some(track_id.as_str()))
            .collect();
        extra.sort_by(|a, b| {
            get_f64(a.as_object().unwrap(), "tl_start")
                .total_cmp(&get_f64(b.as_object().unwrap(), "tl_start"))
        });
        let mut previous = 0.0f64;
        for segment in extra {
            let tl_start = get_f64(segment.as_object().unwrap(), "tl_start");
            let stop = tl_start + segment_frames(segment) as f64 / PLAN_FPS as f64;
            if stop > total + 1e-9 {
                return error("extra segment outside main duration");
            }
            if tl_start < previous - 1e-9 {
                return error("extra track segments overlap");
            }
            previous = stop;
        }
    }

    fn interval(item: &Value, name: &str, total: f64) -> Result<Map<String, Value>> {
        let item = object(
            item,
            if name == "block" {
                "start end"
            } else {
                "start end track_id style"
            },
        )?;
        let a = item.get("start").and_then(Value::as_f64);
        let b = item.get("end").and_then(Value::as_f64);
        match (a, b) {
            (Some(a), Some(b))
                if a.is_finite() && b.is_finite() && 0.0 <= a && a < b && b <= total + 1e-9 =>
            {
                let mut out = Map::new();
                out.insert("start".into(), json!(a));
                out.insert("end".into(), json!(b));
                Ok(out)
            }
            _ => error(&format!("{name} range out of bounds")),
        }
    }

    if let Some(blocks) = value.get("blocks") {
        let Some(blocks) = blocks.as_object() else {
            return error("invalid block");
        };
        if blocks
            .keys()
            .any(|k| !matches!(k.as_str(), "hook" | "logo" | "banner"))
        {
            return error("invalid block");
        }
        let mut out = Map::new();
        for (key, item) in blocks {
            out.insert(key.clone(), Value::Object(interval(item, "block", total)?));
        }
        result.insert("blocks".into(), Value::Object(out));
    }
    if let Some(z) = value.get("z") {
        let valid = z.as_array().is_some_and(|items| {
            items.len() <= 64
                && items.iter().all(|k| k.as_str().is_some_and(valid_id))
                && items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == items.len()
        });
        if !valid {
            return error("invalid z order");
        }
        result.insert("z".into(), z.clone());
    }
    if let Some(captions) = value.get("captions") {
        let Some(occurrences) = captions.as_object().filter(|o| o.len() <= 500) else {
            return error("invalid caption occurrence");
        };
        let main_ids: BTreeSet<&str> = main.iter().filter_map(|s| s["id"].as_str()).collect();
        let text_ids: BTreeSet<&str> = tracks
            .iter()
            .filter(|t| t["type"] == "text")
            .filter_map(|t| t["id"].as_str())
            .collect();
        let mut out = Map::new();
        for (key, item) in occurrences {
            let key_ok = key.split_once(':').is_some_and(|(prefix, suffix)| {
                valid_id(prefix)
                    && main_ids.contains(prefix)
                    && (suffix == "0"
                        || (!suffix.starts_with('0')
                            && !suffix.is_empty()
                            && suffix.chars().all(|c| c.is_ascii_digit())))
            });
            if !key_ok {
                return error("invalid caption occurrence");
            }
            let mut entry = interval(item, "caption", total)?;
            let item_map = item.as_object().unwrap();
            if let Some(track_id) = item_map.get("track_id") {
                match track_id.as_str() {
                    Some(id) if text_ids.contains(id) => {
                        entry.insert("track_id".into(), json!(id));
                    }
                    _ => return error("caption needs a text track"),
                }
            }
            if let Some(style) = item_map.get("style") {
                if !valid_caption_style(style) {
                    return error("invalid caption style");
                }
                entry.insert("style".into(), style.clone());
            }
            out.insert(key.clone(), Value::Object(entry));
        }
        result.insert("captions".into(), Value::Object(out));
    }
    Ok(Value::Object(result))
}

/// `captions._style(style)` sebatas validasi, lewat modul captions
/// (padanan `_style` yang sama). Key di luar daftar timeline dan
/// `bold` non-bool ditolak sebelum `_style`, sama aslinya.
fn valid_caption_style(style: &Value) -> bool {
    const ALLOWED: [&str; 15] = [
        "font",
        "size",
        "color",
        "active_color",
        "outline_color",
        "outline",
        "shadow",
        "bold",
        "case",
        "x",
        "position",
        "animation",
        "active_mode",
        "fill",
        "shadow_blur",
    ];
    let Some(map) = style.as_object() else {
        return false;
    };
    if map.keys().any(|k| !ALLOWED.contains(&k.as_str())) {
        return false;
    }
    if map.get("bold").is_some_and(|b| !b.is_boolean()) {
        return false;
    }
    crate::captions::normalize_style(Some(style)).is_ok()
}

/// Frame satu segment pada PLAN_FPS (segment tervalidasi).
pub fn segment_frames(segment: &Value) -> i64 {
    let map = segment.as_object();
    let (src_start, src_end, speed) = match map {
        Some(map) => (
            get_f64(map, "src_start"),
            get_f64(map, "src_end"),
            get_f64(map, "speed"),
        ),
        None => (0.0, 0.0, 1.0),
    };
    let frames = ((src_end - src_start) / speed * PLAN_FPS as f64 + 0.5).floor() as i64;
    frames.max(1)
}

/// Urutan layer render: default lalu override `z`. `overlays` array
/// objek `{id, kind}`.
pub fn layer_order(tl: &Value, overlays: &Value) -> Result<Value> {
    let mut default: Vec<String> = Vec::new();
    if let Some(tracks) = tl.get("tracks").and_then(Value::as_array) {
        for track in tracks {
            if track["type"] == "video" && track["id"] != "trk_main" {
                if let Some(id) = track["id"].as_str() {
                    default.push(id.to_string());
                }
            }
        }
    }
    let overlay_items: Vec<&Value> = overlays
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default();
    for pass in 0..2 {
        for overlay in &overlay_items {
            let is_text = overlay["kind"] == "text";
            if (pass == 1) == is_text {
                if let Some(id) = overlay["id"].as_str() {
                    default.push(id.to_string());
                }
            }
        }
    }
    default.extend(["captions", "hook", "logo", "banner"].map(str::to_string));
    let z: Vec<String> = tl
        .get("z")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|k| k.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if z.iter().any(|k| !default.contains(k)) {
        return error("unknown z id");
    }
    let mut out: Vec<Value> = default
        .iter()
        .filter(|k| !z.contains(k))
        .map(|k| json!(k))
        .collect();
    out.extend(z.iter().map(|k| json!(k)));
    Ok(Value::Array(out))
}

/// Rencana frame segment utama: `{fps, runs, total}`.
pub fn plan(tl: &Value, fps: f64) -> Result<Value> {
    let fps = number(Some(&json!(fps)), 1e-9, f64::INFINITY, "fps")?;
    let magnet = tl.get("magnet").and_then(Value::as_bool).unwrap_or(false);
    let empty: Vec<Value> = Vec::new();
    let all_segments = tl
        .get("segments")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let indexed: Vec<(usize, &Value)> = all_segments
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            s.get("track_id")
                .and_then(Value::as_str)
                .unwrap_or("trk_main")
                == "trk_main"
        })
        .collect();
    let segs: Vec<&Map<String, Value>> = indexed
        .iter()
        .map(|(_, s)| s.as_object().unwrap())
        .collect();
    let lengths: Vec<f64> = segs
        .iter()
        .map(|s| (get_f64(s, "src_end") - get_f64(s, "src_start")) / get_f64(s, "speed"))
        .collect();
    let frames: Vec<i64> = lengths
        .iter()
        .map(|t| ((t * fps + 0.5).floor() as i64).max(1))
        .collect();
    let gaps: Vec<i64> = segs
        .iter()
        .map(|s| {
            let gap = if magnet { 0.0 } else { get_f64(s, "gap") };
            (gap * fps + 0.5).floor() as i64
        })
        .collect();
    let mut fades = vec![0i64; segs.len()];
    for i in 0..segs.len().saturating_sub(1) {
        let transition = segs[i].get("transition_out");
        let kind = transition
            .and_then(|t| t.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("none");
        if kind != "none" && (magnet || get_f64(segs[i + 1], "gap") == 0.0) {
            let duration = transition
                .and_then(|t| t.get("duration"))
                .map_or(0.0, fnum)
                .min(0.4 * lengths[i].min(lengths[i + 1]));
            fades[i] = ((duration * fps + 0.5).floor() as i64)
                .min(frames[i] - 1)
                .min(frames[i + 1] - 1)
                .max(0);
        }
    }
    let mut runs: Vec<Value> = Vec::new();
    let mut pos: i64 = 0;
    for (i, seg) in segs.iter().enumerate() {
        let start = pos + gaps[i];
        pos = start + frames[i] - fades[i];
        runs.push(json!({
            "i": indexed[i].0,
            "src_start": seg["src_start"],
            "src_end": seg["src_end"],
            "speed": seg["speed"],
            "out_start": start as f64 / fps,
            "frames": frames[i],
            "gap": gaps[i] as f64 / fps,
            "fade": fades[i] as f64 / fps,
            "out_end": (start + frames[i]) as f64 / fps,
        }));
    }
    Ok(json!({"fps": fps, "runs": runs, "total": pos as f64 / fps}))
}

/// Semua posisi output untuk waktu sumber `t`, terurut.
pub fn src_to_out(plan: &Value, t: f64) -> Value {
    let mut out: Vec<f64> = Vec::new();
    if let Some(runs) = plan.get("runs").and_then(Value::as_array) {
        for run in runs {
            let (src_start, src_end) = (fnum(&run["src_start"]), fnum(&run["src_end"]));
            if src_start <= t && t < src_end {
                let mapped = fnum(&run["out_start"]) + (t - src_start) / fnum(&run["speed"]);
                if mapped < fnum(&run["out_end"]) {
                    out.push(mapped);
                }
            }
        }
    }
    out.sort_by(|a, b| a.total_cmp(b));
    Value::Array(out.iter().map(|v| json!(v)).collect())
}

/// Waktu sumber untuk posisi output `o`; None di luar/gap. Nilai
/// JSON: `src_end` verbatim bila itu yang menang `min()` aslinya.
pub fn out_to_src(plan: &Value, o: f64) -> Option<Value> {
    let runs = plan.get("runs").and_then(Value::as_array)?;
    let owner = runs.iter().rev().find(|r| fnum(&r["out_start"]) <= o)?;
    if o >= fnum(&owner["out_end"]) {
        return None;
    }
    let computed =
        fnum(&owner["src_start"]) + (o - fnum(&owner["out_start"])) * fnum(&owner["speed"]);
    if computed < fnum(&owner["src_end"]) {
        Some(json!(computed))
    } else {
        Some(owner["src_end"].clone())
    }
}

/// Petakan kata transkrip ke waktu output per run (termasuk duplikat
/// sumber). `speakers`/`breaks`/`segments` array JSON; `captions`
/// objek occurrence atau None (objek kosong = None, sama aslinya).
pub fn remap_words(
    words: &Value,
    plan: &Value,
    speakers: &Value,
    breaks: &Value,
    segments: &Value,
    captions: Option<&Value>,
) -> Value {
    let captions = captions.filter(|c| c.as_object().is_some_and(|o| !o.is_empty()));
    let empty: Vec<Value> = Vec::new();
    let word_items = words.as_array().unwrap_or(&empty);
    let runs = plan.get("runs").and_then(Value::as_array).unwrap_or(&empty);
    let speaker_items = speakers.as_array().unwrap_or(&empty);
    let break_items: Vec<f64> = breaks
        .as_array()
        .map(|items| items.iter().map(fnum).collect())
        .unwrap_or_default();
    let segment_items = segments.as_array().unwrap_or(&empty);

    let mut result: Vec<(f64, usize, Value)> = Vec::new();
    for run in runs {
        let (src_start, src_end, speed) = (
            fnum(&run["src_start"]),
            fnum(&run["src_end"]),
            fnum(&run["speed"]),
        );
        let (out_start, out_end) = (fnum(&run["out_start"]), fnum(&run["out_end"]));
        let run_i = run["i"].as_u64().unwrap_or(0) as usize;
        // Tiap run punya kursor break sendiri, termasuk duplikat sumber.
        let mut previous = f64::NEG_INFINITY;
        for (index, word) in word_items.iter().enumerate() {
            let (ws, we) = (fnum(&word["s"]), fnum(&word["e"]));
            let mid = (ws + we) / 2.0;
            if !(src_start <= mid && mid < src_end) {
                continue;
            }
            let s = out_start + (ws.max(src_start) - src_start) / speed;
            let e = out_end.min(out_start + (we.min(src_end) - src_start) / speed);
            let br = break_items
                .iter()
                .any(|t| previous.max(src_start - 1e-9) < *t && *t <= ws);
            previous = ws;
            if e - s > 1e-6 {
                let speaker = speaker_items
                    .iter()
                    .find(|span| {
                        span.as_array().is_some_and(|span| {
                            span.len() == 3 && fnum(&span[0]) <= mid && mid < fnum(&span[1])
                        })
                    })
                    .map(|span| span[2].clone())
                    .unwrap_or_else(|| json!(1));
                let occurrence = captions.map(|_| {
                    let segment_id = segment_items
                        .get(run_i)
                        .and_then(|s| s["id"].as_str())
                        .unwrap_or("");
                    let word_i = word.get("i").cloned().unwrap_or_else(|| json!(index));
                    format!("{segment_id}:{}", py_scalar_str(&word_i))
                });
                let in_captions = occurrence.as_ref().is_some_and(|occ| {
                    captions
                        .and_then(Value::as_object)
                        .is_some_and(|map| map.contains_key(occ))
                });
                let mut mapped = word.as_object().cloned().unwrap_or_default();
                mapped.insert("s".into(), json!(s));
                mapped.insert("e".into(), json!(e));
                mapped.insert("sp".into(), speaker);
                mapped.insert("br".into(), json!(br || in_captions));
                mapped.insert("run".into(), json!(run_i));
                if let Some(occ) = occurrence {
                    mapped.insert("occ".into(), json!(occ));
                }
                result.push((s, index, Value::Object(mapped)));
            }
        }
    }
    result.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    Value::Array(result.into_iter().map(|(_, _, w)| w).collect())
}

/// `f"{value}"` Python untuk skalar JSON (index kata).
fn py_scalar_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Null => "None".to_string(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                let v = n.as_f64().unwrap_or(0.0);
                if v == v.trunc() && v.abs() < 1e16 {
                    format!("{v:.1}")
                } else {
                    format!("{v}")
                }
            }
        }
        other => other.to_string(),
    }
}

/// Migrasi clip legacy (`cuts`/`splits`) ke timeline tervalidasi.
pub fn from_legacy(clip: &Value) -> Result<Value> {
    let clip_start = clip
        .get("start")
        .cloned()
        .ok_or_else(|| Error::value("'start'"))?;
    let clip_end = clip
        .get("end")
        .cloned()
        .ok_or_else(|| Error::value("'end'"))?;
    let start_f = fnum(&clip_start);
    let end_f = fnum(&clip_end);
    let cuts: Vec<(f64, f64)> = clip
        .get("cuts")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|pair| pair.as_array())
                .filter(|pair| pair.len() >= 2)
                .map(|pair| (fnum(&pair[0]), fnum(&pair[1])))
                .collect()
        })
        .unwrap_or_default();
    let splits: Vec<f64> = clip
        .get("splits")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(fnum).collect())
        .unwrap_or_default();
    let mut pieces: Vec<(f64, f64)> = Vec::new();
    let mut pos = start_f;
    for (a, b) in cuts.iter().copied().chain([(end_f, end_f)]) {
        let mut points = vec![pos];
        points.extend(splits.iter().copied().filter(|t| pos < *t && *t < a));
        points.push(a);
        for pair in points.windows(2) {
            if pair[1] - pair[0] >= 0.1 - 1e-9 {
                pieces.push((pair[0], pair[1]));
            }
        }
        pos = b;
    }
    let value = json!({
        "tracks": [
            {"id": "trk_text_1", "type": "text", "name": "Teks Speaker 1", "speaker": 1},
            {"id": "trk_media_1", "type": "overlay", "name": "Overlay"},
            {"id": "trk_main", "type": "video", "name": "Video Utama"},
            {"id": "trk_audio_1", "type": "audio", "name": "Audio & SFX"},
        ],
        "segments": pieces.iter().enumerate().map(|(i, (a, b))| json!({
            "id": format!("s{}", i + 1), "src_start": a, "src_end": b,
        })).collect::<Vec<_>>(),
    });
    settings(&value, &clip_start, &clip_end)
}

/// Cuts legacy setara bila timeline bisa dilipat; None bila tidak.
/// `start`/`end` nilai JSON (tipe angka dipertahankan) atau None
/// untuk ujung segment pertama/terakhir.
pub fn foldable(tl: &Value, start: Option<&Value>, end: Option<&Value>) -> Option<Value> {
    let segments = tl.get("segments")?.as_array()?;
    let non_empty = |key: &str| {
        tl.get(key)
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    };
    if non_empty("audio")
        || non_empty("breaks")
        || ["blocks", "z", "captions"]
            .iter()
            .any(|k| tl.get(k).is_some())
    {
        return None;
    }
    if segments.iter().any(|s| {
        s.get("track_id")
            .and_then(Value::as_str)
            .unwrap_or("trk_main")
            != "trk_main"
    }) {
        return None;
    }
    if let Some(speakers) = tl.get("speakers").and_then(Value::as_array) {
        if speakers.iter().any(|span| {
            span.as_array()
                .is_none_or(|span| span.len() != 3 || span[2] != json!(1))
        }) {
            return None;
        }
    }
    if let Some(tracks) = tl.get("tracks").and_then(Value::as_array) {
        if tracks.iter().any(|t| {
            t.get("muted").and_then(Value::as_bool) == Some(true)
                || t.get("color").is_some_and(|c| !c.is_null())
        }) {
            return None;
        }
    }
    if segments.iter().any(|s| {
        fnum(&s["speed"]) != 1.0
            || fnum(&s["volume"]) != 1.0
            || s.get("mute").and_then(Value::as_bool) == Some(true)
            || s.get("effect").and_then(Value::as_str) != Some("none")
            || s.get("transition_out")
                .and_then(|t| t.get("type"))
                .and_then(Value::as_str)
                != Some("none")
            || fnum(&s["gap"]) != 0.0
    }) {
        return None;
    }
    if segments
        .windows(2)
        .any(|pair| fnum(&pair[1]["src_start"]) < fnum(&pair[0]["src_end"]))
    {
        return None;
    }
    // shortcut: cuts legacy yang bersentuhan kehilangan batasnya saat
    // migrasi; select gabungan frame-nya sama, byte graph tidak.
    let first_start = segments.first().map(|s| s["src_start"].clone());
    let last_end = segments.last().map(|s| s["src_end"].clone());
    let start_value = start.cloned().or(first_start)?;
    let end_value = end.cloned().or(last_end)?;
    let mut lows = vec![start_value];
    lows.extend(segments.iter().map(|s| s["src_end"].clone()));
    let mut highs: Vec<Value> = segments.iter().map(|s| s["src_start"].clone()).collect();
    highs.push(end_value);
    let cuts: Vec<Value> = lows
        .into_iter()
        .zip(highs)
        .filter(|(a, b)| fnum(b) > fnum(a))
        .map(|(a, b)| json!([a, b]))
        .collect();
    Some(Value::Array(cuts))
}

/// Durasi output clip. `fps` diabaikan aslinya juga (plan selalu
/// PLAN_FPS); dipertahankan demi paritas tanda tangan. Nilai JSON:
/// int bila aritmetika legacy-nya int semua, float bila dari plan.
pub fn length(clip: &Value, _fps: f64) -> Result<Value> {
    let start = clip.get("start").ok_or_else(|| Error::value("'start'"))?;
    let end = clip.get("end").ok_or_else(|| Error::value("'end'"))?;
    fn legacy(start: &Value, end: &Value, cuts: &[(Value, Value)]) -> Value {
        let ints: Option<Vec<i64>> = std::iter::once(start)
            .chain(std::iter::once(end))
            .chain(cuts.iter().flat_map(|(a, b)| [a, b]))
            .map(Value::as_i64)
            .collect();
        if let Some(ints) = ints {
            let mut total = ints[1] - ints[0];
            for pair in ints[2..].chunks(2) {
                total -= pair[1] - pair[0];
            }
            json!(total)
        } else {
            let cut_total: f64 = cuts.iter().map(|(a, b)| fnum(b) - fnum(a)).sum();
            json!(fnum(end) - fnum(start) - cut_total)
        }
    }
    fn cut_pairs(clip: &Value) -> Vec<(Value, Value)> {
        clip.get("cuts")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|pair| pair.as_array())
                    .filter(|pair| pair.len() >= 2)
                    .map(|pair| (pair[0].clone(), pair[1].clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
    match clip.get("timeline").filter(|t| !t.is_null()) {
        None => Ok(legacy(start, end, &cut_pairs(clip))),
        Some(tl) => match foldable(tl, Some(start), Some(end)) {
            Some(cuts) => {
                let pairs: Vec<(Value, Value)> = cuts
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|pair| (pair[0].clone(), pair[1].clone()))
                    .collect();
                Ok(legacy(start, end, &pairs))
            }
            None => Ok(plan(tl, PLAN_FPS as f64)?["total"].clone()),
        },
    }
}

/// Keyframe sumber absolut (array `[t, ...]` atau objek `{t, ...}`)
/// ke key output, dengan lompatan keras di tepi cut.
// !(raw < 1.0) disengaja: NaN -> ratio 1, sama min(1, nan) Python.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn remap_keys(keys: &Value, plan: &Value) -> Value {
    let empty: Vec<Value> = Vec::new();
    let key_items = keys.as_array().unwrap_or(&empty);
    if key_items.is_empty() {
        return json!([]);
    }
    let objects = key_items[0].is_object();
    let fields: Vec<String> = if objects {
        key_items[0]
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| k.as_str() != "t")
            .cloned()
            .collect()
    } else {
        let width = key_items[0].as_array().map_or(0, |a| a.len());
        (1..width).map(|i| i.to_string()).collect()
    };
    fn key_time(key: &Value, objects: bool) -> f64 {
        if objects {
            fnum(&key["t"])
        } else {
            key.as_array().and_then(|a| a.first()).map_or(0.0, fnum)
        }
    }
    fn key_field(key: &Value, field: &str, objects: bool) -> Value {
        if objects {
            key[field].clone()
        } else {
            let index: usize = field.parse().unwrap_or(0);
            key.as_array()
                .and_then(|a| a.get(index))
                .cloned()
                .unwrap_or_else(|| json!(0))
        }
    }
    // a + (b - a) * ratio dengan menara angka Python: int semua -> int.
    fn interpolate(a: &Value, b: &Value, ratio: Option<i64>, ratio_f: f64) -> Value {
        if let (Some(a), Some(b), Some(ratio)) = (a.as_i64(), b.as_i64(), ratio) {
            json!(a + (b - a) * ratio)
        } else {
            json!(fnum(a) + (fnum(b) - fnum(a)) * ratio_f)
        }
    }
    let mut points: Vec<&Value> = key_items.iter().collect();
    points.sort_by(|a, b| key_time(a, objects).total_cmp(&key_time(b, objects)));

    let at = |t: f64, out: f64| -> Value {
        let a = points
            .iter()
            .rev()
            .find(|k| key_time(k, objects) <= t)
            .unwrap_or(&points[0]);
        let b = points
            .iter()
            .find(|k| key_time(k, objects) > t)
            .unwrap_or(a);
        let (ta, tb) = (key_time(a, objects), key_time(b, objects));
        // ratio = max(0, min(1, ...)) Python: ujungnya int 0/1.
        let (ratio_int, ratio_f) = if tb == ta {
            (Some(0), 0.0)
        } else {
            let raw = (t - ta) / (tb - ta);
            if !(raw < 1.0) {
                (Some(1), 1.0)
            } else if raw <= 0.0 {
                (Some(0), 0.0)
            } else {
                (None, raw)
            }
        };
        let values: Vec<Value> = fields
            .iter()
            .map(|field| {
                interpolate(
                    &key_field(a, field, objects),
                    &key_field(b, field, objects),
                    ratio_int,
                    ratio_f,
                )
            })
            .collect();
        if objects {
            let mut out_map = Map::new();
            out_map.insert("t".into(), json!(out));
            for (field, value) in fields.iter().zip(values) {
                out_map.insert(field.clone(), value);
            }
            Value::Object(out_map)
        } else {
            let mut row = vec![json!(out)];
            row.extend(values);
            Value::Array(row)
        }
    };

    let runs = plan.get("runs").and_then(Value::as_array).unwrap_or(&empty);
    // Dict float Python: key sama persis ditimpa, urutan key pertama.
    let mut mapped: Vec<(f64, Value)> = Vec::new();
    let mut edges: Vec<f64> = Vec::new();
    let put = |mapped: &mut Vec<(f64, Value)>, t: f64, value: Value| {
        if let Some(slot) = mapped.iter_mut().find(|(k, _)| *k == t) {
            slot.1 = value;
        } else {
            mapped.push((t, value));
        }
    };
    for (index, run) in runs.iter().enumerate() {
        let (src_start, src_end, speed) = (
            fnum(&run["src_start"]),
            fnum(&run["src_end"]),
            fnum(&run["speed"]),
        );
        let out_start = fnum(&run["out_start"]);
        // Satu mikrodetik sebelum batas masuk: interpolasi tidak
        // menjembatani cut.
        let mut end = fnum(&run["out_end"]);
        if index + 1 < runs.len() {
            end = end.min(fnum(&runs[index + 1]["out_start"]) - 1e-6);
        }
        if end < out_start {
            continue;
        }
        for key in &points {
            let t = key_time(key, objects);
            let o = out_start + (t - src_start) / speed;
            if src_start <= t && t < src_end && o <= end {
                let value = at(t, o);
                put(&mut mapped, o, value);
            }
        }
        let start_value = at(src_start, out_start);
        put(&mut mapped, out_start, start_value);
        let end_src = src_end.min(src_start + (end - out_start) * speed);
        let end_value = at(end_src, end);
        put(&mut mapped, end, end_value);
        for edge in [out_start, end] {
            if !edges.contains(&edge) {
                edges.push(edge);
            }
        }
    }
    mapped.sort_by(|a, b| a.0.total_cmp(&b.0));
    if mapped.len() > 80 {
        let interior: Vec<f64> = mapped
            .iter()
            .map(|(t, _)| *t)
            .filter(|t| !edges.contains(t))
            .collect();
        let budget = 80i64 - edges.len() as i64;
        let mut kept: Vec<f64> = edges.clone();
        if budget > 0 && !interior.is_empty() {
            for i in 0..budget {
                let pick = (i as f64 * (interior.len() - 1) as f64 / (budget - 1).max(1) as f64
                    + 0.5)
                    .floor() as usize;
                let t = interior[pick.min(interior.len() - 1)];
                if !kept.contains(&t) {
                    kept.push(t);
                }
            }
        }
        mapped.retain(|(t, _)| kept.contains(t));
    }
    Value::Array(mapped.into_iter().map(|(_, v)| v).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        from_legacy(&json!({"start": 0, "end": 6})).unwrap()
    }

    fn make(base: &Value, segments: Value, extra: Value) -> Value {
        let mut value = base.clone();
        value["segments"] = segments;
        if let (Some(map), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            for (k, v) in extra {
                map.insert(k.clone(), v.clone());
            }
        }
        settings(&value, &json!(0), &json!(6)).unwrap()
    }

    // check.py test_milestone_timeline.
    #[test]
    fn legacy_migration_and_foldable() {
        let legacy = json!({"start": 0, "end": 6, "cuts": [[1, 2], [4, 5]], "splits": [3]});
        let migrated = from_legacy(&legacy).unwrap();
        assert_eq!(
            foldable(&migrated, Some(&json!(0)), Some(&json!(6))).unwrap(),
            json!([[1.0, 2.0], [4.0, 5.0]])
        );
        let spans: Vec<Value> = migrated["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| json!([s["src_start"], s["src_end"]]))
            .collect();
        assert_eq!(
            spans,
            vec![
                json!([0.0, 1.0]),
                json!([2.0, 3.0]),
                json!([3.0, 4.0]),
                json!([5.0, 6.0])
            ]
        );
        let trimmed = make(
            &base(),
            json!([{"id": "s", "src_start": 1, "src_end": 5}]),
            json!({}),
        );
        assert_eq!(
            foldable(&trimmed, Some(&json!(0)), Some(&json!(6))).unwrap(),
            json!([[0, 1.0], [5.0, 6]])
        );
    }

    #[test]
    fn plan_speed_fade_gap_frames() {
        let edited = make(
            &base(),
            json!([
                {"id": "s1", "src_start": 2, "src_end": 4, "speed": 2,
                 "transition_out": {"type": "fade", "duration": 0.3}},
                {"id": "s2", "src_start": 0, "src_end": 2, "speed": 0.5},
            ]),
            json!({}),
        );
        let p = plan(&edited, 30.0).unwrap();
        let frames: Vec<Value> = p["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["frames"].clone())
            .collect();
        assert_eq!(frames, vec![json!(30), json!(120)]);
        assert_eq!(p["runs"][0]["fade"], 0.3);
        assert_eq!(p["total"], 4.7);

        let gap = make(
            &base(),
            json!([
                {"id": "s1", "src_start": 0, "src_end": 0.1,
                 "transition_out": {"type": "fade", "duration": 2}},
                {"id": "s2", "src_start": 1, "src_end": 2, "gap": 0.25},
            ]),
            json!({"magnet": false}),
        );
        let gp = plan(&gap, 30.0).unwrap();
        assert_eq!(gp["runs"][1]["gap"].as_f64().unwrap(), 8.0 / 30.0);
        assert_eq!(gp["runs"][0]["fade"], 0.0);
        assert_eq!(out_to_src(&gp, 0.2), None);

        let mut clamp = gap.clone();
        clamp["segments"][1]["gap"] = json!(0);
        assert_eq!(
            plan(&clamp, 30.0).unwrap()["runs"][0]["fade"]
                .as_f64()
                .unwrap(),
            1.0 / 30.0
        );

        let one_frame = make(
            &base(),
            json!([
                {"id": "s1", "src_start": 0, "src_end": 0.1, "speed": 2,
                 "transition_out": {"type": "fade"}},
                {"id": "s2", "src_start": 1, "src_end": 2},
            ]),
            json!({}),
        );
        assert_eq!(plan(&one_frame, 10.0).unwrap()["runs"][0]["fade"], 0.0);
        assert_eq!(out_to_src(&p, 0.8), Some(json!((0.8 - 0.7) * 0.5)));
        assert_eq!(out_to_src(&p, -1.0), None);
        assert_eq!(out_to_src(&p, p["total"].as_f64().unwrap()), None);
    }

    #[test]
    fn remap_words_and_keys() {
        let words = json!([
            {"i": 0, "w": "alpha", "s": 0.2, "e": 0.4},
            {"i": 1, "w": "beta", "s": 0.8, "e": 1.0},
            {"i": 2, "w": "gone", "s": 4.5, "e": 4.8},
            {"i": 3, "w": "gamma", "s": 2.2, "e": 2.4},
            {"i": 4, "w": "delta", "s": 3.2, "e": 3.4},
        ]);
        let duplicate = make(
            &base(),
            json!([
                {"id": "a", "src_start": 2, "src_end": 4, "speed": 2},
                {"id": "b", "src_start": 0, "src_end": 2},
                {"id": "c", "src_start": 0, "src_end": 2},
            ]),
            json!({"speakers": [[0.7, 1.5, 2]], "breaks": [0.7]}),
        );
        let mapped = remap_words(
            &words,
            &plan(&duplicate, 30.0).unwrap(),
            &duplicate["speakers"],
            &duplicate["breaks"],
            &json!([]),
            None,
        );
        let names: Vec<&str> = mapped
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["w"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["gamma", "delta", "alpha", "beta", "alpha", "beta"]
        );
        assert!((mapped[0]["s"].as_f64().unwrap() - 0.1).abs() < 1e-9);
        let breaks = mapped
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["br"] == true)
            .count();
        assert_eq!(breaks, 2);
        let speakers: Vec<Value> = mapped
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["sp"].clone())
            .collect();
        assert_eq!(
            speakers,
            vec![json!(1), json!(1), json!(1), json!(2), json!(1), json!(2)]
        );

        let keys = remap_keys(&json!([[0, 0], [6, 1]]), &plan(&duplicate, 30.0).unwrap());
        assert!(keys.as_array().unwrap().windows(2).any(|pair| {
            (pair[0][0].as_f64().unwrap() - pair[1][0].as_f64().unwrap()).abs() < 2e-6
                && (pair[0][1].as_f64().unwrap() - pair[1][1].as_f64().unwrap()).abs() > 0.3
        }));
        let many: Vec<Value> = (0..601)
            .map(|i| json!([i as f64 / 100.0, i as f64 / 600.0]))
            .collect();
        assert_eq!(
            remap_keys(&Value::Array(many), &plan(&duplicate, 30.0).unwrap())
                .as_array()
                .unwrap()
                .len(),
            80
        );
    }

    #[test]
    fn validation_rejects_like_check_py() {
        let base = base();
        let mut invalid: Vec<Value> = Vec::new();
        let mut push = |mut value: Value| {
            invalid.push(std::mem::take(&mut value));
        };
        let mut v = base.clone();
        v["unknown"] = json!(1);
        push(v);
        let mut v = base.clone();
        v["magnet"] = json!(1);
        push(v);
        let mut v = base.clone();
        v["tracks"] = json!([]);
        push(v);
        let mut v = base.clone();
        v["segments"] = json!([]);
        push(v);
        let mut v = base.clone();
        v["speakers"] = json!([[0, 2, 1], [1, 3, 2]]);
        push(v);
        let mut v = base.clone();
        v["breaks"] = json!([1, 1]);
        push(v);
        let mut v = base.clone();
        v["audio"] = json!([{"id": "a", "track_id": "trk_main", "src_start": 0, "src_end": 1, "tl_start": 0}]);
        push(v);
        for (field, value) in [
            ("speed", json!(0.49)),
            ("volume", json!(3)),
            ("mute", json!(0)),
            ("gap", json!(1)),
            ("effect", json!("bad")),
            ("src_end", json!(0.01)),
            ("transition_out", json!({"type": "bad"})),
        ] {
            let mut v = base.clone();
            v["segments"][0][field] = value;
            push(v);
        }
        for value in invalid {
            let err = settings(&value, &json!(0), &json!(6)).unwrap_err();
            assert!(err.to_string().starts_with("timeline: "), "{err}");
        }
        let mut z = base.clone();
        z["z"] = json!(["unknown"]);
        assert_eq!(
            layer_order(&z, &json!([])).unwrap_err().to_string(),
            "timeline: unknown z id"
        );
    }

    // check.py test_m3_backend: field baru blocks/z/captions + track video ekstra.
    #[test]
    fn m3_extra_tracks_blocks_z_captions() {
        let base = from_legacy(&json!({"start": 0, "end": 2})).unwrap();
        assert!(
            base.get("blocks").is_none()
                && base.get("z").is_none()
                && base.get("captions").is_none()
        );
        assert!(base["segments"][0].get("track_id").is_none());
        let mut full = base.clone();
        full["tracks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "trk_top", "type": "video", "name": "Top"}));
        full["segments"].as_array_mut().unwrap().push(json!({
            "id": "top", "src_start": 1, "src_end": 1.5, "track_id": "trk_top", "tl_start": 0.5,
        }));
        full["blocks"] = json!({
            "hook": {"start": 0.5, "end": 1.5},
            "logo": {"start": 0.5, "end": 1.5},
            "banner": {"start": 0.5, "end": 1.5},
        });
        full["z"] = json!(["captions", "trk_top", "hook", "logo", "banner"]);
        full["captions"] = json!({
            "s1:0": {"start": 0, "end": 0.5},
            "s1:1": {"start": 1, "end": 1.8, "track_id": "trk_text_1",
                     "style": {"color": "#FF0000", "active_mode": "none", "size": 40}},
        });
        let valid = settings(&full, &json!(0), &json!(2)).unwrap();
        assert_eq!(valid["blocks"], full["blocks"]);
        // captions: start/end jadi float, style verbatim.
        assert_eq!(
            valid["captions"]["s1:1"]["style"],
            full["captions"]["s1:1"]["style"]
        );
        assert_eq!(valid["captions"]["s1:0"]["start"], 0.0);
        assert_eq!(
            valid["tracks"].as_array().unwrap().last().unwrap()["muted"],
            true
        );
        let p = plan(&valid, 30.0).unwrap();
        assert_eq!(p["total"], 2.0);
        assert_eq!(p["runs"].as_array().unwrap().len(), 1);
    }
}
