//! Cliepp Rust front door, wave 1 core.
//!
//! Ter-wire nyata: static utuh, config/fonts, settings keyboard/editor/
//! output/LLM, storage status/put/cleanup/migrate, projects list/renders/
//! get/patch/delete, branding get/put, layout-templates, jobs kosong.
//! Route lain -> 501 JSON menyebut route-nya (jujur, ADR-009).
//!
//! Path native selalu PathBuf join, tidak pernah prefix string
//! (pelajaran os error 161 GT-Review). Error file menyertakan path.

#[allow(dead_code)] // extract/record/prompt dipakai llm wave 3
mod ai_meta;
#[allow(dead_code)] // cutout penuh dipakai pipeline wave 7; route model wave 5
mod background;
#[allow(dead_code)] // dipakai penuh pipeline/render wave 6-7
mod captions;
mod config;
mod credentials;
#[allow(dead_code)] // dipakai pipeline wave 7 (import URL)
mod export;
#[allow(dead_code)] // track/crop_expression dipakai pipeline/render wave 6-7
mod face;
#[allow(dead_code)] // dipakai pipeline wave 7 (import URL)
mod fetch;
#[allow(dead_code)] // hook/posts dipakai route hook/posts wave 7; modul terport wave 2
mod gpu;
mod hook;
#[allow(dead_code)] // suggest/hook/typo/translate dipakai pipeline wave 7
mod llm;
mod media;
#[allow(dead_code)]
mod posts;
mod presets;
mod project;
#[allow(dead_code)] // render_clip dipakai pipeline wave 7; route wave 6 sebagian
mod reframe;
mod sfx;
#[allow(dead_code)] // dipakai penuh pipeline/render wave 6-7
mod speakers;
mod storage;
#[allow(dead_code)] // timeline dipakai pipeline/render wave 6-7
mod timeline;
#[allow(dead_code)] // transcribe dipakai pipeline wave 7; route model wave 4
mod transcribe;
#[allow(dead_code)] // compose dipakai pipeline wave 7
mod vfx;

use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde_json::{json, Map, Value};

use config::Error;
use storage::Storage;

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
    // --json aditif: satu objek JSON stdout, mode default tidak berubah.
    if args.len() == 1 && args[0] == "--json" {
        let ffmpeg = config::find_ffmpeg();
        let state = if ffmpeg.is_some() { "ok" } else { "missing" };
        println!(
            "{}",
            json!({
                "state": state,
                "version": VERSION,
                "git": GIT_HASH,
                "os": std::env::consts::OS,
                "ffmpeg": ffmpeg.map(|p| config::path_str(&p))
            })
        );
        return 0;
    }
    if let Some(code) = simple_help(args, "doctor") {
        return code;
    }
    println!(
        "clipx {VERSION} (rust wave0, git {GIT_HASH})  |  {}",
        std::env::consts::OS
    );
    match config::find_ffmpeg() {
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
    let mut json_mode = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-h" | "--help" => {
                print!("{HELP_RUN}");
                return 0;
            }
            "--json" => {
                json_mode = true;
                i += 1;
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
        // Teks + exit code sama asli (cli.py command_run SystemExit);
        // --json menambah satu objek di stdout, stderr tetap baris asli.
        if json_mode {
            println!(
                "{}",
                json!({"state": "error", "error": format!("video not found: {}", video.display())})
            );
        }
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
    // Server axum saja, belum shell Tauri (wave terakhir).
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
    gpu::start_detection();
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
    storage: Storage,
    jobs: Arc<Jobs>,
}

fn router() -> Router {
    let state = AppState {
        static_dir: static_dir(),
        storage: Storage::from_env(),
        jobs: Arc::new(Jobs::default()),
    };
    Router::new()
        .route("/", get(index))
        .route("/static/{*path}", get(static_file))
        .route("/api/config", get(api_config))
        .route("/api/fonts", get(api_fonts))
        .route("/api/settings/keyboard", put(api_save_keyboard))
        .route("/api/settings/editor", put(api_save_editor))
        .route("/api/settings/output", post(api_save_output))
        .route("/api/storage", get(api_storage).put(api_update_storage))
        .route("/api/storage/cleanup", post(api_cleanup_storage))
        .route("/api/storage/migrate", post(api_migrate_storage))
        .route("/api/gpu", get(api_gpu))
        .route("/api/gpu/detect", post(api_gpu_detect))
        .route("/api/settings", post(api_save_settings))
        .route("/api/settings/models", post(api_settings_models))
        .route("/api/settings/test", post(api_settings_test))
        .route("/api/projects", get(api_projects))
        .route("/api/renders", get(api_renders))
        .route(
            "/api/projects/{pid}",
            get(api_get_project)
                .patch(api_patch_project)
                .delete(api_delete_project),
        )
        .route("/api/branding", get(api_get_branding).put(api_put_branding))
        .route("/api/layout-templates", get(api_layout_templates))
        .route("/api/jobs", get(api_jobs))
        .route("/api/jobs/{jid}", get(api_get_job))
        .route("/api/jobs/{jid}/cancel", post(api_cancel_job))
        .route("/api/whisper/models", get(api_whisper_models))
        .route("/api/whisper/dir", post(api_whisper_dir))
        .route("/api/whisper/inspect", post(api_whisper_inspect))
        .route("/api/whisper/select", post(api_whisper_select))
        .route("/api/whisper/download", post(api_whisper_download))
        .route("/api/whisper/delete", post(api_whisper_delete))
        .route("/api/models", get(api_models))
        .route("/api/models/select", post(api_model_select))
        .route("/api/models/custom", post(api_model_custom))
        .route("/api/models/{model_id}/download", post(api_model_download))
        .route("/api/models/{model_id}/delete", post(api_model_delete))
        .route(
            "/api/projects/{pid}/clips/{cid}/faces",
            post(api_clip_faces),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/cutout",
            post(api_clip_cutout),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/track-face",
            post(api_clip_track_face),
        )
        .route("/api/ai/usage", get(api_ai_usage))
        .route("/api/ai/usage/reset", post(api_ai_usage_reset))
        .route("/api/ai/pricing", put(api_ai_pricing))
        .route("/api/ai/prefs", get(api_ai_prefs).put(api_ai_prefs_put))
        .route(
            "/api/ai/skills",
            get(api_ai_skills).post(api_ai_skill_create),
        )
        .route(
            "/api/ai/skills/{sid}",
            patch(api_ai_skill_patch).delete(api_ai_skill_delete),
        )
        .route("/api/sfx/library", get(api_sfx_library))
        .route("/api/sfx/builtin/{sfx_id}", get(api_sfx_builtin))
        .route(
            "/api/layout-presets",
            get(api_layout_presets).post(api_layout_preset_create),
        )
        .route(
            "/api/layout-presets/{preset_id}",
            delete(api_layout_preset_delete),
        )
        .route(
            "/api/split-presets",
            get(api_split_presets).post(api_split_preset_create),
        )
        .route(
            "/api/split-presets/{preset_id}",
            delete(api_split_preset_delete),
        )
        .route("/api/projects/url/analyze", post(api_project_url_analyze))
        .route("/api/projects/{pid}/analyze", post(api_project_analyze))
        .route("/api/projects/{pid}/estimate", post(api_estimate))
        .route("/media/{pid}/overlay/{cid}/{oid}", get(api_overlay_media))
        .route("/api/projects/{pid}/words", get(api_words))
        .route("/api/projects/{pid}/clips/{cid}/hook", post(api_clip_hook))
        .route(
            "/api/projects/{pid}/clips/{cid}/speakers",
            post(api_clip_speakers),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/subtitles",
            post(api_clip_subtitles),
        )
        .fallback(not_ported)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn(local_only_and_label))
        .with_state(state)
}

/// Padanan `_local_only` web.py + header label build di semua respons.
async fn local_only_and_label(request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    if path.starts_with("/api/") || path.starts_with("/media/") {
        let host = request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let hostname = host
            .rsplit_once(':')
            .map_or(host.as_str(), |(name, _)| name);
        let origin = request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let scheme = request.uri().scheme_str().unwrap_or("http");
        let origin_ok = origin
            .as_ref()
            .is_none_or(|origin| *origin == format!("{scheme}://{host}"));
        if !matches!(hostname, "127.0.0.1" | "localhost" | "[::1]") || !origin_ok {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"detail": "API is only available from localhost"})),
            )
                .into_response();
        }
    }
    let mut response = next.run(request).await;
    if let Ok(label) = HeaderValue::from_str(&format!("{VERSION}+{GIT_HASH}")) {
        response.headers_mut().insert("x-cliepp-build", label);
    }
    response
}

/// Pola route asli belum terport (ROUTES.md); {x} = satu segmen.
const UNPORTED_ROUTES: &[&str] = &[
    "/api/updater",
    "/api/updater/settings",
    "/api/updater/check",
    "/api/updater/install",
    "/api/updater/apply",
    "/api/projects/file",
    "/api/projects/upload",
    "/api/projects/url",
    "/api/projects/{x}/branding",
    "/media/branding/watermark",
    "/media/branding/bottom-banner",
    "/api/projects/{x}/posts/apply",
    "/api/projects/{x}/clips",
    "/api/projects/{x}/clips/{x}",
    "/api/projects/{x}/clips/{x}/template",
    "/api/projects/{x}/template",
    "/api/projects/{x}/clips/{x}/fill-subtitles",
    "/api/projects/{x}/clips/{x}/duplicate",
    "/api/projects/{x}/clips/{x}/track",
    "/api/projects/{x}/translate",
    "/api/projects/{x}/clips/{x}/typos",
    "/api/projects/{x}/render",
    "/api/projects/{x}/transcript/srt",
    "/api/projects/{x}/renders/{x}",
    "/media/{x}/source",
    "/media/{x}/thumb.jpg",
    "/media/{x}/clips/{x}/thumb.jpg",
    "/media/{x}/render-thumbs/{x}",
    "/media/{x}/clips/{x}/strip.jpg",
    "/api/projects/{x}/clips/{x}/wave",
    "/media/{x}/renders/{x}",
    "/api/dialog/open",
    "/api/reveal",
];

fn is_known_unported(path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    UNPORTED_ROUTES.iter().any(|pattern| {
        let parts: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
        parts.len() == segments.len()
            && parts
                .iter()
                .zip(&segments)
                .all(|(p, s)| *p == "{x}" || p == s)
    })
}

async fn not_ported(method: Method, uri: axum::http::Uri) -> Response {
    let path = uri.path();
    if is_known_unported(path) {
        (
            StatusCode::NOT_IMPLEMENTED,
            Json(json!({"detail": format!(
                "route belum diport ke Rust: {method} {path}"
            )})),
        )
            .into_response()
    } else {
        // Route ngawur: 404 FastAPI asli (rekaman HTTP 22/23).
        (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response()
    }
}

async fn method_not_allowed() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({"detail": "Method Not Allowed"})),
    )
        .into_response()
}

/// Exception handler asli: FileNotFound -> 404, ValueError -> 400.
fn error_response(error: Error) -> Response {
    match error {
        Error::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({"detail": "project or file not found"})),
        )
            .into_response(),
        Error::Value(message) => {
            (StatusCode::BAD_REQUEST, Json(json!({"detail": message}))).into_response()
        }
        other => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"detail": other.to_string()})),
        )
            .into_response(),
    }
}

fn bad_request(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"detail": message}))).into_response()
}

/// Bentuk 422 FastAPI/pydantic seperlunya untuk body tidak valid.
fn validation_error(field: &str, message: &str, kind: &str) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({"detail": [{
            "type": kind,
            "loc": ["body", field],
            "msg": message,
            "input": null
        }]})),
    )
        .into_response()
}

fn parse_body(body: &Bytes) -> std::result::Result<Value, Response> {
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(body).map_err(|_| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"detail": [{
                "type": "json_invalid",
                "loc": ["body"],
                "msg": "JSON decode error",
                "input": {}
            }]})),
        )
            .into_response()
    })
}

