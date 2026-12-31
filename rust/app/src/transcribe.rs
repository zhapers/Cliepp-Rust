//! Padanan `clipx/transcribe.py` wave 4: preset GGML whisper.cpp
//! (ADR-004/021), unduh model terverifikasi, VAD manual + stitch/remap,
//! transkrip DTW, post-filter hallucination, `_refine_segment_words`,
//! `parse_srt`, `load_transcript`.
//!
//! Penyimpangan sadar dari asli (ADR-021): model custom CTranslate2/HF
//! tidak didukung; custom = file `.bin` GGML lokal. Range klip memakai
//! filter ffmpeg + parameter VAD tuned yang sama dengan jalur penuh.
//! Teks hasil model GGML tidak byte-sama CT2 (engine beda).
//!
//! Memory (ADR-016): context/state whisper dibuat per job dan dilepas
//! sesudahnya; buffer PCM dibebaskan di akhir job; tidak ada cache
//! session model. VAD context cache tepat satu entri (bounded) karena
//! `WhisperVadContext::new` whisper-rs membocorkan CString path-nya.

use std::ffi::{c_int, c_void};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use whisper_rs::{
    DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext,
    WhisperContextParameters, WhisperVadContext, WhisperVadContextParams, WhisperVadParams,
};

use crate::config::{self, Error, Result};

/// Progress job: (fraksi 0..1, pesan). Sama bentuk `Progress` asli.
pub type Progress<'a> = &'a (dyn Fn(f64, &str) + Sync);

const SAMPLE_RATE: usize = 16_000;
/// Batas buffer PCM satu job (~4,6 jam audio): buffer stream/drop
/// eksplisit ADR-016, bukan tumbuh tanpa batas.
const MAX_PCM_SAMPLES: usize = SAMPLE_RATE * 60 * 60 * 4 + SAMPLE_RATE * 60 * 36;

// ---------------------------------------------------------------- Katalog

#[derive(Debug, Clone, Copy)]
pub struct ModelFile {
    pub file: &'static str,
    pub repo_id: &'static str,
    pub url: &'static str,
    pub size_bytes: u64,
    /// SHA-256 LFS resmi HuggingFace (tree API), dipin di kode.
    pub sha256: &'static str,
}

#[derive(Debug, Clone)]
pub struct Preset {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub description: &'static str,
    pub last_modified: &'static str,
    pub model: ModelFile,
    pub dtw: DtwModelPreset,
    /// Nama model/repo CT2 lama yang dipetakan ke preset ini (migrasi).
    pub legacy: &'static [&'static str],
}

const HF_GGML: &str = "ggerganov/whisper.cpp";

/// Preset terkunci Sul (HANDOFF wave 3): nama UI sama, file GGML resmi
/// `ggerganov/whisper.cpp`. Ukuran byte + SHA-256 LFS dari HF tree API
/// 2026-12-31. `size_mb` API = MiB (465,0/833,7/1549,3), byte persis di sini.
pub const PRESETS: [Preset; 3] = [
    Preset {
        id: "low",
        title: "Low Quality",
        subtitle: "Multibahasa Ringan · small",
        description: "Cepat & hemat RAM untuk spesifikasi standar (default saat ini).",
        last_modified: "2024-10-29",
        model: ModelFile {
            file: "ggml-small.bin",
            repo_id: HF_GGML,
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
            size_bytes: 487_601_967,
            sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        },
        dtw: DtwModelPreset::Small,
        legacy: &["small", "Systran/faster-whisper-small"],
    },
    Preset {
        id: "medium",
        title: "Medium Quality",
        subtitle: "Multibahasa Terbaru · Turbo Q8_0",
        description: "Arsitektur large-v3-turbo Q8_0: 2x lebih ringan dari versi penuh, akurat untuk ID & multibahasa.",
        last_modified: "2024-10-29",
        model: ModelFile {
            file: "ggml-large-v3-turbo-q8_0.bin",
            repo_id: HF_GGML,
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin",
            size_bytes: 874_188_075,
            sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
        },
        dtw: DtwModelPreset::LargeV3Turbo,
        legacy: &["Zoont/faster-whisper-large-v3-turbo-int8-ct2"],
    },
    Preset {
        id: "best",
        title: "Best Quality",
        subtitle: "Multibahasa Maksimal · Large-v3 Turbo",
        description: "Konversi GGML (whisper.cpp) dari openai/whisper-large-v3-turbo dengan akurasi maksimal.",
        last_modified: "2024-10-29",
        model: ModelFile {
            file: "ggml-large-v3-turbo.bin",
            repo_id: HF_GGML,
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
            size_bytes: 1_624_555_275,
            sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        },
        dtw: DtwModelPreset::LargeV3Turbo,
        legacy: &["deepdml/faster-whisper-large-v3-turbo-ct2"],
    },
];

/// VAD Silero GGML resmi `ggml-org/whisper-vad` (~885 KB). Dibundel di
/// zip portable (packaging wave 8); bila belum ada di samping exe,
/// diunduh terverifikasi ke folder model saat pertama dibutuhkan.
pub const VAD_MODEL: ModelFile = ModelFile {
    file: "ggml-silero-v6.2.0.bin",
    repo_id: "ggml-org/whisper-vad",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin",
    size_bytes: 885_098,
    sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
};

pub fn preset_by_id(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Round setengah-genap seperti `round()` Python.
pub fn py_round(value: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    (value * factor).round_ties_even() / factor
}

fn size_mb_mib(bytes: u64) -> f64 {
    py_round(bytes as f64 / 1_048_576.0, 1)
}

fn disk_mb(bytes: u64) -> f64 {
    py_round(bytes as f64 / 1_000_000.0, 1)
}

// ---------------------------------------------------------------- Sumber

#[derive(Debug, Clone)]
pub enum Source {
    Preset(&'static Preset),
    LocalBin(PathBuf),
    /// Repo/URL HuggingFace: format CT2/PyTorch, ditolak jujur (ADR-021).
    HfRepo(String),
}

impl Source {
    /// Nilai kanonis yang disimpan di WHISPER_MODEL / field `model`.
    pub fn model_arg(&self) -> String {
        match self {
            Source::Preset(preset) => preset.model.file.to_string(),
            Source::LocalBin(path) => config::path_str(path),
            Source::HfRepo(repo) => repo.clone(),
        }
    }
    pub fn tier(&self) -> &'static str {
        match self {
            Source::Preset(preset) => preset.id,
            _ => "custom",
        }
    }
}

pub fn ct2_reject_message(repo: &str) -> String {
    format!(
        "Repo '{repo}' memakai format CTranslate2/PyTorch yang tidak didukung versi Rust. \
         Gunakan preset GGML (low/medium/best) atau file .bin GGML lokal."
    )
}

fn is_hf_repo(value: &str) -> bool {
    let mut parts = value.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    valid(owner) && valid(repo) && !value.contains("..")
}

/// Klasifikasi sumber: preset id/file/legacy CT2 preset, file `.bin`
/// lokal, atau repo HF (ditolak di jalur pakai, dilaporkan di inspect).
pub fn classify_source(raw: &str) -> Result<Source> {
    let value = raw.trim();
    if value.is_empty() || value.contains('\n') || value.contains('\r') {
        return Err(Error::value(
            "Masukkan ID model atau URL HuggingFace yang valid.",
        ));
    }
    let lower = value.to_lowercase();
    for preset in &PRESETS {
        if lower == preset.id || value == preset.model.file || preset.legacy.contains(&value) {
            return Ok(Source::Preset(preset));
        }
    }
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("huggingface.co/")
        || lower.starts_with("www.huggingface.co/")
        || lower.starts_with("hf.co/")
    {
        let url = if value.contains("://") {
            value.to_string()
        } else {
            format!("https://{value}")
        };
        let rest = url.split("://").nth(1).unwrap_or("");
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        if !matches!(
            host.to_lowercase().as_str(),
            "huggingface.co" | "www.huggingface.co" | "hf.co"
        ) {
            return Err(Error::value(
                "URL kustom harus berasal dari domain huggingface.co.",
            ));
        }
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() < 2 {
            return Err(Error::value(
                "URL HuggingFace harus mengarah ke repositori, contoh: https://huggingface.co/owner/repo",
            ));
        }
        let owner = segs[0];
        let repo = segs[1].strip_suffix(".git").unwrap_or(segs[1]);
        if matches!(owner, "models" | "datasets" | "spaces" | "docs") {
            return Err(Error::value(
                "URL harus langsung mengarah ke repositori model (owner/repo).",
            ));
        }
        let candidate = format!("{owner}/{repo}");
        if !is_hf_repo(&candidate) {
            return Err(Error::value("Nama repositori HuggingFace tidak valid."));
        }
        return Ok(Source::HfRepo(candidate));
    }
    let local = Path::new(value);
    if local.is_file() {
        if local
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bin"))
        {
            return Ok(Source::LocalBin(local.to_path_buf()));
        }
        return Err(Error::value(format!(
            "file model lokal harus .bin GGML: {}",
            config::path_str(local)
        )));
    }
    if lower.ends_with(".bin") {
        return Err(Error::value(format!(
            "file model GGML tidak ditemukan: {value}"
        )));
    }
    if is_hf_repo(value) {
        return Ok(Source::HfRepo(value.to_string()));
    }
    Err(Error::value(
        "Model Whisper tidak dikenali. Pilih preset GGML (low/medium/best) atau file .bin GGML lokal.",
    ))
}

/// Padanan `parse_whisper_source` untuk jalur pakai: HF custom ditolak.
pub fn parse_source(raw: &str) -> Result<Source> {
    match classify_source(raw)? {
        Source::HfRepo(repo) => Err(Error::value(ct2_reject_message(&repo))),
        source => Ok(source),
    }
}

// ---------------------------------------------------------------- Status

fn file_info(path: &Path, expected_bytes: Option<u64>) -> (bool, String, f64) {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {
            let installed = expected_bytes.is_none_or(|want| meta.len() == want);
            (installed, config::path_str(path), disk_mb(meta.len()))
        }
        _ => (false, String::new(), 0.0),
    }
}

