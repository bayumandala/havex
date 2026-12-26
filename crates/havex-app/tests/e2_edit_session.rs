#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice E2: Edit Session, Ribbon Edit, Undo/Redo, Save/Discard,
//! Conflict Handling, Edit Points, Delete, Properties, and Targeted Refresh (`DEC-020`).
//!
//! All tests run headlessly against synthetic temporary directories; `test_data/` is never touched.

use havex_app::state::{
    AppError, AppState, EditEntityKind, EditPropertiesPatch, FeedbackLevel, InspectedElementKind,
    LayerTransferMode, ViewportElementRef,
};
use havex_geom::{Polyline3D, TextAnnotation, Vec3};
use havex_io::{
    inspect_hvxgrp_file, read_hvxgrp_layer_by_name, upsert_layers_into_hvxgrp, CadEntityStyle,
    HvxGrpLayerInput, IoError, LayerConflictPolicy, LineTypePattern, RawImportData,
    SafeWriteOptions, PROJECT_GROUP_DIR,
};
use havex_render::LineKind;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_250.125;
const UTM_N: f64 = 9_800_750.375;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_e2_edit_{tag}_{pid}_{seq}"));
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

fn make_rich_cad_raw(layer_name: &str, base_z: f64) -> RawImportData {
    let mut raw = RawImportData::default();

    // 2 points
    raw.points
        .points
        .push(Vec3::new(UTM_E + 5.0, UTM_N + 5.0, base_z + 1.25));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(Some([1.0, 0.25, 0.25, 1.0]));

    raw.points
        .points
        .push(Vec3::new(UTM_E + 15.0, UTM_N + 12.0, base_z + 2.5));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(None);

    // 2 polylines: one 3-vertex open polyline, one 2-vertex open polyline
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            Vec3::new(UTM_E + 40.0, UTM_N, base_z + 2.0),
            Vec3::new(UTM_E + 40.0, UTM_N + 30.0, base_z + 4.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("CREST_01".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.2, 0.8, 0.3, 1.0]),
        lineweight_mm: None,
        linetype_name: Some("Solid".to_string()),
        linetype: Some(LineTypePattern::Solid),
        linetype_scale: None,
        fill_pattern: None,
        annotation: None,
    }));

    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 100.0, UTM_N + 10.0, base_z + 1.0),
            Vec3::new(UTM_E + 130.0, UTM_N + 10.0, base_z + 3.0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("TOE_02".to_string()),
    });
    raw.polyline_styles.push(None);

    // 1 text annotation
    raw.texts.push(TextAnnotation {
        position: Vec3::new(UTM_E + 20.0, UTM_N + 15.0, base_z + 5.0),
        text: "RL 120".to_string(),
        height: 2.5,
        rotation_deg: 15.0,
        layer: layer_name.to_string(),
        kind: havex_geom::TextKind::Text,
    });

    raw.ensure_entity_ids();
    raw
}

