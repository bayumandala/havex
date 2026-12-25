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
