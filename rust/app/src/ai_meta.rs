//! Padanan `clipx/ai_meta.py`: tracking usage token AI, tarif/pricing,
//! preferensi hemat token, dan skill AI opsional tanpa batas jumlah.
//!
//! File di config dir (`storage.config_dir()` di pemanggil):
//! `ai-usage.json`, `ai-prefs.json`, `ai-skills.json` — format JSON,
//! urutan key, dan pesan error sama seperti aslinya. Write atomic
//! tmp+fsync+rename lewat `config::write_json_atomic`, error file
//! menyertakan path persis. Semua fungsi storage menerima `dir`
//! (padanan `storage.config_dir()` Python) supaya bisa dites di
//! folder sementara; koordinator meneruskan `state.storage.config_dir()`.

use std::path::Path;
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::config::{self, Error, Result};

pub const USAGE_FILE: &str = "ai-usage.json";
pub const PREFS_FILE: &str = "ai-prefs.json";
pub const SKILLS_FILE: &str = "ai-skills.json";
pub const SKILL_SCOPES: [&str; 5] = ["all", "analyze", "hook", "translate", "typos"];
pub const MAX_USAGE_EVENTS: usize = 5000;
pub const DEFAULT_USD_TO_IDR: f64 = 16300.0;

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tarif default per 1 juta token (USD), urutan sama `DEFAULT_PRICING`.
fn default_pricing() -> Vec<(&'static str, [f64; 3])> {
    vec![
        ("gpt-4o-mini", [0.15, 0.075, 0.60]),
        ("gpt-4o", [2.50, 1.25, 10.00]),
        ("gpt-4.1-mini", [0.40, 0.10, 1.60]),
        ("gemini-2.5-flash", [0.15, 0.0375, 0.60]),
        ("gemini-2.5-pro", [1.25, 0.3125, 10.00]),
        ("llama-3.3-70b-versatile", [0.59, 0.59, 0.79]),
        ("llama-3.1-8b-instant", [0.05, 0.05, 0.08]),
        ("deepseek-chat", [0.27, 0.07, 1.10]),
        ("claude-opus-5-5", [15.00, 1.50, 75.00]),
    ]
}

fn rate_json(rate: [f64; 3]) -> Value {
    json!({"input": rate[0], "cached": rate[1], "output": rate[2]})
}

// ------------------------------------------------------------ helper Python

/// Whitespace `str.strip()` Python (lebih luas dari `char::is_whitespace`).
fn py_strip(text: &str) -> &str {
    text.trim_matches(|c: char| {
        matches!(c,
            ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1f' | '\u{85}'
            | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}'
            | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
    })
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Truthiness Python untuk nilai JSON.
fn py_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `str(value)` Python untuk skalar JSON; container didekati repr-nya.
fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => py_number_str(n),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => py_repr(value),
    }
}

fn py_number_str(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    let v = n.as_f64().unwrap_or(0.0);
    // repr float Python: 1.0 -> "1.0", 1e16 -> "1e+16", 0.0001 -> "0.0001".
    if v == v.trunc() && v.abs() < 1e16 {
        format!("{v:.1}")
    } else {
        let text = format!("{v:e}");
        // Rust: "1e16" / "1.5e-5"; Python: "1e+16" / "1.5e-05" untuk
        // eksponen >= 16 atau <= -5, selain itu desimal biasa.
        let exp: i32 = text
            .rsplit('e')
            .next()
            .and_then(|e| e.parse().ok())
            .unwrap_or(0);
        if (-4..16).contains(&exp) {
            let mut plain = format!("{v:.15}");
            while plain.contains('.') && plain.ends_with('0') {
                plain.pop();
            }
            if plain.ends_with('.') {
                plain.push('0');
            }
            plain
        } else {
            let (mantissa, _) = text.split_once('e').unwrap();
            format!("{mantissa}e{exp:+03}")
        }
    }
}

/// repr() container Python secukupnya untuk `str()`/panjang karakter.
fn py_repr(value: &Value) -> String {
    match value {
        Value::String(s) => {
            let quote = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(quote);
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == quote => {
                        out.push('\\');
                        out.push(c);
                    }
                    c => out.push(c),
                }
            }
            out.push(quote);
            out
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(py_repr).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}: {}", py_repr(&Value::String(k.clone())), py_repr(v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        other => py_str(other),
    }
}

/// `int(value)` Python untuk nilai JSON (trunc float, bool 0/1, string
/// angka). String tidak valid -> Err seperti ValueError aslinya.
fn py_int(value: &Value) -> Result<i64> {
    match value {
        Value::Bool(b) => Ok(*b as i64),
        Value::Number(n) => Ok(n.as_f64().map(|v| v as i64).unwrap_or(0)),
        Value::String(s) => {
            let text = py_strip(s).replace('_', "");
            text.parse::<i64>().map_err(|_| {
                Error::value(format!(
                    "invalid literal for int() with base 10: {}",
                    py_repr(&Value::String(s.clone()))
                ))
            })
        }
        _ => Err(Error::value("int() argument must be a number or string")),
    }
}

