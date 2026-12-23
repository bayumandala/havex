#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_geom::{
    barycentric_z, build_cdt, canonical_edge, clip_tin_to_boundaries, clip_tin_to_boundary,
    filter_max_edge_length, filter_max_edge_length_scoped, filter_max_edge_length_with_options,
    is_ccw_2d, point_in_triangle_2d, segment_intersects_aabb_2d_local, Aabb2, BoundaryPolygon,
    EdgeLengthMode, EdgeTrimScope, FlatBvh, GeomError, LocalFrame, RawTriangleMesh, TinMesh, Vec2,
    Vec3,
};
use std::collections::BTreeSet;

const UTM_SHIFT: Vec3 = Vec3::new(500_000.0, 9_800_000.0, 120.0);

fn assert_all_ccw_and_valid(mesh: &TinMesh, min_area: f64) {
    assert!(!mesh.triangles.is_empty(), "mesh must have triangles");
    let pts: Vec<Vec3> = mesh
        .vertices
        .iter()
        .copied()
        .map(Vec3::from_array)
        .collect();
    let frame = LocalFrame::from_points(&pts).unwrap();
    for &[i0, i1, i2] in &mesh.triangles {
        let a = Vec3::from_array(mesh.vertices[i0 as usize]);
        let b = Vec3::from_array(mesh.vertices[i1 as usize]);
        let c = Vec3::from_array(mesh.vertices[i2 as usize]);
        assert!(
            is_ccw_2d(a.xy(), b.xy(), c.xy(), frame),
            "triangle [{i0}, {i1}, {i2}] is not strictly CCW"
        );
        let area = havex_geom::triangle_area_2d_local(a, b, c);
        assert!(
            area >= min_area,
            "triangle area {area} < min_area {min_area}"
        );
    }
}

fn collect_mesh_edges(mesh: &TinMesh) -> BTreeSet<[u32; 2]> {
    let mut set = BTreeSet::new();
    for &[a, b, c] in &mesh.triangles {
        set.insert(canonical_edge(a, b));
        set.insert(canonical_edge(b, c));
        set.insert(canonical_edge(c, a));
    }
    set
}

#[test]
fn cdt_regular_grid_and_collinear_points() {
    let mut pts = Vec::new();
    for iy in 0..10 {
        for ix in 0..10 {
            pts.push(Vec3::new(
                ix as f64 * 10.0,
                iy as f64 * 10.0,
                (ix + iy) as f64,
            ));
        }
    }
    // Add extra collinear points on edges and interior diagonals.
    pts.push(Vec3::new(5.0, 0.0, 0.5));
    pts.push(Vec3::new(45.0, 90.0, 13.5));
    pts.push(Vec3::new(25.0, 25.0, 5.0));

    let mesh = build_cdt(&pts, &[], 1e-10).unwrap();
    assert_all_ccw_and_valid(&mesh, 1e-10);
    // Exact 90x90 square area = 8100.0 m^2.
    assert!((mesh.area_2d() - 8100.0).abs() < 1e-9);
}

#[test]
fn cdt_deterministic_random_point_cloud() {
    let mut seed: u64 = 0x5EED_C0DE_1234_5678;
    let mut next_f64 = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 11) as f64) / ((1u64 << 53) as f64)
    };

    let mut pts = Vec::with_capacity(200);
    for _ in 0..200 {
        pts.push(Vec3::new(
            next_f64() * 500.0,
            next_f64() * 500.0,
            50.0 + next_f64() * 30.0,
        ));
    }

    let m1 = build_cdt(&pts, &[], 1e-10).unwrap();
    let m2 = build_cdt(&pts, &[], 1e-10).unwrap();
    assert_all_ccw_and_valid(&m1, 1e-10);
    assert_eq!(m1.triangles, m2.triangles, "CDT must be 100% deterministic");
}

