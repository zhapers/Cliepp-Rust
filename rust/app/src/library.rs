//! Wave 9 backend: library folder manual, favorit, sampah, pencarian
//! project+clip+kata transkrip, draft cut-ranges (tandai dulu, terapkan
//! kemudian), dan kunci cache waveform. Ide UX saja dari Rewarp/Concat;
//! tidak ada kode/aset mereka yang disalin.
//!
//! Penyimpanan: definisi folder di `<config>/library.json` (atomic),
//! metadata per project/clip (`folder_id`, `favorite`, `trashed_at`,
//! `cut_ranges_draft`) di `project.json` yang sudah ada, jadi API lama
//! hanya bertambah field dan data ikut terhapus bersama project.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::captions;
use crate::config::{self, Error, Result};
use crate::project;
use crate::storage::Storage;

pub const MAX_FOLDERS: usize = 200;
pub const MAX_FOLDER_NAME: usize = 80;
pub const MAX_CUT_RANGES_INPUT: usize = 500;
pub const MAX_WAVEFORM_CACHE_FILES: usize = 8;
const MAX_TRANSCRIPT_BYTES: u64 = 32 * 1024 * 1024;
const MERGE_GAP_SECONDS: f64 = 0.05;

static FOLDERS_LOCK: Mutex<()> = Mutex::new(());

fn folders_lock() -> std::sync::MutexGuard<'static, ()> {
    FOLDERS_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn folders_path(storage: &Storage) -> PathBuf {
    storage.config_dir().join("library.json")
}

/// Baca definisi folder. File absen = kosong; file rusak = error
/// dengan path persis (tidak diam-diam di-wipe).
pub fn load_folders(storage: &Storage) -> Result<Vec<Value>> {
    let path = folders_path(storage);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let data = config::read_json_file(&path)
        .map_err(|e| Error::Runtime(format!("{}: {e}", config::path_str(&path))))?;
    let Some(folders) = data.get("folders").and_then(Value::as_array) else {
        return Err(Error::Runtime(format!(
            "{}: expected object with \"folders\" list",
            config::path_str(&path)
        )));
    };
    let mut seen = Vec::new();
    for folder in folders {
        let (Some(id), Some(name)) = (
            folder.get("id").and_then(Value::as_str),
            folder.get("name").and_then(Value::as_str),
        ) else {
            return Err(Error::Runtime(format!(
                "{}: folder entry needs string id and name",
                config::path_str(&path)
            )));
        };
        if project::validate_pid(id).is_err() || seen.contains(&id) {
            return Err(Error::Runtime(format!(
                "{}: invalid or duplicate folder id {id}",
                config::path_str(&path)
            )));
        }
        let _ = name;
        seen.push(id);
    }
    Ok(folders.clone())
}

fn save_folders(storage: &Storage, folders: &[Value]) -> Result<()> {
    config::write_json_atomic(&folders_path(storage), &json!({ "folders": folders }))
}

pub fn validate_folder_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_FOLDER_NAME {
        return Err(Error::value(format!(
            "folder name needs 1..{MAX_FOLDER_NAME} characters"
        )));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(Error::value(
            "folder name cannot contain control characters",
        ));
    }
    Ok(name.to_string())
}

fn check_duplicate_name(folders: &[Value], name: &str, except_id: Option<&str>) -> Result<()> {
    let duplicate = folders.iter().any(|folder| {
        folder.get("id").and_then(Value::as_str) != except_id
            && folder
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|existing| existing.eq_ignore_ascii_case(name))
    });
    if duplicate {
        return Err(Error::value(format!("folder already exists: {name}")));
    }
    Ok(())
}

pub fn create_folder(storage: &Storage, raw_name: &str) -> Result<Value> {
    let name = validate_folder_name(raw_name)?;
    let _guard = folders_lock();
    let mut folders = load_folders(storage)?;
    if folders.len() >= MAX_FOLDERS {
        return Err(Error::value(format!(
            "library folder limit reached ({MAX_FOLDERS})"
        )));
    }
    check_duplicate_name(&folders, &name, None)?;
    let now = config::now_iso();
    let folder = json!({
        "id": crate::pipeline::random_hex(6),
        "name": name,
        "created": now,
        "updated": now,
    });
    folders.push(folder.clone());
    save_folders(storage, &folders)?;
    Ok(folder)
}