/// Folder model efektif: pilihan user (`whisper_dir`) atau default
/// storage `models/whisper` di dalam folder app/data (portable).
pub fn effective_dir(cache_dir: &str, default_dir: &Path) -> PathBuf {
    let custom = cache_dir.trim();
    if custom.is_empty() {
        default_dir.to_path_buf()
    } else {
        PathBuf::from(custom)
    }
}

/// Padanan `whisper_models_status`: bentuk JSON sama asli, nilai GGML.
pub fn models_status(current_model: &str, cache_dir: &str, default_dir: &Path) -> Value {
    let dir = effective_dir(cache_dir, default_dir);
    let raw = current_model.trim();
    let (active_source, tier, custom_source) =
        match classify_source(if raw.is_empty() { "small" } else { raw }) {
            Ok(source @ Source::Preset(_)) => (source.model_arg(), source.tier(), String::new()),
            Ok(source) => {
                let arg = source.model_arg();
                (arg.clone(), "custom", arg)
            }
            Err(_) => {
                let arg = if raw.is_empty() {
                    "small".to_string()
                } else {
                    raw.to_string()
                };
                (arg.clone(), "custom", arg)
            }
        };
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|preset| {
            let (installed, path, disk) =
                file_info(&dir.join(preset.model.file), Some(preset.model.size_bytes));
            json!({
                "id": preset.id,
                "title": preset.title,
                "subtitle": preset.subtitle,
                "model": preset.model.file,
                "repo_id": preset.model.repo_id,
                "url": format!("https://huggingface.co/{}", preset.model.repo_id),
                "size_mb": size_mb_mib(preset.model.size_bytes),
                "last_modified": preset.last_modified,
                "multilingual": true,
                "description": preset.description,
                "installed": installed,
                "path": path,
                "disk_mb": disk,
                "active": tier == preset.id,
            })
        })
        .collect();
    let custom_info = if custom_source.is_empty() {
        json!({"installed": false, "path": "", "disk_mb": 0.0})
    } else {
        match classify_source(&custom_source) {
            Ok(Source::LocalBin(path)) => {
                let (installed, path, disk) = file_info(&path, None);
                json!({"installed": installed, "path": path, "disk_mb": disk})
            }
            _ => json!({"installed": false, "path": "", "disk_mb": 0.0}),
        }
    };
    json!({
        "current": active_source,
        "active_tier": tier,
        "cache_dir": cache_dir.trim(),
        "effective_cache_dir": config::path_str(&dir),
        "custom_source": custom_source,
        "custom_info": custom_info,
        "presets": presets,
        // Alias PyTorch->CT2 lama tidak berlaku lagi (ADR-021).
        "pytorch_aliases": {},
    })
}

/// Padanan `inspect_hf_whisper_repo`: bentuk sama, tanpa network.
/// HF custom dilaporkan tidak kompatibel, bukan pura-pura bisa.
pub fn inspect_source(raw: &str, cache_dir: &str, default_dir: &Path) -> Result<Value> {
    let dir = effective_dir(cache_dir, default_dir);
    match classify_source(raw)? {
        Source::Preset(preset) => {
            let (installed, path, disk) =
                file_info(&dir.join(preset.model.file), Some(preset.model.size_bytes));
            Ok(json!({
                "source": preset.model.file,
                "repo_id": preset.model.repo_id,
                "url": format!("https://huggingface.co/{}", preset.model.repo_id),
                "compatible": true,
                "size_mb": size_mb_mib(preset.model.size_bytes),
                "last_modified": preset.last_modified,
                "suggested_repo": "",
                "error": "",
                "installed": installed,
                "path": path,
                "disk_mb": disk,
            }))
        }
        Source::LocalBin(path) => {
            let (installed, path_str, disk) = file_info(&path, None);
            Ok(json!({
                "source": path_str,
                "repo_id": path_str,
                "url": "",
                "compatible": true,
                "size_mb": disk,
                "last_modified": "",
                "suggested_repo": "",
                "error": "",
                "installed": installed,
                "path": path_str,
                "disk_mb": disk,
            }))
        }
        Source::HfRepo(repo) => Ok(json!({
            "source": repo,
            "repo_id": repo,
            "url": format!("https://huggingface.co/{repo}"),
            "compatible": false,
            "size_mb": 0.0,
            "last_modified": "",
            "suggested_repo": "",
            "error": ct2_reject_message(&repo),
            "installed": false,
            "path": "",
            "disk_mb": 0.0,
        })),
    }
}

// ---------------------------------------------------------------- SHA-256
// Streaming tangan (dep yang ada tidak punya sha256; project.rs punya
// versi sekali-jalan untuk data kecil). Teruji vektor + differential
// lawan project::sha256_hex di test modul ini.

pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffer_len: usize,
    total_len: u64,
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Sha256 {
    pub fn new() -> Self {
        Sha256 {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0; 64],
            buffer_len: 0,
            total_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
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
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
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

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buffer_len > 0 {
            let take = (64 - self.buffer_len).min(data.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&data[..take]);
            self.buffer_len += take;
            data = &data[take..];
            if self.buffer_len == 64 {
                let block = self.buffer;
                Self::compress(&mut self.state, &block);
                self.buffer_len = 0;
            }
        }
        while data.len() >= 64 {
            Self::compress(&mut self.state, &data[..64]);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffer_len = data.len();
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buffer_len != 56 {
            self.update(&[0]);
        }
        // Panjang bit ditulis manual agar total_len tidak ikut berubah.
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        Self::compress(&mut self.state, &block);
        self.state.iter().map(|v| format!("{v:08x}")).collect()
    }
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

pub fn sha256_file_hex(path: &Path, cancel: Option<&AtomicBool>) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::io(path, &e))?;
    let mut hasher = Sha256::new();
    let mut chunk = [0u8; 256 * 1024];
    loop {
        if cancelled(cancel) {
            return Err(Error::Runtime("unduhan model Whisper dibatalkan".into()));
        }
        let read = file.read(&mut chunk).map_err(|e| Error::io(path, &e))?;
        if read == 0 {
            break;
        }
        hasher.update(&chunk[..read]);
    }
    Ok(hasher.finalize_hex())
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

// ---------------------------------------------------------------- Unduh

fn download_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        // Body besar: tanpa timeout total; cancel dicek per chunk.
        .timeout_recv_body(None)
        .timeout_global(None)
        .http_status_as_error(false)
        .max_redirects(10)
        .build()
        .into()
}

/// Unduh satu file model: `.part` + resume Range bila server dukung,
/// verifikasi ukuran + SHA-256, rename atomic. Cancel menyimpan `.part`
/// untuk resume; hash salah menghapus `.part` (tidak bisa dipercaya).
/// `on_bytes(done, total)` untuk progress pemanggil.
pub fn download_file(
    model: &ModelFile,
    dest_dir: &Path,
    cancel: Option<&AtomicBool>,
    on_bytes: &dyn Fn(u64, u64),
) -> Result<PathBuf> {
    download_file_from(model.url, model, dest_dir, cancel, on_bytes)
}

/// Jalur sama dengan URL eksplisit: test lokal memakai server 127.0.0.1;
/// produksi selalu URL HF resmi katalog di atas.
pub fn download_file_from(
    url: &str,
    model: &ModelFile,
    dest_dir: &Path,
    cancel: Option<&AtomicBool>,
    on_bytes: &dyn Fn(u64, u64),
) -> Result<PathBuf> {
    if cancelled(cancel) {
        return Err(Error::Runtime("unduhan model Whisper dibatalkan".into()));
    }
    std::fs::create_dir_all(dest_dir).map_err(|e| Error::io(dest_dir, &e))?;
    let dest = dest_dir.join(model.file);
    let part = dest_dir.join(format!("{}.part", model.file));
    let mut done = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if done > model.size_bytes {
        let _ = std::fs::remove_file(&part);
        done = 0;
    }
    if done == model.size_bytes && done > 0 {
        // .part lengkap dari sesi sebelumnya: verifikasi tanpa network.
        if sha256_file_hex(&part, cancel)? == model.sha256 {
            std::fs::rename(&part, &dest).map_err(|e| Error::io(&dest, &e))?;
            on_bytes(done, model.size_bytes);
            return Ok(dest);
        }
        let _ = std::fs::remove_file(&part);
        done = 0;
    }
    let agent = download_agent();
    let mut request = agent.get(url).header(
        "User-Agent",
        format!("Cliepp/{}", env!("CARGO_PKG_VERSION")),
    );
    if done > 0 {
        request = request.header("Range", format!("bytes={done}-"));
    }
    let mut response = request
        .call()
        .map_err(|e| Error::Runtime(format!("gagal mengunduh {} dari {url}: {e}", model.file)))?;
    let status = response.status().as_u16();
    let append = match status {
        206 if done > 0 => true,
        200 => false,
        _ => {
            return Err(Error::Runtime(format!(
                "gagal mengunduh {} dari {url}: HTTP {status}",
                model.file
            )))
        }
    };
    if !append {
        done = 0;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&part)
        .map_err(|e| Error::io(&part, &e))?;
    let mut reader = response.body_mut().as_reader();
    let mut chunk = [0u8; 256 * 1024];
    loop {
        if cancelled(cancel) {
            drop(file);
            return Err(Error::Runtime("unduhan model Whisper dibatalkan".into()));
        }
        let read = reader.read(&mut chunk).map_err(|e| {
            Error::Runtime(format!(
                "unduhan {} terputus di {} byte ({}): {e}",
                model.file,
                done,
                config::path_str(&part)
            ))
        })?;
        if read == 0 {
            break;
        }
        file.write_all(&chunk[..read])
            .map_err(|e| Error::io(&part, &e))?;
        done += read as u64;
        if done > model.size_bytes {
            drop(file);
            let _ = std::fs::remove_file(&part);
            return Err(Error::Runtime(format!(
                "unduhan {} melebihi ukuran resmi {} byte dari {url}; file dibuang: {}",
                model.file,
                model.size_bytes,
                config::path_str(&part)
            )));
        }
        on_bytes(done, model.size_bytes);
    }
    file.sync_all().map_err(|e| Error::io(&part, &e))?;
    drop(file);
    if done != model.size_bytes {
        return Err(Error::Runtime(format!(
            "unduhan {} tidak lengkap: {done}/{} byte, tersimpan untuk resume di {}",
            model.file,
            model.size_bytes,
            config::path_str(&part)
        )));
    }
    let actual = sha256_file_hex(&part, cancel)?;
    if actual != model.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(Error::Runtime(format!(
            "SHA-256 {} tidak cocok (diharapkan {}, dapat {actual}); file dibuang: {}",
            model.file,
            model.sha256,
            config::path_str(&part)
        )));
    }
    std::fs::rename(&part, &dest).map_err(|e| Error::io(&dest, &e))?;
    Ok(dest)
}

