# Spec — Ribbon "Edit" › Grup "Points" (Vertex Editing CAD `.hvxgrp`)

Status: **DONE (2026-12-25)** — kelanjutan dari `docs/specs/edit-elements.md` (slice **E1–E5**). Seluruh slice **P1–P4** selesai dan terverifikasi Quality Gate penuh.

Referensi fungsional: MineScape 2023 *Design › Points* (`Edit Z`, `Insert`, `Delete`, `Move`, `Reverse`, `Reorder`, `Filter`) disesuaikan dengan arsitektur Havex (`f64`, `LocalFrame`, Edit Session 1 layer `.hvxgrp` aktif, `EditChangeSet` per aksi, `DEC-020`).

---

## 1. Tujuan
Menyediakan grup perintah **`Points`** yang lengkap di `RibbonTab::Edit` (menggantikan tombol toggle `Edit Points` lama di grup `Elements`) untuk mengedit vertex elemen polyline/polygon pada layer `.hvxgrp` yang sedang dalam Edit Session, lengkap dengan:
- 7 perintah (12 sub-opsi): **Edit Z** (`Edit Z`, `Update Select Vertices`), **Insert** (`Insert`, `Insert All`), **Delete** (`Delete`, `Delete Range`, `Delete By Number`), **Move** (`Move`, `Move All`), **Reverse**, **Reorder**, dan **Filter**.
- **Global Drafting Constraints** saat menggeser/menempatkan titik: `Ctrl+D` (Lock Distance 2D), `Ctrl+A` (Lock Grid Azimuth XY), dan `Ctrl+F` (Lock Z Elevation).
- **Interactive Path Picking** untuk pemilihan rentang vertex yang mengikuti arah gerak mouse menyusuri elemen.

Di luar scope: edit vertex TIN `.hvxsfc`, edit lintas layer (elemen dari layer selain layer aktif diabaikan), dan penghapusan elemen utuh via tool `Points` (tetap menggunakan `Elements › Delete`).

---

## 2. Kondisi Saat Ini (Baseline E1–E5)
- `RawImportData` menyimpan `strings.polylines: Vec<Polyline3D>` sinkron 1:1 dengan `entity_ids.polyline_ids` dan `polyline_styles` (`DEC-019`).
- `Edit Session` aktif pada 1 layer `.hvxgrp` Hot (`state/edit_session.rs`), setiap aksi menghasilkan 1 `EditChangeSet` (`state/edit.rs`, `DEC-020`).
- `RibbonTab::Edit` di `crates/havex-app/src/panels/ribbon.rs` saat ini memiliki 3 grup: `Session`, `Elements` (masih memuat 1 tombol `Edit Points` dari E2), dan `Snap`.
- `SnapIndex` (`havex-geom/src/snap.rs`) mendukung snap Vertex/Segment (`E`), Surface (`S`), dan fallback `intersect_ray_plane_z0` (Plane `Z = 0.0`).
- `havex-geom/src/edit.rs` sudah menyediakan fungsi geometri E1–E5 dalam `LocalFrame` `f64`.

---

## 3. Aturan Global & Interaksi

### 3.1 Scope Layer & Undo/Redo
- Semua tool `Points` hanya aktif saat **Edit Session aktif** pada 1 layer `.hvxgrp` Hot.
- Operasi multi-elemen (`Insert All`, `Move All`) hanya memindai dan memodifikasi elemen **di dalam layer aktif saja**.
- Setiap aksi yang selesai menghasilkan **tepat 1 `EditChangeSet`** sehingga `Ctrl+Z` / `Ctrl+Y` membatalkan/mengulang seluruh perubahan (termasuk multi-elemen pada `Insert All` / `Move All`) secara atomik.
- Setelah apply/revert, lakukan refresh GPU overlay layer aktif + reset `SnapIndex` layer aktif + sinkron seleksi (sesuai pola E2–E5).

