# Spec: Sistem Penyimpanan Data Proyek Havex v2 (Project Storage & Minescape Sidecar)

**Status:** Approved for Implementation (Hasil Sesi `/grill-me` bersama Owner)  
**Tanggal:** 2026-12-20  
**Scope Crate:** `havex-domain`, `havex-io`, `havex-app` (plus test suite & verifikasi `havex-cli` bila relevan)  
**Referensi Terkait:** `AGENTS.md`, `docs/PRD_ARCHITECTURE.md` (Bab 7), `docs/PROGRESS.md` (`DEC-016`)

---

## 1. Latar Belakang & Tujuan

Pada Havex v0.1, proyek disimpan dalam folder berakhiran `.havex/` (`nama.havex/project.json` + `layers/*.hvxbin`). Seiring Havex kini mendukung pengeditan file desain `.dgn` di lokasi mana pun, diperlukan sistem penyimpanan proyek yang:

1. **Familiar untuk engineer tambang (1 proyek = 1 folder nama proyek)** seperti pola MineScape (`SNK_P8_14_UG_SEP26/`), tanpa mewarisi kelemahan MineScape (30+ folder kaku berbasis tool/ekstensi dan ribuan file `.dgn` menumpuk datar).
2. **Tetap fleksibel (Dual-Mode & Hybrid):** bisa membuka/mengedit file lepas di mana pun (Standalone), sekaligus mengelola proyek terstruktur yang bisa memadukan aset internal proyek dan file eksternal (`[External]`) secara aman.
3. **Interoperabel secara non-destruktif dengan folder proyek MineScape existing:** cukup pilih folder proyek MineScape (yang berisi `.mnsproject`) untuk langsung bekerja tanpa memodifikasi struktur atau file MineScape.
4. **Aman terhadap kehilangan data & konflik edit bersamaan:** proteksi tulis 3 lapis untuk file `.dgn` (deteksi perubahan eksternal, rolling backup otomatis, dan atomic write).

---

## 2. Keputusan Arsitektur Terkunci

| ID | Aspek | Keputusan |
|---|---|---|
| **PS-01** | Mode Kerja | **Dual-mode:** mendukung pembukaan/edit file lepas (`.dgn`/`.dxf`/`.dat` di lokasi mana pun tanpa proyek) *sekaligus* mode Proyek Terkelola. |
| **PS-02** | Kepemilikan File | **Hybrid:** aset proyek tersimpan terkelola di folder proyek; file dari luar proyek bisa di-link dengan badge **`[External]`** di Layer Tree + klik kanan **"Import / Save As into Project"** untuk duplikasi ke proyek. |
| **PS-03** | Struktur Root Proyek | **1 proyek = 1 folder biasa dengan nama proyek** (mis. `Pit8_Dec2026/`). Folder kerja manusia berada di root, sedangkan metadata & cache internal disimpan di subfolder **`.havex/`**. |
| **PS-04** | Folder Kerja Inti | **4 folder kerja *on-demand*** (baru dibuat saat dipakai) yang mendukung **subfolder bebas** di dalamnya: `designs/`, `imports/`, `exports/`, dan `reports/`. |
| **PS-05** | Interoperabilitas MineScape | Mendukung **Minescape Sidecar** secara non-destruktif: saat folder berisi `.mnsproject` dibuka, Havex membaca `MNS_ORIGINX/Y/Z`, `MNS_DGNUNIT`, dan `MNS_DESCRIPTION`, menampilkan folder MineScape (`designs/`, `autocad/`, `data/`, dll.) di Project Explorer, dan menyimpan state Havex secara *lazy* ke `.havex/` (baru dibuat saat Save pertama). |
| **PS-06** | Format Kerja | `.dgn` di `designs/` menjadi working file desain CAD/string agar kompatibel bolak-balik dengan MineScape; `.hvxbin` di `.havex/layers/` dipakai untuk TIN/surface, boundary, point cloud, dan cache cepat Havex. |
| **PS-07** | Pemisahan Panel UI | Pisahkan **Project Explorer** (struktur folder fisik disk + daftar `External Links`) dan **Layer Tree** (hanya group/layer aktif yang dimuat di viewport 3D). |
| **PS-08** | Proteksi Edit `[External]` | File `[External]` di dalam proyek bersifat **Read-Only by default**. Tersedia aksi 1-klik **"Import / Save As into Project"** atau **"Unlock Edit In-Place"** (dengan konfirmasi eksplisit). |
| **PS-09** | Portabilitas Path & Missing Link | Semua aset internal wajib memakai **relative path** terhadap root proyek. Aset `[External]` menyimpan `abs_path` + `rel_path_hint` (opsional jika satu drive). Jika file eksternal hilang saat dibuka di PC lain, proyek tetap terbuka normal dengan status **`[External · Missing]`** + aksi klik kanan **"Relink File..."**. |
| **PS-10** | Routing Ekspor Default | Di mode Proyek, dialog Save As otomatis mengarah ke `exports/` untuk ekspor CAD/spasial (`.dxf`) dan `reports/` untuk laporan perhitungan (`.csv`/`.xlsx`), membuat folder secara *on-demand*. |
| **PS-11** | Proteksi Save `.dgn` | Setiap penyimpanan `.dgn` wajib menerapkan 3 lapis proteksi: (1) deteksi modifikasi eksternal (`mtime` + size/SHA-256), (2) rolling backup 5 versi di `.havex/backups/`, dan (3) atomic write (temp file + `sync_all` + rename). |
| **PS-12** | Migrasi Skema (`DEC-016`) | `project.json` naik ke **`schema_version = 2`** dengan **fallback reader untuk v1** (`nama.havex/project.json`) agar proyek/test v0.1 tetap terbaca dan dapat disimpan ulang ke v2. |
| **PS-13** | Folder Biasa (Non-Proyek) | Jika user memilih folder tanpa `.havex/` dan tanpa `.mnsproject` via *Open Project*, Havex menawarkan *"Initialize as Havex Project?"*. Jika Cancel, sesi tetap di mode Standalone; user tetap bisa menyimpan proyek ke folder mana pun nanti lewat *File → Save Project As...*. |

