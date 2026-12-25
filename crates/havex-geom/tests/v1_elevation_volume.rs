#![allow(clippy::unwrap_used)]

use havex_geom::{
    compute_multi_seam_sr, compute_multi_seam_sr_by_elevation, compute_tin_volume,
    compute_tin_volume_by_elevation, validate_elevation_slices, BoundaryPolygon, ElevationSlice,
    GeomError, RawTriangleMesh, SeamInput, TinMesh, Vec2, Vec3,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn build_plane_grid_tin(
    x0: f64,
    y0: f64,
    dx: f64,
    dy: f64,
    nx: usize,
    ny: usize,
    z_fn: impl Fn(f64, f64) -> f64,
) -> TinMesh {
    let mut vertices = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        let y = y0 + (iy as f64) * dy;
        for ix in 0..=nx {
            let x = x0 + (ix as f64) * dx;
            let z = z_fn(x - x0, y - y0);
            vertices.push(Vec3::new(x, y, z));
        }
    }
    let stride = nx + 1;
    let mut triangles = Vec::with_capacity(nx * ny * 2);
    for iy in 0..ny {
        for ix in 0..nx {
            let v00 = (iy * stride + ix) as u32;
            let v10 = (iy * stride + ix + 1) as u32;
            let v01 = ((iy + 1) * stride + ix) as u32;
            let v11 = ((iy + 1) * stride + ix + 1) as u32;
            triangles.push([v00, v10, v11]);
            triangles.push([v00, v11, v01]);
        }
    }
    TinMesh::from_raw_mesh(
        &RawTriangleMesh {
            vertices,
            triangles,
            layers: Vec::new(),
        },
        1e-6,
        1e-10,
    )
    .unwrap()
}

fn assert_rel_eq(actual: f64, expected: f64, tol: f64, label: &str) {
    let scale = expected.abs().max(1.0);
    let diff = (actual - expected).abs();
    assert!(
        diff <= tol * scale,
        "{label}: actual={actual:.12}, expected={expected:.12}, diff={diff:.3e}"
    );
}

#[test]
fn analytical_flat_and_sloped_prisms_utm() {
    // 1) Flat prism at UTM (500_000, 9_800_000): 100m x 100m, Z_top = 110, Z_bot = 90.
    let top_flat_utm = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |_, _| 110.0);
    let bot_flat_utm = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |_, _| 90.0);
    let top_flat_orig = build_plane_grid_tin(0.0, 0.0, 25.0, 25.0, 4, 4, |_, _| 110.0);
    let bot_flat_orig = build_plane_grid_tin(0.0, 0.0, 25.0, 25.0, 4, 4, |_, _| 90.0);

    let flat_slices = vec![
        ElevationSlice {
            label: "B85_95".into(),
            min_z: 85.0,
            max_z: 95.0,
        },
        ElevationSlice {
            label: "B95_105".into(),
            min_z: 95.0,
            max_z: 105.0,
        },
        ElevationSlice {
            label: "B105_115".into(),
            min_z: 105.0,
            max_z: 115.0,
        },
    ];

    let res_utm =
        compute_tin_volume_by_elevation(&top_flat_utm, &bot_flat_utm, None, &flat_slices).unwrap();
    let res_orig =
        compute_tin_volume_by_elevation(&top_flat_orig, &bot_flat_orig, None, &flat_slices)
            .unwrap();

    let expected_vols = [50_000.0, 100_000.0, 50_000.0];
    for (i, &exp_v) in expected_vols.iter().enumerate() {
        assert_rel_eq(
            res_utm[i].result.cut_volume_bcm,
            exp_v,
            1e-9,
            "flat cut utm",
        );
        assert_rel_eq(
            res_utm[i].result.fill_volume_bcm,
            0.0,
            1e-9,
            "flat fill utm",
        );
        assert_rel_eq(
            res_utm[i].result.cut_area_m2,
            10_000.0,
            1e-9,
            "flat cut area utm",
        );
        assert_rel_eq(
            res_utm[i].result.cut_volume_bcm,
            res_orig[i].result.cut_volume_bcm,
            1e-12,
            "flat utm invariance",
        );
    }

    // 2) Sloped prism at UTM: 100m x 50m, Z_top(x, y) = 100 + 0.2*x (100..120), Z_bot = 100.
    let top_slope = build_plane_grid_tin(UTM_E, UTM_N, 20.0, 25.0, 5, 2, |x, _| 100.0 + 0.2 * x);
    let bot_slope = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 2, |_, _| 100.0);

    let slope_slices = vec![
        ElevationSlice {
            label: "P105".into(),
            min_z: 100.0,
            max_z: 105.0,
        },
        ElevationSlice {
            label: "P110".into(),
            min_z: 105.0,
            max_z: 110.0,
        },
        ElevationSlice {
            label: "P115".into(),
            min_z: 110.0,
            max_z: 115.0,
        },
        ElevationSlice {
            label: "P120".into(),
            min_z: 115.0,
            max_z: 120.0,
        },
    ];

    let slope_res =
        compute_tin_volume_by_elevation(&top_slope, &bot_slope, None, &slope_slices).unwrap();
    let expected_slope_vols = [21_875.0, 15_625.0, 9_375.0, 3_125.0];
    let expected_slope_areas = [5_000.0, 3_750.0, 2_500.0, 1_250.0];

    for i in 0..4 {
        assert_rel_eq(
            slope_res[i].result.cut_volume_bcm,
            expected_slope_vols[i],
            1e-9,
            "sloped cut vol",
        );
        assert_rel_eq(
            slope_res[i].result.cut_area_m2,
            expected_slope_areas[i],
            1e-9,
            "sloped cut area",
        );
        assert_rel_eq(
            slope_res[i].result.fill_volume_bcm,
            0.0,
            1e-12,
            "sloped fill vol",
        );
    }
}

