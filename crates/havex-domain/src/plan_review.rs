use havex_geom::{
    CutInDesignGeomMetrics, CutOutOfDesignGeomMetrics, DzBinCategory, DzClassGeomResult,
    FillInDesignGeomMetrics, FillOutOfDesignGeomMetrics, HotspotGeomResult, HotspotKind,
    PlanReviewBlockGeomResult, PlanReviewGeomResult, PlanReviewMode, PlanReviewZoneGeomMetrics,
};
use serde::{Deserialize, Serialize};

/// Line dash style for custom 2D vector overlays in `rainbow_contour_map.png` and `rc-viewer/2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayDashStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    DashDot,
}

impl OverlayDashStyle {
    /// Wire string expected by `viewer_payload.json` (`overlays.custom[].dash`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Dashed => "dashed",
            Self::Dotted => "dotted",
            Self::DashDot => "dashdot",
        }
    }
}

/// Custom 2D vector overlay (polylines / polygons) attached from Havex `Layer Tree` or CLI `--overlay`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomOverlaySpec {
    pub name: String,
    pub color_hex: String,
    pub dash: OverlayDashStyle,
    /// Open or closed 2D coordinate paths `[[easting, northing], ...]`.
    pub paths: Vec<Vec<[f64; 2]>>,
}

/// User configuration for a Cut-Only or Fill-Only Plan Review run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReviewConfig {
    pub mode: PlanReviewMode,
    pub period_label: String,
    pub tolerance_m: f64,
    pub dz_interval_m: f64,
    pub dz_min_m: f64,
    pub dz_max_m: f64,
    pub max_hotspots_per_kind: usize,
    pub hotspot_min_sep_m: f64,
    pub show_topo_contours: bool,
    pub include_gps: bool,
    #[serde(default)]
    pub custom_overlays: Vec<CustomOverlaySpec>,
}

impl Default for PlanReviewConfig {
    fn default() -> Self {
        Self {
            mode: PlanReviewMode::Cut,
            period_label: "Plan Review".to_string(),
            tolerance_m: 0.5,
            dz_interval_m: 1.0,
            dz_min_m: -5.0,
            dz_max_m: 5.0,
            max_hotspots_per_kind: 5,
            hotspot_min_sep_m: 15.0,
            show_topo_contours: true,
            include_gps: false,
            custom_overlays: Vec::new(),
        }
    }
}

/// In-Design KPIs for Cut-Only mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct InDesignMetrics {
    pub total_area_m2: f64,
    pub overdig_area_m2: f64,
    pub underdig_area_m2: f64,
    pub on_design_area_m2: f64,
    pub compliance_pct: f64,
    pub min_dz_m: Option<f64>,
    pub max_dz_m: Option<f64>,
    pub mean_dz_m: Option<f64>,
    pub planned_cut_volume_bcm: f64,
    pub actual_cut_volume_bcm: f64,
    pub overdig_volume_bcm: f64,
    pub underdig_volume_bcm: f64,
    pub on_design_volume_bcm: f64,
}

impl From<CutInDesignGeomMetrics> for InDesignMetrics {
    fn from(m: CutInDesignGeomMetrics) -> Self {
        Self {
            total_area_m2: m.total_area_m2,
            overdig_area_m2: m.overdig_area_m2,
            underdig_area_m2: m.underdig_area_m2,
            on_design_area_m2: m.on_design_area_m2,
            compliance_pct: m.compliance_pct,
            min_dz_m: m.min_dz_m,
            max_dz_m: m.max_dz_m,
            mean_dz_m: m.mean_dz_m,
            planned_cut_volume_bcm: m.planned_cut_volume_bcm,
            actual_cut_volume_bcm: m.actual_cut_volume_bcm,
            overdig_volume_bcm: m.overdig_volume_bcm,
            underdig_volume_bcm: m.underdig_volume_bcm,
            on_design_volume_bcm: m.on_design_volume_bcm,
        }
    }
}

/// Out-of-Design KPIs for Cut-Only mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct OutOfDesignMetrics {
    pub total_area_m2: f64,
    pub unplanned_overdig_area_m2: f64,
    pub unplanned_overdig_volume_bcm: f64,
    pub out_of_design_fill_area_m2: f64,
    pub out_of_design_fill_volume_bcm: f64,
    pub unchanged_area_m2: f64,
}

