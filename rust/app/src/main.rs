//! Cliepp Rust front door: 96/96 route ter-wire (wave 8), fallback
//! route NOL. Shell Tauri 2 membuka axum localhost ini; frontend
//! `static/` utuh dan terpisah (redesign UI tidak menyentuh API).
//!
//! Path native selalu PathBuf join, tidak pernah prefix string
//! (pelajaran os error 161 GT-Review). Error file menyertakan path.

// GUI: tanpa jendela konsol saat double-click/relaunch (Start-Process).
// Tetap stdout normal bila dijalankan dari terminal yang sudah ada.
#![cfg_attr(windows, windows_subsystem = "windows")]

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
mod instant;
mod library;
#[allow(dead_code)] // suggest/hook/typo/translate dipakai pipeline wave 7
mod llm;
mod media;
mod pipeline;
#[allow(dead_code)]
mod posts;
mod presets;
mod project;
#[allow(dead_code)] // render_clip dipakai pipeline wave 7; route wave 6 sebagian
mod reframe;
mod sfx;
mod shell;
#[allow(dead_code)] // dipakai penuh pipeline/render wave 6-7
mod speakers;
mod storage;
#[allow(dead_code)] // timeline dipakai pipeline/render wave 6-7
mod timeline;
#[allow(dead_code)] // transcribe dipakai pipeline wave 7; route model wave 4
mod transcribe;
mod updater;
#[allow(dead_code)] // compose dipakai pipeline wave 7
mod vfx;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde_json::{json, Map, Value};

use config::Error;
use storage::Storage;

const VERSION: &str = env!("CARGO_PKG_VERSION"); // 0.1.13, sama __version__ asli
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
    // Subsystem GUI: stdout/stderr ikut console terminal induk bila ada
    // (menjalankan `Cliepp.exe doctor/run/--version` dari cmd/PowerShell).
    // Double-click/relaunch tanpa console: AttachConsole gagal senyap.
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    ExitCode::from(run_cli(&args))
}

/// Parser manual (ponytail, pelajaran GT-Review): permukaan CLI kecil,
/// help/error harus sama teksnya dengan argparse asli.
fn run_cli(args: &[String]) -> u8 {
    match args.first().map(String::as_str) {
        // Double-click exe rilis tanpa argumen = app (cli.py frozen);
        // dev/CLI tanpa argumen tetap error argparse yang sama.
        None if updater::is_frozen() => cmd_app(&[]),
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
        // Mode internal helper apply update (elevasi UAC exe staged,
        // updater.rs): bukan permukaan CLI publik, tanpa help.
        Some("--apply-update") => updater::cmd_apply_update(&args[1..]),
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

/// Doctor penuh padanan `command_doctor` cli.py, label dep Rust:
/// whisper/face/web/shell built-in, yt-dlp binary eksternal.
fn cmd_doctor(args: &[String]) -> u8 {
    let json_mode = args.len() == 1 && args[0] == "--json";
    if !json_mode {
        if let Some(code) = simple_help(args, "doctor") {
            return code;
        }
    }
    let storage = Storage::from_env();
    let settings = config::load_settings(None, None, None, None);
    let ffmpeg = config::find_ffmpeg();
    let ffmpeg_version = ffmpeg.as_ref().and_then(|exe| {
        media::hidden_command(exe)
            .arg("-version")
            .output()
            .ok()
            .and_then(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .next()
                    .map(str::to_string)
            })
    });
    let ffprobe = config::ffprobe().ok();
    let yt_dlp = fetch::find_yt_dlp();
    let webview2 = shell::has_webview2_runtime();
    let mut problems = 0;
    if ffmpeg.is_none() {
        problems += 1;
    }
    if ffmpeg.is_some() && ffprobe.is_none() {
        problems += 1;
    }
    if yt_dlp.is_none() {
        problems += 1;
    }
    if cfg!(windows) && !webview2 {
        problems += 1;
    }
    if json_mode {
        // --json aditif: satu objek stdout, kunci lama dipertahankan.
        println!(
            "{}",
            json!({
                "state": if problems == 0 { "ok" } else { "missing" },
                "version": VERSION,
                "git": GIT_HASH,
                "os": std::env::consts::OS,
                "ffmpeg": ffmpeg.as_ref().map(|p| config::path_str(p)),
                "ffmpeg_version": ffmpeg_version,
                "ffprobe": ffprobe.as_ref().map(|p| config::path_str(p)),
                "yt_dlp": yt_dlp.as_ref().map(|p| config::path_str(p)),
                "whisper": "ok",
                "face": "ok",
                "web": "ok",
                "shell": "ok",
                "webview2": if cfg!(windows) { json!(webview2) } else { Value::Null },
                "portable": false,
                "llm": {
                    "provider": settings.provider,
                    "model": settings.model,
                    "has_key": !settings.api_key.is_empty(),
                    "base_url": settings.base_url,
                },
                "storage": storage.summary(),
                "problems": problems,
            })
        );
        return if problems == 0 { 0 } else { 1 };
    }
    println!(
        "clipx {VERSION} (rust, git {GIT_HASH})  |  {}",
        std::env::consts::OS
    );
    match &ffmpeg {
        Some(path) => {
            println!("ffmpeg   {}", path.display());
            println!(
                "         {}",
                ffmpeg_version.as_deref().unwrap_or("(could not run)")
            );
            match &ffprobe {
                Some(path) => println!("ffprobe  {}", path.display()),
                None => println!(
                    "ffprobe  MISSING (ffprobe not found next to {})",
                    path.display()
                ),
            }
        }
        None => println!("ffmpeg   MISSING - run: winget install Gyan.FFmpeg"),
    }
    println!("whisper  ok");
    println!("face     ok");
    println!("web      ok");
    println!("shell    ok");
    match &yt_dlp {
        Some(path) => println!("yt-dlp   {}", path.display()),
        None => println!("yt-dlp   missing"),
    }
    if cfg!(windows) {
        println!(
            "webview2 {}",
            if webview2 {
                "ok"
            } else {
                "missing (install Microsoft Edge WebView2 Runtime)"
            }
        );
    }
    println!(
        "llm      {} | {} | key {}",
        settings.provider,
        if settings.model.is_empty() {
            "(no model)"
        } else {
            &settings.model
        },
        if settings.api_key.is_empty() {
            "missing"
        } else {
            "set"
        }
    );
    println!("         {}", settings.base_url);
    println!(
        "clips    {:.0}-{:.0}s, {} by default",
        settings.min_seconds, settings.max_seconds, settings.clip_count
    );
    let info = storage.summary();
    let field = |key: &str| info.get(key).and_then(Value::as_str).unwrap_or("");
    println!(
        "storage  mode={} | config={}",
        field("mode"),
        field("config_dir")
    );
    println!("         data={}", field("data_dir"));
    println!(
        "         projects={} | exports={}",
        field("projects_dir"),
        if field("exports_dir").is_empty() {
            "(per-project/prompt)"
        } else {
            field("exports_dir")
        }
    );
    println!(
        "         models={} | cache={} | temp={}",
        field("models_dir"),
        field("cache_dir"),
        field("temp_dir")
    );
    if problems == 0 {
        0
    } else {
        1
    }
}

#[derive(Default)]
struct RunArgs {
    video: Option<PathBuf>,
    out: Option<PathBuf>,
    clips: Option<i64>,
    min_seconds: Option<f64>,
    max_seconds: Option<f64>,
    direction: String,
    reframe: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    whisper_model: Option<String>,
    transcript: Option<PathBuf>,
    retranscribe: bool,
    no_captions: bool,
    segments: Vec<(f64, f64)>,
    json_mode: bool,
}

/// Parse `--segment START-END` padanan `_parse_segment` cli.py.
/// Asli melempar traceback ArgumentTypeError exit 1; Rust mencetak
/// pesan yang sama tanpa traceback (beda tercatat CLI-DESIGN.md).
fn parse_segment(text: &str) -> std::result::Result<(f64, f64), String> {
    let Some((start_text, end_text)) = text.split_once('-') else {
        return Err(format!("expected START-END, got '{text}'"));
    };
    let start = llm::parse_time_str(start_text);
    let end = llm::parse_time_str(end_text);
    match (start, end) {
        (Some(start), Some(end)) if end > start => Ok((start, end)),
        (Some(_), Some(_)) => Err(format!("end must be after start in '{text}'")),
        _ => Err(format!("bad time in '{text}'")),
    }
}

fn cmd_run(args: &[String]) -> u8 {
    let mut parsed = RunArgs::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        // Flag bernilai: `--flag value` dan `--flag=value` (argparse).
        let (flag, inline_value) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg, None),
        };
        macro_rules! value {
            () => {
                match inline_value.clone().or_else(|| args.get(i + 1).cloned()) {
                    Some(value) => {
                        if inline_value.is_none() {
                            i += 1;
                        }
                        value
                    }
                    None => {
                        eprintln!(
                            "{USAGE_RUN}clipx run: error: argument {flag}: expected one argument"
                        );
                        return 2;
                    }
                }
            };
        }
        match flag {
            "-h" | "--help" => {
                print!("{HELP_RUN}");
                return 0;
            }
            "--json" => parsed.json_mode = true,
            "--retranscribe" => parsed.retranscribe = true,
            "--no-captions" => parsed.no_captions = true,
            "-o" | "--out" => parsed.out = Some(PathBuf::from(value!())),
            "-n" | "--clips" => {
                let value = value!();
                match value.parse::<i64>() {
                    Ok(clips) => parsed.clips = Some(clips),
                    Err(_) => {
                        eprintln!(
                            "{USAGE_RUN}clipx run: error: argument -n/--clips: \
                             invalid int value: '{value}'"
                        );
                        return 2;
                    }
                }
            }
            "--min" | "--min-seconds" | "--max" | "--max-seconds" => {
                let value = value!();
                match value.parse::<f64>() {
                    Ok(seconds) if flag.starts_with("--min") => parsed.min_seconds = Some(seconds),
                    Ok(seconds) => parsed.max_seconds = Some(seconds),
                    Err(_) => {
                        eprintln!(
                            "{USAGE_RUN}clipx run: error: argument {flag}: \
                             invalid float value: '{value}'"
                        );
                        return 2;
                    }
                }
            }
            "-d" | "--direction" => parsed.direction = value!(),
            "--reframe" => {
                let value = value!();
                if !["blur", "center", "face"].contains(&value.as_str()) {
                    eprintln!(
                        "{USAGE_RUN}clipx run: error: argument --reframe: invalid choice: \
                         '{value}' (choose from 'blur', 'center', 'face')"
                    );
                    return 2;
                }
                parsed.reframe = Some(value);
            }
            "--provider" => {
                let value = value!();
                if !["anthropic", "openai", "gemini", "groq", "custom"].contains(&value.as_str()) {
                    eprintln!(
                        "{USAGE_RUN}clipx run: error: argument --provider: invalid choice: \
                         '{value}' (choose from 'anthropic', 'openai', 'gemini', 'groq', 'custom')"
                    );
                    return 2;
                }
                parsed.provider = Some(value);
            }
            "--model" => parsed.model = Some(value!()),
            "--base-url" => parsed.base_url = Some(value!()),
            "--whisper-model" => parsed.whisper_model = Some(value!()),
            "--transcript" => parsed.transcript = Some(PathBuf::from(value!())),
            "--segment" => {
                let value = value!();
                match parse_segment(&value) {
                    Ok(segment) => parsed.segments.push(segment),
                    Err(message) => {
                        if parsed.json_mode {
                            println!("{}", json!({"state": "error", "error": message}));
                        }
                        eprintln!("error: {message}");
                        return 1;
                    }
                }
            }
            flag if flag.starts_with('-') && flag != "-" => {
                eprintln!("{USAGE_RUN}clipx run: error: unrecognized arguments: {flag}");
                return 2;
            }
            _ => {
                if parsed.video.is_some() {
                    eprintln!("{USAGE_RUN}clipx run: error: unrecognized arguments: {arg}");
                    return 2;
                }
                parsed.video = Some(PathBuf::from(arg));
            }
        }
        i += 1;
    }
    let Some(video) = parsed.video.clone() else {
        eprintln!("{USAGE_RUN}clipx run: error: the following arguments are required: video");
        return 2;
    };
    let mut settings = config::load_settings(
        parsed.provider.as_deref(),
        parsed.base_url.as_deref(),
        parsed.model.as_deref(),
        None,
    );
    if let Some(min) = parsed.min_seconds {
        settings.min_seconds = min;
    }
    if let Some(max) = parsed.max_seconds {
        settings.max_seconds = max;
    }
    if let Some(model) = &parsed.whisper_model {
        settings.whisper_model = model.clone();
    }
    settings.clamp();
    if !video.exists() {
        // Teks + exit code sama asli; --json menambah objek stdout.
        if parsed.json_mode {
            println!(
                "{}",
                json!({"state": "error", "error": format!("video not found: {}", video.display())})
            );
        }
        eprintln!("video not found: {}", video.display());
        return 1;
    }
    let out_dir = parsed.out.clone().unwrap_or_else(|| {
        PathBuf::from("clips").join(
            video
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
    });
    if !parsed.json_mode {
        println!("clipx {VERSION}");
        println!("  video    {}", video.display());
        println!("  output   {}", config::resolve_path(&out_dir).display());
        println!(
            "  reframe  {}",
            parsed.reframe.as_deref().unwrap_or(&settings.reframe)
        );
        if parsed.segments.is_empty() {
            println!(
                "  llm      {} / {}",
                settings.provider,
                if settings.model.is_empty() {
                    "(no model)"
                } else {
                    &settings.model
                }
            );
        }
        println!("  whisper  {}", settings.whisper_model);
    }
    // Printer progress padanan `_printer` cli.py: ganti stage, tiap
    // 0,5 detik, atau done. Mode --json: progres ke stderr supaya
    // stdout tetap satu objek JSON.
    let printer_state = Mutex::new((String::new(), std::time::Instant::now()));
    let json_mode = parsed.json_mode;
    let emit = move |stage: &str, progress: f64, message: &str| {
        let mut state = printer_state.lock().unwrap_or_else(|e| e.into_inner());
        let changed = stage != state.0;
        if !(changed || state.1.elapsed().as_secs_f64() > 0.5 || stage == "done") {
            return;
        }
        state.0 = stage.to_string();
        state.1 = std::time::Instant::now();
        let line = format!("[{stage:<10}] {:3.0}%  {message}", progress * 100.0);
        if json_mode {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    };
    let storage = Storage::from_env();
    let result = pipeline::run(
        &storage,
        &video,
        &out_dir,
        &settings,
        &parsed.direction,
        parsed.clips,
        &parsed.segments,
        parsed.reframe.as_deref(),
        !parsed.no_captions,
        parsed.transcript.as_deref(),
        parsed.retranscribe,
        &emit,
    );
    match result {
        Ok(clips) => {
            if parsed.json_mode {
                println!(
                    "{}",
                    json!({
                        "state": "done",
                        "version": VERSION,
                        "git": GIT_HASH,
                        "video": config::path_str(&video),
                        "output": config::path_str(&config::resolve_path(&out_dir)),
                        "clips": clips,
                        "manifest": config::path_str(&out_dir.join("clips.json")),
                    })
                );
            } else {
                println!("\n{} clip(s):", clips.len());
                for clip in &clips {
                    println!(
                        "  {:5.1}s  {}  ->  {}",
                        clip.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
                        clip.get("title").and_then(Value::as_str).unwrap_or(""),
                        out_dir
                            .join(clip.get("file").and_then(Value::as_str).unwrap_or(""))
                            .display()
                    );
                }
                println!("\nmanifest: {}", out_dir.join("clips.json").display());
            }
            0
        }
        Err(error) => {
            if parsed.json_mode {
                println!("{}", json!({"state": "error", "error": error.to_string()}));
            }
            eprintln!("error: {error}");
            1
        }
    }
}

/// Server axum di thread sendiri; listener std sudah bind (port
/// bebas, socket ditahan) sebelum window dibuat — anti race port.
type ServerHandle = (
    u16,
    Arc<Jobs>,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<()>,
);

fn start_server(shell: Arc<shell::ShellState>, port: u16) -> config::Result<ServerHandle> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))
        .map_err(|error| config::Error::Runtime(format!("bind 127.0.0.1:{port} gagal: {error}")))?;
    let bound = listener
        .local_addr()
        .map(|addr| addr.port())
        .unwrap_or(port);
    listener
        .set_nonblocking(true)
        .map_err(|error| config::Error::Runtime(format!("listener nonblocking: {error}")))?;
    let (router, jobs) = router_with_shell(shell);
    let (shutdown_tx, shutdown_rx) = std::sync::mpsc::channel::<()>();
    let thread_jobs = jobs.clone();
    let handle = std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                eprintln!("error: runtime tokio gagal dibuat: {error}");
                return;
            }
        };
        runtime.block_on(async move {
            let listener = match tokio::net::TcpListener::from_std(listener) {
                Ok(listener) => listener,
                Err(error) => {
                    eprintln!("error: listener tokio gagal: {error}");
                    return;
                }
            };
            let (signal_tx, signal_rx) = tokio::sync::watch::channel(false);
            std::thread::spawn(move || {
                let _ = shutdown_rx.recv();
                let _ = signal_tx.send(true);
            });
            let mut graceful_rx = signal_rx.clone();
            let serve = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = graceful_rx.wait_for(|stop| *stop).await;
                thread_jobs.cancel_all();
            });
            // Koneksi <video> menggantung bisa menahan graceful
            // shutdown; batas 5 detik sama desktop.py, dihitung sejak
            // sinyal shutdown (bukan sejak server mulai).
            let mut deadline_rx = signal_rx;
            let serve = async move {
                let _ = serve.await;
            };
            tokio::pin!(serve);
            tokio::select! {
                _ = &mut serve => {}
                _ = async {
                    let _ = deadline_rx.wait_for(|stop| *stop).await;
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                } => {}
            }
        });
    });
    Ok((bound, jobs, shutdown_tx, handle))
}

fn cmd_app(args: &[String]) -> u8 {
    // `--headless` aditif untuk dev/replay/CI: server saja tanpa
    // window. Tanpa flag = desktop Tauri (perilaku asli `app`).
    let headless = args.iter().any(|arg| arg == "--headless")
        || std::env::var("CLIEPP_HEADLESS").is_ok_and(|value| value == "1");
    let rest: Vec<String> = args
        .iter()
        .filter(|arg| *arg != "--headless")
        .cloned()
        .collect();
    if let Some(code) = simple_help(&rest, "app") {
        return code;
    }
    gpu::start_detection();
    // Best-effort: bersihkan sisa updater yatim dari crash/proses lama.
    let _ = updater::sweep_updates(&Storage::from_env());
    let port: u16 = std::env::var("CLIEPP_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let shell_state = Arc::new(shell::ShellState::new());
    if headless {
        let (bound, jobs, shutdown_tx, handle) = match start_server(shell_state, port) {
            Ok(server) => server,
            Err(error) => {
                eprintln!("error: {error}");
                return 1;
            }
        };
        println!("cliepp {VERSION} (rust, git {GIT_HASH})");
        println!("listening http://127.0.0.1:{bound}");
        // Ctrl-C: cancel jobs lalu shutdown graceful.
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            if let Ok(runtime) = runtime {
                runtime.block_on(async {
                    let _ = tokio::signal::ctrl_c().await;
                });
            }
            jobs.cancel_all();
            let _ = shutdown_tx.send(());
            let _ = done_tx.send(());
        });
        let _ = handle.join();
        let _ = done_rx.recv();
        return 0;
    }
    shell::run_desktop(shell_state, move |shell_state| {
        let (bound, jobs, shutdown_tx, handle) = start_server(shell_state, port)?;
        // desktop.json sama desktop.py; dihapus shell saat exit.
        let app_dir = config::app_dir();
        let url = format!("http://127.0.0.1:{bound}/?v={VERSION}");
        if let Err(error) = config::write_json_atomic(
            &app_dir.join("desktop.json"),
            &json!({"pid": std::process::id(), "port": bound, "url": url}),
        ) {
            eprintln!("warning: desktop.json: {error}");
        }
        println!("clipx desktop on {url}");
        Ok(shell::DesktopServer {
            port: bound,
            shutdown: Box::new(move || {
                jobs.cancel_all();
                let _ = shutdown_tx.send(());
                // Tunggu server maks 5 detik di thread terpisah
                // supaya event loop Tauri tidak terblokir.
                std::thread::spawn(move || {
                    let _ = handle.join();
                });
            }),
        })
    })
}

#[derive(Clone)]
struct AppState {
    static_dir: PathBuf,
    storage: Storage,
    jobs: Arc<Jobs>,
    shell: Arc<shell::ShellState>,
    instant: instant::InstantManager,
}

