# Shell Tauri 2 + axum — riset wave 0

Sumber primer saja: docs resmi Tauri, docs.rs. Tanggal cek: 2026-12-31.
Versi saat cek: `tauri` 2.13.x, `tauri-plugin-dialog` 2.9.0, `tauri-plugin-single-instance` 2.5.5
(https://tauri.app/release/), `axum` 0.8.9, `tower-http` 0.7.x.
Plugin dialog + single-instance butuh Rust ≥1.94 (https://tauri.app/plugin/dialog/).

## Kondisi asli (yang harus ditiru)

- `clipx/desktop.py`: bind `127.0.0.1:0`, socket ditahan (anti race port), uvicorn di thread,
  tulis `APP_DIR/desktop.json` {pid,port,url}, hapus saat exit. Window 1280×820, min 720×600,
  maximized, frameless custom (titlebar web = caption; drag/snap/resize native Win32).
  Cek WebView2 via registry GUID `{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` + MessageBox +
  link unduhan. Job Object `KILL_ON_JOB_CLOSE|BREAKAWAY_OK`, handle ditahan seumur proses.
  Exit: `cancel_all_jobs()` → `server.should_exit` → join 5 detik.
- Drop: pywebview DOM handler → `run_js` dispatch
  `CustomEvent('clipx-drop', {detail:{files:[{name, pywebviewFullPath}]}})`.
  Frontend (`views.js:944`) ambil `files[0].pywebviewFullPath` → `importPath()`.
  Highlight: handler HTML5 `dragenter/dragover/dragleave/drop` di elemen drop;
  `drop` hanya upload bila `!CONFIG.desktop`.
- Dialog: **bukan** JS bridge. Frontend POST `/api/dialog/open {kind}` →
  `web.open_dialog` (closure di desktop.py) → pywebview `create_file_dialog`.
  Kind: `video|cookies|image|folder|srt|sfx|outro`, single-select, filter per kind,
  `sfx` ingat folder terakhir (default `D:\.klipper_project\asset\SFX`).
  Tanpa desktop: 404, frontend fallback (input file / ketik path).
  `/api/config.desktop = open_dialog is not None`.
- Satu-satunya JS bridge: `app.js:182` dengar `pywebviewready`, pakai
  `window.pywebview.api.win(action, edge)` → Promise. Action: `state|drag|resize|min|max|close`,
  edge = kode HT Win32 10–17. Tanpa event itu: `frameless` tidak aktif, `#winctl` tetap hidden.
- `web.py`: 96 route, `StaticFiles` di `/static`, `/` = index.html `Cache-Control: no-cache`.
  `/media/...` semua `FileResponse` (source, thumb, strip + header `X-Strip-*`, overlay,
  renders `video/mp4` + `?download=1` filename). Upload: satu route multipart
  `POST /api/projects/upload`, field `video`, stream ke file, suffix disanitasi.
  **Tidak ada SSE/WebSocket** — progress polling `GET /api/jobs[/{id}]`.
  Guard `_local_only`: Host harus loopback, Origin (bila ada) harus sama persis, untuk `/api/`+`/media/`.
  `/api/reveal`: spawn `explorer /select,` dengan `CREATE_BREAKAWAY_FROM_JOB` bila job aktif.

## 1. Window utama = URL eksternal localhost

`WebviewUrl::External(Url)` memang untuk URL http/https di luar asset protocol
(https://docs.rs/tauri/2.0.6/tauri/enum.WebviewUrl.html). Window dibuat manual di `setup()`
setelah axum bind, bukan dari `app.windows[]` di `tauri.conf.json` (port acak tidak diketahui
saat compile). `frontendDist` tetap perlu ada untuk bundler; arahkan ke folder static yang sama,
tapi tidak pernah dimuat lewat `tauri://`.

```rust
let url: tauri::Url = format!("http://127.0.0.1:{port}/?v={VERSION}").parse().unwrap();
WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
    .title("Cliepp")
    .inner_size(1280.0, 820.0)
    .min_inner_size(720.0, 600.0)
    .maximized(true)
    .decorations(false)
    .initialization_script(SHIM)   // lihat §2/§3
    .on_navigation(|u| u.host_str() == Some("127.0.0.1")) // kunci navigasi ke server sendiri
    .build()?;
```

Urutan start meniru desktop.py: bind `std::net::TcpListener` `127.0.0.1:0` **sebelum**
`Builder::run`, ambil port, tahan socket, konversi ke tokio (`set_nonblocking(true)` +
`tokio::net::TcpListener::from_std`) di thread server. Tidak ada race cari-port-bebas,
tidak ada bentrok port. Tulis `desktop.json` sama persis, hapus saat exit.

### CSP & capabilities untuk origin localhost

- Halaman `http://127.0.0.1:PORT` adalah **remote origin** bagi Tauri. Default: API Tauri
  hanya untuk kode bundled; remote hanya bisa akses command bila capability memberi
  `remote: { urls: [...] }` (https://v2.tauri.app/reference/acl/,
  https://tauri.app/reference/acl/capability/). Custom command dari remote origin juga
  kena ACL sejak perbaikan keamanan 2.11.1 (https://tauri.app/release/tauri/all-versions/).
- Rekomendasi: **jangan pakai IPC sama sekali**. Dialog lewat HTTP (§3), drop + window
  control lewat shim/`eval` (§2). Maka tidak perlu capability file, tidak perlu
  `withGlobalTauri`, permukaan serangan IPC = nol. Ini juga menghindari pola URLPattern
  untuk port acak (`http://127.0.0.1:*` belum terverifikasi sintaksnya di docs).
- `app.security.csp` di `tauri.conf.json` hanya diinjeksi ke aset bundled, bukan ke respons
  HTTP axum (header Tauri hanya untuk respons protocol Tauri:
  https://tauri.app/security/http-headers/). CSP halaman = tanggung jawab axum bila mau
  pasang header sendiri; frontend lama tidak mengasumsikannya, jangan pasang yang ketat
  tanpa uji (inline style/script mungkin dipakai). `initialization_script` dan `eval`
  diinjeksi native oleh webview, tidak diblokir CSP halaman.
- Plugin dialog/drag-drop **tetap jalan** di halaman remote-localhost karena keduanya
  digerakkan dari sisi Rust (`app.dialog()`, `WindowEvent::DragDrop`), bukan dari JS.
  Yang tidak jalan tanpa capability hanyalah pemanggilan plugin dari JS
  (`window.__TAURI__.dialog.open()` dsb.) — memang tidak dibutuhkan.

## 2. Drag-drop Explorer → frontend lama, nol ubah JS

Rust: `Builder::on_window_event` terima `WindowEvent::DragDrop(DragDropEvent::…)`;
varian `Enter{paths,position}`, `Over{position}`, `Drop{paths,position}`, `Leave`,
paths = `Vec<PathBuf>` absolut (https://docs.rs/tauri/2.13.0/tauri/enum.DragDropEvent.html).
`dragDropEnabled` biarkan default `true` — handler native inilah yang memberi path;
mematikannya (`disable_drag_drop_handler()`) mengembalikan HTML5 DnD tapi path hilang
(https://tauri.app/reference/javascript/api/namespacewebview/).

Konsekuensi: event HTML5 `dragenter/dragover/drop` **tidak** sampai ke halaman.
Jembatan terkecil, dua lapis, keduanya di Rust:

1. `Drop` → `window.eval(...)` dispatch event yang persis sama dengan desktop.py.
   Payload diserialisasi `serde_json` (escaping path Windows aman):

   ```rust
   let files: Vec<_> = paths.iter().map(|p| serde_json::json!({
       "name": p.file_name().unwrap_or_default().to_string_lossy(),
       "pywebviewFullPath": p.to_string_lossy(),
   })).collect();
   let js = format!("window.dispatchEvent(new CustomEvent('clipx-drop',{{detail:{}}}))",
                    serde_json::json!({"files": files}));
   let _ = window.eval(&js);
   ```

   Frontend langsung `importPath()` file pertama — perilaku identik, termasuk
   multi-file hanya diambil pertama.
2. Highlight `over`: `Enter/Over/Leave` → `eval` panggil fungsi shim
   `window.__clipxDrag(type, x, y)` (didefinisikan `initialization_script`, §3).
   Shim bagi koordinat fisik dengan `devicePixelRatio`, `document.elementFromPoint`,
   dispatch `DragEvent('dragenter'|'dragover'|'dragleave', {bubbles:true})` ke elemen itu;
   handler lama di elemen drop yang menambah/menghapus class `over`. Shim lacak target
   terakhir agar `dragleave` terkirim saat keluar elemen. `Drop` juga bersihkan state
   (handler `clipx-drop` lama sudah `classList.remove("over")`).

Tidak ada perubahan JS yang tak terhindarkan. Catatan jujur: highlight sintetis ini
perlu uji di Windows asli (posisi fisik vs CSS pixel saat DPI scaling) — impor file
tidak bergantung padanya.

## 3. Dialog native + window control: shim pywebview

Dialog: pertahankan kontrak HTTP persis. Handler axum `POST /api/dialog/open`:

- State axum pegang `Arc<OnceLock<AppHandle>>` (diisi di `setup()`); belum terisi →
  404 `{"detail":"desktop dialog unavailable"}` seperti asli (mode headless tetap bisa).
  `/api/config.desktop` = handle sudah terisi.
- Panggil plugin dari Rust: `app.dialog().file().add_filter(name, &exts)
  .set_parent(&main_window)`, lalu `pick_file(cb)` / `pick_folder(cb)` non-blocking +
  `tokio::sync::oneshot` untuk menunggu hasil di handler async. Docs: varian
  `blocking_pick_*` tidak boleh di main thread; varian callback untuk konteks main thread
  (https://docs.rs/tauri-plugin-dialog/2.2.2/tauri_plugin_dialog/struct.FileDialogBuilder.html,
  https://tauri.app/plugin/dialog/). Alternatif `spawn_blocking(blocking_pick_file())`
  juga sah; callback+oneshot lebih ringan.
- Filter per kind salin persis dari desktop.py (ekstensi tanpa `*.`):
  video `mp4 mkv mov webm avi m4v` + "All files" — plugin tidak punya filter `*.*`
  eksplisit; filter kedua kosong tidak ada, jadi cukup satu filter video (user tetap bisa
  ganti tipe di dialog Windows? tidak — ini beda kecil dari asli, catat untuk QC).
  cookies `txt`; image `png jpg jpeg webp`; srt `srt`;
  sfx `wav mp3 m4a aac ogg flac mp4 mov mkv webm`; outro gabungan video+image;
  folder → `pick_folder`. `sfx`: `set_directory(last_dir)` + simpan parent hasil,
  state `Mutex<Option<PathBuf>>`, default folder lama bila ada.
- Balasan `{"path": "..."}` atau `{"path": null}` saat cancel — sama seperti asli.
  `FilePath::into_path()` untuk path desktop.
- Permission `dialog:allow-open` hanya perlu bila dipanggil dari JS; dari Rust tidak.
  Tetap daftarkan `.plugin(tauri_plugin_dialog::init())`.

Window control: satu-satunya bridge JS asli. Tiru dengan `initialization_script`
(runs sebelum HTML diparse, di semua navigasi — guard `location.host === '127.0.0.1'`):

```js
window.pywebview = { api: { win: (action, edge) =>
  fetch('/api/_shell/window', {method:'POST',
    headers:{'Content-Type':'application/json','X-Cliepp-Shell':TOKEN},
    body: JSON.stringify({action, edge})}).then(r => r.json()).then(d => d.state) } };
addEventListener('DOMContentLoaded', () =>
  dispatchEvent(new Event('pywebviewready')));
```

`app.js` mendaftar listener `pywebviewready` saat parse (script di akhir body, sebelum
`DOMContentLoaded`), jadi urutannya pas; `frameless` + `#winctl` + drag/resize aktif
tanpa ubah JS. Endpoint shell ini **route ke-97**, di luar 96 route API — setara bridge
pywebview lama yang juga di luar HTTP. Token acak per-run ditanam di shim dan dicek
server (hanya shim yang memanggilnya, frontend lama tidak tahu) agar proses lokal lain
tidak bisa menggerakkan window; guard Host/Origin `_local_only` tetap berlaku karena
prefix `/api/`.

Handler Rust memetakan action ke `WebviewWindow`: `state`→`is_maximized()`,
`min`→`minimize()`, `max`→toggle `maximize()/unmaximize()`, `close`→`close()`,
`drag`→`start_dragging()`, `resize`→`start_resize_dragging(dir)` dengan edge
10..17 → `West,East,North,NorthWest,NorthEast,South,SouthWest,SouthEast`.
Risiko yang harus diuji di Windows: `start_dragging` lewat roundtrip HTTP lokal —
tombol mouse harus masih tertekan saat perintah sampai (bridge pywebview lama juga
async, jadi paritasnya masuk akal, tapi belum terbukti). `decorations(false)` Tauri
tidak subclass Win32 seperti `_chrome()` asli; snap saat drag ke tepi dan shadow
window perlu verifikasi visual.

## 4. axum

- Static: `.nest_service("/static", ServeDir::new(static_dir))` (feature `fs`;
  Content-Type ditebak ekstensi, `..`/backslash ditolak 404 —
  https://docs.rs/tower-http/latest/tower_http/services/struct.ServeDir.html).
  Folder static dikirim sebagai resource bundle di samping exe (portable zip),
  resolve via `resource_dir`, fallback path dev `clipx/static`. `/` handler sendiri:
  `ServeFile::new(index.html)` + header `Cache-Control: no-cache`.
- `/media/...`: handler tetap validasi path seperti `web.py` (`_inside`, id regex,
  source hanya path tersimpan persis), lalu delegasikan ke
  `ServeFile::new(path)` / `new_with_mime(path, &mime)` dengan request asli diteruskan
  (`ServiceExt::oneshot`) agar header `Range` ikut. ServeDir/ServeFile dukung
  **single Range** (206) dan conditional request; multi-range default ditolak 416,
  aktifkan `.ignore_multi_range_requests(true)` agar jadi 200 full-body — WebView2
  `<video>` hanya minta single range untuk seek
  (https://docs.rs/tower-http/latest/tower_http/services/struct.ServeFile.html).
  Header tambahan (`X-Strip-Start/End`, `Content-Disposition` untuk `download=1`,
  `Cache-Control: no-store` branding) ditempel ke respons hasil ServeFile.
  Beda dari Starlette `FileResponse`: ETag/Last-Modified bisa beda format — replay
  test jangan kunci header itu.
- Upload: feature `multipart`, extractor `axum::extract::Multipart` (di atas `multer`),
  extractor terakhir; default limit body 2MB
  (https://docs.rs/crate/axum/latest/source/src/extract/multipart.rs) →
  route upload saja diberi `.layer(DefaultBodyLimit::disable())`.
  Loop `next_field()`, field `video`, tulis `field.chunk().await` per potong ke file
  (jangan `field.bytes()` — video besar masuk RAM), sanitasi suffix + tolak kosong
  persis `web.py`. `multer` langsung tidak perlu.
- SSE: tidak ada di asli, tidak usah dibuat. Polling jobs tetap.
- Shutdown: `axum::serve(listener, router).with_graceful_shutdown(rx)` dengan
  oneshot/watch; `WindowEvent::CloseRequested`/`Destroyed` → cancel jobs dulu,
  kirim sinyal shutdown, tunggu thread server maks 5 detik (paritas desktop.py).
  Koneksi `<video>` yang menggantung bisa menahan graceful shutdown — timeout itu wajib.
- Middleware `_local_only` direplikasi sebagai `axum::middleware::from_fn` untuk
  `/api/`+`/media/`: Host loopback, Origin sama persis bila ada, selain itu 403
  `{"detail":"API is only available from localhost"}`.

## 5. Kill-on-exit child (ffmpeg) di Windows

Port persis `_contain_children()` dengan crate `windows`
(fitur `Win32_System_JobObjects`, `Win32_System_Threading`, `Win32_Foundation`):

```rust
let job = CreateJobObjectW(None, None)?;
let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
info.BasicLimitInformation.LimitFlags =
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
SetInformationJobObject(job, JobObjectExtendedLimitInformation,
    &info as *const _ as *const _, size_of_val(&info) as u32)?;
AssignProcessToJobObject(job, GetCurrentProcess())?;
// handle sengaja dibocorkan (mem::forget / OnceLock): tutup = bunuh diri + semua child
```

Pola yang sama dipakai bootstrap Rust sendiri
(https://doc.rust-lang.org/1.91.1/nightly-rustc/src/bootstrap/utils/job.rs.html).
Assign diri sendiri di awal `main`, sebelum spawn ffmpeg/yt-dlp apa pun; semua child
otomatis masuk job. Gagal assign (sudah di job lain tanpa breakaway) → warning, jalan
terus, seperti asli. `/api/reveal` spawn `explorer` dengan
`CREATE_BREAKAWAY_FROM_JOB (0x0100_0000) | CREATE_NO_WINDOW` agar Explorer tidak ikut
mati — perlu `BREAKAWAY_OK` di atas. Lapis kedua: `tokio::process::Command::kill_on_drop(true)`
untuk child langsung saat cancel job (job object hanya jaring pengaman exit/crash).
Plugin opener (https://tauri.app/plugin/opener/) tidak dipakai: reveal butuh
`/select,` + breakaway, spawn manual lebih persis.

## 6. Jebakan

- **WebView2 tidak ada**: installer Tauri default `downloadBootstrapper` (unduh saat
  install, 0MB); `embedBootstrapper` +1.8MB; `offlineInstaller` +~127MB tanpa internet;
  `skip` = app tidak jalan bila runtime absen
  (https://tauri.app/distribute/windows-installer/). Tapi distribusi asli **portable zip**,
  tidak ada installer yang menjalankan bootstrapper → pertahankan cek registry +
  MessageBox + link unduhan dari desktop.py persis. Bila nanti ada installer NSIS,
  pakai `embedBootstrapper` minimal.
- **Single instance**: asli tidak punya (dua instance = dua server, dua window, data
  sama). Tambahkan `tauri-plugin-single-instance`, didaftarkan **pertama**, callback
  fokuskan window `main` (https://tauri.app/plugin/single-instance/). Tanpa JS API,
  tanpa capability. Instance kedua tidak boleh sempat bind port/mulai jobs — plugin
  menutupnya sebelum `setup` aplikasi berjalan normal; verifikasi urutan terhadap
  bind socket di `main` (bind setelah Builder, di `setup`, atau terima bind sesaat).
- **Port bentrok**: selesai dengan bind `:0` + socket ditahan. Jangan port tetap.
  `desktop.json` basi dari crash: tulis ulang tiap start, hapus saat exit bersih.
- **Unsigned/SmartScreen/antivirus**: exe unsigned hasil unduhan browser memicu
  SmartScreen; Windows 11 Smart App Control memblokir unsigned tanpa opsi izinkan
  per-app (https://tauri.app/distribute/sign/windows/). Kombinasi spawn ffmpeg +
  server localhost + Job Object rawan heuristik AV. Mitigasi: code signing
  (OV/Azure Key Vault per docs Tauri) untuk rilis publik; untuk portable zip,
  instruksi Unblock ZIP seperti hint crash asli. Jangan janji bebas warning tanpa signing.
- **Firewall**: bind hanya `127.0.0.1` — tidak ada listen eksternal; prompt firewall
  Windows umumnya tidak muncul untuk loopback, tapi verifikasi di mesin bersih.
- **Origin berubah tiap run** (port acak): localStorage/IndexedDB frontend tidak
  persisten antar-run — sama seperti asli (port acak juga), jadi bukan regresi;
  jangan simpan state penting di web storage.
- **Navigasi keluar**: link eksternal di UI akan mengganti halaman app bila tidak
  dicegah; `on_navigation` batasi ke `127.0.0.1:port`, URL lain buka di browser
  sistem (spawn `explorer`/opener dari Rust) — cek perilaku asli sebelum final.

## 7. Rekomendasi arsitektur shell

Satu proses, satu exe:

```
main()
 ├─ Job Object (Windows) assign diri sendiri
 ├─ bind 127.0.0.1:0, tahan socket, tulis desktop.json
 ├─ thread server: tokio runtime → axum (96 route + /static + /media + /api/_shell/window)
 │    state: AppHandle OnceLock, last_sfx_dir, jobs, shutdown oneshot
 └─ Tauri Builder (main thread)
      ├─ plugin single-instance (pertama) → fokus "main"
      ├─ plugin dialog
      ├─ setup: isi AppHandle, buat window External(localhost) frameless maximized
      │         + initialization_script shim (pywebview + __clipxDrag)
      └─ on_window_event: DragDrop → eval clipx-drop/highlight;
                          CloseRequested/Destroyed → cancel jobs → shutdown axum (≤5 dtk)
```

Frontend JS/CSS/HTML **utuh tanpa ubah satu baris**. Semua jembatan di Rust:
dialog via HTTP yang sudah ada, drop via `eval` event lama, window control via shim
`pywebview` di `initialization_script`. Tanpa IPC/capability sama sekali.

Dep minimal (di luar kebutuhan fitur lain):

```toml
tauri = "2.13"
tauri-plugin-dialog = "2.9"
tauri-plugin-single-instance = "2.5"
axum = { version = "0.8.9", features = ["multipart"] }
tower-http = { version = "0.7", features = ["fs"] }
tower = "0.5"            # ServiceExt untuk ServeFile oneshot
tokio = { version = "1", features = ["rt-multi-thread", "net", "sync", "time", "process", "fs"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
[target.'cfg(windows)'.dependencies]
windows = { version = "0.101", features = ["Win32_Foundation", "Win32_System_JobObjects", "Win32_System_Threading", "Win32_UI_WindowsAndMessaging"] } # https://docs.rs/crate/windows/latest/features
[build-dependencies]
tauri-build = "2"
```

Tidak perlu: plugin fs/shell/http/opener, `multer` langsung, SSE, asset protocol,
capability file. Verifikasi wajib di Windows asli sebelum klaim paritas:
drag highlight + drop path ber-spasi/Unicode, `start_dragging` via HTTP, snap/shadow
frameless, seek `<video>` Range, dialog filter "All files", WebView2 absen,
instance kedua, ffmpeg mati saat exe di-kill paksa.
