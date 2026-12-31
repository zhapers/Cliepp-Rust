//! Padanan `clipx/config.py` sejauh route wave 1 butuh: APP_DIR, .env,
//! Settings/provider, shortcuts/keybindings, editor prefs, branding,
//! layout templates, penemuan ffmpeg, enumerasi font sistem.
//!
//! Path native selalu PathBuf join, tidak pernah prefix string
//! (pelajaran os error 161). Error file menyertakan path persis.
//! Write selalu atomic tmp+rename di folder sama.

use std::collections::BTreeSet;
use std::fmt;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use serde_json::{json, Map, Value};

/// Error bersama modul wave 1. Handler memetakan seperti exception
/// handler asli: FileNotFound -> 404, ValueError -> 400 detail pesan.
#[derive(Debug)]
pub enum Error {
    NotFound,
    Value(String),
    /// Error file: path persis + pesan OS.
    Io {
        path: PathBuf,
        message: String,
    },
    Runtime(String),
}

impl Error {
    pub fn value(message: impl Into<String>) -> Self {
        Error::Value(message.into())
    }
    pub fn io(path: &Path, error: &std::io::Error) -> Self {
        Error::Io {
            path: path.to_path_buf(),
            message: error.to_string(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => write!(f, "project or file not found"),
            Error::Value(message) | Error::Runtime(message) => write!(f, "{message}"),
            Error::Io { path, message } => write!(f, "{}: {message}", path.display()),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// String path untuk JSON: buang prefix verbatim Windows `\\?\`
/// (canonicalize Rust menghasilkan itu; Python resolve tidak).
pub fn path_str(path: &Path) -> String {
    let text = path.display().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

/// Padanan `Path.resolve()` non-strict: symlink komponen yang ada
/// diselesaikan, sisa dinormalisasi lexically (`..` di-pop).
pub fn resolve_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return PathBuf::from(path_str(&canonical));
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    // Ancestor terpanjang yang ada di-canonicalize, sisanya ditempel.
    let mut ancestor = absolute.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(ancestor) {
            let mut resolved = PathBuf::from(path_str(&canonical));
            for part in tail.iter().rev() {
                if part == ".." {
                    resolved.pop();
                } else if part != "." {
                    resolved.push(part);
                }
            }
            return resolved;
        }
        match ancestor.parent() {
            Some(parent) => {
                if let Some(name) = ancestor.file_name() {
                    tail.push(name.to_os_string());
                }
                ancestor = parent;
            }
            None => return absolute,
        }
    }
}

/// Tulis teks atomic: tmp di folder sama, fsync, rename.
pub fn write_text_atomic(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
        }
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let dir = parent.unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    // Nama tmp unik tanpa dep: pid + counter proses.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{stem}.{}-{n}.tmp", std::process::id()));
    let write = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if let Err(error) = write {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Io {
            path: path.to_path_buf(),
            message: format!("{} -> {}: {error}", tmp.display(), path.display()),
        });
    }
    Ok(())
}

/// Padanan `_write_json` project.py: indent 2, ensure_ascii=False.
pub fn write_json_atomic(path: &Path, data: &Value) -> Result<()> {
    let text = serde_json::to_string_pretty(data)
        .map_err(|e| Error::Runtime(format!("{}: {e}", path.display())))?;
    write_text_atomic(path, &text)
}

pub fn read_json_file(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::NotFound
        } else {
            Error::io(path, &e)
        }
    })?;
    serde_json::from_str(&text).map_err(|e| Error::value(e.to_string()))
}

/// Timestamp UTC ISO-8601 seperti `datetime.now(timezone.utc).isoformat()`.
pub fn now_iso() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    iso_from_unix_nanos(nanos)
}

pub fn iso_from_unix_nanos(nanos: i128) -> String {
    let secs = nanos.div_euclid(1_000_000_000);
    let micros = (nanos.rem_euclid(1_000_000_000) / 1_000) as u32;
    let days = secs.div_euclid(86_400);
    let day_secs = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days as i64);
    let (hh, mm, ss) = (day_secs / 3600, (day_secs % 3600) / 60, day_secs % 60);
    if micros == 0 {
        format!("{year:04}-{month:02}-{day:02}T{hh:02}:{mm:02}:{ss:02}+00:00")
    } else {
        format!("{year:04}-{month:02}-{day:02}T{hh:02}:{mm:02}:{ss:02}.{micros:06}+00:00")
    }
}

/// Algoritme civil-from-days Howard Hinnant.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ---------------------------------------------------------------- APP_DIR

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

pub fn is_portable_mode() -> bool {
    exe_dir().is_some_and(|dir| dir.join("portable.txt").is_file())
}

/// Default tanpa CLIPX_HOME/portable: `%LOCALAPPDATA%\clipx` atau `~/clipx`.
pub fn default_app_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("clipx")
}

/// Padanan `_resolve_app_dir` config.py. Rust exe selalu "frozen":
/// portable.txt/data di samping exe -> `exe/data`.
pub fn app_dir() -> PathBuf {
    if let Ok(home) = std::env::var("CLIPX_HOME") {
        if !home.is_empty() {
            return PathBuf::from(home);
        }
    }
    if let Some(dir) = exe_dir() {
        if dir.join("portable.txt").is_file() || dir.join("data").is_dir() {
            return dir.join("data");
        }
    }
    default_app_dir()
}

pub fn env_file() -> PathBuf {
    app_dir().join(".env")
}

// ---------------------------------------------------------------- .env

/// Parse .env persis `load_env`: strip, lewati komentar/tanpa `=`,
/// `export ` dibuang, quote ujung dibuang (strip '"' lalu "'").
pub fn parse_env_text(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || !line.contains('=') {
            continue;
        }
        let (key, value) = line.split_once('=').unwrap();
        let mut key = key.trim();
        if let Some(rest) = key.strip_prefix("export ") {
            key = rest.trim();
        }
        let value = value.trim().trim_matches('"').trim_matches('\'');
        pairs.push((key.to_string(), value.to_string()));
    }
    pairs
}

/// Muat .env tanpa menimpa variabel yang sudah ada di environment.
/// Baris kredensial tidak pernah dimuat ke environment proses: secret
/// hanya hidup di `credentials.json` terenkripsi ganda (credentials.rs)
/// dan dimigrasi keluar dari `.env` oleh `load_settings_at`.
pub fn load_env_at(path: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for (key, value) in parse_env_text(&text) {
        if crate::credentials::is_secret_env_key(&key) {
            continue;
        }
        if std::env::var_os(&key).is_none() {
            std::env::set_var(&key, value);
        }
    }
}

pub fn load_env() {
    load_env_at(&env_file());
}

/// Padanan `save_env`: update key di tempat (baris lain utuh),
/// key baru ditambah di akhir, environment hidup ikut diperbarui.
/// Nilai tidak pernah di-log. Key kredensial ditolak keras: secret
/// hanya boleh lewat `credentials::save_secret` (enkripsi ganda,
/// tanpa pengecualian localhost), tidak ada fallback plaintext.
pub fn save_env_at(path: &Path, updates: &[(String, String)]) -> Result<()> {
    if let Some((key, _)) = updates
        .iter()
        .find(|(key, _)| crate::credentials::is_secret_env_key(key))
    {
        return Err(Error::Runtime(format!(
            "{}: {key} adalah kredensial dan tidak boleh disimpan plaintext di .env; gunakan penyimpanan terenkripsi",
            path.display()
        )));
    }
    let mut lines: Vec<String> = std::fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let mut pending: Vec<(String, String)> = updates.to_vec();
    for line in lines.iter_mut() {
        if !line.contains('=') || line.trim_start().starts_with('#') {
            continue;
        }
        let key = line.split('=').next().unwrap_or("").trim().to_string();
        if let Some(pos) = pending.iter().position(|(k, _)| *k == key) {
            let (key, value) = pending.remove(pos);
            *line = format!("{key}={value}");
        }
    }
    for (key, value) in pending {
        lines.push(format!("{key}={value}"));
    }
    write_text_atomic(path, &format!("{}\n", lines.join("\n")))?;
    for (key, value) in updates {
        std::env::set_var(key, value);
    }
    Ok(())
}

#[allow(dead_code)] // dipakai wave berikut
pub fn save_env(updates: &[(String, String)]) -> Result<()> {
    save_env_at(&env_file(), updates)
}

// ---------------------------------------------------------------- Settings

pub struct Provider {
    pub name: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
    pub key_env: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        name: "anthropic",
        base_url: "https://api.anthropic.com/v1",
        model: "claude-opus-5-5",
        key_env: "ANTHROPIC_API_KEY",
    },
    Provider {
        name: "openai",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
        key_env: "OPENAI_API_KEY",
    },
    Provider {
        name: "gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
        key_env: "GEMINI_API_KEY",
    },
    Provider {
        name: "groq",
        base_url: "https://api.groq.com/openai/v1",
        model: "llama-3.3-70b-versatile",
        key_env: "GROQ_API_KEY",
    },
    Provider {
        name: "custom",
        base_url: "http://127.0.0.1:11434/v1",
        model: "",
        key_env: "LLM_API_KEY",
    },
];

