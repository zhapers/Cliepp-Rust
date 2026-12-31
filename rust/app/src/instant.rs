//! Instant clip (wave 10, ADR-027): buffer melingkar segmen 2 detik,
//! hotkey simpan klip terakhir ke library project.
//!
//! Default MATI total: tidak ada capture, tray, autostart, atau hotkey
//! sebelum user mengaktifkan `enabled` secara eksplisit. Settings di
//! `config_dir/instant.json` (atomic), segmen di `data/instant-buffer/`,
//! klip tersimpan di `data/instant-clips/` lalu didaftarkan sebagai
//! project lewat `project::create` (owned=false, file tetap di sana).
//!
//! Backend capture v1, jujur soal batasnya:
//! - Windows: ffmpeg `ddagrab` (desktop) -> segment muxer MP4 2 dtk,
//!   encoder hardware dari deteksi GPU (`gpu::detect` daftar h264)
//!   atau `libx264`. Audio sistem/mic terpisah BELUM ditangkap:
//!   dshow/wasapi loopback tidak pasti antar mesin, jadi v1 video saja
//!   dan status melaporkan `audio_tracks: []` + `audio_gap`, tidak
//!   mengklaim audio ada.
//! - Non-Windows: hanya mode sintetis untuk test/dev bila env
//!   `CLIEPP_INSTANT_SYNTHETIC=1` (ffmpeg lavfi testsrc2+sine).
//!   Selain itu `start()` error unsupported, tidak pura-pura jalan.
//!
//! Cap keras: ring buffer dibatasi durasi (`buffer_seconds`) DAN byte
//! (`ram_cap_mb` MiB di disk buffer; segmen tidak ditahan di RAM,
//! cap byte yang sama yang ditegakkan). Segmen tertua di-evict +
//! file dihapus; segmen tunggal melebihi cap ditolak. Keduanya
//! dihitung di `dropped_segments`/`dropped_bytes`. Cap CPU diteruskan
//! ke ffmpeg sebagai `-threads` (proporsi core) + preset encoder
//! yang lebih cepat pada cap rendah; itu pembatas usaha, bukan
//! jaminan persen CPU persis, dan status mencatatnya apa adanya.

#![allow(dead_code)] // permukaan API wave 10; route/shell menyusul parent

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::config::{self, Error, Result};
use crate::storage::Storage;

/// Durasi satu segmen buffer, detik. Keyframe dipaksa tiap segmen
/// supaya concat stream-copy selalu mulai di keyframe.
pub const SEGMENT_SECONDS: u64 = 2;

const SETTINGS_FILE: &str = "instant.json";
const ENCODERS: [&str; 5] = ["auto", "libx264", "h264_nvenc", "h264_qsv", "h264_amf"];

// ---------------------------------------------------------------- Settings

#[derive(Debug, Clone, PartialEq)]
pub struct InstantSettings {
    pub enabled: bool,
    pub tray: bool,
    pub autostart: bool,
    pub hotkey: String,
    pub buffer_seconds: u32,
    pub ram_cap_mb: u32,
    pub cpu_cap_percent: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub capture_system_audio: bool,
    pub capture_mic: bool,
    pub encoder: String,
}

impl Default for InstantSettings {
    fn default() -> Self {
        InstantSettings {
            enabled: false,
            tray: false,
            autostart: false,
            hotkey: "F8".to_string(),
            buffer_seconds: 60,
            ram_cap_mb: 512,
            cpu_cap_percent: 25,
            fps: 30,
            bitrate_kbps: 8000,
            capture_system_audio: true,
            capture_mic: false,
            encoder: "auto".to_string(),
        }
    }
}

impl InstantSettings {
    pub fn validate(&self) -> Result<()> {
        parse_hotkey(&self.hotkey)?;
        for (name, value, low, high) in [
            ("buffer_seconds", self.buffer_seconds, 5, 600),
            ("ram_cap_mb", self.ram_cap_mb, 32, 8192),
            ("cpu_cap_percent", self.cpu_cap_percent, 1, 100),
            ("fps", self.fps, 10, 120),
            ("bitrate_kbps", self.bitrate_kbps, 500, 100_000),
        ] {
            if !(low..=high).contains(&value) {
                return Err(Error::value(format!(
                    "instant.{name} must be an integer between {low} and {high}"
                )));
            }
        }
        if !ENCODERS.contains(&self.encoder.as_str()) {
            return Err(Error::value(format!(
                "instant.encoder must be one of {}",
                ENCODERS.join(", ")
            )));
        }
        Ok(())
    }

    /// Parse ketat: key tak dikenal / tipe salah ditolak, field absen
    /// jatuh ke default. Hasil selalu tervalidasi.
    pub fn from_json(data: &Value) -> Result<Self> {
        let Some(map) = data.as_object() else {
            return Err(Error::value("instant settings must be an object"));
        };
        let mut settings = InstantSettings::default();
        for (key, value) in map {
            let bool_field = |target: &mut bool| -> Result<()> {
                *target = value
                    .as_bool()
                    .ok_or_else(|| Error::value(format!("instant.{key} must be boolean")))?;
                Ok(())
            };
            let int_field = |target: &mut u32| -> Result<()> {
                let number = value.as_u64().ok_or_else(|| {
                    Error::value(format!("instant.{key} must be a non-negative integer"))
                })?;
                *target = u32::try_from(number).map_err(|_| {
                    Error::value(format!("instant.{key} must be a non-negative integer"))
                })?;
                Ok(())
            };
            let str_field = |target: &mut String| -> Result<()> {
                *target = value
                    .as_str()
                    .ok_or_else(|| Error::value(format!("instant.{key} must be a string")))?
                    .trim()
                    .to_string();
                Ok(())
            };
            match key.as_str() {
                "enabled" => bool_field(&mut settings.enabled)?,
                "tray" => bool_field(&mut settings.tray)?,
                "autostart" => bool_field(&mut settings.autostart)?,
                "hotkey" => str_field(&mut settings.hotkey)?,
                "buffer_seconds" => int_field(&mut settings.buffer_seconds)?,
                "ram_cap_mb" => int_field(&mut settings.ram_cap_mb)?,
                "cpu_cap_percent" => int_field(&mut settings.cpu_cap_percent)?,
                "fps" => int_field(&mut settings.fps)?,
                "bitrate_kbps" => int_field(&mut settings.bitrate_kbps)?,
                "capture_system_audio" => bool_field(&mut settings.capture_system_audio)?,
                "capture_mic" => bool_field(&mut settings.capture_mic)?,
                "encoder" => str_field(&mut settings.encoder)?,
                _ => return Err(Error::value(format!("unknown instant setting: {key}"))),
            }
        }
        // Hotkey disimpan dalam bentuk kanonik (mis. "ctrl+f8" -> "Ctrl+F8").
        settings.hotkey = parse_hotkey(&settings.hotkey)?.normalized();
        settings.validate()?;
        Ok(settings)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "tray": self.tray,
            "autostart": self.autostart,
            "hotkey": self.hotkey,
            "buffer_seconds": self.buffer_seconds,
            "ram_cap_mb": self.ram_cap_mb,
            "cpu_cap_percent": self.cpu_cap_percent,
            "fps": self.fps,
            "bitrate_kbps": self.bitrate_kbps,
            "capture_system_audio": self.capture_system_audio,
            "capture_mic": self.capture_mic,
            "encoder": self.encoder,
        })
    }

    fn file(storage: &Storage) -> PathBuf {
        storage.config_dir().join(SETTINGS_FILE)
    }

    /// File absen = default (mati). File rusak/invalid = error dengan
    /// path persis, tidak diam-diam kembali ke default.
    pub fn load(storage: &Storage) -> Result<Self> {
        let path = Self::file(storage);
        match config::read_json_file(&path) {
            Ok(data) => {
                Self::from_json(&data).map_err(|e| Error::value(format!("{}: {e}", path.display())))
            }
            Err(Error::NotFound) => Ok(InstantSettings::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, storage: &Storage) -> Result<()> {
        self.validate()?;
        config::write_json_atomic(&Self::file(storage), &self.to_json())
    }
}

// ---------------------------------------------------------------- Hotkey

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Key utama kanonik: "F1".."F24", "A".."Z", atau "0".."9".
    pub key: String,
}

