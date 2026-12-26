#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for `Edit › Convert` (`To Polygons`, `To Lines`, `To Points`).
//!
//! All tests run headlessly against synthetic temporary directories at large UTM coordinates;
//! `test_data/` is never touched.

use havex_app::state::{
    verify_raw_import_invariants, AppState, EditTool, EditToolPhase, FeedbackLevel,
    InspectedElementKind, InteractionMode, ViewportElementRef,
};
use havex_geom::{order_points_to_line, order_points_to_polygon, Polyline3D, TextAnnotation, Vec3};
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
const EPS: f64 = 1e-8;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_convert_{tag}_{pid}_{seq}"));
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

fn make_convert_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();

    // 4 scrambled corners of a 20x20 square at large UTM coordinates
    let pts = [
        Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 100.0),
        Vec3::new(UTM_E + 20.0, UTM_N + 20.0, 102.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 20.0, 103.0),
        Vec3::new(UTM_E + 20.0, UTM_N + 0.0, 101.0),
    ];
    for p in pts {
        raw.points.points.push(p);
        raw.points.layers.push(layer_name.to_string());
        raw.point_colors.push(Some([0.95, 0.55, 0.15, 1.0]));
    }

    // Polyline 0: open 3-vertex line (eligible for To Polygons and To Points)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 50.0, UTM_N + 0.0, 110.0),
            Vec3::new(UTM_E + 70.0, UTM_N + 5.0, 111.0),
            Vec3::new(UTM_E + 80.0, UTM_N + 25.0, 112.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_3".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.2, 0.8, 0.9, 1.0]),
        linetype: Some(LineTypePattern::Solid),
        ..CadEntityStyle::default()
    }));

    // Polyline 1: open 2-vertex line (too few vertices for To Polygons)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 100.0, UTM_N + 0.0, 115.0),
            Vec3::new(UTM_E + 120.0, UTM_N + 0.0, 115.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("OPEN_2".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 2: closed 4-vertex polygon (eligible for To Lines and To Points)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 0.0, UTM_N + 50.0, 120.0),
            Vec3::new(UTM_E + 30.0, UTM_N + 50.0, 120.0),
            Vec3::new(UTM_E + 30.0, UTM_N + 70.0, 120.0),
            Vec3::new(UTM_E + 0.0, UTM_N + 70.0, 120.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("POLY_4".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.3, 0.9, 0.4, 1.0]),
        linetype: Some(LineTypePattern::Dashed),
        ..CadEntityStyle::default()
    }));

    // Text 0: unsupported for convert -> ignored with WARN
    raw.texts.push(TextAnnotation {
        position: Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 100.0),
        text: "NOTE".to_string(),
        height: 2.0,
        rotation_deg: 0.0,
        layer: layer_name.to_string(),
        kind: havex_geom::TextKind::Text,
    });

    raw.ensure_entity_ids();
    raw
}