pub fn provider_preset(name: &str) -> &'static Provider {
    PROVIDERS
        .iter()
        .find(|p| p.name == name)
        .unwrap_or(&PROVIDERS[4])
}

pub fn providers_json() -> Value {
    let mut map = Map::new();
    for provider in PROVIDERS {
        map.insert(
            provider.name.to_string(),
            json!({"base_url": provider.base_url, "model": provider.model}),
        );
    }
    Value::Object(map)
}

#[derive(Clone)]
#[allow(dead_code)] // field lengkap Settings asli, sebagian wave berikut
pub struct Settings {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    /// Error buka/migrasi kredensial (path + sebab, tanpa secret).
    /// `api_key` kosong bila ini terisi; simpan berikutnya akan ditolak
    /// sampai file kredensial diperbaiki, tidak ditimpa diam-diam.
    pub api_key_error: Option<String>,
    pub min_seconds: f64,
    pub max_seconds: f64,
    pub clip_count: i64,
    pub whisper_model: String,
    pub whisper_device: String,
    pub whisper_compute: String,
    pub whisper_dir: String,
    pub reframe: String,
    pub title_language: String,
    pub fallback_models: Vec<String>,
    pub fallback_mode: String,
    pub output_dir: String,
}

/// Debug manual: `api_key` selalu `<redacted>`, tidak pernah bocor log.
impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field(
                "api_key",
                &if self.api_key.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("api_key_error", &self.api_key_error)
            .field("min_seconds", &self.min_seconds)
            .field("max_seconds", &self.max_seconds)
            .field("clip_count", &self.clip_count)
            .field("whisper_model", &self.whisper_model)
            .field("whisper_device", &self.whisper_device)
            .field("whisper_compute", &self.whisper_compute)
            .field("whisper_dir", &self.whisper_dir)
            .field("reframe", &self.reframe)
            .field("title_language", &self.title_language)
            .field("fallback_models", &self.fallback_models)
            .field("fallback_mode", &self.fallback_mode)
            .field("output_dir", &self.output_dir)
            .finish()
    }
}

impl Settings {
    pub fn clamp(&mut self) {
        let model = self.whisper_model.trim().to_string();
        self.whisper_model = if model.is_empty() {
            "small".to_string()
        } else {
            model
        };
        self.whisper_dir = self.whisper_dir.trim().to_string();
        let mut seen = BTreeSet::new();
        self.fallback_models = self
            .fallback_models
            .iter()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty() && *m != self.model && seen.insert(m.clone()))
            .take(10)
            .collect();
        if self.fallback_mode != "manual" && self.fallback_mode != "auto" {
            self.fallback_mode = "manual".to_string();
        }
        self.min_seconds = self.min_seconds.clamp(5.0, 600.0);
        self.max_seconds = self.max_seconds.clamp(self.min_seconds, 600.0);
    }

    pub fn has_llm(&self) -> bool {
        !self.api_key.is_empty()
            || self.base_url.contains("127.0.0.1")
            || self.base_url.contains("localhost")
    }
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Padanan `load_settings` config.py (env file di APP_DIR), kecuali
/// kredensial: key dibaca dari `credentials.json` terenkripsi ganda,
/// bukan `.env`. Key plaintext lama di `.env` dimigrasi sekali di sini
/// (dienkripsi, barisnya dihapus); migrasi/dekripsi gagal = `api_key`
/// kosong + `api_key_error` menyebut path, tanpa fallback plaintext.
/// Environment proses yang user set sendiri (shell) tetap dihormati
/// sebagai sumber terakhir bila belum ada key tersimpan; app tidak
/// pernah menulis secret ke environment maupun `.env`.
#[allow(dead_code)] // jalur CLI wave berikut; route pakai load_settings_at
pub fn load_settings(
    provider: Option<&str>,
    base_url: Option<&str>,
    model: Option<&str>,
    api_key: Option<&str>,
) -> Settings {
    load_settings_at(&app_dir(), provider, base_url, model, api_key)
}

pub fn load_settings_at(
    dir: &Path,
    provider: Option<&str>,
    base_url: Option<&str>,
    model: Option<&str>,
    api_key: Option<&str>,
) -> Settings {
    let mut api_key_error: Option<String> = None;
    if let Err(error) = crate::credentials::migrate_env_secrets(dir) {
        eprintln!("kredensial: {error}");
        api_key_error = Some(error.to_string());
    }
    load_env_at(&dir.join(".env"));
    let name = provider
        .map(str::to_string)
        .filter(|v| !v.is_empty())
        .or_else(|| env_nonempty("LLM_PROVIDER"))
        .unwrap_or_else(|| "openai".to_string())
        .to_lowercase();
    let preset = provider_preset(&name);
    // Urutan field tersimpan sama urutan env lama: LLM_API_KEY,
    // key provider, lalu OPENAI_API_KEY khusus custom.
    let mut stored: Option<String> = None;
    if api_key_error.is_none() {
        let mut fields = vec!["LLM_API_KEY", preset.key_env];
        if name == "custom" {
            fields.push("OPENAI_API_KEY");
        }
        for field in fields {
            match crate::credentials::load_secret(dir, field) {
                Ok(Some(value)) if !value.is_empty() => {
                    stored = Some(value);
                    break;
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("kredensial: {error}");
                    api_key_error = Some(error.to_string());
                    break;
                }
            }
        }
    }
    let key = api_key
        .map(str::to_string)
        .filter(|v| !v.is_empty())
        .or(stored)
        .or_else(|| env_nonempty("LLM_API_KEY"))
        .or_else(|| env_nonempty(preset.key_env))
        .or_else(|| {
            if name == "custom" {
                env_nonempty("OPENAI_API_KEY")
            } else {
                None
            }
        })
        .unwrap_or_default();
    let mut settings = Settings {
        provider: name,
        base_url: base_url
            .map(str::to_string)
            .filter(|v| !v.is_empty())
            .or_else(|| env_nonempty("LLM_BASE_URL"))
            .unwrap_or_else(|| preset.base_url.to_string()),
        model: model
            .map(str::to_string)
            .filter(|v| !v.is_empty())
            .or_else(|| env_nonempty("LLM_MODEL"))
            .unwrap_or_else(|| preset.model.to_string()),
        api_key: key,
        api_key_error,
        min_seconds: env_or("CLIP_MIN_SECONDS", "30").parse().unwrap_or(30.0),
        max_seconds: env_or("CLIP_MAX_SECONDS", "90").parse().unwrap_or(90.0),
        clip_count: env_or("CLIP_COUNT", "5").parse().unwrap_or(5),
        whisper_model: env_or("WHISPER_MODEL", "small"),
        whisper_device: env_or("WHISPER_DEVICE", "cpu"),
        whisper_compute: env_or("WHISPER_COMPUTE", "int8"),
        whisper_dir: env_or("WHISPER_DIR", ""),
        reframe: env_or("REFRAME", "blur"),
        title_language: env_or("TITLE_LANGUAGE", ""),
        fallback_models: env_or("LLM_FALLBACK_MODELS", "")
            .split(',')
            .map(str::to_string)
            .collect(),
        fallback_mode: env_or("LLM_FALLBACK_MODE", "manual"),
        output_dir: env_or("CLIPX_OUTPUT_DIR", ""),
    };
    settings.clamp();
    settings
}

pub fn gpu_enabled() -> bool {
    load_env();
    env_or("CLIPX_GPU_ENABLED", "false").to_lowercase() == "true"
}

// ---------------------------------------------------------------- Shortcuts

pub const SHORTCUT_ORDER: &[(&str, &str, &[&str])] = &[
    ("save", "Save project", &["Ctrl+S"]),
    ("undo", "Undo", &["Ctrl+Z"]),
    ("redo", "Redo", &["Ctrl+Y", "Ctrl+Shift+Z"]),
    ("split", "Split at playhead", &["S"]),
    ("delete", "Delete selection", &["Delete", "Backspace"]),
    ("select_all", "Select all captions", &["Ctrl+A"]),
    ("fullscreen", "Toggle fullscreen", &["F"]),
    ("frame_prev", "Previous frame", &["Comma"]),
    ("frame_next", "Next frame", &["Period"]),
    ("seek_start", "Go to start", &["Home"]),
    ("seek_end", "Go to end", &["End"]),
    ("play", "Play / pause", &["Space"]),
];

