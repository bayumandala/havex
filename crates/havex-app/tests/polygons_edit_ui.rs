#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Ribbon `Edit › Polygons` workflows:
//! - `Polygon Split` (retain original by default vs delete original when toggled + undo/redo)
//! - `Bounding` around 4 intersecting lines
//! - `Intersect`, `Exclude`, `Merge` (`delete_original_polygons` false & true + undo/redo)
//! - `Merge All Selected` on 3 overlapping selected polygons (plus `< 2` guard)
//! - `use_3d_polygon_drawing = false` flattening Z on `DrawTool::Polygon` and boolean outputs

use havex_app::state::{
    verify_raw_import_invariants, AppState, DrawTool, EditTool, InspectedElementKind,
    ViewportElementRef,
};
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

fn utm(dx: f64, dy: f64, z: f64) -> Vec3 {
    Vec3::new(UTM_E + dx, UTM_N + dy, z)
}

fn rect_poly(x0: f64, y0: f64, x1: f64, y1: f64, z: f64, layer: &str, sid: &str) -> Polyline3D {
    Polyline3D {
        vertices: vec![
            utm(x0, y0, z),
            utm(x1, y0, z),
            utm(x1, y1, z),
            utm(x0, y1, z),
        ],
        closed: true,
        layer: layer.to_string(),
        string_id: Some(sid.to_string()),
    }
}

fn poly_area_2d(poly: &Polyline3D) -> f64 {
    let n = poly.vertices.len();
    if n < 3 {
        return 0.0;
    }
    let origin = poly.vertices[0];
    let mut sum = 0.0;
    for i in 0..n {
        let a = poly.vertices[i];
        let b = poly.vertices[(i + 1) % n];
        let ax = a.x - origin.x;
        let ay = a.y - origin.y;
        let bx = b.x - origin.x;
        let by = b.y - origin.y;
        sum += ax * by - bx * ay;
    }
    0.5 * sum.abs()
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_polygons_edit_{tag}_{pid}_{seq}"));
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

fn setup_two_layers(
    tag: &str,
    raw_a: RawImportData,
    raw_b: RawImportData,
) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("polygons_test.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: raw_a,
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: raw_b,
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

fn active_raw<'a>(state: &'a AppState, layer_id: &str) -> &'a RawImportData {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
}

