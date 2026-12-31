<div align="center">
  <img src="https://raw.githubusercontent.com/zhapers/Cliepp-Python/main/clipx/static/cliepp.png" alt="Logo Cliepp" width="76" height="76">

# Cliepp

<strong>Video panjang jadi klip pendek siap upload — lokal di Windows, sekarang pakai Rust</strong><br>
<sub>Ubah rekaman panjang menjadi klip vertikal &amp; multi-format siap media sosial dengan takarir kata-per-kata beranimasi, lajur pembicara, dan timeline multitrack bergaya CapCut.</sub>

<img src="https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-100F0E?style=for-the-badge&logo=windows&logoColor=FFD166" alt="Windows 10/11">
<img src="https://img.shields.io/badge/Rust-stable-100F0E?style=for-the-badge&logo=rust&logoColor=FFD166" alt="Rust">
<img src="https://img.shields.io/badge/Tauri-2-100F0E?style=for-the-badge&logo=tauri&logoColor=FFD166" alt="Tauri 2">
<img src="https://img.shields.io/badge/Formats-9%3A16%20%C2%B7%201%3A1%20%C2%B7%2016%3A9-100F0E?style=for-the-badge" alt="9:16, 1:1, 16:9">
<img src="https://img.shields.io/badge/Status-In%20Development-FFD166?style=for-the-badge&labelColor=100F0E" alt="Dalam pengembangan">

<a href="README.md">English</a> &nbsp;·&nbsp;
**Bahasa Indonesia** &nbsp;·&nbsp;
<a href="#status">Status</a> &nbsp;·&nbsp;
<a href="#highlights">Fitur Utama</a> &nbsp;·&nbsp;
<a href="#architecture">Arsitektur</a> &nbsp;·&nbsp;
<a href="#cli">CLI</a> &nbsp;·&nbsp;
<a href="#requirements">Spesifikasi</a>

<img src="assets/hero.svg" alt="Cliepp — video panjang jadi klip pendek siap upload" width="100%">

</div>

---