#[test]
fn cdt_breaklines_l_t_and_cross_shapes() {
    // 5x5 grid with perturbed Z + explicit L, T, and post-split Cross breaklines
    // cutting diagonally across the grid so constraint recovery MUST perform edge swaps.
    let mut pts = Vec::new();
    for iy in 0..5 {
        for ix in 0..5 {
            pts.push(Vec3::new(
                ix as f64 * 10.0,
                iy as f64 * 10.0,
                100.0 + 0.5 * ix as f64,
            ));
        }
    }
    let idx = |x: u32, y: u32| y * 5 + x;

    // L-shape: (0,0) -> (4,1) -> (3,4)
    let l_edges = [[idx(0, 0), idx(4, 1)], [idx(4, 1), idx(3, 4)]];
    let mesh_l = build_cdt(&pts, &l_edges, 1e-10).unwrap();
    assert_all_ccw_and_valid(&mesh_l, 1e-10);
    let edges_l = collect_mesh_edges(&mesh_l);
    for &[u, v] in &l_edges {
        assert!(edges_l.contains(&canonical_edge(u, v)));
    }

    // T-shape: horizontal bar (0,2)-(2,2)-(4,2) (passes collinearly through (1,2) and (3,2))
    // + diagonal stem (2,2)-(1,4). CDT automatically splits collinear vertices on constraints.
    let t_edges = [
        [idx(0, 2), idx(2, 2)],
        [idx(2, 2), idx(4, 2)],
        [idx(2, 2), idx(1, 4)],
    ];
    let mesh_t = build_cdt(&pts, &t_edges, 1e-10).unwrap();
    assert_all_ccw_and_valid(&mesh_t, 1e-10);
    let edges_t = collect_mesh_edges(&mesh_t);
    for expected in [
        canonical_edge(idx(0, 2), idx(1, 2)),
        canonical_edge(idx(1, 2), idx(2, 2)),
        canonical_edge(idx(2, 2), idx(3, 2)),
        canonical_edge(idx(3, 2), idx(4, 2)),
        canonical_edge(idx(2, 2), idx(1, 4)),
    ] {
        assert!(
            edges_t.contains(&expected),
            "missing T-shape edge {expected:?}"
        );
        assert!(mesh_t.breakline_edges.contains(&expected));
    }

    // Cross-shape (already split at center (2,2) as produced by M1 sanitizer):
    // diagonals (0,1)-(2,2)-(4,3) and (1,4)-(2,2)-(3,0)
    let cross_edges = [
        [idx(0, 1), idx(2, 2)],
        [idx(2, 2), idx(4, 3)],
        [idx(1, 4), idx(2, 2)],
        [idx(2, 2), idx(3, 0)],
    ];
    let mesh_x = build_cdt(&pts, &cross_edges, 1e-10).unwrap();
    assert_all_ccw_and_valid(&mesh_x, 1e-10);
    let edges_x = collect_mesh_edges(&mesh_x);
    for &[u, v] in &cross_edges {
        let ce = canonical_edge(u, v);
        assert!(edges_x.contains(&ce), "missing cross breakline {ce:?}");
        assert!(mesh_x.breakline_edges.contains(&ce));
    }
}

#[test]
fn cdt_utm_translation_invariance() {
    let local_pts = vec![
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(40.0, 0.0, 12.0),
        Vec3::new(80.0, 5.0, 15.0),
        Vec3::new(80.0, 60.0, 20.0),
        Vec3::new(35.0, 65.0, 18.0),
        Vec3::new(0.0, 55.0, 14.0),
        Vec3::new(20.0, 25.0, 13.0),
        Vec3::new(55.0, 30.0, 16.0),
        Vec3::new(42.0, 48.0, 17.0),
    ];
    let breaklines = vec![[0, 7], [7, 3]];

    let utm_pts: Vec<Vec3> = local_pts.iter().map(|&p| p + UTM_SHIFT).collect();

    let m_local = build_cdt(&local_pts, &breaklines, 1e-10).unwrap();
    let m_utm = build_cdt(&utm_pts, &breaklines, 1e-10).unwrap();

    assert_all_ccw_and_valid(&m_local, 1e-10);
    assert_all_ccw_and_valid(&m_utm, 1e-10);

    assert_eq!(m_local.triangle_count(), m_utm.triangle_count());
    assert_eq!(m_local.triangles, m_utm.triangles);
    assert_eq!(m_local.breakline_edges, m_utm.breakline_edges);
    assert!((m_local.area_2d() - m_utm.area_2d()).abs() < 1e-9);
}

