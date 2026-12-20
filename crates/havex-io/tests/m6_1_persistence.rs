#![allow(clippy::unwrap_used)]

use havex_domain::{
    AssetOrigin, BoundarySelection, CrsInfo, EdgeLengthMode, ExternalLinkMeta, ExternalLinkStatus,
    LayerAuditRecipe, LayerKind, LayerMeta, MultiSeamConfig, MultiSeamSrRecipe, OverdigConfig,
    OverdigRecipe, Project, ProjectMode, SanitizeConfig, SanitizeRecipe, SeamSpec,
    SectionLineConfig, TinBuildConfig, TinBuildRecipe, VolumeConfig, VolumeRecipe,
};
use havex_geom::{Aabb3, BoundaryPolygon, PointCloud, Polyline3D, StringSet, TinMesh, Vec2, Vec3};
use havex_io::{
    adopt_external_asset, compute_bytes_sha256, compute_file_fingerprint, compute_file_sha256,
    detect_project_folder, ensure_export_dir, list_project_workspace_entries, load_project,
    read_hvxbin_reader, resolve_asset_path, safe_write_bytes_with_backup, save_project,
    write_hvxbin_writer, AdoptTargetFolder, DiagnosticReport, ExportCategory, HvxGeometry,
    HvxGeometryKind, IoError, ProjectBundle, ProjectOpenKind, SafeWriteOptions, Severity,
    DEFAULT_MAX_BACKUPS, DEFAULT_ZSTD_LEVEL, FLAG_HAS_BREAKLINES, FLAG_HAS_PART_OFFSETS,
    FLAG_ZSTD_COMPRESSED, HAVEX_INTERNAL_DIR, HVXBIN_HEADER_SIZE, HVXBIN_SCHEMA_VERSION,
    MINESCAPE_PROJECT_FILE, PROJECT_BACKUPS_DIR, PROJECT_MANIFEST_FILE,
};
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_m6_1_{label}_{pid}_{seq}.havex"));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn sample_utm_tin() -> TinMesh {
    let vertices = vec![
        [UTM_E + 0.125, UTM_N + 0.25, 102.375],
        [UTM_E + 50.5, UTM_N + 0.25, 104.125],
        [UTM_E + 50.5, UTM_N + 40.75, 98.625],
        [UTM_E + 0.125, UTM_N + 40.75, 101.0],
    ];
    let triangles = vec![[0, 1, 2], [0, 2, 3]];
    let breakline_edges = vec![[0, 2], [1, 2]];
    let aabb = Aabb3::from_points(
        &vertices
            .iter()
            .copied()
            .map(Vec3::from_array)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    TinMesh {
        vertices,
        triangles,
        aabb,
        breakline_edges,
    }
}

fn sample_utm_point_cloud() -> PointCloud {
    let mut pc = PointCloud::new();
    pc.push(Vec3::new(UTM_E + 1.123456, UTM_N + 2.654321, 55.25), "TOPO");
    pc.push(
        Vec3::new(UTM_E + 123.789012, UTM_N + 456.345678, 61.875),
        "TOPO",
    );
    pc.push(Vec3::new(UTM_E + 999.5, UTM_N + 888.25, 48.0), "SPOT");
    pc
}

fn sample_utm_string_set() -> StringSet {
    StringSet {
        polylines: vec![
            Polyline3D {
                vertices: vec![
                    Vec3::new(UTM_E + 10.0, UTM_N + 20.0, 100.0),
                    Vec3::new(UTM_E + 30.25, UTM_N + 20.5, 101.5),
                    Vec3::new(UTM_E + 50.75, UTM_N + 35.125, 102.25),
                ],
                closed: false,
                layer: "CREST".to_string(),
                string_id: Some("C1".to_string()),
            },
            Polyline3D {
                vertices: vec![
                    Vec3::new(UTM_E + 12.5, UTM_N + 25.0, 90.0),
                    Vec3::new(UTM_E + 48.0, UTM_N + 38.75, 91.25),
                ],
                closed: false,
                layer: "TOE".to_string(),
                string_id: Some("T1".to_string()),
            },
        ],
    }
}

fn sample_utm_boundary_with_holes() -> BoundaryPolygon {
    BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 0.0, UTM_N + 0.0),
            Vec2::new(UTM_E + 200.0, UTM_N + 0.0),
            Vec2::new(UTM_E + 200.0, UTM_N + 150.0),
            Vec2::new(UTM_E + 0.0, UTM_N + 150.0),
        ],
        holes: vec![
            vec![
                Vec2::new(UTM_E + 20.0, UTM_N + 20.0),
                Vec2::new(UTM_E + 20.0, UTM_N + 50.0),
                Vec2::new(UTM_E + 60.0, UTM_N + 50.0),
                Vec2::new(UTM_E + 60.0, UTM_N + 20.0),
            ],
            vec![
                Vec2::new(UTM_E + 100.5, UTM_N + 80.25),
                Vec2::new(UTM_E + 100.5, UTM_N + 110.25),
                Vec2::new(UTM_E + 140.5, UTM_N + 110.25),
                Vec2::new(UTM_E + 140.5, UTM_N + 80.25),
            ],
        ],
    }
}

