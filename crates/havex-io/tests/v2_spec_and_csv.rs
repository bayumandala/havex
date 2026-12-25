#![allow(clippy::unwrap_used)]

use havex_domain::{
    populate_elevation_slices, BenchDirection, BenchNameReference, BoundarySelection, CsvDelimiter,
    CutFillSpec, ExportConventions, FormSpecEnvelope, FormSpecError, FormSpecPayload,
    MultiSeamConfig, MultiSeamSrBlockReport, MultiSeamSrRecipe, MultiSeamSrReport, MultiSeamSrSpec,
    OverdigSpec, PopulateBenchPreset, SeamReport, SeamSpecEntry, SpecBoundaryMode, UnitSettings,
    VolumeConfig, VolumeRecipe, VolumeReport, VolumeRowReport, FORM_SPEC_SCHEMA_VERSION,
    SPEC_FORM_MULTI_SEAM_SR, SPEC_FORM_OVERDIG, SPEC_FORM_VOLUME_CUT_FILL,
    SPEC_SUBCATEGORY_CALCULATE,
};
use havex_geom::{ElevationSlice, MultiSeamGeomResult, SeamGeomResult, TinVolumeResult};
use havex_io::{
    list_form_specs, list_spec_forms, list_spec_subcategories, load_form_spec_from_path,
    load_form_spec_from_project, save_form_spec_to_path, save_form_spec_to_project,
    write_multi_seam_sr_csv_writer, write_multi_seam_sr_csv_writer_with_options,
    write_volume_report_csv_writer, write_volume_report_csv_writer_with_options, IoError,
    PROJECT_SPECS_DIR,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_test_dir(tag: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("havex_v2_{tag}_{}_{}", std::process::id(), seq));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn populate_slices_top_bottom_up_down_zero_negative_decimal_padding() {
    // Down + Top + padding 3 + P/M crossing zero
    let down_top = PopulateBenchPreset {
        start_elevation: 15.0,
        end_elevation: -10.0,
        bench_height: 5.0,
        direction: BenchDirection::Down,
        name_reference: BenchNameReference::Top,
        positive_prefix: "P".to_string(),
        negative_prefix: "M".to_string(),
        zero_padding: 3,
    };
    let slices = populate_elevation_slices(&down_top).unwrap();
    let labels: Vec<&str> = slices.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, vec!["P015", "P010", "P005", "P000", "M005"]);
    assert_eq!(slices[3].min_z, -5.0);
    assert_eq!(slices[3].max_z, 0.0);

    // Up + Bottom + padding 0 + empty positive prefix + "-" negative prefix
    let up_bottom = PopulateBenchPreset {
        start_elevation: -10.0,
        end_elevation: 10.0,
        bench_height: 5.0,
        direction: BenchDirection::Up,
        name_reference: BenchNameReference::Bottom,
        positive_prefix: String::new(),
        negative_prefix: "-".to_string(),
        zero_padding: 0,
    };
    let slices_ub = populate_elevation_slices(&up_bottom).unwrap();
    let labels_ub: Vec<&str> = slices_ub.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels_ub, vec!["-10", "-5", "0", "5"]);

    // Decimal bench height 2.5 with padding 3
    let dec = PopulateBenchPreset {
        start_elevation: 5.0,
        end_elevation: -2.5,
        bench_height: 2.5,
        direction: BenchDirection::Down,
        name_reference: BenchNameReference::Top,
        positive_prefix: "P".to_string(),
        negative_prefix: "M".to_string(),
        zero_padding: 3,
    };
    let slices_dec = populate_elevation_slices(&dec).unwrap();
    let labels_dec: Vec<&str> = slices_dec.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels_dec, vec!["P005", "P002.5", "P000"]);

    // Invalid inputs
    assert!(matches!(
        populate_elevation_slices(&PopulateBenchPreset {
            bench_height: 0.0,
            ..down_top.clone()
        }),
        Err(FormSpecError::InvalidBenchHeight(_))
    ));
    assert!(matches!(
        populate_elevation_slices(&PopulateBenchPreset {
            start_elevation: 10.0,
            end_elevation: 10.0,
            ..down_top
        }),
        Err(FormSpecError::EmptyElevationRange { .. })
    ));
}

