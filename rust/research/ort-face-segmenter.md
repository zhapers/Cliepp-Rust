# ort + face detector + segmenter — riset wave 0

Tanggal: 2026-12-31. Sumber primer saja (docs.rs, repo/docs resmi model).
Target: Windows portable, build GitHub Actions, CPU. Keputusan Sul: MediaPipe → ONNX via crate `ort`.

## Konteks pemakaian asli

- `clipx/face.py`: BlazeFace short-range TFLite, `min_detection_confidence=0.5`. Frame sampel ffmpeg 6 fps lebar 480 `rgb24`, di-scan tile persegi overlapping (BlazeFace mau input ~persegi), ambil box terbesar → centre-x, lalu interpolasi + median + smoothing alpha 0.35 + keyframe 0.5 dtk (Python murni, pindah apa adanya). `layout_faces()`: maks 4 box terbesar dari 5 frame. `track_box()`: deteksi di ROI persegi sekitar target + skor jarak/ukuran/ZNCC, fallback template matching. Landmark tidak dipakai; yang dibutuhkan centre + w/h box. Detector pengganti harus kuat di wajah besar/dekat dalam tile/ROI.
- `clipx/background.py`: dua mode, model unduh on-request, pin ukuran + SHA-256. `quality` = `u2netp.onnx` (sudah ONNX, CPU, `intra_op_num_threads=2`, resize squash 320×320, normalisasi ImageNet, mask output pertama). `fast` = `selfie_segmenter.tflite` MediaPipe, ambil `confidence_masks[-1]`. `cutout()`: crop tetap maks 720p 30 fps, alpha per frame, tanpa temporal smoothing mask.

## 1. Crate `ort`

- Versi terkini: `2.0.0-rc.15`, membungkus ONNX Runtime 1.31; belum ada 2.0 stable. Lisensi MIT OR Apache-2.0. Pin exact `=2.0.0-rc.15` — masih RC, API bisa berubah antar-rc. https://docs.rs/crate/ort/latest
- `download-binaries` (default): build script unduh prebuilt **statically-linked** ONNX Runtime dari CDN pyke.io, wajib salah satu feature TLS (`tls-native` default). Tanpa feature ini harus compile ORT sendiri + `ORT_LIB_PATH`. https://ort.pyke.io/setup/cargo-features https://ort.pyke.io/setup/linking
- Link statis = satu exe portable, tanpa `onnxruntime.dll` terpisah, dan menghindari DLL `onnxruntime.dll` lama bawaan System32 Windows yang bisa ke-load duluan. Ini jalur rekomendasi.
- `load-dynamic`: tidak link compile-time, wajib `ort::init_from(path)` sebelum API ort lain; exe tetap start bila DLL hilang, error bisa ditangani. Cocok hanya bila mau ship DLL terpisah + update runtime tanpa rebuild. DLL Microsoft x64 ~11,9–14,7 MB (ORT 1.30–1.32); bila pakai DirectML, `DirectML.dll` juga harus ikut (versi System32 bisa terlalu tua). https://bugzilla.mozilla.org/show_bug.cgi?id=2094454
- Semua build Windows pyke menyertakan DirectML EP, tapi feature `directml` + registrasi EP tetap perlu untuk memakainya. CPU murni: tidak perlu feature EP apa pun, fallback CPU otomatis. https://ort.pyke.io/perf/execution-providers
- Feature disarankan: `default-features = false`, `features = ["std", "download-binaries", "tls-native", "ndarray"]`. Default juga menyalakan `tracing` + `copy-dylibs`, tidak perlu di sini. https://ort.pyke.io/setup/cargo-features
- **Risiko CPU tua**: semua binary x86-64 pyke baseline **x86-64-v3** (Haswell 2013+/Ryzen+). CPU lebih tua / Pentium murah bisa crash illegal instruction. https://ort.pyke.io/misc/prebuilt-binaries
- Ukuran: arsip statis Windows+DirectML terkompresi ~30,3 MB (pengukuran pihak ketiga, bukan janji). Kenaikan ukuran exe final belum ada pengukuran primer — estimasi belasan–puluhan MB, **wajib diukur di CI pertama**, jangan klaim angka pasti. https://github.com/willyham/luxforge/blob/HEAD/docs/research/object-removal/inference-runtimes.md
- Prebuilt sejak rc.12 terattestasi; `ort-sys` cek SHA-256 terhadap `dist.tsv`, bisa diverifikasi `gh attestation verify --owner pykeio`. https://ort.pyke.io/misc/prebuilt-binaries
- Jebakan CI:
  - Build butuh internet ke CDN pyke.io; cache direktori cache `ort-sys` antar-run.
  - Link statis MSVC bisa kena mismatch CRT/STL pada kombinasi versi tertentu.
  - Kombinasi feature EP tanpa prebuilt cocok = compile error; `lax-feature-matching` hanya bila sadar risikonya.
  - `ORT_LIB_PATH` mengoverride download — pastikan tidak ter-set nyasar di CI.
  - `copy-dylibs` di Windows menyalin DLL (symlink butuh Developer Mode) dan hanya untuk binary crate; jebakan tests/examples. Tidak relevan bila link statis. https://ort.pyke.io/setup/linking

