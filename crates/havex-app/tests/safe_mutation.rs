#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice F2: Safe Mutation (`docs/specs/trash-safe-mutation.md` T10–T13).
//!
//! All tests run exclusively against synthetic temporary directories; `test_data/` is never touched.

use havex_app::state::{
    AppError, AppState, DeleteConfirmModalState, DeleteConfirmTarget, LayerTransferMode,
    SelectedTreeItemKind,
};
use havex_geom::{Polyline3D, RawTriangleMesh, TinMesh, Vec3};
use havex_io::{
    compute_file_fingerprint, inspect_hvxgrp_file, inspect_hvxsfc_file, upsert_layers_into_hvxgrp,
    upsert_surfaces_into_hvxsfc, HvxGrpLayerInput, HvxSfcSurfaceInput, IoError,
    LayerConflictPolicy, ProjectOpenKind, RawImportData, SafeWriteOptions, SurfaceConflictPolicy,
    PROJECT_GROUP_DIR, PROJECT_SURFACE_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_120.0;
const UTM_N: f64 = 9_800_450.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_safe_mutation_{tag}_{pid}_{seq}"));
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
            Vec3::new(UTM_E + 60.0, UTM_N, z),
            Vec3::new(UTM_E + 60.0, UTM_N + 60.0, z),
            Vec3::new(UTM_E, UTM_N + 60.0, z),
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

/// T10 (CAD): External modification to `.hvxgrp` rejects delete and move with
/// `ExternalModificationConflict`, preserves disk file & in-memory Layer Tree,
/// refreshes cold index, and sets clear `last_error` / `status_message`.
#[test]
fn t10_external_modification_blocks_cad_delete_and_move() {
    let (root, mut state) = open_synthetic_project("t10_cad");
    let pit_path = root.join(PROJECT_GROUP_DIR).join("pit.hvxgrp");
    let dst_path = root.join(PROJECT_GROUP_DIR).join("dst.hvxgrp");

    upsert_layers_into_hvxgrp(
        &pit_path,
        &[make_cad_input("L1", 100.0), make_cad_input("L2", 105.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    upsert_layers_into_hvxgrp(
        &dst_path,
        &[make_cad_input("D1", 110.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxgrp_file(pit_path.clone()).unwrap();
    state.open_hvxgrp_file(dst_path.clone()).unwrap();

    let l1_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "L1")
        .unwrap()
        .id
        .clone();

    // Simulate external modification to pit.hvxgrp after Havex loaded it.
    upsert_layers_into_hvxgrp(
        &pit_path,
        &[make_cad_input("EXT_ADDED", 120.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let err = state
        .delete_cad_layer_and_persist(&l1_id)
        .expect_err("external modification must block delete");
    assert!(
        matches!(
            err,
            AppError::Io(IoError::ExternalModificationConflict { .. })
        ),
        "unexpected error: {err:?}"
    );

    // Layer remains in Layer Tree.
    assert!(state.boundaries.iter().any(|b| b.id == l1_id));

    // Disk file was NOT overwritten (still contains L1, L2, EXT_ADDED).
    let disk_idx = inspect_hvxgrp_file(&pit_path).unwrap();
    let disk_names: Vec<&str> = disk_idx.layers.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(disk_names, vec!["L1", "L2", "EXT_ADDED"]);

    // Cold index was refreshed to reflect disk state.
    let l1 = state.boundaries.iter().find(|b| b.id == l1_id).unwrap();
    let cold_names: Vec<&str> = l1
        .hvxgrp_cold_source
        .as_ref()
        .unwrap()
        .index
        .layers
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(cold_names, vec!["L1", "L2", "EXT_ADDED"]);

    // User-facing conflict message set in status_message and last_error.
    assert!(
        state
            .status_message
            .contains("changed outside Havex. Reload the group before modifying."),
        "unexpected status_message: {}",
        state.status_message
    );
    assert_eq!(
        state.last_error.as_deref(),
        Some(state.status_message.as_str())
    );

    // Now modify dst.hvxgrp externally and verify Move into dst is also rejected.
    let l2_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "L2")
        .unwrap()
        .id
        .clone();
    state.hydrate_cad_layer(&l2_id).unwrap();
    upsert_layers_into_hvxgrp(
        &dst_path,
        &[make_cad_input("DST_EXT", 125.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let move_err = state
        .transfer_cad_layer_to_group(&l2_id, "dst", LayerTransferMode::Move)
        .expect_err("external modification on target must block move");
    assert!(
        matches!(
            move_err,
            AppError::Io(IoError::ExternalModificationConflict { .. })
        ),
        "unexpected move error: {move_err:?}"
    );
    let dst_names: Vec<String> = inspect_hvxgrp_file(&dst_path)
        .unwrap()
        .layers
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(dst_names, vec!["D1", "DST_EXT"]);
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == l2_id)
            .unwrap()
            .resolved_file_group(),
        "pit"
    );

    let _ = fs::remove_dir_all(&root);
}

/// T10 (Surface): External modification to `.hvxsfc` rejects rename and delete with
/// `ExternalModificationConflict`, preserving in-memory state and disk contents.
#[test]
fn t10_external_modification_blocks_surface_rename_and_delete() {
    let (root, mut state) = open_synthetic_project("t10_sfc");
    let topo_path = root.join(PROJECT_SURFACE_DIR).join("topo.hvxsfc");

    upsert_surfaces_into_hvxsfc(
        &topo_path,
        &[
            make_surface_input("S1", 200.0),
            make_surface_input("S2", 210.0),
        ],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxsfc_file(topo_path.clone()).unwrap();
    let s1_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "S1")
        .unwrap()
        .id
        .clone();

    // Simulate external modification to topo.hvxsfc.
    upsert_surfaces_into_hvxsfc(
        &topo_path,
        &[make_surface_input("EXT_SURF", 220.0)],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    // Rename must fail with ExternalModificationConflict and keep in-memory name unchanged.
    let rename_err = state
        .rename_surface_layer(&s1_id, "S1_RENAMED")
        .expect_err("external modification must block rename");
    assert!(matches!(
        rename_err,
        AppError::Io(IoError::ExternalModificationConflict { .. })
    ));
    assert_eq!(
        state.surfaces.iter().find(|s| s.id == s1_id).unwrap().name,
        "S1"
    );
    assert!(state
        .status_message
        .contains("changed outside Havex. Reload the group before modifying."));
    assert_eq!(
        state.last_error.as_deref(),
        Some(state.status_message.as_str())
    );

    // Cold index refreshed with EXT_SURF.
    let cold_names: Vec<&str> = state
        .surfaces
        .iter()
        .find(|s| s.id == s1_id)
        .unwrap()
        .hvxsfc_cold_source
        .as_ref()
        .unwrap()
        .index
        .surfaces
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(cold_names, vec!["S1", "S2", "EXT_SURF"]);

    // Delete must also fail with ExternalModificationConflict and keep S1 in memory.
    let del_err = state
        .delete_surface_and_persist(&s1_id)
        .expect_err("external modification must block surface delete");
    assert!(matches!(
        del_err,
        AppError::Io(IoError::ExternalModificationConflict { .. })
    ));
    assert!(state.surfaces.iter().any(|s| s.id == s1_id));

    let disk_names: Vec<String> = inspect_hvxsfc_file(&topo_path)
        .unwrap()
        .surfaces
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(disk_names, vec!["S1", "S2", "EXT_SURF"]);

    let _ = fs::remove_dir_all(&root);
}

/// T11: Disk failure during delete keeps the layer/surface intact in the Layer Tree
/// (disk-before-memory invariant).
#[test]
fn t11_delete_disk_failure_preserves_layer_tree() {
    let (root, mut state) = open_synthetic_project("t11_disk_first");
    let grp_path = root.join(PROJECT_GROUP_DIR).join("corrupt.hvxgrp");
    let sfc_path = root.join(PROJECT_SURFACE_DIR).join("corrupt.hvxsfc");

    upsert_layers_into_hvxgrp(
        &grp_path,
        &[make_cad_input("KEEP_CAD", 50.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    upsert_surfaces_into_hvxsfc(
        &sfc_path,
        &[make_surface_input("KEEP_SFC", 60.0)],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxgrp_file(grp_path.clone()).unwrap();
    state.open_hvxsfc_file(sfc_path.clone()).unwrap();

    let cad_id = state.boundaries[0].id.clone();
    let sfc_id = state.surfaces[0].id.clone();

    // Corrupt both files on disk AND sync fingerprints so the failure comes from container parse/write,
    // not just fingerprint mismatch.
    fs::write(&grp_path, b"NOT_A_VALID_HVXGRP").unwrap();
    fs::write(&sfc_path, b"NOT_A_VALID_HVXSFC").unwrap();
    state.loaded_file_fingerprints.insert(
        grp_path.clone(),
        compute_file_fingerprint(&grp_path).unwrap(),
    );
    state.loaded_file_fingerprints.insert(
        sfc_path.clone(),
        compute_file_fingerprint(&sfc_path).unwrap(),
    );

    assert!(state.delete_cad_layer_and_persist(&cad_id).is_err());
    assert!(
        state.boundaries.iter().any(|b| b.id == cad_id),
        "CAD layer must remain in Layer Tree when disk delete fails"
    );

    assert!(state.delete_surface_and_persist(&sfc_id).is_err());
    assert!(
        state.surfaces.iter().any(|s| s.id == sfc_id),
        "Surface must remain in Layer Tree when disk delete fails"
    );

    let _ = fs::remove_dir_all(&root);
}

/// T12: Batch delete with 1 failing item (external conflict) + 1 valid item completes the valid
/// item and reports a structured partial-failure summary in `status_message` and `last_error`.
#[test]
fn t12_batch_delete_aggregates_errors_and_completes_valid_items() {
    let (root, mut state) = open_synthetic_project("t12_batch");
    let good_path = root.join(PROJECT_GROUP_DIR).join("good.hvxgrp");
    let conflict_path = root.join(PROJECT_GROUP_DIR).join("conflict.hvxgrp");

    upsert_layers_into_hvxgrp(
        &good_path,
        &[
            make_cad_input("GOOD_DEL", 100.0),
            make_cad_input("GOOD_KEEP", 101.0),
        ],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    upsert_layers_into_hvxgrp(
        &conflict_path,
        &[
            make_cad_input("BAD_DEL", 200.0),
            make_cad_input("BAD_KEEP", 201.0),
        ],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxgrp_file(good_path.clone()).unwrap();
    state.open_hvxgrp_file(conflict_path.clone()).unwrap();

    let good_del_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "GOOD_DEL")
        .unwrap()
        .id
        .clone();
    let bad_del_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "BAD_DEL")
        .unwrap()
        .id
        .clone();

    // Externally modify conflict.hvxgrp so BAD_DEL fails while GOOD_DEL succeeds.
    upsert_layers_into_hvxgrp(
        &conflict_path,
        &[make_cad_input("EXT_CONFLICT", 202.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    // Place failing item FIRST to prove batch delete does not bail on the first error.
    state.delete_confirm_modal = Some(DeleteConfirmModalState {
        target: DeleteConfirmTarget::Batch {
            kind: SelectedTreeItemKind::CadLayer,
            disk_items: vec![
                DeleteConfirmTarget::CadLayer {
                    boundary_id: bad_del_id.clone(),
                    layer_name: "BAD_DEL".to_string(),
                    file_path: conflict_path.clone(),
                },
                DeleteConfirmTarget::CadLayer {
                    boundary_id: good_del_id.clone(),
                    layer_name: "GOOD_DEL".to_string(),
                    file_path: good_path.clone(),
                },
            ],
            memory_items: Vec::new(),
        },
    });

    state.confirm_delete_modal().unwrap();

    // Valid item was deleted from both memory and disk.
    assert!(!state.boundaries.iter().any(|b| b.id == good_del_id));
    let good_disk_names: Vec<String> = inspect_hvxgrp_file(&good_path)
        .unwrap()
        .layers
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(good_disk_names, vec!["GOOD_KEEP"]);

    // Conflicting item stayed intact in both memory and disk.
    assert!(state.boundaries.iter().any(|b| b.id == bad_del_id));
    let bad_disk_names: Vec<String> = inspect_hvxgrp_file(&conflict_path)
        .unwrap()
        .layers
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(bad_disk_names, vec!["BAD_DEL", "BAD_KEEP", "EXT_CONFLICT"]);

    // Aggregated summary reported in both status_message and last_error.
    assert!(
        state
            .status_message
            .starts_with("Deleted 1 item(s), 1 failed:"),
        "unexpected status_message: {}",
        state.status_message
    );
    assert!(state.status_message.contains("BAD_DEL"));
    assert_eq!(
        state.last_error.as_deref(),
        Some(state.status_message.as_str())
    );

    let _ = fs::remove_dir_all(&root);
}

/// T13: When Move fails at the source-delete step after target upsert succeeded,
/// rollback deletes the newly inserted entry from target, keeps memory unchanged,
/// syncs target fingerprint with disk, and returns the source-delete error.
#[test]
fn t13_move_rolls_back_target_when_source_delete_fails() {
    // --- Part A: CAD Layer Move Rollback ---
    let (root, mut state) = open_synthetic_project("t13_rollback");
    let src_grp = root.join(PROJECT_GROUP_DIR).join("src.hvxgrp");
    let dst_grp = root.join(PROJECT_GROUP_DIR).join("dst.hvxgrp");

    upsert_layers_into_hvxgrp(
        &src_grp,
        &[
            make_cad_input("L_MOVE", 100.0),
            make_cad_input("L_KEEP", 105.0),
        ],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    upsert_layers_into_hvxgrp(
        &dst_grp,
        &[make_cad_input("DST_ORIG", 110.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxgrp_file(src_grp.clone()).unwrap();
    state.open_hvxgrp_file(dst_grp.clone()).unwrap();

    let l_move_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "L_MOVE")
        .unwrap()
        .id
        .clone();
    state.hydrate_cad_layer(&l_move_id).unwrap();

    // Externally modify src.hvxgrp ONLY; dst.hvxgrp stays clean so target upsert succeeds
    // and source delete fails with ExternalModificationConflict.
    upsert_layers_into_hvxgrp(
        &src_grp,
        &[make_cad_input("EXT_SRC", 115.0)],
        LayerConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let cad_err = state
        .transfer_cad_layer_to_group(&l_move_id, "dst", LayerTransferMode::Move)
        .expect_err("source conflict must fail move and trigger rollback");
    assert!(
        matches!(
            cad_err,
            AppError::Io(IoError::ExternalModificationConflict { .. })
        ),
        "unexpected error: {cad_err:?}"
    );

    // Target was rolled back: L_MOVE is NOT left behind in dst.hvxgrp.
    let dst_names: Vec<String> = inspect_hvxgrp_file(&dst_grp)
        .unwrap()
        .layers
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(dst_names, vec!["DST_ORIG"]);

    // Source still has all its layers intact.
    let src_names: Vec<String> = inspect_hvxgrp_file(&src_grp)
        .unwrap()
        .layers
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(src_names, vec!["L_MOVE", "L_KEEP", "EXT_SRC"]);

    // In-memory Layer Tree unchanged: L_MOVE is still in group "src".
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == l_move_id)
            .unwrap()
            .resolved_file_group(),
        "src"
    );

    // Target fingerprint was synced with rolled-back file on disk.
    let disk_dst_fp = compute_file_fingerprint(&dst_grp).unwrap();
    assert_eq!(
        state.loaded_file_fingerprints.get(&dst_grp),
        Some(&disk_dst_fp)
    );

    // --- Part B: Surface Move Rollback ---
    let src_sfc = root.join(PROJECT_SURFACE_DIR).join("src_s.hvxsfc");
    let dst_sfc = root.join(PROJECT_SURFACE_DIR).join("dst_s.hvxsfc");

    upsert_surfaces_into_hvxsfc(
        &src_sfc,
        &[
            make_surface_input("S_MOVE", 200.0),
            make_surface_input("S_KEEP", 205.0),
        ],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    upsert_surfaces_into_hvxsfc(
        &dst_sfc,
        &[make_surface_input("DST_S_ORIG", 210.0)],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    state.open_hvxsfc_file(src_sfc.clone()).unwrap();
    state.open_hvxsfc_file(dst_sfc.clone()).unwrap();

    let s_move_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "S_MOVE")
        .unwrap()
        .id
        .clone();
    state.hydrate_surface_layer(&s_move_id).unwrap();

    // Externally modify src_s.hvxsfc ONLY.
    upsert_surfaces_into_hvxsfc(
        &src_sfc,
        &[make_surface_input("EXT_S_SRC", 215.0)],
        SurfaceConflictPolicy::AutoRename,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let sfc_err = state
        .transfer_surface_to_group(&s_move_id, "dst_s", LayerTransferMode::Move)
        .expect_err("source conflict must fail surface move and trigger rollback");
    assert!(
        matches!(
            sfc_err,
            AppError::Io(IoError::ExternalModificationConflict { .. })
        ),
        "unexpected surface move error: {sfc_err:?}"
    );

    // Target was rolled back: S_MOVE is NOT left behind in dst_s.hvxsfc.
    let dst_s_names: Vec<String> = inspect_hvxsfc_file(&dst_sfc)
        .unwrap()
        .surfaces
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(dst_s_names, vec!["DST_S_ORIG"]);

    // Source still has all its surfaces intact.
    let src_s_names: Vec<String> = inspect_hvxsfc_file(&src_sfc)
        .unwrap()
        .surfaces
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(src_s_names, vec!["S_MOVE", "S_KEEP", "EXT_S_SRC"]);

    // In-memory Layer Tree unchanged: S_MOVE is still in group "src_s".
    assert_eq!(
        state
            .surfaces
            .iter()
            .find(|s| s.id == s_move_id)
            .unwrap()
            .resolved_group_name(),
        "src_s"
    );

    // Target fingerprint synced with rolled-back file on disk.
    let disk_dst_s_fp = compute_file_fingerprint(&dst_sfc).unwrap();
    assert_eq!(
        state.loaded_file_fingerprints.get(&dst_sfc),
        Some(&disk_dst_s_fp)
    );

    let _ = fs::remove_dir_all(&root);
}
