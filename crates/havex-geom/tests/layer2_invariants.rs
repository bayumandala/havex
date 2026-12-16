#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_cdt, compute_multi_seam_sr, compute_overdig_underdig, compute_tin_volume,
    evaluate_grid_diff, BoundaryPolygon, GeomError, RawTriangleMesh, SeamInput, TinMesh, Vec2,
    Vec3,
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

#[test]
fn layer2_multi_seam_and_overdig_utm_invariance() {
    let shift = Vec3::new(500_000.0, 9_000_000.0, 150.0);

    let build_scene = |origin: Vec3| {
        let topo = make_shifted_surface(origin, 5, 5, 4.0, |x, y| 35.0 + 0.2 * x - 0.1 * y);
        let base = make_shifted_surface(origin, 4, 4, 5.0, |x, y| 12.0 + 0.1 * x + 0.05 * y);
        let r1 = make_shifted_surface(origin, 4, 4, 5.0, |x, _| 25.0 + 0.12 * x);
        let f1 = make_shifted_surface(origin, 4, 4, 5.0, |x, _| 23.0 + 0.05 * x);
        let actual = make_shifted_surface(origin, 5, 5, 4.0, |x, y| 11.2 + 0.18 * x + 0.04 * y);
        let bnd = make_rect_boundary(
            origin.x + 2.0,
            origin.y + 2.0,
            origin.x + 18.0,
            origin.y + 18.0,
        );
        (topo, base, r1, f1, actual, bnd)
    };

    let (t_l, b_l, r_l, f_l, a_l, bnd_l) = build_scene(Vec3::ZERO);
    let (t_u, b_u, r_u, f_u, a_u, bnd_u) = build_scene(shift);

    let sr_local = compute_multi_seam_sr(
        &t_l,
        &b_l,
        &[SeamInput {
            name: "S1",
            roof: &r_l,
            floor: &f_l,
            sg: 1.32,
            recovery: 0.95,
            cot: 0.4,
        }],
        Some(std::slice::from_ref(&bnd_l)),
    )
    .unwrap();
    let sr_utm = compute_multi_seam_sr(
        &t_u,
        &b_u,
        &[SeamInput {
            name: "S1",
            roof: &r_u,
            floor: &f_u,
            sg: 1.32,
            recovery: 0.95,
            cot: 0.4,
        }],
        Some(std::slice::from_ref(&bnd_u)),
    )
    .unwrap();

    assert_rel_invariant(
        sr_utm.total_excavation_bcm,
        sr_local.total_excavation_bcm,
        "UTM SR excav",
    );
    assert_rel_invariant(
        sr_utm.total_coal_bcm,
        sr_local.total_coal_bcm,
        "UTM SR coal",
    );
    assert_rel_invariant(sr_utm.waste_bcm, sr_local.waste_bcm, "UTM SR waste");
    assert_rel_invariant(
        sr_utm.stripping_ratio.unwrap(),
        sr_local.stripping_ratio.unwrap(),
        "UTM SR ratio",
    );

    let od_local = compute_overdig_underdig(&a_l, &b_l, 0.25, Some(&[bnd_l])).unwrap();
    let od_utm = compute_overdig_underdig(&a_u, &b_u, 0.25, Some(&[bnd_u])).unwrap();
    assert_rel_invariant(
        od_utm.overdig_volume_bcm,
        od_local.overdig_volume_bcm,
        "UTM overdig vol",
    );
    assert_rel_invariant(
        od_utm.underdig_volume_bcm,
        od_local.underdig_volume_bcm,
        "UTM underdig vol",
    );
    assert_rel_invariant(
        od_utm.on_grade_area_m2,
        od_local.on_grade_area_m2,
        "UTM on-grade area",
    );
}

