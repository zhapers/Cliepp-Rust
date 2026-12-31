# Peta porting Cliepp-Python -> Rust

Goal: app desktop Windows Cliepp versi Rust murni (Tauri 2 + axum localhost,
frontend lama utuh), paritas fitur penuh, installer NSIS saja (ADR-026).
Repo tujuan publish setelah checkpoint wave 0: https://github.com/zhapers/Cliepp-Rust
(dibuat Sul 2026-12-31, terverifikasi kosong branch main, PUBLIC —
keputusan final Sul 2026-12-31, menggantikan rekomendasi private Q7).
Repo Python asli tidak diubah; semua kerja wave 0 di `rust/`,
tanpa commit/push.

Asli: HEAD `cf1c833`, `clipx/` 10.321 baris (28 file), `check.py` 4.582,
frontend statis 14.731 baris JS, 96 route + 2 exception handler
(`ROUTES.md`). rust-anything analyze: satu unit `clipx/` blocked
(fastapi/starlette/uvicorn tanpa crate setara), shape server.

## Indeks ADR (`DECISIONS.md`)
- ADR-001 Tauri 2 + axum, frontend utuh
- ADR-002 paritas penuh, check.py jadi test
- ADR-003 data/API kompatibel, render setara visual
- ADR-004 whisper-rs/GGML, CT2 custom drop
- ADR-005 MediaPipe -> ONNX ort
- ADR-006 yt-dlp/ffmpeg binary eksternal
- ADR-007 portable Windows, Actions, repo Sul buat
- ADR-008 error+path, label versi/hash
- ADR-009 fallback 501 jujur
- ADR-010 rekam HTTP venv terpisah
- ADR-011 obligations scope clipx/
- ADR-012 CLI --json aditif
- ADR-013 501 cukup tanpa proxy
- ADR-014 kredensial enkripsi ganda, tanpa pengecualian localhost
- ADR-015 portable sungguhan vs installer, tanpa autostart/service
- ADR-016 memory leak diwaspadai
- ADR-017 binary static .b64 + workflow copy + gitleaks
- ADR-018 obligations kasus satu lokasi + numpy venv rekam
- ADR-019 struktur repo rapi terkunci
- ADR-020 ureq+rustls, HTTPS kecuali localhost, teks UI kredensial
- ADR-021 wave 4 GGML: preset/VAD manual/custom lokal, CT2 ditolak
- ADR-022 wave 5 visual: tier PP-HumanSeg/u2netp/MODNet, YuNet, ONNX kustom DWYOR + gerbang format
- ADR-023 wave 6 render + u2netp dibuang: Low PP-HumanSeg default, Medium MODNet 320, High MODNet 512
- ADR-024 wave 7 pipeline+web 89/96, BtbN hash ketemu tapi essentials tetap, baseline CPU x86-64-v3
- ADR-025 wave 8 shell+updater+CLI+packaging 96/96, publish ditahan redesign UI
- ADR-026 installer saja, portable dibatalkan
- ADR-027 wave 9 redesign selesai, default Sul (folder manual, tandai dulu), instant clip wave 10 buffer 60 dtk/F8/tray opt-in mati, publish ditahan

## Modul Python -> modul Rust + wave
Dependensi nyata antar modul (import relatif) menentukan urutan; modul
sirkular diport sebagai satu potong. Route web di-wire bertahap per wave
di front door yang sama, bukan menunggu wave web khusus.
Semua modul Rust hidup di crate `rust/app/src/` sebagai modul (ponytail,
pelajaran GT-Review: bukan crate per file), shell Tauri menyusul terpisah.