#[test]
fn conservation_crossing_sloped_cut_fill_utm() {
    // Two crossing tilted planes at UTM (500_000, 9_800_000) creating diagonal cut<->fill line.
    let top = build_plane_grid_tin(UTM_E, UTM_N, 20.0, 20.0, 5, 5, |x, y| {
        95.0 + 0.15 * x + 0.05 * y
    });
    let bot = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |x, y| {
        112.0 - 0.10 * x + 0.02 * y
    });

    let global = compute_tin_volume(&top, &bot, None).unwrap();
    assert!(global.cut_volume_bcm > 0.0);
    assert!(global.fill_volume_bcm > 0.0);

    // Contiguous 3m benches spanning [90, 120] covering both surfaces and cut<->fill crossing.
    let mut slices = Vec::new();
    for k in 0..10 {
        let min_z = 90.0 + (k as f64) * 3.0;
        let max_z = min_z + 3.0;
        slices.push(ElevationSlice {
            label: format!("RL_{:.0}_{:.0}", min_z, max_z),
            min_z,
            max_z,
        });
    }

    let by_elev = compute_tin_volume_by_elevation(&top, &bot, None, &slices).unwrap();
    let sum_cut: f64 = by_elev.iter().map(|r| r.result.cut_volume_bcm).sum();
    let sum_fill: f64 = by_elev.iter().map(|r| r.result.fill_volume_bcm).sum();
    let sum_net: f64 = by_elev.iter().map(|r| r.result.net_volume_bcm).sum();

    assert_rel_eq(sum_cut, global.cut_volume_bcm, 1e-9, "cut conservation");
    assert_rel_eq(sum_fill, global.fill_volume_bcm, 1e-9, "fill conservation");
    assert_rel_eq(sum_net, global.net_volume_bcm, 1e-9, "net conservation");
}

