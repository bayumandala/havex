# Spesifikasi Teknis: Plan Review (Cut/Fill) & Export Bundle Havvr (`rc-viewer/2`)

**Status:** Draft untuk Review (Pre-Implementation)  
**Target Rilis:** Havex v0.2 (menindaklanjuti `DEC-009` pada `docs/PROGRESS.md`)  
**Tujuan:** Menggantikan `havvr-desktop-havlabs` secara bertahap langsung di dalam Havex — dimulai dari **Review Penggalian (Cut-Only)** dan **Review Penimbunan (Fill-Only)** — dengan akurasi **Exact TIN-to-TIN `f64`**, kartografi **100% pure Rust**, dan kompatibilitas penuh terhadap **Havvr Android Viewer (`rc-viewer/2`)**. *(Mode Blasting QA/QC dijadwalkan pada fase lanjutan terpisah.)*

---

## 1. Keputusan Desain yang Sudah Dikunci

| # | Aspek | Keputusan |
|---|---|---|
| 1 | **Ruang Lingkup Awal** | Mode **Review Penggalian (Cut-Only)** dan **Review Penimbunan (Fill-Only)**. Blasting QA/QC menyusul setelah Cut/Fill stabil. |
| 2 | **Metodologi Hitung (Opsi B — Hybrid)** | Seluruh angka KPI laporan (`review_summary.json`, `review_summary.md`, `block_summary.csv`) dihitung secara **Exact TIN-to-TIN `f64`**. Grid pada `viewer_payload.json` di-sample dari TIN menggunakan **auto-spacing adaptif** sehalus mungkin dengan batas keras ukuran ZIP **≤ 10 MB**. |
| 3 | **Kartografi 100% Pure Rust** | `rainbow_contour_map.png` (peta presentasi) dan `raster.png_base64` (base layer borderless Android) dirender di CPU dengan pure Rust (`tiny-skia` + `fontdue`/`ab_glyph` + `png`), dibuat semirip mungkin (~95–99% visual parity) dengan output `matplotlib` milik `havvr-desktop-havlabs`, tanpa Python/runtime eksternal. |
| 4 | **Lampiran Layer Tambahan** | Mendukung lampiran banyak **layer vektor 2D** (polyline & polygon dari `Layer Tree` Havex, mis. batas LOM, jalan, crest/toe, drainase) ke `overlays.custom` di `viewer_payload.json` dan ke `rainbow_contour_map.png`. *(Surface 3D tambahan belum masuk scope ini agar 100% kompatibel dengan Havvr Android saat ini.)* |
| 5 | **Kalibrasi GPS (`geo_ref`)** | Tetap didukung penuh: mode **Translasi Langsung `(dx, dy)`** dan **Fit Titik Kontrol Benchmark** (UTM WGS84, default `50S` / `EPSG:32750`). Preset disimpan lokal di `%LOCALAPPDATA%\Havex\gps_presets.json` (bukan di `project.json`). Opt-in saat export (default nonaktif; bila aktif nama file otomatis berakhiran `_gps.zip`). |
| 6 | **Integrasi UI** | Terintegrasi langsung ke alur kerja Havex: **tab ke-4 `Plan Review`** di panel `Volume / SR` (`volume_panel.rs`) dan bagian **`GPS Calibration (Havvr)`** di `Project Settings` (`project_settings.rs`). Output diarahkan ke folder `exports/` proyek via `resolve_export_directory`. |

---

## 2. Arsitektur Lintas-Crate & Dependensi Baru

### 2.1 Peta Modul

