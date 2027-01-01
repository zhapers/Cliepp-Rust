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

## ADR-021: Wave 4 transkrip GGML — preset, VAD manual, custom lokal
Status: accepted (2026-12-31, preset disetujui Sul; turunan ADR-004)
Context: faster-whisper/CT2 tidak ada jalur Rust. Research
`research/whisper-rs.md`; spike wave 4 membuktikan `enable_vad`
bawaan lewat `state.full` diam-diam diabaikan (hasil identik
false/true pada audio senyap+ucapan+senyap), VAD manual
`WhisperVadContext` jalan (senyap 10 dtk = 0 segment).
Decision: `whisper-rs =0.16.0` CPU `default-features=false`.
Preset nama UI sama: low=`ggml-small.bin` (487.601.967 B, DTW Small),
medium=`ggml-large-v3-turbo-q8_0.bin` (874.188.075 B, DTW
LargeV3Turbo), best=`ggml-large-v3-turbo.bin` (1.624.555.275 B, DTW
LargeV3Turbo), semua dari HF resmi `ggerganov/whisper.cpp`; VAD
`ggml-silero-v6.2.0.bin` (885.098 B, `ggml-org/whisper-vad`) dibundel
zip portable di `models/`, fallback unduh terverifikasi. SHA-256 pin
dari LFS oid HF tree API (tabel research berisi SHA-1 40 hex, bukan
SHA-256). `size_mb` API = MiB (465,0/833,7/1549,3). Model di folder
`models/whisper` dalam data app (portable `.\data`) atau `whisper_dir`
pilihan user; cache HF hub CT2 lama tidak dipakai, env HF_* diabaikan.
Unduh `.part` + resume Range + verifikasi ukuran/SHA-256 + rename
atomic; cancel menyimpan `.part`. Custom HF/CT2 ditolak jujur di
inspect/select/download/delete; custom yang didukung = file `.bin`
GGML lokal (DTW ditebak dari nama file, tak dikenal fallback
token_timestamps). Nilai legacy preset CT2 (`small`, repo preset lama)
dipetakan ke preset GGML; `WHISPER_MODEL` kanonis = nama file GGML.
Transkrip: ffmpeg PCM f32 16 kHz mono filter `highpass+dynaudnorm`
untuk jalur penuh DAN range (asli range tanpa filter — penyatuan
sadar), VAD manual threshold 0,35/min-speech 120/min-silence 600/
pad 250/overlap 0,1 + stitch celah 0,1 dtk + remap timestamp kata,
beam 5, `no_context`, bahasa auto (`set_language(None)`, manual
id/en tersedia di API modul), DTW + `flash_attn=false` +
token_timestamps fallback, `suppress_nst=true` (paritas
faster-whisper), progress/abort callback, post-filter hallucination +
`_refine_segment_words` port persis. Context/state per job dilepas;
VAD context cache tepat satu entri karena `WhisperVadContext::new`
whisper-rs membocorkan CString path. Teks UI whisper diubah minimal
ke GGML (kartu preset/custom, EN+ID). Route jobs detail/cancel
di-wire sekalian (frontend polling unduhan membutuhkannya).
Consequences: Teks/timestamp model GGML tidak byte-sama CT2.
Audio tanpa speech = segment kosong + bahasa `und` (tidak ada deteksi
bahasa tanpa decode). Build Windows butuh CMake + libclang
(`LIBCLANG_PATH` di workflow salinan). Spike tiny (bukan preset):
ucapan flite 4,00 dtk tertranskrip persis, kata monoton, RSS
16.748 -> plateau 85.432 KB run 4-6 (arena allocator, bukan leak).

