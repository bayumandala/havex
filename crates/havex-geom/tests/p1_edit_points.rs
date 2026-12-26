use havex_geom::{
    delete_polyline_vertices, edit_polyline_z, filter_polyline_vertices, find_coincident_segments,
    find_coincident_vertices, identify_filtered_vertex_indices, insert_vertex_in_segment,
    min_vertices_for_polyline, move_polyline_vertex, reorder_polyline, resolve_constrained_point,
    resolve_vertex_path_indices, reverse_polyline, update_polyline_vertices_delta_z,
    DraftingConstraints, EditZMode, GeomError, Polyline3D, Vec3, VertexFilterMethod,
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
        layer: "EDIT_TEST".to_string(),
        string_id: Some("S1".to_string()),
    }
}

#[test]
fn constrained_point_utm_single_and_combined_constraints() -> Result<(), GeomError> {
    let reference = utm(123.456, 789.012, 120.5);
    let raw = Vec3::new(reference.x + 30.0, reference.y + 40.0, 135.25);

    // No constraints: exact pass-through.
    let unconstrained = resolve_constrained_point(reference, raw, &DraftingConstraints::default())?;
    assert_eq!(unconstrained, raw);

    // D only: lock 2D horizontal distance to 10.0 m along (30, 40) -> (+6, +8), Z preserved.
    let d_only = resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_distance_2d: Some(10.0),
            ..Default::default()
        },
    )?;
    let expected_d = Vec3::new(reference.x + 6.0, reference.y + 8.0, raw.z);
    assert!(d_only.distance_3d(expected_d) < EPS);

    // D only with zero cursor offset falls back to Grid North (+Y) at distance d.
    let d_zero_cursor = resolve_constrained_point(
        reference,
        reference,
        &DraftingConstraints {
            lock_distance_2d: Some(15.0),
            ..Default::default()
        },
    )?;
    assert!(
        d_zero_cursor.distance_3d(Vec3::new(reference.x, reference.y + 15.0, reference.z)) < EPS
    );

    // A only: lock Grid Azimuth 90° (+X / East), projects (+30, +40) -> (+30, 0).
    let a_east = resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_azimuth_deg: Some(90.0),
            ..Default::default()
        },
    )?;
    assert!(a_east.distance_3d(Vec3::new(reference.x + 30.0, reference.y, raw.z)) < EPS);

    // A only: cursor behind ray (azimuth 180° = South, cursor at +40 North) clamps to reference XY.
    let a_behind = resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_azimuth_deg: Some(180.0),
            ..Default::default()
        },
    )?;
    assert!(a_behind.distance_3d(Vec3::new(reference.x, reference.y, raw.z)) < EPS);

    // F only: lock Z elevation.
    let f_only = resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_z: Some(98.75),
            ..Default::default()
        },
    )?;
    assert!(f_only.distance_3d(Vec3::new(raw.x, raw.y, 98.75)) < EPS);

    // D + A + F combined: d = 25.0 m, Grid Azimuth = 30.0°, Z = 100.0 m.
    let combined = resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_distance_2d: Some(25.0),
            lock_azimuth_deg: Some(30.0),
            lock_z: Some(100.0),
        },
    )?;
    let expected_combined = Vec3::new(
        reference.x + 25.0 * 30.0_f64.to_radians().sin(),
        reference.y + 25.0 * 30.0_f64.to_radians().cos(),
        100.0,
    );
    assert!(combined.distance_3d(expected_combined) < EPS);

    // Invalid parameters rejected.
    assert!(resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_distance_2d: Some(-1.0),
            ..Default::default()
        },
    )
    .is_err());
    assert!(resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_azimuth_deg: Some(f64::NAN),
            ..Default::default()
        },
    )
    .is_err());
    assert!(resolve_constrained_point(
        reference,
        raw,
        &DraftingConstraints {
            lock_z: Some(f64::INFINITY),
            ..Default::default()
        },
    )
    .is_err());

    Ok(())
}

