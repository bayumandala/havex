#![allow(clippy::unwrap_used, clippy::expect_used)]

use egui::{Pos2, Rect, Vec2 as EguiVec2};
use havex_app::panels::spec_dialog::{
    open_load_spec_dialog, open_save_spec_dialog, show_load_form_spec_dialog,
    show_populate_benches_dialog, show_save_form_spec_dialog,
};
use havex_app::state::{
    AppState, FeedbackLevel, SpecLoadDialogMode, SrSeamRowState, VolumeBoundaryEntry, VolumeCalcTab,
};
use havex_domain::{
    BenchDirection, BenchNameReference, PopulateBenchPreset, SPEC_FORM_MULTI_SEAM_SR,
    SPEC_FORM_VOLUME_CUT_FILL, SPEC_SUBCATEGORY_CALCULATE,
};
use havex_geom::{
    BoundaryFeature, BoundaryPolygon, ElevationSlice, RawTriangleMesh, TinMesh, Vec2, Vec3,
};
use havex_io::{load_form_spec_from_project, RawImportData};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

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

fn add_boundary_layer(state: &mut AppState, layer_name: &str, feature_labels: &[&str]) -> String {
    let features: Vec<BoundaryFeature> = feature_labels
        .iter()
        .enumerate()
        .map(|(i, lbl)| {
            let x0 = UTM_E + (i as f64) * 50.0;
            let polygon = BoundaryPolygon {
                exterior: vec![
                    Vec2::new(x0, UTM_N),
                    Vec2::new(x0 + 40.0, UTM_N),
                    Vec2::new(x0 + 40.0, UTM_N + 40.0),
                    Vec2::new(x0, UTM_N + 40.0),
                ],
                holes: Vec::new(),
            };
            let aabb = polygon.aabb().unwrap();
            let area_2d = polygon.area_2d();
            BoundaryFeature {
                id: (i + 1) as u32,
                label: (*lbl).to_string(),
                source_layer: layer_name.to_string(),
                polygon,
                aabb,
                area_2d,
                exterior_z: Vec::new(),
                holes_z: Vec::new(),
            }
        })
        .collect();
    state
        .add_cad_layer(
            "BLOCKS",
            layer_name,
            RawImportData::default(),
            features,
            None,
            None,
        )
        .unwrap()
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

fn make_temp_project_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("havex_v4_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn populate_dialog_live_preview_replace_and_append() {
    let mut state = AppState::new();
    state.volume.elevation_slices = vec![ElevationSlice {
        label: "OLD".to_string(),
        min_z: 0.0,
        max_z: 10.0,
    }];
    state.volume.populate_dialog.open = true;
    state.volume.populate_dialog.preset = PopulateBenchPreset {
        start_elevation: 30.0,
        end_elevation: -10.0,
        bench_height: 5.0,
        direction: BenchDirection::Down,
        name_reference: BenchNameReference::Top,
        positive_prefix: "P".to_string(),
        negative_prefix: "M".to_string(),
        zero_padding: 3,
    };

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(1024.0, 768.0));

    // Warmup frames so egui::Window sizes itself and renders preview + buttons.
    let mut replace_pos = None;
    let mut rendered_texts = Vec::new();
    for frame in 0..2 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.05 + frame as f64 * 0.05),
                ..Default::default()
            },
            |ui| {
                show_populate_benches_dialog(ui.ctx(), &mut state);
            },
        );
        out.textures_delta.clear();
        rendered_texts = collect_rendered_texts(&out.shapes);
        replace_pos = find_text_center(&out.shapes, "Replace Table");
    }

    // 30..-10 at 5m = 8 benches (> 5 -> shows first 3, "...", last 2).
    assert!(rendered_texts
        .iter()
        .any(|t| t.contains("Total benches: 8")));
    assert!(rendered_texts.iter().any(|t| t == "..."));
    let replace_pos = replace_pos.expect("Replace Table button must render");

    // Click "Replace Table".
    let mut out_rep = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.2),
            events: click_events(replace_pos),
            ..Default::default()
        },
        |ui| {
            show_populate_benches_dialog(ui.ctx(), &mut state);
        },
    );
    out_rep.textures_delta.clear();

    assert!(!state.volume.populate_dialog.open);
    assert!(state.volume.elevation_breakdown_enabled);
    assert_eq!(state.volume.elevation_slices.len(), 8);
    assert_eq!(state.volume.elevation_slices[0].label, "P030");
    assert_eq!(state.volume.elevation_slices[7].label, "M005");

    // Reopen and append 2 more benches (-10..-20 at 5m).
    state.volume.populate_dialog.open = true;
    state.volume.populate_dialog.preset.start_elevation = -10.0;
    state.volume.populate_dialog.preset.end_elevation = -20.0;

    let mut append_pos = None;
    for frame in 0..2 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.3 + frame as f64 * 0.05),
                ..Default::default()
            },
            |ui| {
                show_populate_benches_dialog(ui.ctx(), &mut state);
            },
        );
        out.textures_delta.clear();
        append_pos = find_text_center(&out.shapes, "Append to Table");
    }
    let append_pos = append_pos.expect("Append to Table button must render");

    let mut out_app = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.45),
            events: click_events(append_pos),
            ..Default::default()
        },
        |ui| {
            show_populate_benches_dialog(ui.ctx(), &mut state);
        },
    );
    out_app.textures_delta.clear();

    assert!(!state.volume.populate_dialog.open);
    assert_eq!(state.volume.elevation_slices.len(), 10);
    assert_eq!(state.volume.elevation_slices[8].label, "M010");
    assert_eq!(state.volume.elevation_slices[9].label, "M015");
}

