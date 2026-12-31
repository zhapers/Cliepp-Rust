//! Cliepp Rust front door, wave 0.
//!
//! Yang sudah jalan: sajikan `clipx/static/` utuh, `GET /api/config`
//! (bentuk JSON sama seperti handler asli web.py:315), route kosong-state
//! `/api/projects`, `/api/renders`, `/api/jobs`, CLI `run`/`doctor`/`app`
//! ter-parse dengan help teks asli persis.
//! Yang belum diport: route lain -> 501 JSON menyebut route-nya (jujur,
//! bukan pura-pura jalan). Proxy ke server Python asli belum dibuat;
//! itu keputusan wave 1 (lihat rust/MAP.md).
//!
//! Path native selalu PathBuf join, tidak pernah prefix string
//! (pelajaran os error 161 GT-Review). Error file menyertakan path.

use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION"); // 0.1.9, sama __version__ asli
const GIT_HASH: &str = env!("CLIEPP_GIT_HASH");

// Help teks asli persis (rekaman rust/app-cases/cli/), jangan regenerate.
const HELP_MAIN: &str = "\
usage: clipx [-h] [--version] {run,doctor,app} ...

Turn a local video into 9:16 captioned clips.

positional arguments:
  {run,doctor,app}
    run             clip a video end to end
    doctor          check ffmpeg, deps and config
    app             desktop app

options:
  -h, --help        show this help message and exit
  --version         show program's version number and exit
";
const USAGE_MAIN: &str = "usage: clipx [-h] [--version] {run,doctor,app} ...\n";
const HELP_RUN: &str = "\
usage: clipx run [-h] [-o OUT] [-n CLIPS] [--min MIN_SECONDS]
                 [--max MAX_SECONDS] [-d DIRECTION]
                 [--reframe {blur,center,face}]
                 [--provider {anthropic,openai,gemini,groq,custom}]
                 [--model MODEL] [--base-url BASE_URL]
                 [--whisper-model WHISPER_MODEL] [--transcript TRANSCRIPT]
                 [--retranscribe] [--no-captions] [--segment START-END]
                 video

positional arguments:
  video

options:
  -h, --help            show this help message and exit
  -o OUT, --out OUT     output folder
  -n CLIPS, --clips CLIPS
                        how many highlights
  --min MIN_SECONDS, --min-seconds MIN_SECONDS
  --max MAX_SECONDS, --max-seconds MAX_SECONDS
  -d DIRECTION, --direction DIRECTION
                        free-text steering for the LLM
  --reframe {blur,center,face}
  --provider {anthropic,openai,gemini,groq,custom}
  --model MODEL
  --base-url BASE_URL
  --whisper-model WHISPER_MODEL
  --transcript TRANSCRIPT
                        reuse or write a transcript JSON
  --retranscribe
  --no-captions
  --segment START-END   skip the LLM, e.g. --segment 1:20-2:05 (repeatable)
";
const USAGE_RUN: &str = "\
usage: clipx run [-h] [-o OUT] [-n CLIPS] [--min MIN_SECONDS]
                 [--max MAX_SECONDS] [-d DIRECTION]
                 [--reframe {blur,center,face}]
                 [--provider {anthropic,openai,gemini,groq,custom}]
                 [--model MODEL] [--base-url BASE_URL]
                 [--whisper-model WHISPER_MODEL] [--transcript TRANSCRIPT]
                 [--retranscribe] [--no-captions] [--segment START-END]
                 video
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ExitCode::from(run_cli(&args))
}

/// Parser manual (ponytail, pelajaran GT-Review): permukaan CLI kecil,
/// help/error harus sama teksnya dengan argparse asli.
fn run_cli(args: &[String]) -> u8 {
    match args.first().map(String::as_str) {
        None => {
            eprintln!("{USAGE_MAIN}clipx: error: the following arguments are required: command");
            2
        }
        Some("-h" | "--help") => {
            print!("{HELP_MAIN}");
            0
        }
        Some("--version") => {
            println!("{VERSION}");
            0
        }
        Some("doctor") => cmd_doctor(&args[1..]),
        Some("app") => cmd_app(&args[1..]),
        Some("run") => cmd_run(&args[1..]),
        Some(other) => {
            eprintln!(
                "{USAGE_MAIN}clipx: error: argument command: invalid choice: '{other}' \
                 (choose from 'run', 'doctor', 'app')"
            );
            2
        }
    }
}