## ADR-022: Wave 5 visual — tier kualitas + model ONNX kustom user
Status: accepted + terimplementasi wave 5 (2026-12-31, keputusan Sul)
Context: face.py/background.py MediaPipe -> ONNX `ort` (ADR-005),
riset `research/ort-face-segmenter.md`.
Decision: Pilihan kualitas visual user Low/Standard, Medium, High
(nama tier konsisten preset whisper low/medium/best sebisa mungkin
tanpa ubah UI besar; default Medium; setting di prefs). Segmenter:
Low/Standard = PP-HumanSeg (~6,2 MB), Medium = u2netp (4,6 MB,
quality lama), High = MODNet (25,9 MB, tepi rambut paling rapi,
berat CPU). Model diunduh on-request per pilihan user, pin
ukuran+SHA-256, tidak dibundel semua. Face tracking: YuNet satu
model bawaan semua tier (~230 KB; beda hanya resolusi
input/sampling per tier bila perlu) — dinyatakan jujur di UI, bukan
tier palsu. User bebas memakai model sendiri: file `.onnx` lokal
pilihan user (face detector + segmenter), direferensikan di
`data/models/custom` dalam folder app (portable tetap `.\data`),
tier bawaan tetap ada, kustom = pilihan tambahan eksplisit, hash
file dicatat di prefs. Gerbang FORMAT keras: hanya file yang
benar-benar parse sebagai model ONNX (ekstensi + isi/protobuf ONNX)
yang bisa dimasukkan; `.exe`/`.zip`/`.py` di-rename `.onnx` DITOLAK
dengan pesan format yang diterima; wave 5 wajib test file rename
palsu ditolak. Di dalam format ONNX valid, pilihan user bebas:
peringatan jelas sumber tepercaya + konfirmasi eksplisit user
(checkbox/tombol "saya paham risikonya", do-with-your-own-risk),
lalu app tetap mencoba memakai model pilihan user. Validasi
signature input/output (YuNet-style face; mask 1-channel segmenter)
sifatnya memberi tahu risiko/ketidakcocokan, BUKAN gerbang larangan.
Hanya kegagalan teknis nyata (file tidak terbaca, ort menolak load,
output tidak bisa diinterpretasikan) yang membuat app error jelas +
tawarkan kembali model bawaan, tanpa crash dan tanpa mengunci
setting user. App tidak mengunduh model kustom dari URL sembarang
(file lokal pilihan user saja), tidak menjalankan kode model di
luar inferensi ort; batas format didukung ditulis apa adanya di
UI/docs, jangan janji semua model bisa.
Consequences: Wave 5 wajib benchmark tiap tier (ms/frame CPU +
contoh mask) agar pilihan user berdasarkan angka, bukan label.
Terukur wave 5 (lena 512x512, release, CPU VM): YuNet 6,70
ms/frame skor wajah 0,868, threshold dipilih 0,6 dari sweep
0,3-0,95 (0,9 nol wajah); Low 18,83, Medium 417,93, High 379,70
ms/frame; IoU mask Low-High 0,873, Medium (salient-object)
0,220/0,242 lawan tier orang. MODNet: bobot resmi ZHKKKe/MODNet
Apache-2.0, ekspor ONNX didistribusikan Xenova/modnet di
HuggingFace (bukan hosting penulis), byte dipin SHA-256
07c308cf... Binary ort pyke baseline x86-64-v3.

## ADR-023: Wave 6 render + u2netp dibuang, tier segmenter baru
Status: accepted + terimplementasi wave 6 (2026-12-31, keputusan Sul)
Context: Sul membuang u2netp total (Rust murni, tanpa Python
hybrid). Benchmark wave 5: u2netp 417,93 ms/frame, mask lena
10,3%, IoU 0,220/0,242 lawan tier orang — salient-object, bukan
khusus orang, paling lambat tapi hasil paling menyusut.
Decision: Tier segmenter disusun ulang: Low/Standard =
PP-HumanSeg DEFAULT, Medium = MODNet resolusi menengah (sisi
pendek 320), High = MODNet resolusi penuh (sisi pendek 512).
Medium+High satu file MODNet sama (25.888.640 B, SHA-256
07c308cf...), beda resolusi inferensi saja; unduh sekali untuk
dua tier. u2netp dihapus dari kode/UI/docs/pin download; sisa
string hanya alias migrasi prefs/meta lama (`quality`/nama lama
-> low) + sejarah ADR-022/MAP wave 5. Prefs lama tanpa
`tier_version` yang menunjuk medium/quality/nama lama dimigrasi
aman ke default low (test migrasi); medium eksplisit sesudah
`tier_version: 2` tetap medium; high/custom tetap. Default
cutout route = low (asli fast -> low). Model kustom .onnx DWYOR
+ gerbang format keras ADR-022 tetap; YuNet satu model face
tetap. Meta cutout menerima tier baru low/medium/high/custom
selain literal lama fast/quality (penyimpangan tercatat, sama
pola ADR-022). Render wave 6: gpu/export/vfx/reframe/fetch port
penuh; route gpu/detect/estimate/overlay-media/cutout/track-face
hidup; render route + import URL tetap wave 7 (pipeline).
yt-dlp 2026.12.12 + ffmpeg 9.1 essentials gyan.dev dipin
versi+SHA-256 di workflow salinan packaging, lisensi GPL masuk
zip portable `licenses/`, binary di `tools/`; update yt-dlp
hanya tombol eksplisit user. Workflow belum aktif (Sul yang
masukkan), CI belum terbukti jalan.
Consequences: Benchmark lena 512x512 release CPU VM: Medium
MODNet320 146,36 ms/frame mask 40,8%; High MODNet512 363,11
ms/frame mask 42,4%; IoU Medium-High 0,841; Low 20,45 ms/frame
mask 46,7%. Medium 2,5x lebih cepat dari High, mask nyaris sama.
Tradeoff ffmpeg essentials static besar (zip 119.467.219 B)
vs BtbN gpl-shared lebih kecil tapi hash pin belum diketahui;
keputusan ukuran zip perlu Sul sebelum rilis.