fn setup_project_with_two_layers(tag: &str) -> (PathBuf, PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("pit_design.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_rich_cad_raw("LAYER_A", 100.0),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_rich_cad_raw("LAYER_B", 200.0),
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

    // Re-open initialized project so group/*.hvxgrp layers are auto-loaded with fingerprints.
    state.open_project_folder(project_dir.clone());
    poll_until_idle(&mut state);

    let id_a = state
        .boundaries
        .iter()
        .find(|b| b.name == "LAYER_A")
        .expect("LAYER_A loaded")
        .id
        .clone();
    let id_b = state
        .boundaries
        .iter()
        .find(|b| b.name == "LAYER_B")
        .expect("LAYER_B loaded")
        .id
        .clone();

    // Hydrate both layers to Hot (visible = true, raw_data = Some).
    for id in [&id_a, &id_b] {
        if let Some(b) = state.boundaries.iter_mut().find(|b| b.id == *id) {
            b.visible = true;
            b.display_visible = true;
        }
        state.sync_boundary_layer(id).unwrap();
    }

    (project_dir, hvxgrp_path, state, id_a, id_b)
}

fn first_polyline_id(state: &AppState, layer_id: &str) -> u64 {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .entity_ids
        .polyline_ids[0]
}

fn second_polyline_id(state: &AppState, layer_id: &str) -> u64 {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .entity_ids
        .polyline_ids[1]
}

fn first_point_id(state: &AppState, layer_id: &str) -> u64 {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .entity_ids
        .point_ids[0]
}

fn first_text_id(state: &AppState, layer_id: &str) -> u64 {
    state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .entity_ids
        .text_ids[0]
}

fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn t1_session_lock_blocks_delete_rename_move_transfer_when_dirty() {
    let (project_dir, _hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t1_lock");

    // Non-Hot (Cold/hidden) layer must be rejected by start_edit_session.
    {
        let b = state.boundaries.iter_mut().find(|b| b.id == id_a).unwrap();
        b.visible = false;
    }
    assert!(state.start_edit_session(&id_a).is_err());
    {
        let b = state.boundaries.iter_mut().find(|b| b.id == id_a).unwrap();
        b.visible = true;
    }

    // Start edit session on Hot .hvxgrp layer and make it dirty via a vertex drag.
    state.start_edit_session(&id_a).unwrap();
    let poly_id = first_polyline_id(&state, &id_a);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state
        .edit_points_update_drag(Vec3::new(UTM_E + 3.0, UTM_N + 4.0, 101.5))
        .unwrap();
    assert!(state.edit_points_commit_drag().unwrap());
    assert!(state.is_layer_edit_dirty(&id_a));

    let group_name = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .resolved_file_group();

    // Create a second CAD group to test move/transfer.
    state.create_cad_group("target_grp").unwrap();

    // All structural mutations on the dirty layer or its parent group MUST be blocked.
    assert!(state.delete_cad_layer_and_persist(&id_a).is_err());
    assert!(state.unload_boundary(&id_a).is_err());
    assert!(state.rename_cad_group(&group_name, "renamed_grp").is_err());
    assert!(state
        .transfer_cad_layer_to_group(&id_a, "target_grp", LayerTransferMode::Move)
        .is_err());
    assert!(state
        .transfer_cad_layers_to_group_batch(
            std::slice::from_ref(&id_a),
            "target_grp",
            LayerTransferMode::Copy
        )
        .is_err());
    assert!(state
        .transfer_cad_groups_to_group_batch(
            std::slice::from_ref(&group_name),
            "target_grp",
            LayerTransferMode::Move
        )
        .is_err());

    // After discarding edits (clean), structural mutations are allowed again.
    state.discard_active_edit_layer().unwrap();
    assert!(!state.is_layer_edit_dirty(&id_a));
    state.stop_edit_session().unwrap();

    assert!(state.rename_cad_group(&group_name, "renamed_grp").is_ok());
    // Renaming clears the layer's edit stack per DEC-020.
    assert!(state.edit_stack_for_layer(&id_a).is_none());

    cleanup(&project_dir);
}

#[test]
fn t2_undo_redo_shortcuts_inactive_outside_edit_session() {
    let (project_dir, _hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t2_shortcuts");

    state.start_edit_session(&id_a).unwrap();
    let poly_id = first_polyline_id(&state, &id_a);
    let moved_pos = Vec3::new(UTM_E + 9.0, UTM_N + 7.0, 105.0);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state.edit_points_update_drag(moved_pos).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());
    state.save_active_edit_layer().unwrap();
    state.stop_edit_session().unwrap();
    assert!(!state.is_edit_session_active());

    // Outside an edit session, Ctrl+Z / Ctrl+Y shortcut dispatchers MUST be strict no-ops.
    assert!(!state.handle_edit_undo_shortcut());
    assert!(!state.handle_edit_redo_shortcut());
    let cur_v0 = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines[0]
        .vertices[0];
    assert_eq!(cur_v0, moved_pos);

    cleanup(&project_dir);
}

#[test]
fn t3_save_edits_reload_roundtrip_is_bit_exact() {
    let (project_dir, hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t3_roundtrip");

    state.start_edit_session(&id_a).unwrap();
    let poly_id = first_polyline_id(&state, &id_a);
    let exact_pos = Vec3::new(UTM_E + 1.123456789, UTM_N + 2.987654321, 123.456789123);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 1)
        .unwrap();
    state.edit_points_update_drag(exact_pos).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());

    // Also update properties on polyline 0.
    state.element_inspect.selected_elements = vec![ViewportElementRef {
        layer_id: id_a.clone(),
        kind: InspectedElementKind::Line,
        element_id: poly_id,
    }];
    let patch = EditPropertiesPatch {
        closed: Some(true),
        string_id: Some(Some("CREST_EDITED".to_string())),
        color: Some(Some([0.9, 0.1, 0.2, 1.0])),
        linetype: Some(Some(LineTypePattern::Dashed)),
        ..Default::default()
    };
    assert_eq!(state.apply_edit_properties(&patch).unwrap(), 1);

    state.save_active_edit_layer().unwrap();
    assert!(!state.is_layer_edit_dirty(&id_a));

    let mem_raw = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .clone();

    // Read directly back from .hvxgrp on disk and verify bit-exact equality.
    let disk_index = inspect_hvxgrp_file(&hvxgrp_path).unwrap();
    let disk_raw = read_hvxgrp_layer_by_name(&hvxgrp_path, &disk_index, "LAYER_A").unwrap();

    assert_eq!(disk_raw.entity_ids, mem_raw.entity_ids);
    assert_eq!(
        disk_raw.strings.polylines.len(),
        mem_raw.strings.polylines.len()
    );
    let dp = &disk_raw.strings.polylines[0];
    let mp = &mem_raw.strings.polylines[0];
    assert_eq!(dp.closed, mp.closed);
    assert_eq!(dp.string_id, mp.string_id);
    assert_eq!(dp.vertices.len(), mp.vertices.len());
    for (dv, mv) in dp.vertices.iter().zip(mp.vertices.iter()) {
        assert_eq!(dv.x.to_bits(), mv.x.to_bits());
        assert_eq!(dv.y.to_bits(), mv.y.to_bits());
        assert_eq!(dv.z.to_bits(), mv.z.to_bits());
    }
    assert_eq!(disk_raw.polyline_styles, mem_raw.polyline_styles);
    assert_eq!(disk_raw.point_colors, mem_raw.point_colors);
    assert_eq!(disk_raw.texts, mem_raw.texts);

    cleanup(&project_dir);
}

#[test]
fn t4_external_modification_conflict_preserves_memory_and_reload_clears_stack() {
    let (project_dir, hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t4_conflict");

    state.start_edit_session(&id_a).unwrap();
    let poly_id = first_polyline_id(&state, &id_a);
    let local_edit_pos = Vec3::new(UTM_E + 11.0, UTM_N + 22.0, 111.0);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state.edit_points_update_drag(local_edit_pos).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());

    let raw_before_conflict = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .clone();

    // Simulate an external writer modifying the .hvxgrp container on disk.
    std::thread::sleep(Duration::from_millis(25));
    let mut external_raw = make_rich_cad_raw("LAYER_A", 555.0);
    external_raw.strings.polylines[0].string_id = Some("EXTERNAL_WRITE".to_string());
    upsert_layers_into_hvxgrp(
        &hvxgrp_path,
        &[HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: external_raw.clone(),
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();

    // Saving edits must fail with ExternalModificationConflict.
    let err = state.save_active_edit_layer().unwrap_err();
    assert!(
        matches!(
            err,
            AppError::Io(IoError::ExternalModificationConflict { .. })
        ),
        "expected ExternalModificationConflict, got {err:?}"
    );
    assert!(state.edit.conflict_modal.is_some());
    assert!(state.is_layer_edit_dirty(&id_a));

    // In-memory RawImportData MUST remain completely unchanged.
    let raw_after_conflict = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap();
    assert_eq!(
        raw_after_conflict.strings.polylines[0].vertices,
        raw_before_conflict.strings.polylines[0].vertices
    );

    // Reload from Disk replaces memory with disk version and clears undo stack.
    state.reload_edit_layer_from_disk(&id_a).unwrap();
    assert!(state.edit.conflict_modal.is_none());
    assert!(!state.is_layer_edit_dirty(&id_a));
    assert!(!state.edit_can_undo());
    assert!(!state.edit_can_redo());
    let reloaded = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap();
    assert_eq!(
        reloaded.strings.polylines[0].string_id.as_deref(),
        Some("EXTERNAL_WRITE")
    );
    assert!((reloaded.strings.polylines[0].vertices[0].z - 555.0).abs() < 1e-12);

    cleanup(&project_dir);
}

#[test]
fn t5_undo_redo_survives_save_edits_save_project_and_stop_start_edit() {
    let (project_dir, _hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t5_persist_stack");

    state.start_edit_session(&id_a).unwrap();
    let poly_id = first_polyline_id(&state, &id_a);
    let orig_v0 = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines[0]
        .vertices[0];
    let moved_v0 = Vec3::new(UTM_E + 7.5, UTM_N + 3.5, 109.25);

    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state.edit_points_update_drag(moved_v0).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());

    // 1. Save Edits â€” stack survives, session stays open.
    state.save_active_edit_layer().unwrap();
    assert!(state.is_edit_session_active());
    assert!(!state.is_layer_edit_dirty(&id_a));
    assert!(state.edit_can_undo());

    // 2. Save Project â€” stack survives.
    state.save_project_with_edits(project_dir.clone()).unwrap();
    poll_until_idle(&mut state);
    assert!(state.edit_can_undo());

    // 3. Stop Edit -> Start Edit again on the same layer â€” stack is restored (DEC-020).
    state.stop_edit_session().unwrap();
    assert!(!state.is_edit_session_active());
    state.start_edit_session(&id_a).unwrap();
    assert!(state.edit_can_undo());

    // Undo and Redo still work!
    state.edit_undo().unwrap();
    let after_undo = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines[0]
        .vertices[0];
    assert_eq!(after_undo, orig_v0);

    state.edit_redo().unwrap();
    let after_redo = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines[0]
        .vertices[0];
    assert_eq!(after_redo, moved_v0);
    assert!(!state.is_layer_edit_dirty(&id_a));

    cleanup(&project_dir);
}

#[test]
fn t6_undo_past_saved_index_marks_dirty_and_resaves_cleanly() {
    let (project_dir, hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t6_undo_past_save");

    state.start_edit_session(&id_a).unwrap();
    let poly_id = first_polyline_id(&state, &id_a);
    let orig_v0 = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines[0]
        .vertices[0];

    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state
        .edit_points_update_drag(Vec3::new(UTM_E + 5.0, UTM_N + 5.0, 110.0))
        .unwrap();
    assert!(state.edit_points_commit_drag().unwrap());

    // Save at cursor = 1 -> clean.
    state.save_active_edit_layer().unwrap();
    assert!(!state.is_layer_edit_dirty(&id_a));

    // Undo past saved_index (cursor = 0 != saved_index = 1) -> dirty again!
    state.edit_undo().unwrap();
    assert!(state.is_layer_edit_dirty(&id_a));

    // Save again succeeds and writes the undone state back to disk.
    state.save_active_edit_layer().unwrap();
    assert!(!state.is_layer_edit_dirty(&id_a));

    let disk_index = inspect_hvxgrp_file(&hvxgrp_path).unwrap();
    let disk_raw = read_hvxgrp_layer_by_name(&hvxgrp_path, &disk_index, "LAYER_A").unwrap();
    assert_eq!(disk_raw.strings.polylines[0].vertices[0], orig_v0);

    cleanup(&project_dir);
}

#[test]
fn t7_discard_edits_returns_to_saved_index_without_disk_read_and_keeps_redo() {
    let (project_dir, hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t7_discard");

    state.start_edit_session(&id_a).unwrap();
    let poly_id = first_polyline_id(&state, &id_a);

    // Step 1: move v0 -> pos1 and Save Edits (saved_index = 1).
    let pos1 = Vec3::new(UTM_E + 2.0, UTM_N + 2.0, 102.0);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state.edit_points_update_drag(pos1).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());
    state.save_active_edit_layer().unwrap();

    // Step 2 & 3: make two more unsaved edits (cursor = 3).
    let pos2 = Vec3::new(UTM_E + 4.0, UTM_N + 4.0, 104.0);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state.edit_points_update_drag(pos2).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());

    let pos3 = Vec3::new(UTM_E + 6.0, UTM_N + 6.0, 106.0);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_id, 0)
        .unwrap();
    state.edit_points_update_drag(pos3).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());
    assert!(state.is_layer_edit_dirty(&id_a));

    // Delete the .hvxgrp file on disk to prove Discard Edits does NOT read from disk!
    fs::remove_file(&hvxgrp_path).unwrap();

    let steps = state.discard_active_edit_layer().unwrap();
    assert_eq!(steps, 2);
    assert!(!state.is_layer_edit_dirty(&id_a));

    let cur_v0 = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines[0]
        .vertices[0];
    assert_eq!(cur_v0, pos1);

    // Redo steps above saved_index MUST still be available!
    assert!(state.edit_can_redo());
    state.edit_redo().unwrap();
    let after_redo = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines[0]
        .vertices[0];
    assert_eq!(after_redo, pos2);

    cleanup(&project_dir);
}

#[test]
fn t8_edit_points_drag_insert_delete_and_lt2_vertex_confirm_roundtrip() {
    let (project_dir, _hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t8_edit_points");

    state.start_edit_session(&id_a).unwrap();
    let poly3_id = first_polyline_id(&state, &id_a);
    let poly2_id = second_polyline_id(&state, &id_a);

    // 1. Drag vertex with multiple intermediate preview updates -> commits ONE changeset.
    let stack_len_before = state.edit_stack_for_layer(&id_a).unwrap().len();
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly3_id, 1)
        .unwrap();
    state
        .edit_points_update_drag(Vec3::new(UTM_E + 41.0, UTM_N + 1.0, 102.5))
        .unwrap();
    state
        .edit_points_update_drag(Vec3::new(UTM_E + 42.0, UTM_N + 2.0, 103.0))
        .unwrap();
    let final_drag = Vec3::new(UTM_E + 45.0, UTM_N + 5.0, 105.0);
    state.edit_points_update_drag(final_drag).unwrap();
    assert!(state.edit_points_commit_drag().unwrap());
    assert_eq!(
        state.edit_stack_for_layer(&id_a).unwrap().len(),
        stack_len_before + 1
    );

    // 2. Insert vertex at t = 0.5 on segment 0 (f64 Z interpolation).
    let inserted_idx = state
        .edit_points_insert_vertex_at_t(poly3_id, 0, 0.5)
        .unwrap();
    assert_eq!(inserted_idx, 1);
    {
        let pl = &state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .strings
            .polylines[0];
        assert_eq!(pl.vertices.len(), 4);
        assert!((pl.vertices[1].z - 102.5).abs() < 1e-12);
    }

    // 3. Delete inserted vertex (4 -> 3 vertices, immediate).
    assert!(state
        .edit_points_request_delete_vertex(poly3_id, inserted_idx)
        .unwrap());
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .strings
            .polylines[0]
            .vertices
            .len(),
        3
    );

    // 4. Delete vertex on 2-vertex polyline -> triggers confirmation modal instead of mutating.
    assert!(!state
        .edit_points_request_delete_vertex(poly2_id, 0)
        .unwrap());
    assert!(state.edit.edit_points.delete_entity_confirm.is_some());
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .strings
            .polylines
            .len(),
        2
    );

    // Confirming deletes the entire polyline entity as ONE changeset.
    assert!(state.edit_points_confirm_delete_entity().unwrap());
    assert!(state.edit.edit_points.delete_entity_confirm.is_none());
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .strings
            .polylines
            .len(),
        1
    );

    // Undo restores the 2-vertex polyline at its exact index and entity_id!
    state.edit_undo().unwrap();
    {
        let raw = state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap();
        assert_eq!(raw.strings.polylines.len(), 2);
        assert_eq!(raw.entity_ids.polyline_ids[1], poly2_id);
        assert_eq!(raw.strings.polylines[1].vertices.len(), 2);
    }

    // Redo removes it again.
    state.edit_redo().unwrap();
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .strings
            .polylines
            .len(),
        1
    );

    cleanup(&project_dir);
}

