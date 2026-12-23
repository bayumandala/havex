#![allow(clippy::unwrap_used, clippy::expect_used)]

use glam::DVec4;
use havex_domain::OverdigConfig;
use havex_geom::{
    extract_contours, raycast_nearest, Aabb3, BoundaryFeature, BoundaryPolygon, ContourOptions,
    FlatBvh, TinMesh, Vec2, Vec3,
};
use havex_render::{
    build_boundary_lines, build_breakline_lines, build_contour_lines, build_spatial_chunks,
    build_wireframe_lines, compute_project_origin, cull_chunks, rtc_f32_to_world_f64,
    world_to_rtc_f32, Camera64, ChunkBuildOptions, ColorMode, Frustum64, LineKind,
    LineLayerManager, MeshLayerManager, MeshMaterialUniform, RenderContext, RenderContextConfig,
    RenderError, ShadingMode, LINE_SHADER_WGSL, MESH_SHADER_WGSL,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;
const UTM_Z: f64 = 120.0;

/// Build a deterministic sloped grid TIN at large UTM coordinates.
fn make_utm_grid_tin(nx: usize, ny: usize, step_m: f64) -> TinMesh {
    let mut vertices = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        for ix in 0..=nx {
            let x = UTM_E + (ix as f64) * step_m;
            let y = UTM_N + (iy as f64) * step_m;
            let z = UTM_Z + 0.15 * (ix as f64) * step_m - 0.08 * (iy as f64) * step_m;
            vertices.push([x, y, z]);
        }
    }

    let mut triangles = Vec::with_capacity(nx * ny * 2);
    let stride = nx + 1;
    for iy in 0..ny {
        for ix in 0..nx {
            let v00 = (iy * stride + ix) as u32;
            let v10 = (iy * stride + ix + 1) as u32;
            let v01 = ((iy + 1) * stride + ix) as u32;
            let v11 = ((iy + 1) * stride + ix + 1) as u32;
            // CCW in XY
            triangles.push([v00, v10, v11]);
            triangles.push([v00, v11, v01]);
        }
    }

    let mut breakline_edges = Vec::new();
    for ix in 0..nx {
        let u = ix as u32;
        let v = (ix + 1) as u32;
        breakline_edges.push([u, v]);
    }

    let mut mesh = TinMesh {
        vertices,
        triangles,
        aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
        breakline_edges,
    };
    mesh.recompute_aabb();
    mesh
}

#[test]
fn rtc_conversion_eliminates_utm_f32_jitter() {
    let origin = [UTM_E, UTM_N, UTM_Z];
    let p1 = [UTM_E + 12.345, UTM_N + 67.890, UTM_Z + 1.234];
    let p2 = [UTM_E + 12.350, UTM_N + 67.895, UTM_Z + 1.239]; // 5 mm delta on every axis

    // Demonstrate raw f32 cast destroys 5 mm spacing at 9.8M Northing:
    let raw_dy = (p2[1] as f32) - (p1[1] as f32);
    assert!(
        (f64::from(raw_dy) - 0.005).abs() > 0.004,
        "raw f32 at 9.8M N should lose millimeter precision (got raw_dy={raw_dy})"
    );

    // RTC f32 preserves sub-millimeter precision:
    let r1 = world_to_rtc_f32(p1, origin);
    let r2 = world_to_rtc_f32(p2, origin);
    for k in 0..3 {
        let delta = f64::from(r2[k] - r1[k]);
        assert!(
            (delta - 0.005).abs() < 1e-5,
            "RTC f32 axis {k} lost precision: delta={delta}"
        );
    }

    // Round-trip back to f64 UTM stays within < 1e-4 m:
    let back = rtc_f32_to_world_f64(r1, origin);
    for k in 0..3 {
        assert!((back[k] - p1[k]).abs() < 1e-4);
    }
}