#[test]
fn edit_z_and_update_select_vertices_utm() -> Result<(), GeomError> {
    let p = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 12.5),
            utm(20.0, 5.0, 15.0),
        ],
        false,
    );

    let abs_p = edit_polyline_z(&p, EditZMode::Absolute, 100.0)?;
    assert_eq!(abs_p.vertices[0], utm(0.0, 0.0, 100.0));
    assert_eq!(abs_p.vertices[1], utm(10.0, 0.0, 100.0));
    assert_eq!(abs_p.vertices[2], utm(20.0, 5.0, 100.0));

    let rel_p = edit_polyline_z(&p, EditZMode::Relative, -2.5)?;
    assert!((rel_p.vertices[0].z - 7.5).abs() < EPS);
    assert!((rel_p.vertices[1].z - 10.0).abs() < EPS);
    assert!((rel_p.vertices[2].z - 12.5).abs() < EPS);

    // Duplicate index `1` must only shift vertex 1 once.
    let sel_p = update_polyline_vertices_delta_z(&p, &[1, 1, 2], 3.0)?;
    assert!((sel_p.vertices[0].z - 10.0).abs() < EPS);
    assert!((sel_p.vertices[1].z - 15.5).abs() < EPS);
    assert!((sel_p.vertices[2].z - 18.0).abs() < EPS);

    assert!(update_polyline_vertices_delta_z(&p, &[3], 1.0).is_err());
    assert!(edit_polyline_z(&p, EditZMode::Absolute, f64::NAN).is_err());

    Ok(())
}

#[test]
fn insert_and_coincidence_finders_multi_element_utm() -> Result<(), GeomError> {
    let open = poly(vec![utm(0.0, 0.0, 50.0), utm(20.0, 0.0, 50.0)], false);
    let mid = utm(10.0, 0.0, 50.0);
    let inserted_open = insert_vertex_in_segment(&open, 0, mid)?;
    assert_eq!(
        inserted_open.vertices,
        vec![utm(0.0, 0.0, 50.0), mid, utm(20.0, 0.0, 50.0)]
    );
    assert!(insert_vertex_in_segment(&open, 1, mid).is_err());

    let closed = poly(
        vec![
            utm(0.0, 0.0, 50.0),
            utm(20.0, 0.0, 50.0),
            utm(20.0, 20.0, 50.0),
        ],
        true,
    );
    let on_closing_edge = utm(10.0, 10.0, 50.0);
    let inserted_closed = insert_vertex_in_segment(&closed, 2, on_closing_edge)?;
    assert_eq!(inserted_closed.vertices.len(), 4);
    assert_eq!(inserted_closed.vertices[3], on_closing_edge);

    // Multi-element coincidence finder at UTM coordinates.
    let p0 = poly(vec![utm(0.0, 0.0, 50.0), utm(20.0, 0.0, 50.0)], false);
    let p1 = poly(
        vec![
            utm(20.0, 0.000_05, 50.0),
            utm(0.0, 0.0, 50.0),
            utm(0.0, 20.0, 50.0),
        ],
        true,
    );
    let p2_diff_z = poly(vec![utm(0.0, 0.0, 55.0), utm(20.0, 0.0, 55.0)], false);

    let polys = vec![p0, p1, p2_diff_z];

    let v_hits = find_coincident_vertices(&polys, utm(20.0, 0.0, 50.0), 1e-4);
    assert_eq!(v_hits, vec![(0, 1), (1, 0)]);

    let seg_hits = find_coincident_segments(&polys, utm(10.0, 0.0, 50.0), 1e-4);
    assert_eq!(seg_hits, vec![(0, 0), (1, 0)]);

    Ok(())
}

#[test]
fn delete_min_vertex_guard_and_path_resolution() -> Result<(), GeomError> {
    assert_eq!(min_vertices_for_polyline(false), 2);
    assert_eq!(min_vertices_for_polyline(true), 3);

    let open = poly(
        vec![utm(0.0, 0.0, 0.0), utm(10.0, 0.0, 0.0), utm(20.0, 0.0, 0.0)],
        false,
    );
    // Deleting 1 vertex (with duplicate index) leaves 2 -> allowed.
    let open_ok = delete_polyline_vertices(&open, &[1, 1])?;
    assert_eq!(open_ok.vertices.len(), 2);
    // Deleting 2 vertices leaves 1 < 2 -> rejected.
    let open_err = delete_polyline_vertices(&open, &[0, 1]);
    assert!(matches!(
        open_err,
        Err(GeomError::InsufficientVertices {
            remaining: 1,
            minimum: 2,
            closed: false
        })
    ));

    let closed = poly(
        vec![
            utm(0.0, 0.0, 0.0),
            utm(10.0, 0.0, 0.0),
            utm(10.0, 10.0, 0.0),
            utm(0.0, 10.0, 0.0),
        ],
        true,
    );
    // Deleting 1 vertex leaves 3 -> allowed.
    let closed_ok = delete_polyline_vertices(&closed, &[2])?;
    assert_eq!(closed_ok.vertices.len(), 3);
    // Deleting 2 vertices leaves 2 < 3 -> rejected.
    let closed_err = delete_polyline_vertices(&closed, &[1, 2]);
    assert!(matches!(
        closed_err,
        Err(GeomError::InsufficientVertices {
            remaining: 2,
            minimum: 3,
            closed: true
        })
    ));

    // Path resolution: open forward/backward, closed short/long arc, single click.
    assert_eq!(
        resolve_vertex_path_indices(5, false, 1, 3, 1),
        vec![1, 2, 3]
    );
    assert_eq!(
        resolve_vertex_path_indices(5, false, 3, 1, 1),
        vec![3, 2, 1]
    );
    assert_eq!(resolve_vertex_path_indices(6, true, 1, 3, 1), vec![1, 2, 3]);
    assert_eq!(
        resolve_vertex_path_indices(6, true, 1, 3, -1),
        vec![1, 0, 5, 4, 3]
    );
    assert_eq!(
        resolve_vertex_path_indices(6, true, 4, 1, 1),
        vec![4, 5, 0, 1]
    );
    assert_eq!(resolve_vertex_path_indices(6, true, 2, 2, 1), vec![2]);
    assert!(resolve_vertex_path_indices(6, true, 6, 1, 1).is_empty());

    Ok(())
}