impl From<CutOutOfDesignGeomMetrics> for OutOfDesignMetrics {
    fn from(m: CutOutOfDesignGeomMetrics) -> Self {
        Self {
            total_area_m2: m.total_area_m2,
            unplanned_overdig_area_m2: m.unplanned_overdig_area_m2,
            unplanned_overdig_volume_bcm: m.unplanned_overdig_volume_bcm,
            out_of_design_fill_area_m2: m.out_of_design_fill_area_m2,
            out_of_design_fill_volume_bcm: m.out_of_design_fill_volume_bcm,
            unchanged_area_m2: m.unchanged_area_m2,
        }
    }
}

/// In-Design KPIs for Fill-Only mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FillInDesignMetrics {
    pub total_area_m2: f64,
    pub overfill_area_m2: f64,
    pub underfill_area_m2: f64,
    pub on_design_area_m2: f64,
    pub compliance_pct: f64,
    pub min_dz_m: Option<f64>,
    pub max_dz_m: Option<f64>,
    pub mean_dz_m: Option<f64>,
    pub planned_fill_volume_bcm: f64,
    pub actual_fill_volume_bcm: f64,
    pub overfill_volume_bcm: f64,
    pub underfill_volume_bcm: f64,
    pub on_design_volume_bcm: f64,
}

impl From<FillInDesignGeomMetrics> for FillInDesignMetrics {
    fn from(m: FillInDesignGeomMetrics) -> Self {
        Self {
            total_area_m2: m.total_area_m2,
            overfill_area_m2: m.overfill_area_m2,
            underfill_area_m2: m.underfill_area_m2,
            on_design_area_m2: m.on_design_area_m2,
            compliance_pct: m.compliance_pct,
            min_dz_m: m.min_dz_m,
            max_dz_m: m.max_dz_m,
            mean_dz_m: m.mean_dz_m,
            planned_fill_volume_bcm: m.planned_fill_volume_bcm,
            actual_fill_volume_bcm: m.actual_fill_volume_bcm,
            overfill_volume_bcm: m.overfill_volume_bcm,
            underfill_volume_bcm: m.underfill_volume_bcm,
            on_design_volume_bcm: m.on_design_volume_bcm,
        }
    }
}

/// Out-of-Design KPIs for Fill-Only mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FillOutOfDesignMetrics {
    pub total_area_m2: f64,
    pub unplanned_fill_area_m2: f64,
    pub unplanned_fill_volume_bcm: f64,
    pub unchanged_area_m2: f64,
}

impl From<FillOutOfDesignGeomMetrics> for FillOutOfDesignMetrics {
    fn from(m: FillOutOfDesignGeomMetrics) -> Self {
        Self {
            total_area_m2: m.total_area_m2,
            unplanned_fill_area_m2: m.unplanned_fill_area_m2,
            unplanned_fill_volume_bcm: m.unplanned_fill_volume_bcm,
            unchanged_area_m2: m.unchanged_area_m2,
        }
    }
}

/// Mode-typed zone metrics (total or per-block).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PlanReviewZoneMetrics {
    Cut {
        in_design: InDesignMetrics,
        out_of_design: OutOfDesignMetrics,
    },
    Fill {
        in_design: FillInDesignMetrics,
        out_of_design: FillOutOfDesignMetrics,
    },
}

impl From<PlanReviewZoneGeomMetrics> for PlanReviewZoneMetrics {
    fn from(z: PlanReviewZoneGeomMetrics) -> Self {
        match z {
            PlanReviewZoneGeomMetrics::Cut {
                in_design,
                out_of_design,
            } => Self::Cut {
                in_design: in_design.into(),
                out_of_design: out_of_design.into(),
            },
            PlanReviewZoneGeomMetrics::Fill {
                in_design,
                out_of_design,
            } => Self::Fill {
                in_design: in_design.into(),
                out_of_design: out_of_design.into(),
            },
        }
    }
}

/// Per-block metrics row in a `PlanReviewSummaryReport`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReviewBlockReport {
    pub block_name: String,
    pub metrics: PlanReviewZoneMetrics,
}

impl From<PlanReviewBlockGeomResult> for PlanReviewBlockReport {
    fn from(b: PlanReviewBlockGeomResult) -> Self {
        Self {
            block_name: b.block_name,
            metrics: b.metrics.into(),
        }
    }
}

/// Area and volume distribution for a single ΔZ elevation class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DzClassMetrics {
    pub label: String,
    pub dz_low: Option<f64>,
    pub dz_high: Option<f64>,
    pub category: DzBinCategory,
    pub area_m2: f64,
    pub volume_bcm: f64,
}

impl From<DzClassGeomResult> for DzClassMetrics {
    fn from(c: DzClassGeomResult) -> Self {
        Self {
            label: c.bin.label,
            dz_low: c.bin.low,
            dz_high: c.bin.high,
            category: c.bin.category,
            area_m2: c.area_m2,
            volume_bcm: c.volume_bcm,
        }
    }
}