#[test]
fn spatial_chunking_preserves_triangles_indices_and_aabb() {
    let mesh = make_utm_grid_tin(40, 40, 2.5); // 3,200 triangles
    let origin = compute_project_origin(mesh.aabb);
    let opts = ChunkBuildOptions {
        target_triangles_per_chunk: 500,
        project_origin: origin,
        per_chunk_rtc: false,
    };

    let chunks = build_spatial_chunks(&mesh, None, &opts).unwrap();
    assert!(
        chunks.len() >= 7 && chunks.len() <= 8,
        "expected 7..=8 chunks for 3200 tris @ target 500, got {}",
        chunks.len()
    );

    let mut total_tris = 0usize;
    for chunk in &chunks {
        assert!(chunk.triangle_count > 0);
        assert!(chunk.triangle_count <= opts.target_triangles_per_chunk);
        assert_eq!(chunk.indices.len(), chunk.triangle_count * 3);
        total_tris += chunk.triangle_count;

        for &idx in &chunk.indices {
            assert!((idx as usize) < chunk.vertices.len());
        }

        // Every chunk vertex must lie inside the chunk's local AABB (within f32 rounding epsilon).
        for v in &chunk.vertices {
            for k in 0..3 {
                let coord = f64::from(v.position_rtc[k] + chunk.chunk_offset_rtc[k]);
                assert!(coord >= chunk.local_aabb_min[k] - 1e-3);
                assert!(coord <= chunk.local_aabb_max[k] + 1e-3);
            }
        }
    }
    assert_eq!(total_tris, mesh.triangle_count());

    // Per-chunk RTC mode for wide corridors keeps local vertex offsets small and valid.
    let per_chunk_opts = ChunkBuildOptions {
        target_triangles_per_chunk: 500,
        project_origin: origin,
        per_chunk_rtc: true,
    };
    let per_chunks = build_spatial_chunks(&mesh, None, &per_chunk_opts).unwrap();
    assert_eq!(per_chunks.len(), chunks.len());
    assert!(per_chunks
        .iter()
        .any(|c| c.chunk_offset_rtc[0].abs() > 1.0 || c.chunk_offset_rtc[1].abs() > 1.0));

    // Error handling checks (no panics).
    let zero_opts = ChunkBuildOptions {
        target_triangles_per_chunk: 0,
        project_origin: origin,
        per_chunk_rtc: false,
    };
    assert!(matches!(
        build_spatial_chunks(&mesh, None, &zero_opts),
        Err(RenderError::InvalidChunkTargetTriangles(0))
    ));

    let bad_devs = vec![0.0; 3];
    assert!(matches!(
        build_spatial_chunks(&mesh, Some(&bad_devs), &opts),
        Err(RenderError::InvalidDeviationCount { .. })
    ));
}

#[test]
fn cpu_frustum_culling_classifies_inside_outside_and_straddling_chunks() {
    let origin = [UTM_E, UTM_N, UTM_Z];
    let mut cam = Camera64::new(origin).unwrap();
    cam.target_rtc = glam::DVec3::new(0.0, 100.0, 0.0);
    cam.distance = 100.0;
    cam.yaw_rad = 0.0; // Eye at (0, 0, 0), looking along +Y (North)
    cam.pitch_rad = 0.0;
    cam.fov_y_rad = 60.0_f64.to_radians();
    cam.near = 1.0;
    cam.far = 500.0;

    let frustum: Frustum64 = cam.frustum_f64(16.0 / 9.0).unwrap();

    // 1. Inside frustum: centered at y = 100, small box
    assert!(frustum.intersects_aabb_rtc([-10.0, 90.0, -10.0], [10.0, 110.0, 10.0]));

    // 2. Strictly behind camera (y < 0)
    assert!(!frustum.intersects_aabb_rtc([-10.0, -50.0, -10.0], [10.0, -10.0, 10.0]));

    // 3. Strictly beyond far plane (y > 500)
    assert!(!frustum.intersects_aabb_rtc([-10.0, 520.0, -10.0], [10.0, 560.0, 10.0]));

    // 4. Strictly to the far right outside horizontal FOV
    assert!(!frustum.intersects_aabb_rtc([400.0, 90.0, -10.0], [450.0, 110.0, 10.0]));

    // 5. Straddling the far plane (y in [480, 550]) -> must remain visible
    assert!(frustum.intersects_aabb_rtc([-10.0, 480.0, -10.0], [10.0, 550.0, 10.0]));

    // 6. Straddling the near plane (y in [-5, 5]) -> must remain visible
    assert!(frustum.intersects_aabb_rtc([-2.0, -5.0, -2.0], [2.0, 5.0, 2.0]));

    // Verify cull_chunks filters a real chunk array consistently.
    let mesh = make_utm_grid_tin(10, 10, 5.0);
    let mut chunks = build_spatial_chunks(
        &mesh,
        None,
        &ChunkBuildOptions {
            target_triangles_per_chunk: 50,
            project_origin: [UTM_E + 25.0, UTM_N - 75.0, UTM_Z],
            per_chunk_rtc: false,
        },
    )
    .unwrap();
    let original_len = chunks.len();
    // Push the last chunk behind the camera.
    let last = chunks.last_mut().unwrap();
    last.local_aabb_min = [-10.0, -200.0, -10.0];
    last.local_aabb_max = [10.0, -150.0, 10.0];

    let visible = cull_chunks(&chunks, &frustum);
    assert_eq!(visible.len(), original_len - 1);
    assert!(!visible.contains(&(original_len - 1)));
}

