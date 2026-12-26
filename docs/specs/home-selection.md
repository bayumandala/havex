# Spec — Ribbon "Home" › Grup "Selection" (Seleksi, Filter, Fence, Visibilitas & Metadata CAD)

Status: **DONE (2026-12-25)** — seluruh slice **SEL1–SEL4** tuntas dan lulus Quality Gate penuh; kelanjutan dari fondasi seleksi normal-mode (`ElementInspectState`, `ViewportElementRef`), container `.hvxgrp` v2 (`DEC-019`), sistem `.hvxspec` (`V2–V4`), dan Edit Session + `EditCommandStack` (`DEC-020`).

Referensi fungsional: MineScape 2023 *CAD › Home Ribbon › Selection* (`Home_Selection.htm` beserta seluruh sub-halaman: *Filter and Select Items, Elements, and Objects*, *Find and Manage Metadata*, *Hide*, dan *Show*), disesuaikan dengan atribut nyata Havex (`f64`, `LocalFrame`, `.hvxgrp` v2, `.hvxspec`, dan `DEC-020`).

---

## 1. Tujuan & Ruang Lingkup

Menyediakan grup **`Selection`** lengkap pada `RibbonTab::Home` (sebelah kanan `View`, sebelum `Graphics`) berisi 6 perintah utama + **Dialog Box Launcher** (`Lasso Settings`) dan aksi layer **`Manage Metadata`**:

1. **Select Similar:** Tambah elemen yang atributnya mirip dengan elemen referensi terpilih, dengan kontrol hierarki **Selection Promotion** (Group/File vs Layer).
2. **Filter:** Floating form penyaring & pengelola selection set berbasis atribut nyata Havex, mode Add (`+`) / Remove (`-`) per kriteria, `Pick Element for a Filter`, `Save/Load Filter` & `Save/Load Selection` (`.hvxspec`), `Selection Colours On/Off`, `Revert to Last Selection Set`, kontrol `Hide/Show/Restore`, dan **Visual Overrides** (`Selection Set Attributes`).
3. **Lasso (+ Dialog Box Launcher):** `Lasso Selection` (free-hand), `Polygon Fence`, `Polygon Element Fence`, `Clear Selection`, toggle global `Inside` / `Crossing`, dan dialog `Lasso Settings` (`Use All Lasso Points` vs `Filter Lasso Selection Polygon` + `Minimum Deviation`).
4. **Find Elements & Metadata:** `Find by Name`, `Find by Group`, `Find by Metadata` (read-only kapan saja), serta `Add Name Value`, `Add Group Value`, `Add Metadata`, dan `Manage Metadata` per layer (tulis **hanya di dalam Edit Session**, persisten di `.hvxgrp` v2, 1 `EditChangeSet` per aksi).
5. **Hide:** `Hide` (sembunyikan elemen terpilih per sesi), `Hide Layer`, `Remove Layer`.
6. **Show:** `Show` (isolasi hanya selection set aktif), `Pick Visible` (tampilkan elemen tersembunyi sementara warna abu-abu untuk diklik kembali), `All Visible`.

### Di Luar Scope (v1)
- Atribut khusus format DGN MineScape yang belum ada di Havex: `Class`, `Fill`, `Marker` (kecuali `CadMarkerStyle` untuk titik yang sudah ada di Havex), `Font`, `Feature`, dan `Data Source`.
- Seleksi/hide per-segitiga pada TIN Surface (`TinTriangle`); operasi `Selection` v1 fokus pada elemen CAD (`Point`, `Line`, `Polygon`, `Text`) di layer yang ter-load di viewport (tidak meng-*hydrate* layer Cold secara diam-diam).

---

## 2. Layout Ribbon & Aturan Global

### 2.1 Layout Ribbon `Home`
`Data | View | Selection | Graphics | Tools | Snap | Slicing | Export | Panels`

Isi grup **`Selection`** (plus ikon **Dialog Box Launcher** `⤢` di pojok kanan bawah grup untuk membuka `Lasso Settings`):
- `Select Similar` (tombol utama)
- `Filter` (tombol utama — membuka floating form `Filter`)
- `Lasso ▾` (split button: aksi atas = `Lasso Selection`; dropdown = `Lasso Selection`, `Polygon Fence`, `Polygon Element Fence`, separator, `Clear Selection`, separator, checkbox `Inside`, checkbox `Crossing`)
- `Find Elements ▾` (dropdown: `Find by Name`, `Find by Group`, `Find by Metadata`, separator, `Add Name Value`, `Add Group Value`, `Add Metadata`)
- `Hide ▾` (split button: aksi atas = `Hide`; dropdown = `Hide`, `Hide Layer`, `Remove Layer`)
- `Show ▾` (split button: aksi atas = `Show`; dropdown = `Show`, `Pick Visible`, `All Visible`)

