//! Integration tests for Milestone A1 — Engine Analisa & Snap `f64` (`havex-geom`).
//!
//! Covers all analytical, edge-case, and large-UTM requirements from
//! `docs/specs/analyse-tools.md` §7.

#![allow(clippy::unwrap_used)]

use havex_geom::{
    intersect_ray_plane_z0, measure_point_to_point, measure_polyline,
    measure_surface_area_in_polygon, measure_surface_profile, slice_surface_with_bvh,
    BoundaryPolygon, FlatBvh, RawTriangleMesh, Ray3D, SectionPolyline, SlopeDirection, SnapIndex,
    SnapKind, TinMesh, Vec2, Vec3,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn utm(de: f64, dn: f64, z: f64) -> Vec3 {
    Vec3::new(UTM_E + de, UTM_N + dn, z)
}

fn build_tin(verts: Vec<[f64; 3]>, tris: Vec<[u32; 3]>) -> (TinMesh, FlatBvh) {
    let raw = RawTriangleMesh {
        vertices: verts.into_iter().map(Vec3::from_array).collect(),
        triangles: tris,
        layers: Vec::new(),
    };
    let mesh = TinMesh::from_raw_mesh(&raw, 1e-6, 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);
    (mesh, bvh)
}

fn build_plane_tin(
    e_min: f64,
    e_max: f64,
    n_min: f64,
    n_max: f64,
    z_fn: impl Fn(f64, f64) -> f64,
) -> (TinMesh, FlatBvh) {
    let verts = vec![
        [e_min, n_min, z_fn(e_min, n_min)],
        [e_max, n_min, z_fn(e_max, n_min)],
        [e_max, n_max, z_fn(e_max, n_max)],
        [e_min, n_max, z_fn(e_min, n_max)],
    ];
    let tris = vec![[0, 1, 2], [0, 2, 3]];
    build_tin(verts, tris)
}

#[test]
fn p2p_utm_cardinal_and_diagonal_bearings_dms_and_back_bearing() {
    let p1 = utm(0.0, 0.0, 100.0);

    let cases: &[(f64, f64, f64, f64, &str)] = &[
        (0.0, 100.0, 0.0, 180.0, "00°00'00\""),
        (100.0, 0.0, 90.0, 270.0, "90°00'00\""),
        (0.0, -100.0, 180.0, 0.0, "180°00'00\""),
        (-100.0, 0.0, 270.0, 90.0, "270°00'00\""),
        (100.0, 100.0, 45.0, 225.0, "45°00'00\""),
    ];

    for &(de, dn, expected_bearing, expected_back, expected_dms) in cases {
        let p2 = utm(de, dn, 100.0);
        let m = measure_point_to_point(p1, p2).unwrap();

        assert!((m.delta_e - de).abs() < 1e-9);
        assert!((m.delta_n - dn).abs() < 1e-9);
        assert!((m.delta_z).abs() < 1e-9);
        assert!((m.bearing_deg.unwrap() - expected_bearing).abs() < 1e-9);
        assert!((m.back_bearing_deg.unwrap() - expected_back).abs() < 1e-9);
        assert_eq!(m.bearing_dms.unwrap().to_string(), expected_dms);
        assert_eq!(m.slope_direction, SlopeDirection::Level);
        assert_eq!(m.slope_ratio, None);

        let expected_mid = utm(de * 0.5, dn * 0.5, 100.0);
        assert!((m.midpoint.x - expected_mid.x).abs() < 1e-9);
        assert!((m.midpoint.y - expected_mid.y).abs() < 1e-9);
        assert!((m.midpoint.z - expected_mid.z).abs() < 1e-9);
    }
}

#[test]
fn p2p_utm_grade_100_percent_vertical_and_identical_points() {
    let p1 = utm(0.0, 0.0, 50.0);

    // 100% upward grade => 45° slope angle, ratio 1:1
    let p_up = utm(100.0, 0.0, 150.0);
    let m_up = measure_point_to_point(p1, p_up).unwrap();
    assert!((m_up.distance_2d - 100.0).abs() < 1e-9);
    assert!((m_up.distance_3d - (100.0_f64 * 2.0_f64.sqrt())).abs() < 1e-9);
    assert!((m_up.grade_percent.unwrap() - 100.0).abs() < 1e-9);
    assert!((m_up.slope_angle_deg.unwrap() - 45.0).abs() < 1e-9);
    assert!((m_up.slope_ratio.unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(m_up.slope_direction, SlopeDirection::Up);

    // Downward -50% grade => ratio 1:2
    let p_down = utm(0.0, 100.0, 0.0);
    let m_down = measure_point_to_point(p1, p_down).unwrap();
    assert!((m_down.grade_percent.unwrap() - (-50.0)).abs() < 1e-9);
    assert!((m_down.slope_ratio.unwrap() - 2.0).abs() < 1e-9);
    assert_eq!(m_down.slope_direction, SlopeDirection::Down);

    // Purely vertical => grade None, bearing None, slope_angle = +90°
    let p_vert = utm(0.0, 0.0, 75.0);
    let m_vert = measure_point_to_point(p1, p_vert).unwrap();
    assert!(m_vert.distance_2d < 1e-12);
    assert!((m_vert.distance_3d - 25.0).abs() < 1e-9);
    assert_eq!(m_vert.bearing_deg, None);
    assert_eq!(m_vert.bearing_dms, None);
    assert_eq!(m_vert.back_bearing_deg, None);
    assert_eq!(m_vert.grade_percent, None);
    assert_eq!(m_vert.slope_ratio, None);
    assert!((m_vert.slope_angle_deg.unwrap() - 90.0).abs() < 1e-9);
    assert_eq!(m_vert.slope_direction, SlopeDirection::Up);

    // Identical points
    let m_same = measure_point_to_point(p1, p1).unwrap();
    assert_eq!(m_same.distance_2d, 0.0);
    assert_eq!(m_same.distance_3d, 0.0);
    assert_eq!(m_same.bearing_deg, None);
    assert_eq!(m_same.grade_percent, None);
    assert_eq!(m_same.slope_ratio, None);
    assert_eq!(m_same.slope_angle_deg, None);
    assert_eq!(m_same.slope_direction, SlopeDirection::Level);
}

#[test]
fn polyline_utm_square_concave_cw_ccw_duplicates_and_under_3_points() {
    // 100x100 m square in UTM (CCW)
    let sq_ccw = vec![
        utm(0.0, 0.0, 10.0),
        utm(100.0, 0.0, 20.0),
        utm(100.0, 100.0, 30.0),
        utm(0.0, 100.0, 15.0),
    ];
    let m_ccw = measure_polyline(&sq_ccw, true).unwrap();
    assert_eq!(m_ccw.point_count, 4);
    assert_eq!(m_ccw.segments.len(), 4);
    assert!((m_ccw.perimeter_2d.unwrap() - 400.0).abs() < 1e-9);
    assert!((m_ccw.plan_area_m2.unwrap() - 10_000.0).abs() < 1e-6);
    assert!((m_ccw.z_min - 10.0).abs() < 1e-9);
    assert!((m_ccw.z_max - 30.0).abs() < 1e-9);
    let c_ccw = m_ccw.plan_centroid.unwrap();
    assert!((c_ccw.x - (UTM_E + 50.0)).abs() < 1e-9);
    assert!((c_ccw.y - (UTM_N + 50.0)).abs() < 1e-9);

    // Same square in CW order => identical positive area & centroid
    let sq_cw: Vec<Vec3> = sq_ccw.iter().copied().rev().collect();
    let m_cw = measure_polyline(&sq_cw, true).unwrap();
    assert!((m_cw.plan_area_m2.unwrap() - m_ccw.plan_area_m2.unwrap()).abs() < 1e-9);
    let c_cw = m_cw.plan_centroid.unwrap();
    assert!((c_cw.x - c_ccw.x).abs() < 1e-9);
    assert!((c_cw.y - c_ccw.y).abs() < 1e-9);

    // Concave L-shape: 100x100 minus 50x50 top-right corner => area = 7500 m²
    // Analytical centroid: ((100*100*(50,50) - 50*50*(75,75)) / 7500) = (41.6666..., 41.6666...)
    let l_shape = vec![
        utm(0.0, 0.0, 0.0),
        utm(100.0, 0.0, 0.0),
        utm(100.0, 50.0, 0.0),
        utm(50.0, 50.0, 0.0),
        utm(50.0, 100.0, 0.0),
        utm(0.0, 100.0, 0.0),
    ];
    let m_l = measure_polyline(&l_shape, true).unwrap();
    assert!((m_l.plan_area_m2.unwrap() - 7_500.0).abs() < 1e-6);
    let c_l = m_l.plan_centroid.unwrap();
    assert!((c_l.x - (UTM_E + 125.0 / 3.0)).abs() < 1e-6);
    assert!((c_l.y - (UTM_N + 125.0 / 3.0)).abs() < 1e-6);

    // Consecutive duplicates + repeated closing vertex are stripped
    let with_dups = vec![
        utm(0.0, 0.0, 10.0),
        utm(0.0, 0.0, 10.0),
        utm(100.0, 0.0, 20.0),
        utm(100.0, 100.0, 30.0),
        utm(100.0, 100.0, 30.0),
        utm(0.0, 100.0, 15.0),
        utm(0.0, 0.0, 10.0),
    ];
    let m_dups = measure_polyline(&with_dups, true).unwrap();
    assert_eq!(m_dups.point_count, 4);
    assert!((m_dups.plan_area_m2.unwrap() - 10_000.0).abs() < 1e-6);
    assert!((m_dups.perimeter_2d.unwrap() - 400.0).abs() < 1e-9);

    // < 3 unique points => no area, no centroid, no perimeter
    let two_pts_with_dup = vec![
        utm(0.0, 0.0, 10.0),
        utm(50.0, 0.0, 15.0),
        utm(50.0, 0.0, 15.0),
    ];
    let m_two = measure_polyline(&two_pts_with_dup, true).unwrap();
    assert_eq!(m_two.point_count, 2);
    assert_eq!(m_two.plan_area_m2, None);
    assert_eq!(m_two.plan_centroid, None);
    assert_eq!(m_two.perimeter_2d, None);

    let one_pt = vec![utm(0.0, 0.0, 10.0)];
    let m_one = measure_polyline(&one_pt, true).unwrap();
    assert_eq!(m_one.point_count, 1);
    assert_eq!(m_one.plan_area_m2, None);
    assert_eq!(m_one.segments.len(), 0);
}

#[test]
fn surface_area_in_polygon_inclined_plane_matches_plan_div_cos_theta() {
    let theta_deg = 30.0_f64;
    let theta = theta_deg.to_radians();
    let slope = theta.tan();

    // Plane Z = 100 + slope * (E - UTM_E), covering 200x200 m in UTM
    let (mesh, bvh) = build_plane_tin(
        UTM_E - 50.0,
        UTM_E + 150.0,
        UTM_N - 50.0,
        UTM_N + 150.0,
        |e, _n| 100.0 + slope * (e - UTM_E),
    );

    // 100x100 m polygon inside the TIN
    let poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E, UTM_N),
            Vec2::new(UTM_E + 100.0, UTM_N),
            Vec2::new(UTM_E + 100.0, UTM_N + 100.0),
            Vec2::new(UTM_E, UTM_N + 100.0),
        ],
        holes: Vec::new(),
    };

    let res = measure_surface_area_in_polygon(&mesh, &bvh, &poly).unwrap();
    let expected_plan = 10_000.0;
    let expected_surface = expected_plan / theta.cos();

    assert!((res.covered_plan_area_2d_m2 - expected_plan).abs() < 1e-6);
    assert!((res.surface_area_3d_m2 - expected_surface).abs() < 1e-6);
    assert!(res.clipped_triangle_count >= 2);

    // Disjoint polygon outside the TIN => zero area, no error
    let outside = BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 500.0, UTM_N + 500.0),
            Vec2::new(UTM_E + 600.0, UTM_N + 500.0),
            Vec2::new(UTM_E + 600.0, UTM_N + 600.0),
            Vec2::new(UTM_E + 500.0, UTM_N + 600.0),
        ],
        holes: Vec::new(),
    };
    let res_out = measure_surface_area_in_polygon(&mesh, &bvh, &outside).unwrap();
    assert_eq!(res_out.surface_area_3d_m2, 0.0);
    assert_eq!(res_out.clipped_triangle_count, 0);
}

