# Cliepp (Rust) — release notes (draft final, `v0.1.10` sudah rilis)

> **`v0.1.10` sudah terbit** via GitHub Actions run 53038814615
> (commit a59d030). Rilis pertama ini keluar sebelum tes PC Sul;
> publish lanjutan tetap butuh persetujuan Sul. Draft ini jadi final
> untuk rilis lanjutan saat tes PC Windows lolos.
>
> Installer: `Cliepp-0.1.10-setup.exe` 94.673.313 B sha256
> `dd34fb62e9034e0614ce682e2be0e43b22734cf964764bd6f06df7fdb54c0b6f`.
> Payload updater: `Cliepp-windows-update.zip` 123.610.841 B sha256
> `532c1efa9dd1b453bcb72afdb38b266ee0abc00d5c3131a673571a6510ca6c8b`;
> `update-manifest.json` version 0.1.10, full_asset
> `Cliepp-windows-update.zip`. Updater in-app v0.1.9 bisa check dan
> dapat v0.1.10.

## Yang baru di 0.1.10

- Bump versi ke 0.1.10.
- Perbaikan unduh YuNet di Settings.
- Timeline lama dipakai + transkrip wave9 dilipat di bawah pane kanan.
- Anti-tumpukan file updater: sweep file yatim saat start/download,
  hapus stage parsial saat extract gagal, hapus `apply.log` setelah
  apply sukses.
- Toast OS (tauri-plugin-notification) saat update tersedia, lewat
  bridge `/api/_shell/notify` dengan token per-run.
- Verifikasi: CI main run 53036723587 hijau (test 126/126), tag run
  53038814615 hijau. RAM idle ~104 MB: 96 MB dari WebView2
  (Microsoft), binary Rust 6,9 MB; bukan leak, ORT/whisper lazy-load;
  diputuskan tidak dikejar.

## Yang baru di versi Rust

- Shell desktop Tauri 2 (WebView2) membuka server lokal axum;
  antarmuka sama, API sama (96/96 route), data project/pengaturan
  versi Python tetap terbaca.
- Transkrip whisper.cpp (model GGML diunduh ulang, hash terpin),
  deteksi wajah YuNet + cutout ONNX bertier: Low PP-HumanSeg
  (default), Medium MODNet sisi pendek 320, High MODNet 512;
  model kustom `.onnx` DWYOR dengan gerbang format.
- CLI `doctor`/`run`/`app` penuh, `--json` aditif untuk agent.
- Updater GitHub Release bawaan (cek/unduh/pasang + restart),
  digest SHA-256 asset diverifikasi.

## Persyaratan CPU

Baseline **x86-64-v3**: Intel Haswell (2013) atau lebih baru, atau
AMD Ryzen. CPU lebih tua bisa crash fitur AI dengan error
illegal instruction. (Baseline binary ONNX Runtime; diterima Sul
2026-12-31.)

## Installer

- **Installer (NSIS) saja** — tidak ada versi portable (keputusan
  Sul, ADR-026). Program Files, shortcut opsional, uninstaller
  resmi Windows, data di `%LOCALAPPDATA%\clipx` (folder lama versi
  Python, supaya data terbaca). Autostart hanya bila dicentang
  eksplisit saat install (default tidak); uninstaller menghapusnya
  dan bertanya soal data (default simpan). Tidak ada service.
- Butuh **Microsoft Edge WebView2 Runtime** (komponen sistem
  Microsoft, bawaan Windows 11 dan Windows 10 ter-update; tidak
  diinstall diam-diam oleh Cliepp — installer memberi tahu + link
  resmi bila belum ada).
- Exe belum ditandatangani (unsigned): SmartScreen bisa
  menampilkan peringatan — "More info" → "Run anyway".

## Komponen pihak ketiga

- ffmpeg/ffprobe 9.1 essentials build (gyan.dev), GPLv3, lisensi
  di `licenses/ffmpeg-LICENSE-GPLv3.txt`, pin SHA-256 zip
  `b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd`.
  Alternatif BtbN gpl-shared dievaluasi wave 7 (ADR-024): subset
  kirim compressed lebih besar, jadi essentials dipertahankan.
- yt-dlp 2026.12.12 terverifikasi `SHA2-256SUMS` resmi, lisensi di
  `licenses/`. Update yt-dlp hanya lewat tombol eksplisit di app.
- Model VAD Silero GGML dibundel (hash terpin); model vision
  (YuNet, PP-HumanSeg, MODNet) dan whisper GGML diunduh terpisah
  saat pertama dipakai, hash terpin. Detail: `licenses/THIRD-PARTY.md`.

## Kredensial

API key dan token GitHub updater tersimpan enkripsi ganda di
perangkat (XChaCha20-Poly1305 + DPAPI Windows), tanpa pengecualian
localhost, tidak pernah plaintext di `.env`. Key hanya dikirim ke
base URL yang dipilih user. Di user/mesin Windows lain key
tidak terbaca, masukkan ulang.

## Diketahui belum terbukti

CI Windows pertama hijau (run 53018218438, commit cbf4ae1): build,
fmt/clippy, test 125, dan installer NSIS terbukti di windows-latest.
Rilis `v0.1.10` terbit via run 53038814615 (commit a59d030); CI main
run 53036723587 hijau (test 126/126), tag run 53038814615 hijau.
Tes di PC Windows belum dilaksanakan: perilaku window frameless,
drag-drop, dialog, updater apply, installer terpasang, instant clip
capture F8/tray/autostart, toast OS, dan DPAPI baru terbukti di sana.
Exe belum ditandatangani (unsigned). Publish lanjutan tetap butuh
persetujuan Sul setelah tes PC lolos.