#[test]
fn move_reverse_and_reorder_closed_and_open_wrap_around() -> Result<(), GeomError> {
    let v = [
        utm(0.0, 0.0, 1.0),
        utm(10.0, 0.0, 2.0),
        utm(20.0, 0.0, 3.0),
        utm(30.0, 0.0, 4.0),
        utm(40.0, 0.0, 5.0),
    ];
    let open = poly(v.to_vec(), false);

    // Move vertex.
    let moved_pos = utm(20.0, 5.0, 33.0);
    let moved = move_polyline_vertex(&open, 2, moved_pos)?;
    assert_eq!(moved.vertices[2], moved_pos);
    assert!(move_polyline_vertex(&open, 5, moved_pos).is_err());

    // Reverse.
    let rev = reverse_polyline(&open);
    assert_eq!(rev.vertices, vec![v[4], v[3], v[2], v[1], v[0]]);

    // Reorder open string wrap-around (forward & backward).
    let reord_fwd = reorder_polyline(&open, 2, 3)?;
    assert_eq!(reord_fwd.vertices, vec![v[2], v[3], v[4], v[0], v[1]]);
    let reord_bwd = reorder_polyline(&open, 2, 1)?;
    assert_eq!(reord_bwd.vertices, vec![v[2], v[1], v[0], v[4], v[3]]);

    // Reorder closed polygon across seam.
    let closed = poly(v[0..4].to_vec(), true);
    let closed_fwd = reorder_polyline(&closed, 3, 0)?;
    assert_eq!(closed_fwd.vertices, vec![v[3], v[0], v[1], v[2]]);
    let closed_bwd = reorder_polyline(&closed, 0, 3)?;
    assert_eq!(closed_bwd.vertices, vec![v[0], v[3], v[2], v[1]]);

    // Error when len <= 2 or non-adjacent next_idx.
    let two_pt = poly(vec![v[0], v[1]], false);
    assert!(reorder_polyline(&two_pt, 0, 1).is_err());
    assert!(reorder_polyline(&open, 0, 2).is_err());

    Ok(())
}