## ADR-024: Wave 7 pipeline+web, BtbN hash ketemu tapi essentials tetap, baseline CPU x86-64-v3
Status: accepted + terimplementasi wave 7 (2026-12-31, keputusan Sul)
Context: Sul minta cari pin hash resmi ffmpeg BtbN gpl-shared yang
lebih ramping dari essentials 119 MB, kualitas sama, cek kelengkapan
filter/encoder + render bukti. Baseline CPU x86-64-v3 diterima Sul.
Decision: Hash resmi BtbN KETEMU: release
`autobuild-2026-12-30-12-43`, asset
`ffmpeg-n9.1-69-g8cae55430e-win64-gpl-shared-9.1.zip`
94.266.003 B, SHA-256 resmi dari `checksums.sha256` release
`e1f910f2fd1c3ab3ba4f78238c3bdc8bdcc8884cd39cdce51318e905df32aaea`
(unduhan lokal cocok). Kelengkapan dari build Linux setara tag sama:
filter 72/72, encoder 9/9, muxer 10/10, decoder 8/8 yang Cliepp
pakai ada; render 9:16 bukti ulang jalan (1080x1920, 7,833 dtk,
7.811.797 B). TAPI subset yang benar-benar dikirim (ffmpeg+ffprobe+
7 DLL wajib, ffplay dibuang) compressed 80.129.118 B, LEBIH BESAR
dari subset essentials (ffmpeg+ffprobe static) 77.727.469 B
selisih +2.401.649 B; uncompressed BtbN 201.186.816 B lebih kecil
dari essentials 220.965.888 B. Zip sumber BtbN lebih kecil
25.201.216 B, zip portable akhir tidak lebih ramping. Maka
packaging TETAP essentials gyan.dev pin hash lama + lisensi GPL;
keputusan akhir ganti/tetap di Sul sebelum rilis (tradeoff: unduhan
sumber vs zip portable vs folder terpasang). Binary Windows tidak
bisa dieksekusi dari VM Linux: bukti = checksums resmi + isi zip +
build Linux setara, bukan eksekusi Windows.
Baseline CPU x86-64-v3 (2013+/Haswell/Ryzen, CPU tua bisa crash
fitur AI illegal instruction) dicatat README EN/ID +
`packaging/release-notes-draft.md`.
Wave 7: pipeline.rs port penuh + 32 route web sisa hidup (89/96);
sisa 501 hanya wave 8: 5 updater + dialog/open + reveal. Jobs queue
dua worker FIFO (main+track), antre maks 100/queue (429), registry
finished TTL 1 jam + simpan 50 terakhir, cancel AtomicBool +
graceful shutdown cancel_all. Dep baru 1: http-body (trait stream
file media/upload, sudah transitif axum).
Consequences: E2E VM import->SRT->analyze mock LLM lokal->render
9:16 caption+reframe 1080x1920 7,833 dtk 7.643.593 B h264+aac.
Replay HTTP 167/177 (baru 148-177: 27/30; gagal baru: wave asli
500 crash Linux, detail stderr ffmpeg beda, pesan hook-no-key
sengaja beda ADR-014). Differential pipeline 21/21. RSS render 10x:
20.060 -> plateau 48.468-48.588 KB. Obligations uncovered 1.131,
blocker lift 1.137, route matched tool 32/96, 0 waived/attested/
bound (angka tool tidak bergerak walau route hidup 89/96).

