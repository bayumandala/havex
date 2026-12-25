use crate::recipe::{ContourRecipe, MultiSeamSrRecipe, OverdigRecipe, VolumeRecipe};
use havex_geom::{
    ContourResult, ElevationSlice, GridDiffResult, MultiSeamGeomResult, OverdigGeomResult,
    SeamGeomResult, SeamWarning, SeamWarningSeverity, TinVolumeResult,
};
use serde::{Deserialize, Serialize};

/// Single row of a Cut/Fill volume report (global surface comparison, per-block boundary, or `TOTAL`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeRowReport {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_z: Option<f64>,
    pub cut_volume_bcm: f64,
    pub fill_volume_bcm: f64,
    pub net_volume_bcm: f64,
    pub cut_area_m2: f64,
    pub fill_area_m2: f64,
    pub coplanar_area_m2: f64,
    pub covered_area_m2: f64,
    pub boundary_area_m2: Option<f64>,
    pub uncovered_area_m2: f64,
}

impl VolumeRowReport {
    /// Convert a `TinVolumeResult` into a labeled report row.
    pub fn from_result(label: impl Into<String>, r: TinVolumeResult) -> Self {
        Self {
            label: label.into(),
            bench_label: None,
            min_z: None,
            max_z: None,
            cut_volume_bcm: r.cut_volume_bcm,
            fill_volume_bcm: r.fill_volume_bcm,
            net_volume_bcm: r.net_volume_bcm,
            cut_area_m2: r.cut_area_m2,
            fill_area_m2: r.fill_area_m2,
            coplanar_area_m2: r.coplanar_area_m2,
            covered_area_m2: r.covered_area_m2,
            boundary_area_m2: r.boundary_area_m2,
            uncovered_area_m2: r.uncovered_area_m2,
        }
    }

    /// Convert a per-elevation `TinVolumeResult` into a labeled report row with bench metadata.
    pub fn from_elevation_result(
        label: impl Into<String>,
        slice: &ElevationSlice,
        r: TinVolumeResult,
    ) -> Self {
        let mut row = Self::from_result(label, r);
        row.bench_label = Some(slice.label.clone());
        row.min_z = Some(slice.min_z);
        row.max_z = Some(slice.max_z);
        row
    }
}

/// Summary comparing secondary regular-grid difference evaluation against Exact TIN-to-TIN.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridSanitySummary {
    pub cell_size: f64,
    pub nx: usize,
    pub ny: usize,
    pub cut_volume_bcm: f64,
    pub fill_volume_bcm: f64,
    pub net_volume_bcm: f64,
    pub covered_area_m2: f64,
    /// Relative deviation `|grid_cut - exact_cut| / exact_cut * 100.0`, or `None` if `exact_cut == 0`.
    pub cut_deviation_pct: Option<f64>,
    /// Relative deviation `|grid_fill - exact_fill| / exact_fill * 100.0`, or `None` if `exact_fill == 0`.
    pub fill_deviation_pct: Option<f64>,
}

impl GridSanitySummary {
    /// Build a sanity-check summary from a `GridDiffResult` and its reference `TinVolumeResult`.
    pub fn from_grid_diff(grid: &GridDiffResult, exact: &TinVolumeResult) -> Self {
        let cut_deviation_pct = if exact.cut_volume_bcm.abs() > 1e-12 {
            Some((grid.cut_volume_bcm - exact.cut_volume_bcm).abs() / exact.cut_volume_bcm * 100.0)
        } else {
            None
        };
        let fill_deviation_pct = if exact.fill_volume_bcm.abs() > 1e-12 {
            Some(
                (grid.fill_volume_bcm - exact.fill_volume_bcm).abs() / exact.fill_volume_bcm
                    * 100.0,
            )
        } else {
            None
        };
        Self {
            cell_size: grid.cell_size,
            nx: grid.nx,
            ny: grid.ny,
            cut_volume_bcm: grid.cut_volume_bcm,
            fill_volume_bcm: grid.fill_volume_bcm,
            net_volume_bcm: grid.net_volume_bcm,
            covered_area_m2: grid.covered_area_m2,
            cut_deviation_pct,
            fill_deviation_pct,
        }
    }
}

