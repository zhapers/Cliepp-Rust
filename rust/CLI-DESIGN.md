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

## Wave 8: CLI penuh (ADR-025)
- `doctor` penuh: ffmpeg+versi, ffprobe, whisper/face/web/shell
  built-in ok, yt-dlp path/missing, webview2 (Windows), llm
  provider/model/key set-missing (tanpa nilai), clips, storage
  summary. Exit 1 bila ada masalah. `--json` satu objek stdout,
  kunci wave 1 dipertahankan + ffprobe/yt_dlp/webview2/llm/storage/
  problems.
- `run` penuh ke pipeline: semua flag asli (`--flag=value` juga),
  header + printer progres sama cli.py, daftar clip + manifest.
  `--json`: progres ke stderr, stdout satu objek done/error.
  `--segment` invalid: pesan sama asli (`expected START-END, got
  'abc'`), exit 1, TANPA traceback Python (beda tercatat).
  Nilai int/float invalid: pesan argparse sama, exit 2.
- `app` = shell Tauri desktop; `app --headless` aditif server saja
  (dev/replay/CI). Tanpa argumen: exe terpasang = app
  (double-click), dev = error argparse sama rekaman.
- Skill agent: `rust/skills/cliepp/SKILL.md`. Tanpa MCP.