impl Hotkey {
    pub fn normalized(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        let mut text = parts.join("+");
        if !text.is_empty() {
            text.push('+');
        }
        text.push_str(&self.key);
        text
    }

    /// Virtual-key code Windows untuk RegisterHotKey.
    pub fn vk(&self) -> u32 {
        if let Some(num) = self.key.strip_prefix('F') {
            if let Ok(n) = num.parse::<u32>() {
                return 0x70 + n - 1; // VK_F1..VK_F24
            }
        }
        self.key.bytes().next().unwrap_or(0) as u32 // A-Z / 0-9 = ASCII
    }
}

/// Parse "Ctrl+Shift+F8" dsb. Modifier: ctrl/alt/shift/win (case
/// bebas, urutan bebas); tepat satu key utama F1-F24/A-Z/0-9.
/// Kosong, duplikat, modifier saja, atau key tak dikenal ditolak.
pub fn parse_hotkey(text: &str) -> Result<Hotkey> {
    let invalid = || Error::value(format!("invalid instant hotkey: {text:?}"));
    let mut hotkey = Hotkey {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        key: String::new(),
    };
    if text.trim().is_empty() {
        return Err(invalid());
    }
    for raw in text.split('+') {
        let part = raw.trim();
        if part.is_empty() {
            return Err(invalid());
        }
        let lower = part.to_ascii_lowercase();
        let modifier = match lower.as_str() {
            "ctrl" | "control" => Some(&mut hotkey.ctrl),
            "alt" => Some(&mut hotkey.alt),
            "shift" => Some(&mut hotkey.shift),
            "win" | "super" | "meta" => Some(&mut hotkey.win),
            _ => None,
        };
        if let Some(flag) = modifier {
            if *flag {
                return Err(invalid());
            }
            *flag = true;
            continue;
        }
        if !hotkey.key.is_empty() {
            return Err(invalid()); // dua key utama
        }
        let upper = part.to_ascii_uppercase();
        let valid = if upper.len() == 1 {
            upper
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric())
        } else if let Some(num) = upper.strip_prefix('F') {
            num.parse::<u32>()
                .is_ok_and(|n| (1..=24).contains(&n) && num == n.to_string())
        } else {
            false
        };
        if !valid {
            return Err(invalid());
        }
        hotkey.key = upper;
    }
    if hotkey.key.is_empty() {
        return Err(invalid()); // modifier saja, tanpa key
    }
    Ok(hotkey)
}

// ---------------------------------------------------------------- Ring buffer

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub path: PathBuf,
    pub started_ms: i64,
    pub duration_ms: u64,
    pub bytes: u64,
    pub keyframe: bool,
}

/// Ring segmen dengan cap keras durasi + byte. `push` mengembalikan
/// path yang harus dihapus caller (evicted tertua / segmen ditolak).
#[derive(Debug)]
pub struct RingBuffer {
    segments: VecDeque<Segment>,
    max_duration_ms: u64,
    max_bytes: u64,
    dropped_segments: u64,
    dropped_bytes: u64,
}

impl RingBuffer {
    pub fn new(buffer_seconds: u32, ram_cap_mb: u32) -> Self {
        RingBuffer {
            segments: VecDeque::new(),
            max_duration_ms: u64::from(buffer_seconds) * 1000,
            max_bytes: u64::from(ram_cap_mb) * 1024 * 1024,
            dropped_segments: 0,
            dropped_bytes: 0,
        }
    }

    pub fn buffered_ms(&self) -> u64 {
        self.segments.iter().map(|s| s.duration_ms).sum()
    }

    pub fn buffered_bytes(&self) -> u64 {
        self.segments.iter().map(|s| s.bytes).sum()
    }

