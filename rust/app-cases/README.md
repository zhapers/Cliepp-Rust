# Kasus terekam perilaku asli

- `cli/` — 12 kasus CLI asli dijalankan di VM Linux 2026-12-31
  (python3 3.12.3, CLIPX_HOME sementara, HEAD cf1c833): help, version,
  error argparse, run file hilang, doctor. Tiap file: command, exit,
  stdout, stderr apa adanya. Path home sementara diganti `$CLIPX_HOME`.
  Catatan: doctor asli crash di Linux (`creationflags` Windows-only,
  media.py CREATE_NO_WINDOW) dan `--segment abc` traceback; itu perilaku
  asli di Linux, bukan target Windows.
- HTTP asli TIDAK terekam wave 0: fastapi/uvicorn tidak terpasang di VM
  dan pip install dilarang tanpa izin Sul. Bentuk `GET /api/config`
  diturunkan dari handler web.py:315 + default config/storage/gpu yang
  dijalankan langsung; `fonts` asli Windows-only (winreg) jadi kosong di
  skeleton. Inventaris 96 route ada di `../ROUTES.md`.
- Replay Rust vs rekaman CLI: 10/10 persis untuk kasus help/version/
  error (doctor + bad-segment dikecualikan, lihat CLI-DESIGN.md).
- Obligations: kasus HTTP kanonis hanya di `http/*.json` repo ini.
  `python3 rust/obligations.py` men-stage `clipx/` asli + kasus terkonversi
  format tool di folder sementara, menjalankan `rust-anything obligations
  --evidence/--check`, lalu menghapus stage. Hasil 2026-12-31 (77 kasus):
  route matched 23/96, uncovered 1.140, blocker lift 1.146
  (6 family belum attest, 0 waived/attested/bound).

- Wave 4 (2026-12-31): kasus HTTP 001-119 (rename 3 digit agar urutan
  sekuens benar). Baru 090-119 whisper/jobs: bentuk direkam dari server
  asli venv terpisah (salinan /tmp, home kosong, tanpa key); respons
  yang menyematkan `config()` asli 500 di Linux (winreg) jadi expected
  Rust 200, nilai preset GGML + penolakan CT2 sesuai ADR-021.
  Replay Rust 108/119, baru 30/30. `transcribe-differential.json`:
  fixture Python asli refine/hallucination/parse_srt/format, 28 kasus
  dicek unit test transcribe.rs.

- Wave 5 (2026-12-31): kasus HTTP 120-137. 120-129 error-path
  direkam server asli venv terpisah (home kosong, tanpa key;
  mediapipe tidak terpasang jadi success-path faces asli tidak
  terekam); 124 literal model cutout diperluas tier ADR-022 jadi
  expected Rust intentional. 130-137 fitur baru expected Rust
  (katalog/select/custom DWYOR/rename palsu/delete), bukan rekaman
  asli. 001 index + 017 models diperbarui intentional (UI vision +
  katalog ADR-022). Fixture replay `exports/fake-onnx.onnx` (MZ)
  dibuat replay.py. Replay Rust 127/137, baru 18/18.
  `face-differential.json`: fixture Python asli interpolate/
  smooth/compress/path/crop/ZNCC, dicek unit test face.rs.

- Wave 6 (2026-12-31): kasus HTTP 138-147 direkam server asli
  venv (home kosong, tanpa key, fixture project proj01; harness
  strip creationflags Windows di Linux, repo asli tidak diubah).
  001 index + 007 gpu + 017/130/131/136/137 models diperbarui
  intentional (tier ADR-023, UI baru, gpu route hidup). Replay
  Rust 138/147, baru 10/10; sisa 9 lama. Fixture replay project
  proj01 di-seed sebelum kasus 138. `render-differential.json`:
  37 kasus Python asli filtergraph/export/gpu/vfx, unit test.

- Wave 8 (2026-12-31): kasus HTTP 178-185 expected Rust
  (updater settings/apply, dialog headless/kind invalid, reveal,
  shell token) + 016 repo default zhapers/Cliepp-Rust intentional
  ADR-025. Replay 176/185, baru 8/8; sisa 9 lama dikenal.
  `cli-replay.py` baru: 10/10 persis, doctor + bad-segment
  dikecualikan tercatat (pesan sama, tanpa crash/traceback asli).
