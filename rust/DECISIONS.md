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
