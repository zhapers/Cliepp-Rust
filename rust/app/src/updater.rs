//! Padanan `clipx/updater.py`: cek/unduh/pasang GitHub Release.
//!
//! Beda tercatat (ADR-025): repo default `zhapers/Cliepp-Rust` (rilis
//! Rust, bukan build Python lama), token GitHub TIDAK lagi plaintext di
//! `updater.json` melainkan enkripsi ganda `credentials.json`
//! (ADR-014, tanpa pengecualian), dan arsip yang sah adalah layout
//! Rust (`Cliepp.exe` + `static/index.html`), bukan `_internal`
//! PyInstaller. Token plaintext lama di `updater.json` dimigrasi
//! sekali lalu dihapus dari file itu. API hanya `has_token` + hint.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::config::{self, Error, Result};
use crate::credentials;
use crate::storage::{file_name, read_dir_paths, Storage};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PREFS_FILE: &str = "updater.json";
const STAGED_FILE: &str = "staged.json";
const MANIFEST_ASSET: &str = "update-manifest.json";
const TOKEN_FIELD: &str = "GITHUB_TOKEN";
/// Repo lama yang default-nya diganti ke repo Rust (tanpa token).
const LEGACY_DEFAULT_REPOS: [&str; 2] = ["zhapers/Cliepp", "zhapers/Cliepp-Python"];
static LAST_CHECK: Mutex<Option<Map<String, Value>>> = Mutex::new(None);
static PREFS_LOCK: Mutex<()> = Mutex::new(());

pub fn default_repo() -> String {
    std::env::var("CLIPX_GITHUB_REPO")
        .ok()
        .filter(|v| valid_repo(v.trim()))
        .unwrap_or_else(|| "zhapers/Cliepp-Rust".to_string())
}

fn valid_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !name.is_empty()
        && !name.contains('/')
        && [owner, name].iter().all(|part| {
            part.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        })
}

pub fn parse_version(tag: &str) -> Vec<u64> {
    let cleaned = tag.trim().trim_start_matches(['v', 'V']);
    let cleaned = cleaned.split(['-', '+']).next().unwrap_or("");
    let mut parts: Vec<u64> = Vec::new();
    let mut current = String::new();
    for ch in cleaned.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            parts.push(current.parse().unwrap_or(0));
            current.clear();
            if parts.len() == 4 {
                break;
            }
        }
    }
    if parts.len() < 4 && !current.is_empty() {
        parts.push(current.parse().unwrap_or(0));
    }
    while parts.len() < 3 {
        parts.push(0);
    }
    parts
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    parse_version(remote) > parse_version(current)
}

/// "Frozen" = exe rilis Windows terpasang (static di samping exe).
/// Dev Linux/CI test = false, sama bentuk rekaman asli.
pub fn is_frozen() -> bool {
    cfg!(windows)
        && config::exe_dir().is_some_and(|dir| dir.join("static").join("index.html").is_file())
}

fn prefs_path(storage: &Storage) -> PathBuf {
    storage.config_dir().join(PREFS_FILE)
}

fn updates_dir(storage: &Storage) -> Result<PathBuf> {
    // Isolated/dev: di dalam folder data sendiri.
    // Standar terpasang: temp storage.
    if storage.config_dir() != config::default_app_dir() {
        let dir = storage.config_dir().join("updates");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
        Ok(dir)
    } else {
        storage.temp_subdir("updates")
    }
}

struct Prefs {
    auto_update: bool,
    check_on_startup: bool,
    repo: String,
    token: String,
    last_checked: String,
    skipped_version: String,
}

