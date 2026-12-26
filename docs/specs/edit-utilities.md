# Spec — Ribbon "Edit" › Grup "Utilities" (Element Utilities CAD `.hvxgrp`)

Status: **DONE (2026-12-25)** — kelanjutan dari `docs/specs/edit-elements.md` (**E1–E5**), `docs/specs/edit-points.md` (**P1–P4**), dan `docs/specs/edit-segments.md` (**S1–S4**). Seluruh slice **U1–U4** selesai dan terverifikasi Quality Gate penuh.

Referensi fungsional: MineScape 2023 *Design › Element Utilities* (dibatasi khusus pada 4 perintah pilihan beserta seluruh sub-menunya: **Repair Data**, **Smooth String**, **Clip to Polygon**, dan **Set to Boundary**), disesuaikan dengan arsitektur Havex (`f64`, `LocalFrame`, Edit Session 1 layer `.hvxgrp` aktif, `EditChangeSet` per aksi, `DEC-020`).

> **Prasyarat:** Slice **P1–P4** dan **S1–S4** disarankan selesai terlebih dahulu agar layout `RibbonTab::Edit` (`Session | Elements | Points | Segments | Utilities | Snap`) tersusun utuh. (Slice **U1** di `havex-geom` bersifat independen.)

---

## 1. Tujuan
Menyediakan grup perintah **`Utilities`** di `RibbonTab::Edit` (sebelah kanan `Segments`, sebelum `Snap`) berisi 4 perintah (13 sub-opsi):
1. **Repair Data:** `Remove Duplicate Points`, `Remove Self-Intersections`, `Remove Embayed Sections`, `Remove Spikes`.
2. **Smooth String:** `Smooth String`, `Smooth Approximation`, `Smooth Line Bezier` (dengan opsi `Update Existing` vs `Create New`).
3. **Clip to Polygon:** `Clip to Polygon`, `Clip Selection Set`, `Clip Fence Elements` (mendukung open string, closed polygon, dan point).
4. **Set to Boundary:** `Set to Boundary`, `Trim to Boundary`, `Extend to Boundary` (mode `Interactive` & `All` + Z Settings).

Di luar scope: `Interactive Curve`, `Explode`, `Delete Duplicates` (element-level), `Relimit Length`, `Extend to Surface`, `Follow Surface`, dan `Centre Line`. Tombol `Elements › Extend` (E4) tetap dipertahankan seperti semula.

---

## 2. Aturan Global & Layout Ribbon

### 2.1 Layout Ribbon `Edit`
`Session | Elements | Points | Segments | Utilities | Snap`

Isi grup **`Utilities`**:
- `Repair Data ▾` → `Remove Duplicate Points`, `Remove Self-Intersections`, `Remove Embayed Sections`, `Remove Spikes`
- `Smooth String ▾` → `Smooth String`, `Smooth Approximation`, `Smooth Line Bezier`
- `Clip to Polygon ▾` → `Clip to Polygon`, `Clip Selection Set`, `Clip Fence Elements`
- `Set to Boundary ▾` → `Set to Boundary`, `Trim to Boundary`, `Extend to Boundary`

### 2.2 Scope Layer & Referensi Boundary
- Seluruh mutasi elemen hanya berlaku pada **1 layer `.hvxgrp` aktif** dalam Edit Session (`DEC-020`), dan setiap aksi menghasilkan **tepat 1 `EditChangeSet`** (Undo/Redo atomik).
- **Khusus boundary referensi** pada `Clip to Polygon` dan `Set to Boundary`: pengguna **boleh memilih (pick) boundary polygon/line dari layer lain yang visible** secara *read-only*, sementara elemen yang dimodifikasi tetap hanya elemen di layer aktif.
- **Minimum Vertex Guard:** Operasi perbaikan/pemotongan tetap menjaga minimum **2 vertex** (open string) dan **3 vertex** (closed polygon); fragmen hasil clip yang degeneratif (`< 2` open / `< 3` closed / luas `< 1e-10 m²`) dibuang bersih.

---

## 3. Spesifikasi 4 Perintah (13 Sub-Opsi)

Semua kalkulasi geometri dilakukan dalam `f64` menggunakan `LocalFrame` (tahan koordinat UTM besar).

