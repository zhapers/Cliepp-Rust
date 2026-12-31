# Cliepp (Rust) — release notes draft

Belum rilis. Draft ini diisi final saat tag pertama.

## Persyaratan CPU

Baseline **x86-64-v3**: Intel Haswell (2013) atau lebih baru, atau
AMD Ryzen. CPU lebih tua bisa crash fitur AI dengan error
illegal instruction. (Baseline binary ONNX Runtime; diterima Sul
2026-12-31.)

## Portable

- Folder portable: `portable.txt` di samping exe = semua data di
  `.\data` di dalam folder. Tidak menulis registry/AppData/shortcut/
  service/autostart. Hapus folder = bersih total.
- Butuh **Microsoft Edge WebView2 Runtime** (komponen sistem
  Microsoft, bawaan Windows 11 dan Windows 10 ter-update; tidak
  diinstall diam-diam oleh Cliepp).
- Exe belum ditandatangani (unsigned): SmartScreen bisa menampilkan
  peringatan — "More info" → "Run anyway".

## Komponen pihak ketiga

- ffmpeg/ffprobe 9.1 essentials build (gyan.dev), GPLv3, lisensi di
  `licenses/ffmpeg-LICENSE-GPLv3.txt`. Pin SHA-256 zip
  `b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd`.
  Alternatif BtbN gpl-shared dievaluasi wave 7 (ADR-024): subset
  kirim compressed lebih besar, jadi essentials dipertahankan.
- yt-dlp 2026.12.12, lisensi di `licenses/`. Update yt-dlp hanya
  lewat tombol eksplisit di app.
- Model vision (YuNet, PP-HumanSeg, MODNet) dan whisper GGML diunduh
  terpisah saat pertama dipakai, hash terpin.

## Kredensial

API key tersimpan enkripsi ganda di perangkat (XChaCha20-Poly1305 +
DPAPI Windows), tanpa pengecualian localhost. Key hanya dikirim ke
base URL yang dipilih user.
