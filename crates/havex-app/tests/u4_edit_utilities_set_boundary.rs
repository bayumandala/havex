#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice U4 (`docs/specs/edit-utilities.md` â€” Set to Boundary):
//! - `Set to Boundary`, `Trim to Boundary`, `Extend to Boundary` in `Interactive` & `All` modes
//! - `UseOriginalZ` vs `UseBoundaryZ`
//! - Cross-layer visible read-only boundary untouched
//! - `> 1000` intersections rejected with `WARN` without mutating
//! - 1 `EditChangeSet` per action + bit-exact undo/redo.

use havex_app::state::{
    verify_raw_import_invariants, AppState, EditTool, FeedbackLevel, SetBoundaryApplyMode,
};
use havex_geom::{BoundaryZMode, Polyline3D, Vec3, MAX_SET_BOUNDARY_INTERSECTIONS};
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
const EPS: f64 = 1e-9;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn utm(dx: f64, dy: f64, z: f64) -> Vec3 {
    Vec3::new(UTM_E + dx, UTM_N + dy, z)
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_u4_set_bnd_{tag}_{pid}_{seq}"));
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

fn make_u4_active_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    let style = Some(CadEntityStyle {
        color: Some([0.35, 0.85, 0.55, 1.0]),
        linetype: Some(LineTypePattern::Solid),
        linetype_name: None,
        lineweight_mm: Some(0.30),
        linetype_scale: Some(1.0),
        fill_pattern: None,
        annotation: None,
    });

    // 0: Crossing open string y = 10: x=0 (z=10) -> x=20 (z=30). At boundary x=10, orig Z = 20.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![utm(0.0, 10.0, 10.0), utm(20.0, 10.0, 30.0)],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("CROSS_STR".to_string()),
    });
    raw.polyline_styles.push(style.clone());

    // 1: Short open string pointing East toward x=10: x=0 (z=10) -> x=5 (z=15). Extrapolated Z at x=10 is 20.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![utm(0.0, 10.0, 10.0), utm(5.0, 10.0, 15.0)],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("SHORT_STR".to_string()),
    });
    raw.polyline_styles.push(style);

    // 2: Short open string pointing West AWAY from x=10: x=20 (z=10) -> x=25 (z=15)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![utm(20.0, 10.0, 10.0), utm(25.0, 10.0, 15.0)],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("AWAY_STR".to_string()),
    });
    raw.polyline_styles.push(None);

    // 3: Closed polygon NOT crossing x=10 (no-op for Trim/Set, skipped with WARN for Extend)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 50.0, 10.0),
            utm(5.0, 50.0, 10.0),
            utm(5.0, 55.0, 10.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("CLOSED_SKIP".to_string()),
    });
    raw.polyline_styles.push(None);

    // 4: Long horizontal string crossing zigzag boundary (> 1000 crossings)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(-1.0, 100.0, 10.0),
            utm((MAX_SET_BOUNDARY_INTERSECTIONS + 5) as f64, 100.0, 10.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("ZIGZAG_TEST".to_string()),
    });
    raw.polyline_styles.push(None);

    // 5: Closed rectangle [0..20] x [5..15] crossing REF_BND (x = 10, y = 0..20)
    // Linear Z = 10 + x => at x=10, orig Z = 20. Boundary Z at y=5 is 105, at y=15 is 115.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 5.0, 10.0),
            utm(20.0, 5.0, 30.0),
            utm(20.0, 15.0, 30.0),
            utm(0.0, 15.0, 10.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("CROSS_POLY".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.9, 0.4, 0.2, 1.0]),
        linetype: Some(LineTypePattern::Solid),
        linetype_name: None,
        lineweight_mm: Some(0.25),
        linetype_scale: Some(1.0),
        fill_pattern: None,
        annotation: None,
    }));

    raw.ensure_entity_ids();
    raw
}