#[test]
fn hvxbin_roundtrip_all_four_geometry_kinds_utm_f64_exact() {
    // 1. TinMesh + breaklines
    let tin = sample_utm_tin();
    let mut buf = Vec::new();
    let hdr = write_hvxbin_writer(
        &mut buf,
        &HvxGeometry::TinMesh(tin.clone()),
        None,
        DEFAULT_ZSTD_LEVEL,
    )
    .unwrap();
    assert_eq!(hdr.schema_version, HVXBIN_SCHEMA_VERSION);
    assert_eq!(hdr.geometry_kind, HvxGeometryKind::TinMesh);
    assert_eq!(hdr.flags, FLAG_ZSTD_COMPRESSED | FLAG_HAS_BREAKLINES);
    assert_eq!(hdr.origin_offset, [UTM_E, UTM_N, 98.0]);
    assert_eq!(hdr.vertex_count, 4);
    assert_eq!(hdr.index_count, 2);
    assert_eq!(hdr.breakline_count, 2);
    assert_eq!(hdr.part_count, 0);

    let decoded = read_hvxbin_reader(&mut Cursor::new(&buf)).unwrap();
    assert_eq!(decoded.header, hdr);
    match decoded.geometry {
        HvxGeometry::TinMesh(out) => {
            assert_eq!(out.vertices, tin.vertices);
            assert_eq!(out.triangles, tin.triangles);
            assert_eq!(out.breakline_edges, tin.breakline_edges);
            assert_eq!(out.aabb, tin.aabb);
        }
        other => panic!("expected TinMesh, got {other:?}"),
    }

    // 2. PointCloud
    let cloud = sample_utm_point_cloud();
    let mut buf = Vec::new();
    let hdr = write_hvxbin_writer(
        &mut buf,
        &HvxGeometry::PointCloud(cloud.clone()),
        None,
        DEFAULT_ZSTD_LEVEL,
    )
    .unwrap();
    assert_eq!(hdr.geometry_kind, HvxGeometryKind::PointCloud);
    assert_eq!(hdr.flags, FLAG_ZSTD_COMPRESSED);
    assert_eq!(hdr.vertex_count, 3);
    assert_eq!(hdr.index_count, 0);
    assert_eq!(hdr.part_count, 0);

    let decoded = read_hvxbin_reader(&mut Cursor::new(&buf)).unwrap();
    match decoded.geometry {
        HvxGeometry::PointCloud(out) => {
            assert_eq!(out.points, cloud.points);
        }
        other => panic!("expected PointCloud, got {other:?}"),
    }

    // 3. StringSet multi-polyline
    let strings = sample_utm_string_set();
    let mut buf = Vec::new();
    let hdr = write_hvxbin_writer(
        &mut buf,
        &HvxGeometry::StringSet(strings.clone()),
        None,
        DEFAULT_ZSTD_LEVEL,
    )
    .unwrap();
    assert_eq!(hdr.geometry_kind, HvxGeometryKind::StringSet);
    assert_eq!(hdr.flags, FLAG_ZSTD_COMPRESSED | FLAG_HAS_PART_OFFSETS);
    assert_eq!(hdr.vertex_count, 5);
    assert_eq!(hdr.part_count, 3); // [0, 3, 5]

    let decoded = read_hvxbin_reader(&mut Cursor::new(&buf)).unwrap();
    match decoded.geometry {
        HvxGeometry::StringSet(out) => {
            assert_eq!(out.polylines.len(), strings.polylines.len());
            for (got, exp) in out.polylines.iter().zip(strings.polylines.iter()) {
                assert_eq!(got.vertices, exp.vertices);
            }
        }
        other => panic!("expected StringSet, got {other:?}"),
    }

    // 4. BoundaryPolygon with exterior + 2 holes
    let poly = sample_utm_boundary_with_holes();
    let mut buf = Vec::new();
    let hdr = write_hvxbin_writer(
        &mut buf,
        &HvxGeometry::BoundaryPolygon(poly.clone()),
        None,
        DEFAULT_ZSTD_LEVEL,
    )
    .unwrap();
    assert_eq!(hdr.geometry_kind, HvxGeometryKind::BoundaryPolygon);
    assert_eq!(hdr.flags, FLAG_ZSTD_COMPRESSED | FLAG_HAS_PART_OFFSETS);
    assert_eq!(hdr.vertex_count, 12);
    assert_eq!(hdr.part_count, 4); // [0, 4, 8, 12]

    let decoded = read_hvxbin_reader(&mut Cursor::new(&buf)).unwrap();
    match decoded.geometry {
        HvxGeometry::BoundaryPolygon(out) => {
            assert_eq!(out, poly);
            assert!((out.area_2d() - poly.area_2d()).abs() < 1e-9);
            // Point inside hole 1 must stay outside after round-trip.
            assert!(!out.contains_point_2d(Vec2::new(UTM_E + 35.0, UTM_N + 35.0)));
            // Point inside exterior and outside holes must remain inside.
            assert!(out.contains_point_2d(Vec2::new(UTM_E + 80.0, UTM_N + 80.0)));
        }
        other => panic!("expected BoundaryPolygon, got {other:?}"),
    }
}