#[test]
fn layer2_multi_seam_and_overdig_subpolygon_additivity() {
    let origin = Vec3::new(500_000.0, 9_000_000.0, 0.0);
    let topo = make_shifted_surface(origin, 6, 6, 5.0, |x, y| 40.0 + 0.15 * x - 0.1 * y);
    let base = make_shifted_surface(origin, 5, 5, 6.0, |x, y| 15.0 + 0.08 * x + 0.05 * y);
    let roof = make_shifted_surface(origin, 5, 5, 6.0, |x, _| 26.0 + 0.12 * x);
    let floor = make_shifted_surface(origin, 5, 5, 6.0, |x, _| 25.0 + 0.04 * x);
    let actual = make_shifted_surface(origin, 6, 6, 5.0, |x, y| 14.0 + 0.15 * x + 0.05 * y);

    let p1 = make_rect_boundary(
        origin.x + 2.0,
        origin.y + 2.0,
        origin.x + 15.0,
        origin.y + 26.0,
    );
    let p2 = make_rect_boundary(
        origin.x + 15.0,
        origin.y + 2.0,
        origin.x + 28.0,
        origin.y + 26.0,
    );
    let p_union = make_rect_boundary(
        origin.x + 2.0,
        origin.y + 2.0,
        origin.x + 28.0,
        origin.y + 26.0,
    );

    let seam = [SeamInput {
        name: "S_ADD",
        roof: &roof,
        floor: &floor,
        sg: 1.3,
        recovery: 1.0,
        cot: 0.5,
    }];

    let sr1 = compute_multi_seam_sr(&topo, &base, &seam, Some(std::slice::from_ref(&p1))).unwrap();
    let sr2 = compute_multi_seam_sr(&topo, &base, &seam, Some(std::slice::from_ref(&p2))).unwrap();
    let sr_u =
        compute_multi_seam_sr(&topo, &base, &seam, Some(std::slice::from_ref(&p_union))).unwrap();

    assert_rel_invariant(
        sr1.total_coal_bcm + sr2.total_coal_bcm,
        sr_u.total_coal_bcm,
        "additivity coal",
    );
    assert_rel_invariant(
        sr1.waste_bcm + sr2.waste_bcm,
        sr_u.waste_bcm,
        "additivity waste",
    );

    let od1 =
        compute_overdig_underdig(&actual, &base, 0.2, Some(std::slice::from_ref(&p1))).unwrap();
    let od2 =
        compute_overdig_underdig(&actual, &base, 0.2, Some(std::slice::from_ref(&p2))).unwrap();
    let od_u = compute_overdig_underdig(&actual, &base, 0.2, Some(std::slice::from_ref(&p_union)))
        .unwrap();

    assert_rel_invariant(
        od1.overdig_volume_bcm + od2.overdig_volume_bcm,
        od_u.overdig_volume_bcm,
        "additivity overdig",
    );
    assert_rel_invariant(
        od1.underdig_volume_bcm + od2.underdig_volume_bcm,
        od_u.underdig_volume_bcm,
        "additivity underdig",
    );
    assert_rel_invariant(
        od1.on_grade_area_m2 + od2.on_grade_area_m2,
        od_u.on_grade_area_m2,
        "additivity on-grade",
    );
}

