//! Padanan `clipx/captions.py`: caption kata-per-kata, render ASS/SRT,
//! gaya/preset kata, hook layout, potongan (cuts), kata efektif.
//!
//! Bentuk data sama seperti asli: kata/style/track/occurrence adalah
//! objek JSON (`serde_json::Value` dengan key `w/s/e/i/sp/br/run/occ`
//! dsb.), supaya route words/subtitles/hook bisa wire tanpa konversi.
//! Output ASS/SRT byte-sama dengan Python untuk kasus tanpa font;
//! hook memakai pengukuran font std-only (parse SFNT sendiri, lihat
//! bagian font di bawah) pengganti PIL `ImageFont`.
//!
//! Sirkular captions<->vfx: satu-satunya kebutuhan captions dari vfx
//! adalah `hook_slam_tags` (fungsi murni). Ia dipindah ke sini
//! (`captions::hook_slam_tags`); vfx nanti tinggal re-export, jadi
//! tidak ada sisa yang belum diporting karena sirkular. Sebaliknya
//! vfx butuh `ASS_HEADER`, `ass_time`, `escape_text`,
//! `hook_rectangle` dari sini — semuanya pub.
//! `caption_anchor`/`validate_branding`/default branding sudah ada di
//! `config.rs` (wave 1) dan dipakai ulang, tidak diduplikat.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use crate::config::{self, Error, Result};

// ------------------------------------------------------------ helper Python

fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key)
}

/// Kebenaran Python: None/False/0/""/[]/{} salah, sisanya benar.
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

/// `float(value)` Python: bool/angka/string angka diterima.
fn py_float(value: &Value) -> Result<f64> {
    match value {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Error::Runtime("float() arg too large".into())),
        Value::String(s) => parse_py_float(s)
            .ok_or_else(|| Error::value(format!("could not convert string to float: '{s}'"))),
        _ => Err(Error::Runtime(
            "float() argument must be a string or a real number".into(),
        )),
    }
}

fn parse_py_float(text: &str) -> Option<f64> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let cleaned: String = lower.chars().filter(|c| *c != '_').collect();
    match cleaned.as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => Some(f64::NAN),
        _ => cleaned.parse::<f64>().ok(),
    }
}

/// `int(value)` Python untuk nilai JSON: float dipotong ke nol.
fn py_int(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|v| v as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Angka kata (`word["s"]` dsb.); data dari route selalu angka.
fn num(value: Option<&Value>) -> f64 {
    value.and_then(|v| py_float(v).ok()).unwrap_or(0.0)
}

fn num_or(value: &Value, key: &str, default: f64) -> f64 {
    get(value, key)
        .and_then(|v| py_float(v).ok())
        .unwrap_or(default)
}

/// `str(value)` untuk skalar JSON (key override kata, teks kata).
fn py_str(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".into(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                py_float_str(n.as_f64().unwrap_or(0.0))
            }
        }
        Some(other) => other.to_string(),
    }
}

/// Kesetaraan Python untuk skalar: 1 == 1.0 == True.
fn py_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    let scalar = |v: Option<&Value>| -> Option<f64> {
        match v {
            Some(Value::Bool(x)) => Some(if *x { 1.0 } else { 0.0 }),
            Some(Value::Number(n)) => n.as_f64(),
            _ => None,
        }
    };
    if let (Some(x), Some(y)) = (scalar(a), scalar(b)) {
        return x == y;
    }
    match (a, b) {
        (None, None) | (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::String(x)), Some(Value::String(y))) => x == y,
        _ => false,
    }
}

/// Kunci dict Python yang membedakan 1, "1", True.
fn canonical_key(value: Option<&Value>) -> String {
    match value {
        None => "missing".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => format!("bool:{b}"),
        Some(Value::Number(n)) => format!("num:{}", py_str(Some(&Value::Number(n.clone())))),
        Some(Value::String(s)) => format!("str:{s}"),
        Some(other) => format!("json:{other}"),
    }
}

fn is_py_ws(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn py_strip(text: &str) -> &str {
    text.trim_matches(is_py_ws)
}

/// `str.casefold` secukupnya untuk nama font (ß/ligatur/sigma akhir).
fn casefold(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            'ς' => out.push('σ'),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Format `f"{value:g}"` Python: 6 digit signifikan, nol ekor dibuang.
pub fn py_g(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.into();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{value:.5e}"); // d.ddddde<exp>
    let (mantissa, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap_or(0);
    let sign = if mantissa.starts_with('-') { "-" } else { "" };
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    if (-4..6).contains(&exp) {
        let mut out = String::from(sign);
        if exp >= 0 {
            let int_len = (exp + 1) as usize;
            if digits.len() <= int_len {
                out.push_str(digits);
                out.push_str(&"0".repeat(int_len - digits.len()));
            } else {
                out.push_str(&digits[..int_len]);
                out.push('.');
                out.push_str(&digits[int_len..]);
            }
        } else {
            out.push_str("0.");
            out.push_str(&"0".repeat((-exp - 1) as usize));
            out.push_str(digits);
        }
        out
    } else {
        let mut out = format!("{sign}{}", &digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push_str(&format!("e{exp:+03}"));
        out
    }
}

/// `str(float)`/`repr(float)` Python untuk nilai header ASS.
pub(crate) fn py_float_str(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.into();
    }
    let abs = value.abs();
    if abs != 0.0 && !(1e-4..1e16).contains(&abs) {
        let sci = format!("{value:e}");
        let (mantissa, exp) = sci.split_once('e').unwrap();
        let exp: i32 = exp.parse().unwrap_or(0);
        return format!("{mantissa}e{exp:+03}");
    }
    let text = format!("{value}");
    if text.contains('.') || text.contains('e') {
        text
    } else {
        format!("{text}.0")
    }
}

/// `round(value)` Python: bankers rounding.
pub(crate) fn py_round(value: f64) -> i64 {
    value.round_ties_even() as i64
}

// ------------------------------------------------------------------- style

pub fn default_style() -> Value {
    json!({
        "font": "Arial Black", "size": 88, "color": "#FFFFFF", "active_color": "#FFD700",
        "outline_color": "#101418", "outline": 7, "shadow": 2, "bold": true,
        "case": "as", "x": 0.5, "position": 0.78, "max_words": 1, "animation": "pop", "words": {},
        "active_mode": "color", "fill": true, "shadow_blur": 0, "font_fallbacks": [], "phrase_gap": 0.7
    })
}

pub const FONTS: &[(&str, &str)] = &[
    ("Arial Black", "ariblk.ttf"),
    ("Impact", "impact.ttf"),
    ("Segoe UI Black", "seguibl.ttf"),
    ("Bahnschrift", "bahnschrift.ttf"),
    ("Verdana", "verdana.ttf"),
    ("Trebuchet MS", "trebuc.ttf"),
    ("Georgia", "georgia.ttf"),
    ("Comic Sans MS", "comic.ttf"),
];

fn colour(value: &Value) -> Result<String> {
    let Some(text) = value.as_str() else {
        return Err(Error::value("caption colours need #RRGGBB"));
    };
    let bytes = text.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::value("caption colours need #RRGGBB"));
    }
    Ok(format!("&H{}{}{}&", &text[5..7], &text[3..5], &text[1..3]).to_uppercase())
}

fn number(value: &Value, low: f64, high: f64, low_text: &str, high_text: &str) -> Result<f64> {
    let value = py_float(value)?;
    if !value.is_finite() || !(low..=high).contains(&value) {
        return Err(Error::value(format!(
            "caption value needs {low_text}..{high_text}"
        )));
    }
    Ok(value)
}

fn merge_into(base: &mut Value, patch: &Value) {
    if let (Some(base_map), Some(patch_map)) = (base.as_object_mut(), patch.as_object()) {
        for (key, value) in patch_map {
            base_map.insert(key.clone(), value.clone());
        }
    }
}

/// Padanan `_style` captions.py: merge default + validasi penuh.
/// Field hilang = project lama (`max_words` 3, `case` dari `uppercase`).
pub fn normalize_style(style: Option<&Value>) -> Result<Value> {
    let empty = json!({});
    let style = match style {
        None | Some(Value::Null) => &empty,
        Some(value @ Value::Object(_)) => value,
        Some(_) => return Err(Error::Runtime("caption style needs a dict".into())),
    };
    let mut result = default_style();
    merge_into(&mut result, style);
    result["max_words"] = style.get("max_words").cloned().unwrap_or_else(|| json!(3));
    result["case"] = match style.get("case") {
        Some(case) => case.clone(),
        None => json!(if truthy(style.get("uppercase")) {
            "upper"
        } else {
            "as"
        }),
    };
    if !matches!(
        result["case"].as_str(),
        Some("as" | "lower" | "upper" | "title")
    ) {
        return Err(Error::value("unknown caption case"));
    }
    let font_ok = result["font"]
        .as_str()
        .is_some_and(|font| !font.chars().any(|c| ",\r\n\\{}".contains(c)));
    if !font_ok {
        return Err(Error::value("invalid caption font"));
    }
    if let Some(fonts) = result.get("font_fallbacks").cloned() {
        let valid = fonts.as_array().is_some_and(|list| {
            list.len() <= 8
                && list.iter().all(|f| {
                    f.as_str().is_some_and(|f| {
                        !py_strip(f).is_empty()
                            && f.chars().count() <= 80
                            && !f.chars().any(|c| ",\r\n\\{}".contains(c))
                    })
                })
        });
        if !valid {
            return Err(Error::value("invalid caption font fallbacks"));
        }
        let list = fonts.as_array().unwrap();
        if !list.is_empty() {
            let mut installed: BTreeSet<String> =
                available_fonts().iter().map(|n| casefold(n)).collect();
            for (name, filename) in FONTS {
                if windir_fonts().join(filename).is_file() {
                    installed.insert(casefold(name));
                }
            }
            let mut candidates = vec![result["font"].as_str().unwrap_or("").to_string()];
            candidates.extend(list.iter().filter_map(|f| f.as_str().map(str::to_string)));
            if let Some(chosen) = candidates.iter().find(|f| installed.contains(&casefold(f))) {
                result["font"] = json!(chosen);
            }
        }
    }
    if !matches!(
        result.get("active_mode").and_then(Value::as_str),
        Some("none" | "color" | "box")
    ) {
        return Err(Error::value("unknown caption active mode"));
    }
    if !result.get("fill").is_some_and(Value::is_boolean) {
        return Err(Error::value("caption fill needs a boolean"));
    }
    if let Some(shadow_blur) = result.get("shadow_blur").cloned() {
        result["shadow_blur"] = json!(number(&shadow_blur, 0.0, 10.0, "0", "10")?);
    }
    for key in ["color", "active_color", "outline_color"] {
        colour(&result[key])?;
    }
    for key in ["x", "position"] {
        let value = py_float(&result[key])?;
        if !value.is_finite() {
            return Err(Error::value(format!("caption {key} must be finite")));
        }
        result[key] = json!(value.clamp(0.0, 1.0));
    }
    for (key, low, high, low_text, high_text) in [
        ("size", 1.0, 500.0, "1", "500"),
        ("outline", 0.0, 50.0, "0", "50"),
        ("shadow", 0.0, 50.0, "0", "50"),
        ("position", 0.0, 1.0, "0", "1"),
        ("max_words", 1.0, 6.0, "1", "6"),
        ("phrase_gap", 0.2, 2.0, "0.2", "2"),
    ] {
        let value = result[key].clone();
        result[key] = json!(number(&value, low, high, low_text, high_text)?);
    }
    if !matches!(
        result["animation"].as_str(),
        Some(
            "none"
                | "pop"
                | "fade"
                | "rise"
                | "zoom"
                | "type"
                | "typewriter"
                | "bounce"
                | "slam"
                | "slide_left"
                | "slide_right"
                | "blur_in"
                | "shake"
                | "glow_pulse"
        )
    ) {
        return Err(Error::value("unknown caption animation"));
    }
    let Some(words) = result["words"].as_object().cloned() else {
        return Err(Error::value("caption words overrides need a dict"));
    };
    for override_ in words.values() {
        let Some(override_) = override_.as_object() else {
            return Err(Error::value("word override needs a dict"));
        };
        if let Some(max_words) = override_.get("max_words") {
            number(max_words, 1.0, 6.0, "1", "6")?;
        }
        if let Some(case) = override_.get("case") {
            if !matches!(case.as_str(), Some("as" | "lower" | "upper" | "title")) {
                return Err(Error::value("unknown caption case"));
            }
        }
    }
    Ok(result)
}

pub const ASS_HEADER: &str = "[Script Info]\n\
ScriptType: v4.00+\n\
PlayResX: {w}\n\
PlayResY: {h}\n\
WrapStyle: 0\n\
ScaledBorderAndShadow: yes\n\
\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Cap,{font},{size},{color},{color},{outline_color},&HA0000000,{bold},0,0,0,100,100,0,0,1,{outline},{shadow},5,{margin},{margin},0,1\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

#[allow(clippy::too_many_arguments)]
fn ass_header(
    w: i64,
    h: i64,
    font: &str,
    size: f64,
    color: &str,
    outline_color: &str,
    bold: i64,
    outline: f64,
    shadow: f64,
    margin: i64,
) -> String {
    ASS_HEADER
        .replace("{w}", &w.to_string())
        .replace("{h}", &h.to_string())
        .replace("{font}", font)
        .replace("{size}", &py_float_str(size))
        .replace("{color}", color)
        .replace("{outline_color}", outline_color)
        .replace("{bold}", &bold.to_string())
        .replace("{outline}", &py_float_str(outline))
        .replace("{shadow}", &py_float_str(shadow))
        .replace("{margin}", &margin.to_string())
}

pub fn ass_time(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    let hours = (seconds / 3600.0).floor() as i64;
    let minutes = ((seconds % 3600.0) / 60.0).floor() as i64;
    let secs = seconds % 60.0;
    format!("{hours}:{minutes:02}:{secs:05.2}")
}

/// Padanan `_escape` captions.py (dipakai vfx juga).
pub fn escape_text(text: &str) -> String {
    let replaced = text
        .replace('\\', "")
        .replace('{', "(")
        .replace('}', ")")
        .replace('\n', " ");
    py_strip(&replaced).to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptionEvent {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub layer: i64,
}

/// Padanan `chunk_words`: potong per max_words/gap/span/speaker/br/run
/// dan override `max_words` per kata.
pub fn chunk_words(
    words: &[Value],
    max_words: i64,
    max_gap: f64,
    max_span: f64,
    overrides: Option<&Value>,
) -> Vec<Vec<Value>> {
    let mut chunks: Vec<Vec<Value>> = Vec::new();
    let mut current: Vec<Value> = Vec::new();
    let mut limit = max_words;
    for word in words {
        let word_limit = overrides
            .and_then(|o| o.get(py_str(word.get("i"))))
            .and_then(|o| o.get("max_words"))
            .and_then(py_int)
            .unwrap_or(max_words);
        if !current.is_empty() {
            let last = current.last().unwrap();
            let gaps = num(word.get("s")) - num(last.get("e"));
            let span = num(word.get("e")) - num(current[0].get("s"));
            if word_limit != limit
                || current.len() as i64 >= limit
                || gaps > max_gap
                || span > max_span
                || !py_eq(word.get("sp"), last.get("sp"))
                || truthy(word.get("br"))
                || !py_eq(word.get("run"), last.get("run"))
            {
                chunks.push(std::mem::take(&mut current));
            }
        }
        limit = word_limit;
        current.push(word.clone());
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

pub fn caption_case(text: &str, mode: &str) -> String {
    match mode {
        "lower" => text.to_lowercase(),
        "upper" => text.to_uppercase(),
        // str.capitalize: huruf pertama titlecase, sisanya lower.
        "title" => {
            let mut chars = text.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let head = match first {
                        'ß' => "Ss".to_string(),
                        'ﬀ' => "Ff".to_string(),
                        'ﬁ' => "Fi".to_string(),
                        'ﬂ' => "Fl".to_string(),
                        'ﬃ' => "Ffi".to_string(),
                        'ﬄ' => "Ffl".to_string(),
                        'ﬅ' | 'ﬆ' => "St".to_string(),
                        'ǳ' | 'Ǳ' => "ǲ".to_string(),
                        'ǆ' | 'Ǆ' => "ǅ".to_string(),
                        'ǉ' | 'Ǉ' => "ǈ".to_string(),
                        'ǌ' | 'Ǌ' => "ǋ".to_string(),
                        'ŉ' => "ʼN".to_string(),
                        'ǰ' => "J̌".to_string(),
                        _ => first.to_uppercase().collect(),
                    };
                    head + &chars.as_str().to_lowercase()
                }
            }
        }
        _ => text.to_string(),
    }
}

fn interval(value: Option<&Value>) -> Option<(f64, f64)> {
    let list = value?.as_array()?;
    if list.len() < 2 {
        return None;
    }
    Some((py_float(&list[0]).ok()?, py_float(&list[1]).ok()?))
}

/// Padanan `effective_words`: range manual memiliki penghilangan;
/// di luar range itu transkrip mengisi tanpa menyentuh editan.
pub fn effective_words(
    transcript: &[Value],
    manual: Option<&Value>,
    covered: Option<&Value>,
    deleted: Option<&Value>,
) -> Vec<Value> {
    let overlaps = |word: &Value, span: (f64, f64)| {
        num(word.get("s")) < span.1 + 0.08 && num(word.get("e")) > span.0 - 0.08
    };
    let manual_list = manual.and_then(Value::as_array);
    let mut labels: HashMap<String, Value> = HashMap::new();
    for word in transcript {
        let label = word
            .get("speaker")
            .filter(|v| !v.is_null())
            .or_else(|| word.get("sp"))
            .cloned()
            .unwrap_or(Value::Null);
        labels.insert(canonical_key(word.get("i")), label);
    }
    let mut base: Vec<Value> = manual_list.cloned().unwrap_or_default();
    for word in base.iter_mut() {
        let own = word
            .get("speaker")
            .filter(|v| !v.is_null())
            .or_else(|| word.get("sp"));
        if own.is_none() {
            if let Some(label) = labels.get(&canonical_key(word.get("i"))) {
                if !label.is_null() {
                    word["speaker"] = label.clone();
                }
            }
        }
    }
    let covered_span = interval(covered);
    let deleted_spans: Vec<(f64, f64)> = deleted
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|v| interval(Some(v))).collect())
        .unwrap_or_default();
    let mut result = base.clone();
    for word in transcript {
        let outside = manual_list.is_none()
            || covered_span.is_none()
            || num(word.get("e")) <= covered_span.unwrap().0
            || num(word.get("s")) >= covered_span.unwrap().1;
        if !outside {
            continue;
        }
        if base.iter().any(|m| {
            py_eq(word.get("i"), m.get("i")) || overlaps(word, (num(m.get("s")), num(m.get("e"))))
        }) {
            continue;
        }
        if deleted_spans.iter().any(|span| overlaps(word, *span)) {
            continue;
        }
        result.push(word.clone());
    }
    result.sort_by(|a, b| {
        num(a.get("s"))
            .partial_cmp(&num(b.get("s")))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| cmp_value(a.get("i"), b.get("i")))
    });
    result
}

