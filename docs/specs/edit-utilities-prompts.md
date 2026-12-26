# Prompt Eksekusi — Grup "Utilities" di Ribbon Edit (Slice U1–U4)

Dokumen ini berisi prompt siap pakai untuk dieksekusi oleh agent di sesi/chat terpisah berdasarkan spesifikasi di `docs/specs/edit-utilities.md`.

> **Prasyarat:** Disarankan menyelesaikan **Slice P1–P4** (`docs/specs/edit-points.md`) dan **Slice S1–S4** (`docs/specs/edit-segments.md`) sebelum menjalankan **U2–U4**, agar urutan grup `RibbonTab::Edit` (`Session | Elements | Points | Segments | Utilities | Snap`) rapi dan konsisten. (Slice **U1** di `havex-geom` bersifat independen.)
>
> **Rekomendasi Eksekusi:** Jalankan **per tahap (U1 → U2 → U3 → U4)** satu per satu agar konteks tetap ramping dan tiap tahap langsung lulus Quality Gate. Opsi **1 Prompt Penuh** tersedia di bagian bawah.

---

## Prompt Tahap 1 — Slice U1: Engine Geometri Element Utilities `f64` (`havex-geom`)

```text
Kerjakan Slice U1 dari spesifikasi `docs/specs/edit-utilities.md`.

Langkah wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, `docs/specs/edit-utilities.md` (§3, §4, §5), dan `crates/havex-geom/src/edit.rs` (+ `clip.rs` untuk reuse utilitas polygon/boundary) agar selaras dengan gaya kode, `LocalFrame` `f64`, dan error handling tanpa `.unwrap()`/`.expect()` di kode produksi.
2. Buat modul baru `crates/havex-geom/src/edit_utilities.rs` (dan re-export di `crates/havex-geom/src/lib.rs`) berisi fungsi murni `f64`:
   - **Repair Data:**
     - `remove_duplicate_points` (consecutive duplicates dalam toleransi + Minimum Vertex Guard).
     - `find_self_intersection_candidates` (2D XY self-intersection untuk closed polygon) & `remove_open_string_self_intersections`.
     - `identify_spike_indices` & `remove_spikes` (sudut dalam `< max_angle_deg` + Minimum Vertex Guard).
     - `detect_embayed_sections`, `remove_embayed_sections_auto` (`max_neck_width` + opsional `remove_spikes_angle_deg` dijalankan lebih dulu), & `remove_embayed_section_manual`.
   - **Smooth String:**
     - `smooth_string_default` (Chaikin / Catmull-Rom, jaga endpoint open string, Z terinterpolasi).
     - `smooth_approximation` (`sampling_factor`, target `~len * sampling_factor`).
     - `smooth_line_bezier` (`sample_factor`, `vertex_multiplier`, control points tegak lurus angle bisector, hard cap otomatis `<= 4093` total vertex, kembalikan juga `control_points`).
   - **Clip to Polygon:**
     - `ClipPolygonMode::{DeleteOutside, DeleteInside, KeepBoth}`, `clip_polyline_to_polygon_2d` (mendukung open string & closed polygon, Z terinterpolasi di titik potong, buang fragmen degeneratif), dan `clip_point_to_polygon_2d`.
   - **Set to Boundary:**
     - `BoundaryZMode::{UseOriginalZ, UseBoundaryZ}`, `SetBoundaryOp::{SetAuto, TrimOnly, ExtendOnly}`, `PolylineSide::{StartSide, EndSide}`, `set_polyline_to_boundary` (batas aman `<= 1000` perpotongan).
3. Tambahkan integration test di `crates/havex-geom/tests/u1_edit_utilities.rs` pada koordinat UTM `(500_000, 9_800_000)` dengan galat `< 1e-9 m` mencakup seluruh fungsi dan edge case (cap 4093 Bezier, clip string/polygon/point 3 mode, Set/Trim/Extend + Z original vs boundary, guard minimum vertex).
4. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Jangan ubah kode UI (`havex-app`) pada tahap ini. Laporkan ringkasan perubahan dan jumlah test yang lulus.
```

---

## Prompt Tahap 2 — Slice U2: Ribbon `Utilities` & `Repair Data` (`havex-app`)

