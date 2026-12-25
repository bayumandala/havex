# Spec — Volume Elevation Breakdown, Floating Dialog & Form Spec (`.hvxspec`)

Status: **APPROVED (2026-12-25)** — siap dikerjakan per slice (**V1–V4**) di sesi implementasi terpisah.

## 1. Tujuan
1. Memisahkan **input konfigurasi** kalkulasi volume ke **Floating Window non-modal** (`Setup | Options`) dan mempertahankan **Dock Panel `Volume & SR`** khusus untuk tampilan hasil (flat table) serta ekspor CSV.
2. Menambahkan opsi **Custom Elevation Breakdown (per-Bench / RL)** eksak `f64` untuk **Cut/Fill** dan **Multi-Seam SR**, lengkap dengan tabel editable di tab `Options` dan sub-dialog generator **`Populate`** bergaya MineScape.
3. Menyediakan mekanisme **Form Specification (`.hvxspec`)** untuk menyimpan dan memuat ulang konfigurasi perhitungan yang terorganisir per folder *ribbon section* dan *form* (`specs/<subcategory>/<form>/<name>.hvxspec`).

## 2. Kondisi Saat Ini (Baseline)
- Menu `Volume & SR` sudah berada di tab Ribbon **`Analyse › Calculate`** (`crates/havex-app/src/panels/ribbon.rs`, sebelah kanan `Measure`).
- Input dan hasil Cut/Fill, Multi-Seam SR, serta Overdig saat ini masih digabung di satu dock panel `crates/havex-app/src/panels/volume_panel.rs` (`PanelTab::VolumeSr`).
- Engine volume `f64` eksak berada di `crates/havex-geom/src/volume.rs` (`compute_tin_volume`) dan `crates/havex-geom/src/multi_seam.rs` (`compute_multi_seam_sr`), memakai pemotong poligon cembung stack-allocated `split_convex_by_linear_threshold` & `integrate_linear_prism_volume` di `crates/havex-geom/src/convex_clip.rs` dengan reduksi deterministik `rayon` + Neumaier (`DEC-014`).
- Struktur laporan dan ekspor CSV berada di `crates/havex-domain/src/reports.rs`, `crates/havex-domain/src/recipe.rs`, dan `crates/havex-io/src/csv_writer.rs`.
- Background dispatch & cancel token berada di `crates/havex-app/src/worker.rs`; state volume berada di `crates/havex-app/src/state/mod.rs` (`VolumePanelState`).
- Folder proyek v2 saat ini mencakup `group/`, `surface/`, `reports/`, `exports/`, dan `.havex/trash/`.

## 3. Arsitektur UI: Floating Window (Input) + Dock Panel (Hasil)

### 3.1 Floating Window Konfigurasi (`Volume & SR Setup`)
- Dipicu saat pengguna menekan tombol `Analyse › Calculate › Volume & SR` (atau tombol *Configure / Edit Setup* di header dock panel hasil).
- Bersifat **non-modal** (`egui::Window`, default lebar ~640 px, resizable) agar pengguna tetap dapat melakukan *Pick Boundary* langsung di Viewport 3D dan mengorbit kamera tanpa menutup dialog.
- Header mode di bagian atas jendela memilih form aktif: **`Cut/Fill`**, **`Multi-Seam SR`**, atau **`Overdig`**.
- Di dalam form terdapat 2 tab utama:
  - **`Setup`**: pemilih surface (`Top`/`Bottom` untuk Cut/Fill; `Topo`/`Pit Base`/daftar `Seam` untuk Multi-Seam SR; `Actual`/`Design`/`±τ` untuk Overdig) serta konfigurasi boundary (`All` / `Selected` / `Pick in 3D`).
  - **`Options`**: konfigurasi breakdown elevasi (aktif untuk `Cut/Fill` dan `Multi-Seam SR`; untuk `Overdig` tampilkan catatan bahwa breakdown elevasi belum diaktifkan pada fase ini).