## 2. Kandidat face detector

### YuNet (OpenCV Zoo) — rekomendasi

- File: `face_detection_yunet_2026may.onnx`, 229.738 byte, SHA-256 `ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0`, input dinamis simbolik H/W (re-export dari 2023mar). Versi `2023mar` (232.589 byte) input tetap 640×640 di graph — OpenCV DNN mengabaikan, ORT tidak; untuk `ort` pakai 2026may. https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet
- **Jebakan unduh**: file di Git LFS, `raw.githubusercontent.com` memberi pointer ~131 byte. URL benar pola `https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2026may.onnx` (redirect ke media), atau pin commit.
- Lisensi MIT (seluruh direktori model). Catatan risiko: dilatih di WIDER FACE yang terms datasetnya non-commercial research; lisensi bobot yang dinyatakan OpenCV Zoo adalah MIT.
- Input `input` f32 `[1,3,H,W]` NCHW, **BGR**, nilai mentah 0..255 tanpa normalisasi, H/W kelipatan 32 (pad kanan/bawah). Dari frame RGB ffmpeg: tukar R/B saat packing. Input dinamis → tiling persegi mungkin tidak perlu lagi, satu inferensi per frame/ROI.
- Output 12 tensor, stride 8/16/32: `cls_s [1,A,1]`, `obj_s [1,A,1]`, `bbox_s [1,A,4]`, `kps_s [1,A,10]`, `A=(H/s)(W/s)`.
- Decode hand-roll dari kode resmi OpenCV: `score=sqrt(clamp(cls,0,1)*clamp(obj,0,1))`; `cx=(c+bbox0)*s`, `cy=(r+bbox1)*s`, `w=exp(bbox2)*s`, `h=exp(bbox3)*s`; landmark `(kps+c)*s`. Lalu NMS IoU hand-roll. Default OpenCV score 0,9 / NMS 0,3 / topK 5000; tutorial memakai 0,85. Angka tidak sebanding dengan `0.5` BlazeFace lama — threshold wajib dituning empiris. https://raw.githubusercontent.com/opencv/opencv/4.x/modules/objdetect/src/face_detect.cpp https://docs.opencv.org/5.x/tutorials/dnn/dnn_face/dnn_face.html
- Akurasi WIDER Face val (eval zoo): AP easy 0,8844 / medium 0,8656 / hard 0,7503. Rentang deteksi ~10×10 s.d. 300×300 px menurut training scheme — **risiko utama**: wajah sangat besar mengisi frame 480 bisa >300 px. Mitigasi: downscale sisi panjang input ke ~320 sebelum inferensi (wajah ≤~320, mayoritas <300), atau tetap tile. Wajib uji frame nyata Sul.

### UltraFace RFB-320 / slim-320

- `version-RFB-320.onnx` 1,21 MB opset 9 (varian int8 0,44 MB); slim sedikit lebih cepat, akurasi lebih rendah. Lisensi MIT. https://github.com/onnx/models/blob/HEAD/validated/vision/body_analysis/ultraface/README.md https://github.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB
- Input `[1,3,240,320]` RGB, `(pixel-127)/128`. Output `scores [1,4420,2]`, `boxes [1,4420,4]`.
- Decode: di repo asli `boxes` adalah offset SSD mentah — decode prior-box (stride 8/16/32/64, min_boxes 10–256, variance center 0,1 / size 0,2) + threshold + NMS, semua hand-roll. Sebagian distribusi ONNX sudah decode di graph; cek graph file yang dipakai sebelum menulis decoder. https://github.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB/blob/master/caffe/ultra_face_opencvdnn_inference.py
- WIDER val single-scale 320×240: RFB easy 0,787 / medium 0,698 / hard 0,438; slim 0,77/0,671/0,395 — jelas di bawah YuNet. Input tetap 320×240 memaksa squash/letterbox tile persegi; anchor maks ~256 px, wajah sangat besar juga meragukan. Tidak direkomendasikan.

### BlazeFace short-range konversi ONNX — fallback paritas

