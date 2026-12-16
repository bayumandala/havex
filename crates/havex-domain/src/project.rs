use crate::layer::LayerMeta;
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

/// Top-level Havex project manifest model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub name: String,
    pub crs: CrsInfo,
    pub layers: Vec<LayerMeta>,
}

impl Project {
    pub const CURRENT_SCHEMA_VERSION: u32 = 1;

    pub fn new(name: impl Into<String>, crs: CrsInfo) -> Self {
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            name: name.into(),
            crs,
            layers: Vec::new(),
        }
    }
}
