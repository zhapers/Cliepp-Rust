# Handoff wave 6 -> wave 7 (2026-12-31)

Baca dulu: AGENTS.md root, rust/MAP.md, DECISIONS.md (ADR-001..023),
ROUTES.md. Skill: rust-app-development wajib pertama, rust-anything,
ponytail, caveman. Taste/Impeccable tidak (UI utuh kecuali teks
tier tercatat ADR-023).

## Posisi
- Wave 6 checkpoint, belum commit/push koordinator; parent publish
  sesudah secret scan. Repo publik zhapers/Cliepp-Rust.
- Route penuh 57/96, fallback 39/96 = 40,6%; 5 handler error-path
  (hook/speakers/subtitles/analyze/url-analyze) eksekusi 501
  wave 7, tidak dihitung penuh. Route tambahan luar inventaris:
  POST /api/models/select, /api/models/custom,
  /api/models/{id}/delete.
- Replay HTTP 138/147 persis (baru wave 6 138-147: 10/10; sisa 9
  lama: 4 asli crash Linux, 3 route belum port, 2 body 422 lama).
  Differential render 37/37 fixture app-cases/render-differential.json.
- cargo test 104/104 (+3 ignored spike), clippy -D warnings + fmt
  bersih. Linux saja; Windows via Actions + PC Sul. Rust total
  32.812 baris; modul baru gpu 346, export 325, vfx 509,
  reframe 3.801, fetch 311.
- Render jalan: gpu/export/vfx/reframe/fetch port penuh.
  Route gpu/detect/estimate/overlay-media/cutout/track-face
  hidup E2E. Bukti VM: source 1280x720 4,000 dtk -> out
  1080x1920 4,000 dtk 2.407.842 B caption+reframe wajah;
  RSS 10x render plateau 68.020 KB run 3-10. Cutout job done
  webm 86.425 B, track-face keyframe kembali. Evidence luar
  repo Cliepp-Rust-wave6-evidence/.
- ADR-023: u2netp dibuang total. Low PP-HumanSeg DEFAULT,
  Medium MODNet sisi pendek 320, High MODNet 512, satu file
  25.888.640 B sama. Migrasi prefs lama medium/quality -> low
  (tier_version 2, test). Benchmark lena: Low 20,45 ms/frame
  mask 46,7%; Medium 146,36 mask 40,8%; High 363,11 mask
  42,4%; IoU Medium-High 0,841.
- Packaging workflow salinan: yt-dlp 2026.12.12 + ffmpeg 9.1
  essentials gyan.dev pin SHA-256, tools/ + licenses/ GPL.
  Belum aktif (Sul masukkan .github/workflows/), CI belum
  terbukti. Zip ffmpeg 119.467.219 B.
- Obligations uncovered 1.131, blocker lift 1.137 (route
  matched tool 32/96), 0 waived/attested/bound.
- Workflow+gitleaks belum aktif (Sul masukkan .github/workflows/ +
  Secret scanning/Push protection di GitHub).

## Gap jujur
- Render route + import URL (fetch) belum ter-wire: pipeline
  wave 7. fetch.rs + render_clip siap, jangan hitung route.
- ort link statis download-binaries belum terkompilasi Windows;
  CDN pyke 403 dari VM, dev VM ORT dinamis resmi Microsoft
  1.31.0 lokal via ORT_LIB_PATH + ORT_PREFER_DYNAMIC_LINK=1 +
  LD_LIBRARY_PATH. Cargo.toml tetap download-binaries CI.
  Baseline CPU pyke x86-64-v3: CPU tua bisa illegal instruction.
- MODNet URL = Xenova/modnet HuggingFace (bobot ZHKKKe
  Apache-2.0), hash dipin. PP-HumanSeg + YuNet opencv_zoo resmi.
- Kustom segmenter asumsi normalisasi [-1,1]; kustom face hanya
  YuNet-style. Faces/track-face belum cancel saat disconnect
  (timeout 20 dtk + media slot 3). DPAPI/font cfg(windows)
  belum terkompilasi Windows. Exe unsigned.
- ffmpeg essentials static besar; BtbN gpl-shared lebih kecil
  tapi hash pin belum diketahui. Keputusan Sul sebelum rilis.

## Wave 7 berikutnya (pipeline+web sisa)
- pipeline 551 + web sisa route: render, import file/upload/url
  (fetch), analyze/hook/speakers/subtitles/translate/typos/
  track/fill-subtitles, jobs queue penuh, branding/media sisa.
- Jaga: paritas frontend, enkripsi ganda tanpa pengecualian
  localhost, portable sungguhan, RSS plateau, secret scan,
  obligations 0 waive, 501 jujur, error+path, atomic write.
Checkpoint lagi, secret scan sebelum publish.
