#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for moving and copying CAD layers and Surfaces between groups
//! in the Layer Tree (both in-memory and persisted `.hvxgrp` / `.hvxsfc` project containers).

use havex_app::state::{AppState, GroupDomain, LayerTransferMode};
use havex_geom::{Polyline3D, RawTriangleMesh, TinMesh, Vec3};
use havex_io::{
    extract_boundary_features_with_mode, inspect_hvxgrp_file, inspect_hvxsfc_file,
    upsert_layers_into_hvxgrp, upsert_surfaces_into_hvxsfc, BoundaryHoleMode, HvxGrpLayerInput,
    HvxSfcSurfaceInput, LayerConflictPolicy, ProjectOpenKind, RawImportData, SafeWriteOptions,
    SurfaceConflictPolicy, PROJECT_GROUP_DIR, PROJECT_SURFACE_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 422_857.0;
const UTM_N: f64 = 9_693_835.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_layer_transfer_{tag}_{pid}_{seq}"));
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

#[test]
fn cad_layer_copy_and_move_in_memory_groups() {
    let mut state = AppState::new();
    state.create_cad_group("GroupA").unwrap();
    state.create_cad_group("GroupB").unwrap();

    let raw = make_cad_raw("PIT_BND", 100.0);
    let features =
        extract_boundary_features_with_mode(&raw, None, 0.001, BoundaryHoleMode::Independent)
            .unwrap();
    let id_a = state
        .add_boundary_features("PIT_BND", features, None)
        .unwrap();
    if let Some(bnd) = state.boundaries.iter_mut().find(|b| b.id == id_a) {
        bnd.file_group_name = Some("GroupA".to_string());
        bnd.raw_data = Some(raw);
    }

    // Moving to the same group must be rejected.
    let same_err = state.transfer_cad_layer_to_group(&id_a, "GroupA", LayerTransferMode::Move);
    assert!(same_err.is_err());

    // Copy PIT_BND from GroupA -> GroupB via dialog API.
    state
        .open_layer_transfer_dialog(GroupDomain::Cad, LayerTransferMode::Copy, &id_a)
        .unwrap();
    let dlg = state.layer_transfer_dialog.as_mut().unwrap();
    dlg.selected_group = "GroupB".to_string();
    let copied_id = state.confirm_layer_transfer_dialog().unwrap();
    assert_ne!(copied_id, id_a);
    assert_eq!(state.boundaries.len(), 2);
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .resolved_file_group(),
        "GroupA"
    );
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == copied_id)
            .unwrap()
            .resolved_file_group(),
        "GroupB"
    );

    // Move original PIT_BND from GroupA -> GroupB (auto-deduplicates name to PIT_BND_2).
    let moved_id = state
        .transfer_cad_layer_to_group(&id_a, "GroupB", LayerTransferMode::Move)
        .unwrap();
    assert_eq!(moved_id, id_a);
    assert_eq!(state.boundaries.len(), 2);
    let moved = state.boundaries.iter().find(|b| b.id == id_a).unwrap();
    assert_eq!(moved.resolved_file_group(), "GroupB");
    assert_eq!(moved.name, "PIT_BND_2");
}