### 3.2 Penempatan Titik, Snap & Fallback `Z = 0.0`
- Saat menggeser atau menempatkan vertex (`Move`, `Move All`, `Insert`, `Insert All`):
  - Snap mengikuti pengaturan global `S` (Surface) dan `E` (Element: Vertex/Segment).
  - Jika klik di ruang kosong (tidak kena snap `S`/`E`) dan `Ctrl+F` tidak aktif, posisi jatuh ke bidang horizontal **`Z = 0.0`** (`intersect_ray_plane_z0`).

### 3.3 Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`)
Berlaku **global** pada semua tool yang sedang menggeser atau menempatkan titik (bukan hanya `Move`, melainkan juga `Move All`, `Insert`, `Insert All`, serta dapat dipakai ulang oleh tool penempatan titik lain).
- **Guard fokus:** Shortcut `Ctrl+D`, `Ctrl+A`, `Ctrl+F` hanya aktif ketika tidak sedang mengetik di widget text input (`!ctx.wants_keyboard_input()`), agar `Ctrl+A` tidak bentrok dengan select-all teks.
- **`Ctrl+D` — Lock Horizontal Distance (2D XY):**
  - Mengunci jarak horizontal $d = \sqrt{\Delta E^2 + \Delta N^2}$ dari **titik referensi** (posisi awal vertex untuk `Move`/`Move All`; titik klik segmen/anchor untuk `Insert`/`Insert All`).
  - Memunculkan/memfokuskan input numerik jarak (default terisi jarak kursor saat ini), tekan `Enter` untuk mengunci nilai. Saat terkunci, titik hasil proyeksi selalu berada pada lingkaran berjari-jari $d$ dari titik referensi.
- **`Ctrl+A` — Lock XY Angle (Grid Azimuth):**
  - Mengunci arah horizontal memakai konvensi **Grid Azimuth** (`0° = Utara/+Y`, `90° = Timur/+X`, searah jarum jam, konsisten dengan tab `Analyse`).
  - Memunculkan/memfokuskan input sudut derajat, tekan `Enter` untuk mengunci. Saat terkunci, titik hasil diproyeksikan ke garis sinar dari titik referensi pada azimuth tersebut.
  - Jika `Ctrl+D` dan `Ctrl+A` aktif bersamaan, posisi $(E, N)$ ditentukan secara unik:
    $$E = E_{\text{ref}} + d \sin(\theta), \quad N = N_{\text{ref}} + d \cos(\theta)$$
- **`Ctrl+F` — Lock Elevation (Fixed Z):**
  - Mengunci elevasi `Z` ke nilai RL tertentu.
  - Default terisi nilai `Z` asli vertex/titik referensi agar pengguna cukup tekan `Enter` bila ingin mempertahankan elevasi lama, atau mengetik angka RL baru lalu `Enter`.
  - Menimpa `Z` dari ruang kosong maupun snap selama lock aktif.
- **Toggle / Reset:** Menekan ulang shortcut yang sedang aktif atau menekan `Esc` saat input terbuka melepas lock tersebut. Saat tool selesai atau berpindah tool, seluruh lock direset otomatis.
- **Visualisasi HUD:** Tampilkan badge/indicator kecil di viewport atau tool window ketika satu atau lebih constraint aktif (`D: 15.000 m | Az: 45.00° | Z: 120.500 m`) beserta garis bantu proyeksi.

### 3.4 Interactive Path Picking (`Delete Range`, `Update Select Vertices`)
Saat memilih rentang vertex pada sebuah polyline/polygon:
1. Pengguna mengklik **Start vertex** (`v_start`). Marker hijau ditampilkan pada `v_start`.
2. Saat mouse bergerak di sekitar elemen, sistem melacak vertex terdekat di elemen yang sama dan **mengikuti arah gerak mouse** menyusuri segmen elemen dari `v_start` hingga vertex di bawah kursor (`v_hover`):
   - Pada **open string**: jalur unik antara `v_start` dan `v_hover` (maju atau mundur).
   - Pada **closed polygon**: arah putar (`+1` atau `-1`) ditentukan oleh arah gerak mouse meninggalkan `v_start` dan dipertahankan secara kumulatif saat mouse terus menyusuri keliling polygon, sehingga pengguna bisa memilih busur pendek maupun busur panjang secara alami tanpa melompat ke sisi sebaliknya.
