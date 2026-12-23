#![allow(clippy::unwrap_used)]

use havex_geom::{
    build_dz_bins, compute_auto_grid_extent, compute_plan_review, fit_translation_from_benchmarks,
    initial_auto_spacing, latlon_to_utm, sample_plan_review_grid, utm_epsg, Aabb2, Aabb3,
    BenchmarkPoint, BoundaryFeature, BoundaryPolygon, DzBinCategory, HotspotKind, PlanReviewMode,
    PlanReviewOptions, PlanReviewZoneGeomMetrics, TinMesh, Vec2, Vec3,
};

fn build_tin(vertices: Vec<[f64; 3]>, triangles: Vec<[u32; 3]>) -> TinMesh {
    let mut mesh = TinMesh {
        vertices,
        triangles,
        aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
        breakline_edges: Vec::new(),
    };
    mesh.recompute_aabb();
    mesh
}

/// Build a regular rectangular TIN mesh spanning `[x0, x1] x [y0, y1]` with `nx x ny` quads
/// and elevation given by `z_fn(x, y)`.
fn make_grid_tin(
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    nx: usize,
    ny: usize,
    z_fn: impl Fn(f64, f64) -> f64,
) -> TinMesh {
    let mut vertices = Vec::with_capacity((nx + 1) * (ny + 1));
    for iy in 0..=ny {
        let fy = (iy as f64) / (ny as f64);
        let y = y0 + (y1 - y0) * fy;
        for ix in 0..=nx {
            let fx = (ix as f64) / (nx as f64);
            let x = x0 + (x1 - x0) * fx;
            vertices.push([x, y, z_fn(x, y)]);
        }
    }
    let mut triangles = Vec::with_capacity(nx * ny * 2);
    let stride = (nx + 1) as u32;
    for iy in 0..ny {
        for ix in 0..nx {
            let v00 = (iy as u32) * stride + (ix as u32);
            let v10 = v00 + 1;
            let v01 = v00 + stride;
            let v11 = v01 + 1;
            triangles.push([v00, v10, v11]);
            triangles.push([v00, v11, v01]);
        }
    }
    build_tin(vertices, triangles)
}

fn make_rect_block(id: u32, label: &str, x0: f64, x1: f64, y0: f64, y1: f64) -> BoundaryFeature {
    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ],
        holes: Vec::new(),
    };
    let aabb = poly.aabb().unwrap();
    let area_2d = poly.area_2d();
    BoundaryFeature {
        id,
        label: label.to_string(),
        source_layer: "MASTER_BLOCK".to_string(),
        polygon: poly,
        aabb,
        area_2d,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    }
}

#[test]
fn dz_bins_match_havvr_labels_and_edges() {
    let cut_bins = build_dz_bins(PlanReviewMode::Cut, -18.5, 18.5, 2.0, 2.5);
    assert_eq!(cut_bins.first().unwrap().label, "< -18.5 m (Overdig)");
    assert_eq!(cut_bins.first().unwrap().low, None);
    assert_eq!(cut_bins.first().unwrap().high, Some(-18.5));
    assert_eq!(cut_bins.last().unwrap().label, "> +18.5 m (Underdig)");
    assert_eq!(cut_bins.last().unwrap().low, Some(18.5));
    assert_eq!(cut_bins.last().unwrap().high, None);

    let on_bin = cut_bins
        .iter()
        .find(|b| b.category == DzBinCategory::OnDesign)
        .unwrap();
    assert_eq!(on_bin.label, "On-Design (±2.5 m)");
    assert_eq!(on_bin.low, Some(-2.5));
    assert_eq!(on_bin.high, Some(2.5));

    let fill_bins = build_dz_bins(PlanReviewMode::Fill, -5.0, 5.0, 1.0, 0.5);
    assert_eq!(fill_bins.first().unwrap().label, "< -4.5 m (Overfill)");
    assert_eq!(fill_bins.last().unwrap().label, "> +4.5 m (Underfill)");
    assert_eq!(fill_bins.first().unwrap().category, DzBinCategory::Overfill);
    assert_eq!(fill_bins.last().unwrap().category, DzBinCategory::Underfill);
}