```text
havex-geom
  ├── plan_review.rs         # Exact 3-surface TIN-to-TIN (Cut-Only & Fill-Only),
  │                          #   class bins ΔZ, hotspots, per-block, adaptive grid sampler
  └── geo_utm.rs             # WGS84 lat/lon → UTM Transverse Mercator (f64) & benchmark fit

havex-domain
  ├── plan_review.rs         # PlanReviewMode, PlanReviewConfig, PlanReviewReport,
  │                          #   PlanReviewBlockReport, HotspotItem, DzClassBin, OverlaySpec
  └── gps_calibration.rs     # GeoRefCalibration, GpsPresetStore model

havex-io
  ├── havvr_payload.rs       # Encoder q16-zlib-base64, mask-zlib, tin-u16-zlib-v1,
  │                          #   adaptive ZIP size budgeter (≤ 10 MB), rc-viewer/2 builder
  ├── plan_review_writer.rs  # review_summary.json (v1.0), review_summary.md, block_summary.csv,
  │                          #   ZIP bundler (Laporan 4-file & Havvr Viewer 5-file)
  ├── plan_map_render.rs     # Pure-Rust 2D renderer: raster.png_base64 & rainbow_contour_map.png
  └── gps_presets_io.rs      # Load/save %LOCALAPPDATA%\Havex\gps_presets.json (atomic write)

havex-cli
  └── cmd_plan_review.rs     # Subcommand `havex-cli plan-review` (headless batch & parity test)

havex-app
  ├── panels/volume_panel.rs    # Tab ke-4: Plan Review (input, 2D overlays, KPI, hotspot, export)
  ├── panels/project_settings.rs# Bagian GPS Calibration (Havvr)
  ├── worker.rs                 # Background jobs: RunPlanReview & ExportHavvrBundle (+ cancel)
  └── state.rs                  # PlanReviewState, 3D rainbow preview & Zoom-to-Hotspot
```

### 2.2 Dependensi Baru (Pure Rust, Offline, Ringan)

Semua dependensi dikunci di `[workspace.dependencies]` root `Cargo.toml`:
- `flate2 = "1"` (backend `miniz_oxide` pure Rust — kompatibel 100% dengan `zlib` Python/Android)
- `base64 = "0.22"` (encode payload biner JSON)
- `zip = { version = "2", default-features = false, features = ["deflate"] }` (bundler `.zip`)
- `tiny-skia = "0.11"` (rasterisasi 2D anti-aliased)
- `png = "0.17"` (encode PNG RGBA terkompresi)
- `ab_glyph = "0.2"` (atau `fontdue`) + 1 font open-source embedded (~150 KB, mis. Inter/DejaVu Sans) untuk label kartografi

*(Total tambahan ukuran binary `havex-app.exe` diperkirakan hanya ~1–2 MB; RAM sementara render peta `2400×1800` RGBA ~17 MB.)*

---

## 3. Engine Matematika Exact TIN-to-TIN 3-Surface (`havex-geom`)

Mematuhi seluruh aturan mati Havex (`DEC-001`, `DEC-003`, `DEC-014`): `f64` penuh, `LocalFrame` per segitiga, `StackPoly2D` tanpa alokasi heap di *inner loop*, paralelisasi `rayon` dengan reduksi **Neumaier compensated summation** yang 100% bit-exact deterministik, dan nol `.unwrap()`/`.expect()` di kode produksi.

### 3.1 Konvensi & Aturan Target (Identik `havvr-desktop-havlabs`)

Input: 3 surface TIN (`Topo Awal` = $Z_{\text{prev}}$, `Desain` = $Z_{\text{design}}$, `Topo Akhir` = $Z_{\text{actual}}$), poligon `eval_polygon` (opsional), dan daftar `MasterBlock` (`BoundaryFeature`).

