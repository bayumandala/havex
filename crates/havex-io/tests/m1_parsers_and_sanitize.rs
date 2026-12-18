#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_domain::{SanitizeConfig, ZAggregationRule};
use havex_geom::{Polyline3D, RawTriangleMesh, Vec3};
use havex_io::{
    read_ascii_reader, read_dxf_reader, sanitize_raw_data, AsciiFormatConfig, Delimiter,
    DiagnosticReport, DxfReadOptions, IoError, RawImportData, Severity,
};
use std::io::Cursor;

#[test]
fn dxf_parses_all_supported_entities_and_skips_unsupported() {
    let dxf = "\u{FEFF}0\r\nSECTION\r\n2\r\nENTITIES\r\n\
        0\r\nPOINT\r\n8\r\nSURVEY\r\n10\r\n500100.5\r\n20\r\n9800200.25\r\n30\r\n45.5\r\n\
        0\r\nLINE\r\n8\r\nCREST\r\n10\r\n500000.0\r\n20\r\n9800000.0\r\n30\r\n100.0\r\n\
        11\r\n500050.0\r\n21\r\n9800000.0\r\n31\r\n100.0\r\n\
        0\r\nLWPOLYLINE\r\n8\r\nARC_LAYER\r\n70\r\n0\r\n38\r\n80.0\r\n\
        10\r\n500000.0\r\n20\r\n9800000.0\r\n42\r\n1.0\r\n\
        10\r\n500020.0\r\n20\r\n9800000.0\r\n\
        0\r\nPOLYLINE\r\n8\r\nTOE\r\n70\r\n8\r\n\
        0\r\nVERTEX\r\n10\r\n500000.0\r\n20\r\n9800010.0\r\n30\r\n90.0\r\n\
        0\r\nVERTEX\r\n10\r\n500010.0\r\n20\r\n9800010.0\r\n30\r\n91.0\r\n\
        0\r\nSEQEND\r\n\
        0\r\n3DFACE\r\n8\r\nTIN\r\n\
        10\r\n500000.0\r\n20\r\n9800000.0\r\n30\r\n10.0\r\n\
        11\r\n500010.0\r\n21\r\n9800000.0\r\n31\r\n10.0\r\n\
        12\r\n500010.0\r\n22\r\n9800010.0\r\n32\r\n10.0\r\n\
        13\r\n500000.0\r\n23\r\n9800010.0\r\n33\r\n10.0\r\n\
        0\r\n3DFACE\r\n8\r\nTIN\r\n\
        10\r\n500000.0\r\n20\r\n9800000.0\r\n30\r\n10.0\r\n\
        11\r\n500010.0\r\n21\r\n9800000.0\r\n31\r\n10.0\r\n\
        12\r\n500000.0\r\n22\r\n9800010.0\r\n32\r\n10.0\r\n\
        13\r\n500000.0\r\n23\r\n9800010.0\r\n33\r\n10.0\r\n\
        0\r\nINSERT\r\n8\r\nBLOCKS\r\n2\r\nBENCHMARK\r\n\
        0\r\nSPLINE\r\n8\r\nMISC\r\n\
        0\r\nENDSEC\r\n0\r\nEOF\r\n";

    let (data, report) = read_dxf_reader(Cursor::new(dxf), &DxfReadOptions::default()).unwrap();

    assert_eq!(data.points.len(), 1);
    assert_eq!(
        data.points.points[0],
        Vec3::new(500_100.5, 9_800_200.25, 45.5)
    );
    // LINE + LWPOLYLINE + 3D POLYLINE = 3 polylines
    assert_eq!(data.strings.polylines.len(), 3);
    // Quad 3DFACE (2 tris) + Triangle 3DFACE (1 tri) = 3 triangles
    assert_eq!(data.mesh.triangle_count(), 3);

    // Check BULGE semicircle tessellation (diameter 20 m -> radius 10 m, center (500010, 9800000), Z = 80.0)
    let arc_poly = &data.strings.polylines[1];
    assert!(arc_poly.vertices.len() > 10);
    for v in &arc_poly.vertices {
        assert!((v.z - 80.0).abs() < 1e-12);
        let r = ((v.x - 500_010.0).powi(2) + (v.y - 9_800_000.0).powi(2)).sqrt();
        assert!((r - 10.0).abs() < 1e-6, "radius drifted: {r}");
    }

    // Unsupported entities gracefully recorded
    assert_eq!(report.unsupported_entities.len(), 2);
    assert_eq!(report.unsupported_entities[0].entity_type, "INSERT");
    assert_eq!(report.unsupported_entities[1].entity_type, "SPLINE");
}

