# Havex — Engineering Subagents & Skills Roadmap

Dokumen ini mencatat struktur subagent workspace Havex di `.agents/agents/` serta rencana ekspansi subagent dan skill *on-demand* untuk fase pengembangan berikutnya (v0.2–v1.0+) agar pengerjaan tetap terarah, modular, dan hemat token.

---

## 1. Struktur Aktif — Core Team (v0.1+)

**Main Agent (Principal Architect / Tech Lead)** bertindak sebagai orkestrator: membaca `docs/PROGRESS.md` & `docs/MILESTONES.md`, memecah pekerjaan menjadi *vertical slice* kecil, menangani edit minor (1–2 file) secara langsung, serta mendelegasikan pekerjaan menengah–besar ke subagent sesuai crate.

| Subagent | Role | Cakupan Crate / Tugas | Rekomendasi Model |
|---|---|---|---|
| `cad-kernel-engineer` | Computational Geometry & CAD Kernel Engineer | `havex-geom` — CDT, BVH, clipping, kontur, cross-section, raycast, serta operasi CAD `f64` (snapping, offset, boolean poligon, edit TIN, geometri bench/ramp). | Neon (Medium) |
| `geology-reserves-engineer` | Geology & Coal Reserves Engineer | `havex-domain` + engine geologi/volume — volume cut/fill, Multi-Seam SR, overdig/underdig, pengolahan lubang bor (desurveying, validasi), model sebaran seam batubara, dan perhitungan cadangan kompleks. | Neon (Medium) |
| `data-cartography-engineer` | Data I/O, Cartography & CLI Engineer | `havex-io`, `havex-cli` — parser/exporter DXF/CSV/`.dat`/`.hvxbin`/`.havex/`, sanitasi, diagnostic report, CLI, serta engine plotting peta (layout sheet, grid UTM, scale bar, legend, PDF/SVG/DXF). | Helium (Medium) |
| `graphics-ui-engineer` | 3D Graphics & Desktop UI Engineer | `havex-render`, `havex-app` — renderer `wgpu` RTC 60 FPS, WGSL, VRAM chunking, `egui`/`egui_dock`, `worker.rs`, interaksi drafting CAD 2D/3D, undo/redo, visualisasi lubang bor 3D, preview layout peta. | Neon / Helium (Medium) |
| `qa-verification-engineer` | QA & Verification Engineer | Read-only + `run_command` (`inheritMcp: false`) — menjalankan `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`, golden benchmark, dan audit aturan `AGENTS.md`. | Hydrogen / Flash |

Definisi aktif tersimpan di `.agents/agents/*.md` (`subagent: true`, dipanggil *on demand*).

---

## 2. Rencana Ekspansi — Expansion Team (v0.2–v1.0+)

Keempat subagent berikut **belum dibuat** di `.agents/agents/` agar tidak membebani konteks sebelum fiturnya dimulai. Aktifkan satu per satu hanya ketika pemicu (*trigger*) di bawah tercapai:

| Subagent (Planned) | Role | Pemicu Aktivasi (Trigger) | Cakupan Tugas |
|---|---|---|---|
| `geostatistics-engineer` | Geostatistics & Block Modeling Engineer | Saat `geology-reserves-engineer` mulai menangani pemodelan geostatistik & blok 3D (v0.3+). | Analisis variogram, Ordinary/Simple Kriging, block model 3D, estimasi ketidakpastian, dan klasifikasi sumber daya/cadangan JORC/KCMI kompleks. |
| `mine-planning-engineer` | Mine Planning & Scheduling Engineer | Saat Havex mulai masuk fitur desain tambang parametrik & penjadwalan (v0.3+). | Pit optimization (Lerchs-Grossmann / pseudoflow), desain ramp/haul road otomatis, pushback, dan *mine production scheduling*. |
| `performance-systems-engineer` | Performance & Systems Engineer | Saat dataset produksi menembus jutaan titik / multi-juta segitiga (v0.2+/v0.3+). | Profiling CPU/GPU, optimasi SIMD & cache layout, *out-of-core streaming*, optimasi memori/VRAM, dan tuning kompresi `.hvxbin`. |
| `release-ecosystem-engineer` | Release & Ecosystem Engineer | Saat persiapan rilis v1.0 dan integrasi ekosistem lintas aplikasi. | Installer Windows/MSI, pipeline CI/CD & signing, auto-update, serta kontrak pertukaran data dengan **Haven** dan **Havvr**. |

---

## 3. Rencana Skill Tambahan (`.agents/skills/`, On-Demand)

Untuk menjaga prompt subagent tetap ringkas, detail prosedur dan aturan domain spesifik ditempatkan sebagai *workspace skill* (dimuat hanya saat relevan via *progressive disclosure*):

- **`havex-milestone-workflow`** *(aktif di `.agents/skills/havex-milestone-workflow/SKILL.md`)* — alur standar 1 slice: baca `docs/`, navigasi via `codegraph_explore`, delegasi subagent, tutup lewat `qa-verification-engineer`, lalu perbarui `docs/PROGRESS.md`.
- **`cad-dxf-authoring`** *(saat masuk fitur CAD drafting)* — spesifikasi entitas DXF R12–2018 (block, text, linetype, dimensi), aturan snapping `f64`, dan arsitektur *command stack* undo/redo.
- **`drillhole-coal-modeling`** *(saat masuk fitur lubang bor)* — validasi tabel collar/survey/lithology/assay, desurveying (*minimum curvature*), korelasi seam, penanganan fault, washout, dan pinch-out.
- **`coal-reserves-audit`** *(saat masuk cadangan kompleks)* — pembobotan kualitas (CV, Ash, TM, TS), faktor *mining loss & dilution*, klasifikasi JORC/KCMI, dan verifikasi *golden benchmark* terhadap MineScape.
- **`map-cartography-plot`** *(saat masuk plotting peta)* — konvensi layout peta tambang (grid koordinat UTM, *scale bar*, *north arrow*, *title block*, legenda) dan ekspor PDF/SVG/DXF sheet.

---

## 4. Pedoman Efisiensi Token

1. **Edit kecil (1–2 file):** kerjakan langsung di Main Agent tanpa memanggil subagent.
2. **Task menengah–besar (3+ file atau domain khusus):** delegasikan ke 1 subagent sesuai crate, lalu verifikasi melalui `qa-verification-engineer`.
3. **Isolasi log build/test:** selalu jalankan full quality gate lewat `qa-verification-engineer` agar log panjang `cargo` tidak menumpuk di histori Main Agent.
4. **Minimalkan plugin tak terpakai:** nonaktifkan plugin yang tidak relevan dengan Rust desktop (seperti `vercel-plugin`) saat bekerja di workspace Havex.
