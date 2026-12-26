#![allow(clippy::unwrap_used)]

use havex_domain::{
    FilterCriterionOp, FormSpecEnvelope, FormSpecPayload, SelectionFilterSpec, SelectionSetEntry,
    SelectionSetSpec, SPEC_FORM_SELECTION_FILTER, SPEC_FORM_SELECTION_SET,
    SPEC_SUBCATEGORY_SELECTION,
};
use havex_geom::{Polyline3D, TextAnnotation, TextKind, Vec3};
use havex_io::{
    inspect_hvxgrp_file, list_form_specs, list_spec_forms, list_spec_subcategories,
    load_form_spec_from_project, read_hvxgrp_layer_by_name, save_form_spec_to_project,
    upsert_layers_into_hvxgrp, EntityMetadata, HvxGrpLayerInput, LayerConflictPolicy,
    RawImportData, SafeWriteOptions, HVXGRP_SCHEMA_VERSION,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("havex_sel1_{tag}_{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_utm_raw_with_entities() -> RawImportData {
    let e0 = 500_125.5;
    let n0 = 9_800_450.25;

    let mut raw = RawImportData::default();
    raw.points.push(Vec3::new(e0, n0, 110.0), "SURVEY");
    raw.points
        .push(Vec3::new(e0 + 10.0, n0 + 5.0, 112.5), "SURVEY");
    raw.point_colors = vec![None, None];
    raw.point_markers = vec![None, None];

    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(e0, n0, 110.0),
            Vec3::new(e0 + 50.0, n0, 110.0),
            Vec3::new(e0 + 50.0, n0 + 40.0, 108.0),
        ],
        closed: false,
        layer: "CREST".to_string(),
        string_id: Some("C_01".to_string()),
    });
    raw.polyline_styles = vec![None];

    raw.mesh.push_triangle(
        Vec3::new(e0, n0, 100.0),
        Vec3::new(e0 + 10.0, n0, 100.0),
        Vec3::new(e0, n0 + 10.0, 101.0),
        "TIN",
    );
    raw.mesh_triangle_colors = vec![None];

    raw.texts.push(TextAnnotation {
        position: Vec3::new(e0 + 5.0, n0 + 5.0, 115.0),
        text: "BM-01".to_string(),
        height: 2.5,
        rotation_deg: 0.0,
        layer: "LABEL".to_string(),
        kind: TextKind::Text,
    });

    raw.ensure_entity_ids();
    raw
}

