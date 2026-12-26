#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_bounding_polygon_at_point, exclude_polygon_2d, intersect_polygons_2d, merge_polygons_2d,
    merge_polygons_all_2d, split_polygon_by_element, BoundaryPolygon, LocalFrame, PolygonOpOptions,
    Polyline3D, Vec3,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_000_000.0;
const AREA_TOL: f64 = 1e-6;
const Z_TOL: f64 = 1e-6;

fn make_rect(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    z_fn: impl Fn(f64, f64) -> f64,
    layer: &str,
) -> Polyline3D {
    let pts = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    Polyline3D {
        vertices: pts
            .into_iter()
            .map(|(x, y)| Vec3::new(x, y, z_fn(x, y)))
            .collect(),
        closed: true,
        layer: layer.to_string(),
        string_id: Some("POLY_1".to_string()),
    }
}

fn make_open_line(pts: &[(f64, f64, f64)]) -> Polyline3D {
    Polyline3D {
        vertices: pts.iter().map(|&(x, y, z)| Vec3::new(x, y, z)).collect(),
        closed: false,
        layer: "LINES".to_string(),
        string_id: None,
    }
}

fn poly_area_2d(poly: &Polyline3D) -> f64 {
    let bnd = BoundaryPolygon {
        exterior: poly.vertices.iter().map(|v| v.xy()).collect(),
        holes: Vec::new(),
    };
    bnd.area_2d()
}

fn total_area_2d(polys: &[Polyline3D]) -> f64 {
    polys.iter().map(poly_area_2d).sum()
}

fn shift_utm(poly: &Polyline3D) -> Polyline3D {
    let mut out = poly.clone();
    for v in &mut out.vertices {
        v.x += UTM_E;
        v.y += UTM_N;
    }
    out
}

#[test]
fn split_square_vertical_and_diagonal_and_utm() {
    // 10x10 square sloped z = 100 + 0.5 * x
    let sq = make_rect(0.0, 0.0, 10.0, 10.0, |x, _| 100.0 + 0.5 * x, "PIT");
    let vertical_line = make_open_line(&[(4.0, -5.0, 0.0), (4.0, 15.0, 0.0)]);

    let parts = split_polygon_by_element(&sq, &vertical_line, PolygonOpOptions::default()).unwrap();
    assert_eq!(parts.len(), 2);
    let mut areas: Vec<f64> = parts.iter().map(poly_area_2d).collect();
    areas.sort_by(f64::total_cmp);
    assert!((areas[0] - 40.0).abs() < AREA_TOL, "got {}", areas[0]);
    assert!((areas[1] - 60.0).abs() < AREA_TOL, "got {}", areas[1]);
    assert!((total_area_2d(&parts) - 100.0).abs() < AREA_TOL);
    for p in &parts {
        assert!(p.closed);
        assert_eq!(p.layer, "PIT");
        assert_eq!(p.string_id.as_deref(), Some("POLY_1"));
        for &v in &p.vertices {
            let expected_z = 100.0 + 0.5 * v.x;
            assert!(
                (v.z - expected_z).abs() < Z_TOL,
                "z mismatch: {} vs {}",
                v.z,
                expected_z
            );
        }
    }

    // Diagonal split into two equal 50 m^2 triangles, with preserve_3d_z = false
    let diag = make_open_line(&[(-1.0, -1.0, 0.0), (11.0, 11.0, 0.0)]);
    let diag_parts = split_polygon_by_element(
        &sq,
        &diag,
        PolygonOpOptions {
            preserve_3d_z: false,
        },
    )
    .unwrap();
    assert_eq!(diag_parts.len(), 2);
    for p in &diag_parts {
        assert!((poly_area_2d(p) - 50.0).abs() < AREA_TOL);
        for &v in &p.vertices {
            // Mean Z of sq vertices (x=0,10,10,0 => z=100,105,105,100 => mean=102.5)
            assert!(
                (v.z - 102.5).abs() < Z_TOL,
                "expected flat 102.5, got {}",
                v.z
            );
        }
    }

    // UTM translation invariance
    let sq_utm = shift_utm(&sq);
    let vline_utm = shift_utm(&vertical_line);
    let utm_parts =
        split_polygon_by_element(&sq_utm, &vline_utm, PolygonOpOptions::default()).unwrap();
    assert_eq!(utm_parts.len(), 2);
    let mut utm_areas: Vec<f64> = utm_parts.iter().map(poly_area_2d).collect();
    utm_areas.sort_by(f64::total_cmp);
    assert!((utm_areas[0] - 40.0).abs() < AREA_TOL);
    assert!((utm_areas[1] - 60.0).abs() < AREA_TOL);
}