/// `int(value or 0)` pola di usage_summary.
fn py_int_or_zero(value: Option<&Value>) -> Result<i64> {
    match value {
        Some(v) if py_truthy(v) => py_int(v),
        _ => Ok(0),
    }
}

/// Angka JSON (bukan bool) sebagai f64; None bila bukan angka.
fn as_number(value: &Value) -> Option<f64> {
    value.as_f64()
}

/// `round(x, digits)` Python: half-even pada nilai biner persis.
fn py_round(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse::<f64>().unwrap_or(value)
}

/// `_read_json`: file hilang/rusak/bukan UTF-8 -> fallback.
fn read_json(dir: &Path, name: &str, fallback: Value) -> Value {
    let path = dir.join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or(fallback),
        Err(_) => fallback,
    }
}

// ------------------------------------------------------------------- usage

struct UsageStore {
    usd_to_idr: f64,
    /// Tarif custom bersih, urutan file (key sudah di-strip).
    pricing: Vec<(String, [f64; 3])>,
    events: Vec<Value>,
}

fn rate_tuple(rate: &Map<String, Value>) -> Result<[f64; 3]> {
    let mut out = [0.0; 3];
    for (i, key) in ["input", "cached", "output"].iter().enumerate() {
        let value = rate.get(*key).cloned().unwrap_or(json!(0.0));
        match as_number(&value) {
            Some(v) if v.is_finite() && v >= 0.0 => out[i] = v,
            _ => return Err(Error::value(format!("Tarif '{key}' harus angka >= 0"))),
        }
    }
    Ok(out)
}

fn load_usage_store(dir: &Path) -> UsageStore {
    let raw = read_json(dir, USAGE_FILE, json!({}));
    let raw = raw.as_object().cloned().unwrap_or_default();
    let mut rate_idr = DEFAULT_USD_TO_IDR;
    if let Some(value) = raw.get("usd_to_idr") {
        if let Some(v) = as_number(value) {
            if v.is_finite() && v > 0.0 {
                rate_idr = v;
            }
        }
    }
    let mut pricing: Vec<(String, [f64; 3])> = Vec::new();
    if let Some(Value::Object(custom)) = raw.get("pricing") {
        for (key, value) in custom {
            let name = py_strip(key);
            if name.is_empty() {
                continue;
            }
            if let Value::Object(rate) = value {
                if let Ok(tuple) = rate_tuple(rate) {
                    // Dict Python: key dobel sesudah strip -> nilai baru,
                    // posisi lama.
                    if let Some(slot) = pricing.iter_mut().find(|(k, _)| k == name) {
                        slot.1 = tuple;
                    } else {
                        pricing.push((name.to_string(), tuple));
                    }
                }
            }
        }
    }
    let events = match raw.get("events") {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    UsageStore {
        usd_to_idr: rate_idr,
        pricing,
        events,
    }
}

fn write_usage_store(dir: &Path, store: &UsageStore) -> Result<()> {
    let mut pricing = Map::new();
    for (name, rate) in &store.pricing {
        pricing.insert(name.clone(), rate_json(*rate));
    }
    let data = json!({
        "usd_to_idr": store.usd_to_idr,
        "pricing": Value::Object(pricing),
        "events": store.events,
    });
    config::write_json_atomic(&dir.join(USAGE_FILE), &data)
}

fn match_rate(model: &str, custom: &[(String, [f64; 3])]) -> [f64; 3] {
    let norm = py_strip(model).to_lowercase();
    let tail = norm.rsplit('/').next().unwrap_or("").to_string();
    let defaults = default_pricing();
    let sources: [Vec<(String, [f64; 3])>; 2] = [
        custom.to_vec(),
        defaults.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
    ];
    for source in &sources {
        for probe in [&norm, &tail] {
            if let Some((_, rate)) = source.iter().find(|(k, _)| k == probe) {
                return *rate;
            }
        }
    }
    for source in &sources {
        // sorted(key=-len(key)) stabil: urutan asli untuk panjang sama.
        let mut order: Vec<usize> = (0..source.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(char_len(&source[i].0)));
        for i in order {
            let key = source[i].0.to_lowercase();
            if norm.contains(&key) || tail.contains(&key) {
                return source[i].1;
            }
        }
    }
    [0.0, 0.0, 0.0]
}

/// Baca usage token dari respons OpenAI-compatible; fallback estimasi
/// char/4. Padanan `extract_usage(data, messages, reply_text)`.
pub fn extract_usage(data: &Value, messages: &Value, reply_text: &str) -> Result<Value> {
    if let Some(usage) = data.get("usage").filter(|u| u.is_object()) {
        let inp = usage
            .get("prompt_tokens")
            .filter(|v| !v.is_null())
            .or_else(|| usage.get("input_tokens"));
        let out = usage
            .get("completion_tokens")
            .filter(|v| !v.is_null())
            .or_else(|| usage.get("output_tokens"));
        let details = usage.get("prompt_tokens_details").filter(|d| d.is_object());
        let mut cached = details
            .and_then(|d| d.get("cached_tokens"))
            .filter(|v| !v.is_null())
            .or_else(|| usage.get("prompt_cache_hit_tokens"));
        if cached.is_none_or(|v| v.is_null()) {
            cached = usage
                .get("cache_read_input_tokens")
                .filter(|v| py_truthy(v));
        }
        if let (Some(inp), Some(out)) = (inp, out) {
            if let (Some(_), Some(_)) = (as_number_or_bool(inp), as_number_or_bool(out)) {
                let i_val = py_int(inp)?.max(0);
                let c_raw = match cached {
                    Some(v) if py_truthy(v) => py_int(v)?,
                    _ => 0,
                };
                let c_val = c_raw.clamp(0, i_val);
                let o_val = py_int(out)?.max(0);
                return Ok(json!({
                    "input": i_val, "cached": c_val, "output": o_val, "estimated": false,
                }));
            }
        }
    }
    let mut in_chars: usize = 0;
    if let Value::Array(items) = messages {
        for message in items {
            if let Value::Object(map) = message {
                if let Some(content) = map.get("content").filter(|v| py_truthy(v)) {
                    in_chars += char_len(&py_str(content));
                }
            }
        }
    }
    Ok(json!({
        "input": in_chars.div_ceil(4).max(1),
        "cached": 0,
        "output": char_len(reply_text).div_ceil(4).max(1),
        "estimated": true,
    }))
}

/// isinstance(value, (int, float)) Python: bool termasuk.
fn as_number_or_bool(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(b) => Some(*b as i64 as f64),
        _ => value.as_f64(),
    }
}

