#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice P3 (`docs/specs/edit-points.md`):
//! - Interactive Path Picking tracking mouse motion (open string, closed polygon short & long arc,
//!   backtracking across start, click Start 2x = 1 vertex)
//! - `Points › Edit Z` (`Absolute` & `Relative ΔZ`) + 1 `EditChangeSet` + bit-exact undo/redo
//! - `Points › Update Select Vertices` (`Relative ΔZ`) + 1 `EditChangeSet` + bit-exact undo/redo
//! - `Points › Delete`, `Delete Range`, `Delete By Number` (including blank Start/End)
//! - Minimum Vertex Guard (`< 2` open string, `< 3` closed polygon) rejects with status bar &
//!   Feedback Console message without deleting the element or writing an `EditChangeSet`

use havex_app::state::{
    AppState, EditEntityKind, EditTool, FeedbackLevel, InspectedElementKind, SnapQueryMode,
    ViewportElementRef,
};
use havex_geom::{EditZMode, Polyline3D, Vec3};
use havex_io::{
    upsert_layers_into_hvxgrp, HvxGrpLayerInput, LayerConflictPolicy, RawImportData,
    SafeWriteOptions, PROJECT_GROUP_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_400.25;
const UTM_N: f64 = 9_801_200.75;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_p3_points_{tag}_{pid}_{seq}"));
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

fn make_p3_layer_raw(layer_name: &str, base_z: f64) -> RawImportData {
    let mut raw = RawImportData::default();

    // Polyline 0: Open string with 5 vertices (indices 0..5)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            Vec3::new(UTM_E + 20.0, UTM_N, base_z + 1.0),
            Vec3::new(UTM_E + 40.0, UTM_N, base_z + 2.0),
            Vec3::new(UTM_E + 60.0, UTM_N, base_z + 3.0),
            Vec3::new(UTM_E + 80.0, UTM_N, base_z + 4.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_5".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 1: Closed regular hexagon (6 vertices, radius 30m centered at UTM_E+40, UTM_N+60)
    let cx = UTM_E + 40.0;
    let cy = UTM_N + 60.0;
    let r = 30.0;
    let hex_verts: Vec<Vec3> = (0..6)
        .map(|k| {
            let ang = (k as f64) * std::f64::consts::TAU / 6.0;
            Vec3::new(
                cx + r * ang.cos(),
                cy + r * ang.sin(),
                base_z + (k as f64) * 0.5,
            )
        })
        .collect();
    raw.strings.polylines.push(Polyline3D {
        vertices: hex_verts,
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("HEX_6".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 2: Open string with 2 vertices (already at minimum guard = 2)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N - 30.0, base_z),
            Vec3::new(UTM_E + 25.0, UTM_N - 30.0, base_z),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_MIN_2".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 3: Closed triangle with 3 vertices (already at minimum guard = 3)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 50.0, UTM_N - 30.0, base_z),
            Vec3::new(UTM_E + 70.0, UTM_N - 30.0, base_z),
            Vec3::new(UTM_E + 60.0, UTM_N - 15.0, base_z),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("CLOSED_MIN_3".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("points_p3.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_p3_layer_raw("LAYER_A", 110.0),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_p3_layer_raw("LAYER_B", 110.0),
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

fn select_polylines(state: &mut AppState, layer_id: &str, entity_ids: &[(u64, bool)]) {
    state.element_inspect.selected_elements.clear();
    for &(eid, closed) in entity_ids {
        state
            .element_inspect
            .selected_elements
            .push(ViewportElementRef {
                layer_id: layer_id.to_string(),
                element_id: eid,
                kind: if closed {
                    InspectedElementKind::Polygon
                } else {
                    InspectedElementKind::Line
                },
            });
    }
}

#[test]
fn p3_interactive_path_picking_open_closed_short_long_arc_and_double_click_start() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("path_picking");
    let poly_ids = layer_poly_ids(&state, &layer_a);
    let polys = layer_polylines(&state, &layer_a);
    let open_id = poly_ids[0];
    let hex_id = poly_ids[1];

    // Configure top-down camera centered on hexagon so we can also test screen-space mouse tracking.
    let vw = 800.0;
    let vh = 600.0;
    state.camera.project_origin = [UTM_E + 40.0, UTM_N + 60.0, 0.0];
    state.camera.target_rtc = [0.0, 0.0, 0.0].into();
    state.camera.distance = 220.0;
    state.set_top_view_north_up();

    state
        .activate_points_tool(EditTool::PointsUpdateSelectVertices)
        .unwrap();

    // 1. Open string: Start = 3, hover backward to 1 -> [3, 2, 1], hover forward to 4 -> [3, 4].
    state.points_path_pick_start(open_id, 3).unwrap();
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .resolved_indices(),
        vec![3]
    );
    assert!(state.points_path_update_hover_vertex(1));
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .resolved_indices(),
        vec![3, 2, 1]
    );
    assert!(state.points_path_update_hover_vertex(4));
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .resolved_indices(),
        vec![3, 4]
    );

    // 2. Click Start vertex 2x -> locks single vertex [3].
    let single = state.points_path_pick_end(3).unwrap();
    assert_eq!(single, vec![3]);
    assert!(state
        .edit
        .points_tool
        .path_picker
        .as_ref()
        .unwrap()
        .is_locked());

    // 3. Closed hexagon (6 vertices): trace via screen-space mouse movement around the polygon!
    //    Start at vertex 0, move mouse along 0 -> 1 -> 2 -> 3 -> 4 (LONG ARC without jumping to [0, 5, 4]!).
    let hex_verts = &polys[1].vertices;
    let (s0x, s0y) = state.project_world_to_screen(hex_verts[0], vw, vh).unwrap();
    assert!(state
        .points_tool_click_screen_f64(f64::from(s0x), f64::from(s0y), vw, vh, SnapQueryMode::Auto)
        .unwrap());
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .entity_id,
        hex_id
    );
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .start_vertex,
        0
    );

    for step_v in [1usize, 2, 3, 4] {
        let (sx, sy) = state
            .project_world_to_screen(hex_verts[step_v], vw, vh)
            .unwrap();
        state
            .points_tool_update_hover_screen_f64(f64::from(sx), f64::from(sy), vw, vh)
            .unwrap();
    }
    // At vertex 4 via 0->1->2->3->4, path MUST be the long arc [0, 1, 2, 3, 4] (5 vertices)!
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .resolved_indices(),
        vec![0, 1, 2, 3, 4]
    );

    // Lock End at vertex 4 via screen click.
    let (s4x, s4y) = state.project_world_to_screen(hex_verts[4], vw, vh).unwrap();
    assert!(state
        .points_tool_click_screen_f64(f64::from(s4x), f64::from(s4y), vw, vh, SnapQueryMode::Auto)
        .unwrap());
    let locked_long = state
        .edit
        .points_tool
        .path_picker
        .as_ref()
        .unwrap()
        .resolved_indices();
    assert_eq!(locked_long, vec![0, 1, 2, 3, 4]);

    // 4. Closed hexagon SHORT ARC in backward direction: Start = 0, move 0 -> 5 -> 4 -> [0, 5, 4].
    state.points_path_pick_start(hex_id, 0).unwrap();
    assert!(state.points_path_update_hover_vertex(5));
    assert!(state.points_path_update_hover_vertex(4));
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .resolved_indices(),
        vec![0, 5, 4]
    );
    // Continue backward to 2 -> LONG ARC backward [0, 5, 4, 3, 2]!
    assert!(state.points_path_update_hover_vertex(3));
    assert!(state.points_path_update_hover_vertex(2));
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .resolved_indices(),
        vec![0, 5, 4, 3, 2]
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p3_edit_z_absolute_relative_and_update_select_vertices_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("edit_z");
    let before_a = layer_polylines(&state, &layer_a);
    let before_b = layer_polylines(&state, &layer_b);
    let poly_ids_a = layer_poly_ids(&state, &layer_a);

    // 1. Points › Edit Z (Absolute) on a single vertex (polyline 0, vertex #2) -> 1 EditChangeSet,
    //    only that vertex changes Z (other vertices & LAYER_B remain bit-exact).
    state.activate_points_tool(EditTool::PointsEditZ).unwrap();
    let orig_v = state
        .points_edit_z_select_target(EditEntityKind::Polyline, poly_ids_a[0], 2)
        .unwrap();
    assert!((state.edit.points_tool.edit_z_value - orig_v.z).abs() < 1e-12);
    assert_eq!(
        state
            .points_edit_z_apply(EditZMode::Absolute, 142.75)
            .unwrap(),
        1
    );

    let after_abs = layer_polylines(&state, &layer_a);
    assert!((after_abs[0].vertices[2].z - 142.75).abs() < 1e-12);
    // Sibling vertices on the same polyline, other polylines, and LAYER_B untouched.
    assert_vec3_bit_exact(after_abs[0].vertices[0], before_a[0].vertices[0]);
    assert_vec3_bit_exact(after_abs[0].vertices[1], before_a[0].vertices[1]);
    assert_vec3_bit_exact(after_abs[0].vertices[3], before_a[0].vertices[3]);
    assert_vec3_bit_exact(after_abs[1].vertices[0], before_a[1].vertices[0]);
    assert_vec3_bit_exact(after_abs[2].vertices[0], before_a[2].vertices[0]);
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_b), &before_b);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    // 2. Points › Edit Z (Relative ΔZ = -2.25) on same vertex -> 1 EditChangeSet.
    assert_eq!(
        state
            .points_edit_z_apply(EditZMode::Relative, -2.25)
            .unwrap(),
        1
    );
    let after_rel = layer_polylines(&state, &layer_a);
    assert!((after_rel[0].vertices[2].z - 140.5).abs() < 1e-12);
    assert_vec3_bit_exact(after_rel[0].vertices[1], before_a[0].vertices[1]);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 2);

    // Undo twice -> bit-exact baseline; Redo -> bit-exact after_abs.
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after_abs);
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after_abs);
    state.edit_undo().unwrap();

    // 3. Points › Update Select Vertices (Relative ΔZ only) on closed hexagon long arc [0, 1, 2, 3].
    state
        .activate_points_tool(EditTool::PointsUpdateSelectVertices)
        .unwrap();
    state.points_path_pick_start(poly_ids_a[1], 0).unwrap();
    state.points_path_update_hover_vertex(1);
    state.points_path_update_hover_vertex(2);
    let locked = state.points_path_pick_end(3).unwrap();
    assert_eq!(locked, vec![0, 1, 2, 3]);

    assert_eq!(state.points_update_select_vertices_apply(5.5).unwrap(), 4);
    let after_sel_z = layer_polylines(&state, &layer_a);
    for idx in 0..4 {
        assert!(
            (after_sel_z[1].vertices[idx].z - (before_a[1].vertices[idx].z + 5.5)).abs() < 1e-12
        );
    }
    for idx in 4..6 {
        assert_vec3_bit_exact(after_sel_z[1].vertices[idx], before_a[1].vertices[idx]);
    }
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    // Undo / Redo bit-exact roundtrip.
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after_sel_z);

    // 4. Update Select Vertices on single vertex (click Start 2x).
    state.points_path_pick_start(poly_ids_a[0], 2).unwrap();
    assert_eq!(state.points_path_pick_end(2).unwrap(), vec![2]);
    assert_eq!(state.points_update_select_vertices_apply(-3.0).unwrap(), 1);
    let after_single_z = layer_polylines(&state, &layer_a);
    assert!((after_single_z[0].vertices[2].z - (before_a[0].vertices[2].z - 3.0)).abs() < 1e-12);
    assert_vec3_bit_exact(after_single_z[0].vertices[1], before_a[0].vertices[1]);
    assert_vec3_bit_exact(after_single_z[0].vertices[3], before_a[0].vertices[3]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p3_delete_single_and_delete_range_with_min_vertex_guard() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("delete_and_range");
    let before_a = layer_polylines(&state, &layer_a);
    let poly_ids_a = layer_poly_ids(&state, &layer_a);
    let open5_id = poly_ids_a[0];
    let hex6_id = poly_ids_a[1];
    let open2_id = poly_ids_a[2];
    let closed3_id = poly_ids_a[3];

    // 1. Points › Delete: delete 1 vertex from open5 -> 4 vertices, 1 EditChangeSet.
    state.activate_points_tool(EditTool::PointsDelete).unwrap();
    state.points_delete_vertex(open5_id, 2).unwrap();
    assert_eq!(layer_polylines(&state, &layer_a)[0].vertices.len(), 4);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    // 2. Minimum Vertex Guard on Points › Delete:
    //    - Open string with 2 vertices -> rejected!
    //    - Closed polygon with 3 vertices -> rejected!
    let stack_before_guard = state.edit_stack_for_layer(&layer_a).unwrap().cursor();
    let err_open = state.points_delete_vertex(open2_id, 0).unwrap_err();
    assert!(err_open.to_string().contains("at least 2"));
    assert!(state.status_message.contains("rejected"));
    assert!(state
        .feedback
        .entries()
        .iter()
        .rev()
        .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("at least 2")));
    // Element NOT deleted and NO EditChangeSet written.
    assert_eq!(layer_polylines(&state, &layer_a).len(), before_a.len());
    assert_eq!(layer_polylines(&state, &layer_a)[2].vertices.len(), 2);
    assert_eq!(
        state.edit_stack_for_layer(&layer_a).unwrap().cursor(),
        stack_before_guard
    );

    let err_closed = state.points_delete_vertex(closed3_id, 1).unwrap_err();
    assert!(err_closed.to_string().contains("at least 3"));
    assert_eq!(layer_polylines(&state, &layer_a)[3].vertices.len(), 3);
    assert_eq!(
        state.edit_stack_for_layer(&layer_a).unwrap().cursor(),
        stack_before_guard
    );

    // Undo the single vertex delete to restore baseline.
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    // 3. Points › Delete Range on closed hexagon: delete short arc [0, 5, 4] (3 vertices -> 3 left: OK!).
    state
        .activate_points_tool(EditTool::PointsDeleteRange)
        .unwrap();
    state.points_path_pick_start(hex6_id, 0).unwrap();
    state.points_path_update_hover_vertex(5);
    let deleted_indices = state.points_path_pick_end(4).unwrap();
    assert_eq!(deleted_indices, vec![0, 5, 4]);
    let after_range = layer_polylines(&state, &layer_a);
    assert_eq!(after_range[1].vertices.len(), 3);
    assert_vec3_bit_exact(after_range[1].vertices[0], before_a[1].vertices[1]);
    assert_vec3_bit_exact(after_range[1].vertices[1], before_a[1].vertices[2]);
    assert_vec3_bit_exact(after_range[1].vertices[2], before_a[1].vertices[3]);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    // 4. Minimum Vertex Guard on Delete Range: trying to delete long arc [0, 1, 2, 3, 4] on 6-gon
    //    (after undo) would leave 1 vertex (< 3) -> rejected cleanly!
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    state.points_path_pick_start(hex6_id, 0).unwrap();
    for v in [1usize, 2, 3] {
        state.points_path_update_hover_vertex(v);
    }
    let err_range = state.points_path_pick_end(4).unwrap_err();
    assert!(err_range.to_string().contains("at least 3"));
    assert_eq!(layer_polylines(&state, &layer_a)[1].vertices.len(), 6);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p3_delete_by_number_blank_fields_validation_and_min_vertex_guard() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("delete_by_number");
    let before_a = layer_polylines(&state, &layer_a);
    let poly_ids_a = layer_poly_ids(&state, &layer_a);
    let open5_id = poly_ids_a[0];
    let hex6_id = poly_ids_a[1];

    // Activate Delete By Number with 1 pre-selected polyline -> auto-binds to open5_id.
    select_polylines(&mut state, &layer_a, &[(open5_id, false)]);
    state
        .activate_points_tool(EditTool::PointsDeleteByNumber)
        .unwrap();
    assert_eq!(
        state.edit.points_tool.delete_by_number_entity_id,
        Some(open5_id)
    );

    // 1. Both Start & End blank (= 1..=5) -> would leave 0 vertices (< 2) -> rejected by guard!
    let err_all = state.points_delete_by_number_apply("", "").unwrap_err();
    assert!(err_all.to_string().contains("at least 2"));
    assert_eq!(layer_polylines(&state, &layer_a)[0].vertices.len(), 5);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 0);

    // 2. Invalid range (Start > End) -> rejected cleanly.
    assert!(state.points_delete_by_number_apply("4", "2").is_err());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 0);

    // 3. Blank Start (= 1), End = "2" -> deletes vertices 1..=2 (0-based 0, 1), leaving 3 vertices.
    assert_eq!(state.points_delete_by_number_apply("", "2").unwrap(), 2);
    let after_head = layer_polylines(&state, &layer_a);
    assert_eq!(after_head[0].vertices.len(), 3);
    assert_vec3_bit_exact(after_head[0].vertices[0], before_a[0].vertices[2]);
    assert_vec3_bit_exact(after_head[0].vertices[2], before_a[0].vertices[4]);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    // 4. Start = "3", Blank End (= N = 3) -> deletes last vertex #3, leaving 2 vertices (exact guard limit).
    assert_eq!(state.points_delete_by_number_apply("3", "").unwrap(), 1);
    let after_tail = layer_polylines(&state, &layer_a);
    assert_eq!(after_tail[0].vertices.len(), 2);
    assert_vec3_bit_exact(after_tail[0].vertices[0], before_a[0].vertices[2]);
    assert_vec3_bit_exact(after_tail[0].vertices[1], before_a[0].vertices[3]);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 2);

    // 5. Trying to delete 1 more vertex from 2-vertex open string -> rejected by guard!
    assert!(state.points_delete_by_number_apply("1", "1").is_err());
    assert_eq!(layer_polylines(&state, &layer_a)[0].vertices.len(), 2);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 2);

    // Undo twice restores bit-exact baseline.
    state.edit_undo().unwrap();
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    // 6. Switch element to closed hexagon (6 vertices): delete "4" to blank (= 6) -> deletes 3 vertices, leaves 3.
    assert_eq!(
        state
            .points_delete_by_number_select_entity(hex6_id)
            .unwrap(),
        6
    );
    assert_eq!(state.points_delete_by_number_apply("4", "").unwrap(), 3);
    let after_hex = layer_polylines(&state, &layer_a);
    assert_eq!(after_hex[1].vertices.len(), 3);
    assert_vec3_bit_exact(after_hex[1].vertices[0], before_a[1].vertices[0]);
    assert_vec3_bit_exact(after_hex[1].vertices[2], before_a[1].vertices[2]);

    // Deleting 1 more from 3-vertex closed polygon -> rejected by guard!
    assert!(state.points_delete_by_number_apply("2", "2").is_err());
    assert_eq!(layer_polylines(&state, &layer_a)[1].vertices.len(), 3);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p3_points_only_segment_click_nearest_vertex_and_standalone_points() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("points_seg_fallback");

    // Add 2 standalone Point entities to LAYER_A:
    // - pt_iso: isolated point at (UTM_E + 10, UTM_N + 25, 115.0)
    // - pt_coinc: coincident with OPEN_5 vertex 0 (UTM_E, UTM_N, 110.0)
    let pt_iso_pos = Vec3::new(UTM_E + 10.0, UTM_N + 25.0, 115.0);
    let pt_coinc_pos = Vec3::new(UTM_E, UTM_N, 110.0);
    {
        let raw = state
            .boundaries
            .iter_mut()
            .find(|b| b.id == layer_a)
            .unwrap()
            .raw_data
            .as_mut()
            .unwrap();
        raw.points.points.push(pt_iso_pos);
        raw.points.layers.push("LAYER_A".to_string());
        raw.point_colors.push(None);
        raw.point_markers.push(None);
        raw.points.points.push(pt_coinc_pos);
        raw.points.layers.push("LAYER_A".to_string());
        raw.point_colors.push(None);
        raw.point_markers.push(None);
        raw.ensure_entity_ids();
    }
    let (poly_ids, point_ids) = {
        let raw = state
            .boundaries
            .iter()
            .find(|b| b.id == layer_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap();
        (
            raw.entity_ids.polyline_ids.clone(),
            raw.entity_ids.point_ids.clone(),
        )
    };
    let open5_id = poly_ids[0];
    let pt_iso_id = point_ids[0];
    let pt_coinc_id = point_ids[1];

    // Configure top-down camera zoomed in so segment 0->1 (20 m) spans ~150+ px (> 2*12 px).
    let vw = 800.0;
    let vh = 600.0;
    state.camera.project_origin = [UTM_E + 20.0, UTM_N + 10.0, 110.0];
    state.camera.target_rtc = [0.0, 0.0, 0.0].into();
    state.camera.distance = 80.0;
    state.set_top_view_north_up();

    // Segment 0 of OPEN_5 goes from (UTM_E, UTM_N, 110) to (UTM_E+20, UTM_N, 111).
    // Click at t = 0.70 (14 m from v0, 6 m from v1 -> well outside 12 px of either vertex, closer to v1).
    let seg_pt_near_v1 = Vec3::new(UTM_E + 14.0, UTM_N, 110.7);
    let (sx_v1, sy_v1) = state
        .project_world_to_screen(seg_pt_near_v1, vw, vh)
        .unwrap();
    // Click at t = 0.30 (6 m from v0, 14 m from v1 -> closer to v0).
    let seg_pt_near_v0 = Vec3::new(UTM_E + 6.0, UTM_N, 110.3);
    let (sx_v0, sy_v0) = state
        .project_world_to_screen(seg_pt_near_v0, vw, vh)
        .unwrap();

    // 1. Points › Edit Z: click segment near v1 -> snaps to v1 and edits ONLY v1.
    state.activate_points_tool(EditTool::PointsEditZ).unwrap();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v1),
            f64::from(sy_v1),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    let target = state.edit.points_tool.edit_z_target.unwrap();
    assert_eq!(target.entity_kind, EditEntityKind::Polyline);
    assert_eq!(target.entity_id, open5_id);
    assert_eq!(target.vertex_index, 1);
    assert_eq!(
        state
            .points_edit_z_apply(EditZMode::Absolute, 123.5)
            .unwrap(),
        1
    );
    let polys = layer_polylines(&state, &layer_a);
    assert!((polys[0].vertices[1].z - 123.5).abs() < 1e-12);
    assert!((polys[0].vertices[0].z - 110.0).abs() < 1e-12);
    state.edit_undo().unwrap();

    // 1b. Points › Edit Z: click standalone Point -> edits that Point's Z.
    let (sx_pt, sy_pt) = state.project_world_to_screen(pt_iso_pos, vw, vh).unwrap();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_pt),
            f64::from(sy_pt),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    let pt_target = state.edit.points_tool.edit_z_target.unwrap();
    assert_eq!(pt_target.entity_kind, EditEntityKind::Point);
    assert_eq!(pt_target.entity_id, pt_iso_id);
    assert_eq!(
        state.points_edit_z_apply(EditZMode::Relative, 5.0).unwrap(),
        1
    );
    let updated_pt_z = state
        .boundaries
        .iter()
        .find(|b| b.id == layer_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .points
        .points[0]
        .z;
    assert!((updated_pt_z - 120.0).abs() < 1e-12);
    state.edit_undo().unwrap();

    // 2. Points › Move: click segment near v1 -> snaps to v1 and moves ONLY v1.
    state.activate_points_tool(EditTool::PointsMove).unwrap();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v1),
            f64::from(sy_v1),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    assert_eq!(state.edit.points_tool.move_targets.len(), 1);
    assert_eq!(state.edit.points_tool.move_targets[0].entity_id, open5_id);
    assert_eq!(state.edit.points_tool.move_targets[0].vertex_index, 1);
    let moved_dest = Vec3::new(UTM_E + 22.0, UTM_N + 4.0, 111.0);
    assert_eq!(state.points_move_commit_to_point(moved_dest).unwrap(), 1);
    assert_vec3_bit_exact(layer_polylines(&state, &layer_a)[0].vertices[1], moved_dest);
    state.edit_undo().unwrap();

    // 2b. Points › Move All: click coincident standalone Point -> moves both polyline v0 & pt_coinc in 1 changeset.
    state.activate_points_tool(EditTool::PointsMoveAll).unwrap();
    assert_eq!(
        state
            .points_move_select_target(EditEntityKind::Point, pt_coinc_id, 0)
            .unwrap(),
        2
    );
    let moved_all_dest = Vec3::new(UTM_E - 3.0, UTM_N - 2.0, 112.0);
    assert_eq!(
        state.points_move_commit_to_point(moved_all_dest).unwrap(),
        2
    );
    {
        let raw = state
            .boundaries
            .iter()
            .find(|b| b.id == layer_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap();
        assert_vec3_bit_exact(raw.strings.polylines[0].vertices[0], moved_all_dest);
        assert_vec3_bit_exact(raw.points.points[1], moved_all_dest);
    }
    state.edit_undo().unwrap();

    // 3. Points › Reorder: click segment near v1 -> picks v1 as Start vertex; click segment near v0 -> picks v0.
    state.activate_points_tool(EditTool::PointsReorder).unwrap();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v1),
            f64::from(sy_v1),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    assert_eq!(
        state
            .edit
            .points_tool
            .reorder_state
            .as_ref()
            .unwrap()
            .start_vertex,
        1
    );
    state.points_reorder_reset();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v0),
            f64::from(sy_v0),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    assert_eq!(
        state
            .edit
            .points_tool
            .reorder_state
            .as_ref()
            .unwrap()
            .start_vertex,
        0
    );

    // 4. Points › Delete: clicking a segment deletes its nearest endpoint vertex; clicking a standalone Point deletes it.
    state.activate_points_tool(EditTool::PointsDelete).unwrap();
    let v1_before_delete = layer_polylines(&state, &layer_a)[0].vertices[1];
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v1),
            f64::from(sy_v1),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    {
        let polys = layer_polylines(&state, &layer_a);
        assert_eq!(polys[0].vertices.len(), 4);
        assert!(polys[0]
            .vertices
            .iter()
            .all(|&v| (v.x - v1_before_delete.x).abs() > 1e-6));
    }
    state.edit_undo().unwrap();
    assert_eq!(layer_polylines(&state, &layer_a)[0].vertices.len(), 5);

    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_pt),
            f64::from(sy_pt),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    {
        let raw = state
            .boundaries
            .iter()
            .find(|b| b.id == layer_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap();
        assert_eq!(raw.points.points.len(), 1);
        assert_eq!(raw.entity_ids.point_ids, vec![pt_coinc_id]);
    }
    state.edit_undo().unwrap();
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == layer_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .points
            .points
            .len(),
        2
    );

    // 5. Points › Update Select Vertices & Delete Range: clicking segments picks nearest endpoints as Start/End.
    state
        .activate_points_tool(EditTool::PointsUpdateSelectVertices)
        .unwrap();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v0),
            f64::from(sy_v0),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .start_vertex,
        0
    );
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v1),
            f64::from(sy_v1),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    assert_eq!(
        state
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .unwrap()
            .resolved_indices(),
        vec![0, 1]
    );

    state
        .activate_points_tool(EditTool::PointsDeleteRange)
        .unwrap();
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v0),
            f64::from(sy_v0),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    assert!(state
        .points_tool_click_screen_f64(
            f64::from(sx_v1),
            f64::from(sy_v1),
            vw,
            vh,
            SnapQueryMode::Auto,
        )
        .unwrap());
    assert_eq!(layer_polylines(&state, &layer_a)[0].vertices.len(), 3);
    state.edit_undo().unwrap();
    assert_eq!(layer_polylines(&state, &layer_a)[0].vertices.len(), 5);

    // 6. Elements › Edit Points: edit_points_pick_vertex_at_screen resolves segment clicks to nearest endpoint.
    state.edit.edit_points.active_entity = Some((EditEntityKind::Polyline, open5_id));
    assert_eq!(
        state.edit_points_pick_vertex_at_screen(f64::from(sx_v1), f64::from(sy_v1), vw, vh),
        Some((EditEntityKind::Polyline, open5_id, 1))
    );
    assert_eq!(
        state.edit_points_pick_vertex_at_screen(f64::from(sx_v0), f64::from(sy_v0), vw, vh),
        Some((EditEntityKind::Polyline, open5_id, 0))
    );

    let _ = fs::remove_dir_all(&dir);
}
