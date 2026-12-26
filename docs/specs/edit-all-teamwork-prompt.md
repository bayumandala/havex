# Master Prompt `/teamwork` — Edit Ribbon Lengkap (Points P1–P4 + Segments S1–S4 + Utilities U1–U4)

Copy-paste prompt di bawah ini ke chat baru dengan `/teamwork`. Strategi orkestrasi dibagi menjadi 4 fase agar worker dapat bekerja paralel pada modul independen tanpa konflik merge, dan tetap menjaga Quality Gate pada tiap transisi fase.

```text
/teamwork Implementasikan seluruh fitur baru pada Ribbon "Edit" di Havex sesuai 3 dokumen spesifikasi berikut:
1. `docs/specs/edit-points.md` (Grup `Points`: Slice P1–P4)
2. `docs/specs/edit-segments.md` (Grup `Segments`: Slice S1–S4)
3. `docs/specs/edit-utilities.md` (Grup `Utilities`: Slice U1–U4)

### Aturan Mati & Guardrails Wajib (Semua Worker)
- Baca `AGENTS.md`, `docs/PROGRESS.md`, dan `docs/specs/edit-elements.md` sebelum menulis kode.
- Wajib `f64` penuh dengan `LocalFrame` di seluruh kalkulasi geometri (tahan koordinat UTM `(500_000, 9_800_000)` galat `< 1e-9 m`).
- Dilarang `.unwrap()` dan `.expect()` di kode produksi (hanya boleh di `#[cfg(test)]`).
- Semua mutasi elemen hanya pada **1 layer `.hvxgrp` aktif** dalam Edit Session (`DEC-020`), dan setiap aksi menghasilkan **tepat 1 `EditChangeSet`** (Undo/Redo bit-exact).
- Khusus `Clip to Polygon` dan `Set to Boundary`: boundary referensi boleh di-pick dari **layer lain yang visible** (*read-only*).
- Pertahankan tombol `Elements › Extend` (E4) tetap berfungsi, dan hapus tombol toggle `Edit Points` lama dari grup `Elements` (digantikan grup `Points`).
- Layout akhir `RibbonTab::Edit`: `Session | Elements | Points | Segments | Utilities | Snap`.

### Rencana Orkestrasi Tim (4 Fase)

**Fase 1 — Engine Geometri `havex-geom` (PARALEL 3 Worker Independen)**
- **Worker Geom-Points (P1):** Buat `crates/havex-geom/src/edit_points.rs` + test `crates/havex-geom/tests/p1_edit_points.rs` sesuai `docs/specs/edit-points.md` §6–§7.
- **Worker Geom-Segments (S1):** Buat `crates/havex-geom/src/edit_segments.rs` + test `crates/havex-geom/tests/s1_edit_segments.rs` sesuai `docs/specs/edit-segments.md` §5–§6.
- **Worker Geom-Utilities (U1):** Buat `crates/havex-geom/src/edit_utilities.rs` + test `crates/havex-geom/tests/u1_edit_utilities.rs` sesuai `docs/specs/edit-utilities.md` §4–§5.
- **Gate Fase 1 (Koordinator):** Integrasikan re-export di `crates/havex-geom/src/lib.rs` (dan varian `GeomError` di `error.rs` bila perlu). Pastikan `cargo test -p havex-geom` dan `cargo clippy -p havex-geom --all-targets -- -D warnings` 100% PASS sebelum masuk Fase 2.

