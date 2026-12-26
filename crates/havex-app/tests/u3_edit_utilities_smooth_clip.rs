#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice U3 (`docs/specs/edit-utilities.md` â€” Smooth String & Clip to Polygon):
//! - `Smooth String` (tool & `Ctrl+O` empty vs non-empty), `Smooth Approximation`, `Smooth Line Bezier`
//!   (`Update Existing` vs `Create New`, cap `4093`, `Output Control Points` in same `EditChangeSet`,
//!   `> 4093` input skip/reject)
//! - `Clip to Polygon` (`AllElements`, `SelectionSet`, `FenceElements` across `DeleteOutside` /
//!   `DeleteInside` / `KeepBoth` on open strings + closed polygons + points), cross-layer visible
//!   read-only boundary untouched, active-layer boundary excluded, `Text` untouched, bit-exact undo/redo.

use havex_app::state::{
    verify_raw_import_invariants, AppState, EditTool, FeedbackLevel, InspectedElementKind,
    SmoothOutputMode, ViewportElementRef,
};
use havex_geom::{
    clip_point_to_polygon_2d, BoundaryPolygon, ClipPolygonMode, ClipScope, Polyline3D,
    TextAnnotation, Vec2, Vec3, MAX_BEZIER_SMOOTH_VERTICES,
};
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

fn utm2(dx: f64, dy: f64) -> Vec2 {
    Vec2::new(UTM_E + dx, UTM_N + dy)
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_u3_smooth_clip_{tag}_{pid}_{seq}"));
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

fn make_u3_smooth_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    let style_1 = Some(CadEntityStyle {
        color: Some([0.15, 0.75, 0.95, 1.0]),
        linetype: Some(LineTypePattern::Dashed),
        linetype_name: Some("DASHED".to_string()),
        lineweight_mm: Some(0.30),
        linetype_scale: Some(1.0),
        fill_pattern: None,
        annotation: None,
    });

    // 0: 4-vertex open polyline
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 5.0, 12.0),
            utm(20.0, 0.0, 14.0),
            utm(30.0, 8.0, 16.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("SMOOTH_4".to_string()),
    });
    raw.polyline_styles.push(style_1.clone());

    // 1: 500-vertex open polyline (triggers Bezier 4093 cap auto-reduction)
    let long_verts: Vec<Vec3> = (0..500)
        .map(|i| utm(i as f64 * 2.0, (i % 2) as f64, 20.0))
        .collect();
    raw.strings.polylines.push(Polyline3D {
        vertices: long_verts,
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("BEZIER_500".to_string()),
    });
    raw.polyline_styles.push(style_1);

    // 2: 4094-vertex open polyline (> MAX_BEZIER_SMOOTH_VERTICES, must be skipped/rejected)
    let over_verts: Vec<Vec3> = (0..=MAX_BEZIER_SMOOTH_VERTICES)
        .map(|i| utm(i as f64, 50.0, 30.0))
        .collect();
    raw.strings.polylines.push(Polyline3D {
        vertices: over_verts,
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("BEZIER_OVER".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn make_u3_clip_active_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    let style = Some(CadEntityStyle {
        color: Some([0.95, 0.65, 0.15, 1.0]),
        linetype: Some(LineTypePattern::Solid),
        linetype_name: None,
        lineweight_mm: Some(0.25),
        linetype_scale: Some(1.0),
        fill_pattern: None,
        annotation: None,
    });

    // 0: Open string crossing [0..20]x[0..20] boundary along y = 10 from x=-5 to x=25, linear Z=10+x
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![utm(-5.0, 10.0, 5.0), utm(25.0, 10.0, 35.0)],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("CLIP_OPEN".to_string()),
    });
    raw.polyline_styles.push(style.clone());

    // 1: Closed polygon [-5..25]x[-5..25] enclosing the [0..20]x[0..20] boundary
    // (DeleteInside produces >= 2 simple closed rings)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(-5.0, -5.0, 15.0),
            utm(25.0, -5.0, 15.0),
            utm(25.0, 25.0, 15.0),
            utm(-5.0, 25.0, 15.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("CLIP_POLY_OUTER".to_string()),
    });
    raw.polyline_styles.push(style);

    // 2: Open string strictly outside boundary (untouched by FenceElements even in DeleteOutside)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![utm(100.0, 100.0, 50.0), utm(120.0, 100.0, 50.0)],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("CLIP_FAR".to_string()),
    });
    raw.polyline_styles.push(None);

    // 3: Closed boundary polygon INSIDE active layer (for active-layer self-exclusion test)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 0.0, 10.0),
            utm(20.0, 0.0, 10.0),
            utm(20.0, 20.0, 10.0),
            utm(0.0, 20.0, 10.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("ACTIVE_BOUNDARY".to_string()),
    });
    raw.polyline_styles.push(None);

    // Points: inside (10,10) and outside (30,30)
    raw.points.push(utm(10.0, 10.0, 12.0), layer_name);
    raw.point_colors.push(Some([0.2, 0.9, 0.3, 1.0]));
    raw.points.push(utm(30.0, 30.0, 12.0), layer_name);
    raw.point_colors.push(Some([0.9, 0.2, 0.3, 1.0]));

    // Text annotation (must remain untouched by all clip ops)
    raw.texts.push(TextAnnotation {
        position: utm(35.0, 35.0, 12.0),
        text: "PIT_TEXT".to_string(),
        height: 2.5,
        rotation_deg: 0.0,
        layer: layer_name.to_string(),
        kind: Default::default(),
    });

    raw.ensure_entity_ids();
    raw
}