- Footer jendela:
  - **Kiri bawah**:
    - Tombol ikon Folder (**Load Spec**) → membuka dialog `Load Form Specification`.
    - Tombol ikon Save + dropdown (**Save** / **Save As...**) → menyimpan ke spec aktif atau membuka dialog `Save Form Specification`.
  - **Kanan bawah**:
    - **`OK`**: validasi, kirim job ke `worker.rs`, fokuskan Dock Panel `Volume & SR`, lalu tutup jendela konfigurasi.
    - **`Apply`**: validasi, kirim job ke `worker.rs`, fokuskan Dock Panel `Volume & SR`, jendela konfigurasi tetap terbuka untuk iterasi parameter.
    - **`Cancel`**: tutup jendela tanpa menjalankan kalkulasi baru.

### 3.2 Dock Panel Hasil (`PanelTab::VolumeSr`)
- Tetap menjadi dock panel di `egui_dock` agar tabel hasil dapat dibaca berdampingan dengan Viewport 3D.
- Menampilkan tombol cepat **`Setup...`** (membuka kembali Floating Window), status spec aktif (jika dimuat dari `.hvxspec`), hasil kalkulasi dalam bentuk **Flat Table**, peringatan overlap/stratigrafi, serta tombol **Export CSV**.

## 4. Custom Elevation Breakdown (Per-Bench / RL)

### 4.1 Cakupan
- Fase ini berlaku untuk **Cut/Fill** dan **Multi-Seam SR**.
- **Overdig/Underdig** tetap berjalan pada mode global/per-boundary tanpa pemecahan elevasi.

### 4.2 Spesifikasi Matematika (`havex-geom`, `f64` eksak)
Semua komputasi wajib `f64` dalam `LocalFrame` tanpa alokasi heap di *inner loop* (`DEC-001`, `DEC-011`, `DEC-014`) dan tanpa `.unwrap()`/`.expect()` (`DEC-003`).

```rust
pub struct ElevationSlice {
    pub label: String,
    pub min_z: f64,
    pub max_z: f64,
}
```

- **Validasi slice:**
  - `min_z` dan `max_z` harus finite (`f64::is_finite`) dan `min_z < max_z`; pelanggaran mengembalikan `GeomError::InvalidElevationRange`.
  - Overlap atau gap antar slice diperbolehkan secara komputasi (pengguna bisa saja hanya menghitung bench tertentu), tetapi UI menampilkan *non-blocking warning* bila terdeteksi overlap atau gap antar baris.
- **Cut/Fill per slice $[z_{\min}, z_{\max}]$:**
  - Pada setiap irisan poligon cembung segitiga atas (`PlaneZ` $Z_{\text{top}}$) dan segitiga bawah (`PlaneZ` $Z_{\text{bot}}$):
    - Zona Cut ($Z_{\text{top}} > Z_{\text{bot}}$): tinggi efektif di dalam slice adalah $\max\bigl(0,\; \min(Z_{\text{top}}, z_{\max}) - \max(Z_{\text{bot}}, z_{\min})\bigr)$.
    - Zona Fill ($Z_{\text{bot}} > Z_{\text{top}}$): tinggi efektif di dalam slice adalah $\max\bigl(0,\; \min(Z_{\text{bot}}, z_{\max}) - \max(Z_{\text{top}}, z_{\min})\bigr)$.
  - Implementasi analitik eksak: potong poligon irisan menggunakan `split_convex_by_linear_threshold` terhadap bidang horizontal konstan $Z_{\text{top}} = z_{\min}$, $Z_{\text{top}} = z_{\max}$, $Z_{\text{bot}} = z_{\min}$, dan $Z_{\text{bot}} = z_{\max}$, lalu integrasikan tiap sub-poligon linear secara eksak dengan `integrate_linear_prism_volume`.
  - **Sifat konservasi wajib:** untuk partisi elevasi contiguous tanpa celah/overlap yang melingkupi rentang Z kedua surface, $\sum_k V_{\text{cut},k} = V_{\text{cut,total}}$ dan $\sum_k V_{\text{fill},k} = V_{\text{fill,total}}$ dalam batas toleransi numerik `f64` (`< 1e-9` relatif).
  - `cut_area_m2` / `fill_area_m2` pada tiap slice mencatat luas plan footprint yang benar-benar berkontribusi volume $> 0$ di dalam slice tersebut.