#[test]
fn t9_edit_delete_multi_entity_with_other_layer_warn_and_edit_properties() {
    let (project_dir, _hvxgrp_path, mut state, id_a, id_b) =
        setup_project_with_two_layers("t9_delete_props");

    state.start_edit_session(&id_a).unwrap();
    let poly_a0 = first_polyline_id(&state, &id_a);
    let poly_a1 = second_polyline_id(&state, &id_a);
    let pt_a0 = first_point_id(&state, &id_a);
    let txt_a0 = first_text_id(&state, &id_a);
    let poly_b0 = first_polyline_id(&state, &id_b);

    // Select 2 polylines + 1 point from active LAYER_A AND 1 polyline from inactive LAYER_B.
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: poly_a0,
        },
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: poly_a1,
        },
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_a0,
        },
        ViewportElementRef {
            layer_id: id_b.clone(),
            kind: InspectedElementKind::Line,
            element_id: poly_b0,
        },
    ];

    let deleted = state.edit_delete_selected().unwrap();
    assert_eq!(deleted, 3);

    // LAYER_B must be untouched and a WARN entry must be logged in Feedback.
    assert_eq!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == id_b)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap()
            .strings
            .polylines
            .len(),
        2
    );
    assert!(
        state
            .feedback
            .entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn
                && e.message.contains("outside active edit layer"))
    );

    // Undo restores all 3 deleted entities in LAYER_A with exact original IDs & indices!
    state.edit_undo().unwrap();
    {
        let raw_a = state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap();
        assert_eq!(raw_a.strings.polylines.len(), 2);
        assert_eq!(raw_a.entity_ids.polyline_ids, vec![poly_a0, poly_a1]);
        assert_eq!(raw_a.points.points.len(), 2);
        assert_eq!(raw_a.entity_ids.point_ids[0], pt_a0);
    }

    // Edit Properties on polyline, point, and text in ONE changeset.
    state.element_inspect.selected_elements = vec![
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: poly_a0,
        },
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_a0,
        },
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Text,
            element_id: txt_a0,
        },
    ];
    let patch = EditPropertiesPatch {
        closed: Some(true),
        string_id: Some(Some("BENCH_99".to_string())),
        color: Some(Some([0.1, 0.4, 0.9, 1.0])),
        linetype: Some(Some(LineTypePattern::DashDot)),
        text: Some("RL 125.5".to_string()),
        text_height: Some(3.75),
        text_rotation_deg: Some(45.0),
    };
    assert_eq!(state.apply_edit_properties(&patch).unwrap(), 3);
    {
        let raw_a = state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap();
        assert!(raw_a.strings.polylines[0].closed);
        assert_eq!(
            raw_a.strings.polylines[0].string_id.as_deref(),
            Some("BENCH_99")
        );
        assert_eq!(
            raw_a.polyline_styles[0].as_ref().unwrap().color,
            Some([0.1, 0.4, 0.9, 1.0])
        );
        assert_eq!(
            raw_a.polyline_styles[0].as_ref().unwrap().linetype,
            Some(LineTypePattern::DashDot)
        );
        assert_eq!(raw_a.point_colors[0], Some([0.1, 0.4, 0.9, 1.0]));
        assert_eq!(raw_a.texts[0].text, "RL 125.5");
        assert!((raw_a.texts[0].height - 3.75).abs() < 1e-12);
        assert!((raw_a.texts[0].rotation_deg - 45.0).abs() < 1e-12);
    }

    // Undo restores all original properties.
    state.edit_undo().unwrap();
    {
        let raw_a = state
            .boundaries
            .iter()
            .find(|b| b.id == id_a)
            .unwrap()
            .raw_data
            .as_ref()
            .unwrap();
        assert!(!raw_a.strings.polylines[0].closed);
        assert_eq!(
            raw_a.strings.polylines[0].string_id.as_deref(),
            Some("CREST_01")
        );
        assert_eq!(raw_a.texts[0].text, "RL 120");
    }

    cleanup(&project_dir);
}