1. **Mode Penggalian (`Cut` — Cut-Only):**
   - **Dalam Desain** (irisan footprint `Desain` ∩ `Topo Awal` ∩ `Topo Akhir`):
     $$Z_{\text{target}} = \min(Z_{\text{prev}}, Z_{\text{design}}), \qquad \Delta z = Z_{\text{actual}} - Z_{\text{target}}$$
     *(Negatif = Overdig / Merah, Positif = Underdig / Biru.)*
     - **Luas & Compliance** memakai ambang `±tolerance`:
       - Overdig: $\Delta z < -\tau$, On-Design: $|\Delta z| \le \tau$, Underdig: $\Delta z > +\tau$, $\text{Compliance} = \frac{A_{\text{on}}}{A_{\text{total}}} \times 100\%$.
     - **Volume Fisik (*Zero-Residual Reconciliation* di batas $\Delta z = 0$):**
       Dengan $Z_{\text{act\_cut}} = \min(Z_{\text{actual}}, Z_{\text{prev}})$ dan $\Delta z_{\text{vol}} = Z_{\text{act\_cut}} - Z_{\text{target}}$:
       - $V_{\text{plan cut}} = \iint \max(0, Z_{\text{prev}} - Z_{\text{target}})\,dA$
       - $V_{\text{actual cut}} = \iint \max(0, Z_{\text{prev}} - Z_{\text{actual}})\,dA$
       - $V_{\text{overdig}} = \iint \max(0, -\Delta z_{\text{vol}})\,dA$
       - $V_{\text{underdig}} = \iint \max(0, \Delta z_{\text{vol}})\,dA$
       - $V_{\text{on-design}} = \max(0, V_{\text{plan cut}} - V_{\text{underdig}})$
       - **Invarian wajib (diverifikasi di unit test):**
         $$V_{\text{plan cut}} - V_{\text{underdig}} = V_{\text{on-design}}, \qquad V_{\text{on-design}} + V_{\text{overdig}} = V_{\text{actual cut}}$$
   - **Luar Desain** (di luar footprint `Desain`, di dalam `Topo Awal` ∩ `Topo Akhir`):
     $$Z_{\text{target}} = Z_{\text{prev}}, \qquad \Delta z = Z_{\text{actual}} - Z_{\text{prev}}$$
     - `unplanned_overdig_area_m2`: area dengan $\Delta z < -\tau$.
     - `unplanned_overdig_volume_bcm`: $\iint \max(0, -\Delta z)\,dA$ (volume fisik murni di bawah `Topo Awal`).
     - `out_of_design_fill_area_m2` ($\Delta z > +\tau$), `out_of_design_fill_volume_bcm` ($\iint \max(0, \Delta z)\,dA$), `unchanged_area_m2` ($|\Delta z| \le \tau$).

2. **Mode Penimbunan (`Fill` — Fill-Only):**
   - **Dalam Desain:**
     $$Z_{\text{target}} = \max(Z_{\text{prev}}, Z_{\text{design}}), \qquad Z_{\text{act\_fill}} = \max(Z_{\text{actual}}, Z_{\text{prev}}), \qquad \Delta z = Z_{\text{target}} - Z_{\text{act\_fill}}$$
     *(Negatif = Overfill / Merah, Positif = Underfill / Biru.)*
     - Luas & Compliance pada batas `±tolerance`.
     - Volume fisik pada batas $\Delta z = 0$: $V_{\text{plan fill}} = \iint \max(0, Z_{\text{target}} - Z_{\text{prev}})\,dA$, $V_{\text{actual fill}} = \iint \max(0, Z_{\text{act\_fill}} - Z_{\text{prev}})\,dA$, $V_{\text{overfill}} = \iint \max(0, -\Delta z)\,dA$, $V_{\text{underfill}} = \iint \max(0, \Delta z)\,dA$, $V_{\text{on-design}} = \max(0, V_{\text{plan fill}} - V_{\text{underfill}})$.
   - **Luar Desain:**
     - `unplanned_fill_area_m2`: area dengan $\Delta z < -\tau$; `unplanned_fill_volume_bcm`: $\iint \max(0, Z_{\text{actual}} - Z_{\text{prev}})\,dA$.

3. **Evaluasi Exact 3-Surface Overlay:**
   - Memakai *hierarchical overlay* `FlatBvh` (serupa `multi_seam.rs`): iterasi segitiga `Topo Akhir` → kandidat `Topo Awal` → kandidat `Desain` (jika ada irisan → zona *In-Design*; komplemen poligon di luar segitiga `Desain` → zona *Out-of-Design*).
   - Setiap poligon cembung hasil kliping 3 bidang dipotong secara analitik pada garis bidang linier:
     - $Z_{\text{prev}} = Z_{\text{design}}$ (untuk memisahkan kasus $\min$/$\max$ secara eksak),
     - $Z_{\text{actual}} = Z_{\text{prev}}$ (untuk clamping $Z_{\text{act\_cut}}$ / $Z_{\text{act\_fill}}$),
     - $\Delta z = 0$ (untuk pemisahan volume fisik),
     - $\Delta z = \pm \tau$ dan batas bin `elevation_classes` (untuk distribusi luas & volume per kelas ΔZ).
   - **Area Baru Tanpa Baseline (`new_cleared_area_m2`):** Luas footprint `Topo Akhir` yang tidak memiliki irisan `Topo Awal` (dicatat di metadata, tidak masuk volume ΔZ).
   - **Per-Block Evaluation:** Setiap sub-poligon yang juga beririsan dengan `MasterBlock` di-clip terhadap poligon blok tersebut untuk menghasilkan tabel `per_block`.
   - **Hotspots (Top-N Deviasi Terbesar):** Diekstrak dari titik ekstrem (vertex poligon hasil overlay / pusat sel grid halus) dengan pemisahan jarak spasial minimum (non-maximum suppression, mis. radius 10–15 m) agar 5 hotspot teratas Overdig & 5 hotspot teratas Underdig tersebar informatif seperti `havvr-desktop-havlabs`.