static DOWNLOAD_LOCK: Mutex<()> = Mutex::new(());

/// Padanan `download_whisper_model`: preset diunduh + VAD dipastikan ada.
/// Hasil `{model, repo_id, installed, path, disk_mb}` sama asli.
pub fn download_model(
    raw_source: &str,
    cache_dir: &str,
    default_dir: &Path,
    progress: Option<Progress>,
    cancel: Option<&AtomicBool>,
) -> Result<Value> {
    let source = parse_source(raw_source)?;
    let dir = effective_dir(cache_dir, default_dir);
    match &source {
        Source::LocalBin(path) => {
            let (installed, path_str, disk) = file_info(path, None);
            Ok(json!({
                "model": path_str, "repo_id": path_str,
                "installed": installed, "path": path_str, "disk_mb": disk,
            }))
        }
        Source::Preset(preset) => {
            // Satu unduhan model pada satu waktu, seperti _whisper_dl_lock.
            let _guard = loop {
                if cancelled(cancel) {
                    return Err(Error::Runtime("unduhan model Whisper dibatalkan".into()));
                }
                match DOWNLOAD_LOCK.try_lock() {
                    Ok(guard) => break guard,
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            };
            let dest = dir.join(preset.model.file);
            let (installed, _, _) = file_info(&dest, Some(preset.model.size_bytes));
            if installed {
                if let Some(progress) = progress {
                    progress(0.98, &format!("{} sudah terpasang", preset.model.file));
                }
            } else {
                if let Some(progress) = progress {
                    progress(0.02, &format!("Memeriksa {}...", preset.model.repo_id));
                    progress(0.03, &format!("Mengunduh {}...", preset.model.file));
                }
                let file_name = preset.model.file;
                download_file(&preset.model, &dir, cancel, &|done, total| {
                    if let Some(progress) = progress {
                        let frac = (0.03 + 0.94 * (done as f64 / total.max(1) as f64)).min(0.97);
                        progress(
                            frac,
                            &format!(
                                "Mengunduh {file_name} ({:.0}/{:.0} MB)",
                                done as f64 / 1_000_000.0,
                                total as f64 / 1_000_000.0
                            ),
                        );
                    }
                })?;
            }
            ensure_vad_file(&dir, progress, cancel)?;
            let (installed, path, disk) = file_info(&dest, Some(preset.model.size_bytes));
            if let Some(progress) = progress {
                progress(1.0, &format!("{} siap digunakan", preset.model.file));
            }
            Ok(json!({
                "model": preset.model.file,
                "repo_id": preset.model.repo_id,
                "installed": installed,
                "path": path,
                "disk_mb": disk,
            }))
        }
        Source::HfRepo(repo) => Err(Error::value(ct2_reject_message(repo))),
    }
}

/// Padanan `delete_whisper_cache`: hanya file preset di folder model.
pub fn delete_model(raw_source: &str, cache_dir: &str, default_dir: &Path) -> Result<Value> {
    let source = parse_source(raw_source)?;
    let dir = effective_dir(cache_dir, default_dir);
    match &source {
        Source::Preset(preset) => {
            let dest = dir.join(preset.model.file);
            let removed = dest.is_file();
            if removed {
                std::fs::remove_file(&dest).map_err(|e| Error::io(&dest, &e))?;
            }
            let part = dir.join(format!("{}.part", preset.model.file));
            if part.is_file() {
                let _ = std::fs::remove_file(&part);
            }
            Ok(json!({"removed": removed, "repo_id": preset.model.repo_id}))
        }
        _ => Err(Error::value(
            "Hanya cache model preset GGML yang bisa dihapus.",
        )),
    }
}

/// Lokasi VAD: folder model, lalu bundel samping exe (`models/` / exe).
pub fn vad_file_candidates(model_dir: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![model_dir.join(VAD_MODEL.file)];
    if let Some(exe_dir) = config::exe_dir() {
        candidates.push(exe_dir.join("models").join(VAD_MODEL.file));
        candidates.push(exe_dir.join(VAD_MODEL.file));
    }
    candidates
}

pub fn find_vad_file(model_dir: &Path) -> Option<PathBuf> {
    vad_file_candidates(model_dir).into_iter().find(|path| {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == VAD_MODEL.size_bytes)
    })
}

pub fn ensure_vad_file(
    model_dir: &Path,
    progress: Option<Progress>,
    cancel: Option<&AtomicBool>,
) -> Result<PathBuf> {
    if let Some(path) = find_vad_file(model_dir) {
        return Ok(path);
    }
    if let Some(progress) = progress {
        progress(0.98, "Mengunduh model VAD Silero...");
    }
    download_file(&VAD_MODEL, model_dir, cancel, &|_, _| {})
}

// ---------------------------------------------------------------- Refine

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub w: String,
    pub s: f64,
    pub e: f64,
}

fn word_json(word: &Word) -> Value {
    json!({"w": word.w, "s": word.s, "e": word.e})
}