---

## 3. Struktur Folder & Matriks Deteksi Proyek

### 3.1 Struktur Folder Proyek Native Havex
```text
NamaProyek/
├── designs/                     # [on-demand] File desain kerja (.dgn, string), bebas subfolder (mis. pit8/2026-12/)
├── imports/                     # [on-demand] Data mentah yang di-adopt/copy (.dxf, .dat, .csv)
├── exports/                     # [on-demand] Default tujuan ekspor CAD/spasial (.dxf TIN, kontur, cross-section)
├── reports/                     # [on-demand] Default tujuan laporan perhitungan (.csv, .xlsx volume/SR/overdig)
└── .havex/                      # Internal Havex (metadata, cache, audit, backup)
    ├── project.json             # Manifest proyek v2
    ├── layers/                  # Geometri biner terkompresi zstd (.hvxbin)
    │   ├── 01_topo_202612.hvxbin
    │   └── 02_pit_design.hvxbin
    ├── diagnostics/
    │   └── last_import_report.json
    └── backups/                 # Rolling backup .dgn (maks 5 versi per file sumber)
        └── design_pit8_20261220_113000.dgn
```

### 3.2 Struktur Folder Minescape Sidecar (Non-Destruktif)
Ketika user membuka folder proyek MineScape (mis. `E:\10. Projects\01. Minescape\Pit 8-14\SNK_P8_14_UG_SEP26`):
- Havex **tidak pernah** mengubah `.mnsproject` atau memindahkan file MineScape.
- Saat baru dibuka (belum di-Save), folder `.havex/` **belum dibuat** di disk (zero disk mutation saat inspeksi).
- Saat user menekan **File → Save Project**, Havex membuat `.havex/` di dalam root folder MineScape tersebut untuk menyimpan `project.json`, `layers/*.hvxbin`, `diagnostics/`, dan `backups/`.
- Project Explorer menampilkan folder relevan yang sudah ada di root (`designs/`, `autocad/`, `data/`, `excel/`, `reports/`, `exports/`, `imports/`, dll.) dan menyembunyikan folder sistem/internal seperti `.havex/`, `.git/`.

### 3.3 Matriks Deteksi saat `File → Open Project...`