/// Catat satu event usage. Padanan `record_usage(...)`.
pub fn record_usage(
    dir: &Path,
    model: &str,
    feature: &str,
    input_tokens: i64,
    cached_tokens: i64,
    output_tokens: i64,
    estimated: bool,
) -> Result<()> {
    let _guard = lock();
    let mut store = load_usage_store(dir);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    store.events.push(json!({
        "ts": now,
        "model": truncate_chars(if model.is_empty() { "unknown" } else { model }, 120),
        "feature": truncate_chars(if feature.is_empty() { "other" } else { feature }, 32),
        "input": input_tokens.max(0),
        "cached": cached_tokens.min(input_tokens).max(0),
        "output": output_tokens.max(0),
        "estimated": estimated,
    }));
    if store.events.len() > MAX_USAGE_EVENTS {
        let drop = store.events.len() - MAX_USAGE_EVENTS;
        store.events.drain(..drop);
    }
    write_usage_store(dir, &store)
}

/// Hapus semua event, tarif/kurs tetap. Balik `usage_summary("all")`.
pub fn reset_usage(dir: &Path) -> Result<Value> {
    {
        let _guard = lock();
        let mut store = load_usage_store(dir);
        store.events.clear();
        write_usage_store(dir, &store)?;
    }
    usage_summary(dir, "all")
}

/// Simpan kurs dan/atau tarif custom. `pricing` objek JSON
/// `{model: {input, cached, output}}` seperti body route asli.
/// Balik `usage_summary("all")`.
pub fn save_pricing(dir: &Path, usd_to_idr: Option<f64>, pricing: Option<&Value>) -> Result<Value> {
    {
        let _guard = lock();
        let mut store = load_usage_store(dir);
        if let Some(rate) = usd_to_idr {
            if !rate.is_finite() || rate <= 0.0 || rate > 1_000_000.0 {
                return Err(Error::value("Kurs USD -> IDR harus > 0"));
            }
            store.usd_to_idr = rate;
        }
        if let Some(pricing) = pricing {
            let Some(map) = pricing.as_object() else {
                return Err(Error::value("Daftar tarif tidak valid"));
            };
            if map.len() > 100 {
                return Err(Error::value("Daftar tarif tidak valid"));
            }
            let mut cleaned: Vec<(String, [f64; 3])> = Vec::new();
            for (name, rate) in map {
                let stripped = py_strip(name);
                let Some(rate_map) = rate.as_object() else {
                    return Err(Error::value("Nama model & tarif tidak valid"));
                };
                if stripped.is_empty() || char_len(stripped) > 120 {
                    return Err(Error::value("Nama model & tarif tidak valid"));
                }
                let tuple = rate_tuple(rate_map)?;
                if let Some(slot) = cleaned.iter_mut().find(|(k, _)| k == stripped) {
                    slot.1 = tuple;
                } else {
                    cleaned.push((stripped.to_string(), tuple));
                }
            }
            store.pricing = cleaned;
        }
        write_usage_store(dir, &store)?;
    }
    usage_summary(dir, "all")
}

