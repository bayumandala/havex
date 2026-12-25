# Spec — Ribbon "Edit" + Edit Elemen CAD `.hvxgrp` (`v2`)

Status: **APPROVED (2026-12-25)** — tercatat di `docs/MILESTONES.md` sebagai slice **E1–E5** dan `DEC-020` di `docs/PROGRESS.md`.

## 1. Tujuan
Menyediakan edit elemen CAD (titik, string/polyline, teks) pada layer `.hvxgrp` bergaya grup **Elements** MineScape: **Edit, Copy (Duplicate / Circular / Parallel), Scale, Rotate, Move, Continue, Extend, Connect, Offset, Drape, Project, Break, Subdivide**, lengkap dengan undo/redo in-memory dan simpan aman ke disk.

Di luar scope: edit TIN `.hvxsfc` (edge swap, add/delete triangle), desain bench/ramp, dan edit layer external/sidecar yang belum dikonversi ke `.hvxgrp`.

## 2. Kondisi Saat Ini (baseline)
- Data layer di memori: `RawImportData` (`points`, `strings.polylines: Vec<Polyline3D>`, `texts`, `polyline_styles`, `point_colors`, `entity_ids: EntityIdTable`). Array per entity sinkron 1:1 dengan `entity_ids.*_ids`.
- Identitas stabil: `entity_id: u64` monotonik + `next_entity_id`, tanpa reuse (`DEC-019`).
- Seleksi: `ElementInspectState.selected_elements: Vec<ViewportElementRef { layer_id, kind, element_id }>` via klik, Shift+klik, box (`state/element_inspect.rs`).
- Snap `f64`: `SnapIndex` vertex/segmen, surface, fallback Plane Z=0, hotkey `S`/`E` (`havex-geom/src/snap.rs`, `state/analyse.rs`).
- Persistence: `upsert_layers_into_hvxgrp`, `safe_write_opts_for`, `ExternalModificationConflict`, Project Trash (`DEC-018`).
- Render: `upsert_overlay` / `upsert_layer` per layer (rebuild penuh per layer).
- Slicer surface: `slice_surface_with_bvh` (dipakai ulang untuk Drape).

## 3. Model Edit
### 3.1 Edit Session
- Pengguna memilih **satu layer target aktif** (`.hvxgrp`, residency Hot) lalu `Start Edit`. Elemen baru (Copy, Continue, Offset, Parallel) masuk ke layer aktif.
- Tool hanya boleh mengubah elemen dari layer yang sedang dalam edit session. Elemen dari layer lain yang terseleksi diabaikan + `WARN` di Feedback.
- Selama session dirty: delete/move/rename/transfer layer itu diblokir dengan pesan jelas.
- `Save Edits` menulis layer ke `.hvxgrp` **tanpa** mengakhiri session. Save Project (`Ctrl+S`) juga ikut menyimpan layer edit yang dirty.
- `Discard Edits` mengembalikan layer ke titik simpan terakhir (lihat §3.2), tanpa membaca ulang disk.
- `Stop Edit` mengakhiri session. Jika dirty, muncul konfirmasi Save/Discard/Cancel. Menutup proyek/aplikasi saat dirty memunculkan konfirmasi yang sama.

### 3.2 ChangeSet & Command Stack
- Setiap tool menghasilkan satu `EditChangeSet` berisi daftar `EntityChange { kind, entity_id, index, before: Option<EntitySnapshot>, after: Option<EntitySnapshot> }`.
  - Ubah: `before` & `after` terisi. Tambah: `before = None`. Hapus: `after = None`.
  - `EntitySnapshot` menyimpan geometri `f64` + atribut paralel (style/color/string_id/closed/teks).
- Undo = terapkan `before`; Redo = terapkan `after`. Hapus-lalu-undo mengembalikan entity ke `index` semula dengan `entity_id` yang sama (bit-exact).
- Entity baru mengambil ID dari `next_entity_id` (tidak pernah mundur, termasuk saat undo).
- Batas stack: 200 langkah atau 256 MB snapshot (mana yang lebih dulu); langkah tertua dibuang.
- `Ctrl+Z` / `Ctrl+Y` (dan `Ctrl+Shift+Z`) hanya aktif di dalam edit session layer tersebut (`DEC-018`).
- **Stack bertahan selama jendela aplikasi masih terbuka** (`DEC-020`): stack disimpan per layer, tidak dikosongkan oleh Save Edits, Save Project, atau Stop Edit. `Start Edit` ulang pada layer yang sama memulihkan stack-nya.
- Stack menyimpan **penanda titik simpan** (`saved_index`). Session dirty bila posisi stack ≠ `saved_index`; undo melewati titik simpan membuat layer dirty lagi dan bisa disimpan ulang.
- `Discard Edits` = undo sampai `saved_index`; langkah sesudahnya tetap tersedia sebagai redo.
- Stack layer dikosongkan hanya bila: aplikasi ditutup, proyek ditutup/diganti, layer dimuat ulang dari disk (mis. Reload saat konflik eksternal), atau layer di-delete/rename/move/transfer.
- Invariant wajib setelah setiap apply/revert: panjang semua array paralel = jumlah entity, `entity_ids` unik.

