# Havex — Project Engineering & AI Guardrails

Havex adalah aplikasi pengolahan data spasial tambang (lightweight Minescape-like engine) berbasis Rust, dirancang satu ekosistem dengan Haven (desktop productivity) dan Havvr (field viewer).

## 1. Sumber Kebenaran (Source of Truth)
Sebelum menulis atau mengubah kode, selalu baca:
1. `docs/PRD_ARCHITECTURE.md` — spesifikasi arsitektur & fitur baku.
2. `docs/MILESTONES.md` — urutan dan batasan milestone.
3. `docs/PROGRESS.md` — status terakhir dan keputusan teknis yang sudah dikunci.

## 2. Presisi Numerik & Data Spasial (Aturan Mati)
- **Wajib `f64`** untuk seluruh koordinat spasial (Easting, Northing, RL/Z), kalkulasi geometri, TIN/mesh, kontur, cross-section, dan volume. Dilarang memakai `f32` di core engine.
- **Koordinat UTM besar:** Semua algoritma wajib tahan terhadap koordinat bernilai ratusan ribu hingga jutaan meter tanpa kehilangan presisi. Jika suatu saat ada rendering GPU berbasis `f32`, wajib terapkan *local origin shift* (kurangi dengan centroid/origin lokal) sebelum konversi ke `f32`.
- **Konvensi koordinat:** Jaga konsistensi sumbu `(X = Easting, Y = Northing, Z = Elevation/RL)` di seluruh modul parser, engine, dan exporter.

## 3. Standar Kode Rust
- **Dilarang `.unwrap()` dan `.expect()`** di jalur produksi dan parsing file eksternal. Gunakan `Result<T, E>` dengan tipe error terstruktur (mis. `thiserror`). `.unwrap()` hanya diizinkan di dalam blok `#[cfg(test)]`.
- Jaga arsitektur tetap modular (pisahkan core geometry, I/O parser, komputasi spasial, dan UI/CLI).
- Jangan menambahkan crate/dependensi berat tanpa alasan teknis yang jelas dan sesuai `docs/PRD_ARCHITECTURE.md`.

## 4. Disiplin Milestone & Scope
- Kerjakan **hanya** milestone yang diminta pengguna pada sesi saat ini.
- Dilarang melompat ke fitur milestone berikutnya atau melakukan refactor besar pada modul milestone yang sudah selesai tanpa izin eksplisit.
- Jika menemukan ambiguitas di `docs/PRD_ARCHITECTURE.md`, tanyakan atau catat asumsi sebelum menulis implementasi.

## 5. Quality Gate Wajib Sebelum Selesai
Setiap akhir implementasi atau perbaikan, wajib jalankan dan pastikan semuanya lolos tanpa error/warning:
1. `cargo fmt --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test --workspace`

## 6. Standar Pengujian
- Setiap algoritma spasial wajib memiliki *unit test* untuk kasus normal, *edge case* (segitiga degeneratif, string terbuka/kosong, titik duplikat, file rusak), dan *synthetic analytical test* (bentuk sederhana yang nilai luas/volumenya diketahui pasti, diuji juga pada koordinat UTM).
- Jangan pernah memodifikasi, menyalin, atau melakukan commit data tambang asli di dalam folder `test_data/`.

## 7. Alur Kerja Agent & Tooling
- **Urutan kerja wajib:** baca Source of Truth (`docs/`) → cari simbol via CodeGraph → edit minimal → validasi `cargo check` → tutup dengan Quality Gate (Section 5).
- **Navigasi kode:** selalu gunakan CodeGraph (`codegraph_explore`) untuk melacak simbol dan call-path sebelum membuka file penuh atau melakukan grep.
- **Validasi cepat:** jalankan `cargo check --workspace` (via `rust-mcp-server` atau terminal) segera setelah setiap perubahan kode sebelum lanjut ke file berikutnya.
- **Batas pemindaian:** patuhi `.antigravityignore` — jangan pernah memindai `target/`, `.git/`, atau file biner `*.dgn`.
- **Peta UI (`havex-app`):** entry point, menu, dan UI modal berada di `crates/havex-app/src/app.rs`; state aplikasi di `state.rs`; background job di `worker.rs`; panel dock di `crates/havex-app/src/panels/`.
- **Peta workspace:** geometri inti di `havex-geom`, parser/exporter di `havex-io`, domain tambang di `havex-domain`, renderer 3D di `havex-render`, GUI di `havex-app`, dan CLI di `havex-cli`.
