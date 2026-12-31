//! Padanan `clipx/background.py` wave 5 (ADR-005/022): segmenter orang
//! ONNX via `ort` link statis, tier kualitas visual user, model kustom
//! `.onnx` lokal DWYOR dengan gerbang format keras, cutout VP9 alpha.
//!
//! Tier (keputusan Sul ADR-023, mensupersede ADR-022): Low/Standard =
//! PP-HumanSeg (DEFAULT), Medium = MODNet resolusi menengah (sisi
//! pendek 320), High = MODNet resolusi penuh (sisi pendek 512).
//! Model salient-object lama dibuang total; Medium/High berbagi satu
//! file MODNet yang sama, beda hanya resolusi input.
//! Face YuNet satu model semua tier (face.rs). Model diunduh on-request
//! per pilihan, pin ukuran + SHA-256, resume `.part` + rename atomic
//! (jalur unduh transcribe.rs dipakai ulang), tidak pernah masuk repo
//! (`.gitignore` `**/*.onnx`). Id lama `fast`->low; `quality` dan
//! nama model lama menunjuk tier yang sudah dibuang, dimigrasi aman
//! ke default low supaya meta cutout/prefs lama tetap terbaca.
//!
//! Model kustom: file `.onnx` lokal pilihan user disalin atomic ke
//! `data/models/custom/` dalam folder app (portable tetap `.\data`),
//! hash dicatat di prefs `vision.json`. Gerbang FORMAT keras: isi harus
//! benar-benar parse sebagai protobuf ONNX ModelProto (rename
//! .exe/.zip/.py -> .onnx ditolak, ada test). Di dalam format valid
//! pilihan user bebas (DWYOR): wajib konfirmasi eksplisit, signature
//! input/output hanya info risiko, bukan larangan. Gagal teknis nyata
//! (ort menolak load / output tidak terbaca) = error jelas + tawaran
//! model bawaan, tanpa crash, setting tidak dikunci. Tidak unduh model
//! kustom dari URL; tidak menjalankan kode di luar inferensi ort.
//!
//! Memory (ADR-016): tepat satu session segmenter di-cache (bounded),
//! diganti = session lama dilepas; `release_session` melepasnya.
//! Buffer frame satu per satu, mask f32 satu frame, tidak menumpuk.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};

use crate::captions;
use crate::config::{self, Error, Result};
use crate::media;
use crate::transcribe::{self, ModelFile};

// ---------------------------------------------------------------- Katalog

#[derive(Debug, Clone, Copy)]
pub struct VisionModel {
    pub id: &'static str,
    /// "face" | "segmenter"
    pub kind: &'static str,
    /// Tier segmenter: low/medium/high; face: "all" (satu model semua tier).
    pub tier: &'static str,
    pub title: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
}

/// Katalog bawaan ADR-022. Ukuran + SHA-256 diverifikasi dari unduhan
/// sumber resmi 2026-12-31 (evidence di luar repo). MODNet: bobot resmi
/// ZHKKKe/MODNet (Apache-2.0) hasil ekspor ONNX yang didistribusikan
/// Xenova/modnet di HuggingFace; pin hash menjaga byte persis.
pub const MODELS: [VisionModel; 4] = [
    VisionModel {
        id: "yunet",
        kind: "face",
        tier: "all",
        title: "YuNet face detector (semua tier)",
        file: "face_detection_yunet_2026may.onnx",
        url: "https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2026may.onnx",
        size_bytes: 229_738,
        sha256: "ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0",
    },
    VisionModel {
        id: "low",
        kind: "segmenter",
        tier: "low",
        title: "Low/Standard · PP-HumanSeg (default)",
        file: "human_segmentation_pphumanseg_2023mar.onnx",
        url: "https://github.com/opencv/opencv_zoo/raw/main/models/human_segmentation_pphumanseg/human_segmentation_pphumanseg_2023mar.onnx",
        size_bytes: 6_163_938,
        sha256: "552d8a984054e59b5d773d24b9b12022b22046ceb2bbc4c9aaeaceb36a9ddf24",
    },
    VisionModel {
        id: "medium",
        kind: "segmenter",
        tier: "medium",
        title: "Medium · MODNet (resolusi menengah)",
        file: "modnet_photographic_portrait_matting.onnx",
        url: "https://huggingface.co/Xenova/modnet/resolve/main/onnx/model.onnx",
        size_bytes: 25_888_640,
        sha256: "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9",
    },
    VisionModel {
        id: "high",
        kind: "segmenter",
        tier: "high",
        title: "High · MODNet (resolusi penuh)",
        file: "modnet_photographic_portrait_matting.onnx",
        url: "https://huggingface.co/Xenova/modnet/resolve/main/onnx/model.onnx",
        size_bytes: 25_888_640,
        sha256: "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9",
    },
];

/// Id kanonis dari id/alias user: lama `fast`, `best` (nama tier
/// whisper), `face`. `quality`/nama model lama (ADR-023 dibuang)
/// dimigrasi ke default `low`. None = tidak dikenal.
pub fn canonical_id(id: &str) -> Option<&'static str> {
    match id {
        "yunet" | "face" => Some("yunet"),
        "low" | "fast" | "standard" => Some("low"),
        "medium" => Some("medium"),
        "quality" | "u2netp" => Some("low"),
        "high" | "best" => Some("high"),
        _ => None,
    }
}

pub fn model_by_id(id: &str) -> Option<&'static VisionModel> {
    let canonical = canonical_id(id)?;
    MODELS.iter().find(|m| m.id == canonical)
}

/// Folder model vision bawaan: `<models_root>/vision` (storage.py asli
/// `vision_models_dir`). `models_root` = `Storage::models_dir()`.
pub fn vision_dir(models_root: &Path) -> PathBuf {
    models_root.join("vision")
}

/// Folder model kustom user: `<models_root>/custom`
/// (`data/models/custom` di folder app, ADR-022).
pub fn custom_dir(models_root: &Path) -> PathBuf {
    models_root.join("custom")
}

pub fn model_path(model: &VisionModel, models_root: &Path) -> PathBuf {
    vision_dir(models_root).join(model.file)
}

fn installed(model: &VisionModel, models_root: &Path) -> bool {
    std::fs::metadata(model_path(model, models_root))
        .map(|m| m.is_file() && m.len() == model.size_bytes)
        .unwrap_or(false)
}

// ---------------------------------------------------------------- Prefs

/// Pilihan visual user di `vision.json` folder config. Default Low,
/// face bawaan YuNet (ADR-022). Nilai rusak/asing jatuh ke default,
/// tidak mengunci user.
#[derive(Debug, Clone)]
pub struct VisionPrefs {
    /// low | medium | high | custom
    pub tier: String,
    /// builtin | custom
    pub face_source: String,
    pub custom_face: Option<CustomModel>,
    pub custom_segmenter: Option<CustomModel>,
}

#[derive(Debug, Clone)]
pub struct CustomModel {
    /// Nama file di `data/models/custom/`.
    pub file: String,
    pub sha256: String,
    pub original_name: String,
}

impl Default for VisionPrefs {
    fn default() -> Self {
        VisionPrefs {
            tier: "low".to_string(),
            face_source: "builtin".to_string(),
            custom_face: None,
            custom_segmenter: None,
        }
    }
}

fn custom_from_json(value: Option<&Value>) -> Option<CustomModel> {
    let map = value?.as_object()?;
    let file = map.get("file")?.as_str()?;
    // Hanya basename aman: prefs tidak boleh menunjuk keluar folder custom.
    if file.is_empty()
        || file.contains('/')
        || file.contains('\\')
        || file.contains("..")
        || !file.to_lowercase().ends_with(".onnx")
    {
        return None;
    }
    Some(CustomModel {
        file: file.to_string(),
        sha256: map
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        original_name: map
            .get("original_name")
            .and_then(Value::as_str)
            .unwrap_or(file)
            .to_string(),
    })
}

pub fn load_prefs(config_dir: &Path) -> VisionPrefs {
    let mut prefs = VisionPrefs::default();
    let path = config_dir.join("vision.json");
    if let Ok(data) = config::read_json_file(&path) {
        // Migrasi ADR-023: prefs lama (tanpa tier_version 2) yang
        // menunjuk medium/model lama yang dibuang jatuh aman ke
        // default low; pilihan medium baru tersimpan dengan
        // tier_version 2 dan tetap dihormati.
        let tier_version = data
            .get("tier_version")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        if let Some(tier) = data.get("tier").and_then(Value::as_str) {
            prefs.tier = match tier {
                "low" | "high" | "custom" => tier.to_string(),
                "medium" if tier_version >= 2 => "medium".to_string(),
                "medium" | "quality" | "u2netp" => "low".to_string(),
                _ => prefs.tier.clone(),
            };
        }
        if let Some(source) = data.get("face_source").and_then(Value::as_str) {
            if matches!(source, "builtin" | "custom") {
                prefs.face_source = source.to_string();
            }
        }
        prefs.custom_face = custom_from_json(data.get("custom_face"));
        prefs.custom_segmenter = custom_from_json(data.get("custom_segmenter"));
    }
    // Pilihan kustom tanpa file terdaftar tidak mengunci: jatuh ke bawaan.
    if prefs.tier == "custom" && prefs.custom_segmenter.is_none() {
        prefs.tier = "low".to_string();
    }
    if prefs.face_source == "custom" && prefs.custom_face.is_none() {
        prefs.face_source = "builtin".to_string();
    }
    prefs
}

