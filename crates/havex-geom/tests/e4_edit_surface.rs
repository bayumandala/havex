#![allow(clippy::unwrap_used)]

use havex_geom::{
    drape_polyline, extend_polyline_to, project_to_rl, project_to_surface, FlatBvh, PolylineEnd,
    RawTriangleMesh, TinMesh, Vec3,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;
const EPS: f64 = 1e-9;

fn assert_vec3_close(a: Vec3, b: Vec3, tol: f64) {
    let dx = (a.x - b.x).abs();
    let dy = (a.y - b.y).abs();
    let dz = (a.z - b.z).abs();
    assert!(
        dx <= tol && dy <= tol && dz <= tol,
        "expected {a:?} ≈ {b:?} within {tol}, diff=({dx:.3e}, {dy:.3e}, {dz:.3e})"
    );
}

/// Build a 2-triangle quad TIN over `[x0, x1] x [y0, y1]` with diagonal `(x0, y0) -> (x1, y1)`
/// and analytical elevation `z_fn(x, y)`.
fn make_quad_tin<F: Fn(f64, f64) -> f64>(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    z_fn: F,
) -> (TinMesh, FlatBvh) {
    let vertices = vec![
        Vec3::new(x0, y0, z_fn(x0, y0)),
        Vec3::new(x1, y0, z_fn(x1, y0)),
        Vec3::new(x1, y1, z_fn(x1, y1)),
        Vec3::new(x0, y1, z_fn(x0, y1)),
    ];
    let triangles = vec![[0, 1, 2], [0, 2, 3]];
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
fn extend_polyline_analytical_end_and_start_with_grade() {
    // Polyline with 3 vertices:
    // Start segment: (10, 5, 100) -> (0, 5, 95) has XY len 10, grade = -0.5 m/m.
    // End segment: (10, 5, 100) -> (20, 5, 102) has XY len 10, grade = +0.2 m/m.
    let poly = vec![
        Vec3::new(0.0, 5.0, 95.0),
        Vec3::new(10.0, 5.0, 100.0),
        Vec3::new(20.0, 5.0, 102.0),
    ];

    // Angled boundary on right: line through (30, 0) -> (26, 10) => x = 30 - 0.4 * y.
    // At y = 5, x = 28 => forward distance t = 8 m past (20, 5).
    // Expected Z = 102 + 8 * 0.2 = 103.6.
    let right_boundary = vec![(Vec3::new(30.0, 0.0, 500.0), Vec3::new(26.0, 10.0, 500.0))];
    let ext_end = extend_polyline_to(&poly, PolylineEnd::End, &right_boundary)
        .unwrap()
        .unwrap();
    assert_eq!(ext_end.len(), poly.len());
    assert_vec3_close(ext_end[0], poly[0], EPS);
    assert_vec3_close(ext_end[1], poly[1], EPS);
    assert_vec3_close(ext_end[2], Vec3::new(28.0, 5.0, 103.6), EPS);

    // Angled boundary on left: line through (-10, 0) -> (-2, 10) => x = -10 + 0.8 * y.
    // At y = 5, x = -6 => forward distance t = 6 m past (0, 5) in direction (-1, 0).
    // Expected Z = 95 + 6 * (-0.5) = 92.0.
    let left_boundary = vec![(Vec3::new(-10.0, 0.0, 0.0), Vec3::new(-2.0, 10.0, 0.0))];
    let ext_start = extend_polyline_to(&poly, PolylineEnd::Start, &left_boundary)
        .unwrap()
        .unwrap();
    assert_eq!(ext_start.len(), poly.len());
    assert_vec3_close(ext_start[0], Vec3::new(-6.0, 5.0, 92.0), EPS);
    assert_vec3_close(ext_start[1], poly[1], EPS);
    assert_vec3_close(ext_start[2], poly[2], EPS);
}

#[test]
fn extend_polyline_multiple_boundaries_and_edge_cases() {
    let poly = vec![Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 20.0)];

    // Multiple boundaries: backward (-5), far (50), degenerate zero-length, parallel, near (15).
    let boundaries = vec![
        (Vec3::new(-5.0, -5.0, 0.0), Vec3::new(-5.0, 5.0, 0.0)),
        (Vec3::new(50.0, -5.0, 0.0), Vec3::new(50.0, 5.0, 0.0)),
        (Vec3::new(12.0, 0.0, 0.0), Vec3::new(12.0, 0.0, 99.0)), // zero XY length
        (Vec3::new(11.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)),  // collinear/parallel
        (Vec3::new(15.0, -5.0, 0.0), Vec3::new(15.0, 5.0, 0.0)), // nearest forward (t = 5)
    ];
    let hit = extend_polyline_to(&poly, PolylineEnd::End, &boundaries)
        .unwrap()
        .unwrap();
    assert_vec3_close(hit[1], Vec3::new(15.0, 0.0, 25.0), EPS);

    // No forward intersection: backward only, parallel, and empty.
    let no_hit_bounds = vec![
        (Vec3::new(-5.0, -5.0, 0.0), Vec3::new(-5.0, 5.0, 0.0)),
        (Vec3::new(10.0, 2.0, 0.0), Vec3::new(20.0, 2.0, 0.0)),
    ];
    assert_eq!(
        extend_polyline_to(&poly, PolylineEnd::End, &no_hit_bounds).unwrap(),
        None
    );
    assert_eq!(
        extend_polyline_to(&poly, PolylineEnd::End, &[]).unwrap(),
        None
    );

    // Error cases: zero-XY end segment, < 2 vertices, non-finite coordinates.
    let zero_xy_end = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0)];
    assert!(extend_polyline_to(&zero_xy_end, PolylineEnd::End, &boundaries).is_err());
    assert!(
        extend_polyline_to(&[Vec3::new(0.0, 0.0, 0.0)], PolylineEnd::End, &boundaries).is_err()
    );
    assert!(extend_polyline_to(
        &poly,
        PolylineEnd::End,
        &[(Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(15.0, 5.0, 0.0))]
    )
    .is_err());
}

