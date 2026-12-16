#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_app::state::{AppState, Measure3DResult, SurfaceColorChoice, MEASURE_OVERLAY_ID};
use havex_domain::BoundarySelection;
use havex_geom::{BoundaryFeature, BoundaryPolygon, RawTriangleMesh, TinMesh, Vec2, Vec3};
use havex_render::{ColorMode, LineKind, ShadingMode};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn build_plane_tin(e0: f64, n0: f64, size: f64, z_fn: impl Fn(f64, f64) -> f64) -> TinMesh {
    let p00 = Vec3::new(e0, n0, z_fn(0.0, 0.0));
    let p10 = Vec3::new(e0 + size, n0, z_fn(size, 0.0));
    let p11 = Vec3::new(e0 + size, n0 + size, z_fn(size, size));
    let p01 = Vec3::new(e0, n0 + size, z_fn(0.0, size));

    let raw = RawTriangleMesh {
        vertices: vec![p00, p10, p11, p01],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec!["TEST".to_string(), "TEST".to_string()],
    };
    let mut tin = TinMesh::from_raw_mesh(&raw, 1e-6, 1e-10).unwrap();
    tin.breakline_edges = vec![[0, 1], [1, 2]];
    tin
}

fn unique_temp_path(stem: &str, ext: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("havex_m43_{stem}_{nanos}.{ext}"))
}

#[test]
fn layer_management_style_and_overlay_toggles_do_not_dirty_mesh() {
    let mut state = AppState::new();
    let tin = build_plane_tin(UTM_E, UTM_N, 100.0, |x, _y| 100.0 + 0.2 * x);
    let id = state.add_surface_tin("Topo", tin, None).unwrap();

    // Simulate that the initial GPU upload completed cleanly.
    // We can check mesh_dirty behavior directly via upsert/sync semantics.
    let entry_before = state.mesh_manager.get(&id).unwrap();
    assert!(entry_before.visible);
    assert!(entry_before.mesh_dirty);

    // If a headless wgpu adapter exists, sync GPU so mesh_dirty becomes false and we also test VRAM eviction.
    if let Ok(ctx) = havex_render::RenderContext::new_headless(Default::default()) {
        let uploaded = state.mesh_manager.sync_gpu(
            &ctx.device,
            &ctx.queue,
            &ctx.pipelines.material_bind_group_layout,
        );
        assert_eq!(uploaded, 1);
        assert!(!state.mesh_manager.get(&id).unwrap().mesh_dirty);
        let uploads_after_init = state.mesh_manager.get(&id).unwrap().upload_count;
        assert!(state.mesh_manager.resident_vram_bytes() > 0);

        // Toggle style, color mode, shading, wireframe, breaklines, and contours.
        {
            let surf = state.surfaces.iter_mut().find(|s| s.id == id).unwrap();
            surf.color_choice = SurfaceColorChoice::Hypsometric;
            surf.shading_mode = ShadingMode::Smooth;
            surf.show_wireframe = true;
            surf.show_breaklines = true;
            surf.show_contours = true;
            surf.contour_interval = 2.0;
            surf.contour_major_interval = 10.0;
        }
        state.sync_surface_layer(&id).unwrap();

        // Mesh must NOT be marked dirty and must NOT re-upload vertex/index buffers!
        let mesh_entry = state.mesh_manager.get(&id).unwrap();
        assert!(!mesh_entry.mesh_dirty);
        assert!(mesh_entry.style_dirty);
        assert!(matches!(
            mesh_entry.color_mode,
            ColorMode::HypsometricElevation { .. }
        ));
        assert_eq!(mesh_entry.shading_mode, ShadingMode::Smooth);

        let reuploads = state.mesh_manager.sync_gpu(
            &ctx.device,
            &ctx.queue,
            &ctx.pipelines.material_bind_group_layout,
        );
        assert_eq!(reuploads, 0);
        assert_eq!(
            state.mesh_manager.get(&id).unwrap().upload_count,
            uploads_after_init
        );

        // Line overlays should be independently populated and uploadable.
        let line_uploads = state.line_manager.sync_gpu(&ctx.device);
        assert!(line_uploads >= 3); // wireframe + breaklines + contour major/minor
        assert!(
            state
                .line_manager
                .get(&id, LineKind::Wireframe)
                .unwrap()
                .visible
        );
        assert!(
            state
                .line_manager
                .get(&id, LineKind::Breaklines)
                .unwrap()
                .visible
        );

        // Hide layer and evict hidden VRAM: GPU buffers must be freed while CPU chunks stay intact.
        {
            let surf = state.surfaces.iter_mut().find(|s| s.id == id).unwrap();
            surf.visible = false;
        }
        state.sync_surface_layer(&id).unwrap();
        let (evicted_count, freed_bytes) = state.evict_hidden_vram();
        assert!(evicted_count >= 1);
        assert!(freed_bytes > 0);
        assert_eq!(state.total_resident_vram_bytes(), 0);
        assert!(!state.mesh_manager.get(&id).unwrap().cpu_chunks.is_empty());
    } else {
        // Fallback CPU-only verification when no GPU adapter is present in CI.
        {
            let surf = state.surfaces.iter_mut().find(|s| s.id == id).unwrap();
            surf.show_wireframe = true;
            surf.show_contours = true;
            surf.contour_interval = 2.0;
        }
        state.sync_surface_layer(&id).unwrap();
        assert!(
            state
                .line_manager
                .get(&id, LineKind::Wireframe)
                .unwrap()
                .visible
        );
        assert!(
            state
                .line_manager
                .get(&id, LineKind::ContourMinor)
                .unwrap()
                .visible
        );
    }
}

