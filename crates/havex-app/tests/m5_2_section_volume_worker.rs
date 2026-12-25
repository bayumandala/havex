#![allow(clippy::unwrap_used, clippy::expect_used)]

use egui::{Pos2, Rect};
use havex_app::panels::cross_section::{nice_grid_step, SectionTransform2D};
use havex_app::state::{
    AppState, InteractionMode, SectionSeamSelection, SrSeamRowState, SECTION_LINE_OVERLAY_ID,
};
use havex_app::worker::{JobOutcome, JobProgress, JobResult, WorkerManager};
use havex_domain::format_sr;
use havex_geom::{RawTriangleMesh, TinMesh, Vec3};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn build_plane_tin(e0: f64, n0: f64, size: f64, z_fn: impl Fn(f64, f64) -> f64) -> TinMesh {
    let p00 = Vec3::new(e0, n0, z_fn(0.0, 0.0));
    let p10 = Vec3::new(e0 + size, n0, z_fn(size, 0.0));
    let p11 = Vec3::new(e0 + size, n0 + size, z_fn(size, size));
    let p01 = Vec3::new(e0, n0 + size, z_fn(0.0, size));

    let raw = RawTriangleMesh {
        vertices: vec![p00, p10, p11, p01],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec!["TEST".to_string(), "TEST".to_string()],
    };
    TinMesh::from_raw_mesh(&raw, 1e-6, 1e-10).unwrap()
}

#[test]
fn cross_section_single_line_and_polyline_utm_with_seam_thickness_and_2d_transform() {
    let mut state = AppState::new();
    let topo = build_plane_tin(UTM_E, UTM_N, 100.0, |x, _y| 120.0 + 0.1 * x);
    let roof = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 105.0);
    let floor = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 100.0);
    let pit_base = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 90.0);

    let topo_id = state.add_surface_tin("Topo", topo, None).unwrap();
    let roof_id = state.add_surface_tin("SeamA_Roof", roof, None).unwrap();
    let floor_id = state.add_surface_tin("SeamA_Floor", floor, None).unwrap();
    let base_id = state.add_surface_tin("PitBase", pit_base, None).unwrap();

    state.section.topo_layer_id = Some(topo_id);
    state.section.pit_base_layer_id = Some(base_id);
    state.section.seams.push(SectionSeamSelection {
        name: "Seam A".to_string(),
        roof_layer_id: Some(roof_id),
        floor_layer_id: Some(floor_id),
        color: [0.2, 0.2, 0.25, 0.85],
    });

    // 1. Single straight line drawn via 2 clicks in DrawSectionLine mode (sync for determinism).
    state.interaction_mode = InteractionMode::DrawSectionLine;
    state.record_section_point(Vec3::new(UTM_E + 10.0, UTM_N + 50.0, 121.0), false);
    state.record_section_point(Vec3::new(UTM_E + 90.0, UTM_N + 50.0, 129.0), false);

    assert_eq!(state.interaction_mode, InteractionMode::Navigate);
    assert!(state
        .line_manager
        .get(SECTION_LINE_OVERLAY_ID, havex_render::LineKind::Boundary)
        .is_some());

    let disp = state.section.display.as_ref().unwrap();
    assert!((disp.result.line.total_length() - 80.0).abs() < 1e-9);
    assert_eq!(disp.result.seams.len(), 1);
    let seam = &disp.result.seams[0];
    assert!((seam.mean_thickness_m - 5.0).abs() < 1e-6);
    assert!((seam.cross_sectional_area_m2 - 400.0).abs() < 1e-6);

    // 2. Multi-segment L-shaped polyline (length = 50 + 40 = 90 m).
    state.section.draft_points.clear();
    state.interaction_mode = InteractionMode::DrawSectionPolyline;
    state.record_section_point(Vec3::new(UTM_E + 20.0, UTM_N + 20.0, 122.0), false);
    state.record_section_point(Vec3::new(UTM_E + 70.0, UTM_N + 20.0, 127.0), false);
    state.record_section_point(Vec3::new(UTM_E + 70.0, UTM_N + 60.0, 127.0), false);
    state.finalize_section_draft(false).unwrap();

    let disp_poly = state.section.display.as_ref().unwrap();
    assert_eq!(disp_poly.result.line.segment_count(), 2);
    assert!((disp_poly.result.line.total_length() - 90.0).abs() < 1e-9);
    let pt_bend = disp_poly.result.line.point_at_chainage(50.0).unwrap();
    assert!((pt_bend.x - (UTM_E + 70.0)).abs() < 1e-9);
    assert!((pt_bend.y - (UTM_N + 20.0)).abs() < 1e-9);

    // 3. Verify 1:1 locked aspect ratio, explicit VE (1x, 2x, 5x, custom), transform round-trip, and grid step.
    let plot_rect = Rect::from_min_max(Pos2::new(64.0, 14.0), Pos2::new(864.0, 414.0));
    state.section.view.fit_to_result(
        &disp_poly.result,
        &disp_poly.extra_profiles,
        f64::from(plot_rect.width()),
        f64::from(plot_rect.height()),
    );
    assert!(state.section.view.lock_1_to_1);
    assert!((state.section.view.effective_ve() - 1.0).abs() < 1e-12);

    state.section.view.set_vertical_exaggeration(5.0).unwrap();
    assert!(!state.section.view.lock_1_to_1);
    assert!((state.section.view.effective_ve() - 5.0).abs() < 1e-12);
    assert!(
        (state.section.view.px_per_meter_z() - 5.0 * state.section.view.px_per_meter_x).abs()
            < 1e-12
    );

    let xf = SectionTransform2D::from_view(plot_rect, &state.section.view);
    let scr = xf.world_to_screen(42.5, 112.25);
    let (ch_back, z_back) = xf.screen_to_world(scr);
    assert!((ch_back - 42.5).abs() < 1e-3);
    assert!((z_back - 112.25).abs() < 1e-3);

    assert!((nice_grid_step(100.0, 5.0) - 20.0).abs() < 1e-9);
    assert!((nice_grid_step(90.0, 10.0) - 10.0).abs() < 1e-9);
}

