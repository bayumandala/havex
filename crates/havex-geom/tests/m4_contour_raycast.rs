#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_cdt, extract_contours, pick_boundary_2d, pick_boundary_nearest_2d, pick_vertical,
    raycast_all, raycast_nearest, raycast_nearest_multi, Aabb3, BoundaryFeature, BoundaryPolygon,
    ContourOptions, FlatBvh, GeomError, Ray3D, TinMesh, Vec2, Vec3,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_000_000.0;

fn build_inclined_plane_tin(shift_e: f64, shift_n: f64) -> TinMesh {
    // z(x, y) = 0.5 * x_local + 10.0 on [0, 20] x [0, 10]
    // Elevations span [10.0, 20.0].
    let mut pts = Vec::new();
    for ix in 0..=4 {
        for iy in 0..=2 {
            let lx = (ix as f64) * 5.0;
            let ly = (iy as f64) * 5.0;
            let z = 0.5 * lx + 10.0;
            pts.push(Vec3::new(shift_e + lx, shift_n + ly, z));
        }
    }
    build_cdt(&pts, &[], 1e-10).unwrap()
}

fn build_pyramid_tin(shift_e: f64, shift_n: f64) -> TinMesh {
    // Square base [-10, 10] x [-10, 10] at z = 0.0, apex at (0, 0, 10.0).
    let pts = vec![
        Vec3::new(shift_e - 10.0, shift_n - 10.0, 0.0),
        Vec3::new(shift_e + 10.0, shift_n - 10.0, 0.0),
        Vec3::new(shift_e + 10.0, shift_n + 10.0, 0.0),
        Vec3::new(shift_e - 10.0, shift_n + 10.0, 0.0),
        Vec3::new(shift_e, shift_n, 10.0),
    ];
    build_cdt(&pts, &[], 1e-10).unwrap()
}

#[test]
fn contour_inclined_plane_analytical_exact() {
    let tin = build_inclined_plane_tin(0.0, 0.0);
    let opts = ContourOptions {
        interval: 1.0,
        major_interval: Some(5.0),
        z_min: None,
        z_max: None,
    };

    let res = extract_contours(&tin, &opts).unwrap();

    // Levels from z = 10.0 to 20.0:
    // z = 10.0 touches only the bottom boundary edge (no vertex strictly < 10.0), so 0 segments.
    // z = 11.0 ..= 20.0 (10 levels) each produce a vertical line x = 2*(z - 10) of length 10.0 m.
    // Wait: at z = 20.0, the right edge x = 20 has z = 20.0 and interior vertices have z < 20.0,
    // so the strict half-open rule emits the edge at x = 20.0 as well (length 10.0 m).
    assert_eq!(res.levels.len(), 10);
    assert_eq!(res.polylines.len(), 10);

    for (idx, poly) in res.polylines.iter().enumerate() {
        let expected_z = 11.0 + (idx as f64);
        assert!((poly.elevation - expected_z).abs() < 1e-12);
        assert!(!poly.is_closed);

        let expected_major = (expected_z - 15.0).abs() < 1e-9 || (expected_z - 20.0).abs() < 1e-9;
        assert_eq!(poly.is_major, expected_major);

        let expected_x = 2.0 * (expected_z - 10.0);
        for pt in &poly.points {
            assert!((pt.x - expected_x).abs() < 1e-12);
            assert!((pt.z - expected_z).abs() < 1e-12);
        }
        assert!((poly.length_2d() - 10.0).abs() < 1e-12);
    }

    assert_eq!(res.major_count(), 2); // z = 15.0 and z = 20.0
    assert_eq!(res.minor_count(), 8);
    assert!((res.total_length_2d() - 100.0).abs() < 1e-11);
}