/// Offset zona lokal (detik) pada instant `ts`. Unix: `localtime_r`
/// (hormati TZ); Windows: selisih GetLocalTime/GetSystemTime saat ini.
fn local_offset_secs(ts: i64) -> i64 {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct Tm {
            tm_sec: i32,
            tm_min: i32,
            tm_hour: i32,
            tm_mday: i32,
            tm_mon: i32,
            tm_year: i32,
            tm_wday: i32,
            tm_yday: i32,
            tm_isdst: i32,
            tm_gmtoff: i64,
            tm_zone: *const std::ffi::c_char,
        }
        extern "C" {
            fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
        }
        let mut tm = Tm {
            tm_sec: 0,
            tm_min: 0,
            tm_hour: 0,
            tm_mday: 0,
            tm_mon: 0,
            tm_year: 0,
            tm_wday: 0,
            tm_yday: 0,
            tm_isdst: 0,
            tm_gmtoff: 0,
            tm_zone: std::ptr::null(),
        };
        let ok = unsafe { !localtime_r(&ts, &mut tm).is_null() };
        if ok {
            return tm.tm_gmtoff;
        }
        0
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        #[allow(dead_code)]
        struct SystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        extern "system" {
            fn GetLocalTime(st: *mut SystemTime);
            fn GetSystemTime(st: *mut SystemTime);
        }
        fn wall_secs(st: &SystemTime) -> i64 {
            config::days_from_civil(st.year as i64, st.month as u32, st.day as u32) * 86_400
                + st.hour as i64 * 3600
                + st.minute as i64 * 60
                + st.second as i64
        }
        let _ = ts; // offset saat ini; beda hanya di hari transisi DST
        let mut local = SystemTime::default();
        let mut utc = SystemTime::default();
        unsafe {
            GetLocalTime(&mut local);
            GetSystemTime(&mut utc);
        }
        // Bulatkan ke menit: dua panggilan bisa beda <1 detik.
        ((wall_secs(&local) - wall_secs(&utc) + 30).div_euclid(60)) * 60
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = ts;
        0
    }
}

fn cutoff_ts(period: &str) -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    match period {
        "today" => {
            let offset = local_offset_secs(now);
            let local_day = (now + offset).div_euclid(86_400);
            let midnight = local_day * 86_400 - offset;
            // Offset bisa beda tepat di tengah malam (transisi DST).
            local_day * 86_400 - local_offset_secs(midnight)
        }
        "7d" => now - 7 * 86_400,
        "30d" => now - 30 * 86_400,
        _ => 0,
    }
}

