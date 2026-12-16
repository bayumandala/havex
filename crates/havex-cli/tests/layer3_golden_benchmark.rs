#![allow(clippy::unwrap_used)]

use havex_domain::{BenchmarkSuiteReport, CaseStatus};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const UTM_E: f64 = 500_000.0;
const UTM_N: f64 = 9_800_000.0;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("havex_l3_{tag}_{nanos}_{seq}"));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_quad_3dface_dxf(path: &Path, z00: f64, z10: f64, z11: f64, z01: f64) {
    let x0 = UTM_E;
    let x1 = UTM_E + 10.0;
    let y0 = UTM_N;
    let y1 = UTM_N + 10.0;

    let dxf = format!(
        "0\nSECTION\n2\nENTITIES\n\
         0\n3DFACE\n8\nSURF\n\
         10\n{x0:.6}\n20\n{y0:.6}\n30\n{z00:.6}\n\
         11\n{x1:.6}\n21\n{y0:.6}\n31\n{z10:.6}\n\
         12\n{x1:.6}\n22\n{y1:.6}\n32\n{z11:.6}\n\
         13\n{x0:.6}\n23\n{y1:.6}\n33\n{z01:.6}\n\
         0\nENDSEC\n0\nEOF\n"
    );
    fs::write(path, dxf).unwrap();
}

fn write_flat_csv(path: &Path, z: f64) {
    let x0 = UTM_E;
    let x1 = UTM_E + 10.0;
    let y0 = UTM_N;
    let y1 = UTM_N + 10.0;

    let csv = format!(
        "X,Y,Z\n\
         {x0:.6},{y0:.6},{z:.6}\n\
         {x1:.6},{y0:.6},{z:.6}\n\
         {x1:.6},{y1:.6},{z:.6}\n\
         {x0:.6},{y1:.6},{z:.6}\n"
    );
    fs::write(path, csv).unwrap();
}

fn create_synthetic_fixtures(dir: &Path) {
    // Volume surfaces: top Z=100, bottom Z=90 on 10x10 m -> Cut=1000 BCM
    write_flat_csv(&dir.join("vol_top.csv"), 100.0);
    write_flat_csv(&dir.join("vol_bottom.csv"), 90.0);

    // Multi-Seam SR surfaces: topo Z=100, pit_base Z=80 -> Total excavation = 2000 BCM
    // Seam A wedge: roof slopes 92 -> 90 along X, floor flat at 90; CoT = 1.0 m
    // Recoverable coal for x in [0, 5]: area = 50 m^2, avg thickness = 1.5 m -> 75 BCM
    // SG = 1.3, recovery = 1.0 -> 97.5 MT, waste = 1925 BCM, SR = 1925 / 97.5
    write_quad_3dface_dxf(&dir.join("sr_topo.dxf"), 100.0, 100.0, 100.0, 100.0);
    write_quad_3dface_dxf(&dir.join("sr_base.dxf"), 80.0, 80.0, 80.0, 80.0);
    write_quad_3dface_dxf(&dir.join("sr_seam_roof.dxf"), 92.0, 90.0, 90.0, 92.0);
    write_quad_3dface_dxf(&dir.join("sr_seam_floor.dxf"), 90.0, 90.0, 90.0, 90.0);

    // Overdig surfaces: design Z=100, actual slopes 99 -> 101 along X, tau = 0.2 m
    // Overdig (dz < -0.2): x in [0,4], area=40, vol=24, excess=16
    // On-grade (|dz| <= 0.2): x in [4,6], area=20, net=0
    // Underdig (dz > +0.2): x in [6,10], area=40, vol=24, excess=16
    write_quad_3dface_dxf(&dir.join("od_design.dxf"), 100.0, 100.0, 100.0, 100.0);
    write_quad_3dface_dxf(&dir.join("od_actual.dxf"), 99.0, 101.0, 101.0, 99.0);
}

fn havex_cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_havex-cli")
}

