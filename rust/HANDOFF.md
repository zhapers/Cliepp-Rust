# Handoff wave 5 -> wave 6 (2026-12-31)

Baca dulu: AGENTS.md root, rust/MAP.md, DECISIONS.md (ADR-001..022),
ROUTES.md. Skill: rust-app-development wajib pertama, rust-anything,
ponytail, caveman. Taste/Impeccable tidak (UI utuh kecuali teks
tercatat ADR-020/021/022).

## Posisi
- Wave 5 checkpoint, belum commit/push koordinator; parent publish
  sesudah secret scan. Repo publik zhapers/Cliepp-Rust.
- Route penuh 51/96, fallback 45/96 = 46,9%; 7 handler error-path
  (hook/speakers/subtitles/analyze/url-analyze/cutout/track-face)
  eksekusi 501 wave 6-7, tidak dihitung penuh. Route tambahan luar
  inventaris: POST /api/models/select, /api/models/custom,
  /api/models/{id}/delete.
- Replay HTTP 127/137 persis (baru wave 5 120-137: 18/18; sisa 10
  lama: 4 asli crash Linux, 4 route belum port, 2 body 422 lama).
  Differential face lawan Python asli lolos unit test (fixture
  app-cases/face-differential.json).
- cargo test 95/95 (+2 ignored spike), clippy -D warnings + fmt
  bersih. Linux saja; Windows via Actions + PC Sul.
- Vision ADR-022 jalan: tier Low PP-HumanSeg / Medium u2netp
  default / High MODNet, YuNet semua tier, pin byte+SHA-256, unduh
  on-request resume+atomic, status/delete, prefs vision.json.
  Kustom .onnx lokal face+segmenter models/custom, gerbang parse
  ONNX asli (rename palsu ditolak, test), DWYOR konfirmasi
  eksplisit UI EN/ID, signature info bukan larangan, error teknis
  +path+tawaran bawaan. Model tidak masuk repo (.gitignore
  **/*.onnx). Faces route penuh terbukti E2E server lokal: 1 wajah
  crop {x:0.233,y:0.245,w:0.633,h:0.755} dari video fixture 2 dtk.
- Benchmark VM release lena 512x512 ms/frame: YuNet 6,70 (skor
  0,868; multi-face 2 wajah 0,869/0,870; threshold 0,6 dari sweep
  0,3-0,95, 0,9 nol wajah), Low 18,83, Medium 417,93, High 379,70.
  Mask cakupan Low 46,7% Medium 10,3% High 42,4%; IoU Low-High
  0,873, Low-Medium 0,220, Medium-High 0,242 (u2netp salient-object
  + preprocessing persis asli; mask menyusut di lena itu perilaku
  model, bukan bug port). RSS sesi Medium plateau 543.592 KB
  run 10/20/30, release turun 75.976 KB; cache satu sesi.
- Obligations 1.139 blocker, 0 waived/attested/bound.
- Workflow+gitleaks belum aktif (Sul masukkan .github/workflows/ +
  Secret scanning/Push protection di GitHub).

## Gap jujur
- Cutout/track-face eksekusi 501 walau fungsi inti terport
  (background::cutout, face::track_box): butuh overlay/timeline/
  pipeline wave 6-7. Jangan hitung penuh sebelum route jalan.
- ort link statis download-binaries belum terkompilasi Windows;
  CDN pyke 403 dari VM ("Your request was blocked"), dev VM memakai
  ORT dinamis resmi Microsoft 1.31.0 lokal via ORT_LIB_PATH +
  ORT_PREFER_DYNAMIC_LINK=1 + LD_LIBRARY_PATH (lihat AGENTS.md).
  Cargo.toml tetap download-binaries untuk CI Windows; apakah
  Actions bisa unduh CDN pyke belum terbukti. Binary debug VM
  +8.630.552 B (dinamis, bukan ukuran exe Windows statis).
- Baseline CPU binary pyke x86-64-v3: CPU tua/Pentium murah bisa
  illegal instruction. Wajib disebut release notes; belum ada
  fallback CPU tua.
- MODNet URL katalog = distribusi Xenova/modnet HuggingFace
  (bobot resmi ZHKKKe Apache-2.0), bukan hosting penulis; hash
  dipin. PP-HumanSeg + YuNet dari opencv_zoo resmi, u2netp dari
  rilis rembg resmi (sama URL asli).
- Kustom segmenter generik asumsi normalisasi [-1,1] NCHW/NHWC;
  model lain bisa mask buruk (DWYOR, dinyatakan UI). Kustom face
  hanya jalan bila YuNet-style 12 output; signature lain boleh
  daftar, inferensi error jelas. Faces route belum cancel saat
  client disconnect (timeout 20 dtk + media slot 3 ada).
- Success-path faces asli tidak terekam (mediapipe tidak ada di
  venv rekam); error-path terekam. DPAPI/font cfg(windows) belum
  terkompilasi Windows. Exe unsigned.

## Wave 6 berikutnya (render)
- gpu 104, export 85, vfx 173, reframe 1.188, fetch 64 (yt-dlp
  subprocess). Reframe memakai face::track/crop expression +
  background::crop_rect yang sudah terport; cutout/track-face
  route bisa dihidupkan begitu overlay/timeline render siap,
  atau tetap 501 jujur sampai wave 7 pipeline — putuskan di awal
  wave 6, jangan hitung penuh sebelum E2E.
- Jaga: paritas frontend, enkripsi ganda tanpa pengecualian
  localhost, portable sungguhan, RSS plateau, secret scan,
  obligations 0 waive, 501 jujur, error+path, atomic write.
Checkpoint lagi, secret scan sebelum publish.
