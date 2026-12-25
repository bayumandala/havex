#![allow(clippy::unwrap_used)]

use havex_geom::{
    break_polyline_at, break_polyline_between, circular_array, connect_polylines,
    continue_polyline, linear_array, rotate_xy_point, rotate_xy_points, scale_point, scale_points,
    subdivide_polyline, translate_point, translate_points, ConnectEndpoints, GeomError,
    PolylineEnd, SubdivideMode, Vec3,
};

const UTM_BASE: Vec3 = Vec3::new(500_000.0, 9_800_000.0, 125.0);
const EPS: f64 = 1e-9;

fn assert_vec3_near(actual: Vec3, expected: Vec3, tol: f64) {
    let dx = (actual.x - expected.x).abs();
    let dy = (actual.y - expected.y).abs();
    let dz = (actual.z - expected.z).abs();
    assert!(
        dx <= tol && dy <= tol && dz <= tol,
        "vec3 mismatch: actual={actual:?}, expected={expected:?}, diff=({dx:e}, {dy:e}, {dz:e}), tol={tol:e}"
    );
}

#[test]
fn affine_transforms_utm_analytical() {
    let p = Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y + 5.0, UTM_BASE.z + 12.5);

    // Translate single and slice
    let delta = Vec3::new(-3.25, 7.5, 2.0);
    let tp = translate_point(p, delta).unwrap();
    assert_vec3_near(
        tp,
        Vec3::new(UTM_BASE.x + 6.75, UTM_BASE.y + 12.5, UTM_BASE.z + 14.5),
        EPS,
    );
    let tps = translate_points(&[UTM_BASE, p], delta).unwrap();
    assert_vec3_near(tps[0], UTM_BASE + delta, EPS);
    assert_vec3_near(tps[1], tp, EPS);

    // Rotate 90° CCW in XY: (10, 5) -> (-5, 10), Z unchanged
    let r90 = rotate_xy_point(p, UTM_BASE, 90.0).unwrap();
    assert_vec3_near(
        r90,
        Vec3::new(UTM_BASE.x - 5.0, UTM_BASE.y + 10.0, p.z),
        EPS,
    );

    // Rotate 180° CCW in XY: (10, 5) -> (-10, -5), Z unchanged
    let r180 = rotate_xy_point(p, UTM_BASE, 180.0).unwrap();
    assert_vec3_near(
        r180,
        Vec3::new(UTM_BASE.x - 10.0, UTM_BASE.y - 5.0, p.z),
        EPS,
    );

    // Rotate slice
    let r_slice = rotate_xy_points(&[UTM_BASE, p], UTM_BASE, 90.0).unwrap();
    assert_vec3_near(r_slice[0], UTM_BASE, EPS);
    assert_vec3_near(r_slice[1], r90, EPS);

    // Scale XY = 2.5, Z = 0.5 relative to UTM_BASE
    let sp = scale_point(p, UTM_BASE, 2.5, 0.5).unwrap();
    assert_vec3_near(
        sp,
        Vec3::new(UTM_BASE.x + 25.0, UTM_BASE.y + 12.5, UTM_BASE.z + 6.25),
        EPS,
    );

    // Scale slice with separate Z = 1.0 (Z unchanged) and Z = 0.0 (flatten to base.z)
    let sp_slice = scale_points(&[UTM_BASE, p], UTM_BASE, 2.0, 1.0).unwrap();
    assert_vec3_near(sp_slice[0], UTM_BASE, EPS);
    assert_vec3_near(
        sp_slice[1],
        Vec3::new(UTM_BASE.x + 20.0, UTM_BASE.y + 10.0, p.z),
        EPS,
    );

    let sp_flat = scale_point(p, UTM_BASE, 1.5, 0.0).unwrap();
    assert_vec3_near(
        sp_flat,
        Vec3::new(UTM_BASE.x + 15.0, UTM_BASE.y + 7.5, UTM_BASE.z),
        EPS,
    );
}

#[test]
fn linear_array_utm() {
    let seg = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 4.0, UTM_BASE.y + 2.0, 105.0),
    ];
    let step = Vec3::new(10.0, -5.0, 1.5);
    let copies = linear_array(&seg, step, 3).unwrap();
    assert_eq!(copies.len(), 3);

    for (idx, copy) in copies.iter().enumerate() {
        let k = (idx + 1) as f64;
        assert_eq!(copy.len(), 2);
        assert_vec3_near(copy[0], seg[0] + step.scale(k), EPS);
        assert_vec3_near(copy[1], seg[1] + step.scale(k), EPS);
    }
}

