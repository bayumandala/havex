#![allow(clippy::unwrap_used, clippy::expect_used)]

//! End-to-end UI & state integration test suite for Havex Project Storage v2 & MineScape Sidecar
//! (`docs/specs/project-storage.md` Bagian 7 — T8, T9, and related app/worker flows).

use havex_app::state::{AppError, AppState};
use havex_app::worker::ExternalTargetRef;
use havex_domain::{AssetOrigin, ExternalLinkStatus, ProjectMode};
use havex_geom::{RawTriangleMesh, TinMesh, Vec3};
use havex_io::{
    compute_file_fingerprint, detect_project_folder, AdoptTargetFolder, ExportCategory, IoError,
    ProjectOpenKind, HAVEX_INTERNAL_DIR, MINESCAPE_PROJECT_FILE, PROJECT_BACKUPS_DIR,
    PROJECT_EXPORTS_DIR, PROJECT_GROUP_DIR, PROJECT_IMPORTS_DIR, PROJECT_MANIFEST_FILE,
    PROJECT_REPORTS_DIR,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 422_857.0;
const UTM_N: f64 = 9_693_835.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_ps_ui_{tag}_{pid}_{seq}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_flat_tin(e0: f64, n0: f64, width: f64, height: f64, z: f64) -> TinMesh {
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(e0, n0, z),
            Vec3::new(e0 + width, n0, z),
            Vec3::new(e0 + width, n0 + height, z),
            Vec3::new(e0, n0 + height, z),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec!["TEST".to_string(); 2],
    };
    TinMesh::from_raw_mesh(&raw, 0.001, 1e-10).unwrap()
}