| Wave | Modul Python (baris) | Modul Rust | State |
|---|---|---|---|
| 0 | front door + CLI parse | `rust/app` (main.rs) | done 2026-12-31 |
| 1 core | config 580 + media 133 (sirkular), storage 837 + project 352 (sirkular) | config, media, storage, project | done 2026-12-31 |
| 1 core | route settings/storage/projects baca-tulis dasar, fonts | main.rs handler | done 2026-12-31, 20/96 route |
| 2 teks | hook 52, posts 69, sfx 218, ai_meta 416, captions 839, timeline 351, speakers 182 | hook, posts, sfx, ai_meta, captions, timeline, speakers, presets, credentials | done 2026-12-31, 38/96 route |
| 3 AI | llm 552 | llm (OpenAI-compatible, fallback model, usage) | done 2026-12-31, 40/96 route penuh |
| 4 transkrip | transcribe 704 | transcribe (whisper-rs, ADR-004/021) | done 2026-12-31, 48/96 route |
| 5 vision | face 692, background 227 | face, background (ort, ADR-005/022) | done 2026-12-31, 51/96 route |
| 6 render | gpu 104, export 85, vfx 173, reframe 1.188, fetch 64 | gpu, export, vfx, reframe, fetch (yt-dlp subprocess) | done 2026-12-31, 57/96 route |
| 7 pipeline+web sisa | pipeline 551, web 2.218 sisa route + jobs queue | pipeline, web lengkap | done 2026-12-31, 89/96 route |
| 8 shell | desktop 319, updater 551, cli 220 penuh | shell, updater, doctor/run penuh, NSIS (portable dibatalkan ADR-026) | done 2026-12-31, 96/96 route |
| 9 redesign | — (fitur baru) | library.rs + route aditif library/cut-ranges/waveform, static/wave9.js+wave9.css | done 2026-12-31, redesign selesai, publish tetap ditahan |
| 10 instant clip | — (fitur baru) | instant.rs ring buffer + ddagrab + hotkey F8 + UI wave10 (ADR-028) | done 2027-01-01, CI Windows hijau run 53018218438, PC belum terbukti |
| rilis 0.1.10 | — | bump versi, fix unduh YuNet Settings, timeline lama + transkrip wave9 dilipat, anti-tumpukan file updater, toast OS (tauri-plugin-notification) lewat `/api/_shell/notify` | terbit 2027-01-01 via run 53038814615 (commit a59d030), PC belum terbukti |

Catatan dependensi: captions->vfx dan vfx->reframe->captions sirkular;
bagian captions yang disentuh vfx/reframe mungkin harus naik wave.
pipeline menyentuh hampir semua modul, jadi paling akhir sebelum web sisa.
check.py: kasusnya jadi test per wave modul yang bersangkutan (ADR-002).

## Cakupan wave 0 (terukur)
- Route ter-wire nyata: `GET /`, `/static/*`, `GET /api/config`,
  `GET /api/projects` + `/api/renders` + `/api/jobs` keadaan kosong saja.
  4 dari 96 route handler (+ static mount); sisanya 501 menyebut route.
  Fallback rate route: 92/96 = 95,8% belum terport.
- CLI replay vs asli: 10/10 persis (help/version/error/exit code).
  doctor/run/app perilaku penuh belum terport (stub jujur).
- Rekaman: `app-cases/cli/` 12 kasus. HTTP asli tidak terekam: fastapi
  tidak ada di VM dan pip install dilarang wave ini; bentuk /api/config
  diturunkan dari handler + default modul, bukan rekaman HTTP.
- Obligations rust-anything: 1.237 blocker lift, 1.231 tanpa kasus
  (export 631 termasuk check.py, route 96, error-path 448, env 37,
  flag 16, command 3), 0 waived/attested/bound.

## Cakupan wave 1 (terukur 2026-12-31)
- Route ter-wire 20/96 (+static mount), fallback 76/96 = 79,2% 501.
- Rekaman HTTP asli 33 kasus (venv fastapi 0.170.8, CLIPX_HOME kosong)
  di app-cases/http/. Replay lawan Rust: 14/33 cocok persis (termasuk
  sha256 index dan storage modulo byte drive volatile); 3 kasus asli
  500 di Linux (config/fonts winreg) vs Rust 200; 14 kasus route belum
  terport 501; 2 kasus body 422 pydantic aproksimasi.
- cargo test 25/25, clippy -D warnings bersih, fmt bersih. Dep baru 0.
- Obligations scope clipx/ (ADR-011): 1.169 blocker, 1.163 tanpa kasus
  (export 583, error-path 431, route 96, env 34, flag 16, command 3),
  0 waived/attested/bound. Kasus HTTP di Cliepp-Rust belum terhitung
  tool (tool membaca app-cases di repo asli).
