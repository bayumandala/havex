# Spec — Ribbon "Edit" › Grup "Segments" (Segment Editing CAD `.hvxgrp`)

Status: **DONE (2026-12-25)** — kelanjutan dari `docs/specs/edit-elements.md` (**E1–E5**) dan `docs/specs/edit-points.md` (**P1–P4**). Seluruh slice **S1–S4** selesai dan terverifikasi.

Referensi fungsional: MineScape 2023 *Design › Segments* (`Delete`, `Move`, `Intersect & Trim`, `Grade`, `Rotate`, dan checkbox `Connect Intersected Segments`) disesuaikan dengan arsitektur Havex (`f64`, `LocalFrame`, Edit Session 1 layer `.hvxgrp` aktif, `EditChangeSet` per aksi, `DEC-020`).

> **Prasyarat:** Slice **P1–P4** (`docs/specs/edit-points.md`) disarankan selesai terlebih dahulu karena **S2–S4** memakai ulang **Global Drafting Constraints** (`Ctrl+D`/`Ctrl+A`/`Ctrl+F` dari P2) dan **Interactive Path Picking** (dari P3).

---

## 1. Tujuan
Menyediakan grup perintah **`Segments`** di `RibbonTab::Edit` (sebelah kanan grup `Points`) untuk memodifikasi segmen polyline/polygon pada layer `.hvxgrp` yang sedang dalam Edit Session:
- 5 perintah + 1 checkbox: **Delete**, **Move** (`Move`, `Move Centre`, `Move Fixed`), **Intersect & Trim** (+ checkbox **Connect Intersected Segments**), **Grade** (`Grade`, `Uniform Grade`), dan **Rotate**.

Di luar scope: edit edge TIN `.hvxsfc`, edit lintas layer (elemen dari layer selain layer aktif diabaikan), dan mode `Keep Z Values` (geser XY) pada `Grade`.

---

## 2. Kondisi Saat Ini (Baseline E1–E5 & P1–P4)
- `RibbonTab::Edit` memiliki grup `Session | Elements | Points | Snap`. Grup **`Segments`** ditambahkan di antara `Points` dan `Snap`.
- `Edit Session` mengunci 1 layer `.hvxgrp` Hot aktif; setiap operasi menghasilkan 1 `EditChangeSet` (termasuk operasi yang memecah 1 elemen menjadi 2 elemen atau menggabung 2 elemen menjadi 1 elemen).
- **Global Drafting Constraints** (`Ctrl+D` Lock Distance 2D, `Ctrl+A` Lock Grid Azimuth XY, `Ctrl+F` Lock Z) dan snap `S`/`E` + fallback `Z = 0.0` sudah tersedia dari P2.
- **Interactive Path Picking** (klik start → jalur highlight mengikuti arah gerak mouse → klik end) sudah tersedia dari P3.

---

## 3. Aturan Global & Layout Ribbon

### 3.1 Layout Ribbon `Edit`
`Session | Elements | Points | Segments | Snap`

Isi grup **`Segments`**:
- `Delete`
- `Move ▾` → `Move`, `Move Centre`, `Move Fixed`
- `Intersect & Trim` + checkbox `Connect Intersected Segments`
- `Grade ▾` → `Grade`, `Uniform Grade`
- `Rotate`

