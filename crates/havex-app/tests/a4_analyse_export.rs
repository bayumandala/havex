#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_app::state::{
    AnalyseMeasurementKind, AppState, InteractionMode, PickedAnalysePoint, SnapSourceKind,
};
use havex_geom::{RawTriangleMesh, TinMesh, Vec3};
use havex_io::{read_dxf_file, DxfReadOptions, ExportCategory};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const UTM_E: f64 = 500_000.123_4;
const UTM_N: f64 = 9_800_000.567_8;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_test_dir(tag: &str) -> PathBuf {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("havex_a4_{tag}_{}_{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_sloped_tin(e0: f64, n0: f64, size: f64, z0: f64, slope_e: f64) -> TinMesh {
    let z1 = z0 + slope_e * size;
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(e0, n0, z0),
            Vec3::new(e0 + size, n0, z1),
            Vec3::new(e0 + size, n0 + size, z1),
            Vec3::new(e0, n0 + size, z0),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec!["SURF".to_string(), "SURF".to_string()],
    };
    TinMesh::from_raw_mesh(&raw, 1e-6, 1e-10).unwrap()
}

#[test]
fn p2p_export_csv_and_dxf_utm_roundtrip_sub_millimeter() {
    let project_dir = unique_test_dir("p2p");
    let mut state = AppState::new();
    state.project_dir = Some(project_dir.clone());

    let tin = build_sloped_tin(UTM_E, UTM_N, 200.0, 125.4321, 0.10);
    state.add_surface_tin("TopoUTM", tin, None).unwrap();

    let p1 = Vec3::new(UTM_E + 20.125, UTM_N + 50.375, 125.4321 + 2.0125);
    let p2 = Vec3::new(UTM_E + 120.625, UTM_N + 85.875, 125.4321 + 12.0625);

    state.interaction_mode = InteractionMode::Measure3D;
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p1,
        source: SnapSourceKind::Surface,
        layer_name: Some("TopoUTM".to_string()),
    });
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p2,
        source: SnapSourceKind::Surface,
        layer_name: Some("TopoUTM".to_string()),
    });
    assert_eq!(
        state.effective_analyse_kind(),
        Some(AnalyseMeasurementKind::PointToPoint)
    );

    let reports_dir = state
        .resolve_export_directory(ExportCategory::ReportCsvOrExcel)
        .expect("reports/ dir in project mode");
    let exports_dir = state
        .resolve_export_directory(ExportCategory::CadDxf)
        .expect("exports/ dir in project mode");
    assert_eq!(
        reports_dir.file_name().and_then(|s| s.to_str()),
        Some("reports")
    );
    assert_eq!(
        exports_dir.file_name().and_then(|s| s.to_str()),
        Some("exports")
    );

    let csv_path = reports_dir.join("analyse_p2p.csv");
    let dxf_path = exports_dir.join("analyse_p2p.dxf");
    state.export_analyse_csv(&csv_path).unwrap();
    state.export_analyse_dxf(&dxf_path).unwrap();

    // Verify CSV contains full f64 UTM coordinates (no local origin shift) and sections
    let csv_text = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv_text.contains("Section,Summary"));
    assert!(csv_text.contains("Section,Points"));
    assert!(csv_text.contains("Section,Surface Profile"));
    assert!(csv_text.contains(&format!("{:.6}", p1.x)));
    assert!(csv_text.contains(&format!("{:.6}", p1.y)));
    assert!(csv_text.contains(&format!("{:.6}", p2.x)));
    assert!(csv_text.contains(&format!("{:.6}", p2.y)));

    // Round-trip DXF via havex-io parser and verify coordinates match < 1 mm (1e-3 m)
    let (raw, _diag) = read_dxf_file(&dxf_path, &DxfReadOptions::default()).unwrap();
    let p2p_line = raw
        .strings
        .polylines
        .iter()
        .find(|pl| pl.layer == "ANALYSE_P2P")
        .expect("ANALYSE_P2P line exported");
    assert_eq!(p2p_line.vertices.len(), 2);
    assert!(
        p2p_line.vertices[0].distance_3d(p1) < 1e-3,
        "P1 drift: {}",
        p2p_line.vertices[0].distance_3d(p1)
    );
    assert!(
        p2p_line.vertices[1].distance_3d(p2) < 1e-3,
        "P2 drift: {}",
        p2p_line.vertices[1].distance_3d(p2)
    );

    // Surface profile polyline should also be present in full UTM coordinates
    let prof_line = raw
        .strings
        .polylines
        .iter()
        .find(|pl| pl.layer == "ANALYSE_PROFILE")
        .expect("ANALYSE_PROFILE polyline exported");
    assert!(prof_line.vertices.len() >= 2);
    assert!(prof_line.vertices[0].x > 500_000.0);
    assert!(prof_line.vertices[0].y > 9_800_000.0);

    // Primary metric text label at midpoint
    let label = raw
        .texts
        .iter()
        .find(|t| t.layer == "ANALYSE_LABEL")
        .expect("ANALYSE_LABEL text exported");
    let expected_mid = Vec3::new(
        0.5 * (p1.x + p2.x),
        0.5 * (p1.y + p2.y),
        0.5 * (p1.z + p2.z),
    );
    assert!(
        label.position.distance_3d(expected_mid) < 1e-3,
        "label position drift: {}",
        label.position.distance_3d(expected_mid)
    );
    assert!(label.text.contains("2D="));
    assert!(label.text.contains("3D="));
    assert!(label.text.contains("Grd="));

    let _ = std::fs::remove_dir_all(&project_dir);
}