Cliepp adalah aplikasi desktop Windows yang mengubah video panjang (file lokal atau tautan YouTube) menjadi klip siap upload berasio `9:16`, `1:1`, atau `16:9`, dengan takarir kata-per-kata beranimasi, lajur pembicara, dan timeline multitrack bergaya CapCut. Repositori ini adalah **penulisan ulang Rust** dari [zhapers/Cliepp-Python](https://github.com/zhapers/Cliepp-Python), dengan target paritas fitur penuh terhadap versi Python-nya.

> [!NOTE]
> **Kerja lokal dan panggilan AI.** Transkripsi dan render berjalan di komputer Anda. Panggilan AI — pemilihan bagian menarik, terjemahan, dan pemeriksaan salah ketik — mengirim transkrip, teks, dan waktu ke endpoint yang Anda atur. Koneksi jaringan hanya diperlukan untuk endpoint AI, impor YouTube, unduhan model, dan pemeriksaan pembaruan.

<a name="status"></a>
## 🚧 Status

**Porting selesai di kode, redesign UI selesai (wave 9), instant clip terimplementasi (wave 10) — tapi belum ada rilis atau unduhan, sengaja ditahan.** Semua 96 route API plus route wave 9 library/cut-ranges/waveform, shell Tauri 2, updater, CLI, dan packaging installer NSIS sudah terimplementasi dan teruji di Linux. Redesign menambah library folder manual dengan favorit, sampah, dan pencarian transkrip, potong kata di transkrip (tandai dulu sebagai draft, lalu terapkan), serta timeline video/caption/waveform. **Publish rilis pertama tetap ditahan** sampai build Windows pertama lewat GitHub Actions lolos tes PC asli — perilaku Windows belum terbukti sebelum itu. Instant clip opt-in dan default mati (ring buffer 60 detik, hotkey F8, tray/autostart hanya bila diaktifkan eksplisit, indikator rekam selalu terlihat); capture Windows belum terbukti sampai tes PC. Distribusi tetap **installer NSIS saja**.

Mau pakai Cliepp sekarang? Pakai versi Python-nya: **[zhapers/Cliepp-Python](https://github.com/zhapers/Cliepp-Python)**, dengan rilis portable dari [zhapers/Cliepp](https://github.com/zhapers/Cliepp/releases/latest). Data project dan pengaturan dirancang tetap kompatibel antar kedua versi, jadi project yang sudah ada bisa dilanjutkan saat versi Rust rilis.

<a name="highlights"></a>
## ✨ Fitur Utama

| Bagian | Kemampuan |
|---|---|
| **Pemilihan Klip AI** | Hasilkan **1–30 klip** sekaligus lewat prompt kustom (*Moments to find*) atau analisis video penuh, lengkap dengan skor viral (`0–100`), kalimat pembuka, serta takarir sosial & tagar siap upload. |
| **Transkrip & Pembicara** | Transkripsi lokal `whisper.cpp` (model GGML), pengelompokan pembicara ke lajur teks terpisah dengan label perkiraan (maksimal 6), terjemahan AI yang mempertahankan pembicara, pemeriksaan salah ketik AI, edit langsung di timeline (`double-click`), dan **Spasi = kata baru** di Popup Kata mengambang. |
| **Pratinjau Ganda & Bingkai** | Kanvas **EDIT** + **OUTPUT** berdampingan, tata letak default **Split 35% / 65%**, pelacakan wajah ONNX, pembingkaian blur/center/face, dan panduan safe area TikTok/Reels/Shorts. |
| **Timeline, Audio & VFX** | Transisi potongan halus (`Fade`, `Fade White`, `Fade Black`, `Slide`), trek Audio & SFX dengan waveform & keyframe volume, penghapusan latar ONNX, overlay, dan `+ Tambah klip custom` inline. |
| **Gaya Takarir & Brand Kit** | Preset dan animasi (`Pop`, `Bounce`, `Highlight`, `Fade`, `Rise`, `Zoom`, `Typewriter`), dukungan penuh font Windows, watermark, intro/outro, dan hook bergaya. |
| **Library & Potong Transkrip** | Folder manual (tanpa sortir otomatis), favorit, sampah, dan pencarian nama project, judul clip, dan kata transkrip; pilih kata di transkrip, tandai dulu sebagai draft, lalu terapkan potongannya. |
| **Installer & Pembaruan Otomatis** | Installer NSIS dengan uninstaller resmi Windows, data di `%LOCALAPPDATA%\clipx`, notifikasi pembaruan GitHub Release di bar atas, dan sakelar **Auto-update** on/off di **Pengaturan > Pembaruan**. |

<a name="architecture"></a>
## 🏗️ Arsitektur

Antarmuka versi Python dipertahankan dan diperluas layer redesign wave 9; semua di belakangnya ditulis ulang pakai Rust.

```mermaid
flowchart LR
    UI["Shell Tauri 2<br/>(WebView2)"] --> API["Server axum<br/>localhost"]
    FE["Frontend web yang ada<br/>(tidak diubah)"] --> API
    API --> W["whisper.cpp<br/>transkripsi"]
    API --> O["Model ONNX<br/>wajah + latar"]
    API --> F["ffmpeg / ffprobe<br/>render"]
    API --> Y["yt-dlp<br/>impor YouTube"]
    API --> L["Provider AI<br/>kompatibel OpenAI"]
```

| Bagian | Versi Python | Versi Rust |
|---|---|---|
| Shell desktop | pywebview | **Tauri 2** (WebView2) |
| Server API lokal | FastAPI + uvicorn | **axum** di localhost, API yang sama |
| Frontend | HTML/CSS/JS statis | **Frontend yang sama + layer redesign wave 9** |
| Transkripsi | faster-whisper (CTranslate2) | **whisper.cpp** (model GGML) |
| Pelacakan wajah & penghapusan latar | MediaPipe | Model **ONNX** |
| Render & impor | ffmpeg + yt-dlp | **ffmpeg + yt-dlp**, binary eksternal dibundel |
| Pengemasan | Folder portable PyInstaller | **Installer NSIS saja**, dibangun GitHub Actions |

<a name="cli"></a>
## ⌨️ CLI &amp; Penyedia AI

### Perintah CLI

CLI mempertahankan perintah dan flag yang sama seperti versi Python:

```powershell
cliepp doctor
cliepp run talk.mp4 -d "focus on the pricing argument" -n 4 --reframe face
cliepp run talk.mp4 --segment 1:20-2:05 --segment 4:10-5:00
cliepp app
```

| Flag | Deskripsi |
|---|---|
| `-o, --out` | Folder output (default `clips/<video stem>`) |
| `-n, --clips` | Jumlah klip yang diminta |
| `--min`, `--max` | Batas durasi klip dalam detik (default `30–90`) |
| `-d, --direction` | Arahan prompt bebas atau rentang waktu |
| `--reframe` | `blur` (default), `center`, `face` |
| `--segment START-END` | Potong manual tanpa LLM, bisa diulang |
| `--transcript PATH` | Gunakan ulang atau tulis JSON transkrip |
| `--no-captions` | Render tanpa takarir yang dibakar |

### Penyedia AI

Atur di **Pengaturan** di aplikasi atau di file `.env` (lihat [`.env.example`](https://github.com/zhapers/Cliepp-Python/blob/main/.env.example) versi Python):

| Provider | Default Base URL | Default Model |
|---|---|---|
| `openai` | `https://api.openai.com/v1` | `gpt-4o-mini` |
| `gemini` | `https://generativelanguage.googleapis.com/v1beta/openai` | `gemini-2.5-flash` |
| `groq` | `https://api.groq.com/openai/v1` | `llama-3.3-70b-versatile` |
| `anthropic` | `https://api.anthropic.com/v1` | `claude-opus-5-5` |
| `custom` | `http://127.0.0.1:11434/v1` | Sesuaikan `LLM_MODEL` |

- Endpoint apa pun yang kompatibel dengan OpenAI dapat dipakai (`localhost` tidak memerlukan API key).
- Model cadangan didukung lewat `LLM_FALLBACK_MODELS` (dipisahkan koma) dengan `LLM_FALLBACK_MODE=manual|auto`, pindah otomatis saat rate-limit `429`, error `5xx`, atau respons bermasalah.

<a name="requirements"></a>
## 💻 Spesifikasi Sistem

Cliepp mendukung **Windows 10 (64-bit) ke atas** (Windows 10 versi 1809+ dan Windows 11).

| Komponen | Minimum | Recommended |
|---|---|---|
| **Sistem Operasi** | **Windows 10 64-bit** (versi 1809 / build 17763 atau lebih baru) | **Windows 10 22H2** atau **Windows 11 64-bit** |
| **Prosesor (CPU)** | x64 baseline **x86-64-v3** *(Intel Haswell 2013+ / AMD Ryzen+; 4 core direkomendasikan)* — CPU lebih tua bisa crash fitur AI (illegal instruction) | x64 **6–8 Core+** *(Intel Core i5/i7 Gen 10+ / AMD Ryzen 5 3600+)* |
| **RAM** | **8 GB RAM** *(cukup untuk model Whisper `Low / small` & render 720p/1080p)* | **16 GB RAM+** *(nyaman untuk model `Medium` / `Best Large-v3 Turbo` & proyek panjang)* |
| **GPU / Grafis** | Integrated GPU (Intel UHD / AMD Vega) atau GTX 10-series *(fallback CPU `libx264` otomatis aktif)* | GPU dengan hardware encoder (**NVIDIA NVENC** GTX 1650/RTX+, **Intel QSV**, atau **AMD AMF**) |
| **Penyimpanan** | Ruang kosong untuk aplikasi terpasang, model Whisper `small` (~500 MB unduhan pertama), dan hasil render | **15 GB+ SSD** *(untuk model Whisper lebih besar & file export)* |
| **Runtime** | **Microsoft Edge WebView2 Runtime** *(bawaan Windows 11 & mayoritas Windows 10 ter-update; FFmpeg dan FFprobe sudah dibundel)* | Windows 10/11 dengan **WebView2 Runtime** terbaru |
| **Khusus Mode Source** | Rust stable, Tauri CLI, & `FFmpeg` dengan dukungan `libass` | Rust stable + Tauri CLI di Windows 11 |
| **Jaringan** | Internet untuk API penyedia AI (`Gemini`/`Groq`/dll) atau LLM lokal (`Ollama`), serta unduh model awal | Koneksi stabil untuk impor YouTube, auto-update, & unduh model |

<a name="storage"></a>
## 💾 Penyimpanan Data

- **Aplikasi terpasang**: project, hasil export, pengaturan, dan cache model disimpan di **`%LOCALAPPDATA%\clipx`** (folder versi Python, data lama terbaca; `CLIPX_HOME` hanya override dev/test).
- File video lokal hanya direferensikan, tidak disalin, sehingga menghapus project tidak menghapus video asli.
- Format project dan pengaturan tetap kompatibel dengan versi Python.

### Installer

Cliepp Windows dirilis sebagai **installer NSIS saja** — tidak ada versi portable. Install ke Program Files dengan shortcut opsional dan entri uninstaller resmi Windows. Data user terpisah di `%LOCALAPPDATA%\clipx`; uninstall bertanya data dihapus atau disimpan (default simpan, path disebutkan). Autostart mati kecuali kamu centang eksplisit saat install, dan uninstaller menghapusnya. Tidak ada service yang dipasang.

Satu pengecualian jujur: **Microsoft Edge WebView2 Runtime** adalah komponen sistem Microsoft (bawaan Windows 11 dan mayoritas Windows 10 ter-update). Cliepp tidak menginstall-nya diam-diam — bila belum ada, installer memberi tahu dan kamu yang memutuskan.

API key yang kamu masukkan disimpan **terenkripsi ganda** (AEAD level app + kunci dibungkus DPAPI Windows), termasuk key AI lokal seperti Ollama/LM Studio — tanpa pengecualian localhost, tidak pernah plaintext di `.env`. Di user/mesin Windows lain key tidak terbaca; masukkan ulang.

### Struktur Repo

```text
.github/workflows/  workflow CI (windows-installer.yml, aktif)
assets/      gambar README
static/      frontend vendor utuh, fonts/ di dalamnya
rust/app/    crate Rust: modul per domain di src/
rust/app-cases/  rekaman perilaku asli (cli/, http/)
rust/research/   riset dependensi
packaging/   salinan arsip workflow (installer), script NSIS, decode aset, hooks
```

<a name="build"></a>
## 🧑‍💻 Build dari Kode Sumber

Installer NSIS Windows dihasilkan oleh **GitHub Actions** — workflow aktif di `.github/workflows/windows-installer.yml` (salinan di `packaging/windows-installer.yml` hanya arsip/sinkron). Secret scanning + push protection sudah enabled (terverifikasi via GitHub API), dan job build butuh job `secret-scan` lolos. Publish rilis tetap **DITAHAN** menunggu bukti CI Windows, spike PC Sul, dan izin Sul; CI belum diklaim lolos dan tes PC belum diklaim lolos. Build dari kode sumber butuh **Rust stable** (plus CMake + libclang untuk whisper.cpp, dan library dev GTK/WebKit di Linux) dan **FFmpeg** dengan dukungan `libass` untuk pengembangan: `cargo test --locked --manifest-path rust/app/Cargo.toml`, lalu `cliepp app` (desktop) atau `cliepp app --headless` (server saja). Sampai rilis pertama yang ditahan itu keluar, versi Python di atas yang dipakai.

<a name="notes"></a>
## 📝 Catatan, Atribusi &amp; Lisensi

- Implementasi independen (bukan fork), terinspirasi dari [yt-short-clipper](https://github.com/jipraks/yt-short-clipper) (MIT). Untuk lisensi komponen pihak ketiga, lihat [THIRD-PARTY.md](https://github.com/zhapers/Cliepp-Python/blob/main/THIRD-PARTY.md) versi Python.
- Whisper berjalan lokal di CPU secara default (~500 MB unduhan pertama untuk model `small`). Encoding GPU (**NVENC / QSV / AMF**) diatur di **Pengaturan > Render**.
- Gunakan hanya untuk video yang Anda miliki atau memiliki izin penggunaan.
- Repositori ini belum punya file lisensi; lisensi akan ditambahkan sebelum rilis pertama.
