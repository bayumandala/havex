#![allow(clippy::unwrap_used)]

use havex_geom::{
    offset_polyline, segment_intersects_strict_2d, GeomError, LocalFrame, OffsetOptions,
    OffsetSide, Vec2, Vec3, DEFAULT_MITER_LIMIT,
};

const UTM_SHIFT: Vec3 = Vec3::new(500_000.0, 9_800_000.0, 125.0);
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

fn shift_pts(pts: &[Vec3], delta: Vec3) -> Vec<Vec3> {
    pts.iter().map(|&p| p + delta).collect()
}

/// Perpendicular distance from point `p` to infinite line through `(a, b)` in XY.
fn point_to_line_dist_xy(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let frame = LocalFrame::new(a);
    let lp = frame.to_local_2d(p.xy());
    let lb = frame.to_local_2d(b.xy());
    let len = lb.length();
    assert!(len > 1e-12, "degenerate reference edge");
    lp.cross(lb).abs() / len
}

/// Returns `true` if any two non-adjacent segments of `pts` strictly cross in XY.
fn has_strict_self_intersection(pts: &[Vec3], closed: bool) -> bool {
    let n = pts.len();
    let seg_count = if closed { n } else { n.saturating_sub(1) };
    if seg_count < 3 {
        return false;
    }
    let frame = LocalFrame::from_points(pts).unwrap();
    for i in 0..seg_count {
        let a = pts[i].xy();
        let b = pts[(i + 1) % n].xy();
        for j in (i + 2)..seg_count {
            if closed && i == 0 && j == seg_count - 1 {
                continue;
            }
            let c = pts[j].xy();
            let d = pts[(j + 1) % n].xy();
            if segment_intersects_strict_2d(a, b, c, d, frame) {
                return true;
            }
        }
    }
    false
}

/// Assert every edge of `offset` has midpoint perpendicular distance `d` from the matching
/// edge of `orig` (when vertex/edge counts match 1:1).
fn assert_edges_at_distance(orig: &[Vec3], offset: &[Vec3], closed: bool, d: f64) {
    assert_eq!(orig.len(), offset.len());
    let n = orig.len();
    let seg_count = if closed { n } else { n - 1 };
    for i in 0..seg_count {
        let next = (i + 1) % n;
        let mid = Vec3::new(
            0.5 * (offset[i].x + offset[next].x),
            0.5 * (offset[i].y + offset[next].y),
            0.5 * (offset[i].z + offset[next].z),
        );
        let dist = point_to_line_dist_xy(mid, orig[i], orig[next]);
        assert!(
            (dist - d).abs() <= EPS,
            "edge {i} perp dist {dist} != expected {d} (err {:e})",
            (dist - d).abs()
        );
    }
}

