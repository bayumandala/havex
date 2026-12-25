#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice E5: Offset & Copy › Parallel UI & state wiring.
//!
//! All tests run headlessly against synthetic temporary directories at large UTM coordinates;
//! `test_data/` is never touched.

use havex_app::state::{
    verify_raw_import_invariants, AppState, EditTool, EditToolPhase, FeedbackLevel,
    InspectedElementKind, InteractionMode, ViewportElementRef,
};
use havex_geom::{OffsetSide, Polyline3D, TextAnnotation, Vec3};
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
    let dir = std::env::temp_dir().join(format!("havex_e5_edit_{tag}_{pid}_{seq}"));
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

fn make_e5_cad_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();

    // Point 0 (non-polyline -> should be ignored with WARN)
    raw.points
        .points
        .push(Vec3::new(UTM_E + 5.0, UTM_N + 5.0, 100.0));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(None);

    // Polyline 0: open horizontal string along +X from (0, 0, 100) to (40, 0, 100)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 100.0),
            Vec3::new(UTM_E + 40.0, UTM_N + 0.0, 100.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("CREST_OPEN".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.9, 0.2, 0.1, 1.0]),
        linetype: Some(LineTypePattern::Dashed),
        ..CadEntityStyle::default()
    }));

    // Polyline 1: closed CCW 20x20 square [0..20] x [10..30] at Z = 120.0
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 0.0, UTM_N + 10.0, 120.0),
            Vec3::new(UTM_E + 20.0, UTM_N + 10.0, 120.0),
            Vec3::new(UTM_E + 20.0, UTM_N + 30.0, 120.0),
            Vec3::new(UTM_E + 0.0, UTM_N + 30.0, 120.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("PIT_LOOP".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.1, 0.8, 0.3, 1.0]),
        linetype: Some(LineTypePattern::Solid),
        ..CadEntityStyle::default()
    }));

    // Text 0 (non-polyline -> should be ignored with WARN)
    raw.texts.push(TextAnnotation {
        position: Vec3::new(UTM_E + 10.0, UTM_N + 20.0, 120.0),
        text: "BENCH".to_string(),
        height: 2.0,
        rotation_deg: 0.0,
        layer: layer_name.to_string(),
        kind: havex_geom::TextKind::Text,
    });

    raw.ensure_entity_ids();
    raw
}