### 2.2 Aturan Global
- **Seleksi Dasar Keyboard:** Tetap mendukung `Ctrl + Click` (select & unselect / toggle) dan `Shift + Click` (hanya select / append) serta `Shift/Ctrl` drag box.
- **Hybrid Fence Geometry (`Inside` & `Crossing`):**
  - `Lasso Selection` & `Polygon Fence` dievaluasi di **screen-space 2D** (mengikuti proyeksi kamera aktif — natural untuk inspeksi 3D miring).
  - `Polygon Element Fence` dievaluasi di **world XY `f64`** dalam `LocalFrame` (tahan koordinat UTM besar).
  - Toggle `Inside` (elemen sepenuhnya berada di dalam fence) dan `Crossing` (elemen memotong batas fence) bersifat global, dapat dicentang salah satu atau keduanya sekaligus (default: `Inside` ON, `Crossing` ON), dan ikut mengatur perilaku drag box selection normal agar konsisten.
- **Edit Session Guard untuk Metadata (`DEC-020`):**
  - Operasi baca (`Find by Name`, `Find by Group`, `Find by Metadata`) berjalan kapan saja pada seluruh layer CAD yang sedang visible/loaded.
  - Operasi tulis (`Add Name Value`, `Add Group Value`, `Add Metadata`, `Manage Metadata`, serta edit field metadata di `Element Details`) **wajib berada di dalam Edit Session** pada **1 layer `.hvxgrp` aktif** dan menghasilkan **tepat 1 `EditChangeSet`** (Undo/Redo penuh + `Save Edits` via `safe_write_opts_for`).
- **Visibilitas & Visual Overrides Non-Destruktif:**
  - `hidden_elements: HashSet<ViewportElementRef>` dan `visual_overrides: HashMap<ViewportElementRef, CadEntityStyle>` hidup **in-memory per sesi** (tidak memodifikasi file `.hvxgrp`, dibersihkan saat proyek ditutup / layer di-unload).
- **Riwayat Selection Set:** Setiap mutasi selection set menyimpan snapshot sebelumnya ke `last_selection: Vec<ViewportElementRef>` untuk mendukung `Revert to Last Selection Set`.

---

## 3. Spesifikasi Detail per Menu

### 3.1 Select Similar
- **Prasyarat:** Minimal 1 elemen referensi terseleksi (jika banyak, gunakan elemen terakhir / primer yang dipilih; jika kosong, tombol disabled dengan tooltip jelas).
- **Dialog `Select Similar`:**
  - **Kriteria (AND logic bila banyak dicentang; hanya atribut nyata Havex):**
    - `Like Object` (`Point` / `Line` / `Polygon` / `Text`)
    - `Like Colour` (warna resolved RGBA entity/ByLayer dalam toleransi warna `<= 1/255`)
    - `Like Line` (`LineTypePattern` / `linetype_name` resolved — berlaku untuk Line/Polygon)
    - `Like Weight` (`lineweight_mm` resolved dalam toleransi `1e-3 mm` — berlaku untuk Line/Polygon)
    - `Like Marker` (`CadMarkerStyle` — berlaku untuk Point)
    - `Like Group` (tag metadata `Group`)
  - **Selection Promotion (Radio / Tree Scope):**
    - `Current Layer Only` — hanya cari di layer tempat elemen referensi berada.
    - `Current Group / File` — cari di seluruh layer visible dalam file/group `.hvxgrp` yang sama.
    - `All Visible Layers` — cari di seluruh layer CAD visible di viewport.
  - Tombol `OK` / `Cancel` → menambahkan elemen yang cocok ke `selected_elements` (deduplikasi, skip elemen yang sedang hidden).

### 3.2 Filter
Floating window non-modal **`Filter`** dengan 3 bagian utama (counter, daftar kriteria, dan toolbar 16 aksi):

