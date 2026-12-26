use std::f64::consts::FRAC_PI_2;

use havex_geom::{
    apply_grade_to_segment_range, apply_uniform_grade_to_segment_range,
    compute_segment_intersection_xy, delete_polyline_segment, grade_value_to_slope,
    intersect_and_trim_same_polyline, intersect_and_trim_two_polylines, move_polyline_segment,
    rotate_polyline_segment, DeleteSegmentResult, GeomError, GradeUnit, IntersectTrimResult,
    Polyline3D, SegmentMoveMode, TrimKeepSide, Vec3,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;
const EPS: f64 = 1e-9;

fn utm(dx: f64, dy: f64, z: f64) -> Vec3 {
    Vec3::new(UTM_E + dx, UTM_N + dy, z)
}

fn poly(vertices: Vec<Vec3>, closed: bool) -> Polyline3D {
    Polyline3D {
        vertices,
        closed,
        layer: "SEG_EDIT".to_string(),
        string_id: Some("S1".to_string()),
    }
}

#[test]
fn delete_segment_closed_open_split_shorten_and_guard_utm() -> Result<(), GeomError> {
    // 1. Closed polygon -> 1 open string (vertex count preserved, starts after deleted segment).
    let closed_quad = poly(
        vec![
            utm(0.0, 0.0, 100.0),
            utm(20.0, 0.0, 101.0),
            utm(20.0, 20.0, 102.0),
            utm(0.0, 20.0, 103.0),
        ],
        true,
    );
    match delete_polyline_segment(&closed_quad, 1)? {
        DeleteSegmentResult::OpenedSingle(opened) => {
            assert!(!opened.closed);
            assert_eq!(opened.vertices.len(), 4);
            assert_eq!(
                opened.vertices,
                vec![
                    utm(20.0, 20.0, 102.0),
                    utm(0.0, 20.0, 103.0),
                    utm(0.0, 0.0, 100.0),
                    utm(20.0, 0.0, 101.0),
                ]
            );
            assert_eq!(opened.layer, "SEG_EDIT");
            assert_eq!(opened.string_id.as_deref(), Some("S1"));
        }
        other => panic!("expected OpenedSingle, got {other:?}"),
    }

    // Deleting closing segment (idx 3) opens cleanly into [v0, v1, v2, v3].
    match delete_polyline_segment(&closed_quad, 3)? {
        DeleteSegmentResult::OpenedSingle(opened) => {
            assert!(!opened.closed);
            assert_eq!(opened.vertices, closed_quad.vertices);
        }
        other => panic!("expected OpenedSingle, got {other:?}"),
    }

    // 2. Open string interior segment -> SplitTwo (2 open strings, >= 2 vertices each).
    let open4 = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 11.0),
            utm(20.0, 0.0, 12.0),
            utm(30.0, 0.0, 13.0),
        ],
        false,
    );
    match delete_polyline_segment(&open4, 1)? {
        DeleteSegmentResult::SplitTwo(p1, p2) => {
            assert!(!p1.closed && !p2.closed);
            assert_eq!(p1.vertices, vec![utm(0.0, 0.0, 10.0), utm(10.0, 0.0, 11.0)]);
            assert_eq!(
                p2.vertices,
                vec![utm(20.0, 0.0, 12.0), utm(30.0, 0.0, 13.0)]
            );
            assert_eq!(p1.layer, "SEG_EDIT");
            assert_eq!(p2.string_id.as_deref(), Some("S1"));
        }
        other => panic!("expected SplitTwo, got {other:?}"),
    }

    // 3. Open string end segments -> Shortened.
    let open3 = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 11.0),
            utm(20.0, 0.0, 12.0),
        ],
        false,
    );
    match delete_polyline_segment(&open3, 0)? {
        DeleteSegmentResult::Shortened(s) => {
            assert_eq!(s.vertices, vec![utm(10.0, 0.0, 11.0), utm(20.0, 0.0, 12.0)]);
        }
        other => panic!("expected Shortened, got {other:?}"),
    }
    match delete_polyline_segment(&open3, 1)? {
        DeleteSegmentResult::Shortened(s) => {
            assert_eq!(s.vertices, vec![utm(0.0, 0.0, 10.0), utm(10.0, 0.0, 11.0)]);
        }
        other => panic!("expected Shortened, got {other:?}"),
    }

    // 4. Open 2-vertex string -> rejected by minimum vertex guard (< 2 remaining).
    let open2 = poly(vec![utm(0.0, 0.0, 10.0), utm(10.0, 0.0, 11.0)], false);
    assert!(matches!(
        delete_polyline_segment(&open2, 0),
        Err(GeomError::InsufficientVertices {
            remaining: 1,
            minimum: 2,
            closed: false
        })
    ));

    // Out-of-bounds segment index rejected.
    assert!(delete_polyline_segment(&open3, 2).is_err());

    Ok(())
}