#[test]
fn layer2_multi_seam_conservation_and_non_negative_waste() {
    let topo = make_shifted_surface(Vec3::ZERO, 5, 5, 4.0, |x, _| 30.0 + 0.2 * x);
    let base = make_shifted_surface(Vec3::ZERO, 4, 4, 5.0, |x, _| 10.0 - 0.1 * x);

    // Upper seam (partial XY coverage [0, 12]x[0, 20]), middle overlapping seam, lower inverted/tilted seam.
    let s1_roof = make_shifted_surface(Vec3::ZERO, 3, 5, 4.0, |_, _| 25.0);
    let s1_floor = make_shifted_surface(Vec3::ZERO, 3, 5, 4.0, |_, _| 18.0);
    let s2_roof = make_shifted_surface(Vec3::ZERO, 4, 4, 5.0, |x, _| 22.0 - 0.15 * x);
    let s2_floor = make_shifted_surface(Vec3::ZERO, 4, 4, 5.0, |x, _| 13.0 + 0.05 * x);
    let s3_roof = make_shifted_surface(Vec3::ZERO, 4, 4, 5.0, |x, _| 11.0 + 0.1 * x);
    let s3_floor = make_shifted_surface(Vec3::ZERO, 4, 4, 5.0, |x, _| 12.5 - 0.1 * x);

    let res = compute_multi_seam_sr(
        &topo,
        &base,
        &[
            SeamInput {
                name: "S1",
                roof: &s1_roof,
                floor: &s1_floor,
                sg: 1.3,
                recovery: 0.95,
                cot: 0.3,
            },
            SeamInput {
                name: "S2",
                roof: &s2_roof,
                floor: &s2_floor,
                sg: 1.35,
                recovery: 0.9,
                cot: 0.5,
            },
            SeamInput {
                name: "S3",
                roof: &s3_roof,
                floor: &s3_floor,
                sg: 1.28,
                recovery: 1.0,
                cot: 0.2,
            },
        ],
        None,
    )
    .unwrap();

    let seam_sum: f64 = res.seams.iter().map(|s| s.coal_volume_bcm).sum();
    assert_rel_invariant(seam_sum, res.total_coal_bcm, "seam sum == total coal");
    assert!(res.waste_bcm >= 0.0, "waste must never be negative");
    assert_rel_invariant(
        res.waste_bcm + res.total_coal_bcm,
        res.total_excavation_bcm,
        "conservation: waste + coal == total cut",
    );
    assert!(res
        .warnings
        .iter()
        .any(|w| w.code == "SEAM_VERTICAL_OVERLAP"));
    assert!(res.warnings.iter().any(|w| w.code == "INVERTED_SEAM"));
}

#[test]
fn layer2_multi_seam_and_overdig_rayon_bit_exact_determinism() {
    let origin = Vec3::new(500_000.0, 9_000_000.0, 0.0);
    let topo = make_shifted_surface(origin, 12, 12, 3.0, |x, y| 45.0 + 0.2 * x - 0.12 * y);
    let base = make_shifted_surface(origin, 11, 11, 3.2, |x, y| 18.0 - 0.05 * x + 0.15 * y);
    let r1 = make_shifted_surface(origin, 10, 10, 3.5, |x, _| 32.0 + 0.08 * x);
    let f1 = make_shifted_surface(origin, 10, 10, 3.5, |x, _| 29.0 + 0.03 * x);
    let r2 = make_shifted_surface(origin, 9, 9, 3.8, |_, y| 24.0 + 0.06 * y);
    let f2 = make_shifted_surface(origin, 9, 9, 3.8, |_, y| 21.5 + 0.02 * y);
    let actual = make_shifted_surface(origin, 12, 12, 3.0, |x, y| 17.5 + 0.04 * x + 0.11 * y);

    let seams = [
        SeamInput {
            name: "U",
            roof: &r1,
            floor: &f1,
            sg: 1.3,
            recovery: 0.95,
            cot: 0.4,
        },
        SeamInput {
            name: "L",
            roof: &r2,
            floor: &f2,
            sg: 1.32,
            recovery: 0.92,
            cot: 0.3,
        },
    ];

    let sr_base = compute_multi_seam_sr(&topo, &base, &seams, None).unwrap();
    let od_base = compute_overdig_underdig(&actual, &base, 0.2, None).unwrap();

    for _ in 0..8 {
        let sr = compute_multi_seam_sr(&topo, &base, &seams, None).unwrap();
        assert_eq!(
            sr.total_excavation_bcm.to_bits(),
            sr_base.total_excavation_bcm.to_bits()
        );
        assert_eq!(
            sr.total_coal_bcm.to_bits(),
            sr_base.total_coal_bcm.to_bits()
        );
        assert_eq!(sr.waste_bcm.to_bits(), sr_base.waste_bcm.to_bits());
        assert_eq!(
            sr.stripping_ratio.map(f64::to_bits),
            sr_base.stripping_ratio.map(f64::to_bits)
        );

        let od = compute_overdig_underdig(&actual, &base, 0.2, None).unwrap();
        assert_eq!(
            od.overdig_volume_bcm.to_bits(),
            od_base.overdig_volume_bcm.to_bits()
        );
        assert_eq!(
            od.underdig_volume_bcm.to_bits(),
            od_base.underdig_volume_bcm.to_bits()
        );
        assert_eq!(
            od.on_grade_net_volume_bcm.to_bits(),
            od_base.on_grade_net_volume_bcm.to_bits()
        );
        assert_eq!(
            od.mean_dz_m.map(f64::to_bits),
            od_base.mean_dz_m.map(f64::to_bits)
        );
    }

    // Parameter validation errors.
    assert!(matches!(
        compute_overdig_underdig(&actual, &base, -0.1, None),
        Err(GeomError::InvalidTolerance(_))
    ));
    assert!(matches!(
        compute_multi_seam_sr(
            &topo,
            &base,
            &[SeamInput {
                name: "BAD_SG",
                roof: &r1,
                floor: &f1,
                sg: 0.0,
                recovery: 1.0,
                cot: 0.0,
            }],
            None
        ),
        Err(GeomError::InvalidDensity(_))
    ));
    assert!(matches!(
        compute_multi_seam_sr(
            &topo,
            &base,
            &[SeamInput {
                name: "BAD_REC",
                roof: &r1,
                floor: &f1,
                sg: 1.3,
                recovery: 1.5,
                cot: 0.0,
            }],
            None
        ),
        Err(GeomError::InvalidRecovery(_))
    ));
    assert!(matches!(
        compute_multi_seam_sr(
            &topo,
            &base,
            &[SeamInput {
                name: "BAD_COT",
                roof: &r1,
                floor: &f1,
                sg: 1.3,
                recovery: 1.0,
                cot: -0.2,
            }],
            None
        ),
        Err(GeomError::InvalidCutOffThickness(_))
    ));
}

