//! Padanan `clipx/project.py` sejauh wave 1: validasi pid, load/save
//! atomic project.json, list_all, list_renders, delete, update, sweep.
//! create/import wave 7.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::config::{self, Error, Result};
use crate::storage::{self, Storage};

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn validate_pid(pid: &str) -> Result<&str> {
    if (6..=16).contains(&pid.len())
        && pid
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        Ok(pid)
    } else {
        Err(Error::value("invalid project id"))
    }
}

pub fn projects_dir(storage: &Storage) -> PathBuf {
    storage.projects_dir()
}

pub fn project_dir(storage: &Storage, pid: &str) -> Result<PathBuf> {
    Ok(projects_dir(storage).join(validate_pid(pid)?))
}

pub fn cache_dir(storage: &Storage, pid: &str) -> Result<PathBuf> {
    validate_pid(pid)?;
    Ok(storage.project_cache_dir(pid))
}

/// Cache listing Python tidak diport: list_all baca disk tiap kali,
/// perilaku sama, hanya lebih lambat (ponytail).
pub fn clear_listing_cache() {}

fn load_unlocked(storage: &Storage, pid: &str) -> Result<Value> {
    let path = project_dir(storage, pid)?.join("project.json");
    let mut data = config::read_json_file(&path)?;
    // Migrasi style lama: uppercase -> case.
    fn migrate_style(style: Option<&mut Value>) {
        if let Some(map) = style.and_then(Value::as_object_mut) {
            if let Some(uppercase) = map.remove("uppercase") {
                map.entry("case".to_string()).or_insert_with(|| {
                    json!(if uppercase.as_bool().unwrap_or(false) {
                        "upper"
                    } else {
                        "as"
                    })
                });
            }
        }
    }
    migrate_style(data.get_mut("style"));
    if let Some(clips) = data.get_mut("clips").and_then(Value::as_array_mut) {
        for clip in clips {
            migrate_style(clip.get_mut("style"));
        }
    }
    Ok(data)
}

pub fn load(storage: &Storage, pid: &str) -> Result<Value> {
    let _guard = lock();
    load_unlocked(storage, pid)
}

fn save_unlocked(storage: &Storage, project: &mut Value) -> Result<Value> {
    let pid = project
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Runtime("project id missing".to_string()))?
        .to_string();
    if let Some(map) = project.as_object_mut() {
        map.insert("updated".to_string(), json!(config::now_iso()));
    }
    let path = project_dir(storage, &pid)?.join("project.json");
    config::write_json_atomic(&path, project)?;
    Ok(project.clone())
}

#[allow(dead_code)] // dipakai wave berikut
pub fn save(storage: &Storage, project: &mut Value) -> Result<Value> {
    let _guard = lock();
    save_unlocked(storage, project)
}

pub fn update<F>(storage: &Storage, pid: &str, edit: F) -> Result<Value>
where
    F: FnOnce(&mut Value) -> Result<()>,
{
    let _guard = lock();
    let mut data = load_unlocked(storage, pid)?;
    edit(&mut data)?;
    if data.get("id").and_then(Value::as_str) != Some(pid) {
        return Err(Error::value("project id cannot change"));
    }
    save_unlocked(storage, &mut data)
}

#[allow(dead_code)] // dipakai wave berikut
pub fn unlink(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[allow(dead_code)] // dipakai wave berikut
pub fn remove_clip_media(storage: &Storage, pid: &str, clip_ids: &[String]) {
    let mut bases = Vec::new();
    if let Ok(dir) = cache_dir(storage, pid) {
        bases.push(dir);
    }
    if let Ok(dir) = project_dir(storage, pid) {
        if !bases.contains(&dir) {
            bases.push(dir);
        }
    }
    for base in bases {
        for kind in ["thumbs", "strips", "waves"] {
            let dir = base.join(kind);
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if clip_ids
                        .iter()
                        .any(|cid| name.starts_with(&format!("{cid}-")))
                    {
                        unlink(&entry.path());
                    }
                }
            }
        }
    }
}

