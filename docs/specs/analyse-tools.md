# Spec — Ribbon "Analyse" + Tab "Feedback" (`DRAFT v2`)

Status: **APPROVED (2026-12-24)** — tercatat di `docs/MILESTONES.md` sebagai slice **A1–A4**.

## 1. Tujuan
1. Tab Ribbon **Analyse** sebagai rumah alat inspeksi kuantitatif: **Point-to-Point** dan **Polyline/Area**, dengan pengambilan titik `f64` ke surface (klik kiri), vertex (`S`), atau segmen (`E`).
2. Tab dock **Feedback** (jendela bawah, di sebelah *Cross-Section 2D*) bergaya *console/terminal* untuk error dan hasil analisa.

## 2. Kondisi Saat Ini (baseline)
- `InteractionMode::Measure3D` + tombol di `panels/ribbon.rs` (tab Home); hasil `Measure3DResult` (`state/mod.rs`).
- Picking: CPU raycast `f64` ke BVH surface (`PickResult`), hanya ke TIN.
- `RibbonTab` baru punya `Home`; `PanelTab` (`app.rs`) punya `CrossSection`, `BatchSection`, `VolumeSr`, `ExportToHavvr`, `Diagnostics`, dll.
- Error tampil di status bar lewat `state.last_error` (±110 titik penulisan) dan `state.status_message`.
- Engine section `slice_surface_with_bvh` + `SectionPolyline` siap dipakai ulang.
- Hotkey bare yang sudah terpakai di viewport: `C`, `T`, `F`, `W`, `Shift+A`, `Esc`, serta `Enter` untuk *commit* pada mode Pick Volume/Crop Boundary (`viewport3d.rs`).

## 3. UI
### 3.1 Tab Ribbon "Analyse"
- `RibbonTab::Analyse`; tombol **Measure 3D dipindah** dari Home ke Analyse.
- Grup **Measure**: `Point-to-Point`, `Polyline / Area`, `Swap P1/P2` (P2P saja), `Clear`.
- Grup **Snap**: toggle `Surface` (default ON), `Vertex` (default OFF), `Segment` (default OFF), radius snap `px` (default 12).
- Grup **Profile**: surface acuan (default = surface yang di-hit titik pertama), ambang grade `%` (default 10).

### 3.2 Cara mengambil titik
Dua cara yang bisa dipakai bersamaan:
- **Auto (toggle)**: klik kiri mengikuti toggle snap yang aktif di ribbon.
- **Paksa (hotkey)**: `S`/`E` adalah **pengganti klik kiri** yang langsung mengambil satu titik ke vertex/segmen terdekat, apa pun status toggle.

| Input (bare, viewport ter-hover) | Perilaku |
|---|---|
| Klik kiri | Ambil titik menurut toggle aktif, prioritas **Vertex > Segmen > Surface** (yang toggle-nya ON saja) |
| `S` | Ambil titik di **vertex terdekat** dari kursor (dalam radius) |
| `E` | Ambil titik di **segmen terdekat** dari kursor (dalam radius), Z interpolasi |
| `Enter` | Selesaikan polyline (konsisten dengan `Enter` = *commit* di mode Pick Boundary) |
| `Backspace` | Hapus titik polyline terakhir |
| `Esc` | Batal pengukuran aktif / keluar mode (perilaku Esc existing) |

- **Fallback Z = 0**: jika tidak ada target yang memenuhi (tidak ada vertex/segmen dalam radius, tidak ada surface di bawah kursor, atau toggle-nya OFF), titik diambil dari perpotongan ray kursor dengan bidang **Z = 0** (RL absolut). Sumber titik dicatat `Plane Z=0` dan diberi `INFO` di Feedback. Jika ray sejajar bidang (kamera tepat horizontal), tidak ada titik + `WARN`.
- Saat hover, marker preview menunjukkan titik yang akan diambil klik kiri (sesuai toggle), plus kandidat vertex & segmen terdekat untuk `S`/`E`.
- Marker titik terkunci: lingkaran = surface, kotak = vertex, segitiga = segmen, silang = Plane Z=0.
- `Ctrl+S` (save) tetap aman karena `S` hanya dibaca tanpa modifier.