pub fn rename_folder(storage: &Storage, fid: &str, raw_name: &str) -> Result<Value> {
    project::validate_pid(fid)?;
    let name = validate_folder_name(raw_name)?;
    let _guard = folders_lock();
    let mut folders = load_folders(storage)?;
    check_duplicate_name(&folders, &name, Some(fid))?;
    let Some(folder) = folders
        .iter_mut()
        .find(|folder| folder.get("id").and_then(Value::as_str) == Some(fid))
    else {
        return Err(Error::value("folder not found"));
    };
    folder["name"] = json!(name);
    folder["updated"] = json!(config::now_iso());
    let renamed = folder.clone();
    save_folders(storage, &folders)?;
    Ok(renamed)
}

pub fn folder_exists(storage: &Storage, fid: &str) -> Result<bool> {
    Ok(load_folders(storage)?
        .iter()
        .any(|folder| folder.get("id").and_then(Value::as_str) == Some(fid)))
}

/// Hapus folder: assignment project/clip yang menunjuk folder ini
/// dilepas dulu, baru definisinya dihapus. Project/clip tidak dihapus.
pub fn delete_folder(storage: &Storage, fid: &str) -> Result<usize> {
    project::validate_pid(fid)?;
    let _guard = folders_lock();
    let mut folders = load_folders(storage)?;
    if !folders
        .iter()
        .any(|folder| folder.get("id").and_then(Value::as_str) == Some(fid))
    {
        return Err(Error::value("folder not found"));
    }
    let mut unassigned = 0usize;
    for data in project::list_all_slim(storage, &["id", "folder_id"], &["folder_id"]) {
        let Some(pid) = data.get("id").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        let touches = data.get("folder_id").and_then(Value::as_str) == Some(fid)
            || data
                .get("clips")
                .and_then(Value::as_array)
                .is_some_and(|clips| {
                    clips
                        .iter()
                        .any(|clip| clip.get("folder_id").and_then(Value::as_str) == Some(fid))
                });
        if !touches {
            continue;
        }
        project::update(storage, &pid, |current| {
            if current.get("folder_id").and_then(Value::as_str) == Some(fid) {
                current["folder_id"] = Value::Null;
                unassigned += 1;
            }
            if let Some(clips) = current.get_mut("clips").and_then(Value::as_array_mut) {
                for clip in clips {
                    if clip.get("folder_id").and_then(Value::as_str) == Some(fid) {
                        clip["folder_id"] = Value::Null;
                        unassigned += 1;
                    }
                }
            }
            Ok(())
        })?;
    }
    folders.retain(|folder| folder.get("id").and_then(Value::as_str) != Some(fid));
    save_folders(storage, &folders)?;
    Ok(unassigned)
}