### 3.1 Repair Data
| Sub-Opsi | Workflow & Perilaku |
|---|---|
| **Remove Duplicate Points** | Menghapus vertex duplikat **berurutan** (*consecutive duplicate vertices* dalam toleransi default `1e-6 m`) pada elemen terpilih (atau klik elemen satu per satu, `Esc`/`Q` keluar). Terkena Minimum Vertex Guard. |
| **Remove Self-Intersections** | Mendeteksi self-intersection berdasarkan proyeksi **2D XY** (tidak harus berpotongan di Z). <br>• **Closed Polygon:** pecah pada titik self-intersection; tekan **`Space Bar`** untuk cycle highlight bagian/loop yang akan dipertahankan → klik / `Enter` / `Q` untuk menyimpan bagian tersebut dan membuang sisanya. <br>• **Open String:** buang loop self-intersection dan sambungkan pada titik potong (interpolasi Z dari segmen awal). |
| **Remove Embayed Sections** | Menghapus lekukan/cekungan bentuk teluk (*bay-shaped deviation*) pada line atau polygon. Tool window menyediakan 2 mode: <br>• **`Automatic`:** parameter **`Max Neck Width (m)`** (lebar maksimum leher teluk yang dianggap embayed) + checkbox opsional **`Remove Spikes`** dengan **`Angle (°)`** (dijalankan lebih dulu sebelum deteksi embayed). Tampilkan **live preview merah** bagian yang akan dihapus di viewport sebelum klik `Apply`. <br>• **`Manual`:** klik Start & End point pada elemen → tekan **`Space Bar`** untuk cycle sisi/area yang akan dihapus (highlight merah) → klik / `Enter` / `Q` untuk menerapkan. |
| **Remove Spikes** | Tool window **`Remove Spikes`**: input **`Max Spike Angle (°)`** (default `20°`). Semua vertex dengan sudut dalam `< angle` di-highlight **live preview merah** di viewport; klik `Apply` untuk menghapus spike tersebut (iteratif jika penghapusan memunculkan spike baru, tetap menjaga Minimum Vertex Guard). |

### 3.2 Smooth String
Ketiga sub-opsi menyediakan pilihan output di tool window: **`Update Existing`** (mengganti geometri elemen asli dalam 1 `EditChangeSet`) atau **`Create New`** (membuat elemen baru di layer aktif dengan atribut style/color/string_id sama, elemen asli tetap utuh).

| Sub-Opsi | Workflow & Perilaku |
|---|---|
| **Smooth String** | Penghalusan cepat tanpa parameter sampling factor (algoritma Chaikin / Catmull-Rom default; ujung open string tetap terjaga, Z terinterpolasi halus). Dapat dipicu dari menu maupun shortcut `Ctrl+O` saat elemen terseleksi di Edit Session. |
| **Smooth Approximation** | Tool window **`Smooth Approximation`**: input **`Sampling Factor`** (default `5` atau `10`, `>= 1`). Menghasilkan kurva halus dengan target jumlah titik $\approx \text{len} \times \text{Sampling Factor}$ (B-Spline / Catmull-Rom uniform resampling), plus pilihan `Update Existing` / `Create New`. |
| **Smooth Line Bezier** | Tool window **`Smooth Line Bezier`**: membangun kurva Bezier kubik yang **melewati seluruh vertex asli** (proportional subdivision): <br>• **`Bezier Sample Factor`** (default `6.0`, rekomendasi `< 10.0`): menentukan jarak titik kontrol yang ditempatkan tegak lurus *angle bisector* tiap pasangan segmen (`10.0` = setengah panjang segmen terpendek di sekitarnya). <br>• **`Vertex Multiplier`** (default `20`, rekomendasi `<= 20`): jumlah titik sisipan per segmen asli. Jika total vertex hasil melampaui **4.093**, multiplier diturunkan otomatis agar total vertex `<= 4.093`. <br>• Checkbox **`Output Control Points`**: jika dicentang, tampilkan preview titik kontrol (dan simpan sebagai titik bantu jika diminta). <br>• Pilihan `Update Existing` / `Create New`. |

### 3.3 Clip to Polygon
Berlaku untuk **open string**, **closed polygon**, dan **point** di layer aktif. Boundary polygon pemotong boleh dipilih dari **layer mana saja yang visible** (*read-only*). Ketiganya memiliki 3 mode kontrol:
- **`Delete Outside`:** pertahankan bagian di **dalam** boundary polygon; buang bagian luar.
- **`Delete Inside`:** pertahankan bagian di **luar** boundary polygon; buang bagian dalam.
- **`Keep Both`:** potong elemen tepat di tepi boundary polygon; pertahankan bagian dalam maupun luar sebagai elemen terpisah (elemen baru mewarisi atribut style/color/string_id).

| Sub-Opsi | Target Elemen yang Di-Clip (di Layer Aktif) |
|---|---|
| **Clip to Polygon** | **Seluruh elemen** di layer aktif (elemen boundary itu sendiri tidak ikut terhapus bila berada di layer aktif). |
| **Clip Selection Set** | **Hanya elemen yang sedang terseleksi** di layer aktif. |
| **Clip Fence Elements** | **Hanya elemen di layer aktif yang memotong atau berada di dalam** boundary polygon (elemen yang sepenuhnya di luar tidak disentuh/tidak dihapus meski mode `Delete Outside`). |