#[test]
fn dxf_rejects_binary_and_detects_non_default_extrusion_and_truncation() {
    let binary = b"AutoCAD Binary DXF\r\n\x1a\x00somebinarydata";
    let err = read_dxf_reader(Cursor::new(binary), &DxfReadOptions::default()).unwrap_err();
    assert!(matches!(err, IoError::BinaryDxfUnsupported));

    let truncated = "0\nSECTION\n2\nENTITIES\n0\nPOINT\n10\n";
    let err2 = read_dxf_reader(Cursor::new(truncated), &DxfReadOptions::default()).unwrap_err();
    assert!(matches!(err2, IoError::InvalidDxf { .. }));

    let ecs_dxf = "0\nSECTION\n2\nENTITIES\n\
        0\nLWPOLYLINE\n8\nECS_TEST\n38\n50.0\n210\n0.0\n220\n0.0\n230\n-1.0\n\
        10\n10.0\n20\n20.0\n10\n30.0\n20\n40.0\n\
        0\nENDSEC\n0\nEOF\n";
    let (_data, report) =
        read_dxf_reader(Cursor::new(ecs_dxf), &DxfReadOptions::default()).unwrap();
    assert_eq!(report.non_default_extrusion_count, 1);
    assert!(report
        .issues
        .iter()
        .any(|i| i.code == "DXF_NON_DEFAULT_EXTRUSION"));
}

#[test]
fn ascii_csv_and_dat_presets_handle_bom_comments_delimiters_and_string_breaks() {
    let csv = "\u{FEFF}# survey comment\r\n// second comment\r\n\
        Easting,Northing,RL\r\n\
        500000.1,9800000.2,120.5\r\n\
        bad,row\r\n\
        500010.1,9800005.2,121.5\r\n";
    let (data, report) =
        read_ascii_reader(Cursor::new(csv), &AsciiFormatConfig::csv_xyz()).unwrap();
    assert_eq!(data.points.len(), 2);
    assert_eq!(report.malformed_rows, 1);

    let dat = "! Mining DAT file\n\
        1 500000.0 9800000.0 100.0 CREST\n\
        1 500010.0 9800000.0 101.0 -CREST\n\
        1 500010.0 9800010.0 102.0 CREST\n\
        0 0 0 0\n\
        2 500000.0 9800020.0 95.0 TOE\n\
        2 500010.0 9800020.0 96.0 TOE\n\
        END\n";
    let (dat_data, _dat_report) =
        read_ascii_reader(Cursor::new(dat), &AsciiFormatConfig::dat_survey()).unwrap();
    assert_eq!(dat_data.points.len(), 0);
    assert_eq!(dat_data.strings.polylines.len(), 2);
    assert_eq!(dat_data.strings.polylines[0].vertices.len(), 3);
    assert_eq!(dat_data.strings.polylines[0].layer, "CREST");
    assert_eq!(dat_data.strings.polylines[1].layer, "TOE");
}