| Kondisi Folder Terpilih | Hasil Deteksi (`ProjectOpenKind`) | Perilaku Havex |
|---|---|---|
| Ada `<dir>/.havex/project.json` | `HavexV2` (Native atau MinescapeSidecar sesuai field `mode`) | Langsung muat proyek v2. |
| Ada `<dir>/project.json` (format v1 lama, mis. `*.havex/`) | `HavexV1Legacy` | Muat dengan fallback reader v1; tawarkan migrasi ke v2 saat Save. |
| Tidak ada `.havex/`, ada `<dir>/.mnsproject` | `MinescapeSidecarNew` | Langsung buka tanpa dialog initialize; baca origin/unit dari `.mnsproject`; buat `.havex/` secara *lazy* saat Save pertama. |
| Tidak ada `.havex/`, tidak ada `.mnsproject` | `UninitializedFolder` | Tampilkan dialog *"Initialize as Havex Project?"*. Jika OK → buat proyek baru di memori (simpan `.havex/` saat Save); jika Cancel → tetap di mode Standalone. |

---

## 4. Kontrak API & Model Data

> **Aturan Mutlak (`AGENTS.md`):** Seluruh koordinat origin wajib `f64`. Dilarang `.unwrap()` / `.expect()` di kode produksi & parser; wajib `Result<T, E>` terstruktur (`thiserror`). Semua path relatif wajib melewati proteksi *path traversal* (tolak `..`, root/prefix drive pada path internal).

### 4.1 `havex-domain` (`crates/havex-domain/src/`)

1. **`project.rs`** — Pembaruan skema `Project` ke `schema_version = 2`:
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
   #[serde(rename_all = "snake_case")]
   pub enum ProjectMode {
       #[default]
       Native,
       MinescapeSidecar,
   }

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   #[serde(tag = "type", rename_all = "snake_case")]
   pub enum AssetOrigin {
       /// Aset milik proyek, selalu relatif terhadap root proyek (mis. "designs/pit8/topo.dgn").
       Internal {
           rel_path: String,
       },
       /// Aset eksternal di luar folder proyek.
       External {
           abs_path: String,
           #[serde(default)]
           rel_path_hint: Option<String>,
           /// Default false (Read-Only) demi keamanan file eksternal.
           #[serde(default)]
           writable_unlocked: bool,
       },
   }

   #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
   #[serde(rename_all = "snake_case")]
   pub enum ExternalLinkStatus {
       Available,
       Missing,
   }

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   pub struct ExternalLinkMeta {
       pub id: String,
       pub display_name: String,
       pub origin: AssetOrigin, // harus External
       #[serde(default)]
       pub last_known_sha256: Option<String>,
   }
   ```
   - Pada `Project`:
     - `pub const CURRENT_SCHEMA_VERSION: u32 = 2;`
     - `pub const MIN_SUPPORTED_SCHEMA_VERSION: u32 = 1;`
     - Tambah field dengan `#[serde(default)]` agar deserialisasi aman:
       - `pub mode: ProjectMode`
       - `pub external_links: Vec<ExternalLinkMeta>`
       - `pub minescape_description: Option<String>` (opsional dari `.mnsproject`)

2. **`layer.rs`** — Pembaruan `LayerMeta`:
   - Tambah field opsional dengan `#[serde(default)]`:
     - `pub group_name: Option<String>` (mis. nama file `.dgn` sumber atau virtual group di Layer Tree)
     - `pub source_origin: Option<AssetOrigin>` (menentukan badge `[External]` vs internal dan status Read-Only)
   - Helper method non-breaking:
     - `pub fn is_external(&self) -> bool`
     - `pub fn is_writable(&self) -> bool` (Internal → `true`; External → `writable_unlocked`)

### 4.2 `havex-io` (`crates/havex-io/src/`)

1. **`mnsproject.rs` (File Baru)** — Parser `.mnsproject` read-only:
   ```rust
   #[derive(Debug, Clone, PartialEq)]
   pub struct MnsProjectMeta {
       pub description: Option<String>,
       pub version: Option<String>,
       pub origin: Option<[f64; 3]>, // MNS_ORIGINX, MNS_ORIGINY, MNS_ORIGINZ (f64 penuh!)
       pub dgn_unit: Option<String>, // mis. "Metres"
       pub quadrant: Option<i32>,
   }

   pub fn parse_mnsproject_str(content: &str) -> Result<MnsProjectMeta, IoError>;
   pub fn parse_mnsproject_file(path: &Path) -> Result<MnsProjectMeta, IoError>;
   ```
   - Tangani komentar `# ...`, spasi sekitar `=`, tanda kutip `"..."`, CRLF/LF, UTF-8 BOM. Nilai numerik tidak valid menghasilkan warning/error terstruktur (nol panic).