/// Ringkasan usage per periode: `today` (tengah malam lokal), `7d`,
/// `30d`, `all`. Bentuk JSON sama `usage_summary` asli.
pub fn usage_summary(dir: &Path, period: &str) -> Result<Value> {
    if !matches!(period, "today" | "7d" | "30d" | "all") {
        return Err(Error::value("Periode harus today, 7d, 30d, atau all"));
    }
    let store = {
        let _guard = lock();
        load_usage_store(dir)
    };
    let cutoff = cutoff_ts(period);
    let rate_idr = store.usd_to_idr;

    let mut requests: i64 = 0;
    let mut input_tokens: i64 = 0;
    let mut cached_tokens: i64 = 0;
    let mut output_tokens: i64 = 0;
    let mut total_tokens: i64 = 0;
    let mut cost_usd_total = 0.0f64;
    let mut cost_idr_total = 0.0f64;
    let mut estimated_count: i64 = 0;

    struct ModelRow {
        model: String,
        requests: i64,
        input: i64,
        cached: i64,
        output: i64,
        total: i64,
        cost_usd: f64,
        cost_idr: f64,
    }
    struct FeatureRow {
        feature: String,
        requests: i64,
        total_tokens: i64,
    }
    let mut models: Vec<ModelRow> = Vec::new();
    let mut features: Vec<FeatureRow> = Vec::new();

    for event in &store.events {
        let Some(ev) = event.as_object() else {
            continue;
        };
        if py_int_or_zero(ev.get("ts"))? < cutoff {
            continue;
        }
        let model = match ev.get("model").filter(|v| py_truthy(v)) {
            Some(v) => py_str(v),
            None => "unknown".to_string(),
        };
        let feature = match ev.get("feature").filter(|v| py_truthy(v)) {
            Some(v) => py_str(v),
            None => "other".to_string(),
        };
        let inp = py_int_or_zero(ev.get("input"))?.max(0);
        let cac = py_int_or_zero(ev.get("cached"))?.clamp(0, inp);
        let out = py_int_or_zero(ev.get("output"))?.max(0);
        let estimated = ev.get("estimated").is_some_and(py_truthy);

        let rate = match_rate(&model, &store.pricing);
        let uncached = (inp - cac).max(0);
        let cost_usd =
            (uncached as f64 * rate[0] + cac as f64 * rate[1] + out as f64 * rate[2]) / 1_000_000.0;
        let cost_idr = cost_usd * rate_idr;

        requests += 1;
        input_tokens += inp;
        cached_tokens += cac;
        output_tokens += out;
        total_tokens += inp + out;
        cost_usd_total += cost_usd;
        cost_idr_total += cost_idr;
        if estimated {
            estimated_count += 1;
        }

        let row = match models.iter_mut().find(|r| r.model == model) {
            Some(row) => row,
            None => {
                models.push(ModelRow {
                    model: model.clone(),
                    requests: 0,
                    input: 0,
                    cached: 0,
                    output: 0,
                    total: 0,
                    cost_usd: 0.0,
                    cost_idr: 0.0,
                });
                models.last_mut().unwrap()
            }
        };
        row.requests += 1;
        row.input += inp;
        row.cached += cac;
        row.output += out;
        row.total += inp + out;
        row.cost_usd += cost_usd;
        row.cost_idr += cost_idr;

        let frow = match features.iter_mut().find(|r| r.feature == feature) {
            Some(row) => row,
            None => {
                features.push(FeatureRow {
                    feature: feature.clone(),
                    requests: 0,
                    total_tokens: 0,
                });
                features.last_mut().unwrap()
            }
        };
        frow.requests += 1;
        frow.total_tokens += inp + out;
    }

    // sorted Python stabil: seri -> urutan kemunculan pertama.
    models.sort_by(|a, b| b.total.cmp(&a.total).then(b.requests.cmp(&a.requests)));
    features.sort_by_key(|r| std::cmp::Reverse(r.total_tokens));

    let mut pricing = Map::new();
    for (name, rate) in default_pricing() {
        pricing.insert(name.to_string(), rate_json(rate));
    }
    let mut custom_pricing = Map::new();
    for (name, rate) in &store.pricing {
        // {**DEFAULT, **custom}: override posisi default, baru di belakang.
        pricing.insert(name.clone(), rate_json(*rate));
        custom_pricing.insert(name.clone(), rate_json(*rate));
    }

    Ok(json!({
        "period": period,
        "usd_to_idr": rate_idr,
        "pricing": Value::Object(pricing),
        "custom_pricing": Value::Object(custom_pricing),
        "totals": {
            "requests": requests,
            "input_tokens": input_tokens,
            "cached_tokens": cached_tokens,
            "output_tokens": output_tokens,
            "total_tokens": total_tokens,
            "cost_usd": py_round(cost_usd_total, 4),
            "cost_idr": py_round(cost_idr_total, 2),
            "estimated_count": estimated_count,
        },
        "by_model": models.iter().map(|r| json!({
            "model": r.model,
            "requests": r.requests,
            "input": r.input,
            "cached": r.cached,
            "output": r.output,
            "total": r.total,
            "cost_usd": py_round(r.cost_usd, 4),
            "cost_idr": py_round(r.cost_idr, 2),
        })).collect::<Vec<_>>(),
        "by_feature": features.iter().map(|r| json!({
            "feature": r.feature,
            "requests": r.requests,
            "total_tokens": r.total_tokens,
        })).collect::<Vec<_>>(),
    }))
}

// ------------------------------------------------------------------- prefs

pub fn ai_prefs_defaults() -> Value {
    json!({
        "auto_polish_hook": true,
        "hook_rounds": 2,
        "max_transcript_chars": 200_000,
        "slice_prompt_ranges": true,
    })
}

/// Padanan `validate_ai_prefs(data)`: gabung default + data, tolak key
/// asing dan tipe/nilai di luar rentang.
pub fn validate_ai_prefs(data: &Value) -> Result<Value> {
    let defaults = ai_prefs_defaults();
    let default_map = defaults.as_object().unwrap();
    let Some(map) = data.as_object() else {
        return Err(Error::value("Pengaturan AI tidak dikenal"));
    };
    if map.keys().any(|k| !default_map.contains_key(k)) {
        return Err(Error::value("Pengaturan AI tidak dikenal"));
    }
    let mut merged = default_map.clone();
    for (key, value) in map {
        merged.insert(key.clone(), value.clone());
    }
    for key in ["auto_polish_hook", "slice_prompt_ranges"] {
        if !merged[key].is_boolean() {
            return Err(Error::value(format!("{key} harus boolean")));
        }
    }
    // int Python: float 2.0 dan bool ditolak; as_i64 persis itu.
    match merged["hook_rounds"].as_i64() {
        Some(1) | Some(2) => {}
        _ => return Err(Error::value("hook_rounds harus 1 atau 2")),
    }
    match merged["max_transcript_chars"].as_i64() {
        Some(v) if (10_000..=400_000).contains(&v) => {}
        _ => {
            return Err(Error::value(
                "max_transcript_chars harus antara 10.000 dan 400.000",
            ))
        }
    }
    Ok(Value::Object(merged))
}

fn load_ai_prefs_unlocked(dir: &Path) -> Value {
    let raw = read_json(dir, PREFS_FILE, json!({}));
    let raw = if raw.is_object() { raw } else { json!({}) };
    validate_ai_prefs(&raw).unwrap_or_else(|_| ai_prefs_defaults())
}

