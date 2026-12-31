//! Shell Tauri 2 (wave 8): window WebView2 membuka axum localhost.
//!
//! Frontend `static/` utuh tanpa ubah satu baris dan tetap folder
//! terpisah di samping exe, jadi redesign UI nanti tinggal mengganti
//! isi `static/` tanpa menyentuh API/shell (keputusan Sul: publish
//! rilis ditahan menunggu redesign). Semua jembatan di Rust:
//! dialog lewat HTTP `/api/dialog/open`, drop lewat event lama
//! `clipx-drop`, window control lewat shim `window.pywebview` yang
//! memanggil `/api/_shell/window` dengan token acak per-run.
//! Tanpa IPC/capability Tauri sama sekali (research/axum-tauri-shell.md).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tauri::{
    DragDropEvent, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent,
};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;

use crate::config::{self, Error, Result};

type ShutdownFn = Box<dyn FnOnce() + Send>;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// State shell yang dipegang axum: token `_shell`, handle Tauri
/// (diisi di `setup`), folder sfx terakhir (perilaku desktop.py).
pub struct ShellState {
    token: String,
    app: Mutex<Option<tauri::AppHandle>>,
    window: Mutex<Option<WebviewWindow>>,
    native: Mutex<Option<Window>>,
    last_sfx_dir: Mutex<Option<PathBuf>>,
    desktop: AtomicBool,
}

impl Default for ShellState {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellState {
    pub fn new() -> Self {
        ShellState {
            token: crate::pipeline::random_hex(24),
            app: Mutex::new(None),
            window: Mutex::new(None),
            native: Mutex::new(None),
            last_sfx_dir: Mutex::new(None),
            desktop: AtomicBool::new(false),
        }
    }

    pub fn token_ok(&self, given: Option<&str>) -> bool {
        given.is_some_and(|value| {
            value.len() == self.token.len()
                && value
                    .bytes()
                    .zip(self.token.bytes())
                    .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                    == 0
        })
    }

    pub fn is_desktop(&self) -> bool {
        self.desktop.load(Ordering::Relaxed)
    }

    fn set_handles(&self, app: tauri::AppHandle, window: WebviewWindow) {
        *self.window.lock().unwrap_or_else(|e| e.into_inner()) = Some(window);
        *self.app.lock().unwrap_or_else(|e| e.into_inner()) = Some(app);
        self.desktop.store(true, Ordering::Relaxed);
    }

    /// Window native ditangkap dari on_window_event (get_window
    /// Tauri hanya di feature unstable); perlu untuk resize drag.
    fn set_native(&self, window: Window) {
        *self.native.lock().unwrap_or_else(|e| e.into_inner()) = Some(window);
    }

