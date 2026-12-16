# Havex — Product Requirements Document (PRD) & Technical Architecture Specification

**Status:** Final Baseline (v0.1 Spec Locked)  
**Target Domain:** Open-Pit Coal Mining (Alternatif Parsial Ringan untuk MineScape)  
**Target Platform:** Windows Desktop Offline Portable (Referensi Hardware: 64 GB RAM, NVIDIA RTX A2000 8 GB VRAM)  
**Workspace Repositori:** `E:\02_workspace\havex`

---

## 1. Visi & Tujuan Proyek

**Havex** adalah aplikasi desktop *local-first* berbasis **Rust** untuk pekerjaan *mine planning* harian pada tambang batubara terbuka (*open-pit coal mining*). Aplikasi dirancang sebagai alat rekayasa yang cepat, ringan, akurat secara matematis, dan mudah diaudit tanpa ketergantungan pada perangkat lunak tambang monolitik yang berat.

**Prinsip Utama:**
1. **Engineering-Grade Precision:** Seluruh representasi koordinat UTM dan kalkulasi geometri/volume menggunakan `f64` penuh dengan predikat geometris *robust*; koordinat GPU menggunakan *Relative-to-Center* (RTC) `f32` agar bebas *floating-point jitter*.
2. **Auditability & Determinism:** Tidak ada modifikasi data diam-diam. Setiap proses sanitasi, *clipping*, dan kalkulasi volume bersifat deterministik dan menyimpan jejak parameter (*recipe*).
3. **Zero-Overhead Architecture:** 100% Rust (`egui` + `wgpu`) untuk menghilangkan *IPC serialization overhead* saat menangani jutaan segitiga, sambil tetap menyediakan antarmuka CLI (`havex-cli`) untuk otomatisasi *batch*.
4. **Clean Extensibility:** Fondasi modular yang siap diperluas ke desain pit (v0.2) serta pemodelan geologi/stratigrafi (Fase 2) tanpa *rewrite* pada *core engine*.

---

## 2. Ruang Lingkup Produk (Scope)

### 2.1 In-Scope — Rilis v0.1 (MVP: QA/QC & Volume)
- **Import Data Terbuka:** DXF ASCII (R12–2018), CSV/ASCII XYZ fleksibel, dan preset `.dat` survei tambang.
- **Sanitasi Deterministik & Diagnostic Report:** Deteksi & penanganan terukur untuk duplikat XY, konflik Z, *breakline* saling potong, *outlier* Z, dan entitas tak didukung.
- **Pembentukan & Manipulasi TIN Terbatas:** 2.5D Constrained Delaunay Triangulation (CDT) dengan *breaklines*, *polygon clipping*, dan filter *max edge length*.
- **Inspeksi 2D/3D Interaktif:** Viewport 3D 60 FPS (*pan, zoom, orbit, layer visibility*, pewarnaan elevasi/kontur, *CPU raycast picking* `f64`), kontur elevasi, serta *Cross-Section* 2D (*custom painter* `egui`) untuk garis tunggal, polyline, dan *batch auto-generate* per interval.
- **Kalkulasi Volume & Rasio Tambang:**
  - *Cut & Fill* antar-surface (*Exact TIN-to-TIN*).
  - *Overdig / Underdig* dengan toleransi vertikal ($\pm\tau\text{ m}$) + peta warna deviasi.
  - *Stripping Ratio* (**BCM/ton**) termasuk dukungan **Multi-Seam sederhana**, *clamping* otomatis, **Cut-off Thickness (CoT)** presisi analitik, dan metrik **uncovered area ($\text{m}^2$)**.
- **Ekspor v0.1:**
  - TIN ke **DXF `3DFACE`** (kompatibel dipakai ulang di MineScape).
  - Kontur & *Cross-Section* (2D/3D) ke **DXF**.
  - Laporan volume, Multi-Seam SR, *overdig/underdig*, dan titik *cross-section* ke **CSV**.
- **Persistence & Mode Kerja:** Folder-based project (manifest JSON + biner `zstd` per layer), executable Windows portable offline, plus *headless* CLI (`havex-cli`).

### 2.2 Planned — Rilis v0.2
- Edit manual TIN (*edge swap*, *delete/add triangle*).
- Utilitas desain geometri pit dasar (*offset crest/toe*, proyeksi *bench*, dan *ramp* sederhana).

