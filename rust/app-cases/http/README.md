# Kasus HTTP asli Cliepp-Python (wave 1)

Direkam 2026-12-31 dari server asli `clipx/web.py` HEAD `cf1c833`
di VM Linux (Python 3.12.3), home sementara kosong, tanpa API key nyata,
tanpa route download/update/render/transkrip/AI/jaringan keluar.
33 kasus, satu file JSON per kasus: `name`, `method`, `path`,
`request_body` (null bila tidak ada), `status`, `content_type`, `body`.
Body JSON disimpan apa adanya sesudah normalisasi di bawah; urutan key
dipertahankan dari respons asli.

## Cara server dijalankan

Venv terpisah khusus rekam (izin Sul, paket ini saja + dependensinya):

```sh
python3 -m venv ~/workspace/tools/cliepp-venv
~/workspace/tools/cliepp-venv/bin/pip install fastapi uvicorn python-multipart
```

Versi persis (`pip list`): fastapi 0.170.8, uvicorn 0.58.0,
python-multipart 0.0.37, starlette 1.11.2, pydantic 2.14.4,
pydantic_core 2.50.5, anyio 4.17.0, click 8.5.1, h11 0.16.0,
annotated-doc 0.0.7, annotated-types 0.9.0, idna 3.22,
opentelemetry-api 1.46.2, typing_extensions 4.16.0,
typing-inspection 0.4.5, pip 24.0.

Command server persis (cwd `~/workspace/projects/Cliepp-Python`,
port bebas 127.0.0.1; rekaman final memakai port 36189):

```sh
CLIPX_HOME=~/workspace/tools/cliepp-record-home \
HOME=~/workspace/tools/cliepp-record-userhome \
HF_HOME=~/workspace/tools/cliepp-record-home/cache/hf \
PYTHONDONTWRITEBYTECODE=1 \
~/workspace/tools/cliepp-venv/bin/uvicorn clipx.web:app \
  --host 127.0.0.1 --port <port-bebas> --log-level warning
```

Env lain dikosongkan (tidak ada `LLM_*`/`OPENAI_API_KEY`/sejenisnya;
repo asli tidak punya `.env`). Ini setara cara resmi `clipx/desktop.py`:
`uvicorn.Config(web.app, host="127.0.0.1", port=..., log_level="warning")`,
tanpa pywebview. `PYTHONDONTWRITEBYTECODE=1` supaya repo asli tidak
tertulis `__pycache__`. Server dimatikan sesudah rekam. Urutan kasus
penting: semua GET keadaan kosong dulu, `PUT /api/settings/keyboard`
kasus 32 menulis `keyboard.json` di home sementara, kasus 33 membaca
`/api/config` sesudahnya. Isi home sesudah rekam hanya `keyboard.json`
+ `temp/updates/` kosong.

## Normalisasi noise

Hanya ini yang diubah dari body asli:

- Path home sementara -> `<CLIPX_HOME>`, HOME sementara -> `<HOME>`,
  path repo asli -> `<REPO>`, path venv -> `<VENV>`, home user VM ->
  `<USER_HOME>` (penggantian substring di semua string).
- Timestamp ISO (`YYYY-MM-DDTHH:MM...`) -> `<timestamp>`. Tidak ada
  yang kena di 33 kasus ini; tanggal statis seperti `last_modified`
  preset whisper bukan timestamp dan dibiarkan.
- `drives[].total_bytes` dan `drives[].free_bytes` di `/api/storage`
  -> `"<volatile>"` (kapasitas disk mesin perekam). Angka byte lain
  (folder, breakdown, `renders.total`) dibiarkan apa adanya: 0 di
  home kosong.
- Port server tidak muncul di body mana pun; id yang muncul hanya id
  ngawur yang dikirim sendiri (`abcdef`, `NGAWUR!!`).
- `GET /` body HTML 135.756 byte tidak disimpan: `body: null` +
  `body_omitted` berisi byte count dan sha256
  `182968fe4b27bba333194f6612017249f43902bece9816bd476ddc86284f6882`
  dari `clipx/static/index.html` apa adanya.

## Perilaku Linux, bukan target Windows (penting)

Tiga route gagal karena platform/dependensi, bukan karena logika app;
di Windows asli ketiganya diharapkan 200. Jangan jadikan target port:

- `GET /api/config` (kasus 02, 33) dan `GET /api/fonts` (06): 500
  `Internal Server Error`. Sebab: `captions.available_fonts()` ->
  `_installed_fonts()` `import winreg` (captions.py:68),
  `ModuleNotFoundError` di Linux. Akibatnya bentuk sukses `/api/config`
  dan verifikasi keybindings tersimpan lewat config BELUM terekam;
  simpan keyboard sendiri terbukti 200 (kasus 32) dan `keyboard.json`
  tertulis di home sementara.
