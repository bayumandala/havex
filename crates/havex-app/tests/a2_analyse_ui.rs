#![allow(clippy::unwrap_used, clippy::expect_used)]

use egui::{Pos2, Rect, Vec2 as EguiVec2};
use havex_app::panels::feedback::show_feedback_panel;
use havex_app::panels::ribbon::show_ribbon;
use havex_app::panels::viewport3d::show_viewport3d;
use havex_app::state::{
    AppState, FeedbackLevel, HvxGrpColdSource, InteractionMode, PickedAnalysePoint, RibbonTab,
    SnapQueryMode, SnapSourceKind, FEEDBACK_MAX_ENTRIES, MEASURE_OVERLAY_ID,
};
use havex_geom::{PointCloud, Polyline3D, RawTriangleMesh, StringSet, TinMesh, Vec3};
use havex_io::{
    inspect_hvxgrp_file, upsert_layers_into_hvxgrp, HvxGrpLayerInput, LayerConflictPolicy,
    RawImportData, SafeWriteOptions,
};
use havex_render::LineKind;
use std::time::{SystemTime, UNIX_EPOCH};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn build_flat_tin(e0: f64, n0: f64, size: f64, z: f64) -> TinMesh {
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(e0, n0, z),
            Vec3::new(e0 + size, n0, z),
            Vec3::new(e0 + size, n0 + size, z),
            Vec3::new(e0, n0 + size, z),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec!["TOPO".to_string(), "TOPO".to_string()],
    };
    TinMesh::from_raw_mesh(&raw, 1e-6, 1e-10).unwrap()
}

fn collect_rendered_texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
    fn visit(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => {
                for s in v {
                    visit(s, out);
                }
            }
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for cs in shapes {
        visit(&cs.shape, &mut texts);
    }
    texts
}

fn setup_top_down_utm_scene(state: &mut AppState) {
    let tin = build_flat_tin(UTM_E, UTM_N, 200.0, 100.0);
    state.add_surface_tin("Topo", tin, None).unwrap();
    state.set_top_view_north_up();
    state
        .camera
        .set_target_world([UTM_E + 100.0, UTM_N + 100.0, 100.0])
        .unwrap();
    state.camera.distance = 300.0;
}

fn add_cad_layer_with_vertex_and_segment(
    state: &mut AppState,
    name: &str,
    vertex: Vec3,
    seg_a: Vec3,
    seg_b: Vec3,
) -> String {
    let raw = RawImportData {
        points: PointCloud {
            points: vec![vertex],
            layers: vec![name.to_string()],
        },
        strings: StringSet {
            polylines: vec![Polyline3D {
                string_id: Some("S1".to_string()),
                layer: name.to_string(),
                vertices: vec![seg_a, seg_b],
                closed: false,
            }],
        },
        ..Default::default()
    };
    let id = state
        .add_cad_layer("TEST_GRP", name, raw, Vec::new(), None, None)
        .unwrap();
    if let Some(bnd) = state.boundaries.iter_mut().find(|b| b.id == id) {
        bnd.visible = true;
        bnd.display_visible = true;
    }
    id
}

fn step_viewport_frame(
    ctx: &egui::Context,
    state: &mut AppState,
    time: f64,
    events: Vec<egui::Event>,
) {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, EguiVec2::new(800.0, 600.0))),
        time: Some(time),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let _ = show_viewport3d(ui, state, None);
            });
    });
    out.textures_delta.clear();
}

