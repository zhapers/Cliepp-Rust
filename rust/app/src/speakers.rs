//! Padanan `clipx/speakers.py`: label manual dulu, pengelompokan suara
//! aproksimasi terbatas bila tidak ada label.
//!
//! Jalur voice numpy (FFT 512, band spektral, centroid/rolloff, pitch
//! autocorrelasi, k-means deterministik) diporting std-only f64;
//! audio didecode ffmpeg eksternal sama aslinya. `chunk_words` disalin
//! lokal dari `clipx/captions.py` (modul captions belum terport wave ini;
//! ganti impor saat captions.rs ada). Angka span mempertahankan tipe
//! JSON input (int tetap int) seperti Python.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};

use crate::config::{self, Error, Result};
use crate::media;

pub const MAX_SECONDS: i64 = 1800;
pub const MAX_SPEAKERS: i64 = 6;
pub const SEPARATION: f64 = 0.48;

fn num(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).unwrap_or(0.0)
}

/// `str(value)` Python untuk label/`i`/`start` yang masuk akal dari JSON.
fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                py_float_str(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => s.clone(),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(py_repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", py_repr(&Value::String(k.clone())), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn py_repr(value: &Value) -> String {
    match value {
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        other => py_str(other),
    }
}

/// `str(float)` Python: repr terpendek, selalu ada titik/`e`.
fn py_float_str(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    // Ambang notasi ilmiah repr Python: exp < -4 atau exp >= 16.
    let sci = format!("{value:e}");
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-4..16).contains(&exponent) {
        format!("{value:?}")
    } else {
        format!(
            "{mantissa}e{}{:02}",
            if exponent < 0 { "-" } else { "+" },
            exponent.abs()
        )
    }
}

/// argmin/argmax numpy: seri dimenangkan indeks pertama.
fn argmin_first(values: impl Iterator<Item = f64>) -> usize {
    let mut best = 0usize;
    let mut best_value = f64::INFINITY;
    for (i, value) in values.enumerate() {
        if value < best_value {
            best_value = value;
            best = i;
        }
    }
    best
}

fn argmax_first(values: impl Iterator<Item = f64>) -> usize {
    let mut best = 0usize;
    let mut best_value = f64::NEG_INFINITY;
    for (i, value) in values.enumerate() {
        if value > best_value {
            best_value = value;
            best = i;
        }
    }
    best
}

/// Kesetaraan `==` Python antar nilai JSON (1 == 1.0 == True).
fn py_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Null), None) | (None, Some(Value::Null)) => false,
        (Some(x), Some(y)) => {
            if x == y {
                return true;
            }
            let numeric = |v: &Value| -> Option<f64> {
                match v {
                    Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
                    Value::Number(_) => v.as_f64(),
                    _ => None,
                }
            };
            match (numeric(x), numeric(y)) {
                (Some(p), Some(q)) => p == q,
                _ => false,
            }
        }
        _ => false,
    }
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(_)) => value.and_then(Value::as_f64).is_some_and(|v| v != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
    }
}

/// `int(value)` Python untuk style max_words.
fn py_int(value: Option<&Value>, fallback: i64) -> i64 {
    match value {
        Some(Value::Bool(flag)) => i64::from(*flag),
        Some(Value::Number(_)) => value
            .and_then(Value::as_f64)
            .map(|v| v as i64)
            .unwrap_or(fallback),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(fallback),
        _ => fallback,
    }
}

