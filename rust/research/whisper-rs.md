# Riset whisper-rs / whisper.cpp — porting Cliepp (wave 0)

Tanggal cek: 2026-12-31. Sumber primer saja: docs.rs, repo resmi crate (Codeberg; GitHub lama), repo resmi whisper.cpp (ggml-org), HF resmi model. Klaim tanpa sumber primer ditandai **estimasi/perlu spike**.

## Ringkasan keputusan

- Pin `whisper-rs = "=0.16.0"` (terkini di docs.rs saat cek), default features kosong = CPU. Build terpisah opsional untuk CUDA/Vulkan, jangan jadikan default portable.
- Word timestamps: pakai **DTW** (`DtwMode::ModelPreset` sesuai model, `flash_attn=false`) sebagai jalur utama — paling dekat semantiknya ke faster-whisper. `token_timestamps` (t0/t1) hanya fallback.
- **Jebakan terbesar: VAD bawaan `FullParams::enable_vad` kemungkinan diam-diam tidak jalan** lewat `WhisperState::full` (lihat §VAD). Rancang VAD manual via `WhisperVadContext` + stitch + remap timestamp; verifikasi di spike.
- Preset: low=`ggml-small.bin`, medium=`ggml-large-v3-turbo-q8_0.bin` (padanan int8), best=`ggml-large-v3-turbo.bin`. VAD `ggml-silero-v6.2.0.bin` (~885 KB) dibundel saja.

## 1. Crate whisper-rs

- Versi terkini: **0.16.0**, lisensi **Unlicense** (public domain). Dependensi native: `whisper-rs-sys 0.15` (membundel & mengompilasi whisper.cpp dari source via CMake; tidak ada prebuilt binary dari crate). Repo pindah ke Codeberg; repo GitHub lama tidak diperbarui lagi.
  - https://docs.rs/crate/whisper-rs/latest
  - https://docs.rs/crate/whisper-rs/latest/source/Cargo.toml
- whisper.cpp sendiri lisensi **MIT**. https://raw.githubusercontent.com/ggml-org/whisper.cpp/296b0c7c88a73a98b657e919cd74aba98de9e018/README.md
- API inti: `WhisperContext::new_with_params(path, WhisperContextParameters)`, `ctx.create_state()`, `state.full(params, &pcm_f32_16khz_mono)`, iterasi segment/token. Input wajib PCM f32 16 kHz mono (seluruh audio sebagai slice di RAM: 64 KB/detik ≈ 230 MB/jam, belum salinan VAD).
  - https://docs.rs/whisper-rs/latest/whisper_rs/struct.WhisperState.html

### Feature flags (semua off secara default)

Dari `Cargo.toml` 0.16.0: `cuda`, `vulkan`, `metal`, `coreml`, `hipblas` (Linux saja), `intel-sycl`, `openblas`, `openmp`, `raw-api`, `log_backend`, `tracing_backend`, `test-with-tiny-model`. README hanya mendokumentasikan sebagian; daftar otoritatif ada di Cargo.toml. https://docs.rs/crate/whisper-rs/latest/source/Cargo.toml

Konsekuensi penting:

- Backend dipilih **saat compile**, bukan runtime. `WhisperContextParameters.use_gpu` hanya mengaktifkan GPU bila feature-nya ikut dikompilasi. Satu binary portable tidak bisa "CPU default + CUDA kalau ada" kecuali dua artifact build, atau Vulkan (satu binary, GPU apa pun yang punya driver Vulkan).
- `raw-api` mengekspos `whisper-rs-sys` langsung; maintainer memperingatkan semver tidak dijamin untuk jalur ini (sys bisa naik breaking di patch release). Hindari kecuali terpaksa (mis. memanggil `whisper_full` C langsung).
- `openmp`/`openblas`: risiko dependensi DLL runtime tambahan di Windows portable (libomp/OpenBLAS) — **perlu spike**, default jangan dipakai.
- `metal`/`coreml` tidak relevan Windows; `hipblas` Linux saja.