#[test]
fn drape_polyline_tilted_plane_edge_insertions_and_closed() {
    // Tilted plane z = 0.25*x - 0.5*y + 100 over [0, 10] x [0, 10]
    // with TIN diagonal edge from (0, 0) to (10, 10) (line y = x).
    let z_plane = |x: f64, y: f64| 0.25 * x - 0.5 * y + 100.0;
    let (tin, bvh) = make_quad_tin(0.0, 0.0, 10.0, 10.0, z_plane);

    // Horizontal segment (2, 6) -> (8, 6) crosses diagonal y = x at (6, 6).
    let open_poly = vec![Vec3::new(2.0, 6.0, -5.0), Vec3::new(8.0, 6.0, -5.0)];

    // With edge intersections ON: should insert exactly 1 vertex at (6, 6, z_plane(6, 6)).
    let draped = drape_polyline(&open_poly, false, &tin, &bvh, true).unwrap();
    assert_eq!(draped.outside_vertex_count, 0);
    assert_eq!(draped.inserted_vertex_count, 1);
    assert_eq!(draped.vertices.len(), 3);
    assert_vec3_close(
        draped.vertices[0],
        Vec3::new(2.0, 6.0, z_plane(2.0, 6.0)),
        EPS,
    );
    assert_vec3_close(
        draped.vertices[1],
        Vec3::new(6.0, 6.0, z_plane(6.0, 6.0)),
        EPS,
    );
    assert_vec3_close(
        draped.vertices[2],
        Vec3::new(8.0, 6.0, z_plane(8.0, 6.0)),
        EPS,
    );

    // With edge intersections OFF: exact original vertex count, 0 inserted.
    let no_insert = drape_polyline(&open_poly, false, &tin, &bvh, false).unwrap();
    assert_eq!(no_insert.outside_vertex_count, 0);
    assert_eq!(no_insert.inserted_vertex_count, 0);
    assert_eq!(no_insert.vertices.len(), 2);
    assert_vec3_close(
        no_insert.vertices[0],
        Vec3::new(2.0, 6.0, z_plane(2.0, 6.0)),
        EPS,
    );
    assert_vec3_close(
        no_insert.vertices[1],
        Vec3::new(8.0, 6.0, z_plane(8.0, 6.0)),
        EPS,
    );

    // Closed triangle where ONLY the closing edge (8, 2) -> (2, 8) crosses diagonal y = x at (5, 5).
    // Wait: (2, 8) -> (2, 6) stays above y=x; (2, 6) -> (8, 2) crosses y=x at (4.8, 4.133...);
    // Use (2, 8) -> (1, 5) -> (8, 2):
    //   edge 0: (2, 8) -> (1, 5) stays strictly in y > x (0 crossings)
    //   edge 1: (1, 5) -> (8, 2) crosses y = x at (3.8, 3.8) (1 crossing)
    //   closing edge 2: (8, 2) -> (2, 8) crosses y = x at (5.0, 5.0) (1 crossing)
    let closed_poly = vec![
        Vec3::new(2.0, 8.0, 0.0),
        Vec3::new(1.0, 5.0, 0.0),
        Vec3::new(8.0, 2.0, 0.0),
    ];
    let draped_closed = drape_polyline(&closed_poly, true, &tin, &bvh, true).unwrap();
    assert_eq!(draped_closed.outside_vertex_count, 0);
    assert_eq!(draped_closed.inserted_vertex_count, 2);
    assert_eq!(draped_closed.vertices.len(), 5);
    assert_vec3_close(
        draped_closed.vertices[0],
        Vec3::new(2.0, 8.0, z_plane(2.0, 8.0)),
        EPS,
    );
    // Closing edge crossing must be the last vertex, without duplicating vertices[0].
    assert_vec3_close(
        draped_closed.vertices[4],
        Vec3::new(5.0, 5.0, z_plane(5.0, 5.0)),
        EPS,
    );

    // Zero-XY-length segment should not error.
    let with_dup = vec![
        Vec3::new(2.0, 6.0, 0.0),
        Vec3::new(2.0, 6.0, 12.0),
        Vec3::new(8.0, 6.0, 0.0),
    ];
    let draped_dup = drape_polyline(&with_dup, false, &tin, &bvh, true).unwrap();
    assert_eq!(draped_dup.outside_vertex_count, 0);
    assert_eq!(draped_dup.inserted_vertex_count, 1);
    assert_eq!(draped_dup.vertices.len(), 4);
}