#[test]
fn cdt_error_cases_and_from_raw_mesh() {
    assert!(matches!(
        build_cdt(&[Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)], &[], 1e-10),
        Err(GeomError::InsufficientPoints { count: 2 })
    ));
    assert!(matches!(
        build_cdt(
            &[
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 10.0, 1.0),
                Vec3::new(20.0, 20.0, 2.0),
            ],
            &[],
            1e-10
        ),
        Err(GeomError::CollinearPoints)
    ));
    assert!(matches!(
        build_cdt(
            &[
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(0.0, 10.0, 0.0),
            ],
            &[[0, 9]],
            1e-10
        ),
        Err(GeomError::InvalidBreaklineIndex { .. })
    ));

    // RawTriangleMesh with one CW triangle, one CCW triangle sharing an edge, and one degenerate sliver.
    let mut raw = RawTriangleMesh::new();
    let a = Vec3::new(0.0, 0.0, 10.0) + UTM_SHIFT;
    let b = Vec3::new(10.0, 0.0, 10.0) + UTM_SHIFT;
    let c = Vec3::new(10.0, 10.0, 10.0) + UTM_SHIFT;
    let d = Vec3::new(0.0, 10.0, 10.0) + UTM_SHIFT;
    raw.push_triangle(a, c, b, "MESH"); // CW
    raw.push_triangle(a, c, d, "MESH"); // CCW
    raw.push_triangle(a, a, b, "MESH"); // Degenerate

    let tin = TinMesh::from_raw_mesh(&raw, 0.001, 1e-10).unwrap();
    assert_eq!(tin.vertex_count(), 4);
    assert_eq!(tin.triangle_count(), 2);
    assert_all_ccw_and_valid(&tin, 1e-10);
    assert!((tin.area_2d() - 100.0).abs() < 1e-9);
}

#[test]
fn max_edge_length_filter_removes_concave_c_bridge_triangles() {
    // Build a C-shaped point cloud: left spine (x=0,10, y=0..100),
    // bottom arm (x=0..100, y=0,10), top arm (x=0..100, y=90,100).
    // Gap between bottom arm (y=10) and top arm (y=90) is 80 m wide.
    let mut pts = Vec::new();
    for iy in 0..=10 {
        for ix in 0..=10 {
            let x = ix as f64 * 10.0;
            let y = iy as f64 * 10.0;
            let in_c = ix <= 1 || iy <= 1 || iy >= 9;
            if in_c {
                // Slight elevation ramp to also test Slope3D vs Plan2D.
                let z = 100.0 + if ix >= 8 && iy >= 9 { 30.0 } else { 0.0 };
                pts.push(Vec3::new(x, y, z) + UTM_SHIFT);
            }
        }
    }

    let cdt = build_cdt(&pts, &[], 1e-10).unwrap();
    // Without filter, convex hull area is 100*100 = 10,000 m^2.
    assert!((cdt.area_2d() - 10_000.0).abs() < 1e-6);

    // Filter with max_edge_length = 20.0 m (Plan2D): removes all 80 m bridge triangles across the C-gap.
    // C-shape area (2800 m^2) + two 10x10 inner corner chamfer triangles (2 * 50 = 100 m^2, hypotenuse 14.14 m <= 20 m) = 2900 m^2.
    let filtered_2d = filter_max_edge_length(&cdt, 20.0, EdgeLengthMode::Plan2D).unwrap();
    assert_all_ccw_and_valid(&filtered_2d, 1e-10);
    assert!(
        (filtered_2d.area_2d() - 2900.0).abs() < 1e-6,
        "expected C-shape filtered area 2900.0, got {}",
        filtered_2d.area_2d()
    );
    for &[i0, i1, i2] in &filtered_2d.triangles {
        assert!(filtered_2d.edge_length_2d(i0, i1).unwrap() <= 20.0 + 1e-9);
        assert!(filtered_2d.edge_length_2d(i1, i2).unwrap() <= 20.0 + 1e-9);
        assert!(filtered_2d.edge_length_2d(i2, i0).unwrap() <= 20.0 + 1e-9);
    }

    // With Slope3D and max_edge_length = 20.0 m, the 30 m vertical step edges are also pruned.
    let filtered_3d = filter_max_edge_length(&cdt, 20.0, EdgeLengthMode::Slope3D).unwrap();
    assert_all_ccw_and_valid(&filtered_3d, 1e-10);
    assert!(filtered_3d.triangle_count() < filtered_2d.triangle_count());
}

