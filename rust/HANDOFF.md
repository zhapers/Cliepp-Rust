# Handoff wave 1 -> wave 2 (2026-12-31)

Baca dulu: MAP.md, DECISIONS.md (ADR-001..013), ROUTES.md, riset relevan.
Skill: rust-anything whole-app, ponytail, caveman, rust-app-development,
portable-desktop-app-releases, cli-anything. Taste/Impeccable tidak.

## Posisi
- Wave 1 checkpoint. Belum commit/push oleh koordinator; parent publish
  sesudah secret scan (hasil wave 1: 0 temuan).
- Repo publik https://github.com/zhapers/Cliepp-Rust, wave 0 terpush
  7d04d30. Working copy ~/workspace/projects/Cliepp-Rust.
- Rust 6.856 baris: config 2.278, storage 1.432, project 729,
  media 291, main 2.126. Dep tetap axum/tokio/serde_json, baru 0.
- Route 20/96 ter-wire, fallback 76/96 = 79,2% (501 route dikenal,
  404 route ngawur, 405 bentuk FastAPI).
- cargo test 25/25, clippy -D warnings bersih, fmt bersih. Linux saja;
  kode Windows (FFI drives, font registry) belum terkompilasi target
  Windows, belum tes PC Sul.
- Rekaman HTTP asli 33 kasus app-cases/http/ (fastapi 0.170.8 venv
  ~/workspace/tools/cliepp-venv, CLIPX_HOME kosong). Replay: 14/33
  persis, 3 asli-500-Linux vs Rust-200, 14 belum terport, 2 body 422
  aproksimasi.
- Obligations 1.169 blocker / 1.163 tanpa kasus, scope clipx/ saja
  (obligations-source.toml di rust/ ini + salinan di repo asli rust/).
  Kasus HTTP belum terhitung tool; satukan lokasi kasus bila Sul setuju.
- static/ teks 11 file hash sama asli. Binary belum masuk repo:
  fonts/*.woff2 (8), cliepp.png, cliepp.ico. Rencana GT-Review: simpan
  .b64 teks, decode saat packaging/CI; atau Sul upload binary via web.
  Sampai itu, font UI + logo/favicon 404 dari static repo sendiri
  (fallback dev clipx/static menutupinya di VM).

## Gap jujur
- Fonts Windows registry HKLM/HKCU belum dibaca (scan folder saja).
- Guard job aktif 409 storage/migrate belum terpicu (jobs wave 7).
- Renders range cutoff UTC; 422 pydantic aproksimasi; error JSON korup
  teks serde. .env root dev Python tidak dibaca. desktop:false.
- config/fonts/gpu bentuk sukses Windows belum terekam (asli crash
  Linux winreg/creationflags); Rust menjawab 200/501 apa adanya.

## Wave 2 berikutnya (teks)
hook, posts, sfx, ai_meta, captions, timeline, speakers + route-nya
(ai usage/prefs/skills, sfx library, layout/split presets bila reframe
parsial cukup, words). captions->vfx->reframe sirkular: ambil bagian
captions yang tidak butuh vfx dulu, catat sisanya. Rekam route wave 2
dari venv yang sama (numpy untuk sfx butuh izin Sul). Checkpoint lagi.