    pub fn len(&self) -> usize {
        self.segments.len()
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn dropped_segments(&self) -> u64 {
        self.dropped_segments
    }

    pub fn dropped_bytes(&self) -> u64 {
        self.dropped_bytes
    }

    /// Masukkan segmen; evict tertua sampai kedua cap terpenuhi.
    /// Segmen tunggal yang sendirian melebihi cap ditolak (tidak
    /// mengosongkan buffer demi satu segmen raksasa). Evicted dan
    /// ditolak sama-sama dihitung dropped.
    pub fn push(&mut self, segment: Segment) -> Vec<PathBuf> {
        if segment.duration_ms > self.max_duration_ms || segment.bytes > self.max_bytes {
            self.dropped_segments += 1;
            self.dropped_bytes += segment.bytes;
            return vec![segment.path];
        }
        self.segments.push_back(segment);
        self.evict_over_cap()
    }

    fn evict_over_cap(&mut self) -> Vec<PathBuf> {
        let mut evicted = Vec::new();
        while self.buffered_ms() > self.max_duration_ms || self.buffered_bytes() > self.max_bytes {
            let Some(oldest) = self.segments.pop_front() else {
                break;
            };
            self.dropped_segments += 1;
            self.dropped_bytes += oldest.bytes;
            evicted.push(oldest.path);
        }
        evicted
    }

    /// Ubah cap di tempat (settings berubah saat recording); segmen
    /// yang kini berlebih di-evict seperti biasa.
    pub fn resize(&mut self, buffer_seconds: u32, ram_cap_mb: u32) -> Vec<PathBuf> {
        self.max_duration_ms = u64::from(buffer_seconds) * 1000;
        self.max_bytes = u64::from(ram_cap_mb) * 1024 * 1024;
        self.evict_over_cap()
    }

    /// Segmen terakhir mencakup `seconds` (segmen penyeberang batas
    /// ikut utuh, jadi hasil bisa lebih panjang sampai <2 dtk),
    /// urutan kronologis.
    pub fn snapshot_last(&self, seconds: u32) -> Vec<Segment> {
        let want_ms = u64::from(seconds) * 1000;
        let mut picked: Vec<Segment> = Vec::new();
        let mut total_ms = 0u64;
        for segment in self.segments.iter().rev() {
            if total_ms >= want_ms {
                break;
            }
            total_ms += segment.duration_ms;
            picked.push(segment.clone());
        }
        picked.reverse();
        picked
    }

    /// Kosongkan; kembalikan semua path untuk dihapus caller.
    /// Counter dropped tidak direset (riwayat sesi).
    pub fn clear(&mut self) -> Vec<PathBuf> {
        self.segments.drain(..).map(|s| s.path).collect()
    }

    pub fn stats(&self) -> Value {
        json!({
            "segments": self.segments.len(),
            "buffered_seconds": self.buffered_ms() as f64 / 1000.0,
            "buffered_bytes": self.buffered_bytes(),
            "max_duration_seconds": self.max_duration_ms as f64 / 1000.0,
            "max_bytes": self.max_bytes,
            "dropped_segments": self.dropped_segments,
            "dropped_bytes": self.dropped_bytes,
        })
    }
}

// ---------------------------------------------------------------- Manager

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Off,
    Armed,
    Recording,
    Error,
}

impl State {
    fn as_str(&self) -> &'static str {
        match self {
            State::Off => "off",
            State::Armed => "armed",
            State::Recording => "recording",
            State::Error => "error",
        }
    }
}

struct Inner {
    storage: Storage,
    settings: InstantSettings,
    state: State,
    ring: RingBuffer,
    child: Option<Child>,
    watcher_stop: Option<Arc<AtomicBool>>,
    generation: u64,
    saving: bool,
    last_saved: Option<String>,
    error: Option<String>,
    capture_backend: String,
    encoder_used: String,
    audio_tracks: Vec<String>,
    audio_gap: String,
    hotkey_registered: bool,
    hotkey_error: Option<String>,
    #[cfg(windows)]
    hotkey_thread_id: Arc<std::sync::atomic::AtomicU32>,
}

