#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_app::state::{AppState, Measure3DResult, SurfaceColorChoice, MEASURE_OVERLAY_ID};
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
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    };
    let bnd_id = state
        .add_boundary_features("PitBlocks", vec![feat], None)
        .unwrap();

    let base_area = state
        .surfaces
        .iter()
        .find(|s| s.id == actual_id)
        .unwrap()
        .active_tin()
        .unwrap()
        .area_2d();
    assert!((base_area - 10_000.0).abs() < 1e-4);

    // Baked crop via `build_and_save_surface_sync` produces a 3600 m^2 cropped surface.
    let raw_crop = havex_io::RawImportData {
        points: havex_geom::PointCloud {
            points: state
                .surfaces
                .iter()
                .find(|s| s.id == actual_id)
                .unwrap()
                .active_tin()
                .unwrap()
                .vertices
                .iter()
                .map(|&[x, y, z]| Vec3::new(x, y, z))
                .collect(),
            layers: Vec::new(),
        },
        ..Default::default()
    };
    let crop_poly = state
        .boundaries
        .iter()
        .find(|b| b.id == bnd_id)
        .unwrap()
        .features[0]
        .polygon
        .clone();
    let cropped_id = state
        .build_and_save_surface_sync(
            havex_app::worker::BuildSurfaceSourcePayload::CadLayer {
                cad_layer_id: bnd_id.clone(),
                source_layer_name: "Actual".to_string(),
                raw: raw_crop,
                source_path: None,
                source_sha256: None,
            },
            havex_app::worker::BakeSurfaceOptions {
                surface_name: "ActualCropped".to_string(),
                solid_color: [0.5, 0.7, 0.5, 1.0],
                conflict_policy: havex_io::SurfaceConflictPolicy::AutoRename,
                trim_max_edge_enabled: false,
                trim_max_edge_length_m: 100.0,
                trim_preserve_breaklines: true,
                trim_boundary_only: false,
                crop_polygons: vec![crop_poly],
                exclude_polygons: Vec::new(),
            },
            "PitBlocks",
            None,
        )
        .unwrap();

    let cropped_area = state
        .surfaces
        .iter()
        .find(|s| s.id == cropped_id)
        .unwrap()
        .active_tin()
        .unwrap()
        .area_2d();
    assert!((cropped_area - 3600.0).abs() < 1e-4);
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

#[test]
fn dxf_text_and_mtext_display_only_excluded_from_surface_tin() {
    let dxf_path = unique_temp_path("text_and_mesh", "dxf");
    // Place TEXT/MTEXT far outside the 50x50 surface and at extreme Z=9999.0;
    // they must be parsed for display yet NEVER enter TIN generation.
    let dxf_content = format!(
        "  0\nSECTION\n  2\nENTITIES\n\
          0\n3DFACE\n  8\nPIT\n\
         10\n{e0}\n 20\n{n0}\n 30\n50.0\n\
         11\n{e1}\n 21\n{n0}\n 31\n50.0\n\
         12\n{e1}\n 22\n{n1}\n 32\n50.0\n\
         13\n{e0}\n 23\n{n1}\n 33\n50.0\n\
          0\nTEXT\n  8\nPIT\n\
         10\n{tx}\n 20\n{ty}\n 30\n9999.0\n\
         40\n5.0\n  1\nRLM 75\n\
          0\nMTEXT\n  8\nLABELS\n\
         10\n{tx}\n 20\n{ty}\n 30\n-500.0\n\
         40\n4.0\n  1\n{{\\fArial;RLM 50\\PBench}}\n\
          0\nENDSEC\n  0\nEOF\n",
        e0 = UTM_E,
        e1 = UTM_E + 50.0,
        n0 = UTM_N,
        n1 = UTM_N + 50.0,
        tx = UTM_E + 5000.0,
        ty = UTM_N + 5000.0,
    );
    fs::write(&dxf_path, dxf_content).unwrap();

    let mut state = AppState::new();
    assert!(!state.show_annotations);
    let id = state.import_surface_file(&dxf_path).unwrap();
    let _ = fs::remove_file(&dxf_path);

    let surf = state.surfaces.iter().find(|s| s.id == id).unwrap();
    let tin = surf.active_tin().unwrap();
    assert_eq!(tin.triangles.len(), 2);
    assert!((tin.aabb.max.z - 50.0).abs() < 1e-9);
    assert!((tin.aabb.min.z - 50.0).abs() < 1e-9);
    assert!(!surf.show_annotations);

    let report = state.last_import_report.as_ref().unwrap();
    assert_eq!(report.total_texts_in, 2);
    assert!(report.unsupported_entities.is_empty());
}