#[test]
fn volume_cut_fill_multi_seam_sr_na_and_overdig_state_calculations() {
    let mut state = AppState::new();
    // 100 x 100 m = 10,000 m^2 footprint at large UTM coordinates.
    let topo = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 120.0);
    let roof = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 105.0);
    let floor = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 100.0);
    let pit_base = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 90.0);
    // Actual surface 0.50 m below design (overdig) on left half? Here uniform -0.50 m below pit_base.
    let actual_overdig = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 89.5);

    let topo_id = state.add_surface_tin("Topo", topo, None).unwrap();
    let roof_id = state.add_surface_tin("Roof", roof, None).unwrap();
    let floor_id = state.add_surface_tin("Floor", floor, None).unwrap();
    let base_id = state.add_surface_tin("PitBase", pit_base, None).unwrap();
    let actual_id = state
        .add_surface_tin("ActualSurvey", actual_overdig, None)
        .unwrap();

    // 1. Exact Cut/Fill: (120 - 90) * 10,000 = 300,000 BCM cut, 0 fill.
    state.volume.cut_fill_top_id = Some(topo_id.clone());
    state.volume.cut_fill_bottom_id = Some(base_id.clone());
    let cf = state.compute_cut_fill_sync().unwrap();
    assert!((cf.cut_volume_bcm - 300_000.0).abs() < 1e-6);
    assert!(cf.fill_volume_bcm.abs() < 1e-9);
    assert!((cf.covered_area_m2 - 10_000.0).abs() < 1e-6);
    assert!(cf.uncovered_area_m2.abs() < 1e-6);

    // 2. Multi-Seam SR with recoverable coal:
    // Total cut = 300,000 BCM; Coal = 5 * 10,000 = 50,000 BCM; SG = 1.3 -> 65,000 MT.
    // Waste = 250,000 BCM; SR = 250,000 / 65,000 BCM/ton.
    state.volume.sr_topo_id = Some(topo_id.clone());
    state.volume.sr_pit_base_id = Some(base_id.clone());
    state.volume.sr_seams.push(SrSeamRowState {
        name: "Seam A".to_string(),
        roof_layer_id: Some(roof_id.clone()),
        floor_layer_id: Some(floor_id.clone()),
        sg: 1.3,
        recovery: 1.0,
        cot_m: 0.5,
    });
    let sr_res = state.compute_multi_seam_sr_sync().unwrap();
    assert!((sr_res.total_excavation_bcm - 300_000.0).abs() < 1e-6);
    assert!((sr_res.total_coal_bcm - 50_000.0).abs() < 1e-6);
    assert!((sr_res.total_coal_ton - 65_000.0).abs() < 1e-6);
    assert!((sr_res.waste_bcm - 250_000.0).abs() < 1e-6);
    let sr_val = sr_res.stripping_ratio.unwrap();
    assert!((sr_val - (250_000.0 / 65_000.0)).abs() < 1e-9);
    assert_ne!(format_sr(sr_res.stripping_ratio), "N/A");

    // 3. Multi-Seam SR when CoT > seam thickness (T_coal == 0) -> SR = None -> "N/A" (DEC-007).
    state.volume.sr_seams[0].cot_m = 6.0;
    let sr_zero = state.compute_multi_seam_sr_sync().unwrap();
    assert!(sr_zero.total_coal_ton.abs() < 1e-12);
    assert!(sr_zero.stripping_ratio.is_none());
    assert_eq!(format_sr(sr_zero.stripping_ratio), "N/A");

    // 4. Overdig / Underdig (±0.15 m): actual = 89.5 vs design = 90.0 -> dz = -0.50 m (pure Overdig).
    state.volume.overdig_actual_id = Some(actual_id);
    state.volume.overdig_design_id = Some(base_id);
    state.volume.overdig_tolerance_m = 0.15;
    let od = state.compute_overdig_sync().unwrap();
    assert!((od.overdig_area_m2 - 10_000.0).abs() < 1e-6);
    assert!((od.overdig_volume_bcm - 5_000.0).abs() < 1e-6);
    assert!((od.overdig_excess_beyond_tol_bcm - 3_500.0).abs() < 1e-6);
    assert!(od.underdig_volume_bcm.abs() < 1e-9);
    assert!(od.on_grade_area_m2.abs() < 1e-9);
}

