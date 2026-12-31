# Keputusan porting Cliepp-Python -> Rust

Sumber: persetujuan Sul 2026-12-31 atas semua rekomendasi (Q1-Q7), plus
turunan langsung dari fakta kode/pelajaran GT-Review. Yang belum disetujui
Sul tidak ada di sini; itu open questions di `MAP.md`.

## ADR-001: Tauri 2 + axum localhost, frontend lama utuh
Status: accepted (2026-12-31)
Context: App asli = FastAPI 96 route + pywebview (WebView2) + frontend statis
14.731 baris JS yang fetch `/api/...` dan `/media/...`. rust-anything:
fastapi/starlette/uvicorn tanpa crate setara, unit `clipx/` blocked.
Decision: Shell Tauri 2 membuka server lokal Rust (axum, 127.0.0.1) yang
melayani API yang sama persis; `clipx/static/` dipakai utuh tanpa diubah,
tidak dicopy ke crate.
Consequences: Route adalah kontrak; perubahan JS hanya bila jembatan shell
memaksa (drag-drop path, dialog, titlebar `window.pywebview.api.win`) dan
itu dicatat per kasus. Taste/Impeccable tidak dipakai selama UI dipertahankan.

## ADR-002: Paritas fitur penuh, check.py jadi test
Status: accepted (2026-12-31)
Context: `clipx/` 10.321 baris, `check.py` 4.582 baris berisi 45 fungsi
`test_*` (main menjalankan subset). Fitur: AI clips, transkrip, face
tracking, background removal, timeline, updater, CLI doctor/run/app.
Decision: Semua fitur diport. `check.py` tidak diport baris per baris;
kasusnya menjadi test Rust + replay kasus terekam.
Consequences: Obligations ledger rust-anything menghitung export check.py
sebagai kewajiban; mempersempit scope ledger adalah keputusan Sul terpisah
(open question MAP), bukan waive sepihak.

## ADR-003: Bar kesetaraan data + API, render setara visual
Status: accepted (2026-12-31)
Context: Data user lama di disk (project.json, settings, .env, renders)
harus tetap terbaca. Output video ffmpeg tidak bisa byte-identical.
Decision: Format file project/settings/data lama kompatibel, respons API
sama bentuknya (termasuk urutan key JSON dan teks `detail` error), hasil
render setara visual. Help/error CLI sama teks + exit code.
Consequences: Replay CLI/HTTP dibandingkan persis; render dibandingkan
visual/struktural (durasi, stream, frame contoh), bukan hash file.

## ADR-004: faster-whisper -> whisper.cpp via whisper-rs
Status: accepted (2026-12-31)
Context: faster-whisper = CTranslate2, tidak ada jalur Rust murni. Preset
asli: small, large-v3-turbo int8, large-v3-turbo; custom HF CT2 didukung
asli. Detail riset: `research/whisper-rs.md`.
Decision: whisper-rs (whisper.cpp), preset sama nama, model GGML diunduh
ulang, model custom format CT2 tidak didukung lagi.
Consequences: Folder model lama tidak terpakai versi Rust; UI model harus
menjelaskan unduh ulang. Word timestamps dari token timestamps + DTW.

## ADR-005: MediaPipe -> ONNX via ort
Status: accepted (2026-12-31)
Context: face.py pakai BlazeFace short-range tflite; background.py pakai
selfie segmenter tflite + u2netp.onnx via onnxruntime. Riset:
`research/ort-face-segmenter.md`.
Decision: Deteksi wajah + segmentasi lewat model ONNX di crate `ort`;
u2netp.onnx tetap. Model pengganti konkret dipilih dari riset, bukan asal.
Consequences: onnxruntime DLL ikut bundel portable; akurasi tracking
dibuktikan kasus video nyata, bukan klaim.

