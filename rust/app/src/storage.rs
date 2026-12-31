//! Padanan `clipx/storage.py`: layout portable/standar/isolated,
//! storage.json atomic, validate_dir_path, summary/status, cleanup,
//! migrate_legacy, accessor folder.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::config::{self, Error, Result};

pub const STORAGE_FILE: &str = "storage.json";
pub const STORAGE_KEYS: [&str; 6] = [
    "data_dir",
    "projects_dir",
    "exports_dir",
    "models_dir",
    "cache_dir",
    "temp_dir",
];

#[derive(Debug, Clone)]
pub struct Storage {
    config_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub config: PathBuf,
    pub data: PathBuf,
    pub projects: PathBuf,
    pub exports: Option<PathBuf>,
    pub recommended_exports: PathBuf,
    pub models: PathBuf,
    pub cache: PathBuf,
    pub temp: PathBuf,
}

#[allow(dead_code)] // accessor lengkap storage.py, sebagian wave berikut
impl Storage {
    pub fn from_env() -> Self {
        Storage {
            config_dir: config::app_dir(),
        }
    }

    pub fn at(config_dir: PathBuf) -> Self {
        Storage { config_dir }
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    fn is_isolated(&self) -> bool {
        self.config_dir != config::default_app_dir()
            || std::env::var_os("CLIPX_HOME").is_some_and(|v| !v.is_empty())
    }

    pub fn load_config(&self) -> Map<String, Value> {
        let mut base = Map::new();
        for key in STORAGE_KEYS {
            base.insert(key.to_string(), json!(""));
        }
        let path = self.config_dir.join(STORAGE_FILE);
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(&text) {
                for key in STORAGE_KEYS {
                    if let Some(value) = raw.get(key).and_then(Value::as_str) {
                        base.insert(key.to_string(), json!(value.trim()));
                    }
                }
            }
        }
        base
    }

