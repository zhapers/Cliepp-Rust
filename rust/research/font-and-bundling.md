# Font (pengganti PIL `ImageFont`) + bundel binary eksternal — riset wave 0

Sumber primer saja: docs.rs, repo resmi, lisensi resmi. Tanggal cek: 2026-12-31.
Bukan nasihat hukum; bagian lisensi = ringkasan kewajiban dari teks lisensi/proyek.

## A. Pengganti PIL `ImageFont`

### Pemakaian sekarang (`clipx/captions.py`)

- PIL **hanya** untuk layout hook, bukan render caption: `_hook_font()` (baris 461–475)
  memilih face bold/black/heavy non-italic dari family pilihan user, fallback `arialbd.ttf`,
  ukuran 1000px; `_hook_layout()` memakai `font.getlength()` (advance) +
  `font.getbbox(anchor="ls")` (ink bounds) untuk wrap + kotak background ASS.
  Render teks sesungguhnya = libass via ffmpeg `subtitles=`.
- `_hook_face()` membaca manual tabel SFNT (`head` unitsPerEm, `OS/2` sTypoAscender/Descender,
  `name` ID 1 = legacy family untuk libass/DirectWrite) — bukan dari PIL.
- Enumerasi font **sudah custom, bukan PIL**: `_installed_fonts()` baca registry
  `HKLM`+`HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts`, resolve path relatif ke
  `%WINDIR%\Fonts` dan `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, parse `name` ID 16/1
  (termasuk TTC). `available_fonts()` → daftar family untuk UI;
  `font_files()` → path file untuk staging fontsdir libass (`reframe.py`).
- Konsekuensi port: kebutuhan = (1) enumerasi family+file persis seperti di atas,
  (2) pilih face bold, (3) advance + ink bbox + ascent/descent + legacy family name.
  Tidak perlu rasterisasi sama sekali.

### Perbandingan crate

| Crate | Enumerasi font Windows | Ukur advance/kerning/shaping | Lisensi | Ukuran/dep |
|---|---|---|---|---|
| `fontdb` + `ttf-parser` | `load_system_fonts()` scan direktori predefined saja, **tanpa system API/registry**; user fonts Windows didukung sejak 0.8, drive non-`C:` sejak 0.16.2. Query CSS-like family/weight/style, simpan `Source::File(path)` + index TTC. Tidak ada fallback per-codepoint. | `ttf-parser`: `glyph_index`, `glyph_hor_advance`, `glyphs_kerning` (tabel `kern` legacy), `outline_glyph` → bbox ink, `units_per_em`, ascender/descender, name table. **Bukan shaper**: GPOS kerning/ligatur GSUB/ZWJ tidak diterapkan (tabel GPOS bisa diparse, penerapan = kerja shaper). | `fontdb` MIT; `ttf-parser` MIT OR Apache-2.0 | Terkecil: parser zero-alloc + DB in-memory; tanpa rasterizer/shaper |
| `ab_glyph` | Tidak ada; terima bytes/path dari kita | `h_advance_unscaled` + `kern_unscaled` (tabel `kern` via ttf-parser fork `owned_ttf_parser`), outline + `glyph_bounds`. Tanpa shaping/fallback. Rasterizer ikut terbawa padahal tak dipakai. Skala `PxScale` non-standar (pixel height) — rawan beda faktor vs rumus 1000px sekarang | Apache-2.0 | Kecil (~21 KB source crate), tapi duplikasi parser di atas `fontdb` |
| `fontdue` | Tidak ada; terima bytes | Layout naif per-`char`, advance dibulatkan `ceil`; `horizontal_kern` ada tapi `Layout::append` tidak memakainya; README sendiri: kelas library **tanpa shaping**, arahkan ke cosmic-text untuk shaping. Font di-parse penuh + outline di-flatten saat load — boros untuk sekadar ukur | MIT OR Apache-2.0 OR Zlib | Kecil, tapi rasterizer lagi-lagi tak terpakai |
| `cosmic-text` | Lewat `fontdb` (gap registry sama) | Satu-satunya shaping beneran: HarfRust (port HarfBuzz) = GPOS kerning, ligatur, bidi/RTL, fallback per-karakter (daftar ala Chromium/Firefox), color emoji via `swash`. `Shaping::Advanced` vs `Basic` (tanpa fallback) | MIT OR Apache-2.0 | Terbesar: fontdb + HarfRust + swash + unicode-bidi/linebreak/script; API `Buffer` untuk layout UI, bukan ukur-satu-baris + ink bbox |

Sumber: fontdb — <https://docs.rs/crate/fontdb/0.16.2/source/README.md>,
<https://github.com/razrfalcon/fontdb/blob/HEAD/CHANGELOG.md>;
ttf-parser — <https://docs.rs/crate/ttf-parser/0.19.2>;
ab_glyph — <https://docs.rs/crate/ab_glyph/0.2.32/source/Cargo.toml>,
<https://docs.rs/ab_glyph/0.2.11/ab_glyph/trait.Font.html>;
fontdue — <https://docs.rs/crate/fontdue/0.9.3/source/README.md>;
cosmic-text — <https://raw.githubusercontent.com/pop-os/cosmic-text/main/README.md>,
<https://docs.rs/cosmic-text/0.18.2/src/cosmic_text/shape.rs.html>.
Ukuran binary delta tidak diklaim dari riset ini — ukur saat wave 1 (`cargo bloat`/diff
release); urutan relatif di atas dari pohon dependensi masing-masing.

### Cukupkah tanpa shaping?

- Indonesia/Inggris = Latin LTR: advance per glyph + `kern` legacy ≈ hasil PIL sekarang
  (PIL basic layout juga tidak shaping penuh). Selisih GPOS/ligatur kecil, dan layout hook
  sudah punya `safety` padding 4% untuk face non-bold. Risiko nyata: wrap/box meleset
  beberapa px, bukan teks rusak — render tetap libass.
- Emoji/simbol di luar face utama: tanpa fallback, `glyph_index` = `None` → harus fallback
  manual per-`char` ke `font_fallbacks` user, lalu font emoji sistem (mis. Segoe UI Emoji),
  kalau tidak lebar terhitung 0/.notdef dan box kekecilan. ZWJ sequence (👨‍👩‍👧) tetap
  terhitung per codepoint — terima sebagai deviasi, atau naik ke cosmic-text.
- Catatan paritas: `fontdb` mengutamakan typographic family (name ID 16); `_hook_face`
  butuh legacy family (ID 1) untuk ASS. Ambil ID 1 via `ttf-parser` name table sendiri,
  jangan pakai `FaceInfo.families` mentah untuk nama style ASS.

### Rekomendasi A

**`fontdb` + `ttf-parser`, enumerasi registry tetap custom.**
Port `_installed_fonts()` apa adanya (registry HKLM/HKCU + dua root Fonts) lalu
`load_font_file()` tiap path ke `fontdb::Database` — jangan andalkan `load_system_fonts()`
saja (font terdaftar di registry tapi di luar folder standar akan hilang dari UI, regresi
dari perilaku sekarang). Pilih face via query weight/style, ukur via `ttf-parser`
(advance + `glyphs_kerning` + outline bbox), fallback manual per-char.
`ab_glyph`/`fontdue` ditolak: rasterizer tak terpakai + tetap butuh enumerasi sendiri.
`cosmic-text` hanya jika nanti shaping/emoji eksak jadi syarat; harganya pohon dep terbesar
dan fallback-nya belum tentu sama dengan pilihan libass/DirectWrite, jadi paritas ukur
tetap tidak terjamin.

## B. Bundel `yt-dlp.exe` + `ffmpeg`/`ffprobe` portable

### Cara sekarang

- `build.ps1`: unduh **latest** (tidak di-pin) asset `ffmpeg-N-*-win64-gpl-shared.zip`
  dari `BtbN/FFmpeg-Builds` (repo kini `FFmpeg-Builds/FFmpeg-Builds`), ekstrak **hanya**
  `bin/ffmpeg.exe`, `ffprobe.exe`, `*.dll` — `LICENSE`/doc dibuang. `clipx.spec` taruh di
  `_internal/ffmpeg/`; `config.py:_bundled()` cari relatif `sys.executable` lalu `_MEIPASS`,
  urutan: env `FFMPEG` → bundled → `PATH` → winget Gyan. `ffprobe` = sibling `ffmpeg`.
- `yt-dlp` sekarang library Python in-process (`fetch.py: YoutubeDL(options)`:
  format `bv*[height<=1080]+ba/b[height<=1080]`, merge mp4, `ffmpeg_location`,
  progress/postprocessor hooks, cookiefile opsional). Belum ada `yt-dlp.exe`.
- `THIRD-PARTY.md` belum menyebut ffmpeg/yt-dlp sama sekali → gap lisensi yang sudah ada,
  bukan baru di Rust. `build-portable.ps1` zip folder apa adanya + `portable.txt` marker.
- Kebutuhan encoder nyata: `libx264`/`libx265` (CPU, `export.py`), `h264/hevc_nvenc|qsv|amf`
  (probe runtime, `gpu.py`), `libass` (`subtitles=`), `aac`/`libopus`. Jadi varian LGPL
  **tidak cukup** tanpa mengganti encoder CPU.

### yt-dlp

- Kode yt-dlp = Unlicense, **tapi** executable PyInstaller resmi (`yt-dlp.exe`) memuat kode
  GPLv3+, sehingga karya gabungannya GPLv3+; detail di `THIRD_PARTY_LICENSES.txt` repo.
  Redistribusi exe-nya = kewajiban GPLv3+ untuk binary itu (lihat bawah), bukan bebas total.
- Unduh resmi: GitHub Releases `yt-dlp/yt-dlp`, asset `yt-dlp.exe` (Windows x64 standalone,
  rekomendasi resmi untuk Windows), verifikasi `SHA2-256SUMS` (+ `.sig` GPG, public key di repo).
  Pin versi + hash di script build; jangan `latest` diam-diam.
- Update mandiri: `yt-dlp -U` hanya untuk release binary, tetap di channel-nya
  (stable/nightly/master; `--update-to` untuk pindah). Risiko di folder portable:
  (1) folder read-only/Program Files → update gagal; (2) binary berubah di luar rilis
  Cliepp → versi tak teruji, hash/manifest update Cliepp tak cocok, antivirus/SmartScreen
  bisa flag exe baru tak bertanda tangan; (3) user menjalankan `-U` manual = di luar kendali
  kita, tidak bisa dilarang. Mitigasi: tombol "Update yt-dlp" eksplisit di app yang
  menjalankan `-U` dan menampilkan hasil, bukan auto-update diam-diam; tulis ke folder
  portable yang sama (exe menimpa dirinya), tangani gagal = tetap pakai versi lama.
  Stable sering basi dan rawan breakage situs; upstream merekomendasikan nightly untuk
  pengguna reguler — pertimbangkan bundle nightly, update tetap se-channel.
- Dependensi baru yang ikut: full YouTube support butuh `yt-dlp-ejs` + JS runtime
  (deno direkomendasikan; node/bun/QuickJS bisa) — cek apakah `yt-dlp.exe` resmi sudah
  membundel ejs dan apakah runtime harus dibundel/dideteksi dari sistem; ini tambahan
  ukuran + lisensi yang belum ada di versi Python sekarang.
- Subprocess pengganti hooks: `--ffmpeg-location <dir>`, `-f`, `--merge-output-format mp4`,
  `-o`, `--no-playlist`, `--socket-timeout 30`, `--cookies <file>`,
  `--progress-template` + `--newline` untuk progress (upstream: jangan parse stdout biasa),
  `--print after_move:filepath` untuk path hasil.
  Sumber: <https://github.com/yt-dlp/yt-dlp/tree/2026.07.04> (README: Release Files,
  Licensing, Update, Dependencies).

### ffmpeg: gyan.dev vs BtbN (FFmpeg-Builds)

| | gyan.dev | BtbN / FFmpeg-Builds |
|---|---|---|
| Varian | essentials / full / full-shared; **semua GPLv3**, 64-bit static (full juga shared) | `gpl`, `lgpl`, `nonfree` + versi `-shared` masing-masing; `lgpl` tanpa lib GPL-only (terutama libx264/libx265); `nonfree` = +fdk-aac, **jangan redistribusi** |
| libass | Ada di essentials | Ada (`scripts.d/50-libass.sh`, DirectWrite di Windows) |
| HW encode | amf + nvenc/nvdec + libvpl (QSV) di semua build | ffnvcodec/nvenc, AMF, oneVPL/libmfx (QSV) di scripts.d |
| libx264/x265 | Ada (essentials) | Ada di `gpl`/`gpl-shared`, tidak di `lgpl*` |
| Ukuran | Static per-exe besar; ffmpeg+ffprobe = dua salinan library yang sama (essentials zip ~113 MB snapshot Des 2026, `.7z` jauh lebih kecil; verifikasi saat pin) | `gpl-shared`: exe kecil + DLL `libav*` dipakai bersama ffmpeg/ffprobe → total folder lebih kecil dari static ganda; zip rilis harian, retensi 14 harian + akhir bulan 2 tahun, ada tag `latest` melayang |
| Min. Windows | Win10+ | Win10 22H2 (target Win7+UCRT, tanpa jaminan di bawah 22H2) |

Sumber: <https://www.gyan.dev/ffmpeg/builds/>, <https://github.com/FFmpeg-Builds/FFmpeg-Builds>.
FFmpeg inti LGPLv2.1+, bagian opsional GPL + library GPL (libx264 dll) membuat binary
berlisensi GPL; `--enable-version3` → GPLv3. <https://ffmpeg.org/legal.html>

### Kewajiban redistribusi dalam zip portable

Binary GPL (ffmpeg gpl-shared, yt-dlp.exe) yang dibundel = convey object code GPLv3:
wajib sertakan teks lisensi + Corresponding Source atau akses setara ke source-nya
(GPLv3 §6: untuk unduhan jaringan, tawarkan source lewat tempat yang sama tanpa biaya
tambahan; written offer ≥3 tahun untuk media fisik). Praktik konkret untuk Cliepp:

1. `licenses/` di zip: `GPL-3.0.txt`, lisensi yt-dlp (`THIRD_PARTY_LICENSES.txt` dari
   rilis yang dibundel), lisensi ffmpeg + daftar library, dan `THIRD-PARTY.md` diperbarui
   (nama, versi persis, URL rilis, hash).
2. Source offer: halaman rilis Cliepp yang sama memuat link source persis versi yang
   dibundel (tarball yt-dlp tag tsb; source ffmpeg commit tsb + script/variant BtbN +
   configure line dari `ffmpeg -version`). Link ke upstream saja lemah kalau upstream
   menghapus rilis lama (retensi BtbN terbatas) — simpan salinan source/asset yang di-pin
   di rilis Cliepp sendiri.
3. Jangan batasi hak user atas binary GPL itu (EULA/README tidak boleh melarang
   ekstrak/redistribusi ffmpeg/yt-dlp-nya).
4. Subprocess + argumen CLI = program terpisah secara normal (mere aggregation),
   jadi lisensi Cliepp sendiri tidak otomatis jadi GPL — selama tidak link library-nya
   ke proses Rust. Jangan link `libav*` DLL dari Rust; tetap exec.
   Sumber: <https://www.gnu.org/licenses/gpl-3.0.dbk>, <https://ffmpeg.org/legal.html>
   (checklist LGPL-nya untuk linking; untuk binary GPL kewajiban source di atas yang berlaku).

### Menemukan binary relatif exe

- Layout portable usulan: `Cliepp.exe` + `tools/ffmpeg/{ffmpeg.exe,ffprobe.exe,*.dll}` +
  `tools/yt-dlp.exe` + `licenses/` + `portable.txt` + `data/`.
- Resolusi di Rust: `std::env::current_exe()` → parent → `tools/...`; **bukan** CWD
  (shortcut/double-click CWD tidak menentu) dan bukan `PATH` duluan (versi liar user bisa
  tanpa libass/libx264). Urutan: env override (`CLIEPP_FFMPEG`, `CLIEPP_YT_DLP`) →
  bundled relatif exe → `PATH` sebagai fallback terakhir + probe kemampuan
  (`ffmpeg -hide_banner -encoders`/`-filters` cek libx264, subtitles) sebelum pakai
  fallback. `ffprobe` selalu sibling `ffmpeg` terpilih. yt-dlp diberi
  `--ffmpeg-location <dir tools/ffmpeg>` eksplisit.
- Tauri: `bundle.externalBin` (sidecar) menaruh binary di samping exe utama dan butuh
  suffix target-triple saat build; DLL pendamping ffmpeg + `yt-dlp.exe` yang harus bisa
  menimpa dirinya saat `-U` lebih cocok sebagai `bundle.resources`/file folder portable
  yang disalin script packaging, bukan sidecar. Putuskan di wave packaging; resolusi
  `current_exe` di atas bekerja untuk keduanya.
  Sumber: <https://tauri.app/develop/sidecar/>
- Verifikasi build: pin versi+SHA256 kedua binary di script (ganti pola `latest`
  sekarang), cek `ffmpeg -version` memuat `--enable-gpl --enable-libass --enable-libx264`
  dan encoder nvenc/qsv/amf terdaftar, `yt-dlp --version` sesuai pin.

### Rekomendasi B

Tetap **BtbN `win64-gpl-shared`** (seperti sekarang: libass + x264/x265 + nvenc/qsv/amf,
DLL bersama = folder terkecil), tapi pin rilis akhir-bulan + hash, jangan `latest`.
**`yt-dlp.exe` resmi** dari GitHub Releases (pin + verifikasi `SHA2-256SUMS`), update
hanya lewat tombol eksplisit `-U`. Keduanya di `tools/` relatif `current_exe`, exec
subprocess, `licenses/` + source offer di rilis yang sama. gyan.dev essentials hanya
cadangan kalau BtbN bermasalah: sama-sama GPLv3 + libass/HW lengkap, tapi static ganda
ffmpeg+ffprobe jauh lebih besar di folder portable.