- **Multi-Seam SR per slice $[z_{\min}, z_{\max}]$:**
  - Konsisten dengan `DEC-007` dan `DEC-008`:
    - `total_excavation_bcm` pada slice adalah volume *cut* murni (`Z_topo > Z_base`) yang terpotong ke interval $[z_{\min}, z_{\max}]$.
    - Untuk setiap seam (berurutan stratigrafi atas ke bawah), interval vertikal seam yang telah di-clamp ke `[pit_base, topo]` (serta terhadap *ceiling* seam di atasnya untuk proteksi *vertical overlap*) selanjutnya di-clamp ke $[z_{\min}, z_{\max}]$ menggunakan pemotongan linear eksak yang sama.
    - **Aturan Cut-off Thickness (CoT):** tetap dievaluasi terhadap **ketebalan penuh seam** (bukan ketebalan terpotong bench) agar bench boundary tidak secara artifisial membuang lapisan batubara yang tebal aslinya $\ge \text{CoT}$ hanya karena terbelah garis bench.
    - `waste_bcm = (total_excavation_bcm - total_coal_bcm).max(0.0)`, `stripping_ratio = Option<f64>` (`None` → `"N/A"` bila `total_coal_ton <= SR_MIN_COAL_TON`).
  - Reduksi paralel memakai `rayon` + akumulator terindeks per segitiga + Neumaier sequential sum agar 100% bit-exact deterministik.

### 4.3 Tab `Options` & Sub-Dialog `Populate`
- **Tab `Options`:**
  - Checkbox **`Break down by Elevation`** (default `false`).
  - Toolbar kecil di atas tabel:
    - **`Populate...`**: membuka sub-dialog generator bench.
    - **`Copy Benches from Spec...`**: memuat *hanya* daftar elevasi dari `.hvxspec` lain (mis. dari `volume_cut_fill` ke `multi_seam_sr`) tanpa menimpa pilihan surface/seam.
    - **`Clear`** & **`Sort (Top→Bottom)`**.
  - Tabel editable: kolom `# | Label | Minimum Elevation | Maximum Elevation | [Hapus]`, plus tombol **`+`** di baris bawah untuk menambah baris manual.
  - Indikator validasi ringkas di bawah tabel (error bila `min >= max` / label kosong; warning bila ada overlap atau gap antar slice).
- **Sub-Dialog `Populate`:**
  - Input elevasi:
    - `Start Elevation` (`f64`, mis. `120.0` atau `-130.0`)
    - `End Elevation` (`f64`, mis. `-10.0` atau `130.0`)
    - `Bench Height` (`f64 > 0`, mis. `5.0`, `10.0`, `2.5`)
    - `Direction`: radio `Down` (urutan baris dari atas ke bawah) / `Up` (dari bawah ke atas)
  - Input penamaan:
    - `Name Reference`: radio **`Top Elevation`** (`max_z`) atau **`Bottom Elevation`** (`min_z`)
    - `Positive Prefix` (default `"P"`, boleh kosong)
    - `Negative Prefix` (default `"M"`, boleh `"-"` atau kosong)
    - `Zero Padding` (`u8`, default `3` → `005`, `0` = tanpa padding → `5`)
    - **Aturan nilai `0` (terkunci):** elevasi referensi `0` (`|z| < 1e-9`) **selalu** menggunakan `Positive Prefix` (mis. `P000` jika `Positive Prefix = "P"`, `Zero Padding = 3`; atau `0` jika prefix kosong dan padding `0`).
    - Nilai desimal (mis. `Bench Height = 2.5`): format angka menghilangkan trailing zero yang tidak perlu (mis. `P002.5` / `P005`).
  - **Live Preview**: menampilkan ringkasan 3 baris pertama, `...`, 2 baris terakhir, dan total jumlah bench yang akan dihasilkan sebelum tombol ditekan.
  - Aksi: **`Replace Table`**, **`Append to Table`**, **`Cancel`**.

