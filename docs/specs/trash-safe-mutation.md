# Havex — Spec: Project Trash & Safe Mutation (F1–F3)

Dokumen ini menetapkan spesifikasi teknis lengkap untuk fondasi mutasi aman (**Project Trash** & **Safe Mutation**) sebelum implementasi undo/redo edit geometri di Havex.

> **Keputusan Terkait (`DEC-018`):**
> - Operasi struktural (delete/move/rename layer & group container `.hvxgrp`/`.hvxsfc`) memakai **Project Trash** per proyek (`.havex/trash/`) + validasi `expected_fingerprint` + urutan disk-sebelum-memori, bukan undo stack.
> - Undo/redo (`Ctrl+Z`) dikhususkan untuk edit geometri in-memory dalam edit session (dibangun setelah F1–F4).
> - **Kebijakan Retensi:** Tanpa auto-purge otomatis; pembersihan hanya manual lewat **Restore**, **Delete Permanently**, atau **Empty Trash**.

---

## 1. Project Trash (`havex-io/src/trash.rs`) — Slice F1

### 1.1 Layout Direktori
Konstanta `PROJECT_TRASH_DIR = "trash"` didefinisikan di `crates/havex-io/src/lib.rs` (di samping `PROJECT_BACKUPS_DIR`).

```
<project_root>/.havex/trash/<trash_id>/
    manifest.json
    payload.bin        # raw compressed chunk (layer/surface) ATAU file container utuh (group)
```

### 1.2 Format `manifest.json` (`TRASH_SCHEMA_VERSION = 1`)