#[test]
fn split_concave_l_shape_and_non_intersecting_err() {
    // Concave L-shape: 10x10 minus top-right 5x5 => area = 75 m^2
    let l_shape = Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 0.0, 10.0),
            Vec3::new(10.0, 0.0, 10.0),
            Vec3::new(10.0, 5.0, 10.0),
            Vec3::new(5.0, 5.0, 10.0),
            Vec3::new(5.0, 10.0, 10.0),
            Vec3::new(0.0, 10.0, 10.0),
        ],
        closed: true,
        layer: "L".to_string(),
        string_id: None,
    };
    // Horizontal line at y = 2.5 splits L-shape into bottom 10x2.5 (25) and top (50)
    let horiz = make_open_line(&[(-2.0, 2.5, 0.0), (12.0, 2.5, 0.0)]);
    let parts = split_polygon_by_element(&l_shape, &horiz, PolygonOpOptions::default()).unwrap();
    assert_eq!(parts.len(), 2);
    let mut areas: Vec<f64> = parts.iter().map(poly_area_2d).collect();
    areas.sort_by(f64::total_cmp);
    assert!((areas[0] - 25.0).abs() < AREA_TOL);
    assert!((areas[1] - 50.0).abs() < AREA_TOL);

    // Non-intersecting splitter returns Err
    let far_line = make_open_line(&[(20.0, 0.0, 0.0), (20.0, 10.0, 0.0)]);
    assert!(split_polygon_by_element(&l_shape, &far_line, PolygonOpOptions::default()).is_err());
}

#[test]
fn build_bounding_polygon_overhangs_spur_and_utm() {
    // 4 intersecting lines forming a 10x6 rectangle [0..10] x [0..6] with overhanging tails
    // plus an internal dangling spur attached to bottom edge (5,0) -> (5,3).
    let elements = vec![
        make_open_line(&[(-5.0, 0.0, 50.0), (15.0, 0.0, 50.0)]),
        make_open_line(&[(-5.0, 6.0, 50.0), (15.0, 6.0, 50.0)]),
        make_open_line(&[(0.0, -4.0, 50.0), (0.0, 10.0, 50.0)]),
        make_open_line(&[(10.0, -4.0, 50.0), (10.0, 10.0, 50.0)]),
        make_open_line(&[(5.0, 0.0, 50.0), (5.0, 3.0, 50.0)]), // internal dangling spur
    ];

    let seed_inside = Vec3::new(2.5, 3.0, 12.0);
    let bnd = build_bounding_polygon_at_point(seed_inside, &elements, PolygonOpOptions::default())
        .unwrap();
    assert!(bnd.closed);
    assert!(
        (poly_area_2d(&bnd) - 60.0).abs() < AREA_TOL,
        "got {}",
        poly_area_2d(&bnd)
    );
    for &v in &bnd.vertices {
        assert!((v.z - 50.0).abs() < Z_TOL);
    }

    // Flatten to seed_point.z when preserve_3d_z = false
    let bnd_flat = build_bounding_polygon_at_point(
        seed_inside,
        &elements,
        PolygonOpOptions {
            preserve_3d_z: false,
        },
    )
    .unwrap();
    for &v in &bnd_flat.vertices {
        assert!((v.z - 12.0).abs() < Z_TOL);
    }

    // Clicking outside returns Err
    let seed_outside = Vec3::new(12.0, 3.0, 0.0);
    assert!(
        build_bounding_polygon_at_point(seed_outside, &elements, PolygonOpOptions::default())
            .is_err()
    );

    // UTM coordinates (+500_000 E, +9_000_000 N)
    let utm_elements: Vec<Polyline3D> = elements.iter().map(shift_utm).collect();
    let utm_seed = Vec3::new(UTM_E + 2.5, UTM_N + 3.0, 12.0);
    let utm_bnd =
        build_bounding_polygon_at_point(utm_seed, &utm_elements, PolygonOpOptions::default())
            .unwrap();
    assert!((poly_area_2d(&utm_bnd) - 60.0).abs() < AREA_TOL);
}