#[test]
fn drape_polyline_outside_vertices_preserve_z_and_insert_interior_crossings() {
    let z_plane = |x: f64, y: f64| 0.1 * x + 0.2 * y + 50.0;
    let (tin, bvh) = make_quad_tin(0.0, 0.0, 10.0, 10.0, z_plane);

    // Both endpoints outside TIN, but segment crosses TIN from (0, 4) through diagonal (4, 4) to (10, 4).
    let partial = vec![Vec3::new(-5.0, 4.0, 123.0), Vec3::new(15.0, 4.0, 456.0)];
    let res = drape_polyline(&partial, false, &tin, &bvh, true).unwrap();
    assert_eq!(res.outside_vertex_count, 2);
    assert_eq!(res.inserted_vertex_count, 3); // entry (0,4), diagonal (4,4), exit (10,4)
    assert_eq!(res.vertices.len(), 5);
    assert_vec3_close(res.vertices[0], partial[0], EPS);
    assert_vec3_close(res.vertices[1], Vec3::new(0.0, 4.0, z_plane(0.0, 4.0)), EPS);
    assert_vec3_close(res.vertices[2], Vec3::new(4.0, 4.0, z_plane(4.0, 4.0)), EPS);
    assert_vec3_close(
        res.vertices[3],
        Vec3::new(10.0, 4.0, z_plane(10.0, 4.0)),
        EPS,
    );
    assert_vec3_close(res.vertices[4], partial[1], EPS);

    // Fully outside TIN: no crossings, original Z preserved.
    let fully_outside = vec![Vec3::new(-10.0, 20.0, 77.0), Vec3::new(20.0, 20.0, 88.0)];
    let res_out = drape_polyline(&fully_outside, false, &tin, &bvh, true).unwrap();
    assert_eq!(res_out.outside_vertex_count, 2);
    assert_eq!(res_out.inserted_vertex_count, 0);
    assert_eq!(res_out.vertices, fully_outside);
}

#[test]
fn project_to_surface_and_project_to_rl() {
    let z_plane = |x: f64, y: f64| 0.3 * x - 0.1 * y + 200.0;
    let (tin, bvh) = make_quad_tin(0.0, 0.0, 10.0, 10.0, z_plane);

    // Single point inside.
    let pt_in = vec![Vec3::new(3.0, 7.0, 0.0)];
    let proj_pt = project_to_surface(&pt_in, &tin, &bvh).unwrap();
    assert_eq!(proj_pt.outside_vertex_count, 0);
    assert_eq!(proj_pt.inserted_vertex_count, 0);
    assert_eq!(proj_pt.vertices.len(), 1);
    assert_vec3_close(
        proj_pt.vertices[0],
        Vec3::new(3.0, 7.0, z_plane(3.0, 7.0)),
        EPS,
    );

    // Polyline with mix of inside & outside vertices (never inserts vertices).
    let mixed = vec![
        Vec3::new(-2.0, 5.0, 99.0),
        Vec3::new(2.0, 5.0, 10.0),
        Vec3::new(8.0, 5.0, 10.0),
        Vec3::new(12.0, 5.0, 88.0),
    ];
    let proj_poly = project_to_surface(&mixed, &tin, &bvh).unwrap();
    assert_eq!(proj_poly.outside_vertex_count, 2);
    assert_eq!(proj_poly.inserted_vertex_count, 0);
    assert_eq!(proj_poly.vertices.len(), 4);
    assert_vec3_close(proj_poly.vertices[0], mixed[0], EPS);
    assert_vec3_close(
        proj_poly.vertices[1],
        Vec3::new(2.0, 5.0, z_plane(2.0, 5.0)),
        EPS,
    );
    assert_vec3_close(
        proj_poly.vertices[2],
        Vec3::new(8.0, 5.0, z_plane(8.0, 5.0)),
        EPS,
    );
    assert_vec3_close(proj_poly.vertices[3], mixed[3], EPS);

    // project_to_rl sets exact constant Z and preserves X, Y.
    let rl_out = project_to_rl(&mixed, 155.25).unwrap();
    assert_eq!(rl_out.len(), mixed.len());
    for (orig, out) in mixed.iter().zip(&rl_out) {
        assert_eq!(out.x, orig.x);
        assert_eq!(out.y, orig.y);
        assert_eq!(out.z, 155.25);
    }

    // Invalid inputs rejected.
    assert!(project_to_rl(&mixed, f64::NAN).is_err());
    assert!(project_to_rl(&mixed, f64::INFINITY).is_err());
    assert!(project_to_rl(&[], 100.0).is_err());
    assert!(project_to_surface(&[], &tin, &bvh).is_err());
    assert!(project_to_surface(&[Vec3::new(f64::NAN, 0.0, 0.0)], &tin, &bvh).is_err());
}

