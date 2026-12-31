# Third-party components in the installer

Bundled external binaries (separate programs, invoked as
subprocesses; Cliepp does not link their libraries):

| Component | Pinned version | License | Source |
|---|---|---|---|
| ffmpeg + ffprobe (gyan.dev essentials build) | 9.1, zip SHA-256 `b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd` | GPLv3 (`licenses/ffmpeg-LICENSE-GPLv3.txt`) | https://www.gyan.dev/ffmpeg/builds/ — corresponding source: https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz plus the gyan.dev build configuration in `licenses/ffmpeg-README.txt` |
| yt-dlp | 2026.12.12, verified against the release `SHA2-256SUMS` | Unlicense for yt-dlp code; the official executable bundles GPLv3+ components (`licenses/yt-dlp-THIRD_PARTY_LICENSES.txt`) | https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.12 |
| Silero VAD model (GGML) | `ggml-silero-v6.2.0.bin`, SHA-256 `2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987` | MIT (Silero) | https://huggingface.co/ggml-org/whisper-vad |
| IBM Plex fonts (in `static/fonts/`) | as vendored | SIL OFL 1.1 (`static/fonts/OFL.txt`) | https://github.com/IBM/plex |

Downloaded on first use (not in the zip), hash-pinned in code:
whisper GGML models (MIT, ggml-org), YuNet face model (MIT,
OpenCV Zoo), PP-HumanSeg (Apache-2.0, PaddleSeg), MODNet
(Apache-2.0 weights). Custom user models are the user's
responsibility (DWYOR gate in the app).

Microsoft Edge WebView2 Runtime is a Microsoft system component,
not bundled and never installed silently by Cliepp.

The ffmpeg/yt-dlp binaries keep their GPL rights: nothing in
Cliepp restricts extracting or redistributing them under their
licenses. Source for the exact bundled versions is linked above
and mirrored by the release page that ships the zip.