#[test]
fn flat_bvh_matches_brute_force_on_utm_mesh() {
    // 8x8 tilted plane grid in UTM coordinates.
    let mut pts = Vec::new();
    for iy in 0..8 {
        for ix in 0..8 {
            let lx = ix as f64 * 15.0;
            let ly = iy as f64 * 12.0;
            let z = 100.0 + 0.08 * lx - 0.04 * ly;
            pts.push(Vec3::new(lx, ly, z) + UTM_SHIFT);
        }
    }
    let mesh = build_cdt(&pts, &[], 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);

    let tri_aabb = |ti: usize| {
        let [i0, i1, i2] = mesh.triangles[ti];
        let a = Vec3::from_array(mesh.vertices[i0 as usize]).xy();
        let b = Vec3::from_array(mesh.vertices[i1 as usize]).xy();
        let c = Vec3::from_array(mesh.vertices[i2 as usize]).xy();
        let mut bb = Aabb2::from_two_points(a, b);
        bb.expand_point(c);
        bb
    };

    // 1. AABB 2D queries vs brute-force.
    let boxes = [
        Aabb2::new(
            Vec2::new(10.0, 10.0) + UTM_SHIFT.xy(),
            Vec2::new(50.0, 45.0) + UTM_SHIFT.xy(),
        ),
        Aabb2::new(
            Vec2::new(80.0, 60.0) + UTM_SHIFT.xy(),
            Vec2::new(150.0, 120.0) + UTM_SHIFT.xy(),
        ),
        Aabb2::new(
            Vec2::new(-50.0, -50.0) + UTM_SHIFT.xy(),
            Vec2::new(-10.0, -10.0) + UTM_SHIFT.xy(),
        ),
    ];
    for q in boxes {
        let mut got = Vec::new();
        bvh.query_aabb_2d(q, &mut got);
        got.sort_unstable();
        got.dedup();

        let expected: Vec<u32> = (0..mesh.triangles.len())
            .filter(|&ti| tri_aabb(ti).intersects(q))
            .map(|ti| ti as u32)
            .collect();
        // BVH leaf nodes may include extra siblings inside the same leaf AABB;
        // verify every brute-force hit is returned and every returned hit's leaf overlaps.
        for &e in &expected {
            assert!(got.contains(&e), "BVH missed AABB candidate {e}");
        }
        // Filter returned candidates by exact triangle AABB to confirm 100% set equality.
        let got_exact: Vec<u32> = got
            .into_iter()
            .filter(|&ti| tri_aabb(ti as usize).intersects(q))
            .collect();
        assert_eq!(got_exact, expected);
    }

    // 2. Point XY queries vs brute-force (interior, shared edges, vertices, outside).
    let test_points = [
        Vec2::new(22.5, 18.0),
        Vec2::new(30.0, 24.0), // exact vertex
        Vec2::new(30.0, 18.0), // on edge
        Vec2::new(99.9, 80.1),
        Vec2::new(-5.0, 10.0), // outside
    ];
    for lp in test_points {
        let wp = lp + UTM_SHIFT.xy();
        let bvh_res = bvh.query_point_xy(&mesh, wp);

        let mut bf_res: Option<(u32, f64)> = None;
        for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
            let a = Vec3::from_array(mesh.vertices[i0 as usize]);
            let b = Vec3::from_array(mesh.vertices[i1 as usize]);
            let c = Vec3::from_array(mesh.vertices[i2 as usize]);
            let frame = LocalFrame::new(a);
            if point_in_triangle_2d(wp, a.xy(), b.xy(), c.xy(), frame) {
                if let Some(z) = barycentric_z(wp, a, b, c, frame) {
                    bf_res = Some((ti as u32, z));
                    break;
                }
            }
        }

        match (bvh_res, bf_res) {
            (None, None) => {}
            (Some((bi, bz)), Some((fi, fz))) => {
                assert_eq!(bi, fi);
                assert!((bz - fz).abs() < 1e-12);
                let exact_z = 100.0 + UTM_SHIFT.z + 0.08 * lp.x - 0.04 * lp.y;
                assert!((bz - exact_z).abs() < 1e-9);
            }
            _ => panic!("BVH vs brute-force mismatch for point {lp:?}: {bvh_res:?} vs {bf_res:?}"),
        }
    }

    // 3. Segment 2D queries vs brute-force.
    let segs = [
        (Vec2::new(5.0, 5.0), Vec2::new(100.0, 80.0)),
        (Vec2::new(45.0, -10.0), Vec2::new(45.0, 100.0)), // vertical
        (Vec2::new(-10.0, 36.0), Vec2::new(120.0, 36.0)), // horizontal
    ];
    for (sa, sb) in segs {
        let wa = sa + UTM_SHIFT.xy();
        let wb = sb + UTM_SHIFT.xy();
        let mut got = Vec::new();
        bvh.query_segment_2d(wa, wb, &mut got);
        got.sort_unstable();
        got.dedup();

        let expected: Vec<u32> = (0..mesh.triangles.len())
            .filter(|&ti| segment_intersects_aabb_2d_local(wa, wb, tri_aabb(ti)))
            .map(|ti| ti as u32)
            .collect();
        let got_exact: Vec<u32> = got
            .into_iter()
            .filter(|&ti| segment_intersects_aabb_2d_local(wa, wb, tri_aabb(ti as usize)))
            .collect();
        assert_eq!(got_exact, expected);
    }
}