## ADR-025: Wave 8 shell+updater+CLI+packaging, publish ditahan redesign UI
Status: accepted + terimplementasi wave 8 (2026-12-31, keputusan Sul)
Context: Sisa 501 wave 7 = updater 5 route + dialog/open + reveal;
shell Tauri, CLI doctor/run penuh, portable+installer belum.
Sul menahan publish rilis: redesign UI dulu sebelum rilis.
Decision: Satu exe Tauri 2 (window external ke axum 127.0.0.1 port
bebas, socket ditahan, desktop.json), frontend `static/` UTUH dan
tetap folder terpisah di samping exe — redesign nanti mengganti isi
`static/` tanpa mengubah API/shell; keputusan visual tidak dikunci
wave ini. Jembatan tanpa IPC/capability: dialog HTTP + plugin
dialog Rust, drop event `clipx-drop` lama + highlight sintetis,
shim `window.pywebview` -> `POST /api/_shell/window` token acak
per-run (route ke-97 di luar inventaris 96). Single-instance
pertama, bind di dalam setup. Job Object KILL_ON_JOB_CLOSE|
BREAKAWAY_OK, reveal explorer breakaway. WebView2 dicek registry +
MessageBox + link resmi, tidak diinstall diam-diam.
Updater: repo default `zhapers/Cliepp-Rust` (repo lama
zhapers/Cliepp + Cliepp-Python tanpa token dimigrasi), token GitHub
enkripsi ganda `credentials.json` (plaintext lama di updater.json
dimigrasi sekali lalu dihapus; API has_token+hint), digest SHA-256
asset GitHub diverifikasi bila ada, ekstraksi zip anti zip-slip +
cap ukuran/jumlah, arsip sah = layout Rust (Cliepp.exe+static/),
apply Windows robocopy kecuali portable.txt/.env/data + verifikasi
+ relaunch. CLI doctor/run penuh + --json aditif (progres run
--json ke stderr, stdout satu objek); `app --headless` aditif
dev/replay, tanpa argumen exe frozen = app. Segment invalid: pesan
sama asli tanpa traceback Python.
Packaging: zip portable (exe+static+tools ffmpeg essentials
gyan.dev pin hash+lisensi GPL/yt-dlp pin+lisensi+VAD pin+
portable.txt+THIRD-PARTY+release notes) dan installer NSIS
TERPISAH (packaging/installer.nsi: Program Files, shortcut
opsional, autostart section /o default tidak, uninstaller resmi
tanya data default simpan, WebView2 dicek tidak diinstall
diam-diam). Data installer %LOCALAPPDATA%\clipx — nama folder lama
dipertahankan supaya data versi Python terbaca (menyimpang dari
tulisan ADR-015 "%LOCALAPPDATA%\Cliepp"; keputusan Sul bila mau
ganti+migrasi). Workflow salinan packaging/windows-portable.yml
memuat keduanya + update-manifest.json; BELUM aktif, Sul masukkan
ke .github/workflows/ sendiri. Publish rilis DITAHAN menunggu
redesign UI Sul: jangan tag/release sebelum itu.
Consequences: Route 96/96 fallback NOL. Windows/Tauri/NSIS/DPAPI/
ort statis belum terbukti sampai CI + PC Sul. Dialog video/sfx
kehilangan filter kedua "All files" (plugin tidak punya *.*).