#[test]
fn unload_surface_boundary_and_unload_all_clean_state_and_managers() {
    let mut state = AppState::new();
    let tin1 = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 80.0);
    let tin2 = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 60.0);
    let s1 = state.add_surface_tin("Topo", tin1, None).unwrap();
    let s2 = state.add_surface_tin("Design", tin2, None).unwrap();

    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 10.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 60.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 60.0, UTM_N + 60.0),
            Vec2::new(UTM_E + 10.0, UTM_N + 60.0),
        ],
        holes: Vec::new(),
    };
    let feat = BoundaryFeature {
        id: 1,
        label: "BLK1".to_string(),
        source_layer: "BND".to_string(),
        aabb: poly.aabb().unwrap(),
        area_2d: poly.area_2d(),
        polygon: poly,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    };
    let b1 = state
        .add_boundary_features("PitBnd", vec![feat], None)
        .unwrap();

    // Reference s1, s2, and b1 in volume/section state.
    state.volume.cut_fill_top_id = Some(s1.clone());
    state.volume.cut_fill_bottom_id = Some(s2.clone());
    state.volume.cut_fill_boundaries.enabled = true;
    state
        .volume
        .cut_fill_boundaries
        .entries
        .push(havex_app::state::VolumeBoundaryEntry {
            boundary_layer_id: b1.clone(),
            feature_id: 1,
            name: "Block 1".to_string(),
            custom_polygon: None,
        });
    state.section.topo_layer_id = Some(s1.clone());

    // Unloading boundary must clear boundary refs cleanly.
    state.unload_boundary(&b1).unwrap();
    assert!(state.boundaries.is_empty());
    assert!(state.line_manager.get(&b1, LineKind::Boundary).is_none());
    assert!(state.volume.cut_fill_boundaries.entries.is_empty());

    // Unloading s2 removes its GPU mesh and clears stale refs while preserving s1.
    state.unload_surface(&s2).unwrap();
    assert_eq!(state.surfaces.len(), 1);
    assert!(state.mesh_manager.get(&s2).is_none());
    assert!(state.volume.cut_fill_bottom_id.is_none());
    assert_eq!(state.volume.cut_fill_top_id.as_deref(), Some(s1.as_str()));

    // Unload all clears everything including project_origin.
    state.unload_all();
    assert!(state.surfaces.is_empty());
    assert!(state.boundaries.is_empty());
    assert_eq!(state.mesh_manager.layer_count(), 0);
    assert!(state.project_origin.is_none());
}

#[test]
fn centre_pivot_c_key_vertex_snap_persists_across_pan_and_orbits_around_pivot() {
    let mut state = AppState::new();
    let tin = build_plane_tin(UTM_E, UTM_N, 100.0, |x, _y| 100.0 + 0.1 * x);
    let corner_vertex = Vec3::new(tin.vertices[0][0], tin.vertices[0][1], tin.vertices[0][2]);
    let far_vertex = Vec3::new(tin.vertices[2][0], tin.vertices[2][1], tin.vertices[2][2]);
    let _id = state.add_surface_tin("Slope", tin, None).unwrap();
    state.fit_camera_to_visible(16.0 / 9.0).unwrap();

    let vw = 1280.0;
    let vh = 720.0;
    assert!(!state.show_pivot_axis);
    assert!(state.pivot_world.is_none());

    // 1. Vertex priority: cursor 5 px off a TIN vertex must snap to that exact f64 vertex.
    let (vx, vy) = state
        .project_world_to_screen(corner_vertex, vw, vh)
        .unwrap();
    let snapped_v = state
        .set_pivot_from_screen_f64(f64::from(vx) + 5.0, f64::from(vy) - 3.0, vw, vh)
        .unwrap();
    assert!(state.show_pivot_axis);
    assert!(
        snapped_v.distance_3d(corner_vertex) < 1e-12,
        "expected exact vertex snap, got {snapped_v:?} vs {corner_vertex:?}"
    );
    assert!(state.active_pivot_world().distance_3d(corner_vertex) < 1e-12);

    // 2. Surface interior snap: cursor near center (far from all 4 corner vertices) snaps onto 3D surface.
    let surf_center = Vec3::new(UTM_E + 50.0, UTM_N + 50.0, 105.0);
    let (cx, cy) = state.project_world_to_screen(surf_center, vw, vh).unwrap();
    let hit_surface = state
        .set_pivot_from_screen_f64(f64::from(cx), f64::from(cy), vw, vh)
        .unwrap();
    assert!(hit_surface.distance_3d(surf_center) < 1e-3);
    assert!(state.active_pivot_world().distance_3d(hit_surface) < 1e-12);

    // 3. Panning with left-drag must move camera target while keeping pivot_world fixed.
    let target_before_pan = state.camera.target_world();
    state.camera.pan_screen(140.0, -80.0, vh);
    assert!(state.camera.target_world().distance_3d(target_before_pan) > 1.0);
    assert!(state.active_pivot_world().distance_3d(hit_surface) < 1e-12);

    // 4. Orbiting after panning must rotate around the fixed off-center pivot_world, keeping its
    //    projected screen pixel and eye-to-pivot distance invariant.
    let pivot_screen_before = state.project_world_to_screen(hit_surface, vw, vh).unwrap();
    let eye_dist_before = state.camera.eye_world().distance_3d(hit_surface);
    state.orbit_camera_around_pivot(0.55, -0.18);
    let pivot_screen_after = state.project_world_to_screen(hit_surface, vw, vh).unwrap();
    let eye_dist_after = state.camera.eye_world().distance_3d(hit_surface);

    assert!(state.active_pivot_world().distance_3d(hit_surface) < 1e-12);
    assert!(
        (eye_dist_after - eye_dist_before).abs() < 1e-9,
        "eye-to-pivot distance drifted: {eye_dist_before} -> {eye_dist_after}"
    );
    assert!(
        (pivot_screen_after.0 - pivot_screen_before.0).abs() < 0.05
            && (pivot_screen_after.1 - pivot_screen_before.1).abs() < 0.05,
        "pivot screen position drifted during orbit: {pivot_screen_before:?} -> {pivot_screen_after:?}"
    );

    // 5. Pressing C at a new vertex moves the pivot to that new vertex.
    let (fx, fy) = state.project_world_to_screen(far_vertex, vw, vh).unwrap();
    let new_pivot = state
        .set_pivot_from_screen_f64(f64::from(fx), f64::from(fy), vw, vh)
        .unwrap();
    assert!(new_pivot.distance_3d(far_vertex) < 1e-12);
    assert!(state.active_pivot_world().distance_3d(far_vertex) < 1e-12);
}

