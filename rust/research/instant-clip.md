# Instant clip wave 10 — riset capture Windows

Tanggal: 2027-01-01. Ide/UX Rewarp (GPL) saja, kode tidak disalin.

## Pilihan capture

| Jalur | Plus | Minus | Keputusan |
|---|---|---|---|
| Windows Graphics Capture (WGC) | Per-window/monitor, frame GPU, border indikator bawaan, Win10 1903+ | COM/WinRT besar, picker/consent, audio tetap terpisah, tidak bisa dibuktikan dari VM Linux | Target spike PC Sul bila `ddagrab` gagal game fullscreen |
| DXGI Desktop Duplication via ffmpeg `ddagrab` | ffmpeg sudah dibundel+pin, segment muxer ring siap, encode nvenc/qsv/amf/libx264 satu pipeline | Monitor saja, exclusive fullscreen/anti-cheat bisa hitam/gagal, audio loopback tidak satu jalur | **v1 wave 10** |
| GDI `gdigrab` | Kompatibel tua | CPU berat, fps rendah | Ditolak |

## Encode + audio

- Encoder `auto`: probe wave 6 (`gpu.rs`) h264 nvenc → qsv → amf,
  fallback `libx264` preset veryfast. Bitrate/fps dari setting user.
- Audio sistem+mic track terpisah: ffmpeg Windows tidak punya WASAPI
  loopback satu jalur yang pasti di essentials; `dshow` butuh device
  virtual. v1 jujur video saja, status API menyebut `audio_tracks: []`
  dan gap ini wajib spike PC Sul (WASAPI loopback + mic, mux 2 track).
- Ring buffer: segmen MP4 2 detik di data app, cap keras durasi +
  byte (RAM cap user), segmen tertua dihapus, drop dihitung. Bukan
  frame mentah di RAM.

## Privasi / proses

- Default MATI. Opt-in eksplisit di settings; tray hanya bila user
  mengaktifkan; autostart hanya centang eksplisit, default tidak.
- Bukan service/scheduled task/daemon. Indikator rekam selalu
  terlihat saat armed/recording. Tutup app tanpa tray = child
  ffmpeg mati (stop + Job Object wave 8).
- Hotkey global `RegisterHotKey` (default F8, bisa diubah), konflik
  hotkey = error status jelas, bukan gagal diam-diam.

## Spike wajib PC Sul

1. CI Windows hijau, installer terpasang, label versi cocok.
2. Aktifkan instant clip, indikator terlihat, main game borderless +
   fullscreen, F8, clip 60 detik masuk library, suara dicek (gap audio).
3. Tray opt-in: tutup window, perekam hidup + indikator tray; matikan
   opt-in, tutup app, tidak ada proses tertinggal di Task Manager.
4. Autostart default mati sesudah install; centang, restart, baru hidup.
5. RAM/CPU selama 10 menit di batas setting; buffer tidak tumbuh.
6. Hotkey konflik (F8 dipakai app lain) memberi error jelas.