#[test]
fn circular_array_n6_utm_rotate_and_preserve_orientation() {
    let center = UTM_BASE;
    // A horizontal segment centered at (center.x + 10, center.y) of length 4 along +X.
    let seg = [
        Vec3::new(center.x + 8.0, center.y, 120.0),
        Vec3::new(center.x + 12.0, center.y, 124.0),
    ];

    // 1) rotate_elements = true, full 360° with N = 6 (step = 60°)
    let rotated = circular_array(&seg, center, 6, 360.0, true).unwrap();
    assert_eq!(rotated.len(), 6);
    for (k, copy) in rotated.iter().enumerate() {
        let theta = ((k as f64) * 60.0).to_radians();
        let (sin_t, cos_t) = theta.sin_cos();

        let exp0 = Vec3::new(center.x + 8.0 * cos_t, center.y + 8.0 * sin_t, 120.0);
        let exp1 = Vec3::new(center.x + 12.0 * cos_t, center.y + 12.0 * sin_t, 124.0);
        assert_vec3_near(copy[0], exp0, EPS);
        assert_vec3_near(copy[1], exp1, EPS);

        // Element direction vector angle equals k * 60°
        let dir_x = copy[1].x - copy[0].x;
        let dir_y = copy[1].y - copy[0].y;
        assert!((dir_x - 4.0 * cos_t).abs() <= EPS);
        assert!((dir_y - 4.0 * sin_t).abs() <= EPS);
    }

    // 2) rotate_elements = false, full 360° with N = 6: centroid orbits at R = 10,
    //    element stays oriented strictly along +X (dx = 4, dy = 0).
    let translated = circular_array(&seg, center, 6, 360.0, false).unwrap();
    assert_eq!(translated.len(), 6);
    for (k, copy) in translated.iter().enumerate() {
        let theta = ((k as f64) * 60.0).to_radians();
        let (sin_t, cos_t) = theta.sin_cos();

        let cx = 0.5 * (copy[0].x + copy[1].x);
        let cy = 0.5 * (copy[0].y + copy[1].y);
        assert!((cx - (center.x + 10.0 * cos_t)).abs() <= EPS);
        assert!((cy - (center.y + 10.0 * sin_t)).abs() <= EPS);

        // Orientation preserved: vector from copy[0] to copy[1] is still (4, 0, 4)
        assert!((copy[1].x - copy[0].x - 4.0).abs() <= EPS);
        assert!((copy[1].y - copy[0].y).abs() <= EPS);
        assert!((copy[0].z - 120.0).abs() <= EPS);
        assert!((copy[1].z - 124.0).abs() <= EPS);
    }

    // 3) Partial arc: 180° with N = 3 -> 0°, 90°, 180°
    let partial = circular_array(
        &[Vec3::new(center.x + 10.0, center.y, 100.0)],
        center,
        3,
        180.0,
        true,
    )
    .unwrap();
    assert_eq!(partial.len(), 3);
    assert_vec3_near(
        partial[0][0],
        Vec3::new(center.x + 10.0, center.y, 100.0),
        EPS,
    );
    assert_vec3_near(
        partial[1][0],
        Vec3::new(center.x, center.y + 10.0, 100.0),
        EPS,
    );
    assert_vec3_near(
        partial[2][0],
        Vec3::new(center.x - 10.0, center.y, 100.0),
        EPS,
    );

    // 4) Partial arc with count == 1 -> angle 0°
    let single = circular_array(
        &[Vec3::new(center.x + 10.0, center.y, 100.0)],
        center,
        1,
        90.0,
        true,
    )
    .unwrap();
    assert_eq!(single.len(), 1);
    assert_vec3_near(
        single[0][0],
        Vec3::new(center.x + 10.0, center.y, 100.0),
        EPS,
    );
}

