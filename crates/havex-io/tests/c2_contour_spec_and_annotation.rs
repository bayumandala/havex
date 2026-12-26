#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_domain::{
    AnnotationPlacement, ContourDataSourceKind, ContourDomainEntrySpec, ContourSpec,
    ElementAnnotation, FormSpecEnvelope, FormSpecPayload, SPEC_FORM_CONTOUR,
    SPEC_SUBCATEGORY_GRAPHICS,
};
use havex_geom::{ContourLevelSpec, ContourSmoothing, Polyline3D, Vec3};
use havex_io::{
    create_empty_hvxgrp_file, inspect_hvxgrp_file, load_form_spec_from_project,
    read_hvxgrp_layer_by_name, save_form_spec_to_project, upsert_layers_into_hvxgrp,
    CadEntityStyle, HvxGrpLayerInput, LayerConflictPolicy, RawImportData, SafeWriteOptions,
};

#[test]
fn element_annotation_roundtrips_in_hvxgrp_and_keeps_legacy_compat() {
    // Legacy CadEntityStyle JSON without `annotation` field must deserialize with `annotation: None`.
    let legacy_json = r#"{"color":[1.0,0.0,0.0,1.0],"lineweight_mm":0.25,"linetype_name":null,"linetype":null,"linetype_scale":null}"#;
    let parsed: CadEntityStyle = serde_json::from_str(legacy_json).unwrap();
    assert!(parsed.annotation.is_none());

    // Round-trip via .hvxgrp container.
    let tmp = std::env::temp_dir().join("havex_test_c2_annotation.hvxgrp");
    let _ = std::fs::remove_file(&tmp);
    let safe_opts = SafeWriteOptions {
        backup_dir: None,
        max_backups: 2,
        expected_fingerprint: None,
    };
    create_empty_hvxgrp_file(&tmp, [500_000.0, 9_800_000.0, 0.0], &safe_opts).unwrap();

    let mut raw = RawImportData::default();
    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(500_000.0, 9_800_000.0, 120.0),
            Vec3::new(500_100.0, 9_800_000.0, 120.0),
        ],
        closed: false,
        layer: "CONTOUR".to_string(),
        string_id: None,
    });
    let ann = ElementAnnotation {
        text: "120".to_string(),
        placement: AnnotationPlacement::Above,
        offset: 1.2,
        spacing_m: 80.0,
        font_size: 12.0,
        orient_along_line: true,
    };
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([1.0, 0.72, 0.22, 1.0]),
        lineweight_mm: Some(0.4),
        annotation: Some(ann.clone()),
        ..Default::default()
    }));

    upsert_layers_into_hvxgrp(
        &tmp,
        &[HvxGrpLayerInput {
            name: "CONTOUR".to_string(),
            data: raw,
            source_file: None,
            source_sha256: None,
        }],
        LayerConflictPolicy::Overwrite,
        &safe_opts,
    )
    .unwrap();

    let idx = inspect_hvxgrp_file(&tmp).unwrap();
    let loaded = read_hvxgrp_layer_by_name(&tmp, &idx, "CONTOUR").unwrap();
    assert_eq!(loaded.strings.polylines.len(), 1);
    let loaded_ann = loaded.polyline_styles[0]
        .as_ref()
        .and_then(|s| s.annotation.as_ref())
        .expect("annotation must persist in .hvxgrp");
    assert_eq!(loaded_ann, &ann);

    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn contour_spec_roundtrips_under_specs_graphics_contour() {
    let tmp_root = std::env::temp_dir().join("havex_test_c2_contour_spec_proj");
    let _ = std::fs::remove_dir_all(&tmp_root);
    std::fs::create_dir_all(&tmp_root).unwrap();

    let spec = ContourSpec {
        source_kind: ContourDataSourceKind::Layer,
        source_layer_names: vec!["TOPO_STR".to_string()],
        trim_max_edge_enabled: true,
        trim_max_edge_length: 75.0,
        trim_edge_3d: false,
        trim_preserve_breaklines: true,
        output_group_name: Some("design_a".to_string()),
        output_layer_name: "CONT_5M".to_string(),
        append: true,
        use_intervals: false,
        interval: None,
        annotation_frequency: 5,
        custom_levels: vec![ContourLevelSpec {
            elevation: 125.0,
            label: Some("RL125".to_string()),
        }],
        smoothing: ContourSmoothing::Default,
        annotation_placement: AnnotationPlacement::Below,
        annotation_offset: -1.0,
        domain_entries: vec![
            ContourDomainEntrySpec {
                layer_name: "PIT_BND".to_string(),
                polygon_label: "P1".to_string(),
                inclusive: true,
            },
            ContourDomainEntrySpec {
                layer_name: "PIT_BND".to_string(),
                polygon_label: "SUMP".to_string(),
                inclusive: false,
            },
        ],
        z_min: Some(100.0),
        z_max: Some(200.0),
        ..Default::default()
    };

    let env = FormSpecEnvelope::new(
        "pit_contour_5m",
        "2026-12-26T18:30:00Z",
        FormSpecPayload::Contour(spec.clone()),
    );
    let saved = save_form_spec_to_project(&tmp_root, &env).unwrap();
    assert!(
        saved.ends_with("specs\\graphics\\contour\\pit_contour_5m.hvxspec")
            || saved.ends_with("specs/graphics/contour/pit_contour_5m.hvxspec")
    );

    let loaded = load_form_spec_from_project(
        &tmp_root,
        SPEC_SUBCATEGORY_GRAPHICS,
        SPEC_FORM_CONTOUR,
        "pit_contour_5m",
    )
    .unwrap();
    assert_eq!(loaded.payload, FormSpecPayload::Contour(spec));

    let _ = std::fs::remove_dir_all(&tmp_root);
}