---

## 4. Adaptive Grid Sampling & Anggaran Ukuran ZIP (≤ 10 MB)

Karena KPI dihitung dari Exact TIN-to-TIN, grid hanya dipakai untuk `viewer_payload.json` (tap probe, cross-section di HP, dan raster plan-view).

### 4.1 Aturan Pemilihan Auto-Spacing Grid
- **Target batas keras:** Ukuran file akhir `.zip` (Paket Viewer Android, 5 file) **wajib ≤ 10.0 MB** (target aman **≤ 9.5 MB**).
- **Window evaluasi:** Bounding box `eval_polygon` (jika ada) atau union footprint `Desain` + margin 10% (min 20 m), dibatasi oleh overlap `Topo Awal` / `Topo Akhir`.
- **Sampling `f64`:** Menggunakan `FlatBvh` + `rayon` untuk mengevaluasi $(Z_{\text{prev}}, Z_{\text{design}}, Z_{\text{actual}}, \text{design\_mask})$ di pusat setiap sel grid.
- **Strategi adaptif otomatis:**
  1. Mulai dari `ds` terkecil yang memenuhi `max(nx, ny) <= 1500` (batas nyaman mobile `VIEWER_MAX_CELLS = 1500`), dengan floor `ds >= 0.5 m` (langkah baku: `0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 8.0, 10.0 m`).
  2. Bangun `viewer_payload.json` + 4 file laporan lalu uji ukuran ZIP terkompresi di memori.
  3. Jika ukuran ZIP **> 9.5 MB**, lakukan degradasi bertahap secara deterministik:
     - **Tahap 1:** Naikkan `ds` ke langkah berikutnya (memperkecil `nx × ny` dan ukuran `q16-zlib-base64`).
     - **Tahap 2:** Turunkan `VIEWER_PLAN_PNG_MAX_PX` (`1600 → 1200 → 960 px`).
     - **Tahap 3:** Jika `tin` (`tin-u16-zlib-v1`) masih membuat ZIP > 9.5 MB (mis. mesh sangat padat mendekati 65.535 vertex per surface), aktifkan penyederhanaan/omit `tin` dan catat peringatan di `metadata.warnings`.
  4. Hasil akhir mencatat `grid.ds`, `grid.source_grid_spacing`, dan `grid.downsample_factor = 1` secara transparan di `viewer_payload.json`.

### 4.2 Kontrak Encoding Biner Bit-Exact (`rc-viewer/2`)

Wajib identik dengan decoder Havvr Android & `havvr-desktop-havlabs/src/rainbow_contour/cross_section.py`:

1. **`q16-zlib-base64`** (`dz`, `z_topo_prev`, `z_design`, `z_target`, `z_actual`):
   - Row-major `ny × nx`, tipe `i16` little-endian (`<i2`).
   - Sentinel NaN: `Q16_NAN_SENTINEL = -32768`; nilai valid di-clamp ke `[-32767, 32767]`.
   - `offset = round(0.5 * (vmin + vmax), 4)`.
   - `scale = 0.01` jika `span <= (2 * 32767 - 34) * 0.01`, selain itu `ceil((span / (2 * 32767 - 34)) * 1000.0) / 1000.0`.
   - Kompresi: `zlib` (`flate2::write::ZlibEncoder`, level 6) → Base64 standar.
   - Bentuk JSON: `{"offset": f64, "scale": f64, "data": "<base64>"}`.
2. **`design_mask`**:
   - Row-major `ny × nx`, tipe `u8` (`0` atau `1`) → `zlib` level 6 → Base64 string langsung.
3. **`tin-u16-zlib-v1`** (`tin.surfaces.{z_topo_prev, z_design, z_actual}`):
   - Hanya segitiga yang AABB-nya beririsan dengan `extent`; vertex dikompaksi. Jika `nv < 3` atau `nv > 65535`, surface tersebut di-skip.
   - `x0, y0, z0` = minimum vertex (dibulatkan 4 desimal).
   - `xy_scale = max(0.05, ceil((span_xy / 65000.0) * 1000.0) / 1000.0)`.
   - `z_scale = max(0.01, ceil((span_z / 65000.0) * 1000.0) / 1000.0)`.
   - `v`: `[u16; 3]` little-endian per vertex → `zlib` level 6 → Base64.
   - `t`: `[u16; 3]` little-endian per segitiga → `zlib` level 6 → Base64.

