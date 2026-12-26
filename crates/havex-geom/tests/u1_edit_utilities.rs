use havex_geom::{
    clip_point_to_polygon_2d, clip_polyline_to_polygon_2d, detect_embayed_sections,
    find_self_intersection_candidates, identify_spike_indices,
    polyline_touches_or_inside_polygon_2d, remove_duplicate_points, remove_embayed_section_manual,
    remove_embayed_sections_auto, remove_open_string_self_intersections, remove_spikes,
    set_open_polyline_at_point_to_boundary, set_polyline_to_boundary, smooth_approximation,
    smooth_line_bezier, smooth_string_default, trim_closed_polygon_to_boundary, BoundaryPolygon,
    BoundaryZMode, ClipPolygonMode, GeomError, LocalFrame, Polyline3D, PolylineSide, SetBoundaryOp,
    Vec2, Vec3, DEFAULT_DUPLICATE_POINT_TOL_M, MAX_BEZIER_SMOOTH_VERTICES,
    MAX_SET_BOUNDARY_INTERSECTIONS,
};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;
const EPS: f64 = 1e-9;

fn utm(dx: f64, dy: f64, z: f64) -> Vec3 {
    Vec3::new(UTM_E + dx, UTM_N + dy, z)
}

fn utm2(dx: f64, dy: f64) -> Vec2 {
    Vec2::new(UTM_E + dx, UTM_N + dy)
}

fn poly(vertices: Vec<Vec3>, closed: bool) -> Polyline3D {
    Polyline3D {
        vertices,
        closed,
        layer: "EDIT_UTIL_TEST".to_string(),
        string_id: Some("U1".to_string()),
    }
}

fn last_vertex(p: &Polyline3D) -> Vec3 {
    let Some(&v) = p.vertices.last() else {
        panic!("expected non-empty polyline");
    };
    v
}

fn poly_area_2d(p: &Polyline3D) -> f64 {
    if p.vertices.len() < 3 {
        return 0.0;
    }
    let Some(frame) = LocalFrame::from_points(&p.vertices) else {
        panic!("expected finite vertices");
    };
    let local: Vec<Vec2> = p.vertices.iter().map(|&v| frame.to_local(v).xy()).collect();
    let mut sum = 0.0;
    for i in 0..local.len() {
        let a = local[i];
        let b = local[(i + 1) % local.len()];
        sum += a.cross(b);
    }
    0.5 * sum.abs()
}

fn has_self_intersection_2d(p: &Polyline3D) -> bool {
    let n = p.vertices.len();
    if n < 4 {
        return false;
    }
    let Some(frame) = LocalFrame::from_points(&p.vertices) else {
        panic!("expected finite vertices");
    };
    let pts: Vec<Vec2> = p.vertices.iter().map(|&v| frame.to_local(v).xy()).collect();
    let seg_count = if p.closed { n } else { n - 1 };
    for i in 0..seg_count {
        let a0 = pts[i];
        let a1 = pts[(i + 1) % n];
        for j in (i + 2)..seg_count {
            if p.closed && i == 0 && j == seg_count - 1 {
                continue;
            }
            let b0 = pts[j];
            let b1 = pts[(j + 1) % n];
            let r = a1 - a0;
            let s = b1 - b0;
            let denom = r.cross(s);
            if denom.abs() <= 1e-12 {
                continue;
            }
            let qmp = b0 - a0;
            let t = qmp.cross(s) / denom;
            let u = qmp.cross(r) / denom;
            if t > 1e-9 && t < 1.0 - 1e-9 && u > 1e-9 && u < 1.0 - 1e-9 {
                return true;
            }
        }
    }
    false
}