fn make_u3_clip_boundary_layer_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 0.0, 100.0),
            utm(20.0, 0.0, 100.0),
            utm(20.0, 20.0, 100.0),
            utm(0.0, 20.0, 100.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("CROSS_BND".to_string()),
    });
    raw.polyline_styles.push(None);
    raw.ensure_entity_ids();
    raw
}

fn setup_layers(
    tag: &str,
    raw_a: RawImportData,
    raw_b: RawImportData,
) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("utilities_u3.hvxgrp");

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
    assert_eq!(a.points.points.len(), b.points.points.len());
    assert_eq!(a.texts, b.texts);
    assert_eq!(a.polyline_styles, b.polyline_styles);
    assert_eq!(a.point_colors, b.point_colors);
    assert_eq!(a.entity_ids.point_ids, b.entity_ids.point_ids);
    assert_eq!(a.entity_ids.polyline_ids, b.entity_ids.polyline_ids);
    assert_eq!(
        a.entity_ids.mesh_triangle_ids,
        b.entity_ids.mesh_triangle_ids
    );
    assert_eq!(a.entity_ids.text_ids, b.entity_ids.text_ids);
    assert!(a.entity_ids.next_entity_id >= b.entity_ids.next_entity_id);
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
    for (&pa, &pb) in a.points.points.iter().zip(b.points.points.iter()) {
        assert_eq!(pa.x.to_bits(), pb.x.to_bits());
        assert_eq!(pa.y.to_bits(), pb.y.to_bits());
        assert_eq!(pa.z.to_bits(), pb.z.to_bits());
    }
}