### Build di Windows (GitHub Actions `windows-latest`)

- Jalur MSVC: Visual Studio C++ + CMake + LLVM/clang, `LIBCLANG_PATH` diarahkan ke folder `bin` LLVM (bindgen butuh libclang untuk generate binding). Untuk CUDA tambah CUDA Toolkit. Alternatif MSYS2/MinGW + target `x86_64-pc-windows-gnu` — tidak cocok dengan Tauri MSVC, abaikan.
  - https://raw.githubusercontent.com/tazz4843/whisper-rs/master/BUILDING.md (catatan: file di repo GitHub lama; isi sama dengan yang dirujuk README 0.16.0)
- Di `windows-latest`: VS + CMake umumnya sudah ada, **LLVM/libclang harus diverifikasi/dipasang eksplisit di workflow dan `LIBCLANG_PATH` diset** — jangan asumsikan. Pin versi LLVM yang terbukti jalan di spike pertama.
- `WHISPER_DONT_GENERATE_BINDINGS=1` ada sebagai jalan pintas bila bindgen panic, tapi binding bawaan bisa kedaluwarsa/tidak cocok platform — jangan dipakai untuk rilis. https://docs.rs/crate/whisper-rs/latest
- CUDA portable: binary hasil feature `cuda` menautkan runtime CUDA (cudart/cublas). Di PC user tanpa CUDA Toolkit, DLL itu harus ikut dibundel (static atau ship DLL) — **estimasi: tambahan puluhan–ratusan MB**, dan harus diuji di mesin bersih tanpa toolkit. Vulkan hanya butuh `vulkan-1.dll` dari driver GPU — jauh lebih portable untuk artifact GPU tunggal.
- Ukuran binary CPU: **estimasi +1–5 MB** (ggml+whisper statis, stripped) di atas binary Tauri; Vulkan tambah beberapa MB shader. Tidak ada angka resmi — **ukur di spike wave 0/1** (CPU vs vulkan vs cuda) sebelum janji ukuran ke user.

## 2. Word-level timestamps

Dua mekanisme berbeda di whisper.cpp, jangan dicampuradukkan:

| | `token_timestamps` | DTW |
|---|---|---|
| Diaktifkan di | `FullParams::set_token_timestamps(true)` (+ `set_thold_pt`/`set_thold_ptsum`, default 0.01) | Saat buat context: `WhisperContextParameters.dtw_parameters = DtwParameters { mode: DtwMode::ModelPreset { model_preset }, .. }` |
| Hasil | `token_data.t0`/`t1` (centisecond) dari probabilitas timestamp-token | `token_data.t_dtw` (centisecond), satu titik waktu per token |
| Status | EXPERIMENTAL | EXPERIMENTAL |
| Syarat | — | `flash_attn` **harus false** (DTW dimatikan diam-diam bila true); preset harus cocok model (`DtwModelPreset::Small`, `::LargeV3Turbo`, dll.) |
| Callback segment | boleh | **tidak boleh** — `set_segment_callback_safe`/new-segment callback menghasilkan invokasi tidak konsisten dengan DTW |

Sumber: https://docs.rs/whisper-rs/latest/whisper_rs/struct.FullParams.html , https://docs.rs/whisper-rs/latest/whisper_rs/struct.WhisperContextParameters.html , https://docs.rs/whisper-rs/0.16.0/whisper_rs/enum.DtwMode.html , https://docs.rs/whisper-rs/latest/whisper_rs/enum.DtwModelPreset.html , https://docs.rs/whisper-rs/0.16.0/whisper_rs/type.WhisperTokenData.html

Perbandingan dengan faster-whisper:

