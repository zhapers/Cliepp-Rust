# AGENTS.md — Cliepp-Rust

Rewrite Rust dari `zhapers/Cliepp-Python` (referensi read-only, jangan
diubah). Tauri 2 + axum localhost, frontend lama utuh, paritas fitur
penuh, folder portable Windows. Status per wave: `rust/MAP.md` +
`rust/HANDOFF.md`. Keputusan terkunci: `rust/DECISIONS.md` (ADR).

## Peta folder

```text
Cliepp-Rust/
  README.md, README.id.md   README bilingual EN/ID, sejajar heading
  AGENTS.md                 file ini
  CONTRIBUTING.md           larangan kredensial + prosedur bocor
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
                            fetch, pipeline
    app-cases/              rekaman perilaku asli: cli/, http/, replay.py
    research/               riset dependensi (whisper, ort, shell, font)
    obligations.py          hitung obligations rust-anything dari kasus
    MAP.md DECISIONS.md GLOSSARY.md ROUTES.md CLI-DESIGN.md
    HANDOFF.md obligations-source.toml
  packaging/                windows-portable.yml (salinan workflow,
                            BELUM aktif), decode-assets.py, hooks/,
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
CLIPX_HOME=/tmp/cliepp-home CLIEPP_PORT=38177 rust/app/target/debug/cliepp app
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
VM/laptop. Workflow salinan di `packaging/windows-portable.yml` belum
aktif: Muse GitHub App tidak bisa push `.github/workflows/*` (403);
Sul memasukkannya lewat browser. Jangan klaim CI jalan sebelum itu.
Push `main` = artifact zip portable; tag `v*` = Release; installer
NSIS menyusul sesudah shell Tauri, artefak terpisah dari zip portable.

## Aturan keras

- **Secret scan sebelum commit/push**, tiap batch: pola key/token/
  private-key + assignment secret atas file persis yang naik, `.env`
  tidak pernah ikut, hasil dilaporkan. Lihat CONTRIBUTING.md.
- **Kredensial lokal enkripsi ganda, tanpa pengecualian localhost**
  (ADR-014): XChaCha20-Poly1305 + data key dibungkus DPAPI user scope
  di Windows. Tidak ada fallback plaintext, `.env` tidak menyimpan key.
  API/log hanya `has_key` + hint 4 terakhir.
- **Portable sungguhan** (ADR-015): `portable.txt` di samping exe =
  semua data di `.\data`, dilarang menulis di luar folder (registry,
  AppData, shortcut, service, scheduled task, autostart bentuk apa
  pun, daemon tertinggal). App ditutup = semua proses anak mati.
  Hapus folder = bersih total. WebView2 Runtime komponen sistem
  Microsoft, dinyatakan jujur, tidak diinstall diam-diam.
- **Installer beda jelas** (ADR-015): Program Files, shortcut opsional,
  uninstaller resmi, data di `%LOCALAPPDATA%\Cliepp`; autostart hanya
  bila user centang eksplisit (default tidak), uninstaller menghapusnya.
- **Memory leak diwaspadai** (ADR-016): cache/queue wajib batas +
  eviction, job registry dibersihkan TTL, cancel membunuh process
  tree, buffer besar stream/drop, session model release saat idle.
  `Box::leak`/`mem::forget` dilarang tanpa alasan tertulis.
- Frontend `static/` jangan diubah tanpa alasan tercatat; perilaku
  API/format data sama versi Python (ADR-003).
- Error file selalu dengan path persis; label versi+hash di respons.
  Jangan bangun path native dengan prefix string (os error 161).
- Write file data atomic (tmp + fsync + rename).
- Langkah Sul sendiri di GitHub: aktifkan **Secret scanning + Push
  protection** (Settings → Code security) dan masukkan workflow ke
  `.github/workflows/`; Muse tidak punya izin admin/workflows.

## Known gaps (jujur, per wave 7)

- Route ter-wire penuh 89/96. Sisa 501 wave 8 saja: 5 updater
  (`GET /api/updater`, `POST /api/updater/settings|check|install|apply`)
  + `POST /api/dialog/open` + `POST /api/reveal`. Shell Tauri + CLI
  penuh (`run`/`doctor`) belum; pipeline `run` sudah diport, belum
  di-wire ke CLI.
- Vision tier ADR-023 (Low PP-HumanSeg default, Medium/High MODNet
  sisi pendek 320/512, u2netp dibuang) + YuNet + kustom .onnx DWYOR
  gerbang format keras jalan; ort statis Windows + CDN pyke di CI
  belum terbukti, baseline CPU x86-64-v3 diterima Sul (CPU
  2013+/Haswell/Ryzen; CPU tua bisa illegal instruction fitur AI).
- ffmpeg tetap essentials gyan.dev pin hash (ADR-024): BtbN
  gpl-shared hash resmi ketemu + lengkap, tapi subset kirim
  compressed 80.129.118 B > essentials 77.727.469 B; zip sumber
  BtbN lebih kecil, folder terpasang lebih kecil, zip portable
  tidak lebih ramping. Keputusan akhir Sul sebelum rilis.
- Model custom HF/CT2 ditolak jujur; custom whisper = file `.bin`
  GGML lokal (ADR-021). Build Windows whisper-rs butuh CMake +
  libclang (`LIBCLANG_PATH` di workflow salinan, belum teruji CI).
- Audio tanpa speech: bahasa `und` (tidak ada deteksi tanpa decode).
- Kode `cfg(windows)` (DPAPI, registry font) belum terkompilasi target
  Windows di VM; verifikasi via GitHub Actions + tes PC Sul.
- Teks UI kredensial sudah "terenkripsi di perangkat" EN+ID
  (ADR-020, izin Sul wave 3).
