# Survei UI DaVinci Resolve 21.1.1 dan gap terhadap DSD Umbra

Tanggal: 2026-12-12. Cabang: `m2-finish` (kode M2 di f9b3487).
Metode: observasi clean-room (R-19) pada `D:\BlackMagicDesign` lewat UI saja, di proyek uji
"Umbra Survey" dengan 13 klip dari `target/test-media`. Tidak ada proyek milik pengguna yang dibuka
atau diubah; Preferences dan Project Settings hanya dilihat lalu di-Cancel.

Screenshot (1920x1032, PNG) ada di `docs/reference/_external/resolve21-survey/` (gitignored, tidak
pernah di-commit: UI_TOKENS 8.2, R-12). Nama berkas disebut di setiap bagian. Tangkapan Umbra
pembanding ada di `docs/reference/_external/ui-par/umbra_*.png`.

Isi laporan ini adalah deskripsi dengan kata-kata sendiri; daftar string UI Resolve tidak disalin
secara utuh (UI_TOKENS 8.2).

## 1. Ringkasan

| Hal | Resolve 21.1.1 | Umbra sekarang (M2) | Status |
|---|---|---|---|
| Layar saat boot | Project Manager (grid proyek) | Langsung ke halaman Edit, proyek "Untitled" | **Gap besar** |
| Jumlah halaman | 8: Media, Photo, Cut, Edit, Fusion, Color, Fairlight, Deliver | 6: Media, Edit, Stage, Color, Audio, Deliver | Diputuskan: semua dibuat (ADR-0009), jadi 9 halaman |
| Isi panel | Semua panel berfungsi | Panel hanya kerangka dengan label "Ready" | Sesuai jadwal: isi datang di M3 sampai M7 |
| Menu bar | 14 menu, ratusan perintah | 12 menu, sebagian besar belum terhubung ke perintah | Gap |
| Preferences, Project Settings, Keyboard Customization | Lengkap | Belum ada dialog | Gap |
| Kesan visual | Padat, ikon di setiap toolbar, thumbnail, warna klip | Luas dan kosong, tanpa toolbar, teks placeholder | Penyebab utama "UI jelek" |

Kesimpulan: kerangka dok dan page switcher Umbra sudah ada (M1-10), tetapi yang dilihat pengguna
saat ini adalah kerangka tanpa isi. Tiga hal paling terlihat: (1) tidak ada Project Manager saat boot,
(2) panel kosong tanpa toolbar, (3) dua halaman (Photo, Cut) tidak ada.

## 2. Project Manager (layar pertama saat boot)

Screenshot: `00_project_manager.png` sampai `06_project_manager_create_dialog.png`,
`a1_prefs_user_ui.png`.

Perilaku yang diamati:

- Saat aplikasi dibuka, Resolve menampilkan Project Manager, bukan halaman kerja. Ada opsi di
  Preferences > User > UI Settings untuk membuka ulang proyek terakhir saat start; defaultnya mati,
  jadi Project Manager adalah layar boot standar.
- Project Manager juga bisa dibuka kapan saja dari tombol rumah di kanan bawah atau Shift+1.
- Tiga tab di atas: penyimpanan lokal, jaringan (server database bersama), dan cloud (layar login
  akun cloud vendor).
- Panel kiri yang bisa disembunyikan: daftar Project Library (database). Tombol tambah library di
  bawahnya.
- Area utama: grid thumbnail proyek (proyek aktif diberi tanda dan nama berwarna), atau tampilan
  daftar dengan kolom nama, tanggal ubah, jumlah timeline, resolusi, frame rate, tanggal dibuat,
  catatan (`04_project_manager_list.png`).
- Toolbar: folder baru, tampilan grid atau daftar, slider ukuran thumbnail, urutkan, panel info,
  cari.
- Klik kanan di area kosong: proyek baru, folder baru, impor, restore arsip, refresh, dan beberapa
  opsi manajemen (`02_...`).
- Klik kanan pada proyek: buka, buka read-only, tutup, ganti nama, simpan, simpan sebagai, ekspor
  (dengan atau tanpa still dan LUT), arsip, salin, Project Settings, perbarui thumbnail (`03_...`).
- Tombol bawah: Export, Import di kiri; New Project dan Close/Open di kanan.
- Dialog proyek baru: nama proyek dan lokasi media, tombol Create (`06_...`).
- Double-click proyek membuka proyek dan menutup Project Manager.

