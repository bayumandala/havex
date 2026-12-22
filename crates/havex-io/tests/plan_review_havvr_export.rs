#![allow(clippy::unwrap_used, clippy::expect_used)]

use base64::{engine::general_purpose::STANDARD as BASE64_STD, Engine as _};
use havex_domain::{
    CustomOverlaySpec, GeoRefCalibration, OverlayDashStyle, PlanReviewSummaryReport,
};
use havex_geom::{
    build_cdt, compute_plan_review, BoundaryFeature, BoundaryPolygon, PlanReviewMode,
    PlanReviewOptions, TinMesh, Vec2, Vec3,
};
use havex_io::{
    apply_gps_zip_suffix, decode_mask_zlib, decode_q16_zlib, decode_tin_u16_zlib, encode_mask_zlib,
    encode_q16_zlib, encode_tin_u16_zlib, export_plan_review_zip, ExtraSectionSurfaceInput,
    PlanReviewExportInput, Q16ZlibArray, TinU16ZlibSurface, PRESENTATION_MAP_HEIGHT_PX,
    PRESENTATION_MAP_WIDTH_PX, Q16_DEFAULT_SCALE_M, ZIP_BUDGET_HARD_MAX_BYTES,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::PathBuf;
use zip::ZipArchive;

const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "havex_plan_review_test_{tag}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_grid_tin(
    x0: f64,
    y0: f64,
    w: f64,
    h: f64,
    nx: usize,
    ny: usize,
    z_fn: impl Fn(f64, f64) -> f64,
) -> TinMesh {
    let mut pts = Vec::with_capacity(nx * ny);
    for r in 0..ny {
        for c in 0..nx {
            let x = x0 + (c as f64) * (w / ((nx - 1) as f64));
            let y = y0 + (r as f64) * (h / ((ny - 1) as f64));
            pts.push(Vec3::new(x, y, z_fn(x, y)));
        }
    }
    build_cdt(&pts, &[], 1e-10).unwrap()
}

fn read_png_dimensions(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.len() >= 24);
    assert_eq!(&bytes[0..8], PNG_SIG);
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (w, h)
}

#[test]
fn q16_zlib_round_trip_with_nan_and_large_span() {
    let vals = vec![f64::NAN, -12.34, 0.0, 5.67, 102.45, f64::NAN, -0.01, 88.88];
    let enc = encode_q16_zlib(&vals, Q16_DEFAULT_SCALE_M).unwrap();
    assert!((enc.scale - 0.01).abs() < 1e-12);
    let dec = decode_q16_zlib(&enc, vals.len()).unwrap();
    assert_eq!(dec.len(), vals.len());
    assert!(dec[0].is_nan());
    assert!(dec[5].is_nan());
    for i in [1, 2, 3, 4, 6, 7] {
        assert!(
            (dec[i] - vals[i]).abs() <= 0.011,
            "idx {i}: {} vs {}",
            dec[i],
            vals[i]
        );
    }

    // All-NaN edge case.
    let all_nan = vec![f64::NAN; 12];
    let enc_nan = encode_q16_zlib(&all_nan, Q16_DEFAULT_SCALE_M).unwrap();
    let dec_nan = decode_q16_zlib(&enc_nan, all_nan.len()).unwrap();
    assert!(dec_nan.iter().all(|v| v.is_nan()));

    // Large span (> 655 m) triggers dynamic scale > 0.01.
    let wide = vec![-1000.0, 0.0, 2500.0];
    let enc_wide = encode_q16_zlib(&wide, Q16_DEFAULT_SCALE_M).unwrap();
    assert!(enc_wide.scale > 0.01);
    let dec_wide = decode_q16_zlib(&enc_wide, wide.len()).unwrap();
    for i in 0..wide.len() {
        assert!((dec_wide[i] - wide[i]).abs() <= enc_wide.scale);
    }
}

#[test]
fn mask_zlib_round_trip() {
    let mask = vec![0u8, 1, 1, 0, 1, 0, 0, 1, 1];
    let enc = encode_mask_zlib(&mask).unwrap();
    let dec = decode_mask_zlib(&enc, mask.len()).unwrap();
    assert_eq!(dec, mask);
}

