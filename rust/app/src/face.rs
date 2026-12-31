//! Padanan `clipx/face.py` wave 5 (ADR-005/022): deteksi wajah YuNet
//! ONNX via `ort` menggantikan BlazeFace MediaPipe, logika lama
//! dipertahankan persis: sampling ffmpeg 6fps lebar 480, interpolasi +
//! median + smoothing alpha 0.35 + keyframe 0.5 dtk, `layout_faces`
//! maks 4 box dari 5 frame, `track_box` ROI + skor jarak/ukuran/ZNCC +
//! fallback template matching NCC.
//!
//! YuNet (OpenCV Zoo, MIT): input dinamis BGR 0..255 kelipatan 32,
//! output 12 tensor stride 8/16/32, decode hand-roll dari
//! `face_detect.cpp` resmi: score = sqrt(clamp(cls)*clamp(obj)),
//! cx=(c+bbox0)*s, cy=(r+bbox1)*s, w=exp(bbox2)*s, h=exp(bbox3)*s,
//! lalu NMS IoU 0.3. Sisi panjang input diturunkan ke maks 320 supaya
//! wajah besar/dekat tetap <= ~300px (rentang latih YuNet) — tiling
//! persegi BlazeFace lama tidak perlu lagi karena input dinamis.
//! Threshold skor TIDAK sebanding 0.5 BlazeFace; angka di bawah hasil
//! sweep fixture wave 5 (lihat HANDOFF), bukan tebakan.
//!
//! Model kustom face (DWYOR ADR-022) diasumsikan YuNet-style; output
//! lain = error teknis jelas + tawaran bawaan, tanpa crash.
//!
//! Memory (ADR-016): tepat satu session detector di-cache (bounded),
//! `release_detector` melepasnya; frame sampling satu per satu,
//! pre-frame track_box maks 600 frame kecil (batas asli).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::background;
use crate::config::{self, Error, Result};
use crate::media::{self, VideoInfo};

pub const SAMPLE_FPS: f64 = 6.0;
pub const SAMPLE_WIDTH: usize = 480;
pub const KEYFRAME_STEP: f64 = 0.5;
pub const MAX_TERMS: usize = 80;
/// Threshold skor YuNet hasil sweep fixture wave 5: wajah asli
/// skor 0,868-0,870 (1 wajah 512x512, 2 wajah 1024x512), threshold
/// 0,3-0,85 hasil sama, 0,9 nol wajah. Dipilih 0,6 untuk margin
/// wajah kecil/sebagian tanpa mendekati nol (HANDOFF wave 5).
pub const SCORE_THRESHOLD: f32 = 0.6;
pub const NMS_IOU: f32 = 0.3;
const TOP_K: usize = 5000;
/// Sisi panjang maks input YuNet (wajah besar tetap dalam rentang).
const MAX_INPUT_SIDE: usize = 320;

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

fn check_cancel(cancel: Option<&AtomicBool>, message: &str) -> Result<()> {
    if cancelled(cancel) {
        return Err(Error::Runtime(message.to_string()));
    }
    Ok(())
}

/// Padanan `_even` asli: round setengah-genap Python, genap, min 2.
pub fn even(value: f64) -> i64 {
    let number = value.round_ties_even() as i64;
    (2).max(number - number.rem_euclid(2))
}

fn py_round(value: f64) -> i64 {
    value.round_ties_even() as i64
}

// ---------------------------------------------------------------- Detector

#[derive(Debug, Clone, Copy)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
}

struct CachedDetector {
    path: PathBuf,
    session: ort::session::Session,
}

fn detector_cache() -> &'static Mutex<Option<CachedDetector>> {
    static CACHE: OnceLock<Mutex<Option<CachedDetector>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Padanan `release_detector` asli: lepas session YuNet (ADR-016).
pub fn release_detector() {
    if let Ok(mut cache) = detector_cache().lock() {
        *cache = None;
    }
}

fn with_detector<T>(
    path: &Path,
    work: impl FnOnce(&mut ort::session::Session) -> Result<T>,
) -> Result<T> {
    let mut cache = detector_cache().lock().unwrap_or_else(|e| e.into_inner());
    if cache.as_ref().is_none_or(|cached| cached.path != path) {
        *cache = None;
        *cache = Some(CachedDetector {
            path: path.to_path_buf(),
            session: background::load_session(path)?,
        });
    }
    work(&mut cache.as_mut().unwrap().session)
}

/// Decode YuNet murni (testable tanpa model): per stride tensor
/// cls/obj/bbox `[A,1]/[A,1]/[A,4]`, A=(H/s)*(W/s) row-major.
/// Koordinat hasil dalam piksel input (belum diskala balik).
/// Tensor YuNet satu stride: (stride, cls, obj, bbox).
pub type YunetStride<'a> = (usize, &'a [f32], &'a [f32], &'a [f32]);

pub fn decode_yunet(
    strides: &[YunetStride],
    input_w: usize,
    input_h: usize,
    threshold: f32,
) -> Vec<FaceBox> {
    let mut candidates: Vec<FaceBox> = Vec::new();
    for (stride, cls, obj, bbox) in strides {
        let cols = input_w / stride;
        let rows = input_h / stride;
        let count = cols * rows;
        if cls.len() < count || obj.len() < count || bbox.len() < count * 4 {
            continue;
        }
        for index in 0..count {
            let score = (cls[index].clamp(0.0, 1.0) * obj[index].clamp(0.0, 1.0)).sqrt();
            if score < threshold || !score.is_finite() {
                continue;
            }
            let (row, col) = (index / cols, index % cols);
            let s = *stride as f32;
            let cx = (col as f32 + bbox[index * 4]) * s;
            let cy = (row as f32 + bbox[index * 4 + 1]) * s;
            let w = bbox[index * 4 + 2].exp() * s;
            let h = bbox[index * 4 + 3].exp() * s;
            if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
                continue;
            }
            candidates.push(FaceBox {
                x: cx - w / 2.0,
                y: cy - h / 2.0,
                w,
                h,
                score,
            });
        }
    }
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    candidates.truncate(TOP_K);
    nms(candidates, NMS_IOU)
}

/// NMS IoU hand-roll: skor tertinggi menang, tumpang tindih > ambang
/// dibuang (OpenCV YuNet NMS 0.3).
pub fn nms(mut boxes: Vec<FaceBox>, iou_threshold: f32) -> Vec<FaceBox> {
    boxes.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut kept: Vec<FaceBox> = Vec::new();
    for candidate in boxes {
        let suppressed = kept.iter().any(|old| {
            let x0 = candidate.x.max(old.x);
            let y0 = candidate.y.max(old.y);
            let x1 = (candidate.x + candidate.w).min(old.x + old.w);
            let y1 = (candidate.y + candidate.h).min(old.y + old.h);
            let intersection = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
            let union = candidate.w * candidate.h + old.w * old.h - intersection;
            union > 0.0 && intersection / union > iou_threshold
        });
        if !suppressed {
            kept.push(candidate);
        }
    }
    kept
}