### 3.3 Mode Polyline / Area
- Ambil titik berurutan (klik kiri / `S` / `E` boleh dicampur), selesai dengan `Enter`.
- Toggle `Closed` di ribbon: bila ON, polyline ditutup otomatis dan luas dihitung.

### 3.4 Panel dock "Analyse"
`PanelTab::Analyse` berisi hasil pengukuran aktif:
1. **Hasil** (tabel; salin per baris / salin semua).
2. **Profil mini** (`egui::Painter`) sepanjang lintasan di surface acuan; rentang yang melewati ambang grade diberi warna.
3. **Tabel per segmen** (khusus polyline).
4. Tombol **Open in Cross Section** → kirim lintasan ke `SectionUiState.active_line`.
5. Tombol ekspor hasil aktif: CSV (`reports/`) & DXF (`exports/`, garis + label) via `state.resolve_export_directory`.

### 3.5 Tab dock "Feedback" (console)
- `PanelTab::Feedback`, ditempatkan di node dock yang sama dengan `CrossSection` (sebelahnya).
- Log berurutan dengan timestamp, font monospace, warna per level: `INFO`, `RESULT`, `WARN`, `ERROR`.
- Sumber entri:
  - **Error**: setiap perubahan `state.last_error` ke nilai baru otomatis dicatat (hook sekali per frame, sehingga ±110 titik penulisan tidak perlu diubah). Status bar tetap seperti sekarang.
  - **Status**: perubahan `status_message` dicatat sebagai `INFO`.
  - **Hasil analisa**: setiap pengukuran selesai ditulis sebagai blok `RESULT` teks rapi (format siap salin).
- Kontrol: filter level, `Clear`, `Copy All`, `Save Log…` (`.txt` ke `reports/`), auto-scroll ke bawah.
- Log berlaku **selama sesi** Havex: hilang saat pengguna menekan `Clear` atau saat aplikasi dibuka ulang (tidak disimpan ke `.havex/`). Ring buffer 5.000 entri sebagai pengaman memori.
- Bila ada `ERROR` baru dan tab tidak aktif, judul tab diberi penanda (mis. `Feedback ●`), tanpa memaksa pindah fokus.

## 4. Output Analisa
Semua `f64`, dihitung di `LocalFrame` yang berpusat di titik pertama (tahan UTM besar). Bearing memakai **Grid North**.

### 4.1 Point-to-Point (garis lurus)
- P1, P2, titik tengah `(E, N, Z)` + sumber snap tiap titik (jenis, layer).
- ΔE, ΔN, ΔZ.
- Jarak 2D (plan), jarak 3D (slope distance).
- Bearing P1→P2 (desimal & DMS, 0° = Grid North, searah jarum jam) + back bearing.
- Grade `%` bertanda, rasio `1:n`, sudut kemiringan `°`, label Naik/Turun.

### 4.2 Polyline / Area
- Jumlah titik, panjang total 2D & 3D, ΔZ total (awal→akhir), elevasi min/maks.
- Per segmen: ΔE/ΔN/ΔZ, jarak 2D/3D, bearing, grade `%`.
- Bila `Closed`: keliling 2D/3D, **luas plan** (shoelace di `LocalFrame`), **luas permukaan** surface acuan di dalam poligon (clip TIN ke poligon, reuse `clip.rs`), dan centroid plan.

### 4.3 Mengikuti surface acuan (berlaku untuk P2P dan Polyline)
- Panjang lintasan di permukaan (jumlah panjang 3D sampel section).
- Coverage `%` (bagian lintasan di atas TIN; gap tidak dijembatani).
- Grade maks/min + chainage-nya.
- Daftar rentang yang melebihi ambang grade (chainage awal–akhir, panjang).
- Elevasi di tiap titik pilihan untuk **setiap surface yang tampil** + ΔZ antar surface.

## 5. Aturan Snap
Klik kiri memakai prioritas **Vertex > Segmen > Surface > Plane Z=0** (hanya jenis yang toggle-nya ON; Plane Z=0 selalu jadi fallback terakhir). `S`/`E` memaksa jenis vertex/segmen, lalu fallback Plane Z=0. Dalam satu jenis, pilih kandidat terdekat ke kursor di layar.

