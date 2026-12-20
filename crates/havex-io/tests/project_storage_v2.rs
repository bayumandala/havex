#![allow(clippy::unwrap_used, clippy::expect_used)]

//! End-to-end integration test suite for Havex Project Storage v2 & MineScape Sidecar
//! (`docs/specs/project-storage.md` Bagian 7 — T1 through T7, plus ignored read-only
//! verification against the local MineScape sample `SNK_P8_14_UG_SEP26`).

use havex_domain::{
    AssetOrigin, BoundarySelection, CrsInfo, CsvDelimiter, DefaultContourDxfMode,
    DefaultSectionDxfMode, EdgeLengthMode, ExternalLinkMeta, ExternalLinkStatus, LayerAuditRecipe,
    LayerKind, LayerMeta, LengthUnit, MultiSeamConfig, MultiSeamSrRecipe, OverdigConfig,
    OverdigRecipe, Project, ProjectMode, ProjectSettings, SanitizeConfig, SanitizeRecipe, SeamSpec,
    SectionLineConfig, SlopeFormat, TinBuildConfig, TinBuildRecipe, UnitSettings, VolumeConfig,
    VolumeRecipe,
};
use havex_geom::{Aabb3, BoundaryPolygon, PointCloud, Polyline3D, StringSet, TinMesh, Vec2, Vec3};
use havex_io::{
    adopt_external_asset, compute_bytes_sha256, compute_file_fingerprint, compute_file_sha256,
    detect_project_folder, ensure_export_dir, list_project_workspace_entries, load_project,
    parse_mnsproject_file, parse_mnsproject_str, resolve_asset_path, safe_write_bytes_with_backup,
    save_project, write_hvxbin_writer, AdoptTargetFolder, DiagnosticReport, ExportCategory,
    HvxGeometry, IoError, ProjectBundle, ProjectOpenKind, SafeWriteOptions, Severity,
    DEFAULT_MAX_BACKUPS, DEFAULT_ZSTD_LEVEL, HAVEX_INTERNAL_DIR, MINESCAPE_PROJECT_FILE,
    PROJECT_BACKUPS_DIR, PROJECT_DESIGNS_DIR, PROJECT_EXPORTS_DIR, PROJECT_IMPORTS_DIR,
    PROJECT_MANIFEST_FILE, PROJECT_REPORTS_DIR,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

const UTM_E: f64 = 422_857.123_456_789;
const UTM_N: f64 = 9_693_835.987_654_32;
const UTM_Z: f64 = 145.625;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("havex_ps_v2_{label}_{pid}_{seq}"));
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
    pc.push(Vec3::new(UTM_E + 1.125, UTM_N + 2.625, 55.25), "TOPO");
    pc.push(Vec3::new(UTM_E + 123.75, UTM_N + 456.375, 61.875), "TOPO");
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

fn sample_utm_boundary_with_hole() -> BoundaryPolygon {
    BoundaryPolygon {
        exterior: vec![
            Vec2::new(UTM_E + 0.0, UTM_N + 0.0),
            Vec2::new(UTM_E + 200.0, UTM_N + 0.0),
            Vec2::new(UTM_E + 200.0, UTM_N + 150.0),
            Vec2::new(UTM_E + 0.0, UTM_N + 150.0),
        ],
        holes: vec![vec![
            Vec2::new(UTM_E + 20.0, UTM_N + 20.0),
            Vec2::new(UTM_E + 20.0, UTM_N + 50.0),
            Vec2::new(UTM_E + 60.0, UTM_N + 50.0),
            Vec2::new(UTM_E + 60.0, UTM_N + 20.0),
        ]],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DirEntrySnapshot {
    is_dir: bool,
    len: u64,
    modified_unix_nanos: Option<u128>,
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, DirEntrySnapshot> {
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<String, DirEntrySnapshot>) {
        let Ok(rd) = fs::read_dir(cur) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let meta = fs::symlink_metadata(&path).unwrap();
            let is_dir = meta.is_dir();
            let len = if is_dir { 0 } else { meta.len() };
            let modified_unix_nanos = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos());
            out.insert(
                rel,
                DirEntrySnapshot {
                    is_dir,
                    len,
                    modified_unix_nanos,
                },
            );
            if is_dir {
                walk(base, &path, out);
            }
        }
    }
    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

fn count_tmp_files_recursive(root: &Path) -> usize {
    fn walk(cur: &Path, count: &mut usize) {
        let Ok(rd) = fs::read_dir(cur) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                walk(&p, count);
            } else if p
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.ends_with(".tmp"))
            {
                *count += 1;
            }
        }
    }
    let mut count = 0;
    walk(root, &mut count);
    count
}