#[test]
fn hvxgrp_v2_entity_metadata_roundtrip_and_backward_compat() {
    let dir = temp_test_dir("hvxgrp_meta");
    let grp_path = dir.join("pit_selection.hvxgrp");
    let safe_opts = SafeWriteOptions::default();

    // 1. Layer WITH sparse metadata on point, polyline, triangle, and text.
    let mut raw_with_meta = sample_utm_raw_with_entities();
    let pt0_id = raw_with_meta.entity_ids.point_ids[0];
    let poly0_id = raw_with_meta.entity_ids.polyline_ids[0];
    let tri0_id = raw_with_meta.entity_ids.mesh_triangle_ids[0];
    let txt0_id = raw_with_meta.entity_ids.text_ids[0];

    let mut custom = BTreeMap::new();
    custom.insert("Bench".to_string(), "P110".to_string());
    custom.insert("Seam".to_string(), "S3A".to_string());

    raw_with_meta.set_entity_metadata(
        pt0_id,
        Some(EntityMetadata {
            name: Some("BM_NORTH".to_string()),
            group: Some("CONTROL".to_string()),
            custom: BTreeMap::new(),
        }),
    );
    raw_with_meta.set_entity_metadata(
        poly0_id,
        Some(EntityMetadata {
            name: Some("CREST_MAIN".to_string()),
            group: Some("PIT_08".to_string()),
            custom: custom.clone(),
        }),
    );
    raw_with_meta.set_entity_metadata(
        tri0_id,
        Some(EntityMetadata {
            name: None,
            group: Some("FLOOR".to_string()),
            custom: BTreeMap::new(),
        }),
    );
    raw_with_meta.set_entity_metadata(
        txt0_id,
        Some(EntityMetadata {
            name: Some("LBL_BM01".to_string()),
            group: None,
            custom: BTreeMap::new(),
        }),
    );

    // 2. Layer WITHOUT any metadata (verifies backward-compatible empty omission).
    let raw_no_meta = sample_utm_raw_with_entities();

    let inputs = vec![
        HvxGrpLayerInput {
            name: "WITH_META".to_string(),
            data: raw_with_meta,
            source_file: None,
            source_sha256: None,
        },
        HvxGrpLayerInput {
            name: "NO_META".to_string(),
            data: raw_no_meta,
            source_file: None,
            source_sha256: None,
        },
    ];

    let (index, _, _) = upsert_layers_into_hvxgrp(
        &grp_path,
        &inputs,
        LayerConflictPolicy::Overwrite,
        &safe_opts,
    )
    .unwrap();
    assert_eq!(index.schema_version, HVXGRP_SCHEMA_VERSION);

    let reloaded_idx = inspect_hvxgrp_file(&grp_path).unwrap();
    let loaded_with = read_hvxgrp_layer_by_name(&grp_path, &reloaded_idx, "WITH_META").unwrap();
    let loaded_without = read_hvxgrp_layer_by_name(&grp_path, &reloaded_idx, "NO_META").unwrap();

    assert_eq!(loaded_with.entity_metadata.len(), 4);
    assert_eq!(
        loaded_with
            .entity_metadata(pt0_id)
            .and_then(|m| m.name.as_deref()),
        Some("BM_NORTH")
    );
    assert_eq!(
        loaded_with
            .entity_metadata(pt0_id)
            .and_then(|m| m.group.as_deref()),
        Some("CONTROL")
    );
    let poly_meta = loaded_with.entity_metadata(poly0_id).unwrap();
    assert_eq!(poly_meta.name.as_deref(), Some("CREST_MAIN"));
    assert_eq!(poly_meta.group.as_deref(), Some("PIT_08"));
    assert_eq!(poly_meta.custom, custom);
    assert_eq!(
        loaded_with
            .entity_metadata(tri0_id)
            .and_then(|m| m.group.as_deref()),
        Some("FLOOR")
    );
    assert_eq!(
        loaded_with
            .entity_metadata(txt0_id)
            .and_then(|m| m.name.as_deref()),
        Some("LBL_BM01")
    );

    assert!(loaded_without.entity_metadata.is_empty());

    // 3. Merge policy preserves and remaps metadata onto newly assigned entity IDs.
    let mut extra = sample_utm_raw_with_entities();
    let extra_poly_id = extra.entity_ids.polyline_ids[0];
    extra.set_entity_metadata(
        extra_poly_id,
        Some(EntityMetadata {
            name: Some("MERGED_CREST".to_string()),
            group: Some("PIT_09".to_string()),
            custom: BTreeMap::new(),
        }),
    );
    let merge_input = vec![HvxGrpLayerInput {
        name: "WITH_META".to_string(),
        data: extra,
        source_file: None,
        source_sha256: None,
    }];
    let (merged_idx, _, _) = upsert_layers_into_hvxgrp(
        &grp_path,
        &merge_input,
        LayerConflictPolicy::Merge,
        &safe_opts,
    )
    .unwrap();
    let merged_layer = read_hvxgrp_layer_by_name(&grp_path, &merged_idx, "WITH_META").unwrap();
    assert_eq!(merged_layer.strings.polylines.len(), 2);
    let second_poly_id = merged_layer.entity_ids.polyline_ids[1];
    assert_ne!(second_poly_id, poly0_id);
    assert_eq!(
        merged_layer
            .entity_metadata(second_poly_id)
            .and_then(|m| m.name.as_deref()),
        Some("MERGED_CREST")
    );
    assert_eq!(
        merged_layer
            .entity_metadata(poly0_id)
            .and_then(|m| m.name.as_deref()),
        Some("CREST_MAIN")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn entity_metadata_auto_cleanup_on_empty_and_delete_by_id() {
    let mut raw = sample_utm_raw_with_entities();
    let pt_id = raw.entity_ids.point_ids[0];
    let poly_id = raw.entity_ids.polyline_ids[0];
    let tri_id = raw.entity_ids.mesh_triangle_ids[0];
    let txt_id = raw.entity_ids.text_ids[0];

    for (id, tag) in [
        (pt_id, "PT"),
        (poly_id, "POLY"),
        (tri_id, "TRI"),
        (txt_id, "TXT"),
    ] {
        raw.set_entity_metadata(
            id,
            Some(EntityMetadata {
                name: Some(tag.to_string()),
                group: None,
                custom: BTreeMap::new(),
            }),
        );
    }
    assert_eq!(raw.entity_metadata.len(), 4);

    // Setting an empty metadata entry automatically removes the key.
    raw.set_entity_metadata(
        pt_id,
        Some(EntityMetadata {
            name: Some(String::new()),
            group: None,
            custom: BTreeMap::new(),
        }),
    );
    assert!(!raw.entity_metadata.contains_key(&pt_id));
    assert_eq!(raw.entity_metadata.len(), 3);

    // Re-attach point metadata, then delete every entity kind by ID and verify metadata cleanup.
    raw.set_entity_metadata(
        pt_id,
        Some(EntityMetadata {
            name: Some("PT_AGAIN".to_string()),
            group: None,
            custom: BTreeMap::new(),
        }),
    );
    assert!(raw.delete_point_by_id(pt_id));
    assert!(!raw.entity_metadata.contains_key(&pt_id));

    assert!(raw.delete_polyline_by_id(poly_id));
    assert!(!raw.entity_metadata.contains_key(&poly_id));

    assert!(raw.delete_mesh_triangle_by_id(tri_id));
    assert!(!raw.entity_metadata.contains_key(&tri_id));

    assert!(raw.delete_text_by_id(txt_id));
    assert!(!raw.entity_metadata.contains_key(&txt_id));

    assert!(raw.entity_metadata.is_empty());
}

#[test]
fn selection_filter_and_selection_set_hvxspec_roundtrip() {
    let project_root = temp_test_dir("spec_selection");

    // 1. SelectionFilterSpec round-trip under specs/selection/selection_filter/.
    let filter_spec = SelectionFilterSpec {
        object_enabled: true,
        object_op: FilterCriterionOp::Add,
        object_kinds: vec!["Line".to_string(), "Polygon".to_string()],
        color_enabled: true,
        color_op: FilterCriterionOp::Remove,
        color_rgba: Some([1.0, 0.25, 0.0, 1.0]),
        linetype_enabled: true,
        linetype_op: FilterCriterionOp::Add,
        linetype_name: Some("DASHED".to_string()),
        lineweight_enabled: true,
        lineweight_op: FilterCriterionOp::Add,
        lineweight_mm: Some(0.35),
        marker_enabled: false,
        marker_op: FilterCriterionOp::Add,
        marker_style: None,
        layer_enabled: true,
        layer_op: FilterCriterionOp::Add,
        layer_wildcard: "PIT_*_CREST".to_string(),
        name_enabled: true,
        name_op: FilterCriterionOp::Add,
        name_pattern: "CREST_*".to_string(),
        group_enabled: true,
        group_op: FilterCriterionOp::Remove,
        group_pattern: "TEMP_*".to_string(),
        metadata_enabled: true,
        metadata_op: FilterCriterionOp::Add,
        metadata_key: "Seam".to_string(),
        metadata_pattern: "S3?".to_string(),
    };

    let filter_env = FormSpecEnvelope::new(
        "pit08_crest_filter",
        "2026-12-25T12:00:00Z",
        FormSpecPayload::SelectionFilter(filter_spec.clone()),
    );
    assert_eq!(filter_env.subcategory, SPEC_SUBCATEGORY_SELECTION);
    assert_eq!(filter_env.form, SPEC_FORM_SELECTION_FILTER);

    let saved_filter_path = save_form_spec_to_project(&project_root, &filter_env).unwrap();
    assert!(saved_filter_path.ends_with(
        PathBuf::from("specs")
            .join("selection")
            .join("selection_filter")
            .join("pit08_crest_filter.hvxspec")
    ));

    let loaded_filter = load_form_spec_from_project(
        &project_root,
        SPEC_SUBCATEGORY_SELECTION,
        SPEC_FORM_SELECTION_FILTER,
        "pit08_crest_filter",
    )
    .unwrap();
    assert_eq!(loaded_filter, filter_env);

    // 2. SelectionSetSpec round-trip under specs/selection/selection_set/.
    let set_spec = SelectionSetSpec {
        entries: vec![
            SelectionSetEntry {
                layer_name: "PIT_08_CREST".to_string(),
                kind: "Line".to_string(),
                entity_id: 42,
            },
            SelectionSetEntry {
                layer_name: "SURVEY_PTS".to_string(),
                kind: "Point".to_string(),
                entity_id: 109,
            },
        ],
    };
    let set_env = FormSpecEnvelope::new(
        "north_wall_selection",
        "2026-12-25T12:05:00Z",
        FormSpecPayload::SelectionSet(set_spec),
    );
    assert_eq!(set_env.subcategory, SPEC_SUBCATEGORY_SELECTION);
    assert_eq!(set_env.form, SPEC_FORM_SELECTION_SET);

    let saved_set_path = save_form_spec_to_project(&project_root, &set_env).unwrap();
    assert!(saved_set_path.ends_with(
        PathBuf::from("specs")
            .join("selection")
            .join("selection_set")
            .join("north_wall_selection.hvxspec")
    ));

    let loaded_set = load_form_spec_from_project(
        &project_root,
        SPEC_SUBCATEGORY_SELECTION,
        SPEC_FORM_SELECTION_SET,
        "north_wall_selection",
    )
    .unwrap();
    assert_eq!(loaded_set, set_env);

    // 3. Listing helpers discover both forms cleanly.
    assert_eq!(
        list_spec_subcategories(&project_root).unwrap(),
        vec![SPEC_SUBCATEGORY_SELECTION.to_string()]
    );
    assert_eq!(
        list_spec_forms(&project_root, SPEC_SUBCATEGORY_SELECTION).unwrap(),
        vec![
            SPEC_FORM_SELECTION_FILTER.to_string(),
            SPEC_FORM_SELECTION_SET.to_string(),
        ]
    );
    assert_eq!(
        list_form_specs(
            &project_root,
            SPEC_SUBCATEGORY_SELECTION,
            SPEC_FORM_SELECTION_FILTER
        )
        .unwrap(),
        vec!["pit08_crest_filter".to_string()]
    );
    assert_eq!(
        list_form_specs(
            &project_root,
            SPEC_SUBCATEGORY_SELECTION,
            SPEC_FORM_SELECTION_SET
        )
        .unwrap(),
        vec!["north_wall_selection".to_string()]
    );

    let _ = std::fs::remove_dir_all(&project_root);
}