```text
Kerjakan Slice U2 dari spesifikasi `docs/specs/edit-utilities.md` (prasyarat: Slice U1 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-utilities.md` (§2, §3.1, §5), serta kode `havex-app` terkait (`panels/ribbon.rs`, `panels/viewport3d.rs`, `panels/edit_dialogs.rs`, `state/edit.rs`, `state/edit_tools.rs`).
2. Perbarui `RibbonTab::Edit` di `panels/ribbon.rs`:
   - Tambahkan grup **`Utilities`** di sebelah kanan `Segments` (sebelum `Snap`) dengan 4 menu: `Repair Data ▾`, `Smooth String ▾`, `Clip to Polygon ▾`, dan `Set to Boundary ▾`.
3. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (hanya pada layer `.hvxgrp` aktif) untuk **`Repair Data`**:
   - `Remove Duplicate Points`: hapus titik duplikat berurutan pada elemen terpilih / klik elemen (`Q`/`Esc` keluar).
   - `Remove Self-Intersections`: deteksi self-intersection 2D XY; pada closed polygon tekan **`Space Bar`** untuk cycle highlight bagian yang dipertahankan → klik / `Enter` / `Q` untuk menerapkan; pada open string buang loop.
   - `Remove Embayed Sections`: tool window dengan 2 mode — **`Automatic`** (`Max Neck Width (m)` + checkbox `Remove Spikes` + `Angle (°)` + **live preview merah** di viewport sebelum `Apply`) dan **`Manual`** (klik Start & End point → **`Space Bar`** cycle area merah yang dihapus → klik / `Enter` / `Q` terapkan).
   - `Remove Spikes`: tool window input `Max Spike Angle (°)` (default `20°`) + **live preview merah** di viewport sebelum `Apply`.
