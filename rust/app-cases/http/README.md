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

## Wave 2 (kasus 34-77, 2026-12-31)

Direkam dari server asli yang sama (HEAD `cf1c833`), home sementara
kosong baru, tanpa API key, urutan berurutan karena alur tulis-baca-hapus
saling bergantung (pricing/prefs/skills/preset dibuat lalu dibaca/dihapus
dalam satu sesi). Venv yang sama ditambah `numpy 2.6.0` (izin Sul) khusus
supaya `clipx/sfx.py` bisa diimpor; versi lain venv tidak berubah.
Env: sama seperti wave 1 (`CLIPX_HOME`/`HOME`/`HF_HOME` sementara,
`PYTHONDONTWRITEBYTECODE=1`, tanpa `LLM_*`/`OPENAI_API_KEY`), ditambah
`PYTHONHASHSEED=0`. Kasus 15 wave 1 (`GET /api/sfx/library` 500 karena
numpy absen) digantikan bentuk suksesnya oleh kasus 54; file lama tidak
diubah, itu rekaman keadaan venv wave 1.

Normalisasi tambahan wave 2, selain aturan wave 1 di atas:

- Id hasil generate server (uuid hex 12) -> `<skill-id>`,
  `<layout-preset-id>`, `<split-preset-id>` di path dan body; saat replay
  alur, ganti placeholder dengan id nyata dari respons create.
- Timestamp ISO `updated` skill -> `<timestamp>` (aturan wave 1, kali ini
  benar-benar kena).
- Path WAV di `sfx[].path` -> `<CLIPX_HOME>/cache/builtin-sfx/...`.
- `GET /api/sfx/builtin/pop_bubble` body WAV 26.924 byte tidak disimpan:
  `body: null` + `body_omitted` byte count dan sha256, pola kasus 01.
  `pop_bubble` dipilih karena sintesisnya tanpa RNG; SFX noise memakai
  `hash(sfx_id)` sebagai seed RNG sehingga byte WAV-nya beda antar proses
  tanpa `PYTHONHASHSEED` tetap — jangan jadikan sha256 SFX noise target.
- Error path tanpa project (69-77): `_load(pid)` jalan sebelum validasi
  lang/field, jadi lang/field ngawur dengan project absen tetap 404
  `project or file not found`, kecuali validasi pydantic body
  (75, 77 -> 422 sebelum handler). Itu perilaku asli, bukan target ideal.

