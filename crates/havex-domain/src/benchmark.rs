use crate::multi_seam::SeamSpec;
use crate::recipe::{EdgeLengthMode, SanitizeConfig};
use serde::{Deserialize, Serialize};

/// Epsilon below which `expected.abs()` is treated as zero for relative deviation checks.
pub const REL_TOL_ZERO_EPS: f64 = 1e-12;

fn default_close_tolerance() -> f64 {
    0.001
}

fn default_overdig_tolerance() -> f64 {
    0.15
}

fn default_edge_length_mode() -> EdgeLengthMode {
    EdgeLengthMode::Plan2D
}

/// Type of engineering calculation validated by a golden benchmark case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkCaseKind {
    Volume,
    MultiSeamSr,
    Overdig,
}

impl BenchmarkCaseKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::MultiSeamSr => "multi_seam_sr",
            Self::Overdig => "overdig",
        }
    }
}

/// Surface input file specification inside a benchmark case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceInputSpec {
    pub path: String,
    #[serde(default)]
    pub layers: Vec<String>,
    #[serde(default)]
    pub from_3dface: bool,
}

/// Optional closed boundary polygon specification inside a benchmark case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoundaryInputSpec {
    pub path: String,
    #[serde(default)]
    pub layer: Option<String>,
    #[serde(default)]
    pub ids: Vec<u32>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default = "default_close_tolerance")]
    pub close_tolerance: f64,
    #[serde(default)]
    pub detect_holes: bool,
}

/// Surface, boundary, and processing parameters for a benchmark case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BenchmarkCaseInputs {
    /// Upper surface for `Volume` cases.
    #[serde(default)]
    pub top: Option<SurfaceInputSpec>,
    /// Lower surface for `Volume` cases.
    #[serde(default)]
    pub bottom: Option<SurfaceInputSpec>,

    /// Topography surface for `MultiSeamSr` cases.
    #[serde(default)]
    pub topo: Option<SurfaceInputSpec>,
    /// Pit base surface for `MultiSeamSr` cases.
    #[serde(default)]
    pub pit_base: Option<SurfaceInputSpec>,
    /// Coal seams ordered stratigraphically from top to bottom for `MultiSeamSr` cases.
    #[serde(default)]
    pub seams: Vec<SeamSpec>,

    /// Actual survey surface for `Overdig` cases.
    #[serde(default)]
    pub actual: Option<SurfaceInputSpec>,
    /// Design surface for `Overdig` cases.
    #[serde(default)]
    pub design: Option<SurfaceInputSpec>,
    /// Vertical tolerance `tau` in meters for `Overdig` cases (default `0.15`).
    #[serde(default = "default_overdig_tolerance")]
    pub tolerance_m: f64,

    /// Optional boundary polygon file restricting evaluation footprint.
    #[serde(default)]
    pub boundary: Option<BoundaryInputSpec>,
    /// Deterministic sanitization config applied to loaded inputs.
    #[serde(default)]
    pub sanitize: SanitizeConfig,
    /// Optional maximum edge length filter (meters) applied after TIN build.
    #[serde(default)]
    pub max_edge_length: Option<f64>,
    /// Distance metric used when `max_edge_length` is set.
    #[serde(default = "default_edge_length_mode")]
    pub edge_length_mode: EdgeLengthMode,
    /// Exempt locked breaklines from `max_edge_length` removal.
    #[serde(default)]
    pub preserve_breaklines: bool,
}

/// Sentinel string accepted in JSON manifests for an expected `None` (`"N/A"`) Stripping Ratio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NaSentinel {
    #[serde(
        rename = "N/A",
        alias = "n/a",
        alias = "NA",
        alias = "none",
        alias = "None"
    )]
    Na,
}

/// Expected value for an `Option<f64>` metric (such as `stripping_ratio`), supporting explicit `"N/A"`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExpectedOptionalMetric {
    Value(f64),
    Na(NaSentinel),
}

impl ExpectedOptionalMetric {
    /// Convert to `Option<f64>` (`None` represents `"N/A"`).
    pub fn as_option(self) -> Option<f64> {
        match self {
            Self::Value(v) => Some(v),
            Self::Na(NaSentinel::Na) => None,
        }
    }
}