- faster-whisper `word_timestamps=True` = alignment DTW atas cross-attention (alignment heads) + median filter + pengelompokan token jadi kata, menghasilkan start **dan** end per kata. DTW whisper.cpp memakai ide alignment-heads yang sama, jadi ini padanan semantik terdekat; `token_timestamps` t0/t1 adalah heuristik timestamp-token yang lebih kasar.
- Bedanya: whisper.cpp 0.16 hanya memberi `t_dtw` (titik akhir token; tidak ada `t_dtw_start` di struct). Turunkan: `end = t_dtw token terakhir kata`, `start = t_dtw token sebelumnya` (atau awal segment). Token BPE digabung jadi kata berdasarkan awalan spasi; tanda baca yatim digabung ke kata sebelumnya — logika `_refine_segment_words` lama (merge punct, collapse stutter ≥4, trim ekor senyap, monotonik min ~0.14 dtk) tetap dipakai di atasnya.
- Akurasi: **tidak ada benchmark primer** DTW whisper.cpp vs faster-whisper. Jangan klaim setara. Replay test wajib: audio ID + EN yang sama, bandingkan start/end kata vs output Python lama; terima bila median selisih dalam toleransi caption (usulan gerbang: ≤150 ms median, tidak ada kata hilang/berurutan rusak). Waspadai `t_dtw = -1`/tidak monotonik → fallback ke t0/t1 token_timestamps atau interpolasi dalam segment; karena itu aktifkan juga `set_token_timestamps(true)` sebagai jaring pengaman dan uji interaksinya di spike.
- Alternatif kasar `set_max_len(1)` + `set_split_on_word(true)` (segment per kata) mengubah segmentasi dan merusak konteks — bukan jalur utama.
- Konsekuensi arsitektur: preset DTW terikat model → ganti preset = buat ulang `WhisperContext` dengan preset DTW yang cocok. Model ggml custom lokal (pengganti custom HF CT2): preset tidak diketahui → `DtwMode::TopMost { n_top }` atau fallback token_timestamps.

## 3. Model GGML pengganti preset

Sumber resmi: HF `ggerganov/whisper.cpp` (dirujuk README models whisper.cpp) dan `ggml-org/whisper-vad` untuk VAD. Pola URL unduh: `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/<file>`.
- https://github.com/ggml-org/whisper.cpp/tree/master/models
- https://huggingface.co/ggerganov/whisper.cpp/tree/main
- https://huggingface.co/ggml-org/whisper-vad/tree/main

| File | Ukuran (HF) | Catatan |
|---|---|---|
| `ggml-small.bin` | 465.0 MB | full (f16); RAM ~852 MB menurut README whisper.cpp |
| `ggml-small-q8_0.bin` | 252.2 MB | opsi low lebih ringan |
| `ggml-small-q5_1.bin` | 181.3 MB | q5 untuk small namanya q5_1, bukan q5_0 |
| `ggml-medium.bin` | 1.43 GB | tidak direkomendasikan: lebih besar & lambat dari turbo-q8, akurasi di bawah turbo |
| `ggml-medium-q8_0.bin` | 785.2 MB | hanya bila ada alasan khusus |
| `ggml-medium-q5_0.bin` | 514.2 MB | idem |
| `ggml-large-v3-turbo-q5_0.bin` | 547.4 MB | paling ringan untuk turbo |
| `ggml-large-v3-turbo-q8_0.bin` | 833.7 MB | padanan terdekat int8 lama (818 MB) |
| `ggml-large-v3-turbo.bin` | 1.51 GB | full (f16), padanan best lama (1622 MB) |
| `ggml-silero-v6.2.0.bin` | 885 kB | VAD, dari `ggml-org/whisper-vad` |

SHA (git-lfs, dari README models) untuk verifikasi unduhan: small `55356645c2b361a969dfd0ef2c5a50d530afd8d5`, large-v3-turbo `4af2b29d7ec73d781377bfd1758ca957a807e941`, large-v3-turbo-q5_0 `e050f7970618a659205450ad97eb95a18d69c9ee`. Untuk q8_0 tidak ada di tabel README — ambil SHA-256 LFS dari HF saat implementasi dan pin di kode. Unduh ke `.part`, verifikasi ukuran+hash, rename atomik; model tidak di-embed ke binary.

Quantized vs full di CPU:

- q8_0 ≈ int8: ukuran ~55% dari full, kehilangan akurasi paling kecil di antara quantized — pilihan aman untuk tier medium, konsisten dengan perilaku lama (`compute_type="int8"`).
- q5_0: ~36% ukuran full, akurasi sedikit di bawah q8_0; kecepatan CPU **tidak dijamin** lebih cepat dari q8_0/full (dequantisasi bisa jadi bottleneck tergantung CPU) — jangan jadikan default hanya demi ukuran; tawarkan sebagai opsi hemat disk bila perlu, setelah benchmark di mesin target.
- Full f16: referensi akurasi, unduhan & RAM terbesar; tetap untuk tier best.
- Semua model di atas multilingual (tanpa `.en`) → ID + EN aman. Jangan pakai varian `.en`.

## 4. VAD / segmentasi

Perilaku asli `clipx/transcribe.py` (dibaca langsung):

- `word_timestamps=True`, `vad_filter=True`, `condition_on_previous_text=False` selalu.
- Transkrip penuh (WAV hasil ffmpeg `highpass=f=70,dynaudnorm`): `beam_size=5`, `vad_parameters={threshold:0.35, min_speech_duration_ms:120, min_silence_duration_ms:600, speech_pad_ms:250}`.
- Transkrip range klip (PCM mentah tanpa filter ffmpeg): VAD tetap on tapi parameter default faster-whisper, beam default. Inkonsistensi lama — di Rust satukan ke parameter tuned di atas (perubahan perilaku range yang disengaja, catat di DECISIONS).
- Post-filter hallucination: buang segment bila `no_speech_prob>0.85 && avg_logprob<-1.1`, atau teks cocok regex hallucination ("terima kasih menonton", "jangan lupa subscribe", "thanks for watching", dll.) dan `no_speech_prob>0.5`.

Padanan whisper.cpp:

- Model VAD terpisah: Silero ggml `ggml-silero-v6.2.0.bin` (885 kB, MIT) dari https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin — cukup kecil untuk dibundel di zip portable, tidak perlu unduh terpisah.
- Parameter `whisper_vad_params`: `threshold` (default 0.5), `min_speech_duration_ms` (250), `min_silence_duration_ms` (100), `max_speech_duration_s` (tak terbatas), `speech_pad_ms` (30), `samples_overlap` (0.1 dtk). Petakan nilai lama: 0.35 / 120 / 600 / — / 250 / 0.1.
- **Jebakan kritis**: `FullParams::enable_vad(true)` + `set_vad_model_path` + `set_vad_params` memang ada di API 0.16.0, tetapi `WhisperState::full` memanggil `whisper_full_with_state`, sedangkan preprocessing VAD whisper.cpp hidup di `whisper_full` (level context). Laporan pihak ketiga konsisten bahwa `params.vad` diam-diam diabaikan di jalur with-state. Ini **wajib dibuktikan di spike** (audio senyap panjang: apakah segment hallucination hilang / log VAD muncul) sebelum percaya.
  - https://docs.rs/whisper-rs/latest/whisper_rs/struct.WhisperState.html
  - https://docs.rs/crate/whisper-rs/latest/source/src/whisper_params.rs
- Desain aman (rekomendasi): VAD manual — `WhisperVadContext::segments_from_samples(WhisperVadParams, pcm)` → stitch potongan speech (dengan overlap 0.1 dtk + celah senyap pendek antar-potongan, meniru stitcher whisper.cpp/faster-whisper) → transkrip buffer hasil stitch → **remap semua timestamp segment + token/kata ke timeline asli** lewat tabel pemetaan. Ini juga menjamin timestamp kata ikut ter-remap (VAD bawaan berisiko hanya me-remap segment). Audio tanpa speech → hasil kosong, jangan panggil whisper sama sekali.
- Perbedaan semantik VAD: faster-whisper Silero punya hysteresis `neg_threshold`; whisper.cpp hanya satu `threshold` → batas segment tidak akan identik. Terima sebagai perbedaan engine, validasi lewat replay (kata tidak terpotong di awal/akhir ucapan; `speech_pad_ms=250` membantu).
- Segmentasi hasil akhir tetap dari timestamp-token model per jendela 30 dtk; VAD hanya membuang senyap sebelum decode (mengurangi hallucination + mempercepat).