#[test]
fn utm_translation_invariance_e4_ops() {
    let shift = Vec3::new(UTM_E, UTM_N, 0.0);
    let shift_pts = |pts: &[Vec3]| pts.iter().map(|&p| p + shift).collect::<Vec<_>>();

    // 1. extend_polyline_to
    let poly_local = vec![
        Vec3::new(0.0, 5.0, 95.0),
        Vec3::new(10.0, 5.0, 100.0),
        Vec3::new(20.0, 5.0, 102.0),
    ];
    let bound_local = vec![(Vec3::new(30.0, 0.0, 0.0), Vec3::new(26.0, 10.0, 0.0))];
    let bound_utm = vec![(bound_local[0].0 + shift, bound_local[0].1 + shift)];

    let ext_local = extend_polyline_to(&poly_local, PolylineEnd::End, &bound_local)
        .unwrap()
        .unwrap();
    let ext_utm = extend_polyline_to(&shift_pts(&poly_local), PolylineEnd::End, &bound_utm)
        .unwrap()
        .unwrap();
    for (a, b) in ext_local.iter().zip(&ext_utm) {
        assert_vec3_close(*a + shift, *b, EPS);
    }

    // 2. drape_polyline & project_to_surface
    let z_local = |x: f64, y: f64| 0.25 * x - 0.5 * y + 100.0;
    let z_utm = |x: f64, y: f64| z_local(x - UTM_E, y - UTM_N);
    let (tin_local, bvh_local) = make_quad_tin(0.0, 0.0, 10.0, 10.0, z_local);
    let (tin_utm, bvh_utm) = make_quad_tin(UTM_E, UTM_N, UTM_E + 10.0, UTM_N + 10.0, z_utm);

    let line_local = vec![Vec3::new(-2.0, 6.0, 11.0), Vec3::new(8.0, 6.0, 22.0)];
    let line_utm = shift_pts(&line_local);

    let drape_local = drape_polyline(&line_local, false, &tin_local, &bvh_local, true).unwrap();
    let drape_utm = drape_polyline(&line_utm, false, &tin_utm, &bvh_utm, true).unwrap();
    assert_eq!(
        drape_local.outside_vertex_count,
        drape_utm.outside_vertex_count
    );
    assert_eq!(
        drape_local.inserted_vertex_count,
        drape_utm.inserted_vertex_count
    );
    assert_eq!(drape_local.vertices.len(), drape_utm.vertices.len());
    for (a, b) in drape_local.vertices.iter().zip(&drape_utm.vertices) {
        assert_vec3_close(*a + shift, *b, EPS);
    }

    let proj_local = project_to_surface(&line_local, &tin_local, &bvh_local).unwrap();
    let proj_utm = project_to_surface(&line_utm, &tin_utm, &bvh_utm).unwrap();
    assert_eq!(
        proj_local.outside_vertex_count,
        proj_utm.outside_vertex_count
    );
    for (a, b) in proj_local.vertices.iter().zip(&proj_utm.vertices) {
        assert_vec3_close(*a + shift, *b, EPS);
    }

    // 3. project_to_rl
    let rl_local = project_to_rl(&line_local, 75.5).unwrap();
    let rl_utm = project_to_rl(&line_utm, 75.5).unwrap();
    for (a, b) in rl_local.iter().zip(&rl_utm) {
        assert_vec3_close(*a + shift, *b, EPS);
    }
}