fn raw_prefs(storage: &Storage) -> Prefs {
    let mut prefs = Prefs {
        auto_update: false,
        check_on_startup: true,
        repo: default_repo(),
        token: String::new(),
        last_checked: String::new(),
        skipped_version: String::new(),
    };
    let path = prefs_path(storage);
    let mut legacy_token = String::new();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(Value::Object(saved)) = serde_json::from_str::<Value>(&text) {
            prefs.auto_update = saved
                .get("auto_update")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            prefs.check_on_startup = saved
                .get("check_on_startup")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if let Some(repo) = saved.get("repo").and_then(Value::as_str) {
                prefs.repo = repo.to_string();
            }
            legacy_token = saved
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            prefs.last_checked = saved
                .get("last_checked")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            prefs.skipped_version = saved
                .get("skipped_version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }
    }
    // Token: hanya dari store terenkripsi ganda. Plaintext lama
    // dimigrasi sekali (enkripsi sukses -> tulis ulang tanpa token).
    match credentials::load_secret(storage.config_dir(), TOKEN_FIELD) {
        Ok(Some(token)) => prefs.token = token,
        Ok(None) if !legacy_token.is_empty() => {
            if credentials::save_secret(storage.config_dir(), TOKEN_FIELD, &legacy_token).is_ok() {
                prefs.token = legacy_token.clone();
                let _ = write_prefs(storage, &prefs);
            } else {
                // Enkripsi gagal: jangan pakai/hapus plaintext diam-diam;
                // file lama utuh supaya user bisa perbaiki kredensial.
                eprintln!(
                    "updater: migrasi token {} gagal, token lama tidak dipakai",
                    path.display()
                );
            }
        }
        Ok(None) => {}
        Err(error) => eprintln!("updater: {error}"),
    }
    if !valid_repo(&prefs.repo) {
        prefs.repo = default_repo();
    }
    if LEGACY_DEFAULT_REPOS.contains(&prefs.repo.as_str()) && prefs.token.is_empty() {
        prefs.repo = default_repo();
    }
    prefs
}

fn write_prefs(storage: &Storage, prefs: &Prefs) -> Result<()> {
    // Tanpa field token: secret hanya di credentials.json terenkripsi.
    config::write_json_atomic(
        &prefs_path(storage),
        &json!({
            "auto_update": prefs.auto_update,
            "check_on_startup": prefs.check_on_startup,
            "repo": prefs.repo,
            "last_checked": prefs.last_checked,
            "skipped_version": prefs.skipped_version,
        }),
    )
}

fn public_prefs(prefs: &Prefs) -> Value {
    json!({
        "auto_update": prefs.auto_update,
        "check_on_startup": prefs.check_on_startup,
        "repo": prefs.repo,
        "has_token": !prefs.token.is_empty(),
        "token_hint": if prefs.token.chars().count() >= 8 {
            prefs.token.chars().skip(prefs.token.chars().count() - 4).collect::<String>()
        } else {
            String::new()
        },
        "last_checked": prefs.last_checked,
        "skipped_version": prefs.skipped_version,
    })
}

pub fn save_prefs(storage: &Storage, patch: &Map<String, Value>) -> Result<Value> {
    let _guard = PREFS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut prefs = raw_prefs(storage);
    if let Some(value) = patch.get("auto_update").filter(|v| !v.is_null()) {
        prefs.auto_update = value.as_bool().unwrap_or(false);
    }
    if let Some(value) = patch.get("check_on_startup").filter(|v| !v.is_null()) {
        prefs.check_on_startup = value.as_bool().unwrap_or(true);
    }
    if let Some(value) = patch.get("repo").filter(|v| !v.is_null()) {
        let repo = value.as_str().unwrap_or("").trim().to_string();
        if !repo.is_empty() && !valid_repo(&repo) {
            return Err(Error::value("Format repo harus owner/repo"));
        }
        prefs.repo = if repo.is_empty() {
            default_repo()
        } else {
            repo
        };
    }
    if let Some(value) = patch.get("token").filter(|v| !v.is_null()) {
        let token = value.as_str().unwrap_or("").trim().to_string();
        // Enkripsi ganda dulu; gagal = prefs tidak ditulis.
        if token.is_empty() {
            credentials::update_secrets(storage.config_dir(), &[], &[TOKEN_FIELD])?;
        } else {
            credentials::save_secret(storage.config_dir(), TOKEN_FIELD, &token)?;
        }
        prefs.token = token;
    }
    if let Some(value) = patch.get("skipped_version").filter(|v| !v.is_null()) {
        prefs.skipped_version = value
            .as_str()
            .unwrap_or("")
            .trim()
            .chars()
            .take(40)
            .collect();
    }
    if let Some(value) = patch.get("last_checked").filter(|v| !v.is_null()) {
        prefs.last_checked = value.as_str().unwrap_or("").to_string();
    }
    write_prefs(storage, &prefs)?;
    Ok(public_prefs(&prefs))
}

fn effective_token(storage: &Storage) -> String {
    let saved = raw_prefs(storage).token;
    if !saved.is_empty() {
        return saved;
    }
    for key in ["CLIPX_GITHUB_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(value) = std::env::var(key) {
            if !value.trim().is_empty() {
                return value.trim().to_string();
            }
        }
    }
    String::new()
}

fn read_apply_error(storage: &Storage) -> String {
    let Ok(dir) = updates_dir(storage) else {
        return String::new();
    };
    std::fs::read_to_string(dir.join("apply-error.txt"))
        .map(|text| text.trim().chars().take(400).collect())
        .unwrap_or_default()
}

fn staged_valid(source: &Path) -> bool {
    source.join("Cliepp.exe").is_file() && source.join("static").join("index.html").is_file()
}

fn read_staged(storage: &Storage) -> Option<Value> {
    let dir = updates_dir(storage).ok()?;
    let text = std::fs::read_to_string(dir.join(STAGED_FILE)).ok()?;
    let data: Value = serde_json::from_str(&text).ok()?;
    let version = data.get("version").and_then(Value::as_str)?;
    let source = PathBuf::from(data.get("source_dir").and_then(Value::as_str)?);
    (staged_valid(&source) && is_newer(version, VERSION)).then_some(data)
}