#[test]
fn move_segment_free_centre_and_fixed_bearings_utm() -> Result<(), GeomError> {
    // Trapezoidal open string:
    // v0=(0,0) -> v1=(10,10) [45 deg] -> v2=(30,10) [horizontal] -> v3=(50,0) [slope -0.5]
    let trap = poly(
        vec![
            utm(0.0, 0.0, 50.0),
            utm(10.0, 10.0, 51.0),
            utm(30.0, 10.0, 52.0),
            utm(50.0, 0.0, 53.0),
        ],
        false,
    );
    let reference = utm(20.0, 10.0, 51.5);
    let target = utm(27.0, 15.0, 54.0); // delta = (+7, +5, +2.5)

    // 1. Free mode: both endpoints of segment 1 shift by (+7, +5, +2.5).
    let moved_free = move_polyline_segment(&trap, 1, SegmentMoveMode::Free, reference, target)?;
    assert!(moved_free.vertices[0].distance_3d(trap.vertices[0]) < EPS);
    assert!(moved_free.vertices[1].distance_3d(utm(17.0, 15.0, 53.5)) < EPS);
    assert!(moved_free.vertices[2].distance_3d(utm(37.0, 15.0, 54.5)) < EPS);
    assert!(moved_free.vertices[3].distance_3d(trap.vertices[3]) < EPS);

    // 2. CentrePerpendicular: segment 1 is horizontal (+X), so perpendicular is +Y -> (+0, +5, +2.5).
    let moved_centre = move_polyline_segment(
        &trap,
        1,
        SegmentMoveMode::CentrePerpendicular,
        reference,
        target,
    )?;
    assert!(moved_centre.vertices[1].distance_3d(utm(10.0, 15.0, 53.5)) < EPS);
    assert!(moved_centre.vertices[2].distance_3d(utm(30.0, 15.0, 54.5)) < EPS);

    // 3. FixedAdjacentBearings: segment 1 shifts to Y = +15 while keeping:
    //    - v0->v1 line: y = x => at y=15, x=15 -> v1' = (15, 15)
    //    - v3->v2 line: from (50,0) through (30,10), dx/dy = -2 => at y=15, x=20 -> v2' = (20, 15)
    let moved_fixed = move_polyline_segment(
        &trap,
        1,
        SegmentMoveMode::FixedAdjacentBearings,
        reference,
        target,
    )?;
    assert!(moved_fixed.vertices[0].distance_3d(trap.vertices[0]) < EPS);
    assert!(moved_fixed.vertices[1].distance_3d(utm(15.0, 15.0, 53.5)) < EPS);
    assert!(moved_fixed.vertices[2].distance_3d(utm(20.0, 15.0, 54.5)) < EPS);
    assert!(moved_fixed.vertices[3].distance_3d(trap.vertices[3]) < EPS);

    // 4. FixedAdjacentBearings fallback on open string end segment (no neighbor at v0):
    //    Moving seg 0 [(0,0)->(10,0)] with neighbor seg 1 [(10,0)->(20,10)] by perp +4 in Y:
    //    v0 has no neighbor -> perpendicular (0, 4); v1 slides along y = x - 10 -> (14, 4).
    let open_end = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 10.0),
            utm(20.0, 10.0, 10.0),
        ],
        false,
    );
    let moved_end = move_polyline_segment(
        &open_end,
        0,
        SegmentMoveMode::FixedAdjacentBearings,
        utm(5.0, 0.0, 10.0),
        utm(8.0, 4.0, 10.0),
    )?;
    assert!(moved_end.vertices[0].distance_3d(utm(0.0, 4.0, 10.0)) < EPS);
    assert!(moved_end.vertices[1].distance_3d(utm(14.0, 4.0, 10.0)) < EPS);

    // 5. FixedAdjacentBearings fallback when adjacent segment is collinear (|cross| < 1e-12):
    let collinear = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 10.0),
            utm(20.0, 0.0, 10.0),
            utm(30.0, 0.0, 10.0),
        ],
        false,
    );
    let moved_col = move_polyline_segment(
        &collinear,
        1,
        SegmentMoveMode::FixedAdjacentBearings,
        utm(15.0, 0.0, 10.0),
        utm(18.0, 6.0, 12.0),
    )?;
    assert!(moved_col.vertices[1].distance_3d(utm(10.0, 6.0, 12.0)) < EPS);
    assert!(moved_col.vertices[2].distance_3d(utm(20.0, 6.0, 12.0)) < EPS);

    // 6. Zero-length XY segment rejected in perpendicular modes.
    let vertical = poly(vec![utm(0.0, 0.0, 10.0), utm(0.0, 0.0, 20.0)], false);
    assert!(move_polyline_segment(
        &vertical,
        0,
        SegmentMoveMode::CentrePerpendicular,
        utm(0.0, 0.0, 10.0),
        utm(1.0, 0.0, 10.0),
    )
    .is_err());

    Ok(())
}