#[test]
fn t10_targeted_refresh_invalidates_only_modified_layer() {
    let (project_dir, _hvxgrp_path, mut state, id_a, id_b) =
        setup_project_with_two_layers("t10_targeted_refresh");

    // Populate SnapIndex cache for both displayed layers via an analyse hover query.
    let _ = state.update_analyse_hover_preview(320.0, 240.0, 640.0, 480.0, None);
    assert!(state.analyse.has_cached_snap_index(&id_a));
    assert!(state.analyse.has_cached_snap_index(&id_b));

    // Snapshot LAYER_A segment 0 and LAYER_B's CPU segment buffer pointer before editing LAYER_A.
    let a_entry_before = state.line_manager.get(&id_a, LineKind::Boundary).unwrap();
    let b_entry_before = state.line_manager.get(&id_b, LineKind::Boundary).unwrap();
    let a_seg0_before = a_entry_before.cpu_geom.segments[0].start_rtc;
    let b_ptr_before = b_entry_before.cpu_geom.segments.as_ptr();
    let b_len_before = b_entry_before.cpu_geom.segments.len();

    // Edit ONLY LAYER_A.
    state.start_edit_session(&id_a).unwrap();
    let poly_a0 = first_polyline_id(&state, &id_a);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_a0, 0)
        .unwrap();
    state
        .edit_points_update_drag(Vec3::new(UTM_E + 2.0, UTM_N + 3.0, 102.0))
        .unwrap();
    assert!(state.edit_points_commit_drag().unwrap());

    // LAYER_A's GPU overlay was rebuilt (dirty + geometry updated) and SnapIndex was invalidated.
    let a_entry_after = state.line_manager.get(&id_a, LineKind::Boundary).unwrap();
    assert!(a_entry_after.dirty);
    assert_ne!(a_entry_after.cpu_geom.segments[0].start_rtc, a_seg0_before);
    assert!(!state.analyse.has_cached_snap_index(&id_a));

    // Unrelated LAYER_B's GPU overlay was NOT rebuilt (same buffer pointer & len) and SnapIndex stayed cached!
    let b_entry_after = state.line_manager.get(&id_b, LineKind::Boundary).unwrap();
    assert_eq!(b_entry_after.cpu_geom.segments.as_ptr(), b_ptr_before);
    assert_eq!(b_entry_after.cpu_geom.segments.len(), b_len_before);
    assert!(state.analyse.has_cached_snap_index(&id_b));

    cleanup(&project_dir);
}

