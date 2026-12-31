# Cliepp CLI for agents

No MCP. Drive the CLI; `--json` is additive and the default mode
keeps the original text/exit codes.

```sh
cliepp doctor --json
cliepp run talk.mp4 -n 4 --reframe face --json
cliepp run talk.mp4 --segment 1:20-2:05 --json   # no LLM needed
cliepp app              # desktop shell (Tauri/WebView2)
cliepp app --headless   # axum server only, prints listening URL
```

- `doctor --json`: one JSON object on stdout (`state`
  `ok|missing`, `version`, `git`, `ffmpeg`, `ffprobe`, `yt_dlp`,
  `llm.has_key` only — never the key, `storage`, `problems`).
  Exit 0 = no problems, 1 = problems found.
- `run --json`: progress lines go to stderr; stdout is exactly one
  JSON object: `{"state":"done","clips":[...],"manifest":...}` or
  `{"state":"error","error":"..."}` with the same stderr line and
  exit code as default mode (1 runtime, 2 usage).
- Credentials are double-encrypted on device; never pass API keys
  as CLI arguments and never read `credentials.json` for values.
- Installed app (NSIS installer only): user data in
  `%LOCALAPPDATA%\clipx`; there is no portable build.