fn simple_help(args: &[String], name: &str) -> Option<u8> {
    match args.first().map(String::as_str) {
        None => None,
        Some("-h" | "--help") => {
            print!("usage: clipx {name} [-h]\n\noptions:\n  -h, --help  show this help message and exit\n");
            Some(0)
        }
        Some(other) => {
            eprint!(
                "usage: clipx {name} [-h]\nclipx {name}: error: unrecognized arguments: {other}\n"
            );
            Some(2)
        }
    }
}

fn cmd_doctor(args: &[String]) -> u8 {
    if let Some(code) = simple_help(args, "doctor") {
        return code;
    }
    // Wave 0: label build + cek ffmpeg PATH saja. Doctor penuh (deps,
    // webview2, storage) wave core. Asli di Linux crash creationflags;
    // di Windows jalan. Bentuk baris pertama dipertahankan.
    println!(
        "clipx {VERSION} (rust wave0, git {GIT_HASH})  |  {}",
        std::env::consts::OS
    );
    match find_in_path("ffmpeg") {
        Some(path) => println!("ffmpeg   {}", path.display()),
        None => println!("ffmpeg   MISSING - run: winget install Gyan.FFmpeg"),
    }
    println!("doctor penuh belum diport ke Rust (wave 0 skeleton)");
    0
}

fn cmd_run(args: &[String]) -> u8 {
    // Flag bernilai dari cli.py build_parser; validasi pilihan sama asli.
    const VALUE_FLAGS: &[&str] = &[
        "-o",
        "--out",
        "-n",
        "--clips",
        "--min",
        "--min-seconds",
        "--max",
        "--max-seconds",
        "-d",
        "--direction",
        "--reframe",
        "--provider",
        "--model",
        "--base-url",
        "--whisper-model",
        "--transcript",
        "--segment",
    ];
    let mut video: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-h" | "--help" => {
                print!("{HELP_RUN}");
                return 0;
            }
            "--retranscribe" | "--no-captions" => i += 1,
            flag if VALUE_FLAGS.contains(&flag) => {
                let Some(value) = args.get(i + 1) else {
                    eprintln!(
                        "{USAGE_RUN}clipx run: error: argument {flag}: expected one argument"
                    );
                    return 2;
                };
                let valid = match flag {
                    "--reframe" => ["blur", "center", "face"].contains(&value.as_str()),
                    "--provider" => ["anthropic", "openai", "gemini", "groq", "custom"]
                        .contains(&value.as_str()),
                    _ => true,
                };
                if !valid {
                    let choices = if flag == "--reframe" {
                        "'blur', 'center', 'face'"
                    } else {
                        "'anthropic', 'openai', 'gemini', 'groq', 'custom'"
                    };
                    eprintln!(
                        "{USAGE_RUN}clipx run: error: argument {flag}: invalid choice: \
                         '{value}' (choose from {choices})"
                    );
                    return 2;
                }
                i += 2;
            }
            flag if flag.starts_with('-') => {
                eprintln!("{USAGE_RUN}clipx run: error: unrecognized arguments: {flag}");
                return 2;
            }
            _ => {
                if video.is_some() {
                    eprintln!("{USAGE_RUN}clipx run: error: unrecognized arguments: {arg}");
                    return 2;
                }
                video = Some(PathBuf::from(arg));
                i += 1;
            }
        }
    }
    let Some(video) = video else {
        eprintln!("{USAGE_RUN}clipx run: error: the following arguments are required: video");
        return 2;
    };
    if !video.exists() {
        // Teks + exit code sama asli (cli.py command_run SystemExit).
        eprintln!("video not found: {}", video.display());
        return 1;
    }
    eprintln!(
        "error: run belum diport ke Rust (wave 0 skeleton); video {} tidak diproses",
        video.display()
    );
    1
}

fn cmd_app(args: &[String]) -> u8 {
    if let Some(code) = simple_help(args, "app") {
        return code;
    }
    // Wave 0: server axum saja, belum shell Tauri (wave terakhir).
    // Port: CLIEPP_PORT, default 0 = bebas dari OS seperti desktop.py.
    let port: u16 = std::env::var("CLIEPP_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(error) => {
            eprintln!("error: runtime tokio gagal dibuat: {error}");
            return 1;
        }
    };
    runtime.block_on(async move {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("error: bind {addr} gagal: {error}");
                return 1;
            }
        };
        let bound = listener.local_addr().unwrap_or(addr);
        println!("cliepp {VERSION} (rust wave0, git {GIT_HASH})");
        println!("listening http://{bound}");
        match axum::serve(listener, router()).await {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("error: server berhenti: {error}");
                1
            }
        }
    })
}

#[derive(Clone)]
struct AppState {
    static_dir: PathBuf,
    home: PathBuf,
}

