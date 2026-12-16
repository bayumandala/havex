use crate::error::IoError;
use havex_domain::{
    BenchmarkCaseKind, BenchmarkCaseReport, BenchmarkCaseSpec, BenchmarkSuiteManifest,
    BenchmarkSuiteReport, CaseStatus, ExpectedBenchmarkMetrics, ExpectedOptionalMetric,
    MetricComparison,
};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};

const BENCHMARK_CSV_HEADER: &str =
    "case_id,kind,status,metric,actual,expected,abs_diff,rel_diff_pct,abs_tol,rel_tol_pct,passed,duration_ms";

/// Resolve an input path deterministically relative to `manifest_dir`.
///
/// Absolute paths are normalized lexically without requiring the target file to exist
/// (so `optional_if_missing` cases work reliably).
pub fn resolve_manifest_path(manifest_dir: &Path, raw_path: &str) -> PathBuf {
    let candidate = Path::new(raw_path);
    let combined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        manifest_dir.join(candidate)
    };
    normalize_path_lexically(&combined)
}

fn normalize_path_lexically(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                } else {
                    normalized.push(comp.as_os_str());
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Load, validate, and resolve relative input paths for a [`BenchmarkSuiteManifest`] JSON file.
pub fn load_benchmark_manifest(path: &Path) -> Result<BenchmarkSuiteManifest, IoError> {
    let content = fs::read_to_string(path)?;
    let mut manifest: BenchmarkSuiteManifest = serde_json::from_str(&content).map_err(|e| {
        IoError::InvalidConfig(format!(
            "failed to parse benchmark manifest '{}': {e}",
            path.display()
        ))
    })?;

    validate_manifest(&manifest)?;

    let manifest_dir = path.parent().unwrap_or_else(|| Path::new("."));
    resolve_manifest_paths(&mut manifest, manifest_dir);

    Ok(manifest)
}

fn validate_manifest(manifest: &BenchmarkSuiteManifest) -> Result<(), IoError> {
    if manifest.suite_name.trim().is_empty() {
        return Err(IoError::InvalidConfig(
            "benchmark manifest 'suite_name' must not be empty".to_string(),
        ));
    }
    if manifest.reference_software.trim().is_empty() {
        return Err(IoError::InvalidConfig(
            "benchmark manifest 'reference_software' must not be empty".to_string(),
        ));
    }
    validate_non_negative_finite("default_rel_tol_pct", manifest.default_rel_tol_pct)?;
    validate_non_negative_finite("default_abs_tol", manifest.default_abs_tol)?;

    if manifest.cases.is_empty() {
        return Err(IoError::InvalidConfig(
            "benchmark manifest 'cases' must not be empty".to_string(),
        ));
    }

    let mut seen_ids = HashSet::with_capacity(manifest.cases.len());
    for case in &manifest.cases {
        validate_case(case, &mut seen_ids)?;
    }
    Ok(())
}

fn validate_case(case: &BenchmarkCaseSpec, seen_ids: &mut HashSet<String>) -> Result<(), IoError> {
    let id = case.id.trim();
    if id.is_empty() {
        return Err(IoError::InvalidConfig(
            "benchmark case 'id' must not be empty".to_string(),
        ));
    }
    if !seen_ids.insert(id.to_string()) {
        return Err(IoError::InvalidConfig(format!(
            "duplicate benchmark case id '{id}'"
        )));
    }

    if let Some(rel) = case.rel_tol_pct {
        validate_non_negative_finite(&format!("case '{id}' rel_tol_pct"), rel)?;
    }
    if let Some(abs) = case.abs_tol {
        validate_non_negative_finite(&format!("case '{id}' abs_tol"), abs)?;
    }
    if let Some(max_edge) = case.inputs.max_edge_length {
        if !max_edge.is_finite() || max_edge <= 0.0 {
            return Err(IoError::InvalidConfig(format!(
                "case '{id}' max_edge_length must be finite and > 0"
            )));
        }
    }
    if let Some(boundary) = &case.inputs.boundary {
        if boundary.path.trim().is_empty() {
            return Err(IoError::InvalidConfig(format!(
                "case '{id}' boundary.path must not be empty"
            )));
        }
        validate_non_negative_finite(
            &format!("case '{id}' boundary.close_tolerance"),
            boundary.close_tolerance,
        )?;
    }

    match case.kind {
        BenchmarkCaseKind::Volume => {
            require_surface(id, "top", case.inputs.top.as_ref().map(|s| s.path.as_str()))?;
            require_surface(
                id,
                "bottom",
                case.inputs.bottom.as_ref().map(|s| s.path.as_str()),
            )?;
        }
        BenchmarkCaseKind::MultiSeamSr => {
            require_surface(
                id,
                "topo",
                case.inputs.topo.as_ref().map(|s| s.path.as_str()),
            )?;
            require_surface(
                id,
                "pit_base",
                case.inputs.pit_base.as_ref().map(|s| s.path.as_str()),
            )?;
            for (idx, seam) in case.inputs.seams.iter().enumerate() {
                if seam.name.trim().is_empty() {
                    return Err(IoError::InvalidConfig(format!(
                        "case '{id}' seams[{idx}].name must not be empty"
                    )));
                }
                if seam.roof_source.trim().is_empty() || seam.floor_source.trim().is_empty() {
                    return Err(IoError::InvalidConfig(format!(
                        "case '{id}' seam '{}' roof_source and floor_source must not be empty",
                        seam.name
                    )));
                }
            }
        }
        BenchmarkCaseKind::Overdig => {
            require_surface(
                id,
                "actual",
                case.inputs.actual.as_ref().map(|s| s.path.as_str()),
            )?;
            require_surface(
                id,
                "design",
                case.inputs.design.as_ref().map(|s| s.path.as_str()),
            )?;
            validate_non_negative_finite(
                &format!("case '{id}' inputs.tolerance_m"),
                case.inputs.tolerance_m,
            )?;
        }
    }

    validate_expected_metrics(id, &case.expected)?;
    Ok(())
}

fn require_surface(case_id: &str, field: &str, path: Option<&str>) -> Result<(), IoError> {
    match path {
        Some(p) if !p.trim().is_empty() => Ok(()),
        _ => Err(IoError::InvalidConfig(format!(
            "case '{case_id}' requires non-empty 'inputs.{field}.path'"
        ))),
    }
}

fn validate_non_negative_finite(label: &str, value: f64) -> Result<(), IoError> {
    if !value.is_finite() || value < 0.0 {
        return Err(IoError::InvalidConfig(format!(
            "'{label}' must be finite and >= 0.0 (got {value})"
        )));
    }
    Ok(())
}

fn validate_expected_metrics(
    case_id: &str,
    expected: &ExpectedBenchmarkMetrics,
) -> Result<(), IoError> {
    let scalar_fields: [(&str, Option<f64>); 25] = [
        ("cut_volume_bcm", expected.cut_volume_bcm),
        ("fill_volume_bcm", expected.fill_volume_bcm),
        ("net_volume_bcm", expected.net_volume_bcm),
        ("cut_area_m2", expected.cut_area_m2),
        ("fill_area_m2", expected.fill_area_m2),
        ("coplanar_area_m2", expected.coplanar_area_m2),
        ("covered_area_m2", expected.covered_area_m2),
        ("uncovered_area_m2", expected.uncovered_area_m2),
        ("total_excavation_bcm", expected.total_excavation_bcm),
        ("total_coal_bcm", expected.total_coal_bcm),
        ("total_coal_ton", expected.total_coal_ton),
        ("waste_bcm", expected.waste_bcm),
        ("global_covered_area_m2", expected.global_covered_area_m2),
        (
            "global_uncovered_area_m2",
            expected.global_uncovered_area_m2,
        ),
        ("overdig_area_m2", expected.overdig_area_m2),
        ("overdig_volume_bcm", expected.overdig_volume_bcm),
        (
            "overdig_excess_beyond_tol_bcm",
            expected.overdig_excess_beyond_tol_bcm,
        ),
        ("on_grade_area_m2", expected.on_grade_area_m2),
        ("on_grade_net_volume_bcm", expected.on_grade_net_volume_bcm),
        ("underdig_area_m2", expected.underdig_area_m2),
        ("underdig_volume_bcm", expected.underdig_volume_bcm),
        (
            "underdig_excess_beyond_tol_bcm",
            expected.underdig_excess_beyond_tol_bcm,
        ),
        ("min_dz_m", expected.min_dz_m),
        ("max_dz_m", expected.max_dz_m),
        ("mean_dz_m", expected.mean_dz_m),
    ];

    let mut count = 0usize;
    for (name, val) in scalar_fields {
        if let Some(v) = val {
            if !v.is_finite() {
                return Err(IoError::InvalidConfig(format!(
                    "case '{case_id}' expected.{name} must be finite"
                )));
            }
            count += 1;
        }
    }
    if let Some(sr) = expected.stripping_ratio {
        if let ExpectedOptionalMetric::Value(v) = sr {
            if !v.is_finite() {
                return Err(IoError::InvalidConfig(format!(
                    "case '{case_id}' expected.stripping_ratio must be finite or \"N/A\""
                )));
            }
        }
        count += 1;
    }

    if count == 0 {
        return Err(IoError::InvalidConfig(format!(
            "case '{case_id}' must specify at least one expected metric"
        )));
    }
    Ok(())
}

fn resolve_manifest_paths(manifest: &mut BenchmarkSuiteManifest, manifest_dir: &Path) {
    let resolve = |raw: &mut String| {
        *raw = resolve_manifest_path(manifest_dir, raw)
            .to_string_lossy()
            .into_owned();
    };

    for case in &mut manifest.cases {
        if let Some(s) = &mut case.inputs.top {
            resolve(&mut s.path);
        }
        if let Some(s) = &mut case.inputs.bottom {
            resolve(&mut s.path);
        }
        if let Some(s) = &mut case.inputs.topo {
            resolve(&mut s.path);
        }
        if let Some(s) = &mut case.inputs.pit_base {
            resolve(&mut s.path);
        }
        for seam in &mut case.inputs.seams {
            resolve(&mut seam.roof_source);
            resolve(&mut seam.floor_source);
        }
        if let Some(s) = &mut case.inputs.actual {
            resolve(&mut s.path);
        }
        if let Some(s) = &mut case.inputs.design {
            resolve(&mut s.path);
        }
        if let Some(b) = &mut case.inputs.boundary {
            resolve(&mut b.path);
        }
    }
}

/// Write a [`BenchmarkSuiteReport`] as deterministic CSV (1 row per metric) to a file.
pub fn write_benchmark_report_csv(
    path: impl AsRef<Path>,
    report: &BenchmarkSuiteReport,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_benchmark_report_csv_writer(file, report)
}

/// Write a [`BenchmarkSuiteReport`] as deterministic CSV (1 row per metric) into any `Write` sink.
pub fn write_benchmark_report_csv_writer<W: Write>(
    writer: W,
    report: &BenchmarkSuiteReport,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    writeln!(out, "{BENCHMARK_CSV_HEADER}")?;

    for case in &report.cases {
        if case.metrics.is_empty() {
            writeln!(
                out,
                "{},{},{},,,,,,,,{},{}",
                escape_csv_field(&case.id),
                case.kind.as_str(),
                case.status.as_str(),
                case.status == CaseStatus::Pass,
                format_f64_3(case.duration_ms)
            )?;
        } else {
            for metric in &case.metrics {
                write_benchmark_metric_csv_row(&mut out, case, metric)?;
            }
        }
    }

    out.flush()?;
    Ok(())
}

fn write_benchmark_metric_csv_row<W: Write>(
    out: &mut W,
    case: &BenchmarkCaseReport,
    m: &MetricComparison,
) -> Result<(), IoError> {
    writeln!(
        out,
        "{},{},{},{},{},{},{},{},{:.6},{:.6},{},{}",
        escape_csv_field(&case.id),
        case.kind.as_str(),
        case.status.as_str(),
        escape_csv_field(&m.metric_name),
        format_opt_metric_csv(m.actual),
        format_opt_metric_csv(m.expected),
        format_opt_diff_csv(m.abs_diff),
        format_opt_diff_csv(m.rel_diff_pct),
        m.abs_tol,
        m.rel_tol_pct,
        m.passed,
        format_f64_3(case.duration_ms),
    )?;
    Ok(())
}

/// Write a [`BenchmarkSuiteReport`] as a deterministic Phase 1 Gate audit Markdown report to a file.
pub fn write_benchmark_report_markdown(
    path: impl AsRef<Path>,
    report: &BenchmarkSuiteReport,
) -> Result<(), IoError> {
    let file = File::create(path)?;
    write_benchmark_report_markdown_writer(file, report)
}

/// Write a [`BenchmarkSuiteReport`] as a deterministic Phase 1 Gate audit Markdown report into any `Write` sink.
pub fn write_benchmark_report_markdown_writer<W: Write>(
    writer: W,
    report: &BenchmarkSuiteReport,
) -> Result<(), IoError> {
    let mut out = BufWriter::new(writer);
    let gate_status = if report.overall_passed {
        "PASS"
    } else {
        "FAIL"
    };

    writeln!(
        out,
        "# Golden Benchmark Audit Report — {}",
        report.suite_name
    )?;
    writeln!(out)?;
    writeln!(
        out,
        "- **Reference Software:** {}",
        report.reference_software
    )?;
    writeln!(out, "- **Gate Status:** `{gate_status}`")?;
    writeln!(
        out,
        "- **Summary:** {} passed, {} failed, {} skipped ({} total)",
        report.passed_cases, report.failed_cases, report.skipped_cases, report.total_cases
    )?;
    writeln!(
        out,
        "- **Total Duration:** {:.3} ms",
        report.total_duration_ms
    )?;
    writeln!(out)?;

    writeln!(out, "## Case Summary")?;
    writeln!(out)?;
    writeln!(
        out,
        "| Case ID | Kind | Status | Max Dev (%) | Duration (ms) | Warnings (Hard) | Determinism | Notes |"
    )?;
    writeln!(out, "|---|---|---|---:|---:|---:|---|---|")?;
    for case in &report.cases {
        let max_dev = case
            .metrics
            .iter()
            .filter_map(|m| m.rel_diff_pct)
            .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |cur| cur.max(v))));
        let max_dev_str = max_dev.map_or_else(|| "N/A".to_string(), |v| format!("{v:.6}%"));
        let det_str = match case.determinism_ok {
            Some(true) => "PASS",
            Some(false) => "FAIL",
            None => "-",
        };
        let notes = case
            .notes
            .as_deref()
            .map(escape_md_cell)
            .unwrap_or_else(|| "-".to_string());
        writeln!(
            out,
            "| {} | {} | `{}` | {} | {:.3} | {} ({}) | {} | {} |",
            escape_md_cell(&case.id),
            case.kind.as_str(),
            case.status.as_str(),
            max_dev_str,
            case.duration_ms,
            case.warnings_count,
            case.hard_warnings_count,
            det_str,
            notes
        )?;
    }

    writeln!(out)?;
    writeln!(out, "## Metric Details")?;
    writeln!(out)?;
    writeln!(
        out,
        "| Case ID | Metric | Actual | Expected | Abs Diff | Rel Diff (%) | Abs Tol | Rel Tol (%) | Status |"
    )?;
    writeln!(out, "|---|---|---:|---:|---:|---:|---:|---:|---|")?;
    for case in &report.cases {
        for m in &case.metrics {
            let status = if m.passed { "PASS" } else { "FAIL" };
            writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {:.6} | {:.6} | `{}` |",
                escape_md_cell(&case.id),
                escape_md_cell(&m.metric_name),
                format_opt_metric_md(m.actual),
                format_opt_metric_md(m.expected),
                format_opt_diff_md(m.abs_diff),
                format_opt_diff_md(m.rel_diff_pct),
                m.abs_tol,
                m.rel_tol_pct,
                status
            )?;
        }
    }

    out.flush()?;
    Ok(())
}

