#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice S3 (`docs/specs/edit-segments.md`):
//! - `Segments â€º Intersect & Trim` on 2 different elements with `Z1` and after `Space Bar`
//!   toggle (`Z2`), including virtual extensions, live preview, active-layer isolation, and
//!   1 `EditChangeSet` + bit-exact undo/redo.
//! - `Segments â€º Intersect & Trim` + `Connect Intersected Segments` (merge 2 -> 1 open string
//!   inheriting element 1's attributes in 1 `EditChangeSet`; undo restores both elements with
//!   exact `entity_id`, `string_id`, and `CadEntityStyle`).
//! - `Segments â€º Intersect & Trim` on 2 distinct segments of the same element + undo/redo.
//! - Parallel / collinear segments rejected cleanly with `FeedbackLevel::Warn` without
//!   modifying layer geometry or undo stack.

use havex_app::state::{AppState, EditTool, FeedbackLevel, SegmentIntersectPhase};
use havex_geom::{Polyline3D, Vec3};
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

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_s3_segments_{tag}_{pid}_{seq}"));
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

fn s3_layer_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    let style_1 = Some(CadEntityStyle {
        color: Some([0.95, 0.25, 0.15, 1.0]),
        linetype: Some(LineTypePattern::Dashed),
        linetype_name: Some("DASHED".to_string()),
        lineweight_mm: Some(0.40),
        linetype_scale: Some(1.25),
        fill_pattern: None,
        annotation: None,
    });
    let style_2 = Some(CadEntityStyle {
        color: Some([0.20, 0.65, 0.95, 1.0]),
        linetype: Some(LineTypePattern::Dotted),
        linetype_name: Some("DOTTED".to_string()),
        lineweight_mm: Some(0.25),
        linetype_scale: Some(2.0),
        fill_pattern: None,
        annotation: None,
    });

    // Polyline 0: Horizontal line East from (0, 0, 100) -> (20, 0, 120)
    // At X = 10 (t = 0.5): Z1 = 110.0 m.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, 100.0),
            Vec3::new(UTM_E + 20.0, UTM_N, 120.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_EAST".to_string()),
    });
    raw.polyline_styles.push(style_1);

    // Polyline 1: Vertical line North from (10, -10, 200) -> (10, 10, 240)
    // At Y = 0 (t = 0.5): Z2 = 220.0 m.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 10.0, UTM_N - 10.0, 200.0),
            Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 240.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_NORTH".to_string()),
    });
    raw.polyline_styles.push(style_2);

    // Polyline 2: Parallel to Polyline 0 (East from (0, 15, 100) -> (20, 15, 100))
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N + 15.0, 100.0),
            Vec3::new(UTM_E + 20.0, UTM_N + 15.0, 100.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_PARALLEL".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 3: Self-intersecting 4-vertex open string (bowtie / loop)
    // seg 0: (100, 0, 100) -> (110, 10, 110)   [at (105, 5), t1 = 0.5, Z1 = 105.0]
    // seg 1: (110, 10, 110) -> (110, 0, 115)
    // seg 2: (110, 0, 115) -> (100, 10, 125)   [at (105, 5), t2 = 0.5, Z2 = 120.0]
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 100.0, UTM_N, 100.0),
            Vec3::new(UTM_E + 110.0, UTM_N + 10.0, 110.0),
            Vec3::new(UTM_E + 110.0, UTM_N, 115.0),
            Vec3::new(UTM_E + 100.0, UTM_N + 10.0, 125.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_SELF_X".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 4 & 5: Non-touching segments that meet via virtual extension at (210, 0)
    // Polyline 4: (200, 0, 50) -> (205, 0, 55)  => at X=210 (t1=2.0), Z1 = 60.0
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 200.0, UTM_N, 50.0),
            Vec3::new(UTM_E + 205.0, UTM_N, 55.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_EXT_1".to_string()),
    });
    raw.polyline_styles.push(None);

    // Polyline 5: (210, -10, 80) -> (210, -5, 85) => at Y=0 (t2=2.0), Z2 = 90.0
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 210.0, UTM_N - 10.0, 80.0),
            Vec3::new(UTM_E + 210.0, UTM_N - 5.0, 85.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("STR_EXT_2".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("segments_s3.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: s3_layer_raw("LAYER_A"),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: s3_layer_raw("LAYER_B"),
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

fn assert_vec3_bit_exact(a: Vec3, b: Vec3) {
    assert_eq!(a.x.to_bits(), b.x.to_bits(), "x: {} vs {}", a.x, b.x);
    assert_eq!(a.y.to_bits(), b.y.to_bits(), "y: {} vs {}", a.y, b.y);
    assert_eq!(a.z.to_bits(), b.z.to_bits(), "z: {} vs {}", a.z, b.z);
}

fn assert_polylines_bit_exact(a: &[Polyline3D], b: &[Polyline3D]) {
    assert_eq!(a.len(), b.len());
    for (pa, pb) in a.iter().zip(b.iter()) {
        assert_eq!(pa.closed, pb.closed);
        assert_eq!(pa.string_id, pb.string_id);
        assert_eq!(pa.vertices.len(), pb.vertices.len());
        for (&va, &vb) in pa.vertices.iter().zip(pb.vertices.iter()) {
            assert_vec3_bit_exact(va, vb);
        }
    }
}

fn assert_vec3_near(a: Vec3, b: Vec3, tol: f64) {
    assert!(
        (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol && (a.z - b.z).abs() <= tol,
        "expected ({}, {}, {}), got ({}, {}, {})",
        b.x,
        b.y,
        b.z,
        a.x,
        a.y,
        a.z
    );
}

#[test]
fn s3_intersect_trim_two_elements_z1_and_space_toggle_z2() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("two_elements_z1_z2");
    let before_a = layer_raw(&state, &layer_a).strings.polylines.clone();
    let before_b = layer_raw(&state, &layer_b).strings.polylines.clone();
    let id1 = layer_raw(&state, &layer_a).entity_ids.polyline_ids[0];
    let id2 = layer_raw(&state, &layer_a).entity_ids.polyline_ids[1];

    state
        .activate_segments_tool(EditTool::SegmentsIntersectTrim)
        .unwrap();
    assert!(!state.edit.segments_tool.connect_intersected_segments);
    assert_eq!(
        state.edit.segments_tool.intersect_phase,
        SegmentIntersectPhase::PickFirstSegment
    );

    // 1. Trim with default Z1 (110.0 m): click left half of seg 0 (t=0.2) and bottom half of seg 0 (t=0.2)
    state
        .segments_intersect_pick_first(id1, 0, 0.2, Vec3::new(UTM_E + 4.0, UTM_N, 104.0))
        .unwrap();
    assert_eq!(
        state.edit.segments_tool.intersect_phase,
        SegmentIntersectPhase::PickSecondSegment
    );
    assert!(state
        .segments_intersect_pick_second(id2, 0, 0.2, Vec3::new(UTM_E + 10.0, UTM_N - 6.0, 208.0))
        .unwrap());
    assert_eq!(
        state.edit.segments_tool.intersect_phase,
        SegmentIntersectPhase::PreviewConfirm
    );

    // Live preview defaults to Z1 = 110.0 m
    let preview_z1 = state.segments_intersect_preview_polylines();
    assert_eq!(preview_z1.len(), 2);
    assert_vec3_near(
        preview_z1[0].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 110.0),
        1e-9,
    );
    assert_vec3_near(
        preview_z1[1].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 110.0),
        1e-9,
    );

    // Confirm with Enter (`segments_tool_confirm_enter`)
    assert!(state.segments_tool_confirm_enter().unwrap());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    assert_eq!(
        state.edit.segments_tool.intersect_phase,
        SegmentIntersectPhase::PickFirstSegment
    );

    let after_z1 = layer_raw(&state, &layer_a).strings.polylines.clone();
    assert_vec3_near(
        after_z1[0].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 110.0),
        1e-9,
    );
    assert_vec3_near(
        after_z1[1].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 110.0),
        1e-9,
    );

    // Undo restores both polylines bit-exact
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &before_a);

    // 2. Re-pick and toggle Space Bar -> Z2 (220.0 m)
    state
        .segments_intersect_pick_first(id1, 0, 0.2, Vec3::new(UTM_E + 4.0, UTM_N, 104.0))
        .unwrap();
    assert!(state
        .segments_intersect_pick_second(id2, 0, 0.8, Vec3::new(UTM_E + 10.0, UTM_N + 6.0, 232.0))
        .unwrap());
    assert_eq!(state.segments_intersect_toggle_z(), Some(true));

    let preview_z2 = state.segments_intersect_preview_polylines();
    assert_eq!(preview_z2.len(), 2);
    assert_vec3_near(
        preview_z2[0].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 220.0),
        1e-9,
    );
    assert_vec3_near(
        preview_z2[1].vertices[0],
        Vec3::new(UTM_E + 10.0, UTM_N, 220.0),
        1e-9,
    );

    assert!(state.segments_intersect_commit().unwrap());
    let after_z2 = layer_raw(&state, &layer_a).strings.polylines.clone();
    assert_vec3_near(
        after_z2[0].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 220.0),
        1e-9,
    );
    assert_vec3_near(
        after_z2[1].vertices[0],
        Vec3::new(UTM_E + 10.0, UTM_N, 220.0),
        1e-9,
    );

    // 3. Virtual extension trim (polylines 4 & 5) with Space toggle -> Z2 = 90.0 m
    let ext1_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[4];
    let ext2_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[5];
    state
        .segments_intersect_pick_first(ext1_id, 0, 0.5, Vec3::new(UTM_E + 202.5, UTM_N, 52.5))
        .unwrap();
    assert!(state
        .segments_intersect_pick_second(
            ext2_id,
            0,
            0.5,
            Vec3::new(UTM_E + 210.0, UTM_N - 7.5, 82.5)
        )
        .unwrap());
    assert_eq!(state.segments_intersect_toggle_z(), Some(true));
    assert!(state.segments_intersect_commit().unwrap());
    let after_ext = layer_raw(&state, &layer_a);
    assert_vec3_near(
        after_ext.strings.polylines[4].vertices[1],
        Vec3::new(UTM_E + 210.0, UTM_N, 90.0),
        1e-9,
    );
    assert_vec3_near(
        after_ext.strings.polylines[5].vertices[1],
        Vec3::new(UTM_E + 210.0, UTM_N, 90.0),
        1e-9,
    );

    // Active layer isolation: LAYER_B untouched
    assert_polylines_bit_exact(&layer_raw(&state, &layer_b).strings.polylines, &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s3_intersect_trim_with_connect_merges_two_into_one_and_undo_restores_both() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("connect_merge");
    let before_raw = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).strings.polylines.clone();

    let id1 = before_raw.entity_ids.polyline_ids[0];
    let id2 = before_raw.entity_ids.polyline_ids[1];
    let style1 = before_raw.polyline_styles[0].clone();
    let style2 = before_raw.polyline_styles[1].clone();
    let orig_count = before_raw.strings.polylines.len();

    state
        .activate_segments_tool(EditTool::SegmentsIntersectTrim)
        .unwrap();
    state.edit.segments_tool.connect_intersected_segments = true;

    state
        .segments_intersect_pick_first(id1, 0, 0.2, Vec3::new(UTM_E + 4.0, UTM_N, 104.0))
        .unwrap();
    assert!(state
        .segments_intersect_pick_second(id2, 0, 0.8, Vec3::new(UTM_E + 10.0, UTM_N + 6.0, 232.0))
        .unwrap());

    // Live preview reflects merged 1 open string (3 vertices)
    let preview = state.segments_intersect_preview_polylines();
    assert_eq!(preview.len(), 1);
    assert!(!preview[0].closed);
    assert_eq!(preview[0].vertices.len(), 3);

    // Commit in ONE EditChangeSet
    assert!(state.segments_intersect_commit().unwrap());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_raw = layer_raw(&state, &layer_a);
    assert_eq!(after_raw.strings.polylines.len(), orig_count - 1);
    assert_eq!(after_raw.entity_ids.polyline_ids[0], id1);
    assert!(!after_raw.entity_ids.polyline_ids.contains(&id2));
    assert_eq!(
        after_raw.strings.polylines[0].string_id.as_deref(),
        Some("STR_EAST")
    );
    assert_eq!(after_raw.polyline_styles[0], style1);
    assert!(!after_raw.strings.polylines[0].closed);
    assert_eq!(after_raw.strings.polylines[0].vertices.len(), 3);
    assert_vec3_near(
        after_raw.strings.polylines[0].vertices[0],
        Vec3::new(UTM_E, UTM_N, 100.0),
        1e-9,
    );
    assert_vec3_near(
        after_raw.strings.polylines[0].vertices[1],
        Vec3::new(UTM_E + 10.0, UTM_N, 110.0),
        1e-9,
    );
    assert_vec3_near(
        after_raw.strings.polylines[0].vertices[2],
        Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 240.0),
        1e-9,
    );
    let after_polys = after_raw.strings.polylines.clone();

    // Single Undo restores BOTH elements with exact entity_id, string_id, style, and coordinates
    state.edit_undo().unwrap();
    let undone_raw = layer_raw(&state, &layer_a);
    assert_eq!(undone_raw.strings.polylines.len(), orig_count);
    assert_eq!(undone_raw.entity_ids.polyline_ids[0], id1);
    assert_eq!(undone_raw.entity_ids.polyline_ids[1], id2);
    assert_eq!(undone_raw.polyline_styles[0], style1);
    assert_eq!(undone_raw.polyline_styles[1], style2);
    assert_polylines_bit_exact(&undone_raw.strings.polylines, &before_raw.strings.polylines);

    // Redo re-applies the 2 -> 1 merge cleanly
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &after_polys);
    assert_polylines_bit_exact(&layer_raw(&state, &layer_b).strings.polylines, &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s3_intersect_trim_two_segments_on_same_element_and_undo_redo() {
    let (dir, mut state, layer_a, _) = setup_two_hot_layers("same_element");
    let before_poly = layer_raw(&state, &layer_a).strings.polylines[3].clone();
    let self_id = layer_raw(&state, &layer_a).entity_ids.polyline_ids[3];

    state
        .activate_segments_tool(EditTool::SegmentsIntersectTrim)
        .unwrap();

    // Keep outer arms: seg 0 near start (t=0.2 -> KeepStart) & seg 2 near end (t=0.8 -> KeepEnd)
    state
        .segments_intersect_pick_first(
            self_id,
            0,
            0.2,
            Vec3::new(UTM_E + 102.0, UTM_N + 2.0, 102.0),
        )
        .unwrap();
    assert!(state
        .segments_intersect_pick_second(
            self_id,
            2,
            0.8,
            Vec3::new(UTM_E + 102.0, UTM_N + 8.0, 123.0),
        )
        .unwrap());
    assert!(state.segments_intersect_commit().unwrap());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_poly = layer_raw(&state, &layer_a).strings.polylines[3].clone();
    assert!(!after_poly.closed);
    assert_eq!(after_poly.vertices.len(), 3);
    assert_vec3_bit_exact(after_poly.vertices[0], before_poly.vertices[0]);
    assert_vec3_near(
        after_poly.vertices[1],
        Vec3::new(UTM_E + 105.0, UTM_N + 5.0, 105.0),
        1e-9,
    );
    assert_vec3_bit_exact(after_poly.vertices[2], before_poly.vertices[3]);

    // Undo / redo bit-exact
    state.edit_undo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[3].clone()],
        &[before_poly],
    );
    state.edit_redo().unwrap();
    assert_polylines_bit_exact(
        &[layer_raw(&state, &layer_a).strings.polylines[3].clone()],
        &[after_poly],
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn s3_parallel_segments_rejected_with_warn_without_mutating_data() {
    let (dir, mut state, layer_a, _) = setup_two_hot_layers("parallel_warn");
    let before_all = layer_raw(&state, &layer_a).strings.polylines.clone();
    let id_east = layer_raw(&state, &layer_a).entity_ids.polyline_ids[0];
    let id_parallel = layer_raw(&state, &layer_a).entity_ids.polyline_ids[2];

    state
        .activate_segments_tool(EditTool::SegmentsIntersectTrim)
        .unwrap();
    let warn_count_before = state
        .feedback
        .entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Warn)
        .count();

    state
        .segments_intersect_pick_first(id_east, 0, 0.5, Vec3::new(UTM_E + 10.0, UTM_N, 110.0))
        .unwrap();
    let accepted = state
        .segments_intersect_pick_second(
            id_parallel,
            0,
            0.5,
            Vec3::new(UTM_E + 10.0, UTM_N + 15.0, 100.0),
        )
        .unwrap();
    assert!(!accepted, "parallel segments must be rejected");
    assert_eq!(
        state.edit.segments_tool.intersect_phase,
        SegmentIntersectPhase::PickFirstSegment
    );
    assert!(state.edit.segments_tool.intersect_preview.is_none());

    let warns_after: Vec<_> = state
        .feedback
        .entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Warn)
        .collect();
    assert!(
        warns_after.len() > warn_count_before,
        "expected a WARN entry in Feedback for parallel segments"
    );
    assert!(
        warns_after
            .last()
            .unwrap()
            .message
            .to_lowercase()
            .contains("parallel"),
        "expected parallel warning message, got: {}",
        warns_after.last().unwrap().message
    );

    // No undo step recorded and geometry untouched bit-exact
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 0);
    assert_polylines_bit_exact(&layer_raw(&state, &layer_a).strings.polylines, &before_all);

    let _ = fs::remove_dir_all(&dir);
}