2. **`safe_write.rs` (File Baru)** — Proteksi tulis `.dgn` & file proyek 3 lapis:
   ```rust
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct FileFingerprint {
       pub len: u64,
       pub modified_unix_nanos: Option<u128>,
       pub sha256: String,
   }

   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct SafeWriteOptions {
       /// Direktori backup (mis. `<project_root>/.havex/backups`). None untuk standalone tanpa backup dir proyek.
       pub backup_dir: Option<PathBuf>,
       /// Jumlah maksimum rolling backup per file sumber (default: 5).
       pub max_backups: usize,
       /// Fingerprint saat file terakhir dimuat oleh Havex; jika berbeda dengan disk, kembalikan `IoError::ExternalModificationConflict`.
       pub expected_fingerprint: Option<FileFingerprint>,
   }

   pub fn compute_file_fingerprint(path: &Path) -> Result<FileFingerprint, IoError>;
   pub fn safe_write_bytes_with_backup(
       target_path: &Path,
       bytes: &[u8],
       options: &SafeWriteOptions,
   ) -> Result<FileFingerprint, IoError>;
   ```
   - Alur `safe_write_bytes_with_backup`:
     1. Jika `target_path` ada & `expected_fingerprint` diset → hitung fingerprint disk saat ini; jika `len`, `modified_unix_nanos`, atau `sha256` tidak cocok → kembalikan `IoError::ExternalModificationConflict { path, expected, actual }`.
     2. Jika `target_path` ada & `backup_dir` diset → buat `backup_dir` (*on-demand*), salin file lama ke `<stem>_<UTC_timestamp>.<ext>`, lalu pangkas backup lama untuk `<stem>` agar hanya menyisakan `max_backups` (default 5) terbaru.
     3. Atomic write: tulis ke sibling temp file (`.<filename>.<pid>.tmp`) → `flush()` + `sync_all()` → rename ke `target_path`.

3. **`project_io.rs` (Pembaruan)** — Layout v2, Fallback v1, Adopt & Relink:
   - Konstanta folder kerja:
     - `pub const HAVEX_INTERNAL_DIR: &str = ".havex";`
     - `pub const PROJECT_DESIGNS_DIR: &str = "designs";`
     - `pub const PROJECT_IMPORTS_DIR: &str = "imports";`
     - `pub const PROJECT_EXPORTS_DIR: &str = "exports";`
     - `pub const PROJECT_REPORTS_DIR: &str = "reports";`
     - `pub const PROJECT_BACKUPS_DIR: &str = "backups";`
   - Enum & fungsi publik:
     - `pub enum ProjectOpenKind { HavexV2, HavexV1Legacy, MinescapeSidecarNew, UninitializedFolder }`
     - `pub enum ExportCategory { CadDxf, ReportCsvOrExcel }`
     - `pub enum AdoptTargetFolder { Designs, Imports }`
     - `pub fn detect_project_folder(dir: &Path) -> ProjectOpenKind`
     - `pub fn load_project(project_dir: &Path) -> Result<ProjectBundle, IoError>` (otomatis menangani `HavexV2`, `HavexV1Legacy`, dan `MinescapeSidecarNew` tanpa menulis ke disk!)
     - `pub fn save_project(project_dir: &Path, bundle: &ProjectBundle) -> Result<(), IoError>` (menulis ke `<project_dir>/.havex/project.json` v2 + `.havex/layers/*.hvxbin` + `.havex/diagnostics/...` secara atomic)
     - `pub fn resolve_asset_path(project_root: &Path, origin: &AssetOrigin) -> Result<(PathBuf, ExternalLinkStatus), IoError>` (cek `rel_path` untuk internal dengan guard path traversal; untuk external cek `abs_path` lalu fallback `rel_path_hint`; jika tidak ada di disk kembalikan `ExternalLinkStatus::Missing` tanpa error fatal)
     - `pub fn adopt_external_asset(project_root: &Path, source_path: &Path, target_folder: AdoptTargetFolder, subfolder: Option<&str>, file_name_override: Option<&str>) -> Result<AssetOrigin, IoError>` (membuat folder target *on-demand*, salin secara atomic tanpa menimpa file berbeda tanpa konfirmasi, kembalikan `AssetOrigin::Internal { rel_path }`)
     - `pub fn ensure_export_dir(project_root: &Path, category: ExportCategory) -> Result<PathBuf, IoError>` (`exports/` untuk `CadDxf`, `reports/` untuk `ReportCsvOrExcel`)
     - `pub fn list_project_workspace_entries(project_root: &Path, mode: ProjectMode) -> Result<Vec<ProjectFsEntry>, IoError>` (scan folder proyek dengan mengabaikan `.havex/`, `.git/`, dan file temp)