#[derive(Clone)]
pub struct InstantManager {
    inner: Arc<Mutex<Inner>>,
    save_lock: Arc<Mutex<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn buffer_dir(storage: &Storage) -> PathBuf {
    storage.data_dir().join("instant-buffer")
}

fn clips_dir(storage: &Storage) -> PathBuf {
    storage.data_dir().join("instant-clips")
}

impl InstantManager {
    /// Muat settings tersimpan; file rusak tidak menggagalkan app:
    /// default mati + error tercatat di status.
    pub fn new(storage: Storage) -> Self {
        let (settings, error) = match InstantSettings::load(&storage) {
            Ok(settings) => (settings, None),
            Err(error) => (InstantSettings::default(), Some(error.to_string())),
        };
        let state = if error.is_some() {
            State::Error
        } else if settings.enabled {
            State::Armed
        } else {
            State::Off
        };
        let ring = RingBuffer::new(settings.buffer_seconds, settings.ram_cap_mb);
        InstantManager {
            inner: Arc::new(Mutex::new(Inner {
                storage,
                settings,
                state,
                ring,
                child: None,
                watcher_stop: None,
                generation: 0,
                saving: false,
                last_saved: None,
                error,
                capture_backend: "none".to_string(),
                encoder_used: String::new(),
                audio_tracks: Vec::new(),
                audio_gap: String::new(),
                hotkey_registered: false,
                hotkey_error: None,
                #[cfg(windows)]
                hotkey_thread_id: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            })),
            save_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn settings(&self) -> InstantSettings {
        lock(&self.inner).settings.clone()
    }

    /// Terapkan patch sebagian (atau objek penuh) di atas settings
    /// sekarang: validasi, simpan atomic, lalu terapkan. `enabled`
    /// menjadi false menghentikan capture yang jalan. Perubahan
    /// encoder/fps/bitrate/hotkey berlaku pada start berikutnya;
    /// cap buffer diterapkan ke ring yang jalan sekarang juga.
    pub fn update_settings(&self, patch: Value) -> Result<Value> {
        let Some(patch_map) = patch.as_object() else {
            return Err(Error::value("instant settings must be an object"));
        };
        let merged = {
            let inner = lock(&self.inner);
            let mut map: Map<String, Value> = inner
                .settings
                .to_json()
                .as_object()
                .cloned()
                .unwrap_or_default();
            for (key, value) in patch_map {
                map.insert(key.clone(), value.clone());
            }
            Value::Object(map)
        };
        let settings = InstantSettings::from_json(&merged)?;
        let (storage, was_recording) = {
            let inner = lock(&self.inner);
            (inner.storage.clone(), inner.state == State::Recording)
        };
        apply_autostart(settings.autostart)?;
        settings.save(&storage)?;
        let evicted = {
            let mut inner = lock(&self.inner);
            inner.settings = settings.clone();
            if inner.state != State::Recording {
                inner.state = if settings.enabled {
                    State::Armed
                } else {
                    State::Off
                };
                inner.error = None;
            }
            inner
                .ring
                .resize(settings.buffer_seconds, settings.ram_cap_mb)
        };
        for path in evicted {
            let _ = std::fs::remove_file(path);
        }
        if !settings.enabled && was_recording {
            self.stop_capture();
        }
        Ok(self.status())
    }

    pub fn status(&self) -> Value {
        let inner = lock(&self.inner);
        let settings = &inner.settings;
        json!({
            "enabled": settings.enabled,
            "state": inner.state.as_str(),
            // Indikator tray/overlay hanya saat benar-benar merekam.
            "indicator_visible": settings.enabled || inner.state == State::Recording,
            "hotkey": settings.hotkey,
            "hotkey_registered": inner.hotkey_registered,
            "hotkey_error": inner.hotkey_error,
            "buffer_seconds": settings.buffer_seconds,
            "buffered_seconds": inner.ring.buffered_ms() as f64 / 1000.0,
            "buffered_bytes": inner.ring.buffered_bytes(),
            "segments": inner.ring.len(),
            "ram_cap_mb": settings.ram_cap_mb,
            "cpu_cap_percent": settings.cpu_cap_percent,
            "cpu_cap_note": "ffmpeg -threads proporsi core + preset encoder; bukan jaminan persen CPU persis",
            "fps": settings.fps,
            "bitrate_kbps": settings.bitrate_kbps,
            "dropped_segments": inner.ring.dropped_segments(),
            "dropped_bytes": inner.ring.dropped_bytes(),
            "last_saved": inner.last_saved,
            "error": inner.error,
            "capture_backend": inner.capture_backend,
            "encoder": if inner.encoder_used.is_empty() {
                settings.encoder.clone()
            } else {
                inner.encoder_used.clone()
            },
            "audio_tracks": inner.audio_tracks,
            "audio_gap": inner.audio_gap,
            "settings": settings.to_json(),
        })
    }

    /// Mulai capture. Hanya bila `enabled`; sudah recording = status
    /// sekarang (idempotent). Gagal spawn/backend = state error +
    /// Err dengan sebab persis.
    pub fn start(&self) -> Result<Value> {
        let (settings, storage) = {
            let inner = lock(&self.inner);
            if inner.state == State::Recording {
                return Ok(self.status());
            }
            if !inner.settings.enabled {
                return Err(Error::value(
                    "instant clip is disabled; enable it in settings first",
                ));
            }
            (inner.settings.clone(), inner.storage.clone())
        };

        let plan = match capture_plan(&settings) {
            Ok(plan) => plan,
            Err(error) => {
                self.set_error(error.to_string());
                return Err(error);
            }
        };
        let ffmpeg = match config::ffmpeg() {
            Ok(path) => path,
            Err(error) => {
                self.set_error(error.to_string());
                return Err(error);
            }
        };
        let dir = buffer_dir(&storage);
        if let Err(error) = std::fs::create_dir_all(&dir) {
            let error = Error::io(&dir, &error);
            self.set_error(error.to_string());
            return Err(error);
        }
        // Sisa sesi sebelumnya tidak pernah dipakai lagi.
        remove_segments(&dir);
        let log_path = dir.join("ffmpeg.log");
        let log = match std::fs::File::create(&log_path) {
            Ok(file) => file,
            Err(error) => {
                let error = Error::io(&log_path, &error);
                self.set_error(error.to_string());
                return Err(error);
            }
        };
        let mut command = Command::new(&ffmpeg);
        command
            .args(&plan.args)
            .arg(dir.join("seg-%06d.mp4"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let error = Error::io(&ffmpeg, &error);
                self.set_error(error.to_string());
                return Err(error);
            }
        };
        // Beri ffmpeg kesempatan gagal cepat (ddagrab/encoder tidak
        // ada) supaya start() melaporkan sebabnya, bukan "recording"
        // palsu yang mati diam-diam.
        std::thread::sleep(Duration::from_millis(400));
        match child.try_wait() {
            Ok(Some(status)) => {
                let tail = log_tail(&log_path);
                let message =
                    format!("instant capture ffmpeg exited immediately ({status}): {tail}");
                self.set_error(message.clone());
                return Err(Error::Runtime(message));
            }
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let error = Error::io(&ffmpeg, &error);
                self.set_error(error.to_string());
                return Err(error);
            }
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let generation = {
            let mut inner = lock(&self.inner);
            inner.generation += 1;
            inner.child = Some(child);
            inner.watcher_stop = Some(stop_flag.clone());
            inner.state = State::Recording;
            inner.error = None;
            inner.capture_backend = plan.backend.to_string();
            inner.encoder_used = plan.encoder.clone();
            inner.audio_tracks = plan.audio_tracks.clone();
            inner.audio_gap = plan.audio_gap.clone();
            let paths = inner.ring.clear();
            drop(inner);
            for path in paths {
                let _ = std::fs::remove_file(path);
            }
            lock(&self.inner).generation
        };
        self.spawn_watcher(dir, stop_flag, generation, now_ms());
        self.spawn_hotkey_thread(&settings);
        Ok(self.status())
    }

    pub fn stop(&self) -> Value {
        self.stop_capture();
        self.status()
    }

    /// Kill+wait child, hentikan watcher/hotkey, hapus buffer.
    /// State kembali armed (enabled) atau off.
    fn stop_capture(&self) {
        let (child, stop_flag, paths, storage) = {
            let mut inner = lock(&self.inner);
            if let Some(flag) = &inner.watcher_stop {
                flag.store(true, Ordering::SeqCst);
            }
            inner.generation += 1;
            (
                inner.child.take(),
                inner.watcher_stop.take(),
                inner.ring.clear(),
                inner.storage.clone(),
            )
        };
        let _ = stop_flag;
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.stop_hotkey_thread();
        for path in paths {
            let _ = std::fs::remove_file(path);
        }
        remove_segments(&buffer_dir(&storage));
        let mut inner = lock(&self.inner);
        inner.state = if inner.settings.enabled {
            State::Armed
        } else {
            State::Off
        };
        inner.capture_backend = "none".to_string();
        inner.encoder_used = String::new();
        inner.audio_tracks = Vec::new();
        inner.audio_gap = String::new();
        inner.hotkey_registered = false;
    }

    fn set_error(&self, message: String) {
        let mut inner = lock(&self.inner);
        inner.state = State::Error;
        inner.error = Some(message);
    }

    /// Watcher: poll folder buffer, segmen yang sudah selesai
    /// (bukan indeks tertinggi = masih ditulis ffmpeg) masuk ring;
    /// evicted dihapus dari disk. Child mati sendiri = state error.
    fn spawn_watcher(
        &self,
        dir: PathBuf,
        stop_flag: Arc<AtomicBool>,
        generation: u64,
        started_ms: i64,
    ) {
        let manager = self.clone();
        std::thread::spawn(move || {
            let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
            while !stop_flag.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(250));
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                // Child mati di luar stop() -> error jujur, bukan armed.
                let child_dead = {
                    let mut inner = lock(&manager.inner);
                    if inner.generation != generation {
                        return;
                    }
                    match inner.child.as_mut() {
                        Some(child) => matches!(child.try_wait(), Ok(Some(_))),
                        None => false,
                    }
                };
                if child_dead {
                    let log_path = dir.join("ffmpeg.log");
                    let mut inner = lock(&manager.inner);
                    if inner.generation == generation && inner.state == State::Recording {
                        inner.child = None;
                        inner.state = State::Error;
                        inner.error = Some(format!(
                            "instant capture ffmpeg stopped unexpectedly: {}",
                            log_tail(&log_path)
                        ));
                        inner.hotkey_registered = false;
                    }
                    manager.stop_hotkey_thread();
                    return;
                }
                // Saat save_clip jalan, jangan evict/hapus segmen yang
                // sedang di-concat; poll berikutnya mengejar.
                if lock(&manager.inner).saving {
                    continue;
                }
                let mut files: Vec<(u64, PathBuf)> = Vec::new();
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if let Some(index) = segment_index(&path) {
                            files.push((index, path));
                        }
                    }
                }
                files.sort();
                // Indeks tertinggi masih ditulis; sisanya final.
                let complete = files.len().saturating_sub(1);
                for (index, path) in files.iter().take(complete) {
                    if !seen.insert(path.clone()) {
                        continue;
                    }
                    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                    if bytes == 0 {
                        continue;
                    }
                    let segment = Segment {
                        path: path.clone(),
                        started_ms: started_ms + (*index as i64) * (SEGMENT_SECONDS as i64) * 1000,
                        duration_ms: SEGMENT_SECONDS * 1000,
                        bytes,
                        keyframe: true,
                    };
                    let evicted = {
                        let mut inner = lock(&manager.inner);
                        if inner.generation != generation {
                            return;
                        }
                        inner.ring.push(segment)
                    };
                    for evicted_path in evicted {
                        let _ = std::fs::remove_file(evicted_path);
                    }
                }
                // Seen dibatasi file yang masih ada (ADR-016).
                let present: BTreeSet<PathBuf> = files.into_iter().map(|(_, path)| path).collect();
                seen.retain(|path| present.contains(path));
            }
        });
    }

    /// Simpan `buffer_seconds` terakhir: concat demuxer stream-copy
    /// ke `data/instant-clips/instant-<ts>.mp4` (tmp+rename), lalu
    /// daftarkan ke library via `project::create`. Buffer kosong =
    /// error jelas, tidak ada file dibuat.
    pub fn save_clip(&self) -> Result<Value> {
        let _save_guard = lock(&self.save_lock);
        let (segments, storage) = {
            let mut inner = lock(&self.inner);
            let segments = inner.ring.snapshot_last(inner.settings.buffer_seconds);
            if segments.is_empty() {
                return Err(Error::value("instant buffer is empty; nothing to save yet"));
            }
            inner.saving = true;
            (segments, inner.storage.clone())
        };
        let result = self.save_clip_inner(&segments, &storage);
        lock(&self.inner).saving = false;
        let value = result?;
        if let Some(path) = value["path"].as_str() {
            lock(&self.inner).last_saved = Some(path.to_string());
        }
        Ok(value)
    }

    fn save_clip_inner(&self, segments: &[Segment], storage: &Storage) -> Result<Value> {
        let ffmpeg = config::ffmpeg()?;
        let dir = clips_dir(storage);
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
        let stamp = now_ms();
        let file_name = format!("instant-{stamp}.mp4");
        let destination = dir.join(&file_name);
        let tmp = dir.join(format!(".instant-{stamp}-{}.tmp.mp4", std::process::id()));
        let list_path = dir.join(format!(
            ".instant-{stamp}-{}.concat.txt",
            std::process::id()
        ));
        let mut list = String::new();
        for segment in segments {
            let path = config::path_str(&segment.path).replace('\'', "'\\''");
            list.push_str(&format!("file '{path}'\n"));
        }
        let cleanup = |tmp: &Path, list_path: &Path| {
            let _ = std::fs::remove_file(tmp);
            let _ = std::fs::remove_file(list_path);
        };
        if let Err(error) = std::fs::write(&list_path, list) {
            cleanup(&tmp, &list_path);
            return Err(Error::io(&list_path, &error));
        }
        let output = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-y",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
            ])
            .arg(&list_path)
            .args(["-c", "copy", "-movflags", "+faststart"])
            .arg(&tmp)
            .stdin(Stdio::null())
            .output();
        let output = match output {
            Ok(output) => output,
            Err(error) => {
                cleanup(&tmp, &list_path);
                return Err(Error::io(&ffmpeg, &error));
            }
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            cleanup(&tmp, &list_path);
            return Err(Error::Runtime(format!(
                "instant clip concat failed ({}): {}",
                output.status,
                stderr.trim()
            )));
        }
        // fsync sebelum rename: klip tidak boleh setengah tertulis.
        match std::fs::File::open(&tmp).and_then(|file| file.sync_all()) {
            Ok(()) => {}
            Err(error) => {
                cleanup(&tmp, &list_path);
                return Err(Error::io(&tmp, &error));
            }
        }
        if let Err(error) = std::fs::rename(&tmp, &destination) {
            cleanup(&tmp, &list_path);
            return Err(Error::Io {
                path: destination.clone(),
                message: format!("{} -> {}: {error}", tmp.display(), destination.display()),
            });
        }
        let _ = std::fs::remove_file(&list_path);

        let duration_seconds: f64 =
            segments.iter().map(|s| s.duration_ms).sum::<u64>() as f64 / 1000.0;
        let name = format!("Instant {}", config::now_iso());
        let project = crate::project::create(storage, &destination, &file_name, Some(&name), false)
            .map_err(|error| {
                Error::Runtime(format!(
                    "instant clip saved to {} but project creation failed: {error}",
                    destination.display()
                ))
            })?;
        Ok(json!({
            "ok": true,
            "path": config::path_str(&destination),
            "project_id": project["id"],
            "duration_seconds": duration_seconds,
            "segments": segments.len(),
        }))
    }

    // ------------------------------------------------------------ Hotkey

    #[cfg(windows)]
    fn spawn_hotkey_thread(&self, settings: &InstantSettings) {
        // Parent menambahkan feature Win32_UI_Input_KeyboardAndMouse
        // ke windows-sys di Cargo.toml (RegisterHotKey); GetMessageW /
        // PostThreadMessageW dari Win32_UI_WindowsAndMessaging dan
        // GetCurrentThreadId dari Win32_System_Threading sudah ada.
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
            MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY, WM_QUIT};

        let Ok(hotkey) = parse_hotkey(&settings.hotkey) else {
            return;
        };
        let manager = self.clone();
        let thread_id_slot = lock(&self.inner).hotkey_thread_id.clone();
        std::thread::spawn(move || unsafe {
            thread_id_slot.store(GetCurrentThreadId(), Ordering::SeqCst);
            let mut modifiers: HOT_KEY_MODIFIERS = 0;
            if hotkey.ctrl {
                modifiers |= MOD_CONTROL;
            }
            if hotkey.alt {
                modifiers |= MOD_ALT;
            }
            if hotkey.shift {
                modifiers |= MOD_SHIFT;
            }
            if hotkey.win {
                modifiers |= MOD_WIN;
            }
            modifiers |= MOD_NOREPEAT;
            const HOTKEY_ID: i32 = 1;
            if RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, modifiers, hotkey.vk()) == 0 {
                let mut inner = lock(&manager.inner);
                inner.hotkey_registered = false;
                inner.hotkey_error = Some(format!(
                    "RegisterHotKey {} failed (already used by another app?)",
                    hotkey.normalized()
                ));
                return;
            }
            {
                let mut inner = lock(&manager.inner);
                inner.hotkey_registered = true;
                inner.hotkey_error = None;
            }
            let mut message: MSG = std::mem::zeroed();
            loop {
                let result = GetMessageW(&mut message, std::ptr::null_mut(), 0, 0);
                if result <= 0 || message.message == WM_QUIT {
                    break;
                }
                if message.message == WM_HOTKEY {
                    if let Err(error) = manager.save_clip() {
                        lock(&manager.inner).hotkey_error = Some(error.to_string());
                    }
                }
            }
            UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
            lock(&manager.inner).hotkey_registered = false;
        });
    }

    #[cfg(not(windows))]
    fn spawn_hotkey_thread(&self, _settings: &InstantSettings) {
        // No-op jujur: status hotkey_registered tetap false.
        lock(&self.inner).hotkey_registered = false;
    }

    #[cfg(windows)]
    fn stop_hotkey_thread(&self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
        let thread_id = lock(&self.inner).hotkey_thread_id.load(Ordering::SeqCst);
        if thread_id != 0 {
            unsafe {
                PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
            }
        }
    }

    #[cfg(not(windows))]
    fn stop_hotkey_thread(&self) {}
}