- static/ teks tervendor 11 file hash sama; binary woff2/png/ico belum
  (rencana .b64, lihat HANDOFF).

## Open questions (keputusan Sul, bukan sepihak)
1. SELESAI ADR-011: scope obligations clipx/ saja.
2. SELESAI ADR-012: CLI --json aditif ya.
3. SELESAI ADR-013: 501 cukup, tanpa proxy Python.
4. SELESAI ADR-022: tier visual + YuNet + ONNX kustom (keputusan Sul).
5. SELESAI ADR-021: preset GGML terkunci + terimplementasi wave 4.
6. Jembatan shell yang mungkin memaksa ubah JS kecil (drag-drop path,
   titlebar pywebview): terima perubahan JS minimal terdaftar, atau
   emulasi `window.pywebview` dari shell? Lihat
   `research/axum-tauri-shell.md`.

## Out of scope
- Mengubah repo Python asli / frontend (kecuali open question 6).
- Repo baru + commit/push wave 0 (Sul buat repo nanti, ADR-007).
- Model custom CT2 (ADR-004), installer (portable dulu), signing exe.
- Taste/Impeccable selama UI dipertahankan utuh (ADR-001).

## Cakupan wave 2 (terukur 2026-12-31)
- Route ter-wire 38/96 (+static), fallback 58/96 = 60,4%. Baru: ai
  usage/reset/pricing/prefs/skills CRUD (9), sfx library/builtin (2),
  layout/split presets CRUD (6), words (1). Hook/speakers/subtitles
  error-path sama asli, eksekusi 501 (pipeline wave 7), tidak dihitung.
- Rekaman HTTP 77 kasus; replay Rust 64/77 persis, kasus baru wave 2
  44/44. Sisa: 4 asli crash Linux, 7 route belum port, 2 body 422 lama.
- Modul teks differential: ai_meta/timeline 711/711, captions 199/199
  (ASS 82/82 byte sama), hook/posts/speakers 542/542, sfx 5 id tanpa
  noise byte identik (noise asli sendiri tidak deterministik).
- Kredensial enkripsi ganda ADR-014 jalan + migrasi .env + test
  localhost; DPAPI cfg(windows) belum terkompilasi Windows.
- Obligations 1.146 blocker, 1.140 tanpa kasus, route matched tool
  23/96 (definisi tool), 0 waived/attested/bound.
- Binary static .b64 round-trip 10/10 sha256; workflow copy + gitleaks
  belum aktif saat wave 2 (kini aktif di .github/workflows/windows-installer.yml);
  portable test folder sementara bersih di luar folder.
- Soak RSS: 7.028 KB awal -> 53.668 KB sesudah 10k request ->
  53.784 KB 20k -> 53.784 KB 30k (plateau allocator, bukan monoton).

## Cakupan wave 3 (terukur 2026-12-31)
- Route ter-wire penuh 40/96 (+static), fallback 56/96 = 58,3%.
  Baru penuh: settings/models + settings/test (2). Analyze +
  url/analyze error-path sama asli, eksekusi 501 pipeline wave 7
  (total handler error-path 5: hook/speakers/subtitles/analyze/
  url-analyze, tidak dihitung penuh, konsisten wave 2).
- llm.rs port penuh llm.py: chat fallback auto 429/5xx/404-model/
  respons rusak, usage ai_meta, suggest/hook/typo/translate siap
  pipeline wave 7. Differential lawan Python asli 52/52
  (app-cases/llm-differential.json). Mock provider test: fallback
  429->sukses + usage tercatat, key teredact error, list_models.
- Rekaman HTTP 89 kasus (baru 78-89, mock lokal, key palsu); replay
  Rust 76/89 persis, baru wave 3 12/12. Sisa: 4 asli crash Linux,
  7 route belum port, 2 body 422 lama.
- Dep baru 1: ureq =3.5.2 rustls+gzip (ADR-020). cargo test 75/75,
  clippy -D warnings + fmt bersih. Obligations 1.144 blocker,
  0 waived/attested/bound.
- Teks UI kredensial EN+ID diubah minimal (ADR-020); hash static
  berubah hanya index.html + i18n-en.js, kasus HTTP 01 diperbarui.