- Model asli Google, Apache-2.0, 229.746 byte. https://storage.googleapis.com/mediapipe-assets/MediaPipe%20BlazeFace%20Model%20Card%20%28Short%20Range%29.pdf
- Input `[1,128,128,3]` NHWC RGB `(v-127.5)/127.5`; output `regressors [1,896,16]`, `classificators [1,896,1]` logit skor.
- Anchor 16×16×2 + 8×8×6 = 896 (stride MediaPipe `[8,16,16,16]`, skala 0,1484375–0,75, `fixed_anchor_size=true`). Decode `cx=ax+raw_x/128` dst., sigmoid skor, NMS — semua hand-roll tapi kecil dan deterministik. MediaPipe memakai weighted NMS IoU 0,3; verifikasi detail sebelum klaim persis.
- Dirancang wajah dekat: ≥20% sisi gambar, <2 m, roll/pitch ±45°, yaw ±90° — paling cocok dengan tile/ROI kode lama; tiling, threshold 0,5, smoothing tidak berubah.
- Tidak ada ONNX resmi Google. Konversi pihak ketiga ada tapi provenance binary asing. Jalur bersih: konversi sendiri sekali dari `.tflite` resmi via tf2onnx, pin SHA-256 hasil konversi, uji paritas output vs MediaPipe pada frame contoh, simpan script konversi di repo. Risiko: op hasil konversi harus dipastikan jalan di ORT CPU.

### SCRFD — ditolak (lisensi)

- InsightFace: kode MIT, **bobot pretrained non-commercial research only**, termasuk auto-download. Akurasi bagus tapi tidak layak distribusi portable Sul tanpa lisensi komersial. https://github.com/deepinsight/insightface https://github.com/deepinsight/insightface/blob/HEAD/python-package/docs/model_zoo.md

## 3. Segmenter