4. **`error.rs` (Pembaruan `IoError`)**:
   - Tambah varian terstruktur:
     - `ExternalModificationConflict { path: PathBuf }`
     - `ReadOnlyExternalAsset { path: PathBuf }`
     - `InvalidMnsProject { path: PathBuf, reason: String }`

---

## 5. Desain UX & Alur UI (`havex-app`)

1. **Panel Dock Baru: `Project Explorer` (`crates/havex-app/src/panels/project_explorer.rs`)**
   - Menampilkan tree folder fisik di root proyek (`designs/`, `imports/`, `exports/`, `reports/`, plus folder MineScape seperti `autocad/`, `data/`, `excel/` saat mode `MinescapeSidecar`).
   - Bagian terpisah di bawah tree: **`External Links`** (daftar file eksternal yang tertaut ke proyek, menampilkan status normal atau `[Missing]`).
   - Aksi cepat: klik ganda untuk buka/muat file ke viewport, tombol **Refresh**, serta *filter/search* nama file (penting karena folder `designs/` MineScape bisa berisi 1.800+ `.dgn`).

2. **Pembaruan `Layer Tree` (`crates/havex-app/src/panels/layer_tree.rs`)**
   - Hanya menampilkan group/layer yang sedang aktif di viewport 3D.
   - Setiap group/layer dengan `source_origin = External` menampilkan badge visual jelas di sebelah namanya:
     - **`[External]`** (dan ikon gembok jika masih Read-Only, atau tanda *Unlocked* jika di-unlock).
     - **`[External · Missing]`** (warna warning) jika file tidak ditemukan di disk.
   - **Context Menu Klik Kanan pada Item `[External]`:**
     - **Import / Save As into Project...** → modal kecil memilih tujuan (`designs/` atau `imports/`, opsional subfolder & nama file) → memanggil `adopt_external_asset` via background worker → memperbarui `source_origin` menjadi `Internal` dan menghilangkan badge `[External]`.
     - **Unlock Edit In-Place** / **Lock Read-Only** → toggle `writable_unlocked` (saat unlock pertama kali tampilkan dialog konfirmasi bahwa Save akan menulis ke file eksternal di lokasinya).
     - **Relink File...** → buka file dialog (`rfd`) untuk menunjuk lokasi baru file eksternal dan memperbarui `abs_path` + `rel_path_hint`.

3. **Alur Menu `File` (`app.rs` & `state.rs`)**
   - **Open Project...**: panggil `detect_project_folder`:
     - `HavexV2` / `HavexV1Legacy` / `MinescapeSidecarNew` → langsung muat via `worker.rs`.
     - `UninitializedFolder` → tampilkan modal *"Folder ini belum merupakan proyek Havex. Inisialisasi sebagai proyek Havex?"* (**OK** / **Cancel**). Jika Cancel → tetap di mode Standalone.
   - **Save Project (`Ctrl+S`)**:
     - Jika sedang dalam mode Proyek (termasuk `MinescapeSidecarNew` yang belum punya `.havex/`) → tulis `.havex/project.json` v2 secara atomic.
     - Jika sedang dalam mode Standalone → otomatis arahkan ke **Save Project As...** (pilih/buat folder proyek).
   - **Save `.dgn` dengan Conflict Handling**:
     - Jika file `[External]` masih Read-Only → tolak overwrite diam-diam dan tawarkan *"Import ke Proyek"* atau *"Unlock Edit In-Place"*.
     - Jika `safe_write_bytes_with_backup` mengembalikan `ExternalModificationConflict` → tampilkan modal 3 pilihan: **Reload from Disk**, **Overwrite (buat backup dulu)**, atau **Save As Copy ke `designs/`**.
   - **Default Routing Dialog Export**:
     - Saat mode Proyek aktif, `rfd::FileDialog::set_directory(...)` otomatis diarahkan ke `ensure_export_dir(project_root, ...)` (`exports/` untuk DXF, `reports/` untuk CSV/Excel).

