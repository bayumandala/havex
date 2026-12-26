#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice SEL3:
//! - `Select Similar` (AND criteria: Object, Colour, Line, Weight, Marker, Group +
//!   3-level Selection Promotion: CurrentLayerOnly / CurrentGroupOrFile / AllVisibleLayers).
//! - Floating `Filter` form: Add (`+`) & Remove (`-`) polarity, `Filter Current Set` vs
//!   `Filter and Add All Elements`, `Pick Element for a Filter`,
//!   `Restore Hidden Elements on Options` & `Show Hidden Elements Matching Options`,
//!   `Save/Load Filter` & `Save/Load Selection` `.hvxspec` (including missing entity/layer `WARN`),
//!   `Selection Colours On/Off`, and non-destructive per-session `Visual Overrides`.

use havex_app::state::{
    AppState, FeedbackLevel, InspectedElementKind, InteractionMode, SelectSimilarCriteria,
    SelectionPromotion, ViewportElementRef, VIEWPORT_SELECTION_OVERLAY_ID,
};
use havex_domain::{
    CadMarkerStyle, FilterCriterionOp, FormSpecEnvelope, FormSpecPayload, SelectionFilterSpec,
    SelectionSetEntry, SelectionSetSpec,
};
use havex_geom::{Polyline3D, Vec2, Vec3};
use havex_io::{
    inspect_hvxgrp_file, read_hvxgrp_layer_by_name, save_form_spec_to_project,
    upsert_layers_into_hvxgrp, CadEntityStyle, EntityMetadata, HvxGrpLayerInput,
    LayerConflictPolicy, LineTypePattern, RawImportData, SafeWriteOptions, PROJECT_GROUP_DIR,
};
use havex_render::LineKind;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;
const VW: f64 = 1280.0;
const VH: f64 = 720.0;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.4, 1.0, 1.0];
const GREEN: [f32; 4] = [0.0, 0.85, 0.25, 1.0];

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_sel3_{tag}_{pid}_{seq}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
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

fn line_style(color: [f32; 4], lt: LineTypePattern, lw_mm: f32) -> CadEntityStyle {
    CadEntityStyle {
        color: Some(color),
        lineweight_mm: Some(lw_mm),
        linetype_name: Some(lt.display_label().to_string()),
        linetype: Some(lt),
        linetype_scale: None,
        fill_pattern: None,
        annotation: None,
    }
}

fn make_meta(name: Option<&str>, group: Option<&str>, custom: &[(&str, &str)]) -> EntityMetadata {
    let mut map = BTreeMap::new();
    for &(k, v) in custom {
        map.insert(k.to_string(), v.to_string());
    }
    EntityMetadata {
        name: name.map(str::to_string),
        group: group.map(str::to_string),
        custom: map,
    }
}

