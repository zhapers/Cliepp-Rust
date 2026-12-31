<div align="center">
  <img src="https://raw.githubusercontent.com/zhapers/Cliepp-Python/main/clipx/static/cliepp.png" alt="Cliepp logo" width="76" height="76">

# Cliepp

<strong>Long videos into short, upload-ready clips — local on Windows, now in Rust</strong><br>
<sub>Turn long recordings into social-ready vertical &amp; multi-format clips with animated word-by-word captions, speaker lanes, and a CapCut-style multitrack timeline.</sub>

<img src="https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-100F0E?style=for-the-badge&logo=windows&logoColor=FFD166" alt="Windows 10/11">
<img src="https://img.shields.io/badge/Rust-stable-100F0E?style=for-the-badge&logo=rust&logoColor=FFD166" alt="Rust">
<img src="https://img.shields.io/badge/Tauri-2-100F0E?style=for-the-badge&logo=tauri&logoColor=FFD166" alt="Tauri 2">
<img src="https://img.shields.io/badge/Formats-9%3A16%20%C2%B7%201%3A1%20%C2%B7%2016%3A9-100F0E?style=for-the-badge" alt="9:16, 1:1, 16:9">
<img src="https://img.shields.io/badge/Status-In%20Development-FFD166?style=for-the-badge&labelColor=100F0E" alt="In development">

**English** &nbsp;·&nbsp;
<a href="README.id.md">Bahasa Indonesia</a> &nbsp;·&nbsp;
<a href="#status">Status</a> &nbsp;·&nbsp;
<a href="#highlights">Highlights</a> &nbsp;·&nbsp;
<a href="#architecture">Architecture</a> &nbsp;·&nbsp;
<a href="#cli">CLI</a> &nbsp;·&nbsp;
<a href="#requirements">Requirements</a>

<img src="assets/hero.svg" alt="Cliepp — long videos into short, upload-ready clips" width="100%">

</div>

---