#[test]
fn sanitize_utm_snap_remap_outliers_and_determinism() {
    let mut raw = RawImportData::default();
    let ox = 500_000.0;
    let oy = 9_800_000.0;

    // Duplicate XY within 0.001 m with Z conflict (100.0 vs 100.4)
    raw.points.push(Vec3::new(ox, oy, 100.0), "TOPO");
    raw.points
        .push(Vec3::new(ox + 0.0004, oy - 0.0003, 100.4), "TOPO");
    // Outliers: NaN, below min_z, zero Z
    raw.points.push(Vec3::new(ox + 1.0, oy, f64::NAN), "TOPO");
    raw.points.push(Vec3::new(ox + 2.0, oy, -1500.0), "TOPO");
    raw.points.push(Vec3::new(ox + 3.0, oy, 0.0), "TOPO");

    // Breakline with zero-length segment after snap + duplicate segment
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox, oy, 100.0),
            Vec3::new(ox + 0.0002, oy, 100.0), // snaps to first -> zero-len
            Vec3::new(ox + 10.0, oy, 102.0),
            Vec3::new(ox, oy, 100.0), // duplicate reversed edge
        ],
        closed: false,
        layer: "CREST".to_string(),
        string_id: None,
    });

    let cfg = SanitizeConfig {
        snap_tolerance: 0.001,
        z_aggregation: ZAggregationRule::Average,
        z_conflict_threshold: 0.05,
        reject_zero_z: true,
        ..SanitizeConfig::default()
    };

    let mut report1 = DiagnosticReport::new("TEST");
    let res1 = sanitize_raw_data(&raw, &cfg, &mut report1).unwrap();

    let mut report2 = DiagnosticReport::new("TEST");
    let res2 = sanitize_raw_data(&raw, &cfg, &mut report2).unwrap();

    // Determinism check
    assert_eq!(res1.vertices, res2.vertices);
    assert_eq!(res1.breaklines, res2.breaklines);
    assert_eq!(report1, report2);

    assert_eq!(report1.quarantined_points.len(), 3);
    assert_eq!(report1.z_conflict_count, 1);
    assert_eq!(report1.zero_length_segments_removed, 1);
    assert_eq!(report1.duplicate_segments_removed, 1);
    assert_eq!(res1.vertices.len(), 2);
    assert_eq!(res1.breaklines.len(), 1);
    // Average of 100.0, 100.4, 100.0, 100.0, 100.0 = 100.08
    assert!((res1.vertices[0].z - 100.08).abs() < 1e-9);
}

#[test]
fn sanitize_crossing_breaklines_autosplit_and_hard_warning_at_utm() {
    let mut raw = RawImportData::default();
    let ox = 500_000.0;
    let oy = 9_800_000.0;

    // Horizontal breakline at Z = 100.0
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox, oy + 5.0, 100.0),
            Vec3::new(ox + 10.0, oy + 5.0, 100.0),
        ],
        closed: false,
        layer: "CREST".to_string(),
        string_id: None,
    });
    // Vertical breakline crossing at (ox+5, oy+5) with Z = 105.0 (delta Z = 5.0 m > 0.10 m)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox + 5.0, oy, 105.0),
            Vec3::new(ox + 5.0, oy + 10.0, 105.0),
        ],
        closed: false,
        layer: "TOE".to_string(),
        string_id: None,
    });

    let cfg = SanitizeConfig {
        breakline_z_warning_threshold: 0.10,
        ..SanitizeConfig::default()
    };
    let mut report = DiagnosticReport::new("TEST");
    let res = sanitize_raw_data(&raw, &cfg, &mut report).unwrap();

    assert_eq!(report.breakline_splits, 1);
    assert_eq!(report.breakline_hard_warnings, 1);
    assert_eq!(report.hard_warning_count(), 1);
    assert!(report
        .issues
        .iter()
        .any(|i| i.severity == Severity::HardWarning && i.code == "BREAKLINE_Z_MISMATCH"));
    // 2 segments split into 4 segments meeting at the new midpoint vertex
    assert_eq!(res.breaklines.len(), 4);
    assert_eq!(res.vertices.len(), 5);
    let mid = res.vertices[4];
    assert!((mid.x - (ox + 5.0)).abs() < 1e-9);
    assert!((mid.y - (oy + 5.0)).abs() < 1e-9);
    // Z must be exact average (100.0 + 105.0) / 2 = 102.5
    assert!((mid.z - 102.5).abs() < 1e-9);
}