- `quality` sekarang `u2netp.onnx`: 4.574.861 byte, SHA-256 `309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8`, dari https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx — bobot U²-Net Apache-2.0 (https://github.com/xuebinqin/U-2-Net), didistribusikan rembg (MIT), jangan tertukar. Input `input.1 [1,3,320,320]`, 7 output `[1,1,320,320]`, pakai output pertama.
- `u2netp` untuk kedua mode: **tidak cukup**. Menghapus perbedaan fast/quality, salient-object umum bukan khusus orang (bisa mengikutkan objek menonjol / menjatuhkan bagian orang), input 320 lebih berat dari model fast khusus orang, padahal `cutout()` jalan 30 fps CPU. Mode fast khusus orang tetap bernilai.
- Selfie segmenter asli: Apache-2.0, 249.537 byte, input 256×256×3 RGB 0..1, output mask 256×256×1 0..1, khusus 1 orang prominen, tepi jari/rambut tidak pixel-perfect. https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_segmenter/float16/1/selfie_segmenter.tflite https://ai.google.dev/edge/mediapipe/solutions/vision/image_segmenter
- Konversi selfie ke ONNX sendiri tidak mekanis: tf2onnx menyisakan `HardSwish` + custom `TFL_Convolution2DTransposeBias` yang harus diperbaiki di graph; ada preseden terdokumentasi. Butuh uji paritas mask vs MediaPipe. https://github.com/getopenscreen/openscreen/blob/HEAD/public/mediapipe/selfie_segmentation/README.md
- **PP-HumanSeg (OpenCV Zoo) — rekomendasi fast**: `human_segmentation_pphumanseg_2023mar.onnx`, ~6,2 MB, Apache-2.0. Input `x [1,3,192,192]` RGB `(v/255-0.5)/0.5`, output `[1,2,192,192]` probabilitas, channel 1 = orang. Akurasi 0,9656 / mIoU 0,9164 (eval zoo). Arsitektur HRNet18-small (PP-HumanSegV1-Mobile), 584M FLOPs @192×192. URL pin pola `https://github.com/opencv/opencv_zoo/raw/<commit>/models/human_segmentation_pphumanseg/human_segmentation_pphumanseg_2023mar.onnx` (Git LFS, sama seperti YuNet). https://huggingface.co/opencv/human_segmentation_pphumanseg https://raw.githubusercontent.com/PaddlePaddle/PaddleSeg/develop/contrib/PP-HumanSeg/README.md
  - Catatan: input 192 lebih kasar dari selfie 256; squash aspek sama seperti perilaku lama. Kecepatan CPU 30 fps perlu diukur, bukan diasumsikan.
- MODNet: Apache-2.0, portrait matting tepi bagus, tapi fp32 25.888.640 byte, input dinamis kelipatan 32 RGB [-1,1] → matte `[1,1,H,W]`, ~31 GFLOPs @512×512 — terlalu berat untuk fast 30 fps CPU. Hanya masuk akal sebagai quality baru, bukan pengganti fast. https://github.com/ZHKKKe/MODNet https://github.com/openvinotoolkit/open_model_zoo/blob/master/models/public/modnet-photographic-portrait-matting/README.md
- `u2net_human_seg` ~176 MB dan `silueta` ~43 MB: bukan lightweight, abaikan.

## 4. Preprocessing tanpa OpenCV

- Crate `image` cukup: `RgbImage::from_raw` dari buffer ffmpeg, `imageops::resize` `FilterType::Triangle` (filter linear ≈ bilinear PIL yang dipakai sekarang), crop ROI/tile. Lisensi MIT OR Apache-2.0. https://docs.rs/image/latest/image/imageops/enum.FilterType.html
- `image` tidak menyediakan tensor packing/NCHW/normalisasi/NMS — loop manual kecil per model. Titik rawan bug senyap: urutan channel (YuNet **BGR** 0..255; PP-HumanSeg RGB [-1,1]; u2netp RGB ImageNet; BlazeFace NHWC [-1,1]). Sarankan test vektor kecil per model.
- Bahkan `image` bisa tidak perlu untuk input tetap: tambahkan `scale=` di filter ffmpeg ke ukuran model; mask balik pakai bilinear f32 hand-roll (~30 baris) agar tidak kuantisasi ke u8 di tengah. Tile/ROI dari frame 480 tetap butuh resize crop — di situ `image` atau bilinear manual.
- Resize `image` lambat di debug; release cukup untuk 480p/720p 30 fps. Ukur sebelum menambah `fast_image_resize`. https://docs.rs/crate/image/0.24.9

## 5. Rekomendasi konkret

1. **Face: YuNet `face_detection_yunet_2026may.onnx`** (229.738 byte, MIT, ONNX resmi OpenCV Zoo, input dinamis). Alasan: akurasi WIDER jauh di atas UltraFace, sekecil BlazeFace, tanpa risiko provenance konversi, input dinamis bisa menghapus tiling (satu inferensi/frame/ROI). Cara pakai: downscale sisi panjang ke ~320, pad kelipatan 32, BGR 0..255, decode + NMS hand-roll dari `face_detect.cpp`, titik awal uji score 0,7 / NMS IoU 0,3 lalu tuning. Smoothing/keyframe/`track_box` scoring lama dipertahankan.
   - Risiko: wajah >300 px di skala input (mitigasi downscale 320), threshold tidak sebanding BlazeFace 0,5, perilaku tracking/layout berubah, catatan lisensi dataset WIDER FACE.
   - Fallback bila validasi frame nyata gagal: BlazeFace ONNX hasil konversi sendiri dari `.tflite` resmi (paritas maksimum, tiling/threshold lama utuh).
2. **Segmenter: `quality` tetap `u2netp.onnx` persis seperti sekarang; `fast` = PP-HumanSeg `human_segmentation_pphumanseg_2023mar.onnx`** (~6,2 MB, Apache-2.0, khusus orang, 192×192). Alasan: mempertahankan beda fast/quality, ONNX resmi tanpa kerja konversi graph, komputasi ringan (584M FLOPs).
   - Risiko: mask 192 lebih kasar dari selfie 256, karakter mask beda dari MediaPipe, kecepatan 30 fps CPU belum terukur.
   - Fallback bila mask dinilai beda jauh: konversi sendiri selfie segmenter (paritas + terkecil 249.537 byte), terima biaya perbaikan graph `HardSwish`/custom op + uji paritas.
3. **`ort` link statis** via `download-binaries` + `tls-native`, pin `=2.0.0-rc.15`, CPU EP saja, tanpa DLL terpisah. `load-dynamic` hanya bila ukuran exe/update runtime jadi masalah nyata.

### Validasi wajib wave berikut

- Fixture frame nyata Sul: wajah besar dekat, portrait + landscape, multi-face (`layout_faces`), ROI `track_box`; banding box YuNet vs BlazeFace lama, sweep threshold.
- Mask PP-HumanSeg vs selfie segmenter pada frame contoh (visual + IoU), dan benchmark ms/frame CPU ketiga model (YuNet, PP-HumanSeg, u2netp) di mesin kelas target.
- CI pertama: ukur kenaikan ukuran exe dari link statis `ort`, cache `ort-sys`, pastikan build bersih tanpa `ORT_LIB_PATH`.
- Catat baseline x86-64-v3 di catatan rilis; bila ada user CPU lebih tua, perlu jalur `load-dynamic` + DLL Microsoft sebagai plan B.