/// Salinan `captions.chunk_words` (default max_gap .7, max_span 2.6).
fn chunk_words<'a>(
    words: &[&'a Value],
    max_words: i64,
    overrides: Option<&Value>,
) -> Vec<Vec<&'a Value>> {
    let mut chunks: Vec<Vec<&Value>> = Vec::new();
    let mut current: Vec<&Value> = Vec::new();
    let mut limit = max_words;
    for word in words {
        let key = word
            .get("i")
            .map(py_str)
            .unwrap_or_else(|| "None".to_string());
        let word_limit = overrides
            .and_then(|o| o.get(&key))
            .and_then(|entry| entry.get("max_words"))
            .map(|v| py_int(Some(v), max_words))
            .unwrap_or(max_words);
        if !current.is_empty() {
            let last = current[current.len() - 1];
            let gaps = num(word.get("s")) - num(last.get("e"));
            let span = num(word.get("e")) - num(current[0].get("s"));
            if word_limit != limit
                || current.len() as i64 >= limit
                || gaps > 0.7
                || span > 2.6
                || !py_eq(word.get("sp"), last.get("sp"))
                || truthy(word.get("br"))
                || !py_eq(word.get("run"), last.get("run"))
            {
                chunks.push(std::mem::take(&mut current));
            }
        }
        limit = word_limit;
        current.push(word);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Label kata: `w.get("speaker", w.get("sp"))` — kunci "speaker" yang
/// ada (walau null) tidak jatuh ke "sp".
fn label_of(word: &Value) -> Option<&Value> {
    match word.get("speaker") {
        Some(value) => {
            if value.is_null() {
                None
            } else {
                Some(value)
            }
        }
        None => word.get("sp").filter(|value| !value.is_null()),
    }
}

fn int_label(value: &Value) -> Option<i64> {
    // type(label) is int: bool dan float 1.0 bukan int.
    value.as_i64().filter(|v| (1..=MAX_SPEAKERS).contains(v))
}

/// max/min Python mempertahankan nilai (dan tipe) pemenang; seri = argumen
/// pertama.
fn py_max<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if num(Some(b)) > num(Some(a)) {
        b
    } else {
        a
    }
}
fn py_min<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if num(Some(b)) < num(Some(a)) {
        b
    } else {
        a
    }
}

type Span = (Value, Value, i64);

fn cancelled() -> Error {
    Error::Runtime("cancelled".to_string())
}

