#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice E3: CAD Element Transform & String-Structure Tools
//! (Move, Copy Duplicate, Copy Circular, Rotate, Scale, Continue, Connect, Break At Point,
//! Break Between Points, Subdivide).
//!
//! All tests run headlessly against synthetic temporary directories at large UTM coordinates;
//! `test_data/` is never touched.

use havex_app::state::{
    verify_raw_import_invariants, AppState, EditTool, EditToolPhase, FeedbackLevel,
    InspectedElementKind, InteractionMode, RotateInputMode, ViewportElementRef,
};
use havex_geom::{ConnectEndpoints, Polyline3D, SubdivideMode, TextAnnotation, Vec3};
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
    let dir = std::env::temp_dir().join(format!("havex_e3_edit_{tag}_{pid}_{seq}"));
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

fn make_cad_raw(layer_name: &str, base_z: f64) -> RawImportData {
    let mut raw = RawImportData::default();

    // Point 0
    raw.points
        .points
        .push(Vec3::new(UTM_E + 10.0, UTM_N + 0.0, base_z + 5.0));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(Some([1.0, 0.3, 0.2, 1.0]));

    // Polyline 0: open 3-vertex string (0,0)->(20,0)->(20,10)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            Vec3::new(UTM_E + 20.0, UTM_N, base_z + 2.0),
            Vec3::new(UTM_E + 20.0, UTM_N + 10.0, base_z + 4.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("CREST_A".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.2, 0.8, 0.4, 1.0]),
        lineweight_mm: None,
        linetype_name: Some("Solid".to_string()),
        linetype: Some(LineTypePattern::Solid),
        linetype_scale: None,
        fill_pattern: None,
        annotation: None,
    }));

    // Polyline 1: open 2-vertex string (25,10)->(45,10)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 25.0, UTM_N + 10.0, base_z + 4.0),
            Vec3::new(UTM_E + 45.0, UTM_N + 10.0, base_z + 6.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("CREST_B".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 2: closed 4-vertex square (0,0)-(10,0)-(10,10)-(0,10)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            Vec3::new(UTM_E + 10.0, UTM_N, base_z),
            Vec3::new(UTM_E + 10.0, UTM_N + 10.0, base_z),
            Vec3::new(UTM_E, UTM_N + 10.0, base_z),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("CLOSED_SQ".to_string()),
    });
    raw.polyline_styles.push(None);

    // Text 0
    raw.texts.push(TextAnnotation {
        position: Vec3::new(UTM_E + 10.0, UTM_N + 0.0, base_z + 3.0),
        text: "RL 100".to_string(),
        height: 2.0,
        rotation_deg: 15.0,
        layer: layer_name.to_string(),
        kind: havex_geom::TextKind::Text,
    });

    raw.ensure_entity_ids();
    raw
}

fn setup_two_layer_edit_session(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("e3_design.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_cad_raw("LAYER_A", 100.0),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_cad_raw("LAYER_B", 200.0),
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

    let layer_a_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "LAYER_A")
        .unwrap()
        .id
        .clone();
    let layer_b_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "LAYER_B")
        .unwrap()
        .id
        .clone();

    for id in [&layer_a_id, &layer_b_id] {
        if let Some(b) = state.boundaries.iter_mut().find(|b| b.id == *id) {
            b.visible = true;
            b.display_visible = true;
        }
        state.sync_boundary_layer(id).unwrap();
    }

    state.start_edit_session(&layer_a_id).unwrap();
    (project_dir, state, layer_a_id, layer_b_id)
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

fn select_all_entities_in_layer(state: &mut AppState, layer_id: &str) {
    let raw = raw_for(state, layer_id).clone();
    for &id in &raw.entity_ids.point_ids {
        state
            .element_inspect
            .selected_elements
            .push(ViewportElementRef {
                layer_id: layer_id.to_string(),
                kind: InspectedElementKind::Point,
                element_id: id,
            });
    }
    for (idx, &id) in raw.entity_ids.polyline_ids.iter().enumerate() {
        let kind = if raw.strings.polylines[idx].closed {
            InspectedElementKind::Polygon
        } else {
            InspectedElementKind::Line
        };
        state
            .element_inspect
            .selected_elements
            .push(ViewportElementRef {
                layer_id: layer_id.to_string(),
                kind,
                element_id: id,
            });
    }
    for &id in &raw.entity_ids.text_ids {
        state
            .element_inspect
            .selected_elements
            .push(ViewportElementRef {
                layer_id: layer_id.to_string(),
                kind: InspectedElementKind::Text,
                element_id: id,
            });
    }
}

