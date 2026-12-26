#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_app::state::{
    AppState, BuildSurfaceCropMode, BuildTinPreviewStatus, InteractionMode,
    BUILD_TIN_PREVIEW_LAYER_ID, HVXSFC_AUTO_COLD_SURFACE_THRESHOLD,
};
use havex_app::worker::{BakeSurfaceOptions, BuildSurfaceSourcePayload};
use havex_geom::{BoundaryPolygon, SectionPolyline, Vec2, Vec3};
use havex_io::{
    inspect_hvxsfc_file, write_hvxsfc_file, HvxSfcSurfaceInput, RawImportData, SafeWriteOptions,
    SurfaceConflictPolicy, PROJECT_SURFACE_DIR,
};
use havex_render::LineKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "havex_hvxsfc_residency_{prefix}_{}_{n}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn build_plane_tin(e0: f64, n0: f64, size: f64, z: f64) -> havex_geom::TinMesh {
    let pts = vec![
        Vec3::new(e0, n0, z),
        Vec3::new(e0 + size, n0, z),
        Vec3::new(e0 + size, n0 + size, z),
        Vec3::new(e0, n0 + size, z),
    ];
    havex_geom::build_cdt(&pts, &[], 1e-10).unwrap()
}

#[test]
fn bake_tin_with_trim_and_crop_into_project_surface_hvxsfc() {
    let project_dir = unique_temp_dir("bake");
    let mut state = AppState::new();
    state.project_dir = Some(project_dir.clone());

    // Concave L-shape point grid at UTM coordinates (convex hull = 8200 m^2, true L-shape = 6400 m^2).
    let mut pts = Vec::new();
    for iy in 0..=5 {
        for ix in 0..=5 {
            let lx = ix as f64 * 20.0;
            let ly = iy as f64 * 20.0;
            if lx > 40.0 && ly > 40.0 {
                continue;
            }
            pts.push(Vec3::new(UTM_E + lx, UTM_N + ly, 100.0));
        }
    }

    // Crop polygon: [0..=40] x [0..=80] -> area 3200 m^2 inside the trimmed L-shape.
    let crop_poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E, UTM_N),
            Vec2::new(UTM_E + 40.0, UTM_N),
            Vec2::new(UTM_E + 40.0, UTM_N + 80.0),
            Vec2::new(UTM_E, UTM_N + 80.0),
        ],
        holes: Vec::new(),
    };

    let target_path = state.resolve_hvxsfc_group_path("topo").unwrap();
    assert_eq!(
        target_path,
        project_dir.join(PROJECT_SURFACE_DIR).join("topo.hvxsfc")
    );

    let sid = state
        .build_and_save_surface_sync(
            BuildSurfaceSourcePayload::CadLayer {
                cad_layer_id: "cad_001".to_string(),
                source_layer_name: "TOPO_RAW".to_string(),
                raw: RawImportData {
                    points: havex_geom::PointCloud {
                        points: pts,
                        layers: Vec::new(),
                    },
                    ..Default::default()
                },
                source_path: None,
                source_sha256: None,
            },
            BakeSurfaceOptions {
                surface_name: "TOPO_BAKED".to_string(),
                solid_color: [0.42, 0.72, 0.48, 1.0],
                conflict_policy: SurfaceConflictPolicy::Overwrite,
                trim_max_edge_enabled: true,
                trim_max_edge_length_m: 25.0,
                trim_preserve_breaklines: true,
                trim_boundary_only: true,
                crop_polygons: vec![crop_poly],
                exclude_polygons: Vec::new(),
            },
            "topo",
            Some(target_path.clone()),
        )
        .unwrap();

    assert!(
        target_path.is_file(),
        "expected surface/topo.hvxsfc on disk"
    );
    let surf = state.surfaces.iter().find(|s| s.id == sid).unwrap();
    assert!(!surf.is_cold());
    assert!(surf.hvxsfc_cold_source.is_some());
    assert_eq!(surf.group_name.as_deref(), Some("topo"));
    assert!(
        (surf.active_area_2d_m2 - 3200.0).abs() < 1e-3,
        "expected baked trimmed+cropped area 3200 m^2, got {}",
        surf.active_area_2d_m2
    );

    // Inspect the written .hvxsfc TOC directly to confirm metadata persisted cleanly.
    let index = inspect_hvxsfc_file(&target_path).unwrap();
    assert_eq!(index.surfaces.len(), 1);
    assert_eq!(index.surfaces[0].name, "TOPO_BAKED");
    assert!((index.surfaces[0].area_2d_m2 - 3200.0).abs() < 1e-3);

    let _ = std::fs::remove_dir_all(&project_dir);
}