1. **Counter Selection Set:** Menampilkan jumlah elemen aktif di `selected_elements` (update live).
2. **Kriteria Filter (masing-masing punya checkbox aktif + tombol toggle `+` Add / `-` Remove):**
   - `Add (+)` = pilih elemen yang **cocok** kriteria; `Remove (-)` = pilih elemen yang **tidak cocok** kriteria.
   - Kriteria atribut nyata Havex:
     - `Like Object` (multi-pilih: `Point`, `Line`, `Polygon`, `Text`)
     - `Like Colour` (picker dari palet warna unik yang ada di layer loaded / custom RGBA)
     - `Like Line` (picker `LineTypePattern` / nama linetype)
     - `Like Weight` (picker `lineweight_mm` yang ada di layer loaded)
     - `Like Marker` (picker `CadMarkerStyle` untuk titik)
     - `Like Layer Wildcard` (pola wildcard `*` / `?`, case-insensitive, plus dropdown layer loaded)
     - `Like Element Name` (pencarian teks/wildcard pada metadata `Name` atau `string_id`)
     - `Like Group` (pencarian teks/wildcard pada metadata `Group`)
     - `Like Metadata` (pasangan `Metadata Name` + nilai/wildcard untuk custom metadata)
3. **16 Aksi Toolbar Form Filter:**
   | # | Aksi | Perilaku |
   |---|---|---|
   | 1 | **Clear Selection** | Kosongkan `selected_elements` (counter → `0`). |
   | 2 | **Filter Current Set** | Terapkan kriteria aktif hanya terhadap `selected_elements` saat ini. |
   | 3 | **Filter and Add All Elements** | Pertahankan `selected_elements` + tambahkan semua elemen visible di viewport yang cocok kriteria. |
   | 4 | **Selection Colours On/Off** | Toggle highlight warna seleksi di viewport (seleksi tetap aktif di memori). |
   | 5 | **Save Selection to a File** | Simpan `selected_elements` ke `specs/selection/selection_set/<name>.hvxspec` (dengan tombol pendamping **Load Selection** di dropdown/dialog yang sama; skip + `WARN` di Feedback untuk entity/layer yang tidak ditemukan). |
   | 6 | **Restore Hidden Elements on Options** | Tampilkan kembali elemen di `hidden_elements` yang **tidak** cocok kriteria filter aktif. |
   | 7 | **Show Hidden Elements Matching Options** | Tampilkan kembali elemen di `hidden_elements` yang **cocok** kriteria filter aktif. |
   | 8 | **Load Filter** | Muat spesifikasi filter tersimpan dari `specs/selection/selection_filter/*.hvxspec` (memakai pola dialog `Load Form Specification`). |
   | 9 | **Save Filter** | Simpan kriteria filter aktif ke `specs/selection/selection_filter/<name>.hvxspec`. |
   | 10 | **Clear Filter** | Reset semua centang kriteria & teks di form Filter. |
   | 11 | **Selection Set Attributes (Visual Overrides)** | Buka popover/sub-dialog override visual per sesi (`color`, `lineweight_mm`, `linetype`) untuk diterapkan ke `selected_elements`, plus tombol `Clear Overrides` (non-destruktif terhadap `.hvxgrp`). |
   | 12 | **Revert to Last Selection Set** | Tukar/kembalikan `selected_elements` ke `last_selection`. |
   | 13 | **Hide Selection Set** | Sama dengan `Selection › Hide`. |
   | 14 | **Show Only Selection Set** | Sama dengan `Selection › Show`. |
   | 15 | **Restore Hidden Elements** | Sama dengan `Selection › All Visible`. |
   | 16 | **Pick Element for a Filter** | Masuk mode klik 1 elemen di viewport → auto-isi seluruh kriteria form Filter sesuai atribut elemen yang diklik. |

### 3.3 Lasso, Polygon Fence, Polygon Element Fence & Lasso Settings
- **`Lasso Selection`:** Klik titik awal di viewport → gerak mouse bebas merekam jejak poligon sementara → klik titik akhir menutup lasso & langsung menyeleksi elemen sesuai `Inside`/`Crossing` (evaluasi **screen-space 2D**) → tekan `Q` atau `Esc` keluar.
- **`Polygon Fence`:** Klik beberapa titik di viewport membentuk poligon sementara (tampilkan preview garis & penutup) → `Enter` / klik kanan / `Q` menutup & menerapkan seleksi sesuai `Inside`/`Crossing` (evaluasi **screen-space 2D**); `Backspace` hapus titik terakhir; `Esc` batal.
- **`Polygon Element Fence`:** Klik 1 elemen poligon tertutup yang sudah ada di viewport (dari layer mana saja yang visible) → evaluasi **world XY `f64`** dalam `LocalFrame` memakai `Inside`/`Crossing` terhadap elemen visible (poligon fence itu sendiri tidak otomatis masuk kecuali terpilih terpisah) → `Q`/`Esc` keluar.
- **`Clear Selection`:** Kosongkan `selected_elements`.
- **`Inside` / `Crossing`:** Checkbox di dropdown `Lasso ▾`. Jika keduanya mati, klik salah satu minimal menjaga 1 opsi atau menampilkan info bahwa tidak ada elemen yang dipilih.
- **`Lasso Settings` (Dialog Box Launcher pojok kanan bawah grup Selection):**
  - Radio: **`Use All Lasso Points`** *(default)* vs **`Filter Lasso Selection Polygon`**.
  - Field **`Minimum Deviation`** (default `0.0`, satuan pixel pada mode screen-space / meter pada utility `f64`): menyederhanakan titik sementara lasso jika jarak tegak lurus titik ke garis penghubung tetangganya `< Minimum Deviation`.