#[test]
fn hvxbin_roundtrip_empty_geometries() {
    let cases = [
        HvxGeometry::TinMesh(TinMesh {
            vertices: Vec::new(),
            triangles: Vec::new(),
            aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
            breakline_edges: Vec::new(),
        }),
        HvxGeometry::PointCloud(PointCloud::new()),
        HvxGeometry::StringSet(StringSet::new()),
        HvxGeometry::BoundaryPolygon(BoundaryPolygon::default()),
    ];

    for geom in cases {
        let mut buf = Vec::new();
        let hdr = write_hvxbin_writer(&mut buf, &geom, None, DEFAULT_ZSTD_LEVEL).unwrap();
        assert_eq!(hdr.vertex_count, 0);
        let decoded = read_hvxbin_reader(&mut Cursor::new(&buf)).unwrap();
        assert_eq!(decoded.geometry, geom);
    }
}

#[test]
fn hvxbin_error_handling_corrupt_magic_version_and_zstd() {
    let tin = sample_utm_tin();
    let mut valid_bytes = Vec::new();
    write_hvxbin_writer(
        &mut valid_bytes,
        &HvxGeometry::TinMesh(tin),
        None,
        DEFAULT_ZSTD_LEVEL,
    )
    .unwrap();

    // 1. Truncated header
    let err = read_hvxbin_reader(&mut Cursor::new(&valid_bytes[..12])).unwrap_err();
    assert!(matches!(err, IoError::InvalidHvxBin(_)));

    // 2. Wrong magic
    let mut bad_magic = valid_bytes.clone();
    bad_magic[0] = b'X';
    let err = read_hvxbin_reader(&mut Cursor::new(&bad_magic)).unwrap_err();
    assert!(matches!(err, IoError::InvalidHvxBin(_)));

    // 3. Unknown schema_version
    let mut bad_ver = valid_bytes.clone();
    bad_ver[8..12].copy_from_slice(&99u32.to_le_bytes());
    let err = read_hvxbin_reader(&mut Cursor::new(&bad_ver)).unwrap_err();
    assert!(matches!(
        err,
        IoError::UnsupportedSchemaVersion {
            context: "hvxbin",
            found: 99,
            supported: 1
        }
    ));

    // 4. Invalid geometry_kind
    let mut bad_kind = valid_bytes.clone();
    bad_kind[12] = 7;
    let err = read_hvxbin_reader(&mut Cursor::new(&bad_kind)).unwrap_err();
    assert!(matches!(err, IoError::InvalidHvxBin(_)));

    // 5. Corrupt zstd stream
    let mut bad_zstd = valid_bytes.clone();
    for b in &mut bad_zstd[HVXBIN_HEADER_SIZE..] {
        *b ^= 0xFF;
    }
    let err = read_hvxbin_reader(&mut Cursor::new(&bad_zstd)).unwrap_err();
    assert!(matches!(err, IoError::InvalidHvxBin(_)));

    // 6. Truncated zstd payload
    let truncated = &valid_bytes[..HVXBIN_HEADER_SIZE + 4];
    let err = read_hvxbin_reader(&mut Cursor::new(truncated)).unwrap_err();
    assert!(matches!(err, IoError::InvalidHvxBin(_)));

    // 7. Declared vertex_count mismatch vs decompressed payload
    let mut bad_count = valid_bytes.clone();
    bad_count[41..49].copy_from_slice(&10u64.to_le_bytes());
    let err = read_hvxbin_reader(&mut Cursor::new(&bad_count)).unwrap_err();
    assert!(matches!(err, IoError::InvalidHvxBin(_)));
}