/// Top extreme deviation point in world UTM coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HotspotRecord {
    pub kind: HotspotKind,
    pub x: f64,
    pub y: f64,
    pub dz_m: f64,
    pub in_design: bool,
    pub block_name: Option<String>,
}

impl From<HotspotGeomResult> for HotspotRecord {
    fn from(h: HotspotGeomResult) -> Self {
        Self {
            kind: h.kind,
            x: h.x,
            y: h.y,
            dz_m: h.dz_m,
            in_design: h.in_design,
            block_name: h.block_name,
        }
    }
}

/// Complete domain summary report for a 3-surface Exact TIN-to-TIN Plan Review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReviewSummaryReport {
    pub schema_version: String,
    pub mode: PlanReviewMode,
    pub period_label: String,
    pub tolerance_m: f64,
    pub volume_method: String,
    pub totals: PlanReviewZoneMetrics,
    pub elevation_classes: Vec<DzClassMetrics>,
    pub per_block: Vec<PlanReviewBlockReport>,
    pub hotspots: Vec<HotspotRecord>,
    pub new_cleared_area_m2: f64,
    pub warnings: Vec<String>,
    pub elapsed_ms: f64,
}

impl PlanReviewSummaryReport {
    /// Convert a `havex_geom::PlanReviewGeomResult` into a domain `PlanReviewSummaryReport`.
    pub fn from_geom_result(
        period_label: impl Into<String>,
        result: PlanReviewGeomResult,
        elapsed_ms: f64,
    ) -> Self {
        let mut warnings = Vec::new();
        if result.new_cleared_area_m2 > 0.0 {
            let ha = result.new_cleared_area_m2 / 10_000.0;
            warnings.push(format!(
                "New cleared area without Topo Awal baseline detected: {ha:.4} ha (excluded from ΔZ volume)."
            ));
        }
        Self {
            schema_version: "1.0".to_string(),
            mode: result.mode,
            period_label: period_label.into(),
            tolerance_m: result.tolerance_m,
            volume_method: "exact_tin_to_tin".to_string(),
            totals: result.totals.into(),
            elevation_classes: result
                .elevation_classes
                .into_iter()
                .map(DzClassMetrics::from)
                .collect(),
            per_block: result
                .per_block
                .into_iter()
                .map(PlanReviewBlockReport::from)
                .collect(),
            hotspots: result
                .hotspots
                .into_iter()
                .map(HotspotRecord::from)
                .collect(),
            new_cleared_area_m2: result.new_cleared_area_m2,
            warnings,
            elapsed_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use havex_geom::DzBinSpec;

    #[test]
    fn summary_report_conversion_preserves_cut_metrics_and_warnings() {
        let geom = PlanReviewGeomResult {
            mode: PlanReviewMode::Cut,
            tolerance_m: 0.5,
            totals: PlanReviewZoneGeomMetrics::Cut {
                in_design: CutInDesignGeomMetrics {
                    total_area_m2: 100.0,
                    overdig_area_m2: 20.0,
                    underdig_area_m2: 30.0,
                    on_design_area_m2: 50.0,
                    compliance_pct: 50.0,
                    min_dz_m: Some(-2.0),
                    max_dz_m: Some(1.5),
                    mean_dz_m: Some(0.1),
                    planned_cut_volume_bcm: 500.0,
                    actual_cut_volume_bcm: 450.0,
                    overdig_volume_bcm: 50.0,
                    underdig_volume_bcm: 100.0,
                    on_design_volume_bcm: 400.0,
                },
                out_of_design: CutOutOfDesignGeomMetrics::default(),
            },
            elevation_classes: vec![DzClassGeomResult {
                bin: DzBinSpec {
                    low: Some(-0.5),
                    high: Some(0.5),
                    label: "On-Design (±0.5 m)".to_string(),
                    category: DzBinCategory::OnDesign,
                },
                area_m2: 50.0,
                volume_bcm: 5.0,
            }],
            per_block: vec![],
            hotspots: vec![HotspotGeomResult {
                kind: HotspotKind::Overdig,
                x: 420_000.0,
                y: 9_689_000.0,
                dz_m: -2.0,
                in_design: true,
                block_name: Some("B1".to_string()),
            }],
            new_cleared_area_m2: 2500.0,
        };

        let report = PlanReviewSummaryReport::from_geom_result("W50 2026", geom, 12.5);
        assert_eq!(report.schema_version, "1.0");
        assert_eq!(report.volume_method, "exact_tin_to_tin");
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.hotspots.len(), 1);
        assert_eq!(report.hotspots[0].block_name.as_deref(), Some("B1"));
    }
}