fn cmp_value(a: Option<&Value>, b: Option<&Value>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(Value::String(x)), Some(Value::String(y))) => x.cmp(y),
        _ => num(a)
            .partial_cmp(&num(b))
            .unwrap_or(std::cmp::Ordering::Equal),
    }
}

fn local_words(words: &[Value], clip_start: f64, clip_end: f64) -> Vec<Value> {
    let mut local: Vec<Value> = Vec::new();
    for (global_index, word) in words.iter().enumerate() {
        if num(word.get("e")) <= clip_start || num(word.get("s")) >= clip_end {
            continue;
        }
        let start = (num(word.get("s")) - clip_start).max(0.0);
        let end = (num(word.get("e")) - clip_start).min(clip_end - clip_start);
        let text = escape_text(&py_str(word.get("w").or(Some(&json!("")))));
        if text.is_empty() {
            continue;
        }
        let mut item = json!({
            "s": start,
            "e": (start + 0.05).max(end),
            "w": text,
            "i": word.get("i").cloned().unwrap_or_else(|| json!(global_index)),
        });
        for key in ["sp", "br", "run", "occ"] {
            if let Some(value) = word.get(key) {
                item[key] = value.clone();
            }
        }
        local.push(item);
    }
    local.sort_by(|a, b| {
        num(a.get("s"))
            .partial_cmp(&num(b.get("s")))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    local
}

/// Padanan `validate_cuts` dengan minimum/kept_min bawaan asli.
pub fn validate_cuts(cuts: Option<&Value>, start: f64, end: f64) -> Result<Vec<[f64; 2]>> {
    validate_cuts_with(cuts, start, end, 0.1, 1.0)
}

pub fn validate_cuts_with(
    cuts: Option<&Value>,
    start: f64,
    end: f64,
    minimum: f64,
    kept_min: f64,
) -> Result<Vec<[f64; 2]>> {
    let Some(cuts) = cuts.filter(|c| !c.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(list) = cuts.as_array() else {
        return Err(Error::value("cuts need a list of at most 50 ranges"));
    };
    if list.len() > 50 {
        return Err(Error::value("cuts need a list of at most 50 ranges"));
    }
    let mut result: Vec<[f64; 2]> = Vec::new();
    for cut in list {
        let pair = cut.as_array().filter(|pair| {
            pair.len() == 2
                && pair
                    .iter()
                    .all(|v| v.is_number() && v.as_f64().is_some_and(f64::is_finite))
        });
        let Some(pair) = pair else {
            return Err(Error::value("each cut needs two finite numbers"));
        };
        let (a, b) = (pair[0].as_f64().unwrap(), pair[1].as_f64().unwrap());
        if a < start - 1e-9 || b > end + 1e-9 {
            return Err(Error::value("cuts must lie inside the clip"));
        }
        if b <= a || b - a < minimum - 1e-9 {
            return Err(Error::value("each cut needs at least 0.1 s"));
        }
        if result.last().is_some_and(|last| a < last[1] - 1e-9) {
            return Err(Error::value("cuts must be sorted and not overlap"));
        }
        result.push([a, b]);
    }
    if end - start - result.iter().map(|c| c[1] - c[0]).sum::<f64>() < kept_min - 1e-9 {
        return Err(Error::value("cuts must leave at least 1 s"));
    }
    Ok(result)
}

/// Detik materi terpotong yang terletak sebelum waktu sumber `t`.
pub fn removed_before(t: f64, cuts: &[[f64; 2]]) -> f64 {
    cuts.iter().map(|[a, b]| (t.min(*b) - a).max(0.0)).sum()
}

/// Buang kata yang titik tengahnya di dalam cut; geser s/e lebih awal.
/// Output tetap timeline sumber minus waktu terbuang.
pub fn remap_cuts(words: &[Value], cuts: &[[f64; 2]]) -> Vec<Value> {
    if cuts.is_empty() {
        return words.to_vec();
    }
    words
        .iter()
        .filter_map(|word| {
            let mid = (num(word.get("s")) + num(word.get("e"))) / 2.0;
            if cuts.iter().any(|[a, b]| *a <= mid && mid < *b) {
                return None;
            }
            let mut kept = word.clone();
            kept["s"] = json!(num(word.get("s")) - removed_before(num(word.get("s")), cuts));
            kept["e"] = json!(num(word.get("e")) - removed_before(num(word.get("e")), cuts));
            Some(kept)
        })
        .collect()
}

fn srt_time(seconds: f64) -> String {
    let ms = py_round(seconds.max(0.0) * 1000.0);
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// Tag ASS bounce pada milidetik relatif chunk, termasuk kelanjutan
/// antar-event kata.
pub fn bounce_tags(x: f64, y: f64, elapsed: f64) -> String {
    let elapsed = elapsed.max(0.0);
    let keys = [(0.0, 100.0), (120.0, 112.0), (220.0, 96.0), (300.0, 100.0)];
    let mut scale = 100.0;
    for ((a, first), (b, last)) in keys.iter().zip(keys[1..].iter()) {
        if *a <= elapsed && elapsed < *b {
            scale = first + (last - first) * (elapsed - a) / (b - a);
            break;
        }
    }
    let mut tags = format!("\\fscx{}\\fscy{}", py_g(scale), py_g(scale));
    if elapsed < 300.0 {
        tags += &format!(
            "\\move({},{},{},{},0,{})",
            py_g(x),
            py_g(y + 40.0 * (1.0 - elapsed / 300.0)),
            py_g(x),
            py_g(y),
            py_g(300.0 - elapsed)
        );
        for ((a, _), (b, target)) in keys.iter().zip(keys[1..].iter()) {
            if *b > elapsed {
                tags += &format!(
                    "\\t({},{},\\fscx{}\\fscy{})",
                    py_g((a - elapsed).max(0.0)),
                    py_g(b - elapsed),
                    py_g(*target),
                    py_g(*target)
                );
            }
        }
    } else {
        tags += &format!("\\pos({},{})", py_g(x), py_g(y));
    }
    tags
}

/// Timeline relatif clip, satu event per kata terucap.
pub fn caption_events(
    words: &[Value],
    clip_start: f64,
    clip_end: f64,
    style: Option<&Value>,
    size: (i64, i64),
) -> Result<Vec<CaptionEvent>> {
    let style = normalize_style(style)?;
    let (w, h) = (size.0 as f64, size.1 as f64);
    let font_size = num(style.get("size")) * h / 1920.0;
    let (x, y) = (w * num(style.get("x")), h * num(style.get("position")));
    let animation = style["animation"].as_str().unwrap_or("").to_string();
    let mut position = format!("\\an5\\pos({},{})", py_g(x), py_g(y));
    match animation.as_str() {
        "rise" => {
            position = format!(
                "\\an5\\move({},{},{},{},0,160)",
                py_g(x),
                py_g(y + h * 0.02),
                py_g(x),
                py_g(y)
            )
        }
        "slide_left" => {
            position = format!(
                "\\an5\\move({},{},{},{},0,170)\\fad(70,0)",
                py_g(x + w * 0.07),
                py_g(y),
                py_g(x),
                py_g(y)
            )
        }
        "slide_right" => {
            position = format!(
                "\\an5\\move({},{},{},{},0,170)\\fad(70,0)",
                py_g(x - w * 0.07),
                py_g(y),
                py_g(x),
                py_g(y)
            )
        }
        "blur_in" => {
            position = format!(
                "\\an5\\pos({},{})\\blur10\\fad(120,60)\\t(0,180,\\blur0)",
                py_g(x),
                py_g(y)
            )
        }
        "fade" => position += "\\fad(80,80)",
        _ => {}
    }
    let local = local_words(words, clip_start, clip_end);
    let mut events: Vec<CaptionEvent> = Vec::new();
    let mut previous_end = 0.0;
    let chunks = chunk_words(
        &local,
        num(style.get("max_words")) as i64,
        num(style.get("phrase_gap")),
        2.6,
        style.get("words"),
    );
    for (chunk_index, chunk) in chunks.iter().enumerate() {
        let next_start = chunks
            .get(chunk_index + 1)
            .map(|next| num(next[0].get("s")))
            .unwrap_or(f64::INFINITY);
        for (index, word) in chunk.iter().enumerate() {
            let start = num(word.get("s")).max(previous_end);
            let mut end = if index + 1 < chunk.len() {
                num(chunk[index + 1].get("s"))
            } else {
                (num(word.get("e")) + 0.22).min(num(word.get("e")).max(next_start))
            };
            end = end.min(clip_end - clip_start);
            if end <= start {
                continue;
            }
            let mut motion = String::new();
            if animation == "bounce" {
                motion = bounce_tags(x, y, (start - num(chunk[0].get("s"))) * 1000.0);
                position = format!("\\an5{motion}");
            }
            let mut parts: Vec<String> = Vec::new();
            for (other_index, other) in chunk.iter().enumerate() {
                if (animation == "type" || animation == "typewriter") && other_index > index {
                    break;
                }
                let override_ = style["words"]
                    .get(py_str(other.get("i")))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !override_.is_object() {
                    return Err(Error::value("word override needs a dict"));
                }
                let active = other_index == index;
                let mode = style
                    .get("active_mode")
                    .and_then(Value::as_str)
                    .unwrap_or("color");
                let color_value = override_.get("color").cloned().unwrap_or_else(|| {
                    if active && mode == "color" {
                        style["active_color"].clone()
                    } else {
                        style["color"].clone()
                    }
                });
                let color = colour(&color_value)?;
                let bold = if truthy(override_.get("bold").or_else(|| style.get("bold"))) {
                    -1
                } else {
                    0
                };
                let word_size = font_size
                    * number(
                        override_.get("size").unwrap_or(&json!(1)),
                        0.1,
                        5.0,
                        "0.1",
                        "5",
                    )?;
                let mut tags = format!("\\c{color}\\b{bold}\\fs{}", py_g(word_size));
                if animation != "bounce" {
                    tags += "\\fscx100\\fscy100";
                }
                if mode == "box" {
                    tags = format!("{}{tags}", if active { "\\rCapBox" } else { "\\rCap" });
                    if animation == "bounce" {
                        tags += &motion;
                    }
                }
                if !truthy(style.get("fill").or(Some(&json!(true)))) {
                    tags += "\\1a&HFF&";
                }
                if truthy(style.get("shadow_blur")) {
                    tags += &format!("\\blur{}", py_g(num(style.get("shadow_blur"))));
                }
                if active {
                    tags += match animation.as_str() {
                        "pop" => "\\fscx115\\fscy115\\t(0,120,\\fscx100\\fscy100)",
                        "zoom" => "\\fscx75\\fscy75\\t(0,180,\\fscx100\\fscy100)",
                        "slam" => {
                            "\\fscx165\\fscy165\\blur6\\t(0,160,\\fscx100\\fscy100\\blur0)"
                        }
                        "shake" => {
                            "\\fscx112\\fscy112\\frz-4\\t(0,45,\\frz4)\\t(45,90,\\frz-3)\\t(90,135,\\frz2)\\t(135,180,\\frz0\\fscx100\\fscy100)"
                        }
                        "glow_pulse" => {
                            "\\fscx108\\fscy108\\blur4\\t(0,220,\\fscx100\\fscy100\\blur0)"
                        }
                        _ => "",
                    };
                }
                let case = override_
                    .get("case")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| style["case"].as_str().unwrap_or("as"));
                let text = caption_case(other["w"].as_str().unwrap_or(""), case);
                parts.push(format!("{{{tags}}}{text}"));
            }
            if animation == "typewriter" {
                // ponytail: reveal per codepoint, sama seperti asli;
                // segmentasi grapheme bila caption aksara kompleks butuh.
                let last = parts.pop().unwrap_or_default();
                let (prefix, text) = last.rsplit_once('}').unwrap_or((&last, ""));
                let letters: Vec<char> = text.chars().collect();
                let count = letters.len().max(1);
                for letter in 0..count {
                    let span = num(word.get("e")).min(end) - start;
                    let a = start + span * letter as f64 / count as f64;
                    let b = if letter + 1 < count {
                        start + span * (letter + 1) as f64 / count as f64
                    } else {
                        end
                    };
                    let shown: String = letters.iter().take(letter + 1).collect();
                    let mut shown_parts = parts.clone();
                    shown_parts.push(format!("{prefix}}}{shown}"));
                    events.push(CaptionEvent {
                        start: a,
                        end: b,
                        text: format!("{{{position}}}{}", shown_parts.join(" ")),
                        layer: 50,
                    });
                }
            } else {
                events.push(CaptionEvent {
                    start,
                    end,
                    text: format!("{{{position}}}{}", parts.join(" ")),
                    layer: 50,
                });
            }
            previous_end = end;
        }
    }
    Ok(events)
}

/// Satu cue per chunk caption render; waktu relatif clip.
pub fn build_srt(
    words: &[Value],
    clip_start: f64,
    clip_end: f64,
    style: Option<&Value>,
    occurrences: Option<&Value>,
    tracks: Option<&Value>,
) -> Result<String> {
    let style = normalize_style(style)?;
    let duration = clip_end - clip_start;
    let mut cues: Vec<String> = Vec::new();
    let chunks = chunk_words(
        &local_words(words, clip_start, clip_end),
        num(style.get("max_words")) as i64,
        num(style.get("phrase_gap")),
        2.6,
        style.get("words"),
    );
    for chunk in &chunks {
        let entry = occurrences
            .and_then(|o| o.get(py_str(chunk[0].get("occ"))))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let track = tracks
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter().find(|t| {
                    t.get("type").and_then(Value::as_str) == Some("text")
                        && if let Some(track_id) = entry.get("track_id") {
                            py_eq(t.get("id"), Some(track_id))
                        } else {
                            py_eq(t.get("speaker"), chunk[0].get("sp").or(Some(&json!(1))))
                        }
                })
            })
            .cloned()
            .unwrap_or_else(|| json!({}));
        if truthy(track.get("muted")) {
            continue;
        }
        let mut current = style.clone();
        if let Some(entry_style) = entry.get("style") {
            merge_into(&mut current, entry_style);
        }
        let text = chunk
            .iter()
            .map(|word| {
                let case = current["words"]
                    .get(py_str(word.get("i")))
                    .and_then(|o| o.get("case"))
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| current["case"].as_str().unwrap_or("as"));
                caption_case(word["w"].as_str().unwrap_or(""), case)
            })
            .collect::<Vec<_>>()
            .join(" ");
        let start = entry
            .get("start")
            .map(|v| num(Some(v)))
            .unwrap_or_else(|| num(chunk[0].get("s")));
        let end = entry
            .get("end")
            .map(|v| num(Some(v)))
            .unwrap_or_else(|| duration.min(num(chunk.last().unwrap().get("e"))));
        cues.push(format!(
            "{}\n{} --> {}\n{text}\n",
            cues.len() + 1,
            srt_time(start),
            srt_time(end)
        ));
    }
    Ok(cues.join("\n"))
}

