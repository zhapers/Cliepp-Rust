# AGENTS.md — Cliepp-Rust

Rewrite Rust dari `zhapers/Cliepp-Python` (referensi read-only, jangan
diubah). Tauri 2 + axum localhost, frontend lama + redesign wave 9
(`static/wave9.js`/`wave9.css`), paritas fitur penuh, installer NSIS
Windows saja (ADR-026). Publish ditahan; instant clip wave 10 selesai kode (ADR-028), Windows belum terbukti. Status per wave: `rust/MAP.md` +
`rust/HANDOFF.md`. Keputusan terkunci: `rust/DECISIONS.md` (ADR).

## Peta folder

```text
Cliepp-Rust/
  README.md, README.id.md   README bilingual EN/ID, sejajar heading
  AGENTS.md                 file ini
  CONTRIBUTING.md           larangan kredensial + prosedur bocor
  .github/workflows/        windows-installer.yml (workflow CI aktif)
  .gitignore                blokir kredensial/data/artefak di semua level
  .gitleaks.toml            allowlist key palsu test untuk secret-scan CI
  assets/                   gambar README (hero.svg)
  static/                   frontend vendor utuh dari Cliepp-Python
    fonts/                  font UI; binary woff2/png/ico sebagai .b64
  rust/
    app/                    crate utama (Cargo.toml, build.rs, src/)
      src/                  modul per domain: main, config, storage,
                            project, media, credentials, presets,
                            hook, posts, sfx, ai_meta, captions,
                            timeline, speakers, transcribe, face,
                            background, gpu, export, vfx, reframe,
                            fetch, pipeline, shell, updater
      tauri.conf.json       config shell (frontendDist ../../static)
      icons/                icon.png/.ico sebagai .b64 (build.rs decode)
    app-cases/              rekaman perilaku asli: cli/, http/, replay.py
    research/               riset dependensi (whisper, ort, shell, font)
    obligations.py          hitung obligations rust-anything dari kasus
    MAP.md DECISIONS.md GLOSSARY.md ROUTES.md CLI-DESIGN.md
    HANDOFF.md obligations-source.toml
  packaging/                windows-installer.yml (arsip/salinan
                            byte-identik workflow), installer.nsi,
                            THIRD-PARTY.md, decode-assets.py, hooks/,
                            release-notes-draft.md
```

Root hanya README/AGENTS/CONTRIBUTING/.gitignore/.gitleaks.toml.
Tidak ada folder kosong, tidak ada file nyasar. Nama lowercase-kebab
kecuali dokumen baku.

## Command exact

```sh
# test + lint (Linux dev; TMPDIR wajib di VM Muse, /tmp kecil)
TMPDIR=$HOME/workspace/.tmp-cargo cargo test --locked --manifest-path rust/app/Cargo.toml
TMPDIR=$HOME/workspace/.tmp-cargo cargo clippy --all-targets --locked --manifest-path rust/app/Cargo.toml -- -D warnings
cargo fmt --manifest-path rust/app/Cargo.toml --check
# server dev (port bebas; CLIPX_HOME folder data sementara)
CLIPX_HOME=/tmp/cliepp-home CLIEPP_PORT=38177 rust/app/target/debug/cliepp app --headless
# replay kasus HTTP terekam lawan server yang jalan (home kosong baru)
python3 rust/app-cases/replay.py http://127.0.0.1:38177 /tmp/cliepp-home
# decode binary static .b64 ke lokasi asal
python3 packaging/decode-assets.py
# ort di VM Muse: CDN pyke 403, pakai ORT dinamis resmi lokal
# (Cargo.toml tetap download-binaries statis untuk CI Windows)
export ORT_LIB_PATH=$HOME/workspace/tools/ort-1.31/onnxruntime-linux-x64-1.31.0/lib
export ORT_PREFER_DYNAMIC_LINK=1 LD_LIBRARY_PATH=$ORT_LIB_PATH
# spike vision di luar repo (model+fixture tidak masuk repo, ADR-023)
CLIEPP_SPIKE_DIR=<folder model> CLIEPP_SPIKE_RGB=<rgb mentah> CLIEPP_SPIKE_W=512 CLIEPP_SPIKE_H=512 CLIEPP_SPIKE_OUT=<folder> TMPDIR=$HOME/workspace/.tmp-cargo cargo test --release --locked --manifest-path rust/app/Cargo.toml spike_vision_models -- --ignored --nocapture
# spike whisper tiny+VAD di luar repo (model tidak masuk repo, ADR-021)
CLIEPP_SPIKE_DIR=$HOME/workspace/.tmp-cargo/whisper-test CLIEPP_SPIKE_AUDIO=<audio> TMPDIR=$HOME/workspace/.tmp-cargo cargo test --locked --manifest-path rust/app/Cargo.toml spike_whisper_tiny -- --ignored --nocapture
# obligations rust-anything (angka apa adanya, jangan waive sepihak)
python3 rust/obligations.py
```