#[test]
fn save_and_load_form_spec_roundtrip_cut_fill_and_multi_seam_sr() {
    let project_dir = make_temp_project_dir("roundtrip");
    let mut state = AppState::new();
    state.project_dir = Some(project_dir.clone());

    let topo_id = state
        .add_surface_tin(
            "Topo_Dec26",
            build_flat_tin(UTM_E, UTM_N, 100.0, 120.0, "TOPO"),
            None,
        )
        .unwrap();
    let base_id = state
        .add_surface_tin(
            "Pit_Design",
            build_flat_tin(UTM_E, UTM_N, 100.0, 100.0, "BASE"),
            None,
        )
        .unwrap();
    let roof_id = state
        .add_surface_tin(
            "Seam1_Roof",
            build_flat_tin(UTM_E, UTM_N, 100.0, 112.0, "ROOF"),
            None,
        )
        .unwrap();
    let floor_id = state
        .add_surface_tin(
            "Seam1_Floor",
            build_flat_tin(UTM_E, UTM_N, 100.0, 108.0, "FLOOR"),
            None,
        )
        .unwrap();
    let bnd_id = add_boundary_layer(&mut state, "Master_Blocks", &["BLK_A", "BLK_B"]);

    // 1. Save Cut/Fill spec.
    state.volume.active_tab = VolumeCalcTab::CutFill;
    state.volume.cut_fill_top_id = Some(topo_id.clone());
    state.volume.cut_fill_bottom_id = Some(base_id.clone());
    state.volume.cut_fill_boundaries.enabled = true;
    state.volume.cut_fill_boundaries.entries = vec![VolumeBoundaryEntry {
        boundary_layer_id: bnd_id.clone(),
        feature_id: 1,
        name: "BLK_A".to_string(),
        custom_polygon: None,
    }];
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
    state.volume.populate_preset.bench_height = 10.0;

    let cf_path = state.save_active_form_spec_to_project("pit8_cf").unwrap();
    assert!(cf_path.is_file());

    // 2. Save Multi-Seam SR spec.
    state.volume.active_tab = VolumeCalcTab::MultiSeamSr;
    state.volume.sr_topo_id = Some(topo_id);
    state.volume.sr_pit_base_id = Some(base_id);
    state.volume.sr_seams = vec![SrSeamRowState {
        name: "S1".to_string(),
        roof_layer_id: Some(roof_id),
        floor_layer_id: Some(floor_id),
        sg: 1.32,
        recovery: 0.95,
        cot_m: 0.4,
    }];
    state.volume.sr_boundaries.enabled = true;
    state.volume.sr_boundaries.entries = vec![VolumeBoundaryEntry {
        boundary_layer_id: bnd_id,
        feature_id: 2,
        name: "BLK_B".to_string(),
        custom_polygon: None,
    }];
    let sr_path = state.save_active_form_spec_to_project("pit8_sr").unwrap();
    assert!(sr_path.is_file());

    // 3. Reload into a fresh AppState with different runtime UUIDs & mixed-case surface name to test case-insensitive match.
    let mut state2 = AppState::new();
    state2.project_dir = Some(project_dir.clone());
    let topo2 = state2
        .add_surface_tin(
            "topo_dec26",
            build_flat_tin(UTM_E, UTM_N, 100.0, 120.0, "TOPO"),
            None,
        )
        .unwrap();
    let base2 = state2
        .add_surface_tin(
            "Pit_Design",
            build_flat_tin(UTM_E, UTM_N, 100.0, 100.0, "BASE"),
            None,
        )
        .unwrap();
    let roof2 = state2
        .add_surface_tin(
            "Seam1_Roof",
            build_flat_tin(UTM_E, UTM_N, 100.0, 112.0, "ROOF"),
            None,
        )
        .unwrap();
    let floor2 = state2
        .add_surface_tin(
            "seam1_floor",
            build_flat_tin(UTM_E, UTM_N, 100.0, 108.0, "FLOOR"),
            None,
        )
        .unwrap();
    let bnd2 = add_boundary_layer(&mut state2, "master_blocks", &["blk_a", "BLK_B"]);

    // Load Cut/Fill spec.
    state2.volume.active_tab = VolumeCalcTab::CutFill;
    let env_cf = load_form_spec_from_project(
        &project_dir,
        SPEC_SUBCATEGORY_CALCULATE,
        SPEC_FORM_VOLUME_CUT_FILL,
        "pit8_cf",
    )
    .unwrap();
    state2.apply_form_spec(env_cf, Some(cf_path)).unwrap();
    assert_eq!(
        state2.volume.cut_fill_top_id.as_deref(),
        Some(topo2.as_str())
    );
    assert_eq!(
        state2.volume.cut_fill_bottom_id.as_deref(),
        Some(base2.as_str())
    );
    assert!(state2.volume.cut_fill_boundaries.enabled);
    assert_eq!(state2.volume.cut_fill_boundaries.entries.len(), 1);
    assert_eq!(
        state2.volume.cut_fill_boundaries.entries[0].boundary_layer_id,
        bnd2
    );
    assert!(state2.volume.elevation_breakdown_enabled);
    assert_eq!(state2.volume.elevation_slices.len(), 2);
    assert!((state2.volume.populate_preset.bench_height - 10.0).abs() < 1e-12);
    assert!(state2.volume.spec_missing_layer_warnings.is_empty());

    // Load Multi-Seam SR spec.
    state2.volume.active_tab = VolumeCalcTab::MultiSeamSr;
    let env_sr = load_form_spec_from_project(
        &project_dir,
        SPEC_SUBCATEGORY_CALCULATE,
        SPEC_FORM_MULTI_SEAM_SR,
        "pit8_sr",
    )
    .unwrap();
    state2.apply_form_spec(env_sr, Some(sr_path)).unwrap();
    assert_eq!(state2.volume.sr_topo_id.as_deref(), Some(topo2.as_str()));
    assert_eq!(
        state2.volume.sr_pit_base_id.as_deref(),
        Some(base2.as_str())
    );
    assert_eq!(state2.volume.sr_seams.len(), 1);
    assert_eq!(
        state2.volume.sr_seams[0].roof_layer_id.as_deref(),
        Some(roof2.as_str())
    );
    assert_eq!(
        state2.volume.sr_seams[0].floor_layer_id.as_deref(),
        Some(floor2.as_str())
    );
    assert!((state2.volume.sr_seams[0].sg - 1.32).abs() < 1e-12);
    assert!((state2.volume.sr_seams[0].recovery - 0.95).abs() < 1e-12);
    assert!((state2.volume.sr_seams[0].cot_m - 0.4).abs() < 1e-12);
    assert_eq!(state2.volume.active_spec_name.as_deref(), Some("pit8_sr"));
    assert!(state2.volume.spec_missing_layer_warnings.is_empty());

    let _ = std::fs::remove_dir_all(&project_dir);
}

