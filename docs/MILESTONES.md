# Havex — Roadmap & Spesifikasi Milestone (v0.1)

Dokumen ini memecah ruang lingkup v0.1 dari `docs/PRD_ARCHITECTURE.md` menjadi 6 milestone bertahap berbasis *vertical slice* (M1–M6, dengan M3–M6 dipecah menjadi micro-milestone `M3.1`–`M6.3` agar setiap sesi implementasi & verifikasi tetap terukur) dengan pendekatan **CLI-First**:
- **M1–M3 (`M3.1`–`M3.3`)** merealisasikan Fase 1 PRD (*Headless Core & 3-Layer Verification Gate*).
- **M4–M5 (`M4.1`–`M5.3`)** merealisasikan Fase 2 PRD (*Visualisasi 3D 60 FPS & Inspeksi Interaktif*).
- **M6 (`M6.1`–`M6.3`)** merealisasikan Fase 3 PRD (*Produksi Harian, Persistence & Packaging*).

> **Aturan Disiplin:** Setiap milestone/micro-milestone wajib memenuhi seluruh quality gate di `AGENTS.md` (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`) dan disetujui sebelum berpindah ke tahap berikutnya.

---

## M1 — Fondasi Workspace, Parser I/O & Sanitasi Deterministik (`DONE`)

### Tujuan & Scope
Membangun fondasi Cargo workspace, primitif geometri `f64`, parser input terbuka, dan pipeline sanitasi deterministik yang dapat dieksekusi lewat CLI untuk menghasilkan *Diagnostic Report*.

- Setup Cargo workspace dengan 6 crate kerangka (`havex-geom`, `havex-io`, `havex-domain`, `havex-render`, `havex-app`, `havex-cli`), mengunci dependensi inti di `[workspace.dependencies]`, serta tipe error terstruktur (`thiserror`) tanpa `.unwrap()`/`.expect()` di jalur produksi.
- `havex-geom` dasar: tipe `Vec2`, `Vec3`, `Aabb2`, `Aabb3`, `PointCloud`, `StringSet`, `BoundaryPolygon`, dan utilitas *local origin shift* `f64` untuk keamanan koordinat UTM besar.
- `havex-io` parser:
  - *Custom streaming* parser DXF ASCII (R12–2018) untuk `POINT`, `LINE`, `LWPOLYLINE` (termasuk group code `38` elevasi dan *tessellation* `BULGE` group code `42` dengan *chord error* konfigurabel), `POLYLINE` (2D/3D + `VERTEX`/`SEQEND`), `3DFACE` (3-vertex & split quad 4-vertex), dan atribut `LAYER`.
  - Deteksi eksplisit Binary DXF (mengembalikan error informatif) dan deteksi extrusion vector non-default `(210/220/230)` untuk warning.
  - *Graceful handling* entitas tak didukung (`INSERT`, `SPLINE`, `HATCH`, `SOLID`, dll.) agar tercatat di *Diagnostic Report* tanpa crash.
  - Parser ASCII/CSV fleksibel (pemetaan kolom `X, Y, Z, Code/Layer, StringID`, multi-delimiter, komentar, header opsional) + preset `.dat` survei tambang.
- `havex-io` sanitasi deterministik & *Diagnostic Report* (JSON/teks):
  - Filter `NaN`/outlier Z ke karantina error.
  - *Spatial snap* & deduplikasi XY berbasis *spatial hash grid* (default `0.001 m`) dengan aturan agregasi Z (`Average`, `Min`, `Max`, `Flag`) serta remap indeks *breakline* + pembuangan segmen *zero-length* & duplikat.
  - Deteksi & *auto-split* breakline saling potong di proyeksi XY menggunakan indeks spasial ($O(N \log N)$, dilarang $O(N^2)$): hitung interpolasi linear $z_1, z_2$ pada titik potong, pakai rata-rata $(z_1 + z_2)/2$ sebagai Z baru, serta picu **Hard Warning** dan tandai/karantina titik jika $|z_1 - z_2|$ melebihi toleransi.
  - Validasi mesh `3DFACE` (buang segitiga degeneratif luas $< 10^{-10}\text{ m}^2$, catat *non-manifold edge*).
- `havex-domain`: struktur `Project`, `Layer`, metadata CRS (EPSG), dan parameter *recipe* sanitasi.
- `havex-cli`: subcommand `inspect` dan `sanitize` yang mencetak/menyimpan *Diagnostic Report*.

### Batasan Eksplisit (DILARANG di M1)
- DILARANG mengimplementasikan triangulasi CDT, BVH, kontur, *cross-section*, atau kalkulasi volume.
- DILARANG mengimplementasikan format biner `.hvxbin` atau save/load folder proyek `.havex/`.
- DILARANG menulis kode `wgpu`, `egui`, atau UI desktop.
- DILARANG menambahkan fitur reproyeksi CRS atau pembacaan format biner *proprietary* MineScape.

### Struktur Crate / Modul yang Disentuh
- `Cargo.toml` (workspace root)
- `crates/havex-geom/src/{lib.rs, math.rs, aabb.rs, primitives.rs, error.rs}`
- `crates/havex-io/src/{lib.rs, error.rs, dxf_reader.rs, ascii_reader.rs, sanitize.rs, diagnostics.rs}`
- `crates/havex-domain/src/{lib.rs, project.rs, layer.rs, recipe.rs}`
- `crates/havex-cli/src/{main.rs, cmd_inspect.rs}`
- Kerangka kosong (`lib.rs`/`main.rs` minimal): `crates/havex-render`, `crates/havex-app`

### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%, mencakup seluruh unit test parsing DXF/CSV/`.dat` dan sanitasi UTM deterministik.
- **Validasi Manual:** `havex-cli inspect` pada sampel data tambang di `test_data/` (read-only) selaras tanpa crash/panic.

---

## M2 — Triangulasi 2.5D CDT, Spatial Index (BVH) & Manipulasi TIN (`DONE` + Patch M2.1/M2.2)

### Tujuan & Scope
Mengubah data survei ter-sanitasi menjadi mesh TIN `f64` yang valid secara geometris, membangun *spatial index* untuk query cepat, mendukung pemotongan/filter TIN (termasuk multi-poligon blok tambang & proteksi breakline), serta mengekspor TIN ke DXF `3DFACE` untuk verifikasi visual awal.

- `havex-geom`:
  - Struktur `TinMesh` datar (`vertices: Vec<[f64; 3]>`, `triangles: Vec<[u32; 3]>`, orientasi CCW konsisten di XY, `aabb`, `breakline_edges`) dan `TinMesh::from_raw_mesh`.
  - Triangulasi 2.5D *Constrained Delaunay Triangulation* (CDT) custom berbasis predikat *robust* (`robust` / Shewchuk `orient2d` & `incircle`) + *local origin shift* `f64` + pengurutan Morton + *Sloan edge-swap constraint recovery* (`DEC-012`).
  - *Flat* BVH 2D/3D (array kontinu ramah cache, traversal iteratif fixed-stack) dengan `query_aabb_2d`, `query_point_xy`, dan `query_segment_2d`.
  - Operasi manipulasi TIN v0.1:
    - *Max Edge Length Filter* (2D/3D) + `filter_max_edge_length_with_options(..., preserve_breaklines)` untuk melindungi dinding bench lurus panjang (Patch M2.2).
    - *Exact Polygon Clipping* tunggal & multi-poligon (`clip_tin_to_boundary`, `clip_tin_to_boundaries` yang melewati blok non-irisan), plus `BoundaryFeature` & `BoundaryPolygon::{aabb, area_2d, contains_point_2d}` (Patch M2.1).
- `havex-io`:
  - Writer DXF ASCII `3DFACE` (R12 kompatibel MineScape, presisi minimal 6 desimal) + opsional breakline `LINE`.
  - Ekstraksi boundary otomatis `extract_boundary_features` / `extract_boundary_features_with_mode` dengan `BoundaryHoleMode::Independent` sebagai default tambang dan `AutoNestedHoles` sebagai opsi *opt-in* (Patch M2.1/M2.2, `DEC-013`).
- `havex-domain`:
  - `SurfaceLayer`, `BoundaryLayer`, `BoundarySelection` (`none`/`all_in_layer`/`selected_features`), `TinBuildConfig`, dan `TinBuildRecipe`.
- `havex-cli`:
  - Subcommand `build-tin` (termasuk `--layers`, `--from-3dface`, `--max-edge-length`, `--edge-mode`, `--preserve-breaklines`, `--clip-boundary`, `--clip-layer`, `--clip-ids`, `--clip-labels`, `--close-tolerance`, `--detect-holes`, `--out-dxf`) dan ekstensi `inspect` (`--list-boundaries`, `--close-tolerance`, `--detect-holes`).

### Batasan Eksplisit (DILARANG di M2)
- DILARANG mengimplementasikan kalkulasi volume, Multi-Seam SR, atau *overdig/underdig*.
- DILARANG mengimplementasikan edit manual TIN (*edge swap*, *delete/add triangle* — masuk v0.2).
- DILARANG mengimplementasikan ekstraksi kontur, *cross-section*, atau rendering GPU/`egui`.

### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{tin.rs, cdt.rs, bvh.rs, clip.rs, predicates.rs, primitives.rs}`
- `crates/havex-io/src/{dxf_writer.rs}`
- `crates/havex-domain/src/{layer.rs, recipe.rs}`
- `crates/havex-cli/src/{main.rs, cmd_inspect.rs, cmd_tin.rs}`

### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%, mencakup CDT grid/collinear/L-T-cross/UTM invariance, max edge length + `preserve_breaklines`, BVH vs brute-force, exact clipping (rect/L/hole/multi-polygon $< 10^{-9}$), `BoundaryHoleMode`, dan DXF `3DFACE` round-trip ($< 10^{-6}\text{ m}$).
- **Validasi Manual:** `havex-cli build-tin` dan `inspect --list-boundaries` pada data tambang `test_data/` (read-only) lulus tanpa panic/regresi.

---

## M3 — Engine Volume Analitik, Multi-Seam SR & 3-Layer Verification Gate

### M3.1 — Stack-Allocated Clipping, Exact Cut/Fill Volume & Grid Sanity Check

#### Tujuan & Scope
Membangun inti *Exact TIN-to-TIN Analytical Volume* untuk *Cut & Fill* antar-surface (beserta *footprint intersection* & *uncovered area*), evaluator grid sekunder sebagai *sanity check*, trait batas modul, ekspor CSV volume, dan subcommand CLI `volume`.

- `havex-geom`:
  - `convex_clip.rs`: *2D Sutherland-Hodgman convex triangle clipping* menggunakan buffer stack (`[Vec2; 12]`, nol alokasi heap di *inner loop*) di ruang lokal `f64`, *sliver cleanup* ($< 10^{-10}\text{ m}^2$), representasi bidang linear `PlaneZ`, pemotongan eksak poligon cembung sepanjang ambang linear (`split_convex_by_linear_threshold`, dipakai untuk garis *zero-cut* $\Delta z = 0$ dan nantinya $\Delta z = \text{CoT}$), serta integral volume prisma segitiga eksak (`integrate_linear_prism_volume`).
  - `volume.rs`: **Exact TIN-to-TIN Cut/Fill Volume** memakai BVH candidate pair lookup + *early-reject* AABB 2D + paralelisasi `rayon` dengan reduksi deterministik; penanganan eksplisit kasus *coplanar* (`0.0` tanpa `NaN`, tetap terhitung sebagai *covered area*); dukungan clipping evaluasi terhadap `BoundaryPolygon` tunggal/multi-poligon (`BoundaryFeature`); perhitungan *footprint intersection* dan `uncovered_area` ($\text{m}^2$) secara eksplisit.
  - `grid_check.rs`: Mode grid sekunder (opsional) sebagai *sanity check* cepat terhadap hasil analitik.
- `havex-domain`:
  - `traits.rs`: trait batas modul (`ElevationField`, `Sliceable`, `SpatialLayer` — **hanya** pada batas modul/orkestrasi, dilarang di *hot loop*).
  - `reports.rs` & `recipe.rs`: model laporan hasil *Cut/Fill Volume* (termasuk *covered/uncovered area*, per-boundary breakdown) dan parameter *recipe* volume.
- `havex-io`:
  - `csv_writer.rs`: writer CSV untuk laporan *Cut/Fill Volume* (tunggal maupun per-boundary).
- `havex-cli`:
  - `cmd_volume.rs`: subcommand `havex-cli volume` (surface atas vs bawah, opsi `--boundary`, `--per-boundary`, `--grid-check`, `--out-csv`, `--json`).

#### Batasan Eksplisit (DILARANG di M3.1)
- DILARANG menulis kode Multi-Seam SR (`multi_seam.rs`), Overdig/Underdig (`overdig.rs`), atau `verify-benchmark` (`cmd_benchmark.rs`).
- DILARANG menulis kode `wgpu`, shader, atau GUI `egui`.
- DILARANG menggunakan `dyn Trait` di dalam *hot loop* clipping atau integral volume.

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{convex_clip.rs, volume.rs, grid_check.rs}`
- `crates/havex-domain/src/{traits.rs, reports.rs, recipe.rs}`
- `crates/havex-io/src/{csv_writer.rs}`
- `crates/havex-cli/src/{main.rs, cmd_volume.rs}`
- `crates/havex-geom/tests/{layer1_analytical.rs, layer2_invariants.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- **Layer 1 (Analytical Ground Truth — Cut/Fill):** Prisma, frustum/limas terpancung, dua bidang miring saling potong (*zero-cut daylight line*), dan kasus *coplanar* → error relatif $< 10^{-6}\%$ dan tepat `0.0` pada *coplanar* tanpa `NaN`.
- **Layer 2 (Property & Invariant Tests — Cut/Fill):** Simetri $V(A, B) = -V(B, A)$, *UTM Translation Invariance* ($+500{,}000\text{ E}, +9{,}000{,}000\text{ N}$), aditivitas sub-poligon $V(P_1 \cup P_2) = V(P_1) + V(P_2)$, dan stabilitas *sliver* ($< 10^{-10}\text{ m}^2$) → deviasi $< 10^{-9}$ relatif.
- **Validasi Manual:** Jalankan `havex-cli volume --grid-check` pada data sintetis/lokal dan verifikasi konsistensi hasil analitik vs grid serta akurasi `uncovered_area` saat poligon melampaui tepi surface.

---

### M3.2 — Multi-Seam SR (Clamping, Analitik CoT) & Overdig/Underdig

#### Tujuan & Scope
Menyelesaikan kalkulasi rekayasa tambang batubara di atas fondasi `convex_clip.rs` & `volume.rs`: **Multi-Seam Stripping Ratio (`BCM/ton`)** dengan *clamping* otomatis, pemotongan analitik **Cut-off Thickness (CoT)**, serta evaluasi **Overdig / Underdig** ($\pm\tau$).

- `havex-geom`:
  - `multi_seam.rs`: *Hierarchical overlay* + *early-reject* AABB 2D untuk daftar pasangan `Roof`/`Floor` terurut dari atas ke bawah secara stratigrafi; *clamping* otomatis terhadap rentang `[Pit Base, Topo]`; penanganan *inverted seam* ($z_{\text{floor}} > z_{\text{roof}}$ → tebal di-*clamp* `0` + warning + luas terdampak); deteksi *vertical overlap* antar-seam (validasi urutan stratigrafi + *clamp* terhadap seam di atasnya + **Hard Warning** agar tidak *double-counting* dan $V_{\text{waste}} \ge 0$); pemotongan analitik bidang $\Delta z = \text{CoT}$ (hanya sub-poligon $\Delta z \ge \text{CoT}$ masuk *recoverable coal*, sisanya masuk *waste*); $V_{\text{total galian}}$ murni volume *cut* ($Z_{\text{topo}} > Z_{\text{base}}$); $V_{\text{waste}}$, $T_{\text{coal}}$ ($\text{SG}_i$ & *recovery* $r_i$), **SR (`Option<f64>`, `None` → `"N/A"` saat $T_{\text{coal}} == 0$)**; serta pemisahan `uncovered_area` ($\text{m}^2$) global pit dan per-seam (`DEC-007`, `DEC-008`).
  - `overdig.rs`: Evaluasi $\Delta z = Z_{\text{actual}} - Z_{\text{design}}$ terhadap toleransi vertikal $\pm\tau$ (meter), memotong zona *Overdig* ($\Delta z < -\tau$, negatif), *On-Grade / In-Tolerance* ($|\Delta z| \le \tau$), dan *Underdig* ($\Delta z > +\tau$, positif) lengkap dengan volume & luas masing-masing zona (serta data deviasi untuk peta warna M4).
- `havex-domain`:
  - `multi_seam.rs`, `reports.rs`, `recipe.rs`: konfigurasi Multi-Seam SR (`SeamSpec`, SG, recovery, CoT), konfigurasi Overdig/Underdig ($\pm\tau$), struktur laporan lengkap, dan *audit recipe*.
- `havex-io`:
  - `csv_writer.rs`: ekspor CSV untuk tabel Multi-Seam SR (+ *uncovered area* global & per-seam, `"N/A"` untuk `SR = None`) dan laporan *Overdig/Underdig*.
- `havex-cli`:
  - `cmd_volume.rs`: subcommand `havex-cli sr` dan `havex-cli overdig` (lengkap dengan `--boundary`, `--out-csv`, `--json`).

#### Batasan Eksplisit (DILARANG di M3.2)
- DILARANG menulis `verify-benchmark` (`cmd_benchmark.rs`) sebelum M3.2 lulus seluruh test Layer 1 & Layer 2.
- DILARANG menulis kode `wgpu`, shader, atau GUI `egui`.
- DILARANG menggunakan `dyn Trait` di dalam *hot loop* overlay/clipping/integral.

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{multi_seam.rs, overdig.rs}`
- `crates/havex-domain/src/{multi_seam.rs, reports.rs, recipe.rs}`
- `crates/havex-io/src/{csv_writer.rs}`
- `crates/havex-cli/src/{main.rs, cmd_volume.rs}`
- `crates/havex-geom/tests/{layer1_analytical.rs, layer2_invariants.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- **Layer 1 & Layer 2 (Multi-Seam & Overdig):**
  - Pemotongan bidang **CoT** ($\Delta z = \text{CoT}$) pada baji (*wedge*) miring analitik → error relatif $< 10^{-6}\%$.
  - Konservasi Multi-Seam: $V_{\text{waste}} + \sum V_{\text{coal}, i} = V_{\text{total galian}}$, $V_{\text{waste}} \ge 0$, *inverted seam* menghasilkan warning + tebal `0`, *vertical overlap* memicu **Hard Warning** tanpa *double-counting*, dan $T_{\text{coal}} == 0$ menghasilkan `SR = None` (`"N/A"` di CSV).
  - *Overdig / On-Grade / Underdig* analitik pada bidang miring melintasi $-\tau$ dan $+\tau$ (konvensi tanda $\Delta z = Z_{\text{actual}} - Z_{\text{design}}$) + *UTM Translation Invariance* ($< 10^{-9}$ relatif).

---

### M3.3 — Golden Benchmark Harness & Gate Fase 1

#### Tujuan & Scope
Menyediakan *headless benchmark runner* untuk menjalankan **Layer 3A** dan **Layer 3B** terhadap dataset referensi MineScape secara terotomatisasi dan menutup **Gate Wajib Fase 1** sebelum memasuki lapisan visualisasi 3D (`wgpu`/`egui`).

- `havex-cli`:
  - `cmd_benchmark.rs`: subcommand `havex-cli verify-benchmark <MANIFEST_JSON>` untuk memuat manifest benchmark lokal (daftar kasus uji Layer 3A `3DFACE` jadi & Layer 3B *raw survey*, path file input di `test_data/` secara *read-only*, parameter sanitasi/TIN/volume/SR, nilai referensi MineScape, serta ambang toleransi deviasi).
  - Mencetak tabel perbandingan (nilai Havex vs referensi MineScape, deviasi absolut & persen, status `PASS`/`FAIL`, durasi ms) serta mendukung output `--json` / `--report-out`.

#### Batasan Eksplisit (DILARANG di M3.3)
- DILARANG memodifikasi, menyalin, atau melakukan commit file data tambang di `test_data/`.
- DILARANG mulai menulis kode `wgpu`, shader, atau GUI `egui` sebelum Gate Fase 1 dinyatakan lulus.

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-cli/src/{main.rs, cmd_benchmark.rs}`

#### Kriteria Lolos (GATE WAJIB FASE 1)
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100% (termasuk unit test harness manifest benchmark dengan data sintetik).
- **Validasi Manual (Golden Benchmark MineScape via `havex-cli verify-benchmark`):**
  - **Layer 3A (Mesh `3DFACE` jadi dari `test_data/`):** Deviasi volume **$< 0.01\%$** terhadap hasil MineScape.
  - **Layer 3B (Raw survey titik + breakline dari `test_data/`):** Deviasi volume **$< 0.5\%$** terhadap hasil MineScape.
  - Verifikasi bahwa `uncovered_area` terlaporkan akurat pada poligon uji yang sengaja melampaui tepi surface.

---

## M4 — Kontur, Raycast Picking & Viewport 3D 60 FPS

### M4.1 — Kontur Isoline & CPU Raycast/Boundary Picking `f64`

#### Tujuan & Scope
Menyelesaikan modul geometri inspeksi di `havex-geom` (`contour.rs` dan `raycast.rs`) sehingga ekstraksi kontur dan *CPU raycast picking* `f64` tervalidasi penuh sebelum membangun pipeline GPU.

- `havex-geom`:
  - `contour.rs`: ekstraksi kontur (*isoline*) elevasi mayor/minor dari `TinMesh` berdasarkan interval konfigurabel, dengan *stitching* segmen menjadi polyline terurut dan konsisten di ruang lokal `f64`.
  - `raycast.rs`: *CPU raycast picking* `f64` terhadap *flat* BVH (mengembalikan koordinat UTM `(E, N, Z)`, indeks segitiga, jarak ray, serta dukungan *hit* terdekat pada multi-surface dan *picking* `BoundaryFeature` berbasis `contains_point_2d`).

#### Batasan Eksplisit (DILARANG di M4.1)
- DILARANG menulis kode `wgpu`, shader, atau `egui` pada tahap ini.
- DILARANG mengimplementasikan *cross-section slicer* (masuk M5.1).

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{contour.rs, raycast.rs, lib.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- Unit test kontur pada bidang miring & kerucut analitik (elevasi setiap titik kontur persis pada interval target, panjang total sesuai analitik, lolos pada koordinat UTM besar).
- Unit test *CPU raycast* `f64` ke BVH (hit tepat pada segitiga miring di koordinat UTM, miss di luar mesh, hit terdekat saat multi-surface bertumpuk, dan *picking* `BoundaryFeature` dengan/tanpa hole).

---

### M4.2 — Pipeline Renderer `wgpu` RTC 60 FPS

#### Tujuan & Scope
Membangun engine rendering 3D `havex-render` berbasis `wgpu` (DX12/Vulkan) yang stabil **60 FPS** pada 5–15 layer hingga 2M segitiga/surface di NVIDIA RTX A2000 (8 GB VRAM) tanpa *UTM jitter*.

- `havex-render`:
  - `context.rs`: inisialisasi device/queue/pipeline `wgpu` (DX12/Vulkan) + *reverse-Z* depth buffer untuk mencegah *Z-fighting*.
  - `chunk.rs`: konversi `f64` → *Relative-to-Center* (RTC) `f32` (pengurangan `project_origin: [f64; 3]` di CPU), *spatial chunking* (32k–64k segitiga/chunk) dengan AABB lokal masing-masing, serta CPU *frustum culling*.
  - `mesh_gpu.rs` & `line_gpu.rs`: *lazy GPU upload* & *eviction* untuk layer non-aktif; pemisahan *indexed buffer* mesh (+ *flat normal* di *fragment shader* `dpdx`/`dpdy`) dari buffer garis (*wireframe*, *breaklines*, kontur, boundary).
  - `shaders/`: shader pewarnaan elevasi hypsometric, *flat/smooth shading*, dan peta warna deviasi *overdig/underdig*.
  - `camera.rs`: kamera orbit, pan, zoom penuh dalam ruang RTC `f64` (konversi matriks ke `f32` hanya saat upload uniform) + pembentuk *ray* `f64` untuk *CPU raycast picking*.

#### Batasan Eksplisit (DILARANG di M4.2)
- DILARANG membaca koordinat *picking* dari *depth buffer* `f32` GPU.
- DILARANG menulis panel *Cross-Section* 2D (M5.2) atau persistence `.havex/` (M6.1).

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-render/src/{lib.rs, context.rs, camera.rs, chunk.rs, mesh_gpu.rs, line_gpu.rs, shaders/}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- Unit test *frustum culling* chunk, konversi RTC `f64` → `f32`, dan akurasi pembentukan *ray* kamera `f64` pada koordinat UTM besar.

---

### M4.3 — Aplikasi Desktop `egui` + Layer Tree + Interactive Crop Boundary

#### Tujuan & Scope
Menyatukan `havex-render`, `havex-io`, `havex-domain`, dan `havex-geom` dalam aplikasi desktop `havex-app` (`eframe`/`egui` + `egui_dock`) untuk inspeksi 3D interaktif dan *crop boundary* non-destruktif.

- `havex-app`:
  - Kerangka aplikasi desktop `eframe`/`egui` + `egui_dock` (versi terkunci sesuai `DEC-011`).
  - `panels/layer_tree.rs`: daftar layer (*visibility toggle*, warna, mode tampilan mesh/wireframe/breakline/kontur/peta deviasi), serta kontrol **Crop to Boundary ON/OFF + Pick Boundary** non-destruktif terhadap *Base TIN* memakai kontrak `BoundarySelection`.
  - `panels/viewport3d.rs`: viewport 3D interaktif (orbit/pan/zoom) terhubung ke `havex-render` + *status bar* readout koordinat UTM `(E, N, Z)` presisi milimeter dari *CPU raycast* `f64` + alat ukur jarak 3D antar dua titik.
  - Import cepat DXF/CSV/`.dat` langsung ke viewport untuk inspeksi.

#### Batasan Eksplisit (DILARANG di M4.3)
- DILARANG mengimplementasikan panel *Cross-Section* 2D atau *batch section* (M5 & M6).
- DILARANG mengimplementasikan save/load `.havex/` atau `.hvxbin` (M6.1).

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-app/src/{main.rs, app.rs, state.rs, panels/viewport3d.rs, panels/layer_tree.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- **Validasi Manual:**
  - Load 5–10 layer TIN (hingga 2M segitiga/surface) pada NVIDIA RTX A2000: viewport stabil **60 FPS** tanpa *UTM floating-point jitter*.
  - Klik titik yang diketahui koordinatnya di viewport: readout `(E, N, Z)` menyimpang $< 1\text{ mm}$ dari file sumber.
  - Uji visual kontur, peta warna deviasi *overdig/underdig*, dan toggle **Crop to Boundary ON/OFF + Pick Boundary** (non-destruktif).

---

## M5 — Panel Cross-Section 2D Interaktif & Concurrency UI

### M5.1 — Engine Cross-Section Slicer `f64`

#### Tujuan & Scope
Membangun pemotong *cross-section* presisi `f64` di `havex-geom` untuk garis lurus tunggal dan polyline multi-segmen melintasi banyak surface/seam secara simultan.

- `havex-geom`:
  - `section.rs`: *cross-section slicer* berbasis `FlatBvh::query_segment_2d` untuk garis tunggal & polyline multi-segmen; menghitung *chainage* kumulatif vs elevasi `Z` presisi `f64`, menjaga celah/gap saat melintasi area kosong (tidak menyambung semu), serta menghitung ketebalan seam (`Roof`/`Floor`) pada garis potong.

#### Batasan Eksplisit (DILARANG di M5.1)
- DILARANG mengimplementasikan *batch auto-generate cross-section* per interval (masuk M6.2).
- DILARANG menulis kode UI `egui` pada tahap ini.

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{section.rs, lib.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- Unit test *cross-section slicer*: garis potong melintasi prisma/bidang miring & multi-seam (verifikasi nilai *chainage*, elevasi `Z` interpolasi, ketebalan seam, celah/gap pada area kosong, serta *UTM Translation Invariance*).

---

### M5.2 — Custom `egui::Painter` Cross-Section 2D

#### Tujuan & Scope
Membangun panel visualisasi *Cross-Section* 2D rekayasa di `havex-app` langsung di atas `egui::Painter` (bukan `egui_plot`) dan interaksi gambar garis/polyline sayatan di viewport 3D.

- `havex-app`:
  - `panels/cross_section.rs`: **Custom 2D Painter Cross-Section** dengan aspek rasio terkunci `1:1` + *vertical exaggeration* eksplisit (`1x`, `2x`, `5x`, kustom); grid *chainage* & elevasi presisi dengan label dinamis; pan/zoom 2D; crosshair inspeksi `(chainage, E, N, Z)`; arsiran zona *cut/fill*, poligon antar `Roof`/`Floor` seam, dan anotasi ketebalan seam.
  - `panels/viewport3d.rs`: interaksi menggambar garis tunggal / polyline section langsung di viewport 3D.

#### Batasan Eksplisit (DILARANG di M5.2)
- DILARANG menggunakan `egui_plot` untuk panel *cross-section*.
- DILARANG mengimplementasikan *batch section* per interval (M6.2) atau save/load proyek `.havex/` (M6.1).

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-app/src/{panels/cross_section.rs, panels/viewport3d.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- **Validasi Manual:** Tarik garis/polyline melintasi pit di viewport 3D: verifikasi profil *cross-section* 2D pada rasio `1:1` dan `5x` cocok dengan profil dari MineScape untuk koordinat garis potong yang sama.

---

### M5.3 — Panel Volume/SR/Overdig GUI & Background Worker

#### Tujuan & Scope
Menyediakan antarmuka kalkulasi Volume *Cut/Fill*, Multi-Seam SR, dan *Overdig/Underdig* di GUI serta memindahkan seluruh beban komputasi berat ke *background thread pool* agar UI tidak pernah *freeze*.

- `havex-app`:
  - `worker.rs`: infrastruktur *background worker* (`rayon` + channel status progres + `AtomicBool` *cancel token*) untuk seluruh tugas berat (import DXF >10 MB, sanitasi, CDT, volume/SR/overdig, section).
  - `panels/volume_panel.rs`: panel konfigurasi & hasil kalkulasi Volume *Cut/Fill*, Multi-Seam SR (dengan daftar pasangan `Roof`/`Floor`, SG, *recovery*, CoT, *uncovered area*, `"N/A"`), dan *Overdig/Underdig* ($\pm\tau$).

#### Batasan Eksplisit (DILARANG di M5.3)
- DILARANG mengimplementasikan save/load `.havex/` & `.hvxbin` atau ekspor DXF kontur/section lengkap (masuk M6).

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-app/src/{worker.rs, panels/volume_panel.rs, app.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- Unit test pembatalan (*cancel token*) *background job* memastikan proses berhenti bersih tanpa *panic* atau *deadlock*.
- **Validasi Manual:** Jalankan import DXF >20 MB dan kalkulasi volume Multi-Seam dari GUI: UI tetap responsif 60 FPS (bisa orbit & klik *Cancel*) dengan progress bar mulus.

---

## M6 — Produksi Harian: Persistence `.havex/`, Batch Section, Ekspor Lengkap & Packaging

### M6.1 — Persistence `.havex/` & `.hvxbin` (`zstd`)

#### Tujuan & Scope
Menyediakan penyimpanan dan pemuatan folder proyek lokal `.havex/` yang cepat, kompak, tahan *catastrophic cancellation*, dan menyimpan seluruh jejak audit (*recipe*).

- `havex-io` & `havex-domain`:
  - `hvxbin.rs`: format biner `.hvxbin` (`magic = b"HVXGEOM\0"`, `schema_version`, `geometry_kind`, `flags`, `origin_offset: [f64; 3]`, counts + payload `zstd` berisi vertex `f64` relatif terhadap `origin_offset`, `indices`, `part_offsets`, dan opsional `breaklines`) lengkap untuk semua `geometry_kind` (`TinMesh`, `PointCloud`, `StringSet`, `BoundaryPolygon`) sesuai `DEC-010`.
  - `project_io.rs`: save/load folder proyek `.havex/` (`project.json` dengan `schema_version`, metadata CRS, daftar layer, *audit recipe* lengkap, konfigurasi SR & section; `diagnostics/last_import_report.json`; `layers/*.hvxbin`).

#### Batasan Eksplisit (DILARANG di M6.1)
- DILARANG masuk ke fitur v0.2 (edit manual TIN, format khusus Havvr, offset crest/toe, bench/ramp design) atau Fase 2 (stratmodel/block model).

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-io/src/{hvxbin.rs, project_io.rs, lib.rs}`
- `crates/havex-domain/src/{project.rs, layer.rs, recipe.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- Test round-trip `.havex/` + `.hvxbin` untuk semua `geometry_kind` (bit-exact `f64` untuk vertex & indeks, penanganan error terstruktur untuk file korup, `magic` salah, dan `schema_version` tak dikenal).

---

### M6.2 — Batch Cross-Section & Ekspor DXF/CSV Lengkap

#### Tujuan & Scope
Menambahkan generator *batch cross-section* per interval, melengkapi seluruh ekspor DXF & CSV v0.1, serta menyediakan subcommand CLI `section` dan `export`.

- `havex-geom`:
  - `section.rs`: *batch auto-generate cross-section* berdasarkan *baseline* + interval jarak (mis. 25 m / 50 m) + lebar koridor/panjang sayatan tegak lurus *baseline*.
- `havex-io`:
  - `dxf_writer.rs`: ekspor DXF kontur (`LWPOLYLINE` dengan group code `38` / `3D POLYLINE`) dan *cross-section* (2D sheet *chainage-elevation* & 3D UTM), seluruh koordinat `f64` presisi minimal 6 angka di belakang koma (`DEC-005`).
  - `csv_writer.rs`: ekspor CSV titik *cross-section* (tunggal & batch) melengkapi CSV volume/SR/overdig dari M3.
- `havex-cli`:
  - `cmd_section.rs` & `cmd_export.rs`: subcommand `section` (tunggal & batch) dan `export` (DXF kontur/section, CSV).

#### Batasan Eksplisit (DILARANG di M6.2)
- DILARANG masuk ke fitur v0.2 (format khusus Havvr, desain pit) atau Fase 2.

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{section.rs}`
- `crates/havex-io/src/{dxf_writer.rs, csv_writer.rs}`
- `crates/havex-cli/src/{main.rs, cmd_section.rs, cmd_export.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- Test *batch cross-section* (jumlah sayatan, orientasi tegak lurus *baseline*, dan *chainage* sesuai interval) serta test ekspor DXF kontur/section (2D/3D) dan CSV section.

---

### M6.3 — Panel Diagnostic Report Interaktif & Packaging Windows Portable

#### Tujuan & Scope
Menyelesaikan antarmuka operasional harian di `havex-app` (panel *Diagnostic Report* interaktif & *batch section* UI) serta mempaketkan rilis portable offline Windows v0.1.

- `havex-app`:
  - `panels/diagnostics.rs`: panel *Diagnostic Report* interaktif (filter *Hard Warning* / outlier / entitas tak didukung + *zoom-to-issue* di viewport 3D).
  - `panels/batch_section.rs`: UI *batch cross-section* (input baseline, interval, lebar koridor, preview, ekspor DXF/CSV) dan menu *Save/Load* proyek `.havex/`.
- *Packaging*:
  - Build & bundling rilis Windows desktop portable offline (`havex-app.exe` + `havex-cli.exe` + konfigurasi minimal tanpa installer/internet).

#### Batasan Eksplisit (DILARANG di M6.3)
- DILARANG masuk ke fitur v0.2 (edit manual TIN, offset crest/toe, bench/ramp design) atau Fase 2 (stratmodel, drillhole, block model, geostatistik).

#### Struktur Crate / Modul yang Disentuh
- `crates/havex-app/src/{panels/diagnostics.rs, panels/batch_section.rs, app.rs}`

#### Kriteria Lolos
- **Automated Test (`cargo`):** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
- **Validasi Manual (End-to-End Offline):** Uji pada mesin Windows offline bersih (tanpa Rust toolchain): jalankan executable portable → import data `test_data/` → cek *Diagnostic Report* & *zoom-to-issue* → build TIN → hitung Multi-Seam SR & *Overdig/Underdig* → buat *batch cross-section* 50 m → simpan `.havex/` → tutup & buka ulang proyek → ekspor DXF & CSV → buka hasil DXF di MineScape/CAD untuk validasi akhir.

---

## Fondasi Pra-Edit Geometri (F1–F4)

Tahap persiapan wajib sebelum masuk ke command stack undo/redo dan fitur edit geometri interaktif (`DEC-018`). Spesifikasi detail F1–F3 berada di `docs/specs/trash-safe-mutation.md`.

### F1 — Project Trash Headless (`havex-io`)

#### Tujuan & Scope
Menyediakan *soft delete* per proyek (`.havex/trash/`) berbasis raw-chunk passthrough tanpa re-encode untuk layer/surface maupun file group utuh, lengkap dengan verifikasi SHA-256 dan proteksi *origin* UTM `f64`.

- `havex-io`:
  - `hvxgrp.rs` & `hvxsfc.rs`: tambah `extract_raw_layer`/`insert_raw_layer` dan `extract_raw_surface`/`insert_raw_surface` (bit-exact passthrough saat `origin` sama, fallback decode/re-encode jika `origin` berbeda).
  - `trash.rs`: `trash_layer`, `trash_container_file`, `list_trash`, `restore_from_trash`, `purge_trash_entry`, `empty_trash`, plus varian error terstruktur di `error.rs` dan konstanta `PROJECT_TRASH_DIR`.

#### Batasan Eksplisit (DILARANG di F1)
- DILARANG membangun command stack undo/redo, edit vertex, atau mengubah algoritma CDT/volume.
- DILARANG menyentuh UI `havex-app` atau menjalankan test terhadap `test_data/`.

#### Kriteria Lolos
- Quality Gate penuh + test suite `crates/havex-io/tests/project_trash.rs` (**T1–T9**).

---

### F2 — Safe Mutation di `havex-app`

#### Tujuan & Scope
Menutup bug laten mutasi disk di `crates/havex-app/src/state.rs` agar seluruh penulisan container aman dari konflik eksternal dan kegagalan parsial.

- Helper tunggal `safe_write_opts_for(&self, path)` untuk mengganti blok `expected_fingerprint: None` (kecuali pengecualian sah yang terdokumentasi).
- Penanganan `IoError::ExternalModificationConflict` tanpa merusak state memori.
- Balik urutan operasi delete menjadi **disk dulu → baru unload memori**.
- Rollback/pelaporan eksplisit jika hapus sumber gagal setelah target ditulis saat *move* (`transfer_*`).
- Agregasi error pada `DeleteConfirmTarget::Batch` agar tidak berhenti diam-diam di kegagalan pertama.

#### Batasan Eksplisit (DILARANG di F2)
- DILARANG membangun command stack undo/redo, edit vertex, atau mengubah `havex-geom`.

#### Kriteria Lolos
- Quality Gate penuh + test suite `crates/havex-app/tests/safe_mutation.rs` (**T10–T13**).

---

### F3 — Wiring Project Trash ke UI (`havex-app`)

#### Tujuan & Scope
Menghubungkan Project Trash ke seluruh jalur delete & transfer group internal, serta menyediakan UI pemulihan di `Project Explorer › Trash`.

- Routing `execute_delete_confirm_target` dan `transfer_*_groups_to_group_batch` ke `trash_layer` / `trash_container_file` (mengganti `std::fs::remove_file`), sambil mempertahankan perilaku memory-only & read-only untuk data external/sidecar.
- Pembaruan teks modal konfirmasi & status bar.
- Panel/section `Trash` di `panels/project_explorer.rs`: daftar item + aksi **Restore**, **Delete Permanently**, dan **Empty Trash** (dengan konfirmasi *irreversible* + eksekusi `worker.rs` untuk payload besar).

#### Batasan Eksplisit (DILARANG di F3)
- DILARANG menghubungkan `Ctrl+Z` ke operasi trash/layer (`DEC-018`) atau memulai edit geometri.

#### Kriteria Lolos
- Quality Gate penuh + test suite `crates/havex-app/tests/project_trash_ui.rs` (**T14–T17**).

---

### F4 — Prasyarat Undo Geometri (Modularisasi `state.rs` & Stable `entity_id` `.hvxgrp` v2)

#### Tujuan & Scope
Menyiapkan kebersihan struktur kode dan identitas entity stabil yang dibutuhkan oleh command stack undo/redo geometri.

- **F4.1 (`havex-app`):** Pecah `crates/havex-app/src/state.rs` (refactor murni tanpa ubah perilaku) ke `state/storage_ops.rs` dan `state/project_io.rs`.
- **F4.2 (`havex-io`):** Bump `HVXGRP_SCHEMA_VERSION` 1 → 2 dengan `entity_id: u64` monotonik per entity + `next_entity_id` di entry; reader v1 tetap didukung (assign ID berurutan saat load), penulisan selalu v2; catat sebagai `DEC-019`.

#### Batasan Eksplisit (DILARANG di F4)
- DILARANG membangun command stack undo/redo atau tool edit viewport di F4 (masuk slice E1 setelah F4 selesai).

#### Kriteria Lolos
- Quality Gate penuh; seluruh test lama lulus tanpa perubahan perilaku untuk F4.1; test round-trip v1→v2 & stabilitas `entity_id` saat delete entity tengah untuk F4.2.


---

## Analyse Tools & Feedback Console (A1–A4)

Menambah tab Ribbon **Analyse** (Point-to-Point, Polyline/Area, snap `f64` Surface/Vertex/Segment + fallback Plane Z=0, profil mengikuti surface) dan tab dock **Feedback** (console log per sesi). Spesifikasi detail berada di `docs/specs/analyse-tools.md` (sumber kebenaran untuk perilaku UI, rumus, aturan snap, dan daftar test).

### A1 — Engine Analisa & Snap `f64` (`havex-geom`)

#### Tujuan & Scope
- `measure.rs`: metrik Point-to-Point (ΔE/ΔN/ΔZ, jarak 2D/3D, bearing Grid North desimal + DMS, back bearing, grade `%`, rasio `1:n`, sudut, naik/turun), metrik polyline (panjang 2D/3D, per segmen, keliling, luas plan *shoelace*, centroid), luas permukaan TIN di dalam poligon (reuse `clip.rs`), metrik profil surface di atas `SurfaceSectionProfile` (panjang 3D, coverage, grade min/maks + chainage, rentang melewati ambang).
- `snap.rs`: `SnapIndex` grid XY untuk vertex & segmen, query kandidat terdekat ke ray dalam radius layar, Z interpolasi segmen, perpotongan ray–bidang Z=0.
- Seluruh kalkulasi di `LocalFrame` (tahan UTM besar).

#### Batasan Eksplisit (DILARANG di A1)
- DILARANG menyentuh `havex-app`, `havex-render`, atau `havex-io`.
- DILARANG mengubah perilaku `section.rs`, `raycast.rs`, `clip.rs` yang sudah ada (hanya dipakai ulang / ditambah fungsi baru).

#### Kriteria Lolos
- Quality Gate penuh + test analitik/edge case/UTM sesuai `docs/specs/analyse-tools.md` §7 (bagian geometri & snap).

---

### A2 — Feedback Console, Ribbon Analyse & Pengambilan Titik (`havex-app`)

#### Tujuan & Scope
- `PanelTab::Feedback` di node dock yang sama dengan `CrossSection`: log per sesi (timestamp, level `INFO`/`RESULT`/`WARN`/`ERROR`, filter, `Clear`, `Copy All`, auto-scroll, ring buffer 5.000, penanda error baru). Hook sekali per frame untuk perubahan `last_error`/`status_message`.
- `RibbonTab::Analyse`; tombol Measure 3D dipindah dari Home.
- Toggle snap Surface (ON) / Vertex (OFF) / Segment (OFF) + radius `px` (12); klik kiri dengan prioritas Vertex > Segmen > Surface > Plane Z=0; hotkey bare `S`/`E` sebagai pengganti klik kiri (paksa vertex/segmen); `Enter` selesai polyline, `Backspace` hapus titik terakhir, `Esc` batal.
- Marker preview hover & marker titik terkunci per jenis sumber.

#### Batasan Eksplisit (DILARANG di A2)
- DILARANG mengubah ±110 titik penulisan `last_error` (cukup hook terpusat).
- DILARANG meng-*hydrate* layer Cold demi snap.

#### Kriteria Lolos
- Quality Gate penuh + test app sesuai §7 (tab Analyse, prioritas toggle, `S`/`E`, fallback Z=0, dedup log, ring buffer).

---

### A3 — Panel Analyse & Hasil ke Feedback (`havex-app`)

#### Tujuan & Scope
- `PanelTab::Analyse`: tabel hasil P2P & polyline (salin), tabel per segmen, profil mini `egui::Painter` dengan highlight ambang grade, elevasi multi-surface, tombol **Open in Cross Section**.
- Blok `RESULT` teks siap salin ke Feedback setiap pengukuran selesai.

#### Kriteria Lolos
- Quality Gate penuh + test hasil P2P/polyline tersaji benar dan Open in Cross Section mengisi `SectionUiState.active_line`.

---

### A4 — Ekspor Hasil Analisa (`havex-app`, `havex-io` bila perlu)

#### Tujuan & Scope
- Ekspor hasil aktif ke CSV (`reports/`) dan DXF (`exports/`, garis + label) via `state.resolve_export_directory`; `Save Log…` Feedback ke `.txt` (`reports/`).

#### Kriteria Lolos
- Quality Gate penuh + test ekspor CSV/DXF sintetik (round-trip baca ulang DXF).


---

## Edit Elemen CAD `.hvxgrp` (E1–E5)

Menambah tab Ribbon **Edit** untuk edit titik, string/polyline, dan teks pada **satu layer `.hvxgrp` aktif** per edit session, bergaya grup *Elements* MineScape, dengan undo/redo in-memory yang bertahan selama jendela aplikasi terbuka (`DEC-018`, `DEC-019`, `DEC-020`). Spesifikasi detail berada di `docs/specs/edit-elements.md` (sumber kebenaran untuk perilaku tool, model ChangeSet, aturan stack, dan daftar test).

### E1 — Engine Edit `f64` & Command Stack Headless (`havex-geom`, `havex-app` headless)

#### Tujuan & Scope
- `havex-geom/src/edit.rs` (baru): translate, rotate XY, scale (base point), linear & circular array, break at point / between points, subdivide (panjang maks / N bagian), connect, continue (append vertex) — semua di `LocalFrame`.
- `havex-app/src/state/edit.rs` (baru, headless): `EntitySnapshot`, `EntityChange`, `EditChangeSet`, `EditCommandStack` (apply/undo/redo, `saved_index`, batas 200 langkah / 256 MB), alokasi `entity_id` baru dari `next_entity_id`, dan pengecekan invariant array paralel `RawImportData`.

#### Batasan Eksplisit (DILARANG di E1)
- DILARANG menyentuh UI (`panels/`, `app.rs`), `havex-render`, atau format `.hvxgrp`.
- DILARANG mengimplementasikan Extend, Drape, Project, Offset, Parallel (E4/E5).

#### Kriteria Lolos
- Quality Gate penuh + test analitik/edge case/UTM dan test command stack sesuai `docs/specs/edit-elements.md` §7.

---

### E2 — Edit Session, Ribbon Edit (Session), Undo/Redo, Save/Discard, Delete, Edit Points, Properties (`havex-app`)

#### Tujuan & Scope
- `RibbonTab::Edit` grup **Session** (`Start Edit`, `Stop Edit`, `Save Edits`, `Discard Edits`, `Undo`, `Redo`) dan grup **Snap** (reuse state snap Analyse).
- Session lock layer dirty (blokir delete/rename/move/transfer), konfirmasi saat Stop Edit / tutup proyek / tutup aplikasi.
- `Ctrl+Z`/`Ctrl+Y`/`Ctrl+Shift+Z` hanya di dalam session; stack per layer bertahan selama jendela terbuka.
- Save via `upsert_layers_into_hvxgrp` + `safe_write_opts_for`; Save Project ikut menyimpan layer dirty; penanganan `ExternalModificationConflict`.
- Tool **Edit › Edit Points** (drag/sisip/hapus vertex + snap), **Edit › Delete**, **Edit › Properties**.
- Refresh overlay GPU + `SnapIndex` + overlay seleksi hanya untuk layer yang berubah.

#### Batasan Eksplisit (DILARANG di E2)
- DILARANG mengimplementasikan tool transform/copy/break (E3) atau Extend/Drape/Project/Offset (E4/E5).

#### Kriteria Lolos
- Quality Gate penuh + test app sesuai spec §7 (session lock, Ctrl+Z di luar session, Save round-trip, konflik eksternal, undo setelah Save & Stop/Start ulang, `saved_index`, Discard).

---

### E3 — Tool Transform & Struktur String (`havex-app`)

#### Tujuan & Scope
- UI tool **Move**, **Copy › Duplicate**, **Copy › Circular**, **Rotate**, **Scale**, **Continue** (termasuk buat string/titik baru), **Connect**, **Break** (At Point / Between Points), **Subdivide** di atas engine E1, masing-masing satu `EditChangeSet`.

#### Batasan Eksplisit (DILARANG di E3)
- DILARANG mengubah engine E1 kecuali perbaikan bug dengan test; DILARANG mengimplementasikan E4/E5.

#### Kriteria Lolos
- Quality Gate penuh + test app per tool (hasil geometri benar, satu langkah undo per operasi, entity baru masuk layer aktif).

---

### E4 — Extend, Drape & Project (`havex-geom`, `havex-app`)

#### Tujuan & Scope
- Engine `extend_polyline_to`, `drape_polyline` (sisip vertex di edge TIN, reuse `slice_surface_with_bvh`), `project_to_surface`, `project_to_rl`.
- UI **Extend**, **Drape**, **Project › To RL**, **Project › To Surface** (pemilihan surface acuan; surface Cold tidak di-*hydrate* diam-diam).

#### Kriteria Lolos
- Quality Gate penuh + test analitik (extend ke garis batas, drape bidang miring Z eksak, vertex di luar surface + `WARN`) + test app.

---

### E5 — Offset & Copy › Parallel (`havex-geom`, `havex-app`)

#### Tujuan & Scope
- Engine `offset_polyline` (horizontal d kiri/kanan atau luar/dalam, opsi Δz konstan, miter dengan batas, pembuangan loop self-intersection).
- UI **Offset** (d + Δz) dan **Copy › Parallel** (d, Δz = 0).

#### Batasan Eksplisit (DILARANG di E5)
- DILARANG mengimplementasikan berm/bench/ramp (v0.2 `havex-pit`).

#### Kriteria Lolos
- Quality Gate penuh + test analitik offset persegi, L, string tertutup, UTM (jarak tegak lurus = d, tanpa loop, Δz tepat) + test app.

---

## Ribbon `Edit › Points` — Vertex Editing CAD `.hvxgrp` (P1–P4) (`DONE`)

Menambah grup **`Points`** lengkap pada `RibbonTab::Edit` (7 perintah, 12 sub-opsi) untuk pengeditan vertex polyline/polygon pada **satu layer `.hvxgrp` aktif** per edit session (`DEC-020`), lengkap dengan Global Drafting Constraints (`Ctrl+D`/`Ctrl+A`/`Ctrl+F`), Interactive Path Picking, dan Minimum Vertex Guard (`< 2` open / `< 3` closed). Spesifikasi detail berada di `docs/specs/edit-points.md`.

- **P1 (`havex-geom`, `DONE`):** `edit_points.rs` murni `f64` di `LocalFrame` (Drafting Constraints, Edit Z, Update Select ΔZ, Insert, Coincidence finders, Delete + guard, Path resolver, Move, Reverse, Reorder closed & open wrap-around, Filter 7 metode + preview indices) + `p1_edit_points.rs`.
- **P2 (`havex-app`, `DONE`):** Global Drafting Constraints HUD & guide proyeksi, grup `Points` di `RibbonTab::Edit`, serta `Move`, `Move All`, `Insert`, `Insert All` (`Q` ganti segmen, snap `S`/`E` & fallback `Z = 0.0`) + `p2_edit_points_move_insert.rs`.
- **P3 (`havex-app`, `DONE`):** Interactive Path Picking (open & closed busur pendek/panjang, klik Start 2x = 1 vertex), `Edit Z` (`Absolute`/`Relative`), `Update Select Vertices` (`Relative ΔZ`), `Delete`, `Delete Range`, dan `Delete By Number` (anotasi 1-based) + `p3_edit_points_z_delete.rs`.
- **P4 (`havex-app`, `docs/`, `DONE`):** `Reverse` (seleksi atau klik elemen), `Reorder` (closed & open wrap-around, preview arah & urutan baru, penolakan `<= 2` vertex), dan `Filter` (tool window **`Filter Vertices`** 7 metode + live preview count & highlight marker merah, penjagaan endpoint open string, Minimum Vertex Guard) + `p4_edit_points_order_filter.rs`.

---

## Ribbon `Edit › Segments` — Segment Editing CAD `.hvxgrp` (S1–S4) (`DONE`)

Menambah grup **`Segments`** lengkap pada `RibbonTab::Edit` (`Session | Elements | Points | Segments | Snap`, 5 perintah + 1 checkbox) untuk pengeditan segmen polyline/polygon pada **satu layer `.hvxgrp` aktif** per edit session (`DEC-020`), masing-masing menghasilkan 1 `EditChangeSet` atomik. Spesifikasi detail berada di `docs/specs/edit-segments.md`.

- **S1 (`havex-geom`, `DONE`):** `edit_segments.rs` murni `f64` di `LocalFrame` (`delete_polyline_segment`, `move_polyline_segment` Free/Centre/Fixed + fallback, `compute_segment_intersection_xy` + `intersect_and_trim_two_polylines` & `intersect_and_trim_same_polyline` + connect, `GradeUnit` `%`/`1:n`/`Deg` + `apply_grade_to_segment_range` + `apply_uniform_grade_to_segment_range`, `rotate_polyline_segment`) + `s1_edit_segments.rs`.
- **S2 (`havex-app`, `DONE`):** Grup `Segments` di `RibbonTab::Edit`, workflow & UI **`Delete`** (closed polygon → 1 open string, open string segmen tengah → split 2 open strings), **`Move` / `Move Centre` / `Move Fixed`** (+ Global Drafting Constraints `Ctrl+D`/`A`/`F` & snap `S`/`E`), serta **`Rotate`** 3 langkah (klik segmen → klik pivot / `Enter` midpoint → putar + HUD + input sudut) + `s2_edit_segments_delete_move_rotate.rs`.
- **S3 (`havex-app`, `DONE`):** Workflow & UI **`Intersect & Trim`** + checkbox **`Connect Intersected Segments`** (2 elemen berbeda & 2 segmen 1 elemen, ekstensi virtual, `Space Bar` toggle `Z1`/`Z2` + HUD, merge 2→1 open string dalam 1 `EditChangeSet`, penolakan segmen sejajar dengan `WARN`) + `s3_edit_segments_intersect_trim.rs`.
- **S4 (`havex-app`, `docs/`, `DONE`):** Workflow & UI **`Grade`** (Interactive Path Picking marker hijau→merah, tool window **`Grade Segments`** dengan `New Grade Value` & satuan `%`, `1:n`, `Deg (°)`, vertex luar rentang tetap pada Z asli) dan **`Uniform Grade`** (interpolasi Z linear mengikuti jarak horizontal kumulatif langsung saat klik end segmen, open string & closed polygon) + `s4_edit_segments_grade.rs`.

---

## Ribbon `Edit › Utilities` — Element Utilities CAD `.hvxgrp` (U1–U4) (`DONE`)

Menambah grup **`Utilities`** lengkap pada `RibbonTab::Edit` (`Session | Elements | Points | Segments | Utilities | Convert | Snap`, 4 perintah / 13 sub-opsi) untuk utilitas perbaikan, penghalusan, pemotongan poligon, dan pemangkasan/perpanjangan terhadap boundary pada **satu layer `.hvxgrp` aktif** per edit session (`DEC-020`), dengan boundary referensi lintas layer *visible* bersifat *read-only* dan masing-masing aksi menghasilkan 1 `EditChangeSet` atomik. Spesifikasi detail berada di `docs/specs/edit-utilities.md`.

- **U1 (`havex-geom`, `DONE`):** `edit_utilities.rs` murni `f64` di `LocalFrame` (Repair Data: duplicate points, 2D self-intersection closed/open, spikes, embayed auto + index tracking & collapse guard + manual; Smooth String: default Chaikin, uniform B-spline approximation, cubic Bezier cap `<= 4093`; Clip to Polygon: open string, closed polygon dengan hole & partisi *interior hole*, point; Set to Boundary: `SetAuto`/`TrimOnly`/`ExtendOnly`, `UseOriginalZ`/`UseBoundaryZ`, guard `<= 1000` perpotongan) + `u1_edit_utilities.rs`.
- **U2 (`havex-app`, `DONE`):** Grup `Utilities` di `RibbonTab::Edit` (mempertahankan `Elements › Extend`), `UtilitiesToolState`, tool windows & overlay merah untuk **Repair Data** (`Remove Duplicate Points`, `Remove Self-Intersections` + `Space` cycle, `Remove Embayed Sections` Auto/Manual + `Space`, `Remove Spikes` + Minimum Vertex Guard) + `u2_edit_utilities_repair.rs`.
- **U3 (`havex-app`, `DONE`):** Workflow & UI **Smooth String** (`Smooth String` + `Ctrl+O`, `Smooth Approximation`, `Smooth Line Bezier` cap `4093` + `Output Control Points`, `Update Existing`/`Create New`) dan **Clip to Polygon** (`Clip to Polygon`, `Clip Selection Set`, `Clip Fence Elements` dengan `Delete Outside`/`Delete Inside`/`Keep Both` pada open/closed/point, boundary lintas layer *read-only*, boundary layer aktif tetap utuh) + `u3_edit_utilities_smooth_clip.rs`.
- **U4 (`havex-app`, `docs/`, `DONE`):** Workflow & UI **Set to Boundary** (`Set to Boundary`, `Trim to Boundary`, `Extend to Boundary` mode `Interactive` & `All`, `Use original Z Values` vs `Use the Boundary Line Z Values`, marker lingkaran besar `v[0]`, boundary lintas layer *read-only*, `Q` ganti boundary / `Esc` keluar, guard `> 1000` perpotongan `WARN`) + `u4_edit_utilities_set_boundary.rs`.


---

## Ribbon `Home › Selection` — Seleksi, Filter, Fence, Visibilitas & Metadata CAD (SEL1–SEL4) (`DONE`)

Menambah grup **`Selection`** lengkap pada `RibbonTab::Home` (sebelah kanan `View`, sebelum `Graphics`) berisi 6 perintah utama (`Select Similar`, `Filter`, `Lasso ▾`, `Find Elements ▾`, `Hide ▾`, `Show ▾`), Dialog Box Launcher `Lasso Settings`, serta aksi layer **`Manage Metadata`**. Operasi baca & visibilitas bersifat non-destruktif per sesi, sedangkan seluruh mutasi metadata wajib berada dalam Edit Session pada 1 layer `.hvxgrp` aktif (`DEC-020`, 1 `EditChangeSet` per aksi). Spesifikasi detail berada di `docs/specs/home-selection.md`.

- **SEL1 (`havex-geom`, `havex-io`, `havex-domain`, `DONE`):** Engine seleksi murni `f64` di `LocalFrame` (`havex-geom/src/selection.rs`: `FenceMatchMode`, `filter_lasso_points_2d`, `point_matches_fence_2d`, `polyline_matches_fence_2d`, `point_matches_polygon_world_xy`, `polyline_matches_polygon_world_xy`, `wildcard_match_ci`); `EntityMetadata` (`name`, `group`, `custom`) sparse per `entity_id` di `RawImportData` & `.hvxgrp` v2 backward-compatible; `SelectionFilterSpec` & `SelectionSetSpec` `.hvxspec` (`specs/selection/`) + `sel1_selection_geom.rs` & `sel1_metadata_and_spec.rs`.
- **SEL2 (`havex-app`, `DONE`):** Grup `Selection` di `RibbonTab::Home` + `Lasso Settings`; `Lasso Selection`, `Polygon Fence`, `Polygon Element Fence` (world XY `f64`), `Clear Selection`, toggle global `Inside`/`Crossing`, `Revert to Last Selection`; `hidden_elements` per sesi, `Hide`, `Hide Layer`, `Remove Layer` (guard dirty Edit Session), `Show` (isolate), `Pick Visible` (ghost overlay abu-abu), `All Visible` + `sel2_lasso_and_visibility.rs`.
- **SEL3 (`havex-app`, `DONE`):** Dialog `Select Similar` (`Like Object/Colour/Line/Weight/Marker/Group` + `Selection Promotion` Layer/Group/All); floating non-modal `Filter` lengkap (counter, kriteria `+`/`-`, 16 aksi toolbar termasuk `Pick Element for Filter`, `Save/Load Filter` & `Save/Load Selection` `.hvxspec`, `Selection Colours On/Off`, `Selection Set Attributes` Visual Overrides per sesi, `Hide/Show/Restore`) + `sel3_similar_and_filter.rs`.
- **SEL4 (`havex-app`, `docs/`, `DONE`):** Integrasi `EntityMetadata` ke `EntitySnapshot` & `EditCommandStack` (Undo/Redo bit-exact `DEC-020`); `Find Elements ▾` (`Find by Name`/`Group`/`Metadata` read-only kapan saja + dialog `Find Elements by Metadata` & log Feedback Console); edit metadata khusus Edit Session (`Add Name Value`, `Add Group Value`, `Add Metadata`, `Manage Metadata` di context menu `Layer Tree` & `Project Explorer` dengan proteksi `Name`/`Group`, serta tampilan & edit langsung di tab `Attributes` pada `Element Details`) + `sel4_metadata_and_find.rs`.
