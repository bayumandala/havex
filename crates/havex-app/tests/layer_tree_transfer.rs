#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for moving and copying CAD layers and Surfaces between groups
//! in the Layer Tree (both in-memory and persisted `.hvxgrp` / `.hvxsfc` project containers).

use havex_app::state::{
    AppState, DeleteConfirmTarget, GroupDomain, LayerTransferMode, SelectedTreeItem,
    SelectedTreeItemKind,
};
use havex_domain::{AssetOrigin, ExternalLinkStatus};
use havex_geom::{Polyline3D, RawTriangleMesh, TinMesh, Vec3};
use havex_io::{
    extract_boundary_features_with_mode, inspect_hvxgrp_file, inspect_hvxsfc_file,
    upsert_layers_into_hvxgrp, upsert_surfaces_into_hvxsfc, BoundaryHoleMode, HvxGrpLayerInput,
    HvxSfcSurfaceInput, LayerConflictPolicy, ProjectOpenKind, RawImportData, SafeWriteOptions,
    SurfaceConflictPolicy, PROJECT_GROUP_DIR, PROJECT_SURFACE_DIR,
};
use havex_render::LineKind;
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

#[test]
fn homogeneous_multi_select_ctrl_and_shift_enforces_same_kind_and_domain() {
    let mut state = AppState::new();
    state.create_cad_group("G1").unwrap();
    state.create_cad_group("G2").unwrap();
    state.create_surface_group("SG1").unwrap();
    state.create_surface_group("SG2").unwrap();

    let mut cad_ids = Vec::new();
    for (name, grp) in [("C1", "G1"), ("C2", "G1"), ("C3", "G2")] {
        let raw = make_cad_raw(name, 100.0);
        let feats =
            extract_boundary_features_with_mode(&raw, None, 0.001, BoundaryHoleMode::Independent)
                .unwrap();
        let id = state.add_boundary_features(name, feats, None).unwrap();
        let bnd = state.boundaries.iter_mut().find(|b| b.id == id).unwrap();
        bnd.file_group_name = Some(grp.to_string());
        bnd.raw_data = Some(raw);
        cad_ids.push(id);
    }

    let mut surf_ids = Vec::new();
    for (name, grp) in [("S1", "SG1"), ("S2", "SG1"), ("S3", "SG2")] {
        let id = state
            .add_surface_tin(name, make_flat_tin(110.0), None)
            .unwrap();
        state
            .surfaces
            .iter_mut()
            .find(|s| s.id == id)
            .unwrap()
            .group_name = Some(grp.to_string());
        surf_ids.push(id);
    }

    let c0 = SelectedTreeItem::CadLayer(cad_ids[0].clone());
    let c1 = SelectedTreeItem::CadLayer(cad_ids[1].clone());
    let c2 = SelectedTreeItem::CadLayer(cad_ids[2].clone());
    let g1 = SelectedTreeItem::CadFile("G1".to_string());
    let g2 = SelectedTreeItem::CadFile("G2".to_string());
    let s0 = SelectedTreeItem::Surface(surf_ids[0].clone());
    let sg1 = SelectedTreeItem::SurfaceGroup("SG1".to_string());
    let sg2 = SelectedTreeItem::SurfaceGroup("SG2".to_string());

    // 1. Plain click then Shift+Click selects contiguous same-kind range [C1, C2, C3].
    state.select_tree_item_with_modifiers(c0.clone(), false, false);
    state.select_tree_item_with_modifiers(c2.clone(), false, true);
    assert_eq!(
        state.active_tree_selection(),
        vec![c0.clone(), c1.clone(), c2.clone()]
    );

    // 2. Ctrl+Click toggles C2 off while keeping C1 and C3.
    state.select_tree_item_with_modifiers(c1.clone(), true, false);
    assert_eq!(state.active_tree_selection(), vec![c0.clone(), c2.clone()]);

    // 3. Ctrl+Click across Group <-> Layer MUST NOT mix; resets cleanly to CadFile("G1").
    state.select_tree_item_with_modifiers(g1.clone(), true, false);
    assert_eq!(state.active_tree_selection(), vec![g1.clone()]);

    // 4. Ctrl+Click same-kind CAD Groups selects [G1, G2] together.
    state.select_tree_item_with_modifiers(g2.clone(), true, false);
    assert_eq!(state.active_tree_selection(), vec![g1.clone(), g2.clone()]);

    // 5. Ctrl+Click across CAD <-> Surface domain MUST NOT mix; resets to SurfaceGroup("SG1").
    state.select_tree_item_with_modifiers(sg1.clone(), true, false);
    assert_eq!(state.active_tree_selection(), vec![sg1.clone()]);

    // 6. Shift+Click same-kind Surface Groups selects [SG1, SG2].
    state.select_tree_item_with_modifiers(sg2.clone(), false, true);
    assert_eq!(
        state.active_tree_selection(),
        vec![sg1.clone(), sg2.clone()]
    );

    // 7. Shift+Click across Group <-> Layer resets cleanly to Surface(S1).
    state.select_tree_item_with_modifiers(s0.clone(), false, true);
    assert_eq!(state.active_tree_selection(), vec![s0]);
}

