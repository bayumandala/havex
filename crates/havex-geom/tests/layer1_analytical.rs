#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_cdt, compute_tin_volume, BoundaryPolygon, RawTriangleMesh, TinMesh, Vec2, Vec3,
};

const REL_ERR_LIMIT: f64 = 1e-8; // < 1e-6 %

fn assert_rel_close(actual: f64, expected: f64, label: &str) {
    assert!(
        actual.is_finite(),
        "{label}: actual is not finite ({actual})"
    );
    let denom = expected.abs().max(1.0);
    let rel = (actual - expected).abs() / denom;
    assert!(
        rel < REL_ERR_LIMIT,
        "{label}: actual={actual:.12}, expected={expected:.12}, rel_err={rel:.3e} >= {REL_ERR_LIMIT:.1e}"
    );
}

fn make_grid_surface(
    x0: f64,
    y0: f64,
    dx: f64,
    dy: f64,
    nx: usize,
    ny: usize,
    z_fn: impl Fn(f64, f64) -> f64,
) -> TinMesh {
    let mut pts = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        for ix in 0..=nx {
            let x = x0 + ix as f64 * dx;
            let y = y0 + iy as f64 * dy;
            pts.push(Vec3::new(x, y, z_fn(x, y)));
        }
    }
    build_cdt(&pts, &[], 1e-10).unwrap()
}

fn make_rect_boundary(x0: f64, y0: f64, x1: f64, y1: f64) -> BoundaryPolygon {
    BoundaryPolygon {
        exterior: vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ],
        holes: Vec::new(),
    }
}

#[test]
fn layer1_rectangular_prism_exact() {
    // L = 25 m, W = 12 m, H = 7.5 m => V = 2250.0 BCM
    let top = make_grid_surface(0.0, 0.0, 5.0, 4.0, 5, 3, |_, _| 17.5);
    let bottom = make_grid_surface(0.0, 0.0, 12.5, 6.0, 2, 2, |_, _| 10.0);

    let res = compute_tin_volume(&top, &bottom, None).unwrap();
    assert_rel_close(res.cut_volume_bcm, 2250.0, "prism cut");
    assert_eq!(res.fill_volume_bcm, 0.0);
    assert_rel_close(res.net_volume_bcm, 2250.0, "prism net");
    assert_rel_close(res.cut_area_m2, 300.0, "prism cut area");
    assert_rel_close(res.covered_area_m2, 300.0, "prism covered area");
    assert!(res.uncovered_area_m2 < 1e-10);
}

#[test]
fn layer1_frustum_truncated_pyramid_exact() {
    // Square frustum: base [0,10]^2 at Z=0 (A1 = 100), plateau [2,8]^2 at Z=6 (A2 = 36), h = 6.
    // Exact V = (h / 3) * (A1 + A2 + sqrt(A1 * A2)) = 2 * (100 + 36 + 60) = 392.0 BCM.
    let h = 6.0;
    let a1 = 100.0_f64;
    let a2 = 36.0_f64;
    let expected_vol = (h / 3.0) * (a1 + a2 + (a1 * a2).sqrt());

    let mut raw_top = RawTriangleMesh::new();
    let o0 = Vec3::new(0.0, 0.0, 0.0);
    let o1 = Vec3::new(10.0, 0.0, 0.0);
    let o2 = Vec3::new(10.0, 10.0, 0.0);
    let o3 = Vec3::new(0.0, 10.0, 0.0);

    let t0 = Vec3::new(2.0, 2.0, h);
    let t1 = Vec3::new(8.0, 2.0, h);
    let t2 = Vec3::new(8.0, 8.0, h);
    let t3 = Vec3::new(2.0, 8.0, h);

    // Top plateau (2 triangles)
    raw_top.push_triangle(t0, t1, t2, "FRUSTUM");
    raw_top.push_triangle(t0, t2, t3, "FRUSTUM");
    // 4 planar trapezoidal side slopes (2 triangles each)
    raw_top.push_triangle(o0, o1, t1, "FRUSTUM");
    raw_top.push_triangle(o0, t1, t0, "FRUSTUM");
    raw_top.push_triangle(o1, o2, t2, "FRUSTUM");
    raw_top.push_triangle(o1, t2, t1, "FRUSTUM");
    raw_top.push_triangle(o2, o3, t3, "FRUSTUM");
    raw_top.push_triangle(o2, t3, t2, "FRUSTUM");
    raw_top.push_triangle(o3, o0, t0, "FRUSTUM");
    raw_top.push_triangle(o3, t0, t3, "FRUSTUM");

    let top = TinMesh::from_raw_mesh(&raw_top, 1e-6, 1e-10).unwrap();
    // Bottom uses an independent finer grid so triangles cross arbitrarily.
    let bottom = make_grid_surface(0.0, 0.0, 2.5, 2.5, 4, 4, |_, _| 0.0);

    let res = compute_tin_volume(&top, &bottom, None).unwrap();
    assert_rel_close(res.cut_volume_bcm, expected_vol, "frustum cut");
    assert_eq!(res.fill_volume_bcm, 0.0);
    assert_rel_close(res.net_volume_bcm, expected_vol, "frustum net");
    assert_rel_close(res.covered_area_m2, 100.0, "frustum covered area");
}

