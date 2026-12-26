//! Integration tests for Ribbon `Home › Edit` (Design Attributes) and `Home › Draw` (12 CAD tools).
#![allow(clippy::unwrap_used)]

use havex_app::state::{AppState, DrawTool, HvxGrpColdSource, InteractionMode};
use havex_domain::{CadDesignAttributes, CadFillPattern, CadMarkerStyle, MAX_CUSTOM_COLORS};
use havex_geom::Vec3;
use havex_io::{
    inspect_hvxgrp_file, read_hvxgrp_layer_by_name, upsert_layers_into_hvxgrp, HvxGrpLayerInput,
    LayerConflictPolicy, LineTypePattern, RawImportData, SafeWriteOptions,
};
use std::path::PathBuf;

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn utm(dx: f64, dy: f64, z: f64) -> Vec3 {
    Vec3::new(UTM_E + dx, UTM_N + dy, z)
}

fn setup_state_with_editable_cad_layer(tag: &str) -> (AppState, String, PathBuf) {
    let tmp_dir = std::env::temp_dir().join(format!("havex_home_edit_draw_{tag}"));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let grp_path = tmp_dir.join("pit_design.hvxgrp");
    let _ = std::fs::remove_file(&grp_path);

    let mut raw = RawImportData::default();
    raw.ensure_entity_ids();
    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "DRAW_TEST".to_string(),
            data: raw.clone(),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    let index = inspect_hvxgrp_file(&grp_path).unwrap();
    let entry = index.layers[0].clone();

    let mut state = AppState::new();
    let layer_id = state
        .add_cad_layer("pit_design", "DRAW_TEST", raw, Vec::new(), None, None)
        .unwrap();
    if let Some(bnd) = state.boundaries.iter_mut().find(|b| b.id == layer_id) {
        bnd.visible = true;
        bnd.hvxgrp_cold_source = Some(HvxGrpColdSource {
            path: grp_path,
            index,
            entry,
        });
    }
    (state, layer_id, tmp_dir)
}