fn body_object(body: &Bytes) -> std::result::Result<Map<String, Value>, Response> {
    match parse_body(body)? {
        Value::Object(map) => Ok(map),
        _ => Err(validation_error(
            "",
            "Input should be a valid dictionary",
            "dict_type",
        )),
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
        Err(_) => (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response(),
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

/// Folder frontend utuh. Urutan: env eksplisit, samping exe (portable),
/// `static/` repo Cliepp-Rust (../../static dari rust/app), fallback
/// layout lama `clipx/static`.
fn static_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CLIEPP_STATIC_DIR") {
        return PathBuf::from(dir);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut candidates = Vec::new();
    if let Some(dir) = config::exe_dir() {
        candidates.push(dir.join("static"));
    }
    candidates.push(manifest.join("..").join("..").join("static"));
    if let Some(dir) = config::exe_dir() {
        candidates.push(dir.join("clipx").join("static"));
    }
    candidates.push(manifest.join("..").join("..").join("clipx").join("static"));
    candidates.push(PathBuf::from("static"));
    candidates.push(PathBuf::from("clipx").join("static"));
    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
        .unwrap_or_else(|| PathBuf::from("static"))
}

// ---------------------------------------------------------------- Config

fn config_json(state: &AppState) -> Value {
    let dir = state.storage.config_dir();
    let settings = config::load_settings_at(dir, None, None, None, None);
    // API hanya has_key + hint 4 terakhir; key utuh tidak pernah keluar.
    let key_hint = credentials::key_hint(&settings.api_key);
    let mut config = json!({
        "version": VERSION,
        "provider": settings.provider,
        "base_url": settings.base_url,
        "model": settings.model,
        "gpu": {"enabled": config::gpu_enabled()},
        "fallback_models": settings.fallback_models,
        "fallback_mode": settings.fallback_mode,
        "output_dir": settings.output_dir,
        "shortcuts": config::shortcuts_json(),
        "keybindings": config::load_keybindings(dir),
        "editor": config::load_editor_prefs(dir),
        "has_key": !settings.api_key.is_empty(),
        "key_hint": key_hint,
        "providers": config::providers_json(),
        "reframe": settings.reframe,
        "min_seconds": settings.min_seconds,
        "max_seconds": settings.max_seconds,
        "clip_count": settings.clip_count,
        "whisper_model": settings.whisper_model,
        "whisper_dir": settings.whisper_dir,
        "llm_ready": settings.has_llm(),
        "storage": state.storage.summary(),
        "fonts": config::available_fonts(),
        "formats": ["9:16", "1:1", "16:9"],
        "desktop": false
    });
    if let Some(error) = &settings.api_key_error {
        config["credential_error"] = json!(error);
    }
    config
}

async fn api_config(State(state): State<AppState>) -> Json<Value> {
    Json(config_json(&state))
}

async fn api_fonts() -> Json<Value> {
    Json(json!({"fonts": config::available_fonts()}))
}

async fn api_save_keyboard(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let data = Value::Object(map);
    if let Err(error) = config::validate_keybindings(&data) {
        return error_response(error);
    }
    let path = state.storage.config_dir().join("keyboard.json");
    match config::write_json_atomic(&path, &data) {
        Ok(()) => Json(json!({"keybindings": data})).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_save_editor(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let defaults = config::editor_defaults();
    if map
        .keys()
        .any(|k| !defaults.as_object().unwrap().contains_key(k))
    {
        return bad_request("unknown editor preference");
    }
    let mut merged_input = config::load_editor_prefs(state.storage.config_dir());
    if let Some(merged_map) = merged_input.as_object_mut() {
        for (key, value) in map {
            merged_map.insert(key, value);
        }
    }
    let merged = match config::validate_editor_prefs(&merged_input) {
        Ok(merged) => merged,
        Err(error) => return error_response(error),
    };
    let path = state.storage.config_dir().join("editor.json");
    match config::write_json_atomic(&path, &merged) {
        Ok(()) => Json(json!({"editor": merged})).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_save_output(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let value = match map.get("output_dir") {
        None => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(_) => {
            return validation_error(
                "output_dir",
                "Input should be a valid string",
                "string_type",
            )
        }
    };
    if value.contains('\n')
        || value.contains('\r')
        || (!value.is_empty() && (!Path::new(&value).is_absolute() || !Path::new(&value).is_dir()))
    {
        return bad_request("output directory must be an absolute existing directory");
    }
    let env_path = state.storage.config_dir().join(".env");
    if let Err(error) = config::save_env_at(
        &env_path,
        &[("CLIPX_OUTPUT_DIR".to_string(), value.clone())],
    ) {
        return error_response(error);
    }
    let configured = state
        .storage
        .load_config()
        .get("exports_dir")
        .and_then(Value::as_str)
        .is_some_and(|v| !v.is_empty());
    if configured {
        let mut patch = Map::new();
        patch.insert("exports_dir".to_string(), json!(value));
        if let Err(error) = state.storage.save_config(&patch) {
            return error_response(error);
        }
    }
    Json(json!({"output_dir": value})).into_response()
}

// ---------------------------------------------------------------- Storage

async fn api_storage(State(state): State<AppState>) -> Json<Value> {
    Json(state.storage.status())
}

async fn api_update_storage(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    // Urutan field StorageConfigInput; key asing diabaikan pydantic.
    let mut patch = Map::new();
    for key in storage::STORAGE_KEYS {
        if let Some(value) = map.get(key) {
            if value.is_null() {
                continue;
            }
            match value.as_str() {
                Some(text) if text.chars().count() <= 400 => {
                    patch.insert(key.to_string(), value.clone());
                }
                Some(_) => {
                    return validation_error(
                        key,
                        "String should have at most 400 characters",
                        "string_too_long",
                    )
                }
                None => {
                    return validation_error(key, "Input should be a valid string", "string_type")
                }
            }
        }
    }
    // Job aktif belum ada di wave 1 (jobs kosong), jadi guard 409 asli
    // belum bisa terpicu.
    match state.storage.save_config(&patch) {
        Ok(_) => {
            project::clear_listing_cache();
            Json(state.storage.status()).into_response()
        }
        Err(error) => error_response(error),
    }
}

async fn api_cleanup_storage(State(state): State<AppState>, body: Bytes) -> Response {
    let targets = if body.is_empty() {
        None
    } else {
        let map = match body_object(&body) {
            Ok(map) => map,
            Err(response) => return response,
        };
        match map.get("targets") {
            None | Some(Value::Null) => None,
            Some(Value::Array(items)) => {
                let mut targets = Vec::new();
                for item in items {
                    match item.as_str() {
                        Some(target)
                            if [
                                "temp",
                                "cache",
                                "orphan_cutouts",
                                "orphan_renders",
                                "updates",
                                "legacy_cache",
                            ]
                            .contains(&target) =>
                        {
                            targets.push(target.to_string())
                        }
                        _ => {
                            return validation_error(
                                "targets",
                                "Input should be a valid list of cleanup targets",
                                "literal_error",
                            )
                        }
                    }
                }
                Some(targets)
            }
            Some(_) => {
                return validation_error("targets", "Input should be a valid list", "list_type")
            }
        }
    };
    match state
        .storage
        .cleanup(targets, &BTreeSet::new(), &BTreeSet::new())
    {
        Ok(mut result) => {
            result["storage"] = state.storage.status();
            Json(result).into_response()
        }
        Err(error) => error_response(error),
    }
}

async fn api_migrate_storage(State(state): State<AppState>, body: Bytes) -> Response {
    let (mut include_projects, mut include_models, mut cleanup_legacy) = (true, true, true);
    if !body.is_empty() {
        let map = match body_object(&body) {
            Ok(map) => map,
            Err(response) => return response,
        };
        for (key, slot) in [
            ("include_projects", &mut include_projects),
            ("include_models", &mut include_models),
            ("cleanup_legacy_cache", &mut cleanup_legacy),
        ] {
            if let Some(value) = map.get(key) {
                match value.as_bool() {
                    Some(flag) => *slot = flag,
                    None => {
                        return validation_error(
                            key,
                            "Input should be a valid boolean",
                            "bool_type",
                        )
                    }
                }
            }
        }
    }
    match state
        .storage
        .migrate_legacy(include_projects, include_models, cleanup_legacy)
    {
        Ok(mut result) => {
            result["storage"] = state.storage.status();
            Json(result).into_response()
        }
        Err(error) => error_response(error),
    }
}

// ---------------------------------------------------------------- Settings LLM

fn hostname_of(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_lowercase())
    }
}

struct DraftSettings {
    settings: config::Settings,
    api_key_input: String,
    preset: &'static config::Provider,
    config_dir: PathBuf,
}

/// Padanan `_draft` web.py + parse body LLMSettings: urutan validasi
/// sama untuk save/models/test. Key kosong = pakai key tersimpan
/// (enkripsi ganda) hanya bila hostname sama dengan tersimpan.
fn draft_from_body(
    state: &AppState,
    map: &Map<String, Value>,
    model_override: Option<&str>,
) -> std::result::Result<DraftSettings, Response> {
    let text_field = |key: &str, default: &str| -> std::result::Result<String, Response> {
        match map.get(key) {
            None => Ok(default.to_string()),
            Some(Value::String(text)) => Ok(text.clone()),
            Some(_) => Err(validation_error(
                key,
                "Input should be a valid string",
                "string_type",
            )),
        }
    };
    if !map.contains_key("provider") {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"detail": [{
                "type": "missing",
                "loc": ["body", "provider"],
                "msg": "Field required",
                "input": Value::Object(map.clone()),
            }]})),
        )
            .into_response());
    }
    let provider = text_field("provider", "openai")?;
    let base_url_input = text_field("base_url", "")?;
    let model_input = match model_override {
        Some(model) => model.to_string(),
        None => text_field("model", "")?,
    };
    let api_key_input = text_field("api_key", "")?;
    let fallback_models: Vec<String> = match map.get("fallback_models") {
        None => Vec::new(),
        Some(Value::Array(items)) => {
            if items.len() > 10 {
                return Err(validation_error(
                    "fallback_models",
                    "List should have at most 10 items",
                    "too_long",
                ));
            }
            let mut models = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(text) => models.push(text.to_string()),
                    None => {
                        return Err(validation_error(
                            "fallback_models",
                            "Input should be a valid string",
                            "string_type",
                        ))
                    }
                }
            }
            models
        }
        Some(_) => {
            return Err(validation_error(
                "fallback_models",
                "Input should be a valid list",
                "list_type",
            ))
        }
    };
    let fallback_mode = match text_field("fallback_mode", "manual")? {
        value if value == "manual" || value == "auto" => value,
        _ => {
            return Err(validation_error(
                "fallback_mode",
                "Input should be 'manual' or 'auto'",
                "literal_error",
            ))
        }
    };
    if !config::PROVIDERS.iter().any(|p| p.name == provider) {
        return Err(bad_request("unknown provider"));
    }
    let preset = config::provider_preset(&provider);
    let base_url = {
        let trimmed = base_url_input.trim();
        if trimmed.is_empty() {
            preset.base_url.to_string()
        } else {
            trimmed.to_string()
        }
    };
    if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
        return Err(bad_request("base URL must start with http:// or https://"));
    }
    let single_line = [&base_url, &model_input, &api_key_input]
        .into_iter()
        .chain(fallback_models.iter())
        .all(|value| !value.contains('\n') && !value.contains('\r'));
    if !single_line {
        return Err(bad_request("values must be a single line"));
    }
    let model = {
        let trimmed = model_input.trim();
        if trimmed.is_empty() {
            preset.model.to_string()
        } else {
            trimmed.to_string()
        }
    };
    if model.is_empty() {
        return Err(bad_request("model is required for a custom endpoint"));
    }
    let config_dir = state.storage.config_dir().to_path_buf();
    let mut draft = config::load_settings_at(
        &config_dir,
        Some(&provider),
        Some(&base_url),
        Some(&model),
        None,
    );
    let saved = config::load_settings_at(&config_dir, None, None, None, None);
    let same_host = hostname_of(&base_url) == hostname_of(&saved.base_url);
    draft.api_key = if !api_key_input.trim().is_empty() {
        api_key_input.trim().to_string()
    } else if same_host {
        saved.api_key.clone()
    } else {
        String::new()
    };
    if fallback_models.iter().any(|value| value.contains(',')) {
        return Err(bad_request("fallback model IDs cannot contain commas"));
    }
    draft.fallback_models = fallback_models;
    draft.fallback_mode = fallback_mode;
    draft.clamp();
    Ok(DraftSettings {
        settings: draft,
        api_key_input,
        preset,
        config_dir,
    })
}

async fn api_save_settings(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let fields_set: BTreeSet<&str> = map.keys().map(String::as_str).collect();
    if let Some(gpu) = map.get("gpu") {
        if !gpu.is_null() {
            let enabled = gpu.get("enabled").and_then(Value::as_bool);
            match enabled {
                Some(enabled) => {
                    let env_path = state.storage.config_dir().join(".env");
                    if let Err(error) = config::save_env_at(
                        &env_path,
                        &[("CLIPX_GPU_ENABLED".to_string(), enabled.to_string())],
                    ) {
                        return error_response(error);
                    }
                    if fields_set.iter().all(|field| *field == "gpu") {
                        return Json(config_json(&state)).into_response();
                    }
                }
                None => {
                    return validation_error(
                        "gpu",
                        "Input should be a valid dictionary",
                        "dict_type",
                    )
                }
            }
        }
    }
    let DraftSettings {
        settings: draft,
        api_key_input,
        preset,
        config_dir,
    } = match draft_from_body(&state, &map, None) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let updates = vec![
        ("LLM_PROVIDER".to_string(), draft.provider.clone()),
        ("LLM_BASE_URL".to_string(), draft.base_url.clone()),
        ("LLM_MODEL".to_string(), draft.model.clone()),
        (
            "LLM_FALLBACK_MODELS".to_string(),
            draft.fallback_models.join(","),
        ),
        ("LLM_FALLBACK_MODE".to_string(), draft.fallback_mode.clone()),
    ];
    // Key baru: enkripsi ganda dulu, sebelum .env disentuh. Gagal
    // enkripsi/DPAPI = seluruh simpan ditolak, key lama utuh, tidak
    // ada fallback plaintext — termasuk provider localhost/custom.
    // Field provider lama (hasil migrasi) dibuang supaya key basi
    // tidak hidup lagi sebagai fallback.
    if !api_key_input.trim().is_empty() {
        let removes: Vec<&str> = [preset.key_env, "OPENAI_API_KEY"]
            .into_iter()
            .filter(|field| *field != "LLM_API_KEY")
            .collect();
        if let Err(error) = credentials::update_secrets(
            &config_dir,
            &[("LLM_API_KEY".to_string(), api_key_input.trim().to_string())],
            &removes,
        ) {
            return error_response(error);
        }
    }
    let env_path = state.storage.config_dir().join(".env");
    match config::save_env_at(&env_path, &updates) {
        Ok(()) => Json(config_json(&state)).into_response(),
        Err(error) => error_response(error),
    }
}

/// POST /api/settings/models: daftar model provider (wave 3 llm).
/// HTTP blocking jalan di spawn_blocking, tidak menahan runtime axum.
async fn api_settings_models(State(state): State<AppState>, body: Bytes) -> Response {
    let mut map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    // Asli: body.model = body.model or "-" supaya custom tanpa model
    // tetap bisa list.
    let model_empty = map
        .get("model")
        .and_then(Value::as_str)
        .is_none_or(|m| m.is_empty());
    if model_empty {
        map.insert("model".to_string(), json!("-"));
    }
    let draft = match draft_from_body(&state, &map, None) {
        Ok(draft) => draft.settings,
        Err(response) => return response,
    };
    match tokio::task::spawn_blocking(move || llm::list_models(&draft)).await {
        Ok(Ok(models)) => Json(json!({"ok": true, "models": models})).into_response(),
        Ok(Err(message)) => {
            Json(json!({"ok": false, "models": [], "message": message})).into_response()
        }
        Err(error) => Json(json!({
            "ok": false, "models": [],
            "message": format!("Could not list models: {error}"),
        }))
        .into_response(),
    }
}

/// POST /api/settings/test: chat "Reply with the word OK." (wave 3).
async fn api_settings_test(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let mut draft = match draft_from_body(&state, &map, params.get("model").map(String::as_str)) {
        Ok(draft) => draft.settings,
        Err(response) => return response,
    };
    draft.fallback_mode = "manual".to_string();
    draft.fallback_models = Vec::new();
    let dir = state.storage.config_dir().to_path_buf();
    let model_name = draft.model.clone();
    let result = tokio::task::spawn_blocking(move || {
        llm::chat(
            &dir,
            &draft,
            &json!([{"role": "user", "content": "Reply with the word OK."}]),
            60,
            None,
            "test",
            None,
        )
    })
    .await;
    match result {
        Ok(Ok(answer)) => Json(json!({
            "ok": true,
            "model": answer.model,
            "message": format!(
                "{} replied: {}",
                model_name,
                answer.text.trim().chars().take(60).collect::<String>()
            ),
        }))
        .into_response(),
        Ok(Err(error)) => Json(json!({
            "ok": false,
            "message": error.to_string().chars().take(400).collect::<String>(),
        }))
        .into_response(),
        Err(error) => Json(json!({
            "ok": false,
            "message": format!("{error}").chars().take(400).collect::<String>(),
        }))
        .into_response(),
    }
}

