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
    PROJECT_DESIGNS_DIR, PROJECT_EXPORTS_DIR, PROJECT_IMPORTS_DIR, PROJECT_MANIFEST_FILE,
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
            rel_path: "designs/pit8_import_me.dgn".to_string()
        })
    );
    assert_eq!(fs::read(&ext_file_2).unwrap(), b"ext2-original");

    // Now saving internal copy succeeds cleanly.
    let adopted_path = project_dir
        .join(PROJECT_DESIGNS_DIR)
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
    assert!(rel_copy.starts_with("designs/bench_design_copy_"));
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