**Fase 2 — Fondasi UI & Grup `Points` (`havex-app`: P2 → P3 → P4)**
- Implementasikan **Global Drafting Constraints** (`Ctrl+D` Lock Distance 2D, `Ctrl+A` Lock Grid Azimuth XY, `Ctrl+F` Lock Z, guard `!ctx.wants_keyboard_input()`, fallback `Z = 0.0` di ruang kosong tanpa snap `S`/`E`).
- Implementasikan **Interactive Path Picking** (klik Start → highlight jalur mengikuti arah gerak mouse menyusuri elemen, mendukung busur pendek & panjang closed polygon → klik End; klik Start 2x = 1 vertex).
- Bangun grup **`Points`** di `RibbonTab::Edit` (hapus tombol `Edit Points` lama di `Elements`) dan lengkapi seluruh 7 perintah (12 sub-opsi): `Edit Z` (`Absolute`/`Relative`), `Update Select Vertices` (`Relative ΔZ`), `Insert` (`Q` ganti segmen), `Insert All`, `Delete`, `Delete Range`, `Delete By Number` (label 1-based), `Move`, `Move All`, `Reverse`, `Reorder` (closed & open wrap-around), `Filter` (7 metode + live preview merah) + Minimum Vertex Guard (`< 2` open / `< 3` closed tolak otomatis tanpa menghapus elemen).
- Pisahkan state/handler per grup ke modul terpisah (mis. `state/edit_points_tool.rs`, dll.) agar Fase 3 bersih.
- Pastikan test `p2_edit_points_move_insert.rs`, `p3_edit_points_z_delete.rs`, `p4_edit_points_order_filter.rs` lulus + `cargo check --workspace` bersih sebelum masuk Fase 3.

**Fase 3 — Grup `Segments` (S2–S4) & Grup `Utilities` (U2–U4) di `havex-app` (Bisa Paralel per Modul + Integrasi Koordinator)**
- **Worker UI-Segments (S2–S4):** Implementasikan modul state/dialog `Segments` memakai ulang Global Drafting Constraints & Interactive Path Picking dari Fase 2: `Delete` (polygon→1 open string, open tengah→2 open string), `Move`/`Move Centre`/`Move Fixed`, `Rotate` (3 langkah: segmen → pivot/`Enter` midpoint → putar), `Intersect & Trim` (`Space Bar` toggle `Z1`/`Z2` + checkbox `Connect Intersected Segments`), `Grade` (`%`/`1:n`/`Deg`, vertex luar tetap) & `Uniform Grade`, plus test `s2_edit_segments_delete_move_rotate.rs`, `s3_edit_segments_intersect_trim.rs`, `s4_edit_segments_grade.rs`.
- **Worker UI-Utilities (U2–U4):** Implementasikan modul state/dialog `Utilities`: `Repair Data` (4 sub-opsi: duplicate, self-intersection `Space` cycle, embayed Auto `Max Neck Width` + `Remove Spikes` live preview merah & Manual `Space` cycle, spikes live preview merah), `Smooth String` (3 sub-opsi + opsi `Update Existing`/`Create New` + Bezier cap 4093 & `Output Control Points` + `Ctrl+O`), `Clip to Polygon` (3 scope × 3 mode, string/polygon/point, boundary lintas layer visible read-only), `Set to Boundary` (`Set`/`Trim`/`Extend`, `Interactive`/`All`, Z Settings `Original`/`Boundary`, boundary lintas layer read-only), plus test `u2_edit_utilities_repair.rs`, `u3_edit_utilities_smooth_clip.rs`, `u4_edit_utilities_set_boundary.rs`.
- **Integrasi Fase 3 (Koordinator):** Sambungkan kedua grup (`Segments` & `Utilities`) ke `panels/ribbon.rs`, `panels/viewport3d.rs`, dan `panels/edit_dialogs.rs` tanpa konflik.

**Fase 4 — Verifikasi QA Penuh & Penutupan Dokumentasi**
- **Worker QA:** Audit seluruh invariant `AGENTS.md` (tidak ada `.unwrap()`/`.expect()` di produksi, 100% `f64` UTM, 1 `EditChangeSet` per aksi, undo/redo bit-exact, tidak memodifikasi `test_data/`).
- Perbarui status `docs/specs/edit-points.md`, `docs/specs/edit-segments.md`, dan `docs/specs/edit-utilities.md` menjadi `DONE`, serta catat ringkasan slice **P1–P4, S1–S4, U1–U4** di `docs/PROGRESS.md` (dan `docs/MILESTONES.md` jika relevan).
- Tutup dengan Quality Gate wajib 100% PASS tanpa error maupun warning:
  1. `cargo fmt --check`
  2. `cargo clippy --all-targets -- -D warnings`
  3. `cargo test --workspace`
```