// ---------------------------------------------------------------- Capture plan

struct CapturePlan {
    backend: &'static str,
    encoder: String,
    args: Vec<String>,
    audio_tracks: Vec<String>,
    audio_gap: String,
}

/// Encoder efektif: pilihan eksplisit apa adanya; "auto" mengambil
/// encoder h264 hardware pertama dari deteksi GPU, selain itu
/// libx264. Deteksi bisa memprobe ffmpeg (hasil di-cache gpu.rs).
fn resolve_encoder(settings: &InstantSettings) -> String {
    if settings.encoder != "auto" {
        return settings.encoder.clone();
    }
    let detected = crate::gpu::detect(false);
    detected["encoders"]["h264"]
        .as_array()
        .and_then(|list| list.first())
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| "libx264".to_string())
}

/// Thread encoder dari cap CPU: proporsi core logis, minimal 1.
fn cpu_threads(cpu_cap_percent: u32) -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    ((cores as u64 * u64::from(cpu_cap_percent)) / 100).clamp(1, cores as u64) as usize
}

/// Argumen encoder bersama: bitrate cap keras (maxrate=bitrate),
/// keyframe tiap segmen, preset makin cepat saat cap CPU rendah.
fn encoder_args(settings: &InstantSettings, encoder: &str) -> Vec<String> {
    let gop = (settings.fps as u64 * SEGMENT_SECONDS).to_string();
    let mut args: Vec<String> = vec![
        "-c:v".into(),
        encoder.into(),
        "-b:v".into(),
        format!("{}k", settings.bitrate_kbps),
        "-maxrate".into(),
        format!("{}k", settings.bitrate_kbps),
        "-bufsize".into(),
        format!("{}k", settings.bitrate_kbps * 2),
        "-r".into(),
        settings.fps.to_string(),
        "-g".into(),
        gop.clone(),
        "-keyint_min".into(),
        gop,
        "-sc_threshold".into(),
        "0".into(),
        "-threads".into(),
        cpu_threads(settings.cpu_cap_percent).to_string(),
        "-pix_fmt".into(),
        "yuv420p".into(),
    ];
    let preset = if encoder == "libx264" {
        Some(match settings.cpu_cap_percent {
            0..=15 => "ultrafast",
            16..=25 => "superfast",
            26..=50 => "veryfast",
            _ => "faster",
        })
    } else if encoder.ends_with("_nvenc") {
        Some(if settings.cpu_cap_percent <= 25 {
            "p1"
        } else {
            "p4"
        })
    } else if encoder.ends_with("_qsv") {
        Some(if settings.cpu_cap_percent <= 25 {
            "veryfast"
        } else {
            "medium"
        })
    } else {
        None // amf memakai -quality di bawah, bukan -preset
    };
    if let Some(preset) = preset {
        args.push("-preset".into());
        args.push(preset.into());
    }
    if encoder.ends_with("_amf") {
        args.push("-quality".into());
        args.push(
            if settings.cpu_cap_percent <= 25 {
                "speed"
            } else {
                "balanced"
            }
            .into(),
        );
    }
    args
}