---

## 6. Pembagian Tanggung Jawab (Write Scope) & Urutan Merge

Untuk mencegah konflik *merge* dan menjaga batas tanggung jawab antar-crate, implementasi dibagi menjadi **3 fase berurutan**:

```mermaid
flowchart LR
    P1["Fase 1: Caitlin\nhavex-domain + havex-io"] --> R1["Review Sabrina\n+ Merge ke main"]
    R1 --> P2["Fase 2: Paige\nhavex-app"]
    P2 --> R2["Review Sabrina\n+ Merge ke main"]
    R2 --> P3["Fase 3: Pauline\nQA, Integration Tests & Gate"]
    P3 --> R3["Final Review Sabrina\n+ Rilis"]
```

### Fase 1 — Caitlin (Core Data Model & Storage Engine)
- **Write Scope Eksklusif:**
  - `crates/havex-domain/src/project.rs`
  - `crates/havex-domain/src/layer.rs`
  - `crates/havex-domain/src/lib.rs`
  - `crates/havex-io/src/mnsproject.rs` *(baru)*
  - `crates/havex-io/src/safe_write.rs` *(baru)*
  - `crates/havex-io/src/project_io.rs`
  - `crates/havex-io/src/error.rs`
  - `crates/havex-io/src/lib.rs`
  - Unit test dasar di modul terkait (`#[cfg(test)]` & update `crates/havex-io/tests/m6_1_persistence.rs` bila tanda tangan API berubah)
- **Dilarang Disentuh oleh Caitlin:** `crates/havex-app/`, `crates/havex-render/`, `crates/havex-geom/`.
- **Deliverable & Definition of Done Fase 1:**
  - Seluruh struct & fungsi kontrak pada Bagian 4 terimplementasi bersih tanpa `.unwrap()`/`.expect()` di kode produksi.
  - `load_project` lulus untuk `HavexV2`, `HavexV1Legacy`, dan `MinescapeSidecarNew` (terverifikasi tidak membuat file apa pun di disk saat membuka folder MineScape).
  - `safe_write_bytes_with_backup` lulus uji atomic write, rolling backup (retensi tepat 5 versi), dan deteksi konflik `ExternalModificationConflict`.
  - Quality Gate workspace (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`) hijau 100%.

### Fase 2 — Paige (Desktop UI, Project Explorer & User Flows)
- **Prasyarat:** Fase 1 (Caitlin) sudah di-review Sabrina dan di-merge ke `main`.
- **Write Scope Eksklusif:**
  - `crates/havex-app/src/panels/project_explorer.rs` *(baru)*
  - `crates/havex-app/src/panels/mod.rs`
  - `crates/havex-app/src/panels/layer_tree.rs`
  - `crates/havex-app/src/state.rs`
  - `crates/havex-app/src/worker.rs`
  - `crates/havex-app/src/app.rs`
  - *(Opsional jika perlu penyesuaian UI test yang sudah ada)* `crates/havex-app/tests/m6_3_app_integration.rs`
- **Dilarang Disentuh oleh Paige:** `crates/havex-domain/`, `crates/havex-io/`, `crates/havex-geom/`, `crates/havex-render/`. Jika ditemukan kekurangan kontrak di `havex-io`/`havex-domain`, eskalasi kembali ke Sabrina/Caitlin — jangan mem-bypass kontrak.
- **Deliverable & Definition of Done Fase 2:**
  - Panel `Project Explorer` terdaftar di `egui_dock` lengkap dengan search/filter file dan grup `External Links`.
  - `Layer Tree` menampilkan badge `[External]` dan `[External · Missing]`, plus menu klik kanan (*Import / Save As into Project*, *Unlock/Lock Edit In-Place*, *Relink File...*).
  - Dialog *Initialize as Havex Project?*, konfirmasi *Unlock External Edit*, dan dialog konflik `.dgn` (*Reload / Overwrite / Save As Copy*) berjalan non-blocking via `worker.rs`.
  - Dialog Save As untuk ekspor DXF/CSV otomatis diarahkan ke `exports/` dan `reports/` saat mode Proyek aktif.
  - Quality Gate workspace hijau 100%.

### Fase 3 — Pauline (QA, Integration Test Suite & Final Gate)
- **Prasyarat:** Fase 2 (Paige) sudah di-review Sabrina dan di-merge ke `main`.
- **Write Scope Eksklusif:**
  - `crates/havex-io/tests/project_storage_v2.rs` *(baru)*
  - `crates/havex-app/tests/project_storage_ui.rs` *(baru)*
  - Update dokumentasi status di `docs/PROGRESS.md` (setelah seluruh gate lulus)
- **Dilarang Disentuh oleh Pauline:** Jangan mengubah kode produksi kecuali memperbaiki bug test; jika menemukan bug produksi, laporkan dengan repro test gagal agar dikembalikan ke pemilik fase (Caitlin/Paige).
- **Deliverable & Definition of Done Fase 3:**
  - Seluruh matriks uji pada Bagian 7 terotomatisasi dan lulus 100%.
  - Verifikasi *read-only* manual terhadap contoh proyek MineScape lokal (`SNK_P8_14_UG_SEP26` — **tanpa menulis/memodifikasi satu byte pun di folder asli**).
  - Full Quality Gate (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`) lulus tanpa warning.