## 5. Jebakan semantik lain

- **Bahasa**: default `FullParams` adalah `"en"`! Wajib eksplisit `set_language(None)` / `Some("auto")` / `set_detect_language(true)` untuk auto-detect (perilaku lama: selalu auto, tidak ada parameter bahasa di `transcribe.py`). Auto-detect menilai dari awal audio → klip pendek/campur ID-EN bisa salah bahasa; satu bahasa per panggilan `full`. Opsi UI auto/id/en adalah keputusan produk terpisah, bukan parity.
- **Initial prompt**: lama tidak pakai. `set_initial_prompt` ada, tapi jangan tambahkan demi parity — prompt membiaskan gaya/ejaan dan bisa memicu hallucination; juga panik bila ada null byte. `set_no_context(true)` = padanan `condition_on_previous_text=False`, wajib.
- **Temperature fallback**: default whisper.cpp `temperature=0.0`, `temperature_inc=0.2`, `entropy_thold=2.4` (padanan compression-ratio), `logprob_thold=-1.0`, `no_speech_thold=0.6` — sejalan default OpenAI/faster-whisper. Biarkan default; jangan set `set_no_speech_thold` mengira itu filter segment (dokumentasi crate masih menulis "not implemented as of v1.3.0"; di whisper.cpp modern ia ikut logika fallback). Filter segment tetap post-filter lama di kode kita: butuh `no_speech_prob` per segment + rata-rata `plog` token (buang token spesial/timestamp) — nama method persisnya (`no_speech_probability()`?) verifikasi di spike.
- **Suppress**: `suppress_blank` default true; `suppress_nst` (non-speech tokens) default **false**, sedangkan faster-whisper default menekan non-speech tokens. Uji `set_suppress_nst(true)` di replay (musik/efek suara) sebelum putuskan.
- **Beam**: `SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 }` untuk parity jalur penuh. Greedy lebih cepat tapi mengubah output — bukan default.
- **Threading**: `set_n_threads` default `min(4, hardware_concurrency)`. Lama: OMP/MKL/OPENBLAS dibatasi 4. Mulai dari 4; benchmark cap lebih tinggi (mis. 8) untuk turbo CPU, sisakan core untuk UI/ffmpeg. Satu `WhisperState` per job, jangan share antar-thread; serialkan job transkrip (context boleh dipakai ulang, buat state baru per job; ganti model = context baru karena preset DTW).
- **Cancel**: `set_abort_callback_safe(|| cancel_flag.load(...))` — dipanggil sebelum komputasi ggml berikutnya, jadi cancel tidak instan (menunggu graph/jendela berjalan selesai). `state.full` mengembalikan error → petakan ke `Cancelled` bila flag ter-set. Uji latensi cancel pada turbo CPU.
- **Progress**: `set_progress_callback_safe(|pct: i32| ...)` memberi persen. Lama: `segment.end/total`. Dengan buffer hasil stitch VAD, persen adalah terhadap audio ter-stitch, bukan durasi asli — clamp monotonik 0–0.99, kirim 1.0 hanya setelah selesai. Matikan `set_print_progress(false)` dan `set_print_realtime(false)` agar tidak mengotori stdout.
- **Callback segment + DTW tidak kompatibel** (di atas) → jangan pakai segment callback untuk progress/streaming hasil; ambil hasil setelah `full` selesai, seperti lama (segment diiterasi setelah decode).
- **Audio preprocessing**: pertahankan ffmpeg 16 kHz mono; filter `highpass+dynaudnorm` jalur penuh memengaruhi VAD + akurasi — parity berarti filter yang sama sebelum VAD maupun whisper. Range klip lama tanpa filter; menyatukan filter untuk range = perubahan perilaku, putuskan eksplisit.
- **Hallucination**: pertahanan berlapis lama dipertahankan semua: VAD, `no_context`, post-filter regex+no_speech, collapse stutter. Musik/senyap panjang adalah kasus uji wajib.
- **Custom model**: custom HF CT2 tidak didukung lagi (keputusan user). Pengganti yang masuk akal: terima path file `.bin` ggml lokal; DTW preset tidak diketahui → TopMost/token_timestamps. Validasi file (ukuran/hash hanya untuk preset resmi).

