# Glosarium domain clipx -> Rust

Nama di disk/API tidak berubah (ADR-003); kolom Rust = nama tipe/modul/fungsi
yang dipakai konsisten antar wave.

| Istilah asli | Arti | Nama Rust |
|---|---|---|
| project | Satu video sumber + clips + renders, folder berisi project.json | `Project` (project.rs) |
| clip | Potongan terpilih dari project dengan crop/caption sendiri | `Clip` |
| render | Hasil export satu clip ke file video | `Render` |
| segment | Rentang waktu manual START-END tanpa LLM | `Segment { start, end }` |
| transcript / words | Hasil whisper: kata + timestamp per kata | `Transcript`, `Word` |
| hook | Teks pembuka besar di awal clip | `Hook` (hook.rs) |
| reframe | Pembingkaian ulang ke 9:16/1:1/16:9 (blur/center/face) | `ReframeMode` (reframe.rs) |
| crop / layout / split | Tata letak panel dalam frame (split 35/65 default) | `ClipCrop`, `Layout`, `Split` |
| template / preset | Layout/split siap pakai tersimpan | `LayoutTemplate`, `Preset` |
| caption style | Gaya takarir ASS (font, animasi pop/bounce/dll) | `CaptionStyle` (captions.rs) |
| speaker lane | Lajur teks per pembicara (maks 6) | `SpeakerLane` (speakers.rs) |
| branding | Watermark, intro/outro, bottom banner, seam handle | `Branding` |
| sfx | Efek suara library + builtin | `Sfx` (sfx.rs) |
| cutout | Background removal per clip | `Cutout` (background.rs) |
| track / faces | Pelacakan wajah -> keyframe crop | `FaceTrack` (face.rs) |
| job | Kerja berat antre (analyze/render/track) dengan progress | `Job` (web.rs) |
| provider | Endpoint LLM OpenAI-compatible + model | `Provider` (config.rs/llm.rs) |
| ai skill / usage / pricing | Prompt skill tersimpan, catatan pemakaian + harga token | `AiSkill`, `AiUsage` (ai_meta.rs) |
| posts | Caption sosial + hashtag hasil AI | `Post` (posts.rs) |
| overlay | Media tempelan di timeline clip | `Overlay` |
| strip / thumb / wave | Gambar pratinjau frame, thumbnail, waveform audio | `strip`, `thumb`, `wave` (media route) |
| storage layout | Peta folder config/data/projects/exports/models/cache/temp | `StorageLayout` (storage.rs) |
| portable mode | portable.txt di samping exe -> data di .\data | `StorageMode::Portable` |
| doctor | Cek ffmpeg/deps/config dari CLI | `cmd_doctor` |
