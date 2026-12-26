#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice S2 (`docs/specs/edit-segments.md`):
//! - `Segments â€º Delete`: closed polygon -> 1 open string; open string middle segment -> 2 open strings
//!   (new `entity_id` from `next_entity_id`, copied style/color/string_id); end segment shortening;
//!   `< 2` vertex rejection; active layer isolation; 1 `EditChangeSet` + bit-exact undo/redo.
//! - `Segments â€º Move`, `Move Centre`, `Move Fixed`: displacement + Global Drafting Constraints
//!   (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`) + live preview + 1 `EditChangeSet` + bit-exact undo/redo.
//! - `Segments â€º Rotate`: 3-step workflow with custom pivot (and `Ctrl+A`) as well as midpoint pivot
//!   (`Enter`) + angle input + live preview + 1 `EditChangeSet` + bit-exact undo/redo.

use havex_app::state::{AppState, DraftingConstraintField, EditTool, SegmentRotatePhase};
use havex_geom::{Polyline3D, Vec3};
use havex_io::{
    upsert_layers_into_hvxgrp, CadEntityStyle, HvxGrpLayerInput, LayerConflictPolicy,
    LineTypePattern, RawImportData, SafeWriteOptions, PROJECT_GROUP_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_250.125;
const UTM_N: f64 = 9_800_750.375;
const BASE_Z: f64 = 125.5;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_s2_segments_{tag}_{pid}_{seq}"));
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

fn styled_layer_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    let custom_style = Some(CadEntityStyle {
        color: Some([0.9, 0.3, 0.2, 1.0]),
        linetype: Some(LineTypePattern::Dashed),
        linetype_name: Some("DASHED".to_string()),
        lineweight_mm: Some(0.35),
        linetype_scale: Some(1.5),
        fill_pattern: None,
        annotation: None,
    });

    // Polyline 0: closed 4-vertex square polygon
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, BASE_Z),
            Vec3::new(UTM_E + 20.0, UTM_N, BASE_Z),
            Vec3::new(UTM_E + 20.0, UTM_N + 20.0, BASE_Z),
            Vec3::new(UTM_E, UTM_N + 20.0, BASE_Z),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("POLY_SQ".to_string()),
    });
    raw.polyline_styles.push(custom_style.clone());

    // Polyline 1: open 4-vertex string (angled trapezoid for Move Fixed & split tests)
    // v0=(0,0) -> v1=(10,10) [45Â° NE] -> v2=(30,10) [East] -> v3=(40,0) [135Â° SE]
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 100.0, UTM_N, BASE_Z),
            Vec3::new(UTM_E + 110.0, UTM_N + 10.0, BASE_Z),
            Vec3::new(UTM_E + 130.0, UTM_N + 10.0, BASE_Z),
            Vec3::new(UTM_E + 140.0, UTM_N, BASE_Z),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_TRAP".to_string()),
    });
    raw.polyline_styles.push(custom_style);

    // Polyline 2: open 3-vertex string (for end-segment shortening & <2 guard)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 200.0, UTM_N, BASE_Z),
            Vec3::new(UTM_E + 220.0, UTM_N, BASE_Z),
            Vec3::new(UTM_E + 240.0, UTM_N + 10.0, BASE_Z),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_3V".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("segments_s2.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: styled_layer_raw("LAYER_A"),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: styled_layer_raw("LAYER_B"),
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

    let layer_a = state
        .boundaries
        .iter()
        .find(|b| b.name == "LAYER_A")
        .unwrap()
        .id
        .clone();
    let layer_b = state
        .boundaries
        .iter()
        .find(|b| b.name == "LAYER_B")
        .unwrap()
        .id
        .clone();

    for id in [&layer_a, &layer_b] {
        if let Some(b) = state.boundaries.iter_mut().find(|b| b.id == *id) {
            b.visible = true;
            b.display_visible = true;
        }
        state.sync_boundary_layer(id).unwrap();
    }

    state.start_edit_session(&layer_a).unwrap();
    (project_dir, state, layer_a, layer_b)
}

fn layer_raw<'a>(state: &'a AppState, layer_id: &str) -> &'a RawImportData {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
}

fn assert_vec3_bit_exact(a: Vec3, b: Vec3) {
    assert_eq!(a.x.to_bits(), b.x.to_bits(), "x: {} vs {}", a.x, b.x);
    assert_eq!(a.y.to_bits(), b.y.to_bits(), "y: {} vs {}", a.y, b.y);
    assert_eq!(a.z.to_bits(), b.z.to_bits(), "z: {} vs {}", a.z, b.z);
}

