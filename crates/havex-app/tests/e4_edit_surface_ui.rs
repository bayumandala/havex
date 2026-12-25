#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice E4: Extend, Drape, Project › To RL, Project › To Surface,
//! Cold Surface Guard (no silent hydration), and Heavy Surface Background Worker (>20,000 tris).
//!
//! All tests run headlessly against synthetic temporary directories at large UTM coordinates;
//! `test_data/` is never touched.

use havex_app::state::{
    verify_raw_import_invariants, AppState, EditSurfaceDispatch, EditTool, EditToolPhase,
    FeedbackLevel, InspectedElementKind, InteractionMode, ViewportElementRef,
    EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD, HVXSFC_AUTO_COLD_SURFACE_THRESHOLD,
};
use havex_geom::{Aabb3, Polyline3D, PolylineEnd, TextAnnotation, TinMesh, Vec3};
use havex_io::{
    upsert_layers_into_hvxgrp, write_hvxsfc_file, HvxGrpLayerInput, HvxSfcSurfaceInput,
    LayerConflictPolicy, RawImportData, SafeWriteOptions, PROJECT_GROUP_DIR, PROJECT_SURFACE_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_250.125;
const UTM_N: f64 = 9_800_750.375;
const EPS: f64 = 1e-8;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_e4_edit_{tag}_{pid}_{seq}"));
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

fn assert_vec3_near(actual: Vec3, expected: Vec3, tol: f64) {
    assert!(
        (actual.x - expected.x).abs() <= tol
            && (actual.y - expected.y).abs() <= tol
            && (actual.z - expected.z).abs() <= tol,
        "Vec3 mismatch:\n  actual:   ({:.9}, {:.9}, {:.9})\n  expected: ({:.9}, {:.9}, {:.9})\n  tol:      {tol:e}",
        actual.x, actual.y, actual.z, expected.x, expected.y, expected.z
    );
}

/// Tilted plane Z(x, y) = 100.0 + 0.1 * (x - UTM_E) + 0.05 * (y - UTM_N).
fn tilted_plane_z(x: f64, y: f64) -> f64 {
    100.0 + 0.1 * (x - UTM_E) + 0.05 * (y - UTM_N)
}

/// Build a tilted rectangular grid TIN covering `[UTM_E, UTM_E + nx * dx] x [UTM_N, UTM_N + ny * dy]`
/// with `2 * nx * ny` triangles directly via `TinMesh::from_raw_mesh`.
fn build_tilted_grid_tin(nx: usize, ny: usize, dx: f64, dy: f64) -> TinMesh {
    let cols = nx + 1;
    let rows = ny + 1;
    let mut vertices = Vec::with_capacity(cols * rows);
    for iy in 0..rows {
        for ix in 0..cols {
            let x = UTM_E + (ix as f64) * dx;
            let y = UTM_N + (iy as f64) * dy;
            let z = tilted_plane_z(x, y);
            vertices.push([x, y, z]);
        }
    }
    let max_x = UTM_E + (nx as f64) * dx;
    let max_y = UTM_N + (ny as f64) * dy;
    let aabb = Aabb3::new(
        Vec3::new(UTM_E, UTM_N, tilted_plane_z(UTM_E, UTM_N)),
        Vec3::new(max_x, max_y, tilted_plane_z(max_x, max_y)),
    );
    let mut triangles = Vec::with_capacity(nx * ny * 2);
    for iy in 0..ny {
        for ix in 0..nx {
            let i00 = (iy * cols + ix) as u32;
            let i10 = (iy * cols + ix + 1) as u32;
            let i11 = ((iy + 1) * cols + ix + 1) as u32;
            let i01 = ((iy + 1) * cols + ix) as u32;
            triangles.push([i00, i10, i11]);
            triangles.push([i00, i11, i01]);
        }
    }
    TinMesh {
        vertices,
        triangles,
        aabb,
        breakline_edges: Vec::new(),
    }
}

fn make_e4_cad_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();

    // Point 0: inside [0..40] x [0..40] at (15, 25), initial Z = 10.0
    raw.points
        .points
        .push(Vec3::new(UTM_E + 15.0, UTM_N + 25.0, 10.0));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(Some([1.0, 0.5, 0.2, 1.0]));

    // Polyline 0: open 2-vertex string from (0, 10, 50) -> (20, 10, 60) (grade = +0.5 Z/m in +X)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 0.0, UTM_N + 10.0, 50.0),
            Vec3::new(UTM_E + 20.0, UTM_N + 10.0, 60.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_STR".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 1: open 3-vertex string crossing TIN interior + 1 vertex outside [0..40]x[0..40]
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 5.0, UTM_N + 15.0, 20.0),
            Vec3::new(UTM_E + 35.0, UTM_N + 15.0, 25.0),
            Vec3::new(UTM_E + 80.0, UTM_N + 15.0, 77.5), // outside TIN
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("DRAPE_STR".to_string()),
    });
    raw.polyline_styles.push(None);

    // Text 0: should be ignored by Drape / Project / Extend with WARN
    raw.texts.push(TextAnnotation {
        position: Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 42.0),
        text: "NOTE".to_string(),
        height: 2.0,
        rotation_deg: 0.0,
        layer: layer_name.to_string(),
        kind: havex_geom::TextKind::Text,
    });

    raw.ensure_entity_ids();
    raw
}

