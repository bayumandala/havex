# Prompt Eksekusi — Grup "Points" di Ribbon Edit (Slice P1–P4)

Dokumen ini berisi prompt siap pakai untuk dieksekusi oleh agent di sesi/chat terpisah berdasarkan spesifikasi di `docs/specs/edit-points.md`.

> **Rekomendasi Eksekusi:** Gunakan **Prompt Per Tahap (P1 → P2 → P3 → P4)** satu per satu di chat terpisah atau berurutan. Setiap tahap kecil, terisolasi, dan langsung divalidasi dengan Quality Gate (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`) sehingga risiko regresi sangat rendah.
> Jika ingin menjalankan sekaligus dalam satu sesi panjang (mis. memakai `/goal`), gunakan **Opsi Alternatif (1 Prompt Penuh)** di bagian bawah.

---

## Prompt Tahap 1 — Slice P1: Engine Geometri Points `f64` (`havex-geom`)

```text
Kerjakan Slice P1 dari spesifikasi `docs/specs/edit-points.md`.

Langkah wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, `docs/specs/edit-points.md` (§3, §5, §6, §7), dan `crates/havex-geom/src/edit.rs` untuk menyelaraskan gaya kode, error handling, dan `LocalFrame` `f64`.
2. Buat modul baru `crates/havex-geom/src/edit_points.rs` (dan re-export di `crates/havex-geom/src/lib.rs`) berisi fungsi murni `f64` tanpa `.unwrap()`/`.expect()` di kode produksi:
   - `DraftingConstraints` (`lock_distance_2d`, `lock_azimuth_deg` Grid North CW, `lock_z`) & `resolve_constrained_point`.
   - `EditZMode::{Absolute, Relative}`, `edit_polyline_z`, `update_polyline_vertices_delta_z`.
   - `insert_vertex_in_segment`, `find_coincident_vertices`, `find_coincident_segments` (dengan toleransi `f64`).
   - `min_vertices_for_polyline` (`2` open, `3` closed), `delete_polyline_vertices` (tolak otomatis jika sisa di bawah minimum), `resolve_vertex_path_indices` (mendukung open & closed dengan arah `+1`/`-1`).
   - `move_polyline_vertex`.
   - `reverse_polyline`, `reorder_polyline` (validasi `len > 2`, mendukung closed polygon dan open string wrap-around).
   - `VertexFilterMethod::{Slope3D, Horizontal2D, FromSegment, FromLine, DeltaX, DeltaY, DeltaZ}`, `identify_filtered_vertex_indices`, dan `filter_polyline_vertices` (menjaga ujung open string & Minimum Vertex Guard).
3. Tambahkan integration test di `crates/havex-geom/tests/p1_edit_points.rs` yang mencakup:
   - Uji analitik pada koordinat UTM `(500_000, 9_800_000)` dengan galat `< 1e-9 m` untuk `resolve_constrained_point` (D, A, F tunggal & kombinasi).
   - Edit Z (`Absolute`/`Relative`), Update Select `ΔZ`, Insert & coincidence finder multi-elemen.
   - Delete + Minimum Vertex Guard (`< 2` open & `< 3` closed wajib mengembalikan `Err`), serta `resolve_vertex_path_indices` busur pendek & panjang.
   - Reverse & Reorder (closed polygon dan open string wrap-around, plus error saat `len <= 2`).
   - Semua 7 metode `Filter` (termasuk `FromSegment` & `FromLine` + pelestarian endpoint open string + guard minimum vertex).
4. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Jangan ubah kode UI (`havex-app`) pada tahap ini. Setelah selesai, laporkan ringkasan perubahan dan jumlah test yang lulus.
```

---

## Prompt Tahap 2 — Slice P2: Drafting Constraints Global, Ribbon `Points`, `Move/Move All` & `Insert/Insert All` (`havex-app`)

```text
Kerjakan Slice P2 dari spesifikasi `docs/specs/edit-points.md` (prasyarat: Slice P1 di `havex-geom/src/edit_points.rs` sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-points.md` (§3, §4, §5, §7), serta file terkait di `crates/havex-app/src/` (`panels/ribbon.rs`, `panels/viewport3d.rs`, `panels/edit_dialogs.rs`, `state/edit.rs`, `state/edit_session.rs`, `state/edit_tools.rs`).
2. Implementasikan **Global Drafting Constraints** di state & interaksi viewport:
   - Shortcut `Ctrl+D` (Lock Distance 2D), `Ctrl+A` (Lock Grid Azimuth XY), `Ctrl+F` (Lock Z Elevation, default terisi Z asli vertex/referensi) hanya aktif saat `!ctx.wants_keyboard_input()`.
   - Integrasikan `resolve_constrained_point` dari `havex-geom` dengan snap `S`/`E` dan fallback `Z = 0.0` saat klik ruang kosong tanpa snap dan tanpa `Ctrl+F`.
   - Tampilkan HUD/input kecil constraint + garis bantu proyeksi di `viewport3d.rs`; toggle ulang atau `Esc` melepas lock, reset otomatis saat tool selesai/berganti.
3. Perbarui `RibbonTab::Edit` di `panels/ribbon.rs`:
   - Tambahkan grup baru **`Points`** dengan 7 perintah (`Edit Z ▾`, `Insert ▾`, `Delete ▾`, `Move ▾`, `Reverse`, `Reorder`, `Filter`).
   - Hapus tombol toggle `Edit Points` lama dari grup `Elements` (arahkan perilaku legacy jika ada test lama atau perbarui test terkait dengan bersih).
4. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (hanya pada layer `.hvxgrp` aktif) untuk:
   - `Move › Move` (1 vertex) dan `Move › Move All` (semua vertex berhimpit di layer aktif dalam toleransi `1e-4 m`, highlight elemen terdampak).
   - `Insert › Insert` (klik segmen → sisip berulang, `Q` untuk ganti segmen) dan `Insert › Insert All` (sisip serempak pada semua elemen di layer aktif yang titik/segmennya berhimpit).
5. Tambahkan integration test di `crates/havex-app/tests/p2_edit_points_move_insert.rs` untuk:
   - Drafting constraints `Ctrl+D`/`Ctrl+A`/`Ctrl+F` + fallback `Z = 0.0` vs snap.
   - `Move` & `Move All` (multi-elemen dalam 1 `EditChangeSet`, undo/redo bit-exact, abaikan layer lain).
   - `Insert` & `Insert All` (multi-elemen berhimpit dalam 1 `EditChangeSet`, undo/redo bit-exact).
6. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Tool P3 (`Edit Z`, `Delete*`) dan P4 (`Reverse`, `Reorder`, `Filter`) boleh sementara memunculkan status placeholder singkat atau disabled sampai tahapnya, jangan campurkan implementasinya di P2.
```

---

## Prompt Tahap 3 — Slice P3: Interactive Path Picking, `Edit Z` & `Delete` (`havex-app`)

```text
Kerjakan Slice P3 dari spesifikasi `docs/specs/edit-points.md` (prasyarat: Slice P1 & P2 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-points.md` (§3.4, §3.5, §5, §7), dan kode P2 yang sudah dibuat di `crates/havex-app/`.
2. Implementasikan **Interactive Path Picking** di viewport/state untuk pemilihan rentang vertex:
   - Klik **Start vertex** (marker hijau) → saat mouse bergerak di sekitar elemen, jalur highlight terus **mengikuti arah gerak mouse** menyusuri segmen elemen (pada closed polygon mampu memilih busur pendek maupun busur panjang tanpa melompat sisi) → berhenti & terkunci saat klik **End vertex**.
   - Klik Start vertex 2x = memilih 1 vertex saja.
3. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (layer `.hvxgrp` aktif) untuk:
   - `Edit Z › Edit Z`: ubah Z seluruh vertex elemen terpilih dengan mode `Absolute` dan `Relative (ΔZ)`.
   - `Edit Z › Update Select Vertices`: pilih rentang via Interactive Path Picking → ubah Z dengan mode **`Relative (ΔZ)`** saja.
   - `Delete › Delete`: klik vertex satu per satu untuk dihapus.
   - `Delete › Delete Range`: pilih rentang via Interactive Path Picking → hapus rentang vertex inklusif.
   - `Delete › Delete By Number`: pilih 1 elemen → tampilkan anotasi ID vertex **1-based** (`1..=N`) di viewport + form `Start Vertex` & `End Vertex` (kosongkan Start = `1`, kosongkan End = `N`) → `OK`.
4. Pastikan **Minimum Vertex Guard** (`< 2` open string, `< 3` closed polygon) menolak operasi secara otomatis dengan pesan jelas di status bar & Feedback Console tanpa menghapus elemen dan tanpa menulis `EditChangeSet`.
5. Tambahkan integration test di `crates/havex-app/tests/p3_edit_points_z_delete.rs` mencakup:
   - Path tracking mengikuti arah gerak mouse (open string, busur pendek & panjang closed polygon, klik Start 2x = 1 vertex).
   - `Edit Z` (`Absolute` & `Relative`) dan `Update Select Vertices` (`Relative ΔZ`) + undo/redo.
   - `Delete`, `Delete Range`, `Delete By Number` (termasuk field Start/End kosong) + Minimum Vertex Guard menolak tanpa menghapus elemen.
6. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```

---

## Prompt Tahap 4 — Slice P4: `Reverse`, `Reorder`, `Filter` & Penutupan Dokumentasi (`havex-app`, `docs/`)

```text
Kerjakan Slice P4 (tahap akhir) dari spesifikasi `docs/specs/edit-points.md` (prasyarat: Slice P1–P3 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-points.md` (§3.5, §5, §7, §8), `docs/PROGRESS.md`, dan `docs/MILESTONES.md`.
2. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (layer `.hvxgrp` aktif) untuk:
   - `Reverse`: balik urutan seluruh vertex elemen terpilih (atau klik elemen jika seleksi kosong).
   - `Reorder`: berlaku untuk closed polygon maupun open string (syarat vertex `> 2`). Klik Start vertex baru → gerakkan mouse ke salah satu vertex tetangga (tampilkan preview arah urutan baru) → klik untuk konfirmasi (wrap-around pada open string).
   - `Filter`: buka tool window **`Filter Vertices`** berisi `Tolerance`, dropdown `Method` (`3D Slope`, `2D Horizontal`, `From Segment`, `From Line`, `X`, `Y`, `Z`), **live preview** jumlah vertex yang akan dihapus + highlight marker merah di viewport sebelum klik `Apply`. Jaga endpoint open string & terapkan Minimum Vertex Guard (`< 2` open / `< 3` closed → tolak otomatis).
3. Tambahkan integration test di `crates/havex-app/tests/p4_edit_points_order_filter.rs` mencakup:
   - `Reverse` + undo/redo.
   - `Reorder` closed polygon & open string wrap-around + penolakan jika vertex `<= 2`.
   - `Filter` semua 7 metode, verifikasi live preview count = jumlah vertex terhapus, endpoint open string terjaga, dan Minimum Vertex Guard.
4. Perbarui status dokumen:
   - Ubah status `docs/specs/edit-points.md` menjadi `DONE`.
   - Tambahkan baris ringkasan slice **P1–P4** di `docs/PROGRESS.md` (serta `docs/MILESTONES.md` jika relevan).
5. Jalankan Quality Gate penuh sampai 100% PASS tanpa warning:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Laporkan ringkasan akhir seluruh slice P1–P4 dan hasil Quality Gate.
```

---

## Opsi Alternatif — 1 Prompt Penuh (P1–P4 Sekaligus)

Gunakan opsi ini **hanya** jika menjalankan sesi panjang otomatis (mis. dengan `/goal` atau `/teamwork`).

```text
Implementasikan fitur lengkap grup "Points" di Ribbon Edit sesuai spesifikasi `docs/specs/edit-points.md` dari Slice P1 hingga P4 secara bertahap dan terverifikasi.

Aturan kerja wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, `docs/specs/edit-elements.md`, dan `docs/specs/edit-points.md` sebelum menulis kode.
2. Kerjakan berurutan per slice vertikal (P1 `havex-geom/src/edit_points.rs` → P2 Global Drafting Constraints `Ctrl+D`/`Ctrl+A`/`Ctrl+F`, Ribbon `Points`, `Move`/`Move All`/`Insert`/`Insert All` → P3 Interactive Path Picking, `Edit Z`, `Update Select Vertices`, `Delete`/`Delete Range`/`Delete By Number` → P4 `Reverse`, `Reorder`, `Filter` + live preview merah).
3. Patuhi seluruh aturan mati Havex: 100% `f64` dengan `LocalFrame` di core geometry, tanpa `.unwrap()`/`.expect()` di kode produksi, hanya edit 1 layer `.hvxgrp` aktif (`DEC-020`), 1 `EditChangeSet` per aksi, dan Minimum Vertex Guard menolak otomatis (`< 2` open / `< 3` closed) tanpa menghapus elemen.
4. Jalankan `cargo check --workspace` setelah tiap perubahan signifikan, dan pastikan seluruh test baru (`p1_edit_points`, `p2_edit_points_move_insert`, `p3_edit_points_z_delete`, `p4_edit_points_order_filter`) lulus.
5. Perbarui `docs/specs/edit-points.md` (status DONE) dan `docs/PROGRESS.md` (ringkasan P1–P4).
6. Tutup dengan Quality Gate wajib 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```
