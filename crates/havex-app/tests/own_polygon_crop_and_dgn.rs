#![allow(clippy::unwrap_used)]

use havex_app::state::{AppState, InteractionMode, PickBoxMode, SelectedTreeItem, VolumeCalcTab};
use havex_domain::BoundarySelection;
use havex_geom::Vec2;
use std::fs;
use std::path::PathBuf;

fn temp_test_path(name: &str) -> PathBuf {
    let mut dir = std::env::temp_dir();
    dir.push("havex_own_poly_dgn_tests");
    let _ = fs::create_dir_all(&dir);
    dir.push(name);
    dir
}

/// Build an ASCII DXF containing a flat 200x100 m surface (3DFACEs) at UTM coordinates
/// plus 2 embedded closed LWPOLYLINE polygons (left 0..80, right 120..200).
fn write_surface_with_embedded_polygons_dxf(path: &std::path::Path, e0: f64, n0: f64) {
    let mut s = String::from("0\nSECTION\n2\nENTITIES\n");
    // 2 triangles covering [0, 200] x [0, 100] at Z = 50.0
    let tris = [
        (
            (e0, n0, 50.0),
            (e0 + 200.0, n0, 50.0),
            (e0 + 200.0, n0 + 100.0, 50.0),
        ),
        (
            (e0, n0, 50.0),
            (e0 + 200.0, n0 + 100.0, 50.0),
            (e0, n0 + 100.0, 50.0),
        ),
    ];
    for (a, b, c) in tris {
        s.push_str(&format!(
            "0\n3DFACE\n8\nTOPO\n10\n{:.6}\n20\n{:.6}\n30\n{:.6}\n11\n{:.6}\n21\n{:.6}\n31\n{:.6}\n12\n{:.6}\n22\n{:.6}\n32\n{:.6}\n13\n{:.6}\n23\n{:.6}\n33\n{:.6}\n",
            a.0, a.1, a.2, b.0, b.1, b.2, c.0, c.1, c.2, c.0, c.1, c.2
        ));
    }
    // Embedded closed polygon 1: [10, 70] x [10, 90] (area = 4800 m^2)
    // Embedded closed polygon 2: [130, 190] x [10, 90] (area = 4800 m^2)
    let polys = [
        [
            (e0 + 10.0, n0 + 10.0),
            (e0 + 70.0, n0 + 10.0),
            (e0 + 70.0, n0 + 90.0),
            (e0 + 10.0, n0 + 90.0),
        ],
        [
            (e0 + 130.0, n0 + 10.0),
            (e0 + 190.0, n0 + 10.0),
            (e0 + 190.0, n0 + 90.0),
            (e0 + 130.0, n0 + 90.0),
        ],
    ];
    for (idx, ring) in polys.iter().enumerate() {
        s.push_str(&format!(
            "0\nLWPOLYLINE\n8\nBLK_{}\n90\n4\n70\n1\n38\n50.0\n",
            idx + 1
        ));
        for &(x, y) in ring {
            s.push_str(&format!("10\n{x:.6}\n20\n{y:.6}\n"));
        }
    }
    s.push_str("0\nENDSEC\n0\nEOF\n");
    fs::write(path, s).unwrap();
}