/// Hapus sisa update yatim (versi lama, stage parsial, arsip stale).
/// `staged.json` aktif dan versi yang diacunya tidak disentuh; tanpa
/// staged aktif, `staged.json` ikut dibuang.
pub fn sweep_updates(storage: &Storage) -> Vec<String> {
    // Tanpa create_dir_all: hitung path persis, batal kalau folder belum ada.
    let dir = if storage.config_dir() != config::default_app_dir() {
        storage.config_dir().join("updates")
    } else {
        storage.temp_dir().join("updates")
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    let active = read_staged(storage)
        .and_then(|s| s.get("version").and_then(Value::as_str).map(str::to_string));
    let mut removed = Vec::new();
    for path in read_dir_paths(&dir) {
        let name = file_name(&path);
        let version = name
            .strip_prefix("Cliepp-")
            .and_then(|rest| rest.strip_suffix(".zip.part"))
            .or_else(|| {
                name.strip_prefix("Cliepp-")
                    .and_then(|rest| rest.strip_suffix(".zip"))
            })
            .or_else(|| name.strip_prefix("stage-"));
        let stale = match version {
            Some(version) => active.as_deref() != Some(version),
            None => (name == "apply-error.txt" || name == STAGED_FILE) && active.is_none(),
        };
        if !stale {
            continue;
        }
        let gone = if path.is_dir() {
            std::fs::remove_dir_all(&path).is_ok()
        } else {
            std::fs::remove_file(&path).is_ok()
        };
        if gone {
            removed.push(name);
        }
    }
    removed
}

pub fn status(storage: &Storage) -> Value {
    let prefs = public_prefs(&raw_prefs(storage));
    let staged = read_staged(storage);
    let mut out = Map::new();
    if let Some(cached) = LAST_CHECK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        out.extend(cached.clone());
    }
    out.insert("current_version".into(), json!(VERSION));
    out.insert("frozen".into(), json!(is_frozen()));
    out.insert("portable".into(), json!(false)); // field lama API, selalu false (ADR-026)
    out.insert("prefs".into(), prefs);
    out.insert("staged".into(), json!(staged.is_some()));
    out.insert(
        "staged_version".into(),
        json!(staged
            .as_ref()
            .and_then(|s| s.get("version"))
            .and_then(Value::as_str)
            .unwrap_or("")),
    );
    out.insert("last_apply_error".into(), json!(read_apply_error(storage)));
    Value::Object(out)
}