### 3.4 Find Elements & Manage Metadata
Setiap elemen CAD (Point, Line, Polygon, Text) mendukung metadata bawaan **`Name`** dan **`Group`**, serta **`Custom Metadata`** (key-value bebas).

- **Pencarian (berjalan kapan saja, di luar maupun di dalam Edit Session):**
  - `Find by Name` → buka dialog **`Find Elements by Metadata`** dengan `Metadata Name` ter-preselect `Name`.
  - `Find by Group` → preselect `Group`.
  - `Find by Metadata` → dropdown `Metadata Name` tanpa preselect (berisi `Name`, `Group`, + seluruh key custom metadata yang ada di layer loaded).
  - Field **`Search string`** (pencarian substring case-insensitive pada seluruh elemen visible yang tidak hidden) → tombol `Apply` (jalankan & biarkan dialog terbuka) / `OK` (jalankan & tutup) → mengganti/menyorot `selected_elements` dengan hasil cocok + log jumlah temuan ke Feedback Console.
- **Edit Metadata per Elemen (HANYA dalam Edit Session pada layer `.hvxgrp` aktif; 1 `EditChangeSet`):**
  - `Add Name Value` → dialog `Set Metadata Name` (`Metadata Name` terkunci `Name`, isi `Metadata Value`) untuk elemen terpilih di layer aktif.
  - `Add Group Value` → dialog `Set Metadata Group` (`Metadata Name` terkunci `Group`, isi `Metadata Value`) untuk 1 atau banyak elemen terpilih di layer aktif.
  - `Add Metadata` → dialog `Add Metadata` (`Metadata Name` bebas / pilih dari dropdown key existing + `Metadata Value`) untuk membuat baru atau memperbarui custom metadata pada 1 atau banyak elemen terpilih di layer aktif.
  - **Integrasi `Element Details` (`panels/element_inspect.rs`):** Tab `Attributes` menampilkan `Name`, `Group`, dan daftar `Custom Metadata` untuk single-element selection; bila layer sedang dalam Edit Session aktif, field dapat diedit langsung (commit via 1 `EditChangeSet`).
- **`Manage Metadata` (Bulk untuk Seluruh Elemen dalam 1 Layer Aktif):**
  - Diakses lewat klik kanan layer di `Layer Tree` / `Project Explorer` → `Manage Metadata` (hanya aktif bila layer tersebut adalah layer `.hvxgrp` aktif di Edit Session).
  - 3 aksi radio di form `Manage Metadata`:
    1. `Add new metadata to all Elements` (`Metadata Name` + `Metadata Value`).
    2. `Update metadata value on all Elements` (dropdown `Metadata Name` existing + `New Value`).
    3. `Remove specific metadata from all Elements` (dropdown custom `Metadata Name` existing; `Name` dan `Group` **tidak dapat dihapus**).
  - Tombol `Apply` / `OK` → 1 `EditChangeSet` atomik untuk seluruh elemen layer aktif.

### 3.5 Hide
- **`Hide`:** Masukkan seluruh `selected_elements` ke `hidden_elements`, kosongkan dari `selected_elements`, lalu rebuild overlay layer terkait.
- **`Hide Layer`:** Jika ada elemen terpilih, sembunyikan layer elemen tersebut (`visible = false`); jika tidak ada elemen terpilih, masuk mode pick 1 elemen di viewport untuk menentukan layer yang disembunyikan. Juga tersedia di context menu elemen.
- **`Remove Layer`:** Unload layer terpilih (atau via pick 1 elemen di viewport) dari sesi/viewport saat ini (non-destruktif terhadap file di disk; bila layer sedang dirty di Edit Session, wajib tampilkan konfirmasi Save/Discard/Cancel terlebih dulu).