/// Expected reference metrics for a benchmark case. Only populated (`Some`) fields are validated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ExpectedBenchmarkMetrics {
    // Volume (Cut/Fill) metrics
    #[serde(default)]
    pub cut_volume_bcm: Option<f64>,
    #[serde(default)]
    pub fill_volume_bcm: Option<f64>,
    #[serde(default)]
    pub net_volume_bcm: Option<f64>,
    #[serde(default)]
    pub cut_area_m2: Option<f64>,
    #[serde(default)]
    pub fill_area_m2: Option<f64>,
    #[serde(default)]
    pub coplanar_area_m2: Option<f64>,
    #[serde(default)]
    pub covered_area_m2: Option<f64>,
    #[serde(default)]
    pub uncovered_area_m2: Option<f64>,

    // Multi-Seam SR metrics
    #[serde(default)]
    pub total_excavation_bcm: Option<f64>,
    #[serde(default)]
    pub total_coal_bcm: Option<f64>,
    #[serde(default)]
    pub total_coal_ton: Option<f64>,
    #[serde(default)]
    pub waste_bcm: Option<f64>,
    #[serde(default)]
    pub stripping_ratio: Option<ExpectedOptionalMetric>,
    #[serde(default)]
    pub global_covered_area_m2: Option<f64>,
    #[serde(default)]
    pub global_uncovered_area_m2: Option<f64>,

    // Overdig / Underdig metrics
    #[serde(default)]
    pub overdig_area_m2: Option<f64>,
    #[serde(default)]
    pub overdig_volume_bcm: Option<f64>,
    #[serde(default)]
    pub overdig_excess_beyond_tol_bcm: Option<f64>,
    #[serde(default)]
    pub on_grade_area_m2: Option<f64>,
    #[serde(default)]
    pub on_grade_net_volume_bcm: Option<f64>,
    #[serde(default)]
    pub underdig_area_m2: Option<f64>,
    #[serde(default)]
    pub underdig_volume_bcm: Option<f64>,
    #[serde(default)]
    pub underdig_excess_beyond_tol_bcm: Option<f64>,
    #[serde(default)]
    pub min_dz_m: Option<f64>,
    #[serde(default)]
    pub max_dz_m: Option<f64>,
    #[serde(default)]
    pub mean_dz_m: Option<f64>,
}

/// Specification for a single golden benchmark test case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkCaseSpec {
    pub id: String,
    #[serde(default)]
    pub description: String,
    pub kind: BenchmarkCaseKind,
    pub inputs: BenchmarkCaseInputs,
    #[serde(default)]
    pub optional_if_missing: bool,
    #[serde(default)]
    pub rel_tol_pct: Option<f64>,
    #[serde(default)]
    pub abs_tol: Option<f64>,
    pub expected: ExpectedBenchmarkMetrics,
}

/// Top-level golden benchmark suite manifest loaded from JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkSuiteManifest {
    pub suite_name: String,
    pub reference_software: String,
    pub default_rel_tol_pct: f64,
    pub default_abs_tol: f64,
    pub cases: Vec<BenchmarkCaseSpec>,
}

/// Comparison result for a single validated metric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricComparison {
    pub metric_name: String,
    pub actual: Option<f64>,
    pub expected: Option<f64>,
    pub abs_diff: Option<f64>,
    pub rel_diff_pct: Option<f64>,
    pub rel_tol_pct: f64,
    pub abs_tol: f64,
    pub passed: bool,
}

/// Execution outcome status of a benchmark case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseStatus {
    Pass,
    Fail,
    SkippedMissingInput,
}

impl CaseStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::SkippedMissingInput => "SKIPPED",
        }
    }
}

/// Evaluation report for a single benchmark case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkCaseReport {
    pub id: String,
    pub kind: BenchmarkCaseKind,
    pub status: CaseStatus,
    pub duration_ms: f64,
    pub determinism_ok: Option<bool>,
    pub warnings_count: usize,
    pub hard_warnings_count: usize,
    pub metrics: Vec<MetricComparison>,
    pub notes: Option<String>,
}

/// Complete Golden Benchmark Suite evaluation report (Phase 1 Gate audit artifact).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkSuiteReport {
    pub suite_name: String,
    pub reference_software: String,
    pub total_cases: usize,
    pub passed_cases: usize,
    pub failed_cases: usize,
    pub skipped_cases: usize,
    pub overall_passed: bool,
    pub total_duration_ms: f64,
    pub cases: Vec<BenchmarkCaseReport>,
}