#[test]
fn u1_remove_duplicate_points_open_closed_tol_and_guard() -> Result<(), GeomError> {
    // Open string with exact duplicate, 5e-7m near-duplicate, and 2e-6m distinct point.
    let open = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(0.0, 0.0, 10.0),
            utm(5e-7, 0.0, 10.0),
            utm(2e-6, 0.0, 10.0),
            utm(10.0, 0.0, 12.0),
        ],
        false,
    );

    let (clean_zero, removed_zero) = remove_duplicate_points(&open, 0.0)?;
    assert_eq!(removed_zero, 1);
    assert_eq!(clean_zero.vertices.len(), 4);

    let (clean_tol, removed_tol) = remove_duplicate_points(&open, DEFAULT_DUPLICATE_POINT_TOL_M)?;
    assert_eq!(removed_tol, 2);
    assert_eq!(clean_tol.vertices.len(), 3);
    assert!(clean_tol.vertices[0].distance_3d(utm(0.0, 0.0, 10.0)) < EPS);
    assert!(clean_tol.vertices[1].distance_3d(utm(2e-6, 0.0, 10.0)) < EPS);
    assert!(clean_tol.vertices[2].distance_3d(utm(10.0, 0.0, 12.0)) < EPS);

    // Closed polygon with internal duplicate + trailing wrap-around duplicate matching v[0].
    let closed = poly(
        vec![
            utm(0.0, 0.0, 50.0),
            utm(10.0, 0.0, 50.0),
            utm(10.0, 0.0, 50.0),
            utm(10.0, 10.0, 50.0),
            utm(0.0, 10.0, 50.0),
            utm(4e-7, -4e-7, 50.0),
        ],
        true,
    );
    let (clean_closed, removed_closed) =
        remove_duplicate_points(&closed, DEFAULT_DUPLICATE_POINT_TOL_M)?;
    assert_eq!(removed_closed, 2);
    assert!(clean_closed.closed);
    assert_eq!(clean_closed.vertices.len(), 4);
    assert_eq!(clean_closed.layer, "EDIT_UTIL_TEST");
    assert_eq!(clean_closed.string_id.as_deref(), Some("U1"));

    // Minimum Vertex Guard: open < 2 or closed < 3 after deduplication must fail.
    let open_collapse = poly(vec![utm(0.0, 0.0, 1.0), utm(1e-7, 0.0, 1.0)], false);
    assert!(matches!(
        remove_duplicate_points(&open_collapse, DEFAULT_DUPLICATE_POINT_TOL_M),
        Err(GeomError::InsufficientVertices {
            remaining: 1,
            minimum: 2,
            closed: false
        })
    ));

    let closed_collapse = poly(
        vec![
            utm(0.0, 0.0, 1.0),
            utm(10.0, 0.0, 1.0),
            utm(10.0, 5e-7, 1.0),
        ],
        true,
    );
    assert!(matches!(
        remove_duplicate_points(&closed_collapse, DEFAULT_DUPLICATE_POINT_TOL_M),
        Err(GeomError::InsufficientVertices {
            remaining: 2,
            minimum: 3,
            closed: true
        })
    ));

    // Invalid tolerance rejected.
    assert!(matches!(
        remove_duplicate_points(&open, -0.1),
        Err(GeomError::InvalidTolerance(_))
    ));
    assert!(matches!(
        remove_duplicate_points(&open, f64::NAN),
        Err(GeomError::InvalidTolerance(_))
    ));

    Ok(())
}

#[test]
fn u1_self_intersections_closed_candidates_and_open_loop_removal() -> Result<(), GeomError> {
    // Closed figure-8 bowtie in XY with distinct Z on crossing segments:
    // seg 0: (0,0,10) -> (10,10,20) crosses seg 2: (10,0,30) -> (0,10,40) at XY (5,5), Z = 15.
    let figure8 = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 10.0, 20.0),
            utm(10.0, 0.0, 30.0),
            utm(0.0, 10.0, 40.0),
        ],
        true,
    );
    let candidates = find_self_intersection_candidates(&figure8);
    assert_eq!(candidates.len(), 2);
    for c in &candidates {
        assert!(c.kept_polygon.closed);
        assert_eq!(c.kept_polygon.vertices.len(), 3);
        assert!(c.intersection_point.distance_3d(utm(5.0, 5.0, 15.0)) < EPS);
        assert!((poly_area_2d(&c.kept_polygon) - 25.0).abs() < EPS);
    }

    // Simple closed square has no self-intersections.
    let simple = poly(
        vec![
            utm(0.0, 0.0, 0.0),
            utm(10.0, 0.0, 0.0),
            utm(10.0, 10.0, 0.0),
            utm(0.0, 10.0, 0.0),
        ],
        true,
    );
    assert!(find_self_intersection_candidates(&simple).is_empty());

    // Open string with loop: seg 0 (0,0,10)->(10,0,20) crosses seg 3 (5,5,60)->(5,-5,70) at (5,0),
    // interpolating Z from the first segment: 10 + 0.5*(20-10) = 15.0.
    let open_loop = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 20.0),
            utm(10.0, 5.0, 50.0),
            utm(5.0, 5.0, 60.0),
            utm(5.0, -5.0, 70.0),
        ],
        false,
    );
    let (cleaned, removed_loops) = remove_open_string_self_intersections(&open_loop)?;
    assert_eq!(removed_loops, 1);
    assert!(!cleaned.closed);
    assert_eq!(cleaned.vertices.len(), 3);
    assert!(cleaned.vertices[0].distance_3d(utm(0.0, 0.0, 10.0)) < EPS);
    assert!(cleaned.vertices[1].distance_3d(utm(5.0, 0.0, 15.0)) < EPS);
    assert!(cleaned.vertices[2].distance_3d(utm(5.0, -5.0, 70.0)) < EPS);

    // Closed polygon rejected by open-string repair.
    assert!(matches!(
        remove_open_string_self_intersections(&figure8),
        Err(GeomError::InvalidParameter(_))
    ));

    Ok(())
}

