#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_app::state::AppState;
use havex_domain::{AnnotationPlacement, ContourDataSourceKind, ElementAnnotation};
use havex_geom::{build_cdt, Polyline3D, Vec3};
use havex_io::{extract_boundary_features_with_mode, BoundaryHoleMode, RawImportData};
use std::time::{Duration, Instant};

fn wait_for_worker(state: &mut AppState) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.worker.is_busy() && Instant::now() < deadline {
        state.poll_worker(16.0 / 9.0);
        std::thread::sleep(Duration::from_millis(10));
    }
    state.poll_worker(16.0 / 9.0);
    assert!(!state.worker.is_busy(), "worker job timed out");
}

#[test]
fn generate_contours_from_surface_with_inclusive_exclusive_domain_and_annotations() {
    let mut state = AppState::default();

    // Sloped plane z = x on [0, 100]^2
    let mut pts = Vec::new();
    for iy in 0..=10 {
        for ix in 0..=10 {
            pts.push(Vec3::new(
                (ix * 10) as f64,
                (iy * 10) as f64,
                (ix * 10) as f64,
            ));
        }
    }
    let tin = build_cdt(&pts, &[], 1e-6).unwrap();
    let surf_id = state.add_surface_tin("TOPO", tin, None).unwrap();

    // Build Inclusive [20..80, 10..90] and Exclusive [30..70, 40..60] polygons in a CAD layer
    let mut bnd_raw = RawImportData::default();
    bnd_raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(20.0, 10.0, 0.0),
            Vec3::new(80.0, 10.0, 0.0),
            Vec3::new(80.0, 90.0, 0.0),
            Vec3::new(20.0, 90.0, 0.0),
        ],
        closed: true,
        layer: "PIT_BND".to_string(),
        string_id: Some("INC_1".to_string()),
    });
    bnd_raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(30.0, 40.0, 0.0),
            Vec3::new(70.0, 40.0, 0.0),
            Vec3::new(70.0, 60.0, 0.0),
            Vec3::new(30.0, 60.0, 0.0),
        ],
        closed: true,
        layer: "PIT_BND".to_string(),
        string_id: Some("EXC_1".to_string()),
    });
    let features =
        extract_boundary_features_with_mode(&bnd_raw, None, 1e-3, BoundaryHoleMode::Independent)
            .unwrap();
    assert_eq!(features.len(), 2);
    let inc_fid = features[0].id;
    let exc_fid = features[1].id;

    let bnd_id = state
        .add_cad_layer(
            "domains".to_string(),
            "PIT_BND".to_string(),
            bnd_raw,
            features,
            None,
            None,
        )
        .unwrap();

    state.open_contour_dialog();
    state.contour_gen.source_kind = ContourDataSourceKind::Surface;
    state.contour_gen.selected_surface_id = Some(surf_id);
    state.contour_gen.output_group_name = "contours".to_string();
    state.contour_gen.output_layer_name = "CONT_10M".to_string();
    state.contour_gen.use_intervals = true;
    state.contour_gen.auto_interval = false;
    state.contour_gen.interval_m = 10.0;
    state.contour_gen.annotation_frequency = 5;
    state.contour_gen.annotate_contours = true;
    state.contour_gen.annotation_placement = AnnotationPlacement::Above;
    state.contour_gen.annotation_offset = 1.0;

    state.toggle_contour_domain_entry(&bnd_id, inc_fid, true);
    state.toggle_contour_domain_entry(&bnd_id, exc_fid, false);
    assert_eq!(state.contour_gen.domain_entries.len(), 2);

    state.start_generate_contours_job(false).unwrap();
    wait_for_worker(&mut state);

    let out_layer = state
        .boundaries
        .iter()
        .find(|b| b.name == "CONT_10M")
        .expect("output contour layer must be created");
    let raw = out_layer.raw_data.as_ref().unwrap();
    assert!(!raw.strings.polylines.is_empty());
    // z=50 (major, k=5) must carry ElementAnnotation and be split into 2 segments by EXC_1
    let annotated_count = raw
        .polyline_styles
        .iter()
        .filter(|s| s.as_ref().and_then(|st| st.annotation.as_ref()).is_some())
        .count();
    assert!(
        annotated_count >= 2,
        "expected >=2 annotated major contour segments, got {annotated_count}"
    );
    assert!(state.total_annotation_count() >= annotated_count);

    // Edit ElementAnnotation on an element (Above -> Below)
    let out_layer_id = out_layer.id.clone();
    let first_eid = raw.entity_ids.polyline_ids[0];
    let updated = ElementAnnotation {
        text: "RL 50".to_string(),
        placement: AnnotationPlacement::Below,
        offset: -1.5,
        spacing_m: 50.0,
        font_size: 13.0,
        orient_along_line: false,
    };
    state
        .set_single_element_annotation(&out_layer_id, first_eid, Some(updated.clone()))
        .unwrap();
    assert_eq!(
        state.live_element_annotation(&out_layer_id, first_eid),
        Some(updated)
    );
}

