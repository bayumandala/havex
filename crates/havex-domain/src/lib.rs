//! Domain models, project metadata, module-boundary traits, reports, and audit recipes for Havex.

pub mod benchmark;
pub mod form_spec;
pub mod gps_calibration;
pub mod layer;
pub mod multi_seam;
pub mod plan_review;
pub mod project;
pub mod recipe;
pub mod reports;
pub mod settings;

pub use benchmark::{
    evaluate_metric, evaluate_optional_metric, BenchmarkCaseInputs, BenchmarkCaseKind,
    BenchmarkCaseReport, BenchmarkCaseSpec, BenchmarkSuiteManifest, BenchmarkSuiteReport,
    BoundaryInputSpec, CaseStatus, ExpectedBenchmarkMetrics, ExpectedOptionalMetric,
    MetricComparison, NaSentinel, SurfaceInputSpec, REL_TOL_ZERO_EPS,
};
pub use form_spec::{
    check_elevation_slices_warnings, format_bench_label, populate_elevation_slices, BenchDirection,
    BenchNameReference, ContourDataSourceKind, ContourDomainEntrySpec, ContourLineStyleSpec,
    ContourSpec, CutFillSpec, ElevationSliceWarning, FilterCriterionOp, FormSpecEnvelope,
    FormSpecError, FormSpecPayload, MultiSeamSrSpec, OverdigSpec, PopulateBenchPreset,
    SeamSpecEntry, SelectionFilterSpec, SelectionSetEntry, SelectionSetSpec, SpecBoundaryMode,
    FORM_SPEC_SCHEMA_VERSION, SPEC_FORM_CONTOUR, SPEC_FORM_MULTI_SEAM_SR, SPEC_FORM_OVERDIG,
    SPEC_FORM_SELECTION_FILTER, SPEC_FORM_SELECTION_SET, SPEC_FORM_VOLUME_CUT_FILL,
    SPEC_SUBCATEGORY_CALCULATE, SPEC_SUBCATEGORY_GRAPHICS, SPEC_SUBCATEGORY_SELECTION,
};
pub use gps_calibration::{
    GeoRefCalibration, GpsPresetEntry, GpsPresetStore, GPS_PRESET_STORE_SCHEMA_VERSION,
};
pub use layer::{BoundaryLayer, LayerKind, LayerMeta};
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
    BoundarySelection, ContourConfig, ContourRecipe, EdgeLengthMode, LayerAuditRecipe,
    MultiSeamSrRecipe, OverdigRecipe, SanitizeConfig, SanitizeRecipe, SectionLineConfig,
    TinBuildConfig, TinBuildRecipe, VolumeConfig, VolumeRecipe, ZAggregationRule,
};
pub use reports::{
    format_sr, ContourSummary, EngineeringWarning, GridSanitySummary, MultiSeamSrBlockReport,
    MultiSeamSrReport, OverdigReport, OverdigRowReport, SeamReport, Severity, VolumeReport,
    VolumeRowReport,
};
pub use settings::{
    AnnotationPlacement, AreaUnit, AxisLabelConvention, CadDesignAttributes, CadFillPattern,
    CadMarkerStyle, CameraBookmark, CsvDelimiter, DefaultContourDxfMode, DefaultSectionDxfMode,
    ElementAnnotation, ExportConventions, LengthUnit, MassUnit, MiningDefaults,
    ProjectInfoSettings, ProjectSettings, SlopeFormat, UnitSettings, ViewBookmarkFile,
    ViewportBackground, ViewportProjection, VolumeUnit, COMMON_UTM_PRESETS,
    CUBIC_METERS_PER_CUBIC_YARD, HVXVIEW_SCHEMA_VERSION, MAX_CUSTOM_COLORS, METERS_PER_FOOT,
    METRIC_TONS_PER_SHORT_TON, SQ_METERS_PER_ACRE, SQ_METERS_PER_HECTARE, SQ_METERS_PER_SQ_FOOT,
};
