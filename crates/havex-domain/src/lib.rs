//! Domain models, project metadata, module-boundary traits, reports, and audit recipes for Havex.

pub mod layer;
pub mod multi_seam;
pub mod project;
pub mod recipe;
pub mod reports;
pub mod traits;

pub use layer::{BoundaryLayer, LayerKind, LayerMeta, SurfaceLayer};
pub use multi_seam::{MultiSeamConfig, OverdigConfig, SeamSpec};
pub use project::{CrsInfo, Project};
pub use recipe::{
    BoundarySelection, EdgeLengthMode, MultiSeamSrRecipe, OverdigRecipe, SanitizeConfig,
    SanitizeRecipe, TinBuildConfig, TinBuildRecipe, VolumeConfig, VolumeRecipe, ZAggregationRule,
};
pub use reports::{
    format_sr, EngineeringWarning, GridSanitySummary, MultiSeamSrBlockReport, MultiSeamSrReport,
    OverdigReport, OverdigRowReport, SeamReport, Severity, VolumeReport, VolumeRowReport,
};
pub use traits::{ElevationField, SlicePoint, Sliceable, SpatialLayer};