### 3.3 Refresh Tampilan
- Setelah apply/revert, rebuild overlay GPU **hanya layer yang berubah** + reset `SnapIndex` layer itu + sinkron overlay seleksi.
- `shortcut: rebuild penuh per layer, upgrade ke rebuild per chunk bila layer > ~500k vertex terasa lambat.`

## 4. Ribbon "Edit"
`RibbonTab::Edit` dengan grup:
- **Session**: `Start Edit` (pilih layer aktif), `Stop Edit`, `Save Edits`, `Discard Edits`, `Undo`, `Redo`.
- **Elements**: tombol sesuai §5.
- **Snap**: memakai ulang state snap Analyse (Surface/Vertex/Segment + radius px).

Pola interaksi seragam:
1. Jika ada seleksi, tool langsung memakai seleksi. Jika kosong, tool meminta pilih elemen dulu (klik/box), `Enter` untuk lanjut.
2. Titik input (base point, arah, titik break) diambil dengan aturan snap Analyse (klik kiri / `S` / `E`, fallback Plane Z=0).
3. Parameter numerik di jendela kecil tool (nilai default diingat per sesi). Prompt langkah berikutnya ditulis sebagai `INFO` di Feedback.
4. `Esc` membatalkan tool tanpa mengubah data. `Enter` menyelesaikan langkah multi-titik.

## 5. Perilaku Tool
Semua kalkulasi `f64` di `LocalFrame` (pusat = base point atau centroid seleksi). Sudut memakai Grid North kecuali disebut lain.

| Tool | Berlaku untuk | Perilaku |
|---|---|---|
| **Edit › Edit Points** | string, titik | Drag vertex (snap aktif), sisip vertex di segmen (`Insert`), hapus vertex (`Delete`). String < 2 vertex setelah hapus → hapus entity (konfirmasi). |
| **Edit › Delete** | semua | Hapus elemen terseleksi (`Delete` key). |
| **Edit › Properties** | semua | Ubah `closed`, `string_id`, warna/linetype, teks/tinggi/rotasi teks. |
| **Move** | semua | Vektor dari 2 titik pick atau input ΔE/ΔN/ΔZ. |
| **Copy › Duplicate** | semua | Seperti Move tetapi membuat salinan; opsi jumlah salinan berulang (array linear). |
| **Copy › Circular** | semua | Salinan mengelilingi titik pusat: jumlah N, sudut total (default 360°), opsi rotasi elemen ikut. |
| **Copy › Parallel** | string | Salinan sejajar horizontal sejarak d (kiri/kanan dari arah string), Z sama dengan vertex asal (Δz = 0). Engine sama dengan Offset (§5.1). |
| **Rotate** | semua | Rotasi di bidang XY sekitar base point, sudut input atau 2 pick. Z tidak berubah. Rotasi teks ikut. |
| **Scale** | semua | Skala terhadap base point, faktor XY; opsi faktor Z terpisah (default 1). Tinggi teks ikut faktor XY. |
| **Continue** | string terbuka | Tambah vertex baru dari ujung terdekat yang dipilih (seperti menggambar). Juga dipakai untuk **membuat string/titik baru** bila tidak ada seleksi. |
| **Extend** | string terbuka | Perpanjang segmen ujung sampai memotong elemen batas yang dipilih (perpotongan XY). Z mengikuti grade segmen ujung. Tanpa perpotongan → tidak berubah + `WARN`. |
| **Connect** | 2 string terbuka | Gabung jadi satu string pada pasangan ujung terdekat (atau ujung yang di-pick). Entity kedua dihapus, atribut ikut string pertama. |
| **Offset** | string | Offset horizontal sejarak d (kiri/kanan; string tertutup: luar/dalam) + opsi **Δz** konstan (default 0, boleh negatif) ditambahkan ke Z setiap vertex. Sudut ditangani miter dengan batas; loop kecil akibat self-intersection dibuang. Hasil = elemen baru. Berm/bench di luar scope (v0.2 `havex-pit`). |
| **Drape** | string, titik | Set Z dari surface terpilih. String: opsi sisip vertex di setiap perpotongan edge TIN (default ON, reuse `slice_surface_with_bvh`). Vertex di luar surface: Z tetap + `WARN` jumlahnya. |
| **Project › To RL** | string, titik | Set semua Z = RL konstan. |
| **Project › To Surface** | string, titik | Set Z vertex dari surface tanpa sisip vertex. |
| **Break › At Point** | string | Pecah jadi 2 string di titik pick (vertex baru jika di tengah segmen). String tertutup → jadi 1 string terbuka. |
| **Break › Between Points** | string | Buang bagian di antara 2 titik pick. |
| **Subdivide** | string | Sisip vertex agar panjang segmen ≤ L (atau bagi tiap segmen jadi N). Z interpolasi linear. |