#[test]
fn sanitize_3dface_removes_degenerate_and_flags_non_manifold() {
    let mut mesh = RawTriangleMesh::new();
    let ox = 500_000.0;
    let oy = 9_800_000.0;
    let a = Vec3::new(ox, oy, 10.0);
    let b = Vec3::new(ox + 10.0, oy, 10.0);
    // 3 triangles sharing edge (a, b) -> non-manifold!
    mesh.push_triangle(a, b, Vec3::new(ox + 5.0, oy + 5.0, 12.0), "TIN");
    mesh.push_triangle(a, b, Vec3::new(ox + 5.0, oy - 5.0, 11.0), "TIN");
    mesh.push_triangle(a, b, Vec3::new(ox + 5.0, oy + 8.0, 15.0), "TIN");
    // Degenerate collinear triangle
    mesh.push_triangle(a, b, Vec3::new(ox + 5.0, oy, 10.0), "TIN");

    let raw = RawImportData {
        mesh,
        ..RawImportData::default()
    };
    let mut report = DiagnosticReport::new("TEST");
    let res = sanitize_raw_data(&raw, &SanitizeConfig::default(), &mut report).unwrap();

    assert_eq!(report.degenerate_triangles_removed, 1);
    assert_eq!(report.non_manifold_edges, 1);
    assert_eq!(res.mesh.triangle_count(), 3);
}

#[test]
fn sanitize_t_junction_and_collinear_overlap_at_utm() {
    let ox = 500_000.0;
    let oy = 9_800_000.0;

    // --- T-junction with Z mismatch ---
    let mut raw_t = RawImportData::default();
    raw_t.strings.polylines.push(Polyline3D {
        vertices: vec![Vec3::new(ox, oy, 100.0), Vec3::new(ox + 10.0, oy, 100.0)],
        closed: false,
        layer: "CREST".to_string(),
        string_id: None,
    });
    // Endpoint (ox + 5.0, oy + 0.0004) falls within snap_tolerance (0.001 m) of the horizontal segment
    raw_t.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox + 5.0, oy + 0.0004, 103.0),
            Vec3::new(ox + 5.0, oy + 10.0, 103.0),
        ],
        closed: false,
        layer: "TOE".to_string(),
        string_id: None,
    });

    let cfg = SanitizeConfig {
        snap_tolerance: 0.001,
        breakline_z_warning_threshold: 0.10,
        ..SanitizeConfig::default()
    };
    let mut rep_t = DiagnosticReport::new("TEST");
    let res_t = sanitize_raw_data(&raw_t, &cfg, &mut rep_t).unwrap();

    assert_eq!(res_t.breaklines.len(), 3);
    assert_eq!(res_t.breakline_layers.len(), res_t.breaklines.len());
    assert_eq!(rep_t.breakline_hard_warnings, 1);
    assert!(rep_t
        .issues
        .iter()
        .any(|i| i.severity == Severity::HardWarning && i.code == "BREAKLINE_Z_MISMATCH"));

    // --- Collinear overlapping segments ---
    let mut raw_col = RawImportData::default();
    raw_col.strings.polylines.push(Polyline3D {
        vertices: vec![Vec3::new(ox, oy, 50.0), Vec3::new(ox + 10.0, oy, 50.0)],
        closed: false,
        layer: "ROAD".to_string(),
        string_id: None,
    });
    raw_col.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox + 4.0, oy + 0.0003, 50.0),
            Vec3::new(ox + 14.0, oy + 0.0003, 50.0),
        ],
        closed: false,
        layer: "ROAD".to_string(),
        string_id: None,
    });

    let mut rep_col = DiagnosticReport::new("TEST");
    let res_col = sanitize_raw_data(&raw_col, &cfg, &mut rep_col).unwrap();

    // Split into 3 non-overlapping collinear segments: (0..4), (4..10), (10..14)
    assert_eq!(res_col.breaklines.len(), 3);
    assert_eq!(res_col.breakline_layers.len(), 3);
    assert!(rep_col.duplicate_segments_removed >= 1);
    assert!(res_col.breaklines.iter().all(|&[u, v]| u != v));
}