#[test]
fn draw_requires_editable_layer_and_auto_starts_session() {
    let mut empty = AppState::new();
    assert!(empty.activate_draw_tool(DrawTool::Line).is_err());

    let (mut state, layer_id, tmp_dir) = setup_state_with_editable_cad_layer("auto_start");
    assert!(state.edit.active_layer_id.is_none());
    state.activate_draw_tool(DrawTool::Line).unwrap();
    assert_eq!(
        state.edit.active_layer_id.as_deref(),
        Some(layer_id.as_str())
    );
    assert_eq!(state.interaction_mode, InteractionMode::Draw);
    assert_eq!(state.draw.active_tool, Some(DrawTool::Line));
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn all_12_draw_tools_commit_utm_entities_and_undo_atomically() {
    let (mut state, layer_id, tmp_dir) = setup_state_with_editable_cad_layer("all_12");

    // Configure active Home > Edit attributes to verify inheritance on drawn entities.
    let cyan = [0.20, 0.85, 0.92, 1.0];
    state.apply_home_edit_color(Some(cyan)).unwrap();
    state
        .apply_home_edit_fill_pattern(Some(CadFillPattern::Hatch45))
        .unwrap();
    state
        .apply_home_edit_linetype(Some(LineTypePattern::Dashed))
        .unwrap();
    state.apply_home_edit_lineweight(Some(0.50)).unwrap();
    state
        .apply_home_edit_marker(Some(CadMarkerStyle::Diamond))
        .unwrap();

    // 1. Point (multi-point + finalize)
    state.activate_draw_tool(DrawTool::Point).unwrap();
    assert!(!state.record_draw_point(utm(1.0, 2.0, 100.0)).unwrap());
    assert!(state.finalize_draw_entity().unwrap());

    // 2. Text
    state.activate_draw_tool(DrawTool::Text).unwrap();
    state.draw.params.text_content = "BENCH_100".to_string();
    assert!(state.record_draw_point(utm(5.0, 6.0, 100.0)).unwrap());

    // 3. Line (multi-point + finalize)
    state.activate_draw_tool(DrawTool::Line).unwrap();
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(20.0, 0.0, 50.0)).unwrap());
    state.update_draw_hover(utm(20.0, 10.0, 50.0));
    assert_eq!(state.compute_draw_preview_polylines().len(), 1);
    assert!(state.finalize_draw_entity().unwrap());

    // 4. Polygon (multi-point + finalize)
    state.activate_draw_tool(DrawTool::Polygon).unwrap();
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(10.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(10.0, 10.0, 50.0)).unwrap());
    assert!(state.finalize_draw_entity().unwrap());

    // 5. Rectangle (2 pts)
    state.activate_draw_tool(DrawTool::Rectangle).unwrap();
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(state.record_draw_point(utm(30.0, 20.0, 50.0)).unwrap());

    // 6. Parallelogram (3 pts)
    state.activate_draw_tool(DrawTool::Parallelogram).unwrap();
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(15.0, 0.0, 50.0)).unwrap());
    assert!(state.record_draw_point(utm(20.0, 10.0, 50.0)).unwrap());

    // 7. Arc (3 pts)
    state.activate_draw_tool(DrawTool::Arc).unwrap();
    assert!(!state.record_draw_point(utm(10.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(0.0, 10.0, 55.0)).unwrap());
    assert!(state.record_draw_point(utm(-10.0, 0.0, 60.0)).unwrap());

    // 8. Spline (3 pts + finalize)
    state.activate_draw_tool(DrawTool::Spline).unwrap();
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(10.0, 8.0, 52.0)).unwrap());
    assert!(!state.record_draw_point(utm(20.0, 0.0, 54.0)).unwrap());
    assert!(state.finalize_draw_entity().unwrap());

    // 9. Regular Polygon (2 pts)
    state.activate_draw_tool(DrawTool::RegularPolygon).unwrap();
    state.draw.params.regular_polygon_sides = 5;
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(state.record_draw_point(utm(12.0, 0.0, 50.0)).unwrap());

    // 10. Circle (Center-Radius)
    state.activate_draw_tool(DrawTool::CircleCenter).unwrap();
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(state.record_draw_point(utm(10.0, 0.0, 50.0)).unwrap());

    // 11. Circle (3-Point)
    state.activate_draw_tool(DrawTool::Circle3Pt).unwrap();
    assert!(!state.record_draw_point(utm(10.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(0.0, 10.0, 50.0)).unwrap());
    assert!(state.record_draw_point(utm(-10.0, 0.0, 50.0)).unwrap());

    // 12. Concentric Circles (3 pts -> 2 polylines in ONE EditChangeSet)
    state
        .activate_draw_tool(DrawTool::ConcentricCircles)
        .unwrap();
    assert!(!state.record_draw_point(utm(0.0, 0.0, 50.0)).unwrap());
    assert!(!state.record_draw_point(utm(5.0, 0.0, 50.0)).unwrap());
    assert!(state.record_draw_point(utm(12.0, 0.0, 50.0)).unwrap());

    let raw = state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .and_then(|b| b.raw_data.as_ref())
        .unwrap();
    assert_eq!(raw.points.points.len(), 1);
    assert_eq!(raw.point_colors[0], Some(cyan));
    assert_eq!(raw.point_markers[0], Some(CadMarkerStyle::Diamond));
    assert_eq!(raw.texts.len(), 1);
    assert_eq!(raw.texts[0].text, "BENCH_100");
    // 9 single-polyline tools + 2 polylines from ConcentricCircles = 11 polylines
    assert_eq!(raw.strings.polylines.len(), 11);
    // Open line (index 0) has no fill_pattern; closed polygon (index 1) inherits Hatch45
    assert_eq!(
        raw.polyline_styles[0].as_ref().and_then(|s| s.fill_pattern),
        None
    );
    assert_eq!(
        raw.polyline_styles[1].as_ref().and_then(|s| s.fill_pattern),
        Some(CadFillPattern::Hatch45)
    );
    assert_eq!(
        raw.polyline_styles[1]
            .as_ref()
            .and_then(|s| s.lineweight_mm),
        Some(0.50)
    );

    // Undo Concentric Circles in 1 step removes BOTH circles atomically.
    state.edit_undo().unwrap();
    let raw_after_undo = state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .and_then(|b| b.raw_data.as_ref())
        .unwrap();
    assert_eq!(raw_after_undo.strings.polylines.len(), 9);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn home_edit_custom_colors_limit_defaults_and_hvxgrp_roundtrip() {
    let (mut state, layer_id, setup_tmp) = setup_state_with_editable_cad_layer("roundtrip");

    // Add 50 custom colors -> succeeds; 51st -> rejected.
    for i in 0..MAX_CUSTOM_COLORS {
        let v = (i as f32) / (MAX_CUSTOM_COLORS as f32);
        state.add_custom_color([v, 0.5, 1.0 - v, 1.0]).unwrap();
    }
    assert_eq!(
        state.project_settings.custom_colors.len(),
        MAX_CUSTOM_COLORS
    );
    assert!(state.add_custom_color([1.0, 0.0, 0.0, 1.0]).is_err());

    // Save Default Settings & verify sync + Reset.
    let defaults = CadDesignAttributes {
        color: Some([0.95, 0.25, 0.25, 1.0]),
        fill_pattern: Some(CadFillPattern::CrossHatch),
        linetype_name: Some("Center".to_string()),
        lineweight_mm: Some(0.70),
        marker: Some(CadMarkerStyle::Triangle),
    };
    state.save_default_design_attributes(defaults.clone());
    assert_eq!(state.draw.active_attributes, defaults);

    // Draw a polygon and a point using defaults, then verify .hvxgrp round-trip preserves fill_pattern & point_markers.
    state.activate_draw_tool(DrawTool::Rectangle).unwrap();
    state.record_draw_point(utm(0.0, 0.0, 10.0)).unwrap();
    state.record_draw_point(utm(15.0, 15.0, 10.0)).unwrap();
    state.activate_draw_tool(DrawTool::Point).unwrap();
    state.record_draw_point(utm(7.5, 7.5, 10.0)).unwrap();
    state.finalize_draw_entity().unwrap();

    let raw = state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .and_then(|b| b.raw_data.as_ref())
        .unwrap()
        .clone();

    let tmp_dir = std::env::temp_dir().join("havex_home_edit_draw_roundtrip_test");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let grp_path = tmp_dir.join("test_attrs.hvxgrp");
    let _ = std::fs::remove_file(&grp_path);

    upsert_layers_into_hvxgrp(
        &grp_path,
        &[HvxGrpLayerInput {
            name: "DRAW_TEST".to_string(),
            data: raw,
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    let index = inspect_hvxgrp_file(&grp_path).unwrap();
    let loaded = read_hvxgrp_layer_by_name(&grp_path, &index, "DRAW_TEST").unwrap();
    assert_eq!(
        loaded.polyline_styles[0]
            .as_ref()
            .and_then(|s| s.fill_pattern),
        Some(CadFillPattern::CrossHatch)
    );
    assert_eq!(loaded.point_markers[0], Some(CadMarkerStyle::Triangle));

    let _ = std::fs::remove_file(&grp_path);
    let _ = std::fs::remove_dir(&tmp_dir);
    let _ = std::fs::remove_dir_all(&setup_tmp);
}
