#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for cross-layer read-only source elements (Copy, Duplicate, Circular,
//! Parallel, Drape, Project, Offset), repeatable `Copy` (Copy + Move until `Esc`), and
//! in-place `Duplicate` confirmation workflow.

use havex_app::state::{
    verify_raw_import_invariants, AppState, DrapeTargetMode, EditEntityKind, EditTool,
    EditToolPhase, ElementOutputMode, InspectedElementKind, SourceEntityRef, ViewportElementRef,
};
use havex_geom::{OffsetSide, Polyline3D, Vec3};
use havex_io::{
    upsert_layers_into_hvxgrp, HvxGrpLayerInput, LayerConflictPolicy, RawImportData,
    SafeWriteOptions, PROJECT_GROUP_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_250.125;
const UTM_N: f64 = 9_800_750.375;
const EPS: f64 = 1e-6;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_xlayer_{tag}_{pid}_{seq}"));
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

fn make_raw(layer_name: &str, base_z: f64) -> RawImportData {
    let mut raw = RawImportData::default();
    raw.points
        .points
        .push(Vec3::new(UTM_E + 5.0, UTM_N + 5.0, base_z));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(None);

    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            Vec3::new(UTM_E + 20.0, UTM_N, base_z),
            Vec3::new(UTM_E + 20.0, UTM_N + 10.0, base_z),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some(format!("{layer_name}_STR")),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_three_layer_session(tag: &str) -> (PathBuf, AppState, String, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("design.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "EDIT_A".to_string(),
            data: make_raw("EDIT_A", 100.0),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "VIEW_B".to_string(),
            data: make_raw("VIEW_B", 200.0),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "HIDDEN_C".to_string(),
            data: make_raw("HIDDEN_C", 300.0),
            source_file: None,
            source_sha256: None,
        },
    ];
    upsert_layers_into_hvxgrp(
        &hvxgrp_path,
        &inputs,
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let mut state = AppState::new();
    state.open_project_folder(project_dir.clone());
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);
    state.dispatch_save_project(project_dir.clone());
    poll_until_idle(&mut state);

    state.open_project_folder(project_dir.clone());
    poll_until_idle(&mut state);

    let id_a = state
        .boundaries
        .iter()
        .find(|b| b.name == "EDIT_A")
        .unwrap()
        .id
        .clone();
    let id_b = state
        .boundaries
        .iter()
        .find(|b| b.name == "VIEW_B")
        .unwrap()
        .id
        .clone();
    let id_c = state
        .boundaries
        .iter()
        .find(|b| b.name == "HIDDEN_C")
        .unwrap()
        .id
        .clone();

    for id in [&id_a, &id_b, &id_c] {
        if let Some(b) = state.boundaries.iter_mut().find(|b| b.id == *id) {
            b.visible = true;
            b.display_visible = true;
        }
        state.sync_boundary_layer(id).unwrap();
    }

    // Hide layer C while keeping its raw_data loaded to verify visibility guard.
    if let Some(b) = state.boundaries.iter_mut().find(|b| b.id == id_c) {
        b.visible = false;
        b.display_visible = false;
    }

    state.start_edit_session(&id_a).unwrap();
    (project_dir, state, id_a, id_b, id_c)
}

fn raw_for<'a>(state: &'a AppState, layer_id: &str) -> &'a RawImportData {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .and_then(|b| b.raw_data.as_ref())
        .unwrap()
}