#[test]
fn contour_pyramid_closed_loop_analytical() {
    let tin = build_pyramid_tin(0.0, 0.0);
    let opts = ContourOptions {
        interval: 2.5,
        major_interval: Some(5.0),
        z_min: Some(2.5),
        z_max: Some(7.5),
    };

    let res = extract_contours(&tin, &opts).unwrap();
    assert_eq!(res.levels, vec![2.5, 5.0, 7.5]);
    assert_eq!(res.polylines.len(), 3);
    assert_eq!(res.closed_count(), 3);

    // At height z on a pyramid of half-width 10 and height 10:
    // half-width = 10 * (1 - z/10), so square perimeter = 8 * half-width = 80 * (1 - z/10).
    for poly in &res.polylines {
        assert!(poly.is_closed);
        let expected_perimeter = 80.0 * (1.0 - poly.elevation / 10.0);
        assert!(
            (poly.length_2d() - expected_perimeter).abs() < 1e-11,
            "z={} got {} expected {}",
            poly.elevation,
            poly.length_2d(),
            expected_perimeter
        );
        for pt in &poly.points {
            assert_eq!(pt.z, poly.elevation);
        }
    }
    assert_eq!(res.major_count(), 1); // z = 5.0
    assert_eq!(res.minor_count(), 2); // z = 2.5, 7.5
}

#[test]
fn contour_edge_cases_vertex_on_level_and_flat_triangles() {
    // 1. Flat horizontal mesh at z = 5.0 -> must emit 0 contours at z = 5.0 (no artifacts).
    let flat_pts = vec![
        Vec3::new(0.0, 0.0, 5.0),
        Vec3::new(10.0, 0.0, 5.0),
        Vec3::new(10.0, 10.0, 5.0),
        Vec3::new(0.0, 10.0, 5.0),
    ];
    let flat_tin = build_cdt(&flat_pts, &[], 1e-10).unwrap();
    let flat_res = extract_contours(&flat_tin, &ContourOptions::new(1.0)).unwrap();
    assert!(flat_res.polylines.is_empty());

    // 2. Mesh with interior vertex at EXACT contour elevation z = 5.0.
    // Sloped ramp z(x, y) = x on [0, 10] x [0, 10] with an explicit grid point at (5, 5, 5).
    let ramp_pts = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::new(5.0, 5.0, 5.0),
        Vec3::new(10.0, 5.0, 10.0),
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(5.0, 10.0, 5.0),
        Vec3::new(10.0, 10.0, 10.0),
    ];
    let ramp_tin = build_cdt(&ramp_pts, &[], 1e-10).unwrap();
    let opts = ContourOptions {
        interval: 5.0,
        major_interval: Some(5.0),
        z_min: Some(5.0),
        z_max: Some(5.0),
    };
    let res = extract_contours(&ramp_tin, &opts).unwrap();
    assert_eq!(res.polylines.len(), 1);
    let poly = &res.polylines[0];
    assert!(!poly.is_closed);
    assert!((poly.length_2d() - 10.0).abs() < 1e-12);
    // No zero-length segments
    for w in poly.points.windows(2) {
        assert!(w[0].distance_2d(w[1]) > 1e-6);
    }

    // 3. Invalid options rejected cleanly.
    assert!(matches!(
        extract_contours(&ramp_tin, &ContourOptions::new(0.0)),
        Err(GeomError::InvalidContourInterval(_))
    ));
    assert!(matches!(
        extract_contours(&ramp_tin, &ContourOptions::new(-2.0)),
        Err(GeomError::InvalidContourInterval(_))
    ));
    assert!(matches!(
        extract_contours(&ramp_tin, &ContourOptions::new(f64::NAN)),
        Err(GeomError::InvalidContourInterval(_))
    ));
    assert!(matches!(
        extract_contours(
            &ramp_tin,
            &ContourOptions {
                interval: 1.0,
                major_interval: Some(0.0),
                z_min: None,
                z_max: None,
            }
        ),
        Err(GeomError::InvalidMajorContourInterval(_))
    ));
    assert!(matches!(
        extract_contours(
            &ramp_tin,
            &ContourOptions {
                interval: 1.0,
                major_interval: None,
                z_min: Some(10.0),
                z_max: Some(5.0),
            }
        ),
        Err(GeomError::InvalidContourRange { .. })
    ));
}

