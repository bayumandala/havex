# Prompt Eksekusi — Grup "Segments" di Ribbon Edit (Slice S1–S4)

Dokumen ini berisi prompt siap pakai untuk dieksekusi oleh agent di sesi/chat terpisah berdasarkan spesifikasi di `docs/specs/edit-segments.md`.

> **Prasyarat Penting:** Selesaikan terlebih dahulu **Slice P1–P4** (`docs/specs/edit-points.md`) sebelum menjalankan **S2–S4**, karena S2–S4 memakai ulang Global Drafting Constraints (`Ctrl+D`/`Ctrl+A`/`Ctrl+F`) dan Interactive Path Picking. (Slice **S1** di `havex-geom` bersifat independen dan bisa dijalankan kapan saja.)
>
> **Rekomendasi Eksekusi:** Jalankan **per tahap (S1 → S2 → S3 → S4)** satu per satu agar setiap tahap terisolasi dan langsung lolos Quality Gate. Tersedia pula **Opsi Alternatif (1 Prompt Penuh)** di bagian bawah.

---

## Prompt Tahap 1 — Slice S1: Engine Geometri Segments `f64` (`havex-geom`)

```text
Kerjakan Slice S1 dari spesifikasi `docs/specs/edit-segments.md`.

Langkah wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, `docs/specs/edit-segments.md` (§4, §5, §6), dan `crates/havex-geom/src/edit.rs` (+ `edit_points.rs` jika sudah ada) untuk menyelaraskan gaya kode, `LocalFrame` `f64`, dan error handling tanpa `.unwrap()`/`.expect()` di kode produksi.
2. Buat modul baru `crates/havex-geom/src/edit_segments.rs` (dan re-export di `crates/havex-geom/src/lib.rs`) berisi fungsi murni `f64`:
   - `DeleteSegmentResult` & `delete_polyline_segment` (closed polygon → 1 open string; open string segmen tengah → 2 open string terpisah; open string segmen ujung → pendekkan string; guard minimal 2 vertex per string hasil).
   - `SegmentMoveMode::{Free, CentrePerpendicular, FixedAdjacentBearings}` & `move_polyline_segment` (`FixedAdjacentBearings` mempertahankan azimuth kedua segmen tetangga dengan fallback tegak lurus jika ujung tanpa tetangga atau tetangga sejajar/kolinear).
   - `SegmentIntersectionPreview`, `TrimKeepSide`, `compute_segment_intersection_xy` (termasuk ekstensi virtual + elevasi `Z1`/`Z2` terinterpolasi pada titik potong), `intersect_and_trim_two_polylines` (dengan opsi `connect: bool` untuk merge 2 open string), dan `intersect_and_trim_same_polyline`.
   - `GradeUnit::{Percent, RatioOneToN, Degrees}`, `grade_value_to_slope` (tolak `0.0` pada `1:n` dan `|deg| >= 90°`), `apply_grade_to_segment_range` (jangkar di vertex awal rentang; vertex di luar rentang tetap di Z aslinya), dan `apply_uniform_grade_to_segment_range` (interpolasi Z linear mengikuti jarak horizontal kumulatif).
   - `rotate_polyline_segment` (rotasi XY kedua ujung segmen mengelilingi `pivot: Vec3` sebesar sudut `delta_rad_cw`, Z tetap).
3. Tambahkan integration test di `crates/havex-geom/tests/s1_edit_segments.rs` pada koordinat UTM `(500_000, 9_800_000)` dengan galat `< 1e-9 m` mencakup seluruh fungsi dan edge case (segmen sejajar, ujung open string, 3 satuan grade, vertex luar tidak berubah, closed→open, split 1→2).
4. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Jangan ubah kode UI (`havex-app`) pada tahap ini. Laporkan ringkasan perubahan dan jumlah test yang lulus.
```

---

## Prompt Tahap 2 — Slice S2: Ribbon `Segments`, `Delete`, `Move` (3 Mode) & `Rotate` (`havex-app`)

```text
Kerjakan Slice S2 dari spesifikasi `docs/specs/edit-segments.md` (prasyarat: Slice P1–P4 dan Slice S1 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-segments.md` (§3, §4, §6), serta kode `havex-app` terkait (`panels/ribbon.rs`, `panels/viewport3d.rs`, `panels/edit_dialogs.rs`, `state/edit.rs`, `state/edit_session.rs`, `state/edit_tools.rs`).
2. Perbarui `RibbonTab::Edit` di `panels/ribbon.rs`:
   - Tambahkan grup **`Segments`** di antara `Points` dan `Snap` dengan tombol: `Delete`, `Move ▾` (`Move`, `Move Centre`, `Move Fixed`), `Intersect & Trim` + checkbox `Connect Intersected Segments`, `Grade ▾` (`Grade`, `Uniform Grade`), dan `Rotate`.
3. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (hanya pada layer `.hvxgrp` aktif) untuk:
   - `Segments › Delete`: klik segmen → closed polygon otomatis jadi 1 open string; open string segmen tengah otomatis pecah jadi 2 open string terpisah (entity baru menyalin style/color/string_id & mendapat `entity_id` baru dari `next_entity_id`); segmen ujung memotong ujung.
   - `Segments › Move`, `Move Centre`, `Move Fixed`: klik segmen → geser dengan live preview, snap `S`/`E`, fallback `Z = 0.0`, serta Global Drafting Constraints (`Ctrl+D`/`Ctrl+A`/`Ctrl+F`) → klik kiri untuk menerapkan.
   - `Segments › Rotate`: alur 3 langkah: (1) klik segmen → (2) klik titik poros (pivot) dengan snap `S`/`E` atau tekan `Enter` untuk midpoint segmen → (3) gerakkan mouse memutar segmen dengan live preview + HUD sudut + `Ctrl+A`/`D`/`F` + input angka `Angle (°)` di tool window → klik kiri / `Enter` untuk menerapkan.
4. Tambahkan integration test di `crates/havex-app/tests/s2_edit_segments_delete_move_rotate.rs` mencakup:
   - `Delete` polygon→open string & open string→2 open string dalam 1 `EditChangeSet` + undo/redo bit-exact.
   - `Move`, `Move Centre`, `Move Fixed` (termasuk integrasi drafting constraints & undo/redo).
   - `Rotate` dengan pivot kustom maupun midpoint (`Enter`) + undo/redo.
5. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Tool S3 (`Intersect & Trim`) dan S4 (`Grade`/`Uniform Grade`) cukup placeholder/disabled sementara; jangan campurkan implementasinya di S2.
```

---

## Prompt Tahap 3 — Slice S3: `Intersect & Trim` + `Connect Intersected Segments` (`havex-app`)

```text
Kerjakan Slice S3 dari spesifikasi `docs/specs/edit-segments.md` (prasyarat: Slice S1 & S2 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-segments.md` (§4 #3, §5, §6), dan kode S2 di `crates/havex-app/`.
2. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (hanya pada layer `.hvxgrp` aktif) untuk **`Intersect & Trim`** dan checkbox **`Connect Intersected Segments`**:
   - Klik **segmen 1** (posisi klik menentukan sisi yang dipertahankan).
   - Klik **segmen 2** (posisi klik menentukan sisi yang dipertahankan; mendukung elemen berbeda maupun segmen lain pada elemen yang sama).
   - Hitung perpotongan XY (termasuk ekstensi virtual). Jika sejajar/tidak berpotongan, tampilkan `WARN` di Feedback & batalkan tanpa mengubah data.
   - Tampilkan live preview titik potong + garis hasil trim + HUD indikator elevasi aktif (`Z1` elemen 1 vs `Z2` elemen 2).
   - Tekan **`Space Bar`** (saat `!ctx.wants_keyboard_input()`) untuk toggle antara `Z1` dan `Z2`.
   - Klik kiri / `Enter` untuk konfirmasi trim.
   - Jika checkbox **`Connect Intersected Segments`** dicentang dan berasal dari 2 open string berbeda, gabungkan otomatis menjadi 1 open string (atribut ikut elemen pertama; elemen kedua dihapus) dalam 1 `EditChangeSet`.
3. Tambahkan integration test di `crates/havex-app/tests/s3_edit_segments_intersect_trim.rs` mencakup:
   - Trim 2 elemen berbeda dengan `Z1` dan setelah toggle `Space Bar` (`Z2`).
   - Trim + `Connect Intersected Segments` (merge 2→1 dalam 1 `EditChangeSet`, undo mengembalikan kedua elemen utuh beserta `entity_id` & atributnya).
   - Trim 2 segmen pada 1 elemen yang sama.
   - Kasus segmen sejajar ditolak bersih dengan `WARN`.
4. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```

---

## Prompt Tahap 4 — Slice S4: `Grade`, `Uniform Grade` & Penutupan Dokumentasi (`havex-app`, `docs/`)

```text
Kerjakan Slice S4 (tahap akhir) dari spesifikasi `docs/specs/edit-segments.md` (prasyarat: Slice S1–S3 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-segments.md` (§4 #4, §5, §6, §7), `docs/PROGRESS.md`, dan `docs/MILESTONES.md`.
2. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (hanya pada layer `.hvxgrp` aktif) untuk:
   - **`Segments › Grade`**:
     - Pakai ulang **Interactive Path Picking** dari P3: klik **start segmen** (marker hijau) → gerakkan mouse menelusuri jalur elemen → klik **end segmen** (marker merah; klik segmen sama 2x = 1 segmen).
     - Buka tool window **`Grade Segments`** dengan input `New Grade Value` dan dropdown satuan **`%` (Persen)**, **`1:n` (Rasio H:V)**, dan **`Deg (°)` (Derajat)**.
     - Terapkan `apply_grade_to_segment_range` saat `Apply` / `Enter` (jangkar di vertex awal rentang; vertex di luar rentang tetap pada Z aslinya).
   - **`Segments › Uniform Grade`**:
     - Pakai ulang **Interactive Path Picking** (start segmen hijau → gerak mouse → end segmen merah).
     - Langsung terapkan `apply_uniform_grade_to_segment_range` saat klik end segmen (interpolasi Z linear mengikuti jarak horizontal kumulatif; vertex di luar rentang tetap pada Z aslinya).
3. Tambahkan integration test di `crates/havex-app/tests/s4_edit_segments_grade.rs` mencakup:
   - `Grade` untuk ketiga satuan (`%`, `1:n`, `Deg (°)`), 1 segmen & multi-segmen, memverifikasi vertex di luar rentang tidak berubah, serta undo/redo bit-exact.
   - `Uniform Grade` pada open string & closed polygon + undo/redo bit-exact.
   - Validasi input tidak valid (`0.0` pada `1:n`, `>= 90°` pada `Deg`) ditolak bersih.
4. Perbarui status dokumen:
   - Ubah status `docs/specs/edit-segments.md` menjadi `DONE`.
   - Tambahkan baris ringkasan slice **S1–S4** di `docs/PROGRESS.md` (serta `docs/MILESTONES.md` jika relevan).
5. Jalankan Quality Gate penuh sampai 100% PASS tanpa warning:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Laporkan ringkasan akhir seluruh slice S1–S4 dan hasil Quality Gate.
```

---

## Opsi Alternatif — 1 Prompt Penuh (S1–S4 Sekaligus)

Gunakan opsi ini **hanya** setelah **P1–P4** selesai dan bila menjalankan sesi panjang otomatis (mis. dengan `/goal` atau `/teamwork`).

```text
Implementasikan fitur lengkap grup "Segments" di Ribbon Edit sesuai spesifikasi `docs/specs/edit-segments.md` dari Slice S1 hingga S4 secara bertahap dan terverifikasi (prasyarat: Slice P1–P4 dari `docs/specs/edit-points.md` sudah selesai).

Aturan kerja wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, `docs/specs/edit-points.md`, dan `docs/specs/edit-segments.md` sebelum menulis kode.
2. Kerjakan berurutan per slice vertikal:
   - S1: `havex-geom/src/edit_segments.rs` (Delete polygon→open & split 1→2, Move Free/Centre/Fixed, Intersect & Trim + Z1/Z2 + Connect, Grade `%`/`1:n`/`Deg` & Uniform Grade, Rotate).
   - S2: Grup `Segments` di `RibbonTab::Edit`, `Delete`, `Move`/`Move Centre`/`Move Fixed` + Global Drafting Constraints (`Ctrl+D`/`A`/`F`), `Rotate` 3 langkah (segmen → pivot/`Enter` midpoint → putar).
   - S3: `Intersect & Trim` + `Space Bar` toggle `Z1`/`Z2` + checkbox `Connect Intersected Segments`.
   - S4: `Grade` (`%`, `1:n`, `Deg`) & `Uniform Grade` memakai Interactive Path Picking (vertex di luar rentang tetap di Z asli).
3. Patuhi seluruh aturan mati Havex: 100% `f64` dengan `LocalFrame`, tanpa `.unwrap()`/`.expect()` di kode produksi, hanya edit 1 layer `.hvxgrp` aktif (`DEC-020`), dan 1 `EditChangeSet` per aksi.
4. Pastikan seluruh test baru (`s1_edit_segments`, `s2_edit_segments_delete_move_rotate`, `s3_edit_segments_intersect_trim`, `s4_edit_segments_grade`) lulus.
5. Perbarui `docs/specs/edit-segments.md` (status DONE) dan `docs/PROGRESS.md` (ringkasan S1–S4).
6. Tutup dengan Quality Gate wajib 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```