#[test]
fn contour_dialog_group_selection_filters_surfaces_layers_and_domains() {
    let mut state = AppState::default();

    let pts = vec![
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(0.0, 10.0, 20.0),
    ];
    let tin_a = build_cdt(&pts, &[], 1e-6).unwrap();
    let tin_b = build_cdt(&pts, &[], 1e-6).unwrap();
    let s1 = state.add_surface_tin("TOPO_A", tin_a, None).unwrap();
    let s2 = state.add_surface_tin("DESIGN_B", tin_b, None).unwrap();
    state
        .surfaces
        .iter_mut()
        .find(|s| s.id == s1)
        .unwrap()
        .group_name = Some("grp_topo".into());
    state
        .surfaces
        .iter_mut()
        .find(|s| s.id == s2)
        .unwrap()
        .group_name = Some("grp_design".into());

    let mut poly_raw = RawImportData::default();
    poly_raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 10.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
        ],
        closed: true,
        layer: "L1".to_string(),
        string_id: Some("P1".to_string()),
    });
    let feats1 =
        extract_boundary_features_with_mode(&poly_raw, None, 1e-3, BoundaryHoleMode::Independent)
            .unwrap();
    let feats2 = feats1.clone();

    let l1 = state
        .add_cad_layer(
            "cad_a".to_string(),
            "L1".to_string(),
            poly_raw.clone(),
            feats1,
            None,
            None,
        )
        .unwrap();
    let l2 = state
        .add_cad_layer(
            "cad_b".to_string(),
            "L2".to_string(),
            poly_raw,
            feats2,
            None,
            None,
        )
        .unwrap();

    state.open_contour_dialog();
    assert_eq!(
        state.contour_surface_groups(),
        vec!["grp_design".to_string(), "grp_topo".to_string()]
    );
    state.set_contour_surface_group("grp_design".to_string());
    assert_eq!(
        state.contour_surfaces_in_selected_group(),
        vec![(s2.clone(), "DESIGN_B".to_string())]
    );
    assert_eq!(
        state.contour_gen.selected_surface_id.as_deref(),
        Some(s2.as_str())
    );

    state.set_contour_surface_group("grp_topo".to_string());
    assert_eq!(
        state.contour_surfaces_in_selected_group(),
        vec![(s1.clone(), "TOPO_A".to_string())]
    );
    assert_eq!(
        state.contour_gen.selected_surface_id.as_deref(),
        Some(s1.as_str())
    );

    state.set_contour_layer_group("cad_a".to_string());
    assert_eq!(
        state.contour_layers_in_selected_group(),
        vec![(l1.clone(), "L1".to_string())]
    );
    state.contour_gen.selected_layer_ids.push(l1.clone());

    state.set_contour_layer_group("cad_b".to_string());
    assert_eq!(
        state.contour_layers_in_selected_group(),
        vec![(l2.clone(), "L2".to_string())]
    );
    assert!(
        state.contour_gen.selected_layer_ids.is_empty(),
        "switching layer group must clear selections from previous group"
    );

    state.set_contour_domain_group("cad_b".to_string());
    assert_eq!(
        state.contour_domain_layers_in_selected_group(),
        vec![(l2.clone(), "L2".to_string())]
    );
    assert_eq!(
        state.contour_gen.domain_add_layer_id.as_deref(),
        Some(l2.as_str())
    );
}