fn router_with_shell(shell: Arc<shell::ShellState>) -> (Router, Arc<Jobs>) {
    let jobs = Arc::new(Jobs::default());
    let storage = Storage::from_env();
    let instant = instant::InstantManager::new(storage.clone());
    let state = AppState {
        static_dir: static_dir(),
        storage,
        jobs: jobs.clone(),
        shell,
        instant,
    };
    let router = Router::new()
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
        .route("/api/updater", get(api_updater_status))
        .route("/api/updater/settings", post(api_updater_settings))
        .route("/api/updater/check", post(api_updater_check))
        .route("/api/updater/install", post(api_updater_install))
        .route("/api/updater/apply", post(api_updater_apply))
        .route("/api/dialog/open", post(api_dialog_open))
        .route("/api/reveal", post(api_reveal))
        // Route ke-97 di luar inventaris 96: bridge window shell,
        // setara pywebview lama yang juga di luar HTTP (token wajib).
        .route("/api/_shell/window", post(api_shell_window))
        .route("/api/_shell/notify", post(api_shell_notify))
        .route("/api/gpu", get(api_gpu))
        .route("/api/gpu/detect", post(api_gpu_detect))
        .route("/api/settings", post(api_save_settings))
        .route("/api/settings/models", post(api_settings_models))
        .route("/api/settings/test", post(api_settings_test))
        .route("/api/projects", get(api_projects))
        .route("/api/renders", get(api_renders))
        // Wave 9 aditif: library folder manual/favorit/sampah/search,
        // cut-ranges draft, waveform peaks cache. API lama tidak berubah.
        .route(
            "/api/library/folders",
            get(api_library_folders).post(api_library_folder_create),
        )
        .route(
            "/api/library/folders/{fid}",
            patch(api_library_folder_rename).delete(api_library_folder_delete),
        )
        .route("/api/library/search", get(api_library_search))
        .route(
            "/api/library/projects/{pid}/folder",
            put(api_library_project_folder),
        )
        .route(
            "/api/library/projects/{pid}/favorite",
            post(api_library_project_favorite),
        )
        .route(
            "/api/library/projects/{pid}/trash",
            post(api_library_project_trash),
        )
        .route(
            "/api/library/projects/{pid}/restore",
            post(api_library_project_restore),
        )
        .route(
            "/api/library/projects/{pid}/clips/{cid}/folder",
            put(api_library_clip_folder),
        )
        .route(
            "/api/library/projects/{pid}/clips/{cid}/favorite",
            post(api_library_clip_favorite),
        )
        .route(
            "/api/library/projects/{pid}/clips/{cid}/trash",
            post(api_library_clip_trash),
        )
        .route(
            "/api/library/projects/{pid}/clips/{cid}/restore",
            post(api_library_clip_restore),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/cut-ranges",
            get(api_cut_ranges)
                .put(api_cut_ranges_save)
                .delete(api_cut_ranges_clear),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/cut-ranges/apply",
            post(api_cut_ranges_apply),
        )
        .route("/api/projects/{pid}/waveform", get(api_project_waveform))
        .route(
            "/api/projects/{pid}",
            get(api_get_project)
                .patch(api_patch_project)
                .delete(api_delete_project),
        )
        .route("/api/branding", get(api_get_branding).put(api_put_branding))
        .route("/api/layout-templates", get(api_layout_templates))
        // Wave 10 aditif: instant clip opt-in (ADR-028).
        .route("/api/instant/status", get(api_instant_status))
        .route("/api/instant/settings", put(api_instant_settings))
        .route("/api/instant/start", post(api_instant_start))
        .route("/api/instant/stop", post(api_instant_stop))
        .route("/api/instant/save", post(api_instant_save))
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
        .route("/api/projects/file", post(api_import_file))
        .route("/api/projects/upload", post(api_upload))
        .route("/api/projects/url", post(api_import_url))
        .route(
            "/api/projects/{pid}/branding",
            put(api_put_project_branding),
        )
        .route("/media/branding/{kind}", get(api_branding_media))
        .route("/api/projects/{pid}/posts/apply", post(api_posts_apply))
        .route("/api/projects/{pid}/clips", post(api_add_clip))
        .route(
            "/api/projects/{pid}/clips/{cid}",
            patch(api_patch_clip).delete(api_delete_clip),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/template",
            post(api_clip_template),
        )
        .route("/api/projects/{pid}/template", post(api_project_template))
        .route(
            "/api/projects/{pid}/clips/{cid}/fill-subtitles",
            post(api_fill_subtitles),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/duplicate",
            post(api_duplicate_clip),
        )
        .route(
            "/api/projects/{pid}/clips/{cid}/track",
            post(api_clip_track),
        )
        .route("/api/projects/{pid}/translate", post(api_translate))
        .route(
            "/api/projects/{pid}/clips/{cid}/typos",
            post(api_clip_typos),
        )
        .route("/api/projects/{pid}/render", post(api_render))
        .route("/api/projects/{pid}/transcript/srt", post(api_import_srt))
        .route(
            "/api/projects/{pid}/renders/{rid}",
            delete(api_delete_render),
        )
        .route("/media/{pid}/source", get(api_media_source))
        .route("/media/{pid}/thumb.jpg", get(api_media_thumb))
        .route("/media/{pid}/clips/{cid}/thumb.jpg", get(api_clip_thumb))
        .route("/media/{pid}/render-thumbs/{rid}", get(api_render_thumb))
        .route("/media/{pid}/clips/{cid}/strip.jpg", get(api_clip_strip))
        .route("/api/projects/{pid}/clips/{cid}/wave", get(api_clip_wave))
        .route("/media/{pid}/renders/{file}", get(api_rendered_file))
        .fallback(not_ported)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024))
        .layer(middleware::from_fn(local_only_and_label))
        .with_state(state);
    (router, jobs)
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

/// Fallback route NOL (wave 8): semua 96 route ter-wire; path
/// ngawur = 404 FastAPI asli (rekaman HTTP 22/23).
async fn not_ported() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"detail": "Not Found"}))).into_response()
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

/// Folder frontend utuh. Urutan: env eksplisit, samping exe (terpasang),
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
        "desktop": state.shell.is_desktop()
    });
    if let Some(error) = &settings.api_key_error {
        config["credential_error"] = json!(error);
    }
    config
}

async fn api_config(State(state): State<AppState>) -> Json<Value> {
    Json(config_json(&state))
}

// ---------------------------------------------------------------- Updater + shell (wave 8)

async fn api_updater_status(State(state): State<AppState>) -> Json<Value> {
    Json(updater::status(&state.storage))
}

