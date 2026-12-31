# Peta porting Cliepp-Python -> Rust

Goal: app desktop Windows Cliepp versi Rust murni (Tauri 2 + axum localhost,
frontend lama utuh), paritas fitur penuh, folder portable.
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
| 4 transkrip | transcribe 704 | transcribe (whisper-rs, ADR-004) | open |
| 5 vision | face 692, background 227 | face, background (ort, ADR-005) | open |
| 6 render | gpu 104, export 85, vfx 173, reframe 1.188, fetch 64 | gpu, export, vfx, reframe, fetch (yt-dlp subprocess) | open |
| 7 pipeline+web sisa | pipeline 551, web 2.218 sisa route + jobs queue | pipeline, web lengkap | open |
| 8 shell | desktop 319, updater 551, cli 220 penuh | Tauri shell, updater, doctor/run penuh, portable+CI | open |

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
4. Model wajah ONNX konkret + segmenter: rekomendasi riset
   `research/ort-face-segmenter.md`, perlu persetujuan sebelum wave 5.
5. Preset whisper GGML persisnya (quantized mana untuk large-v3-turbo):
   rekomendasi `research/whisper-rs.md`, kunci sebelum wave 4.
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
  belum aktif; portable test folder sementara bersih di luar folder.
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
