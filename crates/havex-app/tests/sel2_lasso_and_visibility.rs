#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice SEL2:
//! - `Lasso Selection` (with `Minimum Deviation` filter), `Polygon Fence`,
//!   `Polygon Element Fence` (world XY UTM `f64`), global `Inside`/`Crossing` toggle
//!   (including normal drag box), `Clear Selection`, and `Revert to Last Selection`.
//! - Non-destructive per-session `hidden_elements`, `Hide`, `Show` (isolate),
//!   `Pick Visible` (gray ghost overlay `__havex_hidden_ghost_overlay__`, restore 1 element),
//!   `All Visible`, `Hide Layer`, and `Remove Layer` (including Edit Session dirty guard).

use havex_app::state::{
    AppState, FeedbackLevel, InspectedElementKind, InteractionMode, LassoPointMode,
    PendingDirtyAction, PickBoxMode, ViewportElementRef, HIDDEN_GHOST_OVERLAY_ID,
};
use havex_geom::{FenceMatchMode, Polyline3D, Vec2, Vec3};
use havex_io::{
    upsert_layers_into_hvxgrp, HvxGrpLayerInput, LayerConflictPolicy, RawImportData,
    SafeWriteOptions, PROJECT_GROUP_DIR,
};
use havex_render::LineKind;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;
const VW: f64 = 1280.0;
const VH: f64 = 720.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_sel2_{tag}_{pid}_{seq}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn poll_until_idle(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while state.worker.is_busy() {
        let _ = state.poll_worker(VW / VH);
        assert!(Instant::now() < deadline, "background worker timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = state.poll_worker(VW / VH);
}

fn make_selection_scene_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();

    // Point 1 (inside fence): (UTM_E + 25, UTM_N + 25, 10)
    raw.points
        .points
        .push(Vec3::new(UTM_E + 25.0, UTM_N + 25.0, 10.0));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(None);

    // Point 2 (outside fence): (UTM_E + 140, UTM_N + 25, 10)
    raw.points
        .points
        .push(Vec3::new(UTM_E + 140.0, UTM_N + 25.0, 10.0));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(None);

    // Polyline 1 (completely inside [0..100]x[0..100]): (20,20) -> (80,20)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 20.0, UTM_N + 20.0, 10.0),
            Vec3::new(UTM_E + 80.0, UTM_N + 20.0, 10.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("LINE_IN".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 2 (crossing right edge x=100): (60,50) -> (140,50)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 60.0, UTM_N + 50.0, 10.0),
            Vec3::new(UTM_E + 140.0, UTM_N + 50.0, 10.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("LINE_CROSS".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 3 (closed fence polygon [0..100]x[0..100])
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, 10.0),
            Vec3::new(UTM_E + 100.0, UTM_N, 10.0),
            Vec3::new(UTM_E + 100.0, UTM_N + 100.0, 10.0),
            Vec3::new(UTM_E, UTM_N + 100.0, 10.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("FENCE_POLY".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 4 (completely outside): (160,10) -> (190,10)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 160.0, UTM_N + 10.0, 10.0),
            Vec3::new(UTM_E + 190.0, UTM_N + 10.0, 10.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("LINE_OUT".to_string()),
    });
    raw.polyline_styles.push(None);

    raw
}

fn make_second_layer_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 10.0, UTM_N + 80.0, 10.0),
            Vec3::new(UTM_E + 40.0, UTM_N + 80.0, 10.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("LAYER2_LINE".to_string()),
    });
    raw.polyline_styles.push(None);
    raw
}

fn setup_project_with_two_cad_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let root = unique_temp_dir(tag);
    let group_dir = root.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("sel2_design.hvxgrp");

    let layer_a_raw = make_selection_scene_raw("LAYER_A");
    let layer_b_raw = make_second_layer_raw("LAYER_B");
    upsert_layers_into_hvxgrp(
        &hvxgrp_path,
        &[
            HvxGrpLayerInput {
                name: "LAYER_A".to_string(),
                data: layer_a_raw,
                source_file: None,
                source_sha256: None,
            },
            HvxGrpLayerInput {
                name: "LAYER_B".to_string(),
                data: layer_b_raw,
                source_file: None,
                source_sha256: None,
            },
        ],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let mut state = AppState::new();
    state.open_project_folder(root.clone());
    assert!(state.confirm_initialize_project_folder());
    poll_until_idle(&mut state);
    state.dispatch_save_project(root.clone());
    poll_until_idle(&mut state);
    state.open_project_folder(root.clone());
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

    // Ensure both layers are displayed and fit top-down plan view so screen projection is crisp.
    for id in [&layer_a_id, &layer_b_id] {
        if let Some(b) = state.boundaries.iter_mut().find(|b| &b.id == id) {
            b.visible = true;
            b.display_visible = true;
        }
        state.sync_boundary_layer(id).unwrap();
    }
    state.set_top_view_north_up();
    state.fit_camera_to_visible(VW / VH).unwrap();

    (root, state, layer_a_id, layer_b_id)
}

fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

fn project_world(state: &AppState, world: Vec3) -> Vec2 {
    let (sx, sy) = state
        .project_world_to_screen(world, VW, VH)
        .expect("world point should project onto screen");
    Vec2::new(f64::from(sx), f64::from(sy))
}

fn find_poly_ref(state: &AppState, layer_id: &str, string_id: &str) -> ViewportElementRef {
    let layer = state.boundaries.iter().find(|b| b.id == layer_id).unwrap();
    let raw = layer.raw_data.as_ref().unwrap();
    for (idx, poly) in raw.strings.polylines.iter().enumerate() {
        if poly.string_id.as_deref() == Some(string_id) {
            let id = raw
                .entity_ids
                .polyline_ids
                .get(idx)
                .copied()
                .filter(|&v| v > 0)
                .unwrap_or((idx + 1) as u64);
            let kind = if poly.closed {
                InspectedElementKind::Polygon
            } else {
                InspectedElementKind::Line
            };
            return ViewportElementRef {
                layer_id: layer_id.to_string(),
                kind,
                element_id: id,
            };
        }
    }
    panic!("polyline {string_id} not found in {layer_id}");
}

#[test]
fn sel2_lasso_polygon_fence_element_fence_inside_crossing_and_revert() {
    let (root, mut state, layer_a_id, _layer_b_id) = setup_project_with_two_cad_layers("fences");

    let line_in = find_poly_ref(&state, &layer_a_id, "LINE_IN");
    let line_cross = find_poly_ref(&state, &layer_a_id, "LINE_CROSS");
    let fence_poly = find_poly_ref(&state, &layer_a_id, "FENCE_POLY");
    let line_out = find_poly_ref(&state, &layer_a_id, "LINE_OUT");

    // 1. Polygon Element Fence in world XY (UTM) with Inside=ON, Crossing=OFF
    state.selection.fence_mode = FenceMatchMode::new(true, false);
    let count_inside = state
        .apply_polygon_element_fence_by_ref(&fence_poly, false, false)
        .unwrap();
    assert!(count_inside >= 2);
    assert!(state.element_inspect.selected_elements.contains(&line_in));
    assert!(!state
        .element_inspect
        .selected_elements
        .contains(&line_cross));
    assert!(!state
        .element_inspect
        .selected_elements
        .contains(&fence_poly));
    assert!(!state.element_inspect.selected_elements.contains(&line_out));

    // 2. Toggle Crossing=ON, Inside=OFF -> only crossing line matches (not completely-inside line)
    let prev_sel = state.element_inspect.selected_elements.clone();
    state.selection.fence_mode = FenceMatchMode::new(false, true);
    state
        .apply_polygon_element_fence_by_ref(&fence_poly, false, false)
        .unwrap();
    assert!(state
        .element_inspect
        .selected_elements
        .contains(&line_cross));
    assert!(!state.element_inspect.selected_elements.contains(&line_in));
    assert_eq!(state.selection.last_selection, prev_sel);

    // 3. Revert to Last Selection restores the previous Inside-only selection set
    state.revert_to_last_selection();
    assert_eq!(state.element_inspect.selected_elements, prev_sel);

    // 4. Screen-space Polygon Fence around [10..90]x[10..60] with Inside=ON, Crossing=ON
    state.selection.fence_mode = FenceMatchMode::new(true, true);
    let fence_screen = vec![
        project_world(&state, Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 10.0)),
        project_world(&state, Vec3::new(UTM_E + 90.0, UTM_N + 10.0, 10.0)),
        project_world(&state, Vec3::new(UTM_E + 90.0, UTM_N + 60.0, 10.0)),
        project_world(&state, Vec3::new(UTM_E + 10.0, UTM_N + 60.0, 10.0)),
    ];
    state
        .apply_polygon_fence_screen_f64(&fence_screen, VW, VH, false, false)
        .unwrap();
    assert!(state.element_inspect.selected_elements.contains(&line_in));
    assert!(state
        .element_inspect
        .selected_elements
        .contains(&line_cross));
    assert!(!state.element_inspect.selected_elements.contains(&line_out));

    // 5. Screen-space Lasso Selection with FilterPolygon + Minimum Deviation
    // Insert collinear/near-collinear intermediate points along the same rectangle edges.
    let mut dense_lasso = Vec::new();
    for i in 0..fence_screen.len() {
        let a = fence_screen[i];
        let b = fence_screen[(i + 1) % fence_screen.len()];
        dense_lasso.push(a);
        for step in 1..=4 {
            let t = f64::from(step) / 5.0;
            dense_lasso.push(Vec2::new(
                a.x + (b.x - a.x) * t + 0.25,
                a.y + (b.y - a.y) * t + 0.25,
            ));
        }
    }
    state.selection.lasso_settings.point_mode = LassoPointMode::FilterPolygon;
    state.selection.lasso_settings.min_deviation = 2.0;
    state.selection.fence_mode = FenceMatchMode::new(true, false);
    let (lasso_selected, effective_pts) = state
        .apply_lasso_screen_f64(&dense_lasso, VW, VH, false, false)
        .unwrap();
    assert!(
        effective_pts < dense_lasso.len(),
        "Minimum Deviation filter must simplify collinear points ({effective_pts} vs {})",
        dense_lasso.len()
    );
    assert!(lasso_selected >= 2);
    assert!(state.element_inspect.selected_elements.contains(&line_in));
    assert!(!state
        .element_inspect
        .selected_elements
        .contains(&line_cross));

    // 6. Normal drag box selection respects global Inside/Crossing toggle
    state.clear_viewport_selection();
    assert!(state.element_inspect.selected_elements.is_empty());
    let p_min = project_world(&state, Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 10.0));
    let p_max = project_world(&state, Vec3::new(UTM_E + 90.0, UTM_N + 60.0, 10.0));
    state.selection.fence_mode = FenceMatchMode::new(true, false);
    state
        .apply_normal_select_box_screen_f64(
            p_min.x,
            p_min.y,
            p_max.x,
            p_max.y,
            VW,
            VH,
            PickBoxMode::Add,
        )
        .unwrap();
    assert!(state.element_inspect.selected_elements.contains(&line_in));
    assert!(!state
        .element_inspect
        .selected_elements
        .contains(&line_cross));

    // Clear Selection saves history, Revert restores it
    let before_clear = state.element_inspect.selected_elements.clone();
    state.clear_viewport_selection();
    assert!(state.element_inspect.selected_elements.is_empty());
    state.revert_to_last_selection();
    assert_eq!(state.element_inspect.selected_elements, before_clear);

    cleanup(&root);
}