## ADR-006: yt-dlp + ffmpeg binary eksternal dibundel
Status: accepted (2026-12-31)
Context: fetch.py import yt_dlp sebagai library; ffmpeg/ffprobe sudah
subprocess. Tidak ada padanan Rust layak untuk yt-dlp. Riset lisensi/bundel:
`research/font-and-bundling.md`.
Decision: yt-dlp.exe + ffmpeg/ffprobe binary eksternal di folder portable,
dipanggil subprocess, ditemukan relatif exe (bukan CWD).
Consequences: Lisensi GPL ffmpeg/yt-dlp exe wajib disertakan di zip
(gap yang sudah ada di build sekarang, lihat riset). Update yt-dlp hanya
aksi eksplisit user.

## ADR-007: Windows portable, GitHub Actions, repo Cliepp-Rust
Status: accepted (2026-12-31)
Context: Rilis asli folder portable Windows; VM Muse Linux menghasilkan
binary Linux. Muse GitHub App tidak bisa create repo / push workflow.
Decision: Target folder portable Windows, `.exe` dibangun GitHub Actions,
repo baru `Cliepp-Rust` private dibuat Sul nanti (bukan wave 0), Muse
mengisi. Exe unsigned, SmartScreen dijelaskan ke Sul.
Consequences: CI hijau bukan bukti Windows jalan; bukti = Sul menjalankan
zip portable di PC-nya. Workflow pertama masuk lewat browser/copy Sul,
salinannya disimpan di repo sebagai teks.

## ADR-008: Error dengan path + label versi/hash sejak awal
Status: accepted (2026-12-31, turunan pelajaran GT-Review)
Context: Bug os error 161 GT-Review: path `/D:/...` invalid + error tanpa
path + exe tanpa label versi = debug buta dua sesi.
Decision: Setiap error file menyertakan path persis; path native selalu
PathBuf join, tidak pernah prefix string; label `versi+git hash` tersedia
(header `x-cliepp-build`, baris pertama doctor/app, nanti UI shell).
Consequences: Bentuk path Windows (drive/UNC/verbatim/spasi/relatif) diuji
di wave yang menyentuh path, walau develop di Linux.

## ADR-009: Front door jujur, fallback 501 menyebut route
Status: accepted (2026-12-31, pilihan wave 0 terkecil yang jujur)
Context: Whole-app rust-anything menganjurkan front door + fallback ke
asli. Server Python asli tidak bisa jalan di VM (fastapi tidak terpasang,
tidak pip install tanpa izin) dan di PC Sul versi Rust menggantikan asli.
Decision: Route belum diport mengembalikan 501 JSON
`route belum diport ke Rust: METHOD /path (wave 0 skeleton)`. Proxy ke
server asli via env belum dibuat; ditinjau lagi wave 1 bila transisi
membutuhkannya.
Consequences: Fallback rate terukur dari inventaris route; app Rust belum
bisa dipakai kerja nyata sampai route inti terport. Tidak ada route yang
pura-pura jalan.

## ADR-010: Rekam HTTP asli dari venv terpisah
Status: accepted (2026-12-31, paket checkpoint wave 0)
Context: HTTP asli belum terekam wave 0 karena fastapi tidak ada di VM;
bentuk /api/config baru turunan handler.
Decision: Sul izinkan pip install fastapi+uvicorn+python-multipart di
venv terpisah (~/workspace/tools/cliepp-venv) khusus menjalankan server
asli dengan CLIPX_HOME sementara kosong untuk rekaman kasus.
Consequences: Venv itu alat rekam, bukan dependensi app Rust; tidak ada
kredensial nyata dipakai, env palsu/kosong saja.

## ADR-011: Scope obligations dipersempit ke clipx/
Status: accepted (2026-12-31, paket checkpoint wave 0)
Context: Ledger wave 0 menghitung 631 export check.py sebagai kewajiban
padahal ADR-002 menjadikannya test, bukan unit port.
Decision: rust/obligations-source.toml mempersempit scope ledger ke
clipx/ saja; check.py keluar hitungan. Bukan waive/attest/bind.
Consequences: Angka blocker turun karena scope, bukan karena kasus
bertambah; laporkan apa adanya tiap checkpoint.

