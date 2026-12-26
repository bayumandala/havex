#![allow(clippy::unwrap_used, clippy::expect_used)]

use egui::{Pos2, Rect, Vec2 as EguiVec2};
use egui_dock::DockState;
use havex_app::app::PanelTab;
use havex_app::panels::ribbon::show_ribbon;
use havex_app::panels::volume_dialog::show_volume_setup_dialog;
use havex_app::panels::volume_panel::show_volume_panel;
use havex_app::state::{
    AppState, RibbonTab, SrSeamRowState, VolumeBoundaryEntry, VolumeCalcTab, VolumeSetupTab,
};
use havex_geom::{BoundaryPolygon, ElevationSlice, RawTriangleMesh, TinMesh, Vec2, Vec3};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

fn build_flat_tin(e0: f64, n0: f64, size: f64, z: f64, layer: &str) -> TinMesh {
    let raw = RawTriangleMesh {
        vertices: vec![
            Vec3::new(e0, n0, z),
            Vec3::new(e0 + size, n0, z),
            Vec3::new(e0 + size, n0 + size, z),
            Vec3::new(e0, n0 + size, z),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        layers: vec![layer.to_string(), layer.to_string()],
    };
    TinMesh::from_raw_mesh(&raw, 1e-6, 1e-10).unwrap()
}

fn rect_boundary(e0: f64, n0: f64, w: f64, h: f64) -> BoundaryPolygon {
    BoundaryPolygon {
        exterior: vec![
            Vec2::new(e0, n0),
            Vec2::new(e0 + w, n0),
            Vec2::new(e0 + w, n0 + h),
            Vec2::new(e0, n0 + h),
        ],
        holes: Vec::new(),
    }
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

fn find_text_center(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Option<Pos2> {
    fn visit(shape: &egui::Shape, needle: &str) -> Option<Pos2> {
        match shape {
            egui::Shape::Text(t) => {
                if t.galley.text().trim() == needle {
                    let size = t.galley.size();
                    Some(Pos2::new(t.pos.x + size.x * 0.5, t.pos.y + size.y * 0.5))
                } else {
                    None
                }
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| visit(s, needle)),
            _ => None,
        }
    }
    shapes.iter().find_map(|cs| visit(&cs.shape, needle))
}

fn click_events(pos: Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn wait_for_worker_idle(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.worker.is_busy() && Instant::now() < deadline {
        state.poll_worker(16.0 / 9.0);
        std::thread::sleep(Duration::from_millis(5));
    }
    state.poll_worker(16.0 / 9.0);
    assert!(!state.worker.is_busy(), "worker did not finish in time");
}

fn unique_temp_csv(prefix: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("havex_v3_{prefix}_{nanos}.csv"))
}

#[test]
fn ribbon_volume_sr_opens_floating_setup_dialog_and_renders_all_tabs() {
    let mut state = AppState::new();
    state.active_ribbon_tab = RibbonTab::Analyse;
    assert!(!state.volume.setup_dialog_open);

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(1280.0, 720.0));

    // Pass 1 (2 frames so egui finishes initial layout sizing) & locate "Volume & SR" button.
    let mut action = havex_app::panels::ribbon::RibbonAction::default();
    let mut vol_pos = None;
    for frame in 0..2 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.05 + frame as f64 * 0.05),
                ..Default::default()
            },
            |ui| {
                egui::Panel::top("ribbon_top").show(ui, |ui| {
                    action = show_ribbon(ui, &mut state);
                });
            },
        );
        out.textures_delta.clear();
        vol_pos = find_text_center(&out.shapes, "Volume\n& SR")
            .or_else(|| find_text_center(&out.shapes, "Volume"));
    }
    let vol_pos = vol_pos.expect("Volume & SR ribbon button should render in Analyse > Calculate");

    // Pass 2: click the ribbon button.
    let mut out2 = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.2),
            events: click_events(vol_pos),
            ..Default::default()
        },
        |ui| {
            egui::Panel::top("ribbon_top").show(ui, |ui| {
                action = show_ribbon(ui, &mut state);
            });
        },
    );
    out2.textures_delta.clear();
    assert!(
        state.volume.setup_dialog_open,
        "clicking Volume & SR must open floating setup dialog"
    );
    assert!(action.open_volume_setup);
    assert_eq!(action.focus_panel, Some(PanelTab::VolumeSr));

    // Render the floating dialog across all modes and sub-tabs without panic.
    let mut dock_state = DockState::new(vec![PanelTab::Viewport3D(1)]);
    state.volume.spec_missing_layer_warnings = vec!["Missing surface 'old_topo'".to_string()];
    state.volume.elevation_breakdown_enabled = true;
    state.volume.elevation_slices = vec![
        ElevationSlice {
            label: "P120".to_string(),
            min_z: 110.0,
            max_z: 120.0,
        },
        ElevationSlice {
            label: "P110".to_string(),
            min_z: 100.0,
            max_z: 110.0,
        },
    ];

    // Warmup frame so egui::Window finishes initial sizing.
    let mut warmup = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.25),
            ..Default::default()
        },
        |ui| {
            show_volume_setup_dialog(ui.ctx(), &mut state, &mut dock_state);
        },
    );
    warmup.textures_delta.clear();

    let mut t = 0.3;
    for mode in [
        VolumeCalcTab::CutFill,
        VolumeCalcTab::MultiSeamSr,
        VolumeCalcTab::Overdig,
    ] {
        state.volume.active_tab = mode;
        for sub_tab in [VolumeSetupTab::Setup, VolumeSetupTab::Options] {
            state.volume.setup_tab = sub_tab;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(t),
                    ..Default::default()
                },
                |ui| {
                    show_volume_setup_dialog(ui.ctx(), &mut state, &mut dock_state);
                },
            );
            out.textures_delta.clear();
            let texts = collect_rendered_texts(&out.shapes);
            assert!(
                texts.iter().any(|s| s.contains("Volume & SR Setup")),
                "floating window title must render"
            );
            t += 0.1;
        }
    }
}