fn segment_args() -> Vec<String> {
    vec![
        "-f".into(),
        "segment".into(),
        "-segment_time".into(),
        SEGMENT_SECONDS.to_string(),
        "-reset_timestamps".into(),
        "1".into(),
        "-segment_format".into(),
        "mp4".into(),
    ]
}

fn capture_plan(settings: &InstantSettings) -> Result<CapturePlan> {
    let encoder = resolve_encoder(settings);
    #[cfg(windows)]
    {
        // ddagrab: capture desktop DXGI. Frame d3d11 di-download ke
        // bgra supaya semua encoder (termasuk libx264) bisa makan.
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "warning".into(),
            "-nostdin".into(),
            "-y".into(),
            "-f".into(),
            "ddagrab".into(),
            "-framerate".into(),
            settings.fps.to_string(),
            "-i".into(),
            "desktop".into(),
            "-vf".into(),
            "hwdownload,format=bgra".into(),
            "-an".into(),
        ];
        args.extend(encoder_args(settings, &encoder));
        args.extend(segment_args());
        let requested: Vec<&str> = [
            (settings.capture_system_audio, "system"),
            (settings.capture_mic, "mic"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .collect();
        let audio_gap = if requested.is_empty() {
            String::new()
        } else {
            format!(
                "audio {} requested but not captured in v1 (ddagrab video only; separate wasapi/dshow tracks not wired yet)",
                requested.join("+")
            )
        };
        Ok(CapturePlan {
            backend: "ddagrab",
            encoder,
            args,
            audio_tracks: Vec::new(),
            audio_gap,
        })
    }
    #[cfg(not(windows))]
    {
        if std::env::var("CLIEPP_INSTANT_SYNTHETIC").as_deref() != Ok("1") {
            return Err(Error::Runtime(
                "instant capture is only supported on Windows (ddagrab); \
                 set CLIEPP_INSTANT_SYNTHETIC=1 for the synthetic test source"
                    .to_string(),
            ));
        }
        // Sumber sintetis dev/test: pola test + nada sine sebagai
        // satu track audio, supaya jalur segment/concat/project
        // teruji penuh tanpa layar.
        let mut args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "warning".into(),
            "-nostdin".into(),
            "-y".into(),
            "-re".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            format!("testsrc2=size=640x360:rate={}", settings.fps),
            "-re".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=1000:sample_rate=48000".into(),
            "-map".into(),
            "0:v".into(),
            "-map".into(),
            "1:a".into(),
        ];
        args.extend(encoder_args(settings, &encoder));
        args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "128k".into(),
            "-shortest".into(),
        ]);
        args.extend(segment_args());
        Ok(CapturePlan {
            backend: "synthetic-lavfi",
            encoder,
            args,
            audio_tracks: vec!["synthetic-sine".to_string()],
            audio_gap: String::new(),
        })
    }
}