- Soak route baru 10.000 request: RSS 8.856 -> 10.380 (5k) ->
  10.520 KB (10k), plateau.

## Cakupan wave 4 (terukur 2026-12-31)
- Route ter-wire penuh 48/96 (+static), fallback 48/96 = 50,0%.
  Baru: whisper models/dir/inspect/select/download/delete (6) +
  jobs detail/cancel (2, polling unduhan frontend). Download = job
  thread + progress + cancel, registry prune 50 selesai.
- transcribe.rs: katalog GGML pin byte+SHA-256 LFS HF resmi, unduh
  `.part` resume Range + verifikasi + rename atomic, VAD manual
  Silero + stitch/remap, DTW + token_timestamps fallback, beam 5,
  no_context, bahasa auto/manual, hallucination + refine port persis,
  parse_srt/load_transcript, format transkrip indent=1 sama asli.
  Custom HF/CT2 ditolak jujur; custom = file `.bin` GGML lokal.
- Spike tiny 77.691.713 B (11,9 dtk unduh) + VAD 885.098 B (2,7 dtk),
  SHA cocok pin, di luar repo. Flite TTS 4,00 dtk tertranskrip persis
  "Hello world, this is a test of the whisper transcription system.",
  13 kata monoton 0,01-4,00 dtk, bahasa en. VAD senyap 10 dtk =
  0 segment, hasil kosong. `enable_vad` bawaan terbukti diabaikan
  (identik false/true). RSS 16.748 -> plateau 85.432 KB run 4-6.
- Differential Python asli 28/28 (refine 10, hallucination 10,
  parse_srt 7, format 1; app-cases/transcribe-differential.json).
  Teks model CT2 vs GGML tidak byte-sama (engine beda).
- Rekaman HTTP 119 kasus (baru 090-119, 30 kasus; asli direkam venv
  terpisah, config-embedded asli 500 Linux winreg jadi expected Rust
  200); replay Rust 108/119 persis, baru wave 4 30/30. Sisa 11 lama:
  4 asli crash Linux, 5 route belum port, 2 body 422 lama.
  Kasus di-rename 3 digit (001-119) agar urutan sekuens benar.
- Dep baru 1: whisper-rs =0.16.0 CPU. cargo test 85/85 (+1 ignored
  spike), clippy -D warnings + fmt bersih. Obligations 1.139 blocker,
  route matched tool 30/96, 0 waived/attested/bound.
- Teks UI whisper GGML EN+ID (ADR-021); hash static berubah
  index.html + views.js + i18n-en.js, kasus 001/005/018 diperbarui.

## Cakupan wave 5 (terukur 2026-12-31)
- Route ter-wire penuh 51/96 (+static), fallback 45/96 = 46,9%.
  Baru penuh: `GET /api/models`, `POST /api/models/{id}/download`
  (job), faces route 54. Route tambahan di luar inventaris 96:
  select/custom/delete model. Cutout + track-face error-path sama
  asli, eksekusi 501 jujur (pipeline wave 6-7), tidak dihitung;
  total handler error-path 7.
- face.rs port face.py: YuNet ort decode+NMS hand-roll, smoothing/
  keyframe/track_box/layout_faces logika lama. background.rs port
  background.py + ADR-022: tier Low PP-HumanSeg 6.163.938 B,
  Medium u2netp 4.574.861 B default, High MODNet 25.888.640 B,
  YuNet 229.738 B semua tier; pin SHA-256, unduh `.part` resume +
  verifikasi + rename atomic, status/delete, prefs `vision.json`.
  Kustom `.onnx` lokal face+segmenter `models/custom`: parser
  protobuf ONNX hand-roll menolak rename palsu (test MZ/PK/.py),
  DWYOR konfirmasi eksplisit, signature info bukan larangan,
  gagal teknis error+path+tawaran bawaan. Model tidak masuk repo
  (`.gitignore` `**/*.onnx` + `**/*.onnx.part`).