impl BenchmarkSuiteReport {
    /// Construct a deterministic summary report from evaluated case reports.
    ///
    /// When `strict` is `true`, any `SkippedMissingInput` case causes `overall_passed = false`.
    pub fn from_cases(
        suite_name: impl Into<String>,
        reference_software: impl Into<String>,
        cases: Vec<BenchmarkCaseReport>,
        total_duration_ms: f64,
        strict: bool,
    ) -> Self {
        let total_cases = cases.len();
        let mut passed_cases = 0usize;
        let mut failed_cases = 0usize;
        let mut skipped_cases = 0usize;

        for c in &cases {
            match c.status {
                CaseStatus::Pass => passed_cases += 1,
                CaseStatus::Fail => failed_cases += 1,
                CaseStatus::SkippedMissingInput => skipped_cases += 1,
            }
        }

        let overall_passed = failed_cases == 0 && (!strict || skipped_cases == 0);

        Self {
            suite_name: suite_name.into(),
            reference_software: reference_software.into(),
            total_cases,
            passed_cases,
            failed_cases,
            skipped_cases,
            overall_passed,
            total_duration_ms,
            cases,
        }
    }
}

/// Evaluate a scalar `f64` metric against an expected reference value.
///
/// A metric passes if `abs_diff <= abs_tol` OR (`expected.abs() > 1e-12 && rel_diff_pct <= rel_tol_pct`).
/// Non-finite `actual` (`NaN`/`inf`), non-finite `expected`, or invalid tolerances always `FAIL`.
pub fn evaluate_metric(
    metric_name: impl Into<String>,
    actual: f64,
    expected: f64,
    rel_tol_pct: f64,
    abs_tol: f64,
) -> MetricComparison {
    let name = metric_name.into();
    let valid_tols =
        rel_tol_pct.is_finite() && rel_tol_pct >= 0.0 && abs_tol.is_finite() && abs_tol >= 0.0;

    if !actual.is_finite() || !expected.is_finite() || !valid_tols {
        return MetricComparison {
            metric_name: name,
            actual: if actual.is_finite() {
                Some(actual)
            } else {
                None
            },
            expected: if expected.is_finite() {
                Some(expected)
            } else {
                None
            },
            abs_diff: None,
            rel_diff_pct: None,
            rel_tol_pct,
            abs_tol,
            passed: false,
        };
    }

    let abs_diff = (actual - expected).abs();
    let rel_diff_pct = if expected.abs() > REL_TOL_ZERO_EPS {
        Some((abs_diff / expected.abs()) * 100.0)
    } else {
        None
    };

    let passed = abs_diff <= abs_tol || rel_diff_pct.is_some_and(|rel| rel <= rel_tol_pct);

    MetricComparison {
        metric_name: name,
        actual: Some(actual),
        expected: Some(expected),
        abs_diff: Some(abs_diff),
        rel_diff_pct,
        rel_tol_pct,
        abs_tol,
        passed,
    }
}

