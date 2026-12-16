#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_domain::{BoundarySelection, SanitizeConfig};
use havex_geom::{
    build_cdt, canonical_edge, clip_tin_to_boundary, FlatBvh, Polyline3D, TinMesh, Vec3,
};
use havex_io::{
    extract_boundary_features, extract_boundary_features_with_mode, extract_boundary_polygon,
    read_dxf_reader, sanitize_raw_data, write_tin_dxf_3dface_with_breaklines_writer,
    write_tin_dxf_3dface_writer, BoundaryHoleMode, DiagnosticReport, DxfReadOptions, RawImportData,
};
use std::collections::BTreeSet;
use std::io::Cursor;

#[test]
fn dxf_3dface_round_trip_utm_precision() {
    let shift = Vec3::new(512_345.678_901, 9_876_543.210_987, 145.123_456);
    let pts = vec![
        Vec3::new(0.0, 0.0, 0.0) + shift,
        Vec3::new(25.5, 0.0, 1.25) + shift,
        Vec3::new(25.5, 30.25, 2.75) + shift,
        Vec3::new(0.0, 30.25, 0.5) + shift,
        Vec3::new(12.25, 15.125, 3.125) + shift,
    ];
    let mesh = build_cdt(&pts, &[[0, 2]], 1e-10).unwrap();

    let mut dxf_bytes: Vec<u8> = Vec::new();
    write_tin_dxf_3dface_writer(&mut dxf_bytes, &mesh, "TIN_SURF").unwrap();

    let (raw, _report) =
        read_dxf_reader(Cursor::new(&dxf_bytes), &DxfReadOptions::default()).unwrap();
    assert_eq!(raw.mesh.triangle_count(), mesh.triangle_count());

    let reloaded = TinMesh::from_raw_mesh(&raw.mesh, 1e-5, 1e-10).unwrap();
    assert_eq!(reloaded.triangle_count(), mesh.triangle_count());
    assert_eq!(reloaded.vertex_count(), mesh.vertex_count());

    // Verify every vertex coordinate survived round-trip within < 1e-6 m.
    for &orig in &mesh.vertices {
        let orig_v = Vec3::from_array(orig);
        let min_dist = reloaded
            .vertices
            .iter()
            .map(|&rv| Vec3::from_array(rv).distance_3d(orig_v))
            .fold(f64::INFINITY, f64::min);
        assert!(
            min_dist < 1e-6,
            "vertex round-trip error {min_dist} >= 1e-6 m"
        );
    }

    // Verify optional breakline LINE export works too.
    let mut dxf_with_bl: Vec<u8> = Vec::new();
    write_tin_dxf_3dface_with_breaklines_writer(
        &mut dxf_with_bl,
        &mesh,
        "TIN_SURF",
        Some("TIN_BREAKLINES"),
    )
    .unwrap();
    let (raw_bl, _rep_bl) =
        read_dxf_reader(Cursor::new(&dxf_with_bl), &DxfReadOptions::default()).unwrap();
    assert_eq!(raw_bl.mesh.triangle_count(), mesh.triangle_count());
    assert_eq!(raw_bl.strings.polylines.len(), mesh.breakline_edges.len());
}

#[test]
fn extract_boundary_polygon_with_exterior_and_hole() {
    let mut raw = RawImportData::default();
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(500_000.0, 9_800_000.0, 0.0),
            Vec3::new(500_100.0, 9_800_000.0, 0.0),
            Vec3::new(500_100.0, 9_800_100.0, 0.0),
            Vec3::new(500_000.0, 9_800_100.0, 0.0),
        ],
        closed: true,
        layer: "PIT_BOUNDARY".to_string(),
        string_id: None,
    });
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(500_030.0, 9_800_030.0, 0.0),
            Vec3::new(500_070.0, 9_800_030.0, 0.0),
            Vec3::new(500_070.0, 9_800_070.0, 0.0),
            Vec3::new(500_030.0, 9_800_070.0, 0.0),
        ],
        closed: true,
        layer: "PIT_BOUNDARY".to_string(),
        string_id: None,
    });

    let boundary = extract_boundary_polygon(&raw, Some("PIT_BOUNDARY")).unwrap();
    assert_eq!(boundary.exterior.len(), 4);
    assert_eq!(boundary.holes.len(), 1);
    assert_eq!(boundary.holes[0].len(), 4);

    assert!(extract_boundary_polygon(&raw, Some("MISSING_LAYER")).is_err());
}