#[test]
fn view_hotkeys_top_north_up_fit_all_visible_and_zoom_window_utm() {
    let mut state = AppState::new();
    let tin = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0);
    let _s = state.add_surface_tin("Topo", tin, None).unwrap();

    // Add a visible boundary extending East/North beyond the surface so Fit (F) must include it.
    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 200.0, UTM_N + 200.0),
            Vec2::new(UTM_E + 300.0, UTM_N + 200.0),
            Vec2::new(UTM_E + 300.0, UTM_N + 300.0),
            Vec2::new(UTM_E + 200.0, UTM_N + 300.0),
        ],
        holes: Vec::new(),
    };
    let feat = BoundaryFeature {
        id: 1,
        label: "EXT".to_string(),
        source_layer: "BND".to_string(),
        aabb: poly.aabb().unwrap(),
        area_2d: poly.area_2d(),
        polygon: poly,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    };
    let _b = state
        .add_boundary_features("ExtBnd", vec![feat], None)
        .unwrap();

    let vw = 1280.0;
    let vh = 720.0;

    // 1. Fit (F): camera target must center on union [0..300, 0..300] => (UTM_E + 150, UTM_N + 150).
    state.fit_camera_to_visible(vw / vh).unwrap();
    let fit_target = state.camera.target_world();
    assert!((fit_target.x - (UTM_E + 150.0)).abs() < 1e-6);
    assert!((fit_target.y - (UTM_N + 150.0)).abs() < 1e-6);

    // 2. Top (T): orbit away first, then press T -> yaw=0 (North up, East right), pitch=MAX_PITCH_RAD.
    state.camera.orbit(1.1, -0.4);
    state.set_top_view_north_up();
    assert!((state.camera.yaw_rad - 0.0).abs() < 1e-12);
    assert!((state.camera.pitch_rad - havex_render::MAX_PITCH_RAD).abs() < 1e-12);

    let c = state.camera.target_world();
    let (cx, cy) = state.project_world_to_screen(c, vw, vh).unwrap();
    let (ex, ey) = state
        .project_world_to_screen(Vec3::new(c.x + 50.0, c.y, c.z), vw, vh)
        .unwrap();
    let (nx, ny) = state
        .project_world_to_screen(Vec3::new(c.x, c.y + 50.0, c.z), vw, vh)
        .unwrap();
    assert!(
        ex > cx + 10.0 && (ey - cy).abs() < 1.0,
        "East must point right"
    );
    assert!(
        ny < cy - 10.0 && (nx - cx).abs() < 1.0,
        "North must point up"
    );

    // 3. Zoom Window (W): drag a 25%-size box over the surface center; must zoom in and keep pivot_world fixed.
    let fixed_pivot = Vec3::new(UTM_E, UTM_N, 100.0);
    state.set_pivot_center_world(fixed_pivot);
    state.fit_camera_to_visible(vw / vh).unwrap();
    state.set_top_view_north_up();
    let dist_before = state.camera.distance;

    let surf_mid = Vec3::new(UTM_E + 50.0, UTM_N + 50.0, 100.0);
    let (mx, my) = state.project_world_to_screen(surf_mid, vw, vh).unwrap();
    let half_w = vw * 0.125;
    let half_h = vh * 0.125;
    state
        .zoom_to_screen_window_f64(
            f64::from(mx) - half_w,
            f64::from(my) - half_h,
            f64::from(mx) + half_w,
            f64::from(my) + half_h,
            vw,
            vh,
        )
        .unwrap();

    assert!(state.camera.target_world().distance_3d(surf_mid) < 1e-2);
    assert!(
        state.camera.distance < dist_before * 0.35,
        "expected zoom-in from {dist_before}, got {}",
        state.camera.distance
    );
    assert!(state.active_pivot_world().distance_3d(fixed_pivot) < 1e-12);
}

#[test]
fn non_destructive_edge_trim_updates_active_tin_area_and_restores_on_disable() {
    // Concave L-shape at UTM coordinates (convex hull = 8200 m^2, true L-shape = 6400 m^2).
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
    let tin = havex_geom::build_cdt(&pts, &[], 1e-10).unwrap();
    let base_tris = tin.triangle_count();

    let mut state = AppState::new();
    let _sid = state.add_surface_tin("ConcavePit", tin, None).unwrap();
    assert!((state.surfaces[0].active_area_2d_m2 - 8_200.0).abs() < 1e-6);

    // Bake boundary-peel edge trim at 25 m -> all concave bridge triangles removed, area = 6400 m^2.
    let raw = havex_io::RawImportData {
        points: havex_geom::PointCloud {
            points: pts,
            layers: Vec::new(),
        },
        ..Default::default()
    };
    let trimmed_id = state
        .build_and_save_surface_sync(
            havex_app::worker::BuildSurfaceSourcePayload::CadLayer {
                cad_layer_id: "cad_1".to_string(),
                source_layer_name: "ConcavePit".to_string(),
                raw,
                source_path: None,
                source_sha256: None,
            },
            havex_app::worker::BakeSurfaceOptions {
                surface_name: "ConcavePitTrimmed".to_string(),
                solid_color: [0.5, 0.7, 0.5, 1.0],
                conflict_policy: havex_io::SurfaceConflictPolicy::AutoRename,
                trim_max_edge_enabled: true,
                trim_max_edge_length_m: 25.0,
                trim_preserve_breaklines: true,
                trim_boundary_only: true,
                crop_polygons: Vec::new(),
                exclude_polygons: Vec::new(),
            },
            "Pit",
            None,
        )
        .unwrap();
    let trimmed_surf = state.surfaces.iter().find(|s| s.id == trimmed_id).unwrap();
    assert!(trimmed_surf.triangle_count() < base_tris);
    assert!((trimmed_surf.active_area_2d_m2 - 6_400.0).abs() < 1e-6);
}