#[test]
fn t1_ribbon_measure_3d_moved_from_home_to_analyse() {
    assert_eq!(
        RibbonTab::ALL,
        [RibbonTab::Home, RibbonTab::Edit, RibbonTab::Analyse]
    );
    assert_eq!(RibbonTab::Analyse.label(), "Analyse");

    let ctx = egui::Context::default();
    let mut state = AppState::new();

    let run_ribbon = |ctx: &egui::Context, state: &mut AppState| -> Vec<String> {
        let mut texts = Vec::new();
        for frame in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        Pos2::ZERO,
                        EguiVec2::new(1400.0, 200.0),
                    )),
                    time: Some(frame as f64 * 0.016),
                    ..Default::default()
                },
                |ui| {
                    egui::Panel::top("ribbon_test").show(ui, |ui| {
                        let _ = show_ribbon(ui, state);
                    });
                },
            );
            out.textures_delta.clear();
            texts = collect_rendered_texts(&out.shapes);
        }
        texts
    };

    // Render Home tab (contains Snap group, Measure 3D removed)
    state.active_ribbon_tab = RibbonTab::Home;
    let home_texts = run_ribbon(&ctx, &mut state);
    assert!(
        !home_texts.iter().any(|t| t == "Measure 3D"),
        "Measure 3D must be removed from Home tab, got: {home_texts:?}"
    );
    assert!(
        !home_texts.iter().any(|t| t == "Volume\n& SR"),
        "Volume & SR must be removed from Home tab, got: {home_texts:?}"
    );
    assert!(
        home_texts.iter().any(|t| t == "Analyse"),
        "Analyse tab button must be present in ribbon tab bar"
    );
    for expected in ["Snap", "Surface", "Vertex", "Segment"] {
        assert!(
            home_texts.iter().any(|t| t == expected),
            "expected '{expected}' in Home tab, got: {home_texts:?}"
        );
    }

    // Render Analyse tab (Measure + Calculate + Profile + Information groups, Snap moved to Home)
    state.active_ribbon_tab = RibbonTab::Analyse;
    let analyse_texts = run_ribbon(&ctx, &mut state);
    for expected in [
        "Measure",
        "Point-to-\nPoint",
        "Polyline\n/ Area",
        "Closed",
        "Swap P1/P2",
        "Clear",
        "Calculate",
        "Volume\n& SR",
        "Profile",
        "Surface",
        "Grade",
        "Analyse\nPanel",
        "Information",
        "Element\nDetails",
        "Element\nStatistics",
    ] {
        assert!(
            analyse_texts.iter().any(|t| t == expected),
            "expected '{expected}' in Analyse tab, got: {analyse_texts:?}"
        );
    }
    for moved_to_home in ["Snap", "Vertex", "Segment"] {
        assert!(
            !analyse_texts.iter().any(|t| t == moved_to_home),
            "'{moved_to_home}' must be in Home tab, not Analyse tab, got: {analyse_texts:?}"
        );
    }

    // Default snap toggles
    assert!(state.analyse.snap_surface);
    assert!(!state.analyse.snap_vertex);
    assert!(!state.analyse.snap_segment);
    assert!((state.analyse.snap_radius_px - 12.0).abs() < 1e-9);
}

