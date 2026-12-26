# Spec — Ribbon "Home" › Grup "Edit" & "Draw" (Design Attributes & Interactive CAD Drawing)

Status: **DONE (2026-12-25)** — kelanjutan dari suite Edit CAD (`E1–E5`, `P1–P4`, `S1–S4`, `U1–U4`). Seluruh slice **D1–D4** selesai dan terverifikasi.

Referensi fungsional: MineScape 2023 *Home › Edit* (`Colour`, `Fill Pattern`, `Line Style`, `Line Weight`, `Marker`, `Reset`, `Default Settings`, `Add Custom Colours`) dan *Home › Draw* (`Line`, `Polygon`, serta galeri 12 tool gambar) disesuaikan dengan arsitektur Havex (`f64`, `LocalFrame`, Edit Session 1 layer `.hvxgrp` aktif, `EditChangeSet` per aksi, `DEC-020`).

---

## 1. Layout Ribbon `Home`
Urutan grup pada `RibbonTab::Home`:
`Data | Edit | Draw | View | Graphics | Tools | Snap | Slicing | Export`

### 1.1 Grup `Edit` (Design Attributes)
Terletak di sebelah kiri `Draw`, berisi 6 kontrol + popup launcher (`Default Settings` & `Add Custom Colours`):
1. **Colour**: pilih warna aktif (palet standar CAD + hingga **50 Custom Colours** + ByLayer).
2. **Fill Pattern**: `None`, `Solid`, `Hatch 45°`, `Hatch 135°`, `Cross-Hatch`, `Horizontal`, `Vertical` (untuk poligon tertutup).
3. **Line Style**: `ByLayer`, `Solid`, `Dashed`, `Dotted`, `Dash-Dot`, `Dash-Dot-Dot`, `Center`.
4. **Line Weight**: `ByLayer`, `0.13`, `0.18`, `0.25`, `0.35`, `0.50`, `0.70`, `1.00`, `1.40`, `2.00` mm.
5. **Marker**: `Dot`, `Plus`, `Cross`, `Square`, `Diamond`, `Triangle`, `Circle` (untuk elemen titik CAD).
6. **Reset**: kembalikan elemen terpilih ke atribut default (`ByLayer` / clear override dalam 1 `EditChangeSet`), atau reset atribut aktif `Draw` ke `Default Settings` jika tidak ada seleksi.
7. **Launcher (`⚙` / `Default Settings & Custom Colours`)**:
   - **Default Settings**: atur atribut default proyek (`Colour`, `Fill Pattern`, `Line Style`, `Line Weight`, `Marker`).
   - **Add Custom Colours**: tambah/hapus hingga 50 warna kustom ke palet proyek.
   - Disimpan di `ProjectSettings` (`project.json`, backward-compatible `#[serde(default)]`).

**Perilaku Dual-Mode `Home › Edit`:**
- **Tanpa elemen terpilih**: memperbarui **Active Draw Attributes** yang otomatis dipakai saat menggambar elemen baru dengan `Draw`.
- **Ada elemen terpilih di dalam Edit Session**: langsung menerapkan perubahan atribut ke seluruh elemen terpilih dalam **1 `EditChangeSet`** (undoable `Ctrl+Z`) sekaligus memperbarui Active Draw Attributes.

### 1.2 Grup `Draw` (12 Tool Gambar CAD)
- Sisi kiri: 2 tombol besar (**`Line`**, **`Polygon`**).
- Sisi kanan: galeri kompak 5 kolom berbingkai dengan tombol scroll vertikal (`▲` / `▼`) berisi 12 ikon:
  1. **Text (`A`)** — anotasi teks 3D (`TextAnnotation`)
  2. **Point** — titik tunggal / beruntun (`Point` + `marker`)
  3. **Line** — polyline terbuka multi-segmen (`Polyline3D`, `closed = false`)
  4. **Polygon** — poligon tertutup multi-vertex (`Polyline3D`, `closed = true`)
  5. **Rectangle** — persegi panjang 2 sudut sejajar sumbu XY
  6. **Parallelogram** — jajar genjang / persegi panjang miring 3 titik
  7. **Arc** — busur lingkaran 3 titik (teselasi `Polyline3D` `f64`)
  8. **Curve / Spline** — kurva halus Catmull-Rom melalui titik kontrol (`Polyline3D` `f64`)
  9. **Regular Polygon** — poligon beraturan N-sisi (pusat + titik radius/vertex)
  10. **Circle (Center-Radius)** — lingkaran dari titik pusat + titik radius
  11. **Circle (3-Point)** — lingkaran melalui 3 titik tepi non-kolinear
  12. **Concentric Circles (Ring)** — 2 lingkaran konsentris (pusat + R1 + R2) dalam 1 `EditChangeSet`