/// Complete serializable Cut/Fill volume report (single-row or `--per-boundary` + `TOTAL`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeReport {
    pub recipe: VolumeRecipe,
    pub rows: Vec<VolumeRowReport>,
    pub total: VolumeRowReport,
    pub grid_sanity: Option<GridSanitySummary>,
    pub elapsed_ms: f64,
}

/// Engineering warning severity level for calculation reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    HardWarning,
}

impl From<SeamWarningSeverity> for Severity {
    fn from(value: SeamWarningSeverity) -> Self {
        match value {
            SeamWarningSeverity::Warning => Self::Warning,
            SeamWarningSeverity::HardWarning => Self::HardWarning,
        }
    }
}

/// Structured engineering warning emitted by Multi-Seam SR or spatial QA checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineeringWarning {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub affected_area_m2: f64,
}

impl From<SeamWarning> for EngineeringWarning {
    fn from(w: SeamWarning) -> Self {
        Self {
            severity: w.severity.into(),
            code: w.code,
            message: w.message,
            affected_area_m2: w.affected_area_m2,
        }
    }
}

/// Format an optional Stripping Ratio (`BCM/ton`), returning `"N/A"` when `None` or non-finite (`DEC-007`).
pub fn format_sr(sr: Option<f64>) -> String {
    match sr {
        Some(v) if v.is_finite() => format!("{v:.6}"),
        _ => "N/A".to_string(),
    }
}

/// Per-seam analytical breakdown in a Multi-Seam SR report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeamReport {
    pub seam_name: String,
    pub sg: f64,
    pub recovery: f64,
    pub cot_m: f64,
    pub coal_volume_bcm: f64,
    pub coal_tonnage_mt: f64,
    pub coal_area_m2: f64,
    pub below_cot_bcm: f64,
    pub below_cot_area_m2: f64,
    pub seam_covered_area_m2: f64,
    pub seam_uncovered_area_m2: f64,
    pub inverted_area_m2: f64,
    pub overlap_clamped_area_m2: f64,
}

impl From<SeamGeomResult> for SeamReport {
    fn from(s: SeamGeomResult) -> Self {
        Self {
            seam_name: s.name,
            sg: s.sg,
            recovery: s.recovery,
            cot_m: s.cot,
            coal_volume_bcm: s.coal_volume_bcm,
            coal_tonnage_mt: s.coal_tonnage_mt,
            coal_area_m2: s.coal_area_m2,
            below_cot_bcm: s.below_cot_volume_bcm,
            below_cot_area_m2: s.below_cot_area_m2,
            seam_covered_area_m2: s.seam_covered_area_m2,
            seam_uncovered_area_m2: s.seam_uncovered_area_m2,
            inverted_area_m2: s.inverted_area_m2,
            overlap_clamped_area_m2: s.overlap_clamped_area_m2,
        }
    }
}

/// Multi-Seam SR summary for a single evaluation zone (`GLOBAL`, per-boundary block, or `TOTAL`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSeamSrBlockReport {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_z: Option<f64>,
    pub total_excavation_bcm: f64,
    pub total_coal_bcm: f64,
    pub total_coal_ton: f64,
    pub waste_bcm: f64,
    pub stripping_ratio: Option<f64>,
    pub global_covered_area_m2: f64,
    pub cut_footprint_area_m2: f64,
    pub boundary_area_m2: Option<f64>,
    pub global_uncovered_area_m2: f64,
    pub seams: Vec<SeamReport>,
    pub warnings: Vec<EngineeringWarning>,
}

impl MultiSeamSrBlockReport {
    /// Convert a `MultiSeamGeomResult` into a labeled report block.
    pub fn from_result(label: impl Into<String>, r: MultiSeamGeomResult) -> Self {
        Self {
            label: label.into(),
            bench_label: None,
            min_z: None,
            max_z: None,
            total_excavation_bcm: r.total_excavation_bcm,
            total_coal_bcm: r.total_coal_bcm,
            total_coal_ton: r.total_coal_ton,
            waste_bcm: r.waste_bcm,
            stripping_ratio: r.stripping_ratio,
            global_covered_area_m2: r.global_covered_area_m2,
            cut_footprint_area_m2: r.cut_footprint_area_m2,
            boundary_area_m2: r.boundary_area_m2,
            global_uncovered_area_m2: r.global_uncovered_area_m2,
            seams: r.seams.into_iter().map(SeamReport::from).collect(),
            warnings: r
                .warnings
                .into_iter()
                .map(EngineeringWarning::from)
                .collect(),
        }
    }