    fn window(&self) -> Option<WebviewWindow> {
        self.window
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Padanan bridge `pywebview.api.win(action, edge)` desktop.py.
    /// Balasan `{"state": bool|null}`; shim mengembalikan `state`.
    pub fn window_action(&self, action: &str, edge: i64) -> Result<Value> {
        let Some(window) = self.window() else {
            return Err(Error::NotFound);
        };
        let state = match action {
            "state" => json!(window.is_maximized().unwrap_or(false)),
            "min" => {
                let _ = window.minimize();
                Value::Null
            }
            "max" => {
                if window.is_maximized().unwrap_or(false) {
                    let _ = window.unmaximize();
                } else {
                    let _ = window.maximize();
                }
                Value::Null
            }
            "close" => {
                let _ = window.close();
                Value::Null
            }
            "drag" => {
                let _ = window.start_dragging();
                Value::Null
            }
            "resize" => {
                if let Some(direction) = resize_direction(edge) {
                    if let Some(native) = self
                        .native
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                    {
                        let _ = native.start_resize_dragging(direction);
                    }
                }
                Value::Null
            }
            _ => return Err(Error::value(format!("unknown window action: {action}"))),
        };
        Ok(json!({"state": state}))
    }

    /// Dialog native per kind, filter persis desktop.py. `None` =
    /// user batal. Tanpa shell (headless) -> `Err(NotFound)` -> 404
    /// `desktop dialog unavailable`, sama asli.
    pub async fn pick_dialog(&self, kind: &str) -> Result<Option<PathBuf>> {
        let app = self
            .app
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or(Error::NotFound)?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let mut builder = app.dialog().file();
        if let Some(window) = self.window() {
            builder = builder.set_parent(&window);
        }
        if let Some((name, extensions)) = dialog_filter(kind) {
            builder = builder.add_filter(name, extensions);
            // Asli punya filter kedua "All files (*.*)" untuk
            // video/sfx; plugin dialog tidak punya padanan *.*
            // (research §3) — beda kecil tercatat untuk QC Windows.
        }
        if kind == "sfx" {
            let start = self
                .last_sfx_dir
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .or_else(|| {
                    let default = PathBuf::from(r"D:\.klipper_project\asset\SFX");
                    default.is_dir().then_some(default)
                });
            if let Some(dir) = start {
                builder = builder.set_directory(dir);
            }
        }
        if kind == "folder" {
            builder.pick_folder(move |path| {
                let _ = sender.send(path);
            });
        } else {
            builder.pick_file(move |path| {
                let _ = sender.send(path);
            });
        }
        let picked = receiver.await.ok().flatten();
        let path = picked.and_then(|file| file.into_path().ok());
        if kind == "sfx" {
            if let Some(parent) = path.as_ref().and_then(|p| p.parent()) {
                *self.last_sfx_dir.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(parent.to_path_buf());
            }
        }
        Ok(path)
    }

    /// Toast OS (plugin notification). Tanpa shell (headless) ->
    /// `Err(NotFound)` -> 404 `desktop notification unavailable`.
    pub fn notify(&self, title: &str, body: &str) -> Result<Value> {
        let app = self
            .app
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or(Error::NotFound)?;
        let title: String = title.chars().take(120).collect();
        let body: String = body.chars().take(300).collect();
        app.notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .map_err(|e| Error::Runtime(format!("notifikasi gagal: {e}")))?;
        Ok(json!({"shown": true}))
    }
}

/// Filter dialog per kind (ekstensi tanpa `*.`), persis desktop.py.
pub fn dialog_filter(kind: &str) -> Option<(&'static str, &'static [&'static str])> {
    match kind {
        "video" => Some(("Video", &["mp4", "mkv", "mov", "webm", "avi", "m4v"])),
        "cookies" => Some(("Cookies", &["txt"])),
        "image" => Some(("Image", &["png", "jpg", "jpeg", "webp"])),
        "srt" => Some(("Subtitles", &["srt"])),
        "sfx" => Some((
            "Sound",
            &[
                "wav", "mp3", "m4a", "aac", "ogg", "flac", "mp4", "mov", "mkv", "webm",
            ],
        )),
        "outro" => Some((
            "Outro",
            &[
                "mp4", "mkv", "mov", "webm", "avi", "m4v", "png", "jpg", "jpeg", "webp",
            ],
        )),
        _ => None,
    }
}

/// Kode HT Win32 10..17 -> arah resize Tauri (urutan app.js).
fn resize_direction(edge: i64) -> Option<tauri_runtime::ResizeDirection> {
    use tauri_runtime::ResizeDirection as Dir;
    Some(match edge {
        10 => Dir::West,
        11 => Dir::East,
        12 => Dir::North,
        13 => Dir::NorthWest,
        14 => Dir::NorthEast,
        15 => Dir::South,
        16 => Dir::SouthWest,
        17 => Dir::SouthEast,
        _ => return None,
    })
}

/// Shim `window.pywebview` + highlight drag sintetis. Token hanya
/// ada di sini; frontend lama tidak tahu endpoint `_shell`.
pub fn shim_script(token: &str) -> String {
    format!(
        r#"(function () {{
  if (location.hostname !== '127.0.0.1') return;
  var TOKEN = {token:?};
  window.pywebview = {{ api: {{
    win: function (action, edge) {{
      return fetch('/api/_shell/window', {{
        method: 'POST',
        headers: {{ 'Content-Type': 'application/json', 'X-Cliepp-Shell': TOKEN }},
        body: JSON.stringify({{ action: action, edge: edge || 0 }})
      }}).then(function (r) {{ return r.json(); }}).then(function (d) {{ return d.state; }});
    }},
    notify: function (title, body) {{
      return fetch('/api/_shell/notify', {{
        method: 'POST',
        headers: {{ 'Content-Type': 'application/json', 'X-Cliepp-Shell': TOKEN }},
        body: JSON.stringify({{ title: title, body: body }})
      }}).then(function (r) {{ return r.json(); }});
    }}
  }} }};
  var lastTarget = null;
  window.__clipxDrag = function (type, x, y) {{
    var el = document.elementFromPoint(x / window.devicePixelRatio, y / window.devicePixelRatio);
    if (type === 'dragleave' || !el) {{
      if (lastTarget) lastTarget.dispatchEvent(new DragEvent('dragleave', {{ bubbles: true }}));
      lastTarget = null;
      return;
    }}
    if (lastTarget && lastTarget !== el) {{
      lastTarget.dispatchEvent(new DragEvent('dragleave', {{ bubbles: true }}));
    }}
    lastTarget = el;
    el.dispatchEvent(new DragEvent(type, {{ bubbles: true }}));
  }};
  addEventListener('DOMContentLoaded', function () {{
    dispatchEvent(new Event('pywebviewready'));
  }});
}})();"#
    )
}