    fn cfg_str<'a>(&self, cfg: &'a Map<String, Value>, key: &str) -> &'a str {
        cfg.get(key).and_then(Value::as_str).unwrap_or("")
    }

    fn mode(&self, cfg: &Map<String, Value>) -> &'static str {
        if !self.cfg_str(cfg, "data_dir").is_empty() {
            "custom"
        } else if std::env::var("CLIPX_DATA_DIR").is_ok_and(|v| !v.trim().is_empty()) {
            "env"
        } else if self.is_isolated() {
            "isolated"
        } else if config::is_portable_mode() {
            "portable"
        } else if recommended_non_system_drive().is_some() {
            "auto_non_system"
        } else {
            "default"
        }
    }

    pub fn layout(&self) -> Layout {
        self.resolve_layout(&self.load_config())
    }

    fn resolve_layout(&self, cfg: &Map<String, Value>) -> Layout {
        let cfg_dir = self.config_dir.clone();
        let data_dir_cfg = self.cfg_str(cfg, "data_dir");
        let env_data = std::env::var("CLIPX_DATA_DIR").unwrap_or_default();
        let base_data = if !data_dir_cfg.is_empty() {
            PathBuf::from(data_dir_cfg)
        } else if !env_data.trim().is_empty() {
            PathBuf::from(env_data.trim())
        } else if self.is_isolated() || config::is_portable_mode() {
            cfg_dir.clone()
        } else if let Some(drive) = recommended_non_system_drive() {
            drive.join("ClieppData")
        } else {
            cfg_dir.clone()
        };
        let pick = |key: &str, fallback: PathBuf| -> PathBuf {
            let value = self.cfg_str(cfg, key);
            if value.is_empty() {
                fallback
            } else {
                PathBuf::from(value)
            }
        };
        let exports_raw = {
            let configured = self.cfg_str(cfg, "exports_dir");
            if !configured.is_empty() {
                configured.to_string()
            } else {
                std::env::var("CLIPX_OUTPUT_DIR")
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            }
        };
        Layout {
            projects: pick("projects_dir", base_data.join("projects")),
            exports: if exports_raw.is_empty() {
                None
            } else {
                Some(PathBuf::from(exports_raw))
            },
            recommended_exports: base_data.join("exports"),
            models: pick("models_dir", base_data.join("models")),
            cache: pick("cache_dir", base_data.join("cache")),
            temp: pick("temp_dir", base_data.join("temp")),
            config: cfg_dir,
            data: base_data,
        }
    }

    fn check_safe_layout(&self, layout: &Layout) -> Result<()> {
        let mut protected = vec![
            layout.config.clone(),
            layout.projects.clone(),
            layout.models.clone(),
        ];
        if let Some(exports) = &layout.exports {
            protected.push(exports.clone());
        }
        for (wipe_key, wipe_path) in [("cache", &layout.cache), ("temp", &layout.temp)] {
            let wipe_resolved = config::resolve_path(wipe_path);
            for perm in &protected {
                let perm_resolved = config::resolve_path(perm);
                if wipe_resolved == perm_resolved || perm_resolved.starts_with(&wipe_resolved) {
                    return Err(Error::value(format!(
                        "{wipe_key}_dir ({}) cannot equal or contain permanent folder ({})",
                        config::path_str(&wipe_resolved),
                        config::path_str(&perm_resolved)
                    )));
                }
            }
        }
        if config::resolve_path(&layout.projects) == config::resolve_path(&layout.models) {
            return Err(Error::value(
                "projects_dir and models_dir must be separate folders",
            ));
        }
        Ok(())
    }

    /// Padanan `save_storage_config`: validasi, buat folder, persist.
    pub fn save_config(&self, patch: &Map<String, Value>) -> Result<Map<String, Value>> {
        let current = self.load_config();
        let unknown: Vec<&String> = patch
            .keys()
            .filter(|k| !STORAGE_KEYS.contains(&k.as_str()))
            .collect();
        if !unknown.is_empty() {
            let mut names: Vec<String> = unknown.iter().map(|k| k.to_string()).collect();
            names.sort();
            return Err(Error::value(format!(
                "Unknown storage keys: {}",
                names.join(", ")
            )));
        }
        let mut candidate = current;
        for key in STORAGE_KEYS {
            if let Some(value) = patch.get(key) {
                if value.is_null() {
                    continue;
                }
                let Some(text) = value.as_str() else {
                    return Err(Error::value("Directory path must be a string"));
                };
                candidate.insert(key.to_string(), json!(validate_dir_path(text, true)?));
            }
        }
        let layout = self.resolve_layout(&candidate);
        self.check_safe_layout(&layout)?;
        for dir in [
            &layout.projects,
            &layout.models,
            &layout.cache,
            &layout.temp,
        ] {
            std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, &e))?;
        }
        if let Some(exports) = &layout.exports {
            std::fs::create_dir_all(exports).map_err(|e| Error::io(exports, &e))?;
        }
        config::write_json_atomic(
            &self.config_dir.join(STORAGE_FILE),
            &Value::Object(candidate.clone()),
        )?;
        if patch.get("exports_dir").is_some_and(|v| !v.is_null()) {
            let value = candidate["exports_dir"].as_str().unwrap_or("").to_string();
            config::save_env_at(
                &self.config_dir.join(".env"),
                &[("CLIPX_OUTPUT_DIR".to_string(), value)],
            )?;
        }
        Ok(candidate)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.layout().data
    }
    pub fn projects_dir(&self) -> PathBuf {
        self.layout().projects
    }
    pub fn exports_dir(&self) -> Option<PathBuf> {
        self.layout().exports
    }
    pub fn recommended_exports_dir(&self) -> PathBuf {
        self.layout().recommended_exports
    }
    pub fn models_dir(&self) -> PathBuf {
        self.layout().models
    }
    pub fn whisper_models_dir(&self) -> PathBuf {
        self.models_dir().join("whisper")
    }
    pub fn vision_models_dir(&self) -> PathBuf {
        self.models_dir().join("vision")
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.layout().cache
    }
    pub fn project_cache_dir(&self, pid: &str) -> PathBuf {
        self.cache_dir().join("projects").join(pid)
    }
    pub fn sfx_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("builtin-sfx")
    }
    pub fn outro_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("generated-outros")
    }
    pub fn temp_dir(&self) -> PathBuf {
        self.layout().temp
    }

    pub fn temp_subdir(&self, name: &str) -> Result<PathBuf> {
        let valid = (1..=32).contains(&name.len())
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !valid {
            return Err(Error::value(format!(
                "Invalid temp subdirectory name: {name}"
            )));
        }
        let target = self.temp_dir().join(name);
        std::fs::create_dir_all(&target).map_err(|e| Error::io(&target, &e))?;
        Ok(target)
    }

    pub fn effective_whisper_dir(&self) -> PathBuf {
        for (name, suffix) in [
            ("WHISPER_DIR", None),
            ("HF_HUB_CACHE", None),
            ("HF_HOME", Some("hub")),
        ] {
            if let Ok(value) = std::env::var(name) {
                let value = value.trim();
                if !value.is_empty() {
                    let path = PathBuf::from(value);
                    return match suffix {
                        Some(part) => path.join(part),
                        None => path,
                    };
                }
            }
        }
        // config.py:33 setdefault HF_HOME=APP_DIR/cache/hf, jadi
        // effective default = APP_DIR/cache/hf/hub (rekaman HTTP asli).
        self.config_dir.join("cache").join("hf").join("hub")
    }

    pub fn summary(&self) -> Value {
        let cfg = self.load_config();
        let layout = self.resolve_layout(&cfg);
        json!({
            "mode": self.mode(&cfg),
            "config_dir": config::path_str(&layout.config),
            "data_dir": config::path_str(&layout.data),
            "projects_dir": config::path_str(&layout.projects),
            "exports_dir": layout.exports.as_ref().map(|p| config::path_str(p)).unwrap_or_default(),
            "recommended_exports_dir": config::path_str(&layout.recommended_exports),
            "models_dir": config::path_str(&layout.models),
            "whisper_models_dir": config::path_str(&self.effective_whisper_dir()),
            "vision_models_dir": config::path_str(&self.vision_models_dir()),
            "cache_dir": config::path_str(&layout.cache),
            "temp_dir": config::path_str(&layout.temp)
        })
    }

    pub fn status(&self) -> Value {
        let cfg = self.load_config();
        let layout = self.resolve_layout(&cfg);
        let whisper_path = self.effective_whisper_dir();
        let vision_path = self.vision_models_dir();
        let specs: Vec<(&str, Option<PathBuf>, bool, &str, &str)> = vec![
            (
                "config",
                Some(layout.config.clone()),
                true,
                "config",
                "Konfigurasi ringan (.env, branding, preset, updater)",
            ),
            (
                "projects",
                Some(layout.projects.clone()),
                false,
                "permanent",
                "Project permanen (metadata, transkrip, video sumber, hasil render)",
            ),
            (
                "exports",
                layout.exports.clone(),
                false,
                "permanent",
                "Folder tujuan salinan ekspor akhir (opsional)",
            ),
            (
                "models_whisper",
                Some(whisper_path),
                false,
                "permanent",
                "Model Whisper untuk transkrip AI",
            ),
            (
                "models_vision",
                Some(vision_path),
                false,
                "permanent",
                "Model deteksi wajah & background cutout",
            ),
            (
                "cache",
                Some(layout.cache.clone()),
                true,
                "cache",
                "Cache sementara yang aman dihapus (thumbnail, filmstrip, waveform, SFX cache)",
            ),
            (
                "temp",
                Some(layout.temp.clone()),
                true,
                "temp",
                "File scratch sementara (unduhan yt-dlp, audio ekstraksi, staging update)",
            ),
        ];
        let mut folders = Map::new();
        let mut reclaimable: u64 = 0;
        let mut total: u64 = 0;
        let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
        for (key, path, cleanable, role, description) in specs {
            let (bytes, files) = match (&path, key) {
                (Some(path), "config") => top_level_stats(path),
                (Some(path), _) => dir_stats(path),
                (None, _) => (0, 0),
            };
            folders.insert(
                key.to_string(),
                json!({
                    "path": path.as_ref().map(|p| config::path_str(p)).unwrap_or_default(),
                    "persistence": role,
                    "cleanable": cleanable,
                    "bytes": bytes,
                    "file_count": files,
                    "description": description
                }),
            );
            if let Some(path) = &path {
                let resolved = config::resolve_path(path);
                if seen.insert(resolved) {
                    total += bytes;
                    if role == "cache" || role == "temp" {
                        reclaimable += bytes;
                    }
                }
            }
        }
        let breakdown = project_breakdown(&layout.projects);
        let legacy = legacy_status(&layout.config, &layout.data);
        reclaimable += breakdown["legacy_cache_bytes"].as_u64().unwrap_or(0);
        json!({
            "mode": self.mode(&cfg),
            "summary": self.summary(),
            "config": Value::Object(cfg),
            "drives": list_drives(),
            "folders": Value::Object(folders),
            "project_breakdown": breakdown,
            "legacy": legacy,
            "total_bytes": total,
            "reclaimable_bytes": reclaimable
        })
    }

    /// Padanan `cleanup` storage.py.
    pub fn cleanup(
        &self,
        targets: Option<Vec<String>>,
        active_pids: &BTreeSet<String>,
        active_job_ids: &BTreeSet<String>,
    ) -> Result<Value> {
        const ALLOWED: [&str; 6] = [
            "temp",
            "cache",
            "orphan_cutouts",
            "orphan_renders",
            "updates",
            "legacy_cache",
        ];
        let mut selected: Vec<String> = Vec::new();
        for target in targets.unwrap_or_else(|| {
            vec![
                "temp".into(),
                "cache".into(),
                "orphan_cutouts".into(),
                "orphan_renders".into(),
            ]
        }) {
            if !selected.contains(&target) {
                selected.push(target);
            }
        }
        let bad: Vec<&String> = selected
            .iter()
            .filter(|t| !ALLOWED.contains(&t.as_str()))
            .collect();
        if !bad.is_empty() {
            return Err(Error::value(format!(
                "Unknown cleanup target: {}",
                bad.iter()
                    .map(|t| t.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        let has = |name: &str| selected.iter().any(|t| t == name);
        let mut counts = Counts::default();
        let temp = self.temp_dir();
        if has("temp") && temp.is_dir() {
            let imports = temp.join("imports");
            if imports.is_dir() {
                for child in read_dir_paths(&imports) {
                    let name = file_name(&child);
                    if active_job_ids.contains(&name) {
                        counts.skipped += 1;
                        continue;
                    }
                    counts.add_path(&child);
                }
            }
            for sub in ["asr", "media"] {
                let sub_path = temp.join(sub);
                if sub_path.is_dir() {
                    for child in read_dir_paths(&sub_path) {
                        counts.add_path(&child);
                    }
                }
            }
            for stray in read_dir_paths(&temp) {
                let name = file_name(&stray);
                if stray.is_file() && (name.ends_with(".tmp") || name.ends_with(".part")) {
                    counts.add_file(&stray);
                }
            }
        }
        if has("updates") {
            let mut seen = BTreeSet::new();
            for root in [temp.join("updates"), self.config_dir.join("updates")] {
                let resolved = config::resolve_path(&root);
                if !seen.insert(resolved) || !root.is_dir() {
                    continue;
                }
                for child in read_dir_paths(&root) {
                    if ["apply.log", "apply-error.txt"].contains(&file_name(&child).as_str()) {
                        continue;
                    }
                    counts.add_path(&child);
                }
            }
        }
        if has("cache") {
            let cache = self.cache_dir();
            let project_caches = cache.join("projects");
            if project_caches.is_dir() {
                for child in read_dir_paths(&project_caches) {
                    if active_pids.contains(&file_name(&child)) {
                        counts.skipped += 1;
                        continue;
                    }
                    counts.add_path(&child);
                }
            }
            for sub in ["builtin-sfx", "generated-outros"] {
                let target = cache.join(sub);
                if target.is_dir() {
                    counts.add_dir(&target);
                }
            }
            let projects_root = self.projects_dir();
            if projects_root.is_dir() {
                for project_dir in read_dir_paths(&projects_root) {
                    if !project_dir.is_dir() || active_pids.contains(&file_name(&project_dir)) {
                        continue;
                    }
                    for kind in ["thumbs", "strips", "waves"] {
                        let kind_dir = project_dir.join(kind);
                        if kind_dir.is_dir() {
                            counts.add_dir(&kind_dir);
                        }
                    }
                }
            }
        }
        if has("legacy_cache")
            && config::resolve_path(&self.config_dir) != config::resolve_path(&self.data_dir())
        {
            for name in ["imports", "builtin-sfx", "generated-outros", "updates"] {
                let legacy = self.config_dir.join(name);
                if legacy.is_dir() {
                    counts.add_dir(&legacy);
                }
            }
        }
        let sweep = crate::project::sweep(
            self,
            active_pids,
            has("temp"),
            has("orphan_renders"),
            has("orphan_cutouts"),
            has("cache"),
        );
        counts.removed_files += sweep["removed_files"].as_u64().unwrap_or(0);
        counts.removed_dirs += sweep["removed_dirs"].as_u64().unwrap_or(0);
        counts.freed_bytes += sweep["freed_bytes"].as_u64().unwrap_or(0);
        counts.skipped += sweep["skipped"].as_u64().unwrap_or(0);
        Ok(json!({
            "targets": selected,
            "removed_files": counts.removed_files,
            "removed_dirs": counts.removed_dirs,
            "freed_bytes": counts.freed_bytes,
            "skipped": counts.skipped
        }))
    }

    /// Padanan `migrate_legacy` storage.py (sumber = config_dir).
    pub fn migrate_legacy(
        &self,
        include_projects: bool,
        include_models: bool,
        cleanup_legacy_cache: bool,
    ) -> Result<Value> {
        let src_root = config::resolve_path(&self.config_dir);
        let dst_data = config::resolve_path(&self.data_dir());
        let dst_projects = config::resolve_path(&self.projects_dir());
        let dst_vision = config::resolve_path(&self.vision_models_dir());
        if src_root == dst_data && config::resolve_path(&src_root.join("projects")) == dst_projects
        {
            return Err(Error::value(
                "Source legacy directory matches current storage location",
            ));
        }
        let mut migrated_projects = 0u64;
        let mut skipped_projects = 0u64;
        let mut migrated_models = 0u64;
        let mut freed_bytes = 0u64;
        let mut errors: Vec<String> = Vec::new();

        let legacy_projects = src_root.join("projects");
        if include_projects
            && legacy_projects.is_dir()
            && config::resolve_path(&legacy_projects) != dst_projects
        {
            std::fs::create_dir_all(&dst_projects).map_err(|e| Error::io(&dst_projects, &e))?;
            let mut old_dirs = read_dir_paths(&legacy_projects);
            old_dirs.sort();
            for old_dir in old_dirs {
                if !old_dir.is_dir() || file_name(&old_dir).starts_with('.') {
                    continue;
                }
                if !old_dir.join("project.json").is_file() {
                    continue;
                }
                let pid = file_name(&old_dir);
                let final_dir = dst_projects.join(&pid);
                if final_dir.exists() {
                    skipped_projects += 1;
                    continue;
                }
                let stage_dir = dst_projects.join(format!(".migrate-{pid}"));
                let _ = std::fs::remove_dir_all(&stage_dir);
                let attempt = (|| -> std::result::Result<u64, String> {
                    let (old_size, _) = dir_stats(&old_dir);
                    copy_tree_filtered(&old_dir, &stage_dir)
                        .map_err(|e| format!("{}: {e}", old_dir.display()))?;
                    let meta_text = std::fs::read_to_string(stage_dir.join("project.json"))
                        .map_err(|e| e.to_string())?;
                    let mut meta: Value =
                        serde_json::from_str(&meta_text).map_err(|e| e.to_string())?;
                    rewrite_migrated_paths(&mut meta, &old_dir, &final_dir);
                    config::write_json_atomic(&stage_dir.join("project.json"), &meta)
                        .map_err(|e| e.to_string())?;
                    std::fs::rename(&stage_dir, &final_dir).map_err(|e| {
                        format!("{} -> {}: {e}", stage_dir.display(), final_dir.display())
                    })?;
                    if !final_dir.join("project.json").is_file() {
                        return Err("Migrated project verification failed".to_string());
                    }
                    let _ = std::fs::remove_dir_all(&old_dir);
                    Ok(if old_dir.exists() { 0 } else { old_size })
                })();
                match attempt {
                    Ok(freed) => {
                        freed_bytes += freed;
                        migrated_projects += 1;
                    }
                    Err(message) => {
                        let _ = std::fs::remove_dir_all(&stage_dir);
                        errors.push(format!("project {pid}: {message}"));
                    }
                }
            }
            if legacy_projects.is_dir()
                && std::fs::read_dir(&legacy_projects)
                    .map(|mut entries| entries.next().is_none())
                    .unwrap_or(false)
            {
                let _ = std::fs::remove_dir(&legacy_projects);
            }
        }

        let legacy_models = src_root.join("models");
        if include_models
            && legacy_models.is_dir()
            && config::resolve_path(&legacy_models) != dst_vision
        {
            std::fs::create_dir_all(&dst_vision).map_err(|e| Error::io(&dst_vision, &e))?;
            for model_file in read_dir_paths(&legacy_models) {
                let suffix = model_file
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                    .unwrap_or_default();
                if !model_file.is_file() || ![".onnx", ".tflite"].contains(&suffix.as_str()) {
                    continue;
                }
                let name = file_name(&model_file);
                let target = dst_vision.join(&name);
                let attempt = (|| -> std::io::Result<u64> {
                    let size = std::fs::metadata(&model_file)?.len();
                    if target.is_file() && std::fs::metadata(&target)?.len() == size {
                        std::fs::remove_file(&model_file)?;
                    } else {
                        let part = dst_vision.join(format!(".{name}.part"));
                        std::fs::copy(&model_file, &part)?;
                        std::fs::rename(&part, &target)?;
                        std::fs::remove_file(&model_file)?;
                    }
                    Ok(size)
                })();
                match attempt {
                    Ok(size) => {
                        freed_bytes += size;
                        migrated_models += 1;
                    }
                    Err(error) => errors.push(format!("model {name}: {error}")),
                }
            }
            if legacy_models.is_dir()
                && std::fs::read_dir(&legacy_models)
                    .map(|mut entries| entries.next().is_none())
                    .unwrap_or(false)
            {
                let _ = std::fs::remove_dir(&legacy_models);
            }
        }

        if cleanup_legacy_cache && src_root != dst_data {
            for name in ["imports", "builtin-sfx", "generated-outros"] {
                let target = src_root.join(name);
                if target.is_dir() {
                    let (_, _, bytes, _) = remove_dir_counted(&target);
                    freed_bytes += bytes;
                }
            }
        }
        crate::project::clear_listing_cache();
        Ok(json!({
            "migrated_projects": migrated_projects,
            "skipped_projects": skipped_projects,
            "migrated_models": migrated_models,
            "freed_bytes": freed_bytes,
            "errors": errors
        }))
    }
}

#[derive(Default)]
struct Counts {
    removed_files: u64,
    removed_dirs: u64,
    freed_bytes: u64,
    skipped: u64,
}

impl Counts {
    fn add_file(&mut self, path: &Path) {
        let (files, bytes, skipped) = unlink_counted(path);
        self.removed_files += files;
        self.freed_bytes += bytes;
        self.skipped += skipped;
    }
    fn add_dir(&mut self, path: &Path) {
        let (files, dirs, bytes, skipped) = remove_dir_counted(path);
        self.removed_files += files;
        self.removed_dirs += dirs;
        self.freed_bytes += bytes;
        self.skipped += skipped;
    }
    fn add_path(&mut self, path: &Path) {
        if path.is_dir() && !path.is_symlink() {
            self.add_dir(path);
        } else {
            self.add_file(path);
        }
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn read_dir_paths(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

/// Padanan `_unlink_counted`: (removed_files, freed_bytes, skipped).
pub fn unlink_counted(path: &Path) -> (u64, u64, u64) {
    let size = std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .unwrap_or(0);
    match std::fs::remove_file(path) {
        Ok(()) => {
            if path.exists() {
                (0, 0, 1)
            } else {
                (1, size, 0)
            }
        }
        Err(_) => {
            // missing_ok: file sudah tidak ada bukan kegagalan, tapi
            // Python menghitungnya removed=1 (exists False sesudah).
            if !path.exists() && !path.is_symlink() {
                (1, size, 0)
            } else {
                (0, 0, 1)
            }
        }
    }
}

/// Padanan `_remove_dir_counted`: (files, dirs, bytes, skipped).
/// Direktori itu sendiri ikut terhapus.
pub fn remove_dir_counted(directory: &Path) -> (u64, u64, u64, u64) {
    if !directory.exists() {
        return (0, 0, 0, 0);
    }
    let (mut files, mut dirs, mut freed, mut skipped) = (0, 0, 0, 0);
    for item in read_dir_paths(directory) {
        if item.is_dir() && !item.is_symlink() {
            let (f, d, b, s) = remove_dir_counted(&item);
            files += f;
            dirs += d;
            freed += b;
            skipped += s;
            // remove_dir_counted sudah menghapus item; hitungan Python
            // menambah dirs sekali lagi di sini hanya bila rmdir sukses,
            // yang tidak terjadi sesudah rekursi. Samakan hasil akhir:
            // tiap direktori terhitung tepat sekali.
        } else {
            let (f, b, s) = unlink_counted(&item);
            files += f;
            freed += b;
            skipped += s;
        }
    }
    // Python diam bila rmdir gagal (pass), tidak menambah skipped.
    if std::fs::remove_dir(directory).is_ok() {
        dirs += 1;
    }
    (files, dirs, freed, skipped)
}

fn dir_stats(path: &Path) -> (u64, u64) {
    if !path.is_dir() {
        return (0, 0);
    }
    let (mut total, mut count) = (0u64, 0u64);
    let mut stack = vec![path.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in read_dir_paths(&current) {
            let Ok(meta) = std::fs::symlink_metadata(&entry) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry);
            } else if meta.is_file() {
                total += meta.len();
                count += 1;
            }
        }
    }
    (total, count)
}

fn top_level_stats(path: &Path) -> (u64, u64) {
    let (mut total, mut count) = (0u64, 0u64);
    if path.is_dir() {
        for entry in read_dir_paths(path) {
            if let Ok(meta) = std::fs::symlink_metadata(&entry) {
                if meta.is_file() {
                    total += meta.len();
                    count += 1;
                }
            }
        }
    }
    (total, count)
}

fn project_breakdown(root: &Path) -> Value {
    let mut breakdown = json!({
        "project_count": 0, "sources_bytes": 0, "renders_bytes": 0,
        "cutouts_bytes": 0, "metadata_bytes": 0, "legacy_cache_bytes": 0
    });
    if !root.is_dir() {
        return breakdown;
    }
    for directory in read_dir_paths(root) {
        if !directory.is_dir() || file_name(&directory).starts_with('.') {
            continue;
        }
        if directory.join("project.json").is_file() {
            breakdown["project_count"] =
                json!(breakdown["project_count"].as_u64().unwrap_or(0) + 1);
        }
        for item in read_dir_paths(&directory) {
            if item.is_file() {
                let size = std::fs::metadata(&item).map(|m| m.len()).unwrap_or(0);
                let key = if file_name(&item).starts_with("source.") {
                    "sources_bytes"
                } else {
                    "metadata_bytes"
                };
                breakdown[key] = json!(breakdown[key].as_u64().unwrap_or(0) + size);
            } else if item.is_dir() {
                let (size, _) = dir_stats(&item);
                let key = match file_name(&item).as_str() {
                    "renders" => Some("renders_bytes"),
                    "cutouts" => Some("cutouts_bytes"),
                    "thumbs" | "strips" | "waves" => Some("legacy_cache_bytes"),
                    _ => None,
                };
                if let Some(key) = key {
                    breakdown[key] = json!(breakdown[key].as_u64().unwrap_or(0) + size);
                }
            }
        }
    }
    breakdown
}

fn legacy_status(cfg_dir: &Path, data_root: &Path) -> Value {
    if config::resolve_path(cfg_dir) == config::resolve_path(data_root) || !cfg_dir.is_dir() {
        return json!({
            "exists": false, "path": config::path_str(cfg_dir),
            "bytes": 0, "project_count": 0, "items": []
        });
    }
    let mut items = Vec::new();
    let mut total = 0u64;
    let mut project_count = 0u64;
    for name in [
        "projects",
        "models",
        "builtin-sfx",
        "generated-outros",
        "imports",
        "updates",
    ] {
        let target = cfg_dir.join(name);
        if !target.is_dir() {
            continue;
        }
        let (size, files) = dir_stats(&target);
        if name == "projects" {
            project_count = read_dir_paths(&target)
                .iter()
                .filter(|d| d.is_dir() && d.join("project.json").is_file())
                .count() as u64;
        }
        if size > 0 || files > 0 || project_count > 0 {
            total += size;
            items.push(json!({"name": name, "bytes": size, "file_count": files}));
        }
    }
    json!({
        "exists": !items.is_empty(),
        "path": config::path_str(cfg_dir),
        "bytes": total,
        "project_count": project_count,
        "items": items
    })
}

fn system_protected_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let mut protected = vec![PathBuf::from(windir)];
        for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramData"] {
            if let Ok(value) = std::env::var(key) {
                let value = value.trim();
                if !value.is_empty() {
                    protected.push(PathBuf::from(value));
                }
            }
        }
        protected.iter().map(|p| config::resolve_path(p)).collect()
    } else {
        ["/usr", "/bin", "/sbin", "/etc", "/System"]
            .iter()
            .map(PathBuf::from)
            .collect()
    }
}

/// Padanan `validate_dir_path` storage.py.
pub fn validate_dir_path(raw: &str, allow_empty: bool) -> Result<String> {
    let text = raw.trim();
    if text.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err(Error::value("Invalid characters in directory path"));
    }
    if text.is_empty() {
        if allow_empty {
            return Ok(String::new());
        }
        return Err(Error::value("Directory path cannot be empty"));
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(Error::value(format!(
            "Directory must be an absolute path: {text}"
        )));
    }
    let resolved = config::resolve_path(path);
    if resolved.parent().is_none() || resolved.parent() == Some(resolved.as_path()) {
        return Err(Error::value(format!(
            "Cannot use drive or filesystem root directly: {}",
            config::path_str(&resolved)
        )));
    }
    for system in system_protected_dirs() {
        if resolved == system || resolved.starts_with(&system) {
            return Err(Error::value(format!(
                "Cannot store Cliepp data inside system folder: {}",
                config::path_str(&resolved)
            )));
        }
    }
    if resolved.exists() && !resolved.is_dir() {
        return Err(Error::value(format!(
            "Path exists and is not a directory: {}",
            config::path_str(&resolved)
        )));
    }
    Ok(config::path_str(&resolved))
}

fn copy_tree_filtered(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let name = file_name(&path);
        if ["thumbs", "strips", "waves"].contains(&name.as_str())
            || name.ends_with(".tmp")
            || name.ends_with(".part")
        {
            continue;
        }
        let target = destination.join(&name);
        if path.is_dir() && !path.is_symlink() {
            copy_tree_filtered(&path, &target)?;
        } else if path.is_file() {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

fn rewrite_migrated_paths(data: &mut Value, old_dir: &Path, new_dir: &Path) {
    let old_resolved = config::resolve_path(old_dir);
    let rewrite = |raw: &str| -> Option<String> {
        let resolved = config::resolve_path(Path::new(raw));
        resolved
            .strip_prefix(&old_resolved)
            .ok()
            .map(|relative| config::path_str(&config::resolve_path(&new_dir.join(relative))))
    };
    if let Some(source) = data.get_mut("source").and_then(Value::as_object_mut) {
        if let Some(path) = source
            .get("path")
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            if let Some(rewritten) = rewrite(&path) {
                source.insert("path".to_string(), json!(rewritten));
            }
        }
    }
    if let Some(clips) = data.get_mut("clips").and_then(Value::as_array_mut) {
        for clip in clips {
            if let Some(overlays) = clip.get_mut("overlays").and_then(Value::as_array_mut) {
                for overlay in overlays {
                    if let Some(path) = overlay
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                    {
                        if let Some(rewritten) = rewrite(&path) {
                            overlay["path"] = json!(rewritten);
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- Drives

pub fn list_drives() -> Value {
    if cfg!(windows) {
        return list_drives_windows();
    }
    let (total, free) = disk_usage(Path::new("/"));
    json!([{
        "letter": "/", "root": "/", "is_system": true,
        "total_bytes": total, "free_bytes": free, "recommended": false
    }])
}

fn disk_usage(path: &Path) -> (u64, u64) {
    // std tidak punya statvfs; df -k -P tersedia di Linux/macOS.
    let output = std::process::Command::new("df")
        .args(["-k", "-P"])
        .arg(path)
        .output();
    if let Ok(output) = output {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(line) = text.lines().nth(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 4 {
                let total = fields[1].parse::<u64>().unwrap_or(0) * 1024;
                let free = fields[3].parse::<u64>().unwrap_or(0) * 1024;
                return (total, free);
            }
        }
    }
    (0, 0)
}

#[cfg(windows)]
fn list_drives_windows() -> Value {
    // FFI kernel32 langsung, tanpa dep winapi.
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDriveStringsW(length: u32, buffer: *mut u16) -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetDiskFreeSpaceExW(
            root: *const u16,
            free_available: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let mut drives: Vec<Value> = Vec::new();
    unsafe {
        let needed = GetLogicalDriveStringsW(0, std::ptr::null_mut());
        if needed == 0 {
            return json!([]);
        }
        let mut buffer = vec![0u16; needed as usize + 1];
        let written = GetLogicalDriveStringsW(needed, buffer.as_mut_ptr());
        if written == 0 {
            return json!([]);
        }
        let system_drive = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".to_string())
            .trim_end_matches(['\\', '/'])
            .to_uppercase();
        let mut start = 0usize;
        for index in 0..written as usize {
            if buffer[index] == 0 {
                if index > start {
                    let root_wide = &buffer[start..=index];
                    let root = String::from_utf16_lossy(&buffer[start..index]);
                    if GetDriveTypeW(root_wide.as_ptr()) == 3 {
                        let (mut free_available, mut total, mut total_free) = (0u64, 0u64, 0u64);
                        if GetDiskFreeSpaceExW(
                            root_wide.as_ptr(),
                            &mut free_available,
                            &mut total,
                            &mut total_free,
                        ) != 0
                        {
                            let letter = root.trim_end_matches(['\\', '/']).to_uppercase();
                            drives.push(json!({
                                "letter": letter,
                                "root": root,
                                "is_system": letter == system_drive,
                                "total_bytes": total,
                                "free_bytes": total_free,
                                "recommended": false
                            }));
                        }
                    }
                }
                start = index + 1;
            }
        }
    }
    let candidates: Vec<usize> = drives
        .iter()
        .enumerate()
        .filter(|(_, d)| d["is_system"] == false && d["free_bytes"].as_u64().unwrap_or(0) > 0)
        .map(|(i, _)| i)
        .collect();
    if !candidates.is_empty() {
        let preferred = candidates
            .iter()
            .copied()
            .find(|&i| drives[i]["letter"] == "D:")
            .unwrap_or_else(|| {
                *candidates
                    .iter()
                    .max_by_key(|&&i| drives[i]["free_bytes"].as_u64().unwrap_or(0))
                    .unwrap()
            });
        drives[preferred]["recommended"] = json!(true);
    }
    Value::Array(drives)
}

#[cfg(not(windows))]
fn list_drives_windows() -> Value {
    json!([])
}

pub fn recommended_non_system_drive() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    list_drives()
        .as_array()?
        .iter()
        .find(|d| d["recommended"] == true && d["is_system"] == false)
        .and_then(|d| d["root"].as_str())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_dir;

    #[test]
    fn validate_dir_path_cases() {
        // check.py test_storage_architecture: relatif + root ditolak.
        assert!(validate_dir_path("relative\\dir", true).is_err());
        assert!(validate_dir_path("/", true).is_err());
        assert_eq!(validate_dir_path("", true).unwrap(), "");
        assert!(validate_dir_path("", false).is_err());
        assert!(validate_dir_path("/usr/cliepp", true).is_err());
        let dir = temp_dir("validate");
        let resolved = validate_dir_path(&dir.join("baru").to_string_lossy(), true).unwrap();
        assert!(resolved.ends_with("baru"));
        let file = dir.join("file.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(validate_dir_path(&file.to_string_lossy(), true).is_err());
    }

    #[test]
    fn isolated_layout_and_summary() {
        let dir = temp_dir("storage-layout");
        let storage = Storage::at(dir.clone());
        let summary = storage.summary();
        assert_eq!(summary["mode"], "isolated");
        assert_eq!(
            summary["projects_dir"],
            config::path_str(&dir.join("projects"))
        );
        assert_eq!(summary["exports_dir"], "");
        let status = storage.status();
        assert_eq!(status["folders"]["config"]["persistence"], "config");
        assert_eq!(status["folders"]["projects"]["persistence"], "permanent");
        assert_eq!(status["folders"]["cache"]["persistence"], "cache");
        assert_eq!(status["folders"]["temp"]["cleanable"], true);
        assert_eq!(status["folders"]["projects"]["cleanable"], false);
    }

    #[test]
    fn save_custom_dirs_and_reject_overlap() {
        let dir = temp_dir("storage-save");
        let cfg_dir = dir.join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let storage = Storage::at(cfg_dir.clone());
        // cache melingkupi projects -> ditolak (check.py).
        let mut patch = Map::new();
        patch.insert(
            "projects_dir".into(),
            json!(dir.join("Shared").join("projects").to_string_lossy()),
        );
        patch.insert(
            "cache_dir".into(),
            json!(dir.join("Shared").to_string_lossy()),
        );
        assert!(storage.save_config(&patch).is_err());
        // Unknown key -> error storage langsung.
        let mut patch = Map::new();
        patch.insert("bogus".into(), json!("/x"));
        assert!(storage.save_config(&patch).is_err());

        let custom_data = dir.join("DriveD").join("ClieppData");
        let exports = dir.join("DriveD").join("Exports");
        let mut patch = Map::new();
        patch.insert("data_dir".into(), json!(custom_data.to_string_lossy()));
        patch.insert("exports_dir".into(), json!(exports.to_string_lossy()));
        storage.save_config(&patch).unwrap();
        let summary = storage.summary();
        assert_eq!(summary["mode"], "custom");
        assert_eq!(
            summary["data_dir"],
            config::path_str(&config::resolve_path(&custom_data))
        );
        assert!(custom_data.join("projects").is_dir());
        assert!(custom_data.join("models").is_dir());
        assert!(exports.is_dir());
        assert!(cfg_dir.join("storage.json").is_file());
        std::env::remove_var("CLIPX_OUTPUT_DIR");
    }

    #[test]
    fn cleanup_and_migrate_scenario() {
        // Ringkasan skenario check.py test_storage_architecture.
        let dir = temp_dir("storage-cleanup");
        let cfg_dir = dir.join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let storage = Storage::at(cfg_dir.clone());
        let custom_data = dir.join("DriveD").join("ClieppData");
        let mut patch = Map::new();
        patch.insert("data_dir".into(), json!(custom_data.to_string_lossy()));
        storage.save_config(&patch).unwrap();

        let pid = "abc123def456";
        let p_dir = storage.projects_dir().join(pid);
        std::fs::create_dir_all(p_dir.join("renders")).unwrap();
        std::fs::create_dir_all(p_dir.join("cutouts")).unwrap();
        std::fs::write(p_dir.join("source.mp4"), b"source").unwrap();
        std::fs::write(p_dir.join("renders").join("kept.mp4"), b"kept").unwrap();
        std::fs::write(p_dir.join("renders").join("orphan.mkv"), b"orphan").unwrap();
        std::fs::write(p_dir.join("renders").join("work.partial.mp4"), b"partial").unwrap();
        let used_cutout = config::resolve_path(&p_dir.join("cutouts").join("used.webm"));
        std::fs::write(&used_cutout, b"used").unwrap();
        std::fs::write(p_dir.join("cutouts").join("unused.webm"), b"unused").unwrap();
        config::write_json_atomic(
            &p_dir.join("project.json"),
            &json!({
                "id": pid, "name": "Storage QA", "created": "2026-01-01",
                "updated": "2026-01-01", "status": "ready", "error": "",
                "source": {"path": config::path_str(&p_dir.join("source.mp4")),
                           "original": "source.mp4", "owned": true, "duration": 10,
                           "width": 640, "height": 360},
                "language": "id", "languages": ["id"], "options": {}, "style": {},
                "clips": [{"id": "clip11223344", "start": 0, "end": 5, "title": "C1",
                           "overlays": [{"id": "ov1", "kind": "video",
                                         "path": config::path_str(&used_cutout)}]}],
                "renders": [{"id": "rend11223344", "clip_id": "clip11223344",
                             "file": "renders/kept.mp4", "format": "9:16", "lang": "id"}]
            }),
        )
        .unwrap();
        let asr = storage.temp_subdir("asr").unwrap();
        std::fs::write(asr.join("stale.wav"), b"wav").unwrap();

        let result = storage
            .cleanup(
                Some(vec![
                    "temp".into(),
                    "cache".into(),
                    "orphan_cutouts".into(),
                    "orphan_renders".into(),
                ]),
                &BTreeSet::new(),
                &BTreeSet::new(),
            )
            .unwrap();
        assert!(result["freed_bytes"].as_u64().unwrap() > 0);
        assert!(p_dir.join("source.mp4").is_file());
        assert!(p_dir.join("renders").join("kept.mp4").is_file());
        assert!(used_cutout.is_file());
        assert!(!p_dir.join("renders").join("orphan.mkv").exists());
        assert!(!p_dir.join("cutouts").join("unused.webm").exists());
        assert!(!asr.join("stale.wav").exists());
        assert!(storage
            .cleanup(
                Some(vec!["bogus".into()]),
                &BTreeSet::new(),
                &BTreeSet::new()
            )
            .is_err());

        // Migrasi legacy dari config_dir ke data_dir custom.
        let leg_pid = "leg123456789";
        let leg_dir = cfg_dir.join("projects").join(leg_pid);
        std::fs::create_dir_all(leg_dir.join("cutouts")).unwrap();
        std::fs::create_dir_all(leg_dir.join("thumbs")).unwrap();
        std::fs::write(leg_dir.join("source.mp4"), b"legacy").unwrap();
        std::fs::write(leg_dir.join("cutouts").join("cut1.webm"), b"cut").unwrap();
        std::fs::write(leg_dir.join("thumbs").join("skip.jpg"), b"thumb").unwrap();
        config::write_json_atomic(
            &leg_dir.join("project.json"),
            &json!({
                "id": leg_pid, "name": "Legacy", "created": "2026-01-01",
                "updated": "2026-01-02", "status": "ready", "error": "",
                "source": {"path": config::path_str(&config::resolve_path(&leg_dir.join("source.mp4"))),
                           "original": "old.mp4", "owned": true, "duration": 8,
                           "width": 640, "height": 360},
                "language": "id", "languages": ["id"], "options": {}, "style": {},
                "clips": [{"id": "legclip1", "start": 0, "end": 4, "title": "LC",
                           "overlays": [{"id": "ovleg", "kind": "video",
                                         "path": config::path_str(&config::resolve_path(&leg_dir.join("cutouts").join("cut1.webm")))}]}],
                "renders": []
            }),
        )
        .unwrap();
        std::fs::create_dir_all(cfg_dir.join("models")).unwrap();
        std::fs::write(cfg_dir.join("models").join("u2netp.onnx"), b"onnx").unwrap();
        std::fs::create_dir_all(cfg_dir.join("builtin-sfx")).unwrap();
        std::fs::write(cfg_dir.join("builtin-sfx").join("old.wav"), b"old").unwrap();

        let status = storage.status();
        assert_eq!(status["legacy"]["exists"], true);
        assert_eq!(status["legacy"]["project_count"], 1);

        let migrated = storage.migrate_legacy(true, true, true).unwrap();
        assert_eq!(migrated["migrated_projects"], 1);
        assert_eq!(migrated["migrated_models"], 1);
        assert_eq!(migrated["errors"], json!([]));
        assert!(!leg_dir.exists());
        assert!(!cfg_dir.join("builtin-sfx").exists());
        assert_eq!(
            std::fs::read(
                custom_data
                    .join("models")
                    .join("vision")
                    .join("u2netp.onnx")
            )
            .unwrap(),
            b"onnx"
        );
        assert!(!custom_data
            .join("projects")
            .join(leg_pid)
            .join("thumbs")
            .exists());
        let loaded = crate::project::load(&storage, leg_pid).unwrap();
        assert_eq!(
            loaded["source"]["path"],
            config::path_str(&config::resolve_path(
                &custom_data
                    .join("projects")
                    .join(leg_pid)
                    .join("source.mp4")
            ))
        );
    }
}