pub fn shortcuts_json() -> Value {
    let mut map = Map::new();
    for (action, label, defaults) in SHORTCUT_ORDER {
        map.insert(
            action.to_string(),
            json!({"label": label, "default": defaults}),
        );
    }
    Value::Object(map)
}

/// Padanan regex KEY_COMBO fullmatch.
fn valid_key_combo(combo: &str) -> bool {
    let mut rest = combo;
    for modifier in ["Ctrl+", "Alt+", "Shift+"] {
        if let Some(stripped) = rest.strip_prefix(modifier) {
            rest = stripped;
        }
    }
    const KEYS: &[&str] = &[
        "Space",
        "Delete",
        "Backspace",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "Insert",
        "Comma",
        "Period",
        "Slash",
        "Backslash",
        "Semicolon",
        "Quote",
        "BracketLeft",
        "BracketRight",
        "Minus",
        "Equal",
        "Backquote",
    ];
    if KEYS.contains(&rest) {
        return true;
    }
    let bytes = rest.as_bytes();
    if bytes.len() == 1 && (bytes[0].is_ascii_uppercase() || bytes[0].is_ascii_digit()) {
        return true;
    }
    // F1..F12
    if let Some(num) = rest.strip_prefix('F') {
        if let Ok(n) = num.parse::<u32>() {
            return (1..=12).contains(&n) && num == n.to_string();
        }
    }
    false
}

pub fn validate_keybindings(data: &Value) -> Result<()> {
    let Some(map) = data.as_object() else {
        return Err(Error::value("unknown keyboard action"));
    };
    if map
        .keys()
        .any(|k| !SHORTCUT_ORDER.iter().any(|(action, _, _)| action == k))
    {
        return Err(Error::value("unknown keyboard action"));
    }
    for combo in map.values() {
        let Some(combo) = combo.as_str() else {
            return Err(Error::value("invalid keyboard combination"));
        };
        if combo.chars().count() > 40 || (!combo.is_empty() && !valid_key_combo(combo)) {
            return Err(Error::value("invalid keyboard combination"));
        }
    }
    let mut used = BTreeSet::new();
    for (action, _, defaults) in SHORTCUT_ORDER {
        let combos: Vec<&str> = match map.get(*action) {
            Some(value) => vec![value.as_str().unwrap_or("")],
            None => defaults.to_vec(),
        };
        for combo in combos {
            if !combo.is_empty() {
                if used.contains(combo) {
                    return Err(Error::value(format!(
                        "keyboard combination already used: {combo}"
                    )));
                }
                used.insert(combo.to_string());
            }
        }
    }
    Ok(())
}

pub fn load_keybindings(dir: &Path) -> Value {
    let path = dir.join("keyboard.json");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(data) = serde_json::from_str::<Value>(&text) {
            if validate_keybindings(&data).is_ok() {
                return data;
            }
        }
    }
    json!({})
}

// ---------------------------------------------------------------- Editor prefs

pub fn editor_defaults() -> Value {
    json!({
        "autosave_enabled": true,
        "autosave_mode": "changes",
        "autosave_changes": 1,
        "autosave_minutes": 2,
        "undo_limit": 100
    })
}

pub fn validate_editor_prefs(data: &Value) -> Result<Value> {
    let Some(map) = data.as_object() else {
        return Err(Error::value("unknown editor preference"));
    };
    let defaults = editor_defaults();
    let default_map = defaults.as_object().unwrap();
    if map.keys().any(|k| !default_map.contains_key(k)) {
        return Err(Error::value("unknown editor preference"));
    }
    let mut merged = default_map.clone();
    for (key, value) in map {
        merged.insert(key.clone(), value.clone());
    }
    if !merged["autosave_enabled"].is_boolean() {
        return Err(Error::value("autosave_enabled must be boolean"));
    }
    if !matches!(
        merged["autosave_mode"].as_str(),
        Some("changes" | "interval")
    ) {
        return Err(Error::value(
            "autosave_mode must be 'changes' or 'interval'",
        ));
    }
    for (key, low, high) in [
        ("autosave_changes", 1i64, 100i64),
        ("autosave_minutes", 1, 60),
        ("undo_limit", 10, 2000),
    ] {
        let value = &merged[key];
        let valid = value.as_i64().is_some_and(|n| (low..=high).contains(&n));
        if !valid {
            return Err(Error::value(format!(
                "{key} must be an integer between {low} and {high}"
            )));
        }
    }
    Ok(Value::Object(merged))
}

pub fn load_editor_prefs(dir: &Path) -> Value {
    let path = dir.join("editor.json");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(data) = serde_json::from_str::<Value>(&text) {
            if let Ok(merged) = validate_editor_prefs(&data) {
                return merged;
            }
        }
    }
    editor_defaults()
}

// ---------------------------------------------------------------- Branding

pub fn branding_defaults() -> Value {
    json!({
        "watermark": {"enabled": false, "path": "", "x": 0.95, "y": 0.05, "scale": 0.18, "opacity": 0.85},
        "intro": {"enabled": false, "path": ""},
        "outro": {"enabled": false, "path": "", "transition": "cut", "transition_duration": 0.75, "hex": false,
                  "cta": {"enabled": false, "x": 0.5, "y": 0.7}, "click_at": null,
                  "generate": {"enabled": false, "channel": "", "cta_text": "Ikuti channel"}},
        "seam_handle": {"enabled": false, "text": "", "y": null, "size": 56, "color": "#FFD166", "outline": "#100F0E"},
        "bottom_banner": {"enabled": false, "path": "", "y": 0.76, "width": 0.75},
        "sfx": {"hook": {"enabled": false, "path": ""}, "transition": {"enabled": false, "path": ""},
                "click": {"enabled": false, "path": ""}, "main_gain": 1.0, "sfx_gain": 1.0},
        "hook": {"enabled": false, "duration": 3.0, "font": "Arial", "size": 84,
                 "color": "#FFFFFF", "box": "#000000", "box_opacity": 0.75, "shape": "box", "y": 0.22,
                 "line_spacing": 0, "letter_spacing": 0, "padding": 0.08, "align": "center", "radius": 0, "tilt": 0,
                 "animation": "none", "micro_zoom": false}
    })
}

fn is_number(value: &Value) -> bool {
    value.is_number()
}

fn number_in(value: &Value, low: f64, high: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.is_finite() && (low..=high).contains(&n))
}

/// Padanan `_branding_field` config.py.
fn branding_field(field: &str, value: &Value, default: &Value) -> bool {
    match field {
        "enabled" | "hex" | "micro_zoom" => value.is_boolean(),
        "path" => value.is_string(),
        "text" | "channel" | "cta_text" => value.as_str().is_some_and(|s| s.chars().count() <= 200),
        "y" if default.is_null() && value.is_null() => true,
        "animation" => matches!(
            value.as_str(),
            Some(
                "none"
                    | "slam"
                    | "bounce"
                    | "pop"
                    | "slide_up"
                    | "slide_down"
                    | "blur_in"
                    | "shake"
            )
        ),
        "transition" => matches!(value.as_str(), Some("cut" | "dissolve")),
        "click_at" => value.is_null() || number_in(value, 0.0, f64::MAX),
        "font" => value.as_str().is_some_and(|s| {
            let len = s.trim().chars().count();
            (1..=80).contains(&len) && !s.chars().any(|c| ",\r\n\\{}".contains(c))
        }),
        "color" | "box" | "outline" => value.as_str().is_some_and(|s| {
            s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
        }),
        "shape" => matches!(
            value.as_str(),
            Some(
                "box"
                    | "block"
                    | "outline"
                    | "none"
                    | "sticker"
                    | "banner"
                    | "bubble"
                    | "marker"
                    | "pill"
            )
        ),
        "align" => matches!(value.as_str(), Some("left" | "center" | "right")),
        _ => {
            let (low, high) = match field {
                "scale" => (0.03, 1.0),
                "duration" => (0.5, 10.0),
                "size" => (20.0, 200.0),
                "line_spacing" => (0.0, 100.0),
                "letter_spacing" => (0.0, 30.0),
                "padding" => (0.0, 0.5),
                "tilt" => (-15.0, 15.0),
                "transition_duration" => (0.05, 5.0),
                "main_gain" | "sfx_gain" => (0.0, 2.0),
                "width" => (0.03, 0.75),
                _ => (0.0, 1.0),
            };
            is_number(value) && number_in(value, low, high)
        }
    }
}