fn router() -> Router {
    let state = AppState {
        static_dir: static_dir(),
        home: app_home(),
    };
    Router::new()
        .route("/", get(index))
        .route("/static/{*path}", get(static_file))
        .route("/api/config", get(api_config))
        .route("/api/projects", get(api_projects))
        .route("/api/renders", get(api_renders))
        .route("/api/jobs", get(api_jobs))
        .fallback(not_ported)
        .layer(middleware::from_fn(local_only_and_label))
        .with_state(state)
}

/// Padanan `_local_only` web.py + header label build di semua respons.
async fn local_only_and_label(request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let hostname = host.rsplit_once(':').map_or(host, |(name, _)| name);
    if !matches!(hostname, "127.0.0.1" | "localhost" | "[::1]") {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"detail": "API is only available from localhost"})),
        )
            .into_response();
    }
    let mut response = next.run(request).await;
    if let Ok(label) = HeaderValue::from_str(&format!("{VERSION}+{GIT_HASH}")) {
        response.headers_mut().insert("x-cliepp-build", label);
    }
    response
}

async fn not_ported(method: Method, uri: axum::http::Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") || path.starts_with("/media/") {
        (
            StatusCode::NOT_IMPLEMENTED,
            Json(json!({"detail": format!(
                "route belum diport ke Rust: {method} {path} (wave 0 skeleton)"
            )})),
        )
            .into_response()
    } else {
        // Bentuk 404 FastAPI asli.
        (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response()
    }
}

async fn index(State(state): State<AppState>) -> Response {
    serve_file(&state.static_dir.join("index.html"), true).await
}

async fn static_file(State(state): State<AppState>, UrlPath(path): UrlPath<String>) -> Response {
    match safe_join(&state.static_dir, &path) {
        Some(full) => serve_file(&full, false).await,
        None => (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response(),
    }
}

/// Gabung path URL ke folder static; tolak `..`/absolut (path traversal).
fn safe_join(base: &Path, url_path: &str) -> Option<PathBuf> {
    let mut full = base.to_path_buf();
    for part in url_path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains('\\') {
            return None;
        }
        full.push(part);
    }
    // Pastikan hasil tetap di bawah base secara komponen.
    full.starts_with(base).then_some(full)
}

async fn serve_file(path: &Path, no_cache: bool) -> Response {
    match std::fs::read(path) {
        Ok(bytes) => {
            let mut response =
                ([(header::CONTENT_TYPE, content_type(path))], bytes).into_response();
            if no_cache {
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            }
            response
        }
        Err(error) => (
            StatusCode::NOT_FOUND,
            Json(json!({"detail": format!("{}: {error}", path.display())})),
        )
            .into_response(),
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "svg" => "image/svg+xml",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Folder frontend lama, tidak dicopy (ADR-001). Urutan: env eksplisit,
/// samping exe (portable nanti), layout repo dev, cwd.
fn static_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CLIEPP_STATIC_DIR") {
        return PathBuf::from(dir);
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("static"));
            candidates.push(dir.join("clipx").join("static"));
        }
    }
    // Dev di repo: rust/app -> ../../clipx/static
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("clipx")
            .join("static"),
    );
    candidates.push(PathBuf::from("clipx").join("static"));
    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
        .unwrap_or_else(|| PathBuf::from("clipx").join("static"))
}