#[test]
fn intersect_polygons_overlapping_disjoint_and_flatten() {
    let a = make_rect(0.0, 0.0, 10.0, 10.0, |x, _| 20.0 + x, "A");
    let b = make_rect(5.0, 5.0, 15.0, 15.0, |_, _| 99.0, "B");

    // Overlap is [5..10] x [5..10] => 25 m^2
    let inter = intersect_polygons_2d(&a, &b, PolygonOpOptions::default()).unwrap();
    assert_eq!(inter.len(), 1);
    assert!((poly_area_2d(&inter[0]) - 25.0).abs() < AREA_TOL);

    // preserve_3d_z = false flattens to mean Z of a (25.0)
    let inter_flat = intersect_polygons_2d(
        &a,
        &b,
        PolygonOpOptions {
            preserve_3d_z: false,
        },
    )
    .unwrap();
    assert_eq!(inter_flat.len(), 1);
    for &v in &inter_flat[0].vertices {
        assert!((v.z - 25.0).abs() < Z_TOL, "expected 25.0, got {}", v.z);
    }

    // Disjoint returns empty Vec
    let c = make_rect(20.0, 20.0, 30.0, 30.0, |_, _| 10.0, "C");
    let empty = intersect_polygons_2d(&a, &c, PolygonOpOptions::default()).unwrap();
    assert!(empty.is_empty());
}

#[test]
fn exclude_polygon_l_shape_interior_hole_and_z() {
    // Target 10x10 sloped z = 50 + 2*x + y
    let target = make_rect(0.0, 0.0, 10.0, 10.0, |x, y| 50.0 + 2.0 * x + y, "TGT");
    let corner_excl = make_rect(5.0, 5.0, 15.0, 15.0, |_, _| 0.0, "EX");

    // L-shape area = 100 - 25 = 75 m^2
    let l_res = exclude_polygon_2d(&target, &corner_excl, PolygonOpOptions::default()).unwrap();
    assert!(!l_res.is_empty());
    assert!((total_area_2d(&l_res) - 75.0).abs() < AREA_TOL);
    for p in &l_res {
        for &v in &p.vertices {
            let expected_z = 50.0 + 2.0 * v.x + v.y;
            assert!((v.z - expected_z).abs() < Z_TOL);
        }
    }

    // Interior hole: 10x10 minus [3..7]x[3..7] (area 16) => net 84 m^2
    let hole_excl = make_rect(3.0, 3.0, 7.0, 7.0, |_, _| 0.0, "HOLE");
    let hole_res = exclude_polygon_2d(&target, &hole_excl, PolygonOpOptions::default()).unwrap();
    assert!(hole_res.len() >= 2);
    assert!((total_area_2d(&hole_res) - 84.0).abs() < AREA_TOL);
}