fn sample_full_recipe(hash: &str) -> LayerAuditRecipe {
    LayerAuditRecipe {
        source_path: Some("imports/raw/topo_202612.dxf".to_string()),
        source_sha256: Some(hash.to_string()),
        imported_at_unix: Some(1_766_200_000),
        sanitize: Some(SanitizeRecipe {
            source_path: "imports/raw/topo_202612.dxf".to_string(),
            source_sha256: Some(hash.to_string()),
            imported_at_unix: 1_766_200_000,
            config: SanitizeConfig::default(),
        }),
        tin_build: Some(TinBuildRecipe {
            source_path: "imports/raw/topo_202612.dxf".to_string(),
            source_sha256: Some(hash.to_string()),
            built_at_unix: 1_766_200_010,
            sanitize: Some(SanitizeConfig::default()),
            config: TinBuildConfig {
                max_edge_length: Some(80.0),
                edge_length_mode: EdgeLengthMode::Plan2D,
                clip_boundary_id: Some("04_pit_limit".to_string()),
                boundary_selection: BoundarySelection::AllInLayer {
                    layer_id: "04_pit_limit".to_string(),
                },
                min_triangle_area: 1e-10,
                layer_filter: vec!["TOPO".to_string()],
            },
        }),
        volume: Some(VolumeRecipe {
            computed_at_unix: 1_766_200_020,
            config: VolumeConfig {
                top_source: "01_topo".to_string(),
                bottom_source: "02_pit_base".to_string(),
                boundary_source: Some("04_pit_limit".to_string()),
                boundary_selection: BoundarySelection::AllInLayer {
                    layer_id: "04_pit_limit".to_string(),
                },
                per_boundary: true,
                grid_check_cell_size: Some(2.0),
            },
        }),
        multi_seam_sr: Some(MultiSeamSrRecipe {
            computed_at_unix: 1_766_200_030,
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
                boundary_source: Some("04_pit_limit".to_string()),
                boundary_selection: BoundarySelection::AllInLayer {
                    layer_id: "04_pit_limit".to_string(),
                },
                per_boundary: false,
            },
        }),
        overdig: Some(OverdigRecipe {
            computed_at_unix: 1_766_200_040,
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
    }
}

/// T1: Round-trip proyek v2 (`NamaProyek/.havex/`) — `ProjectMode`, `project_origin` (`f64`
/// bit-exact UTM), `layers`, `external_links`, `sr_configs`, `overdig_configs`,
/// `section_configs`, `diagnostics`, and `settings` (`ProjectSettings`).
#[test]
fn t1_v2_project_roundtrip_full_manifest_and_settings() {
    let root = unique_temp_dir("t1_roundtrip");
    let project_dir = root.join("Pit8_Dec2026");

    let mut settings = ProjectSettings::default();
    settings.info.site_name = "Pit 8-14 South".to_string();
    settings.info.description = "Quarterly reserve baseline".to_string();
    settings.info.lock_project_origin = true;
    settings.units = UnitSettings::imperial_us();
    settings.units.slope = SlopeFormat::Percent;
    settings.mining_defaults.coal_sg = 1.34;
    settings.mining_defaults.coal_recovery = 0.93;
    settings.mining_defaults.coal_cot_m = 0.35;
    settings.mining_defaults.overdig_tolerance_m = 0.25;
    settings.mining_defaults.section_ve = 2.5;
    settings.export.csv_delimiter = CsvDelimiter::Semicolon;
    settings.export.csv_decimals = 4;
    settings.export.dxf_contour_mode = DefaultContourDxfMode::Polyline3D;
    settings.export.dxf_section_mode = DefaultSectionDxfMode::Utm3D;
    settings.export.dxf_decimals = 7;

    let mut project = Project::new(
        "Pit8_Dec2026",
        CrsInfo {
            epsg: Some(32750),
            name: "WGS 84 / UTM zone 50S".to_string(),
        },
    );
    project.mode = ProjectMode::Native;
    project.project_origin = Some([UTM_E, UTM_N, UTM_Z]);
    project.minescape_description = Some("Pit 8-14 Sep26 Reference".to_string());
    project.settings = settings.clone();

    let src_hash = compute_bytes_sha256(b"synthetic_topo_payload");
    let tin = sample_utm_tin();
    let cloud = sample_utm_point_cloud();
    let strings = sample_utm_string_set();
    let boundary = sample_utm_boundary_with_hole();

    let mut topo_layer = LayerMeta::new("01_topo", "Topo 2026-12", LayerKind::SurfaceTin);
    topo_layer.aabb = Some(tin.aabb);
    topo_layer.group_name = Some("pit8_topo.dgn".to_string());
    topo_layer.source_origin = Some(AssetOrigin::Internal {
        rel_path: "designs/pit8/pit8_topo.dgn".to_string(),
    });
    topo_layer.recipe = Some(sample_full_recipe(&src_hash));
    assert!(!topo_layer.is_external());
    assert!(topo_layer.is_writable());

    let mut cloud_layer = LayerMeta::new("02_survey_pts", "Survey Points", LayerKind::PointCloud);
    cloud_layer.source_origin = Some(AssetOrigin::External {
        abs_path: "D:/shared/survey_pts.csv".to_string(),
        rel_path_hint: Some("../shared/survey_pts.csv".to_string()),
        writable_unlocked: false,
    });
    assert!(cloud_layer.is_external());
    assert!(!cloud_layer.is_writable());

    let mut str_layer = LayerMeta::new("03_breaklines", "Crest & Toe", LayerKind::StringSet);
    str_layer.group_name = Some("breaklines.dgn".to_string());
    str_layer.source_origin = Some(AssetOrigin::External {
        abs_path: "D:/shared/breaklines.dgn".to_string(),
        rel_path_hint: None,
        writable_unlocked: true,
    });
    assert!(str_layer.is_external());
    assert!(str_layer.is_writable());

    let bnd_layer = LayerMeta::new("04_pit_limit", "Pit Limit", LayerKind::BoundaryPolygon);

    project.layers = vec![topo_layer, cloud_layer, str_layer, bnd_layer];
    project.external_links.push(ExternalLinkMeta {
        id: "ext_01".to_string(),
        display_name: "survey_pts.csv".to_string(),
        origin: AssetOrigin::External {
            abs_path: "D:/shared/survey_pts.csv".to_string(),
            rel_path_hint: Some("../shared/survey_pts.csv".to_string()),
            writable_unlocked: false,
        },
        last_known_sha256: Some(src_hash),
    });

    project.sr_configs.push(MultiSeamConfig {
        topo_source: "01_topo".to_string(),
        pit_base_source: "02_pit_base".to_string(),
        topo_layers: vec!["TOPO".to_string()],
        pit_base_layers: vec!["DESIGN".to_string()],
        topo_from_3dface: true,
        pit_base_from_3dface: true,
        seams: vec![SeamSpec {
            name: "Seam B".to_string(),
            roof_source: "sb_roof".to_string(),
            floor_source: "sb_floor".to_string(),
            roof_layers: Vec::new(),
            floor_layers: Vec::new(),
            roof_from_3dface: true,
            floor_from_3dface: true,
            sg: 1.34,
            recovery: 0.93,
            cot: 0.35,
        }],
        boundary_source: Some("04_pit_limit".to_string()),
        boundary_selection: BoundarySelection::AllInLayer {
            layer_id: "04_pit_limit".to_string(),
        },
        per_boundary: true,
    });
    project.overdig_configs.push(OverdigConfig {
        actual_source: "01_topo".to_string(),
        design_source: "02_pit_base".to_string(),
        tolerance_m: 0.25,
        boundary_source: Some("04_pit_limit".to_string()),
        boundary_selection: BoundarySelection::AllInLayer {
            layer_id: "04_pit_limit".to_string(),
        },
        per_boundary: false,
        grid_check_cell_size: Some(2.5),
    });
    project.section_configs.push(SectionLineConfig {
        id: "sec_aa".to_string(),
        name: "Section A-A'".to_string(),
        vertices: vec![[UTM_E, UTM_N + 25.0], [UTM_E + 200.0, UTM_N + 25.0]],
        vertical_exaggeration: 2.5,
        surface_layer_ids: vec!["01_topo".to_string()],
    });

    let mut report = DiagnosticReport::new("DXF");
    report.total_points_in = 4_200;
    report.snapped_duplicates = 11;
    report.breakline_hard_warnings = 1;
    report.push_issue(
        Severity::HardWarning,
        "BREAKLINE_Z_GAP",
        "Crossing breakline delta-Z 0.38 m exceeds tolerance",
        Some(Vec3::new(UTM_E + 25.0, UTM_N + 30.0, 100.5)),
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
        "04_pit_limit".to_string(),
        HvxGeometry::BoundaryPolygon(boundary.clone()),
    );
    bundle.last_import_report = Some(report.clone());

    save_project(&project_dir, &bundle).unwrap();

    // Verify v2 layout `<NamaProyek>/.havex/project.json` and zero `.tmp` leftovers.
    assert_eq!(
        detect_project_folder(&project_dir),
        ProjectOpenKind::HavexV2
    );
    assert!(project_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .is_file());
    assert_eq!(count_tmp_files_recursive(&project_dir), 0);

    // Load back and assert bit-exact UTM origin and complete payload restoration.
    let loaded = load_project(&project_dir).unwrap();
    assert_eq!(
        loaded.project.schema_version,
        Project::CURRENT_SCHEMA_VERSION
    );
    assert_eq!(loaded.project.mode, ProjectMode::Native);
    let loaded_origin = loaded
        .project
        .project_origin
        .expect("project_origin present");
    assert_eq!(loaded_origin[0].to_bits(), UTM_E.to_bits());
    assert_eq!(loaded_origin[1].to_bits(), UTM_N.to_bits());
    assert_eq!(loaded_origin[2].to_bits(), UTM_Z.to_bits());

    assert_eq!(loaded.project.crs, bundle.project.crs);
    assert_eq!(
        loaded.project.minescape_description,
        bundle.project.minescape_description
    );
    assert_eq!(loaded.project.layers, bundle.project.layers);
    assert_eq!(loaded.project.external_links, bundle.project.external_links);
    assert_eq!(loaded.project.sr_configs, bundle.project.sr_configs);
    assert_eq!(
        loaded.project.overdig_configs,
        bundle.project.overdig_configs
    );
    assert_eq!(
        loaded.project.section_configs,
        bundle.project.section_configs
    );
    assert_eq!(loaded.project.settings, settings);
    assert_eq!(loaded.last_import_report, Some(report));

    assert_eq!(
        loaded.geometries.get("01_topo"),
        Some(&HvxGeometry::TinMesh(tin))
    );
    assert_eq!(
        loaded.geometries.get("04_pit_limit"),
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

    // Verify ProjectMode::MinescapeSidecar also round-trips cleanly in v2.
    let mut sidecar_loaded = loaded;
    sidecar_loaded.project.mode = ProjectMode::MinescapeSidecar;
    save_project(&project_dir, &sidecar_loaded).unwrap();
    let reloaded_sidecar = load_project(&project_dir).unwrap();
    assert_eq!(reloaded_sidecar.project.mode, ProjectMode::MinescapeSidecar);

    let _ = fs::remove_dir_all(&root);
}

/// T2: Backward compatibility v1 -> v2 (`legacy.havex/project.json`, `schema_version = 1`) ->
/// clean load without losing layers, recipes, configs, or diagnostics -> re-save into v2.
#[test]
fn t2_v1_legacy_backward_compat_and_migration_to_v2() {
    let root = unique_temp_dir("t2_v1_to_v2");
    let legacy_dir = root.join("legacy.havex");
    let v2_dir = root.join("MigratedPit");

    fs::create_dir_all(legacy_dir.join("layers")).unwrap();
    fs::create_dir_all(legacy_dir.join("diagnostics")).unwrap();

    let tin = sample_utm_tin();
    let mut hvx_bytes = Vec::new();
    write_hvxbin_writer(
        &mut hvx_bytes,
        &HvxGeometry::TinMesh(tin.clone()),
        Some([UTM_E, UTM_N, UTM_Z]),
        DEFAULT_ZSTD_LEVEL,
    )
    .unwrap();
    fs::write(legacy_dir.join("layers/01_topo.hvxbin"), &hvx_bytes).unwrap();

    let mut diag = DiagnosticReport::new("DXF");
    diag.total_points_in = 512;
    diag.push_issue(
        Severity::Warning,
        "LEGACY_WARN",
        "Legacy v1 diagnostic warning",
        Some(Vec3::new(UTM_E + 10.0, UTM_N + 10.0, 101.0)),
        Some("TOPO".to_string()),
    );
    fs::write(
        legacy_dir.join("diagnostics/last_import_report.json"),
        serde_json::to_vec_pretty(&diag).unwrap(),
    )
    .unwrap();

    let src_hash = compute_bytes_sha256(b"legacy_source");
    let recipe_json = serde_json::to_string(&sample_full_recipe(&src_hash)).unwrap();
    let legacy_manifest = format!(
        r#"{{
            "schema_version": 1,
            "name": "Legacy Pit v0.1",
            "crs": {{ "epsg": 32750, "name": "WGS 84 / UTM zone 50S" }},
            "project_origin": [{UTM_E}, {UTM_N}, {UTM_Z}],
            "layers": [{{
                "id": "01_topo",
                "name": "Topo Legacy",
                "kind": "surface_tin",
                "visible": true,
                "data_path": "layers/01_topo.hvxbin",
                "recipe": {recipe_json}
            }}],
            "section_configs": [{{
                "id": "sec_1",
                "name": "Legacy Sec",
                "vertices": [[{UTM_E}, {UTM_N}], [{e2}, {UTM_N}]],
                "vertical_exaggeration": 2.0,
                "surface_layer_ids": ["01_topo"]
            }}],
            "last_import_report_path": "diagnostics/last_import_report.json"
        }}"#,
        e2 = UTM_E + 100.0
    );
    fs::write(legacy_dir.join(PROJECT_MANIFEST_FILE), legacy_manifest).unwrap();

    assert_eq!(
        detect_project_folder(&legacy_dir),
        ProjectOpenKind::HavexV1Legacy
    );

    let loaded_v1 = load_project(&legacy_dir).unwrap();
    assert_eq!(loaded_v1.project.schema_version, 1);
    assert_eq!(loaded_v1.project.mode, ProjectMode::Native);
    assert_eq!(loaded_v1.project.name, "Legacy Pit v0.1");
    assert_eq!(loaded_v1.project.layers.len(), 1);
    assert!(loaded_v1.project.layers[0].recipe.is_some());
    assert_eq!(loaded_v1.project.section_configs.len(), 1);
    assert_eq!(loaded_v1.last_import_report, Some(diag.clone()));
    assert_eq!(
        loaded_v1.geometries.get("01_topo"),
        Some(&HvxGeometry::TinMesh(tin.clone()))
    );

    // Re-save legacy bundle into v2 folder -> upgrades cleanly to schema_version = 2 under `.havex/`.
    save_project(&v2_dir, &loaded_v1).unwrap();
    assert_eq!(detect_project_folder(&v2_dir), ProjectOpenKind::HavexV2);
    assert!(v2_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .is_file());

    let reloaded_v2 = load_project(&v2_dir).unwrap();
    assert_eq!(
        reloaded_v2.project.schema_version,
        Project::CURRENT_SCHEMA_VERSION
    );
    assert_eq!(reloaded_v2.project.name, "Legacy Pit v0.1");
    assert_eq!(reloaded_v2.project.layers, loaded_v1.project.layers);
    assert_eq!(
        reloaded_v2.project.section_configs,
        loaded_v1.project.section_configs
    );
    assert_eq!(reloaded_v2.last_import_report, Some(diag));
    assert_eq!(
        reloaded_v2.geometries.get("01_topo"),
        Some(&HvxGeometry::TinMesh(tin))
    );

    let _ = fs::remove_dir_all(&root);
}