---

## 5. Kontrak Output Bundle (Kompatibilitas 100% Havvr)

### 5.1 Dua Paket Export ZIP

| Paket | Nama File Default | Isi File |
|---|---|---|
| **Paket Laporan / Gemini** | `<Slug>_<YYYYMMDD_HHMMSS>.zip` | `rainbow_contour_map.png`, `review_summary.json`, `review_summary.md`, `block_summary.csv` |
| **Paket Viewer Android (Non-GPS)** | `<Slug>_<YYYYMMDD_HHMMSS>.zip` | 4 file di atas + `viewer_payload.json` (tanpa blok `geo_ref`) |
| **Paket Viewer Android (Dengan GPS)** | `<Slug>_<YYYYMMDD_HHMMSS>_gps.zip` | 4 file di atas + `viewer_payload.json` (memuat blok `geo_ref`) |

### 5.2 Kontrak Schema & Catatan Kompatibilitas

- **`review_summary.json` (`schema_version: "1.0"`):**
  - Seluruh key wajib identik dengan `havvr-desktop-havlabs/src/rainbow_contour/exporter.py` (mode Cut tanpa `review_mode` top-level; mode Fill dengan `"review_mode": "fill"`).
  - Field `metadata.grid_spacing_m` diisi dengan `ds` efektif grid viewer (agar consumer lama tetap valid), dan ditambah field non-breaking `metadata.volume_method = "exact_tin_to_tin"` serta catatan transparan di `review_summary.md` bahwa KPI dihitung dengan Exact TIN-to-TIN sementara grid viewer menggunakan auto-spacing adaptif.
- **`review_summary.md` & `block_summary.csv`:**
  - Header kolom CSV & format angka lokal Indonesia (`fmt_bcm`, `fmt_ha`, `fmt_pct`, `fmt_id_dec`) di `review_summary.md` identik dengan `exporter.py`.
- **`viewer_payload.json` (`schema: "rc-viewer/2"`):**
  - Top-level keys identik: `schema`, `mode`, `labels`, `tolerance_m`, `grid`, `arrays`, `raster`, `overlays`, `default_line`, `section`, `style`, `bins`, `hotspots`, plus opsional `tin` dan opsional `geo_ref`.
  - **`overlays.custom`:** Berisi seluruh layer vektor 2D yang dicentang user dari `Layer Tree` Havex:
    ```json
    {
      "name": "Batas LOM",
      "color": "#111827",
      "dash": "dashed",
      "paths": [[[420500.12, 9689800.45], ...]]
    }
    ```
    Geometri di-clip terhadap `clip_geom` dan disederhanakan ringan (`ds / 2.0`, Douglas-Peucker) agar ukuran JSON tetap ramping.

---

## 6. Kalibrasi GPS (`geo_ref`) & Penyimpanan Preset Lokal

- **Rumus Transformasi:**
  $$\text{E}_{\text{peta}} = \text{E}_{\text{UTM}}(\text{lat}, \text{lon}) + dx, \qquad \text{N}_{\text{peta}} = \text{N}_{\text{UTM}}(\text{lat}, \text{lon}) + dy$$
- **Konversi WGS84 → UTM (`havex-geom/src/geo_utm.rs`):** Implementasi seri Transverse Mercator presisi `f64` identik dengan `geo_calibration.py` (`a = 6378137.0`, `f = 1/298.257223563`, `k0 = 0.9996`, `EPSG = 32700 + zone` untuk `S` / `32600 + zone` untuk `N`).
- **Dua Mode Input:**
  1. *Translasi Langsung:* zona UTM (`1..=60`, default `50`), hemisphere (`N`/`S`, default `S`), `dx_m`, `dy_m`.
  2. *Fit Titik Kontrol Benchmark:* minimal 1 titik (disarankan 2–4 titik) `(e_map, n_map, lat, lon)` → hitung rata-rata `(dx, dy)` dan `max_residual_m = max(hypot(dx_i - dx, dy_i - dy))`.
