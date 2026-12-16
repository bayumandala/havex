use crate::recipe::BoundarySelection;
use serde::{Deserialize, Serialize};

fn default_recovery() -> f64 {
    1.0
}

fn default_tolerance() -> f64 {
    0.15
}

/// Specification for a single coal seam in a Multi-Seam Stripping Ratio configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeamSpec {
    pub name: String,
    pub roof_source: String,
    pub floor_source: String,
    #[serde(default)]
    pub roof_layers: Vec<String>,
    #[serde(default)]
    pub floor_layers: Vec<String>,
    #[serde(default)]
    pub roof_from_3dface: bool,
    #[serde(default)]
    pub floor_from_3dface: bool,
    /// Coal specific gravity / density in `t/m^3` (must be finite and `> 0`).
    pub sg: f64,
    /// Coal recovery factor in `(0, 1]` (default `1.0`).
    #[serde(default = "default_recovery")]
    pub recovery: f64,
    /// Cut-off thickness in meters (must be finite and `>= 0`, default `0.0`).
    #[serde(default)]
    pub cot: f64,
}

/// Deterministic configuration for Multi-Seam Stripping Ratio calculation (`DEC-007`, `DEC-008`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSeamConfig {
    pub topo_source: String,
    pub pit_base_source: String,
    #[serde(default)]
    pub topo_layers: Vec<String>,
    #[serde(default)]
    pub pit_base_layers: Vec<String>,
    #[serde(default)]
    pub topo_from_3dface: bool,
    #[serde(default)]
    pub pit_base_from_3dface: bool,
    /// Ordered stratigraphically from **top to bottom**.
    pub seams: Vec<SeamSpec>,
    #[serde(default)]
    pub boundary_source: Option<String>,
    #[serde(default)]
    pub boundary_selection: BoundarySelection,
    #[serde(default)]
    pub per_boundary: bool,
}

/// Deterministic configuration for Overdig / On-Grade / Underdig evaluation (`DEC-007`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverdigConfig {
    pub actual_source: String,
    pub design_source: String,
    /// Vertical tolerance `tau` in meters (`>= 0`, default `0.15`).
    #[serde(default = "default_tolerance")]
    pub tolerance_m: f64,
    #[serde(default)]
    pub boundary_source: Option<String>,
    #[serde(default)]
    pub boundary_selection: BoundarySelection,
    #[serde(default)]
    pub per_boundary: bool,
    #[serde(default)]
    pub grid_check_cell_size: Option<f64>,
}
