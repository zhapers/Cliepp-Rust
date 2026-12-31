# Handoff wave 7 -> wave 8 (2026-12-31)

Baca dulu: AGENTS.md root, rust/MAP.md, DECISIONS.md (ADR-001..024),
ROUTES.md. Skill: rust-app-development wajib pertama, rust-anything,
ponytail, caveman. Taste/Impeccable tidak (UI utuh wave 7).

## Posisi
- Wave 7 checkpoint, belum commit/push koordinator; parent publish
  sesudah secret scan. Repo publik zhapers/Cliepp-Rust.
- Route penuh 89/96, fallback 7/96 = 7,3%. Sisa 501 wave 8 saja:
  `GET /api/updater`, `POST /api/updater/settings`,
  `POST /api/updater/check`, `POST /api/updater/install`,
  `POST /api/updater/apply`, `POST /api/dialog/open`,
  `POST /api/reveal`. Route tambahan luar inventaris:
  POST /api/models/select, /api/models/custom,
  /api/models/{id}/delete.
- Replay HTTP 167/177 persis (baru wave 7 148-177: 27/30; gagal
  baru: wave asli 500 crash Linux, detail stderr ffmpeg beda,
  pesan hook-no-key sengaja beda ADR-014; sisa lama 7: 4 asli crash
  Linux, 1 updater wave 8, 2 body 422 lama).
  Differential pipeline 21/21 app-cases/pipeline-differential.json.
- cargo test 106/106 (+3 ignored spike), clippy -D warnings + fmt
  bersih. Linux saja; Windows via Actions + PC Sul. Rust total
  38.473 baris; modul baru pipeline 1.757, main 8.230.
- E2E VM: import file -> SRT -> analyze mock LLM lokal (key palsu)
  -> clip 0,85-8,65 -> render 9:16 1080x1920 7,833 dtk
  7.643.593 B h264+aac caption+reframe, frame evidence luar repo
  Cliepp-Rust-wave7-evidence/ (frame-out.png, out-9x16.mp4, e2e.log).
  RSS render 10x plateau 48.520-48.588 KB run2-10.
- Jobs queue: 2 worker FIFO main+track, antre maks 100/queue (429),
  finished TTL 1 jam + 50 terakhir, cancel AtomicBool, graceful
  shutdown cancel_all. Upload multipart streaming manual, media
  file streaming + Range.
- ADR-024 BtbN: hash resmi ketemu (tag autobuild-2026-12-30-12-43,
  win64 gpl-shared 94.266.003 B, SHA-256 e1f910f2...), kelengkapan
  filter 72/72 encoder 9/9 muxer 10/10, render bukti Linux setara
  jalan; subset kirim compressed 80.129.118 B > essentials
  77.727.469 B, packaging tetap essentials gyan.dev pin hash +
  lisensi GPL. Keputusan akhir Sul sebelum rilis.
- Baseline CPU x86-64-v3 diterima Sul: README EN/ID +
  packaging/release-notes-draft.md (CPU 2013+/Haswell/Ryzen, CPU
  tua bisa crash fitur AI).
- Obligations uncovered 1.131, blocker lift 1.137 (route matched
  tool 32/96), 0 waived/attested/bound.
- Workflow+gitleaks belum aktif (Sul masukkan .github/workflows/ +
  Secret scanning/Push protection di GitHub).

## Gap jujur
- Shell Tauri + updater + dialog/reveal + CLI penuh belum (wave 8).
  pipeline `run` sudah diport, belum di-wire `cmd_run`.
- ort link statis download-binaries belum terkompilasi Windows;
  CDN pyke 403 dari VM, dev VM ORT dinamis resmi Microsoft 1.31.0
  lokal via ORT_LIB_PATH + ORT_PREFER_DYNAMIC_LINK=1 +
  LD_LIBRARY_PATH. Cargo.toml tetap download-binaries CI.
- DPAPI/font cfg(windows), whisper Windows CMake/libclang belum
  terbukti CI/PC Sul. Exe unsigned, SmartScreen More info -> Run
  anyway. WebView2 komponen sistem dinyatakan jujur.
- MODNet URL Xenova/modnet HuggingFace (bobot ZHKKKe Apache-2.0)
  hash terpin; PP-HumanSeg + YuNet opencv_zoo resmi. Kustom
  segmenter asumsi normalisasi [-1,1]; kustom face YuNet-style.
- slugify aproksimasi NFKD Latin umum (differential 21/21), aksara
  di luar peta dibuang sama encode ascii ignore untuk yang diuji.
- Cancel process tree: pipeline/ffmpeg/yt-dlp poll cancel + kill
  child langsung; tree cucu (yt-dlp -> ffmpeg merge) belum diaudit
  tuntas di Windows.

## Wave 8 berikutnya (shell+updater+CLI)
- Tauri shell (WebView2), updater 5 route, dialog/open, reveal,
  CLI doctor/run penuh + --json, portable+CI aktif (Sul masukkan
  workflow), installer NSIS terpisah sesudah portable terbukti.
- Jaga: paritas frontend, enkripsi ganda tanpa pengecualian
  localhost, portable sungguhan, RSS plateau, secret scan,
  obligations 0 waive, 501 jujur menuju nol, error+path,
  atomic write.
Checkpoint lagi, secret scan sebelum publish.