pub fn save_prefs(config_dir: &Path, prefs: &VisionPrefs) -> Result<()> {
    let custom_json = |custom: &Option<CustomModel>| match custom {
        Some(custom) => json!({
            "file": custom.file,
            "sha256": custom.sha256,
            "original_name": custom.original_name,
        }),
        None => Value::Null,
    };
    let data = json!({
        "tier": prefs.tier,
        "tier_version": 2,
        "face_source": prefs.face_source,
        "custom_face": custom_json(&prefs.custom_face),
        "custom_segmenter": custom_json(&prefs.custom_segmenter),
    });
    config::write_json_atomic(&config_dir.join("vision.json"), &data)
}

/// Status `GET /api/models`: bentuk lama `{models:[{id,installed,
/// size_mb}]}` dipertahankan + field tier/kustom ADR-022.
pub fn status_json(config_dir: &Path, models_root: &Path) -> Value {
    let prefs = load_prefs(config_dir);
    let models: Vec<Value> = MODELS
        .iter()
        .map(|model| {
            json!({
                "id": model.id,
                "kind": model.kind,
                "tier": model.tier,
                "title": model.title,
                "file": model.file,
                "installed": installed(model, models_root),
                "size_mb": model.size_bytes as f64 / 1_000_000.0,
                "size_bytes": model.size_bytes,
                "sha256": model.sha256,
                "selected": (model.kind == "segmenter" && prefs.tier == model.tier)
                    || (model.kind == "face" && prefs.face_source == "builtin"),
            })
        })
        .collect();
    let custom_json = |custom: &Option<CustomModel>| match custom {
        Some(custom) => json!({
            "file": custom.file,
            "sha256": custom.sha256,
            "original_name": custom.original_name,
            "installed": custom_dir(models_root).join(&custom.file).is_file(),
        }),
        None => Value::Null,
    };
    json!({
        "models": models,
        "tier": prefs.tier,
        "face_source": prefs.face_source,
        "custom": {
            "face": custom_json(&prefs.custom_face),
            "segmenter": custom_json(&prefs.custom_segmenter),
        },
        "models_dir": config::path_str(&vision_dir(models_root)),
        "custom_dir": config::path_str(&custom_dir(models_root)),
    })
}

/// Pilih tier segmenter dan/atau sumber face. Kustom hanya bisa dipilih
/// sesudah file kustom terdaftar; selain itu error jelas, prefs utuh.
pub fn select(
    config_dir: &Path,
    tier: Option<&str>,
    face_source: Option<&str>,
) -> Result<VisionPrefs> {
    let mut prefs = load_prefs(config_dir);
    if let Some(tier) = tier {
        let tier = match tier {
            "fast" | "standard" => "low",
            "quality" | "u2netp" => "low",
            "best" => "high",
            other => other,
        };
        if !matches!(tier, "low" | "medium" | "high" | "custom") {
            return Err(Error::value(format!(
                "unknown visual quality tier: {tier} (use low, medium, high or custom)"
            )));
        }
        if tier == "custom" && prefs.custom_segmenter.is_none() {
            return Err(Error::value(
                "no custom segmenter model registered yet; add a local .onnx file first",
            ));
        }
        prefs.tier = tier.to_string();
    }
    if let Some(source) = face_source {
        if !matches!(source, "builtin" | "custom") {
            return Err(Error::value(format!(
                "unknown face model source: {source} (use builtin or custom)"
            )));
        }
        if source == "custom" && prefs.custom_face.is_none() {
            return Err(Error::value(
                "no custom face model registered yet; add a local .onnx file first",
            ));
        }
        prefs.face_source = source.to_string();
    }
    save_prefs(config_dir, &prefs)?;
    Ok(prefs)
}

// ---------------------------------------------------------------- Unduh/hapus

static DOWNLOAD_LOCK: Mutex<()> = Mutex::new(());

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancelled(cancel) {
        return Err(Error::Runtime("cutout cancelled".to_string()));
    }
    Ok(())
}

/// Unduh satu model bawaan on-request: pin ukuran + SHA-256, resume
/// `.part`, rename atomic (transcribe::download_file). Hasil sama asli
/// `{"model": id}` (id kanonis baru).
pub fn download(
    id: &str,
    models_root: &Path,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f64)>,
) -> Result<Value> {
    let model = model_by_id(id).ok_or_else(|| Error::value("unknown model"))?;
    download_from(model.url, model, models_root, cancel, progress)
}

/// Jalur sama URL eksplisit untuk test lokal 127.0.0.1.
pub fn download_from(
    url: &str,
    model: &VisionModel,
    models_root: &Path,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f64)>,
) -> Result<Value> {
    let _guard = DOWNLOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    check_cancel(cancel)?;
    let file = ModelFile {
        file: model.file,
        repo_id: model.id,
        url: model.url,
        size_bytes: model.size_bytes,
        sha256: model.sha256,
    };
    let dir = vision_dir(models_root);
    transcribe::download_file_from(url, &file, &dir, cancel, &|done, total| {
        if let Some(progress) = progress {
            progress(if total > 0 {
                done as f64 / total as f64
            } else {
                0.0
            });
        }
    })?;
    Ok(json!({"model": model.id}))
}

/// Hapus file model bawaan atau kustom (`custom-face`/
/// `custom-segmenter`). Pilihan tier tidak diubah untuk bawaan (status
/// jujur belum terpasang); kustom yang dihapus mengembalikan pilihan ke
/// bawaan supaya tidak terkunci ke file yang sudah tidak ada.
pub fn delete(id: &str, config_dir: &Path, models_root: &Path) -> Result<Value> {
    if let Some(kind) = id.strip_prefix("custom-") {
        if !matches!(kind, "face" | "segmenter") {
            return Err(Error::value("unknown model"));
        }
        let mut prefs = load_prefs(config_dir);
        let slot = if kind == "face" {
            &mut prefs.custom_face
        } else {
            &mut prefs.custom_segmenter
        };
        let removed = match slot.take() {
            Some(custom) => {
                let path = custom_dir(models_root).join(&custom.file);
                match std::fs::remove_file(&path) {
                    Ok(()) => true,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                    Err(e) => return Err(Error::io(&path, &e)),
                }
            }
            None => false,
        };
        if kind == "face" && prefs.face_source == "custom" {
            prefs.face_source = "builtin".to_string();
        }
        if kind == "segmenter" && prefs.tier == "custom" {
            prefs.tier = "low".to_string();
        }
        save_prefs(config_dir, &prefs)?;
        release_session();
        crate::face::release_detector();
        return Ok(json!({"ok": true, "removed": removed, "model": id}));
    }
    let model = model_by_id(id).ok_or_else(|| Error::value("unknown model"))?;
    let path = model_path(model, models_root);
    let removed = match std::fs::remove_file(&path) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(Error::io(&path, &e)),
    };
    // .part sisa ikut dibersihkan supaya status bersih total.
    let part = vision_dir(models_root).join(format!("{}.part", model.file));
    let _ = std::fs::remove_file(&part);
    if model.kind == "face" {
        crate::face::release_detector();
    } else {
        release_session();
    }
    Ok(json!({"ok": true, "removed": removed, "model": model.id}))
}

// ---------------------------------------------------------------- ONNX gate

/// Signature model hasil parse protobuf ONNX asli (bukan tebakan
/// ekstensi). Dipakai gerbang format + info risiko DWYOR.
#[derive(Debug, Clone)]
pub struct OnnxSignature {
    pub ir_version: i64,
    pub opsets: Vec<(String, i64)>,
    pub inputs: Vec<TensorInfo>,
    pub outputs: Vec<TensorInfo>,
    pub nodes: usize,
}

#[derive(Debug, Clone)]
pub struct TensorInfo {
    pub name: String,
    /// ONNX TensorProto.DataType (1 = FLOAT).
    pub elem_type: i64,
    /// Dimensi statis; None = dinamis/simbolik.
    pub shape: Vec<Option<i64>>,
}