#[test]
fn own_polygon_crop_on_demand_and_multi_pick_enter() {
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;
    let path = temp_test_path("surf_with_own_polys.dxf");
    write_surface_with_embedded_polygons_dxf(&path, e0, n0);

    let mut state = AppState::new();
    let sid = state.import_surface_file(&path).unwrap();

    // Polygons must NOT be auto-extracted on surface import.
    assert!(state.boundaries.is_empty());

    // On-demand extraction via "Crop from Own Polygons"
    let bid = state.extract_own_polygons_for_surface(&sid).unwrap();
    assert_eq!(state.boundaries.len(), 1);
    assert_eq!(state.boundaries[0].id, bid);
    assert_eq!(state.boundaries[0].features.len(), 2);

    let surf = state.surfaces.iter().find(|s| s.id == sid).unwrap();
    assert!(surf.crop_enabled);
    assert!(matches!(
        surf.crop_selection,
        BoundarySelection::AllInLayer { .. }
    ));
    let area_all = surf.active_tin().area_2d();
    assert!(
        (area_all - 9600.0).abs() < 1e-3,
        "expected AllInLayer cropped area 9600 m^2, got {area_all}"
    );

    // Enter multi-pick mode, toggle polygon 1, commit with Enter
    state.begin_pick_boundary_for_surface(&sid).unwrap();
    assert!(matches!(
        state.interaction_mode,
        InteractionMode::PickBoundary { .. }
    ));

    let hit1 = state
        .toggle_pick_boundary_xy(Vec2::new(e0 + 40.0, n0 + 50.0))
        .unwrap()
        .unwrap();
    assert!(hit1.2); // selected

    // Toggle polygon 2 on, then off, so only polygon 1 remains
    let hit2_on = state
        .toggle_pick_boundary_xy(Vec2::new(e0 + 160.0, n0 + 50.0))
        .unwrap()
        .unwrap();
    assert!(hit2_on.2);
    let hit2_off = state
        .toggle_pick_boundary_xy(Vec2::new(e0 + 160.0, n0 + 50.0))
        .unwrap()
        .unwrap();
    assert!(!hit2_off.2);

    assert!(state.commit_pick_boundary().unwrap());
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);

    let surf_one = state.surfaces.iter().find(|s| s.id == sid).unwrap();
    let area_one = surf_one.active_tin().area_2d();
    assert!(
        (area_one - 4800.0).abs() < 1e-3,
        "expected single-polygon cropped area 4800 m^2, got {area_one}"
    );

    // Re-enter pick mode (should pre-populate polygon 1), add polygon 2, commit with Enter -> both polygons!
    state.begin_pick_boundary_for_surface(&sid).unwrap();
    let hit2_again = state
        .toggle_pick_boundary_xy(Vec2::new(e0 + 160.0, n0 + 50.0))
        .unwrap()
        .unwrap();
    assert!(hit2_again.2);
    assert!(state.commit_pick_boundary().unwrap());

    let surf_both = state.surfaces.iter().find(|s| s.id == sid).unwrap();
    let area_both = surf_both.active_tin().area_2d();
    assert!(
        (area_both - 9600.0).abs() < 1e-3,
        "expected 2-polygon cropped area 9600 m^2, got {area_both}"
    );

    let _ = fs::remove_file(&path);
}

#[test]
fn box_pick_shift_add_preserves_drag_order_and_ctrl_removes_crossing_polygons() {
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;
    let path = temp_test_path("box_pick_crossing_order.dxf");
    write_surface_with_embedded_polygons_dxf(&path, e0, n0);

    let mut state = AppState::new();
    state.import_cad_file(&path).unwrap();
    // Top-down view so East maps left-to-right on screen cleanly.
    state.set_top_view_north_up();
    state.fit_camera_to_visible(16.0 / 9.0).unwrap();

    let vw = 1000.0;
    let vh = 600.0;
    // Project corners of BLK_1 (left: E in [10, 70]) and BLK_2 (right: E in [130, 190]).
    let (blk1_right_x, blk1_mid_y) = state
        .project_world_to_screen(havex_geom::Vec3::new(e0 + 70.0, n0 + 50.0, 50.0), vw, vh)
        .unwrap();
    let (blk2_left_x, blk2_mid_y) = state
        .project_world_to_screen(havex_geom::Vec3::new(e0 + 130.0, n0 + 50.0, 50.0), vw, vh)
        .unwrap();
    assert!(
        blk1_right_x < blk2_left_x,
        "expected BLK_1 left of BLK_2 in top-down North-up view"
    );

    // Enter Volume Boundary pick mode.
    state
        .begin_pick_volume_boundary(VolumeCalcTab::CutFill)
        .unwrap();

    // 0. Box strictly inside BLK_1 interior (not touching any edge) must NOT select BLK_1.
    let (blk1_center_x, blk1_center_y) = state
        .project_world_to_screen(havex_geom::Vec3::new(e0 + 40.0, n0 + 50.0, 50.0), vw, vh)
        .unwrap();
    let added_interior = state
        .apply_pick_box_screen_f64(
            f64::from(blk1_center_x) - 3.0,
            f64::from(blk1_center_y) - 3.0,
            f64::from(blk1_center_x) + 3.0,
            f64::from(blk1_center_y) + 3.0,
            vw,
            vh,
            PickBoxMode::Add,
        )
        .unwrap();
    assert_eq!(
        added_interior, 0,
        "box strictly inside polygon interior without touching edges must not select it"
    );

    // 1. Shift+Drag right-to-left crossing just the inner edges of BLK_2 then BLK_1 (partial touch!).
    let added = state
        .apply_pick_box_screen_f64(
            f64::from(blk2_left_x) + 4.0,
            f64::from(blk2_mid_y) - 5.0,
            f64::from(blk1_right_x) - 4.0,
            f64::from(blk1_mid_y) + 5.0,
            vw,
            vh,
            PickBoxMode::Add,
        )
        .unwrap();
    assert_eq!(added, 2);

    // Commit and verify Volume entries match the right-to-left sweep order: BLK_2 first, then BLK_1!
    assert!(state.commit_pick_volume_boundary().unwrap());
    let first_names: Vec<String> = state
        .volume
        .cut_fill_boundaries
        .entries
        .iter()
        .map(|e| {
            state
                .boundaries
                .iter()
                .find(|b| b.id == e.boundary_layer_id)
                .unwrap()
                .name
                .clone()
        })
        .collect();
    assert_eq!(first_names, vec!["BLK_2".to_string(), "BLK_1".to_string()]);

    // 2. Re-enter pick mode (pre-populated with [BLK_2, BLK_1]):
    //    (a) Ctrl+Drag strictly inside BLK_2 interior without touching edges must NOT deselect it.
    state
        .begin_pick_volume_boundary(VolumeCalcTab::CutFill)
        .unwrap();
    let (blk2_center_x, blk2_center_y) = state
        .project_world_to_screen(havex_geom::Vec3::new(e0 + 160.0, n0 + 50.0, 50.0), vw, vh)
        .unwrap();
    let removed_interior = state
        .apply_pick_box_screen_f64(
            f64::from(blk2_center_x) - 3.0,
            f64::from(blk2_center_y) - 3.0,
            f64::from(blk2_center_x) + 3.0,
            f64::from(blk2_center_y) + 3.0,
            vw,
            vh,
            PickBoxMode::Remove,
        )
        .unwrap();
    assert_eq!(
        removed_interior, 0,
        "box strictly inside polygon interior without touching edges must not deselect it"
    );

    //    (b) Ctrl+Drag touching only BLK_2 edge deselects BLK_2.
    let removed = state
        .apply_pick_box_screen_f64(
            f64::from(blk2_left_x) - 2.0,
            f64::from(blk2_mid_y) - 5.0,
            f64::from(blk2_left_x) + 4.0,
            f64::from(blk2_mid_y) + 5.0,
            vw,
            vh,
            PickBoxMode::Remove,
        )
        .unwrap();
    assert_eq!(removed, 1);
    assert!(state.commit_pick_volume_boundary().unwrap());
    let remaining_names: Vec<String> = state
        .volume
        .cut_fill_boundaries
        .entries
        .iter()
        .map(|e| {
            state
                .boundaries
                .iter()
                .find(|b| b.id == e.boundary_layer_id)
                .unwrap()
                .name
                .clone()
        })
        .collect();
    assert_eq!(remaining_names, vec!["BLK_1".to_string()]);

    let _ = fs::remove_file(&path);
}