#[test]
fn subdivide_polyline_max_length_and_segments_open_and_closed() {
    // Open sloped polyline in UTM: seg0 length = 5 (3-4-0 -> 5, plus dz = 0), seg1 length = 10 (6, 0, 8 -> 3D len = 10)
    let open = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 3.0, UTM_BASE.y + 4.0, 100.0),
        Vec3::new(UTM_BASE.x + 9.0, UTM_BASE.y + 4.0, 108.0),
    ];

    // MaxLength(3.0): seg0 (len 5) -> 2 parts (2.5 each), seg1 (len 10) -> 4 parts (2.5 each)
    let sub_max = subdivide_polyline(&open, false, SubdivideMode::MaxLength(3.0)).unwrap();
    assert_eq!(sub_max.len(), 1 + 2 + 4);
    for w in sub_max.windows(2) {
        let len_3d = (w[1] - w[0]).length();
        assert!(len_3d <= 3.0 + EPS, "segment length {len_3d} exceeded 3.0");
    }
    // Check linear Z interpolation along seg1 (indices 2..=6)
    for k in 0..=4 {
        let expected_z = 100.0 + 8.0 * (k as f64) / 4.0;
        assert!((sub_max[2 + k].z - expected_z).abs() <= EPS);
    }

    // SegmentsPerEdge(3) open: 2 edges * 3 + 1 = 7 vertices
    let sub_n = subdivide_polyline(&open, false, SubdivideMode::SegmentsPerEdge(3)).unwrap();
    assert_eq!(sub_n.len(), 7);
    assert_vec3_near(sub_n[0], open[0], EPS);
    assert_vec3_near(sub_n[3], open[1], EPS);
    assert_vec3_near(sub_n[6], open[2], EPS);
    assert!((sub_n[4].z - (100.0 + 8.0 / 3.0)).abs() <= EPS);
    assert!((sub_n[5].z - (100.0 + 16.0 / 3.0)).abs() <= EPS);

    // Closed triangle in UTM: 3 edges * 2 = 6 vertices (no duplicate first vertex)
    let tri = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, 110.0),
        Vec3::new(UTM_BASE.x, UTM_BASE.y + 10.0, 120.0),
    ];
    let sub_closed_n = subdivide_polyline(&tri, true, SubdivideMode::SegmentsPerEdge(2)).unwrap();
    assert_eq!(sub_closed_n.len(), 6);
    assert_vec3_near(sub_closed_n[0], tri[0], EPS);
    assert_vec3_near(
        sub_closed_n[1],
        Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, 105.0),
        EPS,
    );
    assert_vec3_near(sub_closed_n[2], tri[1], EPS);
    assert_vec3_near(
        sub_closed_n[3],
        Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y + 5.0, 115.0),
        EPS,
    );
    assert_vec3_near(sub_closed_n[4], tri[2], EPS);
    assert_vec3_near(
        sub_closed_n[5],
        Vec3::new(UTM_BASE.x, UTM_BASE.y + 5.0, 110.0),
        EPS,
    );

    // Closed MaxLength(4.0): every edge including closing edge <= 4.0
    let sub_closed_max = subdivide_polyline(&tri, true, SubdivideMode::MaxLength(4.0)).unwrap();
    for i in 0..sub_closed_max.len() {
        let a = sub_closed_max[i];
        let b = sub_closed_max[(i + 1) % sub_closed_max.len()];
        let len_3d = (b - a).length();
        assert!(len_3d <= 4.0 + EPS, "closed segment {i} len {len_3d} > 4.0");
    }
}