#[test]
fn intersect_and_trim_two_polylines_extension_z_toggle_and_connect_utm() -> Result<(), GeomError> {
    // Seg 1: (0,0,100) -> (10,0,110)  (slope +1.0/m along +X; at x=20 -> Z1=120)
    // Seg 2: (20,10,200) -> (20,20,220) (slope +2.0/m along +Y; at y=0 -> Z2=180)
    // Virtual extension intersection at (20, 0), t1 = 2.0, t2 = -1.0.
    let p1 = poly(vec![utm(0.0, 0.0, 100.0), utm(10.0, 0.0, 110.0)], false);
    let p2 = Polyline3D {
        vertices: vec![utm(20.0, 10.0, 200.0), utm(20.0, 20.0, 220.0)],
        closed: false,
        layer: "OTHER".to_string(),
        string_id: Some("S2".to_string()),
    };

    let preview = compute_segment_intersection_xy(
        p1.vertices[0],
        p1.vertices[1],
        p2.vertices[0],
        p2.vertices[1],
    )
    .ok_or_else(|| GeomError::InvalidParameter("non-parallel segments must intersect".into()))?;
    assert!((preview.t1 - 2.0).abs() < EPS);
    assert!((preview.t2 - (-1.0)).abs() < EPS);
    assert!(preview.point_z1.distance_3d(utm(20.0, 0.0, 120.0)) < EPS);
    assert!(preview.point_z2.distance_3d(utm(20.0, 0.0, 180.0)) < EPS);

    // Parallel segments return None.
    assert!(compute_segment_intersection_xy(
        utm(0.0, 0.0, 100.0),
        utm(10.0, 0.0, 100.0),
        utm(0.0, 5.0, 100.0),
        utm(10.0, 5.0, 100.0),
    )
    .is_none());

    // Trim separately with Z1 (use_z2 = false).
    match intersect_and_trim_two_polylines(
        &p1,
        0,
        TrimKeepSide::KeepStart,
        &p2,
        0,
        TrimKeepSide::KeepEnd,
        false,
        false,
    )? {
        IntersectTrimResult::Separate(t1, t2) => {
            assert_eq!(t1.vertices.len(), 2);
            assert_eq!(t2.vertices.len(), 2);
            assert!(t1.vertices[0].distance_3d(utm(0.0, 0.0, 100.0)) < EPS);
            assert!(t1.vertices[1].distance_3d(utm(20.0, 0.0, 120.0)) < EPS);
            assert!(t2.vertices[0].distance_3d(utm(20.0, 0.0, 120.0)) < EPS);
            assert!(t2.vertices[1].distance_3d(utm(20.0, 20.0, 220.0)) < EPS);
        }
        other => panic!("expected Separate, got {other:?}"),
    }

    // Trim & connect with Z2 (use_z2 = true) -> merged into 1 open string [p1.v0, pt_z2, p2.v1].
    match intersect_and_trim_two_polylines(
        &p1,
        0,
        TrimKeepSide::KeepStart,
        &p2,
        0,
        TrimKeepSide::KeepEnd,
        true,
        true,
    )? {
        IntersectTrimResult::Connected(merged) => {
            assert!(!merged.closed);
            assert_eq!(merged.layer, "SEG_EDIT");
            assert_eq!(merged.string_id.as_deref(), Some("S1"));
            assert_eq!(merged.vertices.len(), 3);
            assert!(merged.vertices[0].distance_3d(utm(0.0, 0.0, 100.0)) < EPS);
            assert!(merged.vertices[1].distance_3d(utm(20.0, 0.0, 180.0)) < EPS);
            assert!(merged.vertices[2].distance_3d(utm(20.0, 20.0, 220.0)) < EPS);
        }
        other => panic!("expected Connected, got {other:?}"),
    }

    // Trim & connect with (KeepEnd, KeepStart) reverses both ends cleanly around intersection.
    let q1 = poly(vec![utm(0.0, 0.0, 10.0), utm(20.0, 0.0, 10.0)], false);
    let q2 = poly(vec![utm(10.0, -10.0, 20.0), utm(10.0, 10.0, 20.0)], false);
    match intersect_and_trim_two_polylines(
        &q1,
        0,
        TrimKeepSide::KeepEnd,
        &q2,
        0,
        TrimKeepSide::KeepStart,
        false,
        true,
    )? {
        IntersectTrimResult::Connected(merged) => {
            assert_eq!(merged.vertices.len(), 3);
            assert!(merged.vertices[0].distance_3d(utm(20.0, 0.0, 10.0)) < EPS);
            assert!(merged.vertices[1].distance_3d(utm(10.0, 0.0, 10.0)) < EPS);
            assert!(merged.vertices[2].distance_3d(utm(10.0, -10.0, 20.0)) < EPS);
        }
        other => panic!("expected Connected, got {other:?}"),
    }

    // Parallel polylines return error.
    let par = poly(vec![utm(0.0, 5.0, 10.0), utm(20.0, 5.0, 10.0)], false);
    assert!(intersect_and_trim_two_polylines(
        &q1,
        0,
        TrimKeepSide::KeepStart,
        &par,
        0,
        TrimKeepSide::KeepEnd,
        false,
        false,
    )
    .is_err());

    Ok(())
}