### 3.6 Show
- **`Show`:** Isolasi tampilan — seluruh elemen visible di viewport yang **tidak** termasuk dalam `selected_elements` dimasukkan ke `hidden_elements` (jika `selected_elements` kosong, tidak menyembunyikan apa-apa + tampilkan `INFO`).
- **`Pick Visible`:** Masuk mode interaksi khusus (`InteractionMode::PickVisible`):
  - Seluruh elemen di `hidden_elements` dirender sementara ke overlay ghost berwarna **abu-abu** (`__havex_hidden_ghost_overlay__`).
  - Klik elemen abu-abu di viewport → hapus dari `hidden_elements` sehingga langsung muncul kembali dengan warna normal.
  - Dapat terus mengklik beberapa elemen sampai user menekan `Q` atau `Esc` untuk keluar.
- **`All Visible`:** Kosongkan `hidden_elements` dan rebuild seluruh overlay layer terdampak (serta keluar dari mode `Pick Visible` bila aktif).

---

## 4. Arsitektur Engine, Model Data & Persistence

### 4.1 Engine Geometri Seleksi (`havex-geom/src/selection.rs`)
Fungsi murni `f64` tanpa dependensi UI, di-re-export dari `havex-geom/src/lib.rs`, seluruh kalkulasi di `LocalFrame`:
- `FenceMatchMode { pub inside: bool, pub crossing: bool }`
- `filter_lasso_points_2d(points: &[Vec2], min_deviation: f64) -> Vec<Vec2>` (menyaring titik sementara yang deviasinya `< min_deviation`, selalu mempertahankan titik awal & akhir).
- `point_matches_fence_2d(point: Vec2, fence: &[Vec2], mode: FenceMatchMode) -> bool`
- `polyline_matches_fence_2d(vertices: &[Vec2], closed: bool, fence: &[Vec2], mode: FenceMatchMode) -> bool`
  - `inside = true`: seluruh vertex berada di dalam (atau pada batas) `fence` **dan** tidak ada segmen yang keluar memotong batas `fence` (penting untuk poligon fence cekung).
  - `crossing = true`: minimal satu segmen elemen berpotongan dengan tepi `fence`, atau sebagian vertex di dalam dan sebagian di luar `fence` (untuk elemen tertutup yang melingkupi seluruh `fence`, terhitung crossing bila batas/interior beririsan sesuai aturan fence standar).
- `polyline_matches_polygon_world_xy(poly: &Polyline3D, fence: &BoundaryPolygon, mode: FenceMatchMode) -> bool` (dengan `LocalFrame` untuk UTM `f64`).
- `point_matches_polygon_world_xy(point: Vec3, fence: &BoundaryPolygon, mode: FenceMatchMode) -> bool`.
- Helper pencocokan wildcard murni: `wildcard_match_ci(pattern: &str, text: &str) -> bool` (`*` dan `?`, case-insensitive).

### 4.2 Metadata di `havex-io` (`.hvxgrp` v2 Backward-Compatible)
- Struct baru di `crates/havex-io/src/dxf_reader.rs` (atau `cad_style.rs`, di-re-export dari `havex-io`):
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
  pub struct EntityMetadata {
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub name: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub group: Option<String>,
      #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
      pub custom: BTreeMap<String, String>,
  }
  ```
- Tambah `pub entity_metadata: BTreeMap<u64, EntityMetadata>` pada `RawImportData` (sparse map terindeks `entity_id: u64`; `is_empty()` entry otomatis dihapus agar map tetap ringkas).
- Pada `delete_point_by_id`, `delete_polyline_by_id`, `delete_mesh_triangle_by_id`, `delete_text_by_id`: otomatis hapus `entity_metadata.remove(&id)`.
- Pada `HvxGrpLayerMeta` (`crates/havex-io/src/hvxgrp.rs`): tambah `#[serde(default, skip_serializing_if = "BTreeMap::is_empty")] entity_metadata: BTreeMap<u64, EntityMetadata>`. Tidak perlu bump `HVXGRP_SCHEMA_VERSION` — file `.hvxgrp` v1/v2 lama tetap terbaca mulus dengan map kosong.

### 4.3 Form Specifications `.hvxspec` (`havex-domain` & `havex-io`)
Di `crates/havex-domain/src/form_spec.rs`:
- Tambah konstanta:
  - `SPEC_SUBCATEGORY_SELECTION = "selection"`
  - `SPEC_FORM_SELECTION_FILTER = "selection_filter"`
  - `SPEC_FORM_SELECTION_SET = "selection_set"`