#[test]
fn sanitize_crossing_breaklines_then_cdt_locks_all_segments() {
    let mut raw = RawImportData::default();
    let shift = Vec3::new(500_000.0, 9_800_000.0, 100.0);
    // Two crossing breaklines + surrounding boundary points.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 0.0, 0.0) + shift,
            Vec3::new(100.0, 100.0, 10.0) + shift,
        ],
        closed: false,
        layer: "CREST".to_string(),
        string_id: None,
    });
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 100.0, 0.0) + shift,
            Vec3::new(100.0, 0.0, 10.0) + shift,
        ],
        closed: false,
        layer: "TOE".to_string(),
        string_id: None,
    });
    raw.points.push(Vec3::new(50.0, -20.0, 5.0) + shift, "SPOT");
    raw.points.push(Vec3::new(50.0, 120.0, 5.0) + shift, "SPOT");

    let mut report = DiagnosticReport::new("synthetic");
    let sanitized = sanitize_raw_data(&raw, &SanitizeConfig::default(), &mut report).unwrap();
    // Auto-split produces 4 breakline segments meeting at (50, 50).
    assert_eq!(sanitized.breaklines.len(), 4);

    let mesh = build_cdt(&sanitized.vertices, &sanitized.breaklines, 1e-10).unwrap();
    assert_eq!(mesh.breakline_edges.len(), 4);

    let mut tri_edges = BTreeSet::new();
    for &[a, b, c] in &mesh.triangles {
        tri_edges.insert(canonical_edge(a, b));
        tri_edges.insert(canonical_edge(b, c));
        tri_edges.insert(canonical_edge(c, a));
    }
    for &bl in &sanitized.breaklines {
        assert!(tri_edges.contains(&canonical_edge(bl[0], bl[1])));
    }
}