#[test]
fn intersect_and_trim_same_polyline_open_and_closed_utm() -> Result<(), GeomError> {
    // Self-crossing open polyline:
    // v0=(0,0,100) -> v1=(20,0,120) -> v2=(10,10,130) -> v3=(10,-10,150)
    // seg 0 (v0->v1) intersects seg 2 (v2->v3) at (10, 0); Z1=110, Z2=140.
    let loop_open = poly(
        vec![
            utm(0.0, 0.0, 100.0),
            utm(20.0, 0.0, 120.0),
            utm(10.0, 10.0, 130.0),
            utm(10.0, -10.0, 150.0),
        ],
        false,
    );

    // Keep outer arms (KeepStart on seg 0, KeepEnd on seg 2) with Z1 -> [v0, (10,0,110), v3].
    let trimmed_arms = intersect_and_trim_same_polyline(
        &loop_open,
        0,
        TrimKeepSide::KeepStart,
        2,
        TrimKeepSide::KeepEnd,
        false,
    )?;
    assert!(!trimmed_arms.closed);
    assert_eq!(trimmed_arms.vertices.len(), 3);
    assert!(trimmed_arms.vertices[0].distance_3d(utm(0.0, 0.0, 100.0)) < EPS);
    assert!(trimmed_arms.vertices[1].distance_3d(utm(10.0, 0.0, 110.0)) < EPS);
    assert!(trimmed_arms.vertices[2].distance_3d(utm(10.0, -10.0, 150.0)) < EPS);

    // Keep inner loop (KeepEnd on seg 0, KeepStart on seg 2) with Z2 -> closed triangle.
    let trimmed_loop = intersect_and_trim_same_polyline(
        &loop_open,
        0,
        TrimKeepSide::KeepEnd,
        2,
        TrimKeepSide::KeepStart,
        true,
    )?;
    assert!(trimmed_loop.closed);
    assert_eq!(trimmed_loop.vertices.len(), 3);
    assert!(trimmed_loop.vertices[0].distance_3d(utm(10.0, 0.0, 140.0)) < EPS);
    assert!(trimmed_loop.vertices[1].distance_3d(utm(20.0, 0.0, 120.0)) < EPS);
    assert!(trimmed_loop.vertices[2].distance_3d(utm(10.0, 10.0, 130.0)) < EPS);

    // Closed pentagon trimming seg 0 and seg 2 (extending to meet at (20, 0)).
    let closed_poly = poly(
        vec![
            utm(0.0, 0.0, 50.0),
            utm(10.0, 0.0, 50.0),
            utm(20.0, 5.0, 50.0),
            utm(20.0, 20.0, 50.0),
            utm(0.0, 20.0, 50.0),
        ],
        true,
    );
    let trimmed_closed = intersect_and_trim_same_polyline(
        &closed_poly,
        0,
        TrimKeepSide::KeepStart,
        2,
        TrimKeepSide::KeepEnd,
        false,
    )?;
    assert!(trimmed_closed.closed);
    assert_eq!(trimmed_closed.vertices.len(), 4);
    assert!(trimmed_closed.vertices[0].distance_3d(utm(20.0, 0.0, 50.0)) < EPS);
    assert!(trimmed_closed.vertices[1].distance_3d(utm(20.0, 20.0, 50.0)) < EPS);
    assert!(trimmed_closed.vertices[2].distance_3d(utm(0.0, 20.0, 50.0)) < EPS);
    assert!(trimmed_closed.vertices[3].distance_3d(utm(0.0, 0.0, 50.0)) < EPS);

    // Same segment or incompatible sides rejected.
    assert!(intersect_and_trim_same_polyline(
        &loop_open,
        0,
        TrimKeepSide::KeepStart,
        0,
        TrimKeepSide::KeepEnd,
        false,
    )
    .is_err());
    assert!(intersect_and_trim_same_polyline(
        &loop_open,
        0,
        TrimKeepSide::KeepStart,
        2,
        TrimKeepSide::KeepStart,
        false,
    )
    .is_err());

    Ok(())
}