### 4.4 Tampilan Hasil & Ekspor CSV (Flat Table)
- **UI Dock Panel (`Volume & SR`) — Flat Table:**
  - Ketika `Break down by Elevation` aktif:
    - **Cut/Fill:** kolom `Boundary | Bench | Min Z | Max Z | Cut | Fill | Net | Cut Area | Fill Area | Covered Area`.
      - Jika hanya global (tanpa boundary), kolom `Boundary` berisi `"ALL"` (atau disembunyikan bila 1 boundary global, tetap ditulis di CSV).
      - Di bawah setiap boundary (jika >1 boundary) tampilkan baris **Subtotal**, dan di paling bawah baris **TOTAL**.
    - **Multi-Seam SR:** flat table utama dengan kolom `Boundary | Bench | Min Z | Max Z | Excavation | Coal Vol | Coal Ton | Waste | SR`, plus rincian per-seam (flat table `Boundary | Bench | Seam | Coal Vol | Coal Ton | Below CoT | Uncovered Area`) dan baris **TOTAL**.
- **Ekspor CSV (`havex-io/src/csv_writer.rs`):**
  - Mode tanpa breakdown elevasi: format CSV existing tetap **100% backward-compatible**.
  - Mode dengan breakdown elevasi: flat table dengan kolom tambahan `bench_label,min_z,max_z` agar siap langsung di-pivot di Excel.

## 5. Form Specification (`.hvxspec`)

### 5.1 Struktur Direktori & Penamaan File
Disimpan di dalam proyek pada folder baru `specs/` (sejajar `group/`, `surface/`, `reports/`, `exports/`):

```text
<project>/specs/
  calculate/
    volume_cut_fill/<name>.hvxspec
    multi_seam_sr/<name>.hvxspec
    overdig/<name>.hvxspec
```