#[test]
fn surface_profile_inclined_plane_gap_coverage_and_two_slope_ramp() {
    // 1. Uniform inclined plane (grade 10% along +E): surface 3D length == straight 3D distance
    let (plane, bvh_plane) = build_plane_tin(
        UTM_E - 10.0,
        UTM_E + 110.0,
        UTM_N - 10.0,
        UTM_N + 10.0,
        |e, _n| 100.0 + 0.10 * (e - UTM_E),
    );
    let line = SectionPolyline::from_line(Vec2::new(UTM_E, UTM_N), Vec2::new(UTM_E + 100.0, UTM_N))
        .unwrap();
    let prof = slice_surface_with_bvh("plane", &plane, &bvh_plane, &line);
    let pm = measure_surface_profile(&prof, line.total_length(), 10.0).unwrap();

    let expected_3d = 100.0_f64.hypot(10.0);
    assert!((pm.surface_length_3d_m - expected_3d).abs() < 1e-6);
    assert!((pm.coverage_percent - 100.0).abs() < 1e-6);
    assert!((pm.min_grade.unwrap().grade_percent - 10.0).abs() < 1e-6);
    assert!((pm.max_grade.unwrap().grade_percent - 10.0).abs() < 1e-6);
    assert!(pm.grade_exceedances.is_empty());

    // 2. TIN with a gap: two disjoint patches [0..40] and [60..100] along E => coverage 80%
    let gap_verts = vec![
        [UTM_E, UTM_N - 10.0, 50.0],
        [UTM_E + 40.0, UTM_N - 10.0, 50.0],
        [UTM_E + 40.0, UTM_N + 10.0, 50.0],
        [UTM_E, UTM_N + 10.0, 50.0],
        [UTM_E + 60.0, UTM_N - 10.0, 50.0],
        [UTM_E + 100.0, UTM_N - 10.0, 50.0],
        [UTM_E + 100.0, UTM_N + 10.0, 50.0],
        [UTM_E + 60.0, UTM_N + 10.0, 50.0],
    ];
    let gap_tris = vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]];
    let (gap_mesh, gap_bvh) = build_tin(gap_verts, gap_tris);
    let gap_prof = slice_surface_with_bvh("gap", &gap_mesh, &gap_bvh, &line);
    let gap_m = measure_surface_profile(&gap_prof, line.total_length(), 10.0).unwrap();
    assert!(gap_m.coverage_percent < 100.0);
    assert!((gap_m.coverage_percent - 80.0).abs() < 1e-6);
    assert!((gap_m.surface_length_3d_m - 80.0).abs() < 1e-6);

    // 3. Two-slope ramp: [0..50] at 5% grade (Z: 100 -> 102.5), [50..100] at 15% grade (Z: 102.5 -> 110.0)
    // Threshold = 10% => exceedance range must be exact [50.0, 100.0], plan length = 50.0 m.
    let ramp_verts = vec![
        [UTM_E, UTM_N - 10.0, 100.0],
        [UTM_E + 50.0, UTM_N - 10.0, 102.5],
        [UTM_E + 50.0, UTM_N + 10.0, 102.5],
        [UTM_E, UTM_N + 10.0, 100.0],
        [UTM_E + 100.0, UTM_N - 10.0, 110.0],
        [UTM_E + 100.0, UTM_N + 10.0, 110.0],
    ];
    let ramp_tris = vec![[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]];
    let (ramp_mesh, ramp_bvh) = build_tin(ramp_verts, ramp_tris);
    let ramp_prof = slice_surface_with_bvh("ramp", &ramp_mesh, &ramp_bvh, &line);
    let ramp_m = measure_surface_profile(&ramp_prof, line.total_length(), 10.0).unwrap();

    assert!((ramp_m.min_grade.unwrap().grade_percent - 5.0).abs() < 1e-6);
    assert!((ramp_m.max_grade.unwrap().grade_percent - 15.0).abs() < 1e-6);
    assert_eq!(ramp_m.grade_exceedances.len(), 1);
    let exc = ramp_m.grade_exceedances[0];
    assert!((exc.start_chainage - 50.0).abs() < 1e-6);
    assert!((exc.end_chainage - 100.0).abs() < 1e-6);
    assert!((exc.plan_length_m - 50.0).abs() < 1e-6);
    assert!((exc.peak_abs_grade_percent - 15.0).abs() < 1e-6);
}