#[test]
fn analytical_cut_only_zero_residual_blocks_bins_and_cleared_area() {
    // Domain:
    // - topo_prev:   [0, 100] x [0, 40], flat Z = 100.0
    // - design:      [0,  60] x [0, 40], flat Z =  90.0 (planned cut depth = 10.0 m over 2400 m^2 -> 24_000 BCM)
    // - topo_actual: [0, 110] x [0, 40] (so [100, 110] x [0, 40] = 400 m^2 is new_cleared_area_m2):
    //   * x in [0, 20]  (in-design,  800 m^2): Z = 88.0 -> dZ = -2.0 (Overdig > tol=0.5), actual cut = 12 m (9600 BCM), overdig = 1600 BCM
    //   * x in [20, 40] (in-design,  800 m^2): Z = 90.0 -> dZ =  0.0 (On-Design),         actual cut = 10 m (8000 BCM)
    //   * x in [40, 60] (in-design,  800 m^2): Z = 93.0 -> dZ = +3.0 (Underdig > tol),    actual cut =  7 m (5600 BCM), underdig = 2400 BCM
    //   * x in [60, 80] (out-design, 800 m^2): Z = 98.0 -> dZ = -2.0 (Unplanned overdig), vol = 1600 BCM
    //   * x in [80, 100](out-design, 800 m^2): Z = 100.0-> dZ =  0.0 (Unchanged)
    //   * x in [100,110](no prev,    400 m^2): Z = 95.0 -> new_cleared_area = 400 m^2
    let topo_prev = make_grid_tin(0.0, 100.0, 0.0, 40.0, 5, 2, |_, _| 100.0);
    let design = make_grid_tin(0.0, 60.0, 0.0, 40.0, 3, 2, |_, _| 90.0);

    // Construct piecewise-constant topo_actual from 6 disjoint panels (exact boundaries at x=20,40,60,80,100)
    let panels = [
        (0.0, 20.0, 88.0),
        (20.0, 40.0, 90.0),
        (40.0, 60.0, 93.0),
        (60.0, 80.0, 98.0),
        (80.0, 100.0, 100.0),
        (100.0, 110.0, 95.0),
    ];
    let mut verts = Vec::new();
    let mut tris = Vec::new();
    for &(x0, x1, z) in &panels {
        let base = verts.len() as u32;
        verts.push([x0, 0.0, z]);
        verts.push([x1, 0.0, z]);
        verts.push([x1, 40.0, z]);
        verts.push([x0, 40.0, z]);
        tris.push([base, base + 1, base + 2]);
        tris.push([base, base + 2, base + 3]);
    }
    let topo_actual = build_tin(verts, tris);

    // Two master blocks covering x=[0,50] and x=[50,90], leaving x=[90,100] as "Outside Master Block"
    let blocks = vec![
        make_rect_block(0, "BLK_A", 0.0, 50.0, 0.0, 40.0),
        make_rect_block(1, "BLK_B", 50.0, 90.0, 0.0, 40.0),
    ];

    let opts = PlanReviewOptions {
        mode: PlanReviewMode::Cut,
        tolerance_m: 0.5,
        dz_interval_m: 1.0,
        dz_min_m: -5.0,
        dz_max_m: 5.0,
        max_hotspots_per_kind: 5,
        hotspot_min_sep_m: 15.0,
        eval_boundary: None,
        blocks: &blocks,
    };

    let res = compute_plan_review(&topo_prev, &design, &topo_actual, &opts).unwrap();

    let PlanReviewZoneGeomMetrics::Cut {
        in_design,
        out_of_design,
    } = res.totals
    else {
        panic!("expected Cut metrics");
    };

    // Exact area checks
    assert!((in_design.total_area_m2 - 2400.0).abs() < 1e-9);
    assert!((in_design.overdig_area_m2 - 800.0).abs() < 1e-9);
    assert!((in_design.on_design_area_m2 - 800.0).abs() < 1e-9);
    assert!((in_design.underdig_area_m2 - 800.0).abs() < 1e-9);
    assert!((in_design.compliance_pct - (100.0 / 3.0)).abs() < 1e-9);
    assert!((in_design.min_dz_m.unwrap() - (-2.0)).abs() < 1e-9);
    assert!((in_design.max_dz_m.unwrap() - 3.0).abs() < 1e-9);
    assert!((in_design.mean_dz_m.unwrap() - (1.0 / 3.0)).abs() < 1e-9);

    // Exact zero-residual volume reconciliation
    assert!((in_design.planned_cut_volume_bcm - 24_000.0).abs() < 1e-9);
    assert!((in_design.actual_cut_volume_bcm - 23_200.0).abs() < 1e-9);
    assert!((in_design.overdig_volume_bcm - 1_600.0).abs() < 1e-9);
    assert!((in_design.underdig_volume_bcm - 2_400.0).abs() < 1e-9);
    assert!((in_design.on_design_volume_bcm - 21_600.0).abs() < 1e-9);

    // Mandatory identities: Plan - Underdig = On-Design; On-Design + Overdig = Actual Cut
    assert!(
        ((in_design.planned_cut_volume_bcm - in_design.underdig_volume_bcm)
            - in_design.on_design_volume_bcm)
            .abs()
            < 1e-9
    );
    assert!(
        ((in_design.on_design_volume_bcm + in_design.overdig_volume_bcm)
            - in_design.actual_cut_volume_bcm)
            .abs()
            < 1e-9
    );

    // Out-of-design & new cleared area
    assert!((out_of_design.total_area_m2 - 1600.0).abs() < 1e-9);
    assert!((out_of_design.unplanned_overdig_area_m2 - 800.0).abs() < 1e-9);
    assert!((out_of_design.unplanned_overdig_volume_bcm - 1600.0).abs() < 1e-9);
    assert!((out_of_design.unchanged_area_m2 - 800.0).abs() < 1e-9);
    assert!((res.new_cleared_area_m2 - 400.0).abs() < 1e-9);

    // Elevation classes total area == in_design + out_of_design
    let class_area_sum: f64 = res.elevation_classes.iter().map(|c| c.area_m2).sum();
    assert!(
        (class_area_sum - (in_design.total_area_m2 + out_of_design.total_area_m2)).abs() < 1e-9
    );

    // Per-block sum consistency (BLK_A + BLK_B + Outside Master Block == totals)
    assert_eq!(res.per_block.len(), 3);
    assert_eq!(res.per_block[0].block_name, "BLK_A");
    assert_eq!(res.per_block[1].block_name, "BLK_B");
    assert_eq!(res.per_block[2].block_name, "Outside Master Block");

    let (mut blk_in_area, mut blk_out_area, mut blk_actual_cut) = (0.0, 0.0, 0.0);
    for blk in &res.per_block {
        if let PlanReviewZoneGeomMetrics::Cut {
            in_design: bi,
            out_of_design: bo,
        } = blk.metrics
        {
            blk_in_area += bi.total_area_m2;
            blk_out_area += bo.total_area_m2;
            blk_actual_cut += bi.actual_cut_volume_bcm;
        }
    }
    assert!((blk_in_area - in_design.total_area_m2).abs() < 1e-9);
    assert!((blk_out_area - out_of_design.total_area_m2).abs() < 1e-9);
    assert!((blk_actual_cut - in_design.actual_cut_volume_bcm).abs() < 1e-9);

    // Hotspots present for both Overdig and Underdig
    assert!(res.hotspots.iter().any(|h| h.kind == HotspotKind::Overdig));
    assert!(res.hotspots.iter().any(|h| h.kind == HotspotKind::Underdig));
}