| File | Method | Path | Status | Content-Type |
|---|---|---|---|---|
| `34-ai-usage-today.json` | GET | `/api/ai/usage?period=today` | 200 | application/json |
| `35-ai-usage-7d.json` | GET | `/api/ai/usage?period=7d` | 200 | application/json |
| `36-ai-usage-30d.json` | GET | `/api/ai/usage?period=30d` | 200 | application/json |
| `37-ai-usage-reset.json` | POST | `/api/ai/usage/reset` | 200 | application/json |
| `38-ai-pricing-update.json` | PUT | `/api/ai/pricing` | 200 | application/json |
| `39-ai-usage-after-pricing.json` | GET | `/api/ai/usage` | 200 | application/json |
| `40-ai-pricing-invalid-rate.json` | PUT | `/api/ai/pricing` | 400 | application/json |
| `41-ai-pricing-invalid-body.json` | PUT | `/api/ai/pricing` | 422 | application/json |
| `42-ai-prefs-update.json` | PUT | `/api/ai/prefs` | 200 | application/json |
| `43-ai-prefs-after-update.json` | GET | `/api/ai/prefs` | 200 | application/json |
| `44-ai-prefs-invalid.json` | PUT | `/api/ai/prefs` | 422 | application/json |
| `45-ai-skills-create.json` | POST | `/api/ai/skills` | 200 | application/json |
| `46-ai-skills-after-create.json` | GET | `/api/ai/skills` | 200 | application/json |
| `47-ai-skills-patch.json` | PATCH | `/api/ai/skills/<skill-id>` | 200 | application/json |
| `48-ai-skills-patch-not-found.json` | PATCH | `/api/ai/skills/abcdef123456` | 404 | application/json |
| `49-ai-skills-patch-invalid-id.json` | PATCH | `/api/ai/skills/NGAWUR!!` | 400 | application/json |
| `50-ai-skills-create-invalid.json` | POST | `/api/ai/skills` | 422 | application/json |
| `51-ai-skills-delete.json` | DELETE | `/api/ai/skills/<skill-id>` | 200 | application/json |
| `52-ai-skills-after-delete.json` | GET | `/api/ai/skills` | 200 | application/json |
| `53-ai-skills-delete-not-found.json` | DELETE | `/api/ai/skills/abcdef123456` | 404 | application/json |
| `54-sfx-library-after-numpy.json` | GET | `/api/sfx/library` | 200 | application/json |
| `55-sfx-builtin-pop-bubble.json` | GET | `/api/sfx/builtin/pop_bubble` | 200 | audio/wav |
| `56-sfx-builtin-unknown.json` | GET | `/api/sfx/builtin/tidak_ada` | 404 | application/json |
| `57-layout-preset-create.json` | POST | `/api/layout-presets` | 200 | application/json |
| `58-layout-presets-after-create.json` | GET | `/api/layout-presets` | 200 | application/json |
| `59-layout-preset-create-invalid.json` | POST | `/api/layout-presets` | 400 | application/json |
| `60-layout-preset-delete.json` | DELETE | `/api/layout-presets/<layout-preset-id>` | 200 | application/json |
| `61-layout-presets-after-delete.json` | GET | `/api/layout-presets` | 200 | application/json |
| `62-layout-preset-delete-not-found.json` | DELETE | `/api/layout-presets/abcdef123456` | 404 | application/json |
| `63-split-preset-create.json` | POST | `/api/split-presets` | 200 | application/json |
| `64-split-presets-after-create.json` | GET | `/api/split-presets` | 200 | application/json |
| `65-split-preset-create-invalid.json` | POST | `/api/split-presets` | 400 | application/json |
| `66-split-preset-delete.json` | DELETE | `/api/split-presets/<split-preset-id>` | 200 | application/json |
| `67-split-presets-after-delete.json` | GET | `/api/split-presets` | 200 | application/json |
| `68-split-preset-delete-invalid-id.json` | DELETE | `/api/split-presets/NGAWUR!!` | 400 | application/json |
| `69-words-project-not-found.json` | GET | `/api/projects/abcdef/words` | 404 | application/json |
| `70-words-project-invalid-id.json` | GET | `/api/projects/NGAWUR!!/words` | 400 | application/json |
| `71-words-invalid-lang-project-not-found.json` | GET | `/api/projects/abcdef/words?lang=!!` | 404 | application/json |
| `72-hook-project-not-found.json` | POST | `/api/projects/abcdef/clips/abcdef/hook` | 404 | application/json |
| `73-hook-unknown-field-project-not-found.json` | POST | `/api/projects/abcdef/clips/abcdef/hook` | 404 | application/json |
| `74-speakers-project-not-found.json` | POST | `/api/projects/abcdef/clips/abcdef/speakers` | 404 | application/json |
| `75-speakers-invalid-lang.json` | POST | `/api/projects/abcdef/clips/abcdef/speakers` | 422 | application/json |
| `76-subtitles-project-not-found.json` | POST | `/api/projects/abcdef/clips/abcdef/subtitles` | 404 | application/json |
| `77-subtitles-invalid-fmt.json` | POST | `/api/projects/abcdef/clips/abcdef/subtitles` | 422 | application/json |

## Wave 3 (kasus 78-89, 2026-12-31)

Direkam dari server asli yang sama (HEAD `cf1c833`), home sementara
kosong baru, provider diganti mock HTTP lokal `127.0.0.1` (respons
berurutan: models ok/401, chat ok/401/ok), key palsu
`sk-test-FAKE-wave3`, tanpa API publik. Base URL mock dinormalisasi
`<MOCK>` di request_body dan body; `replay.py` menjalankan mock yang
sama dan mengganti `<MOCK>` dengan port bebasnya. Kasus 01 sha256/
bytes diperbarui: teks UI kredensial berubah wave 3 (ADR-020, izin
Sul), index.html 135.768 byte.

| File | Method | Path | Status |
|---|---|---|---|
| `78-settings-models-mock-ok.json` | POST | `/api/settings/models` | 200 |
| `79-settings-models-mock-401.json` | POST | `/api/settings/models` | 200 ok:false |
| `80-settings-models-unknown-provider.json` | POST | `/api/settings/models` | 400 |
| `81-settings-models-missing-provider.json` | POST | `/api/settings/models` | 422 |
| `82-settings-test-mock-ok.json` | POST | `/api/settings/test` | 200 |
| `83-settings-test-mock-401.json` | POST | `/api/settings/test` | 200 ok:false |
| `84-settings-test-localhost-no-key.json` | POST | `/api/settings/test` | 200 |
| `85-analyze-project-not-found.json` | POST | `/api/projects/abcdef/analyze` | 404 |
| `86-analyze-invalid-count.json` | POST | `/api/projects/abcdef/analyze` | 422 |
| `87-analyze-max-lt-min-project-not-found.json` | POST | `/api/projects/abcdef/analyze` | 404 |
| `88-url-analyze-bad-url.json` | POST | `/api/projects/url/analyze` | 400 |
| `89-url-analyze-max-lt-min.json` | POST | `/api/projects/url/analyze` | 400 |

Replay Rust wave 3: 76/89 persis, kasus baru 12/12. Sisa gagal lama:
4 asli crash Linux (02/06/15/33), 7 route belum port 501
(07/16/17/18/20/21/27), 2 body 422 aproksimasi (29/31).