#[test]
fn exact_polygon_clipping_rect_concave_l_and_hole_utm() {
    // Plane z = 0.05 * lx - 0.03 * ly + 150.0 over [0, 100] x [0, 100] shifted to UTM.
    let plane_z = |lx: f64, ly: f64| 0.05 * lx - 0.03 * ly + 150.0;
    let mut pts = Vec::new();
    for iy in 0..=5 {
        for ix in 0..=5 {
            let lx = ix as f64 * 20.0;
            let ly = iy as f64 * 20.0;
            pts.push(Vec3::new(
                lx + UTM_SHIFT.x,
                ly + UTM_SHIFT.y,
                plane_z(lx, ly),
            ));
        }
    }
    let mesh = build_cdt(&pts, &[], 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);

    let shift2 = |x: f64, y: f64| Vec2::new(x + UTM_SHIFT.x, y + UTM_SHIFT.y);

    // (a) Rectangle [13.5, 86.5] x [17.25, 79.75] -> area = 73.0 * 62.5 = 4562.5 m^2.
    let rect = BoundaryPolygon {
        exterior: vec![
            shift2(13.5, 17.25),
            shift2(86.5, 17.25),
            shift2(86.5, 79.75),
            shift2(13.5, 79.75),
        ],
        holes: vec![],
    };
    let clipped_rect = clip_tin_to_boundary(&mesh, &bvh, &rect, 1e-10).unwrap();
    assert_all_ccw_and_valid(&clipped_rect, 1e-10);
    let expected_rect_area = 73.0 * 62.5;
    let rel_err_rect = (clipped_rect.area_2d() - expected_rect_area).abs() / expected_rect_area;
    assert!(
        rel_err_rect < 1e-9,
        "rect clipping area rel err {rel_err_rect}"
    );
    for &v in &clipped_rect.vertices {
        let z_exp = plane_z(v[0] - UTM_SHIFT.x, v[1] - UTM_SHIFT.y);
        assert!((v[2] - z_exp).abs() < 1e-9, "rect Z deviation > 1e-9");
    }

    // (b) Concave L-shape: [10, 90]x[10, 90] minus top-right [45, 90]x[50, 90].
    // Area = 80*80 - 45*40 = 6400 - 1800 = 4600.0 m^2.
    let l_poly = BoundaryPolygon {
        exterior: vec![
            shift2(10.0, 10.0),
            shift2(90.0, 10.0),
            shift2(90.0, 50.0),
            shift2(45.0, 50.0),
            shift2(45.0, 90.0),
            shift2(10.0, 90.0),
        ],
        holes: vec![],
    };
    let clipped_l = clip_tin_to_boundary(&mesh, &bvh, &l_poly, 1e-10).unwrap();
    assert_all_ccw_and_valid(&clipped_l, 1e-10);
    let expected_l_area = 4600.0;
    let rel_err_l = (clipped_l.area_2d() - expected_l_area).abs() / expected_l_area;
    assert!(
        rel_err_l < 1e-9,
        "concave L clipping area rel err {rel_err_l}"
    );
    for &v in &clipped_l.vertices {
        let z_exp = plane_z(v[0] - UTM_SHIFT.x, v[1] - UTM_SHIFT.y);
        assert!((v[2] - z_exp).abs() < 1e-9, "L-shape Z deviation > 1e-9");
    }

    // (c) Rectangle [10, 90]x[10, 90] with interior hole [32.5, 67.5]x[28.0, 62.0].
    // Area = 80*80 - 35*34 = 6400 - 1190 = 5210.0 m^2.
    let poly_with_hole = BoundaryPolygon {
        exterior: vec![
            shift2(10.0, 10.0),
            shift2(90.0, 10.0),
            shift2(90.0, 90.0),
            shift2(10.0, 90.0),
        ],
        holes: vec![vec![
            shift2(32.5, 28.0),
            shift2(67.5, 28.0),
            shift2(67.5, 62.0),
            shift2(32.5, 62.0),
        ]],
    };
    let clipped_hole = clip_tin_to_boundary(&mesh, &bvh, &poly_with_hole, 1e-10).unwrap();
    assert_all_ccw_and_valid(&clipped_hole, 1e-10);
    let expected_hole_area = 5210.0;
    let rel_err_hole = (clipped_hole.area_2d() - expected_hole_area).abs() / expected_hole_area;
    assert!(
        rel_err_hole < 1e-9,
        "hole clipping area rel err {rel_err_hole}"
    );
    for &v in &clipped_hole.vertices {
        let z_exp = plane_z(v[0] - UTM_SHIFT.x, v[1] - UTM_SHIFT.y);
        assert!((v[2] - z_exp).abs() < 1e-9, "hole Z deviation > 1e-9");
    }
}