- Bukti VM nyata (model resmi di luar repo, fixture lena 512x512 +
  komposit multi 1024x512, release, CPU VM): YuNet 1 wajah skor
  0,868 box (207,193,147x189); multi 2 wajah skor 0,869/0,870.
  Sweep threshold 0,3-0,85 hasil sama, 0,9 nol wajah -> dipilih 0,6.
  Benchmark ms/frame lena: YuNet 6,70; Low 18,83; Medium 417,93;
  High 379,70. Multi: YuNet 4,52; Low 26,87; Medium 424,36;
  High 780,60 (input MODNet membesar ikut frame).
- Mask lena cakupan >0,5: Low 46,7%, Medium 10,3%, High 42,4%.
  IoU Low-High 0,873; Low-Medium 0,220; Medium-High 0,242.
  u2netp model salient-object (bukan khusus orang) + preprocessing
  persis asli tanpa min-max: mask lena memang menyusut ke wajah/
  topi; itu perilaku model/asli, bukan bug port. Mask PNG/PGM +
  log spike di folder evidence luar repo.
- RSS spike: awal 10.708 KB; sesi Medium arena ONNX Runtime
  plateau 543.592 KB (run 10/20/30 identik, bukan leak monoton);
  sesudah release session+detector 75.976 KB. Cache tepat satu
  sesi segmenter + satu detector; ganti/hapus model melepas sesi.
- Differential face lawan Python asli: interpolate/smooth/compress/
  path/crop/ZNCC fixture `app-cases/face-differential.json`,
  toleransi 1e-9 (ZNCC 0,05), dicek unit test.
- Rekaman HTTP 137 kasus (baru 120-137, 18 kasus: 120-129 error-path
  direkam server asli venv, 124 literal model diperluas ADR-022 jadi
  expected Rust; 130-137 fitur baru expected Rust; 001 index + 017
  models diperbarui intentional). Replay Rust 127/137 persis, baru
  wave 5 18/18. Sisa 10 lama: 4 asli crash Linux, 4 route belum
  port, 2 body 422 lama.
- Dep baru 1: ort =2.0.0-rc.15 link statis download-binaries
  (features std/download-binaries/tls-native/ndarray). Binary debug
  VM 84.140.296 -> 92.770.848 B (+8.630.552) dengan ORT dinamis
  lokal (CDN pyke 403 dari VM, lihat HANDOFF); ukuran exe Windows
  statis belum terukur, verifikasi CI/PC Sul. Baseline CPU binary
  pyke x86-64-v3: CPU tua bisa illegal instruction, wajib disebut
  release notes.
- cargo test 95/95 (+2 ignored spike whisper+vision), clippy
  -D warnings + fmt bersih. Obligations 1.139 blocker (route
  matched tool 30/96), 0 waived/attested/bound.
- UI minimal tercatat: `static/index.html` nav+panel "Wajah &
  Cutout" (kartu tier, unduh/hapus, kustom face+segmenter,
  peringatan DWYOR + checkbox), `static/views.js` vision manager,
  `static/i18n-en.js` 22 entri EN baru, `static/editor.js` opsi
  model cutout low/medium(default)/high/custom. Kasus 001
  diperbarui (140.249 B).

## Cakupan wave 6 (terukur 2026-12-31)
- Route ter-wire penuh 57/96 (+static), fallback 39/96 = 40,6%.
  Baru penuh: `GET /api/gpu`, `POST /api/gpu/detect`,
  `POST /api/projects/{pid}/estimate`,
  `GET /media/{pid}/overlay/{cid}/{oid}`, cutout + track-face
  eksekusi penuh (job project_id + stage download/cutout, cek
  idle 409, edit project cek timing). Sisa error-path 501:
  hook/speakers/subtitles/analyze/url-analyze (5). Render route
  + import URL = pipeline wave 7, tetap 501 jujur.
- Modul baru: gpu.rs 346, export.rs 325, vfx.rs 509,
  reframe.rs 3.801, fetch.rs 311 baris; total Rust 32.812 baris.
  presets delegasi validator ke reframe (satu sumber).
- ADR-023: u2netp dibuang; Low PP-HumanSeg default, Medium
  MODNet sisi pendek 320, High MODNet 512, satu file sama.
  Migrasi prefs lama medium/quality -> low (tier_version 2),
  test migrasi. Benchmark lena 512 release: Low 20,45
  ms/frame mask 46,7%; Medium 146,36 mask 40,8%; High 363,11
  mask 42,4%; IoU Medium-High 0,841. Evidence mask/log di luar
  repo `Cliepp-Rust-wave6-evidence/benchmark/`.