#[test]
fn u1_spikes_cascading_open_preservation_and_guard() -> Result<(), GeomError> {
    // Pass 1: only v2=(12,100) is a spike (< 20 deg).
    // After removing v2, v1=(10,0) and v3=(1,0.5) both expose ~3.2 deg spikes and are removed in pass 2.
    // Open endpoints v0 and v4 are always preserved.
    let cascading = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 10.0),
            utm(12.0, 100.0, 10.0),
            utm(1.0, 0.5, 10.0),
            utm(20.0, 0.5, 10.0),
        ],
        false,
    );
    let first_pass = identify_spike_indices(&cascading, 20.0)?;
    assert_eq!(first_pass, vec![2]);

    let (cleaned, removed) = remove_spikes(&cascading, 20.0)?;
    assert_eq!(removed, 3);
    assert!(!cleaned.closed);
    assert_eq!(cleaned.vertices.len(), 2);
    assert!(cleaned.vertices[0].distance_3d(utm(0.0, 0.0, 10.0)) < EPS);
    assert!(cleaned.vertices[1].distance_3d(utm(20.0, 0.5, 10.0)) < EPS);

    // Closed polygon guard: sharp 3-vertex triangle cannot drop below 3 vertices.
    let sharp_tri = poly(
        vec![utm(0.0, 0.0, 5.0), utm(10.0, 0.0, 5.0), utm(10.0, 0.5, 5.0)],
        true,
    );
    assert!(matches!(
        remove_spikes(&sharp_tri, 20.0),
        Err(GeomError::InsufficientVertices {
            minimum: 3,
            closed: true,
            ..
        })
    ));

    // Invalid spike angle rejected.
    assert!(matches!(
        identify_spike_indices(&cascading, 0.0),
        Err(GeomError::InvalidParameter(_))
    ));
    assert!(matches!(
        identify_spike_indices(&cascading, 181.0),
        Err(GeomError::InvalidParameter(_))
    ));

    Ok(())
}

#[test]
fn u1_embayed_sections_auto_preview_parity_and_manual() -> Result<(), GeomError> {
    // Closed polygon: [0..20]x[0..20] square with:
    // - bottom-edge bay (neck width = 2.0 between (9,0) and (11,0), dipping to (9,8),(11,8))
    // - sharp spike on top edge at idx 8: (10,20) -> (10.1, 35.0) -> (10.4, 20.0)
    let bay_and_spike = poly(
        vec![
            utm(0.0, 0.0, 10.0),   // 0
            utm(9.0, 0.0, 10.0),   // 1 (bay start)
            utm(9.0, 8.0, 10.0),   // 2 (bay interior)
            utm(11.0, 8.0, 10.0),  // 3 (bay interior)
            utm(11.0, 0.0, 10.0),  // 4 (bay end)
            utm(20.0, 0.0, 10.0),  // 5
            utm(20.0, 20.0, 10.0), // 6
            utm(10.4, 20.0, 10.0), // 7
            utm(10.1, 35.0, 10.0), // 8 (sharp spike)
            utm(10.0, 20.0, 10.0), // 9
            utm(0.0, 20.0, 10.0),  // 10
        ],
        true,
    );

    // Without spike pre-filter: preview indices match auto-apply removal count.
    let regions_no_spike = detect_embayed_sections(&bay_and_spike, 3.0, None)?;
    assert!(!regions_no_spike.is_empty());
    let preview_count_no_spike: usize = regions_no_spike
        .iter()
        .map(|r| r.removed_indices.len())
        .sum();
    assert!(regions_no_spike
        .iter()
        .any(|r| r.removed_indices.contains(&2) && r.removed_indices.contains(&3)));

    let (auto_no_spike, removed_no_spike) =
        remove_embayed_sections_auto(&bay_and_spike, 3.0, None)?;
    assert_eq!(removed_no_spike, preview_count_no_spike);
    assert!(auto_no_spike.closed);
    assert!(auto_no_spike.vertices.len() >= 3);

    // With spike pre-filter (< 20 deg): detects both spike (idx 8) and bay (2, 3),
    // and total removed == spike_removed + embayed_removed.
    let spike_only = identify_spike_indices(&bay_and_spike, 20.0)?;
    assert!(spike_only.contains(&8));
    let regions_with_spike = detect_embayed_sections(&bay_and_spike, 3.0, Some(20.0))?;
    let embayed_preview_count: usize = regions_with_spike
        .iter()
        .map(|r| r.removed_indices.len())
        .sum();
    let (_, spike_removed) = remove_spikes(&bay_and_spike, 20.0)?;
    let (auto_with_spike, total_removed) =
        remove_embayed_sections_auto(&bay_and_spike, 3.0, Some(20.0))?;
    assert_eq!(total_removed, spike_removed + embayed_preview_count);
    assert!(auto_with_spike.closed);
    assert!(auto_with_spike.vertices.len() >= 3);

    // Small-polygon collapse guard: 2m x 2m square with max_neck_width = 10m must stay >= 3 vertices.
    let tiny_sq = poly(
        vec![
            utm(0.0, 0.0, 0.0),
            utm(2.0, 0.0, 0.0),
            utm(2.0, 2.0, 0.0),
            utm(0.0, 2.0, 0.0),
        ],
        true,
    );
    let tiny_regions = detect_embayed_sections(&tiny_sq, 10.0, None)?;
    let (tiny_after, tiny_removed) = remove_embayed_sections_auto(&tiny_sq, 10.0, None)?;
    assert_eq!(
        tiny_removed,
        tiny_regions
            .iter()
            .map(|r| r.removed_indices.len())
            .sum::<usize>()
    );
    assert!(tiny_after.vertices.len() >= 3);

    // Manual embayed removal: closed hexagon keep_alternate false vs true.
    let hex = poly(
        vec![
            utm(0.0, 0.0, 1.0),
            utm(5.0, 0.0, 2.0),
            utm(8.0, 3.0, 3.0),
            utm(8.0, 7.0, 4.0),
            utm(5.0, 10.0, 5.0),
            utm(0.0, 10.0, 6.0),
        ],
        true,
    );
    let side_a = remove_embayed_section_manual(&hex, 1, 4, false)?;
    let side_b = remove_embayed_section_manual(&hex, 1, 4, true)?;
    assert!(side_a.closed);
    assert!(side_b.closed);
    assert_eq!(side_a.vertices.len(), 4);
    assert_eq!(side_b.vertices.len(), 4);
    assert_ne!(side_a.vertices, side_b.vertices);

    Ok(())
}