pub fn is_favorite(item: &Value) -> bool {
    item.get("favorite")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn trashed_at(item: &Value) -> Option<&str> {
    item.get("trashed_at")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

pub fn folder_id_of(item: &Value) -> Option<&str> {
    item.get("folder_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

/// Folder efektif clip: folder clip sendiri, else folder project-nya.
pub fn effective_folder_id<'a>(project_data: &'a Value, clip: &'a Value) -> Option<&'a str> {
    folder_id_of(clip).or_else(|| folder_id_of(project_data))
}

/// Folder + hitungan project/clip aktif (tidak di sampah).
pub fn folders_with_counts(storage: &Storage) -> Result<Vec<Value>> {
    let folders = load_folders(storage)?;
    let projects = project::list_all_slim(
        storage,
        &["folder_id", "trashed_at"],
        &["folder_id", "trashed_at"],
    );
    Ok(folders
        .into_iter()
        .map(|mut folder| {
            let fid = folder.get("id").and_then(Value::as_str).unwrap_or("");
            let mut project_count = 0usize;
            let mut clip_count = 0usize;
            for data in &projects {
                if trashed_at(data).is_none() && folder_id_of(data) == Some(fid) {
                    project_count += 1;
                }
                if let Some(clips) = data.get("clips").and_then(Value::as_array) {
                    for clip in clips {
                        if trashed_at(data).is_none()
                            && trashed_at(clip).is_none()
                            && effective_folder_id(data, clip) == Some(fid)
                        {
                            clip_count += 1;
                        }
                    }
                }
            }
            folder["project_count"] = json!(project_count);
            folder["clip_count"] = json!(clip_count);
            folder
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrashedFilter {
    Exclude,
    Only,
    All,
}

pub struct SearchParams {
    pub query: String,
    pub folder_id: Option<String>,
    pub favorite_only: bool,
    pub trashed: TrashedFilter,
    pub sort_name: bool,
    pub limit: usize,
    pub offset: usize,
}

fn trashed_matches(filter: TrashedFilter, trashed: bool) -> bool {
    match filter {
        TrashedFilter::Exclude => !trashed,
        TrashedFilter::Only => trashed,
        TrashedFilter::All => true,
    }
}

fn text_matches(haystack: Option<&Value>, needle: &str) -> bool {
    haystack
        .and_then(Value::as_str)
        .is_some_and(|text| text.to_lowercase().contains(needle))
}

/// Kata transkrip project (bounded: file >32 MiB atau rusak dilewati,
/// pencarian nama/judul tetap jalan).
fn transcript_words(storage: &Storage, pid: &str) -> Vec<Value> {
    let Ok(dir) = project::project_dir(storage, pid) else {
        return Vec::new();
    };
    let path = dir.join("transcript.json");
    let Ok(meta) = std::fs::metadata(&path) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() > MAX_TRANSCRIPT_BYTES {
        return Vec::new();
    }
    config::read_json_file(&path)
        .map(|transcript| captions::flatten_words(&transcript))
        .unwrap_or_default()
}

/// `lowered` sejajar `words`: lowercase dihitung sekali per project,
/// bukan sekali per clip (transkrip panjang x banyak clip = alokasi berulang).
fn transcript_matches(
    words: &[Value],
    lowered: &[String],
    needle: &str,
    range: Option<(f64, f64)>,
) -> Vec<Value> {
    if needle.is_empty() {
        return Vec::new();
    }
    words
        .iter()
        .zip(lowered)
        .filter(|(word, text)| {
            let start = word.get("s").and_then(Value::as_f64).unwrap_or(0.0);
            let end = word.get("e").and_then(Value::as_f64).unwrap_or(0.0);
            range.is_none_or(|(from, to)| end > from && start < to) && text.contains(needle)
        })
        .take(5)
        .map(|(word, _)| word.clone())
        .collect()
}

fn project_row(data: &Value, matched_in: &[&str], matches: &[Value]) -> Value {
    let pid = data.get("id").and_then(Value::as_str).unwrap_or("");
    json!({
        "id": data.get("id").cloned().unwrap_or(Value::Null),
        "name": data.get("name").cloned().unwrap_or(Value::Null),
        "created": data.get("created").cloned().unwrap_or(Value::Null),
        "updated": data.get("updated").cloned().unwrap_or(Value::Null),
        "status": data.get("status").cloned().unwrap_or(Value::Null),
        "duration": data.pointer("/source/duration").cloned().unwrap_or_else(|| json!(0)),
        "clip_count": data.get("clips").and_then(Value::as_array).map_or(0, Vec::len),
        "render_count": data.get("renders").and_then(Value::as_array).map_or(0, Vec::len),
        "thumb": format!("/media/{pid}/thumb.jpg"),
        "folder_id": folder_id_of(data),
        "favorite": is_favorite(data),
        "trashed_at": trashed_at(data),
        "matched_in": matched_in,
        "transcript_matches": matches,
    })
}

fn clip_row(data: &Value, clip: &Value, matched_in: &[&str], matches: &[Value]) -> Value {
    let pid = data.get("id").and_then(Value::as_str).unwrap_or("");
    let cid = clip.get("id").and_then(Value::as_str).unwrap_or("");
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    json!({
        "id": clip.get("id").cloned().unwrap_or(Value::Null),
        "project_id": pid,
        "project_name": data.get("name").cloned().unwrap_or(Value::Null),
        "title": clip.get("title").cloned().unwrap_or_else(|| json!("")),
        "hook": clip.get("hook").cloned().unwrap_or_else(|| json!("")),
        "description": clip.get("description").cloned().unwrap_or_else(|| json!("")),
        "start": start,
        "end": end,
        "duration": (end - start).max(0.0),
        "score": clip.get("score").cloned().unwrap_or_else(|| json!(0)),
        "selected": clip.get("selected").cloned().unwrap_or_else(|| json!(false)),
        "thumb": format!("/media/{pid}/clips/{cid}/thumb.jpg"),
        "folder_id": folder_id_of(clip),
        "effective_folder_id": effective_folder_id(data, clip),
        "favorite": is_favorite(clip),
        "trashed_at": trashed_at(clip).or_else(|| trashed_at(data)),
        "project_trashed": trashed_at(data).is_some(),
        "matched_in": matched_in,
        "transcript_matches": matches,
    })
}

/// Pencarian library: nama project, judul/hook/deskripsi clip, dan
/// kata transkrip. `limit`/`offset` berlaku per koleksi (projects dan
/// clips masing-masing), total keduanya dikembalikan terpisah.
pub fn search(storage: &Storage, params: &SearchParams) -> Value {
    let needle = params.query.trim().to_lowercase();
    let mut projects: Vec<Value> = Vec::new();
    let mut clips: Vec<Value> = Vec::new();
    // Tanpa sort nama, hanya jendela offset..offset+limit yang ditahan;
    // total tetap dihitung. Sort nama butuh semua baris untuk diurutkan.
    let mut total_projects = 0usize;
    let mut total_clips = 0usize;
    let in_window = |index: usize| {
        params.sort_name || (params.offset..params.offset + params.limit).contains(&index)
    };
    for data in project::list_all_slim(
        storage,
        &[
            "id",
            "name",
            "created",
            "updated",
            "status",
            "source",
            "renders",
            "folder_id",
            "favorite",
            "trashed_at",
        ],
        &[
            "id",
            "title",
            "hook",
            "description",
            "start",
            "end",
            "score",
            "selected",
            "folder_id",
            "favorite",
            "trashed_at",
        ],
    ) {
        let pid = data.get("id").and_then(Value::as_str).unwrap_or("");
        let words = if needle.is_empty() {
            Vec::new()
        } else {
            transcript_words(storage, pid)
        };
        let lowered: Vec<String> = words
            .iter()
            .map(|word| {
                word.get("w")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase()
            })
            .collect();
        // Project.
        let project_trashed = trashed_at(&data).is_some();
        if trashed_matches(params.trashed, project_trashed)
            && (!params.favorite_only || is_favorite(&data))
            && params
                .folder_id
                .as_deref()
                .is_none_or(|fid| folder_id_of(&data) == Some(fid))
        {
            let mut matched_in: Vec<&str> = Vec::new();
            if !needle.is_empty() && text_matches(data.get("name"), &needle) {
                matched_in.push("name");
            }
            let matches = transcript_matches(&words, &lowered, &needle, None);
            if !matches.is_empty() {
                matched_in.push("transcript");
            }
            if needle.is_empty() || !matched_in.is_empty() {
                if in_window(total_projects) {
                    projects.push(project_row(&data, &matched_in, &matches));
                }
                total_projects += 1;
            }
        }
        // Clips.
        if let Some(items) = data.get("clips").and_then(Value::as_array) {
            for clip in items {
                let clip_trashed = project_trashed || trashed_at(clip).is_some();
                if !trashed_matches(params.trashed, clip_trashed)
                    || (params.favorite_only && !is_favorite(clip))
                    || !params
                        .folder_id
                        .as_deref()
                        .is_none_or(|fid| effective_folder_id(&data, clip) == Some(fid))
                {
                    continue;
                }
                let mut matched_in: Vec<&str> = Vec::new();
                if !needle.is_empty() {
                    if text_matches(clip.get("title"), &needle) {
                        matched_in.push("title");
                    }
                    if text_matches(clip.get("hook"), &needle) {
                        matched_in.push("hook");
                    }
                    if text_matches(clip.get("description"), &needle) {
                        matched_in.push("description");
                    }
                    if text_matches(data.get("name"), &needle) {
                        matched_in.push("project_name");
                    }
                }
                let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
                let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
                let matches = transcript_matches(&words, &lowered, &needle, Some((start, end)));
                if !matches.is_empty() {
                    matched_in.push("transcript");
                }
                if needle.is_empty() || !matched_in.is_empty() {
                    if in_window(total_clips) {
                        clips.push(clip_row(&data, clip, &matched_in, &matches));
                    }
                    total_clips += 1;
                }
            }
        }
    }
    if params.sort_name {
        projects.sort_by(|a, b| {
            a.get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase()
                .cmp(
                    &b.get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_lowercase(),
                )
        });
        clips.sort_by(|a, b| {
            a.get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase()
                .cmp(
                    &b.get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_lowercase(),
                )
        });
    }
    let page = |rows: Vec<Value>| -> Vec<Value> {
        if params.sort_name {
            rows.into_iter()
                .skip(params.offset)
                .take(params.limit)
                .collect()
        } else {
            rows
        }
    };
    json!({
        "projects": page(projects),
        "clips": page(clips),
        "total_projects": total_projects,
        "total_clips": total_clips,
        "offset": params.offset,
        "limit": params.limit,
    })
}

// ---------------------------------------------------------------- cut-ranges

/// Terima `[[start,end],...]` atau `[{"start":..,"end":..},...]`.
pub fn parse_cut_ranges(input: &Value) -> Result<Vec<[f64; 2]>> {
    let Some(items) = input.as_array() else {
        return Err(Error::value("ranges need a list"));
    };
    if items.len() > MAX_CUT_RANGES_INPUT {
        return Err(Error::value(format!(
            "ranges need at most {MAX_CUT_RANGES_INPUT} items"
        )));
    }
    let mut ranges = Vec::with_capacity(items.len());
    for item in items {
        let pair = match item {
            Value::Array(pair) if pair.len() == 2 => (
                pair[0].as_f64().filter(|v| v.is_finite()),
                pair[1].as_f64().filter(|v| v.is_finite()),
            ),
            Value::Object(map) => (
                map.get("start")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite()),
                map.get("end")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite()),
            ),
            _ => (None, None),
        };
        let (Some(start), Some(end)) = pair else {
            return Err(Error::value(
                "each range needs finite start and end seconds",
            ));
        };
        ranges.push([start, end]);
    }
    Ok(ranges)
}

fn round_ms(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Normalisasi draft: urut, gabung tumpang tindih/berdekatan
/// (celah <=0,05 dtk, khas kata berurutan yang ditandai), bulat ms.
/// Di luar batas clip ditolak, bukan diam-diam digeser.
pub fn normalize_cut_ranges(
    ranges: &[[f64; 2]],
    clip_start: f64,
    clip_end: f64,
) -> Result<Vec<[f64; 2]>> {
    if !clip_start.is_finite() || !clip_end.is_finite() || clip_end <= clip_start {
        return Err(Error::value("clip needs 0 <= start < end"));
    }
    let mut sorted: Vec<[f64; 2]> = Vec::with_capacity(ranges.len());
    for [start, end] in ranges {
        if !start.is_finite() || !end.is_finite() || end <= start {
            return Err(Error::value("each range needs start < end"));
        }
        if *start < clip_start - 1e-9 || *end > clip_end + 1e-9 {
            return Err(Error::value("ranges must lie inside the clip"));
        }
        sorted.push([
            round_ms(start.clamp(clip_start, clip_end)),
            round_ms(end.clamp(clip_start, clip_end)),
        ]);
    }
    sorted.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for range in sorted {
        if range[1] <= range[0] {
            continue;
        }
        match merged.last_mut() {
            Some(last) if range[0] <= last[1] + MERGE_GAP_SECONDS => {
                last[1] = last[1].max(range[1]);
            }
            _ => merged.push(range),
        }
    }
    Ok(merged)
}

pub fn ranges_json(ranges: &[[f64; 2]]) -> Value {
    Value::Array(
        ranges
            .iter()
            .map(|[start, end]| json!({ "start": start, "end": end }))
            .collect(),
    )
}

pub fn cuts_json(cuts: &[[f64; 2]]) -> Value {
    Value::Array(cuts.iter().map(|[a, b]| json!([a, b])).collect())
}

/// Draft tersimpan clip (abaikan bentuk rusak lama: perlakukan kosong,
/// draft berikutnya menimpanya; `cuts` terapan tidak disentuh).
pub fn draft_of(clip: &Value) -> Vec<[f64; 2]> {
    clip.get("cut_ranges_draft")
        .and_then(|draft| parse_cut_ranges(draft).ok())
        .unwrap_or_default()
}

/// Terapkan draft ke `cuts` clip: gabung dengan cuts lama lalu
/// validasi ketat yang sama dengan render (`validate_cuts`: maks 50,
/// tiap potongan >=0,1 dtk, sisa >=1 dtk). Timeline aktif = tolak,
/// draft dipertahankan pemanggil.
pub fn apply_cut_ranges(clip: &Value, draft: &[[f64; 2]]) -> Result<(Vec<[f64; 2]>, usize)> {
    if clip.get("timeline").is_some_and(|t| !t.is_null()) {
        return Err(Error::value(
            "clip uses timeline; cut-ranges cannot apply until timeline is removed",
        ));
    }
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let existing = captions::validate_cuts(clip.get("cuts"), start, end)?;
    let mut combined = existing;
    combined.extend_from_slice(draft);
    let merged = normalize_cut_ranges(&combined, start, end)?;
    let cuts = captions::validate_cuts(Some(&cuts_json(&merged)), start, end)?;
    // Split yang jatuh di dalam potongan baru dibuang, sama aturan
    // patch clip, supaya render tidak menolak data sendiri.
    let splits = clip
        .get("splits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let kept_splits = splits
        .iter()
        .filter(|point| {
            point.as_f64().is_some_and(|t| {
                start + 0.1 - 1e-9 <= t
                    && t <= end - 0.1 + 1e-9
                    && !cuts.iter().any(|[a, b]| *a < t && t < *b)
            })
        })
        .count();
    Ok((cuts, splits.len() - kept_splits))
}

pub fn kept_seconds(clip: &Value, cuts: &[[f64; 2]]) -> f64 {
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    round_ms((end - start - cuts.iter().map(|[a, b]| b - a).sum::<f64>()).max(0.0))
}

// ---------------------------------------------------------------- waveform cache

/// Cap identitas sumber untuk kunci cache: path + ukuran + mtime,
/// supaya file sumber yang diganti tidak memakai peaks lama.
pub fn source_stamp(source: &Path) -> String {
    match std::fs::metadata(source) {
        Ok(meta) => {
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i128)
                .unwrap_or(0);
            format!("{}:{}:{}", config::path_str(source), meta.len(), mtime_ns)
        }
        Err(_) => format!("{}:missing", config::path_str(source)),
    }
}

pub fn waveform_cache_path(
    cache_dir: &Path,
    source: &Path,
    start: f64,
    end: f64,
    n: i64,
) -> PathBuf {
    let key = project::sha256_hex(
        format!(
            "{}:{}:{}:{n}",
            source_stamp(source),
            (start * 1000.0).round() as i64,
            (end * 1000.0).round() as i64
        )
        .as_bytes(),
    );
    cache_dir
        .join("waves")
        .join(format!("waveform-{}.json", &key[..24]))
}

/// Batas cache waveform per project: simpan `keep` + file
/// `waveform-*.json` terbaru sampai `max_files`.
pub fn prune_waveform_cache(dir: &Path, keep: &Path, max_files: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path != keep
                && path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .is_some_and(|name| name.starts_with("waveform-") && name.ends_with(".json"))
        })
        .map(|path| {
            let modified = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (modified, path)
        })
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, path) in files.into_iter().skip(max_files.saturating_sub(1)) {
        project::unlink(&path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_dir;

    fn write_project(storage: &Storage, data: &Value) {
        let pid = data["id"].as_str().unwrap();
        let dir = storage.projects_dir().join(pid);
        std::fs::create_dir_all(&dir).unwrap();
        config::write_json_atomic(&dir.join("project.json"), data).unwrap();
    }

    fn sample() -> Value {
        json!({
            "id": "proj00000001", "name": "Gameplay Boss",
            "created": "2026-01-01T00:00:00+00:00",
            "updated": "2026-01-02T00:00:00+00:00",
            "status": "ready",
            "source": {"path": "/x/source.mp4", "duration": 60, "width": 1920, "height": 1080},
            "clips": [
                {"id": "clip00000001", "start": 0, "end": 10, "title": "Boss fight",
                 "hook": "", "description": "", "score": 9},
                {"id": "clip00000002", "start": 20, "end": 30, "title": "Lucu",
                 "hook": "", "description": "", "score": 5}
            ],
            "renders": []
        })
    }

    #[test]
    fn folders_crud_dan_unassign() {
        let dir = temp_dir("library-folders");
        let storage = Storage::at(dir);
        let mut data = sample();
        write_project(&storage, &data);
        let folder = create_folder(&storage, "  Favorit Game ").unwrap();
        assert_eq!(folder["name"], "Favorit Game");
        assert!(create_folder(&storage, "favorit game").is_err());
        assert!(create_folder(&storage, "   ").is_err());
        let fid = folder["id"].as_str().unwrap().to_string();
        data["folder_id"] = json!(fid);
        data["clips"][0]["folder_id"] = json!(fid);
        write_project(&storage, &data);
        let listed = folders_with_counts(&storage).unwrap();
        assert_eq!(listed[0]["project_count"], 1);
        assert_eq!(listed[0]["clip_count"], 2);
        let renamed = rename_folder(&storage, &fid, "Boss").unwrap();
        assert_eq!(renamed["name"], "Boss");
        assert_eq!(delete_folder(&storage, &fid).unwrap(), 2);
        let after = project::load(&storage, "proj00000001").unwrap();
        assert!(after["folder_id"].is_null());
        assert!(after["clips"][0]["folder_id"].is_null());
        assert!(load_folders(&storage).unwrap().is_empty());
        assert!(delete_folder(&storage, &fid).is_err());
    }

    #[test]
    fn folders_file_rusak_error_dengan_path() {
        let dir = temp_dir("library-corrupt");
        let storage = Storage::at(dir.clone());
        std::fs::write(dir.join("library.json"), "{rusak").unwrap();
        let error = load_folders(&storage).unwrap_err().to_string();
        assert!(error.contains("library.json"), "{error}");
    }

    #[test]
    fn search_project_clip_transkrip_filter() {
        let dir = temp_dir("library-search");
        let storage = Storage::at(dir);
        let mut data = sample();
        data["favorite"] = json!(true);
        data["clips"][1]["trashed_at"] = json!("2026-01-03T00:00:00+00:00");
        write_project(&storage, &data);
        let pdir = storage.projects_dir().join("proj00000001");
        config::write_json_atomic(
            &pdir.join("transcript.json"),
            &json!({"language": "id", "segments": [{"words": [
                {"w": "serangan", "s": 1.0, "e": 1.4},
                {"w": "terakhir", "s": 25.0, "e": 25.5}
            ]}]}),
        )
        .unwrap();
        let params = |query: &str, trashed: TrashedFilter| SearchParams {
            query: query.to_string(),
            folder_id: None,
            favorite_only: false,
            trashed,
            sort_name: false,
            limit: 50,
            offset: 0,
        };
        let found = search(&storage, &params("serangan", TrashedFilter::Exclude));
        assert_eq!(found["total_projects"], 1);
        assert_eq!(found["projects"][0]["matched_in"], json!(["transcript"]));
        assert_eq!(found["total_clips"], 1);
        assert_eq!(found["clips"][0]["id"], "clip00000001");
        // Kata di clip sampah tidak muncul kecuali filter sampah.
        let hidden = search(&storage, &params("terakhir", TrashedFilter::Exclude));
        assert_eq!(hidden["total_clips"], 0);
        let trash = search(&storage, &params("", TrashedFilter::Only));
        assert_eq!(trash["total_projects"], 0);
        assert_eq!(trash["total_clips"], 1);
        let mut fav = params("", TrashedFilter::Exclude);
        fav.favorite_only = true;
        let favorites = search(&storage, &fav);
        assert_eq!(favorites["total_projects"], 1);
        assert_eq!(favorites["total_clips"], 0);
    }

    #[test]
    fn search_paginasi_tanpa_sort_nama() {
        let dir = temp_dir("library-page");
        let storage = Storage::at(dir);
        write_project(&storage, &sample());
        let mut params = SearchParams {
            query: String::new(),
            folder_id: None,
            favorite_only: false,
            trashed: TrashedFilter::All,
            sort_name: false,
            limit: 1,
            offset: 1,
        };
        let page = search(&storage, &params);
        assert_eq!(page["total_projects"], 1);
        assert_eq!(page["total_clips"], 2);
        assert_eq!(page["projects"].as_array().unwrap().len(), 0);
        assert_eq!(page["clips"][0]["id"], "clip00000002");
        params.sort_name = true;
        params.offset = 0;
        let sorted = search(&storage, &params);
        assert_eq!(sorted["clips"][0]["id"], "clip00000001");
        assert_eq!(sorted["projects"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn cut_ranges_normalize_dan_apply() {
        let ranges = parse_cut_ranges(&json!([
            {"start": 3.0, "end": 3.4}, [1.0, 1.3], [1.34, 1.6]
        ]))
        .unwrap();
        let normalized = normalize_cut_ranges(&ranges, 0.0, 10.0).unwrap();
        assert_eq!(normalized, vec![[1.0, 1.6], [3.0, 3.4]]);
        assert!(normalize_cut_ranges(&[[9.0, 11.0]], 0.0, 10.0).is_err());
        assert!(parse_cut_ranges(&json!([{"start": "x", "end": 1}])).is_err());

        let clip = json!({"start": 0, "end": 10, "cuts": [[5, 6]], "splits": [2, 5.5]});
        let (cuts, removed_splits) = apply_cut_ranges(&clip, &normalized).unwrap();
        assert_eq!(cuts, vec![[1.0, 1.6], [3.0, 3.4], [5.0, 6.0]]);
        assert_eq!(removed_splits, 1);
        assert_eq!(kept_seconds(&clip, &cuts), 8.0);
        // Sisa <1 dtk ditolak validasi render yang sama.
        assert!(apply_cut_ranges(&clip, &[[0.0, 9.5]]).is_err());
        // Timeline aktif: tolak, bukan diam-diam mengganti.
        let timeline_clip = json!({"start": 0, "end": 10, "timeline": {"tracks": []}});
        assert!(apply_cut_ranges(&timeline_clip, &normalized).is_err());
    }

    #[test]
    fn waveform_cache_key_dan_prune_terbatas() {
        let dir = temp_dir("library-wave");
        let source = dir.join("source.mp4");
        std::fs::write(&source, b"12345").unwrap();
        let cache = dir.join("cache");
        let first = waveform_cache_path(&cache, &source, 0.0, 10.0, 600);
        assert_eq!(first, waveform_cache_path(&cache, &source, 0.0, 10.0, 600));
        std::fs::write(&source, b"123456789").unwrap();
        assert_ne!(first, waveform_cache_path(&cache, &source, 0.0, 10.0, 600));
        let waves = cache.join("waves");
        std::fs::create_dir_all(&waves).unwrap();
        let keep = waves.join("waveform-keep.json");
        std::fs::write(&keep, b"{}").unwrap();
        for i in 0..12 {
            std::fs::write(waves.join(format!("waveform-{i:02}.json")), b"{}").unwrap();
        }
        prune_waveform_cache(&waves, &keep, MAX_WAVEFORM_CACHE_FILES);
        let remaining = std::fs::read_dir(&waves).unwrap().count();
        assert_eq!(remaining, MAX_WAVEFORM_CACHE_FILES);
        assert!(keep.is_file());
    }
}
