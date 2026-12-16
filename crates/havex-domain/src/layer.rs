use crate::recipe::SanitizeRecipe;
use serde::{Deserialize, Serialize};

/// Geometry kind of a project layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    PointCloud,
    StringSet,
    BoundaryPolygon,
    RawMesh,
    SurfaceTin,
}

/// Layer metadata stored in `project.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerMeta {
    pub id: String,
    pub name: String,
    pub kind: LayerKind,
    pub visible: bool,
    pub recipe: Option<SanitizeRecipe>,
}