pub fn flatten_words(transcript: &Value) -> Vec<Value> {
    let mut words: Vec<Value> = Vec::new();
    let segments = transcript
        .get("segments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for segment in &segments {
        let segment_words = segment
            .get("words")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for word in &segment_words {
            let (Some(text), Some(start), Some(end)) = (
                word.get("w")
                    .map(|w| py_strip(&py_str(Some(w))).to_string()),
                word.get("s").and_then(|v| py_float(v).ok()),
                word.get("e").and_then(|v| py_float(v).ok()),
            ) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let label = ["speaker", "sp"]
                .iter()
                .find_map(|key| word.get(key).filter(|v| !v.is_null()))
                .or_else(|| segment.get("speaker").filter(|v| !v.is_null()));
            let mut item = json!({"w": text, "s": start, "e": end});
            if let Some(label) = label {
                item["speaker"] = label.clone();
            }
            words.push(item);
        }
    }
    words.sort_by(|a, b| {
        num(a.get("s"))
            .partial_cmp(&num(b.get("s")))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (index, word) in words.iter_mut().enumerate() {
        word["i"] = json!(index);
    }
    words
}

// --------------------------------------------------------------------- font
//
// Pengganti PIL ImageFont (riset rust/research/font-and-bundling.md):
// kebutuhan hanya ukur, bukan rasterisasi. Parse SFNT sendiri std-only:
// cmap (format 0/4/6/12), hmtx advance, kern format 0, glyf bbox ink,
// head unitsPerEm, OS/2 usWinAscent/Descent, name ID 1/2/16/17.
// shortcut: tanpa shaping GPOS/ligatur/fallback emoji dan bbox CFF
// memakai bbox global head; naik ke fontdb+ttf-parser (rekomendasi
// riset) bila ukur eksak font CFF/shaping jadi syarat — dep baru
// butuh persetujuan koordinator, tidak ditambah di sini.

fn be_u16(data: &[u8], offset: usize) -> Option<u16> {
    data.get(offset..offset + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn be_i16(data: &[u8], offset: usize) -> Option<i16> {
    be_u16(data, offset).map(|v| v as i16)
}

fn be_u32(data: &[u8], offset: usize) -> Option<u32> {
    data.get(offset..offset + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn windir_fonts() -> PathBuf {
    PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into())).join("Fonts")
}

fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        dirs.push(windir_fonts());
        let local = std::env::var("LOCALAPPDATA")
            .unwrap_or_else(|_| std::env::var("HOME").unwrap_or_default());
        dirs.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    } else if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    } else {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(&home).join(".fonts"));
            dirs.push(
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("fonts"),
            );
        }
    }
    dirs
}

fn decode_name(platform: u16, raw: &[u8]) -> String {
    if platform == 0 || platform == 3 {
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        // mac_roman; nama font praktis ASCII, byte tinggi didekati latin-1.
        raw.iter().map(|&b| b as char).collect()
    }
}

/// Record name table: (platform, encoding, language, name_id, teks).
fn name_records(data: &[u8], table: (usize, usize)) -> Vec<(u16, u16, u16, u16, String)> {
    let (offset, length) = table;
    let Some(table) = data.get(offset..offset + length) else {
        return Vec::new();
    };
    let (Some(total), Some(strings)) = (be_u16(table, 2), be_u16(table, 4)) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for j in 0..(total as usize).min(8192) {
        let rec = 6 + j * 12;
        let (
            Some(platform),
            Some(encoding),
            Some(language),
            Some(name_id),
            Some(size),
            Some(start),
        ) = (
            be_u16(table, rec),
            be_u16(table, rec + 2),
            be_u16(table, rec + 4),
            be_u16(table, rec + 6),
            be_u16(table, rec + 8),
            be_u16(table, rec + 10),
        )
        else {
            continue;
        };
        let start = strings as usize + start as usize;
        let Some(raw) = table.get(start..start + size as usize) else {
            continue;
        };
        records.push((
            platform,
            encoding,
            language,
            name_id,
            decode_name(platform, raw),
        ));
    }
    records
}

/// Tabel SFNT satu face: tag -> (offset, length). TTC = face pertama
/// (PIL truetype index 0, sama seperti asli).
fn sfnt_tables(data: &[u8]) -> Option<BTreeMap<[u8; 4], (usize, usize)>> {
    let offset = if data.get(0..4) == Some(b"ttcf".as_slice()) {
        be_u32(data, 12)? as usize
    } else {
        0
    };
    let version = data.get(offset..offset + 4)?;
    if !matches!(version, b"\x00\x01\x00\x00" | b"OTTO" | b"true" | b"typ1") {
        return None;
    }
    let count = be_u16(data, offset + 4)? as usize;
    let mut tables = BTreeMap::new();
    for i in 0..count.min(256) {
        let record = offset + 12 + i * 16;
        let tag: [u8; 4] = data.get(record..record + 4)?.try_into().ok()?;
        let start = be_u32(data, record + 8)? as usize;
        let length = be_u32(data, record + 12)? as usize;
        tables.insert(tag, (start, length));
    }
    Some(tables)
}

/// Padanan `_font_names`: family name ID 16 diutamakan, lalu 1,
/// pilihan maksimum (is16, bahasa en-US, teks) seperti Python.
fn font_names(path: &Path) -> Vec<String> {
    let Ok(data) = std::fs::read(path) else {
        return Vec::new();
    };
    if data.len() < 12 {
        return Vec::new();
    }
    let offsets: Vec<usize> = if &data[0..4] == b"ttcf" {
        let count = be_u32(&data, 8).unwrap_or(0).min(256) as usize;
        (0..count)
            .filter_map(|i| be_u32(&data, 12 + i * 4).map(|v| v as usize))
            .collect()
    } else {
        vec![0]
    };
    let mut names = BTreeSet::new();
    for offset in offsets {
        let Some(count) = be_u16(&data, offset + 4) else {
            continue;
        };
        for i in 0..(count as usize).min(256) {
            let record = offset + 12 + i * 16;
            if data.get(record..record + 4) != Some(b"name".as_slice()) {
                continue;
            }
            let (Some(table_offset), Some(length)) = (
                be_u32(&data, record + 8).map(|v| v as usize),
                be_u32(&data, record + 12).map(|v| v as usize),
            ) else {
                continue;
            };
            if length <= 4_000_000 {
                let choices: Vec<(bool, bool, String)> =
                    name_records(&data, (table_offset, length))
                        .into_iter()
                        .filter(|(_, _, _, id, _)| *id == 1 || *id == 16)
                        .map(|(_, _, language, id, text)| {
                            (
                                id == 16,
                                language == 0x409,
                                text.trim_matches(['\0', ' ']).to_string(),
                            )
                        })
                        .filter(|(_, _, text)| !text.is_empty())
                        .collect();
                if let Some(best) = choices.into_iter().max() {
                    names.insert(best.2);
                }
            }
            break;
        }
    }
    names.into_iter().collect()
}