#[test]
fn hvxsfc_over_threshold_loads_cold_hydrates_on_toggle_and_evicts_lru() {
    let dir = unique_temp_dir("residency");
    let sfc_path = dir.join("pit_surfaces.hvxsfc");

    let count = HVXSFC_AUTO_COLD_SURFACE_THRESHOLD + 1; // 4 surfaces > 3 threshold
    let mut inputs = Vec::new();
    for i in 0..count {
        let z = 100.0 - (i as f64) * 10.0;
        inputs.push(HvxSfcSurfaceInput {
            name: format!("SURF_{i}"),
            tin: build_plane_tin(UTM_E, UTM_N, 100.0, z),
            solid_color: [0.5, 0.6, 0.7, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        });
    }
    let safe_opts = SafeWriteOptions {
        backup_dir: None,
        max_backups: 0,
        expected_fingerprint: None,
    };
    write_hvxsfc_file(&sfc_path, None, &inputs, &safe_opts).unwrap();

    let mut state = AppState::new();
    let loaded = state.open_hvxsfc_file(sfc_path.clone()).unwrap();
    assert_eq!(loaded, count);
    assert_eq!(state.surfaces.len(), count);

    // All surfaces must start Cold (`tin == None`, `visible == false`), yet report TOC metadata.
    for s in &state.surfaces {
        assert!(s.is_cold(), "surface '{}' should start Cold", s.name);
        assert!(s.tin.is_none());
        assert!(s.bvh.is_none());
        assert!(!s.visible);
        assert_eq!(s.triangle_count(), 2);
        assert_eq!(s.vertex_count(), 4);
        assert!(s.bounds_aabb().is_some());
    }

    // Hydrate SURF_0 and SURF_1 by toggling visible.
    let id0 = state.surfaces[0].id.clone();
    let id1 = state.surfaces[1].id.clone();
    state.surfaces[0].visible = true;
    state.sync_surface_layer(&id0).unwrap();
    assert!(!state.surfaces[0].is_cold());
    assert!(state.surfaces[0].tin.is_some());
    let single_ram = state.surfaces[0].estimated_ram_bytes;
    assert!(single_ram > 0);

    state.surfaces[1].visible = true;
    state.sync_surface_layer(&id1).unwrap();
    assert!(!state.surfaces[1].is_cold());
    assert!(state.surfaces[1].tin.is_some());

    // Configure budget to fit ONLY 1 hidden Warm surface -> hiding SURF_0 then SURF_1 must evict SURF_0 (oldest LRU).
    state.surface_warm_cache_budget_bytes = single_ram;

    state.surfaces[0].visible = false;
    state.sync_surface_layer(&id0).unwrap();
    // SURF_0 is hidden Warm (fits in budget alone).
    assert!(state.surfaces[0].tin.is_some());

    state.surfaces[1].visible = false;
    state.sync_surface_layer(&id1).unwrap();
    // Now total hidden Warm = 2 * single_ram > budget -> oldest (SURF_0) must be evicted back to Cold,
    // while newer (SURF_1) stays Warm!
    assert!(
        state.surfaces[0].is_cold(),
        "oldest hidden surface SURF_0 should have been evicted to Cold"
    );
    assert!(state.surfaces[0].tin.is_none());
    assert!(state.mesh_manager.get(&id0).is_none());
    assert!(
        !state.surfaces[1].is_cold(),
        "most recently hidden surface SURF_1 should remain Warm"
    );
    assert!(state.surfaces[1].tin.is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cold_surfaces_auto_hydrate_for_volume_and_cross_section() {
    let dir = unique_temp_dir("auto_hydrate");
    let sfc_path = dir.join("pit_calc.hvxsfc");

    // 4 surfaces so they open Cold automatically:
    // TOPO at Z=120, PIT_BASE at Z=100 (100x100m -> exact Cut volume = 200,000 BCM).
    let inputs = vec![
        HvxSfcSurfaceInput {
            name: "TOPO".to_string(),
            tin: build_plane_tin(UTM_E, UTM_N, 100.0, 120.0),
            solid_color: [0.4, 0.7, 0.4, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        },
        HvxSfcSurfaceInput {
            name: "PIT_BASE".to_string(),
            tin: build_plane_tin(UTM_E, UTM_N, 100.0, 100.0),
            solid_color: [0.7, 0.5, 0.3, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        },
        HvxSfcSurfaceInput {
            name: "SEAM_A_ROOF".to_string(),
            tin: build_plane_tin(UTM_E, UTM_N, 100.0, 110.0),
            solid_color: [0.2, 0.2, 0.2, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        },
        HvxSfcSurfaceInput {
            name: "SEAM_A_FLOOR".to_string(),
            tin: build_plane_tin(UTM_E, UTM_N, 100.0, 106.0),
            solid_color: [0.1, 0.1, 0.1, 1.0],
            audit_recipe: None,
            source_file: None,
            source_sha256: None,
        },
    ];
    let safe_opts = SafeWriteOptions {
        backup_dir: None,
        max_backups: 0,
        expected_fingerprint: None,
    };
    write_hvxsfc_file(&sfc_path, None, &inputs, &safe_opts).unwrap();

    let mut state = AppState::new();
    state.open_hvxsfc_file(sfc_path).unwrap();
    assert!(state.surfaces.iter().all(|s| s.is_cold()));

    let topo_id = state.surfaces[0].id.clone();
    let base_id = state.surfaces[1].id.clone();

    // 1. Cut/Fill Volume on Cold surfaces -> auto-hydrates and computes exact 200,000 BCM.
    state.volume.cut_fill_top_id = Some(topo_id.clone());
    state.volume.cut_fill_bottom_id = Some(base_id.clone());
    let vol = state.compute_cut_fill_sync().unwrap();
    assert!(
        (vol.cut_volume_bcm - 200_000.0).abs() < 1e-3,
        "expected 200,000 BCM cut volume, got {}",
        vol.cut_volume_bcm
    );
    assert!(!state.surfaces[0].is_cold());
    assert!(!state.surfaces[1].is_cold());

    // 2. Cross-Section on remaining Cold surfaces (SEAM_A_ROOF as topo, SEAM_A_FLOOR as pit_base).
    let roof_id = state.surfaces[2].id.clone();
    let floor_id = state.surfaces[3].id.clone();
    assert!(state.surfaces[2].is_cold());
    assert!(state.surfaces[3].is_cold());

    let cut_line = SectionPolyline::new(vec![
        Vec2::new(UTM_E, UTM_N + 50.0),
        Vec2::new(UTM_E + 100.0, UTM_N + 50.0),
    ])
    .unwrap();
    state.set_section_polyline(cut_line);
    state.section.topo_layer_id = Some(roof_id);
    state.section.pit_base_layer_id = Some(floor_id);
    state.slice_active_section_sync().unwrap();

    assert!(!state.surfaces[2].is_cold());
    assert!(!state.surfaces[3].is_cold());
    let disp = state.section.display.as_ref().unwrap();
    let topo_prof = disp.result.topo.as_ref().unwrap();
    assert!(!topo_prof.segments.is_empty());
    let z_first = topo_prof.segments[0].samples[0].z;
    assert!((z_first - 110.0).abs() < 1e-6);

    let _ = std::fs::remove_dir_all(&dir);
}

fn wait_for_worker_idle(state: &mut AppState) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while state.worker.is_busy() {
        let _ = state.poll_worker(16.0 / 9.0);
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for background worker"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = state.poll_worker(16.0 / 9.0);
}

fn write_dxf_points_and_polygons(
    path: &std::path::Path,
    points_layer: &str,
    polys: &[(&str, &[(f64, f64)])],
) {
    let mut out = String::from("0\nSECTION\n2\nENTITIES\n");
    for iy in 0..=4 {
        for ix in 0..=4 {
            let x = UTM_E + ix as f64 * 25.0;
            let y = UTM_N + iy as f64 * 25.0;
            out.push_str(&format!(
                "0\nPOINT\n8\n{points_layer}\n10\n{x}\n20\n{y}\n30\n100.0\n"
            ));
        }
    }
    for (layer, ring) in polys {
        out.push_str(&format!(
            "0\nLWPOLYLINE\n8\n{layer}\n90\n{}\n70\n1\n38\n100.0\n",
            ring.len()
        ));
        for &(x, y) in *ring {
            out.push_str(&format!("10\n{x}\n20\n{y}\n"));
        }
    }
    out.push_str("0\nENDSEC\n0\nEOF\n");
    std::fs::write(path, out).unwrap();
}

#[test]
fn bake_tin_with_own_polygon_crop_mode() {
    let dir = unique_temp_dir("own_poly_crop");
    let dxf_path = dir.join("topo_own_poly.dxf");
    let poly = [
        (UTM_E + 25.0, UTM_N + 25.0),
        (UTM_E + 75.0, UTM_N + 25.0),
        (UTM_E + 75.0, UTM_N + 75.0),
        (UTM_E + 25.0, UTM_N + 75.0),
    ];
    write_dxf_points_and_polygons(&dxf_path, "TOPO_OWN", &[("TOPO_OWN", &poly)]);

    let mut state = AppState::new();
    state.project_dir = Some(dir.clone());
    state.import_cad_file(&dxf_path).unwrap();

    let cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO_OWN")
        .unwrap()
        .id
        .clone();

    state.open_build_tin_dialog(&cad_id).unwrap();
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        assert_eq!(dlg.crop_mode, BuildSurfaceCropMode::OwnPolygon);
        dlg.crop_enabled = true;
        dlg.create_new_group = true;
        dlg.new_group_name = "topo_own".to_string();
        dlg.surface_name = "TOPO_OWN_CROPPED".to_string();
    }

    state.confirm_build_tin_dialog().unwrap();
    wait_for_worker_idle(&mut state);
    assert!(
        state.last_error.is_none(),
        "unexpected error: {:?}",
        state.last_error
    );

    let surf = state
        .surfaces
        .iter()
        .find(|s| s.name == "TOPO_OWN_CROPPED")
        .expect("expected baked surface");
    assert!(
        (surf.active_area_2d_m2 - 2500.0).abs() < 1e-2,
        "expected OwnPolygon cropped area 2500 m^2, got {}",
        surf.active_area_2d_m2
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pick_surface_crop_boundary_in_viewport_and_bake_cropped_tin() {
    let dir = unique_temp_dir("pick_crop_3d");
    let dxf_path = dir.join("topo_and_blocks.dxf");
    let poly_a = [
        (UTM_E, UTM_N),
        (UTM_E + 40.0, UTM_N),
        (UTM_E + 40.0, UTM_N + 50.0),
        (UTM_E, UTM_N + 50.0),
    ];
    let poly_b = [
        (UTM_E + 60.0, UTM_N),
        (UTM_E + 100.0, UTM_N),
        (UTM_E + 100.0, UTM_N + 50.0),
        (UTM_E + 60.0, UTM_N + 50.0),
    ];
    write_dxf_points_and_polygons(
        &dxf_path,
        "TOPO_PTS",
        &[("BLOCKS", &poly_a), ("BLOCKS", &poly_b)],
    );

    let mut state = AppState::new();
    state.project_dir = Some(dir.clone());
    state.import_cad_file(&dxf_path).unwrap();

    let topo_cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO_PTS")
        .unwrap()
        .id
        .clone();
    let blocks_cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "BLOCKS")
        .unwrap()
        .id
        .clone();
    state
        .boundaries
        .iter_mut()
        .find(|b| b.id == blocks_cad_id)
        .unwrap()
        .visible = true;

    state.open_build_tin_dialog(&topo_cad_id).unwrap();
    assert_eq!(
        state.build_tin_dialog.as_ref().unwrap().crop_mode,
        BuildSurfaceCropMode::BoundaryLayer
    );

    state.begin_pick_surface_crop_boundary().unwrap();
    assert!(matches!(
        state.interaction_mode,
        InteractionMode::PickSurfaceCropBoundary { .. }
    ));

    let picked = state
        .toggle_pick_surface_crop_boundary_xy(Vec2::new(UTM_E + 20.0, UTM_N + 25.0))
        .unwrap();
    assert!(
        matches!(picked, Some((ref bid, _, true)) if bid == &blocks_cad_id),
        "expected polygon A in BLOCKS to be selected, got {picked:?}"
    );

    assert!(state.commit_pick_surface_crop_boundary().unwrap());
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);

    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        assert!(dlg.crop_enabled);
        assert_eq!(dlg.crop_mode, BuildSurfaceCropMode::PickedInViewport);
        assert_eq!(dlg.crop_picked_polygons.len(), 1);
        dlg.create_new_group = true;
        dlg.new_group_name = "topo_picked".to_string();
        dlg.surface_name = "TOPO_PICKED_CROPPED".to_string();
    }

    state.confirm_build_tin_dialog().unwrap();
    wait_for_worker_idle(&mut state);
    assert!(
        state.last_error.is_none(),
        "unexpected error: {:?}",
        state.last_error
    );

    let surf = state
        .surfaces
        .iter()
        .find(|s| s.name == "TOPO_PICKED_CROPPED")
        .expect("expected baked surface");
    assert!(
        (surf.active_area_2d_m2 - 2000.0).abs() < 1e-2,
        "expected PickedInViewport cropped area 2000 m^2, got {}",
        surf.active_area_2d_m2
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tree_collapse_generation_increments_on_project_load() {
    let dir = unique_temp_dir("tree_collapse_gen");
    let mut state = AppState::new();
    assert_eq!(state.tree_collapse_generation, 0);

    state.project_dir = Some(dir.clone());
    state.dispatch_save_project(dir.clone());
    wait_for_worker_idle(&mut state);

    let mut reopened = AppState::new();
    assert_eq!(reopened.tree_collapse_generation, 0);
    let _kind = reopened.open_project_folder(dir.clone());
    assert!(
        reopened.tree_collapse_generation >= 1,
        "expected tree_collapse_generation to increment on open_project_folder"
    );
    let gen_after_open = reopened.tree_collapse_generation;
    wait_for_worker_idle(&mut reopened);
    assert!(
        reopened.tree_collapse_generation > gen_after_open,
        "expected tree_collapse_generation to increment again when loaded project is applied"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_tin_dialog_live_preview_updates_with_trim_crop_and_cleans_up() {
    let dir = unique_temp_dir("live_preview_tin");
    let dxf_path = dir.join("topo_live_preview.dxf");
    let poly = [
        (UTM_E + 25.0, UTM_N + 25.0),
        (UTM_E + 75.0, UTM_N + 25.0),
        (UTM_E + 75.0, UTM_N + 75.0),
        (UTM_E + 25.0, UTM_N + 75.0),
    ];
    write_dxf_points_and_polygons(&dxf_path, "TOPO_PREV", &[("TOPO_PREV", &poly)]);

    let mut state = AppState::new();
    state.import_cad_file(&dxf_path).unwrap();
    let cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO_PREV")
        .unwrap()
        .id
        .clone();

    // 1. Open dialog and build initial uncropped/untrimmed preview
    state.open_build_tin_dialog(&cad_id).unwrap();
    state.refresh_build_tin_preview_sync().unwrap();
    assert!(state.build_tin_preview.has_cached_base_tin());
    assert!(state.mesh_manager.get(BUILD_TIN_PREVIEW_LAYER_ID).is_some());
    assert!(state
        .line_manager
        .get(BUILD_TIN_PREVIEW_LAYER_ID, LineKind::Wireframe)
        .is_some());

    let (base_tri, base_area) = match &state.build_tin_preview.status {
        BuildTinPreviewStatus::Ready {
            triangle_count,
            area_2d_m2,
            ..
        } => (*triangle_count, *area_2d_m2),
        other => panic!("expected Ready preview status, got {other:?}"),
    };
    assert!(base_tri > 0);
    assert!(
        (base_area - 10_000.0).abs() < 1e-2,
        "expected uncropped 100x100m preview area ~10000 m^2, got {base_area}"
    );

    // 2. Enable OwnPolygon crop and verify live preview area drops to 2500 m^2
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        dlg.crop_enabled = true;
        dlg.crop_mode = BuildSurfaceCropMode::OwnPolygon;
    }
    state.refresh_build_tin_preview_sync().unwrap();
    match &state.build_tin_preview.status {
        BuildTinPreviewStatus::Ready { area_2d_m2, .. } => {
            assert!(
                (*area_2d_m2 - 2500.0).abs() < 1e-2,
                "expected OwnPolygon live preview area 2500 m^2, got {area_2d_m2}"
            );
        }
        other => panic!("expected Ready cropped preview status, got {other:?}"),
    }

    // 3. Toggle wireframe off and update solid color via poll_build_tin_preview (style-only)
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        dlg.preview_wireframe = false;
        dlg.solid_color = [0.9, 0.2, 0.2, 1.0];
    }
    state.poll_build_tin_preview(16.0 / 9.0);
    assert!(
        !state
            .line_manager
            .get(BUILD_TIN_PREVIEW_LAYER_ID, LineKind::Wireframe)
            .unwrap()
            .visible
    );

    // 4. Enable aggressive trim that removes all triangles -> Error status & hidden preview mesh
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        dlg.crop_enabled = false;
        dlg.trim_max_edge_enabled = true;
        dlg.trim_max_edge_length_m = 1.0;
        dlg.trim_preserve_breaklines = false;
    }
    assert!(state.refresh_build_tin_preview_sync().is_err());
    assert!(matches!(
        state.build_tin_preview.status,
        BuildTinPreviewStatus::Error(_)
    ));
    assert!(state.mesh_manager.get(BUILD_TIN_PREVIEW_LAYER_ID).is_none());

    // 5. Close dialog -> preview layers removed & cached base TIN freed
    state.close_build_tin_dialog();
    assert!(!state.build_tin_preview.has_cached_base_tin());
    assert!(state.mesh_manager.get(BUILD_TIN_PREVIEW_LAYER_ID).is_none());
    assert!(state
        .line_manager
        .get(BUILD_TIN_PREVIEW_LAYER_ID, LineKind::Wireframe)
        .is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_tin_with_boundary_polygon_does_not_extrapolate_into_empty_area() {
    let dir = unique_temp_dir("no_extrapolate_empty_area");
    let dxf_path = dir.join("partial_data_with_boundary.dxf");

    // Survey points cover ONLY the left half: X in [0, 50], Y in [0, 100] (area = 5000 m^2).
    // Closed boundary polygon in the SAME layer covers [0, 100] x [0, 100] (right half [50, 100] is empty).
    let mut out = String::from("0\nSECTION\n2\nENTITIES\n");
    for iy in 0..=4 {
        for ix in 0..=2 {
            let x = UTM_E + ix as f64 * 25.0;
            let y = UTM_N + iy as f64 * 25.0;
            out.push_str(&format!(
                "0\nPOINT\n8\nTOPO_PARTIAL\n10\n{x}\n20\n{y}\n30\n100.0\n"
            ));
        }
    }
    let boundary = [
        (UTM_E, UTM_N),
        (UTM_E + 100.0, UTM_N),
        (UTM_E + 100.0, UTM_N + 100.0),
        (UTM_E, UTM_N + 100.0),
    ];
    out.push_str("0\nLWPOLYLINE\n8\nTOPO_PARTIAL\n90\n4\n70\n1\n38\n0.0\n");
    for &(x, y) in &boundary {
        out.push_str(&format!("10\n{x}\n20\n{y}\n"));
    }
    // Separate CAD layer containing ONLY a single 50x50 closed 3D polygon (fallback test).
    let solo = [
        (UTM_E, UTM_N),
        (UTM_E + 50.0, UTM_N),
        (UTM_E + 50.0, UTM_N + 50.0),
        (UTM_E, UTM_N + 50.0),
    ];
    out.push_str("0\nLWPOLYLINE\n8\nSOLO_PAD\n90\n4\n70\n1\n38\n120.0\n");
    for &(x, y) in &solo {
        out.push_str(&format!("10\n{x}\n20\n{y}\n"));
    }
    out.push_str("0\nENDSEC\n0\nEOF\n");
    std::fs::write(&dxf_path, out).unwrap();

    let mut state = AppState::new();
    state.project_dir = Some(dir.clone());
    state.import_cad_file(&dxf_path).unwrap();

    let partial_cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO_PARTIAL")
        .unwrap()
        .id
        .clone();

    state.open_build_tin_dialog(&partial_cad_id).unwrap();

    // 1. Open preview initially with crop OFF (warms base_tin cache), then turn crop ON (OwnPolygon).
    state.refresh_build_tin_preview_sync().unwrap();
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        assert_eq!(dlg.crop_mode, BuildSurfaceCropMode::OwnPolygon);
        dlg.crop_enabled = true;
        dlg.create_new_group = true;
        dlg.new_group_name = "topo_partial".to_string();
        dlg.surface_name = "TOPO_NO_EXTRAP".to_string();
    }
    state.refresh_build_tin_preview_sync().unwrap();
    match &state.build_tin_preview.status {
        BuildTinPreviewStatus::Ready { area_2d_m2, .. } => {
            assert!(
                (*area_2d_m2 - 5000.0).abs() < 1e-2,
                "preview must NOT extrapolate into empty right half: expected 5000 m^2, got {area_2d_m2}"
            );
        }
        other => panic!("expected Ready preview status, got {other:?}"),
    }

    // 2. Bake surface and verify neither area nor vertex X extends past X = UTM_E + 50.0.
    state.confirm_build_tin_dialog().unwrap();
    wait_for_worker_idle(&mut state);
    assert!(
        state.last_error.is_none(),
        "unexpected error: {:?}",
        state.last_error
    );
    let surf = state
        .surfaces
        .iter()
        .find(|s| s.name == "TOPO_NO_EXTRAP")
        .expect("expected baked surface");
    assert!(
        (surf.active_area_2d_m2 - 5000.0).abs() < 1e-2,
        "baked surface must NOT extrapolate into empty right half: expected 5000 m^2, got {}",
        surf.active_area_2d_m2
    );
    let tin = surf.active_tin().expect("baked surface should be Hot");
    assert!(
        tin.aabb.max.x <= UTM_E + 50.0 + 1e-6,
        "baked surface max X {} exceeded data extent {}",
        tin.aabb.max.x,
        UTM_E + 50.0
    );

    // 3. Single-polygon layer with OwnPolygon crop must still succeed via fallback.
    let solo_cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "SOLO_PAD")
        .unwrap()
        .id
        .clone();
    state.open_build_tin_dialog(&solo_cad_id).unwrap();
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        dlg.crop_enabled = true;
        dlg.create_new_group = false;
        dlg.selected_group = "topo_partial".to_string();
        dlg.surface_name = "SOLO_PAD_TIN".to_string();
    }
    state.confirm_build_tin_dialog().unwrap();
    wait_for_worker_idle(&mut state);
    assert!(
        state.last_error.is_none(),
        "solo polygon fallback failed: {:?}",
        state.last_error
    );
    let solo_surf = state
        .surfaces
        .iter()
        .find(|s| s.name == "SOLO_PAD_TIN")
        .expect("expected solo pad surface");
    assert!(
        (solo_surf.active_area_2d_m2 - 2500.0).abs() < 1e-2,
        "expected solo pad area 2500 m^2, got {}",
        solo_surf.active_area_2d_m2
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_tin_dialog_picked_inclusive_and_exclusive_hole_and_exclusive_only() {
    use havex_app::state::{BuildTinPreviewStatus, CropPolygonRole, PickedCropPolygon};

    let dir = unique_temp_dir("picked_inc_exc");
    let mut state = AppState::new();
    state.project_dir = Some(dir.clone());

    let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
    for iy in 0..=4 {
        for ix in 0..=4 {
            let x = UTM_E + ix as f64 * 25.0;
            let y = UTM_N + iy as f64 * 25.0;
            let z = 120.0 + ix as f64;
            dxf.push_str(&format!(
                "0\nPOINT\n8\nTOPO_PTS\n10\n{x:.3}\n20\n{y:.3}\n30\n{z:.3}\n"
            ));
        }
    }
    // Outer inclusive polygon [10..90, 10..90] = 6400 m^2, inner hole [40..60, 40..60] = 400 m^2.
    let outer = [
        (UTM_E + 10.0, UTM_N + 10.0),
        (UTM_E + 90.0, UTM_N + 10.0),
        (UTM_E + 90.0, UTM_N + 90.0),
        (UTM_E + 10.0, UTM_N + 90.0),
    ];
    let hole = [
        (UTM_E + 40.0, UTM_N + 40.0),
        (UTM_E + 60.0, UTM_N + 40.0),
        (UTM_E + 60.0, UTM_N + 60.0),
        (UTM_E + 40.0, UTM_N + 60.0),
    ];
    for pts in [outer, hole] {
        dxf.push_str("0\nLWPOLYLINE\n8\nCROP_POLYS\n90\n4\n70\n1\n38\n120.0\n");
        for (x, y) in pts {
            dxf.push_str(&format!("10\n{x:.3}\n20\n{y:.3}\n"));
        }
    }
    dxf.push_str("0\nENDSEC\n0\nEOF\n");
    let dxf_path = dir.join("inc_exc.dxf");
    std::fs::write(&dxf_path, dxf).unwrap();

    state.dispatch_import_cad_file(dxf_path);
    wait_for_worker_idle(&mut state);

    let topo_cad_id = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOPO_PTS")
        .unwrap()
        .id
        .clone();
    let crop_bnd = state
        .boundaries
        .iter()
        .find(|b| b.name == "CROP_POLYS")
        .unwrap();
    let crop_cad_id = crop_bnd.id.clone();
    assert_eq!(crop_bnd.features.len(), 2);
    let (outer_fid, hole_fid) = if crop_bnd.features[0].area_2d > crop_bnd.features[1].area_2d {
        (crop_bnd.features[0].id, crop_bnd.features[1].id)
    } else {
        (crop_bnd.features[1].id, crop_bnd.features[0].id)
    };
    state
        .boundaries
        .iter_mut()
        .find(|b| b.id == crop_cad_id)
        .unwrap()
        .visible = true;

    // 1. Inclusive + Exclusive hole: preview & baked area must equal 6400 - 400 = 6000 m^2.
    state.open_build_tin_dialog(&topo_cad_id).unwrap();
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        dlg.crop_enabled = true;
        dlg.crop_mode = BuildSurfaceCropMode::PickedInViewport;
        dlg.crop_picked_polygons = vec![
            PickedCropPolygon {
                layer_id: crop_cad_id.clone(),
                feature_id: outer_fid,
                role: CropPolygonRole::Inclusive,
            },
            PickedCropPolygon {
                layer_id: crop_cad_id.clone(),
                feature_id: hole_fid,
                role: CropPolygonRole::Exclusive,
            },
        ];
        dlg.preview_enabled = true;
        dlg.create_new_group = true;
        dlg.new_group_name = "topo_holes".to_string();
        dlg.surface_name = "TOPO_INC_EXC".to_string();
    }
    state.refresh_build_tin_preview_sync().unwrap();
    match &state.build_tin_preview.status {
        BuildTinPreviewStatus::Ready { area_2d_m2, .. } => {
            assert!(
                (*area_2d_m2 - 6000.0).abs() < 1e-2,
                "expected preview area 6000 m^2, got {area_2d_m2}"
            );
        }
        other => panic!("expected Ready preview, got {other:?}"),
    }

    // Re-entering viewport pick and committing must preserve Exclusive role on hole_fid.
    state.begin_pick_surface_crop_boundary().unwrap();
    assert!(state.commit_pick_surface_crop_boundary().unwrap());
    {
        let dlg = state.build_tin_dialog.as_ref().unwrap();
        let hole_entry = dlg
            .crop_picked_polygons
            .iter()
            .find(|p| p.feature_id == hole_fid)
            .unwrap();
        assert_eq!(hole_entry.role, CropPolygonRole::Exclusive);
    }

    state.confirm_build_tin_dialog().unwrap();
    wait_for_worker_idle(&mut state);
    assert!(state.last_error.is_none(), "{:?}", state.last_error);
    let surf_inc_exc = state
        .surfaces
        .iter()
        .find(|s| s.name == "TOPO_INC_EXC")
        .expect("expected baked surface");
    assert!(
        (surf_inc_exc.active_area_2d_m2 - 6000.0).abs() < 1e-2,
        "expected baked area 6000 m^2, got {}",
        surf_inc_exc.active_area_2d_m2
    );

    // 2. Exclusive-only (0 Inclusive): punches hole in full 10000 m^2 TIN -> 9600 m^2.
    state.open_build_tin_dialog(&topo_cad_id).unwrap();
    {
        let dlg = state.build_tin_dialog.as_mut().unwrap();
        dlg.crop_enabled = true;
        dlg.crop_mode = BuildSurfaceCropMode::PickedInViewport;
        dlg.crop_picked_polygons = vec![PickedCropPolygon {
            layer_id: crop_cad_id.clone(),
            feature_id: hole_fid,
            role: CropPolygonRole::Exclusive,
        }];
        dlg.create_new_group = false;
        dlg.selected_group = "topo_holes".to_string();
        dlg.surface_name = "TOPO_EXC_ONLY".to_string();
    }
    state.confirm_build_tin_dialog().unwrap();
    wait_for_worker_idle(&mut state);
    assert!(state.last_error.is_none(), "{:?}", state.last_error);
    let surf_exc_only = state
        .surfaces
        .iter()
        .find(|s| s.name == "TOPO_EXC_ONLY")
        .expect("expected exclusive-only baked surface");
    assert!(
        (surf_exc_only.active_area_2d_m2 - 9600.0).abs() < 1e-2,
        "expected exclusive-only baked area 9600 m^2, got {}",
        surf_exc_only.active_area_2d_m2
    );

    let _ = std::fs::remove_dir_all(&dir);
}
