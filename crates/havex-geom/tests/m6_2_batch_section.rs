#![allow(clippy::unwrap_used)]

use havex_geom::{
    generate_batch_section_lines, slice_batch_multi_seam, slice_batch_surfaces, Aabb3,
    BatchSectionConfig, FlatBvh, SeamSectionSpec, SectionPolyline, SurfaceSectionInput, TinMesh,
    Vec2, Vec3,
};

fn build_plane_tin(
    e0: f64,
    n0: f64,
    width: f64,
    height: f64,
    z_fn: impl Fn(f64, f64) -> f64,
) -> (TinMesh, FlatBvh) {
    let vertices = vec![
        [e0, n0, z_fn(0.0, 0.0)],
        [e0 + width, n0, z_fn(width, 0.0)],
        [e0 + width, n0 + height, z_fn(width, height)],
        [e0, n0 + height, z_fn(0.0, height)],
    ];
    let pts: Vec<Vec3> = vertices.iter().copied().map(Vec3::from_array).collect();
    let mesh = TinMesh {
        vertices,
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        aabb: Aabb3::from_points(&pts).unwrap(),
        breakline_edges: Vec::new(),
    };
    let bvh = FlatBvh::build(&mesh);
    (mesh, bvh)
}

#[test]
fn batch_section_station_count_perpendicularity_and_include_end() {
    let baseline = SectionPolyline::from_line(Vec2::new(0.0, 0.0), Vec2::new(110.0, 0.0)).unwrap();

    // 110 m at 25 m interval -> 0, 25, 50, 75, 100 (5 stations)
    let cfg = BatchSectionConfig::symmetric(25.0, 60.0);
    let lines = generate_batch_section_lines(&baseline, &cfg).unwrap();
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0].id, "SEC_001");
    assert_eq!(lines[4].id, "SEC_005");
    assert!((lines[4].station_m - 100.0).abs() < 1e-12);

    for item in &lines {
        let verts = item.line.vertices();
        assert_eq!(verts.len(), 2);
        let dir = verts[1] - verts[0];
        assert!((dir.length() - 60.0).abs() < 1e-9);
        // Perpendicular to East-pointing baseline tangent (1, 0): cut runs North (+30) to South (-30).
        assert!(dir.dot(item.tangent).abs() < 1e-12);
        assert!((verts[0].y - 30.0).abs() < 1e-9);
        assert!((verts[1].y - (-30.0)).abs() < 1e-9);
    }

    // With include_end_station = true -> appends station 110 m (6 stations)
    let mut cfg_end = BatchSectionConfig::new(25.0, 20.0, 40.0);
    cfg_end.include_end_station = true;
    let lines_end = generate_batch_section_lines(&baseline, &cfg_end).unwrap();
    assert_eq!(lines_end.len(), 6);
    assert!((lines_end[5].station_m - 110.0).abs() < 1e-12);
    assert!((lines_end[5].line.total_length() - 60.0).abs() < 1e-9);
}

#[test]
fn batch_section_utm_invariance_and_multi_seam_accuracy() {
    let utm_e = 500_000.0;
    let utm_n = 9_800_000.0;

    // Inclined topo: z = 100 + 0.1*dx + 0.05*dy; flat pit_base = 80; seam roof = 92, floor = 88 (4 m thick).
    let (topo_local, topo_local_bvh) = build_plane_tin(0.0, 0.0, 200.0, 200.0, |dx, dy| {
        100.0 + 0.1 * dx + 0.05 * dy
    });
    let (topo_utm, topo_utm_bvh) = build_plane_tin(utm_e, utm_n, 200.0, 200.0, |dx, dy| {
        100.0 + 0.1 * dx + 0.05 * dy
    });
    let (base_utm, base_utm_bvh) = build_plane_tin(utm_e, utm_n, 200.0, 200.0, |_, _| 80.0);
    let (roof_utm, roof_utm_bvh) = build_plane_tin(utm_e, utm_n, 200.0, 200.0, |_, _| 92.0);
    let (floor_utm, floor_utm_bvh) = build_plane_tin(utm_e, utm_n, 200.0, 200.0, |_, _| 88.0);

    let baseline_local =
        SectionPolyline::from_line(Vec2::new(20.0, 100.0), Vec2::new(120.0, 100.0)).unwrap();
    let baseline_utm = SectionPolyline::from_line(
        Vec2::new(utm_e + 20.0, utm_n + 100.0),
        Vec2::new(utm_e + 120.0, utm_n + 100.0),
    )
    .unwrap();

    let cfg = BatchSectionConfig::symmetric(50.0, 80.0);
    let local_res = slice_batch_surfaces(
        &baseline_local,
        &cfg,
        &[SurfaceSectionInput {
            name: "TOPO",
            mesh: &topo_local,
            bvh: &topo_local_bvh,
        }],
    )
    .unwrap();
    let utm_res = slice_batch_multi_seam(
        &baseline_utm,
        &cfg,
        Some(("TOPO", &topo_utm, &topo_utm_bvh)),
        Some(("PIT_BASE", &base_utm, &base_utm_bvh)),
        &[SeamSectionSpec {
            name: "SEAM_A",
            roof: &roof_utm,
            roof_bvh: &roof_utm_bvh,
            floor: &floor_utm,
            floor_bvh: &floor_utm_bvh,
        }],
    )
    .unwrap();

    assert_eq!(local_res.len(), 3);
    assert_eq!(utm_res.len(), 3);

    for (loc, utm) in local_res.iter().zip(utm_res.iter()) {
        assert!((loc.section_line.station_m - utm.section_line.station_m).abs() < 1e-12);
        let lp = &loc.profiles[0];
        let up = &utm.profiles[0];
        assert!((lp.total_covered_length_m - 80.0).abs() < 1e-9);
        assert!((up.total_covered_length_m - 80.0).abs() < 1e-9);
        for c in [0.0, 20.0, 40.0, 60.0, 80.0] {
            let zl = lp.elevation_at(c).unwrap();
            let zu = up.elevation_at(c).unwrap();
            assert!(
                (zl - zu).abs() < 1e-9,
                "UTM drift at chainage {c}: {zl} vs {zu}"
            );
        }

        let ms = utm.multi_seam.as_ref().unwrap();
        assert_eq!(ms.seams.len(), 1);
        assert!((ms.seams[0].mean_thickness_m - 4.0).abs() < 1e-9);
        assert!((ms.seams[0].cross_sectional_area_m2 - 320.0).abs() < 1e-6);
    }
}

#[test]
fn batch_section_rejects_invalid_configs() {
    let baseline = SectionPolyline::from_line(Vec2::new(0.0, 0.0), Vec2::new(50.0, 0.0)).unwrap();

    assert!(
        generate_batch_section_lines(&baseline, &BatchSectionConfig::symmetric(0.0, 20.0)).is_err()
    );
    assert!(
        generate_batch_section_lines(&baseline, &BatchSectionConfig::symmetric(-5.0, 20.0))
            .is_err()
    );
    assert!(
        generate_batch_section_lines(&baseline, &BatchSectionConfig::symmetric(10.0, 0.0)).is_err()
    );

    let mut bad_start = BatchSectionConfig::symmetric(10.0, 20.0);
    bad_start.start_station_m = 60.0;
    assert!(generate_batch_section_lines(&baseline, &bad_start).is_err());
}