#[test]
fn t11_create_empty_cad_layer_in_group_persists_and_is_editable() {
    let (project_dir, hvxgrp_path, mut state, _id_a, _id_b) =
        setup_project_with_two_layers("t11_create_empty_layer");

    let group_name = state.boundaries[0].resolved_file_group();
    assert_eq!(state.next_default_cad_layer_name(&group_name), "New Layer");

    // Create empty layer inside existing `.hvxgrp` group.
    let new_id = state
        .create_empty_cad_layer(&group_name, "EMPTY_DRAFT")
        .unwrap();
    let new_bnd = state.boundaries.iter().find(|b| b.id == new_id).unwrap();
    assert_eq!(new_bnd.name, "EMPTY_DRAFT");
    assert!(new_bnd.visible);
    assert!(new_bnd.hvxgrp_cold_source.is_some());
    assert!(new_bnd
        .raw_data
        .as_ref()
        .unwrap()
        .strings
        .polylines
        .is_empty());

    // Persisted into the group's `.hvxgrp` container on disk.
    let idx = inspect_hvxgrp_file(&hvxgrp_path).unwrap();
    assert!(idx.layers.iter().any(|l| l.name == "EMPTY_DRAFT"));

    // Duplicate name in same group is rejected.
    assert!(state
        .create_empty_cad_layer(&group_name, "empty_draft")
        .is_err());

    // Newly created empty layer can enter an edit session immediately.
    state.start_edit_session(&new_id).unwrap();
    assert_eq!(state.active_edit_layer_id(), Some(new_id.as_str()));
    assert_eq!(
        state.active_edit_group_name().as_deref(),
        Some(group_name.as_str())
    );

    // Also works on a brand-new empty CAD group in a Native project.
    let fresh_group = state.create_cad_group("brand_new_grp").unwrap();
    let fresh_layer_id = state
        .create_empty_cad_layer(&fresh_group, "DRAFT_01")
        .unwrap();
    assert!(project_dir
        .join(PROJECT_GROUP_DIR)
        .join("brand_new_grp.hvxgrp")
        .is_file());
    assert!(state
        .boundaries
        .iter()
        .any(|b| b.id == fresh_layer_id && b.hvxgrp_cold_source.is_some()));

    cleanup(&project_dir);
}