#[test]
fn u1_smooth_string_approx_and_bezier_utm_cap_and_guards() -> Result<(), GeomError> {
    let open = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 5.0, 12.0),
            utm(20.0, 0.0, 14.0),
            utm(30.0, 8.0, 16.0),
        ],
        false,
    );

    let smoothed = smooth_string_default(&open)?;
    assert!(!smoothed.closed);
    assert!(smoothed.vertices.len() > open.vertices.len());
    assert!(smoothed.vertices[0].distance_3d(open.vertices[0]) < EPS);
    assert!(last_vertex(&smoothed).distance_3d(last_vertex(&open)) < EPS);

    let approx = smooth_approximation(&open, 5.0)?;
    assert!(!approx.closed);
    assert!(approx.vertices.len() >= open.vertices.len() * 4);
    assert!(approx.vertices[0].distance_3d(open.vertices[0]) < EPS);
    assert!(last_vertex(&approx).distance_3d(last_vertex(&open)) < EPS);
    assert!(matches!(
        smooth_approximation(&open, 0.5),
        Err(GeomError::InvalidParameter(_))
    ));

    // Bezier: passes through every original vertex within < 1e-9 m & returns control points.
    let bez = smooth_line_bezier(&open, 6.0, 10)?;
    assert_eq!(bez.effective_multiplier, 10);
    assert!(!bez.control_points.is_empty());
    assert!(bez.control_points.iter().all(|c| c.is_finite()));
    for (idx, &orig) in open.vertices.iter().enumerate() {
        let out_v = bez.polyline.vertices[idx * bez.effective_multiplier];
        assert!(out_v.distance_3d(orig) < EPS);
    }

    // Closed Bezier passes through all vertices and stays closed.
    let closed_tri = poly(
        vec![
            utm(0.0, 0.0, 5.0),
            utm(20.0, 0.0, 6.0),
            utm(10.0, 15.0, 7.0),
        ],
        true,
    );
    let bez_closed = smooth_line_bezier(&closed_tri, 6.0, 8)?;
    assert!(bez_closed.polyline.closed);
    assert_eq!(bez_closed.polyline.vertices.len(), 24);
    for (idx, &orig) in closed_tri.vertices.iter().enumerate() {
        assert!(bez_closed.polyline.vertices[idx * 8].distance_3d(orig) < EPS);
    }

    // Degenerate U-turn (180 deg) + zero-length segment safety (no NaN, endpoints preserved).
    let degen = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 10.0),
            utm(10.0, 0.0, 10.0), // zero-length segment
            utm(0.0, 0.0, 10.0),  // 180-deg U-turn
            utm(0.0, 10.0, 12.0),
        ],
        false,
    );
    let bez_degen = smooth_line_bezier(&degen, 6.0, 5)?;
    assert!(bez_degen.polyline.vertices.iter().all(|v| v.is_finite()));
    assert!(bez_degen.control_points.iter().all(|c| c.is_finite()));
    assert!(bez_degen.polyline.vertices[0].distance_3d(degen.vertices[0]) < EPS);
    assert!(last_vertex(&bez_degen.polyline).distance_3d(last_vertex(&degen)) < EPS);

    // Hard cap <= 4093 vertices with effective_multiplier auto-reduction.
    let long_verts: Vec<Vec3> = (0..500)
        .map(|i| utm(i as f64 * 2.0, (i % 2) as f64, 10.0))
        .collect();
    let long_open = poly(long_verts, false);
    let bez_capped = smooth_line_bezier(&long_open, 6.0, 20)?;
    assert!(bez_capped.polyline.vertices.len() <= MAX_BEZIER_SMOOTH_VERTICES);
    assert!(bez_capped.effective_multiplier < 20);
    assert_eq!(bez_capped.effective_multiplier, 8); // floor((4093 - 1) / 499) = 8

    // > 4093 input vertices rejected.
    let too_many_verts: Vec<Vec3> = (0..=MAX_BEZIER_SMOOTH_VERTICES)
        .map(|i| utm(i as f64, 0.0, 0.0))
        .collect();
    let too_many = poly(too_many_verts, false);
    assert!(matches!(
        smooth_line_bezier(&too_many, 6.0, 1),
        Err(GeomError::InvalidParameter(_))
    ));

    Ok(())
}