#[test]
fn sanitize_triple_intersection_deduplicates_split_vertex_deterministically() {
    let ox = 500_000.0;
    let oy = 9_800_000.0;
    let mut raw = RawImportData::default();

    // 3 breaklines intersecting at exact center (ox + 5, oy + 5)
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox, oy + 5.0, 100.0),
            Vec3::new(ox + 10.0, oy + 5.0, 100.0),
        ],
        closed: false,
        layer: "L1".to_string(),
        string_id: None,
    });
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox + 5.0, oy, 100.0),
            Vec3::new(ox + 5.0, oy + 10.0, 100.0),
        ],
        closed: false,
        layer: "L2".to_string(),
        string_id: None,
    });
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox, oy, 100.0),
            Vec3::new(ox + 10.0, oy + 10.0, 100.0),
        ],
        closed: false,
        layer: "L3".to_string(),
        string_id: None,
    });

    let cfg = SanitizeConfig::default();
    let mut rep1 = DiagnosticReport::new("TEST");
    let res1 = sanitize_raw_data(&raw, &cfg, &mut rep1).unwrap();
    let mut rep2 = DiagnosticReport::new("TEST");
    let res2 = sanitize_raw_data(&raw, &cfg, &mut rep2).unwrap();

    // 6 original endpoints + exactly 1 shared center intersection vertex = 7 vertices
    assert_eq!(res1.vertices.len(), 7);
    // 3 lines split at 1 shared vertex = 6 segments, zero zero-length segments
    assert_eq!(res1.breaklines.len(), 6);
    assert_eq!(res1.breakline_layers.len(), 6);
    assert!(res1.breaklines.iter().all(|&[u, v]| u != v));

    // Bit-exact determinism across runs
    assert_eq!(res1.vertices, res2.vertices);
    assert_eq!(res1.breaklines, res2.breaklines);
    assert_eq!(res1.breakline_layers, res2.breakline_layers);
    assert_eq!(rep1, rep2);
}

#[test]
fn sanitize_preserves_breakline_layer_when_vertex_snaps_to_point_layer() {
    let ox = 500_000.0;
    let oy = 9_800_000.0;
    let mut raw = RawImportData::default();

    // Standalone survey POINT at the exact start of the breakline on a DIFFERENT layer
    raw.points
        .push(Vec3::new(ox, oy + 5.0, 100.0), "SURVEY_PTS");

    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox, oy + 5.0, 100.0),
            Vec3::new(ox + 10.0, oy + 5.0, 100.0),
        ],
        closed: false,
        layer: "CREST_LINE".to_string(),
        string_id: None,
    });
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(ox + 5.0, oy, 105.0),
            Vec3::new(ox + 5.0, oy + 10.0, 105.0),
        ],
        closed: false,
        layer: "TOE_LINE".to_string(),
        string_id: None,
    });

    let mut report = DiagnosticReport::new("TEST");
    let res = sanitize_raw_data(&raw, &SanitizeConfig::default(), &mut report).unwrap();

    assert_eq!(res.breaklines.len(), res.breakline_layers.len());
    assert!(res.breakline_layers.iter().any(|l| l == "CREST_LINE"));
    assert!(res.breakline_layers.iter().any(|l| l == "TOE_LINE"));
    assert!(!res.breakline_layers.iter().any(|l| l == "SURVEY_PTS"));

    let hw = report
        .issues
        .iter()
        .find(|i| i.code == "BREAKLINE_Z_MISMATCH")
        .expect("expected BREAKLINE_Z_MISMATCH issue");
    assert_eq!(hw.layer.as_deref(), Some("CREST_LINE"));
    assert_eq!(report.quarantined_points[0].layer.as_str(), "CREST_LINE");
}

