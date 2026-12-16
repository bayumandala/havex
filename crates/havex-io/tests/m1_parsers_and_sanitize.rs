#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_domain::{SanitizeConfig, ZAggregationRule};
use havex_geom::{Polyline3D, RawTriangleMesh, Vec3};
use havex_io::{
    read_ascii_reader, read_dxf_reader, sanitize_raw_data, AsciiFormatConfig, DiagnosticReport,
    DxfReadOptions, IoError, RawImportData, Severity,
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