#[test]
fn contour_utm_translation_invariance_and_bit_determinism() {
    let local_tin = build_pyramid_tin(0.0, 0.0);
    let utm_tin = build_pyramid_tin(UTM_E, UTM_N);
    let opts = ContourOptions {
        interval: 1.0,
        major_interval: Some(5.0),
        z_min: None,
        z_max: None,
    };

    let res_local = extract_contours(&local_tin, &opts).unwrap();
    let res_utm_1 = extract_contours(&utm_tin, &opts).unwrap();
    let res_utm_2 = extract_contours(&utm_tin, &opts).unwrap();

    assert_eq!(res_local.levels, res_utm_1.levels);
    assert_eq!(res_local.polylines.len(), res_utm_1.polylines.len());
    assert!((res_local.total_length_2d() - res_utm_1.total_length_2d()).abs() < 1e-9);

    for (pl, pu) in res_local.polylines.iter().zip(res_utm_1.polylines.iter()) {
        assert_eq!(pl.is_closed, pu.is_closed);
        assert_eq!(pl.is_major, pu.is_major);
        assert_eq!(pl.points.len(), pu.points.len());
        for (a, b) in pl.points.iter().zip(pu.points.iter()) {
            assert!(((b.x - UTM_E) - a.x).abs() < 1e-9);
            assert!(((b.y - UTM_N) - a.y).abs() < 1e-9);
            assert!((b.z - a.z).abs() < 1e-12);
        }
    }

    // Bit-for-bit determinism across repeated runs (including rayon parallel execution).
    assert_eq!(res_utm_1.levels.len(), res_utm_2.levels.len());
    assert_eq!(res_utm_1.polylines.len(), res_utm_2.polylines.len());
    for (p1, p2) in res_utm_1.polylines.iter().zip(res_utm_2.polylines.iter()) {
        assert_eq!(p1.elevation.to_bits(), p2.elevation.to_bits());
        assert_eq!(p1.is_major, p2.is_major);
        assert_eq!(p1.is_closed, p2.is_closed);
        assert_eq!(p1.points.len(), p2.points.len());
        for (a, b) in p1.points.iter().zip(p2.points.iter()) {
            assert_eq!(a.x.to_bits(), b.x.to_bits());
            assert_eq!(a.y.to_bits(), b.y.to_bits());
            assert_eq!(a.z.to_bits(), b.z.to_bits());
        }
    }
}