Gap di Umbra: tidak ada sama sekali. Tidak ada task di TASKS.md, dan UI-M7 hanya menyebut bahwa
project manager memakai layout sendiri. Model data proyek (`.umbra`) dan penyimpanan sudah ada,
tetapi tidak ada library proyek, daftar proyek terbaru, thumbnail, atau dialog.

Usulan Umbra (UI-M7: fungsi seperti Resolve, tampilan sendiri): jendela "Projects" saat boot, tab
Local dan Network (Cloud dicatat sebagai licence-gated atau di luar cakupan), library berbasis
folder plus indeks SQLite, grid dan daftar, menu konteks dengan fungsi yang sama, impor dan ekspor
arsip proyek, opsi "buka ulang proyek terakhir" di Preferences.

## 3. Halaman per halaman

### 3.1 Media (Shift+2)

Screenshot: `10_media_page_empty.png`, `11_media_storage_context.png`, `12_media_page_with_clips.png`,
`13_media_pool_clip_context.png`.

- Kiri atas: Media Storage, pohon drive dan folder; di sebelahnya browser berkas (grid atau daftar
  dengan kolom timecode, start, end, frame). Klik kanan: tambah ke Media Pool, tambah dengan offset,
  sebagai klip referensi offline, ekstrak audio, tambah sebagai matte, buka lokasi, hapus.
- Tengah atas: viewer sumber dengan scrubber, kontrol transport, zoom, timecode.
- Kanan atas: meter audio 16 kanal dan tab waveform.
- Bawah: Media Pool dengan Bins dan Smart Bins di kiri, grid thumbnail di tengah, panel Metadata
  di kanan (detail klip, codec, fps, resolusi, kanal audio).
- Toolbar atas: Media Storage, Clone Tool, dan di kanan Audio, Metadata, Inspector, Capture.
- Klik kanan klip di Media Pool: buat timeline dari klip, multicam, operasi klip, duplikat, warna
  klip, flag, tag, LUT, proxy, optimized media, sinkron audio, input sizing, alpha, atribut klip,
  tampilkan di Media Storage.
- Dialog timeline baru: tab General, Format, Monitor, Output, Color jika "use project settings"
  dimatikan (`14_...`, `15_...`).

Umbra: halaman ada, panel kosong. Import dan probe media sudah berfungsi di backend (M2), tetapi
belum ada UI Media Storage, thumbnail, metadata, atau menu konteks.

### 3.2 Photo (baru di Resolve 21)

Screenshot: `20_photo_page.png`.

- Halaman untuk foto diam: Media Pool kiri, viewer besar di tengah, Inspector kanan dengan tab
  untuk edit, foto, efek, dan metadata; strip "album" di bawah; toolbar Quick Export.
- Umbra: **tidak ada**. Tidak disebut di UI-P1, EMAD, atau TASKS. Perlu keputusan scope.

### 3.3 Cut (Shift+3)

Screenshot: `30_cut_page.png`, `31_cut_page_effects_inspector.png`.

- Media Pool berukuran besar di kiri atas, satu viewer di kanan, di bawahnya dua timeline: timeline
  ringkas seluruh program (atas) dan timeline detail di sekitar playhead (bawah).
- Toolbar: Sync Bin, Transitions, Titles, Effects, Keyframes; kanan: Quick Export, Full Screen,
  Mixer, Inspector. Inspector berisi Transform, Cropping, Dynamic Zoom, Composite, Speed, Stabilisasi,
  koreksi lensa, retime, dan upscale.
- Umbra: **sengaja tidak dibuat** (EMAD baris 78, UI-P1). Jika ingin "semua halaman ada", keputusan
  ini harus diubah lewat ADR.

### 3.4 Edit (Shift+4)

Screenshot: `40_edit_page.png`, `41_edit_page_panels.png`.

- Media Pool kiri atas (Bins, Smart Bins), viewer sumber dan viewer timeline berdampingan, Inspector
  kanan (Video, Audio, Effects, Transition, Image, File).
- Effects Library di kiri bawah: Toolbox (transisi video dan audio, judul, generator, efek), efek
  bawaan, OpenFX, Favorit.
- Toolbar timeline: mode pilih, trim, blade, dynamic trim, snapping, linked selection, flag, marker,
  zoom, volume. Header track dengan lock, auto-select, solo, mute.
- Mixer dan Meters di kanan bawah.
- Umbra: susunan dok sudah mirip (Media Pool, Source Viewer, Timeline Viewer, Inspector, Timeline,
  Meters), tetapi **semua panel kosong**, tidak ada toolbar timeline, tidak ada Effects Library. Isi
  datang di M3.

### 3.5 Fusion (Shift+5)