## 6. Rekomendasi konkret

```toml
[dependencies]
whisper-rs = { version = "=0.16.0", default-features = false }
# artifact GPU terpisah (pilih satu, uji dulu):
# whisper-rs = { version = "=0.16.0", features = ["vulkan"] }  # portable, GPU apa pun
# whisper-rs = { version = "=0.16.0", features = ["cuda"] }    # NVIDIA saja, urus DLL runtime
```

- Default portable: CPU, tanpa feature. GPU = artifact build kedua; **Vulkan lebih dulu dicoba** daripada CUDA untuk portabilitas (satu binary, tanpa bundel DLL CUDA), CUDA hanya bila benchmark Vulkan mengecewakan di NVIDIA target.
- Workflow Windows: pasang/verifikasi LLVM, set `LIBCLANG_PATH`, CMake + MSVC dari runner; smoke-build spike sebelum wave 1.
- Parameter transkrip: BeamSearch 5/-1.0, `set_language(None)`, `set_no_context(true)`, `set_token_timestamps(true)`, DTW preset sesuai model + `flash_attn=false`, `use_gpu` sesuai artifact, `set_n_threads(4)` awal, progress+abort callback safe, print semua off, VAD manual Silero (0.35/120/600/250/overlap 0.1), post-filter hallucination lama.
- Bundel `ggml-silero-v6.2.0.bin` (885 kB) di zip; model whisper diunduh saat pertama pakai (`.part` + verifikasi hash + rename).

### Tabel preset lama → baru

| Tier | Lama (CT2) | Baru (ggml) | Ukuran baru | DTW preset |
|---|---|---|---|---|
| low | `small` (Systran/faster-whisper-small, 486 MB) | `ggml-small.bin` | 465.0 MB | `Small` |
| medium | `Zoont/faster-whisper-large-v3-turbo-int8-ct2` (818 MB) | `ggml-large-v3-turbo-q8_0.bin` | 833.7 MB | `LargeV3Turbo` |
| best | `deepdml/faster-whisper-large-v3-turbo-ct2` (1622 MB) | `ggml-large-v3-turbo.bin` | 1.51 GB | `LargeV3Turbo` |
| (opsi hemat) | — | `ggml-large-v3-turbo-q5_0.bin` / `ggml-small-q8_0.bin` | 547.4 / 252.2 MB | sama |
| VAD | Silero ONNX tertanam faster-whisper | `ggml-silero-v6.2.0.bin` dibundel | 885 kB | — |

URL unduh: `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin`, `.../ggml-large-v3-turbo-q8_0.bin`, `.../ggml-large-v3-turbo.bin`, `.../ggml-large-v3-turbo-q5_0.bin`, `.../ggml-small-q8_0.bin`; VAD: `https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin`.

### Spike wajib sebelum wave 1 (yang belum terbukti dari docs)

1. Build `windows-latest` MSVC CPU sukses (LLVM/LIBCLANG_PATH), ukur binary; lalu vulkan; cuda hanya bila perlu (+uji mesin bersih).
2. `enable_vad` lewat `state.full`: jalan atau diam-diam diabaikan? (audio senyap/musik)
3. DTW `t_dtw` pada small + turbo-q8: monotonik, tidak -1, selisih kata vs faster-whisper (ID+EN), interaksi dengan `token_timestamps=true`.
4. Nama method `no_speech_prob` segment + hitung avg `plog`; `suppress_nst` on/off di audio musik.
5. Latensi cancel + akurasi progress dengan buffer VAD ter-stitch; kecepatan CPU q8_0 vs q5_0 vs full pada mesin target (RTF), thread 4 vs 8.