### 5.1 Engine Geometri (`havex-geom/src/edit.rs`, baru)
Fungsi murni tanpa state UI, input/output `Vec3` `f64`:
- Transform affine: translate, rotate_xy, scale (dengan base point).
- `circular_array`, `linear_array`.
- `break_polyline_at`, `break_polyline_between`, `subdivide_polyline`.
- `connect_polylines`, `extend_polyline_to`, `offset_polyline` (dipakai Parallel & Offset).
- `drape_polyline` (reuse slicer), `project_to_surface`, `project_to_rl`.

## 6. Simpan ke Disk
- `Save Edits` menulis layer aktif via `upsert_layers_into_hvxgrp` + `safe_write_opts_for` (fingerprint).
- `ExternalModificationConflict`: data memori tidak diubah, session tetap dirty, tampilkan pilihan Reload (buang edit) / Cancel.
- Tulisan selalu `.hvxgrp` v2 dengan `EntityIdTable` + `next_entity_id` terbaru.

## 7. Pengujian
- **Geometri (E1/E4/E5):** rotate 90°/180° & scale pada koordinat UTM `(500000, 9800000)` dengan hasil analitik `< 1e-9 m`; circular array N=6 (posisi & sudut); subdivide panjang segmen ≤ L; break/connect menjaga jumlah & urutan vertex; extend ke garis batas analitik; drape pada bidang miring (Z eksak, vertex sisipan tepat di edge TIN); offset persegi & L (jarak tegak lurus = d, tanpa loop); edge case string kosong/1 vertex/titik duplikat/segmen zero-length.
- **Command stack (E1):** apply→undo bit-exact untuk tambah/ubah/hapus; undo hapus mengembalikan `index` & `entity_id`; `next_entity_id` tidak mundur; invariant array paralel; batas stack.
- **App (E2–E5):** session lock blokir delete/move layer; `Ctrl+Z` tidak aktif di luar session; Save → reload round-trip identik; konflik eksternal tidak merusak memori; undo tetap jalan setelah Save Edits dan Stop/Start Edit ulang; undo melewati `saved_index` menandai dirty; Discard kembali tepat ke `saved_index` dengan redo tersisa.

## 8. Rencana Slice
| Slice | Crate | Isi |
|---|---|---|
| **E1** | `havex-geom`, `havex-app` (headless) | `edit.rs` (affine, array, break, subdivide, connect, continue) + `EditChangeSet`/command stack di `state/edit.rs` + test. |
| **E2** | `havex-app` | Edit session, `RibbonTab::Edit` (Session), Undo/Redo, Save/Discard, Delete, Edit Points, Properties, refresh GPU/snap. |
| **E3** | `havex-app` | UI Move, Copy (Duplicate, Circular), Rotate, Scale, Continue, Connect, Break, Subdivide. |
| **E4** | `havex-geom`, `havex-app` | Extend, Drape, Project (RL & Surface). |
| **E5** | `havex-geom`, `havex-app` | Offset & Copy › Parallel (engine offset + cleanup self-intersection). |

## 9. Keputusan (2026-12-25)
1. Satu layer target aktif per session.
2. Offset = horizontal d + opsi Δz konstan. Tanpa berm/bench.
3. Dropdown **Edit** cukup: Edit Points, Delete, Properties.
4. Undo tetap tersedia setelah Save selama jendela aplikasi masih terbuka (`DEC-020`).