#[test]
fn project_folder_full_roundtrip_with_recipes_configs_and_diagnostics() {
    let dir = unique_temp_dir("full_roundtrip");

    let mut project = Project::new(
        "Pit North 2026-12",
        CrsInfo {
            epsg: Some(32750),
            name: "WGS 84 / UTM zone 50S".to_string(),
        },
    );
    project.project_origin = Some([UTM_E, UTM_N, 100.0]);

    let tin = sample_utm_tin();
    let cloud = sample_utm_point_cloud();
    let strings = sample_utm_string_set();
    let boundary = sample_utm_boundary_with_holes();

    let source_hash = compute_bytes_sha256(b"synthetic_topo_survey_source");
    assert_eq!(source_hash.len(), 64);

    let mut topo_layer = LayerMeta::new("01_topo", "Topo 2026-12", LayerKind::SurfaceTin);
    topo_layer.aabb = Some(tin.aabb);
    topo_layer.recipe = Some(LayerAuditRecipe {
        source_path: Some("raw/topo_202612.dxf".to_string()),
        source_sha256: Some(source_hash.clone()),
        imported_at_unix: Some(1_765_900_000),
        sanitize: Some(SanitizeRecipe {
            source_path: "raw/topo_202612.dxf".to_string(),
            source_sha256: Some(source_hash.clone()),
            imported_at_unix: 1_765_900_000,
            config: SanitizeConfig::default(),
        }),
        tin_build: Some(TinBuildRecipe {
            source_path: "raw/topo_202612.dxf".to_string(),
            source_sha256: Some(source_hash),
            built_at_unix: 1_765_900_010,
            sanitize: Some(SanitizeConfig::default()),
            config: TinBuildConfig {
                max_edge_length: Some(80.0),
                edge_length_mode: EdgeLengthMode::Plan2D,
                clip_boundary_id: Some("04_pit_boundary".to_string()),
                boundary_selection: BoundarySelection::AllInLayer {
                    layer_id: "04_pit_boundary".to_string(),
                },
                min_triangle_area: 1e-10,
                layer_filter: vec!["TOPO".to_string()],
            },
        }),
        volume: Some(VolumeRecipe {
            computed_at_unix: 1_765_900_020,
            config: VolumeConfig {
                top_source: "01_topo".to_string(),
                bottom_source: "02_pit_base".to_string(),
                boundary_source: Some("04_pit_boundary".to_string()),
                boundary_selection: BoundarySelection::AllInLayer {
                    layer_id: "04_pit_boundary".to_string(),
                },
                per_boundary: false,
                grid_check_cell_size: Some(2.0),
            },
        }),
        multi_seam_sr: Some(MultiSeamSrRecipe {
            computed_at_unix: 1_765_900_030,
            config: MultiSeamConfig {
                topo_source: "01_topo".to_string(),
                pit_base_source: "02_pit_base".to_string(),
                topo_layers: vec!["TOPO".to_string()],
                pit_base_layers: vec!["DESIGN".to_string()],
                topo_from_3dface: true,
                pit_base_from_3dface: true,
                seams: vec![SeamSpec {
                    name: "Seam A".to_string(),
                    roof_source: "seam_a_roof".to_string(),
                    floor_source: "seam_a_floor".to_string(),
                    roof_layers: Vec::new(),
                    floor_layers: Vec::new(),
                    roof_from_3dface: true,
                    floor_from_3dface: true,
                    sg: 1.32,
                    recovery: 0.95,
                    cot: 0.30,
                }],
                boundary_source: Some("04_pit_boundary".to_string()),
                boundary_selection: BoundarySelection::AllInLayer {
                    layer_id: "04_pit_boundary".to_string(),
                },
                per_boundary: true,
            },
        }),
        overdig: Some(OverdigRecipe {
            computed_at_unix: 1_765_900_040,
            config: OverdigConfig {
                actual_source: "01_topo".to_string(),
                design_source: "02_pit_base".to_string(),
                tolerance_m: 0.15,
                boundary_source: None,
                boundary_selection: BoundarySelection::None,
                per_boundary: false,
                grid_check_cell_size: None,
            },
        }),
        contour: None,
    });

    let pc_layer = LayerMeta::new("02_survey_pts", "Survey Points", LayerKind::PointCloud);
    let str_layer = LayerMeta::new("03_breaklines", "Crest & Toe", LayerKind::StringSet);
    let bnd_layer = LayerMeta::new("04_pit_boundary", "Pit Limit", LayerKind::BoundaryPolygon);

    project.layers = vec![topo_layer, pc_layer, str_layer, bnd_layer];
    project.sr_configs.push(MultiSeamConfig {
        topo_source: "01_topo".to_string(),
        pit_base_source: "02_pit_base".to_string(),
        topo_layers: Vec::new(),
        pit_base_layers: Vec::new(),
        topo_from_3dface: true,
        pit_base_from_3dface: true,
        seams: vec![SeamSpec {
            name: "Seam A".to_string(),
            roof_source: "seam_a_roof".to_string(),
            floor_source: "seam_a_floor".to_string(),
            roof_layers: Vec::new(),
            floor_layers: Vec::new(),
            roof_from_3dface: true,
            floor_from_3dface: true,
            sg: 1.30,
            recovery: 1.0,
            cot: 0.25,
        }],
        boundary_source: Some("04_pit_boundary".to_string()),
        boundary_selection: BoundarySelection::AllInLayer {
            layer_id: "04_pit_boundary".to_string(),
        },
        per_boundary: false,
    });
    project.overdig_configs.push(OverdigConfig {
        actual_source: "01_topo".to_string(),
        design_source: "02_pit_base".to_string(),
        tolerance_m: 0.20,
        boundary_source: None,
        boundary_selection: BoundarySelection::None,
        per_boundary: false,
        grid_check_cell_size: Some(1.0),
    });
    project.section_configs.push(SectionLineConfig {
        id: "sec_aa".to_string(),
        name: "Section A-A'".to_string(),
        vertices: vec![[UTM_E + 0.0, UTM_N + 20.0], [UTM_E + 200.0, UTM_N + 20.0]],
        vertical_exaggeration: 2.0,
        surface_layer_ids: vec!["01_topo".to_string()],
    });

    let mut report = DiagnosticReport::new("DXF");
    report.total_points_in = 1200;
    report.snapped_duplicates = 7;
    report.breakline_hard_warnings = 1;
    report.push_issue(
        Severity::HardWarning,
        "BREAKLINE_Z_GAP",
        "Crossing breakline delta-Z 0.42 m exceeds threshold 0.10 m",
        Some(Vec3::new(UTM_E + 15.0, UTM_N + 25.0, 100.5)),
        Some("CREST".to_string()),
    );

    let mut bundle = ProjectBundle::new(project);
    bundle
        .geometries
        .insert("01_topo".to_string(), HvxGeometry::TinMesh(tin.clone()));
    bundle.geometries.insert(
        "02_survey_pts".to_string(),
        HvxGeometry::PointCloud(cloud.clone()),
    );
    bundle.geometries.insert(
        "03_breaklines".to_string(),
        HvxGeometry::StringSet(strings.clone()),
    );
    bundle.geometries.insert(
        "04_pit_boundary".to_string(),
        HvxGeometry::BoundaryPolygon(boundary.clone()),
    );
    bundle.last_import_report = Some(report.clone());

    save_project(&dir, &bundle).unwrap();

    // Verify expected v2 `.havex/` directory structure and no leftover .tmp files
    let internal = dir.join(HAVEX_INTERNAL_DIR);
    assert!(internal.join(PROJECT_MANIFEST_FILE).exists());
    assert!(internal
        .join("diagnostics/last_import_report.json")
        .exists());
    assert!(internal.join("layers/01_topo.hvxbin").exists());
    assert!(internal.join("layers/02_survey_pts.hvxbin").exists());
    assert!(internal.join("layers/03_breaklines.hvxbin").exists());
    assert!(internal.join("layers/04_pit_boundary.hvxbin").exists());
    assert!(!internal.join("project.json.tmp").exists());
    assert_eq!(detect_project_folder(&dir), ProjectOpenKind::HavexV2);

    // Verify streaming file SHA-256 matches in-memory SHA-256
    let manifest_bytes = fs::read(internal.join(PROJECT_MANIFEST_FILE)).unwrap();
    let file_hash = compute_file_sha256(&internal.join(PROJECT_MANIFEST_FILE)).unwrap();
    assert_eq!(file_hash, compute_bytes_sha256(&manifest_bytes));

    // Load back and verify full equality
    let loaded = load_project(&dir).unwrap();
    assert_eq!(
        loaded.project.schema_version,
        Project::CURRENT_SCHEMA_VERSION
    );
    assert_eq!(loaded.project.mode, ProjectMode::Native);
    assert_eq!(loaded.project.crs.epsg, Some(32750));
    assert_eq!(loaded.project.layers, bundle.project.layers);
    assert_eq!(loaded.project.sr_configs, bundle.project.sr_configs);
    assert_eq!(
        loaded.project.overdig_configs,
        bundle.project.overdig_configs
    );
    assert_eq!(
        loaded.project.section_configs,
        bundle.project.section_configs
    );
    assert_eq!(
        loaded.project.last_import_report_path.as_deref(),
        Some(Project::DEFAULT_DIAGNOSTICS_PATH)
    );
    assert_eq!(loaded.last_import_report, Some(report));

    assert_eq!(
        loaded.geometries.get("01_topo"),
        Some(&HvxGeometry::TinMesh(tin))
    );
    assert_eq!(
        loaded.geometries.get("04_pit_boundary"),
        Some(&HvxGeometry::BoundaryPolygon(boundary))
    );
    match loaded.geometries.get("02_survey_pts") {
        Some(HvxGeometry::PointCloud(pc)) => assert_eq!(pc.points, cloud.points),
        other => panic!("expected PointCloud, got {other:?}"),
    }
    match loaded.geometries.get("03_breaklines") {
        Some(HvxGeometry::StringSet(ss)) => {
            assert_eq!(ss.polylines.len(), strings.polylines.len());
            for (g, e) in ss.polylines.iter().zip(strings.polylines.iter()) {
                assert_eq!(g.vertices, e.vertices);
            }
        }
        other => panic!("expected StringSet, got {other:?}"),
    }

    // Re-save over existing folder must overwrite atomically without error
    save_project(&dir, &loaded).unwrap();

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_load_error_handling_schema_version_missing_layer_and_path_traversal() {
    let dir = unique_temp_dir("error_cases");

    let mut project = Project::new("Error Test", CrsInfo::default());
    project
        .layers
        .push(LayerMeta::new("01_topo", "Topo", LayerKind::SurfaceTin));

    let mut bundle = ProjectBundle::new(project);
    bundle.geometries.insert(
        "01_topo".to_string(),
        HvxGeometry::TinMesh(sample_utm_tin()),
    );
    save_project(&dir, &bundle).unwrap();

    let internal = dir.join(HAVEX_INTERNAL_DIR);

    // 1. Missing layer file
    fs::remove_file(internal.join("layers/01_topo.hvxbin")).unwrap();
    let err = load_project(&dir).unwrap_err();
    assert!(matches!(
        err,
        IoError::MissingLayerFile { ref layer_id, .. } if layer_id == "01_topo"
    ));

    // Restore valid bundle
    save_project(&dir, &bundle).unwrap();

    // 2. Unsupported schema_version in project.json (even with future unknown fields)
    fs::write(
        internal.join(PROJECT_MANIFEST_FILE),
        r#"{"schema_version": 99, "future_field": true}"#,
    )
    .unwrap();
    let err = load_project(&dir).unwrap_err();
    assert!(matches!(
        err,
        IoError::UnsupportedSchemaVersion {
            context: "project.json",
            found: 99,
            supported: 2
        }
    ));

    // 3. Path traversal rejection on load
    fs::write(
        internal.join(PROJECT_MANIFEST_FILE),
        r#"{
            "schema_version": 2,
            "name": "Evil",
            "crs": {"epsg": null, "name": "UTM"},
            "layers": [{
                "id": "01_topo",
                "name": "Topo",
                "kind": "surface_tin",
                "visible": true,
                "data_path": "../outside.hvxbin"
            }]
        }"#,
    )
    .unwrap();
    let err = load_project(&dir).unwrap_err();
    assert!(matches!(err, IoError::InvalidProject(_)));

    // 4. Corrupt project.json
    fs::write(internal.join(PROJECT_MANIFEST_FILE), "{not valid json").unwrap();
    let err = load_project(&dir).unwrap_err();
    assert!(matches!(err, IoError::InvalidProject(_)));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn t1_v2_roundtrip_with_mode_external_links_and_layer_provenance() {
    let dir = unique_temp_dir("t1_v2_roundtrip");

    let mut project = Project::new(
        "Pit8_Dec2026",
        CrsInfo {
            epsg: Some(32750),
            name: "WGS 84 / UTM zone 50S".to_string(),
        },
    );
    project.mode = ProjectMode::Native;
    project.project_origin = Some([422_857.125, 9_693_835.625, 15.25]);
    project.minescape_description = Some("Pit 8 Design Baseline".to_string());
    project.external_links.push(ExternalLinkMeta {
        id: "ext_topo".to_string(),
        display_name: "regional_topo.dgn".to_string(),
        origin: AssetOrigin::External {
            abs_path: "D:/shared/regional_topo.dgn".to_string(),
            rel_path_hint: Some("../shared/regional_topo.dgn".to_string()),
            writable_unlocked: false,
        },
        last_known_sha256: Some(compute_bytes_sha256(b"dummy")),
    });

    let mut layer = LayerMeta::new("01_design", "Pit 8 Design", LayerKind::SurfaceTin);
    layer.group_name = Some("pit8_design.dgn".to_string());
    layer.source_origin = Some(AssetOrigin::Internal {
        rel_path: "designs/pit8/pit8_design.dgn".to_string(),
    });
    assert!(!layer.is_external());
    assert!(layer.is_writable());

    let mut ext_layer = LayerMeta::new("02_ext", "External Ref", LayerKind::PointCloud);
    ext_layer.source_origin = Some(AssetOrigin::External {
        abs_path: "D:/shared/ref.dgn".to_string(),
        rel_path_hint: None,
        writable_unlocked: false,
    });
    assert!(ext_layer.is_external());
    assert!(!ext_layer.is_writable());

    project.layers = vec![layer, ext_layer];

    let mut bundle = ProjectBundle::new(project);
    bundle.geometries.insert(
        "01_design".to_string(),
        HvxGeometry::TinMesh(sample_utm_tin()),
    );
    bundle.geometries.insert(
        "02_ext".to_string(),
        HvxGeometry::PointCloud(sample_utm_point_cloud()),
    );

    save_project(&dir, &bundle).unwrap();
    let loaded = load_project(&dir).unwrap();

    assert_eq!(loaded.project.schema_version, 2);
    assert_eq!(loaded.project.mode, ProjectMode::Native);
    assert_eq!(
        loaded.project.project_origin,
        Some([422_857.125, 9_693_835.625, 15.25])
    );
    assert_eq!(
        loaded.project.minescape_description.as_deref(),
        Some("Pit 8 Design Baseline")
    );
    assert_eq!(loaded.project.external_links, bundle.project.external_links);
    assert_eq!(loaded.project.layers, bundle.project.layers);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn t2_backward_compatibility_v1_legacy_loads_and_migrates_to_v2() {
    let legacy_dir = unique_temp_dir("t2_legacy_v1");
    let v2_dir = unique_temp_dir("t2_migrated_v2");

    // Create a genuine v1 layout: `<legacy_dir>/project.json` + `<legacy_dir>/layers/01_topo.hvxbin`
    fs::create_dir_all(legacy_dir.join("layers")).unwrap();
    let tin = sample_utm_tin();
    let mut hvx_bytes = Vec::new();
    write_hvxbin_writer(
        &mut hvx_bytes,
        &HvxGeometry::TinMesh(tin.clone()),
        Some([UTM_E, UTM_N, 100.0]),
        DEFAULT_ZSTD_LEVEL,
    )
    .unwrap();
    fs::write(legacy_dir.join("layers/01_topo.hvxbin"), &hvx_bytes).unwrap();
    fs::write(
        legacy_dir.join(PROJECT_MANIFEST_FILE),
        r#"{
            "schema_version": 1,
            "name": "Legacy Pit",
            "crs": { "epsg": 32750, "name": "UTM 50S" },
            "project_origin": [500000.0, 9800000.0, 100.0],
            "layers": [{
                "id": "01_topo",
                "name": "Topo Legacy",
                "kind": "surface_tin",
                "visible": true,
                "data_path": "layers/01_topo.hvxbin"
            }]
        }"#,
    )
    .unwrap();

    assert_eq!(
        detect_project_folder(&legacy_dir),
        ProjectOpenKind::HavexV1Legacy
    );

    let loaded = load_project(&legacy_dir).unwrap();
    assert_eq!(loaded.project.schema_version, 1);
    assert_eq!(loaded.project.name, "Legacy Pit");
    assert_eq!(loaded.project.layers.len(), 1);
    assert_eq!(
        loaded.geometries.get("01_topo"),
        Some(&HvxGeometry::TinMesh(tin))
    );

    // Save loaded legacy bundle into a v2 folder -> upgrades schema_version to 2 under `.havex/`
    save_project(&v2_dir, &loaded).unwrap();
    assert_eq!(detect_project_folder(&v2_dir), ProjectOpenKind::HavexV2);
    assert!(v2_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .exists());

    let migrated = load_project(&v2_dir).unwrap();
    assert_eq!(migrated.project.schema_version, 2);
    assert_eq!(migrated.project.name, "Legacy Pit");
    assert_eq!(migrated.project.layers.len(), 1);

    let _ = fs::remove_dir_all(&legacy_dir);
    let _ = fs::remove_dir_all(&v2_dir);
}

#[test]
fn t3_minescape_sidecar_is_non_destructive_until_first_save() {
    let mns_dir = unique_temp_dir("t3_minescape_sidecar");
    fs::create_dir_all(mns_dir.join("designs")).unwrap();
    fs::create_dir_all(mns_dir.join("autocad")).unwrap();
    fs::write(mns_dir.join("designs/pit8.dgn"), b"synthetic_dgn").unwrap();

    let mns_content = "\
# MineScape Project
MNS_DESCRIPTION = \"SNK Pit 8-14\"
MNS_VERSION = 5.7
MNS_ORIGINX = 422857
MNS_ORIGINY = 9693835
MNS_ORIGINZ = 0
MNS_DGNUNIT = Metres
MNS_QUADRANT = 1
";
    let mns_file = mns_dir.join(MINESCAPE_PROJECT_FILE);
    fs::write(&mns_file, mns_content).unwrap();
    let before_fp = compute_file_fingerprint(&mns_file).unwrap();

    assert_eq!(
        detect_project_folder(&mns_dir),
        ProjectOpenKind::MinescapeSidecarNew
    );

    let loaded = load_project(&mns_dir).unwrap();
    assert_eq!(loaded.project.mode, ProjectMode::MinescapeSidecar);
    assert_eq!(
        loaded.project.project_origin,
        Some([422_857.0, 9_693_835.0, 0.0])
    );
    assert_eq!(
        loaded.project.minescape_description.as_deref(),
        Some("SNK Pit 8-14")
    );

    // Zero disk mutation: `.havex/` must NOT exist yet and `.mnsproject` must be untouched.
    assert!(!mns_dir.join(HAVEX_INTERNAL_DIR).exists());
    assert_eq!(compute_file_fingerprint(&mns_file).unwrap(), before_fp);

    // Workspace explorer lists MineScape folders and hides `.mnsproject` / `.havex/`.
    let entries = list_project_workspace_entries(&mns_dir, ProjectMode::MinescapeSidecar).unwrap();
    let top_names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(top_names, vec!["autocad", "designs"]);

    // First save creates `.havex/` lazily while keeping `.mnsproject` untouched.
    save_project(&mns_dir, &loaded).unwrap();
    assert!(mns_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .exists());
    assert_eq!(detect_project_folder(&mns_dir), ProjectOpenKind::HavexV2);
    assert_eq!(compute_file_fingerprint(&mns_file).unwrap(), before_fp);

    let _ = fs::remove_dir_all(&mns_dir);
}

#[test]
fn t4_relative_path_portability_and_path_traversal_guard() {
    let dir_a = unique_temp_dir("t4_pc_a");
    let dir_b = unique_temp_dir("t4_pc_b");

    let mut project = Project::new("Portable Pit", CrsInfo::default());
    let mut layer = LayerMeta::new("01_topo", "Topo", LayerKind::SurfaceTin);
    layer.source_origin = Some(AssetOrigin::Internal {
        rel_path: "designs/pit8/topo.dgn".to_string(),
    });
    project.layers.push(layer);

    let mut bundle = ProjectBundle::new(project);
    bundle.geometries.insert(
        "01_topo".to_string(),
        HvxGeometry::TinMesh(sample_utm_tin()),
    );
    save_project(&dir_a, &bundle).unwrap();
    fs::create_dir_all(dir_a.join("designs/pit8")).unwrap();
    fs::write(dir_a.join("designs/pit8/topo.dgn"), b"dgn_payload").unwrap();

    // Move entire project folder to a new directory (simulate opening on another PC).
    fs::rename(&dir_a, &dir_b).unwrap();

    let loaded = load_project(&dir_b).unwrap();
    let origin = loaded.project.layers[0].source_origin.as_ref().unwrap();
    let (resolved, status) = resolve_asset_path(&dir_b, origin).unwrap();
    assert_eq!(status, ExternalLinkStatus::Available);
    assert_eq!(resolved, dir_b.join("designs/pit8/topo.dgn"));

    // Malicious path traversal & absolute/drive paths on AssetOrigin::Internal must be rejected.
    for evil in [
        "../../secret.dgn",
        "..\\..\\secret.dgn",
        "C:\\outside.hvxbin",
        "C:outside.hvxbin",
        "/etc/passwd",
        "\\\\server\\share\\file.dgn",
    ] {
        let err = resolve_asset_path(
            &dir_b,
            &AssetOrigin::Internal {
                rel_path: evil.to_string(),
            },
        )
        .unwrap_err();
        assert!(
            matches!(err, IoError::InvalidProject(_)),
            "expected InvalidProject for '{evil}', got {err:?}"
        );
    }

    let _ = fs::remove_dir_all(&dir_b);
}

#[test]
fn t5_missing_external_link_loads_cleanly_and_relinks() {
    let dir = unique_temp_dir("t5_ext_relink");
    let ext_orig = unique_temp_dir("t5_ext_src");
    let ext_moved = unique_temp_dir("t5_ext_moved");

    fs::create_dir_all(&ext_orig).unwrap();
    fs::create_dir_all(&ext_moved).unwrap();
    let ext_file = ext_orig.join("survey.dgn");
    fs::write(&ext_file, b"survey_data").unwrap();

    let mut project = Project::new("Relink Test", CrsInfo::default());
    project.external_links.push(ExternalLinkMeta {
        id: "link_1".to_string(),
        display_name: "survey.dgn".to_string(),
        origin: AssetOrigin::External {
            abs_path: ext_file.to_string_lossy().into_owned(),
            rel_path_hint: None,
            writable_unlocked: false,
        },
        last_known_sha256: Some(compute_file_sha256(&ext_file).unwrap()),
    });

    let bundle = ProjectBundle::new(project);
    save_project(&dir, &bundle).unwrap();

    // Move external file away -> project still loads, status is Missing.
    let relocated = ext_moved.join("survey.dgn");
    fs::rename(&ext_file, &relocated).unwrap();

    let mut loaded = load_project(&dir).unwrap();
    let (_, status) = resolve_asset_path(&dir, &loaded.project.external_links[0].origin).unwrap();
    assert_eq!(status, ExternalLinkStatus::Missing);

    // Relink to new location -> status returns to Available.
    loaded.project.external_links[0].origin = AssetOrigin::External {
        abs_path: relocated.to_string_lossy().into_owned(),
        rel_path_hint: None,
        writable_unlocked: false,
    };
    let (resolved, status) =
        resolve_asset_path(&dir, &loaded.project.external_links[0].origin).unwrap();
    assert_eq!(status, ExternalLinkStatus::Available);
    assert_eq!(resolved, relocated);

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&ext_orig);
    let _ = fs::remove_dir_all(&ext_moved);
}