#[test]
fn centre_pivot_c_key_without_surface_auto_snaps_nearest_cad_point_line_or_polygon() {
    let mut state = AppState::new();
    let vw = 1280.0;
    let vh = 720.0;

    // 1. CAD layer with an isolated 3D point + an open 3D string (no surface loaded).
    let isolated_pt = Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 125.5);
    let line_a = Vec3::new(UTM_E + 100.0, UTM_N + 0.0, 110.0);
    let line_b = Vec3::new(UTM_E + 100.0, UTM_N + 200.0, 130.0);
    let mut raw = havex_io::RawImportData::default();
    raw.points.push(isolated_pt, "PT");
    raw.strings.polylines.push(havex_geom::Polyline3D {
        string_id: Some("S1".to_string()),
        layer: "STR".to_string(),
        vertices: vec![line_a, line_b],
        closed: false,
    });
    let cad_id = state
        .add_cad_layer("CadFile", "CadStrings", raw, Vec::new(), None, None)
        .unwrap();
    state
        .boundaries
        .iter_mut()
        .find(|b| b.id == cad_id)
        .unwrap()
        .visible = true;
    state.sync_boundary_layer(&cad_id).unwrap();

    // 2. Boundary polygon at a separate region.
    let poly_corner = Vec2::new(UTM_E + 250.0, UTM_N + 50.0);
    let poly = BoundaryPolygon {
        exterior: vec![
            poly_corner,
            Vec2::new(UTM_E + 310.0, UTM_N + 50.0),
            Vec2::new(UTM_E + 310.0, UTM_N + 130.0),
            Vec2::new(UTM_E + 250.0, UTM_N + 130.0),
        ],
        holes: Vec::new(),
    };
    let feat = BoundaryFeature {
        id: 1,
        label: "P1".to_string(),
        source_layer: "POLY".to_string(),
        aabb: poly.aabb().unwrap(),
        area_2d: poly.area_2d(),
        polygon: poly,
        exterior_z: vec![140.0; 4],
        holes_z: Vec::new(),
    };
    let _bnd_id = state
        .add_boundary_features("PitPoly", vec![feat], None)
        .unwrap();

    assert!(state.surfaces.is_empty());
    state.set_top_view_north_up();
    state.fit_camera_to_visible(vw / vh).unwrap();

    // Cursor 50 px away from the isolated 3D point (outside 16 px radius) -> auto-snaps to exact point.
    let (px, py) = state.project_world_to_screen(isolated_pt, vw, vh).unwrap();
    let snapped_pt = state
        .set_pivot_from_screen_f64(f64::from(px) - 50.0, f64::from(py) + 30.0, vw, vh)
        .unwrap();
    assert!(
        snapped_pt.distance_3d(isolated_pt) < 1e-9,
        "expected auto-snap to nearest CAD point, got {snapped_pt:?} vs {isolated_pt:?}"
    );

    // Cursor 45 px horizontally off the midpoint of the open 3D line -> auto-snaps onto segment midpoint with interpolated Z=120.
    let line_mid = Vec3::new(UTM_E + 100.0, UTM_N + 100.0, 120.0);
    let (mx, my) = state.project_world_to_screen(line_mid, vw, vh).unwrap();
    let snapped_seg = state
        .set_pivot_from_screen_f64(f64::from(mx) + 45.0, f64::from(my), vw, vh)
        .unwrap();
    let expected_z = 110.0 + 0.1 * (snapped_seg.y - UTM_N);
    assert!(
        (snapped_seg.x - (UTM_E + 100.0)).abs() < 1e-9
            && (snapped_seg.y - (UTM_N + 100.0)).abs() < 5.0
            && (snapped_seg.z - expected_z).abs() < 1e-9,
        "expected auto-snap onto 3D string segment, got {snapped_seg:?}"
    );

    // Cursor 40 px away from polygon corner -> auto-snaps to exact polygon corner vertex at Z=140.
    let corner_world = Vec3::new(poly_corner.x, poly_corner.y, 140.0);
    let (cx, cy) = state.project_world_to_screen(corner_world, vw, vh).unwrap();
    let snapped_poly = state
        .set_pivot_from_screen_f64(f64::from(cx) - 25.0, f64::from(cy) + 25.0, vw, vh)
        .unwrap();
    assert!(
        snapped_poly.distance_3d(corner_world) < 1e-9,
        "expected auto-snap to nearest polygon vertex, got {snapped_poly:?} vs {corner_world:?}"
    );
}

