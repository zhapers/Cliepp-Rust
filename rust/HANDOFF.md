# Handoff wave 2 -> wave 3 (2026-12-31)

Baca dulu: AGENTS.md root, rust/MAP.md, DECISIONS.md (ADR-001..019),
ROUTES.md. Skill: rust-app-development wajib pertama, rust-anything,
ponytail, caveman, cli-anything. Taste/Impeccable tidak (UI utuh).

## Posisi
- Wave 2 checkpoint, belum commit/push koordinator; parent publish
  sesudah secret scan. Repo publik zhapers/Cliepp-Rust, wave 1 09cfff8.
- Route 38/96, fallback 58/96 = 60,4%. Replay HTTP 64/77 (baru 44/44).
- cargo test 66/66, clippy -D warnings bersih, fmt bersih. Linux saja.
- Modul: captions 3.402, timeline 1.433, ai_meta 1.215, hook 947,
  speakers 882, sfx 771, credentials 704, posts 634, presets ~330.
- Kredensial enkripsi ganda (ADR-014) + migrasi .env; DPAPI Windows
  belum terkompilasi/terverifikasi, tunggu Actions + PC Sul.
- Portable sungguhan ADR-015 teruji folder sementara: data di .\data,
  fake HOME/AppData kosong, proses tertinggal 0, plaintext key tidak
  ditemukan. Zip workflow sekarang menyertakan portable.txt.
- Leak ADR-016: cache font dibatasi 32 family; soak RSS plateau
  53,7 MB sesudah warmup 10k request, datar 20k-30k. Bukan klaim
  bebas leak; audit lagi wave transcribe/face/render.
- Obligations 1.146 blocker / 1.140 tanpa kasus, 0 waived.
- Binary static .b64 round-trip 10/10; workflow+gitleaks belum aktif
  (Sul masukkan .github/workflows/ + Secret scanning/Push protection).

## Gap jujur
- Hook/speakers/subtitles eksekusi pipeline belum (501 sesudah load).
- Teks UI lama "disimpan dalam .env" salah sejak ADR-014; ubah teks
  frontend minimal perlu keputusan Sul (frontend utuh ADR-001).
- Font registry Windows + DPAPI cfg(windows) belum compile Windows.
- SFX noise tidak byte-sama (asli hash() teracak per proses).
- 422 pydantic sebagian aproksimasi; renders cutoff UTC.

## Wave 3 berikutnya (AI)
llm 552: provider OpenAI-compatible, fallback model, usage record
(ai_meta extract/record/prompt sudah siap), route settings/test +
projects analyze/clips yang tidak butuh transcribe/render. Kunci
preset whisper GGML sebelum wave 4, model ONNX sebelum wave 5.
Checkpoint lagi, secret scan sebelum publish.