fn agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs.max(1))))
        .timeout_connect(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn gh_get(
    url: &str,
    token: &str,
    accept: &str,
    timeout: u64,
) -> std::result::Result<(u16, Vec<u8>), String> {
    let mut request = agent(timeout)
        .get(url)
        .header("Accept", accept)
        .header("User-Agent", format!("Cliepp/{VERSION}"));
    if !token.is_empty() {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = request.call().map_err(|e| e.to_string())?;
    let code = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    Ok((code, body))
}

fn gh_get_json(url: &str, token: &str, timeout: u64) -> std::result::Result<(u16, Value), String> {
    let (code, body) = gh_get(url, token, "application/vnd.github+json", timeout)?;
    let value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Ok((code, value))
}

fn fetch_manifest(release: &Value, token: &str) -> Option<Value> {
    let asset = release.get("assets")?.as_array()?.iter().find(|a| {
        a.get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.eq_ignore_ascii_case(MANIFEST_ASSET))
    })?;
    let url = if !token.is_empty() {
        asset.get("url").and_then(Value::as_str)
    } else {
        None
    }
    .or_else(|| asset.get("browser_download_url").and_then(Value::as_str))?;
    let (code, body) = gh_get(url, token, "application/octet-stream", 8).ok()?;
    if code != 200 {
        return None;
    }
    serde_json::from_slice::<Value>(&body)
        .ok()
        .filter(Value::is_object)
}

fn asset_info(asset: &Value, use_api: bool) -> Value {
    let url = if use_api {
        asset.get("url").and_then(Value::as_str)
    } else {
        None
    }
    .or_else(|| asset.get("browser_download_url").and_then(Value::as_str))
    .unwrap_or("");
    json!({
        "name": asset.get("name").and_then(Value::as_str).unwrap_or(""),
        "url": url,
        "size": asset.get("size").and_then(Value::as_u64).unwrap_or(0),
        // Digest resmi GitHub (sha256:...) diverifikasi saat unduh.
        "digest": asset.get("digest").and_then(Value::as_str).unwrap_or(""),
    })
}

/// Pilih payload update zip internal: patch > full (manifest).
fn pick_zip_asset(
    release: &Value,
    use_api: bool,
    prefer_patch: bool,
    manifest: Option<&Value>,
) -> (Option<Value>, &'static str) {
    let mut assets: Vec<&Value> = release
        .get("assets")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|a| {
                    a.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.to_lowercase().ends_with(".zip"))
                })
                .collect()
        })
        .unwrap_or_default();
    if assets.is_empty() {
        return (None, "full");
    }
    let name_of = |a: &Value| {
        a.get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase()
    };
    if prefer_patch {
        let target = manifest
            .and_then(|m| m.get("update_asset"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let chosen = assets
            .iter()
            .find(|a| !target.is_empty() && name_of(a) == target)
            .or_else(|| assets.iter().find(|a| name_of(a).contains("update")));
        if let Some(chosen) = chosen {
            return (Some(asset_info(chosen, use_api)), "patch");
        }
    }
    let full = manifest
        .and_then(|m| m.get("full_asset"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if !full.is_empty() {
        if let Some(chosen) = assets.iter().find(|a| name_of(a) == full) {
            return (Some(asset_info(chosen, use_api)), "full");
        }
    }
    assets.sort_by_key(|a| {
        let name = name_of(a);
        (!name.contains("windows"), name)
    });
    (Some(asset_info(assets[0], use_api)), "full")
}

fn local_runtime_hash() -> String {
    if !is_frozen() {
        return String::new();
    }
    config::exe_dir()
        .and_then(|dir| std::fs::read_to_string(dir.join("runtime-hash.txt")).ok())
        .map(|text| text.trim().to_lowercase())
        .unwrap_or_default()
}

pub fn check_update(storage: &Storage) -> Result<Value> {
    let raw = raw_prefs(storage);
    let repo = raw.repo.clone();
    if !valid_repo(&repo) {
        return Err(Error::value("Format repo harus owner/repo"));
    }
    let token = effective_token(storage);
    let staged = read_staged(storage);
    let now = config::now_iso();
    let mut base = json!({
        "current_version": VERSION,
        "latest_version": VERSION,
        "available": false,
        "staged": staged.is_some(),
        "staged_version": staged.as_ref().and_then(|s| s.get("version")).and_then(Value::as_str).unwrap_or(""),
        "last_apply_error": read_apply_error(storage),
        "release_name": "",
        "release_notes": "",
        "published_at": "",
        "asset_name": "",
        "asset_url": "",
        "asset_size": 0,
        "asset_digest": "",
        "update_kind": "full",
        "html_url": format!("https://github.com/{repo}/releases"),
        "repo": repo,
        "frozen": is_frozen(),
        "portable": false,
        "error": "",
    });
    let latest_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    match gh_get_json(&latest_url, &token, 8) {
        Ok((code, release)) if code == 200 || code == 404 => {
            let release = if code == 404 {
                let list_url = format!("https://api.github.com/repos/{repo}/releases?per_page=5");
                match gh_get_json(&list_url, &token, 8) {
                    Ok((200, Value::Array(items))) => items
                        .into_iter()
                        .find(|r| r.get("draft").and_then(Value::as_bool) != Some(true)),
                    Ok((other, _)) => {
                        base["error"] = json!(github_error(other));
                        None
                    }
                    Err(error) => {
                        base["error"] = json!(format!("Gagal memeriksa pembaruan: {error}"));
                        None
                    }
                }
            } else {
                Some(release)
            };
            if let Some(release) = release {
                let tag = release
                    .get("tag_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let latest = tag.trim_start_matches(['v', 'V']).to_string();
                let latest = if latest.is_empty() {
                    VERSION.to_string()
                } else {
                    latest
                };
                let available = !tag.is_empty() && is_newer(&latest, VERSION);
                let local_hash = if available {
                    local_runtime_hash()
                } else {
                    String::new()
                };
                let manifest = if local_hash.is_empty() {
                    None
                } else {
                    fetch_manifest(&release, &token)
                };
                let prefer_patch = manifest.as_ref().is_some_and(|m| {
                    m.get("runtime_hash")
                        .and_then(Value::as_str)
                        .is_some_and(|h| h.trim().eq_ignore_ascii_case(&local_hash))
                });
                let (asset, kind) =
                    pick_zip_asset(&release, !token.is_empty(), prefer_patch, manifest.as_ref());
                base["latest_version"] = json!(latest);
                base["available"] = json!(available);
                base["release_name"] = json!(release
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|n| !n.is_empty())
                    .unwrap_or(&tag)
                    .chars()
                    .take(160)
                    .collect::<String>());
                base["release_notes"] = json!(release
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(4000)
                    .collect::<String>());
                base["published_at"] = json!(release
                    .get("published_at")
                    .and_then(Value::as_str)
                    .unwrap_or(""));
                if let Some(asset) = asset {
                    base["asset_name"] = asset["name"].clone();
                    base["asset_url"] = asset["url"].clone();
                    base["asset_size"] = asset["size"].clone();
                    base["asset_digest"] = asset["digest"].clone();
                }
                base["update_kind"] = json!(kind);
                if let Some(url) = release.get("html_url").and_then(Value::as_str) {
                    base["html_url"] = json!(url);
                }
            }
            let mut patch = Map::new();
            patch.insert("last_checked".into(), json!(now));
            let _ = save_prefs(storage, &patch);
        }
        Ok((code, _)) => base["error"] = json!(github_error(code)),
        Err(error) => {
            base["error"] = json!(format!("Gagal memeriksa pembaruan: {error}"));
        }
    }
    if let Value::Object(map) = &base {
        let cached: Map<String, Value> = map
            .iter()
            .filter(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "current_version" | "frozen" | "portable" | "asset_url" | "asset_digest"
                )
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        *LAST_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = Some(cached);
    }
    base["prefs"] = public_prefs(&raw_prefs(storage));
    Ok(base)
}

fn github_error(code: u16) -> String {
    if matches!(code, 401 | 403 | 404) {
        "Repo tidak ditemukan atau butuh GitHub token untuk akses repo private.".to_string()
    } else {
        format!("GitHub API error ({code})")
    }
}

fn extract_zip(
    zip_path: &Path,
    stage_dir: &Path,
    cancel: &AtomicBool,
    emit: &(dyn Fn(&str, f64, &str) + Sync),
    version: &str,
) -> Result<()> {
    let file = std::fs::File::open(zip_path).map_err(|e| Error::io(zip_path, &e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| Error::Runtime(format!("{}: {e}", zip_path.display())))?;
    if archive.len() > 10_000 {
        return Err(Error::Runtime(
            "Arsip pembaruan tidak valid (terlalu banyak file).".into(),
        ));
    }
    let resolved_stage = config::resolve_path(stage_dir);
    let entries = archive.len();
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Runtime("ekstraksi dibatalkan".into()));
        }
        let mut member = archive
            .by_index(index)
            .map_err(|e| Error::Runtime(format!("{}: {e}", zip_path.display())))?;
        // enclosed_name menolak absolut + `..` (zip-slip).
        let Some(relative) = member.enclosed_name() else {
            return Err(Error::Runtime(
                "Arsip pembaruan tidak valid (jalur keluar folder).".into(),
            ));
        };
        if member.is_symlink() {
            return Err(Error::Runtime(
                "Arsip pembaruan tidak valid (symlink).".into(),
            ));
        }
        total = total.saturating_add(member.size());
        if total > 2 * 1024 * 1024 * 1024 {
            return Err(Error::Runtime(
                "Arsip pembaruan tidak valid (terlalu besar).".into(),
            ));
        }
        let target = resolved_stage.join(&relative);
        if member.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| Error::io(&target, &e))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
        }
        let mut out = std::fs::File::create(&target).map_err(|e| Error::io(&target, &e))?;
        std::io::copy(&mut member, &mut out).map_err(|e| Error::io(&target, &e))?;
        out.sync_all().map_err(|e| Error::io(&target, &e))?;
        if index % 20 == 0 && entries > 0 {
            emit(
                "update",
                0.85 + 0.12 * (index as f64 / entries as f64),
                &format!("mengekstrak v{version}"),
            );
        }
    }
    Ok(())
}