#[cfg(windows)]
#[allow(clippy::chunks_exact_to_as_chunks)]
fn registry_font_paths() -> BTreeSet<PathBuf> {
    // Enumerasi registry HKLM+HKCU ...\Fonts seperti _installed_fonts,
    // FFI advapi32 std-only (tanpa dep winreg).
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            key: isize,
            sub_key: *const u16,
            options: u32,
            access: u32,
            result: *mut isize,
        ) -> i32;
        fn RegQueryInfoKeyW(
            key: isize,
            class: *mut u16,
            class_len: *mut u32,
            reserved: *mut u32,
            sub_keys: *mut u32,
            max_sub_key_len: *mut u32,
            max_class_len: *mut u32,
            values: *mut u32,
            max_value_name_len: *mut u32,
            max_value_len: *mut u32,
            security: *mut u32,
            last_write: *mut u64,
        ) -> i32;
        fn RegEnumValueW(
            key: isize,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }
    const KEY_READ: u32 = 0x20019;
    let roots = [
        windir_fonts(),
        PathBuf::from(
            std::env::var("LOCALAPPDATA")
                .unwrap_or_else(|_| std::env::var("USERPROFILE").unwrap_or_default()),
        )
        .join("Microsoft")
        .join("Windows")
        .join("Fonts"),
    ];
    let mut paths = BTreeSet::new();
    let sub_key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts"
        .encode_utf16()
        .chain([0])
        .collect();
    for hive in [0x80000002isize, 0x80000001isize] {
        // HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER
        let mut key: isize = 0;
        if unsafe { RegOpenKeyExW(hive, sub_key.as_ptr(), 0, KEY_READ, &mut key) } != 0 {
            continue;
        }
        let mut values = 0u32;
        unsafe {
            RegQueryInfoKeyW(
                key,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut values,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        for index in 0..values {
            let mut name = vec![0u16; 1024];
            let mut name_len = name.len() as u32;
            let mut kind = 0u32;
            let mut data = vec![0u8; 8192];
            let mut data_len = data.len() as u32;
            let status = unsafe {
                RegEnumValueW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut kind,
                    data.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if status != 0 || !matches!(kind, 1 | 2) {
                continue; // hanya REG_SZ / REG_EXPAND_SZ (str Python)
            }
            let units: Vec<u16> = data[..data_len as usize]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|u| *u != 0)
                .collect();
            let value = OsString::from_wide(&units).to_string_lossy().into_owned();
            let expanded = expand_vars(&value);
            let path = PathBuf::from(&expanded);
            let candidates: Vec<PathBuf> = if path.is_absolute() {
                vec![path]
            } else {
                roots.iter().map(|root| root.join(&path)).collect()
            };
            for candidate in candidates {
                if candidate.extension().is_some_and(|e| {
                    ["ttf", "otf", "ttc"]
                        .iter()
                        .any(|ext| e.eq_ignore_ascii_case(ext))
                }) && candidate.is_file()
                {
                    paths.insert(candidate);
                }
            }
        }
        unsafe { RegCloseKey(key) };
    }
    paths
}

#[cfg(windows)]
fn expand_vars(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        match tail.find('%') {
            Some(end) if end > 0 => {
                let name = &tail[..end];
                match std::env::var(name) {
                    Ok(value) => out.push_str(&value),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &tail[end + 1..];
            }
            _ => {
                out.push('%');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

fn collect_font_paths(dir: &Path, depth: usize, paths: &mut BTreeSet<PathBuf>) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_font_paths(&path, depth + 1, paths);
        } else if path.extension().is_some_and(|e| {
            ["ttf", "otf", "ttc"]
                .iter()
                .any(|ext| e.eq_ignore_ascii_case(ext))
        }) {
            paths.insert(path);
        }
    }
}

/// Family -> file font terpasang. Windows: registry persis asli.
/// Non-Windows asli gagal (winreg); di sini scan folder font sistem
/// (deviasi dev, sama seperti config::available_fonts wave 1).
fn installed_fonts() -> &'static BTreeMap<String, Vec<PathBuf>> {
    static CACHE: OnceLock<BTreeMap<String, Vec<PathBuf>>> = OnceLock::new();
    CACHE.get_or_init(|| {
        #[cfg(windows)]
        let paths = registry_font_paths();
        #[cfg(not(windows))]
        let paths = {
            let mut paths = BTreeSet::new();
            for dir in font_dirs() {
                collect_font_paths(&dir, 0, &mut paths);
            }
            paths
        };
        let mut families: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        for path in paths {
            for name in font_names(&path) {
                families.entry(name).or_default().push(path.clone());
            }
        }
        families
    })
}

pub fn available_fonts() -> Vec<String> {
    let mut names: Vec<String> = installed_fonts().keys().cloned().collect();
    names.sort_by(|a, b| casefold(a).cmp(&casefold(b)).then_with(|| a.cmp(b)));
    names
}

/// File font untuk staging fontsdir libass (reframe).
pub fn font_files(families: &[String]) -> Vec<PathBuf> {
    let mut installed: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for (name, paths) in installed_fonts() {
        installed
            .entry(casefold(name))
            .or_default()
            .extend(paths.iter().cloned());
    }
    for (name, filename) in FONTS {
        let path = windir_fonts().join(filename);
        if path.is_file() {
            installed
                .entry(casefold(name))
                .or_insert_with(|| vec![path]);
        }
    }
    let handwriting = [
        "Ink Free",
        "Segoe Script",
        "Segoe Print",
        "Bradley Hand ITC",
    ];
    for name in handwriting {
        if !installed.contains_key(&casefold(name)) {
            let fallback = handwriting
                .iter()
                .find_map(|f| installed.get(&casefold(f)).filter(|p| !p.is_empty()))
                .cloned()
                .unwrap_or_default();
            installed.insert(casefold(name), fallback);
        }
    }
    let mut files: Vec<PathBuf> = families
        .iter()
        .flat_map(|name| installed.get(&casefold(name)).cloned().unwrap_or_default())
        .collect();
    files.sort_by_key(|a| path_sort_key(a));
    files.dedup();
    files
}

fn path_sort_key(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

fn find_font_file(filename: &str) -> Option<PathBuf> {
    let direct = PathBuf::from(filename);
    if direct.is_file() {
        return Some(direct);
    }
    for dir in font_dirs() {
        let candidate = dir.join(filename);
        if candidate.is_file() {
            return Some(candidate);
        }
        let mut paths = BTreeSet::new();
        collect_font_paths(&dir, 0, &mut paths);
        if let Some(found) = paths.into_iter().find(|path| {
            path.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(filename))
        }) {
            return Some(found);
        }
    }
    None
}

struct FontFace {
    data: Vec<u8>,
    tables: BTreeMap<[u8; 4], (usize, usize)>,
    units: f64,
    family: String,
    style_name: String,
    legacy_name: String,
    ascent: f64,
    descent: f64,
    safety: f64,
    cmap_offset: usize,
    cmap_format: u16,
    cmap_symbol: bool,
    num_hmetrics: usize,
    kern: HashMap<(u16, u16), i16>,
}

impl FontFace {
    fn load(path: &Path) -> Result<FontFace> {
        let data = std::fs::read(path)
            .map_err(|_| Error::Runtime(format!("{}: cannot open resource", path.display())))?;
        let tables = sfnt_tables(&data)
            .ok_or_else(|| Error::Runtime(format!("{}: unknown file format", path.display())))?;
        let table = |tag: &[u8; 4]| tables.get(tag).copied();
        let units = table(b"head")
            .and_then(|(offset, _)| be_u16(&data, offset + 18))
            .unwrap_or(1000) as f64;
        let records = table(b"name")
            .map(|name| name_records(&data, name))
            .unwrap_or_default();
        let pick = |id: u16| -> String {
            let mut choices: Vec<(u8, bool, String)> = records
                .iter()
                .filter(|(_, _, _, name_id, _)| *name_id == id)
                .map(|(platform, _, language, _, text)| {
                    let rank = match platform {
                        3 => 3,
                        0 => 2,
                        1 => 1,
                        _ => 0,
                    };
                    (rank, *language == 0x409, text.clone())
                })
                .collect();
            choices.sort();
            choices.pop().map(|(_, _, text)| text).unwrap_or_default()
        };
        let family = pick(1);
        let style_name = pick(2);
        // _hook_face: name ID 1 platform 0/3, maksimum (en-US, teks).
        let legacy_name = records
            .iter()
            .filter(|(platform, _, _, id, _)| *id == 1 && matches!(platform, 0 | 3))
            .map(|(_, _, language, _, text)| (*language == 0x409, text.clone()))
            .max()
            .map(|(_, text)| text)
            .unwrap_or_else(|| family.clone());
        let (ascent, descent) = match table(b"OS/2") {
            Some((offset, length)) if length >= 78 && units > 0.0 => (
                be_u16(&data, offset + 74).unwrap_or(0) as f64 * 1000.0 / units,
                be_u16(&data, offset + 76).unwrap_or(0) as f64 * 1000.0 / units,
            ),
            _ => match table(b"hhea") {
                Some((offset, _)) if units > 0.0 => (
                    be_i16(&data, offset + 4).unwrap_or(0) as f64 * 1000.0 / units,
                    (be_i16(&data, offset + 6).unwrap_or(0) as f64).abs() * 1000.0 / units,
                ),
                _ => (1000.0, 200.0),
            },
        };
        let full_name = format!("{family} {style_name}").to_lowercase();
        let safety = if ["bold", "black", "heavy"]
            .iter()
            .any(|word| full_name.contains(word))
        {
            0.0
        } else {
            0.04
        };
        // cmap: utamakan Unicode penuh (3,10)/(0,*) lalu BMP (3,1).
        let (mut cmap_offset, mut cmap_format, mut cmap_symbol) = (0usize, 0u16, false);
        if let Some((cmap, _)) = table(b"cmap") {
            let count = be_u16(&data, cmap + 2).unwrap_or(0) as usize;
            let mut best: Option<(u8, usize, u16, bool)> = None;
            for i in 0..count {
                let record = cmap + 4 + i * 8;
                let (Some(platform), Some(encoding), Some(offset)) = (
                    be_u16(&data, record),
                    be_u16(&data, record + 2),
                    be_u32(&data, record + 4).map(|v| v as usize),
                ) else {
                    continue;
                };
                let Some(format) = be_u16(&data, cmap + offset) else {
                    continue;
                };
                if !matches!(format, 0 | 4 | 6 | 12) {
                    continue;
                }
                let rank = match (platform, encoding) {
                    (3, 10) => 7,
                    (0, 6) => 6,
                    (0, 4) => 5,
                    (0, _) => 4,
                    (3, 1) => 3,
                    (1, 0) => 2,
                    (3, 0) => 1,
                    _ => 0,
                };
                let candidate = (rank, cmap + offset, format, (platform, encoding) == (3, 0));
                if best.is_none_or(|current| candidate.0 > current.0) {
                    best = Some(candidate);
                }
            }
            if let Some((_, offset, format, symbol)) = best {
                cmap_offset = offset;
                cmap_format = format;
                cmap_symbol = symbol;
            }
        }
        let num_hmetrics = table(b"hhea")
            .and_then(|(offset, _)| be_u16(&data, offset + 34))
            .unwrap_or(0) as usize;
        let mut kern = HashMap::new();
        if let Some((offset, _)) = table(b"kern") {
            parse_kern(&data, offset, &mut kern);
        }
        Ok(FontFace {
            data,
            tables,
            units,
            family,
            style_name,
            legacy_name,
            ascent,
            descent,
            safety,
            cmap_offset,
            cmap_format,
            cmap_symbol,
            num_hmetrics,
            kern,
        })
    }

    fn glyph_index(&self, codepoint: u32) -> u16 {
        let direct = self.glyph_index_raw(codepoint);
        if direct == 0 && self.cmap_symbol && codepoint < 0xF000 {
            return self.glyph_index_raw(codepoint + 0xF000);
        }
        direct
    }

    fn glyph_index_raw(&self, codepoint: u32) -> u16 {
        let data = &self.data;
        let base = self.cmap_offset;
        if base == 0 {
            return 0;
        }
        match self.cmap_format {
            0 => {
                if codepoint < 256 {
                    data.get(base + 6 + codepoint as usize)
                        .copied()
                        .unwrap_or(0) as u16
                } else {
                    0
                }
            }
            6 => {
                let first = be_u16(data, base + 6).unwrap_or(0) as u32;
                let count = be_u16(data, base + 8).unwrap_or(0) as u32;
                if (first..first + count).contains(&codepoint) {
                    be_u16(data, base + 10 + (codepoint - first) as usize * 2).unwrap_or(0)
                } else {
                    0
                }
            }
            4 => {
                if codepoint > 0xFFFF {
                    return 0;
                }
                let seg_count = be_u16(data, base + 6).unwrap_or(0) as usize / 2;
                let end_codes = base + 14;
                let start_codes = end_codes + seg_count * 2 + 2;
                let deltas = start_codes + seg_count * 2;
                let range_offsets = deltas + seg_count * 2;
                for i in 0..seg_count {
                    let end = be_u16(data, end_codes + i * 2).unwrap_or(0) as u32;
                    if codepoint > end {
                        continue;
                    }
                    let start = be_u16(data, start_codes + i * 2).unwrap_or(0) as u32;
                    if codepoint < start {
                        return 0;
                    }
                    let delta = be_i16(data, deltas + i * 2).unwrap_or(0) as i32;
                    let range_offset = be_u16(data, range_offsets + i * 2).unwrap_or(0) as usize;
                    if range_offset == 0 {
                        return ((codepoint as i32 + delta) & 0xFFFF) as u16;
                    }
                    let glyph_at =
                        range_offsets + i * 2 + range_offset + (codepoint - start) as usize * 2;
                    let glyph = be_u16(data, glyph_at).unwrap_or(0);
                    return if glyph == 0 {
                        0
                    } else {
                        ((glyph as i32 + delta) & 0xFFFF) as u16
                    };
                }
                0
            }
            12 => {
                let groups = be_u32(data, base + 12).unwrap_or(0) as usize;
                let (mut low, mut high) = (0usize, groups);
                while low < high {
                    let mid = (low + high) / 2;
                    let record = base + 16 + mid * 12;
                    let start = be_u32(data, record).unwrap_or(0);
                    let end = be_u32(data, record + 4).unwrap_or(0);
                    if codepoint < start {
                        high = mid;
                    } else if codepoint > end {
                        low = mid + 1;
                    } else {
                        let glyph = be_u32(data, record + 8).unwrap_or(0);
                        return (glyph + codepoint - start) as u16;
                    }
                }
                0
            }
            _ => 0,
        }
    }

    fn advance(&self, glyph: u16) -> f64 {
        let Some((hmtx, _)) = self.tables.get(b"hmtx").copied() else {
            return 0.0;
        };
        if self.num_hmetrics == 0 || self.units <= 0.0 {
            return 0.0;
        }
        let index = (glyph as usize).min(self.num_hmetrics - 1);
        be_u16(&self.data, hmtx + index * 4).unwrap_or(0) as f64 * 1000.0 / self.units
    }

    fn kerning(&self, left: u16, right: u16) -> f64 {
        self.kern.get(&(left, right)).copied().unwrap_or(0) as f64 * 1000.0
            / if self.units > 0.0 { self.units } else { 1000.0 }
    }

    /// Padanan `font.getlength` ukuran 1000px (advance + kern tabel).
    fn getlength(&self, text: &str) -> f64 {
        let mut total = 0.0;
        let mut previous: Option<u16> = None;
        for c in text.chars() {
            let glyph = self.glyph_index(c as u32);
            if let Some(prev) = previous {
                total += self.kerning(prev, glyph);
            }
            total += self.advance(glyph);
            previous = Some(glyph);
        }
        total
    }

    /// Bbox tinta satu glyph dalam unit 1000px, relatif baseline:
    /// (x_min, -y_max, x_max, -y_min). None = glyph kosong (spasi).
    fn glyph_bbox(&self, glyph: u16) -> Option<(f64, f64, f64, f64)> {
        let scale = 1000.0 / if self.units > 0.0 { self.units } else { 1000.0 };
        if let (Some((glyf, _)), Some((loca, _)), Some((head, _))) = (
            self.tables.get(b"glyf").copied(),
            self.tables.get(b"loca").copied(),
            self.tables.get(b"head").copied(),
        ) {
            let long = be_i16(&self.data, head + 50).unwrap_or(0) != 0;
            let offset_at = |index: usize| -> Option<usize> {
                if long {
                    be_u32(&self.data, loca + index * 4).map(|v| v as usize)
                } else {
                    be_u16(&self.data, loca + index * 2).map(|v| v as usize * 2)
                }
            };
            let start = offset_at(glyph as usize)?;
            let end = offset_at(glyph as usize + 1)?;
            if start >= end {
                return None;
            }
            let glyph_at = glyf + start;
            return Some((
                be_i16(&self.data, glyph_at + 2)? as f64 * scale,
                -(be_i16(&self.data, glyph_at + 8)? as f64) * scale,
                be_i16(&self.data, glyph_at + 6)? as f64 * scale,
                -(be_i16(&self.data, glyph_at + 4)? as f64) * scale,
            ));
        }
        // CFF/CFF2 tanpa glyf: bbox global head (kotak lebih longgar).
        let (head, _) = self.tables.get(b"head").copied()?;
        Some((
            be_i16(&self.data, head + 36)? as f64 * scale,
            -(be_i16(&self.data, head + 42)? as f64) * scale,
            be_i16(&self.data, head + 40)? as f64 * scale,
            -(be_i16(&self.data, head + 38)? as f64) * scale,
        ))
    }

    /// Padanan `font.getbbox(text, anchor="ls")` ukuran 1000px.
    fn getbbox(&self, text: &str) -> (f64, f64, f64, f64) {
        let mut pen = 0.0;
        let mut previous: Option<u16> = None;
        let mut union: Option<(f64, f64, f64, f64)> = None;
        for c in text.chars() {
            let glyph = self.glyph_index(c as u32);
            if let Some(prev) = previous {
                pen += self.kerning(prev, glyph);
            }
            let is_cff = !self.tables.contains_key(b"glyf");
            if !(is_cff && c == ' ') {
                if let Some((x0, y0, x1, y1)) = self.glyph_bbox(glyph) {
                    let placed = (pen + x0, y0, pen + x1, y1);
                    union = Some(match union {
                        None => placed,
                        Some((a, b, c2, d)) => (
                            a.min(placed.0),
                            b.min(placed.1),
                            c2.max(placed.2),
                            d.max(placed.3),
                        ),
                    });
                }
            }
            pen += self.advance(glyph);
            previous = Some(glyph);
        }
        union.unwrap_or((0.0, 0.0, 0.0, 0.0))
    }
}

fn parse_kern(data: &[u8], offset: usize, kern: &mut HashMap<(u16, u16), i16>) {
    // Format Microsoft (version u16 0) dan Apple (version u32 1.0).
    let apple = be_u32(data, offset) == Some(0x0001_0000);
    let (count, mut subtable) = if apple {
        (be_u32(data, offset + 4).unwrap_or(0) as usize, offset + 8)
    } else {
        (be_u16(data, offset + 2).unwrap_or(0) as usize, offset + 4)
    };
    for _ in 0..count.min(64) {
        let (length, coverage, pairs_at) = if apple {
            let length = be_u32(data, subtable).unwrap_or(0) as usize;
            let coverage = be_u16(data, subtable + 4).unwrap_or(0);
            (length, coverage, subtable + 8)
        } else {
            let length = be_u16(data, subtable + 2).unwrap_or(0) as usize;
            let coverage = be_u16(data, subtable + 4).unwrap_or(0);
            (length, coverage, subtable + 6)
        };
        if length < 6 {
            break;
        }
        // Format 0 = byte tinggi coverage (MS) / rendah (Apple);
        // bit horizontal: MS 0x0001, Apple 0x8000.
        let format = if apple {
            coverage & 0xFF
        } else {
            coverage >> 8
        };
        let horizontal = if apple {
            coverage & 0x8000 != 0
        } else {
            coverage & 0x0001 != 0
        };
        if format == 0 && horizontal {
            let pairs = be_u16(data, pairs_at).unwrap_or(0) as usize;
            for i in 0..pairs {
                let record = pairs_at + 8 + i * 6;
                if let (Some(left), Some(right), Some(value)) = (
                    be_u16(data, record),
                    be_u16(data, record + 2),
                    be_i16(data, record + 4),
                ) {
                    kern.insert((left, right), value);
                }
            }
        }
        subtable += length;
    }
}

/// Padanan `_hook_font`: face bold/black/heavy non-italic family
/// pilihan, fallback arialbd. Di-cache per family seperti lru_cache.
fn hook_font(family: &str) -> Result<Arc<FontFace>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<FontFace>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(face) = cache.lock().unwrap().get(family) {
        return Ok(face.clone());
    }
    let face = hook_font_uncached(family)?;
    // Batas cache (aturan leak Sul): family dari input user, tanpa batas
    // = tumbuh selamanya. Penuh -> kosongkan, isi ulang seperlunya.
    let mut guard = cache.lock().unwrap();
    if guard.len() >= 32 {
        guard.clear();
    }
    guard.insert(family.to_string(), face.clone());
    Ok(face)
}