// ---------------------------------------------------------------- Projects

fn valid_id(pid: &str) -> std::result::Result<&str, Response> {
    // _id web.py: HTTPException 400 "invalid id" (beda pesan project.py).
    if (6..=16).contains(&pid.len())
        && pid
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        Ok(pid)
    } else {
        Err(bad_request("invalid id"))
    }
}

fn load_project(state: &AppState, pid: &str) -> std::result::Result<Value, Response> {
    valid_id(pid)?;
    let mut data = project::load(&state.storage, pid).map_err(error_response)?;
    if let Some(clips) = data.get_mut("clips").and_then(Value::as_array_mut) {
        for clip in clips {
            if let Some(map) = clip.as_object_mut() {
                map.entry("hook".to_string()).or_insert_with(|| json!(""));
                map.entry("description".to_string())
                    .or_insert_with(|| json!(""));
            }
        }
    }
    Ok(data)
}

async fn api_projects(State(state): State<AppState>) -> Json<Value> {
    let rows: Vec<Value> = project::list_all(&state.storage)
        .iter()
        .map(|p| {
            let pid = p.get("id").and_then(Value::as_str).unwrap_or("");
            json!({
                "id": p.get("id").cloned().unwrap_or(Value::Null),
                "name": p.get("name").cloned().unwrap_or(Value::Null),
                "created": p.get("created").cloned().unwrap_or(Value::Null),
                "updated": p.get("updated").cloned().unwrap_or(Value::Null),
                "status": p.get("status").cloned().unwrap_or(Value::Null),
                "duration": p.get("source").and_then(|s| s.get("duration")).cloned().unwrap_or_else(|| json!(0)),
                "clip_count": p.get("clips").and_then(Value::as_array).map_or(0, Vec::len),
                "render_count": p.get("renders").and_then(Value::as_array).map_or(0, Vec::len),
                "thumb": format!("/media/{pid}/thumb.jpg")
            })
        })
        .collect();
    Json(Value::Array(rows))
}

fn parse_iso_timestamp(text: &str) -> f64 {
    // Cukup untuk format project/render: tanggal, T, fraksi, Z/offset.
    let text = text.trim();
    if text.len() < 10 {
        return 0.0;
    }
    let parse = |slice: &str| slice.parse::<i64>().unwrap_or(0);
    let year = parse(&text[0..4]);
    let month = parse(&text[5..7]) as u32;
    let day = parse(&text[8..10]) as u32;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return 0.0;
    }
    let mut seconds = config::days_from_civil(year, month, day) * 86_400;
    let mut fraction = 0.0f64;
    if text.len() > 10 {
        let time = &text[11..];
        if time.len() >= 8 {
            seconds += parse(&time[0..2]) * 3600 + parse(&time[3..5]) * 60 + parse(&time[6..8]);
            let rest = &time[8..];
            let (frac, offset) = if let Some(stripped) = rest.strip_prefix('.') {
                let digits: String = stripped
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                let value = format!("0.{digits}").parse::<f64>().unwrap_or(0.0);
                (value, &stripped[digits.len()..])
            } else {
                (0.0, rest)
            };
            fraction = frac;
            if offset != "Z" && offset.len() >= 3 {
                let sign = if offset.starts_with('-') { -1 } else { 1 };
                let cleaned: String = offset.chars().filter(|c| c.is_ascii_digit()).collect();
                if cleaned.len() >= 4 {
                    let hours: i64 = cleaned[0..2].parse().unwrap_or(0);
                    let minutes: i64 = cleaned[2..4].parse().unwrap_or(0);
                    seconds -= sign * (hours * 3600 + minutes * 60);
                }
            }
        }
    }
    seconds as f64 + fraction
}

fn quote_path(text: &str) -> String {
    // urllib quote(safe="/")
    let mut out = String::new();
    for byte in text.bytes() {
        let ch = byte as char;
        if ch.is_ascii_alphanumeric() || "_.-~/".contains(ch) {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

async fn api_renders(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let query = params.get("q").cloned().unwrap_or_default();
    let range = params.get("range").map(String::as_str).unwrap_or("all");
    let sort = params.get("sort").map(String::as_str).unwrap_or("newest");
    if !["all", "today", "week"].contains(&range) {
        return validation_error(
            "range",
            "Input should be 'all', 'today' or 'week'",
            "literal_error",
        );
    }
    if !["newest", "score", "duration"].contains(&sort) {
        return validation_error(
            "sort",
            "Input should be 'newest', 'score' or 'duration'",
            "literal_error",
        );
    }
    let offset: i64 = match params.get("offset") {
        None => 0,
        Some(value) => match value.parse() {
            Ok(parsed) => parsed,
            Err(_) => {
                return validation_error("offset", "Input should be a valid integer", "int_parsing")
            }
        },
    };
    let limit: i64 = match params.get("limit") {
        None => 48,
        Some(value) => match value.parse() {
            Ok(parsed) => parsed,
            Err(_) => {
                return validation_error("limit", "Input should be a valid integer", "int_parsing")
            }
        },
    };
    if offset < 0 || !(1..=200).contains(&limit) || query.chars().count() > 500 {
        return bad_request(
            "offset must be nonnegative, limit 1..200, search at most 500 characters",
        );
    }
    // shortcut: cutoff today/week dihitung UTC, bukan timezone lokal
    // (std tanpa tz); selisih hanya di tepi tengah malam lokal.
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let today = now_secs - now_secs.rem_euclid(86_400);
    let cutoff = match range {
        "today" => Some(today as f64),
        "week" => Some((today - 6 * 86_400) as f64),
        _ => None,
    };
    let needle = query.trim().to_lowercase();
    let mut rows: Vec<Value> = project::list_renders(&state.storage)
        .into_iter()
        .filter(|row| {
            let title = row.get("title").and_then(Value::as_str).unwrap_or("");
            let name = row
                .get("project_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let matches =
                needle.is_empty() || format!("{title} {name}").to_lowercase().contains(&needle);
            let created =
                parse_iso_timestamp(row.get("created").and_then(Value::as_str).unwrap_or(""));
            matches && cutoff.is_none_or(|cutoff| cutoff <= created)
        })
        .collect();
    rows.sort_by(|a, b| {
        let created_a = parse_iso_timestamp(a.get("created").and_then(Value::as_str).unwrap_or(""));
        let created_b = parse_iso_timestamp(b.get("created").and_then(Value::as_str).unwrap_or(""));
        let primary = |row: &Value, created: f64| match sort {
            "newest" => created,
            key => row.get(key).and_then(Value::as_f64).unwrap_or(0.0),
        };
        primary(b, created_b)
            .partial_cmp(&primary(a, created_a))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                created_b
                    .partial_cmp(&created_a)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| {
                b.get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .cmp(a.get("id").and_then(Value::as_str).unwrap_or(""))
            })
    });
    let total = rows.len();
    let start = (offset as usize).min(total);
    let end = (start + limit as usize).min(total);
    let mut items: Vec<Value> = rows[start..end].to_vec();
    for row in items.iter_mut() {
        let pid = row
            .get("project_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let file = row
            .get("file")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rid = row
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        row["url"] = json!(format!("/media/{pid}/{}", quote_path(&file)));
        row["thumbnail"] = json!(format!("/media/{pid}/render-thumbs/{rid}.jpg"));
    }
    Json(json!({"items": items, "total": total, "offset": offset, "limit": limit})).into_response()
}

async fn api_get_project(State(state): State<AppState>, UrlPath(pid): UrlPath<String>) -> Response {
    let mut data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    if let Some(map) = data.as_object_mut() {
        map.entry("branding".to_string())
            .or_insert_with(|| json!({}));
    }
    let override_branding = data.get("branding").cloned().unwrap_or_else(|| json!({}));
    let effective =
        config::effective_branding(state.storage.config_dir(), Some(&override_branding));
    data["branding_effective"] = effective.clone();
    let project_style = data.get("style").cloned().unwrap_or_else(|| json!({}));
    if let Some(clips) = data.get_mut("clips").and_then(Value::as_array_mut) {
        for clip in clips.iter_mut() {
            let mut style = project_style.clone();
            if let (Some(style_map), Some(clip_style)) = (
                style.as_object_mut(),
                clip.get("style").and_then(Value::as_object),
            ) {
                for (key, value) in clip_style {
                    style_map.insert(key.clone(), value.clone());
                }
            }
            let anchor = config::caption_anchor(clip, &style, &effective);
            clip["caption_anchor"] = anchor;
        }
    }
    data["source_url"] = json!(format!("/media/{pid}/source"));
    if let Some(renders) = data.get_mut("renders").and_then(Value::as_array_mut) {
        for render in renders.iter_mut() {
            let file = render
                .get("file")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            render["url"] = json!(format!("/media/{pid}/{file}"));
            render["download"] = json!(format!("/media/{pid}/{file}?download=1"));
        }
    }
    Json(data).into_response()
}

async fn api_delete_project(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
) -> Response {
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    match project::delete(&state.storage, &pid) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(error) => error_response(error),
    }
}

// ---------------------------------------------------------------- Branding & templates

async fn api_get_branding(State(state): State<AppState>) -> Json<Value> {
    Json(config::load_branding(state.storage.config_dir()))
}

async fn api_put_branding(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let data = Value::Object(map);
    let current = config::load_branding(state.storage.config_dir());
    if let Err(error) = config::validate_branding(&data, Some(&current)) {
        return error_response(error);
    }
    let merged = config::merge_branding(&current, &data);
    let path = state.storage.config_dir().join("branding.json");
    match config::write_json_atomic(&path, &merged) {
        Ok(()) => Json(merged).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_layout_templates() -> Json<Value> {
    let templates: Vec<Value> = config::layout_templates()
        .iter()
        .filter_map(|t| {
            t["id"]
                .as_str()
                .and_then(|tid| config::resolve_layout_template(tid).ok())
        })
        .collect();
    Json(json!({"templates": templates}))
}

async fn api_jobs(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let active = query
        .get("active")
        .is_some_and(|value| value != "0" && !value.is_empty());
    Json(Value::Array(state.jobs.list(active)))
}

async fn api_get_job(State(state): State<AppState>, UrlPath(jid): UrlPath<String>) -> Response {
    if let Err(response) = valid_id(&jid) {
        return response;
    }
    match state.jobs.get(&jid) {
        Some(job) => Json(job).into_response(),
        None => detail(StatusCode::NOT_FOUND, "job not found"),
    }
}

async fn api_cancel_job(State(state): State<AppState>, UrlPath(jid): UrlPath<String>) -> Response {
    if let Err(response) = valid_id(&jid) {
        return response;
    }
    match state.jobs.cancel(&jid) {
        Some(job) => Json(job).into_response(),
        None => detail(StatusCode::NOT_FOUND, "job not found"),
    }
}

// ---------------------------------------------------------------- Jobs
// Registry job pola asli (web.py Job/_submit/_event/_prune): bentuk
// publik sama persis, antrian dibatasi, job selesai di-prune (ADR-016).
// Wave 4 memakai untuk unduh model; pipeline wave 7 memakai pola sama.

#[derive(Clone)]
struct Job {
    id: String,
    kind: String,
    project_id: Option<String>,
    status: String,
    stage: String,
    message: String,
    progress: f64,
    error: String,
    result: Option<Value>,
    model: String,
    source_url: String,
    cancel: Arc<AtomicBool>,
}

impl Job {
    fn public(&self) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "project_id": self.project_id,
            "status": self.status,
            "stage": self.stage,
            "message": self.message,
            "progress": self.progress,
            "error": self.error,
            "result": self.result,
            "model": self.model,
            "source_url": self.source_url,
        })
    }
}

#[derive(Default)]
struct Jobs {
    inner: Mutex<Vec<Job>>,
}

impl Jobs {
    fn prune(jobs: &mut Vec<Job>) {
        // Simpan 50 job selesai terakhir, seperti _prune asli.
        let finished: Vec<usize> = jobs
            .iter()
            .enumerate()
            .filter(|(_, job)| matches!(job.status.as_str(), "done" | "error" | "cancelled"))
            .map(|(index, _)| index)
            .collect();
        if finished.len() > 50 {
            let remove: std::collections::HashSet<usize> =
                finished[..finished.len() - 50].iter().copied().collect();
            let mut index = 0;
            jobs.retain(|_| {
                let keep = !remove.contains(&index);
                index += 1;
                keep
            });
        }
    }

    fn list(&self, active: bool) -> Vec<Value> {
        let jobs = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        jobs.iter()
            .filter(|job| !active || matches!(job.status.as_str(), "queued" | "running"))
            .map(Job::public)
            .collect()
    }

    fn get(&self, jid: &str) -> Option<Value> {
        let jobs = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        jobs.iter().find(|job| job.id == jid).map(Job::public)
    }

    fn cancel(&self, jid: &str) -> Option<Value> {
        let mut jobs = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let job = jobs.iter_mut().find(|job| job.id == jid)?;
        job.cancel.store(true, Ordering::Relaxed);
        if job.status == "queued" {
            job.status = "cancelled".to_string();
            job.stage = "cancelled".to_string();
        }
        let public = job.public();
        Self::prune(&mut jobs);
        Some(public)
    }

    fn event(&self, jid: &str, stage: &str, message: &str, progress: f64) {
        let mut jobs = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = jobs.iter_mut().find(|job| job.id == jid) {
            job.stage = stage.to_string();
            job.message = message.chars().take(2000).collect();
            job.progress = progress.clamp(0.0, 1.0);
        }
    }

    /// Padanan `_submit`: balas `{job}` status queued, kerja di thread.
    /// `work(cancel, progress)` mengembalikan result dict job.
    fn submit<F>(self: &Arc<Self>, kind: &str, work: F) -> std::result::Result<Value, Response>
    where
        F: FnOnce(&AtomicBool, &(dyn Fn(f64, &str) + Sync)) -> config::Result<Value>
            + Send
            + 'static,
    {
        self.submit_full(kind, None, move |cancel, progress| {
            work(cancel, &|frac, message| progress("download", frac, message))
        })
    }

    /// `_submit` dengan project_id (cek idle 409) + stage progress.
    fn submit_full<F>(
        self: &Arc<Self>,
        kind: &str,
        project_id: Option<String>,
        work: F,
    ) -> std::result::Result<Value, Response>
    where
        F: FnOnce(&AtomicBool, &(dyn Fn(&str, f64, &str) + Sync)) -> config::Result<Value>
            + Send
            + 'static,
    {
        let id = {
            let mut bytes = [0u8; 6];
            // Id acak 12 hex seperti uuid4().hex[:12] asli.
            if getrandom::fill(&mut bytes).is_err() {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                bytes.copy_from_slice(&nanos.to_le_bytes()[..6]);
            }
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            id: id.clone(),
            kind: kind.to_string(),
            project_id: project_id.clone(),
            status: "queued".to_string(),
            stage: "queued".to_string(),
            message: "waiting for the worker".to_string(),
            progress: 0.0,
            error: String::new(),
            result: None,
            model: String::new(),
            source_url: String::new(),
            cancel: cancel.clone(),
        };
        let public = {
            let mut jobs = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if project_id.is_some()
                && jobs.iter().any(|job| {
                    job.project_id == project_id
                        && matches!(job.status.as_str(), "queued" | "running")
                })
            {
                return Err(detail(StatusCode::CONFLICT, "project has an active job"));
            }
            let active = jobs
                .iter()
                .filter(|job| matches!(job.status.as_str(), "queued" | "running"))
                .count();
            if active >= 100 {
                return Err(detail(StatusCode::TOO_MANY_REQUESTS, "job queue is full"));
            }
            let public = job.public();
            jobs.push(job);
            public
        };
        let registry = self.clone();
        std::thread::spawn(move || {
            {
                let mut jobs = registry.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(job) = jobs.iter_mut().find(|job| job.id == id) {
                    if job.status != "cancelled" {
                        job.status = "running".to_string();
                    }
                }
            }
            let progress_registry = registry.clone();
            let progress_id = id.clone();
            let progress = move |stage: &str, frac: f64, message: &str| {
                progress_registry.event(&progress_id, stage, message, frac);
            };
            let outcome = if cancel.load(Ordering::Relaxed) {
                Err(Error::Runtime("cancelled".to_string()))
            } else {
                work(&cancel, &progress)
            };
            let mut jobs = registry.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(job) = jobs.iter_mut().find(|job| job.id == id) {
                match outcome {
                    Ok(result) => {
                        // _consume asli: result mulai {project_id} lalu update.
                        let mut merged = json!({"project_id": job.project_id});
                        if let (Some(target), Some(source)) =
                            (merged.as_object_mut(), result.as_object())
                        {
                            for (key, value) in source {
                                target.insert(key.clone(), value.clone());
                            }
                        }
                        job.result = Some(merged);
                        job.status = if cancel.load(Ordering::Relaxed) {
                            "cancelled".to_string()
                        } else {
                            "done".to_string()
                        };
                        job.stage = job.status.clone();
                        if job.status == "done" {
                            job.progress = 1.0;
                        }
                    }
                    Err(error) => {
                        job.status = if cancel.load(Ordering::Relaxed) {
                            "cancelled".to_string()
                        } else {
                            "error".to_string()
                        };
                        job.stage = job.status.clone();
                        job.error = error.to_string();
                        job.message = error.to_string();
                    }
                }
            }
            Jobs::prune(&mut jobs);
        });
        Ok(json!({"job": public}))
    }
}

// ---------------------------------------------------------------- Whisper
// Route 73-78 ROUTES.md. Bentuk respons sama asli; nilai preset GGML
// dan custom HF ditolak jujur (ADR-021).

fn whisper_settings(state: &AppState) -> config::Settings {
    config::load_settings_at(state.storage.config_dir(), None, None, None, None)
}

fn whisper_status(state: &AppState, model: &str, dir: &str) -> Value {
    transcribe::models_status(model, dir, &state.storage.whisper_models_dir())
}

/// Validasi field string pydantic: required/min/max/type persis rekaman.
fn body_string(
    map: &Map<String, Value>,
    field: &str,
    required: bool,
    min_len: usize,
    max_len: usize,
) -> std::result::Result<Option<String>, Response> {
    match map.get(field) {
        None => {
            if required {
                Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"detail": [{
                        "type": "missing",
                        "loc": ["body", field],
                        "msg": "Field required",
                        "input": Value::Object(map.clone()),
                    }]})),
                )
                    .into_response())
            } else {
                Ok(None)
            }
        }
        Some(Value::Null) if !required => Ok(None),
        Some(Value::String(text)) => {
            let len = text.chars().count();
            if len < min_len {
                Err(validation_ctx(
                    field,
                    "string_too_short",
                    &format!("String should have at least {min_len} character"),
                    json!(text),
                    json!({"min_length": min_len}),
                ))
            } else if len > max_len {
                Err(validation_ctx(
                    field,
                    "string_too_long",
                    &format!("String should have at most {max_len} characters"),
                    json!(text),
                    json!({"max_length": max_len}),
                ))
            } else {
                Ok(Some(text.clone()))
            }
        }
        Some(other) => Err(validation_ctx(
            field,
            "string_type",
            "Input should be a valid string",
            other.clone(),
            json!({}),
        )),
    }
}