#[test]
fn snap_vertex_radius_nearest_wins_and_segment_z_interpolation_utm() {
    let v_near = utm(10.0, 20.0, 100.0);
    let v_far = utm(10.8, 20.0, 100.0);
    let seg_a = utm(50.0, 50.0, 100.0);
    let seg_b = utm(90.0, 50.0, 120.0); // ΔE = 40 m, ΔZ = +20 m => at E+60 (u=0.25), Z = 105.0

    let poly = [seg_a, seg_b];
    let idx = SnapIndex::build(&[v_near, v_far], &[(&poly, false)]).unwrap();

    // Vertical ray looking down at (10.2, 20.0) from Z = 250
    let ray_near = Ray3D::new(utm(10.2, 20.0, 250.0), Vec3::new(0.0, 0.0, -1.0)).unwrap();

    // Outside radius (0.1 m < 0.2 m) => None
    assert!(idx.query_nearest_vertex(ray_near, 0.1).unwrap().is_none());

    // Inside radius (1.0 m covers both v_near @ 0.2 m and v_far @ 0.6 m) => v_near wins
    let hit_v = idx.query_nearest_vertex(ray_near, 1.0).unwrap().unwrap();
    assert_eq!(hit_v.kind, SnapKind::Vertex);
    assert_eq!(hit_v.position, v_near);
    assert!((hit_v.perp_distance - 0.2).abs() < 1e-9);
    assert_eq!(hit_v.segment_t, None);

    // Segment snap: ray at E+60, N+50.3 looking straight down (0.3 m offset from segment)
    let ray_seg = Ray3D::new(utm(60.0, 50.3, 300.0), Vec3::new(0.0, 0.0, -1.0)).unwrap();
    assert!(idx.query_nearest_segment(ray_seg, 0.2).unwrap().is_none());

    let hit_s = idx.query_nearest_segment(ray_seg, 0.5).unwrap().unwrap();
    assert_eq!(hit_s.kind, SnapKind::Segment);
    assert!((hit_s.segment_t.unwrap() - 0.25).abs() < 1e-9);
    // Precision < 1 mm (1e-3 m) on large UTM coordinates
    assert!((hit_s.position.x - (UTM_E + 60.0)).abs() < 1e-6);
    assert!((hit_s.position.y - (UTM_N + 50.0)).abs() < 1e-6);
    assert!((hit_s.position.z - 105.0).abs() < 1e-6);
    assert!((hit_s.perp_distance - 0.3).abs() < 1e-6);
}