#[test]
fn t2_snap_toggle_priority_vertex_over_segment_over_surface_over_plane_z0() {
    let mut state = AppState::new();
    setup_top_down_utm_scene(&mut state);

    // Place CAD vertex at (E+100, N+60, Z=150) and CAD segment passing through (E+100, N+60, Z=120),
    // off the TIN diagonal so the TIN is flat interior at Z=100 under the cursor.
    let target_xy_vertex = Vec3::new(UTM_E + 100.0, UTM_N + 60.0, 150.0);
    let seg_a = Vec3::new(UTM_E + 50.0, UTM_N + 60.0, 110.0);
    let seg_b = Vec3::new(UTM_E + 150.0, UTM_N + 60.0, 130.0);
    add_cad_layer_with_vertex_and_segment(&mut state, "CAD_SNAP", target_xy_vertex, seg_a, seg_b);

    let (vw, vh) = (800.0, 600.0);
    let (sx, sy) = state
        .project_world_to_screen(target_xy_vertex, vw, vh)
        .unwrap();
    let (sx, sy) = (f64::from(sx), f64::from(sy));

    // Default: only Surface ON -> hits TIN at Z=100
    let hit_surf = state
        .resolve_analyse_pick_screen_f64(sx, sy, vw, vh, SnapQueryMode::Auto)
        .unwrap()
        .unwrap();
    assert_eq!(hit_surf.source, SnapSourceKind::Surface);
    assert!((hit_surf.position.z - 100.0).abs() < 1e-3);

    // Enable Segment ON (Vertex still OFF) -> Segment overrides Surface, interpolated Z=120
    state.analyse.snap_segment = true;
    let hit_seg = state
        .resolve_analyse_pick_screen_f64(sx, sy, vw, vh, SnapQueryMode::Auto)
        .unwrap()
        .unwrap();
    assert_eq!(hit_seg.source, SnapSourceKind::Segment);
    let expected_z = 110.0 + ((hit_seg.position.x - (UTM_E + 50.0)) / 100.0) * 20.0;
    assert!(
        (hit_seg.position.z - expected_z).abs() < 1e-9,
        "expected exact linear Z interpolation {expected_z}, got hit_seg={hit_seg:?}"
    );
    assert!((hit_seg.position.z - 120.0).abs() < 0.1);

    // Enable Vertex ON too -> Vertex overrides Segment and Surface (Z=150)
    state.analyse.snap_vertex = true;
    let hit_vtx = state
        .resolve_analyse_pick_screen_f64(sx, sy, vw, vh, SnapQueryMode::Auto)
        .unwrap()
        .unwrap();
    assert_eq!(hit_vtx.source, SnapSourceKind::Vertex);
    assert!((hit_vtx.position.z - 150.0).abs() < 1e-6);

    // Turn all toggles OFF -> falls back to Plane Z=0
    state.analyse.snap_surface = false;
    state.analyse.snap_vertex = false;
    state.analyse.snap_segment = false;
    let hit_z0 = state
        .resolve_analyse_pick_screen_f64(sx, sy, vw, vh, SnapQueryMode::Auto)
        .unwrap()
        .unwrap();
    assert_eq!(hit_z0.source, SnapSourceKind::PlaneZ0);
    assert!(hit_z0.position.z.abs() < 1e-9);
}