#[test]
fn tin_u16_zlib_round_trip_utm_coords() {
    let x0 = 420_000.0;
    let y0 = 9_689_000.0;
    let tin = make_grid_tin(x0, y0, 100.0, 80.0, 5, 5, |x, y| {
        50.0 + 0.02 * (x - x0) - 0.01 * (y - y0)
    });
    let extent = [x0 + 10.0, y0 + 10.0, x0 + 90.0, y0 + 70.0];
    let enc = encode_tin_u16_zlib(&tin, Some(extent)).unwrap().unwrap();
    assert!(enc.nv >= 3 && enc.nv <= 65_535);
    assert!(enc.nt >= 1);
    assert!(enc.xy_scale >= 0.05);
    assert!(enc.z_scale >= 0.01);

    let (verts, tris) = decode_tin_u16_zlib(&enc).unwrap();
    assert_eq!(verts.len(), enc.nv);
    assert_eq!(tris.len(), enc.nt);
    for t in &tris {
        assert!((t[0] as usize) < verts.len());
        assert!((t[1] as usize) < verts.len());
        assert!((t[2] as usize) < verts.len());
    }
}

#[test]
fn end_to_end_report_and_viewer_zip_cut_and_fill_with_gps_and_overlays() {
    let dir = temp_test_dir("e2e_bundles");
    let x0 = 420_000.0;
    let y0 = 9_689_000.0;

    let topo_prev = make_grid_tin(x0, y0, 100.0, 100.0, 6, 6, |_, _| 100.0);
    let design_cut = make_grid_tin(x0 + 10.0, y0 + 10.0, 80.0, 80.0, 5, 5, |_, _| 90.0);
    let topo_actual_cut = make_grid_tin(x0, y0, 100.0, 100.0, 6, 6, |x, _| {
        if x < x0 + 50.0 {
            88.0 // overdig (-2 m)
        } else {
            92.0 // underdig (+2 m)
        }
    });

    let blk_poly = BoundaryPolygon {
        exterior: vec![
            Vec2::new(x0 + 10.0, y0 + 10.0),
            Vec2::new(x0 + 90.0, y0 + 10.0),
            Vec2::new(x0 + 90.0, y0 + 90.0),
            Vec2::new(x0 + 10.0, y0 + 90.0),
        ],
        holes: vec![],
    };
    let blk = BoundaryFeature {
        id: 1,
        label: "B1".to_string(),
        source_layer: "BLOCKS".to_string(),
        aabb: blk_poly.aabb().unwrap(),
        area_2d: blk_poly.area_2d(),
        polygon: blk_poly,
        exterior_z: vec![],
        holes_z: vec![],
    };
    let custom_ov = CustomOverlaySpec {
        name: "Batas LOM".to_string(),
        color_hex: "#111827".to_string(),
        dash: OverlayDashStyle::Dashed,
        paths: vec![vec![
            [x0 + 5.0, y0 + 5.0],
            [x0 + 95.0, y0 + 5.0],
            [x0 + 95.0, y0 + 95.0],
        ]],
    };

    // 1) Cut 4-file Report ZIP (no viewer_payload.json).
    let cut_opts = PlanReviewOptions {
        mode: PlanReviewMode::Cut,
        tolerance_m: 0.5,
        dz_interval_m: 1.0,
        dz_min_m: -5.0,
        dz_max_m: 5.0,
        max_hotspots_per_kind: 5,
        hotspot_min_sep_m: 10.0,
        eval_boundary: None,
        blocks: std::slice::from_ref(&blk),
    };
    let cut_geom =
        compute_plan_review(&topo_prev, &design_cut, &topo_actual_cut, &cut_opts).unwrap();
    let cut_report = PlanReviewSummaryReport::from_geom_result("W51 2026", cut_geom, 10.0);

    let report_zip_path = dir.join("cut_report.zip");
    let res_report = export_plan_review_zip(
        &PlanReviewExportInput {
            report: &cut_report,
            topo_prev: &topo_prev,
            design: &design_cut,
            topo_actual: &topo_actual_cut,
            dz_interval_m: 1.0,
            dz_min_m: -5.0,
            dz_max_m: 5.0,
            show_topo_contours: true,
            contour_minor_interval_m: 1.0,
            contour_major_interval_m: 5.0,
            show_design_boundary: true,
            show_design_lines: false,
            show_blocks: true,
            show_block_labels: true,
            show_kpi_box: true,
            design_boundary_rings: &[],
            design_lines: &[],
            eval_boundary: None,
            master_blocks: std::slice::from_ref(&blk),
            custom_overlays: std::slice::from_ref(&custom_ov),
            extra_section_surfaces: &[],
            input_filenames: BTreeMap::new(),
            include_viewer: false,
            geo_ref: None,
            target_zip_bytes: None,
        },
        &report_zip_path,
    )
    .unwrap();
    assert!(!res_report.included_viewer);
    assert!(res_report.zip_size_bytes <= ZIP_BUDGET_HARD_MAX_BYTES);

    {
        let mut zf = ZipArchive::new(File::open(&report_zip_path).unwrap()).unwrap();
        assert_eq!(zf.len(), 4);
        assert!(zf.by_name("viewer_payload.json").is_err());

        let mut png_buf = Vec::new();
        zf.by_name("rainbow_contour_map.png")
            .unwrap()
            .read_to_end(&mut png_buf)
            .unwrap();
        assert_eq!(
            read_png_dimensions(&png_buf),
            (PRESENTATION_MAP_WIDTH_PX, PRESENTATION_MAP_HEIGHT_PX)
        );

        let mut json_str = String::new();
        zf.by_name("review_summary.json")
            .unwrap()
            .read_to_string(&mut json_str)
            .unwrap();
        let val: Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(val["schema_version"], "1.0");
        assert!(val.get("review_mode").is_none());
        assert_eq!(val["metadata"]["volume_method"], "exact_tin_to_tin");

        let mut csv_str = String::new();
        zf.by_name("block_summary.csv")
            .unwrap()
            .read_to_string(&mut csv_str)
            .unwrap();
        assert!(csv_str.starts_with("block_name,in_design_area_m2,planned_cut_volume_bcm,"));
    }

    // 2) Cut 5-file Havvr Viewer ZIP (non-GPS).
    let viewer_zip_path = dir.join("cut_viewer.zip");
    let res_viewer = export_plan_review_zip(
        &PlanReviewExportInput {
            report: &cut_report,
            topo_prev: &topo_prev,
            design: &design_cut,
            topo_actual: &topo_actual_cut,
            dz_interval_m: 1.0,
            dz_min_m: -5.0,
            dz_max_m: 5.0,
            show_topo_contours: true,
            contour_minor_interval_m: 1.0,
            contour_major_interval_m: 5.0,
            show_design_boundary: true,
            show_design_lines: false,
            show_blocks: true,
            show_block_labels: true,
            show_kpi_box: true,
            design_boundary_rings: &[],
            design_lines: &[],
            eval_boundary: None,
            master_blocks: std::slice::from_ref(&blk),
            custom_overlays: std::slice::from_ref(&custom_ov),
            extra_section_surfaces: &[],
            input_filenames: BTreeMap::new(),
            include_viewer: true,
            geo_ref: None,
            target_zip_bytes: None,
        },
        &viewer_zip_path,
    )
    .unwrap();
    assert!(res_viewer.included_viewer);
    assert!(res_viewer.included_tin);
    assert!(!res_viewer.included_gps);
    assert!(res_viewer.zip_size_bytes <= ZIP_BUDGET_HARD_MAX_BYTES);

    {
        let mut zf = ZipArchive::new(File::open(&viewer_zip_path).unwrap()).unwrap();
        assert_eq!(zf.len(), 5);

        let mut s_str = String::new();
        zf.by_name("review_summary.json")
            .unwrap()
            .read_to_string(&mut s_str)
            .unwrap();
        let summary_val: Value = serde_json::from_str(&s_str).unwrap();

        let mut v_str = String::new();
        zf.by_name("viewer_payload.json")
            .unwrap()
            .read_to_string(&mut v_str)
            .unwrap();
        let vp: Value = serde_json::from_str(&v_str).unwrap();

        assert_eq!(vp["schema"], "rc-viewer/2");
        assert_eq!(vp["mode"], "cut");
        assert!(vp.get("geo_ref").is_none());
        assert_eq!(
            vp["bins"].as_array().unwrap().len(),
            summary_val["elevation_classes"].as_array().unwrap().len()
        );
        assert_eq!(vp["overlays"]["custom"].as_array().unwrap().len(), 1);
        assert_eq!(vp["overlays"]["custom"][0]["name"], "Batas LOM");
        assert_eq!(vp["overlays"]["custom"][0]["dash"], "dashed");
        assert_eq!(
            vp["overlays"]["custom"][0]["paths"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // Verify raster PNG signature & dimensions match raster metadata.
        let png_b64 = vp["raster"]["png_base64"].as_str().unwrap();
        let png_bytes = BASE64_STD.decode(png_b64).unwrap();
        let (rw, rh) = read_png_dimensions(&png_bytes);
        assert_eq!(rw, vp["raster"]["width_px"].as_u64().unwrap() as u32);
        assert_eq!(rh, vp["raster"]["height_px"].as_u64().unwrap() as u32);

        // Verify q16, mask, and tin decode cleanly.
        let nx = vp["grid"]["nx"].as_u64().unwrap() as usize;
        let ny = vp["grid"]["ny"].as_u64().unwrap() as usize;
        let dz_q16: Q16ZlibArray = serde_json::from_value(vp["arrays"]["dz"].clone()).unwrap();
        let dz_dec = decode_q16_zlib(&dz_q16, nx * ny).unwrap();
        assert!(dz_dec.iter().any(|v| v.is_finite()));

        let mask_b64 = vp["arrays"]["design_mask"].as_str().unwrap();
        let mask_dec = decode_mask_zlib(mask_b64, nx * ny).unwrap();
        assert!(mask_dec.contains(&1));

        let tin_des: TinU16ZlibSurface =
            serde_json::from_value(vp["tin"]["surfaces"]["z_design"].clone()).unwrap();
        let (tv, tt) = decode_tin_u16_zlib(&tin_des).unwrap();
        assert!(!tv.is_empty() && !tt.is_empty());
    }

    // 3) Fill 5-file Havvr Viewer ZIP with GPS calibration (`_gps.zip`).
    let design_fill = make_grid_tin(x0 + 10.0, y0 + 10.0, 80.0, 80.0, 5, 5, |_, _| 110.0);
    let topo_actual_fill = make_grid_tin(x0, y0, 100.0, 100.0, 6, 6, |_, _| 108.0);
    let fill_opts = PlanReviewOptions {
        mode: PlanReviewMode::Fill,
        ..cut_opts
    };
    let fill_geom =
        compute_plan_review(&topo_prev, &design_fill, &topo_actual_fill, &fill_opts).unwrap();
    let fill_report = PlanReviewSummaryReport::from_geom_result("W51 Fill", fill_geom, 8.0);
    let geo = GeoRefCalibration {
        utm_zone: 50,
        hemisphere: 'S',
        dx_m: 12.34,
        dy_m: -56.78,
        calibration_method: "benchmark_translation".to_string(),
        max_residual_m: 0.05,
        control_points_count: 3,
    };

    let fill_zip_path = apply_gps_zip_suffix(&dir.join("fill_viewer.zip"), true);
    assert!(fill_zip_path.to_string_lossy().ends_with("_gps.zip"));
    let res_fill = export_plan_review_zip(
        &PlanReviewExportInput {
            report: &fill_report,
            topo_prev: &topo_prev,
            design: &design_fill,
            topo_actual: &topo_actual_fill,
            dz_interval_m: 1.0,
            dz_min_m: -5.0,
            dz_max_m: 5.0,
            show_topo_contours: false,
            contour_minor_interval_m: 1.0,
            contour_major_interval_m: 5.0,
            show_design_boundary: true,
            show_design_lines: false,
            show_blocks: true,
            show_block_labels: true,
            show_kpi_box: true,
            design_boundary_rings: &[],
            design_lines: &[],
            eval_boundary: None,
            master_blocks: std::slice::from_ref(&blk),
            custom_overlays: &[],
            extra_section_surfaces: &[],
            input_filenames: BTreeMap::new(),
            include_viewer: true,
            geo_ref: Some(&geo),
            target_zip_bytes: None,
        },
        &fill_zip_path,
    )
    .unwrap();
    assert!(res_fill.included_gps);

    {
        let mut zf = ZipArchive::new(File::open(&fill_zip_path).unwrap()).unwrap();
        let mut s_str = String::new();
        zf.by_name("review_summary.json")
            .unwrap()
            .read_to_string(&mut s_str)
            .unwrap();
        let sv: Value = serde_json::from_str(&s_str).unwrap();
        assert_eq!(sv["review_mode"], "fill");

        let mut csv_str = String::new();
        zf.by_name("block_summary.csv")
            .unwrap()
            .read_to_string(&mut csv_str)
            .unwrap();
        assert!(csv_str
            .starts_with("review_mode,block_name,in_design_area_m2,planned_fill_volume_bcm,"));

        let mut v_str = String::new();
        zf.by_name("viewer_payload.json")
            .unwrap()
            .read_to_string(&mut v_str)
            .unwrap();
        let vp: Value = serde_json::from_str(&v_str).unwrap();
        assert_eq!(vp["mode"], "fill");
        assert_eq!(vp["geo_ref"]["crs_epsg"], 32_750);
        assert_eq!(vp["geo_ref"]["hemisphere"], "S");
        assert_eq!(vp["geo_ref"]["transform"], "translation");
    }

    // 4) Adaptive ZIP budget enforcement: force tight target_zip_bytes so degradation ladder runs
    //    and omits `tin` with a warning while staying under the 10 MB hard limit.
    let tight_zip = dir.join("tight_budget.zip");
    let res_tight = export_plan_review_zip(
        &PlanReviewExportInput {
            report: &cut_report,
            topo_prev: &topo_prev,
            design: &design_cut,
            topo_actual: &topo_actual_cut,
            dz_interval_m: 1.0,
            dz_min_m: -5.0,
            dz_max_m: 5.0,
            show_topo_contours: false,
            contour_minor_interval_m: 1.0,
            contour_major_interval_m: 5.0,
            show_design_boundary: false,
            show_design_lines: false,
            show_blocks: false,
            show_block_labels: false,
            show_kpi_box: true,
            design_boundary_rings: &[],
            design_lines: &[],
            eval_boundary: None,
            master_blocks: &[],
            custom_overlays: &[],
            extra_section_surfaces: &[],
            input_filenames: BTreeMap::new(),
            include_viewer: true,
            geo_ref: None,
            target_zip_bytes: Some(1024), // forces full degradation ladder
        },
        &tight_zip,
    )
    .unwrap();
    assert!(!res_tight.included_tin);
    assert!(res_tight.raster_max_px <= 960);
    assert!(res_tight
        .warnings
        .iter()
        .any(|w| w.contains("tin-u16-zlib-v1")));
    assert!(res_tight.zip_size_bytes <= ZIP_BUDGET_HARD_MAX_BYTES);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn auto_extracts_pit_design_boundary_and_breaklines_when_empty() {
    let dir = temp_test_dir("auto_design_overlays");
    let x0 = 420_000.0;
    let y0 = 9_689_000.0;

    let topo_prev = make_grid_tin(x0, y0, 100.0, 100.0, 5, 5, |_, _| 100.0);
    let mut design = make_grid_tin(x0 + 10.0, y0 + 10.0, 80.0, 80.0, 5, 5, |_, _| 90.0);
    // Attach a synthetic pit crest/toe breakline across the design TIN.
    design.breakline_edges = vec![[0, 1], [1, 2], [2, 3]];
    let topo_actual = make_grid_tin(x0, y0, 100.0, 100.0, 5, 5, |_, _| 91.0);

    let opts = PlanReviewOptions {
        mode: PlanReviewMode::Cut,
        tolerance_m: 0.5,
        dz_interval_m: 1.0,
        dz_min_m: -5.0,
        dz_max_m: 5.0,
        max_hotspots_per_kind: 5,
        hotspot_min_sep_m: 10.0,
        eval_boundary: None,
        blocks: &[],
    };
    let geom = compute_plan_review(&topo_prev, &design, &topo_actual, &opts).unwrap();
    let report = PlanReviewSummaryReport::from_geom_result("W52 AutoDesign", geom, 5.0);

    let seam_roof = make_grid_tin(x0, y0, 100.0, 100.0, 5, 5, |_, _| 82.5);
    let extra_surfaces = [ExtraSectionSurfaceInput {
        name: "Seam_A_Roof".to_string(),
        color_hex: "#F59E0B".to_string(),
        dash: OverlayDashStyle::Dashed,
        tin: &seam_roof,
    }];

    let zip_path = dir.join("auto_design.zip");
    export_plan_review_zip(
        &PlanReviewExportInput {
            report: &report,
            topo_prev: &topo_prev,
            design: &design,
            topo_actual: &topo_actual,
            dz_interval_m: 1.0,
            dz_min_m: -5.0,
            dz_max_m: 5.0,
            show_topo_contours: false,
            contour_minor_interval_m: 1.0,
            contour_major_interval_m: 5.0,
            show_design_boundary: true,
            show_design_lines: true,
            show_blocks: false,
            show_block_labels: false,
            show_kpi_box: true,
            design_boundary_rings: &[],
            design_lines: &[],
            eval_boundary: None,
            master_blocks: &[],
            custom_overlays: &[],
            extra_section_surfaces: &extra_surfaces,
            input_filenames: BTreeMap::new(),
            include_viewer: true,
            geo_ref: None,
            target_zip_bytes: None,
        },
        &zip_path,
    )
    .unwrap();

    let mut zf = ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
    let mut v_str = String::new();
    zf.by_name("viewer_payload.json")
        .unwrap()
        .read_to_string(&mut v_str)
        .unwrap();
    let vp: Value = serde_json::from_str(&v_str).unwrap();

    let design_boundary = vp["overlays"]["design_boundary"].as_array().unwrap();
    assert!(
        !design_boundary.is_empty(),
        "expected auto-extracted design_boundary ring from design TIN"
    );
    assert!(design_boundary[0].as_array().unwrap().len() >= 4);

    let design_lines = vp["overlays"]["design_lines"].as_array().unwrap();
    assert!(
        !design_lines.is_empty(),
        "expected auto-extracted design_lines from design TIN breaklines"
    );
    assert!(design_lines[0]["pts"].as_array().unwrap().len() >= 2);
    assert_eq!(design_lines[0]["color"], "#1D4ED8");

    let extras = vp["extra_surfaces"].as_array().unwrap();
    assert_eq!(extras.len(), 1);
    assert_eq!(extras[0]["name"], "Seam_A_Roof");
    assert_eq!(extras[0]["color"], "#F59E0B");
    assert_eq!(extras[0]["dash"], "dashed");
    let nx = vp["grid"]["nx"].as_u64().unwrap() as usize;
    let ny = vp["grid"]["ny"].as_u64().unwrap() as usize;
    let z_arr: Q16ZlibArray = serde_json::from_value(extras[0]["z_grid"].clone()).unwrap();
    let z_dec = decode_q16_zlib(&z_arr, nx * ny).unwrap();
    assert!(z_dec
        .iter()
        .any(|&v| v.is_finite() && (v - 82.5).abs() < 0.05));
    let tin_enc: TinU16ZlibSurface = serde_json::from_value(extras[0]["tin"].clone()).unwrap();
    let (verts, tris) = decode_tin_u16_zlib(&tin_enc).unwrap();
    assert!(!verts.is_empty() && !tris.is_empty());

    let _ = fs::remove_dir_all(&dir);
}