#[test]
fn merge_polygons_overlap_touching_disjoint_and_plane_mode() {
    // poly_a: [0..10]x[0..10] on tilted plane z = 10 + 1.0 * x
    let a = make_rect(0.0, 0.0, 10.0, 10.0, |x, _| 10.0 + x, "A");
    // poly_b: [5..15]x[0..10] at flat z = 200
    let b = make_rect(5.0, 0.0, 15.0, 10.0, |_, _| 200.0, "B");

    // Overlap union = [0..15]x[0..10] => 150 m^2, use_first_plane = true
    let merged_plane = merge_polygons_2d(&a, &b, true, PolygonOpOptions::default()).unwrap();
    assert_eq!(merged_plane.len(), 1);
    assert!((poly_area_2d(&merged_plane[0]) - 150.0).abs() < AREA_TOL);
    for &v in &merged_plane[0].vertices {
        // Should lie on poly_a's plane z = 10 + x (so at x=15, z=25)
        let expected_z = 10.0 + v.x;
        assert!(
            (v.z - expected_z).abs() < Z_TOL,
            "use_first_plane=true: at x={}, expected z={}, got {}",
            v.x,
            expected_z,
            v.z
        );
    }

    // use_first_plane = false: vertices outside poly_a get poly_b's Z (200)
    let merged_dual = merge_polygons_2d(&a, &b, false, PolygonOpOptions::default()).unwrap();
    assert_eq!(merged_dual.len(), 1);
    assert!((poly_area_2d(&merged_dual[0]) - 150.0).abs() < AREA_TOL);
    let has_z_200 = merged_dual[0]
        .vertices
        .iter()
        .any(|v| v.x > 14.0 && (v.z - 200.0).abs() < Z_TOL);
    assert!(has_z_200, "expected poly_b vertex at x=15 to retain z=200");

    // Touching along shared edge x = 10 -> merges into 1 rectangle of area 200 m^2
    let touch = make_rect(10.0, 0.0, 20.0, 10.0, |_, _| 30.0, "T");
    let merged_touch = merge_polygons_2d(&a, &touch, false, PolygonOpOptions::default()).unwrap();
    assert_eq!(merged_touch.len(), 1);
    assert!((poly_area_2d(&merged_touch[0]) - 200.0).abs() < AREA_TOL);

    // Disjoint returns Err
    let far = make_rect(50.0, 50.0, 60.0, 60.0, |_, _| 0.0, "FAR");
    assert!(merge_polygons_2d(&a, &far, true, PolygonOpOptions::default()).is_err());
}

#[test]
fn merge_polygons_all_two_clusters_and_utm() {
    // Cluster 1 (3 overlapping squares):
    // [0..10]x[0..10] U [5..15]x[0..10] U [10..20]x[0..10] => [0..20]x[0..10] = 200 m^2
    // Cluster 2 (2 overlapping squares):
    // [100..110]x[0..10] U [105..115]x[0..10] => [100..115]x[0..10] = 150 m^2
    let polys = vec![
        make_rect(0.0, 0.0, 10.0, 10.0, |_, _| 10.0, "C1"),
        make_rect(100.0, 0.0, 110.0, 10.0, |_, _| 20.0, "C2"),
        make_rect(5.0, 0.0, 15.0, 10.0, |_, _| 10.0, "C1"),
        make_rect(105.0, 0.0, 115.0, 10.0, |_, _| 20.0, "C2"),
        make_rect(10.0, 0.0, 20.0, 10.0, |_, _| 10.0, "C1"),
    ];

    let merged = merge_polygons_all_2d(&polys, PolygonOpOptions::default()).unwrap();
    assert_eq!(merged.len(), 2);
    assert!((poly_area_2d(&merged[0]) - 200.0).abs() < AREA_TOL);
    assert!((poly_area_2d(&merged[1]) - 150.0).abs() < AREA_TOL);

    // UTM coordinates (+500_000 E, +9_000_000 N)
    let utm_polys: Vec<Polyline3D> = polys.iter().map(shift_utm).collect();
    let utm_merged = merge_polygons_all_2d(&utm_polys, PolygonOpOptions::default()).unwrap();
    assert_eq!(utm_merged.len(), 2);
    assert!((poly_area_2d(&utm_merged[0]) - 200.0).abs() < AREA_TOL);
    assert!((poly_area_2d(&utm_merged[1]) - 150.0).abs() < AREA_TOL);

    // Sanity check LocalFrame precision on UTM outputs
    let frame = LocalFrame::from_points(&utm_merged[0].vertices).unwrap();
    assert!(frame.origin.x > UTM_E);
    assert!(frame.origin.y > UTM_N);
}
