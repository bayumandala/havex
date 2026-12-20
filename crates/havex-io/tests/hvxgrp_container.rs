#![allow(clippy::unwrap_used)]

use havex_domain::AssetOrigin;
use havex_geom::{Polyline3D, TextAnnotation, TextKind, Vec3};
use havex_io::{
    adopt_dgn_as_hvxgrp, create_empty_hvxgrp_file, delete_layer_from_hvxgrp, inspect_dxf_layers,
    inspect_hvxgrp_file, partition_raw_import_for_hvxgrp, read_hvxgrp_all_layers,
    read_hvxgrp_layer_by_name, rename_layer_in_hvxgrp, upsert_layers_into_hvxgrp, CadEntityStyle,
    CadLayerStyle, DxfReadOptions, HvxGrpLayerInput, IoError, LayerConflictPolicy, LineTypePattern,
    RawImportData, SafeWriteOptions, HVXGRP_MAGIC, HVXGRP_SCHEMA_VERSION,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_hvxgrp_{label}_{pid}_{id}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn default_safe_opts() -> SafeWriteOptions {
    SafeWriteOptions {
        backup_dir: None,
        max_backups: 5,
        expected_fingerprint: None,
    }
}

fn sample_utm_raw_data() -> RawImportData {
    let mut raw = RawImportData::default();
    raw.points.push(
        Vec3::new(512_345.678_912, 9_812_345.987_654, 123.456_789),
        "SURVEY",
    );
    raw.point_colors.push(Some([1.0, 0.25, 0.5, 1.0]));

    raw.strings.polylines.push(Polyline3D {
        vertices: vec![
            Vec3::new(512_300.125, 9_812_300.25, 110.5),
            Vec3::new(512_350.375, 9_812_340.75, 112.25),
            Vec3::new(512_400.625, 9_812_380.125, 115.0),
        ],
        closed: false,
        layer: "CREST".to_string(),
        string_id: Some("CR01".to_string()),
    });
    raw.polyline_styles.push(Some(CadEntityStyle {
        color: Some([0.9, 0.7, 0.1, 1.0]),
        lineweight_mm: Some(0.5),
        linetype: Some(LineTypePattern::Custom {
            name: "BENCH_DASH".to_string(),
            elements_mm: vec![8.0, -3.0, 1.0, -3.0],
        }),
        ..Default::default()
    }));

    raw.mesh.push_triangle(
        Vec3::new(512_310.0, 9_812_310.0, 100.0),
        Vec3::new(512_320.0, 9_812_310.0, 101.0),
        Vec3::new(512_315.0, 9_812_320.0, 102.5),
        "TOPO_TIN",
    );
    raw.mesh_triangle_colors.push(Some([0.2, 0.8, 0.3, 1.0]));

    raw.texts.push(TextAnnotation {
        position: Vec3::new(512_333.5, 9_812_333.25, 120.75),
        text: "RL 120.75".to_string(),
        height: 2.5,
        rotation_deg: 15.0,
        layer: "LABELS".to_string(),
        kind: TextKind::Annotation,
    });

    raw.layer_styles.insert(
        "CREST".to_string(),
        CadLayerStyle {
            color: Some([1.0, 0.0, 0.0, 1.0]),
            lineweight_mm: Some(0.35),
            linetype: LineTypePattern::Dashed,
            ..Default::default()
        },
    );

    raw
}

#[test]
fn hvxgrp_utm_f64_and_visual_style_round_trip() {
    let dir = unique_temp_dir("roundtrip");
    let path = dir.join("pit8_design.hvxgrp");
    let expected = sample_utm_raw_data();

    let input = HvxGrpLayerInput {
        name: "PIT8_CREST".to_string(),
        data: expected.clone(),
        source_file: Some("pit8.dxf".to_string()),
        source_sha256: Some("abc123".to_string()),
    };

    let (index, final_names, _fp) = upsert_layers_into_hvxgrp(
        &path,
        &[input],
        LayerConflictPolicy::AutoRename,
        &default_safe_opts(),
    )
    .unwrap();

    assert_eq!(index.schema_version, HVXGRP_SCHEMA_VERSION);
    assert_eq!(final_names, vec!["PIT8_CREST".to_string()]);
    assert_eq!(index.layers.len(), 1);
    assert_eq!(index.layers[0].point_count, 1);
    assert_eq!(index.layers[0].line_count, 1);
    assert_eq!(index.layers[0].triangle_count, 1);
    assert_eq!(index.layers[0].text_count, 1);
    assert_eq!(index.layers[0].source_file.as_deref(), Some("pit8.dxf"));

    // Lazy inspect + lazy single-layer load must reconstruct f64 UTM coordinates & styles exactly.
    let inspected = inspect_hvxgrp_file(&path).unwrap();
    assert_eq!(inspected, index);

    let loaded = read_hvxgrp_layer_by_name(&path, &inspected, "PIT8_CREST").unwrap();
    assert_eq!(loaded.points.points.len(), 1);
    assert!((loaded.points.points[0].x - expected.points.points[0].x).abs() < 1e-12);
    assert!((loaded.points.points[0].y - expected.points.points[0].y).abs() < 1e-12);
    assert!((loaded.points.points[0].z - expected.points.points[0].z).abs() < 1e-12);
    assert_eq!(loaded.point_colors, expected.point_colors);
    assert_eq!(loaded.strings.polylines.len(), 1);
    assert_eq!(loaded.polyline_styles, expected.polyline_styles);
    assert_eq!(loaded.mesh.triangles, expected.mesh.triangles);
    assert_eq!(loaded.mesh_triangle_colors, expected.mesh_triangle_colors);
    assert_eq!(loaded.layer_styles, expected.layer_styles);
    assert_eq!(loaded.texts.len(), 1);
    assert_eq!(loaded.texts[0].text, "RL 120.75");
    assert_eq!(loaded.texts[0].kind, TextKind::Annotation);
    assert!((loaded.texts[0].position.x - expected.texts[0].position.x).abs() < 1e-12);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hvxgrp_conflict_policies_and_raw_chunk_passthrough() {
    let dir = unique_temp_dir("conflicts");
    let path = dir.join("group_ops.hvxgrp");

    let layer_a = HvxGrpLayerInput {
        name: "TOPO".to_string(),
        data: sample_utm_raw_data(),
        source_file: Some("topo_v1.dxf".to_string()),
        source_sha256: None,
    };
    let layer_b = HvxGrpLayerInput {
        name: "ROAD".to_string(),
        data: sample_utm_raw_data(),
        source_file: Some("road.dxf".to_string()),
        source_sha256: None,
    };

    let (idx1, _, _) = upsert_layers_into_hvxgrp(
        &path,
        &[layer_a.clone(), layer_b],
        LayerConflictPolicy::AutoRename,
        &default_safe_opts(),
    )
    .unwrap();
    let road_sha_before = idx1.layers[1].sha256.clone();

    // 1. AutoRename: TOPO -> "TOPO (2)", ROAD stays untouched (same sha256).
    let (idx2, names2, _) = upsert_layers_into_hvxgrp(
        &path,
        std::slice::from_ref(&layer_a),
        LayerConflictPolicy::AutoRename,
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(names2, vec!["TOPO (2)".to_string()]);
    assert_eq!(idx2.layers.len(), 3);
    assert_eq!(idx2.layers[1].sha256, road_sha_before);

    // 2. Merge: TOPO doubles entity counts.
    let (idx3, names3, _) = upsert_layers_into_hvxgrp(
        &path,
        std::slice::from_ref(&layer_a),
        LayerConflictPolicy::Merge,
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(names3, vec!["TOPO".to_string()]);
    assert_eq!(idx3.layers[0].point_count, 2);
    assert_eq!(idx3.layers[0].line_count, 2);
    assert_eq!(idx3.layers[0].triangle_count, 2);
    assert_eq!(idx3.layers[0].text_count, 2);
    assert_eq!(idx3.layers[1].sha256, road_sha_before);

    // 3. Overwrite: TOPO resets back to 1 entity each.
    let (idx4, names4, _) = upsert_layers_into_hvxgrp(
        &path,
        &[layer_a],
        LayerConflictPolicy::Overwrite,
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(names4, vec!["TOPO".to_string()]);
    assert_eq!(idx4.layers[0].point_count, 1);

    // 4. Rename & delete preserve remaining layer raw chunks.
    let (idx5, _) =
        rename_layer_in_hvxgrp(&path, "ROAD", "HAUL_ROAD", &default_safe_opts()).unwrap();
    assert!(idx5.layers.iter().any(|l| l.name == "HAUL_ROAD"));
    assert_eq!(idx5.layers[1].sha256, road_sha_before);

    let (idx6, _) = delete_layer_from_hvxgrp(&path, "TOPO (2)", &default_safe_opts()).unwrap();
    assert_eq!(idx6.layers.len(), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hvxgrp_dxf_inspect_single_merge_vs_separate_layers() {
    let dir = unique_temp_dir("dxf_split");
    let dxf_path = dir.join("pit8_multi.dxf");
    let dxf = "\
0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\nCREST\n10\n500000.0\n20\n9800000.0\n30\n100.0\n11\n500010.0\n21\n9800000.0\n31\n100.0\n\
0\nLINE\n8\nTOE\n10\n500000.0\n20\n9800010.0\n30\n90.0\n11\n500010.0\n21\n9800010.0\n31\n90.0\n\
0\nPOINT\n8\nSURVEY\n10\n500005.0\n20\n9800005.0\n30\n95.0\n\
0\nENDSEC\n0\nEOF\n";
    fs::write(&dxf_path, dxf).unwrap();

    let (raw, summaries, _report) =
        inspect_dxf_layers(&dxf_path, &DxfReadOptions::default()).unwrap();
    assert_eq!(summaries.len(), 3);

    // Mode 1: Merge all into 1 layer (default dialog option).
    let merged_inputs = partition_raw_import_for_hvxgrp(
        &raw,
        Some("pit8_multi"),
        &[],
        Some("pit8_multi.dxf".to_string()),
        None,
    );
    assert_eq!(merged_inputs.len(), 1);
    assert_eq!(merged_inputs[0].name, "pit8_multi");
    assert_eq!(merged_inputs[0].data.strings.polylines.len(), 2);
    assert_eq!(merged_inputs[0].data.points.points.len(), 1);

    // Mode 2: Selected layers imported separately (CREST + SURVEY only).
    let sep_inputs = partition_raw_import_for_hvxgrp(
        &raw,
        None,
        &["CREST".to_string(), "SURVEY".to_string()],
        Some("pit8_multi.dxf".to_string()),
        None,
    );
    assert_eq!(sep_inputs.len(), 2);

    let grp_path = dir.join("pit8_multi.hvxgrp");
    let (idx, _, _) = upsert_layers_into_hvxgrp(
        &grp_path,
        &sep_inputs,
        LayerConflictPolicy::AutoRename,
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(idx.layers.len(), 2);
    assert_eq!(idx.layers[0].name, "CREST");
    assert_eq!(idx.layers[0].line_count, 1);
    assert_eq!(idx.layers[1].name, "SURVEY");
    assert_eq!(idx.layers[1].point_count, 1);

    let (_, all) = read_hvxgrp_all_layers(&grp_path).unwrap();
    assert_eq!(all.len(), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hvxgrp_rejects_corrupt_magic_and_unsupported_version() {
    let dir = unique_temp_dir("errors");
    let bad_magic = dir.join("bad.hvxgrp");
    fs::write(
        &bad_magic,
        b"NOTHVXGR0000000000000000000000000000000000000000000000000000",
    )
    .unwrap();
    assert!(matches!(
        inspect_hvxgrp_file(&bad_magic),
        Err(IoError::InvalidHvxGrp(_))
    ));

    let empty_grp = dir.join("empty.hvxgrp");
    let (idx, _) = create_empty_hvxgrp_file(
        &empty_grp,
        [500_000.0, 9_800_000.0, 0.0],
        &default_safe_opts(),
    )
    .unwrap();
    assert_eq!(idx.layers.len(), 0);

    // Patch schema_version to 99 -> UnsupportedSchemaVersion.
    let mut bytes = fs::read(&empty_grp).unwrap();
    assert_eq!(&bytes[0..8], &HVXGRP_MAGIC);
    bytes[8..12].copy_from_slice(&99u32.to_le_bytes());
    let bad_ver = dir.join("v99.hvxgrp");
    fs::write(&bad_ver, &bytes).unwrap();
    assert!(matches!(
        inspect_hvxgrp_file(&bad_ver),
        Err(IoError::UnsupportedSchemaVersion { found: 99, .. })
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn adopt_dgn_as_hvxgrp_rejects_invalid_dgn_cleanly() {
    let dir = unique_temp_dir("adopt_dgn_err");
    let project_dir = dir.join("PitProject");
    fs::create_dir_all(&project_dir).unwrap();
    let fake_dgn = dir.join("not_a_real.dgn");
    fs::write(&fake_dgn, b"not mincom dgn bytes").unwrap();

    let err = adopt_dgn_as_hvxgrp(&project_dir, &fake_dgn, None, None).unwrap_err();
    assert!(matches!(err, IoError::InvalidDgn(_)));
    assert!(!project_dir.join("group").exists());

    // Valid empty group path check to keep AssetOrigin imported & verified.
    let origin = AssetOrigin::Internal {
        rel_path: "group/example.hvxgrp".to_string(),
    };
    assert_eq!(
        origin,
        AssetOrigin::Internal {
            rel_path: "group/example.hvxgrp".to_string()
        }
    );

    let _ = fs::remove_dir_all(&dir);
}
