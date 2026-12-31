# Desain CLI Rust (wave 0)

Permukaan CLI tidak berubah bentuk: `clipx {run,doctor,app}`, flag sama,
help teks asli di-embed persis, error argparse ditiru teks + exit code-nya
(replay 10/10, `app-cases/cli/`). Parser manual, bukan clap (ponytail:
permukaan kecil, teks harus persis; pelajaran GT-Review).

Beda jujur wave 0:
- `doctor`: baris label build Rust + cek ffmpeg PATH; doctor penuh wave 8.
  Asli di Linux crash `creationflags` (Windows-only), di Windows jalan.
- `run <video ada>`: error jelas belum diport, exit 1. `run` file tidak
  ada: `video not found: <path>` exit 1, sama asli.
- `run --segment abc`: asli traceback ArgumentTypeError exit 1 (parse
  manual di luar argparse). Rust wave 0 belum memvalidasi isi segment;
  validasi + bentuk errornya diputuskan wave pipeline, dicatat di sini
  supaya tidak hilang.
- `app`: server axum saja + cetak URL; shell Tauri wave 8.

## Usulan terbuka (belum keputusan)
`--json` aditif ala GT-Review/CLI-Anything untuk `doctor` dan `run`:
satu objek JSON di stdout, mode default tetap persis asli, exit code
deterministik, error JSON `{"state":"error","error":"..."}`.
Keuntungan: agent bisa mengemudikan CLI tanpa parse prosa.
Biaya: permukaan baru yang harus dirawat + SKILL.md CLI.
Menunggu keputusan Sul (open question 2 di MAP.md). Belum diimplementasi.

## Keputusan wave 1 (ADR-012)
Sul setujui --json aditif 2026-12-31. Bentuk: `doctor --json` satu objek
JSON stdout (state/version/git/os/ffmpeg), `run --json` error sebagai
{"state":"error","error":"..."} di stdout dengan stderr + exit code sama
asli. Mode tanpa --json tidak berubah byte-nya. Command lain menyusul
saat wired penuh (run pipeline, app shell).