#[test]
fn volume_setup_dialog_apply_keeps_open_and_ok_closes_while_dispatching() {
    let mut state = AppState::new();
    let top_id = state
        .add_surface_tin(
            "Topo",
            build_flat_tin(UTM_E, UTM_N, 100.0, 120.0, "TOPO"),
            None,
        )
        .unwrap();
    let bot_id = state
        .add_surface_tin(
            "PitBase",
            build_flat_tin(UTM_E, UTM_N, 100.0, 100.0, "BASE"),
            None,
        )
        .unwrap();
    state.volume.active_tab = VolumeCalcTab::CutFill;
    state.volume.cut_fill_top_id = Some(top_id);
    state.volume.cut_fill_bottom_id = Some(bot_id);
    state.volume.setup_dialog_open = true;

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(1280.0, 720.0));
    let mut dock_state = DockState::new(vec![PanelTab::Viewport3D(1)]);

    // Warmup frames so egui::Window sizes itself, then locate "Apply" button.
    let mut apply_pos = None;
    for frame in 0..2 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.05 + frame as f64 * 0.05),
                ..Default::default()
            },
            |ui| {
                show_volume_setup_dialog(ui.ctx(), &mut state, &mut dock_state);
            },
        );
        out.textures_delta.clear();
        apply_pos = find_text_center(&out.shapes, "Apply");
    }
    let apply_pos = apply_pos.expect("Apply button must render");

    // Frame 2: click "Apply".
    let mut out2 = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.2),
            events: click_events(apply_pos),
            ..Default::default()
        },
        |ui| {
            show_volume_setup_dialog(ui.ctx(), &mut state, &mut dock_state);
        },
    );
    out2.textures_delta.clear();
    assert!(
        state.volume.setup_dialog_open,
        "Apply must keep floating setup window open"
    );
    assert!(
        dock_state.find_tab(&PanelTab::VolumeSr).is_some(),
        "Apply must open/focus PanelTab::VolumeSr"
    );
    wait_for_worker_idle(&mut state);
    assert!(
        state.volume.last_cut_fill.is_some(),
        "Apply must dispatch and complete Cut/Fill job"
    );

    // Frame 3: locate "OK" button now that worker is idle.
    let mut out3 = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.3),
            ..Default::default()
        },
        |ui| {
            show_volume_setup_dialog(ui.ctx(), &mut state, &mut dock_state);
        },
    );
    out3.textures_delta.clear();
    let ok_pos = find_text_center(&out3.shapes, "OK").expect("OK button must render");

    // Frame 4: click "OK".
    let mut out4 = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.4),
            events: click_events(ok_pos),
            ..Default::default()
        },
        |ui| {
            show_volume_setup_dialog(ui.ctx(), &mut state, &mut dock_state);
        },
    );
    out4.textures_delta.clear();
    assert!(
        !state.volume.setup_dialog_open,
        "OK must close floating setup window after dispatching"
    );
    wait_for_worker_idle(&mut state);
    assert!(state.last_error.is_none());
}