/// JS dispatch `clipx-drop` persis desktop.py; path di-escape JSON.
pub fn drop_script(paths: &[PathBuf]) -> String {
    let files: Vec<Value> = paths
        .iter()
        .map(|path| {
            json!({
                "name": path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                "pywebviewFullPath": config::path_str(path),
            })
        })
        .collect();
    format!(
        "window.dispatchEvent(new CustomEvent('clipx-drop', {{detail: {}}}))",
        json!({"files": files})
    )
}

/// Server yang sudah bind sebelum window dibuat (anti race port).
pub struct DesktopServer {
    pub port: u16,
    /// Cancel jobs + sinyal shutdown axum; tidak memblokir lama.
    pub shutdown: ShutdownFn,
}

/// Jalankan shell desktop. `start` dipanggil di dalam `setup`
/// (sesudah plugin single-instance menolak instance kedua), jadi
/// instance kedua tidak sempat bind port/menulis desktop.json.
pub fn run_desktop<F>(shell: Arc<ShellState>, start: F) -> u8
where
    F: FnOnce(Arc<ShellState>) -> Result<DesktopServer> + Send + 'static,
{
    if !ensure_webview2() {
        return 1;
    }
    contain_children();
    let start = Mutex::new(Some(start));
    let shutdown: Arc<Mutex<Option<ShutdownFn>>> = Arc::new(Mutex::new(None));
    let shutdown_setup = shutdown.clone();
    let shutdown_event = shutdown.clone();
    let shell_setup = shell.clone();
    let shell_event = shell.clone();
    let result = tauri::Builder::default()
        // Single-instance pertama: instance kedua fokuskan window
        // yang ada lalu keluar sebelum setup (research §6).
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            let start = start
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .expect("setup sekali");
            let server = start(shell_setup.clone()).map_err(|error| error.to_string())?;
            *shutdown_setup.lock().unwrap_or_else(|e| e.into_inner()) = Some(server.shutdown);
            let url: tauri::Url = format!("http://127.0.0.1:{}/?v={VERSION}", server.port)
                .parse()
                .map_err(|error| format!("{error}"))?;
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Cliepp")
                .inner_size(1280.0, 820.0)
                .min_inner_size(720.0, 600.0)
                .maximized(true)
                .decorations(false)
                .initialization_script(shim_script(&shell_setup.token))
                .on_navigation(|url| {
                    if url.host_str() == Some("127.0.0.1") {
                        true
                    } else {
                        // Link eksternal: browser sistem, bukan ganti app.
                        if matches!(url.scheme(), "http" | "https") {
                            open_external(url.as_str());
                        }
                        false
                    }
                })
                .build()?;
            shell_setup.set_handles(app.handle().clone(), window);
            Ok(())
        })
        .on_window_event(move |window, event| {
            shell_event.set_native(window.clone());
            match event {
                WindowEvent::DragDrop(drag) => {
                    let Some(webview) = shell_event.window() else {
                        return;
                    };
                    match drag {
                        DragDropEvent::Enter { position, .. } => {
                            let _ = webview.eval(format!(
                                "window.__clipxDrag && window.__clipxDrag('dragenter', {}, {})",
                                position.x, position.y
                            ));
                        }
                        DragDropEvent::Over { position } => {
                            let _ = webview.eval(format!(
                                "window.__clipxDrag && window.__clipxDrag('dragover', {}, {})",
                                position.x, position.y
                            ));
                        }
                        DragDropEvent::Leave => {
                            let _ = webview.eval(
                                "window.__clipxDrag && window.__clipxDrag('dragleave', 0, 0)",
                            );
                        }
                        DragDropEvent::Drop { paths, .. } => {
                            let _ = webview.eval(
                                "window.__clipxDrag && window.__clipxDrag('dragleave', 0, 0)",
                            );
                            if !paths.is_empty() {
                                let _ = webview.eval(drop_script(paths));
                            }
                        }
                        _ => {}
                    }
                    let _ = window;
                }
                WindowEvent::CloseRequested { api, .. } => {
                    // Tray opt-in eksplisit (ADR-028): tutup window
                    // menyembunyikan, perekam hidup; tanpa opt-in
                    // shutdown penuh, semua proses anak mati.
                    if instant_tray_enabled() {
                        api.prevent_close();
                        let _ = window.hide();
                    } else if let Some(shutdown) = shutdown_event
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take()
                    {
                        shutdown();
                    }
                }
                WindowEvent::Destroyed => {
                    if let Some(shutdown) = shutdown_event
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take()
                    {
                        shutdown();
                    }
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!());
    if let Some(shutdown) = shutdown.lock().unwrap_or_else(|e| e.into_inner()).take() {
        shutdown();
    }
    let _ = std::fs::remove_file(config::app_dir().join("desktop.json"));
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: shell desktop gagal: {error}");
            1
        }
    }
}

