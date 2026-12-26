# Spesifikasi Teknis: Home › Graphics › Contour (`C1`–`C4`)

Dokumen ini mengunci spesifikasi fitur pembuatan kontur di **Ribbon `Home › Graphics › Contour`** pada Havex, mengacu pada alur kerja MineScape `Contour` (`Setup`, `Graphics`, `Domain`) yang diadaptasi ke arsitektur `f64`, `.hvxsfc`, `.hvxgrp`, dan `.hvxspec` Havex.

---

## 1. Ruang Lingkup & Keputusan Terkunci

- **Entry point:** Tombol `Contour` di grup `Home › Graphics` → membuka floating dialog non-modal (`OK / Apply / Cancel` + `Load Spec` / `Save Spec` `.hvxspec` di `specs/graphics/contour/`).
- **Mode output fase ini:** `Lines` (`Major`, `Minor`, `Value`). Mode `Filled` (polygon pita elevasi) dan tab `Legends` ditunda ke fase berikutnya.
- **Data Source (Tab `Setup`):**
  - `Surface`: memilih dari `SurfaceLayer` (`.hvxsfc`); bila `Cold`, di-hydrate secara aman atau memberi peringatan jelas sebelum proses.
  - `Layer`: memilih satu atau beberapa CAD layer (`.hvxgrp`), lalu membangun TIN temporer di background worker menggunakan `havex-geom::cdt` dengan opsi trim identik dengan Build TIN (`Max Edge Length`, `Edge Mode` 2D/3D, `Preserve Breaklines`).
- **Output (Tab `Setup`):**
  - Target Design Group (`.hvxgrp`) + nama `Layer` (baru atau eksisting) + checkbox `Append` (`false` = overwrite layer target, `true` = tambahkan ke layer target).
  - Penulisan menggunakan mekanisme *safe write* (`expected_fingerprint`) sesuai `DEC-018`.
- **Tab `Graphics`:**
  - **Mode `Use Intervals`:** `Contour Interval` (kosong = auto-hitung dari rentang Z dengan batas maks 160 kontur sesuai MineScape, atau guard aman), `Annotation Frequency` (setiap ke-N kontur menjadi `Major` dan beranotasi).
  - **Mode `Use Levels`:** daftar `(Elevation, Optional Label)` — semua level menghasilkan garis `Value` dan beranotasi (memakai `Label` jika diisi, atau nilai elevasi jika kosong).
  - **Style:** Warna, Line Style, Line Weight terpisah untuk `Major`, `Minor`, dan `Value`, serta opsi `Use Colour Palette` (interpolasi warna elevasi rendah → tinggi).
  - **Smoothing:** opsi smoothing opsional (`None` / `Smooth` dengan level resolusi) yang tetap mempertahankan elevasi `Z = elevation` secara eksak di `LocalFrame` `f64`.
  - **Annotation (atribut bawaan elemen `ElementAnnotation` pada `CadEntityStyle`):**
    - Menempel langsung pada elemen polyline kontur (bukan entitas `Text` terpisah), backward-compatible di `.hvxgrp` (`#[serde(default)]`).
    - Field: `text: String`, `placement: AnnotationPlacement` (`Above` / `OnLine` / `Below`), `offset: f32` (satuan relatif tinggi font: `> 0` di atas, `0` di tengah garis dengan background mask, `< 0` di bawah), `spacing_m: f64` (`0.0` = satu label di titik tengah garis), `font_size: f32`, `orient_along_line: bool` (mengikuti arah segmen dengan auto-upright flip agar tidak terbalik).
    - Otomatis muncul/hilang mengikuti toggle `Home › Graphics › Annotations` (`state.show_annotations`) dan toggle per-layer `show_annotations`.
    - Otomatis ikut saat polyline di-Move, Delete, Hide, atau Undo/Redo (`EntitySnapshot`).
    - Dapat diedit ulang per-elemen di panel `Element Details` (1 `EditChangeSet` per perubahan).
- **Tab `Domain`:**
  - **Polygon Domains:** daftar baris `(Layer, Polygon ID/Label, Inclusive: bool)` yang dapat diisi dari dropdown CAD layer maupun via tombol **Pick from Viewport** (highlight hijau = Inclusive, merah = Exclusive).
  - **Aturan geometri `f64`:**
    - Jika terdapat $\ge 1$ poligon `Inclusive`: area valid = $(\bigcup \text{Inclusive}) \setminus (\bigcup \text{Exclusive})$.
    - Jika tidak ada `Inclusive` dan terdapat $\ge 1$ poligon `Exclusive`: area valid = $\text{Full} \setminus (\bigcup \text{Exclusive})$.
    - Jika keduanya kosong: seluruh area data dipakai tanpa pemotongan.
  - **Limits:** `Minimum Level` dan `Maximum Level` (diterapkan sebagai batas elevasi ekstraksi).

---

## 2. Pemecahan Vertical Slice

1. **C1 (`havex-geom`):**
   - `ContourMode` (`Intervals { interval: Option<f64>, annotation_frequency: usize }` vs `Levels(Vec<ContourLevelSpec>)`), auto-interval (maks 160 kontur), `ContourDomain` (`inclusive` / `exclusive` `Vec<BoundaryPolygon>`), `ContourSmoothing`, dan fungsi `extract_contours_advanced`.
   - Exact `f64` 2D polyline clipping terhadap `(⋃ Inclusive) \ (⋃ Exclusive)` di `LocalFrame` dengan *edge-boundary* handling deterministik.
   - Unit test analitik, edge case, dan *UTM translation invariance*.
2. **C2 (`havex-domain` + `havex-io`):**
   - `AnnotationPlacement` & `ElementAnnotation` di `havex-domain` / `havex-io::cad_style::CadEntityStyle` (`#[serde(default)]`).
   - `ContourSpec` + konstanta `SPEC_SUBCATEGORY_GRAPHICS = "graphics"` dan `SPEC_FORM_CONTOUR = "contour"` di `havex-domain::form_spec`.
   - Unit/integration test round-trip `.hvxgrp` (v2 + backward-compatibility) dan `.hvxspec`.
3. **C3 (`havex-app`):**
   - `RibbonIcon::Contour` + tombol `Contour` di `Home › Graphics`.
   - Floating dialog non-modal `Contour` (`Setup | Graphics | Domain`, `Load/Save Spec`, `OK / Apply / Cancel`) + mode `Pick from Viewport` untuk polygon domain.
   - Background worker `JobRequest::GenerateContours` (dukungan Surface & Layer+CDT+Trim, progress & cancel) + penulisan aman ke target `.hvxgrp` layer (overwrite / append).
4. **C4 (`havex-app`):**
   - Render `ElementAnnotation` pada polyline di `viewport3d.rs` (mengikuti toggle `Annotations`, `Above/OnLine/Below` + `offset`, rotasi `TextShape` auto-upright, cap 60 FPS) + hitung ke `total_annotation_count()`.
   - Edit `ElementAnnotation` per elemen di `Element Details` dengan integrasi `EditCommandStack` (Undo/Redo).
   - Quality Gate penuh (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`).