### 3.2 Aturan Session, Undo & Constraints
- Semua perintah hanya aktif di dalam Edit Session pada **1 layer `.hvxgrp` aktif** (`DEC-020`).
- Setiap aksi selesai = **tepat 1 `EditChangeSet`** (Undo/Redo atomik, termasuk split 1→2 elemen pada `Delete` segmen tengah dan merge 2→1 elemen pada `Intersect & Trim` + `Connect Intersected Segments`).
- **Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`)** dan snap `S`/`E` (+ fallback `Z = 0.0` di ruang kosong) berlaku di `Move`, `Move Centre`, `Move Fixed`, dan `Rotate`.

---

## 4. Spesifikasi Perintah `Segments`

Semua kalkulasi geometri dilakukan dalam `f64` menggunakan `LocalFrame` (tahan koordinat UTM besar).

| # | Perintah / Sub-Opsi | Workflow & Perilaku |
|---|---|---|
| 1 | **Delete** | Klik 1 segmen pada elemen di layer aktif untuk menghapus segmen tersebut: <br>• **Closed Polygon:** otomatis dibuka menjadi **1 open string** (urutan vertex dimulai dari ujung setelah segmen yang dihapus; jumlah vertex tetap). <br>• **Open String — segmen tengah:** otomatis dipecah menjadi **2 open string terpisah** (elemen asli diperbarui menjadi potongan pertama; potongan kedua dibuat sebagai entity baru di layer aktif dengan atribut style/color/string_id sama). Jika salah satu potongan hanya punya `< 2` vertex, potongan tersebut dibuang (atau tolak jika tidak ada potongan valid `>= 2` vertex). <br>• **Open String — segmen ujung:** memotong vertex ujung yang menggantung; ditolak otomatis jika sisa `< 2` vertex. |
| 2a | **Move › Move** | Klik segmen → geser kursor ke posisi baru (snap `S`/`E`, fallback `Z = 0.0`, `Ctrl+D`/`Ctrl+A`/`Ctrl+F`) → klik kiri untuk menggeser kedua ujung segmen dengan vektor `(ΔE, ΔN, ΔZ)` yang sama. Segmen tetangga ikut menyesuaikan. |
| 2b | **Move › Move Centre** | Klik segmen → geser kursor → vektor perpindahan horizontal diproyeksikan **tegak lurus (perpendicular)** terhadap arah segmen asli (panjang & azimuth segmen tetap; mendukung `Ctrl+D` untuk jarak offset tegak lurus dan `Ctrl+F` untuk Z). |
| 2c | **Move › Move Fixed** | Klik segmen → geser kursor sejajar posisi asli sambil **mempertahankan azimuth (bearing) kedua segmen tetangganya**. Kedua ujung segmen meluncur pada garis ekstensi segmen tetangga (panjang segmen & tetangga berubah, seluruh azimuth tetap). **Fallback aman:** jika salah satu ujung tidak memiliki segmen tetangga (ujung open string) atau tetangganya sejajar/kolinear dengan segmen yang digeser (`|cross| < 1e-12`), ujung tersebut bergeser tegak lurus seperti `Move Centre`. |
| 3 | **Intersect & Trim** (+ checkbox **Connect Intersected Segments**) | Mendukung **2 elemen berbeda** maupun **2 segmen dalam 1 elemen** (di layer aktif): <br>1. Klik **segmen 1** (pada sisi/bagian yang ingin dipertahankan). <br>2. Klik **segmen 2** (pada sisi/bagian yang ingin dipertahankan). <br>3. Hitung titik potong XY kedua garis segmen (termasuk ekstensi virtual jika belum bersilangan). Jika kedua segmen sejajar/tidak berpotongan → tampilkan `WARN` dan batalkan. <br>4. Tampilkan live preview titik potong + hasil trim kedua segmen + HUD nilai `Z` aktif (`Z1` dari interpolasi/ekstrapolasi grade segmen 1 vs `Z2` dari segmen 2). <br>5. Tekan **`Space Bar`** untuk toggle antara `Z1` dan `Z2`. <br>6. Klik kiri / `Enter` untuk menerapkan trim (ujung/bagian di sisi yang dibuang dipangkas hingga tepat di titik potong baru). <br>7. Jika checkbox **`Connect Intersected Segments`** dicentang dan kedua segmen berasal dari **2 open string berbeda**, kedua string otomatis digabung menjadi **1 open string** (atribut ikut elemen pertama; elemen kedua dihapus) dalam 1 `EditChangeSet`. |
| 4a | **Grade › Grade** | 1. Pilih **start segmen** (marker hijau) → gerakkan mouse menelusuri jalur elemen (Interactive Path Picking) → klik **end segmen** (marker merah; klik segmen sama 2x untuk 1 segmen). <br>2. Form **`Grade Segments`** muncul dengan input `New Grade Value` dan dropdown satuan yang sudah berlaku di Havex: **`%` (Persen)**, **`1:n` (Rasio H:V)**, dan **`Deg (°)` (Derajat)** (positif = naik, negatif = turun). <br>3. Klik `Apply` / `Enter`: elevasi vertex awal rentang tetap sebagai jangkar; setiap vertex berikutnya dalam rentang diperbarui `Z_k = Z_{k-1} + dist_xy * slope_ratio`. **Vertex di luar rentang segmen terpilih tetap pada nilai `Z` aslinya.** |
| 4b | **Grade › Uniform Grade** | 1. Pilih **start segmen** (marker hijau) → gerakkan mouse menelusuri jalur elemen → klik **end segmen** (marker merah). <br>2. Langsung meratakan elevasi seluruh vertex perantara di antara vertex awal dan vertex akhir rentang secara linear berdasarkan proporsi jarak horizontal kumulatif, sehingga semua segmen di rentang tersebut memiliki grade seragam. Vertex di luar rentang tetap di `Z` aslinya. |
| 5 | **Rotate** | Alur 3 langkah: <br>1. Klik **segmen** yang akan diputar (segmen ter-highlight). <br>2. Klik **titik poros (pivot)** rotasi di mana saja (mendukung snap `S`/`E` ke ujung segmen atau titik lain, atau tekan **`Enter`** untuk langsung memakai **midpoint** segmen). <br>3. Gerakkan mouse untuk memutar kedua ujung segmen mengelilingi pivot (live preview segmen + segmen tetangga ikut melar + HUD sudut; mendukung `Ctrl+A` kunci sudut exact, `Ctrl+D`/`Ctrl+F`, snap `S`/`E`, serta input angka `Angle (°)` di tool window) → klik kiri / `Enter` untuk menerapkan. |

---

## 5. Arsitektur Engine Geometri (`havex-geom/src/edit_segments.rs`)

Fungsi murni `f64` tanpa dependensi UI, di-re-export dari `havex-geom/src/lib.rs`, seluruh kalkulasi menggunakan `LocalFrame`:

- **Delete Segment:**
  - `DeleteSegmentResult::{OpenedSingle(Polyline3D), SplitTwo(Polyline3D, Polyline3D), Shortened(Polyline3D)}`
  - `delete_polyline_segment(poly: &Polyline3D, segment_idx: usize) -> Result<DeleteSegmentResult, GeomError>`
- **Move Segment:**
  - `SegmentMoveMode::{Free, CentrePerpendicular, FixedAdjacentBearings}`
  - `move_polyline_segment(poly: &Polyline3D, segment_idx: usize, mode: SegmentMoveMode, reference: Vec3, target: Vec3) -> Result<Polyline3D, GeomError>`
- **Intersect & Trim:**
  - `SegmentIntersectionPreview { point_z1: Vec3, point_z2: Vec3, t1: f64, t2: f64 }`
  - `compute_segment_intersection_xy(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> Option<SegmentIntersectionPreview>`
  - `TrimKeepSide::{KeepStart, KeepEnd}`
  - `intersect_and_trim_two_polylines(poly1: &Polyline3D, seg1: usize, keep1: TrimKeepSide, poly2: &Polyline3D, seg2: usize, keep2: TrimKeepSide, use_z2: bool, connect: bool) -> Result<IntersectTrimResult, GeomError>`
  - `intersect_and_trim_same_polyline(poly: &Polyline3D, seg1: usize, keep1: TrimKeepSide, seg2: usize, keep2: TrimKeepSide, use_z2: bool) -> Result<Polyline3D, GeomError>`
- **Grade:**
  - `GradeUnit::{Percent, RatioOneToN, Degrees}`
  - `grade_value_to_slope(value: f64, unit: GradeUnit) -> Result<f64, GeomError>` (validasi `finite`, `RatioOneToN` menolak `0.0`, `Degrees` menolak `|deg| >= 90.0`)
  - `apply_grade_to_segment_range(poly: &Polyline3D, ordered_vertex_indices: &[usize], value: f64, unit: GradeUnit) -> Result<Polyline3D, GeomError>`
  - `apply_uniform_grade_to_segment_range(poly: &Polyline3D, ordered_vertex_indices: &[usize]) -> Result<Polyline3D, GeomError>`
- **Rotate Segment:**
  - `rotate_polyline_segment(poly: &Polyline3D, segment_idx: usize, pivot: Vec3, delta_rad_cw: f64) -> Result<Polyline3D, GeomError>`

---

## 6. Rencana Slice Vertikal (S1–S4)

| Slice | Crate | Isi Utama | Pengujian Wajib |
|---|---|---|---|
| **S1** | `havex-geom` | `edit_segments.rs` lengkap: `delete_polyline_segment`, `move_polyline_segment` (Free/Centre/Fixed + fallback sejajar/ujung), `compute_segment_intersection_xy` + `intersect_and_trim_*` (+ connect), `GradeUnit` (`%`, `1:n`, `Deg`) + `apply_grade_*` + `apply_uniform_grade_*`, `rotate_polyline_segment`. | Unit & synthetic analytical tests di koordinat UTM `(500_000, 9_800_000)` `< 1e-9 m`: delete polygon→open & open→2 strings, Move Fixed menjaga bearing tetangga, intersect ekstensi & toggle Z1/Z2 + connect, konversi 3 satuan grade + vertex luar tetap, rotate sekitar pivot bebas & midpoint. |
| **S2** | `havex-app` | Tambah grup **`Segments`** di `RibbonTab::Edit` (`Session \| Elements \| Points \| Segments \| Snap`); implementasi UI & workflow **`Delete`**, **`Move`**, **`Move Centre`**, **`Move Fixed`**, dan **`Rotate`** (3 langkah: klik segmen → klik pivot / `Enter` midpoint → putar + HUD + `S`/`E` + `Ctrl+D`/`A`/`F` + angle input). | Integration tests: Delete polygon→open & line→2 open strings dalam 1 `EditChangeSet` + undo/redo bit-exact; Move/Move Centre/Move Fixed + drafting constraints; Rotate pivot kustom & midpoint + undo/redo. |
| **S3** | `havex-app` | Implementasi UI & workflow **`Intersect & Trim`** + checkbox **`Connect Intersected Segments`**: klik segmen 1 (sisi dipertahankan) → klik segmen 2 (sisi dipertahankan) → preview titik potong & trim → **`Space Bar`** toggle `Z1`/`Z2` + HUD → klik/`Enter` konfirmasi (2 elemen berbeda maupun 2 segmen 1 elemen). | Integration tests: trim 2 elemen dengan `Z1` vs `Z2` (`Space Bar`), trim + `Connect Intersected Segments` (merge 2→1 dalam 1 `EditChangeSet` + undo mengembalikan 2 elemen utuh), trim 2 segmen dalam 1 elemen, segmen sejajar ditolak dengan `WARN`. |
| **S4** | `havex-app`, `docs/` | Implementasi UI & workflow **`Grade`** (`%`, `1:n`, `Deg (°)`) & **`Uniform Grade`** memakai Interactive Path Picking (marker hijau→merah); verifikasi vertex luar rentang tidak berubah; update `docs/specs/edit-segments.md` (`DONE`), `docs/PROGRESS.md`, `docs/MILESTONES.md`. | Integration tests: `Grade` 3 satuan + vertex luar tetap, `Uniform Grade` 1 segmen & multi-segmen (termasuk closed polygon), undo/redo bit-exact; Quality Gate penuh (`fmt`, `clippy`, `test --workspace`). |

---

## 7. Keputusan Terkunci (Hasil Diskusi 2026-12-25)
1. Grup **`Segments`** ditambahkan di `RibbonTab::Edit` sebelah `Points` (`Session | Elements | Points | Segments | Snap`), berjalan dalam Edit Session 1 layer `.hvxgrp` aktif (`DEC-020`).
2. `Delete` segmen: closed polygon otomatis menjadi **1 open string**; open string segmen tengah otomatis pecah menjadi **2 open string terpisah** (semua dalam 1 `EditChangeSet`).
3. `Rotate` segmen menggunakan alur 3 langkah (klik segmen → klik pivot bebas dengan snap `S`/`E` atau `Enter` untuk midpoint → putar dengan preview, angle input, serta `Ctrl+D`/`A`/`F`).
4. `Grade` mendukung 3 satuan Havex (**`%`**, **`1:n`**, **`Deg (°)`**), tanpa `Keep Z Values` (ubah Z saja), dan vertex di luar rentang operasi tetap pada Z aslinya.
5. `Intersect & Trim` memakai alur klik sisi yang dipertahankan pada segmen 1 & 2 → preview titik potong + `Space Bar` toggle `Z1`/`Z2` → klik/`Enter` konfirmasi, ditambah checkbox `Connect Intersected Segments`.