pub fn load_branding(dir: &Path) -> Value {
    let path = dir.join("branding.json");
    let data: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let mut result = branding_defaults();
    fn clean(defaults: &mut Map<String, Value>, values: &Map<String, Value>) {
        for (field, default) in defaults.iter_mut() {
            let Some(value) = values.get(field) else {
                continue;
            };
            if default.is_object() {
                if let (Some(default_obj), Some(value_obj)) =
                    (default.as_object_mut(), value.as_object())
                {
                    clean(default_obj, value_obj);
                }
            } else if branding_field(field, value, default) {
                *default = value.clone();
            }
        }
    }
    let defaults = branding_defaults();
    for (key, _) in defaults.as_object().unwrap() {
        if let Some(values) = data.get(key).and_then(Value::as_object) {
            if let Some(section) = result.get_mut(key).and_then(Value::as_object_mut) {
                clean(section, values);
            }
        }
    }
    result
}

pub fn merge_branding(base: &Value, patch: &Value) -> Value {
    let mut result = base.clone();
    if let (Some(result_map), Some(patch_map)) = (result.as_object_mut(), patch.as_object()) {
        for (key, value) in patch_map {
            if value.is_object() {
                let previous = result_map.get(key).cloned().unwrap_or_else(|| json!({}));
                let base_obj = if previous.is_object() {
                    previous
                } else {
                    json!({})
                };
                result_map.insert(key.clone(), merge_branding(&base_obj, value));
            } else {
                result_map.insert(key.clone(), value.clone());
            }
        }
    }
    result
}

pub fn effective_branding(dir: &Path, override_: Option<&Value>) -> Value {
    merge_branding(
        &load_branding(dir),
        override_.unwrap_or(&Value::Object(Map::new())),
    )
}

fn keys_exact(value: &Value, expected: &[&str]) -> bool {
    value.as_object().is_some_and(|map| {
        map.len() == expected.len() && expected.iter().all(|k| map.contains_key(*k))
    })
}

/// Padanan `validate_branding` config.py.
pub fn validate_branding(data: &Value, base: Option<&Value>) -> Result<()> {
    let defaults = branding_defaults();
    let default_map = defaults.as_object().unwrap();
    let Some(data_map) = data.as_object() else {
        return Err(Error::value("unknown branding section"));
    };
    if data_map.keys().any(|k| !default_map.contains_key(k)) {
        return Err(Error::value("unknown branding section"));
    }
    for (key, values) in data_map {
        let section_defaults = &default_map[key];
        let Some(values_map) = values.as_object() else {
            return Err(Error::value(format!("invalid {key} settings")));
        };
        if values_map
            .keys()
            .any(|k| !section_defaults.as_object().unwrap().contains_key(k))
        {
            return Err(Error::value(format!("invalid {key} settings")));
        }
        let base_section = base
            .and_then(|b| b.get(key))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let section = merge_branding(&merge_branding(section_defaults, &base_section), values);

        if key == "sfx" {
            for field in ["main_gain", "sfx_gain"] {
                if !branding_field(field, &section[field], &json!(1.0)) {
                    return Err(Error::value(format!("{field} needs 0..2")));
                }
            }
            for name in ["hook", "transition", "click"] {
                let item = &section[name];
                if !keys_exact(item, &["enabled", "path"])
                    || !item["enabled"].is_boolean()
                    || !item["path"].is_string()
                {
                    return Err(Error::value(format!("invalid {name} sound settings")));
                }
                let path_text = item["path"].as_str().unwrap();
                if !path_text.is_empty() && !Path::new(path_text).is_absolute() {
                    return Err(Error::value(format!("invalid {name} sound file path")));
                }
                if item["enabled"].as_bool().unwrap_or(false) {
                    if path_text.is_empty() || !Path::new(path_text).is_file() {
                        return Err(Error::value(format!(
                            "{name} sound file not found: {path_text}"
                        )));
                    }
                    let audio = crate::media::has_audio(Path::new(path_text)).unwrap_or(false);
                    if !audio {
                        return Err(Error::value(format!(
                            "{name} sound file has no audio: {path_text}"
                        )));
                    }
                }
            }
            continue;
        }
        if key == "outro" {
            let generated = &section["generate"];
            let gen_defaults = &section_defaults["generate"];
            if !keys_exact(generated, &["enabled", "channel", "cta_text"])
                || gen_defaults
                    .as_object()
                    .unwrap()
                    .iter()
                    .any(|(k, v)| !branding_field(k, &generated[k], v))
            {
                return Err(Error::value("invalid outro generate"));
            }
            for field in ["transition", "transition_duration", "hex", "click_at"] {
                if !branding_field(field, &section[field], &section_defaults[field]) {
                    return Err(Error::value(format!("invalid outro {field}")));
                }
            }
            let cta = &section["cta"];
            let cta_defaults = &section_defaults["cta"];
            if !keys_exact(cta, &["enabled", "x", "y"])
                || cta_defaults
                    .as_object()
                    .unwrap()
                    .iter()
                    .any(|(k, v)| !branding_field(k, &cta[k], v))
            {
                return Err(Error::value("invalid outro cta"));
            }
        }
        if matches!(key.as_str(), "hook" | "seam_handle" | "bottom_banner") {
            for (field, default) in section_defaults.as_object().unwrap() {
                if !branding_field(field, &section[field], default) {
                    return Err(Error::value(format!("invalid {key} {field}")));
                }
            }
            if key != "bottom_banner" {
                continue;
            }
        }
        if !section["enabled"].is_boolean() || !section["path"].is_string() {
            return Err(Error::value(format!("invalid {key} enabled/path")));
        }
        if key == "watermark" {
            for (field, low, high) in [
                ("x", 0.0, 1.0),
                ("y", 0.0, 1.0),
                ("scale", 0.03, 1.0),
                ("opacity", 0.0, 1.0),
            ] {
                // Python isinstance(True, int) benar: bool lolos di sini.
                let value = &section[field];
                let numeric = if value.is_boolean() {
                    Some(if value.as_bool().unwrap() { 1.0 } else { 0.0 })
                } else {
                    value.as_f64()
                };
                if !numeric.is_some_and(|n| n.is_finite() && (low..=high).contains(&n)) {
                    return Err(Error::value(format!(
                        "watermark {field} needs {}..{}",
                        trim_num(low),
                        trim_num(high)
                    )));
                }
            }
        }
        let path_text = section["path"].as_str().unwrap_or("");
        if !path_text.is_empty() {
            let path = Path::new(path_text);
            let suffix = path
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                .unwrap_or_default();
            let mut suffixes: &[&str] = match key.as_str() {
                "bottom_banner" => &[".png"],
                "watermark" => &[".png", ".jpg", ".jpeg", ".webp"],
                _ => &[".mp4", ".mov", ".mkv", ".webm", ".m4v", ".avi"],
            };
            let outro_extra = [".png", ".jpg", ".jpeg", ".webp"];
            if !path.is_absolute()
                || !(suffixes.contains(&suffix.as_str())
                    || (key == "outro" && outro_extra.contains(&suffix.as_str())))
            {
                let _ = &mut suffixes;
                return Err(Error::value(format!("invalid {key} file path")));
            }
        }
        if key == "outro"
            && section["generate"]["enabled"].as_bool().unwrap_or(false)
            && path_text.is_empty()
        {
            continue;
        }
        if section["enabled"].as_bool().unwrap_or(false)
            && (path_text.is_empty() || !Path::new(path_text).is_file())
        {
            return Err(Error::value(format!("{key} file not found: {path_text}")));
        }
    }
    Ok(())
}