#[test]
fn t6_adopt_external_asset_and_on_demand_export_dirs() {
    let dir = unique_temp_dir("t6_adopt_export");
    let ext_dir = unique_temp_dir("t6_ext");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();

    let src = ext_dir.join("pit8_raw.dgn");
    fs::write(&src, b"immutable_source_bytes").unwrap();
    let src_hash = compute_file_sha256(&src).unwrap();

    assert!(!dir.join("designs").exists());
    let origin = adopt_external_asset(
        &dir,
        &src,
        AdoptTargetFolder::Designs,
        Some("pit8/2026-12"),
        None,
    )
    .unwrap();
    assert_eq!(
        origin,
        AssetOrigin::Internal {
            rel_path: "designs/pit8/2026-12/pit8_raw.dgn".to_string()
        }
    );

    let adopted_path = dir.join("designs/pit8/2026-12/pit8_raw.dgn");
    assert_eq!(fs::read(&adopted_path).unwrap(), b"immutable_source_bytes");
    assert_eq!(compute_file_sha256(&src).unwrap(), src_hash);

    // Re-adopting to the same target must not silently overwrite.
    let dup = adopt_external_asset(
        &dir,
        &src,
        AdoptTargetFolder::Designs,
        Some("pit8/2026-12"),
        None,
    );
    assert!(matches!(dup, Err(IoError::InvalidProject(_))));

    // On-demand export directories.
    let exp = ensure_export_dir(&dir, ExportCategory::CadDxf).unwrap();
    let rep = ensure_export_dir(&dir, ExportCategory::ReportCsvOrExcel).unwrap();
    assert_eq!(exp, dir.join("exports"));
    assert_eq!(rep, dir.join("reports"));
    assert!(exp.is_dir());
    assert!(rep.is_dir());

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&ext_dir);
}