## ADR-026: Installer saja, portable dibatalkan
Status: accepted (2026-12-31, keputusan eksplisit Sul: "kita ga
jadi pakai portable, installer aja")
Context: ADR-015/025 menyiapkan dua artefak terpisah (zip portable
+ installer NSIS). Sul membatalkan portable sebelum publish rilis;
publish tetap DITAHAN menunggu redesign UI.
Decision: Distribusi Windows hanya installer NSIS (Program Files,
shortcut opsional, uninstaller resmi, data %LOCALAPPDATA%\clipx,
autostart hanya centang eksplisit default tidak, tanpa service).
Jalur kode portable.txt dihapus: data selalu %LOCALAPPDATA%\clipx
(CLIPX_HOME hanya override dev/test). Workflow salinan diganti
nama packaging/windows-installer.yml, artefak hanya installer;
zip Cliepp-windows-update.zip adalah payload update internal
updater, BUKAN distribusi portable. Field API lama "portable"
tetap ada selalu false demi kompatibilitas bentuk respons.
Supersedes: bagian portable ADR-015 dan packaging ADR-025;
aturan installer/autostart/WebView2 ADR-015 tetap berlaku.
Consequences: README EN/ID, release notes, AGENTS, HANDOFF
installer saja. Estimasi ukuran zip portable wave 8 tidak lagi
relevan; ukuran installer baru terbukti CI pertama + PC Sul.

## ADR-027: Wave 9 redesign selesai, default Sul, instant clip wave 10
Status: accepted (2026-12-31, keputusan Sul)
Context: Redesign UI yang menahan publish (ADR-025) dikerjakan wave 9:
library folder/favorit/sampah/search, transkrip kanan pilih kata,
timeline video/caption/waveform. Backend route aditif di luar 96 route
asli (`rust/ROUTES.md`); frontend `static/wave9.js`+`wave9.css` di atas
frontend lama, kontrak persis backend, fallback lokal hanya bila
backend gagal dengan status jujur di UI.
Decision: Default Sul terkunci:
- Folder manual saja: user membuat/memindah sendiri, tanpa sortir
  otomatis. Favorit + sampah (`trashed_at`, bukan hapus) per
  project/clip; search nama/judul/kata transkrip.
- Tandai dulu: pilih kata -> PUT draft `cut-ranges` (belum
  memengaruhi export) -> POST `cut-ranges/apply` baru masuk
  `clip.cuts` yang dihormati render. Undo sesi memulihkan cuts persis.
- Instant clip masuk wave 10 (belum diimplementasikan wave 9) dengan
  default: buffer 60 detik, hotkey F8, tray opt-in dan default mati
  (tanpa tray/autostart diam-diam; konsisten ADR-015/026).
Publish rilis tetap DITAHAN sesudah wave 9: jangan tag/release
sebelum Sul bilang + CI Windows + tes PC lolos. Distribusi tetap
installer NSIS saja (ADR-026 tidak berubah, tidak ditimpa ADR ini).
Consequences: MAP/HANDOFF/AGENTS/README status wave 9 selesai,
instant clip wave 10, publish ditahan, installer saja. Wave 10
wajib menghormati default buffer/F8/tray di atas atau ADR baru.

## ADR-028: Wave 10 instant clip opt-in, publish tetap ditahan
Status: accepted (2027-01-01, keputusan Sul "Gas wave 10 instant clip")
Context: ADR-027 mengunci default buffer 60 detik, hotkey F8, tray
opt-in default mati. Rewarp (GPL) referensi ide/UX saja.
Decision: `instant.rs` + route aditif `/api/instant/*` + UI
`static/wave10.js/css`. Default MATI total. Capture Windows ffmpeg
`ddagrab` (DXGI) segment MP4 2 detik, encoder auto nvenc/qsv/amf
dari probe GPU fallback libx264, ring buffer cap keras durasi+byte
(RAM cap user), drop dihitung, F8 `RegisterHotKey` simpan clip ke
library wave 9, indikator REC selalu terlihat saat enabled.
Tray: tutup window menyembunyikan hanya bila enabled+tray opt-in;
tanpa itu shutdown penuh. Autostart registry Run hanya centang
eksplisit, default tidak; bukan service/task/daemon. Batas CPU =
threads+preset ffmpeg, bukan jaminan persen persis. Audio
sistem/mic track terpisah BELUM ter-wire v1 (status `audio_gap`
jujur); WGC + WASAPI spike PC Sul (research/instant-clip.md).
Consequences: Bukti VM synthetic lavfi: ring cap, save 6,0 dtk
h264+aac masuk library, test 125/125. Windows capture/hotkey/
tray/autostart/encode belum terbukti sampai CI + PC Sul. Publish
rilis tetap DITAHAN sampai itu lolos + Sul bilang.

## ADR-029: Child process tersembunyi, UAC tanpa PowerShell, RAM editor
Status: accepted (2027-01-01, laporan Sul popup cmd + UAC PowerShell
mencurigakan + RAM idle 200 MB/project 400-600 MB)
Decision: (1) Semua spawn console Windows lewat helper tunggal
`media::hidden_command` CREATE_NO_WINDOW; GPU detect registry
DriverDesc, bukan PowerShell CIM. (2) Updater apply tanpa PowerShell:
exe staged mode `--apply-update`, marker nonce sekali-pakai, hash
payload SHA-256, ShellExecuteExW runas, relaunch non-admin.
(3) Editor tidak menahan buffer video/DOM/cache tanpa cap: preload
metadata, src lazy+lepas, virtualisasi caption, chunk transcript,
cache eviction, payload list slim.
Consequences: Bukti VM test/clippy/fmt + soak plateau. Perilaku
Windows (popup hilang, UAC nama Cliepp, RAM WebView2 turun) belum
terbukti sampai CI windows-latest + tes PC Sul. Versi 0.1.14.