Build Windows `.exe` + rilis = GitHub Actions `windows-latest`, bukan
VM/laptop. Workflow AKTIF di `.github/workflows/windows-installer.yml`;
salinan di `packaging/windows-installer.yml` hanya arsip/sinkron dan
harus byte-identik. Secret scanning + push protection repo sudah
enabled (terverifikasi via GitHub API); job `secret-scan` (gitleaks)
wajib lolos (`needs: secret-scan`) sebelum build/artifact/release.
Push `main` = artifact installer NSIS saja; tag `v*` = build +
GitHub Release, dengan cek tag `v*` harus cocok versi
`rust/app/Cargo.toml`. **Publish rilis tetap DITAHAN** menunggu
bukti CI Windows + spike PC Sul + izin Sul: jangan tag/release sebelum
itu; jangan klaim CI sudah lolos atau spike PC sudah lolos sebelum ada
bukti. Distribusi tetap installer NSIS saja (ADR-026). Instant clip
wave 10: buffer 60 detik, hotkey F8, tray/autostart opt-in default
mati, indikator selalu terlihat. Frontend `static/` terpisah di samping
exe, termasuk `wave9.js`/`wave9.css` redesign.

## Aturan keras

- **Secret scan sebelum commit/push**, tiap batch: pola key/token/
  private-key + assignment secret atas file persis yang naik, `.env`
  tidak pernah ikut, hasil dilaporkan. Lihat CONTRIBUTING.md.
- **Kredensial lokal enkripsi ganda, tanpa pengecualian localhost**
  (ADR-014): XChaCha20-Poly1305 + data key dibungkus DPAPI user scope
  di Windows. Tidak ada fallback plaintext, `.env` tidak menyimpan key.
  API/log hanya `has_key` + hint 4 terakhir.
- **Installer saja, portable dibatalkan** (ADR-026, keputusan Sul):
  distribusi hanya installer NSIS, Program Files, shortcut opsional,
  uninstaller resmi, data di `%LOCALAPPDATA%\clipx` (folder lama
  Python); autostart hanya bila user centang eksplisit (default
  tidak), uninstaller menghapusnya, tanpa service. App ditutup =
  semua proses anak mati. WebView2 Runtime komponen sistem
  Microsoft, dinyatakan jujur, tidak diinstall diam-diam. Zip
  payload update internal updater bukan distribusi portable.
- **Memory leak diwaspadai** (ADR-016): cache/queue wajib batas +
  eviction, job registry dibersihkan TTL, cancel membunuh process
  tree, buffer besar stream/drop, session model release saat idle.
  `Box::leak`/`mem::forget` dilarang tanpa alasan tertulis.
- Frontend `static/` jangan diubah tanpa alasan tercatat; perilaku
  API/format data sama versi Python (ADR-003).
- Error file selalu dengan path persis; label versi+hash di respons.
  Jangan bangun path native dengan prefix string (os error 161).
- Write file data atomic (tmp + fsync + rename).
- Workflow CI aktif di `.github/workflows/windows-installer.yml`
  (salinan arsip di `packaging/windows-installer.yml`); secret
  scanning + push protection sudah enabled (terverifikasi via GitHub
  API). Publish rilis tetap DITAHAN sampai bukti CI Windows + spike
  PC Sul + izin Sul.

## Known gaps (jujur, per wave 9)

- Route ter-wire penuh 96/96, fallback NOL (+ route shell
  `/api/_shell/window` token). Shell Tauri + updater + dialog/reveal
  + CLI doctor/run penuh terimplementasi; perilaku Windows-nya
  (frameless/drag/dialog/updater apply/NSIS/DPAPI) belum terbukti
  sampai CI + PC Sul. Redesign wave 9 selesai; publish rilis tetap
  ditahan, instant clip wave 10 terimplementasi (ADR-028); capture/hotkey/tray Windows belum terbukti CI+PC Sul, audio sistem/mic belum ter-wire.
- Vision tier ADR-023 (Low PP-HumanSeg default, Medium/High MODNet
  sisi pendek 320/512, u2netp dibuang) + YuNet + kustom .onnx DWYOR
  gerbang format keras jalan; ort statis Windows + CDN pyke di CI
  belum terbukti, baseline CPU x86-64-v3 diterima Sul (CPU
  2013+/Haswell/Ryzen; CPU tua bisa illegal instruction fitur AI).
- ffmpeg tetap essentials gyan.dev pin hash (ADR-024): BtbN
  gpl-shared hash resmi ketemu + lengkap, tapi subset kirim
  compressed 80.129.118 B > essentials 77.727.469 B; zip sumber
  BtbN lebih kecil, folder terpasang lebih kecil, payload akhir
  tidak lebih ramping. Essentials dipertahankan (keputusan Sul).
- Model custom HF/CT2 ditolak jujur; custom whisper = file `.bin`
  GGML lokal (ADR-021). Build Windows whisper-rs butuh CMake +
  libclang (`LIBCLANG_PATH` di workflow CI, belum teruji CI).
- Audio tanpa speech: bahasa `und` (tidak ada deteksi tanpa decode).
- Kode `cfg(windows)` (DPAPI, registry font) belum terkompilasi target
  Windows di VM; verifikasi via GitHub Actions + tes PC Sul.
- Teks UI kredensial sudah "terenkripsi di perangkat" EN+ID
  (ADR-020, izin Sul wave 3).