#[test]
fn u1_clip_to_polygon_2d_open_concave_hole_annulus_and_points() -> Result<(), GeomError> {
    // Concave L-shaped boundary [0..20]x[0..20] minus [10..20]x[10..20] (300 m^2)
    // with interior hole [2..6]x[2..6] (16 m^2), net area = 284 m^2.
    let l_boundary = BoundaryPolygon {
        exterior: vec![
            utm2(0.0, 0.0),
            utm2(20.0, 0.0),
            utm2(20.0, 10.0),
            utm2(10.0, 10.0),
            utm2(10.0, 20.0),
            utm2(0.0, 20.0),
        ],
        holes: vec![vec![
            utm2(2.0, 2.0),
            utm2(2.0, 6.0),
            utm2(6.0, 6.0),
            utm2(6.0, 2.0),
        ]],
    };
    assert!((l_boundary.area_2d() - 284.0).abs() < EPS);

    // 1. Open string across y = 4.0 from x = -5 to x = 25 with linear Z = 10 + x.
    let open = poly(vec![utm(-5.0, 4.0, 5.0), utm(25.0, 4.0, 35.0)], false);
    let inside_open =
        clip_polyline_to_polygon_2d(&open, &l_boundary, ClipPolygonMode::DeleteOutside)?;
    // Inside intervals on x: [0, 2] and [6, 20].
    assert_eq!(inside_open.len(), 2);
    for seg in &inside_open {
        assert!(!seg.closed);
        for v in &seg.vertices {
            let x = v.x - UTM_E;
            assert!((v.z - (10.0 + x)).abs() < EPS);
        }
    }
    let outside_open =
        clip_polyline_to_polygon_2d(&open, &l_boundary, ClipPolygonMode::DeleteInside)?;
    // Outside intervals on x: [-5, 0], [2, 6] (inside hole), and [20, 25].
    assert_eq!(outside_open.len(), 3);
    let both_open = clip_polyline_to_polygon_2d(&open, &l_boundary, ClipPolygonMode::KeepBoth)?;
    assert_eq!(both_open.len(), 5);

    // 2. Closed polygon [4..16]x[4..16] (144 m^2) clipped against L-boundary with hole:
    // Overlap with L-exterior = [4..16]x[4..10] (72 m^2) + [4..10]x[10..16] (36 m^2) = 108 m^2.
    // Overlap with hole [2..6]x[2..6] = [4..6]x[4..6] (4 m^2).
    // Expected inside area = 104 m^2, outside area = 40 m^2.
    let subject = poly(
        vec![
            utm(4.0, 4.0, 10.0),
            utm(16.0, 4.0, 22.0),
            utm(16.0, 16.0, 22.0),
            utm(4.0, 16.0, 10.0),
        ],
        true,
    );
    let sub_in =
        clip_polyline_to_polygon_2d(&subject, &l_boundary, ClipPolygonMode::DeleteOutside)?;
    let sub_out =
        clip_polyline_to_polygon_2d(&subject, &l_boundary, ClipPolygonMode::DeleteInside)?;
    let sub_both = clip_polyline_to_polygon_2d(&subject, &l_boundary, ClipPolygonMode::KeepBoth)?;
    let area_in: f64 = sub_in.iter().map(poly_area_2d).sum();
    let area_out: f64 = sub_out.iter().map(poly_area_2d).sum();
    let area_both: f64 = sub_both.iter().map(poly_area_2d).sum();
    assert!((area_in - 104.0).abs() < EPS);
    assert!((area_out - 40.0).abs() < EPS);
    assert!((area_both - 144.0).abs() < EPS);
    for p in sub_in.iter().chain(sub_out.iter()) {
        assert!(p.closed);
        assert!(p.vertices.len() >= 3);
        // Check Z = 10 + (x - UTM_E) linearly interpolated along subject.
        for v in &p.vertices {
            let x = v.x - UTM_E;
            assert!((v.z - (10.0 + (x - 4.0))).abs() < EPS);
        }
    }

    // 3. Strict interior hole DeleteInside: outer [0..30]x[0..30] (900 m^2) minus inner [10..20]x[10..20] (100 m^2)
    // must partition into >= 2 valid simple closed rings totaling 800 m^2.
    let big_poly = poly(
        vec![
            utm(0.0, 0.0, 5.0),
            utm(30.0, 0.0, 5.0),
            utm(30.0, 30.0, 5.0),
            utm(0.0, 30.0, 5.0),
        ],
        true,
    );
    let inner_hole_bnd = BoundaryPolygon {
        exterior: vec![
            utm2(10.0, 10.0),
            utm2(20.0, 10.0),
            utm2(20.0, 20.0),
            utm2(10.0, 20.0),
        ],
        holes: Vec::new(),
    };
    let annulus =
        clip_polyline_to_polygon_2d(&big_poly, &inner_hole_bnd, ClipPolygonMode::DeleteInside)?;
    assert!(annulus.len() >= 2);
    let annulus_area: f64 = annulus.iter().map(poly_area_2d).sum();
    assert!((annulus_area - 800.0).abs() < EPS);
    for ring in &annulus {
        assert!(ring.closed);
        assert!(ring.vertices.len() >= 3);
        assert!(poly_area_2d(ring) >= 1e-10);
        assert!(!has_self_intersection_2d(ring));
    }

    // 4. Sliver discard: polygon strictly touching exterior edge has 0 inside pieces.
    let adjacent = poly(
        vec![
            utm(20.0, 0.0, 0.0),
            utm(25.0, 0.0, 0.0),
            utm(25.0, 5.0, 0.0),
            utm(20.0, 5.0, 0.0),
        ],
        true,
    );
    let sliver_in =
        clip_polyline_to_polygon_2d(&adjacent, &l_boundary, ClipPolygonMode::DeleteOutside)?;
    assert!(sliver_in.is_empty());

    // 5. Point clipping & fence-touches helper.
    let pt_in = utm(8.0, 8.0, 10.0);
    let pt_hole = utm(4.0, 4.0, 10.0);
    let pt_out = utm(15.0, 15.0, 10.0);
    assert!(clip_point_to_polygon_2d(
        pt_in,
        &l_boundary,
        ClipPolygonMode::DeleteOutside
    ));
    assert!(!clip_point_to_polygon_2d(
        pt_hole,
        &l_boundary,
        ClipPolygonMode::DeleteOutside
    ));
    assert!(clip_point_to_polygon_2d(
        pt_hole,
        &l_boundary,
        ClipPolygonMode::DeleteInside
    ));
    assert!(!clip_point_to_polygon_2d(
        pt_in,
        &l_boundary,
        ClipPolygonMode::DeleteInside
    ));
    assert!(clip_point_to_polygon_2d(
        pt_out,
        &l_boundary,
        ClipPolygonMode::KeepBoth
    ));

    assert!(polyline_touches_or_inside_polygon_2d(&open, &l_boundary));
    let far_out = poly(vec![utm(100.0, 100.0, 0.0), utm(120.0, 100.0, 0.0)], false);
    assert!(!polyline_touches_or_inside_polygon_2d(
        &far_out,
        &l_boundary
    ));

    Ok(())
}