/// Padanan `_resolve_app_dir` config.py untuk kasus non-frozen:
/// CLIPX_HOME, selain itu %LOCALAPPDATA%\clipx atau ~/clipx.
fn app_home() -> PathBuf {
    if let Ok(home) = std::env::var("CLIPX_HOME") {
        if !home.is_empty() {
            return PathBuf::from(home);
        }
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("clipx")
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exe_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    std::env::split_paths(&path_var)
        .map(|dir| dir.join(&exe_name))
        .find(|candidate| candidate.is_file())
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

fn env_f64(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Bentuk JSON sama handler `config` web.py:315 untuk keadaan default.
/// Beda jujur wave 0: `fonts` kosong (enumerasi font Windows wave core),
/// `keybindings`/`editor` default (baca file prefs wave core),
/// `storage` layout isolated CLIPX_HOME saja.
fn config_json(home: &Path) -> Value {
    let provider = env_or("LLM_PROVIDER", "openai").to_lowercase();
    let (preset_base, preset_model, key_env) = match provider.as_str() {
        "anthropic" => (
            "https://api.anthropic.com/v1",
            "claude-opus-5-5",
            "ANTHROPIC_API_KEY",
        ),
        "gemini" => (
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "gemini-2.5-flash",
            "GEMINI_API_KEY",
        ),
        "groq" => (
            "https://api.groq.com/openai/v1",
            "llama-3.3-70b-versatile",
            "GROQ_API_KEY",
        ),
        "custom" => ("http://127.0.0.1:11434/v1", "", "LLM_API_KEY"),
        _ => ("https://api.openai.com/v1", "gpt-4o-mini", "OPENAI_API_KEY"),
    };
    let base_url = env_or("LLM_BASE_URL", preset_base);
    let model = env_or("LLM_MODEL", preset_model);
    let api_key = std::env::var("LLM_API_KEY")
        .ok()
        .filter(|k| !k.is_empty())
        .or_else(|| std::env::var(key_env).ok().filter(|k| !k.is_empty()))
        .unwrap_or_default();
    let fallback_models: Vec<String> = env_or("LLM_FALLBACK_MODELS", "")
        .split(',')
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty() && *m != model)
        .take(10)
        .collect();
    let fallback_mode = {
        let mode = env_or("LLM_FALLBACK_MODE", "manual");
        if mode == "auto" {
            "auto"
        } else {
            "manual"
        }
    };
    let min_seconds = env_f64("CLIP_MIN_SECONDS", 30.0).clamp(5.0, 600.0);
    let max_seconds = env_f64("CLIP_MAX_SECONDS", 90.0).clamp(min_seconds, 600.0);
    let has_llm =
        !api_key.is_empty() || base_url.contains("127.0.0.1") || base_url.contains("localhost");
    json!({
        "version": VERSION,
        "provider": provider,
        "base_url": base_url,
        "model": model,
        "gpu": {"enabled": env_or("CLIPX_GPU_ENABLED", "false").to_lowercase() == "true"},
        "fallback_models": fallback_models,
        "fallback_mode": fallback_mode,
        "output_dir": env_or("CLIPX_OUTPUT_DIR", ""),
        "shortcuts": {
            "save": {"label": "Save project", "default": ["Ctrl+S"]},
            "undo": {"label": "Undo", "default": ["Ctrl+Z"]},
            "redo": {"label": "Redo", "default": ["Ctrl+Y", "Ctrl+Shift+Z"]},
            "split": {"label": "Split at playhead", "default": ["S"]},
            "delete": {"label": "Delete selection", "default": ["Delete", "Backspace"]},
            "select_all": {"label": "Select all captions", "default": ["Ctrl+A"]},
            "fullscreen": {"label": "Toggle fullscreen", "default": ["F"]},
            "frame_prev": {"label": "Previous frame", "default": ["Comma"]},
            "frame_next": {"label": "Next frame", "default": ["Period"]},
            "seek_start": {"label": "Go to start", "default": ["Home"]},
            "seek_end": {"label": "Go to end", "default": ["End"]},
            "play": {"label": "Play / pause", "default": ["Space"]}
        },
        "keybindings": {},
        "editor": {"autosave_enabled": true, "autosave_mode": "changes",
                   "autosave_changes": 1, "autosave_minutes": 2, "undo_limit": 100},
        "has_key": !api_key.is_empty(),
        "key_hint": if api_key.chars().count() >= 12 {
            api_key.chars().skip(api_key.chars().count() - 4).collect::<String>()
        } else { String::new() },
        "providers": {
            "anthropic": {"base_url": "https://api.anthropic.com/v1", "model": "claude-opus-5-5"},
            "openai": {"base_url": "https://api.openai.com/v1", "model": "gpt-4o-mini"},
            "gemini": {"base_url": "https://generativelanguage.googleapis.com/v1beta/openai", "model": "gemini-2.5-flash"},
            "groq": {"base_url": "https://api.groq.com/openai/v1", "model": "llama-3.3-70b-versatile"},
            "custom": {"base_url": "http://127.0.0.1:11434/v1", "model": ""}
        },
        "reframe": env_or("REFRAME", "blur"),
        "min_seconds": min_seconds,
        "max_seconds": max_seconds,
        "clip_count": std::env::var("CLIP_COUNT").ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(5),
        "whisper_model": env_or("WHISPER_MODEL", "small"),
        "whisper_dir": env_or("WHISPER_DIR", ""),
        "llm_ready": has_llm,
        "storage": {
            "mode": "isolated",
            "config_dir": home.display().to_string(),
            "data_dir": home.display().to_string(),
            "projects_dir": home.join("projects").display().to_string(),
            "exports_dir": "",
            "recommended_exports_dir": home.join("exports").display().to_string(),
            "models_dir": home.join("models").display().to_string(),
            "whisper_models_dir": home.join("models").join("whisper").display().to_string(),
            "vision_models_dir": home.join("models").join("vision").display().to_string(),
            "cache_dir": home.join("cache").display().to_string(),
            "temp_dir": home.join("temp").display().to_string()
        },
        "fonts": [],
        "formats": ["9:16", "1:1", "16:9"],
        "desktop": false
    })
}

async fn api_config(State(state): State<AppState>) -> Json<Value> {
    Json(config_json(&state.home))
}

fn projects_nonempty(home: &Path) -> bool {
    let dir = home.join("projects");
    std::fs::read_dir(&dir)
        .map(|mut entries| {
            entries.any(|e| {
                e.map(|e| e.path().join("project.json").is_file())
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn not_ported_json(what: &str) -> Response {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({"detail": format!("{what} belum diport ke Rust (wave 0 skeleton)")})),
    )
        .into_response()
}

async fn api_projects(State(state): State<AppState>) -> Response {
    if projects_nonempty(&state.home) {
        return not_ported_json("GET /api/projects dengan project tersimpan");
    }
    Json(json!([])).into_response()
}

async fn api_renders(
    State(state): State<AppState>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Response {
    let offset: i64 = params
        .get("offset")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let limit: i64 = params
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(48);
    // Validasi + teks error sama handler asli web.py:699.
    if offset < 0 || !(1..=200).contains(&limit) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"detail": "offset must be nonnegative, limit 1..200, search at most 500 characters"})),
        )
            .into_response();
    }
    if projects_nonempty(&state.home) {
        return not_ported_json("GET /api/renders dengan project tersimpan");
    }
    Json(json!({"items": [], "total": 0, "offset": offset, "limit": limit})).into_response()
}

async fn api_jobs() -> Json<Value> {
    // Skeleton tidak menjalankan job; daftar kosong itu benar, bukan stub.
    Json(json!([]))
}

// Path komponen Windows (drive/UNC) tidak dibangun di sini; fungsi ini
// hanya penanda aturan untuk wave core: jangan prefix string ke path.
#[allow(dead_code)]
fn is_plain_relative(path: &Path) -> bool {
    path.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_shape_matches_original_keys() {
        let cfg = config_json(Path::new("/tmp/cliepp-test-home"));
        let keys: Vec<&str> = cfg
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        // Urutan key handler config web.py:315 (serde_json preserve_order off:
        // bandingkan sebagai set terurut).
        let mut expected = vec![
            "version",
            "provider",
            "base_url",
            "model",
            "gpu",
            "fallback_models",
            "fallback_mode",
            "output_dir",
            "shortcuts",
            "keybindings",
            "editor",
            "has_key",
            "key_hint",
            "providers",
            "reframe",
            "min_seconds",
            "max_seconds",
            "clip_count",
            "whisper_model",
            "whisper_dir",
            "llm_ready",
            "storage",
            "fonts",
            "formats",
            "desktop",
        ];
        expected.sort_unstable();
        let mut got = keys.clone();
        got.sort_unstable();
        assert_eq!(got, expected);
        assert_eq!(cfg["version"], "0.1.9");
        assert_eq!(cfg["formats"], json!(["9:16", "1:1", "16:9"]));
        assert_eq!(
            cfg["storage"]["projects_dir"],
            "/tmp/cliepp-test-home/projects"
        );
    }

    #[test]
    fn safe_join_rejects_traversal() {
        let base = Path::new("/srv/static");
        assert_eq!(safe_join(base, "app.js"), Some(base.join("app.js")));
        assert_eq!(
            safe_join(base, "fonts/x.woff2"),
            Some(base.join("fonts").join("x.woff2"))
        );
        assert_eq!(safe_join(base, "../config.py"), None);
        assert_eq!(safe_join(base, "a/../../b"), None);
        assert_eq!(safe_join(base, "..\\secret"), None);
    }

    #[test]
    fn cli_exit_codes_match_argparse_recording() {
        assert_eq!(run_cli(&[]), 2);
        assert_eq!(run_cli(&["bogus".into()]), 2);
        assert_eq!(run_cli(&["--version".into()]), 0);
        assert_eq!(run_cli(&["run".into()]), 2);
        assert_eq!(run_cli(&["run".into(), "tidak-ada-xyz.mp4".into()]), 1);
        assert_eq!(
            run_cli(&[
                "run".into(),
                "x.mp4".into(),
                "--reframe".into(),
                "bogus".into()
            ]),
            2
        );
    }

    #[test]
    fn content_types() {
        assert_eq!(
            content_type(Path::new("a.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(content_type(Path::new("a.woff2")), "font/woff2");
        assert_eq!(content_type(Path::new("a.bin")), "application/octet-stream");
    }
}