#[test]
fn camera_f64_reverse_z_projection_and_utm_picking_ray_accuracy() {
    let mesh = make_utm_grid_tin(20, 20, 10.0); // 200 m x 200 m at UTM (500k, 9.8M)
    let bvh = FlatBvh::build(&mesh);
    let origin = compute_project_origin(mesh.aabb);

    let mut cam = Camera64::new(origin).unwrap();
    cam.fit_to_bounds(mesh.aabb, 16.0 / 9.0).unwrap();
    cam.orbit(0.35, 0.15);
    cam.pan(5.0, -3.0);
    cam.zoom(0.85);

    // 1. Verify reverse-Z projection maps near -> 1.0, far -> 0.0, and mid strictly in (0, 1).
    let aspect = 16.0 / 9.0;
    let vp = cam.view_proj_reverse_z_f64(aspect).unwrap();
    let eye = cam.eye_rtc();
    let (forward, _right, _up) = cam.basis_rtc();

    let project_z = |dist: f64| -> f64 {
        let p = eye + forward * dist;
        let clip = vp * DVec4::new(p.x, p.y, p.z, 1.0);
        clip.z / clip.w
    };

    let z_near = project_z(cam.near);
    let z_far = project_z(cam.far);
    let z_mid_close = project_z(cam.near * 10.0);
    let z_mid_far = project_z(cam.distance);

    assert!((z_near - 1.0).abs() < 1e-12, "near z_ndc = {z_near}");
    assert!(z_far.abs() < 1e-12, "far z_ndc = {z_far}");
    assert!(z_mid_close > z_mid_far && z_mid_far > 0.0 && z_mid_close < 1.0);

    // 2. Verify screen_to_world_ray hits an exact known UTM point on the sloped TIN via M4.1 BVH raycast.
    let target_x = UTM_E + 73.4;
    let target_y = UTM_N + 118.2;
    let target_z = UTM_Z + 0.15 * 73.4 - 0.08 * 118.2;
    let target_rtc = [
        target_x - origin[0],
        target_y - origin[1],
        target_z - origin[2],
    ];

    let clip = vp * DVec4::new(target_rtc[0], target_rtc[1], target_rtc[2], 1.0);
    let ndc_x = clip.x / clip.w;
    let ndc_y = clip.y / clip.w;
    assert!(ndc_x.abs() < 1.0 && ndc_y.abs() < 1.0);

    let vw = 1920.0;
    let vh = 1080.0;
    let screen_x = (ndc_x + 1.0) * 0.5 * vw;
    let screen_y = (1.0 - ndc_y) * 0.5 * vh;

    let ray = cam.screen_to_world_ray(screen_x, screen_y, vw, vh).unwrap();
    let hit = raycast_nearest(&mesh, &bvh, ray)
        .unwrap()
        .expect("picking ray must hit the UTM TIN surface");

    // At UTM Northing ~9.8e6, 1 ULP of f64 is 2^-29 (~1.86e-9 m), so 5e-9 m (~2.7 ULP) verifies full f64 precision.
    assert!(
        (hit.point.x - target_x).abs() < 5e-9,
        "Easting error: {}",
        (hit.point.x - target_x).abs()
    );
    assert!(
        (hit.point.y - target_y).abs() < 5e-9,
        "Northing error: {}",
        (hit.point.y - target_y).abs()
    );
    assert!(
        (hit.point.z - target_z).abs() < 5e-9,
        "Elevation error: {}",
        (hit.point.z - target_z).abs()
    );
}

