#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice P4 (`docs/specs/edit-points.md`):
//! - `Points › Reverse` (selected elements & click-to-reverse when selection empty) + 1 `EditChangeSet` + undo/redo
//! - `Points › Reorder` (closed polygon & open string wrap-around forward/backward + hover direction preview
//!   + rejection when vertex count `<= 2`) + 1 `EditChangeSet` + undo/redo
//! - `Points › Filter` (`Filter Vertices` all 7 methods: `3D Slope`, `2D Horizontal`, `From Segment`,
//!   `From Line`, `X`, `Y`, `Z`), live preview count == actual removed count, open-string endpoints preserved,
//!   and Minimum Vertex Guard (`< 2` open / `< 3` closed)

use havex_app::state::{
    AppState, EditTool, FeedbackLevel, InspectedElementKind, SnapQueryMode, ViewportElementRef,
};
use havex_geom::{Polyline3D, Vec3, VertexFilterMethod};
use havex_io::{
    upsert_layers_into_hvxgrp, HvxGrpLayerInput, LayerConflictPolicy, RawImportData,
    SafeWriteOptions, PROJECT_GROUP_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_800.5;
const UTM_N: f64 = 9_802_100.25;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_p4_points_{tag}_{pid}_{seq}"));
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

fn make_p4_layer_raw(layer_name: &str, base_z: f64) -> RawImportData {
    let mut raw = RawImportData::default();

    // Polyline 0: Open string with 5 distinct vertices (indices 0..5)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            Vec3::new(UTM_E + 20.0, UTM_N + 5.0, base_z + 1.0),
            Vec3::new(UTM_E + 40.0, UTM_N, base_z + 2.0),
            Vec3::new(UTM_E + 60.0, UTM_N + 5.0, base_z + 3.0),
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

    // Polyline 2: Open string with only 2 vertices (must be rejected by Reorder `<= 2`)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N - 30.0, base_z),
            Vec3::new(UTM_E + 25.0, UTM_N - 30.0, base_z + 1.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_2".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 3: Open string designed to exercise all 7 VertexFilterMethod criteria at UTM scale.
    // - v0 -> v1: tiny 3D/2D/X/Y/Z step (0.05, 0.04, 0.03)
    // - v2: nearly collinear interior point on v0..v5 line (offset 0.02 in Y, Z = base_z)
    // - v3: significant corner (offset +12 in Y, +5 in Z)
    // - v4: small Z change from v3 (ΔZ = 0.05) with large XY step
    // - v5: far endpoint (must always be preserved!)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N - 80.0, base_z),
            Vec3::new(UTM_E + 0.05, UTM_N - 79.96, base_z + 0.03),
            Vec3::new(UTM_E + 25.0, UTM_N - 79.98, base_z),
            Vec3::new(UTM_E + 50.0, UTM_N - 68.0, base_z + 5.0),
            Vec3::new(UTM_E + 75.0, UTM_N - 67.97, base_z + 5.05),
            Vec3::new(UTM_E + 100.0, UTM_N - 80.0, base_z),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("FILTER_OPEN_6".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 4: Closed square (4 vertices, side 10 m) for closed-polygon filter & Minimum Vertex Guard
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 120.0, UTM_N, base_z),
            Vec3::new(UTM_E + 130.0, UTM_N, base_z),
            Vec3::new(UTM_E + 130.0, UTM_N + 10.0, base_z),
            Vec3::new(UTM_E + 120.0, UTM_N + 10.0, base_z),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("SQUARE_4".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("points_p4.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_p4_layer_raw("LAYER_A", 120.0),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_p4_layer_raw("LAYER_B", 120.0),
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

fn active_undo_cursor(state: &AppState, layer_id: &str) -> usize {
    state
        .edit_stack_for_layer(layer_id)
        .map(|s| s.cursor())
        .unwrap_or(0)
}

#[test]
fn p4_reverse_selected_and_click_with_atomic_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("reverse");
    let before_a = layer_polylines(&state, &layer_a);
    let before_b = layer_polylines(&state, &layer_b);
    let ids_a = layer_poly_ids(&state, &layer_a);

    // 1. Reverse with 2 polylines pre-selected -> immediate execution in 1 EditChangeSet.
    select_polylines(&mut state, &layer_a, &[(ids_a[0], false), (ids_a[1], true)]);
    let undo_before = active_undo_cursor(&state, &layer_a);
    state.activate_points_tool(EditTool::PointsReverse).unwrap();
    assert_eq!(active_undo_cursor(&state, &layer_a), undo_before + 1);
    assert_eq!(state.edit.active_tool, EditTool::None);

    let after_a = layer_polylines(&state, &layer_a);
    let mut expected_open = before_a[0].vertices.clone();
    expected_open.reverse();
    let mut expected_hex = before_a[1].vertices.clone();
    expected_hex.reverse();
    for (&got, &exp) in after_a[0].vertices.iter().zip(expected_open.iter()) {
        assert_vec3_bit_exact(got, exp);
    }
    for (&got, &exp) in after_a[1].vertices.iter().zip(expected_hex.iter()) {
        assert_vec3_bit_exact(got, exp);
    }
    // Non-active layer LAYER_B must remain completely untouched.
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_b), &before_b);
    // Confirmation logged in Feedback Console.
    assert!(state
        .feedback
        .entries()
        .iter()
        .any(|e| e.message.contains("Points › Reverse") && e.message.contains("2 element(s)")));

    // Undo / Redo bit-exact
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after_a);
    state.edit_undo().unwrap();

    // 2. Empty selection -> activates click-to-reverse mode, clicking a polyline reverses it in 1 EditChangeSet.
    state.element_inspect.selected_elements.clear();
    let vw = 800.0;
    let vh = 600.0;
    state.camera.project_origin = [UTM_E + 40.0, UTM_N, 0.0];
    state.camera.target_rtc = [0.0, 0.0, 0.0].into();
    state.camera.distance = 220.0;
    state.set_top_view_north_up();

    state.activate_points_tool(EditTool::PointsReverse).unwrap();
    assert_eq!(state.edit.active_tool, EditTool::PointsReverse);

    let v0 = before_a[0].vertices[0];
    let (sx, sy) = state.project_world_to_screen(v0, vw, vh).unwrap();
    let undo_before_click = active_undo_cursor(&state, &layer_a);
    assert!(state
        .points_tool_click_screen_f64(f64::from(sx), f64::from(sy), vw, vh, SnapQueryMode::Auto)
        .unwrap());
    assert_eq!(active_undo_cursor(&state, &layer_a), undo_before_click + 1);

    let after_click = layer_polylines(&state, &layer_a);
    for (&got, &exp) in after_click[0].vertices.iter().zip(expected_open.iter()) {
        assert_vec3_bit_exact(got, exp);
    }

    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p4_reorder_closed_polygon_open_wrap_around_and_reject_len_le_2() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("reorder");
    let before_a = layer_polylines(&state, &layer_a);
    let ids_a = layer_poly_ids(&state, &layer_a);
    let open5_id = ids_a[0];
    let hex6_id = ids_a[1];
    let open2_id = ids_a[2];

    let vw = 800.0;
    let vh = 600.0;
    state.camera.project_origin = [UTM_E + 40.0, UTM_N + 30.0, 0.0];
    state.camera.target_rtc = [0.0, 0.0, 0.0].into();
    state.camera.distance = 240.0;
    state.set_top_view_north_up();

    state.activate_points_tool(EditTool::PointsReorder).unwrap();

    // 1. Reject polyline with <= 2 vertices without mutating data or pushing EditChangeSet.
    let undo_before_reject = active_undo_cursor(&state, &layer_a);
    let err = state.points_reorder_pick_start(open2_id, 0).unwrap_err();
    assert!(
        err.to_string().contains("requires > 2 vertices"),
        "unexpected error: {err}"
    );
    assert_eq!(active_undo_cursor(&state, &layer_a), undo_before_reject);
    assert!(state.edit.points_tool.reorder_state.is_none());
    assert!(state
        .feedback
        .entries()
        .iter()
        .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("Reorder rejected")));

    // 2. Closed polygon (hexagon 6 vertices): Start = 2, hover screen toward neighbor 1 (backward), click to confirm.
    let hex_verts = &before_a[1].vertices;
    let (s2x, s2y) = state.project_world_to_screen(hex_verts[2], vw, vh).unwrap();
    assert!(state
        .points_tool_click_screen_f64(f64::from(s2x), f64::from(s2y), vw, vh, SnapQueryMode::Auto)
        .unwrap());
    let rs = state.edit.points_tool.reorder_state.as_ref().unwrap();
    assert_eq!(rs.entity_id, hex6_id);
    assert_eq!(rs.start_vertex, 2);

    // Move mouse over neighbor vertex 1 -> preview order should be [2, 1, 0, 5, 4, 3].
    let (s1x, s1y) = state.project_world_to_screen(hex_verts[1], vw, vh).unwrap();
    state
        .points_tool_update_hover_screen_f64(f64::from(s1x), f64::from(s1y), vw, vh)
        .unwrap();
    let rs_hover = state.edit.points_tool.reorder_state.as_ref().unwrap();
    assert_eq!(rs_hover.preview_next_vertex, Some(1));
    assert_eq!(rs_hover.preview_order(), Some(vec![2, 1, 0, 5, 4, 3]));

    // Click to confirm -> 1 EditChangeSet.
    let undo_before_hex = active_undo_cursor(&state, &layer_a);
    assert!(state
        .points_tool_click_screen_f64(f64::from(s1x), f64::from(s1y), vw, vh, SnapQueryMode::Auto)
        .unwrap());
    assert_eq!(active_undo_cursor(&state, &layer_a), undo_before_hex + 1);
    assert!(state.edit.points_tool.reorder_state.is_none());

    let after_hex = layer_polylines(&state, &layer_a);
    let expected_hex_order = [2usize, 1, 0, 5, 4, 3];
    for (new_i, &old_i) in expected_hex_order.iter().enumerate() {
        assert_vec3_bit_exact(after_hex[1].vertices[new_i], hex_verts[old_i]);
    }
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    // 3. Open string wrap-around forward: [0, 1, 2, 3, 4], Start = 2 (#3), Next = 3 (#4) -> [2, 3, 4, 0, 1].
    state.points_reorder_pick_start(open5_id, 2).unwrap();
    assert!(state.points_reorder_update_hover_neighbor(3));
    assert_eq!(
        state
            .edit
            .points_tool
            .reorder_state
            .as_ref()
            .unwrap()
            .preview_order(),
        Some(vec![2, 3, 4, 0, 1])
    );
    state.points_reorder_confirm_next(3).unwrap();
    let after_open_fwd = layer_polylines(&state, &layer_a);
    for (new_i, &old_i) in [2usize, 3, 4, 0, 1].iter().enumerate() {
        assert_vec3_bit_exact(
            after_open_fwd[0].vertices[new_i],
            before_a[0].vertices[old_i],
        );
    }
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);

    // 4. Open string wrap-around backward: [0, 1, 2, 3, 4], Start = 2 (#3), Next = 1 (#2) -> [2, 1, 0, 4, 3].
    state.points_reorder_pick_start(open5_id, 2).unwrap();
    assert!(state.points_reorder_update_hover_neighbor(1));
    assert_eq!(
        state
            .edit
            .points_tool
            .reorder_state
            .as_ref()
            .unwrap()
            .preview_order(),
        Some(vec![2, 1, 0, 4, 3])
    );
    state.points_reorder_confirm_next(1).unwrap();
    let after_open_bwd = layer_polylines(&state, &layer_a);
    for (new_i, &old_i) in [2usize, 1, 0, 4, 3].iter().enumerate() {
        assert_vec3_bit_exact(
            after_open_bwd[0].vertices[new_i],
            before_a[0].vertices[old_i],
        );
    }
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after_open_bwd);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p4_filter_all_seven_methods_live_preview_endpoints_and_min_vertex_guard() {
    let (dir, mut state, layer_a, _layer_b) = setup_two_hot_layers("filter");
    let before_a = layer_polylines(&state, &layer_a);
    let ids_a = layer_poly_ids(&state, &layer_a);
    let filter_open_id = ids_a[3];
    let square_closed_id = ids_a[4];
    let open2_id = ids_a[2];

    let orig_open_verts = before_a[3].vertices.clone();
    let orig_first = orig_open_verts[0];
    let orig_last = *orig_open_verts.last().unwrap();

    // Select FILTER_OPEN_6 and open Filter Vertices tool.
    select_polylines(&mut state, &layer_a, &[(filter_open_id, false)]);
    state.activate_points_tool(EditTool::PointsFilter).unwrap();
    assert_eq!(state.edit.active_tool, EditTool::PointsFilter);

    // Exercise all 7 VertexFilterMethod variants on FILTER_OPEN_6.
    // Every method must:
    // 1. Report live preview `remove_count > 0` and matching `per_entity_indices` (for red markers).
    // 2. Apply in 1 EditChangeSet removing EXACTLY `preview.remove_count` vertices.
    // 3. Preserve both open-string endpoints (`v[0]` and `v[n-1]`) bit-exact.
    // 4. Undo/Redo bit-exact.
    let cases: &[(VertexFilterMethod, f64)] = &[
        (VertexFilterMethod::Slope3D, 0.2),
        (VertexFilterMethod::Horizontal2D, 0.2),
        (VertexFilterMethod::FromSegment, 0.1),
        (VertexFilterMethod::FromLine, 0.1),
        (VertexFilterMethod::DeltaX, 0.1),
        (VertexFilterMethod::DeltaY, 0.1),
        (VertexFilterMethod::DeltaZ, 0.1),
    ];

    for &(method, tol) in cases {
        let preview = state.points_filter_preview_with(method, tol);
        assert!(
            preview.remove_count > 0,
            "method {method:?} expected remove_count > 0"
        );
        assert!(!preview.would_violate_guard);
        assert_eq!(preview.total_vertices, orig_open_verts.len());
        let marked_count: usize = preview
            .per_entity_indices
            .iter()
            .map(|(_, idxs)| idxs.len())
            .sum();
        assert_eq!(
            marked_count, preview.remove_count,
            "red marker count must equal preview remove_count for {method:?}"
        );

        let undo_before = active_undo_cursor(&state, &layer_a);
        let removed = state.points_filter_apply(method, tol).unwrap();
        assert_eq!(
            removed, preview.remove_count,
            "applied removed count must equal live preview count for {method:?}"
        );
        assert_eq!(active_undo_cursor(&state, &layer_a), undo_before + 1);

        let after = layer_polylines(&state, &layer_a);
        let filtered_verts = &after[3].vertices;
        assert_eq!(filtered_verts.len(), orig_open_verts.len() - removed);
        assert!(filtered_verts.len() >= 2);
        // Open-string endpoints MUST be preserved bit-exact.
        assert_vec3_bit_exact(filtered_verts[0], orig_first);
        assert_vec3_bit_exact(*filtered_verts.last().unwrap(), orig_last);

        // Undo & Redo bit-exact, then undo back to clean state for next method.
        state.edit_undo().unwrap();
        assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
        state.edit_redo().unwrap();
        assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &after);
        state.edit_undo().unwrap();
        assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    }

    // 2. Minimum Vertex Guard on closed polygon (SQUARE_4, side 10m):
    //    Tolerance = 50.0 m with Slope3D would collapse 4 -> 1 vertex (< 3) -> MUST be rejected!
    select_polylines(&mut state, &layer_a, &[(square_closed_id, true)]);
    let guard_preview = state.points_filter_preview_with(VertexFilterMethod::Slope3D, 50.0);
    assert!(guard_preview.would_violate_guard);
    assert!(guard_preview.warning.is_some());
    assert!(guard_preview.remove_count > 1);

    let undo_before_guard = active_undo_cursor(&state, &layer_a);
    let guard_err = state
        .points_filter_apply(VertexFilterMethod::Slope3D, 50.0)
        .unwrap_err();
    assert!(
        guard_err.to_string().contains("requires at least 3"),
        "unexpected guard error: {guard_err}"
    );
    assert_eq!(active_undo_cursor(&state, &layer_a), undo_before_guard);
    assert_polylines_bit_exact(&layer_polylines(&state, &layer_a), &before_a);
    assert!(state
        .feedback
        .entries()
        .iter()
        .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("Points › Filter rejected")));

    // 3. `FromLine` on closed polygon must warn in preview and reject on apply without mutating data.
    let from_line_closed_preview =
        state.points_filter_preview_with(VertexFilterMethod::FromLine, 1.0);
    assert!(from_line_closed_preview.warning.is_some());
    assert!(state
        .points_filter_apply(VertexFilterMethod::FromLine, 1.0)
        .is_err());
    assert_eq!(active_undo_cursor(&state, &layer_a), undo_before_guard);

    // 4. Open string at minimum (2 vertices) with huge tolerance: endpoints preserved -> 0 removed, never < 2.
    select_polylines(&mut state, &layer_a, &[(open2_id, false)]);
    let open2_preview = state.points_filter_preview_with(VertexFilterMethod::Slope3D, 1_000.0);
    assert_eq!(open2_preview.remove_count, 0);
    assert!(!open2_preview.would_violate_guard);
    let open2_removed = state
        .points_filter_apply(VertexFilterMethod::Slope3D, 1_000.0)
        .unwrap();
    assert_eq!(open2_removed, 0);
    assert_eq!(layer_polylines(&state, &layer_a)[2].vertices.len(), 2);

    let _ = fs::remove_dir_all(&dir);
}