#[test]
fn load_spec_missing_layer_warns_and_copy_benches_preserves_active_inputs() {
    let mut state = AppState::new();
    let topo_id = state
        .add_surface_tin(
            "Topo_Present",
            build_flat_tin(UTM_E, UTM_N, 100.0, 120.0, "TOPO"),
            None,
        )
        .unwrap();
    let missing_id = state
        .add_surface_tin(
            "Pit_Missing",
            build_flat_tin(UTM_E, UTM_N, 100.0, 100.0, "BASE"),
            None,
        )
        .unwrap();

    state.volume.active_tab = VolumeCalcTab::CutFill;
    state.volume.cut_fill_top_id = Some(topo_id);
    state.volume.cut_fill_bottom_id = Some(missing_id);
    state.volume.elevation_breakdown_enabled = true;
    state.volume.elevation_slices = vec![ElevationSlice {
        label: "P120".to_string(),
        min_z: 110.0,
        max_z: 120.0,
    }];
    let cf_envelope = state.build_active_form_spec("cf_with_benches");

    // 1. Load into a state where "Pit_Missing" does NOT exist.
    let mut state_missing = AppState::new();
    let topo2 = state_missing
        .add_surface_tin(
            "Topo_Present",
            build_flat_tin(UTM_E, UTM_N, 100.0, 120.0, "TOPO"),
            None,
        )
        .unwrap();
    state_missing.volume.active_tab = VolumeCalcTab::CutFill;
    state_missing
        .apply_form_spec(cf_envelope.clone(), None)
        .unwrap();

    assert_eq!(
        state_missing.volume.cut_fill_top_id.as_deref(),
        Some(topo2.as_str())
    );
    assert!(state_missing.volume.cut_fill_bottom_id.is_none());
    assert_eq!(state_missing.volume.elevation_slices.len(), 1);
    assert_eq!(state_missing.volume.spec_missing_layer_warnings.len(), 1);
    assert!(
        state_missing.volume.spec_missing_layer_warnings[0].contains("Pit_Missing"),
        "warning must identify missing surface"
    );
    assert!(
        state_missing
            .feedback_entries()
            .iter()
            .any(|e| e.level == FeedbackLevel::Warn && e.message.contains("Pit_Missing")),
        "missing surface must log a WARN entry to Feedback Console"
    );

    // 2. Full-load with mismatched form while in Multi-Seam SR must fail without mutating state.
    let mut state_sr = AppState::new();
    let sr_topo = state_sr
        .add_surface_tin(
            "SR_Topo",
            build_flat_tin(UTM_E, UTM_N, 100.0, 120.0, "TOPO"),
            None,
        )
        .unwrap();
    let sr_base = state_sr
        .add_surface_tin(
            "SR_Base",
            build_flat_tin(UTM_E, UTM_N, 100.0, 100.0, "BASE"),
            None,
        )
        .unwrap();
    state_sr.volume.active_tab = VolumeCalcTab::MultiSeamSr;
    state_sr.volume.sr_topo_id = Some(sr_topo.clone());
    state_sr.volume.sr_pit_base_id = Some(sr_base.clone());
    state_sr.volume.sr_seams = vec![SrSeamRowState {
        name: "KeepSeam".to_string(),
        roof_layer_id: None,
        floor_layer_id: None,
        sg: 1.3,
        recovery: 1.0,
        cot_m: 0.3,
    }];

    let err = state_sr
        .apply_form_spec(cf_envelope.clone(), None)
        .expect_err("mismatched form must be rejected");
    assert!(err.contains("Form mismatch"));
    assert_eq!(
        state_sr.volume.sr_topo_id.as_deref(),
        Some(sr_topo.as_str())
    );
    assert_eq!(state_sr.volume.sr_seams.len(), 1);
    assert!(state_sr.volume.elevation_slices.is_empty());

    // 3. Copy Benches from volume_cut_fill spec into Multi-Seam SR preserves active inputs.
    let copied = state_sr.copy_benches_from_spec(&cf_envelope).unwrap();
    assert_eq!(copied, 1);
    assert_eq!(state_sr.volume.elevation_slices.len(), 1);
    assert_eq!(state_sr.volume.elevation_slices[0].label, "P120");
    assert!(state_sr.volume.elevation_breakdown_enabled);
    assert_eq!(
        state_sr.volume.sr_topo_id.as_deref(),
        Some(sr_topo.as_str())
    );
    assert_eq!(
        state_sr.volume.sr_pit_base_id.as_deref(),
        Some(sr_base.as_str())
    );
    assert_eq!(state_sr.volume.sr_seams.len(), 1);
    assert_eq!(state_sr.volume.sr_seams[0].name, "KeepSeam");
}