/// Deteksi wajah satu frame RGB: downscale sisi panjang ke maks 320,
/// pad kanan/bawah kelipatan 32, pack BGR 0..255, inferensi, decode +
/// NMS, skala box balik ke piksel frame asli.
pub fn detect_faces(
    rgb: &[u8],
    width: usize,
    height: usize,
    model_path: &Path,
    threshold: f32,
) -> Result<Vec<FaceBox>> {
    if width == 0 || height == 0 || rgb.len() < width * height * 3 {
        return Err(Error::value("face frame is empty"));
    }
    let scale = (MAX_INPUT_SIDE as f32 / width.max(height) as f32).min(1.0);
    let scaled_w = ((width as f32 * scale).round() as usize).max(32);
    let scaled_h = ((height as f32 * scale).round() as usize).max(32);
    let scaled = if scaled_w == width && scaled_h == height {
        rgb[..width * height * 3].to_vec()
    } else {
        background::resize_rgb_u8(rgb, width, height, scaled_w, scaled_h)
    };
    let input_w = scaled_w.div_ceil(32) * 32;
    let input_h = scaled_h.div_ceil(32) * 32;
    // NCHW BGR mentah 0..255; area pad nol.
    let mut tensor = vec![0f32; 3 * input_w * input_h];
    for y in 0..scaled_h {
        for x in 0..scaled_w {
            let src = (y * scaled_w + x) * 3;
            let dst = y * input_w + x;
            tensor[dst] = scaled[src + 2] as f32; // B
            tensor[input_w * input_h + dst] = scaled[src + 1] as f32; // G
            tensor[2 * input_w * input_h + dst] = scaled[src] as f32; // R
        }
    }
    let outputs = with_detector(model_path, |session| {
        background::run_f32(session, [1, 3, input_h, input_w], tensor, model_path)
    })?;
    let find = |name: &str| {
        outputs
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, _, data)| data.as_slice())
    };
    let mut strides: Vec<YunetStride> = Vec::new();
    for stride in [8usize, 16, 32] {
        match (
            find(&format!("cls_{stride}")),
            find(&format!("obj_{stride}")),
            find(&format!("bbox_{stride}")),
        ) {
            (Some(cls), Some(obj), Some(bbox)) => strides.push((stride, cls, obj, bbox)),
            _ => {
                return Err(Error::Runtime(format!(
                    "{}: output is not YuNet-style (missing cls/obj/bbox stride {stride}); use the built-in YuNet model instead",
                    config::path_str(model_path)
                )))
            }
        }
    }
    let back_x = width as f32 / scaled_w as f32;
    let back_y = height as f32 / scaled_h as f32;
    Ok(decode_yunet(&strides, input_w, input_h, threshold)
        .into_iter()
        .map(|b| FaceBox {
            x: b.x * back_x,
            y: b.y * back_y,
            w: b.w * back_x,
            h: b.h * back_y,
            score: b.score,
        })
        .collect())
}

// ---------------------------------------------------------------- Logika lama

/// Padanan `_interpolate` asli.
pub fn interpolate(samples: &[Option<f64>], duration: f64, step: f64) -> Vec<(f64, f64)> {
    let known: Vec<(f64, f64)> = samples
        .iter()
        .enumerate()
        .filter_map(|(index, value)| value.map(|v| (index as f64 / SAMPLE_FPS, v)))
        .collect();
    if known.is_empty() {
        return Vec::new();
    }
    let mut points = Vec::new();
    let mut t = 0.0;
    let mut index = 0usize;
    while t <= duration {
        while index + 1 < known.len() && known[index + 1].0 <= t {
            index += 1;
        }
        if index + 1 < known.len() {
            let (t0, v0) = known[index];
            let (t1, v1) = known[index + 1];
            let ratio = if t1 <= t0 {
                0.0
            } else {
                ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
            };
            points.push((t, v0 + (v1 - v0) * ratio));
        } else {
            points.push((t, known[known.len() - 1].1));
        }
        t += step;
    }
    points
}

/// Padanan `_median` asli (window 5).
pub fn median(values: &[f64], window: usize) -> Vec<f64> {
    let radius = window / 2;
    (0..values.len())
        .map(|index| {
            let start = index.saturating_sub(radius);
            let end = (index + radius + 1).min(values.len());
            let mut chunk: Vec<f64> = values[start..end].to_vec();
            chunk.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            chunk[chunk.len() / 2]
        })
        .collect()
}

/// Padanan `_smooth` asli: median lalu EMA alpha 0.35.
pub fn smooth(points: &[(f64, f64)], alpha: f64) -> Vec<(f64, f64)> {
    if points.is_empty() {
        return Vec::new();
    }
    let ys = median(&points.iter().map(|p| p.1).collect::<Vec<_>>(), 5);
    let mut current = ys[0];
    points
        .iter()
        .zip(ys)
        .map(|((t, _), value)| {
            current += alpha * (value - current);
            (*t, current)
        })
        .collect()
}

/// Padanan `_compress` asli.
pub fn compress(keyframes: &[(f64, f64)], threshold: f64) -> Vec<(f64, f64)> {
    if keyframes.is_empty() {
        return Vec::new();
    }
    let mut kept = vec![keyframes[0]];
    for (t, value) in &keyframes[1..] {
        if (value - kept[kept.len() - 1].1).abs() >= threshold {
            kept.push((*t, *value));
        }
    }
    if kept[kept.len() - 1].0 != keyframes[keyframes.len() - 1].0 {
        kept.push(keyframes[keyframes.len() - 1]);
    }
    kept
}

/// Padanan `path_expression` asli (format angka Python persis).
pub fn path_expression(keyframes: &[(f64, f64)], max_x: f64) -> String {
    if keyframes.is_empty() {
        return format!("{:.1}", max_x / 2.0);
    }
    let base = keyframes[0].1;
    let mut terms = Vec::new();
    for pair in keyframes.windows(2) {
        let (t0, x0) = pair[0];
        let (t1, x1) = pair[1];
        let span = t1 - t0;
        if span <= 0.0 {
            continue;
        }
        let slope = (x1 - x0) / span;
        if slope.abs() < 0.001 {
            continue;
        }
        terms.push(format!("({slope:.3})*clip(t-{t0:.2},0,{span:.2})"));
    }
    let mut expression = format!("{base:.1}");
    if !terms.is_empty() {
        expression += "+";
        expression += &terms.join("+");
    }
    format!("clip({expression},0,{max_x:.0})")
}

/// Padanan `bounded_path_expression` asli.
pub fn bounded_path_expression(points: &[(f64, f64)], max_x: f64) -> String {
    let mut threshold = 1.0;
    let mut kept = compress(points, threshold);
    while kept.len() > MAX_TERMS {
        threshold *= 1.5;
        kept = compress(points, threshold);
    }
    path_expression(&kept, max_x)
}

fn ffmpeg() -> Result<PathBuf> {
    config::ffmpeg()
}

fn os_args(parts: &[String]) -> Vec<std::ffi::OsString> {
    parts.iter().map(std::ffi::OsString::from).collect()
}