#[test]
fn break_polyline_at_open_and_closed() {
    let open = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, 110.0),
        Vec3::new(UTM_BASE.x + 20.0, UTM_BASE.y, 130.0),
    ];

    // 1) Open mid-segment (offset off-line in Y to verify XY projection + linear Z)
    let parts = break_polyline_at(
        &open,
        false,
        Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y + 3.0, 999.0),
    )
    .unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].len(), 2);
    assert_eq!(parts[1].len(), 3);
    let mid = Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, 105.0);
    assert_vec3_near(parts[0][0], open[0], EPS);
    assert_vec3_near(parts[0][1], mid, EPS);
    assert_vec3_near(parts[1][0], mid, EPS);
    assert_vec3_near(parts[1][1], open[1], EPS);
    assert_vec3_near(parts[1][2], open[2], EPS);

    // 2) Open at interior vertex (no duplicate vertex)
    let parts_v = break_polyline_at(&open, false, open[1]).unwrap();
    assert_eq!(parts_v.len(), 2);
    assert_eq!(parts_v[0].len(), 2);
    assert_eq!(parts_v[1].len(), 2);
    assert_vec3_near(parts_v[0][0], open[0], EPS);
    assert_vec3_near(parts_v[0][1], open[1], EPS);
    assert_vec3_near(parts_v[1][0], open[1], EPS);
    assert_vec3_near(parts_v[1][1], open[2], EPS);

    // 3) Closed square -> 1 open polyline starting & ending at break point
    let sq = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, 110.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y + 10.0, 120.0),
        Vec3::new(UTM_BASE.x, UTM_BASE.y + 10.0, 130.0),
    ];
    let opened = break_polyline_at(
        &sq,
        true,
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y + 5.0, 0.0),
    )
    .unwrap();
    assert_eq!(opened.len(), 1);
    let expected_mid = Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y + 5.0, 115.0);
    assert_eq!(opened[0].len(), 6);
    assert_vec3_near(opened[0][0], expected_mid, EPS);
    assert_vec3_near(opened[0][1], sq[2], EPS);
    assert_vec3_near(opened[0][2], sq[3], EPS);
    assert_vec3_near(opened[0][3], sq[0], EPS);
    assert_vec3_near(opened[0][4], sq[1], EPS);
    assert_vec3_near(opened[0][5], expected_mid, EPS);
}

#[test]
fn break_polyline_between_open_and_closed() {
    let open = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, 110.0),
        Vec3::new(UTM_BASE.x + 20.0, UTM_BASE.y, 120.0),
    ];

    // 1) Open -> 2 parts (pass points in reverse order to verify chainage ordering)
    let two = break_polyline_between(
        &open,
        false,
        Vec3::new(UTM_BASE.x + 15.0, UTM_BASE.y + 1.0, 0.0),
        Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y - 1.0, 0.0),
    )
    .unwrap();
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].len(), 2);
    assert_eq!(two[1].len(), 2);
    assert_vec3_near(two[0][0], open[0], EPS);
    assert_vec3_near(
        two[0][1],
        Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, 105.0),
        EPS,
    );
    assert_vec3_near(
        two[1][0],
        Vec3::new(UTM_BASE.x + 15.0, UTM_BASE.y, 115.0),
        EPS,
    );
    assert_vec3_near(two[1][1], open[2], EPS);

    // 2) Open -> 1 part when one end is removed
    let one = break_polyline_between(
        &open,
        false,
        open[0],
        Vec3::new(UTM_BASE.x + 12.0, UTM_BASE.y, 0.0),
    )
    .unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].len(), 2);
    assert_vec3_near(
        one[0][0],
        Vec3::new(UTM_BASE.x + 12.0, UTM_BASE.y, 112.0),
        EPS,
    );
    assert_vec3_near(one[0][1], open[2], EPS);

    // 3) Open -> 0 parts when entire polyline is removed
    let zero = break_polyline_between(&open, false, open[0], open[2]).unwrap();
    assert!(zero.is_empty());

    // 4) Closed square -> removes shorter arc (length 10), keeps longer arc (length 30)
    let sq = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, 110.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y + 10.0, 120.0),
        Vec3::new(UTM_BASE.x, UTM_BASE.y + 10.0, 130.0),
    ];
    let closed_res = break_polyline_between(
        &sq,
        true,
        Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, 0.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y + 5.0, 0.0),
    )
    .unwrap();
    assert_eq!(closed_res.len(), 1);
    let arc = &closed_res[0];
    assert_eq!(arc.len(), 5);
    assert_vec3_near(
        arc[0],
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y + 5.0, 115.0),
        EPS,
    );
    assert_vec3_near(arc[1], sq[2], EPS);
    assert_vec3_near(arc[2], sq[3], EPS);
    assert_vec3_near(arc[3], sq[0], EPS);
    assert_vec3_near(arc[4], Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, 105.0), EPS);
}

