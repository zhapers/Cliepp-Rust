//! Padanan `clipx/pipeline.py`: probe -> transcript -> highlights ->
//! render, plus fill-subtitles/track/translate. Emit = (stage,
//! progress, message) sama event dict asli. Cancel = AtomicBool job.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};

use crate::config::{self, Error, Result, Settings};
use crate::posts::SourceInput;
use crate::storage::Storage;
use crate::{
    ai_meta, background, captions, export as export_settings, face, hook, llm, media, posts,
    project, reframe, timeline, transcribe,
};

pub type Emit<'a> = &'a (dyn Fn(&str, f64, &str) + Sync);

pub fn check_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Error::Runtime("operation cancelled".to_string()));
    }
    Ok(())
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    if getrandom::fill(&mut buf).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for (i, b) in buf.iter_mut().enumerate() {
            *b = (nanos >> ((i % 16) * 8)) as u8;
        }
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Padanan `slugify`: NFKD -> ascii -> [^a-zA-Z0-9]+ jadi '-'.
/// Dekomposisi Latin umum dipetakan; sisanya non-ascii dibuang
/// (sama encode ascii ignore untuk aksara tanpa dekomposisi).
pub fn slugify(title: &str, limit: usize) -> String {
    let mut ascii = String::new();
    for ch in title.chars() {
        match ch {
            c if c.is_ascii() => ascii.push(c),
            'à'..='å' | 'À'..='Å' => ascii.push('a'),
            'è'..='ë' | 'È'..='Ë' => ascii.push('e'),
            'ì'..='ï' | 'Ì'..='Ï' => ascii.push('i'),
            'ò'..='ö' | 'Ò'..='Ö' => ascii.push('o'),
            'ù'..='ü' | 'Ù'..='Ü' => ascii.push('u'),
            'ý' | 'ÿ' | 'Ý' => ascii.push('y'),
            'ñ' | 'Ñ' => ascii.push('n'),
            'ç' | 'Ç' => ascii.push('c'),
            // NFKD tanpa dekomposisi (ß æ œ ø đ ł ı) dibuang, sama
            // encode("ascii","ignore") asli; differential membuktikan.
            'ğ' | 'Ğ' => ascii.push('g'),
            'ą' | 'Ą' => ascii.push('a'),
            'ć' | 'Ć' => ascii.push('c'),
            'ę' | 'Ę' => ascii.push('e'),
            'ń' | 'Ń' => ascii.push('n'),
            'ś' | 'Ś' => ascii.push('s'),
            'ź' | 'Ź' | 'ż' | 'Ż' => ascii.push('z'),
            'ş' | 'Ş' => ascii.push('s'),
            'İ' => ascii.push('i'),
            'ﬀ' => ascii.push_str("ff"),
            'ﬁ' => ascii.push_str("fi"),
            'ﬂ' => ascii.push_str("fl"),
            'ﬃ' => ascii.push_str("ffi"),
            'ﬄ' => ascii.push_str("ffl"),
            c if ('\u{300}'..='\u{36f}').contains(&c) => {}
            _ => {}
        }
    }
    let mut slug = String::new();
    let mut last_dash = true; // strip awal
    for ch in ascii.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    slug.chars()
        .take(limit)
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

pub fn export_name(
    title: &str,
    format_name: &str,
    lang: &str,
    source_lang: &str,
    plain: bool,
    fallback: &str,
) -> String {
    let cleaned: String = title
        .chars()
        .filter(|c| {
            !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                && (*c as u32) >= 0x20
                && !(0x7f..=0x9f).contains(&(*c as u32))
        })
        .collect();
    let mut name: String = cleaned
        .trim_end_matches(['.', ' '])
        .chars()
        .take(120)
        .collect();
    name = name.trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() {
        name = fallback.to_string();
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.chars().count() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..]
                .chars()
                .all(|c| ('1'..='9').contains(&c) || "¹²³".contains(c)));
    if reserved {
        name = format!("_{name}");
    }
    let mut suffix = String::new();
    if format_name != "9:16" && format_name != "source" {
        suffix += &format!(" {}", format_name.replace(':', "x"));
    }
    if !lang.is_empty() && !source_lang.is_empty() && lang != source_lang {
        suffix += &format!(" ({lang})");
    }
    if plain {
        suffix += " (plain)";
    }
    let keep = 120usize.saturating_sub(suffix.chars().count());
    let head: String = name.chars().take(keep).collect();
    format!("{}{suffix}", head.trim_end_matches(['.', ' ']))
}

pub fn export_path(directory: &Path, name: &str, container: &str, previous: &str) -> PathBuf {
    let mut target = directory.join(format!("{name}.{container}"));
    if !previous.is_empty() {
        let own = Path::new(previous);
        if let (Some(parent), Some(stem)) = (own.parent(), own.file_stem()) {
            let stem = stem.to_string_lossy().into_owned();
            let suffix_ok = own
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(container));
            let stem_ok = stem.eq_ignore_ascii_case(name)
                || stem
                    .strip_prefix(&format!("{name} ("))
                    .and_then(|rest| rest.strip_suffix(')'))
                    .is_some_and(|n| n.parse::<u64>().is_ok_and(|v| v >= 2) && !n.starts_with('0'));
            if config::resolve_path(parent) == config::resolve_path(directory)
                && own.is_file()
                && suffix_ok
                && stem_ok
            {
                return own.to_path_buf();
            }
        }
    }
    let mut index = 2u64;
    while target.exists()
        && (previous.is_empty()
            || config::resolve_path(&target) != config::resolve_path(Path::new(previous))
            || !target.is_file())
    {
        target = directory.join(format!("{name} ({index}).{container}"));
        index += 1;
    }
    target
}

pub fn language(lang: &str) -> Result<&str> {
    if !lang.is_empty()
        && lang.len() <= 32
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Ok(lang)
    } else {
        Err(Error::value("invalid transcript language"))
    }
}

pub fn transcript_path(storage: &Storage, data: &Value, lang: &str) -> Result<PathBuf> {
    let pid = data.get("id").and_then(Value::as_str).unwrap_or("");
    let current = data.get("language").and_then(Value::as_str).unwrap_or("");
    let name = if !lang.is_empty() && lang != current {
        format!("transcript.{}.json", language(lang)?)
    } else {
        "transcript.json".to_string()
    };
    Ok(project::project_dir(storage, pid)?.join(name))
}