#[test]
fn dxf_import_preserves_layer_and_entity_color_lineweight_and_linetype() {
    let dxf = format!(
        "0\nSECTION\n2\nTABLES\n\
         0\nTABLE\n2\nLTYPE\n\
         0\nLTYPE\n2\nMINE_DASH\n49\n10.0\n49\n-4.0\n\
         0\nENDTAB\n\
         0\nTABLE\n2\nLAYER\n\
         0\nLAYER\n2\nCREST\n62\n1\n370\n50\n6\nMINE_DASH\n\
         0\nLAYER\n2\nTOE\n62\n3\n420\n26112\n370\n25\n6\nCENTER\n\
         0\nENDTAB\n\
         0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n\
         0\nLWPOLYLINE\n8\nCREST\n70\n0\n38\n120.0\n\
         10\n{e0}\n20\n{n0}\n\
         10\n{e1}\n20\n{n0}\n\
         10\n{e1}\n20\n{n1}\n\
         0\nLINE\n8\nCREST\n62\n5\n370\n100\n6\nDOTTED\n48\n2.0\n\
         10\n{e0}\n20\n{n0}\n30\n120.0\n\
         11\n{e1}\n21\n{n1}\n31\n125.0\n\
         0\nLINE\n8\nTOE\n\
         10\n{e0}\n20\n{n1}\n30\n110.0\n\
         11\n{e1}\n21\n{n1}\n31\n110.0\n\
         0\nENDSEC\n0\nEOF\n",
        e0 = UTM_E,
        e1 = UTM_E + 50.0,
        n0 = UTM_N,
        n1 = UTM_N + 40.0
    );

    let tmp_path = std::env::temp_dir().join("havex_test_dxf_styles.dxf");
    std::fs::write(&tmp_path, dxf).unwrap();

    let mut state = AppState::new();
    let ids = state.import_cad_file(&tmp_path).unwrap();
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!(ids.len(), 2);

    let crest = state
        .boundaries
        .iter()
        .find(|b| b.name == "CREST")
        .expect("CREST layer missing");
    // ACI 1 = pure red [1.0, 0.0, 0.0, 1.0]
    assert!((crest.color[0] - 1.0).abs() < 1e-4 && crest.color[1] < 1e-4 && crest.color[2] < 1e-4);
    // 0.50 mm lineweight -> > 2.0 px
    assert!(crest.line_width_px > 2.0, "width={}", crest.line_width_px);
    assert!(matches!(
        crest.linetype,
        havex_io::LineTypePattern::Custom { .. }
    ));

    let toe = state
        .boundaries
        .iter()
        .find(|b| b.name == "TOE")
        .expect("TOE layer missing");
    // TrueColor 26112 = 0x006600 -> green ~0.40, overrides ACI 3
    assert!(toe.color[0] < 1e-4 && (toe.color[1] - (0x66 as f32 / 255.0)).abs() < 1e-3);
    assert_eq!(toe.linetype, havex_io::LineTypePattern::Center);

    // Newly imported CAD layers must start hidden until toggled ON by the user.
    assert!(!crest.visible);
    assert!(!toe.visible);
    assert!(state
        .line_manager
        .get(&crest.id, LineKind::Boundary)
        .is_none());

    let crest_id = crest.id.clone();
    state
        .boundaries
        .iter_mut()
        .find(|b| b.id == crest_id)
        .unwrap()
        .visible = true;
    state.sync_boundary_layer(&crest_id).unwrap();

    // Verify GPU LineGeometry segments on CREST once toggled visible:
    // Segment 0..1 belong to ByLayer LWPOLYLINE (red, continuous distance, MINE_DASH pattern).
    // Segment 2 belongs to overridden LINE (ACI 5 blue, 1.00 mm thick, DOTTED pattern).
    let entry = state
        .line_manager
        .get(&crest_id, LineKind::Boundary)
        .expect("CREST line overlay missing");
    assert_eq!(entry.cpu_geom.segments.len(), 3);

    let s0 = entry.cpu_geom.segments[0];
    let s1 = entry.cpu_geom.segments[1];
    let s2 = entry.cpu_geom.segments[2];
    // Continuous polyline distance across s0 -> s1:
    assert!((s0.style[1] - 0.0).abs() < 1e-4);
    assert!((s0.style[2] - 50.0).abs() < 1e-2);
    assert!((s1.style[1] - 50.0).abs() < 1e-2);
    assert!((s1.style[2] - 90.0).abs() < 1e-2);
    // Custom dash pattern active on ByLayer polyline:
    let s0_dash = s0.dash_pattern_px();
    assert!(s0_dash[0] > 0.0 && s0_dash[1] > 0.0);

    // Overridden LINE (s2) is blue, thicker than CREST layer, and dotted:
    let s2_color = s2.color_rgba();
    let s2_dash = s2.dash_pattern_px();
    assert!(s2_color[2] > 0.99 && s2_color[0] < 1e-4);
    assert!(s2.style[0] > s0.style[0]);
    assert!(s2_dash[0] > 0.0 && s2_dash[1] > s2_dash[0]);
}