#[test]
fn cad_layers_import_splits_by_layer_and_builds_surface_on_demand() {
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;
    let path = temp_test_path("cad_layers_split_and_build.dxf");
    write_surface_with_embedded_polygons_dxf(&path, e0, n0);

    let mut state = AppState::new();
    let cad_ids = state.import_cad_file(&path).unwrap();
    // DXF has 3 distinct CAD layers: "BLK_1" (1 poly), "BLK_2" (1 poly), and "TOPO" (2 3DFACEs).
    assert_eq!(cad_ids.len(), 3);
    assert_eq!(state.boundaries.len(), 3);
    assert!(state.surfaces.is_empty());

    let blk1_cad = state.boundaries.iter().find(|b| b.name == "BLK_1").unwrap();
    assert_eq!(blk1_cad.features.len(), 1);
    assert_eq!(
        blk1_cad.resolved_file_group(),
        "cad_layers_split_and_build.dxf"
    );
    let blk1_id = blk1_cad.id.clone();

    let topo_cad = state.boundaries.iter().find(|b| b.name == "TOPO").unwrap();
    assert!(topo_cad.can_build_surface());
    let topo_id = topo_cad.id.clone();

    // Build 1-to-1 Surface (Group 2) from the TOPO CAD layer.
    let sid = state.build_surface_from_cad_layer(&topo_id).unwrap();
    assert_eq!(state.surfaces.len(), 1);
    assert_eq!(
        state.selected_tree_item,
        Some(SelectedTreeItem::Surface(sid.clone()))
    );

    // Crop the built surface using the polygon from the BLK_1 CAD layer.
    state
        .apply_surface_crop(
            &sid,
            true,
            Some(blk1_id),
            BoundarySelection::SelectedFeatures {
                layer_id: String::new(),
                feature_ids: vec![1],
            },
        )
        .unwrap();
    let surf = state.surfaces.iter().find(|s| s.id == sid).unwrap();
    assert!((surf.active_tin().area_2d() - 4800.0).abs() < 1e-3);

    // Unload the entire CAD file group cleanly.
    let removed = state.unload_cad_file_group("cad_layers_split_and_build.dxf");
    assert_eq!(removed, 3);
    assert!(state.boundaries.is_empty());

    let _ = fs::remove_file(&path);
}