### 2.3 Out-of-Scope Fase 1 (Disiapkan Secara Arsitektural untuk Fase 2)
- Pemodelan geologi/stratigrafi penuh (*stratmodel*, *drillhole compositing*, *block model*, geostatistik).
- Pembacaan langsung format database biner *proprietary* MineScape.
- Reproyeksi otomatis antar-CRS/datum.
- *Production scheduling* & simulasi *haulage* kompleks.

### 2.4 Target Skala & KPI Performa

| Metrik | Target v0.1 |
|---|---|
| Skala titik survei | 100.000 – 1.000.000 titik |
| Skala mesh TIN | 200.000 – 2.000.000 segitiga per surface |
| Ukuran file DXF | 10 MB – 100 MB |
| Layer aktif simultan | 5 – 15 layer/surface |
| Frame rate viewport 3D | Stabil 60 FPS pada NVIDIA A2000 (8 GB VRAM) |
| Responsivitas UI | Tidak pernah *freeze* (proses berat di *background thread pool* + *cancel token*) |

---

## 3. Spesifikasi Fungsional & Domain Rekayasa Tambang

### 3.1 Konvensi Satuan & Sistem Koordinat
- **Satuan Metrik Standar:** Panjang/elevasi `m`, luas `m²`, volume `m³` / **BCM** (*Bank Cubic Meter*), massa **ton (MT)**, densitas/SG `t/m³`, Stripping Ratio **BCM/ton**.
- **CRS / UTM:** 1 project = 1 zona UTM (disimpan sebagai metadata EPSG, misalnya `EPSG:32750` / WGS84 UTM 50S). Tidak ada reproyeksi otomatis pada v0.1.

### 3.2 Metode Kalkulasi Volume & Aturan Multi-Seam
- **Metode Utama (Kunci):** **Exact TIN-to-TIN Analytical Volume** — melakukan *spatial overlay* antar pasangan segitiga TIN yang bertumpuk, *2D polygon clipping* antar proyeksi XY segitiga + batas poligon evaluasi, lalu mengintegrasikan volume prisma segitiga secara eksak (termasuk pemisahan zona *cut* dan *fill* tepat pada garis potong / *zero-cut daylight line*).
- **Mode Grid (Sekunder):** Hanya digunakan sebagai *sanity check* cepat (*optional verification*) dan pembangkit peta warna deviasi *overdig/underdig*.
- **Footprint Intersection & Uncovered Area:**
  - Kalkulasi hanya dilakukan pada area tumpang tindih valid (*footprint intersection*) antara surface atas, surface bawah, dan poligon batas (*boundary polygon*).
  - Setiap laporan volume wajib memisahkan dan mencantumkan **uncovered area ($\text{m}^2$)** untuk **global pit** (`Topo` vs `Pit Base`) dan **per-seam** (`Roof`/`Floor` terhadap *footprint* galian) agar area bolong tidak pernah lolos diam-diam.
- **Aturan Multi-Seam, Clamping & Cut-off Thickness (CoT):**
  - Pengguna dapat mendefinisikan daftar pasangan `Roof` / `Floor` untuk beberapa *seam* sekaligus (terurut dari atas ke bawah secara stratigrafi) dalam satu konfigurasi laporan.
  - Setiap pasangan `Roof` dan `Floor` wajib di-*clamp* otomatis di dalam rentang elevasi antara `Topo` dan `Pit Base`:
    $$z'_{\text{roof}} = \min(\max(z_{\text{roof}}, z_{\text{base}}), z_{\text{topo}}), \quad z'_{\text{floor}} = \min(\max(z_{\text{floor}}, z_{\text{base}}), z_{\text{topo}})$$
  - **Inverted Seam & Vertical Overlap:** Jika terjadi *inverted seam* ($z_{\text{floor}} > z_{\text{roof}}$), ketebalan di-*clamp* menjadi `0` pada area terdampak dan dicatat sebagai *warning* (beserta luas terdampak) di *Diagnostic Report*. Jika dua *seam* saling bertumpuk secara vertikal, urutan stratigrafi (atas ke bawah) divalidasi dan interval vertikal *seam* di bawah di-*clamp* terhadap *seam* di atasnya agar tidak terjadi *double-counting* batubara dan $V_{\text{waste}}$ tidak pernah negatif, disertai **Hard Warning** di diagnostik.
  - **Cut-off Thickness (CoT):** Jika $\text{CoT} > 0$, setiap prisma segitiga batubara yang melintasi ambang ketebalan $\Delta z = z'_{\text{roof}} - z'_{\text{floor}} = \text{CoT}$ wajib dipotong secara eksak sepanjang garis kontur $\Delta z = \text{CoT}$ (bukan sekadar filter berdasarkan ketebalan *centroid*). Hanya sub-poligon dengan $\Delta z \ge \text{CoT}$ yang dihitung sebagai batubara (*recoverable coal*); sisanya otomatis masuk ke komponen *waste*.
  - **Volume Total Galian, Waste (OB + Interburden) & Stripping Ratio:**
    - $V_{\text{total galian}}$ adalah **murni volume cut** ($Z_{\text{topo}} > Z_{\text{base}}$), bukan *net volume*.
    $$V_{\text{waste}} = V_{\text{total galian}} - \sum_{i=1}^{N} V_{\text{coal}, i}$$
    $$T_{\text{coal}} = \sum_{i=1}^{N} \left( V_{\text{coal}, i} \cdot \text{SG}_i \cdot r_i \right)$$
    $$\text{SR} = \frac{V_{\text{waste}}}{T_{\text{coal}}} \quad \left[\text{BCM/ton}\right]$$
    dengan $\text{SG}_i$ adalah berat jenis *seam* ke-$i$ (`t/m³`) dan $r_i \in (0, 1]$ adalah faktor *recovery* opsional (default `1.0`). Jika $T_{\text{coal}} == 0$ (atau di bawah epsilon), nilai SR disimpan sebagai `None` di struct Rust dan ditampilkan sebagai `"N/A"` di CSV/UI (bukan `NaN`/`inf`).