#[test]
fn u1_set_polyline_to_boundary_modes_z_guards_and_limit() -> Result<(), GeomError> {
    // Boundary: x = 10.0 from y = 0 (z = 100) to y = 20 (z = 120). At y = 10, boundary Z = 110.
    let boundary = poly(vec![utm(10.0, 0.0, 100.0), utm(10.0, 20.0, 120.0)], false);

    // Crossing line along y = 10.0: x=0 (z=10) -> x=20 (z=30). At x=10, original Z = 20.
    let crossing = poly(vec![utm(0.0, 10.0, 10.0), utm(20.0, 10.0, 30.0)], false);

    // SetAuto trims EndSide to x=10 with UseOriginalZ (z=20) vs UseBoundaryZ (z=110).
    let Some(trim_orig_z) = set_polyline_to_boundary(
        &crossing,
        &boundary,
        PolylineSide::EndSide,
        SetBoundaryOp::SetAuto,
        BoundaryZMode::UseOriginalZ,
    )?
    else {
        panic!("should trim");
    };
    assert!(trim_orig_z.vertices[1].distance_3d(utm(10.0, 10.0, 20.0)) < EPS);

    let Some(trim_bnd_z) = set_polyline_to_boundary(
        &crossing,
        &boundary,
        PolylineSide::StartSide,
        SetBoundaryOp::TrimOnly,
        BoundaryZMode::UseBoundaryZ,
    )?
    else {
        panic!("should trim start side");
    };
    assert!(trim_bnd_z.vertices[0].distance_3d(utm(10.0, 10.0, 110.0)) < EPS);
    assert!(trim_bnd_z.vertices[1].distance_3d(utm(20.0, 10.0, 30.0)) < EPS);

    // TrimOnly guard leaving < 2 vertices (intersection right at StartSide v0).
    let touch_start = poly(vec![utm(10.0, 10.0, 10.0), utm(20.0, 10.0, 30.0)], false);
    assert!(matches!(
        set_polyline_to_boundary(
            &touch_start,
            &boundary,
            PolylineSide::EndSide,
            SetBoundaryOp::TrimOnly,
            BoundaryZMode::UseOriginalZ
        ),
        Err(GeomError::InsufficientVertices {
            minimum: 2,
            closed: false,
            ..
        })
    ));

    // Extend: non-crossing open line from x=0 (z=10) to x=5 (z=15), pointing East toward x=10.
    // Extrapolated original Z at x=10 is 20.0; boundary Z at y=10 is 110.0.
    let short_line = poly(vec![utm(0.0, 10.0, 10.0), utm(5.0, 10.0, 15.0)], false);
    let Some(ext_orig) = set_polyline_to_boundary(
        &short_line,
        &boundary,
        PolylineSide::EndSide,
        SetBoundaryOp::SetAuto,
        BoundaryZMode::UseOriginalZ,
    )?
    else {
        panic!("should extend");
    };
    assert!(ext_orig.vertices[1].distance_3d(utm(10.0, 10.0, 20.0)) < EPS);

    let Some(ext_bnd) = set_polyline_to_boundary(
        &short_line,
        &boundary,
        PolylineSide::EndSide,
        SetBoundaryOp::ExtendOnly,
        BoundaryZMode::UseBoundaryZ,
    )?
    else {
        panic!("should extend");
    };
    assert!(ext_bnd.vertices[1].distance_3d(utm(10.0, 10.0, 110.0)) < EPS);

    // Pointing away from boundary -> Ok(None).
    assert_eq!(
        set_polyline_to_boundary(
            &short_line,
            &boundary,
            PolylineSide::StartSide,
            SetBoundaryOp::ExtendOnly,
            BoundaryZMode::UseOriginalZ
        )?,
        None
    );

    // Zero-XY end segment -> Ok(None) without NaN.
    let zero_xy_end = poly(
        vec![
            utm(0.0, 10.0, 10.0),
            utm(5.0, 10.0, 15.0),
            utm(5.0, 10.0, 25.0),
        ],
        false,
    );
    assert_eq!(
        set_polyline_to_boundary(
            &zero_xy_end,
            &boundary,
            PolylineSide::EndSide,
            SetBoundaryOp::ExtendOnly,
            BoundaryZMode::UseOriginalZ
        )?,
        None
    );

    // Collinear boundary overlap must not divide by zero or fail.
    let collinear_bnd = poly(vec![utm(5.0, 10.0, 100.0), utm(15.0, 10.0, 100.0)], false);
    let _ = set_polyline_to_boundary(
        &short_line,
        &collinear_bnd,
        PolylineSide::EndSide,
        SetBoundaryOp::SetAuto,
        BoundaryZMode::UseOriginalZ,
    )?;

    // > 1000 isolated intersections rejected.
    let mut zigzag_verts = Vec::with_capacity(MAX_SET_BOUNDARY_INTERSECTIONS + 5);
    for i in 0..=(MAX_SET_BOUNDARY_INTERSECTIONS + 2) {
        let x = i as f64;
        let y = if i % 2 == 0 { 0.0 } else { 20.0 };
        zigzag_verts.push(utm(x, y, 10.0));
    }
    let zigzag_bnd = poly(zigzag_verts, false);
    let long_horiz = poly(
        vec![
            utm(-1.0, 10.0, 10.0),
            utm((MAX_SET_BOUNDARY_INTERSECTIONS + 5) as f64, 10.0, 10.0),
        ],
        false,
    );
    assert!(matches!(
        set_polyline_to_boundary(
            &long_horiz,
            &zigzag_bnd,
            PolylineSide::EndSide,
            SetBoundaryOp::SetAuto,
            BoundaryZMode::UseOriginalZ
        ),
        Err(GeomError::InvalidParameter(_))
    ));

    Ok(())
}