/// T3: Non-destructive MineScape sidecar on synthetic `.mnsproject` folder (`MNS_ORIGINX = 422857`,
/// `MNS_ORIGINY = 9693835`, accurate `f64`, zero `.havex/` creation and zero byte mutation before
/// `save_project`).
#[test]
fn t3_minescape_sidecar_non_destructive_before_save() {
    let root = unique_temp_dir("t3_sidecar");
    let mns_dir = root.join("SNK_SYNTHETIC");
    fs::create_dir_all(mns_dir.join("designs")).unwrap();
    fs::create_dir_all(mns_dir.join("autocad")).unwrap();
    fs::create_dir_all(mns_dir.join("data")).unwrap();
    fs::write(mns_dir.join("designs/pit8_sep26.dgn"), b"synthetic_dgn").unwrap();
    fs::write(mns_dir.join("autocad/topo.dxf"), b"0\nEOF\n").unwrap();

    let mns_content = "\u{FEFF}# Synthetic MineScape project metadata\r\n\
MNS_DESCRIPTION = \"SNK Pit 8-14 Sep 2026\" # inline comment\r\n\
MNS_VERSION = 5.7\r\n\
MNS_ORIGINX = 422857\r\n\
MNS_ORIGINY = 9693835\r\n\
MNS_ORIGINZ = 0\r\n\
MNS_DGNUNIT = \"Metres\"\r\n\
MNS_QUADRANT = 1\r\n";
    let mns_file = mns_dir.join(MINESCAPE_PROJECT_FILE);
    fs::write(&mns_file, mns_content).unwrap();

    let before_snapshot = snapshot_tree(&mns_dir);
    let before_mns_fp = compute_file_fingerprint(&mns_file).unwrap();

    // Read-only inspection path
    assert_eq!(
        detect_project_folder(&mns_dir),
        ProjectOpenKind::MinescapeSidecarNew
    );

    let meta = parse_mnsproject_file(&mns_file).unwrap();
    assert_eq!(meta.description.as_deref(), Some("SNK Pit 8-14 Sep 2026"));
    assert_eq!(meta.version.as_deref(), Some("5.7"));
    assert_eq!(meta.dgn_unit.as_deref(), Some("Metres"));
    assert_eq!(meta.quadrant, Some(1));
    let mns_origin = meta.origin.expect("origin parsed");
    assert_eq!(mns_origin[0].to_bits(), 422_857.0_f64.to_bits());
    assert_eq!(mns_origin[1].to_bits(), 9_693_835.0_f64.to_bits());
    assert_eq!(mns_origin[2].to_bits(), 0.0_f64.to_bits());

    let loaded = load_project(&mns_dir).unwrap();
    assert_eq!(loaded.project.mode, ProjectMode::MinescapeSidecar);
    assert_eq!(
        loaded.project.project_origin,
        Some([422_857.0, 9_693_835.0, 0.0])
    );
    assert_eq!(loaded.project.settings.units.length, LengthUnit::Meter);
    assert_eq!(
        loaded.project.minescape_description.as_deref(),
        Some("SNK Pit 8-14 Sep 2026")
    );

    let entries = list_project_workspace_entries(&mns_dir, ProjectMode::MinescapeSidecar).unwrap();
    let top_dirs: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(top_dirs, vec!["autocad", "data", "designs"]);

    // Strictly zero disk mutation before save_project
    assert!(!mns_dir.join(HAVEX_INTERNAL_DIR).exists());
    let after_readonly_snapshot = snapshot_tree(&mns_dir);
    assert_eq!(before_snapshot, after_readonly_snapshot);
    assert_eq!(compute_file_fingerprint(&mns_file).unwrap(), before_mns_fp);

    // Malformed .mnsproject returns structured IoError::InvalidMnsProject (no panic)
    assert!(matches!(
        parse_mnsproject_str("MNS_ORIGINX = abc\nMNS_ORIGINY = 9693835\n"),
        Err(IoError::InvalidMnsProject { .. })
    ));
    assert!(matches!(
        parse_mnsproject_str("MNS_ORIGINX = 422857\n"),
        Err(IoError::InvalidMnsProject { .. })
    ));

    // Lazy creation on first save_project without mutating `.mnsproject`
    save_project(&mns_dir, &loaded).unwrap();
    assert!(mns_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_MANIFEST_FILE)
        .is_file());
    assert_eq!(detect_project_folder(&mns_dir), ProjectOpenKind::HavexV2);
    assert_eq!(compute_file_fingerprint(&mns_file).unwrap(), before_mns_fp);

    let _ = fs::remove_dir_all(&root);
}