/// Port `_refine_segment_words` persis: gabung tanda baca yatim,
/// collapse stutter >=4, trim ekor senyap dari energi PCM 16 kHz,
/// monotonik non-overlap dalam [seg_start, seg_end].
pub fn refine_segment_words(
    raw_words: &[Word],
    seg_start: f64,
    seg_end: f64,
    start_offset: f64,
    audio: Option<&[f32]>,
) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    for raw in raw_words {
        let tok = raw.w.trim();
        if tok.is_empty() {
            continue;
        }
        let s = seg_start.max(seg_end.min(raw.s));
        let e = s.max(seg_end.min(raw.e));
        if !words.is_empty()
            && tok.chars().all(|c| {
                matches!(
                    c,
                    ',' | '.' | ';' | ':' | '!' | '?' | '…' | '"' | '\'' | ')' | ']' | '}'
                )
            })
        {
            let last = words.last_mut().expect("words tidak kosong");
            last.w.push_str(tok);
            last.e = py_round(last.e.max(e), 3);
            continue;
        }
        words.push(Word {
            w: tok.to_string(),
            s: py_round(s, 3),
            e: py_round(e, 3),
        });
    }

    if words.len() >= 4 {
        let mut cleaned: Vec<Word> = Vec::new();
        let mut run = 0usize;
        let mut prev_norm = String::new();
        for word in words {
            let norm: String = word
                .w
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            run = if !norm.is_empty() && norm == prev_norm {
                run + 1
            } else {
                1
            };
            prev_norm = norm;
            if run >= 4 {
                let last = cleaned.last_mut().expect("run>=4 berarti ada kata");
                last.e = py_round(last.e.max(word.e), 3);
                continue;
            }
            cleaned.push(word);
        }
        words = cleaned;
    }

    if !words.is_empty() {
        if let Some(audio) = audio.filter(|a| a.len() > 1600) {
            let a0 = (((seg_start - start_offset) * SAMPLE_RATE as f64) as i64).max(0) as usize;
            let b0 = (((seg_end - start_offset) * SAMPLE_RATE as f64) as i64)
                .clamp(0, audio.len() as i64) as usize;
            if b0 > a0 && b0 - a0 > 320 {
                let seg_pcm = &audio[a0..b0];
                let seg_rms = (seg_pcm
                    .iter()
                    .map(|v| (*v as f64) * (*v as f64))
                    .sum::<f64>()
                    / seg_pcm.len() as f64)
                    .sqrt();
                if seg_rms > 1e-4 {
                    let hop = 160usize; // 10 ms
                    let thresh = (seg_rms * 0.09).max(1e-4);
                    for word in &mut words {
                        if word.e - word.s <= 0.42 {
                            continue;
                        }
                        let ws =
                            (((word.s - start_offset) * SAMPLE_RATE as f64) as i64).max(0) as usize;
                        let we = (((word.e - start_offset) * SAMPLE_RATE as f64) as i64)
                            .clamp(0, audio.len() as i64) as usize;
                        if we <= ws || we - ws < hop * 4 {
                            continue;
                        }
                        let n_frames = (we - ws) / hop;
                        let mut first_active: Option<usize> = None;
                        let mut last_active: Option<usize> = None;
                        for frame in 0..n_frames {
                            let slice = &audio[ws + frame * hop..ws + (frame + 1) * hop];
                            let rms =
                                (slice.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>()
                                    / hop as f64)
                                    .sqrt();
                            if rms >= thresh {
                                if first_active.is_none() {
                                    first_active = Some(frame);
                                }
                                last_active = Some(frame);
                            }
                        }
                        if let (Some(first), Some(last)) = (first_active, last_active) {
                            let new_s = word.s.max(py_round(
                                start_offset + (ws + first * hop) as f64 / SAMPLE_RATE as f64
                                    - 0.04,
                                3,
                            ));
                            let new_e = word.e.min(py_round(
                                start_offset
                                    + (ws + (last + 1) * hop) as f64 / SAMPLE_RATE as f64
                                    + 0.05,
                                3,
                            ));
                            if new_e - new_s >= 0.12 {
                                word.s = new_s;
                                word.e = new_e;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut prev_e = seg_start;
    for idx in 0..words.len() {
        let s = prev_e.max(words[idx].s);
        let next_s = if idx + 1 < words.len() {
            words[idx + 1].s
        } else {
            seg_end
        };
        let cap = s.max(seg_end.min(if next_s > s + 0.08 { next_s } else { seg_end }));
        let mut e = words[idx].e;
        if e - s < 0.08 && cap > s {
            e = cap.min(e.max(s + 0.14));
        } else if e <= s {
            e = seg_end.min(py_round(s + 0.08, 3));
        }
        words[idx].s = py_round(s.min(seg_end), 3);
        words[idx].e = py_round(e.max(words[idx].s).min(seg_end), 3);
        prev_e = words[idx].e;
    }
    words
}

/// Port `_HALLUCINATION_RE` (anchored, case-insensitive).
pub fn is_hallucination_text(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    let exact = [
        "terima kasih menonton",
        "terima kasih telah menonton",
        "terima kasih sudah menonton",
        "jangan lupa subscribe",
        "like comment subscribe",
        "thank watching",
        "thanks watching",
        "thank you watching",
        "thank for watching",
        "thanks for watching",
        "thank you for watching",
        "subtitle by",
        "subtitles by",
        "transcribed by",
    ];
    if exact.contains(&lower.as_str()) || lower.starts_with("copyright") {
        return true;
    }
    // amara.org dengan '.' regex = karakter apa pun.
    let chars: Vec<char> = lower.chars().collect();
    chars.len() == 9 && chars[..5] == ['a', 'm', 'a', 'r', 'a'] && chars[6..] == ['o', 'r', 'g']
}

/// Post-filter asli: buang segment hallucination.
pub fn segment_is_hallucination(text: &str, no_speech_prob: f64, avg_logprob: f64) -> bool {
    (no_speech_prob > 0.85 && avg_logprob < -1.1)
        || (is_hallucination_text(text) && no_speech_prob > 0.5)
}

// ---------------------------------------------------------------- SRT

fn parse_clock_at(text: &str, start: usize) -> Option<(f64, usize, [i64; 4])> {
    let bytes = text.as_bytes();
    let mut i = start;
    let read_digits = |bytes: &[u8], i: &mut usize, min: usize, max: usize| -> Option<i64> {
        let begin = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() && *i - begin < max {
            *i += 1;
        }
        if *i - begin < min {
            return None;
        }
        std::str::from_utf8(&bytes[begin..*i]).ok()?.parse().ok()
    };
    let hours = read_digits(bytes, &mut i, 1, 3)?;
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    let minutes = read_digits(bytes, &mut i, 2, 2)?;
    if bytes.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    let seconds = read_digits(bytes, &mut i, 2, 2)?;
    if !matches!(bytes.get(i), Some(b',') | Some(b'.')) {
        return None;
    }
    i += 1;
    let millis = read_digits(bytes, &mut i, 3, 3)?;
    let total =
        hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds as f64 + millis as f64 / 1000.0;
    Some((total, i, [hours, minutes, seconds, millis]))
}

fn strip_html_tags(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            // <[^>]+>: hanya dibuang bila ada '>' sesudahnya.
            let rest: String = chars.clone().collect();
            if let Some(end) = rest.find('>') {
                if end > 0 {
                    for _ in 0..=end {
                        chars.next();
                    }
                    continue;
                }
            }
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

fn speaker_label(line: &str) -> Option<Value> {
    let trimmed = line.trim_start();
    let name: String = if let Some(rest) = trimmed.strip_prefix('[') {
        let end = rest.find(']')?;
        let inner = &rest[..end];
        if inner.is_empty() || inner.chars().count() > 40 {
            return None;
        }
        inner.to_string()
    } else {
        let colon = trimmed.find(':')?;
        let inner = &trimmed[..colon];
        let mut chars = inner.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
        if !first_ok
            || inner.chars().count() > 40
            || !inner
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
        {
            return None;
        }
        inner.to_string()
    };
    let lower = name.to_lowercase();
    for prefix in ["speaker", "pembicara"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let rest = rest.trim_start();
            if rest.len() == 1 && ('1'..='6').contains(&rest.chars().next().unwrap()) {
                return Some(json!(rest.parse::<i64>().unwrap()));
            }
        }
    }
    Some(json!(name))
}

/// Port `parse_srt` persis (label speaker, dialog '-', urutan sort).
pub fn parse_srt(content: &str, language: &str) -> Result<Value> {
    let normalized = content
        .strip_prefix('\u{feff}')
        .unwrap_or(content)
        .replace("\r\n", "\n");
    let body = normalized.trim();
    // Pisah cue di baris kosong (padanan re.split(r"\n\s*\n")).
    let mut cues: Vec<String> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in body.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                cues.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        cues.push(current.join("\n"));
    }

    let mut segments: Vec<Value> = Vec::new();
    let mut dialog = 0i64;
    for cue in &cues {
        // Cari clock --> clock di mana pun dalam cue (regex search asli).
        let mut found: Option<(f64, f64, String)> = None;
        for start in 0..cue.len() {
            if !cue.is_char_boundary(start) {
                continue;
            }
            let Some((begin, after_begin, begin_parts)) = parse_clock_at(cue, start) else {
                continue;
            };
            let rest = &cue[after_begin..];
            let rest_trim = rest.trim_start_matches([' ', '\t']);
            let Some(after_arrow) = rest_trim.strip_prefix("-->") else {
                continue;
            };
            let arrow_offset = cue.len() - after_arrow.len();
            let after_arrow_trim = after_arrow.trim_start_matches([' ', '\t']);
            let end_start = cue.len() - after_arrow_trim.len();
            let _ = arrow_offset;
            let Some((end, after_end, end_parts)) = parse_clock_at(cue, end_start) else {
                continue;
            };
            if begin_parts[1] >= 60
                || begin_parts[2] >= 60
                || end_parts[1] >= 60
                || end_parts[2] >= 60
            {
                found = None;
                break;
            }
            let tail = &cue[after_end..];
            let Some(newline) = tail.find('\n') else {
                continue;
            };
            found = Some((begin, end, tail[newline + 1..].to_string()));
            break;
        }
        let Some((start, end, raw_text)) = found else {
            continue;
        };
        let text = strip_html_tags(&raw_text).trim().to_string();
        let tokens: Vec<&str> = text.split_whitespace().collect();
        let mut token_labels: Vec<Option<Value>> = Vec::new();
        let mut current_label: Option<Value> = None;
        for line in text.lines() {
            if let Some(label) = speaker_label(line) {
                current_label = Some(label);
            } else {
                let trimmed = line.trim_start();
                if trimmed.starts_with('-') && trimmed[1..].starts_with(|c: char| c.is_whitespace())
                {
                    dialog = dialog % 2 + 1;
                    current_label = Some(json!(dialog));
                }
            }
            for _ in line.split_whitespace() {
                token_labels.push(current_label.clone());
            }
        }
        if end <= start || tokens.is_empty() {
            continue;
        }
        let length: usize = tokens.iter().map(|t| t.chars().count()).sum();
        let mut elapsed = 0usize;
        let mut words: Vec<Value> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            let s = start + (end - start) * elapsed as f64 / length as f64;
            elapsed += token.chars().count();
            let mut word = json!({
                "w": token,
                "s": py_round(s, 3),
                "e": py_round(start + (end - start) * elapsed as f64 / length as f64, 3),
            });
            if let Some(Some(label)) = token_labels.get(index) {
                word["speaker"] = label.clone();
            }
            words.push(word);
        }
        segments.push(json!({"start": start, "end": end, "text": text, "words": words}));
    }
    if segments.is_empty() {
        return Err(Error::value("SRT has no valid cues"));
    }
    segments.sort_by(|a, b| {
        a["start"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&b["start"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let duration = segments
        .iter()
        .filter_map(|s| s["end"].as_f64())
        .fold(0.0f64, f64::max);
    Ok(json!({
        "model": "srt",
        "language": language,
        "duration": duration,
        "segments": segments,
    }))
}

/// Padanan `load_transcript`.
pub fn load_transcript(path: &Path) -> Result<Value> {
    config::read_json_file(path)
}

/// JSON indent=1 persis `json.dumps(..., ensure_ascii=False, indent=1)`
/// untuk file transkrip (format data lama, ADR-003).
pub fn transcript_json_text(data: &Value) -> String {
    fn write(value: &Value, indent: usize, out: &mut String) {
        match value {
            Value::Object(map) => {
                if map.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{\n");
                let mut first = true;
                for (key, item) in map {
                    if !first {
                        out.push_str(",\n");
                    }
                    first = false;
                    out.push_str(&" ".repeat(indent + 1));
                    out.push_str(&serde_json::to_string(key).unwrap_or_default());
                    out.push_str(": ");
                    write(item, indent + 1, out);
                }
                out.push('\n');
                out.push_str(&" ".repeat(indent));
                out.push('}');
            }
            Value::Array(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push_str("[\n");
                let mut first = true;
                for item in items {
                    if !first {
                        out.push_str(",\n");
                    }
                    first = false;
                    out.push_str(&" ".repeat(indent + 1));
                    write(item, indent + 1, out);
                }
                out.push('\n');
                out.push_str(&" ".repeat(indent));
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(data, 0, &mut out);
    out
}

// ---------------------------------------------------------------- Audio

/// Decode audio ke PCM f32 16 kHz mono via ffmpeg eksternal.
/// Filter sama jalur penuh asli (`highpass+dynaudnorm`); range kini
/// memakai filter yang sama (penyatuan sadar ADR-021, asli tanpa).
/// Cancel membunuh + reap child; stderr dibatasi ekor 500 char pesan.
pub fn decode_pcm(
    video: &Path,
    start: f64,
    end: Option<f64>,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<f32>> {
    if cancelled(cancel) {
        return Err(Error::Runtime("transcription cancelled".into()));
    }
    if !video.is_file() {
        return Err(Error::Runtime(format!(
            "Cannot decode clip audio: file tidak ditemukan: {}",
            config::path_str(video)
        )));
    }
    let ffmpeg = config::ffmpeg()?;
    let mut command = Command::new(&ffmpeg);
    command.args(["-v", "error", "-nostdin"]);
    if let Some(end) = end {
        command
            .arg("-ss")
            .arg(format!("{start}"))
            .arg("-t")
            .arg(format!("{}", end - start));
    }
    command
        .arg("-i")
        .arg(video)
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-af",
            "highpass=f=70,dynaudnorm=f=150:g=13:p=0.9",
            "-f",
            "f32le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| Error::Runtime(format!("{}: {e}", config::path_str(&ffmpeg))))?;
    let stdout_thread = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 256 * 1024];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if buffer.len() + read > MAX_PCM_SAMPLES * 4 {
                            // Batas buffer: buang sisanya, tandai lewat panjang.
                            buffer.resize(MAX_PCM_SAMPLES * 4 + 4, 0);
                            let mut sink = [0u8; 8192];
                            while matches!(pipe.read(&mut sink), Ok(n) if n > 0) {}
                            break;
                        }
                        buffer.extend_from_slice(&chunk[..read]);
                    }
                }
            }
            buffer
        })
    });
    let stderr_thread = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        buffer.extend_from_slice(&chunk[..read]);
                        if buffer.len() > 64 * 1024 {
                            let cut = buffer.len() - 64 * 1024;
                            buffer.drain(..cut);
                        }
                    }
                }
            }
            buffer
        })
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancelled(cancel) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Runtime("transcription cancelled".into()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                return Err(Error::Runtime(format!(
                    "{}: {error}",
                    config::path_str(&ffmpeg)
                )))
            }
        }
    };
    let raw = stdout_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    let errors = stderr_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let detail = String::from_utf8_lossy(&errors);
        let tail: String = detail
            .chars()
            .skip(detail.chars().count().saturating_sub(500))
            .collect();
        return Err(Error::Runtime(format!("Cannot decode clip audio: {tail}")));
    }
    if raw.len() > MAX_PCM_SAMPLES * 4 {
        return Err(Error::Runtime(format!(
            "audio terlalu panjang untuk satu job transkrip (>{} jam): {}",
            MAX_PCM_SAMPLES / SAMPLE_RATE / 3600,
            config::path_str(video)
        )));
    }
    let mut pcm = Vec::with_capacity(raw.len() / 4);
    for bytes in raw.as_chunks::<4>().0 {
        pcm.push(f32::from_le_bytes(*bytes));
    }
    Ok(pcm)
}