fn segment_index(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_string_lossy();
    let stem = name.strip_prefix("seg-")?.strip_suffix(".mp4")?;
    stem.parse().ok()
}

fn remove_segments(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if segment_index(&path).is_some() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn log_tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let tail: Vec<&str> = text.lines().rev().take(3).collect();
    let mut lines: Vec<&str> = tail.into_iter().rev().collect();
    if lines.is_empty() {
        lines.push("(no ffmpeg output)");
    }
    lines.join(" | ")
}

/// Autostart hanya centang eksplisit user: registry Run user scope.
/// Default mati; mematikan menghapus entri. Bukan service/task.
#[cfg(windows)]
fn apply_autostart(enabled: bool) -> Result<()> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "Cliepp\0".encode_utf16().collect();
    let mut key: HKEY = std::ptr::null_mut();
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if opened != 0 {
        return Err(Error::Runtime(format!(
            "autostart registry open failed: {opened}"
        )));
    }
    let result = if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| Error::Runtime(format!("autostart current_exe: {e}")))?;
        let value: Vec<u16> = format!("\"{}\"", exe.display())
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                value.as_ptr() as *const u8,
                (value.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteValueW(key, name.as_ptr()) }
    };
    unsafe { RegCloseKey(key) };
    if enabled && result != 0 {
        return Err(Error::Runtime(format!(
            "autostart registry write failed: {result}"
        )));
    }
    Ok(())
}

