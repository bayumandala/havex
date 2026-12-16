# Havex — Roadmap & Spesifikasi Milestone (v0.1)

Dokumen ini memecah ruang lingkup v0.1 dari `docs/PRD_ARCHITECTURE.md` menjadi 6 milestone bertahap berbasis *vertical slice* (M1–M6) dengan pendekatan **CLI-First**:
- **M1–M3** merealisasikan Fase 1 PRD (*Headless Core & 3-Layer Verification Gate*).
- **M4–M5** merealisasikan Fase 2 PRD (*Visualisasi 3D 60 FPS & Inspeksi Interaktif*).
- **M6** merealisasikan Fase 3 PRD (*Produksi Harian, Persistence & Packaging*).

> **Aturan Disiplin:** Setiap milestone wajib memenuhi seluruh quality gate di `AGENTS.md` (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`) dan disetujui sebelum berpindah ke milestone berikutnya.

---

## M1 — Fondasi Workspace, Parser I/O & Sanitasi Deterministik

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
- **Automated Test (`cargo`):**
  - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
  - Unit test parsing DXF sintetik untuk tiap entitas (`POINT`, `LINE`, `LWPOLYLINE` + `BULGE` + `38`, `3DFACE` segitiga & quad, entitas tak didukung, file rusak/terpotong, Binary DXF).
  - Unit test parsing CSV & `.dat` (multi-delimiter, BOM, komentar, baris kosong/malformed).
  - Unit test sanitasi: duplikat XY pada koordinat UTM ($E \approx 500{,}000, N \approx 9{,}800{,}000$), konflik Z, remap breakline setelah snap, auto-split breakline bersilangan + *Hard Warning*, dan deteksi deterministik (output identik pada run berulang).
- **Validasi Manual:**
  - Jalankan `havex-cli inspect` pada sampel data DXF/CSV tambang di `test_data/` (read-only); verifikasi jumlah entitas, daftar layer, dan *Diagnostic Report* selaras dengan inspeksi manual di CAD/MineScape tanpa crash maupun *panic*.

---

## M2 — Triangulasi 2.5D CDT, Spatial Index (BVH) & Manipulasi TIN

### Tujuan & Scope
Mengubah data survei ter-sanitasi menjadi mesh TIN `f64` yang valid secara geometris, membangun *spatial index* untuk query cepat, mendukung pemotongan/filter TIN, serta mengekspor TIN ke DXF `3DFACE` untuk verifikasi visual awal.

- `havex-geom`:
  - Struktur `TinMesh` datar (`vertices: Vec<[f64; 3]>`, `triangles: Vec<[u32; 3]>`, orientasi CCW konsisten di XY, `aabb`, `breakline_edges`).
  - Triangulasi 2.5D *Constrained Delaunay Triangulation* (CDT) menggunakan predikat *robust* (Shewchuk) + *local origin shift* `f64` dengan dukungan *constraint edges* (*breaklines*).
  - *Flat* BVH 2D/3D (array kontinu ramah cache) dengan query kandidat pasangan segitiga (*overlap query*) dan query titik/segmen.
  - Operasi manipulasi TIN v0.1:
    - *Max Edge Length Filter* (2D/3D).
    - *Exact Polygon Clipping* terhadap poligon batas tertutup (memecah segitiga di tepi poligon & retriangulasi lokal secara eksak).
- `havex-io`:
  - Writer DXF ASCII `3DFACE` (R12 kompatibel MineScape) dengan presisi koordinat UTM penuh.
- `havex-domain`:
  - Penambahan `SurfaceLayer` dan `BoundaryLayer`, serta pencatatan parameter TIN (`max_edge_length`, `clip_boundary_id`) ke *recipe*.
- `havex-cli`:
  - Subcommand `build-tin` (input titik/breakline → sanitasi → CDT → filter/clip → ekspor DXF `3DFACE` + statistik mesh).

### Batasan Eksplisit (DILARANG di M2)
- DILARANG mengimplementasikan kalkulasi volume, Multi-Seam SR, atau *overdig/underdig*.
- DILARANG mengimplementasikan edit manual TIN (*edge swap*, *delete/add triangle* — masuk v0.2).
- DILARANG mengimplementasikan ekstraksi kontur, *cross-section*, atau rendering GPU/`egui`.

### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{tin.rs, cdt.rs, bvh.rs, clip.rs, predicates.rs}`
- `crates/havex-io/src/{dxf_writer.rs}`
- `crates/havex-domain/src/{layer.rs, recipe.rs}`
- `crates/havex-cli/src/{main.rs, cmd_tin.rs}`

### Kriteria Lolos
- **Automated Test (`cargo`):**
  - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
  - Test analitik & edge case: grid teratur, titik kolinear, *breaklines* berbentuk L/T/silang (pasca-sanitasi), koordinat UTM $+500{,}000\text{ E}, +9{,}800{,}000\text{ N}$ (invariansi topologi & orientasi CCW), *max edge length* membuang segitiga tepi cekung, serta *polygon clipping* menghasilkan luas 2D persis sama dengan luas poligon klip (error $< 10^{-9}$ relatif).
  - Test BVH: hasil query overlap & ray/point identik 100% dengan *brute-force* pada mesh sintetik.
  - Test round-trip DXF `3DFACE` (tulis → baca ulang → jumlah segitiga & koordinat terjaga dalam presisi target).
- **Validasi Manual:**
  - Jalankan `havex-cli build-tin` pada data survei di `test_data/` (read-only), buka file DXF `3DFACE` hasil ekspor di MineScape/CAD: pastikan *breaklines* crest/toe terkunci utuh sebagai sisi segitiga, tidak ada *bridge triangle* liar setelah *max edge length*, dan batas *clipping* rapi.

---

## M3 — Engine Volume Analitik, Multi-Seam SR & 3-Layer Verification Gate

### Tujuan & Scope
Menyelesaikan seluruh kalkulasi rekayasa tambang di core engine dan menutup Fase 1 PRD dengan kelulusan penuh *3-Layer Verification Suite* via `havex-cli`.

- `havex-geom`:
  - **Exact TIN-to-TIN Analytical Volume:** BVH candidate pair lookup + *stack-allocated* 2D convex triangle clipping (Sutherland-Hodgman di ruang lokal `f64`), *sliver cleanup* ($< 10^{-10}\text{ m}^2$), penanganan eksplisit *coplanar* (`0.0` tanpa NaN), pemotongan analitik garis *zero-cut* ($\Delta z = 0$), dan integrasi prisma segitiga eksak (diparalelkan dengan `rayon` tanpa alokasi heap di *inner loop*).
  - **Footprint Intersection & Uncovered Area:** Memisahkan dan melaporkan *uncovered area* ($\text{m}^2$) untuk **global pit** (`Topo` vs `Pit Base`) dan **per-seam** (`Roof`/`Floor` terhadap *footprint* galian).
  - **Multi-Seam Clamping & Cut-off Thickness (CoT):** Clamping `Roof`/`Floor` terhadap `Topo` & `Pit Base`; *inverted seam* ($z_{\text{floor}} > z_{\text{roof}}$) di-*clamp* tebal `0` + *warning* (beserta luas terdampak); *overlap* vertikal antar-seam divalidasi sesuai urutan stratigrafi atas ke bawah dan di-*clamp* terhadap seam di atasnya + **Hard Warning**; pemotongan analitik bidang $\Delta z = \text{CoT}$; $V_{\text{total galian}}$ murni volume *cut* ($Z_{\text{topo}} > Z_{\text{base}}$); perhitungan $V_{\text{coal}, i}$, $V_{\text{waste}}$, $T_{\text{coal}}$ (dengan $\text{SG}_i$ & *recovery* $r_i$), dan **SR (BCM/ton)** (`Option<f64>` / `"N/A"` saat $T_{\text{coal}} == 0$).
  - **Overdig / Underdig:** Evaluasi $\Delta z = Z_{\text{actual}} - Z_{\text{design}}$ terhadap toleransi vertikal $\pm\tau$, menghasilkan volume & luas zona *Overdig* ($\Delta z < -\tau$, negatif), *On-Grade* ($|\Delta z| \le \tau$), dan *Underdig* ($\Delta z > +\tau$, positif).
  - **Mode Grid (Sekunder):** Evaluator grid opsional untuk *sanity check* cepat dan data peta deviasi.
- `havex-domain`:
  - Model konfigurasi Multi-Seam SR, Overdig/Underdig, hasil laporan terstruktur, dan trait batas modul (`ElevationField`, `Sliceable`, `SpatialLayer` — hanya pada batas modul, bukan di *hot loop*).
- `havex-io`:
  - Ekspor laporan volume *Cut/Fill*, Multi-Seam SR + *uncovered area*, dan *Overdig/Underdig* ke CSV.
- `havex-cli`:
  - Subcommand `volume`, `sr`, `overdig`, dan `verify-benchmark` untuk menjalankan validasi *Golden Benchmark*.

### Batasan Eksplisit (DILARANG di M3)
- DILARANG mulai menulis kode `wgpu`, shader, atau GUI `egui` sebelum seluruh Gate M3 lolos.
- DILARANG menggunakan `dyn Trait` di dalam *hot loop* clipping atau integral volume.
- DILARANG menambahkan fitur geologi/stratmodel atau optimasi pit.

### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{volume.rs, multi_seam.rs, overdig.rs, grid_check.rs, convex_clip.rs}`
- `crates/havex-domain/src/{traits.rs, reports.rs, multi_seam.rs, recipe.rs}`
- `crates/havex-io/src/{csv_writer.rs}`
- `crates/havex-cli/src/{main.rs, cmd_volume.rs, cmd_benchmark.rs}`
- `crates/havex-geom/tests/{layer1_analytical.rs, layer2_invariants.rs}`

### Kriteria Lolos (GATE WAJIB FASE 1)
- **Automated Test (`cargo`):**
  - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
  - **Layer 1 (Analytical Ground Truth):** Prisma, limas terpancung, dua bidang miring saling potong (*zero-cut*), pemotongan bidang **CoT** ($\Delta z = \text{CoT}$), dan kasus *coplanar* → error relatif $< 10^{-6}\%$ dan tepat `0.0` pada *coplanar* tanpa `NaN`.
  - **Layer 2 (Property & Invariant Tests):** Simetri $V(A, B) = -V(B, A)$, *UTM Translation Invariance* ($+500{,}000\text{ E}, +9{,}000{,}000\text{ N}$), aditivitas sub-poligon $V(P_1 \cup P_2) = V(P_1) + V(P_2)$, dan stabilitas *sliver* ($< 10^{-10}\text{ m}^2$) → deviasi $< 10^{-9}$ relatif.
- **Validasi Manual (Golden Benchmark MineScape via `havex-cli`):**
  - **Layer 3A (Mesh `3DFACE` jadi dari `test_data/`):** Deviasi volume **$< 0.01\%$** terhadap hasil MineScape.
  - **Layer 3B (Raw survey titik + breakline dari `test_data/`):** Deviasi volume **$< 0.5\%$** terhadap hasil MineScape.
  - Verifikasi bahwa *uncovered area* terlaporkan akurat pada poligon uji yang sengaja melampaui tepi surface.

---

## M4 — Kontur, Raycast Picking & Viewport 3D 60 FPS

### Tujuan & Scope
Membangun ekstraksi kontur, *CPU raycast picking* `f64`, dan aplikasi desktop `egui` + `wgpu` dengan viewport 3D 60 FPS yang bebas *UTM jitter*.

- `havex-geom`:
  - Ekstraksi kontur (*isoline*) mayor/minor dari `TinMesh` dengan orientasi/stitching polyline konsisten.
  - *CPU raycast picking* `f64` terhadap *flat* BVH (mengembalikan koordinat `(E, N, Z)`, ID segitiga, dan layer).
- `havex-render`:
  - Pipeline `wgpu` (DX12/Vulkan) dengan *Relative-to-Center* (RTC) `f32` (pengurangan `project_origin: [f64; 3]` di CPU) dan *reverse-Z* depth buffer untuk mencegah *Z-fighting*.
  - *Spatial chunking* (32k–64k segitiga/chunk) + CPU *frustum culling*.
  - *Lazy GPU upload* & *eviction* untuk layer non-aktif.
  - Pemisahan buffer *filled mesh* (shader elevasi hypsometric, *flat/smooth shading*, peta warna deviasi *overdig/underdig*) vs buffer garis (*wireframe*, *breaklines*, kontur).
  - Kamera orbit, pan, zoom dalam ruang RTC `f64` (konversi ke matriks `f32` saat upload uniform).
- `havex-app`:
  - Kerangka aplikasi desktop `eframe`/`egui` + `egui_dock`.
  - Panel daftar layer (*visibility toggle*, warna, mode tampilan mesh/wireframe/kontur/deviasi).
  - Viewport 3D interaktif + *status bar* menampilkan koordinat UTM `(E, N, Z)` presisi milimeter dari *CPU raycast* + alat ukur jarak 3D antar dua titik.
  - Import cepat DXF/CSV/`.dat` ke viewport untuk inspeksi.

### Batasan Eksplisit (DILARANG di M4)
- DILARANG mengimplementasikan panel *Cross-Section* 2D atau *batch section* (masuk M5 & M6).
- DILARANG mengimplementasikan format simpan/muat proyek `.havex/` atau `.hvxbin` (masuk M6).
- DILARANG membaca koordinat *picking* dari *depth buffer* `f32` GPU.

### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{contour.rs, raycast.rs}`
- `crates/havex-render/src/{lib.rs, context.rs, camera.rs, chunk.rs, mesh_gpu.rs, line_gpu.rs, shaders/}`
- `crates/havex-app/src/{main.rs, app.rs, state.rs, panels/viewport3d.rs, panels/layer_tree.rs}`

### Kriteria Lolos
- **Automated Test (`cargo`):**
  - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
  - Unit test kontur pada bidang miring & kerucut analitik (elevasi setiap titik kontur persis pada interval target, panjang total sesuai analitik, lolos pada koordinat UTM besar).
  - Unit test *CPU raycast* `f64` ke BVH (hit tepat pada segitiga miring di koordinat UTM, miss di luar mesh, hit terdekat saat ada multi-surface bertumpuk).
  - Unit test *frustum culling* chunk & konversi RTC `f64` → `f32`.
- **Validasi Manual:**
  - Load 5–10 layer TIN (total hingga 2M segitiga per surface) pada NVIDIA RTX A2000: verifikasi viewport stabil **60 FPS** saat orbit/pan/zoom tanpa *floating-point jitter* pada koordinat UTM.
  - Klik titik yang diketahui koordinatnya di viewport: bandingkan readout `(E, N, Z)` dengan koordinat asli file sumber (deviasi $< 1\text{ mm}$).
  - Verifikasi visual kontur & peta warna deviasi *overdig/underdig* sesuai zona toleransi $\pm\tau$.

---

## M5 — Panel Cross-Section 2D Interaktif & Concurrency UI

### Tujuan & Scope
Menambahkan pemotongan *cross-section* 2D/3D (garis tunggal & polyline), panel visualisasi *cross-section* berbasis *custom `egui::Painter`*, antarmuka kalkulasi volume/SR di GUI, serta eksekusi *background worker* agar UI tidak pernah *freeze*.

- `havex-geom`:
  - *Cross-section slicer* untuk garis tunggal dan polyline multi-segmen (memotong banyak surface/seam secara simultan via BVH, menghitung *chainage* kumulatif vs `Z`, dan menghitung ketebalan seam pada garis potong).
- `havex-app`:
  - **Custom 2D Painter Cross-Section** (langsung di `egui::Painter`, bukan `egui_plot`):
    - Aspek rasio terkunci `1:1` serta *vertical exaggeration* eksplisit (`1x`, `2x`, `5x`, kustom).
    - Grid *chainage* & elevasi presisi dengan label dinamis, pan/zoom 2D, dan crosshair inspeksi `(chainage, E, N, Z)`.
    - Arsiran zona *cut/fill*, poligon antar `Roof`/`Floor` seam, serta anotasi ketebalan seam.
  - Interaksi gambar garis/polyline section langsung di viewport 3D.
  - Panel konfigurasi & hasil kalkulasi Volume *Cut/Fill*, Multi-Seam SR, dan *Overdig/Underdig* di GUI.
  - Infrastruktur *background worker* (`rayon` + channel status progres + `AtomicBool` *cancel token*) untuk semua tugas berat (import DXF >10 MB, sanitasi, CDT, volume, section).

### Batasan Eksplisit (DILARANG di M5)
- DILARANG mengimplementasikan *batch auto-generate cross-section* per interval (masuk M6).
- DILARANG mengimplementasikan save/load `.havex/` & `.hvxbin` atau ekspor DXF kontur/section lengkap (masuk M6).
- DILARANG menggunakan `egui_plot` untuk panel *cross-section*.

### Struktur Crate / Modul yang Disentuh
- `crates/havex-geom/src/{section.rs}`
- `crates/havex-app/src/{worker.rs, panels/cross_section.rs, panels/volume_panel.rs, panels/viewport3d.rs}`

### Kriteria Lolos
- **Automated Test (`cargo`):**
  - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
  - Unit test *cross-section slicer*: garis potong melintasi prisma/bidang miring & multi-seam (verifikasi nilai *chainage*, elevasi `Z` interpolasi, ketebalan seam, celah/gap saat melintasi area kosong, dan invariansi koordinat UTM).
  - Unit test pembatalan (*cancel token*) *background job* memastikan proses berhenti bersih tanpa *panic* atau *deadlock*.
- **Validasi Manual:**
  - Tarik garis/polyline melintasi pit di viewport 3D: verifikasi profil *cross-section* 2D pada rasio `1:1` dan `5x` cocok dengan profil dari MineScape untuk koordinat garis potong yang sama.
  - Jalankan import DXF >20 MB dan kalkulasi volume Multi-Seam dari GUI: pastikan UI tetap responsif (bisa orbit/klik *Cancel*) dan progress bar berjalan mulus.

---

## M6 — Produksi Harian: Persistence `.havex/`, Batch Section, Ekspor Lengkap & Packaging

### Tujuan & Scope
Menyelesaikan fitur operasional harian v0.1: penyimpanan proyek lokal biner terkompresi + jejak audit, *batch cross-section*, seluruh ekspor DXF/CSV, panel *Diagnostic Report* interaktif, serta *packaging* Windows portable offline.

- `havex-io` & `havex-domain`:
  - Save/Load folder proyek `.havex/`: `project.json` (dengan `schema_version`, metadata CRS, daftar layer, *audit recipe* lengkap, konfigurasi SR & section), `diagnostics/last_import_report.json`, dan `layers/*.hvxbin`.
  - Implementasi format biner `.hvxbin` (`HVXGEOM\0` header + payload `zstd`, `part_offsets` untuk `StringSet`/`BoundaryPolygon`, dan koordinat `vertices` disimpan relatif `f64` terhadap `origin_offset`) lengkap untuk semua `geometry_kind`.
  - Ekspor DXF lengkap (presisi desimal `f64` minimal 6 angka di belakang koma): kontur (`LWPOLYLINE` group code `38` / `3D POLYLINE`) dan *cross-section* (2D sheet *chainage-elevation* & 3D UTM). *(Format khusus Havvr ditunda ke v0.2.)*
  - Ekspor CSV lengkap: titik *cross-section* (tunggal & batch) melengkapi CSV volume/SR/overdig dari M3.
- `havex-geom` & `havex-app` & `havex-cli`:
  - *Batch auto-generate cross-section* berdasarkan *baseline* + interval jarak (mis. 25 m / 50 m) + lebar koridor.
  - Panel *Diagnostic Report* interaktif di UI (filter *Hard Warning* / outlier / entitas tak didukung, *zoom-to-issue* di viewport 3D).
  - *Packaging* rilis Windows desktop portable offline (`havex-app.exe` + `havex-cli.exe` + konfigurasi minimal tanpa installer/internet).

### Batasan Eksplisit (DILARANG di M6)
- DILARANG masuk ke fitur v0.2 (edit manual TIN, offset crest/toe, bench/ramp design).
- DILARANG masuk ke fitur Fase 2 (stratmodel, drillhole, block model, geostatistik).

### Struktur Crate / Modul yang Disentuh
- `crates/havex-io/src/{hvxbin.rs, project_io.rs, dxf_writer.rs, csv_writer.rs}`
- `crates/havex-geom/src/{section.rs}` (batch generator)
- `crates/havex-app/src/{panels/diagnostics.rs, panels/batch_section.rs, app.rs}`
- `crates/havex-cli/src/{cmd_section.rs, cmd_export.rs}`

### Kriteria Lolos
- **Automated Test (`cargo`):**
  - `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace` lolos 100%.
  - Test round-trip `.havex/` + `.hvxbin` untuk semua `geometry_kind` (bit-exact `f64` untuk vertex & indeks, cek penanganan file korup / `magic` salah / `schema_version` tak dikenal).
  - Test *batch cross-section* (jumlah sayatan, orientasi tegak lurus *baseline*, dan *chainage* sesuai interval).
  - Test ekspor DXF kontur & section (2D/3D) serta CSV section.
- **Validasi Manual:**
  - Uji alur kerja lengkap end-to-end pada mesin Windows offline bersih (tanpa Rust toolchain): jalankan executable portable → import data `test_data/` → cek *Diagnostic Report* & *zoom-to-issue* → build TIN → hitung Multi-Seam SR & *Overdig/Underdig* → buat *batch cross-section* 50 m → simpan `.havex/` → tutup & buka ulang proyek → ekspor DXF & CSV → buka hasil DXF di MineScape/CAD untuk validasi akhir.
