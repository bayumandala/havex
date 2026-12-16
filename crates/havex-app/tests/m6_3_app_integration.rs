#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Deterministic integration tests for Milestone 6.3 (`havex-app`):
//! 1. Diagnostic Report filtering (severity/category/search) & Zoom-to-Issue on `Camera64` UTM `f64`.
//! 2. Batch Cross-Section background worker & station selection -> 2D preview sync.
//! 3. Save/Load `.havex/` round-trip, full DXF/CSV exports via background worker, and cancel token.

use havex_app::state::{
    AppState, DiagnosticEntryKind, SectionSeamSelection, SrSeamRowState, ISSUE_MARKER_OVERLAY_ID,
};
use havex_app::worker::{JobOutcome, JobProgress};
use havex_geom::{
    BoundaryFeature, BoundaryPolygon, RawTriangleMesh, SectionPolyline, TinMesh, Vec2, Vec3,
};
use havex_io::{
    ContourDxfMode, DiagnosticReport, QuarantinedPoint, SectionDxfMode, Severity,
    UnsupportedEntityCount,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const UTM_E: f64 = 512_000.0;
const UTM_N: f64 = 9_845_000.0;

fn make_flat_tin(e0: f64, n0: f64, width: f64, height: f64, z: f64) -> TinMesh {
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(e0, n0, z),
            Vec3::new(e0 + width, n0, z),
            Vec3::new(e0 + width, n0 + height, z),
            Vec3::new(e0, n0 + height, z),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec!["TEST".to_string(); 2],
    };
    TinMesh::from_raw_mesh(&raw, 0.001, 1e-10).unwrap()
}

fn make_rect_boundary(e0: f64, n0: f64, width: f64, height: f64) -> BoundaryFeature {
    let exterior = vec![
        Vec2::new(e0, n0),
        Vec2::new(e0 + width, n0),
        Vec2::new(e0 + width, n0 + height),
        Vec2::new(e0, n0 + height),
    ];
    let polygon = BoundaryPolygon {
        exterior,
        holes: Vec::new(),
    };
    let aabb = polygon.aabb().unwrap();
    let area_2d = polygon.area_2d();
    BoundaryFeature {
        id: 1,
        label: "PIT_BLK_01".to_string(),
        source_layer: "PIT_BOUNDARY".to_string(),
        polygon,
        aabb,
        area_2d,
        exterior_z: Vec::new(),
        holes_z: Vec::new(),
    }
}