#[test]
fn layer2_overlapping_and_nested_boundaries_never_double_count_utm() {
    let origin = Vec3::new(500_000.0, 9_800_000.0, 100.0);
    let top = make_shifted_surface(origin, 6, 8, 40.0, |_, _| 20.0);
    let bot = make_shifted_surface(origin, 6, 8, 40.0, |_, _| 10.0);

    // 1. Nested + duplicate polygons: outer 100x220 (2.2 ha) + inner 50x80 (0.4 ha) x 2.
    let outer = make_rect_boundary(
        origin.x + 10.0,
        origin.y + 10.0,
        origin.x + 110.0,
        origin.y + 230.0,
    );
    let inner = make_rect_boundary(
        origin.x + 30.0,
        origin.y + 40.0,
        origin.x + 80.0,
        origin.y + 120.0,
    );
    let nested_bounds = [outer.clone(), inner.clone(), inner];

    let vol = compute_tin_volume(&top, &bot, Some(&nested_bounds)).unwrap();
    assert_rel_invariant(
        vol.boundary_area_m2.unwrap(),
        22_000.0,
        "nested boundary union area",
    );
    assert_rel_invariant(vol.covered_area_m2, 22_000.0, "nested covered area");
    assert_rel_invariant(vol.cut_volume_bcm, 220_000.0, "nested cut volume");

    let top_bvh = havex_geom::FlatBvh::build(&top);
    let clipped =
        havex_geom::clip_tin_to_boundaries(&top, &top_bvh, &nested_bounds, 1e-10).unwrap();
    assert_rel_invariant(clipped.area_2d(), 22_000.0, "nested clip_tin area");

    // 2. Partially overlapping rectangles: [10,110]x[10,110] (10,000) U [60,160]x[10,110] (10,000) = 15,000 m^2.
    let left = make_rect_boundary(
        origin.x + 10.0,
        origin.y + 10.0,
        origin.x + 110.0,
        origin.y + 110.0,
    );
    let right = make_rect_boundary(
        origin.x + 60.0,
        origin.y + 10.0,
        origin.x + 160.0,
        origin.y + 110.0,
    );
    let overlap_vol = compute_tin_volume(&top, &bot, Some(&[left, right])).unwrap();
    assert_rel_invariant(
        overlap_vol.boundary_area_m2.unwrap(),
        15_000.0,
        "partial overlap boundary union area",
    );
    assert_rel_invariant(
        overlap_vol.covered_area_m2,
        15_000.0,
        "partial overlap covered area",
    );
    assert_rel_invariant(
        overlap_vol.cut_volume_bcm,
        150_000.0,
        "partial overlap cut volume",
    );
}