async fn api_updater_settings(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    // Validasi panjang pydantic asli: repo<=120, token<=300,
    // skipped_version<=40.
    for (field, limit) in [("repo", 120), ("token", 300), ("skipped_version", 40)] {
        if let Some(value) = map.get(field).and_then(Value::as_str) {
            if value.chars().count() > limit {
                return validation_error(field, "String should have at most", "string_too_long");
            }
        }
    }
    match updater::save_prefs(&state.storage, &map) {
        Ok(_) => Json(updater::status(&state.storage)).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_updater_check(State(state): State<AppState>) -> Response {
    let storage = state.storage.clone();
    // Cek jaringan blocking (ureq) di luar runtime async.
    match tokio::task::spawn_blocking(move || updater::check_update(&storage)).await {
        Ok(Ok(info)) => Json(info).into_response(),
        Ok(Err(error)) => error_response(error),
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("updater check gagal: {error}"),
        ),
    }
}

async fn api_updater_install(State(state): State<AppState>) -> Response {
    let storage = state.storage.clone();
    match state
        .jobs
        .submit_full("update", None, move |cancel, progress| {
            updater::download_update(&storage, cancel, &|stage, frac, message| {
                progress(stage, frac, message)
            })
        }) {
        Ok(job) => Json(job).into_response(),
        Err(response) => response,
    }
}

async fn api_updater_apply(State(state): State<AppState>) -> Response {
    match updater::apply_staged_update(&state.storage) {
        Ok(result) => Json(result).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_dialog_open(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let kind = map.get("kind").and_then(Value::as_str).unwrap_or("");
    if !matches!(
        kind,
        "video" | "cookies" | "image" | "folder" | "srt" | "sfx" | "outro"
    ) {
        return validation_ctx(
            "kind",
            "string_pattern_mismatch",
            "String should match pattern '^(video|cookies|image|folder|srt|sfx|outro)$'",
            json!(kind),
            json!({"pattern": "^(video|cookies|image|folder|srt|sfx|outro)$"}),
        );
    }
    match state.shell.pick_dialog(kind).await {
        Ok(path) => Json(json!({
            "path": path.map(|p| config::path_str(&p))
        }))
        .into_response(),
        Err(Error::NotFound) => detail(StatusCode::NOT_FOUND, "desktop dialog unavailable"),
        Err(error) => error_response(error),
    }
}

/// Bridge window shell: token per-run wajib, selain itu 403.
async fn api_shell_window(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let given = headers
        .get("x-cliepp-shell")
        .and_then(|value| value.to_str().ok());
    if !state.shell.token_ok(given) {
        return detail(StatusCode::FORBIDDEN, "shell token required");
    }
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let action = map.get("action").and_then(Value::as_str).unwrap_or("");
    let edge = map.get("edge").and_then(Value::as_i64).unwrap_or(0);
    match state.shell.window_action(action, edge) {
        Ok(result) => Json(result).into_response(),
        Err(Error::NotFound) => detail(StatusCode::NOT_FOUND, "desktop window unavailable"),
        Err(error) => error_response(error),
    }
}

/// Bridge toast OS: token per-run wajib, selain itu 403.
async fn api_shell_notify(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let given = headers
        .get("x-cliepp-shell")
        .and_then(|value| value.to_str().ok());
    if !state.shell.token_ok(given) {
        return detail(StatusCode::FORBIDDEN, "shell token required");
    }
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let Some(title) = map.get("title").and_then(Value::as_str) else {
        return validation_error("title", "Field required", "missing");
    };
    let body = map.get("body").and_then(Value::as_str).unwrap_or("");
    match state.shell.notify(title, body) {
        Ok(result) => Json(result).into_response(),
        Err(Error::NotFound) => detail(StatusCode::NOT_FOUND, "desktop notification unavailable"),
        Err(error) => error_response(error),
    }
}

async fn api_reveal(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let Some(pid) = map.get("pid").and_then(Value::as_str) else {
        return validation_error("pid", "Field required", "missing");
    };
    let project = match load_project(&state, pid) {
        Ok(project) => project,
        Err(response) => return response,
    };
    let target = if let Some(path) = map.get("path").and_then(Value::as_str) {
        // Padanan reveal web.py: hanya file di renders project.
        let renders = match project::project_dir(&state.storage, pid) {
            Ok(dir) => config::resolve_path(&dir.join("renders")),
            Err(error) => return error_response(error),
        };
        let candidate = Path::new(path);
        let resolved = if candidate.is_absolute() {
            config::resolve_path(candidate)
        } else {
            match inside_project(&state, pid, path) {
                Ok(path) => path,
                // Path kabur dari project = pesan renders asli.
                Err(_) => {
                    return bad_request("path must be a file inside the project renders folder")
                }
            }
        };
        if !resolved.starts_with(&renders) || !resolved.is_file() {
            return bad_request("path must be a file inside the project renders folder");
        }
        resolved
    } else {
        let rid = map.get("rid").and_then(Value::as_str);
        let item = rid.and_then(|rid| {
            project
                .get("renders")
                .and_then(Value::as_array)
                .and_then(|renders| {
                    renders
                        .iter()
                        .find(|item| item.get("id").and_then(Value::as_str) == Some(rid))
                })
        });
        let mut exported = item
            .and_then(|item| item.get("exported"))
            .and_then(Value::as_str)
            .map(PathBuf::from);
        if let (Some(item), Some(path)) = (item, exported.as_ref()) {
            let suffix = path
                .extension()
                .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
                .unwrap_or_default();
            let file = item.get("file").and_then(Value::as_str).unwrap_or("");
            let file_suffix = Path::new(file)
                .extension()
                .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
                .unwrap_or_default();
            let exported_name = item
                .get("exported_name")
                .and_then(Value::as_str)
                .unwrap_or_else(|| {
                    Path::new(file)
                        .file_name()
                        .map(|name| name.to_str().unwrap_or(""))
                        .unwrap_or("")
                });
            let source = project
                .get("source")
                .and_then(|source| source.get("path"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !matches!(suffix.as_str(), ".mp4" | ".webm" | ".mov" | ".mkv")
                || suffix != file_suffix
                || path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    != Some(exported_name.to_string())
                || !path.is_absolute()
                || config::resolve_path(path) == config::resolve_path(Path::new(source))
            {
                exported = None;
            }
        }
        if let Some(path) = exported.filter(|path| path.is_file()) {
            path
        } else if let Some(item) = item {
            let file = item.get("file").and_then(Value::as_str).unwrap_or("");
            match inside_project(&state, pid, file) {
                Ok(path) => path,
                Err(response) => return response,
            }
        } else {
            match project::project_dir(&state.storage, pid) {
                Ok(dir) => config::resolve_path(&dir),
                Err(error) => return error_response(error),
            }
        }
    };
    match shell::reveal(&target) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(error) => error_response(error),
    }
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

// ---------------------------------------------------------------- Library wave 9

fn library_error(error: Error) -> Response {
    match &error {
        Error::Value(message) if message == "folder not found" => {
            detail(StatusCode::NOT_FOUND, message)
        }
        _ => error_response(error),
    }
}

fn optional_body_object(body: &Bytes) -> std::result::Result<Map<String, Value>, Response> {
    match parse_body(body)? {
        Value::Null => Ok(Map::new()),
        Value::Object(map) => Ok(map),
        _ => Err(validation_error(
            "",
            "Input should be a valid dictionary",
            "dict_type",
        )),
    }
}

fn folder_name_from_body(body: &Bytes) -> std::result::Result<String, Response> {
    let map = body_object(body)?;
    match map.get("name") {
        Some(Value::String(name)) => Ok(name.clone()),
        Some(_) => Err(validation_error(
            "name",
            "Input should be a valid string",
            "string_type",
        )),
        None => Err(validation_error("name", "Field required", "missing")),
    }
}

async fn api_library_folders(State(state): State<AppState>) -> Response {
    match library::folders_with_counts(&state.storage) {
        Ok(folders) => Json(json!({ "folders": folders })).into_response(),
        Err(error) => library_error(error),
    }
}

async fn api_library_folder_create(State(state): State<AppState>, body: Bytes) -> Response {
    let name = match folder_name_from_body(&body) {
        Ok(name) => name,
        Err(response) => return response,
    };
    match library::create_folder(&state.storage, &name) {
        Ok(folder) => (StatusCode::CREATED, Json(json!({ "folder": folder }))).into_response(),
        Err(error) => library_error(error),
    }
}

async fn api_library_folder_rename(
    State(state): State<AppState>,
    UrlPath(fid): UrlPath<String>,
    body: Bytes,
) -> Response {
    if let Err(response) = valid_id(&fid) {
        return response;
    }
    let name = match folder_name_from_body(&body) {
        Ok(name) => name,
        Err(response) => return response,
    };
    match library::rename_folder(&state.storage, &fid, &name) {
        Ok(folder) => Json(json!({ "folder": folder })).into_response(),
        Err(error) => library_error(error),
    }
}

async fn api_library_folder_delete(
    State(state): State<AppState>,
    UrlPath(fid): UrlPath<String>,
) -> Response {
    if let Err(response) = valid_id(&fid) {
        return response;
    }
    match library::delete_folder(&state.storage, &fid) {
        Ok(unassigned) => {
            Json(json!({ "ok": true, "id": fid, "unassigned": unassigned })).into_response()
        }
        Err(error) => library_error(error),
    }
}

async fn api_library_search(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let query = params.get("q").cloned().unwrap_or_default();
    if query.chars().count() > 500 {
        return bad_request("search at most 500 characters");
    }
    let folder_id = params
        .get("folder_id")
        .filter(|value| !value.is_empty())
        .cloned();
    if let Some(fid) = &folder_id {
        if let Err(response) = valid_id(fid) {
            return response;
        }
        match library::folder_exists(&state.storage, fid) {
            Ok(true) => {}
            Ok(false) => return detail(StatusCode::NOT_FOUND, "folder not found"),
            Err(error) => return library_error(error),
        }
    }
    let favorite_only = match params.get("favorite").map(String::as_str) {
        None | Some("0" | "false") => false,
        Some("1" | "true") => true,
        Some(_) => return bad_request("favorite needs 0 or 1"),
    };
    let trashed = match params.get("trashed").map(String::as_str) {
        None | Some("0" | "false" | "exclude") => library::TrashedFilter::Exclude,
        Some("1" | "true" | "only") => library::TrashedFilter::Only,
        Some("all") => library::TrashedFilter::All,
        Some(_) => return bad_request("trashed needs 0, 1 or all"),
    };
    let sort_name = match params.get("sort").map(String::as_str) {
        None | Some("recent") => false,
        Some("name") => true,
        Some(_) => return bad_request("sort needs recent or name"),
    };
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
        None => 50,
        Some(value) => match value.parse() {
            Ok(parsed) => parsed,
            Err(_) => {
                return validation_error("limit", "Input should be a valid integer", "int_parsing")
            }
        },
    };
    if offset < 0 || !(1..=200).contains(&limit) {
        return bad_request("offset must be nonnegative, limit 1..200");
    }
    Json(library::search(
        &state.storage,
        &library::SearchParams {
            query,
            folder_id,
            favorite_only,
            trashed,
            sort_name,
            limit: limit as usize,
            offset: offset as usize,
        },
    ))
    .into_response()
}

/// `folder_id` wajib ada: string id folder, atau null untuk melepas.
fn folder_assignment(
    state: &AppState,
    body: &Bytes,
) -> std::result::Result<Option<String>, Response> {
    let map = body_object(body)?;
    match map.get("folder_id") {
        None => Err(validation_error("folder_id", "Field required", "missing")),
        Some(Value::Null) => Ok(None),
        Some(Value::String(fid)) => {
            valid_id(fid)?;
            match library::folder_exists(&state.storage, fid) {
                Ok(true) => Ok(Some(fid.clone())),
                Ok(false) => Err(detail(StatusCode::NOT_FOUND, "folder not found")),
                Err(error) => Err(library_error(error)),
            }
        }
        Some(_) => Err(validation_error(
            "folder_id",
            "Input should be a valid string or null",
            "string_type",
        )),
    }
}

/// Body opsional `{"favorite": bool}` / `{"trashed": bool}`; kosong =
/// toggle (favorite) atau true (trash, ditentukan pemanggil).
fn bool_body(body: &Bytes, field: &str) -> std::result::Result<Option<bool>, Response> {
    let map = optional_body_object(body)?;
    match map.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(validation_error(
            field,
            "Input should be a valid boolean",
            "bool_type",
        )),
    }
}

fn mutate_library_project<F>(
    state: &AppState,
    pid: &str,
    edit: F,
) -> std::result::Result<Value, Response>
where
    F: FnOnce(&mut Value) -> config::Result<()>,
{
    load_project(state, pid)?;
    project::update(&state.storage, pid, edit).map_err(error_response)
}

fn mutate_library_clip<F>(
    state: &AppState,
    pid: &str,
    cid: &str,
    edit: F,
) -> std::result::Result<Value, Response>
where
    F: FnOnce(&mut Value) -> config::Result<()>,
{
    let data = load_project(state, pid)?;
    find_clip(&data, cid)?;
    let cid_owned = cid.to_string();
    let mut edit = Some(edit);
    let updated = project::update(&state.storage, pid, move |current| {
        let Some(clip) = current
            .get_mut("clips")
            .and_then(Value::as_array_mut)
            .and_then(|clips| {
                clips
                    .iter_mut()
                    .find(|clip| clip.get("id").and_then(Value::as_str) == Some(&cid_owned))
            })
        else {
            return Err(Error::value("item not found"));
        };
        edit.take().expect("edit sekali")(clip)
    })
    .map_err(|error| match error {
        Error::Value(message) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        other => error_response(other),
    })?;
    find_clip(&updated, cid).cloned()
}

fn project_library_reply(pid: &str, data: &Value) -> Response {
    Json(json!({
        "ok": true,
        "id": pid,
        "folder_id": library::folder_id_of(data),
        "favorite": library::is_favorite(data),
        "trashed_at": library::trashed_at(data),
    }))
    .into_response()
}

fn clip_library_reply(pid: &str, cid: &str, clip: &Value) -> Response {
    Json(json!({
        "ok": true,
        "project_id": pid,
        "clip_id": cid,
        "folder_id": library::folder_id_of(clip),
        "favorite": library::is_favorite(clip),
        "trashed_at": library::trashed_at(clip),
    }))
    .into_response()
}

async fn api_library_project_folder(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let folder_id = match folder_assignment(&state, &body) {
        Ok(folder_id) => folder_id,
        Err(response) => return response,
    };
    match mutate_library_project(&state, &pid, move |data| {
        data["folder_id"] = json!(folder_id);
        Ok(())
    }) {
        Ok(data) => project_library_reply(&pid, &data),
        Err(response) => response,
    }
}

async fn api_library_clip_folder(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let folder_id = match folder_assignment(&state, &body) {
        Ok(folder_id) => folder_id,
        Err(response) => return response,
    };
    match mutate_library_clip(&state, &pid, &cid, move |clip| {
        clip["folder_id"] = json!(folder_id);
        Ok(())
    }) {
        Ok(clip) => clip_library_reply(&pid, &cid, &clip),
        Err(response) => response,
    }
}

async fn api_library_project_favorite(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let wanted = match bool_body(&body, "favorite") {
        Ok(wanted) => wanted,
        Err(response) => return response,
    };
    match mutate_library_project(&state, &pid, move |data| {
        let next = wanted.unwrap_or_else(|| !library::is_favorite(data));
        data["favorite"] = json!(next);
        Ok(())
    }) {
        Ok(data) => project_library_reply(&pid, &data),
        Err(response) => response,
    }
}

async fn api_library_clip_favorite(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let wanted = match bool_body(&body, "favorite") {
        Ok(wanted) => wanted,
        Err(response) => return response,
    };
    match mutate_library_clip(&state, &pid, &cid, move |clip| {
        let next = wanted.unwrap_or_else(|| !library::is_favorite(clip));
        clip["favorite"] = json!(next);
        Ok(())
    }) {
        Ok(clip) => clip_library_reply(&pid, &cid, &clip),
        Err(response) => response,
    }
}

async fn api_library_project_trash(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let wanted = match bool_body(&body, "trashed") {
        Ok(wanted) => wanted.unwrap_or(true),
        Err(response) => return response,
    };
    match mutate_library_project(&state, &pid, move |data| {
        data["trashed_at"] = if wanted {
            json!(config::now_iso())
        } else {
            Value::Null
        };
        Ok(())
    }) {
        Ok(data) => project_library_reply(&pid, &data),
        Err(response) => response,
    }
}

async fn api_library_project_restore(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
) -> Response {
    match mutate_library_project(&state, &pid, |data| {
        data["trashed_at"] = Value::Null;
        Ok(())
    }) {
        Ok(data) => project_library_reply(&pid, &data),
        Err(response) => response,
    }
}

async fn api_library_clip_trash(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let wanted = match bool_body(&body, "trashed") {
        Ok(wanted) => wanted.unwrap_or(true),
        Err(response) => return response,
    };
    match mutate_library_clip(&state, &pid, &cid, move |clip| {
        clip["trashed_at"] = if wanted {
            json!(config::now_iso())
        } else {
            Value::Null
        };
        Ok(())
    }) {
        Ok(clip) => clip_library_reply(&pid, &cid, &clip),
        Err(response) => response,
    }
}

async fn api_library_clip_restore(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    match mutate_library_clip(&state, &pid, &cid, |clip| {
        clip["trashed_at"] = Value::Null;
        Ok(())
    }) {
        Ok(clip) => clip_library_reply(&pid, &cid, &clip),
        Err(response) => response,
    }
}

// ---------------------------------------------------------------- Cut-ranges wave 9
// Tandai dulu (draft di clip.cut_ranges_draft), terapkan kemudian ke
// clip.cuts yang sudah dihormati render (reframe/pipeline).

fn cut_ranges_reply(clip: &Value) -> Response {
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let cuts = match captions::validate_cuts(clip.get("cuts"), start, end) {
        Ok(cuts) => cuts,
        Err(error) => return error_response(error),
    };
    Json(json!({
        "draft": library::ranges_json(&library::draft_of(clip)),
        "cuts": library::cuts_json(&cuts),
        "has_timeline": clip.get("timeline").is_some_and(|t| !t.is_null()),
        "kept_seconds": library::kept_seconds(clip, &cuts),
    }))
    .into_response()
}

fn load_clip_value(state: &AppState, pid: &str, cid: &str) -> std::result::Result<Value, Response> {
    let data = load_project(state, pid)?;
    find_clip(&data, cid).cloned()
}

async fn api_cut_ranges(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    match load_clip_value(&state, &pid, &cid) {
        Ok(clip) => cut_ranges_reply(&clip),
        Err(response) => response,
    }
}

async fn api_cut_ranges_save(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let Some(ranges_input) = map.get("ranges").cloned() else {
        return validation_error("ranges", "Field required", "missing");
    };
    let ranges = match library::parse_cut_ranges(&ranges_input) {
        Ok(ranges) => ranges,
        Err(error) => return error_response(error),
    };
    match mutate_library_clip(&state, &pid, &cid, move |clip| {
        let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
        let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
        let draft = library::normalize_cut_ranges(&ranges, start, end)?;
        clip["cut_ranges_draft"] = library::ranges_json(&draft);
        Ok(())
    }) {
        Ok(clip) => cut_ranges_reply(&clip),
        Err(response) => response,
    }
}

async fn api_cut_ranges_clear(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    match mutate_library_clip(&state, &pid, &cid, |clip| {
        clip["cut_ranges_draft"] = json!([]);
        Ok(())
    }) {
        Ok(clip) => cut_ranges_reply(&clip),
        Err(response) => response,
    }
}

async fn api_cut_ranges_apply(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    // Body kosong = terapkan draft tersimpan. `ranges` eksplisit =
    // tandai+terapkan sekali jalan (pilihan UI, bukan default).
    let map = match optional_body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let explicit = match map.get("ranges") {
        None | Some(Value::Null) => None,
        Some(input) => match library::parse_cut_ranges(input) {
            Ok(ranges) => Some(ranges),
            Err(error) => return error_response(error),
        },
    };
    let mut removed_splits = 0usize;
    let result = mutate_library_clip(&state, &pid, &cid, |clip| {
        let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
        let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
        let draft = match &explicit {
            Some(ranges) => library::normalize_cut_ranges(ranges, start, end)?,
            None => library::draft_of(clip),
        };
        if draft.is_empty() {
            return Err(Error::value("no cut-ranges draft to apply"));
        }
        let (cuts, removed) = library::apply_cut_ranges(clip, &draft)?;
        removed_splits = removed;
        clip["cuts"] = library::cuts_json(&cuts);
        clip["cut_ranges_draft"] = json!([]);
        if removed > 0 {
            let kept: Vec<Value> = clip
                .get("splits")
                .and_then(Value::as_array)
                .map(|points| {
                    points
                        .iter()
                        .filter(|point| {
                            point.as_f64().is_some_and(|t| {
                                start + 0.1 - 1e-9 <= t
                                    && t <= end - 0.1 + 1e-9
                                    && !cuts.iter().any(|[a, b]| *a < t && t < *b)
                            })
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            clip["splits"] = Value::Array(kept);
        }
        Ok(())
    });
    match result {
        Ok(clip) => {
            let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
            let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
            let cuts = match captions::validate_cuts(clip.get("cuts"), start, end) {
                Ok(cuts) => cuts,
                Err(error) => return error_response(error),
            };
            Json(json!({
                "ok": true,
                "draft": [],
                "cuts": library::cuts_json(&cuts),
                "removed_splits": removed_splits,
                "kept_seconds": library::kept_seconds(&clip, &cuts),
            }))
            .into_response()
        }
        Err(response) => response,
    }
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
    if let Err(response) = state.jobs.idle(&pid) {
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

async fn api_instant_status(State(state): State<AppState>) -> Response {
    Json(state.instant.status()).into_response()
}
async fn api_instant_settings(State(state): State<AppState>, body: Bytes) -> Response {
    let value = match parse_body(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };
    match state.instant.update_settings(value) {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}
async fn api_instant_start(State(state): State<AppState>) -> Response {
    match state.instant.start() {
        Ok(v) => Json(v).into_response(),
        Err(e) => error_response(e),
    }
}
async fn api_instant_stop(State(state): State<AppState>) -> Response {
    Json(state.instant.stop()).into_response()
}
async fn api_instant_save(State(state): State<AppState>) -> Response {
    let manager = state.instant.clone();
    match tokio::task::spawn_blocking(move || manager.save_clip()).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => error_response(e),
        Err(e) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("instant save failed: {e}"),
        ),
    }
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
// Registry + antrian job pola asli (web.py Job/_submit/_consume/_prune):
// 2 worker FIFO (utama + track), tiap antrian maks 100 queued, job
// selesai di-prune (50 terakhir + TTL 1 jam, ADR-016), cancel queued
// langsung cancelled, cancel running membunuh proses anak lewat
// AtomicBool yang dicek pipeline/ffmpeg/yt-dlp.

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
    finished_at: Option<std::time::Instant>,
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

/// Konteks kerja job: cancel + progress + mutasi project_id/model
/// (import/analyze-url mengisi project_id sesudah unduh, pola asli).
struct JobCtx {
    id: String,
    cancel: Arc<AtomicBool>,
    registry: Arc<Jobs>,
}

impl JobCtx {
    fn progress(&self, stage: &str, fraction: f64, message: &str) {
        self.registry.event(&self.id, stage, message, fraction);
    }
    fn emit(&self) -> impl Fn(&str, f64, &str) + Sync + '_ {
        move |stage, fraction, message| self.progress(stage, fraction, message)
    }
    fn set_project_id(&self, pid: &str) {
        let mut jobs = self.registry.lock();
        if let Some(job) = jobs.iter_mut().find(|job| job.id == self.id) {
            job.project_id = Some(pid.to_string());
        }
    }
}

type JobWork = Box<dyn FnOnce(&JobCtx) -> config::Result<Value> + Send>;
type JobSender = std::sync::mpsc::SyncSender<(String, JobWork)>;
type SettingsCheck = fn(Option<&Value>) -> config::Result<Value>;

#[derive(Default)]
struct Jobs {
    inner: Mutex<Vec<Job>>,
    queues: Mutex<Option<(JobSender, JobSender)>>,
    stopping: AtomicBool,
}

impl Jobs {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Job>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn prune(jobs: &mut Vec<Job>) {
        // TTL 1 jam untuk job selesai + simpan 50 selesai terakhir.
        let now = std::time::Instant::now();
        jobs.retain(|job| {
            job.finished_at
                .is_none_or(|at| now.duration_since(at) < std::time::Duration::from_secs(3600))
        });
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
        let mut jobs = self.lock();
        Self::prune(&mut jobs);
        jobs.iter()
            .filter(|job| !active || matches!(job.status.as_str(), "queued" | "running"))
            .map(Job::public)
            .collect()
    }

    fn get(&self, jid: &str) -> Option<Value> {
        let mut jobs = self.lock();
        Self::prune(&mut jobs);
        jobs.iter().find(|job| job.id == jid).map(Job::public)
    }

    fn cancel(&self, jid: &str) -> Option<Value> {
        let mut jobs = self.lock();
        let job = jobs.iter_mut().find(|job| job.id == jid)?;
        job.cancel.store(true, Ordering::Relaxed);
        if job.status == "queued" {
            job.status = "cancelled".to_string();
            job.stage = "cancelled".to_string();
            job.finished_at = Some(std::time::Instant::now());
        }
        let public = job.public();
        Self::prune(&mut jobs);
        Some(public)
    }

    fn cancel_all(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        let mut jobs = self.lock();
        for job in jobs.iter_mut() {
            if matches!(job.status.as_str(), "queued" | "running") {
                job.cancel.store(true, Ordering::Relaxed);
                if job.status == "queued" {
                    job.status = "cancelled".to_string();
                    job.stage = "cancelled".to_string();
                    job.finished_at = Some(std::time::Instant::now());
                }
            }
        }
    }

    fn event(&self, jid: &str, stage: &str, message: &str, progress: f64) {
        let mut jobs = self.lock();
        if let Some(job) = jobs.iter_mut().find(|job| job.id == jid) {
            job.stage = stage.to_string();
            job.message = message.chars().take(2000).collect();
            job.progress = progress.clamp(0.0, 1.0);
        }
    }

    /// `_idle` asli: project dengan job queued/running -> 409.
    fn idle(&self, pid: &str) -> std::result::Result<(), Response> {
        let jobs = self.lock();
        if jobs.iter().any(|job| {
            job.project_id.as_deref() == Some(pid)
                && matches!(job.status.as_str(), "queued" | "running")
        }) {
            Err(detail(StatusCode::CONFLICT, "project has an active job"))
        } else {
            Ok(())
        }
    }

    fn find_active_import(&self, url: &str) -> Option<Value> {
        let jobs = self.lock();
        jobs.iter()
            .find(|job| {
                job.kind == "import"
                    && job.source_url == url
                    && matches!(job.status.as_str(), "queued" | "running")
                    && !job.cancel.load(Ordering::Relaxed)
            })
            .map(Job::public)
    }

    fn cancel_of(&self, jid: &str) -> Option<Arc<AtomicBool>> {
        let jobs = self.lock();
        jobs.iter()
            .find(|job| job.id == jid)
            .map(|job| job.cancel.clone())
    }

    fn ensure_workers(self: &Arc<Self>) {
        let mut queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        if queues.is_some() {
            return;
        }
        let (main_tx, main_rx) = std::sync::mpsc::sync_channel::<(String, JobWork)>(100);
        let (track_tx, track_rx) = std::sync::mpsc::sync_channel::<(String, JobWork)>(100);
        for rx in [main_rx, track_rx] {
            let registry = self.clone();
            std::thread::spawn(move || {
                while let Ok((id, work)) = rx.recv() {
                    registry.run_one(&id, work);
                }
            });
        }
        *queues = Some((main_tx, track_tx));
    }

    fn run_one(self: &Arc<Self>, id: &str, work: JobWork) {
        let cancel = {
            let mut jobs = self.lock();
            let Some(job) = jobs.iter_mut().find(|job| job.id == id) else {
                return;
            };
            if job.status == "cancelled" || job.cancel.load(Ordering::Relaxed) {
                job.status = "cancelled".to_string();
                job.stage = "cancelled".to_string();
                job.finished_at = Some(std::time::Instant::now());
                return;
            }
            job.status = "running".to_string();
            job.cancel.clone()
        };
        let ctx = JobCtx {
            id: id.to_string(),
            cancel: cancel.clone(),
            registry: self.clone(),
        };
        let outcome = work(&ctx);
        let mut jobs = self.lock();
        if let Some(job) = jobs.iter_mut().find(|job| job.id == id) {
            match outcome {
                Ok(result) => {
                    // _consume asli: result mulai {project_id} (+model),
                    // lalu field kind-spesifik dari closure kerja.
                    let mut merged = json!({"project_id": job.project_id});
                    if !job.model.is_empty() {
                        merged["model"] = json!(job.model);
                    }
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
                    job.status = if cancel.load(Ordering::Relaxed)
                        || error.to_string() == "cancelled"
                        || error.to_string() == "operation cancelled"
                    {
                        "cancelled".to_string()
                    } else {
                        "error".to_string()
                    };
                    job.stage = job.status.clone();
                    job.error = error.to_string();
                    job.message = error.to_string();
                }
            }
            job.finished_at = Some(std::time::Instant::now());
        }
        Self::prune(&mut jobs);
    }

    /// Padanan `_submit`: balas `{job}` queued, kerja di worker FIFO.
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
        self.submit_ctx(kind, project_id, "", None, move |ctx| {
            work(&ctx.cancel, &|stage, frac, message| {
                ctx.progress(stage, frac, message)
            })
        })
    }

    /// `_submit` penuh: idle 409 bila project_id ada, antrian 429,
    /// source_url untuk dedupe import, cancel bersama (analyze-url).
    fn submit_ctx<F>(
        self: &Arc<Self>,
        kind: &str,
        project_id: Option<String>,
        source_url: &str,
        shared_cancel: Option<Arc<AtomicBool>>,
        work: F,
    ) -> std::result::Result<Value, Response>
    where
        F: FnOnce(&JobCtx) -> config::Result<Value> + Send + 'static,
    {
        if self.stopping.load(Ordering::Relaxed) {
            return Err(detail(
                StatusCode::SERVICE_UNAVAILABLE,
                "worker is shutting down",
            ));
        }
        self.ensure_workers();
        let id = pipeline::random_hex(6);
        let cancel = shared_cancel.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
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
            source_url: source_url.to_string(),
            cancel,
            finished_at: None,
        };
        let public = {
            let mut jobs = self.lock();
            Self::prune(&mut jobs);
            if let Some(pid) = &project_id {
                if jobs.iter().any(|job| {
                    job.project_id.as_ref() == Some(pid)
                        && matches!(job.status.as_str(), "queued" | "running")
                }) {
                    return Err(detail(StatusCode::CONFLICT, "project has an active job"));
                }
            }
            let track_queue = kind == "track";
            let queued = jobs
                .iter()
                .filter(|job| job.status == "queued" && (job.kind == "track") == track_queue)
                .count();
            if queued >= 100 {
                return Err(detail(StatusCode::TOO_MANY_REQUESTS, "job queue is full"));
            }
            let public = job.public();
            jobs.push(job);
            public
        };
        let queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        let Some((main_tx, track_tx)) = queues.as_ref() else {
            return Err(detail(
                StatusCode::SERVICE_UNAVAILABLE,
                "worker is shutting down",
            ));
        };
        let sender = if kind == "track" { track_tx } else { main_tx };
        if sender.try_send((id.clone(), Box::new(work))).is_err() {
            let mut jobs = self.lock();
            jobs.retain(|job| job.id != id);
            return Err(detail(StatusCode::TOO_MANY_REQUESTS, "job queue is full"));
        }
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
// (komentar wave lama)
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
            // Asli: detail stderr ffmpeg mentah tanpa prefix path binary.
            let raw = error.to_string();
            let message = raw
                .split_once(" failed: ")
                .map_or(raw.as_str(), |(_, rest)| rest)
                .to_string();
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
            // Asli: detail stderr ffmpeg mentah tanpa prefix path binary.
            let raw = error.to_string();
            let message = raw
                .split_once(" failed: ")
                .map_or(raw.as_str(), |(_, rest)| rest)
                .to_string();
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

/// Validasi AnalyzeInput web.py (error-path sama; eksekusi pipeline
/// wave 7).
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

// ---------------------------------------------------------------- Wave 7
// Pipeline + web sisa (ROUTES.md 32/34/40-42/44/46-49/51-53/61-69/
// 81-82/87-92/94 + import 32-34 + updater/dialog/reveal wave 8).

fn post_settings(map: &Map<String, Value>) -> std::result::Result<Map<String, Value>, Response> {
    let mut values = Map::new();
    if let Some(raw) = map.get("post_tags").filter(|v| !v.is_null()) {
        let text = match raw {
            Value::String(text) => text.clone(),
            Value::Array(items) => {
                let mut parts = Vec::new();
                for item in items {
                    match item.as_str() {
                        Some(part) => parts.push(part.to_string()),
                        None => {
                            return Err(validation_error(
                                "post_tags",
                                "Input should be a valid string",
                                "string_type",
                            ))
                        }
                    }
                }
                parts.join(" ")
            }
            _ => {
                return Err(validation_error(
                    "post_tags",
                    "Input should be a valid string",
                    "string_type",
                ))
            }
        };
        match posts::parse_tags(&text) {
            Ok(tags) => {
                values.insert("post_tags".to_string(), json!(tags));
            }
            Err(error) => return Err(bad_request(&error.to_string())),
        }
    }
    if let Some(raw) = map.get("post_source").filter(|v| !v.is_null()) {
        let parsed = match raw {
            Value::String(text) => posts::parse_sources(posts::SourceInput::Text(text)),
            Value::Array(items) => {
                let lines: Vec<String> = items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect();
                if lines.len() != items.len() {
                    return Err(validation_error(
                        "post_source",
                        "Input should be a valid string",
                        "string_type",
                    ));
                }
                posts::parse_sources(posts::SourceInput::List(&lines))
            }
            _ => {
                return Err(validation_error(
                    "post_source",
                    "Input should be a valid string",
                    "string_type",
                ))
            }
        };
        match parsed {
            Ok(sources) => {
                values.insert("post_source".to_string(), json!(sources));
            }
            Err(error) => return Err(bad_request(&error.to_string())),
        }
    }
    let tags: Vec<String> = values
        .get("post_tags")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let sources: Vec<String> = values
        .get("post_source")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if let Err(error) = posts::compose_description("", &tags, posts::SourceInput::List(&sources)) {
        return Err(bad_request(&error.to_string()));
    }
    Ok(values)
}

fn inside_project(
    state: &AppState,
    pid: &str,
    name: &str,
) -> std::result::Result<PathBuf, Response> {
    valid_id(pid)?;
    let directory = project::project_dir(&state.storage, pid).map_err(error_response)?;
    let directory = config::resolve_path(&directory);
    let path = config::resolve_path(&directory.join(name));
    if !path.starts_with(&directory) {
        return Err(bad_request("path escapes project directory"));
    }
    Ok(path)
}

fn find_item<'a>(
    items: Option<&'a Vec<Value>>,
    key: &str,
) -> std::result::Result<&'a Value, Response> {
    valid_id(key)?;
    items
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(key))
        })
        .ok_or_else(|| detail(StatusCode::NOT_FOUND, "item not found"))
}

// ------------------------------------------------------------ Import

async fn api_import_file(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let Some(path_text) = map.get("path").and_then(Value::as_str) else {
        return validation_error("path", "Field required", "missing");
    };
    let path = Path::new(path_text);
    if !path.is_absolute() || !path.is_file() {
        return bad_request("path must be an existing absolute file");
    }
    let storage = state.storage.clone();
    let resolved = config::resolve_path(path);
    let original = path_text.to_string();
    match tokio::task::spawn_blocking(move || {
        project::create(&storage, &resolved, &original, None, false)
    })
    .await
    {
        Ok(Ok(data)) => Json(data).into_response(),
        Ok(Err(error)) => error_response(error),
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("import failed: {error}"),
        ),
    }
}

/// Upload multipart streaming (tanpa dep multer): satu part file
/// `video`, ditulis stream ke temp imports, RAM terbatas buffer.
async fn api_upload(State(state): State<AppState>, request: Request) -> Response {
    let boundary = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split("boundary=").nth(1))
        .map(|v| v.trim().trim_matches('"').to_string());
    let Some(boundary) = boundary.filter(|b| !b.is_empty() && b.len() <= 200) else {
        return validation_error("video", "Field required", "missing");
    };
    let directory = match state.storage.temp_subdir("imports") {
        Ok(dir) => dir.join(pipeline::random_hex(16)),
        Err(error) => return error_response(error),
    };
    if let Err(error) = std::fs::create_dir_all(&directory) {
        return error_response(Error::io(&directory, &error));
    }
    let outcome = upload_stream(&directory, &boundary, request).await;
    let response = match outcome {
        Ok((path, filename)) => {
            if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == 0 {
                bad_request("empty upload")
            } else {
                let storage = state.storage.clone();
                match tokio::task::spawn_blocking(move || {
                    project::create(&storage, &path, &filename, None, true)
                })
                .await
                {
                    Ok(Ok(data)) => Json(data).into_response(),
                    Ok(Err(error)) => error_response(error),
                    Err(error) => detail(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("upload failed: {error}"),
                    ),
                }
            }
        }
        Err(response) => response,
    };
    let _ = std::fs::remove_dir_all(&directory);
    response
}

async fn upload_stream(
    directory: &Path,
    boundary: &str,
    request: Request,
) -> std::result::Result<(PathBuf, String), Response> {
    use axum::body::HttpBody as _;
    use std::io::Write as _;
    let mut body = request.into_body();
    let delimiter = format!("\r\n--{boundary}").into_bytes();
    let mut buffer: Vec<u8> = Vec::new();
    let mut header_done = false;
    let mut filename = "source.mp4".to_string();
    let mut out: Option<std::fs::File> = None;
    let mut out_path = directory.join("source.mp4");
    loop {
        let frame = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await;
        let chunk: Vec<u8> = match frame {
            None => Vec::new(),
            Some(Ok(frame)) => match frame.into_data() {
                Ok(data) => data.to_vec(),
                Err(_) => Vec::new(),
            },
            Some(Err(error)) => {
                return Err(detail(
                    StatusCode::BAD_REQUEST,
                    &format!("upload stream failed: {error}"),
                ))
            }
        };
        let last = chunk.is_empty();
        buffer.extend_from_slice(&chunk);
        if !header_done {
            let Some(pos) = find_subslice(&buffer, b"\r\n\r\n") else {
                if buffer.len() > 64 * 1024 || last {
                    return Err(validation_error("video", "Field required", "missing"));
                }
                continue;
            };
            let head = String::from_utf8_lossy(&buffer[..pos]).into_owned();
            if let Some(name) = head
                .split("filename=")
                .nth(1)
                .map(|rest| rest.trim_start_matches('"'))
                .and_then(|rest| rest.split('"').next())
                .filter(|name| !name.is_empty())
            {
                filename = name.to_string();
            }
            let suffix = Path::new(&filename)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .filter(|s| {
                    s.len() >= 2
                        && s.len() <= 11
                        && s[1..].chars().all(|c| c.is_ascii_alphanumeric())
                })
                .unwrap_or_else(|| ".mp4".to_string());
            out_path = directory.join(format!("source{suffix}"));
            out = Some(
                std::fs::File::create(&out_path)
                    .map_err(|e| error_response(Error::io(&out_path, &e)))?,
            );
            buffer.drain(..pos + 4);
            header_done = true;
        }
        // Tulis semua kecuali ekor yang mungkin awal delimiter.
        if let Some(pos) = find_subslice(&buffer, &delimiter) {
            if let Some(file) = out.as_mut() {
                file.write_all(&buffer[..pos])
                    .map_err(|e| error_response(Error::io(&out_path, &e)))?;
                file.sync_all()
                    .map_err(|e| error_response(Error::io(&out_path, &e)))?;
            }
            return Ok((out_path, filename));
        }
        let keep = delimiter.len() + 2;
        if buffer.len() > keep {
            let write_len = buffer.len() - keep;
            if let Some(file) = out.as_mut() {
                file.write_all(&buffer[..write_len])
                    .map_err(|e| error_response(Error::io(&out_path, &e)))?;
            }
            buffer.drain(..write_len);
        }
        if last {
            return Err(bad_request("empty upload"));
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn valid_http_url(url: &str) -> bool {
    (url.starts_with("http://") || url.starts_with("https://"))
        && hostname_of(url).is_some_and(|host| !host.is_empty())
}

/// Padanan `_import_url`: dedupe job aktif + project lama, else job.
fn import_url(state: &AppState, url: &str, cookies: Option<&str>) -> Response {
    if !valid_http_url(url) {
        return bad_request("URL must use http or https");
    }
    if let Some(cookies) = cookies.filter(|c| !c.is_empty()) {
        if !Path::new(cookies).is_file() {
            return bad_request("cookies file not found");
        }
    }
    if let Some(job) = state.jobs.find_active_import(url) {
        return Json(json!({"job": job})).into_response();
    }
    for data in project::list_all(&state.storage) {
        if data.pointer("/source/original").and_then(Value::as_str) == Some(url)
            && data
                .pointer("/source/path")
                .and_then(Value::as_str)
                .is_some_and(|path| Path::new(path).is_file())
        {
            return Json(json!({"project_id": data["id"]})).into_response();
        }
    }
    let storage = state.storage.clone();
    let url_owned = url.to_string();
    let cookies_owned = cookies.map(str::to_string);
    match state
        .jobs
        .submit_ctx("import", None, url, None, move |ctx| {
            let directory = storage.temp_subdir("imports")?.join(ctx.id.clone());
            let outcome = (|| -> config::Result<Value> {
                let path = fetch::download(
                    &url_owned,
                    &directory,
                    cookies_owned.as_deref().map(Path::new),
                    Some(&|event: Value| {
                        ctx.progress(
                            event
                                .get("stage")
                                .and_then(Value::as_str)
                                .unwrap_or("download"),
                            event.get("progress").and_then(Value::as_f64).unwrap_or(0.0),
                            event.get("message").and_then(Value::as_str).unwrap_or(""),
                        );
                    }),
                    Some(&ctx.cancel),
                )?;
                pipeline::check_cancel(Some(&ctx.cancel))?;
                let result = project::create(&storage, &path, &url_owned, None, true)?;
                if let Some(pid) = result.get("id").and_then(Value::as_str) {
                    ctx.set_project_id(pid);
                }
                Ok(json!({}))
            })();
            let _ = std::fs::remove_dir_all(&directory);
            outcome
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

async fn api_import_url(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let Some(url) = map.get("url").and_then(Value::as_str) else {
        return validation_error("url", "Field required", "missing");
    };
    import_url(&state, url, map.get("cookies").and_then(Value::as_str))
}

// ------------------------------------------------------------ Branding/media

async fn api_put_project_branding(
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
    let data = Value::Object(map);
    if let Err(error) = config::validate_branding(
        &data,
        Some(&config::load_branding(state.storage.config_dir())),
    ) {
        return bad_request(&error.to_string());
    }
    let stored = data.clone();
    match project::update(&state.storage, &pid, move |p| {
        p["branding"] = stored;
        Ok(())
    }) {
        Ok(_) => Json(json!({
            "override": data,
            "effective": config::effective_branding(state.storage.config_dir(), Some(&data)),
        }))
        .into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_branding_media(
    State(state): State<AppState>,
    UrlPath(kind): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let branding = match query.get("pid") {
        Some(pid) => match load_project(&state, pid) {
            Ok(data) => {
                config::effective_branding(state.storage.config_dir(), data.get("branding"))
            }
            Err(response) => return response,
        },
        None => config::load_branding(state.storage.config_dir()),
    };
    let (section, label) = if kind == "watermark" {
        ("watermark", "watermark not found")
    } else {
        ("bottom_banner", "bottom_banner not found")
    };
    let item = branding.get(section).cloned().unwrap_or_else(|| json!({}));
    let configured = item.get("path").and_then(Value::as_str).unwrap_or("");
    let path = Path::new(configured);
    let suffix = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    let suffix_ok = if kind == "watermark" {
        matches!(suffix.as_str(), ".png" | ".jpg" | ".jpeg" | ".webp")
    } else {
        suffix == ".png"
    };
    if item.get("enabled").and_then(Value::as_bool) != Some(true)
        || configured.is_empty()
        || !suffix_ok
        || !path.is_file()
    {
        return detail(StatusCode::NOT_FOUND, label);
    }
    serve_media_file(path, &headers, None, true)
}

async fn api_posts_apply(State(state): State<AppState>, UrlPath(pid): UrlPath<String>) -> Response {
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    match project::update(&state.storage, &pid, |p| {
        let tags: Vec<String> = p
            .get("post_tags")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let sources: Vec<String> = match p.get("post_source") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect(),
            Some(Value::String(text)) if !text.is_empty() => vec![text.clone()],
            _ => Vec::new(),
        };
        if let Some(clips) = p.get_mut("clips").and_then(Value::as_array_mut) {
            for clip in clips.iter_mut() {
                let body = posts::strip_footer(
                    clip.get("description")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                );
                clip["description"] = json!(posts::compose_description(
                    &body,
                    &tags,
                    posts::SourceInput::List(&sources),
                )?);
            }
        }
        Ok(())
    }) {
        Ok(updated) => Json(updated).into_response(),
        Err(error) => error_response(error),
    }
}

// ------------------------------------------------------------ Analyze

struct AnalyzeBody {
    post: Map<String, Value>,
    options: Map<String, Value>,
}

fn analyze_body(map: &Map<String, Value>) -> std::result::Result<AnalyzeBody, Response> {
    validate_analyze_body(map, false)?;
    let post = post_settings(map)?;
    validate_analyze_body(map, true)?;
    let mut options = Map::new();
    options.insert(
        "direction".to_string(),
        map.get("direction").cloned().unwrap_or_else(|| json!("")),
    );
    options.insert(
        "count".to_string(),
        map.get("count").cloned().unwrap_or_else(|| json!(3)),
    );
    options.insert(
        "min_seconds".to_string(),
        map.get("min_seconds").cloned().unwrap_or_else(|| json!(20)),
    );
    options.insert(
        "max_seconds".to_string(),
        map.get("max_seconds").cloned().unwrap_or_else(|| json!(60)),
    );
    options.insert(
        "title_language".to_string(),
        map.get("title_language")
            .cloned()
            .unwrap_or_else(|| json!("")),
    );
    Ok(AnalyzeBody { post, options })
}

fn apply_analyze_options(
    storage: &Storage,
    pid: &str,
    post: &Map<String, Value>,
    options: &Map<String, Value>,
) -> config::Result<Value> {
    let post = post.clone();
    let options = options.clone();
    project::update(storage, pid, move |p| {
        for (key, value) in &post {
            p[key] = value.clone();
        }
        if p.get("options").is_none_or(|o| !o.is_object()) {
            p["options"] = json!({});
        }
        for (key, value) in &options {
            p["options"][key] = value.clone();
        }
        Ok(())
    })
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
    let parsed = match analyze_body(&map) {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };
    if let Err(response) = state.jobs.idle(&pid) {
        return response;
    }
    if let Err(error) = apply_analyze_options(&state.storage, &pid, &parsed.post, &parsed.options) {
        return error_response(error);
    }
    let storage = state.storage.clone();
    let pid_job = pid.clone();
    match state
        .jobs
        .submit_ctx("analyze", Some(pid), "", None, move |ctx| {
            let settings = config::load_settings_at(storage.config_dir(), None, None, None, None);
            let result = pipeline::analyze(
                &storage,
                &pid_job,
                &settings,
                &ctx.emit(),
                Some(&ctx.cancel),
                false,
            )?;
            let count = result
                .get("clips")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            Ok(json!({"count": count}))
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

async fn api_project_url_analyze(State(state): State<AppState>, body: Bytes) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let Some(url) = map.get("url").and_then(Value::as_str).map(str::to_string) else {
        return validation_error("url", "Field required", "missing");
    };
    if let Err(response) = validate_analyze_body(&map, false) {
        return response;
    }
    let parsed = match analyze_body(&map) {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };
    // SRTInput opsional divalidasi bentuknya di sini, isi di job.
    let transcript_input = map.get("transcript").cloned().filter(|v| !v.is_null());
    if let Some(input) = &transcript_input {
        if let Err(response) = validate_srt_input(input) {
            return response;
        }
    }
    let imported = import_url(&state, &url, map.get("cookies").and_then(Value::as_str));
    if imported.status() != StatusCode::OK {
        return imported;
    }
    // Baca ulang hasil import dari registry/project list (tanpa body).
    let (dependency_id, existing_pid) = if let Some(job) = state.jobs.find_active_import(&url) {
        (
            job.get("id").and_then(Value::as_str).map(str::to_string),
            None,
        )
    } else {
        let pid = project::list_all(&state.storage)
            .into_iter()
            .find(|data| {
                data.pointer("/source/original").and_then(Value::as_str) == Some(url.as_str())
            })
            .and_then(|data| data.get("id").and_then(Value::as_str).map(str::to_string));
        (None, pid)
    };
    let shared_cancel = dependency_id
        .as_deref()
        .and_then(|jid| state.jobs.cancel_of(jid));
    // Dedupe analyze yang berbagi cancel import (pola asli).
    if let Some(cancel) = &shared_cancel {
        let jobs = state.jobs.list(true);
        for job in jobs {
            if job.get("kind").and_then(Value::as_str) == Some("analyze") {
                if let Some(jid) = job.get("id").and_then(Value::as_str) {
                    if state
                        .jobs
                        .cancel_of(jid)
                        .is_some_and(|other| Arc::ptr_eq(&other, cancel))
                    {
                        return Json(json!({"job": job})).into_response();
                    }
                }
            }
        }
    }
    let storage = state.storage.clone();
    let dependency = dependency_id.clone();
    let result = state.jobs.submit_ctx(
        "analyze",
        existing_pid.clone(),
        "",
        shared_cancel,
        move |ctx| {
            pipeline::check_cancel(Some(&ctx.cancel))?;
            let pid = if let Some(dependency_id) = &dependency {
                // Worker FIFO: import selesai sebelum analyze jalan.
                let job = ctx.registry.get(dependency_id).unwrap_or_else(|| json!({}));
                if job.get("status").and_then(Value::as_str) != Some("done") {
                    let error = job
                        .get("error")
                        .and_then(Value::as_str)
                        .filter(|e| !e.is_empty())
                        .unwrap_or("Import did not finish");
                    return Err(Error::Runtime(error.to_string()));
                }
                job.get("project_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| Error::Runtime("Import did not finish".to_string()))?
            } else {
                existing_pid
                    .clone()
                    .ok_or_else(|| Error::Runtime("Import did not finish".to_string()))?
            };
            ctx.set_project_id(&pid);
            if let Some(input) = &transcript_input {
                let data = project::load(&storage, &pid)?;
                save_srt(&storage, &data, input)?;
            }
            apply_analyze_options(&storage, &pid, &parsed.post, &parsed.options)?;
            let settings = config::load_settings_at(storage.config_dir(), None, None, None, None);
            let result = pipeline::analyze(
                &storage,
                &pid,
                &settings,
                &ctx.emit(),
                Some(&ctx.cancel),
                false,
            )?;
            let count = result
                .get("clips")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            Ok(json!({"count": count}))
        },
    );
    match result {
        Ok(mut value) => {
            if dependency_id.is_some() {
                if let Some(jid) = value
                    .pointer("/job/id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                {
                    // Pesan tunggu import sama asli.
                    let jobs = state.jobs.list(false);
                    if let Some(job) = jobs
                        .iter()
                        .find(|job| job.get("id").and_then(Value::as_str) == Some(jid.as_str()))
                    {
                        let mut job = job.clone();
                        if job.get("status").and_then(Value::as_str) == Some("queued") {
                            job["message"] = json!("Downloading... waiting for import");
                        }
                        value = json!({"job": job});
                    }
                }
            }
            Json(value).into_response()
        }
        Err(response) => response,
    }
}

// ------------------------------------------------------------ Clips CRUD

fn clip_times(clip: &Value, project_data: &Value) -> std::result::Result<(), Response> {
    let start = clip.get("start").and_then(Value::as_f64);
    let end = clip.get("end").and_then(Value::as_f64);
    let (Some(start), Some(end)) = (start, end) else {
        return Err(bad_request("invalid clip times"));
    };
    if !start.is_finite() || !end.is_finite() || !(0.0 <= start && start < end) {
        return Err(bad_request("invalid clip times"));
    }
    let duration = project_data
        .pointer("/source/duration")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if duration != 0.0 && end > duration {
        return Err(bad_request("clip ends after source"));
    }
    Ok(())
}

async fn api_add_clip(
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
    let start = map.get("start").and_then(Value::as_f64);
    let end = map.get("end").and_then(Value::as_f64);
    if start.is_none_or(|v| !v.is_finite() || v < 0.0) {
        return validation_error(
            "start",
            "Input should be greater than or equal to 0",
            "range",
        );
    }
    if end.is_none_or(|v| !v.is_finite() || v <= 0.0) {
        return validation_error("end", "Input should be greater than 0", "range");
    }
    let title = map
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Untitled");
    if title.chars().count() > 200 {
        return validation_error(
            "title",
            "String should have at most 200 characters",
            "string_too_long",
        );
    }
    let clip = json!({
        "start": map["start"], "end": map["end"], "title": title,
        "id": pipeline::random_hex(6), "reason": "Manual clip", "score": 0,
        "hook": "", "description": "", "selected": true,
        "crop": config::default_clip_crop(), "style": null,
    });
    let stored = clip.clone();
    match project::update(&state.storage, &pid, move |p| {
        clip_times(&stored, p).map_err(|_| Error::value("invalid clip times"))?;
        if p.get("clips").is_none_or(|c| !c.is_array()) {
            p["clips"] = json!([]);
        }
        p["clips"].as_array_mut().unwrap().push(stored.clone());
        Ok(())
    }) {
        Ok(_) => Json(clip).into_response(),
        Err(error) => {
            // _times asli: pesan spesifik dipertahankan bila bisa.
            // Asli: detail stderr ffmpeg mentah tanpa prefix path binary.
            let raw = error.to_string();
            let message = raw
                .split_once(" failed: ")
                .map_or(raw.as_str(), |(_, rest)| rest)
                .to_string();
            if message.contains("invalid clip times") {
                if let Ok(data) = load_project(&state, &pid) {
                    if let Err(response) = clip_times(&clip, &data) {
                        return response;
                    }
                }
            }
            error_response(error)
        }
    }
}

async fn api_patch_clip(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let project_data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    if let Err(response) = valid_id(&cid) {
        return response;
    }
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    // Validasi pydantic ClipPatch seperlunya (tipe + batas).
    for (field, max_len) in [("hook", 120usize), ("description", 2200), ("title", 200)] {
        if let Some(value) = map.get(field).filter(|v| !v.is_null()) {
            match value.as_str() {
                Some(text) if text.chars().count() <= max_len => {}
                Some(_) => {
                    return validation_error(
                        field,
                        &format!("String should have at most {max_len} characters"),
                        "string_too_long",
                    )
                }
                None => {
                    return validation_error(field, "Input should be a valid string", "string_type")
                }
            }
        }
    }
    if let Some(value) = map.get("start").filter(|v| !v.is_null()) {
        if value.as_f64().is_none_or(|v| !v.is_finite() || v < 0.0) {
            return validation_error(
                "start",
                "Input should be greater than or equal to 0",
                "range",
            );
        }
    }
    if let Some(value) = map.get("end").filter(|v| !v.is_null()) {
        if value.as_f64().is_none_or(|v| !v.is_finite() || v <= 0.0) {
            return validation_error("end", "Input should be greater than 0", "range");
        }
    }
    if let Some(value) = map.get("selected").filter(|v| !v.is_null()) {
        if !value.is_boolean() {
            return validation_error("selected", "Input should be a valid boolean", "bool_type");
        }
    }
    for (field, max_len) in [
        ("cuts", 50usize),
        ("splits", 500),
        ("volume_keys", 200),
        ("overlays", 30),
    ] {
        if let Some(value) = map.get(field).filter(|v| !v.is_null()) {
            match value.as_array() {
                Some(items) if items.len() <= max_len => {}
                Some(_) => {
                    return validation_error(field, "List should have at most items", "too_long")
                }
                None => {
                    return validation_error(field, "Input should be a valid list", "list_type")
                }
            }
        }
    }
    if let Some(splits) = map.get("splits").and_then(Value::as_array) {
        let points: Vec<f64> = splits.iter().filter_map(Value::as_f64).collect();
        if points.len() != splits.len()
            || points.iter().any(|t| !t.is_finite() || *t < 0.0)
            || points.windows(2).any(|pair| pair[1] - pair[0] < 0.1 - 1e-9)
        {
            return validation_error(
                "splits",
                "splits need sorted finite source seconds, at least 0.1s apart",
                "value_error",
            );
        }
    }
    let delete_timeline = map.get("timeline").is_some_and(Value::is_null);
    let mut data = Map::new();
    for (key, value) in &map {
        if !value.is_null() {
            data.insert(key.clone(), value.clone());
        }
    }
    if let Some(volume_keys) = data.get("volume_keys").cloned() {
        match reframe::volume_keys_settings(Some(&volume_keys)) {
            Ok(normalized) => {
                data.insert("volume_keys".to_string(), normalized);
            }
            Err(error) => {
                return validation_error("volume_keys", &error.to_string(), "value_error")
            }
        }
    }
    // Crop validasi + normalisasi sama patch_clip asli.
    if let Some(crop_value) = data.get("crop").cloned() {
        let Some(mut crop) = crop_value.as_object().cloned() else {
            return validation_error("crop", "Input should be a valid dictionary", "dict_type");
        };
        if let Some(template) = crop.get("template").filter(|v| !v.is_null()) {
            let Some(tid) = template.as_str() else {
                return bad_request("unknown layout template");
            };
            if let Err(error) = config::resolve_layout_template(tid) {
                return error_response(error);
            }
        }
        let mode = crop
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mode = mode.as_str();
        if !matches!(
            mode,
            "blur" | "center" | "face" | "manual" | "split" | "free" | "layout" | "transform"
        ) {
            return bad_request("invalid crop mode");
        }
        let checks: [(&str, &str, SettingsCheck); 4] = [
            (
                "transform",
                "transform needs an object",
                reframe::transform_settings,
            ),
            ("layout", "layout needs an object", reframe::layout_settings),
            (
                "split",
                "split settings need an object",
                reframe::split_settings,
            ),
            ("rect", "crop rectangle needs an object", reframe::crop_rect),
        ];
        for (key, message, validator) in checks {
            let mode_match = (key == "rect" && mode == "free") || mode == key;
            if crop.contains_key(key) || mode_match {
                if crop.get(key).is_some_and(Value::is_null) {
                    return bad_request(message);
                }
                match validator(crop.get(key)) {
                    Ok(normalized) => {
                        crop.insert(key.to_string(), normalized);
                    }
                    Err(error) => return bad_request(&error.to_string()),
                }
            }
        }
        match face::crop_keyframes(crop.get("keyframes")) {
            Ok(keys) => {
                crop.insert("keyframes".to_string(), json!(keys));
            }
            Err(error) => return bad_request(&error.to_string()),
        }
        if let Some(motion) = crop.get("motion").cloned() {
            let Some(motion_map) = motion.as_object() else {
                return bad_request("unknown crop motion mode");
            };
            if motion_map
                .keys()
                .any(|k| !matches!(k.as_str(), "manual" | "face" | "center" | "blur"))
            {
                return bad_request("unknown crop motion mode");
            }
            let mut normalized = Map::new();
            for (motion_mode, keys) in motion_map {
                match face::crop_keyframes(Some(keys)) {
                    Ok(keys) => {
                        normalized.insert(motion_mode.clone(), json!(keys));
                    }
                    Err(error) => return bad_request(&error.to_string()),
                }
            }
            if matches!(mode, "manual" | "face" | "center" | "blur") {
                normalized.insert(
                    mode.to_string(),
                    crop.get("keyframes").cloned().unwrap_or_else(|| json!([])),
                );
            }
            crop.insert("motion".to_string(), Value::Object(normalized));
        }
        for (key, low, high, default) in [("zoom", 1.0, 4.0, 1.0), ("y", 0.0, 1.0, 0.5)] {
            let value = crop.get(key).cloned().unwrap_or_else(|| json!(default));
            match value.as_f64() {
                Some(v) if v.is_finite() && (low..=high).contains(&v) => {
                    crop.insert(key.to_string(), value);
                }
                _ => return bad_request(&format!("crop {key} needs {low}..{high}")),
            }
        }
        let kept: Map<String, Value> = crop
            .into_iter()
            .filter(|(key, _)| {
                matches!(
                    key.as_str(),
                    "mode"
                        | "keyframes"
                        | "motion"
                        | "zoom"
                        | "y"
                        | "split"
                        | "rect"
                        | "layout"
                        | "transform"
                        | "template"
                )
            })
            .collect();
        data.insert("crop".to_string(), Value::Object(kept));
    }
    if let Some(words) = data.get("words").cloned() {
        let Some(words_map) = words.as_object() else {
            return validation_error("words", "Input should be a valid dictionary", "dict_type");
        };
        let mut normalized = Map::new();
        for (lang, items) in words_map {
            let Some(items) = items.as_array() else {
                return bad_request("invalid word list");
            };
            if !lang_valid(lang) || items.len() > 5000 {
                return bad_request("invalid word list");
            }
            let mut list: Vec<Value> = Vec::new();
            for item in items {
                let text = item.get("w").and_then(Value::as_str).unwrap_or("");
                let s = item.get("s").and_then(Value::as_f64);
                let e = item.get("e").and_then(Value::as_f64);
                let i = item.get("i").and_then(Value::as_i64);
                if text.is_empty()
                    || text.chars().count() > 80
                    || s.is_none_or(|v| !v.is_finite() || v < 0.0)
                    || e.is_none_or(|v| !v.is_finite() || v <= 0.0)
                    || i.is_none_or(|v| !(0..=10_000_000).contains(&v))
                {
                    return validation_error("words", "invalid word", "value_error");
                }
                if text.trim().is_empty() || e.unwrap() <= s.unwrap() {
                    return bad_request("each word needs text and end after start");
                }
                list.push(json!({"w": text, "s": item["s"], "e": item["e"], "i": item["i"]}));
            }
            list.sort_by(|a, b| {
                a["s"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .partial_cmp(&b["s"].as_f64().unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            normalized.insert(lang.clone(), Value::Array(list));
        }
        data.insert("words".to_string(), Value::Object(normalized));
    }
    for key in ["words_covered", "words_deleted"] {
        if let Some(value) = data.get(key).cloned() {
            let Some(map_value) = value.as_object() else {
                return bad_request("invalid word coverage or deletion intervals");
            };
            for (lang, intervals_value) in map_value {
                let intervals: Vec<Value> = if key == "words_covered" {
                    vec![intervals_value.clone()]
                } else {
                    intervals_value.as_array().cloned().unwrap_or_default()
                };
                let invalid = !lang_valid(lang)
                    || intervals.len() > 5000
                    || intervals.iter().any(|pair| {
                        let Some(pair) = pair.as_array() else {
                            return true;
                        };
                        pair.len() != 2
                            || pair
                                .iter()
                                .any(|v| v.as_f64().is_none_or(|n| !n.is_finite() || n < 0.0))
                            || pair[1].as_f64().unwrap_or(0.0) <= pair[0].as_f64().unwrap_or(0.0)
                    });
                if invalid {
                    return bad_request("invalid word coverage or deletion intervals");
                }
            }
        }
    }
    let fill_active = state.jobs.list(true).iter().any(|job| {
        job.get("project_id").and_then(Value::as_str) == Some(pid.as_str())
            && job.get("kind").and_then(Value::as_str) == Some("fill-subtitles")
    });
    let cid_owned = cid.clone();
    let result = project::update(&state.storage, &pid, move |p| {
        let index = p
            .get("clips")
            .and_then(Value::as_array)
            .and_then(|clips| {
                clips
                    .iter()
                    .position(|c| c.get("id").and_then(Value::as_str) == Some(cid_owned.as_str()))
            })
            .ok_or_else(|| Error::value("item not found"))?;
        if fill_active
            && data.keys().any(|k| {
                matches!(
                    k.as_str(),
                    "words" | "words_covered" | "words_deleted" | "style"
                )
            })
        {
            return Err(Error::value("Wait for subtitle filling to finish."));
        }
        let clip = p["clips"][index].clone();
        if data.contains_key("words") && !data.contains_key("words_covered") {
            let mut covered = Map::new();
            if let Some(words_map) = data.get("words").and_then(Value::as_object) {
                for lang in words_map.keys() {
                    covered.insert(
                        lang.clone(),
                        clip.get("words_covered")
                            .and_then(|w| w.get(lang))
                            .cloned()
                            .unwrap_or_else(|| {
                                json!([
                                    clip.get("start").cloned().unwrap_or(json!(0)),
                                    clip.get("end").cloned().unwrap_or(json!(0))
                                ])
                            }),
                    );
                }
            }
            data.insert("words_covered".to_string(), Value::Object(covered));
        } else if data.contains_key("start") || data.contains_key("end") {
            let mut covered = Map::new();
            if let Some(words_map) = clip.get("words").and_then(Value::as_object) {
                for lang in words_map.keys() {
                    covered.insert(
                        lang.clone(),
                        clip.get("words_covered")
                            .and_then(|w| w.get(lang))
                            .cloned()
                            .unwrap_or_else(|| {
                                json!([
                                    clip.get("start").cloned().unwrap_or(json!(0)),
                                    clip.get("end").cloned().unwrap_or(json!(0))
                                ])
                            }),
                    );
                }
            }
            data.entry("words_covered".to_string())
                .or_insert(Value::Object(covered));
        }
        let mut updated = clip.clone();
        for (key, value) in &data {
            updated[key] = value.clone();
        }
        if delete_timeline {
            if let Some(map) = updated.as_object_mut() {
                map.remove("timeline");
            }
        }
        if data.contains_key("style") {
            let mut merged = p.get("style").cloned().unwrap_or_else(|| json!({}));
            if let (Some(merged_map), Some(style_map)) = (
                merged.as_object_mut(),
                updated.get("style").and_then(Value::as_object),
            ) {
                for (key, value) in style_map {
                    merged_map.insert(key.clone(), value.clone());
                }
            }
            captions::normalize_style(Some(&merged))?;
        }
        clip_times(&updated, p).map_err(|_| Error::value("invalid clip times"))?;
        if updated.get("timeline").is_some_and(|t| !t.is_null()) {
            if updated
                .get("cuts")
                .is_some_and(|c| c.as_array().is_some_and(|items| !items.is_empty()))
                || updated
                    .get("splits")
                    .is_some_and(|s| s.as_array().is_some_and(|items| !items.is_empty()))
            {
                return Err(Error::value("timeline replaces cuts and splits"));
            }
            let normalized =
                timeline::settings(&updated["timeline"], &updated["start"], &updated["end"])?;
            data.insert("timeline".to_string(), normalized.clone());
            updated["timeline"] = normalized;
        }
        if updated
            .get("overlays")
            .is_some_and(|o| o.as_array().is_some_and(|items| !items.is_empty()))
        {
            let kept = timeline::length(&updated, 30.0)?.as_f64().unwrap_or(0.0);
            let normalized = reframe::overlay_settings(updated.get("overlays"), kept, true)?;
            data.insert("overlays".to_string(), normalized);
        }
        if updated.get("timeline").is_some_and(|t| !t.is_null()) {
            let overlays = data
                .get("overlays")
                .cloned()
                .or_else(|| updated.get("overlays").cloned())
                .unwrap_or_else(|| json!([]));
            timeline::layer_order(&updated["timeline"], &overlays)?;
        }
        if updated
            .get("cuts")
            .is_some_and(|c| c.as_array().is_some_and(|items| !items.is_empty()))
        {
            let cuts = captions::validate_cuts(
                updated.get("cuts"),
                updated["start"].as_f64().unwrap_or(0.0),
                updated["end"].as_f64().unwrap_or(0.0),
            )?;
            data.insert(
                "cuts".to_string(),
                Value::Array(cuts.iter().map(|c| json!([c[0], c[1]])).collect()),
            );
        }
        if data.contains_key("splits")
            || data.contains_key("start")
            || data.contains_key("end")
            || data.contains_key("cuts")
        {
            let start = updated["start"].as_f64().unwrap_or(0.0);
            let end = updated["end"].as_f64().unwrap_or(0.0);
            let points: Vec<f64> = updated
                .get("splits")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            let cuts: Vec<(f64, f64)> = updated
                .get("cuts")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|pair| {
                            let pair = pair.as_array()?;
                            Some((pair.first()?.as_f64()?, pair.get(1)?.as_f64()?))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let valid: Vec<f64> = points
                .iter()
                .copied()
                .filter(|t| {
                    start + 0.1 - 1e-9 <= *t
                        && *t <= end - 0.1 + 1e-9
                        && !cuts.iter().any(|(a, b)| a < t && t < b)
                })
                .collect();
            if data.contains_key("splits") && valid != points {
                return Err(Error::value(
                    "splits must stay inside kept clip ranges, 0.1s from clip edges",
                ));
            }
            data.insert("splits".to_string(), json!(valid));
        }
        let live = &mut p["clips"][index];
        for (key, value) in &data {
            live[key] = value.clone();
        }
        if delete_timeline {
            if let Some(map) = live.as_object_mut() {
                map.remove("timeline");
            }
        }
        if data.contains_key("hook") {
            let text = live
                .get("hook")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if text.trim().is_empty() {
                if let Some(map) = live.as_object_mut() {
                    map.remove("hook_score");
                }
            } else {
                live["hook_score"] = hook::score(&text);
            }
        }
        Ok(())
    });
    match result {
        Ok(updated) => match find_clip(&updated, &cid) {
            Ok(clip) => Json(clip.clone()).into_response(),
            Err(response) => response,
        },
        Err(Error::Value(message)) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Err(Error::Value(message)) if message == "Wait for subtitle filling to finish." => {
            detail(StatusCode::CONFLICT, &message)
        }
        Err(error) => {
            let _ = project_data;
            error_response(error)
        }
    }
}

async fn api_delete_clip(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    if let Err(response) = state.jobs.idle(&pid) {
        return response;
    }
    let cid_owned = cid.clone();
    let result = project::update(&state.storage, &pid, move |p| {
        let clips = p
            .get_mut("clips")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| Error::value("item not found"))?;
        let index = clips
            .iter()
            .position(|c| c.get("id").and_then(Value::as_str) == Some(cid_owned.as_str()))
            .ok_or_else(|| Error::value("item not found"))?;
        clips.remove(index);
        Ok(())
    });
    match result {
        Ok(_) => {
            project::remove_clip_media(&state.storage, &pid, &[cid]);
            Json(json!({"ok": true})).into_response()
        }
        Err(Error::Value(message)) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Err(error) => error_response(error),
    }
}

async fn api_duplicate_clip(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    if let Err(response) = valid_id(&cid) {
        return response;
    }
    let mut duplicated = json!({});
    let result = project::update(&state.storage, &pid, |p| {
        let clips = p
            .get_mut("clips")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| Error::value("item not found"))?;
        let index = clips
            .iter()
            .position(|c| c.get("id").and_then(Value::as_str) == Some(cid.as_str()))
            .ok_or_else(|| Error::value("item not found"))?;
        duplicated = clips[index].clone();
        if duplicated.get("hook").is_none() {
            duplicated["hook"] = json!("");
        }
        if duplicated.get("description").is_none() {
            duplicated["description"] = json!("");
        }
        let title: String = duplicated
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(193)
            .collect();
        duplicated["id"] = json!(pipeline::random_hex(6));
        duplicated["title"] = json!(format!("{title} (copy)"));
        clips.insert(index + 1, duplicated.clone());
        Ok(())
    });
    match result {
        Ok(_) => Json(duplicated).into_response(),
        Err(Error::Value(message)) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Err(error) => error_response(error),
    }
}

// ------------------------------------------------------------ Template

fn apply_templates(
    state: &AppState,
    pid: &str,
    ids: &[String],
    template_id: &str,
    detect_faces: bool,
    cancel: Option<&AtomicBool>,
    emit: Option<pipeline::Emit<'_>>,
) -> config::Result<Value> {
    let data = load_project(state, pid).map_err(|_| Error::NotFound)?;
    let source = data.get("source").cloned().unwrap_or_else(|| json!({}));
    let video = PathBuf::from(source.get("path").and_then(Value::as_str).unwrap_or(""));
    let width = source.get("width").and_then(Value::as_i64).unwrap_or(0);
    let height = source.get("height").and_then(Value::as_i64).unwrap_or(0);
    let mut patches: Vec<(String, Value)> = Vec::new();
    let mut snapshots: Vec<(String, Value, f64, f64)> = Vec::new();
    for (index, cid) in ids.iter().enumerate() {
        pipeline::check_cancel(cancel)?;
        let clip = data
            .get("clips")
            .and_then(Value::as_array)
            .and_then(|clips| {
                clips
                    .iter()
                    .find(|c| c.get("id").and_then(Value::as_str) == Some(cid.as_str()))
            })
            .cloned()
            .ok_or_else(|| Error::value("item not found"))?;
        snapshots.push((
            cid.clone(),
            clip.get("crop").cloned().unwrap_or(Value::Null),
            clip.get("start").and_then(Value::as_f64).unwrap_or(0.0),
            clip.get("end").and_then(Value::as_f64).unwrap_or(0.0),
        ));
        let mut crop = config::resolve_layout_template(template_id)?["crop"].clone();
        let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
        let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
        let mut faces: Vec<Value> = Vec::new();
        if detect_faces {
            let prefs = background::load_prefs(state.storage.config_dir());
            if let Ok(model_path) = background::resolve_face(&prefs, &state.storage.models_dir()) {
                match face::layout_faces(
                    &video,
                    width,
                    height,
                    start,
                    end,
                    &model_path,
                    std::time::Duration::from_secs(20),
                    cancel,
                ) {
                    Ok(found) => faces = found,
                    Err(error) if pipeline::check_cancel(cancel).is_err() => return Err(error),
                    Err(error) => eprintln!("template face fallback: {error}"),
                }
            }
        }
        if !faces.is_empty() {
            let mode = crop
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mode = mode.as_str();
            if mode == "layout" {
                let non_face = [
                    "gameplay", "broll", "mv", "cinema", "stage1", "stage2", "stage3", "p1", "p2",
                    "p3", "p4",
                ];
                let prefs = background::load_prefs(state.storage.config_dir());
                let model_path = background::resolve_face(&prefs, &state.storage.models_dir()).ok();
                if let Some(panes) = crop
                    .pointer_mut("/layout/panes")
                    .and_then(Value::as_array_mut)
                {
                    let mut face_index = 0usize;
                    for pane in panes.iter_mut() {
                        let label = pane.get("label").and_then(Value::as_str).unwrap_or("");
                        if non_face.contains(&label) || face_index >= faces.len() {
                            continue;
                        }
                        pane["src"] = faces[face_index].clone();
                        if let Some(model_path) = &model_path {
                            match face::track_box(
                                &video,
                                width,
                                height,
                                start,
                                end,
                                &faces[face_index],
                                model_path,
                                cancel,
                                std::time::Duration::from_secs(20),
                                None,
                                true,
                            ) {
                                Ok(keys) if !keys.is_empty() => {
                                    pane["track"] = json!({"keys": keys});
                                }
                                Ok(_) => {}
                                Err(error) if pipeline::check_cancel(cancel).is_err() => {
                                    return Err(error)
                                }
                                Err(error) => {
                                    eprintln!("template track fallback: {error}")
                                }
                            }
                        }
                        face_index += 1;
                    }
                }
            } else if mode == "split" {
                crop["split"]["a"] = faces[0].clone();
            }
        }
        if crop.get("mode").and_then(Value::as_str) == Some("face") {
            if detect_faces && !faces.is_empty() {
                let prefs = background::load_prefs(state.storage.config_dir());
                let tracked = background::resolve_face(&prefs, &state.storage.models_dir())
                    .and_then(|model_path| {
                        let info = media::VideoInfo {
                            path: video.clone(),
                            duration: source
                                .get("duration")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0),
                            width,
                            height,
                        };
                        face::track(&video, &info, start, end - start, &model_path, cancel)
                    });
                match tracked {
                    Ok(keys) if !keys.is_empty() => crop["keyframes"] = json!(keys),
                    Ok(_) => crop["keyframes"] = json!([[0, 0.5]]),
                    Err(error) if pipeline::check_cancel(cancel).is_err() => return Err(error),
                    Err(error) => {
                        eprintln!("template follow fallback: {error}");
                        crop["keyframes"] = json!([[0, 0.5]]);
                    }
                }
            } else if detect_faces {
                crop["keyframes"] = json!([[0, 0.5]]);
            }
        }
        if crop.get("mode").and_then(Value::as_str) == Some("layout") {
            crop["layout"] = reframe::layout_settings(crop.get("layout"))?;
        }
        patches.push((cid.clone(), crop));
        if let Some(emit) = emit {
            emit(
                "template",
                (index + 1) as f64 / ids.len().max(1) as f64,
                &format!("Template {}/{}", index + 1, ids.len()),
            );
        }
    }
    let result = project::update(&state.storage, pid, |current| {
        for (cid, crop_snapshot, start, end) in &snapshots {
            let clip = current
                .get("clips")
                .and_then(Value::as_array)
                .and_then(|clips| {
                    clips
                        .iter()
                        .find(|c| c.get("id").and_then(Value::as_str) == Some(cid.as_str()))
                })
                .ok_or_else(|| Error::value("item not found"))?;
            if clip.get("crop").cloned().unwrap_or(Value::Null) != *crop_snapshot
                || clip.get("start").and_then(Value::as_f64).unwrap_or(0.0) != *start
                || clip.get("end").and_then(Value::as_f64).unwrap_or(0.0) != *end
            {
                return Err(Error::value("clip changed while applying template"));
            }
        }
        pipeline::check_cancel(cancel)?;
        for (cid, crop) in &patches {
            if let Some(clip) = current
                .get_mut("clips")
                .and_then(Value::as_array_mut)
                .and_then(|clips| {
                    clips
                        .iter_mut()
                        .find(|c| c.get("id").and_then(Value::as_str) == Some(cid.as_str()))
                })
            {
                clip["crop"] = crop.clone();
            }
        }
        Ok(())
    })?;
    let branding = config::effective_branding(state.storage.config_dir(), result.get("branding"));
    let mut clips: Vec<Value> = Vec::new();
    for cid in ids {
        let mut clip = result
            .get("clips")
            .and_then(Value::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|c| c.get("id").and_then(Value::as_str) == Some(cid.as_str()))
            })
            .cloned()
            .ok_or_else(|| Error::value("item not found"))?;
        let mut style = result.get("style").cloned().unwrap_or_else(|| json!({}));
        if let (Some(style_map), Some(clip_style)) = (
            style.as_object_mut(),
            clip.get("style").and_then(Value::as_object),
        ) {
            for (key, value) in clip_style {
                style_map.insert(key.clone(), value.clone());
            }
        }
        clip["caption_anchor"] = config::caption_anchor(&clip, &style, &branding);
        clips.push(clip);
    }
    Ok(json!({"clips": clips, "clip_ids": ids, "template": template_id}))
}

fn template_body(
    body: &Bytes,
) -> std::result::Result<(String, bool, Option<Vec<String>>), Response> {
    let map = body_object(body)?;
    let Some(id) = map.get("id").and_then(Value::as_str) else {
        return Err(validation_error("id", "Field required", "missing"));
    };
    if id.is_empty() || id.chars().count() > 80 {
        return Err(validation_error(
            "id",
            "String should have 1 to 80 characters",
            "string_length",
        ));
    }
    let detect_faces = map
        .get("detect_faces")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let clip_ids = match map.get("clip_ids") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => {
            if items.len() > 1000 {
                return Err(validation_error(
                    "clip_ids",
                    "List should have at most 1000 items",
                    "too_long",
                ));
            }
            let mut ids = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(id) => ids.push(id.to_string()),
                    None => {
                        return Err(validation_error(
                            "clip_ids",
                            "Input should be a valid string",
                            "string_type",
                        ))
                    }
                }
            }
            Some(ids)
        }
        Some(_) => {
            return Err(validation_error(
                "clip_ids",
                "Input should be a valid list",
                "list_type",
            ))
        }
    };
    Ok((id.to_string(), detect_faces, clip_ids))
}

async fn api_clip_template(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let (template_id, detect_faces, _) = match template_body(&body) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if let Err(error) = config::resolve_layout_template(&template_id) {
        return error_response(error);
    }
    if let Err(response) = state.jobs.idle(&pid) {
        return response;
    }
    let state_clone = state.clone();
    match tokio::task::spawn_blocking(move || {
        apply_templates(
            &state_clone,
            &pid,
            &[cid],
            &template_id,
            detect_faces,
            None,
            None,
        )
    })
    .await
    {
        Ok(Ok(result)) => {
            let clip = result["clips"][0].clone();
            Json(json!({
                "clip": clip,
                "caption_anchor": clip.get("caption_anchor").cloned().unwrap_or(Value::Null),
            }))
            .into_response()
        }
        Ok(Err(Error::Value(message))) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Ok(Err(Error::Value(message))) if message == "clip changed while applying template" => {
            detail(StatusCode::CONFLICT, &message)
        }
        Ok(Err(error)) => error_response(error),
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("template failed: {error}"),
        ),
    }
}

async fn api_project_template(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let (template_id, detect_faces, clip_ids) = match template_body(&body) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if let Err(error) = config::resolve_layout_template(&template_id) {
        return error_response(error);
    }
    if let Err(response) = state.jobs.idle(&pid) {
        return response;
    }
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let ids: Vec<String> = match clip_ids {
        Some(ids) => {
            let mut unique: Vec<String> = Vec::new();
            for id in ids {
                if !unique.contains(&id) {
                    unique.push(id);
                }
            }
            unique
        }
        None => data
            .get("clips")
            .and_then(Value::as_array)
            .map(|clips| {
                clips
                    .iter()
                    .filter(|c| c.get("selected").and_then(Value::as_bool).unwrap_or(false))
                    .filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    };
    for cid in &ids {
        if let Err(response) = find_clip(&data, cid) {
            return response;
        }
    }
    if detect_faces {
        let state_job = state.clone();
        let pid_job = pid.clone();
        return match state
            .jobs
            .submit_ctx("template", Some(pid), "", None, move |ctx| {
                apply_templates(
                    &state_job,
                    &pid_job,
                    &ids,
                    &template_id,
                    true,
                    Some(&ctx.cancel),
                    Some(&ctx.emit()),
                )
            }) {
            Ok(value) => Json(value).into_response(),
            Err(response) => response,
        };
    }
    let state_clone = state.clone();
    match tokio::task::spawn_blocking(move || {
        apply_templates(&state_clone, &pid, &ids, &template_id, false, None, None)
    })
    .await
    {
        Ok(Ok(result)) => Json(result).into_response(),
        Ok(Err(Error::Value(message))) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Ok(Err(Error::Value(message))) if message == "clip changed while applying template" => {
            detail(StatusCode::CONFLICT, &message)
        }
        Ok(Err(error)) => error_response(error),
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("template failed: {error}"),
        ),
    }
}

// ------------------------------------------------------------ Pipeline routes

async fn api_fill_subtitles(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    if let Err(response) = find_clip(&data, &cid) {
        return response;
    }
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let Some(lang) = map.get("lang").and_then(Value::as_str) else {
        return validation_error("lang", "Field required", "missing");
    };
    if !(2..=12).contains(&lang.chars().count()) {
        return validation_error(
            "lang",
            "String should have 2 to 12 characters",
            "string_length",
        );
    }
    if Some(lang) != data.get("language").and_then(Value::as_str) {
        return bad_request("Only the source language can be filled.");
    }
    let storage = state.storage.clone();
    let lang_owned = lang.to_string();
    match state
        .jobs
        .submit_ctx("fill-subtitles", Some(pid.clone()), "", None, move |ctx| {
            let settings = config::load_settings_at(storage.config_dir(), None, None, None, None);
            pipeline::fill_subtitles(
                &storage,
                &pid,
                &cid,
                &lang_owned,
                &settings,
                &ctx.emit(),
                Some(&ctx.cancel),
            )
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

static HOOK_BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct HookSlot;
impl HookSlot {
    fn acquire() -> Option<HookSlot> {
        let mut current = HOOK_BUSY.load(Ordering::Relaxed);
        loop {
            if current >= 2 {
                return None;
            }
            match HOOK_BUSY.compare_exchange_weak(
                current,
                current + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(HookSlot),
                Err(actual) => current = actual,
            }
        }
    }
}
impl Drop for HookSlot {
    fn drop(&mut self) {
        HOOK_BUSY.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn api_clip_hook(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let clip = match find_clip(&data, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    let fields: Vec<String> = if body.is_empty() {
        vec!["hook".to_string(), "description".to_string()]
    } else {
        let map = match body_object(&body) {
            Ok(map) => map,
            Err(response) => return response,
        };
        match map.get("fields") {
            None => vec!["hook".to_string(), "description".to_string()],
            Some(Value::Array(items)) => {
                if items.is_empty() || items.len() > 2 {
                    return validation_error("fields", "List should have 1 to 2 items", "too_long");
                }
                let mut fields = Vec::new();
                for item in items {
                    match item.as_str() {
                        Some(field) => fields.push(field.to_string()),
                        None => {
                            return validation_error(
                                "fields",
                                "Input should be a valid string",
                                "string_type",
                            )
                        }
                    }
                }
                fields
            }
            Some(_) => {
                return validation_error("fields", "Input should be a valid list", "list_type")
            }
        }
    };
    if fields.iter().any(|f| f != "hook" && f != "description") {
        return bad_request("unknown hook field");
    }
    let language = data
        .get("language")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .unwrap_or("und")
        .to_string();
    let words: Vec<Value> = match clip.get("words").and_then(|w| w.get(&language)) {
        Some(Value::Array(items)) => items.clone(),
        _ => {
            let path = match inside_project(&state, &pid, "transcript.json") {
                Ok(path) => path,
                Err(response) => return response,
            };
            if path.is_file() {
                match config::read_json_file(&path) {
                    Ok(transcript) => captions::flatten_words(&transcript),
                    Err(error) => return error_response(error),
                }
            } else {
                Vec::new()
            }
        }
    };
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let text = words
        .iter()
        .filter(|w| {
            w.get("e").and_then(Value::as_f64).unwrap_or(0.0) > start
                && w.get("s").and_then(Value::as_f64).unwrap_or(0.0) < end
        })
        .filter_map(|w| w.get("w").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let Some(_slot) = HookSlot::acquire() else {
        return detail(StatusCode::TOO_MANY_REQUESTS, "busy");
    };
    let storage = state.storage.clone();
    let title = clip
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let current_hook = clip
        .get("hook")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let post_tags = data
        .get("post_tags")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());
    let title_language = data
        .pointer("/options/title_language")
        .and_then(Value::as_str)
        .map(str::to_string);
    let optimize = fields.iter().any(|f| f == "hook");
    let generated = tokio::task::spawn_blocking(move || {
        let mut settings = config::load_settings_at(storage.config_dir(), None, None, None, None);
        if let Some(lang) = title_language {
            settings.title_language = lang;
        }
        llm::write_hook(
            storage.config_dir(),
            &text,
            &title,
            &settings,
            &language,
            None,
            "",
            post_tags,
            &current_hook,
            optimize,
            None,
        )
    })
    .await;
    let generated = match generated {
        Ok(Ok(generated)) => generated,
        Ok(Err(error)) => return detail(StatusCode::BAD_GATEWAY, &error.to_string()),
        Err(error) => return detail(StatusCode::BAD_GATEWAY, &format!("hook failed: {error}")),
    };
    let cid_clone = cid.clone();
    let fields_clone = fields.clone();
    let generated_clone = generated.clone();
    let result = project::update(&state.storage, &pid, move |current| {
        let tags: Vec<String> = current
            .get("post_tags")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let sources: Vec<String> = match current.get("post_source") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect(),
            Some(Value::String(text)) if !text.is_empty() => vec![text.clone()],
            _ => Vec::new(),
        };
        let target = current
            .get_mut("clips")
            .and_then(Value::as_array_mut)
            .and_then(|clips| {
                clips
                    .iter_mut()
                    .find(|c| c.get("id").and_then(Value::as_str) == Some(cid_clone.as_str()))
            })
            .ok_or_else(|| Error::value("item not found"))?;
        for field in &fields_clone {
            target[field] = generated_clone
                .get(field)
                .cloned()
                .unwrap_or_else(|| json!(""));
        }
        if fields_clone.iter().any(|f| f == "description") {
            let body = target
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            target["description"] = json!(posts::compose_description(
                &body,
                &tags,
                posts::SourceInput::List(&sources),
            )?);
        }
        let hook_text = target
            .get("hook")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        target["hook_score"] = hook::score(&hook_text);
        Ok(())
    });
    match result {
        Ok(updated) => match find_clip(&updated, &cid) {
            Ok(clip) => {
                let mut result = clip.clone();
                if result.get("hook").is_none() {
                    result["hook"] = json!("");
                }
                if result.get("description").is_none() {
                    result["description"] = json!("");
                }
                result["hook_candidates"] = generated
                    .get("hook_candidates")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                result["hook_retained"] = generated
                    .get("hook_retained")
                    .cloned()
                    .unwrap_or_else(|| json!(false));
                Json(result).into_response()
            }
            Err(response) => response,
        },
        Err(Error::Value(message)) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Err(error) => error_response(error),
    }
}

async fn api_clip_track(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    if let Err(response) = find_clip(&data, &cid) {
        return response;
    }
    let storage = state.storage.clone();
    match state
        .jobs
        .submit_ctx("track", Some(pid.clone()), "", None, move |ctx| {
            let keyframes = pipeline::track(&storage, &pid, &cid, &ctx.emit(), Some(&ctx.cancel))?;
            let count = keyframes.as_array().map_or(0, Vec::len);
            Ok(json!({"count": count}))
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

fn language_body(body: &Bytes) -> std::result::Result<Map<String, Value>, Response> {
    let map = body_object(body)?;
    match map.get("lang") {
        None => Err(validation_error("lang", "Field required", "missing")),
        Some(Value::String(lang)) if lang_valid(lang) => Ok(map),
        Some(Value::String(lang)) => Err(validation_ctx(
            "lang",
            "string_pattern_mismatch",
            "String should match pattern '^[a-z]{2,3}(?:-[A-Za-z]{2,8})?$'",
            json!(lang),
            json!({"pattern": "^[a-z]{2,3}(?:-[A-Za-z]{2,8})?$"}),
        )),
        Some(_) => Err(validation_error(
            "lang",
            "Input should be a valid string",
            "string_type",
        )),
    }
}

fn transcript_words(
    state: &AppState,
    data: &Value,
    lang: &str,
) -> std::result::Result<Vec<Value>, Response> {
    let path = pipeline::transcript_path(&state.storage, data, lang).map_err(error_response)?;
    let transcript = transcribe::load_transcript(&path).map_err(error_response)?;
    Ok(captions::flatten_words(&transcript))
}

fn effective_clip_words(clip: &Value, transcript: &[Value], lang: &str) -> Vec<Value> {
    let manual = clip.get("words").and_then(|w| w.get(lang));
    let covered = clip
        .get("words_covered")
        .and_then(|w| w.get(lang))
        .cloned()
        .unwrap_or_else(|| {
            json!([
                clip.get("start").cloned().unwrap_or(json!(0)),
                clip.get("end").cloned().unwrap_or(json!(0))
            ])
        });
    let deleted = clip.get("words_deleted").and_then(|w| w.get(lang));
    captions::effective_words(transcript, manual, Some(&covered), deleted)
}

async fn api_clip_speakers(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let map = match language_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let lang = map["lang"].as_str().unwrap_or("").to_string();
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let clip = match find_clip(&data, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    let transcript = match transcript_words(&state, &data, &lang) {
        Ok(words) => words,
        Err(response) => return response,
    };
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let words: Vec<Value> = effective_clip_words(&clip, &transcript, &lang)
        .into_iter()
        .filter(|w| {
            w.get("e").and_then(Value::as_f64).unwrap_or(0.0) > start
                && w.get("s").and_then(Value::as_f64).unwrap_or(0.0) < end
        })
        .collect();
    if end - start > speakers::MAX_SECONDS as f64 || words.len() > 5000 {
        return bad_request("Speaker split needs at most 5000 words and a 30 minute clip");
    }
    let mut style = data.get("style").cloned().unwrap_or_else(|| json!({}));
    if let (Some(style_map), Some(clip_style)) = (
        style.as_object_mut(),
        clip.get("style").and_then(Value::as_object),
    ) {
        for (key, value) in clip_style {
            style_map.insert(key.clone(), value.clone());
        }
    }
    let video = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    match state
        .jobs
        .submit_ctx("speakers", Some(pid), "", None, move |ctx| {
            speakers::detect(Some(&video), &clip, &words, Some(&style), Some(&ctx.cancel))
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

async fn api_translate(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let map = match language_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    let lang = map["lang"].as_str().unwrap_or("").to_string();
    let storage = state.storage.clone();
    match state
        .jobs
        .submit_ctx("translate", Some(pid.clone()), "", None, move |ctx| {
            let settings = config::load_settings_at(storage.config_dir(), None, None, None, None);
            let transcript = pipeline::translate(
                &storage,
                &pid,
                &lang,
                &settings,
                &ctx.emit(),
                Some(&ctx.cancel),
            )?;
            Ok(json!({
                "lang": transcript.get("language").cloned().unwrap_or_else(|| json!(""))
            }))
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

async fn api_clip_typos(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let map = match language_body(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let lang = map["lang"].as_str().unwrap_or("").to_string();
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let clip = match find_clip(&data, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    if let Err(error) = pipeline::language(&lang) {
        return bad_request(&error.to_string());
    }
    let transcript = match transcript_words(&state, &data, &lang) {
        Ok(words) => words,
        Err(response) => return response,
    };
    // Manual tanpa i: beri index (pola asli).
    let mut clip = clip;
    if let Some(manual) = clip
        .pointer_mut(&format!("/words/{lang}"))
        .and_then(Value::as_array_mut)
    {
        for (index, word) in manual.iter_mut().enumerate() {
            if word.get("i").is_none() {
                word["i"] = json!(index);
            }
        }
    }
    let start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let mut words: Vec<Value> = effective_clip_words(&clip, &transcript, &lang)
        .into_iter()
        .filter(|w| {
            w.get("e").and_then(Value::as_f64).unwrap_or(0.0) > start
                && w.get("s").and_then(Value::as_f64).unwrap_or(0.0) < end
        })
        .collect();
    if let Some(ids_value) = map.get("ids").filter(|v| !v.is_null()) {
        let Some(ids) = ids_value.as_array() else {
            return validation_error("ids", "Input should be a valid list", "list_type");
        };
        if ids.len() > 2000 {
            return validation_error("ids", "List should have at most 2000 items", "too_long");
        }
        let wanted: Vec<String> = ids
            .iter()
            .filter_map(|i| i.as_str().map(str::to_string))
            .collect();
        if wanted.len() != ids.len() {
            return validation_error("ids", "Input should be a valid string", "string_type");
        }
        let known: Vec<String> = words
            .iter()
            .map(|w| match w.get("i") {
                Some(Value::String(text)) => text.clone(),
                Some(value) => value.to_string(),
                None => String::new(),
            })
            .collect();
        if wanted.iter().any(|id| !known.contains(id)) {
            return bad_request("unknown subtitle word id");
        }
        words.retain(|w| {
            let id = match w.get("i") {
                Some(Value::String(text)) => text.clone(),
                Some(value) => value.to_string(),
                None => String::new(),
            };
            wanted.contains(&id)
        });
    }
    if words.iter().any(|w| {
        w.get("e").and_then(Value::as_f64).unwrap_or(0.0)
            <= w.get("s").and_then(Value::as_f64).unwrap_or(0.0)
    }) {
        return bad_request(
            "Adjust zero-length word timing before checking typos. Typo fixes never change timing.",
        );
    }
    if words.len() > 5000
        || words.iter().any(|w| {
            w.get("w")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .count()
                > 80
        })
    {
        return bad_request(
            "Subtitle words exceed editor limits. Shorten the clip or edit long words first.",
        );
    }
    let storage = state.storage.clone();
    match state
        .jobs
        .submit_ctx("typos", Some(pid), "", None, move |ctx| {
            let settings = config::load_settings_at(storage.config_dir(), None, None, None, None);
            let corrections = llm::typo_corrections(
                storage.config_dir(),
                &words,
                &lang,
                &settings,
                Some(&ctx.cancel),
                Some(&|progress| {
                    ctx.progress("typos", progress, "Checking subtitle typos");
                }),
            )?;
            Ok(json!({"corrections": corrections}))
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

async fn api_clip_subtitles(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    body: Bytes,
) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let fmt = match map.get("fmt") {
        None => return validation_error("fmt", "Field required", "missing"),
        Some(Value::String(fmt)) if fmt == "srt" || fmt == "ass" => fmt.clone(),
        Some(Value::String(fmt)) => {
            return validation_ctx(
                "fmt",
                "literal_error",
                "Input should be 'srt' or 'ass'",
                json!(fmt),
                json!({"expected": "'srt' or 'ass'"}),
            )
        }
        Some(_) => return validation_error("fmt", "Input should be a valid string", "string_type"),
    };
    let lang_input = map.get("lang").and_then(Value::as_str).unwrap_or("");
    if !lang_input.is_empty() && !lang_valid(lang_input) {
        return validation_ctx(
            "lang",
            "string_pattern_mismatch",
            "String should match pattern '^(?:[a-z]{2,3}(?:-[A-Za-z]{2,8})?)?$'",
            json!(lang_input),
            json!({"pattern": "^(?:[a-z]{2,3}(?:-[A-Za-z]{2,8})?)?$"}),
        );
    }
    let format = map
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("9:16")
        .to_string();
    if !matches!(format.as_str(), "9:16" | "1:1" | "16:9") {
        return validation_ctx(
            "format",
            "literal_error",
            "Input should be '9:16', '1:1' or '16:9'",
            json!(format),
            json!({"expected": "'9:16', '1:1' or '16:9'"}),
        );
    }
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let clip = match find_clip(&data, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    let project_lang = data
        .get("language")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .unwrap_or("und");
    let lang = match pipeline::language(if lang_input.is_empty() {
        project_lang
    } else {
        lang_input
    }) {
        Ok(lang) => lang.to_string(),
        Err(error) => return bad_request(&error.to_string()),
    };
    let mut words: Vec<Value> = match clip.get("words").and_then(|w| w.get(&lang)) {
        Some(Value::Array(items)) => items.clone(),
        _ => match transcript_words(&state, &data, &lang) {
            Ok(words) => words,
            Err(response) => return response,
        },
    };
    let clip_start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let clip_end = clip.get("end").and_then(Value::as_f64).unwrap_or(0.0);
    let kept = timeline::length(&clip, 30.0)
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(clip_end - clip_start);
    let (mut start, mut end) = (clip_start, clip_start + kept);
    let tl = clip.get("timeline").cloned().filter(|t| !t.is_null());
    let folded = match &tl {
        Some(tl) => timeline::foldable(tl, clip.get("start"), clip.get("end")),
        None => clip.get("cuts").cloned(),
    };
    let mut active_tl: Option<Value> = None;
    if let (Some(tl_value), None) = (&tl, &folded) {
        let plan = match timeline::plan(tl_value, timeline::PLAN_FPS as f64) {
            Ok(plan) => plan,
            Err(error) => return bad_request(&error.to_string()),
        };
        let remapped = timeline::remap_words(
            &Value::Array(words),
            &plan,
            tl_value.get("speakers").unwrap_or(&json!([])),
            tl_value.get("breaks").unwrap_or(&json!([])),
            tl_value.get("segments").unwrap_or(&json!([])),
            tl_value.get("captions"),
        );
        words = remapped.as_array().cloned().unwrap_or_default();
        start = 0.0;
        end = kept;
        if tl_value.get("captions").is_none_or(Value::is_null) {
            let enabled: Vec<Value> = tl_value
                .get("tracks")
                .and_then(Value::as_array)
                .map(|tracks| {
                    tracks
                        .iter()
                        .filter(|t| {
                            t.get("type").and_then(Value::as_str) == Some("text")
                                && !t.get("muted").and_then(Value::as_bool).unwrap_or(false)
                        })
                        .filter_map(|t| t.get("speaker").cloned())
                        .collect()
                })
                .unwrap_or_default();
            words.retain(|w| enabled.contains(w.get("sp").unwrap_or(&Value::Null)));
        }
        active_tl = Some(tl_value.clone());
    } else {
        let cuts = if tl.is_some() {
            folded
                .as_ref()
                .and_then(Value::as_array)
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
            match captions::validate_cuts(folded.as_ref(), clip_start, clip_end) {
                Ok(cuts) => cuts,
                Err(error) => return bad_request(&error.to_string()),
            }
        };
        words = captions::remap_cuts(&words, &cuts);
    }
    let mut style = data.get("style").cloned().unwrap_or_else(|| json!({}));
    if let (Some(style_map), Some(clip_style)) = (
        style.as_object_mut(),
        clip.get("style").and_then(Value::as_object),
    ) {
        for (key, value) in clip_style {
            style_map.insert(key.clone(), value.clone());
        }
    }
    let name = if fmt == "ass" {
        format!("{cid}-{lang}-{}", format.replace(':', "x"))
    } else {
        format!("{cid}-{lang}")
    };
    let target = match inside_project(
        &state,
        &pid,
        &format!("renders/{name}-{}.{fmt}", pipeline::random_hex(4)),
    ) {
        Ok(path) => path,
        Err(response) => return response,
    };
    if let Some(parent) = target.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            return error_response(Error::io(parent, &error));
        }
    }
    let occurrences = active_tl.as_ref().and_then(|tl| tl.get("captions"));
    let tracks = active_tl.as_ref().and_then(|tl| tl.get("tracks"));
    let outcome = if fmt == "srt" {
        captions::build_srt(&words, start, end, Some(&style), occurrences, tracks)
            .and_then(|text| config::write_text_atomic(&target, &text))
    } else {
        let branding = config::effective_branding(state.storage.config_dir(), data.get("branding"));
        let anchor = config::caption_anchor(&clip, &style, &branding);
        if anchor
            .get("derived")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            style["position"] = anchor["position"].clone();
        }
        let seam = captions::seam_handle_settings(&clip, &branding);
        let options = captions::BuildAssOptions {
            style: Some(&style),
            size: reframe::format_size(&format).unwrap_or((1080, 1920)),
            hook: "",
            hook_style: None,
            overlays: None,
            seam_handle: Some(&seam),
            tracks,
            occurrences,
            hook_range: None,
        };
        captions::build_ass(&words, &target, start, end, &options).map(|_| ())
    };
    match outcome {
        Ok(()) => Json(json!({"path": config::path_str(&target)})).into_response(),
        Err(error) => error_response(error),
    }
}

async fn api_render(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let clip_ids: Vec<String> = match map.get("clip_ids") {
        None => return validation_error("clip_ids", "Field required", "missing"),
        Some(Value::Array(items)) => {
            if items.is_empty() || items.len() > 100 {
                return validation_error("clip_ids", "List should have 1 to 100 items", "too_long");
            }
            let mut ids = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(id) => ids.push(id.to_string()),
                    None => {
                        return validation_error(
                            "clip_ids",
                            "Input should be a valid string",
                            "string_type",
                        )
                    }
                }
            }
            ids
        }
        Some(_) => {
            return validation_error("clip_ids", "Input should be a valid list", "list_type")
        }
    };
    let formats: Vec<String> = match map.get("formats") {
        None => return validation_error("formats", "Field required", "missing"),
        Some(Value::Array(items)) => {
            if items.is_empty() || items.len() > 3 {
                return validation_error("formats", "List should have 1 to 3 items", "too_long");
            }
            let mut formats = Vec::new();
            for item in items {
                match item.as_str() {
                    Some(format) => formats.push(format.to_string()),
                    None => {
                        return validation_error(
                            "formats",
                            "Input should be a valid string",
                            "string_type",
                        )
                    }
                }
            }
            formats
        }
        Some(_) => return validation_error("formats", "Input should be a valid list", "list_type"),
    };
    let plain = map.get("plain").and_then(Value::as_bool).unwrap_or(false);
    if map.get("plain").is_some_and(|v| !v.is_boolean()) {
        return validation_error("plain", "Input should be a valid boolean", "bool_type");
    }
    let container = map.get("container").cloned().filter(|v| !v.is_null());
    if let Some(container) = &container {
        if !matches!(container.as_str(), Some("mp4" | "webm" | "mov")) {
            return validation_error(
                "container",
                "Input should be 'mp4', 'webm' or 'mov'",
                "literal_error",
            );
        }
    }
    let lang = map.get("lang").and_then(Value::as_str).unwrap_or("");
    if !lang.is_empty() && !lang_valid(lang) {
        return validation_ctx(
            "lang",
            "string_pattern_mismatch",
            "String should match pattern '^(?:[a-z]{2,3}(?:-[A-Za-z]{2,8})?)?$'",
            json!(lang),
            json!({"pattern": "^(?:[a-z]{2,3}(?:-[A-Za-z]{2,8})?)?$"}),
        );
    }
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    for cid in &clip_ids {
        if let Err(response) = find_clip(&data, cid) {
            return response;
        }
    }
    // Wave 9: sampah tidak dirender; pulihkan dulu. Data lama tanpa
    // trashed_at tidak terpengaruh.
    if library::trashed_at(&data).is_some() {
        return bad_request("project is in trash; restore it before rendering");
    }
    for cid in &clip_ids {
        if let Ok(clip) = find_clip(&data, cid) {
            if library::trashed_at(clip).is_some() {
                return bad_request("clip is in trash; restore it before rendering");
            }
        }
    }
    if formats.iter().any(|f| reframe::format_size(f).is_none()) {
        return bad_request("invalid format");
    }
    let output_dir = map
        .get("output_dir")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(dir) = &output_dir {
        if !Path::new(dir).is_absolute() || !Path::new(dir).is_dir() {
            return bad_request("output directory must be an absolute existing directory");
        }
    }
    let export_input = map.get("export").cloned().filter(|v| !v.is_null());
    let export_value = match &export_input {
        Some(value) => export::settings(Some(value)),
        None => match data.get("export") {
            Some(value) if !value.is_null() => export::settings(Some(value)),
            _ => export::settings(Some(&export::legacy(
                container
                    .as_ref()
                    .and_then(Value::as_str)
                    .or_else(|| data.get("container").and_then(Value::as_str))
                    .unwrap_or("mp4"),
            ))),
        },
    };
    let export_value = match export_value {
        Ok(value) => value,
        Err(error) => return bad_request(&error.to_string()),
    };
    let storage = state.storage.clone();
    let lang_owned = lang.to_string();
    match state
        .jobs
        .submit_ctx("render", Some(pid.clone()), "", None, move |ctx| {
            let settings = config::load_settings_at(storage.config_dir(), None, None, None, None);
            let args = pipeline::RenderArgs {
                clip_ids: &clip_ids,
                formats: &formats,
                lang: &lang_owned,
                output_dir: output_dir.as_deref(),
                container: None,
                export: Some(&export_value),
                plain,
            };
            let results = pipeline::render(
                &storage,
                &pid,
                &args,
                &settings,
                &ctx.emit(),
                Some(&ctx.cancel),
            )?;
            Ok(json!({"count": results.len()}))
        }) {
        Ok(value) => Json(value).into_response(),
        Err(response) => response,
    }
}

// ------------------------------------------------------------ SRT/renders

fn validate_srt_input(input: &Value) -> std::result::Result<(), Response> {
    let Some(map) = input.as_object() else {
        return Err(validation_error(
            "transcript",
            "Input should be a valid dictionary",
            "dict_type",
        ));
    };
    if let Some(content) = map.get("content").filter(|v| !v.is_null()) {
        match content.as_str() {
            Some(text) if text.chars().count() <= 5 * 1024 * 1024 => {}
            Some(_) => {
                return Err(validation_error(
                    "content",
                    "String should have at most 5242880 characters",
                    "string_too_long",
                ))
            }
            None => {
                return Err(validation_error(
                    "content",
                    "Input should be a valid string",
                    "string_type",
                ))
            }
        }
    }
    if let Some(language) = map.get("language").filter(|v| !v.is_null()) {
        match language.as_str() {
            Some(lang) if lang_valid(lang) => {}
            Some(lang) => {
                return Err(validation_ctx(
                    "language",
                    "string_pattern_mismatch",
                    "String should match pattern '^[a-z]{2,3}(?:-[A-Za-z]{2,8})?$'",
                    json!(lang),
                    json!({"pattern": "^[a-z]{2,3}(?:-[A-Za-z]{2,8})?$"}),
                ))
            }
            None => {
                return Err(validation_error(
                    "language",
                    "Input should be a valid string",
                    "string_type",
                ))
            }
        }
    }
    Ok(())
}

fn save_srt(storage: &Storage, data: &Value, input: &Value) -> config::Result<Value> {
    let pid = data.get("id").and_then(Value::as_str).unwrap_or("");
    let language = input
        .get("language")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty())
        .or_else(|| data.get("language").and_then(Value::as_str))
        .filter(|l| !l.is_empty())
        .unwrap_or("und")
        .to_string();
    let limit = 5 * 1024 * 1024usize;
    let raw: Vec<u8> = if let Some(content) = input.get("content").and_then(Value::as_str) {
        content.as_bytes().to_vec()
    } else if let Some(path_text) = input.get("path").and_then(Value::as_str) {
        let path = Path::new(path_text);
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("srt"))
        {
            return Err(Error::value("SRT path must be an absolute .srt file"));
        }
        use std::io::Read as _;
        let mut file = std::fs::File::open(path).map_err(|e| Error::io(path, &e))?;
        let mut buffer = vec![0u8; limit + 1];
        let mut read_total = 0usize;
        loop {
            let read = file
                .read(&mut buffer[read_total..])
                .map_err(|e| Error::io(path, &e))?;
            if read == 0 {
                break;
            }
            read_total += read;
            if read_total > limit {
                break;
            }
        }
        buffer.truncate(read_total);
        buffer
    } else {
        return Err(Error::value("provide SRT path or content"));
    };
    if raw.len() > limit {
        return Err(Error::value("SRT exceeds 5 MB"));
    }
    let text = String::from_utf8_lossy(&raw).into_owned();
    let transcript = transcribe::parse_srt(&text, &language)?;
    let directory = project::project_dir(storage, pid)?;
    config::write_text_atomic(
        &directory.join("transcript.json"),
        &transcribe::transcript_json_text(&transcript),
    )?;
    if let Ok(entries) = std::fs::read_dir(&directory) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("transcript.")
                && name.ends_with(".json")
                && name != "transcript.json"
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    project::update(storage, pid, move |p| {
        let mut languages: Vec<String> = p
            .get("languages")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if !languages.contains(&language) {
            languages.push(language.clone());
        }
        p["language"] = json!(language);
        p["languages"] = json!(languages);
        Ok(())
    })
}

async fn api_import_srt(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    body: Bytes,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    if let Err(response) = state.jobs.idle(&pid) {
        return response;
    }
    let map = match body_object(&body) {
        Ok(map) => map,
        Err(response) => return response,
    };
    let input = Value::Object(map);
    if let Err(response) = validate_srt_input(&input) {
        return response;
    }
    match save_srt(&state.storage, &data, &input) {
        Ok(updated) => Json(updated).into_response(),
        Err(error) => bad_request(&error.to_string()),
    }
}

async fn api_delete_render(
    State(state): State<AppState>,
    UrlPath((pid, rid)): UrlPath<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Err(response) = valid_id(&rid) {
        return response;
    }
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    if let Err(response) = state.jobs.idle(&pid) {
        return response;
    }
    let missing_only = query
        .get("missing_only")
        .is_some_and(|v| v != "0" && !v.is_empty());
    let state_clone = state.clone();
    let pid_owned = pid.clone();
    let result = project::update(&state.storage, &pid, move |p| {
        let renders = p
            .get("renders")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let item = find_item(Some(&renders), &rid)
            .map_err(|_| Error::value("item not found"))?
            .clone();
        let file = item.get("file").and_then(Value::as_str).unwrap_or("");
        let path = inside_project(&state_clone, &pid_owned, file)
            .map_err(|_| Error::value("path escapes project directory"))?;
        let renders_dir = config::resolve_path(
            &project::project_dir(&state_clone.storage, &pid_owned)?.join("renders"),
        );
        if !path.starts_with(&renders_dir) {
            return Err(Error::value(
                "path must be inside the project renders folder",
            ));
        }
        if missing_only && path.exists() {
            return Err(Error::value(
                "render file exists; refresh the gallery before deleting",
            ));
        }
        project::unlink(&path);
        if let Some(items) = p.get_mut("renders").and_then(Value::as_array_mut) {
            items.retain(|r| r.get("id").and_then(Value::as_str) != Some(rid.as_str()));
        }
        Ok(())
    });
    match result {
        Ok(_) => Json(json!({"ok": true})).into_response(),
        Err(Error::Value(message)) if message == "item not found" => {
            detail(StatusCode::NOT_FOUND, "item not found")
        }
        Err(Error::Value(message)) if message.starts_with("render file exists") => {
            detail(StatusCode::CONFLICT, &message)
        }
        Err(error) => bad_request(&error.to_string()),
    }
}

// ------------------------------------------------------------ Media files

/// Body file streaming (chunk 64 KiB) + Range satu rentang, pola
/// FileResponse Starlette untuk pemutar video frontend.
struct FileBody {
    file: std::fs::File,
    remaining: u64,
}

impl http_body::Body for FileBody {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<std::result::Result<http_body::Frame<Self::Data>, Self::Error>>>
    {
        use std::io::Read as _;
        if self.remaining == 0 {
            return std::task::Poll::Ready(None);
        }
        let want = self.remaining.min(64 * 1024) as usize;
        let mut buffer = vec![0u8; want];
        match self.file.read(&mut buffer) {
            Ok(0) => {
                self.remaining = 0;
                std::task::Poll::Ready(None)
            }
            Ok(read) => {
                buffer.truncate(read);
                self.remaining -= read as u64;
                std::task::Poll::Ready(Some(Ok(http_body::Frame::data(Bytes::from(buffer)))))
            }
            Err(error) => std::task::Poll::Ready(Some(Err(error))),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.remaining == 0
    }

    fn size_hint(&self) -> http_body::SizeHint {
        http_body::SizeHint::with_exact(self.remaining)
    }
}

fn media_content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}

fn serve_media_file(
    path: &Path,
    headers: &axum::http::HeaderMap,
    download_name: Option<&str>,
    no_store: bool,
) -> Response {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return detail(StatusCode::NOT_FOUND, "Not Found");
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut start = 0u64;
    let mut end = size.saturating_sub(1);
    let mut partial = false;
    if let Some(range) = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
    {
        let range = range.split(',').next().unwrap_or("");
        let (first, last) = range.split_once('-').unwrap_or(("", ""));
        if first.is_empty() {
            if let Ok(suffix) = last.parse::<u64>() {
                start = size.saturating_sub(suffix);
                partial = suffix > 0 && size > 0;
            }
        } else if let Ok(first) = first.parse::<u64>() {
            start = first;
            end = last.parse::<u64>().unwrap_or(end).min(end);
            partial = true;
        }
        if partial && (start > end || start >= size) {
            let mut response = detail(StatusCode::RANGE_NOT_SATISFIABLE, "range not satisfiable");
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes */{size}"))
                    .unwrap_or(HeaderValue::from_static("bytes */0")),
            );
            return response;
        }
    }
    if file.seek(SeekFrom::Start(start)).is_err() {
        return detail(StatusCode::INTERNAL_SERVER_ERROR, "seek failed");
    }
    let length = if size == 0 { 0 } else { end - start + 1 };
    let body = axum::body::Body::new(FileBody {
        file,
        remaining: length,
    });
    let mut response = Response::new(body);
    *response.status_mut() = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let headers_mut = response.headers_mut();
    headers_mut.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(media_content_type(path)),
    );
    headers_mut.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(value) = HeaderValue::from_str(&length.to_string()) {
        headers_mut.insert(header::CONTENT_LENGTH, value);
    }
    if partial {
        if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
            headers_mut.insert(header::CONTENT_RANGE, value);
        }
    }
    if no_store {
        headers_mut.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    if let Some(name) = download_name {
        let safe: String = name
            .chars()
            .filter(|c| *c != '"' && (*c as u32) >= 0x20)
            .collect();
        if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{safe}\"")) {
            headers_mut.insert(header::CONTENT_DISPOSITION, value);
        }
    }
    response
}

async fn api_media_source(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    headers: axum::http::HeaderMap,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let path = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let path = config::resolve_path(&path);
    if !path.is_file() {
        return detail(StatusCode::NOT_FOUND, "source missing");
    }
    serve_media_file(&path, &headers, None, false)
}

async fn api_media_thumb(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(response) = load_project(&state, &pid) {
        return response;
    }
    let path = match inside_project(&state, &pid, "thumb.jpg") {
        Ok(path) => path,
        Err(response) => return response,
    };
    if !path.is_file() {
        return detail(StatusCode::NOT_FOUND, "thumbnail unavailable");
    }
    serve_media_file(&path, &headers, None, false)
}

/// Padanan `_media_run`: ffmpeg timeout 60, slot media maks 3.
fn media_run(args: &[String]) -> std::result::Result<(), Response> {
    let Some(_slot) = MediaSlot::acquire() else {
        // Asli menunggu slot; di sini tunggu singkat terbatas.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some(slot) = MediaSlot::acquire() {
                return media_run_with_slot(args, slot);
            }
            if std::time::Instant::now() >= deadline {
                return Err(detail(
                    StatusCode::TOO_MANY_REQUESTS,
                    "preview workers busy",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    media_run_with_slot(args, _slot)
}

fn media_run_with_slot(args: &[String], _slot: MediaSlot) -> std::result::Result<(), Response> {
    let ffmpeg = config::ffmpeg().map_err(error_response)?;
    let mut full: Vec<std::ffi::OsString> = vec![
        ffmpeg.into_os_string(),
        "-hide_banner".into(),
        "-nostdin".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
    ];
    full.extend(args.iter().map(std::ffi::OsString::from));
    // run_quiet timeout 60 sama _media_run; stdout dibuang kecuali
    // pipe:1 wave yang ditangani pemanggil terpisah.
    match media::run_quiet(&full) {
        Ok(_) => Ok(()),
        Err(error) => {
            if let Some(last) = args.last() {
                if last.ends_with(".jpg") {
                    project::unlink(Path::new(last));
                }
            }
            // Asli: detail stderr ffmpeg mentah tanpa prefix path binary.
            let raw = error.to_string();
            let message = raw
                .split_once(" failed: ")
                .map_or(raw.as_str(), |(_, rest)| rest)
                .to_string();
            if message.contains("timed out") {
                Err(detail(
                    StatusCode::GATEWAY_TIMEOUT,
                    "timeline media timed out after 60 seconds",
                ))
            } else {
                Err(bad_request(&format!(
                    "timeline media failed: {}",
                    message.chars().take(400).collect::<String>()
                )))
            }
        }
    }
}

fn clip_media_range(
    state: &AppState,
    pid: &str,
    cid: &str,
) -> std::result::Result<(Value, Value, f64, f64), Response> {
    let data = load_project(state, pid)?;
    let clip = find_clip(&data, cid)?.clone();
    let duration = data
        .pointer("/source/duration")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let pad = duration.min(10.0);
    let start = (clip.get("start").and_then(Value::as_f64).unwrap_or(0.0) - pad).max(0.0);
    let end = (clip.get("end").and_then(Value::as_f64).unwrap_or(0.0) + pad).min(duration);
    Ok((data, clip, start, end))
}

fn prune_media(path: &Path, cid: &str) {
    if let Some(parent) = path.parent() {
        if let Ok(entries) = std::fs::read_dir(parent) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with(&format!("{cid}-")) && entry.path() != path {
                    project::unlink(&entry.path());
                }
            }
        }
    }
}

async fn api_clip_thumb(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let clip = match find_clip(&data, &cid) {
        Ok(clip) => clip.clone(),
        Err(response) => return response,
    };
    let cache = match project::cache_dir(&state.storage, &pid) {
        Ok(dir) => dir,
        Err(error) => return error_response(error),
    };
    let clip_start = clip.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    let path = cache.join("thumbs").join(format!(
        "{cid}-{}.jpg",
        (clip_start * 1000.0).round() as i64
    ));
    if !path.is_file() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let duration = data
            .pointer("/source/duration")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let at = (clip_start + 0.05).min((duration - 0.04).max(0.0));
        let source = data
            .pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let path_clone = path.clone();
        let cid_clone = cid.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            media_run(&[
                "-ss".to_string(),
                format!("{at}"),
                "-i".to_string(),
                source,
                "-frames:v".to_string(),
                "1".to_string(),
                "-vf".to_string(),
                "scale=480:-2".to_string(),
                config::path_str(&path_clone),
            ])
            .map(|_| prune_media(&path_clone, &cid_clone))
        })
        .await;
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(response)) => return response,
            Err(error) => {
                return detail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("thumbnail failed: {error}"),
                )
            }
        }
    }
    serve_media_file(&path, &headers, None, false)
}

async fn api_render_thumb(
    State(state): State<AppState>,
    UrlPath((pid, rid)): UrlPath<(String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    // Route asli /media/{pid}/render-thumbs/{rid}.jpg; rid tanpa .jpg.
    let rid = rid.strip_suffix(".jpg").unwrap_or(&rid).to_string();
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let renders = data
        .get("renders")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let item = match find_item(Some(&renders), &rid) {
        Ok(item) => item.clone(),
        Err(response) => return response,
    };
    let file = item.get("file").and_then(Value::as_str).unwrap_or("");
    let source = match inside_project(&state, &pid, file) {
        Ok(path) => path,
        Err(response) => return response,
    };
    let renders_dir = match project::project_dir(&state.storage, &pid) {
        Ok(dir) => config::resolve_path(&dir.join("renders")),
        Err(error) => return error_response(error),
    };
    if !source.starts_with(&renders_dir) || !source.is_file() {
        return detail(StatusCode::NOT_FOUND, "render not found");
    }
    let metadata = match std::fs::metadata(&source) {
        Ok(metadata) => metadata,
        Err(_) => return detail(StatusCode::NOT_FOUND, "render not found"),
    };
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = &project::sha256_hex(
        format!(
            "{}:{mtime_ns}:{}",
            config::path_str(&source),
            metadata.len()
        )
        .as_bytes(),
    )[..24];
    let cache_root = match project::cache_dir(&state.storage, &pid) {
        Ok(dir) => config::resolve_path(&dir),
        Err(error) => return error_response(error),
    };
    let path = config::resolve_path(&cache_root.join("thumbs").join(format!("render-{key}.jpg")));
    if !path.starts_with(&cache_root) {
        return bad_request("path escapes project cache directory");
    }
    if !path.is_file() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let path_clone = path.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            media_run(&[
                "-i".to_string(),
                config::path_str(&source),
                "-frames:v".to_string(),
                "1".to_string(),
                "-vf".to_string(),
                "scale=360:-2".to_string(),
                config::path_str(&path_clone),
            ])
        })
        .await;
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(response)) => return response,
            Err(error) => {
                return detail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("thumbnail failed: {error}"),
                )
            }
        }
    }
    serve_media_file(&path, &headers, None, false)
}

async fn api_clip_strip(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let n: i64 = query.get("n").and_then(|v| v.parse().ok()).unwrap_or(12);
    let h: i64 = query.get("h").and_then(|v| v.parse().ok()).unwrap_or(72);
    if !(1..=40).contains(&n) || !(16..=180).contains(&h) {
        return bad_request("strip needs n 1..40 and h 16..180");
    }
    let (data, _clip, start, end) = match clip_media_range(&state, &pid, &cid) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let cache = match project::cache_dir(&state.storage, &pid) {
        Ok(dir) => dir,
        Err(error) => return error_response(error),
    };
    let path = cache.join("strips").join(format!(
        "{cid}-{}-{}-{n}-{h}.jpg",
        (start * 1000.0).round() as i64,
        (end * 1000.0).round() as i64
    ));
    if !path.is_file() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let step = (end - start) / n as f64;
        let source = data
            .pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let path_clone = path.clone();
        let cid_clone = cid.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            media_run(&[
                "-ss".to_string(),
                format!("{start}"),
                "-t".to_string(),
                format!("{}", end - start),
                "-i".to_string(),
                source,
                "-vf".to_string(),
                format!(
                    "fps={:.9}:start_time=0,scale=-2:{h},tile={n}x1:nb_frames={n}",
                    1.0 / step
                ),
                "-frames:v".to_string(),
                "1".to_string(),
                config::path_str(&path_clone),
            ])
            .map(|_| prune_media(&path_clone, &cid_clone))
        })
        .await;
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(response)) => return response,
            Err(error) => {
                return detail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("strip failed: {error}"),
                )
            }
        }
    }
    let mut response = serve_media_file(&path, &headers, None, false);
    if let Ok(value) = HeaderValue::from_str(&format!("{start}")) {
        response.headers_mut().insert("x-strip-start", value);
    }
    if let Ok(value) = HeaderValue::from_str(&format!("{end}")) {
        response.headers_mut().insert("x-strip-end", value);
    }
    response
}

/// Peaks waveform bersama wave clip lama + waveform project wave 9:
/// PCM 4 kHz mono ke file temp (stream), peak per potong. Tanpa audio
/// = peaks nol (perilaku lama), file temp selalu dibersihkan.
fn compute_wave_peaks(
    source: &Path,
    start: f64,
    end: f64,
    n: i64,
    temp_dir: &Path,
) -> std::result::Result<Vec<f64>, Response> {
    let pcm_path = temp_dir.join(format!("wave-{}.pcm", pipeline::random_hex(8)));
    let outcome = (|| -> std::result::Result<Vec<f64>, Response> {
        let has_audio = media::has_audio(source).unwrap_or(false);
        if has_audio {
            let ffmpeg = config::ffmpeg().map_err(error_response)?;
            let args: Vec<std::ffi::OsString> = vec![
                ffmpeg.into_os_string(),
                "-hide_banner".into(),
                "-nostdin".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
                "-ss".into(),
                format!("{start}").into(),
                "-t".into(),
                format!("{}", end - start).into(),
                "-i".into(),
                source.as_os_str().to_os_string(),
                "-vn".into(),
                "-ac".into(),
                "1".into(),
                "-ar".into(),
                "4000".into(),
                "-f".into(),
                "s16le".into(),
                pcm_path.clone().into_os_string(),
            ];
            let Some(_slot) = MediaSlot::acquire() else {
                return Err(detail(
                    StatusCode::TOO_MANY_REQUESTS,
                    "preview workers busy",
                ));
            };
            if let Err(error) = media::run_quiet(&args) {
                return Err(bad_request(&format!(
                    "timeline media failed: {}",
                    error.to_string().chars().take(400).collect::<String>()
                )));
            }
        }
        let count = std::fs::metadata(&pcm_path)
            .map(|m| (m.len() / 2) as i64)
            .unwrap_or(0);
        if count <= 0 {
            return Ok(vec![0.0; n as usize]);
        }
        use std::io::{Read as _, Seek, SeekFrom};
        let mut file =
            std::fs::File::open(&pcm_path).map_err(|e| error_response(Error::io(&pcm_path, &e)))?;
        let mut peaks: Vec<f64> = Vec::with_capacity(n as usize);
        for i in 0..n {
            let from = i * count / n;
            let to = (i + 1) * count / n;
            let samples = (to - from).max(0) as usize;
            let mut buffer = vec![0u8; samples * 2];
            file.seek(SeekFrom::Start((from * 2) as u64))
                .map_err(|e| error_response(Error::io(&pcm_path, &e)))?;
            file.read_exact(&mut buffer)
                .map_err(|e| error_response(Error::io(&pcm_path, &e)))?;
            let mut peak = 0i32;
            for pair in buffer.as_chunks::<2>().0 {
                let sample = i16::from_le_bytes([pair[0], pair[1]]) as i32;
                peak = peak.max(sample).max(-sample);
            }
            peaks.push(peak as f64 / 32768.0);
        }
        Ok(peaks)
    })();
    let _ = std::fs::remove_file(&pcm_path);
    outcome
}

async fn api_clip_wave(
    State(state): State<AppState>,
    UrlPath((pid, cid)): UrlPath<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let n: i64 = query.get("n").and_then(|v| v.parse().ok()).unwrap_or(600);
    if !(50..=2000).contains(&n) {
        return bad_request("wave n needs 50..2000");
    }
    let (data, _clip, start, end) = match clip_media_range(&state, &pid, &cid) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let cache = match project::cache_dir(&state.storage, &pid) {
        Ok(dir) => dir,
        Err(error) => return error_response(error),
    };
    let source = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    // Kunci cache ikut cap sumber: file diganti = peaks dihitung ulang.
    let stamp = project::sha256_hex(library::source_stamp(&source).as_bytes());
    let path = cache.join("waves").join(format!(
        "{cid}-{}-{}-{n}-{}.json",
        (start * 1000.0).round() as i64,
        (end * 1000.0).round() as i64,
        &stamp[..12]
    ));
    if path.is_file() {
        if let Ok(cached) = config::read_json_file(&path) {
            return Json(cached).into_response();
        }
    }
    let temp_dir = match state.storage.temp_subdir("media") {
        Ok(dir) => dir,
        Err(error) => return error_response(error),
    };
    let path_clone = path.clone();
    let cid_clone = cid.clone();
    let outcome = tokio::task::spawn_blocking(move || -> std::result::Result<Value, Response> {
        let peaks = compute_wave_peaks(&source, start, end, n, &temp_dir)?;
        let result = json!({"start": start, "end": end, "peaks": peaks});
        config::write_json_atomic(&path_clone, &result).map_err(error_response)?;
        prune_media(&path_clone, &cid_clone);
        Ok(result)
    })
    .await;
    match outcome {
        Ok(Ok(result)) => Json(result).into_response(),
        Ok(Err(response)) => response,
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("wave failed: {error}"),
        ),
    }
}