fn setup_e5_edit_session(tag: &str) -> (PathBuf, AppState, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("e5_design.hvxgrp");

    let inputs = vec![HvxGrpLayerInput {
        name: "EDIT_E5".to_string(),
        data: make_e5_cad_raw("EDIT_E5"),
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
        .find(|b| b.name == "EDIT_E5")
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
fn offset_open_and_closed_strings_positive_and_negative_dz_undo_redo() {
    let (dir, mut state, layer_id) = setup_e5_edit_session("offset_open_closed");
    let orig = raw_for(&state, &layer_id).clone();
    let open_id = orig.entity_ids.polyline_ids[0];
    let closed_id = orig.entity_ids.polyline_ids[1];

    // 1. Offset open string Left by 5.0 m, Δz = +3.5 m
    select_entities(
        &mut state,
        vec![ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Line,
            element_id: open_id,
        }],
    );

    let created = state
        .edit_offset_selected(5.0, OffsetSide::Left, 3.5)
        .unwrap();
    assert_eq!(created, 1);

    let after_open = raw_for(&state, &layer_id).clone();
    verify_raw_import_invariants(&after_open).unwrap();
    assert_eq!(after_open.strings.polylines.len(), 3);
    // Original preserved untouched
    assert_eq!(
        after_open.strings.polylines[0].vertices,
        orig.strings.polylines[0].vertices
    );
    // New polyline preserves closed=false, string_id, style, and gets monotonic entity_id
    let new_open = &after_open.strings.polylines[2];
    assert!(!new_open.closed);
    assert_eq!(new_open.string_id.as_deref(), Some("CREST_OPEN"));
    assert_eq!(after_open.polyline_styles[2], orig.polyline_styles[0]);
    assert!(after_open.entity_ids.polyline_ids[2] > closed_id);
    // Left of +X is +Y; Z shifted by +3.5 -> 103.5
    assert_vec3_near(
        new_open.vertices[0],
        Vec3::new(UTM_E + 0.0, UTM_N + 5.0, 103.5),
        EPS,
    );
    assert_vec3_near(
        new_open.vertices[1],
        Vec3::new(UTM_E + 40.0, UTM_N + 5.0, 103.5),
        EPS,
    );

    // Undo removes created entity; Redo restores it bit-exact
    let _ = state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).strings.polylines.len(), 2);
    assert!(!state.edit_can_undo());
    assert!(state.edit_can_redo());

    let _ = state.edit_redo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).strings.polylines.len(), 3);
    assert_eq!(
        raw_for(&state, &layer_id).strings.polylines[2].vertices,
        after_open.strings.polylines[2].vertices
    );

    // 2. Offset closed square Outward by 2.0 m, negative Δz = -10.0 m
    select_entities(
        &mut state,
        vec![ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Polygon,
            element_id: closed_id,
        }],
    );

    let created_closed = state
        .edit_offset_selected(2.0, OffsetSide::Outward, -10.0)
        .unwrap();
    assert_eq!(created_closed, 1);

    let after_closed = raw_for(&state, &layer_id);
    verify_raw_import_invariants(after_closed).unwrap();
    assert_eq!(after_closed.strings.polylines.len(), 4);
    let new_sq = &after_closed.strings.polylines[3];
    assert!(new_sq.closed);
    assert_eq!(new_sq.string_id.as_deref(), Some("PIT_LOOP"));
    assert_eq!(after_closed.polyline_styles[3], orig.polyline_styles[1]);
    // Expanded [0..20]x[10..30] by 2.0 outward -> [-2..22]x[8..32] at Z = 110.0
    assert_vec3_near(
        new_sq.vertices[0],
        Vec3::new(UTM_E - 2.0, UTM_N + 8.0, 110.0),
        EPS,
    );
    assert_vec3_near(
        new_sq.vertices[1],
        Vec3::new(UTM_E + 22.0, UTM_N + 8.0, 110.0),
        EPS,
    );
    assert_vec3_near(
        new_sq.vertices[2],
        Vec3::new(UTM_E + 22.0, UTM_N + 32.0, 110.0),
        EPS,
    );
    assert_vec3_near(
        new_sq.vertices[3],
        Vec3::new(UTM_E - 2.0, UTM_N + 32.0, 110.0),
        EPS,
    );

    // Single undo removes only the closed offset step
    let _ = state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).strings.polylines.len(), 3);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn copy_parallel_fixes_dz_zero_and_commits_single_changeset() {
    let (dir, mut state, layer_id) = setup_e5_edit_session("copy_parallel");
    let orig = raw_for(&state, &layer_id).clone();

    // Set non-zero offset_delta_z to prove Copy › Parallel ignores it and forces Δz = 0.0
    state.edit.tool_params.offset_delta_z = -12.5;
    state.edit.tool_params.parallel_distance = 4.0;
    state.edit.tool_params.parallel_side = OffsetSide::Right;

    select_entities(
        &mut state,
        vec![
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Line,
                element_id: orig.entity_ids.polyline_ids[0],
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Polygon,
                element_id: orig.entity_ids.polyline_ids[1],
            },
        ],
    );

    let created = state
        .edit_copy_parallel_selected(4.0, OffsetSide::Right)
        .unwrap();
    assert_eq!(created, 2);

    let after = raw_for(&state, &layer_id).clone();
    verify_raw_import_invariants(&after).unwrap();
    assert_eq!(after.strings.polylines.len(), 4);

    // Open string offset Right (-Y) by 4.0 m, Z stays exactly 100.0
    let p_open = &after.strings.polylines[2];
    assert_vec3_near(
        p_open.vertices[0],
        Vec3::new(UTM_E + 0.0, UTM_N - 4.0, 100.0),
        EPS,
    );
    assert_vec3_near(
        p_open.vertices[1],
        Vec3::new(UTM_E + 40.0, UTM_N - 4.0, 100.0),
        EPS,
    );
    // Closed string Z stays exactly 120.0
    for &v in &after.strings.polylines[3].vertices {
        assert!((v.z - 120.0).abs() <= EPS);
    }

    // Single undo removes BOTH created polylines in one step
    let _ = state.edit_undo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).strings.polylines.len(), 2);
    assert!(!state.edit_can_undo());

    // Redo restores both
    let _ = state.edit_redo().unwrap();
    assert_eq!(raw_for(&state, &layer_id).strings.polylines.len(), 4);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn interactive_lifecycle_select_confirm_cancel_and_non_polyline_warn() {
    let (dir, mut state, layer_id) = setup_e5_edit_session("lifecycle");
    let orig = raw_for(&state, &layer_id).clone();

    // 1. Activate Offset with empty selection -> enters SelectElements phase
    state.activate_edit_tool(EditTool::Offset).unwrap();
    assert_eq!(state.interaction_mode, InteractionMode::EditTool);
    assert_eq!(state.edit.active_tool, EditTool::Offset);
    assert_eq!(
        state.edit.tool_workflow.phase,
        EditToolPhase::SelectElements
    );

    // 2. Select mixed entities (open polyline + point + text) and press Enter -> advances to PickPoints & warns
    select_entities(
        &mut state,
        vec![
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Line,
                element_id: orig.entity_ids.polyline_ids[0],
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Point,
                element_id: orig.entity_ids.point_ids[0],
            },
            ViewportElementRef {
                layer_id: layer_id.clone(),
                kind: InspectedElementKind::Text,
                element_id: orig.entity_ids.text_ids[0],
            },
        ],
    );
    state.edit_tool_confirm_selection().unwrap();
    assert_eq!(state.edit.tool_workflow.phase, EditToolPhase::PickPoints);
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("ignored 2")),
        "expected WARN in Feedback for ignored Point and Text elements"
    );

    // 3. Cancel via Esc -> leaves data untouched and returns to Navigate
    state.cancel_active_edit_tool();
    assert_eq!(state.edit.active_tool, EditTool::None);
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);
    assert_eq!(raw_for(&state, &layer_id).strings.polylines.len(), 2);
    assert!(!state.edit_can_undo());

    // 4. Activate CopyParallel with existing selection -> goes directly to PickPoints, Enter commits
    state.edit.tool_params.parallel_distance = 3.0;
    state.edit.tool_params.parallel_side = OffsetSide::Left;
    state.edit.tool_params.offset_delta_z = 99.0; // must NOT affect CopyParallel
    state.activate_edit_tool(EditTool::CopyParallel).unwrap();
    assert_eq!(state.edit.tool_workflow.phase, EditToolPhase::PickPoints);

    state.edit_tool_confirm_selection().unwrap();
    assert_eq!(state.edit.active_tool, EditTool::None);
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);

    let after = raw_for(&state, &layer_id);
    assert_eq!(after.strings.polylines.len(), 3);
    assert_vec3_near(
        after.strings.polylines[2].vertices[0],
        Vec3::new(UTM_E + 0.0, UTM_N + 3.0, 100.0),
        EPS,
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn collapsed_inward_offset_returns_error_warns_and_preserves_layer() {
    let (dir, mut state, layer_id) = setup_e5_edit_session("collapsed_inward");
    let orig = raw_for(&state, &layer_id).clone();

    // Closed square is 20x20 -> inward offset of 15.0 m (> half-width 10.0 m) collapses
    select_entities(
        &mut state,
        vec![ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Polygon,
            element_id: orig.entity_ids.polyline_ids[1],
        }],
    );

    let err = state
        .edit_offset_selected(15.0, OffsetSide::Inward, -5.0)
        .unwrap_err();
    assert!(
        err.to_string().contains("skipped"),
        "expected skipped/collapse error message, got: {err}"
    );
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("skipped")),
        "expected WARN in Feedback when inward offset collapses"
    );

    // Layer untouched and no empty changeset committed
    let after = raw_for(&state, &layer_id);
    verify_raw_import_invariants(after).unwrap();
    assert_eq!(after.strings.polylines.len(), orig.strings.polylines.len());
    assert!(!state.edit_can_undo());

    let _ = fs::remove_dir_all(&dir);
}
