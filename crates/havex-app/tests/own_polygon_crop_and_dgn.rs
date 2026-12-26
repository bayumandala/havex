#![allow(clippy::unwrap_used)]

use havex_app::state::{AppState, PickBoxMode, SelectedTreeItem, VolumeCalcTab};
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
    let _sid = state.import_surface_file(&path).unwrap();

    // Polygons must NOT be auto-extracted on surface import.
    assert!(state.boundaries.is_empty());

    // Extract embedded polygons from CAD file and bake cropped surfaces (all polygons = 9600 m^2, single polygon = 4800 m^2).
    let (raw, _report) =
        havex_io::read_dxf_file(&path, &havex_io::DxfReadOptions::default()).unwrap();
    let features = havex_io::extract_boundary_features_with_mode(
        &raw,
        None,
        0.001,
        havex_io::BoundaryHoleMode::Independent,
    )
    .unwrap();
    assert_eq!(features.len(), 2);
    let all_polys: Vec<_> = features.iter().map(|f| f.polygon.clone()).collect();
    let first_poly = vec![features[0].polygon.clone()];

    let sid_all = state
        .build_and_save_surface_sync(
            havex_app::worker::BuildSurfaceSourcePayload::ExternalFile { path: path.clone() },
            havex_app::worker::BakeSurfaceOptions {
                surface_name: "CroppedAll".to_string(),
                solid_color: [0.6, 0.7, 0.5, 1.0],
                conflict_policy: havex_io::SurfaceConflictPolicy::AutoRename,
                trim_max_edge_enabled: false,
                trim_max_edge_length_m: 100.0,
                trim_preserve_breaklines: true,
                trim_boundary_only: false,
                crop_polygons: all_polys,
                exclude_polygons: Vec::new(),
            },
            "Pit",
            None,
        )
        .unwrap();
    let area_all = state
        .surfaces
        .iter()
        .find(|s| s.id == sid_all)
        .unwrap()
        .active_tin()
        .unwrap()
        .area_2d();
    assert!(
        (area_all - 9600.0).abs() < 1e-3,
        "expected AllInLayer baked cropped area 9600 m^2, got {area_all}"
    );

    let sid_one = state
        .build_and_save_surface_sync(
            havex_app::worker::BuildSurfaceSourcePayload::ExternalFile { path: path.clone() },
            havex_app::worker::BakeSurfaceOptions {
                surface_name: "CroppedOne".to_string(),
                solid_color: [0.6, 0.7, 0.5, 1.0],
                conflict_policy: havex_io::SurfaceConflictPolicy::AutoRename,
                trim_max_edge_enabled: false,
                trim_max_edge_length_m: 100.0,
                trim_preserve_breaklines: true,
                trim_boundary_only: false,
                crop_polygons: first_poly,
                exclude_polygons: Vec::new(),
            },
            "Pit",
            None,
        )
        .unwrap();
    let area_one = state
        .surfaces
        .iter()
        .find(|s| s.id == sid_one)
        .unwrap()
        .active_tin()
        .unwrap()
        .area_2d();
    assert!(
        (area_one - 4800.0).abs() < 1e-3,
        "expected single-polygon baked cropped area 4800 m^2, got {area_one}"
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
    let cad_ids = state.import_cad_file(&path).unwrap();
    for id in &cad_ids {
        state
            .boundaries
            .iter_mut()
            .find(|b| b.id == *id)
            .unwrap()
            .visible = true;
        state.sync_boundary_layer(id).unwrap();
    }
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

    // Bake a cropped TIN from the TOPO CAD layer using the polygon from the BLK_1 CAD layer.
    let topo_raw = state
        .boundaries
        .iter()
        .find(|b| b.id == topo_id)
        .unwrap()
        .raw_data
        .clone()
        .unwrap();
    let blk1_poly = state
        .boundaries
        .iter()
        .find(|b| b.id == blk1_id)
        .unwrap()
        .features[0]
        .polygon
        .clone();
    let cropped_sid = state
        .build_and_save_surface_sync(
            havex_app::worker::BuildSurfaceSourcePayload::CadLayer {
                cad_layer_id: topo_id.clone(),
                source_layer_name: "TOPO".to_string(),
                raw: topo_raw,
                source_path: Some(path.clone()),
                source_sha256: None,
            },
            havex_app::worker::BakeSurfaceOptions {
                surface_name: "TOPO_BLK1".to_string(),
                solid_color: [0.5, 0.7, 0.5, 1.0],
                conflict_policy: havex_io::SurfaceConflictPolicy::AutoRename,
                trim_max_edge_enabled: false,
                trim_max_edge_length_m: 100.0,
                trim_preserve_breaklines: true,
                trim_boundary_only: false,
                crop_polygons: vec![blk1_poly],
                exclude_polygons: Vec::new(),
            },
            "Pit",
            None,
        )
        .unwrap();
    let surf = state.surfaces.iter().find(|s| s.id == cropped_sid).unwrap();
    assert!((surf.active_tin().unwrap().area_2d() - 4800.0).abs() < 1e-3);

    // Unload the entire CAD file group cleanly.
    let removed = state.unload_cad_file_group("cad_layers_split_and_build.dxf");
    assert_eq!(removed, 3);
    assert!(state.boundaries.is_empty());

    let _ = fs::remove_file(&path);
}

