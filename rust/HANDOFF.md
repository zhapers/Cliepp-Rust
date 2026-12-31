# Handoff wave 0 -> wave 1 (2026-12-31)

Baca dulu: `MAP.md`, lalu `DECISIONS.md`, `ROUTES.md`, riset yang relevan.
Skill sesi berikutnya: rust-anything (whole-app), ponytail, caveman,
rust-app-development, portable-desktop-app-releases, cli-anything bila CLI
disentuh. Taste/Impeccable tidak, UI utuh (ADR-001).

## Posisi
- Wave 0 selesai di checkpoint. Belum commit/push/GitHub call apa pun.
- Repo tujuan publish setelah checkpoint:
  https://github.com/zhapers/Cliepp-Rust — dibuat Sul 2026-12-31, kosong
  branch main, PUBLIC keputusan final Sul (menggantikan private Q7).
- Front door `rust/app` build Linux: cargo test 4/4, clippy -D warnings
  bersih, fmt bersih. Windows belum terverifikasi sama sekali.
- Route nyata: `/`, `/static/*`, `/api/config`, projects/renders/jobs
  kosong-state. 4/96 route handler; fallback 92/96 = 95,8% (501 jujur).
- CLI replay vs asli 10/10 persis. Rekaman 12 kasus di `app-cases/cli/`.
- Obligations: 1.237 blocker lift, 1.231 tanpa kasus, 0 waived/attested/
  bound. Jangan waive/attest/bind tanpa Sul.
- Riset 4 file di `research/`: whisper-rs, ort-face-segmenter,
  axum-tauri-shell, font-and-bundling. Rekomendasi kunci: whisper-rs
  0.16 + GGML quantized + DTW; ort 2.0.0-rc.15 link statis + YuNet
  2026may + u2netp quality / PP-HumanSeg fast; Tauri window External localhost + shim
  pywebview initialization_script, JS nol ubah; fontdb+ttf-parser dengan
  enumerasi registry custom; BtbN gpl-shared pin + yt-dlp.exe pin,
  lisensi GPL wajib masuk zip (gap build sekarang).

## Terblokir / gap jujur
- HTTP asli tidak terekam: fastapi tidak ada di VM, pip install butuh izin
  Sul. Bentuk /api/config dari handler + default modul, bukan rekaman.
- `/api/config` fonts kosong, keybindings/editor default, storage layout
  isolated saja. Itu wave 1.
- doctor/run/app stub jujur. `--segment` isi belum divalidasi.
- Static serving tanpa Range (media route belum terport; tower-http fs
  direncanakan riset shell untuk wave render).
- Proxy fallback ke Python asli tidak dibuat (ADR-009, open question).

## Wave 1 berikutnya (core)
config+media, storage+project (dua pasang sirkular, satu potong),
route settings/storage/projects dasar, fonts Windows (fontdb +
enumerasi registry custom, nama ASS legacy ID 1), baca .env + prefs
tersimpan, layout storage penuh (portable/standar/migrasi).
Kasus check.py terkait (storage architecture, editor prefs, project API)
jadi test Rust. Rekam HTTP asli dulu bila Sul izinkan pip install di venv
terpisah, atau turunkan kasus dari handler + check.py.
Checkpoint lagi ke Sul sesudah wave 1; jangan lompat wave.
