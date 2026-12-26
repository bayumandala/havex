#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Integration tests for `Home › New › CAD` multi-viewport CAD tabs:
//! - Independent empty new CAD tabs with isolated Layer Tree & `f64` UTM `Camera64`
//! - Shared project data pool without RAM duplication or wiping other tabs on reopen/unload
//! - Safe Edit Session isolation across CAD tabs & dirty close protection
//! - Closing all CAD tabs down to 0 and reopening via `new_cad_viewport`

use havex_app::panels::ribbon::show_ribbon;
use havex_app::state::{
    AppState, InspectedElementKind, RibbonTab, ViewportElementRef, DEFAULT_CAD_VIEWPORT_ID,
};
use havex_geom::{Polyline3D, Vec3};
use havex_io::{
    upsert_layers_into_hvxgrp, HvxGrpLayerInput, LayerConflictPolicy, RawImportData,
    SafeWriteOptions,
};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("havex_multi_cad_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_sample_hvxgrp(path: &std::path::Path, layer_name: &str, x0: f64, y0: f64, z0: f64) {
    let mut raw = RawImportData::default();
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(x0, y0, z0),
            Vec3::new(x0 + 50.0, y0, z0),
            Vec3::new(x0 + 50.0, y0 + 40.0, z0),
        ],
        closed: false,
        layer: layer_name.to_string(),
        string_id: Some("1".to_string()),
    });
    raw.polyline_styles.push(None);
    raw.ensure_entity_ids();
    let input = HvxGrpLayerInput {
        name: layer_name.to_string(),
        data: raw,
        source_file: None,
        source_sha256: None,
    };
    upsert_layers_into_hvxgrp(
        path,
        &[input],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();
}