---

## 7. Acceptance Criteria & Daftar Uji Wajib

| No | Skenario Uji | Kriteria Lulus | Penanggung Jawab |
|---|---|---|---|
| **T1** | **Round-trip Proyek v2 (`NamaProyek/.havex/`)** | Save lalu Load memulihkan `ProjectMode`, `project_origin` (`f64` bit-exact UTM), `layers`, `external_links`, `sr_configs`, `overdig_configs`, `section_configs`, dan `diagnostics`. | Caitlin / Pauline |
| **T2** | **Backward Compatibility v1 → v2** | Proyek lama `legacy.havex/project.json` (`schema_version = 1`) berhasil dimuat oleh `load_project` tanpa kehilangan layer/recipe, lalu dapat disimpan ulang ke format v2. | Caitlin / Pauline |
| **T3** | **Minescape Sidecar Non-Destruktif** | Membuka folder sintetik berisi `.mnsproject` (`MNS_ORIGINX = 422857`, `MNS_ORIGINY = 9693835`) mem-parse origin `f64` akurat dan **tidak membuat `.havex/`** maupun mengubah file apa pun sebelum `save_project` dipanggil. | Caitlin / Pauline |
| **T4** | **Portabilitas Relative Path & Path Traversal Guard** | Folder proyek v2 dipindahkan ke direktori baru (simulasi pindah PC): seluruh aset internal tetap terbaca; input path jahat (`../../secret.dgn`, `C:\outside.hvxbin`) pada `AssetOrigin::Internal` ditolak dengan error terstruktur. | Caitlin / Pauline |
| **T5** | **Missing External Link & Relink** | Saat file eksternal dihapus/dipindah, `load_project` tetap sukses, status aset menjadi `ExternalLinkStatus::Missing`, dan aksi Relink mengembalikan status ke `Available`. | Caitlin / Pauline |
| **T6** | **Adopt / Import External ke Proyek** | Memanggil `adopt_external_asset` menyalin file ke `designs/` (atau subfolder kustom) secara *on-demand*, mengembalikan `AssetOrigin::Internal`, dan file sumber eksternal tidak berubah. | Caitlin / Pauline |
| **T7** | **Proteksi Save `.dgn` 3 Lapis** | (a) 7 kali save berturut-turut menyisakan tepat 5 file backup terbaru di `.havex/backups/`; (b) modifikasi file di luar Havex memicu `ExternalModificationConflict` tanpa menimpa file; (c) atomic write tidak meninggalkan file `.tmp` tersisa. | Caitlin / Pauline |
| **T8** | **UI Read-Only Default & Routing Export** | Item `[External]` tidak bisa di-save sebelum *Unlock* atau *Import*; dialog ekspor DXF mengarah ke `exports/` dan CSV ke `reports/` dengan pembuatan folder *on-demand*. | Paige / Pauline |
| **T9** | **Folder Biasa (Initialize vs Cancel)** | `detect_project_folder` mengembalikan `UninitializedFolder`; jika user Cancel, sesi tetap Standalone dan tidak ada folder `.havex/` yang dibuat di disk. | Paige / Pauline |
| **T10** | **Quality Gate Workspace** | `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, dan `cargo test --workspace` seluruhnya lulus tanpa warning. | Semua Fase |