/// Preferensi AI tersimpan; file rusak/invalid -> default.
pub fn load_ai_prefs(dir: &Path) -> Value {
    load_ai_prefs_unlocked(dir)
}

/// Terapkan patch ke prefs tersimpan, simpan atomic, balik hasil gabung.
pub fn save_ai_prefs(dir: &Path, patch: &Value) -> Result<Value> {
    let _guard = lock();
    let mut merged_input = load_ai_prefs_unlocked(dir)
        .as_object()
        .cloned()
        .unwrap_or_default();
    match patch.as_object() {
        Some(map) => {
            for (key, value) in map {
                merged_input.insert(key.clone(), value.clone());
            }
        }
        None => return Err(Error::value("Pengaturan AI tidak dikenal")),
    }
    let merged = validate_ai_prefs(&Value::Object(merged_input))?;
    config::write_json_atomic(&dir.join(PREFS_FILE), &merged)?;
    Ok(merged)
}

// ------------------------------------------------------------------ skills

fn clean_scope(scope: Option<&Value>) -> Result<Vec<String>> {
    let Some(scope) = scope.filter(|v| !v.is_null()) else {
        return Ok(vec!["all".to_string()]);
    };
    let Some(items) = scope.as_array().filter(|a| !a.is_empty()) else {
        return Err(Error::value("Cakupan skill wajib diisi"));
    };
    let mut cleaned: Vec<String> = Vec::new();
    for item in items {
        match item.as_str() {
            Some(name) if SKILL_SCOPES.contains(&name) => {
                if !cleaned.iter().any(|c| c == name) {
                    cleaned.push(name.to_string());
                }
            }
            _ => {
                return Err(Error::value(format!(
                    "Cakupan skill tidak valid: {}",
                    py_str(item)
                )))
            }
        }
    }
    if cleaned.iter().any(|c| c == "all") {
        Ok(vec!["all".to_string()])
    } else {
        Ok(cleaned)
    }
}

fn list_skills_unlocked(dir: &Path) -> Vec<Value> {
    let raw = read_json(dir, SKILLS_FILE, json!([]));
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(map) = item.as_object() else {
            continue;
        };
        let Some(id) = map.get("id").and_then(Value::as_str) else {
            continue;
        };
        let name = py_strip(&str_or_empty(map.get("name"))).to_string();
        let content = py_strip(&str_or_empty(map.get("content"))).to_string();
        if name.is_empty() || content.is_empty() {
            continue;
        }
        let scope_value = map.get("scope").filter(|v| py_truthy(v));
        let scope = clean_scope(scope_value).unwrap_or_else(|_| vec!["all".to_string()]);
        let enabled = map.get("enabled").is_none_or(py_truthy);
        let updated = str_or_empty(map.get("updated"));
        out.push(json!({
            "id": id,
            "name": truncate_chars(&name, 120),
            "enabled": enabled,
            "scope": scope,
            "content": truncate_chars(&content, 50_000),
            "approx_tokens": char_len(&content).div_ceil(4).max(1),
            "updated": updated,
        }));
    }
    out
}

/// `str(item.get(key) or "")` Python.
fn str_or_empty(value: Option<&Value>) -> String {
    match value.filter(|v| py_truthy(v)) {
        Some(v) => py_str(v),
        None => String::new(),
    }
}

/// Semua skill bersih dari `ai-skills.json` (entri rusak dilewati).
pub fn list_skills(dir: &Path) -> Vec<Value> {
    let _guard = lock();
    list_skills_unlocked(dir)
}

fn save_skills_unlocked(dir: &Path, items: &[Value]) -> Result<Vec<Value>> {
    let persisted: Vec<Value> = items
        .iter()
        .map(|skill| {
            json!({
                "id": skill["id"],
                "name": skill["name"],
                "enabled": skill["enabled"],
                "scope": skill["scope"],
                "content": skill["content"],
                "updated": skill["updated"],
            })
        })
        .collect();
    config::write_json_atomic(&dir.join(SKILLS_FILE), &Value::Array(persisted))?;
    Ok(list_skills_unlocked(dir))
}

fn new_skill_id() -> String {
    // uuid4().hex[:12] aslinya; di sini 48 bit dari waktu+pid+counter
    // di-hash (tanpa dep). Tabrakan praktis tidak terjadi untuk id lokal.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = nanos
        ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ n.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    // splitmix64
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    format!("{:012x}", x & 0xFFFF_FFFF_FFFF)
}

