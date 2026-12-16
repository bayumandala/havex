#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_cdt, compute_multi_seam_sr, compute_overdig_underdig, compute_tin_volume,
    BoundaryPolygon, RawTriangleMesh, SeamInput, SeamWarningSeverity, TinMesh, Vec2, Vec3,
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

#[test]
fn layer1_multi_seam_cot_wedge_exact() {
    // 20m x 10m pit: topo=100, pit_base=80 => V_cut = 4000 BCM.
    // Linear coal wedge: floor=85, roof=85 + 0.1*x (thickness 0 -> 2m), CoT = 0.5m (crosses at x=5).
    // Coarse meshes ensure a centroid approximation would fail; only analytic CoT splitting passes.
    let topo = make_grid_surface(0.0, 0.0, 10.0, 5.0, 2, 2, |_, _| 100.0);
    let base = make_grid_surface(0.0, 0.0, 20.0, 10.0, 1, 1, |_, _| 80.0);
    let roof = make_grid_surface(0.0, 0.0, 20.0, 10.0, 1, 1, |x, _| 85.0 + 0.1 * x);
    let floor = make_grid_surface(0.0, 0.0, 20.0, 10.0, 1, 1, |_, _| 85.0);

    let seam = SeamInput {
        name: "WEDGE",
        roof: &roof,
        floor: &floor,
        sg: 1.3,
        recovery: 0.95,
        cot: 0.5,
    };

    let res = compute_multi_seam_sr(&topo, &base, &[seam], None).unwrap();
    assert_rel_close(res.total_excavation_bcm, 4000.0, "wedge total cut");
    assert_rel_close(res.total_coal_bcm, 187.5, "wedge coal bcm");
    assert_rel_close(res.waste_bcm, 3812.5, "wedge waste bcm");
    assert_rel_close(res.total_coal_ton, 187.5 * 1.3 * 0.95, "wedge coal tonnage");
    assert_rel_close(
        res.stripping_ratio.unwrap(),
        3812.5 / (187.5 * 1.3 * 0.95),
        "wedge SR",
    );

    let s = &res.seams[0];
    assert_rel_close(s.coal_area_m2, 150.0, "wedge coal area");
    assert_rel_close(s.below_cot_volume_bcm, 12.5, "wedge below CoT bcm");
    assert_rel_close(s.below_cot_area_m2, 50.0, "wedge below CoT area");
    assert_rel_close(s.seam_covered_area_m2, 200.0, "wedge seam covered");
    assert!(s.seam_uncovered_area_m2 < 1e-10);
    assert!(res.warnings.is_empty());
}

#[test]
fn layer1_multi_seam_clamping_topo_and_base_exact() {
    // [0, 10]^2, topo=10, base=0 => V_cut = 1000 BCM.
    // floor = x - 2 (below base on [0,2]), roof = x + 2 (above topo on [8,10]).
    // Exact clamped coal = 10 * (6 + 24 + 6) = 360 BCM, waste = 640 BCM.
    let topo = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 10.0);
    let base = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 0.0);
    let roof = make_grid_surface(0.0, 0.0, 10.0, 10.0, 1, 1, |x, _| x + 2.0);
    let floor = make_grid_surface(0.0, 0.0, 10.0, 10.0, 1, 1, |x, _| x - 2.0);

    let seam = SeamInput {
        name: "CLAMPED",
        roof: &roof,
        floor: &floor,
        sg: 1.25,
        recovery: 1.0,
        cot: 0.0,
    };

    let res = compute_multi_seam_sr(&topo, &base, &[seam], None).unwrap();
    assert_rel_close(res.total_excavation_bcm, 1000.0, "clamped cut");
    assert_rel_close(res.total_coal_bcm, 360.0, "clamped coal");
    assert_rel_close(res.waste_bcm, 640.0, "clamped waste");
    assert_rel_close(res.total_coal_ton, 450.0, "clamped tonnage");
    assert!(res.warnings.is_empty());
}

#[test]
fn layer1_multi_seam_inverted_and_vertical_overlap() {
    let topo = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 20.0);
    let base = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 0.0);

    // 1) Inverted seam: floor (12) > roof (8).
    let inv_roof = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 8.0);
    let inv_floor = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 12.0);
    let inv_res = compute_multi_seam_sr(
        &topo,
        &base,
        &[SeamInput {
            name: "INV_S",
            roof: &inv_roof,
            floor: &inv_floor,
            sg: 1.3,
            recovery: 1.0,
            cot: 0.0,
        }],
        None,
    )
    .unwrap();

    assert_eq!(inv_res.total_coal_bcm, 0.0);
    assert_rel_close(inv_res.waste_bcm, 2000.0, "inverted waste");
    assert!(inv_res.stripping_ratio.is_none());
    assert_rel_close(inv_res.seams[0].inverted_area_m2, 100.0, "inverted area");
    assert!(inv_res.warnings.iter().any(|w| {
        w.code == "INVERTED_SEAM"
            && w.severity == SeamWarningSeverity::Warning
            && (w.affected_area_m2 - 100.0).abs() < 1e-6
    }));

    // 2) Vertical overlap: Seam 1 = [10, 16] (600 BCM), Seam 2 = [6, 13] -> clamped to [6, 10] (400 BCM).
    let s1_roof = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 16.0);
    let s1_floor = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 10.0);
    let s2_roof = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 13.0);
    let s2_floor = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 6.0);

    let ov_res = compute_multi_seam_sr(
        &topo,
        &base,
        &[
            SeamInput {
                name: "S1",
                roof: &s1_roof,
                floor: &s1_floor,
                sg: 1.3,
                recovery: 1.0,
                cot: 0.0,
            },
            SeamInput {
                name: "S2",
                roof: &s2_roof,
                floor: &s2_floor,
                sg: 1.3,
                recovery: 1.0,
                cot: 0.0,
            },
        ],
        None,
    )
    .unwrap();

    assert_rel_close(ov_res.seams[0].coal_volume_bcm, 600.0, "S1 coal");
    assert_rel_close(ov_res.seams[1].coal_volume_bcm, 400.0, "S2 clamped coal");
    assert_rel_close(
        ov_res.seams[1].overlap_clamped_area_m2,
        100.0,
        "S2 overlap area",
    );
    assert_rel_close(ov_res.total_coal_bcm, 1000.0, "total coal no double-count");
    assert_rel_close(ov_res.waste_bcm, 1000.0, "overlap waste >= 0");
    assert!(ov_res.waste_bcm >= 0.0);
    assert!(ov_res.warnings.iter().any(|w| {
        w.code == "SEAM_VERTICAL_OVERLAP"
            && w.severity == SeamWarningSeverity::HardWarning
            && (w.affected_area_m2 - 100.0).abs() < 1e-6
    }));
}