fn find_staged_source(root: &Path, depth: usize) -> Option<PathBuf> {
    if staged_valid(root) {
        return Some(root.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_staged_source(&path, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn download_update(
    storage: &Storage,
    cancel: &AtomicBool,
    emit: &(dyn Fn(&str, f64, &str) + Sync),
) -> Result<Value> {
    emit("update", 0.03, "memeriksa rilis terbaru");
    let info = check_update(storage)?;
    if let Some(error) = info.get("error").and_then(Value::as_str) {
        if !error.is_empty() {
            return Err(Error::Runtime(error.to_string()));
        }
    }
    if info.get("available").and_then(Value::as_bool) != Some(true) {
        emit("done", 1.0, "Aplikasi sudah versi terbaru.");
        return Ok(json!({"updated": false, "version": VERSION, "staged": false}));
    }
    let asset_url = info
        .get("asset_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if asset_url.is_empty() {
        return Err(Error::Runtime(
            "Rilis tidak menyertakan payload update (.zip).".into(),
        ));
    }
    let version = info
        .get("latest_version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if let Some(existing) = read_staged(storage) {
        if existing.get("version").and_then(Value::as_str) == Some(version.as_str()) {
            emit(
                "done",
                1.0,
                &format!("Pembaruan v{version} sudah siap dipasang."),
            );
            return Ok(json!({"updated": true, "version": version, "staged": true}));
        }
    }
    let dir = updates_dir(storage)?;
    let _ = std::fs::remove_file(dir.join("apply-error.txt"));
    let _ = sweep_updates(storage);
    let zip_part = dir.join(format!("Cliepp-{version}.zip.part"));
    let zip_path = dir.join(format!("Cliepp-{version}.zip"));
    let stage_dir = dir.join(format!("stage-{version}"));
    let token = effective_token(storage);
    emit("update", 0.08, &format!("mengunduh v{version}"));
    let download = (|| -> Result<()> {
        let mut request = agent(600)
            .get(&asset_url)
            .header("User-Agent", format!("Cliepp/{VERSION}"))
            .header("Accept", "application/octet-stream");
        if !token.is_empty() {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request
            .call()
            .map_err(|e| Error::Runtime(format!("unduhan pembaruan gagal: {e}")))?;
        if response.status().as_u16() != 200 {
            return Err(Error::Runtime(format!(
                "unduhan pembaruan gagal: GitHub API error ({})",
                response.status().as_u16()
            )));
        }
        let total = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .or_else(|| info.get("asset_size").and_then(Value::as_u64))
            .unwrap_or(0);
        let mut reader = response.body_mut().as_reader();
        let mut out = std::fs::File::create(&zip_part).map_err(|e| Error::io(&zip_part, &e))?;
        let mut hasher = Sha256::new();
        let mut read_total: u64 = 0;
        let mut buffer = [0u8; 131_072];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Runtime("unduhan pembaruan dibatalkan".into()));
            }
            let read = reader
                .read(&mut buffer)
                .map_err(|e| Error::io(&zip_part, &e))?;
            if read == 0 {
                break;
            }
            out.write_all(&buffer[..read])
                .map_err(|e| Error::io(&zip_part, &e))?;
            hasher.update(&buffer[..read]);
            read_total += read as u64;
            if total > 0 {
                emit(
                    "update",
                    0.08 + 0.72 * (read_total as f64 / total as f64).min(1.0),
                    &format!(
                        "mengunduh v{version} ({}/{ } MB)",
                        read_total / (1024 * 1024),
                        (total / (1024 * 1024)).max(1)
                    ),
                );
            }
        }
        out.sync_all().map_err(|e| Error::io(&zip_part, &e))?;
        drop(out);
        // Verifikasi digest resmi GitHub bila tersedia; tidak cocok =
        // arsip dibuang, tidak pernah diekstrak.
        let digest = info
            .get("asset_digest")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(expected) = digest.strip_prefix("sha256:") {
            let actual = format!("{:x}", hasher.finalize());
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(Error::Runtime(format!(
                    "SHA-256 arsip pembaruan tidak cocok: {actual}"
                )));
            }
        }
        std::fs::rename(&zip_part, &zip_path).map_err(|e| Error::Io {
            path: zip_path.clone(),
            message: format!("{} -> {}: {e}", zip_part.display(), zip_path.display()),
        })
    })();
    if download.is_err() {
        let _ = std::fs::remove_file(&zip_part);
    }
    download?;

    emit("update", 0.85, &format!("menyiapkan v{version}"));
    if stage_dir.exists() {
        std::fs::remove_dir_all(&stage_dir).map_err(|e| Error::io(&stage_dir, &e))?;
    }
    std::fs::create_dir_all(&stage_dir).map_err(|e| Error::io(&stage_dir, &e))?;
    let extract_zip = extract_zip(&zip_path, &stage_dir, cancel, emit, &version);
    let _ = std::fs::remove_file(&zip_path);
    if let Err(e) = extract_zip {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(e);
    }
    let Some(source) = find_staged_source(&config::resolve_path(&stage_dir), 3) else {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(Error::Runtime(
            "Cliepp.exe atau folder static tidak ditemukan di arsip pembaruan.".into(),
        ));
    };
    config::write_json_atomic(
        &dir.join(STAGED_FILE),
        &json!({
            "version": version,
            "update_kind": info.get("update_kind").and_then(Value::as_str).unwrap_or("full"),
            "source_dir": config::path_str(&source),
            "stage_dir": config::path_str(&config::resolve_path(&stage_dir)),
            "staged_at": config::now_iso(),
        }),
    )?;
    // Versi lama yang tadi aktif sudah digantikan staged.json baru.
    let _ = sweep_updates(storage);
    if let Some(cached) = LAST_CHECK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
    {
        cached.insert("staged".into(), json!(true));
        cached.insert("staged_version".into(), json!(version));
        cached.insert("last_apply_error".into(), json!(""));
    }
    emit("done", 1.0, &format!("Pembaruan v{version} siap dipasang."));
    Ok(json!({"updated": true, "version": version, "staged": true}))
}

pub fn apply_staged_update(storage: &Storage) -> Result<Value> {
    let Some(staged) = read_staged(storage) else {
        return Err(Error::value("Tidak ada pembaruan siap pasang."));
    };
    let version = staged
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let source_dir = PathBuf::from(
        staged
            .get("source_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    if !staged_valid(&source_dir) {
        return Err(Error::Runtime(
            "Folder staging pembaruan tidak lengkap.".into(),
        ));
    }
    if !is_frozen() || !cfg!(windows) {
        return Ok(json!({
            "restarting": false,
            "version": version,
            "source_dir": config::path_str(&source_dir),
            "message": format!(
                "Pembaruan v{version} tersimpan di {}. Jalankan dari Cliepp.exe agar restart & timpa otomatis.",
                source_dir.display()
            ),
        }));
    }
    #[cfg(windows)]
    {
        apply_windows(storage, &staged, &source_dir, &version)
    }
    #[cfg(not(windows))]
    {
        unreachable!("cfg windows di atas")
    }
}

#[cfg(windows)]
fn apply_windows(
    storage: &Storage,
    staged: &Value,
    source_dir: &Path,
    version: &str,
) -> Result<Value> {
    use std::os::windows::process::CommandExt;
    let target_dir = config::exe_dir().ok_or_else(|| {
        Error::Runtime("folder exe tidak ditemukan untuk memasang pembaruan".into())
    })?;
    let dir = updates_dir(storage)?;
    let stage_dir = PathBuf::from(
        staged
            .get("stage_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let quote = |path: &Path| format!("'{}'", path.display().to_string().replace('\'', "''"));
    // Salin layout program terpasang utuh kecuali data user:
    // data di %LOCALAPPDATA% memang di luar folder program.
    let err_path = quote(&dir.join("apply-error.txt"));
    let inner = format!(
        "$pidToWait = {pid}\n\
         $targetDir = {target}\n\
         $log = {log}\n\
         $errFile = {err}\n\
         $p = Get-Process -Id $pidToWait -ErrorAction SilentlyContinue\n\
         if ($p) {{ try {{ $null = $p.WaitForExit(30000) }} catch {{}} }}\n\
         for ($i = 0; $i -lt 40; $i++) {{\n\
         $busy = @(Get-Process -ErrorAction SilentlyContinue | Where-Object {{ try {{ $_.Id -ne $PID -and $_.Path -and $_.Path.StartsWith($targetDir, [System.StringComparison]::OrdinalIgnoreCase) }} catch {{ $false }} }})\n\
         if ($busy.Count -eq 0) {{ break }}\n\
         Start-Sleep -Milliseconds 200\n\
         }}\n\
         Start-Sleep -Milliseconds 600\n\
         New-Item -ItemType Directory -Path ([IO.Path]::GetDirectoryName($log)) -Force -ErrorAction SilentlyContinue | Out-Null\n\
         Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue\n\
         Remove-Item -LiteralPath $errFile -Force -ErrorAction SilentlyContinue\n\
         $ok = $true\n\
         $errMsg = ''\n\
         & robocopy {source} $targetDir /E /IS /IT /XF .env /XD data /R:20 /W:1 /NP /LOG+:$log | Out-Null\n\
         if ($LASTEXITCODE -ge 8) {{ $ok = $false; $errMsg = \"Gagal menyalin pembaruan (kode $LASTEXITCODE).\" }}\n\
         if ($ok) {{\n\
         $dstExe = Get-Item -LiteralPath (Join-Path $targetDir 'Cliepp.exe') -ErrorAction SilentlyContinue\n\
         $srcExe = Get-Item -LiteralPath {src_exe} -ErrorAction SilentlyContinue\n\
         if (-not $dstExe -or -not $srcExe -or $dstExe.Length -ne $srcExe.Length) {{ $ok = $false; $errMsg = 'Verifikasi Cliepp.exe setelah salin gagal.' }}\n\
         $dstIdx = Get-Item -LiteralPath (Join-Path $targetDir 'static\\index.html') -ErrorAction SilentlyContinue\n\
         $srcIdx = Get-Item -LiteralPath {src_index} -ErrorAction SilentlyContinue\n\
         if (-not $dstIdx -or -not $srcIdx -or $dstIdx.Length -ne $srcIdx.Length) {{ $ok = $false; $errMsg = 'Verifikasi static/index.html setelah salin gagal.' }}\n\
         }}\n\
         if ($ok) {{\n\
         Remove-Item -LiteralPath {staged_file} -Force -ErrorAction SilentlyContinue\n\
         Remove-Item -LiteralPath {stage} -Recurse -Force -ErrorAction SilentlyContinue\n\
         Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue\n\
         }} else {{\n\
         if (-not $errMsg) {{ $errMsg = 'Pembaruan gagal disalin.' }}\n\
         [IO.File]::WriteAllText($errFile, $errMsg, [System.Text.UTF8Encoding]::new($false))\n\
         }}\n",
        pid = std::process::id(),
        target = quote(&target_dir),
        log = quote(&dir.join("apply.log")),
        err = quote(&dir.join("apply-error.txt")),
        source = quote(source_dir),
        src_exe = quote(&source_dir.join("Cliepp.exe")),
        src_index = quote(&source_dir.join("static").join("index.html")),
        staged_file = quote(&dir.join(STAGED_FILE)),
        stage = quote(&stage_dir),
    );
    // Self-elevate: robocopy ke Program Files butuh admin. EncodedCommand
    // dipakai juga di child agar quoting path kutip tunggal aman.
    let script = format!(
        "$relaunch = {relaunch}\n\
         $isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).HasRole([Security.Principal.WindowsBuiltInRole]::Administrator)\n\
         if (-not $isAdmin) {{\n\
         $child = '{child}'\n\
         try {{ $proc = Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -ArgumentList @('-NoProfile','-NonInteractive','-WindowStyle','Hidden','-EncodedCommand',$child) -PassThru -ErrorAction Stop }}\n\
         catch {{ [IO.File]::WriteAllText({err}, ('Gagal meminta izin admin (UAC): ' + $_.Exception.Message), [System.Text.UTF8Encoding]::new($false)); exit 1 }}\n\
         try {{ $null = $proc.WaitForExit(300000) }} catch {{}}\n\
         }} else {{\n\
         {inner}\n\
         }}\n\
         Start-Process -FilePath $relaunch -ArgumentList 'app'\n",
        relaunch = quote(&target_dir.join("Cliepp.exe")),
        child = base64_encode_utf16le(&inner),
        err = err_path,
        inner = inner,
    );
    let encoded = base64_encode_utf16le(&script);
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let mut command = std::process::Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-EncodedCommand",
            &encoded,
        ])
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
    if command.spawn().is_err() {
        // Job tanpa breakaway: coba tanpa flag itu (pola asli).
        let mut retry = std::process::Command::new("powershell.exe");
        retry
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-EncodedCommand",
                &encoded,
            ])
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        retry
            .spawn()
            .map_err(|e| Error::Runtime(format!("powershell.exe: {e}")))?;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(350));
        std::process::exit(0);
    });
    Ok(json!({
        "restarting": true,
        "version": version,
        "message": format!("Memasang v{version} dan memulai ulang..."),
    }))
}

