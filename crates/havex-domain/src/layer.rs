use crate::project::AssetOrigin;
use crate::recipe::{LayerAuditRecipe, TinBuildRecipe};
use havex_geom::Aabb3;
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
    /// Relative path inside the `.havex/` project folder (e.g. `layers/01_topo.hvxbin`).
    #[serde(default)]
    pub data_path: String,
    /// Optional cached 3D bounding box for quick project inspection without loading `.hvxbin`.
    #[serde(default)]
    pub aabb: Option<Aabb3>,
    /// Full transformation & audit recipe for derived layers (PRD 7.3).
    #[serde(default)]
    pub recipe: Option<LayerAuditRecipe>,
    /// Optional source file or virtual group name for Layer Tree grouping.
    #[serde(default)]
    pub group_name: Option<String>,
    /// Optional asset provenance distinguishing internal project assets from `[External]` links.
    #[serde(default)]
    pub source_origin: Option<AssetOrigin>,
}

impl LayerMeta {
    /// Construct a new `LayerMeta` with the default relative binary path `layers/<id>.hvxbin`.
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: LayerKind) -> Self {
        let id = id.into();
        let data_path = format!("layers/{id}.hvxbin");
        Self {
            id,
            name: name.into(),
            kind,
            visible: true,
            data_path,
            aabb: None,
            recipe: None,
            group_name: None,
            source_origin: None,
        }
    }

    /// Returns `true` if this layer originates from an external file outside the project folder.
    pub fn is_external(&self) -> bool {
        matches!(self.source_origin, Some(AssetOrigin::External { .. }))
    }

    /// Returns `true` if this layer may be edited/saved in place.
    /// Internal and unmanaged layers are writable; external layers are read-only until unlocked.
    pub fn is_writable(&self) -> bool {
        match &self.source_origin {
            Some(AssetOrigin::External {
                writable_unlocked, ..
            }) => *writable_unlocked,
            Some(AssetOrigin::Internal { .. }) | None => true,
        }
    }
}

/// Domain metadata for a triangulated 2.5D TIN surface layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceLayer {
    pub layer_meta: LayerMeta,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub area_2d: f64,
    pub aabb: Aabb3,
    pub tin_recipe: Option<TinBuildRecipe>,
}

/// Domain metadata for a closed 2D clipping/evaluation boundary polygon layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoundaryLayer {
    pub layer_meta: LayerMeta,
    pub feature_count: usize,
    pub hole_count: usize,
    pub area_2d: f64,
}
