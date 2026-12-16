//! Domain models, project metadata, module-boundary traits, reports, and audit recipes for Havex.

pub mod benchmark;
pub mod layer;
pub mod multi_seam;
pub mod project;
pub mod recipe;
pub mod reports;
pub mod traits;

pub use benchmark::{
    evaluate_metric, evaluate_optional_metric, BenchmarkCaseInputs, BenchmarkCaseKind,
    BenchmarkCaseReport, BenchmarkCaseSpec, BenchmarkSuiteManifest, BenchmarkSuiteReport,
    BoundaryInputSpec, CaseStatus, ExpectedBenchmarkMetrics, ExpectedOptionalMetric,
    MetricComparison, NaSentinel, SurfaceInputSpec, REL_TOL_ZERO_EPS,
};
pub use layer::{BoundaryLayer, LayerKind, LayerMeta, SurfaceLayer};
pub use multi_seam::{MultiSeamConfig, OverdigConfig, SeamSpec};
pub use project::{CrsInfo, Project};
pub use recipe::{
    BenchmarkRecipe, BoundarySelection, ContourConfig, ContourRecipe, EdgeLengthMode,
    LayerAuditRecipe, MultiSeamSrRecipe, OverdigRecipe, SanitizeConfig, SanitizeRecipe,
    SectionLineConfig, TinBuildConfig, TinBuildRecipe, VolumeConfig, VolumeRecipe,
    ZAggregationRule,
};
pub use reports::{
    format_sr, ContourSummary, EngineeringWarning, GridSanitySummary, MultiSeamSrBlockReport,
    MultiSeamSrReport, OverdigReport, OverdigRowReport, SeamReport, Severity, VolumeReport,
    VolumeRowReport,
};
pub use traits::{ElevationField, SlicePoint, Sliceable, SpatialLayer};