#[test]
fn worker_elevation_breakdown_cut_fill_and_multi_seam_sr_render_and_export_csv() {
    let mut state = AppState::new();
    // 100m x 100m area = 10,000 m^2.
    // Topo = 120m, PitBase = 100m -> total cut = 200,000 BCM.
    // Seam A: Roof = 110m, Floor = 105m (thickness 5m inside lower bench [100, 110], zero in upper bench [110, 120]).
    let topo_id = state
        .add_surface_tin(
            "Topo",
            build_flat_tin(UTM_E, UTM_N, 100.0, 120.0, "TOPO"),
            None,
        )
        .unwrap();
    let base_id = state
        .add_surface_tin(
            "PitBase",
            build_flat_tin(UTM_E, UTM_N, 100.0, 100.0, "BASE"),
            None,
        )
        .unwrap();
    let roof_id = state
        .add_surface_tin(
            "SeamA_Roof",
            build_flat_tin(UTM_E, UTM_N, 100.0, 110.0, "ROOF"),
            None,
        )
        .unwrap();
    let floor_id = state
        .add_surface_tin(
            "SeamA_Floor",
            build_flat_tin(UTM_E, UTM_N, 100.0, 105.0, "FLOOR"),
            None,
        )
        .unwrap();

    state.volume.elevation_breakdown_enabled = true;
    state.volume.elevation_slices = vec![
        ElevationSlice {
            label: "P120".to_string(),
            min_z: 110.0,
            max_z: 120.0,
        },
        ElevationSlice {
            label: "P110".to_string(),
            min_z: 100.0,
            max_z: 110.0,
        },
    ];

    // 1. Multi-boundary Cut/Fill elevation breakdown (2 half-blocks -> tests subtotals & total).
    state.volume.active_tab = VolumeCalcTab::CutFill;
    state.volume.cut_fill_top_id = Some(topo_id.clone());
    state.volume.cut_fill_bottom_id = Some(base_id.clone());
    state.volume.cut_fill_boundaries.enabled = true;
    state.volume.cut_fill_boundaries.entries = vec![
        VolumeBoundaryEntry {
            boundary_layer_id: "box".to_string(),
            feature_id: 1,
            name: "BLK_W".to_string(),
            custom_polygon: Some(rect_boundary(UTM_E, UTM_N, 50.0, 100.0)),
        },
        VolumeBoundaryEntry {
            boundary_layer_id: "box".to_string(),
            feature_id: 2,
            name: "BLK_E".to_string(),
            custom_polygon: Some(rect_boundary(UTM_E + 50.0, UTM_N, 50.0, 100.0)),
        },
    ];

    state.dispatch_cut_fill().unwrap();
    wait_for_worker_idle(&mut state);
    let cf = state.volume.last_cut_fill.as_ref().unwrap();
    assert_eq!(cf.rows.len(), 4, "2 boundaries x 2 benches = 4 flat rows");
    assert_eq!(cf.rows[0].bench_label.as_deref(), Some("P120"));
    assert_eq!(cf.rows[1].bench_label.as_deref(), Some("P110"));
    assert!(
        (cf.result.cut_volume_bcm - 200_000.0).abs() < 1e-6,
        "expected 200,000 BCM total cut, got {}",
        cf.result.cut_volume_bcm
    );

    // Render Cut/Fill flat table in Volume dock panel.
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(1280.0, 720.0));
    let mut out_cf = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.1),
            ..Default::default()
        },
        |ui| {
            show_volume_panel(ui, &mut state);
        },
    );
    out_cf.textures_delta.clear();
    let cf_texts = collect_rendered_texts(&out_cf.shapes);
    assert!(cf_texts.iter().any(|t| t == "P120"));
    assert!(cf_texts.iter().any(|t| t == "P110"));
    assert!(cf_texts.iter().any(|t| t == "Subtotal"));
    assert!(cf_texts.iter().any(|t| t == "TOTAL"));

    // Export Cut/Fill CSV and verify elevation headers.
    let cf_csv_path = unique_temp_csv("cut_fill");
    state.export_volume_report_csv(&cf_csv_path).unwrap();
    let cf_csv = std::fs::read_to_string(&cf_csv_path).unwrap();
    let _ = std::fs::remove_file(&cf_csv_path);
    let cf_header = cf_csv.lines().next().unwrap_or("");
    assert!(
        cf_header.contains("bench_label,min_z,max_z"),
        "Cut/Fill CSV header must include bench_label,min_z,max_z; got: {cf_header}"
    );
    assert!(cf_csv.contains("P120") && cf_csv.contains("P110"));

    // 2. Global Multi-Seam SR elevation breakdown: upper bench has 0 coal -> SR = None -> "N/A".
    state.volume.active_tab = VolumeCalcTab::MultiSeamSr;
    state.volume.sr_topo_id = Some(topo_id);
    state.volume.sr_pit_base_id = Some(base_id);
    state.volume.sr_boundaries.enabled = false;
    state.volume.sr_boundaries.entries.clear();
    state.volume.sr_seams = vec![SrSeamRowState {
        name: "SeamA".to_string(),
        roof_layer_id: Some(roof_id),
        floor_layer_id: Some(floor_id),
        sg: 1.3,
        recovery: 1.0,
        cot_m: 0.3,
    }];

    state.dispatch_multi_seam_sr().unwrap();
    wait_for_worker_idle(&mut state);
    let sr = state.volume.last_multi_seam.as_ref().unwrap();
    assert_eq!(sr.rows.len(), 2);
    assert_eq!(sr.rows[0].name, "ALL");
    assert_eq!(sr.rows[0].bench_label.as_deref(), Some("P120"));
    assert!(
        sr.rows[0].result.stripping_ratio.is_none(),
        "upper bench [110, 120] has no coal so SR must be None"
    );
    assert_eq!(sr.rows[1].bench_label.as_deref(), Some("P110"));
    assert!(
        sr.rows[1].result.stripping_ratio.is_some(),
        "lower bench [100, 110] contains SeamA so SR must be Some"
    );

    // Render Multi-Seam SR flat table + per-seam flat table and verify "N/A" appears.
    let mut out_sr = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.2),
            ..Default::default()
        },
        |ui| {
            show_volume_panel(ui, &mut state);
        },
    );
    out_sr.textures_delta.clear();
    let sr_texts = collect_rendered_texts(&out_sr.shapes);
    assert!(sr_texts.iter().any(|t| t == "P120"));
    assert!(sr_texts.iter().any(|t| t == "N/A"));
    assert!(sr_texts.iter().any(|t| t == "SeamA"));
    assert!(sr_texts.iter().any(|t| t == "TOTAL"));

    // Export Multi-Seam SR CSV and verify flat table headers + N/A.
    let sr_csv_path = unique_temp_csv("multi_seam_sr");
    state.export_volume_report_csv(&sr_csv_path).unwrap();
    let sr_csv = std::fs::read_to_string(&sr_csv_path).unwrap();
    let _ = std::fs::remove_file(&sr_csv_path);
    let sr_header = sr_csv.lines().next().unwrap_or("");
    assert!(
        sr_header.contains("bench_label,min_z,max_z"),
        "Multi-Seam SR CSV header must include bench_label,min_z,max_z; got: {sr_header}"
    );
    assert!(
        sr_csv.contains("N/A"),
        "Multi-Seam SR CSV must render None SR as N/A"
    );
}