#[test]
fn edit_edge_selection_extend_angled_project_and_offset_side_utm() {
    use havex_geom::{
        extend_open_polyline_straight, extend_polygon_append, offset_side_from_point_xy,
        polyline_edges_match_fence_2d, polyline_matches_fence_2d, project_to_rl_angled,
        project_to_surface_angled, FenceMatchMode, OffsetSide, Vec2,
    };

    // 1. Edge-only polygon box select: interior-only box does NOT match; edge-crossing box DOES match.
    let poly = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(100.0, 0.0),
        Vec2::new(100.0, 100.0),
        Vec2::new(0.0, 100.0),
    ];
    let interior_box = vec![
        Vec2::new(20.0, 20.0),
        Vec2::new(40.0, 20.0),
        Vec2::new(40.0, 40.0),
        Vec2::new(20.0, 40.0),
    ];
    let crossing_box = vec![
        Vec2::new(90.0, 20.0),
        Vec2::new(110.0, 20.0),
        Vec2::new(110.0, 40.0),
        Vec2::new(90.0, 40.0),
    ];
    assert!(polyline_matches_fence_2d(
        &poly,
        true,
        &interior_box,
        FenceMatchMode::default()
    ));
    assert!(!polyline_edges_match_fence_2d(
        &poly,
        true,
        &interior_box,
        FenceMatchMode::default()
    ));
    assert!(polyline_edges_match_fence_2d(
        &poly,
        true,
        &crossing_box,
        FenceMatchMode::default()
    ));

    // 2. Straight line extend on UTM preserves exact azimuth & grade.
    let line = vec![
        Vec3::new(UTM_E, UTM_N, 100.0),
        Vec3::new(UTM_E + 10.0, UTM_N, 105.0),
    ];
    let ext = extend_open_polyline_straight(
        &line,
        PolylineEnd::End,
        Vec3::new(UTM_E + 30.0, UTM_N + 5.0, 999.0),
    )
    .unwrap();
    assert_vec3_close(ext[1], Vec3::new(UTM_E + 30.0, UTM_N, 115.0), EPS);

    // 3. Polygon append extend appends after last vertex.
    let sq = vec![
        Vec3::new(UTM_E, UTM_N, 100.0),
        Vec3::new(UTM_E + 10.0, UTM_N, 100.0),
        Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 100.0),
    ];
    let exp = extend_polygon_append(&sq, &[Vec3::new(UTM_E, UTM_N + 10.0, 100.0)]).unwrap();
    assert_eq!(exp.len(), 4);

    // 4. Angled project to RL (45° batter -> horiz shift == |dz|).
    let flat_line = vec![
        Vec3::new(UTM_E, UTM_N, 100.0),
        Vec3::new(UTM_E + 20.0, UTM_N, 100.0),
    ];
    let proj_45 = project_to_rl_angled(&flat_line, false, 110.0, 45.0, OffsetSide::Left).unwrap();
    assert_vec3_close(proj_45[0], Vec3::new(UTM_E, UTM_N + 10.0, 110.0), 1e-6);
    assert_vec3_close(
        proj_45[1],
        Vec3::new(UTM_E + 20.0, UTM_N + 10.0, 110.0),
        1e-6,
    );

    // 5. Angled project to horizontal TIN surface at Z=110 (45° ray hits at Y + 10).
    let (tin, bvh) = make_quad_tin(
        UTM_E - 50.0,
        UTM_N - 50.0,
        UTM_E + 50.0,
        UTM_N + 50.0,
        |_, _| 110.0,
    );
    let surf_45 =
        project_to_surface_angled(&flat_line, false, &tin, &bvh, 45.0, OffsetSide::Left).unwrap();
    assert_eq!(surf_45.outside_vertex_count, 0);
    assert_vec3_close(
        surf_45.vertices[0],
        Vec3::new(UTM_E, UTM_N + 10.0, 110.0),
        1e-6,
    );

    // 6. Offset side detection from click point.
    assert_eq!(
        offset_side_from_point_xy(
            &flat_line,
            false,
            Vec3::new(UTM_E + 10.0, UTM_N + 5.0, 100.0)
        ),
        OffsetSide::Left
    );
    assert_eq!(
        offset_side_from_point_xy(
            &flat_line,
            false,
            Vec3::new(UTM_E + 10.0, UTM_N - 5.0, 100.0)
        ),
        OffsetSide::Right
    );
}