Screenshot: `50_fusion_page.png`.

- Viewer di tengah (bisa dua viewer), ruler waktu dan transport di bawahnya, toolbar alat node
  (background, paint, text, merge, transform, mask, partikel, 3D), editor node di bawah, Inspector
  kanan (Tools dan Modifiers). Panel Spline dan Keyframes bisa dibuka.
- Umbra: digantikan halaman **Stage** (UI-P1, nama di UI_TOKENS 8.3). Stage adalah halaman 3D
  milik Umbra, bukan compositor node seperti ini. Jika "Fusion" juga harus ada, perlu keputusan:
  Stage menggantikan, atau Stage ditambah sebagai halaman terpisah dan compositor node dibuat.

### 3.6 Color (Shift+6)

Screenshot: `60_color_page.png`, `61_color_lightbox.png`.

- Atas: Gallery (still), LUTs, Media Pool, Clips; viewer tengah; editor node di kanan atas.
- Strip thumbnail klip dan mini timeline di tengah.
- Bawah: palet kiri (Color Wheels dengan Lift, Gamma, Gain, Offset dan parameter seperti Temp,
  Tint, Contrast, Pivot), Curves di tengah, kanan Scopes (Parade).
- Lightbox: grid semua klip timeline.
- Umbra: halaman ada, kosong. Mesin warna dijadwalkan di M4.

### 3.7 Fairlight (Shift+7)

Screenshot: `70_fairlight_page.png`.

- Atas: meter semua track, Control Room, Loudness (standar broadcast), viewer kecil.
- Tengah: timeline audio dengan toolbar edit audio.
- Kanan: Mixer dengan strip per track (input, efek, dinamika, EQ, bus, pan, fader).
- Toolbar: Media Pool, Effects, Index, Groups, Sound Library, ADR; kanan Mixer, Meters, Metadata,
  Inspector.
- Umbra: halaman "Audio", kosong. Mesin audio dijadwalkan di M6.

### 3.8 Deliver (Shift+8)

Screenshot: `80_deliver_page.png`, `81_deliver_presets.png`.

- Kiri: Render Settings dengan preset (master, platform video, format pertukaran NLE, audio saja),
  nama dan lokasi berkas, render satu klip atau per klip, tab Video, Audio, File, dan pengaturan
  format, codec, encoder, resolusi, frame rate, kualitas.
- Tengah: viewer dan timeline dengan rentang render; kanan: Render Queue.
- Umbra: halaman ada, kosong. Encode dan gating kapabilitas sudah ada di backend (M2-11).

## 4. Menu bar

Screenshot: `90_menu_file.png` sampai `9c_menu_help.png`.

Resolve punya menu aplikasi (About, Keyboard Customization, Check for Updates, Preferences, Quit)
plus File, Edit, Trim, Timeline, Clip, Mark, View, Playback, Fusion, Color, Fairlight, Workspace,
Help. Fungsi per menu, ringkas:

| Menu | Kelompok fungsi |
|---|---|
| File | proyek baru, buka terbaru, bin dan timeline baru, simpan, impor dan ekspor (media, proyek, timeline, metadata), Project Manager, Project Settings, catatan proyek, Media Management, relink |
| Edit | undo, redo, potong, salin, tempel atribut, hapus ripple, pilih semua, pilih maju dan mundur, mode insert, overwrite, replace, fit to fill, place on top, append |
| Trim | mode trim, dynamic trim, nudge, slip, slide, roll, extend edit |
| Timeline | track, snapping, linked selection, selection follows playhead, auto-select, generate thumbnail, kompon klip, pengaturan timeline |
| Clip | enable, link, compound, nested, retime, speed, warna klip, conform, audio |
| Mark | In, Out, clear, marker, flag, pilih klip di antara marker |
| View | viewer mode, cinema mode, safe area, overlay, scopes, tampilan timeline |
| Playback | play, stop, JKL, loop, proxy, render cache, pilih viewer, pemutaran ke monitor luar |
| Fusion, Color, Fairlight | perintah khusus halaman |
| Workspace | layout panel, dual screen, reset UI, workspace preset, pilihan halaman |
| Help | manual, info, laporan |

Umbra memiliki 12 menu (tanpa menu aplikasi, Fusion menjadi Stage, Fairlight menjadi Audio), tetapi
belum ada katalog perintah lengkap yang terhubung ke menu.

## 5. Preferences, Project Settings, Keyboard Customization

Screenshot: `a0_prefs_system_memory_gpu.png`, `a1_prefs_user_ui.png`,
`a2_project_settings_master.png`, `a3_project_settings_color_mgmt.png`,
`a4_keyboard_customization.png`.