/// Build a project with 2 `.hvxgrp` containers:
/// - `group_alpha.hvxgrp`: `PIT_A1` and `PIT_A2`
/// - `group_beta.hvxgrp`: `PIT_B1`
fn setup_multi_group_project(tag: &str) -> (PathBuf, PathBuf, AppState, String, String, String) {
    let root = unique_temp_dir(tag);
    let group_dir = root.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();

    // --- Layer PIT_A1 (in group_alpha.hvxgrp) ---
    let mut raw_a1 = RawImportData::default();
    // Poly 0: Red, Dashed, 0.35mm, Group="CREST", Name="A1_L1", Seam="S3A"
    raw_a1.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 100.0),
            Vec3::new(UTM_E + 60.0, UTM_N + 10.0, 100.0),
        ],
        closed: false,
        layer: "PIT_A1".to_string(),
        string_id: Some("A1_L1".to_string()),
    });
    raw_a1
        .polyline_styles
        .push(Some(line_style(RED, LineTypePattern::Dashed, 0.35)));

    // Poly 1: Red, Dashed, 0.35mm, Group="CREST", Name="A1_L2", Seam="S3B"
    raw_a1.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 10.0, UTM_N + 25.0, 100.0),
            Vec3::new(UTM_E + 60.0, UTM_N + 25.0, 100.0),
        ],
        closed: false,
        layer: "PIT_A1".to_string(),
        string_id: Some("A1_L2".to_string()),
    });
    raw_a1
        .polyline_styles
        .push(Some(line_style(RED, LineTypePattern::Dashed, 0.35)));

    // Poly 2: Red, Solid, 0.50mm, Group="TOE", Name="A1_L3"
    raw_a1.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 10.0, UTM_N + 40.0, 100.0),
            Vec3::new(UTM_E + 60.0, UTM_N + 40.0, 100.0),
        ],
        closed: false,
        layer: "PIT_A1".to_string(),
        string_id: Some("A1_L3".to_string()),
    });
    raw_a1
        .polyline_styles
        .push(Some(line_style(RED, LineTypePattern::Solid, 0.50)));

    // Poly 3: Blue closed Polygon, Solid, 0.25mm, Group="PIT", Name="A1_POLY"
    raw_a1.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 70.0, UTM_N + 10.0, 100.0),
            Vec3::new(UTM_E + 95.0, UTM_N + 10.0, 100.0),
            Vec3::new(UTM_E + 95.0, UTM_N + 35.0, 100.0),
            Vec3::new(UTM_E + 70.0, UTM_N + 35.0, 100.0),
        ],
        closed: true,
        layer: "PIT_A1".to_string(),
        string_id: Some("A1_POLY".to_string()),
    });
    raw_a1
        .polyline_styles
        .push(Some(line_style(BLUE, LineTypePattern::Solid, 0.25)));

    // Point 0: Green, Triangle marker, Group="SURVEY", Name="PT_1"
    raw_a1
        .points
        .push(Vec3::new(UTM_E + 30.0, UTM_N + 60.0, 105.0), "PIT_A1");
    raw_a1.point_colors.push(Some(GREEN));
    raw_a1.point_markers.push(Some(CadMarkerStyle::Triangle));

    // Point 1: Green, Square marker, Group="SURVEY", Name="PT_2"
    raw_a1
        .points
        .push(Vec3::new(UTM_E + 50.0, UTM_N + 60.0, 105.0), "PIT_A1");
    raw_a1.point_colors.push(Some(GREEN));
    raw_a1.point_markers.push(Some(CadMarkerStyle::Square));

    raw_a1.ensure_entity_ids();
    let a1_p0 = raw_a1.entity_ids.polyline_ids[0];
    let a1_p1 = raw_a1.entity_ids.polyline_ids[1];
    let a1_p2 = raw_a1.entity_ids.polyline_ids[2];
    let a1_p3 = raw_a1.entity_ids.polyline_ids[3];
    let a1_pt0 = raw_a1.entity_ids.point_ids[0];
    let a1_pt1 = raw_a1.entity_ids.point_ids[1];
    raw_a1.set_entity_metadata(
        a1_p0,
        Some(make_meta(Some("A1_L1"), Some("CREST"), &[("Seam", "S3A")])),
    );
    raw_a1.set_entity_metadata(
        a1_p1,
        Some(make_meta(Some("A1_L2"), Some("CREST"), &[("Seam", "S3B")])),
    );
    raw_a1.set_entity_metadata(
        a1_p2,
        Some(make_meta(Some("A1_L3"), Some("TOE"), &[("Seam", "S1")])),
    );
    raw_a1.set_entity_metadata(a1_p3, Some(make_meta(Some("A1_POLY"), Some("PIT"), &[])));
    raw_a1.set_entity_metadata(a1_pt0, Some(make_meta(Some("PT_1"), Some("SURVEY"), &[])));
    raw_a1.set_entity_metadata(a1_pt1, Some(make_meta(Some("PT_2"), Some("SURVEY"), &[])));

    // --- Layer PIT_A2 (same container group_alpha.hvxgrp) ---
    let mut raw_a2 = RawImportData::default();
    // Matches A1_L1 exactly: Red, Dashed, 0.35mm, Group="CREST"
    raw_a2.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 10.0, UTM_N + 80.0, 100.0),
            Vec3::new(UTM_E + 60.0, UTM_N + 80.0, 100.0),
        ],
        closed: false,
        layer: "PIT_A2".to_string(),
        string_id: Some("A2_L1".to_string()),
    });
    raw_a2
        .polyline_styles
        .push(Some(line_style(RED, LineTypePattern::Dashed, 0.35)));
    raw_a2.ensure_entity_ids();
    let a2_p0 = raw_a2.entity_ids.polyline_ids[0];
    raw_a2.set_entity_metadata(
        a2_p0,
        Some(make_meta(Some("A2_L1"), Some("CREST"), &[("Seam", "S3A")])),
    );

    // --- Layer PIT_B1 (different container group_beta.hvxgrp) ---
    let mut raw_b1 = RawImportData::default();
    // Matches A1_L1 attributes in another file/group
    raw_b1.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 10.0, UTM_N + 95.0, 100.0),
            Vec3::new(UTM_E + 60.0, UTM_N + 95.0, 100.0),
        ],
        closed: false,
        layer: "PIT_B1".to_string(),
        string_id: Some("B1_L1".to_string()),
    });
    raw_b1
        .polyline_styles
        .push(Some(line_style(RED, LineTypePattern::Dashed, 0.35)));
    raw_b1.ensure_entity_ids();
    let b1_p0 = raw_b1.entity_ids.polyline_ids[0];
    raw_b1.set_entity_metadata(
        b1_p0,
        Some(make_meta(Some("B1_L1"), Some("CREST"), &[("Seam", "S3A")])),
    );

    let alpha_path = group_dir.join("group_alpha.hvxgrp");
    let beta_path = group_dir.join("group_beta.hvxgrp");

    upsert_layers_into_hvxgrp(
        &alpha_path,
        &[
            HvxGrpLayerInput {
                name: "PIT_A1".to_string(),
                data: raw_a1,
                source_file: None,
                source_sha256: None,
            },
            HvxGrpLayerInput {
                name: "PIT_A2".to_string(),
                data: raw_a2,
                source_file: None,
                source_sha256: None,
            },
        ],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    upsert_layers_into_hvxgrp(
        &beta_path,
        &[HvxGrpLayerInput {
            name: "PIT_B1".to_string(),
            data: raw_b1,
            source_file: None,
            source_sha256: None,
        }],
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

    let a1_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "PIT_A1")
        .unwrap()
        .id
        .clone();
    let a2_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "PIT_A2")
        .unwrap()
        .id
        .clone();
    let b1_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "PIT_B1")
        .unwrap()
        .id
        .clone();

    for id in [&a1_id, &a2_id, &b1_id] {
        if let Some(b) = state.boundaries.iter_mut().find(|b| &b.id == id) {
            b.visible = true;
            b.display_visible = true;
        }
        state.sync_boundary_layer(id).unwrap();
    }
    state.set_top_view_north_up();
    state.fit_camera_to_visible(VW / VH).unwrap();

    (root, alpha_path, state, a1_id, a2_id, b1_id)
}