#[test]
fn polygon_split_retain_default_vs_delete_and_undo() {
    let mut raw_a = RawImportData::default();
    raw_a
        .strings
        .polylines
        .push(rect_poly(0.0, 0.0, 20.0, 10.0, 100.0, "LAYER_A", "TARGET"));
    raw_a.polyline_styles.push(None);
    raw_a.ensure_entity_ids();

    let mut raw_b = RawImportData::default();
    raw_b.strings.polylines.push(Polyline3D {
        vertices: vec![utm(10.0, -5.0, 100.0), utm(10.0, 15.0, 100.0)],
        closed: false,
        layer: "LAYER_B".to_string(),
        string_id: Some("SPLITTER".to_string()),
    });
    raw_b.polyline_styles.push(None);
    raw_b.ensure_entity_ids();

    let (dir, mut state, layer_a, layer_b) = setup_two_layers("split", raw_a, raw_b);
    let target_id = active_raw(&state, &layer_a).entity_ids.polyline_ids[0];
    let splitter_id = active_raw(&state, &layer_b).entity_ids.polyline_ids[0];

    // Default: delete_original_polygons == false (retains original).
    assert!(!state.edit.polygons_tool.delete_original_polygons);
    state
        .activate_polygons_tool(EditTool::PolygonsSplit)
        .unwrap();

    let created = state
        .apply_polygons_split((&layer_b, splitter_id), target_id)
        .unwrap();
    assert_eq!(created, 2);

    let raw = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw).unwrap();
    assert_eq!(raw.strings.polylines.len(), 3, "original + 2 split halves");
    assert!(raw.entity_ids.polyline_ids.contains(&target_id));

    // Undo restores original single polygon.
    state.edit_undo().unwrap();
    assert_eq!(active_raw(&state, &layer_a).strings.polylines.len(), 1);

    // Toggle delete_original_polygons = true -> replaces original atomically in 1 EditChangeSet.
    state.edit.polygons_tool.delete_original_polygons = true;
    let created_del = state
        .apply_polygons_split((&layer_b, splitter_id), target_id)
        .unwrap();
    assert_eq!(created_del, 2);

    let raw_after = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw_after).unwrap();
    assert_eq!(raw_after.strings.polylines.len(), 2);
    assert!(!raw_after.entity_ids.polyline_ids.contains(&target_id));
    let total_area: f64 = raw_after.strings.polylines.iter().map(poly_area_2d).sum();
    assert!((total_area - 200.0).abs() < 1e-6);

    // Single undo restores the deleted original and removes both halves.
    state.edit_undo().unwrap();
    let raw_undone = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw_undone).unwrap();
    assert_eq!(raw_undone.strings.polylines.len(), 1);
    assert_eq!(raw_undone.entity_ids.polyline_ids[0], target_id);

    // Splitter layer B remained untouched.
    assert_eq!(active_raw(&state, &layer_b).strings.polylines.len(), 1);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn polygon_bounding_around_four_intersecting_lines() {
    let mut raw_a = RawImportData::default();
    let lines = [
        (utm(-5.0, 0.0, 50.0), utm(15.0, 0.0, 50.0)),
        (utm(-5.0, 10.0, 50.0), utm(15.0, 10.0, 50.0)),
        (utm(0.0, -5.0, 50.0), utm(0.0, 15.0, 50.0)),
        (utm(10.0, -5.0, 50.0), utm(10.0, 15.0, 50.0)),
    ];
    for (idx, (a, b)) in lines.into_iter().enumerate() {
        raw_a.strings.polylines.push(Polyline3D {
            vertices: vec![a, b],
            closed: false,
            layer: "LAYER_A".to_string(),
            string_id: Some(format!("L{idx}")),
        });
        raw_a.polyline_styles.push(None);
    }
    raw_a.ensure_entity_ids();

    let mut raw_b = RawImportData::default();
    raw_b.ensure_entity_ids();

    let (dir, mut state, layer_a, _) = setup_two_layers("bounding", raw_a, raw_b);
    state
        .activate_polygons_tool(EditTool::PolygonsBounding)
        .unwrap();

    let new_id = state
        .apply_polygons_bounding_at_point(utm(5.0, 5.0, 50.0))
        .unwrap();

    let raw = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw).unwrap();
    assert_eq!(raw.strings.polylines.len(), 5);
    let pos = raw
        .entity_ids
        .polyline_ids
        .iter()
        .position(|&id| id == new_id)
        .unwrap();
    let poly = &raw.strings.polylines[pos];
    assert!(poly.closed);
    assert!((poly_area_2d(poly) - 100.0).abs() < 1e-6);

    state.edit_undo().unwrap();
    assert_eq!(active_raw(&state, &layer_a).strings.polylines.len(), 4);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn polygon_intersect_exclude_merge_retain_and_delete() {
    let mut raw_a = RawImportData::default();
    // Poly A: [0..10] x [0..10] (area 100)
    raw_a
        .strings
        .polylines
        .push(rect_poly(0.0, 0.0, 10.0, 10.0, 20.0, "LAYER_A", "POLY_A"));
    raw_a.polyline_styles.push(None);
    // Poly B: [5..15] x [0..10] (area 100, overlap 50, diff 50, union 150)
    raw_a
        .strings
        .polylines
        .push(rect_poly(5.0, 0.0, 15.0, 10.0, 20.0, "LAYER_A", "POLY_B"));
    raw_a.polyline_styles.push(None);
    raw_a.ensure_entity_ids();

    let mut raw_b = RawImportData::default();
    raw_b.ensure_entity_ids();

    let (dir, mut state, layer_a, _) = setup_two_layers("bools", raw_a, raw_b);
    let id_a = active_raw(&state, &layer_a).entity_ids.polyline_ids[0];
    let id_b = active_raw(&state, &layer_a).entity_ids.polyline_ids[1];

    // 1. Intersect with delete_original_polygons = false
    state.edit.polygons_tool.delete_original_polygons = false;
    assert_eq!(
        state
            .apply_polygons_intersect((&layer_a, id_a), (&layer_a, id_b))
            .unwrap(),
        1
    );
    let raw = active_raw(&state, &layer_a);
    assert_eq!(raw.strings.polylines.len(), 3);
    assert!((poly_area_2d(&raw.strings.polylines[2]) - 50.0).abs() < 1e-6);
    state.edit_undo().unwrap();

    // 2. Intersect with delete_original_polygons = true (deletes both active inputs)
    state.edit.polygons_tool.delete_original_polygons = true;
    assert_eq!(
        state
            .apply_polygons_intersect((&layer_a, id_a), (&layer_a, id_b))
            .unwrap(),
        1
    );
    let raw = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw).unwrap();
    assert_eq!(raw.strings.polylines.len(), 1);
    assert!((poly_area_2d(&raw.strings.polylines[0]) - 50.0).abs() < 1e-6);
    state.edit_undo().unwrap();

    // 3. Exclude with delete_original_polygons = false
    state.edit.polygons_tool.delete_original_polygons = false;
    assert_eq!(
        state
            .apply_polygons_exclude((&layer_a, id_a), (&layer_a, id_b))
            .unwrap(),
        1
    );
    let raw = active_raw(&state, &layer_a);
    assert_eq!(raw.strings.polylines.len(), 3);
    assert!((poly_area_2d(&raw.strings.polylines[2]) - 50.0).abs() < 1e-6);
    state.edit_undo().unwrap();

    // 4. Exclude with delete_original_polygons = true (deletes target A, keeps exclusion cutter B)
    state.edit.polygons_tool.delete_original_polygons = true;
    assert_eq!(
        state
            .apply_polygons_exclude((&layer_a, id_a), (&layer_a, id_b))
            .unwrap(),
        1
    );
    let raw = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw).unwrap();
    assert_eq!(raw.strings.polylines.len(), 2);
    assert!(!raw.entity_ids.polyline_ids.contains(&id_a));
    assert!(raw.entity_ids.polyline_ids.contains(&id_b));
    state.edit_undo().unwrap();

    // 5. Merge with delete_original_polygons = false
    state.edit.polygons_tool.delete_original_polygons = false;
    assert_eq!(
        state
            .apply_polygons_merge((&layer_a, id_a), (&layer_a, id_b))
            .unwrap(),
        1
    );
    let raw = active_raw(&state, &layer_a);
    assert_eq!(raw.strings.polylines.len(), 3);
    assert!((poly_area_2d(&raw.strings.polylines[2]) - 150.0).abs() < 1e-6);
    state.edit_undo().unwrap();

    // 6. Merge with delete_original_polygons = true (deletes both active inputs)
    state.edit.polygons_tool.delete_original_polygons = true;
    assert_eq!(
        state
            .apply_polygons_merge((&layer_a, id_a), (&layer_a, id_b))
            .unwrap(),
        1
    );
    let raw = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw).unwrap();
    assert_eq!(raw.strings.polylines.len(), 1);
    assert!((poly_area_2d(&raw.strings.polylines[0]) - 150.0).abs() < 1e-6);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn polygon_merge_all_selected_three_overlapping_polygons() {
    let mut raw_a = RawImportData::default();
    // Three overlapping 10x10 squares spanning [0..20] x [0..10] (total union area = 200)
    raw_a
        .strings
        .polylines
        .push(rect_poly(0.0, 0.0, 10.0, 10.0, 30.0, "LAYER_A", "P1"));
    raw_a.polyline_styles.push(None);
    raw_a
        .strings
        .polylines
        .push(rect_poly(5.0, 0.0, 15.0, 10.0, 30.0, "LAYER_A", "P2"));
    raw_a.polyline_styles.push(None);
    raw_a
        .strings
        .polylines
        .push(rect_poly(10.0, 0.0, 20.0, 10.0, 30.0, "LAYER_A", "P3"));
    raw_a.polyline_styles.push(None);
    raw_a.ensure_entity_ids();

    let mut raw_b = RawImportData::default();
    raw_b.ensure_entity_ids();

    let (dir, mut state, layer_a, _) = setup_two_layers("merge_all", raw_a, raw_b);
    let ids = active_raw(&state, &layer_a).entity_ids.polyline_ids.clone();

    // Guard: < 2 selected polygons returns an error.
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: layer_a.clone(),
        kind: InspectedElementKind::Polygon,
        element_id: ids[0],
    }];
    assert!(state.execute_polygons_merge_all_selected().is_err());

    // Select all 3 polygons and merge with delete_original_polygons = true.
    state.element_inspect.selected_elements = ids
        .iter()
        .map(|&eid| ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Polygon,
            element_id: eid,
        })
        .collect();
    state.edit.polygons_tool.delete_original_polygons = true;

    let created = state.execute_polygons_merge_all_selected().unwrap();
    assert_eq!(created, 1);

    let raw = active_raw(&state, &layer_a);
    verify_raw_import_invariants(raw).unwrap();
    assert_eq!(raw.strings.polylines.len(), 1);
    assert!((poly_area_2d(&raw.strings.polylines[0]) - 200.0).abs() < 1e-6);

    let merged_id = raw.entity_ids.polyline_ids[0];
    assert_eq!(state.element_inspect.selected_elements.len(), 1);
    assert_eq!(
        state.element_inspect.selected_elements[0].element_id,
        merged_id
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn use_3d_polygon_drawing_false_flattens_draw_polygon_and_boolean_z() {
    let mut raw_a = RawImportData::default();
    // Sloped polygon A: Z varies 10..20
    raw_a.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 20.0),
            utm(10.0, 10.0, 20.0),
            utm(0.0, 10.0, 10.0),
        ],
        closed: true,
        layer: "LAYER_A".to_string(),
        string_id: Some("SLOPED_A".to_string()),
    });
    raw_a.polyline_styles.push(None);
    // Sloped polygon B: Z varies 30..40
    raw_a.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(5.0, 0.0, 30.0),
            utm(15.0, 0.0, 40.0),
            utm(15.0, 10.0, 40.0),
            utm(5.0, 10.0, 30.0),
        ],
        closed: true,
        layer: "LAYER_A".to_string(),
        string_id: Some("SLOPED_B".to_string()),
    });
    raw_a.polyline_styles.push(None);
    raw_a.ensure_entity_ids();

    let mut raw_b = RawImportData::default();
    raw_b.ensure_entity_ids();

    let (dir, mut state, layer_a, _) = setup_two_layers("flat_2d", raw_a, raw_b);
    let id_a = active_raw(&state, &layer_a).entity_ids.polyline_ids[0];
    let id_b = active_raw(&state, &layer_a).entity_ids.polyline_ids[1];

    // Disable 3D polygon drawing -> 2D drafting plane mode.
    state.edit.polygons_tool.use_3d_polygon_drawing = false;

    // 1. DrawTool::Polygon flattens all subsequent vertices to the first vertex's Z (125.5).
    state.activate_draw_tool(DrawTool::Polygon).unwrap();
    state.record_draw_point(utm(30.0, 0.0, 125.5)).unwrap();
    state.record_draw_point(utm(40.0, 0.0, 140.0)).unwrap();
    state.record_draw_point(utm(40.0, 10.0, 160.0)).unwrap();
    state.record_draw_point(utm(30.0, 10.0, 180.0)).unwrap();
    assert!(state.finalize_draw_entity().unwrap());

    let drawn_poly = active_raw(&state, &layer_a)
        .strings
        .polylines
        .last()
        .unwrap();
    assert!(drawn_poly.closed);
    for v in &drawn_poly.vertices {
        assert!(
            (v.z - 125.5).abs() < 1e-9,
            "expected flattened Z=125.5, got {}",
            v.z
        );
    }

    // 2. Boolean Intersect with use_3d_polygon_drawing = false produces constant Z across all vertices.
    assert_eq!(
        state
            .apply_polygons_intersect((&layer_a, id_a), (&layer_a, id_b))
            .unwrap(),
        1
    );
    let inter_poly = active_raw(&state, &layer_a)
        .strings
        .polylines
        .last()
        .unwrap();
    let z0 = inter_poly.vertices[0].z;
    for v in &inter_poly.vertices {
        assert!(
            (v.z - z0).abs() < 1e-9,
            "expected constant 2D plane Z={z0}, got {}",
            v.z
        );
    }

    let _ = fs::remove_dir_all(dir);
}