- Preferences tab System: Memory and GPU (batas RAM, cache, mode dan pilihan GPU), Media Storage,
  Decode Options, Video and Audio I/O, plugin video dan audio, Control Panels, General, akun,
  Advanced.
- Preferences tab User: UI Settings (bahasa, buka ulang proyek terakhir, skala UI, dll.), Language
  and Spelling, Project Save and Load (autosave), Cache Management, Editing, Color, Fairlight,
  Playback, Control Panels, Metadata.
- Project Settings: Master Settings (format timeline, resolusi, frame rate, monitoring), Image
  Scaling, Color Management (color science, color space timeline dan output, LUT), General Options,
  Camera Raw, Capture and Playback, Subtitles, Fusion, Fairlight, Path Mapping.
- Keyboard Customization: gambar keyboard interaktif, preset keymap, daftar perintah per panel dan
  pencarian.

Umbra: tidak ada dialog-dialog ini. Pengaturan proyek ada di model data, keymap preset sudah
direncanakan (UI-P1), tetapi UI-nya belum ada.

## 6. Mengapa UI Umbra terasa jelek sekarang

Berdasarkan `umbra_edit.png` dibanding `40_edit_page.png`:

1. Panel berisi teks placeholder ("Media Pool - Ready") tanpa konten; Resolve selalu menampilkan
   sesuatu yang berguna bahkan saat kosong (pesan petunjuk, kolom, kontrol).
2. Tidak ada toolbar di panel dan timeline; Resolve punya baris ikon di setiap panel.
3. Header panel tinggi dan banyak ruang kosong; kepadatan informasi jauh di bawah UI-P6.
4. Tidak ada thumbnail, waveform, meter, atau warna klip.
5. Tidak ada Project Manager, jadi pengguna langsung masuk ke layar kosong.

Ini sesuai jadwal milestone (isi panel datang di M3 sampai M7), tetapi pengalaman pertama pengguna
menjadi buruk. Usulan: tambahkan task UI awal di M3 (lihat bagian 7) sebelum fitur edit dalam.

## 7. Keputusan dan task

Licensor memutuskan pada 2026-12-12: **semua** halaman Resolve dibuat. Keputusan dicatat di
[ADR-0009](../adr/0009-full-resolve-page-set.md); urutan halaman dan shortcut ada di EMAD 1.2,
nama UI di UI_TOKENS 8.3 (Fusion menjadi **Composite**, Stage tetap halaman Umbra sendiri setelah
Composite). Task baru ada di `TASKS.md`: M3-00a sampai M3-00d, M3-16 (Cut), M3-17 (Photo), M6-10 dan
M6-11 (Composite). Gap yang masih terbuka tercatat di `docs/STATUS.md` (Deviations).

## 8. Tangkapan detail (monitor kedua, 2560x1504)

Berkas ada di `docs/reference/_external/resolve21-detail/` (gitignored). Semua deskripsi di bawah
ditulis dengan kata-kata sendiri sebagai bahan task di atas; ini bukan salinan string UI.

### 8.1 Media (`b01` sampai `b09`)

* Layout bawaan: Media Storage kiri atas, viewer tengah, Metadata dan Inspector kanan, Media Pool
  bawah, audio meter (`b01`).
* Metadata: panel berganti sesuai klip terpilih, dengan grup metadata yang bisa dipilih dari menu
  (`b02`, `b03`).
* Media Pool: tampilan thumbnail dan daftar; kolom daftar bisa diatur dari menu kustom (`b04`,
  `b05`).
* Viewer punya menu opsi (zoom, guide, tampilan audio) (`b06`). Inspector punya tab per jenis klip,
  termasuk tab File (`b07`, `b08`). Menu klik kanan bin berisi operasi bin dan smart bin (`b09`).

### 8.2 Photo (`c01` sampai `c11`) -> M3-17

* Kiri: album dan filter; tengah: grid foto atau satu foto besar; bawah: strip album (`c01`).
* Pool punya pustaka efek dan menu klik kanan sendiri (`c02`, `c03`).
* Inspector empat tab: Raw, Photo, Effects, File. Tab Photo berisi histogram, transform sumber,
  crop (dengan overlay di viewer), lalu kelompok penyesuaian: suhu warna dan tint, lift/gamma/gain,
  kontras dan pivot, detail midtone, bayangan dan sorotan, saturasi dan hue (`c04` sampai `c07`,
  `c10`).
