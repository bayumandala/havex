#![allow(clippy::unwrap_used, clippy::expect_used)]

use egui::{Pos2, Rect, Vec2 as EguiVec2};
use havex_app::panels::analyse::show_analyse_panel;
use havex_app::panels::ribbon::show_ribbon;
use havex_app::state::{
    format_analyse_rows_tsv, AnalyseMeasurementKind, AppState, FeedbackLevel, InteractionMode,
    PickedAnalysePoint, RibbonTab, SnapSourceKind,
};
use havex_geom::{
    measure_point_to_point, measure_polyline, measure_surface_area_in_polygon,
    measure_surface_profile, slice_surface_with_bvh, BoundaryPolygon, FlatBvh, RawTriangleMesh,
    SectionPolyline, TinMesh, Vec2, Vec3,
};
use std::time::{Duration, Instant};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

/// Build a sloped planar TIN over `[e0, e0+size] x [n0, n0+size]` where `Z(e, n) = z0 + slope_e * (e - e0)`.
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

/// Build a two-slope ramp TIN along Easting:
/// - `[e0, e0 + 100]` at 5% grade (`z0` -> `z0 + 5`)
/// - `[e0 + 100, e0 + 200]` at 20% grade (`z0 + 5` -> `z0 + 25`)
fn build_two_slope_ramp_tin(e0: f64, n0: f64, z0: f64) -> TinMesh {
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(e0, n0, z0),
            Vec3::new(e0 + 100.0, n0, z0 + 5.0),
            Vec3::new(e0 + 200.0, n0, z0 + 25.0),
            Vec3::new(e0, n0 + 100.0, z0),
            Vec3::new(e0 + 100.0, n0 + 100.0, z0 + 5.0),
            Vec3::new(e0 + 200.0, n0 + 100.0, z0 + 25.0),
        ],
        triangles: vec![[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]],
        layers: vec!["RAMP".to_string(); 4],
    };
    TinMesh::from_raw_mesh(&raw, 1e-6, 1e-10).unwrap()
}

fn wait_worker_idle(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        state.poll_worker(16.0 / 9.0);
        if !state.worker.is_busy() && !state.analyse.is_computing_surface_metrics {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("worker timed out before completing job");
}

#[test]
fn p2p_and_closed_polyline_table_and_metrics_match_a1_engine_at_utm() {
    let mut state = AppState::new();
    // Sloped 10% plane (slope_e = 0.10): cos(theta) = 1 / sqrt(1.01)
    let tin = build_sloped_tin(UTM_E, UTM_N, 200.0, 100.0, 0.10);
    let bvh = FlatBvh::build(&tin);
    state
        .add_surface_tin("TopoSlope", tin.clone(), None)
        .unwrap();

    // 1. Point-to-Point across sloped plane
    let p1 = Vec3::new(UTM_E + 20.0, UTM_N + 50.0, 102.0);
    let p2 = Vec3::new(UTM_E + 120.0, UTM_N + 50.0, 112.0);
    state.interaction_mode = InteractionMode::Measure3D;
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p1,
        source: SnapSourceKind::Surface,
        layer_name: Some("TopoSlope".to_string()),
    });
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p2,
        source: SnapSourceKind::Surface,
        layer_name: Some("TopoSlope".to_string()),
    });

    assert_eq!(
        state.effective_analyse_kind(),
        Some(AnalyseMeasurementKind::PointToPoint)
    );
    let expected_p2p = measure_point_to_point(p1, p2).unwrap();
    let actual_p2p = state.analyse.p2p_metrics.unwrap();
    assert!((actual_p2p.distance_2d - expected_p2p.distance_2d).abs() < 1e-9);
    assert!((actual_p2p.distance_3d - expected_p2p.distance_3d).abs() < 1e-9);
    assert_eq!(actual_p2p.bearing_deg, expected_p2p.bearing_deg);
    assert_eq!(actual_p2p.grade_percent, expected_p2p.grade_percent);

    let p2p_line = SectionPolyline::new(vec![p1.xy(), p2.xy()]).unwrap();
    let expected_prof = slice_surface_with_bvh("TopoSlope", &tin, &bvh, &p2p_line);
    let expected_prof_m =
        measure_surface_profile(&expected_prof, p2p_line.total_length(), 10.0).unwrap();
    let actual_prof_m = state.analyse.surface_profile_metrics.as_ref().unwrap();
    assert!((actual_prof_m.surface_length_3d_m - expected_prof_m.surface_length_3d_m).abs() < 1e-9);
    assert!((actual_prof_m.coverage_percent - expected_prof_m.coverage_percent).abs() < 1e-9);

    let rows = state.analyse_summary_rows();
    let tsv = format_analyse_rows_tsv(&rows);
    assert!(tsv.contains("Distance 2D (Plan)\t100.000 m"));
    assert!(tsv.contains("Bearing (Grid N)\t90.000° (90°00'00\")"));
    assert!(tsv.contains("Grade (%)\t+10.00 %"));
    assert!(tsv.contains("Reference Surface\tTopoSlope"));

    // 2. Closed 100x100 m Polyline on sloped plane -> plan area 10,000 m^2, surface area = 10,000 * sqrt(1.01)
    let square = [
        Vec3::new(UTM_E + 20.0, UTM_N + 20.0, 102.0),
        Vec3::new(UTM_E + 120.0, UTM_N + 20.0, 112.0),
        Vec3::new(UTM_E + 120.0, UTM_N + 120.0, 112.0),
        Vec3::new(UTM_E + 20.0, UTM_N + 120.0, 102.0),
    ];
    state.interaction_mode = InteractionMode::MeasurePolyline;
    state.set_analyse_polyline_closed(true);
    for &pt in &square {
        state.record_polyline_point(PickedAnalysePoint {
            position: pt,
            source: SnapSourceKind::Surface,
            layer_name: Some("TopoSlope".to_string()),
        });
    }
    state.finish_analyse_polyline().unwrap();

    let expected_poly = measure_polyline(&square, true).unwrap();
    let actual_poly = state.analyse.polyline_metrics.as_ref().unwrap();
    assert_eq!(actual_poly.point_count, expected_poly.point_count);
    assert!((actual_poly.plan_area_m2.unwrap() - expected_poly.plan_area_m2.unwrap()).abs() < 1e-9);
    assert!((actual_poly.total_length_2d - expected_poly.total_length_2d).abs() < 1e-9);

    let boundary = BoundaryPolygon {
        exterior: square.iter().map(|p| p.xy()).collect(),
        holes: Vec::new(),
    };
    let expected_sa = measure_surface_area_in_polygon(&tin, &bvh, &boundary).unwrap();
    let actual_sa = state.analyse.surface_area_metrics.unwrap();
    assert!((actual_sa.surface_area_3d_m2 - expected_sa.surface_area_3d_m2).abs() < 1e-6);
    assert!((actual_sa.covered_plan_area_2d_m2 - 10_000.0).abs() < 1e-6);

    let poly_rows = state.analyse_summary_rows();
    let poly_tsv = format_analyse_rows_tsv(&poly_rows);
    assert!(poly_tsv.contains("Plan Area (2D)\t10000.000 m²"));
    assert!(poly_tsv.contains("Surface Area (3D TIN)"));
}