pub fn delete(storage: &Storage, pid: &str) -> Result<()> {
    let directory;
    let c_dir;
    {
        let _guard = lock();
        directory = project_dir(storage, pid)?;
        c_dir = cache_dir(storage, pid)?;
        // FileNotFound di sini -> 404 handler, sama Python unlink().
        std::fs::remove_file(directory.join("project.json")).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::NotFound
            } else {
                Error::io(&directory.join("project.json"), &e)
            }
        })?;
        let _ = std::fs::remove_dir_all(&directory);
        if c_dir != directory {
            let _ = std::fs::remove_dir_all(&c_dir);
        }
    }
    if directory.exists() {
        // Retry sekali sesudah 30 detik untuk file terkunci (Windows).
        let storage_clone = storage.clone();
        let pid_owned = pid.to_string();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(30));
            let _guard = lock();
            if !directory.join("project.json").exists() {
                let _ = std::fs::remove_dir_all(&directory);
                if validate_pid(&pid_owned).is_ok() {
                    let _ = std::fs::remove_dir_all(storage_clone.project_cache_dir(&pid_owned));
                }
            }
        });
    }
    Ok(())
}

pub fn list_all(storage: &Storage) -> Vec<Value> {
    let _guard = lock();
    let root = projects_dir(storage);
    let mut projects = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path().join("project.json");
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(data) = serde_json::from_str::<Value>(&text) {
                    projects.push(data);
                }
            }
        }
    }
    projects.sort_by(|a, b| {
        let updated_a = a.get("updated").and_then(Value::as_str).unwrap_or("");
        let updated_b = b.get("updated").and_then(Value::as_str).unwrap_or("");
        updated_b.cmp(updated_a).then_with(|| {
            a.get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .cmp(b.get("id").and_then(Value::as_str).unwrap_or(""))
        })
    });
    projects
}

/// Seperti `list_all`, tapi tiap project dipangkas ke `top_keys` dan
/// tiap clip ke `clip_keys` sebelum ditahan di memori. Untuk listing/
/// pencarian yang tidak butuh crop/words/timeline/overlays per clip:
/// project besar tidak lagi menahan salinan penuh semua project.
/// Urutan sama `list_all` (updated desc, id asc).
pub fn list_all_slim(storage: &Storage, top_keys: &[&str], clip_keys: &[&str]) -> Vec<Value> {
    list_all(storage)
        .into_iter()
        .map(|mut data| {
            if let Some(map) = data.as_object_mut() {
                map.retain(|key, _| top_keys.contains(&key.as_str()) || key == "clips");
                if let Some(clips) = map.get_mut("clips").and_then(Value::as_array_mut) {
                    for clip in clips {
                        if let Some(clip_map) = clip.as_object_mut() {
                            clip_map.retain(|key, _| clip_keys.contains(&key.as_str()));
                        }
                    }
                }
            }
            data
        })
        .collect()
}