#[test]
fn grade_units_apply_and_uniform_grade_utm() -> Result<(), GeomError> {
    // 1. Unit conversions & validation.
    assert!((grade_value_to_slope(10.0, GradeUnit::Percent)? - 0.1).abs() < EPS);
    assert!((grade_value_to_slope(-5.0, GradeUnit::Percent)? - (-0.05)).abs() < EPS);
    assert!((grade_value_to_slope(10.0, GradeUnit::RatioOneToN)? - 0.1).abs() < EPS);
    assert!((grade_value_to_slope(-4.0, GradeUnit::RatioOneToN)? - (-0.25)).abs() < EPS);
    assert!((grade_value_to_slope(45.0, GradeUnit::Degrees)? - 1.0).abs() < EPS);
    assert!((grade_value_to_slope(-45.0, GradeUnit::Degrees)? - (-1.0)).abs() < EPS);

    // Rejected invalid values.
    assert!(grade_value_to_slope(0.0, GradeUnit::RatioOneToN).is_err());
    assert!(grade_value_to_slope(90.0, GradeUnit::Degrees).is_err());
    assert!(grade_value_to_slope(-90.0, GradeUnit::Degrees).is_err());
    assert!(grade_value_to_slope(120.0, GradeUnit::Degrees).is_err());
    assert!(grade_value_to_slope(f64::NAN, GradeUnit::Percent).is_err());
    assert!(grade_value_to_slope(f64::INFINITY, GradeUnit::Percent).is_err());

    // 2. apply_grade_to_segment_range on middle range [1, 2, 3]; vertices 0 and 4 must stay untouched.
    let road = poly(
        vec![
            utm(0.0, 0.0, 99.0),     // outside range
            utm(10.0, 0.0, 100.0),   // anchor
            utm(20.0, 0.0, 150.0),   // dist 10 m -> Z = 101.0
            utm(50.0, 40.0, 160.0),  // dist 50 m (30,40) -> Z = 106.0
            utm(100.0, 40.0, 200.0), // outside range
        ],
        false,
    );

    let g_pct = apply_grade_to_segment_range(&road, &[1, 2, 3], 10.0, GradeUnit::Percent)?;
    let g_ratio = apply_grade_to_segment_range(&road, &[1, 2, 3], 10.0, GradeUnit::RatioOneToN)?;
    let g_deg = apply_grade_to_segment_range(
        &road,
        &[1, 2, 3],
        0.1_f64.atan().to_degrees(),
        GradeUnit::Degrees,
    )?;

    for graded in [&g_pct, &g_ratio, &g_deg] {
        assert!((graded.vertices[0].z - 99.0).abs() < EPS);
        assert!((graded.vertices[1].z - 100.0).abs() < EPS);
        assert!((graded.vertices[2].z - 101.0).abs() < EPS);
        assert!((graded.vertices[3].z - 106.0).abs() < EPS);
        assert!((graded.vertices[4].z - 200.0).abs() < EPS);
        // XY coordinates untouched.
        for (a, b) in graded.vertices.iter().zip(road.vertices.iter()) {
            assert!((a.x - b.x).abs() < EPS);
            assert!((a.y - b.y).abs() < EPS);
        }
    }

    // 3. apply_uniform_grade_to_segment_range on unequal horizontal distances:
    //    range [1, 2, 3, 4] with distances 10 m, 30 m, 60 m (total 100 m), Z: 100 -> 120.
    //    Expected Z: v1=100, v2=102, v3=108, v4=120; v0 outside range stays 77.5.
    let uneven = poly(
        vec![
            utm(-10.0, 0.0, 77.5),
            utm(0.0, 0.0, 100.0),
            utm(10.0, 0.0, 199.0),
            utm(40.0, 0.0, 50.0),
            utm(100.0, 0.0, 120.0),
        ],
        false,
    );
    let uniform = apply_uniform_grade_to_segment_range(&uneven, &[1, 2, 3, 4])?;
    assert!((uniform.vertices[0].z - 77.5).abs() < EPS);
    assert!((uniform.vertices[1].z - 100.0).abs() < EPS);
    assert!((uniform.vertices[2].z - 102.0).abs() < EPS);
    assert!((uniform.vertices[3].z - 108.0).abs() < EPS);
    assert!((uniform.vertices[4].z - 120.0).abs() < EPS);

    Ok(())
}

