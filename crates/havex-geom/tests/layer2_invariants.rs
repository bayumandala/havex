#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_cdt, compute_tin_volume, evaluate_grid_diff, BoundaryPolygon, GeomError, RawTriangleMesh,
    TinMesh, Vec2, Vec3,
};

const INVARIANT_REL_TOL: f64 = 1e-9;

fn assert_rel_invariant(actual: f64, expected: f64, label: &str) {
    let denom = expected.abs().max(1.0);
    let rel = (actual - expected).abs() / denom;
    assert!(
        rel < INVARIANT_REL_TOL,
        "{label}: actual={actual:.12}, expected={expected:.12}, rel_diff={rel:.3e} >= {INVARIANT_REL_TOL:.1e}"
    );
}

fn make_shifted_surface(
    shift: Vec3,
    nx: usize,
    ny: usize,
    step: f64,
    z_fn: impl Fn(f64, f64) -> f64,
) -> TinMesh {
    let mut pts = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        for ix in 0..=nx {
            let lx = ix as f64 * step;
            let ly = iy as f64 * step;
            pts.push(Vec3::new(
                shift.x + lx,
                shift.y + ly,
                shift.z + z_fn(lx, ly),
            ));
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
fn layer2_symmetry_a_b_equals_neg_b_a() {
    let a = make_shifted_surface(Vec3::ZERO, 5, 5, 4.0, |x, y| 20.0 + 0.4 * x - 0.15 * y);
    let b = make_shifted_surface(Vec3::ZERO, 4, 4, 5.0, |x, y| 25.0 - 0.25 * x + 0.3 * y);

    let v_ab = compute_tin_volume(&a, &b, None).unwrap();
    let v_ba = compute_tin_volume(&b, &a, None).unwrap();

    assert_rel_invariant(v_ab.net_volume_bcm, -v_ba.net_volume_bcm, "net symmetry");
    assert_rel_invariant(v_ab.cut_volume_bcm, v_ba.fill_volume_bcm, "cut/fill swap 1");
    assert_rel_invariant(v_ab.fill_volume_bcm, v_ba.cut_volume_bcm, "cut/fill swap 2");
    assert_rel_invariant(v_ab.covered_area_m2, v_ba.covered_area_m2, "covered area");
}

#[test]
fn layer2_utm_translation_invariance() {
    let utm_shift = Vec3::new(500_000.0, 9_000_000.0, 120.0);

    let top_local = make_shifted_surface(Vec3::ZERO, 5, 5, 4.0, |x, y| {
        30.0 + 0.5 * x - 0.2 * y + 0.01 * x * y
    });
    let bot_local = make_shifted_surface(Vec3::ZERO, 4, 4, 5.0, |x, y| 34.0 - 0.3 * x + 0.25 * y);
    let bnd_local = make_rect_boundary(2.0, 3.0, 18.0, 17.0);

    let top_utm = make_shifted_surface(utm_shift, 5, 5, 4.0, |x, y| {
        30.0 + 0.5 * x - 0.2 * y + 0.01 * x * y
    });
    let bot_utm = make_shifted_surface(utm_shift, 4, 4, 5.0, |x, y| 34.0 - 0.3 * x + 0.25 * y);
    let bnd_utm = make_rect_boundary(
        utm_shift.x + 2.0,
        utm_shift.y + 3.0,
        utm_shift.x + 18.0,
        utm_shift.y + 17.0,
    );

    let r_local = compute_tin_volume(&top_local, &bot_local, Some(&[bnd_local])).unwrap();
    let r_utm = compute_tin_volume(&top_utm, &bot_utm, Some(&[bnd_utm])).unwrap();

    assert_rel_invariant(r_utm.cut_volume_bcm, r_local.cut_volume_bcm, "UTM cut");
    assert_rel_invariant(r_utm.fill_volume_bcm, r_local.fill_volume_bcm, "UTM fill");
    assert_rel_invariant(r_utm.net_volume_bcm, r_local.net_volume_bcm, "UTM net");
    assert_rel_invariant(r_utm.covered_area_m2, r_local.covered_area_m2, "UTM area");
}

#[test]
fn layer2_subpolygon_additivity() {
    let top = make_shifted_surface(Vec3::new(500_000.0, 9_000_000.0, 0.0), 6, 6, 5.0, |x, y| {
        40.0 + 0.35 * x - 0.2 * y
    });
    let bot = make_shifted_surface(Vec3::new(500_000.0, 9_000_000.0, 0.0), 5, 5, 6.0, |x, y| {
        42.0 - 0.15 * x + 0.25 * y
    });

    let sx = 500_000.0;
    let sy = 9_000_000.0;
    let p1 = make_rect_boundary(sx + 2.0, sy + 2.0, sx + 14.0, sy + 26.0);
    let p2 = make_rect_boundary(sx + 14.0, sy + 2.0, sx + 28.0, sy + 26.0);
    let p_union = make_rect_boundary(sx + 2.0, sy + 2.0, sx + 28.0, sy + 26.0);

    let r1 = compute_tin_volume(&top, &bot, Some(std::slice::from_ref(&p1))).unwrap();
    let r2 = compute_tin_volume(&top, &bot, Some(std::slice::from_ref(&p2))).unwrap();
    let r_multi = compute_tin_volume(&top, &bot, Some(&[p1, p2])).unwrap();
    let r_union = compute_tin_volume(&top, &bot, Some(&[p_union])).unwrap();

    assert_rel_invariant(
        r1.cut_volume_bcm + r2.cut_volume_bcm,
        r_union.cut_volume_bcm,
        "additivity cut",
    );
    assert_rel_invariant(
        r1.fill_volume_bcm + r2.fill_volume_bcm,
        r_union.fill_volume_bcm,
        "additivity fill",
    );
    assert_rel_invariant(
        r1.net_volume_bcm + r2.net_volume_bcm,
        r_union.net_volume_bcm,
        "additivity net",
    );
    assert_rel_invariant(
        r_multi.net_volume_bcm,
        r_union.net_volume_bcm,
        "multi-boundary vs union net",
    );
}

#[test]
fn layer2_sliver_stability_and_rayon_bit_exact_determinism() {
    // Construct two meshes whose triangles graze along a near-coincident sliver (< 1e-10 m^2)
    // plus a larger grid to exercise multi-threaded rayon reduction.
    let mut raw_top = RawTriangleMesh::new();
    raw_top.push_triangle(
        Vec3::new(0.0, 0.0, 15.0),
        Vec3::new(10.0, 0.0, 15.0),
        Vec3::new(0.0, 10.0, 15.0),
        "TOP",
    );
    raw_top.push_triangle(
        Vec3::new(10.0, 0.0, 15.0),
        Vec3::new(10.0, 10.0, 15.0),
        Vec3::new(0.0, 10.0, 15.0),
        "TOP",
    );
    let top_sliver = TinMesh::from_raw_mesh(&raw_top, 0.0, 1e-10).unwrap();

    let mut raw_bot = RawTriangleMesh::new();
    // Grazes y = 10.0 by 1e-12 m => overlap area = 0.5 * 10 * 1e-12 = 5e-12 < 1e-10 m^2 (sliver).
    raw_bot.push_triangle(
        Vec3::new(0.0, 10.0 - 1e-12, 10.0),
        Vec3::new(10.0, 10.0 - 1e-12, 10.0),
        Vec3::new(5.0, 20.0, 10.0),
        "BOT",
    );
    let bot_sliver = TinMesh::from_raw_mesh(&raw_bot, 0.0, 1e-10).unwrap();
    let sliver_res = compute_tin_volume(&top_sliver, &bot_sliver, None).unwrap();
    assert_eq!(sliver_res.cut_volume_bcm, 0.0);
    assert_eq!(sliver_res.fill_volume_bcm, 0.0);
    assert_eq!(sliver_res.covered_area_m2, 0.0);
    assert!(!sliver_res.net_volume_bcm.is_nan());

    // Multi-triangle rayon determinism: bit-exact identical across repeated runs.
    let top = make_shifted_surface(
        Vec3::new(500_000.0, 9_000_000.0, 0.0),
        16,
        16,
        2.5,
        |x, y| 25.0 + 0.3 * x - 0.18 * y + 0.02 * (x - y),
    );
    let bot = make_shifted_surface(
        Vec3::new(500_000.0, 9_000_000.0, 0.0),
        15,
        15,
        2.6,
        |x, y| 24.0 - 0.1 * x + 0.22 * y,
    );

    let baseline = compute_tin_volume(&top, &bot, None).unwrap();
    for _ in 0..8 {
        let again = compute_tin_volume(&top, &bot, None).unwrap();
        assert_eq!(
            again.cut_volume_bcm.to_bits(),
            baseline.cut_volume_bcm.to_bits()
        );
        assert_eq!(
            again.fill_volume_bcm.to_bits(),
            baseline.fill_volume_bcm.to_bits()
        );
        assert_eq!(
            again.net_volume_bcm.to_bits(),
            baseline.net_volume_bcm.to_bits()
        );
        assert_eq!(
            again.covered_area_m2.to_bits(),
            baseline.covered_area_m2.to_bits()
        );
    }
}

#[test]
fn layer2_grid_diff_convergence_and_validation() {
    let top = make_shifted_surface(Vec3::ZERO, 5, 5, 2.0, |x, _| x);
    let bot = make_shifted_surface(Vec3::ZERO, 4, 4, 2.5, |x, _| 10.0 - x);

    // Invalid cell_size rejected cleanly.
    assert!(matches!(
        evaluate_grid_diff(&top, &bot, 0.0, None),
        Err(GeomError::InvalidGridCellSize(_))
    ));
    assert!(matches!(
        evaluate_grid_diff(&top, &bot, -1.0, None),
        Err(GeomError::InvalidGridCellSize(_))
    ));
    assert!(matches!(
        evaluate_grid_diff(&top, &bot, f64::NAN, None),
        Err(GeomError::InvalidGridCellSize(_))
    ));

    let exact = compute_tin_volume(&top, &bot, None).unwrap();
    let coarse = evaluate_grid_diff(&top, &bot, 2.0, None).unwrap();
    let fine = evaluate_grid_diff(&top, &bot, 0.25, None).unwrap();

    let err_coarse = (coarse.cut_volume_bcm - exact.cut_volume_bcm).abs();
    let err_fine = (fine.cut_volume_bcm - exact.cut_volume_bcm).abs();
    assert!(
        err_fine <= err_coarse + 1e-9,
        "expected grid refinement to converge: coarse_err={err_coarse}, fine_err={err_fine}"
    );
    assert!(
        err_fine / exact.cut_volume_bcm < 0.01,
        "fine grid cut deviation >= 1%: fine={}, exact={}",
        fine.cut_volume_bcm,
        exact.cut_volume_bcm
    );
    assert_eq!(fine.dz_samples.len(), fine.nx * fine.ny);
}