- Differential lawan Python asli fixture
  `app-cases/render-differential.json`: 37/37 cocok persis
  (filter_graph 16 mode/opsi, volume_filters, export
  settings+encoding, gpu options, vfx graph/frame), unit test.
- Bukti render nyata VM: source sintetis 1280x720 4,000 dtk
  122.526 B -> out 1080x1920 9:16 4,000 dtk 2.407.842 B
  h264+aac, caption ASS + reframe wajah YuNet, frame evidence
  di luar repo. RSS render berulang 10x 540x960: 66.532 ->
  plateau 68.020 KB run 3-10 (arena, bukan leak monoton).
  Cutout E2E server Rust: job done, webm alpha 86.425 B;
  track-face E2E: keyframe box kembali.
- Rekaman HTTP 147 kasus (baru 138-147 dari server asli venv,
  home kosong tanpa key, harness strip creationflags Linux;
  001/007/017/130/131/136/137 diperbarui intentional tier/UI
  baru). Replay Rust 138/147, baru 10/10. Sisa 9 lama: 4 asli
  crash Linux, 3 route belum port, 2 body 422 lama.
- cargo test 104/104 (+3 ignored spike), clippy -D warnings +
  fmt bersih. Obligations uncovered 1.131, blocker lift 1.137
  (route matched tool 32/96), 0 waived/attested/bound.
- Packaging workflow salinan: yt-dlp 2026.12.12 (verifikasi
  SHA2-256SUMS resmi) + ffmpeg 9.1 essentials gyan.dev
  (SHA-256 b9bbbb3a...) ke `tools/`, lisensi GPL ke
  `licenses/`. Belum aktif dan CI belum terbukti saat wave 6 (kini aktif
  di .github/workflows/windows-installer.yml); zip ffmpeg
  119.467.219 B, tradeoff BtbN shared perlu keputusan Sul.
- UI minimal tercatat EN+ID: kartu tier Low default/Medium
  MODNet menengah/High MODNet penuh (index/views/editor/i18n).

## Cakupan wave 7 (terukur 2026-12-31)
- Route ter-wire penuh 89/96 (+static), fallback 7/96 = 7,3%.
  Baru penuh 32: import file/upload/url, branding project+media
  (3), posts apply, analyze+url-analyze, add/patch/delete/duplicate
  clip (4), template clip+project (2), fill-subtitles, hook, track,
  speakers, translate, typos, subtitles, render, transcript SRT,
  delete render, media source/thumb/clip-thumb/render-thumb/strip/
  wave/rendered (7). Sisa 501 wave 8 saja: `GET /api/updater`,
  `POST /api/updater/settings|check|install|apply`,
  `POST /api/dialog/open`, `POST /api/reveal`.
- Modul baru pipeline.rs 1.757 baris; total Rust 38.473 baris.
  Jobs queue: 2 worker FIFO (main+track), antre maks 100/queue,
  finished TTL 1 jam + 50 terakhir, cancel + graceful shutdown.
  Dep baru 1: http-body (stream media/upload).
- E2E nyata VM (evidence luar repo Cliepp-Rust-wave7-evidence/):
  source sintetis 1280x720 12 dtk 4.637.374 B -> import file ->
  SRT id -> analyze mock LLM lokal (key palsu, has_key+hint 0000)
  -> clip 0,85-8,65 -> render 9:16 caption+reframe 1080x1920
  7,833 dtk 7.643.593 B h264+aac, frame-out.png. Route
  subtitles srt/ass, hook, translate en, typos, speakers, track
  YuNet, template, upload multipart, media semua hidup di E2E.
- Differential pipeline fixture app-cases/pipeline-differential.json
  21/21 (slugify 10, export_name 7, snap_edges 4) lawan Python asli.