fn hook_font_uncached(family: &str) -> Result<Arc<FontFace>> {
    if let Some((_, filename)) = FONTS.iter().find(|(name, _)| *name == family) {
        if family.contains("Black") {
            let path = find_font_file(filename)
                .ok_or_else(|| Error::Runtime(format!("{filename}: cannot open resource")))?;
            return Ok(Arc::new(FontFace::load(&path)?));
        }
    }
    let paths = font_files(&[family.to_string()]);
    let mut fonts: Vec<FontFace> = Vec::new();
    for path in &paths {
        fonts.push(FontFace::load(path)?);
    }
    if let Some(index) = fonts
        .iter()
        .position(|font| casefold(&font.style_name) == "bold")
    {
        return Ok(Arc::new(fonts.into_iter().nth(index).unwrap()));
    }
    if let Some(index) = fonts.iter().position(|font| {
        let full = format!("{} {}", font.family, font.style_name).to_lowercase();
        ["bold", "black", "heavy"].iter().any(|w| full.contains(w))
            && !["italic", "oblique"]
                .iter()
                .any(|w| font.style_name.to_lowercase().contains(w))
    }) {
        return Ok(Arc::new(fonts.into_iter().nth(index).unwrap()));
    }
    if !fonts.is_empty() {
        return Ok(Arc::new(fonts.into_iter().next().unwrap()));
    }
    let path = find_font_file("arialbd.ttf")
        .ok_or_else(|| Error::Runtime("arialbd.ttf: cannot open resource".into()))?;
    Ok(Arc::new(FontFace::load(&path)?))
}

/// Family legacy + metrik Windows libass/DirectWrite, unit 1000px:
/// (nama, ascent, descent, safety).
pub fn hook_face(family: &str) -> Result<(String, f64, f64, f64)> {
    let font = hook_font(family)?;
    Ok((
        font.legacy_name.clone(),
        font.ascent,
        font.descent,
        font.safety,
    ))
}

#[derive(Debug, Clone, PartialEq)]
pub struct HookLine {
    pub text: String,
    pub anchor: i64,
    pub x: f64,
    pub y: f64,
}

/// Baris terukur + persegi background disjoint, piksel output.
/// `style` = hook style sudah merge default branding.
pub fn hook_layout(
    text: &str,
    style: &Value,
    w: i64,
    h: i64,
) -> Result<(Vec<HookLine>, Vec<[f64; 4]>)> {
    let font = hook_font(style["font"].as_str().unwrap_or("Arial"))?;
    Ok(hook_layout_with(text, style, w, h, &font))
}

fn hook_layout_with(
    text: &str,
    style: &Value,
    w: i64,
    h: i64,
    font: &FontFace,
) -> (Vec<HookLine>, Vec<[f64; 4]>) {
    let (w, h) = (w as f64, h as f64);
    let scale = h / 1920.0;
    let size = num_or(style, "size", 84.0) * scale;
    let (ascent, descent, safety) = (font.ascent, font.descent, font.safety);
    let factor = size / (ascent + descent);
    let spacing = num_or(style, "letter_spacing", 0.0) * scale;
    let mut bounds_cache: HashMap<String, (f64, f64, f64, f64, f64)> = HashMap::new();
    let bounds = |value: &str,
                  cache: &mut HashMap<String, (f64, f64, f64, f64, f64)>|
     -> (f64, f64, f64, f64, f64) {
        if let Some(hit) = cache.get(value) {
            return *hit;
        }
        let extra = (value.chars().count().saturating_sub(1)) as f64 * spacing;
        let advance = font.getlength(value) * factor + extra;
        let (a, b, c, d) = font.getbbox(value);
        let result = (
            advance,
            0.0f64.min(a * factor),
            advance.max(c * factor + extra),
            b * factor,
            d * factor,
        );
        cache.insert(value.to_string(), result);
        result
    };
    let shape = style["shape"].as_str().unwrap_or("box");
    let boxed = matches!(
        shape,
        "box" | "block" | "sticker" | "banner" | "bubble" | "marker" | "pill"
    );
    let pad = if boxed {
        size * (num_or(style, "padding", 0.08) + safety)
    } else {
        0.0
    };
    let width = (w * 0.86 - 2.0 * pad).max(1.0);
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut wrapped: Vec<String> = Vec::new();
    for paragraph in normalized.split('\n') {
        let mut line = String::new();
        for word in escape_text(paragraph)
            .split(is_py_ws)
            .filter(|s| !s.is_empty())
        {
            let candidate = py_strip(&format!("{line} {word}")).to_string();
            let measure = |value: &str, cache: &mut HashMap<String, (f64, f64, f64, f64, f64)>| {
                let b = bounds(value, cache);
                b.2 - b.1
            };
            if !line.is_empty() && measure(&candidate, &mut bounds_cache) > width {
                wrapped.push(line.clone());
                line = String::new();
            }
            let prefix = if line.is_empty() { "" } else { " " };
            for c in format!("{prefix}{word}").chars() {
                if !line.is_empty() && measure(&format!("{line}{c}"), &mut bounds_cache) > width {
                    wrapped.push(line.trim_end_matches(is_py_ws).to_string());
                    line = String::new();
                }
                line.push(c);
            }
        }
        wrapped.push(py_strip(&line).to_string());
    }
    let widths: Vec<f64> = wrapped
        .iter()
        .map(|line| {
            let b = bounds(line, &mut bounds_cache);
            b.2 - b.1
        })
        .collect();
    let block_width = widths.iter().copied().fold(f64::MIN, f64::max);
    let pitch = size + 2.0 * pad + num_or(style, "line_spacing", 0.0) * scale;
    let top = h * num_or(style, "y", 0.22) - (size + (wrapped.len() - 1) as f64 * pitch) / 2.0;
    let left = (w - block_width) / 2.0;
    let align = style["align"].as_str().unwrap_or("center");
    let anchor = match align {
        "left" => 4,
        "right" => 6,
        _ => 5,
    };
    let mut lines = Vec::new();
    let mut boxes: Vec<[f64; 4]> = Vec::new();
    for (index, (line, length)) in wrapped.iter().zip(widths.iter()).enumerate() {
        let y = top + index as f64 * pitch;
        let (advance, ink_left, _, ink_top, ink_bottom) = bounds(line, &mut bounds_cache);
        let line_left = match align {
            "left" => left,
            "right" => left + block_width - length,
            _ => (w - length) / 2.0,
        };
        let anchor_factor = match anchor {
            4 => 0.0,
            6 => 1.0,
            _ => 0.5,
        };
        let x = line_left - ink_left + advance * anchor_factor;
        lines.push(HookLine {
            text: line.clone(),
            anchor,
            x,
            y: y + size / 2.0,
        });
        let baseline = y + ascent * factor;
        boxes.push([
            line_left - pad,
            y.min(baseline + ink_top) - pad,
            line_left + length + pad,
            (y + size).max(baseline + ink_bottom) + pad,
        ]);
    }
    if matches!(shape, "block" | "sticker" | "banner" | "bubble" | "pill") {
        boxes = vec![[
            boxes.iter().map(|b| b[0]).fold(f64::MAX, f64::min),
            boxes.iter().map(|b| b[1]).fold(f64::MAX, f64::min),
            boxes.iter().map(|b| b[2]).fold(f64::MIN, f64::max),
            boxes.iter().map(|b| b[3]).fold(f64::MIN, f64::max),
        ]];
    }
    if shape == "banner" {
        boxes = vec![[0.0, boxes[0][1], w, boxes[0][3]]];
    } else if shape == "marker" {
        boxes = boxes
            .iter()
            .map(|[a, _, c, d]| [*a, d - size * 0.23, *c, *d])
            .collect();
    }
    (lines, if boxed { boxes } else { Vec::new() })
}

pub fn hook_rectangle(box_: [f64; 4], radius: f64) -> String {
    let [a, b, c, d] = box_;
    let r = (c - a).min(d - b) / 2.0 * radius;
    if r == 0.0 {
        return format!(
            "m {} {} l {} {} {} {} {} {}",
            py_g(a),
            py_g(b),
            py_g(c),
            py_g(b),
            py_g(c),
            py_g(d),
            py_g(a),
            py_g(d)
        );
    }
    let k = r * 0.55228475;
    format!(
        "m {} {} l {} {} b {} {} {} {} {} {} l {} {} b {} {} {} {} {} {} l {} {} b {} {} {} {} {} {} l {} {} b {} {} {} {} {} {}",
        py_g(a + r), py_g(b), py_g(c - r), py_g(b),
        py_g(c - r + k), py_g(b), py_g(c), py_g(b + r - k), py_g(c), py_g(b + r),
        py_g(c), py_g(d - r),
        py_g(c), py_g(d - r + k), py_g(c - r + k), py_g(d), py_g(c - r), py_g(d),
        py_g(a + r), py_g(d),
        py_g(a + r - k), py_g(d), py_g(a), py_g(d - r + k), py_g(a), py_g(d - r),
        py_g(a), py_g(b + r),
        py_g(a), py_g(b + r - k), py_g(a + r - k), py_g(b), py_g(a + r), py_g(b)
    )
}

