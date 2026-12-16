//! Domain models, project metadata, module-boundary traits, reports, and audit recipes for Havex.

pub mod layer;
pub mod project;
pub mod recipe;
pub mod reports;
pub mod traits;

pub use layer::{BoundaryLayer, LayerKind, LayerMeta, SurfaceLayer};
pub use project::{CrsInfo, Project};
pub use recipe::{
    BoundarySelection, EdgeLengthMode, SanitizeConfig, SanitizeRecipe, TinBuildConfig,
    TinBuildRecipe, VolumeConfig, VolumeRecipe, ZAggregationRule,
};
pub use reports::{GridSanitySummary, VolumeReport, VolumeRowReport};
pub use traits::{ElevationField, SlicePoint, Sliceable, SpatialLayer};