#[test]
fn square_closed_and_open_outward_inward_exact() {
    // 10x10 CCW square
    let sq_ccw = [
        Vec3::new(0.0, 0.0, 100.0),
        Vec3::new(10.0, 0.0, 100.0),
        Vec3::new(10.0, 10.0, 100.0),
        Vec3::new(0.0, 10.0, 100.0),
    ];
    let d = 2.0;

    // Closed CCW Outward -> [-2, 12] x [-2, 12]
    let out_ccw =
        offset_polyline(&sq_ccw, true, OffsetOptions::new(d, OffsetSide::Outward)).unwrap();
    let exp_out = [
        Vec3::new(-2.0, -2.0, 100.0),
        Vec3::new(12.0, -2.0, 100.0),
        Vec3::new(12.0, 12.0, 100.0),
        Vec3::new(-2.0, 12.0, 100.0),
    ];
    assert_eq!(out_ccw.len(), 4);
    for (a, e) in out_ccw.iter().zip(exp_out.iter()) {
        assert_vec3_near(*a, *e, EPS);
    }
    assert_edges_at_distance(&sq_ccw, &out_ccw, true, d);

    // Closed CCW Inward -> [2, 8] x [2, 8]
    let in_ccw = offset_polyline(&sq_ccw, true, OffsetOptions::new(d, OffsetSide::Inward)).unwrap();
    let exp_in = [
        Vec3::new(2.0, 2.0, 100.0),
        Vec3::new(8.0, 2.0, 100.0),
        Vec3::new(8.0, 8.0, 100.0),
        Vec3::new(2.0, 8.0, 100.0),
    ];
    assert_eq!(in_ccw.len(), 4);
    for (a, e) in in_ccw.iter().zip(exp_in.iter()) {
        assert_vec3_near(*a, *e, EPS);
    }
    assert_edges_at_distance(&sq_ccw, &in_ccw, true, d);

    // Closed CW square: Outward expands to [-2, 12], Inward shrinks to [2, 8]
    let sq_cw = [sq_ccw[0], sq_ccw[3], sq_ccw[2], sq_ccw[1]];
    let out_cw = offset_polyline(&sq_cw, true, OffsetOptions::new(d, OffsetSide::Outward)).unwrap();
    let exp_out_cw = [exp_out[0], exp_out[3], exp_out[2], exp_out[1]];
    for (a, e) in out_cw.iter().zip(exp_out_cw.iter()) {
        assert_vec3_near(*a, *e, EPS);
    }
    let in_cw = offset_polyline(&sq_cw, true, OffsetOptions::new(d, OffsetSide::Inward)).unwrap();
    let exp_in_cw = [exp_in[0], exp_in[3], exp_in[2], exp_in[1]];
    for (a, e) in in_cw.iter().zip(exp_in_cw.iter()) {
        assert_vec3_near(*a, *e, EPS);
    }

    // Open 3-edge square (C-shape): Outward == Left, Inward == Right
    let open_left =
        offset_polyline(&sq_ccw, false, OffsetOptions::new(d, OffsetSide::Left)).unwrap();
    let open_out =
        offset_polyline(&sq_ccw, false, OffsetOptions::new(d, OffsetSide::Outward)).unwrap();
    let exp_open_left = [
        Vec3::new(0.0, 2.0, 100.0),
        Vec3::new(8.0, 2.0, 100.0),
        Vec3::new(8.0, 8.0, 100.0),
        Vec3::new(0.0, 8.0, 100.0),
    ];
    assert_eq!(open_left.len(), 4);
    for ((l, o), e) in open_left
        .iter()
        .zip(open_out.iter())
        .zip(exp_open_left.iter())
    {
        assert_vec3_near(*l, *e, EPS);
        assert_vec3_near(*o, *e, EPS);
    }
    assert_edges_at_distance(&sq_ccw, &open_left, false, d);

    let open_right =
        offset_polyline(&sq_ccw, false, OffsetOptions::new(d, OffsetSide::Right)).unwrap();
    let open_in =
        offset_polyline(&sq_ccw, false, OffsetOptions::new(d, OffsetSide::Inward)).unwrap();
    let exp_open_right = [
        Vec3::new(0.0, -2.0, 100.0),
        Vec3::new(12.0, -2.0, 100.0),
        Vec3::new(12.0, 12.0, 100.0),
        Vec3::new(0.0, 12.0, 100.0),
    ];
    for ((r, i), e) in open_right
        .iter()
        .zip(open_in.iter())
        .zip(exp_open_right.iter())
    {
        assert_vec3_near(*r, *e, EPS);
        assert_vec3_near(*i, *e, EPS);
    }
    assert_edges_at_distance(&sq_ccw, &open_right, false, d);
}

