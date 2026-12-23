#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice F3: Project Trash UI Wiring (`docs/specs/trash-safe-mutation.md` T14–T17).
//!
//! All tests run exclusively against synthetic temporary directories; `test_data/` is never touched.

use havex_app::state::{AppState, LayerTransferMode, TrashConfirmAction};
use havex_geom::{Polyline3D, RawTriangleMesh, TinMesh, Vec3};
use havex_io::{
    extract_boundary_features_with_mode, inspect_hvxgrp_file, inspect_hvxsfc_file, list_trash,
    upsert_layers_into_hvxgrp, upsert_surfaces_into_hvxsfc, BoundaryHoleMode, HvxGrpLayerInput,
    HvxSfcSurfaceInput, LayerConflictPolicy, ProjectOpenKind, RawImportData, SafeWriteOptions,
    SurfaceConflictPolicy, TrashItemKind, PROJECT_GROUP_DIR, PROJECT_SURFACE_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_250.0;
const UTM_N: f64 = 9_800_750.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_trash_ui_{tag}_{pid}_{seq}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn poll_until_idle(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while state.worker.is_busy() {
        let _ = state.poll_worker(16.0 / 9.0);
        assert!(Instant::now() < deadline, "background worker timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = state.poll_worker(16.0 / 9.0);
}

fn make_cad_raw(layer_name: &str, z: f64) -> RawImportData {
    let mut raw = RawImportData::default();
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, z),
            Vec3::new(UTM_E + 50.0, UTM_N, z),
            Vec3::new(UTM_E + 50.0, UTM_N + 50.0, z),
            Vec3::new(UTM_E, UTM_N + 50.0, z),
            Vec3::new(UTM_E, UTM_N, z),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("B1".to_string()),
    });
    raw
}

fn make_cad_input(name: &str, z: f64) -> HvxGrpLayerInput {
    HvxGrpLayerInput {
        name: name.to_string(),
        data: make_cad_raw(name, z),
        source_file: None,
        source_sha256: None,
    }
}

fn make_flat_tin(z: f64) -> TinMesh {
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, z),
            Vec3::new(UTM_E + 40.0, UTM_N, z),
            Vec3::new(UTM_E + 40.0, UTM_N + 40.0, z),
            Vec3::new(UTM_E, UTM_N + 40.0, z),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec!["TEST".to_string(); 2],
    };
    TinMesh::from_raw_mesh(&raw, 0.001, 1e-10).unwrap()
}

fn make_surface_input(name: &str, z: f64) -> HvxSfcSurfaceInput {
    HvxSfcSurfaceInput {
        name: name.to_string(),
        tin: make_flat_tin(z),
        solid_color: [0.4, 0.7, 0.5, 1.0],
        audit_recipe: None,
        source_file: None,
        source_sha256: None,
    }
}

fn open_synthetic_project(tag: &str) -> (PathBuf, AppState) {
    let root = unique_temp_dir(tag);
    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(root.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);
    fs::create_dir_all(root.join(PROJECT_GROUP_DIR)).unwrap();
    fs::create_dir_all(root.join(PROJECT_SURFACE_DIR)).unwrap();
    (root, state)
}