#[test]
fn layer3_pass_determinism_and_exports_csv_md_json() {
    let tmp = TempDirGuard::new("pass");
    create_synthetic_fixtures(tmp.path());

    let expected_sr = 1925.0 / 97.5;
    let manifest_json = format!(
        r#"{{
  "suite_name": "Layer 3 Synthetic Analytical Gate",
  "reference_software": "Analytical",
  "default_rel_tol_pct": 0.001,
  "default_abs_tol": 1e-6,
  "cases": [
    {{
      "id": "syn_volume_cut",
      "description": "10x10 prism on UTM coordinates",
      "kind": "volume",
      "inputs": {{
        "top": {{ "path": "vol_top.csv" }},
        "bottom": {{ "path": "vol_bottom.csv" }}
      }},
      "expected": {{
        "cut_volume_bcm": 1000.0,
        "fill_volume_bcm": 0.0,
        "net_volume_bcm": 1000.0,
        "covered_area_m2": 100.0,
        "uncovered_area_m2": 0.0
      }}
    }},
    {{
      "id": "syn_multi_seam_cot",
      "description": "Analytical wedge seam with CoT=1.0 m",
      "kind": "multi_seam_sr",
      "inputs": {{
        "topo": {{ "path": "sr_topo.dxf", "from_3dface": true }},
        "pit_base": {{ "path": "sr_base.dxf", "from_3dface": true }},
        "seams": [
          {{
            "name": "SEAM_A",
            "roof_source": "sr_seam_roof.dxf",
            "floor_source": "sr_seam_floor.dxf",
            "roof_from_3dface": true,
            "floor_from_3dface": true,
            "sg": 1.3,
            "recovery": 1.0,
            "cot": 1.0
          }}
        ]
      }},
      "expected": {{
        "total_excavation_bcm": 2000.0,
        "total_coal_bcm": 75.0,
        "total_coal_ton": 97.5,
        "waste_bcm": 1925.0,
        "stripping_ratio": {expected_sr:.12},
        "global_covered_area_m2": 100.0,
        "global_uncovered_area_m2": 0.0
      }}
    }},
    {{
      "id": "syn_overdig_ramp",
      "description": "Sloped actual vs flat design across +/-0.2 m",
      "kind": "overdig",
      "inputs": {{
        "actual": {{ "path": "od_actual.dxf", "from_3dface": true }},
        "design": {{ "path": "od_design.dxf", "from_3dface": true }},
        "tolerance_m": 0.2
      }},
      "expected": {{
        "overdig_area_m2": 40.0,
        "overdig_volume_bcm": 24.0,
        "overdig_excess_beyond_tol_bcm": 16.0,
        "on_grade_area_m2": 20.0,
        "on_grade_net_volume_bcm": 0.0,
        "underdig_area_m2": 40.0,
        "underdig_volume_bcm": 24.0,
        "underdig_excess_beyond_tol_bcm": 16.0,
        "covered_area_m2": 100.0,
        "uncovered_area_m2": 0.0,
        "min_dz_m": -1.0,
        "max_dz_m": 1.0,
        "mean_dz_m": 0.0
      }}
    }}
  ]
}}"#
    );

    let manifest_path = tmp.path().join("manifest.json");
    let out_csv = tmp.path().join("report.csv");
    let out_md = tmp.path().join("report.md");
    fs::write(&manifest_path, manifest_json).unwrap();

    let output = Command::new(havex_cli_bin())
        .args([
            "verify-benchmark",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--check-determinism",
            "--out-csv",
            out_csv.to_str().unwrap(),
            "--out-md",
            out_md.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "expected exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let report: BenchmarkSuiteReport = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report.overall_passed);
    assert_eq!(report.total_cases, 3);
    assert_eq!(report.passed_cases, 3);
    assert_eq!(report.failed_cases, 0);
    assert_eq!(report.skipped_cases, 0);
    for case in &report.cases {
        assert_eq!(case.status, CaseStatus::Pass);
        assert_eq!(case.determinism_ok, Some(true));
        assert!(case.metrics.iter().all(|m| m.passed));
    }

    let csv_content = fs::read_to_string(&out_csv).unwrap();
    let csv_lines: Vec<&str> = csv_content.lines().collect();
    assert_eq!(
        csv_lines[0],
        "case_id,kind,status,metric,actual,expected,abs_diff,rel_diff_pct,abs_tol,rel_tol_pct,passed,duration_ms"
    );
    // 5 volume + 7 SR + 13 overdig = 25 metric rows + 1 header = 26 lines
    assert_eq!(csv_lines.len(), 26);

    let md_content = fs::read_to_string(&out_md).unwrap();
    assert!(md_content.contains("**Gate Status:** `PASS`"));
    assert!(md_content.contains("| syn_volume_cut | volume | `PASS` |"));
    assert!(md_content.contains("| syn_multi_seam_cot | multi_seam_sr | `PASS` |"));
    assert!(md_content.contains("| syn_overdig_ramp | overdig | `PASS` |"));
}

#[test]
fn layer3_fail_when_expected_exceeds_tolerance() {
    let tmp = TempDirGuard::new("fail");
    create_synthetic_fixtures(tmp.path());

    let manifest_json = r#"{
  "suite_name": "Failure Detection Suite",
  "reference_software": "Analytical",
  "default_rel_tol_pct": 0.01,
  "default_abs_tol": 1e-4,
  "cases": [
    {
      "id": "vol_shifted_fail",
      "kind": "volume",
      "inputs": {
        "top": { "path": "vol_top.csv" },
        "bottom": { "path": "vol_bottom.csv" }
      },
      "expected": {
        "cut_volume_bcm": 1005.0,
        "fill_volume_bcm": 0.0
      }
    }
  ]
}"#;
    let manifest_path = tmp.path().join("manifest_fail.json");
    fs::write(&manifest_path, manifest_json).unwrap();

    let output = Command::new(havex_cli_bin())
        .args([
            "verify-benchmark",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();

    assert!(
        !output.status.success(),
        "expected non-zero exit code on metric failure"
    );

    let report: BenchmarkSuiteReport = serde_json::from_slice(&output.stdout).unwrap();
    assert!(!report.overall_passed);
    assert_eq!(report.failed_cases, 1);
    assert_eq!(report.cases[0].status, CaseStatus::Fail);

    let cut_metric = report.cases[0]
        .metrics
        .iter()
        .find(|m| m.metric_name == "cut_volume_bcm")
        .unwrap();
    assert!(!cut_metric.passed);
    let fill_metric = report.cases[0]
        .metrics
        .iter()
        .find(|m| m.metric_name == "fill_volume_bcm")
        .unwrap();
    assert!(fill_metric.passed);
}

#[test]
fn layer3_optional_missing_skipped_vs_strict() {
    let tmp = TempDirGuard::new("skip");
    create_synthetic_fixtures(tmp.path());

    let manifest_json = r#"{
  "suite_name": "Optional Skip Suite",
  "reference_software": "Minescape",
  "default_rel_tol_pct": 0.01,
  "default_abs_tol": 1e-4,
  "cases": [
    {
      "id": "present_vol",
      "kind": "volume",
      "inputs": {
        "top": { "path": "vol_top.csv" },
        "bottom": { "path": "vol_bottom.csv" }
      },
      "expected": { "cut_volume_bcm": 1000.0 }
    },
    {
      "id": "missing_optional_vol",
      "kind": "volume",
      "optional_if_missing": true,
      "inputs": {
        "top": { "path": "does_not_exist_top.dxf" },
        "bottom": { "path": "does_not_exist_bot.dxf" }
      },
      "expected": { "cut_volume_bcm": 500.0 }
    }
  ]
}"#;
    let manifest_path = tmp.path().join("manifest_skip.json");
    fs::write(&manifest_path, manifest_json).unwrap();

    // Without --strict: passes with 1 passed + 1 skipped
    let out_relaxed = Command::new(havex_cli_bin())
        .args([
            "verify-benchmark",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out_relaxed.status.success());
    let rep_relaxed: BenchmarkSuiteReport = serde_json::from_slice(&out_relaxed.stdout).unwrap();
    assert!(rep_relaxed.overall_passed);
    assert_eq!(rep_relaxed.passed_cases, 1);
    assert_eq!(rep_relaxed.skipped_cases, 1);
    assert_eq!(rep_relaxed.cases[1].status, CaseStatus::SkippedMissingInput);

    // With --strict: fails with non-zero exit code
    let out_strict = Command::new(havex_cli_bin())
        .args([
            "verify-benchmark",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--strict",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!out_strict.status.success());
    let rep_strict: BenchmarkSuiteReport = serde_json::from_slice(&out_strict.stdout).unwrap();
    assert!(!rep_strict.overall_passed);
    assert_eq!(rep_strict.skipped_cases, 1);
}

#[test]
fn golden_template_manifest_loads_cleanly() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("benchmarks")
        .join("golden_template.json");

    let output = Command::new(havex_cli_bin())
        .args([
            "verify-benchmark",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "template manifest should load and skip missing optional files cleanly: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: BenchmarkSuiteReport = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report.overall_passed);
    assert_eq!(report.total_cases, 4);
    assert_eq!(report.skipped_cases, 4);
}