- **Overdig / Underdig:**
  - Membandingkan *Actual Survey Surface* terhadap *Design Surface* dengan konvensi tanda eksplisit $\Delta z = Z_{\text{actual}} - Z_{\text{design}}$ dan parameter batas toleransi vertikal $\pm\tau$ (meter).
  - Menghasilkan ringkasan volume & luas zona: *Overdig* ($\Delta z < -\tau$, negatif), *On-Grade / In-Tolerance* ($|\Delta z| \le \tau$), dan *Underdig* ($\Delta z > +\tau$, positif), serta peta warna deviasi pada viewport 3D.

### 3.3 Kontur & Cross-Section
- **Kontur:** Ekstraksi *isoline* presisi dari mesh TIN berdasarkan interval mayor/minor konfigurabel, lengkap dengan label elevasi dan ekspor ke DXF polyline 3D/2D.
- **Cross-Section:**
  - Mendukung pemotongan sepanjang garis lurus tunggal, polyline multi-segmen, dan *auto-generate batch multi-section* berdasarkan *baseline* + interval jarak (misal tiap 25 m / 50 m) dan lebar koridor/panjang sayatan.
  - Memotong seluruh surface/seam yang dipilih secara simultan, menghitung *chainage* (jarak kumulatif) vs elevasi `Z`, serta menandai ketebalan *seam* pada garis potong.

---

## 4. Arsitektur Sistem & Struktur Cargo Workspace

Workspace menggunakan struktur **6 crate** yang ramping dengan batas tanggung jawab tegas:

```mermaid
flowchart TD
    app["havex-app (egui Desktop UI)"]
    cli["havex-cli (Headless Batch & QA Runner)"]
    render["havex-render (wgpu 3D Renderer & RTC Buffers)"]
    domain["havex-domain (Project Model, Layers, Multi-Seam, Audit Recipes)"]
    io["havex-io (DXF, ASCII/CSV/.dat, Project Folder zstd Persistence)"]
    geom["havex-geom (f64 Math, Robust Predicates, CDT, BVH, Exact Volume, Slicer)"]

    app --> render
    app --> domain
    app --> io
    cli --> domain
    cli --> io
    render --> domain
    render --> geom
    domain --> geom
    io --> domain
    io --> geom
```