#[test]
fn multi_surface_elevations_and_delta_z_ignore_hidden_and_cold_surfaces() {
    let mut state = AppState::new();
    let s1_id = state
        .add_surface_tin(
            "Topo",
            build_sloped_tin(UTM_E, UTM_N, 200.0, 120.0, 0.0),
            None,
        )
        .unwrap();
    let _s2_id = state
        .add_surface_tin(
            "Design",
            build_sloped_tin(UTM_E, UTM_N, 200.0, 105.0, 0.0),
            None,
        )
        .unwrap();
    let hidden_id = state
        .add_surface_tin(
            "HiddenSurf",
            build_sloped_tin(UTM_E, UTM_N, 200.0, 90.0, 0.0),
            None,
        )
        .unwrap();
    let cold_id = state
        .add_surface_tin(
            "ColdSurf",
            build_sloped_tin(UTM_E, UTM_N, 200.0, 80.0, 0.0),
            None,
        )
        .unwrap();

    // Hide HiddenSurf and simulate Cold (evicted) ColdSurf
    if let Some(s) = state.surfaces.iter_mut().find(|s| s.id == hidden_id) {
        s.visible = false;
    }
    if let Some(s) = state.surfaces.iter_mut().find(|s| s.id == cold_id) {
        s.tin = None;
        s.bvh = None;
    }

    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 50.0, UTM_N + 50.0, 120.0),
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 150.0, UTM_N + 50.0, 120.0),
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });

    assert_eq!(
        state.analyse.resolved_profile_surface_id.as_deref(),
        Some(s1_id.as_str())
    );
    assert_eq!(state.analyse.point_surface_elevations.len(), 2);

    for pt in &state.analyse.point_surface_elevations {
        assert_eq!(
            pt.surfaces.len(),
            2,
            "Hidden and Cold surfaces must be ignored"
        );
        let topo = pt
            .surfaces
            .iter()
            .find(|s| s.surface_name == "Topo")
            .unwrap();
        let design = pt
            .surfaces
            .iter()
            .find(|s| s.surface_name == "Design")
            .unwrap();
        assert!((topo.z.unwrap() - 120.0).abs() < 1e-9);
        assert!((topo.delta_z_from_ref.unwrap() - 0.0).abs() < 1e-9);
        assert!((design.z.unwrap() - 105.0).abs() < 1e-9);
        assert!((design.delta_z_from_ref.unwrap() - (-15.0)).abs() < 1e-9);
    }

    // Verify ColdSurf remained unhydrated
    let cold_surf = state.surfaces.iter().find(|s| s.id == cold_id).unwrap();
    assert!(
        cold_surf.tin.is_none(),
        "Cold surface must never be hydrated by Analyse"
    );
}

