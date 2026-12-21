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
            custom_polygon: None,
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
            custom_polygon: None,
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
    assert!(project_dir.join(".havex/project.json").exists());
    assert!(project_dir
        .join(".havex/diagnostics/last_import_report.json")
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

#[test]
fn project_settings_roundtrip_and_mining_defaults() {
    use havex_domain::{
        CrsInfo, CsvDelimiter, DefaultContourDxfMode, DefaultSectionDxfMode, ProjectSettings,
        SlopeFormat, UnitSettings,
    };

    let tmp = unique_temp_dir("project_settings");
    let proj_dir = tmp.join("settings_pit.havex");

    let mut state = AppState::new();
    let mut settings = ProjectSettings::default();
    settings.info.site_name = "Pit Utara".to_string();
    settings.info.description = "Imperial QA test".to_string();
    settings.info.lock_project_origin = true;
    settings.units = UnitSettings::imperial_us();
    settings.units.slope = SlopeFormat::Percent;
    settings.mining_defaults.coal_sg = 1.35;
    settings.mining_defaults.coal_recovery = 0.92;
    settings.mining_defaults.coal_cot_m = 0.45;
    settings.mining_defaults.overdig_tolerance_m = 0.25;
    settings.export.csv_delimiter = CsvDelimiter::Semicolon;
    settings.export.csv_decimals = 2;
    settings.export.dxf_contour_mode = DefaultContourDxfMode::Polyline3D;
    settings.export.dxf_section_mode = DefaultSectionDxfMode::Utm3D;
    settings.export.dxf_decimals = 7;

    let crs = CrsInfo {
        epsg: Some(32750),
        name: "WGS 84 / UTM zone 50S".to_string(),
    };
    let origin = [500_000.0, 9_800_000.0, 100.0];

    state
        .apply_project_settings(
            "Settings Pit".to_string(),
            crs.clone(),
            Some(origin),
            settings.clone(),
            true,
        )
        .unwrap();

    // New seam row picks up mining_defaults
    state.add_sr_seam_row();
    assert_eq!(state.volume.sr_seams.len(), 1);
    assert!((state.volume.sr_seams[0].sg - 1.35).abs() < 1e-12);
    assert!((state.volume.sr_seams[0].recovery - 0.92).abs() < 1e-12);
    assert!((state.volume.sr_seams[0].cot_m - 0.45).abs() < 1e-12);
    assert!((state.volume.overdig_tolerance_m - 0.25).abs() < 1e-12);

    // Save & reload .havex project
    state.dispatch_save_project(proj_dir.clone());
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());

    let mut reloaded = AppState::new();
    reloaded.dispatch_load_project(proj_dir.clone());
    poll_until_idle(&mut reloaded);
    assert!(reloaded.last_error.is_none());

    assert_eq!(reloaded.project_crs, crs);
    assert_eq!(reloaded.project_origin, Some(origin));
    assert_eq!(reloaded.project_settings, settings.sanitized());
    assert!((reloaded.volume.overdig_tolerance_m - 0.25).abs() < 1e-12);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn project_storage_ui_t8_t9_readonly_export_routing_conflict_and_init() {
    use havex_app::state::AppError;
    use havex_app::worker::ExternalTargetRef;
    use havex_domain::{AssetOrigin, ExternalLinkStatus, ProjectMode};
    use havex_io::{AdoptTargetFolder, ExportCategory, IoError, ProjectOpenKind};

    let tmp = unique_temp_dir("ps_v2_ui");
    let plain_dir = tmp.join("plain_folder");
    let mns_dir = tmp.join("minescape_sidecar");
    let ext_dir = tmp.join("external_files");
    std::fs::create_dir_all(&plain_dir).unwrap();
    std::fs::create_dir_all(&mns_dir).unwrap();
    std::fs::create_dir_all(&ext_dir).unwrap();

    // --- T9: UninitializedFolder -> Cancel keeps Standalone & creates zero .havex/ ---
    let mut state = AppState::new();
    assert_eq!(state.resolve_export_directory(ExportCategory::CadDxf), None);
    let kind = state.open_project_folder(plain_dir.clone());
    assert_eq!(kind, ProjectOpenKind::UninitializedFolder);
    assert!(state.init_project_modal.is_some());
    assert!(!state.is_project_mode());

    state.cancel_initialize_project_folder();
    assert!(state.init_project_modal.is_none());
    assert!(!state.is_project_mode());
    assert!(!plain_dir.join(".havex").exists());

    // --- T3/T9: MinescapeSidecarNew opens non-destructively without creating .havex/ ---
    std::fs::write(
        mns_dir.join(".mnsproject"),
        "MNS_DESCRIPTION = \"Pit 8 Test\"\nMNS_ORIGINX = 422857\nMNS_ORIGINY = 9693835\nMNS_ORIGINZ = 0\nMNS_DGNUNIT = \"Metres\"\n",
    )
    .unwrap();
    let mns_kind = state.open_project_folder(mns_dir.clone());
    assert_eq!(mns_kind, ProjectOpenKind::MinescapeSidecarNew);
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert_eq!(state.project_mode, ProjectMode::MinescapeSidecar);
    assert_eq!(state.project_origin, Some([422_857.0, 9_693_835.0, 0.0]));
    assert!(!mns_dir.join(".havex").exists());

    // --- T8: Export routing creates exports/ and reports/ on-demand in Project Mode ---
    let dxf_dir = state
        .resolve_export_directory(ExportCategory::CadDxf)
        .expect("exports dir in project mode");
    let rpt_dir = state
        .resolve_export_directory(ExportCategory::ReportCsvOrExcel)
        .expect("reports dir in project mode");
    assert_eq!(dxf_dir, mns_dir.join("exports"));
    assert_eq!(rpt_dir, mns_dir.join("reports"));
    assert!(dxf_dir.is_dir());
    assert!(rpt_dir.is_dir());

    // --- T8: External asset is Read-Only by default; save blocked until Unlock or Import ---
    let ext_file = ext_dir.join("pit_external.dgn");
    std::fs::write(&ext_file, b"original-dgn-bytes").unwrap();
    let surf_id = state
        .add_surface_tin(
            "ExtTopo",
            make_flat_tin(UTM_E, UTM_N, 50.0, 50.0, 100.0),
            Some(ext_file.clone()),
        )
        .unwrap();
    assert!(state.surfaces[0].is_external());
    assert!(!state.surfaces[0].is_writable());
    assert_eq!(state.external_links.len(), 1);
    assert!(matches!(
        state.external_links[0].origin,
        AssetOrigin::External {
            writable_unlocked: false,
            ..
        }
    ));

    // Attempt save while Read-Only -> must fail with ReadOnlyExternalAsset and open modal
    let blocked = state.dispatch_save_design_bytes(
        Some(surf_id.clone()),
        ext_file.clone(),
        b"attempt-overwrite".to_vec(),
    );
    assert!(matches!(
        blocked,
        Err(AppError::Io(IoError::ReadOnlyExternalAsset { .. }))
    ));
    assert!(state.readonly_save_modal.is_some());
    assert_eq!(std::fs::read(&ext_file).unwrap(), b"original-dgn-bytes");

    // Unlock via explicit confirmation -> now writable
    state.resolve_readonly_save_unlock().unwrap();
    assert!(state.unlock_external_modal.is_some());
    assert!(state.confirm_unlock_external_asset());
    assert!(state.surfaces[0].is_writable());

    // External modification triggers ExternalModificationConflict modal (3 choices)
    std::fs::write(&ext_file, b"modified-by-minescape").unwrap();
    state
        .dispatch_save_design_bytes(
            Some(surf_id.clone()),
            ext_file.clone(),
            b"havex-new-design".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_some());
    assert_eq!(std::fs::read(&ext_file).unwrap(), b"modified-by-minescape");

    // Resolve conflict via Overwrite (Create Backup First)
    state.resolve_dgn_conflict_overwrite_with_backup().unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert_eq!(std::fs::read(&ext_file).unwrap(), b"havex-new-design");
    let backup_dir = mns_dir.join(".havex").join("backups");
    assert!(backup_dir.is_dir());
    let backup_count = std::fs::read_dir(&backup_dir).unwrap().count();
    assert_eq!(backup_count, 1);

    // Trigger conflict again -> resolve via Save As Copy to designs/
    std::fs::write(&ext_file, b"modified-again-outside").unwrap();
    state
        .dispatch_save_design_bytes(
            Some(surf_id.clone()),
            ext_file.clone(),
            b"havex-copy-payload".to_vec(),
        )
        .unwrap();
    poll_until_idle(&mut state);
    assert!(state.dgn_conflict_modal.is_some());
    state.resolve_dgn_conflict_save_copy_to_designs().unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert!(!state.surfaces[0].is_external());
    assert!(matches!(
        state.surfaces[0].source_origin,
        Some(AssetOrigin::Internal { .. })
    ));

    // Adopt another external file into project -> converts to Internal & keeps external_links External-only
    let ext_file2 = ext_dir.join("survey_raw.dxf");
    std::fs::write(&ext_file2, b"0\nEOF\n").unwrap();
    let surf2_id = state
        .add_surface_tin(
            "ExtSurvey",
            make_flat_tin(UTM_E, UTM_N, 40.0, 40.0, 95.0),
            Some(ext_file2.clone()),
        )
        .unwrap();
    state
        .open_adopt_asset_modal(ExternalTargetRef::Surface(surf2_id.clone()))
        .unwrap();
    if let Some(modal) = state.adopt_asset_modal.as_mut() {
        modal.target_folder = AdoptTargetFolder::Imports;
        modal.subfolder = "2026-12".to_string();
    }
    state.confirm_adopt_external_asset().unwrap();
    poll_until_idle(&mut state);
    assert!(state.last_error.is_none());
    assert_eq!(
        state.surfaces[1].source_origin,
        Some(AssetOrigin::Internal {
            rel_path: "imports/2026-12/survey_raw.dxf".to_string()
        })
    );
    assert!(mns_dir.join("imports/2026-12/survey_raw.dxf").is_file());

    // Review 1 invariant: project.external_links contains ONLY AssetOrigin::External
    let bundle = state.build_project_bundle(None);
    assert!(bundle
        .project
        .external_links
        .iter()
        .all(|l| matches!(l.origin, AssetOrigin::External { .. })));

    // Missing link & Relink test
    let relink_src = ext_dir.join("moved_topo.dgn");
    std::fs::write(&relink_src, b"relinked").unwrap();
    let link_id = state.external_links[0].id.clone();
    state
        .relink_external_asset(ExternalTargetRef::ExternalLink(link_id.clone()), relink_src)
        .unwrap();
    assert_eq!(
        state.external_link_status(&link_id),
        ExternalLinkStatus::Available
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