/// Wave 9: peaks waveform rentang bebas per project (track timeline),
/// cache file bounded per project (library::MAX_WAVEFORM_CACHE_FILES).
async fn api_project_waveform(
    State(state): State<AppState>,
    UrlPath(pid): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let n: i64 = match query.get("n") {
        None => 1000,
        Some(value) => match value.parse() {
            Ok(parsed) => parsed,
            Err(_) => return bad_request("waveform n needs 50..4000"),
        },
    };
    if !(50..=4000).contains(&n) {
        return bad_request("waveform n needs 50..4000");
    }
    let duration = data
        .pointer("/source/duration")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let source = PathBuf::from(
        data.pointer("/source/path")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    if duration <= 0.0 || !duration.is_finite() {
        return bad_request(&format!(
            "source duration unknown: {}",
            config::path_str(&source)
        ));
    }
    let parse_seconds = |key: &str, fallback: f64| -> std::result::Result<f64, Response> {
        match query.get(key) {
            None => Ok(fallback),
            Some(value) => value
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad_request(&format!("waveform {key} needs finite seconds"))),
        }
    };
    let start = match parse_seconds("start", 0.0) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let end = match parse_seconds("end", duration) {
        Ok(value) => value.min(duration),
        Err(response) => return response,
    };
    if start < 0.0 || end <= start || start >= duration {
        return bad_request("waveform needs 0 <= start < end <= duration");
    }
    if !source.is_file() {
        return detail(
            StatusCode::NOT_FOUND,
            &format!("source file not found: {}", config::path_str(&source)),
        );
    }
    let cache = match project::cache_dir(&state.storage, &pid) {
        Ok(dir) => dir,
        Err(error) => return error_response(error),
    };
    let path = library::waveform_cache_path(&cache, &source, start, end, n);
    if path.is_file() {
        if let Ok(mut cached) = config::read_json_file(&path) {
            if cached
                .get("peaks")
                .and_then(Value::as_array)
                .is_some_and(|peaks| peaks.len() == n as usize)
            {
                cached["cached"] = json!(true);
                return Json(cached).into_response();
            }
        }
    }
    let temp_dir = match state.storage.temp_subdir("media") {
        Ok(dir) => dir,
        Err(error) => return error_response(error),
    };
    let path_clone = path.clone();
    let outcome = tokio::task::spawn_blocking(move || -> std::result::Result<Value, Response> {
        let peaks = compute_wave_peaks(&source, start, end, n, &temp_dir)?;
        let result = json!({"start": start, "end": end, "n": n, "peaks": peaks});
        config::write_json_atomic(&path_clone, &result).map_err(error_response)?;
        if let Some(parent) = path_clone.parent() {
            library::prune_waveform_cache(parent, &path_clone, library::MAX_WAVEFORM_CACHE_FILES);
        }
        let mut reply = result;
        reply["cached"] = json!(false);
        Ok(reply)
    })
    .await;
    match outcome {
        Ok(Ok(result)) => Json(result).into_response(),
        Ok(Err(response)) => response,
        Err(error) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("waveform failed: {error}"),
        ),
    }
}

