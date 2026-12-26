#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice S4 (`docs/specs/edit-segments.md`):
//! - `Segments › Grade` for all 3 units (`%`, `1:n`, `Deg (°)`), single segment (click same
//!   segment 2x) and multi-segment ranges, verifying anchor Z & vertices outside the range
//!   remain bit-exact, active-layer isolation, `Enter` confirmation, and 1 `EditChangeSet` +
//!   bit-exact undo/redo.
//! - `Segments › Uniform Grade` on open string (non-uniform segment lengths) and closed polygon
//!   (including wrap-around across vertex 0), verifying out-of-range vertices stay bit-exact +
//!   1 `EditChangeSet` + bit-exact undo/redo.
//! - Invalid grade input rejection (`0.0` for `1:n`, `|deg| >= 90°` for `Deg`, non-finite)
//!   cleanly emits `FeedbackLevel::Warn` without modifying geometry or undo stack.

use havex_app::state::{AppState, EditTool, FeedbackLevel};
use havex_geom::{GradeUnit, Polyline3D, Vec3};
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

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_s4_segments_{tag}_{pid}_{seq}"));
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

fn s4_layer_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();

    // Polyline 0: Open string with 6 vertices (5 segments) & non-uniform horizontal lengths:
    // seg 0: 10 m, seg 1: 20 m, seg 2: 30 m, seg 3: 40 m, seg 4: 50 m
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, 100.0),         // v0
            Vec3::new(UTM_E + 10.0, UTM_N, 105.0),  // v1
            Vec3::new(UTM_E + 30.0, UTM_N, 130.0),  // v2 (bumpy)
            Vec3::new(UTM_E + 60.0, UTM_N, 112.0),  // v3 (bumpy)
            Vec3::new(UTM_E + 100.0, UTM_N, 123.0), // v4
            Vec3::new(UTM_E + 150.0, UTM_N, 199.0), // v5 (outside middle range)
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_6".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 1: Closed rectangle/pentagon with 5 vertices (5 segments):
    // v0=(0,100,200), v1=(20,100,250), v2=(20,130,210), v3=(0,130,260), v4=(-10,115,230)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N + 100.0, 200.0),        // v0
            Vec3::new(UTM_E + 20.0, UTM_N + 100.0, 250.0), // v1
            Vec3::new(UTM_E + 20.0, UTM_N + 130.0, 210.0), // v2
            Vec3::new(UTM_E, UTM_N + 130.0, 260.0),        // v3
            Vec3::new(UTM_E - 10.0, UTM_N + 115.0, 230.0), // v4
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("CLOSED_5".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("segments_s4.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: s4_layer_raw("LAYER_A"),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: s4_layer_raw("LAYER_B"),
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

fn undo_cursor(state: &AppState, layer_id: &str) -> usize {
    state
        .edit_stack_for_layer(layer_id)
        .map_or(0, |s| s.cursor())
}

fn assert_near(actual: f64, expected: f64, tol: f64) {
    assert!(
        (actual - expected).abs() <= tol,
        "expected {expected:.12}, got {actual:.12} (diff {:.3e} > tol {tol:.3e})",
        (actual - expected).abs()
    );
}

#[test]
fn s4_grade_three_units_single_and_multi_segment_with_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("grade_units");
    let orig_a = layer_raw(&state, &layer_a).strings.polylines.clone();
    let orig_b = layer_raw(&state, &layer_b).strings.polylines.clone();
    let open_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[0];

    state
        .activate_segments_tool(EditTool::SegmentsGrade)
        .unwrap();

    // --- 1. Multi-segment with Percent (+10%): seg 1..=3 => vertices [1, 2, 3, 4] ---
    // v0 and v5 are OUTSIDE the range and must stay bit-exact!
    state.segments_grade_pick_start(open_id, 1).unwrap();
    assert!(state.edit.segments_tool.is_grade_path_tracking());
    assert!(state.segments_grade_update_hover_segment(2));
    assert!(state.segments_grade_update_hover_segment(3));
    let verts = state.segments_grade_pick_end(3).unwrap();
    assert_eq!(verts, vec![1, 2, 3, 4]);
    assert!(!state.edit.segments_tool.is_grade_path_tracking());

    // Confirm via Enter after setting form fields
    state.edit.segments_tool.grade_value = 10.0;
    state.edit.segments_tool.grade_unit = GradeUnit::Percent;
    assert!(state.segments_tool_confirm_enter().unwrap());
    assert_eq!(undo_cursor(&state, &layer_a), 1);

    let after_pct = layer_raw(&state, &layer_a).strings.polylines[0].clone();
    // Anchor v1 stays at 105.0; out-of-range v0 & v5 stay bit-exact
    assert_vec3_bit_exact(after_pct.vertices[0], orig_a[0].vertices[0]);
    assert_vec3_bit_exact(after_pct.vertices[1], orig_a[0].vertices[1]);
    assert_vec3_bit_exact(after_pct.vertices[5], orig_a[0].vertices[5]);
    // seg1=20m (+2m -> 107), seg2=30m (+3m -> 110), seg3=40m (+4m -> 114)
    assert_near(after_pct.vertices[2].z, 107.0, 1e-9);
    assert_near(after_pct.vertices[3].z, 110.0, 1e-9);
    assert_near(after_pct.vertices[4].z, 114.0, 1e-9);

    // Undo -> bit-exact original, Redo -> bit-exact after_pct
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &orig_a);
    state.edit_redo().unwrap();
    assert_vec3_bit_exact(
        layer_raw(&state, &layer_a).strings.polylines[0].vertices[4],
        after_pct.vertices[4],
    );
    // Reset back to original for next unit test
    state.edit_undo().unwrap();

    // --- 2. Single segment (click same segment 2x = 1 segment) with Ratio 1:n (1:-4 => slope -0.25) ---
    // seg 2 connects v2 (Z=130.0) -> v3 (dist_xy = 30.0 m => Z3 = 130.0 - 7.5 = 122.5)
    state.segments_grade_pick_start(open_id, 2).unwrap();
    let single_verts = state.segments_grade_pick_end(2).unwrap();
    assert_eq!(single_verts, vec![2, 3]);
    let modified_verts = state
        .segments_grade_apply(-4.0, GradeUnit::RatioOneToN)
        .unwrap();
    assert_eq!(modified_verts, 2);
    assert_eq!(undo_cursor(&state, &layer_a), 1);

    let after_ratio = layer_raw(&state, &layer_a).strings.polylines[0].clone();
    assert_vec3_bit_exact(after_ratio.vertices[0], orig_a[0].vertices[0]);
    assert_vec3_bit_exact(after_ratio.vertices[1], orig_a[0].vertices[1]);
    assert_vec3_bit_exact(after_ratio.vertices[2], orig_a[0].vertices[2]);
    assert_near(after_ratio.vertices[3].z, 122.5, 1e-9);
    assert_vec3_bit_exact(after_ratio.vertices[4], orig_a[0].vertices[4]);
    assert_vec3_bit_exact(after_ratio.vertices[5], orig_a[0].vertices[5]);

    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &orig_a);

    // --- 3. Multi-segment backward traversal with Degrees (+45° => slope 1.0) ---
    // Start seg 2, move backward to seg 1 => ordered vertices [3, 2, 1]
    // Anchor v3 (Z=112.0), seg2=30m -> v2=142.0, seg1=20m -> v1=162.0; v0, v4, v5 unchanged!
    state.segments_grade_pick_start(open_id, 2).unwrap();
    assert!(state.segments_grade_update_hover_segment(1));
    let bwd_verts = state.segments_grade_pick_end(1).unwrap();
    assert_eq!(bwd_verts, vec![3, 2, 1]);
    state
        .segments_grade_apply(45.0, GradeUnit::Degrees)
        .unwrap();
    assert_eq!(undo_cursor(&state, &layer_a), 1);

    let after_deg = layer_raw(&state, &layer_a).strings.polylines[0].clone();
    assert_vec3_bit_exact(after_deg.vertices[0], orig_a[0].vertices[0]);
    assert_near(after_deg.vertices[1].z, 162.0, 1e-9);
    assert_near(after_deg.vertices[2].z, 142.0, 1e-9);
    assert_vec3_bit_exact(after_deg.vertices[3], orig_a[0].vertices[3]);
    assert_vec3_bit_exact(after_deg.vertices[4], orig_a[0].vertices[4]);
    assert_vec3_bit_exact(after_deg.vertices[5], orig_a[0].vertices[5]);

    // Undo / Redo bit-exact
    let snap_after_deg = layer_raw(&state, &layer_a).strings.polylines.clone();
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &orig_a);
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(
        &layer_raw(&state, &layer_a).strings.polylines,
        &snap_after_deg,
    );

    // Inactive layer B never touched
    assert_polylines_bit_exact(&layer_raw(&state, &layer_b).strings.polylines, &orig_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s4_uniform_grade_open_string_and_closed_polygon_with_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("uniform_grade");
    let orig_a = layer_raw(&state, &layer_a).strings.polylines.clone();
    let orig_b = layer_raw(&state, &layer_b).strings.polylines.clone();
    let open_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[0];
    let closed_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[1];

    state
        .activate_segments_tool(EditTool::SegmentsUniformGrade)
        .unwrap();

    // --- 1. Open string: seg 1..=3 => vertices [1, 2, 3, 4] ---
    // Z_start = v1.z = 105.0, Z_end = v4.z = 123.0 (dZ = +18.0)
    // Segment horizontal lengths: 20, 30, 40 => total = 90.0 m (slope = 0.2)
    // Expected: v2.z = 105 + 20*0.2 = 109.0, v3.z = 105 + 50*0.2 = 115.0
    // Out-of-range v0 & v5 stay bit-exact!
    state.segments_grade_pick_start(open_id, 1).unwrap();
    assert!(state.segments_grade_update_hover_segment(2));
    assert!(state.segments_grade_update_hover_segment(3));
    let open_verts = state.segments_grade_pick_end(3).unwrap();
    assert_eq!(open_verts, vec![1, 2, 3, 4]);
    // Uniform Grade commits immediately on end segment click and clears picker
    assert!(state.edit.segments_tool.grade_path_picker.is_none());
    assert_eq!(undo_cursor(&state, &layer_a), 1);

    let open_after = layer_raw(&state, &layer_a).strings.polylines[0].clone();
    assert_vec3_bit_exact(open_after.vertices[0], orig_a[0].vertices[0]);
    assert_vec3_bit_exact(open_after.vertices[1], orig_a[0].vertices[1]);
    assert_near(open_after.vertices[2].z, 109.0, 1e-9);
    assert_near(open_after.vertices[3].z, 115.0, 1e-9);
    assert_vec3_bit_exact(open_after.vertices[4], orig_a[0].vertices[4]);
    assert_vec3_bit_exact(open_after.vertices[5], orig_a[0].vertices[5]);

    // --- 2. Closed polygon: wrap-around seg 4 -> seg 0 -> seg 1 => vertices [4, 0, 1, 2] ---
    // v4=(-10,115,230), v0=(0,100,200), v1=(20,100,250), v2=(20,130,210)
    // v3 is outside the range and must stay bit-exact (260.0)!
    state.segments_grade_pick_start(closed_id, 4).unwrap();
    assert!(state.segments_grade_update_hover_segment(0));
    assert!(state.segments_grade_update_hover_segment(1));
    let closed_verts = state.segments_grade_pick_end(1).unwrap();
    assert_eq!(closed_verts, vec![4, 0, 1, 2]);
    assert!(state.edit.segments_tool.grade_path_picker.is_none());
    assert_eq!(undo_cursor(&state, &layer_a), 2);

    let d40 = (10.0_f64).hypot(15.0);
    let d01 = 20.0;
    let d12 = 30.0;
    let total = d40 + d01 + d12;
    let z4 = 230.0;
    let z2 = 210.0;
    let expected_z0 = z4 + (d40 / total) * (z2 - z4);
    let expected_z1 = z4 + ((d40 + d01) / total) * (z2 - z4);

    let closed_after = layer_raw(&state, &layer_a).strings.polylines[1].clone();
    assert_vec3_bit_exact(closed_after.vertices[4], orig_a[1].vertices[4]);
    assert_near(closed_after.vertices[0].z, expected_z0, 1e-9);
    assert_near(closed_after.vertices[1].z, expected_z1, 1e-9);
    assert_vec3_bit_exact(closed_after.vertices[2], orig_a[1].vertices[2]);
    assert_vec3_bit_exact(closed_after.vertices[3], orig_a[1].vertices[3]);

    // Undo both -> bit-exact original; Redo both -> bit-exact graded state
    let snap_after_both = layer_raw(&state, &layer_a).strings.polylines.clone();
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[1].clone()],
        &[orig_a[1].clone()],
    );
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &orig_a);
    state.edit_redo().unwrap();
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(
        &layer_raw(&state, &layer_a).strings.polylines,
        &snap_after_both,
    );

    // Inactive layer B never touched
    assert_polylines_bit_exact(&layer_raw(&state, &layer_b).strings.polylines, &orig_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s4_grade_invalid_inputs_rejected_cleanly() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("grade_invalid");
    let orig_a = layer_raw(&state, &layer_a).strings.polylines.clone();
    let open_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[0];

    state
        .activate_segments_tool(EditTool::SegmentsGrade)
        .unwrap();
    state.segments_grade_pick_start(open_id, 0).unwrap();
    state.segments_grade_pick_end(1).unwrap();

    // 1. Ratio 1:n with 0.0 -> rejected with Warn
    let err_zero = state
        .segments_grade_apply(0.0, GradeUnit::RatioOneToN)
        .unwrap_err();
    assert!(err_zero.to_string().contains("0"));
    assert_eq!(undo_cursor(&state, &layer_a), 0);
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &orig_a);
    assert!(state
        .feedback
        .entries()
        .iter()
        .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("Grade rejected")));

    // Picker stays locked so user can correct the invalid input
    assert!(state
        .edit
        .segments_tool
        .grade_path_picker
        .as_ref()
        .is_some_and(|p| p.is_locked()));

    // 2. Degrees >= 90° and <= -90° -> rejected with Warn
    for bad_deg in [90.0, -90.0, 95.5, -120.0] {
        assert!(state
            .segments_grade_apply(bad_deg, GradeUnit::Degrees)
            .is_err());
        assert_eq!(undo_cursor(&state, &layer_a), 0);
        assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &orig_a);
    }

    // 3. Non-finite values -> rejected cleanly
    assert!(state
        .segments_grade_apply(f64::NAN, GradeUnit::Percent)
        .is_err());
    assert!(state
        .segments_grade_apply(f64::INFINITY, GradeUnit::Percent)
        .is_err());
    assert_eq!(undo_cursor(&state, &layer_a), 0);
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &orig_a);

    // 4. After correcting input, applying valid grade succeeds on the still-locked range
    state.segments_grade_apply(5.0, GradeUnit::Percent).unwrap();
    assert_eq!(undo_cursor(&state, &layer_a), 1);
    assert!(state.edit.segments_tool.grade_path_picker.is_none());

    let _ = fs::remove_dir_all(&dir);
}