fn open_external(url: &str) {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = std::process::Command::new("explorer");
        command.arg(url).creation_flags(0x0800_0000 | 0x0100_0000);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    let _ = command.spawn();
}

/// Tampilkan file di file manager (padanan `_reveal` web.py).
/// Windows: `explorer /select,` + breakaway dari job object supaya
/// Explorer tidak ikut mati saat app ditutup.
pub fn reveal(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        let mut command = std::process::Command::new("explorer");
        command
            .arg("/select,")
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
        if command.spawn().is_err() {
            std::process::Command::new("explorer")
                .arg("/select,")
                .arg(path)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| Error::Runtime(format!("explorer {}: {e}", path.display())))?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let target = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.to_path_buf())
        };
        #[cfg(target_os = "macos")]
        let program = "open";
        #[cfg(not(target_os = "macos"))]
        let program = "xdg-open";
        std::process::Command::new(program)
            .arg(&target)
            .spawn()
            .map_err(|e| Error::Runtime(format!("{program} {}: {e}", target.display())))?;
        Ok(())
    }
}

/// WebView2 Runtime ada? (registry GUID resmi, persis desktop.py).
/// Di luar Windows selalu true (WebKitGTK/WKWebView sistem).
pub fn has_webview2_runtime() -> bool {
    #[cfg(not(windows))]
    {
        true
    }
    #[cfg(windows)]
    {
        if let Ok(dir) = std::env::var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER") {
            if !dir.trim().is_empty() && Path::new(dir.trim()).is_dir() {
                return true;
            }
        }
        windows_impl::webview2_registered()
    }
}

fn ensure_webview2() -> bool {
    if has_webview2_runtime() {
        return true;
    }
    #[cfg(windows)]
    {
        // Komponen sistem Microsoft: dinyatakan jujur + link resmi,
        // tidak pernah diinstall diam-diam (ADR-015).
        eprintln!(
            "error: Microsoft Edge WebView2 Runtime missing \
             (https://go.microsoft.com/fwlink/p/?LinkId=2124703)"
        );
        if windows_impl::ask_open_webview2_download() {
            open_external("https://go.microsoft.com/fwlink/p/?LinkId=2124703");
        }
    }
    false
}

/// Job Object KILL_ON_JOB_CLOSE|BREAKAWAY_OK: tutup/crash app =
/// semua child (ffmpeg/yt-dlp) mati. Handle sengaja ditahan
/// seumur proses (OnceLock), pola desktop.py + bootstrap Rust.
fn contain_children() {
    #[cfg(windows)]
    windows_impl::contain_children();
}

