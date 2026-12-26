#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice U2 (`docs/specs/edit-utilities.md` â€” Repair Data):
//! - `Remove Duplicate Points` (open + closed wrap-around, 1 `EditChangeSet`, Minimum Vertex Guard, undo/redo)
//! - `Remove Self-Intersections` (closed polygon `Space` loop cycle + open string loop removal, undo/redo)
//! - `Remove Embayed Sections` (`Automatic` with `Max Neck Width` + `Remove Spikes` & preview parity;
//!   `Manual` Start->End + `Space` toggle, undo/redo)
//! - `Remove Spikes` (live preview count == applied count, cascading removal, guard, undo/redo)

use havex_app::state::{
    verify_raw_import_invariants, AppState, EditTool, EmbayedRepairMode, FeedbackLevel,
};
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
const EPS: f64 = 1e-9;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn utm(dx: f64, dy: f64, z: f64) -> Vec3 {
    Vec3::new(UTM_E + dx, UTM_N + dy, z)
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_u2_repair_{tag}_{pid}_{seq}"));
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

fn make_u2_layer_raw(layer_name: &str) -> RawImportData {
    let mut raw = RawImportData::default();
    let style_a = Some(CadEntityStyle {
        color: Some([0.9, 0.3, 0.2, 1.0]),
        linetype: Some(LineTypePattern::Dashed),
        linetype_name: Some("DASHED".to_string()),
        lineweight_mm: Some(0.35),
        linetype_scale: Some(1.5),
        fill_pattern: None,
        annotation: None,
    });

    // 0: Open string with 2 consecutive duplicates (exact + 5e-7m)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 0.0, 10.0),
            utm(0.0, 0.0, 10.0),
            utm(5e-7, 0.0, 10.0),
            utm(10.0, 0.0, 12.0),
            utm(20.0, 5.0, 14.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("DUP_OPEN".to_string()),
    });
    raw.polyline_styles.push(style_a.clone());

    // 1: Closed polygon with internal duplicate + wrap-around duplicate matching v[0]
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(0.0, 20.0, 20.0),
            utm(10.0, 20.0, 20.0),
            utm(10.0, 20.0, 20.0),
            utm(10.0, 30.0, 20.0),
            utm(0.0, 30.0, 20.0),
            utm(4e-7, 20.0, 20.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("DUP_CLOSED".to_string()),
    });
    raw.polyline_styles.push(style_a);

    // 2: 2-vertex open string with duplicate (triggers Minimum Vertex Guard)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![utm(30.0, 0.0, 5.0), utm(2e-7 + 30.0, 0.0, 5.0)],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("DUP_GUARD".to_string()),
    });
    raw.polyline_styles.push(None);

    // 3: Closed figure-8 bowtie with distinct Z on crossing segments
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(50.0, 0.0, 10.0),
            utm(60.0, 10.0, 20.0),
            utm(60.0, 0.0, 30.0),
            utm(50.0, 10.0, 40.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("SELF_BOWTIE".to_string()),
    });
    raw.polyline_styles.push(None);

    // 4: Open string with self-intersecting loop
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(80.0, 0.0, 10.0),
            utm(90.0, 0.0, 20.0),
            utm(90.0, 5.0, 50.0),
            utm(85.0, 5.0, 60.0),
            utm(85.0, -5.0, 70.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("SELF_OPEN".to_string()),
    });
    raw.polyline_styles.push(None);

    // 5: Closed polygon with bay indentation (neck = 2m) AND sharp spike on top edge
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(120.0, 0.0, 10.0),
            utm(129.0, 0.0, 10.0),
            utm(129.0, 8.0, 10.0),
            utm(131.0, 8.0, 10.0),
            utm(131.0, 0.0, 10.0),
            utm(140.0, 0.0, 10.0),
            utm(140.0, 20.0, 10.0),
            utm(134.0, 20.0, 10.0),
            utm(132.0, 45.0, 10.0),
            utm(130.0, 20.0, 10.0),
            utm(120.0, 20.0, 10.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("EMBAYED_SPIKE".to_string()),
    });
    raw.polyline_styles.push(None);

    // 6: Cascading spikes open string (v2 removed pass 1; v1 & v3 removed pass 2)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(160.0, 0.0, 10.0),
            utm(170.0, 0.0, 10.0),
            utm(172.0, 100.0, 10.0),
            utm(161.0, 0.5, 10.0),
            utm(180.0, 0.5, 10.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("SPIKES_CASCADE".to_string()),
    });
    raw.polyline_styles.push(None);

    // 7: 3-vertex sharp closed triangle (spike guard)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            utm(200.0, 0.0, 5.0),
            utm(210.0, 0.0, 5.0),
            utm(210.0, 0.5, 5.0),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("SPIKE_GUARD".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.ensure_entity_ids();
    raw
}

