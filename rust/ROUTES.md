# Inventaris route asli (clipx/web.py)

Digenerate dari AST `clipx/web.py` HEAD `cf1c833`, 2026-12-31. 96 route + 2 exception handler.
Kolom modul: nama modul clipx yang disentuh handler (atribut `modul.fungsi`), bukan daftar lengkap panggilan transitif.
Exception handler: `FileNotFoundError` -> 404 `{"detail":"project or file not found"}` (web.py:237); `ValueError` -> 400 `{"detail": str(error)}` (web.py:242).
Semua route di belakang `_local_only`: host harus 127.0.0.1/localhost/[::1] dan origin (bila ada) sama, selain itu 403 `API is only available from localhost`.
`/static` di-mount StaticFiles dari `clipx/static/` (web.py:233), bukan route handler.

| # | Method | Path | Handler (web.py:line) | Modul disentuh |
|---|---|---|---|---|
| 1 | GET | `/` | `index` :310 | - |
| 2 | GET | `/api/config` | `config` :315 | captions, gpu, reframe, storage |
| 3 | GET | `/api/fonts` | `fonts` :343 | captions |
| 4 | PUT | `/api/settings/keyboard` | `save_keyboard` :352 | project |
| 5 | PUT | `/api/settings/editor` | `save_editor_settings` :362 | project |
| 6 | POST | `/api/settings/output` | `save_output` :380 | storage |
| 7 | GET | `/api/storage` | `storage_status` :408 | storage |
| 8 | PUT | `/api/storage` | `update_storage_config` :413 | project, storage |
| 9 | POST | `/api/storage/cleanup` | `cleanup_storage` :428 | storage |
| 10 | POST | `/api/storage/migrate` | `migrate_storage` :440 | storage |
| 11 | GET | `/api/updater` | `updater_status` :465 | updater |
| 12 | POST | `/api/updater/settings` | `updater_settings` :470 | updater |
| 13 | POST | `/api/updater/check` | `updater_check` :479 | updater |
| 14 | POST | `/api/updater/install` | `updater_install` :487 | updater |
| 15 | POST | `/api/updater/apply` | `updater_apply` :492 | updater |
| 16 | POST | `/api/settings/models` | `list_models` :520 | - |
| 17 | POST | `/api/settings/test` | `test_settings` :551 | - |
| 18 | GET | `/api/ai/usage` | `get_ai_usage` :593 | ai_meta |
| 19 | POST | `/api/ai/usage/reset` | `reset_ai_usage` :598 | ai_meta |
| 20 | PUT | `/api/ai/pricing` | `update_ai_pricing` :603 | ai_meta |
| 21 | GET | `/api/ai/prefs` | `get_ai_prefs` :611 | ai_meta |
| 22 | PUT | `/api/ai/prefs` | `update_ai_prefs` :616 | ai_meta |
| 23 | GET | `/api/ai/skills` | `get_ai_skills` :625 | ai_meta |
| 24 | POST | `/api/ai/skills` | `create_ai_skill` :630 | ai_meta |
| 25 | PATCH | `/api/ai/skills/{sid}` | `patch_ai_skill` :639 | ai_meta |
| 26 | DELETE | `/api/ai/skills/{sid}` | `delete_ai_skill` :649 | ai_meta |
| 27 | GET | `/api/gpu` | `gpu_status` :667 | gpu |
| 28 | POST | `/api/gpu/detect` | `gpu_detect` :672 | gpu |
| 29 | POST | `/api/settings` | `save_settings` :677 | gpu |
| 30 | GET | `/api/projects` | `list_projects` :692 | project |
| 31 | GET | `/api/renders` | `list_renders` :699 | project |
| 32 | POST | `/api/projects/file` | `import_file` :727 | project |
| 33 | POST | `/api/projects/upload` | `upload` :735 | project, storage |
| 34 | POST | `/api/projects/url` | `import_url` :758 | - |
| 35 | GET | `/api/projects/{pid}` | `get_project` :793 | captions |
| 36 | GET | `/api/branding` | `get_branding` :805 | - |
| 37 | GET | `/api/sfx/library` | `get_sfx_library` :810 | - |
| 38 | GET | `/api/sfx/builtin/{sfx_id}` | `get_builtin_sfx` :816 | - |
| 39 | PUT | `/api/branding` | `put_branding` :826 | project |
| 40 | PUT | `/api/projects/{pid}/branding` | `put_project_branding` :839 | project |
| 41 | GET | `/media/branding/watermark` | `branding_watermark` :850 | - |
| 42 | GET | `/media/branding/bottom-banner` | `branding_bottom_banner` :862 | - |
| 43 | PATCH | `/api/projects/{pid}` | `patch_project` :882 | captions, export_settings, project |
| 44 | POST | `/api/projects/{pid}/posts/apply` | `apply_posts` :923 | project |
| 45 | DELETE | `/api/projects/{pid}` | `delete_project` :932 | project |
| 46 | POST | `/api/projects/url/analyze` | `analyze_url` :960 | pipeline, project |
| 47 | POST | `/api/projects/{pid}/analyze` | `analyze` :994 | pipeline, project |
| 48 | POST | `/api/projects/{pid}/clips` | `add_clip` :1024 | project |
| 49 | PATCH | `/api/projects/{pid}/clips/{cid}` | `patch_clip` :1080 | captions, face, project, reframe, timeline |
| 50 | GET | `/api/layout-templates` | `layout_templates` :1215 | - |
| 51 | POST | `/api/projects/{pid}/clips/{cid}/template` | `apply_clip_template` :1292 | - |
| 52 | POST | `/api/projects/{pid}/template` | `apply_project_template` :1301 | - |
| 53 | POST | `/api/projects/{pid}/clips/{cid}/fill-subtitles` | `fill_clip_subtitles` :1319 | pipeline |
| 54 | POST | `/api/projects/{pid}/clips/{cid}/faces` | `clip_faces` :1330 | face |
| 55 | GET | `/api/layout-presets` | `layout_presets` :1421 | reframe |
| 56 | POST | `/api/layout-presets` | `save_layout_preset` :1427 | reframe |
| 57 | DELETE | `/api/layout-presets/{preset_id}` | `delete_layout_preset` :1432 | reframe |
| 58 | GET | `/api/split-presets` | `split_presets` :1437 | reframe |
| 59 | POST | `/api/split-presets` | `save_split_preset` :1443 | reframe |
| 60 | DELETE | `/api/split-presets/{preset_id}` | `delete_split_preset` :1448 | reframe |
| 61 | DELETE | `/api/projects/{pid}/clips/{cid}` | `delete_clip` :1453 | project |
| 62 | POST | `/api/projects/{pid}/clips/{cid}/duplicate` | `duplicate_clip` :1464 | project |
| 63 | POST | `/api/projects/{pid}/clips/{cid}/hook` | `generate_hook` :1484 | captions, project |
| 64 | POST | `/api/projects/{pid}/clips/{cid}/track` | `track` :1523 | pipeline |
| 65 | POST | `/api/projects/{pid}/clips/{cid}/speakers` | `split_speakers` :1537 | captions, pipeline, speakers |
| 66 | POST | `/api/projects/{pid}/translate` | `translate` :1553 | pipeline |
| 67 | POST | `/api/projects/{pid}/clips/{cid}/typos` | `fix_typos` :1559 | captions, pipeline |
| 68 | POST | `/api/projects/{pid}/clips/{cid}/subtitles` | `export_subtitles` :1592 | captions, pipeline, reframe, timeline |
| 69 | POST | `/api/projects/{pid}/render` | `render` :1642 | export_settings, pipeline, reframe |
| 70 | POST | `/api/projects/{pid}/estimate` | `estimate_export` :1665 | export_settings, reframe |
| 71 | GET | `/api/models` | `background_models` :1690 | background |
| 72 | POST | `/api/models/{model_id}/download` | `download_model` :1695 | background |
| 73 | GET | `/api/whisper/models` | `whisper_models` :1734 | transcribe_mod |
| 74 | POST | `/api/whisper/dir` | `whisper_dir` :1740 | transcribe_mod |
| 75 | POST | `/api/whisper/inspect` | `whisper_inspect` :1748 | transcribe_mod |
| 76 | POST | `/api/whisper/select` | `whisper_select` :1757 | transcribe_mod |
| 77 | POST | `/api/whisper/download` | `whisper_download` :1775 | transcribe_mod |
| 78 | POST | `/api/whisper/delete` | `whisper_delete` :1801 | transcribe_mod |
| 79 | POST | `/api/projects/{pid}/clips/{cid}/cutout` | `build_cutout` :1857 | background, captions, project, reframe, timeline |
| 80 | POST | `/api/projects/{pid}/clips/{cid}/track-face` | `track_marked_face` :1918 | face, reframe |
| 81 | POST | `/api/projects/{pid}/transcript/srt` | `import_srt` :1932 | - |
| 82 | DELETE | `/api/projects/{pid}/renders/{rid}` | `delete_render` :1967 | project |
| 83 | GET | `/api/projects/{pid}/words` | `words` :1984 | captions |
| 84 | GET | `/api/jobs` | `list_jobs` :1997 | - |
| 85 | GET | `/api/jobs/{jid}` | `get_job` :2010 | - |
| 86 | POST | `/api/jobs/{jid}/cancel` | `cancel_job` :2016 | - |
| 87 | GET | `/media/{pid}/source` | `source` :2027 | - |
| 88 | GET | `/media/{pid}/thumb.jpg` | `thumbnail` :2036 | - |
| 89 | GET | `/media/{pid}/clips/{cid}/thumb.jpg` | `clip_thumbnail` :2074 | project |
| 90 | GET | `/media/{pid}/render-thumbs/{rid}.jpg` | `render_thumbnail` :2089 | project |
| 91 | GET | `/media/{pid}/clips/{cid}/strip.jpg` | `clip_strip` :2110 | project |
| 92 | GET | `/api/projects/{pid}/clips/{cid}/wave` | `clip_wave` :2127 | project, storage |
| 93 | GET | `/media/{pid}/overlay/{cid}/{oid}` | `overlay_media` :2156 | reframe |
| 94 | GET | `/media/{pid}/renders/{file:path}` | `rendered` :2166 | - |
| 95 | POST | `/api/dialog/open` | `dialog` :2181 | - |
| 96 | POST | `/api/reveal` | `reveal` :2194 | project |