#[test]
fn l_shape_open_and_closed_concave_corner() {
    // Closed CCW L-shape: 20x20 with top-right 10x10 quadrant removed
    let l_closed = [
        Vec3::new(0.0, 0.0, 50.0),
        Vec3::new(20.0, 0.0, 50.0),
        Vec3::new(20.0, 10.0, 50.0),
        Vec3::new(10.0, 10.0, 50.0),
        Vec3::new(10.0, 20.0, 50.0),
        Vec3::new(0.0, 20.0, 50.0),
    ];
    let d = 1.5;

    let out = offset_polyline(&l_closed, true, OffsetOptions::new(d, OffsetSide::Outward)).unwrap();
    let exp_out = [
        Vec3::new(-1.5, -1.5, 50.0),
        Vec3::new(21.5, -1.5, 50.0),
        Vec3::new(21.5, 11.5, 50.0),
        Vec3::new(11.5, 11.5, 50.0), // concave corner mitered cleanly
        Vec3::new(11.5, 21.5, 50.0),
        Vec3::new(-1.5, 21.5, 50.0),
    ];
    assert_eq!(out.len(), 6);
    assert!(!has_strict_self_intersection(&out, true));
    for (a, e) in out.iter().zip(exp_out.iter()) {
        assert_vec3_near(*a, *e, EPS);
    }
    assert_edges_at_distance(&l_closed, &out, true, d);

    let inward =
        offset_polyline(&l_closed, true, OffsetOptions::new(d, OffsetSide::Inward)).unwrap();
    let exp_in = [
        Vec3::new(1.5, 1.5, 50.0),
        Vec3::new(18.5, 1.5, 50.0),
        Vec3::new(18.5, 8.5, 50.0),
        Vec3::new(8.5, 8.5, 50.0),
        Vec3::new(8.5, 18.5, 50.0),
        Vec3::new(1.5, 18.5, 50.0),
    ];
    assert_eq!(inward.len(), 6);
    assert!(!has_strict_self_intersection(&inward, true));
    for (a, e) in inward.iter().zip(exp_in.iter()) {
        assert_vec3_near(*a, *e, EPS);
    }
    assert_edges_at_distance(&l_closed, &inward, true, d);

    // Open L-shape (single 90° bend): Left and Right
    let l_open = [
        Vec3::new(0.0, 0.0, 50.0),
        Vec3::new(10.0, 0.0, 50.0),
        Vec3::new(10.0, 10.0, 50.0),
    ];
    let left = offset_polyline(&l_open, false, OffsetOptions::new(d, OffsetSide::Left)).unwrap();
    let right = offset_polyline(&l_open, false, OffsetOptions::new(d, OffsetSide::Right)).unwrap();
    assert_edges_at_distance(&l_open, &left, false, d);
    assert_edges_at_distance(&l_open, &right, false, d);
    assert_vec3_near(left[1], Vec3::new(8.5, 1.5, 50.0), EPS);
    assert_vec3_near(right[1], Vec3::new(11.5, -1.5, 50.0), EPS);
}