#[test]
fn result_block_logged_once_per_completed_measurement_and_never_duplicated() {
    let mut state = AppState::new();
    state
        .add_surface_tin(
            "Topo",
            build_sloped_tin(UTM_E, UTM_N, 200.0, 100.0, 0.05),
            None,
        )
        .unwrap();

    // P1 alone does not log RESULT
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 100.5),
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });
    let result_count = |s: &AppState| {
        s.feedback_entries()
            .iter()
            .filter(|e| e.level == FeedbackLevel::Result)
            .count()
    };
    assert_eq!(result_count(&state), 0);

    // P2 completes P2P -> exactly 1 RESULT block
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 110.0, UTM_N + 10.0, 105.5),
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });
    assert_eq!(result_count(&state), 1);
    let p2p_msg = state
        .feedback_entries()
        .iter()
        .find(|e| e.level == FeedbackLevel::Result)
        .unwrap()
        .message
        .clone();
    assert!(p2p_msg.contains("POINT-TO-POINT"));
    assert!(p2p_msg.contains("Profile (Topo)"));

    // Repeated sync_feedback_from_status() calls must never duplicate RESULT
    for _ in 0..5 {
        state.sync_feedback_from_status();
    }
    assert_eq!(result_count(&state), 1);

    // Polyline points do not log RESULT until finish_analyse_polyline()
    state.interaction_mode = InteractionMode::MeasurePolyline;
    state.record_polyline_point(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 100.5),
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });
    state.record_polyline_point(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 60.0, UTM_N + 10.0, 103.0),
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });
    assert_eq!(result_count(&state), 1);

    state.finish_analyse_polyline().unwrap();
    assert_eq!(result_count(&state), 2);

    for _ in 0..5 {
        state.sync_feedback_from_status();
    }
    assert_eq!(result_count(&state), 2);
}

#[test]
fn open_analyse_in_cross_section_populates_section_active_line_for_p2p_and_polyline() {
    let mut state = AppState::new();
    state
        .add_surface_tin(
            "Topo",
            build_sloped_tin(UTM_E, UTM_N, 200.0, 100.0, 0.05),
            None,
        )
        .unwrap();

    // P2P -> Open in Cross Section
    let p1 = Vec3::new(UTM_E + 10.0, UTM_N + 20.0, 100.5);
    let p2 = Vec3::new(UTM_E + 110.0, UTM_N + 20.0, 105.5);
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p1,
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p2,
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });

    assert!(state.open_analyse_in_cross_section().unwrap());
    let line = state.section.active_line.as_ref().unwrap();
    assert_eq!(
        line.vertices(),
        &[Vec2::new(p1.x, p1.y), Vec2::new(p2.x, p2.y)]
    );
    assert!((line.total_length() - 100.0).abs() < 1e-9);
    wait_worker_idle(&mut state);

    // Polyline (3 pts open) -> Open in Cross Section
    let q1 = Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 100.5);
    let q2 = Vec3::new(UTM_E + 60.0, UTM_N + 10.0, 103.0);
    let q3 = Vec3::new(UTM_E + 60.0, UTM_N + 60.0, 103.0);
    state.interaction_mode = InteractionMode::MeasurePolyline;
    state.set_analyse_polyline_closed(false);
    for pt in [q1, q2, q3] {
        state.record_polyline_point(PickedAnalysePoint {
            position: pt,
            source: SnapSourceKind::Surface,
            layer_name: Some("Topo".to_string()),
        });
    }
    state.finish_analyse_polyline().unwrap();

    assert!(state.open_analyse_in_cross_section().unwrap());
    let poly_line = state.section.active_line.as_ref().unwrap();
    assert_eq!(
        poly_line.vertices(),
        &[
            Vec2::new(q1.x, q1.y),
            Vec2::new(q2.x, q2.y),
            Vec2::new(q3.x, q3.y),
        ]
    );
    assert!((poly_line.total_length() - 100.0).abs() < 1e-9);
    wait_worker_idle(&mut state);
}