fn whisper_source_body(body: &Bytes) -> std::result::Result<Map<String, Value>, Response> {
    body_object(body)
}

fn validate_whisper_dir(value: &str) -> std::result::Result<String, Response> {
    let cleaned = value.trim();
    if cleaned.contains('\n') || cleaned.contains('\r') {
        return Err(bad_request("lokasi folder model tidak valid"));
    }
    if cleaned.is_empty() {
        return Ok(String::new());
    }
    let target = Path::new(cleaned);
    if !target.is_absolute() {
        return Err(bad_request(
            "folder model harus berupa path lengkap (mis. D:\\Models\\Whisper)",
        ));
    }
    std::fs::create_dir_all(target)
        .map_err(|error| bad_request(&format!("tidak bisa membuat folder model: {error}")))?;
    if !target.is_dir() {
        return Err(bad_request("path tujuan bukan folder"));
    }
    Ok(config::path_str(target))
}

fn save_whisper_env(
    state: &AppState,
    updates: &[(String, String)],
) -> std::result::Result<(), Response> {
    config::save_env_at(&state.storage.config_dir().join(".env"), updates).map_err(error_response)
}

async fn api_whisper_models(State(state): State<AppState>) -> Json<Value> {
    let settings = whisper_settings(&state);
    Json(whisper_status(
        &state,
        &settings.whisper_model,
        &settings.whisper_dir,
    ))
}

async fn api_whisper_dir(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match whisper_source_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let raw = match body_string(&map, "whisper_dir", false, 0, 400) {
        Ok(value) => value.unwrap_or_default(),
        Err(response) => return response,
    };
    let value = match validate_whisper_dir(&raw) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if let Err(response) = save_whisper_env(&state, &[("WHISPER_DIR".into(), value.clone())]) {
        return response;
    }
    let settings = whisper_settings(&state);
    Json(json!({
        "whisper_dir": value,
        "config": config_json(&state),
        "whisper": whisper_status(&state, &settings.whisper_model, &value),
    }))
    .into_response()
}

async fn api_whisper_inspect(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match whisper_source_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let source = match body_string(&map, "source", true, 1, 300) {
        Ok(value) => value.unwrap_or_default(),
        Err(response) => return response,
    };
    let settings = whisper_settings(&state);
    match transcribe::inspect_source(
        &source,
        &settings.whisper_dir,
        &state.storage.whisper_models_dir(),
    ) {
        Ok(info) => Json(info).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_whisper_select(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match whisper_source_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let source = match body_string(&map, "source", true, 1, 300) {
        Ok(value) => value.unwrap_or_default(),
        Err(response) => return response,
    };
    let parsed = match transcribe::parse_source(&source) {
        Ok(parsed) => parsed,
        Err(error) => return error_response(error),
    };
    let model_arg = parsed.model_arg();
    if let Err(response) = save_whisper_env(&state, &[("WHISPER_MODEL".into(), model_arg.clone())])
    {
        return response;
    }
    let settings = whisper_settings(&state);
    Json(json!({
        "config": config_json(&state),
        "whisper": whisper_status(&state, &model_arg, &settings.whisper_dir),
    }))
    .into_response()
}

async fn api_whisper_download(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match whisper_source_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let source = match body_string(&map, "source", true, 1, 300) {
        Ok(value) => value.unwrap_or_default(),
        Err(response) => return response,
    };
    // Custom HF ditolak sebelum job dibuat (asli: job gagal belakangan).
    if let Err(error) = transcribe::parse_source(&source) {
        return error_response(error);
    }
    let activate = match map.get("activate") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => {
            return validation_error("activate", "Input should be a valid boolean", "bool_type")
        }
    };
    let cache_dir_input = match body_string(&map, "cache_dir", false, 0, 400) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let chosen_dir = match cache_dir_input {
        Some(raw) => {
            let value = match validate_whisper_dir(&raw) {
                Ok(value) => value,
                Err(response) => return response,
            };
            if let Err(response) =
                save_whisper_env(&state, &[("WHISPER_DIR".into(), value.clone())])
            {
                return response;
            }
            value
        }
        None => whisper_settings(&state).whisper_dir,
    };
    let default_dir = state.storage.whisper_models_dir();
    let env_path = state.storage.config_dir().join(".env");
    match state.jobs.submit("model", move |cancel, progress| {
        let result = transcribe::download_model(
            &source,
            &chosen_dir,
            &default_dir,
            Some(progress),
            Some(cancel),
        )?;
        if activate {
            if let Some(model) = result["model"].as_str() {
                config::save_env_at(&env_path, &[("WHISPER_MODEL".into(), model.to_string())])?;
            }
        }
        Ok(result)
    }) {
        Ok(job) => Json(job).into_response(),
        Err(response) => response,
    }
}

async fn api_whisper_delete(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match whisper_source_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let source = match body_string(&map, "source", true, 1, 300) {
        Ok(value) => value.unwrap_or_default(),
        Err(response) => return response,
    };
    let settings = whisper_settings(&state);
    let parsed = match transcribe::parse_source(&source) {
        Ok(parsed) => parsed,
        Err(error) => return error_response(error),
    };
    let model_arg = parsed.model_arg();
    let result = match transcribe::delete_model(
        &source,
        &settings.whisper_dir,
        &state.storage.whisper_models_dir(),
    ) {
        Ok(result) => result,
        Err(error) => return error_response(error),
    };
    let mut current = settings.whisper_model.clone();
    // Padanan asli: model aktif yang dihapus (selain low) balik ke low.
    let current_arg = transcribe::parse_source(&current)
        .map(|source| source.model_arg())
        .unwrap_or_else(|_| current.clone());
    if current_arg == model_arg && model_arg != "ggml-small.bin" {
        if let Err(response) =
            save_whisper_env(&state, &[("WHISPER_MODEL".into(), "ggml-small.bin".into())])
        {
            return response;
        }
        current = "ggml-small.bin".to_string();
    }
    let mut response = result;
    response["config"] = config_json(&state);
    response["whisper"] = whisper_status(&state, &current, &settings.whisper_dir);
    Json(response).into_response()
}

// ---------------------------------------------------------------- Vision
// Route 54/71/72 ROUTES.md penuh wave 5 (ADR-022): models status/unduh
// job, faces layout YuNet. Route tambahan select/custom/delete untuk
// tier + model kustom DWYOR (di luar inventaris 96 asli, tidak
// dihitung). Cutout (79) + track-face (80): error-path sama asli,
// eksekusi 501 jujur sampai pipeline/render wave 6-7 (tidak dihitung
// penuh wave 6 (overlay render siap).

async fn api_models(State(state): State<AppState>) -> Json<Value> {
    Json(background::status_json(
        state.storage.config_dir(),
        &state.storage.models_dir(),
    ))
}

async fn api_model_download(
    State(state): State<AppState>,
    UrlPath(model_id): UrlPath<String>,
) -> Response {
    // Asli: id di luar MODELS -> 404 "unknown model" sebelum job.
    let Some(model) = background::model_by_id(&model_id) else {
        return detail(StatusCode::NOT_FOUND, "unknown model");
    };
    let models_root = state.storage.models_dir();
    let id = model.id.to_string();
    match state.jobs.submit("model", move |cancel, progress| {
        background::download(
            &id,
            &models_root,
            Some(cancel),
            Some(&|frac| {
                progress(frac, &format!("Downloading {id}"));
            }),
        )
    }) {
        Ok(job) => Json(job).into_response(),
        Err(response) => response,
    }
}

async fn api_model_select(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let tier = map.get("tier").and_then(Value::as_str);
    let face_source = map.get("face_source").and_then(Value::as_str);
    if tier.is_none() && face_source.is_none() {
        return bad_request("tier or face_source is required");
    }
    match background::select(state.storage.config_dir(), tier, face_source) {
        Ok(_) => Json(background::status_json(
            state.storage.config_dir(),
            &state.storage.models_dir(),
        ))
        .into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_model_custom(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let kind = map.get("kind").and_then(Value::as_str).unwrap_or("");
    let path = map.get("path").and_then(Value::as_str).unwrap_or("");
    let confirm = map.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    if path.is_empty() {
        return bad_request("path of a local .onnx file is required");
    }
    // URL kustom tidak diunduh (ADR-022): hanya file lokal pilihan user.
    if path.starts_with("http://") || path.starts_with("https://") {
        return bad_request(
            "custom models are local .onnx files only; downloading a custom model from a URL is not supported",
        );
    }
    let config_dir = state.storage.config_dir().to_path_buf();
    let models_root = state.storage.models_dir();
    let kind = kind.to_string();
    let source = PathBuf::from(path);
    match tokio::task::spawn_blocking(move || {
        background::register_custom(&config_dir, &models_root, &kind, &source, confirm)
    })
    .await
    {
        Ok(Ok(result)) => Json(result).into_response(),
        Ok(Err(error)) => error_response(error),
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("custom model registration failed: {error}"),
        ),
    }
}

async fn api_model_delete(
    State(state): State<AppState>,
    UrlPath(model_id): UrlPath<String>,
) -> Response {
    match background::delete(
        &model_id,
        state.storage.config_dir(),
        &state.storage.models_dir(),
    ) {
        Ok(mut result) => {
            result["models"] =
                background::status_json(state.storage.config_dir(), &state.storage.models_dir());
            Json(result).into_response()
        }
        Err(Error::Value(message)) if message == "unknown model" => {
            detail(StatusCode::NOT_FOUND, "unknown model")
        }
        Err(error) => error_response(error),
    }
}

/// Padanan `_find` web.py untuk clip: id tidak valid 400, absen 404.
fn find_clip<'a>(project: &'a Value, cid: &str) -> std::result::Result<&'a Value, Response> {
    valid_id(cid)?;
    project
        .get("clips")
        .and_then(Value::as_array)
        .and_then(|clips| {
            clips
                .iter()
                .find(|clip| clip.get("id").and_then(Value::as_str) == Some(cid))
        })
        .ok_or_else(|| detail(StatusCode::NOT_FOUND, "item not found"))
}