#[test]
fn u1_trim_closed_polygon_to_boundary_converts_to_open_line_utm() -> Result<(), GeomError> {
    // Closed rectangle [0..20] x [0..20] with linear Z = 10 + x.
    let rect = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(20.0, 0.0, 30.0),
            utm(20.0, 20.0, 30.0),
            utm(0.0, 20.0, 10.0),
        ],
        true,
    );
    // Open boundary at x = 10 from y = -5 (z = 100) to y = 25 (z = 130):
    // at y = 0 -> boundary Z = 105; at y = 20 -> boundary Z = 125.
    let bnd_line = poly(vec![utm(10.0, -5.0, 100.0), utm(10.0, 25.0, 130.0)], false);

    // 1. TrimOnly clicking right side (x=18, y=10) -> removes right arc, keeps left arc as open line.
    let Some(left_orig_z) = trim_closed_polygon_to_boundary(
        &rect,
        &bnd_line,
        utm(18.0, 10.0, 20.0),
        SetBoundaryOp::TrimOnly,
        BoundaryZMode::UseOriginalZ,
    )?
    else {
        panic!("expected polygon trim to open line");
    };
    assert!(!left_orig_z.closed);
    assert_eq!(left_orig_z.vertices.len(), 4);
    assert!(left_orig_z.vertices[0].distance_3d(utm(10.0, 20.0, 20.0)) < EPS);
    assert!(left_orig_z.vertices[1].distance_3d(utm(0.0, 20.0, 10.0)) < EPS);
    assert!(left_orig_z.vertices[2].distance_3d(utm(0.0, 0.0, 10.0)) < EPS);
    assert!(left_orig_z.vertices[3].distance_3d(utm(10.0, 0.0, 20.0)) < EPS);

    // 2. SetAuto clicking left side (x=2, y=10) with UseBoundaryZ -> keeps right arc with boundary Z.
    let Some(right_bnd_z) = trim_closed_polygon_to_boundary(
        &rect,
        &bnd_line,
        utm(2.0, 10.0, 10.0),
        SetBoundaryOp::SetAuto,
        BoundaryZMode::UseBoundaryZ,
    )?
    else {
        panic!("expected polygon set_auto trim");
    };
    assert!(!right_bnd_z.closed);
    assert_eq!(right_bnd_z.vertices.len(), 4);
    assert!(right_bnd_z.vertices[0].distance_3d(utm(10.0, 0.0, 105.0)) < EPS);
    assert!(right_bnd_z.vertices[1].distance_3d(utm(20.0, 0.0, 30.0)) < EPS);
    assert!(right_bnd_z.vertices[2].distance_3d(utm(20.0, 20.0, 30.0)) < EPS);
    assert!(right_bnd_z.vertices[3].distance_3d(utm(10.0, 20.0, 125.0)) < EPS);

    // 3. Closed boundary polygon cutting closed rectangle -> open line.
    let bnd_poly = poly(
        vec![
            utm(10.0, -5.0, 50.0),
            utm(30.0, -5.0, 50.0),
            utm(30.0, 25.0, 50.0),
            utm(10.0, 25.0, 50.0),
        ],
        true,
    );
    let Some(cut_by_poly) = trim_closed_polygon_to_boundary(
        &rect,
        &bnd_poly,
        utm(20.0, 10.0, 30.0),
        SetBoundaryOp::TrimOnly,
        BoundaryZMode::UseBoundaryZ,
    )?
    else {
        panic!("expected polygon trimmed by closed boundary");
    };
    assert!(!cut_by_poly.closed);
    assert!(cut_by_poly.vertices[0].distance_3d(utm(10.0, 20.0, 50.0)) < EPS);
    assert!(cut_by_poly.vertices[3].distance_3d(utm(10.0, 0.0, 50.0)) < EPS);

    // 4. Boundary passing directly through two polygon vertices (diagonal v0 -> v2):
    // must deduplicate vertex hits and apply BoundaryZ without duplicate vertical endpoints.
    let diag_bnd = poly(vec![utm(-5.0, -5.0, 200.0), utm(25.0, 25.0, 200.0)], false);
    let Some(diag_trimmed) = trim_closed_polygon_to_boundary(
        &rect,
        &diag_bnd,
        utm(18.0, 2.0, 10.0),
        SetBoundaryOp::TrimOnly,
        BoundaryZMode::UseBoundaryZ,
    )?
    else {
        panic!("expected diagonal vertex-pass trim");
    };
    assert!(!diag_trimmed.closed);
    assert_eq!(diag_trimmed.vertices.len(), 3);
    assert!(diag_trimmed.vertices[0].distance_3d(utm(20.0, 20.0, 200.0)) < EPS);
    assert!(diag_trimmed.vertices[1].distance_3d(utm(0.0, 20.0, 10.0)) < EPS);
    assert!(diag_trimmed.vertices[2].distance_3d(utm(0.0, 0.0, 200.0)) < EPS);

    // 5. Fewer than 2 intersections (0 or 1 hit) -> Ok(None).
    let one_hit_bnd = poly(vec![utm(10.0, -5.0, 50.0), utm(10.0, 10.0, 50.0)], false);
    assert_eq!(
        trim_closed_polygon_to_boundary(
            &rect,
            &one_hit_bnd,
            utm(18.0, 10.0, 10.0),
            SetBoundaryOp::TrimOnly,
            BoundaryZMode::UseOriginalZ,
        )?,
        None
    );

    // 6. ExtendOnly on closed polygon -> Ok(None).
    assert_eq!(
        trim_closed_polygon_to_boundary(
            &rect,
            &bnd_line,
            utm(18.0, 10.0, 10.0),
            SetBoundaryOp::ExtendOnly,
            BoundaryZMode::UseOriginalZ,
        )?,
        None
    );

    Ok(())
}