/// T4: Relative path portability when moving a project folder to a new location, plus strict
/// path-traversal guards on `AssetOrigin::Internal` (and manifest/adopt inputs).
#[test]
fn t4_relative_path_portability_and_path_traversal_guards() {
    let root = unique_temp_dir("t4_portability");
    let pc_a = root.join("PC_A").join("PitPortable");
    let pc_b = root.join("PC_B").join("MovedPitPortable");
    fs::create_dir_all(pc_a.parent().unwrap()).unwrap();
    fs::create_dir_all(pc_b.parent().unwrap()).unwrap();

    let mut project = Project::new("PitPortable", CrsInfo::default());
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
    save_project(&pc_a, &bundle).unwrap();

    fs::create_dir_all(pc_a.join("designs/pit8")).unwrap();
    fs::write(pc_a.join("designs/pit8/topo.dgn"), b"dgn_portable_bytes").unwrap();

    // Relocate entire project folder (simulating copying/moving to another PC).
    fs::rename(&pc_a, &pc_b).unwrap();

    let loaded = load_project(&pc_b).unwrap();
    let origin = loaded.project.layers[0].source_origin.as_ref().unwrap();
    let (resolved, status) = resolve_asset_path(&pc_b, origin).unwrap();
    assert_eq!(status, ExternalLinkStatus::Available);
    assert_eq!(resolved, pc_b.join("designs/pit8/topo.dgn"));
    assert_eq!(fs::read(&resolved).unwrap(), b"dgn_portable_bytes");

    // Path traversal / absolute / drive-prefix / leading slash / NUL byte rejection
    let evil_paths = [
        "../../secret.dgn",
        "..\\..\\secret.dgn",
        "designs/../../secret.dgn",
        "C:\\outside.hvxbin",
        "C:/outside.hvxbin",
        "C:outside.hvxbin",
        "/etc/passwd",
        "\\Windows\\System32\\cmd.exe",
        "\\\\server\\share\\file.dgn",
        "designs/bad\0file.dgn",
        "",
        "   ",
    ];
    for evil in evil_paths {
        let err = resolve_asset_path(
            &pc_b,
            &AssetOrigin::Internal {
                rel_path: evil.to_string(),
            },
        )
        .unwrap_err();
        assert!(
            matches!(err, IoError::InvalidProject(_)),
            "expected InvalidProject for '{evil:?}', got {err:?}"
        );
    }

    // `save_project` must also reject malicious `source_origin` on internal assets.
    let mut bad_bundle = loaded.clone();
    bad_bundle.project.layers[0].source_origin = Some(AssetOrigin::Internal {
        rel_path: "../../secret.dgn".to_string(),
    });
    assert!(matches!(
        save_project(&pc_b, &bad_bundle),
        Err(IoError::InvalidProject(_))
    ));

    // `adopt_external_asset` must reject traversal in subfolder or filename override.
    let src = root.join("ext_sample.dgn");
    fs::write(&src, b"sample").unwrap();
    assert!(matches!(
        adopt_external_asset(
            &pc_b,
            &src,
            AdoptTargetFolder::Designs,
            Some("../escape"),
            None
        ),
        Err(IoError::InvalidProject(_))
    ));
    assert!(matches!(
        adopt_external_asset(
            &pc_b,
            &src,
            AdoptTargetFolder::Designs,
            None,
            Some("..\\evil.dgn")
        ),
        Err(IoError::InvalidProject(_))
    ));
    assert!(matches!(
        adopt_external_asset(
            &pc_b,
            &src,
            AdoptTargetFolder::Designs,
            None,
            Some("bad\0.dgn")
        ),
        Err(IoError::InvalidProject(_))
    ));

    let _ = fs::remove_dir_all(&root);
}