#[test]
fn t12_tree_start_and_save_close_edit_session_tracks_active_group() {
    let (project_dir, hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("t12_tree_edit_lifecycle");

    // Simulate a hidden/Cold `.hvxgrp` layer.
    let group_name = {
        let bnd = state.boundaries.iter_mut().find(|b| b.id == id_a).unwrap();
        bnd.visible = false;
        bnd.raw_data = None;
        bnd.resolved_file_group()
    };

    // Right-click -> Start Edit auto-hydrates, makes visible, and activates edit session + active group.
    state.start_edit_session_from_tree(&id_a).unwrap();
    assert_eq!(state.active_edit_layer_id(), Some(id_a.as_str()));
    assert_eq!(
        state.active_edit_group_name().as_deref(),
        Some(group_name.as_str())
    );
    let bnd_a = state.boundaries.iter().find(|b| b.id == id_a).unwrap();
    assert!(bnd_a.visible);
    assert!(bnd_a.raw_data.is_some());

    // Make a dirty edit, then Save & Close Edit.
    let poly_a0 = first_polyline_id(&state, &id_a);
    state
        .edit_points_begin_drag(EditEntityKind::Polyline, poly_a0, 0)
        .unwrap();
    state
        .edit_points_update_drag(Vec3::new(UTM_E + 5.0, UTM_N + 5.0, 105.0))
        .unwrap();
    assert!(state.edit_points_commit_drag().unwrap());
    assert!(state.is_layer_edit_dirty(&id_a));

    state.save_and_close_edit_session().unwrap();
    assert_eq!(state.active_edit_layer_id(), None);
    assert_eq!(state.active_edit_group_name(), None);
    assert!(!state.is_layer_edit_dirty(&id_a));

    // Verify change persisted to `.hvxgrp`.
    let idx = inspect_hvxgrp_file(&hvxgrp_path).unwrap();
    let persisted = read_hvxgrp_layer_by_name(&hvxgrp_path, &idx, "LAYER_A").unwrap();
    assert!((persisted.strings.polylines[0].vertices[0].z - 105.0).abs() < 1e-9);

    cleanup(&project_dir);
}