#[test]
fn boundary_polygon_methods_and_multi_polygon_clipping_utm() {
    let shift2 = |x: f64, y: f64| Vec2::new(x + UTM_SHIFT.x, y + UTM_SHIFT.y);

    // Polygon with hole: [0, 40]x[0, 40] minus [10, 30]x[10, 30] -> net area = 1600 - 400 = 1200 m^2.
    let poly_a = BoundaryPolygon {
        exterior: vec![
            shift2(0.0, 0.0),
            shift2(40.0, 0.0),
            shift2(40.0, 40.0),
            shift2(0.0, 40.0),
        ],
        holes: vec![vec![
            shift2(10.0, 10.0),
            shift2(10.0, 30.0),
            shift2(30.0, 30.0),
            shift2(30.0, 10.0),
        ]],
    };

    assert!((poly_a.area_2d() - 1200.0).abs() < 1e-9);
    let bb = poly_a.aabb().unwrap();
    assert_eq!(bb.min, shift2(0.0, 0.0));
    assert_eq!(bb.max, shift2(40.0, 40.0));

    // Point containment checks: interior, exterior edge, inside hole, outside.
    assert!(poly_a.contains_point_2d(shift2(5.0, 5.0)));
    assert!(poly_a.contains_point_2d(shift2(0.0, 20.0))); // on exterior edge
    assert!(!poly_a.contains_point_2d(shift2(20.0, 20.0))); // strictly inside hole
    assert!(!poly_a.contains_point_2d(shift2(-1.0, 5.0))); // outside

    // Second intersecting block: [60, 90]x[20, 70] -> area = 30 * 50 = 1500 m^2.
    let poly_b = BoundaryPolygon {
        exterior: vec![
            shift2(60.0, 20.0),
            shift2(90.0, 20.0),
            shift2(90.0, 70.0),
            shift2(60.0, 70.0),
        ],
        holes: vec![],
    };

    // Third block completely outside the TIN [0, 100]x[0, 100] -> must be skipped, not error!
    let poly_far = BoundaryPolygon {
        exterior: vec![
            shift2(500.0, 500.0),
            shift2(550.0, 500.0),
            shift2(550.0, 550.0),
            shift2(500.0, 550.0),
        ],
        holes: vec![],
    };

    // Build tilted TIN over [0, 100]x[0, 100] shifted to UTM.
    let plane_z = |lx: f64, ly: f64| 0.04 * lx + 0.02 * ly + 100.0;
    let mut pts = Vec::new();
    for iy in 0..=4 {
        for ix in 0..=4 {
            let lx = ix as f64 * 25.0;
            let ly = iy as f64 * 25.0;
            pts.push(Vec3::new(
                lx + UTM_SHIFT.x,
                ly + UTM_SHIFT.y,
                plane_z(lx, ly),
            ));
        }
    }
    let mesh = build_cdt(&pts, &[], 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);

    let clipped =
        clip_tin_to_boundaries(&mesh, &bvh, &[poly_far.clone(), poly_a, poly_b], 1e-10).unwrap();
    assert_all_ccw_and_valid(&clipped, 1e-10);
    let expected_area = 1200.0 + 1500.0;
    let rel_err = (clipped.area_2d() - expected_area).abs() / expected_area;
    assert!(rel_err < 1e-9, "multi-boundary area rel err {rel_err}");
    for &v in &clipped.vertices {
        let z_exp = plane_z(v[0] - UTM_SHIFT.x, v[1] - UTM_SHIFT.y);
        assert!((v[2] - z_exp).abs() < 1e-9);
    }

    // Empty boundaries -> InvalidBoundaryPolygon.
    assert!(matches!(
        clip_tin_to_boundaries(&mesh, &bvh, &[], 1e-10),
        Err(GeomError::InvalidBoundaryPolygon(_))
    ));
    // All non-intersecting boundaries -> DegenerateMesh.
    assert!(matches!(
        clip_tin_to_boundaries(&mesh, &bvh, &[poly_far], 1e-10),
        Err(GeomError::DegenerateMesh(_))
    ));
}