#[test]
fn project_mixed_elevation_switches_inward_outward_with_zero_crossing_and_no_coincident_corners() {
    use havex_geom::{
        project_by_height_angled, project_to_rl_angled_with_ref,
        project_to_surface_angled_with_ref, OffsetSide,
    };

    // Closed CCW rectangle with duplicate closing vertex (as DXF/CAD imports may produce):
    // Bottom edge (y=0) at Z=0, top edge (y=20) at Z=-20.
    // Projecting to RL=-10 at 45° with picked segment on bottom edge (Z=0) and click INWARD (Left):
    // - Bottom edge (Z=0 -> -10, dz=-10) projects INWARD to y=+10, x in [10, 30]
    // - Top edge (Z=-20 -> -10, dz=+10) projects OUTWARD to y=+30, x in [-10, 50]
    // - Side edges cross original polygon at exact Z=-10 points (40, 10, -10) and (0, 10, -10)
    let rect_with_dup_close = vec![
        Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 0.0),
        Vec3::new(UTM_E + 40.0, UTM_N + 0.0, 0.0),
        Vec3::new(UTM_E + 40.0, UTM_N + 20.0, -20.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 20.0, -20.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 0.0), // duplicate closing vertex
    ];
    let ref_bottom = Vec3::new(UTM_E + 20.0, UTM_N + 0.0, 0.0);
    let projected = project_to_rl_angled_with_ref(
        &rect_with_dup_close,
        true,
        -10.0,
        45.0,
        OffsetSide::Left,
        Some(ref_bottom),
    )
    .unwrap();

    // Must have 6 distinct vertices (4 corners + 2 exact Z=-10 crossings) and ZERO coincident pairs.
    assert_eq!(projected.len(), 6);
    for i in 0..projected.len() {
        let a = projected[i];
        let b = projected[(i + 1) % projected.len()];
        let d_xy = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
        assert!(
            d_xy > 1e-4,
            "coincident/overlapping corner detected between v[{i}] and next: d_xy={d_xy}"
        );
        assert!((a.z - (-10.0)).abs() <= 1e-6);
    }

    // Verify bottom edge moved inward (y=10) and top edge moved outward (y=30).
    let has_inward_v0 = projected
        .iter()
        .any(|v| (v.x - (UTM_E + 10.0)).abs() <= 1e-5 && (v.y - (UTM_N + 10.0)).abs() <= 1e-5);
    let has_outward_v2 = projected
        .iter()
        .any(|v| (v.x - (UTM_E + 50.0)).abs() <= 1e-5 && (v.y - (UTM_N + 30.0)).abs() <= 1e-5);
    let has_crossing_right = projected
        .iter()
        .any(|v| (v.x - (UTM_E + 40.0)).abs() <= 1e-5 && (v.y - (UTM_N + 10.0)).abs() <= 1e-5);
    let has_crossing_left = projected
        .iter()
        .any(|v| (v.x - UTM_E).abs() <= 1e-5 && (v.y - (UTM_N + 10.0)).abs() <= 1e-5);
    assert!(has_inward_v0, "Z=0 corner must project inward");
    assert!(has_outward_v2, "Z=-20 corner must project outward");
    assert!(
        has_crossing_right && has_crossing_left,
        "projected polygon must cross original edges at exact Z=-10 elevation"
    );

    // Same mixed-elevation check against a flat TIN surface at Z=-10.
    let (tin, bvh) = make_quad_tin(
        UTM_E - 100.0,
        UTM_N - 100.0,
        UTM_E + 150.0,
        UTM_N + 150.0,
        |_, _| -10.0,
    );
    let surf_res = project_to_surface_angled_with_ref(
        &rect_with_dup_close,
        true,
        &tin,
        &bvh,
        45.0,
        OffsetSide::Left,
        Some(ref_bottom),
    )
    .unwrap();
    assert_eq!(surf_res.outside_vertex_count, 0);
    assert!(
        surf_res.vertices.iter().any(|v| v.y > UTM_N + 25.0),
        "Z=-20 side must project outward to surface Z=-10"
    );
    assert!(
        surf_res
            .vertices
            .iter()
            .any(|v| (v.y - (UTM_N + 10.0)).abs() <= 0.5
                && v.x > UTM_E + 5.0
                && v.x < UTM_E + 35.0),
        "Z=0 side must project inward to surface Z=-10"
    );

    // Project By Height (+10m and -10m) at 45° with duplicate closing vertex: no coincident corners.
    let sq_dup = vec![
        Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 100.0),
        Vec3::new(UTM_E + 40.0, UTM_N + 0.0, 100.0),
        Vec3::new(UTM_E + 40.0, UTM_N + 40.0, 100.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 40.0, 100.0),
        Vec3::new(UTM_E + 0.0, UTM_N + 0.0, 100.0),
    ];
    let up_10 = project_by_height_angled(&sq_dup, true, 10.0, 45.0, OffsetSide::Outward).unwrap();
    assert_eq!(up_10.len(), 4);
    assert_vec3_close(up_10[0], Vec3::new(UTM_E - 10.0, UTM_N - 10.0, 110.0), 1e-5);

    let dn_10 = project_by_height_angled(&sq_dup, true, -10.0, 45.0, OffsetSide::Inward).unwrap();
    assert_eq!(dn_10.len(), 4);
    assert_vec3_close(dn_10[0], Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 90.0), 1e-5);
}

