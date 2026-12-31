# Handoff wave 10 checkpoint terakhir (2027-01-01)

Baca dulu: AGENTS.md root, rust/MAP.md, DECISIONS.md (ADR-001..028),
ROUTES.md. Skill: rust-app-development wajib pertama, rust-anything,
ponytail, caveman. Taste/Impeccable untuk kerja visual frontend.

## Posisi
- **Wave 10 instant clip SELESAI kode; publish rilis tetap
  DITAHAN.** CI Windows pertama HIJAU (run 53018218438, commit
  cbf4ae1); spike/tes PC Sul belum dilaksanakan. Jangan
  tag/release sebelum Sul bilang + tes PC lolos. Distribusi
  installer NSIS saja (ADR-026). Instant clip opt-in default mati,
  buffer 60 detik, F8, tray/autostart opt-in eksplisit (ADR-028);
  capture Windows belum terbukti di PC, spike di
  research/instant-clip.md.
- Wave 9: library folder manual/favorit/sampah/search nama+judul+
  kata transkrip, transkrip kanan pilih kata tandai-dulu (PUT draft
  cut-ranges) lalu terapkan (POST apply, undo sesi PATCH cuts lama),
  timeline video/caption/waveform (`GET /api/projects/{pid}/waveform`).
  Frontend `static/wave9.js`+`wave9.css` kontrak persis backend
  aditif (`ROUTES.md`); fallback lokal hanya bila backend gagal,
  status UI jujur. Folder manual tanpa sortir otomatis (ADR-027).
- Route penuh 96/96, fallback 0/96 (+ `/api/_shell/window` token +
  route aditif wave 9). Replay HTTP 176/185 (baru 178-185 8/8; sisa
  9 lama: 5 asli crash Linux, 2 body 422, 1 stderr ffmpeg, 1 pesan
  hook ADR-014). CLI replay 10/10 persis, 2 dikecualikan tercatat.
- Shell Tauri 2 satu exe, updater repo zhapers/Cliepp-Rust token
  enkripsi ganda, CLI doctor/run penuh + --json, `app --headless`.
- Packaging: installer NSIS SAJA (ADR-026, portable dibatalkan
  Sul) dengan workflow AKTIF di `.github/workflows/windows-installer.yml`
  (salinan arsip byte-identik di `packaging/windows-installer.yml`)
  + update-manifest.json + label versi+hash artifact. Push main =
  artifact installer saja; tag `v*` = Release, dengan cek tag
  `v*` harus cocok versi `rust/app/Cargo.toml`. Job
  `windows-installer` butuh `secret-scan` lolos (`needs:
  secret-scan`). Zip Cliepp-windows-update.zip = payload update
  internal updater, bukan distribusi.
- CI Windows pertama HIJAU (run 53018218438, commit cbf4ae1):
  windows-installer 16m27s, secret-scan sukses; cargo fmt, clippy
  -D warnings, test 125, build release lolos di windows-latest.
  Installer Cliepp-0.1.9-setup.exe 94.530.508 B; artifact
  Cliepp-windows-installer-cbf4ae1955f23353dc58c153c57b9414e1e2886f
  size 94.543.709 B digest
  sha256:8d12c7cb0965452271b89d22f2578998fbf06cd57e9f969956c61271af5b1c9c;
  update payload Cliepp-windows-update.zip 123.374.630 B
  sha256=13efb20bdec2af1c5662d69190936c1268597e6169627c1f85a026ca9c592b69;
  manifest version 0.1.9 full_asset Cliepp-windows-update.zip.
- Obligations uncovered 1.129, blocker lift 1.135 (route matched
  tool 34/96), 0 waived/attested/bound.
- Secret scan: lihat laporan checkpoint (file + temuan fake
  allowlist saja). Secret scanning + push protection repo sudah
  enabled (terverifikasi via GitHub API); secret-scan CI hijau di
  run 53018218438.

## Gap jujur
- Build/test Windows (cargo fmt, clippy -D warnings, test 125,
  release, installer NSIS, ort statis, libclang) lolos CI run
  53018218438 (commit cbf4ae1). Belum terbukti karena baru diuji di
  PC Sul (spike/tes PC belum dilaksanakan): perilaku window frameless
  snap/shadow, drag highlight DPI + drop path, start_dragging via
  HTTP, dialog filter (video/sfx kehilangan "All files"), updater
  apply robocopy, installer NSIS terpasang, WebView2 absen, instance
  kedua, ffmpeg mati saat exe di-kill, capture instant clip F8/tray/
  autostart/GPU encode, DPAPI.
- Data installer `%LOCALAPPDATA%\clipx` (folder lama Python).
  Exe unsigned, SmartScreen More info -> Run anyway.
- ffmpeg essentials tetap (ADR-024, keputusan Sul). Baseline CPU x86-64-v3 diterima, dicatat README/release
  notes. u2netp dibuang; tier Low PP-HumanSeg default/Medium
  MODNet 320/High 512; kustom DWYOR gerbang format.
- Cancel process tree cucu (yt-dlp -> ffmpeg merge) belum diaudit
  tuntas di Windows; Job Object jaring pengaman exit/crash.

## Langkah Sul berikutnya (persis)
1. Putuskan publish sesudah spike instant clip PC lolos; publish
   tetap ditahan sampai Sul bilang.
2. Sudah: workflow aktif di
   `.github/workflows/windows-installer.yml`, Secret scanning +
   Push protection sudah enabled (terverifikasi via GitHub API), dan
   CI Windows pertama hijau (run 53018218438, commit cbf4ae1).
3. Sudah: artifact installer dari CI run 53018218438 tersedia
   (Cliepp-windows-installer-cbf4ae1955f23353dc58c153c57b9414e1e2886f,
   Cliepp-0.1.9-setup.exe 94.530.508 B).
4. Tes PC Windows (BELUM dilaksanakan): install -> buka app -> label
   versi di /api/config + header, import video copy, render, dialog,
   drop file, updater check, capture instant clip F8/tray/autostart,
   tutup app (proses anak mati), shortcut/autostart default mati,
   uninstall tanya data.
5. Lolos + Sul bilang publish -> baru tag `v*` (harus cocok versi
   `rust/app/Cargo.toml`) untuk Release. Checkpoint lagi, secret
   scan sebelum publish.

## Wave 10 instant clip (2027-01-01)
- Selesai kode: `instant.rs`, route `/api/instant/status|settings|start|stop|save`,
  UI `static/wave10.js/css` panel setting + indikator REC selalu terlihat.
- Default mati; buffer 60 dtk, F8, tray/autostart opt-in eksplisit.
  Capture Windows ffmpeg ddagrab segment 2 dtk, encoder auto
  nvenc/qsv/amf/libx264, ring cap durasi+byte, save ke library.
- Bukti VM synthetic: buffered 6,0 dtk/3 segmen, dropped 1 saat cap
  6 dtk, save MP4 6,048 dtk h264+aac 2.920.617 B masuk library.
  cargo test 125/125, clippy/fmt bersih, replay 189/199 (index bytes
  berubah wave10, sisa gagal lama).
- Gap: audio sistem/mic belum ter-wire; Windows ddagrab/hotkey/
  tray/autostart/GPU encode belum terbukti di PC (spike PC belum
  dilaksanakan). Spike persis di `rust/research/instant-clip.md`.
  Publish tetap DITAHAN.