#[test]
fn lazy_upload_state_and_line_mesh_isolation() {
    let mesh = make_utm_grid_tin(12, 12, 5.0);
    let origin = compute_project_origin(mesh.aabb);
    let chunks = build_spatial_chunks(&mesh, None, &ChunkBuildOptions::new(origin)).unwrap();

    // Verify OverdigConfig integration from havex-domain.
    let overdig_cfg = OverdigConfig {
        actual_source: "actual.dxf".into(),
        design_source: "design.dxf".into(),
        tolerance_m: 0.25,
        boundary_source: None,
        boundary_selection: Default::default(),
        per_boundary: false,
        grid_check_cell_size: None,
    };
    let overdig_mode = ColorMode::from_overdig_config(&overdig_cfg, 2.5).unwrap();
    let mat_uniform =
        MeshMaterialUniform::build(overdig_mode, ShadingMode::Flat, [0.0; 3], origin[2]);
    assert_eq!(mat_uniform.flags[0], 2); // Overdig mode
    assert_eq!(mat_uniform.flags[1], 0); // Flat shading
    assert!((mat_uniform.params[2] - 0.25).abs() < 1e-6);

    // Register one visible layer and one hidden layer.
    let mut mesh_mgr = MeshLayerManager::new();
    mesh_mgr.upsert_layer(
        "topo",
        chunks.clone(),
        origin[2],
        true,
        ColorMode::HypsometricElevation {
            z_min: mesh.aabb.min.z,
            z_max: mesh.aabb.max.z,
        },
        ShadingMode::Flat,
    );
    mesh_mgr.upsert_layer(
        "pit_design",
        chunks,
        origin[2],
        false,
        overdig_mode,
        ShadingMode::Smooth,
    );

    // Lazy upload: only visible layer is pending upload; zero VRAM before sync_gpu.
    assert_eq!(mesh_mgr.pending_upload_layers(), vec!["topo"]);
    assert_eq!(mesh_mgr.resident_vram_bytes(), 0);
    assert!(!mesh_mgr.get("pit_design").unwrap().is_uploaded());

    // Build separate line overlays (wireframe, breaklines, M4.1 contours, boundary).
    let wire = build_wireframe_lines(&mesh, origin, [0.2, 0.2, 0.2, 0.6]);
    let brk = build_breakline_lines(&mesh, origin, [1.0, 0.8, 0.0, 1.0]);
    let contours = extract_contours(
        &mesh,
        &ContourOptions {
            interval: 1.0,
            major_interval: Some(5.0),
            z_min: None,
            z_max: None,
        },
    )
    .unwrap();
    let (major_c, minor_c) = build_contour_lines(
        &contours,
        origin,
        [0.9, 0.2, 0.1, 1.0],
        [0.6, 0.6, 0.6, 0.8],
    );
    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E, UTM_N),
            Vec2::new(UTM_E + 50.0, UTM_N),
            Vec2::new(UTM_E + 50.0, UTM_N + 50.0),
            Vec2::new(UTM_E, UTM_N + 50.0),
        ],
        holes: Vec::new(),
    };
    let aabb = poly.aabb().unwrap();
    let area_2d = poly.area_2d();
    let boundary = vec![BoundaryFeature {
        id: 1,
        label: "BLOCK_A".into(),
        source_layer: "BOUNDARY".into(),
        aabb,
        area_2d,
        polygon: poly,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    }];
    let bnd = build_boundary_lines(&boundary, origin, origin[2], [0.0, 1.0, 1.0, 1.0]);

    // Verify per-vertex 3D Z is used when present (and falls back to elevation_z when empty).
    let poly_3d = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E, UTM_N),
            Vec2::new(UTM_E + 50.0, UTM_N),
            Vec2::new(UTM_E + 50.0, UTM_N + 50.0),
        ],
        holes: Vec::new(),
    };
    let boundary_3d = vec![BoundaryFeature {
        id: 2,
        label: "SLOPED_3D".into(),
        source_layer: "BOUNDARY".into(),
        aabb: poly_3d.aabb().unwrap(),
        area_2d: poly_3d.area_2d(),
        polygon: poly_3d,
        exterior_z: vec![origin[2] + 10.0, origin[2] + 25.0, origin[2] - 5.0],
        holes_z: Vec::new(),
    }];
    let bnd_3d = build_boundary_lines(
        &boundary_3d,
        origin,
        origin[2] + 999.0,
        [1.0, 1.0, 0.0, 1.0],
    );
    assert_eq!(bnd_3d.segment_count(), 3);
    assert!((bnd_3d.local_aabb_min[2] - (-5.0)).abs() < 1e-9);
    assert!((bnd_3d.local_aabb_max[2] - 25.0).abs() < 1e-9);
    assert!((bnd_3d.segments[0].start_rtc[2] - 10.0).abs() < 1e-5);
    assert!((bnd_3d.segments[0].end_rtc[2] - 25.0).abs() < 1e-5);

    assert!(wire.segment_count() > 0);
    assert_eq!(brk.segment_count(), mesh.breakline_edges.len());
    assert!(major_c.segment_count() + minor_c.segment_count() > 0);
    assert_eq!(bnd.segment_count(), 4);

    let mut line_mgr = LineLayerManager::new();
    line_mgr.upsert_overlay("topo", LineKind::Wireframe, wire, false);
    line_mgr.upsert_overlay("topo", LineKind::Breaklines, brk, true);
    line_mgr.upsert_overlay("topo", LineKind::ContourMajor, major_c, true);
    line_mgr.upsert_overlay("topo", LineKind::ContourMinor, minor_c, false);
    line_mgr.upsert_overlay("topo", LineKind::Boundary, bnd, true);

    // Toggling line overlays must NEVER touch MeshLayerManager dirty flags or upload counts.
    let mesh_dirty_before = mesh_mgr.get("topo").unwrap().mesh_dirty;
    let uploads_before = mesh_mgr.get("topo").unwrap().upload_count;
    line_mgr
        .set_visibility("topo", LineKind::Wireframe, true)
        .unwrap();
    line_mgr
        .set_visibility("topo", LineKind::ContourMinor, true)
        .unwrap();
    assert_eq!(mesh_mgr.get("topo").unwrap().mesh_dirty, mesh_dirty_before);
    assert_eq!(mesh_mgr.get("topo").unwrap().upload_count, uploads_before);
}