#[test]
fn analytical_fill_only_zero_residual_and_unplanned_fill() {
    // Domain:
    // - topo_prev:   [0, 80] x [0, 20], Z = 50.0
    // - design:      [0, 60] x [0, 20], Z = 60.0 (planned fill = 10.0 m over 1200 m^2 -> 12_000 BCM)
    // - topo_actual: [0, 80] x [0, 20]:
    //   * x in [0, 20] (in-design, 400 m^2): Z = 62.0 -> dZ = 60 - 62 = -2.0 (Overfill), actual fill = 4800, overfill = 800
    //   * x in [20,40] (in-design, 400 m^2): Z = 60.0 -> dZ = 0.0 (On-Design), actual fill = 4000
    //   * x in [40,60] (in-design, 400 m^2): Z = 57.0 -> dZ = +3.0 (Underfill), actual fill = 2800, underfill = 1200
    //   * x in [60,80] (out-design,400 m^2): Z = 54.0 -> dZ = 50 - 54 = -4.0 (Unplanned fill), vol = 1600
    let topo_prev = make_grid_tin(0.0, 80.0, 0.0, 20.0, 4, 1, |_, _| 50.0);
    let design = make_grid_tin(0.0, 60.0, 0.0, 20.0, 3, 1, |_, _| 60.0);

    let panels = [
        (0.0, 20.0, 62.0),
        (20.0, 40.0, 60.0),
        (40.0, 60.0, 57.0),
        (60.0, 80.0, 54.0),
    ];
    let mut verts = Vec::new();
    let mut tris = Vec::new();
    for &(x0, x1, z) in &panels {
        let base = verts.len() as u32;
        verts.push([x0, 0.0, z]);
        verts.push([x1, 0.0, z]);
        verts.push([x1, 20.0, z]);
        verts.push([x0, 20.0, z]);
        tris.push([base, base + 1, base + 2]);
        tris.push([base, base + 2, base + 3]);
    }
    let topo_actual = build_tin(verts, tris);

    let opts = PlanReviewOptions {
        mode: PlanReviewMode::Fill,
        tolerance_m: 0.5,
        ..PlanReviewOptions::default()
    };

    let res = compute_plan_review(&topo_prev, &design, &topo_actual, &opts).unwrap();
    let PlanReviewZoneGeomMetrics::Fill {
        in_design,
        out_of_design,
    } = res.totals
    else {
        panic!("expected Fill metrics");
    };

    assert!((in_design.total_area_m2 - 1200.0).abs() < 1e-9);
    assert!((in_design.overfill_area_m2 - 400.0).abs() < 1e-9);
    assert!((in_design.on_design_area_m2 - 400.0).abs() < 1e-9);
    assert!((in_design.underfill_area_m2 - 400.0).abs() < 1e-9);

    assert!((in_design.planned_fill_volume_bcm - 12_000.0).abs() < 1e-9);
    assert!((in_design.actual_fill_volume_bcm - 11_600.0).abs() < 1e-9);
    assert!((in_design.overfill_volume_bcm - 800.0).abs() < 1e-9);
    assert!((in_design.underfill_volume_bcm - 1_200.0).abs() < 1e-9);
    assert!((in_design.on_design_volume_bcm - 10_800.0).abs() < 1e-9);

    // Zero-residual Fill identities
    assert!(
        ((in_design.planned_fill_volume_bcm - in_design.underfill_volume_bcm)
            - in_design.on_design_volume_bcm)
            .abs()
            < 1e-9
    );
    assert!(
        ((in_design.on_design_volume_bcm + in_design.overfill_volume_bcm)
            - in_design.actual_fill_volume_bcm)
            .abs()
            < 1e-9
    );

    assert!((out_of_design.total_area_m2 - 400.0).abs() < 1e-9);
    assert!((out_of_design.unplanned_fill_area_m2 - 400.0).abs() < 1e-9);
    assert!((out_of_design.unplanned_fill_volume_bcm - 1600.0).abs() < 1e-9);
    assert!(out_of_design.unchanged_area_m2.abs() < 1e-9);

    assert!(res.hotspots.iter().any(|h| h.kind == HotspotKind::Overfill));
    assert!(res
        .hotspots
        .iter()
        .any(|h| h.kind == HotspotKind::Underfill));
}