#[test]
fn load_and_save_spec_dialogs_render_headlessly_without_panic() {
    let project_dir = make_temp_project_dir("dialogs_ui");
    let mut state = AppState::new();
    state.project_dir = Some(project_dir.clone());
    state.volume.active_tab = VolumeCalcTab::CutFill;
    let _ = state.save_active_form_spec_to_project("baseline").unwrap();

    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(1024.0, 768.0));

    // Render Load Form Specification (LoadFull + CopyBenches + Advanced open)
    for mode in [
        SpecLoadDialogMode::LoadFull,
        SpecLoadDialogMode::CopyBenches,
    ] {
        open_load_spec_dialog(&mut state, mode);
        state.volume.spec_load_dialog.advanced_open = true;
        for frame in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(0.1 + frame as f64 * 0.05),
                    ..Default::default()
                },
                |ui| {
                    show_load_form_spec_dialog(ui.ctx(), &mut state);
                },
            );
            out.textures_delta.clear();
            if frame == 1 {
                let texts = collect_rendered_texts(&out.shapes);
                assert!(texts.iter().any(|t| t == "Advanced"));
                assert!(texts.iter().any(|t| t == "Browse..."));
            }
        }
    }

    // Render Save Form Specification
    open_save_spec_dialog(&mut state);
    for frame in 0..2 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.4 + frame as f64 * 0.05),
                ..Default::default()
            },
            |ui| {
                show_save_form_spec_dialog(ui.ctx(), &mut state);
            },
        );
        out.textures_delta.clear();
        if frame == 1 {
            let texts = collect_rendered_texts(&out.shapes);
            assert!(texts.iter().any(|t| t.contains("Save Form Specification")));
        }
    }

    let _ = std::fs::remove_dir_all(&project_dir);
}
