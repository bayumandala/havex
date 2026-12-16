#![allow(clippy::unwrap_used)]

use havex_geom::{
    slice_multi_seam_section, slice_surface_with_bvh, slice_surfaces, FlatBvh, RawTriangleMesh,
    SeamSectionSpec, SectionPolyline, SurfaceSectionInput, TinMesh, Vec2, Vec3,
};

/// Build a regular `nx x ny` grid TIN over `[x0, x1] x [y0, y1]` with analytical `z_fn(x, y)`.
fn make_grid_tin<F: Fn(f64, f64) -> f64>(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    nx: usize,
    ny: usize,
    z_fn: F,
) -> (TinMesh, FlatBvh) {
    let mut vertices = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        let ty = (iy as f64) / (ny as f64);
        let y = y0 + ty * (y1 - y0);
        for ix in 0..=nx {
            let tx = (ix as f64) / (nx as f64);
            let x = x0 + tx * (x1 - x0);
            vertices.push(Vec3::new(x, y, z_fn(x, y)));
        }
    }

    let stride = (nx + 1) as u32;
    let mut triangles = Vec::with_capacity(2 * nx * ny);
    for iy in 0..ny as u32 {
        for ix in 0..nx as u32 {
            let v00 = iy * stride + ix;
            let v10 = v00 + 1;
            let v01 = v00 + stride;
            let v11 = v01 + 1;
            triangles.push([v00, v10, v11]);
            triangles.push([v00, v11, v01]);
        }
    }

    let raw = RawTriangleMesh {
        vertices,
        triangles,
        layers: Vec::new(),
    };
    let mesh = TinMesh::from_raw_mesh(&raw, 0.0, 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);
    (mesh, bvh)
}

#[test]
fn section_polyline_validation_and_chainage() {
    // Reject < 2 vertices
    assert!(SectionPolyline::new(vec![]).is_err());
    assert!(SectionPolyline::new(vec![Vec2::new(0.0, 0.0)]).is_err());

    // Reject non-finite coordinates
    assert!(SectionPolyline::from_line(Vec2::new(f64::NAN, 0.0), Vec2::new(10.0, 0.0)).is_err());
    assert!(
        SectionPolyline::from_line(Vec2::new(0.0, f64::INFINITY), Vec2::new(10.0, 0.0)).is_err()
    );

    // Reject zero-length segment
    assert!(SectionPolyline::from_line(Vec2::new(5.0, 5.0), Vec2::new(5.0, 5.0)).is_err());
    assert!(SectionPolyline::from_arrays(&[[0.0, 0.0], [10.0, 0.0], [10.0, 0.0]]).is_err());

    // Valid L-shaped polyline: 30 m east + 40 m north = 70 m total
    let poly = SectionPolyline::from_arrays(&[[0.0, 0.0], [30.0, 0.0], [30.0, 40.0]]).unwrap();
    assert_eq!(poly.segment_count(), 2);
    assert!((poly.total_length() - 70.0).abs() < 1e-12);
    let mid_first = poly.point_at_chainage(15.0).unwrap();
    assert!(mid_first.distance(Vec2::new(15.0, 0.0)) < 1e-12);
    let bend = poly.point_at_chainage(30.0).unwrap();
    assert!(bend.distance(Vec2::new(30.0, 0.0)) < 1e-12);
    let mid_second = poly.point_at_chainage(50.0).unwrap();
    assert!(mid_second.distance(Vec2::new(30.0, 20.0)) < 1e-12);
}