/// T5: Missing external link loads cleanly (`ExternalLinkStatus::Missing`), supports
/// `rel_path_hint` fallback, and returns to `ExternalLinkStatus::Available` after relink.
#[test]
fn t5_missing_external_link_loads_cleanly_and_relinks() {
    let root = unique_temp_dir("t5_relink");
    let project_dir = root.join("PitRelink");
    let ext_orig = root.join("external_orig");
    let ext_moved = root.join("external_moved");
    fs::create_dir_all(&ext_orig).unwrap();
    fs::create_dir_all(&ext_moved).unwrap();

    let ext_file = ext_orig.join("regional_topo.dgn");
    fs::write(&ext_file, b"regional_topo_bytes").unwrap();
    let ext_sha = compute_file_sha256(&ext_file).unwrap();

    let mut project = Project::new("PitRelink", CrsInfo::default());
    project.external_links.push(ExternalLinkMeta {
        id: "ext_regional".to_string(),
        display_name: "regional_topo.dgn".to_string(),
        origin: AssetOrigin::External {
            abs_path: ext_file.to_string_lossy().into_owned(),
            rel_path_hint: Some("../external_orig/regional_topo.dgn".to_string()),
            writable_unlocked: false,
        },
        last_known_sha256: Some(ext_sha),
    });

    save_project(&project_dir, &ProjectBundle::new(project)).unwrap();

    // Move external file away -> both abs_path and rel_path_hint no longer exist.
    let moved_file = ext_moved.join("regional_topo_v2.dgn");
    fs::rename(&ext_file, &moved_file).unwrap();

    // Project must still load cleanly with status Missing.
    let mut loaded = load_project(&project_dir).unwrap();
    let (_, status) = resolve_asset_path(&project_dir, &loaded.project.external_links[0].origin)
        .expect("missing external link must not fail resolution");
    assert_eq!(status, ExternalLinkStatus::Missing);

    // If abs_path is stale (e.g. different drive/PC) but rel_path_hint resolves, status is Available.
    let hint_only_origin = AssetOrigin::External {
        abs_path: "Z:/nonexistent_drive/regional_topo_v2.dgn".to_string(),
        rel_path_hint: Some("../external_moved/regional_topo_v2.dgn".to_string()),
        writable_unlocked: false,
    };
    let (hint_resolved, hint_status) = resolve_asset_path(&project_dir, &hint_only_origin).unwrap();
    assert_eq!(hint_status, ExternalLinkStatus::Available);
    assert!(hint_resolved.is_file());

    // Relink to new location -> save & reload -> Available.
    loaded.project.external_links[0].origin = AssetOrigin::External {
        abs_path: moved_file.to_string_lossy().into_owned(),
        rel_path_hint: Some("../external_moved/regional_topo_v2.dgn".to_string()),
        writable_unlocked: false,
    };
    save_project(&project_dir, &loaded).unwrap();

    let reloaded = load_project(&project_dir).unwrap();
    let (resolved, status) =
        resolve_asset_path(&project_dir, &reloaded.project.external_links[0].origin).unwrap();
    assert_eq!(status, ExternalLinkStatus::Available);
    assert_eq!(resolved, moved_file);

    let _ = fs::remove_dir_all(&root);
}