#[test]
fn wgsl_shaders_validate_with_naga() {
    for (name, src) in [
        ("mesh.wgsl", MESH_SHADER_WGSL),
        ("line.wgsl", LINE_SHADER_WGSL),
        ("point.wgsl", havex_render::POINT_SHADER_WGSL),
    ] {
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("WGSL parse failed for {name}: {}", e.emit_to_string(src)));

        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("WGSL validation failed for {name}: {e}"));

        let entry_names: Vec<&str> = module
            .entry_points
            .iter()
            .map(|ep| ep.name.as_str())
            .collect();
        assert!(
            entry_names.contains(&"vs_main") && entry_names.contains(&"fs_main"),
            "{name} missing required entry points: {entry_names:?}"
        );
    }
}

#[test]
fn headless_wgpu_pipeline_smoke_test_with_lazy_upload_and_eviction() {
    let ctx = match RenderContext::new_headless(RenderContextConfig::default()) {
        Ok(c) => c,
        Err(RenderError::NoSuitableAdapter) => {
            // Graceful skip on headless CI environments without a DX12/Vulkan GPU.
            return;
        }
        Err(other) => panic!("unexpected headless RenderContext error: {other}"),
    };

    let mesh = make_utm_grid_tin(10, 10, 5.0);
    let origin = compute_project_origin(mesh.aabb);
    let chunks = build_spatial_chunks(&mesh, None, &ChunkBuildOptions::new(origin)).unwrap();

    let mut mesh_mgr = MeshLayerManager::new();
    mesh_mgr.upsert_layer(
        "topo",
        chunks.clone(),
        origin[2],
        true,
        ColorMode::HypsometricElevation {
            z_min: mesh.aabb.min.z,
            z_max: mesh.aabb.max.z,
        },
        ShadingMode::Flat,
    );
    mesh_mgr.upsert_layer(
        "hidden_layer",
        chunks,
        origin[2],
        false,
        ColorMode::Solid([0.8, 0.4, 0.2, 1.0]),
        ShadingMode::Smooth,
    );

    let uploaded = mesh_mgr.sync_gpu(
        &ctx.device,
        &ctx.queue,
        &ctx.pipelines.material_bind_group_layout,
    );
    assert_eq!(uploaded, 1);
    assert!(mesh_mgr.get("topo").unwrap().is_uploaded());
    assert!(!mesh_mgr.get("hidden_layer").unwrap().is_uploaded());
    assert!(!mesh_mgr.get("topo").unwrap().mesh_dirty);
    let vram_after_upload = mesh_mgr.resident_vram_bytes();
    assert!(vram_after_upload > 0);

    // Line overlays upload independently without dirtying or re-uploading mesh.
    let mut line_mgr = LineLayerManager::new();
    line_mgr.upsert_overlay(
        "topo",
        LineKind::Wireframe,
        build_wireframe_lines(&mesh, origin, [0.1, 0.1, 0.1, 1.0]),
        true,
    );
    assert_eq!(line_mgr.sync_gpu(&ctx.device), 1);
    assert_eq!(mesh_mgr.get("topo").unwrap().upload_count, 1);
    assert!(!mesh_mgr.get("topo").unwrap().mesh_dirty);

    // Render one reverse-Z offscreen frame.
    let target = ctx.create_offscreen_target(256, 256).unwrap();
    let mut cam = Camera64::new(origin).unwrap();
    cam.fit_to_bounds(mesh.aabb, 1.0).unwrap();

    let mut encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("havex-smoke-encoder"),
        });
    let stats = ctx
        .pipelines
        .render_scene(
            &ctx.queue,
            &mut encoder,
            &target.color_view,
            &target.depth_view,
            &cam,
            target.width,
            target.height,
            wgpu::Color::BLACK,
            &mesh_mgr,
            &line_mgr,
        )
        .unwrap();
    ctx.queue.submit(Some(encoder.finish()));

    assert!(stats.mesh.visible_chunks > 0);
    assert_eq!(stats.mesh.drawn_triangles, mesh.triangle_count());
    assert!(stats.lines.drawn_segments > 0);
    // Compact LineSegment (44 B) + CPU staging segments released immediately after GPU upload:
    assert_eq!(std::mem::size_of::<havex_render::LineSegment>(), 44);
    assert_eq!(line_mgr.resident_cpu_bytes(), 0);
    assert!(line_mgr.resident_vram_bytes() > 0);

    // Hide layer and evict VRAM -> resident VRAM must drop to 0.
    mesh_mgr.set_visibility("topo", false).unwrap();
    let (evicted, freed) = mesh_mgr.evict_hidden();
    assert_eq!(evicted, 1);
    assert_eq!(freed, vram_after_upload);
    assert_eq!(mesh_mgr.resident_vram_bytes(), 0);
    assert!(!mesh_mgr.get("topo").unwrap().is_uploaded());

    // Dedicated 16-byte PointLayerManager upload, CPU release, and render_scene_with_points:
    assert_eq!(std::mem::size_of::<havex_render::PointInstance>(), 16);
    let mut pt_mgr = havex_render::PointLayerManager::new();
    let mut pt_geom = havex_render::PointGeometry::default();
    let mut has_pts = false;
    for i in 0..100 {
        pt_geom.push_world_point(
            [
                mesh.aabb.min.x + f64::from(i),
                mesh.aabb.min.y + f64::from(i % 10),
                mesh.aabb.max.z,
            ],
            origin,
            [0.2, 0.9, 0.4, 1.0],
            &mut has_pts,
        );
    }
    pt_mgr.upsert_layer("survey_pts", pt_geom, true);
    assert_eq!(pt_mgr.resident_cpu_bytes(), 100 * 16);
    assert_eq!(pt_mgr.sync_gpu(&ctx.device), 1);
    assert_eq!(pt_mgr.resident_cpu_bytes(), 0);
    assert_eq!(pt_mgr.resident_vram_bytes(), 100 * 16);

    let mut enc2 = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("havex-point-smoke-enc"),
        });
    let pt_stats = ctx
        .pipelines
        .render_scene_with_points(
            &ctx.queue,
            &mut enc2,
            &target.color_view,
            &target.depth_view,
            &cam,
            target.width,
            target.height,
            wgpu::Color::BLACK,
            &mesh_mgr,
            &line_mgr,
            Some(&pt_mgr),
        )
        .unwrap();
    ctx.queue.submit(Some(enc2.finish()));
    assert_eq!(pt_stats.points.visible_layers, 1);
    assert_eq!(pt_stats.points.drawn_points, 100);
}