// ---------------------------------------------------------------- VAD stitch

/// Satu potongan speech: posisi di buffer stitch vs timeline asli.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StitchPiece {
    pub stitched_start: f64,
    pub orig_start: f64,
    pub len: f64,
}

/// Peta remap timestamp buffer stitch -> timeline asli. Celah senyap
/// antar-potongan dipetakan ke akhir potongan sebelumnya.
#[derive(Debug, Clone, Default)]
pub struct StitchMap {
    pub pieces: Vec<StitchPiece>,
}

impl StitchMap {
    pub fn remap(&self, t: f64) -> f64 {
        let mut result = t;
        for piece in &self.pieces {
            if t < piece.stitched_start {
                break;
            }
            let within = (t - piece.stitched_start).min(piece.len);
            result = piece.orig_start + within;
        }
        result
    }
    pub fn stitched_len(&self) -> f64 {
        self.pieces
            .last()
            .map(|p| p.stitched_start + p.len)
            .unwrap_or(0.0)
    }
}

/// Stitch potongan speech VAD (detik, timeline asli) jadi satu buffer
/// dengan celah senyap 0,1 dtk antar-potongan. Potongan overlap/adjacent
/// digabung dulu. Murni, teruji unit.
pub fn stitch_pcm(pcm: &[f32], speech: &[(f64, f64)]) -> (Vec<f32>, StitchMap) {
    let duration = pcm.len() as f64 / SAMPLE_RATE as f64;
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for &(start, end) in speech {
        let start = start.clamp(0.0, duration);
        let end = end.clamp(0.0, duration);
        if end <= start {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    let gap_samples = SAMPLE_RATE / 10; // 0,1 dtk
    let mut stitched: Vec<f32> = Vec::new();
    let mut pieces = Vec::new();
    for (index, &(start, end)) in merged.iter().enumerate() {
        if index > 0 {
            stitched.resize(stitched.len() + gap_samples, 0.0);
        }
        let from = (start * SAMPLE_RATE as f64) as usize;
        let to = ((end * SAMPLE_RATE as f64) as usize).min(pcm.len());
        if to <= from {
            continue;
        }
        pieces.push(StitchPiece {
            stitched_start: stitched.len() as f64 / SAMPLE_RATE as f64,
            orig_start: from as f64 / SAMPLE_RATE as f64,
            len: (to - from) as f64 / SAMPLE_RATE as f64,
        });
        stitched.extend_from_slice(&pcm[from..to]);
    }
    (stitched, StitchMap { pieces })
}

fn vad_params() -> WhisperVadParams {
    // Parameter tuned jalur penuh asli.
    let mut params = WhisperVadParams::new();
    params.set_threshold(0.35);
    params.set_min_speech_duration(120);
    params.set_min_silence_duration(600);
    params.set_speech_pad(250);
    params.set_samples_overlap(0.1);
    params
}

/// Cache VAD tepat satu entri: `WhisperVadContext::new` membocorkan
/// CString path tiap panggilan di whisper-rs 0.16, jadi context tidak
/// dibuat ulang per job; ganti path = context lama dilepas.
static VAD_CACHE: OnceLock<Mutex<Option<(PathBuf, WhisperVadContext)>>> = OnceLock::new();

fn vad_speech_segments(vad_path: &Path, pcm: &[f32]) -> Result<Vec<(f64, f64)>> {
    let cache = VAD_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache
        .lock()
        .map_err(|_| Error::Runtime("VAD cache terkunci rusak".into()))?;
    let need_new = guard
        .as_ref()
        .is_none_or(|(path, _)| path.as_path() != vad_path);
    if need_new {
        let mut params = WhisperVadContextParams::new();
        params.set_n_threads(4);
        params.set_use_gpu(false);
        let context = WhisperVadContext::new(&config::path_str(vad_path), params).map_err(|e| {
            Error::Runtime(format!(
                "gagal memuat model VAD {}: {e:?}",
                config::path_str(vad_path)
            ))
        })?;
        *guard = Some((vad_path.to_path_buf(), context));
    }
    let (_, context) = guard.as_mut().expect("VAD context baru dibuat");
    let segments = context
        .segments_from_samples(vad_params(), pcm)
        .map_err(|e| {
            Error::Runtime(format!(
                "VAD gagal dengan model {}: {e:?}",
                config::path_str(vad_path)
            ))
        })?;
    // Timestamp VAD whisper.cpp dalam centisecond (f32).
    Ok(segments
        .map(|segment| (segment.start as f64 / 100.0, segment.end as f64 / 100.0))
        .collect())
}

// ---------------------------------------------------------------- Whisper

struct CallbackCtx<'a> {
    progress: Option<Progress<'a>>,
    cancel: Option<&'a AtomicBool>,
    last_frac: Mutex<f64>,
}

unsafe extern "C" fn progress_trampoline(
    _ctx: *mut whisper_rs::WhisperSysContext,
    _state: *mut whisper_rs::WhisperSysState,
    progress: c_int,
    user_data: *mut c_void,
) {
    // SAFETY: user_data menunjuk CallbackCtx di stack pemanggil yang
    // hidup selama state.full(); callback sinkron dari whisper.cpp.
    let ctx = unsafe { &*(user_data as *const CallbackCtx) };
    if let Some(progress_cb) = ctx.progress {
        let frac = (progress as f64 / 100.0).clamp(0.0, 0.99);
        if let Ok(mut last) = ctx.last_frac.lock() {
            if frac > *last {
                *last = frac;
                progress_cb(frac, "transcribing");
            }
        }
    }
}

unsafe extern "C" fn abort_trampoline(user_data: *mut c_void) -> bool {
    // SAFETY: sama seperti progress_trampoline.
    let ctx = unsafe { &*(user_data as *const CallbackCtx) };
    cancelled(ctx.cancel)
}

fn dtw_for_source(source: &Source) -> DtwMode<'static> {
    match source {
        Source::Preset(preset) => DtwMode::ModelPreset {
            model_preset: preset.dtw.clone(),
        },
        Source::LocalBin(path) => {
            // Preset DTW ditebak dari nama file; tak dikenal = tanpa DTW,
            // fallback token_timestamps t0/t1.
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let preset = if name.contains("large-v3-turbo") {
                Some(DtwModelPreset::LargeV3Turbo)
            } else if name.contains("large-v3") {
                Some(DtwModelPreset::LargeV3)
            } else if name.contains("large-v2") {
                Some(DtwModelPreset::LargeV2)
            } else if name.contains("large-v1") {
                Some(DtwModelPreset::LargeV1)
            } else if name.contains("medium") {
                Some(DtwModelPreset::Medium)
            } else if name.contains("small") {
                Some(DtwModelPreset::Small)
            } else if name.contains("base") {
                Some(DtwModelPreset::Base)
            } else if name.contains("tiny") {
                Some(DtwModelPreset::Tiny)
            } else {
                None
            };
            match preset {
                Some(model_preset) => DtwMode::ModelPreset { model_preset },
                None => DtwMode::None,
            }
        }
        Source::HfRepo(_) => DtwMode::None,
    }
}