impl OnnxSignature {
    pub fn to_json(&self) -> Value {
        let tensors = |items: &[TensorInfo]| -> Vec<Value> {
            items
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "elem_type": t.elem_type,
                        "shape": t.shape.iter().map(|d| match d {
                            Some(v) => json!(v),
                            None => Value::Null,
                        }).collect::<Vec<_>>(),
                    })
                })
                .collect()
        };
        json!({
            "ir_version": self.ir_version,
            "opsets": self.opsets.iter().map(|(domain, version)| {
                json!({"domain": domain, "version": version})
            }).collect::<Vec<_>>(),
            "inputs": tensors(&self.inputs),
            "outputs": tensors(&self.outputs),
            "nodes": self.nodes,
        })
    }

    /// Tebakan kecocokan untuk info risiko saja, BUKAN gerbang larangan
    /// (ADR-022): YuNet-style = 12 output stride; mask = 1 output
    /// 4-dimensi channel 1/2.
    pub fn compatibility_hint(&self, kind: &str) -> &'static str {
        if kind == "face" {
            if self.outputs.len() == 12 {
                "looks like a YuNet-style face detector (12 outputs)"
            } else {
                "does not look YuNet-style (expected 12 outputs); face tracking will probably fail"
            }
        } else if self.outputs.len() == 1
            && self.outputs[0].shape.len() == 4
            && matches!(self.outputs[0].shape[1], Some(1) | Some(2) | None)
        {
            "looks like a 1-channel mask segmenter"
        } else {
            "output does not look like a 1-channel mask; cutout will probably fail"
        }
    }
}

/// Satu field protobuf: (nomor, wire type, payload, nilai varint).
type ProtoField<'a> = (u64, u64, &'a [u8], u64);

struct ProtoReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ProtoReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        ProtoReader { bytes, pos: 0 }
    }
    fn varint(&mut self) -> std::result::Result<u64, String> {
        let mut value: u64 = 0;
        for shift in (0..70).step_by(7) {
            let byte = *self.bytes.get(self.pos).ok_or("truncated varint")?;
            self.pos += 1;
            if shift == 63 && byte > 1 {
                return Err("varint overflow".to_string());
            }
            value |= ((byte & 0x7f) as u64) << shift.min(63);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("varint too long".to_string())
    }
    /// Baca satu field: (nomor, wire type, payload). Payload varint
    /// dikembalikan sebagai 8 byte LE di Vec kecil; len-delimited
    /// sebagai slice aslinya.
    fn field(&mut self) -> std::result::Result<Option<ProtoField<'a>>, String> {
        if self.pos >= self.bytes.len() {
            return Ok(None);
        }
        let tag = self.varint()?;
        let (number, wire) = (tag >> 3, tag & 7);
        if number == 0 {
            return Err("field number 0".to_string());
        }
        match wire {
            0 => Ok(Some((number, wire, &[], self.varint()?))),
            1 => {
                let start = self.pos;
                self.pos = self
                    .pos
                    .checked_add(8)
                    .filter(|end| *end <= self.bytes.len())
                    .ok_or("truncated 64-bit field")?;
                Ok(Some((number, wire, &self.bytes[start..self.pos], 0)))
            }
            2 => {
                let len = self.varint()? as usize;
                let start = self.pos;
                self.pos = self
                    .pos
                    .checked_add(len)
                    .filter(|end| *end <= self.bytes.len())
                    .ok_or("length-delimited field overruns file")?;
                Ok(Some((number, wire, &self.bytes[start..self.pos], 0)))
            }
            5 => {
                let start = self.pos;
                self.pos = self
                    .pos
                    .checked_add(4)
                    .filter(|end| *end <= self.bytes.len())
                    .ok_or("truncated 32-bit field")?;
                Ok(Some((number, wire, &self.bytes[start..self.pos], 0)))
            }
            _ => Err(format!("invalid wire type {wire}")),
        }
    }
}

fn proto_string(bytes: &[u8]) -> std::result::Result<String, String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| "invalid UTF-8 string field".to_string())
}