#[test]
fn utm_translation_invariance_and_rayon_bit_exact_determinism() {
    let shift_x = 420_000.0;
    let shift_y = 9_689_000.0;

    // Tilted 3-surface problem exercising all linear plane intersections (Z_prev=Z_design, dZ=0, dZ=±tol)
    let build_scene = |ox: f64, oy: f64| {
        let prev = make_grid_tin(ox, ox + 100.0, oy, oy + 80.0, 8, 6, |x, y| {
            100.0 + 0.05 * (x - ox) - 0.03 * (y - oy)
        });
        let des = make_grid_tin(ox + 10.0, ox + 90.0, oy + 10.0, oy + 70.0, 6, 5, |x, y| {
            94.0 + 0.08 * (x - ox) - 0.02 * (y - oy)
        });
        let act = make_grid_tin(ox, ox + 100.0, oy, oy + 80.0, 9, 7, |x, y| {
            92.0 + 0.11 * (x - ox) - 0.04 * (y - oy)
        });
        (prev, des, act)
    };

    let (p0, d0, a0) = build_scene(0.0, 0.0);
    let (p1, d1, a1) = build_scene(shift_x, shift_y);

    let opts = PlanReviewOptions {
        mode: PlanReviewMode::Cut,
        tolerance_m: 0.5,
        ..PlanReviewOptions::default()
    };

    let r_local = compute_plan_review(&p0, &d0, &a0, &opts).unwrap();
    let r_utm_a = compute_plan_review(&p1, &d1, &a1, &opts).unwrap();
    let r_utm_b = compute_plan_review(&p1, &d1, &a1, &opts).unwrap();

    // 1. UTM translation invariance
    let (
        PlanReviewZoneGeomMetrics::Cut {
            in_design: il,
            out_of_design: ol,
        },
        PlanReviewZoneGeomMetrics::Cut {
            in_design: iu,
            out_of_design: ou,
        },
    ) = (r_local.totals, r_utm_a.totals)
    else {
        panic!("expected Cut metrics");
    };

    assert!((il.total_area_m2 - iu.total_area_m2).abs() < 1e-6);
    assert!((il.planned_cut_volume_bcm - iu.planned_cut_volume_bcm).abs() < 1e-6);
    assert!((il.actual_cut_volume_bcm - iu.actual_cut_volume_bcm).abs() < 1e-6);
    assert!((il.overdig_volume_bcm - iu.overdig_volume_bcm).abs() < 1e-6);
    assert!((il.underdig_volume_bcm - iu.underdig_volume_bcm).abs() < 1e-6);
    assert!((il.on_design_volume_bcm - iu.on_design_volume_bcm).abs() < 1e-6);
    assert!((ol.unplanned_overdig_volume_bcm - ou.unplanned_overdig_volume_bcm).abs() < 1e-6);

    // Zero-residual holds on tilted UTM surfaces
    assert!(
        ((iu.planned_cut_volume_bcm - iu.underdig_volume_bcm) - iu.on_design_volume_bcm).abs()
            < 1e-7
    );
    assert!(
        ((iu.on_design_volume_bcm + iu.overdig_volume_bcm) - iu.actual_cut_volume_bcm).abs() < 1e-7
    );

    // 2. Rayon bit-exact determinism via to_bits()
    let PlanReviewZoneGeomMetrics::Cut {
        in_design: iub,
        out_of_design: oub,
    } = r_utm_b.totals
    else {
        panic!("expected Cut metrics");
    };
    assert_eq!(iu.total_area_m2.to_bits(), iub.total_area_m2.to_bits());
    assert_eq!(
        iu.planned_cut_volume_bcm.to_bits(),
        iub.planned_cut_volume_bcm.to_bits()
    );
    assert_eq!(
        iu.actual_cut_volume_bcm.to_bits(),
        iub.actual_cut_volume_bcm.to_bits()
    );
    assert_eq!(
        iu.overdig_volume_bcm.to_bits(),
        iub.overdig_volume_bcm.to_bits()
    );
    assert_eq!(
        iu.underdig_volume_bcm.to_bits(),
        iub.underdig_volume_bcm.to_bits()
    );
    assert_eq!(
        ou.unplanned_overdig_volume_bcm.to_bits(),
        oub.unplanned_overdig_volume_bcm.to_bits()
    );
    assert_eq!(r_utm_a.elevation_classes, r_utm_b.elevation_classes);
    assert_eq!(r_utm_a.hotspots, r_utm_b.hotspots);
}

