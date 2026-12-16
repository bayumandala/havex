use crate::layer::LayerMeta;
use crate::multi_seam::{MultiSeamConfig, OverdigConfig};
use crate::recipe::SectionLineConfig;
use serde::{Deserialize, Serialize};

/// Coordinate Reference System metadata (1 project = 1 UTM zone in v0.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrsInfo {
    pub epsg: Option<u32>,
    pub name: String,
}

impl Default for CrsInfo {
    fn default() -> Self {
        Self {
            epsg: None,
            name: "Unspecified UTM".to_string(),
        }
    }
}

/// Top-level Havex project manifest model persisted as `project.json` (PRD 7.1 & 7.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub name: String,
    pub crs: CrsInfo,
    /// Optional project-level RTC origin `[E, N, Z]` in `f64` UTM coordinates.
    #[serde(default)]
    pub project_origin: Option<[f64; 3]>,
    #[serde(default)]
    pub layers: Vec<LayerMeta>,
    /// Saved Multi-Seam Stripping Ratio configurations.
    #[serde(default)]
    pub sr_configs: Vec<MultiSeamConfig>,
    /// Saved Overdig / Underdig configurations.
    #[serde(default)]
    pub overdig_configs: Vec<OverdigConfig>,
    /// Saved 2D cross-section line/polyline configurations.
    #[serde(default)]
    pub section_configs: Vec<SectionLineConfig>,
    /// Optional relative path to the latest diagnostic report (e.g. `diagnostics/last_import_report.json`).
    #[serde(default)]
    pub last_import_report_path: Option<String>,
}

impl Project {
    pub const CURRENT_SCHEMA_VERSION: u32 = 1;
    pub const DEFAULT_DIAGNOSTICS_PATH: &'static str = "diagnostics/last_import_report.json";

    pub fn new(name: impl Into<String>, crs: CrsInfo) -> Self {
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            name: name.into(),
            crs,
            project_origin: None,
            layers: Vec::new(),
            sr_configs: Vec::new(),
            overdig_configs: Vec::new(),
            section_configs: Vec::new(),
            last_import_report_path: None,
        }
    }
}