#[test]
fn closed_polyline_export_csv_and_dxf_utm_roundtrip_sub_millimeter() {
    let project_dir = unique_test_dir("polyline");
    let mut state = AppState::new();
    state.project_dir = Some(project_dir.clone());

    let tin = build_sloped_tin(UTM_E, UTM_N, 300.0, 200.0, 0.10);
    state.add_surface_tin("PitSurface", tin, None).unwrap();

    state.interaction_mode = InteractionMode::MeasurePolyline;
    state.set_analyse_polyline_closed(true);

    let corners = [
        Vec3::new(UTM_E + 25.0, UTM_N + 25.0, 202.5),
        Vec3::new(UTM_E + 125.0, UTM_N + 25.0, 212.5),
        Vec3::new(UTM_E + 125.0, UTM_N + 125.0, 212.5),
        Vec3::new(UTM_E + 25.0, UTM_N + 125.0, 202.5),
    ];
    for pt in corners {
        state.record_polyline_point(PickedAnalysePoint {
            position: pt,
            source: SnapSourceKind::Surface,
            layer_name: Some("PitSurface".to_string()),
        });
    }
    state.finish_analyse_polyline().unwrap();
    assert_eq!(
        state.effective_analyse_kind(),
        Some(AnalyseMeasurementKind::Polyline)
    );

    let csv_path = state
        .resolve_export_directory(ExportCategory::ReportCsvOrExcel)
        .unwrap()
        .join("analyse_poly.csv");
    let dxf_path = state
        .resolve_export_directory(ExportCategory::CadDxf)
        .unwrap()
        .join("analyse_poly.dxf");
    state.export_analyse_csv(&csv_path).unwrap();
    state.export_analyse_dxf(&dxf_path).unwrap();

    let csv_text = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv_text.contains("Section,Summary"));
    assert!(csv_text.contains("Section,Points"));
    assert!(csv_text.contains("Section,Segments"));
    assert!(csv_text.contains("Section,Surface Profile"));
    assert!(csv_text.contains("10000.000"));

    let (raw, _diag) = read_dxf_file(&dxf_path, &DxfReadOptions::default()).unwrap();
    let poly = raw
        .strings
        .polylines
        .iter()
        .find(|pl| pl.layer == "ANALYSE_POLYLINE")
        .expect("ANALYSE_POLYLINE exported");
    assert!(poly.closed, "closed polyline flag should round-trip");
    assert_eq!(poly.vertices.len(), corners.len());
    for (got, expected) in poly.vertices.iter().zip(corners.iter()) {
        assert!(
            got.distance_3d(*expected) < 1e-3,
            "vertex drift: {} (got={got:?}, expected={expected:?})",
            got.distance_3d(*expected)
        );
    }

    let label = raw
        .texts
        .iter()
        .find(|t| t.layer == "ANALYSE_LABEL")
        .expect("ANALYSE_LABEL text exported");
    assert!(label.text.contains("Area=10000.000m2"));
    let expected_centroid = Vec3::new(UTM_E + 75.0, UTM_N + 75.0, 207.5);
    assert!(label.position.distance_3d(expected_centroid) < 1e-3);

    let _ = std::fs::remove_dir_all(&project_dir);
}

#[test]
fn save_feedback_log_writes_all_session_entries_ignoring_ui_filters() {
    let project_dir = unique_test_dir("feedback_log");
    let mut state = AppState::new();
    state.project_dir = Some(project_dir.clone());
    state.clear_feedback();

    state.log_info("Session started at UTM 500000");
    state.log_result("P2P Distance 2D=100.000 m");
    state.log_warn("Ray parallel to Z=0 plane");
    state.log_error("Failed to open sample file");

    // Disable some UI display filters; Save Log must still export ALL session entries.
    state.feedback.show_info = false;
    state.feedback.show_warn = false;

    let reports_dir = state
        .resolve_export_directory(ExportCategory::ReportCsvOrExcel)
        .expect("reports/ dir");
    let log_path = reports_dir.join("feedback_log.txt");
    let written = state.save_feedback_log(&log_path).unwrap();
    assert_eq!(written, 4);
    assert_eq!(written, state.feedback_entries().len());

    let content = std::fs::read_to_string(&log_path).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].contains("[INFO] Session started at UTM 500000"));
    assert!(lines[1].contains("[RESULT] P2P Distance 2D=100.000 m"));
    assert!(lines[2].contains("[WARN] Ray parallel to Z=0 plane"));
    assert!(lines[3].contains("[ERROR] Failed to open sample file"));

    let _ = std::fs::remove_dir_all(&project_dir);
}

#[test]
fn export_without_active_measurement_returns_error() {
    let dir = unique_test_dir("empty_export");
    let state = AppState::new();
    assert!(state.export_analyse_csv(&dir.join("empty.csv")).is_err());
    assert!(state.export_analyse_dxf(&dir.join("empty.dxf")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