#[test]
fn bulk_copy_and_move_handles_name_conflicts_for_layers_and_groups() {
    let tmp = unique_temp_dir("bulk_transfer");
    let project_dir = tmp.join("Project");
    fs::create_dir_all(&project_dir).unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    let safe = SafeWriteOptions::default();
    let grp_a = project_dir.join(PROJECT_GROUP_DIR).join("GrpA.hvxgrp");
    let grp_b = project_dir.join(PROJECT_GROUP_DIR).join("GrpB.hvxgrp");
    fs::create_dir_all(grp_a.parent().unwrap()).unwrap();
    upsert_layers_into_hvxgrp(
        &grp_a,
        &[HvxGrpLayerInput {
            name: "CREST".to_string(),
            data: make_cad_raw("CREST", 110.0),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::AutoRename,
        &safe,
    )
    .unwrap();
    upsert_layers_into_hvxgrp(
        &grp_b,
        &[HvxGrpLayerInput {
            name: "CREST".to_string(),
            data: make_cad_raw("CREST", 120.0),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::AutoRename,
        &safe,
    )
    .unwrap();
    state.open_hvxgrp_file(grp_a.clone()).unwrap();
    state.open_hvxgrp_file(grp_b.clone()).unwrap();

    let id_a = state
        .boundaries
        .iter()
        .find(|b| b.resolved_file_group() == "GrpA")
        .unwrap()
        .id
        .clone();
    let id_b = state
        .boundaries
        .iter()
        .find(|b| b.resolved_file_group() == "GrpB")
        .unwrap()
        .id
        .clone();

    // Multi-select both colliding CREST layers and bulk Copy into new group GrpC.
    state.select_tree_item_with_modifiers(SelectedTreeItem::CadLayer(id_a.clone()), false, false);
    state.select_tree_item_with_modifiers(SelectedTreeItem::CadLayer(id_b.clone()), true, false);
    state
        .open_transfer_dialog_for_selection(LayerTransferMode::Copy)
        .unwrap();
    let dlg = state.layer_transfer_dialog.as_mut().unwrap();
    dlg.create_new_group = true;
    dlg.new_group_name = "GrpC".to_string();
    let copied = state.confirm_layer_transfer_dialog_batch().unwrap();
    assert_eq!(copied.len(), 2);

    let grp_c = project_dir.join(PROJECT_GROUP_DIR).join("GrpC.hvxgrp");
    let idx_c = inspect_hvxgrp_file(&grp_c).unwrap();
    let mut c_names: Vec<String> = idx_c.layers.iter().map(|l| l.name.clone()).collect();
    c_names.sort();
    assert_eq!(c_names, vec!["CREST".to_string(), "CREST (2)".to_string()]);
    // Source groups untouched after Copy.
    assert_eq!(inspect_hvxgrp_file(&grp_a).unwrap().layers.len(), 1);
    assert_eq!(inspect_hvxgrp_file(&grp_b).unwrap().layers.len(), 1);

    // Bulk Move both source groups GrpA and GrpB into GrpC (auto-renames again + cleans up empty source files).
    state.select_tree_item_with_modifiers(
        SelectedTreeItem::CadFile("GrpA".to_string()),
        false,
        false,
    );
    state.select_tree_item_with_modifiers(
        SelectedTreeItem::CadFile("GrpB".to_string()),
        true,
        false,
    );
    state
        .open_transfer_dialog_for_selection(LayerTransferMode::Move)
        .unwrap();
    let dlg = state.layer_transfer_dialog.as_mut().unwrap();
    dlg.create_new_group = false;
    dlg.selected_group = "GrpC".to_string();
    let moved_ids = state.confirm_layer_transfer_dialog_batch().unwrap();
    assert_eq!(moved_ids.len(), 2);
    assert!(
        !grp_a.exists(),
        "moved empty source GrpA.hvxgrp must be cleaned up"
    );
    assert!(
        !grp_b.exists(),
        "moved empty source GrpB.hvxgrp must be cleaned up"
    );
    assert_eq!(inspect_hvxgrp_file(&grp_c).unwrap().layers.len(), 4);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn bulk_delete_and_transfer_enforce_readonly_external_guards_and_clean_vram() {
    let tmp = unique_temp_dir("bulk_guards_vram");
    let project_dir = tmp.join("Project");
    fs::create_dir_all(&project_dir).unwrap();

    let mut state = AppState::new();
    assert_eq!(
        state.open_project_folder(project_dir.clone()),
        ProjectOpenKind::UninitializedFolder
    );
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);

    let safe = SafeWriteOptions::default();
    let sfc_path = project_dir.join(PROJECT_SURFACE_DIR).join("Mine.hvxsfc");
    fs::create_dir_all(sfc_path.parent().unwrap()).unwrap();
    upsert_surfaces_into_hvxsfc(
        &sfc_path,
        &[
            HvxSfcSurfaceInput {
                name: "S_A".to_string(),
                tin: make_flat_tin(100.0),
                solid_color: [0.4, 0.7, 0.5, 1.0],
                audit_recipe: None,
                source_file: None,
                source_sha256: None,
            },
            HvxSfcSurfaceInput {
                name: "S_B".to_string(),
                tin: make_flat_tin(105.0),
                solid_color: [0.5, 0.6, 0.7, 1.0],
                audit_recipe: None,
                source_file: None,
                source_sha256: None,
            },
        ],
        SurfaceConflictPolicy::AutoRename,
        &safe,
    )
    .unwrap();
    state.open_hvxsfc_file(sfc_path.clone()).unwrap();
    let sa_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "S_A")
        .unwrap()
        .id
        .clone();
    let sb_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "S_B")
        .unwrap()
        .id
        .clone();
    // Make both visible so GPU mesh managers & display_order hold active resources.
    for id in [&sa_id, &sb_id] {
        state
            .surfaces
            .iter_mut()
            .find(|s| s.id == *id)
            .unwrap()
            .visible = true;
        state.sync_surface_layer(id).unwrap();
        assert!(state.mesh_manager.get(id).is_some());
        assert!(state.display_order.contains(id));
    }

    // Add an [External] Read-Only surface in a separate group.
    let ext_id = state
        .add_surface_tin("EXT_RO", make_flat_tin(120.0), None)
        .unwrap();
    {
        let ext_surf = state.surfaces.iter_mut().find(|s| s.id == ext_id).unwrap();
        ext_surf.group_name = Some("ExtGroup".to_string());
        ext_surf.source_origin = Some(AssetOrigin::External {
            abs_path: tmp.join("outside.dxf").display().to_string(),
            rel_path_hint: None,
            writable_unlocked: false,
        });
        ext_surf.source_status = ExternalLinkStatus::Available;
    }

    // 1. Guard: Move and Delete MUST be blocked when selection includes [External] Read-Only.
    state.select_tree_item_with_modifiers(SelectedTreeItem::Surface(sa_id.clone()), false, false);
    state.select_tree_item_with_modifiers(SelectedTreeItem::Surface(ext_id.clone()), true, false);
    assert!(state
        .open_transfer_dialog_for_selection(LayerTransferMode::Move)
        .is_err());
    assert!(state.request_delete_selected_tree_items().is_err());
    assert!(state.delete_confirm_modal.is_none());

    // 2. Guard: Copy FROM [External] Read-Only to a writable group IS allowed (non-destructive),
    //    while transferring INTO an [External] Read-Only group is BLOCKED.
    assert!(state
        .transfer_surfaces_to_group_batch(
            std::slice::from_ref(&sa_id),
            "ExtGroup",
            LayerTransferMode::Copy
        )
        .is_err());
    let copied_ext = state
        .transfer_surfaces_to_group_batch(
            std::slice::from_ref(&ext_id),
            "Mine",
            LayerTransferMode::Copy,
        )
        .unwrap();
    assert_eq!(copied_ext.len(), 1);
    assert!(state.surfaces.iter().any(|s| s.id == ext_id));

    // 3. Bulk Delete of internal surfaces S_A & S_B opens Batch confirmation modal and cleans disk + VRAM + state.
    state.volume.cut_fill_top_id = Some(sa_id.clone());
    state.select_tree_item_with_modifiers(SelectedTreeItem::Surface(sa_id.clone()), false, false);
    state.select_tree_item_with_modifiers(SelectedTreeItem::Surface(sb_id.clone()), true, false);
    state.request_delete_selected_tree_items().unwrap();
    assert!(matches!(
        state.delete_confirm_modal.as_ref().map(|m| &m.target),
        Some(DeleteConfirmTarget::Batch {
            kind: SelectedTreeItemKind::Surface,
            disk_items,
            ..
        }) if disk_items.len() == 2
    ));
    state.confirm_delete_modal().unwrap();

    for id in [&sa_id, &sb_id] {
        assert!(!state.surfaces.iter().any(|s| s.id == *id));
        assert!(state.mesh_manager.get(id).is_none());
        assert!(!state
            .line_manager
            .has_renderable_overlay(id, LineKind::Wireframe));
        assert!(!state.display_order.contains(id));
    }
    assert!(state.volume.cut_fill_top_id.is_none());
    assert!(state.active_tree_selection().is_empty());
    // EXT_RO copy remains inside Mine.hvxsfc while S_A and S_B were removed from disk.
    let idx_after = inspect_hvxsfc_file(&sfc_path).unwrap();
    assert!(!idx_after
        .surfaces
        .iter()
        .any(|s| s.name == "S_A" || s.name == "S_B"));
    assert!(idx_after.surfaces.iter().any(|s| s.name == "EXT_RO"));

    let _ = fs::remove_dir_all(&tmp);
}