#[test]
fn wgs84_utm_32750_golden_vector_and_benchmark_fit() {
    assert_eq!(utm_epsg(50, 'S').unwrap(), 32_750);
    assert_eq!(utm_epsg(50, 's').unwrap(), 32_750);
    assert_eq!(utm_epsg(50, 'N').unwrap(), 32_650);
    assert!(utm_epsg(0, 'S').is_err());
    assert!(utm_epsg(61, 'N').is_err());
    assert!(utm_epsg(50, 'W').is_err());

    // Exact central meridian on equator: zone 50 has lon0 = 117.0 deg -> E = 500_000, N = 10_000_000 (S) / 0 (N)
    let (e_eq_s, n_eq_s) = latlon_to_utm(0.0, 117.0, 50, 'S').unwrap();
    assert!((e_eq_s - 500_000.0).abs() < 1e-9);
    assert!((n_eq_s - 10_000_000.0).abs() < 1e-9);
    let (e_eq_n, n_eq_n) = latlon_to_utm(0.0, 117.0, 50, 'N').unwrap();
    assert!((e_eq_n - 500_000.0).abs() < 1e-9);
    assert!(n_eq_n.abs() < 1e-9);

    // Golden vector in East Kalimantan (EPSG:32750): lat = -2.812345, lon = 116.280123
    // Verified directly against `havvr-desktop-havlabs/src/rainbow_contour/geo_calibration.py::latlon_to_utm`:
    // E = 419989.4381604247 m, N = 9689124.209063224 m (must agree to < 1 mm)
    let (e_kal, n_kal) = latlon_to_utm(-2.812345, 116.280123, 50, 'S').unwrap();
    assert!(
        (e_kal - 419_989.438_160_424_7).abs() < 1e-6,
        "got E={e_kal}"
    );
    assert!(
        (n_kal - 9_689_124.209_063_224).abs() < 1e-6,
        "got N={n_kal}"
    );

    // Benchmark fit with known shift (dx = +12.34, dy = -56.78) + small symmetric perturbation (±0.02 m)
    let (e1, n1) = latlon_to_utm(-2.810, 116.280, 50, 'S').unwrap();
    let (e2, n2) = latlon_to_utm(-2.820, 116.290, 50, 'S').unwrap();
    let pts = vec![
        BenchmarkPoint {
            e_map: e1 + 12.34 + 0.02,
            n_map: n1 - 56.78,
            lat: -2.810,
            lon: 116.280,
        },
        BenchmarkPoint {
            e_map: e2 + 12.34 - 0.02,
            n_map: n2 - 56.78,
            lat: -2.820,
            lon: 116.290,
        },
    ];
    let fit = fit_translation_from_benchmarks(&pts, 50, 'S').unwrap();
    assert_eq!(fit.utm_zone, 50);
    assert_eq!(fit.hemisphere, 'S');
    assert_eq!(fit.control_points_count, 2);
    assert!((fit.dx_m - 12.34).abs() < 1e-9);
    assert!((fit.dy_m - (-56.78)).abs() < 1e-9);
    assert!((fit.max_residual_m - 0.02).abs() < 1e-9);
}

