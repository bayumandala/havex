#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for Slice SEL4:
//! - `Find Elements` (`Find by Name`, `Find by Group`, `Find by Metadata`) outside & inside Edit Session.
//! - Edit Session guard rejecting all metadata mutations outside an active `.hvxgrp` Edit Session.
//! - `Add Name Value`, `Add Group Value`, `Add Metadata` (1 `EditChangeSet` per action).
//! - `Manage Metadata` (`AddNew`, `UpdateExisting`, `RemoveSpecific`, + built-in `Name`/`Group` protection).
//! - Single-element metadata edit via `Element Details` (`set_single_element_metadata`).
//! - Bit-exact Undo/Redo via `EntitySnapshot` & `EditCommandStack` (`DEC-020`).
//! - `Save Edits` → reload `.hvxgrp` v2 round-trip.

use havex_app::state::{
    AppState, InspectedElementKind, ManageMetadataAction, SetMetadataDialogKind,
    ViewportElementRef, METADATA_KEY_GROUP, METADATA_KEY_NAME,
};
use havex_geom::{Polyline3D, TextAnnotation, Vec3};
use havex_io::{
    inspect_hvxgrp_file, read_hvxgrp_layer_by_name, upsert_layers_into_hvxgrp, EntityMetadata,
    HvxGrpLayerInput, LayerConflictPolicy, RawImportData, SafeWriteOptions, PROJECT_GROUP_DIR,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_400.0;
const UTM_N: f64 = 9_800_900.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_sel4_{tag}_{pid}_{seq}"));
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

fn make_metadata_cad_raw(layer_name: &str, base_z: f64) -> RawImportData {
    let mut raw = RawImportData::default();

    // 1 point
    raw.points
        .points
        .push(Vec3::new(UTM_E + 5.0, UTM_N + 5.0, base_z + 1.0));
    raw.points.layers.push(layer_name.to_string());
    raw.point_colors.push(Some([1.0, 0.3, 0.3, 1.0]));

    // 2 polylines (open line + closed polygon)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E, UTM_N, base_z),
            Vec3::new(UTM_E + 30.0, UTM_N, base_z + 1.5),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("LINE_A".to_string()),
    });
    raw.polyline_styles.push(None);

    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(UTM_E + 50.0, UTM_N, base_z),
            Vec3::new(UTM_E + 80.0, UTM_N, base_z),
            Vec3::new(UTM_E + 80.0, UTM_N + 30.0, base_z),
            Vec3::new(UTM_E + 50.0, UTM_N + 30.0, base_z),
            Vec3::new(UTM_E + 50.0, UTM_N, base_z),
        ],
        closed: true,
        layer: layer_name.to_string(),
        string_id: Some("POLY_B".to_string()),
    });
    raw.polyline_styles.push(None);

    // 1 text annotation
    raw.texts.push(TextAnnotation {
        position: Vec3::new(UTM_E + 10.0, UTM_N + 20.0, base_z + 3.0),
        text: "BENCH_100".to_string(),
        height: 2.0,
        rotation_deg: 0.0,
        layer: layer_name.to_string(),
        kind: havex_geom::TextKind::Text,
    });

    raw.ensure_entity_ids();

    // Seed initial metadata on point and first polyline
    let pt_id = raw.entity_ids.point_ids[0];
    let pl0_id = raw.entity_ids.polyline_ids[0];
    let mut pt_custom = BTreeMap::new();
    pt_custom.insert("Seam".to_string(), "S1_Upper".to_string());
    raw.set_entity_metadata(
        pt_id,
        Some(EntityMetadata {
            name: Some("BH_Alpha".to_string()),
            group: Some("NorthPit".to_string()),
            custom: pt_custom,
        }),
    );

    let mut pl_custom = BTreeMap::new();
    pl_custom.insert("Seam".to_string(), "S2_Lower".to_string());
    raw.set_entity_metadata(
        pl0_id,
        Some(EntityMetadata {
            name: Some("Crest_Alpha".to_string()),
            group: Some("SouthPit".to_string()),
            custom: pl_custom,
        }),
    );

    raw
}