| Target | Sumber | Titik hasil |
|---|---|---|
| Surface | raycast BVH existing | titik hit di TIN |
| Plane Z=0 | perpotongan ray kursor dengan bidang Z = 0 | `(E, N, 0.0)` |
| Vertex | vertex CAD (`raw_data` points/strings, `BoundaryFeature`) + 3 vertex segitiga di bawah kursor | koordinat vertex persis |
| Segmen | segmen string CAD + 3 edge segitiga di bawah kursor | titik terdekat ke ray pada segmen, Z interpolasi linear |

- Radius dalam **pixel layar**, dikonversi ke jarak dunia pada kedalaman kandidat.
- Hanya layer yang `is_displayed()` yang ikut snap; layer Cold **tidak** di-hydrate demi snap.
- Entitas CAD tanpa Z memakai `elevation_z` layer.
- Indeks spasial: grid XY per layer, dibangun *lazy* saat snap pertama dan di-invalidate saat layer berubah/di-evict.
- Query hover dibatasi agar tidak menurunkan FPS (target < 2 ms per frame; hanya dijalankan saat kursor bergerak).

## 6. Pembagian Kerja (slice)
| Slice | Crate | Isi |
|---|---|---|
| **A1** | `havex-geom` (`measure.rs`, `snap.rs`) | Metrik P2P (bearing, DMS, rasio, dll.), metrik polyline (panjang, luas plan, centroid), luas permukaan TIN dalam poligon, `SnapIndex` grid + query ray→vertex/segmen `f64`, perpotongan ray–bidang Z=0, metrik profil surface (panjang 3D, coverage, grade min/max, rentang lewat ambang). |
| **A2** | `havex-app` | Tab Feedback (log + hook `last_error`/`status_message`), `RibbonTab::Analyse`, pindah Measure 3D, toggle snap + klik kiri auto-snap, hotkey paksa `S`/`E`, fallback Plane Z=0, marker preview & terkunci. |
| **A3** | `havex-app` | Panel Analyse (hasil P2P & polyline, tabel segmen, profil mini, Open in Cross Section), blok `RESULT` ke Feedback. |
| **A4** | `havex-app` (+ `havex-io` bila perlu writer DXF) | Ekspor CSV/DXF hasil aktif, `Save Log…`. |

## 7. Pengujian (wajib per AGENTS.md §6)
- P2P analitik di UTM `(500000, 9800000)`: bearing 0/90/180/270°, 45° (DMS `45°00'00"`), grade 100% = 45°, vertikal (grade `None`), titik identik.
- Polyline: persegi 100×100 m di UTM → luas 10.000 m², keliling 400 m; poligon cekung; urutan CW/CCW memberi luas positif sama; titik duplikat/berurutan dibuang; < 3 titik → tanpa luas.
- Luas permukaan: bidang miring sudut θ → luas = luas plan / cos θ.
- Surface profil: bidang miring → panjang permukaan = jarak 3D lurus; gap TIN → coverage < 100%; ramp dua kemiringan → rentang lewat ambang tepat.
- Snap: vertex di dalam/luar radius, kandidat terdekat menang, prioritas toggle Vertex > Segmen > Surface > Plane Z=0, perpotongan ray–bidang Z=0 di UTM besar, Z interpolasi segmen, layer tersembunyi diabaikan, presisi UTM `< 1 mm`.
- App: tombol pindah ke tab Analyse, toggle Vertex/Segment ON membuat klik kiri auto-snap dengan prioritas benar, `S`/`E` memaksa vertex/segmen apa pun status toggle, fallback Plane Z=0 saat tidak ada target (dan tanpa titik saat ray sejajar), `Enter` menyelesaikan polyline, `last_error` baru tercatat sekali di Feedback (tidak duplikat tiap frame), ring buffer terpotong di 5.000, ekspor CSV/DXF sintetik.

## 8. Di Luar Scope
- Snap intersection, midpoint, perpendicular.
- Persistensi log Feedback ke `.havex/`.
- Koreksi bearing ke Magnetic/True North.