3. Seluruh segmen dan vertex dalam rentang aktif di-highlight secara live di viewport.
4. Klik kiri pada **End vertex** (`v_end`) mengunci rentang pilihan. Klik `v_start` dua kali berturut-turut memilih **1 vertex saja** (`[v_start]`).

### 3.5 Minimum Vertex Guard
- Operasi pengurangan vertex (`Delete`, `Delete Range`, `Delete By Number`, `Filter`) wajib menjaga jumlah minimum vertex:
  - **Open string:** minimal **2 vertex**.
  - **Closed polygon:** minimal **3 vertex**.
- Jika hasil operasi menyisakan vertex di bawah batas minimum, operasi **otomatis ditolak/gagal** (data tidak diubah, tidak ada `EditChangeSet` baru, elemen tidak dihapus) dan tampilkan pesan error/warning jelas di status bar & Feedback Console.

---

## 4. Layout Ribbon `Edit`
`RibbonTab::Edit` diperbarui menjadi 4 grup:
1. **Session:** `Start Edit`, `Stop Edit`, `Save Edits`, `Discard Edits`, `Undo`, `Redo` (tetap).
2. **Elements:** `Delete`, `Properties`, `Move`, `Copy ▾`, `Rotate`, `Scale`, `Continue`, `Connect`, `Extend`, `Drape`, `Project ▾`, `Break ▾`, `Subdivide`, `Offset` (**tombol `Edit Points` lama dihapus dari sini**).
3. **Points (BARU):**
   - `Edit Z ▾` → `Edit Z`, `Update Select Vertices`
   - `Insert ▾` → `Insert`, `Insert All`
   - `Delete ▾` → `Delete`, `Delete Range`, `Delete By Number`
   - `Move ▾` → `Move`, `Move All`
   - `Reverse`
   - `Reorder`
   - `Filter`
4. **Snap:** Surface (`S`), Vertex/Segment (`E`), Snap Radius px (tetap).

---

## 5. Spesifikasi Perintah `Points` (7 Perintah, 12 Sub-Opsi)

Semua kalkulasi geometri dilakukan dalam `f64` menggunakan `LocalFrame` (tahan koordinat UTM ratusan ribu–jutaan meter).