#[test]
fn layer1_intersecting_tilted_planes_daylight_line_exact() {
    // Z1 = x, Z2 = 10 - x on [0, 10]^2 => dz = 2x - 10, zero-cut line at x = 5.
    // Cut = integral_{x=5..10} integral_{y=0..10} (2x - 10) dy dx = 10 * [x^2 - 10x]_5^10 = 250.0
    // Fill = 250.0, Net = 0.0.
    let top = make_grid_surface(0.0, 0.0, 2.0, 2.0, 5, 5, |x, _| x);
    let bottom = make_grid_surface(0.0, 0.0, 2.5, 2.5, 4, 4, |x, _| 10.0 - x);

    let res = compute_tin_volume(&top, &bottom, None).unwrap();
    assert_rel_close(res.cut_volume_bcm, 250.0, "daylight cut");
    assert_rel_close(res.fill_volume_bcm, 250.0, "daylight fill");
    assert!(
        res.net_volume_bcm.abs() < 1e-10,
        "daylight net expected 0.0, got {}",
        res.net_volume_bcm
    );
    assert_rel_close(res.cut_area_m2, 50.0, "daylight cut area");
    assert_rel_close(res.fill_area_m2, 50.0, "daylight fill area");
    assert_rel_close(res.covered_area_m2, 100.0, "daylight covered area");
}

#[test]
fn layer1_coplanar_surfaces_exact_zero_no_nan() {
    let top = make_grid_surface(0.0, 0.0, 2.0, 2.0, 5, 5, |x, y| 50.0 + 0.3 * x - 0.2 * y);
    let bottom = make_grid_surface(0.0, 0.0, 2.5, 2.5, 4, 4, |x, y| 50.0 + 0.3 * x - 0.2 * y);

    let res = compute_tin_volume(&top, &bottom, None).unwrap();
    assert_eq!(res.cut_volume_bcm, 0.0);
    assert_eq!(res.fill_volume_bcm, 0.0);
    assert_eq!(res.net_volume_bcm, 0.0);
    assert!(!res.cut_volume_bcm.is_nan());
    assert!(!res.fill_volume_bcm.is_nan());
    assert_eq!(res.cut_area_m2, 0.0);
    assert_eq!(res.fill_area_m2, 0.0);
    assert_rel_close(res.coplanar_area_m2, 100.0, "coplanar area");
    assert_rel_close(res.covered_area_m2, 100.0, "coplanar covered area");
    assert!((res.coplanar_area_m2 - res.covered_area_m2).abs() < 1e-12);
}

#[test]
fn layer1_uncovered_area_oversized_concave_hole_and_disjoint() {
    // Surfaces cover [0, 10] x [0, 10] with constant height dz = 4.0.
    let top = make_grid_surface(0.0, 0.0, 2.5, 2.5, 4, 4, |_, _| 14.0);
    let bottom = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 10.0);

    // 1) Concave L-shaped polygon extending past x=10 and y=10:
    // Exterior: [0,14]x[0,14] minus upper-right notch [6,14]x[6,14].
    // Total boundary area = 14*14 - 8*8 = 196 - 64 = 132 m^2.
    // Intersection with [0,10]x[0,10]: [0,10]x[0,10] minus [6,10]x[6,10] = 100 - 16 = 84 m^2.
    // Uncovered area = 132 - 84 = 48 m^2. Volume = 84 * 4 = 336 BCM.
    let l_poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(14.0, 0.0),
            Vec2::new(14.0, 6.0),
            Vec2::new(6.0, 6.0),
            Vec2::new(6.0, 14.0),
            Vec2::new(0.0, 14.0),
        ],
        holes: Vec::new(),
    };
    let res_l = compute_tin_volume(&top, &bottom, Some(&[l_poly])).unwrap();
    assert_rel_close(res_l.boundary_area_m2.unwrap(), 132.0, "L boundary area");
    assert_rel_close(res_l.covered_area_m2, 84.0, "L covered area");
    assert_rel_close(res_l.uncovered_area_m2, 48.0, "L uncovered area");
    assert_rel_close(res_l.cut_volume_bcm, 336.0, "L volume");

    // 2) Oversized rectangle [0,12]x[0,10] (120 m^2) with hole [2,4]x[2,4] (4 m^2).
    // Net boundary area = 116 m^2.
    // Covered area inside [0,10]x[0,10] minus hole = 100 - 4 = 96 m^2.
    // Uncovered area = 20 m^2. Volume = 96 * 4 = 384 BCM.
    let poly_with_hole = BoundaryPolygon {
        exterior: vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(12.0, 0.0),
            Vec2::new(12.0, 10.0),
            Vec2::new(0.0, 10.0),
        ],
        holes: vec![vec![
            Vec2::new(2.0, 2.0),
            Vec2::new(2.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 2.0),
        ]],
    };
    let res_h = compute_tin_volume(&top, &bottom, Some(&[poly_with_hole])).unwrap();
    assert_rel_close(res_h.boundary_area_m2.unwrap(), 116.0, "hole boundary area");
    assert_rel_close(res_h.covered_area_m2, 96.0, "hole covered area");
    assert_rel_close(res_h.uncovered_area_m2, 20.0, "hole uncovered area");
    assert_rel_close(res_h.cut_volume_bcm, 384.0, "hole volume");

    // 3) Disjoint boundary far outside surfaces => 0.0 volume, uncovered == boundary_area (NOT error).
    let disjoint = make_rect_boundary(50.0, 50.0, 60.0, 65.0);
    let res_d = compute_tin_volume(&top, &bottom, Some(&[disjoint])).unwrap();
    assert_eq!(res_d.cut_volume_bcm, 0.0);
    assert_eq!(res_d.fill_volume_bcm, 0.0);
    assert_eq!(res_d.covered_area_m2, 0.0);
    assert_rel_close(res_d.boundary_area_m2.unwrap(), 150.0, "disjoint boundary");
    assert_rel_close(res_d.uncovered_area_m2, 150.0, "disjoint uncovered");
}