/// Padanan `speakers.detect(video, clip, words, style, cancel)`.
///
/// `video` None hanya sah untuk jalur label (Python meneruskan
/// `str(None)` ke ffmpeg di jalur voice; perilaku itu ditiru).
/// Cancel = `Error::Runtime("cancelled")` mengikuti `media::child_process`.
pub fn detect(
    video: Option<&Path>,
    clip: &Value,
    words: &[Value],
    style: Option<&Value>,
    cancel: Option<&AtomicBool>,
) -> Result<Value> {
    let start_value = clip.get("start").cloned().unwrap_or_else(|| json!(0));
    let end_value = clip.get("end").cloned().unwrap_or_else(|| json!(0));
    let (start, end) = (num(Some(&start_value)), num(Some(&end_value)));
    let words: Vec<&Value> = words
        .iter()
        .filter(|w| num(w.get("e")) > start && num(w.get("s")) < end)
        .collect();
    if words.len() > 5000 || end - start > MAX_SECONDS as f64 {
        return Err(Error::value(
            "Speaker split needs at most 5000 words and a 30 minute clip",
        ));
    }
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(cancelled());
    }
    let labels: Vec<Option<&Value>> = words.iter().map(|w| label_of(w)).collect();
    let (spans, method): (Vec<Span>, &str) = if labels.iter().any(Option::is_some) {
        let reserved: BTreeSet<i64> = labels
            .iter()
            .filter_map(|label| label.and_then(int_label))
            .collect();
        let mut names: HashMap<String, i64> = HashMap::new();
        let mut spans = Vec::new();
        let mut last = 1i64;
        for (word, label) in words.iter().zip(&labels) {
            if let Some(label) = label {
                if let Some(value) = int_label(label) {
                    last = value;
                } else {
                    let name = py_str(label);
                    if !names.contains_key(&name) {
                        let used: BTreeSet<i64> = names.values().copied().collect();
                        let free =
                            (1..=MAX_SPEAKERS).find(|v| !reserved.contains(v) && !used.contains(v));
                        match free {
                            Some(value) => {
                                names.insert(name.clone(), value);
                            }
                            None => {
                                return Err(Error::value(
                                    "Speaker split supports at most 6 speaker labels",
                                ))
                            }
                        }
                    }
                    last = names[&name];
                }
            }
            spans.push((
                py_max(&start_value, word.get("s").unwrap_or(&start_value)).clone(),
                py_min(&end_value, word.get("e").unwrap_or(&end_value)).clone(),
                last,
            ));
        }
        (spans, "labels")
    } else {
        let max_words = py_int(style.and_then(|s| s.get("max_words")), 3);
        let blocks = chunk_words(&words, max_words, style.and_then(|s| s.get("words")));
        if blocks.is_empty() {
            return Ok(json!({"speakers": [], "tracks_needed": [], "method": "voice"}));
        }
        let pcm = decode_pcm(video, &start_value, &end_value, start, end, cancel)?;
        let mut features: Vec<[f64; 11]> = Vec::new();
        let mut pitches: Vec<f64> = Vec::new();
        for block in &blocks {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(cancelled());
            }
            let a = start.max(num(block[0].get("s")));
            let b = end.min(num(block[block.len() - 1].get("e")));
            let from = (((a - start) * 16000.0) as i64).max(0) as usize;
            let to = (((b - start) * 16000.0) as i64).max(0) as usize;
            let audio: &[f32] = if from < pcm.len() {
                &pcm[from..to.min(pcm.len()).max(from)]
            } else {
                &[]
            };
            let (feature, hz) = block_feature(audio);
            features.push(feature);
            pitches.push(hz);
        }
        // Normalisasi fitur persis speakers.py.
        let voiced: Vec<f64> = features
            .iter()
            .map(|f| f[10])
            .filter(|hz| *hz > 0.0)
            .collect();
        let neutral_log_hz = if voiced.is_empty() {
            0.0
        } else {
            median(&voiced).ln()
        };
        for feature in &mut features {
            feature[10] = if feature[10] > 0.0 {
                feature[10].max(1.0).ln() * 3.5
            } else {
                neutral_log_hz * 3.5
            };
        }
        let rows = features.len();
        for col in 0..11 {
            let mean = features.iter().map(|f| f[col]).sum::<f64>() / rows as f64;
            for feature in &mut features {
                feature[col] -= mean;
            }
            let variance = features.iter().map(|f| f[col] * f[col]).sum::<f64>() / rows as f64;
            let scale = variance.sqrt().max(0.2);
            for feature in &mut features {
                feature[col] /= scale;
            }
        }
        let groups = cluster_voices(&features, &pitches, MAX_SPEAKERS as usize);
        let mut remap: HashMap<i64, i64> = HashMap::new();
        let mut spans = Vec::new();
        for (block, group) in blocks.iter().zip(&groups) {
            let next = remap.len() as i64 + 1;
            let speaker = *remap.entry(*group).or_insert(next);
            spans.push((
                py_max(&start_value, block[0].get("s").unwrap_or(&start_value)).clone(),
                py_min(
                    &end_value,
                    block[block.len() - 1].get("e").unwrap_or(&end_value),
                )
                .clone(),
                speaker,
            ));
        }
        (spans, "voice")
    };

    let mut merged: Vec<Span> = Vec::new();
    for (a, b, n) in spans {
        if num(Some(&b)) <= num(Some(&a)) {
            continue;
        }
        if merged.last().is_some_and(|last| last.2 == n) {
            let last = merged.last_mut().unwrap();
            last.1 = py_max(&last.1.clone(), &b).clone();
        } else {
            let a = match merged.last() {
                Some(last) => py_max(&a, &last.1.clone()).clone(),
                None => a,
            };
            if num(Some(&b)) > num(Some(&a)) {
                merged.push((a, b, n));
            }
        }
    }
    if merged.len() > 500 {
        return Err(Error::value(
            "Speaker split supports at most 500 speaker spans",
        ));
    }
    let tracks: Vec<i64> = merged
        .iter()
        .map(|span| span.2)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(json!({
        "speakers": merged.iter().map(|(a, b, n)| json!([a, b, n])).collect::<Vec<_>>(),
        "tracks_needed": tracks,
        "method": method,
    }))
}

fn decode_pcm(
    video: Option<&Path>,
    start_value: &Value,
    end_value: &Value,
    start: f64,
    end: f64,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<f32>> {
    let ffmpeg = config::ffmpeg()?;
    let duration = if start_value.is_i64() && end_value.is_i64() {
        (end_value.as_i64().unwrap() - start_value.as_i64().unwrap()).to_string()
    } else {
        py_float_str(end - start)
    };
    let video_arg: OsString = video
        .map(|p| p.as_os_str().to_os_string())
        .unwrap_or_else(|| OsString::from("None"));
    let args: Vec<OsString> = [
        ffmpeg.into_os_string(),
        "-v".into(),
        "error".into(),
        "-nostdin".into(),
        "-ss".into(),
        py_str(start_value).into(),
        "-t".into(),
        duration.into(),
        "-i".into(),
        video_arg,
        "-vn".into(),
        "-ac".into(),
        "1".into(),
        "-ar".into(),
        "16000".into(),
        "-f".into(),
        "f32le".into(),
        "pipe:1".into(),
    ]
    .into_iter()
    .collect();
    let mut child = media::child_process(&args, cancel)?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stderr_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    // Baca stdout di thread ini sambil poll cancel (pipe penuh tidak
    // deadlock karena stderr dibaca thread sebelah).
    let stdout_thread = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(pipe) = stdout_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(cancelled());
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => {
                return Err(Error::Runtime(format!(
                    "{}: {error}",
                    args[0].to_string_lossy()
                )))
            }
        }
    };
    let raw = stdout_thread.join().unwrap_or_default();
    let errors = stderr_thread.join().unwrap_or_default();
    if !status.success() {
        let text = String::from_utf8_lossy(&errors);
        let tail: String = text
            .chars()
            .skip(text.chars().count().saturating_sub(500))
            .collect();
        return Err(Error::value(format!("Cannot decode speaker audio: {tail}")));
    }
    Ok(raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect())
}