- `PROJECT_SPECS_DIR = "specs"` ditambahkan di `havex-io` sejajar konstanta folder proyek v2 lainnya.
- `<subcategory>` mengikuti nama *ribbon section* dalam lowercase ASCII (`calculate`, dan siap diperluas ke `slicing`, `export`, dll. di masa depan).
- `<form>` adalah identifier stabil form (`volume_cut_fill`, `multi_seam_sr`, `overdig`).
- `<name>` disanitasi ketat: tolak kosong, path separator (`/`, `\`), `..`, dan karakter ilegal Windows (`<>:"|?*`); ekstensi `.hvxspec` ditambahkan otomatis bila belum ada.

### 5.2 Skema File `.hvxspec` (JSON)
Format JSON UTF-8 *pretty-printed* (ringan, mudah di-diff dan dibagikan lintas proyek) dengan *atomic write* (temp file + `sync_all` + rename, sama seperti `project_io.rs`):

```json
{
  "schema_version": 1,
  "subcategory": "calculate",
  "form": "volume_cut_fill",
  "name": "bpratama",
  "saved_at_utc": "2026-12-25T01:00:00Z",
  "payload": {
    "top_surface_name": "topo_dec26",
    "bottom_surface_name": "pit_design_p8",
    "boundary_mode": "selected_features",
    "boundary_layer_name": "master_block_p814",
    "boundary_labels": ["BLK_A", "BLK_B"],
    "elevation_breakdown_enabled": true,
    "elevation_slices": [
      { "label": "P120", "min_z": 115.0, "max_z": 120.0 },
      { "label": "P115", "min_z": 110.0, "max_z": 115.0 }
    ],
    "populate_preset": {
      "start_elevation": 120.0,
      "end_elevation": 110.0,
      "bench_height": 5.0,
      "direction": "down",
      "name_reference": "top",
      "positive_prefix": "P",
      "negative_prefix": "M",
      "zero_padding": 3
    }
  }
}
```

- Untuk `multi_seam_sr`, `payload` menyimpan `topo_surface_name`, `pit_base_surface_name`, daftar `seams` (`name`, `roof_surface_name`, `floor_surface_name`, `sg`, `recovery`, `cot_m`), konfigurasi boundary, `elevation_breakdown_enabled`, `elevation_slices`, dan `populate_preset`.
- Untuk `overdig`, `payload` menyimpan `actual_surface_name`, `design_surface_name`, `tolerance_m`, dan konfigurasi boundary.
- Validasi `schema_version`: tolak versi tidak dikenal dengan error terstruktur (`IoError::UnsupportedSchemaVersion`).

### 5.3 Resolusi Layer Saat Load
- Referensi surface dan boundary disimpan menggunakan **nama layer** (bukan runtime UUID sesi) agar `.hvxspec` tetap bekerja setelah proyek dibuka ulang atau disalin ke proyek lain dengan konvensi nama surface sama.
- Saat Load:
  - Auto-match ke surface/boundary yang sedang ada di `AppState` (exact match terlebih dahulu, lalu case-insensitive fallback).
  - Jika suatu surface atau boundary belum ditemukan di proyek aktif: load tetap berhasil untuk semua parameter lain, field yang hilang diset `None`, dan peringatan dicatat di Feedback (`WARN`) + banner kuning di dialog `Setup` agar pengguna cukup memilih penggantinya.

### 5.4 UX Dialog Load & Save Form Specification
- **`Load Form Specification`** (mengikuti pola MineScape):
  - `Name`: dropdown berisi seluruh `.hvxspec` yang ditemukan di `<project>/specs/<subcategory>/<form>/` (diurutkan alfabetis).
  - Section **`Advanced`** (collapsible, default tertutup):
    - `Subcategory`: dropdown folder yang ada di `specs/` (default = subcategory form aktif, mis. `calculate`).
    - `Form`: dropdown form yang ada di bawah subcategory tersebut (default = form aktif, mis. `volume_cut_fill`).
    - Tombol **`Browse...`**: membuka `rfd::FileDialog` (`*.hvxspec`) untuk memuat spec dari folder eksternal / proyek lain.
  - Jika pengguna memuat spec yang `form`-nya berbeda dengan form aktif: tolak untuk full load dengan pesan jelas (atau tawarkan hanya memuat `elevation_slices` jika relevan).
  - Tombol `OK` / `Cancel`.
- **`Save Form Specification`**:
  - Dropdown ikon Save: `Save` (langsung timpa spec aktif jika sudah punya nama) dan `Save As...` (buka dialog input `Name` + dropdown nama existing).
  - Jika proyek belum tersimpan di disk (mode in-memory tanpa `project_root`), `Save As...` fallback ke `rfd::FileDialog` agar tetap bisa menyimpan `.hvxspec` di mana saja.

## 6. Pembagian Kerja (Vertical Slices)

| Slice | Crate | Isi |
|---|---|---|
| **V1** | `havex-geom` (`volume.rs`, `multi_seam.rs`, `error.rs`) | `ElevationSlice`, validasi range, `compute_tin_volume_by_elevation` dan `compute_multi_seam_sr_by_elevation` `f64` eksak via `convex_clip.rs` + reduksi deterministik `rayon`/Neumaier, plus unit test analitik & konservasi UTM. |
| **V2** | `havex-domain` + `havex-io` (`spec_io.rs`, `csv_writer.rs`) | Model `FormSpecEnvelope` / payload `CutFillSpec`, `MultiSeamSrSpec`, `OverdigSpec`, `PopulateBenchPreset`, generator fungsi murni `populate_elevation_slices` (aturan `Top`/`Bottom`, prefix `P`/`M`, `0` → positif, padding), persistence `.hvxspec` di `specs/<subcategory>/<form>/` (atomic write + path-traversal guard + listing), serta kolom opsional `bench_label,min_z,max_z` pada CSV writer. |
| **V3** | `havex-app` (`state/`, `worker.rs`, `panels/volume_panel.rs`, `panels/volume_dialog.rs`) | Pecah input ke Floating Window non-modal (`Setup | Options`, `OK / Apply / Cancel`), wiring `worker.rs` untuk job volume & Multi-Seam SR per-elevasi, tampilan hasil **Flat Table** + subtotal/total di Dock Panel `Volume & SR`, dan export CSV flat table. |
| **V4** | `havex-app` (`panels/volume_dialog.rs`, `panels/spec_dialog.rs`) | Sub-dialog `Populate` dengan live preview (`Replace`/`Append`), dialog `Load Form Specification` (`Name` + collapsible `Advanced: Subcategory/Form` + `Browse...`), dialog `Save Form Specification`, `Copy Benches from Spec...`, serta auto-match layer berbasis nama + warning layer hilang. |

## 7. Pengujian Wajib (per `AGENTS.md §6`)
- **V1 (`havex-geom`):**
  - Analitik prisma miring/datar di koordinat UTM `(500_000, 9_800_000)`: volume per slice cocok rumus eksak (`< 1e-9`).
  - **Konservasi:** partisi elevasi contiguous (termasuk yang memotong bidang miring dan garis batas cut↔fill) memenuhi $\sum V_{\text{bench}} = V_{\text{total}}$ untuk Cut, Fill, Total Excavation, Coal Volume, Coal Tonnage, dan Waste.
  - **Multi-Seam SR:** seam terbelah batas bench dengan ketebalan total $\ge \text{CoT}$ tetap dihitung penuh (tidak terbuang sebagai below-CoT); bench tanpa batubara menghasilkan `SR = None` (`"N/A"`); determinisme `rayon` (`to_bits()` identik antar-run).
  - Edge case: `min_z >= max_z` atau `NaN` mengembalikan error, slice di luar rentang Z surface mengembalikan `0.0` tanpa panic, kombinasi boundary cekung + slice elevasi.
- **V2 (`havex-domain` & `havex-io`):**
  - Generator `populate_elevation_slices`: mode `Top` vs `Bottom`, `Up` vs `Down`, elevasi `0` selalu pakai `Positive Prefix` (`P000`), elevasi negatif pakai `Negative Prefix` (`M005`), `Bench Height` desimal (`2.5`), padding `0` vs `3`.
  - Round-trip `.hvxspec` (Cut/Fill, Multi-Seam SR, Overdig), listing per `subcategory/form`, penolakan `schema_version` tidak valid dan path traversal (`../evil`).
  - CSV flat table: header dan jumlah baris cocok, format `"N/A"` untuk `SR = None`, dan backward-compatibility CSV tanpa breakdown elevasi.
- **V3 & V4 (`havex-app`):**
  - Headless egui test: klik `Analyse › Calculate › Volume & SR` membuka floating window non-modal; `Apply` menjalankan worker dan mempertahankan window terbuka; `OK` menutup window; hasil flat table ter-render tanpa panic.
  - Round-trip Save → Load `.hvxspec` mengembalikan konfigurasi surface, seam, boundary, dan tabel elevasi; load dengan 1 surface tidak ditemukan tetap mengisi field lain dan mencatat `WARN` di Feedback.
  - `Copy Benches from Spec...` hanya menyalin `elevation_slices` tanpa menimpa pilihan surface/seam aktif.

## 8. Di Luar Scope
- Breakdown per-elevasi untuk mode **Overdig/Underdig** (ditunda ke iterasi berikutnya).
- Integrasi `.hvxspec` untuk form di luar section `Calculate` (mis. `Batch Section`, `Export to Havvr`) — struktur folder sudah disiapkan, wiring UI-nya di luar scope spec ini.
- Penambahan kolom `Bottom Surface` / `Top Surface` / `Mid Bench` / `Schema` khusus MineScape pada generator `Populate`.
