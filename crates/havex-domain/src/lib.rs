//! Domain models, project metadata, module-boundary traits, reports, and audit recipes for Havex.

pub mod benchmark;
pub mod gps_calibration;
pub mod layer;
pub mod multi_seam;
pub mod plan_review;
pub mod project;
pub mod recipe;
pub mod reports;
pub mod settings;
pub mod traits;

pub use benchmark::{
    evaluate_metric, evaluate_optional_metric, BenchmarkCaseInputs, BenchmarkCaseKind,
    BenchmarkCaseReport, BenchmarkCaseSpec, BenchmarkSuiteManifest, BenchmarkSuiteReport,
    BoundaryInputSpec, CaseStatus, ExpectedBenchmarkMetrics, ExpectedOptionalMetric,
    MetricComparison, NaSentinel, SurfaceInputSpec, REL_TOL_ZERO_EPS,
};
pub use gps_calibration::{
    GeoRefCalibration, GpsPresetEntry, GpsPresetStore, GPS_PRESET_STORE_SCHEMA_VERSION,
};
pub use layer::{BoundaryLayer, LayerKind, LayerMeta, SurfaceLayer};
pub use multi_seam::{MultiSeamConfig, OverdigConfig, SeamSpec};
pub use plan_review::{
    CustomOverlaySpec, DzClassMetrics, FillInDesignMetrics, FillOutOfDesignMetrics, HotspotRecord,
    InDesignMetrics, OutOfDesignMetrics, OverlayDashStyle, PlanReviewBlockReport, PlanReviewConfig,
    PlanReviewSummaryReport, PlanReviewZoneMetrics,
};
pub use project::{
    AssetOrigin, CrsInfo, ExternalLinkMeta, ExternalLinkStatus, Project, ProjectMode,
};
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
pub use settings::{
    AreaUnit, AxisLabelConvention, CsvDelimiter, DefaultContourDxfMode, DefaultSectionDxfMode,
    ExportConventions, LengthUnit, MassUnit, MiningDefaults, ProjectInfoSettings, ProjectSettings,
    SlopeFormat, UnitSettings, VolumeUnit, COMMON_UTM_PRESETS, CUBIC_METERS_PER_CUBIC_YARD,
    METERS_PER_FOOT, METRIC_TONS_PER_SHORT_TON, SQ_METERS_PER_ACRE, SQ_METERS_PER_HECTARE,
    SQ_METERS_PER_SQ_FOOT,
};
pub use traits::{ElevationField, SlicePoint, Sliceable, SpatialLayer};