* Tab File: rating, tag, kata kunci, label warna, flag (`c08`, `c09`).
* Quick Export: dialog preset ekspor cepat (`c11`).

### 8.3 Cut (`d01` sampai `d09`) -> M3-16

* Inspector dan Media Pool bisa dibuka dari toolbar atas (`d01`, `d02`).
* Mode insert: video dan audio, video saja, audio saja (`d03`).
* Pustaka Transitions, Titles, Effects dengan pratinjau (`d04` sampai `d06`).
* Sync Bin menampilkan grid multikamera sampai sembilan sudut (`d07`); multiview layar penuh
  (`d08`). Menu klik kanan klip di timeline (`d09`).

### 8.4 Edit (`e01` sampai `e23`)

* Toolbar panel, mode alat Selection/Trim/Blade (`e01`, `e02`), opsi tampilan timeline (`e03`),
  menu klik kanan klip (`e04`).
* Effects: Titles, Generators, Effects, lalu 15 kategori filter bawaan (blur, warna, emulasi film,
  generate, key, cahaya, OCIO, refine, revival, sharpen, stylize, temporal, tekstur, transform,
  warp) (`e05` sampai `e20`). Nama efek Umbra mengikuti UI_TOKENS 8.3.
* Inspector Audio: volume, pan, leveler dialog, pitch, EQ (`e21`, `e22`).
* Inspector Video lanjutan: stabilisasi, koreksi lensa, retime dan scaling (proses retime, estimasi
  gerak, mode scaling, filter resize), dan upscale detail (`e23`).

### 8.5 Fusion -> Composite (`f01` sampai `f20`) -> M6-10, M6-11

* Layout: dua viewer, toolbar alat cepat, node editor bawah, Inspector kanan dengan tab Tools dan
  Modifiers (`f01`).
* Klik kanan node editor: tambah alat, skala, opsi, susun alat, cari, edit macro, opsi thumbnail
  (`f02`).
* Kategori alat (`f03`): 3D, blur, warna, composite, deep image/pixel, efek, film, filter, flow,
  generator, I/O, layer, LUT, mask, matte, metadata, optical flow, paint, partikel, posisi, tracking,
  transform, stereo, VR, warp, plus efek bawaan Resolve. Isi beberapa kategori: `f04` (3D), `f05`
  (blur), `f06` (warna), `f07` (composite), `f08` (efek), `f09` (filter), `f10` (generator), `f11`
  (mask), `f12` (matte), `f13` (paint), `f14` (partikel), `f15` (tracking), `f16` (transform),
  `f17` (warp). Umbra membuat set node sendiri dengan nama Umbra (ADR-0009 butir 2).
* Effects library dengan Tools/Templates/LUTs, editor Spline dan Keyframes (`f18` sampai `f20`).

### 8.6 Color (`g01` sampai `g27`)

* Toolbar palet bawah kiri: Camera Raw, Color Match, Primaries (roda, bar, log), HDR, RGB Mixer,
  Motion Effects, Curves (custom, hue vs hue, hue vs sat, lum vs sat, dan lainnya), Color Warper,
  Qualifier, Window, Tracker, Magic Mask (nama Umbra: Subject Mask), Blur, Key, Sizing, 3D
  (`g02` sampai `g20`).
* Scope: parade, waveform, vectorscope, histogram, CIE chromaticity (`g21` sampai `g23`).
* Node editor: menu klik kanan ruang kosong (reset, tambah node: corrector, parallel, layer, key
  mixer, splitter, combiner) dan menu klik kanan node (label, warna, kunci, LUT, color space, gamma,
  channel, matte, mode composite) (`g24`, `g25`).
* LUT browser, Gallery, menu klik kanan viewer (grab still, apply grade, wipe) (`g26`, `g27`).

### 8.7 Fairlight -> Audio (`h10` sampai `h15`)

* Layout: meter kanal di atas, Control Room dan Loudness meter, timeline track, Mixer kanan
  (`h10`).
* Pustaka efek audio dengan daftar panjang efek bawaan dan VST (`h11`, `h12`).
* Index (Tracks/Markers/Edit Index), Sound Library (perlu unduhan terpisah), panel ADR dengan
  List/Record/Setup (`h13`, `h14`).
* Menu klik kanan timeline: operasi klip, AI tools, elastic wave, ekspor audio, zoom waveform
  (`h15`).

### 8.8 Deliver (`h01` sampai `h04`)

* Render settings dengan tab Video, Audio, File; opsi video lanjutan (`h01` sampai `h04`).
  Antrian render dan preset ada di tangkapan `80`/`81` folder survei pertama.