| Crate | Tanggung Jawab Inti |
|---|---|
| `havex-geom` | Primitif `f64` (Vec2/Vec3, AABB, Plane), predikat geometris *robust* (Shewchuk), 2.5D CDT + *breaklines*, indexed TIN mesh, *flat* BVH / R-tree, *exact polygon clipping*, integral volume TIN-to-TIN + CoT, kontur, *cross-section slicer*, *CPU raycast*. |
| `havex-io` | Parser & writer DXF ASCII, parser ASCII/CSV fleksibel + preset `.dat`, *sanitizer* deterministik + generator *Diagnostic Report*, baca/tulis folder proyek (`project.json` + biner `zstd`). |
| `havex-domain` | Model dokumen proyek (`Project`, `Layer`, `SurfaceLayer`, `StringLayer`, `BoundaryLayer`), konfigurasi Multi-Seam SR & Overdig/Underdig, *recipe* auditabilitas, serta trait batas modul (`ElevationField`, `Sliceable`, `SpatialLayer`). |
| `havex-render` | Pipeline `wgpu` (DX12/Vulkan), konversi `f64` → RTC `f32` per *spatial chunk*, *frustum culling*, *lazy GPU upload*, pemisahan buffer mesh vs wireframe/contour, kamera orbit/pan/zoom, shader elevasi & peta deviasi. |
| `havex-app` | Aplikasi desktop `egui` (`egui_dock`), manajemen layer, panel *Diagnostic Report*, *custom 2D Painter* untuk *Cross-Section*, integrasi *background worker* (`rayon`) dengan *progress & cancel token*. |
| `havex-cli` | Antarmuka baris perintah untuk menjalankan import, sanitasi, CDT, kalkulasi volume/SR, ekspor CSV/DXF, dan eksekusi *Golden Benchmark Suite* secara *headless*. |

> [!IMPORTANT]
> **Aturan Performa Trait:** Trait seperti `ElevationField`, `Sliceable`, dan `SpatialLayer` **hanya digunakan pada batas modul/orkestrasi** (misalnya registrasi layer untuk *cross-section* atau ekstensi Fase 2). Di dalam *hot loop* triangulasi CDT, *clipping*, dan integral volume, gunakan tipe konkret atau monomorfisasi generik—**dilarang menggunakan dynamic dispatch (`dyn Trait`)**.

---

## 5. Engine Geometri & Presisi UTM (`havex-geom`)

### 5.1 Representasi Data & Spatial Index
- **Indexed Mesh Datar (`f64`):**
  - `vertices: Vec<[f64; 3]>` (koordinat UTM asli)
  - `triangles: Vec<[u32; 3]>` (orientasi CCW konsisten di proyeksi XY)
  - Metadata opsional per layer: `aabb: Aabb3`, `breakline_edges: Vec<[u32; 2]>`.
- **Spatial Index:** *Flat* BVH (*Bounding Volume Hierarchy* berbasis AABB 2D/3D yang disimpan dalam array kontinu ramah *cache*) dibangun sekali setelah pembentukan/clipping TIN untuk:
  - *Candidate triangle pair lookup* saat *Exact TIN-to-TIN overlay*.
  - *Line-segment intersection* saat *cross-section* dan kontur.
  - *CPU raycast picking* (`f64`) dari viewport 3D.

### 5.2 Triangulasi 2.5D CDT & Stabilitas Numerik
- Menggunakan predikat orientasi & *incircle* eksak (`robust` / Shewchuk adaptive precision predicates) agar aman pada koordinat UTM besar (misal $E \approx 500{,}000\text{ m}, N \approx 9{,}800{,}000\text{ m}$) tanpa kehilangan presisi mantissa.
- Mendukung *constraint edges* (*breaklines* crest/toe/fault) yang wajib dipertahankan sebagai sisi segitiga TIN.
- Operasi edit TIN v0.1:
  - **Max Edge Length Filter:** Membuang segitiga dengan panjang sisi 2D/3D melebihi ambang tertentu (umumnya di tepi cekungan *convex hull*).
  - **Polygon Clipping:** Memotong mesh TIN terhadap poligon batas tertutup secara eksak (memecah segitiga yang melintasi batas dan meretriangulasi potongan lokal).

### 5.3 Stabilitas Clipping & Integral Volume
- **Local Origin Shift `f64`:** Sebelum setiap kalkulasi lokal (luas, persamaan bidang, titik potong segmen, integral volume), koordinat UTM `f64` wajib digeser relatif terhadap origin lokal untuk mencegah *catastrophic cancellation*.
- **Stack-Allocated Clipping & Sliver Cleanup:** *2D Sutherland-Hodgman convex triangle clipping* wajib menggunakan buffer stack (`[Vec2; 12]`, nol alokasi heap di *inner loop*), traversal BVH iteratif, serta *hierarchical overlay* + *early-reject* AABB 2D untuk Multi-Seam. Poligon dengan luas $< 10^{-10}\text{ m}^2$ (atau vertex kolinear di bawah epsilon) dibuang secara deterministik sebelum integrasi untuk mencegah *NaN* atau deviasi numerik.
- **Kasus Coplanar & Zero-Cut:** Dua segitiga yang memiliki elevasi identik di seluruh area tumpuk (*coplanar*) wajib menghasilkan volume `0.0` (bukan *cut* ataupun *fill*), dan area tumpang tindihnya tetap tercatat sebagai *covered area* yang valid.
- **Pemotongan Bidang $\Delta z = 0$ dan $\Delta z = \text{CoT}$:** Karena selisih elevasi $\Delta z(x, y)$ di atas poligon cembung hasil perpotongan dua segitiga bersifat linear (planar), garis potong $\Delta z = 0$ maupun $\Delta z = \text{CoT}$ adalah garis lurus tunggal yang membelah poligon cembung secara analitik dan eksak.