fn setup_two_hot_layers(tag: &str) -> (PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("utilities_u2.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_u2_layer_raw("LAYER_A"),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_u2_layer_raw("LAYER_B"),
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

fn assert_raw_polylines_bit_exact(a: &RawImportData, b: &RawImportData) {
    assert_eq!(a.strings.polylines.len(), b.strings.polylines.len());
    assert_eq!(a.polyline_styles, b.polyline_styles);
    assert_eq!(a.entity_ids.polyline_ids, b.entity_ids.polyline_ids);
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
}

#[test]
fn u2_repair_duplicates_guard_and_bit_exact_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("duplicates");
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let ids = before_a.entity_ids.polyline_ids.clone();

    state
        .activate_utilities_tool(EditTool::UtilitiesRepairDuplicates)
        .unwrap();

    // Remove duplicates across open + closed wrap-around in ONE EditChangeSet.
    let removed = state
        .utilities_repair_duplicates_apply(&[ids[0], ids[1]], 1e-6)
        .unwrap();
    assert_eq!(removed, 4); // 2 from open, 2 from closed
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);

    let after_a = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_a).unwrap();
    assert_eq!(after_a.strings.polylines[0].vertices.len(), 3);
    assert_eq!(after_a.strings.polylines[1].vertices.len(), 4);
    assert_eq!(after_a.polyline_styles[0], before_a.polyline_styles[0]);
    assert_eq!(after_a.polyline_styles[1], before_a.polyline_styles[1]);
    assert!(state.edit_stack_for_layer(&layer_b).is_none());
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_b), &before_b);

    // Minimum Vertex Guard: 2-vertex duplicate string rejected without mutating or pushing stack.
    let warn_before = state
        .feedback
        .entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Warn)
        .count();
    assert!(state
        .utilities_repair_duplicates_apply(&[ids[2]], 1e-6)
        .is_err());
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
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &after_a);

    // Bit-exact undo & redo.
    state.edit_undo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &after_a);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u2_repair_self_intersections_polygon_space_cycle_and_open_loop() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("self_inter");
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let ids = before_a.entity_ids.polyline_ids.clone();

    state
        .activate_utilities_tool(EditTool::UtilitiesRepairSelfIntersections)
        .unwrap();

    // 1. Closed figure-8 bowtie: 2 candidates, Space cycles index 0 -> 1.
    let cand_count = state.utilities_self_intersect_select(ids[3]).unwrap();
    assert_eq!(cand_count, 2);
    assert_eq!(state.edit.utilities_tool.self_intersect_candidate_idx, 0);
    let cand_1 = state.edit.utilities_tool.self_intersect_candidates[1]
        .kept_polygon
        .clone();
    assert!(state.utilities_tool_space_key());
    assert_eq!(state.edit.utilities_tool.self_intersect_candidate_idx, 1);

    assert!(state.utilities_self_intersect_commit().unwrap());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    let after_closed = layer_raw(&state, &layer_a).clone();
    assert_eq!(after_closed.strings.polylines[3], cand_1);
    verify_raw_import_invariants(&after_closed).unwrap();

    // 2. Open string loop removal via confirm key (`Enter`/`Q`).
    let loops = state.utilities_self_intersect_select(ids[4]).unwrap();
    assert_eq!(loops, 1);
    assert!(state.utilities_tool_confirm_key().unwrap());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 2);

    let after_open = layer_raw(&state, &layer_a).clone();
    let cleaned_open = &after_open.strings.polylines[4];
    assert!(!cleaned_open.closed);
    assert_eq!(cleaned_open.vertices.len(), 3);
    assert!(cleaned_open.vertices[1].distance_3d(utm(85.0, 0.0, 15.0)) < EPS);

    // Undo twice -> exact baseline; redo twice -> exact final state; LAYER_B untouched.
    state.edit_undo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &after_closed);
    state.edit_undo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    state.edit_redo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &after_open);
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_b), &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u2_repair_embayed_auto_preview_parity_and_manual_space_toggle() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("embayed");
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let ids = before_a.entity_ids.polyline_ids.clone();
    let eid = ids[5];

    state
        .activate_utilities_tool(EditTool::UtilitiesRepairEmbayed)
        .unwrap();

    // 1. Automatic mode without spike pre-filter: preview count == applied count.
    state.edit.utilities_tool.embayed_mode = EmbayedRepairMode::Automatic;
    state.edit.utilities_tool.embayed_max_neck_width = 3.0;
    state.edit.utilities_tool.embayed_remove_spikes_first = false;
    let preview_no_spike = state.utilities_embayed_auto_preview(&[eid]);
    assert!(!preview_no_spike.would_violate_guard);
    assert!(preview_no_spike.total_removed_count >= 2);
    let applied_no_spike = state.utilities_embayed_auto_apply(&[eid]).unwrap();
    assert_eq!(applied_no_spike, preview_no_spike.total_removed_count);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    state.edit_undo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &before_a);

    // 2. Automatic mode WITH Remove Spikes (< 20 deg): preview count == applied count.
    state.edit.utilities_tool.embayed_remove_spikes_first = true;
    state.edit.utilities_tool.embayed_spike_angle_deg = 20.0;
    let preview_with_spike = state.utilities_embayed_auto_preview(&[eid]);
    assert!(!preview_with_spike.would_violate_guard);
    assert!(preview_with_spike.total_removed_count > preview_no_spike.total_removed_count);
    let applied_with_spike = state.utilities_embayed_auto_apply(&[eid]).unwrap();
    assert_eq!(applied_with_spike, preview_with_spike.total_removed_count);
    let after_auto = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_auto).unwrap();
    state.edit_undo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &before_a);

    // 3. Manual mode: Start (1) -> End (4) -> Space toggles alternate side -> Commit.
    state.edit.utilities_tool.embayed_mode = EmbayedRepairMode::Manual;
    state.utilities_embayed_manual_pick(eid, 1).unwrap();
    state.utilities_embayed_manual_pick(eid, 4).unwrap();
    let (_, short_arc) = state.utilities_embayed_manual_preview_indices().unwrap();
    assert_eq!(short_arc, vec![2, 3]);

    assert!(state.utilities_tool_space_key());
    assert!(state.edit.utilities_tool.embayed_manual_keep_alternate);
    let (_, long_arc) = state.utilities_embayed_manual_preview_indices().unwrap();
    assert_ne!(long_arc, short_arc);

    // Toggle back to delete bay [2, 3] and commit in 1 EditChangeSet.
    assert!(state.utilities_tool_space_key());
    assert!(!state.edit.utilities_tool.embayed_manual_keep_alternate);
    assert!(state.utilities_embayed_manual_commit().unwrap());
    let after_manual = layer_raw(&state, &layer_a).clone();
    assert_eq!(
        after_manual.strings.polylines[5].vertices.len(),
        before_a.strings.polylines[5].vertices.len() - 2
    );

    state.edit_undo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &after_manual);
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_b), &before_b);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn u2_repair_spikes_preview_parity_guard_and_undo_redo() {
    let (dir, mut state, layer_a, layer_b) = setup_two_hot_layers("spikes");
    let before_a = layer_raw(&state, &layer_a).clone();
    let before_b = layer_raw(&state, &layer_b).clone();
    let ids = before_a.entity_ids.polyline_ids.clone();

    state
        .activate_utilities_tool(EditTool::UtilitiesRepairSpikes)
        .unwrap();

    // Cascading spike removal: preview count == applied count (3 vertices across 2 passes).
    let preview = state.utilities_spikes_preview(&[ids[6]], 20.0);
    assert!(!preview.would_violate_guard);
    assert_eq!(preview.total_removed_count, 3);
    assert_eq!(preview.per_entity_indices, vec![(ids[6], vec![1, 2, 3])]);

    let applied = state.utilities_spikes_apply(&[ids[6]], 20.0).unwrap();
    assert_eq!(applied, preview.total_removed_count);
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    let after_spikes = layer_raw(&state, &layer_a).clone();
    verify_raw_import_invariants(&after_spikes).unwrap();
    assert_eq!(after_spikes.strings.polylines[6].vertices.len(), 2);

    // Guard check on 3-vertex sharp closed triangle: rejected without mutating or advancing cursor.
    let guard_preview = state.utilities_spikes_preview(&[ids[7]], 20.0);
    assert!(guard_preview.would_violate_guard);
    assert!(state.utilities_spikes_apply(&[ids[7]], 20.0).is_err());
    assert_eq!(state.edit_stack_for_layer(&layer_a).unwrap().cursor(), 1);
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &after_spikes);

    state.edit_undo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &before_a);
    state.edit_redo().unwrap();
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_a), &after_spikes);
    assert_raw_polylines_bit_exact(layer_raw(&state, &layer_b), &before_b);

    let _ = fs::remove_dir_all(&dir);
}