fn clip_of<'a>(data: &'a Value, clip_id: &str) -> Result<&'a Value> {
    data.get("clips")
        .and_then(Value::as_array)
        .and_then(|clips| {
            clips
                .iter()
                .find(|c| c.get("id").and_then(Value::as_str) == Some(clip_id))
        })
        .ok_or_else(|| Error::value(format!("unknown clip: {clip_id}")))
}

fn status(storage: &Storage, pid: &str, status: &str, error: &str) -> Result<Value> {
    let status = status.to_string();
    let error = error.to_string();
    project::update(storage, pid, move |data| {
        data["status"] = json!(status);
        data["error"] = json!(error);
        Ok(())
    })
}

fn num(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).unwrap_or(0.0)
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Padanan `snap_edges` persis (termasuk tie-break min pasangan).
pub fn snap_edges(
    clips: &mut [Value],
    words: &[Value],
    duration: f64,
    min_seconds: f64,
    max_seconds: f64,
    ranges: &[(f64, f64)],
) {
    let word_text = |w: &Value| w.get("w").and_then(Value::as_str).unwrap_or("").to_string();
    let sentence_end = |text: &str| {
        let trimmed = text.trim_end_matches(['"', '\'', ')', ']']);
        trimmed.ends_with(['.', '!', '?'])
    };
    let mut starts: Vec<(f64, f64)> = Vec::new();
    let mut ends: Vec<(f64, f64)> = Vec::new();
    for (i, word) in words.iter().enumerate() {
        let s = num(word.get("s"));
        let e = num(word.get("e"));
        if i == 0
            || sentence_end(&word_text(&words[i - 1]))
            || s - num(words[i - 1].get("e")) >= 0.6 - 1e-9
        {
            starts.push((s, round3((s - 0.15).max(0.0))));
        }
        if sentence_end(&word_text(word))
            || (i + 1 < words.len() && num(words[i + 1].get("s")) - e >= 0.6 - 1e-9)
        {
            ends.push((e, round3((e + 0.15).min(duration))));
        }
    }
    let bounds: Vec<(f64, f64)> = clips
        .iter()
        .map(|c| (num(c.get("start")), num(c.get("end"))))
        .collect();
    for (i, clip) in clips.iter_mut().enumerate() {
        let (start, end) = bounds[i];
        if llm::matches_range(start, end, ranges) {
            continue;
        }
        let floor = if i > 0 { bounds[i - 1].1 } else { 0.0 };
        let ceiling = if i + 1 < bounds.len() {
            bounds[i + 1].0
        } else {
            duration
        };
        let mut a: Vec<(f64, f64, i64)> = starts
            .iter()
            .filter(|(at, _)| start - 3.0 <= *at && *at <= start + 2.0)
            .map(|(at, edge)| (*edge, (at - start).abs(), 1))
            .collect();
        a.push((start, 0.0, 0));
        let mut b: Vec<(f64, f64, i64)> = ends
            .iter()
            .filter(|(at, _)| end - 2.0 <= *at && *at <= end + 3.0)
            .map(|(at, edge)| (*edge, (at - end).abs(), 1))
            .collect();
        b.push((end, 0.0, 0));
        let mut best: Option<(f64, f64, i64, f64)> = None;
        for (left, da, sa) in &a {
            for (right, db, sb) in &b {
                if floor <= *left
                    && left < right
                    && *right <= ceiling
                    && min_seconds - 1e-9 <= right - left
                    && right - left <= max_seconds + 1e-9
                {
                    let cand = (*left, *right, sa + sb, da + db);
                    let better = match best {
                        None => true,
                        Some(cur) => (-cand.2, cand.3) < (-cur.2, cur.3),
                    };
                    if better {
                        best = Some(cand);
                    }
                }
            }
        }
        if let Some((left, right, _, _)) = best {
            clip["start"] = json!(left);
            clip["end"] = json!(right);
        }
    }
}

fn whisper_dir(storage: &Storage, settings: &Settings) -> PathBuf {
    if settings.whisper_dir.trim().is_empty() {
        storage.whisper_models_dir()
    } else {
        PathBuf::from(settings.whisper_dir.trim())
    }
}

fn tags_of(data: &Value) -> Vec<String> {
    data.get("post_tags")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn sources_of(data: &Value) -> Vec<String> {
    match data.get("post_source") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(Value::String(text)) if !text.is_empty() => vec![text.clone()],
        _ => Vec::new(),
    }
}

/// Padanan `analyze`.
#[allow(clippy::too_many_arguments)]
pub fn analyze(
    storage: &Storage,
    pid: &str,
    settings_in: &Settings,
    emit: Emit,
    cancel: Option<&AtomicBool>,
    retranscribe: bool,
) -> Result<Value> {
    let data = status(storage, pid, "analyzing", "")?;
    let outcome = analyze_inner(storage, pid, &data, settings_in, emit, cancel, retranscribe);
    face::release_detector();
    background::release_session();
    match outcome {
        Ok(value) => Ok(value),
        Err(error) => {
            let _ = status(storage, pid, "error", &error.to_string());
            Err(error)
        }
    }
}

