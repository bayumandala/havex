use havex_geom::{
    filter_lasso_points_2d, point_matches_fence_2d, point_matches_polygon_world_xy,
    polyline_matches_fence_2d, polyline_matches_polygon_world_xy, wildcard_match_ci,
    BoundaryPolygon, FenceMatchMode, Polyline3D, Vec2, Vec3,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn concave_u_fence(ox: f64, oy: f64) -> Vec<Vec2> {
    // U-shaped concave polygon:
    // Outer width [0, 100], height [0, 100]; notch cut out at x in [30, 70], y in [30, 100].
    vec![
        Vec2::new(ox + 0.0, oy + 0.0),
        Vec2::new(ox + 100.0, oy + 0.0),
        Vec2::new(ox + 100.0, oy + 100.0),
        Vec2::new(ox + 70.0, oy + 100.0),
        Vec2::new(ox + 70.0, oy + 30.0),
        Vec2::new(ox + 30.0, oy + 30.0),
        Vec2::new(ox + 30.0, oy + 100.0),
        Vec2::new(ox + 0.0, oy + 100.0),
    ]
}

#[test]
fn fence_2d_modes_inside_crossing_both_and_concave_bay() {
    let fence = concave_u_fence(0.0, 0.0);
    let inside_only = FenceMatchMode::new(true, false);
    let crossing_only = FenceMatchMode::new(false, true);
    let both = FenceMatchMode::new(true, true);
    let neither = FenceMatchMode::new(false, false);

    // 1. Point tests: strictly inside left arm, on boundary, inside concave notch (outside).
    let pt_inside = Vec2::new(15.0, 50.0);
    let pt_boundary = Vec2::new(30.0, 50.0);
    let pt_notch_outside = Vec2::new(50.0, 60.0);

    assert!(point_matches_fence_2d(pt_inside, &fence, inside_only));
    assert!(!point_matches_fence_2d(pt_inside, &fence, crossing_only));
    assert!(point_matches_fence_2d(pt_inside, &fence, both));
    assert!(!point_matches_fence_2d(pt_inside, &fence, neither));

    assert!(point_matches_fence_2d(pt_boundary, &fence, inside_only));
    assert!(point_matches_fence_2d(pt_boundary, &fence, crossing_only));
    assert!(point_matches_fence_2d(pt_boundary, &fence, both));

    assert!(!point_matches_fence_2d(pt_notch_outside, &fence, both));

    // 2. Polyline completely inside the left arm.
    let inside_line = [Vec2::new(10.0, 10.0), Vec2::new(20.0, 80.0)];
    assert!(polyline_matches_fence_2d(
        &inside_line,
        false,
        &fence,
        inside_only
    ));
    assert!(!polyline_matches_fence_2d(
        &inside_line,
        false,
        &fence,
        crossing_only
    ));
    assert!(polyline_matches_fence_2d(&inside_line, false, &fence, both));

    // 3. Concave trap: both endpoints strictly inside the two arms, segment crosses the notch!
    let bridge_notch = [Vec2::new(15.0, 80.0), Vec2::new(85.0, 80.0)];
    assert!(!polyline_matches_fence_2d(
        &bridge_notch,
        false,
        &fence,
        inside_only
    ));
    assert!(polyline_matches_fence_2d(
        &bridge_notch,
        false,
        &fence,
        crossing_only
    ));
    assert!(polyline_matches_fence_2d(
        &bridge_notch,
        false,
        &fence,
        both
    ));

    // 4. Concave vertex-to-vertex chord across the notch (touches only at notch corners).
    let notch_chord = [Vec2::new(30.0, 100.0), Vec2::new(70.0, 100.0)];
    assert!(!polyline_matches_fence_2d(
        &notch_chord,
        false,
        &fence,
        inside_only
    ));
    assert!(polyline_matches_fence_2d(
        &notch_chord,
        false,
        &fence,
        crossing_only
    ));

    // 5. Line passing completely through bottom bar with both endpoints outside.
    let pass_through = [Vec2::new(-20.0, 15.0), Vec2::new(120.0, 15.0)];
    assert!(!polyline_matches_fence_2d(
        &pass_through,
        false,
        &fence,
        inside_only
    ));
    assert!(polyline_matches_fence_2d(
        &pass_through,
        false,
        &fence,
        crossing_only
    ));

    // 6. Closed polygon completely enclosing the fence -> Crossing only.
    let enclosing = [
        Vec2::new(-50.0, -50.0),
        Vec2::new(150.0, -50.0),
        Vec2::new(150.0, 150.0),
        Vec2::new(-50.0, 150.0),
    ];
    assert!(!polyline_matches_fence_2d(
        &enclosing,
        true,
        &fence,
        inside_only
    ));
    assert!(polyline_matches_fence_2d(
        &enclosing,
        true,
        &fence,
        crossing_only
    ));
    assert!(polyline_matches_fence_2d(&enclosing, true, &fence, both));

    // 7. Completely disjoint line -> matches nothing.
    let disjoint = [Vec2::new(120.0, 10.0), Vec2::new(140.0, 80.0)];
    assert!(!polyline_matches_fence_2d(&disjoint, false, &fence, both));
}

#[test]
fn filter_lasso_points_respects_min_deviation_and_endpoints_at_utm() {
    let base = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(25.0, 0.4), // deviation 0.4 < 1.0 -> drop
        Vec2::new(50.0, 0.9), // deviation 0.9 < 1.0 -> drop
        Vec2::new(75.0, 0.2), // deviation 0.2 < 1.0 -> drop
        Vec2::new(100.0, 0.0),
        Vec2::new(100.0, 50.0), // corner -> keep
        Vec2::new(50.0, 53.0),  // deviation 3.0 >= 1.0 -> keep
        Vec2::new(0.0, 50.0),
    ];

    let filtered_local = filter_lasso_points_2d(&base, 1.0);
    assert_eq!(filtered_local.first(), base.first());
    assert_eq!(filtered_local.last(), base.last());
    assert!(filtered_local.contains(&Vec2::new(100.0, 0.0)));
    assert!(filtered_local.contains(&Vec2::new(100.0, 50.0)));
    assert!(filtered_local.contains(&Vec2::new(50.0, 53.0)));
    assert!(!filtered_local.contains(&Vec2::new(25.0, 0.4)));
    assert!(!filtered_local.contains(&Vec2::new(50.0, 0.9)));

    // Minimum deviation 0.0 keeps all points unchanged.
    assert_eq!(filter_lasso_points_2d(&base, 0.0), base);

    // UTM translation invariance (< 1e-9 m).
    let utm_pts: Vec<Vec2> = base
        .iter()
        .map(|p| Vec2::new(p.x + UTM_E, p.y + UTM_N))
        .collect();
    let filtered_utm = filter_lasso_points_2d(&utm_pts, 1.0);
    assert_eq!(filtered_utm.len(), filtered_local.len());
    for (loc, utm) in filtered_local.iter().zip(filtered_utm.iter()) {
        let err_x = ((utm.x - UTM_E) - loc.x).abs();
        let err_y = ((utm.y - UTM_N) - loc.y).abs();
        assert!(err_x < 1e-9, "UTM X drift: {err_x}");
        assert!(err_y < 1e-9, "UTM Y drift: {err_y}");
    }
}

