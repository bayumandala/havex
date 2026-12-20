---
name: havex-milestone-workflow
description: >-
  Standard vertical-slice workflow for planning, delegating, verifying, and closing a
  Havex milestone or micro-milestone (e.g., v0.2 slices). Use when the user asks to
  execute a milestone, implement a multi-crate feature, or coordinate Havex subagents.
---

# Havex Milestone Workflow

Follow this 5-step procedure for every Havex milestone or micro-milestone slice.

## 1. Sync Source of Truth
- Read `docs/PROGRESS.md` (current status and locked `DEC-*` decisions) and `docs/MILESTONES.md` (exact slice scope and explicit exclusions).
- Check `docs/PRD_ARCHITECTURE.md` only for sections relevant to the current slice.
- Stop and clarify with the user if any requirement, formula, or data contract is ambiguous before writing code.

## 2. Map Symbols Before Reading
- Use `codegraph_explore` to trace impacted structs, traits, and call paths across crates before opening full files.
- Keep scope strictly inside the requested milestone; do not pull in future milestone features or unrequested crates.

## 3. Execute or Delegate by Crate
Choose the lowest-token execution path:
- **Small localized change (1–2 files):** edit directly in Main Agent and run `cargo check --workspace`.
- **Medium/large or domain-heavy slice (3+ files):** delegate to owning workspace subagents (`.agents/agents/`):
  - `cad-kernel-engineer` — `havex-geom` (CDT, BVH, clipping, contours, sections, raycast, CAD `f64` ops).
  - `geology-reserves-engineer` — `havex-domain` + mining/geology engines (volume, Multi-Seam SR, overdig, drillhole, coal seam modeling, reserves).
  - `data-cartography-engineer` — `havex-io`, `havex-cli` (DXF/CSV/`.dat`/`.hvxbin`/`.havex/`, sanitization, map plotting, CLI).
  - `graphics-ui-engineer` — `havex-render`, `havex-app` (`wgpu` RTC 60 FPS, WGSL, `egui`, `worker.rs`, CAD/3D UI).
- Parallelize subagents only when their target files do not overlap. Otherwise sequence: core contracts (`havex-geom`/`havex-domain`) first, then `havex-io`/`havex-cli`/`havex-render`/`havex-app`.
- Pass explicit `Model` overrides only when requested by the user; otherwise leave `inherit`.

## 4. Run Mandatory Quality Gate
- Delegate final verification to `qa-verification-engineer` (defaulting to a light model if the user requested cost-saving, or `inherit` otherwise) so verbose cargo logs stay out of Main Agent context.
- Confirm all checks pass:
  1. `cargo fmt --check`
  2. `cargo clippy --all-targets -- -D warnings`
  3. `cargo test --workspace`
  4. Static audit: no `.unwrap()`/`.expect()` outside `#[cfg(test)]`, no `f32` in core spatial math, `test_data/` untouched.
- If anything fails, fix the root cause in the owning crate and re-run the gate until 100% green.

## 5. Close the Slice
- Update `docs/PROGRESS.md` (milestone status table, new locked `DEC-*` decisions if any, and session log).
- Report concisely to the user: changed files/crates, new tests & total test count, Quality Gate verdict, and any local manual validation steps.
