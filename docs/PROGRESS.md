# Havex — Progress Log & Locked Technical Decisions

Dokumen ini menjadi catatan status pengerjaan per milestone dan daftar keputusan teknis yang telah dikunci selama pengembangan Havex v0.1.

---

## 1. Status Milestone

| Milestone | Nama | Status | Tanggal Mulai | Tanggal Selesai | Quality Gate (`fmt` / `clippy` / `test`) | Validasi Manual / Benchmark | Catatan |
|---|---|---|---|---|---|---|---|
| **M1** | Fondasi Workspace, Parser I/O & Sanitasi Deterministik | `DONE` | 2026-12-16 | 2026-12-16 | `PASS` / `PASS` / `PASS (8/8)` | `PASS` (3 file `test_data/` read-only, 33.7 MB DXF ~500 ms) | Menunggu review sebelum mulai M2 |
| **M2** | Triangulasi 2.5D CDT, Spatial Index (BVH) & Manipulasi TIN | `PENDING` | - | - | `-` / `-` / `-` | `-` | - |
| **M3** | Engine Volume Analitik, Multi-Seam SR & 3-Layer Verification Gate | `PENDING` | - | - | `-` / `-` / `-` | `-` | Gate wajib sebelum masuk kode `wgpu`/`egui` |
| **M4** | Kontur, Raycast Picking & Viewport 3D 60 FPS | `PENDING` | - | - | `-` / `-` / `-` | `-` | - |
| **M5** | Panel Cross-Section 2D Interaktif & Concurrency UI | `PENDING` | - | - | `-` / `-` / `-` | `-` | - |
| **M6** | Produksi Harian: Persistence `.havex/`, Batch Section, Ekspor Lengkap & Packaging | `PENDING` | - | - | `-` / `-` / `-` | `-` | - |

> **Kode Status:** `PENDING` | `IN_PROGRESS` | `BLOCKED` | `DONE`

---

## 2. Keputusan Teknis yang Sudah Dikunci (Locked Decisions)

Keputusan di bawah ini bersifat mengikat untuk seluruh implementasi kecuali direvisi secara eksplisit bersama pemilik proyek.