fn poll_until_idle(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while state.worker.is_busy() {
        let _ = state.poll_worker(16.0 / 9.0);
        assert!(
            Instant::now() < deadline,
            "background worker timed out waiting to finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = state.poll_worker(16.0 / 9.0);
}

fn assert_external_links_invariant(state: &AppState) {
    assert!(
        state
            .external_links
            .iter()
            .all(|l| matches!(l.origin, AssetOrigin::External { .. })),
        "AppState.external_links must only contain AssetOrigin::External"
    );
    let bundle = state.build_project_bundle(None);
    assert!(
        bundle
            .project
            .external_links
            .iter()
            .all(|l| matches!(l.origin, AssetOrigin::External { .. })),
        "ProjectBundle.project.external_links must only contain AssetOrigin::External"
    );
}

fn count_files_in(dir: &Path) -> usize {
    if !dir.is_dir() {
        return 0;
    }
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
        .count()
}

/// T8: `[External]` item is Read-Only by default (rejects silent overwrite until Unlock or Import);
/// default export routing points DXF -> `exports/` and CSV -> `reports/` with on-demand creation.
#[test]
fn t8_external_readonly_default_unlock_import_and_export_routing() {
    let tmp = unique_temp_dir("t8_readonly_export");
    let project_dir = tmp.join("Pit8_Project");
    let ext_dir = tmp.join("ExternalShare");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();

    // Standalone mode: export directory routing returns None and creates no folders.
    let mut state = AppState::new();
    assert!(!state.is_project_mode());
    assert_eq!(state.resolve_export_directory(ExportCategory::CadDxf), None);
    assert_eq!(
        state.resolve_export_directory(ExportCategory::ReportCsvOrExcel),
        None
    );

    // Initialize project in memory -> Project Mode active, export folders NOT created until requested.
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);
    assert!(state.is_project_mode());
    assert!(!project_dir.join(PROJECT_EXPORTS_DIR).exists());
    assert!(!project_dir.join(PROJECT_REPORTS_DIR).exists());

    // On-demand export routing: DXF -> exports/, CSV -> reports/.
    let dxf_dir = state
        .resolve_export_directory(ExportCategory::CadDxf)
        .expect("DXF export dir in project mode");
    let csv_dir = state
        .resolve_export_directory(ExportCategory::ReportCsvOrExcel)
        .expect("CSV export dir in project mode");
    assert_eq!(dxf_dir, project_dir.join(PROJECT_EXPORTS_DIR));
    assert_eq!(csv_dir, project_dir.join(PROJECT_REPORTS_DIR));
    assert!(dxf_dir.is_dir());
    assert!(csv_dir.is_dir());

    // Add external asset #1 -> Read-Only by default.
    let ext_file_1 = ext_dir.join("pit8_ext.dgn");
    fs::write(&ext_file_1, b"ext1-initial").unwrap();
    let surf1_id = state
        .add_surface_tin(
            "ExtSurf1",
            make_flat_tin(UTM_E, UTM_N, 80.0, 80.0, 100.0),
            Some(ext_file_1.clone()),
        )
        .unwrap();
    assert!(state.surfaces[0].is_external());
    assert!(!state.surfaces[0].is_writable());
    assert_external_links_invariant(&state);

    // Silent save attempt while Read-Only must fail with ReadOnlyExternalAsset and open modal.
    let blocked = state.dispatch_save_design_bytes(
        Some(surf1_id.clone()),
        ext_file_1.clone(),
        b"silent-overwrite-should-fail".to_vec(),
    );
    assert!(matches!(
        blocked,
        Err(AppError::Io(IoError::ReadOnlyExternalAsset { ref path })) if path == &ext_file_1
    ));
    assert!(state.readonly_save_modal.is_some());
    assert_eq!(fs::read(&ext_file_1).unwrap(), b"ext1-initial");

    // Path A: Unlock via explicit confirmation -> save succeeds, then re-lock blocks again.
    state.resolve_readonly_save_unlock().unwrap();
    assert!(state.readonly_save_modal.is_none());
    assert!(state.unlock_external_modal.is_some());
    assert!(state.confirm_unlock_external_asset());
    assert!(state.surfaces[0].is_writable());

    state
        .dispatch_save_design_bytes(
            Some(surf1_id.clone()),
            ext_file_1.clone(),
            b"ext1-unlocked-save".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert_eq!(fs::read(&ext_file_1).unwrap(), b"ext1-unlocked-save");
    assert_eq!(
        count_files_in(
            &project_dir
                .join(HAVEX_INTERNAL_DIR)
                .join(PROJECT_BACKUPS_DIR)
        ),
        1
    );

    // Re-lock immediately restores Read-Only guard without confirmation dialog.
    state
        .request_toggle_unlock_external(ExternalTargetRef::Surface(surf1_id.clone()))
        .unwrap();
    assert!(state.unlock_external_modal.is_none());
    assert!(!state.surfaces[0].is_writable());
    assert!(matches!(
        state.dispatch_save_design_bytes(
            Some(surf1_id),
            ext_file_1.clone(),
            b"blocked-again".to_vec(),
        ),
        Err(AppError::Io(IoError::ReadOnlyExternalAsset { .. }))
    ));
    assert_eq!(fs::read(&ext_file_1).unwrap(), b"ext1-unlocked-save");
    state.readonly_save_modal = None;

    // Path B: Read-Only modal -> Import / Save As into Project converts to writable Internal.
    let ext_file_2 = ext_dir.join("pit8_import_me.dgn");
    fs::write(&ext_file_2, b"ext2-original").unwrap();
    let surf2_id = state
        .add_surface_tin(
            "ExtSurf2",
            make_flat_tin(UTM_E, UTM_N, 60.0, 60.0, 95.0),
            Some(ext_file_2.clone()),
        )
        .unwrap();
    assert!(matches!(
        state.dispatch_save_design_bytes(
            Some(surf2_id.clone()),
            ext_file_2.clone(),
            b"blocked-before-import".to_vec(),
        ),
        Err(AppError::Io(IoError::ReadOnlyExternalAsset { .. }))
    ));
    state.resolve_readonly_save_import_into_project().unwrap();
    assert!(state.adopt_asset_modal.is_some());
    state.confirm_adopt_external_asset().unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());

    let surf2 = state.surfaces.iter().find(|s| s.id == surf2_id).unwrap();
    assert!(!surf2.is_external());
    assert!(surf2.is_writable());
    assert_eq!(
        surf2.source_origin,
        Some(AssetOrigin::Internal {
            rel_path: "group/pit8_import_me.dgn".to_string()
        })
    );
    assert_eq!(fs::read(&ext_file_2).unwrap(), b"ext2-original");

    // Now saving internal copy succeeds cleanly.
    let adopted_path = project_dir
        .join(PROJECT_GROUP_DIR)
        .join("pit8_import_me.dgn");
    state
        .dispatch_save_design_bytes(
            Some(surf2_id),
            adopted_path.clone(),
            b"ext2-edited-inside-project".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert_eq!(
        fs::read(&adopted_path).unwrap(),
        b"ext2-edited-inside-project"
    );
    assert_eq!(fs::read(&ext_file_2).unwrap(), b"ext2-original");
    assert_external_links_invariant(&state);

    let _ = fs::remove_dir_all(&tmp);
}

/// T9: `detect_project_folder` returns `UninitializedFolder` on a plain folder; Cancel keeps
/// Standalone mode and creates zero `.havex/`; Confirm initializes lazily in memory until Save.
#[test]
fn t9_uninitialized_folder_cancel_stays_standalone_and_confirm_is_lazy() {
    let tmp = unique_temp_dir("t9_uninitialized");
    let plain_dir = tmp.join("OrdinaryFolder");
    fs::create_dir_all(&plain_dir).unwrap();
    fs::write(plain_dir.join("notes.txt"), b"plain user file").unwrap();

    assert_eq!(
        detect_project_folder(&plain_dir),
        ProjectOpenKind::UninitializedFolder
    );

    let mut state = AppState::new();
    let kind = state.open_project_folder(plain_dir.clone());
    assert_eq!(kind, ProjectOpenKind::UninitializedFolder);
    assert!(state.init_project_modal.is_some());
    assert!(!state.is_project_mode());
    assert_eq!(state.project_dir, None);

    // Cancel keeps Standalone mode and writes zero bytes / zero `.havex/`.
    state.cancel_initialize_project_folder();
    assert!(state.init_project_modal.is_none());
    assert!(!state.is_project_mode());
    assert_eq!(state.project_dir, None);
    assert!(!plain_dir.join(HAVEX_INTERNAL_DIR).exists());

    // Confirm initializes in memory (lazy: `.havex/` still absent until Save Project).
    assert_eq!(
        state.open_project_folder(plain_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);
    assert!(state.is_project_mode());
    assert_eq!(state.project_mode, ProjectMode::Native);
    assert_eq!(state.project_dir.as_deref(), Some(plain_dir.as_path()));
    assert!(!plain_dir.join(HAVEX_INTERNAL_DIR).exists());

    // Explicit Save Project creates `.havex/project.json` v2 cleanly.
    assert!(state.dispatch_save_current_project());
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(plain_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .is_file());
    assert_eq!(detect_project_folder(&plain_dir), ProjectOpenKind::HavexV2);

    let _ = fs::remove_dir_all(&tmp);
}

/// Additional UI flow: Non-destructive MineScape sidecar open via `AppState` + `WorkerManager`,
/// verifying zero `.havex/` creation until explicit Save Project.
#[test]
fn ui_minescape_sidecar_non_destructive_via_worker() {
    let tmp = unique_temp_dir("ui_sidecar");
    let mns_dir = tmp.join("SNK_SIDE_TEST");
    fs::create_dir_all(mns_dir.join("designs")).unwrap();
    fs::create_dir_all(mns_dir.join("autocad")).unwrap();
    fs::write(mns_dir.join("designs/pit8.dgn"), b"mns_dgn").unwrap();
    fs::write(mns_dir.join("autocad/surface.dxf"), b"0\nEOF\n").unwrap();

    let mns_file = mns_dir.join(MINESCAPE_PROJECT_FILE);
    fs::write(
        &mns_file,
        "MNS_DESCRIPTION = \"Sidecar UI Test\"\nMNS_ORIGINX = 422857\nMNS_ORIGINY = 9693835\nMNS_ORIGINZ = 0\nMNS_DGNUNIT = \"Metres\"\n",
    )
    .unwrap();
    let mns_before = compute_file_fingerprint(&mns_file).unwrap();

    let mut state = AppState::new();
    let kind = state.open_project_folder(mns_dir.clone());
    assert_eq!(kind, ProjectOpenKind::MinescapeSidecarNew);
    assert!(state.init_project_modal.is_none());
    poll_until_idle(&mut state);

    assert!(state.last_error.is_none());
    assert!(state.is_project_mode());
    assert_eq!(state.project_mode, ProjectMode::MinescapeSidecar);
    assert_eq!(state.project_origin, Some([422_857.0, 9_693_835.0, 0.0]));
    assert_eq!(
        state.minescape_description.as_deref(),
        Some("Sidecar UI Test")
    );
    let top_names: Vec<&str> = state
        .workspace_entries
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(top_names, vec!["autocad", "designs"]);
    assert!(!mns_dir.join(HAVEX_INTERNAL_DIR).exists());
    assert_eq!(compute_file_fingerprint(&mns_file).unwrap(), mns_before);

    // First Save Project lazily writes `.havex/project.json` without touching `.mnsproject`.
    assert!(state.dispatch_save_current_project());
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(mns_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .is_file());
    assert_eq!(compute_file_fingerprint(&mns_file).unwrap(), mns_before);

    let _ = fs::remove_dir_all(&tmp);
}

/// Additional UI flow: `ExternalModificationConflict` modal — all 3 choices:
/// 1. Reload from Disk
/// 2. Overwrite (Create Backup First)
/// 3. Save As Copy into `designs/`
#[test]
fn ui_dgn_external_modification_conflict_all_three_choices() {
    let tmp = unique_temp_dir("ui_conflict_3");
    let project_dir = tmp.join("PitConflict");
    let ext_dir = tmp.join("ExtConflict");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();

    let mut state = AppState::new();
    state.open_project_folder(project_dir.clone());
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    let dgn_path = ext_dir.join("bench_design.dgn");
    fs::write(&dgn_path, b"v0-initial").unwrap();
    let surf_id = state
        .add_surface_tin(
            "BenchDesign",
            make_flat_tin(UTM_E, UTM_N, 50.0, 50.0, 100.0),
            Some(dgn_path.clone()),
        )
        .unwrap();

    // Unlock external file so saves proceed to fingerprint check.
    state
        .request_toggle_unlock_external(ExternalTargetRef::Surface(surf_id.clone()))
        .unwrap();
    assert!(state.confirm_unlock_external_asset());

    // --- Choice 1: Reload from Disk ---
    fs::write(&dgn_path, b"v1-external-edit-A").unwrap();
    state
        .dispatch_save_design_bytes(
            Some(surf_id.clone()),
            dgn_path.clone(),
            b"havex-discarded-write".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_some());
    assert_eq!(fs::read(&dgn_path).unwrap(), b"v1-external-edit-A");

    state.resolve_dgn_conflict_reload().unwrap();
    assert!(state.dgn_conflict_modal.is_none());
    assert_eq!(fs::read(&dgn_path).unwrap(), b"v1-external-edit-A");
    // Reload updated tracked fingerprint, so next save without further external edit succeeds.
    state
        .dispatch_save_design_bytes(
            Some(surf_id.clone()),
            dgn_path.clone(),
            b"v2-havex-after-reload".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_none());
    assert!(state.last_error.is_none());
    assert_eq!(fs::read(&dgn_path).unwrap(), b"v2-havex-after-reload");

    // --- Choice 2: Overwrite (Create Backup First) ---
    let backup_dir = project_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_BACKUPS_DIR);
    let backups_before = count_files_in(&backup_dir);
    fs::write(&dgn_path, b"v3-external-edit-B").unwrap();
    state
        .dispatch_save_design_bytes(
            Some(surf_id.clone()),
            dgn_path.clone(),
            b"v4-havex-overwrite".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_some());

    state.resolve_dgn_conflict_overwrite_with_backup().unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_none());
    assert!(state.last_error.is_none());
    assert_eq!(fs::read(&dgn_path).unwrap(), b"v4-havex-overwrite");
    assert_eq!(count_files_in(&backup_dir), backups_before + 1);
    // Verify backup captured the conflicting external bytes before overwriting.
    let backup_has_external_b = fs::read_dir(&backup_dir)
        .unwrap()
        .flatten()
        .any(|e| fs::read(e.path()).ok().as_deref() == Some(b"v3-external-edit-B".as_slice()));
    assert!(backup_has_external_b);

    // --- Choice 3: Save As Copy into `designs/` ---
    fs::write(&dgn_path, b"v5-external-edit-C").unwrap();
    state
        .dispatch_save_design_bytes(
            Some(surf_id.clone()),
            dgn_path.clone(),
            b"v6-havex-copy".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_some());

    state.resolve_dgn_conflict_save_copy_to_designs().unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_none());
    assert!(state.last_error.is_none());

    // Original conflicting external file remains untouched.
    assert_eq!(fs::read(&dgn_path).unwrap(), b"v5-external-edit-C");
    // Layer now points to an Internal copy under `designs/` with the new bytes.
    let surf = state.surfaces.iter().find(|s| s.id == surf_id).unwrap();
    assert!(!surf.is_external());
    let rel_copy = match &surf.source_origin {
        Some(AssetOrigin::Internal { rel_path }) => rel_path.clone(),
        other => panic!("expected AssetOrigin::Internal, got {other:?}"),
    };
    assert!(rel_copy.starts_with("group/bench_design_copy_"));
    assert_eq!(
        fs::read(project_dir.join(&rel_copy)).unwrap(),
        b"v6-havex-copy"
    );
    assert_external_links_invariant(&state);

    let _ = fs::remove_dir_all(&tmp);
}

