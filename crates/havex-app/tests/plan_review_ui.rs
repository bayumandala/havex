#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_app::state::{AppState, GpsCalibrationUiState, GpsInputMode, SurfaceColorChoice};
use havex_app::worker::{JobOutcome, WorkerManager};
use havex_domain::{OverlayDashStyle, PlanReviewZoneMetrics};
use havex_geom::{
    latlon_to_utm, Aabb2, BenchmarkPoint, BoundaryFeature, BoundaryPolygon, PlanReviewMode,
    PointCloud, Polyline3D, RawTriangleMesh, StringSet, TinMesh, Vec2, Vec3,
};
use havex_io::{CadEntityStyle, RawImportData, HAVEX_INTERNAL_DIR};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use zip::ZipArchive;

fn make_flat_tin(x0: f64, y0: f64, size: f64, z: f64) -> TinMesh {
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(x0, y0, z),
            Vec3::new(x0 + size, y0, z),
            Vec3::new(x0 + size, y0 + size, z),
            Vec3::new(x0, y0 + size, z),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: Vec::new(),
    };
    TinMesh::from_raw_mesh(&raw, 1e-6, 1e-8).unwrap()
}

fn make_square_boundary(id: u32, label: &str, x0: f64, y0: f64, size: f64) -> BoundaryFeature {
    BoundaryFeature {
        id,
        label: label.to_string(),
        source_layer: label.to_string(),
        polygon: BoundaryPolygon {
            exterior: vec![
                Vec2::new(x0, y0),
                Vec2::new(x0 + size, y0),
                Vec2::new(x0 + size, y0 + size),
                Vec2::new(x0, y0 + size),
            ],
            holes: Vec::new(),
        },
        aabb: Aabb2::new(Vec2::new(x0, y0), Vec2::new(x0 + size, y0 + size)),
        area_2d: size * size,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    }
}

fn poll_until_idle(state: &mut AppState, timeout_secs: u64) {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while state.worker.is_busy() {
        assert!(
            Instant::now() < deadline,
            "background worker timed out after {timeout_secs}s"
        );
        state.poll_worker(16.0 / 9.0);
        std::thread::sleep(Duration::from_millis(10));
    }
    state.poll_worker(16.0 / 9.0);
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "havex_pr_ui_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_zip_entries(path: &Path) -> (Vec<String>, Option<String>) {
    let file = File::open(path).unwrap();
    let mut archive = ZipArchive::new(file).unwrap();
    let mut names = Vec::with_capacity(archive.len());
    let mut viewer_json = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().to_string();
        if name == "viewer_payload.json" {
            let mut buf = String::new();
            entry.read_to_string(&mut buf).unwrap();
            viewer_json = Some(buf);
        }
        names.push(name);
    }
    names.sort();
    (names, viewer_json)
}

