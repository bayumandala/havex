//! Module-boundary orchestration traits (PRD Sections 4 & 10).
//!
//! IMPORTANT: These traits are strictly for module boundaries, cross-section registration,
//! and Phase 2 extensibility (`havex-geol`). They MUST NEVER be used via `dyn Trait`
//! inside `havex-geom` hot loops (CDT, clipping, volume integration).

use crate::layer::LayerKind;
use havex_geom::{Aabb2, Aabb3, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Single sampled point along a 2D cross-section cut line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SlicePoint {
    /// Cumulative horizontal distance from the start of the cut line (meters).
    pub chainage: f64,
    /// Sampled 3D UTM world coordinate `(Easting, Northing, RL)`.
    pub position: Vec3,
}

/// Module-boundary trait for any spatial layer managed by a Havex project.
pub trait SpatialLayer {
    fn layer_id(&self) -> &str;
    fn layer_name(&self) -> &str;
    fn layer_kind(&self) -> LayerKind;
    fn aabb_3d(&self) -> Aabb3;
}

/// Module-boundary trait for 2.5D elevation surfaces (TIN surfaces, Phase 2 stratmodel grids).
pub trait ElevationField {
    /// Query elevation `Z` at 2D UTM coordinate `xy`, returning `None` outside valid footprint.
    fn elevation_at(&self, xy: Vec2) -> Option<f64>;

    /// 2D horizontal bounding box of the elevation field.
    fn domain_aabb_2d(&self) -> Aabb2;
}

/// Module-boundary trait for layers that can be sliced by a 2D cross-section segment.
pub trait Sliceable {
    /// Intersect this layer along the 2D XY segment `(start, end)` and return ordered samples.
    fn slice_segment(&self, start: Vec2, end: Vec2) -> Vec<SlicePoint>;
}