#[cfg(not(windows))]
fn apply_autostart(_enabled: bool) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_dir;

    fn segment(name: &str, duration_ms: u64, bytes: u64) -> Segment {
        Segment {
            path: PathBuf::from(name),
            started_ms: 0,
            duration_ms,
            bytes,
            keyframe: true,
        }
    }

    #[test]
    fn default_mati_total() {
        let settings = InstantSettings::default();
        assert!(!settings.enabled);
        assert!(!settings.tray);
        assert!(!settings.autostart);
        assert_eq!(settings.hotkey, "F8");
        assert_eq!(settings.buffer_seconds, 60);
        assert_eq!(settings.ram_cap_mb, 512);
        assert_eq!(settings.cpu_cap_percent, 25);
        assert_eq!(settings.fps, 30);
        assert_eq!(settings.bitrate_kbps, 8000);
        assert!(settings.capture_system_audio);
        assert!(!settings.capture_mic);
        assert_eq!(settings.encoder, "auto");
        settings.validate().unwrap();

        // Manager baru tanpa file settings: off, start ditolak.
        let storage = Storage::at(temp_dir("instant-default"));
        let manager = InstantManager::new(storage);
        let status = manager.status();
        assert_eq!(status["enabled"], false);
        assert_eq!(status["state"], "off");
        assert_eq!(status["indicator_visible"], false);
        assert_eq!(status["hotkey_registered"], false);
        assert!(manager.start().is_err());
        // Buffer kosong: save_clip error jelas.
        let error = manager.save_clip().unwrap_err().to_string();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn validasi_settings() {
        for bad in [
            json!({"buffer_seconds": 0}),
            json!({"buffer_seconds": 601}),
            json!({"ram_cap_mb": 16}),
            json!({"cpu_cap_percent": 0}),
            json!({"cpu_cap_percent": 101}),
            json!({"fps": 5}),
            json!({"fps": 240}),
            json!({"bitrate_kbps": 100}),
            json!({"encoder": "h264_videotoolbox"}),
            json!({"hotkey": ""}),
            json!({"hotkey": "Ctrl+"}),
            json!({"enabled": "yes"}),
            json!({"buffer_seconds": 60.5}),
            json!({"buffer_seconds": -5}),
            json!({"tidak_dikenal": true}),
            json!("bukan objek"),
        ] {
            assert!(InstantSettings::from_json(&bad).is_err(), "{bad}");
        }
        let ok = InstantSettings::from_json(&json!({
            "enabled": true, "hotkey": "ctrl+shift+f9", "fps": 60,
            "encoder": "h264_nvenc", "capture_mic": true
        }))
        .unwrap();
        assert!(ok.enabled);
        assert_eq!(ok.hotkey, "Ctrl+Shift+F9");
        assert_eq!(ok.buffer_seconds, 60); // absen = default
    }

    #[test]
    fn hotkey_parse() {
        let plain = parse_hotkey("F8").unwrap();
        assert_eq!(plain.key, "F8");
        assert!(!plain.ctrl && !plain.alt && !plain.shift && !plain.win);
        assert_eq!(plain.vk(), 0x77);
        assert_eq!(plain.normalized(), "F8");

        let combo = parse_hotkey("win+alt+K").unwrap();
        assert!(combo.win && combo.alt && !combo.ctrl);
        assert_eq!(combo.normalized(), "Alt+Win+K");
        assert_eq!(parse_hotkey("ctrl+5").unwrap().vk(), b'5' as u32);
        assert_eq!(parse_hotkey("F24").unwrap().vk(), 0x87);
        assert_eq!(
            parse_hotkey(" shift + f1 ").unwrap().normalized(),
            "Shift+F1"
        );

        for bad in [
            "",
            "   ",
            "Ctrl",
            "Ctrl+Alt",
            "Ctrl+Ctrl+F8",
            "F8+F9",
            "A+B",
            "F0",
            "F25",
            "F08",
            "Escape",
            "Ctrl++F8",
            "+F8",
            "Hyper+F8",
        ] {
            assert!(parse_hotkey(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ring_cap_durasi_drop_tertua() {
        // Cap 6 dtk: segmen 2 dtk ke-4 meng-evict yang tertua.
        let mut ring = RingBuffer::new(6, 512);
        for i in 0..3 {
            assert!(ring
                .push(segment(&format!("seg-{i}.mp4"), 2000, 100))
                .is_empty());
        }
        let evicted = ring.push(segment("seg-3.mp4", 2000, 100));
        assert_eq!(evicted, vec![PathBuf::from("seg-0.mp4")]);
        assert_eq!(ring.len(), 3);
        assert_eq!(ring.buffered_ms(), 6000);
        assert_eq!(ring.dropped_segments(), 1);
        assert_eq!(ring.dropped_bytes(), 100);
        // Snapshot 4 dtk terakhir: dua segmen terbaru, kronologis.
        let snapshot = ring.snapshot_last(4);
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot[0].path, PathBuf::from("seg-2.mp4"));
        assert_eq!(snapshot[1].path, PathBuf::from("seg-3.mp4"));
        // Snapshot melebihi isi: semua yang ada.
        assert_eq!(ring.snapshot_last(60).len(), 3);
        let stats = ring.stats();
        assert_eq!(stats["buffered_seconds"], 6.0);
        assert_eq!(stats["dropped_segments"], 1);
    }

    #[test]
    fn ring_cap_bytes_dan_segmen_raksasa() {
        // Cap 1 MiB: dua segmen 600 KiB tidak muat bersama.
        let mut ring = RingBuffer::new(600, 1);
        assert!(ring.push(segment("a.mp4", 2000, 600 * 1024)).is_empty());
        let evicted = ring.push(segment("b.mp4", 2000, 600 * 1024));
        assert_eq!(evicted, vec![PathBuf::from("a.mp4")]);
        assert!(ring.buffered_bytes() <= 1024 * 1024);
        // Segmen tunggal > cap ditolak tanpa mengosongkan buffer.
        let rejected = ring.push(segment("raksasa.mp4", 2000, 2 * 1024 * 1024));
        assert_eq!(rejected, vec![PathBuf::from("raksasa.mp4")]);
        assert_eq!(ring.len(), 1);
        assert_eq!(ring.snapshot_last(60)[0].path, PathBuf::from("b.mp4"));
        assert_eq!(ring.dropped_segments(), 2);
        // Segmen lebih panjang dari cap durasi juga ditolak.
        let mut ring = RingBuffer::new(5, 512);
        assert_eq!(ring.push(segment("panjang.mp4", 6000, 10)).len(), 1);
        assert!(ring.is_empty());
        // Resize mengecil meng-evict.
        let mut ring = RingBuffer::new(60, 512);
        for i in 0..5 {
            ring.push(segment(&format!("s{i}.mp4"), 2000, 10));
        }
        let evicted = ring.resize(6, 512);
        assert_eq!(evicted.len(), 2);
        assert_eq!(ring.len(), 3);
    }

    #[test]
    fn settings_roundtrip_storage_temp() {
        let dir = temp_dir("instant-settings");
        let storage = Storage::at(dir.clone());
        // Absen = default mati.
        assert_eq!(
            InstantSettings::load(&storage).unwrap(),
            InstantSettings::default()
        );
        let settings = InstantSettings {
            enabled: true,
            tray: true,
            hotkey: "Ctrl+F9".to_string(),
            buffer_seconds: 90,
            capture_mic: true,
            encoder: "libx264".to_string(),
            ..InstantSettings::default()
        };
        settings.save(&storage).unwrap();
        assert!(dir.join("instant.json").is_file());
        assert_eq!(InstantSettings::load(&storage).unwrap(), settings);
        // JSON roundtrip murni juga sama.
        assert_eq!(
            InstantSettings::from_json(&settings.to_json()).unwrap(),
            settings
        );
        // File rusak = error menyebut path, bukan default diam-diam.
        std::fs::write(dir.join("instant.json"), "{rusak").unwrap();
        assert!(InstantSettings::load(&storage).is_err());
        std::fs::write(dir.join("instant.json"), "{\"fps\": 999}").unwrap();
        let error = InstantSettings::load(&storage).unwrap_err().to_string();
        assert!(error.contains("instant.json"), "{error}");
    }

    #[test]
    fn update_settings_patch_dan_mati() {
        let dir = temp_dir("instant-update");
        let storage = Storage::at(dir.clone());
        let manager = InstantManager::new(storage.clone());
        let status = manager
            .update_settings(json!({"enabled": true, "buffer_seconds": 30}))
            .unwrap();
        assert_eq!(status["enabled"], true);
        assert_eq!(status["state"], "armed");
        assert_eq!(status["buffer_seconds"], 30);
        assert_eq!(status["hotkey"], "F8"); // patch tidak mereset lain
        assert!(InstantSettings::load(&storage).unwrap().enabled);
        // Patch invalid ditolak dan tidak menimpa file.
        assert!(manager.update_settings(json!({"fps": 1})).is_err());
        assert_eq!(InstantSettings::load(&storage).unwrap().fps, 30);
        let status = manager.update_settings(json!({"enabled": false})).unwrap();
        assert_eq!(status["state"], "off");
        assert!(!InstantSettings::load(&storage).unwrap().enabled);
    }
}