#[test]
fn adaptive_grid_sampler_covers_dz_design_mask_and_nan_outside() {
    let topo_prev = make_grid_tin(0.0, 20.0, 0.0, 20.0, 2, 2, |_, _| 100.0);
    let design = make_grid_tin(0.0, 10.0, 0.0, 20.0, 1, 2, |_, _| 90.0);
    let topo_actual = make_grid_tin(0.0, 20.0, 0.0, 20.0, 2, 2, |_, _| 88.0);

    let auto_ext = compute_auto_grid_extent(&topo_prev, &design, &topo_actual, None).unwrap();
    assert_eq!(initial_auto_spacing(auto_ext), 0.5);

    // Sample over a wider extent [0, 30] x [0, 20] so x > 20 has NaN outside coverage
    let wide_ext = Aabb2::new(Vec2::new(0.0, 0.0), Vec2::new(30.0, 20.0));
    let grid = sample_plan_review_grid(
        &topo_prev,
        &design,
        &topo_actual,
        PlanReviewMode::Cut,
        wide_ext,
        2.0,
    )
    .unwrap();
    assert_eq!(grid.nx, 15);
    assert_eq!(grid.ny, 10);

    // Cell at x=5 (col=2, center=5.0): in design -> z_target=90, z_actual=88, dz=-2.0, design_mask=1
    let idx_in = 2 * grid.nx + 2;
    assert_eq!(grid.design_mask[idx_in], 1);
    assert!((grid.z_target[idx_in] - 90.0).abs() < 1e-9);
    assert!((grid.dz[idx_in] - (-2.0)).abs() < 1e-9);

    // Cell at x=15 (col=7, center=15.0): out of design -> z_target=100, z_actual=88, dz=-12.0, design_mask=0
    let idx_out = 2 * grid.nx + 7;
    assert_eq!(grid.design_mask[idx_out], 0);
    assert!((grid.z_target[idx_out] - 100.0).abs() < 1e-9);
    assert!((grid.dz[idx_out] - (-12.0)).abs() < 1e-9);

    // Cell at x=25 (col=12, center=25.0): outside all TINs -> NaN and design_mask=0
    let idx_nan = 2 * grid.nx + 12;
    assert_eq!(grid.design_mask[idx_nan], 0);
    assert!(grid.z_topo_prev[idx_nan].is_nan());
    assert!(grid.z_design[idx_nan].is_nan());
    assert!(grid.z_actual[idx_nan].is_nan());
    assert!(grid.dz[idx_nan].is_nan());
}