| ID | Tanggal | Area | Keputusan | Alasan / Dampak | Status |
|---|---|---|---|---|---|
| **DEC-001** | 2026-12-16 | Presisi Numerik | Seluruh koordinat spasial `(E, N, Z)`, geometri, TIN, kontur, section, dan volume wajib `f64` penuh; konversi ke `f32` hanya pada lapisan GPU via *Relative-to-Center* (RTC). | Mencegah *floating-point jitter* dan galat presisi pada koordinat UTM besar ($E \sim 5\times 10^5, N \sim 9.8\times 10^6$). | `LOCKED` (Baseline PRD & AGENTS.md) |
| **DEC-002** | 2026-12-16 | Arsitektur | Workspace Rust 6 crate (`havex-geom`, `havex-io`, `havex-domain`, `havex-render`, `havex-app`, `havex-cli`) dengan strategi **CLI-First**; dilarang `dyn Trait` di dalam *hot loop* geometri. | Memastikan akurasi matematis tervalidasi via CLI sebelum lapisan grafis dan menjaga performa *zero-overhead*. | `LOCKED` (Baseline PRD) |
| **DEC-003** | 2026-12-16 | Error Handling | Dilarang `.unwrap()` dan `.expect()` di kode produksi & parser; wajib `Result<T, E>` terstruktur (`thiserror`). | Menjamin aplikasi tidak *panic* saat menghadapi file DXF/CSV rusak atau kasus geometri degeneratif. | `LOCKED` (Baseline AGENTS.md) |
| **DEC-004** | 2026-12-16 | Pengujian | Data tambang asli di `test_data/` bersifat *read-only* (dilarang dimodifikasi, disalin, atau di-commit). Automated CI menggunakan data sintetik; Layer 3A/3B dijalankan lokal sebagai gate validasi. | Menjaga kerahasiaan data tambang dan reproduktibilitas test suite. | `LOCKED` (Baseline AGENTS.md) |
| **DEC-005** | 2026-12-16 | Parser DXF (`OPEN-001`) | Custom streaming parser berbasis `BufRead` (tanpa crate `dxf`), deteksi Binary DXF, split `3DFACE` quad menjadi 2 segitiga, `LWPOLYLINE` group code `38` + `BULGE` (default `0.05 m`), deteksi extrusion vector `210/220/230`, ekspor DXF R12 minimal 6 desimal. | Cepat dan hemat RAM pada DXF 10–100 MB serta kontrol penuh atas diagnostik. | `LOCKED` (`RESOLVED`) |
| **DEC-006** | 2026-12-16 | Breakline Auto-Split (`OPEN-002`) | Pencarian perpotongan wajib pakai *spatial index* ($O(N \log N)$). Z titik potong = rata-rata interpolasi linear $(z_1 + z_2)/2$; jika $\|z_1 - z_2\| > \text{toleransi}$, tetap pakai rata-rata namun picu **Hard Warning** + tandai/karantina di diagnostik. | Pipeline deterministik sekaligus mencegah kesalahan digitizing/overhang lolos diam-diam. | `LOCKED` (`RESOLVED`) |
| **DEC-007** | 2026-12-16 | Volume, Overdig, SR & Uncovered (`OPEN-003`) | $V_{\text{total galian}}$ murni volume *cut* ($Z_{\text{topo}} > Z_{\text{base}}$); Overdig/Underdig $\Delta z = Z_{\text{actual}} - Z_{\text{design}}$ (negatif = overdig, positif = underdig, $\pm\tau$ = on-grade); SR `Option<f64>` (`None` → `"N/A"` saat $T_{\text{coal}} == 0$); pisahkan `uncovered_area` global pit dan per-seam. | Menghilangkan ambiguitas konvensi tambang dan mencegah nilai `NaN`/`inf` pada laporan. | `LOCKED` (`RESOLVED`) |
| **DEC-008** | 2026-12-16 | Multi-Seam Edge Cases (`OPEN-004`) | *Inverted seam* ($z_{\text{floor}} > z_{\text{roof}}$) di-*clamp* tebal `0` + warning (dengan luas terdampak); *overlap* vertikal antar-seam divalidasi urutan stratigrafi atas ke bawah dan di-*clamp* terhadap seam atasnya + **Hard Warning**. | Mencegah *double-counting* batubara dan menjamin $V_{\text{waste}} \ge 0$. | `LOCKED` (`RESOLVED`) |
| **DEC-009** | 2026-12-16 | Format Havvr (`OPEN-005`) | Integrasi format khusus Havvr ditunda ke v0.2; v0.1 fokus pada DXF, CSV/`.dat`, dan `.havex/` (`.hvxbin` + `project.json`). | Menjaga fokus MVP v0.1 tanpa kontrak skema yang belum matang. | `LOCKED` (`RESOLVED`) |
| **DEC-010** | 2026-12-16 | Layout `.hvxbin` (`OPEN-006`) | Tambahkan `part_offsets` untuk `StringSet` & `BoundaryPolygon`; simpan vertex sebagai `f64` relatif terhadap `origin_offset` (`[f64; 3]` di header). | Mendukung seluruh jenis geometri dan tahan *catastrophic cancellation* sekaligus siap RTC GPU. | `LOCKED` (`RESOLVED`) |
| **DEC-011** | 2026-12-16 | Mitigasi Presisi & Performa | *Local origin shift* `f64` sebelum kalkulasi lokal; *stack-allocated* Sutherland-Hodgman (`[Vec2; 12]`); BVH iteratif & *hierarchical overlay* Multi-Seam; GPU *reverse-Z* + *indexed buffer* + *flat normal* `dpdx/dpdy` + kamera/raycast CPU `f64`; kunci versi `egui`/`eframe`/`wgpu`/`egui_dock`; tangani UTF-8 BOM, CRLF/LF, dan pemisah `.dat` (`0,0,0` / `END`). | Menjamin target 60 FPS pada 8 GB VRAM dan presisi milimeter pada koordinat UTM besar. | `LOCKED` |

---

## 3. Keputusan Terbuka dari Audit PRD

Seluruh item terbuka (`OPEN-001` s/d `OPEN-006`) telah **RESOLVED** pada 2026-12-16 dan dipindahkan ke Bagian 2 (*Locked Decisions*: `DEC-005` s/d `DEC-011`).

---

## 4. Log Aktivitas Sesi

- **2026-12-16:** Audit teknis `docs/PRD_ARCHITECTURE.md` selesai. File `docs/MILESTONES.md` (M1–M6) dan `docs/PROGRESS.md` dibuat.
- **2026-12-16:** Seluruh item `OPEN-001` s/d `OPEN-006` dan mitigasi teknis disetujui & dikunci (`DEC-005` s/d `DEC-011`). Dokumentasi disinkronkan; pengerjaan **Milestone 1 (M1)** dimulai.
- **2026-12-16:** Validasi manual M1 dijalankan *read-only* terhadap 3 file tambang nyata di `test_data/` (`261211_p08_comb.dxf` 33.7 MB ~500 ms, `mp_w50_tr.dxf` 539 KB ~59 ms, `master_block_p814.dat` 13.5 KB). Ditemukan & diperbaiki bug pengelompokan string `.dat` saat kolom 5 berubah atribut (`VERTICAL`/`-VERTICAL`) di dalam `string_id` yang sama; seluruh quality gate M1 kembali lulus 100%.