- **Penyimpanan Aman:** File `%LOCALAPPDATA%\Havex\gps_presets.json` (atomic write via `safe_write.rs`), **tidak pernah** disimpan di dalam folder proyek `.havex/` maupun `project.json` sehingga aman jika folder proyek dibagikan ke eksternal.

---

## 7. Renderer Kartografi 100% Pure Rust (`plan_map_render.rs`)

### 7.1 `raster.png_base64` (Borderless 1:1 untuk Havvr Android)
- Dimensi proporsional 1:1 Easting:Northing dengan sisi terpanjang `max_px` (default `1600 px`, bisa turun adaptif bila mendekati 10 MB).
- Background transparan (`alpha = 0` di luar area valid).
- Layer tergambar berurutan:
  1. Fill warna diskret ΔZ memakai palet 10-ramp identik `get_rainbow_colormap`:
     - Overdig ramp: `#7F0000 → #D7191C → #F46D43 → #FDAE61 → #FEE08B`
     - On-Design: `rgb(102, 189, 99)` (`#66BD63`)
     - Underdig ramp: `#ABD9E9 → #74ADD1 → #4575B4 → #2B5C8F → #08306B`
  2. Garis kontur batas bin ΔZ (`#1E293B`, alpha `0.45`, tipis) menggunakan Marching Squares/Triangles.
  3. Garis kontur elevasi `Topo Akhir` mayor/minor (abu-abu gelap, opsional sesuai toggle `show_topo_contours`).

### 7.2 `rainbow_contour_map.png` (Peta Presentasi Identik `matplotlib`)
- Kanvas landscape resolusi tinggi (mis. `2400 × 1650 px`, putih bersih `#FFFFFF`) dengan tata letak tetap:
  - **Area Peta Utama (kiri, aspek 1:1 terkunci):**
    - Raster ΔZ + kontur ΔZ + kontur topo mayor/minor.
    - Outline `design_boundary` (garis hitam tebal), `design_lines` (sesuai warna layer), `master_block` (garis putus-putus + label nama blok dengan *white halo*), dan `custom_overlays` (sesuai warna & dash dari `Layer Tree`).
    - Penanda `hotspots` (marker merah/biru + label ΔZ ringkas).
    - Grid koordinat UTM kelipatan `100 m` (`compute_grid_step`) + ticks Easting (bawah) & Northing (kiri).
    - **Scale bar** (kiri bawah, margin 4,5%) dan **Panah Utara `N`** (kanan atas, margin 4,5%) dengan stroke putih (*halo*).
  - **Header (atas):** Judul periode + subjudul parameter (`Exact TIN-to-TIN | Toleransi ±X m | Interval ΔZ Y m`).
  - **Panel Kanan:** Colorbar diskret dengan label tiap bin ΔZ + kotak ringkasan KPI (*Dalam Desain* vs *Luar Desain*, *Compliance %*) + legenda overlay (desain, blok, custom layers).

---

## 8. Integrasi UI (`havex-app`) & CLI (`havex-cli`)

### 8.1 Tab `Plan Review` di `volume_panel.rs`
1. **Mode & Input:** Toggle `Penggalian (Cut)` / `Penimbunan (Fill)`, dropdown `Topo Awal`, `Desain`, `Topo Akhir` (dari `state.surfaces`, auto-hydrate `.hvxsfc`), `Label Periode`, `Toleransi (±m)`, `Interval ΔZ`, `Rentang ΔZ`, pilihan `Master Block` (dari `state.boundaries`), dan `Area Evaluasi` (reuse `Pick Polygons` yang sudah ada).
2. **Lampiran Layer 2D (Custom Overlays):** Checklist dari layer CAD/string/boundary di `Layer Tree` (`.hvxgrp` / `.dxf` / `.dat`) dengan warna otomatis mengikuti `Layer Tree` + dropdown style (`Solid`, `Dashed`, `Dotted`, `DashDot`).
3. **Aksi & Hasil:**
   - Tombol **`Run Plan Review`** (jalan di `worker.rs` + progress bar + tombol `Cancel`).
   - Toggle **`Preview Rainbow 3D`** di Viewport 3D Havex (mewarnai `Topo Akhir` dengan palet ΔZ).
   - Tabel ringkas KPI + tabel *Per Blok* + daftar *Top Hotspots* (klik baris → **Zoom-to-Hotspot** di `Camera64` RTC `f64`).