fn setup_project_with_two_layers(tag: &str) -> (PathBuf, PathBuf, AppState, String, String) {
    let project_dir = unique_temp_dir(tag);
    let group_dir = project_dir.join(PROJECT_GROUP_DIR);
    fs::create_dir_all(&group_dir).unwrap();
    let hvxgrp_path = group_dir.join("sel4_design.hvxgrp");

    let inputs = vec![
        HvxGrpLayerInput {
            name: "LAYER_A".to_string(),
            data: make_metadata_cad_raw("LAYER_A", 100.0),
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "LAYER_B".to_string(),
            data: make_metadata_cad_raw("LAYER_B", 200.0),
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

    for id in [&id_a, &id_b] {
        if let Some(b) = state.boundaries.iter_mut().find(|b| b.id == *id) {
            b.visible = true;
            b.display_visible = true;
            b.show_texts = true;
            b.show_annotations = true;
        }
        state.sync_boundary_layer(id).unwrap();
    }

    (project_dir, hvxgrp_path, state, id_a, id_b)
}

fn layer_entity_ids(state: &AppState, layer_id: &str) -> (u64, u64, u64, u64) {
    let raw = state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap();
    (
        raw.entity_ids.point_ids[0],
        raw.entity_ids.polyline_ids[0],
        raw.entity_ids.polyline_ids[1],
        raw.entity_ids.text_ids[0],
    )
}

#[test]
fn sel4_find_elements_works_outside_and_inside_edit_session() {
    let (project_dir, _hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("find_elements");

    // 1. Outside Edit Session: Find by Name (case-insensitive substring)
    assert!(!state.is_edit_session_active());
    state.open_find_elements_dialog(Some(METADATA_KEY_NAME));
    assert_eq!(state.selection.find_elements_dialog.metadata_name, "Name");

    let count_name = state
        .find_elements_by_metadata(METADATA_KEY_NAME, "alpha")
        .unwrap();
    // Both LAYER_A and LAYER_B have 2 elements whose Name contains "Alpha" (BH_Alpha & Crest_Alpha)
    assert_eq!(count_name, 4);
    assert_eq!(state.element_inspect.selected_elements.len(), 4);
    assert!(state.feedback.entries().iter().any(|e| e
        .message
        .contains("Find Elements (Name contains 'alpha'): found 4")));

    // 2. Outside Edit Session: Find by Group
    state.open_find_elements_dialog(Some(METADATA_KEY_GROUP));
    assert_eq!(state.selection.find_elements_dialog.metadata_name, "Group");
    let count_group = state
        .find_elements_by_metadata(METADATA_KEY_GROUP, "north")
        .unwrap();
    assert_eq!(count_group, 2);

    // 3. Outside Edit Session: Find by custom Metadata
    let all_keys = state.collect_all_metadata_keys();
    assert!(all_keys.iter().any(|k| k == "Name"));
    assert!(all_keys.iter().any(|k| k == "Group"));
    assert!(all_keys.iter().any(|k| k == "Seam"));

    let count_custom = state.find_elements_by_metadata("Seam", "s2_").unwrap();
    assert_eq!(count_custom, 2);

    // 4. Inside Edit Session: Find still works and skips hidden elements
    state.start_edit_session(&id_a).unwrap();
    let (pt_a, _, _, _) = layer_entity_ids(&state, &id_a);
    state.set_selected_elements_with_history(vec![ViewportElementRef {
        layer_id: id_a.clone(),
        kind: InspectedElementKind::Point,
        element_id: pt_a,
    }]);
    state.hide_selected_elements();

    let count_after_hide = state
        .find_elements_by_metadata(METADATA_KEY_GROUP, "NorthPit")
        .unwrap();
    assert_eq!(count_after_hide, 1, "hidden element must not be matched");

    let _ = fs::remove_dir_all(&project_dir);
}

#[test]
fn sel4_metadata_mutations_rejected_outside_edit_session_and_wrong_layer() {
    let (project_dir, _hvxgrp_path, mut state, id_a, id_b) =
        setup_project_with_two_layers("edit_guard");
    let (pt_a, _, _, _) = layer_entity_ids(&state, &id_a);
    let (pt_b, _, _, _) = layer_entity_ids(&state, &id_b);

    state.set_selected_elements_with_history(vec![ViewportElementRef {
        layer_id: id_a.clone(),
        kind: InspectedElementKind::Point,
        element_id: pt_a,
    }]);

    // All write operations must fail outside Edit Session
    assert!(state
        .open_set_metadata_dialog(SetMetadataDialogKind::Name)
        .is_err());
    assert!(state.add_name_value_to_selected("Blocked").is_err());
    assert!(state.add_group_value_to_selected("Blocked").is_err());
    assert!(state
        .add_custom_metadata_to_selected("Pit", "Blocked")
        .is_err());
    assert!(state.open_manage_metadata_dialog(&id_a).is_err());
    assert!(state
        .apply_manage_metadata(&id_a, ManageMetadataAction::AddNew, "Pit", "P08")
        .is_err());
    assert!(state
        .set_single_element_metadata(
            &id_a,
            InspectedElementKind::Point,
            pt_a,
            Some(EntityMetadata {
                name: Some("Blocked".to_string()),
                ..Default::default()
            }),
        )
        .is_err());

    // Start Edit Session on LAYER_A -> mutations on LAYER_B must still be rejected
    state.start_edit_session(&id_a).unwrap();
    assert!(state.open_manage_metadata_dialog(&id_b).is_err());
    assert!(state
        .apply_manage_metadata(&id_b, ManageMetadataAction::AddNew, "Pit", "P08")
        .is_err());
    assert!(state
        .set_single_element_metadata(
            &id_b,
            InspectedElementKind::Point,
            pt_b,
            Some(EntityMetadata {
                name: Some("Blocked".to_string()),
                ..Default::default()
            }),
        )
        .is_err());

    let _ = fs::remove_dir_all(&project_dir);
}

#[test]
fn sel4_add_name_group_custom_manage_details_undo_redo_and_hvxgrp_roundtrip() {
    let (project_dir, hvxgrp_path, mut state, id_a, _id_b) =
        setup_project_with_two_layers("full_lifecycle");
    let (pt_a, pl0_a, pl1_a, txt_a) = layer_entity_ids(&state, &id_a);

    state.start_edit_session(&id_a).unwrap();

    // 1. Add Name Value on single selected point (1 EditChangeSet)
    state.set_selected_elements_with_history(vec![ViewportElementRef {
        layer_id: id_a.clone(),
        kind: InspectedElementKind::Point,
        element_id: pt_a,
    }]);
    let updated_name = state.add_name_value_to_selected("BH_Updated").unwrap();
    assert_eq!(updated_name, 1);
    assert_eq!(state.edit_stack_for_layer(&id_a).unwrap().len(), 1);
    assert_eq!(
        state
            .entity_metadata_for(&id_a, pt_a)
            .and_then(|m| m.name)
            .as_deref(),
        Some("BH_Updated")
    );

    // 2. Add Group Value on multiple selected elements (1 EditChangeSet)
    state.set_selected_elements_with_history(vec![
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Point,
            element_id: pt_a,
        },
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Line,
            element_id: pl0_a,
        },
        ViewportElementRef {
            layer_id: id_a.clone(),
            kind: InspectedElementKind::Text,
            element_id: txt_a,
        },
    ]);
    let updated_group = state.add_group_value_to_selected("WestBench").unwrap();
    assert_eq!(updated_group, 3);
    assert_eq!(state.edit_stack_for_layer(&id_a).unwrap().len(), 2);
    for eid in [pt_a, pl0_a, txt_a] {
        assert_eq!(
            state
                .entity_metadata_for(&id_a, eid)
                .and_then(|m| m.group)
                .as_deref(),
            Some("WestBench")
        );
    }

    // 3. Add Metadata (custom tag) on multiple selected elements (1 EditChangeSet)
    let updated_custom = state
        .add_custom_metadata_to_selected("Contractor", "PAMA")
        .unwrap();
    assert_eq!(updated_custom, 3);
    assert_eq!(state.edit_stack_for_layer(&id_a).unwrap().len(), 3);
    assert_eq!(
        state
            .entity_metadata_for(&id_a, txt_a)
            .and_then(|m| m.custom.get("Contractor").cloned())
            .as_deref(),
        Some("PAMA")
    );

    // 4. Manage Metadata: AddNew across ALL 4 elements in LAYER_A (1 EditChangeSet)
    let added_all = state
        .apply_manage_metadata(&id_a, ManageMetadataAction::AddNew, "PitBlock", "P08")
        .unwrap();
    assert_eq!(added_all, 4);
    assert_eq!(state.edit_stack_for_layer(&id_a).unwrap().len(), 4);
    for eid in [pt_a, pl0_a, pl1_a, txt_a] {
        assert_eq!(
            state
                .entity_metadata_for(&id_a, eid)
                .and_then(|m| m.custom.get("PitBlock").cloned())
                .as_deref(),
            Some("P08")
        );
    }

    // 5. Manage Metadata: UpdateExisting across ALL 4 elements (1 EditChangeSet)
    let updated_all = state
        .apply_manage_metadata(
            &id_a,
            ManageMetadataAction::UpdateExisting,
            "PitBlock",
            "P14",
        )
        .unwrap();
    assert_eq!(updated_all, 4);
    assert_eq!(state.edit_stack_for_layer(&id_a).unwrap().len(), 5);
    for eid in [pt_a, pl0_a, pl1_a, txt_a] {
        assert_eq!(
            state
                .entity_metadata_for(&id_a, eid)
                .and_then(|m| m.custom.get("PitBlock").cloned())
                .as_deref(),
            Some("P14")
        );
    }

    // 6. Manage Metadata: RemoveSpecific MUST forbid removing Name & Group
    assert!(state
        .apply_manage_metadata(&id_a, ManageMetadataAction::RemoveSpecific, "Name", "")
        .is_err());
    assert!(state
        .apply_manage_metadata(&id_a, ManageMetadataAction::RemoveSpecific, "Group", "")
        .is_err());

    // RemoveSpecific custom tag "Contractor" (1 EditChangeSet)
    let removed_custom = state
        .apply_manage_metadata(
            &id_a,
            ManageMetadataAction::RemoveSpecific,
            "Contractor",
            "",
        )
        .unwrap();
    assert_eq!(removed_custom, 3);
    assert_eq!(state.edit_stack_for_layer(&id_a).unwrap().len(), 6);
    assert!(state
        .entity_metadata_for(&id_a, txt_a)
        .and_then(|m| m.custom.get("Contractor").cloned())
        .is_none());

    // 7. Edit via Element Details (`set_single_element_metadata`) on polygon pl1_a (1 EditChangeSet)
    let mut details_custom = BTreeMap::new();
    details_custom.insert("PitBlock".to_string(), "P14".to_string());
    details_custom.insert("Owner".to_string(), "MinePlan".to_string());
    let details_meta = EntityMetadata {
        name: Some("Boundary_Main".to_string()),
        group: Some("DesignPit".to_string()),
        custom: details_custom,
    };
    let changed = state
        .set_single_element_metadata(
            &id_a,
            InspectedElementKind::Polygon,
            pl1_a,
            Some(details_meta.clone()),
        )
        .unwrap();
    assert!(changed);
    assert_eq!(state.edit_stack_for_layer(&id_a).unwrap().len(), 7);
    assert_eq!(state.entity_metadata_for(&id_a, pl1_a), Some(details_meta));

    // 8. Bit-exact Undo / Redo across all 7 steps
    let snapshot_final: BTreeMap<u64, EntityMetadata> = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .entity_metadata
        .clone();

    for _ in 0..7 {
        state.edit_undo().unwrap();
    }
    assert!(!state.edit_can_undo());
    // Back to original seeded metadata: BH_Alpha / NorthPit / S1_Upper on pt_a, nothing on pl1_a
    assert_eq!(
        state
            .entity_metadata_for(&id_a, pt_a)
            .and_then(|m| m.name)
            .as_deref(),
        Some("BH_Alpha")
    );
    assert_eq!(
        state
            .entity_metadata_for(&id_a, pt_a)
            .and_then(|m| m.group)
            .as_deref(),
        Some("NorthPit")
    );
    assert!(state.entity_metadata_for(&id_a, pl1_a).is_none());

    // Redo all 7 steps -> must match snapshot_final bit-exact
    for _ in 0..7 {
        state.edit_redo().unwrap();
    }
    assert!(!state.edit_can_redo());
    let snapshot_redone = state
        .boundaries
        .iter()
        .find(|b| b.id == id_a)
        .unwrap()
        .raw_data
        .as_ref()
        .unwrap()
        .entity_metadata
        .clone();
    assert_eq!(snapshot_redone, snapshot_final);

    // 9. Save Edits -> reload `.hvxgrp` v2 from disk -> verify bit-exact round-trip
    state.save_active_edit_layer().unwrap();
    assert!(!state.is_layer_edit_dirty(&id_a));

    let hvx_idx = inspect_hvxgrp_file(&hvxgrp_path).unwrap();
    let reloaded = read_hvxgrp_layer_by_name(&hvxgrp_path, &hvx_idx, "LAYER_A").unwrap();
    assert_eq!(reloaded.entity_metadata, snapshot_final);
    assert_eq!(
        reloaded
            .entity_metadata(pt_a)
            .and_then(|m| m.name.as_deref()),
        Some("BH_Updated")
    );
    assert_eq!(
        reloaded
            .entity_metadata(pl1_a)
            .and_then(|m| m.custom.get("Owner").map(String::as_str)),
        Some("MinePlan")
    );

    let _ = fs::remove_dir_all(&project_dir);
}