fn analyze_inner(
    storage: &Storage,
    pid: &str,
    data: &Value,
    settings_in: &Settings,
    emit: Emit,
    cancel: Option<&AtomicBool>,
    retranscribe: bool,
) -> Result<Value> {
    check_cancel(cancel)?;
    let options = data.get("options").cloned().unwrap_or_else(|| json!({}));
    let mut settings = settings_in.clone();
    if let Some(v) = options.get("min_seconds").and_then(Value::as_f64) {
        settings.min_seconds = v;
    }
    if let Some(v) = options.get("max_seconds").and_then(Value::as_f64) {
        settings.max_seconds = v;
    }
    if let Some(v) = options.get("title_language").and_then(Value::as_str) {
        settings.title_language = v.to_string();
    }
    settings.clamp();
    let count = options
        .get("count")
        .and_then(Value::as_i64)
        .unwrap_or(settings.clip_count);
    if count < 1 {
        return Err(Error::value("clip count must be positive"));
    }
    let video = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    emit(
        "probe",
        0.01,
        &format!(
            "reading {}",
            video
                .file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        ),
    );
    let info = media::probe(&video)?;
    let cache = transcript_path(storage, data, "")?;
    let mut transcript: Option<Value> = if cache.exists() && !retranscribe {
        transcribe::load_transcript(&cache).ok()
    } else {
        None
    };
    if let Some(existing) = &transcript {
        let wanted = transcribe::parse_source(&settings.whisper_model)
            .map(|s| s.model_arg())
            .unwrap_or_default();
        let model = existing.get("model").and_then(Value::as_str).unwrap_or("");
        if model != wanted && model != settings.whisper_model && model != "srt" {
            transcript = None;
        }
    }
    let new_transcript = transcript.is_none();
    let transcript = match transcript {
        Some(t) => t,
        None => {
            let model_dir = whisper_dir(storage, &settings);
            let progress = |fraction: f64, message: &str| {
                emit("transcribe", 0.03 + 0.67 * fraction, message);
            };
            let opts = transcribe::TranscribeOptions {
                model_source: &settings.whisper_model,
                model_dir: &model_dir,
                language: None,
                progress: Some(&progress),
                cancel,
            };
            transcribe::transcribe(&video, Some(&cache), &opts, 0.0, None)?
        }
    };
    check_cancel(cancel)?;
    emit("plan", 0.72, &format!("asking {}", settings.model));
    let direction = options
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or("");
    let post_tags = tags_of(data);
    let mut clips = llm::suggest_clips(
        storage.config_dir(),
        &transcript,
        info.duration,
        &settings,
        direction,
        count,
        cancel,
        !post_tags.is_empty(),
    )?;
    if clips.is_empty() && !direction.trim().is_empty() {
        let result = status(storage, pid, "ready", "")?;
        emit("done", 1.0, "No part matches the prompt.");
        return Ok(result);
    }
    let words = captions::flatten_words(&transcript);
    snap_edges(
        &mut clips,
        &words,
        info.duration,
        settings.min_seconds,
        settings.max_seconds,
        &llm::requested_ranges(direction),
    );
    let prefs = ai_meta::load_ai_prefs(storage.config_dir());
    let auto_polish = prefs
        .get("auto_polish_hook")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    for (index, clip) in clips.iter_mut().enumerate() {
        check_cancel(cancel)?;
        let hook_text = clip
            .get("hook")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let hook_text = hook_text.as_str();
        let score = hook::score(hook_text);
        clip["hook_score"] = score.clone();
        if auto_polish
            && (index as i64) < count
            && score.get("band").and_then(Value::as_str) == Some("WEAK")
            && settings.has_llm()
        {
            let (start, end) = (num(clip.get("start")), num(clip.get("end")));
            let text = words
                .iter()
                .filter(|w| num(w.get("e")) > start && num(w.get("s")) < end)
                .filter_map(|w| w.get("w").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            let generated = llm::write_hook(
                storage.config_dir(),
                &text,
                clip.get("title").and_then(Value::as_str).unwrap_or(""),
                &settings,
                transcript
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                cancel,
                score.get("tip").and_then(Value::as_str).unwrap_or(""),
                false,
                hook_text,
                true,
                None,
            );
            match generated {
                Ok(generated) => {
                    let new_hook = generated.get("hook").and_then(Value::as_str).unwrap_or("");
                    let improved = hook::score(new_hook);
                    if num(improved.get("verdict")) > num(score.get("verdict")) {
                        clip["hook"] = json!(new_hook);
                        clip["hook_score"] = improved;
                    }
                }
                Err(error) if cancelled(cancel) => return Err(error),
                Err(_) => continue, // polish opsional tidak menggagalkan analyze
            }
        }
    }
    check_cancel(cancel)?;
    let sources = sources_of(data);
    let mut final_clips: Vec<Value> = Vec::new();
    for mut clip in clips {
        let description = posts::compose_description(
            clip.get("description")
                .and_then(Value::as_str)
                .unwrap_or(""),
            &post_tags,
            SourceInput::List(&sources),
        )?;
        clip["id"] = json!(random_hex(6));
        clip["selected"] = json!(true);
        clip["description"] = json!(description);
        clip["crop"] = config::default_clip_crop();
        clip["style"] = Value::Null;
        final_clips.push(clip);
    }
    let language = transcript
        .get("language")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .unwrap_or("und")
        .to_string();
    let directory = project::project_dir(storage, pid)?;
    let mut removed_ids: Vec<String> = Vec::new();
    let clip_ids: HashSet<String> = final_clips
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let result = project::update(storage, pid, |current| {
        if let Some(old) = current.get("clips").and_then(Value::as_array) {
            for clip in old {
                if let Some(id) = clip.get("id").and_then(Value::as_str) {
                    removed_ids.push(id.to_string());
                }
            }
        }
        current["source"]["duration"] = json!(info.duration);
        current["source"]["width"] = json!(info.width);
        current["source"]["height"] = json!(info.height);
        let old_language = current
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if new_transcript || old_language != language {
            if let Ok(entries) = std::fs::read_dir(&directory) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with("transcript.")
                        && name.ends_with(".json")
                        && name != "transcript.json"
                    {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
            current["languages"] = json!([]);
        }
        current["status"] = json!("ready");
        current["error"] = json!("");
        current["language"] = json!(language);
        current["clips"] = Value::Array(final_clips.clone());
        let mut languages = vec![language.clone()];
        if let Some(existing) = current.get("languages").and_then(Value::as_array) {
            for item in existing {
                if let Some(text) = item.as_str() {
                    if !languages.iter().any(|l| l == text) {
                        languages.push(text.to_string());
                    }
                }
            }
        }
        current["languages"] = json!(languages);
        Ok(())
    })?;
    let stale: Vec<String> = removed_ids
        .into_iter()
        .filter(|id| !clip_ids.contains(id))
        .collect();
    project::remove_clip_media(storage, pid, &stale);
    emit(
        "done",
        1.0,
        &format!("{} highlights ready", final_clips.len()),
    );
    Ok(result)
}

/// Padanan `fill_subtitles`.
pub fn fill_subtitles(
    storage: &Storage,
    pid: &str,
    cid: &str,
    lang: &str,
    settings: &Settings,
    emit: Emit,
    cancel: Option<&AtomicBool>,
) -> Result<Value> {
    let data = project::load(storage, pid)?;
    if Some(lang) != data.get("language").and_then(Value::as_str) {
        return Err(Error::value("Only the source language can be filled."));
    }
    let clip = clip_of(&data, cid)?.clone();
    let transcript = transcribe::load_transcript(&transcript_path(storage, &data, "")?)?;
    let video = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let model_dir = whisper_dir(storage, settings);
    let progress = |fraction: f64, message: &str| {
        emit("transcribe", fraction * 0.95, message);
    };
    let opts = transcribe::TranscribeOptions {
        model_source: &settings.whisper_model,
        model_dir: &model_dir,
        language: None,
        progress: Some(&progress),
        cancel,
    };
    let found =
        transcribe::transcribe_range(&video, num(clip.get("start")), num(clip.get("end")), &opts)?;
    check_cancel(cancel)?;
    let mut added = 0i64;
    let lang_owned = lang.to_string();
    project::update(storage, pid, |current| {
        check_cancel(cancel)?;
        let live_index = current
            .get("clips")
            .and_then(Value::as_array)
            .and_then(|clips| {
                clips
                    .iter()
                    .position(|c| c.get("id").and_then(Value::as_str) == Some(cid))
            })
            .ok_or_else(|| Error::value(format!("unknown clip: {cid}")))?;
        let live = current["clips"][live_index].clone();
        let (start, end) = (num(live.get("start")), num(live.get("end")));
        let original = captions::flatten_words(&transcript);
        let manual = live.get("words").and_then(|w| w.get(&lang_owned)).cloned();
        let covered = live
            .get("words_covered")
            .and_then(|w| w.get(&lang_owned))
            .cloned()
            .unwrap_or_else(|| json!([start, end]));
        let deleted = live
            .get("words_deleted")
            .and_then(|w| w.get(&lang_owned))
            .cloned();
        let effective =
            captions::effective_words(&original, manual.as_ref(), Some(&covered), deleted.as_ref());
        let manual_list: Vec<Value> = manual
            .as_ref()
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut baseline: Vec<Value> = effective
            .into_iter()
            .filter(|w| {
                (num(w.get("e")) > start && num(w.get("s")) < end)
                    || (manual.is_some() && manual_list.contains(w))
            })
            .collect();
        let mut next_id: i64 = 999_999;
        for word in original.iter().chain(baseline.iter()) {
            if let Some(i) = word.get("i").and_then(Value::as_i64) {
                next_id = next_id.max(i);
            }
        }
        for style in [current.get("style"), live.get("style")] {
            if let Some(words_map) = style
                .and_then(|s| s.get("words"))
                .and_then(Value::as_object)
            {
                for key in words_map.keys() {
                    if let Ok(i) = key.parse::<i64>() {
                        next_id = next_id.max(i);
                    }
                }
            }
        }
        next_id += 1;
        let deleted_spans: Vec<(f64, f64)> = deleted
            .as_ref()
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|pair| {
                        let pair = pair.as_array()?;
                        Some((pair.first()?.as_f64()?, pair.get(1)?.as_f64()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for mut word in captions::flatten_words(&found) {
            let (s, e) = (num(word.get("s")), num(word.get("e")));
            if e <= start || s >= end {
                continue;
            }
            let mut intervals = deleted_spans.clone();
            intervals.extend(baseline.iter().map(|w| (num(w.get("s")), num(w.get("e")))));
            if e <= s || intervals.iter().any(|(a, b)| s < b + 0.08 && e > a - 0.08) {
                continue;
            }
            if baseline.len() >= 5000 {
                return Err(Error::value("Clip has reached the 5000-word limit."));
            }
            word["i"] = json!(next_id);
            next_id += 1;
            baseline.push(word);
            added += 1;
        }
        baseline.sort_by(|a, b| {
            num(a.get("s"))
                .partial_cmp(&num(b.get("s")))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    a.get("i")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        .cmp(&b.get("i").and_then(Value::as_i64).unwrap_or(0))
                })
        });
        let covered_start = covered
            .as_array()
            .and_then(|pair| pair.first())
            .and_then(Value::as_f64)
            .unwrap_or(start)
            .min(start);
        let covered_end = covered
            .as_array()
            .and_then(|pair| pair.get(1))
            .and_then(Value::as_f64)
            .unwrap_or(end)
            .max(end);
        let live_mut = &mut current["clips"][live_index];
        if live_mut.get("words").is_none_or(|w| !w.is_object()) {
            live_mut["words"] = json!({});
        }
        live_mut["words"][&lang_owned] = Value::Array(baseline);
        if live_mut.get("words_covered").is_none_or(|w| !w.is_object()) {
            live_mut["words_covered"] = json!({});
        }
        live_mut["words_covered"][&lang_owned] = json!([covered_start, covered_end]);
        Ok(())
    })?;
    let message = if added > 0 {
        format!("Added {added} words.")
    } else {
        "No missing subtitles found.".to_string()
    };
    emit("done", 1.0, &message);
    Ok(json!({"added": added}))
}

/// Padanan `track`.
pub fn track(
    storage: &Storage,
    pid: &str,
    clip_id: &str,
    emit: Emit,
    cancel: Option<&AtomicBool>,
) -> Result<Value> {
    check_cancel(cancel)?;
    let data = project::load(storage, pid)?;
    let clip = clip_of(&data, clip_id)?.clone();
    let video = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    emit("track", 0.01, "tracking faces");
    let info = media::probe(&video)?;
    let prefs = background::load_prefs(storage.config_dir());
    let model_path = background::resolve_face(&prefs, &storage.models_dir())?;
    let keyframes = face::track(
        &video,
        &info,
        num(clip.get("start")),
        num(clip.get("end")) - num(clip.get("start")),
        &model_path,
        cancel,
    )?;
    face::release_detector();
    check_cancel(cancel)?;
    let keyframes_value = json!(keyframes);
    project::update(storage, pid, |current| {
        if let Some(live) = current
            .get_mut("clips")
            .and_then(Value::as_array_mut)
            .and_then(|clips| {
                clips
                    .iter_mut()
                    .find(|c| c.get("id").and_then(Value::as_str) == Some(clip_id))
            })
        {
            if live.get("crop") == clip.get("crop")
                && num(live.get("start")) == num(clip.get("start"))
                && num(live.get("end")) == num(clip.get("end"))
            {
                let mut crop = live
                    .get("crop")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                crop.insert("mode".to_string(), json!("manual"));
                crop.insert("keyframes".to_string(), keyframes_value.clone());
                live["crop"] = Value::Object(crop);
            }
        }
        Ok(())
    })?;
    emit("done", 1.0, "face tracking complete");
    Ok(keyframes_value)
}

/// Padanan `translate`.
pub fn translate(
    storage: &Storage,
    pid: &str,
    lang: &str,
    settings: &Settings,
    emit: Emit,
    cancel: Option<&AtomicBool>,
) -> Result<Value> {
    language(lang)?;
    check_cancel(cancel)?;
    let data = project::load(storage, pid)?;
    let mut transcript = transcribe::load_transcript(&transcript_path(storage, &data, "")?)?;
    if Some(lang) != data.get("language").and_then(Value::as_str) {
        emit("translate", 0.0, &format!("translating to {lang}"));
        let progress = |fraction: f64, message: &str| {
            emit("translate", fraction * 0.99, message);
        };
        transcript = llm::translate_transcript(
            storage.config_dir(),
            &transcript,
            lang,
            settings,
            cancel,
            Some(&progress),
        )?;
        check_cancel(cancel)?;
        let target = transcript_path(storage, &data, lang)?;
        config::write_text_atomic(&target, &transcribe::transcript_json_text(&transcript))?;
        let lang_owned = lang.to_string();
        project::update(storage, pid, move |current| {
            let mut languages: Vec<String> = current
                .get("languages")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if !languages.contains(&lang_owned) {
                languages.push(lang_owned.clone());
            }
            current["languages"] = json!(languages);
            Ok(())
        })?;
    }
    emit("done", 1.0, &format!("{lang} transcript ready"));
    Ok(transcript)
}

pub struct RenderArgs<'a> {
    pub clip_ids: &'a [String],
    pub formats: &'a [String],
    pub lang: &'a str,
    pub output_dir: Option<&'a str>,
    pub container: Option<&'a str>,
    pub export: Option<&'a Value>,
    pub plain: bool,
}

/// Padanan `render`.
pub fn render(
    storage: &Storage,
    pid: &str,
    args: &RenderArgs,
    settings: &Settings,
    emit: Emit,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Value>> {
    let data = project::load(storage, pid)?;
    let export_value = match args.export {
        Some(value) => export_settings::settings(Some(value))?,
        None => match data.get("export") {
            Some(value) if !value.is_null() => export_settings::settings(Some(value))?,
            _ => export_settings::settings(Some(&export_settings::legacy(
                args.container
                    .or_else(|| data.get("container").and_then(Value::as_str))
                    .unwrap_or("mp4"),
            )))?,
        },
    };
    let container = export_value
        .get("container")
        .and_then(Value::as_str)
        .unwrap_or("mp4")
        .to_string();
    let mut formats: Vec<String> = Vec::new();
    if args.plain {
        formats.push("source".to_string());
    } else {
        for format in args.formats {
            if !formats.contains(format) {
                formats.push(format.clone());
            }
        }
    }
    if formats.is_empty()
        || (!args.plain && formats.iter().any(|f| reframe::format_size(f).is_none()))
    {
        return Err(Error::value("choose supported render formats"));
    }
    let mut clip_ids: Vec<String> = Vec::new();
    for cid in args.clip_ids {
        if !clip_ids.contains(cid) {
            clip_ids.push(cid.clone());
        }
    }
    let clips: Vec<Value> = clip_ids
        .iter()
        .map(|cid| clip_of(&data, cid).cloned())
        .collect::<Result<Vec<_>>>()?;
    if clips.is_empty() {
        return Err(Error::value("select at least one clip"));
    }
    let project_language = data
        .get("language")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .unwrap_or("und");
    let lang = language(if args.lang.is_empty() {
        project_language
    } else {
        args.lang
    })?
    .to_string();
    let words = captions::flatten_words(&transcribe::load_transcript(&transcript_path(
        storage, &data, &lang,
    )?)?);
    let video = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let directory = project::project_dir(storage, pid)?;
    let output = directory.join("renders");
    std::fs::create_dir_all(&output).map_err(|e| Error::io(&output, &e))?;
    let export_dest = export_value
        .get("dest")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let export_dir = if !export_dest.is_empty() {
        export_dest
    } else if let Some(dir) = args.output_dir {
        dir.to_string()
    } else {
        settings.output_dir.clone()
    };
    if !export_dir.is_empty()
        && (!Path::new(&export_dir).is_absolute() || !Path::new(&export_dir).is_dir())
    {
        return Err(Error::value(
            "output directory must be an absolute existing directory",
        ));
    }
    let branding = if args.plain {
        json!({})
    } else {
        config::effective_branding(storage.config_dir(), data.get("branding"))
    };
    let variant = if args.plain { "plain" } else { "" };
    let mut probe_cache = reframe::ProbeCache::new();
    status(storage, pid, "rendering", "")?;
    let outcome = render_inner(
        storage,
        pid,
        &data,
        &clips,
        &formats,
        &lang,
        &words,
        &video,
        &directory,
        &output,
        &export_dir,
        &export_value,
        &container,
        &branding,
        variant,
        args.plain,
        &mut probe_cache,
        emit,
        cancel,
    );
    face::release_detector();
    background::release_session();
    match outcome {
        Ok(results) => {
            status(storage, pid, "ready", "")?;
            emit(
                "done",
                1.0,
                &format!("{} renders ready", clips.len() * formats.len()),
            );
            Ok(results)
        }
        Err(error) => {
            let _ = status(storage, pid, "error", &error.to_string());
            Err(error)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inner(
    storage: &Storage,
    pid: &str,
    data: &Value,
    clips: &[Value],
    formats: &[String],
    lang: &str,
    words: &[Value],
    video: &Path,
    directory: &Path,
    output: &Path,
    export_dir: &str,
    export_value: &Value,
    container: &str,
    branding: &Value,
    variant: &str,
    plain: bool,
    probe_cache: &mut reframe::ProbeCache,
    emit: Emit,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Value>> {
    check_cancel(cancel)?;
    let info = media::probe(video)?;
    let total = clips.len() * formats.len();
    let prefs = background::load_prefs(storage.config_dir());
    let face_model = background::resolve_face(&prefs, &storage.models_dir()).ok();
    let outro_cache = storage.outro_cache_dir();
    let mut results: Vec<Value> = Vec::new();
    for clip in clips {
        for format_name in formats {
            check_cancel(cancel)?;
            let index = results.len();
            let title = clip.get("title").and_then(Value::as_str).unwrap_or("");
            let message = format!("clip {}/{total}: {title} ({format_name})", index + 1);
            let progress = |fraction: f64| {
                emit(
                    "render",
                    (index as f64 + fraction.clamp(0.0, 1.0)) / total as f64,
                    &message,
                );
            };
            progress(0.0);
            let export_name_value = export_value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let name = if !export_name_value.is_empty() {
                export_name_value.to_string()
            } else {
                let slug = slugify(title, 40);
                if slug.is_empty() {
                    "clip".to_string()
                } else {
                    slug
                }
            };
            let clip_id = clip.get("id").and_then(Value::as_str).unwrap_or("");
            let filename = format!(
                "{clip_id}-{name}-{}-{lang}{}-{}.{container}",
                format_name.replace(':', "x"),
                if plain { "-plain" } else { "" },
                random_hex(4)
            );
            let target = output.join(&filename);
            let stem = target
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let temporary = output.join(format!("{stem}.partial.{container}"));
            let crop = clip
                .get("crop")
                .cloned()
                .unwrap_or_else(|| json!({"mode": "blur", "keyframes": []}));
            let mut style = data.get("style").cloned().unwrap_or_else(|| json!({}));
            if let (Some(style_map), Some(clip_style)) = (
                style.as_object_mut(),
                clip.get("style").and_then(Value::as_object),
            ) {
                for (key, value) in clip_style {
                    style_map.insert(key.clone(), value.clone());
                }
            }
            let manual = clip.get("words").and_then(|w| w.get(lang));
            let covered = clip
                .get("words_covered")
                .and_then(|w| w.get(lang))
                .cloned()
                .unwrap_or_else(|| json!([num(clip.get("start")), num(clip.get("end"))]));
            let deleted = clip.get("words_deleted").and_then(|w| w.get(lang));
            let merged = captions::effective_words(words, manual, Some(&covered), deleted);
            let mode = if plain {
                "source".to_string()
            } else {
                crop.get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("blur")
                    .to_string()
            };
            let render_result = (|| -> Result<()> {
                let mut options = reframe::RenderOptions {
                    captions: true,
                    size: reframe::format_size(format_name).unwrap_or((1080, 1920)),
                    style: Some(&style),
                    keyframes: crop.get("keyframes"),
                    cancel,
                    zoom: crop.get("zoom").and_then(Value::as_f64).unwrap_or(1.0),
                    y: crop.get("y").and_then(Value::as_f64).unwrap_or(0.5),
                    branding: Some(branding),
                    probe_cache: Some(probe_cache),
                    split: crop.get("split"),
                    rect: crop.get("rect"),
                    layout: crop.get("layout"),
                    container,
                    export: Some(export_value),
                    transform: crop.get("transform"),
                    // Wave 9: cuts terapan (termasuk hasil apply
                    // cut-ranges draft) diteruskan eksplisit; draft
                    // yang belum diterapkan tidak ikut render.
                    cuts: clip.get("cuts"),
                    overlays: clip.get("overlays"),
                    on_progress: Some(&progress),
                    face_model: face_model.as_deref(),
                    outro_cache_dir: Some(&outro_cache),
                };
                reframe::render_clip(video, &info, clip, &merged, &temporary, &mode, &mut options)?;
                check_cancel(cancel)?;
                std::fs::rename(&temporary, &target).map_err(|e| Error::io(&target, &e))?;
                Ok(())
            })();
            let _ = std::fs::remove_file(&temporary);
            render_result?;
            let duration = (media::probe(&target)?.duration * 1000.0).round() / 1000.0;
            let mut entry = json!({
                "id": random_hex(6),
                "clip_id": clip_id,
                "format": format_name,
                "lang": lang,
                "variant": variant,
                "file": format!("renders/{filename}"),
                "created": config::now_iso(),
                "duration": duration,
                "container": container,
                "export": export_value,
                "cuts": clip.get("cuts").cloned().unwrap_or_else(|| json!([])),
            });
            let mut previous_export = String::new();
            {
                let entry_clone = entry.clone();
                let directory_owned = directory.to_path_buf();
                project::update(storage, pid, |current| {
                    let key = |item: &Value| {
                        (
                            item.get("clip_id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            item.get("format")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            item.get("lang")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            item.get("variant")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        )
                    };
                    if let Some(renders) = current.get("renders").and_then(Value::as_array) {
                        for item in renders {
                            if key(item) == key(&entry_clone)
                                && item.get("file") != entry_clone.get("file")
                            {
                                previous_export = item
                                    .get("exported")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                if let Some(file) = item.get("file").and_then(Value::as_str) {
                                    project::unlink(&directory_owned.join(file));
                                }
                            }
                        }
                    }
                    let mut renders: Vec<Value> = current
                        .get("renders")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter(|item| key(item) != key(&entry_clone))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    renders.push(entry_clone.clone());
                    current["renders"] = Value::Array(renders);
                    Ok(())
                })?;
            }
            if !export_dir.is_empty() {
                match export_copy(
                    &target,
                    export_dir,
                    export_value,
                    data,
                    pid,
                    clip,
                    format_name,
                    lang,
                    plain,
                    &name,
                    container,
                    &previous_export,
                ) {
                    Ok(exported) => {
                        entry["exported"] =
                            json!(config::path_str(&config::resolve_path(&exported)));
                        entry["exported_name"] = json!(exported
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default());
                    }
                    Err(error) => {
                        entry["export_error"] = json!(error.to_string());
                        emit(
                            "warning",
                            (index + 1) as f64 / total as f64,
                            &format!("Export failed: {error}"),
                        );
                    }
                }
                let entry_clone = entry.clone();
                project::update(storage, pid, move |current| {
                    if let Some(renders) = current.get_mut("renders").and_then(Value::as_array_mut)
                    {
                        for item in renders.iter_mut() {
                            if item.get("id") == entry_clone.get("id") {
                                *item = entry_clone.clone();
                            }
                        }
                    }
                    Ok(())
                })?;
            }
            results.push(entry);
            progress(1.0);
        }
    }
    Ok(results)
}

#[allow(clippy::too_many_arguments)]
fn export_copy(
    target: &Path,
    export_dir: &str,
    export_value: &Value,
    data: &Value,
    pid: &str,
    clip: &Value,
    format_name: &str,
    lang: &str,
    plain: bool,
    name: &str,
    container: &str,
    previous_export: &str,
) -> Result<PathBuf> {
    if !Path::new(export_dir).is_dir() {
        return Err(Error::Runtime(format!(
            "output directory unavailable: {export_dir}"
        )));
    }
    let dest = export_value
        .get("dest")
        .and_then(Value::as_str)
        .unwrap_or("");
    let destination = if !dest.is_empty() {
        PathBuf::from(export_dir)
    } else {
        let slug = slugify(data.get("name").and_then(Value::as_str).unwrap_or(""), 40);
        Path::new(export_dir).join(if slug.is_empty() { pid } else { &slug })
    };
    std::fs::create_dir_all(&destination).map_err(|e| Error::io(&destination, &e))?;
    let title = if export_value
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|n| !n.is_empty())
    {
        export_value["name"].as_str().unwrap_or("")
    } else {
        clip.get("title").and_then(Value::as_str).unwrap_or("")
    };
    let mut exported = export_path(
        &destination,
        &export_name(
            title,
            format_name,
            lang,
            data.get("language").and_then(Value::as_str).unwrap_or(""),
            plain,
            name,
        ),
        container,
        previous_export,
    );
    if config::resolve_path(&exported) == config::resolve_path(target) {
        return Ok(exported);
    }
    loop {
        let own = !previous_export.is_empty()
            && config::resolve_path(&exported) == config::resolve_path(Path::new(previous_export));
        let temporary_export = if own {
            let file_name = exported
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            exported.with_file_name(format!("{file_name}.{}.partial", random_hex(16)))
        } else {
            exported.clone()
        };
        let copy_result = (|| -> std::io::Result<()> {
            let mut dest_file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary_export)?;
            let mut source = std::fs::File::open(target)?;
            let mut buffer = vec![0u8; 1 << 20];
            loop {
                let read = source.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                dest_file.write_all(&buffer[..read])?;
            }
            dest_file.sync_all()?;
            Ok(())
        })();
        match copy_result {
            Ok(()) => {
                if own {
                    std::fs::rename(&temporary_export, &exported)
                        .map_err(|e| Error::io(&exported, &e))?;
                    let _ = std::fs::remove_file(&temporary_export);
                }
                return Ok(exported);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && !own => {
                let stem = exported
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                exported = export_path(&destination, &stem, container, "");
            }
            Err(error) => {
                let _ = std::fs::remove_file(&temporary_export);
                return Err(Error::io(&exported, &error));
            }
        }
    }
}

/// Padanan `run` CLI (dipakai wave 8; tetap diport wave 7 pipeline).
#[allow(dead_code)] // CLI penuh wave 8
#[allow(clippy::too_many_arguments)]
pub fn run(
    storage: &Storage,
    video: &Path,
    out_dir: &Path,
    settings: &Settings,
    direction: &str,
    count: Option<i64>,
    segments: &[(f64, f64)],
    reframe_mode: Option<&str>,
    captions_on: bool,
    transcript_path: Option<&Path>,
    retranscribe: bool,
    emit: Emit,
) -> Result<Vec<Value>> {
    std::fs::create_dir_all(out_dir).map_err(|e| Error::io(out_dir, &e))?;
    emit(
        "probe",
        0.01,
        &format!(
            "reading {}",
            video
                .file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        ),
    );
    let info = media::probe(video)?;
    emit(
        "probe",
        0.03,
        &format!("{}x{}, {:.1}s", info.width, info.height, info.duration),
    );
    let cache = transcript_path.map(Path::to_path_buf).unwrap_or_else(|| {
        out_dir.join(format!(
            "{}.transcript.json",
            video
                .file_stem()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default()
        ))
    });
    let mut transcript: Option<Value> = if cache.exists() && !retranscribe {
        transcribe::load_transcript(&cache).ok()
    } else {
        None
    };
    if transcript_path.is_none() {
        if let Some(existing) = &transcript {
            let wanted = transcribe::parse_source(&settings.whisper_model)
                .map(|s| s.model_arg())
                .unwrap_or_default();
            let model = existing.get("model").and_then(Value::as_str).unwrap_or("");
            if model != wanted && model != settings.whisper_model {
                transcript = None;
            }
        }
    }
    let transcript = match transcript {
        Some(t) => {
            emit(
                "transcribe",
                0.4,
                &format!(
                    "reusing {}",
                    cache
                        .file_name()
                        .map(|n| n.to_string_lossy())
                        .unwrap_or_default()
                ),
            );
            t
        }
        None => {
            emit(
                "transcribe",
                0.05,
                &format!("whisper '{}'", settings.whisper_model),
            );
            let model_dir = whisper_dir(storage, settings);
            let progress = |fraction: f64, message: &str| {
                emit("transcribe", 0.05 + 0.35 * fraction, message);
            };
            let opts = transcribe::TranscribeOptions {
                model_source: &settings.whisper_model,
                model_dir: &model_dir,
                language: None,
                progress: Some(&progress),
                cancel: None,
            };
            transcribe::transcribe(video, Some(&cache), &opts, 0.0, None)?
        }
    };
    let words = captions::flatten_words(&transcript);
    let clips: Vec<Value> = if !segments.is_empty() {
        let clips: Vec<Value> = segments
            .iter()
            .enumerate()
            .map(|(index, (start, end))| {
                json!({
                    "start": start.clamp(0.0, info.duration),
                    "end": end.clamp(0.0, info.duration),
                    "title": format!("Clip {}", index + 1),
                    "reason": "",
                })
            })
            .filter(|c| num(c.get("end")) - num(c.get("start")) >= 1.0)
            .collect();
        if clips.is_empty() {
            return Err(Error::Runtime("no valid --segment ranges".to_string()));
        }
        emit("plan", 0.42, &format!("{} manual segment(s)", clips.len()));
        clips
    } else {
        emit("plan", 0.42, &format!("asking {}", settings.model));
        let clips = llm::suggest_clips(
            storage.config_dir(),
            &transcript,
            info.duration,
            settings,
            direction,
            count.unwrap_or(settings.clip_count),
            None,
            false,
        )?;
        emit("plan", 0.5, &format!("{} highlight(s)", clips.len()));
        clips
    };
    let mode = reframe_mode.unwrap_or(&settings.reframe).to_string();
    let total = clips.len();
    let mut results: Vec<Value> = Vec::new();
    for (index, clip) in clips.iter().enumerate() {
        let slug = slugify(clip.get("title").and_then(Value::as_str).unwrap_or(""), 40);
        let fallback = if slug.is_empty() { "clip" } else { &slug };
        let filename = export_path(
            out_dir,
            &export_name(
                clip.get("title").and_then(Value::as_str).unwrap_or(""),
                "9:16",
                "",
                "",
                false,
                fallback,
            ),
            "mp4",
            "",
        )
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
        emit(
            "render",
            0.5 + 0.5 * index as f64 / total as f64,
            &format!(
                "clip {}/{total}: {}",
                index + 1,
                clip.get("title").and_then(Value::as_str).unwrap_or("")
            ),
        );
        let progress = |fraction: f64| {
            emit(
                "render",
                0.5 + 0.5 * (index as f64 + fraction) / total as f64,
                &format!("clip {}/{total}", index + 1),
            );
        };
        let mut options = reframe::RenderOptions {
            captions: captions_on,
            on_progress: Some(&progress),
            ..Default::default()
        };
        reframe::render_clip(
            video,
            &info,
            clip,
            &words,
            &out_dir.join(&filename),
            &mode,
            &mut options,
        )?;
        results.push(json!({
            "index": index,
            "title": clip.get("title").cloned().unwrap_or_else(|| json!("")),
            "reason": clip.get("reason").cloned().unwrap_or_else(|| json!("")),
            "start": clip.get("start").cloned().unwrap_or(Value::Null),
            "end": clip.get("end").cloned().unwrap_or(Value::Null),
            "duration": (timeline::length(clip, 30.0)
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                * 100.0)
                .round()
                / 100.0,
            "file": filename,
        }));
    }
    let manifest = json!({
        "video": config::path_str(&config::resolve_path(video)),
        "duration": (info.duration * 100.0).round() / 100.0,
        "language": transcript.get("language").cloned().unwrap_or_else(|| json!("")),
        "reframe": mode,
        "clips": results,
    });
    let manifest_path = out_dir.join("clips.json");
    config::write_text_atomic(
        &manifest_path,
        &serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    )?;
    emit(
        "done",
        1.0,
        &format!("{total} clip(s) in {}", config::path_str(out_dir)),
    );
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_export_snap_check_py() {
        assert_eq!(slugify("Harga Naik! (2026)", 40), "harga-naik-2026");
        assert_eq!(slugify("\u{410}\u{411}\u{412}", 40), "");
        assert_eq!(slugify("Café Euforia", 40), "cafe-euforia");
        assert_eq!(
            export_name(
                "Euforia <>:\"/\\|?*GTA 6\u{1}. ",
                "9:16",
                "",
                "",
                false,
                "clip"
            ),
            "Euforia GTA 6"
        );
        for name in ["CON", "nul", "LPT1", "COM9.txt", "AUX"] {
            assert!(export_name(name, "9:16", "", "", false, "clip").starts_with('_'));
        }
        assert_eq!(
            export_name("Café Euforia", "9:16", "", "", false, "clip"),
            "Café Euforia"
        );
        assert_eq!(
            export_name(&"x".repeat(200), "16:9", "en", "id", true, "clip")
                .chars()
                .count(),
            120
        );
        assert_eq!(
            export_name("Title", "9:16", "id", "id", false, "clip"),
            "Title"
        );
        assert_eq!(
            export_name("Title", "1:1", "en", "id", false, "clip"),
            "Title 1x1 (en)"
        );
        // snap_edges: kalimat + jeda
        let words = vec![
            json!({"w": "halo.", "s": 0.0, "e": 1.0}),
            json!({"w": "dunia", "s": 2.0, "e": 3.0}),
            json!({"w": "lagi.", "s": 3.1, "e": 4.0}),
            json!({"w": "baru", "s": 6.0, "e": 7.0}),
        ];
        let mut clips = vec![json!({"start": 1.8, "end": 4.2})];
        snap_edges(&mut clips, &words, 10.0, 1.0, 90.0, &[]);
        assert_eq!(clips[0]["start"], json!(1.85));
        assert_eq!(clips[0]["end"], json!(4.15));
        // range eksplisit bypass snap
        let mut clips = vec![json!({"start": 1.8, "end": 4.2})];
        snap_edges(&mut clips, &words, 10.0, 1.0, 90.0, &[(1.8, 4.2)]);
        assert_eq!(clips[0]["start"], json!(1.8));
    }

    #[test]
    fn differential_pipeline_python() {
        let raw = include_str!("../../app-cases/pipeline-differential.json");
        let cases: Vec<Value> = serde_json::from_str(raw).unwrap();
        let mut checked = 0;
        for case in &cases {
            match case["kind"].as_str().unwrap() {
                "slugify" => assert_eq!(
                    slugify(
                        case["title"].as_str().unwrap(),
                        case["limit"].as_u64().unwrap() as usize
                    ),
                    case["expected"].as_str().unwrap(),
                    "{case}"
                ),
                "export_name" => assert_eq!(
                    export_name(
                        case["title"].as_str().unwrap(),
                        case["format"].as_str().unwrap(),
                        case["lang"].as_str().unwrap(),
                        case["source_lang"].as_str().unwrap(),
                        case["plain"].as_bool().unwrap(),
                        "clip"
                    ),
                    case["expected"].as_str().unwrap(),
                    "{case}"
                ),
                "snap" => {
                    let mut clips = vec![json!({"start": case["start"], "end": case["end"]})];
                    snap_edges(
                        &mut clips,
                        case["words"].as_array().unwrap(),
                        10.0,
                        case["min"].as_f64().unwrap(),
                        case["max"].as_f64().unwrap(),
                        &[],
                    );
                    assert_eq!(clips[0]["start"], case["expected"][0], "{case}");
                    assert_eq!(clips[0]["end"], case["expected"][1], "{case}");
                }
                other => panic!("kind {other}"),
            }
            checked += 1;
        }
        assert_eq!(checked, 21);
    }
}