#[test]
fn u1_set_open_polyline_at_point_trims_clicked_interior_span() -> Result<(), GeomError> {
    // Horizontal boundary y = 0 from x = -5 to x = 45 (z = 100).
    let bnd = poly(vec![utm(-5.0, 0.0, 100.0), utm(45.0, 0.0, 100.0)], false);
    // Open polyline crossing y = 0 three times at x = 10, x = 20, x = 30:
    // (0, 5) -> (15, -5) [crosses at x=7.5? Let's use exact symmetric points]:
    // (5, 5) -> (15, -5) [x=10], (15, -5) -> (25, 5) [x=20], (25, 5) -> (35, -5) [x=30]
    let wave = poly(
        vec![
            utm(5.0, 5.0, 10.0),
            utm(15.0, -5.0, 20.0),
            utm(25.0, 5.0, 30.0),
            utm(35.0, -5.0, 40.0),
        ],
        false,
    );

    // Click interior span between x=20 and x=30 (near peak (25, 5)):
    // Must remove ONLY [x=20 .. x=30], returning 2 open polylines:
    // piece 0: (5,5) -> (15,-5) -> (20,0)
    // piece 1: (30,0) -> (35,-5)
    let Some(pieces) = set_open_polyline_at_point_to_boundary(
        &wave,
        &bnd,
        utm(25.0, 5.0, 30.0),
        PolylineSide::EndSide,
        SetBoundaryOp::TrimOnly,
        BoundaryZMode::UseOriginalZ,
    )?
    else {
        panic!("expected interior span trim");
    };
    assert_eq!(pieces.len(), 2);
    assert!(!pieces[0].closed && !pieces[1].closed);
    assert_eq!(pieces[0].vertices.len(), 3);
    assert!(pieces[0].vertices[0].distance_3d(utm(5.0, 5.0, 10.0)) < EPS);
    assert!(pieces[0].vertices[1].distance_3d(utm(15.0, -5.0, 20.0)) < EPS);
    assert!(pieces[0].vertices[2].distance_3d(utm(20.0, 0.0, 25.0)) < EPS);
    assert_eq!(pieces[1].vertices.len(), 2);
    assert!(pieces[1].vertices[0].distance_3d(utm(30.0, 0.0, 35.0)) < EPS);
    assert!(pieces[1].vertices[1].distance_3d(utm(35.0, -5.0, 40.0)) < EPS);

    // Click outer start span (near (6, 4)) -> trims only [v0 .. x=10], returns 1 piece.
    let Some(start_trim) = set_open_polyline_at_point_to_boundary(
        &wave,
        &bnd,
        utm(6.0, 4.0, 11.0),
        PolylineSide::StartSide,
        SetBoundaryOp::TrimOnly,
        BoundaryZMode::UseBoundaryZ,
    )?
    else {
        panic!("expected start span trim");
    };
    assert_eq!(start_trim.len(), 1);
    assert_eq!(start_trim[0].vertices.len(), 4);
    assert!(start_trim[0].vertices[0].distance_3d(utm(10.0, 0.0, 100.0)) < EPS);
    assert!(start_trim[0].vertices[3].distance_3d(utm(35.0, -5.0, 40.0)) < EPS);

    Ok(())
}