fn assert_polylines_bit_exact(a: &[Polyline3D], b: &[Polyline3D]) {
    assert_eq!(a.len(), b.len());
    for (pa, pb) in a.iter().zip(b.iter()) {
        assert_eq!(pa.closed, pb.closed);
        assert_eq!(pa.string_id, pb.string_id);
        assert_eq!(pa.vertices.len(), pb.vertices.len());
        for (&va, &vb) in pa.vertices.iter().zip(pb.vertices.iter()) {
            assert_vec3_bit_exact(va, vb);
        }
    }
}

fn assert_vec3_near(a: Vec3, b: Vec3, tol: f64) {
    assert!(
        (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol && (a.z - b.z).abs() <= tol,
        "expected ({}, {}, {}), got ({}, {}, {})",
        b.x,
        b.y,
        b.z,
        a.x,
        a.y,
        a.z
    );
}

#[test]
fn s2_delete_polygon_opens_and_open_string_splits_atomic_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("delete");
    let before_b = layer_raw(&state, &layer_b).strings.polylines.clone();

    state
        .activate_segments_tool(EditTool::SegmentsDelete)
        .unwrap();

    // 1. Delete segment 1 of closed polygon -> opens into 1 open string (4 vertices, closed=false)
    let before_all_0 = layer_raw(&state, &layer_a).strings.polylines.clone();
    let poly_sq_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[0];
    let res_count = state.segments_delete_at(poly_sq_id, 1).unwrap();
    assert_eq!(res_count, 1);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_open = layer_raw(&state, &layer_a).strings.polylines.clone();
    assert!(!after_open[0].closed);
    assert_eq!(after_open[0].vertices.len(), 4);
    assert_vec3_bit_exact(after_open[0].vertices[0], before_all_0[0].vertices[2]);
    assert_vec3_bit_exact(after_open[0].vertices[3], before_all_0[0].vertices[1]);

    // Undo / redo bit-exact
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &layer_raw(&state, &layer_a).strings.polylines,
        &before_all_0,
    );
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &after_open);

    // 2. Delete interior segment 1 of open 4-vertex string -> splits into 2 open strings in 1 EditChangeSet
    let open_trap_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[1];
    let orig_style = layer_raw(&state, &layer_a).polyline_styles[1].clone();
    let next_id_before = layer_raw(&state, &layer_a).entity_ids.next_entity_id;
    let before_split = layer_raw(&state, &layer_a).strings.polylines.clone();

    let split_count = state.segments_delete_at(open_trap_id, 1).unwrap();
    assert_eq!(split_count, 2);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 2);

    let after_split_raw = layer_raw(&state, &layer_a);
    assert_eq!(after_split_raw.strings.polylines.len(), 4);
    assert_eq!(after_split_raw.strings.polylines[1].vertices.len(), 2);
    assert_eq!(after_split_raw.strings.polylines[3].vertices.len(), 2);
    assert_eq!(
        after_split_raw.strings.polylines[3].string_id.as_deref(),
        Some("OPEN_TRAP")
    );
    assert_eq!(after_split_raw.polyline_styles[3], orig_style);
    assert_eq!(after_split_raw.entity_ids.polyline_ids[3], next_id_before);
    assert!(after_split_raw.entity_ids.next_entity_id > next_id_before);
    let after_split = after_split_raw.strings.polylines.clone();

    // Single Undo restores 1 string & removes split entity bit-exact; Redo restores 2 strings
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &layer_raw(&state, &layer_a).strings.polylines,
        &before_split,
    );
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &after_split);

    // 3. Delete end segment of 3-vertex open string -> shortened to 2 vertices; second delete rejected
    let open_3v_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[2];
    assert_eq!(state.segments_delete_at(open_3v_id, 0).unwrap(), 1);
    assert_eq!(
        layer_raw(&state, &layer_a).strings.polylines[2]
            .vertices
            .len(),
        2
    );
    assert!(state.segments_delete_at(open_3v_id, 0).is_err());

    // 4. Active layer isolation: LAYER_B untouched
    assert_polylines_bit_exact(&layer_raw(&state, &layer_b).strings.polylines, &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s2_move_move_centre_move_fixed_with_constraints_and_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("move_variants");
    let before_b = layer_raw(&state, &layer_b).strings.polylines.clone();
    let trap_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[1];
    let orig_trap = layer_raw(&state, &layer_a).strings.polylines[1].clone();

    // 1. Segments â€º Move with Ctrl+D (10 m), Ctrl+A (90Â° East), Ctrl+F (Z = 140.0 m)
    state
        .activate_segments_tool(EditTool::SegmentsMove)
        .unwrap();
    let anchor = Vec3::new(UTM_E + 120.0, UTM_N + 10.0, BASE_Z);
    state.segments_move_select(trap_id, 1, anchor).unwrap();

    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::Distance2D);
    state.edit.drafting_constraints.input_buffer = "10.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();

    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::AzimuthDeg);
    state.edit.drafting_constraints.input_buffer = "90.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();

    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::ElevationZ);
    state.edit.drafting_constraints.input_buffer = "140.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();

    assert!(state
        .segments_move_commit_to_point(Vec3::new(UTM_E + 120.0, UTM_N + 99.0, 0.0))
        .unwrap());
    assert!(!state.edit.drafting_constraints.is_any_locked());

    let after_free = layer_raw(&state, &layer_a).strings.polylines[1].clone();
    assert_vec3_bit_exact(after_free.vertices[0], orig_trap.vertices[0]);
    assert_vec3_near(
        after_free.vertices[1],
        Vec3::new(UTM_E + 120.0, UTM_N + 10.0, 140.0),
        1e-9,
    );
    assert_vec3_near(
        after_free.vertices[2],
        Vec3::new(UTM_E + 140.0, UTM_N + 10.0, 140.0),
        1e-9,
    );
    assert_vec3_bit_exact(after_free.vertices[3], orig_trap.vertices[3]);

    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        std::slice::from_ref(&orig_trap),
    );

    // 2. Segments â€º Move Centre with Ctrl+D = 5.0 m perpendicular (North/+Y) + Ctrl+F = 130.5 m
    state
        .activate_segments_tool(EditTool::SegmentsMoveCentre)
        .unwrap();
    state.segments_move_select(trap_id, 1, anchor).unwrap();

    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::Distance2D);
    state.edit.drafting_constraints.input_buffer = "5.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();

    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::ElevationZ);
    state.edit.drafting_constraints.input_buffer = "130.5".to_string();
    state.confirm_drafting_constraint_input().unwrap();

    // Diagonal cursor to NE: Move Centre must shift exact 5.0 m perpendicular (+Y), preserving E
    assert!(state
        .segments_move_commit_to_point(Vec3::new(UTM_E + 155.0, UTM_N + 18.0, 0.0))
        .unwrap());
    let after_centre = layer_raw(&state, &layer_a).strings.polylines[1].clone();
    assert_vec3_near(
        after_centre.vertices[1],
        Vec3::new(UTM_E + 110.0, UTM_N + 15.0, 130.5),
        1e-9,
    );
    assert_vec3_near(
        after_centre.vertices[2],
        Vec3::new(UTM_E + 130.0, UTM_N + 15.0, 130.5),
        1e-9,
    );

    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        std::slice::from_ref(&orig_trap),
    );

    // 3. Segments â€º Move Fixed with Ctrl+D = 5.0 m (+Y): adjacent 45Â° NE and 135Â° SE bearings preserved!
    // v0=(100,0)->v1=(110,10) extended to y=15 => x=115; v3=(140,0)->v2=(130,10) extended to y=15 => x=125
    state
        .activate_segments_tool(EditTool::SegmentsMoveFixed)
        .unwrap();
    state.segments_move_select(trap_id, 1, anchor).unwrap();

    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::Distance2D);
    state.edit.drafting_constraints.input_buffer = "5.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();

    assert!(state
        .segments_move_commit_to_point(Vec3::new(UTM_E + 120.0, UTM_N + 25.0, BASE_Z))
        .unwrap());
    let after_fixed = layer_raw(&state, &layer_a).strings.polylines[1].clone();
    assert_vec3_near(
        after_fixed.vertices[1],
        Vec3::new(UTM_E + 115.0, UTM_N + 15.0, BASE_Z),
        1e-9,
    );
    assert_vec3_near(
        after_fixed.vertices[2],
        Vec3::new(UTM_E + 125.0, UTM_N + 15.0, BASE_Z),
        1e-9,
    );

    // Undo / redo bit-exact
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        &[orig_trap],
    );
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        &[after_fixed],
    );
    assert_polylines_bit_exact(&layer_raw(&state, &layer_b).strings.polylines, &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s2_rotate_custom_pivot_and_midpoint_enter_with_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("rotate");
    let before_b = layer_raw(&state, &layer_b).strings.polylines.clone();
    let trap_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[1];
    let orig_trap = layer_raw(&state, &layer_a).strings.polylines[1].clone();
    let seg_anchor = Vec3::new(UTM_E + 120.0, UTM_N + 10.0, BASE_Z);

    // 1. Rotate around custom pivot = v1 (110, 10) by 90Â° CW via Ctrl+A azimuth lock (180Â° South)
    // Original segment v1=(110,10) -> v2=(130,10) points East (Az 90Â°).
    // Rotating +90Â° CW puts v2 at (110, -10) (South, Az 180Â°).
    state
        .activate_segments_tool(EditTool::SegmentsRotate)
        .unwrap();
    assert_eq!(
        state.edit.segments_tool.rotate_phase,
        SegmentRotatePhase::PickSegment
    );

    state
        .segments_rotate_select_segment(trap_id, 1, seg_anchor)
        .unwrap();
    assert_eq!(
        state.edit.segments_tool.rotate_phase,
        SegmentRotatePhase::PickPivot
    );

    let custom_pivot = orig_trap.vertices[1];
    state.segments_rotate_set_pivot(custom_pivot).unwrap();
    assert_eq!(
        state.edit.segments_tool.rotate_phase,
        SegmentRotatePhase::RotateDrag
    );

    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::AzimuthDeg);
    state.edit.drafting_constraints.input_buffer = "180.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();

    let angle_deg = state
        .segments_rotate_update_from_point(Vec3::new(UTM_E + 150.0, UTM_N + 50.0, BASE_Z))
        .unwrap();
    assert!(
        (angle_deg - 90.0).abs() <= 1e-9,
        "expected +90Â° CW, got {angle_deg}"
    );

    // Live preview matches expected rotated geometry
    let preview = state.segments_rotate_preview_polyline().unwrap();
    assert_vec3_near(preview.vertices[1], custom_pivot, 1e-9);
    assert_vec3_near(
        preview.vertices[2],
        Vec3::new(UTM_E + 110.0, UTM_N - 10.0, BASE_Z),
        1e-9,
    );

    assert!(state.segments_rotate_commit_current().unwrap());
    let after_custom = layer_raw(&state, &layer_a).strings.polylines[1].clone();
    assert_vec3_near(after_custom.vertices[1], custom_pivot, 1e-9);
    assert_vec3_near(
        after_custom.vertices[2],
        Vec3::new(UTM_E + 110.0, UTM_N - 10.0, BASE_Z),
        1e-9,
    );
    // Z preserved and adjacent vertices untouched
    assert_eq!(after_custom.vertices[2].z.to_bits(), BASE_Z.to_bits());
    assert_vec3_bit_exact(after_custom.vertices[0], orig_trap.vertices[0]);
    assert_vec3_bit_exact(after_custom.vertices[3], orig_trap.vertices[3]);

    // Undo / redo bit-exact
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        std::slice::from_ref(&orig_trap),
    );
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        &[after_custom],
    );
    state.edit_undo().unwrap();

    // 2. Rotate around segment midpoint using `Enter` (`segments_tool_confirm_enter`) + Angle (Â°) input
    state
        .segments_rotate_select_segment(trap_id, 1, seg_anchor)
        .unwrap();
    assert_eq!(
        state.edit.segments_tool.rotate_phase,
        SegmentRotatePhase::PickPivot
    );

    // First Enter in PickPivot sets pivot to exact midpoint (120, 10, BASE_Z)
    assert!(state.segments_tool_confirm_enter().unwrap());
    assert_eq!(
        state.edit.segments_tool.rotate_phase,
        SegmentRotatePhase::RotateDrag
    );
    assert_vec3_near(
        state.edit.segments_tool.rotate_pivot.unwrap(),
        Vec3::new(UTM_E + 120.0, UTM_N + 10.0, BASE_Z),
        1e-9,
    );

    // Set Angle (Â°) = 90.0 CW in tool window and press Enter to commit
    state.edit.segments_tool.rotate_angle_deg = 90.0;
    assert!(state.segments_tool_confirm_enter().unwrap());

    let after_mid = layer_raw(&state, &layer_a).strings.polylines[1].clone();
    // v1=(110,10) rotated +90Â° CW around (120,10) -> (120,20); v2=(130,10) -> (120,0)
    assert_vec3_near(
        after_mid.vertices[1],
        Vec3::new(UTM_E + 120.0, UTM_N + 20.0, BASE_Z),
        1e-9,
    );
    assert_vec3_near(
        after_mid.vertices[2],
        Vec3::new(UTM_E + 120.0, UTM_N, BASE_Z),
        1e-9,
    );

    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        &[orig_trap],
    );
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        &[after_mid],
    );
    assert_polylines_bit_exact(&layer_raw(&state, &layer_b).strings.polylines, &before_b);

    let _ = fs::remove_dir_all(&dir);
}