#[test]
fn resample_density_densifies_simplifies_preserves_corners_and_utm_invariant() {
    use havex_geom::{resample_polyline_density, SamplingDensityOptions};

    // 1. spacing_m == 0.0 is an exact no-op.
    let raw = vec![
        Vec3::new(UTM_E, UTM_N, 100.0),
        Vec3::new(UTM_E + 1.0, UTM_N, 100.0),
        Vec3::new(UTM_E + 100.0, UTM_N, 100.0),
    ];
    let noop = resample_polyline_density(&raw, false, SamplingDensityOptions::off()).unwrap();
    assert_eq!(noop, raw);
    assert!(
        resample_polyline_density(&raw, false, SamplingDensityOptions::with_spacing(-5.0)).is_err()
    );
    assert!(
        resample_polyline_density(&raw, false, SamplingDensityOptions::with_spacing(f64::NAN))
            .is_err()
    );

    let opts = SamplingDensityOptions::with_spacing(20.0);

    // 2. Straight 100m line with 2 vertices -> 6 vertices at exact 20m spacing.
    let long_line = vec![
        Vec3::new(UTM_E, UTM_N, 100.0),
        Vec3::new(UTM_E + 100.0, UTM_N, 110.0),
    ];
    let densified = resample_polyline_density(&long_line, false, opts).unwrap();
    assert_eq!(densified.len(), 6);
    for (i, &pt) in densified.iter().enumerate() {
        assert_vec3_close(
            pt,
            Vec3::new(UTM_E + (i as f64) * 20.0, UTM_N, 100.0 + (i as f64) * 2.0),
            EPS,
        );
    }

    // 3. Dense collinear 21m line (every 1m) -> simplified & split evenly to 3 vertices (no 1m sliver).
    let dense_21: Vec<Vec3> = (0..=21)
        .map(|i| Vec3::new(UTM_E + i as f64, UTM_N, 50.0))
        .collect();
    let simp_21 = resample_polyline_density(&dense_21, false, opts).unwrap();
    assert_eq!(simp_21.len(), 3);
    assert_vec3_close(simp_21[1], Vec3::new(UTM_E + 10.5, UTM_N, 50.0), EPS);

    // 4. Sharp 90° XY corner preserved even when legs are < 20m, with dense collinear input.
    let mut l_shape = Vec::new();
    for i in 0..=10 {
        l_shape.push(Vec3::new(UTM_E + i as f64, UTM_N, 100.0));
    }
    for j in 1..=10 {
        l_shape.push(Vec3::new(UTM_E + 10.0, UTM_N + j as f64, 100.0));
    }
    let l_out = resample_polyline_density(&l_shape, false, opts).unwrap();
    assert_eq!(l_out.len(), 3);
    assert_vec3_close(l_out[1], Vec3::new(UTM_E + 10.0, UTM_N, 100.0), EPS);

    // 5. 3D vertical slope break (crest/toe) preserved on straight XY line.
    let mut slope_profile = Vec::new();
    for i in 0..=10 {
        slope_profile.push(Vec3::new(UTM_E + i as f64, UTM_N, 100.0));
    }
    for i in 11..=20 {
        // 45° batter downward (1m drop per 1m horizontal).
        slope_profile.push(Vec3::new(UTM_E + i as f64, UTM_N, 100.0 - (i - 10) as f64));
    }
    let slope_out = resample_polyline_density(&slope_profile, false, opts).unwrap();
    assert!(
        slope_out
            .iter()
            .any(|p| (p.x - (UTM_E + 10.0)).abs() <= EPS && (p.z - 100.0).abs() <= EPS),
        "crest grade break at x=10 must be preserved, got {slope_out:?}"
    );

    // 6. Smooth 90° haul-road curve (radius 20m, 1° steps) preserves curve detail via cumulative turn.
    let arc: Vec<Vec3> = (0..=90)
        .map(|deg| {
            let rad = (deg as f64).to_radians();
            Vec3::new(UTM_E + 20.0 * rad.cos(), UTM_N + 20.0 * rad.sin(), 100.0)
        })
        .collect();
    let arc_out = resample_polyline_density(&arc, false, opts).unwrap();
    assert!(
        arc_out.len() >= 6 && arc_out.len() <= 12,
        "smooth 90° curve should retain intermediate curve vertices without keeping all 91, got {}",
        arc_out.len()
    );

    // 7. Closed square (60m x 60m) with dense input -> 12 vertices (4 corners + 2 per 60m edge) & UTM invariant.
    let sq_local = vec![
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(60.0, 0.0, 10.0),
        Vec3::new(60.0, 60.0, 10.0),
        Vec3::new(0.0, 60.0, 10.0),
    ];
    let shift = Vec3::new(UTM_E, UTM_N, 0.0);
    let sq_utm: Vec<Vec3> = sq_local.iter().map(|&p| p + shift).collect();
    let res_local = resample_polyline_density(&sq_local, true, opts).unwrap();
    let res_utm = resample_polyline_density(&sq_utm, true, opts).unwrap();
    assert_eq!(res_local.len(), 12);
    assert_eq!(res_utm.len(), 12);
    for (a, b) in res_local.iter().zip(&res_utm) {
        assert_vec3_close(*a + shift, *b, EPS);
    }
}

