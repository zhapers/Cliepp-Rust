//! Padanan `clipx/updater.py`: cek/unduh/pasang GitHub Release.
//!
//! Beda tercatat (ADR-025): repo default `zhapers/Cliepp-Rust` (rilis
//! Rust, bukan build Python lama), token GitHub TIDAK lagi plaintext di
//! `updater.json` melainkan enkripsi ganda `credentials.json`
//! (ADR-014, tanpa pengecualian), dan arsip yang sah adalah layout
//! Rust (`Cliepp.exe` + `static/index.html`), bukan `_internal`
//! PyInstaller. Token plaintext lama di `updater.json` dimigrasi
//! sekali lalu dihapus dari file itu. API hanya `has_token` + hint.
//!
//! Apply update TANPA shell apa pun: app memvalidasi stage
//! (path di folder updates, hash pohon SHA-256 cocok `staged.json`),
//! menulis marker sekali-pakai `apply-request.json` + nonce, lalu
//! mengelevasi exe STAGED (`stage-*/Cliepp.exe --apply-update ...`)
//! via `ShellExecuteExW` verb `runas` sehingga prompt UAC menampilkan
//! Cliepp, bukan shell tersembunyi. Helper elevated itu
//! memvalidasi ulang marker/hash/path, menunggu app lama keluar,
//! menyalin payload, verifikasi hash exe+index, bersih-bersih, lalu
//! relaunch app non-admin (parent process explorer). Exe staged yang
//! dielevasi (bukan exe terpasang) karena exe yang sedang berjalan
//! terkunci dan tidak bisa menimpa dirinya sendiri.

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
/// Marker sekali-pakai apply update (dibuat app, dibaca helper
/// elevated `--apply-update`, dihapus helper setelah nonce cocok).
const MARKER_FILE: &str = "apply-request.json";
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
            None => {
                (name == "apply-error.txt" || name == STAGED_FILE || name == MARKER_FILE)
                    && active.is_none()
            }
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
        // Staged lama tanpa payload_sha256 wajib unduh ulang:
        // apply menolak hash absen.
        let has_hash = existing
            .get("payload_sha256")
            .and_then(Value::as_str)
            .is_some_and(|hash| valid_hex(hash, 64));
        if has_hash && existing.get("version").and_then(Value::as_str) == Some(version.as_str()) {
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
    // Hash pohon payload dicatat di staged.json: apply (sebelum
    // elevasi) dan helper elevated memvalidasi ulang hash ini,
    // jadi stage yang diubah setelah unduh ditolak.
    let payload_sha256 = match tree_sha256(&source) {
        Ok(hash) => hash,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(error);
        }
    };
    config::write_json_atomic(
        &dir.join(STAGED_FILE),
        &json!({
            "version": version,
            "update_kind": info.get("update_kind").and_then(Value::as_str).unwrap_or("full"),
            "source_dir": config::path_str(&source),
            "stage_dir": config::path_str(&config::resolve_path(&stage_dir)),
            "payload_sha256": payload_sha256,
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

// ---------------------------------------------------------------------
// Apply update: validasi + marker + helper elevasi exe staged.
// Tanpa shell sama sekali (jalur shell lama dihapus total):
// satu-satunya proses yang dielevasi adalah `Cliepp.exe` staged
// sendiri lewat ShellExecuteExW `runas`, jadi UAC menampilkan Cliepp.
// ---------------------------------------------------------------------

/// Rencana apply tervalidasi penuh (path kanonis, hash cocok).
/// Field target/stage/pid hanya dibaca jalur Windows.
#[derive(Debug, Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
struct ApplyPlan {
    version: String,
    updates_dir: PathBuf,
    stage_dir: PathBuf,
    source_dir: PathBuf,
    target_dir: PathBuf,
    payload_sha256: String,
    /// PID app lama yang harus keluar sebelum salin (0 = belum diisi).
    parent_pid: u32,
}

fn valid_version_str(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    (2..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn valid_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Path mentah aneh ditolak sebelum kanonisasi: kontrol/kutip,
/// UNC/device (`\\...`), komponen `..`/`.`, akhiran titik/spasi
/// (semantik Windows), `:` selain drive `C:`, wildcard. Ini gerbang
/// anti-injeksi argumen: tidak ada shell, dan quoting Windows tetap
/// dipakai saat membangun parameter ShellExecuteExW.
fn weird_path_str(text: &str) -> bool {
    if text.is_empty()
        || text.len() > 1024
        || text.starts_with("\\\\")
        || text
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '<' | '>' | '|' | '*' | '?'))
    {
        return true;
    }
    text.split(['\\', '/']).any(|comp| {
        comp == ".."
            || comp == "."
            || comp.ends_with('.')
            || comp.ends_with(' ')
            || (comp.contains(':')
                && !(comp.len() == 2
                    && comp.as_bytes()[0].is_ascii_alphabetic()
                    && comp.ends_with(':')))
    })
}

fn canonical_dir(raw: &str, label: &str) -> Result<PathBuf> {
    if weird_path_str(raw) || !Path::new(raw).is_absolute() {
        return Err(Error::Runtime(format!(
            "path {label} pembaruan tidak valid: {raw}"
        )));
    }
    let canonical = std::fs::canonicalize(raw).map_err(|e| Error::io(Path::new(raw), &e))?;
    if !canonical.is_dir() {
        return Err(Error::Runtime(format!(
            "path {label} pembaruan bukan folder: {raw}"
        )));
    }
    // path_str melepas prefix \\?\ ; UNC hasil kanonisasi tetap
    // berbentuk \\server\... dan ditolak weird_path_str.
    let text = config::path_str(&canonical);
    if weird_path_str(&text) {
        return Err(Error::Runtime(format!(
            "path {label} pembaruan tidak valid: {text}"
        )));
    }
    Ok(PathBuf::from(text))
}

fn path_components(path: &Path) -> Vec<String> {
    path.components()
        .map(|comp| {
            let text = comp.as_os_str().to_string_lossy().into_owned();
            #[cfg(windows)]
            let text = text.to_lowercase();
            text
        })
        .collect()
}

fn same_path(a: &Path, b: &Path) -> bool {
    path_components(a) == path_components(b)
}

/// `child` ketat di dalam `parent` (per komponen, bukan prefix string).
fn path_inside(child: &Path, parent: &Path) -> bool {
    let child = path_components(child);
    let parent = path_components(parent);
    child.len() > parent.len() && child[..parent.len()] == parent[..]
}

fn excluded_payload_name(name: &str, is_dir: bool) -> bool {
    // Sama semantik salin lama (kecuali .env/data, semua level):
    // data user/.env di folder program tidak pernah ditimpa update.
    if is_dir {
        name.eq_ignore_ascii_case("data")
    } else {
        name.eq_ignore_ascii_case(".env")
    }
}

/// Kumpulkan payload: (folder relatif, file relatif+path).
/// Symlink/file khusus ditolak; `.env`/`data` dikecualikan.
type PayloadListing = (Vec<String>, Vec<(String, PathBuf)>);

fn collect_payload(source: &Path) -> Result<PayloadListing> {
    let mut dirs: Vec<String> = Vec::new();
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut stack: Vec<PathBuf> = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| Error::io(&dir, &e))?
            .flatten()
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for path in entries {
            let meta = std::fs::symlink_metadata(&path).map_err(|e| Error::io(&path, &e))?;
            let name = file_name(&path);
            let relative = path
                .strip_prefix(source)
                .map(|rel| {
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or_default();
            if meta.file_type().is_symlink() {
                return Err(Error::Runtime(format!(
                    "payload pembaruan mengandung symlink: {}",
                    path.display()
                )));
            }
            if meta.is_dir() {
                if !excluded_payload_name(&name, true) {
                    dirs.push(relative);
                    stack.push(path);
                }
            } else if meta.is_file() {
                if !excluded_payload_name(&name, false) {
                    files.push((relative, path));
                }
            } else {
                return Err(Error::Runtime(format!(
                    "payload pembaruan mengandung file khusus: {}",
                    path.display()
                )));
            }
        }
    }
    dirs.sort();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if files.is_empty() {
        return Err(Error::Runtime("payload pembaruan kosong".into()));
    }
    Ok((dirs, files))
}

#[cfg(any(windows, test))]
fn hash_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::io(path, &e))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 131_072];
    loop {
        let read = file.read(&mut buffer).map_err(|e| Error::io(path, &e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// SHA-256 pohon payload: path relatif + panjang + isi tiap file
/// (terurut, `.env`/`data` dikecualikan sama seperti salin).
fn tree_sha256(source: &Path) -> Result<String> {
    let (_, files) = collect_payload(source)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 131_072];
    for (relative, path) in &files {
        let len = std::fs::metadata(path)
            .map_err(|e| Error::io(path, &e))?
            .len();
        hasher.update(relative.as_bytes());
        hasher.update([0u8]);
        hasher.update(len.to_le_bytes());
        let mut file = std::fs::File::open(path).map_err(|e| Error::io(path, &e))?;
        loop {
            let read = file.read(&mut buffer).map_err(|e| Error::io(path, &e))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Validasi penuh rencana apply. Dipakai app sebelum elevasi DAN
/// helper elevated sebelum menyalin (dua-duanya wajib lolos):
/// versi ketat, stage persis `updates/stage-<versi>`, source di
/// dalam stage, target folder install sah (Cliepp.exe + static),
/// tidak ada tumpang tindih source/target/updates, hash pohon
/// payload cocok `payload_sha256` dari staged.json/marker.
fn validate_apply_plan(
    version: &str,
    updates_dir: &Path,
    stage_raw: &str,
    source_raw: &str,
    target_raw: &str,
    payload_sha256: &str,
) -> Result<ApplyPlan> {
    if !valid_version_str(version) {
        return Err(Error::Runtime(format!(
            "versi pembaruan tidak valid: {version}"
        )));
    }
    if !valid_hex(payload_sha256, 64) {
        return Err(Error::Runtime(
            "hash payload pembaruan tidak ada/tidak valid; unduh ulang pembaruan".into(),
        ));
    }
    let updates = canonical_dir(&config::path_str(updates_dir), "updates")?;
    let stage = canonical_dir(stage_raw, "stage")?;
    let source = canonical_dir(source_raw, "source")?;
    let target = canonical_dir(target_raw, "target")?;
    let expected_stage = updates.join(format!("stage-{version}"));
    if !same_path(&stage, &expected_stage) {
        return Err(Error::Runtime(format!(
            "folder stage pembaruan di luar tempatnya: {}",
            stage.display()
        )));
    }
    if !same_path(&source, &stage) && !path_inside(&source, &stage) {
        return Err(Error::Runtime(format!(
            "folder payload pembaruan di luar stage: {}",
            source.display()
        )));
    }
    if !staged_valid(&source) {
        return Err(Error::Runtime(
            "Folder staging pembaruan tidak lengkap.".into(),
        ));
    }
    if !staged_valid(&target) || target.parent().is_none() {
        return Err(Error::Runtime(format!(
            "folder install target tidak valid: {}",
            target.display()
        )));
    }
    if same_path(&source, &target)
        || path_inside(&source, &target)
        || path_inside(&target, &source)
        || path_inside(&updates, &target)
        || path_inside(&target, &updates)
    {
        return Err(Error::Runtime(
            "folder payload/target/updates pembaruan tumpang tindih".into(),
        ));
    }
    let actual = tree_sha256(&source)?;
    if !actual.eq_ignore_ascii_case(payload_sha256) {
        return Err(Error::Runtime(format!(
            "SHA-256 payload pembaruan tidak cocok (stage diubah?): {actual}"
        )));
    }
    Ok(ApplyPlan {
        version: version.to_string(),
        updates_dir: updates,
        stage_dir: stage,
        source_dir: source,
        target_dir: target,
        payload_sha256: payload_sha256.to_lowercase(),
        parent_pid: 0,
    })
}

/// Quoting argumen Windows (aturan CommandLineToArgvW): hanya untuk
/// parameter ShellExecuteExW/CreateProcessW, tanpa shell.
#[cfg(any(windows, test))]
fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// Tulis marker sekali-pakai + nonce acak. Helper menolak jalan
/// tanpa marker ini, nonce cocok, dan isinya cocok staged.json.
#[cfg(any(windows, test))]
fn prepare_apply_marker(plan: &ApplyPlan) -> Result<(PathBuf, String)> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::Runtime(format!("nonce apply update gagal: {e}")))?;
    let nonce: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let marker = plan.updates_dir.join(MARKER_FILE);
    config::write_json_atomic(
        &marker,
        &json!({
            "kind": "cliepp-apply-update",
            "version": plan.version,
            "source_dir": config::path_str(&plan.source_dir),
            "stage_dir": config::path_str(&plan.stage_dir),
            "target_dir": config::path_str(&plan.target_dir),
            "payload_sha256": plan.payload_sha256,
            "nonce": nonce,
            "parent_pid": std::process::id(),
            "created_at": config::now_iso(),
        }),
    )?;
    Ok((marker, nonce))
}

struct Marker {
    version: String,
    source_dir: String,
    stage_dir: String,
    target_dir: String,
    payload_sha256: String,
    parent_pid: u32,
}

fn parse_marker(text: &str, nonce_arg: &str) -> Result<Marker> {
    let data: Value = serde_json::from_str(text)
        .map_err(|e| Error::Runtime(format!("marker apply update rusak: {e}")))?;
    let field = |name: &str| -> Result<String> {
        data.get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| Error::Runtime(format!("marker apply update tanpa {name}")))
    };
    if field("kind")? != "cliepp-apply-update" {
        return Err(Error::Runtime("marker apply update tidak dikenal".into()));
    }
    let nonce = field("nonce")?;
    if !valid_hex(&nonce, 32) || nonce != nonce_arg {
        return Err(Error::Runtime(
            "nonce apply update tidak cocok; mode internal ditolak".into(),
        ));
    }
    let parent_pid = data
        .get("parent_pid")
        .and_then(Value::as_u64)
        .filter(|pid| *pid > 0 && *pid <= u64::from(u32::MAX))
        .ok_or_else(|| Error::Runtime("marker apply update tanpa parent_pid valid".into()))?
        as u32;
    Ok(Marker {
        version: field("version")?,
        source_dir: field("source_dir")?,
        stage_dir: field("stage_dir")?,
        target_dir: field("target_dir")?,
        payload_sha256: field("payload_sha256")?,
        parent_pid,
    })
}

/// Validasi permintaan mode internal dari marker: lokasi marker
/// persis `.../updates/apply-request.json`, masih segar (<10 menit),
/// isi cocok staged.json (versi/hash/path), plan lolos validasi
/// penuh, dan exe yang berjalan persis exe staged payload itu.
fn validate_marker_request(
    marker_path: &Path,
    nonce_arg: &str,
    exe_path: &Path,
) -> Result<ApplyPlan> {
    let raw = config::path_str(marker_path);
    if weird_path_str(&raw)
        || !marker_path.is_absolute()
        || file_name(marker_path) != MARKER_FILE
        || marker_path
            .parent()
            .is_none_or(|parent| file_name(parent) != "updates")
    {
        return Err(Error::Runtime(format!(
            "path marker apply update tidak valid: {raw}"
        )));
    }
    if !valid_hex(nonce_arg, 32) {
        return Err(Error::Runtime(
            "nonce apply update tidak valid; mode internal ditolak".into(),
        ));
    }
    let modified = std::fs::metadata(marker_path)
        .and_then(|meta| meta.modified())
        .map_err(|e| Error::io(marker_path, &e))?;
    let age = std::time::SystemTime::now()
        .duration_since(modified)
        .map_err(|_| Error::Runtime("marker apply update dari masa depan; ditolak".into()))?;
    if age > Duration::from_secs(600) {
        return Err(Error::Runtime(
            "marker apply update kedaluwarsa; jalankan ulang dari aplikasi".into(),
        ));
    }
    let text = std::fs::read_to_string(marker_path).map_err(|e| Error::io(marker_path, &e))?;
    let marker = parse_marker(&text, nonce_arg)?;
    if marker.parent_pid == std::process::id() {
        return Err(Error::Runtime(
            "parent_pid apply update tidak valid; mode internal ditolak".into(),
        ));
    }
    let updates_dir = marker_path.parent().expect("parent dicek di atas");
    let mut plan = validate_apply_plan(
        &marker.version,
        updates_dir,
        &marker.stage_dir,
        &marker.source_dir,
        &marker.target_dir,
        &marker.payload_sha256,
    )?;
    // staged.json harus sepakat: marker saja tidak cukup.
    let staged_path = plan.updates_dir.join(STAGED_FILE);
    let staged_text =
        std::fs::read_to_string(&staged_path).map_err(|e| Error::io(&staged_path, &e))?;
    let staged: Value = serde_json::from_str(&staged_text)
        .map_err(|e| Error::Runtime(format!("{}: {e}", staged_path.display())))?;
    let staged_field = |name: &str| staged.get(name).and_then(Value::as_str).unwrap_or("");
    let staged_source = canonical_dir(staged_field("source_dir"), "source");
    let staged_stage = canonical_dir(staged_field("stage_dir"), "stage");
    if staged_field("version") != plan.version
        || !staged_field("payload_sha256").eq_ignore_ascii_case(&plan.payload_sha256)
        || !staged_source.is_ok_and(|path| same_path(&path, &plan.source_dir))
        || !staged_stage.is_ok_and(|path| same_path(&path, &plan.stage_dir))
    {
        return Err(Error::Runtime(
            "marker apply update tidak cocok staged.json; mode internal ditolak".into(),
        ));
    }
    // Helper wajib exe staged itu sendiri, bukan exe lain yang
    // kebetulan dipanggil dengan argumen sama.
    let exe_canonical = std::fs::canonicalize(exe_path).map_err(|e| Error::io(exe_path, &e))?;
    let exe_text = config::path_str(&exe_canonical);
    if weird_path_str(&exe_text)
        || !same_path(Path::new(&exe_text), &plan.source_dir.join("Cliepp.exe"))
    {
        return Err(Error::Runtime(
            "mode internal hanya dari Cliepp.exe staged; ditolak".into(),
        ));
    }
    plan.parent_pid = marker.parent_pid;
    Ok(plan)
}

/// Mode internal `--apply-update --marker <path> --nonce <hex>`.
/// Dipanggil dispatch main.rs sebelum mode app/CLI lain. Tanpa
/// marker+nonce+hash cocok: menolak, tidak menyalin apa pun.
pub fn cmd_apply_update(args: &[String]) -> u8 {
    let parsed = match args {
        [flag_a, marker, flag_b, nonce] if flag_a == "--marker" && flag_b == "--nonce" => {
            Some((marker.clone(), nonce.clone()))
        }
        _ => None,
    };
    let Some((marker, nonce)) = parsed else {
        eprintln!("error: mode internal apply update butuh --marker <path> --nonce <hex>");
        return 2;
    };
    let marker_path = PathBuf::from(&marker);
    let exe_path = std::env::current_exe().unwrap_or_default();
    let plan = match validate_marker_request(&marker_path, &nonce, &exe_path) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("error: apply update ditolak: {error}");
            return 2;
        }
    };
    // Versi exe helper (staged) harus persis versi payload.
    if parse_version(&plan.version) != parse_version(VERSION) {
        eprintln!(
            "error: apply update ditolak: versi payload {} != versi exe {VERSION}",
            plan.version
        );
        return 2;
    }
    // Marker sekali-pakai: nonce sudah cocok, hapus sebelum kerja.
    let _ = std::fs::remove_file(&marker_path);
    #[cfg(windows)]
    {
        run_apply_update_windows(&plan)
    }
    #[cfg(not(windows))]
    {
        eprintln!("error: apply update hanya Windows");
        2
    }
}

/// Salin payload ke target: per file tulis
/// tmp di folder tujuan lalu rename menimpa, retry file terkunci
/// (app lama/proses anak belum lepas) 20x jeda 500ms.
#[cfg(any(windows, test))]
fn copy_payload(source: &Path, target: &Path) -> Result<(u64, u64)> {
    let (dirs, files) = collect_payload(source)?;
    for relative in &dirs {
        let dir = target.join(relative);
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
    }
    let mut copied_files = 0u64;
    let mut copied_bytes = 0u64;
    for (relative, src) in &files {
        let dst = target.join(relative);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
        }
        let mut last_error: Option<Error> = None;
        for attempt in 0..20 {
            match copy_file_once(src, &dst) {
                Ok(bytes) => {
                    copied_files += 1;
                    copied_bytes += bytes;
                    last_error = None;
                    break;
                }
                Err(error) => {
                    last_error = Some(error);
                    if attempt < 19 {
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        }
        if let Some(error) = last_error {
            return Err(error);
        }
    }
    Ok((copied_files, copied_bytes))
}

#[cfg(any(windows, test))]
fn copy_file_once(src: &Path, dst: &Path) -> Result<u64> {
    let tmp = dst.with_file_name(format!("{}.cliepp-tmp", file_name(dst)));
    let result = (|| -> Result<u64> {
        let mut input = std::fs::File::open(src).map_err(|e| Error::io(src, &e))?;
        let mut output = std::fs::File::create(&tmp).map_err(|e| Error::io(&tmp, &e))?;
        let bytes = std::io::copy(&mut input, &mut output).map_err(|e| Error::io(&tmp, &e))?;
        output.sync_all().map_err(|e| Error::io(&tmp, &e))?;
        drop(output);
        // Target readonly (hasil installer) jangan menghalangi rename.
        if let Ok(meta) = std::fs::metadata(dst) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = std::fs::set_permissions(dst, perms);
            }
        }
        std::fs::rename(&tmp, dst).map_err(|e| Error::Io {
            path: dst.to_path_buf(),
            message: format!("{} -> {}: {e}", tmp.display(), dst.display()),
        })?;
        Ok(bytes)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(windows)]
fn apply_log(plan: &ApplyPlan, message: &str) {
    // Log tanpa secret: versi/path/hasil saja, nonce tidak pernah.
    let path = plan.updates_dir.join("apply.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "[{}] {message}", config::now_iso());
    }
}

/// App (non-admin): validasi, marker, elevasi exe staged via UAC,
/// lalu keluar supaya file terpasang bisa ditimpa helper.
#[cfg(windows)]
fn apply_windows(
    storage: &Storage,
    staged: &Value,
    source_dir: &Path,
    version: &str,
) -> Result<Value> {
    let target_dir = config::exe_dir().ok_or_else(|| {
        Error::Runtime("folder exe tidak ditemukan untuk memasang pembaruan".into())
    })?;
    let dir = updates_dir(storage)?;
    let plan = validate_apply_plan(
        version,
        &dir,
        staged
            .get("stage_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
        &config::path_str(source_dir),
        &config::path_str(&target_dir),
        staged
            .get("payload_sha256")
            .and_then(Value::as_str)
            .unwrap_or(""),
    )?;
    let (marker, nonce) = prepare_apply_marker(&plan)?;
    let helper_exe = plan.source_dir.join("Cliepp.exe");
    let params = format!(
        "--apply-update --marker {} --nonce {}",
        quote_windows_arg(&config::path_str(&marker)),
        nonce
    );
    if let Err(error) = shell_execute_runas(&helper_exe, &params, &plan.source_dir) {
        // UAC dibatalkan/gagal: app tetap jalan, marker dibuang,
        // staged utuh supaya user bisa coba lagi.
        let _ = std::fs::remove_file(&marker);
        let _ = std::fs::write(dir.join("apply-error.txt"), error.to_string());
        return Err(error);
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

/// Helper elevated: salin, verifikasi, bersih-bersih, relaunch
/// non-admin (juga saat gagal, supaya user tidak ditinggal tertutup
/// dan `last_apply_error` terbaca di app yang dibuka ulang).
#[cfg(windows)]
fn run_apply_update_windows(plan: &ApplyPlan) -> u8 {
    if !is_elevated() {
        let message = "Mode internal apply update harus berjalan sebagai admin (UAC); ditolak.";
        let _ = std::fs::write(plan.updates_dir.join("apply-error.txt"), message);
        eprintln!("error: {message}");
        return 1;
    }
    let result = execute_apply(plan);
    let code = match &result {
        Ok(()) => 0,
        Err(error) => {
            apply_log(plan, &format!("apply gagal: {error}"));
            let _ = std::fs::write(plan.updates_dir.join("apply-error.txt"), error.to_string());
            1
        }
    };
    if let Err(error) = relaunch_deelevated(&plan.target_dir.join("Cliepp.exe")) {
        apply_log(plan, &format!("relaunch non-admin gagal: {error}"));
        if result.is_ok() {
            let _ = std::fs::write(
                plan.updates_dir.join("apply-error.txt"),
                format!(
                    "Pembaruan v{} terpasang, tapi gagal membuka ulang otomatis ({error}). Buka Cliepp manual.",
                    plan.version
                ),
            );
        }
    }
    code
}

#[cfg(windows)]
fn execute_apply(plan: &ApplyPlan) -> Result<()> {
    let _ = std::fs::remove_file(plan.updates_dir.join("apply-error.txt"));
    apply_log(
        plan,
        &format!(
            "apply v{}: {} -> {}",
            plan.version,
            plan.source_dir.display(),
            plan.target_dir.display()
        ),
    );
    wait_parent_exit(plan.parent_pid);
    std::thread::sleep(Duration::from_millis(600));
    let (files, bytes) = copy_payload(&plan.source_dir, &plan.target_dir)?;
    apply_log(plan, &format!("tersalin {files} file, {bytes} byte"));
    // Verifikasi hash (lebih kuat dari cek ukuran lama).
    for relative in ["Cliepp.exe", "static/index.html"] {
        let src_hash = hash_file(&plan.source_dir.join(relative))?;
        let dst_hash = hash_file(&plan.target_dir.join(relative))?;
        if src_hash != dst_hash {
            return Err(Error::Runtime(format!(
                "Verifikasi {relative} setelah salin gagal."
            )));
        }
    }
    let _ = std::fs::remove_file(plan.updates_dir.join(STAGED_FILE));
    // Stage berisi exe helper yang sedang berjalan: penghapusan
    // bisa gagal sebagian di Windows; sisa stage yatim dibersihkan
    // sweep_updates saat app berikutnya start/download.
    if std::fs::remove_dir_all(&plan.stage_dir).is_err() {
        apply_log(plan, "sisa folder stage dibersihkan sweep berikutnya");
    }
    let _ = std::fs::remove_file(plan.updates_dir.join("apply.log"));
    let _ = std::fs::remove_file(plan.updates_dir.join("apply-error.txt"));
    Ok(())
}

// --- FFI Windows -------------------------------------------------------
// windows-sys sudah dep, tapi fitur Win32_UI_Shell/Win32_Security
// tidak aktif di Cargo.toml (di luar lingkup file tugas ini), jadi
// ShellExecuteExW (shell32) + GetTokenInformation (advapi32)
// dideklarasikan sendiri; sisanya windows-sys Threading/
// WindowsAndMessaging/Foundation yang fiturnya sudah aktif.

#[cfg(windows)]
#[repr(C)]
struct ShellExecuteInfoW {
    cb_size: u32,
    f_mask: u32,
    hwnd: *mut std::ffi::c_void,
    lp_verb: *const u16,
    lp_file: *const u16,
    lp_parameters: *const u16,
    lp_directory: *const u16,
    n_show: i32,
    h_inst_app: *mut std::ffi::c_void,
    lp_id_list: *mut std::ffi::c_void,
    lp_class: *const u16,
    hkey_class: *mut std::ffi::c_void,
    dw_hot_key: u32,
    h_icon_or_monitor: *mut std::ffi::c_void,
    h_process: *mut std::ffi::c_void,
}

#[cfg(windows)]
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn GetTokenInformation(
        token: *mut std::ffi::c_void,
        info_class: u32,
        info: *mut std::ffi::c_void,
        info_len: u32,
        return_len: *mut u32,
    ) -> i32;
}

#[cfg(windows)]
fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// Elevasi exe staged: prompt UAC menampilkan Cliepp.exe (unsigned:
/// "Unknown publisher" tetap). Tanpa shell,
/// parameter ter-quote; user membatalkan UAC = error sinkron.
#[cfg(windows)]
fn shell_execute_runas(exe: &Path, params: &str, dir: &Path) -> Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    // Parent segera exit: ShellExecuteEx harus tuntas sinkron.
    const SEE_MASK_NOASYNC: u32 = 0x0000_0100;
    const SW_HIDE: i32 = 0;
    let verb = wide(std::ffi::OsStr::new("runas"));
    let file = wide(exe.as_os_str());
    let parameters = wide(std::ffi::OsStr::new(params));
    let directory = wide(dir.as_os_str());
    let mut info: ShellExecuteInfoW = unsafe { std::mem::zeroed() };
    info.cb_size = std::mem::size_of::<ShellExecuteInfoW>() as u32;
    info.f_mask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lp_verb = verb.as_ptr();
    info.lp_file = file.as_ptr();
    info.lp_parameters = parameters.as_ptr();
    info.lp_directory = directory.as_ptr();
    info.n_show = SW_HIDE;
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        if code == 1223 {
            // ERROR_CANCELLED: user menekan No di UAC.
            return Err(Error::Runtime(
                "Izin admin (UAC) dibatalkan; pembaruan tidak dipasang.".into(),
            ));
        }
        return Err(Error::Runtime(format!(
            "Gagal meminta izin admin (UAC) untuk {}: error {code}",
            exe.display()
        )));
    }
    if !info.h_process.is_null() {
        unsafe { CloseHandle(info.h_process) };
    }
    Ok(())
}

#[cfg(windows)]
fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION_CLASS: u32 = 20;
    unsafe {
        let mut token: *mut std::ffi::c_void = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevated: u32 = 0;
        let mut returned: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            &mut elevated as *mut u32 as *mut std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
            &mut returned,
        );
        CloseHandle(token);
        ok != 0 && elevated != 0
    }
}

#[cfg(windows)]
fn wait_parent_exit(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return; // app lama sudah keluar
        }
        WaitForSingleObject(handle, 30_000);
        CloseHandle(handle);
    }
}