#[test]
fn background_worker_completes_volume_and_cancels_cleanly_without_deadlock() {
    // 1. Verify real background Cut/Fill job runs through AppState::dispatch_cut_fill + poll_worker.
    let mut state = AppState::new();
    let topo = build_plane_tin(UTM_E, UTM_N, 50.0, |_x, _y| 110.0);
    let base = build_plane_tin(UTM_E, UTM_N, 50.0, |_x, _y| 100.0);
    let top_id = state.add_surface_tin("Topo", topo, None).unwrap();
    let bot_id = state.add_surface_tin("Base", base, None).unwrap();

    state.volume.cut_fill_top_id = Some(top_id);
    state.volume.cut_fill_bottom_id = Some(bot_id);
    state.dispatch_cut_fill().unwrap();
    assert!(state.worker.is_busy());

    let deadline = Instant::now() + Duration::from_secs(5);
    while state.worker.is_busy() && Instant::now() < deadline {
        state.poll_worker(16.0 / 9.0);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!state.worker.is_busy());
    let disp = state.volume.last_cut_fill.as_ref().unwrap();
    assert!((disp.result.cut_volume_bcm - 25_000.0).abs() < 1e-6);

    // 2. Verify cooperative cancellation via AtomicBool stops job cleanly without panic/deadlock.
    let mut worker = WorkerManager::new();
    let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started_bg = Arc::clone(&started);

    let _status = worker.submit_custom("Cancellable Task", move |job_id, cancel, progress_tx| {
        started_bg.store(true, Ordering::SeqCst);
        for step in 0..10_000_u32 {
            if cancel.load(Ordering::Relaxed) {
                return JobOutcome::Cancelled {
                    job_id,
                    stage: format!("Step {step}"),
                };
            }
            if step % 10 == 0 {
                let _ = progress_tx.send(JobProgress {
                    job_id,
                    fraction: (step as f32 / 10_000.0).clamp(0.0, 1.0),
                    stage: "Running".to_string(),
                    message: format!("Iteration {step}"),
                });
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        JobOutcome::Completed {
            job_id,
            result: Box::new(JobResult::CutFillComputed {
                top_name: String::new(),
                bottom_name: String::new(),
                rows: Vec::new(),
                result: Default::default(),
                overlap_warnings: Vec::new(),
                overlap_summary: None,
                overlap_error: None,
                elapsed_ms: 0.0,
            }),
        }
    });

    // Wait briefly until background task starts, then request cancel.
    let start_wait = Instant::now() + Duration::from_secs(3);
    while !started.load(Ordering::SeqCst) && Instant::now() < start_wait {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(started.load(Ordering::SeqCst));
    assert!(worker.cancel_active().is_some());

    let cancel_deadline = Instant::now() + Duration::from_secs(3);
    let mut terminal = None;
    let mut saw_progress = false;
    while terminal.is_none() && Instant::now() < cancel_deadline {
        let (updates, outcome) = worker.poll();
        if !updates.is_empty() {
            saw_progress = true;
        }
        terminal = outcome;
        if terminal.is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    assert!(!worker.is_busy());
    assert!(saw_progress || terminal.is_some());
    assert!(
        matches!(terminal, Some(JobOutcome::Cancelled { .. })),
        "expected JobOutcome::Cancelled, got different outcome"
    );
}

#[test]
fn background_worker_e2e_multi_seam_sr_na_overdig_and_section_slice() {
    let mut state = AppState::new();
    let topo = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 120.0);
    let pit_base = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 90.0);
    // Partial seam covering only 50x50 m (quarter of pit footprint -> 7,500 m^2 seam uncovered area).
    let roof = build_plane_tin(UTM_E, UTM_N, 50.0, |_x, _y| 102.0);
    let floor = build_plane_tin(UTM_E, UTM_N, 50.0, |_x, _y| 100.0);
    let actual = build_plane_tin(UTM_E, UTM_N, 100.0, |_x, _y| 90.40);

    let topo_id = state.add_surface_tin("Topo", topo, None).unwrap();
    let base_id = state.add_surface_tin("PitBase", pit_base, None).unwrap();
    let roof_id = state.add_surface_tin("Seam1_Roof", roof, None).unwrap();
    let floor_id = state.add_surface_tin("Seam1_Floor", floor, None).unwrap();
    let actual_id = state.add_surface_tin("Actual", actual, None).unwrap();

    let wait_done = |st: &mut AppState| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while st.worker.is_busy() && Instant::now() < deadline {
            st.poll_worker(16.0 / 9.0);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!st.worker.is_busy(), "background worker timed out");
        assert!(
            st.last_error.is_none(),
            "unexpected error: {:?}",
            st.last_error
        );
    };

    // 1. Background Multi-Seam SR with CoT > thickness -> SR = None ("N/A", no "BCM/ton" suffix) + per-seam uncovered area.
    state.volume.sr_topo_id = Some(topo_id.clone());
    state.volume.sr_pit_base_id = Some(base_id.clone());
    state.volume.sr_seams.push(SrSeamRowState {
        name: "Seam 1".to_string(),
        roof_layer_id: Some(roof_id.clone()),
        floor_layer_id: Some(floor_id.clone()),
        sg: 1.3,
        recovery: 1.0,
        cot_m: 3.0,
    });
    state.dispatch_multi_seam_sr().unwrap();
    wait_done(&mut state);
    let sr_disp = state.volume.last_multi_seam.as_ref().unwrap();
    assert!(sr_disp.result.stripping_ratio.is_none());
    assert!(sr_disp.result.global_uncovered_area_m2.abs() < 1e-6);
    assert!((sr_disp.result.seams[0].seam_uncovered_area_m2 - 7_500.0).abs() < 1e-6);
    assert!(state.status_message.contains("Multi-Seam SR: N/A |"));

    // 2. Background Overdig/Underdig (±0.15 m): actual = 90.40 vs design = 90.0 -> pure Underdig.
    state.volume.overdig_actual_id = Some(actual_id);
    state.volume.overdig_design_id = Some(base_id.clone());
    state.volume.overdig_tolerance_m = 0.15;
    state.dispatch_overdig().unwrap();
    wait_done(&mut state);
    let od_disp = state.volume.last_overdig.as_ref().unwrap();
    assert!((od_disp.result.underdig_volume_bcm - 4_000.0).abs() < 1e-6);
    assert!(od_disp.result.overdig_volume_bcm.abs() < 1e-9);

    // 3. Background Cross-Section slice across partial seam (gap outside 50 m).
    state.section.topo_layer_id = Some(topo_id);
    state.section.pit_base_layer_id = Some(base_id);
    state.section.seams.push(SectionSeamSelection {
        name: "Seam 1".to_string(),
        roof_layer_id: Some(roof_id),
        floor_layer_id: Some(floor_id),
        color: [0.2, 0.2, 0.25, 0.85],
    });
    state.interaction_mode = InteractionMode::DrawSectionLine;
    state.record_section_point(Vec3::new(UTM_E + 0.0, UTM_N + 25.0, 120.0), true);
    state.record_section_point(Vec3::new(UTM_E + 100.0, UTM_N + 25.0, 120.0), true);
    wait_done(&mut state);
    let sec_disp = state.section.display.as_ref().unwrap();
    assert!((sec_disp.result.line.total_length() - 100.0).abs() < 1e-9);
    assert_eq!(sec_disp.result.seams.len(), 1);
    assert!((sec_disp.result.seams[0].covered_length_m - 50.0).abs() < 1e-6);
    assert!((sec_disp.result.seams[0].cross_sectional_area_m2 - 100.0).abs() < 1e-6);
}

#[test]
fn manual_volume_boundary_pick_per_polygon_and_overlap_warning() {
    use havex_app::state::VolumeCalcTab;
    use havex_geom::{BoundaryFeature, BoundaryPolygon, Vec2};

    let make_feat = |id: u32, label: &str, x0: f64, y0: f64, x1: f64, y1: f64| {
        let poly = BoundaryPolygon {
            exterior: vec![
                Vec2::new(x0, y0),
                Vec2::new(x1, y0),
                Vec2::new(x1, y1),
                Vec2::new(x0, y1),
            ],
            holes: Vec::new(),
        };
        let aabb = poly.aabb().unwrap();
        let area_2d = poly.area_2d();
        BoundaryFeature {
            id,
            label: label.to_string(),
            source_layer: "BLOCKS".to_string(),
            polygon: poly,
            aabb,
            area_2d,
            exterior_z: Vec::new(),
            holes_z: Vec::new(),
        }
    };

    let mut state = AppState::new();
    let topo_id = state
        .add_surface_tin(
            "Topo",
            build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 120.0),
            None,
        )
        .unwrap();
    let base_id = state
        .add_surface_tin(
            "Base",
            build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0),
            None,
        )
        .unwrap();

    // Adjacent blocks (#1: [0..40, 0..50], #2: [40..80, 0..50]) + overlapping block (#3: [30..70, 10..60]).
    let f1 = make_feat(1, "BLK_A", UTM_E, UTM_N, UTM_E + 40.0, UTM_N + 50.0);
    let f2 = make_feat(2, "BLK_B", UTM_E + 40.0, UTM_N, UTM_E + 80.0, UTM_N + 50.0);
    let f3 = make_feat(
        3,
        "BLK_OVERLAP",
        UTM_E + 30.0,
        UTM_N + 10.0,
        UTM_E + 70.0,
        UTM_N + 60.0,
    );
    state
        .add_boundary_features("Blocks", vec![f1, f2, f3], None)
        .unwrap();

    state.volume.cut_fill_top_id = Some(topo_id);
    state.volume.cut_fill_bottom_id = Some(base_id);

    // 1. Pick adjacent polygons #1 and #2 -> commit -> rename -> NO overlap warning.
    state
        .begin_pick_volume_boundary(VolumeCalcTab::CutFill)
        .unwrap();
    let hit1 = state
        .toggle_pick_volume_boundary_xy(Vec2::new(UTM_E + 10.0, UTM_N + 10.0))
        .unwrap();
    assert_eq!(hit1.map(|(_, id, sel)| (id, sel)), Some((1, true)));
    let hit2 = state
        .toggle_pick_volume_boundary_xy(Vec2::new(UTM_E + 60.0, UTM_N + 5.0))
        .unwrap();
    assert_eq!(hit2.map(|(_, id, sel)| (id, sel)), Some((2, true)));
    assert!(state.commit_pick_volume_boundary().unwrap());
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);

    let entries = &mut state.volume.cut_fill_boundaries.entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].feature_id, 1);
    assert_eq!(entries[0].name, "BLK_A");
    assert_eq!(entries[1].feature_id, 2);
    assert_eq!(entries[1].name, "BLK_B");
    entries[0].name = "Pit North".to_string();
    entries[1].name = "Pit South".to_string();

    assert!(state
        .detect_volume_boundary_overlaps(VolumeCalcTab::CutFill)
        .is_empty());

    state.compute_cut_fill_sync().unwrap();
    let disp = state.volume.last_cut_fill.as_ref().unwrap();
    assert!(disp.overlap_warnings.is_empty());
    assert_eq!(disp.rows.len(), 2);
    assert_eq!(disp.rows[0].name, "Pit North");
    assert_eq!(disp.rows[1].name, "Pit South");
    // Each 40x50x20 m block = 40,000 BCM; total = 80,000 BCM.
    assert!((disp.rows[0].result.cut_volume_bcm - 40_000.0).abs() < 1e-6);
    assert!((disp.rows[1].result.cut_volume_bcm - 40_000.0).abs() < 1e-6);
    assert!((disp.result.cut_volume_bcm - 80_000.0).abs() < 1e-6);

    // 2. Pick overlapping polygon #3 -> existing custom names preserved, overlap warning emitted, all 3 still calculated.
    state
        .begin_pick_volume_boundary(VolumeCalcTab::CutFill)
        .unwrap();
    let hit3 = state
        .toggle_pick_volume_boundary_xy(Vec2::new(UTM_E + 50.0, UTM_N + 55.0))
        .unwrap();
    assert_eq!(hit3.map(|(_, id, sel)| (id, sel)), Some((3, true)));
    assert!(state.commit_pick_volume_boundary().unwrap());
    assert_eq!(state.volume.cut_fill_boundaries.entries.len(), 3);
    assert_eq!(
        state.volume.cut_fill_boundaries.entries[0].name,
        "Pit North"
    );
    assert_eq!(
        state.volume.cut_fill_boundaries.entries[1].name,
        "Pit South"
    );

    let warnings = state.detect_volume_boundary_overlaps(VolumeCalcTab::CutFill);
    assert_eq!(warnings.len(), 2); // #3 overlaps both #1 and #2

    state.compute_cut_fill_sync().unwrap();
    let disp2 = state.volume.last_cut_fill.as_ref().unwrap();
    assert_eq!(disp2.overlap_warnings.len(), 2);
    assert_eq!(disp2.rows.len(), 3);
    assert!((disp2.rows[2].result.cut_volume_bcm - 40_000.0).abs() < 1e-6);
    assert!((disp2.result.cut_volume_bcm - 120_000.0).abs() < 1e-6);
}

