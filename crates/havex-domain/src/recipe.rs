use crate::multi_seam::{MultiSeamConfig, OverdigConfig};
pub use havex_geom::EdgeLengthMode;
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
    #[serde(default)]
    pub source_sha256: Option<String>,
    pub imported_at_unix: u64,
    pub config: SanitizeConfig,
}

/// Selection contract for applying boundary polygons across layers/features
/// (used by TIN clipping, M3 block volume evaluation, and M4/M5 click-to-pick UI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum BoundarySelection {
    #[default]
    None,
    AllInLayer {
        layer_id: String,
    },
    SelectedFeatures {
        layer_id: String,
        feature_ids: Vec<u32>,
    },
}

/// Deterministic parameters for building and manipulating a 2.5D TIN surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinBuildConfig {
    /// Optional maximum edge length filter (meters).
    pub max_edge_length: Option<f64>,
    /// Distance metric used when `max_edge_length` is set (`plan2_d` or `slope3_d`).
    pub edge_length_mode: EdgeLengthMode,
    /// Optional reference ID/path of the boundary polygon used to clip the TIN.
    pub clip_boundary_id: Option<String>,
    /// Active boundary selection mode (`none`, `all_in_layer`, or `selected_features`).
    #[serde(default)]
    pub boundary_selection: BoundarySelection,
    /// Minimum valid 2D triangle area (m^2), default `1e-10`.
    pub min_triangle_area: f64,
    /// Optional list of source layer names included in the TIN build (empty = all layers).
    pub layer_filter: Vec<String>,
}

impl Default for TinBuildConfig {
    fn default() -> Self {
        Self {
            max_edge_length: None,
            edge_length_mode: EdgeLengthMode::Plan2D,
            clip_boundary_id: None,
            boundary_selection: BoundarySelection::None,
            min_triangle_area: 1e-10,
            layer_filter: Vec::new(),
        }
    }
}

/// Audit recipe tracking how a `SurfaceLayer` TIN was generated and manipulated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinBuildRecipe {
    pub source_path: String,
    #[serde(default)]
    pub source_sha256: Option<String>,
    pub built_at_unix: u64,
    pub sanitize: Option<SanitizeConfig>,
    pub config: TinBuildConfig,
}

/// Deterministic parameters for an Exact TIN-to-TIN Cut/Fill volume calculation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeConfig {
    pub top_source: String,
    pub bottom_source: String,
    pub boundary_source: Option<String>,
    #[serde(default)]
    pub boundary_selection: BoundarySelection,
    pub per_boundary: bool,
    pub grid_check_cell_size: Option<f64>,
}

/// Audit recipe tracking how a Cut/Fill `VolumeReport` was produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolumeRecipe {
    pub computed_at_unix: u64,
    pub config: VolumeConfig,
}

/// Audit recipe tracking how a `MultiSeamSrReport` was produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSeamSrRecipe {
    pub computed_at_unix: u64,
    pub config: MultiSeamConfig,
}

/// Audit recipe tracking how an `OverdigReport` was produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverdigRecipe {
    pub computed_at_unix: u64,
    pub config: OverdigConfig,
}

/// Audit recipe tracking how a `BenchmarkSuiteReport` was executed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchmarkRecipe {
    pub manifest_path: String,
    pub executed_at_unix: u64,
    pub filter: Option<String>,
    pub check_determinism: bool,
    pub strict: bool,
}

/// Deterministic parameters for extracting vector elevation contours from a TIN surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourConfig {
    pub interval: f64,
    pub major_interval: Option<f64>,
    pub z_min: Option<f64>,
    pub z_max: Option<f64>,
    pub major_layer: String,
    pub minor_layer: String,
}

impl Default for ContourConfig {
    fn default() -> Self {
        Self {
            interval: 1.0,
            major_interval: Some(5.0),
            z_min: None,
            z_max: None,
            major_layer: "CONTOUR_MAJOR".to_string(),
            minor_layer: "CONTOUR_MINOR".to_string(),
        }
    }
}

/// Audit recipe tracking how a `ContourSummary` / contour DXF export was generated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourRecipe {
    pub source_path: String,
    pub generated_at_unix: u64,
    pub config: ContourConfig,
}

fn default_vertical_exaggeration() -> f64 {
    1.0
}

/// Stored 2D cross-section line/polyline configuration inside `project.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionLineConfig {
    pub id: String,
    pub name: String,
    /// Ordered 2D UTM coordinates `[Easting, Northing]` defining the section line/polyline.
    pub vertices: Vec<[f64; 2]>,
    /// Explicit vertical exaggeration factor (default `1.0` for locked 1:1 ratio).
    #[serde(default = "default_vertical_exaggeration")]
    pub vertical_exaggeration: f64,
    /// Optional layer IDs included in this cross-section view.
    #[serde(default)]
    pub surface_layer_ids: Vec<String>,
}

/// Unified audit recipe attached to derived layers in `project.json` (PRD 7.3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayerAuditRecipe {
    #[serde(default)]
    pub source_path: Option<String>,
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub imported_at_unix: Option<u64>,
    #[serde(default)]
    pub sanitize: Option<SanitizeRecipe>,
    #[serde(default)]
    pub tin_build: Option<TinBuildRecipe>,
    #[serde(default)]
    pub volume: Option<VolumeRecipe>,
    #[serde(default)]
    pub multi_seam_sr: Option<MultiSeamSrRecipe>,
    #[serde(default)]
    pub overdig: Option<OverdigRecipe>,
    #[serde(default)]
    pub contour: Option<ContourRecipe>,
}