#[test]
fn move_two_pick_and_delta_utm_single_undo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_layer_edit_session("move");
    let orig_a = raw_for(&state, &layer_a).clone();
    let orig_b = raw_for(&state, &layer_b).clone();

    // Select all in LAYER_A + one point in LAYER_B (must be ignored + WARN).
    select_all_entities_in_layer(&mut state, &layer_a);
    state
        .element_inspect
        .selected_elements
        .push(ViewportElementRef {
            layer_id: layer_b.clone(),
            kind: InspectedElementKind::Point,
            element_id: orig_b.entity_ids.point_ids[0],
        });

    // Interactive 2-pick Move
    state.activate_edit_tool(EditTool::Move).unwrap();
    assert_eq!(state.interaction_mode, InteractionMode::EditTool);
    assert_eq!(state.edit.tool_workflow.phase, EditToolPhase::PickPoints);

    let p1 = Vec3::new(UTM_E, UTM_N, 100.0);
    let p2 = Vec3::new(UTM_E + 12.5, UTM_N - 7.25, 103.5);
    assert!(!state.edit_tool_handle_picked_point(p1).unwrap());
    assert!(state.edit_tool_handle_picked_point(p2).unwrap());

    // Verify UTM geometry moved accurately and LAYER_B untouched + WARN logged
    let moved_a = raw_for(&state, &layer_a);
    verify_raw_import_invariants(moved_a).unwrap();
    assert_vec3_near(
        moved_a.points.points[0],
        Vec3::new(UTM_E + 22.5, UTM_N - 7.25, 108.5),
        EPS,
    );
    assert_vec3_near(
        moved_a.strings.polylines[0].vertices[0],
        Vec3::new(UTM_E + 12.5, UTM_N - 7.25, 103.5),
        EPS,
    );
    assert_vec3_near(
        moved_a.texts[0].position,
        Vec3::new(UTM_E + 22.5, UTM_N - 7.25, 106.5),
        EPS,
    );
    assert_eq!(
        raw_for(&state, &layer_b).points.points,
        orig_b.points.points
    );
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn
                && e.message.contains("outside active edit layer")),
        "expected WARN for ignored elements from other layer"
    );

    // Exactly 1 undo step reverts the entire Move
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).points.points,
        orig_a.points.points
    );
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines[0].vertices,
        orig_a.strings.polylines[0].vertices
    );
    assert_eq!(
        raw_for(&state, &layer_a).texts[0].position,
        orig_a.texts[0].position
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn copy_duplicate_and_circular_create_entities_in_active_layer_with_single_undo() {
    let (dir, mut state, layer_a, _) = setup_two_layer_edit_session("copy");
    let orig_a = raw_for(&state, &layer_a).clone();

    // Select point 0, polyline 0, text 0
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: orig_a.entity_ids.point_ids[0],
        },
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: orig_a.entity_ids.polyline_ids[0],
        },
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Text,
            element_id: orig_a.entity_ids.text_ids[0],
        },
    ];

    // 1) Copy â€º Duplicate (count = 3, step = (5, 2, -1))
    let created = state
        .edit_copy_duplicate_selected(Vec3::new(5.0, 2.0, -1.0), 3)
        .unwrap();
    assert_eq!(created.len(), 9); // 3 entities * 3 copies
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_dup = raw_for(&state, &layer_a);
    verify_raw_import_invariants(after_dup).unwrap();
    assert_eq!(
        after_dup.points.points.len(),
        orig_a.points.points.len() + 3
    );
    assert_eq!(
        after_dup.strings.polylines.len(),
        orig_a.strings.polylines.len() + 3
    );
    assert_eq!(after_dup.texts.len(), orig_a.texts.len() + 3);
    // All newly created entities live in active layer LAYER_A
    assert_eq!(after_dup.points.layers.last().unwrap(), "LAYER_A");
    assert_eq!(after_dup.strings.polylines.last().unwrap().layer, "LAYER_A");
    assert_eq!(after_dup.texts.last().unwrap().layer, "LAYER_A");
    // 3rd copy of point 0 is shifted by 3 * (5, 2, -1) = (15, 6, -3)
    assert_vec3_near(
        after_dup.points.points[3],
        Vec3::new(UTM_E + 25.0, UTM_N + 6.0, 102.0),
        EPS,
    );

    // Single undo removes all 9 copies
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).points.points.len(),
        orig_a.points.points.len()
    );
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines.len(),
        orig_a.strings.polylines.len()
    );
    assert_eq!(raw_for(&state, &layer_a).texts.len(), orig_a.texts.len());

    // 2) Copy â€º Circular (N = 4 around UTM center, 360Â°, rotate_elements = true)
    let center = Vec3::new(UTM_E, UTM_N, 100.0);
    let circ_ids = state
        .edit_copy_circular_selected(center, 4, 360.0, true)
        .unwrap();
    assert_eq!(circ_ids.len(), 9); // 3 entities * (4 - 1) new copies
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_circ = raw_for(&state, &layer_a);
    verify_raw_import_invariants(after_circ).unwrap();
    // Point 0 started at (UTM_E + 10, UTM_N, 105). Copies at 90Â°, 180Â°, 270Â°:
    assert_vec3_near(
        after_circ.points.points[1],
        Vec3::new(UTM_E, UTM_N + 10.0, 105.0),
        EPS,
    );
    assert_vec3_near(
        after_circ.points.points[2],
        Vec3::new(UTM_E - 10.0, UTM_N, 105.0),
        EPS,
    );
    assert_vec3_near(
        after_circ.points.points[3],
        Vec3::new(UTM_E, UTM_N - 10.0, 105.0),
        EPS,
    );
    // Text rotation follows 90Â°, 180Â°, 270Â° from initial 15Â°
    assert!((after_circ.texts[1].rotation_deg - 105.0).abs() <= EPS);
    assert!((after_circ.texts[2].rotation_deg - 195.0).abs() <= EPS);
    assert!((after_circ.texts[3].rotation_deg - 285.0).abs() <= EPS);

    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).points.points.len(),
        orig_a.points.points.len()
    );
    assert_eq!(raw_for(&state, &layer_a).texts.len(), orig_a.texts.len());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rotate_and_scale_utm_preserve_z_and_update_text_attributes() {
    let (dir, mut state, layer_a, _) = setup_two_layer_edit_session("rot_scale");
    let orig_a = raw_for(&state, &layer_a).clone();
    select_all_entities_in_layer(&mut state, &layer_a);

    // 1) Rotate via 2-pick angle mode (+90Â° CCW around (UTM_E, UTM_N, 100))
    state.edit.tool_params.rotate_mode = RotateInputMode::AngleInput;
    state.edit.tool_params.rotate_angle_deg = 90.0;
    state.activate_edit_tool(EditTool::Rotate).unwrap();
    let base = Vec3::new(UTM_E, UTM_N, 100.0);
    assert!(state.edit_tool_handle_picked_point(base).unwrap());

    let rot = raw_for(&state, &layer_a);
    assert_vec3_near(
        rot.points.points[0],
        Vec3::new(UTM_E, UTM_N + 10.0, 105.0), // Z unchanged!
        EPS,
    );
    assert!((rot.texts[0].rotation_deg - 105.0).abs() <= EPS); // 15Â° + 90Â°
    assert!((rot.texts[0].position.z - 103.0).abs() <= EPS);

    // Single undo restores exact pre-rotate state
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    state.edit_undo().unwrap();
    assert_vec3_near(
        raw_for(&state, &layer_a).points.points[0],
        orig_a.points.points[0],
        EPS,
    );
    assert!((raw_for(&state, &layer_a).texts[0].rotation_deg - 15.0).abs() <= EPS);

    // 2) Scale (XY = 2.0, Z = 1.0 default) around (UTM_E, UTM_N, 100.0)
    state.edit_scale_selected(base, 2.0, 1.0).unwrap();
    let sc = raw_for(&state, &layer_a);
    assert_vec3_near(
        sc.points.points[0],
        Vec3::new(UTM_E + 20.0, UTM_N, 105.0), // Z unchanged with scale_z = 1.0
        EPS,
    );
    assert!((sc.texts[0].height - 4.0).abs() <= EPS); // 2.0 * 2.0

    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    state.edit_undo().unwrap();
    assert!((raw_for(&state, &layer_a).texts[0].height - 2.0).abs() <= EPS);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn continue_extends_open_string_and_creates_new_string_or_point_without_selection() {
    let (dir, mut state, layer_a, _) = setup_two_layer_edit_session("continue");
    let orig_a = raw_for(&state, &layer_a).clone();

    // A) Continue waits for click 1 to select nearest open string & end, then clicks add vertices.
    state.activate_edit_tool(EditTool::Continue).unwrap();
    let end_p0 = orig_a.strings.polylines[0]
        .vertices
        .last()
        .copied()
        .unwrap();
    // Click 1 near End of polyline 0 -> selects polyline 0 & End WITHOUT adding a vertex yet
    state
        .edit_tool_handle_picked_point(Vec3::new(end_p0.x + 1.0, end_p0.y, end_p0.z))
        .unwrap();
    assert!(state.edit.tool_workflow.picked_points.is_empty());
    let new_v1 = Vec3::new(UTM_E + 22.0, UTM_N + 15.0, 105.0);
    let new_v2 = Vec3::new(UTM_E + 25.0, UTM_N + 20.0, 106.0);
    let temp_v3 = Vec3::new(UTM_E + 99.0, UTM_N + 99.0, 199.0);
    state.edit_tool_handle_picked_point(new_v1).unwrap();
    state.edit_tool_handle_picked_point(new_v2).unwrap();
    state.edit_tool_handle_picked_point(temp_v3).unwrap();
    // Ctrl+Z during Continue removes ONLY the last drafted point (temp_v3)
    assert!(state.handle_edit_undo_shortcut());
    assert_eq!(state.edit.tool_workflow.picked_points.len(), 2);
    state.edit_tool_confirm_selection().unwrap(); // Enter finishes Continue

    let ext = raw_for(&state, &layer_a);
    assert_eq!(ext.strings.polylines[0].vertices.len(), 5);
    assert_vec3_near(ext.strings.polylines[0].vertices[3], new_v1, EPS);
    assert_vec3_near(ext.strings.polylines[0].vertices[4], new_v2, EPS);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines[0]
            .vertices
            .len(),
        3
    );

    // B) Continue stays active (persistent): click 1 attaches to nearest open string, click 2 adds vertex
    assert_eq!(state.edit.active_tool, EditTool::Continue);
    state.element_inspect.selected_elements.clear();
    let near_end = Vec3::new(end_p0.x + 2.0, end_p0.y + 1.0, end_p0.z + 1.0);
    state.edit_tool_handle_picked_point(end_p0).unwrap();
    state.edit_tool_handle_picked_point(near_end).unwrap();
    state.edit_tool_confirm_selection().unwrap();
    let after_nearest = raw_for(&state, &layer_a);
    verify_raw_import_invariants(after_nearest).unwrap();
    // Never creates new points or new polylines — only extends nearest open string.
    assert_eq!(
        after_nearest.points.points.len(),
        orig_a.points.points.len()
    );
    assert_eq!(
        after_nearest.strings.polylines.len(),
        orig_a.strings.polylines.len()
    );
    assert_eq!(after_nearest.strings.polylines[0].vertices.len(), 4);
    assert_vec3_near(
        after_nearest.strings.polylines[0].vertices[3],
        near_end,
        EPS,
    );
    // Still in Continue mode until Esc!
    assert_eq!(state.edit.active_tool, EditTool::Continue);
    state.cancel_active_edit_tool();
    assert_eq!(state.edit.active_tool, EditTool::None);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn connect_break_and_subdivide_utm_single_undo_and_unsupported_type_warn() {
    let (dir, mut state, layer_a, _) = setup_two_layer_edit_session("struct_ops");
    let orig_a = raw_for(&state, &layer_a).clone();

    // 1) Connect 2 open strings + 1 unsupported Point (ignored + WARN)
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: orig_a.entity_ids.polyline_ids[0],
        },
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: orig_a.entity_ids.polyline_ids[1],
        },
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: orig_a.entity_ids.point_ids[0],
        },
    ];
    let kept_id = state
        .edit_connect_selected(ConnectEndpoints::AutoNearest)
        .unwrap();
    assert_eq!(kept_id, orig_a.entity_ids.polyline_ids[0]);
    let after_conn = raw_for(&state, &layer_a);
    verify_raw_import_invariants(after_conn).unwrap();
    assert_eq!(
        after_conn.strings.polylines.len(),
        orig_a.strings.polylines.len() - 1
    );
    assert_eq!(after_conn.strings.polylines[0].vertices.len(), 5);
    assert_eq!(
        after_conn.strings.polylines[0].string_id.as_deref(),
        Some("CREST_A")
    );
    assert!(state
        .feedback
        .entries()
        .iter()
        .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("unsupported")));

    // Single undo restores both original strings with exact entity_ids
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).entity_ids.polyline_ids,
        orig_a.entity_ids.polyline_ids
    );

    // 2) Break â€º At Point on open string 0 at midpoint (UTM_E + 10, UTM_N, 101)
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: layer_a.clone(),
        kind: InspectedElementKind::Line,
        element_id: orig_a.entity_ids.polyline_ids[0],
    }];
    let broken = state
        .edit_break_at_point_selected(Vec3::new(UTM_E + 10.0, UTM_N, 101.0))
        .unwrap();
    assert_eq!(broken, 1);
    let after_brk = raw_for(&state, &layer_a);
    verify_raw_import_invariants(after_brk).unwrap();
    assert_eq!(
        after_brk.strings.polylines.len(),
        orig_a.strings.polylines.len() + 1
    );
    assert_eq!(after_brk.strings.polylines[0].vertices.len(), 2);
    assert_vec3_near(
        after_brk.strings.polylines[0].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 101.0),
        EPS,
    );
    assert_eq!(
        after_brk.strings.polylines.last().unwrap().vertices.len(),
        3
    );
    assert_eq!(after_brk.strings.polylines.last().unwrap().layer, "LAYER_A");
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines.len(),
        orig_a.strings.polylines.len()
    );

    // 3) Break â€º Between Points on open string 0 between (UTM_E + 5, UTM_N) and (UTM_E + 15, UTM_N)
    state
        .edit_break_between_points_selected(
            Vec3::new(UTM_E + 5.0, UTM_N, 100.0),
            Vec3::new(UTM_E + 15.0, UTM_N, 100.0),
        )
        .unwrap();
    let after_bb = raw_for(&state, &layer_a);
    verify_raw_import_invariants(after_bb).unwrap();
    assert_eq!(
        after_bb.strings.polylines.len(),
        orig_a.strings.polylines.len() + 1
    );
    assert_vec3_near(
        after_bb.strings.polylines[0].vertices[1],
        Vec3::new(UTM_E + 5.0, UTM_N, 100.5),
        EPS,
    );
    assert_vec3_near(
        after_bb.strings.polylines.last().unwrap().vertices[0],
        Vec3::new(UTM_E + 15.0, UTM_N, 101.5),
        EPS,
    );
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines[0].vertices,
        orig_a.strings.polylines[0].vertices
    );

    // 4) Subdivide (MaxLength 6.0 m) on open string 0
    state
        .edit_subdivide_selected(SubdivideMode::MaxLength(6.0))
        .unwrap();
    let after_sub = raw_for(&state, &layer_a);
    verify_raw_import_invariants(after_sub).unwrap();
    for seg in after_sub.strings.polylines[0].vertices.windows(2) {
        let len = (seg[1] - seg[0]).length();
        assert!(len <= 6.0 + EPS, "segment length {len} exceeded 6.0 m");
    }
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines[0]
            .vertices
            .len(),
        orig_a.strings.polylines[0].vertices.len()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn escape_cancels_without_changing_data_and_empty_selection_prompts_then_enter_advances() {
    let (dir, mut state, layer_a, _) = setup_two_layer_edit_session("esc_and_select");
    let orig_a = raw_for(&state, &layer_a).clone();

    // 1) Empty selection -> enters SelectElements phase + INFO prompt in Feedback
    state.element_inspect.selected_elements.clear();
    state.activate_edit_tool(EditTool::Move).unwrap();
    assert_eq!(
        state.edit.tool_workflow.phase,
        EditToolPhase::SelectElements
    );
    assert!(state
        .feedback
        .entries()
        .iter()
        .any(|e| e.level == FeedbackLevel::Info && e.message.contains("Select element")));

    // User selects point 0 and presses Enter -> advances to PickPoints
    state
        .element_inspect
        .selected_elements
        .push(ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: orig_a.entity_ids.point_ids[0],
        });
    state.edit_tool_confirm_selection().unwrap();
    assert_eq!(state.edit.tool_workflow.phase, EditToolPhase::PickPoints);

    // Pick 1st point, then press Esc -> cancels cleanly without modifying data
    state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E, UTM_N, 100.0))
        .unwrap();
    assert!(state.handle_edit_escape_shortcut());
    assert_eq!(state.edit.active_tool, EditTool::None);
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);
    assert!(!state.is_layer_edit_dirty(&layer_a));
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 0);
    assert_eq!(
        raw_for(&state, &layer_a).points.points,
        orig_a.points.points
    );

    // 2) Continue partial picks then Esc -> no entity created
    state.element_inspect.selected_elements.clear();
    state.activate_edit_tool(EditTool::Continue).unwrap();
    state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E + 1.0, UTM_N + 1.0, 100.0))
        .unwrap();
    state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E + 2.0, UTM_N + 2.0, 100.0))
        .unwrap();
    assert!(state.handle_edit_escape_shortcut());
    assert!(!state.is_layer_edit_dirty(&layer_a));
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines.len(),
        orig_a.strings.polylines.len()
    );

    // 3) Session parameters remembered across tool activations
    state.edit.tool_params.subdivide_max_length = 4.25;
    state.activate_edit_tool(EditTool::Subdivide).unwrap();
    state.handle_edit_escape_shortcut();
    assert!((state.edit.tool_params.subdivide_max_length - 4.25).abs() <= EPS);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn closed_break_subdivide_segments_continue_start_and_circular_no_rotate() {
    let (dir, mut state, layer_a, _) = setup_two_layer_edit_session("edge_cases");
    let orig_a = raw_for(&state, &layer_a).clone();

    // 1) Break â€º At Point on closed square (polyline 2) -> opens into 1 open string
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: layer_a.clone(),
        kind: InspectedElementKind::Polygon,
        element_id: orig_a.entity_ids.polyline_ids[2],
    }];
    state
        .edit_break_at_point_selected(Vec3::new(UTM_E + 5.0, UTM_N, 100.0))
        .unwrap();
    let after_open = raw_for(&state, &layer_a);
    assert_eq!(
        after_open.strings.polylines.len(),
        orig_a.strings.polylines.len()
    );
    assert!(!after_open.strings.polylines[2].closed);
    state.edit_undo().unwrap();
    assert!(raw_for(&state, &layer_a).strings.polylines[2].closed);

    // 2) Subdivide â€º SegmentsPerEdge(3) on open polyline 1 (2 vertices -> 4 vertices)
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: layer_a.clone(),
        kind: InspectedElementKind::Line,
        element_id: orig_a.entity_ids.polyline_ids[1],
    }];
    state
        .edit_subdivide_selected(SubdivideMode::SegmentsPerEdge(3))
        .unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines[1]
            .vertices
            .len(),
        4
    );
    state.edit_undo().unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines[1]
            .vertices
            .len(),
        2
    );

    // 3) Continue from Start end (click 1 near vertex[0] selects Start, click 2 adds pre_v)
    state.activate_edit_tool(EditTool::Continue).unwrap();
    let start_p0 = orig_a.strings.polylines[0].vertices[0];
    let pre_v = Vec3::new(UTM_E - 5.0, UTM_N, 99.0);
    state.edit_tool_handle_picked_point(start_p0).unwrap();
    state.edit_tool_handle_picked_point(pre_v).unwrap();
    state.edit_tool_confirm_selection().unwrap();
    assert_vec3_near(
        raw_for(&state, &layer_a).strings.polylines[0].vertices[0],
        pre_v,
        EPS,
    );
    state.edit_undo().unwrap();

    // 4) Copy â€º Circular with rotate_elements = false preserves text rotation
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: layer_a.clone(),
        kind: InspectedElementKind::Text,
        element_id: orig_a.entity_ids.text_ids[0],
    }];
    state
        .edit_copy_circular_selected(Vec3::new(UTM_E, UTM_N, 100.0), 3, 180.0, false)
        .unwrap();
    let after_c = raw_for(&state, &layer_a);
    assert_eq!(after_c.texts.len(), orig_a.texts.len() + 2);
    assert!((after_c.texts[1].rotation_deg - 15.0).abs() <= EPS);
    assert!((after_c.texts[2].rotation_deg - 15.0).abs() <= EPS);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn vertex_group_draw_explode_and_elements_live_preview_workflows() {
    use havex_app::state::{
        DrapeTargetMode, DrawTool, ElementOutputMode, RotateInputMode, ScaleInputMode,
    };
    let (dir, mut state, layer_a, _) = setup_two_layer_edit_session("ux_refinements");
    let orig_a = raw_for(&state, &layer_a).clone();

    // 1. Multi-point Draw Vertex creates a shared vertex group; Break Explode clears group.
    state.activate_draw_tool(DrawTool::Point).unwrap();
    state
        .record_draw_point(Vec3::new(UTM_E + 1.0, UTM_N + 1.0, 100.0))
        .unwrap();
    state
        .record_draw_point(Vec3::new(UTM_E + 2.0, UTM_N + 1.0, 100.0))
        .unwrap();
    assert!(state.finalize_draw_entity().unwrap());
    let after_grp = raw_for(&state, &layer_a);
    assert_eq!(
        after_grp.points.points.len(),
        orig_a.points.points.len() + 2
    );
    let pid1 = after_grp.entity_ids.point_ids[orig_a.points.points.len()];
    let pid2 = after_grp.entity_ids.point_ids[orig_a.points.points.len() + 1];
    let g1 = after_grp
        .entity_metadata(pid1)
        .and_then(|m| m.group.clone());
    let g2 = after_grp
        .entity_metadata(pid2)
        .and_then(|m| m.group.clone());
    assert!(g1.is_some());
    assert_eq!(g1, g2);

    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: pid1,
        },
        ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: pid2,
        },
    ];
    let exploded = state.edit_explode_vertex_groups_selected().unwrap();
    assert_eq!(exploded, 2);
    assert!(raw_for(&state, &layer_a)
        .entity_metadata(pid1)
        .and_then(|m| m.group.as_deref())
        .is_none());

    // 2. Live previews for Rotate (3-pick 3D align) and Scale (3-pick XY-only).
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: layer_a.clone(),
        kind: InspectedElementKind::Line,
        element_id: orig_a.entity_ids.polyline_ids[0],
    }];
    // Verify selection dot cache distinguishes Start and End markers
    state.sync_viewport_selection_overlay();
    assert_eq!(
        state
            .element_inspect
            .selected_dot_cache
            .first()
            .map(|d| d.1),
        Some(havex_app::state::SelectionDotKind::Start)
    );
    assert_eq!(
        state.element_inspect.selected_dot_cache.last().map(|d| d.1),
        Some(havex_app::state::SelectionDotKind::End)
    );

    state.edit.tool_params.rotate_mode = RotateInputMode::TwoPickAngle;
    state.activate_edit_tool(EditTool::Rotate).unwrap();
    // Pick 2 points forming a horizontal hinge axis along +X through (UTM_E, UTM_N, 100)
    assert!(!state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E, UTM_N, 100.0))
        .unwrap());
    assert!(!state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E + 10.0, UTM_N, 100.0))
        .unwrap());
    // Type 90° in dialog and check locked preview works even when cursor moves off viewport (hover=None)
    state.edit.tool_params.rotate_angle_deg = 90.0;
    state.edit.tool_workflow.live_hover_point = None;
    let rot_prev = state.compute_edit_tool_live_preview();
    assert_eq!(rot_prev.polylines.len(), 1);
    assert!(rot_prev
        .hud_label
        .as_deref()
        .unwrap_or("")
        .contains("90.00"));
    // Confirm (Enter/Apply) rotates around +X hinge by +90°: (dx, dy, dz) -> (dx, -dz, +dy)
    state.edit_tool_confirm_selection().unwrap();
    let orig_v2 = orig_a.strings.polylines[0].vertices[2];
    let v2_dx = orig_v2.x - UTM_E;
    let v2_dy = orig_v2.y - UTM_N;
    let v2_dz = orig_v2.z - 100.0;
    assert_vec3_near(
        raw_for(&state, &layer_a).strings.polylines[0].vertices[2],
        Vec3::new(UTM_E + v2_dx, UTM_N - v2_dz, 100.0 + v2_dy),
        1e-6,
    );
    state.edit_undo().unwrap();

    // Scale is XY-only even if scale_z was previously modified
    state.edit.tool_params.scale_z = 3.5;
    state.edit.tool_params.scale_mode = ScaleInputMode::TwoPickLine;
    state.activate_edit_tool(EditTool::Scale).unwrap();
    state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E, UTM_N, 100.0))
        .unwrap();
    state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E + 10.0, UTM_N, 100.0))
        .unwrap();
    state.edit.tool_workflow.live_hover_point = Some(Vec3::new(UTM_E + 20.0, UTM_N, 100.0));
    let scale_prev = state.compute_edit_tool_live_preview();
    assert_eq!(scale_prev.polylines.len(), 1);
    assert!(scale_prev
        .hud_label
        .as_deref()
        .unwrap_or("")
        .contains("2.000"));
    // Commit 3rd pick -> 2x scale in XY, Z preserved
    assert!(state
        .edit_tool_handle_picked_point(Vec3::new(UTM_E + 20.0, UTM_N, 100.0))
        .unwrap());
    let orig_v1 = orig_a.strings.polylines[0].vertices[1];
    assert_vec3_near(
        raw_for(&state, &layer_a).strings.polylines[0].vertices[1],
        Vec3::new(
            UTM_E + (orig_v1.x - UTM_E) * 2.0,
            UTM_N + (orig_v1.y - UTM_N) * 2.0,
            orig_v1.z,
        ),
        EPS,
    );
    state.edit_undo().unwrap();

    // 3. Drape to Elevation + Create New & Project to RL with 45° angle + Create New.
    let pl_count_before = raw_for(&state, &layer_a).strings.polylines.len();
    state.edit.tool_params.drape_target_mode = DrapeTargetMode::Elevation;
    state.edit.tool_params.drape_output_mode = ElementOutputMode::CreateNew;
    state.edit_drape_to_elevation_selected(250.0).unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines.len(),
        pl_count_before + 1
    );
    assert!(
        (raw_for(&state, &layer_a)
            .strings
            .polylines
            .last()
            .unwrap()
            .vertices[0]
            .z
            - 250.0)
            .abs()
            <= EPS
    );

    state.edit.tool_params.project_output_mode = ElementOutputMode::CreateNew;
    state.edit.tool_params.project_angle_deg = 45.0;
    state.edit_project_to_rl_selected(110.0).unwrap();
    assert_eq!(
        raw_for(&state, &layer_a).strings.polylines.len(),
        pl_count_before + 2
    );

    let _ = fs::remove_dir_all(&dir);
}