#[test]
fn t3_hotkeys_s_and_e_force_snap_and_ctrl_s_does_not_snap() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    setup_top_down_utm_scene(&mut state);
    state.interaction_mode = InteractionMode::Measure3D;

    let vtx = Vec3::new(UTM_E + 100.0, UTM_N + 60.0, 150.0);
    let seg_a = Vec3::new(UTM_E + 50.0, UTM_N + 60.0, 110.0);
    let seg_b = Vec3::new(UTM_E + 150.0, UTM_N + 60.0, 130.0);
    add_cad_layer_with_vertex_and_segment(&mut state, "CAD_HOTKEY", vtx, seg_a, seg_b);

    // Keep Vertex & Segment toggles OFF (only Surface ON).
    assert!(!state.analyse.snap_vertex);
    assert!(!state.analyse.snap_segment);

    let (sx, sy) = state.project_world_to_screen(vtx, 800.0, 600.0).unwrap();
    let cursor = Pos2::new(sx, sy);

    // Warm-up frame + hover cursor
    step_viewport_frame(&ctx, &mut state, 0.0, vec![]);
    step_viewport_frame(
        &ctx,
        &mut state,
        0.05,
        vec![egui::Event::PointerMoved(cursor)],
    );

    // Ctrl+S MUST NOT trigger vertex snap
    step_viewport_frame(
        &ctx,
        &mut state,
        0.10,
        vec![
            egui::Event::PointerMoved(cursor),
            egui::Event::Key {
                key: egui::Key::S,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            },
        ],
    );
    assert!(
        state.measure_start.is_none(),
        "Ctrl+S must not record a vertex snap point"
    );

    // Bare `S` forces Vertex snap regardless of toggle state
    step_viewport_frame(
        &ctx,
        &mut state,
        0.15,
        vec![
            egui::Event::PointerMoved(cursor),
            egui::Event::Key {
                key: egui::Key::S,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let p1 = state.analyse.p1_info.as_ref().expect("S should record P1");
    assert_eq!(p1.source, SnapSourceKind::Vertex);
    assert!((p1.position.z - 150.0).abs() < 1e-6);

    // Bare `E` forces Segment snap regardless of toggle state
    step_viewport_frame(
        &ctx,
        &mut state,
        0.20,
        vec![
            egui::Event::PointerMoved(cursor),
            egui::Event::Key {
                key: egui::Key::E,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let p2 = state.analyse.p2_info.as_ref().expect("E should record P2");
    assert_eq!(p2.source, SnapSourceKind::Segment);
    let expected_z = 110.0 + ((p2.position.x - (UTM_E + 50.0)) / 100.0) * 20.0;
    assert!((p2.position.z - expected_z).abs() < 1e-9);
    assert!((p2.position.z - 120.0).abs() < 0.1);

    // Far from any vertex/segment -> ForceVertex falls back to Plane Z=0
    let fallback = state
        .resolve_analyse_pick_screen_f64(20.0, 20.0, 800.0, 600.0, SnapQueryMode::ForceVertex)
        .unwrap()
        .unwrap();
    assert_eq!(fallback.source, SnapSourceKind::PlaneZ0);
    assert!(fallback.position.z.abs() < 1e-9);
}

#[test]
fn t4_fallback_plane_z0_logs_info_and_parallel_ray_logs_warn_without_point() {
    let mut state = AppState::new();
    state.interaction_mode = InteractionMode::Measure3D;
    state.set_top_view_north_up();
    state.camera.distance = 200.0;

    // 1. No geometry at all -> ray hits Plane Z=0, records point, logs INFO containing "Plane Z=0"
    let picked = state
        .pick_and_record_analyse_point(400.0, 300.0, 800.0, 600.0, SnapQueryMode::Auto)
        .unwrap()
        .expect("should hit Plane Z=0");
    assert_eq!(picked.source, SnapSourceKind::PlaneZ0);
    assert!(picked.position.z.abs() < 1e-9);
    assert!(
        state
            .feedback_entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Info && e.message.contains("Plane Z=0")),
        "expected INFO entry mentioning 'Plane Z=0'"
    );

    // 2. Exactly horizontal camera looking parallel to Z=0 -> center ray has dir.z == 0
    state.clear_measurement();
    state.clear_feedback();
    state.camera.pitch_rad = 0.0;
    state.camera.yaw_rad = 0.0;
    let none_hit = state
        .pick_and_record_analyse_point(400.0, 300.0, 800.0, 600.0, SnapQueryMode::Auto)
        .unwrap();
    assert!(
        none_hit.is_none(),
        "parallel ray must not record a Plane Z=0 point"
    );
    assert!(state.measure_start.is_none());
    assert!(
        state
            .feedback_entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn),
        "expected WARN entry when ray is parallel to Plane Z=0"
    );
}

#[test]
fn t5_polyline_enter_backspace_closed_esc_and_swap_p1_p2() {
    let mut state = AppState::new();
    state.project_origin = Some([UTM_E, UTM_N, 100.0]);
    state.interaction_mode = InteractionMode::MeasurePolyline;

    let corners = [
        Vec3::new(UTM_E, UTM_N, 100.0),
        Vec3::new(UTM_E + 100.0, UTM_N, 100.0),
        Vec3::new(UTM_E + 100.0, UTM_N + 100.0, 100.0),
        Vec3::new(UTM_E, UTM_N + 100.0, 100.0),
        Vec3::new(UTM_E + 50.0, UTM_N + 50.0, 120.0), // extra point to remove via Backspace
    ];
    for p in corners {
        state.record_analyse_point(PickedAnalysePoint {
            position: p,
            source: SnapSourceKind::Surface,
            layer_name: Some("Topo".to_string()),
        });
    }
    assert_eq!(state.analyse.polyline_points.len(), 5);

    // Backspace removes the extra 5th point
    assert!(state.pop_analyse_polyline_point());
    assert_eq!(state.analyse.polyline_points.len(), 4);

    // Enable Closed toggle and press Enter (finish_analyse_polyline)
    state.set_analyse_polyline_closed(true);
    let metrics = state
        .finish_analyse_polyline()
        .unwrap()
        .expect("polyline metrics expected");
    assert!(state.analyse.polyline_finished);
    assert_eq!(metrics.point_count, 4);
    assert!((metrics.total_length_2d - 400.0).abs() < 1e-6);
    assert!((metrics.plan_area_m2.unwrap() - 10_000.0).abs() < 1e-4);

    // 3D RTC line overlay must be uploaded to line_manager
    assert!(
        state
            .line_manager
            .get(MEASURE_OVERLAY_ID, LineKind::Boundary)
            .is_some(),
        "expected 3D polyline overlay in line_manager"
    );

    // Esc cancels Analyse mode
    assert!(state.cancel_analyse_mode());
    assert_eq!(state.interaction_mode, InteractionMode::Navigate);

    // Swap P1/P2
    state.interaction_mode = InteractionMode::Measure3D;
    let p1 = Vec3::new(UTM_E, UTM_N, 100.0);
    let p2 = Vec3::new(UTM_E + 30.0, UTM_N + 40.0, 110.0);
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p1,
        source: SnapSourceKind::Vertex,
        layer_name: Some("CAD".to_string()),
    });
    state.record_measure_point_with_source(PickedAnalysePoint {
        position: p2,
        source: SnapSourceKind::Surface,
        layer_name: Some("Topo".to_string()),
    });
    assert!((state.measure_result.unwrap().delta_z - 10.0).abs() < 1e-9);

    assert!(state.swap_measure_p1_p2());
    assert_eq!(state.measure_start, Some(p2));
    assert_eq!(state.measure_end, Some(p1));
    assert!((state.measure_result.unwrap().delta_z - (-10.0)).abs() < 1e-9);
    assert_eq!(
        state.analyse.p1_info.as_ref().unwrap().source,
        SnapSourceKind::Surface
    );
    assert_eq!(
        state.analyse.p2_info.as_ref().unwrap().source,
        SnapSourceKind::Vertex
    );
}

#[test]
fn t6_feedback_hook_deduplicates_last_error_and_status_message_and_tracks_unread_badge() {
    let mut state = AppState::new();
    assert!(state.feedback_entries().is_empty());

    // New last_error logged once across multiple frames
    state.last_error = Some("Disk full".to_string());
    state.sync_feedback_from_status();
    state.sync_feedback_from_status();
    state.sync_feedback_from_status();

    let err_entries: Vec<_> = state
        .feedback_entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Error)
        .collect();
    assert_eq!(err_entries.len(), 1);
    assert_eq!(err_entries[0].message, "Disk full");
    assert!(
        state.feedback.has_unread_error,
        "unread error badge must be set when Feedback tab is inactive"
    );

    // Rendering Feedback panel clears unread error badge
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            show_feedback_panel(ui, &mut state);
        });
    });
    out.textures_delta.clear();
    assert!(!state.feedback.has_unread_error);

    // Clearing last_error then re-setting same error logs it again
    state.last_error = None;
    state.sync_feedback_from_status();
    state.last_error = Some("Disk full".to_string());
    state.sync_feedback_from_status();
    let err_count = state
        .feedback_entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Error)
        .count();
    assert_eq!(err_count, 2);

    // status_message change logged once as INFO (deduplicated)
    state.status_message = "Imported 3 layers".to_string();
    state.sync_feedback_from_status();
    state.sync_feedback_from_status();
    let info_entries: Vec<_> = state
        .feedback_entries()
        .iter()
        .filter(|e| e.level == FeedbackLevel::Info)
        .collect();
    assert_eq!(info_entries.len(), 1);
    assert_eq!(info_entries[0].message, "Imported 3 layers");
}