    /// Convert a per-elevation `MultiSeamGeomResult` into a labeled report block with bench metadata.
    pub fn from_elevation_result(
        label: impl Into<String>,
        slice: &ElevationSlice,
        r: MultiSeamGeomResult,
    ) -> Self {
        let mut block = Self::from_result(label, r);
        block.bench_label = Some(slice.label.clone());
        block.min_z = Some(slice.min_z);
        block.max_z = Some(slice.max_z);
        block
    }
}

/// Complete serializable Multi-Seam Stripping Ratio report (single-zone or `--per-boundary` + `TOTAL`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSeamSrReport {
    pub recipe: MultiSeamSrRecipe,
    pub rows: Vec<MultiSeamSrBlockReport>,
    pub total: MultiSeamSrBlockReport,
    pub elapsed_ms: f64,
}

/// Single row of an Overdig / On-Grade / Underdig report (`GLOBAL`, per-boundary block, or `TOTAL`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverdigRowReport {
    pub label: String,
    pub tolerance_m: f64,
    pub overdig_area_m2: f64,
    pub overdig_volume_bcm: f64,
    pub overdig_excess_beyond_tol_bcm: f64,
    pub on_grade_area_m2: f64,
    pub on_grade_net_volume_bcm: f64,
    pub underdig_area_m2: f64,
    pub underdig_volume_bcm: f64,
    pub underdig_excess_beyond_tol_bcm: f64,
    pub covered_area_m2: f64,
    pub boundary_area_m2: Option<f64>,
    pub uncovered_area_m2: f64,
    pub min_dz_m: Option<f64>,
    pub max_dz_m: Option<f64>,
    pub mean_dz_m: Option<f64>,
}

impl OverdigRowReport {
    /// Convert an `OverdigGeomResult` into a labeled report row.
    pub fn from_result(label: impl Into<String>, r: OverdigGeomResult) -> Self {
        Self {
            label: label.into(),
            tolerance_m: r.tolerance_m,
            overdig_area_m2: r.overdig_area_m2,
            overdig_volume_bcm: r.overdig_volume_bcm,
            overdig_excess_beyond_tol_bcm: r.overdig_excess_beyond_tol_bcm,
            on_grade_area_m2: r.on_grade_area_m2,
            on_grade_net_volume_bcm: r.on_grade_net_volume_bcm,
            underdig_area_m2: r.underdig_area_m2,
            underdig_volume_bcm: r.underdig_volume_bcm,
            underdig_excess_beyond_tol_bcm: r.underdig_excess_beyond_tol_bcm,
            covered_area_m2: r.covered_area_m2,
            boundary_area_m2: r.boundary_area_m2,
            uncovered_area_m2: r.uncovered_area_m2,
            min_dz_m: r.min_dz_m,
            max_dz_m: r.max_dz_m,
            mean_dz_m: r.mean_dz_m,
        }
    }
}

/// Complete serializable Overdig / Underdig report (single-row or `--per-boundary` + `TOTAL`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverdigReport {
    pub recipe: OverdigRecipe,
    pub rows: Vec<OverdigRowReport>,
    pub total: OverdigRowReport,
    pub grid_sanity: Option<GridSanitySummary>,
    pub elapsed_ms: f64,
}

/// Serializable summary of an elevation contour extraction run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourSummary {
    pub recipe: ContourRecipe,
    pub level_count: usize,
    pub polyline_count: usize,
    pub major_count: usize,
    pub minor_count: usize,
    pub closed_count: usize,
    pub total_length_2d_m: f64,
    pub min_level_z: Option<f64>,
    pub max_level_z: Option<f64>,
    pub elapsed_ms: f64,
}

impl ContourSummary {
    /// Build a [`ContourSummary`] from a [`ContourResult`] and its audit [`ContourRecipe`].
    pub fn from_result(recipe: ContourRecipe, result: &ContourResult, elapsed_ms: f64) -> Self {
        Self {
            recipe,
            level_count: result.levels.len(),
            polyline_count: result.polylines.len(),
            major_count: result.major_count(),
            minor_count: result.minor_count(),
            closed_count: result.closed_count(),
            total_length_2d_m: result.total_length_2d(),
            min_level_z: result.levels.first().copied(),
            max_level_z: result.levels.last().copied(),
            elapsed_ms,
        }
    }
}