---

## 6. Pipeline Data, Format File & Kebijakan Sanitasi (`havex-io`)

### 6.1 Parser Input
1. **Custom Streaming Parser DXF ASCII (R12–2018):**
   - Dibangun menggunakan *custom streaming parser* berbasis `BufRead` (dilarang menggunakan crate `dxf`) demi kecepatan pada file 10–100 MB, hemat RAM, dan kontrol penuh atas diagnostik.
   - Wajib mendeteksi header Binary DXF (`AutoCAD Binary DXF`) dan mengembalikan error yang jelas.
   - Entitas didukung: `POINT`, `LINE`, `LWPOLYLINE`, `POLYLINE` (2D & 3D + `VERTEX`/`SEQEND`), `3DFACE` (3-vertex dan split otomatis quad 4-vertex menjadi 2 segitiga), beserta atribut `LAYER`.
   - **`LWPOLYLINE`:** Wajib membaca elevasi dari *group code* `38`, melakukan *tessellation* segmen lengkung (`BULGE`, *group code* `42`) dengan *chord error* default `0.05 m` (dapat dikonfigurasi), serta mendeteksi *extrusion vector* non-default (`210/220/230`, ECS vs WCS) untuk dicatat ke *Diagnostic Report*.
   - **Graceful Handling:** Entitas yang belum didukung (`INSERT`/`BLOCK`, `SPLINE`, `SOLID`, `HATCH`, dll.) **tidak boleh menyebabkan crash**; seluruh entitas tersebut dihitung dan dicatat ke *Diagnostic Report* lengkap dengan nama layer dan jumlahnya.
2. **Parser ASCII/CSV Fleksibel & Preset `.dat`:**
   - Mendukung pemetaan kolom (`X, Y, Z, Code/Layer, StringID`), multi-delimiter (koma, spasi beruntun, tab, titik koma), penanganan UTF-8 BOM & CRLF/LF, pemisah string `.dat` tambang (`0,0,0` / `END`), serta pengabaian baris komentar (`#`, `//`, `!`, dll.) dan header opsional.
   - Format `.dat` tambang diimplementasikan sebagai **preset konfigurasi** di atas parser ASCII fleksibel ini.

### 6.2 Sanitasi Deterministik & Sinkronisasi ke CDT
Setiap data mentah melewati tahapan sanitasi terurut sebelum masuk ke CDT:
1. **Filter Outlier & NaN:** Menandai nilai tidak valid atau elevasi di luar rentang wajar (konfigurabel, misal $Z \le -999$ atau $Z = 0$ bila diaktifkan) dan memindahkannya ke layer karantina error.
2. **Spatial Snap & Deduplikasi XY (Toleransi Default `0.001 m`):**
   - Titik dalam radius *snap* digabung dengan aturan agregasi Z yang dipilih pengguna (`Average`, `Min`, `Max`, atau `Flag`). Konflik Z melebihi ambang dicatat ke *Diagnostic Report*.
   - **Sinkronisasi Indeks Breakline (Wajib):** Setelah *snap*, seluruh indeks vertex pada *breakline* wajib di-*remap* ke indeks vertex hasil penggabungan, lalu segmen *zero-length* (titik awal == titik akhir) dan segmen duplikat dibuang **sebelum** masuk ke tahap CDT agar mencegah *panic* atau kegagalan penguncian *constraint edge*.
3. **Deteksi & Auto-Split Breakline Berpotongan:**
   - Pencarian segmen *breakline* yang saling berpotongan di proyeksi XY wajib menggunakan *spatial index* ($O(N \log N)$, dilarang $O(N^2)$).
   - Pada setiap titik potong XY, elevasi masing-masing segmen ($z_1, z_2$) dihitung dengan interpolasi linear, lalu nilai rata-ratanya $(z_1 + z_2)/2$ dipakai sebagai Z titik potong baru.
   - **Warning Keras:** Jika $|z_1 - z_2|$ melebihi toleransi konfigurabel, sistem tetap memakai rata-rata agar pipeline deterministik, tetapi wajib memicu **Hard Warning** dan menandai/mengkarantina titik tersebut di *Diagnostic Report* (indikasi kesalahan *digitizing* crest/toe atau geometri *overhang*).