struct RawToken {
    text: String,
    t0: f64,
    t1: f64,
    t_dtw: f64,
    plog: f64,
}

/// Kelompokkan token BPE jadi kata: token berawalan spasi = kata baru,
/// tanda baca menempel. Waktu kata dari DTW (end token terakhir,
/// start = DTW token sebelumnya), fallback t0/t1 token_timestamps.
fn tokens_to_words(tokens: &[RawToken], seg_start: f64, seg_end: f64) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut prev_dtw: Option<f64> = None;
    for token in tokens {
        let text = token.text.as_str();
        if text.trim().is_empty() {
            if token.t_dtw >= 0.0 {
                prev_dtw = Some(token.t_dtw);
            }
            continue;
        }
        let starts_word = text.starts_with(' ') || words.is_empty();
        let (start, end) = if token.t_dtw >= 0.0 {
            (
                prev_dtw.unwrap_or(seg_start).max(seg_start),
                token.t_dtw.max(seg_start),
            )
        } else if token.t1 > 0.0 || token.t0 > 0.0 {
            (token.t0, token.t1.max(token.t0))
        } else {
            (seg_start, seg_end)
        };
        if token.t_dtw >= 0.0 {
            prev_dtw = Some(token.t_dtw);
        }
        if starts_word {
            words.push(Word {
                w: text.trim().to_string(),
                s: py_round(start + 0.0, 3),
                e: py_round(end, 3),
            });
        } else if let Some(last) = words.last_mut() {
            last.w.push_str(text.trim());
            last.e = py_round(end.max(last.e), 3);
        }
    }
    words
}

pub struct TranscribeOptions<'a> {
    pub model_source: &'a str,
    /// Folder model efektif (whisper_dir user atau default storage).
    pub model_dir: &'a Path,
    /// None = auto-detect (perilaku asli); Some("id"/"en") manual.
    pub language: Option<&'a str>,
    pub progress: Option<Progress<'a>>,
    pub cancel: Option<&'a AtomicBool>,
}

/// Padanan `transcribe`: hasil `{language, duration, model, segments[]}`
/// dengan segment `{start, end, text, words[{w,s,e}]}` sama asli.
pub fn transcribe(
    video: &Path,
    out_path: Option<&Path>,
    options: &TranscribeOptions,
    start: f64,
    end: Option<f64>,
) -> Result<Value> {
    if cancelled(options.cancel) {
        return Err(Error::Runtime("transcription cancelled".into()));
    }
    let source = parse_source(options.model_source)?;
    let model_arg = source.model_arg();
    let model_path = match &source {
        Source::Preset(preset) => {
            let path = options.model_dir.join(preset.model.file);
            let (installed, _, _) = file_info(&path, Some(preset.model.size_bytes));
            if !installed {
                return Err(Error::Runtime(format!(
                    "model Whisper preset {} belum terunduh: {} (unduh dulu dari Pengaturan)",
                    preset.id,
                    config::path_str(&path)
                )));
            }
            path
        }
        Source::LocalBin(path) => path.clone(),
        Source::HfRepo(repo) => return Err(Error::value(ct2_reject_message(repo))),
    };
    if let Some(progress) = options.progress {
        progress(0.02, &format!("loading whisper model '{model_arg}'"));
    }
    let pcm = decode_pcm(video, start, end, options.cancel)?;
    let duration = pcm.len() as f64 / SAMPLE_RATE as f64;
    let data = transcribe_pcm(&pcm, duration, &source, &model_path, options, start)?;
    // Buffer PCM dibebaskan sebelum tulis file (ADR-016).
    drop(pcm);
    if let Some(out_path) = out_path {
        config::write_text_atomic(out_path, &transcript_json_text(&data))?;
    }
    if let Some(progress) = options.progress {
        progress(1.0, "transcript ready");
    }
    Ok(data)
}

/// Inti transkrip dari PCM 16 kHz mono (dipakai spike test juga).
/// `start_offset` ditambahkan ke semua timestamp hasil.
pub fn transcribe_pcm(
    pcm: &[f32],
    duration: f64,
    source: &Source,
    model_path: &Path,
    options: &TranscribeOptions,
    start_offset: f64,
) -> Result<Value> {
    // Log whisper.cpp/ggml dialihkan (tanpa backend = senyap), bukan
    // mengotori stdout app.
    whisper_rs::install_logging_hooks();
    let model_arg = source.model_arg();
    let vad_path = ensure_vad_file(options.model_dir, options.progress, options.cancel)?;
    let speech = vad_speech_segments(&vad_path, pcm)?;
    let (stitched, map) = stitch_pcm(pcm, &speech);
    if stitched.is_empty() {
        // Tanpa speech: hasil kosong, whisper tidak dipanggil sama sekali
        // (anti-hallucination senyap panjang). Bahasa = manual / "und"
        // karena tidak ada audio untuk deteksi (gap jujur ADR-021).
        return Ok(json!({
            "language": options.language.unwrap_or("und"),
            "duration": duration,
            "model": model_arg,
            "segments": [],
        }));
    }
    if cancelled(options.cancel) {
        return Err(Error::Runtime("transcription cancelled".into()));
    }
    let mut ctx_params = WhisperContextParameters::new();
    ctx_params.use_gpu = false;
    ctx_params.flash_attn = false; // wajib untuk DTW
    ctx_params.dtw_parameters = DtwParameters {
        mode: dtw_for_source(source),
        ..DtwParameters::default()
    };
    // Context + state per job, dilepas di akhir scope (ADR-016).
    let context = WhisperContext::new_with_params(config::path_str(model_path), ctx_params)
        .map_err(|e| {
            Error::Runtime(format!(
                "gagal memuat model Whisper {}: {e:?}",
                config::path_str(model_path)
            ))
        })?;
    let mut state = context.create_state().map_err(|e| {
        Error::Runtime(format!(
            "gagal membuat state Whisper {}: {e:?}",
            config::path_str(model_path)
        ))
    })?;
    let mut params = FullParams::new(SamplingStrategy::BeamSearch {
        beam_size: 5,
        patience: -1.0,
    });
    params.set_n_threads(4);
    params.set_language(options.language);
    params.set_no_context(true);
    params.set_token_timestamps(true);
    params.set_suppress_nst(true);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    let callback_ctx = CallbackCtx {
        progress: options.progress,
        cancel: options.cancel,
        last_frac: Mutex::new(0.0),
    };
    // Callback mentah dengan user_data stack: setter *_safe whisper-rs
    // membocorkan Box closure tiap panggilan.
    unsafe {
        params.set_progress_callback(Some(progress_trampoline));
        params.set_progress_callback_user_data(&callback_ctx as *const CallbackCtx as *mut c_void);
        params.set_abort_callback(Some(abort_trampoline));
        params.set_abort_callback_user_data(&callback_ctx as *const CallbackCtx as *mut c_void);
    }
    let full_result = state.full(params, &stitched);
    drop(stitched);
    if let Err(error) = full_result {
        if cancelled(options.cancel) {
            return Err(Error::Runtime("transcription cancelled".into()));
        }
        return Err(Error::Runtime(format!(
            "transkrip gagal dengan model {}: {error:?}",
            config::path_str(model_path)
        )));
    }
    if cancelled(options.cancel) {
        return Err(Error::Runtime("transcription cancelled".into()));
    }
    let language = options
        .language
        .map(str::to_string)
        .or_else(|| whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_string))
        .unwrap_or_else(|| "und".to_string());
    let eot = context.token_eot();
    let mut segments: Vec<Value> = Vec::new();
    for segment in state.as_iter() {
        let seg_start_stitched = segment.start_timestamp() as f64 / 100.0;
        let seg_end_stitched = segment.end_timestamp() as f64 / 100.0;
        let seg_start = py_round(map.remap(seg_start_stitched) + start_offset, 3);
        let seg_end = py_round(map.remap(seg_end_stitched) + start_offset, 3);
        let mut seg_text = segment
            .to_str_lossy()
            .unwrap_or_default()
            .trim()
            .to_string();
        let no_speech = segment.no_speech_probability() as f64;
        let mut tokens: Vec<RawToken> = Vec::new();
        let mut plog_sum = 0.0f64;
        let mut plog_count = 0usize;
        for index in 0..segment.n_tokens() {
            let Some(token) = segment.get_token(index) else {
                continue;
            };
            if token.token_id() >= eot {
                continue; // token spesial/timestamp
            }
            let data = token.token_data();
            let text = token.to_str_lossy().unwrap_or_default().into_owned();
            if !text.trim().is_empty() {
                plog_sum += data.plog as f64;
                plog_count += 1;
            }
            tokens.push(RawToken {
                text,
                t0: if data.t0 >= 0 {
                    map.remap(data.t0 as f64 / 100.0) + start_offset
                } else {
                    -1.0
                },
                t1: if data.t1 >= 0 {
                    map.remap(data.t1 as f64 / 100.0) + start_offset
                } else {
                    -1.0
                },
                t_dtw: if data.t_dtw >= 0 {
                    map.remap(data.t_dtw as f64 / 100.0) + start_offset
                } else {
                    -1.0
                },
                plog: data.plog as f64,
            });
        }
        let avg_logprob = if plog_count > 0 {
            plog_sum / plog_count as f64
        } else {
            0.0
        };
        if segment_is_hallucination(&seg_text, no_speech, avg_logprob) {
            continue;
        }
        let raw_words = tokens_to_words(&tokens, seg_start, seg_end);
        let words = refine_segment_words(&raw_words, seg_start, seg_end, start_offset, Some(pcm));
        if !words.is_empty() && words.len() < raw_words.len() {
            seg_text = words
                .iter()
                .map(|word| word.w.as_str())
                .collect::<Vec<_>>()
                .join(" ");
        }
        segments.push(json!({
            "start": seg_start,
            "end": seg_end,
            "text": seg_text,
            "words": words.iter().map(word_json).collect::<Vec<_>>(),
        }));
    }
    // state + context dilepas di sini (drop scope), bukan di-cache.
    drop(state);
    drop(context);
    Ok(json!({
        "language": language,
        "duration": duration,
        "model": model_arg,
        "segments": segments,
    }))
}