/// T14: Deleting a CAD layer and a Surface via `confirm_delete_modal` moves them into
/// `.havex/trash/`, populates `list_trash` / `state.trash_list`, and restoring returns them
/// to the Layer Tree as Cold entries with the right name and group.
#[test]
fn t14_delete_and_restore_cad_layer_and_surface_cold() {
    let (root, mut state) = open_synthetic_project("t14");
    let grp_path = root.join(PROJECT_GROUP_DIR).join("pit_a.hvxgrp");
    let sfc_path = root.join(PROJECT_SURFACE_DIR).join("topo_a.hvxsfc");

    upsert_layers_into_hvxgrp(
        &grp_path,
        &[
            make_cad_input("BND_1", 100.0),
            make_cad_input("BND_2", 105.0),
        ],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    upsert_surfaces_into_hvxsfc(
        &sfc_path,
        &[
            make_surface_input("SURF_1", 200.0),
            make_surface_input("SURF_2", 210.0),
        ],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxgrp_file(grp_path.clone()).unwrap();
    state.open_hvxsfc_file(sfc_path.clone()).unwrap();

    let bnd_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "BND_1")
        .unwrap()
        .id
        .clone();
    let sfc_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "SURF_1")
        .unwrap()
        .id
        .clone();

    // Delete CAD layer through confirmation modal.
    state.request_delete_cad_layer(&bnd_id);
    assert!(state.delete_confirm_modal.is_some());
    state.confirm_delete_modal().unwrap();
    assert!(state
        .status_message
        .contains("Moved 'BND_1' to Trash — restore from Project Explorer › Trash."));
    assert!(!state.boundaries.iter().any(|b| b.name == "BND_1"));

    // Delete Surface through confirmation modal.
    state.request_delete_surface(&sfc_id);
    assert!(state.delete_confirm_modal.is_some());
    state.confirm_delete_modal().unwrap();
    assert!(state
        .status_message
        .contains("Moved 'SURF_1' to Trash — restore from Project Explorer › Trash."));
    assert!(!state.surfaces.iter().any(|s| s.name == "SURF_1"));

    // Verify both entries exist in disk trash and cached state.trash_list.
    let disk_trash = list_trash(&root).unwrap();
    assert_eq!(disk_trash.entries.len(), 2);
    assert_eq!(state.trash_list.entries.len(), 2);

    let cad_trash_id = state
        .trash_list
        .entries
        .iter()
        .find(|e| e.manifest.kind == TrashItemKind::CadLayer)
        .unwrap()
        .manifest
        .trash_id
        .clone();
    let sfc_trash_id = state
        .trash_list
        .entries
        .iter()
        .find(|e| e.manifest.kind == TrashItemKind::Surface)
        .unwrap()
        .manifest
        .trash_id
        .clone();

    // Restore CAD layer -> returns as Cold entry (not hydrated).
    state.request_restore_trash_entry(&cad_trash_id).unwrap();
    let restored_cad = state
        .boundaries
        .iter()
        .find(|b| b.name == "BND_1")
        .expect("restored CAD layer must appear in Layer Tree");
    assert_eq!(restored_cad.resolved_file_group(), "pit_a");
    assert!(!restored_cad.visible);
    assert!(
        restored_cad.raw_data.is_none(),
        "restored CAD layer must start cold"
    );
    assert!(restored_cad.hvxgrp_cold_source.is_some());

    // Restore Surface -> returns as Cold entry (not hydrated).
    state.request_restore_trash_entry(&sfc_trash_id).unwrap();
    let restored_sfc = state
        .surfaces
        .iter()
        .find(|s| s.name == "SURF_1")
        .expect("restored Surface must appear in Layer Tree");
    assert_eq!(restored_sfc.resolved_group_name(), "topo_a");
    assert!(!restored_sfc.visible);
    assert!(
        restored_sfc.tin.is_none(),
        "restored Surface must start cold"
    );
    assert!(restored_sfc.hvxsfc_cold_source.is_some());

    // Trash is now empty.
    assert!(state.trash_list.entries.is_empty());
    assert!(list_trash(&root).unwrap().entries.is_empty());

    let _ = fs::remove_dir_all(&root);
}