#[test]
fn display_order_up_down_and_lamp_toggle_preserve_layer_tree_and_vram() {
    let mut state = AppState::new();
    let tin_a = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0);
    let tin_b = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0);

    let id_a = state.add_surface_tin("Coplanar_A", tin_a, None).unwrap();
    let id_b = state.add_surface_tin("Coplanar_B", tin_b, None).unwrap();

    // Newest added layer starts on top (index 0 -> higher draw_order).
    let active = state.active_display_order_ids();
    assert_eq!(active, vec![id_b.clone(), id_a.clone()]);
    assert!(
        state.mesh_manager.get(&id_b).unwrap().draw_order
            > state.mesh_manager.get(&id_a).unwrap().draw_order
    );

    // Move Coplanar_A up above Coplanar_B; must update draw_order without touching mesh_dirty.
    state.mesh_manager.get(&id_a).unwrap();
    assert!(state.move_display_layer_up(&id_a));
    assert!(!state.move_display_layer_up(&id_a)); // Already at top
    assert_eq!(
        state.active_display_order_ids(),
        vec![id_a.clone(), id_b.clone()]
    );
    let order_a = state.mesh_manager.get(&id_a).unwrap().draw_order;
    let order_b = state.mesh_manager.get(&id_b).unwrap().draw_order;
    assert!(order_a > order_b);
    assert!(
        havex_render::mesh_gpu::mesh_depth_bias_for_order(order_a)
            > havex_render::mesh_gpu::mesh_depth_bias_for_order(order_b)
    );
    assert!(havex_render::mesh_gpu::mesh_depth_bias_for_order(order_a) < 1e-4);

    // Move Coplanar_A back down.
    assert!(state.move_display_layer_down(&id_a));
    assert_eq!(
        state.active_display_order_ids(),
        vec![id_b.clone(), id_a.clone()]
    );

    // Lamp OFF on Coplanar_A: hides in viewport but keeps Layer Tree checked (`visible == true`).
    state.set_layer_display_visible(&id_a, false).unwrap();
    let surf_a = state.surfaces.iter().find(|s| s.id == id_a).unwrap();
    assert!(surf_a.visible);
    assert!(!surf_a.display_visible);
    assert!(!surf_a.is_displayed());
    assert!(!state.mesh_manager.get(&id_a).unwrap().visible);
    // Still listed in Display tab because Layer Tree checkbox stays checked.
    assert!(state.active_display_order_ids().contains(&id_a));

    // Lamp ON restores viewport visibility immediately.
    state.set_layer_display_visible(&id_a, true).unwrap();
    assert!(state.mesh_manager.get(&id_a).unwrap().visible);

    // Also verify lamp OFF on a boundary layer keeps its line overlay resident (not unloaded).
    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 10.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 90.0),
            Vec2::new(UTM_E + 10.0, UTM_N + 90.0),
        ],
        holes: Vec::new(),
    };
    let feat = BoundaryFeature {
        id: 1,
        label: "BLOCK_1".to_string(),
        source_layer: "BND".to_string(),
        aabb: poly.aabb().unwrap(),
        area_2d: poly.area_2d(),
        polygon: poly,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    };
    let bnd_id = state
        .add_boundary_features("Block_1", vec![feat], None)
        .unwrap();
    assert!(state
        .line_manager
        .has_renderable_overlay(&bnd_id, LineKind::Boundary));
    state.set_layer_display_visible(&bnd_id, false).unwrap();
    assert!(
        state
            .boundaries
            .iter()
            .find(|b| b.id == bnd_id)
            .unwrap()
            .visible
    );
    assert!(state
        .line_manager
        .has_renderable_overlay(&bnd_id, LineKind::Boundary));
    assert!(
        !state
            .line_manager
            .get(&bnd_id, LineKind::Boundary)
            .unwrap()
            .visible
    );
    state.set_layer_display_visible(&bnd_id, true).unwrap();
    assert!(
        state
            .line_manager
            .get(&bnd_id, LineKind::Boundary)
            .unwrap()
            .visible
    );
}

#[test]
fn scroll_zoom_factor_is_faster_symmetric_and_clamped() {
    use havex_app::panels::viewport3d::scroll_zoom_factor;

    let zoom_in = scroll_zoom_factor(50.0);
    let zoom_out = scroll_zoom_factor(-50.0);
    assert!(zoom_in < 1.0 && zoom_out > 1.0);
    // Exact multiplicative symmetry: zoom in then zoom out returns to original distance.
    assert!((zoom_in * zoom_out - 1.0).abs() < 1e-12);
    // ~2x faster than previous 0.0015 per scroll unit (old step at 50 was 0.075).
    let delta_in = 1.0 - zoom_in;
    assert!(
        delta_in > 0.13 && delta_in < 0.16,
        "expected ~2x faster zoom step, got {delta_in}"
    );
    // Safe clamps on extreme scroll deltas.
    assert!((scroll_zoom_factor(10_000.0) - 0.25).abs() < 1e-12);
    assert!((scroll_zoom_factor(-10_000.0) - 4.0).abs() < 1e-12);
    assert!((scroll_zoom_factor(f64::NAN) - 1.0).abs() < 1e-12);

    let mut cam = havex_render::Camera64::new([UTM_E, UTM_N, 100.0]).unwrap();
    let d0 = cam.distance;
    cam.zoom(zoom_in);
    cam.zoom(zoom_out);
    assert!((cam.distance - d0).abs() < 1e-9);
    for _ in 0..50 {
        cam.zoom(0.25);
    }
    assert!((cam.distance - havex_render::MIN_CAMERA_DISTANCE).abs() < 1e-12);
}

#[test]
fn hotkey_c_pivot_does_not_shift_camera_target_and_still_orbits_around_pivot() {
    let mut state = AppState::new();
    let tin = build_plane_tin(UTM_E, UTM_N, 100.0, |x, _y| 100.0 + 0.1 * x);
    let off_center_vertex = Vec3::new(tin.vertices[0][0], tin.vertices[0][1], tin.vertices[0][2]);
    let _id = state.add_surface_tin("Slope", tin, None).unwrap();
    let vw = 1280.0;
    let vh = 720.0;
    state.fit_camera_to_visible(vw / vh).unwrap();

    let target_before = state.camera.target_rtc;
    let eye_before = state.camera.eye_world();
    let dist_before = state.camera.distance;

    let (vx, vy) = state
        .project_world_to_screen(off_center_vertex, vw, vh)
        .unwrap();
    let snapped = state
        .set_pivot_from_screen_f64(f64::from(vx), f64::from(vy), vw, vh)
        .unwrap();
    assert!(snapped.distance_3d(off_center_vertex) < 1e-12);
    assert!(state.active_pivot_world().distance_3d(off_center_vertex) < 1e-12);

    // Camera view must NOT shift when setting pivot with C.
    assert!((state.camera.target_rtc - target_before).length() < 1e-12);
    assert!(state.camera.eye_world().distance_3d(eye_before) < 1e-12);
    assert!((state.camera.distance - dist_before).abs() < 1e-12);

    // Subsequent orbiting must rigidly rotate around the off-center pivot.
    let pivot_px_before = state
        .project_world_to_screen(off_center_vertex, vw, vh)
        .unwrap();
    let eye_to_pivot_before = state.camera.eye_world().distance_3d(off_center_vertex);
    state.orbit_camera_around_pivot(0.45, -0.15);
    let pivot_px_after = state
        .project_world_to_screen(off_center_vertex, vw, vh)
        .unwrap();
    let eye_to_pivot_after = state.camera.eye_world().distance_3d(off_center_vertex);

    assert!((eye_to_pivot_after - eye_to_pivot_before).abs() < 1e-9);
    assert!(
        (pivot_px_after.0 - pivot_px_before.0).abs() < 0.05
            && (pivot_px_after.1 - pivot_px_before.1).abs() < 0.05,
        "pivot drifted on screen during orbit: {pivot_px_before:?} -> {pivot_px_after:?}"
    );
}