#[test]
fn max_edge_length_preserve_breaklines_keeps_long_bench_wall_and_prunes_bridge() {
    // Straight bench wall breakline from (0, 0) to (150, 0) (length 150 m > max_edge_length 100 m),
    // with an apex at (75, 40) (edges to (0,0) and (150,0) are sqrt(75^2+40^2) = 85.0 m <= 100 m).
    // Plus a distant non-breakline bridge vertex at (75, 220) forming > 150 m non-breakline edges.
    let pts = vec![
        Vec3::new(0.0, 0.0, 100.0) + UTM_SHIFT,    // 0: wall start
        Vec3::new(150.0, 0.0, 100.0) + UTM_SHIFT,  // 1: wall end (150 m breakline)
        Vec3::new(75.0, 40.0, 110.0) + UTM_SHIFT,  // 2: valid bench toe (85.0 m 2D, 85.59 m 3D)
        Vec3::new(75.0, 220.0, 110.0) + UTM_SHIFT, // 3: far point creating 180+ m non-breakline bridges
    ];
    let cdt = build_cdt(&pts, &[[0, 1]], 1e-10).unwrap();
    assert_eq!(cdt.triangle_count(), 3);

    // Without preserve_breaklines: all triangles exceed 100 m (wall is 150 m, bridges are > 180 m).
    assert!(matches!(
        filter_max_edge_length(&cdt, 100.0, EdgeLengthMode::Plan2D),
        Err(GeomError::DegenerateMesh(_))
    ));

    // With preserve_breaklines = true (Plan2D): bench wall triangle [0, 1, 2] survives,
    // while both non-breakline bridge triangles touching vertex 3 are pruned!
    let kept_2d =
        filter_max_edge_length_with_options(&cdt, 100.0, EdgeLengthMode::Plan2D, true).unwrap();
    assert_all_ccw_and_valid(&kept_2d, 1e-10);
    assert_eq!(kept_2d.triangle_count(), 1);
    assert_eq!(kept_2d.breakline_edges.len(), 1);
    assert!((kept_2d.area_2d() - 0.5 * 150.0 * 40.0).abs() < 1e-9);

    // Same with Slope3D (85.59 m <= 100 m for non-breakline edges of [0, 1, 2]).
    let kept_3d =
        filter_max_edge_length_with_options(&cdt, 100.0, EdgeLengthMode::Slope3D, true).unwrap();
    assert_all_ccw_and_valid(&kept_3d, 1e-10);
    assert_eq!(kept_3d.triangle_count(), 1);
    assert_eq!(kept_3d.breakline_edges.len(), 1);
}