#[test]
fn cad_layer_copy_and_move_persists_across_hvxgrp_containers() {
    let tmp = unique_temp_dir("hvxgrp_transfer");
    let project_dir = tmp.join("Project");
    fs::create_dir_all(&project_dir).unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    let grp_a_path = project_dir.join(PROJECT_GROUP_DIR).join("GroupA.hvxgrp");
    fs::create_dir_all(grp_a_path.parent().unwrap()).unwrap();
    let safe = SafeWriteOptions::default();
    upsert_layers_into_hvxgrp(
        &grp_a_path,
        &[
            HvxGrpLayerInput {
                name: "CREST".to_string(),
                data: make_cad_raw("CREST", 110.0),
                source_file: None,
                source_sha256: None,
            },
            HvxGrpLayerInput {
                name: "TOE".to_string(),
                data: make_cad_raw("TOE", 100.0),
                source_file: None,
                source_sha256: None,
            },
        ],
        LayerConflictPolicy::AutoRename,
        &safe,
    )
    .unwrap();

    state.open_hvxgrp_file(grp_a_path.clone()).unwrap();
    let crest_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "CREST")
        .unwrap()
        .id
        .clone();
    let toe_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOE")
        .unwrap()
        .id
        .clone();

    // Copy CREST into new group GroupB -> creates GroupB.hvxgrp, keeps CREST in GroupA.hvxgrp.
    let copied_id = state
        .transfer_cad_layer_to_group(&crest_id, "GroupB", LayerTransferMode::Copy)
        .unwrap();
    assert_ne!(copied_id, crest_id);

    let grp_b_path = project_dir.join(PROJECT_GROUP_DIR).join("GroupB.hvxgrp");
    assert!(grp_b_path.is_file());
    let idx_a = inspect_hvxgrp_file(&grp_a_path).unwrap();
    let idx_b = inspect_hvxgrp_file(&grp_b_path).unwrap();
    assert_eq!(idx_a.layers.len(), 2);
    assert_eq!(idx_b.layers.len(), 1);
    assert_eq!(idx_b.layers[0].name, "CREST");

    // Move TOE from GroupA -> GroupB -> removes TOE from GroupA.hvxgrp, adds to GroupB.hvxgrp.
    let moved_id = state
        .transfer_cad_layer_to_group(&toe_id, "GroupB", LayerTransferMode::Move)
        .unwrap();
    assert_eq!(moved_id, toe_id);
    let idx_a_after = inspect_hvxgrp_file(&grp_a_path).unwrap();
    let idx_b_after = inspect_hvxgrp_file(&grp_b_path).unwrap();
    assert_eq!(idx_a_after.layers.len(), 1);
    assert_eq!(idx_a_after.layers[0].name, "CREST");
    assert_eq!(idx_b_after.layers.len(), 2);
    assert!(idx_b_after.layers.iter().any(|l| l.name == "TOE"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn surface_copy_and_move_persists_across_hvxsfc_containers_and_hydrates_cold() {
    let tmp = unique_temp_dir("hvxsfc_transfer");
    let project_dir = tmp.join("Project");
    fs::create_dir_all(&project_dir).unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    let sfc_a_path = project_dir.join(PROJECT_SURFACE_DIR).join("SurfA.hvxsfc");
    fs::create_dir_all(sfc_a_path.parent().unwrap()).unwrap();
    let safe = SafeWriteOptions::default();
    upsert_surfaces_into_hvxsfc(
        &sfc_a_path,
        &[
            HvxSfcSurfaceInput {
                name: "TOPO".to_string(),
                tin: make_flat_tin(120.0),
                solid_color: [0.4, 0.7, 0.5, 1.0],
                audit_recipe: None,
                source_file: None,
                source_sha256: None,
            },
            HvxSfcSurfaceInput {
                name: "DESIGN".to_string(),
                tin: make_flat_tin(105.0),
                solid_color: [0.7, 0.5, 0.3, 1.0],
                audit_recipe: None,
                source_file: None,
                source_sha256: None,
            },
        ],
        SurfaceConflictPolicy::AutoRename,
        &safe,
    )
    .unwrap();

    // Open forced Cold to verify automatic hydration before copy/move.
    state
        .open_hvxsfc_file_with_options(sfc_a_path.clone(), true, None)
        .unwrap();
    let topo_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "TOPO")
        .unwrap()
        .id
        .clone();
    let design_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "DESIGN")
        .unwrap()
        .id
        .clone();
    assert!(state
        .surfaces
        .iter()
        .find(|s| s.id == topo_id)
        .unwrap()
        .is_cold());

    // Copy TOPO -> SurfB
    let copied_id = state
        .transfer_surface_to_group(&topo_id, "SurfB", LayerTransferMode::Copy)
        .unwrap();
    assert_ne!(copied_id, topo_id);

    let sfc_b_path = project_dir.join(PROJECT_SURFACE_DIR).join("SurfB.hvxsfc");
    assert!(sfc_b_path.is_file());
    assert_eq!(inspect_hvxsfc_file(&sfc_a_path).unwrap().surfaces.len(), 2);
    assert_eq!(inspect_hvxsfc_file(&sfc_b_path).unwrap().surfaces.len(), 1);

    // Move DESIGN (still Cold) -> SurfB
    assert!(state
        .surfaces
        .iter()
        .find(|s| s.id == design_id)
        .unwrap()
        .is_cold());
    let moved_id = state
        .transfer_surface_to_group(&design_id, "SurfB", LayerTransferMode::Move)
        .unwrap();
    assert_eq!(moved_id, design_id);

    let idx_a = inspect_hvxsfc_file(&sfc_a_path).unwrap();
    let idx_b = inspect_hvxsfc_file(&sfc_b_path).unwrap();
    assert_eq!(idx_a.surfaces.len(), 1);
    assert_eq!(idx_a.surfaces[0].name, "TOPO");
    assert_eq!(idx_b.surfaces.len(), 2);
    assert!(idx_b.surfaces.iter().any(|s| s.name == "DESIGN"));

    let _ = fs::remove_dir_all(&tmp);
}