#[test]
fn extract_boundary_features_auto_close_nesting_and_labels() {
    let mut raw = RawImportData::default();
    let shift = Vec3::new(500_000.0, 9_800_000.0, 0.0);

    // 1. Open breakline string (must be ignored).
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 0.0, 0.0) + shift,
            Vec3::new(50.0, 0.0, 0.0) + shift,
            Vec3::new(50.0, 50.0, 0.0) + shift,
        ],
        closed: false,
        layer: "BLOCKS".to_string(),
        string_id: Some("OPEN_STR".to_string()),
    });

    // 2. Block A: implicitly closed (closed = false, last == first within 0.001 m), with string_id.
    // Exterior [0, 100]x[0, 100] (area 10,000).
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 0.0, 0.0) + shift,
            Vec3::new(100.0, 0.0, 0.0) + shift,
            Vec3::new(100.0, 100.0, 0.0) + shift,
            Vec3::new(0.0, 100.0, 0.0) + shift,
            Vec3::new(0.0005, 0.0, 0.0) + shift,
        ],
        closed: false,
        layer: "BLOCKS".to_string(),
        string_id: Some("P814_B11".to_string()),
    });

    // 3. Hole inside Block A (depth 1): [20, 80]x[20, 80] (area 3,600).
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(20.0, 20.0, 0.0) + shift,
            Vec3::new(80.0, 20.0, 0.0) + shift,
            Vec3::new(80.0, 80.0, 0.0) + shift,
            Vec3::new(20.0, 80.0, 0.0) + shift,
        ],
        closed: true,
        layer: "BLOCKS".to_string(),
        string_id: None,
    });

    // 4. Island inside the hole (depth 2 -> becomes its own BoundaryFeature!): [40, 60]x[40, 60] (area 400).
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(40.0, 40.0, 0.0) + shift,
            Vec3::new(60.0, 40.0, 0.0) + shift,
            Vec3::new(60.0, 60.0, 0.0) + shift,
            Vec3::new(40.0, 60.0, 0.0) + shift,
        ],
        closed: true,
        layer: "BLOCKS".to_string(),
        string_id: None,
    });

    // Default mode (Independent): all 3 concentric rings are independent features with 0 holes.
    let indep = extract_boundary_features(&raw, Some("blocks"), 0.001).unwrap();
    assert_eq!(indep.len(), 3);
    assert_eq!(indep[0].id, 1);
    assert_eq!(indep[0].label, "P814_B11");
    assert!(indep[0].polygon.holes.is_empty());
    assert!((indep[0].area_2d - 10_000.0).abs() < 1e-6);
    assert!(indep[1].polygon.holes.is_empty());
    assert!((indep[1].area_2d - 3_600.0).abs() < 1e-6);
    assert!(indep[2].polygon.holes.is_empty());
    assert!((indep[2].area_2d - 400.0).abs() < 1e-6);

    // AutoNestedHoles mode: depth 0 (exterior) + depth 1 (hole) + depth 2 (island feature).
    let nested = extract_boundary_features_with_mode(
        &raw,
        Some("blocks"),
        0.001,
        BoundaryHoleMode::AutoNestedHoles,
    )
    .unwrap();
    assert_eq!(nested.len(), 2);

    assert_eq!(nested[0].id, 1);
    assert_eq!(nested[0].label, "P814_B11");
    assert_eq!(nested[0].source_layer, "BLOCKS");
    assert_eq!(nested[0].polygon.holes.len(), 1);
    assert!((nested[0].area_2d - 6400.0).abs() < 1e-6);

    assert_eq!(nested[1].id, 2);
    assert_eq!(nested[1].label, "BLOCKS#2");
    assert_eq!(nested[1].polygon.holes.len(), 0);
    assert!((nested[1].area_2d - 400.0).abs() < 1e-6);

    // Verify BoundarySelection JSON tagged serialization contract.
    let sel = BoundarySelection::SelectedFeatures {
        layer_id: "BLOCKS".to_string(),
        feature_ids: vec![1, 2],
    };
    let json = serde_json::to_string(&sel).unwrap();
    assert!(json.contains("\"mode\":\"selected_features\""));
    let back: BoundarySelection = serde_json::from_str(&json).unwrap();
    assert_eq!(back, sel);
}

#[test]
fn independent_mode_concentric_pit_benches_clip_preserves_inner_floor() {
    let shift = Vec3::new(500_000.0, 9_800_000.0, 0.0);
    let mut raw = RawImportData::default();
    // Outer pit crest [0, 100]x[0, 100] (RL 50)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 0.0, 50.0) + shift,
            Vec3::new(100.0, 0.0, 50.0) + shift,
            Vec3::new(100.0, 100.0, 50.0) + shift,
            Vec3::new(0.0, 100.0, 50.0) + shift,
        ],
        closed: true,
        layer: "RLM_50".to_string(),
        string_id: Some("CREST_50".to_string()),
    });
    // Inner pit floor [30, 70]x[30, 70] (RL 25) — concentric bench, NOT a hole!
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(30.0, 30.0, 25.0) + shift,
            Vec3::new(70.0, 30.0, 25.0) + shift,
            Vec3::new(70.0, 70.0, 25.0) + shift,
            Vec3::new(30.0, 70.0, 25.0) + shift,
        ],
        closed: true,
        layer: "RLM_25".to_string(),
        string_id: Some("FLOOR_25".to_string()),
    });

    let features = extract_boundary_features(&raw, None, 0.01).unwrap();
    assert_eq!(features.len(), 2);
    assert!(features[0].polygon.holes.is_empty());
    assert!(features[1].polygon.holes.is_empty());
    assert!((features[0].area_2d - 10_000.0).abs() < 1e-6);
    assert!((features[1].area_2d - 1_600.0).abs() < 1e-6);

    // Build TIN spanning [-10, 110]x[-10, 110] in UTM and clip by outer crest feature.
    let mut pts = Vec::new();
    for iy in 0..=4 {
        for ix in 0..=4 {
            pts.push(Vec3::new(-10.0 + ix as f64 * 30.0, -10.0 + iy as f64 * 30.0, 40.0) + shift);
        }
    }
    let mesh = build_cdt(&pts, &[], 1e-10).unwrap();
    let bvh = FlatBvh::build(&mesh);

    let clipped = clip_tin_to_boundary(&mesh, &bvh, &features[0].polygon, 1e-10).unwrap();
    // Entire 100x100 pit footprint (including inner floor) must remain intact (10,000 m^2, NOT 8,400 m^2).
    let rel_err = (clipped.area_2d() - 10_000.0).abs() / 10_000.0;
    assert!(
        rel_err < 1e-9,
        "expected full 10,000 m^2 without inner floor hole, got {}",
        clipped.area_2d()
    );
}