#[test]
fn clip_tin_self_intersecting_bowtie_boundary_succeeds_at_utm() {
    // Regression test: real-world CAD/MineScape boundary polygons often contain small
    // digitized self-intersecting corners (bowtie crossings where edge [i, i+1] crosses [i-1, i+2]).
    let mut pts = Vec::new();
    for iy in 0..=4 {
        for ix in 0..=4 {
            pts.push(
                Vec3::new(ix as f64 * 25.0, iy as f64 * 25.0, 100.0 + 0.1 * ix as f64) + UTM_SHIFT,
            );
        }
    }
    let mesh = build_cdt(&pts, &[], 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);

    // Rectangle [10, 90] x [10, 90] with a self-intersecting bowtie loop at the top-right corner:
    // (90, 10) -> (90, 90) -> (80, 85) -> (95, 80) -> (10, 90) -> (10, 10)
    // Edge (80,85)-(95,80) strictly crosses edge (90,10)-(90,90)!
    let bowtie_boundary = BoundaryPolygon {
        exterior: vec![
            Vec2::new(10.0, 10.0) + UTM_SHIFT.xy(),
            Vec2::new(90.0, 10.0) + UTM_SHIFT.xy(),
            Vec2::new(90.0, 90.0) + UTM_SHIFT.xy(),
            Vec2::new(80.0, 85.0) + UTM_SHIFT.xy(),
            Vec2::new(95.0, 80.0) + UTM_SHIFT.xy(),
            Vec2::new(10.0, 90.0) + UTM_SHIFT.xy(),
        ],
        holes: Vec::new(),
    };

    let clipped = clip_tin_to_boundary(&mesh, &bvh, &bowtie_boundary, 1e-10).unwrap();
    assert_all_ccw_and_valid(&clipped, 1e-10);
    assert!(clipped.triangle_count() > 0);
    // Clipped area must stay strictly within the mesh extent and positive.
    assert!(clipped.area_2d() > 4_000.0 && clipped.area_2d() < 7_000.0);
}

#[test]
fn boundary_peel_removes_concave_bridge_triangles_without_interior_holes_utm() {
    // L-shaped point cloud with 20m spacing:
    // - Bottom bar: x in [0, 100], y in [0, 40] (area = 4000 m^2)
    // - Left bar:   x in [0, 40],  y in [40, 100] (area = 2400 m^2)
    // True concave L-shape area = 6400 m^2.
    // Convex hull adds triangle (40, 100)-(100, 40)-(40, 40) = 1800 m^2 -> 8200 m^2.
    // Interior diagonal in 20x20 cell is 28.28 m; bridge edge (40,100)-(100,40) is 84.85 m.
    let mut pts = Vec::new();
    for iy in 0..=5 {
        for ix in 0..=5 {
            let lx = ix as f64 * 20.0;
            let ly = iy as f64 * 20.0;
            if lx > 40.0 && ly > 40.0 {
                continue;
            }
            pts.push(Vec3::new(lx, ly, 100.0 + 0.05 * lx) + UTM_SHIFT);
        }
    }

    let cdt = build_cdt(&pts, &[], 1e-10).unwrap();
    assert!(
        (cdt.area_2d() - 8_200.0).abs() < 1e-6,
        "untrimmed convex hull area should be 8200, got {}",
        cdt.area_2d()
    );

    // Threshold 25 m peels all concave-bay bridge triangles (84.85 m, 56.57 m, 28.28 m) down to
    // the exact 6400 m^2 L-shape (whose true exterior edges are 20 m <= 25 m), while keeping all
    // interior 20x20 cells intact despite their 28.28 m interior diagonals.
    let peeled = filter_max_edge_length_scoped(
        &cdt,
        25.0,
        EdgeLengthMode::Plan2D,
        true,
        EdgeTrimScope::BoundaryPeel,
    )
    .unwrap();
    assert_all_ccw_and_valid(&peeled, 1e-10);
    assert!(
        (peeled.area_2d() - 6_400.0).abs() < 1e-6,
        "boundary-peeled L-shape area should be 6400, got {}",
        peeled.area_2d()
    );

    // By contrast, AllTriangles at 25 m removes interior triangles whose 28.28 m diagonals exceed 25 m.
    let all_tris_err = filter_max_edge_length_scoped(
        &cdt,
        25.0,
        EdgeLengthMode::Plan2D,
        true,
        EdgeTrimScope::AllTriangles,
    );
    assert!(
        all_tris_err.is_err(),
        "AllTriangles at 25m should drop triangles with 28.28m interior diagonals"
    );
}

#[test]
fn build_cdt_remaps_duplicate_xy_vertex_referenced_by_breakline() {
    let pts = vec![
        Vec3::new(0.0, 0.0, 10.0) + UTM_SHIFT,
        Vec3::new(10.0, 0.0, 10.0) + UTM_SHIFT,
        Vec3::new(0.0, 10.0, 10.0) + UTM_SHIFT,
        Vec3::new(10.0, 10.0, 10.0) + UTM_SHIFT,
        Vec3::new(0.0, 0.0, 12.0) + UTM_SHIFT, // duplicate XY of vertex 0
    ];
    let mesh = build_cdt(&pts, &[[4, 3]], 1e-10).unwrap();
    assert_all_ccw_and_valid(&mesh, 1e-10);
    assert!(!mesh.breakline_edges.is_empty());
}