#[test]
fn raycast_vertical_and_oblique_utm_inclined_plane() {
    let tin = build_inclined_plane_tin(UTM_E, UTM_N);
    let bvh = FlatBvh::build(&tin);

    // Plane: z = 0.5 * (x - UTM_E) + 10.0
    // Unit normal: (-0.5, 0, 1) / sqrt(1.25)
    let expected_normal = Vec3::new(-0.5, 0.0, 1.0).scale(1.0 / 1.25_f64.sqrt());
    let expected_slope = (1.0 / 1.25_f64.sqrt()).acos().to_degrees();

    // 1. Vertical ray at local (7.0, 3.0) -> z = 13.5
    let target_x = UTM_E + 7.0;
    let target_y = UTM_N + 3.0;
    let target_z = 13.5;

    let v_ray = Ray3D::new(
        Vec3::new(target_x, target_y, 100.0),
        Vec3::new(0.0, 0.0, -1.0),
    )
    .unwrap();
    let v_hit = raycast_nearest(&tin, &bvh, v_ray).unwrap().unwrap();
    assert!((v_hit.t - (100.0 - target_z)).abs() < 1e-9);
    assert!((v_hit.point.x - target_x).abs() < 1e-9);
    assert!((v_hit.point.y - target_y).abs() < 1e-9);
    assert!((v_hit.point.z - target_z).abs() < 1e-9);
    assert!((v_hit.normal - expected_normal).length() < 1e-9);
    assert!((v_hit.slope_deg - expected_slope).abs() < 1e-9);
    let bsum = v_hit.barycentric[0] + v_hit.barycentric[1] + v_hit.barycentric[2];
    assert!((bsum - 1.0).abs() < 1e-12);

    // Verify pick_vertical helper matches.
    let pv_hit = pick_vertical(&tin, &bvh, target_x, target_y)
        .unwrap()
        .unwrap();
    assert!((pv_hit.point.z - target_z).abs() < 1e-9);
    assert_eq!(pv_hit.triangle_index, v_hit.triangle_index);

    // 2. Oblique ray aimed directly at (UTM_E + 12.0, UTM_N + 4.0, 16.0)
    let aim = Vec3::new(UTM_E + 12.0, UTM_N + 4.0, 16.0);
    let origin = Vec3::new(UTM_E + 2.0, UTM_N - 6.0, 46.0);
    let dir = aim - origin;
    let expected_t = dir.length();
    let o_ray = Ray3D::new(origin, dir).unwrap();
    let o_hit = raycast_nearest(&tin, &bvh, o_ray).unwrap().unwrap();
    assert!((o_hit.t - expected_t).abs() < 1e-9);
    assert!(o_hit.point.distance_3d(aim) < 1e-9);
    assert!((o_hit.normal - expected_normal).length() < 1e-9);
    assert!((o_hit.slope_deg - expected_slope).abs() < 1e-9);

    // Verify barycentric reconstruction equals hit point.
    let [i0, i1, i2] = tin.triangles[o_hit.triangle_index as usize];
    let a = tin.vertex_vec3(i0).unwrap();
    let b = tin.vertex_vec3(i1).unwrap();
    let c = tin.vertex_vec3(i2).unwrap();
    let recon = a.scale(o_hit.barycentric[0])
        + b.scale(o_hit.barycentric[1])
        + c.scale(o_hit.barycentric[2]);
    assert!(recon.distance_3d(o_hit.point) < 1e-9);

    // 3. Miss ray outside mesh returns None.
    let miss_ray = Ray3D::new(
        Vec3::new(UTM_E + 100.0, UTM_N + 100.0, 50.0),
        Vec3::new(0.0, 0.0, -1.0),
    )
    .unwrap();
    assert!(raycast_nearest(&tin, &bvh, miss_ray).unwrap().is_none());
    assert!(raycast_all(&tin, &bvh, miss_ray).unwrap().is_empty());
    assert!(pick_vertical(&tin, &bvh, UTM_E + 100.0, UTM_N + 100.0)
        .unwrap()
        .is_none());
}

#[test]
fn raycast_overlapping_layers_and_multi_surface() {
    // Single mesh containing two stacked horizontal triangles at z = 20.0 and z = 10.0.
    let stacked = TinMesh {
        vertices: vec![
            [UTM_E, UTM_N, 10.0],
            [UTM_E + 10.0, UTM_N, 10.0],
            [UTM_E, UTM_N + 10.0, 10.0],
            [UTM_E, UTM_N, 20.0],
            [UTM_E + 10.0, UTM_N, 20.0],
            [UTM_E, UTM_N + 10.0, 20.0],
        ],
        triangles: vec![[0, 1, 2], [3, 4, 5]],
        aabb: Aabb3::new(
            Vec3::new(UTM_E, UTM_N, 10.0),
            Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 20.0),
        ),
        breakline_edges: Vec::new(),
    };
    let bvh = FlatBvh::build(&stacked);

    let ray = Ray3D::new(
        Vec3::new(UTM_E + 2.0, UTM_N + 2.0, 50.0),
        Vec3::new(0.0, 0.0, -1.0),
    )
    .unwrap();

    let nearest = raycast_nearest(&stacked, &bvh, ray).unwrap().unwrap();
    assert_eq!(nearest.triangle_index, 1); // upper layer z = 20.0
    assert!((nearest.t - 30.0).abs() < 1e-9);
    assert!((nearest.point.z - 20.0).abs() < 1e-9);

    let all = raycast_all(&stacked, &bvh, ray).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].triangle_index, 1);
    assert!((all[0].t - 30.0).abs() < 1e-9);
    assert_eq!(all[1].triangle_index, 0);
    assert!((all[1].t - 40.0).abs() < 1e-9);

    // Multi-surface picking across two separate TINs.
    let lower_tin = build_inclined_plane_tin(UTM_E, UTM_N);
    let lower_bvh = FlatBvh::build(&lower_tin);
    let upper_pts: Vec<Vec3> = lower_tin
        .vertices
        .iter()
        .map(|v| Vec3::new(v[0], v[1], v[2] + 5.0))
        .collect();
    let upper_tin = build_cdt(&upper_pts, &[], 1e-10).unwrap();
    let upper_bvh = FlatBvh::build(&upper_tin);

    let (surf_idx, hit) = raycast_nearest_multi(
        &[(&lower_tin, &lower_bvh), (&upper_tin, &upper_bvh)],
        Ray3D::new(
            Vec3::new(UTM_E + 5.0, UTM_N + 5.0, 100.0),
            Vec3::new(0.0, 0.0, -1.0),
        )
        .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(surf_idx, 1);
    assert!((hit.point.z - 17.5).abs() < 1e-9);
}