#[test]
fn cpu_raycast_picking_f64_multi_layer_utm_selects_nearest_submillimeter() {
    let mut state = AppState::new();

    // Lower surface at Z = 100.0 m, upper surface at Z = 125.0 m in large UTM coordinates.
    let lower = build_plane_tin(UTM_E, UTM_N, 200.0, |_, _| 100.0);
    let upper = build_plane_tin(UTM_E, UTM_N, 200.0, |_, _| 125.0);

    let lower_id = state.add_surface_tin("PitBase", lower, None).unwrap();
    let upper_id = state.add_surface_tin("Topo", upper, None).unwrap();

    // Position camera directly above center (UTM_E + 100, UTM_N + 100) looking straight down.
    let target_e = UTM_E + 100.0;
    let target_n = UTM_N + 100.0;
    let origin = state.project_origin.unwrap();
    state.camera.target_rtc = glam::DVec3::new(
        target_e - origin[0],
        target_n - origin[1],
        125.0 - origin[2],
    );
    state.camera.distance = 200.0;
    state.camera.yaw_rad = 0.0;
    state.camera.pitch_rad = 89.0_f64.to_radians();

    // Center pixel (400, 300) of an 800x600 viewport must hit the nearest (upper) layer at Z = 125.0 m.
    let hit = state
        .pick_screen_f64(400.0, 300.0, 800.0, 600.0)
        .unwrap()
        .expect("center ray must hit upper surface");

    assert_eq!(hit.layer_id, upper_id);
    assert_eq!(hit.layer_name, "Topo");
    assert!((hit.point.x - target_e).abs() < 1e-3);
    assert!((hit.point.y - target_n).abs() < 1e-3);
    assert!((hit.point.z - 125.0).abs() < 1e-6);

    // Hide upper layer -> same center ray must now hit lower layer at Z = 100.0 m.
    state
        .surfaces
        .iter_mut()
        .find(|s| s.id == upper_id)
        .unwrap()
        .visible = false;
    state.sync_surface_layer(&upper_id).unwrap();

    let hit_lower = state
        .pick_screen_f64(400.0, 300.0, 800.0, 600.0)
        .unwrap()
        .expect("center ray must now hit lower surface");

    assert_eq!(hit_lower.layer_id, lower_id);
    assert_eq!(hit_lower.layer_name, "PitBase");
    assert!((hit_lower.point.z - 100.0).abs() < 1e-6);
}

#[test]
fn measure_3d_distance_and_slope_at_large_utm_coordinates() {
    let p1 = Vec3::new(UTM_E + 10.0, UTM_N + 20.0, 100.0);
    // dx = 30, dy = 40 -> 2D dist = 50.0 m; dz = -10.0 m -> 3D dist = sqrt(2600), grade = -20%
    let p2 = Vec3::new(UTM_E + 40.0, UTM_N + 60.0, 90.0);

    let res = Measure3DResult::compute(p1, p2);
    assert!((res.distance_2d - 50.0).abs() < 1e-12);
    assert!((res.delta_z - (-10.0)).abs() < 1e-12);
    assert!((res.distance_3d - 2600.0_f64.sqrt()).abs() < 1e-12);
    assert!((res.slope_percent.unwrap() - (-20.0)).abs() < 1e-12);
    assert!((res.slope_deg - (10.0_f64 / 50.0).atan().to_degrees()).abs() < 1e-12);

    // Vertical measurement: 2D = 0, slope_percent = None, slope_deg = 90.0
    let p_vert = Vec3::new(UTM_E + 10.0, UTM_N + 20.0, 115.0);
    let vert = Measure3DResult::compute(p1, p_vert);
    assert!(vert.distance_2d < 1e-12);
    assert!((vert.distance_3d - 15.0).abs() < 1e-12);
    assert!(vert.slope_percent.is_none());
    assert!((vert.slope_deg - 90.0).abs() < 1e-12);

    // Verify AppState stateful 2-click measurement and overlay lifecycle.
    let mut state = AppState::new();
    let tin = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0);
    let _ = state.add_surface_tin("Base", tin, None).unwrap();

    state.record_measure_point(p1);
    assert_eq!(state.measure_start, Some(p1));
    assert!(state.measure_result.is_none());

    state.record_measure_point(p2);
    assert_eq!(state.measure_end, Some(p2));
    assert!(state.measure_result.is_some());
    assert!(state
        .line_manager
        .get(MEASURE_OVERLAY_ID, LineKind::Boundary)
        .is_some());

    state.clear_measurement();
    assert!(state.measure_start.is_none());
    assert!(state.measure_result.is_none());
    assert!(state
        .line_manager
        .get(MEASURE_OVERLAY_ID, LineKind::Boundary)
        .is_none());
}