pub fn list_renders(storage: &Storage) -> Vec<Value> {
    let mut rows = Vec::new();
    for project in list_all_slim(
        storage,
        &["id", "name", "updated", "renders"],
        &["id", "title", "score", "start", "end"],
    ) {
        let Some(pid) = project.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Ok(directory) = project_dir(storage, pid) else {
            continue;
        };
        let directory = config::resolve_path(&directory);
        let empty: Vec<Value> = Vec::new();
        let clips = project
            .get("clips")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
        let renders = project
            .get("renders")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
        for render in renders {
            let Some(file) = render.get("file").and_then(Value::as_str) else {
                continue;
            };
            let path = config::resolve_path(&directory.join(file));
            if !path.starts_with(directory.join("renders")) {
                continue;
            }
            let clip = render
                .get("clip_id")
                .and_then(Value::as_str)
                .and_then(|cid| {
                    clips
                        .iter()
                        .find(|c| c.get("id").and_then(Value::as_str) == Some(cid))
                });
            let mut row: Map<String, Value> = render.as_object().cloned().unwrap_or_default();
            row.insert("project_id".into(), json!(pid));
            row.insert(
                "project_name".into(),
                project.get("name").cloned().unwrap_or(Value::Null),
            );
            row.insert(
                "title".into(),
                clip.and_then(|c| c.get("title"))
                    .filter(|t| !t.is_null() && t.as_str() != Some(""))
                    .cloned()
                    .unwrap_or_else(|| json!("Deleted clip")),
            );
            row.insert(
                "score".into(),
                clip.and_then(|c| c.get("score"))
                    .cloned()
                    .unwrap_or_else(|| json!(0)),
            );
            let duration = render.get("duration").cloned().unwrap_or_else(|| {
                let end = clip
                    .and_then(|c| c.get("end"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let start = clip
                    .and_then(|c| c.get("start"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                json!((end - start).max(0.0))
            });
            row.insert("duration".into(), duration);
            row.insert("path".into(), json!(config::path_str(&path)));
            row.insert("exists".into(), json!(path.is_file()));
            row.insert("editable".into(), json!(clip.is_some()));
            rows.push(Value::Object(row));
        }
    }
    rows
}

#[derive(Default)]
struct SweepCounts {
    removed_files: u64,
    removed_dirs: u64,
    freed_bytes: u64,
    skipped: u64,
}

impl SweepCounts {
    fn add_file(&mut self, path: &Path) {
        let (files, bytes, skipped) = storage::unlink_counted(path);
        self.removed_files += files;
        self.freed_bytes += bytes;
        self.skipped += skipped;
    }
    fn add_dir(&mut self, path: &Path) {
        let (files, dirs, bytes, skipped) = storage::remove_dir_counted(path);
        self.removed_files += files;
        self.removed_dirs += dirs;
        self.freed_bytes += bytes;
        self.skipped += skipped;
    }
}

/// Padanan `create` project.py: probe, metadata, owned = pindah file
/// ke folder project, thumb 10% best-effort.
pub fn create(
    storage: &Storage,
    source_path: &Path,
    original: &str,
    name: Option<&str>,
    owned: bool,
) -> Result<Value> {
    let source_path = config::resolve_path(source_path);
    if !source_path.is_file() {
        return Err(Error::NotFound);
    }
    let info = crate::media::probe(&source_path)?;
    let now = config::now_iso();
    let pid = crate::pipeline::random_hex(6);
    let stem = source_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut data = json!({
        "id": pid,
        "name": name.unwrap_or(&stem),
        "created": now,
        "updated": now,
        "status": "new",
        "error": "",
        "source": {
            "path": config::path_str(&source_path),
            "original": original,
            "duration": info.duration,
            "width": info.width,
            "height": info.height,
            "owned": owned,
        },
        "language": "",
        "languages": [],
        "options": {},
        "style": {"max_words": 1, "case": "as"},
        "clips": [],
        "renders": [],
        "post_tags": [],
        "post_source": [],
    });
    let directory = {
        let _guard = lock();
        let directory = project_dir(storage, &pid)?;
        std::fs::create_dir_all(directory.parent().unwrap_or(&directory))
            .map_err(|e| Error::io(&directory, &e))?;
        std::fs::create_dir(&directory).map_err(|e| Error::io(&directory, &e))?;
        let suffix = source_path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        let destination = directory.join(format!("source{suffix}"));
        let outcome = (|| -> Result<()> {
            if owned {
                move_file(&source_path, &destination)?;
                data["source"]["path"] =
                    json!(config::path_str(&config::resolve_path(&destination)));
            }
            save_unlocked(storage, &mut data)?;
            Ok(())
        })();
        if let Err(error) = outcome {
            if owned && destination.exists() && !source_path.exists() {
                let _ = move_file(&destination, &source_path);
            }
            let _ = std::fs::remove_dir_all(&directory);
            return Err(error);
        }
        directory
    };
    // Thumb best-effort sama asli (timeout 30, gagal diam).
    if let Ok(ffmpeg) = config::ffmpeg() {
        let thumb = directory.join("thumb.jpg");
        let args: Vec<std::ffi::OsString> = vec![
            ffmpeg.into_os_string(),
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-y".into(),
            "-ss".into(),
            format!("{}", info.duration * 0.1).into(),
            "-i".into(),
            data["source"]["path"].as_str().unwrap_or("").into(),
            "-frames:v".into(),
            "1".into(),
            "-vf".into(),
            "scale=480:-1".into(),
            thumb.clone().into_os_string(),
        ];
        let _ = crate::media::run_quiet(&args);
    }
    Ok(data)
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Beda filesystem: copy stream + hapus sumber.
            let mut source = std::fs::File::open(from).map_err(|e| Error::io(from, &e))?;
            let mut dest = std::fs::File::create(to).map_err(|e| Error::io(to, &e))?;
            std::io::copy(&mut source, &mut dest).map_err(|e| Error::io(to, &e))?;
            dest.sync_all().map_err(|e| Error::io(to, &e))?;
            drop(dest);
            drop(source);
            std::fs::remove_file(from).map_err(|e| Error::io(from, &e))
        }
    }
}

/// Padanan `sweep` project.py.
pub fn sweep(
    storage: &Storage,
    active_pids: &BTreeSet<String>,
    clean_temp: bool,
    clean_renders: bool,
    clean_cutouts: bool,
    clean_cache: bool,
) -> Value {
    let _guard = lock();
    let root = projects_dir(storage);
    let mut counts = SweepCounts::default();
    let mut valid_pids: BTreeSet<String> = BTreeSet::new();

    let entries: Vec<PathBuf> = std::fs::read_dir(&root)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    for directory in entries {
        if !directory.is_dir() {
            continue;
        }
        let pid = directory
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if active_pids.contains(&pid) {
            counts.skipped += 1;
            valid_pids.insert(pid);
            continue;
        }
        if !directory.join("project.json").exists() {
            if pid.starts_with(".migrate-") && !clean_temp {
                continue;
            }
            if clean_temp || clean_renders {
                counts.add_dir(&directory);
            }
            continue;
        }
        valid_pids.insert(pid.clone());
        let data: Value = match std::fs::read_to_string(directory.join("project.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
        {
            Some(data) => data,
            None => continue,
        };
        let renders = directory.join("renders");
        if clean_temp {
            for path in glob_dir(&renders) {
                let name = file_name(&path);
                if name.starts_with("fonts-") && path.is_dir() {
                    counts.add_dir(&path);
                } else if (name.contains(".partial.") && path.is_file())
                    || (name.starts_with("graph-") && name.ends_with(".tmp"))
                {
                    counts.add_file(&path);
                }
            }
            for path in walk_files(&directory) {
                let name = file_name(&path);
                if name.ends_with(".tmp") || name.ends_with(".part") {
                    counts.add_file(&path);
                }
            }
        }
        let referenced_renders: BTreeSet<PathBuf> = data
            .get("renders")
            .and_then(Value::as_array)
            .map(|renders| {
                renders
                    .iter()
                    .filter_map(|item| item.get("file").and_then(Value::as_str))
                    .map(|file| config::resolve_path(&directory.join(file)))
                    .collect()
            })
            .unwrap_or_default();
        if clean_renders {
            for path in glob_dir(&renders) {
                let suffix = path
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                    .unwrap_or_default();
                if ![".mp4", ".webm", ".mov", ".mkv"].contains(&suffix.as_str()) {
                    continue;
                }
                if !referenced_renders.contains(&config::resolve_path(&path)) {
                    counts.add_file(&path);
                }
            }
        }
        if clean_cutouts {
            let cutouts = directory.join("cutouts");
            if cutouts.is_dir() {
                let mut referenced: BTreeSet<PathBuf> = BTreeSet::new();
                if let Some(clips) = data.get("clips").and_then(Value::as_array) {
                    for clip in clips {
                        if let Some(overlays) = clip.get("overlays").and_then(Value::as_array) {
                            for overlay in overlays {
                                if let Some(path) = overlay.get("path").and_then(Value::as_str) {
                                    referenced.insert(config::resolve_path(Path::new(path)));
                                }
                            }
                        }
                    }
                }
                for path in glob_dir(&cutouts) {
                    if !path.is_file() {
                        continue;
                    }
                    let name = file_name(&path);
                    if name.ends_with(".partial.webm")
                        || name.ends_with(".log")
                        || (name.to_lowercase().ends_with(".webm")
                            && !referenced.contains(&config::resolve_path(&path)))
                    {
                        counts.add_file(&path);
                    }
                }
            }
        }
        if clean_cache {
            let cids: BTreeSet<String> = data
                .get("clips")
                .and_then(Value::as_array)
                .map(|clips| {
                    clips
                        .iter()
                        .filter_map(|c| c.get("id").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let mut valid_render_thumbs: BTreeSet<String> = BTreeSet::new();
            for render_path in &referenced_renders {
                if let Ok(meta) = std::fs::metadata(render_path) {
                    if meta.is_file() {
                        let mtime_ns = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_nanos() as i128)
                            .unwrap_or(0);
                        let key = sha256_hex(
                            format!(
                                "{}:{}:{}",
                                config::path_str(render_path),
                                mtime_ns,
                                meta.len()
                            )
                            .as_bytes(),
                        );
                        valid_render_thumbs.insert(format!("render-{}.jpg", &key[..24]));
                    }
                }
            }
            let mut bases = vec![storage.project_cache_dir(&pid)];
            if !bases.contains(&directory) {
                bases.push(directory.clone());
            }
            for base in bases {
                for kind in ["thumbs", "strips", "waves"] {
                    for path in glob_dir(&base.join(kind)) {
                        if !path.is_file() {
                            continue;
                        }
                        let name = file_name(&path);
                        if kind == "thumbs" && name.starts_with("render-") {
                            if !valid_render_thumbs.contains(&name) {
                                counts.add_file(&path);
                            }
                            continue;
                        }
                        let owner = name.split('-').next().unwrap_or("");
                        if !cids.contains(owner) {
                            counts.add_file(&path);
                        }
                    }
                }
            }
        }
    }
    if clean_cache {
        let cache_root = storage.cache_dir().join("projects");
        if cache_root.is_dir() {
            for path in glob_dir(&cache_root) {
                let name = file_name(&path);
                if active_pids.contains(&name) {
                    continue;
                }
                if path.is_dir() && !valid_pids.contains(&name) {
                    counts.add_dir(&path);
                }
            }
        }
    }
    json!({
        "removed_files": counts.removed_files,
        "removed_dirs": counts.removed_dirs,
        "freed_bytes": counts.freed_bytes,
        "skipped": counts.skipped
    })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn glob_dir(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for path in glob_dir(&current) {
            if path.is_dir() && !path.is_symlink() {
                stack.push(path);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
    out
}

/// SHA-256 tangan (tanpa dep) untuk kunci thumbnail render sweep.
pub fn sha256_hex(data: &[u8]) -> String {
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
    let mut h: [u32; 8] = [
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
    for chunk in message.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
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
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, value) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(value);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_dir;

    fn sample_project(pid: &str, updated: &str) -> Value {
        json!({
            "id": pid, "name": "Contoh", "created": "2026-01-01", "updated": updated,
            "status": "ready", "error": "",
            "source": {"path": "/x/source.mp4", "original": "source.mp4",
                       "duration": 10, "width": 640, "height": 360, "owned": false},
            "language": "id", "languages": ["id"], "options": {},
            "style": {"max_words": 1, "case": "as"},
            "clips": [{"id": "clip11223344", "start": 0, "end": 5, "title": "C1"}],
            "renders": [{"id": "rend11223344", "clip_id": "clip11223344",
                         "file": "renders/kept.mp4", "format": "9:16", "lang": "id",
                         "created": "2026-01-02T00:00:00+00:00"}],
            "post_tags": [], "post_source": []
        })
    }

    #[test]
    fn pid_validation() {
        assert!(validate_pid("abc123def456").is_ok());
        for bad in [
            "",
            "abc12",
            "ABC123def456",
            "abc-123def45",
            "a".repeat(17).as_str(),
        ] {
            assert!(validate_pid(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn project_list_get_patch_delete_tempdir() {
        let dir = temp_dir("project");
        let storage = Storage::at(dir.clone());
        let pid = "abc123def456";
        let p_dir = storage.projects_dir().join(pid);
        std::fs::create_dir_all(p_dir.join("renders")).unwrap();
        std::fs::write(p_dir.join("renders").join("kept.mp4"), b"render").unwrap();
        config::write_json_atomic(
            &p_dir.join("project.json"),
            &sample_project(pid, "2026-01-01"),
        )
        .unwrap();
        // Project kedua lebih baru -> urutan list desc updated.
        let pid2 = "def456abc123";
        let p2 = storage.projects_dir().join(pid2);
        std::fs::create_dir_all(&p2).unwrap();
        config::write_json_atomic(
            &p2.join("project.json"),
            &sample_project(pid2, "2026-02-01"),
        )
        .unwrap();

        let listed = list_all(&storage);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0]["id"], pid2);

        let loaded = load(&storage, pid).unwrap();
        assert_eq!(loaded["name"], "Contoh");

        let renders = list_renders(&storage);
        assert_eq!(renders.len(), 2);
        assert_eq!(renders[1]["title"], "C1");
        assert_eq!(renders[1]["exists"], true);
        assert_eq!(renders[1]["duration"], 5.0);

        let updated = update(&storage, pid, |p| {
            p["name"] = json!("Diganti");
            Ok(())
        })
        .unwrap();
        assert_eq!(updated["name"], "Diganti");
        assert_ne!(updated["updated"], "2026-01-01");
        // Id tidak boleh berubah.
        assert!(update(&storage, pid, |p| {
            p["id"] = json!("lain12345678");
            Ok(())
        })
        .is_err());

        delete(&storage, pid).unwrap();
        assert!(!p_dir.exists());
        assert!(matches!(load(&storage, pid), Err(Error::NotFound)));
    }

    #[test]
    fn style_uppercase_migration() {
        let dir = temp_dir("project-style");
        let storage = Storage::at(dir);
        let pid = "abc123def456";
        let p_dir = storage.projects_dir().join(pid);
        std::fs::create_dir_all(&p_dir).unwrap();
        let mut project = sample_project(pid, "2026-01-01");
        project["style"] = json!({"uppercase": true});
        project["clips"][0]["style"] = json!({"uppercase": false});
        config::write_json_atomic(&p_dir.join("project.json"), &project).unwrap();
        let loaded = load(&storage, pid).unwrap();
        assert_eq!(loaded["style"]["case"], "upper");
        assert!(loaded["style"].get("uppercase").is_none());
        assert_eq!(loaded["clips"][0]["style"]["case"], "as");
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