fn format_f64_3(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.3}")
    } else {
        String::new()
    }
}

fn format_opt_metric_csv(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.6}"),
        _ => "N/A".to_string(),
    }
}

fn format_opt_diff_csv(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.6}"),
        _ => String::new(),
    }
}

fn format_opt_metric_md(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.6}"),
        _ => "N/A".to_string(),
    }
}

fn format_opt_diff_md(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.6}"),
        _ => "-".to_string(),
    }
}

fn escape_csv_field(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn escape_md_cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\r', '\n'], " ")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use havex_domain::evaluate_metric;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_path(filename: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("havex_bench_io_{nanos}_{filename}"))
    }

    #[test]
    fn load_manifest_rejects_duplicate_ids_and_negative_tolerance() {
        let dup_json = r#"{
            "suite_name": "dup_test",
            "reference_software": "Analytical",
            "default_rel_tol_pct": 0.01,
            "default_abs_tol": 1e-4,
            "cases": [
                {
                    "id": "same_id",
                    "kind": "volume",
                    "inputs": {
                        "top": { "path": "a.dxf" },
                        "bottom": { "path": "b.dxf" }
                    },
                    "expected": { "cut_volume_bcm": 100.0 }
                },
                {
                    "id": "same_id",
                    "kind": "volume",
                    "inputs": {
                        "top": { "path": "a.dxf" },
                        "bottom": { "path": "b.dxf" }
                    },
                    "expected": { "cut_volume_bcm": 100.0 }
                }
            ]
        }"#;
        let p_dup = unique_temp_path("dup.json");
        fs::write(&p_dup, dup_json).unwrap();
        let err_dup = load_benchmark_manifest(&p_dup).unwrap_err();
        let _ = fs::remove_file(&p_dup);
        assert!(err_dup.to_string().contains("duplicate benchmark case id"));

        let neg_tol_json = r#"{
            "suite_name": "neg_tol",
            "reference_software": "Analytical",
            "default_rel_tol_pct": -0.01,
            "default_abs_tol": 1e-4,
            "cases": [
                {
                    "id": "c1",
                    "kind": "volume",
                    "inputs": {
                        "top": { "path": "a.dxf" },
                        "bottom": { "path": "b.dxf" }
                    },
                    "expected": { "cut_volume_bcm": 100.0 }
                }
            ]
        }"#;
        let p_neg = unique_temp_path("neg.json");
        fs::write(&p_neg, neg_tol_json).unwrap();
        let err_neg = load_benchmark_manifest(&p_neg).unwrap_err();
        let _ = fs::remove_file(&p_neg);
        assert!(err_neg.to_string().contains("default_rel_tol_pct"));
    }

    #[test]
    fn load_manifest_resolves_relative_paths_deterministically() {
        let json = r#"{
            "suite_name": "rel_test",
            "reference_software": "Minescape",
            "default_rel_tol_pct": 0.01,
            "default_abs_tol": 1e-4,
            "cases": [
                {
                    "id": "vol_1",
                    "kind": "volume",
                    "inputs": {
                        "top": { "path": "../data/top.dxf", "from_3dface": true },
                        "bottom": { "path": "sub/bot.dxf" }
                    },
                    "expected": { "cut_volume_bcm": 500.0 }
                }
            ]
        }"#;
        let p = unique_temp_path("rel_manifest.json");
        fs::write(&p, json).unwrap();
        let m1 = load_benchmark_manifest(&p).unwrap();
        let m2 = load_benchmark_manifest(&p).unwrap();
        let _ = fs::remove_file(&p);

        assert_eq!(m1, m2);
        let top_path = Path::new(&m1.cases[0].inputs.top.as_ref().unwrap().path);
        let bot_path = Path::new(&m1.cases[0].inputs.bottom.as_ref().unwrap().path);
        assert!(top_path.is_absolute());
        assert!(bot_path.is_absolute());
        assert!(bot_path.ends_with(Path::new("sub").join("bot.dxf")));
    }

    #[test]
    fn benchmark_csv_and_markdown_writers_are_bit_deterministic() {
        let case = BenchmarkCaseReport {
            id: "case_vol".to_string(),
            kind: BenchmarkCaseKind::Volume,
            status: CaseStatus::Pass,
            duration_ms: 12.345,
            determinism_ok: Some(true),
            warnings_count: 1,
            hard_warnings_count: 0,
            metrics: vec![
                evaluate_metric("cut_volume_bcm", 1000.001, 1000.0, 0.01, 1e-4),
                evaluate_metric("fill_volume_bcm", 0.0, 0.0, 0.01, 1e-4),
            ],
            notes: None,
        };
        let report = BenchmarkSuiteReport::from_cases(
            "Phase 1 Gate",
            "Minescape",
            vec![case],
            12.345,
            false,
        );

        let mut csv1 = Vec::new();
        let mut csv2 = Vec::new();
        write_benchmark_report_csv_writer(&mut csv1, &report).unwrap();
        write_benchmark_report_csv_writer(&mut csv2, &report).unwrap();
        assert_eq!(csv1, csv2);

        let csv_text = String::from_utf8(csv1).unwrap();
        let csv_lines: Vec<&str> = csv_text.lines().collect();
        assert_eq!(csv_lines[0], BENCHMARK_CSV_HEADER);
        assert_eq!(csv_lines.len(), 3);
        assert!(csv_lines[1].starts_with("case_vol,volume,PASS,cut_volume_bcm,"));
        assert!(csv_lines[2]
            .starts_with("case_vol,volume,PASS,fill_volume_bcm,0.000000,0.000000,0.000000,,"));

        let mut md1 = Vec::new();
        let mut md2 = Vec::new();
        write_benchmark_report_markdown_writer(&mut md1, &report).unwrap();
        write_benchmark_report_markdown_writer(&mut md2, &report).unwrap();
        assert_eq!(md1, md2);

        let md_text = String::from_utf8(md1).unwrap();
        assert!(md_text.contains("# Golden Benchmark Audit Report — Phase 1 Gate"));
        assert!(md_text.contains("**Gate Status:** `PASS`"));
        assert!(md_text.contains("| case_vol | volume | `PASS` |"));
        assert!(md_text.contains("| case_vol | cut_volume_bcm |"));
    }
}