#[test]
fn rotate_segment_midpoint_and_arbitrary_pivot_utm() -> Result<(), GeomError> {
    // Open polyline: v0=(0,0,10) -> v1=(10,0,15) -> v2=(30,0,25) -> v3=(40,0,30)
    // Rotate seg 1 [v1=(10,0,15), v2=(30,0,25)] by +90° CW around midpoint (20, 0, 20):
    // v1 (-10, 0) rotated 90° CW -> (0, +10) => (20, 10, 15)
    // v2 (+10, 0) rotated 90° CW -> (0, -10) => (20, -10, 25)
    let line = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 15.0),
            utm(30.0, 0.0, 25.0),
            utm(40.0, 0.0, 30.0),
        ],
        false,
    );
    let midpoint = utm(20.0, 0.0, 20.0);
    let rot_mid = rotate_polyline_segment(&line, 1, midpoint, FRAC_PI_2)?;
    assert!(rot_mid.vertices[0].distance_3d(line.vertices[0]) < EPS);
    assert!(rot_mid.vertices[1].distance_3d(utm(20.0, 10.0, 15.0)) < EPS);
    assert!(rot_mid.vertices[2].distance_3d(utm(20.0, -10.0, 25.0)) < EPS);
    assert!(rot_mid.vertices[3].distance_3d(line.vertices[3]) < EPS);

    // Rotate around arbitrary external pivot (10, 10, 999) by -90° CW (= +90° CCW):
    // v1=(10,0) relative=(0,-10) -> rx = 0*0 + (-10)*(-1) = +10, ry = -0*(-1) + (-10)*0 = 0 => (20, 10, 15)
    // v2=(30,0) relative=(20,-10) -> rx = +10, ry = +20 => (20, 30, 25)
    let ext_pivot = utm(10.0, 10.0, 999.0);
    let rot_ext = rotate_polyline_segment(&line, 1, ext_pivot, -FRAC_PI_2)?;
    assert!(rot_ext.vertices[1].distance_3d(utm(20.0, 10.0, 15.0)) < EPS);
    assert!(rot_ext.vertices[2].distance_3d(utm(20.0, 30.0, 25.0)) < EPS);

    // Closed polygon closing segment rotation updates last and first vertices.
    let tri = poly(
        vec![
            utm(0.0, 10.0, 50.0),
            utm(10.0, 0.0, 60.0),
            utm(0.0, 0.0, 70.0),
        ],
        true,
    );
    let rot_tri = rotate_polyline_segment(&tri, 2, utm(0.0, 0.0, 0.0), FRAC_PI_2)?;
    // seg 2 connects v2=(0,0,70) to v0=(0,10,50). Around (0,0), v2 stays (0,0,70), v0 -> (10,0,50).
    assert!(rot_tri.vertices[2].distance_3d(utm(0.0, 0.0, 70.0)) < EPS);
    assert!(rot_tri.vertices[0].distance_3d(utm(10.0, 0.0, 50.0)) < EPS);
    assert!(rot_tri.vertices[1].distance_3d(tri.vertices[1]) < EPS);

    // Non-finite angle or pivot rejected.
    assert!(rotate_polyline_segment(&line, 1, midpoint, f64::NAN).is_err());
    assert!(rotate_polyline_segment(&line, 1, Vec3::new(f64::INFINITY, 0.0, 0.0), 0.1).is_err());

    Ok(())
}