fn make_u4_boundary_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();

    // 0: Sloped reference boundary x = 10 from y = 0 (z = 100) to y = 20 (z = 120); at y=10, boundary Z = 110.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![utm(10.0, 0.0, 100.0), utm(10.0, 20.0, 120.0)],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("REF_BND".to_string()),
    });
    raw.polyline_styles.push(None);

    // 1: Zigzag boundary with 1002 crossings across y = 100
    let mut zigzag = Vec::with_capacity(MAX_SET_BOUNDARY_INTERSECTIONS + 5);
    for i in 0..=(MAX_SET_BOUNDARY_INTERSECTIONS + 2) {
        let y = if i % 2 == 0 { 90.0 } else { 110.0 };
        zigzag.push(utm(i as f64, y, 100.0));
    }
    raw.strings.polylines.push(Polyline3D {
        vertices: zigzag,
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("ZIGZAG_BND".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("utilities_u4.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_u4_active_raw("LAYER_A"),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_u4_boundary_raw("LAYER_B"),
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

fn assert_raw_bit_exact(a: &RawImportData, b: &RawImportData) {
    assert_eq!(a.strings.polylines.len(), b.strings.polylines.len());
    assert_eq!(a.polyline_styles, b.polyline_styles);
    assert_eq!(a.entity_ids.point_ids, b.entity_ids.point_ids);
    assert_eq!(a.entity_ids.polyline_ids, b.entity_ids.polyline_ids);
    assert_eq!(
        a.entity_ids.mesh_triangle_ids,
        b.entity_ids.mesh_triangle_ids
    );
    assert_eq!(a.entity_ids.text_ids, b.entity_ids.text_ids);
    for (pa, pb) in a.strings.polylines.iter().zip(b.strings.polylines.iter()) {
        assert_eq!(pa.closed, pb.closed);
        assert_eq!(pa.string_id, pb.string_id);
        assert_eq!(pa.vertices.len(), pb.vertices.len());
        for (&va, &vb) in pa.vertices.iter().zip(pb.vertices.iter()) {
            assert_eq!(va.x.to_bits(), vb.x.to_bits());
            assert_eq!(va.y.to_bits(), vb.y.to_bits());
            assert_eq!(va.z.to_bits(), vb.z.to_bits());
        }
    }
}

#[test]
fn u4_interactive_set_trim_extend_z_modes_and_cross_layer_readonly() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("interactive");
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let a_ids = before_a.entity_ids.polyline_ids.clone();
    let bnd_b_id = before_b.entity_ids.polyline_ids[0];

    // 1. SetAuto: trim EndSide with UseOriginalZ (z = 20.0)
    state
        .activate_utilities_tool(EditTool::UtilitiesSetToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, bnd_b_id)
        .unwrap();
    state.edit.utilities_tool.set_boundary_mode = SetBoundaryApplyMode::Interactive;
    state.edit.utilities_tool.set_boundary_z_mode = BoundaryZMode::UseOriginalZ;

    assert!(state
        .utilities_set_boundary_interactive_click(a_ids[0], utm(18.0, 10.0, 28.0))
        .unwrap());
    let after_trim_orig = layer_raw(&state, &layer_a).clone();
    assert!(
        after_trim_orig.strings.polylines[0].vertices[1].distance_3d(utm(10.0, 10.0, 20.0)) < EPS
    );
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    assert!(state.edit_stack_for_layer(&layer_b).is_none());
    assert_raw_bit_exact(layer_raw(&state, &layer_b), &before_b);

    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_trim_orig);
    state.edit_undo().unwrap();

    // 2. TrimOnly with UseBoundaryZ (z = 110.0); never extends SHORT_STR
    state
        .activate_utilities_tool(EditTool::UtilitiesTrimToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, bnd_b_id)
        .unwrap();
    state.edit.utilities_tool.set_boundary_z_mode = BoundaryZMode::UseBoundaryZ;

    assert!(!state
        .utilities_set_boundary_interactive_click(a_ids[1], utm(4.5, 10.0, 14.5))
        .unwrap());
    assert!(state
        .utilities_set_boundary_interactive_click(a_ids[0], utm(18.0, 10.0, 28.0))
        .unwrap());
    assert!(
        layer_raw(&state, &layer_a).strings.polylines[0].vertices[1]
            .distance_3d(utm(10.0, 10.0, 110.0))
            < EPS
    );
    state.edit_undo().unwrap();

    // 3. ExtendOnly: extends SHORT_STR (EndSide), returns false for AWAY_STR & crossing CROSS_STR
    state
        .activate_utilities_tool(EditTool::UtilitiesExtendToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, bnd_b_id)
        .unwrap();
    state.edit.utilities_tool.set_boundary_z_mode = BoundaryZMode::UseOriginalZ;

    assert!(!state
        .utilities_set_boundary_interactive_click(a_ids[2], utm(24.0, 10.0, 14.0))
        .unwrap());
    assert!(!state
        .utilities_set_boundary_interactive_click(a_ids[0], utm(18.0, 10.0, 28.0))
        .unwrap());
    assert!(state
        .utilities_set_boundary_interactive_click(a_ids[1], utm(4.5, 10.0, 14.5))
        .unwrap());
    let after_ext = layer_raw(&state, &layer_a).clone();
    assert!(after_ext.strings.polylines[1].vertices[1].distance_3d(utm(10.0, 10.0, 20.0)) < EPS);
    verify_raw_import_invariants(&after_ext).unwrap();

    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_ext);
    assert_raw_bit_exact(layer_raw(&state, &layer_b), &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u4_all_mode_batch_set_boundary_trims_polygon_and_extend_skips_closed() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("all_mode");
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let a_ids = before_a.entity_ids.polyline_ids.clone();
    let bnd_b_id = before_b.entity_ids.polyline_ids[0];

    state
        .activate_utilities_tool(EditTool::UtilitiesSetToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, bnd_b_id)
        .unwrap();
    state.edit.utilities_tool.set_boundary_mode = SetBoundaryApplyMode::All;
    state.edit.utilities_tool.set_boundary_z_mode = BoundaryZMode::UseBoundaryZ;

    // Using side reference x=18, y=10:
    // - CROSS_STR: EndSide trimmed to x=10 (z=110)
    // - SHORT_STR: EndSide extended to x=10 (z=110)
    // - CROSS_POLY: right arc trimmed, automatically converted to open line (closed=false)
    // - CLOSED_SKIP: does not intersect boundary (unchanged)
    let updated = state
        .utilities_set_boundary_all_apply(
            &[a_ids[0], a_ids[1], a_ids[3], a_ids[5]],
            utm(18.0, 10.0, 10.0),
        )
        .unwrap();
    assert_eq!(updated, 3);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_all = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_all).unwrap();
    assert!(after_all.strings.polylines[0].vertices[1].distance_3d(utm(10.0, 10.0, 110.0)) < EPS);
    assert!(after_all.strings.polylines[1].vertices[1].distance_3d(utm(10.0, 10.0, 110.0)) < EPS);
    assert_eq!(
        after_all.strings.polylines[3],
        before_a.strings.polylines[3]
    );
    assert!(!after_all.strings.polylines[5].closed);
    assert_eq!(after_all.strings.polylines[5].vertices.len(), 4);
    assert!(after_all.strings.polylines[5].vertices[0].distance_3d(utm(10.0, 15.0, 115.0)) < EPS);
    assert!(after_all.strings.polylines[5].vertices[3].distance_3d(utm(10.0, 5.0, 105.0)) < EPS);
    assert_eq!(after_all.polyline_styles[5], before_a.polyline_styles[5]);

    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);
    assert!(layer_raw(&state, &layer_a).strings.polylines[5].closed);
    state.edit_redo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_all);
    assert_raw_bit_exact(layer_raw(&state, &layer_b), &before_b);

    // ExtendOnly in All mode still skips closed polygons with WARN.
    state.edit_undo().unwrap();
    state
        .activate_utilities_tool(EditTool::UtilitiesExtendToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, bnd_b_id)
        .unwrap();
    state.edit.utilities_tool.set_boundary_mode = SetBoundaryApplyMode::All;
    let warn_before = state
        .feedback
        .entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Warn)
        .count();
    let ext_updated = state
        .utilities_set_boundary_all_apply(&[a_ids[1], a_ids[5]], utm(18.0, 10.0, 10.0))
        .unwrap();
    assert_eq!(ext_updated, 1);
    assert!(layer_raw(&state, &layer_a).strings.polylines[5].closed);
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .filter(|e| e.level == FeedbackLevel::Warn)
            .count()
            > warn_before
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u4_interactive_trim_polygon_to_boundary_converts_to_open_line() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("interactive_poly");
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let a_ids = before_a.entity_ids.polyline_ids.clone();
    let bnd_b_id = before_b.entity_ids.polyline_ids[0];

    state
        .activate_utilities_tool(EditTool::UtilitiesTrimToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, bnd_b_id)
        .unwrap();
    state.edit.utilities_tool.set_boundary_mode = SetBoundaryApplyMode::Interactive;
    state.edit.utilities_tool.set_boundary_z_mode = BoundaryZMode::UseOriginalZ;

    assert!(state
        .utilities_set_boundary_interactive_click(a_ids[5], utm(20.0, 10.0, 30.0))
        .unwrap());
    let after_trim = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_trim).unwrap();
    let trimmed = &after_trim.strings.polylines[5];
    assert!(!trimmed.closed);
    assert_eq!(trimmed.vertices.len(), 4);
    assert!(trimmed.vertices[0].distance_3d(utm(10.0, 15.0, 20.0)) < EPS);
    assert!(trimmed.vertices[1].distance_3d(utm(0.0, 15.0, 10.0)) < EPS);
    assert!(trimmed.vertices[2].distance_3d(utm(0.0, 5.0, 10.0)) < EPS);
    assert!(trimmed.vertices[3].distance_3d(utm(10.0, 5.0, 20.0)) < EPS);
    assert_raw_bit_exact(layer_raw(&state, &layer_b), &before_b);

    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_trim);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u4_interactive_trim_open_string_interior_span_splits_cleanly_with_undo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("interactive_interior");
    let bnd_b_id = layer_raw(&state, &layer_b).entity_ids.polyline_ids[0];

    // Add a multi-crossing open string crossing x=10 three times (y=4, y=10, y=16):
    // (15, 1) -> (5, 7) [x=10, y=4], (5, 7) -> (15, 13) [x=10, y=10], (15, 13) -> (5, 19) [x=10, y=16]
    let wave_id = {
        let b = state
            .boundaries
            .iter_mut()
            .find(|b| b.id == layer_a)
            .unwrap();
        let raw = b.raw_data.as_mut().unwrap();
        raw.strings.polylines.push(Polyline3D {
            vertices: vec![
                utm(15.0, 1.0, 10.0),
                utm(5.0, 7.0, 20.0),
                utm(15.0, 13.0, 30.0),
                utm(5.0, 19.0, 40.0),
            ],
            closed: false,
            layer: "LAYER_A".to_string(),
            string_id: Some("WAVE_3X".to_string()),
        });
        raw.polyline_styles.push(None);
        let new_id = raw.entity_ids.next_entity_id;
        raw.entity_ids.next_entity_id += 1;
        raw.entity_ids.polyline_ids.push(new_id);
        new_id
    };
    let before_a = layer_raw(&state, &layer_a).clone();
    let orig_count = before_a.strings.polylines.len();

    state
        .activate_utilities_tool(EditTool::UtilitiesTrimToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, bnd_b_id)
        .unwrap();
    state.edit.utilities_tool.set_boundary_mode = SetBoundaryApplyMode::Interactive;
    state.edit.utilities_tool.set_boundary_z_mode = BoundaryZMode::UseOriginalZ;

    // Click the middle bulge near (15, 13) between crossing 2 (10, 10) and crossing 3 (10, 16).
    assert!(state
        .utilities_set_boundary_interactive_click(wave_id, utm(14.5, 12.7, 29.0))
        .unwrap());

    let after_split = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_split).unwrap();
    assert_eq!(after_split.strings.polylines.len(), orig_count + 1);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let first_piece = &after_split.strings.polylines[orig_count - 1];
    let second_piece = &after_split.strings.polylines[orig_count];
    assert!(!first_piece.closed && !second_piece.closed);
    assert!(first_piece.vertices[0].distance_3d(utm(15.0, 1.0, 10.0)) < EPS);
    assert!(
        first_piece
            .vertices
            .last()
            .unwrap()
            .distance_3d(utm(10.0, 10.0, 25.0))
            < EPS
    );
    assert!(second_piece.vertices[0].distance_3d(utm(10.0, 16.0, 35.0)) < EPS);
    assert!(
        second_piece
            .vertices
            .last()
            .unwrap()
            .distance_3d(utm(5.0, 19.0, 40.0))
            < EPS
    );

    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_split);

    // Trimming both sides of a single-crossing line removes it cleanly (no leftover stub/vertex).
    state.edit_undo().unwrap();
    let cross_id = before_a.entity_ids.polyline_ids[0];
    let count_before_both = layer_raw(&state, &layer_a).strings.polylines.len();
    assert!(state
        .utilities_set_boundary_interactive_click(cross_id, utm(18.0, 10.0, 28.0))
        .unwrap());
    assert_eq!(
        layer_raw(&state, &layer_a).strings.polylines.len(),
        count_before_both
    );
    assert!(state
        .utilities_set_boundary_interactive_click(cross_id, utm(2.0, 10.0, 12.0))
        .unwrap());
    let after_both = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_both).unwrap();
    assert_eq!(after_both.strings.polylines.len(), count_before_both - 1);
    assert!(!after_both.entity_ids.polyline_ids.contains(&cross_id));

    state.edit_undo().unwrap();
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u4_over_1000_intersections_rejected_with_warn_without_mutating() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("limit_1000");
    let before_a = layer_raw(&state, &layer_a).clone();
    let a_ids = before_a.entity_ids.polyline_ids.clone();
    let zigzag_bnd_id = layer_raw(&state, &layer_b).entity_ids.polyline_ids[1];

    state
        .activate_utilities_tool(EditTool::UtilitiesSetToBoundary)
        .unwrap();
    state
        .utilities_set_boundary_pick_reference(&layer_b, zigzag_bnd_id)
        .unwrap();

    let warn_before = state
        .feedback
        .entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Warn)
        .count();
    assert!(state
        .utilities_set_boundary_interactive_click(a_ids[4], utm(900.0, 100.0, 10.0))
        .is_err());
    assert!(state
        .utilities_set_boundary_all_apply(&[a_ids[4]], utm(900.0, 100.0, 10.0))
        .is_err());

    assert!(
        state
            .feedback
            .entries()
            .iter()
            .filter(|e| e.level == FeedbackLevel::Warn)
            .count()
            >= warn_before + 2
    );
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 0);
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    let _ = fs::remove_dir_all(&dir);
}