/// Padanan `_media_slots` asli: maks 3 preview worker bersamaan.
static MEDIA_SLOTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct MediaSlot;

impl MediaSlot {
    fn acquire() -> Option<MediaSlot> {
        let mut current = MEDIA_SLOTS.load(Ordering::Relaxed);
        loop {
            if current >= 3 {
                return None;
            }
            match MEDIA_SLOTS.compare_exchange_weak(
                current,
                current + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(MediaSlot),
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for MediaSlot {
    fn drop(&mut self) {
        MEDIA_SLOTS.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn api_clip_faces(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    let project = match load_project(&state, &pid) {
        Ok(project) => project,
        Err(response) => return response,
    };
    let clip = match find_clip(&project, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    let Some(_slot) = MediaSlot::acquire() else {
        return detail(StatusCode::TOO_MANY_REQUESTS, "preview workers busy");
    };
    let prefs = background::load_prefs(state.storage.config_dir());
    let model_path = match background::resolve_face(&prefs, &state.storage.models_dir()) {
        Ok(path) => path,
        Err(error) => return detail(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let source = project.get("source").cloned().unwrap_or_else(|| json!({}));
    let video = PathBuf::from(source.get("path").and_then(Value::as_str).unwrap_or(""));
    let width = source.get("width").and_then(Value::as_i64).unwrap_or(0);
    let height = source.get("height").and_then(Value::as_i64).unwrap_or(0);
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let outcome = tokio::task::spawn_blocking(move || {
        face::layout_faces(
            &video,
            width,
            height,
            start,
            end,
            &model_path,
            std::time::Duration::from_secs(20),
            None,
        )
    })
    .await;
    match outcome {
        Ok(Ok(faces)) => Json(json!({"faces": faces})).into_response(),
        // Pemetaan error sama asli: Cancelled 499, Timeout 504,
        // OSError/Runtime/Value 400.
        Ok(Err(error)) => {
            let message = error.to_string();
            if message.contains("timed out") {
                detail(StatusCode::GATEWAY_TIMEOUT, "face sampling timed out")
            } else if message.contains("cancelled") {
                detail(
                    StatusCode::from_u16(499).unwrap(),
                    "face sampling cancelled",
                )
            } else {
                detail(StatusCode::BAD_REQUEST, &message)
            }
        }
        Err(error) => detail(
            StatusCode::BAD_REQUEST,
            &format!("face sampling failed: {error}"),
        ),
    }
}

/// Validasi body cutout/track-face pola pydantic asli (422 sebelum
/// handler): box wajib dict, model literal, overlay_id pola, x/y/w
/// rentang, ref_time >= 0.
fn vision_body(body: &Bytes, kind: &str) -> std::result::Result<Map<String, Value>, Response> {
    let map = body_object(body)?;
    match map.get("box") {
        // Bentuk 422 pydantic asli: input = body utuh untuk missing.
        None => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"detail": [{
                    "type": "missing", "loc": ["body", "box"],
                    "msg": "Field required", "input": Value::Object(map.clone())
                }]})),
            )
                .into_response())
        }
        Some(value) if !value.is_object() => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"detail": [{
                    "type": "dict_type", "loc": ["body", "box"],
                    "msg": "Input should be a valid dictionary", "input": value.clone()
                }]})),
            )
                .into_response())
        }
        _ => {}
    }
    if kind == "cutout" {
        if let Some(model) = map.get("model") {
            // Literal asli fast/quality + tier baru ADR-022.
            if !matches!(
                model.as_str(),
                Some("fast" | "quality" | "low" | "medium" | "high" | "best" | "custom")
            ) {
                return Err(validation_ctx(
                    "model",
                    "literal_error",
                    "Input should be 'fast', 'quality', 'low', 'medium', 'high', 'best' or 'custom'",
                    model.clone(),
                    json!({"expected": "'fast', 'quality', 'low', 'medium', 'high', 'best' or 'custom'"}),
                ));
            }
        }
        if let Some(overlay_id) = map.get("overlay_id") {
            if !overlay_id.is_null() && overlay_id.as_str().is_none_or(|id| valid_id(id).is_err()) {
                return Err(validation_ctx(
                    "overlay_id",
                    "string_pattern_mismatch",
                    "String should match pattern '^[a-z0-9]{6,16}$'",
                    overlay_id.clone(),
                    json!({"pattern": "^[a-z0-9]{6,16}$"}),
                ));
            }
        }
        for (field, low, high) in [("x", 0.0, 1.0), ("y", 0.0, 1.0), ("w", 0.02, 1.0)] {
            if let Some(value) = map.get(field) {
                match value.as_f64() {
                    Some(v) if v.is_finite() && (low..=high).contains(&v) => {}
                    _ => {
                        return Err(validation_error(
                            field,
                            &format!("Input should be between {low} and {high}"),
                            "range",
                        ))
                    }
                }
            }
        }
    } else if let Some(ref_time) = map.get("ref_time") {
        if !ref_time.is_null() && ref_time.as_f64().is_none_or(|v| !v.is_finite() || v < 0.0) {
            return Err(validation_ctx(
                "ref_time",
                "greater_than_equal",
                "Input should be greater than or equal to 0",
                ref_time.clone(),
                json!({"ge": 0.0}),
            ));
        }
    }
    Ok(map)
}

