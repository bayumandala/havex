# Prompt Eksekusi — Grup "Selection" di Ribbon Home (Slice SEL1–SEL4)

Dokumen ini berisi prompt siap pakai untuk dieksekusi oleh agent di sesi/chat terpisah berdasarkan spesifikasi di `docs/specs/home-selection.md`.

> **Rekomendasi Eksekusi:** Jalankan **per tahap (SEL1 → SEL2 → SEL3 → SEL4)** satu per satu agar konteks tetap ramping dan tiap tahap langsung lulus Quality Gate. Opsi **1 Prompt Penuh** tersedia di bagian bawah.

---

## Prompt Tahap 1 — Slice SEL1: Engine Fence `f64`, `EntityMetadata` `.hvxgrp` v2 & `.hvxspec` (`havex-geom`, `havex-io`, `havex-domain`)

```text
Kerjakan Slice SEL1 dari spesifikasi `docs/specs/home-selection.md`.

Langkah wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, `docs/specs/home-selection.md` (§3.3, §4, §5), serta file terkait (`crates/havex-geom/src/clip.rs`, `crates/havex-io/src/dxf_reader.rs`, `crates/havex-io/src/hvxgrp.rs`, `crates/havex-domain/src/form_spec.rs`, `crates/havex-io/src/spec_io.rs`). Patuhi aturan mati Havex (`f64` + `LocalFrame`, tanpa `.unwrap()`/`.expect()` di kode produksi).
2. Buat modul baru `crates/havex-geom/src/selection.rs` (dan re-export di `crates/havex-geom/src/lib.rs`) berisi fungsi murni `f64`:
   - `FenceMatchMode { pub inside: bool, pub crossing: bool }`.
   - `filter_lasso_points_2d(points: &[Vec2], min_deviation: f64) -> Vec<Vec2>` (pertahankan titik awal & akhir; saring titik dengan deviasi `< min_deviation`).
   - `point_matches_fence_2d`, `polyline_matches_fence_2d` (tangani poligon fence cekung dengan benar untuk mode `Inside`, `Crossing`, maupun keduanya).
   - `point_matches_polygon_world_xy`, `polyline_matches_polygon_world_xy` dalam `LocalFrame` `f64` (tahan koordinat UTM besar).
   - `wildcard_match_ci(pattern: &str, text: &str) -> bool` (`*` dan `?`, case-insensitive).
3. Tambahkan dukungan `EntityMetadata` (`name`, `group`, `custom: BTreeMap<String, String>`) di `havex-io`:
   - Tambahkan sparse map `pub entity_metadata: BTreeMap<u64, EntityMetadata>` pada `RawImportData` (helper cleanup otomatis saat entry kosong dan saat `delete_*_by_id`).
   - Persist di `HvxGrpLayerMeta` (`crates/havex-io/src/hvxgrp.rs`) dengan `#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]` agar **100% backward-compatible** dengan `.hvxgrp` v1/v2 tanpa bump `HVXGRP_SCHEMA_VERSION`.
4. Tambahkan model `.hvxspec` seleksi di `crates/havex-domain/src/form_spec.rs` & integrasikan dengan `crates/havex-io/src/spec_io.rs`:
   - `SPEC_SUBCATEGORY_SELECTION = "selection"`, `SPEC_FORM_SELECTION_FILTER = "selection_filter"`, `SPEC_FORM_SELECTION_SET = "selection_set"`.
   - `FilterCriterionOp::{Add, Remove}`, `SelectionFilterSpec`, `SelectionSetEntry`, `SelectionSetSpec`.
5. Tambahkan integration test:
   - `crates/havex-geom/tests/sel1_selection_geom.rs` (uji `Inside`, `Crossing`, keduanya, fence cekung, filter `Minimum Deviation`, wildcard `*`/`?`, dan invariansi UTM `(500_000, 9_800_000)` `< 1e-9 m`).
   - `crates/havex-io/tests/sel1_metadata_and_spec.rs` (round-trip `EntityMetadata` di `.hvxgrp` v2, backward-compatibility file tanpa metadata, cleanup saat `delete_*_by_id`, dan round-trip `.hvxspec` filter & selection set).
6. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Jangan ubah kode UI (`havex-app`) pada tahap ini. Laporkan ringkasan perubahan dan jumlah test yang lulus.
```

---

## Prompt Tahap 2 — Slice SEL2: Ribbon `Home › Selection`, Lasso/Fence, `Inside`/`Crossing`, `Hide`/`Show` & `Pick Visible` (`havex-app`)

```text
Kerjakan Slice SEL2 dari spesifikasi `docs/specs/home-selection.md` (prasyarat: Slice SEL1 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/home-selection.md` (§2, §3.3, §3.5, §3.6, §5), serta kode `havex-app` terkait (`panels/ribbon.rs`, `panels/viewport3d.rs`, `state/element_inspect.rs`, `state/mod.rs`).
2. Perbarui `RibbonTab::Home` di `panels/ribbon.rs`:
   - Tambahkan grup **`Selection`** tepat setelah **`View`** (`Data | View | Selection | Graphics | Tools | ...`) dengan 6 menu: `Select Similar`, `Filter`, `Lasso ▾`, `Find Elements ▾`, `Hide ▾`, `Show ▾`, serta tombol **Dialog Box Launcher** di pojok kanan bawah grup untuk membuka **`Lasso Settings`**.
   - Menu `Select Similar`, `Filter`, dan `Find Elements` boleh berupa placeholder/disabled sementara sampai SEL3 & SEL4.
3. Implementasikan workflow **`Lasso` & Fence** + **`Inside`/`Crossing`** + **`Revert to Last Selection`**:
   - State `FenceMatchMode` (`inside`/`crossing`) di dropdown `Lasso ▾` — berlaku konsisten untuk `Lasso Selection`, `Polygon Fence`, `Polygon Element Fence`, dan drag box selection normal.
   - `Lasso Selection` (screen-space 2D free-hand + filter `Minimum Deviation` dari `Lasso Settings`, `Q`/`Esc` keluar).
   - `Polygon Fence` (screen-space 2D multi-titik, `Enter`/`Q` selesai, `Backspace` undo titik, `Esc` batal).
   - `Polygon Element Fence` (klik poligon tertutup existing di viewport → evaluasi **world XY `f64`** via `havex_geom::selection`).
   - `Clear Selection` & penyimpanan `last_selection` pada setiap perubahan selection set.
   - Dialog **`Lasso Settings`** (`Use All Lasso Points` vs `Filter Lasso Selection Polygon` + `Minimum Deviation`).
4. Implementasikan **`Hide` & `Show`** non-destruktif in-memory per sesi (`hidden_elements: HashSet<ViewportElementRef>`):
   - Skip `hidden_elements` saat membangun overlay GPU CAD dan saat normal picking.
   - `Hide` (sembunyikan `selected_elements`), `Hide Layer` (pakai layer terpilih atau pick 1 elemen), `Remove Layer` (unload dari memori, dengan konfirmasi bila layer dirty di Edit Session).
   - `Show` (isolasi hanya `selected_elements`), `All Visible` (kosongkan `hidden_elements`).
   - `Pick Visible` (`InteractionMode::PickVisible`): render seluruh `hidden_elements` sementara ke overlay ghost **abu-abu** (`__havex_hidden_ghost_overlay__`), klik elemen abu-abu untuk menampilkannya kembali, `Q`/`Esc` keluar.
5. Tambahkan integration test di `crates/havex-app/tests/sel2_lasso_and_visibility.rs` mencakup:
   - `Lasso Selection` (dengan `Minimum Deviation`), `Polygon Fence`, `Polygon Element Fence` (world XY UTM), toggle `Inside`/`Crossing`, `Clear Selection`, `Revert to Last Selection`.
   - `Hide`, `Show` (isolate), `Pick Visible` (restore 1 elemen), `All Visible`, `Hide Layer`, `Remove Layer` (termasuk guard dirty layer).
6. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```

---

## Prompt Tahap 3 — Slice SEL3: `Select Similar` & Form `Filter` Lengkap (`havex-app`)

```text
Kerjakan Slice SEL3 dari spesifikasi `docs/specs/home-selection.md` (prasyarat: Slice SEL1 & SEL2 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/home-selection.md` (§3.1, §3.2, §4.3, §5), dan kode SEL2 di `crates/havex-app/` (+ `panels/spec_dialog.rs` untuk pola dialog Load/Save `.hvxspec`).
2. Implementasikan **`Select Similar`**:
   - Aktifkan tombol `Select Similar` di Ribbon `Home › Selection` (aktif bila ada elemen referensi terpilih).
   - Dialog `Select Similar` dengan kriteria atribut nyata Havex (`Like Object`, `Like Colour`, `Like Line`, `Like Weight`, `Like Marker`, `Like Group` — AND logic) dan **Selection Promotion** (`Current Layer Only` / `Current Group / File` / `All Visible Layers`).
3. Implementasikan floating form non-modal **`Filter`**:
   - Counter live jumlah elemen di `selected_elements`.
   - Daftar kriteria atribut nyata Havex (`Like Object`, `Like Colour`, `Like Line`, `Like Weight`, `Like Marker`, `Like Layer Wildcard`, `Like Element Name`, `Like Group`, `Like Metadata`) lengkap dengan checkbox aktif dan toggle **`+` (Add)** / **`-` (Remove)** per kriteria.
   - Seluruh 16 aksi toolbar:
     1. `Clear Selection`
     2. `Filter Current Set`
     3. `Filter and Add All Elements`
     4. `Selection Colours On/Off` (toggle warna highlight seleksi di viewport)
     5. `Save Selection to a File` (+ `Load Selection` dari `specs/selection/selection_set/*.hvxspec`, skip + `WARN` ke Feedback bila entity/layer hilang)
     6. `Restore Hidden Elements on Options`
     7. `Show Hidden Elements Matching Options`
     8. `Load Filter` (`specs/selection/selection_filter/*.hvxspec`)
     9. `Save Filter` (`specs/selection/selection_filter/*.hvxspec`)
     10. `Clear Filter`
     11. `Selection Set Attributes` (**Visual Overrides** in-memory per sesi: `color`, `lineweight_mm`, `linetype` + `Clear Overrides`, non-destruktif terhadap `.hvxgrp`)
     12. `Revert to Last Selection Set`
     13. `Hide Selection Set`
     14. `Show Only Selection Set`
     15. `Restore Hidden Elements`
     16. `Pick Element for a Filter` (klik 1 elemen di viewport untuk auto-isi kriteria form Filter).
4. Tambahkan integration test di `crates/havex-app/tests/sel3_similar_and_filter.rs` mencakup:
   - `Select Similar` (kombinasi kriteria AND + 3 level Selection Promotion).
   - Form `Filter`: Add (`+`) & Remove (`-`), `Filter Current Set` vs `Filter and Add All Elements`, `Pick Element for a Filter`, `Restore/Show Hidden Elements` berbasis opsi filter, `Save/Load Filter` & `Save/Load Selection` `.hvxspec` (termasuk missing entity `WARN`), `Selection Colours On/Off`, dan `Visual Overrides` non-destruktif.
5. Jalankan Quality Gate wajib sampai 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```

---

## Prompt Tahap 4 — Slice SEL4: `Find Elements`, Metadata di Edit Session & Penutupan Dokumentasi (`havex-app`, `docs/`)

```text
Kerjakan Slice SEL4 (tahap akhir) dari spesifikasi `docs/specs/home-selection.md` (prasyarat: Slice SEL1–SEL3 sudah selesai).

Langkah wajib:
1. Baca `AGENTS.md`, `docs/specs/home-selection.md` (§3.4, §4.4, §5, §6), `docs/PROGRESS.md`, `docs/MILESTONES.md`, serta `crates/havex-app/src/state/edit.rs` dan `crates/havex-app/src/panels/element_inspect.rs`.
2. Integrasikan `EntityMetadata` ke **`EntitySnapshot` & `EditCommandStack`** (`crates/havex-app/src/state/edit.rs`):
   - Simpan `metadata: Option<EntityMetadata>` pada setiap varian `EntitySnapshot` (`Point`, `Polyline`, `Text`), perbarui `estimated_bytes`, `capture_from_raw`, dan `apply_change` agar mutasi metadata 100% Undo/Redo bit-exact (`DEC-020`).
3. Implementasikan **`Find Elements`** (read-only kapan saja pada layer loaded/visible):
   - Aktifkan dropdown `Find Elements ▾` di Ribbon `Home › Selection`:
     - `Find by Name` (preselect `Name`), `Find by Group` (preselect `Group`), `Find by Metadata` (bebas pilih dari seluruh tag yang ada di layer loaded).
     - Dialog `Find Elements by Metadata` (`Metadata Name` dropdown + `Search string` substring case-insensitive + `Apply` / `OK`) → highlight hasil di `selected_elements` + log ke Feedback Console.
4. Implementasikan **Edit Metadata (HANYA dalam Edit Session pada 1 layer `.hvxgrp` aktif; 1 `EditChangeSet` per aksi)**:
   - `Add Name Value` (`Metadata Name` terkunci `Name`), `Add Group Value` (`Metadata Name` terkunci `Group`), `Add Metadata` (tambah baru atau update custom tag pada 1/banyak elemen terpilih di layer aktif).
   - **`Manage Metadata`** (klik kanan layer di `Layer Tree` / `Project Explorer`, aktif hanya untuk layer aktif Edit Session): `Add new metadata to all Elements`, `Update metadata value on all Elements`, `Remove specific metadata from all Elements` (larang hapus `Name` & `Group`), dengan `Apply` / `OK` dalam 1 `EditChangeSet`.
   - Tampilkan `Name`, `Group`, dan `Custom Metadata` di tab `Attributes` pada `Element Details` (`panels/element_inspect.rs`) untuk single-element selection, dan izinkan edit langsung saat berada di Edit Session aktif (1 `EditChangeSet`).
5. Tambahkan integration test di `crates/havex-app/tests/sel4_metadata_and_find.rs` mencakup:
   - `Find by Name`, `Find by Group`, `Find by Metadata` (di luar maupun di dalam Edit Session).
   - Penolakan mutasi metadata di luar Edit Session.
   - `Add Name Value`, `Add Group Value`, `Add Metadata`, `Manage Metadata` (Add/Update/Remove + proteksi `Name`/`Group`), edit via `Element Details`, Undo/Redo bit-exact, serta `Save Edits` → reload `.hvxgrp` v2 round-trip.
6. Perbarui status dokumen:
   - Ubah status `docs/specs/home-selection.md` menjadi `DONE`.
   - Tambahkan ringkasan slice **SEL1–SEL4** di `docs/PROGRESS.md` dan `docs/MILESTONES.md`.
7. Jalankan Quality Gate penuh sampai 100% PASS tanpa warning:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`

Laporkan ringkasan akhir seluruh slice SEL1–SEL4 dan hasil Quality Gate.
```

---

## Opsi Alternatif — 1 Prompt Penuh (SEL1–SEL4 Sekaligus)

Gunakan opsi ini **hanya** jika menjalankan sesi panjang otomatis (mis. dengan `/goal` atau `/teamwork`).

```text
Implementasikan fitur lengkap grup "Selection" di Ribbon Home sesuai spesifikasi `docs/specs/home-selection.md` dari Slice SEL1 hingga SEL4 secara bertahap dan terverifikasi.

Aturan kerja wajib:
1. Baca `AGENTS.md`, `docs/PROGRESS.md`, dan `docs/specs/home-selection.md` sebelum menulis kode.
2. Kerjakan berurutan per slice vertikal:
   - SEL1: `havex-geom/src/selection.rs` (`Inside`/`Crossing` 2D & UTM `f64`, `filter_lasso_points_2d`, `wildcard_match_ci`), `EntityMetadata` sparse map di `RawImportData` & `.hvxgrp` v2 backward-compatible, serta `.hvxspec` (`SelectionFilterSpec`, `SelectionSetSpec`).
   - SEL2: Grup `Selection` di `RibbonTab::Home` (setelah `View`) + `Lasso Settings`, `Lasso Selection` (screen-space), `Polygon Fence` (screen-space), `Polygon Element Fence` (world XY `f64`), `Clear Selection`, `Inside`/`Crossing`, `Revert to Last Selection`, `Hide`/`Hide Layer`/`Remove Layer`/`Show`/`Pick Visible` (ghost abu-abu)/`All Visible`.
   - SEL3: Dialog `Select Similar` (atribut nyata Havex + `Selection Promotion`) & floating form `Filter` lengkap (counter, `+`/`-`, `Pick Element for a Filter`, 16 aksi toolbar termasuk `Save/Load Filter`, `Save/Load Selection`, `Selection Colours On/Off`, dan `Visual Overrides` per sesi).
   - SEL4: `Find Elements` (`Find by Name`/`Group`/`Metadata`), integrasi `EntityMetadata` ke `EntitySnapshot`/`EditCommandStack` (`DEC-020`), `Add Name Value`, `Add Group Value`, `Add Metadata`, `Manage Metadata` (bulk layer aktif Edit Session), dan tampilan/edit metadata di `Element Details`.
3. Patuhi seluruh aturan mati Havex: 100% `f64` + `LocalFrame`, tanpa `.unwrap()`/`.expect()` di kode produksi, mutasi metadata hanya di dalam Edit Session pada 1 layer `.hvxgrp` aktif dalam 1 `EditChangeSet` per aksi, dan backward-compatible penuh dengan `.hvxgrp` v1/v2.
4. Pastikan seluruh test baru (`sel1_selection_geom`, `sel1_metadata_and_spec`, `sel2_lasso_and_visibility`, `sel3_similar_and_filter`, `sel4_metadata_and_find`) lulus.
5. Perbarui `docs/specs/home-selection.md` (status DONE), `docs/PROGRESS.md`, dan `docs/MILESTONES.md`.
6. Tutup dengan Quality Gate wajib 100% PASS:
   - `cargo fmt --check`
   - `cargo clippy --all-targets -- -D warnings`
   - `cargo test --workspace`
```