### 3.4 Set to Boundary
Boundary referensi (line atau polygon) boleh dipilih dari **layer mana saja yang visible** (*read-only*). Elemen target yang dimodifikasi hanya open string di layer aktif. Setiap operasi mendukung:
- **Mode `Interactive`:** pilih boundary → klik segmen/sisi elemen satu per satu (`Q` untuk ganti boundary, `Esc` keluar).
- **Mode `All`:** pilih boundary → pilih banyak elemen (`Shift` tambah / `Ctrl` kurangi atau box select) → klik sisi (sisi 1 dekat vertex awal atau sisi 2 dekat vertex akhir; vertex pertama ditandai lingkaran lebih besar) → semua elemen terpilih diproses serempak dalam 1 `EditChangeSet`.
- **Z Settings:**
  - **`Use original Z Values`:** Z titik potong mengikuti interpolasi/ekstrapolasi grade segmen elemen yang dimodifikasi.
  - **`Use the Boundary Line Z Values`:** Z titik potong mengambil elevasi Z dari garis boundary pada titik perpotongan.
- Batas aman: tolak dengan `WARN` jika satu elemen menghasilkan `> 1000` perpotongan terhadap boundary.

| Sub-Opsi | Perilaku |
|---|---|
| **Set to Boundary** | Otomatis **Trim** jika sisi segmen yang dipilih memotong boundary; otomatis **Extend** jika belum memotong dan arah sisi tersebut menghadap boundary (jika menghadap menjauh, tidak berubah + `INFO`). |
| **Trim to Boundary** | Khusus **Trim** sisi segmen yang memotong boundary (tidak pernah extend). |
| **Extend to Boundary** | Khusus **Extend** dari segmen ujung terdekat menuju boundary jika belum memotong (tidak pernah trim). |

---

## 4. Arsitektur Engine Geometri (`havex-geom/src/edit_utilities.rs`)

Fungsi murni `f64` tanpa dependensi UI, di-re-export dari `havex-geom/src/lib.rs`, seluruh kalkulasi menggunakan `LocalFrame`:

- **Repair Data:**
  - `remove_duplicate_points(poly: &Polyline3D, tolerance: f64) -> Result<(Polyline3D, usize), GeomError>`
  - `SelfIntersectionCandidate { kept_polygon: Polyline3D, intersection_point: Vec3 }`
  - `find_self_intersection_candidates(poly: &Polyline3D) -> Vec<SelfIntersectionCandidate>`
  - `remove_open_string_self_intersections(poly: &Polyline3D) -> Result<(Polyline3D, usize), GeomError>`
  - `identify_spike_indices(poly: &Polyline3D, max_angle_deg: f64) -> Result<Vec<usize>, GeomError>`
  - `remove_spikes(poly: &Polyline3D, max_angle_deg: f64) -> Result<(Polyline3D, usize), GeomError>`
  - `EmbayedRegion { removed_indices: Vec<usize>, start_idx: usize, end_idx: usize }`
  - `detect_embayed_sections(poly: &Polyline3D, max_neck_width: f64, remove_spikes_angle_deg: Option<f64>) -> Result<Vec<EmbayedRegion>, GeomError>`
  - `remove_embayed_sections_auto(poly: &Polyline3D, max_neck_width: f64, remove_spikes_angle_deg: Option<f64>) -> Result<(Polyline3D, usize), GeomError>`
  - `remove_embayed_section_manual(poly: &Polyline3D, start_idx: usize, end_idx: usize, keep_alternate: bool) -> Result<Polyline3D, GeomError>`
- **Smooth String:**
  - `smooth_string_default(poly: &Polyline3D) -> Result<Polyline3D, GeomError>`
  - `smooth_approximation(poly: &Polyline3D, sampling_factor: f64) -> Result<Polyline3D, GeomError>`
  - `BezierSmoothResult { polyline: Polyline3D, control_points: Vec<Vec3>, effective_multiplier: usize }`
  - `smooth_line_bezier(poly: &Polyline3D, sample_factor: f64, vertex_multiplier: usize) -> Result<BezierSmoothResult, GeomError>` (hard cap `<= 4093` vertices)
- **Clip to Polygon:**
  - `ClipPolygonMode::{DeleteOutside, DeleteInside, KeepBoth}`
  - `ClipScope::{AllElements, SelectionSet, FenceElements}`
  - `clip_polyline_to_polygon_2d(poly: &Polyline3D, boundary: &BoundaryPolygon, mode: ClipPolygonMode) -> Result<Vec<Polyline3D>, GeomError>` (mendukung open string & closed polygon, Z terinterpolasi linear di titik potong)
  - `clip_point_to_polygon_2d(point: Vec3, boundary: &BoundaryPolygon, mode: ClipPolygonMode) -> bool`