#[test]
fn t7_and_t8_feedback_ring_buffer_caps_at_5000_and_clear_empties_log() {
    let mut state = AppState::new();
    for i in 0..5_250 {
        state.log_info(format!("entry-{i}"));
    }
    assert_eq!(state.feedback_entries().len(), FEEDBACK_MAX_ENTRIES);
    assert_eq!(
        state.feedback_entries().front().unwrap().message,
        "entry-250"
    );
    assert_eq!(
        state.feedback_entries().back().unwrap().message,
        "entry-5249"
    );

    // Clear empties log and resets unread badge
    state.log_error("boom");
    assert!(state.feedback.has_unread_error);
    state.clear_feedback();
    assert!(state.feedback_entries().is_empty());
    assert!(!state.feedback.has_unread_error);
}

#[test]
fn t9_cold_and_hidden_layers_are_not_hydrated_and_not_snapped() {
    let mut state = AppState::new();
    state.set_top_view_north_up();
    state
        .camera
        .set_target_world([UTM_E + 100.0, UTM_N + 100.0, 100.0])
        .unwrap();
    state.camera.distance = 300.0;
    state.analyse.snap_vertex = true;
    state.analyse.snap_segment = true;
    state.analyse.snap_surface = false;

    let target_pt = Vec3::new(UTM_E + 100.0, UTM_N + 100.0, 150.0);

    // 1. Create a real `.hvxgrp` file on disk and load it as a Cold CAD layer (raw_data = None)
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let grp_path = std::env::temp_dir().join(format!("havex_a2_cold_{nanos}.hvxgrp"));
    let raw = RawImportData {
        points: PointCloud {
            points: vec![target_pt],
            layers: vec!["COLD_LAYER".to_string()],
        },
        ..Default::default()
    };
    let input = HvxGrpLayerInput {
        name: "COLD_LAYER".to_string(),
        data: raw.clone(),
        source_file: None,
        source_sha256: None,
    };
    let _ = upsert_layers_into_hvxgrp(
        &grp_path,
        &[input],
        LayerConflictPolicy::Overwrite,
        &SafeWriteOptions::default(),
    )
    .unwrap();
    let idx = inspect_hvxgrp_file(&grp_path).unwrap();
    let entry = idx.layers[0].clone();
    let cold_id = state
        .add_cad_layer(
            "COLD_GRP",
            "COLD_LAYER",
            raw,
            Vec::new(),
            Some(grp_path.clone()),
            None,
        )
        .unwrap();

    // Evict to Cold (raw_data = None, backed by on-disk .hvxgrp) while keeping visible & displayed
    {
        let bnd = state
            .boundaries
            .iter_mut()
            .find(|b| b.id == cold_id)
            .unwrap();
        bnd.raw_data = None;
        bnd.hvxgrp_cold_source = Some(HvxGrpColdSource {
            path: grp_path.clone(),
            index: idx,
            entry,
        });
        bnd.visible = true;
        bnd.display_visible = true;
        assert!(bnd.is_cold());
    }

    // 2. Also add a hidden resident CAD layer at the exact same vertex
    let hidden_id = add_cad_layer_with_vertex_and_segment(
        &mut state,
        "HIDDEN_LAYER",
        target_pt,
        Vec3::new(UTM_E + 50.0, UTM_N + 100.0, 150.0),
        Vec3::new(UTM_E + 150.0, UTM_N + 100.0, 150.0),
    );
    {
        let bnd = state
            .boundaries
            .iter_mut()
            .find(|b| b.id == hidden_id)
            .unwrap();
        bnd.visible = false;
    }

    let (vw, vh) = (800.0, 600.0);
    let (sx, sy) = state.project_world_to_screen(target_pt, vw, vh).unwrap();
    let hit = state
        .resolve_analyse_pick_screen_f64(
            f64::from(sx),
            f64::from(sy),
            vw,
            vh,
            SnapQueryMode::ForceVertex,
        )
        .unwrap()
        .unwrap();

    // Neither Cold nor Hidden layer was snapped -> fell back to Plane Z=0
    assert_eq!(hit.source, SnapSourceKind::PlaneZ0);

    // Cold layer MUST remain Cold (NOT hydrated!)
    let cold_after = state.boundaries.iter().find(|b| b.id == cold_id).unwrap();
    assert!(
        cold_after.is_cold(),
        "Cold layer must NOT be hydrated by snap queries"
    );
    assert!(cold_after.raw_data.is_none());

    let _ = std::fs::remove_file(&grp_path);
}

