# Handoff wave 3 -> wave 4 (2026-12-31)

Baca dulu: AGENTS.md root, rust/MAP.md, DECISIONS.md (ADR-001..020),
ROUTES.md, research/whisper-rs.md. Skill: rust-app-development wajib
pertama, rust-anything, ponytail, caveman. Taste/Impeccable tidak
(UI utuh kecuali teks kredensial ADR-020).

## Posisi
- Wave 3 checkpoint, belum commit/push koordinator; parent publish
  sesudah secret scan. Repo publik zhapers/Cliepp-Rust, wave 2 f58ba7b.
- Route penuh 40/96, fallback 56/96 = 58,3%; 5 handler error-path
  (hook/speakers/subtitles/analyze/url-analyze) eksekusi 501 wave 7.
- Replay HTTP 76/89 persis (baru wave 3 12/12, mock lokal).
  Differential llm lawan Python asli 52/52.
- cargo test 75/75, clippy -D warnings bersih, fmt bersih. Linux saja.
- llm.rs port penuh: chat fallback auto, suggest/hook/typo/translate
  siap pipeline; ureq =3.5.2 rustls+gzip (ADR-020), HTTPS wajib
  kecuali localhost, key hanya dari enkripsi ganda, teredact error.
- Obligations 1.144 blocker, 0 waived/attested/bound.
- Workflow+gitleaks belum aktif (Sul masukkan .github/workflows/ +
  Secret scanning/Push protection di GitHub).

## Gap jujur
- Analyze/hook/speakers/subtitles eksekusi pipeline belum (wave 7).
- DPAPI + font registry cfg(windows) belum compile Windows;
  verifikasi via GitHub Actions + tes PC Sul.
- SFX noise tidak byte-sama (asli hash() teracak per proses).
- 422 pydantic sebagian aproksimasi (2 kasus lama).

## Wave 4 berikutnya (transkrip) — preset TERKUNCI rekomendasi
Preset GGML dikunci dari research/whisper-rs.md (tinggal gas,
Sul tinggal veto bila tidak setuju):
- low = `ggml-small.bin` 465,0 MB, DTW preset Small.
- medium = `ggml-large-v3-turbo-q8_0.bin` 833,7 MB (padanan int8
  lama), DTW LargeV3Turbo. SHA-256 LFS q8_0 ambil dari HF saat
  implementasi dan pin di kode (tidak ada di tabel README).
- best = `ggml-large-v3-turbo.bin` 1,51 GB, DTW LargeV3Turbo.
- VAD `ggml-silero-v6.2.0.bin` ~885 KB dibundel; VAD manual +
  remap timestamp kata (research VAD), flash_attn=false untuk DTW,
  whisper-rs pin =0.16.0 CPU, unduh .part + verifikasi hash +
  rename atomik, model tidak di-embed.
- Route wave 4: whisper/models + download/status + transcribe yang
  tidak butuh pipeline penuh; eksekusi analyze tetap wave 7.
- Keputusan Sul sebelum wave 5: model wajah ONNX + segmenter
  (research/ort-face-segmenter.md: YuNet + u2netp/PP-HumanSeg).
Checkpoint lagi, secret scan sebelum publish.