fn poll_until_idle(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while state.worker.is_busy() {
        let _ = state.poll_worker(16.0 / 9.0);
        assert!(
            Instant::now() < deadline,
            "background worker timed out waiting to finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = state.poll_worker(16.0 / 9.0);
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("havex_m6_3_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn diagnostics_filtering_and_zoom_to_issue_utm_f64() {
    let mut state = AppState::new();
    let topo = make_flat_tin(UTM_E, UTM_N, 200.0, 200.0, 100.0);
    state
        .add_surface_tin("Topo_Pit", topo, None)
        .expect("add surface");

    let mut report = DiagnosticReport::new("DXF");
    let issue_pt = Vec3::new(UTM_E + 123.456, UTM_N + 78.901, 95.321);
    report.push_issue(
        Severity::HardWarning,
        "BREAKLINE_Z_MISMATCH",
        "Crossing breaklines Z delta = 1.45 m",
        Some(issue_pt),
        Some("CREST_LINE".to_string()),
    );
    report.push_issue(
        Severity::Warning,
        "Z_CONFLICT",
        "Snapped duplicate XY had Z conflict 0.12 m",
        Some(Vec3::new(UTM_E + 10.0, UTM_N + 20.0, 99.5)),
        Some("SURVEY_PTS".to_string()),
    );
    report.push_issue(
        Severity::Info,
        "SUMMARY_OK",
        "Sanitization complete",
        None,
        None,
    );
    report.quarantined_points.push(QuarantinedPoint {
        point: Some(Vec3::new(UTM_E + 50.0, UTM_N + 60.0, -1500.0)),
        layer: "BAD_Z".to_string(),
        reason: "Z below min_z (-999.0 m)".to_string(),
    });
    report.unsupported_entities.push(UnsupportedEntityCount {
        entity_type: "HATCH".to_string(),
        layer: "ANNO_LAYER".to_string(),
        count: 7,
    });
    state.last_import_report = Some(report.clone());

    // Default: all 5 categories visible
    let all = state.diagnostics.collect_filtered_entries(&report);
    assert_eq!(all.len(), 5);

    // Filter to HardWarning only
    state.diagnostics.show_warnings = false;
    state.diagnostics.show_info = false;
    state.diagnostics.show_quarantined = false;
    state.diagnostics.show_unsupported = false;
    let only_hard = state.diagnostics.collect_filtered_entries(&report);
    assert_eq!(only_hard.len(), 1);
    assert_eq!(only_hard[0].kind, DiagnosticEntryKind::HardWarning);
    assert_eq!(only_hard[0].location, Some(issue_pt));

    // Re-enable all and search by layer substring (case-insensitive)
    state.diagnostics.show_warnings = true;
    state.diagnostics.show_info = true;
    state.diagnostics.show_quarantined = true;
    state.diagnostics.show_unsupported = true;
    state.diagnostics.search_query = "anno_layer".to_string();
    let search_hit = state.diagnostics.collect_filtered_entries(&report);
    assert_eq!(search_hit.len(), 1);
    assert_eq!(search_hit[0].kind, DiagnosticEntryKind::UnsupportedEntity);

    // Zoom-to-issue must move Camera64 world target to exact UTM f64 coordinates
    state
        .focus_camera_on_point(issue_pt, 25.0)
        .expect("focus camera on issue");
    let cam_target = state.camera.target_world();
    assert!((cam_target.x - issue_pt.x).abs() < 1e-9);
    assert!((cam_target.y - issue_pt.y).abs() < 1e-9);
    assert!((cam_target.z - issue_pt.z).abs() < 1e-9);
    assert_eq!(state.diagnostics.focused_point, Some(issue_pt));
    assert_eq!(
        state
            .line_manager
            .remove_layer_overlays(ISSUE_MARKER_OVERLAY_ID),
        1
    );

    // Clearing marker resets focused_point cleanly
    state.clear_focused_issue_marker();
    assert!(state.diagnostics.focused_point.is_none());
    assert_eq!(
        state
            .line_manager
            .remove_layer_overlays(ISSUE_MARKER_OVERLAY_ID),
        0
    );
}

#[test]
fn batch_cross_section_worker_and_station_preview_sync() {
    let mut state = AppState::new();
    let topo_id = state
        .add_surface_tin(
            "Topo",
            make_flat_tin(UTM_E, UTM_N, 200.0, 200.0, 120.0),
            None,
        )
        .unwrap();
    let base_id = state
        .add_surface_tin(
            "PitBase",
            make_flat_tin(UTM_E, UTM_N, 200.0, 200.0, 80.0),
            None,
        )
        .unwrap();
    let roof_id = state
        .add_surface_tin(
            "SeamA_Roof",
            make_flat_tin(UTM_E, UTM_N, 200.0, 200.0, 100.0),
            None,
        )
        .unwrap();
    let floor_id = state
        .add_surface_tin(
            "SeamA_Floor",
            make_flat_tin(UTM_E, UTM_N, 200.0, 200.0, 95.0),
            None,
        )
        .unwrap();

    state.section.topo_layer_id = Some(topo_id);
    state.section.pit_base_layer_id = Some(base_id);
    state.section.seams.push(SectionSeamSelection {
        name: "Seam A".to_string(),
        roof_layer_id: Some(roof_id),
        floor_layer_id: Some(floor_id),
        color: [0.2, 0.2, 0.2, 0.85],
    });

    // Capture baseline from an active section line along Easting
    let baseline = SectionPolyline::from_line(
        Vec2::new(UTM_E + 20.0, UTM_N + 100.0),
        Vec2::new(UTM_E + 170.0, UTM_N + 100.0),
    )
    .unwrap();
    state.set_section_polyline(baseline);
    state
        .capture_batch_baseline_from_section()
        .expect("capture baseline");
    assert_eq!(state.batch_section.baseline_vertices.len(), 2);

    state.batch_section.interval_m = 50.0;
    state.batch_section.left_width_m = 40.0;
    state.batch_section.right_width_m = 40.0;
    state.batch_section.include_end_station = true;

    state
        .dispatch_batch_section()
        .expect("dispatch batch section");
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none(), "error: {:?}", state.last_error);

    let batch = state
        .batch_section
        .results
        .as_ref()
        .expect("batch results present");
    // 150 m baseline at 50 m interval -> stations at 0, 50, 100, 150 m (4 stations)
    assert_eq!(batch.items.len(), 4);
    assert_eq!(state.batch_section.selected_index, Some(0));

    // Select station #2 (Ch 100 m) and verify Cross-Section 2D preview updates
    state
        .select_batch_station(2)
        .expect("select station index 2");
    assert_eq!(state.batch_section.selected_index, Some(2));
    assert!(state.section.needs_fit_view);

    let disp = state
        .section
        .display
        .as_ref()
        .expect("2D preview populated");
    assert!((disp.result.line.total_length() - 80.0).abs() < 1e-6);
    assert_eq!(disp.result.seams.len(), 1);
    assert!((disp.result.seams[0].max_thickness_m - 5.0).abs() < 1e-6);
}

#[test]
fn save_load_havex_project_and_exports_via_worker_with_cancel() {
    let tmp = unique_temp_dir("roundtrip_export");
    let project_dir = tmp.join("pit_north.havex");

    let mut state = AppState::new();
    let topo_id = state
        .add_surface_tin(
            "Topo",
            make_flat_tin(UTM_E, UTM_N, 100.0, 100.0, 110.0),
            None,
        )
        .unwrap();
    let base_id = state
        .add_surface_tin(
            "PitBase",
            make_flat_tin(UTM_E, UTM_N, 100.0, 100.0, 90.0),
            None,
        )
        .unwrap();
    let roof_id = state
        .add_surface_tin(
            "Seam1_Roof",
            make_flat_tin(UTM_E, UTM_N, 100.0, 100.0, 100.0),
            None,
        )
        .unwrap();
    let floor_id = state
        .add_surface_tin(
            "Seam1_Floor",
            make_flat_tin(UTM_E, UTM_N, 100.0, 100.0, 96.0),
            None,
        )
        .unwrap();
    let bnd_id = state
        .add_boundary_features(
            "PitBoundary",
            vec![make_rect_boundary(UTM_E + 10.0, UTM_N + 10.0, 80.0, 80.0)],
            None,
        )
        .unwrap();

    // Configure Volume, Multi-Seam SR, Overdig, Section, Batch, and Diagnostics
    state.volume.cut_fill_top_id = Some(topo_id.clone());
    state.volume.cut_fill_bottom_id = Some(base_id.clone());
    state.volume.cut_fill_boundaries.enabled = true;
    state
        .volume
        .cut_fill_boundaries
        .entries
        .push(havex_app::state::VolumeBoundaryEntry {
            boundary_layer_id: bnd_id.clone(),
            feature_id: 1,
            name: "Pit Block 1".to_string(),
        });
    state.compute_cut_fill_sync().unwrap();

    state.volume.sr_topo_id = Some(topo_id.clone());
    state.volume.sr_pit_base_id = Some(base_id.clone());
    state.volume.sr_boundaries.enabled = true;
    state
        .volume
        .sr_boundaries
        .entries
        .push(havex_app::state::VolumeBoundaryEntry {
            boundary_layer_id: bnd_id.clone(),
            feature_id: 1,
            name: "Pit Block 1".to_string(),
        });
    state.volume.sr_seams.push(SrSeamRowState {
        name: "Seam 1".to_string(),
        roof_layer_id: Some(roof_id.clone()),
        floor_layer_id: Some(floor_id.clone()),
        sg: 1.30,
        recovery: 0.95,
        cot_m: 0.30,
    });
    state.compute_multi_seam_sr_sync().unwrap();

    state.volume.overdig_actual_id = Some(topo_id.clone());
    state.volume.overdig_design_id = Some(base_id.clone());
    state.volume.overdig_tolerance_m = 0.20;
    state.compute_overdig_sync().unwrap();

    state.section.topo_layer_id = Some(topo_id.clone());
    state.section.pit_base_layer_id = Some(base_id.clone());
    state.set_section_polyline(
        SectionPolyline::from_line(
            Vec2::new(UTM_E + 10.0, UTM_N + 50.0),
            Vec2::new(UTM_E + 90.0, UTM_N + 50.0),
        )
        .unwrap(),
    );
    state.slice_active_section_sync().unwrap();

    state.capture_batch_baseline_from_section().unwrap();
    state.batch_section.interval_m = 40.0;
    state.batch_section.left_width_m = 30.0;
    state.batch_section.right_width_m = 30.0;
    state.dispatch_batch_section().unwrap();
    poll_until_idle(&mut state);

    let mut diag = DiagnosticReport::new("DXF");
    diag.push_issue(
        Severity::Warning,
        "TEST_WARN",
        "Sample persisted warning",
        Some(Vec3::new(UTM_E + 50.0, UTM_N + 50.0, 100.0)),
        Some("TOPO".to_string()),
    );
    state.last_import_report = Some(diag.clone());

    // 1. Save .havex/ project via background worker
    state.dispatch_save_project(project_dir.clone());
    poll_until_idle(&mut state);
    assert!(
        state.last_error.is_none(),
        "save error: {:?}",
        state.last_error
    );
    assert!(project_dir.join("project.json").exists());
    assert!(project_dir
        .join("diagnostics/last_import_report.json")
        .exists());

    // 2. Load .havex/ project into a clean AppState via background worker
    let mut loaded = AppState::new();
    loaded.dispatch_load_project(project_dir.clone());
    poll_until_idle(&mut loaded);
    assert!(
        loaded.last_error.is_none(),
        "load error: {:?}",
        loaded.last_error
    );
    assert_eq!(loaded.surfaces.len(), 4);
    assert_eq!(loaded.boundaries.len(), 1);
    assert_eq!(loaded.project_origin, state.project_origin);
    assert_eq!(loaded.volume.sr_seams.len(), 1);
    assert!((loaded.volume.overdig_tolerance_m - 0.20).abs() < 1e-12);
    assert!(loaded.section.active_line.is_some());
    assert_eq!(loaded.last_import_report, Some(diag));

    // 3. Export DXF & CSV files via background worker
    let tin_dxf = tmp.join("topo_tin.dxf");
    state
        .dispatch_export_tin_dxf(&topo_id, tin_dxf.clone(), true)
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(std::fs::metadata(&tin_dxf).unwrap().len() > 50);

    let contour_dxf = tmp.join("topo_contours.dxf");
    state
        .dispatch_export_contours_dxf(&topo_id, contour_dxf.clone(), ContourDxfMode::LwPolyline)
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(contour_dxf.exists());

    let sec_dxf = tmp.join("section_2d.dxf");
    state
        .dispatch_export_single_section_dxf(sec_dxf.clone(), SectionDxfMode::default())
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(std::fs::metadata(&sec_dxf).unwrap().len() > 50);

    let batch_dxf = tmp.join("batch_3d.dxf");
    state
        .dispatch_export_batch_sections_dxf(batch_dxf.clone(), SectionDxfMode::Utm3D)
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(std::fs::metadata(&batch_dxf).unwrap().len() > 50);

    let batch_csv = tmp.join("batch.csv");
    state
        .dispatch_export_batch_sections_csv(batch_csv.clone())
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(std::fs::read_to_string(&batch_csv)
        .unwrap()
        .contains("SEC_001"));

    let cf_csv = tmp.join("cut_fill.csv");
    state.dispatch_export_cut_fill_csv(cf_csv.clone()).unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(std::fs::read_to_string(&cf_csv)
        .unwrap()
        .contains("cut_volume_bcm"));

    let sr_csv = tmp.join("sr.csv");
    state
        .dispatch_export_multi_seam_sr_csv(sr_csv.clone())
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(std::fs::read_to_string(&sr_csv)
        .unwrap()
        .contains("stripping_ratio"));

    let od_csv = tmp.join("overdig.csv");
    state.dispatch_export_overdig_csv(od_csv.clone()).unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(std::fs::read_to_string(&od_csv)
        .unwrap()
        .contains("overdig_volume_bcm"));

    // 4. Verify cooperative cancel token on a long-running background task
    let status = state.worker.submit_custom(
        "Cancellable Export",
        move |job_id: u64, cancel: Arc<AtomicBool>, progress_tx: mpsc::Sender<JobProgress>| {
            for step in 0..200 {
                if cancel.load(Ordering::Relaxed) {
                    return JobOutcome::Cancelled {
                        job_id,
                        stage: "Exporting".to_string(),
                    };
                }
                let _ = progress_tx.send(JobProgress {
                    job_id,
                    fraction: step as f32 / 200.0,
                    stage: "Exporting".to_string(),
                    message: "Working...".to_string(),
                });
                std::thread::sleep(Duration::from_millis(5));
            }
            JobOutcome::Failed {
                job_id,
                error: "expected cancellation".to_string(),
            }
        },
    );
    state.active_job = Some(status);
    std::thread::sleep(Duration::from_millis(20));
    state.cancel_active_job();
    poll_until_idle(&mut state);
    assert!(state.status_message.contains("cancelled"));

    let _ = std::fs::remove_dir_all(&tmp);
}