#[cfg(windows)]
mod windows_impl {
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_SZ,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_ICONWARNING, MB_YESNO,
    };

    static JOB: OnceLock<usize> = OnceLock::new();

    pub fn contain_children() {
        if JOB.get().is_some() {
            return;
        }
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                eprintln!(
                    "warning: child process containment unavailable: {}",
                    std::io::Error::from_raw_os_error(GetLastError() as i32)
                );
                return;
            }
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            ) != 0
                && AssignProcessToJobObject(job, GetCurrentProcess()) != 0;
            if !ok {
                eprintln!(
                    "warning: child process containment unavailable: {}",
                    std::io::Error::from_raw_os_error(GetLastError() as i32)
                );
                CloseHandle(job);
                return;
            }
            // Ditahan seumur proses: menutup handle = bunuh diri+child.
            let _ = JOB.set(job as usize);
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn webview2_registered() -> bool {
        const GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
        let locations: [(HKEY, String); 3] = [
            (
                HKEY_LOCAL_MACHINE,
                format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{GUID}"),
            ),
            (
                HKEY_CURRENT_USER,
                format!(r"Software\Microsoft\EdgeUpdate\Clients\{GUID}"),
            ),
            (
                HKEY_LOCAL_MACHINE,
                format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{GUID}"),
            ),
        ];
        for (hive, subkey) in locations {
            unsafe {
                let mut key: HKEY = std::ptr::null_mut();
                if RegOpenKeyExW(hive, wide(&subkey).as_ptr(), 0, KEY_READ, &mut key) != 0 {
                    continue;
                }
                let mut kind: u32 = 0;
                let mut buffer = [0u16; 64];
                let mut size = (buffer.len() * 2) as u32;
                let status = RegQueryValueExW(
                    key,
                    wide("pv").as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    buffer.as_mut_ptr() as *mut u8,
                    &mut size,
                );
                RegCloseKey(key);
                if status == 0 && kind == REG_SZ {
                    let version = String::from_utf16_lossy(&buffer)
                        .trim_end_matches('\0')
                        .trim()
                        .to_string();
                    if !version.is_empty() && version != "0.0.0.0" {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn ask_open_webview2_download() -> bool {
        let text = wide(
            "Cliepp membutuhkan Microsoft Edge WebView2 Runtime untuk berjalan di \
             Windows 10/11.\n\nKomponen ini belum terdeteksi di perangkat Anda. \
             Buka halaman unduhan resmi Microsoft WebView2 sekarang?",
        );
        let title = wide("Cliepp — WebView2 Runtime Diperlukan");
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONWARNING,
            ) == IDYES
        }
    }

    // HANDLE dipakai tipe di atas supaya import tidak yatim di
    // konfigurasi fitur windows-sys yang berbeda.
    #[allow(dead_code)]
    fn _handle_type(_: HANDLE) {}
}

/// Tray hanya bila user mengaktifkan instant clip + tray di settings.
fn instant_tray_enabled() -> bool {
    let path = config::app_dir().join("instant.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    value.get("enabled").and_then(Value::as_bool) == Some(true)
        && value.get("tray").and_then(Value::as_bool) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_dialog_persis_asli() {
        assert_eq!(
            dialog_filter("video").unwrap().1,
            ["mp4", "mkv", "mov", "webm", "avi", "m4v"]
        );
        assert_eq!(dialog_filter("cookies").unwrap().1, ["txt"]);
        assert_eq!(dialog_filter("folder"), None);
        assert!(resize_direction(10).is_some());
        assert!(resize_direction(17).is_some());
        assert!(resize_direction(9).is_none());
    }

    #[test]
    fn shim_dan_drop_aman() {
        let shim = shim_script("tok123");
        assert!(shim.contains("X-Cliepp-Shell"));
        assert!(shim.contains("pywebviewready"));
        assert!(shim.contains("__clipxDrag"));
        let script = drop_script(&[PathBuf::from(r"D:\Video Saya\a'b.mp4")]);
        assert!(script.contains("clipx-drop"));
        assert!(script.contains("pywebviewFullPath"));
        // Path ter-escape JSON, kutip tunggal tidak memutus string JS.
        assert!(script.contains(r#"a'b.mp4"#));
        let shell = ShellState::new();
        assert!(!shell.token_ok(Some("salah")));
        assert!(!shell.is_desktop());
    }
}