async fn api_clip_cutout(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let map = match vision_body(&body, "cutout") {
        Ok(map) => map,
        Err(response) => return response,
    };
    let project = match load_project(&state, &pid) {
        Ok(project) => project,
        Err(response) => return response,
    };
    let clip = match find_clip(&project, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    // Default tier baru ADR-023: low (asli fast -> low).
    let model = map
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("low")
        .to_string();
    let overlay_id = map
        .get("overlay_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let (x, y, w) = (
        map.get("x").and_then(Value::as_f64).unwrap_or(0.5),
        map.get("y").and_then(Value::as_f64).unwrap_or(0.5),
        map.get("w").and_then(Value::as_f64).unwrap_or(0.4),
    );
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let has_timeline = clip.get("timeline").is_some_and(|v| !v.is_null());
    let folded = if has_timeline {
        timeline::foldable(
            clip.get("timeline").unwrap(),
            clip.get("start"),
            clip.get("end"),
        )
    } else {
        clip.get("cuts").cloned()
    };
    if has_timeline && folded.is_none() {
        return detail(
            StatusCode::BAD_REQUEST,
            "Cutout needs a clip without timeline edits",
        );
    }
    let built = (|| -> config::Result<_> {
        let box_ = reframe::crop_rect(map.get("box"))?;
        let cuts = if has_timeline {
            let value = folded.clone().unwrap_or_else(|| json!([]));
            value
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|pair| {
                            let pair = pair.as_array()?;
                            Some([pair.first()?.as_f64()?, pair.get(1)?.as_f64()?])
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        } else {
            captions::validate_cuts(folded.as_ref(), start, end)?
        };
        let kept = timeline::length(&clip, 30.0)?
            .as_f64()
            .unwrap_or(end - start);
        let cuts_json: Vec<Value> = cuts.iter().map(|c| json!([c[0], c[1]])).collect();
        let meta = json!({"box": box_, "model": model, "start": clip["start"],
            "end": clip["end"], "cuts": cuts_json});
        let source = project.get("source").cloned().unwrap_or_else(|| json!({}));
        let video = PathBuf::from(source.get("path").and_then(Value::as_str).unwrap_or(""));
        let metadata = std::fs::metadata(&video).map_err(|error| Error::io(&video, &error))?;
        let mtime_ns = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let prefs = background::load_prefs(state.storage.config_dir());
        let canonical = background::canonical_id(&model).unwrap_or("low");
        let model_sha = if canonical == "custom" {
            prefs
                .custom_segmenter
                .as_ref()
                .map(|custom| custom.sha256.clone())
                .unwrap_or_default()
        } else {
            background::model_by_id(canonical)
                .map(|entry| entry.sha256.to_string())
                .unwrap_or_default()
        };
        let resolved = std::fs::canonicalize(&video).unwrap_or_else(|_| video.clone());
        // Kunci cache internal: sha256 (asli sha1; nama file bukan API).
        let key = project::sha256_hex(
            json!([
                config::path_str(&resolved),
                metadata.len(),
                mtime_ns,
                meta,
                model_sha
            ])
            .to_string()
            .as_bytes(),
        );
        let target = project::project_dir(&state.storage, &pid)?
            .join("cutouts")
            .join(format!("{key}.webm"));
        let overlays = clip
            .get("overlays")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let old = match &overlay_id {
            Some(id) => Some(
                overlays
                    .iter()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(id.as_str()))
                    .cloned()
                    .ok_or_else(|| Error::value("item not found"))?,
            ),
            None => None,
        };
        if let Some(old) = &old {
            if old.get("cutout").is_none_or(Value::is_null) {
                return Err(Error::value("only cutout layers can be rebuilt"));
            }
        }
        let new_id = {
            let mut bytes = [0u8; 6];
            let _ = getrandom::fill(&mut bytes);
            bytes
                .iter()
                .map(|value| format!("{value:02x}"))
                .collect::<String>()
        };
        let mut layer = old.clone().unwrap_or_else(
            || json!({"id": new_id, "kind": "video", "x": x, "y": y, "w": w, "opacity": 1}),
        );
        let target_abs = if target.is_absolute() {
            target.clone()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(&target)
        };
        layer["path"] = json!(config::path_str(&target_abs));
        layer["start"] = json!(0);
        layer["end"] = json!(kept);
        layer["src_in"] = json!(0);
        layer["mute"] = json!(true);
        layer["volume"] = json!(0);
        layer["cutout"] = meta;
        let layer_id = layer["id"].as_str().unwrap_or("").to_string();
        let mut check: Vec<Value> = overlays
            .iter()
            .filter(|item| item.get("id").and_then(Value::as_str) != Some(layer_id.as_str()))
            .cloned()
            .collect();
        check.push(layer.clone());
        reframe::overlay_settings(Some(&Value::Array(check)), kept, false)?;
        Ok((box_, cuts, kept, source, video, target, old, layer))
    })();
    let (box_, cuts, kept, source, video, target, old, layer) = match built {
        Ok(value) => value,
        Err(Error::Value(message)) if message == "item not found" => {
            return detail(StatusCode::NOT_FOUND, "item not found")
        }
        Err(error) => return detail(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let storage = state.storage.clone();
    let config_dir = state.storage.config_dir().to_path_buf();
    let models_root = state.storage.models_dir();
    let pid_job = pid.clone();
    let cid_job = cid.clone();
    let clip_snapshot = clip.clone();
    let layer_result = layer.clone();
    match state.jobs.submit_full("cutout", Some(pid), move |cancel, progress| {
        if !target.is_file() {
            let prefs = background::load_prefs(&config_dir);
            let (kind, model_path) =
                background::resolve_segmenter(&prefs, &models_root, Some(&model))?;
            if !model_path.is_file() {
                let canonical = background::canonical_id(&model).unwrap_or("low");
                if canonical == "custom" {
                    return Err(Error::value(format!(
                        "custom segmenter model file is missing: {}",
                        config::path_str(&model_path)
                    )));
                }
                progress("download", 0.0, "Downloading person model...");
                background::download(
                    canonical,
                    &models_root,
                    Some(cancel),
                    Some(&|frac| {
                        progress("download", frac * 0.2, "Downloading person model...");
                    }),
                )
                .map_err(|error| {
                    if error.to_string().contains("cancelled") {
                        error
                    } else {
                        Error::value(format!(
                            "Person model download failed: {error}. Check your connection and retry Build cutout."
                        ))
                    }
                })?;
            }
            let width = source.get("width").and_then(Value::as_i64).unwrap_or(0);
            let height = source.get("height").and_then(Value::as_i64).unwrap_or(0);
            background::cutout(
                &video,
                start,
                end,
                (width, height),
                &box_,
                &target,
                kind,
                &model_path,
                &cuts,
                Some(cancel),
                Some(&|frac| {
                    progress("cutout", 0.2 + frac * 0.8, "Building cutout");
                }),
            )?;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::value("cancelled"));
        }
        let layer_edit = layer.clone();
        let old_edit = old.clone();
        project::update(&storage, &pid_job, |current| {
            let live = current
                .get_mut("clips")
                .and_then(Value::as_array_mut)
                .and_then(|clips| {
                    clips
                        .iter_mut()
                        .find(|item| item.get("id").and_then(Value::as_str) == Some(cid_job.as_str()))
                })
                .ok_or_else(|| Error::value("item not found"))?;
            for key in ["start", "end", "cuts", "timeline"] {
                if live.get(key) != clip_snapshot.get(key) {
                    return Err(Error::value(
                        "Clip timing changed. Build the cutout again.",
                    ));
                }
            }
            let items = live
                .get("overlays")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let items = if let Some(old) = &old_edit {
                let old_id = old.get("id").and_then(Value::as_str).unwrap_or("");
                if !items
                    .iter()
                    .any(|item| item.get("id").and_then(Value::as_str) == Some(old_id))
                {
                    return Err(Error::value("Cutout layer was deleted"));
                }
                items
                    .into_iter()
                    .map(|mut item| {
                        if item.get("id").and_then(Value::as_str) == Some(old_id) {
                            for key in ["path", "start", "end", "src_in", "cutout"] {
                                item[key] = layer_edit[key].clone();
                            }
                        }
                        item
                    })
                    .collect::<Vec<_>>()
            } else {
                let mut items = items;
                items.push(layer_edit.clone());
                items
            };
            live["overlays"] =
                reframe::overlay_settings(Some(&Value::Array(items)), kept, true)?;
            Ok(())
        })?;
        Ok(layer_result)
    }) {
        Ok(job) => Json(job).into_response(),
        Err(response) => response,
    }
}

async fn api_clip_track_face(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let map = match vision_body(&body, "track-face") {
        Ok(map) => map,
        Err(response) => return response,
    };
    let project = match load_project(&state, &pid) {
        Ok(project) => project,
        Err(response) => return response,
    };
    let clip = match find_clip(&project, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    let box_ = match reframe::crop_rect(map.get("box")) {
        Ok(box_) => box_,
        Err(error) => return detail(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let Some(_slot) = MediaSlot::acquire() else {
        return detail(StatusCode::TOO_MANY_REQUESTS, "preview workers busy");
    };
    let prefs = background::load_prefs(state.storage.config_dir());
    let model_path = match background::resolve_face(&prefs, &state.storage.models_dir()) {
        Ok(path) => path,
        Err(error) => return detail(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let source = project.get("source").cloned().unwrap_or_else(|| json!({}));
    let video = PathBuf::from(source.get("path").and_then(Value::as_str).unwrap_or(""));
    let width = source.get("width").and_then(Value::as_i64).unwrap_or(0);
    let height = source.get("height").and_then(Value::as_i64).unwrap_or(0);
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let ref_time = map.get("ref_time").and_then(Value::as_f64);
    let outcome = tokio::task::spawn_blocking(move || {
        face::track_box(
            &video,
            width,
            height,
            start,
            end,
            &box_,
            &model_path,
            None,
            std::time::Duration::from_secs(20),
            ref_time,
            true,
        )
    })
    .await;
    match outcome {
        Ok(Ok(keys)) => Json(json!({"keys": keys})).into_response(),
        Ok(Err(error)) => {
            let message = error.to_string();
            if message.contains("timed out") || message.contains("cancelled") {
                detail(
                    StatusCode::GATEWAY_TIMEOUT,
                    "preview cancelled or timed out",
                )
            } else {
                detail(StatusCode::BAD_REQUEST, &message)
            }
        }
        Err(error) => detail(
            StatusCode::BAD_REQUEST,
            &format!("track-face failed: {error}"),
        ),
    }
}

// ---------------------------------------------------------------- Wave 6
// gpu/estimate/overlay-media (ROUTES 27/28/70/93) ter-wire penuh.

async fn api_gpu() -> Response {
    match tokio::task::spawn_blocking(|| gpu::detect(false)).await {
        Ok(result) => Json(result).into_response(),
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("gpu detect failed: {error}"),
        ),
    }
}

async fn api_gpu_detect() -> Response {
    match tokio::task::spawn_blocking(|| gpu::detect(true)).await {
        Ok(result) => Json(result).into_response(),
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("gpu detect failed: {error}"),
        ),
    }
}

async fn api_estimate(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    // Validasi pydantic EstimateInput: clips 1..100 wajib, formats
    // 1..3 default ["9:16"], export dict|null.
    let clips_input = match map.get("clips") {
        None => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"detail": [{
                    "type": "missing", "loc": ["body", "clips"],
                    "msg": "Field required", "input": Value::Object(map.clone())
                }]})),
            )
                .into_response()
        }
        Some(value) => match value.as_array() {
            Some(items)
                if (1..=100).contains(&items.len()) && items.iter().all(Value::is_string) =>
            {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            }
            _ => {
                return validation_ctx(
                    "clips",
                    "list_type",
                    "Input should be a valid list",
                    value.clone(),
                    json!({}),
                )
            }
        },
    };
    let formats_input = match map.get("formats") {
        None => vec!["9:16".to_string()],
        Some(value) => match value.as_array() {
            Some(items) if (1..=3).contains(&items.len()) && items.iter().all(Value::is_string) => {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            }
            _ => {
                return validation_ctx(
                    "formats",
                    "list_type",
                    "Input should be a valid list",
                    value.clone(),
                    json!({}),
                )
            }
        },
    };
    if let Some(export) = map.get("export") {
        if !export.is_null() && !export.is_object() {
            return validation_ctx(
                "export",
                "dict_type",
                "Input should be a valid dictionary",
                export.clone(),
                json!({}),
            );
        }
    }
    let project = match load_project(&state, &pid) {
        Ok(project) => project,
        Err(response) => return response,
    };
    let export_value = match map.get("export") {
        Some(value) if !value.is_null() => Some(value.clone()),
        _ => project.get("export").cloned(),
    };
    let value = match export::settings(export_value.as_ref()) {
        Ok(value) => value,
        Err(error) => return detail(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    if formats_input
        .iter()
        .any(|fmt| reframe::format_size(fmt).is_none() && fmt != "source")
    {
        return detail(StatusCode::BAD_REQUEST, "invalid format");
    }
    let source = project.get("source").cloned().unwrap_or_else(|| json!({}));
    let fps = if value["fps"].as_str() == Some("source") {
        let path = PathBuf::from(source.get("path").and_then(Value::as_str).unwrap_or(""));
        match tokio::task::spawn_blocking(move || export::source_fps(&path)).await {
            Ok(Ok(fps)) => fps,
            Ok(Err(error)) => return detail(StatusCode::BAD_REQUEST, &error.to_string()),
            Err(error) => {
                return detail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("estimate failed: {error}"),
                )
            }
        }
    } else {
        value["fps"].as_f64().unwrap_or(30.0)
    };
    let mut clips = Vec::new();
    let mut seen_clips: Vec<String> = Vec::new();
    for cid in &clips_input {
        if seen_clips.contains(cid) {
            continue;
        }
        seen_clips.push(cid.clone());
        let clip = match find_clip(&project, cid) {
            Ok(clip) => clip.clone(),
            Err(response) => return response,
        };
        let seconds = match timeline::length(&clip, fps) {
            Ok(value) => value,
            Err(error) => return detail(StatusCode::BAD_REQUEST, &error.to_string()),
        };
        let seconds_f = seconds.as_f64().unwrap_or(0.0);
        let mut seen_formats: Vec<String> = Vec::new();
        for fmt in &formats_input {
            if seen_formats.contains(fmt) {
                continue;
            }
            seen_formats.push(fmt.clone());
            let (mut width, mut height) = if fmt == "source" {
                (
                    source.get("width").and_then(Value::as_i64).unwrap_or(0),
                    source.get("height").and_then(Value::as_i64).unwrap_or(0),
                )
            } else {
                reframe::format_size(fmt).unwrap_or((1080, 1920))
            };
            if value["resolution"].as_str() == Some("720") && fmt != "source" {
                width = width / 3 * 2;
                height = height / 3 * 2;
            }
            let mbps = if value["codec"].as_str() == Some("prores4444") {
                330.0 * width as f64 * height as f64 / (1080.0 * 1920.0) * fps / 30.0
            } else {
                value["bitrate"].as_f64().unwrap_or(8.0)
            };
            let bytes = captions::py_round((mbps + 0.192) * 1_000_000.0 * seconds_f / 8.0);
            clips.push(json!({"id": cid, "format": fmt, "bytes": bytes,
                "seconds": seconds, "width": width, "height": height}));
        }
    }
    let total_bytes: i64 = clips.iter().filter_map(|clip| clip["bytes"].as_i64()).sum();
    let total_seconds: f64 = clips
        .iter()
        .filter_map(|clip| clip["seconds"].as_f64())
        .sum();
    Json(json!({"clips": clips,
        "total": {"bytes": total_bytes, "seconds": total_seconds}}))
    .into_response()
}

async fn api_overlay_media(
    State(state): State<AppState>,
    UrlPath((pid, cid, oid)): UrlPath<(String, String, String)>,
) -> Response {
    let project = match load_project(&state, &pid) {
        Ok(project) => project,
        Err(response) => return response,
    };
    let clip = match find_clip(&project, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    if let Err(response) = valid_id(&oid) {
        return response;
    }
    let item = clip
        .get("overlays")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find(|item| {
                item.get("id").and_then(Value::as_str) == Some(oid.as_str())
                    && item.get("kind").and_then(Value::as_str) != Some("text")
            })
        })
        .cloned();
    let Some(item) = item else {
        return detail(StatusCode::NOT_FOUND, "overlay media not found");
    };
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
    let path = PathBuf::from(item.get("path").and_then(Value::as_str).unwrap_or(""));
    let suffix = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| format!(".{}", ext.to_lowercase()))
        .unwrap_or_default();
    if !reframe::overlay_suffixes(kind).contains(&suffix.as_str()) || !path.is_file() {
        return detail(StatusCode::NOT_FOUND, "overlay media not found");
    }
    serve_file(&path, false).await
}

// ---------------------------------------------------------------- Wave 2 teks
// ai_meta/sfx/presets/words ter-wire penuh; hook/speakers/subtitles
// error-path sama asli, suksesnya pipeline wave 7 (501 jujur).

fn detail(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"detail": message}))).into_response()
}

fn validation_ctx(field: &str, kind: &str, message: &str, input: Value, ctx: Value) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({"detail": [{
            "type": kind, "loc": ["body", field], "msg": message,
            "input": input, "ctx": ctx
        }]})),
    )
        .into_response()
}