#[test]
fn point_lod_prefix_draws_full_close_and_decimates_far_with_zero_extra_memory() {
    let mut cam = Camera64::new([500_000.0, 9_800_000.0, 0.0]).unwrap();
    let min = [-100.0, -100.0, -10.0];
    let max = [100.0, 100.0, 10.0];
    let total: u32 = 500_000;

    // Close camera: must draw 100% of points.
    cam.distance = 150.0;
    let close_count = havex_render::compute_point_lod_draw_count(total, min, max, &cam);
    assert_eq!(close_count, total);

    // Far camera: must decimate prefix strictly below total while keeping >= POINT_LOD_MIN_COUNT.
    cam.distance = 2_000.0;
    let far_count = havex_render::compute_point_lod_draw_count(total, min, max, &cam);
    assert!(far_count < total);
    assert!(far_count as usize >= havex_render::POINT_LOD_MIN_COUNT);
}

#[test]
fn orthographic_depth_bias_scales_to_physical_centimeters_and_millimeters() {
    let mut cam = Camera64::new([500_000.0, 9_800_000.0, 0.0]).unwrap();
    cam.projection = havex_render::ProjectionMode::Orthographic;
    let half_d = cam.ortho_half_depth();
    let line_u = havex_render::LineUniform::with_viewport_and_camera(1280, 720, &cam);
    let physical_line_offset_m = f64::from(line_u.params[0]) * 2.0 * half_d;
    assert!(
        (physical_line_offset_m - 0.02).abs() < 1e-3,
        "expected ~0.02 m orthographic line offset, got {physical_line_offset_m} m"
    );
    let cam_u = cam.to_uniform(16.0 / 9.0).unwrap();
    let max_mesh_offset_m = f64::from(cam_u.eye_rtc[3])
        * f64::from(havex_render::mesh_gpu::MAX_MESH_ORDER_DEPTH_BIAS)
        * 2.0
        * half_d;
    assert!(
        (max_mesh_offset_m - 0.002).abs() < 1e-4,
        "expected ~0.002 m orthographic mesh tie-break, got {max_mesh_offset_m} m"
    );
}