#[test]
fn cut_fill_worker_computes_exact_overlap_summary_and_panel_view_formatting() {
    use havex_app::panels::volume_panel::{
        build_cut_fill_overlap_warning_view, format_boundary_row_label, show_volume_panel,
        CutFillOverlapWarningView,
    };
    use havex_app::state::{CutFillDisplayResult, VolumeBoundaryEntry, VolumeCalcTab};
    use havex_app::worker::{
        compute_cut_fill_overlap_summary, CutFillRowResult, NamedBoundaryInput,
    };
    use havex_domain::UnitSettings;
    use havex_geom::{BoundaryPolygon, TinVolumeResult, Vec2};

    let make_rect_poly = |x0: f64, y0: f64, x1: f64, y1: f64| BoundaryPolygon {
        exterior: vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ],
        holes: Vec::new(),
    };

    let wait_done = |st: &mut AppState| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while st.worker.is_busy() && Instant::now() < deadline {
            st.poll_worker(16.0 / 9.0);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!st.worker.is_busy(), "background worker timed out");
        assert!(
            st.last_error.is_none(),
            "unexpected error: {:?}",
            st.last_error
        );
    };

    let mut state = AppState::new();
    let top_tin = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 120.0);
    let bot_tin = build_plane_tin(UTM_E, UTM_N, 100.0, |_, _| 100.0);
    let top_id = state.add_surface_tin("Topo", top_tin, None).unwrap();
    let bot_id = state.add_surface_tin("Base", bot_tin, None).unwrap();

    state.volume.cut_fill_top_id = Some(top_id);
    state.volume.cut_fill_bottom_id = Some(bot_id);
    state.volume.cut_fill_boundaries.enabled = true;

    // 1. Overlapping 3-polygon case on UTM coordinates via background worker:
    //    Pit North (#10): [0..40, 0..50]   -> 2,000 m2, 40,000 BCM
    //    Pit East  (#20): [20..60, 0..50]  -> 2,000 m2, 40,000 BCM
    //    Pit Mid   (#30): [20..40, 10..60] -> 1,000 m2, 20,000 BCM
    //    Union area = 3,200 m2 -> exact excess area (Sum - Union) = 1,800 m2, diff cut = 36,000 BCM.
    state.volume.cut_fill_boundaries.entries = vec![
        VolumeBoundaryEntry {
            boundary_layer_id: "test".to_string(),
            feature_id: 10,
            name: "Pit North".to_string(),
            custom_polygon: Some(make_rect_poly(UTM_E, UTM_N, UTM_E + 40.0, UTM_N + 50.0)),
        },
        VolumeBoundaryEntry {
            boundary_layer_id: "test".to_string(),
            feature_id: 20,
            name: "Pit East".to_string(),
            custom_polygon: Some(make_rect_poly(
                UTM_E + 20.0,
                UTM_N,
                UTM_E + 60.0,
                UTM_N + 50.0,
            )),
        },
        VolumeBoundaryEntry {
            boundary_layer_id: "test".to_string(),
            feature_id: 30,
            name: "Pit Mid".to_string(),
            custom_polygon: Some(make_rect_poly(
                UTM_E + 20.0,
                UTM_N + 10.0,
                UTM_E + 40.0,
                UTM_N + 60.0,
            )),
        },
    ];

    state.dispatch_cut_fill().unwrap();
    wait_done(&mut state);
    assert!(state.status_message.contains("[OVERLAP WARNING]"));

    let disp = state.volume.last_cut_fill.as_ref().unwrap();
    // Existing per-polygon and aggregate results are fully preserved.
    assert_eq!(disp.rows.len(), 3);
    assert!((disp.rows[0].result.cut_volume_bcm - 40_000.0).abs() < 1e-6);
    assert!((disp.rows[1].result.cut_volume_bcm - 40_000.0).abs() < 1e-6);
    assert!((disp.rows[2].result.cut_volume_bcm - 20_000.0).abs() < 1e-6);
    assert!((disp.result.cut_volume_bcm - 100_000.0).abs() < 1e-6);
    assert!(disp.overlap_error.is_none());

    let summary = disp.overlap_summary.as_ref().unwrap();
    assert_eq!(summary.pairs.len(), 3);
    assert_eq!((summary.pairs[0].index_a, summary.pairs[0].index_b), (0, 1));
    assert!((summary.pairs[0].overlap_area_m2 - 1_000.0).abs() < 1e-6);
    assert!((summary.pairs[0].cut_volume_bcm - 20_000.0).abs() < 1e-6);
    assert_eq!((summary.pairs[1].index_a, summary.pairs[1].index_b), (0, 2));
    assert!((summary.pairs[1].overlap_area_m2 - 800.0).abs() < 1e-6);
    assert!((summary.pairs[1].cut_volume_bcm - 16_000.0).abs() < 1e-6);
    assert_eq!((summary.pairs[2].index_a, summary.pairs[2].index_b), (1, 2));
    assert!((summary.pairs[2].overlap_area_m2 - 800.0).abs() < 1e-6);
    assert!((summary.pairs[2].cut_volume_bcm - 16_000.0).abs() < 1e-6);

    assert!((summary.total_difference.excess_area_m2 - 1_800.0).abs() < 1e-6);
    assert!((summary.total_difference.unique_overlap_area_m2 - 1_000.0).abs() < 1e-6);
    assert!((summary.total_difference.cut_volume_bcm - 36_000.0).abs() < 1e-6);
    assert!((summary.total_difference.net_volume_bcm - 36_000.0).abs() < 1e-6);

    // Verify index -> boundary name/feature_id mapping and UnitSettings formatting (SI & Imperial).
    let si = UnitSettings::metric_si();
    match build_cut_fill_overlap_warning_view(disp, &si) {
        CutFillOverlapWarningView::Overlaps {
            pairs,
            total_difference,
        } => {
            assert_eq!(pairs.len(), 3);
            assert_eq!(pairs[0].boundary_a, "Pit North (#10)");
            assert_eq!(pairs[0].boundary_b, "Pit East (#20)");
            assert_eq!(pairs[0].overlap_area, si.format_area(1_000.0));
            assert_eq!(pairs[0].cut_volume, si.format_volume(20_000.0));
            assert_eq!(pairs[0].net_volume, si.format_volume_signed(20_000.0));
            assert_eq!(pairs[1].boundary_a, "Pit North (#10)");
            assert_eq!(pairs[1].boundary_b, "Pit Mid (#30)");
            assert_eq!(pairs[2].boundary_a, "Pit East (#20)");
            assert_eq!(pairs[2].boundary_b, "Pit Mid (#30)");
            assert_eq!(total_difference.excess_area, si.format_area(1_800.0));
            assert_eq!(
                total_difference.unique_overlap_area,
                si.format_area(1_000.0)
            );
            assert_eq!(total_difference.cut_volume, si.format_volume(36_000.0));
            assert_eq!(
                total_difference.net_volume,
                si.format_volume_signed(36_000.0)
            );
        }
        other => panic!("expected Overlaps view, got {other:?}"),
    }

    let mut imperial = UnitSettings::imperial_us();
    imperial.metric_decimals = 3;
    match build_cut_fill_overlap_warning_view(disp, &imperial) {
        CutFillOverlapWarningView::Overlaps {
            pairs,
            total_difference,
        } => {
            assert_eq!(
                pairs[0].overlap_area,
                imperial.format_area(summary.pairs[0].overlap_area_m2)
            );
            assert_eq!(
                pairs[0].cut_volume,
                imperial.format_volume(summary.pairs[0].cut_volume_bcm)
            );
            assert_eq!(
                total_difference.cut_volume,
                imperial.format_volume(summary.total_difference.cut_volume_bcm)
            );
            assert!(pairs[0].overlap_area.ends_with(" ac"));
            assert!(pairs[0].cut_volume.ends_with(" BCY"));
        }
        other => panic!("expected Imperial Overlaps view, got {other:?}"),
    }

    // Out-of-bounds and blank-name label fallback checks (zero panics).
    assert_eq!(format_boundary_row_label(&disp.rows, 99), "Boundary #100");
    let blank_row = vec![CutFillRowResult {
        feature_id: Some(77),
        name: "   ".to_string(),
        bench_label: None,
        min_z: None,
        max_z: None,
        result: TinVolumeResult::default(),
    }];
    assert_eq!(format_boundary_row_label(&blank_row, 0), "#77");

    // Headless egui pass with overlaps rendered.
    let egui_ctx = egui::Context::default();
    let run_panel = |st: &mut AppState| {
        let mut out = egui_ctx.run_ui(egui::RawInput::default(), |ui| {
            show_volume_panel(ui, st);
        });
        out.textures_delta.clear();
    };
    state.volume.active_tab = VolumeCalcTab::CutFill;
    run_panel(&mut state);

    // 2. Non-overlapping adjacent boundaries via background worker -> warning suppressed.
    state.volume.cut_fill_boundaries.entries = vec![
        VolumeBoundaryEntry {
            boundary_layer_id: "test".to_string(),
            feature_id: 1,
            name: "Block Left".to_string(),
            custom_polygon: Some(make_rect_poly(UTM_E, UTM_N, UTM_E + 40.0, UTM_N + 50.0)),
        },
        VolumeBoundaryEntry {
            boundary_layer_id: "test".to_string(),
            feature_id: 2,
            name: "Block Right".to_string(),
            custom_polygon: Some(make_rect_poly(
                UTM_E + 40.0,
                UTM_N,
                UTM_E + 80.0,
                UTM_N + 50.0,
            )),
        },
    ];
    state.dispatch_cut_fill().unwrap();
    wait_done(&mut state);
    assert!(!state.status_message.contains("[OVERLAP WARNING]"));

    let disp_no_ov = state.volume.last_cut_fill.as_ref().unwrap();
    assert!(disp_no_ov.overlap_error.is_none());
    let empty_summary = disp_no_ov.overlap_summary.as_ref().unwrap();
    assert!(empty_summary.pairs.is_empty());
    assert_eq!(empty_summary.total_difference.excess_area_m2, 0.0);
    assert_eq!(empty_summary.total_difference.cut_volume_bcm, 0.0);
    assert_eq!(
        build_cut_fill_overlap_warning_view(disp_no_ov, &si),
        CutFillOverlapWarningView::None
    );

    run_panel(&mut state);

    // 3. Safe error handling path: invalid boundary polygon returns non-fatal error message without panic.
    let valid_tin = build_plane_tin(UTM_E, UTM_N, 50.0, |_, _| 100.0);
    let invalid_boundaries = vec![
        NamedBoundaryInput {
            feature_id: 1,
            name: "Valid".to_string(),
            polygon: make_rect_poly(UTM_E, UTM_N, UTM_E + 20.0, UTM_N + 20.0),
        },
        NamedBoundaryInput {
            feature_id: 2,
            name: "Broken".to_string(),
            polygon: BoundaryPolygon {
                exterior: vec![Vec2::new(UTM_E, UTM_N)], // < 3 vertices -> GeomError
                holes: Vec::new(),
            },
        },
    ];
    let (err_summary, err_msg) =
        compute_cut_fill_overlap_summary(&valid_tin, &valid_tin, &invalid_boundaries);
    assert!(err_summary.is_none());
    let err_text = err_msg.expect("expected non-fatal overlap error message");
    assert!(!err_text.is_empty());

    state.volume.last_cut_fill = Some(CutFillDisplayResult {
        top_name: "Topo".to_string(),
        bottom_name: "Base".to_string(),
        rows: Vec::new(),
        result: TinVolumeResult::default(),
        overlap_warnings: vec!["'Valid' (#1) overlaps 'Broken' (#2)".to_string()],
        overlap_summary: None,
        overlap_error: Some(err_text.clone()),
        elapsed_ms: 1.0,
    });
    let err_disp = state.volume.last_cut_fill.as_ref().unwrap();
    assert_eq!(
        build_cut_fill_overlap_warning_view(err_disp, &si),
        CutFillOverlapWarningView::Error {
            message: err_text,
            fallback_warnings: vec!["'Valid' (#1) overlaps 'Broken' (#2)".to_string()],
        }
    );

    run_panel(&mut state);
}