#[test]
fn filter_all_seven_methods_endpoints_and_min_guard_utm() -> Result<(), GeomError> {
    // 1. Slope3D vs Horizontal2D
    let slope_poly = poly(
        vec![
            utm(0.0, 0.0, 0.0),
            utm(0.2, 0.0, 5.0),  // 2D dist = 0.2, 3D dist > 5.0
            utm(0.4, 0.0, 5.1),  // 3D dist from v1 = sqrt(0.04 + 0.01) ~ 0.2236
            utm(10.0, 0.0, 5.0), // endpoint
        ],
        false,
    );
    let (f_slope, removed_slope) =
        filter_polyline_vertices(&slope_poly, VertexFilterMethod::Slope3D, 1.0)?;
    assert_eq!(removed_slope, 1);
    assert_eq!(
        f_slope.vertices,
        vec![utm(0.0, 0.0, 0.0), utm(0.2, 0.0, 5.0), utm(10.0, 0.0, 5.0)]
    );

    let (f_horiz, removed_horiz) =
        filter_polyline_vertices(&slope_poly, VertexFilterMethod::Horizontal2D, 1.0)?;
    assert_eq!(removed_horiz, 2);
    assert_eq!(
        f_horiz.vertices,
        vec![utm(0.0, 0.0, 0.0), utm(10.0, 0.0, 5.0)]
    );

    // 2. DeltaX, DeltaY, DeltaZ
    let axis_poly = poly(
        vec![
            utm(0.0, 0.0, 0.0),
            utm(0.1, 5.0, 5.0), // small dX
            utm(5.0, 5.1, 5.0), // small dY from v1, small dZ from v1
            utm(10.0, 10.0, 10.0),
        ],
        false,
    );
    assert_eq!(
        identify_filtered_vertex_indices(&axis_poly, VertexFilterMethod::DeltaX, 0.5)?,
        vec![1]
    );
    assert_eq!(
        identify_filtered_vertex_indices(&axis_poly, VertexFilterMethod::DeltaY, 0.5)?,
        vec![2]
    );
    assert_eq!(
        identify_filtered_vertex_indices(&axis_poly, VertexFilterMethod::DeltaZ, 0.5)?,
        vec![2]
    );

    // 3. FromSegment (open string + closed polygon)
    let seg_open = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(5.0, 0.05, 10.0), // nearly collinear between v0 and v2
            utm(10.0, 0.0, 10.0),
            utm(10.0, 10.0, 10.0),
        ],
        false,
    );
    let (f_seg_open, removed_seg) =
        filter_polyline_vertices(&seg_open, VertexFilterMethod::FromSegment, 0.1)?;
    assert_eq!(removed_seg, 1);
    assert_eq!(
        f_seg_open.vertices,
        vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 0.0, 10.0),
            utm(10.0, 10.0, 10.0)
        ]
    );

    let seg_closed = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(5.0, 0.0, 10.0), // exact collinear midpoint on edge
            utm(10.0, 0.0, 10.0),
            utm(10.0, 10.0, 10.0),
            utm(0.0, 10.0, 10.0),
        ],
        true,
    );
    let (f_seg_closed, removed_seg_closed) =
        filter_polyline_vertices(&seg_closed, VertexFilterMethod::FromSegment, 0.1)?;
    assert_eq!(removed_seg_closed, 1);
    assert_eq!(f_seg_closed.vertices.len(), 4);

    // 4. FromLine (open string preserves endpoints; closed polygon rejected)
    let line_open = poly(
        vec![
            utm(0.0, 0.0, 10.0),
            utm(3.0, 0.2, 10.0), // dist to baseline = 0.2 <= 0.5 -> remove
            utm(6.0, 2.0, 10.0), // dist to baseline = 2.0 > 0.5 -> keep
            utm(10.0, 0.0, 10.0),
        ],
        false,
    );
    let (f_line, removed_line) =
        filter_polyline_vertices(&line_open, VertexFilterMethod::FromLine, 0.5)?;
    assert_eq!(removed_line, 1);
    assert_eq!(
        f_line.vertices,
        vec![
            utm(0.0, 0.0, 10.0),
            utm(6.0, 2.0, 10.0),
            utm(10.0, 0.0, 10.0)
        ]
    );
    assert!(
        identify_filtered_vertex_indices(&seg_closed, VertexFilterMethod::FromLine, 0.5).is_err()
    );

    // 5. Endpoint preservation on open string even with huge tolerance.
    let (f_huge_open, removed_huge_open) =
        filter_polyline_vertices(&line_open, VertexFilterMethod::FromLine, 1e6)?;
    assert_eq!(removed_huge_open, 2);
    assert_eq!(
        f_huge_open.vertices,
        vec![utm(0.0, 0.0, 10.0), utm(10.0, 0.0, 10.0)]
    );

    // 6. Minimum Vertex Guard on closed polygon when filter removes too many vertices.
    let preview_closed =
        identify_filtered_vertex_indices(&seg_closed, VertexFilterMethod::Slope3D, 1e6)?;
    assert_eq!(preview_closed.len(), 4);
    let guard_err = filter_polyline_vertices(&seg_closed, VertexFilterMethod::Slope3D, 1e6);
    assert!(matches!(
        guard_err,
        Err(GeomError::InsufficientVertices {
            remaining: 1,
            minimum: 3,
            closed: true
        })
    ));

    // 7. Invalid tolerance rejected.
    assert!(matches!(
        identify_filtered_vertex_indices(&line_open, VertexFilterMethod::Slope3D, 0.0),
        Err(GeomError::InvalidTolerance(_))
    ));
    assert!(matches!(
        identify_filtered_vertex_indices(&line_open, VertexFilterMethod::Slope3D, f64::NAN),
        Err(GeomError::InvalidTolerance(_))
    ));

    Ok(())
}