#[test]
fn raycast_invalid_direction_and_boundary_picking() {
    let tin = build_inclined_plane_tin(0.0, 0.0);
    let bvh = FlatBvh::build(&tin);

    // Zero direction error
    assert!(matches!(
        Ray3D::new(Vec3::ZERO, Vec3::ZERO),
        Err(GeomError::InvalidRayDirection(0.0, 0.0, 0.0))
    ));
    assert!(matches!(
        raycast_nearest(
            &tin,
            &bvh,
            Ray3D {
                origin: Vec3::ZERO,
                direction: Vec3::ZERO,
            }
        ),
        Err(GeomError::InvalidRayDirection(_, _, _))
    ));

    // NaN direction error
    assert!(matches!(
        Ray3D::new(Vec3::ZERO, Vec3::new(f64::NAN, 0.0, -1.0)),
        Err(GeomError::InvalidRayDirection(_, _, _))
    ));

    // Boundary picking with nested features & hole at UTM coordinates.
    let outer_poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E, UTM_N),
            Vec2::new(UTM_E + 100.0, UTM_N),
            Vec2::new(UTM_E + 100.0, UTM_N + 100.0),
            Vec2::new(UTM_E, UTM_N + 100.0),
        ],
        holes: vec![vec![
            Vec2::new(UTM_E + 70.0, UTM_N + 70.0),
            Vec2::new(UTM_E + 70.0, UTM_N + 90.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 90.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 70.0),
        ]],
    };
    let inner_poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 10.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 50.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 50.0, UTM_N + 50.0),
            Vec2::new(UTM_E + 10.0, UTM_N + 50.0),
        ],
        holes: vec![],
    };
    let features = vec![
        BoundaryFeature {
            id: 1,
            label: "OUTER".to_string(),
            source_layer: "BLK".to_string(),
            aabb: outer_poly.aabb().unwrap(),
            area_2d: outer_poly.area_2d(),
            polygon: outer_poly,
            exterior_z: Vec::new(),
            holes_z: Vec::new(),
        },
        BoundaryFeature {
            id: 2,
            label: "INNER".to_string(),
            source_layer: "BLK".to_string(),
            aabb: inner_poly.aabb().unwrap(),
            area_2d: inner_poly.area_2d(),
            polygon: inner_poly,
            exterior_z: Vec::new(),
            holes_z: Vec::new(),
        },
    ];

    // Inside both -> smallest area first (INNER = 2, OUTER = 1).
    assert_eq!(
        pick_boundary_2d(&features, Vec2::new(UTM_E + 25.0, UTM_N + 25.0)),
        vec![2, 1]
    );
    assert_eq!(
        pick_boundary_nearest_2d(&features, Vec2::new(UTM_E + 25.0, UTM_N + 25.0)),
        Some(2)
    );
    // Inside hole of OUTER -> empty.
    assert!(pick_boundary_2d(&features, Vec2::new(UTM_E + 80.0, UTM_N + 80.0)).is_empty());
    // Outside all -> empty.
    assert_eq!(
        pick_boundary_nearest_2d(&features, Vec2::new(UTM_E + 200.0, UTM_N + 200.0)),
        None
    );
}