#[test]
fn multi_seam_sr_conservation_cot_across_bench_and_determinism() {
    // Pit 100m x 100m at UTM (500_000, 9_800_000):
    // Topo: Z = 120 + 0.05*x (120..125)
    // Pit base: Z = 90 + 0.02*y (90..92)
    // Seam A (upper, split right across Z = 105 bench boundary!):
    //   Roof = 106.5, Floor = 103.5 => full thickness = 3.0 m everywhere.
    //   CoT = 2.5 m => FULL thickness (3.0 >= 2.5) passes CoT even though each half in
    //   [100, 105] and [105, 110] is only 1.5 m (< 2.5 m)!
    // Seam B (lower, sloped with partial below-CoT zone):
    //   Roof = 97.0 + 0.02*x, Floor = 96.0 + 0.01*x => thickness = 1.0 + 0.01*x (1.0..2.0 m), CoT = 1.5 m.
    let topo = build_plane_grid_tin(UTM_E, UTM_N, 20.0, 20.0, 5, 5, |x, _| 120.0 + 0.05 * x);
    let pit_base = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |_, y| 90.0 + 0.02 * y);

    let seam_a_roof = build_plane_grid_tin(UTM_E, UTM_N, 50.0, 50.0, 2, 2, |_, _| 106.5);
    let seam_a_floor = build_plane_grid_tin(UTM_E, UTM_N, 50.0, 50.0, 2, 2, |_, _| 103.5);

    let seam_b_roof = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |x, _| 97.0 + 0.02 * x);
    let seam_b_floor = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |x, _| 96.0 + 0.01 * x);

    let seams = [
        SeamInput {
            name: "SEAM_A",
            roof: &seam_a_roof,
            floor: &seam_a_floor,
            sg: 1.30,
            recovery: 0.95,
            cot: 2.5,
        },
        SeamInput {
            name: "SEAM_B",
            roof: &seam_b_roof,
            floor: &seam_b_floor,
            sg: 1.35,
            recovery: 0.90,
            cot: 1.5,
        },
    ];

    let global = compute_multi_seam_sr(&topo, &pit_base, &seams, None).unwrap();

    // Contiguous 5m benches spanning [90, 125]:
    // [90,95] (waste only), [95,100] (Seam B), [100,105] (lower half of Seam A),
    // [105,110] (upper half of Seam A), [110,115] (waste only), [115,120] (waste only), [120,125] (waste only).
    let slices: Vec<ElevationSlice> = (0..7)
        .map(|k| {
            let min_z = 90.0 + (k as f64) * 5.0;
            ElevationSlice {
                label: format!("P{:03}", (min_z + 5.0) as i32),
                min_z,
                max_z: min_z + 5.0,
            }
        })
        .collect();

    let by_elev =
        compute_multi_seam_sr_by_elevation(&topo, &pit_base, &seams, None, &slices).unwrap();

    // 1) Seam A split across Z=105 must NOT be discarded as below-CoT.
    // Bench [100, 105] (index 2) and [105, 110] (index 3) each hold 1.5m * 10_000 m^2 = 15_000 BCM.
    assert_rel_eq(
        by_elev[2].result.seams[0].coal_volume_bcm,
        15_000.0,
        1e-9,
        "Seam A lower half coal vol",
    );
    assert_rel_eq(
        by_elev[3].result.seams[0].coal_volume_bcm,
        15_000.0,
        1e-9,
        "Seam A upper half coal vol",
    );
    assert_rel_eq(
        by_elev[2].result.seams[0].below_cot_volume_bcm,
        0.0,
        1e-12,
        "Seam A lower half below-CoT must be 0",
    );
    assert_rel_eq(
        by_elev[3].result.seams[0].below_cot_volume_bcm,
        0.0,
        1e-12,
        "Seam A upper half below-CoT must be 0",
    );

    // 2) Benches without coal ([90,95], [110,115], [115,120], [120,125]) have SR == None.
    for idx in [0usize, 4, 5, 6] {
        assert_eq!(
            by_elev[idx].result.stripping_ratio, None,
            "bench {} without coal must have SR = None",
            by_elev[idx].slice.label
        );
        assert_rel_eq(
            by_elev[idx].result.waste_bcm,
            by_elev[idx].result.total_excavation_bcm,
            1e-9,
            "waste == excavation when no coal",
        );
    }

    // 3) Exact conservation across all benches for Excavation, Coal Vol, Coal Ton, Waste, and per-seam.
    let sum_excav: f64 = by_elev.iter().map(|r| r.result.total_excavation_bcm).sum();
    let sum_coal_bcm: f64 = by_elev.iter().map(|r| r.result.total_coal_bcm).sum();
    let sum_coal_ton: f64 = by_elev.iter().map(|r| r.result.total_coal_ton).sum();
    let sum_waste: f64 = by_elev.iter().map(|r| r.result.waste_bcm).sum();

    assert_rel_eq(
        sum_excav,
        global.total_excavation_bcm,
        1e-9,
        "excavation conservation",
    );
    assert_rel_eq(
        sum_coal_bcm,
        global.total_coal_bcm,
        1e-9,
        "coal bcm conservation",
    );
    assert_rel_eq(
        sum_coal_ton,
        global.total_coal_ton,
        1e-9,
        "coal ton conservation",
    );
    assert_rel_eq(sum_waste, global.waste_bcm, 1e-9, "waste conservation");

    for si in 0..seams.len() {
        let s_coal: f64 = by_elev
            .iter()
            .map(|r| r.result.seams[si].coal_volume_bcm)
            .sum();
        let s_below: f64 = by_elev
            .iter()
            .map(|r| r.result.seams[si].below_cot_volume_bcm)
            .sum();
        assert_rel_eq(
            s_coal,
            global.seams[si].coal_volume_bcm,
            1e-9,
            "per-seam coal conservation",
        );
        assert_rel_eq(
            s_below,
            global.seams[si].below_cot_volume_bcm,
            1e-9,
            "per-seam below-CoT conservation",
        );
    }

    // 4) Rayon bit-exact determinism across repeated runs.
    let by_elev_run2 =
        compute_multi_seam_sr_by_elevation(&topo, &pit_base, &seams, None, &slices).unwrap();
    for (a, b) in by_elev.iter().zip(by_elev_run2.iter()) {
        assert_eq!(
            a.result.total_excavation_bcm.to_bits(),
            b.result.total_excavation_bcm.to_bits()
        );
        assert_eq!(
            a.result.total_coal_bcm.to_bits(),
            b.result.total_coal_bcm.to_bits()
        );
        assert_eq!(
            a.result.total_coal_ton.to_bits(),
            b.result.total_coal_ton.to_bits()
        );
        assert_eq!(a.result.waste_bcm.to_bits(), b.result.waste_bcm.to_bits());
        assert_eq!(
            a.result.stripping_ratio.map(f64::to_bits),
            b.result.stripping_ratio.map(f64::to_bits)
        );
    }
}