/// Buat skill baru, balik entri tersimpan (dengan `approx_tokens`).
/// `scope` None -> `["all"]`; selain itu array JSON scope.
pub fn create_skill(
    dir: &Path,
    name: &str,
    content: &str,
    enabled: bool,
    scope: Option<&Value>,
) -> Result<Value> {
    let clean_name = py_strip(name);
    let clean_content = py_strip(content);
    if clean_name.is_empty() || char_len(clean_name) > 120 {
        return Err(Error::value("Nama skill harus 1-120 karakter"));
    }
    if clean_content.is_empty() || char_len(clean_content) > 50_000 {
        return Err(Error::value("Isi instruksi skill harus 1-50.000 karakter"));
    }
    let entry = json!({
        "id": new_skill_id(),
        "name": clean_name,
        "enabled": enabled,
        "scope": clean_scope(scope)?,
        "content": clean_content,
        "updated": config::now_iso(),
    });
    let id = entry["id"].as_str().unwrap().to_string();
    let _guard = lock();
    let mut items = list_skills_unlocked(dir);
    items.push(entry);
    let saved = save_skills_unlocked(dir, &items)?;
    saved
        .into_iter()
        .find(|s| s["id"].as_str() == Some(id.as_str()))
        .ok_or_else(|| Error::value("Skill tidak ditemukan"))
}

/// Ubah skill; patch objek JSON, key null/absen diabaikan, key asing
/// diabaikan (sama aslinya). Tidak ditemukan -> "Skill tidak ditemukan".
pub fn update_skill(dir: &Path, sid: &str, patch: &Value) -> Result<Value> {
    let _guard = lock();
    let mut items = list_skills_unlocked(dir);
    let Some(target) = items
        .iter_mut()
        .find(|s| s["id"].as_str() == Some(sid))
        .and_then(Value::as_object_mut)
    else {
        return Err(Error::value("Skill tidak ditemukan"));
    };
    let empty = Map::new();
    let patch = patch.as_object().unwrap_or(&empty);
    if let Some(value) = patch.get("name").filter(|v| !v.is_null()) {
        let name = py_strip(&py_str(value)).to_string();
        if name.is_empty() || char_len(&name) > 120 {
            return Err(Error::value("Nama skill harus 1-120 karakter"));
        }
        target.insert("name".to_string(), json!(name));
    }
    if let Some(value) = patch.get("content").filter(|v| !v.is_null()) {
        let content = py_strip(&py_str(value)).to_string();
        if content.is_empty() || char_len(&content) > 50_000 {
            return Err(Error::value("Isi instruksi skill harus 1-50.000 karakter"));
        }
        target.insert("content".to_string(), json!(content));
    }
    if let Some(value) = patch.get("enabled").filter(|v| !v.is_null()) {
        target.insert("enabled".to_string(), json!(py_truthy(value)));
    }
    if let Some(value) = patch.get("scope").filter(|v| !v.is_null()) {
        target.insert("scope".to_string(), json!(clean_scope(Some(value))?));
    }
    target.insert("updated".to_string(), json!(config::now_iso()));
    let saved = save_skills_unlocked(dir, &items)?;
    saved
        .into_iter()
        .find(|s| s["id"].as_str() == Some(sid))
        .ok_or_else(|| Error::value("Skill tidak ditemukan"))
}

/// Hapus skill; tidak ditemukan -> "Skill tidak ditemukan".
pub fn delete_skill(dir: &Path, sid: &str) -> Result<()> {
    let _guard = lock();
    let items = list_skills_unlocked(dir);
    let next: Vec<Value> = items
        .iter()
        .filter(|s| s["id"].as_str() != Some(sid))
        .cloned()
        .collect();
    if next.len() == items.len() {
        return Err(Error::value("Skill tidak ditemukan"));
    }
    save_skills_unlocked(dir, &next)?;
    Ok(())
}