async fn api_ai_usage(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let period = query.get("period").map_or("all", String::as_str);
    if !matches!(period, "today" | "7d" | "30d" | "all") {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"detail": [{
                "type": "literal_error", "loc": ["query", "period"],
                "msg": "Input should be 'today', '7d', '30d' or 'all'",
                "input": period,
                "ctx": {"expected": "'today', '7d', '30d' or 'all'"}
            }]})),
        )
            .into_response();
    }
    match ai_meta::usage_summary(state.storage.config_dir(), period) {
        Ok(value) => Json(value).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_ai_usage_reset(State(state): State<AppState>) -> Response {
    match ai_meta::reset_usage(state.storage.config_dir()) {
        Ok(value) => Json(value).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_ai_pricing(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let usd = match map.get("usd_to_idr") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_f64() {
            Some(v) if v > 0.0 && v <= 1e6 => Some(v),
            Some(v) if v <= 0.0 => {
                return validation_ctx(
                    "usd_to_idr",
                    "greater_than",
                    "Input should be greater than 0",
                    value.clone(),
                    json!({"gt": 0.0}),
                )
            }
            _ => {
                return validation_error(
                    "usd_to_idr",
                    "Input should be a valid number",
                    "float_type",
                )
            }
        },
    };
    match ai_meta::save_pricing(state.storage.config_dir(), usd, map.get("pricing")) {
        Ok(value) => Json(value).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_ai_prefs(State(state): State<AppState>) -> Json<Value> {
    Json(ai_meta::load_ai_prefs(state.storage.config_dir()))
}

async fn api_ai_prefs_put(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    if let Some(rounds) = map.get("hook_rounds").and_then(Value::as_i64) {
        if rounds > 2 {
            return validation_ctx(
                "hook_rounds",
                "less_than_equal",
                "Input should be less than or equal to 2",
                json!(rounds),
                json!({"le": 2}),
            );
        }
        if rounds < 1 {
            return validation_ctx(
                "hook_rounds",
                "greater_than_equal",
                "Input should be greater than or equal to 1",
                json!(rounds),
                json!({"ge": 1}),
            );
        }
    }
    let patch: Map<String, Value> = map.into_iter().filter(|(_, v)| !v.is_null()).collect();
    match ai_meta::save_ai_prefs(state.storage.config_dir(), &Value::Object(patch)) {
        Ok(value) => Json(value).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_ai_skills(State(state): State<AppState>) -> Json<Value> {
    Json(json!({"items": ai_meta::list_skills(state.storage.config_dir())}))
}

fn scope_invalid(map: &Map<String, Value>) -> Option<Response> {
    let scope = map.get("scope")?.as_array()?;
    for (index, item) in scope.iter().enumerate() {
        if !matches!(
            item.as_str(),
            Some("all" | "analyze" | "hook" | "translate" | "typos")
        ) {
            return Some(
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"detail": [{
                        "type": "literal_error",
                        "loc": ["body", "scope", index],
                        "msg": "Input should be 'all', 'analyze', 'hook', 'translate' or 'typos'",
                        "input": item,
                        "ctx": {"expected": "'all', 'analyze', 'hook', 'translate' or 'typos'"}
                    }]})),
                )
                    .into_response(),
            );
        }
    }
    None
}

async fn api_ai_skill_create(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    if let Some(response) = scope_invalid(&map) {
        return response;
    }
    let name = map.get("name").and_then(Value::as_str).unwrap_or("");
    let content = map.get("content").and_then(Value::as_str).unwrap_or("");
    let enabled = map.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    match ai_meta::create_skill(
        state.storage.config_dir(),
        name,
        content,
        enabled,
        map.get("scope"),
    ) {
        Ok(item) => Json(json!({
            "item": item,
            "items": ai_meta::list_skills(state.storage.config_dir())
        }))
        .into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_ai_skill_patch(
    State(state): State<AppState>,
    UrlPath(sid): UrlPath<String>,
    body: Bytes,
) -> Response {
    if let Err(response) = valid_id(&sid) {
        return response;
    }
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    if let Some(response) = scope_invalid(&map) {
        return response;
    }
    let patch: Map<String, Value> = map.into_iter().filter(|(_, v)| !v.is_null()).collect();
    match ai_meta::update_skill(state.storage.config_dir(), &sid, &Value::Object(patch)) {
        Ok(item) => Json(json!({
            "item": item,
            "items": ai_meta::list_skills(state.storage.config_dir())
        }))
        .into_response(),
        Err(Error::Value(message)) if message.contains("tidak ditemukan") => {
            detail(StatusCode::NOT_FOUND, &message)
        }
        Err(error) => error_response(error),
    }
}

async fn api_ai_skill_delete(
    State(state): State<AppState>,
    UrlPath(sid): UrlPath<String>,
) -> Response {
    if let Err(response) = valid_id(&sid) {
        return response;
    }
    match ai_meta::delete_skill(state.storage.config_dir(), &sid) {
        Ok(()) => Json(json!({
            "ok": true,
            "items": ai_meta::list_skills(state.storage.config_dir())
        }))
        .into_response(),
        // web.py: ValueError apa pun di delete -> 404.
        Err(Error::Value(message)) => detail(StatusCode::NOT_FOUND, &message),
        Err(error) => error_response(error),
    }
}

async fn api_sfx_library(State(state): State<AppState>) -> Response {
    match sfx::sfx_library(&state.storage) {
        Ok(value) => Json(json!({"sfx": value})).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_sfx_builtin(
    State(state): State<AppState>,
    UrlPath(sfx_id): UrlPath<String>,
) -> Response {
    match sfx::ensure_sfx(&state.storage, &sfx_id) {
        Ok(path) => serve_file(&path, false).await,
        Err(Error::Value(message)) => detail(StatusCode::NOT_FOUND, &message),
        Err(error) => error_response(error),
    }
}

async fn api_layout_presets(State(state): State<AppState>) -> Json<Value> {
    Json(presets::list_presets(
        state.storage.config_dir(),
        "layout-presets.json",
        "layout",
        "layout",
    ))
}

async fn api_split_presets(State(state): State<AppState>) -> Json<Value> {
    Json(presets::list_presets(
        state.storage.config_dir(),
        "split-presets.json",
        "split",
        "split",
    ))
}

async fn preset_create(state: &AppState, body: &Bytes, kind: &str) -> Response {
    let map = match body_object(body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let name = map.get("name").and_then(Value::as_str).unwrap_or("");
    let (filename, field) = if kind == "layout" {
        ("layout-presets.json", "layout")
    } else {
        ("split-presets.json", "split")
    };
    let value = map.get(field).cloned().unwrap_or_else(|| json!({}));
    match presets::save_preset(
        state.storage.config_dir(),
        filename,
        field,
        kind,
        name,
        &value,
    ) {
        Ok(preset) => Json(preset).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_layout_preset_create(State(state): State<AppState>, body: Bytes) -> Response {
    preset_create(&state, &body, "layout").await
}

async fn api_split_preset_create(State(state): State<AppState>, body: Bytes) -> Response {
    preset_create(&state, &body, "split").await
}

async fn preset_delete(state: &AppState, preset_id: &str, kind: &str) -> Response {
    if let Err(response) = valid_id(preset_id) {
        return response;
    }
    let (filename, field) = if kind == "layout" {
        ("layout-presets.json", "layout")
    } else {
        ("split-presets.json", "split")
    };
    match presets::delete_preset(state.storage.config_dir(), filename, field, kind, preset_id) {
        Ok(value) => Json(value).into_response(),
        Err(Error::Value(message)) if message == "__preset_not_found__" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Err(error) => error_response(error),
    }
}

async fn api_layout_preset_delete(
    State(state): State<AppState>,
    UrlPath(preset_id): UrlPath<String>,
) -> Response {
    preset_delete(&state, &preset_id, "layout").await
}

async fn api_split_preset_delete(
    State(state): State<AppState>,
    UrlPath(preset_id): UrlPath<String>,
) -> Response {
    preset_delete(&state, &preset_id, "split").await
}

fn lang_valid(lang: &str) -> bool {
    // ^[a-z]{2,3}(?:-[A-Za-z]{2,8})?$
    let (head, tail) = match lang.split_once('-') {
        Some((h, t)) => (h, Some(t)),
        None => (lang, None),
    };
    (2..=3).contains(&head.len())
        && head.chars().all(|c| c.is_ascii_lowercase())
        && tail.is_none_or(|t| {
            (2..=8).contains(&t.len()) && t.chars().all(|c| c.is_ascii_alphabetic())
        })
}

async fn api_words(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let lang = query.get("lang").map_or("", String::as_str);
    if !lang.is_empty() && !lang_valid(lang) {
        return bad_request("invalid language");
    }
    let project_lang = data.get("language").and_then(Value::as_str).unwrap_or("");
    let suffix = if !lang.is_empty() && lang != project_lang {
        format!(".{lang}")
    } else {
        String::new()
    };
    let dir = match project::project_dir(&state.storage, &pid) {
        Ok(dir) => dir,
        Err(error) => return error_response(error),
    };
    let path = dir.join(format!("transcript{suffix}.json"));
    if !path.is_file() {
        let language = if lang.is_empty() { project_lang } else { lang };
        return Json(json!({"language": language, "words": []})).into_response();
    }
    match config::read_json_file(&path) {
        Ok(transcript) => {
            let language = transcript
                .get("language")
                .cloned()
                .unwrap_or_else(|| json!(lang));
            Json(json!({
                "language": language,
                "words": captions::flatten_words(&transcript)
            }))
            .into_response()
        }
        Err(error) => error_response(error),
    }
}

/// Hook/speakers/subtitles: validasi + load sama asli; eksekusi pipeline
/// wave 7, jadi project yang ada menjawab 501 jujur (bukan pura sukses).
async fn clip_pipeline_stub(state: &AppState, pid: &str, route: &str) -> Response {
    if let Err(response) = load_project(state, pid) {
        return response;
    }
    detail(
        StatusCode::NOT_IMPLEMENTED,
        &format!("route belum diport ke Rust: POST {route}"),
    )
}

/// Validasi AnalyzeInput web.py (error-path sama; eksekusi pipeline
/// wave 7, jadi sesudah valid lolos jawab 501 jujur).
fn validate_analyze_body(
    map: &Map<String, Value>,
    check_order: bool,
) -> std::result::Result<(), Response> {
    if let Some(direction) = map.get("direction") {
        match direction.as_str() {
            Some(text) if text.chars().count() <= 12_000 => {}
            Some(_) => {
                return Err(validation_error(
                    "direction",
                    "String should have at most 12000 characters",
                    "string_too_long",
                ))
            }
            None => {
                return Err(validation_error(
                    "direction",
                    "Input should be a valid string",
                    "string_type",
                ))
            }
        }
    }
    if let Some(count) = map.get("count") {
        match count.as_i64() {
            Some(v) if (1..=30).contains(&v) => {}
            Some(v) if v < 1 => {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"detail": [{
                        "type": "greater_than_equal",
                        "loc": ["body", "count"],
                        "msg": "Input should be greater than or equal to 1",
                        "input": v,
                        "ctx": {"ge": 1},
                    }]})),
                )
                    .into_response())
            }
            Some(v) => {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({"detail": [{
                        "type": "less_than_equal",
                        "loc": ["body", "count"],
                        "msg": "Input should be less than or equal to 30",
                        "input": v,
                        "ctx": {"le": 30},
                    }]})),
                )
                    .into_response())
            }
            None => {
                return Err(validation_error(
                    "count",
                    "Input should be a valid integer",
                    "int_type",
                ))
            }
        }
    }
    let mut min_seconds = 20.0f64;
    let mut max_seconds = 60.0f64;
    for (key, slot) in [
        ("min_seconds", &mut min_seconds),
        ("max_seconds", &mut max_seconds),
    ] {
        if let Some(value) = map.get(key) {
            match value.as_f64() {
                Some(v) if v.is_finite() && v > 0.0 && v <= 600.0 => *slot = v,
                Some(_) => {
                    return Err(validation_error(
                        key,
                        "Input should be greater than 0 and less than or equal to 600",
                        "range",
                    ))
                }
                None => {
                    return Err(validation_error(
                        key,
                        "Input should be a valid number",
                        "float_type",
                    ))
                }
            }
        }
    }
    if let Some(lang) = map.get("title_language") {
        match lang.as_str() {
            Some(text) if text.chars().count() <= 40 => {}
            Some(_) => {
                return Err(validation_error(
                    "title_language",
                    "String should have at most 40 characters",
                    "string_too_long",
                ))
            }
            None => {
                return Err(validation_error(
                    "title_language",
                    "Input should be a valid string",
                    "string_type",
                ))
            }
        }
    }
    if check_order && max_seconds < min_seconds {
        return Err(bad_request("max_seconds must be at least min_seconds"));
    }
    Ok(())
}

async fn api_project_analyze(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let map = if body.is_empty() {
        Map::new()
    } else {
        match body_object(&body) {
            Ok(map) => map,
            Err(response) => return response,
        }
    };
    if let Err(response) = validate_analyze_body(&map, false) {
        return response;
    }
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    if let Err(response) = validate_analyze_body(&map, true) {
        return response;
    }
    detail(
        StatusCode::NOT_IMPLEMENTED,
        &format!("route belum diport ke Rust: POST /api/projects/{pid}/analyze"),
    )
}

async fn api_project_url_analyze(State(_state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let url = map.get("url").and_then(Value::as_str).unwrap_or("");
    if url.is_empty() {
        return validation_error("url", "Field required", "missing");
    }
    if let Err(response) = validate_analyze_body(&map, true) {
        return response;
    }
    let scheme_ok =
        (url.starts_with("http://") || url.starts_with("https://")) && hostname_of(url).is_some();
    if !scheme_ok {
        return bad_request("URL must use http or https");
    }
    detail(
        StatusCode::NOT_IMPLEMENTED,
        "route belum diport ke Rust: POST /api/projects/url/analyze",
    )
}

async fn api_clip_hook(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    let route = format!("/api/projects/{pid}/clips/{cid}/hook");
    clip_pipeline_stub(&state, &pid, &route).await
}

async fn api_clip_speakers(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    if let Ok(map) = body_object(&body) {
        if let Some(lang) = map.get("lang").and_then(Value::as_str) {
            if !lang.is_empty() && !lang_valid(lang) {
                return validation_ctx(
                    "lang",
                    "string_pattern_mismatch",
                    "String should match pattern '^[a-z]{2,3}(?:-[A-Za-z]{2,8})?$'",
                    json!(lang),
                    json!({"pattern": "^[a-z]{2,3}(?:-[A-Za-z]{2,8})?$"}),
                );
            }
        }
    }
    let route = format!("/api/projects/{pid}/clips/{cid}/speakers");
    clip_pipeline_stub(&state, &pid, &route).await
}

async fn api_clip_subtitles(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    if let Ok(map) = body_object(&body) {
        if let Some(fmt) = map.get("fmt").and_then(Value::as_str) {
            if !matches!(fmt, "srt" | "ass") {
                return validation_ctx(
                    "fmt",
                    "literal_error",
                    "Input should be 'srt' or 'ass'",
                    json!(fmt),
                    json!({"expected": "'srt' or 'ass'"}),
                );
            }
        }
    }
    let route = format!("/api/projects/{pid}/clips/{cid}/subtitles");
    clip_pipeline_stub(&state, &pid, &route).await
}

// ---------------------------------------------------------------- PATCH project
// Validasi posts/export/style diport seperlunya dari posts.py/export.py/
// captions._style karena PATCH wave 1 menyentuhnya; modul penuh wave 2/6.

fn parse_tags(value: &str) -> std::result::Result<Vec<String>, String> {
    let mut tags: Vec<String> = Vec::new();
    for token in value.split(|c: char| c == ',' || c.is_whitespace()) {
        if token.is_empty() {
            continue;
        }
        let tag: String = token
            .trim_start_matches('#')
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !tag.is_empty() && !tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
            tags.push(tag);
        }
    }
    if !value.trim().is_empty() && tags.is_empty() {
        return Err("Enter at least one hashtag.".to_string());
    }
    tags.truncate(5);
    Ok(tags)
}

fn source_label(source: &str) -> std::result::Result<&'static str, String> {
    let error = || "Source link must be an http(s) URL.".to_string();
    if source.chars().any(|c| c.is_whitespace() || (c as u32) < 32) {
        return Err(error());
    }
    let Some((scheme, rest)) = source.split_once("://") else {
        return Err(error());
    };
    if scheme != "http" && scheme != "https" {
        return Err(error());
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(error());
    }
    let host = authority.split(':').next().unwrap_or("");
    if let Some((_, port)) = authority.split_once(':') {
        if port.parse::<u16>().is_err() {
            return Err(error());
        }
    }
    if host.is_empty() {
        return Err(error());
    }
    let host = host.to_lowercase();
    for (hosts, label) in [
        (vec!["youtube.com", "youtu.be"], "Youtube"),
        (vec!["tiktok.com"], "TikTok"),
        (vec!["instagram.com"], "Instagram"),
        (vec!["twitch.tv"], "Twitch"),
        (vec!["x.com", "twitter.com"], "X"),
        (vec!["kick.com"], "Kick"),
        (vec!["facebook.com", "fb.watch"], "Facebook"),
    ] {
        if hosts
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
        {
            return Ok(label);
        }
    }
    Ok("Link")
}

fn parse_sources(value: &Value) -> std::result::Result<Vec<String>, String> {
    let lines: Vec<String> = match value {
        Value::String(text) => text.lines().map(str::to_string).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    let mut sources = Vec::new();
    for (index, raw) in lines.iter().enumerate() {
        let source = raw.trim();
        if source.is_empty() {
            continue;
        }
        source_label(source).map_err(|e| format!("Source line {}: {e}", index + 1))?;
        if !sources.iter().any(|s| s == source) {
            sources.push(source.to_string());
        }
    }
    if sources.len() > 5 {
        return Err("Source links: use at most 5 links.".to_string());
    }
    Ok(sources)
}

fn validate_compose(tags: &[String], sources: &[String]) -> std::result::Result<(), String> {
    let mut parts = Vec::new();
    if !sources.is_empty() {
        let lines: Vec<String> = sources
            .iter()
            .map(|url| format!("{}: {url}", source_label(url).unwrap_or("Link")))
            .collect();
        parts.push(format!("Sc :\n{}", lines.join("\n")));
    }
    if !tags.is_empty() {
        parts.push(
            tags.iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let footer = parts.join("\n\n");
    if footer.chars().count() > 2200 {
        return Err("Hashtags and source link must fit within 2200 characters.".to_string());
    }
    Ok(())
}

fn export_settings(value: &Value) -> std::result::Result<Value, String> {
    let defaults = json!({
        "container": "mp4", "codec": "h264", "fps": "source", "bitrate": 8,
        "ten_bit": false, "dest": "", "name": "", "resolution": "1080"
    });
    let Some(map) = value.as_object() else {
        return Err("export needs an object".to_string());
    };
    let mut result = Map::new();
    for (key, default) in defaults.as_object().unwrap() {
        result.insert(
            key.clone(),
            map.get(key).cloned().unwrap_or_else(|| default.clone()),
        );
    }
    let container = result["container"].as_str().unwrap_or("");
    let codec = result["codec"].as_str().unwrap_or("");
    let codecs: &[&str] = match container {
        "mp4" => &["h264", "h265"],
        "webm" => &["vp9"],
        "mkv" => &["h264", "h265", "vp9"],
        "mov" => &["h264", "prores4444"],
        _ => &[],
    };
    if codecs.is_empty() || !codecs.contains(&codec) {
        return Err("invalid export container/codec pair".to_string());
    }
    let fps = &result["fps"];
    if fps.as_str() != Some("source")
        && !fps.as_i64().is_some_and(|n| [24, 25, 30, 60].contains(&n))
    {
        return Err("export fps needs source, 24, 25, 30 or 60".to_string());
    }
    if !matches!(result["resolution"].as_str(), Some("1080" | "720")) {
        return Err("export resolution needs 1080 or 720".to_string());
    }
    if !result["bitrate"]
        .as_f64()
        .is_some_and(|n| n.is_finite() && (1.0..=200.0).contains(&n))
    {
        return Err("export bitrate needs 1..200 Mbps".to_string());
    }
    let ten_bit = result["ten_bit"].as_bool();
    if ten_bit.is_none()
        || (ten_bit == Some(true) && !["h265", "vp9", "prores4444"].contains(&codec))
    {
        return Err("10-bit needs h265, vp9 or prores4444".to_string());
    }
    let dest = result["dest"].as_str().unwrap_or("\0");
    if result["dest"].as_str().is_none()
        || dest.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
        || (!dest.is_empty()
            && (!Path::new(dest).is_absolute()
                || !Path::new(dest).is_dir()
                || Path::new(dest)
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)))
    {
        return Err("export dest needs an existing absolute directory".to_string());
    }
    let name = result["name"].as_str().unwrap_or("\0");
    if result["name"].as_str().is_none()
        || name.chars().count() > 80
        || name.chars().any(|c| "/\\:\0\r\n".contains(c))
        || name.contains("..")
    {
        return Err("export name needs a file stem without path separators".to_string());
    }
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == ' ' || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let sanitized = sanitized.trim_matches([' ', '.']).to_string();
    if !name.is_empty() && sanitized.is_empty() {
        return Err("empty sanitized export name".to_string());
    }
    let stem = sanitized.split('.').next().unwrap_or("").to_uppercase();
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].chars().all(|c| ('1'..='9').contains(&c)))
    {
        return Err("reserved export name".to_string());
    }
    result.insert("name".to_string(), json!(sanitized));
    Ok(Value::Object(result))
}