/// Padanan `transcribe_range`.
pub fn transcribe_range(
    video: &Path,
    start: f64,
    end: f64,
    options: &TranscribeOptions,
) -> Result<Value> {
    if !start.is_finite() || !end.is_finite() || !(0.0 <= start && start < end) {
        return Err(Error::value("invalid transcription range"));
    }
    transcribe(video, None, options, start, Some(end))
}

// ---------------------------------------------------------------- Test

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_dir;

    #[test]
    fn preset_catalog_pinned() {
        assert_eq!(PRESETS.len(), 3);
        assert_eq!(PRESETS[0].id, "low");
        assert_eq!(PRESETS[0].model.file, "ggml-small.bin");
        assert_eq!(PRESETS[0].model.size_bytes, 487_601_967);
        assert_eq!(size_mb_mib(PRESETS[0].model.size_bytes), 465.0);
        assert_eq!(PRESETS[1].model.file, "ggml-large-v3-turbo-q8_0.bin");
        assert_eq!(size_mb_mib(PRESETS[1].model.size_bytes), 833.7);
        assert_eq!(PRESETS[2].model.file, "ggml-large-v3-turbo.bin");
        assert_eq!(size_mb_mib(PRESETS[2].model.size_bytes), 1549.3);
        for preset in &PRESETS {
            assert!(preset
                .model
                .url
                .starts_with("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/"));
            assert_eq!(preset.model.sha256.len(), 64);
            assert!(preset.model.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        }
        assert_eq!(VAD_MODEL.file, "ggml-silero-v6.2.0.bin");
        assert_eq!(VAD_MODEL.size_bytes, 885_098);
        assert_eq!(VAD_MODEL.sha256.len(), 64);
    }

    #[test]
    fn source_classification_and_ct2_reject() {
        assert_eq!(parse_source("low").unwrap().model_arg(), "ggml-small.bin");
        assert_eq!(parse_source("small").unwrap().tier(), "low");
        assert_eq!(
            parse_source("Zoont/faster-whisper-large-v3-turbo-int8-ct2")
                .unwrap()
                .tier(),
            "medium"
        );
        assert_eq!(
            parse_source("ggml-large-v3-turbo.bin").unwrap().tier(),
            "best"
        );
        // HF custom ditolak jujur, inspect melaporkannya tidak kompatibel.
        let err = parse_source("https://huggingface.co/openai/whisper-small").unwrap_err();
        assert!(err.to_string().contains("CTranslate2"), "{err}");
        let info = inspect_source("someone/some-model", "", Path::new("/tmp")).unwrap();
        assert_eq!(info["compatible"], false);
        assert!(info["error"].as_str().unwrap().contains("GGML"));
        assert!(parse_source("!!!").is_err());
        assert!(parse_source("").is_err());
        assert!(parse_source("tiny").is_err());
        // File .bin lokal diterima, yang hilang error dengan path.
        let dir = temp_dir("whisper-src");
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("model-custom.bin");
        std::fs::write(&bin, b"ggml").unwrap();
        let source = parse_source(&config::path_str(&bin)).unwrap();
        assert_eq!(source.tier(), "custom");
        let missing = dir.join("tidak-ada.bin");
        let err = parse_source(&config::path_str(&missing)).unwrap_err();
        assert!(err.to_string().contains("tidak ditemukan"), "{err}");
    }

    #[test]
    fn status_inspect_delete_shapes() {
        let dir = temp_dir("whisper-status");
        std::fs::create_dir_all(&dir).unwrap();
        let status = models_status("small", "", &dir);
        assert_eq!(status["current"], "ggml-small.bin");
        assert_eq!(status["active_tier"], "low");
        assert_eq!(status["effective_cache_dir"], config::path_str(&dir));
        assert_eq!(status["presets"][0]["installed"], false);
        assert_eq!(status["presets"][0]["size_mb"], 465.0);
        assert_eq!(status["presets"][1]["size_mb"], 833.7);
        assert_eq!(status["pytorch_aliases"], json!({}));
        // File ukuran salah bukan installed.
        std::fs::write(dir.join("ggml-small.bin"), b"kecil").unwrap();
        let status = models_status("low", "", &dir);
        assert_eq!(status["presets"][0]["installed"], false);
        assert_eq!(status["presets"][0]["disk_mb"], 0.0);
        let deleted = delete_model("low", "", &dir).unwrap();
        assert_eq!(deleted["removed"], true);
        assert_eq!(deleted["repo_id"], "ggerganov/whisper.cpp");
        assert_eq!(delete_model("low", "", &dir).unwrap()["removed"], false);
        assert!(delete_model("someone/model", "", &dir).is_err());
        let info = inspect_source("medium", "", &dir).unwrap();
        assert_eq!(info["compatible"], true);
        assert_eq!(info["source"], "ggml-large-v3-turbo-q8_0.bin");
        assert_eq!(info["size_mb"], 833.7);
    }

    #[test]
    fn sha256_vectors_and_differential() {
        let mut hasher = Sha256::new();
        hasher.update(b"abc");
        assert_eq!(
            hasher.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let empty = Sha256::new().finalize_hex();
        assert_eq!(
            empty,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // Streaming per potongan ganjil = sekali-jalan project.rs.
        let data: Vec<u8> = (0..100_003u32).map(|i| (i * 31 % 251) as u8).collect();
        let mut hasher = Sha256::new();
        for chunk in data.chunks(777) {
            hasher.update(chunk);
        }
        assert_eq!(hasher.finalize_hex(), crate::project::sha256_hex(&data));
    }

    fn serve_once(
        body: Vec<u8>,
        support_range: bool,
    ) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = std::sync::Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut range = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if line.to_lowercase().starts_with("range:") {
                        range = line.trim().to_string();
                    }
                }
                seen.lock().unwrap().push(range.clone());
                let start: usize = if support_range {
                    range
                        .split('=')
                        .nth(1)
                        .and_then(|v| v.trim_end_matches('-').parse().ok())
                        .unwrap_or(0)
                } else {
                    0
                };
                let slice = &body[start.min(body.len())..];
                let status = if support_range && start > 0 {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    slice.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(slice);
            }
        });
        (format!("http://127.0.0.1:{port}/model.bin"), requests)
    }

    fn test_model(content: &[u8]) -> ModelFile {
        // sha256 dihitung dari konten; bocorkan string agar 'static di test.
        let sha: &'static str = Box::leak(crate::project::sha256_hex(content).into_boxed_str());
        ModelFile {
            file: "ggml-test.bin",
            repo_id: "test/test",
            url: "http://127.0.0.1/model.bin",
            size_bytes: content.len() as u64,
            sha256: sha,
        }
    }

    #[test]
    fn download_resume_range_and_verify() {
        let content: Vec<u8> = (0..50_000u32).map(|i| (i % 253) as u8).collect();
        let model = test_model(&content);
        let dir = temp_dir("whisper-dl");
        std::fs::create_dir_all(&dir).unwrap();
        // .part separuh dari sesi sebelumnya -> Range resume.
        std::fs::write(dir.join("ggml-test.bin.part"), &content[..20_000]).unwrap();
        let (url, requests) = serve_once(content.clone(), true);
        let progress = Mutex::new(Vec::new());
        let dest = download_file_from(&url, &model, &dir, None, &|done, _| {
            progress.lock().unwrap().push(done);
        })
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), content);
        assert!(!dir.join("ggml-test.bin.part").exists());
        assert!(requests.lock().unwrap()[0].contains("bytes=20000-"));
        assert_eq!(*progress.lock().unwrap().last().unwrap(), 50_000);
    }

    #[test]
    fn download_no_range_restarts_and_hash_mismatch_discards() {
        let content: Vec<u8> = (0..30_000u32).map(|i| (i % 241) as u8).collect();
        let model = test_model(&content);
        let dir = temp_dir("whisper-dl2");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ggml-test.bin.part"), b"sampah-lama").unwrap();
        let (url, _) = serve_once(content.clone(), false);
        let dest = download_file_from(&url, &model, &dir, None, &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), content);
        // Hash salah: .part dibuang, error menyebut SHA-256 + path.
        let mut bad = test_model(&content);
        bad.sha256 = "0000000000000000000000000000000000000000000000000000000000000000";
        let dir2 = temp_dir("whisper-dl3");
        std::fs::create_dir_all(&dir2).unwrap();
        let (url2, _) = serve_once(content, true);
        let err = download_file_from(&url2, &bad, &dir2, None, &|_, _| {}).unwrap_err();
        assert!(err.to_string().contains("SHA-256"), "{err}");
        assert!(!dir2.join("ggml-test.bin.part").exists());
        assert!(!dir2.join("ggml-test.bin").exists());
    }

    #[test]
    fn download_cancel_keeps_part() {
        let content = vec![7u8; 10_000];
        let model = test_model(&content);
        let dir = temp_dir("whisper-dl4");
        std::fs::create_dir_all(&dir).unwrap();
        let cancel = AtomicBool::new(true);
        let err = download_file_from(
            "http://127.0.0.1:1/model.bin",
            &model,
            &dir,
            Some(&cancel),
            &|_, _| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("dibatalkan"), "{err}");
    }

    #[test]
    fn stitch_remap_mapping() {
        let pcm = vec![0.5f32; SAMPLE_RATE * 10];
        let (stitched, map) = stitch_pcm(&pcm, &[(1.0, 3.0), (2.5, 4.0), (7.0, 8.0)]);
        // Potongan gabung 1-4 (3 dtk) + celah 0,1 + 7-8 (1 dtk).
        assert_eq!(stitched.len(), SAMPLE_RATE * 4 + SAMPLE_RATE / 10);
        assert_eq!(map.pieces.len(), 2);
        assert!((map.remap(0.0) - 1.0).abs() < 1e-9);
        assert!((map.remap(1.5) - 2.5).abs() < 1e-9);
        assert!((map.remap(3.05) - 4.0).abs() < 1e-9); // celah -> akhir potongan 1
        assert!((map.remap(3.1) - 7.0).abs() < 1e-9);
        assert!((map.remap(4.1) - 8.0).abs() < 1e-9);
        let (empty, map) = stitch_pcm(&pcm, &[]);
        assert!(empty.is_empty() && map.pieces.is_empty());
    }

    #[test]
    fn tokens_to_words_dtw_and_fallback() {
        let tokens = vec![
            RawToken {
                text: " Halo".into(),
                t0: 0.0,
                t1: 0.5,
                t_dtw: 0.6,
                plog: -0.1,
            },
            RawToken {
                text: " dunia".into(),
                t0: 0.5,
                t1: 1.0,
                t_dtw: 1.2,
                plog: -0.1,
            },
            RawToken {
                text: "!".into(),
                t0: 1.0,
                t1: 1.1,
                t_dtw: 1.3,
                plog: -0.1,
            },
        ];
        let words = tokens_to_words(&tokens, 0.0, 1.5);
        assert_eq!(words.len(), 2);
        assert_eq!((words[0].s, words[0].e), (0.0, 0.6));
        assert_eq!(words[1].w, "dunia!");
        assert_eq!((words[1].s, words[1].e), (0.6, 1.3));
        // DTW -1: fallback t0/t1.
        let tokens = vec![RawToken {
            text: " Halo".into(),
            t0: 0.2,
            t1: 0.8,
            t_dtw: -1.0,
            plog: -0.1,
        }];
        let words = tokens_to_words(&tokens, 0.0, 1.0);
        assert_eq!((words[0].s, words[0].e), (0.2, 0.8));
    }

    #[test]
    fn differential_python_fixtures() {
        let raw = include_str!("../../app-cases/transcribe-differential.json");
        let cases: Value = serde_json::from_str(raw).unwrap();
        let mut checked = 0usize;
        for case in cases["refine"].as_array().unwrap() {
            let words: Vec<Word> = case["words"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| Word {
                    w: w["w"].as_str().unwrap().to_string(),
                    s: w["s"].as_f64().unwrap(),
                    e: w["e"].as_f64().unwrap(),
                })
                .collect();
            let audio: Option<Vec<f32>> = case["audio"].as_object().map(|spec| {
                let mut pcm = vec![0.0f32; spec["len"].as_u64().unwrap() as usize];
                let (from, to) = (
                    spec["speech"][0].as_u64().unwrap() as usize,
                    spec["speech"][1].as_u64().unwrap() as usize,
                );
                let amp = spec["amp"].as_f64().unwrap() as f32;
                for (i, sample) in pcm.iter_mut().enumerate().take(to).skip(from) {
                    *sample = if i % 2 == 0 { -amp } else { amp };
                }
                pcm
            });
            let got = refine_segment_words(
                &words,
                case["seg_start"].as_f64().unwrap(),
                case["seg_end"].as_f64().unwrap(),
                case["offset"].as_f64().unwrap(),
                audio.as_deref(),
            );
            let got_json: Vec<Value> = got.iter().map(word_json).collect();
            assert_eq!(
                Value::Array(got_json),
                case["expected"],
                "refine {}",
                case["name"]
            );
            checked += 1;
        }
        for case in cases["hallucination"].as_array().unwrap() {
            let got = segment_is_hallucination(
                case["text"].as_str().unwrap(),
                case["no_speech_prob"].as_f64().unwrap(),
                case["avg_logprob"].as_f64().unwrap(),
            );
            assert_eq!(got, case["dropped"].as_bool().unwrap(), "{}", case["name"]);
            checked += 1;
        }
        for case in cases["parse_srt"].as_array().unwrap() {
            let result = parse_srt(
                case["content"].as_str().unwrap(),
                case["language"].as_str().unwrap(),
            );
            if let Some(error) = case.get("error") {
                assert_eq!(result.unwrap_err().to_string(), error.as_str().unwrap());
            } else {
                assert_eq!(result.unwrap(), case["expected"], "srt {}", case["name"]);
            }
            checked += 1;
        }
        for case in cases["format"].as_array().unwrap() {
            assert_eq!(
                transcript_json_text(&case["data"]),
                case["expected_text"].as_str().unwrap(),
                "format {}",
                case["name"]
            );
            checked += 1;
        }
        assert_eq!(checked, 28);
    }

    fn rss_kb() -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|text| {
                text.lines()
                    .find(|line| line.starts_with("VmRSS:"))
                    .and_then(|line| line.split_whitespace().nth(1))
                    .and_then(|value| value.parse().ok())
            })
            .unwrap_or(0)
    }

    /// Spike wave 4 (manual, butuh model tiny + VAD di luar repo):
    /// CLIEPP_SPIKE_DIR=<folder ggml-tiny.bin+ggml-silero-v6.2.0.bin>
    /// CLIEPP_SPIKE_AUDIO=<file audio ucapan pendek>
    /// cargo test spike_whisper -- --ignored --nocapture
    #[test]
    #[ignore]
    fn spike_whisper_tiny() {
        let dir = PathBuf::from(std::env::var("CLIEPP_SPIKE_DIR").expect("CLIEPP_SPIKE_DIR"));
        let audio = PathBuf::from(std::env::var("CLIEPP_SPIKE_AUDIO").expect("CLIEPP_SPIKE_AUDIO"));
        let model_path = dir.join("ggml-tiny.bin");
        let source = Source::LocalBin(model_path.clone());
        let options = TranscribeOptions {
            model_source: "ggml-tiny.bin",
            model_dir: &dir,
            language: None,
            progress: None,
            cancel: None,
        };
        let pcm = decode_pcm(&audio, 0.0, None, None).unwrap();
        let duration = pcm.len() as f64 / SAMPLE_RATE as f64;
        println!("spike audio {duration:.2}s pcm {} samples", pcm.len());
        // Senyap panjang: VAD manual harus menghasilkan kosong.
        let silence = vec![0.0f32; SAMPLE_RATE * 10];
        let vad_path = ensure_vad_file(&dir, None, None).unwrap();
        let speech = vad_speech_segments(&vad_path, &silence).unwrap();
        println!("spike VAD senyap 10s: {} segment {speech:?}", speech.len());
        let silent = transcribe_pcm(&silence, 10.0, &source, &model_path, &options, 0.0).unwrap();
        println!("spike transkrip senyap: {silent}");
        assert_eq!(silent["segments"].as_array().unwrap().len(), 0);
        // Transkrip ucapan 3x: hasil + RSS plateau (leak check).
        for run in 1..=6 {
            let before = rss_kb();
            let started = std::time::Instant::now();
            let data = transcribe_pcm(&pcm, duration, &source, &model_path, &options, 0.0).unwrap();
            let after = rss_kb();
            println!(
                "spike run {run}: {:.2}s RSS {before} -> {after} KB",
                started.elapsed().as_secs_f64()
            );
            println!(
                "spike hasil: {}",
                serde_json::to_string_pretty(&data).unwrap()
            );
            let mut prev_end = 0.0;
            for segment in data["segments"].as_array().unwrap() {
                for word in segment["words"].as_array().unwrap() {
                    let (s, e) = (word["s"].as_f64().unwrap(), word["e"].as_f64().unwrap());
                    assert!(
                        s >= prev_end - 0.001 && e >= s,
                        "kata tidak monoton: {word}"
                    );
                    prev_end = e;
                }
            }
        }
        // enable_vad bawaan lewat state.full: jalan atau diabaikan?
        // Audio = 5s senyap + ucapan + 5s senyap; bila VAD bawaan jalan,
        // timestamp segment tetap menunjuk ucapan (~5s); bila diabaikan,
        // hasil sama seperti tanpa VAD (hallucination senyap mungkin).
        let mut padded = vec![0.0f32; SAMPLE_RATE * 5];
        padded.extend_from_slice(&pcm);
        padded.extend(vec![0.0f32; SAMPLE_RATE * 5]);
        for enable_vad in [false, true] {
            let mut ctx_params = WhisperContextParameters::new();
            ctx_params.flash_attn = false;
            ctx_params.dtw_parameters = DtwParameters {
                mode: DtwMode::ModelPreset {
                    model_preset: DtwModelPreset::Tiny,
                },
                ..DtwParameters::default()
            };
            let context =
                WhisperContext::new_with_params(config::path_str(&model_path), ctx_params).unwrap();
            let mut state = context.create_state().unwrap();
            let mut params = FullParams::new(SamplingStrategy::BeamSearch {
                beam_size: 5,
                patience: -1.0,
            });
            params.set_language(None);
            params.set_no_context(true);
            params.set_token_timestamps(true);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            if enable_vad {
                params.set_vad_model_path(Some(&config::path_str(&vad_path)));
                params.set_vad_params(vad_params());
                params.enable_vad(true);
            }
            state.full(params, &padded).unwrap();
            let segments: Vec<String> = state
                .as_iter()
                .map(|segment| {
                    format!(
                        "[{:.2}-{:.2}] {}",
                        segment.start_timestamp() as f64 / 100.0,
                        segment.end_timestamp() as f64 / 100.0,
                        segment.to_str_lossy().unwrap_or_default().trim()
                    )
                })
                .collect();
            println!("spike enable_vad={enable_vad}: {segments:?}");
        }
    }
}