```rust
pub const TRASH_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrashItemKind {
    CadLayer,
    Surface,
    CadGroupFile,
    SurfaceGroupFile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum TrashEntryMeta {
    HvxGrpLayer(HvxGrpLayerEntry),
    HvxSfcSurface(HvxSfcSurfaceEntry),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrashManifest {
    pub schema_version: u32,
    pub trash_id: String,
    pub kind: TrashItemKind,
    /// Path container relatif terhadap `project_root` (selalu pakai `/`, wajib relatif, bebas `..`).
    pub original_rel_path: String,
    /// Nama layer/surface asli untuk `CadLayer`/`Surface`; `None` untuk `CadGroupFile`/`SurfaceGroupFile`.
    pub original_entry_name: Option<String>,
    /// Origin `[f64; 3]` header container sumber (wajib untuk `CadLayer`/`Surface` agar raw-chunk passthrough bit-exact pada UTM).
    pub source_origin: Option<[f64; 3]>,
    /// Metadata TOC entry sumber (`HvxGrpLayerEntry` / `HvxSfcSurfaceEntry`) untuk reinsert tanpa decode ulang.
    pub entry_meta: Option<TrashEntryMeta>,
    pub group_display_name: String,
    /// Timestamp UTC ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`) + epoch detik untuk pengurutan stabil.
    pub deleted_at_utc: String,
    pub deleted_at_unix: u64,
    pub payload_len: u64,
    pub payload_sha256: String,
}
```

**Penamaan `trash_id`:**
- Format: `<unix_nanos>_<seq>_<sanitized_name>` (`seq` dari `AtomicU64` proses lokal agar batch delete dalam nanodetik yang sama tidak bentrok; tanpa dependensi eksternal baru).
- `sanitized_name`: maksimal 48 karakter ASCII aman (`[A-Za-z0-9_-]`), fallback `"item"`.

### 1.3 API Raw-Chunk Passthrough di Container
Reuse `read_raw_chunk_from_file` yang sudah ada di `hvxgrp.rs` dan `hvxsfc.rs`; dilarang menduplikasi logika serialisasi TOC atau decode/encode ulang geometri saat `origin` cocok:

- `crates/havex-io/src/hvxgrp.rs`:
  - `pub fn extract_raw_layer(path: &Path, entry_name: &str) -> Result<([f64; 3], HvxGrpLayerEntry, Vec<u8>), IoError>`
    - Membaca header `origin`, entry TOC, dan byte chunk terkompresi `zstd` langsung dari file.
  - `pub fn insert_raw_layer(path: &Path, source_origin: [f64; 3], entry: HvxGrpLayerEntry, compressed_payload: Vec<u8>, policy: LayerConflictPolicy, safe_opts: &SafeWriteOptions) -> Result<(HvxGrpIndex, String, FileFingerprint), IoError>`
    - Jika `target_index.origin` bit-exact sama dengan `source_origin` (`a.to_bits() == b.to_bits()` untuk X/Y/Z) → langsung passthrough `compressed_payload` tanpa decode/encode.
    - Jika `target_index.origin != source_origin` (mis. container pernah dihapus dan dibuat ulang dengan data lain) → fallback aman: decode dengan `source_origin`, lalu re-encode terhadap `target_index.origin` agar koordinat UTM tidak bergeser.
- `crates/havex-io/src/hvxsfc.rs`:
  - `pub fn extract_raw_surface(path: &Path, entry_name: &str) -> Result<([f64; 3], HvxSfcSurfaceEntry, Vec<u8>), IoError>`
  - `pub fn insert_raw_surface(path: &Path, source_origin: [f64; 3], entry: HvxSfcSurfaceEntry, compressed_payload: Vec<u8>, policy: SurfaceConflictPolicy, safe_opts: &SafeWriteOptions) -> Result<(HvxSfcIndex, String, FileFingerprint), IoError>`
    - Aturan `origin` identik dengan `hvxgrp.rs` (bit-exact passthrough jika origin sama, decode+re-encode jika origin berbeda).

### 1.4 API Publik Trash (`crates/havex-io/src/trash.rs`)

```rust
#[derive(Debug, Clone, PartialEq)]
pub struct TrashEntry {
    pub manifest: TrashManifest,
    pub entry_dir: PathBuf,
    pub payload_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CorruptTrashEntry {
    pub dir_name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrashListResult {
    /// Terurut terbaru dulu (`deleted_at_unix` desc, lalu `trash_id` desc).
    pub entries: Vec<TrashEntry>,
    pub corrupt: Vec<CorruptTrashEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RestoreOutcome {
    pub kind: TrashItemKind,
    pub restored_container_path: PathBuf,
    /// Nama final layer/surface (untuk item layer) atau nama file group.
    pub final_name: String,
    pub renamed: bool,
    pub recreated_container: bool,
    pub fingerprint: FileFingerprint,
}
```

Fungsi publik:
- `pub fn trash_layer(project_root: &Path, container_path: &Path, entry_name: &str, kind: TrashItemKind, group_display_name: &str, safe_opts: &SafeWriteOptions) -> Result<TrashEntry, IoError>`
- `pub fn trash_container_file(project_root: &Path, container_path: &Path, kind: TrashItemKind, group_display_name: &str, expected_fingerprint: Option<&FileFingerprint>) -> Result<TrashEntry, IoError>`
- `pub fn list_trash(project_root: &Path) -> Result<TrashListResult, IoError>`
- `pub fn restore_from_trash(project_root: &Path, trash_id: &str, safe_opts: &SafeWriteOptions) -> Result<RestoreOutcome, IoError>`
- `pub fn purge_trash_entry(project_root: &Path, trash_id: &str) -> Result<(), IoError>`
- `pub fn empty_trash(project_root: &Path) -> Result<usize, IoError>`

### 1.5 Urutan Operasi Wajib (Anti Data-Loss)

**A. Memindahkan Layer/Surface ke Trash (`trash_layer`):**
1. Validasi `container_path` berada di dalam `project_root` (normalisasi komponen; tolak jika di luar dengan `IoError::TrashPathOutsideProject`).
2. Jika `safe_opts.expected_fingerprint` diset, verifikasi fingerprint container lebih awal sebelum ekstrak.
3. Ekstrak `(source_origin, entry_meta, compressed_bytes)` via `extract_raw_layer` / `extract_raw_surface`.
4. Hitung `payload_sha256` dari `compressed_bytes`.
5. Buat folder `<project_root>/.havex/trash/<trash_id>/`, tulis `payload.bin` lalu `manifest.json` secara atomic (temp + `sync_all` + rename, reuse helper `safe_write`).
6. Baca ulang `payload.bin` dari disk dan verifikasi SHA-256 cocok dengan `manifest.payload_sha256`.
7. **Baru** hapus entry dari container asli (`delete_layer_from_hvxgrp` / `delete_surface_from_hvxsfc` dengan `safe_opts`).
8. Jika langkah 7 gagal (termasuk `ExternalModificationConflict` atau file read-only) → hapus folder `<trash_id>` yang baru dibuat (best-effort cleanup), kembalikan error. Data asli tetap utuh.

**B. Memindahkan Group Container Utuh ke Trash (`trash_container_file`):**
1. Validasi `container_path` di dalam `project_root` dan merupakan file internal (`.hvxgrp` / `.hvxsfc`).
2. Jika `expected_fingerprint` diset → hitung fingerprint aktual `container_path`; jika tidak cocok kembalikan `IoError::ExternalModificationConflict` tanpa menyentuh file.
3. Baca byte container, hitung SHA-256, tulis `payload.bin` + `manifest.json` secara atomic, lalu baca ulang `payload.bin` & verifikasi SHA-256.
4. **Baru** hapus `container_path` (`std::fs::remove_file`).
5. Jika langkah 4 gagal → hapus folder `<trash_id>`, kembalikan error.

**C. Restore dari Trash (`restore_from_trash`):**
1. Validasi `trash_id` (single path component, bebas `/` `\` `..`) dan baca `manifest.json`. Cek `schema_version == TRASH_SCHEMA_VERSION`.
2. Validasi `original_rel_path` relatif, bebas `..`, dan hasil join tetap di dalam `project_root`.
3. Baca `payload.bin`, verifikasi panjang & SHA-256 terhadap `manifest.payload_sha256` (jika tidak cocok → `IoError::TrashPayloadHashMismatch`, jangan hapus trash).
4. Untuk `CadLayer` / `Surface`:
   - Jika container tujuan belum ada → buat container kosong baru dengan `origin = manifest.source_origin` (`create_empty_hvxgrp_file` / helper kosong `hvxsfc`), set `recreated_container = true`.
   - Panggil `insert_raw_layer` (policy `LayerConflictPolicy::AutoRename`) atau `insert_raw_surface` (policy `SurfaceConflictPolicy::AutoRename`) dengan `safe_opts`.
5. Untuk `CadGroupFile` / `SurfaceGroupFile`:
   - Jika target path sudah ada → pilih nama aman `<stem>_restored_1.<ext>`, `<stem>_restored_2.<ext>`, dst., set `renamed = true`.
   - Tulis secara atomic via `safe_write_bytes_with_backup`.
6. Hapus folder `<trash_id>` **hanya** setelah langkah 4/5 sukses.

### 1.6 Error Terstruktur (`crates/havex-io/src/error.rs`)
Dilarang `.unwrap()` / `.expect()` di kode produksi. Tambahkan varian:
- `TrashEntryNotFound(String)`
- `TrashManifestCorrupt { path: PathBuf, reason: String }`
- `TrashPayloadHashMismatch { trash_id: String, expected: String, actual: String }`
- `TrashPathOutsideProject(PathBuf)`
- `UnsupportedTrashSchemaVersion { found: u32, supported: u32 }`

---

## 2. Safe Mutation di `havex-app` — Slice F2

### 2.1 Helper Tunggal `safe_write_opts_for`
Tambahkan di `AppState` (`crates/havex-app/src/state.rs`):
```rust
pub(crate) fn safe_write_opts_for(&self, path: &Path) -> SafeWriteOptions {
    let backup_dir = self
        .project_dir
        .as_ref()
        .map(|d| d.join(HAVEX_INTERNAL_DIR).join(PROJECT_BACKUPS_DIR));
    let expected_fingerprint = self.loaded_file_fingerprints.get(path).cloned();
    SafeWriteOptions {
        backup_dir,
        max_backups: DEFAULT_MAX_BACKUPS,
        expected_fingerprint,
    }
}
```

### 2.2 Audit 8 Lokasi `expected_fingerprint: None` di `state.rs`

| Baris (approx) | Fungsi | Keputusan di F2 |
|---|---|---|
| ~9987 | `delete_cad_layer_and_persist` | Ganti ke `self.safe_write_opts_for(&path)` |
| ~10031 | `delete_surface_and_persist` | Ganti ke `self.safe_write_opts_for(&path)` |
| ~11022 | `transfer_cad_layer_to_group` | Ganti: pakai `safe_write_opts_for(&target_path)` untuk target & `safe_write_opts_for(&src_path)` untuk sumber |
| ~11314 | `transfer_surface_to_group` | Ganti: pakai `safe_write_opts_for(&target_path)` untuk target & `safe_write_opts_for(&src_path)` untuk sumber |
| ~11592 | `rename_surface_layer` | Ganti ke `self.safe_write_opts_for(&path)` |
| ~12339 | `confirm_dxf_import_into_hvxgrp` | Ganti ke `self.safe_write_opts_for(&target_path)` (untuk file baru, `loaded_file_fingerprints` mengembalikan `None` otomatis) |
| ~15359 | `resolve_dgn_conflict_overwrite_with_backup` | **Pengecualian sah** — sengaja bypass fingerprint atas konfirmasi eksplisit user; beri komentar eksplisit |
| ~15421 | `resolve_dgn_conflict_save_copy_to_designs` | **Pengecualian sah** — selalu membuat file salinan baru; beri komentar eksplisit |

### 2.3 Penanganan `IoError::ExternalModificationConflict`
- Helper pemformatan error / handler konflik: saat mutasi mengembalikan `IoError::ExternalModificationConflict { path, .. }`:
  - Jangan ubah state memori (layer tidak di-unload / tidak dipindah).
  - Refresh index cold container bila file masih ada.
  - Set `last_error` & `status_message` jelas: `"File '{}' changed outside Havex. Reload the group before modifying."`

### 2.4 Urutan Wajib Disk → Memori
- Di `delete_cad_layer_and_persist` & `delete_surface_and_persist`:
  - Saat ini `unload_boundary` / `unload_surface` dipanggil **sebelum** tulis disk.
  - **Ubah:** jalankan operasi disk terlebih dahulu; panggil `unload_boundary` / `unload_surface` hanya setelah disk sukses. Jika disk gagal, Layer Tree tetap utuh.

### 2.5 Move Rollback (`transfer_cad_layer_to_group`, `transfer_surface_to_group`)
- Urutan tulis target dulu lalu hapus sumber dipertahankan.
- Jika hapus sumber gagal setelah target berhasil ditulis:
  1. Coba rollback: hapus entry `final_name` yang baru ditulis di `target_path` (dengan fingerprint baru hasil upsert).
  2. Jika rollback berhasil → kembalikan error asli hapus sumber; memori tidak berubah.
  3. Jika rollback juga gagal → laporkan error eksplisit bahwa salinan ada di kedua group (`target` dan `source`), update fingerprint & cold index target agar memori tetap sinkron dengan disk.

### 2.6 Agregasi Error di Batch Delete (`DeleteConfirmTarget::Batch`)
- Saat ini `for sub in disk_items { self.execute_delete_confirm_target(sub)?; }` berhenti di item pertama yang gagal.
- **Ubah:** jalankan seluruh `disk_items` dan `memory_items`, kumpulkan `failures: Vec<(String, String)>`:
  - Jika `failures.is_empty()` → status sukses normal.
  - Jika sebagian gagal → status & `last_error` merangkum: `"Deleted N item(s), M failed: <item1>: <reason1>; ..."`.

---

## 3. Wiring Project Trash ke UI — Slice F3

### 3.1 Routing Delete & Transfer Group ke Trash
- `execute_delete_confirm_target`:
  - `CadLayer` (internal `.hvxgrp`) → `trash_layer(..., TrashItemKind::CadLayer, ...)`.
  - `Surface` (internal `.hvxsfc`) → `trash_layer(..., TrashItemKind::Surface, ...)`.
  - `CadGroup` (internal `.hvxgrp`) → `trash_container_file(..., TrashItemKind::CadGroupFile, ..., expected_fp)` (ganti `std::fs::remove_file`).
  - `SurfaceGroup` (internal `.hvxsfc`) → `trash_container_file(..., TrashItemKind::SurfaceGroupFile, ..., expected_fp)` (ganti `std::fs::remove_file`).
  - Item memory-only (belum tersimpan di container proyek) → tetap `unload_*` saja, tidak masuk trash.
  - Data external / sidecar MineScape / `.dgn` → tetap read-only, tidak pernah disentuh atau dihapus.
- `transfer_cad_groups_to_group_batch` & `transfer_surface_groups_to_group_batch`:
  - Ganti `std::fs::remove_file(&path)` pada file group sumber menjadi `trash_container_file` agar group sumber tetap bisa dipulihkan bila diperlukan.

### 3.2 Teks Modal Konfirmasi & Status Bar
- Item internal (disk):
  - Judul/aksi: **"Move to Trash"**.
  - Pesan: `"Item will be moved to Project Trash and can be restored from Project Explorer › Trash."`
  - Status bar setelah sukses: `"Moved '<name>' to Trash — restore from Project Explorer › Trash."`
- Item memory-only:
  - Pesan eksplisit: `"Not saved on disk — removing from session cannot be restored from Trash."`
- Batch campuran (disk + memory-only): sebutkan jumlah masing-masing secara jelas.

### 3.3 UI `Project Explorer › Trash` (`crates/havex-app/src/panels/project_explorer.rs`)
- Tambahkan section/node **Trash (N)** di `Project Explorer` (hanya aktif saat proyek terbuka).
- Menampilkan daftar `TrashListResult.entries` (plus badge warning jika `corrupt` tidak kosong):
  - Kolom/info: **Nama**, **Jenis** (`CAD Layer` / `Surface` / `CAD Group` / `Surface Group`), **Group Asal**, **Waktu Hapus (UTC)**, **Ukuran**.
- Aksi per item & global:
  - **Restore:** memanggil `restore_from_trash`, lalu memperbarui `loaded_file_fingerprints`, `refresh_workspace_entries_sync()`, `refresh_hvxgrp_cold_indices` / `refresh_hvxsfc_cold_indices`, dan memuat ulang entry sebagai cold item di Layer Tree (belum di-hydrate ke GPU/RAM penuh).
  - **Delete Permanently:** membuka modal konfirmasi kalimat lengkap (*irreversible*), lalu memanggil `purge_trash_entry`.
  - **Empty Trash:** membuka modal konfirmasi kalimat lengkap yang menampilkan jumlah item & total ukuran byte, lalu memanggil `empty_trash`.
- Operasi trash/restore file berukuran besar (mis. payload > 8 MB atau batch group) dijalankan melalui `worker.rs` agar UI tetap 60 FPS dengan cancel token kooperatif (cancel hanya berlaku sebelum langkah hapus sumber).

---

## 4. Matriks Pengujian & Kriteria Lolos

> [!WARNING]
> Seluruh test wajib menggunakan direktori temporary sintetik. **DILARANG** menjalankan test trash/restore terhadap `test_data/` atau folder proyek MineScape asli.

### Slice F1 (`crates/havex-io/tests/project_trash.rs`)
- **T1:** Round-trip `trash_layer` → `restore_from_trash` untuk `.hvxgrp` pada koordinat UTM ($E \approx 500{,}000$, $N \approx 9{,}800{,}000$): payload terkompresi byte-identik & seluruh koordinat vertex `f64::to_bits()` identik.
- **T2:** Round-trip `trash_layer` → `restore_from_trash` untuk `.hvxsfc` (TIN UTM): byte-identik & vertex `f64::to_bits()` identik.
- **T3:** Round-trip `trash_container_file` → `restore_from_trash` untuk file `.hvxgrp` & `.hvxsfc` utuh.
- **T4:** Restore layer/surface saat container asli sudah dihapus → container dibuat ulang dengan `source_origin` asli, geometri bit-exact.
- **T5:** Restore layer/surface saat container tujuan sudah diganti dengan `origin` berbeda → fallback decode/re-encode menjaga koordinat dunia UTM tetap presisi (tanpa pergeseran origin).
- **T6:** Restore saat nama bentrok → `AutoRename` (`renamed == true`), data lama tidak tertimpa.
- **T7:** Error terstruktur: `manifest.json` korup, `payload.bin` dimodifikasi (SHA-256 mismatch), `schema_version` tak dikenal, `original_rel_path` mengandung `..` / absolut, `container_path` di luar `project_root`.
- **T8:** `list_trash` saat 1 folder entry korup → entry valid lain tetap terbaca, entry korup tercatat di `result.corrupt`.
- **T9:** Simulasi gagal di langkah hapus sumber (fingerprint mismatch / container terkunci) → folder trash sementara dibersihkan, container sumber utuh.

### Slice F2 (`crates/havex-app/tests/safe_mutation.rs`)
- **T10:** File `.hvxgrp`/`.hvxsfc` diubah dari luar setelah load → delete/move/rename menolak dengan `ExternalModificationConflict`, file tidak tertimpa, item tetap ada di Layer Tree.
- **T11:** Delete disk gagal → urutan disk→memori menjaga layer tetap tampil di Layer Tree.
- **T12:** Batch delete dengan 1 item gagal (mis. konflik eksternal) + 1 item valid → item valid tetap terproses, laporan berisi ringkasan 1 sukses & 1 gagal.
- **T13:** Move gagal pada tahap hapus sumber → rollback menghapus entry baru di target (atau melapor status sinkron bila rollback gagal).

### Slice F3 (`crates/havex-app/tests/project_trash_ui.rs`)
- **T14:** Delete CAD layer & surface melalui `confirm_delete_modal` → masuk `.havex/trash/`, muncul di `list_trash`, lalu restore → kembali ke Layer Tree (cold) dengan nama & group benar.
- **T15:** Delete CAD group & surface group → file pindah ke trash (bukan `remove_file`), restore → file & group kembali muncul di Project Explorer.
- **T16:** Purge entry & Empty Trash membersihkan `.havex/trash/` tanpa menyentuh file proyek lain.
- **T17:** Item memory-only & external/sidecar MineScape tidak pernah masuk trash maupun dimodifikasi di disk.

### Quality Gate Wajib (tiap slice)
1. `cargo fmt --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test --workspace`
4. Audit statis: 0 `.unwrap()`/`.expect()` di luar `#[cfg(test)]`, 0 `f32` di core spatial math, `test_data/` bersih.