#[test]
fn self_intersection_loop_cleanup_open_and_closed() {
    // 1) Open polyline with short 45° chamfer edge that gets pinched out when offset Left by d = 4.0:
    //    (0,0) -> (10,0) -> (12,2) -> (12,12)
    //    Raw miter produces a small loop around (8.343, 4) -> (8, 3.657); cleanup removes it to (8, 4).
    let open_chamfer = [
        Vec3::new(0.0, 0.0, 100.0),
        Vec3::new(10.0, 0.0, 100.0),
        Vec3::new(12.0, 2.0, 100.0),
        Vec3::new(12.0, 12.0, 100.0),
    ];
    let open_res = offset_polyline(
        &open_chamfer,
        false,
        OffsetOptions::new(4.0, OffsetSide::Left),
    )
    .unwrap();
    assert!(!has_strict_self_intersection(&open_res, false));
    assert_eq!(open_res.len(), 3);
    assert_vec3_near(open_res[0], Vec3::new(0.0, 4.0, 100.0), EPS);
    assert_vec3_near(open_res[1], Vec3::new(8.0, 4.0, 100.0), EPS);
    assert_vec3_near(open_res[2], Vec3::new(8.0, 12.0, 100.0), EPS);

    // 2) Closed CCW pentagon with short 45° chamfer edge pinched out by inward offset d = 4.0:
    //    Result must collapse the pinched edge into a clean 4x4 square [4,8] x [4,8].
    let closed_chamfer = [
        Vec3::new(0.0, 0.0, 100.0),
        Vec3::new(10.0, 0.0, 100.0),
        Vec3::new(12.0, 2.0, 100.0),
        Vec3::new(12.0, 12.0, 100.0),
        Vec3::new(0.0, 12.0, 100.0),
    ];
    let closed_res = offset_polyline(
        &closed_chamfer,
        true,
        OffsetOptions::new(4.0, OffsetSide::Inward),
    )
    .unwrap();
    assert!(!has_strict_self_intersection(&closed_res, true));
    assert_eq!(closed_res.len(), 4);
    let expected_corners = [
        Vec2::new(4.0, 4.0),
        Vec2::new(8.0, 4.0),
        Vec2::new(8.0, 8.0),
        Vec2::new(4.0, 8.0),
    ];
    for exp in expected_corners {
        assert!(
            closed_res
                .iter()
                .any(|v| (v.x - exp.x).abs() <= EPS && (v.y - exp.y).abs() <= EPS),
            "missing expected corner {exp:?} in {closed_res:?}"
        );
    }

    // 3) Closed U-shape / notched rectangle where a protruding tab pinches out on inward offset:
    //    Main body [0,20]x[0,20] with a narrow 3m-wide, 2m-tall tab on the right [20,22]x[8.5,11.5].
    //    Inward offset d = 2.0 pinches the tab completely and must leave a clean loop without self-intersections.
    let tabbed = [
        Vec3::new(0.0, 0.0, 80.0),
        Vec3::new(20.0, 0.0, 80.0),
        Vec3::new(20.0, 8.5, 80.0),
        Vec3::new(22.0, 8.5, 80.0),
        Vec3::new(22.0, 11.5, 80.0),
        Vec3::new(20.0, 11.5, 80.0),
        Vec3::new(20.0, 20.0, 80.0),
        Vec3::new(0.0, 20.0, 80.0),
    ];
    let tabbed_res =
        offset_polyline(&tabbed, true, OffsetOptions::new(2.0, OffsetSide::Inward)).unwrap();
    assert!(!has_strict_self_intersection(&tabbed_res, true));
    assert!(tabbed_res.len() >= 4);
    // Every remaining vertex must lie inside the original [2, 18]x[2, 18] main body.
    for v in &tabbed_res {
        assert!(
            v.x >= 2.0 - EPS && v.x <= 18.0 + EPS && v.y >= 2.0 - EPS && v.y <= 18.0 + EPS,
            "unexpected vertex outside shrunk body: {v:?}"
        );
    }
}

#[test]
fn sharp_corner_miter_limit_bevel_fallback() {
    // Acute V-spike pointing right: (0, 0) -> (10, 0) -> (0, 1).
    // Interior angle is atan(1/10) ≈ 5.71°, so half-angle ≈ 2.855°, 1/sin(half) ≈ 20.07 > DEFAULT_MITER_LIMIT (4.0).
    // Offsetting Right (outer side of the spike) must trigger bevel fallback, emitting 2 corner points
    // instead of 1 far-away miter point -> total 4 vertices instead of 3.
    let spike = [
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, 20.0),
        Vec3::new(0.0, 1.0, 30.0),
    ];
    let d = 1.0;
    let beveled = offset_polyline(&spike, false, OffsetOptions::new(d, OffsetSide::Right)).unwrap();
    assert_eq!(DEFAULT_MITER_LIMIT, 4.0);
    assert_eq!(beveled.len(), 4, "expected bevel join (2 points at corner)");
    assert!(!has_strict_self_intersection(&beveled, false));

    // Both bevel vertices must lie at exact distance `d` from the original corner (10, 0) and keep z = 20.0.
    let corner = spike[1];
    for &bv in &beveled[1..=2] {
        let dist = (bv.xy() - corner.xy()).length();
        assert!((dist - d).abs() <= EPS, "bevel point dist {dist} != {d}");
        assert!((bv.z - corner.z).abs() <= EPS);
    }

    // Raising miter_limit above 21.0 restores a single miter vertex (total 3 vertices).
    let opts_high_miter = OffsetOptions {
        distance: d,
        side: OffsetSide::Right,
        delta_z: 0.0,
        miter_limit: 25.0,
    };
    let mitered = offset_polyline(&spike, false, opts_high_miter).unwrap();
    assert_eq!(mitered.len(), 3);
    assert!((mitered[1].xy() - corner.xy()).length() > DEFAULT_MITER_LIMIT * d);

    // 180° antiparallel hairpin turn: (0,0) -> (10,0) -> (0,0) offset Right must bevel cleanly.
    let hairpin = [
        Vec3::new(0.0, 0.0, 5.0),
        Vec3::new(10.0, 0.0, 5.0),
        Vec3::new(0.0, 0.0, 5.0),
    ];
    let hp_res =
        offset_polyline(&hairpin, false, OffsetOptions::new(1.0, OffsetSide::Right)).unwrap();
    assert_eq!(hp_res.len(), 4);
    assert_vec3_near(hp_res[1], Vec3::new(10.0, -1.0, 5.0), EPS);
    assert_vec3_near(hp_res[2], Vec3::new(10.0, 1.0, 5.0), EPS);
}