/// T6: Adopt / import external asset into `designs/` (root & custom nested subfolder) and
/// `imports/` on-demand, returning `AssetOrigin::Internal` while leaving external source untouched.
#[test]
fn t6_adopt_external_asset_on_demand_designs_and_custom_subfolders() {
    let root = unique_temp_dir("t6_adopt");
    let project_dir = root.join("PitAdopt");
    let ext_dir = root.join("external_sources");
    fs::create_dir_all(&project_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();

    let src_dgn = ext_dir.join("pit8_design.dgn");
    fs::write(&src_dgn, b"external_dgn_payload_v1").unwrap();
    let src_dgn_fp = compute_file_fingerprint(&src_dgn).unwrap();

    let src_csv = ext_dir.join("survey_raw.csv");
    fs::write(&src_csv, b"E,N,Z\n422857,9693835,100\n").unwrap();
    let src_csv_fp = compute_file_fingerprint(&src_csv).unwrap();

    // Folders do not exist before on-demand creation.
    assert!(!project_dir.join(PROJECT_DESIGNS_DIR).exists());
    assert!(!project_dir.join(PROJECT_IMPORTS_DIR).exists());
    assert!(!project_dir.join(PROJECT_EXPORTS_DIR).exists());
    assert!(!project_dir.join(PROJECT_REPORTS_DIR).exists());

    // 1. Adopt directly into designs/
    let origin_root = adopt_external_asset(
        &project_dir,
        &src_dgn,
        AdoptTargetFolder::Designs,
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        origin_root,
        AssetOrigin::Internal {
            rel_path: "designs/pit8_design.dgn".to_string()
        }
    );
    assert_eq!(
        fs::read(project_dir.join("designs/pit8_design.dgn")).unwrap(),
        b"external_dgn_payload_v1"
    );

    // 2. Adopt into custom nested subfolder with filename override
    let origin_nested = adopt_external_asset(
        &project_dir,
        &src_dgn,
        AdoptTargetFolder::Designs,
        Some("pit8/2026-12/rev2"),
        Some("pit8_final.dgn"),
    )
    .unwrap();
    assert_eq!(
        origin_nested,
        AssetOrigin::Internal {
            rel_path: "designs/pit8/2026-12/rev2/pit8_final.dgn".to_string()
        }
    );
    assert_eq!(
        fs::read(project_dir.join("designs/pit8/2026-12/rev2/pit8_final.dgn")).unwrap(),
        b"external_dgn_payload_v1"
    );

    // 3. Adopt raw survey file into imports/ with custom subfolder
    let origin_import = adopt_external_asset(
        &project_dir,
        &src_csv,
        AdoptTargetFolder::Imports,
        Some("survey/dec"),
        None,
    )
    .unwrap();
    assert_eq!(
        origin_import,
        AssetOrigin::Internal {
            rel_path: "imports/survey/dec/survey_raw.csv".to_string()
        }
    );
    assert_eq!(
        fs::read(project_dir.join("imports/survey/dec/survey_raw.csv")).unwrap(),
        b"E,N,Z\n422857,9693835,100\n"
    );

    // External sources remain 100% untouched.
    assert_eq!(compute_file_fingerprint(&src_dgn).unwrap(), src_dgn_fp);
    assert_eq!(compute_file_fingerprint(&src_csv).unwrap(), src_csv_fp);
    assert_eq!(count_tmp_files_recursive(&project_dir), 0);

    // Duplicate adopt to same destination must not silently overwrite.
    assert!(matches!(
        adopt_external_asset(
            &project_dir,
            &src_dgn,
            AdoptTargetFolder::Designs,
            Some("pit8/2026-12/rev2"),
            Some("pit8_final.dgn"),
        ),
        Err(IoError::InvalidProject(_))
    ));

    // On-demand export directories (`exports/` and `reports/`).
    let dxf_dir = ensure_export_dir(&project_dir, ExportCategory::CadDxf).unwrap();
    let rpt_dir = ensure_export_dir(&project_dir, ExportCategory::ReportCsvOrExcel).unwrap();
    assert_eq!(dxf_dir, project_dir.join(PROJECT_EXPORTS_DIR));
    assert_eq!(rpt_dir, project_dir.join(PROJECT_REPORTS_DIR));
    assert!(dxf_dir.is_dir());
    assert!(rpt_dir.is_dir());

    let _ = fs::remove_dir_all(&root);
}

/// T7: Three-layer `.dgn` save protection:
/// - 7 consecutive saves retain exact 5 newest backups in `.havex/backups/`
/// - external modification triggers `ExternalModificationConflict` without overwriting
/// - atomic write leaves zero `.tmp` files behind
#[test]
fn t7_safe_write_three_layer_dgn_protection() {
    let root = unique_temp_dir("t7_safe_write");
    let project_dir = root.join("PitSafeWrite");
    let target = project_dir.join("designs/pit8.dgn");
    let sibling_target = project_dir.join("designs/pit8_other.dgn");
    let backups = project_dir
        .join(HAVEX_INTERNAL_DIR)
        .join(PROJECT_BACKUPS_DIR);

    let mut opts = SafeWriteOptions {
        backup_dir: Some(backups.clone()),
        max_backups: DEFAULT_MAX_BACKUPS,
        expected_fingerprint: None,
    };

    // Create a sibling file with overlapping stem prefix to ensure backup pruning is stem-scoped.
    let sib_fp = safe_write_bytes_with_backup(&sibling_target, b"other-v0", &opts).unwrap();
    let _ = safe_write_bytes_with_backup(
        &sibling_target,
        b"other-v1",
        &SafeWriteOptions {
            backup_dir: Some(backups.clone()),
            max_backups: DEFAULT_MAX_BACKUPS,
            expected_fingerprint: Some(sib_fp),
        },
    )
    .unwrap();

    // Initial write + 7 consecutive saves -> 7 backups created for `pit8.dgn`, 5 newest retained.
    let mut fp = safe_write_bytes_with_backup(&target, b"version-0", &opts).unwrap();
    for i in 1..=7u32 {
        opts.expected_fingerprint = Some(fp);
        let payload = format!("version-{i}");
        fp = safe_write_bytes_with_backup(&target, payload.as_bytes(), &opts).unwrap();
    }

    assert_eq!(fs::read(&target).unwrap(), b"version-7");
    assert_eq!(count_tmp_files_recursive(&project_dir), 0);

    let mut pit8_backups: Vec<(String, Vec<u8>)> = fs::read_dir(&backups)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("pit8_") && !name.starts_with("pit8_other_") {
                Some((name, fs::read(e.path()).unwrap()))
            } else {
                None
            }
        })
        .collect();
    pit8_backups.sort_by(|a, b| a.0.cmp(&b.0));

    // Exact 5 newest backups retained (prior versions 2, 3, 4, 5, 6 before save 7).
    assert_eq!(pit8_backups.len(), 5);
    let retained_payloads: Vec<String> = pit8_backups
        .iter()
        .map(|(_, bytes)| String::from_utf8(bytes.clone()).unwrap())
        .collect();
    assert_eq!(
        retained_payloads,
        vec![
            "version-2",
            "version-3",
            "version-4",
            "version-5",
            "version-6",
        ]
    );

    // Sibling backup for `pit8_other.dgn` must remain untouched.
    let other_backups = fs::read_dir(&backups)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("pit8_other_"))
        .count();
    assert_eq!(other_backups, 1);

    // External modification must trigger ExternalModificationConflict without overwriting.
    fs::write(&target, b"edited_by_minescape_externally").unwrap();
    opts.expected_fingerprint = Some(fp.clone());
    let conflict = safe_write_bytes_with_backup(&target, b"havex_overwrite_attempt", &opts);
    assert!(matches!(
        conflict,
        Err(IoError::ExternalModificationConflict { ref path }) if path == &target
    ));
    assert_eq!(
        fs::read(&target).unwrap(),
        b"edited_by_minescape_externally"
    );
    assert_eq!(count_tmp_files_recursive(&project_dir), 0);

    // Deleting target while expected_fingerprint is set also triggers ExternalModificationConflict.
    fs::remove_file(&target).unwrap();
    let deleted_conflict = safe_write_bytes_with_backup(&target, b"havex_after_delete", &opts);
    assert!(matches!(
        deleted_conflict,
        Err(IoError::ExternalModificationConflict { .. })
    ));
    assert!(!target.exists());

    let _ = fs::remove_dir_all(&root);
}