/// Blok prompt skill aktif untuk fitur (`analyze`/`hook`/`translate`/
/// `typos`); fitur lain atau tidak ada skill aktif -> string kosong.
pub fn build_skills_prompt(dir: &Path, feature: &str) -> String {
    if !matches!(feature, "analyze" | "hook" | "translate" | "typos") {
        return String::new();
    }
    let active: Vec<Value> = list_skills(dir)
        .into_iter()
        .filter(|skill| {
            skill["enabled"].as_bool() == Some(true)
                && skill["scope"].as_array().is_some_and(|scope| {
                    scope
                        .iter()
                        .any(|s| s.as_str() == Some("all") || s.as_str() == Some(feature))
                })
        })
        .collect();
    if active.is_empty() {
        return String::new();
    }
    let blocks: Vec<String> = active
        .iter()
        .map(|s| {
            format!(
                "### {}\n{}",
                s["name"].as_str().unwrap_or(""),
                s["content"].as_str().unwrap_or("")
            )
        })
        .collect();
    format!(
        "\n\n[User AI Skills — follow these style/editorial guidelines while strictly keeping the required JSON output format]\n{}",
        blocks.join("\n\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cliepp-ai-meta-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // check.py test_ai_usage_and_skills: 3 reply (OpenAI, DeepSeek
    // prompt_cache_hit_tokens, tanpa usage -> estimasi).
    #[test]
    fn extract_and_record_usage_like_check_py() {
        let dir = temp_dir("usage");
        let oa = json!({"usage": {"prompt_tokens": 1200, "completion_tokens": 80,
            "prompt_tokens_details": {"cached_tokens": 400}}});
        let u = extract_usage(&oa, &json!([{"role": "user", "content": "hi"}]), "OK").unwrap();
        assert_eq!(
            u,
            json!({"input": 1200, "cached": 400, "output": 80, "estimated": false})
        );
        record_usage(&dir, "gpt-4o-mini", "analyze", 1200, 400, 80, false).unwrap();

        let ds = json!({"usage": {"prompt_tokens": 1000, "completion_tokens": 50,
            "prompt_cache_hit_tokens": 250}});
        let u = extract_usage(&ds, &json!([]), "OK").unwrap();
        assert_eq!(u["cached"], 250);
        record_usage(&dir, "unl/deepseek-v4.1", "hook", 1000, 250, 50, false).unwrap();

        let none = json!({"choices": [{"message": {"content": "abcdabcdabcdabcdabcd"}}]});
        let u = extract_usage(
            &none,
            &json!([{"role": "user", "content": "12345678"}]),
            "abcdabcdabcdabcdabcd",
        )
        .unwrap();
        assert_eq!(
            u,
            json!({"input": 2, "cached": 0, "output": 5, "estimated": true})
        );
        record_usage(&dir, "gpt-4o-mini", "typos", 2, 0, 5, true).unwrap();

        let summary = usage_summary(&dir, "all").unwrap();
        assert_eq!(summary["totals"]["requests"], 3);
        assert_eq!(summary["totals"]["input_tokens"], 2202);
        assert_eq!(summary["totals"]["cached_tokens"], 650);
        assert_eq!(summary["totals"]["output_tokens"], 135);
        assert_eq!(summary["totals"]["estimated_count"], 1);
        assert!(summary["totals"]["cost_idr"].as_f64().unwrap() > 0.0);

        let priced = save_pricing(
            &dir,
            Some(16000.0),
            Some(&json!({"unl/deepseek-v4.1": {"input": 0.5, "cached": 0.1, "output": 1.0}})),
        )
        .unwrap();
        assert_eq!(priced["usd_to_idr"], 16000.0);
        assert!(priced["by_model"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["model"] == "unl/deepseek-v4.1" && r["cost_idr"].as_f64().unwrap() > 0.0));

        let reset = reset_usage(&dir).unwrap();
        assert_eq!(reset["totals"]["requests"], 0);
        assert_eq!(reset["usd_to_idr"], 16000.0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn prefs_round_trip_and_reject() {
        let dir = temp_dir("prefs");
        assert_eq!(load_ai_prefs(&dir), ai_prefs_defaults());
        assert!(save_ai_prefs(&dir, &json!({"hook_rounds": 5})).is_err());
        let saved = save_ai_prefs(
            &dir,
            &json!({"auto_polish_hook": false, "hook_rounds": 1,
                    "max_transcript_chars": 50_000, "slice_prompt_ranges": true}),
        )
        .unwrap();
        assert_eq!(saved["auto_polish_hook"], false);
        assert_eq!(saved["hook_rounds"], 1);
        assert_eq!(load_ai_prefs(&dir), saved);
        // File rusak -> default, bukan error.
        std::fs::write(dir.join(PREFS_FILE), "{rusak").unwrap();
        assert_eq!(load_ai_prefs(&dir), ai_prefs_defaults());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn skills_unlimited_crud_and_prompt_scope() {
        let dir = temp_dir("skills");
        let mut ids = Vec::new();
        for i in 0..12 {
            let scope = if i % 2 == 1 {
                json!(["hook"])
            } else {
                json!(["analyze"])
            };
            let item = create_skill(
                &dir,
                &format!("Skill-{i}"),
                &format!("Rule[{i}]"),
                true,
                Some(&scope),
            )
            .unwrap();
            ids.push(item["id"].as_str().unwrap().to_string());
        }
        assert_eq!(list_skills(&dir).len(), 12);
        let hook = build_skills_prompt(&dir, "hook");
        assert!(hook.contains("Rule[1]") && !hook.contains("Rule[0]"));
        assert_eq!(build_skills_prompt(&dir, "test"), "");
        update_skill(&dir, &ids[1], &json!({"enabled": false})).unwrap();
        assert!(!build_skills_prompt(&dir, "hook").contains("Rule[1]"));
        delete_skill(&dir, &ids[0]).unwrap();
        assert_eq!(list_skills(&dir).len(), 11);
        assert_eq!(
            delete_skill(&dir, &ids[0]).unwrap_err().to_string(),
            "Skill tidak ditemukan"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pricing_and_period_validation_messages() {
        let dir = temp_dir("valid");
        assert_eq!(
            usage_summary(&dir, "kemarin").unwrap_err().to_string(),
            "Periode harus today, 7d, 30d, atau all"
        );
        assert_eq!(
            save_pricing(&dir, Some(0.0), None).unwrap_err().to_string(),
            "Kurs USD -> IDR harus > 0"
        );
        assert_eq!(
            save_pricing(&dir, None, Some(&json!({"m": {"input": -1}})))
                .unwrap_err()
                .to_string(),
            "Tarif 'input' harus angka >= 0"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