#[test]
fn plan_review_worker_cut_fill_and_cooperative_cancel() {
    let mut state = AppState::new();
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;

    // 100 x 100 m area = 10,000 m²
    // Cut scenario: prev=100, design=90, actual=88 -> plan=100k BCM, actual=120k BCM, overdig=20k BCM
    let prev_id = state
        .add_surface_tin(
            "Topo_Awal".to_string(),
            make_flat_tin(e0, n0, 100.0, 100.0),
            None,
        )
        .unwrap();
    let design_id = state
        .add_surface_tin(
            "Desain_Cut".to_string(),
            make_flat_tin(e0, n0, 100.0, 90.0),
            None,
        )
        .unwrap();
    let actual_id = state
        .add_surface_tin(
            "Topo_Akhir".to_string(),
            make_flat_tin(e0, n0, 100.0, 88.0),
            None,
        )
        .unwrap();

    state.volume.plan_review.mode = PlanReviewMode::Cut;
    state.volume.plan_review.topo_prev_id = Some(prev_id.clone());
    state.volume.plan_review.design_id = Some(design_id);
    state.volume.plan_review.topo_actual_id = Some(actual_id);
    state.volume.plan_review.tolerance_m = 0.5;
    state.volume.plan_review.week_label = "W51 Cut".to_string();

    state.dispatch_plan_review().unwrap();
    poll_until_idle(&mut state, 15);

    assert!(
        state.last_error.is_none(),
        "unexpected error: {:?}",
        state.last_error
    );
    let cut_summary = state.volume.plan_review.last_summary.as_ref().unwrap();
    assert_eq!(cut_summary.mode, PlanReviewMode::Cut);
    match cut_summary.totals {
        PlanReviewZoneMetrics::Cut { in_design, .. } => {
            assert!((in_design.planned_cut_volume_bcm - 100_000.0).abs() < 1e-3);
            assert!((in_design.actual_cut_volume_bcm - 120_000.0).abs() < 1e-3);
            assert!((in_design.overdig_volume_bcm - 20_000.0).abs() < 1e-3);
            assert!((in_design.on_design_volume_bcm - 100_000.0).abs() < 1e-3);
        }
        other => panic!("expected Cut metrics, got {other:?}"),
    }

    // Fill scenario: prev=100, design=110, actual=112 -> plan=100k BCM, actual=120k BCM, overfill=20k BCM
    let design_fill_id = state
        .add_surface_tin(
            "Desain_Fill".to_string(),
            make_flat_tin(e0, n0, 100.0, 110.0),
            None,
        )
        .unwrap();
    let actual_fill_id = state
        .add_surface_tin(
            "Actual_Fill".to_string(),
            make_flat_tin(e0, n0, 100.0, 112.0),
            None,
        )
        .unwrap();

    state.volume.plan_review.mode = PlanReviewMode::Fill;
    state.volume.plan_review.topo_prev_id = Some(prev_id);
    state.volume.plan_review.design_id = Some(design_fill_id);
    state.volume.plan_review.topo_actual_id = Some(actual_fill_id);
    state.volume.plan_review.week_label = "W51 Fill".to_string();

    state.dispatch_plan_review().unwrap();
    poll_until_idle(&mut state, 15);

    assert!(
        state.last_error.is_none(),
        "unexpected error: {:?}",
        state.last_error
    );
    let fill_summary = state.volume.plan_review.last_summary.as_ref().unwrap();
    assert_eq!(fill_summary.mode, PlanReviewMode::Fill);
    match fill_summary.totals {
        PlanReviewZoneMetrics::Fill { in_design, .. } => {
            assert!((in_design.planned_fill_volume_bcm - 100_000.0).abs() < 1e-3);
            assert!((in_design.actual_fill_volume_bcm - 120_000.0).abs() < 1e-3);
            assert!((in_design.overfill_volume_bcm - 20_000.0).abs() < 1e-3);
        }
        other => panic!("expected Fill metrics, got {other:?}"),
    }

    // Cooperative cancellation test via WorkerManager
    let mut wm = WorkerManager::new();
    let status = wm.submit_custom("Plan Review Cancel Test", |job_id, cancel, _tx| {
        let start = Instant::now();
        while !cancel.load(Ordering::SeqCst) {
            if start.elapsed() > Duration::from_secs(5) {
                return JobOutcome::Failed {
                    job_id,
                    error: "cancel signal never arrived".to_string(),
                };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        JobOutcome::Cancelled {
            job_id,
            stage: "Plan Review".to_string(),
        }
    });
    assert!(wm.is_busy());
    assert_eq!(wm.cancel_active(), Some(status.job_id));

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut final_outcome = None;
    while Instant::now() < deadline {
        let (_, outcome) = wm.poll();
        if let Some(o) = outcome {
            final_outcome = Some(o);
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(
        final_outcome,
        Some(JobOutcome::Cancelled { ref stage, .. }) if stage == "Plan Review"
    ));
}

#[test]
fn plan_review_export_4file_report_and_5file_gps_with_custom_overlay() {
    let temp = unique_temp_dir("export");
    let mut state = AppState::new();
    state.gps_calibration = GpsCalibrationUiState::load_from_path(temp.join("gps_presets.json"));

    let e0 = 420_000.0;
    let n0 = 9_689_000.0;

    let prev_id = state
        .add_surface_tin(
            "Topo_Prev".to_string(),
            make_flat_tin(e0, n0, 80.0, 100.0),
            None,
        )
        .unwrap();
    let design_id = state
        .add_surface_tin(
            "Design_Pit".to_string(),
            make_flat_tin(e0, n0, 80.0, 92.0),
            None,
        )
        .unwrap();
    let actual_id = state
        .add_surface_tin(
            "Topo_Act".to_string(),
            make_flat_tin(e0, n0, 80.0, 90.0),
            None,
        )
        .unwrap();

    // Add a 2D custom overlay layer in Layer Tree
    let overlay_bnd_id = state
        .add_boundary_features(
            "Batas_LOM".to_string(),
            vec![make_square_boundary(1, "LOM", e0 + 10.0, n0 + 10.0, 60.0)],
            None,
        )
        .unwrap();

    state.sync_plan_review_overlays();
    let ov = state
        .volume
        .plan_review
        .overlays
        .iter_mut()
        .find(|o| o.boundary_layer_id == overlay_bnd_id)
        .unwrap();
    ov.enabled = true;
    ov.color_hex = "#111827".to_string();
    ov.dash = OverlayDashStyle::Dashed;

    state.volume.plan_review.mode = PlanReviewMode::Cut;
    state.volume.plan_review.topo_prev_id = Some(prev_id);
    state.volume.plan_review.design_id = Some(design_id);
    state.volume.plan_review.topo_actual_id = Some(actual_id);
    state.volume.plan_review.week_label = "Review_W51".to_string();
    state.volume.plan_review.tolerance_m = 1.0;

    state.dispatch_plan_review().unwrap();
    poll_until_idle(&mut state, 15);
    assert!(state.volume.plan_review.last_summary.is_some());

    // 1. Export 4-file Report ZIP (no viewer_payload.json, no _gps suffix)
    let report_zip = temp.join("Review_W51_report.zip");
    state
        .dispatch_export_plan_review_zip(report_zip.clone(), false)
        .unwrap();
    poll_until_idle(&mut state, 30);
    assert!(
        state.last_error.is_none(),
        "export error: {:?}",
        state.last_error
    );
    assert!(report_zip.exists(), "4-file report ZIP must exist");
    let (names_4, viewer_4) = read_zip_entries(&report_zip);
    assert_eq!(names_4.len(), 4);
    assert!(viewer_4.is_none());
    assert!(names_4.contains(&"rainbow_contour_map.png".to_string()));
    assert!(names_4.contains(&"review_summary.json".to_string()));
    assert!(names_4.contains(&"review_summary.md".to_string()));
    assert!(names_4.contains(&"block_summary.csv".to_string()));

    // 2. Save a local GPS preset and export 5-file Havvr Viewer ZIP with GPS + custom overlay
    state.gps_calibration.editing_name = "Site_Test_50S".to_string();
    state.gps_calibration.utm_zone = 50;
    state.gps_calibration.hemisphere = 'S';
    state.gps_calibration.dx_m = -14.25;
    state.gps_calibration.dy_m = 32.75;
    state.gps_calibration.save_current_preset().unwrap();

    state.volume.plan_review.include_gps = true;
    state.volume.plan_review.selected_gps_preset = Some("Site_Test_50S".to_string());

    let viewer_base = temp.join("Review_W51_viewer.zip");
    let viewer_gps_expected = temp.join("Review_W51_viewer_gps.zip");
    state
        .dispatch_export_plan_review_zip(viewer_base, true)
        .unwrap();
    poll_until_idle(&mut state, 30);
    assert!(
        state.last_error.is_none(),
        "viewer export error: {:?}",
        state.last_error
    );
    assert!(
        viewer_gps_expected.exists(),
        "5-file Havvr Viewer ZIP must auto-apply _gps.zip suffix"
    );

    let (names_5, viewer_json_str) = read_zip_entries(&viewer_gps_expected);
    assert_eq!(names_5.len(), 5);
    let payload: serde_json::Value = serde_json::from_str(&viewer_json_str.unwrap()).unwrap();
    assert_eq!(payload["schema"], "rc-viewer/2");
    assert_eq!(payload["geo_ref"]["utm_zone"], 50);
    assert_eq!(payload["geo_ref"]["hemisphere"], "S");
    assert!((payload["geo_ref"]["dx_m"].as_f64().unwrap() - (-14.25)).abs() < 1e-6);
    assert!((payload["geo_ref"]["dy_m"].as_f64().unwrap() - 32.75).abs() < 1e-6);

    let custom = payload["overlays"]["custom"].as_array().unwrap();
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0]["name"], "Batas_LOM");
    assert_eq!(custom[0]["color"], "#111827");
    assert_eq!(custom[0]["dash"], "dashed");
    assert!(!custom[0]["paths"].as_array().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn gps_presets_local_roundtrip_and_never_written_to_project_json() {
    let temp = unique_temp_dir("gps_privacy");
    let presets_path = temp.join("local_only_gps_presets.json");
    let project_dir = temp.join("sample_project");
    std::fs::create_dir_all(&project_dir).unwrap();

    let mut gps = GpsCalibrationUiState::load_from_path(presets_path.clone());
    gps.input_mode = GpsInputMode::BenchmarkFit;
    gps.utm_zone = 50;
    gps.hemisphere = 'S';

    let (e1, n1) = latlon_to_utm(-1.8000, 117.0000, 50, 'S').unwrap();
    let (e2, n2) = latlon_to_utm(-1.8100, 117.0100, 50, 'S').unwrap();
    let secret_dx = 123.4567;
    let secret_dy = -987.6543;
    gps.benchmark_rows = vec![
        BenchmarkPoint {
            e_map: e1 + secret_dx,
            n_map: n1 + secret_dy,
            lat: -1.8000,
            lon: 117.0000,
        },
        BenchmarkPoint {
            e_map: e2 + secret_dx,
            n_map: n2 + secret_dy,
            lat: -1.8100,
            lon: 117.0100,
        },
    ];

    let max_res = gps.fit_benchmarks().unwrap();
    assert!(
        max_res < 1e-6,
        "exact translation fit should have ~0 residual"
    );
    assert!((gps.dx_m - secret_dx).abs() < 1e-6);
    assert!((gps.dy_m - secret_dy).abs() < 1e-6);

    gps.editing_name = "Private_Site_Offset".to_string();
    gps.save_current_preset().unwrap();

    // Reload from isolated path and verify round-trip
    let reloaded = GpsCalibrationUiState::load_from_path(presets_path.clone());
    assert_eq!(
        reloaded.presets.active_preset.as_deref(),
        Some("Private_Site_Offset")
    );
    let cal = reloaded.presets.active_calibration().unwrap();
    assert!((cal.dx_m - secret_dx).abs() < 1e-6);
    assert!((cal.dy_m - secret_dy).abs() < 1e-6);
    assert_eq!(cal.control_points_count, 2);

    // Save a Havex project and verify project.json NEVER contains GPS offsets
    let mut state = AppState::new();
    state.gps_calibration = reloaded;
    state
        .add_surface_tin(
            "Topo".to_string(),
            make_flat_tin(500_000.0, 9_800_000.0, 50.0, 100.0),
            None,
        )
        .unwrap();
    state.dispatch_save_project(project_dir.clone());
    poll_until_idle(&mut state, 15);
    assert!(
        state.last_error.is_none(),
        "save project error: {:?}",
        state.last_error
    );

    let manifest_path = project_dir.join(HAVEX_INTERNAL_DIR).join("project.json");
    let manifest_text = std::fs::read_to_string(&manifest_path).unwrap();
    assert!(!manifest_text.contains("Private_Site_Offset"));
    assert!(!manifest_text.contains("123.4567"));
    assert!(!manifest_text.contains("-987.6543"));
    assert!(!manifest_text.contains("geo_ref"));

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn zoom_to_hotspot_and_rainbow_3d_preview_toggle() {
    let mut state = AppState::new();
    let e0 = 500_000.0;
    let n0 = 9_800_000.0;

    let prev_id = state
        .add_surface_tin(
            "Topo_Prev".to_string(),
            make_flat_tin(e0, n0, 100.0, 100.0),
            None,
        )
        .unwrap();
    let design_id = state
        .add_surface_tin(
            "Design".to_string(),
            make_flat_tin(e0, n0, 100.0, 95.0),
            None,
        )
        .unwrap();
    let actual_id = state
        .add_surface_tin(
            "Topo_Act".to_string(),
            make_flat_tin(e0, n0, 100.0, 92.0),
            None,
        )
        .unwrap();

    state.volume.plan_review.mode = PlanReviewMode::Cut;
    state.volume.plan_review.topo_prev_id = Some(prev_id);
    state.volume.plan_review.design_id = Some(design_id);
    state.volume.plan_review.topo_actual_id = Some(actual_id.clone());
    state.volume.plan_review.tolerance_m = 1.0;

    // 1. Zoom-to-Hotspot focuses Camera64 in RTC f64 cleanly
    let hotspot_e = e0 + 42.5;
    let hotspot_n = n0 + 67.25;
    state
        .zoom_to_plan_review_hotspot(hotspot_e, hotspot_n)
        .unwrap();

    let origin = state.project_origin.unwrap();
    let target_world = [
        origin[0] + state.camera.target_rtc.x,
        origin[1] + state.camera.target_rtc.y,
        origin[2] + state.camera.target_rtc.z,
    ];
    assert!((target_world[0] - hotspot_e).abs() < 1e-9);
    assert!((target_world[1] - hotspot_n).abs() < 1e-9);
    assert!((target_world[2] - 92.0).abs() < 1e-6);

    // Non-finite coordinates return structured Err instead of panicking
    assert!(state
        .zoom_to_plan_review_hotspot(f64::NAN, hotspot_n)
        .is_err());

    // 2. 3D Rainbow Preview toggle applies OverdigDeviation and restores Solid on disable
    state.set_plan_review_rainbow_preview(true).unwrap();
    let act_surf = state.surfaces.iter().find(|s| s.id == actual_id).unwrap();
    assert_eq!(act_surf.color_choice, SurfaceColorChoice::OverdigDeviation);

    state.set_plan_review_rainbow_preview(false).unwrap();
    let act_surf = state.surfaces.iter().find(|s| s.id == actual_id).unwrap();
    assert_eq!(act_surf.color_choice, SurfaceColorChoice::Solid);
}

#[test]
fn custom_overlay_extracts_polygons_and_lines_with_custom_name_and_design_preserves_multi_color() {
    let mut state = AppState::new();
    let e0 = 420_000.0;
    let n0 = 9_689_000.0;

    // 1. Mixed DXF layer: 1 closed polygon + 1 open line + 2 standalone points (points ignored).
    let mixed_raw = RawImportData {
        points: PointCloud {
            points: vec![
                Vec3::new(e0 + 15.0, n0 + 15.0, 100.0),
                Vec3::new(e0 + 35.0, n0 + 25.0, 101.0),
            ],
            layers: vec!["MIXED".to_string(); 2],
        },
        strings: StringSet {
            polylines: vec![
                Polyline3D {
                    vertices: vec![
                        Vec3::new(e0, n0, 100.0),
                        Vec3::new(e0 + 50.0, n0, 100.0),
                        Vec3::new(e0 + 50.0, n0 + 50.0, 100.0),
                        Vec3::new(e0, n0 + 50.0, 100.0),
                    ],
                    closed: true,
                    layer: "MIXED".to_string(),
                    string_id: None,
                },
                Polyline3D {
                    vertices: vec![
                        Vec3::new(e0 + 5.0, n0 + 25.0, 100.0),
                        Vec3::new(e0 + 45.0, n0 + 25.0, 100.0),
                    ],
                    closed: false,
                    layer: "MIXED".to_string(),
                    string_id: None,
                },
            ],
        },
        polyline_styles: vec![
            Some(CadEntityStyle {
                color: Some([1.0, 0.0, 0.0, 1.0]), // #FF0000 (Crest)
                ..Default::default()
            }),
            Some(CadEntityStyle {
                color: Some([0.0, 0.0, 1.0, 1.0]), // #0000FF (Toe)
                ..Default::default()
            }),
        ],
        ..Default::default()
    };
    let mixed_id = state
        .add_cad_layer(
            "site.dxf",
            "MIXED",
            mixed_raw,
            vec![make_square_boundary(1, "MIXED", e0, n0, 50.0)],
            None,
            None,
        )
        .unwrap();

    // 2. Points-only DXF layer must not be exported.
    let pts_raw = RawImportData {
        points: PointCloud {
            points: vec![Vec3::new(e0 + 60.0, n0 + 60.0, 99.5)],
            layers: vec!["PATOK".to_string()],
        },
        ..Default::default()
    };
    let pts_id = state
        .add_cad_layer("site.dxf", "PATOK", pts_raw, vec![], None, None)
        .unwrap();

    state.sync_plan_review_overlays();
    for ov in &mut state.volume.plan_review.overlays {
        if ov.boundary_layer_id == mixed_id {
            ov.enabled = true;
            ov.custom_name = "Jalan & Batas Pit".to_string();
        } else if ov.boundary_layer_id == pts_id {
            ov.enabled = true;
        }
    }

    let extracted = state.extract_custom_overlays_for_plan_review();
    assert_eq!(extracted.len(), 1, "points-only layer should be skipped");

    let mixed_ov = &extracted[0];
    assert_eq!(mixed_ov.name, "Jalan & Batas Pit");
    assert_eq!(
        mixed_ov.paths.len(),
        2,
        "must include both closed polygon and open line"
    );
    assert_eq!(
        mixed_ov.paths[0].len(),
        5,
        "closed polygon must close back to first vertex"
    );
    assert_eq!(mixed_ov.paths[1].len(), 2, "open line must stay 2 vertices");

    // 3. Linked Design surface must preserve per-entity multi-color DXF lines.
    let design_id = state
        .add_surface_tin(
            "Design_Pit".to_string(),
            make_flat_tin(e0, n0, 50.0, 90.0),
            None,
        )
        .unwrap();
    if let Some(bnd) = state.boundaries.iter_mut().find(|b| b.id == mixed_id) {
        bnd.built_surface_id = Some(design_id.clone());
    }
    let (design_lines, fallback_dxf) = state.extract_design_lines_for_plan_review(&design_id);
    assert!(fallback_dxf.is_none());
    assert_eq!(design_lines.len(), 2);
    assert_eq!(design_lines[0].1, "#FF0000");
    assert_eq!(design_lines[1].1, "#0000FF");
}

#[test]
fn havvr_standalone_2d_and_3d_zip_export_with_optional_gps() {
    let tmp = unique_temp_dir("standalone_2d_3d");
    let mut state = AppState::new();
    state.gps_calibration = GpsCalibrationUiState::load_from_path(tmp.join("gps_presets.json"));
    state.gps_calibration.editing_name = "Site50S".to_string();
    state.gps_calibration.input_mode = GpsInputMode::DirectTranslation;
    state.gps_calibration.utm_zone = 50;
    state.gps_calibration.hemisphere = 'S';
    state.gps_calibration.dx_m = 12.5;
    state.gps_calibration.dy_m = -4.25;
    state.gps_calibration.save_current_preset().unwrap();

    let e0 = 420_000.0;
    let n0 = 9_689_000.0;

    // Add two 2D CAD layers
    let l1_id = state
        .add_cad_layer(
            "site.dxf",
            "LOM_BOUNDARY",
            RawImportData {
                strings: StringSet {
                    polylines: vec![Polyline3D {
                        vertices: vec![
                            Vec3::new(e0, n0, 100.0),
                            Vec3::new(e0 + 50.0, n0, 100.0),
                            Vec3::new(e0 + 50.0, n0 + 50.0, 100.0),
                            Vec3::new(e0, n0 + 50.0, 100.0),
                        ],
                        closed: true,
                        layer: "LOM_BOUNDARY".to_string(),
                        string_id: None,
                    }],
                },
                ..Default::default()
            },
            vec![make_square_boundary(1, "LOM_BOUNDARY", e0, n0, 50.0)],
            None,
            None,
        )
        .unwrap();
    let l2_id = state
        .add_cad_layer(
            "site.dxf",
            "HAUL_ROAD",
            RawImportData {
                strings: StringSet {
                    polylines: vec![Polyline3D {
                        vertices: vec![
                            Vec3::new(e0 + 5.0, n0 + 5.0, 100.0),
                            Vec3::new(e0 + 45.0, n0 + 45.0, 100.0),
                        ],
                        closed: false,
                        layer: "HAUL_ROAD".to_string(),
                        string_id: None,
                    }],
                },
                ..Default::default()
            },
            vec![],
            None,
            None,
        )
        .unwrap();

    let l3_id = state
        .add_cad_layer(
            "site.dxf",
            "DRILL_COLLARS",
            RawImportData {
                points: PointCloud {
                    points: vec![
                        Vec3::new(e0 + 10.0, n0 + 20.0, 99.0),
                        Vec3::new(e0 + 30.0, n0 + 40.0, 98.5),
                    ],
                    layers: vec!["DRILL_COLLARS".to_string(); 2],
                },
                ..Default::default()
            },
            vec![],
            None,
            None,
        )
        .unwrap();

    state.sync_havvr_2d_layers();
    state.export_havvr.export_2d.title = "Batas Pit A 2D".to_string();
    for ov in &mut state.export_havvr.export_2d.layers {
        if ov.boundary_layer_id == l1_id {
            ov.enabled = true;
            ov.custom_name = "Batas LOM".to_string();
            ov.dash = OverlayDashStyle::Dashed;
        } else if ov.boundary_layer_id == l2_id || ov.boundary_layer_id == l3_id {
            ov.enabled = true;
        }
    }

    // 1. Export 2D without GPS
    state.export_havvr.export_2d.include_gps = false;
    let out_2d = tmp.join("2D_havvr_261222_00.zip");
    state.dispatch_export_havvr_2d_zip(out_2d.clone()).unwrap();
    poll_until_idle(&mut state, 15);
    assert!(
        state.last_error.is_none(),
        "2D error: {:?}",
        state.last_error
    );
    assert!(out_2d.exists());

    {
        let file = File::open(&out_2d).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        assert_eq!(archive.len(), 1);
        let mut entry = archive.by_name("reference_model.json").unwrap();
        let mut buf = String::new();
        entry.read_to_string(&mut buf).unwrap();
        let val: serde_json::Value = serde_json::from_str(&buf).unwrap();
        assert_eq!(val["schema"], "havvr-2d/1");
        assert_eq!(val["title"], "Batas Pit A 2D");
        assert_eq!(val["slug"], "batas_pit_a_2d");
        let updated = val["updated_at_utc"].as_str().unwrap();
        assert!(updated.ends_with('Z') && updated.len() == 20);
        assert!(val.get("geo_ref").is_none());
        let layers = val["layers"].as_array().unwrap();
        assert_eq!(
            layers.len(),
            2,
            "points-only layer must be excluded from 2D export"
        );
        assert_eq!(layers[0]["id"], "batas_lom");
        assert_eq!(layers[0]["name"], "Batas LOM");
        assert_eq!(layers[0]["dash"], "dashed");
        assert!(layers[0].get("points").is_none());
        assert_eq!(layers[1]["id"], "haul_road");
        assert_eq!(layers[1]["name"], "HAUL_ROAD");
        assert!(layers[1].get("points").is_none());
    }

    // 2. Export 3D TIN surfaces with generic title -> unique slug from filename,
    //    stable name-based IDs, auto-darkened light color (#EBEBEB), dash & group attributes
    let s1_id = state
        .add_surface_tin(
            "SU1 Roof".to_string(),
            make_flat_tin(e0, n0, 80.0, 95.0),
            None,
        )
        .unwrap();
    let s2_id = state
        .add_surface_tin(
            "PL Roof".to_string(),
            make_flat_tin(e0, n0, 80.0, 82.5),
            None,
        )
        .unwrap();
    if let Some(s) = state.surfaces.iter_mut().find(|s| s.id == s1_id) {
        s.group_name = Some("Seam SU1".to_string());
    }

    state.sync_havvr_3d_surfaces();
    state.export_havvr.export_3d.title = "Export 3D".to_string();
    state.export_havvr.export_3d.include_gps = true;
    state.export_havvr.export_3d.selected_gps_preset = Some("Site50S".to_string());
    for sel in &mut state.export_havvr.export_3d.surfaces {
        if sel.surface_layer_id == s1_id {
            sel.enabled = true;
            sel.custom_name = "SU1 Roof".to_string();
            sel.color_hex = "#EBEBEB".to_string();
            sel.dash = OverlayDashStyle::Dashed;
        } else if sel.surface_layer_id == s2_id {
            sel.enabled = true;
            sel.color_hex = "#1D4ED8".to_string();
        }
    }

    let out_3d_req = tmp.join("3D_havvr_261222_00.zip");
    let out_3d_gps = tmp.join("3D_havvr_261222_00_gps.zip");
    state
        .dispatch_export_havvr_3d_zip(out_3d_req.clone())
        .unwrap();
    poll_until_idle(&mut state, 15);
    assert!(
        state.last_error.is_none(),
        "3D error: {:?}",
        state.last_error
    );
    assert!(
        out_3d_gps.exists(),
        "expected _gps.zip suffix to be applied"
    );

    {
        let file = File::open(&out_3d_gps).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        assert_eq!(archive.len(), 1);
        let mut entry = archive.by_name("reference_model.json").unwrap();
        let mut buf = String::new();
        entry.read_to_string(&mut buf).unwrap();
        let val: serde_json::Value = serde_json::from_str(&buf).unwrap();
        assert_eq!(val["schema"], "havvr-3d/1");
        assert_eq!(val["slug"], "3d_havvr_261222_00");
        assert!(val["updated_at_utc"].as_str().unwrap().ends_with('Z'));
        assert_eq!(val["encoding"], "tin-u16-zlib-v1");
        assert_eq!(val["geo_ref"]["utm_zone"], 50);
        assert_eq!(val["geo_ref"]["dx_m"], 12.5);
        assert_eq!(val["geo_ref"]["dy_m"], -4.25);

        let surfaces = val["surfaces"].as_array().unwrap();
        assert_eq!(surfaces.len(), 2);
        assert_eq!(surfaces[0]["id"], "su1_roof");
        assert_eq!(surfaces[0]["name"], "SU1 Roof");
        assert_ne!(
            surfaces[0]["color"], "#EBEBEB",
            "very light color must be auto-darkened for white Section 2D background"
        );
        assert_eq!(surfaces[0]["dash"], "dashed");
        assert_eq!(surfaces[0]["group"], "Seam SU1");
        assert_eq!(surfaces[1]["id"], "pl_roof");
        assert_eq!(surfaces[1]["color"], "#1D4ED8");
        assert_eq!(surfaces[1]["dash"], "solid");

        let tin0: havex_io::TinU16ZlibSurface =
            serde_json::from_value(surfaces[0]["tin"].clone()).unwrap();
        let (verts, tris) = havex_io::decode_tin_u16_zlib(&tin0).unwrap();
        assert_eq!(verts.len(), 4);
        assert_eq!(tris.len(), 2);
        assert!((verts[0][0] - e0).abs() < 0.1);
        assert!((verts[0][1] - n0).abs() < 0.1);
        assert!((verts[0][2] - 95.0).abs() < 0.05);
    }

    // 3. Slug sanitization safety check
    assert_eq!(
        havex_io::sanitize_havvr_slug("..//Coal: Pit A\\3D "),
        "coal_pit_a_3d"
    );

    // 3. Verify filename template: {2D|3D}_havvr_YYMMDD_00 -> 01 -> 02 on same day
    let name_dir = tmp.join("naming_test");
    std::fs::create_dir_all(&name_dir).unwrap();
    let d = "261222";
    assert_eq!(
        havex_io::suggest_havvr_package_zip_filename_for_date("3D", d, Some(&name_dir), false, 0),
        "3D_havvr_261222_00.zip"
    );
    std::fs::write(name_dir.join("3D_havvr_261222_00.zip"), b"x").unwrap();
    assert_eq!(
        havex_io::suggest_havvr_package_zip_filename_for_date("3D", d, Some(&name_dir), false, 0),
        "3D_havvr_261222_01.zip"
    );
    std::fs::write(name_dir.join("3D_havvr_261222_01_gps.zip"), b"x").unwrap();
    assert_eq!(
        havex_io::suggest_havvr_package_zip_filename_for_date("3D", d, Some(&name_dir), true, 0),
        "3D_havvr_261222_02_gps.zip"
    );
    assert_eq!(
        havex_io::suggest_havvr_package_zip_filename_for_date("2D", d, Some(&name_dir), false, 0),
        "2D_havvr_261222_00.zip"
    );
    assert_eq!(
        havex_io::suggest_havvr_package_zip_filename_for_date(
            "3D",
            "261223",
            Some(&name_dir),
            false,
            0
        ),
        "3D_havvr_261223_00.zip"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