## ADR-012: CLI --json aditif
Status: accepted (2026-12-31, paket checkpoint wave 0)
Context: Usulan CLI-DESIGN wave 0, pola GT-Review/CLI-Anything.
Decision: --json aditif untuk command yang wired: satu objek JSON di
stdout, mode default byte-identical asli, exit code sama, error JSON
{"state":"error","error":"<pesan sama>"}.
Consequences: Permukaan baru dirawat + didokumentasikan CLI-DESIGN.md;
help teks asli tidak berubah.

## ADR-013: Fallback 501 cukup, tanpa proxy Python
Status: accepted (2026-12-31, paket checkpoint wave 0; mengunci ADR-009)
Context: Open question proxy fallback ke server Python asli selama
transisi.
Decision: Tidak dibuat. Route belum terport tetap 501 JSON menyebut
route sampai wave-nya tiba.
Consequences: Fallback rate terukur dari ROUTES.md; app Rust belum
pengganti penuh sampai route inti selesai.

## ADR-014: Kredensial lokal enkripsi ganda, tanpa pengecualian localhost
Status: accepted (2026-12-31, aturan Sul)
Context: Sul: "data kredensial yang tersimpan di lokal itu harus di
enkripsi ganda", termasuk provider lokal Ollama/LM Studio/9Router.
Sebelumnya API key plaintext di .env.
Decision: Lapisan 1 XChaCha20-Poly1305 (data key acak 256-bit per
instalasi, nonce acak per secret, AAD mengikat nama field; nonce
192-bit aman diacak murni, pure-Rust). Lapisan 2 data key dibungkus
Windows DPAPI scope user; credentials.json berversi. Non-Windows dev:
file kunci terpisah 0600, diakui lebih lemah. Berlaku semua provider
+ field kredensial masa depan (cookie file path bukan isi cookie).
Tidak ada fallback plaintext: enkripsi/DPAPI gagal = simpan ditolak,
file lama utuh. .env lama dimigrasi sekali lalu baris key dihapus.
API/log hanya has_key + hint 4 terakhir.
Consequences: Folder portable pindah user/mesin Windows lain = key
tidak terbaca (harga DPAPI); pulih = hapus credentials.json, isi
ulang. Kode DPAPI cfg(windows) verifikasi via Actions + PC Sul.

## ADR-015: Portable sungguhan vs installer
Status: accepted (2026-12-31, aturan Sul)
Context: Sul pernah kena app klaim portable tapi menginstall sesuatu;
service masuk startup pada app portable tidak diterima.
Decision: PORTABLE: ekstrak, jalan, hapus folder = bersih total.
Dilarang menulis di luar folder: registry, %LOCALAPPDATA%/%APPDATA%,
shortcut, Windows service, scheduled task, Run/RunOnce, folder
Startup, autostart bentuk apa pun, daemon tertinggal. Semua data di
.\data. App ditutup = semua proses anak (ffmpeg/yt-dlp/server) mati.
WebView2 Runtime komponen sistem Microsoft dinyatakan jujur, tidak
diinstall diam-diam; user yang memutuskan install bila belum ada.
INSTALLER (NSIS Tauri, nanti): Program Files, shortcut opsional,
uninstaller resmi Windows, data %LOCALAPPDATA%\Cliepp terpisah;
autostart/service hanya centang eksplisit user (default tidak) dan
uninstaller menghapusnya; uninstall tanya data user hapus/simpan,
default simpan + path disebutkan.
Consequences: Audit path tulis tiap wave; zip portable wajib berisi
portable.txt; artefak portable vs installer terpisah di workflow.