#[test]
fn t7_three_layer_safe_write_backups_conflict_and_atomic() {
    let dir = unique_temp_dir("t7_safe_write");
    let target = dir.join("designs/pit8.dgn");
    let backups = dir.join(HAVEX_INTERNAL_DIR).join(PROJECT_BACKUPS_DIR);

    let mut opts = SafeWriteOptions {
        backup_dir: Some(backups.clone()),
        max_backups: DEFAULT_MAX_BACKUPS,
        expected_fingerprint: None,
    };

    // Initial write + 7 overwrites -> 5 backups retained, zero `.tmp` left behind.
    let mut fp = safe_write_bytes_with_backup(&target, b"initial", &opts).unwrap();
    for i in 1..=7u32 {
        opts.expected_fingerprint = Some(fp);
        fp = safe_write_bytes_with_backup(&target, format!("save-{i}").as_bytes(), &opts).unwrap();
    }

    let backup_count = fs::read_dir(&backups).unwrap().count();
    assert_eq!(backup_count, 5);

    let tmp_count = fs::read_dir(dir.join("designs"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(tmp_count, 0);

    // External modification must trigger ExternalModificationConflict without overwriting.
    fs::write(&target, b"external_edit").unwrap();
    opts.expected_fingerprint = Some(fp);
    let err = safe_write_bytes_with_backup(&target, b"havex_edit", &opts).unwrap_err();
    assert!(matches!(err, IoError::ExternalModificationConflict { .. }));
    assert_eq!(fs::read(&target).unwrap(), b"external_edit");

    let _ = fs::remove_dir_all(&dir);
}