#[test]
fn single_line_and_polyline_inclined_plane_analytical() {
    let z_fn = |x: f64, y: f64| 120.0 + 0.25 * x - 0.15 * y;
    let (mesh, bvh) = make_grid_tin(0.0, 0.0, 100.0, 100.0, 10, 10, z_fn);

    // 1. Single diagonal straight line inside the plane
    let line = SectionPolyline::from_line(Vec2::new(10.0, 15.0), Vec2::new(90.0, 75.0)).unwrap();
    let prof = slice_surface_with_bvh("InclinedPlane", &mesh, &bvh, &line);

    assert_eq!(prof.segments.len(), 1);
    assert!((prof.total_covered_length_m - 100.0).abs() < 1e-9);
    let seg = &prof.segments[0];
    assert!(seg.samples.len() >= 2);

    // Monotonic chainage & exact analytical Z (< 1e-9) at every sample
    for pair in seg.samples.windows(2) {
        assert!(pair[1].chainage >= pair[0].chainage);
    }
    for s in &seg.samples {
        let expected_z = z_fn(s.easting, s.northing);
        assert!(
            (s.z - expected_z).abs() < 1e-9,
            "sample z={} vs expected={} at c={}",
            s.z,
            expected_z,
            s.chainage
        );
    }

    // 2. Multi-segment polyline with a 90-degree bend inside the TIN
    let poly = SectionPolyline::from_arrays(&[[10.0, 20.0], [60.0, 20.0], [60.0, 80.0]]).unwrap();
    let prof_poly = slice_surface_with_bvh("InclinedPoly", &mesh, &bvh, &poly);
    assert_eq!(prof_poly.segments.len(), 1);
    assert!((prof_poly.total_covered_length_m - 110.0).abs() < 1e-9);

    // Verify elevation right at the bend (chainage = 50.0 -> (60, 20))
    let z_bend = prof_poly.elevation_at(50.0).unwrap();
    assert!((z_bend - z_fn(60.0, 20.0)).abs() < 1e-9);

    for s in &prof_poly.segments[0].samples {
        assert!((s.z - z_fn(s.easting, s.northing)).abs() < 1e-9);
    }
}