/// Evaluate an optional `Option<f64>` metric (such as `stripping_ratio` where `None` means `"N/A"`).
pub fn evaluate_optional_metric(
    metric_name: impl Into<String>,
    actual: Option<f64>,
    expected: Option<f64>,
    rel_tol_pct: f64,
    abs_tol: f64,
) -> MetricComparison {
    match (actual, expected) {
        (Some(a), Some(e)) => evaluate_metric(metric_name, a, e, rel_tol_pct, abs_tol),
        (None, None) => MetricComparison {
            metric_name: metric_name.into(),
            actual: None,
            expected: None,
            abs_diff: None,
            rel_diff_pct: None,
            rel_tol_pct,
            abs_tol,
            passed: true,
        },
        (a, e) => MetricComparison {
            metric_name: metric_name.into(),
            actual: a.filter(|v| v.is_finite()),
            expected: e.filter(|v| v.is_finite()),
            abs_diff: None,
            rel_diff_pct: None,
            rel_tol_pct,
            abs_tol,
            passed: false,
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_metric_passes_within_rel_or_abs_tol() {
        // Passes via relative tolerance (0.005% <= 0.01%) even though abs_diff (5.0) > abs_tol (1e-4)
        let m1 = evaluate_metric("cut_volume_bcm", 100_005.0, 100_000.0, 0.01, 1e-4);
        assert!(m1.passed);
        assert!((m1.abs_diff.unwrap() - 5.0).abs() < 1e-12);
        assert!((m1.rel_diff_pct.unwrap() - 0.005).abs() < 1e-12);

        // Fails when both abs_diff and rel_diff_pct exceed tolerance
        let m2 = evaluate_metric("cut_volume_bcm", 100_020.0, 100_000.0, 0.01, 1.0);
        assert!(!m2.passed);
        assert!((m2.rel_diff_pct.unwrap() - 0.02).abs() < 1e-12);

        // Passes via absolute tolerance when expected is small
        let m3 = evaluate_metric("uncovered_area_m2", 0.0005, 0.0002, 0.01, 0.001);
        assert!(m3.passed);
    }

    #[test]
    fn evaluate_metric_expected_zero_avoids_nan_and_inf() {
        let m_pass = evaluate_metric("fill_volume_bcm", 1e-7, 0.0, 0.01, 1e-6);
        assert!(m_pass.passed);
        assert_eq!(m_pass.rel_diff_pct, None);
        assert!((m_pass.abs_diff.unwrap() - 1e-7).abs() < 1e-18);

        let m_fail = evaluate_metric("fill_volume_bcm", 1e-3, 0.0, 0.01, 1e-6);
        assert!(!m_fail.passed);
        assert_eq!(m_fail.rel_diff_pct, None);
    }

    #[test]
    fn evaluate_metric_non_finite_actual_always_fails() {
        let m_nan = evaluate_metric("cut_volume_bcm", f64::NAN, 100.0, 100.0, 1e9);
        assert!(!m_nan.passed);
        assert_eq!(m_nan.actual, None);
        assert_eq!(m_nan.abs_diff, None);
        assert_eq!(m_nan.rel_diff_pct, None);

        let m_inf = evaluate_metric("cut_volume_bcm", f64::INFINITY, 100.0, 100.0, 1e9);
        assert!(!m_inf.passed);
        assert_eq!(m_inf.actual, None);

        let m_neg_inf = evaluate_metric("cut_volume_bcm", f64::NEG_INFINITY, 0.0, 0.01, 1e9);
        assert!(!m_neg_inf.passed);
    }

    #[test]
    fn evaluate_optional_metric_handles_sr_none_and_mismatch() {
        let na_match = evaluate_optional_metric("stripping_ratio", None, None, 0.01, 1e-6);
        assert!(na_match.passed);
        assert_eq!(na_match.actual, None);
        assert_eq!(na_match.expected, None);

        let na_mismatch_a =
            evaluate_optional_metric("stripping_ratio", Some(2.5), None, 0.01, 1e-6);
        assert!(!na_mismatch_a.passed);

        let na_mismatch_b =
            evaluate_optional_metric("stripping_ratio", None, Some(2.5), 0.01, 1e-6);
        assert!(!na_mismatch_b.passed);

        let val_match =
            evaluate_optional_metric("stripping_ratio", Some(2.5001), Some(2.5), 0.01, 1e-6);
        assert!(val_match.passed);
    }

    #[test]
    fn suite_report_strict_flag_controls_skipped_pass() {
        let skipped = BenchmarkCaseReport {
            id: "opt_case".to_string(),
            kind: BenchmarkCaseKind::Volume,
            status: CaseStatus::SkippedMissingInput,
            duration_ms: 0.0,
            determinism_ok: None,
            warnings_count: 0,
            hard_warnings_count: 0,
            metrics: Vec::new(),
            notes: Some("missing optional file".to_string()),
        };

        let non_strict = BenchmarkSuiteReport::from_cases(
            "suite",
            "Minescape",
            vec![skipped.clone()],
            0.5,
            false,
        );
        assert!(non_strict.overall_passed);
        assert_eq!(non_strict.skipped_cases, 1);

        let strict =
            BenchmarkSuiteReport::from_cases("suite", "Minescape", vec![skipped], 0.5, true);
        assert!(!strict.overall_passed);
        assert_eq!(strict.skipped_cases, 1);
    }
}