#[test]
fn new_cad_viewport_opens_empty_and_preserves_first_tab_utm_camera() {
    let dir = temp_test_dir("empty_and_utm");
    let grp_a = dir.join("pit_a.hvxgrp");
    write_sample_hvxgrp(&grp_a, "bench_100", 512_345.678, 9_876_543.210, 120.5);

    let mut state = AppState::new();
    assert_eq!(state.active_viewport_id, Some(DEFAULT_CAD_VIEWPORT_ID));
    assert_eq!(state.open_cad_viewports().len(), 1);

    state.open_hvxgrp_file(grp_a).unwrap();
    let bnd_id = state.boundaries[0].id.clone();
    state.boundaries[0].visible = true;
    state.sync_boundary_layer(&bnd_id).unwrap();
    assert_eq!(state.active_viewport_boundary_count(), 1);
    assert_eq!(state.ordered_cad_groups().len(), 1);

    // Move CAD 1 camera to exact UTM f64 target.
    state.camera.project_origin = [512_345.0, 9_876_543.0, 120.0];
    state.camera.target_rtc = glam::DVec3::new(0.678, 0.210, 0.5);
    state.camera.distance = 321.5;
    state.camera.yaw_rad = 0.75;
    state.camera.pitch_rad = 0.45;
    let cad1_cam = state.camera.clone();

    // Open CAD 2 -> must start completely empty.
    let cad2 = state.new_cad_viewport();
    assert_eq!(cad2, 2);
    assert_eq!(state.active_viewport_id, Some(cad2));
    assert_eq!(state.active_viewport_boundary_count(), 0);
    assert_eq!(state.active_viewport_surface_count(), 0);
    assert!(state.ordered_cad_groups().is_empty());
    assert!(state.ordered_surface_groups().is_empty());
    assert!(state.boundaries.iter().all(|b| !b.visible));

    // Move CAD 2 camera independently.
    state.camera.distance = 999.0;
    state.camera.yaw_rad = 1.8;

    // Switch back to CAD 1 -> layers, visibility, and f64 UTM camera restored.
    assert!(state.switch_active_viewport(DEFAULT_CAD_VIEWPORT_ID));
    assert_eq!(state.active_viewport_boundary_count(), 1);
    assert_eq!(state.ordered_cad_groups().len(), 1);
    assert!(state.boundaries.iter().any(|b| b.visible));
    assert!((state.camera.distance - cad1_cam.distance).abs() < 1e-12);
    assert!((state.camera.yaw_rad - cad1_cam.yaw_rad).abs() < 1e-12);
    assert!((state.camera.target_rtc.x - cad1_cam.target_rtc.x).abs() < 1e-12);

    // Switch back to CAD 2 -> still empty with CAD 2's camera.
    assert!(state.switch_active_viewport(cad2));
    assert_eq!(state.active_viewport_boundary_count(), 0);
    assert!((state.camera.distance - 999.0).abs() < 1e-12);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn independent_data_and_shared_reopen_without_wiping_other_tab() {
    let dir = temp_test_dir("shared_reopen");
    let grp_a = dir.join("group_a.hvxgrp");
    let grp_b = dir.join("group_b.hvxgrp");
    write_sample_hvxgrp(&grp_a, "layer_a", 500_000.0, 9_800_000.0, 100.0);
    write_sample_hvxgrp(&grp_b, "layer_b", 501_000.0, 9_801_000.0, 110.0);

    let mut state = AppState::new();
    state.open_hvxgrp_file(grp_a.clone()).unwrap();
    let bnd_a_id = state.boundaries[0].id.clone();
    state.boundaries[0].visible = true;
    state.sync_boundary_layer(&bnd_a_id).unwrap();
    assert_eq!(state.boundaries.len(), 1);

    // Open CAD 2 and load group_b -> CAD 2 sees only group_b.
    let cad2 = state.new_cad_viewport();
    state.open_hvxgrp_file(grp_b).unwrap();
    assert_eq!(state.boundaries.len(), 2);
    assert_eq!(state.active_viewport_boundary_count(), 1);
    let cad2_groups: Vec<String> = state
        .ordered_cad_groups()
        .into_iter()
        .map(|(g, _)| g)
        .collect();
    assert_eq!(cad2_groups, vec!["group_b".to_string()]);

    // Open group_a into CAD 2 as well -> shares existing layer without duplicating RAM or wiping CAD 1.
    state.open_hvxgrp_file(grp_a).unwrap();
    assert_eq!(state.boundaries.len(), 2);
    assert_eq!(state.active_viewport_boundary_count(), 2);

    // Unloading active viewport (CAD 2) must NOT wipe group_a from CAD 1.
    state.unload_active_viewport();
    assert_eq!(state.active_viewport_boundary_count(), 0);
    assert_eq!(state.boundaries.len(), 1); // group_b freed, group_a kept for CAD 1!

    // Switch back to CAD 1 -> group_a is still intact and visible.
    assert!(state.switch_active_viewport(DEFAULT_CAD_VIEWPORT_ID));
    assert_eq!(state.active_viewport_boundary_count(), 1);
    assert!(state.boundaries[0].visible);

    // Closing CAD 2 succeeds cleanly.
    assert!(state.close_cad_viewport(cad2));
    assert_eq!(state.open_cad_viewports().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn edit_session_is_protected_across_cad_tabs_and_blocks_dirty_close() {
    let dir = temp_test_dir("edit_guard");
    let grp_a = dir.join("editable.hvxgrp");
    write_sample_hvxgrp(&grp_a, "design_line", 500_000.0, 9_800_000.0, 100.0);

    let mut state = AppState::new();
    state.open_hvxgrp_file(grp_a).unwrap();
    let layer_id = state.boundaries[0].id.clone();
    state.boundaries[0].visible = true;
    state.sync_boundary_layer(&layer_id).unwrap();

    // Start edit session in CAD 1 and make one dirty edit (translate).
    state.start_edit_session(&layer_id).unwrap();
    assert_eq!(state.edit.owner_viewport_id, Some(DEFAULT_CAD_VIEWPORT_ID));
    assert!(state.is_edit_allowed_in_active_viewport());
    assert!(state.active_edit_foreign_viewport_title().is_none());

    // Make one dirty edit in CAD 1: select the polyline and delete it.
    let entity_id = state.boundaries[0]
        .raw_data
        .as_ref()
        .unwrap()
        .entity_ids
        .polyline_ids[0];
    state
        .element_inspect
        .selected_elements
        .push(ViewportElementRef {
            layer_id: layer_id.clone(),
            kind: InspectedElementKind::Line,
            element_id: entity_id,
        });
    assert_eq!(state.edit_delete_selected().unwrap(), 1);
    assert!(state.is_layer_edit_dirty(&layer_id));

    // Open CAD 2 -> edit session remains owned by CAD 1; CAD 2 is read-only for edits.
    let cad2 = state.new_cad_viewport();
    assert!(!state.is_edit_allowed_in_active_viewport());
    assert_eq!(
        state.active_edit_foreign_viewport_title().as_deref(),
        Some("CAD 1")
    );
    assert!(state.edit_undo().is_err());

    // Closing CAD 1 while dirty must be blocked; closing CAD 2 is allowed.
    assert!(state
        .can_close_cad_viewport(DEFAULT_CAD_VIEWPORT_ID)
        .is_err());
    assert!(!state.close_cad_viewport(DEFAULT_CAD_VIEWPORT_ID));
    assert!(state.close_cad_viewport(cad2));

    // Back in CAD 1 -> editing & undo work again.
    assert_eq!(state.active_viewport_id, Some(DEFAULT_CAD_VIEWPORT_ID));
    assert!(state.is_edit_allowed_in_active_viewport());
    assert!(state.edit_undo().is_ok());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn close_all_cad_tabs_and_reopen_new_cad() {
    let mut state = AppState::new();
    assert!(state.close_cad_viewport(DEFAULT_CAD_VIEWPORT_ID));
    assert!(state.viewports.is_empty());
    assert_eq!(state.active_viewport_id, None);
    assert!(state.ordered_cad_groups().is_empty());

    let cad2 = state.new_cad_viewport();
    assert_eq!(cad2, 2);
    assert_eq!(state.active_viewport_id, Some(2));
    assert_eq!(state.cad_viewport_title(cad2), "CAD 2");
}

#[test]
fn ribbon_home_renders_new_cad_group_cleanly() {
    let mut state = AppState::new();
    state.active_ribbon_tab = RibbonTab::Home;
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let action = show_ribbon(ui, &mut state);
        assert!(!action.new_cad_viewport);
    });
    out.textures_delta.clear();
}