#[test]
fn hvxspec_roundtrip_all_forms_and_listing() {
    let root = temp_test_dir("roundtrip");

    // Empty project returns empty lists cleanly.
    assert!(list_spec_subcategories(&root).unwrap().is_empty());
    assert!(list_spec_forms(&root, SPEC_SUBCATEGORY_CALCULATE)
        .unwrap()
        .is_empty());
    assert!(
        list_form_specs(&root, SPEC_SUBCATEGORY_CALCULATE, SPEC_FORM_VOLUME_CUT_FILL)
            .unwrap()
            .is_empty()
    );

    // 1. Cut/Fill spec
    let cf_env = FormSpecEnvelope::new(
        "bpratama",
        "2026-12-25T01:00:00Z",
        FormSpecPayload::CutFill(CutFillSpec {
            top_surface_name: Some("topo_dec26".to_string()),
            bottom_surface_name: Some("pit_design_p8".to_string()),
            boundary_mode: SpecBoundaryMode::SelectedFeatures,
            boundary_layer_name: Some("master_block_p814".to_string()),
            boundary_labels: vec!["BLK_A".to_string(), "BLK_B".to_string()],
            elevation_breakdown_enabled: true,
            elevation_slices: vec![
                ElevationSlice {
                    label: "P120".to_string(),
                    min_z: 115.0,
                    max_z: 120.0,
                },
                ElevationSlice {
                    label: "P115".to_string(),
                    min_z: 110.0,
                    max_z: 115.0,
                },
            ],
            populate_preset: Some(PopulateBenchPreset::default()),
        }),
    );
    let cf_path = save_form_spec_to_project(&root, &cf_env).unwrap();
    assert_eq!(
        cf_path,
        root.join(PROJECT_SPECS_DIR)
            .join(SPEC_SUBCATEGORY_CALCULATE)
            .join(SPEC_FORM_VOLUME_CUT_FILL)
            .join("bpratama.hvxspec")
    );

    // Verify exact Section 5.2 JSON structure (flat payload, no wrapper tag).
    let raw_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cf_path).unwrap()).unwrap();
    assert_eq!(raw_json["schema_version"], 1);
    assert_eq!(raw_json["subcategory"], "calculate");
    assert_eq!(raw_json["form"], "volume_cut_fill");
    assert_eq!(raw_json["name"], "bpratama");
    assert_eq!(raw_json["payload"]["top_surface_name"], "topo_dec26");
    assert_eq!(raw_json["payload"]["boundary_mode"], "selected_features");

    let cf_loaded = load_form_spec_from_project(
        &root,
        SPEC_SUBCATEGORY_CALCULATE,
        SPEC_FORM_VOLUME_CUT_FILL,
        "bpratama",
    )
    .unwrap();
    assert_eq!(cf_loaded, cf_env);

    // Also allow passing `.hvxspec` suffix without doubling it.
    let cf_loaded_with_ext = load_form_spec_from_project(
        &root,
        SPEC_SUBCATEGORY_CALCULATE,
        SPEC_FORM_VOLUME_CUT_FILL,
        "bpratama.hvxspec",
    )
    .unwrap();
    assert_eq!(cf_loaded_with_ext, cf_env);

    // Save a second Cut/Fill spec to test alphabetical listing.
    let cf_alpha = FormSpecEnvelope::new(
        "alpha_pit",
        "2026-12-25T01:05:00Z",
        FormSpecPayload::CutFill(CutFillSpec::default()),
    );
    save_form_spec_to_project(&root, &cf_alpha).unwrap();

    // 2. Multi-Seam SR spec
    let sr_env = FormSpecEnvelope::new(
        "pit8_sr",
        "2026-12-25T01:10:00Z",
        FormSpecPayload::MultiSeamSr(MultiSeamSrSpec {
            topo_surface_name: Some("topo".to_string()),
            pit_base_surface_name: Some("pit_base".to_string()),
            seams: vec![SeamSpecEntry {
                name: "S1".to_string(),
                roof_surface_name: Some("s1_roof".to_string()),
                floor_surface_name: Some("s1_floor".to_string()),
                sg: 1.35,
                recovery: 0.95,
                cot_m: 0.3,
            }],
            boundary_mode: SpecBoundaryMode::AllInLayer,
            boundary_layer_name: Some("blocks".to_string()),
            boundary_labels: Vec::new(),
            elevation_breakdown_enabled: true,
            elevation_slices: vec![ElevationSlice {
                label: "P050".to_string(),
                min_z: 45.0,
                max_z: 50.0,
            }],
            populate_preset: None,
        }),
    );
    save_form_spec_to_project(&root, &sr_env).unwrap();
    let sr_loaded = load_form_spec_from_project(
        &root,
        SPEC_SUBCATEGORY_CALCULATE,
        SPEC_FORM_MULTI_SEAM_SR,
        "pit8_sr",
    )
    .unwrap();
    assert_eq!(sr_loaded, sr_env);

    // 3. Overdig spec
    let od_env = FormSpecEnvelope::new(
        "floor_check",
        "2026-12-25T01:15:00Z",
        FormSpecPayload::Overdig(OverdigSpec {
            actual_surface_name: Some("actual_dec26".to_string()),
            design_surface_name: Some("design_p8".to_string()),
            tolerance_m: 0.25,
            boundary_mode: SpecBoundaryMode::None,
            boundary_layer_name: None,
            boundary_labels: Vec::new(),
        }),
    );
    save_form_spec_to_project(&root, &od_env).unwrap();
    let od_loaded = load_form_spec_from_project(
        &root,
        SPEC_SUBCATEGORY_CALCULATE,
        SPEC_FORM_OVERDIG,
        "floor_check",
    )
    .unwrap();
    assert_eq!(od_loaded, od_env);

    // Listing checks
    assert_eq!(
        list_spec_subcategories(&root).unwrap(),
        vec!["calculate".to_string()]
    );
    assert_eq!(
        list_spec_forms(&root, SPEC_SUBCATEGORY_CALCULATE).unwrap(),
        vec![
            "multi_seam_sr".to_string(),
            "overdig".to_string(),
            "volume_cut_fill".to_string()
        ]
    );
    assert_eq!(
        list_form_specs(&root, SPEC_SUBCATEGORY_CALCULATE, SPEC_FORM_VOLUME_CUT_FILL).unwrap(),
        vec!["alpha_pit".to_string(), "bpratama".to_string()]
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn hvxspec_rejects_unsupported_schema_version_and_path_traversal() {
    let root = temp_test_dir("errors");

    // Unsupported schema_version (even with unknown/future payload shape)
    let future_path = root.join("future.hvxspec");
    fs::write(
        &future_path,
        "\u{FEFF}{\"schema_version\": 99, \"future_field\": true}",
    )
    .unwrap();
    let err = load_form_spec_from_path(&future_path).unwrap_err();
    assert!(matches!(
        err,
        IoError::UnsupportedSchemaVersion {
            context: ".hvxspec",
            found: 99,
            supported: FORM_SPEC_SCHEMA_VERSION,
        }
    ));

    // Path traversal & illegal characters on save/load
    for bad_name in [
        "../evil",
        "..\\evil",
        "a/b",
        "a\\b",
        "bad:name",
        "bad*name",
        "bad?name",
        ".hidden",
        "trailing.",
        " leading",
        "",
        ".hvxspec",
    ] {
        let env = FormSpecEnvelope::new(
            bad_name,
            "2026-12-25T01:00:00Z",
            FormSpecPayload::Overdig(OverdigSpec::default()),
        );
        assert!(
            save_form_spec_to_project(&root, &env).is_err(),
            "expected save error for bad name '{bad_name}'"
        );
        assert!(
            load_form_spec_from_project(
                &root,
                SPEC_SUBCATEGORY_CALCULATE,
                SPEC_FORM_OVERDIG,
                bad_name
            )
            .is_err(),
            "expected load error for bad name '{bad_name}'"
        );
    }

    // Bad subcategory / form
    assert!(list_spec_forms(&root, "../etc").is_err());
    assert!(list_form_specs(&root, "calculate", "../overdig").is_err());

    // UTF-8 BOM valid file loads cleanly
    let valid_path = root.join("bom_valid.hvxspec");
    let valid_env = FormSpecEnvelope::new(
        "bom_valid",
        "2026-12-25T01:00:00Z",
        FormSpecPayload::Overdig(OverdigSpec::default()),
    );
    save_form_spec_to_path(&valid_path, &valid_env).unwrap();
    let content = fs::read_to_string(&valid_path).unwrap();
    fs::write(&valid_path, format!("\u{FEFF}{content}")).unwrap();
    assert_eq!(load_form_spec_from_path(&valid_path).unwrap(), valid_env);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn csv_volume_elevation_flat_table_and_backward_compatibility() {
    let recipe = VolumeRecipe {
        computed_at_unix: 0,
        config: VolumeConfig {
            top_source: "topo.dxf".to_string(),
            bottom_source: "pit.dxf".to_string(),
            boundary_source: None,
            boundary_selection: BoundarySelection::None,
            per_boundary: false,
            grid_check_cell_size: None,
        },
    };

    // 1. Non-elevation report keeps legacy header verbatim.
    let legacy_row = VolumeRowReport::from_result(
        "GLOBAL",
        TinVolumeResult {
            cut_volume_bcm: 100.0,
            fill_volume_bcm: 20.0,
            net_volume_bcm: 80.0,
            cut_area_m2: 50.0,
            fill_area_m2: 10.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: 60.0,
            boundary_area_m2: None,
            uncovered_area_m2: 0.0,
        },
    );
    let legacy_report = VolumeReport {
        recipe: recipe.clone(),
        rows: vec![legacy_row.clone()],
        total: legacy_row,
        grid_sanity: None,
        elapsed_ms: 1.0,
    };
    let mut legacy_buf = Vec::new();
    write_volume_report_csv_writer(&mut legacy_buf, &legacy_report).unwrap();
    let legacy_text = String::from_utf8(legacy_buf).unwrap();
    let legacy_lines: Vec<&str> = legacy_text.lines().collect();
    assert_eq!(legacy_lines.len(), 2);
    assert_eq!(
        legacy_lines[0],
        "label,cut_volume_bcm,fill_volume_bcm,net_volume_bcm,cut_area_m2,fill_area_m2,coplanar_area_m2,covered_area_m2,boundary_area_m2,uncovered_area_m2"
    );

    // 2. Elevation breakdown report emits flat table with bench_label,min_z,max_z.
    let s1 = ElevationSlice {
        label: "P010".to_string(),
        min_z: 5.0,
        max_z: 10.0,
    };
    let s2 = ElevationSlice {
        label: "P005".to_string(),
        min_z: 0.0,
        max_z: 5.0,
    };
    let r1 = VolumeRowReport::from_elevation_result(
        "BLK_A",
        &s1,
        TinVolumeResult {
            cut_volume_bcm: 60.0,
            net_volume_bcm: 60.0,
            cut_area_m2: 30.0,
            covered_area_m2: 30.0,
            ..TinVolumeResult::default()
        },
    );
    let r2 = VolumeRowReport::from_elevation_result(
        "BLK_A",
        &s2,
        TinVolumeResult {
            cut_volume_bcm: 40.0,
            fill_volume_bcm: 20.0,
            net_volume_bcm: 20.0,
            cut_area_m2: 20.0,
            fill_area_m2: 10.0,
            covered_area_m2: 30.0,
            ..TinVolumeResult::default()
        },
    );
    let total = VolumeRowReport::from_result(
        "TOTAL",
        TinVolumeResult {
            cut_volume_bcm: 100.0,
            fill_volume_bcm: 20.0,
            net_volume_bcm: 80.0,
            cut_area_m2: 50.0,
            fill_area_m2: 10.0,
            covered_area_m2: 60.0,
            ..TinVolumeResult::default()
        },
    );
    let elev_report = VolumeReport {
        recipe,
        rows: vec![r1, r2],
        total,
        grid_sanity: None,
        elapsed_ms: 1.5,
    };
    let mut elev_buf = Vec::new();
    write_volume_report_csv_writer(&mut elev_buf, &elev_report).unwrap();
    let elev_text = String::from_utf8(elev_buf).unwrap();
    let elev_lines: Vec<&str> = elev_text.lines().collect();
    assert_eq!(elev_lines.len(), 4);
    assert_eq!(
        elev_lines[0],
        "label,bench_label,min_z,max_z,cut_volume_bcm,fill_volume_bcm,net_volume_bcm,cut_area_m2,fill_area_m2,coplanar_area_m2,covered_area_m2,boundary_area_m2,uncovered_area_m2"
    );
    assert!(elev_lines[1].starts_with("BLK_A,P010,5.000000,10.000000,60.000000,"));
    assert!(elev_lines[2].starts_with("BLK_A,P005,0.000000,5.000000,40.000000,20.000000,"));
    assert!(elev_lines[3].starts_with("TOTAL,,,,100.000000,20.000000,80.000000,"));

    // Verify _with_options as well
    let mut opt_buf = Vec::new();
    let export = ExportConventions {
        csv_delimiter: CsvDelimiter::Semicolon,
        csv_decimals: 2,
        ..ExportConventions::default()
    };
    write_volume_report_csv_writer_with_options(
        &mut opt_buf,
        &elev_report,
        &UnitSettings::default(),
        &export,
    )
    .unwrap();
    let opt_text = String::from_utf8(opt_buf).unwrap();
    let opt_lines: Vec<&str> = opt_text.lines().collect();
    assert_eq!(opt_lines.len(), 4);
    assert!(opt_lines[0].starts_with("label;bench_label;min_z;max_z;cut_volume_bcm;"));
    assert!(opt_lines[1].starts_with("BLK_A;P010;5.00;10.00;60.00;"));
}

#[test]
fn csv_multi_seam_sr_elevation_flat_table_and_na_sr() {
    let s1 = ElevationSlice {
        label: "P020".to_string(),
        min_z: 10.0,
        max_z: 20.0,
    };
    let s2 = ElevationSlice {
        label: "P010".to_string(),
        min_z: 0.0,
        max_z: 10.0,
    };

    // Bench 1: overburden only (no coal -> SR = None -> "N/A")
    let b1 = MultiSeamSrBlockReport::from_elevation_result(
        "ALL",
        &s1,
        MultiSeamGeomResult {
            total_excavation_bcm: 1000.0,
            total_coal_bcm: 0.0,
            total_coal_ton: 0.0,
            waste_bcm: 1000.0,
            stripping_ratio: None,
            global_covered_area_m2: 100.0,
            cut_footprint_area_m2: 100.0,
            boundary_area_m2: None,
            global_uncovered_area_m2: 0.0,
            seams: vec![SeamGeomResult {
                name: "S1".to_string(),
                sg: 1.3,
                recovery: 1.0,
                cot: 0.3,
                coal_volume_bcm: 0.0,
                coal_tonnage_mt: 0.0,
                coal_area_m2: 0.0,
                below_cot_volume_bcm: 0.0,
                below_cot_area_m2: 0.0,
                seam_covered_area_m2: 100.0,
                seam_uncovered_area_m2: 0.0,
                inverted_area_m2: 0.0,
                overlap_clamped_area_m2: 0.0,
            }],
            warnings: Vec::new(),
        },
    );

    // Bench 2: coal present (SR = 500 / 260)
    let b2 = MultiSeamSrBlockReport::from_elevation_result(
        "ALL",
        &s2,
        MultiSeamGeomResult {
            total_excavation_bcm: 700.0,
            total_coal_bcm: 200.0,
            total_coal_ton: 260.0,
            waste_bcm: 500.0,
            stripping_ratio: Some(500.0 / 260.0),
            global_covered_area_m2: 100.0,
            cut_footprint_area_m2: 100.0,
            boundary_area_m2: None,
            global_uncovered_area_m2: 0.0,
            seams: vec![SeamGeomResult {
                name: "S1".to_string(),
                sg: 1.3,
                recovery: 1.0,
                cot: 0.3,
                coal_volume_bcm: 200.0,
                coal_tonnage_mt: 260.0,
                coal_area_m2: 100.0,
                below_cot_volume_bcm: 0.0,
                below_cot_area_m2: 0.0,
                seam_covered_area_m2: 100.0,
                seam_uncovered_area_m2: 0.0,
                inverted_area_m2: 0.0,
                overlap_clamped_area_m2: 0.0,
            }],
            warnings: Vec::new(),
        },
    );

    let total = MultiSeamSrBlockReport {
        label: "TOTAL".to_string(),
        bench_label: None,
        min_z: None,
        max_z: None,
        total_excavation_bcm: 1700.0,
        total_coal_bcm: 200.0,
        total_coal_ton: 260.0,
        waste_bcm: 1500.0,
        stripping_ratio: Some(1500.0 / 260.0),
        global_covered_area_m2: 100.0,
        cut_footprint_area_m2: 100.0,
        boundary_area_m2: None,
        global_uncovered_area_m2: 0.0,
        seams: vec![SeamReport {
            seam_name: "S1".to_string(),
            sg: 1.3,
            recovery: 1.0,
            cot_m: 0.3,
            coal_volume_bcm: 200.0,
            coal_tonnage_mt: 260.0,
            coal_area_m2: 100.0,
            below_cot_bcm: 0.0,
            below_cot_area_m2: 0.0,
            seam_covered_area_m2: 100.0,
            seam_uncovered_area_m2: 0.0,
            inverted_area_m2: 0.0,
            overlap_clamped_area_m2: 0.0,
        }],
        warnings: Vec::new(),
    };

    let report = MultiSeamSrReport {
        recipe: MultiSeamSrRecipe {
            computed_at_unix: 0,
            config: MultiSeamConfig {
                topo_source: "topo.dxf".to_string(),
                pit_base_source: "pit.dxf".to_string(),
                topo_layers: Vec::new(),
                pit_base_layers: Vec::new(),
                topo_from_3dface: false,
                pit_base_from_3dface: false,
                seams: Vec::new(),
                boundary_source: None,
                boundary_selection: BoundarySelection::None,
                per_boundary: false,
            },
        },
        rows: vec![b1, b2],
        total,
        elapsed_ms: 2.0,
    };

    let mut buf = Vec::new();
    write_multi_seam_sr_csv_writer(&mut buf, &report).unwrap();
    let text = String::from_utf8(buf).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    // 1 header + 3 summary rows + 1 blank + 1 seam header + 3 seam rows = 9 lines
    assert_eq!(lines.len(), 9);
    assert_eq!(
        lines[0],
        "label,bench_label,min_z,max_z,total_excavation_bcm,total_coal_bcm,total_coal_ton,waste_bcm,stripping_ratio,global_covered_area_m2,cut_footprint_area_m2,boundary_area_m2,global_uncovered_area_m2"
    );
    assert!(lines[1].starts_with(
        "ALL,P020,10.000000,20.000000,1000.000000,0.000000,0.000000,1000.000000,N/A,"
    ));
    assert!(lines[2]
        .starts_with("ALL,P010,0.000000,10.000000,700.000000,200.000000,260.000000,500.000000,"));
    assert!(lines[3].starts_with("TOTAL,,,,1700.000000,200.000000,260.000000,1500.000000,"));
    assert_eq!(
        lines[5],
        "label,bench_label,min_z,max_z,seam_name,sg,recovery,cot_m,coal_volume_bcm,coal_tonnage_mt,below_cot_bcm,seam_covered_area_m2,seam_uncovered_area_m2,inverted_area_m2,overlap_clamped_area_m2"
    );
    assert!(lines[6].starts_with("ALL,P020,10.000000,20.000000,S1,"));
    assert!(lines[7].starts_with("ALL,P010,0.000000,10.000000,S1,"));
    assert!(lines[8].starts_with("TOTAL,,,,S1,"));

    // Verify _with_options as well
    let mut opt_buf = Vec::new();
    write_multi_seam_sr_csv_writer_with_options(
        &mut opt_buf,
        &report,
        &UnitSettings::default(),
        &ExportConventions::default(),
    )
    .unwrap();
    let opt_text = String::from_utf8(opt_buf).unwrap();
    let opt_lines: Vec<&str> = opt_text.lines().collect();
    assert_eq!(opt_lines.len(), 9);
    assert!(opt_lines[0].starts_with("label,bench_label,min_z,max_z,total_excavation_bcm,"));
    assert!(opt_lines[1].contains(",N/A,"));
    assert!(opt_lines[5].starts_with("label,bench_label,min_z,max_z,seam_name,"));
}