#[test]
fn non_destructive_crop_to_boundary_and_overdig_deviation() {
    let mut state = AppState::new();
    let actual = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 102.5);
    let design = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0);

    let actual_id = state.add_surface_tin("Actual", actual, None).unwrap();
    let design_id = state.add_surface_tin("Design", design, None).unwrap();

    // 1. Overdig/Underdig deviation: actual (102.5) - design (100.0) = +2.5 m (underdig).
    {
        let surf = state
            .surfaces
            .iter_mut()
            .find(|s| s.id == actual_id)
            .unwrap();
        surf.color_choice = SurfaceColorChoice::OverdigDeviation;
        surf.overdig_design_layer_id = Some(design_id.clone());
        surf.overdig_tolerance_m = 0.25;
    }
    state.sync_surface_layer(&actual_id).unwrap();

    let mesh_entry = state.mesh_manager.get(&actual_id).unwrap();
    assert!(!mesh_entry.cpu_chunks.is_empty());
    for v in &mesh_entry.cpu_chunks[0].vertices {
        assert!((v.deviation - 2.5).abs() < 1e-4);
    }

    // 2. Non-destructive Crop to Boundary ON/OFF.
    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 20.0, UTM_N + 20.0),
            Vec2::new(UTM_E + 80.0, UTM_N + 20.0),
            Vec2::new(UTM_E + 80.0, UTM_N + 80.0),
            Vec2::new(UTM_E + 20.0, UTM_N + 80.0),
        ],
        holes: Vec::new(),
    };
    let feat = BoundaryFeature {
        id: 1,
        label: "BLOCK_A".to_string(),
        source_layer: "BND".to_string(),
        aabb: poly.aabb().unwrap(),
        area_2d: poly.area_2d(),
        polygon: poly,
    };
    let bnd_id = state
        .add_boundary_features("PitBlocks", vec![feat], None)
        .unwrap();

    let base_area = state
        .surfaces
        .iter()
        .find(|s| s.id == actual_id)
        .unwrap()
        .base_tin
        .area_2d();

    state
        .apply_surface_crop(
            &actual_id,
            true,
            Some(bnd_id.clone()),
            BoundarySelection::AllInLayer {
                layer_id: bnd_id.clone(),
            },
        )
        .unwrap();

    let cropped_area = state
        .surfaces
        .iter()
        .find(|s| s.id == actual_id)
        .unwrap()
        .active_tin()
        .area_2d();
    assert!((cropped_area - 3600.0).abs() < 1e-4);

    // Disable crop -> base TIN must be restored completely untouched.
    state
        .apply_surface_crop(&actual_id, false, Some(bnd_id), BoundarySelection::None)
        .unwrap();
    let restored_area = state
        .surfaces
        .iter()
        .find(|s| s.id == actual_id)
        .unwrap()
        .active_tin()
        .area_2d();
    assert!((restored_area - base_area).abs() < 1e-6);
}

#[test]
fn quick_import_synthetic_dxf_and_csv_into_render_ready_state() {
    let csv_path = unique_temp_path("survey", "csv");
    let dxf_path = unique_temp_path("mesh", "dxf");

    let csv_content = format!(
        "X,Y,Z\n{},{},50.0\n{},{},50.0\n{},{},55.0\n{},{},55.0\n",
        UTM_E,
        UTM_N,
        UTM_E + 50.0,
        UTM_N,
        UTM_E + 50.0,
        UTM_N + 50.0,
        UTM_E,
        UTM_N + 50.0
    );
    fs::write(&csv_path, csv_content).unwrap();

    let dxf_content = format!(
        "  0\nSECTION\n  2\nENTITIES\n  0\n3DFACE\n  8\nTOPO\n\
         10\n{e0}\n 20\n{n0}\n 30\n60.0\n\
         11\n{e1}\n 21\n{n0}\n 31\n60.0\n\
         12\n{e1}\n 22\n{n1}\n 32\n60.0\n\
         13\n{e0}\n 23\n{n1}\n 33\n60.0\n\
          0\nENDSEC\n  0\nEOF\n",
        e0 = UTM_E,
        e1 = UTM_E + 50.0,
        n0 = UTM_N,
        n1 = UTM_N + 50.0,
    );
    fs::write(&dxf_path, dxf_content).unwrap();

    let mut state = AppState::new();
    let csv_id = state.import_surface_file(&csv_path).unwrap();
    let dxf_id = state.import_surface_file(&dxf_path).unwrap();

    let _ = fs::remove_file(&csv_path);
    let _ = fs::remove_file(&dxf_path);

    assert_eq!(state.surfaces.len(), 2);
    assert!(state.project_origin.is_some());
    assert!(state.mesh_manager.get(&csv_id).unwrap().triangle_count() >= 2);
    assert_eq!(state.mesh_manager.get(&dxf_id).unwrap().triangle_count(), 2);
    assert!(!state.mesh_manager.pending_upload_layers().is_empty());
}