- Rekaman HTTP 177 kasus (baru 148-177 dari server asli venv, home
  kosong tanpa key). Replay Rust 167/177, baru 27/30. Gagal baru 3:
  wave asli 500 crash Linux vs Rust 200, detail stderr ffmpeg beda,
  pesan hook-no-key sengaja beda (ADR-014). Sisa lama 7: 4 asli
  crash Linux, 1 updater wave 8, 2 body 422 lama.
- BtbN (ADR-024): hash resmi ketemu tag autobuild-2026-12-30-12-43,
  win64 gpl-shared 94.266.003 B SHA-256 e1f910f2...; kelengkapan
  Linux setara filter 72/72 encoder 9/9 muxer 10/10 decoder 8/8;
  render bukti BtbN 1080x1920 7,833 dtk 7.811.797 B. Subset kirim
  compressed 80.129.118 B > essentials 77.727.469 B, jadi packaging
  tetap essentials; keputusan akhir Sul sebelum rilis.
- Baseline CPU x86-64-v3 diterima Sul, dicatat README EN/ID +
  packaging/release-notes-draft.md.
- cargo test 106/106 (+3 ignored spike), clippy -D warnings + fmt
  bersih. RSS render 10x: 20.060 KB awal -> 48.468 run1 -> plateau
  48.520-48.588 KB run2-10. Obligations uncovered 1.131, blocker
  lift 1.137 (route matched tool 32/96), 0 waived/attested/bound.

## Cakupan wave 8 (terukur 2026-12-31)
- Route ter-wire penuh 96/96, fallback 0/96. Baru: updater 5,
  dialog/open, reveal + route shell `/api/_shell/window` token
  (ke-97 di luar inventaris). Modul baru shell.rs + updater.rs;
  total Rust 40.900 baris.
- Shell Tauri 2 satu exe: window external axum 127.0.0.1 port
  bebas, shim pywebview, drop `clipx-drop` + highlight sintetis,
  dialog plugin Rust, single-instance, Job Object Windows,
  WebView2 cek registry. Frontend `static/` TIDAK diubah wave ini
  dan tetap folder terpisah: publish rilis DITAHAN menunggu
  redesign UI Sul, API tidak berubah karena UI.
- Updater repo zhapers/Cliepp-Rust, token enkripsi ganda (migrasi
  plaintext lama), digest SHA-256 asset, zip anti-slip, apply
  layout Rust. CLI doctor/run penuh + --json, `app --headless`.
- Packaging: installer NSIS saja; workflow aktif di
  `.github/workflows/windows-installer.yml`, salinan arsip
  byte-identik di `packaging/windows-installer.yml`. Job
  `windows-installer` butuh `secret-scan` lolos; tag `v*` dicek
  cocok versi `rust/app/Cargo.toml`. Secret scanning + push
  protection sudah enabled (terverifikasi via GitHub API). Publish
  rilis tetap DITAHAN menunggu spike PC Sul + izin Sul; CI Windows
  pertama hijau (run 53018218438, commit cbf4ae1), spike PC belum
  dilaksanakan. Zip payload update internal saja, update-manifest.json,
  label versi+hash artifact.
- Rekaman HTTP 185 kasus (baru 178-185 expected Rust + 016 repo
  baru intentional). Replay 176/185, baru 8/8. Sisa 9 lama: 5 asli
  crash Linux, 2 body 422, 1 stderr ffmpeg, 1 pesan hook ADR-014.
  CLI replay 10/10 persis, 2 dikecualikan tercatat (doctor +
  segment: pesan sama, tanpa traceback/crash Linux asli).
- cargo test 112/112 (+3 ignored spike), clippy -D warnings + fmt
  bersih. CLI run E2E segment: render 1080x1920 4,000 dtk
  3.882.082 B h264+aac (evidence luar repo wave8).
- Obligations uncovered 1.129, blocker lift 1.135 (route matched
  tool 34/96), 0 waived/attested/bound.
- Windows/Tauri/NSIS/DPAPI/ort statis: build/test/installer lolos CI
  Windows pertama (run 53018218438, commit cbf4ae1); perilaku di PC
  jujur belum terbukti sampai tes PC Sul. Jangan tag/release sebelum
  tes PC itu lolos.