#[test]
fn drape_and_project_to_surface_with_density_follows_tin_and_preserves_ridge() {
    use havex_geom::{
        drape_polyline_with_density, project_to_surface_with_density, SamplingDensityOptions,
    };

    // Tent/ridge TIN along x = UTM_E + 50: rises from Z=100 at x=0 to Z=125 at x=50, drops to Z=100 at x=100.
    let ridge_z = |x: f64, _y: f64| {
        let lx = x - UTM_E;
        if lx <= 50.0 {
            100.0 + 0.5 * lx
        } else {
            125.0 - 0.5 * (lx - 50.0)
        }
    };
    let verts = vec![
        Vec3::new(UTM_E, UTM_N, ridge_z(UTM_E, UTM_N)),
        Vec3::new(UTM_E + 50.0, UTM_N, ridge_z(UTM_E + 50.0, UTM_N)),
        Vec3::new(UTM_E + 100.0, UTM_N, ridge_z(UTM_E + 100.0, UTM_N)),
        Vec3::new(UTM_E, UTM_N + 40.0, ridge_z(UTM_E, UTM_N + 40.0)),
        Vec3::new(
            UTM_E + 50.0,
            UTM_N + 40.0,
            ridge_z(UTM_E + 50.0, UTM_N + 40.0),
        ),
        Vec3::new(
            UTM_E + 100.0,
            UTM_N + 40.0,
            ridge_z(UTM_E + 100.0, UTM_N + 40.0),
        ),
    ];
    let tris = vec![[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]];
    let raw = RawTriangleMesh {
        vertices: verts,
        triangles: tris,
        layers: Vec::new(),
    };
    let tin = TinMesh::from_raw_mesh(&raw, 0.0, 1e-10).unwrap();
    let bvh = FlatBvh::build(&tin);

    let line = vec![
        Vec3::new(UTM_E + 5.0, UTM_N + 20.0, 200.0),
        Vec3::new(UTM_E + 95.0, UTM_N + 20.0, 200.0),
    ];
    let density = SamplingDensityOptions::with_spacing(20.0);

    // Drape with 20m density: keeps ridge break at x = UTM_E + 50 and spaces each 45m slope <= 20m.
    let draped = drape_polyline_with_density(&line, false, &tin, &bvh, true, density).unwrap();
    assert!(
        draped
            .vertices
            .iter()
            .any(|v| (v.x - (UTM_E + 50.0)).abs() <= 1e-4 && (v.z - 125.0).abs() <= 1e-4),
        "draped result must preserve ridge crest at x=50, z=125"
    );
    for w in draped.vertices.windows(2) {
        let xy = (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
        assert!(xy <= 20.0 + 1e-6, "segment XY length {xy} exceeded 20m");
    }
    for &v in &draped.vertices {
        assert!((v.z - ridge_z(v.x, v.y)).abs() <= 1e-4);
    }

    // Project To Surface vertical (90°) with 20m density matches ridge + <= 20m spacing.
    let proj_v = project_to_surface_with_density(
        &line,
        false,
        &tin,
        &bvh,
        90.0,
        havex_geom::OffsetSide::Left,
        None,
        true,
        density,
    )
    .unwrap();
    assert_eq!(proj_v.vertices.len(), draped.vertices.len());
    for &v in &proj_v.vertices {
        assert!((v.z - ridge_z(v.x, v.y)).abs() <= 1e-4);
    }

    // Project To Surface vertical (90°) with density OFF but insert_edge_intersections ON:
    // inserts exact ridge crest & diagonal TIN edge crossings without extra 20m subdivision.
    let proj_v_edges_only = project_to_surface_with_density(
        &line,
        false,
        &tin,
        &bvh,
        90.0,
        havex_geom::OffsetSide::Left,
        None,
        true,
        SamplingDensityOptions::off(),
    )
    .unwrap();
    assert!(
        proj_v_edges_only.vertices.len() > 2,
        "expected TIN edge crossings when insert_edge_intersections=true"
    );
    assert!(proj_v_edges_only
        .vertices
        .iter()
        .any(|v| (v.x - (UTM_E + 50.0)).abs() <= 1e-4 && (v.z - 125.0).abs() <= 1e-4));

    // Project To Surface angled (45° batter) with density OFF & insert_edge_intersections ON:
    // line at Y = UTM_N + 5, Z = 135 projects down at 45° toward +Y (Left of +X) onto the ridge TIN,
    // inserting exact TIN edge crossing at the ridge crest (x = UTM_E + 50, z = 125, y = UTM_N + 15).
    let batter_line = vec![
        Vec3::new(UTM_E + 5.0, UTM_N + 5.0, 135.0),
        Vec3::new(UTM_E + 95.0, UTM_N + 5.0, 135.0),
    ];
    let proj_angled = project_to_surface_with_density(
        &batter_line,
        false,
        &tin,
        &bvh,
        45.0,
        havex_geom::OffsetSide::Left,
        None,
        true,
        SamplingDensityOptions::off(),
    )
    .unwrap();
    assert_eq!(proj_angled.outside_vertex_count, 0);
    assert!(
        proj_angled.vertices.len() > 2,
        "angled batter projection with insert_edge_intersections=true must insert exact TIN edge crossings"
    );
    assert!(
        proj_angled.vertices.iter().any(|v| {
            (v.x - (UTM_E + 50.0)).abs() <= 1e-4
                && (v.y - (UTM_N + 15.0)).abs() <= 1e-4
                && (v.z - 125.0).abs() <= 1e-4
        }),
        "angled 45° batter must hit exact ridge crest at (50, 15, 125), got {:?}",
        proj_angled.vertices
    );
    for &v in &proj_angled.vertices {
        assert!(
            (v.z - ridge_z(v.x, v.y)).abs() <= 1e-4,
            "angled projected vertex {v:?} must lie on ridge TIN"
        );
    }
}