#[test]
fn dxf_binary_non_utf8_and_legacy_2d_polyline_and_closed_bulge() {
    // Raw binary with invalid UTF-8 bytes (0xFF, 0xFE) and NUL before any newline
    let raw_bin: &[u8] = b"\xFF\xFE\x00\x01\x80non-utf8-binary-dxf";
    let err = read_dxf_reader(Cursor::new(raw_bin), &DxfReadOptions::default()).unwrap_err();
    assert!(matches!(err, IoError::BinaryDxfUnsupported));

    // Legacy 2D POLYLINE with non-default extrusion, BULGE, and spline control point (flags_70 = 16)
    let legacy_dxf = "0\nSECTION\n2\nENTITIES\n\
        0\nPOLYLINE\n8\nOLD_ARC\n70\n0\n30\n55.0\n210\n0.0\n220\n0.0\n230\n-1.0\n\
        0\nVERTEX\n10\n500000.0\n20\n9800000.0\n42\n1.0\n\
        0\nVERTEX\n70\n16\n10\n999999.0\n20\n9999999.0\n\
        0\nVERTEX\n10\n500020.0\n20\n9800000.0\n\
        0\nSEQEND\n\
        0\nLWPOLYLINE\n8\nCLOSED_BULGE\n70\n1\n38\n70.0\n\
        10\n500000.0\n20\n9800000.0\n\
        10\n500020.0\n20\n9800000.0\n42\n1.0\n\
        0\nENDSEC\n0\nEOF\n";

    let (data, report) =
        read_dxf_reader(Cursor::new(legacy_dxf), &DxfReadOptions::default()).unwrap();
    assert_eq!(report.non_default_extrusion_count, 1);
    assert_eq!(data.strings.polylines.len(), 2);

    // Spline control point (999999, 9999999) must be skipped and bulge arc tessellated
    let old_arc = &data.strings.polylines[0];
    assert!(old_arc.vertices.len() > 10);
    assert!(old_arc.vertices.iter().all(|v| v.x < 600_000.0));
    assert!(old_arc.vertices.iter().all(|v| (v.z - 55.0).abs() < 1e-12));

    // Closed LWPOLYLINE with BULGE on the closing segment (last -> first) must tessellate the return arc
    let closed_bulge = &data.strings.polylines[1];
    assert!(closed_bulge.closed);
    assert!(closed_bulge.vertices.len() > 10);
    assert!(closed_bulge
        .vertices
        .iter()
        .all(|v| (v.z - 70.0).abs() < 1e-12));
}

#[test]
fn sanitize_z_aggregation_rules_and_ascii_delimiters() {
    let ox = 500_000.0;
    let oy = 9_800_000.0;
    let mut raw = RawImportData::default();
    raw.points.push(Vec3::new(ox, oy, 102.0), "P");
    raw.points.push(Vec3::new(ox + 0.0002, oy, 98.0), "P");
    raw.points.push(Vec3::new(ox - 0.0002, oy, 105.0), "P");

    for (rule, expected_z) in [
        (ZAggregationRule::Min, 98.0),
        (ZAggregationRule::Max, 105.0),
        (ZAggregationRule::Flag, 102.0),
    ] {
        let cfg = SanitizeConfig {
            z_aggregation: rule,
            ..SanitizeConfig::default()
        };
        let mut rep = DiagnosticReport::new("TEST");
        let res = sanitize_raw_data(&raw, &cfg, &mut rep).unwrap();
        assert_eq!(res.vertices.len(), 1);
        assert!((res.vertices[0].z - expected_z).abs() < 1e-12);
    }

    // Semicolon-delimited ASCII
    let semi = "X;Y;Z\n500001.0;9800001.0;10.5\n500002.0;9800002.0;11.5\n";
    let mut cfg_semi = AsciiFormatConfig::csv_xyz();
    cfg_semi.delimiter = Delimiter::Semicolon;
    let (d_semi, _) = read_ascii_reader(Cursor::new(semi), &cfg_semi).unwrap();
    assert_eq!(d_semi.points.len(), 2);

    // Tab-delimited ASCII
    let tab = "500001.0\t9800001.0\t10.5\n500002.0\t9800002.0\t11.5\n";
    let mut cfg_tab = AsciiFormatConfig::csv_xyz();
    cfg_tab.delimiter = Delimiter::Tab;
    let (d_tab, _) = read_ascii_reader(Cursor::new(tab), &cfg_tab).unwrap();
    assert_eq!(d_tab.points.len(), 2);
}

#[test]
fn sanitize_invalid_config_and_extreme_xy_quarantine() {
    let raw = RawImportData::default();
    let mut rep = DiagnosticReport::new("TEST");

    let bad_configs = [
        SanitizeConfig {
            min_z: 100.0,
            max_z: 50.0,
            ..SanitizeConfig::default()
        },
        SanitizeConfig {
            z_conflict_threshold: -0.1,
            ..SanitizeConfig::default()
        },
        SanitizeConfig {
            breakline_z_warning_threshold: f64::NAN,
            ..SanitizeConfig::default()
        },
    ];
    for bad in bad_configs {
        let err = sanitize_raw_data(&raw, &bad, &mut rep).unwrap_err();
        assert!(matches!(err, IoError::InvalidConfig(_)));
    }

    // Extreme XY coordinate quarantined as xy_out_of_range (prevents i64 grid cast overflow)
    let mut raw_xy = RawImportData::default();
    raw_xy
        .points
        .push(Vec3::new(1e20, 9_800_000.0, 100.0), "BAD");
    raw_xy
        .points
        .push(Vec3::new(500_000.0, 9_800_000.0, 100.0), "OK");
    let mut rep_xy = DiagnosticReport::new("TEST");
    let res_xy = sanitize_raw_data(&raw_xy, &SanitizeConfig::default(), &mut rep_xy).unwrap();
    assert_eq!(res_xy.vertices.len(), 1);
    assert_eq!(rep_xy.quarantined_points.len(), 1);
    assert_eq!(rep_xy.quarantined_points[0].reason, "xy_out_of_range");
}