async fn api_rendered_file(
    State(state): State<AppState>,
    UrlPath((pid, file)): UrlPath<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> Response {
    if file.is_empty()
        || file == "."
        || file == ".."
        || Path::new(&file)
            .file_name()
            .is_none_or(|name| name != file.as_str())
        || file.chars().any(|c| matches!(c, '\\' | '/' | ':'))
    {
        return bad_request("invalid render filename");
    }
    let data = match load_project(&state, &pid) {
        Ok(data) => data,
        Err(response) => return response,
    };
    let path = match inside_project(&state, &pid, &format!("renders/{file}")) {
        Ok(path) => path,
        Err(response) => return response,
    };
    let known = data
        .get("renders")
        .and_then(Value::as_array)
        .is_some_and(|renders| {
            renders.iter().any(|render| {
                render
                    .get("file")
                    .and_then(Value::as_str)
                    .and_then(|f| inside_project(&state, &pid, f).ok())
                    .is_some_and(|candidate| candidate == path)
            })
        });
    if !known || !path.is_file() {
        return detail(StatusCode::NOT_FOUND, "render not found");
    }
    let download = query
        .get("download")
        .is_some_and(|v| v != "0" && !v.is_empty());
    let mut response = serve_media_file(
        &path,
        &headers,
        if download { Some(&file) } else { None },
        false,
    );
    // Asli media_type video/mp4 untuk semua container render.
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    response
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
        // Doctor penuh: exit 1 bila dep eksternal (ffmpeg/yt-dlp) hilang
        // di mesin test, 0 bila lengkap (perilaku asli cli.py).
        assert!(matches!(
            run_cli(&["doctor".into(), "--json".into()]),
            0 | 1
        ));
        assert_eq!(parse_segment("1:20-2:05").unwrap(), (80.0, 125.0));
        assert!(parse_segment("abc").is_err());
        assert!(parse_segment("2:00-1:00").is_err());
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
            storage: Storage::at(dir.clone()),
            jobs: Arc::new(Jobs::default()),
            shell: Arc::new(shell::ShellState::new()),
            instant: instant::InstantManager::new(Storage::at(dir.clone())),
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
            shell: Arc::new(shell::ShellState::new()),
            instant: instant::InstantManager::new(Storage::at(dir.clone())),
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
    fn library_wave9_handlers() {
        let dir = config::temp_dir("library-wave9");
        let state = AppState {
            static_dir: dir.clone(),
            storage: Storage::at(dir.clone()),
            jobs: Arc::new(Jobs::default()),
            shell: Arc::new(shell::ShellState::new()),
            instant: instant::InstantManager::new(Storage::at(dir.clone())),
        };
        let pid = "proj00000001";
        let p_dir = state.storage.projects_dir().join(pid);
        std::fs::create_dir_all(&p_dir).unwrap();
        config::write_json_atomic(
            &p_dir.join("project.json"),
            &json!({
                "id": pid, "name": "Boss", "created": "2026-01-01", "updated": "2026-01-01",
                "status": "ready",
                "source": {"path": dir.join("missing.mp4").to_string_lossy(), "duration": 60},
                "clips": [{"id": "clip00000001", "start": 0, "end": 10, "title": "Fight"}],
                "renders": []
            }),
        )
        .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let created = runtime.block_on(api_library_folder_create(
            State(state.clone()),
            Bytes::from(json!({"name": "Game"}).to_string()),
        ));
        assert_eq!(created.status(), StatusCode::CREATED);
        let folders = library::load_folders(&state.storage).unwrap();
        let fid = folders[0]["id"].as_str().unwrap().to_string();
        let assigned = runtime.block_on(api_library_project_folder(
            State(state.clone()),
            UrlPath(pid.to_string()),
            Bytes::from(json!({"folder_id": fid}).to_string()),
        ));
        assert_eq!(assigned.status(), StatusCode::OK);
        let found = library::search(
            &state.storage,
            &library::SearchParams {
                query: "fight".to_string(),
                folder_id: Some(fid),
                favorite_only: false,
                trashed: library::TrashedFilter::Exclude,
                sort_name: false,
                limit: 50,
                offset: 0,
            },
        );
        assert_eq!(found["total_clips"], 1);
        // Draft dulu: cuts belum berubah sebelum apply.
        let saved = runtime.block_on(api_cut_ranges_save(
            State(state.clone()),
            UrlPath((pid.to_string(), "clip00000001".to_string())),
            Bytes::from(json!({"ranges": [[2, 3]]}).to_string()),
        ));
        assert_eq!(saved.status(), StatusCode::OK);
        let before = project::load(&state.storage, pid).unwrap();
        assert!(before["clips"][0].get("cuts").is_none());
        let applied = runtime.block_on(api_cut_ranges_apply(
            State(state.clone()),
            UrlPath((pid.to_string(), "clip00000001".to_string())),
            Bytes::new(),
        ));
        assert_eq!(applied.status(), StatusCode::OK);
        let after = project::load(&state.storage, pid).unwrap();
        assert_eq!(after["clips"][0]["cuts"], json!([[2.0, 3.0]]));
        assert_eq!(after["clips"][0]["cut_ranges_draft"], json!([]));
        // Waveform sumber hilang: 404 dengan path, bukan peaks palsu.
        let waveform = runtime.block_on(api_project_waveform(
            State(state.clone()),
            UrlPath(pid.to_string()),
            Query(HashMap::from([("n".to_string(), "100".to_string())])),
        ));
        assert_eq!(waveform.status(), StatusCode::NOT_FOUND);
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