#[test]
fn delta_z_exact_positive_negative_zero() {
    let line = [
        Vec3::new(0.0, 0.0, 100.25),
        Vec3::new(10.0, 0.0, 105.75),
        Vec3::new(10.0, 10.0, 110.50),
    ];

    for dz in [0.0, 3.5, -12.75] {
        let opts = OffsetOptions {
            distance: 2.0,
            side: OffsetSide::Left,
            delta_z: dz,
            miter_limit: DEFAULT_MITER_LIMIT,
        };
        let res = offset_polyline(&line, false, opts).unwrap();
        assert_eq!(res.len(), line.len());
        for (o, orig) in res.iter().zip(line.iter()) {
            assert_eq!(o.z, orig.z + dz);
        }

        // Also check distance == 0.0 with delta_z
        let opts_zero_d = OffsetOptions {
            distance: 0.0,
            side: OffsetSide::Left,
            delta_z: dz,
            miter_limit: DEFAULT_MITER_LIMIT,
        };
        let res_zero = offset_polyline(&line, false, opts_zero_d).unwrap();
        assert_eq!(res_zero.len(), line.len());
        for (o, orig) in res_zero.iter().zip(line.iter()) {
            assert_eq!(o.x, orig.x);
            assert_eq!(o.y, orig.y);
            assert_eq!(o.z, orig.z + dz);
        }
    }
}

#[test]
fn utm_translation_invariance() {
    // Test across closed L-shape, closed chamfer with loop cleanup, and open sharp bevel.
    let cases: &[(&[Vec3], bool, OffsetOptions)] = &[
        (
            &[
                Vec3::new(0.0, 0.0, 10.0),
                Vec3::new(20.0, 0.0, 11.0),
                Vec3::new(20.0, 10.0, 12.0),
                Vec3::new(10.0, 10.0, 13.0),
                Vec3::new(10.0, 20.0, 14.0),
                Vec3::new(0.0, 20.0, 15.0),
            ],
            true,
            OffsetOptions {
                distance: 2.5,
                side: OffsetSide::Outward,
                delta_z: -1.5,
                miter_limit: DEFAULT_MITER_LIMIT,
            },
        ),
        (
            &[
                Vec3::new(0.0, 0.0, 10.0),
                Vec3::new(10.0, 0.0, 12.0),
                Vec3::new(12.0, 2.0, 14.0),
                Vec3::new(12.0, 12.0, 16.0),
                Vec3::new(0.0, 12.0, 18.0),
            ],
            true,
            OffsetOptions {
                distance: 4.0,
                side: OffsetSide::Inward,
                delta_z: 2.25,
                miter_limit: DEFAULT_MITER_LIMIT,
            },
        ),
        (
            &[
                Vec3::new(0.0, 0.0, 10.0),
                Vec3::new(10.0, 0.0, 20.0),
                Vec3::new(0.0, 1.0, 30.0),
            ],
            false,
            OffsetOptions {
                distance: 1.25,
                side: OffsetSide::Right,
                delta_z: 0.5,
                miter_limit: DEFAULT_MITER_LIMIT,
            },
        ),
    ];

    for (idx, &(pts, closed, opts)) in cases.iter().enumerate() {
        let local_res = offset_polyline(pts, closed, opts).unwrap();
        let utm_pts = shift_pts(pts, UTM_SHIFT);
        let utm_res = offset_polyline(&utm_pts, closed, opts).unwrap();

        assert_eq!(
            local_res.len(),
            utm_res.len(),
            "case {idx}: vertex count differs under UTM shift"
        );
        for (l, u) in local_res.iter().zip(utm_res.iter()) {
            assert_vec3_near(*u, *l + UTM_SHIFT, EPS);
        }
    }
}