Cliepp is a Windows desktop application that turns long videos (local files or YouTube URLs) into upload-ready clips in `9:16`, `1:1`, or `16:9`, with animated word-by-word captions, speaker lanes, and a CapCut-style multitrack timeline. This repository is the **Rust rewrite** of [zhapers/Cliepp-Python](https://github.com/zhapers/Cliepp-Python), targeting full feature parity with the Python version.

> [!NOTE]
> **Local work and AI calls.** Transcription and rendering run on your computer. AI calls — highlight selection, translation, and typo review — send the transcript, text, and timing to the endpoint you configure. A network connection is needed only for the AI endpoint, YouTube import, model downloads, and update checks.

<a name="status"></a>
## 🚧 Status

**In active development — there is no release or download yet.** The foundation wave (project map, architecture decisions, dependency research, and a Rust front door serving the existing interface) is in progress, with the core engine, transcription, face tracking, and the full API to follow in waves.

Want to use Cliepp today? Use the Python version: **[zhapers/Cliepp-Python](https://github.com/zhapers/Cliepp-Python)**, with portable releases from [zhapers/Cliepp](https://github.com/zhapers/Cliepp/releases/latest). Project and settings data are designed to stay compatible between the two versions, so existing projects carry over when the Rust version ships.

<a name="highlights"></a>
## ✨ Highlights

| Area | Capabilities |
|---|---|
| **AI Clip Selection** | Generate **1–30 clips** at once via custom prompts (*Moments to find*) or full-video analysis, complete with viral score (`0–100`), opening hook, and upload-ready social captions & hashtags. |
| **Transcript & Speakers** | Local `whisper.cpp` transcription (GGML models), speaker grouping onto separate text lanes with approximate labels (up to 6), AI translation that keeps speakers, AI typo review, timeline `double-click` inline edit, and **Space-to-add-word** in the floating Word Popup. |
| **Dual Preview & Framing** | Side-by-side **EDIT** + **OUTPUT** canvases, **Split 35% / 65%** default layout, ONNX face tracking, blur/center/face reframing, and TikTok/Reels/Shorts safe-area guides. |
| **Timeline, Audio & VFX** | Smooth cut transitions (`Fade`, `Fade White`, `Fade Black`, `Slide`), Audio & SFX track with waveform & volume keyframes, ONNX background removal, overlays, and inline `+ Add custom clip`. |
| **Caption Styling & Brand Kit** | Presets and animations (`Pop`, `Bounce`, `Highlight`, `Fade`, `Rise`, `Zoom`, `Typewriter`), full Windows font support, watermark, intro/outro, and styled hooks. |
| **Portable & Auto-Updater** | Self-contained portable folder keeping all data in `.\data`, top-bar GitHub Release update notifications, and an **Auto-update** on/off switch in **Settings > Updates** (target, as in the Python version). |

<a name="architecture"></a>
## 🏗️ Architecture

The Python version's interface is kept as-is; everything behind it is rewritten in Rust.

```mermaid
flowchart LR
    UI["Tauri 2 shell<br/>(WebView2)"] --> API["axum server<br/>localhost"]
    FE["Existing web frontend<br/>(unchanged)"] --> API
    API --> W["whisper.cpp<br/>transcription"]
    API --> O["ONNX models<br/>face + background"]
    API --> F["ffmpeg / ffprobe<br/>render"]
    API --> Y["yt-dlp<br/>YouTube import"]
    API --> L["AI providers<br/>OpenAI-compatible"]
```

| Piece | Python version | Rust version |
|---|---|---|
| Desktop shell | pywebview | **Tauri 2** (WebView2) |
| Local API server | FastAPI + uvicorn | **axum** on localhost, same API |
| Frontend | Static HTML/CSS/JS | **Same frontend, unchanged** |
| Transcription | faster-whisper (CTranslate2) | **whisper.cpp** (GGML models) |
| Face tracking & background removal | MediaPipe | **ONNX** models |
| Render & import | ffmpeg + yt-dlp | **ffmpeg + yt-dlp**, bundled external binaries |
| Packaging | PyInstaller portable folder | **Portable folder**, built by GitHub Actions |

<a name="cli"></a>
## ⌨️ CLI &amp; AI Providers

### CLI Commands

The CLI keeps the same commands and flags as the Python version:

```powershell
cliepp doctor
cliepp run talk.mp4 -d "focus on the pricing argument" -n 4 --reframe face
cliepp run talk.mp4 --segment 1:20-2:05 --segment 4:10-5:00
cliepp app
```

| Flag | Description |
|---|---|
| `-o, --out` | Output folder (default `clips/<video stem>`) |
| `-n, --clips` | Number of highlights to request |
| `--min`, `--max` | Clip duration bounds in seconds (default `30–90`) |
| `-d, --direction` | Free prompt direction or clock range |
| `--reframe` | `blur` (default), `center`, `face` |
| `--segment START-END` | Cut manually without an LLM, repeatable |
| `--transcript PATH` | Reuse or save transcript JSON |
| `--no-captions` | Render without burned captions |

### AI Providers

Configure in **Settings** in the app or in a `.env` file (see the Python version's [`.env.example`](https://github.com/zhapers/Cliepp-Python/blob/main/.env.example)):

| Provider | Default Base URL | Default Model |
|---|---|---|
| `openai` | `https://api.openai.com/v1` | `gpt-4o-mini` |
| `gemini` | `https://generativelanguage.googleapis.com/v1beta/openai` | `gemini-2.5-flash` |
| `groq` | `https://api.groq.com/openai/v1` | `llama-3.3-70b-versatile` |
| `anthropic` | `https://api.anthropic.com/v1` | `claude-opus-5-5` |
| `custom` | `http://127.0.0.1:11434/v1` | Set `LLM_MODEL` to match |

- Any OpenAI-compatible endpoint works (`localhost` needs no API key).
- Fallback models are supported via `LLM_FALLBACK_MODELS` (comma-separated) with `LLM_FALLBACK_MODE=manual|auto`, switching automatically on `429` rate limits, `5xx` errors, or malformed responses.

<a name="requirements"></a>
## 💻 System Requirements

Cliepp supports **Windows 10 (64-bit) and newer** (Windows 10 version 1809+ and Windows 11).

| Component | Minimum | Recommended |
|---|---|---|
| **OS** | **Windows 10 64-bit** (version 1809 / build 17763 or newer) | **Windows 10 22H2** or **Windows 11 64-bit** |
| **CPU** | x64 **x86-64-v3** baseline *(Intel Haswell 2013+ / AMD Ryzen+; 4 cores recommended)* — older CPUs may crash AI features with an illegal-instruction error | x64 **6–8 Core+** *(Intel Core i5/i7 10th Gen+ / AMD Ryzen 5 3600+)* |
| **Memory (RAM)** | **8 GB RAM** *(sufficient for Whisper `Low / small` & 720p/1080p exports)* | **16 GB RAM+** *(recommended for `Medium` / `Best Large-v3 Turbo` & long videos)* |
| **GPU** | Integrated GPU (Intel UHD / Radeon) or GTX 10-series *(CPU `libx264` fallback included)* | Hardware-encoding GPU (**NVIDIA NVENC** GTX 1650/RTX+, **Intel QSV**, or **AMD AMF**) |
| **Storage** | Free space for the portable app, the `small` Whisper model (~500 MB first download), and exports | **15 GB+ SSD** *(for larger Whisper models & exports)* |
| **Runtime (Portable)** | **Microsoft Edge WebView2 Runtime** *(built into Windows 11 & updated Windows 10; FFmpeg and FFprobe are bundled)* | Up-to-date Windows 10/11 **WebView2 Runtime** |
| **Source / Dev Only** | Rust stable, Tauri CLI, & `FFmpeg` with `libass` support | Rust stable + Tauri CLI on Windows 11 |
| **Network** | Internet for AI provider APIs (`Gemini`/`Groq`/etc.) or local LLM (`Ollama`), plus first-time model downloads | Stable broadband for YouTube import, auto-update, & model downloads |

<a name="storage"></a>
## 💾 Data Storage

- **Portable mode** (`portable.txt` next to the executable): projects, exports, `.env`, and model caches live in **`.\data`**.
- **Standard mode / Source**: stored in **`%LOCALAPPDATA%\clipx`** (override with the `CLIPX_HOME` environment variable).
- Local video files are only referenced, never copied, so deleting a project does not delete the original video.
- Project and settings formats stay compatible with the Python version.

### Portable vs Installer

Two different things, on purpose:

| | **Portable (zip)** | **Installer (later)** |
|---|---|---|
| Install | Extract the folder, run | Installs to Program Files |
| Writes outside its folder | **Never** — no registry, no AppData, no shortcuts, no service, no scheduled task, no autostart | Program Files + optional shortcuts + uninstall entry |
| Data | Everything in `.\data` inside the folder | `%LOCALAPPDATA%\Cliepp`, separate from the program |
| Remove | **Delete the folder = fully gone** | Official Windows uninstaller; asks whether to delete user data (default: keep, path shown) |
| Autostart / service | **Never, in any form** | Only if you explicitly tick it during install (default: no); uninstaller removes it |

One honest exception: **Microsoft Edge WebView2 Runtime** is a Microsoft system component (built into Windows 11 and most updated Windows 10). Cliepp never installs it silently — if it is missing, the app tells you and you decide.

API keys you enter are stored **double-encrypted** (app-level AEAD plus a Windows DPAPI-wrapped key), including keys for local AI such as Ollama/LM Studio — no localhost exception, never plaintext in `.env`. Moving the portable folder to another Windows user or machine means keys cannot be read there; re-enter them.

### Repository Layout

```text
assets/      README images
static/      vendored frontend (unchanged), fonts/ inside
rust/app/    Rust crate: modules per domain in src/
rust/app-cases/  recorded original behavior (cli/, http/)
rust/research/   dependency research
packaging/   portable workflow copy, asset decode script, hooks
```

<a name="build"></a>
## 🧑‍💻 Build from Source

The Windows portable build will be produced by **GitHub Actions** — no local compilation needed once releases start. Building from source needs **Rust stable** and the **Tauri CLI** on Windows 10/11 with the WebView2 Runtime, plus **FFmpeg** with `libass` support for development. Final build instructions will land here as the port progresses; until then, the Python version above is the one to run.

<a name="notes"></a>
## 📝 Notes, Attribution &amp; License

- Independent implementation (not a fork), inspired by [yt-short-clipper](https://github.com/jipraks/yt-short-clipper) (MIT). For third-party component licenses, see the Python version's [THIRD-PARTY.md](https://github.com/zhapers/Cliepp-Python/blob/main/THIRD-PARTY.md).
- Whisper runs locally on CPU by default (~500 MB first download for the `small` model). GPU encoding (**NVENC / QSV / AMF**) is configured in **Settings > Render**.
- Use only with videos you own or have permission to use.
- This repository does not carry a license file yet; one will be added before the first release.
