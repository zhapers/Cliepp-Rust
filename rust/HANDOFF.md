# Handoff wave 4 -> wave 5 (2026-12-31)

Baca dulu: AGENTS.md root, rust/MAP.md, DECISIONS.md (ADR-001..022),
ROUTES.md, research/ort-face-segmenter.md. Skill: rust-app-development
wajib pertama, rust-anything, ponytail, caveman. Taste/Impeccable
tidak (UI utuh kecuali teks kredensial ADR-020 + whisper ADR-021).

## Posisi
- Wave 4 checkpoint, belum commit/push koordinator; parent publish
  sesudah secret scan. Repo publik zhapers/Cliepp-Rust.
- Route penuh 48/96, fallback 48/96 = 50,0%; 5 handler error-path
  (hook/speakers/subtitles/analyze/url-analyze) eksekusi 501 wave 7.
- Replay HTTP 108/119 persis (baru wave 4 090-119: 30/30).
  Differential transcribe lawan Python asli 28/28.
- cargo test 85/85 (+1 ignored spike), clippy -D warnings + fmt
  bersih. Linux saja; Windows via Actions + PC Sul.
- transcribe.rs: preset GGML pin byte+SHA-256, unduh .part resume +
  verifikasi + rename atomic, VAD manual + stitch/remap, DTW,
  hallucination + refine + parse_srt port persis. Spike tiny+VAD di
  luar repo: TTS 4,00 dtk persis, senyap kosong, RSS plateau
  85.432 KB, `enable_vad` bawaan terbukti diabaikan (ADR-021).
- Obligations 1.139 blocker, 0 waived/attested/bound.
- Workflow+gitleaks belum aktif (Sul masukkan .github/workflows/ +
  Secret scanning/Push protection di GitHub). Workflow salinan sudah
  berisi LIBCLANG_PATH + bundel VAD terverifikasi SHA-256.

## Gap jujur
- Analyze/hook/speakers/subtitles eksekusi pipeline belum (wave 7);
  transcribe siap dipakai pipeline.
- DPAPI + font registry cfg(windows) + build native whisper-rs
  Windows belum terkompilasi Windows; verifikasi Actions + PC Sul.
- Custom whisper HF/CT2 ditolak; custom = file `.bin` GGML lokal.
  Audio tanpa speech bahasa `und`. Teks GGML tidak byte-sama CT2.
- SFX noise tidak byte-sama; 422 pydantic sebagian aproksimasi.

## Wave 5 berikutnya (vision) — keputusan Sul TERKUNCI (ADR-022)
- Tier kualitas visual Low/Standard, Medium (default), High;
  nama konsisten low/medium/best sebisa mungkin, UI minimal.
- Segmenter: Low/Standard PP-HumanSeg (~6,2 MB), Medium u2netp
  (4,6 MB), High MODNet (25,9 MB). Unduh on-request per pilihan,
  pin ukuran+SHA-256, tidak dibundel semua.
- Face: YuNet satu model bawaan semua tier (~230 KB), jujur di UI.
- Model kustom user: file `.onnx` lokal (face + segmenter) di
  `data/models/custom`, hash dicatat prefs, tier bawaan tetap ada.
  Gerbang FORMAT keras: hanya ONNX yang benar-benar parse
  (ekstensi + protobuf); rename palsu (.exe/.zip/.py -> .onnx)
  DITOLAK, wajib test. Di dalam ONNX valid: bebas + peringatan
  sumber tepercaya + konfirmasi eksplisit "saya paham risikonya"
  (DWYOR), validasi signature hanya memberi tahu risiko, bukan
  gerbang larangan. Gagal teknis nyata = error jelas + tawarkan
  bawaan, tanpa crash, setting user tidak dikunci. Tidak unduh
  model kustom dari URL; tidak jalankan kode di luar inferensi ort.
- Wajib benchmark tiap tier: ms/frame CPU + contoh mask.
Checkpoint lagi, secret scan sebelum publish.