/// Relaunch app sebagai user biasa dari helper admin: parent
/// process = explorer (token medium-nya diwarisi anak), fallback
/// `explorer.exe <exe>` (tanpa argumen = mode app saat frozen,
/// CREATE_NO_WINDOW + breakaway pola shell.rs). Tidak pernah
/// relaunch sebagai admin.
#[cfg(windows)]
fn relaunch_deelevated(exe: &Path) -> std::result::Result<(), String> {
    match relaunch_via_explorer_parent(exe) {
        Ok(()) => Ok(()),
        Err(first) => {
            const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
            crate::media::hidden_command_with_flags("explorer", CREATE_BREAKAWAY_FROM_JOB)
                .arg(exe)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("{first}; explorer {}: {e}", exe.display()))
        }
    }
}

#[cfg(windows)]
fn relaunch_via_explorer_parent(exe: &Path) -> std::result::Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
        OpenProcess, UpdateProcThreadAttribute, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
        EXTENDED_STARTUPINFO_PRESENT, PROCESS_CREATE_PROCESS, PROCESS_INFORMATION,
        PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, STARTUPINFOEXW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    unsafe {
        let shell_window = GetShellWindow();
        if shell_window.is_null() {
            return Err("jendela explorer tidak ditemukan".into());
        }
        let mut explorer_pid: u32 = 0;
        GetWindowThreadProcessId(shell_window, &mut explorer_pid);
        if explorer_pid == 0 {
            return Err("pid explorer tidak ditemukan".into());
        }
        let explorer = OpenProcess(
            PROCESS_CREATE_PROCESS | PROCESS_QUERY_INFORMATION,
            0,
            explorer_pid,
        );
        if explorer.is_null() {
            return Err(format!("OpenProcess explorer: error {}", GetLastError()));
        }
        let result = (|| -> std::result::Result<(), String> {
            let mut size: usize = 0;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            if size == 0 {
                return Err(format!(
                    "InitializeProcThreadAttributeList: error {}",
                    GetLastError()
                ));
            }
            let mut buffer = vec![0u8; size];
            let attr_list = buffer.as_mut_ptr() as *mut std::ffi::c_void;
            if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut size) == 0 {
                return Err(format!(
                    "InitializeProcThreadAttributeList: error {}",
                    GetLastError()
                ));
            }
            let updated = UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                &explorer as *const _ as *const std::ffi::c_void,
                std::mem::size_of_val(&explorer),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if updated == 0 {
                let code = GetLastError();
                DeleteProcThreadAttributeList(attr_list);
                return Err(format!("UpdateProcThreadAttribute: error {code}"));
            }
            let mut startup: STARTUPINFOEXW = std::mem::zeroed();
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            startup.lpAttributeList = attr_list;
            let app = wide(exe.as_os_str());
            let mut command_line = wide(std::ffi::OsStr::new(&format!(
                "{} app",
                quote_windows_arg(&config::path_str(exe))
            )));
            let directory = wide(exe.parent().unwrap_or(exe).as_os_str());
            let mut process_info: PROCESS_INFORMATION = std::mem::zeroed();
            let created = CreateProcessW(
                app.as_ptr(),
                command_line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
                std::ptr::null(),
                directory.as_ptr(),
                &startup.StartupInfo,
                &mut process_info,
            );
            let code = if created == 0 { GetLastError() } else { 0 };
            DeleteProcThreadAttributeList(attr_list);
            if created == 0 {
                return Err(format!("CreateProcessW relaunch: error {code}"));
            }
            CloseHandle(process_info.hThread);
            CloseHandle(process_info.hProcess);
            Ok(())
        })();
        CloseHandle(explorer);
        result
    }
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

    /// Fixture apply: updates/stage-9.9.9 (payload) + install target.
    fn apply_fixture(name: &str) -> (PathBuf, PathBuf, PathBuf, String) {
        let root = config::temp_dir(name);
        let updates = root.join("updates");
        let stage = updates.join("stage-9.9.9");
        std::fs::create_dir_all(stage.join("static")).unwrap();
        std::fs::write(stage.join("Cliepp.exe"), b"exe-baru").unwrap();
        std::fs::write(stage.join("static").join("index.html"), b"idx-baru").unwrap();
        std::fs::write(stage.join(".env"), b"JANGAN-SALIN").unwrap();
        std::fs::create_dir_all(stage.join("data")).unwrap();
        std::fs::write(stage.join("data").join("user.txt"), b"data").unwrap();
        let target = root.join("install");
        std::fs::create_dir_all(target.join("static")).unwrap();
        std::fs::write(target.join("Cliepp.exe"), b"exe-lama").unwrap();
        std::fs::write(target.join("static").join("index.html"), b"idx-lama").unwrap();
        let hash = tree_sha256(&stage).unwrap();
        (updates, stage, target, hash)
    }

    #[test]
    fn apply_validasi_path_hash_versi() {
        let (updates, stage, target, hash) = apply_fixture("apply-valid");
        let plan = validate_apply_plan(
            "9.9.9",
            &updates,
            &config::path_str(&stage),
            &config::path_str(&stage),
            &config::path_str(&target),
            &hash,
        )
        .unwrap();
        assert_eq!(plan.payload_sha256, hash);
        // Hash salah / kosong (staged lama) ditolak.
        for bad_hash in ["0".repeat(64).as_str(), "", "bukan-hex"] {
            assert!(validate_apply_plan(
                "9.9.9",
                &updates,
                &config::path_str(&stage),
                &config::path_str(&stage),
                &config::path_str(&target),
                bad_hash,
            )
            .is_err());
        }
        // Stage diubah setelah hash dicatat: ditolak.
        std::fs::write(stage.join("Cliepp.exe"), b"exe-diutak-atik").unwrap();
        let error = validate_apply_plan(
            "9.9.9",
            &updates,
            &config::path_str(&stage),
            &config::path_str(&stage),
            &config::path_str(&target),
            &hash,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("SHA-256 payload"), "{error}");
        std::fs::write(stage.join("Cliepp.exe"), b"exe-baru").unwrap();
        // Versi aneh, stage di luar updates, target = source: ditolak.
        for (version, stage_raw, target_raw) in [
            (
                "9.9.9;rm",
                config::path_str(&stage),
                config::path_str(&target),
            ),
            (
                "../9.9.9",
                config::path_str(&stage),
                config::path_str(&target),
            ),
            (
                "9.9.9",
                config::path_str(&target),
                config::path_str(&target),
            ),
            ("9.9.9", config::path_str(&stage), config::path_str(&stage)),
        ] {
            assert!(
                validate_apply_plan(
                    version,
                    &updates,
                    &stage_raw,
                    &config::path_str(&stage),
                    &target_raw,
                    &hash,
                )
                .is_err(),
                "harusnya ditolak: {version} {stage_raw} {target_raw}"
            );
        }
        // Path mentah aneh: .., UNC, kutip, relatif.
        for raw in [
            format!("{}/../stage-9.9.9", config::path_str(&updates)),
            r"\\server\share\stage-9.9.9".to_string(),
            format!("{}\".exe", config::path_str(&stage)),
            "stage-9.9.9".to_string(),
        ] {
            assert!(
                weird_path_str(&raw) || !Path::new(&raw).is_absolute(),
                "{raw}"
            );
            assert!(validate_apply_plan(
                "9.9.9",
                &updates,
                &raw,
                &config::path_str(&stage),
                &config::path_str(&target),
                &hash,
            )
            .is_err());
        }
        assert!(valid_version_str("0.1.14"));
        assert!(!valid_version_str("0.1.14-beta"));
        assert!(!valid_version_str("v0.1.14"));
    }

    #[test]
    fn apply_marker_nonce_dan_staged_wajib_cocok() {
        let (updates, stage, target, hash) = apply_fixture("apply-marker");
        let plan = validate_apply_plan(
            "9.9.9",
            &updates,
            &config::path_str(&stage),
            &config::path_str(&stage),
            &config::path_str(&target),
            &hash,
        )
        .unwrap();
        config::write_json_atomic(
            &updates.join(STAGED_FILE),
            &json!({
                "version": "9.9.9",
                "source_dir": config::path_str(&stage),
                "stage_dir": config::path_str(&stage),
                "payload_sha256": hash,
            }),
        )
        .unwrap();
        let (marker, nonce) = prepare_apply_marker(&plan).unwrap();
        // parent_pid marker = pid test ini; validate menolak pid
        // sendiri, jadi ganti ke pid lain seperti app asli.
        let text = std::fs::read_to_string(&marker).unwrap();
        let text = text.replace(
            &format!("\"parent_pid\": {}", std::process::id()),
            "\"parent_pid\": 424242",
        );
        std::fs::write(&marker, &text).unwrap();
        let exe = stage.join("Cliepp.exe");
        // Nonce salah, exe bukan staged, marker di luar updates: tolak.
        assert!(validate_marker_request(&marker, &"0".repeat(32), &exe).is_err());
        assert!(validate_marker_request(&marker, &nonce, &target.join("Cliepp.exe")).is_err());
        assert!(validate_marker_request(&target.join(MARKER_FILE), &nonce, &exe).is_err());
        // Semua cocok: lolos, parent_pid terbawa.
        let plan = validate_marker_request(&marker, &nonce, &exe).unwrap();
        assert_eq!(plan.parent_pid, 424242);
        // staged.json tidak sepakat (hash beda): tolak.
        config::write_json_atomic(
            &updates.join(STAGED_FILE),
            &json!({
                "version": "9.9.9",
                "source_dir": config::path_str(&stage),
                "stage_dir": config::path_str(&stage),
                "payload_sha256": "0".repeat(64),
            }),
        )
        .unwrap();
        assert!(validate_marker_request(&marker, &nonce, &exe).is_err());
        // Argumen mode internal tidak persis: kode 2, tanpa salin.
        assert_eq!(cmd_apply_update(&[]), 2);
        assert_eq!(
            cmd_apply_update(&["--marker".into(), config::path_str(&marker)]),
            2
        );
        assert_eq!(
            cmd_apply_update(&[
                "--marker".into(),
                config::path_str(&marker),
                "--nonce".into(),
                nonce.clone(),
                "--ekstra".into(),
            ]),
            2
        );
    }

    #[test]
    fn apply_salin_payload_tanpa_env_data_dan_quoting() {
        let (_updates, stage, target, _hash) = apply_fixture("apply-copy");
        std::fs::write(target.join(".env"), b"env-user").unwrap();
        let (files, _bytes) = copy_payload(&stage, &target).unwrap();
        assert_eq!(files, 2);
        assert_eq!(
            std::fs::read(target.join("Cliepp.exe")).unwrap(),
            b"exe-baru"
        );
        assert_eq!(
            std::fs::read(target.join("static").join("index.html")).unwrap(),
            b"idx-baru"
        );
        assert_eq!(
            hash_file(&target.join("Cliepp.exe")).unwrap(),
            hash_file(&stage.join("Cliepp.exe")).unwrap()
        );
        // .env user utuh, data payload tidak ikut.
        assert_eq!(std::fs::read(target.join(".env")).unwrap(), b"env-user");
        assert!(!target.join("data").exists());
        // Quoting Windows: spasi, kutip, backslash akhir.
        assert_eq!(quote_windows_arg("biasa"), "biasa");
        assert_eq!(
            quote_windows_arg(r"C:\Program Files\Cliepp\apply-request.json"),
            r#""C:\Program Files\Cliepp\apply-request.json""#
        );
        assert_eq!(quote_windows_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_windows_arg(r"C:\folder\"), r"C:\folder\");
        assert_eq!(quote_windows_arg(r"C:\folder\ "), r#""C:\folder\ ""#);
    }
}
