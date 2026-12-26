#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice P2 (`docs/specs/edit-points.md`):
//! - Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`) + fallback `Z = 0.0` vs Snap `S`/`E`
//! - `Points › Move` & `Points › Move All` (multi-element atomic `EditChangeSet`, bit-exact undo/redo, active layer only)
//! - `Points › Insert` (repeated insert + `Q` switch segment) & `Points › Insert All` (multi-element atomic `EditChangeSet`, bit-exact undo/redo, active layer only)

use havex_app::state::{AppState, DraftingConstraintField, EditTool, SnapQueryMode};
use havex_geom::{Polyline3D, Vec3};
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
    let dir = std::env::temp_dir().join(format!("havex_p2_points_{tag}_{pid}_{seq}"));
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

fn make_coincident_layer_raw(layer_name: &str, base_z: f64) -> RawImportData {
    let mut raw = RawImportData::default();
    let shared_v = Vec3::new(UTM_E + 20.0, UTM_N + 10.0, base_z);
    let shared_seg_end = Vec3::new(UTM_E + 60.0, UTM_N + 10.0, base_z);

    // Polyline 0: open string passing through shared_v -> shared_seg_end
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            shared_v,
            shared_seg_end,
            Vec3::new(UTM_E + 80.0, UTM_N + 25.0, base_z + 2.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_A".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 1: open string sharing `shared_v` (within 5e-5 m < 1e-4 m) and coincident segment `shared_v -> shared_seg_end`
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 20.0, UTM_N - 15.0, base_z),
            Vec3::new(shared_v.x + 3e-5, shared_v.y - 2e-5, shared_v.z),
            shared_seg_end,
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_B".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 2: separate reference string for snap targets (non-coincident)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 100.0, UTM_N + 50.0, base_z + 17.5),
            Vec3::new(UTM_E + 130.0, UTM_N + 50.0, base_z + 17.5),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("SNAP_REF".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("points_p2.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_coincident_layer_raw("LAYER_A", 125.5),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_coincident_layer_raw("LAYER_B", 125.5),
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

fn layer_polylines(state: &AppState, layer_id: &str) -> Vec<Polyline3D> {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines
        .clone()
}

fn layer_poly_ids(state: &AppState, layer_id: &str) -> Vec<u64> {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .entity_ids
        .polyline_ids
        .clone()
}

fn assert_vec3_bit_exact(a: Vec3, b: Vec3) {
    assert_eq!(
        a.x.to_bits(),
        b.x.to_bits(),
        "x mismatch: {} vs {}",
        a.x,
        b.x
    );
    assert_eq!(
        a.y.to_bits(),
        b.y.to_bits(),
        "y mismatch: {} vs {}",
        a.y,
        b.y
    );
    assert_eq!(
        a.z.to_bits(),
        b.z.to_bits(),
        "z mismatch: {} vs {}",
        a.z,
        b.z
    );
}

fn assert_polylines_bit_exact(a: &[Polyline3D], b: &[Polyline3D]) {
    assert_eq!(a.len(), b.len());
    for (pa, pb) in a.iter().zip(b.iter()) {
        assert_eq!(pa.closed, pb.closed);
        assert_eq!(pa.vertices.len(), pb.vertices.len());
        for (&va, &vb) in pa.vertices.iter().zip(pb.vertices.iter()) {
            assert_vec3_bit_exact(va, vb);
        }
    }
}

#[test]
fn p2_drafting_constraints_distance_azimuth_z_and_reset() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("constraints");
    let poly_ids = layer_poly_ids(&state, &layer_a);
    let orig_v1 = layer_polylines(&state, &layer_a)[0].vertices[1];

    state.activate_points_tool(EditTool::PointsMove).unwrap();
    assert_eq!(state.points_move_select_vertex(poly_ids[0], 1).unwrap(), 1);
    assert!(state.is_point_placement_active());

    // 1. Ctrl+F defaults to reference vertex Z (125.500), Enter confirms lock.
    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::ElevationZ);
    assert_eq!(
        state.edit.drafting_constraints.active_input,
        Some(DraftingConstraintField::ElevationZ)
    );
    assert_eq!(state.edit.drafting_constraints.input_buffer, "125.500");
    state.confirm_drafting_constraint_input().unwrap();
    assert_eq!(
        state.edit.drafting_constraints.constraints.lock_z,
        Some(125.5)
    );

    // 2. Ctrl+D locks 2D distance to 10.0 m.
    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::Distance2D);
    state.edit.drafting_constraints.input_buffer = "10.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();
    assert_eq!(
        state.edit.drafting_constraints.constraints.lock_distance_2d,
        Some(10.0)
    );

    // 3. Ctrl+A locks Grid Azimuth to 90° (Due East / +X).
    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::AzimuthDeg);
    state.edit.drafting_constraints.input_buffer = "90".to_string();
    state.confirm_drafting_constraint_input().unwrap();
    assert_eq!(
        state.edit.drafting_constraints.constraints.lock_azimuth_deg,
        Some(90.0)
    );

    let badge = state.edit.drafting_constraints.hud_badge_text().unwrap();
    assert!(badge.contains("D: 10.000 m"));
    assert!(badge.contains("Az: 90.00°"));
    assert!(badge.contains("Z: 125.500 m"));

    // Commit to an arbitrary raw target (even with Z = 0.0); constraints determine exact position.
    let raw_target = Vec3::new(UTM_E + 999.0, UTM_N - 555.0, 0.0);
    assert_eq!(state.points_move_commit_to_point(raw_target).unwrap(), 1);

    let moved_v1 = layer_polylines(&state, &layer_a)[0].vertices[1];
    assert!((moved_v1.x - (orig_v1.x + 10.0)).abs() < 1e-9);
    assert!((moved_v1.y - orig_v1.y).abs() < 1e-9);
    assert!((moved_v1.z - 125.5).abs() < 1e-9);

    // Constraints auto-reset after commit.
    assert!(!state.edit.drafting_constraints.is_any_locked());

    // Toggle-off & Esc cancel behavior.
    assert_eq!(state.points_move_select_vertex(poly_ids[0], 1).unwrap(), 1);
    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::Distance2D);
    state.edit.drafting_constraints.input_buffer = "5.0".to_string();
    state.confirm_drafting_constraint_input().unwrap();
    assert!(state
        .edit
        .drafting_constraints
        .is_field_locked(DraftingConstraintField::Distance2D));
    // Pressing Ctrl+D again releases the lock.
    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::Distance2D);
    assert!(!state
        .edit
        .drafting_constraints
        .is_field_locked(DraftingConstraintField::Distance2D));

    // Esc cancels open constraint input without exiting PointsMove.
    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::ElevationZ);
    assert!(state.handle_edit_escape_shortcut());
    assert_eq!(state.edit.drafting_constraints.active_input, None);
    assert_eq!(state.edit.active_tool, EditTool::PointsMove);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p2_fallback_plane_z0_vs_vertex_snap_and_ctrl_f_override() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("z0_vs_snap");
    let poly_ids = layer_poly_ids(&state, &layer_a);
    let snap_target = layer_polylines(&state, &layer_a)[2].vertices[0];

    // Configure top-down camera centered on UTM_E + 50, UTM_N + 25 looking straight down.
    let vw = 800.0;
    let vh = 600.0;
    state.camera.project_origin = [UTM_E + 50.0, UTM_N + 25.0, 0.0];
    state.camera.target_rtc = [0.0, 0.0, 0.0].into();
    state.camera.distance = 300.0;
    state.set_top_view_north_up();

    // Disable surface snap so empty space clicks fall back to Z = 0.0.
    state.analyse.snap_surface = false;
    state.analyse.snap_vertex = false;
    state.analyse.snap_segment = false;

    state.activate_points_tool(EditTool::PointsMove).unwrap();
    assert_eq!(state.points_move_select_vertex(poly_ids[0], 0).unwrap(), 1);

    // Click empty space (center of viewport) -> falls back to Z = 0.0.
    assert!(state
        .points_tool_click_screen_f64(vw * 0.5, vh * 0.5, vw, vh, SnapQueryMode::Auto)
        .unwrap());
    let moved_empty = layer_polylines(&state, &layer_a)[0].vertices[0];
    assert!(
        moved_empty.z.abs() < 1e-9,
        "empty space click without snap/Ctrl+F must land on Z = 0.0, got {}",
        moved_empty.z
    );

    // Now force Vertex Snap (`S`) onto `snap_target` (Z = 143.0).
    let (sx, sy) = state.project_world_to_screen(snap_target, vw, vh).unwrap();
    assert_eq!(state.points_move_select_vertex(poly_ids[0], 0).unwrap(), 1);
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx),
            f64::from(sy),
            vw,
            vh,
            SnapQueryMode::ForceVertex,
        )
        .unwrap());
    let snapped_v = layer_polylines(&state, &layer_a)[0].vertices[0];
    assert!((snapped_v.x - snap_target.x).abs() < 1e-9);
    assert!((snapped_v.y - snap_target.y).abs() < 1e-9);
    assert!((snapped_v.z - snap_target.z).abs() < 1e-9);

    // Force Vertex Snap (`S`) WITH Ctrl+F lock (Z = 210.25) -> overrides snapped Z.
    assert_eq!(state.points_move_select_vertex(poly_ids[0], 0).unwrap(), 1);
    state.trigger_drafting_constraint_shortcut(DraftingConstraintField::ElevationZ);
    state.edit.drafting_constraints.input_buffer = "210.25".to_string();
    state.confirm_drafting_constraint_input().unwrap();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx),
            f64::from(sy),
            vw,
            vh,
            SnapQueryMode::ForceVertex,
        )
        .unwrap());
    let locked_z_v = layer_polylines(&state, &layer_a)[0].vertices[0];
    assert!((locked_z_v.x - snap_target.x).abs() < 1e-9);
    assert!((locked_z_v.y - snap_target.y).abs() < 1e-9);
    assert!((locked_z_v.z - 210.25).abs() < 1e-9);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p2_move_and_move_all_atomic_changeset_undo_redo_active_layer_only() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("move_all");
    let before_a = layer_polylines(&state, &layer_a);
    let before_b = layer_polylines(&state, &layer_b);
    let poly_ids_a = layer_poly_ids(&state, &layer_a);

    // 1. Points › Move: moves ONLY polyline 0 vertex 1, leaving coincident polyline 1 untouched.
    state.activate_points_tool(EditTool::PointsMove).unwrap();
    assert_eq!(
        state.points_move_select_vertex(poly_ids_a[0], 1).unwrap(),
        1
    );
    let dest_single = Vec3::new(UTM_E + 25.0, UTM_N + 12.0, 126.0);
    assert_eq!(state.points_move_commit_to_point(dest_single).unwrap(), 1);

    let after_single_a = layer_polylines(&state, &layer_a);
    assert_vec3_bit_exact(after_single_a[0].vertices[1], dest_single);
    assert_vec3_bit_exact(after_single_a[1].vertices[1], before_a[1].vertices[1]);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().len(), 1);

    // Undo restores bit-exact state.
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    // 2. Points › Move All: moves BOTH coincident vertices in LAYER_A in ONE EditChangeSet,
    //    and leaves coincident vertices in LAYER_B completely untouched.
    state.activate_points_tool(EditTool::PointsMoveAll).unwrap();
    assert_eq!(
        state.points_move_select_vertex(poly_ids_a[0], 1).unwrap(),
        2
    );
    let dest_all = Vec3::new(UTM_E + 33.25, UTM_N + 18.75, 130.5);
    assert_eq!(state.points_move_commit_to_point(dest_all).unwrap(), 2);

    let after_all_a = layer_polylines(&state, &layer_a);
    assert_vec3_bit_exact(after_all_a[0].vertices[1], dest_all);
    assert_vec3_bit_exact(after_all_a[1].vertices[1], dest_all);
    // LAYER_B must be untouched.
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_b), &before_b);
    // Single EditChangeSet for the multi-element Move All.
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    // Undo / Redo bit-exact roundtrip.
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after_all_a);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p2_insert_repeated_with_q_and_insert_all_atomic_changeset_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("insert_all");
    let before_a = layer_polylines(&state, &layer_a);
    let before_b = layer_polylines(&state, &layer_b);
    let poly_ids_a = layer_poly_ids(&state, &layer_a);

    // 1. Points › Insert: repeated insertion on segment 0 of polyline 0, then Q to switch segment.
    state.activate_points_tool(EditTool::PointsInsert).unwrap();
    let anchor0 = Vec3::new(UTM_E + 10.0, UTM_N + 5.0, 125.5);
    assert_eq!(
        state
            .points_insert_select_segment(poly_ids_a[0], 0, anchor0)
            .unwrap(),
        1
    );

    let p1 = Vec3::new(UTM_E + 8.0, UTM_N + 4.0, 125.5);
    let p2 = Vec3::new(UTM_E + 14.0, UTM_N + 7.0, 125.5);
    assert_eq!(state.points_insert_commit_at_point(p1).unwrap(), 1);
    assert_eq!(state.points_insert_commit_at_point(p2).unwrap(), 1);

    let after_rep = layer_polylines(&state, &layer_a);
    assert_eq!(after_rep[0].vertices.len(), before_a[0].vertices.len() + 2);
    assert_vec3_bit_exact(after_rep[0].vertices[1], p1);
    assert_vec3_bit_exact(after_rep[0].vertices[2], p2);

    // Press Q to switch segment -> clears active insert targets & constraints.
    assert!(state.points_insert_switch_segment());
    assert!(state.edit.points_tool.insert_targets.is_empty());

    // Undo both inserts to return to baseline.
    state.edit_undo().unwrap();
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    // 2. Points › Insert All: click midpoint of coincident segment `shared_v -> shared_seg_end`
    //    shared by polyline 0 (seg 1) and polyline 1 (seg 1) in LAYER_A.
    state
        .activate_points_tool(EditTool::PointsInsertAll)
        .unwrap();
    let shared_mid = Vec3::new(UTM_E + 40.0, UTM_N + 10.0, 125.5);
    assert_eq!(
        state
            .points_insert_select_segment(poly_ids_a[0], 1, shared_mid)
            .unwrap(),
        2
    );

    let new_pt = Vec3::new(UTM_E + 40.0, UTM_N + 13.5, 127.25);
    assert_eq!(state.points_insert_commit_at_point(new_pt).unwrap(), 2);

    let after_insert_all_a = layer_polylines(&state, &layer_a);
    assert_eq!(
        after_insert_all_a[0].vertices.len(),
        before_a[0].vertices.len() + 1
    );
    assert_eq!(
        after_insert_all_a[1].vertices.len(),
        before_a[1].vertices.len() + 1
    );
    assert_vec3_bit_exact(after_insert_all_a[0].vertices[2], new_pt);
    assert_vec3_bit_exact(after_insert_all_a[1].vertices[2], new_pt);
    // LAYER_B must remain untouched.
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_b), &before_b);
    // Exactly 1 EditChangeSet on stack.
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    // Bit-exact Undo & Redo.
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after_insert_all_a);

    let _ = fs::remove_dir_all(&dir);
}