#[test]
fn reference_surface_default_override_and_grade_threshold_update_metrics() {
    let mut state = AppState::new();
    let flat_id = state
        .add_surface_tin(
            "FlatBench",
            build_sloped_tin(UTM_E, UTM_N, 200.0, 100.0, 0.0),
            None,
        )
        .unwrap();
    let ramp_id = state
        .add_surface_tin(
            "RampTwoSlope",
            build_two_slope_ramp_tin(UTM_E, UTM_N, 100.0),
            None,
        )
        .unwrap();

    // First point hits RampTwoSlope -> Auto should resolve to RampTwoSlope (not FlatBench)
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E, UTM_N + 50.0, 100.0),
        source: SnapSourceKind::Surface,
        layer_name: Some("RampTwoSlope".to_string()),
    });
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 200.0, UTM_N + 50.0, 125.0),
        source: SnapSourceKind::Surface,
        layer_name: Some("RampTwoSlope".to_string()),
    });

    assert_eq!(
        state.analyse.resolved_profile_surface_id.as_deref(),
        Some(ramp_id.as_str())
    );
    // Default threshold is 10%: [0, 100] is 5% (OK), [100, 200] is 20% (exceeds 10%)
    let pm = state.analyse.surface_profile_metrics.as_ref().unwrap();
    assert_eq!(pm.grade_exceedances.len(), 1);
    assert!((pm.grade_exceedances[0].start_chainage - 100.0).abs() < 1e-6);
    assert!((pm.grade_exceedances[0].end_chainage - 200.0).abs() < 1e-6);
    assert!((pm.grade_exceedances[0].peak_abs_grade_percent - 20.0).abs() < 1e-6);

    // Raise threshold to 25% -> 0 exceedances
    state.set_analyse_grade_threshold(25.0);
    let pm_high = state.analyse.surface_profile_metrics.as_ref().unwrap();
    assert_eq!(pm_high.grade_exceedances.len(), 0);

    // Lower threshold to 3% -> entire [0, 200] exceeds
    state.set_analyse_grade_threshold(3.0);
    let pm_low = state.analyse.surface_profile_metrics.as_ref().unwrap();
    assert_eq!(pm_low.grade_exceedances.len(), 1);
    assert!((pm_low.grade_exceedances[0].plan_length_m - 200.0).abs() < 1e-6);

    // Switch reference surface manually to FlatBench -> 0 exceedances, 3D length == 200 m
    state.set_analyse_profile_surface(Some(flat_id.clone()));
    assert_eq!(
        state.analyse.resolved_profile_surface_id.as_deref(),
        Some(flat_id.as_str())
    );
    let pm_flat = state.analyse.surface_profile_metrics.as_ref().unwrap();
    assert_eq!(pm_flat.grade_exceedances.len(), 0);
    assert!((pm_flat.surface_length_3d_m - 200.0).abs() < 1e-6);
}

#[test]
fn background_worker_analyse_surface_metrics_updates_state_and_logs_result_once() {
    let mut state = AppState::new();
    state
        .add_surface_tin(
            "SteepRamp",
            build_two_slope_ramp_tin(UTM_E, UTM_N, 100.0),
            None,
        )
        .unwrap();
    // Force worker path even for small synthetic TIN
    state.analyse.sync_triangle_threshold = 0;

    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E, UTM_N + 50.0, 100.0),
        source: SnapSourceKind::Surface,
        layer_name: Some("SteepRamp".to_string()),
    });
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: Vec3::new(UTM_E + 200.0, UTM_N + 50.0, 125.0),
        source: SnapSourceKind::Surface,
        layer_name: Some("SteepRamp".to_string()),
    });

    assert!(state.analyse.is_computing_surface_metrics);
    assert_eq!(
        state
            .feedback_entries()
            .iter()
            .filter(|e| e.level == FeedbackLevel::Result)
            .count(),
        0,
        "RESULT should wait for worker completion before emitting"
    );

    wait_worker_idle(&mut state);

    assert!(!state.analyse.is_computing_surface_metrics);
    let pm = state.analyse.surface_profile_metrics.as_ref().unwrap();
    assert_eq!(pm.grade_exceedances.len(), 1);
    assert!((pm.coverage_percent - 100.0).abs() < 1e-6);
    assert_eq!(
        state
            .feedback_entries()
            .iter()
            .filter(|e| e.level == FeedbackLevel::Result)
            .count(),
        1,
        "RESULT must be logged exactly once when worker finishes"
    );

    // Headless UI smoke check: render both Ribbon › Analyse (Profile group) and Analyse panel without panic.
    state.active_ribbon_tab = RibbonTab::Analyse;
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            EguiVec2::new(1024.0, 768.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        egui::Panel::top("ribbon_test").show(ui, |ui| {
            let _ = show_ribbon(ui, &mut state);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let _ = show_analyse_panel(ui, &mut state);
        });
    });
    out.textures_delta.clear();
}
