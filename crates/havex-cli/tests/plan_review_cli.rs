#![allow(clippy::unwrap_used, clippy::expect_used)]

use havex_domain::{GeoRefCalibration, GpsPresetStore};
use havex_io::save_gps_presets;
use serde_json::Value;
use std::fs::{self, File};
use std::path::PathBuf;
use std::process::Command;

fn temp_cli_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "havex_cli_plan_review_{tag}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_grid_csv(path: &std::path::Path, x0: f64, y0: f64, w: f64, h: f64, z_val: f64) {
    let mut s = String::from("X,Y,Z\n");
    for r in 0..4 {
        for c in 0..4 {
            let x = x0 + (c as f64) * (w / 3.0);
            let y = y0 + (r as f64) * (h / 3.0);
            s.push_str(&format!("{x:.3},{y:.3},{z_val:.3}\n"));
        }
    }
    fs::write(path, s).unwrap();
}

fn write_simple_overlay_dxf(path: &std::path::Path, x0: f64, y0: f64) {
    let dxf = format!(
        "0\nSECTION\n2\nENTITIES\n\
         0\nLWPOLYLINE\n8\nLOM\n90\n3\n70\n0\n\
         10\n{x0:.3}\n20\n{y0:.3}\n\
         10\n{x1:.3}\n20\n{y0:.3}\n\
         10\n{x1:.3}\n20\n{y1:.3}\n\
         0\nENDSEC\n0\nEOF\n",
        x1 = x0 + 60.0,
        y1 = y0 + 60.0,
    );
    fs::write(path, dxf).unwrap();
}

#[test]
fn cli_plan_review_exports_viewer_gps_zip_and_json() {
    let dir = temp_cli_dir("viewer_gps");
    let x0 = 420_000.0;
    let y0 = 9_689_000.0;

    let prev_csv = dir.join("topo_prev.csv");
    let design_csv = dir.join("design.csv");
    let actual_csv = dir.join("topo_actual.csv");
    let overlay_dxf = dir.join("lom.dxf");
    let presets_json = dir.join("gps_presets.json");
    let out_zip_req = dir.join("review_cut.zip");

    write_grid_csv(&prev_csv, x0, y0, 60.0, 60.0, 100.0);
    write_grid_csv(&design_csv, x0 + 10.0, y0 + 10.0, 40.0, 40.0, 90.0);
    write_grid_csv(&actual_csv, x0, y0, 60.0, 60.0, 88.0);
    write_simple_overlay_dxf(&overlay_dxf, x0, y0);

    let mut store = GpsPresetStore::default();
    store
        .upsert(
            "site_a",
            GeoRefCalibration {
                utm_zone: 50,
                hemisphere: 'S',
                dx_m: 10.5,
                dy_m: -20.25,
                calibration_method: "manual_offset".to_string(),
                max_residual_m: 0.0,
                control_points_count: 0,
            },
        )
        .unwrap();
    save_gps_presets(&presets_json, &store).unwrap();

    let overlay_arg = format!("Batas LOM:{}:#111827:dashed", overlay_dxf.display());
    let bin = env!("CARGO_BIN_EXE_havex-cli");
    let output = Command::new(bin)
        .args([
            "plan-review",
            "--mode",
            "cut",
            "--topo-prev",
            prev_csv.to_str().unwrap(),
            "--design",
            design_csv.to_str().unwrap(),
            "--topo-actual",
            actual_csv.to_str().unwrap(),
            "--overlay",
            &overlay_arg,
            "--tolerance",
            "0.5",
            "--dz-interval",
            "1.0",
            "--dz-min",
            "-5.0",
            "--dz-max",
            "5.0",
            "--week-label",
            "W51 Test",
            "--include-viewer",
            "--gps-preset",
            "site_a",
            "--gps-presets-path",
            presets_json.to_str().unwrap(),
            "--out-zip",
            out_zip_req.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "CLI failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).unwrap();
    let parsed: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(parsed["report"]["volume_method"], "exact_tin_to_tin");
    assert_eq!(parsed["export"]["included_viewer"], true);
    assert_eq!(parsed["export"]["included_gps"], true);

    let actual_zip_path = PathBuf::from(parsed["export"]["zip_path"].as_str().unwrap());
    assert!(actual_zip_path.to_string_lossy().ends_with("_gps.zip"));
    assert!(actual_zip_path.exists());
    assert!(
        File::open(&actual_zip_path)
            .unwrap()
            .metadata()
            .unwrap()
            .len()
            > 0
    );

    let _ = fs::remove_dir_all(&dir);
}