- Tambah tipe data:
  - `FilterCriterionOp::{Add, Remove}`
  - `SelectionFilterSpec` (menyimpan seluruh kriteria filter + op Add/Remove-nya).
  - `SelectionSetEntry { layer_name: String, kind: String, entity_id: u64 }` & `SelectionSetSpec { entries: Vec<SelectionSetEntry> }`.
- Integrasikan dengan `FormSpecEnvelope` dan `crates/havex-io/src/spec_io.rs` agar otomatis disimpan di `specs/selection/selection_filter/` dan `specs/selection/selection_set/` memakai atomic write & path-traversal guard yang sudah ada.

### 4.4 Integrasi `EditCommandStack` (`crates/havex-app/src/state/edit.rs`)
- Tambah `metadata: Option<EntityMetadata>` pada varian `EntitySnapshot::{Point, Polyline, Text}` (plus update `estimated_bytes`, `capture_from_raw`, dan `apply_change`).
- Semua operasi tulis metadata (`Add Name Value`, `Add Group Value`, `Add Metadata`, `Manage Metadata`, edit di `Element Details`) membuat `EditChangeSet` berisi pasangan `(before, after)` sehingga 100% Undo/Redo bit-exact.

---

## 5. Pembagian Vertical Slice (`SEL1`–`SEL4`) & Daftar Test Wajib

| Slice | Crate | Cakupan Utama | Test File Wajib |
|---|---|---|---|
| **SEL1** | `havex-geom`, `havex-io`, `havex-domain` | `selection.rs` (`Inside`/`Crossing` 2D & UTM `f64`, `filter_lasso_points_2d`, `wildcard_match_ci`); `EntityMetadata` di `RawImportData` & `.hvxgrp` v2 round-trip; `SelectionFilterSpec` & `SelectionSetSpec` `.hvxspec`. | `crates/havex-geom/tests/sel1_selection_geom.rs` & `crates/havex-io/tests/sel1_metadata_and_spec.rs` |
| **SEL2** | `havex-app` | Grup `Selection` di `RibbonTab::Home` (setelah `View`) + `Lasso Settings`; `Lasso Selection`, `Polygon Fence`, `Polygon Element Fence`, `Clear Selection`, `Inside`/`Crossing`, `Revert to Last Selection`; `hidden_elements`, `Hide`, `Hide Layer`, `Remove Layer`, `Show`, `Pick Visible` (ghost abu-abu), `All Visible`. | `crates/havex-app/tests/sel2_lasso_and_visibility.rs` |
| **SEL3** | `havex-app` | Dialog `Select Similar` (`Selection Promotion` Layer/Group/All); Floating form `Filter` lengkap (counter, kriteria `+`/`-`, `Pick Element for Filter`, `Save/Load Filter`, `Save/Load Selection`, `Selection Colours On/Off`, `Visual Overrides` per sesi, `Hide/Show/Restore`). | `crates/havex-app/tests/sel3_similar_and_filter.rs` |
| **SEL4** | `havex-app`, `docs/` | `Find Elements` (`Find by Name`/`Group`/`Metadata`); integrasi `EntityMetadata` ke `EntitySnapshot`/`EditCommandStack`; `Add Name Value`, `Add Group Value`, `Add Metadata`, `Manage Metadata` (layer aktif Edit Session); tampilan & edit metadata di `Element Details`; update `PROGRESS.md` & `MILESTONES.md`. | `crates/havex-app/tests/sel4_metadata_and_find.rs` |

---

## 6. Acceptance Criteria & Quality Gate

- Seluruh kalkulasi spasial world-space menggunakan `f64` + `LocalFrame` (lolos uji invariansi UTM `(500_000, 9_800_000)` dengan galat `< 1e-9 m`).
- Tidak ada `.unwrap()` / `.expect()` di kode produksi & parser (`DEC-003`).
- Backward-compatibility penuh: file `.hvxgrp` v1/v2 tanpa `entity_metadata` tetap terbaca tanpa error.
- Mutasi metadata hanya diizinkan pada 1 layer `.hvxgrp` aktif dalam Edit Session dan 100% dapat di-Undo/Redo bit-exact (`DEC-020`).
- Seluruh Quality Gate wajib lulus 100% di akhir setiap slice:
  1. `cargo fmt --check`
  2. `cargo clippy --all-targets -- -D warnings`
  3. `cargo test --workspace`