fn validate_style(style: &Value) -> std::result::Result<(), String> {
    // captions._style seperlunya untuk validasi PATCH.
    let defaults = json!({
        "font": "Arial Black", "size": 88, "color": "#FFFFFF",
        "active_color": "#FFD700", "outline_color": "#101418", "outline": 7,
        "shadow": 2, "bold": true, "case": "as", "x": 0.5, "position": 0.78,
        "max_words": 1, "animation": "pop", "words": {},
        "active_mode": "color", "fill": true, "shadow_blur": 0,
        "font_fallbacks": [], "phrase_gap": 0.7
    });
    let mut result = defaults.as_object().unwrap().clone();
    if let Some(map) = style.as_object() {
        for (key, value) in map {
            result.insert(key.clone(), value.clone());
        }
        result.insert(
            "max_words".to_string(),
            map.get("max_words").cloned().unwrap_or_else(|| json!(3)),
        );
        let case = map.get("case").cloned().unwrap_or_else(|| {
            json!(if map
                .get("uppercase")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                "upper"
            } else {
                "as"
            })
        });
        result.insert("case".to_string(), case);
    }
    if !matches!(
        result["case"].as_str(),
        Some("as" | "lower" | "upper" | "title")
    ) {
        return Err("unknown caption case".to_string());
    }
    if result["font"]
        .as_str()
        .is_none_or(|font| font.chars().any(|c| ",\r\n\\{}".contains(c)))
    {
        return Err("invalid caption font".to_string());
    }
    if let Some(fallbacks) = result.get("font_fallbacks") {
        let valid = fallbacks.as_array().is_some_and(|fonts| {
            fonts.len() <= 8
                && fonts.iter().all(|font| {
                    font.as_str().is_some_and(|f| {
                        !f.trim().is_empty()
                            && f.chars().count() <= 80
                            && !f.chars().any(|c| ",\r\n\\{}".contains(c))
                    })
                })
        });
        if !valid {
            return Err("invalid caption font fallbacks".to_string());
        }
    }
    if !matches!(
        result["active_mode"].as_str(),
        Some("none" | "color" | "box")
    ) {
        return Err("unknown caption active mode".to_string());
    }
    if !result["fill"].is_boolean() {
        return Err("caption fill needs a boolean".to_string());
    }
    let number = |value: &Value, low: f64, high: f64| -> std::result::Result<f64, String> {
        value
            .as_f64()
            .filter(|n| n.is_finite() && (low..=high).contains(n))
            .ok_or_else(|| format!("caption value needs {low}..{high}"))
    };
    if result.contains_key("shadow_blur") {
        number(&result["shadow_blur"], 0.0, 10.0)?;
    }
    for key in ["color", "active_color", "outline_color"] {
        let valid = result[key].as_str().is_some_and(|s| {
            s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
        });
        if !valid {
            return Err("caption colours need #RRGGBB".to_string());
        }
    }
    for key in ["x", "position"] {
        if !result[key].as_f64().is_some_and(|n| n.is_finite()) {
            return Err(format!("caption {key} must be finite"));
        }
    }
    for (key, low, high) in [
        ("size", 1.0, 500.0),
        ("outline", 0.0, 50.0),
        ("shadow", 0.0, 50.0),
        ("position", 0.0, 1.0),
        ("max_words", 1.0, 6.0),
        ("phrase_gap", 0.2, 2.0),
    ] {
        number(&result[key], low, high)?;
    }
    if !matches!(
        result["animation"].as_str(),
        Some(
            "none"
                | "pop"
                | "fade"
                | "rise"
                | "zoom"
                | "type"
                | "typewriter"
                | "bounce"
                | "slam"
                | "slide_left"
                | "slide_right"
                | "blur_in"
                | "shake"
                | "glow_pulse"
        )
    ) {
        return Err("unknown caption animation".to_string());
    }
    let Some(words) = result["words"].as_object() else {
        return Err("caption words overrides need a dict".to_string());
    };
    for override_ in words.values() {
        let Some(map) = override_.as_object() else {
            return Err("word override needs a dict".to_string());
        };
        if let Some(max_words) = map.get("max_words") {
            number(max_words, 1.0, 6.0)?;
        }
        if let Some(case) = map.get("case") {
            if !matches!(case.as_str(), Some("as" | "lower" | "upper" | "title")) {
                return Err("unknown caption case".to_string());
            }
        }
    }
    Ok(())
}

async fn api_patch_project(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    // Validasi tipe ProjectPatch (pydantic) seperlunya.
    if let Some(name) = map.get("name") {
        if !name.is_null()
            && !name
                .as_str()
                .is_some_and(|n| (1..=200).contains(&n.chars().count()))
        {
            return validation_error(
                "name",
                "String should have 1 to 200 characters",
                "string_length",
            );
        }
    }
    if let Some(container) = map.get("container") {
        if !container.is_null() && !matches!(container.as_str(), Some("mp4" | "webm" | "mov")) {
            return validation_error(
                "container",
                "Input should be 'mp4', 'webm' or 'mov'",
                "literal_error",
            );
        }
    }
    for key in ["export", "style", "options"] {
        if let Some(value) = map.get(key) {
            if !value.is_null() && !value.is_object() {
                return validation_error(key, "Input should be a valid dictionary", "dict_type");
            }
        }
    }
    // _post_settings
    let mut post = Map::new();
    if let Some(raw) = map.get("post_tags").filter(|v| !v.is_null()) {
        let text = match raw {
            Value::String(text) => text.clone(),
            Value::Array(items) => {
                let mut parts = Vec::new();
                for item in items {
                    match item.as_str() {
                        Some(part) => parts.push(part.to_string()),
                        None => {
                            return validation_error(
                                "post_tags",
                                "Input should be a valid string",
                                "string_type",
                            )
                        }
                    }
                }
                parts.join(" ")
            }
            _ => {
                return validation_error(
                    "post_tags",
                    "Input should be a valid string",
                    "string_type",
                )
            }
        };
        match parse_tags(&text) {
            Ok(tags) => {
                post.insert("post_tags".to_string(), json!(tags));
            }
            Err(message) => return bad_request(&message),
        }
    }
    if let Some(raw) = map.get("post_source").filter(|v| !v.is_null()) {
        match parse_sources(raw) {
            Ok(sources) => {
                post.insert("post_source".to_string(), json!(sources));
            }
            Err(message) => return bad_request(&message),
        }
    }
    let post_tags: Vec<String> = post
        .get("post_tags")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let post_sources: Vec<String> = post
        .get("post_source")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if let Err(message) = validate_compose(&post_tags, &post_sources) {
        return bad_request(&message);
    }
    // export divalidasi + dinormalisasi sebelum edit.
    let mut export_value: Option<Value> = None;
    if let Some(export) = map.get("export").filter(|v| !v.is_null()) {
        match export_settings(export) {
            Ok(normalized) => export_value = Some(normalized),
            Err(message) => return bad_request(&message),
        }
    }
    // Urutan model_dump ProjectPatch, lalu post menimpa.
    let mut updates = Map::new();
    for key in [
        "post_tags",
        "post_source",
        "export",
        "container",
        "name",
        "style",
        "options",
    ] {
        if let Some(value) = map.get(key).filter(|v| !v.is_null()) {
            updates.insert(key.to_string(), value.clone());
        }
    }
    if let Some(export) = export_value {
        updates.insert("export".to_string(), export);
    }
    for (key, value) in post {
        updates.insert(key, value);
    }

    let result = project::update(&state.storage, &pid, |project_data| {
        // compose_description dengan nilai akhir sebelum mutasi.
        let tags: Vec<String> = updates
            .get("post_tags")
            .or_else(|| project_data.get("post_tags"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let sources_value = updates
            .get("post_source")
            .cloned()
            .or_else(|| project_data.get("post_source").cloned())
            .unwrap_or_else(|| json!([]));
        let sources = parse_sources(&sources_value).map_err(Error::value)?;
        validate_compose(&tags, &sources).map_err(Error::value)?;
        if let Some(style) = updates.get("style") {
            let mut merged = project_data
                .get("style")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if let (Some(merged_map), Some(style_map)) = (merged.as_object_mut(), style.as_object())
            {
                for (key, value) in style_map {
                    merged_map.insert(key.clone(), value.clone());
                }
            }
            validate_style(&merged).map_err(Error::value)?;
        }
        for (key, value) in &updates {
            if key == "style" || key == "options" {
                if let Some(target) = project_data
                    .as_object_mut()
                    .map(|map| map.entry(key.clone()).or_insert_with(|| json!({})))
                    .and_then(Value::as_object_mut)
                {
                    if let Some(value_map) = value.as_object() {
                        for (inner_key, inner_value) in value_map {
                            target.insert(inner_key.clone(), inner_value.clone());
                        }
                    }
                }
            } else {
                project_data[key] = value.clone();
            }
        }
        Ok(())
    });
    match result {
        Ok(updated) => Json(updated).into_response(),
        Err(error) => error_response(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            run_cli(&["run".into(), "--json".into(), "tidak-ada-xyz.mp4".into()]),
            1
        );
        assert_eq!(run_cli(&["doctor".into(), "--json".into()]), 0);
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

    #[test]
    fn config_shape_keys() {
        let dir = config::temp_dir("config-shape");
        let state = AppState {
            static_dir: dir.clone(),
            storage: Storage::at(dir),
            jobs: Arc::new(Jobs::default()),
        };
        let cfg = config_json(&state);
        let keys: Vec<&str> = cfg
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            vec![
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
                "desktop"
            ]
        );
        assert_eq!(cfg["storage"]["mode"], "isolated");
        assert_eq!(cfg["editor"]["undo_limit"], 100);
        assert_eq!(cfg["keybindings"], json!({}));
    }

    #[test]
    fn save_settings_localhost_key_tetap_terenkripsi() {
        // Tanpa pengecualian localhost (Sul 2026-12-31): key provider
        // custom 127.0.0.1 tetap ciphertext di credentials.json,
        // .env bersih, API hanya has_key + hint.
        let dir = config::temp_dir("settings-localhost");
        let state = AppState {
            static_dir: dir.clone(),
            storage: Storage::at(dir.clone()),
            jobs: Arc::new(Jobs::default()),
        };
        let fake = "sk-test-FAKE-localhost-1234WXYZ";
        let body = Bytes::from(
            json!({
                "provider": "custom",
                "base_url": "http://127.0.0.1:11434/v1",
                "model": "llama-test",
                "api_key": fake
            })
            .to_string(),
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let response = runtime.block_on(api_save_settings(State(state.clone()), body));
        assert_eq!(response.status(), StatusCode::OK);
        let credentials = std::fs::read_to_string(dir.join("credentials.json")).unwrap();
        assert!(!credentials.contains(fake), "key localhost plaintext");
        let env = std::fs::read_to_string(dir.join(".env")).unwrap();
        assert!(!env.contains(fake));
        assert!(!env.contains("API_KEY"), ".env masih simpan key: {env}");
        assert!(env.contains("LLM_PROVIDER=custom"));
        let cfg = config_json(&state);
        assert_eq!(cfg["has_key"], true);
        assert_eq!(cfg["key_hint"], "WXYZ");
        assert!(!cfg.to_string().contains(fake));
        for key in [
            "LLM_PROVIDER",
            "LLM_BASE_URL",
            "LLM_MODEL",
            "LLM_FALLBACK_MODE",
        ] {
            std::env::remove_var(key);
        }
    }

    #[test]
    fn patch_helpers() {
        assert_eq!(parse_tags("#satu dua #SATU").unwrap(), vec!["satu", "dua"]);
        assert!(parse_tags("!!!").is_err());
        assert_eq!(
            source_label("https://www.youtube.com/watch?v=x").unwrap(),
            "Youtube"
        );
        assert!(source_label("bukan-url").is_err());
        assert!(export_settings(&json!({"container": "webm", "codec": "h264"})).is_err());
        assert_eq!(export_settings(&json!({})).unwrap()["container"], "mp4");
        assert!(validate_style(&json!({"case": "bogus"})).is_err());
        assert!(validate_style(&json!({"size": 88})).is_ok());
        assert_eq!(
            parse_iso_timestamp("2026-01-01T00:00:00+00:00"),
            parse_iso_timestamp("2026-01-01")
        );
    }
}