#[test]
fn edge_cases_validation_out_of_range_and_concave_boundary() {
    let top = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |x, _| 100.0 + 0.1 * x);
    let bot = build_plane_grid_tin(UTM_E, UTM_N, 25.0, 25.0, 4, 4, |_, _| 90.0);

    // Invalid elevation ranges must return GeomError::InvalidElevationRange.
    let bad_slices = [
        ElevationSlice {
            label: "EQ".into(),
            min_z: 100.0,
            max_z: 100.0,
        },
        ElevationSlice {
            label: "REV".into(),
            min_z: 110.0,
            max_z: 100.0,
        },
        ElevationSlice {
            label: "NAN_MIN".into(),
            min_z: f64::NAN,
            max_z: 100.0,
        },
        ElevationSlice {
            label: "INF_MAX".into(),
            min_z: 90.0,
            max_z: f64::INFINITY,
        },
    ];
    for bad in &bad_slices {
        assert!(matches!(
            validate_elevation_slices(std::slice::from_ref(bad)),
            Err(GeomError::InvalidElevationRange { .. })
        ));
        assert!(matches!(
            compute_tin_volume_by_elevation(&top, &bot, None, std::slice::from_ref(bad)),
            Err(GeomError::InvalidElevationRange { .. })
        ));
        assert!(matches!(
            compute_multi_seam_sr_by_elevation(&top, &bot, &[], None, std::slice::from_ref(bad)),
            Err(GeomError::InvalidElevationRange { .. })
        ));
    }

    // Empty slice list returns empty vec cleanly.
    assert!(compute_tin_volume_by_elevation(&top, &bot, None, &[])
        .unwrap()
        .is_empty());
    assert!(
        compute_multi_seam_sr_by_elevation(&top, &bot, &[], None, &[])
            .unwrap()
            .is_empty()
    );

    // Slices outside surface Z range [90, 110] return 0.0 without panic.
    let outside_slices = vec![
        ElevationSlice {
            label: "BELOW".into(),
            min_z: 50.0,
            max_z: 80.0,
        },
        ElevationSlice {
            label: "ABOVE".into(),
            min_z: 120.0,
            max_z: 150.0,
        },
    ];
    let out_vol = compute_tin_volume_by_elevation(&top, &bot, None, &outside_slices).unwrap();
    let out_sr =
        compute_multi_seam_sr_by_elevation(&top, &bot, &[], None, &outside_slices).unwrap();
    for r in &out_vol {
        assert_eq!(r.result.cut_volume_bcm, 0.0);
        assert_eq!(r.result.fill_volume_bcm, 0.0);
        assert_eq!(r.result.cut_area_m2, 0.0);
        assert_eq!(r.result.covered_area_m2, 0.0);
    }
    for r in &out_sr {
        assert_eq!(r.result.total_excavation_bcm, 0.0);
        assert_eq!(r.result.waste_bcm, 0.0);
        assert_eq!(r.result.stripping_ratio, None);
    }

    // Concave L-shaped boundary polygon + elevation slices at UTM coordinates.
    // L-shape inside [UTM_E+10, UTM_E+90] x [UTM_N+10, UTM_N+90], missing top-right 40x40 quadrant.
    let concave = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 10.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 10.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 50.0),
            Vec2::new(UTM_E + 50.0, UTM_N + 50.0),
            Vec2::new(UTM_E + 50.0, UTM_N + 90.0),
            Vec2::new(UTM_E + 10.0, UTM_N + 90.0),
        ],
        holes: Vec::new(),
    };
    let global_concave =
        compute_tin_volume(&top, &bot, Some(std::slice::from_ref(&concave))).unwrap();

    let benches = vec![
        ElevationSlice {
            label: "B90_95".into(),
            min_z: 90.0,
            max_z: 95.0,
        },
        ElevationSlice {
            label: "B95_100".into(),
            min_z: 95.0,
            max_z: 100.0,
        },
        ElevationSlice {
            label: "B100_105".into(),
            min_z: 100.0,
            max_z: 105.0,
        },
        ElevationSlice {
            label: "B105_110".into(),
            min_z: 105.0,
            max_z: 110.0,
        },
    ];
    let elev_concave =
        compute_tin_volume_by_elevation(&top, &bot, Some(std::slice::from_ref(&concave)), &benches)
            .unwrap();
    let sum_cut: f64 = elev_concave.iter().map(|r| r.result.cut_volume_bcm).sum();
    assert_rel_eq(
        sum_cut,
        global_concave.cut_volume_bcm,
        1e-9,
        "concave boundary elevation conservation",
    );

    // Determinism check for compute_tin_volume_by_elevation.
    let elev_concave_2 =
        compute_tin_volume_by_elevation(&top, &bot, Some(std::slice::from_ref(&concave)), &benches)
            .unwrap();
    for (a, b) in elev_concave.iter().zip(elev_concave_2.iter()) {
        assert_eq!(
            a.result.cut_volume_bcm.to_bits(),
            b.result.cut_volume_bcm.to_bits()
        );
        assert_eq!(
            a.result.cut_area_m2.to_bits(),
            b.result.cut_area_m2.to_bits()
        );
    }
}