/// Fitur satu blok: 8 band log + log centroid + log rolloff + pitch Hz.
fn block_feature(audio: &[f32]) -> ([f64; 11], f64) {
    let count = (audio.len() / 160).clamp(1, 96);
    let max_offset = audio.len().saturating_sub(512) as f64;
    // np.linspace(0, max_offset, count, dtype=int)
    let offsets: Vec<usize> = if count == 1 {
        vec![0]
    } else {
        let step = max_offset / (count - 1) as f64;
        (0..count)
            .map(|i| {
                if i + 1 == count {
                    max_offset as usize
                } else {
                    (i as f64 * step) as usize
                }
            })
            .collect()
    };
    let hanning: Vec<f64> = (0..512)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / 511.0).cos())
        .collect();
    let mut spectrum = vec![vec![0.0f64; 257]; count];
    let mut pitch: Vec<f64> = Vec::new();
    for (row, &offset) in offsets.iter().enumerate() {
        let mut frame = [0.0f64; 512];
        for (i, slot) in frame.iter_mut().enumerate() {
            *slot = audio.get(offset + i).copied().unwrap_or(0.0) as f64;
        }
        let windowed: Vec<f64> = frame.iter().zip(&hanning).map(|(s, w)| s * w).collect();
        let power = rfft_power(&windowed);
        spectrum[row].copy_from_slice(&power);
        // Pitch autocorrelasi frame mentah (mean dibuang).
        let mean = frame.iter().sum::<f64>() / 512.0;
        let centered: Vec<f64> = frame.iter().map(|s| s - mean).collect();
        let energy = centered.iter().map(|s| s * s).sum::<f64>() / 512.0;
        if energy < 1e-6 {
            continue;
        }
        let corr0: f64 = centered.iter().map(|s| s * s).sum();
        let mut best_lag = 30usize;
        let mut best_corr = f64::NEG_INFINITY;
        for lag in 30..229 {
            let corr: f64 = (0..512 - lag)
                .map(|i| centered[i + lag] * centered[i])
                .sum();
            if corr > best_corr {
                best_corr = corr;
                best_lag = lag;
            }
        }
        if best_corr > 0.32 * corr0 {
            pitch.push(16000.0 / best_lag as f64);
        }
    }
    let bands_edges = [
        (2usize, 5usize),
        (5, 9),
        (9, 16),
        (16, 28),
        (28, 48),
        (48, 80),
        (80, 128),
        (128, 257),
    ];
    let mut feature = [0.0f64; 11];
    for (index, (lo, hi)) in bands_edges.iter().enumerate() {
        let mut total = 0.0;
        for row in &spectrum {
            total += row[*lo..*hi].iter().sum::<f64>();
        }
        let mean = total / (count * (hi - lo)) as f64;
        feature[index] = mean.ln_1p();
    }
    let spec_mean: Vec<f64> = (0..257)
        .map(|bin| spectrum.iter().map(|row| row[bin]).sum::<f64>() / count as f64 + 1e-12)
        .collect();
    let freq = |bin: usize| bin as f64 * 31.25; // rfftfreq(512, 1/16000)
    let centroid =
        (0..257).map(|bin| freq(bin) * spec_mean[bin]).sum::<f64>() / spec_mean.iter().sum::<f64>();
    let total: f64 = spec_mean.iter().sum();
    let mut cumulative = 0.0;
    let mut rolloff_bin = 256usize;
    for (bin, value) in spec_mean.iter().enumerate() {
        cumulative += value;
        if cumulative >= 0.85 * total {
            rolloff_bin = bin;
            break;
        }
    }
    feature[8] = centroid.max(50.0).ln();
    feature[9] = freq(rolloff_bin).max(100.0).ln();
    let hz = if pitch.is_empty() {
        0.0
    } else {
        median(&pitch)
    };
    feature[10] = hz;
    (feature, hz)
}