pub fn hook_drawing(boxes: &[[f64; 4]], style: &Value, scale: f64) -> String {
    let mut drawing = boxes
        .iter()
        .map(|box_| hook_rectangle(*box_, num_or(style, "radius", 0.0)))
        .collect::<Vec<_>>()
        .join(" ");
    if style["shape"].as_str() == Some("bubble") && !boxes.is_empty() {
        let [a, _, c, d] = boxes[0];
        let tail = ((c - a) * 0.15).min(num_or(style, "size", 84.0) * scale * 0.35);
        let x = a + (c - a) * 0.22;
        drawing += &format!(
            " m {} {} l {} {} {} {}",
            py_g(x),
            py_g(d - 1.0),
            py_g(x),
            py_g(d + tail),
            py_g(x + tail),
            py_g(d - 1.0)
        );
    }
    drawing
}

/// Padanan `vfx.hook_slam_tags`, dipindah ke sini memutus sirkular.
pub fn hook_slam_tags(duration: f64) -> String {
    let enter = 0.35f64.min(duration / 2.0);
    let fade = enter.max(duration - 0.5);
    let mut tags = "\\fscx180\\fscy225\\blur8".to_string();
    for i in 1..=6 {
        let a = py_round(enter * 1000.0 * (i - 1) as f64 / 6.0);
        let b = py_round(enter * 1000.0 * i as f64 / 6.0);
        let motion = if i == 6 {
            0.0
        } else {
            2f64.powf(-10.0 * i as f64 / 6.0)
        };
        tags += &format!(
            "\\t({a},{b},\\fscx{}\\fscy{}\\blur{})",
            py_g(100.0 + 80.0 * motion),
            py_g(100.0 + 125.0 * motion),
            py_g(8.0 * motion)
        );
    }
    tags += &format!(
        "\\fad(0,{})\\t({},{},\\fscy145\\blur8)",
        py_round((duration - fade) * 1000.0),
        py_round(fade * 1000.0),
        py_round(duration * 1000.0)
    );
    // ponytail: libass tidak punya directional blur; stretch/blur +
    // ghost event mendekatinya, sama seperti asli.
    tags
}

pub fn seam_handle_settings(clip: &Value, branding: &Value) -> Value {
    let defaults = config::branding_defaults();
    let mut seam = defaults["seam_handle"].clone();
    if let Some(over) = branding.get("seam_handle").and_then(Value::as_object) {
        for (key, value) in over {
            seam[key] = value.clone();
        }
    }
    if seam["y"].is_null() {
        let template_id = clip
            .get("crop")
            .and_then(|crop| crop.get("template"))
            .and_then(Value::as_str);
        let seam_y = template_id.and_then(|tid| {
            config::layout_templates()
                .into_iter()
                .find(|t| t["id"] == tid)
                .and_then(|t| t["preview"].get("seam_y").cloned())
        });
        seam["y"] = seam_y
            .filter(|y| !y.is_null())
            .unwrap_or_else(|| json!(0.345));
    }
    seam
}

// ----------------------------------------------------------------- build ASS

#[derive(Default)]
pub struct BuildAssOptions<'a> {
    pub style: Option<&'a Value>,
    pub size: (i64, i64),
    pub hook: &'a str,
    pub hook_style: Option<&'a Value>,
    pub overlays: Option<&'a Value>,
    pub seam_handle: Option<&'a Value>,
    pub tracks: Option<&'a Value>,
    pub occurrences: Option<&'a Value>,
    pub hook_range: Option<&'a Value>,
}

impl BuildAssOptions<'_> {
    pub fn new() -> Self {
        BuildAssOptions {
            size: (1080, 1920),
            ..Default::default()
        }
    }
}

/// Metrik hook tetap untuk test/differential (padanan patch
/// `_hook_face`/`_hook_layout` di check.py).
struct HookOverride {
    face: String,
    lines: Vec<HookLine>,
    boxes: Vec<[f64; 4]>,
}

pub fn build_ass(
    words: &[Value],
    out_path: &Path,
    clip_start: f64,
    clip_end: f64,
    options: &BuildAssOptions,
) -> Result<usize> {
    let (text, count) = build_ass_text(words, clip_start, clip_end, options)?;
    std::fs::write(out_path, text).map_err(|error| Error::io(out_path, &error))?;
    Ok(count)
}

pub fn build_ass_text(
    words: &[Value],
    clip_start: f64,
    clip_end: f64,
    options: &BuildAssOptions,
) -> Result<(String, usize)> {
    build_ass_inner(words, clip_start, clip_end, options, None)
}