4. Tambahkan integration test di `crates/havex-app/tests/u2_edit_utilities_repair.rs` mencakup seluruh 4 sub-opsi Repair Data, `Space Bar` cycle pada self-intersection & embayed manual, live preview, serta undo/redo bit-exact.
5. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Menu `Smooth String`, `Clip to Polygon`, dan `Set to Boundary` cukup placeholder/disabled sementara; jangan campurkan implementasinya di U2.
```

---

## Prompt Tahap 3 — Slice U3: `Smooth String` & `Clip to Polygon` (`havex-app`)

```text
Kerjakan Slice U3 dari spesifikasi `docs/specs/edit-utilities.md` (prasyarat: Slice U1 & U2 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-utilities.md` (§2.2, §3.2, §3.3, §5), dan kode U2 di `crates/havex-app/`.
2. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi (layer `.hvxgrp` aktif) untuk **`Smooth String`**:
   - Ketiga sub-opsi menyediakan pilihan **`Update Existing`** (replace elemen asli) vs **`Create New`** (buat elemen baru di layer aktif, elemen asli tetap utuh):
     - `Smooth String` (+ shortcut `Ctrl+O` saat elemen terseleksi & `!ctx.wants_keyboard_input()`).
     - `Smooth Approximation` (input `Sampling Factor`).
     - `Smooth Line Bezier` (input `Bezier Sample Factor` default `6.0`, `Vertex Multiplier` default `20` dengan auto-cap `<= 4093` vertex, checkbox `Output Control Points`).
3. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi untuk **`Clip to Polygon`**:
   - Boundary polygon pemotong **boleh di-pick dari layer mana saja yang visible** (*read-only*, tidak pernah dimodifikasi); elemen yang di-clip hanya di **layer `.hvxgrp` aktif**.
   - Mendukung **open string**, **closed polygon**, dan **point**.
   - Ketiga sub-opsi: `Clip to Polygon` (seluruh elemen layer aktif), `Clip Selection Set` (elemen terseleksi di layer aktif), dan `Clip Fence Elements` (hanya elemen yang memotong atau berada di dalam polygon).
   - Ketiga mode: `Delete Outside`, `Delete Inside`, dan `Keep Both`.
4. Tambahkan integration test di `crates/havex-app/tests/u3_edit_utilities_smooth_clip.rs` mencakup:
   - `Update Existing` vs `Create New` pada ketiga mode Smooth + cap 4093 Bezier + undo/redo.
   - Ketiga scope & ketiga mode Clip pada open string, closed polygon, dan point; verifikasi boundary dari layer lain tidak termodifikasi; undo/redo bit-exact.
5. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```

---

## Prompt Tahap 4 — Slice U4: `Set to Boundary` & Penutupan Dokumentasi (`havex-app`, `docs/`)

```text
Kerjakan Slice U4 (tahap akhir) dari spesifikasi `docs/specs/edit-utilities.md` (prasyarat: Slice U1–U3 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/edit-utilities.md` (§2.2, §3.4, §5, §6), `docs/PROGRESS.md`, dan `docs/MILESTONES.md`.
2. Implementasikan workflow lengkap + UI + 1 `EditChangeSet` per aksi untuk **`Set to Boundary`**:
   - 3 sub-opsi: **`Set to Boundary`** (otomatis Trim/Extend), **`Trim to Boundary`** (khusus Trim), **`Extend to Boundary`** (khusus Extend).
   - Boundary referensi (line atau polygon) **boleh di-pick dari layer mana saja yang visible** (*read-only*); elemen target hanya open string di **layer `.hvxgrp` aktif**.
   - Pertahankan tombol `Elements › Extend` (E4) tetap berfungsi normal.
   - Mendukung mode **`Interactive`** (klik elemen satu per satu) dan **`All`** (pilih multi-elemen + klik sisi 1/sisi 2; tandai vertex pertama lebih besar).
   - Pengaturan Z Settings di tool window: **`Use original Z Values`** vs **`Use the Boundary Line Z Values`**.
   - `Q` untuk memilih boundary baru, `Esc` untuk keluar; tolak dengan `WARN` jika perpotongan `> 1000`.
3. Tambahkan integration test di `crates/havex-app/tests/u4_edit_utilities_set_boundary.rs` mencakup:
   - `Set to Boundary`, `Trim to Boundary`, `Extend to Boundary` dalam mode `Interactive` dan `All`.
   - Verifikasi Z hasil dengan `Use original Z Values` vs `Use the Boundary Line Z Values`.
   - Verifikasi boundary dari layer lain tidak berubah + undo/redo bit-exact.
4. Perbarui status dokumen:
   - Ubah status `docs/specs/edit-utilities.md` menjadi `DONE`.
   - Tambahkan baris ringkasan slice **U1–U4** di `docs/PROGRESS.md` (serta `docs/MILESTONES.md` jika relevan).
5. Jalankan Quality Gate penuh sampai 100% PASS tanpa warning:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Laporkan ringkasan akhir seluruh slice U1–U4 dan hasil Quality Gate.
```

---

## Opsi Alternatif — 1 Prompt Penuh (U1–U4 Sekaligus)

Gunakan opsi ini **hanya** jika menjalankan sesi panjang otomatis (mis. dengan `/goal` atau `/teamwork`).

```text
Implementasikan fitur lengkap grup "Utilities" di Ribbon Edit sesuai spesifikasi `docs/specs/edit-utilities.md` dari Slice U1 hingga U4 secara bertahap dan terverifikasi.

Aturan kerja wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, dan `docs/specs/edit-utilities.md` sebelum menulis kode.
2. Kerjakan berurutan per slice vertikal:
   - U1: `havex-geom/src/edit_utilities.rs` (Repair Data 4 sub-opsi, Smooth String 3 sub-opsi + Bezier cap 4093, Clip to Polygon string/polygon/point 3 mode, Set to Boundary Set/Trim/Extend + 2 Z mode).
   - U2: Grup `Utilities` di `RibbonTab::Edit` + Repair Data (`Remove Duplicate Points`, `Remove Self-Intersections` + `Space` cycle, `Remove Embayed Sections` Auto/Manual + live preview merah, `Remove Spikes` + live preview merah).
   - U3: `Smooth String` (3 sub-opsi + `Update Existing`/`Create New`) & `Clip to Polygon` (3 scope × 3 mode, boundary lintas layer visible read-only).
   - U4: `Set to Boundary` (`Set`/`Trim`/`Extend`, `Interactive`/`All`, Z Settings `Original`/`Boundary`, boundary lintas layer read-only, pertahankan `Elements › Extend` E4).
3. Patuhi seluruh aturan mati Havex: 100% `f64` dengan `LocalFrame`, tanpa `.unwrap()`/`.expect()` di kode produksi, mutasi hanya 1 layer `.hvxgrp` aktif (`DEC-020`), dan 1 `EditChangeSet` per aksi.
4. Pastikan seluruh test baru (`u1_edit_utilities`, `u2_edit_utilities_repair`, `u3_edit_utilities_smooth_clip`, `u4_edit_utilities_set_boundary`) lulus.
5. Perbarui `docs/specs/edit-utilities.md` (status DONE) dan `docs/PROGRESS.md` (ringkasan U1–U4).
6. Tutup dengan Quality Gate wajib 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```