#[test]
fn connect_and_continue_polylines() {
    let a = [
        Vec3::new(UTM_BASE.x, UTM_BASE.y, 100.0),
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, 101.0),
    ];
    let b = [
        Vec3::new(UTM_BASE.x + 12.0, UTM_BASE.y, 102.0),
        Vec3::new(UTM_BASE.x + 22.0, UTM_BASE.y, 103.0),
    ];

    // AutoNearest: End -> Start (no reversal)
    let c_es = connect_polylines(&a, &b, ConnectEndpoints::AutoNearest).unwrap();
    assert_eq!(c_es, vec![a[0], a[1], b[0], b[1]]);

    // AutoNearest: End -> End (second reversed)
    let b_rev = [b[1], b[0]];
    let c_ee = connect_polylines(&a, &b_rev, ConnectEndpoints::AutoNearest).unwrap();
    assert_eq!(c_ee, vec![a[0], a[1], b[0], b[1]]);

    // AutoNearest: Start -> Start (first reversed)
    let a_rev = [a[1], a[0]];
    let c_ss = connect_polylines(&a_rev, &b, ConnectEndpoints::AutoNearest).unwrap();
    assert_eq!(c_ss, vec![a[0], a[1], b[0], b[1]]);

    // AutoNearest: Start -> End (both reversed)
    let c_se = connect_polylines(&a_rev, &b_rev, ConnectEndpoints::AutoNearest).unwrap();
    assert_eq!(c_se, vec![a[0], a[1], b[0], b[1]]);

    // Specified: force Start -> End on original a, b
    let c_spec = connect_polylines(
        &a,
        &b,
        ConnectEndpoints::Specified {
            first_end: PolylineEnd::Start,
            second_end: PolylineEnd::End,
        },
    )
    .unwrap();
    assert_eq!(c_spec, vec![a[1], a[0], b[1], b[0]]);

    // Coincident endpoint deduplication (< 1e-9 m)
    let b_touch = [
        Vec3::new(a[1].x + 1e-11, a[1].y - 1e-11, a[1].z),
        Vec3::new(UTM_BASE.x + 20.0, UTM_BASE.y, 105.0),
    ];
    let c_dedup = connect_polylines(&a, &b_touch, ConnectEndpoints::AutoNearest).unwrap();
    assert_eq!(c_dedup.len(), 3);
    assert_vec3_near(c_dedup[0], a[0], EPS);
    assert_vec3_near(c_dedup[1], a[1], EPS);
    assert_vec3_near(c_dedup[2], b_touch[1], EPS);

    // Continue at End
    let ext = [
        Vec3::new(UTM_BASE.x + 15.0, UTM_BASE.y, 102.0),
        Vec3::new(UTM_BASE.x + 20.0, UTM_BASE.y, 103.0),
    ];
    let cont_end = continue_polyline(&a, PolylineEnd::End, &ext).unwrap();
    assert_eq!(cont_end, vec![a[0], a[1], ext[0], ext[1]]);

    // Continue at Start: ext[0] attaches to a[0], ext.last() becomes new start
    let ext_start = [
        Vec3::new(UTM_BASE.x - 5.0, UTM_BASE.y, 99.0),
        Vec3::new(UTM_BASE.x - 10.0, UTM_BASE.y, 98.0),
    ];
    let cont_start = continue_polyline(&a, PolylineEnd::Start, &ext_start).unwrap();
    assert_eq!(cont_start, vec![ext_start[1], ext_start[0], a[0], a[1]]);
}