/// Additional UI flow: Missing external link detection, Relink, Adopt into `imports/` subfolder,
/// and strict `external_links` invariant (`AssetOrigin::External` only).
#[test]
fn ui_adopt_relink_missing_and_external_links_invariant() {
    let tmp = unique_temp_dir("ui_adopt_relink");
    let project_dir = tmp.join("PitLinks");
    let ext_dir = tmp.join("ExtLinks");
    let moved_dir = tmp.join("ExtMoved");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();
    fs::create_dir_all(&moved_dir).unwrap();

    let mut state = AppState::new();
    state.open_project_folder(project_dir.clone());
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    let ext_a = ext_dir.join("topo_a.dgn");
    let ext_b = ext_dir.join("survey_b.dxf");
    fs::write(&ext_a, b"topo-a-bytes").unwrap();
    fs::write(&ext_b, b"0\nEOF\n").unwrap();

    let surf_a = state
        .add_surface_tin(
            "TopoA",
            make_flat_tin(UTM_E, UTM_N, 40.0, 40.0, 100.0),
            Some(ext_a.clone()),
        )
        .unwrap();
    let surf_b = state
        .add_surface_tin(
            "SurveyB",
            make_flat_tin(UTM_E, UTM_N, 40.0, 40.0, 90.0),
            Some(ext_b.clone()),
        )
        .unwrap();

    // Explicitly try registering an Internal origin into `external_links` -> must be ignored.
    state.register_external_link_if_needed(
        &AssetOrigin::Internal {
            rel_path: "designs/internal_only.dgn".to_string(),
        },
        "internal_only.dgn",
        None,
    );
    assert_eq!(state.external_links.len(), 2);
    assert_external_links_invariant(&state);

    // Save project v2, move `topo_a.dgn` away, and reload into a fresh AppState.
    assert!(state.dispatch_save_current_project());
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());

    let relocated_a = moved_dir.join("topo_a_moved.dgn");
    fs::rename(&ext_a, &relocated_a).unwrap();

    let mut reloaded = AppState::new();
    assert_eq!(
        reloaded.open_project_folder(project_dir.clone()),
        ProjectOpenKind::HavexV2
    );
    poll_until_idle(&mut reloaded);
    assert!(reloaded.last_error.is_none());
    assert_external_links_invariant(&reloaded);

    // `TopoA` and its ExternalLink must be marked Missing.
    let loaded_surf_a = reloaded.surfaces.iter().find(|s| s.id == surf_a).unwrap();
    assert_eq!(loaded_surf_a.source_status, ExternalLinkStatus::Missing);
    let link_a_id = reloaded
        .external_links
        .iter()
        .find(|l| l.display_name == "topo_a.dgn")
        .unwrap()
        .id
        .clone();
    assert_eq!(
        reloaded.external_link_status(&link_a_id),
        ExternalLinkStatus::Missing
    );

    // Relink `TopoA` to its relocated path -> status returns to Available.
    reloaded
        .relink_external_asset(
            ExternalTargetRef::ExternalLink(link_a_id.clone()),
            relocated_a.clone(),
        )
        .unwrap();
    assert_eq!(
        reloaded.external_link_status(&link_a_id),
        ExternalLinkStatus::Available
    );
    let relinked_surf_a = reloaded.surfaces.iter().find(|s| s.id == surf_a).unwrap();
    assert_eq!(relinked_surf_a.source_status, ExternalLinkStatus::Available);
    assert_eq!(
        relinked_surf_a.source_path.as_deref(),
        Some(relocated_a.as_path())
    );
    assert_external_links_invariant(&reloaded);

    // Adopt `SurveyB` into `imports/2026-12/` -> converts to Internal and removes from external_links.
    reloaded
        .open_adopt_asset_modal(ExternalTargetRef::Surface(surf_b.clone()))
        .unwrap();
    if let Some(modal) = reloaded.adopt_asset_modal.as_mut() {
        modal.target_folder = AdoptTargetFolder::Imports;
        modal.subfolder = "2026-12".to_string();
    }
    reloaded.confirm_adopt_external_asset().unwrap();
    poll_until_idle(&mut reloaded);
    assert!(reloaded.last_error.is_none());

    let adopted_surf_b = reloaded.surfaces.iter().find(|s| s.id == surf_b).unwrap();
    assert!(!adopted_surf_b.is_external());
    assert_eq!(
        adopted_surf_b.source_origin,
        Some(AssetOrigin::Internal {
            rel_path: "imports/2026-12/survey_b.dxf".to_string()
        })
    );
    assert!(project_dir
        .join(PROJECT_IMPORTS_DIR)
        .join("2026-12/survey_b.dxf")
        .is_file());
    assert_eq!(fs::read(&ext_b).unwrap(), b"0\nEOF\n");
    assert_eq!(reloaded.external_links.len(), 1);
    assert_external_links_invariant(&reloaded);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn hvxgrp_dxf_import_single_vs_separate_layers_and_reopen_in_group_dir() {
    let tmp = unique_temp_dir("hvxgrp_ui");
    let project_dir = tmp.join("PitHvxGrp");
    fs::create_dir_all(&project_dir).unwrap();

    let dxf_path = tmp.join("pit8_topo.dxf");
    let dxf_content = "\
0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\nCREST\n10\n500000.0\n20\n9800000.0\n30\n100.0\n11\n500020.0\n21\n9800000.0\n31\n100.0\n\
0\nLINE\n8\nTOE\n10\n500000.0\n20\n9800015.0\n30\n90.0\n11\n500020.0\n21\n9800015.0\n31\n90.0\n\
0\nENDSEC\n0\nEOF\n";
    fs::write(&dxf_path, dxf_content).unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    // 1. Default top option: merge into 1 layer -> writes `<project>/group/pit8_topo.hvxgrp` immediately.
    state.open_dxf_import_group_dialog(vec![dxf_path.clone()]);
    let dlg = state.dxf_import_group_dialog.as_ref().unwrap();
    assert!(dlg.merge_into_single_layer);
    assert_eq!(dlg.dxf_layers.len(), 2);

    let (grp_path, names) = state.confirm_dxf_import_into_hvxgrp().unwrap();
    assert_eq!(
        grp_path,
        project_dir.join(PROJECT_GROUP_DIR).join("pit8_topo.hvxgrp")
    );
    assert!(grp_path.is_file());
    assert_eq!(names, vec!["pit8_topo".to_string()]);
    assert_eq!(state.boundaries.len(), 1);
    assert_eq!(state.boundaries[0].name, "pit8_topo");

    // 2. Import separate layers into the same `.hvxgrp` group with AutoRename.
    state.open_dxf_import_group_dialog_for_group(
        vec![dxf_path.clone()],
        Some("pit8_topo.hvxgrp".to_string()),
    );
    if let Some(dlg) = state.dxf_import_group_dialog.as_mut() {
        dlg.merge_into_single_layer = false;
        dlg.selected_dxf_layers = vec![true, true];
        dlg.conflict_policy = havex_io::LayerConflictPolicy::AutoRename;
    }
    let (grp_path_2, names_2) = state.confirm_dxf_import_into_hvxgrp().unwrap();
    assert_eq!(grp_path_2, grp_path);
    assert_eq!(names_2.len(), 2);
    assert_eq!(state.boundaries.len(), 3);

    // 3. Reopening the `.hvxgrp` in a fresh AppState restores all 3 compressed layers cleanly.
    let mut fresh = AppState::new();
    fresh.open_workspace_file(grp_path).unwrap();
    assert_eq!(fresh.boundaries.len(), 3);
    assert!(fresh.boundaries.iter().any(|b| b.name == "pit8_topo"));
    assert!(fresh.boundaries.iter().any(|b| b.name == "CREST"));
    assert!(fresh.boundaries.iter().any(|b| b.name == "TOE"));

    let _ = fs::remove_dir_all(&tmp);
}