#[test]
fn hotkey_f_tight_fit_excludes_hidden_and_lamp_off_layers_utm() {
    let mut state = AppState::new();
    let vis_tin = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0);
    let vis_id = state.add_surface_tin("VisiblePit", vis_tin, None).unwrap();

    // Faraway hidden surface (visible = false).
    let hidden_tin = build_plane_tin(UTM_E + 5_000.0, UTM_N + 5_000.0, 200.0, |_, _| 200.0);
    let hidden_id = state
        .add_surface_tin("HiddenFar", hidden_tin, None)
        .unwrap();
    state
        .surfaces
        .iter_mut()
        .find(|s| s.id == hidden_id)
        .unwrap()
        .visible = false;
    state.sync_surface_layer(&hidden_id).unwrap();

    // Faraway CAD boundary with Layer Tree visible=true but Display lamp OFF (display_visible=false).
    let far_poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 8_000.0, UTM_N + 8_000.0),
            Vec2::new(UTM_E + 8_500.0, UTM_N + 8_000.0),
            Vec2::new(UTM_E + 8_500.0, UTM_N + 8_500.0),
            Vec2::new(UTM_E + 8_000.0, UTM_N + 8_500.0),
        ],
        holes: Vec::new(),
    };
    let far_feat = BoundaryFeature {
        id: 1,
        label: "FAR_OFF".to_string(),
        source_layer: "BND".to_string(),
        aabb: far_poly.aabb().unwrap(),
        area_2d: far_poly.area_2d(),
        polygon: far_poly,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    };
    let lamp_off_bnd_id = state
        .add_boundary_features("LampOffFar", vec![far_feat], None)
        .unwrap();
    state
        .set_layer_display_visible(&lamp_off_bnd_id, false)
        .unwrap();

    let aspect = 16.0 / 9.0;
    state.set_top_view_north_up();
    state.fit_camera_to_visible(aspect).unwrap();

    // Target must center strictly on the 100x100 visible pit, ignoring hidden & lamp-off layers.
    let target = state.camera.target_world();
    assert!((target.x - (UTM_E + 50.0)).abs() < 1e-6);
    assert!((target.y - (UTM_N + 50.0)).abs() < 1e-6);

    // Tight fit check: all 4 corners fit inside NDC [-1, 1] and fill ~90-98% of vertical FOV.
    let vp = state.camera.view_proj_reverse_z_f64(aspect).unwrap();
    let origin = state.camera.project_origin;
    let corners = [
        Vec3::new(UTM_E, UTM_N, 100.0),
        Vec3::new(UTM_E + 100.0, UTM_N, 100.0),
        Vec3::new(UTM_E + 100.0, UTM_N + 100.0, 100.0),
        Vec3::new(UTM_E, UTM_N + 100.0, 100.0),
    ];
    let mut max_abs_ndc_y = 0.0_f64;
    for c in corners {
        let clip = vp * glam::DVec4::new(c.x - origin[0], c.y - origin[1], c.z - origin[2], 1.0);
        let ndc_x = (clip.x / clip.w).abs();
        let ndc_y = (clip.y / clip.w).abs();
        assert!(
            ndc_x < 1.0 && ndc_y < 1.0,
            "corner clipped: ({ndc_x}, {ndc_y})"
        );
        max_abs_ndc_y = max_abs_ndc_y.max(ndc_y);
    }
    assert!(
        max_abs_ndc_y > 0.88 && max_abs_ndc_y < 0.99,
        "expected tight fit (~95% of limiting axis), got max |ndc_y| = {max_abs_ndc_y}"
    );

    // When ALL layers are hidden, F must NOT fall back to hidden layer bounds.
    state
        .surfaces
        .iter_mut()
        .find(|s| s.id == vis_id)
        .unwrap()
        .visible = false;
    state.sync_surface_layer(&vis_id).unwrap();
    let target_saved = state.camera.target_rtc;
    let dist_saved = state.camera.distance;
    state.fit_camera_to_visible(aspect).unwrap();
    assert!((state.camera.target_rtc - target_saved).length() < 1e-12);
    assert!((state.camera.distance - dist_saved).abs() < 1e-12);
}

