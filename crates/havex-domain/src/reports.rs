use crate::recipe::VolumeRecipe;
use havex_geom::{GridDiffResult, TinVolumeResult};
use serde::{Deserialize, Serialize};

/// Single row of a Cut/Fill volume report (global surface comparison, per-block boundary, or `TOTAL`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeRowReport {
    pub label: String,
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