fn build_synthetic_mincom_dgn(origin: [f64; 3]) -> Vec<u8> {
    let page_size: usize = 2048;
    let idx_block_off: usize = page_size * 2;
    let mut buf = vec![0u8; page_size * 3];

    buf[0x00..0x04].copy_from_slice(&0x0004_53f9_u32.to_le_bytes());
    buf[0x14..0x18].copy_from_slice(&(page_size as u32).to_le_bytes());
    buf[0x3c..0x3c + havex_io::MINCOM_DGN_SIGNATURE.len()]
        .copy_from_slice(havex_io::MINCOM_DGN_SIGNATURE);
    buf[page_size..page_size + 4].copy_from_slice(&(idx_block_off as u32).to_le_bytes());

    let mut records: Vec<(usize, usize)> = Vec::new();
    let mut push_rec = |data: &[u8], buf: &mut Vec<u8>| {
        let off = buf.len();
        buf.extend_from_slice(data);
        records.push((off, data.len()));
    };

    let mut origin_rec = vec![0u8; 0x5f + 24];
    origin_rec[0] = 0x81;
    origin_rec[0x5f..0x67].copy_from_slice(&origin[0].to_le_bytes());
    origin_rec[0x67..0x6f].copy_from_slice(&origin[1].to_le_bytes());
    origin_rec[0x6f..0x77].copy_from_slice(&origin[2].to_le_bytes());
    push_rec(&origin_rec, &mut buf);

    let mut lrec = vec![b' '; 75];
    lrec[0] = 0x86;
    lrec[1..3].copy_from_slice(&0u16.to_le_bytes());
    lrec[3..8].copy_from_slice(b"PIT_A");
    push_rec(&lrec, &mut buf);

    let pts = [
        (0.0f32, 0.0f32, 10.0f32),
        (50.0, 0.0, 10.0),
        (50.0, 50.0, 10.0),
    ];
    let mut r = vec![0u8; 30 + 24 + pts.len() * 12];
    r[0..2].copy_from_slice(&2u16.to_le_bytes());
    r[2..4].copy_from_slice(&0u16.to_le_bytes());
    r[20..24].copy_from_slice(&(pts.len() as u32).to_le_bytes());
    let xyz = 30 + 24;
    for (i, &(x, y, z)) in pts.iter().enumerate() {
        r[xyz + i * 4..xyz + (i + 1) * 4].copy_from_slice(&x.to_le_bytes());
        r[xyz + (pts.len() + i) * 4..xyz + (pts.len() + i + 1) * 4]
            .copy_from_slice(&y.to_le_bytes());
        r[xyz + (pts.len() * 2 + i) * 4..xyz + (pts.len() * 2 + i + 1) * 4]
            .copy_from_slice(&z.to_le_bytes());
    }
    push_rec(&r, &mut buf);

    buf[idx_block_off..idx_block_off + 4].copy_from_slice(&(records.len() as u32).to_le_bytes());
    for (i, &(off, len)) in records.iter().enumerate() {
        let e = idx_block_off + 8 + i * 16;
        buf[e..e + 4].copy_from_slice(&(off as u32).to_le_bytes());
        buf[e + 4..e + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }
    buf
}

#[test]
fn adopted_dgn_auto_converted_to_hvxgrp_hydrates_cold_layer_without_eof() {
    let tmp = unique_temp_dir("adopt_dgn_hvxgrp_cold");
    let project_dir = tmp.join("PitProject");
    let ext_dir = tmp.join("ExternalMns");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();

    let dgn_path = ext_dir.join("pit8_real.dgn");
    fs::write(
        &dgn_path,
        build_synthetic_mincom_dgn([500_000.0, 9_800_000.0, 0.0]),
    )
    .unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    // Import the external `.dgn` and force the layer into Cold state (as happens for large DGNs).
    state
        .import_dgn_cad_layers_into_group(&dgn_path, &["PIT_A".to_string()], Some("pit8_real.dgn"))
        .unwrap();
    assert_eq!(state.boundaries.len(), 1);
    let bnd_id = state.boundaries[0].id.clone();
    state.boundaries[0].raw_data = None;
    state.boundaries[0].visible = false;
    assert!(state.boundaries[0].is_cold());
    assert!(state.boundaries[0].cold_source.is_some());

    // Adopt into `group/` -> auto-converts `.dgn` to `.hvxgrp` and must migrate cold source.
    state
        .open_adopt_asset_modal(ExternalTargetRef::Boundary(bnd_id.clone()))
        .unwrap();
    state.confirm_adopt_external_asset().unwrap();
    poll_until_idle(&mut state);

    let bnd = state.boundaries.iter().find(|b| b.id == bnd_id).unwrap();
    assert_eq!(
        bnd.source_path.as_deref(),
        Some(
            project_dir
                .join(PROJECT_GROUP_DIR)
                .join("pit8_real.hvxgrp")
                .as_path()
        )
    );
    assert!(
        bnd.cold_source.is_none(),
        "stale DGN cold_source must be cleared"
    );
    assert!(
        bnd.hvxgrp_cold_source.is_some(),
        "cold source must migrate to HvxGrpColdSource"
    );

    // Turning the layer visible in the viewport must hydrate cleanly from `.hvxgrp` (no UnexpectedEof).
    state.boundaries[0].visible = true;
    state.sync_boundary_layer(&bnd_id).unwrap();
    let hydrated = state.boundaries.iter().find(|b| b.id == bnd_id).unwrap();
    let raw = hydrated.raw_data.as_ref().expect("layer must be hydrated");
    assert_eq!(raw.strings.polylines.len(), 1);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn convert_project_dgn_to_hvxgrp_deletes_old_dgn_rebinds_layers_and_guards_external_or_sidecar() {
    let tmp = unique_temp_dir("convert_proj_dgn");
    let project_dir = tmp.join("NativePit");
    let ext_dir = tmp.join("Outside");
    let mns_dir = tmp.join("MineScapeProj");
    fs::create_dir_all(project_dir.join(PROJECT_GROUP_DIR)).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();
    fs::create_dir_all(mns_dir.join("designs")).unwrap();

    let dgn_bytes = build_synthetic_mincom_dgn([500_000.0, 9_800_000.0, 0.0]);
    let internal_dgn = project_dir.join(PROJECT_GROUP_DIR).join("bench_old.dgn");
    let expected_hvxgrp = project_dir.join(PROJECT_GROUP_DIR).join("bench_old.hvxgrp");
    let external_dgn = ext_dir.join("outside.dgn");
    let sidecar_dgn = mns_dir.join("designs").join("mns_pit.dgn");
    fs::write(&internal_dgn, &dgn_bytes).unwrap();
    fs::write(&external_dgn, &dgn_bytes).unwrap();
    fs::write(&sidecar_dgn, &dgn_bytes).unwrap();
    fs::write(
        mns_dir.join(MINESCAPE_PROJECT_FILE),
        "MNS_DESCRIPTION = \"Guard Test\"\nMNS_ORIGINX = 500000\nMNS_ORIGINY = 9800000\nMNS_ORIGINZ = 0\nMNS_DGNUNIT = \"Metres\"\n",
    )
    .unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    // 1. External `.dgn` must be rejected and remain untouched.
    assert!(state
        .open_convert_project_dgn_modal(external_dgn.clone())
        .is_err());
    assert!(external_dgn.is_file());

    // 2. Project-internal `.dgn` (loaded Cold) converts to `.hvxgrp`, deletes `.dgn`, and hydrates cleanly.
    state
        .import_dgn_cad_layers_into_group(
            &internal_dgn,
            &["PIT_A".to_string()],
            Some("bench_old.dgn"),
        )
        .unwrap();
    let bnd_id = state.boundaries[0].id.clone();
    state.boundaries[0].raw_data = None;
    state.boundaries[0].visible = false;

    state
        .open_convert_project_dgn_modal(internal_dgn.clone())
        .unwrap();
    assert!(state.convert_dgn_modal.is_some());
    state.confirm_convert_project_dgn_to_hvxgrp().unwrap();
    poll_until_idle(&mut state);

    assert!(expected_hvxgrp.is_file(), ".hvxgrp must be created");
    assert!(!internal_dgn.exists(), "old project .dgn must be deleted");

    let bnd = state.boundaries.iter().find(|b| b.id == bnd_id).unwrap();
    assert_eq!(bnd.source_path.as_deref(), Some(expected_hvxgrp.as_path()));
    assert_eq!(bnd.file_group_name.as_deref(), Some("bench_old"));
    assert!(bnd.cold_source.is_none());
    assert!(bnd.hvxgrp_cold_source.is_some());

    state.boundaries[0].visible = true;
    state.sync_boundary_layer(&bnd_id).unwrap();
    assert_eq!(
        state.boundaries[0]
            .raw_data
            .as_ref()
            .unwrap()
            .strings
            .polylines
            .len(),
        1
    );

    // 3. MineScape Sidecar mode must refuse converting/deleting `.dgn`.
    let mut sidecar = AppState::new();
    assert_eq!(
        sidecar.open_project_folder(mns_dir.clone()),
        ProjectOpenKind::MinescapeSidecarNew
    );
    poll_until_idle(&mut sidecar);
    assert!(sidecar
        .open_convert_project_dgn_modal(sidecar_dgn.clone())
        .is_err());
    assert!(sidecar_dgn.is_file());

    let _ = fs::remove_dir_all(&tmp);
}

/// Verify:
/// 1. `save_project` creates `<project_name>.havex` launcher and `open_startup_path` opens the project.
/// 2. Opening a project auto-loads `group/*.hvxgrp` into Layer Tree as cold/hidden layers.
/// 3. External `.hvxgrp` groups are persisted via `external_links`, auto-restored when available,
///    shown with `[External · Missing]` placeholder when missing, and hydrated on `relink_external_asset`.
#[test]
fn project_open_autoloads_groups_external_relink_and_havex_launcher() {
    use havex_app::state::MISSING_EXTERNAL_GROUP_PLACEHOLDER;
    use havex_geom::Polyline3D;
    use havex_io::{
        project_launcher_filename, upsert_layers_into_hvxgrp, HvxGrpLayerInput,
        LayerConflictPolicy, RawImportData, SafeWriteOptions,
    };

    let tmp = unique_temp_dir("autoload_groups_launcher");
    let project_dir = tmp.join("Pit8_AutoGroup");
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    let ext_dir = tmp.join("ExternalGroups");
    fs::create_dir_all(&group_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();

    let make_raw_layer = |layer_name: &str, dx: f64| {
        let mut raw = RawImportData::default();
        raw.strings.polylines.push(Polyline3D {
            vertices: vec![
                Vec3::new(UTM_E + dx, UTM_N, 100.0),
                Vec3::new(UTM_E + dx + 25.0, UTM_N, 100.0),
            ],
            closed: false,
            layer: layer_name.to_string(),
            string_id: None,
        });
        raw
    };

    // Create internal group container in `group/` and external group container outside project.
    let internal_grp = group_dir.join("pit8_internal.hvxgrp");
    upsert_layers_into_hvxgrp(
        &internal_grp,
        &[HvxGrpLayerInput {
            name: "BENCH_100".to_string(),
            data: make_raw_layer("BENCH_100", 0.0),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let external_grp = ext_dir.join("shared_ext.hvxgrp");
    upsert_layers_into_hvxgrp(
        &external_grp,
        &[HvxGrpLayerInput {
            name: "EXT_CREST".to_string(),
            data: make_raw_layer("EXT_CREST", 50.0),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    // Initialize project, open external `.hvxgrp`, and Save Project.
    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    state.open_hvxgrp_file(external_grp.clone()).unwrap();
    assert_external_links_invariant(&state);

    state.dispatch_save_project(project_dir.clone());
    poll_until_idle(&mut state);

    // Launcher `<project_name>.havex` must exist in project root.
    let launcher_path = project_dir.join(project_launcher_filename(&state.project_name));
    assert!(
        launcher_path.is_file(),
        "expected launcher file at {}",
        launcher_path.display()
    );

    // Reopen via launcher file (`open_startup_path`): both internal `group/` and external `.hvxgrp`
    // must auto-load into Layer Tree as cold & hidden layers.
    let mut reopened = AppState::new();
    reopened.open_startup_path(launcher_path.clone());
    poll_until_idle(&mut reopened);

    assert!(reopened.is_project_mode());
    assert!(reopened.cad_groups.iter().any(|g| g == "pit8_internal"));
    assert!(reopened.cad_groups.iter().any(|g| g == "shared_ext"));

    let int_bnd = reopened
        .boundaries
        .iter()
        .find(|b| b.name == "BENCH_100")
        .expect("internal group layer must auto-load");
    assert!(!int_bnd.visible);
    assert!(
        int_bnd.raw_data.is_none(),
        "auto-loaded group must start cold"
    );
    assert!(int_bnd.hvxgrp_cold_source.is_some());

    let ext_bnd = reopened
        .boundaries
        .iter()
        .find(|b| b.name == "EXT_CREST")
        .expect("external group layer must auto-load");
    assert!(!ext_bnd.visible);
    assert!(ext_bnd.raw_data.is_none());
    assert_eq!(ext_bnd.source_status, ExternalLinkStatus::Available);

    // Move external file away -> reopen project -> missing placeholder must appear in Layer Tree.
    let moved_ext = ext_dir.join("shared_ext_moved.hvxgrp");
    fs::rename(&external_grp, &moved_ext).unwrap();

    let mut missing_state = AppState::new();
    missing_state.open_startup_path(launcher_path);
    poll_until_idle(&mut missing_state);

    assert!(missing_state.cad_groups.iter().any(|g| g == "shared_ext"));
    let placeholder = missing_state
        .boundaries
        .iter()
        .find(|b| b.resolved_file_group() == "shared_ext")
        .expect("missing external group placeholder must appear in Layer Tree");
    assert_eq!(placeholder.name, MISSING_EXTERNAL_GROUP_PLACEHOLDER);
    assert_eq!(placeholder.source_status, ExternalLinkStatus::Missing);

    // Relink missing external group to moved file -> placeholder replaced by real cold layer!
    missing_state
        .relink_external_asset(
            ExternalTargetRef::CadGroup("shared_ext".to_string()),
            moved_ext.clone(),
        )
        .unwrap();

    assert!(
        !missing_state
            .boundaries
            .iter()
            .any(|b| b.name == MISSING_EXTERNAL_GROUP_PLACEHOLDER),
        "placeholder must be removed after relink"
    );
    let relinked = missing_state
        .boundaries
        .iter()
        .find(|b| b.name == "EXT_CREST")
        .expect("relinked external group layer must be loaded");
    assert_eq!(relinked.source_status, ExternalLinkStatus::Available);
    assert_eq!(relinked.source_path.as_deref(), Some(moved_ext.as_path()));
    assert!(relinked.hvxgrp_cold_source.is_some());

    // Paste a new `.hvxgrp` manually into `group/` and call `refresh_project_groups()`.
    let pasted_grp = group_dir.join("pasted_manual.hvxgrp");
    upsert_layers_into_hvxgrp(
        &pasted_grp,
        &[HvxGrpLayerInput {
            name: "MANUAL_LAYER".to_string(),
            data: make_raw_layer("MANUAL_LAYER", 100.0),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    let refreshed = missing_state.refresh_project_groups();
    poll_until_idle(&mut missing_state);
    assert_eq!(refreshed, 1);
    assert!(missing_state
        .cad_groups
        .iter()
        .any(|g| g == "pasted_manual"));
    assert!(missing_state
        .boundaries
        .iter()
        .any(|b| b.name == "MANUAL_LAYER"));

    let _ = fs::remove_dir_all(&tmp);
}

/// Regression test:
/// - External `.dgn` with closed polygons + multiple layers adopted into project (`group/*.hvxgrp`),
///   hydrated, saved, and reopened must NOT explode into `LAYER::LAYER#1` fragments or lose layers,
///   and must drop the `.hvxgrp` extension and `[External]` badge.
/// - Re-importing a `.dgn` with the same name detects `conflicting_group` and suggests a custom name.
#[test]
fn adopted_dgn_save_reopen_preserves_all_hvxgrp_layers_and_detects_dgn_conflict() {
    use havex_app::state::DgnGroupConflictMode;
    use havex_geom::{Aabb2, BoundaryFeature, BoundaryPolygon, Vec2};

    let tmp = unique_temp_dir("adopt_dgn_reopen_no_explode");
    let project_dir = tmp.join("Pit8_Reopen");
    let ext_dir = tmp.join("ExternalDgn");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();

    let dgn_bytes = build_synthetic_mincom_dgn([UTM_E, UTM_N, 0.0]);
    let ext_dgn = ext_dir.join("comb_p08.dgn");
    fs::write(&ext_dgn, &dgn_bytes).unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    state
        .import_dgn_cad_layers_into_group(&ext_dgn, &["PIT_A".to_string()], None)
        .unwrap();

    // Simulate a hydrated CAD layer containing multiple extracted closed polygon features
    // (the exact condition that previously caused `build_project_bundle` to explode it into
    // `PIT_A::PIT_A#1..#N` fragments and drop remaining container layers on reopen).
    let make_feat = |id: u32, dx: f64| {
        let ring = vec![
            Vec2::new(UTM_E + dx, UTM_N),
            Vec2::new(UTM_E + dx + 10.0, UTM_N),
            Vec2::new(UTM_E + dx + 10.0, UTM_N + 10.0),
            Vec2::new(UTM_E + dx, UTM_N + 10.0),
        ];
        let poly = BoundaryPolygon {
            exterior: ring,
            holes: Vec::new(),
        };
        let aabb = poly
            .aabb()
            .unwrap_or_else(|| Aabb2::new(Vec2::new(UTM_E, UTM_N), Vec2::new(UTM_E, UTM_N)));
        let area_2d = poly.area_2d();
        BoundaryFeature {
            id,
            label: format!("PIT_A#{id}"),
            source_layer: "PIT_A".to_string(),
            polygon: poly,
            aabb,
            area_2d,
            exterior_z: vec![10.0; 4],
            holes_z: Vec::new(),
        }
    };
    state.boundaries[0].features = vec![make_feat(1, 0.0), make_feat(2, 20.0)];

    state
        .open_adopt_asset_modal(ExternalTargetRef::CadGroup("comb_p08.dgn".to_string()))
        .unwrap();
    state.confirm_adopt_external_asset().unwrap();
    poll_until_idle(&mut state);

    assert!(state.cad_groups.iter().any(|g| g == "comb_p08"));
    assert!(!state.cad_groups.iter().any(|g| g == "comb_p08.dgn"));
    assert!(state.external_links.is_empty());

    state.dispatch_save_project(project_dir.clone());
    poll_until_idle(&mut state);

    let mut reopened = AppState::new();
    reopened.open_project_folder(project_dir.clone());
    poll_until_idle(&mut reopened);

    assert!(reopened.cad_groups.iter().any(|g| g == "comb_p08"));
    assert!(!reopened.cad_groups.iter().any(|g| g.ends_with(".hvxgrp")));
    assert!(!reopened.cad_groups.iter().any(|g| g.ends_with(".dgn")));
    assert!(
        !reopened.boundaries.iter().any(|b| b.name.contains("::")),
        "container-backed layers must never explode into LAYER::LAYER#N fragments"
    );
    assert!(reopened.boundaries.iter().any(|b| b.name == "PIT_A"));
    assert!(reopened
        .boundaries
        .iter()
        .all(|b| matches!(b.source_origin, Some(AssetOrigin::Internal { .. }))));

    reopened
        .open_dgn_import_dialog(ext_dgn.clone(), false)
        .unwrap();
    let modal = reopened
        .dgn_import_modal
        .as_ref()
        .expect("DGN import modal must be open");
    assert_eq!(modal.conflicting_group.as_deref(), Some("comb_p08"));
    assert_eq!(modal.conflict_mode, DgnGroupConflictMode::Merge);
    assert_eq!(modal.custom_group_name, "comb_p08_2");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn delete_internal_hvxgrp_and_hvxsfc_with_confirm_and_protect_external_and_dgn() {
    use havex_app::state::DeleteConfirmTarget;
    use havex_io::{
        inspect_hvxgrp_file, inspect_hvxsfc_file, upsert_layers_into_hvxgrp, write_hvxsfc_file,
        HvxGrpLayerInput, HvxSfcSurfaceInput, LayerConflictPolicy, RawImportData, SafeWriteOptions,
        PROJECT_SURFACE_DIR,
    };

    let tmp = unique_temp_dir("delete_confirm_safety");
    let project_dir = tmp.join("native_proj");
    let external_dir = tmp.join("external_assets");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(&external_dir).unwrap();

    // Initialize and save a Havex v2 Native project.
    let mut state = AppState::new();
    state.open_project_folder(project_dir.clone());
    assert!(state.confirm_initialize_project_folder());
    assert!(state.dispatch_save_current_project());
    poll_until_idle(&mut state);

    // 1. Create an internal `.hvxgrp` with 2 layers (`LAYER_A`, `LAYER_B`).
    let mut raw_a = RawImportData::default();
    raw_a.points.points.push(Vec3::new(UTM_E, UTM_N, 100.0));
    raw_a.points.layers.push("LAYER_A".to_string());
    raw_a.point_colors.push(None);
    let mut raw_b = RawImportData::default();
    raw_b
        .points
        .points
        .push(Vec3::new(UTM_E + 10.0, UTM_N, 101.0));
    raw_b.points.layers.push("LAYER_B".to_string());
    raw_b.point_colors.push(None);

    let hvxgrp_path = project_dir.join(PROJECT_GROUP_DIR).join("pit_cad.hvxgrp");
    fs::create_dir_all(hvxgrp_path.parent().unwrap()).unwrap();
    upsert_layers_into_hvxgrp(
        &hvxgrp_path,
        &[
            HvxGrpLayerInput {
                name: "LAYER_A".to_string(),
                data: raw_a.clone(),
                source_file: None,
                source_sha256: None,
            },
            HvxGrpLayerInput {
                name: "LAYER_B".to_string(),
                data: raw_b,
                source_file: None,
                source_sha256: None,
            },
        ],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    // 2. Create an internal `.hvxsfc` with 2 surfaces (`TOPO`, `DESIGN`).
    let hvxsfc_path = project_dir.join(PROJECT_SURFACE_DIR).join("pit_sfc.hvxsfc");
    fs::create_dir_all(hvxsfc_path.parent().unwrap()).unwrap();
    let tin_topo = make_flat_tin(UTM_E, UTM_N, 50.0, 50.0, 100.0);
    let tin_design = make_flat_tin(UTM_E, UTM_N, 50.0, 50.0, 95.0);
    write_hvxsfc_file(
        &hvxsfc_path,
        Some([UTM_E, UTM_N, 95.0]),
        &[
            HvxSfcSurfaceInput {
                name: "TOPO".to_string(),
                tin: tin_topo.clone(),
                solid_color: [0.3, 0.7, 0.4, 1.0],
                source_file: Some("topo.dxf".to_string()),
                source_sha256: None,
                audit_recipe: None,
            },
            HvxSfcSurfaceInput {
                name: "DESIGN".to_string(),
                tin: tin_design,
                solid_color: [0.7, 0.4, 0.3, 1.0],
                source_file: Some("design.dxf".to_string()),
                source_sha256: None,
                audit_recipe: None,
            },
        ],
        &SafeWriteOptions::default(),
    )
    .unwrap();

    // 3. Create an external `.hvxgrp` and external `.hvxsfc` outside the project folder.
    let ext_hvxgrp = external_dir.join("ext_cad.hvxgrp");
    upsert_layers_into_hvxgrp(
        &ext_hvxgrp,
        &[HvxGrpLayerInput {
            name: "EXT_LAYER".to_string(),
            data: raw_a,
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    let ext_hvxsfc = external_dir.join("ext_sfc.hvxsfc");
    write_hvxsfc_file(
        &ext_hvxsfc,
        Some([UTM_E, UTM_N, 100.0]),
        &[HvxSfcSurfaceInput {
            name: "EXT_TOPO".to_string(),
            tin: tin_topo,
            solid_color: [0.2, 0.5, 0.8, 1.0],
            source_file: Some("ext.dxf".to_string()),
            source_sha256: None,
            audit_recipe: None,
        }],
        &SafeWriteOptions::default(),
    )
    .unwrap();
    let ext_grp_bytes = fs::read(&ext_hvxgrp).unwrap();
    let ext_sfc_bytes = fs::read(&ext_hvxsfc).unwrap();

    // Reopen project so `auto_load_project_groups` and `auto_load_project_surfaces` load both containers.
    let mut reopened = AppState::new();
    reopened.open_project_folder(project_dir.clone());
    poll_until_idle(&mut reopened);
    assert!(reopened.last_error.is_none());

    // Also open the external containers into the workspace.
    reopened.open_hvxgrp_file(ext_hvxgrp.clone()).unwrap();
    reopened.open_hvxsfc_file(ext_hvxsfc.clone()).unwrap();

    // Verify internal CAD layer delete -> opens confirmation modal -> removes from `.hvxgrp` on disk.
    let layer_a_id = reopened
        .boundaries
        .iter()
        .find(|b| b.name == "LAYER_A")
        .unwrap()
        .id
        .clone();
    reopened.request_delete_cad_layer(&layer_a_id);
    assert!(matches!(
        reopened.delete_confirm_modal.as_ref().map(|m| &m.target),
        Some(DeleteConfirmTarget::CadLayer { layer_name, .. }) if layer_name == "LAYER_A"
    ));
    reopened.confirm_delete_modal().unwrap();
    assert!(reopened.delete_confirm_modal.is_none());
    assert!(!reopened.boundaries.iter().any(|b| b.name == "LAYER_A"));
    let grp_idx = inspect_hvxgrp_file(&hvxgrp_path).unwrap();
    assert_eq!(grp_idx.layers.len(), 1);
    assert_eq!(grp_idx.layers[0].name, "LAYER_B");

    // Verify internal CAD group delete -> opens confirmation modal -> deletes `.hvxgrp` file from disk.
    reopened.request_delete_cad_group("pit_cad");
    assert!(matches!(
        reopened.delete_confirm_modal.as_ref().map(|m| &m.target),
        Some(DeleteConfirmTarget::CadGroup { group_name, .. }) if group_name == "pit_cad"
    ));
    reopened.confirm_delete_modal().unwrap();
    assert!(!hvxgrp_path.exists());

    // Verify internal Surface delete -> opens confirmation modal -> removes from `.hvxsfc` on disk.
    let topo_id = reopened
        .surfaces
        .iter()
        .find(|s| s.name == "TOPO")
        .unwrap()
        .id
        .clone();
    reopened.request_delete_surface(&topo_id);
    assert!(matches!(
        reopened.delete_confirm_modal.as_ref().map(|m| &m.target),
        Some(DeleteConfirmTarget::Surface { surface_name, .. }) if surface_name == "TOPO"
    ));
    reopened.confirm_delete_modal().unwrap();
    let sfc_idx = inspect_hvxsfc_file(&hvxsfc_path).unwrap();
    assert_eq!(sfc_idx.surfaces.len(), 1);
    assert_eq!(sfc_idx.surfaces[0].name, "DESIGN");

    // Verify internal Surface group delete -> opens confirmation modal -> deletes `.hvxsfc` file from disk.
    reopened.request_delete_surface_group("pit_sfc");
    assert!(matches!(
        reopened.delete_confirm_modal.as_ref().map(|m| &m.target),
        Some(DeleteConfirmTarget::SurfaceGroup { group_name, .. }) if group_name == "pit_sfc"
    ));
    reopened.confirm_delete_modal().unwrap();
    assert!(!hvxsfc_path.exists());

    // Verify external `.hvxgrp` and `.hvxsfc` are NEVER deleted from disk (only unloaded).
    let ext_layer_id = reopened
        .boundaries
        .iter()
        .find(|b| b.name == "EXT_LAYER")
        .unwrap()
        .id
        .clone();
    assert!(reopened
        .resolve_deletable_cad_layer_hvxgrp(&ext_layer_id)
        .is_none());
    reopened.request_delete_cad_layer(&ext_layer_id);
    assert!(reopened.delete_confirm_modal.is_none());
    assert_eq!(fs::read(&ext_hvxgrp).unwrap(), ext_grp_bytes);

    let ext_surf_id = reopened
        .surfaces
        .iter()
        .find(|s| s.name == "EXT_TOPO")
        .unwrap()
        .id
        .clone();
    assert!(reopened
        .resolve_deletable_surface_hvxsfc(&ext_surf_id)
        .is_none());
    reopened.request_delete_surface(&ext_surf_id);
    assert!(reopened.delete_confirm_modal.is_none());
    assert_eq!(fs::read(&ext_hvxsfc).unwrap(), ext_sfc_bytes);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn live_saving_persists_initialized_project_and_respects_minescape_sidecar_readonly() {
    use havex_io::{
        upsert_layers_into_hvxgrp, write_hvxsfc_file, HvxGrpLayerInput, HvxSfcSurfaceInput,
        LayerConflictPolicy, RawImportData, SafeWriteOptions, PROJECT_SURFACE_DIR,
    };

    let tmp = unique_temp_dir("live_saving_full");
    let native_dir = tmp.join("native_live");
    let sidecar_dir = tmp.join("sidecar_ro");
    fs::create_dir_all(&native_dir).unwrap();
    fs::create_dir_all(&sidecar_dir).unwrap();

    // 1. Uninitialized MineScape Sidecar: live-saving MUST stay disabled and never create `.havex/`.
    fs::write(
        sidecar_dir.join(".mnsproject"),
        "MNS_DESCRIPTION = \"Sidecar RO\"\nMNS_ORIGINX = 500000.0\nMNS_ORIGINY = 9800000.0\nMNS_ORIGINZ = 0.0\n",
    )
    .unwrap();
    let mut sidecar = AppState::new();
    assert_eq!(
        sidecar.open_project_folder(sidecar_dir.clone()),
        ProjectOpenKind::MinescapeSidecarNew
    );
    poll_until_idle(&mut sidecar);
    assert!(!sidecar.is_live_save_eligible());
    sidecar.create_cad_group("TEMP_GRP").unwrap();
    assert!(!sidecar.live_save_dirty);
    assert!(!sidecar.flush_live_save_sync().unwrap());
    assert!(!sidecar_dir.join(HAVEX_INTERNAL_DIR).exists());

    // 2. Initialized Native project with `.hvxgrp` and `.hvxsfc`: live-saving persists changes cleanly.
    let mut state = AppState::new();
    state.open_project_folder(native_dir.clone());
    assert!(state.confirm_initialize_project_folder());
    assert!(state.dispatch_save_current_project());
    poll_until_idle(&mut state);
    assert!(state.is_live_save_eligible());

    let mut raw = RawImportData::default();
    raw.points.points.push(Vec3::new(UTM_E, UTM_N, 100.0));
    raw.points.layers.push("PIT".to_string());
    raw.point_colors.push(None);
    let old_grp = native_dir.join(PROJECT_GROUP_DIR).join("old_cad.hvxgrp");
    fs::create_dir_all(old_grp.parent().unwrap()).unwrap();
    upsert_layers_into_hvxgrp(
        &old_grp,
        &[HvxGrpLayerInput {
            name: "PIT".to_string(),
            data: raw,
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    let sfc_path = native_dir.join(PROJECT_SURFACE_DIR).join("pit_tin.hvxsfc");
    fs::create_dir_all(sfc_path.parent().unwrap()).unwrap();
    write_hvxsfc_file(
        &sfc_path,
        Some([UTM_E, UTM_N, 100.0]),
        &[HvxSfcSurfaceInput {
            name: "TOPO".to_string(),
            tin: make_flat_tin(UTM_E, UTM_N, 50.0, 50.0, 100.0),
            solid_color: [0.3, 0.7, 0.4, 1.0],
            source_file: Some("topo.dxf".to_string()),
            source_sha256: None,
            audit_recipe: None,
        }],
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let mut reopened = AppState::new();
    reopened.open_project_folder(native_dir.clone());
    poll_until_idle(&mut reopened);
    assert!(reopened.is_live_save_eligible());
    assert!(!reopened.live_save_dirty);

    // Rename CAD group -> renames `.hvxgrp` on disk and marks dirty.
    reopened.rename_cad_group("old_cad", "new_cad").unwrap();
    assert!(!old_grp.exists());
    assert!(native_dir
        .join(PROJECT_GROUP_DIR)
        .join("new_cad.hvxgrp")
        .is_file());
    assert!(reopened.live_save_dirty);

    // Flush live-save synchronously (simulates app exit / debounce completion).
    // Also verifies `.hvxsfc`-backed surfaces no longer cause `save_project` to fail!
    assert!(reopened.flush_live_save_sync().unwrap());
    assert!(!reopened.live_save_dirty);

    // Reopen and confirm renamed group & surface load cleanly.
    let mut final_state = AppState::new();
    final_state.open_project_folder(native_dir.clone());
    poll_until_idle(&mut final_state);
    assert!(final_state.last_error.is_none());
    assert!(final_state.cad_groups.iter().any(|g| g == "new_cad"));
    assert!(final_state.surfaces.iter().any(|s| s.name == "TOPO"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn group_name_validation_blocks_path_traversal_and_plan_review_pins_boundary() {
    let mut state = AppState::new();
    assert!(state.create_cad_group("../escape").is_err());
    assert!(state.create_cad_group("Pit A/Phase 1").is_err());
    assert!(state.create_surface_group("Pit:Bad").is_err());
    let grp = state.create_cad_group("Pit_A").unwrap();
    assert!(state.rename_cad_group(&grp, "../escape").is_err());
    assert!(state.rename_cad_group(&grp, "Sub\\Dir").is_err());

    state
        .volume
        .plan_review_boundaries
        .entries
        .push(havex_app::state::VolumeBoundaryEntry {
            boundary_layer_id: "bnd_pr_1".to_string(),
            feature_id: 1,
            name: "Eval_PR".to_string(),
            custom_polygon: None,
        });
    assert!(state.is_boundary_pinned("bnd_pr_1"));
    state.volume.plan_review.master_block_layer_id = Some("bnd_mb_1".to_string());
    assert!(state.is_boundary_pinned("bnd_mb_1"));
}