#[test]
fn dxf_distinguishes_plain_text_and_annotations() {
    let dxf = "\
0
SECTION
2
ENTITIES
0
TEXT
8
PIT_TEXT
7
STANDARD
10
500100.0
20
9800100.0
30
50.0
40
2.5
1
PLAIN_LABEL
0
TEXT
8
PIT_TEXT
7
STANDARD
10
500110.0
20
9800110.0
30
50.0
1
ANNO_XDATA_ON
1001
AcadAnnotative
1000
AnnotativeData
1002
{
1070
1
1070
1
1002
}
0
TEXT
8
PIT_TEXT
7
STANDARD
10
500115.0
20
9800115.0
30
50.0
1
ANNO_XDATA_OFF
1001
AcadAnnotative
1000
AnnotativeData
1002
{
1070
1
1070
0
1002
}
0
MTEXT
8
PIT_TEXT
10
500120.0
20
9800120.0
30
55.0
1
{\\fArial|b1;MULTI LINE}
0
DIMENSION
8
SURVEY
10
500100.0
20
9800100.0
30
50.0
11
500130.0
21
9800130.0
31
50.0
42
12.345
1
RL <>
0
MLEADER
8
SURVEY
10
500100.0
20
9800100.0
30
50.0
12
500140.0
22
9800140.0
32
52.0
304
BENCH CALLOUT
0
ATTRIB
8
BLOCKS
10
500150.0
20
9800150.0
30
53.0
1
BLK-08
0
TEXT
8
ANNO_ELEV
7
STANDARD
10
500160.0
20
9800160.0
30
60.0
1
+60.0m
0
TEXT
8
GENERAL
7
Annotative
10
500170.0
20
9800170.0
30
61.0
1
STYLE_ANNO
0
ENDSEC
0
EOF
";

    let (data, report) = read_dxf_reader(Cursor::new(dxf), &DxfReadOptions::default()).unwrap();
    assert_eq!(data.texts.len(), 9);
    assert_eq!(report.total_texts_in, 9);

    let find = |label: &str| {
        data.texts
            .iter()
            .find(|t| t.text == label)
            .unwrap_or_else(|| panic!("missing text '{label}'"))
    };

    assert_eq!(find("PLAIN_LABEL").kind, havex_geom::TextKind::Text);
    assert_eq!(find("ANNO_XDATA_OFF").kind, havex_geom::TextKind::Text);
    assert_eq!(find("ANNO_XDATA_ON").kind, havex_geom::TextKind::Annotation);
    assert_eq!(find("MULTI LINE").kind, havex_geom::TextKind::Annotation);
    assert_eq!(find("RL 12.35").kind, havex_geom::TextKind::Annotation);
    assert_eq!(
        find("RL 12.35").position,
        Vec3::new(500130.0, 9800130.0, 50.0)
    );
    assert_eq!(find("BENCH CALLOUT").kind, havex_geom::TextKind::Annotation);
    assert_eq!(
        find("BENCH CALLOUT").position,
        Vec3::new(500140.0, 9800140.0, 52.0)
    );
    assert_eq!(find("BLK-08").kind, havex_geom::TextKind::Annotation);
    assert_eq!(find("+60.0m").kind, havex_geom::TextKind::Annotation);
    assert_eq!(find("STYLE_ANNO").kind, havex_geom::TextKind::Annotation);
}