fn setup_e4_edit_session(tag: &str) -> (PathBuf, AppState, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("e4_design.hvxgrp");

    let inputs = vec![HvxGrpLayerInput {
        name: "EDIT_A".to_string(),
        data: make_e4_cad_raw("EDIT_A"),
        source_file: None,
        source_sha256: None,
    }];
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

    let layer_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "EDIT_A")
        .unwrap()
        .id
        .clone();
    if let Some(b) = state.boundaries.iter_mut().find(|b| b.id == layer_id) {
        b.visible = true;
        b.display_visible = true;
    }
    state.sync_boundary_layer(&layer_id).unwrap();
    state.start_edit_session(&layer_id).unwrap();
    (project_dir, state, layer_id)
}

fn raw_for<'a>(state: &'a AppState, layer_id: &str) -> &'a RawImportData {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
}

fn select_entities(state: &mut AppState, refs: Vec<ViewportElementRef>) {
    state.element_inspect.selected_elements = refs;
}

#[test]
fn extend_open_polyline_and_no_intersection_warn() {
    let (dir, mut state, layer_id) = setup_e4_edit_session("extend");
    let orig = raw_for(&state, &layer_id).clone();
    let open_id = orig.entity_ids.polyline_ids[0];

    select_entities(
        &mut state,
        vec![ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Line,
            element_id: open_id,
        }],
    );

    // Activate Extend via uniform workflow -> skips SelectElements because selection is present.
    state.activate_edit_tool(EditTool::Extend).unwrap();
    assert_eq!(state.interaction_mode, InteractionMode::EditTool);
    assert_eq!(state.edit.tool_workflow.phase, EditToolPhase::PickPoints);

    // Boundary segment at x = UTM_E + 30.0 (from y = 0..20)
    let boundary = [(
        Vec3::new(UTM_E + 30.0, UTM_N + 0.0, 0.0),
        Vec3::new(UTM_E + 30.0, UTM_N + 20.0, 0.0),
    )];
    let extended = state
        .edit_extend_selected_to_segments(&boundary, Some(PolylineEnd::End), None)
        .unwrap();
    assert_eq!(extended, 1);

    // Expected end point: x = UTM_E + 30, y = UTM_N + 10, z = 60 + 0.5 * 10 = 65.0
    let after = raw_for(&state, &layer_id);
    verify_raw_import_invariants(after).unwrap();
    assert_vec3_near(
        after.strings.polylines[0].vertices[1],
        Vec3::new(UTM_E + 30.0, UTM_N + 10.0, 65.0),
        EPS,
    );

    // Single-step undo reverts bit-exact
    let _ = state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[0].vertices,
        orig.strings.polylines[0].vertices
    );
    assert!(!state.edit_can_undo());

    // Non-intersecting boundary (parallel line at y = UTM_N + 50) -> no mutation, no changeset, WARN logged
    let miss_boundary = [(
        Vec3::new(UTM_E + 0.0, UTM_N + 50.0, 0.0),
        Vec3::new(UTM_E + 40.0, UTM_N + 50.0, 0.0),
    )];
    let count = state
        .edit_extend_selected_to_segments(&miss_boundary, Some(PolylineEnd::End), None)
        .unwrap();
    assert_eq!(count, 0);
    assert!(
        !state.edit_can_undo(),
        "no changeset should be pushed on miss"
    );
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[0].vertices,
        orig.strings.polylines[0].vertices
    );
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("no intersection")),
        "expected WARN in Feedback when Extend finds no intersection"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn drape_polyline_and_point_insert_edges_and_outside_warn() {
    let (dir, mut state, layer_id) = setup_e4_edit_session("drape");
    // 2x2 grid covering [UTM_E..UTM_E+40] x [UTM_N..UTM_N+40] (cell size 20x20 -> interior edge at x=20)
    let tin = build_tilted_grid_tin(2, 2, 20.0, 20.0);
    let surf_id = state.add_surface_tin("TILTED_TIN", tin, None).unwrap();

    let orig = raw_for(&state, &layer_id).clone();
    let pt_id = orig.entity_ids.point_ids[0];
    let pl_id = orig.entity_ids.polyline_ids[1]; // (5,15,20) -> (35,15,25) -> (80,15,77.5)
    let txt_id = orig.entity_ids.text_ids[0];

    select_entities(
        &mut state,
        vec![
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Point,
                element_id: pt_id,
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Line,
                element_id: pl_id,
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Text,
                element_id: txt_id,
            },
        ],
    );

    // 1. Drape WITH insert_edge_intersections = true
    let res = state.edit_drape_selected(&surf_id, true).unwrap();
    match res {
        EditSurfaceDispatch::AppliedSync {
            entity_count,
            outside_vertex_count,
            inserted_vertex_count,
        } => {
            assert_eq!(entity_count, 2);
            assert_eq!(outside_vertex_count, 1);
            assert!(
                inserted_vertex_count >= 1,
                "expected at least 1 vertex inserted at TIN edge crossings"
            );
        }
        other => panic!("expected AppliedSync, got {other:?}"),
    }

    let draped = raw_for(&state, &layer_id);
    verify_raw_import_invariants(draped).unwrap();
    // Point Z updated to exact tilted plane
    assert_vec3_near(
        draped.points.points[0],
        Vec3::new(
            UTM_E + 15.0,
            UTM_N + 25.0,
            tilted_plane_z(UTM_E + 15.0, UTM_N + 25.0),
        ),
        EPS,
    );
    // Polyline has > 3 vertices (inserted on TIN edge crossings), every inside vertex lies on tilted plane,
    // and last vertex (outside TIN) keeps original Z = 77.5
    let verts = &draped.strings.polylines[1].vertices;
    assert!(verts.len() > 3);
    for &v in &verts[..verts.len() - 1] {
        assert!(
            (v.z - tilted_plane_z(v.x, v.y)).abs() <= EPS,
            "expected draped vertex Z={} to match tilted plane {}",
            v.z,
            tilted_plane_z(v.x, v.y)
        );
    }
    assert_vec3_near(
        *verts.last().unwrap(),
        orig.strings.polylines[1].vertices[2],
        EPS,
    );
    // Text untouched
    assert_eq!(draped.texts[0].position, orig.texts[0].position);
    // WARN logged for outside vertex count and unsupported text
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("outside surface")),
        "expected WARN in Feedback for outside-surface vertices"
    );

    // Single-step undo reverts both point & polyline bit-exact
    let _ = state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).points.points, orig.points.points);
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[1].vertices,
        orig.strings.polylines[1].vertices
    );

    // 2. Drape WITH insert_edge_intersections = false -> no inserted vertices
    let res_no_ins = state.edit_drape_selected(&surf_id, false).unwrap();
    assert_eq!(
        res_no_ins,
        EditSurfaceDispatch::AppliedSync {
            entity_count: 2,
            outside_vertex_count: 1,
            inserted_vertex_count: 0,
        }
    );
    let draped2 = raw_for(&state, &layer_id);
    assert_eq!(draped2.strings.polylines[1].vertices.len(), 3);
    assert!(
        (draped2.strings.polylines[1].vertices[0].z - tilted_plane_z(UTM_E + 5.0, UTM_N + 15.0))
            .abs()
            <= EPS
    );
    assert_vec3_near(
        draped2.strings.polylines[1].vertices[2],
        orig.strings.polylines[1].vertices[2],
        EPS,
    );
    let _ = state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[1].vertices,
        orig.strings.polylines[1].vertices
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_to_rl_polyline_and_point_single_undo() {
    let (dir, mut state, layer_id) = setup_e4_edit_session("project_rl");
    let orig = raw_for(&state, &layer_id).clone();

    select_entities(
        &mut state,
        vec![
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Point,
                element_id: orig.entity_ids.point_ids[0],
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Line,
                element_id: orig.entity_ids.polyline_ids[0],
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Text,
                element_id: orig.entity_ids.text_ids[0],
            },
        ],
    );

    let count = state.edit_project_to_rl_selected(123.456).unwrap();
    assert_eq!(count, 2);

    let after = raw_for(&state, &layer_id);
    verify_raw_import_invariants(after).unwrap();
    assert!((after.points.points[0].z - 123.456).abs() <= EPS);
    for v in &after.strings.polylines[0].vertices {
        assert!((v.z - 123.456).abs() <= EPS);
    }
    assert_eq!(after.texts[0].position.z, orig.texts[0].position.z);

    // Single-step undo reverts bit-exact
    let _ = state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).points.points, orig.points.points);
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[0].vertices,
        orig.strings.polylines[0].vertices
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_to_surface_no_insert_outside_warn_and_single_undo() {
    let (dir, mut state, layer_id) = setup_e4_edit_session("project_surface");
    let tin = build_tilted_grid_tin(2, 2, 20.0, 20.0);
    let surf_id = state.add_surface_tin("TILTED_TIN", tin, None).unwrap();

    let orig = raw_for(&state, &layer_id).clone();
    select_entities(
        &mut state,
        vec![
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Point,
                element_id: orig.entity_ids.point_ids[0],
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Line,
                element_id: orig.entity_ids.polyline_ids[1],
            },
        ],
    );

    let res = state.edit_project_to_surface_selected(&surf_id).unwrap();
    assert_eq!(
        res,
        EditSurfaceDispatch::AppliedSync {
            entity_count: 2,
            outside_vertex_count: 1,
            inserted_vertex_count: 0,
        }
    );

    let after = raw_for(&state, &layer_id);
    verify_raw_import_invariants(after).unwrap();
    assert_eq!(after.strings.polylines[1].vertices.len(), 3);
    assert_vec3_near(
        after.points.points[0],
        Vec3::new(
            UTM_E + 15.0,
            UTM_N + 25.0,
            tilted_plane_z(UTM_E + 15.0, UTM_N + 25.0),
        ),
        EPS,
    );
    assert_vec3_near(
        after.strings.polylines[1].vertices[0],
        Vec3::new(
            UTM_E + 5.0,
            UTM_N + 15.0,
            tilted_plane_z(UTM_E + 5.0, UTM_N + 15.0),
        ),
        EPS,
    );
    assert_vec3_near(
        after.strings.polylines[1].vertices[2],
        orig.strings.polylines[1].vertices[2],
        EPS,
    );
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("outside surface")),
        "expected WARN in Feedback for outside-surface vertex"
    );

    // Single-step undo
    let _ = state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).points.points, orig.points.points);
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[1].vertices,
        orig.strings.polylines[1].vertices
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cold_surface_guard_blocks_silent_hydration_and_explicit_confirm_succeeds() {
    let (dir, mut state, layer_id) = setup_e4_edit_session("cold_guard");
    let sfc_dir = dir.join(PROJECT_SURFACE_DIR);
    fs::create_dir_all(&sfc_dir).unwrap();
    let sfc_path = sfc_dir.join("cold_pack.hvxsfc");

    // Write enough surfaces (> threshold) to trigger Cold residency on open.
    let count = HVXSFC_AUTO_COLD_SURFACE_THRESHOLD + 1;
    let mut inputs = Vec::with_capacity(count);
    for i in 0..count {
        inputs.push(HvxSfcSurfaceInput {
            name: format!("COLD_SURF_{i}"),
            tin: build_tilted_grid_tin(2, 2, 20.0, 20.0),
            solid_color: [0.4, 0.7, 0.5, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        });
    }
    write_hvxsfc_file(&sfc_path, None, &inputs, &SafeWriteOptions::default()).unwrap();
    state.open_hvxsfc_file(sfc_path).unwrap();

    let cold_id = state
        .surfaces
        .iter()
        .find(|s| s.name == "COLD_SURF_0")
        .unwrap()
        .id
        .clone();
    assert!(
        state
            .surfaces
            .iter()
            .find(|s| s.id == cold_id)
            .unwrap()
            .is_cold(),
        "test setup requires COLD_SURF_0 to start Cold"
    );

    let orig = raw_for(&state, &layer_id).clone();
    select_entities(
        &mut state,
        vec![ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: orig.entity_ids.point_ids[0],
        }],
    );

    // 1. Drape without confirm -> MUST fail and MUST NOT hydrate Cold surface
    let err_drape = state.edit_drape_selected(&cold_id, true).unwrap_err();
    assert!(
        err_drape.to_string().contains("Cold"),
        "expected Cold surface error, got: {err_drape}"
    );
    let surf_after_drape = state.surfaces.iter().find(|s| s.id == cold_id).unwrap();
    assert!(
        surf_after_drape.is_cold(),
        "Drape must NOT silently hydrate Cold surface"
    );
    assert!(surf_after_drape.tin.is_none());

    // 2. Project › To Surface without confirm -> MUST fail and MUST NOT hydrate Cold surface
    let err_proj = state
        .edit_project_to_surface_selected(&cold_id)
        .unwrap_err();
    assert!(
        err_proj.to_string().contains("Cold"),
        "expected Cold surface error, got: {err_proj}"
    );
    let surf_after_proj = state.surfaces.iter().find(|s| s.id == cold_id).unwrap();
    assert!(
        surf_after_proj.is_cold(),
        "Project To Surface must NOT silently hydrate Cold surface"
    );
    assert!(surf_after_proj.tin.is_none());

    // 3. Explicit confirmation hydrates surface and succeeds
    let ok = state
        .edit_drape_selected_with_confirm(&cold_id, true, true)
        .unwrap();
    assert!(matches!(
        ok,
        EditSurfaceDispatch::AppliedSync {
            entity_count: 1,
            outside_vertex_count: 0,
            ..
        }
    ));
    let surf_hydrated = state.surfaces.iter().find(|s| s.id == cold_id).unwrap();
    assert!(
        !surf_hydrated.is_cold(),
        "explicit confirm should hydrate surface"
    );
    assert!(surf_hydrated.tin.is_some());
    assert_vec3_near(
        raw_for(&state, &layer_id).points.points[0],
        Vec3::new(
            UTM_E + 15.0,
            UTM_N + 25.0,
            tilted_plane_z(UTM_E + 15.0, UTM_N + 25.0),
        ),
        EPS,
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn heavy_surface_dispatches_via_worker_and_single_undo() {
    let (dir, mut state, layer_id) = setup_e4_edit_session("heavy_worker");
    // 105 x 105 cells = 22,050 triangles (> EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD = 20,000)
    let heavy_tin = build_tilted_grid_tin(105, 105, 0.4, 0.4);
    assert!(heavy_tin.triangles.len() > EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD);
    let surf_id = state.add_surface_tin("HEAVY_TIN", heavy_tin, None).unwrap();

    let orig = raw_for(&state, &layer_id).clone();
    select_entities(
        &mut state,
        vec![
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Point,
                element_id: orig.entity_ids.point_ids[0],
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Line,
                element_id: orig.entity_ids.polyline_ids[1],
            },
        ],
    );

    let dispatch = state.edit_drape_selected(&surf_id, true).unwrap();
    assert!(
        matches!(dispatch, EditSurfaceDispatch::DispatchedWorker { .. }),
        "expected DispatchedWorker for >20k triangle TIN, got {dispatch:?}"
    );
    assert!(state.worker.is_busy());

    poll_until_idle(&mut state);

    let draped = raw_for(&state, &layer_id);
    verify_raw_import_invariants(draped).unwrap();
    assert_vec3_near(
        draped.points.points[0],
        Vec3::new(
            UTM_E + 15.0,
            UTM_N + 25.0,
            tilted_plane_z(UTM_E + 15.0, UTM_N + 25.0),
        ),
        EPS,
    );
    let verts = &draped.strings.polylines[1].vertices;
    assert!(
        verts.len() > 3,
        "expected TIN edge crossings inserted by worker"
    );
    for &v in &verts[..verts.len() - 1] {
        assert!((v.z - tilted_plane_z(v.x, v.y)).abs() <= EPS);
    }
    assert_vec3_near(
        *verts.last().unwrap(),
        orig.strings.polylines[1].vertices[2],
        EPS,
    );
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("outside surface")),
        "expected WARN in Feedback for outside vertex from worker result"
    );

    // Single-step undo reverts entire worker batch bit-exact
    let _ = state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).points.points, orig.points.points);
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[1].vertices,
        orig.strings.polylines[1].vertices
    );
    assert!(!state.edit_can_undo());

    let _ = fs::remove_dir_all(&dir);
}