#[test]
fn edge_cases_and_invalid_inputs() {
    let empty: [Vec3; 0] = [];
    let single = [UTM_BASE];
    let nan_pt = Vec3::new(f64::NAN, UTM_BASE.y, 100.0);
    let inf_pt = Vec3::new(UTM_BASE.x, f64::INFINITY, 100.0);
    let valid_line = [
        UTM_BASE,
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, UTM_BASE.z),
    ];

    // Empty slice rejections
    assert!(matches!(
        translate_points(&empty, Vec3::ZERO),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        rotate_xy_points(&empty, UTM_BASE, 90.0),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        scale_points(&empty, UTM_BASE, 2.0, 1.0),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        linear_array(&empty, Vec3::new(1.0, 0.0, 0.0), 2),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        circular_array(&empty, UTM_BASE, 4, 360.0, true),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        subdivide_polyline(&empty, false, SubdivideMode::SegmentsPerEdge(2)),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        break_polyline_at(&empty, false, UTM_BASE),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        continue_polyline(&valid_line, PolylineEnd::End, &empty),
        Err(GeomError::EmptyInput)
    ));

    // 1-vertex polyline rejections
    assert!(matches!(
        subdivide_polyline(&single, false, SubdivideMode::MaxLength(1.0)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        break_polyline_at(&single, false, UTM_BASE),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        break_polyline_between(&single, false, UTM_BASE, UTM_BASE),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        connect_polylines(&single, &valid_line, ConnectEndpoints::AutoNearest),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        continue_polyline(&single, PolylineEnd::End, &single),
        Err(GeomError::InvalidParameter(_))
    ));

    // Invalid numeric parameters: L <= 0, N == 0, scale_xy == 0, non-finite params
    assert!(matches!(
        subdivide_polyline(&valid_line, false, SubdivideMode::MaxLength(0.0)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        subdivide_polyline(&valid_line, false, SubdivideMode::MaxLength(-5.0)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        subdivide_polyline(&valid_line, false, SubdivideMode::MaxLength(f64::NAN)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        subdivide_polyline(&valid_line, false, SubdivideMode::SegmentsPerEdge(0)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        linear_array(&valid_line, Vec3::new(1.0, 0.0, 0.0), 0),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        circular_array(&valid_line, UTM_BASE, 0, 360.0, true),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        circular_array(&valid_line, UTM_BASE, 4, f64::INFINITY, true),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        scale_point(UTM_BASE, UTM_BASE, 0.0, 1.0),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        scale_points(&valid_line, UTM_BASE, 0.0, 1.0),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        scale_point(UTM_BASE, UTM_BASE, 1.0, f64::NAN),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        rotate_xy_point(UTM_BASE, UTM_BASE, f64::NAN),
        Err(GeomError::InvalidParameter(_))
    ));

    // NaN / Inf coordinates
    assert!(matches!(
        translate_point(nan_pt, Vec3::ZERO),
        Err(GeomError::NonFiniteCoordinate(_, _, _))
    ));
    assert!(matches!(
        translate_point(UTM_BASE, inf_pt),
        Err(GeomError::NonFiniteCoordinate(_, _, _))
    ));
    assert!(matches!(
        rotate_xy_point(UTM_BASE, nan_pt, 45.0),
        Err(GeomError::NonFiniteCoordinate(_, _, _))
    ));

    // Breaking open polyline at exact first or last endpoint
    assert!(matches!(
        break_polyline_at(&valid_line, false, valid_line[0]),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        break_polyline_at(&valid_line, false, valid_line[1]),
        Err(GeomError::InvalidParameter(_))
    ));

    // Breaking closed polyline between identical positions
    let tri = [
        UTM_BASE,
        Vec3::new(UTM_BASE.x + 10.0, UTM_BASE.y, UTM_BASE.z),
        Vec3::new(UTM_BASE.x, UTM_BASE.y + 10.0, UTM_BASE.z),
    ];
    assert!(matches!(
        break_polyline_between(
            &tri,
            true,
            Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, UTM_BASE.z),
            Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, UTM_BASE.z),
        ),
        Err(GeomError::InvalidParameter(_))
    ));

    // Duplicate vertices / zero-length segments handled without NaN or panic
    // 3D length of second segment = sqrt(6^2 + 8^2) = 10.0 -> 2 segments of length 5.0
    let with_dup = [
        UTM_BASE,
        UTM_BASE,
        Vec3::new(UTM_BASE.x + 6.0, UTM_BASE.y, UTM_BASE.z + 8.0),
    ];
    let sub_dup = subdivide_polyline(&with_dup, false, SubdivideMode::MaxLength(5.0)).unwrap();
    assert!(sub_dup.iter().all(|v| v.is_finite()));
    assert_eq!(sub_dup.len(), 4); // [v0, v0, mid, v2]
    assert_vec3_near(sub_dup[0], with_dup[0], EPS);
    assert_vec3_near(sub_dup[1], with_dup[1], EPS);
    assert_vec3_near(
        sub_dup[2],
        Vec3::new(UTM_BASE.x + 3.0, UTM_BASE.y, UTM_BASE.z + 4.0),
        EPS,
    );
    assert_vec3_near(sub_dup[3], with_dup[2], EPS);

    let break_dup = break_polyline_at(
        &with_dup,
        false,
        Vec3::new(UTM_BASE.x + 5.0, UTM_BASE.y, UTM_BASE.z),
    )
    .unwrap();
    assert_eq!(break_dup.len(), 2);
    assert!(break_dup.iter().flatten().all(|v| v.is_finite()));
}