| # | Perintah / Sub-Opsi | Workflow & Perilaku |
|---|---|---|
| 1a | **Edit Z › Edit Z** | Mengubah nilai `Z` **seluruh vertex** pada elemen terpilih (1 atau beberapa polyline di layer aktif). Jika seleksi kosong, minta user klik elemen dulu. Tool window menyediakan input nilai elevasi + mode **`Absolute`** (ganti semua `Z = val`) atau **`Relative (ΔZ)`** (`Z_baru = Z_lama + val`) + tombol `Apply`. |
| 1b | **Edit Z › Update Select Vertices** | Klik **Start vertex** → gerakkan mouse menyusuri jalur elemen (§3.4) → klik **End vertex** (klik Start 2x = 1 vertex) → masukkan nilai **`Relative (ΔZ)`** di tool window / konfirmasi `Enter` → semua vertex pada rentang tersebut diperbarui `Z_baru = Z_lama + ΔZ`. |
| 2a | **Insert › Insert** | Klik segmen pada elemen di layer aktif → gerakkan kursor ke posisi vertex baru (mendukung snap `S`/`E`, fallback `Z = 0.0`, serta `Ctrl+D`/`Ctrl+A`/`Ctrl+F`) → klik kiri untuk menyisipkan vertex ke segmen tersebut. Dapat klik berulang di segmen yang sama; tekan `Q` untuk berpindah memilih segmen lain; `Esc` keluar. |
| 2b | **Insert › Insert All** | Klik titik/segmen yang **berhimpit** antar beberapa elemen di layer aktif (toleransi coincidence `1e-4 m`, default dapat dikonfigurasi). Semua elemen di layer aktif yang segmennya melewati titik tersebut dikumpulkan → gerakkan kursor ke posisi vertex baru (snap `S`/`E` + `Ctrl+D`/`Ctrl+A`/`Ctrl+F`) → klik untuk menyisipkan vertex yang sama pada seluruh elemen tersebut secara serempak dalam 1 `EditChangeSet`. |
| 3a | **Delete › Delete** | Klik vertex satu per satu pada elemen di layer aktif untuk langsung menghapusnya. Terkena Minimum Vertex Guard (§3.5). |
| 3b | **Delete › Delete Range** | Klik **Start vertex** → gerakkan mouse menyusuri jalur elemen (§3.4) → klik **End vertex** → hapus seluruh vertex inklusif pada rentang tersebut. Terkena Minimum Vertex Guard (§3.5). |
| 3c | **Delete › Delete By Number** | Pilih 1 elemen di layer aktif → tampilkan anotasi nomor ID vertex **1-based** (`1, 2, ..., N`) di viewport + buka form `Delete By Number` berisi `Start Vertex` & `End Vertex` (jika Start dikosongkan = `1`; jika End dikosongkan = `N`) → klik `OK` untuk menghapus rentang inklusif. Validasi `1 <= start <= end <= N` dan Minimum Vertex Guard (§3.5). |
| 4a | **Move › Move** | Klik 1 vertex pada elemen di layer aktif → geser ke posisi baru (snap `S`/`E`, fallback `Z = 0.0`, `Ctrl+D`/`Ctrl+A`/`Ctrl+F`) → klik untuk memindahkan vertex. |
| 4b | **Move › Move All** | Klik common vertex yang **berhimpit** antar beberapa elemen di layer aktif (toleransi coincidence `1e-4 m`) → tampilkan highlight semua elemen terdampak → geser ke posisi baru (snap `S`/`E`, fallback `Z = 0.0`, `Ctrl+D`/`Ctrl+A`/`Ctrl+F`) → klik untuk memindahkan semua vertex berhimpit tersebut secara serempak dalam 1 `EditChangeSet`. |
| 5 | **Reverse** | Membalik urutan seluruh vertex (`v[0..n]` → `v[n-1..0]`) pada elemen terpilih (atau klik elemen jika belum ada seleksi). Tampilkan konfirmasi singkat di Feedback Console. |
| 6 | **Reorder** | Mengubah titik awal dan arah urutan vertex pada elemen terpilih (berlaku untuk **closed polygon maupun open string**, syarat jumlah vertex `> 2`). Langkah: klik **Start vertex baru** → gerakkan mouse ke salah satu vertex tetangganya (tampilkan preview arah urutan baru) → klik **Next vertex** untuk menerapkan. Pada open string, urutan melakukan **wrap-around** (contoh `[1, 2, 3, 4, 5]` dengan Start=`3`, Next=`4` → `[3, 4, 5, 1, 2]`; Start=`3`, Next=`2` → `[3, 2, 1, 5, 4]`). |
| 7 | **Filter** | Membuka tool window **`Filter Vertices`** pada elemen terpilih (atau minta pilih elemen). Parameter: `Tolerance` (`> 0.0`, f64) dan `Method`: **`3D Slope`** (jarak 3D antar vertex berurutan), **`2D Horizontal`** (jarak XY), **`From Segment`** (jarak tegak lurus vertex ke segmen tetangga `v[i-1]–v[i+1]`), **`From Line`** (jarak tegak lurus ke garis `v[0]–v[n-1]`, khusus open string), **`X`**, **`Y`**, **`Z`** (selisih absolut per sumbu). Tampilkan **live preview** jumlah vertex yang akan dihapus + highlight marker merah di viewport sebelum klik `Apply`. Ujung open string (`v[0]` dan `v[n-1]`) selalu dipertahankan. Terkena Minimum Vertex Guard (§3.5). |

---

## 6. Arsitektur Engine Geometri (`havex-geom/src/edit_points.rs`)

