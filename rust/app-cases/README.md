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