#[test]
fn t9_element_inspect_pick_and_floating_dialogs_utm() {
    use havex_app::panels::element_inspect::show_element_inspect_dialogs;
    use havex_app::state::InspectedElementKind;

    let mut state = AppState::new();
    setup_top_down_utm_scene(&mut state);

    let seg_a = Vec3::new(UTM_E + 40.0, UTM_N + 60.0, 110.0);
    let seg_b = Vec3::new(UTM_E + 160.0, UTM_N + 60.0, 130.0);
    let _layer_id = add_cad_layer_with_vertex_and_segment(
        &mut state,
        "CAD_INSPECT",
        Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 100.0),
        seg_a,
        seg_b,
    );

    let mid = Vec3::new(UTM_E + 100.0, UTM_N + 60.0, 120.0);
    let (vw, vh) = (800.0, 600.0);
    let (sx, sy) = state.project_world_to_screen(mid, vw, vh).unwrap();

    let picked = state
        .pick_element_at_screen(f64::from(sx), f64::from(sy), vw, vh, true, true)
        .unwrap();
    assert!(picked, "should pick CAD polyline at screen midpoint");
    assert!(state.element_inspect.show_details_window);
    assert!(state.element_inspect.show_statistics_window);

    let el = state.element_inspect.selected.as_ref().unwrap();
    assert_eq!(el.kind, InspectedElementKind::Line);
    assert_eq!(el.layer_name, "CAD_INSPECT");
    assert_eq!(el.vertices.len(), 2);
    assert!(
        state
            .feedback_entries()
            .iter()
            .any(|e| e.message.contains("Object:LINES") && e.message.contains("Layer:CAD_INSPECT")),
        "picking element must log MineScape-style summary to Feedback"
    );

    // Render both floating dialogs headless without panic
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                EguiVec2::new(1280.0, 720.0),
            )),
            ..Default::default()
        },
        |ui| {
            show_element_inspect_dialogs(ui.ctx(), &mut state);
        },
    );
    out.textures_delta.clear();
}