#[test]
fn copy_move_is_repeatable_until_esc_and_accepts_visible_non_edit_layer() {
    let (dir, mut state, id_a, id_b, id_c) = setup_three_layer_session("copy_repeat");
    let b_poly_id = raw_for(&state, &id_b).entity_ids.polyline_ids[0];
    let c_poly_id = raw_for(&state, &id_c).entity_ids.polyline_ids[0];
    let b_before = raw_for(&state, &id_b).clone();

    // Select visible VIEW_B element + hidden HIDDEN_C element (hidden must be ignored).
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: id_b.clone(),
            kind: InspectedElementKind::Line,
            element_id: b_poly_id,
        },
        ViewportElementRef {
            layer_id: id_c.clone(),
            kind: InspectedElementKind::Line,
            element_id: c_poly_id,
        },
    ];

    state.edit.tool_params.copy_count = 1;
    state.activate_edit_tool(EditTool::Copy).unwrap();
    assert_eq!(state.edit.tool_workflow.phase, EditToolPhase::PickPoints);

    // Pick base point (1/2)
    let base = Vec3::new(UTM_E, UTM_N, 200.0);
    let committed = state.edit_tool_handle_picked_point(base).unwrap();
    assert!(!committed);
    assert_eq!(state.edit.active_tool, EditTool::Copy);

    // Click destination 1 -> creates copy 1 in EDIT_A, stays active in Copy with base kept!
    let dest1 = Vec3::new(UTM_E + 10.0, UTM_N + 5.0, 200.0);
    assert!(state.edit_tool_handle_picked_point(dest1).unwrap());
    assert_eq!(state.edit.active_tool, EditTool::Copy);
    assert_eq!(state.edit.tool_workflow.picked_points.len(), 1);
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 2);

    // Click destination 2 -> creates copy 2 in EDIT_A, still active until Esc!
    let dest2 = Vec3::new(UTM_E + 30.0, UTM_N - 5.0, 205.0);
    assert!(state.edit_tool_handle_picked_point(dest2).unwrap());
    assert_eq!(state.edit.active_tool, EditTool::Copy);
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 3);

    // Verify coordinates of copy 2 and that VIEW_B is 100% untouched.
    let copy2 = &raw_for(&state, &id_a).strings.polylines[2];
    assert!((copy2.vertices[0].x - (UTM_E + 30.0)).abs() <= EPS);
    assert!((copy2.vertices[0].y - (UTM_N - 5.0)).abs() <= EPS);
    assert!((copy2.vertices[0].z - 205.0).abs() <= EPS);
    assert_eq!(copy2.layer, "EDIT_A");
    assert_eq!(
        raw_for(&state, &id_b).strings.polylines.len(),
        b_before.strings.polylines.len()
    );
    assert_eq!(
        raw_for(&state, &id_b).strings.polylines[0].vertices,
        b_before.strings.polylines[0].vertices
    );

    // Esc exits Copy cleanly.
    state.cancel_active_edit_tool();
    assert_eq!(state.edit.active_tool, EditTool::None);

    // Undo reverts copy 2, then copy 1.
    state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 2);
    state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 1);
    verify_raw_import_invariants(raw_for(&state, &id_a)).unwrap();

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn duplicate_requires_selection_then_confirmation_and_selects_new_elements() {
    let (dir, mut state, id_a, id_b, _id_c) = setup_three_layer_session("duplicate_confirm");
    let b_pt_id = raw_for(&state, &id_b).entity_ids.point_ids[0];
    let b_poly_id = raw_for(&state, &id_b).entity_ids.polyline_ids[0];
    let b_before = raw_for(&state, &id_b).clone();

    // 1. Activate Duplicate with NO selection -> prompts user to select elements first.
    state.element_inspect.selected_elements.clear();
    state.activate_edit_tool(EditTool::CopyDuplicate).unwrap();
    assert_eq!(
        state.edit.tool_workflow.phase,
        EditToolPhase::SelectElements
    );
    assert_eq!(state.edit.tool_workflow.duplicate_confirm_count, 0);

    // 2. Select 2 elements from VIEW_B and press Enter -> moves to confirmation state (NOT yet duplicated!).
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: id_b.clone(),
            kind: InspectedElementKind::Point,
            element_id: b_pt_id,
        },
        ViewportElementRef {
            layer_id: id_b.clone(),
            kind: InspectedElementKind::Line,
            element_id: b_poly_id,
        },
    ];
    state.edit_tool_confirm_selection().unwrap();
    assert_eq!(state.edit.tool_workflow.phase, EditToolPhase::PickPoints);
    assert_eq!(state.edit.tool_workflow.duplicate_confirm_count, 2);
    // Nothing written yet before confirmation!
    assert_eq!(raw_for(&state, &id_a).points.points.len(), 1);
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 1);

    // 3. Confirm duplication (Enter / Confirm button) -> duplicates in-place into EDIT_A.
    state.edit_tool_confirm_selection().unwrap();
    assert_eq!(state.edit.active_tool, EditTool::None);
    assert_eq!(raw_for(&state, &id_a).points.points.len(), 2);
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 2);
    assert!((raw_for(&state, &id_a).points.points[1].z - 200.0).abs() <= EPS);
    assert_eq!(
        raw_for(&state, &id_a).strings.polylines[1].vertices,
        b_before.strings.polylines[0].vertices
    );
    // Selection automatically moves to the 2 newly created elements in EDIT_A.
    assert_eq!(state.element_inspect.selected_elements.len(), 2);
    assert!(state
        .element_inspect
        .selected_elements
        .iter()
        .all(|el| el.layer_id == id_a));
    // VIEW_B untouched.
    assert_eq!(
        raw_for(&state, &id_b).points.points.len(),
        b_before.points.points.len()
    );
    assert_eq!(
        raw_for(&state, &id_b).strings.polylines.len(),
        b_before.strings.polylines.len()
    );
    verify_raw_import_invariants(raw_for(&state, &id_a)).unwrap();

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cross_layer_drape_project_offset_and_copy_variants_preserve_readonly_source() {
    let (dir, mut state, id_a, id_b, _id_c) = setup_three_layer_session("xlayer_ops");
    let b_poly_id = raw_for(&state, &id_b).entity_ids.polyline_ids[0];
    let b_before = raw_for(&state, &id_b).clone();

    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: id_b.clone(),
        kind: InspectedElementKind::Line,
        element_id: b_poly_id,
    }];

    // 1. Copy Circular from VIEW_B -> writes into EDIT_A.
    let circ_ids = state
        .edit_copy_circular_selected(Vec3::new(UTM_E, UTM_N, 200.0), 3, 180.0, true)
        .unwrap();
    assert_eq!(circ_ids.len(), 2);
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 3);

    // 2. Copy Parallel from VIEW_B -> writes into EDIT_A.
    let par_ids = state
        .edit_copy_parallel_selected(
            Vec3::new(UTM_E, UTM_N, 200.0),
            Vec3::new(UTM_E, UTM_N + 10.0, 200.0),
            5.0,
            2,
        )
        .unwrap();
    assert_eq!(par_ids.len(), 2);
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 5);

    // 3. Drape (To Elevation) from VIEW_B even with EditExisting -> MUST create new in EDIT_A!
    state.edit.tool_params.drape_target_mode = DrapeTargetMode::Elevation;
    state.edit.tool_params.drape_output_mode = ElementOutputMode::EditExisting;
    let draped = state.edit_drape_to_elevation_selected(150.0).unwrap();
    assert_eq!(draped, 1);
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 6);
    assert!((raw_for(&state, &id_a).strings.polylines[5].vertices[0].z - 150.0).abs() <= EPS);

    // 4. Project To RL (interactive single-entity pick from VIEW_B) even with EditExisting -> creates new in EDIT_A!
    state.edit.tool_params.project_output_mode = ElementOutputMode::EditExisting;
    state.edit.tool_params.project_rl = 180.0;
    state.edit.tool_params.project_angle_deg = 90.0;
    state.activate_edit_tool(EditTool::ProjectToRl).unwrap();
    state.edit_tool_confirm_project_dialog(false).unwrap();
    state.edit.tool_workflow.project_target_entity = Some(SourceEntityRef {
        layer_id: id_b.clone(),
        kind: EditEntityKind::Polyline,
        entity_id: b_poly_id,
    });
    let _ = state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E + 5.0, UTM_N + 25.0, 180.0))
        .unwrap();
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 7);
    assert!((raw_for(&state, &id_a).strings.polylines[6].vertices[0].z - 180.0).abs() <= EPS);
    state.cancel_active_edit_tool();

    // 5. Offset (interactive single-entity pick from VIEW_B) even with EditExisting -> creates new in EDIT_A!
    state.edit.tool_params.offset_output_mode = ElementOutputMode::EditExisting;
    state.edit.tool_params.offset_distance = 4.0;
    state.edit.tool_params.offset_delta_z = -2.0;
    state.activate_edit_tool(EditTool::Offset).unwrap();
    state.edit_tool_confirm_offset_dialog().unwrap();
    state.edit.tool_workflow.offset_target_polyline = Some((id_b.clone(), b_poly_id));
    let _ = state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E + 5.0, UTM_N + 25.0, 200.0))
        .unwrap();
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 8);
    assert!((raw_for(&state, &id_a).strings.polylines[7].vertices[0].z - 198.0).abs() <= EPS);
    state.cancel_active_edit_tool();

    // 6. Offset single from layer helper directly with EditExisting on VIEW_B -> still creates new in EDIT_A!
    state
        .edit_offset_single_polyline_from_layer(
            &id_b,
            b_poly_id,
            3.0,
            OffsetSide::Left,
            0.0,
            ElementOutputMode::EditExisting,
        )
        .unwrap();
    assert_eq!(raw_for(&state, &id_a).strings.polylines.len(), 9);

    // VIEW_B MUST remain 100% read-only / unmodified!
    assert_eq!(
        raw_for(&state, &id_b).strings.polylines.len(),
        b_before.strings.polylines.len()
    );
    assert_eq!(
        raw_for(&state, &id_b).strings.polylines[0].vertices,
        b_before.strings.polylines[0].vertices
    );
    verify_raw_import_invariants(raw_for(&state, &id_a)).unwrap();

    let _ = fs::remove_dir_all(&dir);
}