fn parse_value_info(bytes: &[u8]) -> std::result::Result<TensorInfo, String> {
    let mut info = TensorInfo {
        name: String::new(),
        elem_type: 0,
        shape: Vec::new(),
    };
    let mut reader = ProtoReader::new(bytes);
    while let Some((number, wire, payload, _)) = reader.field()? {
        match (number, wire) {
            (1, 2) => info.name = proto_string(payload)?,
            (2, 2) => {
                // TypeProto: field 1 = tensor_type.
                let mut type_reader = ProtoReader::new(payload);
                while let Some((n, w, p, _)) = type_reader.field()? {
                    if (n, w) == (1, 2) {
                        let mut tensor_reader = ProtoReader::new(p);
                        while let Some((tn, tw, tp, tv)) = tensor_reader.field()? {
                            match (tn, tw) {
                                (1, 0) => info.elem_type = tv as i64,
                                (2, 2) => {
                                    // TensorShapeProto: field 1 = dim berulang.
                                    let mut shape_reader = ProtoReader::new(tp);
                                    while let Some((sn, sw, sp, _)) = shape_reader.field()? {
                                        if (sn, sw) == (1, 2) {
                                            let mut dim_reader = ProtoReader::new(sp);
                                            let mut dim = None;
                                            while let Some((dn, dw, _dp, dv)) =
                                                dim_reader.field()?
                                            {
                                                if (dn, dw) == (1, 0) {
                                                    dim = Some(dv as i64);
                                                }
                                            }
                                            info.shape.push(dim);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(info)
}

/// Parse ModelProto ONNX asli dari byte file. Gerbang format keras
/// ADR-022: seluruh file harus protobuf valid yang habis persis,
/// ir_version + opset_import + graph (node/input/output) wajib ada.
/// File .exe/.zip/.py yang di-rename .onnx gagal di sini.
pub fn parse_onnx(bytes: &[u8]) -> std::result::Result<OnnxSignature, String> {
    if bytes.len() < 16 {
        return Err("file too small to be an ONNX model".to_string());
    }
    let mut ir_version: Option<i64> = None;
    let mut opsets = Vec::new();
    let mut graph: Option<&[u8]> = None;
    let mut reader = ProtoReader::new(bytes);
    while let Some((number, wire, payload, value)) = reader.field()? {
        match (number, wire) {
            (1, 0) => ir_version = Some(value as i64),
            (7, 2) => graph = Some(payload),
            (8, 2) => {
                let mut domain = String::new();
                let mut version = 0i64;
                let mut opset_reader = ProtoReader::new(payload);
                while let Some((n, w, p, v)) = opset_reader.field()? {
                    match (n, w) {
                        (1, 2) => domain = proto_string(p)?,
                        (2, 0) => version = v as i64,
                        _ => {}
                    }
                }
                opsets.push((domain, version));
            }
            // producer_name/doc_string/metadata dll: lewati, tetap
            // tervalidasi wire-nya oleh reader.
            _ => {}
        }
    }
    let ir_version = ir_version.ok_or("missing ir_version: not an ONNX ModelProto")?;
    if !(1..=20).contains(&ir_version) {
        return Err(format!("unsupported ONNX ir_version {ir_version}"));
    }
    if opsets.is_empty() {
        return Err("missing opset_import: not an ONNX ModelProto".to_string());
    }
    let graph = graph.ok_or("missing graph: not an ONNX ModelProto")?;
    let mut signature = OnnxSignature {
        ir_version,
        opsets,
        inputs: Vec::new(),
        outputs: Vec::new(),
        nodes: 0,
    };
    let mut graph_reader = ProtoReader::new(graph);
    while let Some((number, wire, payload, _)) = graph_reader.field()? {
        match (number, wire) {
            (1, 2) => {
                // NodeProto wajib parse sebagai protobuf juga.
                let mut node_reader = ProtoReader::new(payload);
                while node_reader.field()?.is_some() {}
                signature.nodes += 1;
            }
            (11, 2) => signature.inputs.push(parse_value_info(payload)?),
            (12, 2) => signature.outputs.push(parse_value_info(payload)?),
            _ => {}
        }
    }
    if signature.nodes == 0 {
        return Err("ONNX graph has no nodes".to_string());
    }
    if signature.inputs.is_empty() || signature.outputs.is_empty() {
        return Err("ONNX graph has no declared inputs/outputs".to_string());
    }
    Ok(signature)
}

const MAX_CUSTOM_BYTES: u64 = 512 * 1024 * 1024;

/// Daftarkan model kustom lokal (DWYOR ADR-022). Urutan gerbang:
/// konfirmasi eksplisit -> ekstensi .onnx -> parse ONNX asli -> salin
/// atomic ke `data/models/custom/` -> catat hash prefs -> pilih.
/// Signature/ort-load hanya info peringatan, bukan larangan.
pub fn register_custom(
    config_dir: &Path,
    models_root: &Path,
    kind: &str,
    source: &Path,
    confirm: bool,
) -> Result<Value> {
    if !matches!(kind, "face" | "segmenter") {
        return Err(Error::value(format!(
            "unknown custom model kind: {kind} (use face or segmenter)"
        )));
    }
    if !confirm {
        return Err(Error::value(
            "custom model needs explicit confirmation: only use .onnx files from a source you trust, at your own risk (DWYOR)",
        ));
    }
    let original_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !original_name.to_lowercase().ends_with(".onnx") {
        return Err(Error::value(format!(
            "{}: only .onnx model files are accepted",
            config::path_str(source)
        )));
    }
    let metadata = std::fs::metadata(source).map_err(|e| Error::io(source, &e))?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_CUSTOM_BYTES {
        return Err(Error::value(format!(
            "{}: custom model must be a file of 1..{} bytes",
            config::path_str(source),
            MAX_CUSTOM_BYTES
        )));
    }
    let bytes = std::fs::read(source).map_err(|e| Error::io(source, &e))?;
    let signature = parse_onnx(&bytes).map_err(|reason| {
        Error::value(format!(
            "{}: not a valid ONNX model ({reason}); only real .onnx files are accepted",
            config::path_str(source)
        ))
    })?;
    let sha256 = transcribe::sha256_file_hex(source, None)?;
    let dir = custom_dir(models_root);
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
    let file_name = format!("{kind}-custom-{}.onnx", &sha256[..12]);
    let dest = dir.join(&file_name);
    if !dest.is_file() {
        // Salin atomic: tmp di folder sama, fsync, rename; hash tujuan
        // diverifikasi sama dengan sumber.
        let tmp = dir.join(format!(".{file_name}.{}.tmp", std::process::id()));
        let copy = (|| -> std::io::Result<()> {
            let mut out = std::fs::File::create(&tmp)?;
            out.write_all(&bytes)?;
            out.sync_all()?;
            drop(out);
            std::fs::rename(&tmp, &dest)
        })();
        if let Err(error) = copy {
            let _ = std::fs::remove_file(&tmp);
            return Err(Error::Io {
                path: dest.clone(),
                message: format!("{} -> {}: {error}", tmp.display(), dest.display()),
            });
        }
        if transcribe::sha256_file_hex(&dest, None)? != sha256 {
            let _ = std::fs::remove_file(&dest);
            return Err(Error::value(format!(
                "{}: copied custom model hash mismatch; file discarded",
                config::path_str(&dest)
            )));
        }
    }
    // Info risiko saja: coba load ort; gagal load tidak menolak
    // pendaftaran (DWYOR), tapi user diberi tahu + tawaran bawaan.
    let warning = match load_session(&dest) {
        Ok(_) => signature.compatibility_hint(kind).to_string(),
        Err(error) => format!(
            "{}; ONNX Runtime cannot load it ({error}). It is saved anyway at your own risk; switch back to the built-in model any time.",
            signature.compatibility_hint(kind)
        ),
    };
    let mut prefs = load_prefs(config_dir);
    let custom = CustomModel {
        file: file_name.clone(),
        sha256: sha256.clone(),
        original_name,
    };
    if kind == "face" {
        prefs.custom_face = Some(custom);
        prefs.face_source = "custom".to_string();
    } else {
        prefs.custom_segmenter = Some(custom);
        prefs.tier = "custom".to_string();
    }
    save_prefs(config_dir, &prefs)?;
    release_session();
    crate::face::release_detector();
    Ok(json!({
        "ok": true,
        "kind": kind,
        "file": file_name,
        "sha256": sha256,
        "signature": signature.to_json(),
        "warning": warning,
        "models": status_json(config_dir, models_root),
    }))
}

// ---------------------------------------------------------------- ort session

fn ort_env() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<std::result::Result<ort::environment::Environment, String>> =
        OnceLock::new();
    match ENV.get_or_init(|| {
        ort::init()
            .with_name("cliepp")
            .build()
            .map_err(|e| e.to_string())
    }) {
        Ok(env) => Ok(env),
        Err(message) => Err(Error::Runtime(format!(
            "ONNX Runtime init failed: {message}"
        ))),
    }
}

/// Session ort CPU, intra-op 2 thread seperti asli
/// (`intra_op_num_threads=2`). Error menyebut path persis.
pub fn load_session(path: &Path) -> Result<ort::session::Session> {
    let env = ort_env()?;
    let fail = |e: ort::Error| {
        Error::Runtime(format!(
            "{}: ONNX Runtime cannot load this model: {e}. Use the built-in model instead.",
            config::path_str(path)
        ))
    };
    ort::session::Session::builder(env)
        .map_err(fail)?
        .with_intra_threads(2)
        .map_err(|e| fail(e.into()))?
        .commit_from_file(path)
        .map_err(fail)
}

/// Jalankan satu input f32 NCHW/NHWC, kembalikan semua output f32
/// (nama, shape, data). Output non-f32 = error teknis jelas.
/// Satu output inferensi: (nama, shape, data f32).
pub type OrtOutput = (String, Vec<i64>, Vec<f32>);

pub fn run_f32(
    session: &mut ort::session::Session,
    shape: [usize; 4],
    data: Vec<f32>,
    path: &Path,
) -> Result<Vec<OrtOutput>> {
    let tensor = ort::value::Tensor::from_array((shape, data.into_boxed_slice())).map_err(|e| {
        Error::Runtime(format!(
            "{}: cannot build input tensor: {e}",
            config::path_str(path)
        ))
    })?;
    let outputs = session.run(ort::inputs![tensor]).map_err(|e| {
        Error::Runtime(format!(
            "{}: inference failed: {e}. Use the built-in model instead.",
            config::path_str(path)
        ))
    })?;
    let mut result = Vec::new();
    for (name, value) in outputs.iter() {
        let (shape, slice) = value.try_extract_tensor::<f32>().map_err(|e| {
            Error::Runtime(format!(
                "{}: output {name} is not a float tensor: {e}. Use the built-in model instead.",
                config::path_str(path)
            ))
        })?;
        result.push((
            name.to_string(),
            shape.iter().copied().collect::<Vec<i64>>(),
            slice.to_vec(),
        ));
    }
    Ok(result)
}

// ---------------------------------------------------------------- Resize

/// Bilinear half-pixel (kira-kira PIL BILINEAR asli) RGB u8 -> f32
/// 0..255, ukuran tujuan persis. Buffer berbatas ukuran tujuan.
pub fn resize_rgb(rgb: &[u8], width: usize, height: usize, tw: usize, th: usize) -> Vec<f32> {
    let mut out = vec![0f32; tw * th * 3];
    if width == 0 || height == 0 || rgb.len() < width * height * 3 {
        return out;
    }
    let sx = width as f32 / tw as f32;
    let sy = height as f32 / th as f32;
    for y in 0..th {
        let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, (height - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(height - 1);
        let wy = fy - y0 as f32;
        for x in 0..tw {
            let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, (width - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let wx = fx - x0 as f32;
            for c in 0..3 {
                let p = |xx: usize, yy: usize| rgb[(yy * width + xx) * 3 + c] as f32;
                out[(y * tw + x) * 3 + c] = p(x0, y0) * (1.0 - wx) * (1.0 - wy)
                    + p(x1, y0) * wx * (1.0 - wy)
                    + p(x0, y1) * (1.0 - wx) * wy
                    + p(x1, y1) * wx * wy;
            }
        }
    }
    out
}

/// Resize RGB ke u8 (untuk downscale YuNet).
pub fn resize_rgb_u8(rgb: &[u8], width: usize, height: usize, tw: usize, th: usize) -> Vec<u8> {
    resize_rgb(rgb, width, height, tw, th)
        .into_iter()
        .map(|v| v.round().clamp(0.0, 255.0) as u8)
        .collect()
}

/// Padanan `_resize_mask` asli: bilinear f32, clip 0..1.
pub fn resize_mask(mask: &[f32], width: usize, height: usize, tw: usize, th: usize) -> Vec<f32> {
    let mut out = vec![0f32; tw * th];
    if width == 0 || height == 0 || mask.len() < width * height {
        return out;
    }
    let sx = width as f32 / tw as f32;
    let sy = height as f32 / th as f32;
    for y in 0..th {
        let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, (height - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(height - 1);
        let wy = fy - y0 as f32;
        for x in 0..tw {
            let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, (width - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let wx = fx - x0 as f32;
            let p = |xx: usize, yy: usize| mask[yy * width + xx];
            out[y * tw + x] = (p(x0, y0) * (1.0 - wx) * (1.0 - wy)
                + p(x1, y0) * wx * (1.0 - wy)
                + p(x0, y1) * (1.0 - wx) * wy
                + p(x1, y1) * wx * wy)
                .clamp(0.0, 1.0);
        }
    }
    out
}

// ---------------------------------------------------------------- Segment

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmenterKind {
    PpHumanSeg,
    /// MODNet sisi pendek 320 (tier Medium ADR-023).
    ModNetMedium,
    /// MODNet sisi pendek 512 (tier High ADR-023).
    ModNetHigh,
    Custom,
}

impl SegmenterKind {
    pub fn label(self) -> &'static str {
        match self {
            SegmenterKind::PpHumanSeg => "low",
            SegmenterKind::ModNetMedium => "medium",
            SegmenterKind::ModNetHigh => "high",
            SegmenterKind::Custom => "custom",
        }
    }
}

/// Resolusi pilihan segmenter: override meta cutout (`fast`/`quality`
/// lama, tier baru, `custom`) atau tier prefs. File belum ada = error
/// sama pola asli + path + tawaran unduh.
pub fn resolve_segmenter(
    prefs: &VisionPrefs,
    models_root: &Path,
    override_model: Option<&str>,
) -> Result<(SegmenterKind, PathBuf)> {
    let choice = override_model.unwrap_or(&prefs.tier);
    let (kind, path) = match choice {
        // Meta lama `quality`/nama model yang dibuang: migrasi low.
        "low" | "fast" | "standard" | "quality" | "u2netp" => (
            SegmenterKind::PpHumanSeg,
            model_path(model_by_id("low").unwrap(), models_root),
        ),
        "medium" => (
            SegmenterKind::ModNetMedium,
            model_path(model_by_id("medium").unwrap(), models_root),
        ),
        "high" | "best" => (
            SegmenterKind::ModNetHigh,
            model_path(model_by_id("high").unwrap(), models_root),
        ),
        "custom" => match &prefs.custom_segmenter {
            Some(custom) => (
                SegmenterKind::Custom,
                custom_dir(models_root).join(&custom.file),
            ),
            None => {
                return Err(Error::value(
                    "no custom segmenter model registered yet; add a local .onnx file first or use a built-in tier",
                ))
            }
        },
        other => return Err(Error::value(format!("unknown model: {other}"))),
    };
    if !path.is_file() {
        return Err(Error::value(format!(
            "{} person model not installed; download it first ({})",
            kind.label(),
            config::path_str(&path)
        )));
    }
    Ok((kind, path))
}

/// Resolusi model face: bawaan YuNet atau kustom terdaftar.
pub fn resolve_face(prefs: &VisionPrefs, models_root: &Path) -> Result<PathBuf> {
    if prefs.face_source == "custom" {
        if let Some(custom) = &prefs.custom_face {
            let path = custom_dir(models_root).join(&custom.file);
            if path.is_file() {
                return Ok(path);
            }
            return Err(Error::value(format!(
                "custom face model file is missing ({}); re-add it or use the built-in YuNet model",
                config::path_str(&path)
            )));
        }
    }
    let path = model_path(model_by_id("yunet").unwrap(), models_root);
    if !path.is_file() {
        return Err(Error::value(format!(
            "face model not installed; download YuNet first ({})",
            config::path_str(&path)
        )));
    }
    Ok(path)
}

struct CachedSegmenter {
    path: PathBuf,
    kind: SegmenterKind,
    session: ort::session::Session,
    /// Signature kustom dibaca sekali saat session dibuat.
    signature: Option<OnnxSignature>,
}

fn segmenter_cache() -> &'static Mutex<Option<CachedSegmenter>> {
    static CACHE: OnceLock<Mutex<Option<CachedSegmenter>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Padanan `close_session` asli: lepas session segmenter (ADR-016).
pub fn release_session() {
    if let Ok(mut cache) = segmenter_cache().lock() {
        *cache = None;
    }
}

fn with_segmenter<T>(
    kind: SegmenterKind,
    path: &Path,
    work: impl FnOnce(&mut ort::session::Session, Option<&OnnxSignature>) -> Result<T>,
) -> Result<T> {
    let mut cache = segmenter_cache().lock().unwrap_or_else(|e| e.into_inner());
    let stale = cache
        .as_ref()
        .is_none_or(|cached| cached.path != path || cached.kind != kind);
    if stale {
        *cache = None; // session lama dilepas sebelum yang baru dibuat
        let signature = if kind == SegmenterKind::Custom {
            let bytes = std::fs::read(path).map_err(|e| Error::io(path, &e))?;
            Some(parse_onnx(&bytes).map_err(|reason| {
                Error::value(format!(
                    "{}: not a valid ONNX model ({reason}); use a built-in tier instead",
                    config::path_str(path)
                ))
            })?)
        } else {
            None
        };
        *cache = Some(CachedSegmenter {
            path: path.to_path_buf(),
            kind,
            session: load_session(path)?,
            signature,
        });
    }
    let cached = cache.as_mut().unwrap();
    work(&mut cached.session, cached.signature.as_ref())
}

fn nchw(rgb: &[f32], width: usize, height: usize, norm: impl Fn(f32, usize) -> f32) -> Vec<f32> {
    let mut tensor = vec![0f32; 3 * width * height];
    for c in 0..3 {
        for i in 0..width * height {
            tensor[c * width * height + i] = norm(rgb[i * 3 + c], c);
        }
    }
    tensor
}

/// Ukuran input MODNet: sisi pendek `short_side` (Medium 320,
/// High 512 resep resmi), kelipatan 32.
fn modnet_size(width: usize, height: usize, short_side: usize) -> (usize, usize) {
    let scale = short_side as f32 / width.min(height).max(1) as f32;
    let round32 = |v: f32| ((v / 32.0).round() as usize).max(1) * 32;
    (
        round32(width as f32 * scale),
        round32(height as f32 * scale),
    )
}

/// Padanan `_segment` asli: mask orang f32 0..1 ukuran frame masuk.
/// Preprocessing per model persis riset: PP-HumanSeg 192 RGB [-1,1]
/// channel 1; MODNet RGB [-1,1] sisi pendek 320 (Medium) / 512
/// (High); kustom generik NCHW/
/// NHWC dari signature, normalisasi [-1,1], output mask pertama.
pub fn segment(
    rgb: &[u8],
    width: usize,
    height: usize,
    kind: SegmenterKind,
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<f32>> {
    check_cancel(cancel)?;
    if width == 0 || height == 0 || rgb.len() < width * height * 3 {
        return Err(Error::value("segment frame is empty"));
    }
    let mask = with_segmenter(kind, path, |session, signature| {
        let (tw, th, tensor, nhwc) = match kind {
            SegmenterKind::PpHumanSeg => {
                let resized = resize_rgb(rgb, width, height, 192, 192);
                (
                    192,
                    192,
                    nchw(&resized, 192, 192, |v, _| (v / 255.0 - 0.5) / 0.5),
                    false,
                )
            }
            SegmenterKind::ModNetMedium | SegmenterKind::ModNetHigh => {
                let short_side = if kind == SegmenterKind::ModNetMedium {
                    320
                } else {
                    512
                };
                let (tw, th) = modnet_size(width, height, short_side);
                let resized = resize_rgb(rgb, width, height, tw, th);
                (
                    tw,
                    th,
                    nchw(&resized, tw, th, |v, _| (v / 255.0 - 0.5) / 0.5),
                    false,
                )
            }
            SegmenterKind::Custom => {
                let shape = signature
                    .and_then(|s| s.inputs.first())
                    .map(|t| t.shape.clone())
                    .unwrap_or_default();
                let dim = |index: usize| {
                    shape
                        .get(index)
                        .copied()
                        .flatten()
                        .filter(|v| *v > 0)
                        .map(|v| v as usize)
                };
                // NHWC bila channel di dimensi terakhir.
                if shape.len() == 4 && dim(3) == Some(3) && dim(1) != Some(3) {
                    let th = dim(1).unwrap_or(320);
                    let tw = dim(2).unwrap_or(320);
                    let resized = resize_rgb(rgb, width, height, tw, th);
                    let tensor = resized.iter().map(|v| (v / 255.0 - 0.5) / 0.5).collect();
                    (tw, th, tensor, true)
                } else {
                    let th = dim(2).unwrap_or(320);
                    let tw = dim(3).unwrap_or(320);
                    let resized = resize_rgb(rgb, width, height, tw, th);
                    (
                        tw,
                        th,
                        nchw(&resized, tw, th, |v, _| (v / 255.0 - 0.5) / 0.5),
                        false,
                    )
                }
            }
        };
        let shape = if nhwc { [1, th, tw, 3] } else { [1, 3, th, tw] };
        let outputs = run_f32(session, shape, tensor, path)?;
        let (_, out_shape, data) = outputs.into_iter().next().ok_or_else(|| {
            Error::Runtime(format!(
                "{}: model returned no output; use a built-in tier instead",
                config::path_str(path)
            ))
        })?;
        // Interpretasi mask: [1,C,h,w] (PP C=2 ambil channel 1),
        // [1,h,w,1], atau [1,1,h,w]. Di luar itu error teknis jelas.
        let (mw, mh, offset) = match out_shape.as_slice() {
            [1, channels, h, w] if *channels >= 1 && *h > 0 && *w > 0 => {
                let channel = if kind == SegmenterKind::PpHumanSeg && *channels >= 2 {
                    1
                } else {
                    0
                };
                (
                    *w as usize,
                    *h as usize,
                    channel * (*h as usize) * (*w as usize),
                )
            }
            [1, h, w, 1] if *h > 0 && *w > 0 => (*w as usize, *h as usize, 0),
            _ => {
                return Err(Error::Runtime(format!(
                    "{}: output shape {:?} is not a 1-channel mask; use a built-in tier instead",
                    config::path_str(path),
                    out_shape
                )))
            }
        };
        if data.len() < offset + mw * mh {
            return Err(Error::Runtime(format!(
                "{}: mask output too small; use a built-in tier instead",
                config::path_str(path)
            )));
        }
        let mut mask: Vec<f32> = data[offset..offset + mw * mh].to_vec();
        // Logit mentah (di luar 0..1) dilewatkan sigmoid; probabilitas
        // bawaan model dipertahankan apa adanya seperti asli.
        if mask
            .iter()
            .any(|v| !v.is_finite() || *v < -0.001 || *v > 1.001)
        {
            for value in &mut mask {
                *value = if value.is_finite() {
                    1.0 / (1.0 + (-*value).exp())
                } else {
                    0.0
                };
            }
        }
        Ok(resize_mask(&mask, mw, mh, width, height))
    })?;
    check_cancel(cancel)?;
    Ok(mask)
}

// ---------------------------------------------------------------- Cutout

/// Padanan `reframe.crop_rect` (modul reframe wave 6; potongan kecil
/// ini dipakai cutout/track-face, pesan error persis asli).
pub fn crop_rect(value: Option<&Value>) -> Result<Value> {
    let default = json!({"x": 0.25, "y": 0, "w": 0.5, "h": 1});
    let value = value.unwrap_or(&default);
    let get = |key: &str| value.get(key).and_then(Value::as_f64);
    let valid = value.is_object()
        && ["x", "y", "w", "h"].iter().all(|k| get(k).is_some())
        && ["x", "y", "w", "h"]
            .iter()
            .all(|k| get(k).is_some_and(|v| v.is_finite()))
        && get("x").unwrap() >= 0.0
        && get("y").unwrap() >= 0.0
        && get("w").unwrap() >= 0.05
        && get("h").unwrap() >= 0.05
        && get("x").unwrap() + get("w").unwrap() <= 1.0
        && get("y").unwrap() + get("h").unwrap() <= 1.0;
    if !valid {
        return Err(Error::value("invalid crop rectangle"));
    }
    Ok(json!({
        "x": value["x"].clone(), "y": value["y"].clone(),
        "w": value["w"].clone(), "h": value["h"].clone(),
    }))
}

/// Padanan `crop_pixels` asli.
pub fn crop_pixels(width: i64, height: i64, crop: &Value) -> Result<(i64, i64, i64, i64)> {
    let box_ = crop_rect(Some(crop))?;
    let (bx, by, bw, bh) = (
        box_["x"].as_f64().unwrap(),
        box_["y"].as_f64().unwrap(),
        box_["w"].as_f64().unwrap(),
        box_["h"].as_f64().unwrap(),
    );
    let x = (width as f64 * bx) as i64;
    let y = (height as f64 * by) as i64;
    let w = (2).max((width as f64 * bw) as i64 / 2 * 2);
    let h = (2).max((height as f64 * bh) as i64 / 2 * 2);
    Ok((x.min(width - w), y.min(height - h), w, h))
}

fn ffmpeg_args(parts: &[&str]) -> Vec<std::ffi::OsString> {
    parts.iter().map(std::ffi::OsString::from).collect()
}

/// Padanan `cutout` asli: video VP9 transparan crop tetap maks 720p
/// 30fps, alpha per frame dari segmenter pilihan, tanpa smoothing
/// temporal. Tulis `.partial.webm` lalu rename atomic; gagal = sisa
/// dibersihkan. Progress 0..1.
#[allow(clippy::too_many_arguments)]
pub fn cutout(
    video: &Path,
    start: f64,
    end: f64,
    source_size: (i64, i64),
    box_: &Value,
    path: &Path,
    kind: SegmenterKind,
    model_path: &Path,
    cuts: &[[f64; 2]],
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f64)>,
) -> Result<PathBuf> {
    if !start.is_finite() || !end.is_finite() || !(0.0 <= start && start < end) {
        return Err(Error::value("invalid cutout model or range"));
    }
    let cuts = captions::validate_cuts_with(Some(&json!(cuts)), start, end, 0.000001, 0.001)?;
    let crop = crop_pixels(source_size.0, source_size.1, box_)?;
    let (mut w, mut h) = (crop.2, crop.3);
    // ponytail: satu box sumber tetap, maks 720p 30fps seperti asli.
    let scale = (1.0f64).min(720.0 / h as f64).min(1280.0 / w as f64);
    w = (2).max((w as f64 * scale) as i64 / 2 * 2);
    h = (2).max((h as f64 * scale) as i64 / 2 * 2);
    let kept = end - start - cuts.iter().map(|c| c[1] - c[0]).sum::<f64>();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
    }
    let partial = path.with_extension("partial.webm");
    let log = path.with_extension("log");
    let outcome = cutout_inner(
        video,
        start,
        end,
        crop,
        (w, h),
        kept,
        &partial,
        &log,
        kind,
        model_path,
        &cuts,
        cancel,
        progress,
    );
    match outcome {
        Ok(()) => {
            std::fs::rename(&partial, path).map_err(|e| Error::io(path, &e))?;
            let _ = std::fs::remove_file(&log);
            if let Some(progress) = progress {
                progress(1.0);
            }
            Ok(path.to_path_buf())
        }
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            let _ = std::fs::remove_file(&log);
            Err(error)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn cutout_inner(
    video: &Path,
    start: f64,
    end: f64,
    crop: (i64, i64, i64, i64),
    size: (i64, i64),
    kept: f64,
    partial: &Path,
    log: &Path,
    kind: SegmenterKind,
    model_path: &Path,
    cuts: &[[f64; 2]],
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f64)>,
) -> Result<()> {
    let (w, h) = size;
    let ffmpeg = config::ffmpeg()?;
    // Decoder: crop + scale + rgba 30fps, cuts dibuang select asli.
    let mut filters = "fps=30,".to_string();
    if !cuts.is_empty() {
        let select = cuts
            .iter()
            .map(|c| format!("between(t,{:.6},{:.6})", c[0] - start, c[1] - start))
            .collect::<Vec<_>>()
            .join("+");
        filters += &format!("select='not({select})',setpts=N/FRAME_RATE/TB,");
    }
    filters += &format!(
        "crop={}:{}:{}:{},scale={w}:{h},format=rgba",
        crop.2, crop.3, crop.0, crop.1
    );
    let mut decode_args = vec![ffmpeg.clone().into_os_string()];
    decode_args.extend(ffmpeg_args(&[
        "-v",
        "error",
        "-nostdin",
        "-ss",
        &start.to_string(),
        "-t",
        &(end - start).to_string(),
        "-i",
    ]));
    decode_args.push(video.as_os_str().to_os_string());
    decode_args.extend(ffmpeg_args(&[
        "-vf", &filters, "-an", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
    ]));
    let mut decoder = media::child_process(&decode_args, cancel)?;
    let mut decoder_out = decoder
        .stdout
        .take()
        .ok_or_else(|| Error::Runtime("cutout decoding failed".to_string()))?;
    if let Some(mut stderr) = decoder.stderr.take() {
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = stderr.read_to_end(&mut sink);
        });
    }
    // Encoder VP9 alpha, stderr ke log file seperti asli.
    let log_file = std::fs::File::create(log).map_err(|e| Error::io(log, &e))?;
    let mut encode_args = vec![ffmpeg.into_os_string()];
    encode_args.extend(ffmpeg_args(&[
        "-v",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{w}x{h}"),
        "-r",
        "30",
        "-i",
        "pipe:0",
        "-an",
        "-c:v",
        "libvpx-vp9",
        "-pix_fmt",
        "yuva420p",
        "-b:v",
        "0",
        "-crf",
        "30",
        "-deadline",
        "realtime",
        "-cpu-used",
        "5",
    ]));
    encode_args.push(partial.as_os_str().to_os_string());
    let mut encoder = std::process::Command::new(&encode_args[0])
        .args(&encode_args[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log_file)
        .spawn()
        .map_err(|e| Error::Runtime(format!("{}: {e}", encode_args[0].to_string_lossy())))?;
    let mut encoder_in = encoder
        .stdin
        .take()
        .ok_or_else(|| Error::Runtime("cutout encoding failed".to_string()))?;

    let frame_bytes = (w * h * 4) as usize;
    let mut frame = vec![0u8; frame_bytes];
    let mut count = 0usize;
    let mut failure: Option<Error> = None;
    loop {
        if let Err(error) = check_cancel(cancel) {
            failure = Some(error);
            break;
        }
        let mut read = 0;
        while read < frame_bytes {
            match decoder_out.read(&mut frame[read..]) {
                Ok(0) => break,
                Ok(n) => read += n,
                Err(e) => {
                    failure = Some(Error::Runtime(format!("cutout decoding failed: {e}")));
                    break;
                }
            }
        }
        if failure.is_some() || read == 0 {
            break;
        }
        if read != frame_bytes {
            failure = Some(Error::Runtime("incomplete cutout frame".to_string()));
            break;
        }
        // RGB dari RGBA untuk segmenter; alpha ditulis balik.
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        for i in 0..(w * h) as usize {
            rgb[i * 3..i * 3 + 3].copy_from_slice(&frame[i * 4..i * 4 + 3]);
        }
        match segment(&rgb, w as usize, h as usize, kind, model_path, cancel) {
            Ok(mask) => {
                for (i, value) in mask.iter().enumerate() {
                    frame[i * 4 + 3] = (value * 255.0) as u8;
                }
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
        if let Err(e) = encoder_in.write_all(&frame) {
            failure = Some(Error::Runtime(format!("cutout encoding failed: {e}")));
            break;
        }
        count += 1;
        if let Some(progress) = progress {
            progress((count as f64 / (kept * 30.0).max(1.0)).min(0.99));
        }
    }
    drop(encoder_in);
    drop(decoder_out);
    if failure.is_some() {
        let _ = decoder.kill();
        let _ = encoder.kill();
    }
    let decode_status = decoder.wait();
    let encode_status = encoder.wait();
    if let Some(error) = failure {
        return Err(error);
    }
    check_cancel(cancel)?;
    match decode_status {
        Ok(status) if status.success() => {}
        _ => return Err(Error::Runtime("cutout decoding failed".to_string())),
    }
    match encode_status {
        Ok(status) if status.success() && count > 0 => Ok(()),
        _ => Err(Error::Runtime("cutout encoding failed".to_string())),
    }
}

/// Timeout unduh model bawaan di job route (progress lewat job).
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cliepp-vision-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// ONNX ModelProto minimal valid dibangun tangan: ir 8, opset 13,
    /// graph 1 node Identity, input/output [1,3,4,4]/[1,1,4,4].
    pub(crate) fn minimal_onnx() -> Vec<u8> {
        fn varint(mut v: u64) -> Vec<u8> {
            let mut out = Vec::new();
            loop {
                let byte = (v & 0x7f) as u8;
                v >>= 7;
                if v == 0 {
                    out.push(byte);
                    return out;
                }
                out.push(byte | 0x80);
            }
        }
        fn field(number: u64, payload: &[u8]) -> Vec<u8> {
            let mut out = varint(number << 3 | 2);
            out.extend(varint(payload.len() as u64));
            out.extend(payload);
            out
        }
        fn var_field(number: u64, value: u64) -> Vec<u8> {
            let mut out = varint(number << 3);
            out.extend(varint(value));
            out
        }
        fn value_info(name: &str, shape: &[i64]) -> Vec<u8> {
            let mut dims = Vec::new();
            for dim in shape {
                dims.extend(field(1, &var_field(1, *dim as u64)));
            }
            let mut tensor = var_field(1, 1);
            tensor.extend(field(2, &dims));
            let type_proto = field(1, &tensor);
            let mut info = field(1, name.as_bytes());
            info.extend(field(2, &type_proto));
            info
        }
        let mut node = field(1, b"input");
        node.extend(field(2, b"output"));
        node.extend(field(4, b"Identity"));
        let mut graph = field(1, &node);
        graph.extend(field(2, b"g"));
        graph.extend(field(11, &value_info("input", &[1, 3, 4, 4])));
        graph.extend(field(12, &value_info("output", &[1, 1, 4, 4])));
        let opset = var_field(2, 13);
        let mut model = var_field(1, 8);
        model.extend(field(7, &graph));
        model.extend(field(8, &opset));
        model
    }

    #[test]
    fn katalog_pin_dan_default_low() {
        assert_eq!(MODELS.len(), 4);
        for model in &MODELS {
            assert_eq!(model.sha256.len(), 64, "{}", model.id);
            assert!(model.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(model.file.ends_with(".onnx"));
            assert!(model.url.starts_with("https://"));
        }
        assert_eq!(model_by_id("fast").unwrap().id, "low");
        assert_eq!(model_by_id("quality").unwrap().id, "low"); // migrasi ADR-023
        assert_eq!(model_by_id("best").unwrap().id, "high");
        assert!(model_by_id("ngawur").is_none());
        let dir = temp_dir("prefs");
        let prefs = load_prefs(&dir);
        assert_eq!(prefs.tier, "low"); // default ADR-023
        assert_eq!(prefs.face_source, "builtin");
        let status = status_json(&dir, &dir.join("models"));
        assert_eq!(status["tier"], "low");
        assert_eq!(status["models"].as_array().unwrap().len(), 4);
        assert_eq!(status["models"][1]["selected"], true); // low default
        assert_eq!(status["models"][1]["size_mb"], 6.163938);
        // Medium/High berbagi file MODNet yang sama (ADR-023).
        assert_eq!(status["models"][2]["file"], status["models"][3]["file"]);
        assert_eq!(status["models"][2]["sha256"], status["models"][3]["sha256"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn migrasi_prefs_lama_ke_low() {
        // ADR-023: prefs lama menunjuk medium/model yang dibuang ->
        // default low; medium baru (tier_version 2) tetap medium.
        let dir = temp_dir("migrasi");
        for (body, expected) in [
            (r#"{"tier":"medium"}"#, "low"),
            (r#"{"tier":"quality"}"#, "low"),
            (r#"{"tier":"u2netp"}"#, "low"),
            (r#"{"tier":"medium","tier_version":2}"#, "medium"),
            (r#"{"tier":"high"}"#, "high"),
            (r#"{"tier":"ngawur"}"#, "low"),
        ] {
            std::fs::write(dir.join("vision.json"), body).unwrap();
            assert_eq!(load_prefs(&dir).tier, expected, "{body}");
        }
        // Simpan ulang menulis tier_version 2.
        let mut prefs = load_prefs(&dir);
        prefs.tier = "medium".to_string();
        save_prefs(&dir, &prefs).unwrap();
        assert_eq!(load_prefs(&dir).tier, "medium");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_onnx_valid_dan_rename_palsu_ditolak() {
        let signature = parse_onnx(&minimal_onnx()).unwrap();
        assert_eq!(signature.ir_version, 8);
        assert_eq!(signature.nodes, 1);
        assert_eq!(signature.inputs[0].name, "input");
        assert_eq!(
            signature.inputs[0].shape,
            vec![Some(1), Some(3), Some(4), Some(4)]
        );
        assert_eq!(
            signature.outputs[0].shape,
            vec![Some(1), Some(1), Some(4), Some(4)]
        );
        // Rename palsu: exe (MZ), zip (PK), script python, teks acak.
        let mut exe = b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00ffff".to_vec();
        exe.resize(512, 0);
        assert!(parse_onnx(&exe).is_err(), "exe rename harus ditolak");
        let mut zip = b"PK\x03\x04\x14\x00\x00\x00\x08\x00".to_vec();
        zip.resize(256, 7);
        assert!(parse_onnx(&zip).is_err(), "zip rename harus ditolak");
        let py = b"#!/usr/bin/env python3\nprint('halo dunia ini bukan model onnx sama sekali')\n";
        assert!(parse_onnx(py).is_err(), "py rename harus ditolak");
        assert!(parse_onnx(&[0xff; 64]).is_err());
        assert!(parse_onnx(b"pendek").is_err());
        // Terpotong di tengah graph juga ditolak.
        let valid = minimal_onnx();
        assert!(parse_onnx(&valid[..valid.len() / 2]).is_err());
    }

    #[test]
    fn dwyr_flow_konfirmasi_dan_register() {
        let dir = temp_dir("dwyr");
        let config = dir.join("config");
        let models = dir.join("data").join("models");
        std::fs::create_dir_all(&config).unwrap();
        // File rename palsu .onnx ditolak walau konfirmasi ada.
        let fake = dir.join("jahat.onnx");
        std::fs::write(
            &fake,
            b"MZ bukan model, ini exe yang di-rename jadi onnx....",
        )
        .unwrap();
        let err = register_custom(&config, &models, "segmenter", &fake, true).unwrap_err();
        assert!(err.to_string().contains("not a valid ONNX"), "{err}");
        // Ekstensi bukan .onnx ditolak.
        let exe = dir.join("model.exe");
        std::fs::write(&exe, minimal_onnx()).unwrap();
        assert!(register_custom(&config, &models, "segmenter", &exe, true).is_err());
        // Valid tapi tanpa konfirmasi eksplisit: ditolak DWYOR.
        let good = dir.join("punyaku.onnx");
        std::fs::write(&good, minimal_onnx()).unwrap();
        let err = register_custom(&config, &models, "segmenter", &good, false).unwrap_err();
        assert!(err.to_string().contains("explicit confirmation"), "{err}");
        assert_eq!(load_prefs(&config).tier, "low");
        // Dengan konfirmasi: tersalin ke data/models/custom, hash
        // tercatat, tier jadi custom, signature + warning info ada.
        let result = register_custom(&config, &models, "segmenter", &good, true).unwrap();
        assert_eq!(result["ok"], true);
        assert!(result["warning"].as_str().unwrap().len() > 10);
        let prefs = load_prefs(&config);
        assert_eq!(prefs.tier, "custom");
        let custom = prefs.custom_segmenter.clone().unwrap();
        assert_eq!(custom.sha256.len(), 64);
        assert!(custom_dir(&models).join(&custom.file).is_file());
        // Kembali ke bawaan selalu bisa (tidak terkunci), lalu custom lagi.
        select(&config, Some("medium"), None).unwrap();
        assert_eq!(load_prefs(&config).tier, "medium");
        select(&config, Some("custom"), None).unwrap();
        // Hapus kustom: file hilang, pilihan balik low (default).
        let deleted = delete("custom-segmenter", &config, &models).unwrap();
        assert_eq!(deleted["removed"], true);
        assert_eq!(load_prefs(&config).tier, "low");
        assert!(!custom_dir(&models).join(&custom.file).exists());
        // Pilih custom tanpa file terdaftar: error jelas.
        assert!(select(&config, Some("custom"), None).is_err());
        assert!(select(&config, Some("ngawur"), None).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_hash_atomic_dan_delete() {
        // Server lokal sekali-jalan pola test transcribe.
        let dir = temp_dir("download");
        let models = dir.join("models");
        let content = minimal_onnx();
        let sha: &'static str = Box::leak(crate::project::sha256_hex(&content).into_boxed_str());
        let model = VisionModel {
            id: "low",
            kind: "segmenter",
            tier: "low",
            title: "test",
            file: "test-model.onnx",
            url: "https://example.invalid/test-model.onnx",
            size_bytes: content.len() as u64,
            sha256: sha,
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = content.clone();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        let url = format!("http://{addr}/test-model.onnx");
        let result = download_from(&url, &model, &models, None, None).unwrap();
        assert_eq!(result["model"], "low");
        server.join().unwrap();
        let dest = vision_dir(&models).join("test-model.onnx");
        assert_eq!(std::fs::read(&dest).unwrap(), content);
        assert!(!vision_dir(&models).join("test-model.onnx.part").exists());
        // Hash salah: file dibuang, error menyebut SHA-256.
        let bad = VisionModel {
            sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            file: "bad-model.onnx",
            ..model
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = content.clone();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        let err = download_from(
            &format!("http://{addr}/bad.onnx"),
            &bad,
            &models,
            None,
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("SHA-256"), "{err}");
        server.join().unwrap();
        assert!(!vision_dir(&models).join("bad-model.onnx").exists());
        // Delete model belum terpasang: removed false, bukan error.
        let config = dir.join("config");
        std::fs::create_dir_all(&config).unwrap();
        let deleted = delete("high", &config, &models).unwrap();
        assert_eq!(deleted["removed"], false);
        assert!(delete("ngawur", &config, &models).is_err());
        assert!(download("ngawur", &models, None, None).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Spike wave 5 di luar repo (model + fixture tidak masuk repo):
    /// benchmark ms/frame tiap tier + YuNet, sweep threshold, IoU antar
    /// tier, mask contoh PGM. Jalankan:
    /// CLIEPP_SPIKE_DIR=<folder model> CLIEPP_SPIKE_RGB=<rgb mentah>
    /// CLIEPP_SPIKE_W=512 CLIEPP_SPIKE_H=512 CLIEPP_SPIKE_OUT=<folder>
    /// cargo test spike_vision -- --ignored --nocapture
    #[test]
    #[ignore]
    fn spike_vision_models() {
        let dir = PathBuf::from(std::env::var("CLIEPP_SPIKE_DIR").unwrap());
        let rgb = std::fs::read(std::env::var("CLIEPP_SPIKE_RGB").unwrap()).unwrap();
        let width: usize = std::env::var("CLIEPP_SPIKE_W").unwrap().parse().unwrap();
        let height: usize = std::env::var("CLIEPP_SPIKE_H").unwrap().parse().unwrap();
        let out = PathBuf::from(std::env::var("CLIEPP_SPIKE_OUT").unwrap());
        std::fs::create_dir_all(&out).unwrap();
        assert_eq!(rgb.len(), width * height * 3);
        let rss = || -> u64 {
            std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|text| {
                    text.lines()
                        .find(|line| line.starts_with("VmRSS:"))
                        .and_then(|line| line.split_whitespace().nth(1))
                        .and_then(|value| value.parse().ok())
                })
                .unwrap_or(0)
        };
        println!("RSS awal {} KB", rss());
        // YuNet: sweep threshold + benchmark.
        let yunet = dir.join("yunet.onnx");
        for threshold in [0.3f32, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95] {
            let boxes = crate::face::detect_faces(&rgb, width, height, &yunet, threshold).unwrap();
            println!(
                "yunet threshold {threshold}: {} wajah {:?}",
                boxes.len(),
                boxes
                    .iter()
                    .map(|b| format!(
                        "({:.0},{:.0},{:.0}x{:.0},s={:.3})",
                        b.x, b.y, b.w, b.h, b.score
                    ))
                    .collect::<Vec<_>>()
            );
        }
        let bench = |label: &str, runs: usize, mut work: Box<dyn FnMut() -> usize>| {
            work(); // warmup session + allocator
            let started = std::time::Instant::now();
            let mut total = 0usize;
            for _ in 0..runs {
                total += work();
            }
            let ms = started.elapsed().as_secs_f64() * 1000.0 / runs as f64;
            println!("bench {label}: {ms:.2} ms/frame ({runs} run, checksum {total})");
            ms
        };
        let rgb_yunet = rgb.clone();
        let yunet_bench = yunet.clone();
        bench(
            "yunet",
            30,
            Box::new(move || {
                crate::face::detect_faces(&rgb_yunet, width, height, &yunet_bench, 0.7)
                    .unwrap()
                    .len()
            }),
        );
        // Segmenter tiga tier: benchmark + mask + IoU berpasangan.
        let mut masks: Vec<(&str, Vec<f32>)> = Vec::new();
        for (label, kind, file, runs) in [
            (
                "low-pp-humanseg",
                SegmenterKind::PpHumanSeg,
                "pp-humanseg.onnx",
                20,
            ),
            (
                "medium-modnet320",
                SegmenterKind::ModNetMedium,
                "modnet.onnx",
                20,
            ),
            (
                "high-modnet512",
                SegmenterKind::ModNetHigh,
                "modnet.onnx",
                10,
            ),
        ] {
            let path = dir.join(file);
            let mask = segment(&rgb, width, height, kind, &path, None).unwrap();
            let covered = mask.iter().filter(|v| **v > 0.5).count();
            println!(
                "mask {label}: cakupan>0.5 {:.1}% mean {:.3}",
                covered as f64 * 100.0 / mask.len() as f64,
                mask.iter().sum::<f32>() / mask.len() as f32
            );
            let mut pgm = format!("P5\n{width} {height}\n255\n").into_bytes();
            pgm.extend(mask.iter().map(|v| (v * 255.0) as u8));
            std::fs::write(out.join(format!("mask-{label}.pgm")), pgm).unwrap();
            let rgb_bench = rgb.clone();
            bench(
                label,
                runs,
                Box::new(move || {
                    segment(&rgb_bench, width, height, kind, &path, None)
                        .unwrap()
                        .iter()
                        .filter(|v| **v > 0.5)
                        .count()
                }),
            );
            masks.push((label, mask));
            println!("RSS sesudah {label}: {} KB", rss());
        }
        for i in 0..masks.len() {
            for j in i + 1..masks.len() {
                let (mut inter, mut union) = (0usize, 0usize);
                for (a, b) in masks[i].1.iter().zip(&masks[j].1) {
                    let (a, b) = (*a > 0.5, *b > 0.5);
                    inter += usize::from(a && b);
                    union += usize::from(a || b);
                }
                println!(
                    "IoU {} vs {}: {:.3}",
                    masks[i].0,
                    masks[j].0,
                    inter as f64 / union.max(1) as f64
                );
            }
        }
        // RSS plateau: 30 inferensi lagi tier medium.
        let path = dir.join("modnet.onnx");
        for run in 0..30 {
            segment(
                &rgb,
                width,
                height,
                SegmenterKind::ModNetMedium,
                &path,
                None,
            )
            .unwrap();
            if run % 10 == 9 {
                println!("RSS plateau run {}: {} KB", run + 1, rss());
            }
        }
        release_session();
        crate::face::release_detector();
        println!("RSS sesudah release: {} KB", rss());
    }

    #[test]
    fn resize_dan_crop_rect() {
        let rgb = vec![255u8, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        let resized = resize_rgb(&rgb, 2, 2, 4, 4);
        assert_eq!(resized.len(), 48);
        assert!(resized.iter().all(|v| (0.0..=255.0).contains(v)));
        let mask = resize_mask(&[0.0, 1.0, 1.0, 0.0], 2, 2, 8, 8);
        assert_eq!(mask.len(), 64);
        assert!(mask.iter().all(|v| (0.0..=1.0).contains(v)));
        assert_eq!(modnet_size(720, 1280, 512), (512, 896));
        assert_eq!(modnet_size(720, 1280, 320), (320, 576));
        assert_eq!(modnet_size(1280, 720, 512), (896, 512));
        assert!(crop_rect(Some(&json!({"x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5}))).is_ok());
        assert!(crop_rect(Some(&json!({"x": 0.9, "y": 0.1, "w": 0.5, "h": 0.5}))).is_err());
        assert!(crop_rect(Some(&json!({"x": 0.1}))).is_err());
        assert_eq!(
            crop_pixels(1000, 500, &json!({"x": 0.25, "y": 0, "w": 0.5, "h": 1})).unwrap(),
            (250, 0, 500, 500)
        );
    }
}