## ADR-016: Memory leak diwaspadai
Status: accepted (2026-12-31, aturan Sul)
Context: App desktop jalan lama, render/transkrip buffer besar.
Decision: Setiap cache/queue batas ukuran + eviction; job selesai/
gagal dibersihkan registry sesudah TTL; cancel membunuh process tree
dan reap; buffer video/audio stream/drop eksplisit; session model
whisper/ort release saat idle/selesai; Box::leak/mem::forget dilarang
tanpa alasan tertulis; Rc/Arc cycle dilarang. Soak test RSS dilaporkan
angka + metode, tidak klaim "tidak leak" mutlak.
Consequences: Checklist audit tiap wave, terutama transcribe/face/
render (frame buffer, model session, ffmpeg pipe).

## ADR-017: Binary static .b64 + workflow copy + gitleaks
Status: accepted (2026-12-31, paket checkpoint wave 1)
Context: Snapshot push hanya teks; Muse tidak bisa push workflow.
Decision: woff2/png/ico sebagai .b64 sejajar hasil decode (ter-
gitignore), packaging/decode-assets.py stdlib round-trip sha256.
packaging/windows-portable.yml salinan workflow (portable zip +
secret-scan gitleaks push/PR) belum aktif sampai Sul masukkan ke
.github/workflows/ via browser. .gitignore diperkeras semua level
untuk kredensial termasuk ciphertext; CONTRIBUTING + hook pre-commit.
Consequences: CI belum jalan; perlindungan lokal hook + scan manual.

## ADR-018: Obligations kasus satu lokasi + numpy venv rekam
Status: accepted (2026-12-31, paket checkpoint wave 1)
Context: Kasus HTTP di Cliepp-Rust tidak terhitung tool; sfx butuh
numpy untuk rekam bentuk sukses.
Decision: rust/obligations.py men-stage clipx asli + kasus terkonversi
format tool, angka apa adanya tanpa waive/attest/bind. numpy 2.6.0
ditambah venv rekam terpisah, data sementara tanpa key.
Consequences: Blocker 1.146 wave 2 (route matched 23/96 di tool;
route ter-wire nyata 38/96, beda definisi dicatat MAP).

## ADR-019: Struktur repo rapi terkunci
Status: accepted (2026-12-31, aturan Sul)
Context: Repo publik, kontributor + AI desktop Sul membaca struktur.
Decision: Root hanya README EN/ID, AGENTS, CONTRIBUTING, .gitignore,
.gitleaks.toml; assets/, static/ (fonts/ di dalam), rust/ (app,
app-cases, research, dokumen MAP/DECISIONS/dkk), packaging/. Modul
Rust per domain di rust/app/src/. Tidak ada file nyasar/folder kosong.
Consequences: File baru masuk folder yang sudah ada; AGENTS.md peta.

## ADR-020: HTTP client ureq + HTTPS wajib kecuali localhost + teks UI kredensial
Status: accepted (2026-12-31, wave 3; teks UI izin Sul)
Context: llm.py butuh HTTP client; key dari enkripsi ganda ADR-014
hanya boleh ke base URL pilihan user. Asli menerima http:// apa pun
dan teks UI lama menyebut key disimpan di .env (salah sejak ADR-014).
Decision: ureq =3.5.2 (default-features false, rustls+gzip), blocking
di spawn_blocking/thread pipeline, Agent per panggilan chat (pool
dipakai ulang antar fallback, dibuang sesudahnya), body respons
dibatasi 4 MiB, redirect maks 10, timeout global eksplisit. HTTPS
wajib kecuali localhost/127.0.0.1/[::1] sebelum key dikirim;
penyimpangan sadar dari asli demi kredensial tidak jalan plaintext.
Key tidak pernah log/Debug/argumen CLI, diredact dari error.
Teks UI minimal EN+ID: ".env" -> "terenkripsi di perangkat ini" /
"stored encrypted on this device" (static/index.html + i18n-en.js
saja; hash berubah hanya dua file itu).
Consequences: Provider http non-localhost ditolak dengan pesan jelas;
localhost (Ollama/LM Studio/9Router lokal) tetap jalan dan key-nya
tetap terenkripsi ganda tanpa pengecualian.