#[test]
fn t11_feedback_console_select_copy_ctrl_c_and_context_menu() {
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    state.log_info("Loaded surface TOPO_PIT8");
    state.log_result("ΔZ = +12.345 m");

    let run_frame = |ctx: &egui::Context,
                     state: &mut AppState,
                     time: f64,
                     events: Vec<egui::Event>|
     -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, EguiVec2::new(800.0, 300.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    show_feedback_panel(ui, state);
                });
            },
        );
        out.textures_delta.clear();
        out
    };

    // Frame 1: initial layout so TextEdit state is registered.
    let _ = run_frame(&ctx, &mut state, 0.0, vec![]);

    // Select a specific substring ("TOPO_PIT8") in the Feedback TextEdit and focus it.
    let text_id = egui::Id::unique("havex_feedback_console_text");
    let (display_text, _) = state.feedback.visible_display_buffer();
    let needle = "TOPO_PIT8";
    let byte_start = display_text.find(needle).unwrap();
    let char_start = display_text[..byte_start].chars().count();
    let char_end = char_start + needle.chars().count();

    let mut edit_state = egui::TextEdit::load_state(&ctx, text_id).unwrap_or_default();
    edit_state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(char_start),
            egui::text::CCursor::new(char_end),
        )));
    edit_state.store(&ctx, text_id);
    ctx.memory_mut(|m| m.request_focus(text_id));

    // Frame 2: Ctrl+C (`Event::Copy`) copies only the selected substring; typing does not mutate.
    let out = run_frame(
        &ctx,
        &mut state,
        0.016,
        vec![egui::Event::Copy, egui::Event::Text("MUTATE".to_string())],
    );
    let copied_ctrl_c: Vec<String> = out
        .platform_output
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        copied_ctrl_c,
        vec![needle.to_string()],
        "Ctrl+C must copy selected text from Feedback console"
    );
    assert!(
        !state.feedback.visible_display_buffer().0.contains("MUTATE"),
        "Feedback console must remain read-only"
    );

    // Frame 3: Right-click inside console area opens context menu with Copy / Select All / Copy All.
    let click_pos = Pos2::new(120.0, 90.0);
    let _ = run_frame(
        &ctx,
        &mut state,
        0.032,
        vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Secondary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    // Frame 4: Context menu renders; find "Copy" button rect and click it.
    let out_menu = run_frame(&ctx, &mut state, 0.048, vec![]);
    let menu_texts = collect_rendered_texts(&out_menu.shapes);
    assert!(
        menu_texts.iter().any(|t| t == "Copy") && menu_texts.iter().any(|t| t == "Select All"),
        "right-click context menu must show Copy and Select All, got: {menu_texts:?}"
    );
}