Fungsi murni `f64` tanpa dependensi UI, di-re-export dari `havex-geom/src/lib.rs`, seluruh kalkulasi jarak/proyeksi/sudut menggunakan `LocalFrame` agar tahan koordinat UTM besar:

- **Drafting Constraints:**
  - `DraftingConstraints { lock_distance_2d: Option<f64>, lock_azimuth_deg: Option<f64>, lock_z: Option<f64> }`
  - `resolve_constrained_point(reference: Vec3, raw_target: Vec3, constraints: &DraftingConstraints) -> Result<Vec3, GeomError>`
- **Edit Z:**
  - `EditZMode::{Absolute, Relative}`
  - `edit_polyline_z(poly: &Polyline3D, mode: EditZMode, value: f64) -> Result<Polyline3D, GeomError>`
  - `update_polyline_vertices_delta_z(poly: &Polyline3D, indices: &[usize], delta_z: f64) -> Result<Polyline3D, GeomError>`
- **Insert & Coincidence:**
  - `insert_vertex_in_segment(poly: &Polyline3D, segment_index: usize, point: Vec3) -> Result<Polyline3D, GeomError>`
  - `find_coincident_vertices(polylines: &[Polyline3D], target: Vec3, tolerance: f64) -> Vec<(usize, usize)>` (mengembalikan `(poly_idx, vertex_idx)`)
  - `find_coincident_segments(polylines: &[Polyline3D], target: Vec3, tolerance: f64) -> Vec<(usize, usize)>` (mengembalikan `(poly_idx, segment_idx)`)
- **Delete:**
  - `min_vertices_for_polyline(closed: bool) -> usize` (`3` jika closed, `2` jika open)
  - `delete_polyline_vertices(poly: &Polyline3D, indices: &[usize]) -> Result<Polyline3D, GeomError>` (error `GeomError::InsufficientVertices` atau varian baru jika sisa `< min`)
  - `resolve_vertex_path_indices(num_vertices: usize, closed: bool, start: usize, end: usize, direction: i8) -> Vec<usize>` (dipakai untuk `Delete Range` & `Update Select Vertices`)
- **Move:**
  - `move_polyline_vertex(poly: &Polyline3D, vertex_idx: usize, new_pos: Vec3) -> Result<Polyline3D, GeomError>`
- **Reverse & Reorder:**
  - `reverse_polyline(poly: &Polyline3D) -> Polyline3D`
  - `reorder_polyline(poly: &Polyline3D, start_idx: usize, next_idx: usize) -> Result<Polyline3D, GeomError>` (validasi `len > 2` dan `next_idx` bertetangga modulo `len`)
- **Filter:**
  - `VertexFilterMethod::{Slope3D, Horizontal2D, FromSegment, FromLine, DeltaX, DeltaY, DeltaZ}`
  - `identify_filtered_vertex_indices(poly: &Polyline3D, method: VertexFilterMethod, tolerance: f64) -> Result<Vec<usize>, GeomError>` (untuk live preview merah di viewport)
  - `filter_polyline_vertices(poly: &Polyline3D, method: VertexFilterMethod, tolerance: f64) -> Result<(Polyline3D, usize), GeomError>` (validasi Minimum Vertex Guard sebelum mengembalikan hasil).

---

## 7. Rencana Slice Vertikal (P1–P4)