4. **Validasi 3DFACE (Input Mesh Jadi):** Membuang *degenerate triangle* (luas $< 10^{-10}\text{ m}^2$) dan mencatat *non-manifold edge* ke *Diagnostic Report*.

### 6.3 Ekspor v0.1
- **DXF `3DFACE` (R12):** Ekspor mesh TIN hasil sanitasi/*clipping* dengan presisi desimal `f64` minimal 6 angka di belakang koma agar dapat langsung diimpor kembali ke MineScape.
- **DXF Kontur & Cross-Section:** Ekspor garis kontur (`LWPOLYLINE` dengan *group code* `38` atau `3D POLYLINE`) serta profil *cross-section* (baik koordinat 2D sheet *chainage-elevation* maupun 3D UTM), presisi minimal 6 angka di belakang koma.
- **CSV:** Laporan volume *cut/fill*, *overdig/underdig*, tabel Multi-Seam SR + *uncovered area* (global & per-seam), dan tabel titik *cross-section*.
- *(Catatan: Format integrasi khusus **Havvr** ditunda ke rilis v0.2.)*

---

## 7. Format Proyek Lokal & Jejak Audit

### 7.1 Struktur Folder Proyek (`.havex/`)
```text
project_pit_north.havex/
├── project.json              # Manifest proyek (schema_version, CRS, daftar layer, recipe audit, konfigurasi SR/section)
├── diagnostics/
│   └── last_import_report.json
└── layers/
    ├── 01_topo_202612.hvxbin # Biner geometri terkompresi zstd
    ├── 02_design_pit.hvxbin
    └── 03_seam_a_roof.hvxbin
```

### 7.2 Layout File Biner Geometri (`.hvxbin`)
Menggunakan layout *flat buffer* sederhana dengan header eksplisit tidak terkompresi diikuti payload terkompresi `zstd` (mudah diinspeksi, cepat dimuat, dan aman untuk migrasi v0.2/Fase 2):
- `magic: [u8; 8]` (`b"HVXGEOM\0"`)
- `schema_version: u32` (v1)
- `geometry_kind: u8` (`0 = TinMesh`, `1 = PointCloud`, `2 = StringSet`, `3 = BoundaryPolygon`)
- `flags: u32` (misal kompresi `zstd`, kehadiran *breaklines*)
- `origin_offset: [f64; 3]` (koordinat *origin* RTC untuk layer terkait)
- `vertex_count: u64`, `index_count: u64`, `breakline_count: u64`, `part_count: u64`
- `payload_zstd`: data *little-endian* `vertices ([f64; 3])` disimpan **relatif terhadap `origin_offset`** (mencegah *catastrophic cancellation* sekaligus siap diturunkan ke `f32` RTC untuk GPU), `indices ([u32; 3])`, `part_offsets ([u32])` (batas polyline/ring untuk `StringSet` & `BoundaryPolygon`), dan opsional `breaklines ([u32; 2])`.

### 7.3 Auditability (*Transformation Recipe*)
`project.json` menyertakan `schema_version` global dan menyimpan blok `recipe` pada setiap layer turunan:
- *Hash*/path file sumber dan *timestamp* import.
- Parameter sanitasi (*snap tolerance*, aturan agregasi Z, ambang *hard warning* breakline, *chord error* `BULGE`).
- Parameter manipulasi TIN (*max edge length*, referensi ID poligon *clipping*).
- Parameter kalkulasi volume (daftar surface/seam, SG, *recovery*, CoT, toleransi *overdig/underdig*).

---

## 8. Arsitektur Rendering 3D & UI (`havex-render`, `havex-app`)