/// Padanan `_samples` asli: ffmpeg 6fps lebar 480 rgb24, centre-x box
/// terbesar per frame (YuNet satu inferensi/frame, tanpa tile).
fn samples(
    video: &Path,
    start: f64,
    duration: f64,
    height: usize,
    model_path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Option<f64>>> {
    check_cancel(cancel, "cancelled")?;
    let mut args = vec![ffmpeg()?.into_os_string()];
    args.extend(os_args(&[
        "-v".into(),
        "error".into(),
        "-ss".into(),
        format!("{start:.3}"),
        "-i".into(),
    ]));
    args.push(config::resolve_path(video).into_os_string());
    args.extend(os_args(&[
        "-t".into(),
        format!("{duration:.3}"),
        "-an".into(),
        "-vf".into(),
        format!("fps={SAMPLE_FPS},scale={SAMPLE_WIDTH}:{height}"),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgb24".into(),
        "-".into(),
    ]));
    let mut process = media::child_process(&args, cancel)?;
    let mut stdout = process
        .stdout
        .take()
        .ok_or_else(|| Error::Runtime("face sampling ffmpeg failed".to_string()))?;
    if let Some(mut stderr) = process.stderr.take() {
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = stderr.read_to_end(&mut sink);
        });
    }
    let frame_bytes = SAMPLE_WIDTH * height * 3;
    let mut frame = vec![0u8; frame_bytes];
    let mut centres: Vec<Option<f64>> = Vec::new();
    let mut failure: Option<Error> = None;
    loop {
        if let Err(error) = check_cancel(cancel, "cancelled") {
            failure = Some(error);
            break;
        }
        let mut read = 0;
        while read < frame_bytes {
            match stdout.read(&mut frame[read..]) {
                Ok(0) => break,
                Ok(n) => read += n,
                Err(e) => {
                    failure = Some(Error::Runtime(format!("face sampling failed: {e}")));
                    break;
                }
            }
        }
        if failure.is_some() || read < frame_bytes {
            break;
        }
        match detect_faces(&frame, SAMPLE_WIDTH, height, model_path, SCORE_THRESHOLD) {
            Ok(boxes) => {
                let centre = boxes
                    .iter()
                    .max_by(|a, b| {
                        (a.w * a.h)
                            .partial_cmp(&(b.w * b.h))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|best| (best.x as f64 + best.w as f64 / 2.0) / SAMPLE_WIDTH as f64);
                centres.push(centre);
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    drop(stdout);
    if failure.is_some() {
        let _ = process.kill();
    }
    let status = process.wait();
    if let Some(error) = failure {
        return Err(error);
    }
    check_cancel(cancel, "cancelled")?;
    match status {
        Ok(status) if status.success() => Ok(centres),
        Ok(status) => Err(Error::Runtime(format!(
            "face sampling ffmpeg exited with {}",
            status.code().unwrap_or(-1)
        ))),
        Err(e) => Err(Error::Runtime(format!("face sampling ffmpeg failed: {e}"))),
    }
}

/// Padanan `track` asli: keyframe centre-x ternormalisasi.
pub fn track(
    video: &Path,
    info: &VideoInfo,
    start: f64,
    duration: f64,
    model_path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<[f64; 2]>> {
    let height = even(SAMPLE_WIDTH as f64 * info.height as f64 / info.width as f64) as usize;
    let centres = samples(video, start, duration, height, model_path, cancel)?;
    let points = interpolate(&centres, duration, KEYFRAME_STEP);
    if points.is_empty() {
        return Ok(Vec::new());
    }
    let smoothed = smooth(&points, 0.35);
    let mut threshold = 6.0 / info.width as f64;
    let mut keyframes = compress(&smoothed, threshold);
    while keyframes.len() > MAX_TERMS {
        threshold *= 1.5;
        keyframes = compress(&smoothed, threshold);
    }
    Ok(keyframes
        .into_iter()
        .map(|(t, value)| [t, value.clamp(0.0, 1.0)])
        .collect())
}

/// Padanan `layout_faces` asli: 5 frame, gabung box tumpang tindih,
/// maks 4 terbesar, perluasan crop sama persis. Timeout 20 dtk bawaan.
#[allow(clippy::too_many_arguments)]
pub fn layout_faces(
    video: &Path,
    width: i64,
    height: i64,
    start: f64,
    end: f64,
    model_path: &Path,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Value>> {
    let deadline = Instant::now() + timeout;
    let scale = 480.0 / width.max(height) as f64;
    let scaled_w = even(width as f64 * scale) as usize;
    let scaled_h = even(height as f64 * scale) as usize;
    let mut boxes: Vec<[f64; 4]> = Vec::new();
    for index in 0..5 {
        check_cancel(cancel, "face sampling cancelled")?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Runtime("face sampling timed out".to_string()));
        }
        let at = start + (end - start) * (index as f64 + 0.5) / 5.0;
        let mut args = vec![ffmpeg()?.into_os_string()];
        args.extend(os_args(&[
            "-v".into(),
            "error".into(),
            "-nostdin".into(),
            "-ss".into(),
            at.to_string(),
            "-i".into(),
        ]));
        args.push(config::resolve_path(video).into_os_string());
        args.extend(os_args(&[
            "-frames:v".into(),
            "1".into(),
            "-vf".into(),
            format!("scale={scaled_w}:{scaled_h}"),
            "-f".into(),
            "rawvideo".into(),
            "-pix_fmt".into(),
            "rgb24".into(),
            "pipe:1".into(),
        ]));
        let frame = run_capture(&args, remaining, cancel)?;
        if frame.len() != scaled_w * scaled_h * 3 {
            continue;
        }
        check_cancel(cancel, "face sampling cancelled")?;
        if Instant::now() >= deadline {
            return Err(Error::Runtime("face sampling timed out".to_string()));
        }
        for detected in detect_faces(&frame, scaled_w, scaled_h, model_path, SCORE_THRESHOLD)? {
            let left = (detected.x as f64 / scaled_w as f64).max(0.0);
            let top = (detected.y as f64 / scaled_h as f64).max(0.0);
            let right = ((detected.x + detected.w) as f64 / scaled_w as f64).min(1.0);
            let bottom = ((detected.y + detected.h) as f64 / scaled_h as f64).min(1.0);
            if right <= left || bottom <= top {
                continue;
            }
            let candidate = [left, top, right, bottom];
            let mut merged = false;
            for old in boxes.iter_mut() {
                let intersection = (right.min(old[2]) - left.max(old[0])).max(0.0)
                    * (bottom.min(old[3]) - top.max(old[1])).max(0.0);
                let area =
                    ((right - left) * (bottom - top)).min((old[2] - old[0]) * (old[3] - old[1]));
                if intersection > 0.35 * area {
                    *old = [
                        left.min(old[0]),
                        top.min(old[1]),
                        right.max(old[2]),
                        bottom.max(old[3]),
                    ];
                    merged = true;
                    break;
                }
            }
            if !merged && boxes.len() < 20 {
                boxes.push(candidate);
            }
        }
    }
    if Instant::now() >= deadline {
        return Err(Error::Runtime("face sampling timed out".to_string()));
    }
    boxes.sort_by(|a, b| {
        ((b[2] - b[0]) * (b[3] - b[1]))
            .partial_cmp(&((a[2] - a[0]) * (a[3] - a[1])))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    boxes.truncate(4);
    let mut faces: Vec<Value> = boxes
        .into_iter()
        .map(|[left, top, right, bottom]| {
            let bw = (right - left).max(0.05);
            let bh = (bottom - top).max(0.05);
            let x = (left - bw * 0.6).clamp(0.0, 0.95);
            let y = (top - bh * 0.35).clamp(0.0, 0.95);
            let right = (right + bw * 0.6).clamp(x + 0.05, 1.0);
            let bottom = (bottom + bh * 1.5).clamp(y + 0.05, 1.0);
            json!({"x": x, "y": y, "w": right - x, "h": bottom - y})
        })
        .collect();
    faces.sort_by(|a, b| {
        a["x"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&b["x"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(faces)
}

fn run_capture(
    args: &[std::ffi::OsString],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u8>> {
    let mut process = media::child_process(args, cancel)?;
    let mut stdout = process
        .stdout
        .take()
        .ok_or_else(|| Error::Runtime("face sampling ffmpeg failed".to_string()))?;
    if let Some(mut stderr) = process.stderr.take() {
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = stderr.read_to_end(&mut sink);
        });
    }
    let reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        buffer
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match process.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancelled(cancel) {
                    let _ = process.kill();
                    let _ = process.wait();
                    return Err(Error::Runtime("face sampling cancelled".to_string()));
                }
                if Instant::now() >= deadline {
                    let _ = process.kill();
                    let _ = process.wait();
                    return Err(Error::Runtime("face sampling timed out".to_string()));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(Error::Runtime(format!("face sampling ffmpeg failed: {e}"))),
        }
    };
    let buffer = reader.join().unwrap_or_default();
    if !status.success() {
        return Err(Error::Runtime("face sampling ffmpeg failed".to_string()));
    }
    Ok(buffer)
}

// ---------------------------------------------------------------- track_box

#[derive(Clone)]
struct Frame {
    rgb: Vec<u8>,
    width: usize,
    height: usize,
}

/// Padanan `_extract_patch` asli: patch 16x16x3 f32 + std.
fn extract_patch(
    frame: &Frame,
    cx: f64,
    cy: f64,
    pw: f64,
    ph: f64,
    side: usize,
) -> (Vec<f32>, f64) {
    let (w, h) = (frame.width as f64, frame.height as f64);
    let pw = pw.clamp(4.0, w);
    let ph = ph.clamp(4.0, h);
    let sx = (cx - pw / 2.0).clamp(0.0, w - pw);
    let sy = (cy - ph / 2.0).clamp(0.0, h - ph);
    let mut patch = vec![0f32; side * side * 3];
    for y in 0..side {
        let yy = py_round(sy + (y as f64 + 0.5) * (ph / side as f64))
            .clamp(0, frame.height as i64 - 1) as usize;
        for x in 0..side {
            let xx = py_round(sx + (x as f64 + 0.5) * (pw / side as f64))
                .clamp(0, frame.width as i64 - 1) as usize;
            let src = (yy * frame.width + xx) * 3;
            let dst = (y * side + x) * 3;
            for c in 0..3 {
                patch[dst + c] = frame.rgb[src + c] as f32;
            }
        }
    }
    let mean = patch.iter().sum::<f32>() as f64 / patch.len() as f64;
    let variance = patch
        .iter()
        .map(|v| (*v as f64 - mean).powi(2))
        .sum::<f64>()
        / patch.len() as f64;
    (patch, variance.sqrt())
}

/// Padanan `_patch_zncc` asli.
fn patch_zncc(a: &[f32], b: &[f32]) -> f64 {
    let mean_a = a.iter().sum::<f32>() as f64 / a.len() as f64;
    let mean_b = b.iter().sum::<f32>() as f64 / b.len() as f64;
    let mut dot = 0.0;
    let mut norm_a = 0.0;
    let mut norm_b = 0.0;
    for (x, y) in a.iter().zip(b) {
        let (da, db) = (*x as f64 - mean_a, *y as f64 - mean_b);
        dot += da * db;
        norm_a += da * da;
        norm_b += db * db;
    }
    let denom = (norm_a * norm_b).sqrt();
    if denom < 1e-5 {
        0.0
    } else {
        dot / denom
    }
}

/// Padanan `_search_template_ncc` asli: grid ROI tersampel, skor ZNCC
/// dikurangi penalti jarak, coarse stride lalu refine lokal.
#[allow(clippy::too_many_arguments)]
fn search_template_ncc(
    frame: &Frame,
    template: &[f32],
    cx: f64,
    cy: f64,
    pw: f64,
    ph: f64,
    radius: f64,
) -> (f64, f64, f64) {
    let side = 16usize;
    let (w, h) = (frame.width as f64, frame.height as f64);
    let pw = pw.clamp(4.0, w);
    let ph = ph.clamp(4.0, h);
    let (dx_step, dy_step) = (pw / side as f64, ph / side as f64);
    let sx0 = (cx - radius - pw / 2.0).max(0.0);
    let sy0 = (cy - radius - ph / 2.0).max(0.0);
    let sx1 = (cx + radius + pw / 2.0).min(w);
    let sy1 = (cy + radius + ph / 2.0).min(h);
    let rw = side.max(((sx1 - sx0) / dx_step).ceil() as usize);
    let rh = side.max(((sy1 - sy0) / dy_step).ceil() as usize);
    // ROI tersampel sama langkah template (bounded: frame <= 480).
    let mut roi = vec![0f32; rw * rh * 3];
    for y in 0..rh {
        let yy =
            py_round(sy0 + (y as f64 + 0.5) * dy_step).clamp(0, frame.height as i64 - 1) as usize;
        for x in 0..rw {
            let xx = py_round(sx0 + (x as f64 + 0.5) * dx_step).clamp(0, frame.width as i64 - 1)
                as usize;
            let src = (yy * frame.width + xx) * 3;
            let dst = (y * rw + x) * 3;
            for c in 0..3 {
                roi[dst + c] = frame.rgb[src + c] as f32;
            }
        }
    }
    if rh < side || rw < side {
        return (cx, cy, 0.0);
    }
    let mean = template.iter().sum::<f32>() as f64 / template.len() as f64;
    let dt: Vec<f64> = template.iter().map(|v| *v as f64 - mean).collect();
    let t_norm = dt.iter().map(|v| v * v).sum::<f64>().sqrt();
    if t_norm < 1e-5 {
        return (cx, cy, 0.0);
    }
    let (ny, nx) = (rh - side + 1, rw - side + 1);
    let n_pix = (side * side * 3) as f64;
    let inv_r2 = 1.0 / (radius * radius).max(1.0);
    let eval = |gy0: usize, gy1: usize, gx0: usize, gx1: usize, stride: usize| {
        let mut best = (gy0, gx0, f64::NEG_INFINITY, 0.0f64);
        let mut gy = gy0;
        while gy < gy1 {
            let mut gx = gx0;
            while gx < gx1 {
                let (mut dot, mut s1, mut s2) = (0.0, 0.0, 0.0);
                for ty in 0..side {
                    for tx in 0..side {
                        for c in 0..3 {
                            let value = roi[((gy + ty) * rw + gx + tx) * 3 + c] as f64;
                            dot += value * dt[(ty * side + tx) * 3 + c];
                            s1 += value;
                            s2 += value * value;
                        }
                    }
                }
                let var = (s2 - s1 * s1 / n_pix).max(1e-5);
                let zncc = dot / (t_norm * var.sqrt());
                let cy_grid = sy0 + gy as f64 * dy_step + ph / 2.0;
                let cx_grid = sx0 + gx as f64 * dx_step + pw / 2.0;
                let dist2 = (cy_grid - cy).powi(2) + (cx_grid - cx).powi(2);
                let score = zncc - 0.08 * (dist2 * inv_r2);
                if score > best.2 {
                    best = (gy, gx, score, zncc);
                }
                gx += stride;
            }
            gy += stride;
        }
        best
    };
    let coarse = if ny.max(nx) > 120 {
        3
    } else if ny.max(nx) > 20 {
        2
    } else {
        1
    };
    let (mut by, mut bx, _, mut best_z) = eval(0, ny, 0, nx, coarse);
    if coarse > 1 {
        let refined = eval(
            by.saturating_sub(coarse),
            (by + coarse + 1).min(ny),
            bx.saturating_sub(coarse),
            (bx + coarse + 1).min(nx),
            1,
        );
        by = refined.0;
        bx = refined.1;
        best_z = refined.3;
    }
    (
        (sx0 + bx as f64 * dx_step + pw / 2.0).clamp(0.0, w),
        (sy0 + by as f64 * dy_step + ph / 2.0).clamp(0.0, h),
        best_z,
    )
}

/// Padanan `_detect_in_roi` asli: deteksi di ROI persegi sekitar target,
/// hasil (cx, cy, w, h) piksel frame.
fn detect_in_roi(
    frame: &Frame,
    cx: f64,
    cy: f64,
    win_side: usize,
    model_path: &Path,
) -> Result<Vec<(f64, f64, f64, f64)>> {
    let side = win_side.clamp(16, frame.width.min(frame.height));
    let x0 = py_round(cx - side as f64 / 2.0).clamp(0, (frame.width - side) as i64) as usize;
    let y0 = py_round(cy - side as f64 / 2.0).clamp(0, (frame.height - side) as i64) as usize;
    let mut tile = vec![0u8; side * side * 3];
    for y in 0..side {
        let src = ((y0 + y) * frame.width + x0) * 3;
        tile[y * side * 3..(y + 1) * side * 3].copy_from_slice(&frame.rgb[src..src + side * 3]);
    }
    Ok(
        detect_faces(&tile, side, side, model_path, SCORE_THRESHOLD)?
            .into_iter()
            .filter(|b| b.w > 0.0 && b.h > 0.0)
            .map(|b| {
                (
                    x0 as f64 + b.x as f64 + b.w as f64 / 2.0,
                    y0 as f64 + b.y as f64 + b.h as f64 / 2.0,
                    b.w as f64,
                    b.h as f64,
                )
            })
            .collect(),
    )
}

/// Kandidat wajah terbaik track_box: (skor, fx, fy, fw, fh, corr, patch).
type BestCandidate = (f64, f64, f64, f64, f64, f64, Option<Vec<f32>>);

#[derive(Clone)]
struct TrackState {
    mode: &'static str, // pending | face | template
    cur_x: f64,
    cur_y: f64,
    vx: f64,
    vy: f64,
    tfw: f64,
    tfh: f64,
    off_x: f64,
    off_y: f64,
    anchor_tpl: Vec<f32>,
    live_tpl: Vec<f32>,
    blended_tpl: Vec<f32>,
    anchor_std: f64,
}

impl TrackState {
    fn pending() -> Self {
        TrackState {
            mode: "pending",
            cur_x: 0.0,
            cur_y: 0.0,
            vx: 0.0,
            vy: 0.0,
            tfw: 0.0,
            tfh: 0.0,
            off_x: 0.0,
            off_y: 0.0,
            anchor_tpl: Vec::new(),
            live_tpl: Vec::new(),
            blended_tpl: Vec::new(),
            anchor_std: 0.0,
        }
    }
}

/// Padanan `track_box` asli: kunci target box yang ditandai di frame
/// referensi, ikuti per frame (maju + mundur dari referensi), hasil
/// keyframe box ternormalisasi median-smoothed.
#[allow(clippy::too_many_arguments)]
pub fn track_box(
    video: &Path,
    width: i64,
    height: i64,
    start: f64,
    end: f64,
    box_: &Value,
    model_path: &Path,
    cancel: Option<&AtomicBool>,
    timeout: Duration,
    ref_time: Option<f64>,
    fallback_template: bool,
) -> Result<Vec<Value>> {
    let deadline = Instant::now() + timeout;
    let fps = (5.0f64).min(599.0 / (end - start).max(0.001));
    let scale = (1.0f64).min(480.0 / width.max(height).max(1) as f64);
    let dw = even(width as f64 * scale) as usize;
    let dh = even(height as f64 * scale) as usize;
    let (box_x, box_y, box_w, box_h) = (
        box_["x"].as_f64().unwrap_or(0.0),
        box_["y"].as_f64().unwrap_or(0.0),
        box_["w"].as_f64().unwrap_or(0.0),
        box_["h"].as_f64().unwrap_or(0.0),
    );
    let (bx, by) = (box_x * dw as f64, box_y * dh as f64);
    let bw = (box_w * dw as f64).max(8.0);
    let bh = (box_h * dh as f64).max(8.0);
    let (bcx, bcy) = (bx + bw / 2.0, by + bh / 2.0);
    let ref_idx = match ref_time {
        None => 0,
        Some(t) => py_round(t.max(0.0) * fps).clamp(0, 599) as usize,
    };
    let vf = if dw as i64 == width && dh as i64 == height {
        format!("fps={fps}")
    } else {
        format!("fps={fps},scale={dw}:{dh}")
    };
    let check_limits = |cancel: Option<&AtomicBool>| -> Result<()> {
        check_cancel(cancel, "tracking cancelled")?;
        if Instant::now() >= deadline {
            return Err(Error::Runtime("tracking timed out".to_string()));
        }
        Ok(())
    };
    let init_lock = |frame: &Frame| -> Result<TrackState> {
        let win_side = ((bw.max(bh) * 1.6) as usize).max((dw.min(dh) as f64 * 0.35) as usize);
        let candidates = detect_in_roi(frame, bcx, bcy, win_side, model_path)?;
        let inside: Vec<_> = candidates
            .into_iter()
            .filter(|c| {
                bx - 0.15 * bw <= c.0
                    && c.0 <= bx + 1.15 * bw
                    && by - 0.15 * bh <= c.1
                    && c.1 <= by + 1.15 * bh
            })
            .collect();
        if let Some((fx, fy, fw, fh)) = inside.into_iter().min_by(|a, b| {
            let key = |c: &(f64, f64, f64, f64)| {
                ((c.0 - bcx) / bw.max(1.0)).hypot((c.1 - bcy) / bh.max(1.0))
            };
            key(a)
                .partial_cmp(&key(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        }) {
            let (tfw, tfh) = (fw.max(8.0), fh.max(8.0));
            let (tpl, std) = extract_patch(frame, fx, fy, tfw, tfh, 16);
            return Ok(TrackState {
                mode: "face",
                cur_x: fx,
                cur_y: fy,
                vx: 0.0,
                vy: 0.0,
                tfw,
                tfh,
                off_x: bcx - fx,
                off_y: bcy - fy,
                anchor_tpl: tpl.clone(),
                live_tpl: tpl.clone(),
                blended_tpl: tpl,
                anchor_std: std,
            });
        }
        if fallback_template {
            let (tfw, tfh) = ((bw * 0.65).max(12.0), (bh * 0.65).max(12.0));
            let (tpl, std) = extract_patch(frame, bcx, bcy, tfw, tfh, 16);
            if std >= 3.5 {
                return Ok(TrackState {
                    mode: "template",
                    cur_x: bcx,
                    cur_y: bcy,
                    vx: 0.0,
                    vy: 0.0,
                    tfw,
                    tfh,
                    off_x: 0.0,
                    off_y: 0.0,
                    anchor_tpl: tpl.clone(),
                    live_tpl: tpl.clone(),
                    blended_tpl: tpl,
                    anchor_std: std,
                });
            }
        }
        Ok(TrackState::pending())
    };
    let step = |frame: &Frame, state: &mut TrackState| -> Result<Option<(f64, f64)>> {
        if state.mode == "pending" {
            let fresh = init_lock(frame)?;
            if fresh.mode == "pending" {
                return Ok(None);
            }
            *state = fresh;
            return Ok(Some((state.cur_x + state.off_x, state.cur_y + state.off_y)));
        }
        let px = (state.cur_x + 0.3 * state.vx).clamp(0.0, dw as f64 - 1.0);
        let py = (state.cur_y + 0.3 * state.vy).clamp(0.0, dh as f64 - 1.0);
        let ref_span = state.tfw.max(state.tfh).max(bw.min(bh) * 0.4).max(16.0);
        let mut matched = false;
        if state.mode == "face" {
            let win_side =
                ((dw.min(dh) as f64 * 0.35).max((dw.min(dh) as f64).min(ref_span * 3.5))) as usize;
            let candidates = detect_in_roi(frame, px, py, win_side, model_path)?;
            let mut best: Option<BestCandidate> = None;
            for (fx, fy, fw, fh) in candidates {
                let dist = (fx - px).hypot(fy - py) / ref_span.max(1.0);
                if dist > 1.6 {
                    continue;
                }
                let size_ratio = (fw / state.tfw.max(1.0)).max(state.tfw / fw.max(1.0));
                if size_ratio > 2.2 {
                    continue;
                }
                let (cand_patch, corr) = if state.anchor_std >= 3.5 {
                    let (patch, _) = extract_patch(frame, fx, fy, fw, fh, 16);
                    let corr = patch_zncc(&patch, &state.blended_tpl);
                    if corr < 0.20 {
                        continue;
                    }
                    (Some(patch), corr)
                } else {
                    (None, 0.5)
                };
                let score = corr * 0.55
                    - dist * 0.35
                    - (fw.max(1.0) / state.tfw.max(1.0)).ln().abs() * 0.15;
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, fx, fy, fw, fh, corr, cand_patch));
                }
            }
            if let Some((_, fx, fy, fw, fh, corr, cand_patch)) = best {
                state.vx = fx - state.cur_x;
                state.vy = fy - state.cur_y;
                state.cur_x = fx;
                state.cur_y = fy;
                state.tfw = 0.85 * state.tfw + 0.15 * fw;
                state.tfh = 0.85 * state.tfh + 0.15 * fh;
                if let Some(patch) = cand_patch {
                    if corr >= 0.65 {
                        for (live, value) in state.live_tpl.iter_mut().zip(&patch) {
                            *live = 0.92 * *live + 0.08 * value;
                        }
                        for (blended, (anchor, live)) in state
                            .blended_tpl
                            .iter_mut()
                            .zip(state.anchor_tpl.iter().zip(&state.live_tpl))
                        {
                            *blended = 0.65 * anchor + 0.35 * live;
                        }
                    }
                }
                matched = true;
            }
        }
        if !matched && fallback_template && state.anchor_std >= 3.5 {
            let radius = (24.0f64).max((dw.max(dh) as f64 * 0.30).min(ref_span * 1.4));
            let (nx, ny, zncc) = search_template_ncc(
                frame,
                &state.blended_tpl,
                px,
                py,
                state.tfw,
                state.tfh,
                radius,
            );
            if zncc >= 0.45 {
                state.vx = nx - state.cur_x;
                state.vy = ny - state.cur_y;
                state.cur_x = nx;
                state.cur_y = ny;
                if zncc >= 0.72 {
                    let (patch, _) = extract_patch(frame, nx, ny, state.tfw, state.tfh, 16);
                    for (live, value) in state.live_tpl.iter_mut().zip(&patch) {
                        *live = 0.92 * *live + 0.08 * value;
                    }
                    for (blended, (anchor, live)) in state
                        .blended_tpl
                        .iter_mut()
                        .zip(state.anchor_tpl.iter().zip(&state.live_tpl))
                    {
                        *blended = 0.65 * anchor + 0.35 * live;
                    }
                }
                matched = true;
            }
        }
        if !matched {
            state.vx *= 0.3;
            state.vy *= 0.3;
        }
        Ok(Some((state.cur_x + state.off_x, state.cur_y + state.off_y)))
    };

    let mut args = vec![ffmpeg()?.into_os_string()];
    args.extend(os_args(&[
        "-v".into(),
        "error".into(),
        "-nostdin".into(),
        "-ss".into(),
        start.to_string(),
        "-i".into(),
    ]));
    args.push(video.as_os_str().to_os_string());
    args.extend(os_args(&[
        "-t".into(),
        (end - start).to_string(),
        "-vf".into(),
        vf,
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgb24".into(),
        "pipe:1".into(),
    ]));
    let mut process = media::child_process(&args, cancel)?;
    let mut stdout = process
        .stdout
        .take()
        .ok_or_else(|| Error::Runtime("tracking decode failed".to_string()))?;
    if let Some(mut stderr) = process.stderr.take() {
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = stderr.read_to_end(&mut sink);
        });
    }
    let frame_bytes = dw * dh * 3;
    let mut centers: Vec<Option<(f64, f64)>> = Vec::new();
    let mut pre_frames: Vec<Frame> = Vec::new();
    let mut anchor: Option<TrackState> = None;
    let mut fwd_state: Option<TrackState> = None;
    let mut count = 0usize;
    let mut failure: Option<Error> = None;
    while count < 600 {
        if let Err(error) = check_limits(cancel) {
            failure = Some(error);
            break;
        }
        let mut data = vec![0u8; frame_bytes];
        let mut read = 0;
        while read < frame_bytes {
            match stdout.read(&mut data[read..]) {
                Ok(0) => break,
                Ok(n) => read += n,
                Err(e) => {
                    failure = Some(Error::Runtime(format!("tracking decode failed: {e}")));
                    break;
                }
            }
        }
        if failure.is_some() || read == 0 {
            break;
        }
        if read != frame_bytes {
            failure = Some(Error::Runtime("incomplete tracking frame".to_string()));
            break;
        }
        let frame = Frame {
            rgb: data,
            width: dw,
            height: dh,
        };
        let outcome = (|| -> Result<()> {
            if count < ref_idx {
                pre_frames.push(frame);
            } else if count == ref_idx {
                let locked = init_lock(&frame)?;
                centers = vec![None; pre_frames.len() + 1];
                if locked.mode != "pending" {
                    centers[ref_idx] =
                        Some((locked.cur_x + locked.off_x, locked.cur_y + locked.off_y));
                }
                if !pre_frames.is_empty() {
                    let mut bwd = locked.clone();
                    for back_i in (0..pre_frames.len()).rev() {
                        check_limits(cancel)?;
                        centers[back_i] = step(&pre_frames[back_i], &mut bwd)?;
                    }
                    pre_frames.clear();
                }
                fwd_state = Some(locked.clone());
                anchor = Some(locked);
            } else {
                let state = fwd_state.as_mut().unwrap();
                let point = step(&frame, state)?;
                centers.push(point);
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            failure = Some(error);
            break;
        }
        count += 1;
    }
    drop(stdout);
    if failure.is_some() {
        let _ = process.kill();
    }
    let status = process.wait();
    if let Some(error) = failure {
        return Err(error);
    }
    match status {
        Ok(status) if status.success() => {}
        _ => {
            check_cancel(cancel, "tracking cancelled")?;
            return Err(Error::Runtime("tracking decode failed".to_string()));
        }
    }
    check_limits(cancel)?;
    if count == 0 {
        return Ok(Vec::new());
    }
    if anchor.is_none() && !pre_frames.is_empty() {
        let locked = init_lock(pre_frames.last().unwrap())?;
        centers = vec![None; pre_frames.len()];
        if locked.mode != "pending" {
            let last = centers.len() - 1;
            centers[last] = Some((locked.cur_x + locked.off_x, locked.cur_y + locked.off_y));
        }
        let mut bwd = locked;
        for back_i in (0..pre_frames.len().saturating_sub(1)).rev() {
            centers[back_i] = step(&pre_frames[back_i], &mut bwd)?;
        }
        pre_frames.clear();
    }
    let valid: Vec<(f64, f64)> = centers.iter().filter_map(|p| *p).collect();
    if valid.is_empty() {
        return Ok(Vec::new());
    }
    let fill = valid[0];
    let norm_x: Vec<f64> = centers
        .iter()
        .map(|p| p.map_or(fill.0, |p| p.0) / dw as f64)
        .collect();
    let norm_y: Vec<f64> = centers
        .iter()
        .map(|p| p.map_or(fill.1, |p| p.1) / dh as f64)
        .collect();
    let xs = median(&norm_x, 5);
    let ys = median(&norm_y, 5);
    Ok(xs
        .into_iter()
        .zip(ys)
        .enumerate()
        .map(|(i, (mx, my))| {
            json!({
                "t": i as f64 / fps,
                "x": (mx - box_w / 2.0).clamp(0.0, 1.0 - box_w),
                "y": (my - box_h / 2.0).clamp(0.0, 1.0 - box_h),
                "w": box_w,
                "h": box_h,
            })
        })
        .collect())
}

// ---------------------------------------------------------------- Crop keyframe

/// `repr(float)` Python untuk ekspresi ffmpeg (1.0 -> "1.0").
pub fn py_repr_f64(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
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

/// Padanan `crop_size` asli.
pub fn crop_size(info: &VideoInfo, out_w: i64, out_h: i64, zoom: f64) -> Result<(i64, i64)> {
    if !zoom.is_finite() || !(1.0..=4.0).contains(&zoom) {
        return Err(Error::value("crop zoom needs 1..4"));
    }
    let scale = (out_w as f64 / info.width as f64).max(out_h as f64 / info.height as f64) * zoom;
    Ok((
        (info.width as f64 * scale / 2.0).ceil() as i64 * 2,
        (info.height as f64 * scale / 2.0).ceil() as i64 * 2,
    ))
}

/// Padanan `crop_keyframes` asli: validasi [t,x] / [t,x,y,scale],
/// dedup t terakhir menang, urut t.
pub fn crop_keyframes(keyframes: Option<&Value>) -> Result<Vec<Vec<f64>>> {
    let empty = Vec::new();
    let list = match keyframes {
        None | Some(Value::Null) => &empty,
        Some(Value::Array(list)) => list,
        _ => {
            return Err(Error::value(format!(
                "crop allows at most {MAX_TERMS} keyframes"
            )))
        }
    };
    if list.len() > MAX_TERMS {
        return Err(Error::value(format!(
            "crop allows at most {MAX_TERMS} keyframes"
        )));
    }
    let mut points: Vec<Vec<f64>> = Vec::new();
    for key in list {
        let Some(items) = key.as_array() else {
            return Err(Error::value("crop keyframes need [t,x] or [t,x,y,scale]"));
        };
        if !matches!(items.len(), 2 | 4) {
            return Err(Error::value("crop keyframes need [t,x] or [t,x,y,scale]"));
        }
        let mut values = Vec::new();
        for item in items {
            match item.as_f64().filter(|v| v.is_finite()) {
                Some(value) if item.is_number() => values.push(value),
                _ => return Err(Error::value("crop keyframes need finite numbers")),
            }
        }
        let (t, x) = (values[0], values[1]);
        if t < 0.0
            || !(0.0..=1.0).contains(&x)
            || (values.len() == 4
                && (!(0.0..=1.0).contains(&values[2]) || !(1.0..=4.0).contains(&values[3])))
        {
            return Err(Error::value(
                "crop keyframes need t >= 0, x/y 0..1 and scale 1..4",
            ));
        }
        points.retain(|p| p[0] != t);
        points.push(values);
    }
    points.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    Ok(points)
}

fn expanded_keyframes(keyframes: Option<&Value>, y: f64, zoom: f64) -> Result<Vec<[f64; 4]>> {
    Ok(crop_keyframes(keyframes)?
        .into_iter()
        .map(|key| {
            if key.len() == 4 {
                [key[0], key[1], key[2], key[3]]
            } else {
                [key[0], key[1], y, zoom]
            }
        })
        .collect())
}

/// Padanan `crop_at` asli.
pub fn crop_at(keyframes: Option<&Value>, t: f64, y: f64, zoom: f64) -> Result<[f64; 3]> {
    let points = expanded_keyframes(keyframes, y, zoom)?;
    if points.is_empty() {
        return Ok([0.5, y, zoom]);
    }
    if t <= points[0][0] {
        return Ok([points[0][1], points[0][2], points[0][3]]);
    }
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b[0] {
            let f = (t - a[0]) / (b[0] - a[0]);
            return Ok([
                a[1] + (b[1] - a[1]) * f,
                a[2] + (b[2] - a[2]) * f,
                a[3] + (b[3] - a[3]) * f,
            ]);
        }
    }
    let last = points[points.len() - 1];
    Ok([last[1], last[2], last[3]])
}

/// Padanan `crop_value_expression` asli (axis 1=x, 2=y, 3=scale).
pub fn crop_value_expression(
    keyframes: Option<&Value>,
    axis: usize,
    y: f64,
    zoom: f64,
) -> Result<String> {
    let points = expanded_keyframes(keyframes, y, zoom)?;
    if points.is_empty() {
        return Ok(py_repr_f64([0.5, y, zoom][axis - 1]));
    }
    let mut terms = vec![py_repr_f64(points[0][axis])];
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a[axis] != b[axis] {
            terms.push(format!(
                "({})*clip((t-{})/{},0,1)",
                py_repr_f64(b[axis] - a[axis]),
                py_repr_f64(a[0]),
                py_repr_f64(b[0] - a[0])
            ));
        }
    }
    Ok(terms.join("+"))
}

/// Padanan `keyframe_expression` asli.
pub fn keyframe_expression(
    keyframes: Option<&Value>,
    info: &VideoInfo,
    out_w: i64,
    out_h: i64,
    zoom: f64,
) -> Result<Option<String>> {
    let keys = crop_keyframes(keyframes)?;
    let keys_value = json!(keys);
    if keys.iter().any(|key| key.len() == 4) {
        let base = (out_w as f64 / info.width as f64).max(out_h as f64 / info.height as f64);
        let width = format!(
            "ceil({}*({})/2)*2",
            py_repr_f64(info.width as f64 * base),
            crop_value_expression(Some(&keys_value), 3, 0.5, zoom)?
        );
        let x = crop_value_expression(Some(&keys_value), 1, 0.5, zoom)?;
        return Ok(Some(format!(
            "floor(clip(({x})*({width})-{}/2,0,({width})-{})/2)*2",
            out_w / 2,
            out_w
        )));
    }
    let (output_width, _) = crop_size(info, out_w, out_h, zoom)?;
    let max_x = output_width - out_w;
    if max_x <= 0 || keys.is_empty() {
        return Ok(None);
    }
    if keys.len() == 1 {
        let value = keys[0][1] * output_width as f64 - out_w as f64 / 2.0;
        if value == (value * 10.0).round_ties_even() / 10.0 {
            return Ok(Some(path_expression(&[(keys[0][0], value)], max_x as f64)));
        }
    }
    Ok(Some(format!(
        "clip(({})*{output_width}-{}/2,0,{max_x})",
        crop_value_expression(Some(&keys_value), 1, 0.5, 1.0)?,
        out_w / 2
    )))
}

/// Padanan `crop_expression` asli.
pub fn crop_expression(
    video: &Path,
    info: &VideoInfo,
    start: f64,
    duration: f64,
    model_path: &Path,
    out_w: i64,
    out_h: i64,
) -> Result<Option<String>> {
    if info.width as f64 / info.height as f64 <= out_w as f64 / out_h as f64 {
        return Ok(None);
    }
    let keys = track(video, info, start, duration, model_path, None)?;
    keyframe_expression(Some(&json!(keys)), info, out_w, out_h, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_yunet_dan_nms() {
        // Input 64x64, stride 8: grid 8x8. Satu wajah kuat di (row2,col3),
        // satu duplikat tumpang tindih, satu lemah di bawah threshold.
        let count = 64;
        let mut cls = vec![0.0f32; count];
        let mut obj = vec![0.0f32; count];
        let mut bbox = vec![0.0f32; count * 4];
        let set = |cls: &mut Vec<f32>,
                   obj: &mut Vec<f32>,
                   bbox: &mut Vec<f32>,
                   row: usize,
                   col: usize,
                   score: f32,
                   dx: f32,
                   dy: f32,
                   w: f32,
                   h: f32| {
            let i = row * 8 + col;
            cls[i] = score;
            obj[i] = score;
            bbox[i * 4] = dx;
            bbox[i * 4 + 1] = dy;
            bbox[i * 4 + 2] = (w / 8.0).ln();
            bbox[i * 4 + 3] = (h / 8.0).ln();
        };
        set(
            &mut cls, &mut obj, &mut bbox, 2, 3, 0.95, 0.5, 0.5, 32.0, 32.0,
        );
        set(
            &mut cls, &mut obj, &mut bbox, 2, 4, 0.90, -0.5, 0.5, 32.0, 32.0,
        );
        set(
            &mut cls, &mut obj, &mut bbox, 6, 6, 0.50, 0.5, 0.5, 16.0, 16.0,
        );
        let boxes = decode_yunet(&[(8, &cls, &obj, &bbox)], 64, 64, 0.7);
        assert_eq!(boxes.len(), 1, "duplikat ke-NMS, lemah ke-threshold");
        // cx=(3+0.5)*8=28, cy=(2+0.5)*8=20, w=h=32.
        assert!((boxes[0].x - 12.0).abs() < 0.01);
        assert!((boxes[0].y - 4.0).abs() < 0.01);
        assert!((boxes[0].w - 32.0).abs() < 0.01);
        assert!((boxes[0].score - 0.95).abs() < 0.001);
        // Threshold sweep: 0.5 memasukkan wajah lemah.
        let boxes = decode_yunet(&[(8, &cls, &obj, &bbox)], 64, 64, 0.5);
        assert_eq!(boxes.len(), 2);
    }

    #[test]
    fn logika_smoothing_dan_ekspresi() {
        let samples = vec![Some(0.2), None, Some(0.8), Some(0.8)];
        let points = interpolate(&samples, 1.0, 0.5);
        assert_eq!(points.len(), 3);
        assert!((points[1].1 - 0.8).abs() < 1e-9);
        assert_eq!(median(&[1.0, 100.0, 2.0, 3.0, 4.0], 5)[2], 3.0);
        let smoothed = smooth(
            &[(0.0, 0.0), (0.5, 0.0), (1.0, 1.0), (1.5, 1.0), (2.0, 1.0)],
            0.35,
        );
        assert!(smoothed[4].1 > smoothed[2].1 && smoothed[4].1 < 1.0);
        assert_eq!(path_expression(&[], 100.0), "50.0");
        assert_eq!(
            path_expression(&[(0.0, 10.0), (1.0, 30.0)], 100.0),
            "clip(10.0+(20.000)*clip(t-0.00,0,1.00),0,100)"
        );
        assert_eq!(even(481.0), 480);
        assert_eq!(even(1.0), 2);
        assert_eq!(py_repr_f64(1.0), "1.0");
        assert_eq!(py_repr_f64(0.5), "0.5");
    }

    #[test]
    fn crop_keyframes_validasi() {
        let keys = crop_keyframes(Some(&json!([[1.0, 0.5], [0.0, 0.25, 0.5, 2.0]]))).unwrap();
        assert_eq!(keys[0], vec![0.0, 0.25, 0.5, 2.0]);
        assert!(crop_keyframes(Some(&json!([[0.0, 1.5]]))).is_err());
        assert!(crop_keyframes(Some(&json!([[0.0, 0.5, 0.5, 9.0]]))).is_err());
        assert!(crop_keyframes(Some(&json!([[0.0]]))).is_err());
        assert_eq!(
            crop_at(Some(&json!([[0.0, 0.0], [2.0, 1.0]])), 1.0, 0.5, 1.0).unwrap(),
            [0.5, 0.5, 1.0]
        );
        assert_eq!(
            crop_value_expression(Some(&json!([[0.0, 0.25], [2.0, 0.75]])), 1, 0.5, 1.0).unwrap(),
            "0.25+(0.5)*clip((t-0.0)/2.0,0,1)"
        );
    }

    #[test]
    fn template_ncc_menemukan_geser() {
        // Frame 64x64 pola acak deterministik, template dari tengah,
        // frame kedua digeser +6x: search harus menemukan cx+6.
        let mut rgb = vec![0u8; 64 * 64 * 3];
        let mut seed = 12345u32;
        for byte in rgb.iter_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (seed >> 24) as u8;
        }
        let frame = Frame {
            rgb: rgb.clone(),
            width: 64,
            height: 64,
        };
        let (tpl, std) = extract_patch(&frame, 32.0, 32.0, 16.0, 16.0, 16);
        assert!(std > 3.5);
        assert!((patch_zncc(&tpl, &tpl) - 1.0).abs() < 1e-6);
        let mut shifted = vec![0u8; 64 * 64 * 3];
        for y in 0..64 {
            for x in 0..64 {
                let src_x = (x as i64 - 6).clamp(0, 63) as usize;
                let src = (y * 64 + src_x) * 3;
                let dst = (y * 64 + x) * 3;
                shifted[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
            }
        }
        let frame2 = Frame {
            rgb: shifted,
            width: 64,
            height: 64,
        };
        let (nx, ny, zncc) = search_template_ncc(&frame2, &tpl, 32.0, 32.0, 16.0, 16.0, 24.0);
        assert!((nx - 38.0).abs() <= 1.0, "nx={nx}");
        assert!((ny - 32.0).abs() <= 1.0, "ny={ny}");
        assert!(zncc > 0.9, "zncc={zncc}");
    }

    /// Differential lawan Python asli: fixture digenerate dari
    /// clipx/face.py (app-cases/face-differential.json).
    #[test]
    fn differential_python_fixtures() {
        let raw = include_str!("../../app-cases/face-differential.json");
        let data: Value = serde_json::from_str(raw).unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let mut checked = 0;
        for case in data["interpolate"].as_array().unwrap() {
            let samples: Vec<Option<f64>> = case["samples"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64())
                .collect();
            let got = interpolate(
                &samples,
                case["duration"].as_f64().unwrap(),
                case["step"].as_f64().unwrap(),
            );
            let expected = case["expected"].as_array().unwrap();
            assert_eq!(got.len(), expected.len(), "{}", case["name"]);
            for (point, want) in got.iter().zip(expected) {
                assert!(close(point.0, want[0].as_f64().unwrap()));
                assert!(close(point.1, want[1].as_f64().unwrap()));
                checked += 1;
            }
        }
        for case in data["smooth"].as_array().unwrap() {
            let points: Vec<(f64, f64)> = case["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                .collect();
            let got = smooth(&points, 0.35);
            for (point, want) in got.iter().zip(case["expected"].as_array().unwrap()) {
                assert!(
                    close(point.1, want[1].as_f64().unwrap()),
                    "{}",
                    case["name"]
                );
                checked += 1;
            }
        }
        for case in data["compress"].as_array().unwrap() {
            let points: Vec<(f64, f64)> = case["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                .collect();
            let got = compress(&points, case["threshold"].as_f64().unwrap());
            assert_eq!(got.len(), case["expected"].as_array().unwrap().len());
            checked += got.len();
        }
        for case in data["path_expression"].as_array().unwrap() {
            let points: Vec<(f64, f64)> = case["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                .collect();
            assert_eq!(
                path_expression(&points, case["max_x"].as_f64().unwrap()),
                case["expected"].as_str().unwrap(),
                "{}",
                case["name"]
            );
            checked += 1;
        }
        for case in data["crop"].as_array().unwrap() {
            let keys = &case["keyframes"];
            assert_eq!(
                crop_value_expression(Some(keys), 1, 0.5, 1.0).unwrap(),
                case["x_expression"].as_str().unwrap(),
                "{}",
                case["name"]
            );
            let at = crop_at(Some(keys), case["t"].as_f64().unwrap(), 0.5, 1.0).unwrap();
            for (got, want) in at.iter().zip(case["at"].as_array().unwrap()) {
                assert!(close(*got, want.as_f64().unwrap()));
            }
            checked += 1;
        }
        for case in data["zncc"].as_array().unwrap() {
            // Patch dibangun dari pola deterministik sama seperti generator.
            let frame = pattern_frame(case["seed"].as_u64().unwrap() as u32, 64, 64);
            let (tpl, std) = extract_patch(
                &frame,
                case["cx"].as_f64().unwrap(),
                case["cy"].as_f64().unwrap(),
                case["pw"].as_f64().unwrap(),
                case["ph"].as_f64().unwrap(),
                16,
            );
            assert!(
                (std - case["std"].as_f64().unwrap()).abs() < 1e-3,
                "{} std {std}",
                case["name"]
            );
            let (nx, ny, zncc) = search_template_ncc(
                &frame,
                &tpl,
                case["cx"].as_f64().unwrap(),
                case["cy"].as_f64().unwrap(),
                case["pw"].as_f64().unwrap(),
                case["ph"].as_f64().unwrap(),
                case["radius"].as_f64().unwrap(),
            );
            assert!(
                (nx - case["search"][0].as_f64().unwrap()).abs() <= 1.0,
                "{}",
                case["name"]
            );
            assert!(
                (ny - case["search"][1].as_f64().unwrap()).abs() <= 1.0,
                "{}",
                case["name"]
            );
            assert!(
                (zncc - case["search"][2].as_f64().unwrap()).abs() < 0.05,
                "{} zncc {zncc}",
                case["name"]
            );
            checked += 1;
        }
        assert!(checked >= 30, "differential terlalu sedikit: {checked}");
    }

    fn pattern_frame(seed: u32, width: usize, height: usize) -> Frame {
        let mut rgb = vec![0u8; width * height * 3];
        let mut state = seed;
        for byte in rgb.iter_mut() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (state >> 24) as u8;
        }
        Frame { rgb, width, height }
    }
}