---

## 2. Aturan Global & Persistence
- **Edit Session (`DEC-020`):** Tool `Draw` menulis ke 1 layer `.hvxgrp` aktif. Jika belum ada Edit Session, otomatis mulai Edit Session pada layer `.hvxgrp` Hot yang sedang terpilih (atau tampilkan `WARN` jika belum ada layer editable).
- **Undo/Redo Atomik:** Setiap gambar selesai atau perubahan atribut `Home › Edit` = **1 `EditChangeSet`** dengan `entity_id` monotonik (`DEC-019`).
- **Persistence `.hvxgrp` Backward-Compatible:**
  - `CadEntityStyle` mendapat field opsional `fill_pattern: Option<CadFillPattern>` (`#[serde(default)]`) dan `marker: Option<CadMarkerStyle>` (`#[serde(default)]`).
  - `RawImportData` mendapat `point_markers: Vec<Option<CadMarkerStyle>>` (paralel dengan `points.points`, default `None` untuk file lama).
  - File `.hvxgrp` v1/v2 lama tetap terbaca utuh tanpa perubahan format biner yang merusak (payload opsional di-serialize kompatibel).
- **Visual Rendering Viewport 3D:**
  - `Fill Pattern` dirender pada poligon tertutup yang memiliki `fill_pattern != None` (arsiran 3D/proyeksi layar atau solid translucent).
  - `Marker` dirender sebagai simbol 2D presisi pada posisi layar untuk titik CAD yang memiliki marker style.
- **Snap & Drafting Constraints:** Seluruh tool `Draw` mendukung global snap `S` (Surface), `E` (Vertex/Segment), fallback `Z = 0.0`, serta `Ctrl+D`, `Ctrl+A`, `Ctrl+F`, `Enter`/klik kanan (selesai), `Backspace` (undo titik terakhir), `Esc` (batal).

---

## 3. Arsitektur Engine Geometri (`havex-geom/src/draw.rs`)
Fungsi murni `f64` dalam `LocalFrame` (tahan UTM besar, tanpa `.unwrap()`):
- `build_rectangle_2pt(p1: Vec3, p2: Vec3) -> Result<Polyline3D, GeomError>`
- `build_parallelogram_3pt(p1: Vec3, p2: Vec3, p3: Vec3, orthogonal: bool) -> Result<Polyline3D, GeomError>`
- `build_regular_polygon(center: Vec3, vertex: Vec3, sides: usize) -> Result<Polyline3D, GeomError>`
- `build_circle_center_radius(center: Vec3, radius_pt: Vec3, chord_tol: f64) -> Result<Polyline3D, GeomError>`
- `build_circle_3pt(p1: Vec3, p2: Vec3, p3: Vec3, chord_tol: f64) -> Result<Polyline3D, GeomError>`
- `build_concentric_circles(center: Vec3, r1_pt: Vec3, r2_pt: Vec3, chord_tol: f64) -> Result<[Polyline3D; 2], GeomError>`
- `build_arc_3pt(p1: Vec3, p2: Vec3, p3: Vec3, chord_tol: f64) -> Result<Polyline3D, GeomError>`
- `build_spline_curve(points: &[Vec3], closed: bool, subdivisions_per_seg: usize) -> Result<Polyline3D, GeomError>`

---

## 4. Rencana Slice Vertikal (D1–D4)
- **D1 (`havex-geom`):** `draw.rs` + unit & synthetic analytical tests di UTM `(500_000, 9_800_000)`.
- **D2 (`havex-io`, `havex-domain`):** `CadFillPattern`, `CadMarkerStyle`, `ProjectSettings` (`default_design_attributes`, `custom_colors` ≤ 50), persistence `.hvxgrp` backward-compatible.
- **D3 (`havex-app`):** Grup `Edit` & `Draw` di `RibbonTab::Home`, popup `Default Settings` & `Add Custom Colours`, `state/draw.rs`, `panels/draw_dialog.rs`, 12 tool `Draw` interaktif + live preview + render `Fill Pattern` & `Marker` di `viewport3d.rs`.
- **D4 (`havex-app`, `docs/`):** Integration tests lengkap (`home_edit_draw.rs`), update `docs/PROGRESS.md` & `docs/specs/home-draw.md` (`DONE`), dan Quality Gate penuh (`fmt`, `clippy`, `test --workspace`).