#[test]
fn gap_handling_splits_profile_cleanly_without_false_bridge() {
    // Two disjoint rectangular islands: [0..40] and [60..100], gap in (40..60).
    let raw = RawTriangleMesh {
        vertices: vec![
            // Island 1 (z = 100)
            Vec3::new(0.0, 0.0, 100.0),
            Vec3::new(40.0, 0.0, 100.0),
            Vec3::new(40.0, 50.0, 100.0),
            Vec3::new(0.0, 50.0, 100.0),
            // Island 2 (z = 80)
            Vec3::new(60.0, 0.0, 80.0),
            Vec3::new(100.0, 0.0, 80.0),
            Vec3::new(100.0, 50.0, 80.0),
            Vec3::new(60.0, 50.0, 80.0),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
        layers: Vec::new(),
    };
    let mesh = TinMesh::from_raw_mesh(&raw, 0.0, 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);

    let line = SectionPolyline::from_line(Vec2::new(-10.0, 25.0), Vec2::new(110.0, 25.0)).unwrap();
    let prof = slice_surface_with_bvh("TwoIslands", &mesh, &bvh, &line);

    assert_eq!(
        prof.segments.len(),
        2,
        "must split into 2 continuous segments across empty gap"
    );
    assert!((prof.segments[0].start_chainage() - 10.0).abs() < 1e-9);
    assert!((prof.segments[0].end_chainage() - 50.0).abs() < 1e-9);
    assert!((prof.segments[1].start_chainage() - 70.0).abs() < 1e-9);
    assert!((prof.segments[1].end_chainage() - 110.0).abs() < 1e-9);
    assert!((prof.total_covered_length_m - 80.0).abs() < 1e-9);

    // Inside the gap (chainage 60.0 -> x = 50.0) elevation must be None
    assert!(prof.elevation_at(60.0).is_none());
    assert!((prof.elevation_at(30.0).unwrap() - 100.0).abs() < 1e-9);
    assert!((prof.elevation_at(90.0).unwrap() - 80.0).abs() < 1e-9);

    // Line completely outside the TIN produces an empty profile
    let miss_line =
        SectionPolyline::from_line(Vec2::new(0.0, 100.0), Vec2::new(100.0, 100.0)).unwrap();
    let miss_prof = slice_surface_with_bvh("Miss", &mesh, &bvh, &miss_line);
    assert!(miss_prof.is_empty());
    assert_eq!(miss_prof.total_covered_length_m, 0.0);
}

#[test]
fn edge_cases_vertex_hit_and_coplanar_shared_edge() {
    // 2x2 grid on [0..20] x [0..20] -> interior vertex at (10, 10), shared horizontal edge along y = 10,
    // and shared diagonal edge from (0, 0) to (20, 20).
    let z_fn = |x: f64, y: f64| 50.0 + 0.5 * x + 0.2 * y;
    let (mesh, bvh) = make_grid_tin(0.0, 0.0, 20.0, 20.0, 2, 2, z_fn);

    // 1. Coplanar with shared horizontal edge y = 10, passing directly through vertex (10, 10)
    let edge_line =
        SectionPolyline::from_line(Vec2::new(0.0, 10.0), Vec2::new(20.0, 10.0)).unwrap();
    let edge_prof = slice_surface_with_bvh("HorizontalEdge", &mesh, &bvh, &edge_line);
    assert_eq!(edge_prof.segments.len(), 1);
    assert!((edge_prof.total_covered_length_m - 20.0).abs() < 1e-9);
    for pair in edge_prof.segments[0].samples.windows(2) {
        assert!(pair[1].chainage >= pair[0].chainage);
    }
    assert!((edge_prof.elevation_at(10.0).unwrap() - z_fn(10.0, 10.0)).abs() < 1e-9);

    // 2. Coplanar with shared diagonal edge from (0, 0) through (10, 10) to (20, 20)
    let diag_line = SectionPolyline::from_line(Vec2::new(0.0, 0.0), Vec2::new(20.0, 20.0)).unwrap();
    let diag_prof = slice_surface_with_bvh("DiagonalEdge", &mesh, &bvh, &diag_line);
    assert_eq!(diag_prof.segments.len(), 1);
    let expected_len = (20.0_f64 * 20.0 + 20.0 * 20.0).sqrt();
    assert!((diag_prof.total_covered_length_m - expected_len).abs() < 1e-9);
    for s in &diag_prof.segments[0].samples {
        assert!((s.z - z_fn(s.easting, s.northing)).abs() < 1e-9);
    }
}

#[test]
fn multi_seam_clamping_inverted_seam_and_vertical_overlap() {
    // Domain [0..100] x [0..40], cut line along y = 20 from x = 0 to x = 100 (chainage == x).
    // - Topo: z = 100.0 everywhere.
    // - Pit Base: z = 60.0 everywhere.
    // - Seam A (upper):
    //     Roof:  z = 110.0 - 0.5 * x  (for x in [0..20], roof > topo=100 -> clamped to 100!)
    //                                 (at x = 80, roof = 70; at x = 100, roof = 60)
    //     Floor: z = 80.0             (for x in [60..100], roof < floor=80 -> INVERTED seam!)
    //   Let's compute exact Seam A analytical area on [0..100]:
    //     - x in [0, 20]: clamped roof = 100, floor = 80 -> thickness = 20 -> area = 20 * 20 = 400
    //     - x in [20, 60]: roof = 110 - 0.5*x (from 100 down to 80), floor = 80 -> triangle area = 0.5 * 40 * 20 = 400
    //     - x in [60, 100]: roof < floor -> inverted! thickness clamped to 0.0 -> area = 0, inverted_length = 40
    //     Total Seam A area = 800.0 m^2, inverted_length = 40.0 m.
    //
    // - Seam B (lower):
    //     Roof:  z = 85.0 (overlaps Seam A's effective floor = 80.0 on x in [0..60]!)
    //                     (on x in [60..100], Seam A collapsed to roof = 110 - 0.5*x, so ceiling drops from 80 to 60!)
    //     Floor: z = 50.0 (below Pit Base = 60.0 everywhere -> clamped to 60.0!)
    //   Let's verify Seam B exact area on [0..100]:
    //     - x in [0, 60]: ceiling = 80.0, base = 60.0 -> thickness = 20 -> area = 60 * 20 = 1200
    //     - x in [60, 100]: ceiling = 110 - 0.5*x (80 down to 60), base = 60.0 -> triangle area = 0.5 * 40 * 20 = 400
    //     Total Seam B area = 1600.0 m^2, overlap_clamped_length = 100.0 m.
    let (topo_m, topo_b) = make_grid_tin(0.0, 0.0, 100.0, 40.0, 4, 2, |_, _| 100.0);
    let (base_m, base_b) = make_grid_tin(0.0, 0.0, 100.0, 40.0, 4, 2, |_, _| 60.0);
    let (sa_r_m, sa_r_b) = make_grid_tin(0.0, 0.0, 100.0, 40.0, 4, 2, |x, _| 110.0 - 0.5 * x);
    let (sa_f_m, sa_f_b) = make_grid_tin(0.0, 0.0, 100.0, 40.0, 4, 2, |_, _| 80.0);
    let (sb_r_m, sb_r_b) = make_grid_tin(0.0, 0.0, 100.0, 40.0, 4, 2, |_, _| 85.0);
    let (sb_f_m, sb_f_b) = make_grid_tin(0.0, 0.0, 100.0, 40.0, 4, 2, |_, _| 50.0);

    let line = SectionPolyline::from_line(Vec2::new(0.0, 20.0), Vec2::new(100.0, 20.0)).unwrap();
    let res = slice_multi_seam_section(
        &line,
        Some(("Topo", &topo_m, &topo_b)),
        Some(("PitBase", &base_m, &base_b)),
        &[
            SeamSectionSpec {
                name: "SeamA",
                roof: &sa_r_m,
                roof_bvh: &sa_r_b,
                floor: &sa_f_m,
                floor_bvh: &sa_f_b,
            },
            SeamSectionSpec {
                name: "SeamB",
                roof: &sb_r_m,
                roof_bvh: &sb_r_b,
                floor: &sb_f_m,
                floor_bvh: &sb_f_b,
            },
        ],
    );

    assert_eq!(res.seams.len(), 2);

    let seam_a = &res.seams[0];
    assert!((seam_a.covered_length_m - 100.0).abs() < 1e-9);
    assert!(
        (seam_a.cross_sectional_area_m2 - 800.0).abs() < 1e-9,
        "SeamA area={} expected=800.0",
        seam_a.cross_sectional_area_m2
    );
    assert!(
        (seam_a.inverted_length_m - 40.0).abs() < 1e-9,
        "SeamA inverted_length={} expected=40.0",
        seam_a.inverted_length_m
    );
    assert!((seam_a.max_thickness_m - 20.0).abs() < 1e-9);
    assert!((seam_a.min_thickness_m - 0.0).abs() < 1e-9);
    // Every sample must satisfy z_floor <= z_roof and thickness >= 0.0
    for iv in &seam_a.intervals {
        for s in &iv.samples {
            assert!(s.z_floor <= s.z_roof + 1e-12);
            assert!(s.thickness >= 0.0);
        }
    }

    let seam_b = &res.seams[1];
    assert!((seam_b.covered_length_m - 100.0).abs() < 1e-9);
    assert!(
        (seam_b.cross_sectional_area_m2 - 1600.0).abs() < 1e-9,
        "SeamB area={} expected=1600.0",
        seam_b.cross_sectional_area_m2
    );
    assert!((seam_b.overlap_clamped_length_m - 100.0).abs() < 1e-9);
    assert!((seam_b.inverted_length_m - 0.0).abs() < 1e-9);
}

#[test]
fn utm_large_coordinate_translation_invariance() {
    let shift = Vec2::new(500_000.0, 9_800_000.0);

    let z_topo = |x: f64, y: f64| 150.0 + 0.12 * x - 0.08 * y;
    let z_roof = |x: f64, y: f64| 130.0 + 0.05 * x - 0.03 * y;
    let z_floor = |x: f64, y: f64| 122.0 + 0.04 * x - 0.02 * y;
    let z_base = |x: f64, _y: f64| 110.0 + 0.01 * x;

    // Local coordinates [0..100] x [0..100]
    let (topo_l, topo_lb) = make_grid_tin(0.0, 0.0, 100.0, 100.0, 5, 5, z_topo);
    let (roof_l, roof_lb) = make_grid_tin(0.0, 0.0, 100.0, 100.0, 5, 5, z_roof);
    let (floor_l, floor_lb) = make_grid_tin(0.0, 0.0, 100.0, 100.0, 5, 5, z_floor);
    let (base_l, base_lb) = make_grid_tin(0.0, 0.0, 100.0, 100.0, 5, 5, z_base);

    // UTM coordinates (+500_000 E, +9_800_000 N)
    let (topo_u, topo_ub) = make_grid_tin(
        shift.x,
        shift.y,
        shift.x + 100.0,
        shift.y + 100.0,
        5,
        5,
        |x, y| z_topo(x - shift.x, y - shift.y),
    );
    let (roof_u, roof_ub) = make_grid_tin(
        shift.x,
        shift.y,
        shift.x + 100.0,
        shift.y + 100.0,
        5,
        5,
        |x, y| z_roof(x - shift.x, y - shift.y),
    );
    let (floor_u, floor_ub) = make_grid_tin(
        shift.x,
        shift.y,
        shift.x + 100.0,
        shift.y + 100.0,
        5,
        5,
        |x, y| z_floor(x - shift.x, y - shift.y),
    );
    let (base_u, base_ub) = make_grid_tin(
        shift.x,
        shift.y,
        shift.x + 100.0,
        shift.y + 100.0,
        5,
        5,
        |x, y| z_base(x - shift.x, y - shift.y),
    );

    let line_l = SectionPolyline::from_arrays(&[[5.0, 10.0], [55.0, 40.0], [95.0, 90.0]]).unwrap();
    let line_u = SectionPolyline::from_arrays(&[
        [shift.x + 5.0, shift.y + 10.0],
        [shift.x + 55.0, shift.y + 40.0],
        [shift.x + 95.0, shift.y + 90.0],
    ])
    .unwrap();

    // Multi-surface simultaneous slice check
    let multi_l = slice_surfaces(
        &[
            SurfaceSectionInput {
                name: "Topo",
                mesh: &topo_l,
                bvh: &topo_lb,
            },
            SurfaceSectionInput {
                name: "PitBase",
                mesh: &base_l,
                bvh: &base_lb,
            },
        ],
        &line_l,
    );
    let multi_u = slice_surfaces(
        &[
            SurfaceSectionInput {
                name: "Topo",
                mesh: &topo_u,
                bvh: &topo_ub,
            },
            SurfaceSectionInput {
                name: "PitBase",
                mesh: &base_u,
                bvh: &base_ub,
            },
        ],
        &line_u,
    );
    assert_eq!(multi_l.len(), multi_u.len());
    for (pl, pu) in multi_l.iter().zip(&multi_u) {
        assert!((pl.total_covered_length_m - pu.total_covered_length_m).abs() < 1e-9);
        assert_eq!(pl.segments.len(), pu.segments.len());
    }

    // Multi-seam section invariance check
    let res_l = slice_multi_seam_section(
        &line_l,
        Some(("Topo", &topo_l, &topo_lb)),
        Some(("PitBase", &base_l, &base_lb)),
        &[SeamSectionSpec {
            name: "MainSeam",
            roof: &roof_l,
            roof_bvh: &roof_lb,
            floor: &floor_l,
            floor_bvh: &floor_lb,
        }],
    );
    let res_u = slice_multi_seam_section(
        &line_u,
        Some(("Topo", &topo_u, &topo_ub)),
        Some(("PitBase", &base_u, &base_ub)),
        &[SeamSectionSpec {
            name: "MainSeam",
            roof: &roof_u,
            roof_bvh: &roof_ub,
            floor: &floor_u,
            floor_bvh: &floor_ub,
        }],
    );

    let sl = &res_l.seams[0];
    let su = &res_u.seams[0];
    assert!((sl.covered_length_m - su.covered_length_m).abs() < 1e-9);
    assert!((sl.cross_sectional_area_m2 - su.cross_sectional_area_m2).abs() < 1e-9);
    assert!((sl.min_thickness_m - su.min_thickness_m).abs() < 1e-9);
    assert!((sl.max_thickness_m - su.max_thickness_m).abs() < 1e-9);
    assert!((sl.mean_thickness_m - su.mean_thickness_m).abs() < 1e-9);

    // Sample-by-sample chainage & Z agreement across the entire profile
    let tl = res_l.topo.as_ref().unwrap();
    let tu = res_u.topo.as_ref().unwrap();
    assert_eq!(tl.segments[0].samples.len(), tu.segments[0].samples.len());
    for (al, au) in tl.segments[0].samples.iter().zip(&tu.segments[0].samples) {
        assert!((al.chainage - au.chainage).abs() < 1e-9);
        assert!((al.z - au.z).abs() < 1e-9);
        assert!(((au.easting - shift.x) - al.easting).abs() < 1e-9);
        assert!(((au.northing - shift.y) - al.northing).abs() < 1e-9);
    }
}