fn text_tracks(tracks: Option<&Value>) -> Vec<Value> {
    tracks
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|t| t.get("type").and_then(Value::as_str) == Some("text"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn build_ass_inner(
    words: &[Value],
    clip_start: f64,
    clip_end: f64,
    options: &BuildAssOptions,
    hook_override: Option<&HookOverride>,
) -> Result<(String, usize)> {
    let style = normalize_style(options.style)?;
    let size = options.size;
    let mut occurrence_boxes: Vec<(String, Value)> = Vec::new();
    let mut events: Vec<CaptionEvent> = Vec::new();
    let occurrences = options.occurrences.filter(|o| truthy(Some(o)));
    if let Some(occurrences) = occurrences {
        let tracks = text_tracks(options.tracks);
        let chunks = chunk_words(
            &local_words(words, clip_start, clip_end),
            num(style.get("max_words")) as i64,
            num(style.get("phrase_gap")),
            2.6,
            style.get("words"),
        );
        for (chunk_index, chunk) in chunks.iter().enumerate() {
            let entry = occurrences
                .get(py_str(chunk[0].get("occ")))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let matched = tracks.iter().enumerate().find(|(_, track)| {
                if let Some(track_id) = entry.get("track_id") {
                    py_eq(track.get("id"), Some(track_id))
                } else {
                    py_eq(track.get("speaker"), chunk[0].get("sp").or(Some(&json!(1))))
                }
            });
            if !tracks.is_empty() && matched.is_none_or(|(_, track)| truthy(track.get("muted"))) {
                continue;
            }
            let (rank, track) = matched
                .map(|(rank, track)| (rank as i64, track.clone()))
                .unwrap_or((0, json!({})));
            let mut current = style.clone();
            if truthy(track.get("color")) {
                current["color"] = track["color"].clone();
            }
            if let Some(entry_style) = entry.get("style") {
                merge_into(&mut current, entry_style);
            }
            let current = normalize_style(Some(&current))?;
            let mut chunk = chunk.clone();
            if entry.as_object().is_some_and(|o| !o.is_empty()) {
                let delta = num(entry.get("start")) - num(chunk[0].get("s"));
                for word in chunk.iter_mut() {
                    word["s"] = json!(num(word.get("s")) + delta);
                    word["e"] = json!(num(word.get("e")) + delta);
                }
            }
            let mut generated =
                caption_events(&chunk, 0.0, clip_end - clip_start, Some(&current), size)?;
            let has_entry = entry.as_object().is_some_and(|o| !o.is_empty());
            for event in generated.iter_mut() {
                if has_entry {
                    event.start = event.start.max(num(entry.get("start")));
                    event.end = event.end.min(num(entry.get("end")));
                } else if chunk_index + 1 < chunks.len() {
                    event.end = event
                        .end
                        .min(event.start.max(num(chunks[chunk_index + 1][0].get("s"))));
                }
                event.layer = 50 - rank;
            }
            generated.retain(|event| event.end > event.start);
            if has_entry {
                if let Some(last) = generated.last_mut() {
                    last.end = num(entry.get("end"));
                }
            }
            let prefix = format!(
                "\\fn{}\\bord{}\\shad{}\\3c{}",
                current["font"].as_str().unwrap_or(""),
                py_g(num(current.get("outline")) * size.1 as f64 / 1920.0),
                py_g(num(current.get("shadow")) * size.1 as f64 / 1920.0),
                colour(&current["outline_color"])?
            );
            if current.get("active_mode").and_then(Value::as_str) == Some("box") {
                let name = format!("OccBox{chunk_index}");
                for event in generated.iter_mut() {
                    event.text = event.text.replace("\\rCapBox", &format!("\\r{name}"));
                }
                occurrence_boxes.push((name, current.clone()));
            }
            for event in generated.iter_mut() {
                event.text = format!(
                    "{{{prefix}}}{}",
                    insert_after_cap_reset(&event.text, &prefix)
                );
            }
            events.extend(generated);
        }
    } else if options.tracks.is_none() {
        events = caption_events(words, clip_start, clip_end, Some(&style), size)?;
    } else {
        let tracks = text_tracks(options.tracks);
        let chunks = chunk_words(
            words,
            num(style.get("max_words")) as i64,
            num(style.get("phrase_gap")),
            2.6,
            style.get("words"),
        );
        for (chunk_index, chunk) in chunks.iter().enumerate() {
            let speaker = chunk[0].get("sp").cloned().unwrap_or_else(|| json!(1));
            let matched = tracks
                .iter()
                .enumerate()
                .find(|(_, track)| py_eq(track.get("speaker"), Some(&speaker)));
            let Some((rank, track)) = matched else {
                continue;
            };
            if truthy(track.get("muted")) {
                continue;
            }
            let mut track_style = style.clone();
            if truthy(track.get("color")) {
                track_style["color"] = track["color"].clone();
            }
            for mut event in caption_events(chunk, clip_start, clip_end, Some(&track_style), size)?
            {
                if chunk_index + 1 < chunks.len() {
                    event.end = event.end.min(
                        event
                            .start
                            .max(num(chunks[chunk_index + 1][0].get("s")) - clip_start),
                    );
                }
                event.layer = 50 - rank as i64;
                events.push(event);
            }
        }
    }
    let (w, h) = size;
    let (wf, hf) = (w as f64, h as f64);
    let scale = hf / 1920.0;
    let header = ass_header(
        w,
        h,
        style["font"].as_str().unwrap_or(""),
        num(style.get("size")) * scale,
        &colour(&style["color"])?,
        &colour(&style["outline_color"])?,
        if truthy(style.get("bold")) { -1 } else { 0 },
        num(style.get("outline")) * scale,
        num(style.get("shadow")) * scale,
        py_round(wf * 0.04),
    );
    let mut lines: Vec<String> = vec![header.clone()];
    for (name, current) in &occurrence_boxes {
        let box_header = ass_header(
            w,
            h,
            current["font"].as_str().unwrap_or(""),
            num(current.get("size")) * scale,
            &colour(&current["color"])?,
            &colour(&current["active_color"])?,
            if truthy(current.get("bold")) { -1 } else { 0 },
            0.0,
            0.0,
            py_round(wf * 0.04),
        );
        let style_line = box_header
            .lines()
            .find(|line| line.starts_with("Style: Cap,"))
            .unwrap_or("");
        let mut fields: Vec<String> = style_line.split(',').map(str::to_string).collect();
        fields[0] = format!("Style: {name}");
        fields[15] = "3".into();
        fields[16] = py_g(num(current.get("size")) * scale * 0.09);
        lines[0] = lines[0].replace("[Events]", &format!("{}\n\n[Events]", fields.join(",")));
    }
    let seam_handle = options.seam_handle;
    let show_seam = seam_handle.is_some_and(|seam| {
        truthy(seam.get("enabled"))
            && !py_strip(seam.get("text").and_then(Value::as_str).unwrap_or("")).is_empty()
    });
    if show_seam {
        let seam = seam_handle_settings(&json!({}), &json!({"seam_handle": seam_handle.unwrap()}));
        config::validate_branding(&json!({"seam_handle": seam}), None)?;
        let tags = format!(
            "{{\\an5\\pos({},{})\\fnArial\\b1\\fs{}\\1c{}\\3c{}\\bord{}\\shad0}}",
            py_g(wf / 2.0),
            py_g(hf * num(seam.get("y"))),
            py_g(num(seam.get("size")) * scale),
            colour(&seam["color"])?,
            colour(&seam["outline"])?,
            py_g(5.0 * scale)
        );
        lines.push(format!(
            "Dialogue: 60,0:00:00.00,{},Cap,,0,0,0,,{tags}{}\n",
            ass_time(clip_end - clip_start),
            escape_text(seam["text"].as_str().unwrap_or(""))
        ));
    }
    if style.get("active_mode").and_then(Value::as_str) == Some("box") {
        let style_line = header
            .lines()
            .find(|line| line.starts_with("Style: Cap,"))
            .unwrap_or("");
        let mut fields: Vec<String> = style_line.split(',').map(str::to_string).collect();
        fields[0] = "Style: CapBox".into();
        fields[5] = colour(&style["active_color"])?;
        fields[15] = "3".into();
        fields[16] = py_g(num(style.get("size")) * scale * 0.09);
        fields[17] = "0".into();
        // Sama seperti asli: header mentah menggantikan lines[0]
        // (style OccBox ikut hilang bila keduanya aktif).
        lines[0] = header.replace("[Events]", &format!("{}\n\n[Events]", fields.join(",")));
    }
    let hook_style_input = options.hook_style.cloned().unwrap_or_else(|| json!({}));
    let show_hook = truthy(hook_style_input.get("enabled"))
        && !py_strip(options.hook).is_empty()
        && clip_end > clip_start;
    if show_hook {
        let defaults = config::branding_defaults();
        let mut hook_style = defaults["hook"].clone();
        merge_into(&mut hook_style, &hook_style_input);
        config::validate_branding(&json!({"hook": hook_style}), None)?;
        let font_size = num(hook_style.get("size")) * scale;
        let shape = hook_style["shape"].as_str().unwrap_or("box");
        let outline = if shape == "outline" {
            font_size * 0.08
        } else {
            0.0
        };
        let shadow = if shape == "none" { 2.0 * scale } else { 0.0 };
        let box_alpha = py_round((1.0 - num(hook_style.get("box_opacity"))) * 255.0);
        let box_color = format!("&H{box_alpha:02X}{}", &colour(&hook_style["box"])?[2..]);
        let (face, wrapped, boxes) = match hook_override {
            Some(over) => (over.face.clone(), over.lines.clone(), over.boxes.clone()),
            None => {
                let font = hook_font(hook_style["font"].as_str().unwrap_or("Arial"))?;
                let (wrapped, boxes) = hook_layout_with(options.hook, &hook_style, w, h, &font);
                (font.legacy_name.clone(), wrapped, boxes)
            }
        };
        let hook_line = format!(
            "Style: Hook,{face},{},{},{},&H000000&,{box_color},-1,0,0,0,100,100,{},0,1,{},{},5,{},{},0,1\n",
            py_g(font_size),
            colour(&hook_style["color"])?,
            colour(&hook_style["color"])?,
            py_g(num(hook_style.get("letter_spacing")) * scale),
            py_g(outline),
            py_g(shadow),
            py_round(wf * 0.07),
            py_round(wf * 0.07)
        );
        lines[0] = lines[0].replace("[Events]", &format!("{hook_line}\n[Events]"));
        let end = match options.hook_range {
            Some(range) => num(range.get("end")) - num(range.get("start")),
            None => num(hook_style.get("duration")).min(clip_end - clip_start),
        };
        let hook_anim = hook_style
            .get("animation")
            .and_then(Value::as_str)
            .filter(|anim| !anim.is_empty())
            .unwrap_or("none");
        let slam = hook_anim == "slam";
        let motion = if slam {
            hook_slam_tags(end)
        } else {
            String::new()
        };
        let tilt = num(hook_style.get("tilt"));
        let rotation = if tilt != 0.0 {
            format!(
                "\\org({},{})\\frz{}",
                py_g(wf / 2.0),
                py_g(hf * num(hook_style.get("y"))),
                py_g(tilt)
            )
        } else {
            String::new()
        };
        let hook_motion_tags = |px: f64, py: f64| -> String {
            match hook_anim {
                "bounce" => bounce_tags(px, py, 0.0),
                "pop" => format!(
                    "\\pos({},{})\\fad(80,150)\\fscx70\\fscy70\\t(0,180,\\fscx108\\fscy108)\\t(180,260,\\fscx100\\fscy100)",
                    py_g(px), py_g(py)
                ),
                "slide_up" => format!(
                    "\\move({},{},{},{},0,240)\\fad(120,150)",
                    py_g(px), py_g(py + hf * 0.04), py_g(px), py_g(py)
                ),
                "slide_down" => format!(
                    "\\move({},{},{},{},0,240)\\fad(120,150)",
                    py_g(px), py_g(py - hf * 0.04), py_g(px), py_g(py)
                ),
                "blur_in" => format!(
                    "\\pos({},{})\\blur12\\fad(180,150)\\t(0,260,\\blur0)",
                    py_g(px), py_g(py)
                ),
                "shake" => format!(
                    "\\pos({},{})\\fad(80,150)\\fscx114\\fscy114\\frz{}\\t(0,55,\\frz{})\\t(55,110,\\frz{})\\t(110,165,\\frz{})\\t(165,220,\\frz{}\\fscx100\\fscy100)",
                    py_g(px), py_g(py),
                    py_g(tilt - 4.0), py_g(tilt + 4.0), py_g(tilt - 3.0),
                    py_g(tilt + 2.0), py_g(tilt)
                ),
                _ => format!("\\pos({},{})\\fad(150,150)", py_g(px), py_g(py)),
            }
        };
        let mut boxes = boxes;
        if !boxes.is_empty() {
            let mut drawing_position = "\\an7\\pos(0,0)\\fad(150,150)".to_string();
            if matches!(
                hook_anim,
                "bounce" | "pop" | "slide_up" | "slide_down" | "blur_in" | "shake"
            ) {
                let (center_x, center_y) = (wf / 2.0, hf * num(hook_style.get("y")));
                boxes = boxes
                    .iter()
                    .map(|[a, b, c, d]| [a - center_x, b - center_y, c - center_x, d - center_y])
                    .collect();
                drawing_position = format!("\\an7{}", hook_motion_tags(center_x, center_y));
            }
            let drawing = hook_drawing(&boxes, &hook_style, scale);
            let tags = format!(
                "{{{drawing_position}\\bord0\\shad0\\1c{}\\1a&H{box_alpha:02X}&{rotation}\\p1}}",
                colour(&hook_style["box"])?
            );
            lines.push(format!(
                "Dialogue: 51,0:00:00.00,{},Hook,,0,0,0,,{tags}{drawing}\n",
                ass_time(end)
            ));
        }
        for line in &wrapped {
            // libass memasukkan satu advance Spacing ekor pada anchor
            // tengah/kanan.
            let spacing_comp = num(hook_style.get("letter_spacing"))
                * scale
                * match line.anchor {
                    4 => 0.0,
                    6 => 1.0,
                    _ => 0.5,
                };
            let x = line.x + spacing_comp;
            let y = line.y;
            if slam {
                let base = format!(
                    "\\an{}\\org({},{})\\q2\\bord{}\\3c&H0E0F10&\\4c&H3399FF&\\shad{}",
                    line.anchor,
                    py_g(wf / 2.0),
                    py_g(hf * num(hook_style.get("y"))),
                    py_g(font_size * 0.09),
                    py_g(3.0 * scale)
                );
                for (ghost, offset) in [(1i64, -12.0f64), (2, 12.0)] {
                    for (a, b) in [
                        (0.0, 0.35f64.min(end / 2.0)),
                        ((0.35f64.min(end / 2.0)).max(end - 0.5), end),
                    ] {
                        let tags = if a == 0.0 {
                            format!(
                                "{{{base}\\pos({},{})\\alpha&HD0&\\blur5{motion}}}",
                                py_g(x),
                                py_g(y + offset * scale)
                            )
                        } else {
                            format!(
                                "{{{base}\\pos({},{})\\alpha&HD0&\\blur5\\fad(0,{})}}",
                                py_g(x),
                                py_g(y + offset * scale),
                                py_round((b - a) * 1000.0)
                            )
                        };
                        lines.push(format!(
                            "Dialogue: {},{},{},Hook,,0,0,0,,{tags}{}\n",
                            48 + ghost,
                            ass_time(a),
                            ass_time(b),
                            line.text
                        ));
                    }
                }
                let tags = format!("{{{base}\\pos({},{}){rotation}{motion}}}", py_g(x), py_g(y));
                lines.push(format!(
                    "Dialogue: {},0:00:00.00,{},Hook,,0,0,0,,{tags}{}\n",
                    if boxes.is_empty() { 51 } else { 52 },
                    ass_time(end),
                    line.text
                ));
            } else if matches!(
                hook_anim,
                "bounce" | "pop" | "slide_up" | "slide_down" | "blur_in" | "shake"
            ) {
                let tags = format!(
                    "{{\\an{}{}\\q2{rotation}}}",
                    line.anchor,
                    hook_motion_tags(x, y)
                );
                lines.push(format!(
                    "Dialogue: {},0:00:00.00,{},Hook,,0,0,0,,{tags}{}\n",
                    if boxes.is_empty() { 51 } else { 52 },
                    ass_time(end),
                    line.text
                ));
            } else {
                let tags = format!(
                    "{{\\an{}\\pos({},{})\\fad(150,150)\\q2{rotation}}}",
                    line.anchor,
                    py_g(x),
                    py_g(y)
                );
                lines.push(format!(
                    "Dialogue: {},0:00:00.00,{},Hook,,0,0,0,,{tags}{}\n",
                    if boxes.is_empty() { 51 } else { 52 },
                    ass_time(end),
                    line.text
                ));
            }
        }
    }
    if let Some(range) = options.hook_range {
        let shift = num(range.get("start"));
        for line in lines.iter_mut() {
            if line.starts_with("Dialogue:") && line.contains(",Hook,") {
                let mut fields: Vec<String> = line.splitn(10, ',').map(str::to_string).collect();
                if fields.len() == 10 {
                    let shifted = |value: &str| -> String {
                        let parts: Vec<f64> = value
                            .split(':')
                            .map(|part| part.parse().unwrap_or(0.0))
                            .collect();
                        ass_time(parts[0] * 3600.0 + parts[1] * 60.0 + parts[2] + shift)
                    };
                    fields[1] = shifted(&fields[1].clone());
                    fields[2] = shifted(&fields[2].clone());
                    *line = fields.join(",");
                }
            }
        }
    }
    let overlays = options
        .overlays
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let text_count = overlays
        .iter()
        .filter(|item| item.get("kind").and_then(Value::as_str) == Some("text"))
        .count();
    for (z, item) in overlays.iter().enumerate() {
        if item.get("kind").and_then(Value::as_str) != Some("text") {
            continue;
        }
        let opacity = num_or(item, "opacity", 1.0);
        let alpha = if opacity < 1.0 {
            format!("\\alpha&H{:02X}&", py_round((1.0 - opacity) * 255.0))
        } else {
            String::new()
        };
        let font = item
            .get("font")
            .filter(|font| truthy(Some(font)))
            .map(|font| format!("\\fn{}", font.as_str().unwrap_or("")))
            .unwrap_or_default();
        let tags = format!(
            "{{\\an5\\pos({},{})\\fs{}\\c{}{font}{alpha}}}",
            py_g(wf * num(item.get("x"))),
            py_g(hf * num(item.get("y"))),
            py_g(num(item.get("size")) * scale),
            colour(item.get("color").unwrap_or(&json!("#FFFFFF")))?
        );
        lines.push(format!(
            "Dialogue: {},{},{},Cap,,0,0,0,,{tags}{}\n",
            10 + z,
            ass_time(num(item.get("start"))),
            ass_time(num(item.get("end"))),
            escape_text(item.get("text").and_then(Value::as_str).unwrap_or(""))
        ));
    }
    for event in &events {
        // libass membuang event sesudah event nol-panjang (start == end
        // setelah pembulatan), menyembunyikan hook.
        if ass_time(event.end) == ass_time(event.start) {
            continue;
        }
        lines.push(format!(
            "Dialogue: {},{},{},Cap,,0,0,0,,{}\n",
            event.layer,
            ass_time(event.start),
            ass_time(event.end),
            event.text
        ));
    }
    let count = events.len() + text_count + show_hook as usize + show_seam as usize;
    Ok((lines.join(""), count))
}

/// Regex `\\rCap(?!Box)` diganti dirinya + prefix.
fn insert_after_cap_reset(text: &str, prefix: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(index) = rest.find("\\rCap") {
        let after = &rest[index + 5..];
        out.push_str(&rest[..index + 5]);
        if !after.starts_with("Box") {
            out.push_str(prefix);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<Value> {
        ["MiXeD", "TWO", "THREE", "FOUR", "FiVe"]
            .iter()
            .enumerate()
            .map(|(i, w)| json!({"i": i, "w": w, "s": i as f64 * 0.3, "e": i as f64 * 0.3 + 0.2}))
            .collect()
    }

    fn mk_words(specs: &[(&str, f64, f64)]) -> Vec<Value> {
        specs
            .iter()
            .enumerate()
            .map(|(i, (w, s, e))| json!({"w": w, "s": s, "e": e, "i": i}))
            .collect()
    }

    #[test]
    fn chunk_selection_fixture_and_case() {
        let overrides = json!({"1": {"max_words": 2, "case": "lower"},
                               "2": {"max_words": 2, "case": "title"},
                               "3": {"case": "upper"}});
        let chunks = chunk_words(&fixture(), 1, 0.7, 2.6, Some(&overrides));
        let ids: Vec<Vec<i64>> = chunks
            .iter()
            .map(|c| c.iter().map(|w| w["i"].as_i64().unwrap()).collect())
            .collect();
        assert_eq!(ids, vec![vec![0], vec![1, 2], vec![3], vec![4]]);
        assert_eq!(
            ["as", "lower", "upper", "title"].map(|mode| caption_case("hELLo", mode)),
            ["hELLo", "hello", "HELLO", "Hello"]
        );
        assert_eq!(caption_case("\u{df}TRA\u{df}E", "title"), "Sstra\u{df}e");
        assert_eq!(caption_case("\u{1c6}UNGLE", "title"), "\u{1c5}ungle");
    }

    #[test]
    fn style_legacy_defaults_and_validation() {
        assert_eq!(
            normalize_style(Some(&json!({"uppercase": true}))).unwrap()["case"],
            "upper"
        );
        assert_eq!(default_style()["max_words"], 1);
        assert_eq!(normalize_style(Some(&json!({}))).unwrap()["max_words"], 3.0);
        assert_eq!(
            normalize_style(Some(&json!({"animation": "bounce"}))).unwrap()["animation"],
            "bounce"
        );
        assert_eq!(
            normalize_style(Some(&json!({}))).unwrap()["phrase_gap"],
            0.7
        );
        for invalid in [
            json!({"case": "bad"}),
            json!({"words": {"0": {"case": "bad"}}}),
            json!({"words": {"0": {"max_words": 0}}}),
            json!({"words": {"0": []}}),
            json!({"animation": "bogus"}),
            json!({"phrase_gap": 0.199}),
            json!({"phrase_gap": 2.001}),
            json!({"phrase_gap": "bad"}),
        ] {
            assert!(normalize_style(Some(&invalid)).is_err(), "{invalid}");
        }
        let legacy = caption_events(&fixture(), 0.0, 2.0, Some(&json!({})), (1080, 1920)).unwrap();
        let explicit = caption_events(
            &fixture(),
            0.0,
            2.0,
            Some(&json!({"max_words": 3, "uppercase": false})),
            (1080, 1920),
        )
        .unwrap();
        assert_eq!(legacy, explicit);
        let selected = caption_events(
            &fixture(),
            0.0,
            2.0,
            Some(
                &json!({"max_words": 1, "words": {"1": {"max_words": 2, "case": "lower"},
                                                   "2": {"max_words": 2, "case": "title"}}}),
            ),
            (1080, 1920),
        )
        .unwrap();
        assert_eq!(selected.len(), 5);
        assert!(selected[1].text.contains("two") && selected[1].text.contains("Three"));
    }

    #[test]
    fn phrase_gap_and_bounce() {
        let words = mk_words(&[("one", 0.0, 0.2), ("two", 0.7, 1.0)]);
        assert_eq!(chunk_words(&words, 3, 0.35, 2.6, None).len(), 2);
        assert_eq!(chunk_words(&words, 3, 0.7, 2.6, None).len(), 1);
        let split = caption_events(
            &words,
            0.0,
            2.0,
            Some(&json!({"phrase_gap": 0.35})),
            (1080, 1920),
        )
        .unwrap();
        assert!(!split[0].text.contains("two"));
        assert!(build_srt(&words, 0.0, 2.0, None, None, None)
            .unwrap()
            .contains("one two"));
        assert!(!build_srt(
            &words,
            0.0,
            2.0,
            Some(&json!({"phrase_gap": 0.35})),
            None,
            None
        )
        .unwrap()
        .contains("one two"));
        let bounce = "\\fscx100\\fscy100\\move(540,1537.6,540,1497.6,0,300)\\t(0,120,\\fscx112\\fscy112)\\t(120,220,\\fscx96\\fscy96)\\t(220,300,\\fscx100\\fscy100)";
        let fast = mk_words(&[
            ("0", 0.0, 0.05),
            ("1", 0.1, 0.15),
            ("2", 0.2, 0.25),
            ("3", 0.4, 0.45),
        ]);
        let events = caption_events(
            &fast,
            0.0,
            2.0,
            Some(&json!({"animation": "bounce", "max_words": 6})),
            (1080, 1920),
        )
        .unwrap();
        assert!(events[0].text.contains(bounce));
        assert_eq!(events[0].text.matches("\\fscx100\\fscy100").count(), 2);
        assert!(events[1]
            .text
            .contains("\\fscx110\\fscy110\\move(540,1524.27,540,1497.6,0,200)"));
        assert!(events[1].text.contains("\\t(0,20,\\fscx112\\fscy112)"));
        assert!(events[2].text.contains("\\fscx99.2\\fscy99.2"));
        assert!(events[3]
            .text
            .contains("\\fscx100\\fscy100\\pos(540,1497.6)"));
        let boxed = caption_events(
            &fast,
            0.0,
            2.0,
            Some(&json!({"animation": "bounce", "active_mode": "box", "max_words": 6})),
            (1080, 1920),
        )
        .unwrap();
        assert!(boxed[0]
            .text
            .split("\\rCap")
            .skip(1)
            .all(|part| part.contains(bounce)));
    }

    #[test]
    fn events_timing_and_position() {
        assert_eq!(ass_time(3661.234), "1:01:01.23");
        let words = mk_words(&[
            ("hello", 10.0, 10.4),
            ("world", 10.4, 10.8),
            ("again", 11.6, 12.0),
        ]);
        let events = caption_events(&words, 10.0, 14.0, None, (1080, 1920)).unwrap();
        assert_eq!(events.len(), 3);
        assert!(events[0].start.abs() < 1e-6);
        assert!(events
            .windows(2)
            .all(|pair| pair[0].end <= pair[1].start + 1e-6));
        assert!(events[0].text.contains("\\c&H00D7FF&") && events[0].text.contains("hello"));
        assert!(events[2].end <= 4.0 + 1e-6);
        let shifted = caption_events(
            &words,
            10.0,
            14.0,
            Some(&json!({"x": 0.25, "animation": "none"})),
            (1080, 1920),
        )
        .unwrap();
        assert!(shifted[0].text.contains("\\pos(270,1497.6)"));
        let clamped = caption_events(
            &words,
            10.0,
            14.0,
            Some(&json!({"x": -1, "position": 2, "animation": "none"})),
            (1080, 1920),
        )
        .unwrap();
        assert!(clamped[0].text.contains("\\pos(0,1920)"));
        let tight = mk_words(&[("a", 10.0, 10.3), ("b", 10.4, 10.6)]);
        let tail = caption_events(
            &tight,
            10.0,
            14.0,
            Some(&json!({"max_words": 1, "animation": "none"})),
            (1080, 1920),
        )
        .unwrap();
        assert!((tail[0].end - 0.4).abs() < 1e-6 && (tail[1].start - 0.4).abs() < 1e-6);
    }

    fn sha256_hex(data: &[u8]) -> String {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut state: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
            0x5be0cd19,
        ];
        let mut message = data.to_vec();
        let bit_len = (data.len() as u64) * 8;
        message.push(0x80);
        while message.len() % 64 != 56 {
            message.push(0);
        }
        message.extend_from_slice(&bit_len.to_be_bytes());
        for block in message.as_chunks::<64>().0 {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }
            let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
                state[0], state[1], state[2], state[3], state[4], state[5], state[6], state[7],
            );
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ (!e & g);
                let temp1 = h
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);
                h = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }
            for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
                *slot = slot.wrapping_add(value);
            }
        }
        state.iter().map(|v| format!("{v:08x}")).collect()
    }

    #[test]
    fn build_ass_counts_and_hook_hashes() {
        let words = mk_words(&[
            ("hello", 10.0, 10.4),
            ("world", 10.4, 10.8),
            ("again", 11.6, 12.0),
        ]);
        let (body, count) = build_ass_text(&words, 10.0, 14.0, &BuildAssOptions::new()).unwrap();
        assert_eq!(count, 3);
        assert_eq!(body.matches("Dialogue:").count(), 3);
        assert!(body.contains("PlayResY: 1920") && body.contains("Style: Cap"));
        // Hook mati/kosong: tanpa event Hook (tanpa ukur font).
        for hook_style in [json!({"enabled": false}), json!({"enabled": true})] {
            let hook = if hook_style["enabled"] == true {
                "  "
            } else {
                "Opening"
            };
            let options = BuildAssOptions {
                hook,
                hook_style: Some(&hook_style),
                ..BuildAssOptions::new()
            };
            let (body, _) = build_ass_text(&[], 0.0, 5.0, &options).unwrap();
            assert!(!body.contains("Style: Hook") && !body.contains("Dialogue:"));
        }
        // Event nol-panjang setelah pembulatan dibuang, count tetap.
        let zero = vec![
            json!({"w": "a", "s": 0.5, "e": 0.9}),
            json!({"w": "b", "s": 1.999, "e": 2.0}),
        ];
        let style = json!({"max_words": 1});
        let options = BuildAssOptions {
            style: Some(&style),
            ..BuildAssOptions::new()
        };
        let (body, count) = build_ass_text(&zero, 0.0, 2.0, &options).unwrap();
        assert_eq!(count, 2);
        assert_eq!(body.matches("Dialogue:").count(), 1);
        // Hash dengan metrik hook tetap; nilai check.py (f0af.../1b18...)
        // basi terhadap captions.py saat ini — Python asli menghasilkan
        // hash di bawah (terverifikasi differential).
        let hook_words = mk_words(&[("one", 0.0, 0.2), ("two", 0.7, 1.0)]);
        let over = HookOverride {
            face: "Arial".into(),
            lines: vec![HookLine {
                text: "Hook".into(),
                anchor: 5,
                x: 540.0,
                y: 422.4,
            }],
            boxes: vec![],
        };
        for (animation, digest) in [
            (
                "pop",
                "52ac17067020f4d7872db1cb2c90a8925efeed0a83bfec0845797efbe70196c3",
            ),
            (
                "slam",
                "08d3b8c287a4b0941ffee7390a25846195c6615e4d6e076816481303689d2f0a",
            ),
        ] {
            let style = json!({"animation": "pop", "max_words": 3});
            let hook_style =
                json!({"enabled": true, "animation": "slam", "shape": "none", "duration": 2});
            let options = BuildAssOptions {
                style: Some(&style),
                hook: if animation == "slam" { "Hook" } else { "" },
                hook_style: Some(&hook_style),
                ..BuildAssOptions::new()
            };
            let (body, _) = build_ass_inner(&hook_words, 0.0, 2.0, &options, Some(&over)).unwrap();
            assert_eq!(sha256_hex(body.as_bytes()), digest, "{animation}");
        }
        // Teks + kotak hook bounce bersamaan.
        let over_box = HookOverride {
            boxes: vec![[480.0, 380.0, 600.0, 460.0]],
            ..HookOverride {
                face: "Arial".into(),
                lines: vec![HookLine {
                    text: "Hook".into(),
                    anchor: 5,
                    x: 540.0,
                    y: 422.4,
                }],
                boxes: vec![],
            }
        };
        let hook_style = json!({"enabled": true, "animation": "bounce"});
        let options = BuildAssOptions {
            hook: "Hook",
            hook_style: Some(&hook_style),
            ..BuildAssOptions::new()
        };
        let (body, _) = build_ass_inner(&[], 0.0, 2.0, &options, Some(&over_box)).unwrap();
        let hook_bounce = "\\fscx100\\fscy100\\move(540,462.4,540,422.4,0,300)\\t(0,120,\\fscx112\\fscy112)\\t(120,220,\\fscx96\\fscy96)\\t(220,300,\\fscx100\\fscy100)";
        assert_eq!(body.matches(hook_bounce).count(), 2);
        assert!(body.contains("\\an7\\fscx100\\fscy100"));
    }

    #[test]
    fn effective_words_and_cuts_and_flatten() {
        let transcript = vec![
            json!({"i": 0, "w": "before", "s": 0, "e": 0.5}),
            json!({"i": 1, "w": "old", "s": 1, "e": 1.5}),
            json!({"i": 2, "w": "after", "s": 3, "e": 3.5}),
            json!({"i": 3, "w": "deleted", "s": 4, "e": 4.5}),
        ];
        let manual = json!([{"i": 1, "w": "EDIT", "s": 1.1, "e": 1.6}]);
        let result = effective_words(
            &transcript,
            Some(&manual),
            Some(&json!([1, 2])),
            Some(&json!([[4, 4.5]])),
        );
        let texts: Vec<&str> = result.iter().map(|w| w["w"].as_str().unwrap()).collect();
        assert_eq!(texts, ["before", "EDIT", "after"]);
        let close = vec![json!({"i": 9, "w": "near", "s": 1.67, "e": 1.9})];
        let mut with_close = transcript.clone();
        with_close.extend(close.clone());
        let result = effective_words(&with_close, Some(&manual), Some(&json!([1, 1.6])), None);
        assert!(!result.iter().any(|w| w["w"] == "near"));
        let cuts = validate_cuts(Some(&json!([[1, 2], [3, 4.5]])), 0.0, 10.0).unwrap();
        assert_eq!(cuts, vec![[1.0, 2.0], [3.0, 4.5]]);
        assert_eq!(removed_before(3.0, &cuts), 1.0);
        let remapped = remap_cuts(&mk_words(&[("a", 0.0, 0.5), ("b", 2.5, 2.9)]), &cuts);
        assert_eq!(remapped.len(), 2);
        assert_eq!(remapped[1]["s"], 1.5);
        assert!(validate_cuts(Some(&json!([[2, 1]])), 0.0, 10.0).is_err());
        assert!(validate_cuts(Some(&json!([[true, 2]])), 0.0, 10.0).is_err());
        let flat = flatten_words(&json!({"segments": [{"speaker": 2, "words": [
            {"w": " b ", "s": 0.5, "e": 0.8}, {"w": "a", "s": 0.1, "e": 0.4, "sp": 1}]}]}));
        assert_eq!(flat.len(), 2);
        assert_eq!(flat[0]["w"], "a");
        assert_eq!(flat[0]["speaker"], 1);
        assert_eq!(flat[1]["speaker"], 2);
        assert_eq!(flat[1]["i"], 1);
    }

    #[test]
    fn srt_occurrence_ranges() {
        let words = vec![
            json!({"i": 0, "w": "one", "s": 0, "e": 0.3, "occ": "s1:0"}),
            json!({"i": 1, "w": "two", "s": 1.0, "e": 1.3, "occ": "s1:1", "br": true}),
        ];
        let occurrences = json!({"s1:0": {"start": 0, "end": 0.5},
                                 "s1:1": {"start": 1, "end": 1.8, "track_id": "trk2"}});
        let tracks = json!([{"type": "text", "id": "trk1", "speaker": 1, "muted": false},
                            {"type": "text", "id": "trk2", "speaker": 2, "muted": false}]);
        let srt = build_srt(&words, 0.0, 2.0, None, Some(&occurrences), Some(&tracks)).unwrap();
        assert!(srt.contains("00:00:00,000 --> 00:00:00,500"));
        assert!(srt.contains("00:00:01,000 --> 00:00:01,800"));
    }

    #[test]
    fn py_g_matches_python() {
        for (value, expected) in [
            (540.0, "540"),
            (1497.6, "1497.6"),
            (0.00001, "1e-05"),
            (100000.0, "100000"),
            (1000000.0, "1e+06"),
            (1234567.0, "1.23457e+06"),
            (-0.0, "-0"),
            (0.5, "0.5"),
            (99.2, "99.2"),
        ] {
            assert_eq!(py_g(value), expected, "{value}");
        }
    }

    #[test]
    fn font_measure_dejavu_when_present() {
        let bold = Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf");
        if !bold.is_file() {
            return; // mesin Windows: font DejaVu belum tentu ada
        }
        let face = FontFace::load(bold).unwrap();
        assert_eq!(face.family, "DejaVu Sans");
        assert_eq!(face.style_name, "Bold");
        assert!(face.getlength("AV") > 0.0);
        assert!(face.getlength("WW") > face.getlength("ii"));
        let (a, b, c, d) = face.getbbox("Halo");
        assert!(a >= 0.0 && b < 0.0 && c > a && d >= 0.0);
        assert!(available_fonts().iter().any(|name| name == "DejaVu Sans"));
        assert!(font_files(&["DejaVu Sans".to_string()])
            .iter()
            .any(|path| path
                .file_name()
                .is_some_and(|name| name == "DejaVuSans-Bold.ttf")));
        let (name, ascent, descent, safety) = hook_face("DejaVu Sans").unwrap();
        assert_eq!(name, "DejaVu Sans");
        assert!(ascent + descent > 1000.0 && safety == 0.0);
        let defaults = config::branding_defaults();
        let mut style = defaults["hook"].clone();
        style["font"] = json!("DejaVu Sans");
        style["letter_spacing"] = json!(30);
        style["padding"] = json!(0.5);
        let (lines, boxes) = hook_layout(&"W".repeat(120), &style, 1080, 1920).unwrap();
        assert!(lines.len() > 2);
        assert!(boxes
            .iter()
            .all(|b| b[0] >= 1080.0 * 0.07 - 1e-6 && b[2] <= 1080.0 * 0.93 + 1e-6));
    }
}