#[test]
fn build_dz_bins_guards_non_finite_and_tolerance_below_0_05_matches_totals() {
    // Non-finite and huge spans must never hang or OOM.
    let bins_inf = build_dz_bins(PlanReviewMode::Cut, f64::NEG_INFINITY, 5.0, 1.0, 0.5);
    assert!(!bins_inf.is_empty());
    let bins_huge = build_dz_bins(PlanReviewMode::Cut, -1e17, 5.0, 1.0, 0.5);
    assert!(bins_huge.len() <= havex_geom::plan_review::MAX_DZ_BINS + 3);

    // tolerance_m = 0.0 must match between totals.on_design_area_m2 and On-Design bin.
    let topo_prev = make_grid_tin(0.0, 10.0, 0.0, 10.0, 2, 2, |_, _| 100.0);
    let design = make_grid_tin(0.0, 10.0, 0.0, 10.0, 2, 2, |_, _| 90.0);
    let topo_actual = make_grid_tin(0.0, 10.0, 0.0, 10.0, 2, 2, |_, _| 90.03);
    let opts = PlanReviewOptions {
        mode: PlanReviewMode::Cut,
        tolerance_m: 0.0,
        dz_interval_m: 1.0,
        dz_min_m: -5.0,
        dz_max_m: 5.0,
        eval_boundary: None,
        blocks: &[],
        hotspot_min_sep_m: 50.0,
        max_hotspots_per_kind: 5,
    };
    let res = compute_plan_review(&topo_prev, &design, &topo_actual, &opts).unwrap();
    let on_bin_area: f64 = res
        .elevation_classes
        .iter()
        .filter(|c| c.bin.category == DzBinCategory::OnDesign)
        .map(|c| c.area_m2)
        .sum();
    let PlanReviewZoneGeomMetrics::Cut { in_design, .. } = res.totals else {
        panic!("expected Cut metrics");
    };
    assert!((in_design.on_design_area_m2 - on_bin_area).abs() < 1e-6);
    assert!(in_design.on_design_area_m2 < 1e-6);

    // Excessive bin count is rejected cleanly.
    let bad_opts = PlanReviewOptions {
        dz_min_m: -1e9,
        dz_max_m: 1e9,
        dz_interval_m: 0.1,
        ..opts
    };
    assert!(compute_plan_review(&topo_prev, &design, &topo_actual, &bad_opts).is_err());
}