fn setup_convert_session(tag: &str) -> (PathBuf, AppState, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("convert_design.hvxgrp");

    let raw = make_convert_raw("DESIGN_CONV");
    let inputs = vec![HvxGrpLayerInput {
        name: "DESIGN_CONV".to_string(),
        data: raw,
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
        .find(|b| b.name == "DESIGN_CONV")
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

#[test]
fn geom_order_points_to_polygon_and_line_utm_and_errors() {
    // Scrambled square corners at UTM -> sorted radially without self-intersection
    let scrambled = [
        Vec3::new(UTM_E + 20.0, UTM_N + 20.0, 102.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 100.0),
        Vec3::new(UTM_E + 20.0, UTM_N + 0.0, 101.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 20.0, 103.0),
    ];
    let poly = order_points_to_polygon(&scrambled).unwrap();
    assert_eq!(poly.len(), 4);
    // Consecutive edges on a 20x20 square must all have length 20 (no diagonal crossing!)
    for i in 0..4 {
        let a = poly[i];
        let b = poly[(i + 1) % 4];
        let d_xy = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        assert!((d_xy - 20.0).abs() < EPS, "edge {i} length was {d_xy}");
    }

    // Scrambled 3-point open curve -> smooth nearest-neighbor chain
    let line_pts = [
        Vec3::new(UTM_E + 5.0, UTM_N + 1.0, 101.0),
        Vec3::new(UTM_E + 10.0, UTM_N + 8.0, 102.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 100.0),
    ];
    let line = order_points_to_line(&line_pts).unwrap();
    assert_eq!(line.len(), 3);
    // Middle point must be (5, 1)
    assert!((line[1].x - (UTM_E + 5.0)).abs() < EPS);
    assert!((line[1].y - (UTM_N + 1.0)).abs() < EPS);

    // Edge cases
    assert!(order_points_to_polygon(&scrambled[..2]).is_err());
    assert!(order_points_to_line(&line_pts[..1]).is_err());
    assert!(order_points_to_polygon(&[
        Vec3::new(f64::NAN, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    ])
    .is_err());
}

#[test]
fn convert_to_polygons_lines_and_scattered_points_with_undo_redo() {
    let (dir, mut state, layer_id) = setup_convert_session("to_poly");
    let before_raw = state.boundaries[0].raw_data.clone().unwrap();
    let pt_ids = before_raw.entity_ids.point_ids.clone();
    let open3_id = before_raw.entity_ids.polyline_ids[0];
    let open2_id = before_raw.entity_ids.polyline_ids[1];

    // Select 4 scrambled points + open 3-vertex line + open 2-vertex line (should warn)
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_ids[0],
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_ids[1],
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_ids[2],
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_ids[3],
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Line,
            element_id: open3_id,
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Line,
            element_id: open2_id,
        },
    ];

    let converted = state.edit_convert_selected_to_polygons().unwrap();
    assert_eq!(converted, 2); // 1 line closed + 1 polygon formed from 4 points

    let after_raw = state.boundaries[0].raw_data.as_ref().unwrap();
    verify_raw_import_invariants(after_raw).unwrap();
    assert_eq!(after_raw.points.points.len(), 0);
    assert_eq!(after_raw.strings.polylines.len(), 4);
    assert!(after_raw.strings.polylines[0].closed); // OPEN_3 now closed
    assert!(!after_raw.strings.polylines[1].closed); // OPEN_2 skipped (< 3 vertices)
    let new_poly = &after_raw.strings.polylines[3];
    assert!(new_poly.closed);
    assert_eq!(new_poly.vertices.len(), 4);
    for i in 0..4 {
        let a = new_poly.vertices[i];
        let b = new_poly.vertices[(i + 1) % 4];
        let d_xy = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        assert!((d_xy - 20.0).abs() < EPS);
    }
    assert!(state
        .feedback
        .entries()
        .iter()
        .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("at least 3 vertices")));

    // Single Undo restores exact original points & polylines
    state.edit_undo().unwrap();
    let undone_raw = state.boundaries[0].raw_data.as_ref().unwrap();
    verify_raw_import_invariants(undone_raw).unwrap();
    assert_eq!(undone_raw.points.points, before_raw.points.points);
    assert_eq!(
        undone_raw.entity_ids.point_ids,
        before_raw.entity_ids.point_ids
    );
    assert_eq!(undone_raw.strings.polylines, before_raw.strings.polylines);

    // Redo re-applies cleanly
    state.edit_redo().unwrap();
    let redone_raw = state.boundaries[0].raw_data.as_ref().unwrap();
    verify_raw_import_invariants(redone_raw).unwrap();
    assert_eq!(redone_raw.points.points.len(), 0);
    assert_eq!(redone_raw.strings.polylines.len(), 4);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn convert_to_lines_and_to_points_roundtrip_and_esc_lifecycle() {
    let (dir, mut state, layer_id) = setup_convert_session("to_lines_pts");
    let before_raw = state.boundaries[0].raw_data.clone().unwrap();
    let poly4_id = before_raw.entity_ids.polyline_ids[2];
    let pt_ids = before_raw.entity_ids.point_ids.clone();

    // 1. Activate ConvertToLines with empty selection -> enters SelectElements, Esc cancels cleanly
    state.element_inspect.selected_elements.clear();
    state.activate_edit_tool(EditTool::ConvertToLines).unwrap();
    assert_eq!(state.interaction_mode, InteractionMode::EditTool);
    assert_eq!(state.edit.active_tool, EditTool::ConvertToLines);
    assert_eq!(
        state.edit.tool_workflow.phase,
        EditToolPhase::SelectElements
    );
    state.cancel_active_edit_tool();
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);
    assert_eq!(state.edit.active_tool, EditTool::None);

    // 2. Convert closed polygon + 3 points -> 2 open lines in 1 changeset
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Polygon,
            element_id: poly4_id,
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_ids[0],
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_ids[1],
        },
        ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_ids[3],
        },
    ];
    let converted = state.edit_convert_selected_to_lines().unwrap();
    assert_eq!(converted, 2);
    let mid_raw = state.boundaries[0].raw_data.as_ref().unwrap();
    verify_raw_import_invariants(mid_raw).unwrap();
    assert!(!mid_raw.strings.polylines[2].closed); // POLY_4 is now open line
    assert_eq!(mid_raw.points.points.len(), 1); // 3 of 4 points consumed
    assert_eq!(mid_raw.strings.polylines.len(), 4);
    assert!(!mid_raw.strings.polylines[3].closed);
    assert_eq!(mid_raw.strings.polylines[3].vertices.len(), 3);

    // 3. Convert that polygon-now-line into Points
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: layer_id.clone(),
        kind: InspectedElementKind::Line,
        element_id: poly4_id,
    }];
    let created_pts = state.edit_convert_selected_to_points().unwrap();
    assert_eq!(created_pts, 4);
    let after_pts_raw = state.boundaries[0].raw_data.as_ref().unwrap();
    verify_raw_import_invariants(after_pts_raw).unwrap();
    assert_eq!(after_pts_raw.strings.polylines.len(), 3);
    assert_eq!(after_pts_raw.points.points.len(), 5);
    // Color inherited from POLY_4 style
    assert_eq!(after_pts_raw.point_colors[1], Some([0.3, 0.9, 0.4, 1.0]));

    // Undo twice returns to exact initial state
    state.edit_undo().unwrap();
    state.edit_undo().unwrap();
    let restored = state.boundaries[0].raw_data.as_ref().unwrap();
    verify_raw_import_invariants(restored).unwrap();
    assert_eq!(restored.points.points, before_raw.points.points);
    assert_eq!(restored.strings.polylines, before_raw.strings.polylines);

    let _ = fs::remove_dir_all(dir);
}