#[test]
fn layer1_multi_seam_zero_coal_sr_is_none() {
    let topo = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 20.0);
    let base = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 10.0);
    // Seam completely above topo => clamped to zero thickness => T_coal == 0 => SR == None.
    let roof = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 35.0);
    let floor = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 30.0);

    let res = compute_multi_seam_sr(
        &topo,
        &base,
        &[SeamInput {
            name: "ABOVE_TOPO",
            roof: &roof,
            floor: &floor,
            sg: 1.3,
            recovery: 1.0,
            cot: 0.0,
        }],
        None,
    )
    .unwrap();

    assert_rel_close(res.total_excavation_bcm, 1000.0, "zero coal cut");
    assert_eq!(res.total_coal_bcm, 0.0);
    assert_eq!(res.total_coal_ton, 0.0);
    assert_rel_close(res.waste_bcm, 1000.0, "zero coal waste");
    assert!(res.stripping_ratio.is_none());
}

#[test]
fn layer1_overdig_underdig_tilted_plane_exact() {
    // dz(x, y) = Z_actual - Z_design = -1.0 + 0.2*x on [0, 10]^2, tau = 0.2m.
    // Overdig [0,4]: area=40, vol=24, excess=16.
    // On-Grade [4,6]: area=20, net=0.
    // Underdig [6,10]: area=40, vol=24, excess=16.
    let design = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 10.0);
    let actual = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |x, _| 9.0 + 0.2 * x);

    let res = compute_overdig_underdig(&actual, &design, 0.2, None).unwrap();
    assert_rel_close(res.overdig_area_m2, 40.0, "overdig area");
    assert_rel_close(res.overdig_volume_bcm, 24.0, "overdig vol");
    assert_rel_close(res.overdig_excess_beyond_tol_bcm, 16.0, "overdig excess");
    assert_rel_close(res.on_grade_area_m2, 20.0, "on-grade area");
    assert!(res.on_grade_net_volume_bcm.abs() < 1e-10);
    assert_rel_close(res.underdig_area_m2, 40.0, "underdig area");
    assert_rel_close(res.underdig_volume_bcm, 24.0, "underdig vol");
    assert_rel_close(res.underdig_excess_beyond_tol_bcm, 16.0, "underdig excess");
    assert_rel_close(res.covered_area_m2, 100.0, "overdig covered");
    assert!(res.uncovered_area_m2 < 1e-10);
    assert_rel_close(res.min_dz_m.unwrap(), -1.0, "min dz");
    assert_rel_close(res.max_dz_m.unwrap(), 1.0, "max dz");
    assert!(res.mean_dz_m.unwrap().abs() < 1e-10);
}

#[test]
fn layer1_multi_seam_global_and_per_seam_uncovered_area() {
    // Pit surfaces cover [0,10]^2 (100 m^2). Seam covers [0,6]x[0,10] (60 m^2).
    // Boundary covers [0,12]x[0,10] (120 m^2).
    // Global uncovered = 20 m^2; per-seam uncovered = 100 - 60 = 40 m^2.
    let topo = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 20.0);
    let base = make_grid_surface(0.0, 0.0, 5.0, 5.0, 2, 2, |_, _| 0.0);
    let roof = make_grid_surface(0.0, 0.0, 3.0, 5.0, 2, 2, |_, _| 12.0);
    let floor = make_grid_surface(0.0, 0.0, 3.0, 5.0, 2, 2, |_, _| 10.0);
    let bnd = make_rect_boundary(0.0, 0.0, 12.0, 10.0);

    let res = compute_multi_seam_sr(
        &topo,
        &base,
        &[SeamInput {
            name: "PARTIAL",
            roof: &roof,
            floor: &floor,
            sg: 1.3,
            recovery: 1.0,
            cot: 0.0,
        }],
        Some(&[bnd]),
    )
    .unwrap();

    assert_rel_close(res.boundary_area_m2.unwrap(), 120.0, "boundary area");
    assert_rel_close(res.global_covered_area_m2, 100.0, "global covered");
    assert_rel_close(res.cut_footprint_area_m2, 100.0, "cut footprint");
    assert_rel_close(res.global_uncovered_area_m2, 20.0, "global uncovered");
    assert_rel_close(res.seams[0].seam_covered_area_m2, 60.0, "seam covered");
    assert_rel_close(res.seams[0].seam_uncovered_area_m2, 40.0, "seam uncovered");
    assert_rel_close(res.seams[0].coal_volume_bcm, 120.0, "partial seam coal");
}