#[test]
fn dxf_tables_layer_ltype_and_entity_style_overrides() {
    let dxf = "0\nSECTION\n2\nTABLES\n\
        0\nTABLE\n2\nLTYPE\n\
        0\nLTYPE\n2\nPIT_DASH\n49\n12.0\n49\n-4.0\n49\n2.0\n49\n-4.0\n\
        0\nENDTAB\n\
        0\nTABLE\n2\nLAYER\n\
        0\nLAYER\n2\nDESIGN_CREST\n62\n1\n370\n35\n6\nPIT_DASH\n\
        0\nLAYER\n2\nHIDDEN_LAYER\n62\n-5\n370\n-3\n6\nDASHED\n\
        0\nLAYER\n2\nTRUECOLOR_L\n62\n2\n420\n16744448\n370\n70\n6\nCONTINUOUS\n\
        0\nENDTAB\n\
        0\nENDSEC\n\
        0\nSECTION\n2\nENTITIES\n\
        0\nLINE\n8\nDESIGN_CREST\n62\n256\n370\n-1\n6\nBYLAYER\n\
        10\n500000.0\n20\n9800000.0\n30\n100.0\n\
        11\n500010.0\n21\n9800000.0\n31\n100.0\n\
        0\nPOLYLINE\n8\nDESIGN_CREST\n70\n8\n62\n3\n370\n60\n6\nPIT_DASH\n48\n1.5\n\
        0\nVERTEX\n10\n500000.0\n20\n9800010.0\n30\n105.0\n\
        0\nVERTEX\n10\n500020.0\n20\n9800010.0\n30\n105.0\n\
        0\nSEQEND\n\
        0\nENDSEC\n0\nEOF\n";

    let (data, _report) = read_dxf_reader(Cursor::new(dxf), &DxfReadOptions::default()).unwrap();
    assert_eq!(data.layer_styles.len(), 3);

    let crest = &data.layer_styles["DESIGN_CREST"];
    assert_eq!(crest.color, Some([1.0, 0.0, 0.0, 1.0]));
    assert!((crest.lineweight_mm.unwrap() - 0.35).abs() < 1e-5);
    assert!(!crest.is_off);
    match &crest.linetype {
        havex_io::LineTypePattern::Custom { name, elements_mm } => {
            assert_eq!(name, "PIT_DASH");
            assert_eq!(elements_mm, &[12.0, -4.0, 2.0, -4.0]);
        }
        other => panic!("expected custom PIT_DASH pattern, got {other:?}"),
    }

    let hidden = &data.layer_styles["HIDDEN_LAYER"];
    assert!(hidden.is_off);
    assert_eq!(hidden.color, Some([0.0, 0.0, 1.0, 1.0]));
    assert_eq!(hidden.lineweight_mm, None);
    assert_eq!(hidden.linetype, havex_io::LineTypePattern::Dashed);

    let tc = &data.layer_styles["TRUECOLOR_L"];
    // 16744448 = 0xFF8000 (orange)
    let tc_col = tc.color.unwrap();
    assert!((tc_col[0] - 1.0).abs() < 1e-4);
    assert!((tc_col[1] - (128.0 / 255.0)).abs() < 1e-3);
    assert!(tc_col[2] < 1e-4);
    assert!((tc.lineweight_mm.unwrap() - 0.70).abs() < 1e-5);
    assert_eq!(tc.linetype, havex_io::LineTypePattern::Solid);

    assert_eq!(data.strings.polylines.len(), 2);
    assert_eq!(data.polyline_styles.len(), 2);
    // First entity is pure ByLayer -> None
    assert!(data.polyline_styles[0].is_none());
    // Second entity (legacy POLYLINE) overrides color (ACI 3 green), lineweight (0.60 mm), linetype (PIT_DASH), scale (1.5)
    let ent = data.polyline_styles[1].as_ref().unwrap();
    assert_eq!(ent.color, Some([0.0, 1.0, 0.0, 1.0]));
    assert!((ent.lineweight_mm.unwrap() - 0.60).abs() < 1e-5);
    assert!((ent.linetype_scale.unwrap() - 1.5).abs() < 1e-5);
    assert!(matches!(
        ent.linetype,
        Some(havex_io::LineTypePattern::Custom { .. })
    ));
}