fn write_multi_layer_synthetic_dgn(path: &std::path::Path, layer_count: usize) {
    let page_size: usize = 2048;
    let idx_block_off: usize = page_size * 2;
    let mut buf = vec![0u8; page_size * 3];

    buf[0x00..0x04].copy_from_slice(&0x0004_53f9_u32.to_le_bytes());
    buf[0x14..0x18].copy_from_slice(&(page_size as u32).to_le_bytes());
    let sig = havex_io::MINCOM_DGN_SIGNATURE;
    buf[0x3c..0x3c + sig.len()].copy_from_slice(sig);
    buf[page_size..page_size + 4].copy_from_slice(&(idx_block_off as u32).to_le_bytes());

    let mut records: Vec<(usize, usize)> = Vec::new();
    let mut push_rec = |data: &[u8], buf: &mut Vec<u8>| {
        let off = buf.len();
        buf.extend_from_slice(data);
        records.push((off, data.len()));
    };

    let mut origin_rec = vec![0u8; 0x5f + 24];
    origin_rec[0] = 0x81;
    origin_rec[0x5f..0x67].copy_from_slice(&500_000.0_f64.to_le_bytes());
    origin_rec[0x67..0x6f].copy_from_slice(&9_800_000.0_f64.to_le_bytes());
    origin_rec[0x6f..0x77].copy_from_slice(&0.0_f64.to_le_bytes());
    push_rec(&origin_rec, &mut buf);

    for i in 0..layer_count {
        let id = i as u16;
        let name = format!("L_{i:02}");
        let mut lrec = vec![b' '; 75];
        lrec[0] = 0x86;
        lrec[1..3].copy_from_slice(&id.to_le_bytes());
        lrec[3..3 + name.len()].copy_from_slice(name.as_bytes());
        push_rec(&lrec, &mut buf);
    }

    for i in 0..layer_count {
        let id = i as u16;
        let x0 = (i as f32) * 100.0;
        let pts: [(f32, f32, f32); 5] = [
            (x0, 0.0, 20.0),
            (x0 + 50.0, 0.0, 20.0),
            (x0 + 50.0, 50.0, 20.0),
            (x0, 50.0, 20.0),
            (x0, 0.0, 20.0),
        ];
        let mut r = vec![0u8; 30 + 24 + pts.len() * 12];
        r[0..2].copy_from_slice(&3u16.to_le_bytes()); // ETYPE_POLYGON
        r[2..4].copy_from_slice(&id.to_le_bytes());
        r[20..24].copy_from_slice(&(pts.len() as u32).to_le_bytes());
        let xyz = 30 + 24;
        for (j, &(x, y, z)) in pts.iter().enumerate() {
            r[xyz + j * 4..xyz + (j + 1) * 4].copy_from_slice(&x.to_le_bytes());
            r[xyz + (pts.len() + j) * 4..xyz + (pts.len() + j + 1) * 4]
                .copy_from_slice(&y.to_le_bytes());
            r[xyz + (pts.len() * 2 + j) * 4..xyz + (pts.len() * 2 + j + 1) * 4]
                .copy_from_slice(&z.to_le_bytes());
        }
        push_rec(&r, &mut buf);
    }

    buf[idx_block_off..idx_block_off + 4].copy_from_slice(&(records.len() as u32).to_le_bytes());
    for (i, &(off, len)) in records.iter().enumerate() {
        let e = idx_block_off + 8 + i * 16;
        buf[e..e + 4].copy_from_slice(&(off as u32).to_le_bytes());
        buf[e + 4..e + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }
    fs::write(path, buf).unwrap();
}

#[test]
fn dgn_option_b_auto_cold_on_demand_hydration_lru_eviction_and_annotations_off() {
    let path = temp_test_path("multi_layer_option_b_lazy.dgn");
    write_multi_layer_synthetic_dgn(&path, 7);

    let mut state = AppState::new();
    // Default annotations must be OFF at startup.
    assert!(!state.show_annotations);

    let names: Vec<String> = (0..7).map(|i| format!("L_{i:02}")).collect();
    let count = state.import_dgn_cad_layers(&path, &names).unwrap();
    assert_eq!(count, 7);
    assert_eq!(state.boundaries.len(), 7);

    // Option B (>5 layers): all layers start Cold & hidden with 0 line overlays in RAM/VRAM.
    for b in &state.boundaries {
        assert!(!b.visible);
        assert!(b.is_cold());
        assert!(b.raw_data.is_none());
        assert!(!b.show_annotations);
        assert!(b.can_build_surface());
        assert!(b.entity_summary_badge().contains("(lazy)"));
    }
    assert_eq!(state.line_manager.resident_cpu_bytes(), 0);

    // Toggle L_00 ON -> hydrates on demand and builds line overlay.
    let id0 = state.boundaries[0].id.clone();
    state.boundaries[0].visible = true;
    state.sync_boundary_layer(&id0).unwrap();
    assert!(!state.boundaries[0].is_cold());
    assert!(state.boundaries[0].raw_data.is_some());
    assert_eq!(state.boundaries[0].features.len(), 1);
    assert!(state
        .line_manager
        .has_renderable_overlay(&id0, havex_render::LineKind::Boundary));

    // Toggle L_01 ON, then hide both with tight Warm cache budget = 1 byte -> LRU evicts unpinned.
    let id1 = state.boundaries[1].id.clone();
    state.boundaries[1].visible = true;
    state.sync_boundary_layer(&id1).unwrap();

    // Pin L_00 via volume boundary config so it must NOT be evicted.
    state
        .volume
        .cut_fill_boundaries
        .entries
        .push(havex_app::state::VolumeBoundaryEntry {
            boundary_layer_id: id0.clone(),
            feature_id: 1,
            name: "Pinned L_00".to_string(),
            custom_polygon: None,
        });

    state.cad_warm_cache_budget_bytes = 1;
    state.boundaries[0].visible = false;
    state.sync_boundary_layer(&id0).unwrap();
    state.boundaries[1].visible = false;
    state.sync_boundary_layer(&id1).unwrap();

    // Both hidden -> GPU/CPU line overlays dropped immediately.
    assert!(!state
        .line_manager
        .has_renderable_overlay(&id0, havex_render::LineKind::Boundary));
    assert!(!state
        .line_manager
        .has_renderable_overlay(&id1, havex_render::LineKind::Boundary));
    // Pinned L_00 stays Warm; unpinned L_01 is evicted back to Cold!
    assert!(!state.boundaries[0].is_cold());
    assert!(state.boundaries[1].is_cold());

    // Building a TIN surface directly from a Cold layer auto-hydrates transparently.
    let id2 = state.boundaries[2].id.clone();
    assert!(state.boundaries[2].is_cold());
    let sid = state.build_surface_from_cad_layer(&id2).unwrap();
    assert!(!sid.is_empty());
    assert!(!state.boundaries[2].is_cold());

    let _ = fs::remove_file(&path);
}

#[test]
fn layer_tree_cad_and_surface_groups_import_merge_and_rename() {
    let dgn_path = temp_test_path("group_import_source.dgn");
    let dxf_path = temp_test_path("extra_layer_merge.dxf");
    write_multi_layer_synthetic_dgn(&dgn_path, 3);
    write_surface_with_embedded_polygons_dxf(&dxf_path, 500_000.0, 9_800_000.0);

    let mut state = AppState::new();

    // 1. New Group under CAD Layers (empty group stays visible in ordered_cad_groups)
    let created = state.create_cad_group("Pit_Design").unwrap();
    assert_eq!(created, "Pit_Design");
    assert_eq!(
        state.selected_tree_item,
        Some(SelectedTreeItem::CadFile("Pit_Design".to_string()))
    );
    assert!(state.create_cad_group("pit_design").is_err());
    assert!(state.create_cad_group("   ").is_err());

    let cad_groups = state.ordered_cad_groups();
    assert_eq!(cad_groups.len(), 1);
    assert_eq!(cad_groups[0].0, "Pit_Design");
    assert!(cad_groups[0].1.is_empty());

    // 2. Import Group (.dgn): file itself becomes a CAD group
    let imported_group = state
        .import_dgn_cad_layers(&dgn_path, &["L_00".to_string()])
        .unwrap();
    assert_eq!(imported_group, 1);
    assert_eq!(
        state.boundaries[0].resolved_file_group(),
        "group_import_source.dgn"
    );

    // 3. Import Layer (.dgn) into existing group "Pit_Design" -> merges selected layers into it
    state
        .open_dgn_import_dialog_for_group(dgn_path.clone(), false, Some("Pit_Design".to_string()))
        .unwrap();
    assert_eq!(
        state
            .dgn_import_modal
            .as_ref()
            .unwrap()
            .target_group
            .as_deref(),
        Some("Pit_Design")
    );
    let merged_dgn = state
        .import_dgn_cad_layers_into_group(
            &dgn_path,
            &["L_01".to_string(), "L_02".to_string()],
            Some("Pit_Design"),
        )
        .unwrap();
    assert_eq!(merged_dgn, 2);

    // 4. Import Layer (.dxf) into existing group "Pit_Design" -> merges DXF layers into it
    let merged_dxf = state
        .import_cad_file_into_group(&dxf_path, Some("Pit_Design"))
        .unwrap();
    assert!(!merged_dxf.is_empty());

    // All imported CAD layers (both DGN and DXF) must start hidden with no active overlays.
    assert!(state.boundaries.iter().all(|b| !b.visible));
    assert_eq!(state.line_manager.resident_cpu_bytes(), 0);

    let pit_members: Vec<&str> = state
        .boundaries
        .iter()
        .filter(|b| b.resolved_file_group() == "Pit_Design")
        .map(|b| b.name.as_str())
        .collect();
    assert!(pit_members.contains(&"L_01"));
    assert!(pit_members.contains(&"L_02"));
    assert!(pit_members.contains(&"TOPO"));

    // 5. Rename CAD Group updates group list, all member layers, and selection
    state.selected_tree_item = Some(SelectedTreeItem::CadFile("Pit_Design".to_string()));
    state.rename_cad_group("Pit_Design", "Pit_P08").unwrap();
    assert_eq!(
        state.selected_tree_item,
        Some(SelectedTreeItem::CadFile("Pit_P08".to_string()))
    );
    assert!(state
        .boundaries
        .iter()
        .all(|b| b.resolved_file_group() != "Pit_Design"));
    assert!(state
        .boundaries
        .iter()
        .any(|b| b.resolved_file_group() == "Pit_P08"));

    // 6. Building a surface from a CAD layer places it under the same group in Surfaces
    let topo_cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO" && b.resolved_file_group() == "Pit_P08")
        .unwrap()
        .id
        .clone();
    let sid = state.build_surface_from_cad_layer(&topo_cad_id).unwrap();
    let surf = state.surfaces.iter().find(|s| s.id == sid).unwrap();
    assert_eq!(surf.resolved_group_name(), "Pit_P08");

    // 7. Surface Group creation, rename, and unload
    state.create_surface_group("Empty_Surf_Group").unwrap();
    state
        .rename_surface_group("Pit_P08", "Surfaces_P08")
        .unwrap();
    assert_eq!(state.surfaces[0].resolved_group_name(), "Surfaces_P08");
    let surf_groups = state.ordered_surface_groups();
    assert!(surf_groups
        .iter()
        .any(|(g, idx)| g == "Surfaces_P08" && idx.len() == 1));
    assert!(surf_groups
        .iter()
        .any(|(g, idx)| g == "Empty_Surf_Group" && idx.is_empty()));
    assert_eq!(state.unload_surface_group("Surfaces_P08"), 1);
    assert!(state.surfaces.is_empty());

    let _ = fs::remove_file(&dgn_path);
    let _ = fs::remove_file(&dxf_path);
}

#[test]
fn build_tin_dialog_defaults_new_group_then_dropdown_and_custom_name() {
    let dxf_path = temp_test_path("build_tin_dialog_cad.dxf");
    write_surface_with_embedded_polygons_dxf(&dxf_path, 500_000.0, 9_800_000.0);

    let mut state = AppState::new();
    state.import_cad_file(&dxf_path).unwrap();
    let cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO")
        .unwrap()
        .id
        .clone();

    // Case 1: No surface groups yet -> dialog asks user to type a new group, surface name defaults to layer name.
    state.open_build_tin_dialog(&cad_id).unwrap();
    let dlg = state.build_tin_dialog.as_ref().unwrap();
    assert!(dlg.create_new_group);
    assert!(dlg.new_group_name.is_empty());
    assert_eq!(dlg.surface_name, "TOPO");

    // Empty group or surface name must be rejected.
    assert!(state
        .build_surface_from_cad_layer_with_options(&cad_id, "TOPO", "   ")
        .is_err());
    assert!(state
        .build_surface_from_cad_layer_with_options(&cad_id, "  ", "Pit_Surfaces")
        .is_err());

    // Build with custom group & custom surface name.
    let sid1 = state
        .build_surface_from_cad_layer_with_options(&cad_id, "TOPO_DEC", "Pit_Surfaces")
        .unwrap();
    let s1 = state.surfaces.iter().find(|s| s.id == sid1).unwrap();
    assert_eq!(s1.name, "TOPO_DEC");
    assert_eq!(s1.resolved_group_name(), "Pit_Surfaces");

    // Case 2: Surface group already exists -> dialog defaults to dropdown selecting existing group.
    state.open_build_tin_dialog(&cad_id).unwrap();
    let dlg2 = state.build_tin_dialog.as_ref().unwrap();
    assert!(!dlg2.create_new_group);
    assert_eq!(dlg2.selected_group, "Pit_Surfaces");
    assert_eq!(dlg2.surface_name, "TOPO");

    let _ = fs::remove_file(&dxf_path);
}

#[test]
fn build_tin_dialog_switches_source_group_and_layer_and_preserves_custom_name() {
    let dxf_a = temp_test_path("build_tin_src_group_a.dxf");
    let dxf_b = temp_test_path("build_tin_src_group_b.dxf");
    write_surface_with_embedded_polygons_dxf(&dxf_a, 500_000.0, 9_800_000.0);
    write_surface_with_embedded_polygons_dxf(&dxf_b, 501_000.0, 9_800_000.0);

    let mut state = AppState::new();
    state.import_cad_file(&dxf_a).unwrap();
    state.import_cad_file(&dxf_b).unwrap();

    // Rename layer in group B so we can assert distinct layer names across groups.
    let group_b_name = dxf_b
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap()
        .to_string();
    let layer_a_id = state
        .boundaries
        .iter()
        .find(|b| b.resolved_file_group() != group_b_name && b.name == "TOPO")
        .unwrap()
        .id
        .clone();
    let layer_b = state
        .boundaries
        .iter_mut()
        .find(|b| b.resolved_file_group() == group_b_name && b.name == "TOPO")
        .unwrap();
    layer_b.name = "PIT_DESIGN".to_string();
    let layer_b_id = layer_b.id.clone();

    // Opening directly for layer B (right-click flow) selects group B & PIT_DESIGN automatically.
    state.open_build_tin_dialog(&layer_b_id).unwrap();
    let dlg = state.build_tin_dialog.as_ref().unwrap();
    match &dlg.source {
        havex_app::state::BuildSurfaceDialogSource::CadLayer {
            cad_layer_id,
            source_layer_name,
        } => {
            assert_eq!(cad_layer_id, &layer_b_id);
            assert_eq!(source_layer_name, "PIT_DESIGN");
        }
        other => panic!("expected CadLayer source, got {other:?}"),
    }
    assert_eq!(dlg.surface_name, "PIT_DESIGN");

    // Switching source layer to group A updates source + default surface_name when unedited.
    state.set_build_tin_source_cad_layer(&layer_a_id).unwrap();
    let dlg = state.build_tin_dialog.as_ref().unwrap();
    match &dlg.source {
        havex_app::state::BuildSurfaceDialogSource::CadLayer {
            cad_layer_id,
            source_layer_name,
        } => {
            assert_eq!(cad_layer_id, &layer_a_id);
            assert_eq!(source_layer_name, "TOPO");
        }
        other => panic!("expected CadLayer source, got {other:?}"),
    }
    assert_eq!(dlg.surface_name, "TOPO");

    // Once user types a custom surface name, switching source layer preserves it.
    state.build_tin_dialog.as_mut().unwrap().surface_name = "CUSTOM_SURF".to_string();
    state.set_build_tin_source_cad_layer(&layer_b_id).unwrap();
    let dlg = state.build_tin_dialog.as_ref().unwrap();
    assert_eq!(dlg.surface_name, "CUSTOM_SURF");

    // Ribbon resolver picks a layer from the selected CAD group when a CAD group is selected,
    // and picks the exact layer when a CAD layer is selected.
    state.selected_tree_item = Some(havex_app::state::SelectedTreeItem::CadFile(
        group_b_name.clone(),
    ));
    let resolved_from_group =
        havex_app::panels::ribbon::resolve_build_tin_cad_layer_id(&state).unwrap();
    let resolved_bnd = state
        .boundaries
        .iter()
        .find(|b| b.id == resolved_from_group)
        .unwrap();
    assert_eq!(resolved_bnd.resolved_file_group(), group_b_name);
    assert!(resolved_bnd.can_build_surface());

    state.selected_tree_item = Some(havex_app::state::SelectedTreeItem::CadLayer(
        layer_b_id.clone(),
    ));
    let resolved_from_layer = havex_app::panels::ribbon::resolve_build_tin_cad_layer_id(&state);
    assert_eq!(resolved_from_layer.as_deref(), Some(layer_b_id.as_str()));

    let _ = fs::remove_file(&dxf_a);
    let _ = fs::remove_file(&dxf_b);
}

#[test]
fn drag_and_drop_dgn_opens_import_group_and_dxf_prompts_target_group() {
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;
    let dgn_path = temp_test_path("drag_drop_design.dgn");
    let dxf_path_1 = temp_test_path("drag_drop_a.dxf");
    let dxf_path_2 = temp_test_path("drag_drop_b.dxf");
    write_multi_layer_synthetic_dgn(&dgn_path, 2);
    write_surface_with_embedded_polygons_dxf(&dxf_path_1, e0, n0);
    write_surface_with_embedded_polygons_dxf(&dxf_path_2, e0 + 500.0, n0);

    let mut state = AppState::new();

    // Unsupported extension reports error and does not open any modal.
    state.handle_dropped_files(vec![std::path::PathBuf::from("notes.txt")]);
    assert!(state.last_error.is_some());
    assert!(state.dgn_import_modal.is_none());
    assert!(state.dxf_import_group_dialog.is_none());

    // Dropping .dgn automatically opens the Import CAD Group (.dgn) modal (`target_group = None`).
    state.handle_dropped_files(vec![dgn_path.clone()]);
    assert!(state.last_error.is_none());
    let dgn_modal = state.dgn_import_modal.as_ref().unwrap();
    assert_eq!(dgn_modal.path, dgn_path);
    assert!(dgn_modal.target_group.is_none());
    assert!(!dgn_modal.import_as_boundary);
    assert_eq!(dgn_modal.summary.layers.len(), 2);
    state.dgn_import_modal = None;

    // Dropping .dxf when no CAD groups exist opens the group dialog in "new group" mode.
    state.handle_dropped_files(vec![dxf_path_1.clone(), dxf_path_2.clone()]);
    let dxf_dlg = state.dxf_import_group_dialog.as_ref().unwrap();
    assert!(dxf_dlg.create_new_group);
    assert_eq!(dxf_dlg.paths.len(), 2);
    assert_eq!(dxf_dlg.new_group_name, "drag_drop_a.hvxgrp");

    // Empty group name is rejected.
    assert!(state
        .confirm_dxf_import_group(vec![dxf_path_1.clone()], "   ")
        .is_err());

    // Confirming queues both DXF files into the chosen group and imports them via background worker.
    let queued = state
        .confirm_dxf_import_group(vec![dxf_path_1.clone(), dxf_path_2.clone()], "Pit_CAD")
        .unwrap();
    assert_eq!(queued, 2);
    state.dxf_import_group_dialog = None;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while state.worker.is_busy() || state.boundaries.len() < 6 {
        state.poll_worker(16.0 / 9.0);
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for queued DXF drop imports"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    assert_eq!(state.boundaries.len(), 6);
    assert!(state
        .boundaries
        .iter()
        .all(|b| b.resolved_file_group() == "Pit_CAD"));

    // Dropping another .dxf now that "Pit_CAD" exists defaults to selecting the existing group.
    state.handle_dropped_files(vec![dxf_path_1.clone()]);
    let dxf_dlg_2 = state.dxf_import_group_dialog.as_ref().unwrap();
    assert!(!dxf_dlg_2.create_new_group);
    assert_eq!(dxf_dlg_2.selected_group, "Pit_CAD");

    let _ = fs::remove_file(&dgn_path);
    let _ = fs::remove_file(&dxf_path_1);
    let _ = fs::remove_file(&dxf_path_2);
}

#[test]
fn layer_tree_groups_and_items_are_always_sorted_ascending() {
    let dxf_path = temp_test_path("sort_asc_cad.dxf");
    write_surface_with_embedded_polygons_dxf(&dxf_path, 500_000.0, 9_800_000.0);

    let mut state = AppState::new();
    // Create CAD groups out of order (mixed case)
    state.create_cad_group("Zeta_Group").unwrap();
    state.create_cad_group("alpha_group").unwrap();
    state.create_cad_group("Mid_Group").unwrap();
    state
        .import_cad_file_into_group(&dxf_path, Some("Mid_Group"))
        .unwrap();

    let cad_groups = state.ordered_cad_groups();
    let cad_group_names: Vec<&str> = cad_groups.iter().map(|(g, _)| g.as_str()).collect();
    assert_eq!(
        cad_group_names,
        vec!["alpha_group", "Mid_Group", "Zeta_Group"]
    );

    let mid_indices = &cad_groups[1].1;
    let mid_layer_names: Vec<&str> = mid_indices
        .iter()
        .map(|&i| state.boundaries[i].name.as_str())
        .collect();
    let mut expected_layers = mid_layer_names.clone();
    expected_layers.sort_by_key(|s| s.to_ascii_lowercase());
    assert_eq!(mid_layer_names, expected_layers);

    // Create Surface groups and surfaces out of order
    let cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO")
        .unwrap()
        .id
        .clone();
    state.create_surface_group("Surf_Z").unwrap();
    state.create_surface_group("surf_a").unwrap();
    state
        .build_surface_from_cad_layer_with_options(&cad_id, "TOPO_Z", "Surf_M")
        .unwrap();
    state
        .build_surface_from_cad_layer_with_options(&cad_id, "topo_a", "Surf_M")
        .unwrap();
    state
        .build_surface_from_cad_layer_with_options(&cad_id, "TOPO_M", "Surf_M")
        .unwrap();

    let surf_groups = state.ordered_surface_groups();
    let surf_group_names: Vec<&str> = surf_groups.iter().map(|(g, _)| g.as_str()).collect();
    assert_eq!(surf_group_names, vec!["surf_a", "Surf_M", "Surf_Z"]);

    let surf_m_names: Vec<&str> = surf_groups[1]
        .1
        .iter()
        .map(|&i| state.surfaces[i].name.as_str())
        .collect();
    assert_eq!(surf_m_names, vec!["topo_a", "TOPO_M", "TOPO_Z"]);

    let _ = fs::remove_file(&dxf_path);
}