fn find_poly_ref(state: &AppState, layer_id: &str, string_id: &str) -> ViewportElementRef {
    let layer = state.boundaries.iter().find(|b| b.id == layer_id).unwrap();
    let raw = layer.raw_data.as_ref().unwrap();
    for (idx, poly) in raw.strings.polylines.iter().enumerate() {
        if poly.string_id.as_deref() == Some(string_id) {
            let id = raw.entity_ids.polyline_ids[idx];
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

fn find_point_ref(state: &AppState, layer_id: &str, idx: usize) -> ViewportElementRef {
    let layer = state.boundaries.iter().find(|b| b.id == layer_id).unwrap();
    let raw = layer.raw_data.as_ref().unwrap();
    ViewportElementRef {
        layer_id: layer_id.to_string(),
        kind: InspectedElementKind::Point,
        element_id: raw.entity_ids.point_ids[idx],
    }
}

fn project_world(state: &AppState, world: Vec3) -> Vec2 {
    let (sx, sy) = state
        .project_world_to_screen(world, VW, VH)
        .expect("world point should project onto screen");
    Vec2::new(f64::from(sx), f64::from(sy))
}

#[test]
fn sel3_select_similar_and_criteria_and_three_promotion_levels() {
    let (root, _alpha, mut state, a1_id, a2_id, b1_id) = setup_multi_group_project("similar");

    let a1_l1 = find_poly_ref(&state, &a1_id, "A1_L1");
    let a1_l2 = find_poly_ref(&state, &a1_id, "A1_L2");
    let a1_l3 = find_poly_ref(&state, &a1_id, "A1_L3");
    let a2_l1 = find_poly_ref(&state, &a2_id, "A2_L1");
    let b1_l1 = find_poly_ref(&state, &b1_id, "B1_L1");
    let pt0 = find_point_ref(&state, &a1_id, 0);
    let pt1 = find_point_ref(&state, &a1_id, 1);

    // Empty selection cannot open Select Similar
    assert!(!state.open_select_similar_dialog());

    // 1. CurrentLayerOnly with AND criteria: Object + Colour + Line + Weight + Group
    state.set_selected_elements_with_history(vec![a1_l1.clone()]);
    assert!(state.open_select_similar_dialog());
    let mut criteria = SelectSimilarCriteria {
        like_object: true,
        like_color: true,
        like_line: true,
        like_weight: true,
        like_marker: false,
        like_group: true,
        promotion: SelectionPromotion::CurrentLayerOnly,
    };
    let added = state.apply_select_similar(&criteria).unwrap();
    assert_eq!(added, 1);
    assert!(state.element_inspect.selected_elements.contains(&a1_l1));
    assert!(state.element_inspect.selected_elements.contains(&a1_l2));
    assert!(!state.element_inspect.selected_elements.contains(&a1_l3));
    assert!(!state.element_inspect.selected_elements.contains(&a2_l1));
    assert!(!state.element_inspect.selected_elements.contains(&b1_l1));

    // 2. CurrentGroupOrFile -> adds A2_L1 from same group_alpha.hvxgrp, but NOT B1_L1 from group_beta.hvxgrp
    state.set_selected_elements_with_history(vec![a1_l1.clone()]);
    criteria.promotion = SelectionPromotion::CurrentGroupOrFile;
    let added_grp = state.apply_select_similar(&criteria).unwrap();
    assert_eq!(added_grp, 2);
    assert!(state.element_inspect.selected_elements.contains(&a1_l2));
    assert!(state.element_inspect.selected_elements.contains(&a2_l1));
    assert!(!state.element_inspect.selected_elements.contains(&b1_l1));

    // 3. AllVisibleLayers -> adds A1_L2, A2_L1, AND B1_L1
    state.set_selected_elements_with_history(vec![a1_l1.clone()]);
    criteria.promotion = SelectionPromotion::AllVisibleLayers;
    let added_all = state.apply_select_similar(&criteria).unwrap();
    assert_eq!(added_all, 3);
    assert!(state.element_inspect.selected_elements.contains(&b1_l1));

    // 4. Like Marker differentiates Triangle point from Square point
    state.set_selected_elements_with_history(vec![pt0.clone()]);
    let marker_criteria = SelectSimilarCriteria {
        like_object: true,
        like_color: true,
        like_line: false,
        like_weight: false,
        like_marker: true,
        like_group: true,
        promotion: SelectionPromotion::AllVisibleLayers,
    };
    let added_pt = state.apply_select_similar(&marker_criteria).unwrap();
    assert_eq!(added_pt, 0);
    assert!(!state.element_inspect.selected_elements.contains(&pt1));

    // Without Like Marker, both green SURVEY points match
    let mut no_marker_criteria = marker_criteria;
    no_marker_criteria.like_marker = false;
    let added_pt2 = state.apply_select_similar(&no_marker_criteria).unwrap();
    assert_eq!(added_pt2, 1);
    assert!(state.element_inspect.selected_elements.contains(&pt1));

    cleanup(&root);
}

#[test]
fn sel3_filter_add_remove_current_vs_add_all_pick_and_hidden_ops() {
    let (root, _alpha, mut state, a1_id, a2_id, b1_id) = setup_multi_group_project("filter_ops");

    let a1_l1 = find_poly_ref(&state, &a1_id, "A1_L1");
    let a1_l2 = find_poly_ref(&state, &a1_id, "A1_L2");
    let a1_l3 = find_poly_ref(&state, &a1_id, "A1_L3");
    let a1_poly = find_poly_ref(&state, &a1_id, "A1_POLY");
    let a2_l1 = find_poly_ref(&state, &a2_id, "A2_L1");
    let b1_l1 = find_poly_ref(&state, &b1_id, "B1_L1");

    // 1. Add (+) Line + Layer Wildcard "PIT_A*" + Remove (-) Group "TOE"
    state.clear_viewport_selection();
    state.selection.filter_spec = SelectionFilterSpec {
        object_enabled: true,
        object_op: FilterCriterionOp::Add,
        object_kinds: vec!["Line".to_string()],
        layer_enabled: true,
        layer_op: FilterCriterionOp::Add,
        layer_wildcard: "PIT_A*".to_string(),
        group_enabled: true,
        group_op: FilterCriterionOp::Remove,
        group_pattern: "TOE".to_string(),
        ..SelectionFilterSpec::default()
    };

    // Filter and Add All Elements -> matches A1_L1, A1_L2, A2_L1 (excludes A1_L3 TOE, A1_POLY Polygon, B1_L1 layer)
    let count = state.filter_and_add_all_elements();
    assert_eq!(count, 3);
    assert!(state.element_inspect.selected_elements.contains(&a1_l1));
    assert!(state.element_inspect.selected_elements.contains(&a1_l2));
    assert!(state.element_inspect.selected_elements.contains(&a2_l1));
    assert!(!state.element_inspect.selected_elements.contains(&a1_l3));
    assert!(!state.element_inspect.selected_elements.contains(&a1_poly));
    assert!(!state.element_inspect.selected_elements.contains(&b1_l1));

    // 2. Filter Current Set narrows down with Metadata Seam="S3A" -> keeps A1_L1 & A2_L1, drops A1_L2
    state.selection.filter_spec.metadata_enabled = true;
    state.selection.filter_spec.metadata_op = FilterCriterionOp::Add;
    state.selection.filter_spec.metadata_key = "Seam".to_string();
    state.selection.filter_spec.metadata_pattern = "S3A".to_string();
    let narrowed = state.filter_current_selection();
    assert_eq!(narrowed, 2);
    assert!(state.element_inspect.selected_elements.contains(&a1_l1));
    assert!(state.element_inspect.selected_elements.contains(&a2_l1));
    assert!(!state.element_inspect.selected_elements.contains(&a1_l2));

    // 3. Pick Element for a Filter via screen click on A1_L1 midpoint
    state.start_pick_filter_element_mode();
    assert_eq!(state.interaction_mode, InteractionMode::PickFilterElement);
    let mid_l1 = project_world(&state, Vec3::new(UTM_E + 35.0, UTM_N + 10.0, 100.0));
    let picked = state
        .pick_element_for_filter_at_screen(mid_l1.x, mid_l1.y, VW, VH)
        .unwrap();
    assert_eq!(picked.as_ref(), Some(&a1_l1));
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);
    assert!(state.selection.filter_spec.object_enabled);
    assert_eq!(state.selection.filter_spec.object_kinds, vec!["Line"]);
    assert!(state.selection.filter_spec.linetype_enabled);
    assert_eq!(
        state.selection.filter_spec.linetype_name.as_deref(),
        Some("Dashed")
    );
    assert!(state.selection.filter_spec.layer_enabled);
    assert_eq!(state.selection.filter_spec.layer_wildcard, "PIT_A1");
    assert!(state.selection.filter_spec.group_enabled);
    assert_eq!(state.selection.filter_spec.group_pattern, "CREST");
    assert!(state.selection.filter_spec.metadata_enabled);
    assert_eq!(state.selection.filter_spec.metadata_key, "Seam");
    assert_eq!(state.selection.filter_spec.metadata_pattern, "S3A");

    // 4. Restore/Show Hidden Elements based on Filter Options
    state.set_selected_elements_with_history(vec![a1_l1.clone(), a1_l3.clone(), a1_poly.clone()]);
    assert_eq!(state.hide_selected_elements(), 3);
    assert!(state.selection.is_hidden(&a1_l1));
    assert!(state.selection.is_hidden(&a1_l3));
    assert!(state.selection.is_hidden(&a1_poly));

    // Filter matching only Group="CREST"
    state.clear_filter_spec();
    state.selection.filter_spec.group_enabled = true;
    state.selection.filter_spec.group_op = FilterCriterionOp::Add;
    state.selection.filter_spec.group_pattern = "CREST".to_string();

    // Show Hidden Elements Matching Options -> restores ONLY A1_L1
    let restored_matching = state.show_hidden_elements_matching_filter();
    assert_eq!(restored_matching, 1);
    assert!(!state.selection.is_hidden(&a1_l1));
    assert!(state.selection.is_hidden(&a1_l3));
    assert!(state.selection.is_hidden(&a1_poly));

    // Re-hide A1_L1, then Restore Hidden Elements on Options (non-matching) -> restores A1_L3 & A1_POLY, keeps A1_L1 hidden
    state.set_selected_elements_with_history(vec![a1_l1.clone()]);
    state.hide_selected_elements();
    let restored_non_matching = state.restore_hidden_elements_not_matching_filter();
    assert_eq!(restored_non_matching, 2);
    assert!(state.selection.is_hidden(&a1_l1));
    assert!(!state.selection.is_hidden(&a1_l3));
    assert!(!state.selection.is_hidden(&a1_poly));

    cleanup(&root);
}

#[test]
fn sel3_spec_persistence_selection_colors_and_non_destructive_visual_overrides() {
    let (root, alpha_path, mut state, a1_id, a2_id, _b1_id) =
        setup_multi_group_project("spec_and_overrides");

    let a1_l1 = find_poly_ref(&state, &a1_id, "A1_L1");
    let a2_l1 = find_poly_ref(&state, &a2_id, "A2_L1");

    // 1. Save & Load Filter `.hvxspec`
    let expected_filter = SelectionFilterSpec {
        object_enabled: true,
        object_op: FilterCriterionOp::Add,
        object_kinds: vec!["Line".to_string()],
        layer_enabled: true,
        layer_op: FilterCriterionOp::Add,
        layer_wildcard: "PIT_A*".to_string(),
        name_enabled: true,
        name_op: FilterCriterionOp::Remove,
        name_pattern: "*_L3".to_string(),
        ..SelectionFilterSpec::default()
    };
    state.selection.filter_spec = expected_filter.clone();
    let saved_filter = state.save_filter_spec_to_project("crest_lines").unwrap();
    assert!(saved_filter.exists());

    state.clear_filter_spec();
    assert!(!state.selection.filter_spec.object_enabled);
    state.load_filter_spec_from_project("crest_lines").unwrap();
    assert_eq!(state.selection.filter_spec, expected_filter);

    // 2. Save & Load Selection Set `.hvxspec` + missing entity/layer WARN to Feedback
    state.set_selected_elements_with_history(vec![a1_l1.clone(), a2_l1.clone()]);
    let saved_set = state.save_selection_set_to_project("my_sel_set").unwrap();
    assert!(saved_set.exists());

    state.clear_viewport_selection();
    let (loaded, missing) = state.load_selection_set_from_project("my_sel_set").unwrap();
    assert_eq!(loaded, 2);
    assert_eq!(missing, 0);
    assert_eq!(
        state.element_inspect.selected_elements,
        vec![a1_l1.clone(), a2_l1.clone()]
    );

    // Write a selection set containing 1 valid entity + 1 missing entity + 1 missing layer
    let mixed_set = SelectionSetSpec {
        entries: vec![
            SelectionSetEntry {
                layer_name: "PIT_A1".to_string(),
                kind: "Line".to_string(),
                entity_id: a1_l1.element_id,
            },
            SelectionSetEntry {
                layer_name: "PIT_A1".to_string(),
                kind: "Line".to_string(),
                entity_id: 999_999,
            },
            SelectionSetEntry {
                layer_name: "MISSING_LAYER".to_string(),
                kind: "Point".to_string(),
                entity_id: 1,
            },
        ],
    };
    let mixed_env = FormSpecEnvelope::new(
        "mixed_missing",
        "2026-12-25T15:00:00Z",
        FormSpecPayload::SelectionSet(mixed_set),
    );
    save_form_spec_to_project(&root, &mixed_env).unwrap();

    let fb_before = state.feedback.entries().len();
    let (loaded_mixed, missing_mixed) = state
        .load_selection_set_from_project("mixed_missing")
        .unwrap();
    assert_eq!(loaded_mixed, 1);
    assert_eq!(missing_mixed, 2);
    assert_eq!(state.element_inspect.selected_elements, vec![a1_l1.clone()]);
    let warn_count = state
        .feedback
        .entries()
        .iter()
        .skip(fb_before)
        .filter(|e| e.level == FeedbackLevel::Warn)
        .count();
    assert_eq!(warn_count, 2);

    // 3. Selection Colours On/Off (hides overlay while selection remains active in memory)
    assert!(state.selection.selection_colors_enabled);
    assert!(state
        .line_manager
        .has_renderable_overlay(VIEWPORT_SELECTION_OVERLAY_ID, LineKind::Boundary));
    assert!(!state.element_inspect.selected_dot_cache.is_empty());

    assert!(!state.toggle_selection_colors());
    assert!(!state.selection.selection_colors_enabled);
    assert!(!state
        .line_manager
        .has_renderable_overlay(VIEWPORT_SELECTION_OVERLAY_ID, LineKind::Boundary));
    assert!(state.element_inspect.selected_dot_cache.is_empty());
    assert_eq!(state.element_inspect.selected_elements, vec![a1_l1.clone()]);

    assert!(state.toggle_selection_colors());
    assert!(state
        .line_manager
        .has_renderable_overlay(VIEWPORT_SELECTION_OVERLAY_ID, LineKind::Boundary));

    // 4. Visual Overrides (non-destructive against raw_data and .hvxgrp on disk)
    let raw_style_before = state
        .boundaries
        .iter()
        .find(|b| b.id == a1_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .polyline_styles[0]
        .clone();

    let override_style = CadEntityStyle {
        color: Some([0.95, 0.80, 0.10, 1.0]),
        lineweight_mm: Some(0.75),
        linetype: Some(LineTypePattern::Center),
        linetype_name: Some("Center".to_string()),
        linetype_scale: None,
        fill_pattern: None,
        annotation: None,
    };
    let overridden = state.apply_visual_overrides_to_selection(override_style.clone());
    assert_eq!(overridden, 1);
    assert_eq!(
        state.selection.visual_overrides.get(&a1_l1),
        Some(&override_style)
    );

    // Raw in-memory style and .hvxgrp on disk must remain 100% untouched
    let raw_style_after = state
        .boundaries
        .iter()
        .find(|b| b.id == a1_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .polyline_styles[0]
        .clone();
    assert_eq!(raw_style_before, raw_style_after);

    let disk_idx = inspect_hvxgrp_file(&alpha_path).unwrap();
    let disk_raw = read_hvxgrp_layer_by_name(&alpha_path, &disk_idx, "PIT_A1").unwrap();
    assert_eq!(disk_raw.polyline_styles[0], raw_style_before);

    // Clear Overrides removes session override cleanly
    assert_eq!(state.clear_visual_overrides(true), 1);
    assert!(state.selection.visual_overrides.is_empty());

    cleanup(&root);
}