| Slice | Crate | Isi Utama | Pengujian Wajib |
|---|---|---|---|
| **P1** | `havex-geom` | `edit_points.rs` lengkap: `resolve_constrained_point` (`Ctrl+D`/`Ctrl+A`/`Ctrl+F`), Edit Z, Update Select ΔZ, Insert, Coincident Vertex/Segment finder, Delete + Min Vertex Guard, Path index resolver, Move, Reverse, Reorder (closed & open wrap-around), Filter (7 metode + preview indices). | Unit & synthetic analytical tests di koordinat UTM `(500_000, 9_800_000)`: akurasi `< 1e-9 m`, semua 7 metode filter, guard `< 2` / `< 3`, wrap-around reorder, coincidence multi-elemen, tanpa `.unwrap()` di kode produksi. |
| **P2** | `havex-app` | Global Drafting Constraints state & keyboard handler (`Ctrl+D`/`Ctrl+A`/`Ctrl+F` + HUD & proyeksi preview); tambah grup **`Points`** di `RibbonTab::Edit` & hapus tombol `Edit Points` lama di `Elements`; implementasi workflow & UI **`Move`**, **`Move All`**, **`Insert`**, **`Insert All`** (termasuk `Q` ganti segmen & fallback `Z = 0.0`). | Integration tests: constraint `D`/`A`/`F` tunggal & kombinasi, `Move`/`Move All` 1 `EditChangeSet` + undo/redo bit-exact, `Insert`/`Insert All` multi-elemen layer aktif saja, fallback `Z = 0.0` vs snap `S`/`E`. |
| **P3** | `havex-app` | Interactive Path Picking tracker (ikut arah gerak mouse pada open & closed polygon); implementasi workflow & UI **`Edit Z`** (`Absolute`/`Relative`), **`Update Select Vertices`** (`Relative ΔZ`), **`Delete`**, **`Delete Range`**, **`Delete By Number`** (anotasi nomor 1-based di viewport + form Start/End). | Integration tests: path tracking busur pendek & panjang closed polygon, klik Start 2x = 1 vertex, `Edit Z` Abs/Rel, `Update Select Vertices` ΔZ, `Delete By Number` blank Start/End, Minimum Vertex Guard menolak operasi tanpa menghapus elemen. |
| **P4** | `havex-app`, `docs/` | Implementasi workflow & UI **`Reverse`**, **`Reorder`** (preview arah start→next pada open & closed), **`Filter`** (tool window `Filter Vertices` 7 metode + live preview count & highlight merah di viewport); audit regresi penuh; update `docs/PROGRESS.md` & `docs/MILESTONES.md`. | Integration tests: `Reverse`, `Reorder` closed & open wrap-around + validasi `len <= 2`, `Filter` 7 metode + live preview count + guard minimum vertex; Quality Gate penuh (`fmt`, `clippy`, `test --workspace`). |

---

## 8. Keputusan Terkunci (Hasil Diskusi 2026-12-25)
1. Seluruh 7 perintah (`Edit Z`, `Insert`, `Delete`, `Move`, `Reverse`, `Reorder`, `Filter`) dikerjakan lengkap dalam grup **`Points`** pada `RibbonTab::Edit`, menggantikan tombol `Edit Points` lama di `Elements`.
2. Operasi multi-elemen (`Insert All`, `Move All`) hanya berlaku pada elemen-elemen yang berhimpit di dalam **1 layer `.hvxgrp` aktif** (`DEC-020`).
3. Klik ruang kosong tanpa snap `S`/`E` dan tanpa `Ctrl+F` menghasilkan elevasi **`Z = 0.0`**.
4. **Global Drafting Constraints** berlaku di semua tool penempatan/pergeseran titik: `Ctrl+D` (Lock Distance 2D), `Ctrl+A` (Lock Grid Azimuth XY), `Ctrl+F` (Lock Z Elevation).
5. `Edit Z` (seluruh elemen) mendukung `Absolute` & `Relative (ΔZ)`; `Update Select Vertices` menggunakan mode `Relative (ΔZ)` saja.
6. Pemilihan rentang vertex (`Delete Range`, `Update Select Vertices`) mengikuti arah gerak mouse menyusuri jalur elemen dari titik awal hingga titik akhir.
7. `Reorder` diizinkan pada closed polygon maupun open string (dengan wrap-around untuk open string, syarat vertex `> 2`).
8. `Filter` menggunakan 1 dialog terpadu (`Filter Vertices`) dengan 7 metode toleransi + live preview di viewport.
9. Penghapusan/filter vertex yang menyisakan `< 2` vertex (open) atau `< 3` vertex (closed) otomatis **gagal/ditolak** tanpa menghapus elemen.