- **Set to Boundary:**
  - `BoundaryZMode::{UseOriginalZ, UseBoundaryZ}`
  - `SetBoundaryOp::{SetAuto, TrimOnly, ExtendOnly}`
  - `PolylineSide::{StartSide, EndSide}`
  - `set_polyline_to_boundary(poly: &Polyline3D, boundary: &Polyline3D, side: PolylineSide, op: SetBoundaryOp, z_mode: BoundaryZMode) -> Result<Option<Polyline3D>, GeomError>`

---

## 5. Rencana Slice Vertikal (U1–U4)

| Slice | Crate | Isi Utama | Pengujian Wajib |
|---|---|---|---|
| **U1** | `havex-geom` | `edit_utilities.rs` lengkap: Repair Data (duplicate, self-intersection 2D, spikes, embayed auto & manual), Smooth String (default, approximation, Bezier + cap 4093), Clip to Polygon (open string, closed polygon, point; 3 mode), Set to Boundary (Set/Trim/Extend + 2 Z mode). | Unit & synthetic analytical tests di koordinat UTM `(500_000, 9_800_000)` `< 1e-9 m`: semua 4 kategori, cap 4093 Bezier, clip string/polygon/point pada 3 mode, Set/Trim/Extend + Z original vs boundary, tanpa `.unwrap()` di kode produksi. |
| **U2** | `havex-app` | Tambah grup **`Utilities`** di `RibbonTab::Edit`; implementasi penuh **Repair Data** (`Remove Duplicate Points`, `Remove Self-Intersections` + `Space` cycle, `Remove Embayed Sections` Auto [Max Neck Width + Remove Spikes + live preview merah] & Manual [Start→End + `Space` cycle], `Remove Spikes` + live preview merah). | Integration tests: keempat sub-opsi Repair Data, `Space` cycle candidate pada polygon self-intersection & manual embayed, live preview count = hasil apply, 1 `EditChangeSet` + undo/redo bit-exact. |
| **U3** | `havex-app` | Implementasi penuh **Smooth String** (`Smooth String` + `Ctrl+O`, `Smooth Approximation`, `Smooth Line Bezier` + `Output Control Points`, semua dengan opsi **`Update Existing` vs `Create New`**) dan **Clip to Polygon** (`Clip to Polygon`, `Clip Selection Set`, `Clip Fence Elements` dengan `Delete Outside`/`Inside`/`Keep Both`, boundary pick lintas layer visible read-only). | Integration tests: `Update Existing` vs `Create New` di Smooth, cap 4093 Bezier, ketiga scope Clip pada open string + closed polygon + point, boundary lintas layer tidak ikut berubah, undo/redo bit-exact. |
| **U4** | `havex-app`, `docs/` | Implementasi penuh **Set to Boundary** (`Set to Boundary`, `Trim to Boundary`, `Extend to Boundary` dengan mode `Interactive` & `All`, boundary lintas layer read-only, marker vertex awal, Z Settings `Original` vs `Boundary`, `Q` ganti boundary / `Esc` keluar); update `docs/specs/edit-utilities.md` (`DONE`), `docs/PROGRESS.md`, `docs/MILESTONES.md`. | Integration tests: Set/Trim/Extend Interactive & All, Z original vs Z boundary, boundary dari layer lain (read-only), undo/redo bit-exact, Quality Gate penuh (`fmt`, `clippy`, `test --workspace`). |

---

## 6. Keputusan Terkunci (Hasil Diskusi 2026-12-25)
1. Grup **`Utilities`** ditambahkan di `RibbonTab::Edit` (`Session | Elements | Points | Segments | Utilities | Snap`) berisi khusus 4 perintah pilihan (`Repair Data`, `Smooth String`, `Clip to Polygon`, `Set to Boundary`) beserta 13 sub-opsinya.
2. Boundary referensi untuk `Clip to Polygon` dan `Set to Boundary` boleh di-pick dari **layer lain yang visible** (*read-only*), sementara mutasi tetap hanya pada **1 layer `.hvxgrp` aktif** (`DEC-020`).
3. `Clip to Polygon` menangani **open string**, **closed polygon**, dan **point**.
4. `Remove Embayed Sections` mode `Automatic` menggunakan parameter `Max Neck Width (m)` + opsional `Remove Spikes < Angle°` dengan live preview merah sebelum `Apply`.
5. `Elements › Extend` (E4) tetap dipertahankan; `Utilities › Set to Boundary` menjadi versi lengkapnya.
6. `Smooth String` (ketiga sub-opsi) menyediakan pilihan **`Update Existing`** vs **`Create New`**.
