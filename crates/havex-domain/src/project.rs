use crate::layer::LayerMeta;
use crate::multi_seam::{MultiSeamConfig, OverdigConfig};
use crate::recipe::SectionLineConfig;
use crate::settings::ProjectSettings;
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

/// Storage mode of a Havex project workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectMode {
    #[default]
    Native,
    MinescapeSidecar,
}

/// Ownership and path provenance of a project asset (`.dgn`, `.dxf`, `.dat`, etc.).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssetOrigin {
    /// Asset managed inside the project folder, always stored as a relative path from project root.
    Internal { rel_path: String },
    /// Linked external asset located outside the project folder.
    External {
        abs_path: String,
        #[serde(default)]
        rel_path_hint: Option<String>,
        /// Defaults to `false` (Read-Only) to protect external files from accidental overwrites.
        #[serde(default)]
        writable_unlocked: bool,
    },
}

/// Resolution status of a linked project asset on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalLinkStatus {
    Available,
    Missing,
}

/// Metadata entry for an external file linked into a Havex project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalLinkMeta {
    pub id: String,
    pub display_name: String,
    pub origin: AssetOrigin,
    #[serde(default)]
    pub last_known_sha256: Option<String>,
}

/// Top-level Havex project manifest model persisted as `.havex/project.json` (v2) or legacy `project.json` (v1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub name: String,
    pub crs: CrsInfo,
    /// Project storage mode (native Havex folder vs non-destructive MineScape sidecar).
    #[serde(default)]
    pub mode: ProjectMode,
    /// Optional project-level RTC origin `[E, N, Z]` in `f64` UTM coordinates.
    #[serde(default)]
    pub project_origin: Option<[f64; 3]>,
    #[serde(default)]
    pub layers: Vec<LayerMeta>,
    /// External files linked into the project workspace.
    #[serde(default)]
    pub external_links: Vec<ExternalLinkMeta>,
    /// Optional description parsed from `.mnsproject` (`MNS_DESCRIPTION`).
    #[serde(default)]
    pub minescape_description: Option<String>,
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
    /// Project-level settings (info, units & display format, mining defaults, export conventions).
    #[serde(default)]
    pub settings: ProjectSettings,
}

impl Project {
    pub const CURRENT_SCHEMA_VERSION: u32 = 2;
    pub const MIN_SUPPORTED_SCHEMA_VERSION: u32 = 1;
    pub const DEFAULT_DIAGNOSTICS_PATH: &'static str = "diagnostics/last_import_report.json";

    pub fn new(name: impl Into<String>, crs: CrsInfo) -> Self {
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            name: name.into(),
            crs,
            mode: ProjectMode::Native,
            project_origin: None,
            layers: Vec::new(),
            external_links: Vec::new(),
            minescape_description: None,
            sr_configs: Vec::new(),
            overdig_configs: Vec::new(),
            section_configs: Vec::new(),
            last_import_report_path: None,
            settings: ProjectSettings::default(),
        }
    }
}