### 8.1 Strategi Render 60 FPS pada NVIDIA A2000 (8 GB VRAM)
Untuk menangani 5–15 layer × hingga 2M segitiga secara mulus tanpa *jitter* UTM:
1. **Relative-to-Center (RTC) & Reverse-Z:** Saat menyiapkan buffer GPU, setiap vertex `f64` dikurangi `project_origin: [f64; 3]` (atau opsi RTC per-chunk untuk koridor luas) sebelum dikonversi ke `f32`. Transformasi kamera dihitung penuh dalam `f64` di ruang lokal RTC, dan *depth buffer* menggunakan *reverse-Z* untuk mencegah *Z-fighting*.
2. **Spatial Chunking & Frustum Culling:** Setiap TIN besar dipecah ke dalam *spatial chunks* (misal 32k–64k segitiga per chunk) dengan AABB lokal masing-masing. *Frustum culling* dilakukan di CPU per chunk sebelum mengeluarkan *draw call* `wgpu`.
3. **Lazy GPU Upload & Eviction:** Buffer GPU hanya dialokasikan dan diunggah untuk layer yang berstatus `visible`. Layer non-aktif dapat dilepas dari VRAM saat tekanan memori meningkat.
4. **Pemisahan Buffer Mesh vs Wireframe/Contour:** Buffer *filled triangle mesh* menggunakan *indexed buffer* + *flat normal* di *fragment shader* (`dpdx`/`dpdy`) untuk efisiensi VRAM, dan dipisahkan dari buffer garis *wireframe*, *breaklines*, dan kontur agar *toggle* visual tidak memicu pembangunan ulang buffer mesh utama.

### 8.2 Interaksi Picking 3D & Custom 2D Cross-Section
- **CPU Raycast Picking (`f64`):** Klik/hover pada viewport 3D membentuk *ray* dari matriks kamera lalu melakukan *raycast* presisi `f64` terhadap *flat* BVH di CPU (bukan membaca *depth buffer* `f32` GPU). Ini menjamin pembacaan koordinat `(E, N, Z)`, elevasi per layer, dan pengukuran jarak 3D tetap presisi milimeter.
- **Custom 2D Painter untuk Cross-Section:** Panel *cross-section* dibangun langsung menggunakan `egui::Painter` (bukan `egui_plot`) untuk memberikan kontrol penuh atas:
  - Aspek rasio terkunci `1:1` dan pengali *vertical exaggeration* eksplisit (`1x`, `2x`, `5x`, kustom).
  - Grid *chainage* (jarak) dan elevasi presisi dengan label dinamis.
  - Arsiran zona *cut/fill*, poligon antar-`Roof`/`Floor` *seam*, serta anotasi ketebalan *seam* langsung pada tampilan sayatan.

### 8.3 Concurrency & Responsivitas UI
Seluruh tugas komputasi berat (parsing DXF >10 MB, sanitasi, CDT, *Exact TIN-to-TIN*, *batch cross-section*, ekspor) dijalankan pada *background thread pool* (`rayon`) yang berkomunikasi dengan UI via *channel* berisi status progres dan `AtomicBool` *cancel token*.

---

## 9. Strategi Validasi Akurasi (3-Layer Verification Suite)

Setiap rilis dan perubahan pada `havex-geom` wajib lolos pengujian berjenjang berikut:

| Layer | Cakupan Pengujian | Kriteria Lulus (Acceptance Criteria) |
|---|---|---|
| **Layer 1 — Analytical Ground Truth** | Volume bangun analitik eksak: prisma, frustum/limas terpancung, dua bidang miring saling potong (*zero-cut line*), pemotongan bidang **CoT** ($\Delta z = \text{CoT}$), serta **kasus *coplanar*** (dua segitiga berimpit identik). | Error relatif $< 10^{-6}\%$ (dan tepat `0.0` pada kasus *coplanar* tanpa *NaN*). |
| **Layer 2 — Property & Invariant Tests** | (1) Simetri: $V(A, B) = -V(B, A)$; (2) *UTM Translation Invariance*: hasil volume identik saat seluruh koordinat digeser $+500{,}000\text{ E}, +9{,}000{,}000\text{ N}$; (3) Aditivitas sub-poligon: $V(P_1 \cup P_2) = V(P_1) + V(P_2)$; (4) Stabilitas poligon *sliver* ($< 10^{-10}\text{ m}^2$) & *coplanar*. | Seluruh properti terjaga dalam batas presisi `f64` (`< 1e-9` relatif). |
| **Layer 3A — Golden Benchmark (Mesh Jadi)** | Dataset `3DFACE` yang sudah jadi dari MineScape (menguji murni algoritma *overlay*, *clipping*, CoT, dan integral volume). | Deviasi volume **$< 0.01\%$** terhadap hasil MineScape. |
| **Layer 3B — Golden Benchmark (Raw Survey)** | Dataset titik + *breakline* mentah yang diproses dari awal (menguji alur sanitasi + CDT + integral volume). | Deviasi volume **$< 0.5\%$** terhadap hasil MineScape. |