#[test]
fn extract_boundary_features_preserves_per_vertex_z_across_reversal_and_holes_utm() {
    let shift = Vec3::new(500_000.0, 9_800_000.0, 0.0);
    let mut raw = RawImportData::default();

    // CW outer ring with varying per-vertex elevations -> must be reversed to CCW with matching Z.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 0.0, 100.0) + shift,
            Vec3::new(0.0, 100.0, 120.0) + shift,
            Vec3::new(100.0, 100.0, 140.0) + shift,
            Vec3::new(100.0, 0.0, 110.0) + shift,
            Vec3::new(0.0, 0.0, 100.0) + shift, // closing duplicate
        ],
        closed: true,
        layer: "PIT".to_string(),
        string_id: Some("SLOPED_OUTER".to_string()),
    });

    // CCW inner hole with varying Z -> in AutoNestedHoles must be reversed to CW with matching Z.
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(30.0, 30.0, 40.0) + shift,
            Vec3::new(70.0, 30.0, 45.0) + shift,
            Vec3::new(70.0, 70.0, 55.0) + shift,
            Vec3::new(30.0, 70.0, 50.0) + shift,
        ],
        closed: true,
        layer: "PIT".to_string(),
        string_id: Some("INNER_HOLE".to_string()),
    });

    let features =
        extract_boundary_features_with_mode(&raw, None, 0.01, BoundaryHoleMode::AutoNestedHoles)
            .unwrap();
    assert_eq!(features.len(), 1);
    let f = &features[0];
    assert_eq!(f.exterior_z.len(), f.polygon.exterior.len());
    assert_eq!(f.holes_z.len(), 1);
    assert_eq!(f.holes_z[0].len(), f.polygon.holes[0].len());

    // Check every (x, y) vertex retained its exact original Z after orientation normalization.
    let expected_ext = [
        (0.0, 0.0, 100.0),
        (0.0, 100.0, 120.0),
        (100.0, 100.0, 140.0),
        (100.0, 0.0, 110.0),
    ];
    for (i, p) in f.polygon.exterior.iter().enumerate() {
        let z = f.exterior_vertex_z(i, -999.0);
        let matched = expected_ext
            .iter()
            .find(|&&(ex, ey, _)| {
                (p.x - (shift.x + ex)).abs() < 1e-9 && (p.y - (shift.y + ey)).abs() < 1e-9
            })
            .expect("exterior vertex must match source");
        assert!((z - matched.2).abs() < 1e-9);
    }

    let expected_hole = [
        (30.0, 30.0, 40.0),
        (70.0, 30.0, 45.0),
        (70.0, 70.0, 55.0),
        (30.0, 70.0, 50.0),
    ];
    for (i, p) in f.polygon.holes[0].iter().enumerate() {
        let z = f.hole_vertex_z(0, i, -999.0);
        let matched = expected_hole
            .iter()
            .find(|&&(ex, ey, _)| {
                (p.x - (shift.x + ex)).abs() < 1e-9 && (p.y - (shift.y + ey)).abs() < 1e-9
            })
            .expect("hole vertex must match source");
        assert!((z - matched.2).abs() < 1e-9);
    }

    assert_eq!(f.elevation_range(), Some((40.0, 140.0)));
}