#[test]
fn snap_ray_plane_z0_utm_precision_and_parallel_none() {
    // Oblique ray from UTM (500000, 9800000, 200) with direction (1, 2, -2)
    // Hits Z = 0 at t_unnorm = 100 => E = 500100, N = 9800200, Z = 0
    let ray = Ray3D::new(utm(0.0, 0.0, 200.0), Vec3::new(1.0, 2.0, -2.0)).unwrap();
    let hit = intersect_ray_plane_z0(ray).unwrap().unwrap();
    assert!((hit.x - (UTM_E + 100.0)).abs() < 1e-6);
    assert!((hit.y - (UTM_N + 200.0)).abs() < 1e-6);
    assert_eq!(hit.z, 0.0);

    // Horizontal ray parallel to Z = 0 => None
    let ray_parallel = Ray3D::new(utm(0.0, 0.0, 50.0), Vec3::new(1.0, 0.5, 0.0)).unwrap();
    assert_eq!(intersect_ray_plane_z0(ray_parallel).unwrap(), None);

    // Ray pointing away from Z = 0 (upward from Z = 50) => None
    let ray_away = Ray3D::new(utm(0.0, 0.0, 50.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
    assert_eq!(intersect_ray_plane_z0(ray_away).unwrap(), None);
}

#[test]
fn polyline_interior_angles_open_closed_and_3d_utm() {
    // 2 points -> no interior angles
    let two = measure_polyline(&[utm(0.0, 0.0, 10.0), utm(10.0, 0.0, 10.0)], false).unwrap();
    assert!(two.vertex_angles.is_empty());

    // Open 90-degree L-shape at large UTM
    let l_pts = [
        utm(0.0, 0.0, 10.0),
        utm(10.0, 0.0, 10.0),
        utm(10.0, 10.0, 10.0),
    ];
    let open = measure_polyline(&l_pts, false).unwrap();
    assert_eq!(open.vertex_angles.len(), 1);
    assert_eq!(open.vertex_angles[0].vertex_index, 1);
    assert!((open.vertex_angles[0].angle_2d_deg.unwrap() - 90.0).abs() < 1e-9);
    assert!((open.vertex_angles[0].angle_3d_deg.unwrap() - 90.0).abs() < 1e-9);

    // Closed square -> 4 interior angles all 90 deg
    let sq = [
        utm(0.0, 0.0, 10.0),
        utm(20.0, 0.0, 10.0),
        utm(20.0, 20.0, 10.0),
        utm(0.0, 20.0, 10.0),
    ];
    let closed = measure_polyline(&sq, true).unwrap();
    assert_eq!(closed.vertex_angles.len(), 4);
    for va in &closed.vertex_angles {
        assert!((va.angle_2d_deg.unwrap() - 90.0).abs() < 1e-9);
        assert!((va.angle_3d_deg.unwrap() - 90.0).abs() < 1e-9);
    }

    // 3D sloped corner: incoming (10,0,0)->(0,0,0) = (-10,0,0); outgoing (0,0,0)->(0,10,10) = (0,10,10)
    // Dot = 0 -> both 2D and 3D are 90 deg; now test (0,0,0)->(10,0,10)->(10,10,0):
    // u = (-10, 0, -10), w = (0, 10, -10) -> dot3 = 100, |u|=sqrt(200), |w|=sqrt(200) -> cos = 0.5 -> 60 deg
    let sloped = [
        utm(0.0, 0.0, 0.0),
        utm(10.0, 0.0, 10.0),
        utm(10.0, 10.0, 0.0),
    ];
    let m3d = measure_polyline(&sloped, false).unwrap();
    assert_eq!(m3d.vertex_angles.len(), 1);
    assert!((m3d.vertex_angles[0].angle_2d_deg.unwrap() - 90.0).abs() < 1e-9);
    assert!((m3d.vertex_angles[0].angle_3d_deg.unwrap() - 60.0).abs() < 1e-9);
}

#[test]
fn element_statistics_sloped_polygon_areas_and_duplicates_utm() {
    use havex_geom::compute_element_statistics;

    // 10m x 10m rectangle tilted 45 deg (z = 100 + dx), plus one consecutive duplicate at vertex #2.
    let verts = [
        utm(0.0, 0.0, 100.0),
        utm(10.0, 0.0, 110.0),
        utm(10.0, 0.0002, 110.0), // consecutive duplicate within 1 mm, still on the 45-deg plane
        utm(10.0, 10.0, 110.0),
        utm(0.0, 10.0, 100.0),
    ];

    // View straight down -> Area View == Area Plan == 100.0
    let stats_top =
        compute_element_statistics(&verts, true, Some(Vec3::new(0.0, 0.0, -1.0)), 0.001).unwrap();
    assert_eq!(stats_top.vertex_count, 5);
    assert!(stats_top.closed);
    assert!((stats_top.area_plan_m2.unwrap() - 100.0).abs() < 1e-6);
    assert!((stats_top.area_view_m2.unwrap() - 100.0).abs() < 1e-6);
    assert!((stats_top.area_in_plane_m2.unwrap() - 100.0 * 2.0_f64.sqrt()).abs() < 1e-6);

    let c = stats_top.weighted_centre.unwrap();
    assert!((c.x - (UTM_E + 5.0)).abs() < 1e-6);
    assert!((c.y - (UTM_N + 5.0)).abs() < 1e-6);
    assert!((c.z - 105.0).abs() < 1e-6);

    assert_eq!(stats_top.duplicates.len(), 1);
    assert_eq!(stats_top.duplicates[0].vertex_index, 3);
    assert_eq!(stats_top.duplicates[0].matches_vertex, 2);
    assert!(stats_top.duplicates[0].consecutive);

    // View along plane normal (-1, 0, 1) -> Area View == Area in Plane == 100*sqrt(2)
    let stats_normal =
        compute_element_statistics(&verts, true, Some(Vec3::new(-1.0, 0.0, 1.0)), 0.001).unwrap();
    assert!((stats_normal.area_view_m2.unwrap() - 100.0 * 2.0_f64.sqrt()).abs() < 1e-6);

    // Closed ring with explicit closing duplicate [A, B, C, A] must not double-count A in X/Y/Z average
    let ring = [
        utm(0.0, 0.0, 10.0),
        utm(30.0, 0.0, 40.0),
        utm(0.0, 30.0, 70.0),
        utm(0.0, 0.0, 10.0),
    ];
    let ring_stats = compute_element_statistics(&ring, true, None, 0.001).unwrap();
    assert!((ring_stats.x.unwrap().average - (UTM_E + 10.0)).abs() < 1e-9);
    assert!((ring_stats.y.unwrap().average - (UTM_N + 10.0)).abs() < 1e-9);
    assert!((ring_stats.z.unwrap().average - 40.0).abs() < 1e-9);
    assert!(ring_stats.duplicates.is_empty());
}