/// T15: Deleting CAD group & Surface group moves their container files into Trash (not `remove_file`),
/// and restoring brings both the files and groups back into Project Explorer and Layer Tree.
#[test]
fn t15_delete_and_restore_cad_and_surface_groups_plus_move_group_trash() {
    let (root, mut state) = open_synthetic_project("t15");
    let grp_path = root.join(PROJECT_GROUP_DIR).join("grp_del.hvxgrp");
    let sfc_path = root.join(PROJECT_SURFACE_DIR).join("sfc_del.hvxsfc");

    upsert_layers_into_hvxgrp(
        &grp_path,
        &[make_cad_input("GL1", 100.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    upsert_surfaces_into_hvxsfc(
        &sfc_path,
        &[make_surface_input("GS1", 200.0)],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxgrp_file(grp_path.clone()).unwrap();
    state.open_hvxsfc_file(sfc_path.clone()).unwrap();

    // Delete CAD group -> moved to Trash, file removed from group/.
    state.request_delete_cad_group("grp_del");
    assert!(state.delete_confirm_modal.is_some());
    state.confirm_delete_modal().unwrap();
    assert!(!grp_path.exists());
    assert!(!state.boundaries.iter().any(|b| b.name == "GL1"));

    // Delete Surface group -> moved to Trash, file removed from surface/.
    state.request_delete_surface_group("sfc_del");
    assert!(state.delete_confirm_modal.is_some());
    state.confirm_delete_modal().unwrap();
    assert!(!sfc_path.exists());
    assert!(!state.surfaces.iter().any(|s| s.name == "GS1"));

    assert_eq!(state.trash_list.entries.len(), 2);
    let grp_trash_id = state
        .trash_list
        .entries
        .iter()
        .find(|e| e.manifest.kind == TrashItemKind::CadGroupFile)
        .unwrap()
        .manifest
        .trash_id
        .clone();
    let sfc_trash_id = state
        .trash_list
        .entries
        .iter()
        .find(|e| e.manifest.kind == TrashItemKind::SurfaceGroupFile)
        .unwrap()
        .manifest
        .trash_id
        .clone();

    // Restore both groups.
    state.request_restore_trash_entry(&grp_trash_id).unwrap();
    state.request_restore_trash_entry(&sfc_trash_id).unwrap();

    assert!(grp_path.is_file());
    assert!(sfc_path.is_file());
    assert_eq!(inspect_hvxgrp_file(&grp_path).unwrap().layers.len(), 1);
    assert_eq!(inspect_hvxsfc_file(&sfc_path).unwrap().surfaces.len(), 1);
    assert!(state
        .boundaries
        .iter()
        .any(|b| b.name == "GL1" && b.resolved_file_group() == "grp_del"));
    assert!(state
        .surfaces
        .iter()
        .any(|s| s.name == "GS1" && s.resolved_group_name() == "sfc_del"));

    // Also verify batch group Move moves emptied source container into Trash instead of unlinking.
    let dst_grp = root.join(PROJECT_GROUP_DIR).join("grp_dst.hvxgrp");
    upsert_layers_into_hvxgrp(
        &dst_grp,
        &[make_cad_input("DST_L", 120.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    state.open_hvxgrp_file(dst_grp.clone()).unwrap();
    state
        .transfer_cad_groups_to_group_batch(
            &["grp_del".to_string()],
            "grp_dst",
            LayerTransferMode::Move,
        )
        .unwrap();
    assert!(!grp_path.exists());
    assert!(state
        .trash_list
        .entries
        .iter()
        .any(|e| e.manifest.kind == TrashItemKind::CadGroupFile
            && e.manifest.group_display_name == "grp_del"));

    let _ = fs::remove_dir_all(&root);
}

/// T16: Purge single entry and Empty Trash clean `.havex/trash/` without touching other project files.
#[test]
fn t16_purge_entry_and_empty_trash_preserve_project_files() {
    let (root, mut state) = open_synthetic_project("t16");
    let grp_path = root.join(PROJECT_GROUP_DIR).join("keep_me.hvxgrp");

    upsert_layers_into_hvxgrp(
        &grp_path,
        &[
            make_cad_input("L1", 100.0),
            make_cad_input("L2", 105.0),
            make_cad_input("L3", 110.0),
        ],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    state.open_hvxgrp_file(grp_path.clone()).unwrap();

    for name in ["L1", "L2"] {
        let id = state
            .boundaries
            .iter()
            .find(|b| b.name == name)
            .unwrap()
            .id
            .clone();
        state.request_delete_cad_layer(&id);
        state.confirm_delete_modal().unwrap();
    }
    assert_eq!(state.trash_list.entries.len(), 2);

    // Purge one entry via confirmation modal.
    let first_id = state.trash_list.entries[0].manifest.trash_id.clone();
    state.open_purge_trash_modal(&first_id);
    assert!(matches!(
        state.trash_confirm_modal.as_ref().map(|m| &m.action),
        Some(TrashConfirmAction::PurgeEntry { .. })
    ));
    state.confirm_trash_modal().unwrap();
    assert_eq!(state.trash_list.entries.len(), 1);

    // Empty remaining trash via confirmation modal.
    state.open_empty_trash_modal();
    assert!(matches!(
        state.trash_confirm_modal.as_ref().map(|m| &m.action),
        Some(TrashConfirmAction::EmptyTrash { item_count: 1, .. })
    ));
    state.confirm_trash_modal().unwrap();
    assert!(state.trash_list.entries.is_empty());
    assert!(list_trash(&root).unwrap().entries.is_empty());

    // Remaining project files are untouched.
    assert!(grp_path.is_file());
    let remaining: Vec<String> = inspect_hvxgrp_file(&grp_path)
        .unwrap()
        .layers
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(remaining, vec!["L3"]);

    let _ = fs::remove_dir_all(&root);
}

/// T17: Memory-only items and external files outside the project root never enter Trash
/// and external files are never modified or deleted on disk.
#[test]
fn t17_memory_only_and_external_items_never_enter_trash() {
    let (root, mut state) = open_synthetic_project("t17");
    let ext_dir = unique_temp_dir("t17_external");
    let ext_grp = ext_dir.join("external_design.hvxgrp");

    upsert_layers_into_hvxgrp(
        &ext_grp,
        &[make_cad_input("EXT_L1", 100.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    let ext_bytes_before = fs::read(&ext_grp).unwrap();

    // Load external .hvxgrp (outside project root) and add an in-memory CAD layer.
    state.open_hvxgrp_file(ext_grp.clone()).unwrap();
    let mem_raw = make_cad_raw("MEM_ONLY", 90.0);
    let mem_features =
        extract_boundary_features_with_mode(&mem_raw, None, 0.001, BoundaryHoleMode::Independent)
            .unwrap();
    let mem_id = state
        .add_boundary_features("MEM_ONLY", mem_features, None)
        .unwrap();

    // Delete memory-only layer -> unloads immediately without modal or Trash entry.
    state.request_delete_cad_layer(&mem_id);
    assert!(state.delete_confirm_modal.is_none());
    assert!(!state.boundaries.iter().any(|b| b.id == mem_id));
    assert!(list_trash(&root).unwrap().entries.is_empty());

    // Delete external layer -> unloads from Layer Tree without touching external file or Trash.
    let ext_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "EXT_L1")
        .unwrap()
        .id
        .clone();
    state.request_delete_cad_layer(&ext_id);
    assert!(state.delete_confirm_modal.is_none());
    assert!(!state.boundaries.iter().any(|b| b.id == ext_id));

    // External file on disk is byte-identical and Trash is completely empty.
    assert!(ext_grp.is_file());
    assert_eq!(fs::read(&ext_grp).unwrap(), ext_bytes_before);
    assert!(list_trash(&root).unwrap().entries.is_empty());

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&ext_dir);
}