Total: 96 route. Per method: DELETE 6, GET 33, PATCH 3, POST 47, PUT 7.

## Route aditif wave 9 (backend library/cut-ranges/waveform)

Di luar inventaris 96 route asli; API lama tidak berubah. Folder manual
saja (tanpa sortir otomatis). Definisi folder di `<config>/library.json`
(atomic, maks 200, nama 1..80 unik case-insensitive); metadata
`folder_id`/`favorite`/`trashed_at`/`cut_ranges_draft` di `project.json`.
Sampah = tanda `trashed_at`, bukan hapus; render project/clip sampah
ditolak 400 sampai dipulihkan. Hapus folder melepas assignment, tidak
menghapus project/clip.

| Method | Path | Keterangan |
|---|---|---|
| GET | `/api/library/folders` | `{folders:[{id,name,created,updated,project_count,clip_count}]}` hitungan aktif (non-sampah), clip memakai folder efektif |
| POST | `/api/library/folders` | `{name}` -> 201 `{folder}`; nama duplikat 400 |
| PATCH | `/api/library/folders/{fid}` | `{name}` rename -> `{folder}`; absen 404 |
| DELETE | `/api/library/folders/{fid}` | -> `{ok,id,unassigned}` |
| GET | `/api/library/search` | `?q=&folder_id=&favorite=0\|1&trashed=0\|1\|all&sort=recent\|name&limit=1..200&offset=` -> `{projects,clips,total_projects,total_clips,offset,limit}`; q cocok nama project, judul/hook/deskripsi clip, kata transkrip (`matched_in`, `transcript_matches` maks 5); limit/offset per koleksi; default sampah dikecualikan |
| PUT | `/api/library/projects/{pid}/folder` | `{folder_id: id\|null}` |
| POST | `/api/library/projects/{pid}/favorite` | body opsional `{favorite: bool}`; kosong = toggle |
| POST | `/api/library/projects/{pid}/trash` | body opsional `{trashed: bool}`; kosong = true |
| POST | `/api/library/projects/{pid}/restore` | `trashed_at=null` |
| PUT | `/api/library/projects/{pid}/clips/{cid}/folder` | `{folder_id: id\|null}`; folder efektif clip = folder clip else folder project |
| POST | `/api/library/projects/{pid}/clips/{cid}/favorite` | sama project |
| POST | `/api/library/projects/{pid}/clips/{cid}/trash` | sama project |
| POST | `/api/library/projects/{pid}/clips/{cid}/restore` | sama project |
| GET | `/api/projects/{pid}/clips/{cid}/cut-ranges` | `{draft:[{start,end}],cuts:[[s,e]],has_timeline,kept_seconds}` |
| PUT | `/api/projects/{pid}/clips/{cid}/cut-ranges` | `{ranges:[[s,e]\|{start,end}]}` simpan draft saja (tandai dulu): urut+gabung celah <=0,05 dtk, maks input 500, di dalam clip; belum memengaruhi render |
| DELETE | `/api/projects/{pid}/clips/{cid}/cut-ranges` | buang draft, `cuts` terapan utuh |
| POST | `/api/projects/{pid}/clips/{cid}/cut-ranges/apply` | terapkan draft (atau `{ranges}` eksplisit) ke `clip.cuts`: gabung cuts lama, validasi render (maks 50, tiap >=0,1 dtk, sisa >=1 dtk), split di dalam potongan dibuang (`removed_splits`), draft dikosongkan; clip ber-timeline ditolak 400, draft dipertahankan |
| GET | `/api/projects/{pid}/waveform` | `?n=50..4000&start=&end=` (default seluruh durasi) -> `{start,end,n,peaks,cached}`; cache file per project maks 8, kunci path+ukuran+mtime sumber+rentang+n |

Render menghormati potongan terapan: pipeline meneruskan `clip.cuts`
eksplisit ke `reframe::render_clip` (select video/audio + remap caption
sudah ada), entry render mencatat `cuts`. Draft belum terapan tidak
ikut render. Wave clip lama `GET /api/projects/{pid}/clips/{cid}/wave`
tetap, kunci cache-nya kini ikut cap sumber.

## Route aditif wave 10 (instant clip, ADR-028)

Opt-in default mati; bukan service/daemon. Buffer default 60 detik,
hotkey F8, tray/autostart hanya opt-in eksplisit.

| Method | Path | Keterangan |
|---|---|---|
| GET | `/api/instant/status` | status + indikator + buffered/dropped + settings |
| PUT | `/api/instant/settings` | patch settings (enabled/tray/autostart/hotkey/buffer/RAM/CPU cap) |
| POST | `/api/instant/start` | mulai capture (hanya bila enabled) |
| POST | `/api/instant/stop` | berhenti, child ffmpeg dimatikan |
| POST | `/api/instant/save` | simpan buffer ke library sebagai project/clip |