/// Strictly read-only verification on the local MineScape project sample (`SNK_P8_14_UG_SEP26`).
///
/// Marked `#[ignore]` so `cargo test --workspace` remains hermetic across machines without
/// local mining datasets. Run explicitly with:
/// `cargo test -p havex-io --test project_storage_v2 local_minescape_snk_p8_14_ug_sep26_readonly_zero_mutation -- --ignored --nocapture`
#[test]
#[ignore = "depends on local MineScape project folder outside repository"]
fn local_minescape_snk_p8_14_ug_sep26_readonly_zero_mutation() {
    let sample_dir = Path::new(r"E:\10. Projects\01. Minescape\Pit 8-14\SNK_P8_14_UG_SEP26");
    assert!(
        sample_dir.is_dir(),
        "local MineScape sample directory not found: {}",
        sample_dir.display()
    );

    let had_havex_before = sample_dir.join(HAVEX_INTERNAL_DIR).exists();
    let before = snapshot_tree(sample_dir);

    let open_kind = detect_project_folder(sample_dir);
    assert_eq!(open_kind, ProjectOpenKind::MinescapeSidecarNew);

    let mns_meta = parse_mnsproject_file(&sample_dir.join(MINESCAPE_PROJECT_FILE)).unwrap();
    let origin = mns_meta
        .origin
        .expect("local .mnsproject must define origin");
    assert!(origin.iter().all(|v| v.is_finite()));

    let bundle = load_project(sample_dir).unwrap();
    assert_eq!(bundle.project.mode, ProjectMode::MinescapeSidecar);
    assert_eq!(bundle.project.project_origin, Some(origin));

    let entries =
        list_project_workspace_entries(sample_dir, ProjectMode::MinescapeSidecar).unwrap();
    assert!(
        !entries.is_empty(),
        "expected non-empty MineScape workspace entries"
    );
    assert!(
        !entries.iter().any(|e| e.name == HAVEX_INTERNAL_DIR),
        ".havex must not appear in workspace entries"
    );

    let had_havex_after = sample_dir.join(HAVEX_INTERNAL_DIR).exists();
    let after = snapshot_tree(sample_dir);

    assert_eq!(had_havex_before, had_havex_after);
    assert!(
        !had_havex_after,
        ".havex/ must not be created during read-only inspection"
    );
    assert_eq!(
        before, after,
        "zero byte mutation violated on local MineScape sample directory"
    );

    println!(
        "SNK_P8_14_UG_SEP26 read-only OK: entries={}, top_folders={:?}, origin={:?}, dgn_unit={:?}, description={:?}, total_snapshot_nodes={}, havex_before={}, havex_after={}",
        entries.len(),
        entries
            .iter()
            .filter(|e| e.is_dir)
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>(),
        origin,
        mns_meta.dgn_unit,
        mns_meta.description,
        before.len(),
        had_havex_before,
        had_havex_after,
    );
}