#[cfg(windows)]
fn base64_encode_utf16le(text: &str) -> String {
    use base64::Engine;
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_dan_asset() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(!is_newer("0.1.9", "0.1.9"));
        assert_eq!(parse_version("v1.2"), vec![1, 2, 0]);
        let release = json!({"assets": [
            {"name": "Cliepp-update.zip", "browser_download_url": "u1", "size": 1},
            {"name": "Cliepp-windows-update.zip", "browser_download_url": "u2", "size": 2},
            {"name": "notes.txt", "browser_download_url": "u3", "size": 3}
        ]});
        let (asset, kind) = pick_zip_asset(&release, false, false, None);
        assert_eq!(kind, "full");
        assert_eq!(asset.unwrap()["name"], "Cliepp-windows-update.zip");
        let (asset, kind) = pick_zip_asset(&release, false, true, None);
        assert_eq!(kind, "patch");
        assert_eq!(asset.unwrap()["name"], "Cliepp-update.zip");
        assert!(valid_repo("zhapers/Cliepp-Rust"));
        assert!(!valid_repo("bukan repo"));
        assert!(!valid_repo("a/b/c"));
    }

    #[test]
    fn token_terenkripsi_bukan_plaintext() {
        let dir = config::temp_dir("updater-token");
        let storage = Storage::at(dir.clone());
        let mut patch = Map::new();
        patch.insert("token".into(), json!("ghp_fakefakefake1234"));
        let public = save_prefs(&storage, &patch).unwrap();
        assert_eq!(public["has_token"], true);
        assert_eq!(public["token_hint"], "1234");
        let prefs = std::fs::read_to_string(dir.join("updater.json")).unwrap();
        assert!(!prefs.contains("ghp_"), "token plaintext: {prefs}");
        let credentials = std::fs::read_to_string(dir.join("credentials.json")).unwrap();
        assert!(!credentials.contains("ghp_"));
        assert_eq!(status(&storage)["prefs"]["repo"], "zhapers/Cliepp-Rust");
        // Repo invalid ditolak, pesan sama asli.
        let mut bad = Map::new();
        bad.insert("repo".into(), json!("bukan repo"));
        assert_eq!(
            save_prefs(&storage, &bad).unwrap_err().to_string(),
            "Format repo harus owner/repo"
        );
    }

    #[test]
    fn token_plaintext_lama_dimigrasi() {
        let dir = config::temp_dir("updater-legacy");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("updater.json"),
            json!({"repo": "zhapers/Cliepp", "token": "ghp_legacyfake1234"}).to_string(),
        )
        .unwrap();
        let storage = Storage::at(dir.clone());
        let public = public_prefs(&raw_prefs(&storage));
        assert_eq!(public["has_token"], true);
        let prefs = std::fs::read_to_string(dir.join("updater.json")).unwrap();
        assert!(!prefs.contains("ghp_"), "plaintext tersisa: {prefs}");
    }

    #[test]
    fn sweep_buang_yatim_simpan_aktif() {
        let dir = config::temp_dir("updater-sweep");
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::at(dir.clone());
        let updates = dir.join("updates");
        let stage_active = updates.join("stage-9.9.9");
        std::fs::create_dir_all(stage_active.join("static")).unwrap();
        std::fs::write(stage_active.join("Cliepp.exe"), b"exe").unwrap();
        std::fs::write(stage_active.join("static").join("index.html"), b"idx").unwrap();
        config::write_json_atomic(
            &updates.join(STAGED_FILE),
            &json!({"version": "9.9.9", "source_dir": config::path_str(&stage_active)}),
        )
        .unwrap();
        let stale_stage = updates.join("stage-1.0.0");
        std::fs::create_dir_all(&stale_stage).unwrap();
        for name in [
            "Cliepp-1.0.0.zip",
            "Cliepp-1.0.0.zip.part",
            "Cliepp-9.9.9.zip",
            "apply-error.txt",
            "apply.log",
        ] {
            std::fs::write(updates.join(name), b"x").unwrap();
        }
        let removed = sweep_updates(&storage);
        assert!(!stale_stage.exists());
        assert!(!updates.join("Cliepp-1.0.0.zip").exists());
        assert!(!updates.join("Cliepp-1.0.0.zip.part").exists());
        assert!(updates.join("Cliepp-9.9.9.zip").is_file());
        assert!(updates.join(STAGED_FILE).is_file());
        assert!(updates.join("apply-error.txt").is_file());
        assert!(updates.join("apply.log").is_file());
        assert_eq!(removed.len(), 3);
        // Tanpa staged aktif (staged.json yatim ditolak read_staged):
        // staged.json, apply-error, stage-9.9.9 ikut dibuang.
        std::fs::write(
            updates.join(STAGED_FILE),
            json!({"version": "0.0.1", "source_dir": "x"}).to_string(),
        )
        .unwrap();
        let removed = sweep_updates(&storage);
        assert!(removed.contains(&"apply-error.txt".to_string()));
        assert!(removed.contains(&"stage-9.9.9".to_string()));
        assert!(removed.contains(&STAGED_FILE.to_string()));
        assert!(!stage_active.exists());
        assert!(!updates.join(STAGED_FILE).exists());
    }

    #[test]
    fn zip_slip_ditolak() {
        let dir = config::temp_dir("updater-zip");
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("evil.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("../evil.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"evil").unwrap();
            writer.finish().unwrap();
        }
        let stage = dir.join("stage");
        std::fs::create_dir_all(&stage).unwrap();
        let cancel = AtomicBool::new(false);
        let error = extract_zip(&zip_path, &stage, &cancel, &|_, _, _| {}, "9.9.9")
            .unwrap_err()
            .to_string();
        assert!(error.contains("jalur keluar folder"), "{error}");
        assert!(!dir.join("evil.txt").exists());
    }
}