- `GET /api/gpu` (07): 400 `{"detail":"creationflags is only supported
  on Windows platforms"}`. Sebab: `media.CREATE_NO_WINDOW = 0x08000000`
  diteruskan ke `subprocess.run` di Linux; ValueError ditangkap
  exception handler web.py jadi 400. Di Windows bentuknya
  `{gpus, encoders, enabled, active}` (gpu.py `detect()`).
- `GET /api/sfx/library` (15): 500 `Internal Server Error`. Sebab:
  `clipx/sfx.py` `import numpy` di top-level, numpy tidak termasuk
  paket yang diizinkan Sul untuk venv rekam.

Error 422 (kasus 28, 29, 31) adalah format pydantic 2.14.4 /
fastapi 0.170.8; versi lain bisa beda redaksi `msg`.

## Daftar kasus

| File | Method | Path | Status | Content-Type |
|---|---|---|---|---|
| `01-root-index.json` | GET | `/` | 200 | text/html; charset=utf-8 |
| `02-config-initial.json` | GET | `/api/config` | 500 | text/plain; charset=utf-8 |
| `03-projects-empty.json` | GET | `/api/projects` | 200 | application/json |
| `04-renders-empty.json` | GET | `/api/renders` | 200 | application/json |
| `05-storage.json` | GET | `/api/storage` | 200 | application/json |
| `06-fonts.json` | GET | `/api/fonts` | 500 | text/plain; charset=utf-8 |
| `07-gpu.json` | GET | `/api/gpu` | 400 | application/json |
| `08-branding.json` | GET | `/api/branding` | 200 | application/json |
| `09-layout-templates.json` | GET | `/api/layout-templates` | 200 | application/json |
| `10-layout-presets-empty.json` | GET | `/api/layout-presets` | 200 | application/json |
| `11-split-presets-empty.json` | GET | `/api/split-presets` | 200 | application/json |
| `12-ai-usage.json` | GET | `/api/ai/usage` | 200 | application/json |
| `13-ai-prefs.json` | GET | `/api/ai/prefs` | 200 | application/json |
| `14-ai-skills-empty.json` | GET | `/api/ai/skills` | 200 | application/json |
| `15-sfx-library.json` | GET | `/api/sfx/library` | 500 | text/plain; charset=utf-8 |
| `16-updater.json` | GET | `/api/updater` | 200 | application/json |
| `17-models-background.json` | GET | `/api/models` | 200 | application/json |
| `18-whisper-models.json` | GET | `/api/whisper/models` | 200 | application/json |
| `19-jobs-empty.json` | GET | `/api/jobs` | 200 | application/json |
| `20-branding-watermark-missing.json` | GET | `/media/branding/watermark` | 404 | application/json |
| `21-branding-bottom-banner-missing.json` | GET | `/media/branding/bottom-banner` | 404 | application/json |
| `22-error-unknown-api-route.json` | GET | `/api/tidak-ada` | 404 | application/json |
| `23-error-unknown-route.json` | GET | `/tidak-ada` | 404 | application/json |
| `24-error-static-missing.json` | GET | `/static/tidak-ada.js` | 404 | application/json |
| `25-error-project-id-invalid.json` | GET | `/api/projects/NGAWUR!!` | 400 | application/json |
| `26-error-project-not-found.json` | GET | `/api/projects/abcdef` | 404 | application/json |
| `27-error-job-not-found.json` | GET | `/api/jobs/abcdef` | 404 | application/json |
| `28-error-ai-usage-period-invalid.json` | GET | `/api/ai/usage?period=ngawur` | 422 | application/json |
| `29-error-renders-range-invalid.json` | GET | `/api/renders?range=ngawur` | 422 | application/json |
| `30-error-method-not-allowed.json` | DELETE | `/api/config` | 405 | application/json |
| `31-error-settings-invalid-body.json` | POST | `/api/settings` | 422 | application/json |
| `32-settings-keyboard-save.json` | PUT | `/api/settings/keyboard` | 200 | application/json |
| `33-config-after-keyboard.json` | GET | `/api/config` | 500 | text/plain; charset=utf-8 |

Route GET aman lain dari `../../ROUTES.md` yang ikut direkam di luar
daftar wajib: `/api/models`, `/api/whisper/models`, `/api/jobs`,
`/media/branding/watermark`, `/media/branding/bottom-banner`.
Sisanya butuh project/video/model, menulis state di luar cakupan,
atau jaringan keluar (updater check/install, settings models/test,
download model), jadi tidak direkam.