#[test]
fn u3_smooth_ctrl_o_approx_update_vs_create_new_and_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_layers(
        "smooth_ctrl_o",
        make_u3_smooth_raw("LAYER_A"),
        make_u3_clip_boundary_layer_raw("LAYER_B"),
    );
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let id0 = before_a.entity_ids.polyline_ids[0];

    // 1. Ctrl+O with empty selection activates UtilitiesSmoothString without mutating.
    assert_eq!(state.trigger_smooth_string_shortcut().unwrap(), 0);
    assert_eq!(state.edit.active_tool, EditTool::UtilitiesSmoothString);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 0);

    // 2. Select polyline 0 and trigger Ctrl+O (UpdateExisting).
    state
        .element_inspect
        .selected_elements
        .push(ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: id0,
        });
    assert_eq!(state.trigger_smooth_string_shortcut().unwrap(), 1);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    let after_smooth = layer_raw(&state, &layer_a).clone();
    assert!(
        after_smooth.strings.polylines[0].vertices.len()
            > before_a.strings.polylines[0].vertices.len()
    );
    assert!(
        after_smooth.strings.polylines[0].vertices[0]
            .distance_3d(before_a.strings.polylines[0].vertices[0])
            < EPS
    );
    assert_eq!(after_smooth.polyline_styles[0], before_a.polyline_styles[0]);

    // 3. Smooth Approximation with CreateNew preserves existing & copies style/string_id.
    state.edit.utilities_tool.smooth_output_mode = SmoothOutputMode::CreateNew;
    state.edit.utilities_tool.smooth_sampling_factor = 5.0;
    assert_eq!(
        state.utilities_smooth_approximation_apply(&[id0]).unwrap(),
        1
    );
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 2);
    let after_approx = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_approx).unwrap();
    assert_eq!(
        after_approx.strings.polylines.len(),
        after_smooth.strings.polylines.len() + 1
    );
    assert_eq!(
        after_approx.polyline_styles.last().unwrap(),
        &before_a.polyline_styles[0]
    );
    assert_eq!(
        after_approx.strings.polylines.last().unwrap().string_id,
        before_a.strings.polylines[0].string_id
    );

    // Undo twice -> exact baseline; redo twice -> exact final state; LAYER_B untouched.
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_smooth);
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    state.edit_redo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_approx);
    assert_raw_bit_exact(layer_raw(&state, &layer_b), &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u3_smooth_bezier_cap_4093_control_points_and_over_limit_reject() {
    let (dir, mut state, layer_a, _layer_b) = setup_layers(
        "smooth_bezier",
        make_u3_smooth_raw("LAYER_A"),
        make_u3_clip_boundary_layer_raw("LAYER_B"),
    );
    let before_a = layer_raw(&state, &layer_a).clone();
    let ids = before_a.entity_ids.polyline_ids.clone();

    state
        .activate_utilities_tool(EditTool::UtilitiesSmoothBezier)
        .unwrap();
    state.edit.utilities_tool.smooth_output_mode = SmoothOutputMode::CreateNew;
    state.edit.utilities_tool.bezier_sample_factor = 6.0;
    state.edit.utilities_tool.bezier_vertex_multiplier = 20;
    state.edit.utilities_tool.bezier_output_control_points = true;

    // Preview returns finite control points.
    let preview_pts = state.utilities_smooth_bezier_preview(&[ids[1]]);
    assert!(!preview_pts.is_empty());
    assert!(preview_pts.iter().all(|p| p.is_finite()));

    // Apply on 500-vertex polyline: caps output <= 4093 (mult=8) & adds Point entities in 1 EditChangeSet.
    let (poly_count, eff_mult) = state.utilities_smooth_bezier_apply(&[ids[1]]).unwrap();
    assert_eq!(poly_count, 1);
    assert_eq!(eff_mult, 8);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_bez = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_bez).unwrap();
    assert_eq!(
        after_bez.strings.polylines.len(),
        before_a.strings.polylines.len() + 1
    );
    assert!(
        after_bez.strings.polylines.last().unwrap().vertices.len() <= MAX_BEZIER_SMOOTH_VERTICES
    );
    assert_eq!(after_bez.points.points.len(), preview_pts.len());
    assert_eq!(
        after_bez.point_colors[0],
        before_a.polyline_styles[1].as_ref().and_then(|s| s.color)
    );

    // Undo removes both new polyline AND added control points bit-exact.
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &after_bez);

    // > 4093 input alone is rejected with WARN without mutating.
    let warn_before = state
        .feedback
        .entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Warn)
        .count();
    assert!(state.utilities_smooth_bezier_apply(&[ids[2]]).is_err());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .filter(|e| e.level == FeedbackLevel::Warn)
            .count()
            > warn_before
    );

    // Mixed [over_limit, valid_4] skips over_limit (WARN) and succeeds on valid_4.
    let (ok_cnt, _) = state
        .utilities_smooth_bezier_apply(&[ids[2], ids[0]])
        .unwrap();
    assert_eq!(ok_cnt, 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u3_clip_to_polygon_scopes_modes_cross_layer_readonly_and_text_safe() {
    let (dir, mut state, layer_a, layer_b) = setup_layers(
        "clip_polygon",
        make_u3_clip_active_raw("LAYER_A"),
        make_u3_clip_boundary_layer_raw("LAYER_B"),
    );
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let a_pl_ids = before_a.entity_ids.polyline_ids.clone();
    let a_pt_ids = before_a.entity_ids.point_ids.clone();
    let bnd_b_id = before_b.entity_ids.polyline_ids[0];

    let bnd_poly = BoundaryPolygon {
        exterior: vec![
            utm2(0.0, 0.0),
            utm2(20.0, 0.0),
            utm2(20.0, 20.0),
            utm2(0.0, 20.0),
        ],
        holes: Vec::new(),
    };

    // Bind cross-layer visible boundary on LAYER_B (non-active, read-only).
    state
        .activate_utilities_tool(EditTool::UtilitiesClipToPolygon)
        .unwrap();
    state
        .utilities_clip_set_boundary(&layer_b, bnd_b_id)
        .unwrap();

    // 1. AllElements + DeleteOutside
    state
        .utilities_clip_apply(ClipScope::AllElements, ClipPolygonMode::DeleteOutside)
        .unwrap();
    let after_del_out = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_del_out).unwrap();
    assert_eq!(after_del_out.texts, before_a.texts);
    assert_eq!(after_del_out.points.points.len(), 1);
    assert!(clip_point_to_polygon_2d(
        after_del_out.points.points[0],
        &bnd_poly,
        ClipPolygonMode::DeleteOutside
    ));
    // Open string clipped to [0..20] with linear Z = 10 + x
    let clipped_open = &after_del_out.strings.polylines[0];
    assert!(clipped_open.vertices[0].distance_3d(utm(0.0, 10.0, 10.0)) < EPS);
    assert!(clipped_open.vertices[1].distance_3d(utm(20.0, 10.0, 30.0)) < EPS);
    // LAYER_B untouched
    assert!(state.edit_stack_for_layer(&layer_b).is_none());
    assert_raw_bit_exact(layer_raw(&state, &layer_b), &before_b);
    // Undo restores bit-exact
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    // 2. AllElements + DeleteInside (outer enclosing polygon splits into >= 2 simple rings)
    state
        .utilities_clip_apply(ClipScope::AllElements, ClipPolygonMode::DeleteInside)
        .unwrap();
    let after_del_in = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_del_in).unwrap();
    assert_eq!(after_del_in.texts, before_a.texts);
    assert_eq!(after_del_in.points.points.len(), 1);
    assert!(clip_point_to_polygon_2d(
        after_del_in.points.points[0],
        &bnd_poly,
        ClipPolygonMode::DeleteInside
    ));
    assert!(after_del_in.strings.polylines.len() > before_a.strings.polylines.len());
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    // 3. AllElements + KeepBoth
    state
        .utilities_clip_apply(ClipScope::AllElements, ClipPolygonMode::KeepBoth)
        .unwrap();
    let after_keep_both = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_keep_both).unwrap();
    assert_eq!(after_keep_both.texts, before_a.texts);
    assert_eq!(after_keep_both.points.points.len(), 2);
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    // 4. SelectionSet: select only CLIP_OPEN + inside point -> far/other entities untouched
    state.element_inspect.selected_elements.clear();
    state
        .element_inspect
        .selected_elements
        .push(ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: a_pl_ids[0],
        });
    state
        .element_inspect
        .selected_elements
        .push(ViewportElementRef {
            layer_id: layer_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: a_pt_ids[0],
        });
    let sel_affected = state
        .utilities_clip_apply(ClipScope::SelectionSet, ClipPolygonMode::DeleteInside)
        .unwrap();
    assert_eq!(sel_affected, 2);
    let after_sel = layer_raw(&state, &layer_a).clone();
    assert_eq!(
        after_sel.strings.polylines[1],
        before_a.strings.polylines[1]
    );
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    // 5. FenceElements + DeleteOutside: outside CLIP_FAR & outside point remain untouched
    state
        .utilities_clip_apply(ClipScope::FenceElements, ClipPolygonMode::DeleteOutside)
        .unwrap();
    let after_fence = layer_raw(&state, &layer_a).clone();
    assert_eq!(after_fence.points.points.len(), 2);
    assert!(after_fence
        .strings
        .polylines
        .iter()
        .any(|p| p.string_id.as_deref() == Some("CLIP_FAR")));
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    // 6. Boundary living inside active layer (a_pl_ids[3]) is excluded in AllElements
    state
        .utilities_clip_set_boundary(&layer_a, a_pl_ids[3])
        .unwrap();
    state
        .utilities_clip_apply(ClipScope::AllElements, ClipPolygonMode::DeleteOutside)
        .unwrap();
    let after_self_bnd = layer_raw(&state, &layer_a).clone();
    assert!(after_self_bnd
        .strings
        .polylines
        .iter()
        .any(|p| p.string_id.as_deref() == Some("ACTIVE_BOUNDARY")));
    state.edit_undo().unwrap();
    assert_raw_bit_exact(layer_raw(&state, &layer_a), &before_a);

    let _ = fs::remove_dir_all(&dir);
}