/// |rfft(x)|^2 untuk x 512 titik, FFT radix-2 iteratif f64.
fn rfft_power(input: &[f64]) -> Vec<f64> {
    let n = input.len();
    let mut re: Vec<f64> = input.to_vec();
    let mut im = vec![0.0f64; n];
    // Bit-reversal.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (angle.cos(), angle.sin());
        for start in (0..n).step_by(len) {
            let (mut cur_r, mut cur_i) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * cur_r - im[b] * cur_i, re[b] * cur_i + im[b] * cur_r);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next_r = cur_r * wr - cur_i * wi;
                cur_i = cur_r * wi + cur_i * wr;
                cur_r = next_r;
            }
        }
        len *= 2;
    }
    (0..n / 2 + 1)
        .map(|bin| re[bin] * re[bin] + im[bin] * im[bin])
        .collect()
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    }
}

/// Padanan `_cluster_voices`: k-means deterministik farthest-point,
/// k = 2..=max_k diterima hanya bila separasi + beda pitch/timbre cukup.
fn cluster_voices(x: &[[f64; 11]], pitches: &[f64], max_k: usize) -> Vec<i64> {
    let n = pitches.len();
    let zeros = vec![0i64; n];
    if n < 4 {
        return zeros;
    }
    let total: f64 = x.iter().flat_map(|row| row.iter()).map(|v| v * v).sum();
    if total <= 1e-8 {
        return zeros;
    }
    let dist2 = |a: &[f64; 11], b: &[f64; 11]| -> f64 {
        a.iter().zip(b).map(|(p, q)| (p - q) * (p - q)).sum()
    };
    let mut best_groups = zeros.clone();
    let mut accepted = false;
    let mut prev_sse = total;
    let max_clusters = max_k.min(n / 2);
    for k in 2..=max_clusters {
        // Seed pertama: pitch voiced terendah, else norm baris terkecil.
        let voiced: Vec<usize> = (0..n).filter(|&i| pitches[i] > 0.0).collect();
        let first_seed = if voiced.is_empty() {
            argmin_first((0..n).map(|i| x[i].iter().map(|v| v * v).sum()))
        } else {
            voiced[argmin_first(voiced.iter().map(|&i| pitches[i]))]
        };
        let mut seeds = vec![first_seed];
        while seeds.len() < k {
            let next = argmax_first((0..n).map(|i| {
                seeds
                    .iter()
                    .map(|&seed| dist2(&x[i], &x[seed]))
                    .fold(f64::INFINITY, f64::min)
            }));
            seeds.push(next);
        }
        let mut centers: Vec<[f64; 11]> = seeds.iter().map(|&s| x[s]).collect();
        let mut cand = vec![0i64; n];
        for _ in 0..24 {
            for i in 0..n {
                cand[i] = argmin_first((0..k).map(|c| dist2(&x[i], &centers[c]))) as i64;
            }
            let counts: Vec<usize> = (0..k)
                .map(|c| cand.iter().filter(|&&g| g == c as i64).count())
                .collect();
            if counts.contains(&0) {
                break;
            }
            centers = (0..k)
                .map(|c| {
                    let mut center = [0.0f64; 11];
                    for (row, &g) in x.iter().zip(&cand) {
                        if g == c as i64 {
                            for col in 0..11 {
                                center[col] += row[col];
                            }
                        }
                    }
                    for value in &mut center {
                        *value /= counts[c] as f64;
                    }
                    center
                })
                .collect();
        }
        let counts: Vec<usize> = (0..k)
            .map(|c| cand.iter().filter(|&&g| g == c as i64).count())
            .collect();
        if counts.iter().any(|&c| c < 2) {
            continue;
        }
        let sse: f64 = (0..n)
            .map(|i| dist2(&x[i], &centers[cand[i] as usize]))
            .sum();
        if 1.0 - sse / total < SEPARATION {
            continue;
        }
        // Tiap pasangan cluster wajib beda pitch ATAU timbre.
        let mut distinct = true;
        'pairs: for i in 0..k {
            for j in (i + 1)..k {
                let voiced_i: Vec<f64> = (0..n)
                    .filter(|&r| pitches[r] > 0.0 && cand[r] == i as i64)
                    .map(|r| pitches[r])
                    .collect();
                let voiced_j: Vec<f64> = (0..n)
                    .filter(|&r| pitches[r] > 0.0 && cand[r] == j as i64)
                    .map(|r| pitches[r])
                    .collect();
                let pitch_diff = if !voiced_i.is_empty() && !voiced_j.is_empty() {
                    let (pi, pj) = (median(&voiced_i), median(&voiced_j));
                    pi.min(pj) > 0.0 && pi.max(pj) / pi.min(pj) >= 1.18
                } else {
                    false
                };
                let timbre_mean = |cluster: usize| -> [f64; 10] {
                    let mut mean = [0.0f64; 10];
                    for (row, &g) in x.iter().zip(&cand) {
                        if g == cluster as i64 {
                            for col in 0..10 {
                                mean[col] += row[col];
                            }
                        }
                    }
                    for value in &mut mean {
                        *value /= counts[cluster] as f64;
                    }
                    mean
                };
                let (ti, tj) = (timbre_mean(i), timbre_mean(j));
                let timbre_dist: f64 = ti
                    .iter()
                    .zip(&tj)
                    .map(|(a, b)| (a - b) * (a - b))
                    .sum::<f64>()
                    / 10.0;
                if !pitch_diff && timbre_dist < 1.35 {
                    distinct = false;
                    break 'pairs;
                }
            }
        }
        if !distinct {
            continue;
        }
        let gain = (prev_sse - sse) / total;
        let min_gain = if k == 2 && !accepted {
            SEPARATION
        } else {
            0.06f64.max(0.24 / k as f64)
        };
        if gain >= min_gain {
            best_groups = cand;
            accepted = true;
            prev_sse = sse;
        }
    }
    best_groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(specs: &[(f64, f64, Value)]) -> Vec<Value> {
        specs
            .iter()
            .map(|(s, e, speaker)| json!({"w": "x", "s": s, "e": e, "speaker": speaker}))
            .collect()
    }

    #[test]
    fn labels_mixed_check_py() {
        // check.py: nama tidak tabrakan label numerik.
        let mixed = vec![
            json!({"w": "a", "s": 0, "e": 0.5, "speaker": "Alice"}),
            json!({"w": "b", "s": 1, "e": 1.5, "speaker": 1}),
        ];
        let result = detect(None, &json!({"start": 0, "end": 2}), &mixed, None, None).unwrap();
        assert_eq!(result["speakers"], json!([[0, 0.5, 2], [1, 1.5, 1]]));
        assert_eq!(result["method"], "labels");
        assert_eq!(result["tracks_needed"], json!([1, 2]));
    }

    #[test]
    fn caps_check_py() {
        let six: Vec<Value> = (0..7)
            .map(|i| json!({"w": "x", "s": i, "e": i as f64 + 0.5, "speaker": format!("name{i}")}))
            .collect();
        assert!(detect(None, &json!({"start": 0, "end": 7}), &six, None, None).is_err());
        let spans: Vec<Value> = (0..501)
            .map(|i| json!({"w": "x", "s": i, "e": i as f64 + 0.5, "speaker": i % 2 + 1}))
            .collect();
        assert!(detect(None, &json!({"start": 0, "end": 501}), &spans, None, None).is_err());
        assert!(detect(None, &json!({"start": 0, "end": 1801}), &[], None, None).is_err());
        let many = vec![json!({"w": "x", "s": 0, "e": 1}); 5001];
        assert!(detect(None, &json!({"start": 0, "end": 2}), &many, None, None).is_err());
    }

    #[test]
    fn labels_merge_and_carry() {
        let input = words(&[
            (0.0, 0.5, json!("Alice")),
            (0.5, 1.0, Value::Null),
            (1.0, 1.5, json!("Bob")),
            (1.5, 2.0, json!("Alice")),
        ]);
        let result = detect(None, &json!({"start": 0, "end": 2}), &input, None, None).unwrap();
        assert_eq!(
            result["speakers"],
            json!([[0, 1.0, 1], [1.0, 1.5, 2], [1.5, 2, 1]])
        );
        assert_eq!(result["tracks_needed"], json!([1, 2]));
    }

    #[test]
    fn voice_empty_words() {
        let result = detect(None, &json!({"start": 0, "end": 4}), &[], None, None).unwrap();
        assert_eq!(
            result,
            json!({"speakers": [], "tracks_needed": [], "method": "voice"})
        );
    }
}