---

## 10. Extensibility Menuju v0.2 & Fase 2

Arsitektur disiapkan agar pengembangan lanjutan bersifat **aditif** (menambah crate/tipe baru) tanpa mengubah fondasi `havex-geom`:
- **v0.2 (`havex-pit`):** Menggunakan struktur *string/polyline* `f64` dan *polygon offsetting* di `havex-geom` untuk *crest/toe offset*, proyeksi *bench*, dan *ramp*; menambah *half-edge overlay* lokal hanya pada mode *interactive TIN edit* agar *footprint* memori mesh read-only tetap minimal.
- **Fase 2 (`havex-geol`):** Modul *stratmodel*, *drillhole*, dan *block model* cukup mengimplementasikan trait batas modul (`ElevationField`, `Sliceable`, `SpatialLayer`) di `havex-domain` sehingga otomatis dapat dipotong oleh *Cross-Section Painter*, dirender oleh `havex-render`, dan disimpan menggunakan ekstensi `geometry_kind` baru di format `.hvxbin` (berkat `schema_version`).

---

## 11. Roadmap Eksekusi v0.1 (CLI-First / 3 Milestone Vertikal)

Pendekatan **CLI-First** memastikan kebenaran matematis dan akurasi rekayasa tervalidasi penuh sebelum membangun lapisan grafis 3D.

```mermaid
flowchart LR
    M1["M1: Headless Core\n(geom + io + domain + cli)\nLolos 3-Layer Verification"]
    M2["M2: Visualisasi & Inspeksi\n(render + app)\n60 FPS 3D, Kontur, Section 1x"]
    M3["M3: Produksi Harian\nBatch Section, Save/Load,\nEkspor DXF/CSV, Diagnostics"]

    M1 --> M2 --> M3
```

### Milestone 1 — Headless Core & Verification (`havex-geom`, `havex-io`, `havex-domain`, `havex-cli`)
- Setup workspace Cargo di `E:\02_workspace\havex` dengan 6 crate kerangka (fokus implementasi M1 pada 4 crate inti).
- Implementasi parser DXF ASCII (`LWPOLYLINE` + `BULGE` + `3DFACE`) dan parser ASCII/CSV fleksibel + preset `.dat`.
- Implementasi sanitasi deterministik (termasuk *snap* + *breakline vertex remap* + *hard warning* selisih Z) & *Diagnostic Report*.
- Implementasi 2.5D CDT + *breaklines*, *flat* BVH, *max edge length filter*, dan *polygon clipping*.
- Implementasi **Exact TIN-to-TIN Analytical Volume**, Multi-Seam SR (`BCM/ton`), *clamping*, analitik **CoT**, *uncovered area*, dan *overdig/underdig*.
- **Gate M1:** Seluruh **3-Layer Verification Suite** (termasuk *golden dataset* MineScape 3A `< 0.01%` dan 3B `< 0.5%`) wajib lulus via `havex-cli` dan `cargo test` sebelum mulai menulis kode `wgpu`.

### Milestone 2 — Visualisasi & Inspeksi (`havex-render`, `havex-app`)
- Pipeline `wgpu` dengan RTC `f32`, *spatial chunking* + *frustum culling*, *lazy GPU upload*, serta pemisahan buffer mesh vs wireframe/contour.
- Viewport 3D 60 FPS (orbit/pan/zoom), manajemen layer, shader elevasi, kontur, dan peta warna deviasi *overdig/underdig*.
- *CPU raycast picking* `f64` ke BVH untuk inspeksi koordinat/elevasi/jarak.
- Panel *Cross-Section* 2D menggunakan *custom `egui::Painter`* (aspek rasio 1:1 / *vertical exaggeration* terkunci, grid jarak/elevasi, anotasi ketebalan *seam*) untuk garis tunggal & polyline.

### Milestone 3 — Produksi Harian & Packaging
- *Batch auto-generate cross-section* per interval.
- *Save/Load* folder proyek (`.havex/` dengan `schema_version`, `.hvxbin` `zstd`, dan *audit recipe* per layer).
- Ekspor lengkap: DXF (`3DFACE` TIN, kontur, *cross-section* 2D/3D) dan CSV (laporan volume, Multi-Seam SR, *uncovered area*, titik *section*).
- Panel *Diagnostic Report* interaktif di UI dan *packaging* executable Windows portable offline.
