use serde::{Deserialize, Serialize};

/// Z aggregation policy when duplicate XY points fall within the snap tolerance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ZAggregationRule {
    #[default]
    Average,
    Min,
    Max,
    /// Keep the first point's Z and flag any Z conflict exceeding threshold.
    Flag,
}

/// Deterministic sanitization parameters recorded in audit recipes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SanitizeConfig {
    /// XY spatial snap tolerance in meters (default: 0.001 m).
    pub snap_tolerance: f64,
    /// Rule for combining Z values of snapped duplicate XY points.
    pub z_aggregation: ZAggregationRule,
    /// Threshold in meters for reporting Z conflict on snapped XY duplicates.
    pub z_conflict_threshold: f64,
    /// Threshold in meters for triggering a Hard Warning on crossing breaklines.
    pub breakline_z_warning_threshold: f64,
    /// Minimum valid elevation (m); values below are quarantined as outliers.
    pub min_z: f64,
    /// Maximum valid elevation (m); values above are quarantined as outliers.
    pub max_z: f64,
    /// Optional filter to quarantine exact Z == 0.0 points (common missing-Z sentinel).
    pub reject_zero_z: bool,
    /// Maximum chord error (m) when tessellating DXF `LWPOLYLINE` BULGE arcs.
    pub bulge_chord_error: f64,
    /// Minimum valid 2D triangle area (m^2) for `3DFACE` validation (default: 1e-10).
    pub min_triangle_area: f64,
}

impl Default for SanitizeConfig {
    fn default() -> Self {
        Self {
            snap_tolerance: 0.001,
            z_aggregation: ZAggregationRule::Average,
            z_conflict_threshold: 0.05,
            breakline_z_warning_threshold: 0.10,
            min_z: -999.0,
            max_z: 9_999.0,
            reject_zero_z: false,
            bulge_chord_error: 0.05,
            min_triangle_area: 1e-10,
        }
    }
}

/// Audit recipe tracking how a layer was imported and sanitized.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SanitizeRecipe {
    pub source_path: String,
    pub imported_at_unix: u64,
    pub config: SanitizeConfig,
}