4. **Blok Export:**
   - Checkbox `[ ] Sertakan Kalibrasi GPS` (default off; tampilkan status preset aktif + tombol pintas buka `Project Settings`).
   - Tombol **`Export Laporan (.zip)`** (4 file) & **`Export Havvr Viewer (.zip)`** (5 file, otomatis `_gps.zip` jika GPS aktif), diarahkan ke `state.resolve_export_directory` (`exports/`).

### 8.2 Bagian `GPS Calibration (Havvr)` di `project_settings.rs`
- Pilihan preset tersimpan (pilih / tambah / ubah / hapus) dari `%LOCALAPPDATA%\Havex\gps_presets.json`.
- Tab/radio input: **Translasi Langsung `(dx, dy)`** vs **Titik Kontrol Benchmark** (tabel input + tombol `Hitung Fit` + tampilan `Residu Maks (m)`).

### 8.3 Subcommand CLI (`havex-cli plan-review`)
Mendukung eksekusi *headless* dari file mentah (DXF/CSV/`.dat`) maupun proyek `.havex/`:
```bash
havex-cli plan-review \
  --mode cut \
  --topo-prev 261211_p08.dxf \
  --design mp_w51_00.dxf \
  --topo-actual 261218_p08.dxf \
  --blocks master_block_p814.dat \
  --overlay "Batas LOM:lom.dxf:#111827:dashed" \
  --tolerance 2.5 --dz-interval 2.0 \
  --include-viewer --gps-preset site_a \
  --out-zip Review_Penggalian.zip
```

---

## 9. Breakdown Fase Implementasi & Kriteria Verifikasi

Setiap fase wajib lulus Quality Gate Havex (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`) sebelum lanjut ke fase berikutnya.

| Fase | Cakupan Utama | Kriteria Verifikasi (Gate) |
|---|---|---|
| **Fase 1** | **Core Engine 3-Surface (`havex-geom` + `havex-domain`)** — `plan_review.rs` (Exact TIN-to-TIN Cut & Fill, `elevation_classes`, `per_block`, `hotspots`, adaptive grid sampler) + `geo_utm.rs` (WGS84→UTM & benchmark fit). | Unit test analitik Cut & Fill (zero-residual `Plan - Under = On-Design` & `On-Design + Over = Actual`), UTM translation invariance (`E~500k, N~9.8M`), determinisme `rayon` (`to_bits()`), dan vector emas `EPSG:32750` (residu < 1 mm vs `geo_calibration.py`). |
| **Fase 2** | **Exporters `rc-viewer/2` & CLI (`havex-io` + `havex-cli`)** — `q16-zlib-base64`, `design_mask`, `tin-u16-zlib-v1`, `review_summary.json/.md`, `block_summary.csv`, `gps_presets_io.rs`, adaptive ZIP budgeter ≤ 10 MB, dan `havex-cli plan-review` (dengan placeholder raster minimal sementara). | Round-trip decode di Rust **dan** verifikasi silang (*cross-decode*) terhadap decoder Python `havvr-desktop-havlabs` (`decode_q16_zlib`, `decode_tin_u16_zlib`, `decode_mask_zlib`); uji data nyata memastikan ukuran ZIP selalu ≤ 10 MB dan `_gps.zip` hanya memuat `geo_ref` saat diminta. |
| **Fase 3** | **Renderer Kartografi Pure Rust (`plan_map_render.rs`)** — `raster.png_base64` borderless 1:1 dan `rainbow_contour_map.png` presentasi penuh (`tiny-skia` + `ab_glyph` + `png`). | Test deterministik dimensi PNG, transparansi borderless, palet hex cocok 1:1 dengan `bins`, dan inspeksi visual berdampingan (*side-by-side*) terhadap output `matplotlib` `havvr-desktop-havlabs`. |
| **Fase 4** | **Integrasi UI Desktop (`havex-app`)** — Tab `Plan Review` di `volume_panel.rs`, checklist 2D overlays, preview Rainbow 3D, Zoom-to-Hotspot, `GPS Calibration` di `project_settings.rs`, background worker + cancel token, routing ke `exports/`. | Integration test `havex-app` (run background + cancel + export 4-file & 5-file `_gps.zip` + persist preset GPS lokal), serta uji manual buka file `.zip` hasil Havex langsung di **Havvr Android Viewer**. |