#[test]
fn world_xy_polygon_fence_utm_invariance_and_holes() {
    let make_fence = |ox: f64, oy: f64| BoundaryPolygon {
        exterior: concave_u_fence(ox, oy),
        holes: vec![vec![
            Vec2::new(ox + 10.0, oy + 5.0),
            Vec2::new(ox + 10.0, oy + 20.0),
            Vec2::new(ox + 25.0, oy + 20.0),
            Vec2::new(ox + 25.0, oy + 5.0),
        ]],
    };

    let fence_local = make_fence(0.0, 0.0);
    let fence_utm = make_fence(UTM_E, UTM_N);

    let inside_only = FenceMatchMode::new(true, false);
    let crossing_only = FenceMatchMode::new(false, true);
    let both = FenceMatchMode::new(true, true);

    // Point near boundary at sub-millimeter offset (1e-6 m inside vs outside) to verify f64 LocalFrame.
    let offsets = [
        (Vec3::new(15.0, 50.0, 120.0), true, false), // strictly inside arm
        (Vec3::new(15.0, 12.0, 120.0), false, false), // inside interior hole -> outside
        (Vec3::new(1e-6, 50.0, 120.0), true, false), // 1 um inside left edge
        (Vec3::new(-1e-6, 50.0, 120.0), false, false), // 1 um outside left edge
        (Vec3::new(50.0, 60.0, 120.0), false, false), // inside concave notch
        (Vec3::new(30.0, 50.0, 120.0), true, true),  // on boundary
    ];

    for (pt, exp_in, exp_cross) in offsets {
        let pt_utm = Vec3::new(pt.x + UTM_E, pt.y + UTM_N, pt.z);
        assert_eq!(
            point_matches_polygon_world_xy(pt, &fence_local, inside_only),
            exp_in
        );
        assert_eq!(
            point_matches_polygon_world_xy(pt_utm, &fence_utm, inside_only),
            exp_in
        );
        assert_eq!(
            point_matches_polygon_world_xy(pt, &fence_local, crossing_only),
            exp_cross
        );
        assert_eq!(
            point_matches_polygon_world_xy(pt_utm, &fence_utm, crossing_only),
            exp_cross
        );
    }

    // Polyline crossing the interior hole: endpoints inside exterior, but crosses hole -> Crossing, not Inside!
    let make_poly = |ox: f64, oy: f64, pts: &[(f64, f64)], closed: bool| Polyline3D {
        vertices: pts
            .iter()
            .map(|&(x, y)| Vec3::new(ox + x, oy + y, 100.0))
            .collect(),
        closed,
        layer: "PIT".to_string(),
        string_id: None,
    };

    let cross_hole_local = make_poly(0.0, 0.0, &[(5.0, 12.0), (28.0, 12.0)], false);
    let cross_hole_utm = make_poly(UTM_E, UTM_N, &[(5.0, 12.0), (28.0, 12.0)], false);
    assert!(!polyline_matches_polygon_world_xy(
        &cross_hole_local,
        &fence_local,
        inside_only
    ));
    assert!(!polyline_matches_polygon_world_xy(
        &cross_hole_utm,
        &fence_utm,
        inside_only
    ));
    assert!(polyline_matches_polygon_world_xy(
        &cross_hole_local,
        &fence_local,
        crossing_only
    ));
    assert!(polyline_matches_polygon_world_xy(
        &cross_hole_utm,
        &fence_utm,
        crossing_only
    ));

    // Polyline bridging the concave U-notch at UTM coordinates.
    let bridge_local = make_poly(0.0, 0.0, &[(15.0, 80.0), (85.0, 80.0)], false);
    let bridge_utm = make_poly(UTM_E, UTM_N, &[(15.0, 80.0), (85.0, 80.0)], false);
    assert!(!polyline_matches_polygon_world_xy(
        &bridge_local,
        &fence_local,
        inside_only
    ));
    assert!(!polyline_matches_polygon_world_xy(
        &bridge_utm,
        &fence_utm,
        inside_only
    ));
    assert!(polyline_matches_polygon_world_xy(
        &bridge_utm,
        &fence_utm,
        both
    ));
}

#[test]
fn wildcard_match_ci_handles_star_question_and_case() {
    assert!(wildcard_match_ci("PIT_*_CREST", "pit_08_crest"));
    assert!(wildcard_match_ci("pit_??_crest", "PIT_08_CREST"));
    assert!(!wildcard_match_ci("pit_?_crest", "PIT_08_CREST"));
    assert!(wildcard_match_ci("*", ""));
    assert!(wildcard_match_ci("***a***b***", "xxAyyBzz"));
    assert!(!wildcard_match_ci("a?c", "ac"));
    assert!(wildcard_match_ci("bench_?", "BENCH_1"));
    assert!(!wildcard_match_ci("bench_?", "BENCH_12"));
    assert!(wildcard_match_ci("", ""));
    assert!(!wildcard_match_ci("", "x"));
}