fn trim_num(value: f64) -> String {
    // Python f"{0}..{1}" untuk int, f"{0.03}..{1}" untuk float.
    if value == value.trunc() {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

// ---------------------------------------------------------------- Layout templates

fn rect(x: Value, y: Value, w: Value, h: Value) -> Value {
    json!({"x": x, "y": y, "w": w, "h": h})
}

fn full() -> Value {
    rect(json!(0), json!(0), json!(1), json!(1))
}

fn facecam() -> Value {
    rect(json!(0.7), json!(0), json!(0.3), json!(0.3))
}

fn pane(role: &str, src: Value, x: Value, y: Value, w: Value, h: Value, extra: Value) -> Value {
    let mut map = Map::new();
    map.insert("label".into(), json!(role));
    map.insert("src".into(), src);
    map.insert("dst".into(), rect(x, y, w, h));
    map.insert(
        "shape".into(),
        extra.get("shape").cloned().unwrap_or_else(|| json!("rect")),
    );
    if let Some(extra_map) = extra.as_object() {
        for (key, value) in extra_map {
            if key != "shape" {
                map.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(map)
}

struct TemplateSpec {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    panes: Option<Vec<Value>>,
    mode: &'static str,
    seam: Value,
    anchor: f64,
    category: &'static str,
    bg: &'static str,
    gap: i64,
    radius: i64,
    border: i64,
    border_color: &'static str,
    motion: &'static str,
    extra: Value,
}

impl TemplateSpec {
    fn new(id: &'static str, name: &'static str, description: &'static str) -> Self {
        TemplateSpec {
            id,
            name,
            description,
            panes: None,
            mode: "layout",
            seam: json!(0.5),
            anchor: 0.7,
            category: "general",
            bg: "blur",
            gap: 0,
            radius: 0,
            border: 0,
            border_color: "#ffffff",
            motion: "none",
            extra: json!({}),
        }
    }
    fn panes(mut self, panes: Vec<Value>) -> Self {
        self.panes = Some(panes);
        self
    }
    fn build(self) -> Value {
        let mut crop = Map::new();
        crop.insert("mode".into(), json!(self.mode));
        crop.insert("keyframes".into(), json!([]));
        crop.insert("zoom".into(), json!(1));
        crop.insert("y".into(), json!(0.5));
        crop.insert("template".into(), json!(self.id));
        if let Some(extra) = self.extra.as_object() {
            for (key, value) in extra {
                crop.insert(key.clone(), value.clone());
            }
        }
        let zones: Vec<Value> = match &self.panes {
            Some(panes) => {
                crop.insert(
                    "layout".into(),
                    json!({
                        "template": self.id, "bg": self.bg, "color": "#101014",
                        "gap": self.gap, "radius": self.radius, "border": self.border,
                        "border_color": self.border_color, "motion": self.motion,
                        "panes": panes
                    }),
                );
                let mut zones = vec![json!({"role": self.bg, "x": 0, "y": 0, "w": 1, "h": 1})];
                for pane in panes {
                    let dst = &pane["dst"];
                    zones.push(json!({
                        "role": pane["label"], "shape": pane["shape"],
                        "x": dst["x"], "y": dst["y"], "w": dst["w"], "h": dst["h"]
                    }));
                }
                zones
            }
            None => {
                if self.mode == "split" {
                    vec![
                        json!({"role": "facecam", "shape": "rect", "x": 0, "y": 0, "w": 1, "h": 0.5}),
                        json!({"role": "gameplay", "shape": "rect", "x": 0, "y": 0.5, "w": 1, "h": 0.5}),
                    ]
                } else {
                    vec![
                        json!({"role": "facecam", "shape": "rect", "x": 0, "y": 0, "w": 1, "h": 1}),
                    ]
                }
            }
        };
        json!({
            "id": self.id, "name": self.name, "description": self.description,
            "category": self.category, "kind": self.mode, "crop": Value::Object(crop),
            "preview": {"zones": zones, "seam_y": self.seam, "caption_y": self.anchor}
        })
    }
}

/// Padanan LAYOUT_TEMPLATES config.py (19 template, urutan sama).
pub fn layout_templates() -> Vec<Value> {
    let mut list = Vec::new();
    let mut push = |spec: TemplateSpec| list.push(spec.build());

    let mut s = TemplateSpec::new(
        "streamer_stack",
        "Streamer Stack",
        "Facecam atas, gameplay utuh, latar blur.",
    )
    .panes(vec![
        pane(
            "facecam",
            facecam(),
            json!(0),
            json!(0),
            json!(1),
            json!(0.35),
            json!({}),
        ),
        pane(
            "gameplay",
            full(),
            json!(0),
            json!(0.35),
            json!(1),
            json!(0.31640625),
            json!({"fit": "contain"}),
        ),
    ]);
    s.seam = json!(0.345);
    s.category = "gaming";
    push(s);

    let mut s = TemplateSpec::new(
        "reverse_stack",
        "Tumpuk Balik",
        "Gameplay atas, facecam besar di bawah.",
    )
    .panes(vec![
        pane(
            "gameplay",
            full(),
            json!(0),
            json!(0),
            json!(1),
            json!(0.31640625),
            json!({"fit": "contain"}),
        ),
        pane(
            "facecam",
            facecam(),
            json!(0),
            json!(0.33),
            json!(1),
            json!(0.67),
            json!({}),
        ),
    ]);
    s.seam = json!(0.33);
    s.anchor = 0.6;
    s.category = "gaming";
    push(s);

    let mut s = TemplateSpec::new(
        "cinema_pip",
        "Sinema + PiP",
        "Gameplay utuh dengan facecam mengambang.",
    )
    .panes(vec![
        pane(
            "gameplay",
            full(),
            json!(0),
            json!(0.34),
            json!(1),
            json!(0.31640625),
            json!({"fit": "contain"}),
        ),
        pane(
            "facecam",
            facecam(),
            json!(0.62),
            json!(0.12),
            json!(0.32),
            json!(0.19),
            json!({"radius": 48}),
        ),
    ]);
    s.seam = json!(0.32);
    s.category = "gaming";
    push(s);

    let mut s = TemplateSpec::new(
        "gamer_bubble",
        "Gamer Balon",
        "Gameplay penuh dengan kamera bulat di sudut.",
    )
    .panes(vec![
        pane(
            "gameplay",
            full(),
            json!(0),
            json!(0),
            json!(1),
            json!(1),
            json!({}),
        ),
        pane(
            "facecam",
            facecam(),
            json!(0.62),
            json!(0.06),
            json!(0.33),
            json!(0.19),
            json!({"shape": "circle"}),
        ),
    ]);
    s.seam = Value::Null;
    s.anchor = 0.72;
    s.border = 4;
    s.border_color = "#F5C451";
    s.category = "gaming";
    push(s);

    let mut s = TemplateSpec::new(
        "squad_grid4",
        "Kisi 4 Squad",
        "Empat kamera mabar / kolaborasi 2x2.",
    )
    .panes(vec![
        pane(
            "p1",
            rect(json!(0), json!(0), json!(0.5), json!(0.5)),
            json!(0),
            json!(0),
            json!(0.5),
            json!(0.5),
            json!({}),
        ),
        pane(
            "p2",
            rect(json!(0.5), json!(0), json!(0.5), json!(0.5)),
            json!(0.5),
            json!(0),
            json!(0.5),
            json!(0.5),
            json!({}),
        ),
        pane(
            "p3",
            rect(json!(0), json!(0.5), json!(0.5), json!(0.5)),
            json!(0),
            json!(0.5),
            json!(0.5),
            json!(0.5),
            json!({}),
        ),
        pane(
            "p4",
            rect(json!(0.5), json!(0.5), json!(0.5), json!(0.5)),
            json!(0.5),
            json!(0.5),
            json!(0.5),
            json!(0.5),
            json!({}),
        ),
    ]);
    s.bg = "black";
    s.gap = 10;
    s.radius = 18;
    s.anchor = 0.5;
    s.category = "gaming";
    push(s);

    let mut s = TemplateSpec::new(
        "podcast_grid",
        "Podcast 2 Orang",
        "Dua pembicara dalam panel atas dan bawah.",
    )
    .panes(vec![
        pane(
            "speaker1",
            rect(json!(0), json!(0), json!(0.5), json!(1)),
            json!(0),
            json!(0),
            json!(1),
            json!(0.5),
            json!({}),
        ),
        pane(
            "speaker2",
            rect(json!(0.5), json!(0), json!(0.5), json!(1)),
            json!(0),
            json!(0.5),
            json!(1),
            json!(0.5),
            json!({}),
        ),
    ]);
    s.category = "podcast";
    push(s);

    let mut s = TemplateSpec::new(
        "podcast_cards",
        "Kartu Podcast",
        "Dua kartu pembicara membulat dengan latar blur gelap.",
    )
    .panes(vec![
        pane(
            "speaker1",
            rect(json!(0), json!(0), json!(0.5), json!(1)),
            json!(0.05),
            json!(0.06),
            json!(0.9),
            json!(0.4),
            json!({}),
        ),
        pane(
            "speaker2",
            rect(json!(0.5), json!(0), json!(0.5), json!(1)),
            json!(0.05),
            json!(0.5),
            json!(0.9),
            json!(0.4),
            json!({}),
        ),
    ]);
    s.bg = "blur_dark";
    s.radius = 32;
    s.seam = json!(0.48);
    s.anchor = 0.48;
    s.category = "podcast";
    push(s);

    let mut s = TemplateSpec::new(
        "podcast_trio",
        "Podcast 3 Orang",
        "Dua host di atas, satu tamu lebar di bawah.",
    )
    .panes(vec![
        pane(
            "speaker1",
            rect(json!(0), json!(0.05), json!(0.36), json!(0.9)),
            json!(0.03),
            json!(0.06),
            json!(0.455),
            json!(0.41),
            json!({}),
        ),
        pane(
            "speaker2",
            rect(json!(0.64), json!(0.05), json!(0.36), json!(0.9)),
            json!(0.515),
            json!(0.06),
            json!(0.455),
            json!(0.41),
            json!({}),
        ),
        pane(
            "speaker3",
            rect(json!(0.25), json!(0.05), json!(0.5), json!(0.9)),
            json!(0.03),
            json!(0.5),
            json!(0.94),
            json!(0.43),
            json!({}),
        ),
    ]);
    s.bg = "blur_dark";
    s.radius = 24;
    s.seam = json!(0.485);
    s.anchor = 0.76;
    s.category = "podcast";
    push(s);

    let mut s = TemplateSpec::new(
        "podcast_duo_broll",
        "Host + B-Roll",
        "Dua pembicara di atas dengan B-roll penuh di bawah.",
    )
    .panes(vec![
        pane(
            "speaker1",
            rect(json!(0), json!(0), json!(0.5), json!(1)),
            json!(0),
            json!(0),
            json!(0.5),
            json!(0.42),
            json!({}),
        ),
        pane(
            "speaker2",
            rect(json!(0.5), json!(0), json!(0.5), json!(1)),
            json!(0.5),
            json!(0),
            json!(0.5),
            json!(0.42),
            json!({}),
        ),
        pane(
            "broll",
            full(),
            json!(0),
            json!(0.43),
            json!(1),
            json!(0.57),
            json!({}),
        ),
    ]);
    s.bg = "black";
    s.seam = json!(0.425);
    s.anchor = 0.72;
    s.category = "podcast";
    push(s);

    let mut s = TemplateSpec::new(
        "music_vinyl",
        "Promo Musik",
        "Kartu video musik di tengah dengan denyut halus & latar gelap.",
    )
    .panes(vec![pane(
        "mv",
        rect(json!(0.18), json!(0), json!(0.64), json!(1)),
        json!(0.09),
        json!(0.11),
        json!(0.82),
        json!(0.46),
        json!({"radius": 44}),
    )]);
    s.bg = "blur_dark";
    s.motion = "pulse";
    s.seam = json!(0.58);
    s.anchor = 0.72;
    s.category = "kpop_music";
    push(s);

    let mut s = TemplateSpec::new(
        "music_lyric_card",
        "Kartu Lirik 16:9",
        "Frame MV utuh di atas untuk promo lirik & terjemahan bawah.",
    )
    .panes(vec![pane(
        "mv",
        full(),
        json!(0.05),
        json!(0.15),
        json!(0.9),
        json!(0.34),
        json!({"fit": "contain", "radius": 28}),
    )]);
    s.bg = "blur_dark";
    s.motion = "zoom_in";
    s.anchor = 0.68;
    s.category = "kpop_music";
    push(s);

    let mut s = TemplateSpec::new(
        "kpop_triptych",
        "K-Pop 3 Panel",
        "Tiga panel panggung berjajar vertikal dengan gerak beat.",
    )
    .panes(vec![
        pane(
            "stage1",
            rect(json!(0), json!(0), json!(0.55), json!(1)),
            json!(0.04),
            json!(0.04),
            json!(0.92),
            json!(0.29),
            json!({}),
        ),
        pane(
            "stage2",
            rect(json!(0.22), json!(0), json!(0.56), json!(1)),
            json!(0.04),
            json!(0.355),
            json!(0.92),
            json!(0.29),
            json!({}),
        ),
        pane(
            "stage3",
            rect(json!(0.45), json!(0), json!(0.55), json!(1)),
            json!(0.04),
            json!(0.67),
            json!(0.92),
            json!(0.29),
            json!({}),
        ),
    ]);
    s.bg = "black";
    s.radius = 16;
    s.motion = "pulse";
    s.seam = json!(0.66);
    s.anchor = 0.5;
    s.category = "kpop_music";
    push(s);

    let mut s = TemplateSpec::new(
        "kpop_fancam_focus",
        "Fancam Fokus",
        "Potret vertikal penuh fokus panggung dengan denyut beat.",
    )
    .panes(vec![pane(
        "facecam",
        rect(json!(0.22), json!(0), json!(0.56), json!(1)),
        json!(0),
        json!(0),
        json!(1),
        json!(1),
        json!({}),
    )]);
    s.bg = "black";
    s.motion = "pulse";
    s.seam = Value::Null;
    s.anchor = 0.74;
    s.category = "kpop_music";
    push(s);

    let mut s = TemplateSpec::new(
        "cinema_letterbox",
        "Sinema Letterbox",
        "Layar lebar sinematik di tengah dengan bar hitam atas bawah.",
    )
    .panes(vec![pane(
        "cinema",
        full(),
        json!(0),
        json!(0.28),
        json!(1),
        json!(0.44),
        json!({"fit": "contain"}),
    )]);
    s.bg = "black";
    s.seam = json!(0.73);
    s.anchor = 0.78;
    s.category = "motion";
    push(s);

    let mut s = TemplateSpec::new(
        "motion_kenburns",
        "Motion Zoom",
        "Zoom in halus bertenaga untuk klip motion & b-roll.",
    )
    .panes(vec![pane(
        "cinema",
        full(),
        json!(0),
        json!(0),
        json!(1),
        json!(1),
        json!({}),
    )]);
    s.bg = "black";
    s.motion = "zoom_in";
    s.seam = Value::Null;
    s.anchor = 0.72;
    s.category = "motion";
    push(s);

    let mut s = TemplateSpec::new(
        "motion_pan_sweep",
        "Motion Geser",
        "Kamera menggeser mulus melintasi adegan lanskap.",
    )
    .panes(vec![pane(
        "cinema",
        full(),
        json!(0),
        json!(0),
        json!(1),
        json!(1),
        json!({}),
    )]);
    s.bg = "black";
    s.motion = "pan_right";
    s.seam = Value::Null;
    s.anchor = 0.72;
    s.category = "motion";
    push(s);

    let mut s = TemplateSpec::new(
        "reaction_split",
        "Reaksi / Tutorial",
        "Video utama di atas, kartu reaksi/komentator di bawah.",
    )
    .panes(vec![
        pane(
            "gameplay",
            full(),
            json!(0),
            json!(0.04),
            json!(1),
            json!(0.45),
            json!({"fit": "contain"}),
        ),
        pane(
            "facecam",
            facecam(),
            json!(0.06),
            json!(0.52),
            json!(0.88),
            json!(0.42),
            json!({"radius": 28}),
        ),
    ]);
    s.bg = "blur_dark";
    s.seam = json!(0.505);
    s.anchor = 0.5;
    s.category = "general";
    push(s);

    let mut s = TemplateSpec::new("dual_split", "Bagi Dua 50:50", "Dua panel sama tinggi.");
    s.mode = "split";
    s.extra = json!({"split": {"ratio": 0.5, "swap": false, "a": facecam(), "b": full()}});
    push(s);

    let mut s = TemplateSpec::new(
        "full_vertical",
        "Vertikal Penuh",
        "Vertikal penuh mengikuti wajah.",
    );
    s.mode = "face";
    s.seam = Value::Null;
    push(s);

    list
}

pub fn resolve_layout_template(tid: &str) -> Result<Value> {
    layout_templates()
        .into_iter()
        .find(|t| t["id"] == tid)
        .ok_or_else(|| Error::value("unknown layout template"))
}

#[allow(dead_code)] // dipakai wave berikut
pub fn default_clip_crop() -> Value {
    json!({
        "mode": "split",
        "keyframes": [],
        "split": {
            "ratio": 0.35,
            "swap": false,
            "a": {"x": 0.72, "y": 0.69, "w": 0.28, "h": 0.31},
            "b": {"x": 0.28, "y": 0.0, "w": 0.44, "h": 1.0}
        }
    })
}

/// Padanan `captions.caption_anchor` (wave 2 captions; dibutuhkan
/// GET /api/projects/{pid} wave 1).
pub fn caption_anchor(clip: &Value, style: &Value, branding: &Value) -> Value {
    let explicit = style.get("position").is_some();
    let template_id = clip
        .get("crop")
        .and_then(|c| c.get("template"))
        .and_then(Value::as_str);
    let template =
        template_id.and_then(|tid| layout_templates().into_iter().find(|t| t["id"] == tid));
    let mut position;
    if explicit || template.is_none() {
        let value = style
            .get("position")
            .cloned()
            .unwrap_or_else(|| json!(0.78));
        return json!({"position": value, "derived": false, "explicit": explicit});
    }
    let template = template.unwrap();
    position = template["preview"]["caption_y"].as_f64().unwrap_or(0.7);
    let size = style.get("size").and_then(Value::as_f64).unwrap_or(88.0);
    let outline = style.get("outline").and_then(Value::as_f64).unwrap_or(7.0);
    let margin = (size + 2.0 * outline) / 1920.0;
    // seam_handle_settings
    let defaults = branding_defaults();
    let mut seam = defaults["seam_handle"].clone();
    if let Some(over) = branding.get("seam_handle").and_then(Value::as_object) {
        for (k, v) in over {
            seam[k] = v.clone();
        }
    }
    if seam["y"].is_null() {
        seam["y"] = template["preview"]["seam_y"].clone();
        if seam["y"].is_null() {
            seam["y"] = json!(0.345);
        }
    }
    let mut banner = defaults["bottom_banner"].clone();
    if let Some(over) = branding.get("bottom_banner").and_then(Value::as_object) {
        for (k, v) in over {
            banner[k] = v.clone();
        }
    }
    let mut blocked: Vec<(f64, f64)> = Vec::new();
    if seam["enabled"].as_bool().unwrap_or(false)
        && !seam["text"].as_str().unwrap_or("").trim().is_empty()
    {
        let half = seam["size"].as_f64().unwrap_or(56.0) / 1920.0;
        let y = seam["y"].as_f64().unwrap_or(0.345);
        blocked.push((y - half, y + half));
    }
    if banner["enabled"].as_bool().unwrap_or(false) {
        let y = banner["y"].as_f64().unwrap_or(0.76);
        blocked.push((y.clamp(0.68, 0.9), 0.9));
    }
    blocked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (low, high) in blocked {
        if position + margin > low && position - margin < high {
            position = low - margin - 0.015;
        }
    }
    json!({
        "position": position.clamp(margin, 1.0 - margin),
        "derived": true,
        "explicit": false
    })
}

// ---------------------------------------------------------------- ffmpeg

fn bundled(name: &str) -> Option<PathBuf> {
    // Layout portable wave 6: tools/ffmpeg/{ffmpeg,ffprobe}.exe +
    // tools/yt-dlp.exe; layout lama ffmpeg/ + samping exe tetap dicari.
    let root = exe_dir()?;
    for dir in [
        root.join("tools").join("ffmpeg"),
        root.join("ffmpeg"),
        root.clone(),
    ] {
        for filename in [format!("{name}.exe"), name.to_string()] {
            let candidate = dir.join(filename);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exe_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    std::env::split_paths(&path_var)
        .map(|dir| dir.join(&exe_name))
        .find(|candidate| candidate.is_file())
}

/// Padanan `find_ffmpeg`: env FFMPEG -> bundled -> PATH -> winget Gyan.
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Ok(env) = std::env::var("FFMPEG") {
        let path = PathBuf::from(&env);
        if path.exists() {
            return Some(path);
        }
    }
    if let Some(found) = bundled("ffmpeg").or_else(|| find_in_path("ffmpeg")) {
        return Some(found);
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    let packages = PathBuf::from(local)
        .join("Microsoft")
        .join("WinGet")
        .join("Packages");
    let mut candidates = Vec::new();
    collect_winget_ffmpeg(&packages, 0, &mut candidates);
    candidates.sort();
    candidates.reverse();
    candidates.into_iter().next()
}

fn collect_winget_ffmpeg(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // Pola asli: Gyan.FFmpeg*/**/bin/ffmpeg.exe
            let in_gyan = path.components().any(|c| {
                matches!(c, Component::Normal(name)
                    if name.to_string_lossy().starts_with("Gyan.FFmpeg"))
            });
            if in_gyan && path.file_name().is_some_and(|n| n == "bin") {
                let exe = path.join("ffmpeg.exe");
                if exe.is_file() {
                    out.push(exe);
                }
            }
            collect_winget_ffmpeg(&path, depth + 1, out);
        }
    }
}

pub fn ffmpeg() -> Result<PathBuf> {
    find_ffmpeg().ok_or_else(|| {
        Error::Runtime(
            "ffmpeg not found. Install it with:\n  winget install Gyan.FFmpeg\n\
             or set FFMPEG to the full path of ffmpeg.exe."
                .to_string(),
        )
    })
}

pub fn ffprobe() -> Result<PathBuf> {
    let exe = ffmpeg()?;
    let sibling_name = if exe
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        "ffprobe.exe"
    } else {
        "ffprobe"
    };
    let sibling = exe.with_file_name(sibling_name);
    if sibling.exists() {
        return Ok(sibling);
    }
    if let Some(found) = bundled("ffprobe").or_else(|| find_in_path("ffprobe")) {
        return Ok(found);
    }
    Err(Error::Runtime(format!(
        "ffprobe not found next to {}",
        exe.display()
    )))
}

// ---------------------------------------------------------------- Fonts

/// Enumerasi family font sistem: scan folder font std + parse tabel
/// `name` SFNT/TTC (ID 16 diutamakan, lalu 1) seperti
/// `captions._font_names`. shortcut: registry Windows HKLM/HKCU belum
/// dibaca (gap wave 1); folder WINDIR\Fonts + user Fonts tetap discan,
/// jadi font terdaftar di luar folder standar belum muncul.
pub fn available_fonts() -> Vec<String> {
    static CACHE: OnceLock<Vec<String>> = OnceLock::new();
    CACHE.get_or_init(scan_fonts).clone()
}

fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".to_string());
        dirs.push(PathBuf::from(windir).join("Fonts"));
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(local)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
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

fn scan_fonts() -> Vec<String> {
    let mut families = BTreeSet::new();
    for dir in font_dirs() {
        collect_font_files(&dir, 0, &mut families);
    }
    let mut list: Vec<String> = families.into_iter().collect();
    list.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    list
}

fn collect_font_files(dir: &Path, depth: usize, families: &mut BTreeSet<String>) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_font_files(&path, depth + 1, families);
        } else if path.extension().is_some_and(|e| {
            ["ttf", "otf", "ttc"]
                .iter()
                .any(|ext| e.eq_ignore_ascii_case(ext))
        }) {
            for name in font_names(&path) {
                families.insert(name);
            }
        }
    }
}

fn be_u16(data: &[u8], offset: usize) -> Option<u16> {
    data.get(offset..offset + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn be_u32(data: &[u8], offset: usize) -> Option<u32> {
    data.get(offset..offset + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Padanan `_font_names` captions.py.
fn font_names(path: &Path) -> Vec<String> {
    let Ok(data) = std::fs::read(path) else {
        return Vec::new();
    };
    let mut names = BTreeSet::new();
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
    for offset in offsets {
        let Some(count) = be_u16(&data, offset + 4) else {
            continue;
        };
        let count = (count as usize).min(256);
        for i in 0..count {
            let record = offset + 12 + i * 16;
            if data.get(record..record + 4) != Some(b"name".as_slice()) {
                continue;
            }
            let Some(table_offset) = be_u32(&data, record + 8).map(|v| v as usize) else {
                continue;
            };
            let Some(length) = be_u32(&data, record + 12).map(|v| v as usize) else {
                continue;
            };
            if length > 4_000_000 {
                continue;
            }
            let Some(table) = data.get(table_offset..table_offset + length) else {
                continue;
            };
            let (Some(total), Some(strings)) = (be_u16(table, 2), be_u16(table, 4)) else {
                continue;
            };
            let total = (total as usize).min(8192);
            let strings = strings as usize;
            let mut choices: Vec<(bool, bool, String)> = Vec::new();
            for j in 0..total {
                let rec = 6 + j * 12;
                let (Some(platform), Some(language), Some(name_id), Some(size), Some(start)) = (
                    be_u16(table, rec),
                    be_u16(table, rec + 4),
                    be_u16(table, rec + 6),
                    be_u16(table, rec + 8),
                    be_u16(table, rec + 10),
                ) else {
                    continue;
                };
                if name_id != 1 && name_id != 16 {
                    continue;
                }
                let (start, size) = (strings + start as usize, size as usize);
                let Some(raw) = table.get(start..start + size) else {
                    continue;
                };
                let text = if platform == 0 || platform == 3 {
                    let units: Vec<u16> = raw
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    raw.iter().map(|&b| b as char).collect()
                };
                let text = text.trim_matches(['\0', ' ']).to_string();
                if !text.is_empty() {
                    choices.push((name_id == 16, language == 0x409, text));
                }
            }
            if let Some(best) = choices.into_iter().max() {
                names.insert(best.2);
            }
            break;
        }
    }
    names.into_iter().collect()
}

#[cfg(test)]
pub(crate) fn temp_dir(name: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cliepp-wave1-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_parse_matches_python() {
        let pairs = parse_env_text(
            "# komentar\nLLM_PROVIDER=openai\nexport CLIP_COUNT=7\nQUOTED=\"nilai\"\nSINGLE='x'\nTANPA_SAMA\n  SPASI =  y  \n",
        );
        assert_eq!(
            pairs,
            vec![
                ("LLM_PROVIDER".into(), "openai".into()),
                ("CLIP_COUNT".into(), "7".into()),
                ("QUOTED".into(), "nilai".into()),
                ("SINGLE".into(), "x".into()),
                ("SPASI".into(), "y".into()),
            ]
        );
    }

    #[test]
    fn env_save_keeps_other_lines() {
        let dir = temp_dir("env");
        let path = dir.join(".env");
        std::fs::write(&path, "# tetap\nLLM_MODEL=lama\nLAIN=1\n").unwrap();
        save_env_at(
            &path,
            &[
                ("LLM_MODEL".into(), "baru".into()),
                ("CLIEPP_TEST_BARU".into(), "2".into()),
            ],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# tetap\nLLM_MODEL=baru\nLAIN=1\nCLIEPP_TEST_BARU=2\n"
        );
        std::env::remove_var("CLIEPP_TEST_BARU");
        std::env::remove_var("LLM_MODEL");
    }

    #[test]
    fn env_save_rejects_secret_plaintext() {
        let dir = temp_dir("env-secret");
        let path = dir.join(".env");
        std::fs::write(&path, "LLM_MODEL=lama\n").unwrap();
        let err = save_env_at(
            &path,
            &[("LLM_API_KEY".into(), "sk-test-FAKE-1234567890".into())],
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("tidak boleh disimpan plaintext"),
            "{err}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "LLM_MODEL=lama\n");
        assert!(std::env::var_os("LLM_API_KEY").is_none_or(|v| v != "sk-test-FAKE-1234567890"));
    }

    #[test]
    fn settings_debug_redacts_api_key() {
        let mut settings = load_settings_at(
            &temp_dir("debug-redact"),
            Some("custom"),
            Some("http://127.0.0.1:11434/v1"),
            Some("m"),
            Some("sk-test-FAKE-1234567890abcd"),
        );
        settings.api_key = "sk-test-FAKE-1234567890abcd".into();
        let debug = format!("{settings:?}");
        assert!(debug.contains("<redacted>"), "{debug}");
        assert!(!debug.contains("FAKE"), "{debug}");
    }

    #[test]
    fn settings_clamp_dedup_fallback() {
        let mut settings = Settings {
            provider: "custom".into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            model: "m1".into(),
            api_key: String::new(),
            api_key_error: None,
            min_seconds: 1.0,
            max_seconds: 9999.0,
            clip_count: 5,
            whisper_model: "  ".into(),
            whisper_device: "cpu".into(),
            whisper_compute: "int8".into(),
            whisper_dir: " x ".into(),
            reframe: "blur".into(),
            title_language: String::new(),
            fallback_models: vec![" m2 ".into(), "m1".into(), "m2".into(), "".into()],
            fallback_mode: "bogus".into(),
            output_dir: String::new(),
        };
        settings.clamp();
        assert_eq!(settings.whisper_model, "small");
        assert_eq!(settings.fallback_models, vec!["m2"]);
        assert_eq!(settings.fallback_mode, "manual");
        assert_eq!(settings.min_seconds, 5.0);
        assert_eq!(settings.max_seconds, 600.0);
        assert!(settings.has_llm());
    }

    #[test]
    fn keybindings_check_py_cases() {
        // Kasus test_project_api check.py: valid + 12 invalid + 4 accept.
        assert!(validate_keybindings(
            &json!({"save": "Ctrl+Shift+S", "split": "Alt+X", "delete": ""})
        )
        .is_ok());
        for invalid in [
            json!({"unknown": "Ctrl+S"}),
            json!({"save": 1}),
            json!({"save": null}),
            json!({"save": []}),
            json!({"save": "X".repeat(41)}),
            json!({"save": "Ctrl+"}),
            json!({"save": "Ctrl+Ctrl+S"}),
            json!({"save": "Shift+Ctrl+S"}),
            json!({"save": "Ctrl+s"}),
            json!({"save": "Escape"}),
            json!({"save": "Ctrl+S\n"}),
            json!({"save": "Ctrl+Z"}),
            json!({"save": "X", "split": "X"}),
        ] {
            assert!(validate_keybindings(&invalid).is_err(), "{invalid}");
        }
        assert!(validate_keybindings(&json!({"save": "Ctrl+Z", "undo": ""})).is_ok());
        for combo in ["Ctrl+Alt+Shift+F12", "Comma", "Space", "Ctrl+Backslash"] {
            assert!(
                validate_keybindings(&json!({"save": combo, "frame_prev": "", "play": ""})).is_ok()
            );
        }
        // File korup / konflik -> default {}.
        let dir = temp_dir("keys");
        std::fs::write(dir.join("keyboard.json"), "{bad JSON").unwrap();
        assert_eq!(load_keybindings(&dir), json!({}));
        write_json_atomic(&dir.join("keyboard.json"), &json!({"save": "Ctrl+Z"})).unwrap();
        assert_eq!(load_keybindings(&dir), json!({}));
    }

    #[test]
    fn editor_prefs_check_py_cases() {
        let dir = temp_dir("editor");
        assert_eq!(load_editor_prefs(&dir)["undo_limit"], 100);
        let merged = validate_editor_prefs(&json!({
            "autosave_enabled": false, "autosave_mode": "interval",
            "autosave_minutes": 5, "undo_limit": 250
        }))
        .unwrap();
        assert_eq!(merged["undo_limit"], 250);
        assert_eq!(merged["autosave_enabled"], false);
        assert!(validate_editor_prefs(&json!({"undo_limit": 5})).is_err());
        assert!(validate_editor_prefs(&json!({"autosave_mode": "hourly"})).is_err());
        assert!(validate_editor_prefs(&json!({"unknown": 1})).is_err());
        assert!(validate_editor_prefs(&json!({"undo_limit": true})).is_err());
    }

    #[test]
    fn branding_merge_and_validate() {
        let dir = temp_dir("branding");
        assert_eq!(load_branding(&dir)["watermark"]["x"], 0.95);
        // Merge section: override sebagian, sisanya default/global.
        let merged = merge_branding(
            &branding_defaults(),
            &json!({"watermark": {"x": 0.2}, "outro": {"cta": {"x": 0.2}}}),
        );
        assert_eq!(merged["watermark"]["x"], 0.2);
        assert_eq!(merged["watermark"]["y"], 0.05);
        assert_eq!(merged["outro"]["cta"]["y"], 0.7);
        // check.py: hook animation valid/bogus, duration 11 ditolak.
        assert!(validate_branding(&json!({"hook": {"animation": "bounce"}}), None).is_ok());
        assert!(validate_branding(&json!({"hook": {"animation": "bogus"}}), None).is_err());
        assert!(validate_branding(&json!({"hook": {"duration": 11}}), None).is_err());
        assert!(validate_branding(&json!({"unknown": {}}), None).is_err());
        assert!(validate_branding(
            &json!({"intro": {"enabled": true, "path": "/tidak/ada/missing.mp4"}}),
            None
        )
        .is_err());
        assert!(validate_branding(
            &json!({"bottom_banner": {"enabled": true, "path": "/tidak/ada/missing.png"}}),
            None
        )
        .is_err());
        // File korup -> defaults; field invalid -> default per field.
        std::fs::write(dir.join("branding.json"), "{bad JSON").unwrap();
        assert_eq!(load_branding(&dir), branding_defaults());
        write_json_atomic(
            &dir.join("branding.json"),
            &json!({"unknown": {}, "watermark": {"enabled": true, "x": 9, "y": 0.5}}),
        )
        .unwrap();
        let loaded = load_branding(&dir);
        assert_eq!(loaded["watermark"]["x"], 0.95);
        assert_eq!(loaded["watermark"]["y"], 0.5);
        assert_eq!(loaded["watermark"]["enabled"], true);
    }

    #[test]
    fn layout_templates_shape() {
        let templates = layout_templates();
        assert_eq!(templates.len(), 19);
        assert_eq!(templates[0]["id"], "streamer_stack");
        assert_eq!(templates[18]["id"], "full_vertical");
        let resolved = resolve_layout_template("streamer_stack").unwrap();
        assert_eq!(resolved["crop"]["layout"]["panes"][0]["label"], "facecam");
        assert_eq!(resolved["preview"]["seam_y"], 0.345);
        assert!(resolve_layout_template("bogus").is_err());
        let dual = resolve_layout_template("dual_split").unwrap();
        assert_eq!(dual["kind"], "split");
        assert_eq!(dual["crop"]["split"]["ratio"], 0.5);
        assert!(dual["crop"].get("layout").is_none());
    }

    #[test]
    fn iso_timestamp_roundtrip() {
        assert_eq!(iso_from_unix_nanos(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(
            iso_from_unix_nanos(1_767_225_600_123_456_000),
            "2026-01-01T00:00:00.123456+00:00"
        );
    }

    #[test]
    fn atomic_write_and_resolve() {
        let dir = temp_dir("atomic");
        let path = dir.join("sub").join("data.json");
        write_json_atomic(&path, &json!({"a": 1})).unwrap();
        assert_eq!(read_json_file(&path).unwrap(), json!({"a": 1}));
        assert_eq!(
            resolve_path(&dir.join("sub").join("..").join("data.json")),
            resolve_path(&dir.join("data.json"))
        );
    }
}