#[test]
fn edge_cases_and_invalid_inputs() {
    // 1) 2-vertex open string (3-4-5 diagonal)
    let seg = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(3.0, 4.0, 15.0)];
    let seg_left = offset_polyline(&seg, false, OffsetOptions::new(5.0, OffsetSide::Left)).unwrap();
    // Unit dir = (0.6, 0.8), Left normal = (-0.8, 0.6), shift = (-4.0, 3.0)
    assert_eq!(seg_left.len(), 2);
    assert_vec3_near(seg_left[0], Vec3::new(-4.0, 3.0, 10.0), EPS);
    assert_vec3_near(seg_left[1], Vec3::new(-1.0, 7.0, 15.0), EPS);

    // 2) Duplicate consecutive vertices & explicit closing duplicate on closed polygon
    let dup_closed = [
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(10.0, 10.0, 10.0),
        Vec3::new(0.0, 10.0, 10.0),
        Vec3::new(0.0, 0.0, 10.0),
    ];
    let cleaned_res = offset_polyline(
        &dup_closed,
        true,
        OffsetOptions::new(1.0, OffsetSide::Inward),
    )
    .unwrap();
    assert_eq!(cleaned_res.len(), 4);
    assert_vec3_near(cleaned_res[0], Vec3::new(1.0, 1.0, 10.0), EPS);
    assert_vec3_near(cleaned_res[2], Vec3::new(9.0, 9.0, 10.0), EPS);

    // 3) Empty and 1-vertex inputs
    assert!(matches!(
        offset_polyline(&[], false, OffsetOptions::new(1.0, OffsetSide::Left)),
        Err(GeomError::EmptyInput)
    ));
    assert!(matches!(
        offset_polyline(
            &[Vec3::new(0.0, 0.0, 0.0)],
            false,
            OffsetOptions::new(1.0, OffsetSide::Left)
        ),
        Err(GeomError::InvalidParameter(_))
    ));

    // 4) Closed polyline with only 2 distinct vertices (or 3 collinear zero-area vertices)
    assert!(matches!(
        offset_polyline(&seg, true, OffsetOptions::new(1.0, OffsetSide::Outward)),
        Err(GeomError::InvalidParameter(_))
    ));
    let collinear_closed = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(5.0, 0.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
    ];
    assert!(matches!(
        offset_polyline(
            &collinear_closed,
            true,
            OffsetOptions::new(1.0, OffsetSide::Outward)
        ),
        Err(GeomError::InvalidParameter(_))
    ));

    // 5) Negative distance, non-finite distance/delta_z/miter_limit/coords, miter_limit < 1.0
    assert!(matches!(
        offset_polyline(&seg, false, OffsetOptions::new(-1.0, OffsetSide::Left)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        offset_polyline(&seg, false, OffsetOptions::new(f64::NAN, OffsetSide::Left)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        offset_polyline(
            &seg,
            false,
            OffsetOptions {
                distance: 1.0,
                side: OffsetSide::Left,
                delta_z: f64::INFINITY,
                miter_limit: DEFAULT_MITER_LIMIT,
            }
        ),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        offset_polyline(
            &seg,
            false,
            OffsetOptions {
                distance: 1.0,
                side: OffsetSide::Left,
                delta_z: 0.0,
                miter_limit: 0.5,
            }
        ),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        offset_polyline(
            &[Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            false,
            OffsetOptions::new(1.0, OffsetSide::Left)
        ),
        Err(GeomError::NonFiniteCoordinate(_, _, _))
    ));

    // 6) Collapsed closed polygon (10x10 square offset inward by 5.0 and 6.0)
    let sq = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(10.0, 10.0, 0.0),
        Vec3::new(0.0, 10.0, 0.0),
    ];
    assert!(matches!(
        offset_polyline(&sq, true, OffsetOptions::new(5.0, OffsetSide::Inward)),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        offset_polyline(&sq, true, OffsetOptions::new(6.0, OffsetSide::Inward)),
        Err(GeomError::InvalidParameter(_))
    ));
}