## Cakupan wave 9 (redesign selesai 2026-12-31, checkpoint terakhir)
- Redesign UI selesai: library kiri (folder manual, favorit, sampah,
  search nama/judul/kata transkrip), transkrip kanan pilih kata,
  timeline video/caption/waveform. Frontend `static/wave9.js` +
  `wave9.css` di atas frontend lama; kontrak persis backend aditif
  (`ROUTES.md`): folders CRUD, search terpaginasi, folder/favorite/
  trash/restore project+clip, cut-ranges tandai=PUT draft lalu
  terapkan=POST apply (undo sesi via PATCH cuts lama), waveform
  `?n=&start=&end=`. Fallback lokal hanya bila backend gagal,
  status UI jujur menyebut mode lokal.
- Default Sul ADR-027: folder manual tanpa sortir otomatis, tandai
  dulu sebelum terapkan. Instant clip wave 10: buffer 60 detik,
  hotkey F8, tray opt-in default mati.
- Publish rilis tetap DITAHAN (jangan tag/release sebelum Sul bilang
  + tes PC); distribusi installer NSIS saja (ADR-026).

## CI Windows pertama (2027-01-01, run 53018218438, commit cbf4ae1)
- HIJAU: windows-installer job 16m27s, secret-scan sukses. cargo fmt,
  clippy -D warnings, test 125, build release lolos di windows-latest
  (ort statis + whisper CMake/libclang terbukti terbuild di CI).
- Installer Cliepp-0.1.9-setup.exe 94.530.508 B; artifact
  Cliepp-windows-installer-cbf4ae1955f23353dc58c153c57b9414e1e2886f
  size 94.543.709 B digest
  sha256:8d12c7cb0965452271b89d22f2578998fbf06cd57e9f969956c61271af5b1c9c;
  update payload Cliepp-windows-update.zip 123.374.630 B
  sha256=13efb20bdec2af1c5662d69190936c1268597e6169627c1f85a026ca9c592b69;
  manifest version 0.1.9 full_asset Cliepp-windows-update.zip.
- Spike/tes PC Sul (install, buka app, capture instant clip F8, tray,
  autostart, uninstall, updater, dll) BELUM dilaksanakan; exe belum
  ditandatangani (unsigned). (Status publish dikoreksi di bagian
  Rilis v0.1.10: rilis pertama sudah terbit, publish lanjutan butuh
  persetujuan Sul.)

## Rilis v0.1.10 (2027-01-01, run 53038814615, commit a59d030)
- Rilis pertama `v0.1.10` sudah terbit via GitHub Actions run
  53038814615 (commit a59d030): installer `Cliepp-0.1.10-setup.exe`
  94.673.313 B sha256
  dd34fb62e9034e0614ce682e2be0e43b22734cf964764bd6f06df7fdb54c0b6f;
  payload `Cliepp-windows-update.zip` 123.610.841 B sha256
  532c1efa9dd1b453bcb72afdb38b266ee0abc00d5c3131a673571a6510ca6c8b;
  `update-manifest.json` version 0.1.10 full_asset
  Cliepp-windows-update.zip. Updater in-app v0.1.9 bisa check dan
  dapat v0.1.10.
- Isi 0.1.10: bump versi, perbaikan unduh YuNet di Settings, timeline
  lama dipakai + transkrip wave9 dilipat di bawah pane kanan,
  anti-tumpukan file updater (sweep yatim saat start/download, hapus
  stage parsial saat extract gagal, hapus apply.log setelah apply
  sukses), toast OS (tauri-plugin-notification) saat update tersedia
  lewat bridge `/api/_shell/notify` token (route shell ke-98, di luar
  inventaris 96).
- Verifikasi: CI main run 53036723587 hijau (test 126/126), tag run
  53038814615 hijau.
- RAM idle ~104 MB sudah diinvestigasi: 96 MB dari WebView2
  (Microsoft), binary Rust 6,9 MB; bukan leak, ORT/whisper lazy-load;
  diputuskan tidak dikejar.
- Status jujur tetap: spike/tes PC Sul belum dilaksanakan (install,
  buka app, render, dialog, drop, updater apply, instant clip F8/tray/
  autostart, uninstall), exe unsigned, publish lanjutan tetap butuh
  persetujuan Sul.