#[test]
fn sel2_hide_show_pick_visible_all_visible_and_layer_ops() {
    let (root, mut state, layer_a_id, layer_b_id) = setup_project_with_two_cad_layers("visibility");

    let line_in = find_poly_ref(&state, &layer_a_id, "LINE_IN");
    let line_cross = find_poly_ref(&state, &layer_a_id, "LINE_CROSS");
    let line_out = find_poly_ref(&state, &layer_a_id, "LINE_OUT");
    let layer_b_line = find_poly_ref(&state, &layer_b_id, "LAYER2_LINE");

    // 1. Hide selected elements -> moved to hidden_elements, cleared from selected_elements, skipped by picking
    state.set_selected_elements_with_history(vec![line_in.clone(), line_out.clone()]);
    let hid = state.hide_selected_elements();
    assert_eq!(hid, 2);
    assert!(state.element_inspect.selected_elements.is_empty());
    assert!(state.selection.is_hidden(&line_in));
    assert!(state.selection.is_hidden(&line_out));

    // Normal click on hidden LINE_IN midpoint should NOT pick it
    let mid_in = project_world(&state, Vec3::new(UTM_E + 50.0, UTM_N + 20.0, 10.0));
    state
        .select_element_at_screen(mid_in.x, mid_in.y, VW, VH, false, false)
        .unwrap();
    assert!(!state.element_inspect.selected_elements.contains(&line_in));

    // 2. Pick Visible -> renders gray ghost overlay, clicking 1 hidden element restores only that element
    state.start_pick_visible_mode();
    assert_eq!(state.interaction_mode, InteractionMode::PickVisible);
    assert!(state
        .line_manager
        .has_renderable_overlay(HIDDEN_GHOST_OVERLAY_ID, LineKind::Boundary));

    let restored = state
        .pick_visible_element_at_screen(mid_in.x, mid_in.y, VW, VH)
        .unwrap();
    assert_eq!(restored.as_ref(), Some(&line_in));
    assert!(!state.selection.is_hidden(&line_in));
    assert!(state.selection.is_hidden(&line_out));

    // Exit Pick Visible clears ghost overlay while keeping remaining hidden elements hidden
    state.cancel_selection_mode();
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);
    assert!(!state
        .line_manager
        .has_renderable_overlay(HIDDEN_GHOST_OVERLAY_ID, LineKind::Boundary));
    assert!(state.selection.is_hidden(&line_out));

    // 3. All Visible clears hidden_elements
    let restored_count = state.all_visible_elements();
    assert_eq!(restored_count, 1);
    assert!(state.selection.hidden_elements.is_empty());

    // 4. Show (isolate) with empty selection does nothing & logs INFO
    state.clear_viewport_selection();
    let before_fb = state.feedback.entries().len();
    assert_eq!(state.show_only_selected_elements(), 0);
    assert!(state.selection.hidden_elements.is_empty());
    assert!(state.feedback.entries().len() > before_fb);
    assert_eq!(
        state.feedback.entries().back().unwrap().level,
        FeedbackLevel::Info
    );

    // 5. Show (isolate) with 1 selected element hides all other visible CAD elements
    state.set_selected_elements_with_history(vec![line_cross.clone()]);
    let newly_hidden = state.show_only_selected_elements();
    assert!(newly_hidden >= 4);
    assert!(!state.selection.is_hidden(&line_cross));
    assert!(state.selection.is_hidden(&line_in));
    assert!(state.selection.is_hidden(&layer_b_line));

    state.all_visible_elements();
    assert!(state.selection.hidden_elements.is_empty());

    // 6. Hide Layer from selection
    state.set_selected_elements_with_history(vec![layer_b_line.clone()]);
    let hid_layers = state.hide_layer_from_selection_or_pick().unwrap();
    assert_eq!(hid_layers, 1);
    assert!(
        !state
            .boundaries
            .iter()
            .find(|b| b.id == layer_b_id)
            .unwrap()
            .visible
    );

    // Re-show layer B and test Remove Layer (clean layer unloads immediately)
    state
        .boundaries
        .iter_mut()
        .find(|b| b.id == layer_b_id)
        .unwrap()
        .visible = true;
    state.sync_boundary_layer(&layer_b_id).unwrap();
    state.set_selected_elements_with_history(vec![layer_b_line]);
    let removed = state.remove_layer_from_selection_or_pick().unwrap();
    assert_eq!(removed, 1);
    assert!(state.boundaries.iter().all(|b| b.id != layer_b_id));

    // 7. Remove Layer dirty guard in Edit Session: must open EditDirtyConfirmModal
    state.start_edit_session(&layer_a_id).unwrap();
    state.set_selected_elements_with_history(vec![line_out]);
    state.edit_delete_selected().unwrap();
    assert!(state.is_layer_edit_dirty(&layer_a_id));

    let unloaded_now = state.request_remove_boundary_layer(&layer_a_id).unwrap();
    assert!(
        !unloaded_now,
        "dirty layer must not unload without confirmation"
    );
    let modal = state
        .edit
        .dirty_confirm_modal
        .as_ref()
        .expect("dirty confirmation modal should open");
    assert_eq!(
        modal.action,
        PendingDirtyAction::RemoveLayer(layer_a_id.clone())
    );
    assert!(state.boundaries.iter().any(|b| b.id == layer_a_id));

    // Cancel keeps layer loaded & dirty
    state.cancel_dirty_confirm_modal();
    assert!(state.edit.dirty_confirm_modal.is_none());
    assert!(state.boundaries.iter().any(|b| b.id == layer_a_id));

    // Trigger again and choose Discard -> discards edits and unloads layer
    assert!(!state.request_remove_boundary_layer(&layer_a_id).unwrap());
    state.resolve_dirty_confirm_discard().unwrap();
    assert!(state.boundaries.iter().all(|b| b.id != layer_a_id));
    assert!(!state.is_edit_session_active());

    cleanup(&root);
}