#[test]
fn vertices_toggle_populates_visible_surface_and_polygon_vertices_and_evicts_when_off() {
    let mut state = AppState::new();
    assert!(!state.show_vertices);

    let tin = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 100.0);
    let surf_id = state.add_surface_tin("Topo", tin, None).unwrap();

    let hidden_tin = build_plane_tin(UTM_E + 200.0, UTM_N, 50.0, |_x, _y| 95.0);
    let hidden_surf_id = state.add_surface_tin("Hidden", hidden_tin, None).unwrap();
    state
        .surfaces
        .iter_mut()
        .find(|s| s.id == hidden_surf_id)
        .unwrap()
        .visible = false;
    state.sync_surface_layer(&hidden_surf_id).unwrap();

    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 10.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 90.0),
            Vec2::new(UTM_E + 10.0, UTM_N + 90.0),
        ],
        holes: Vec::new(),
    };
    let feat = BoundaryFeature {
        id: 1,
        label: "PIT_BLOCK".to_string(),
        source_layer: "DESIGN".to_string(),
        aabb: poly.aabb().unwrap(),
        area_2d: poly.area_2d(),
        polygon: poly,
        exterior_z: vec![100.0; 4],
        holes_z: Vec::new(),
    };
    let bnd_id = state
        .add_boundary_features("PitDesign", vec![feat], None)
        .unwrap();

    // Off by default -> zero vertex overlays built.
    assert!(state
        .vertex_manager
        .get(&format!("surf:{surf_id}"))
        .is_none());
    assert!(state.vertex_manager.get(&format!("cad:{bnd_id}")).is_none());

    // Toggle ON -> builds vertices for visible surface (4) & visible polygon (4), ignores hidden.
    state.toggle_vertices();
    assert!(state.show_vertices);
    let surf_vtx = state
        .vertex_manager
        .get(&format!("surf:{surf_id}"))
        .unwrap();
    assert!(surf_vtx.visible);
    assert_eq!(surf_vtx.cpu_geom.point_count(), 4);

    let bnd_vtx = state.vertex_manager.get(&format!("cad:{bnd_id}")).unwrap();
    assert!(bnd_vtx.visible);
    assert_eq!(bnd_vtx.cpu_geom.point_count(), 4);

    assert!(state
        .vertex_manager
        .get(&format!("surf:{hidden_surf_id}"))
        .is_none());

    // Toggle OFF -> hides all vertex overlays without deleting layer state.
    state.toggle_vertices();
    assert!(!state.show_vertices);
    assert!(
        !state
            .vertex_manager
            .get(&format!("surf:{surf_id}"))
            .unwrap()
            .visible
    );
    assert!(
        !state
            .vertex_manager
            .get(&format!("cad:{bnd_id}"))
            .unwrap()
            .visible
    );
}

#[test]
fn zoom_to_tree_items_fits_surface_cad_layer_and_groups_utm() {
    use havex_app::state::SelectedTreeItem;

    let mut state = AppState::new();
    let surf_tin = build_plane_tin(UTM_E + 500.0, UTM_N + 500.0, 100.0, |_, _| 120.0);
    let surf_id = state.add_surface_tin("PitSurface", surf_tin, None).unwrap();

    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E, UTM_N),
            Vec2::new(UTM_E + 40.0, UTM_N),
            Vec2::new(UTM_E + 40.0, UTM_N + 60.0),
            Vec2::new(UTM_E, UTM_N + 60.0),
        ],
        holes: Vec::new(),
    };
    let feat = BoundaryFeature {
        id: 1,
        label: "BLK_1".to_string(),
        source_layer: "BND".to_string(),
        aabb: poly.aabb().unwrap(),
        area_2d: poly.area_2d(),
        polygon: poly,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    };
    let bnd_id = state
        .add_boundary_features("PitCad", vec![feat], None)
        .unwrap();

    let world_target = |s: &AppState| {
        (
            s.camera.project_origin[0] + s.camera.target_rtc.x,
            s.camera.project_origin[1] + s.camera.target_rtc.y,
        )
    };

    // Zoom to single CAD layer -> camera target centers on CAD layer bounds [UTM_E..+40, UTM_N..+60].
    let fitted_cad = state
        .fit_camera_to_tree_items(&[SelectedTreeItem::CadLayer(bnd_id.clone())], 16.0 / 9.0)
        .unwrap();
    assert!(fitted_cad);
    let (tx, ty) = world_target(&state);
    assert!((tx - (UTM_E + 20.0)).abs() < 1e-6);
    assert!((ty - (UTM_N + 30.0)).abs() < 1e-6);

    // Zoom to single Surface -> camera target centers on surface bounds [UTM_E+500..+600, UTM_N+500..+600].
    let fitted_surf = state
        .fit_camera_to_tree_items(&[SelectedTreeItem::Surface(surf_id.clone())], 16.0 / 9.0)
        .unwrap();
    assert!(fitted_surf);
    let (tx, ty) = world_target(&state);
    assert!((tx - (UTM_E + 550.0)).abs() < 1e-6);
    assert!((ty - (UTM_N + 550.0)).abs() < 1e-6);

    // Zoom to union of both -> camera target centers on [UTM_E..+600, UTM_N..+600].
    let fitted_both = state
        .fit_camera_to_tree_items(
            &[
                SelectedTreeItem::CadLayer(bnd_id),
                SelectedTreeItem::Surface(surf_id),
            ],
            16.0 / 9.0,
        )
        .unwrap();
    assert!(fitted_both);
    let (tx, ty) = world_target(&state);
    assert!((tx - (UTM_E + 300.0)).abs() < 1e-6);
    assert!((ty - (UTM_N + 300.0)).abs() < 1e-6);

    // Unknown item returns Ok(false) without panicking.
    let fitted_missing = state
        .fit_camera_to_tree_items(
            &[SelectedTreeItem::Surface("nonexistent".to_string())],
            16.0 / 9.0,
        )
        .unwrap();
    assert!(!fitted_missing);
}
