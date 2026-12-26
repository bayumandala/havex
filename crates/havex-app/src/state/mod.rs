mod analyse;
pub mod contour_gen;
mod draw;
mod edit;
mod edit_points;
mod edit_polygons;
mod edit_segments;
mod edit_session;
mod edit_tools;
mod edit_utilities;
mod element_inspect;
mod feedback;
mod project_io;
mod selection;
mod storage_ops;
mod viewport;

pub use analyse::{
    format_analyse_rows_tsv, AnalyseHoverPreview, AnalyseMeasurementKind,
    AnalysePointSurfaceElevations, AnalyseState, AnalyseSurfaceElevationEntry, AnalyseTableRow,
    PickedAnalysePoint, SnapQueryMode, SnapSourceKind, ANALYSE_SYNC_TRIANGLE_THRESHOLD,
    DEFAULT_GRADE_THRESHOLD_PERCENT, DEFAULT_SNAP_RADIUS_PX, MAX_GRADE_THRESHOLD_PERCENT,
    MAX_SNAP_RADIUS_PX, MIN_SNAP_RADIUS_PX,
};
pub use draw::{
    DrawParams, DrawState, DrawTool, HomeEditDialogKind, STANDARD_CAD_COLORS, STANDARD_LINESTYLES,
    STANDARD_LINEWEIGHTS_MM,
};
pub use edit::{
    allocate_next_entity_id, verify_raw_import_invariants, EditChangeSet, EditCommandStack,
    EditEntityKind, EditStackError, EntityChange, EntitySnapshot, DEFAULT_MAX_EDIT_BYTES,
    DEFAULT_MAX_EDIT_STEPS,
};
pub use edit_points::{
    DraftingConstraintField, DraftingConstraintsState, PointsFilterPreview, PointsInsertTarget,
    PointsMoveTarget, PointsReorderState, PointsToolState, VertexPathPickerState,
    DEFAULT_COINCIDENCE_TOLERANCE_M, DEFAULT_FILTER_TOLERANCE_M,
};
pub use edit_polygons::PolygonsToolState;
pub use edit_segments::{
    resolve_segment_path_vertex_indices, SegmentIntersectPhase, SegmentIntersectPick,
    SegmentIntersectPreviewState, SegmentRotatePhase, SegmentTarget, SegmentsToolState,
};
pub(crate) use edit_session::project_world_to_screen;
pub use edit_session::{
    EditConflictModal, EditDirtyConfirmModal, EditPointsDeleteEntityConfirm, EditPointsDragState,
    EditPointsState, EditPointsSubMode, EditPropertiesDraft, EditPropertiesPatch, EditSessionState,
    EditTool, PendingDirtyAction,
};
pub use edit_tools::{
    ConnectInputMode, DrapeTargetMode, EditSurfaceDispatch, EditToolLivePreview, EditToolParams,
    EditToolPhase, EditToolWorkflowState, ElementOutputMode, RotateInputMode, ScaleInputMode,
    SourceEntityRef, SubdivideInputMode, EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD,
};
pub use edit_utilities::{
    EmbayedAutoPreview, EmbayedRepairMode, SetBoundaryApplyMode, SmoothOutputMode, SpikesPreview,
    UtilitiesToolState,
};
pub use element_inspect::{
    ElementDetailsTab, ElementInspectState, ElementStatsTab, HoverElementInfo, InspectedElement,
    InspectedElementKind, SelectionDotKind, ViewportElementRef, DEFAULT_DUPLICATE_TOL_M,
    ELEMENT_INSPECT_OVERLAY_ID, MAX_SELECTION_VERTEX_DOTS, VIEWPORT_SELECTION_OVERLAY_ID,
};
pub use feedback::{FeedbackConsoleState, FeedbackEntry, FeedbackLevel, FEEDBACK_MAX_ENTRIES};
pub use selection::{
    element_kind_from_spec_str, element_kind_to_spec_str, element_matches_filter_spec,
    is_reserved_metadata_key, marker_style_from_spec_str, marker_style_to_spec_str,
    ElementDetailsMetadataDraft, FindElementsDialogState, LassoPointMode, LassoSettings,
    ManageMetadataAction, ManageMetadataDialogState, ResolvedCadElementAttrs,
    SelectSimilarCriteria, SelectionPromotion, SelectionSpecKind, SelectionSpecLoadDialogState,
    SelectionSpecSaveDialogState, SelectionState, SetMetadataDialogKind, SetMetadataDialogState,
    VisualOverrideDialogState, HIDDEN_GHOST_COLOR, HIDDEN_GHOST_OVERLAY_ID, HIDDEN_GHOST_POINTS_ID,
    METADATA_KEY_GROUP, METADATA_KEY_NAME,
};
pub use viewport::{CadViewportId, CadViewportState, DEFAULT_CAD_VIEWPORT_ID};

use crate::worker::{
    aggregate_cut_fill_rows, aggregate_multi_seam_rows, aggregate_overdig_rows,
    apply_trim_and_crop_to_tin, bake_surface_payload, build_base_tin_from_source,
    compute_cut_fill_overlap_summary, detect_boundary_overlaps, load_raw_file,
    split_raw_data_by_layer, ActiveJobStatus, BakeSurfaceError, BakeSurfaceOptions,
    BuildSurfaceSourcePayload, CadLayerPayload, CutFillRowResult, ExportJobKind, ExternalTargetRef,
    JobOutcome, JobRequest, JobResult, MultiSeamRowResult, NamedBoundaryInput, OverdigRowResult,
    OwnedSeamSectionInput, OwnedSeamSrInput, OwnedSurfaceSectionInput, WorkerManager,
};
use havex_domain::{
    AssetOrigin, BoundarySelection, CameraBookmark, CrsInfo, CustomOverlaySpec, CutFillSpec,
    ExternalLinkMeta, ExternalLinkStatus, FormSpecEnvelope, FormSpecPayload, GeoRefCalibration,
    GpsPresetStore, LayerAuditRecipe, LayerKind, LayerMeta, MultiSeamConfig,
    MultiSeamSrBlockReport, MultiSeamSrRecipe, MultiSeamSrReport, MultiSeamSrSpec, OverdigConfig,
    OverdigRecipe, OverdigReport, OverdigRowReport, OverdigSpec, OverlayDashStyle,
    PlanReviewSummaryReport, PlanReviewZoneMetrics, PopulateBenchPreset, Project, ProjectMode,
    ProjectSettings, SanitizeConfig, SanitizeRecipe, SeamSpec, SeamSpecEntry, SectionLineConfig,
    SpecBoundaryMode, ViewportBackground, ViewportProjection, VolumeConfig, VolumeRecipe,
    VolumeReport, VolumeRowReport, FORM_SPEC_SCHEMA_VERSION, SPEC_FORM_MULTI_SEAM_SR,
    SPEC_FORM_OVERDIG, SPEC_FORM_VOLUME_CUT_FILL, SPEC_SUBCATEGORY_CALCULATE,
};
use havex_geom::{
    build_cdt, compute_multi_seam_sr, compute_overdig_underdig, compute_tin_volume,
    extract_contours, fit_translation_from_benchmarks, pick_boundary_nearest_2d, pick_vertical,
    raycast_nearest_multi, slice_multi_seam_section, slice_surface_with_bvh,
    validate_elevation_slices, Aabb3, BatchSectionConfig, BatchSectionItem, BenchmarkPoint,
    BoundaryFeature, BoundaryPolygon, ContourOptions, ElevationSlice, FlatBvh, GeomError,
    MultiSeamGeomResult, MultiSeamSectionResult, OverdigGeomResult, PlanReviewGeomResult,
    PlanReviewMode, SeamInput, SeamSectionSpec, SectionPolyline, SurfaceSectionProfile,
    TextAnnotation, TinMesh, TinVolumeOverlapSummary, TinVolumeResult, Vec2, Vec3,
};
use havex_io::{
    compute_file_fingerprint, compute_file_sha256, default_gps_presets_path,
    delete_layer_from_hvxgrp, delete_surface_from_hvxsfc, detect_project_folder, empty_trash,
    ensure_export_dir, extract_boundary_features_with_mode, index_dgn_file, inspect_dgn_file,
    inspect_dxf_layers, inspect_hvxgrp_file, inspect_hvxsfc_file, lineweight_mm_to_px,
    list_project_workspace_entries, list_trash, load_gps_presets, load_view_bookmarks_hvxview,
    partition_raw_import_for_hvxgrp, purge_trash_entry, read_dgn_file, read_dgn_layer_from_index,
    read_hvxgrp_layer_by_name, read_hvxsfc_surface_by_name, rename_surface_in_hvxsfc,
    resolve_asset_path, resolve_project_dir_from_path, restore_from_trash, sanitize_raw_data,
    save_form_spec_to_path, save_form_spec_to_project, save_gps_presets, save_project,
    save_view_bookmarks_hvxview, trash_container_file, trash_layer, upsert_layers_into_hvxgrp,
    upsert_surfaces_into_hvxsfc, write_multi_seam_sr_csv_with_options,
    write_overdig_report_csv_with_options, write_volume_report_csv_with_options, AdoptTargetFolder,
    BoundaryHoleMode, ContourDxfMode, DgnFileIndex, DgnFileSummary, DgnLayerIndex, DgnLayerSummary,
    DgnReadOptions, DgnRecordSlice, DiagnosticReport, DxfLayerSummary, DxfReadOptions,
    ExportCategory, FileFingerprint, HvxGeometry, HvxGrpIndex, HvxGrpLayerEntry, HvxGrpLayerInput,
    HvxSfcIndex, HvxSfcSurfaceEntry, HvxSfcSurfaceInput, IoError, LayerConflictPolicy,
    LineTypePattern, ProjectBundle, ProjectFsEntry, ProjectOpenKind, RawImportData, RestoreOutcome,
    SafeWriteOptions, SectionDxfMode, SectionDxfOptions, Severity as DiagSeverity,
    SurfaceConflictPolicy, TrashItemKind, TrashListResult, DEFAULT_MAX_BACKUPS, HAVEX_INTERNAL_DIR,
    HAVEX_LAUNCHER_EXT, PROJECT_BACKUPS_DIR, PROJECT_GROUP_DIR, PROJECT_SURFACE_DIR,
};
use havex_render::{
    build_boundary_lines, build_breakline_lines, build_contour_lines, build_spatial_chunks,
    build_wireframe_lines, compute_project_origin, Camera64, ChunkBuildOptions, ColorMode,
    FrameRenderStats, LineGeometry, LineKind, LineLayerManager, LineStyle, MeshLayerManager,
    PointGeometry, PointLayerManager, ProjectionMode, RenderError, ShadingMode, SpatialChunk,
    ViewOrientation, DEFAULT_LINE_WIDTH_PX, MIN_CAMERA_DISTANCE,
};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// Internal layer ID used in `LineLayerManager` for the 3D measurement overlay segment.
pub const MEASURE_OVERLAY_ID: &str = "__havex_measure_3d__";

/// Internal layer ID used in `LineLayerManager` for the 3D cross-section cut line overlay.
pub const SECTION_LINE_OVERLAY_ID: &str = "__havex_section_line__";

/// Internal layer ID used in `LineLayerManager` for the focused diagnostic issue 3D crosshair.
pub const ISSUE_MARKER_OVERLAY_ID: &str = "__havex_issue_marker__";

/// Internal layer ID used in `MeshLayerManager` and `LineLayerManager` for the Build TIN live 3D preview.
pub const BUILD_TIN_PREVIEW_LAYER_ID: &str = "__havex_build_tin_preview__";

/// When importing more than this many `.dgn` layers at once, keep them Cold (`visible = false`,
/// `raw_data = None`) until toggled visible to minimize RAM usage.
pub const DGN_AUTO_COLD_LAYER_THRESHOLD: usize = 5;

/// Placeholder layer name shown inside a missing external CAD group until the user relinks it.
pub const MISSING_EXTERNAL_GROUP_PLACEHOLDER: &str = "(File Missing — Right-click to Relink)";

/// Default RAM budget (48 MB) for keeping recently hidden Cold-backed CAD layers Warm for fast
/// re-toggle before evicting the oldest unpinned layers back to Cold.
pub const DEFAULT_CAD_WARM_CACHE_BUDGET_BYTES: usize = 48 * 1024 * 1024;

/// When opening a `.hvxsfc` surface group containing more than this many surfaces, keep them
/// Cold (`visible = false`, `tin = None`) until displayed or needed for computation.
pub const HVXSFC_AUTO_COLD_SURFACE_THRESHOLD: usize = 3;

/// Default RAM budget (256 MiB) for keeping recently hidden `.hvxsfc`-backed surfaces Warm for
/// fast re-toggle before evicting the oldest hidden surfaces back to Cold.
pub const DEFAULT_SURFACE_WARM_CACHE_BUDGET_BYTES: usize = 256 * 1024 * 1024;

const LAYER_PALETTE: [[f32; 4]; 8] = [
    [0.42, 0.68, 0.52, 1.0],
    [0.78, 0.56, 0.34, 1.0],
    [0.38, 0.58, 0.82, 1.0],
    [0.72, 0.44, 0.68, 1.0],
    [0.76, 0.72, 0.36, 1.0],
    [0.36, 0.72, 0.74, 1.0],
    [0.80, 0.44, 0.42, 1.0],
    [0.58, 0.64, 0.70, 1.0],
];

/// Structured error type for `havex-app` (zero `.unwrap()`/`.expect()` in production).
#[derive(Debug, Error)]
pub enum AppError {
    #[error("I/O error: {0}")]
    Io(#[from] IoError),
    #[error("geometry error: {0}")]
    Geom(#[from] GeomError),
    #[error("render error: {0}")]
    Render(#[from] RenderError),
    #[error("no triangulatable geometry found in '{0}'")]
    NoGeometryInFile(String),
    #[error("no closed boundary polygons found in '{0}'")]
    NoBoundariesInFile(String),
    #[error("layer not found: '{0}'")]
    LayerNotFound(String),
    #[error("invalid parameter: {0}")]
    InvalidParameter(String),
}

/// Modifier mode for marquee box selection during polygon picking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickBoxMode {
    /// Shift + drag: add all crossed/touched polygons in drag sweep order.
    Add,
    /// Ctrl + drag: remove all crossed/touched polygons.
    Remove,
}

/// Active viewport-local marquee drag state during polygon picking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickBoxDrag {
    pub start: [f32; 2],
    pub mode: PickBoxMode,
}

/// Active viewport interaction mode.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum InteractionMode {
    #[default]
    Navigate,
    Measure3D,
    MeasurePolyline,
    InspectElementDetails,
    InspectElementStatistics,
    PickVolumeBoundary {
        tab: VolumeCalcTab,
        selected: Vec<(String, u32)>,
    },
    DrawVolumeBoundaryBox {
        tab: VolumeCalcTab,
    },
    PickSurfaceCropBoundary {
        selected: Vec<(String, u32)>,
    },
    PickContourDomain {
        inclusive: bool,
    },
    DrawSectionLine,
    DrawSectionPolyline,
    ZoomWindow,
    EditPoints,
    EditTool,
    Draw,
    LassoSelect,
    PolygonFence,
    PolygonElementFence,
    PickVisible,
    PickHideLayer,
    PickRemoveLayer,
    PickFilterElement,
}

/// Color palette for coal seams in the 2D cross-section painter.
const SEAM_PALETTE: [[f32; 4]; 6] = [
    [0.16, 0.18, 0.22, 0.85],
    [0.24, 0.20, 0.16, 0.85],
    [0.18, 0.26, 0.22, 0.85],
    [0.26, 0.18, 0.26, 0.85],
    [0.22, 0.24, 0.14, 0.85],
    [0.14, 0.22, 0.28, 0.85],
];

/// Layer selection for a single coal seam (Roof/Floor pair) in Cross-Section 2D.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionSeamSelection {
    pub name: String,
    pub roof_layer_id: Option<String>,
    pub floor_layer_id: Option<String>,
    pub color: [f32; 4],
}

/// 2D camera/transform state for the custom `egui::Painter` Cross-Section panel.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionView2D {
    /// Center chainage (horizontal meters) shown at the middle of the plot.
    pub center_chainage: f64,
    /// Center elevation `Z` (meters) shown at the middle of the plot.
    pub center_z: f64,
    /// Horizontal scale in logical pixels per meter (`> 0.0`).
    pub px_per_meter_x: f64,
    /// Explicit vertical exaggeration factor (`1.0`, `2.0`, `5.0`, or custom `> 0.0`).
    pub vertical_exaggeration: f64,
    /// When `true`, forces effective vertical exaggeration to exact `1:1` (`1.0`).
    pub lock_1_to_1: bool,
    /// Custom vertical exaggeration text buffer for the UI input box.
    pub custom_ve_text: String,
    pub show_grid: bool,
    pub show_cut_fill_hatch: bool,
    pub show_seam_annotations: bool,
}

impl Default for SectionView2D {
    fn default() -> Self {
        Self {
            center_chainage: 50.0,
            center_z: 50.0,
            px_per_meter_x: 4.0,
            vertical_exaggeration: 1.0,
            lock_1_to_1: true,
            custom_ve_text: "1.0".to_string(),
            show_grid: true,
            show_cut_fill_hatch: true,
            show_seam_annotations: true,
        }
    }
}

impl SectionView2D {
    /// Effective vertical exaggeration (`1.0` when `lock_1_to_1` is active, else `vertical_exaggeration`).
    #[inline]
    pub fn effective_ve(&self) -> f64 {
        if self.lock_1_to_1 {
            1.0
        } else if self.vertical_exaggeration.is_finite() && self.vertical_exaggeration > 0.0 {
            self.vertical_exaggeration
        } else {
            1.0
        }
    }

    /// Vertical pixels per meter (`px_per_meter_x * effective_ve()`).
    #[inline]
    pub fn px_per_meter_z(&self) -> f64 {
        self.px_per_meter_x * self.effective_ve()
    }

    /// Set vertical exaggeration preset or custom value (automatically unlocks `1:1` when `ve != 1.0`).
    pub fn set_vertical_exaggeration(&mut self, ve: f64) -> Result<(), AppError> {
        if !ve.is_finite() || ve <= 0.0 || ve > 100.0 {
            return Err(AppError::InvalidParameter(format!(
                "vertical exaggeration must be finite and in (0, 100], got {ve}"
            )));
        }
        self.vertical_exaggeration = ve;
        self.lock_1_to_1 = (ve - 1.0).abs() <= 1e-9;
        self.custom_ve_text = format!("{ve:.2}");
        Ok(())
    }

    /// Fit the 2D view cleanly around a sliced section result within `(plot_w, plot_h)` pixels.
    pub fn fit_to_result(
        &mut self,
        result: &MultiSeamSectionResult,
        extra_profiles: &[(String, [f32; 4], SurfaceSectionProfile)],
        plot_w: f64,
        plot_h: f64,
    ) {
        let max_c = result.line.total_length().max(1.0);
        let mut z_min = f64::INFINITY;
        let mut z_max = f64::NEG_INFINITY;

        let mut consider = |p: &SurfaceSectionProfile| {
            if let Some(lo) = p.z_min {
                z_min = z_min.min(lo);
            }
            if let Some(hi) = p.z_max {
                z_max = z_max.max(hi);
            }
        };

        if let Some(ref p) = result.topo {
            consider(p);
        }
        if let Some(ref p) = result.pit_base {
            consider(p);
        }
        for p in &result.seam_roofs {
            consider(p);
        }
        for p in &result.seam_floors {
            consider(p);
        }
        for (_, _, p) in extra_profiles {
            consider(p);
        }

        if !z_min.is_finite() || !z_max.is_finite() {
            z_min = 0.0;
            z_max = 100.0;
        }
        let z_span = (z_max - z_min).max(1.0);

        self.center_chainage = 0.5 * max_c;
        self.center_z = 0.5 * (z_min + z_max);

        let usable_w = (plot_w * 0.86).max(64.0);
        let usable_h = (plot_h * 0.80).max(64.0);
        let ve = self.effective_ve();
        let scale_x = usable_w / max_c;
        let scale_x_from_z = usable_h / (z_span * ve);
        self.px_per_meter_x = scale_x.min(scale_x_from_z).clamp(1e-4, 1e5);
    }
}

/// Complete sliced cross-section payload displayed by the 2D custom painter panel.
#[derive(Debug, Clone)]
pub struct SectionDisplayData {
    pub result: MultiSeamSectionResult,
    pub extra_profiles: Vec<(String, [f32; 4], SurfaceSectionProfile)>,
    pub elapsed_ms: f64,
}

/// Cross-Section 2D panel state (cut-line drafting, surface/seam mapping, view transform, result).
#[derive(Debug, Clone, Default)]
pub struct SectionUiState {
    /// Draft 3D vertices clicked in Viewport 3D while drawing a line or polyline.
    pub draft_points: Vec<Vec3>,
    /// Active validated 2D cut line.
    pub active_line: Option<SectionPolyline>,
    /// Optional Topo surface layer ID (used for cut/fill hatching & seam clamping).
    pub topo_layer_id: Option<String>,
    /// Optional Pit Base surface layer ID (used for cut/fill hatching & seam clamping).
    pub pit_base_layer_id: Option<String>,
    /// Ordered top-to-bottom coal seam Roof/Floor pairs to evaluate on the section.
    pub seams: Vec<SectionSeamSelection>,
    /// Latest sliced cross-section result.
    pub display: Option<SectionDisplayData>,
    /// Interactive 2D pan/zoom/exaggeration view state.
    pub view: SectionView2D,
    /// When `true`, the 2D panel will auto-fit on its next draw pass.
    pub needs_fit_view: bool,
    /// Last hovered chainage in the 2D cross-section panel.
    pub crosshair_chainage: Option<f64>,
}

/// Active sub-tab in the Volume & SR calculation panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VolumeCalcTab {
    #[default]
    CutFill,
    MultiSeamSr,
    Overdig,
    PlanReview,
}

impl VolumeCalcTab {
    /// Stable `.hvxspec` form identifier for this calculation mode.
    pub fn spec_form_id(self) -> &'static str {
        match self {
            Self::CutFill | Self::PlanReview => SPEC_FORM_VOLUME_CUT_FILL,
            Self::MultiSeamSr => SPEC_FORM_MULTI_SEAM_SR,
            Self::Overdig => SPEC_FORM_OVERDIG,
        }
    }
}

/// Editable coal seam configuration row inside the Multi-Seam SR panel.
#[derive(Debug, Clone, PartialEq)]
pub struct SrSeamRowState {
    pub name: String,
    pub roof_layer_id: Option<String>,
    pub floor_layer_id: Option<String>,
    pub sg: f64,
    pub recovery: f64,
    pub cot_m: f64,
}

/// Synthetic layer ID used for viewport-drawn rectangular calculation boundaries.
pub const DRAWN_BOX_BOUNDARY_LAYER_ID: &str = "__drawn_box__";

/// Manually selected or drawn boundary polygon entry for per-polygon volume calculations.
#[derive(Debug, Clone, PartialEq)]
pub struct VolumeBoundaryEntry {
    pub boundary_layer_id: String,
    pub feature_id: u32,
    /// User-editable display name for this polygon in results and CSV exports.
    pub name: String,
    /// Custom geometry for viewport-drawn boxes (`None` = resolved from `boundary_layer_id`/`feature_id`).
    pub custom_polygon: Option<BoundaryPolygon>,
}

/// Manual boundary polygon list for a volume calculation tab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VolumeBoundaryConfig {
    pub enabled: bool,
    pub entries: Vec<VolumeBoundaryEntry>,
}

/// Cached Cut/Fill calculation result displayed in `volume_panel.rs`.
#[derive(Debug, Clone)]
pub struct CutFillDisplayResult {
    pub top_name: String,
    pub bottom_name: String,
    pub rows: Vec<CutFillRowResult>,
    pub result: TinVolumeResult,
    pub overlap_warnings: Vec<String>,
    pub overlap_summary: Option<TinVolumeOverlapSummary>,
    pub overlap_error: Option<String>,
    pub elapsed_ms: f64,
}

/// Cached Multi-Seam SR calculation result displayed in `volume_panel.rs`.
#[derive(Debug, Clone)]
pub struct MultiSeamDisplayResult {
    pub topo_name: String,
    pub pit_base_name: String,
    pub rows: Vec<MultiSeamRowResult>,
    pub result: MultiSeamGeomResult,
    pub overlap_warnings: Vec<String>,
    pub elapsed_ms: f64,
}

/// Cached Overdig/Underdig calculation result displayed in `volume_panel.rs`.
#[derive(Debug, Clone)]
pub struct OverdigDisplayResult {
    pub actual_name: String,
    pub design_name: String,
    pub rows: Vec<OverdigRowResult>,
    pub result: OverdigGeomResult,
    pub overlap_warnings: Vec<String>,
    pub elapsed_ms: f64,
}

/// Tracks a CAD/boundary layer attached as a 2D custom overlay for Plan Review export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanReviewOverlaySelection {
    pub boundary_layer_id: String,
    pub enabled: bool,
    /// Custom display name exported to Havvr Android & `rainbow_contour_map.png` (falls back to layer name when empty).
    pub custom_name: String,
    pub color_hex: String,
    pub dash: OverlayDashStyle,
}

/// Tracks an additional TIN surface attached for Havvr Viewer cross-section display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanReviewExtraSurfaceSelection {
    pub surface_layer_id: String,
    pub enabled: bool,
    pub color_hex: String,
    pub dash: OverlayDashStyle,
}

/// Active sub-tab inside the `Export to Havvr` dock panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportHavvrTab {
    #[default]
    PlanReview,
    Export2D,
    Export3D,
}

/// Tracks a TIN surface selected for standalone Havvr 3D package export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Havvr3dSurfaceSelection {
    pub surface_layer_id: String,
    pub enabled: bool,
    pub custom_name: String,
    pub color_hex: String,
    pub dash: OverlayDashStyle,
}

/// UI state for the `2D Export` sub-tab inside `Export to Havvr`.
#[derive(Debug, Clone)]
pub struct Havvr2dExportUiState {
    pub title: String,
    pub layers: Vec<PlanReviewOverlaySelection>,
    pub include_gps: bool,
    pub selected_gps_preset: Option<String>,
    pub last_export_info: Option<String>,
    pub last_export_date_seq: Option<(String, u32)>,
}

impl Default for Havvr2dExportUiState {
    fn default() -> Self {
        Self {
            title: "Export 2D".to_string(),
            layers: Vec::new(),
            include_gps: false,
            selected_gps_preset: None,
            last_export_info: None,
            last_export_date_seq: None,
        }
    }
}

/// UI state for the `3D Export` sub-tab inside `Export to Havvr`.
#[derive(Debug, Clone)]
pub struct Havvr3dExportUiState {
    pub title: String,
    pub surfaces: Vec<Havvr3dSurfaceSelection>,
    pub include_gps: bool,
    pub selected_gps_preset: Option<String>,
    pub last_export_info: Option<String>,
    pub last_export_date_seq: Option<(String, u32)>,
}

impl Default for Havvr3dExportUiState {
    fn default() -> Self {
        Self {
            title: "Export 3D".to_string(),
            surfaces: Vec::new(),
            include_gps: false,
            selected_gps_preset: None,
            last_export_info: None,
            last_export_date_seq: None,
        }
    }
}

/// UI state for the `Export to Havvr` dock panel.
#[derive(Debug, Clone, Default)]
pub struct ExportHavvrUiState {
    pub active_tab: ExportHavvrTab,
    pub export_2d: Havvr2dExportUiState,
    pub export_3d: Havvr3dExportUiState,
}

/// UI state for the `Plan Review` sub-tab inside `panels/export_havvr.rs`.
#[derive(Debug, Clone)]
pub struct PlanReviewUiState {
    pub mode: PlanReviewMode,
    pub topo_prev_id: Option<String>,
    pub design_id: Option<String>,
    pub topo_actual_id: Option<String>,
    pub master_block_layer_id: Option<String>,
    pub week_label: String,
    pub tolerance_m: f64,
    pub dz_interval_m: f64,
    pub dz_min_m: f64,
    pub dz_max_m: f64,
    pub show_topo_contours: bool,
    pub overlays: Vec<PlanReviewOverlaySelection>,
    pub extra_surfaces: Vec<PlanReviewExtraSurfaceSelection>,
    pub include_gps: bool,
    pub selected_gps_preset: Option<String>,
    pub preview_3d_rainbow: bool,
    pub last_result: Option<PlanReviewGeomResult>,
    pub last_summary: Option<PlanReviewSummaryReport>,
    pub last_export_info: Option<String>,
    saved_actual_style: Option<(String, SurfaceColorChoice, f64, f64)>,
}

impl Default for PlanReviewUiState {
    fn default() -> Self {
        Self {
            mode: PlanReviewMode::Cut,
            topo_prev_id: None,
            design_id: None,
            topo_actual_id: None,
            master_block_layer_id: None,
            week_label: "Review Penggalian".to_string(),
            tolerance_m: 2.5,
            dz_interval_m: 2.0,
            dz_min_m: -20.0,
            dz_max_m: 20.0,
            show_topo_contours: true,
            overlays: Vec::new(),
            extra_surfaces: Vec::new(),
            include_gps: false,
            selected_gps_preset: None,
            preview_3d_rainbow: false,
            last_result: None,
            last_summary: None,
            last_export_info: None,
            saved_actual_style: None,
        }
    }
}

/// Input mode for the `GPS Calibration (Havvr)` editor in `Project Settings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpsInputMode {
    #[default]
    DirectTranslation,
    BenchmarkFit,
}

/// Per-machine GPS calibration preset editor state (loaded from `%LOCALAPPDATA%\Havex\gps_presets.json`,
/// NEVER written to `.havex/project.json`).
#[derive(Debug, Clone)]
pub struct GpsCalibrationUiState {
    pub presets: GpsPresetStore,
    pub presets_path: PathBuf,
    pub editing_name: String,
    pub input_mode: GpsInputMode,
    pub utm_zone: u8,
    pub hemisphere: char,
    pub dx_m: f64,
    pub dy_m: f64,
    pub benchmark_rows: Vec<BenchmarkPoint>,
    pub last_fit_residual_m: Option<f64>,
    pub status_msg: Option<String>,
}

impl GpsCalibrationUiState {
    /// Load GPS presets from an explicit path (isolated path for tests, or `default_gps_presets_path()`).
    pub fn load_from_path(presets_path: PathBuf) -> Self {
        let presets = load_gps_presets(&presets_path).unwrap_or_default();
        let mut state = Self {
            presets,
            presets_path,
            editing_name: String::new(),
            input_mode: GpsInputMode::DirectTranslation,
            utm_zone: 50,
            hemisphere: 'S',
            dx_m: 0.0,
            dy_m: 0.0,
            benchmark_rows: Vec::new(),
            last_fit_residual_m: None,
            status_msg: None,
        };
        if let Some(active_name) = state.presets.active_preset.clone() {
            state.load_preset_into_editor(&active_name);
        }
        state
    }

    /// Load presets from the machine-local default path (`%LOCALAPPDATA%\Havex\gps_presets.json`).
    pub fn load_default() -> Self {
        Self::load_from_path(default_gps_presets_path())
    }

    /// Populate editor fields from an existing named preset in `self.presets`.
    pub fn load_preset_into_editor(&mut self, name: &str) {
        if let Some(entry) = self.presets.get(name).cloned() {
            self.editing_name = entry.name;
            self.utm_zone = entry.calibration.utm_zone;
            self.hemisphere = entry.calibration.hemisphere;
            self.dx_m = entry.calibration.dx_m;
            self.dy_m = entry.calibration.dy_m;
            self.last_fit_residual_m = if entry.calibration.control_points_count > 0 {
                Some(entry.calibration.max_residual_m)
            } else {
                None
            };
        }
    }

    /// Fit `(dx_m, dy_m)` from `self.benchmark_rows` in WGS84 UTM `f64`.
    pub fn fit_benchmarks(&mut self) -> Result<f64, AppError> {
        let fit =
            fit_translation_from_benchmarks(&self.benchmark_rows, self.utm_zone, self.hemisphere)?;
        self.dx_m = fit.dx_m;
        self.dy_m = fit.dy_m;
        self.last_fit_residual_m = Some(fit.max_residual_m);
        self.status_msg = Some(format!(
            "Fit {} titik selesai: dx={:.4} m, dy={:.4} m, residu maks={:.4} m",
            fit.control_points_count, fit.dx_m, fit.dy_m, fit.max_residual_m
        ));
        Ok(fit.max_residual_m)
    }

    /// Validate and atomically save the current editor state as a named preset to `self.presets_path`.
    pub fn save_current_preset(&mut self) -> Result<(), AppError> {
        let name = self.editing_name.trim().to_string();
        if name.is_empty() {
            return Err(AppError::InvalidParameter(
                "Nama preset GPS tidak boleh kosong.".to_string(),
            ));
        }
        let (method, residual, count) = match self.input_mode {
            GpsInputMode::DirectTranslation => ("manual_offset".to_string(), 0.0, 0),
            GpsInputMode::BenchmarkFit => (
                "benchmark_translation".to_string(),
                self.last_fit_residual_m.unwrap_or(0.0),
                self.benchmark_rows.len(),
            ),
        };
        let cal = GeoRefCalibration {
            utm_zone: self.utm_zone,
            hemisphere: self.hemisphere.to_ascii_uppercase(),
            dx_m: self.dx_m,
            dy_m: self.dy_m,
            calibration_method: method,
            max_residual_m: residual,
            control_points_count: count,
        };
        self.presets
            .upsert(name.clone(), cal)
            .map_err(AppError::InvalidParameter)?;
        self.presets.active_preset = Some(name.clone());
        save_gps_presets(&self.presets_path, &self.presets)?;
        self.status_msg = Some(format!(
            "Preset '{name}' tersimpan lokal di {}",
            self.presets_path.display()
        ));
        Ok(())
    }

    /// Delete a named preset and persist the updated store to `self.presets_path`.
    pub fn delete_preset(&mut self, name: &str) -> Result<bool, AppError> {
        let removed = self.presets.remove(name);
        if removed {
            save_gps_presets(&self.presets_path, &self.presets)?;
            if self.editing_name == name {
                self.editing_name.clear();
            }
            self.status_msg = Some(format!("Preset '{name}' dihapus."));
        }
        Ok(removed)
    }
}

/// Active sub-tab inside the floating Volume & SR Setup window (`panels/volume_dialog.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VolumeSetupTab {
    #[default]
    Setup,
    Options,
}

/// State for the non-modal `Populate Elevation Benches` sub-dialog (`panels/spec_dialog.rs`).
#[derive(Debug, Clone, Default)]
pub struct PopulateDialogState {
    pub open: bool,
    pub preset: PopulateBenchPreset,
}

/// Operating mode for the `Load Form Specification` sub-dialog (`panels/spec_dialog.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpecLoadDialogMode {
    #[default]
    LoadFull,
    CopyBenches,
}

/// State for the `Load Form Specification` / `Copy Benches from Spec` sub-dialog.
#[derive(Debug, Clone, Default)]
pub struct SpecLoadDialogState {
    pub open: bool,
    pub mode: SpecLoadDialogMode,
    pub selected_subcategory: String,
    pub selected_form: String,
    pub selected_name: String,
    pub advanced_open: bool,
    pub external_path: Option<PathBuf>,
    pub error: Option<String>,
    pub mismatched_envelope_for_benches: Option<FormSpecEnvelope>,
}

/// State for the `Save Form Specification` sub-dialog.
#[derive(Debug, Clone, Default)]
pub struct SpecSaveDialogState {
    pub open: bool,
    pub name: String,
    pub error: Option<String>,
}

/// State for the Volume / Multi-Seam SR / Overdig / Plan Review panel (`panels/volume_panel.rs`).
#[derive(Debug, Clone)]
pub struct VolumePanelState {
    pub active_tab: VolumeCalcTab,
    /// Non-modal floating configuration window (`panels/volume_dialog.rs`).
    pub setup_dialog_open: bool,
    pub setup_tab: VolumeSetupTab,
    /// Custom Elevation Breakdown (`Options` tab; applies to Cut/Fill and Multi-Seam SR).
    pub elevation_breakdown_enabled: bool,
    pub elevation_slices: Vec<ElevationSlice>,
    pub populate_preset: PopulateBenchPreset,
    /// Active loaded/saved `.hvxspec` metadata.
    pub active_spec_name: Option<String>,
    pub active_spec_path: Option<PathBuf>,
    pub spec_missing_layer_warnings: Vec<String>,
    /// V4 sub-dialogs (`Populate`, `Load Form Specification`, `Save Form Specification`).
    pub populate_dialog: PopulateDialogState,
    pub spec_load_dialog: SpecLoadDialogState,
    pub spec_save_dialog: SpecSaveDialogState,
    // Cut / Fill
    pub cut_fill_top_id: Option<String>,
    pub cut_fill_bottom_id: Option<String>,
    pub cut_fill_boundaries: VolumeBoundaryConfig,
    pub last_cut_fill: Option<CutFillDisplayResult>,
    // Multi-Seam SR
    pub sr_topo_id: Option<String>,
    pub sr_pit_base_id: Option<String>,
    pub sr_boundaries: VolumeBoundaryConfig,
    pub sr_seams: Vec<SrSeamRowState>,
    pub last_multi_seam: Option<MultiSeamDisplayResult>,
    // Overdig / Underdig
    pub overdig_actual_id: Option<String>,
    pub overdig_design_id: Option<String>,
    pub overdig_boundaries: VolumeBoundaryConfig,
    pub overdig_tolerance_m: f64,
    pub last_overdig: Option<OverdigDisplayResult>,
    // Plan Review (Cut-Only / Fill-Only + Havvr Export)
    pub plan_review_boundaries: VolumeBoundaryConfig,
    pub plan_review: PlanReviewUiState,
}

impl VolumePanelState {
    pub fn boundaries_for_tab(&self, tab: VolumeCalcTab) -> &VolumeBoundaryConfig {
        match tab {
            VolumeCalcTab::CutFill => &self.cut_fill_boundaries,
            VolumeCalcTab::MultiSeamSr => &self.sr_boundaries,
            VolumeCalcTab::Overdig => &self.overdig_boundaries,
            VolumeCalcTab::PlanReview => &self.plan_review_boundaries,
        }
    }

    pub fn boundaries_for_tab_mut(&mut self, tab: VolumeCalcTab) -> &mut VolumeBoundaryConfig {
        match tab {
            VolumeCalcTab::CutFill => &mut self.cut_fill_boundaries,
            VolumeCalcTab::MultiSeamSr => &mut self.sr_boundaries,
            VolumeCalcTab::Overdig => &mut self.overdig_boundaries,
            VolumeCalcTab::PlanReview => &mut self.plan_review_boundaries,
        }
    }
}

impl Default for VolumePanelState {
    fn default() -> Self {
        Self {
            active_tab: VolumeCalcTab::CutFill,
            setup_dialog_open: false,
            setup_tab: VolumeSetupTab::Setup,
            elevation_breakdown_enabled: false,
            elevation_slices: Vec::new(),
            populate_preset: PopulateBenchPreset::default(),
            active_spec_name: None,
            active_spec_path: None,
            spec_missing_layer_warnings: Vec::new(),
            populate_dialog: PopulateDialogState::default(),
            spec_load_dialog: SpecLoadDialogState::default(),
            spec_save_dialog: SpecSaveDialogState::default(),
            cut_fill_top_id: None,
            cut_fill_bottom_id: None,
            cut_fill_boundaries: VolumeBoundaryConfig::default(),
            last_cut_fill: None,
            sr_topo_id: None,
            sr_pit_base_id: None,
            sr_boundaries: VolumeBoundaryConfig::default(),
            sr_seams: Vec::new(),
            last_multi_seam: None,
            overdig_actual_id: None,
            overdig_design_id: None,
            overdig_boundaries: VolumeBoundaryConfig::default(),
            overdig_tolerance_m: 0.15,
            last_overdig: None,
            plan_review_boundaries: VolumeBoundaryConfig::default(),
            plan_review: PlanReviewUiState::default(),
        }
    }
}

/// Category of an entry displayed in the interactive Diagnostic Report panel (M6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticEntryKind {
    HardWarning,
    Warning,
    Info,
    QuarantinedOutlier,
    UnsupportedEntity,
}

/// Flattened, filterable diagnostic row presented in `panels/diagnostics.rs`.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticEntry {
    pub kind: DiagnosticEntryKind,
    pub code: String,
    pub layer: Option<String>,
    pub message: String,
    pub location: Option<Vec3>,
}

/// Filter & search state for the interactive Diagnostic Report panel (M6.3).
#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticsUiState {
    pub show_hard_warnings: bool,
    pub show_warnings: bool,
    pub show_info: bool,
    pub show_quarantined: bool,
    pub show_unsupported: bool,
    pub search_query: String,
    pub focused_point: Option<Vec3>,
}

impl Default for DiagnosticsUiState {
    fn default() -> Self {
        Self {
            show_hard_warnings: true,
            show_warnings: true,
            show_info: true,
            show_quarantined: true,
            show_unsupported: true,
            search_query: String::new(),
            focused_point: None,
        }
    }
}

impl DiagnosticsUiState {
    /// Collect and filter all diagnostic entries from `report` deterministically.
    pub fn collect_filtered_entries(&self, report: &DiagnosticReport) -> Vec<DiagnosticEntry> {
        let query = self.search_query.trim().to_ascii_lowercase();
        let matches_query = |code: &str, layer: Option<&str>, message: &str| -> bool {
            if query.is_empty() {
                return true;
            }
            code.to_ascii_lowercase().contains(&query)
                || message.to_ascii_lowercase().contains(&query)
                || layer.is_some_and(|l| l.to_ascii_lowercase().contains(&query))
        };

        let mut out = Vec::new();

        for issue in &report.issues {
            let (kind, enabled) = match issue.severity {
                DiagSeverity::HardWarning => {
                    (DiagnosticEntryKind::HardWarning, self.show_hard_warnings)
                }
                DiagSeverity::Warning => (DiagnosticEntryKind::Warning, self.show_warnings),
                DiagSeverity::Info => (DiagnosticEntryKind::Info, self.show_info),
            };
            if !enabled {
                continue;
            }
            if matches_query(&issue.code, issue.layer.as_deref(), &issue.message) {
                out.push(DiagnosticEntry {
                    kind,
                    code: issue.code.clone(),
                    layer: issue.layer.clone(),
                    message: issue.message.clone(),
                    location: issue.location,
                });
            }
        }

        if self.show_quarantined {
            for q in &report.quarantined_points {
                let code = "QUARANTINED_POINT";
                let layer = Some(q.layer.as_str());
                if matches_query(code, layer, &q.reason) {
                    out.push(DiagnosticEntry {
                        kind: DiagnosticEntryKind::QuarantinedOutlier,
                        code: code.to_string(),
                        layer: Some(q.layer.clone()),
                        message: q.reason.clone(),
                        location: q.point,
                    });
                }
            }
        }

        if self.show_unsupported {
            for u in &report.unsupported_entities {
                let code = "UNSUPPORTED_ENTITY";
                let msg = format!("{} × {} (gracefully skipped)", u.count, u.entity_type);
                if matches_query(code, Some(u.layer.as_str()), &msg) {
                    out.push(DiagnosticEntry {
                        kind: DiagnosticEntryKind::UnsupportedEntity,
                        code: code.to_string(),
                        layer: Some(u.layer.clone()),
                        message: msg,
                        location: None,
                    });
                }
            }
        }

        out
    }
}

/// Cached batch cross-section results displayed in `panels/batch_section.rs` (M6.3).
#[derive(Debug, Clone)]
pub struct BatchSectionDisplayData {
    pub items: Vec<BatchSectionItem>,
    pub extra_profiles_per_item: Vec<Vec<(String, [f32; 4], SurfaceSectionProfile)>>,
    pub elapsed_ms: f64,
}

/// UI state for the Batch Cross-Section panel (`panels/batch_section.rs`, M6.3).
#[derive(Debug, Clone)]
pub struct BatchSectionUiState {
    /// Editable 2D UTM baseline vertices `[Easting, Northing]`.
    pub baseline_vertices: Vec<[f64; 2]>,
    pub interval_m: f64,
    pub left_width_m: f64,
    pub right_width_m: f64,
    pub start_station_m: f64,
    pub include_end_station: bool,
    pub selected_index: Option<usize>,
    pub results: Option<BatchSectionDisplayData>,
}

impl Default for BatchSectionUiState {
    fn default() -> Self {
        Self {
            baseline_vertices: Vec::new(),
            interval_m: 50.0,
            left_width_m: 100.0,
            right_width_m: 100.0,
            start_station_m: 0.0,
            include_end_station: true,
            selected_index: None,
            results: None,
        }
    }
}

/// Surface fill color mode selector in the Layer Tree UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SurfaceColorChoice {
    #[default]
    Solid,
    Hypsometric,
    OverdigDeviation,
}

/// Exact `f64` CPU raycast picking result returned to the Status Bar and tools (`DEC-001`, `DEC-011`).
#[derive(Debug, Clone, PartialEq)]
pub struct PickResult {
    pub layer_id: String,
    pub layer_name: String,
    pub triangle_index: u32,
    /// Exact hit point in full `f64` UTM coordinates `(E, N, Z)`.
    pub point: Vec3,
    pub slope_deg: f64,
    pub t: f64,
}

/// 3D point-to-point measurement result computed in a local shifted `f64` frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure3DResult {
    pub p1: Vec3,
    pub p2: Vec3,
    /// True 3D Euclidean slope distance (meters).
    pub distance_3d: f64,
    /// Horizontal 2D plan distance (meters).
    pub distance_2d: f64,
    /// Elevation difference `p2.z - p1.z` (meters).
    pub delta_z: f64,
    /// Absolute inclination angle from horizontal in degrees (`[0.0, 90.0]`).
    pub slope_deg: f64,
    /// Signed grade in percent (`100 * delta_z / distance_2d`), or `None` when vertical (`distance_2d == 0`).
    pub slope_percent: Option<f64>,
}

impl Measure3DResult {
    /// Compute exact 3D distance, 2D distance, `delta_z`, and slope via `havex_geom::measure_point_to_point`.
    pub fn compute(p1: Vec3, p2: Vec3) -> Self {
        match havex_geom::measure_point_to_point(p1, p2) {
            Ok(m) => Self {
                p1: m.p1,
                p2: m.p2,
                distance_3d: m.distance_3d,
                distance_2d: m.distance_2d,
                delta_z: m.delta_z,
                slope_deg: m.slope_angle_deg.map_or(0.0, f64::abs),
                slope_percent: m.grade_percent,
            },
            Err(_) => Self {
                p1,
                p2,
                distance_3d: 0.0,
                distance_2d: 0.0,
                delta_z: 0.0,
                slope_deg: 0.0,
                slope_percent: None,
            },
        }
    }
}

/// Active top Ribbon tab (extensible for future domain tabs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RibbonTab {
    #[default]
    Home,
    Edit,
    Analyse,
}

impl RibbonTab {
    pub const ALL: [Self; 3] = [Self::Home, Self::Edit, Self::Analyse];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Edit => "Edit",
            Self::Analyse => "Analyse",
        }
    }
}

/// Active sub-tab in the lower pane of the Layer Tree dock panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LowerPaneTab {
    #[default]
    Properties,
    Display,
}

/// On-demand `.hvxsfc` surface descriptor allowing lazy decompression per baked TIN surface.
#[derive(Debug, Clone)]
pub struct HvxSfcColdSource {
    pub path: PathBuf,
    pub index: HvxSfcIndex,
    pub entry: HvxSfcSurfaceEntry,
}

/// State for a single baked TIN surface layer loaded into the viewport (3-tier Hot/Warm/Cold).
pub struct SurfaceLayerState {
    pub id: String,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub source_layer_name: Option<String>,
    /// Parent group label shown 1 level below `Surfaces` in the Layer Tree.
    pub group_name: Option<String>,
    /// Baked TIN mesh (None when evicted/Cold in a `.hvxsfc` container).
    pub tin: Option<Arc<TinMesh>>,
    /// Spatial BVH matching `tin` (None when Cold).
    pub bvh: Option<Arc<FlatBvh>>,
    /// Optional on-demand `.hvxsfc` TOC-indexed surface source for 3-tier Hot/Warm/Cold residency.
    pub hvxsfc_cold_source: Option<HvxSfcColdSource>,
    /// Estimated heap bytes currently resident for `tin` + `bvh`.
    pub estimated_ram_bytes: usize,
    /// Monotonic access counter used for LRU eviction of hidden Warm surfaces.
    pub last_access_tick: u64,
    /// Cached 3D AABB (populated from TOC when Cold, updated from `tin.aabb` when hydrated).
    pub cached_aabb: Option<Aabb3>,
    /// Cached vertex count (available even when Cold).
    pub cached_vertex_count: usize,
    /// Cached triangle count (available even when Cold).
    pub cached_triangle_count: usize,
    /// Cached breakline edge count (available even when Cold).
    pub cached_breakline_count: usize,
    pub active_area_2d_m2: f64,
    pub visible: bool,
    /// Temporary viewport display toggle from the Display tab (lamp icon), independent of Layer Tree `visible`.
    pub display_visible: bool,
    pub show_mesh: bool,
    pub show_wireframe: bool,
    pub show_breaklines: bool,
    pub show_contours: bool,
    pub show_annotations: bool,
    pub solid_color: [f32; 4],
    pub wireframe_color: [f32; 4],
    pub breakline_color: [f32; 4],
    pub contour_major_color: [f32; 4],
    pub contour_minor_color: [f32; 4],
    pub color_choice: SurfaceColorChoice,
    pub shading_mode: ShadingMode,
    pub contour_interval: f64,
    pub contour_major_interval: f64,
    pub contours_built_for: Option<(u64, u64)>,
    pub wireframe_built: bool,
    pub breaklines_built: bool,
    pub overdig_tolerance_m: f64,
    pub overdig_max_abs_dev_m: f64,
    pub overdig_design_layer_id: Option<String>,
    pub overdig_computed_for: Option<String>,
    pub diagnostics_warnings: usize,
    pub diagnostics_hard_warnings: usize,
    pub audit_recipe: Option<LayerAuditRecipe>,
    /// Asset provenance distinguishing internal project assets from `[External]` links.
    pub source_origin: Option<AssetOrigin>,
    /// Disk availability status for linked source files.
    pub source_status: ExternalLinkStatus,
}

impl SurfaceLayerState {
    /// Returns `true` when this surface is currently Cold (not resident in RAM, backed by `.hvxsfc`).
    #[inline]
    pub fn is_cold(&self) -> bool {
        self.tin.is_none() && self.hvxsfc_cold_source.is_some()
    }

    /// Currently resident baked TIN mesh, if hydrated.
    #[inline]
    pub fn active_tin(&self) -> Option<&TinMesh> {
        self.tin.as_deref()
    }

    /// Cheap zero-copy shared handle to [`Self::active_tin`] for background workers.
    #[inline]
    pub fn active_tin_arc(&self) -> Option<Arc<TinMesh>> {
        self.tin.as_ref().map(Arc::clone)
    }

    /// BVH matching [`Self::active_tin`], if hydrated.
    #[inline]
    pub fn active_bvh(&self) -> Option<&FlatBvh> {
        self.bvh.as_deref()
    }

    /// Cheap zero-copy shared handle to [`Self::active_bvh`] for background workers.
    #[inline]
    pub fn active_bvh_arc(&self) -> Option<Arc<FlatBvh>> {
        self.bvh.as_ref().map(Arc::clone)
    }

    /// 3D AABB of this surface (from resident `tin.aabb` or cached TOC metadata when Cold).
    #[inline]
    pub fn bounds_aabb(&self) -> Option<Aabb3> {
        if let Some(ref tin) = self.tin {
            if !tin.vertices.is_empty() {
                return Some(tin.aabb);
            }
        }
        self.cached_aabb
    }

    /// Vertex count (available even when Cold).
    #[inline]
    pub fn vertex_count(&self) -> usize {
        self.tin
            .as_ref()
            .map_or(self.cached_vertex_count, |t| t.vertices.len())
    }

    /// Triangle count (available even when Cold).
    #[inline]
    pub fn triangle_count(&self) -> usize {
        self.tin
            .as_ref()
            .map_or(self.cached_triangle_count, |t| t.triangles.len())
    }

    /// Breakline edge count (available even when Cold).
    #[inline]
    pub fn breakline_count(&self) -> usize {
        self.tin
            .as_ref()
            .map_or(self.cached_breakline_count, |t| t.breakline_edges.len())
    }

    /// Estimate resident CPU heap bytes occupied by a `TinMesh` + `FlatBvh`.
    pub fn estimate_tin_ram_bytes(tin: &TinMesh, bvh: &FlatBvh) -> usize {
        let tin_bytes = tin.vertices.len() * std::mem::size_of::<[f64; 3]>()
            + tin.triangles.len() * std::mem::size_of::<[u32; 3]>()
            + tin.breakline_edges.len() * std::mem::size_of::<[u32; 2]>();
        // Approximate BVH node + primitive index footprint (~64 bytes per node, ~4 bytes per tri).
        let bvh_bytes = bvh.nodes.len() * 64 + bvh.prim_indices.len() * std::mem::size_of::<u32>();
        tin_bytes.saturating_add(bvh_bytes).max(64)
    }

    /// Resolve the `havex_render::ColorMode` corresponding to this layer's current UI selection.
    pub fn resolved_color_mode(&self) -> ColorMode {
        match self.color_choice {
            SurfaceColorChoice::Solid => ColorMode::Solid(self.solid_color),
            SurfaceColorChoice::Hypsometric => {
                let (z_min, z_max) = self
                    .bounds_aabb()
                    .map_or((0.0, 1.0), |aabb| (aabb.min.z, aabb.max.z));
                ColorMode::HypsometricElevation { z_min, z_max }
            }
            SurfaceColorChoice::OverdigDeviation => {
                let tol = self.overdig_tolerance_m.max(0.0);
                let max_dev = self.overdig_max_abs_dev_m.max(tol + 0.1);
                ColorMode::OverdigDeviation {
                    tolerance_m: tol,
                    max_abs_dev_m: max_dev,
                }
            }
        }
    }
}

/// Homogeneous kind of a [`SelectedTreeItem`] in the Layer Tree.
///
/// Multi-select strictly enforces that all selected items share one [`SelectedTreeItemKind`]:
/// never mixing Group <-> Layer and never crossing CAD <-> Surface domains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectedTreeItemKind {
    CadGroup,
    CadLayer,
    SurfaceGroup,
    Surface,
}

impl SelectedTreeItemKind {
    #[inline]
    pub fn plural_label(self) -> &'static str {
        match self {
            Self::CadGroup => "CAD Groups",
            Self::CadLayer => "CAD Layers",
            Self::SurfaceGroup => "Surface Groups",
            Self::Surface => "Surfaces",
        }
    }

    #[inline]
    pub fn singular_label(self) -> &'static str {
        match self {
            Self::CadGroup => "CAD Group",
            Self::CadLayer => "CAD Layer",
            Self::SurfaceGroup => "Surface Group",
            Self::Surface => "Surface",
        }
    }
}

/// Active selection in the Layer Tree panel, driving the bottom Properties inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectedTreeItem {
    CadFile(String),
    CadLayer(String),
    SurfaceGroup(String),
    Surface(String),
}

impl SelectedTreeItem {
    #[inline]
    pub fn kind(&self) -> SelectedTreeItemKind {
        match self {
            Self::CadFile(_) => SelectedTreeItemKind::CadGroup,
            Self::CadLayer(_) => SelectedTreeItemKind::CadLayer,
            Self::SurfaceGroup(_) => SelectedTreeItemKind::SurfaceGroup,
            Self::Surface(_) => SelectedTreeItemKind::Surface,
        }
    }

    #[inline]
    pub fn is_same_kind(&self, other: &Self) -> bool {
        self.kind() == other.kind()
    }
}

/// Backing `.dgn` byte-range metadata allowing a CAD layer to stay Cold (`raw_data = None`)
/// until displayed or needed for TIN building, and to be evicted back to Cold when hidden.
#[derive(Debug, Clone)]
pub struct DgnColdSource {
    pub path: PathBuf,
    pub origin: [f64; 3],
    pub layer_name: String,
    pub records: Vec<DgnRecordSlice>,
    pub summary: DgnLayerSummary,
    pub total_record_bytes: u64,
}

/// On-demand `.hvxgrp` layer descriptor allowing lazy decompression per layer.
#[derive(Debug, Clone)]
pub struct HvxGrpColdSource {
    pub path: PathBuf,
    pub index: HvxGrpIndex,
    pub entry: HvxGrpLayerEntry,
}

/// State for an imported CAD / boundary vector layer (Group 1: actual DXF/DGN/CSV data,
/// closed polygons pickable for cropping & volume, and on-demand TIN surface building).
pub struct BoundaryLayerState {
    pub id: String,
    pub name: String,
    pub source_path: Option<PathBuf>,
    /// Parent file group label shown in the Layer Tree (e.g. `"pit08.dxf"`).
    pub file_group_name: Option<String>,
    pub features: Vec<BoundaryFeature>,
    /// Original raw CAD geometry (points, strings, 3DFACE, texts) for direct viewing & TIN building.
    pub raw_data: Option<RawImportData>,
    /// Optional on-demand `.dgn` byte-range source for 3-tier Hot/Warm/Cold memory residency.
    pub cold_source: Option<DgnColdSource>,
    /// Optional on-demand `.hvxgrp` TOC-indexed layer source for lazy decompression.
    pub hvxgrp_cold_source: Option<HvxGrpColdSource>,
    /// Estimated heap bytes currently resident for `raw_data` + `features` + `texts`.
    pub estimated_ram_bytes: usize,
    /// Monotonic access counter used for LRU eviction of hidden Warm layers.
    pub last_access_tick: u64,
    /// Cached 3D AABB covering both raw CAD entities and extracted polygons.
    pub bounds_aabb: Option<Aabb3>,
    /// Optional ID of the `SurfaceLayerState` last built from this CAD layer.
    pub built_surface_id: Option<String>,
    pub visible: bool,
    /// Temporary viewport display toggle from the Display tab (lamp icon), independent of Layer Tree `visible`.
    pub display_visible: bool,
    pub color: [f32; 4],
    /// Screen-space stroke width in pixels (initialized from DXF `LAYER` lineweight when present).
    pub line_width_px: f32,
    /// Dash pattern (initialized from DXF `LAYER`/`LTYPE` when present).
    pub linetype: LineTypePattern,
    /// When `true`, per-entity DXF color/lineweight/linetype overrides take precedence over layer defaults.
    pub use_entity_styles: bool,
    pub elevation_z: f64,
    pub show_texts: bool,
    pub show_annotations: bool,
    pub texts: Vec<TextAnnotation>,
    pub audit_recipe: Option<LayerAuditRecipe>,
    /// Asset provenance distinguishing internal project assets from `[External]` links.
    pub source_origin: Option<AssetOrigin>,
    /// Disk availability status for linked source files.
    pub source_status: ExternalLinkStatus,
}

impl SurfaceLayerState {
    /// Returns `true` when this surface is both checked in Layer Tree and lamp-enabled in Display.
    #[inline]
    pub fn is_displayed(&self) -> bool {
        self.visible && self.display_visible
    }

    /// Returns `true` if this surface originates from an external file outside the project root.
    #[inline]
    pub fn is_external(&self) -> bool {
        matches!(self.source_origin, Some(AssetOrigin::External { .. }))
    }

    /// Returns `true` if this surface asset may be saved in place.
    #[inline]
    pub fn is_writable(&self) -> bool {
        match &self.source_origin {
            Some(AssetOrigin::External {
                writable_unlocked, ..
            }) => *writable_unlocked,
            Some(AssetOrigin::Internal { .. }) | None => true,
        }
    }

    /// Returns `true` if the backing source file is missing on disk.
    #[inline]
    pub fn is_missing(&self) -> bool {
        self.source_status == ExternalLinkStatus::Missing
    }

    /// Display label of the parent group under `Surfaces` in the Layer Tree.
    pub fn resolved_group_name(&self) -> String {
        if let Some(ref g) = self.group_name {
            if !g.trim().is_empty() {
                return g.clone();
            }
        }
        if let Some(ref p) = self.source_path {
            if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                return fname.to_string();
            }
        }
        "Surfaces".to_string()
    }
}

impl BoundaryLayerState {
    /// Returns `true` when this CAD layer is both checked in Layer Tree and lamp-enabled in Display.
    #[inline]
    pub fn is_displayed(&self) -> bool {
        self.visible && self.display_visible
    }

    /// Returns `true` if this CAD layer originates from an external file outside the project root.
    #[inline]
    pub fn is_external(&self) -> bool {
        matches!(self.source_origin, Some(AssetOrigin::External { .. }))
    }

    /// Returns `true` if this CAD layer asset may be saved in place.
    #[inline]
    pub fn is_writable(&self) -> bool {
        match &self.source_origin {
            Some(AssetOrigin::External {
                writable_unlocked, ..
            }) => *writable_unlocked,
            Some(AssetOrigin::Internal { .. }) | None => true,
        }
    }

    /// Returns `true` if the backing source file is missing on disk.
    #[inline]
    pub fn is_missing(&self) -> bool {
        self.source_status == ExternalLinkStatus::Missing
    }

    /// Display label of the parent file group in the Layer Tree.
    pub fn resolved_file_group(&self) -> String {
        if let Some(ref g) = self.file_group_name {
            if !g.trim().is_empty() {
                return g.clone();
            }
        }
        if let Some(ref p) = self.source_path {
            if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                return fname.to_string();
            }
        }
        "Imported Layers".to_string()
    }

    /// Returns `true` when this layer is currently Cold (not loaded in RAM, backed by disk index).
    #[inline]
    pub fn is_cold(&self) -> bool {
        self.raw_data.is_none() && (self.cold_source.is_some() || self.hvxgrp_cold_source.is_some())
    }

    /// Returns `true` if this CAD layer contains enough geometry to build a TIN surface.
    pub fn can_build_surface(&self) -> bool {
        if let Some(ref raw) = self.raw_data {
            if !raw.mesh.triangles.is_empty() {
                return true;
            }
            let vtx_count = raw.points.len() + raw.strings.total_vertices();
            return vtx_count >= 3;
        }
        if let Some(ref cold) = self.cold_source {
            return cold.summary.point_count + cold.summary.line_count + cold.summary.polygon_count
                > 0;
        }
        if let Some(ref cold) = self.hvxgrp_cold_source {
            return cold.entry.point_count + cold.entry.line_count + cold.entry.triangle_count > 0;
        }
        false
    }

    /// Short 1-line summary badge for the compact Layer Tree row.
    pub fn entity_summary_badge(&self) -> String {
        if !self.features.is_empty() {
            return format!("{} poly", self.features.len());
        }
        if let Some(ref raw) = self.raw_data {
            if !raw.mesh.triangles.is_empty() {
                return format!("{} 3DF", raw.mesh.triangles.len());
            }
            if !raw.strings.polylines.is_empty() {
                return format!("{} str", raw.strings.polylines.len());
            }
            if !raw.points.is_empty() {
                return format!("{} pts", raw.points.len());
            }
        }
        if !self.texts.is_empty() {
            let txt = self.plain_text_count();
            let ann = self.annotation_count();
            return match (txt, ann) {
                (t, a) if t > 0 && a > 0 => format!("{t} txt, {a} anno"),
                (_, a) if a > 0 => format!("{a} anno"),
                (t, _) => format!("{t} txt"),
            };
        }
        if let Some(ref cold) = self.cold_source {
            let s = &cold.summary;
            if s.polygon_count > 0 {
                return format!("{} poly (lazy)", s.polygon_count);
            }
            if s.line_count > 0 {
                return format!("{} str (lazy)", s.line_count);
            }
            if s.point_count > 0 {
                return format!("{} pts (lazy)", s.point_count);
            }
            if s.text_count > 0 {
                return format!("{} txt (lazy)", s.text_count);
            }
        }
        if let Some(ref cold) = self.hvxgrp_cold_source {
            let e = &cold.entry;
            if e.triangle_count > 0 {
                return format!("{} 3DF (lazy)", e.triangle_count);
            }
            if e.line_count > 0 {
                return format!("{} str (lazy)", e.line_count);
            }
            if e.point_count > 0 {
                return format!("{} pts (lazy)", e.point_count);
            }
            if e.text_count > 0 {
                return format!("{} txt (lazy)", e.text_count);
            }
        }
        "empty".to_string()
    }

    pub fn plain_text_count(&self) -> usize {
        self.texts.iter().filter(|t| !t.is_annotation()).count()
    }

    pub fn annotation_count(&self) -> usize {
        let text_anns = self.texts.iter().filter(|t| t.is_annotation()).count();
        let elem_anns = self
            .raw_data
            .as_ref()
            .map(|r| {
                r.polyline_styles
                    .iter()
                    .filter(|s| s.as_ref().and_then(|st| st.annotation.as_ref()).is_some())
                    .count()
            })
            .unwrap_or(0);
        text_anns + elem_anns
    }

    /// 3D bounding box of all geometry in this CAD layer.
    pub fn aabb_3d(&self) -> Option<Aabb3> {
        if let Some(bb) = self.bounds_aabb {
            return Some(bb);
        }
        let mut union: Option<Aabb3> = None;
        for feat in &self.features {
            let b = feat.aabb_3d(self.elevation_z);
            union = Some(match union {
                None => b,
                Some(mut cur) => {
                    cur.expand_aabb(b);
                    cur
                }
            });
        }
        union
    }
}

fn estimate_cad_layer_ram_bytes(
    raw: Option<&RawImportData>,
    features: &[BoundaryFeature],
    texts: &[TextAnnotation],
) -> usize {
    let mut bytes = 0usize;
    if let Some(r) = raw {
        bytes += r.points.points.len() * std::mem::size_of::<Vec3>();
        bytes += r
            .points
            .layers
            .iter()
            .map(|s| s.capacity() + 24)
            .sum::<usize>();
        bytes += r.point_colors.len() * std::mem::size_of::<Option<[f32; 4]>>();
        for poly in &r.strings.polylines {
            bytes += poly.vertices.len() * std::mem::size_of::<Vec3>() + 48;
        }
        bytes += r.polyline_styles.len() * std::mem::size_of::<Option<havex_io::CadEntityStyle>>();
        bytes += r.mesh.vertices.len() * std::mem::size_of::<Vec3>();
        bytes += r.mesh.triangles.len() * std::mem::size_of::<[u32; 3]>();
        bytes += r
            .mesh
            .layers
            .iter()
            .map(|s| s.capacity() + 24)
            .sum::<usize>();
        bytes += r.mesh_triangle_colors.len() * std::mem::size_of::<Option<[f32; 4]>>();
    }
    for f in features {
        bytes += f.polygon.exterior.len() * std::mem::size_of::<Vec2>() + 64;
        for h in &f.polygon.holes {
            bytes += h.len() * std::mem::size_of::<Vec2>() + 24;
        }
    }
    for t in texts {
        bytes += std::mem::size_of::<TextAnnotation>() + t.text.capacity() + t.layer.capacity();
    }
    bytes
}

fn compute_raw_data_aabb(raw: &RawImportData) -> Option<Aabb3> {
    let mut union: Option<Aabb3> = None;
    let mut include_pt = |pt: Vec3| {
        if !pt.is_finite() {
            return;
        }
        match &mut union {
            None => union = Some(Aabb3::new(pt, pt)),
            Some(cur) => cur.expand_point(pt),
        }
    };
    for &pt in &raw.points.points {
        include_pt(pt);
    }
    for poly in &raw.strings.polylines {
        for &pt in &poly.vertices {
            include_pt(pt);
        }
    }
    for &pt in &raw.mesh.vertices {
        include_pt(pt);
    }
    for txt in &raw.texts {
        include_pt(txt.position);
    }
    union
}

fn build_cad_layer_lines(
    bnd: &BoundaryLayerState,
    origin: [f64; 3],
    hidden: &std::collections::HashSet<ViewportElementRef>,
    visual_overrides: &std::collections::HashMap<ViewportElementRef, havex_io::CadEntityStyle>,
) -> LineGeometry {
    let Some(ref raw) = bnd.raw_data else {
        if hidden.is_empty() && visual_overrides.is_empty() {
            return build_boundary_lines(&bnd.features, origin, bnd.elevation_z, bnd.color);
        }
        let mut geom = LineGeometry::default();
        let mut has_points = false;
        let base_dash = bnd.linetype.to_gpu_dash_params(1.0);
        for (feat_idx, feat) in bnd.features.iter().enumerate() {
            let id = u64::from(feat.id).max((feat_idx + 1) as u64);
            let elem_ref = ViewportElementRef {
                layer_id: bnd.id.clone(),
                kind: InspectedElementKind::Polygon,
                element_id: id,
            };
            if hidden.contains(&elem_ref) {
                continue;
            }
            let ovr = visual_overrides.get(&elem_ref);
            let color = ovr.and_then(|o| o.color).unwrap_or(bnd.color);
            let width_px = ovr
                .and_then(|o| o.lineweight_mm)
                .map(lineweight_mm_to_px)
                .unwrap_or(bnd.line_width_px);
            let dash_pattern = ovr
                .and_then(|o| o.linetype.as_ref())
                .map(|lt| lt.to_gpu_dash_params(1.0))
                .unwrap_or(base_dash);
            let style = LineStyle {
                width_px,
                dash_pattern,
            };
            let ring = &feat.polygon.exterior;
            if ring.len() < 3 {
                continue;
            }
            let mut cum_dist = 0.0_f64;
            for s in 0..ring.len() {
                let a2 = ring[s];
                let b2 = ring[(s + 1) % ring.len()];
                let az = feat.exterior_vertex_z(s, bnd.elevation_z);
                let bz = feat.exterior_vertex_z((s + 1) % ring.len(), bnd.elevation_z);
                let a = Vec3::new(a2.x, a2.y, az);
                let b = Vec3::new(b2.x, b2.y, bz);
                if !a.is_finite() || !b.is_finite() {
                    continue;
                }
                let d0 = cum_dist as f32;
                cum_dist += a.distance_3d(b);
                let d1 = cum_dist as f32;
                geom.push_world_segment_styled(
                    [a.x, a.y, a.z],
                    [b.x, b.y, b.z],
                    origin,
                    color,
                    style,
                    d0,
                    d1,
                    &mut has_points,
                );
            }
        }
        return geom;
    };

    let mut geom = LineGeometry::default();
    let mut has_points = false;
    let layer_dash = bnd.linetype.to_gpu_dash_params(1.0);
    let layer_style = LineStyle {
        width_px: bnd.line_width_px,
        dash_pattern: layer_dash,
    };

    let mut push_seg = |a: Vec3,
                        b: Vec3,
                        color: [f32; 4],
                        style: LineStyle,
                        dist_start_m: f32,
                        dist_end_m: f32| {
        if !a.is_finite() || !b.is_finite() {
            return;
        }
        geom.push_world_segment_styled(
            [a.x, a.y, a.z],
            [b.x, b.y, b.z],
            origin,
            color,
            style,
            dist_start_m,
            dist_end_m,
            &mut has_points,
        );
    };

    // 1. All 3D polylines / strings (preserves DXF per-layer & per-entity color, width, and linetype).
    for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
        if poly.vertices.len() < 2 {
            continue;
        }
        let elem_ref = if !hidden.is_empty() || !visual_overrides.is_empty() {
            let id = raw
                .entity_ids
                .polyline_ids
                .get(poly_idx)
                .copied()
                .filter(|&v| v > 0)
                .unwrap_or((poly_idx + 1) as u64);
            let is_closed = poly.closed
                || (poly.vertices.len() >= 4
                    && poly.vertices[0].distance_3d(poly.vertices[poly.vertices.len() - 1])
                        <= 1e-9);
            let kind = if is_closed {
                InspectedElementKind::Polygon
            } else {
                InspectedElementKind::Line
            };
            Some(ViewportElementRef {
                layer_id: bnd.id.clone(),
                kind,
                element_id: id,
            })
        } else {
            None
        };
        if let Some(ref er) = elem_ref {
            if hidden.contains(er) {
                continue;
            }
        }
        let ovr = elem_ref.as_ref().and_then(|er| visual_overrides.get(er));
        let ent = if bnd.use_entity_styles {
            raw.polyline_styles
                .get(poly_idx)
                .and_then(|opt| opt.as_ref())
        } else {
            None
        };
        let color = ovr
            .and_then(|o| o.color)
            .or_else(|| ent.and_then(|e| e.color))
            .unwrap_or(bnd.color);
        let width_px = ovr
            .and_then(|o| o.lineweight_mm)
            .or_else(|| ent.and_then(|e| e.lineweight_mm))
            .map(lineweight_mm_to_px)
            .unwrap_or(bnd.line_width_px);
        let scale = ent.and_then(|e| e.linetype_scale).unwrap_or(1.0);
        let dash_pattern = ovr
            .and_then(|o| o.linetype.as_ref())
            .map(|lt| lt.to_gpu_dash_params(scale))
            .or_else(|| {
                ent.and_then(|e| e.linetype.as_ref())
                    .map(|lt| lt.to_gpu_dash_params(scale))
            })
            .unwrap_or_else(|| bnd.linetype.to_gpu_dash_params(scale));
        let style = LineStyle {
            width_px,
            dash_pattern,
        };

        let mut cum_dist = 0.0_f64;
        for pair in poly.vertices.windows(2) {
            let seg_len = pair[0].distance_3d(pair[1]);
            let d0 = cum_dist as f32;
            cum_dist += seg_len;
            let d1 = cum_dist as f32;
            push_seg(pair[0], pair[1], color, style, d0, d1);
        }
        if poly.closed && poly.vertices.len() >= 3 {
            if let (Some(&last), Some(&first)) = (poly.vertices.last(), poly.vertices.first()) {
                let seg_len = last.distance_3d(first);
                let d0 = cum_dist as f32;
                cum_dist += seg_len;
                let d1 = cum_dist as f32;
                push_seg(last, first, color, style, d0, d1);
            }
        }
    }

    // 2. 3DFACE triangle edges (deduplicated when uniform layer color; preserves per-entity DXF color when present).
    let per_tri_colors = bnd.use_entity_styles && !raw.mesh_triangle_colors.is_empty();
    if per_tri_colors {
        for (tri_idx, &[i0, i1, i2]) in raw.mesh.triangles.iter().enumerate() {
            if let (Some(&v0), Some(&v1), Some(&v2)) = (
                raw.mesh.vertices.get(i0 as usize),
                raw.mesh.vertices.get(i1 as usize),
                raw.mesh.vertices.get(i2 as usize),
            ) {
                let tri_color = raw
                    .mesh_triangle_colors
                    .get(tri_idx)
                    .copied()
                    .flatten()
                    .unwrap_or(bnd.color);
                let l01 = v0.distance_3d(v1) as f32;
                let l12 = v1.distance_3d(v2) as f32;
                let l20 = v2.distance_3d(v0) as f32;
                push_seg(v0, v1, tri_color, layer_style, 0.0, l01);
                push_seg(v1, v2, tri_color, layer_style, 0.0, l12);
                push_seg(v2, v0, tri_color, layer_style, 0.0, l20);
            }
        }
    } else if !raw.mesh.triangles.is_empty() {
        let mut seen_edges: std::collections::HashSet<[u32; 2]> =
            std::collections::HashSet::with_capacity(raw.mesh.triangles.len() * 2);
        for &[i0, i1, i2] in &raw.mesh.triangles {
            for edge in [
                havex_geom::canonical_edge(i0, i1),
                havex_geom::canonical_edge(i1, i2),
                havex_geom::canonical_edge(i2, i0),
            ] {
                if seen_edges.insert(edge) {
                    if let (Some(&a), Some(&b)) = (
                        raw.mesh.vertices.get(edge[0] as usize),
                        raw.mesh.vertices.get(edge[1] as usize),
                    ) {
                        let len = a.distance_3d(b) as f32;
                        push_seg(a, b, bnd.color, layer_style, 0.0, len);
                    }
                }
            }
        }
    }

    // Fallback to extracted polygons if raw_data had no strings/mesh (points render via PointLayerManager).
    if geom.is_empty() && raw.strings.polylines.is_empty() && !bnd.features.is_empty() {
        return build_boundary_lines(&bnd.features, origin, bnd.elevation_z, bnd.color);
    }

    geom
}

fn build_cad_layer_points(
    bnd: &BoundaryLayerState,
    origin: [f64; 3],
    hidden: &std::collections::HashSet<ViewportElementRef>,
    visual_overrides: &std::collections::HashMap<ViewportElementRef, havex_io::CadEntityStyle>,
) -> PointGeometry {
    let Some(ref raw) = bnd.raw_data else {
        return PointGeometry::default();
    };
    if raw.points.points.is_empty() {
        return PointGeometry::default();
    }
    let mut geom = PointGeometry {
        points: Vec::with_capacity(raw.points.points.len()),
        local_aabb_min: [0.0; 3],
        local_aabb_max: [0.0; 3],
    };
    let mut has_points = false;
    for (pt_idx, &pt) in raw.points.points.iter().enumerate() {
        let elem_ref = if !hidden.is_empty() || !visual_overrides.is_empty() {
            let id = raw
                .entity_ids
                .point_ids
                .get(pt_idx)
                .copied()
                .filter(|&v| v > 0)
                .unwrap_or((pt_idx + 1) as u64);
            Some(ViewportElementRef {
                layer_id: bnd.id.clone(),
                kind: InspectedElementKind::Point,
                element_id: id,
            })
        } else {
            None
        };
        if let Some(ref er) = elem_ref {
            if hidden.contains(er) {
                continue;
            }
        }
        let ovr_color = elem_ref
            .as_ref()
            .and_then(|er| visual_overrides.get(er))
            .and_then(|o| o.color);
        let pt_color = ovr_color
            .or_else(|| {
                if bnd.use_entity_styles {
                    raw.point_colors.get(pt_idx).copied().flatten()
                } else {
                    None
                }
            })
            .unwrap_or(bnd.color);
        geom.push_world_point([pt.x, pt.y, pt.z], origin, pt_color, &mut has_points);
    }
    geom
}

#[inline]
fn surface_vertex_key(layer_id: &str) -> String {
    format!("surf:{layer_id}")
}

#[inline]
fn boundary_vertex_key(layer_id: &str) -> String {
    format!("cad:{layer_id}")
}

fn build_cad_layer_vertices(
    bnd: &BoundaryLayerState,
    origin: [f64; 3],
    hidden: &std::collections::HashSet<ViewportElementRef>,
) -> PointGeometry {
    let mut geom = PointGeometry::default();
    let mut has_points = false;

    if let Some(ref raw) = bnd.raw_data {
        for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
            if poly.vertices.is_empty() {
                continue;
            }
            if !hidden.is_empty() {
                let id = raw
                    .entity_ids
                    .polyline_ids
                    .get(poly_idx)
                    .copied()
                    .filter(|&v| v > 0)
                    .unwrap_or((poly_idx + 1) as u64);
                let is_closed = poly.closed
                    || (poly.vertices.len() >= 4
                        && poly.vertices[0].distance_3d(poly.vertices[poly.vertices.len() - 1])
                            <= 1e-9);
                let kind = if is_closed {
                    InspectedElementKind::Polygon
                } else {
                    InspectedElementKind::Line
                };
                if hidden.contains(&ViewportElementRef {
                    layer_id: bnd.id.clone(),
                    kind,
                    element_id: id,
                }) {
                    continue;
                }
            }
            let ent = if bnd.use_entity_styles {
                raw.polyline_styles
                    .get(poly_idx)
                    .and_then(|opt| opt.as_ref())
            } else {
                None
            };
            let color = ent.and_then(|e| e.color).unwrap_or(bnd.color);
            for &v in &poly.vertices {
                geom.push_world_point([v.x, v.y, v.z], origin, color, &mut has_points);
            }
        }
        for &v in &raw.mesh.vertices {
            geom.push_world_point([v.x, v.y, v.z], origin, bnd.color, &mut has_points);
        }
    }

    if geom.is_empty() && !bnd.features.is_empty() {
        for feat in &bnd.features {
            for (i, pt) in feat.polygon.exterior.iter().enumerate() {
                let z = feat.exterior_z.get(i).copied().unwrap_or(bnd.elevation_z);
                geom.push_world_point([pt.x, pt.y, z], origin, bnd.color, &mut has_points);
            }
            for (h_idx, hole) in feat.polygon.holes.iter().enumerate() {
                let hz = feat.holes_z.get(h_idx);
                for (i, pt) in hole.iter().enumerate() {
                    let z = hz
                        .and_then(|zs| zs.get(i).copied())
                        .unwrap_or(bnd.elevation_z);
                    geom.push_world_point([pt.x, pt.y, z], origin, bnd.color, &mut has_points);
                }
            }
        }
    }

    geom
}

fn build_surface_layer_vertices(surf: &SurfaceLayerState, origin: [f64; 3]) -> PointGeometry {
    if !(surf.show_mesh || surf.show_wireframe || surf.show_breaklines) {
        return PointGeometry::default();
    }
    let Some(tin) = surf.active_tin() else {
        return PointGeometry::default();
    };
    let color = if surf.show_wireframe {
        surf.wireframe_color
    } else {
        surf.solid_color
    };
    let mut geom = PointGeometry {
        points: Vec::with_capacity(tin.vertices.len()),
        local_aabb_min: [0.0; 3],
        local_aabb_max: [0.0; 3],
    };
    let mut has_points = false;
    for &[x, y, z] in &tin.vertices {
        geom.push_world_point([x, y, z], origin, color, &mut has_points);
    }
    geom
}

/// Resolution strategy when importing a `.dgn` whose group name already exists in Layer Tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DgnGroupConflictMode {
    Merge,
    SeparateCustom,
}

/// Modal state for selecting layers to import from a MineScape / Mincom `.dgn` file.
#[derive(Debug, Clone)]
pub struct DgnImportModalState {
    pub path: PathBuf,
    pub summary: DgnFileSummary,
    pub selected: Vec<bool>,
    pub import_as_boundary: bool,
    /// Optional target CAD group to merge selected layers into (`None` = file name as group).
    pub target_group: Option<String>,
    /// Existing CAD group name that collides with this `.dgn` import (if any).
    pub conflicting_group: Option<String>,
    /// Conflict resolution mode when `conflicting_group` is `Some(_)`.
    pub conflict_mode: DgnGroupConflictMode,
    /// Custom group name used when `conflict_mode == DgnGroupConflictMode::SeparateCustom`.
    pub custom_group_name: String,
}

/// Tree domain for group creation/renaming modals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupDomain {
    Cad,
    Surface,
}

/// Action mode for the Layer Tree group name dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupDialogMode {
    Create {
        domain: GroupDomain,
    },
    Rename {
        domain: GroupDomain,
        old_name: String,
    },
    CreateLayer {
        group_name: String,
    },
}

/// Modal state for creating or renaming a group in the Layer Tree.
#[derive(Debug, Clone)]
pub struct GroupDialogState {
    pub mode: GroupDialogMode,
    pub input_name: String,
    pub error: Option<String>,
}

/// Action mode for moving or copying a layer to another group in the Layer Tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerTransferMode {
    Move,
    Copy,
}

/// Scope of items targeted by the Layer Transfer (Move / Copy) modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerTransferTargetKind {
    Layers,
    Groups,
}

/// Modal state for moving or copying one or more CAD layers, Surfaces, or Groups to another group.
#[derive(Debug, Clone)]
pub struct LayerTransferDialogState {
    pub domain: GroupDomain,
    pub mode: LayerTransferMode,
    pub target_kind: LayerTransferTargetKind,
    /// Primary layer ID (or group name for `Groups`), kept for single-item compatibility.
    pub layer_id: String,
    /// All targeted layer IDs (when `Layers`) or group names (when `Groups`).
    pub item_ids: Vec<String>,
    pub layer_name: String,
    pub source_group: String,
    pub available_groups: Vec<String>,
    pub selected_group: String,
    pub create_new_group: bool,
    pub new_group_name: String,
    pub error: Option<String>,
}

/// Source input for the baked "Convert to TIN / Import Surface (.hvxsfc)" dialog.
#[derive(Debug, Clone)]
pub enum BuildSurfaceDialogSource {
    CadLayer {
        cad_layer_id: String,
        source_layer_name: String,
    },
    ExternalFile {
        path: PathBuf,
    },
}

/// Crop polygon source mode for the baked "Convert to TIN / Import Surface (.hvxsfc)" dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildSurfaceCropMode {
    #[default]
    OwnPolygon,
    BoundaryLayer,
    PickedInViewport,
}

/// Inclusion role for a manually picked crop polygon in the Build TIN dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CropPolygonRole {
    #[default]
    Inclusive,
    Exclusive,
}

/// A manually picked crop polygon in the Build TIN dialog with its inclusion/exclusion role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedCropPolygon {
    pub layer_id: String,
    pub feature_id: u32,
    pub role: CropPolygonRole,
}

/// Modal state for baking a TIN surface (from a CAD layer or external file) into a `.hvxsfc` surface group.
#[derive(Debug, Clone)]
pub struct BuildTinDialogState {
    pub source: BuildSurfaceDialogSource,
    pub selected_group: String,
    pub create_new_group: bool,
    pub new_group_name: String,
    pub surface_name: String,
    pub conflict_policy: SurfaceConflictPolicy,
    pub solid_color: [f32; 4],
    pub trim_max_edge_enabled: bool,
    pub trim_max_edge_length_m: f64,
    pub trim_preserve_breaklines: bool,
    pub trim_boundary_only: bool,
    pub crop_enabled: bool,
    pub crop_mode: BuildSurfaceCropMode,
    pub crop_boundary_layer_id: Option<String>,
    /// `None` = all polygons in the selected boundary layer; `Some(fid)` = specific polygon feature.
    pub crop_feature_id: Option<u32>,
    pub crop_picked_polygons: Vec<PickedCropPolygon>,
    pub preview_enabled: bool,
    pub preview_wireframe: bool,
    pub error: Option<String>,
}

/// Live preview computation status for the active `build_tin_dialog`.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum BuildTinPreviewStatus {
    #[default]
    Idle,
    Computing,
    Ready {
        triangle_count: usize,
        vertex_count: usize,
        area_2d_m2: f64,
        base_triangle_count: usize,
        elapsed_ms: f64,
    },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BuildTinPreviewKey {
    trim_max_edge_enabled: bool,
    trim_max_edge_length_bits: u64,
    trim_preserve_breaklines: bool,
    trim_boundary_only: bool,
    crop_enabled: bool,
    crop_mode: BuildSurfaceCropMode,
    crop_boundary_layer_id: Option<String>,
    crop_feature_id: Option<u32>,
    crop_picked_polygons: Vec<PickedCropPolygon>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BuildTinCropCacheKey {
    crop_enabled: bool,
    crop_mode: BuildSurfaceCropMode,
    crop_boundary_layer_id: Option<String>,
    crop_feature_id: Option<u32>,
    crop_picked_polygons: Vec<(String, u32)>,
}

impl BuildTinPreviewKey {
    fn crop_cache_key(&self) -> BuildTinCropCacheKey {
        BuildTinCropCacheKey {
            crop_enabled: self.crop_enabled,
            crop_mode: self.crop_mode,
            crop_boundary_layer_id: self.crop_boundary_layer_id.clone(),
            crop_feature_id: self.crop_feature_id,
            crop_picked_polygons: self
                .crop_picked_polygons
                .iter()
                .map(|p| (p.layer_id.clone(), p.feature_id))
                .collect(),
        }
    }

    fn from_dialog(dialog: &BuildTinDialogState) -> Self {
        let (trim_len_bits, trim_preserve, trim_boundary_only) = if dialog.trim_max_edge_enabled {
            (
                dialog.trim_max_edge_length_m.to_bits(),
                dialog.trim_preserve_breaklines,
                dialog.trim_boundary_only,
            )
        } else {
            (0, false, false)
        };
        let (crop_mode, crop_bnd_id, crop_feat_id, crop_picked) = if dialog.crop_enabled {
            (
                dialog.crop_mode,
                dialog.crop_boundary_layer_id.clone(),
                dialog.crop_feature_id,
                dialog.crop_picked_polygons.clone(),
            )
        } else {
            (BuildSurfaceCropMode::OwnPolygon, None, None, Vec::new())
        };
        Self {
            trim_max_edge_enabled: dialog.trim_max_edge_enabled,
            trim_max_edge_length_bits: trim_len_bits,
            trim_preserve_breaklines: trim_preserve,
            trim_boundary_only,
            crop_enabled: dialog.crop_enabled,
            crop_mode,
            crop_boundary_layer_id: crop_bnd_id,
            crop_feature_id: crop_feat_id,
            crop_picked_polygons: crop_picked,
        }
    }

    fn differs_only_in_trim_length(&self, other: &Self) -> bool {
        self.trim_max_edge_enabled
            && other.trim_max_edge_enabled
            && self.trim_max_edge_length_bits != other.trim_max_edge_length_bits
            && self.trim_preserve_breaklines == other.trim_preserve_breaklines
            && self.trim_boundary_only == other.trim_boundary_only
            && self.crop_enabled == other.crop_enabled
            && self.crop_mode == other.crop_mode
            && self.crop_boundary_layer_id == other.crop_boundary_layer_id
            && self.crop_feature_id == other.crop_feature_id
            && self.crop_picked_polygons == other.crop_picked_polygons
    }
}

struct BuildTinPreviewReadyPayload {
    chunks: Vec<SpatialChunk>,
    wireframe: LineGeometry,
    used_origin: [f64; 3],
    aabb: Aabb3,
    triangle_count: usize,
    vertex_count: usize,
    area_2d_m2: f64,
}

struct BuildTinPreviewJobOutput {
    generation: u64,
    base_tin: Option<Arc<TinMesh>>,
    base_crop_key: Option<BuildTinCropCacheKey>,
    base_triangle_count: usize,
    result: Result<BuildTinPreviewReadyPayload, String>,
    elapsed_ms: f64,
}

/// Cached base TIN and non-blocking background worker state for the Build TIN live 3D preview.
#[derive(Default)]
pub struct BuildTinPreviewState {
    base_tin: Option<Arc<TinMesh>>,
    base_crop_key: Option<BuildTinCropCacheKey>,
    base_triangle_count: usize,
    last_key: Option<BuildTinPreviewKey>,
    pending_key: Option<BuildTinPreviewKey>,
    pending_since: Option<Instant>,
    generation: u64,
    in_flight: Option<std::sync::mpsc::Receiver<BuildTinPreviewJobOutput>>,
    pub status: BuildTinPreviewStatus,
    last_color: Option<[f32; 4]>,
    last_wireframe: Option<bool>,
    last_hidden_for_pick: bool,
}

impl BuildTinPreviewState {
    /// Returns `true` when the base TIN triangulation is cached in memory.
    #[inline]
    pub fn has_cached_base_tin(&self) -> bool {
        self.base_tin.is_some()
    }

    /// Returns `true` when a preview rebuild is debouncing or running in background.
    #[inline]
    pub fn has_pending_work(&self) -> bool {
        self.in_flight.is_some() || self.pending_since.is_some()
    }
}

/// Modal state for choosing or creating a target `.hvxgrp` CAD group when importing `.dxf` file(s).
#[derive(Debug, Clone)]
pub struct DxfImportGroupDialogState {
    pub paths: Vec<PathBuf>,
    pub selected_group: String,
    pub create_new_group: bool,
    pub new_group_name: String,
    /// Top default option: merge all DXF entities into a single layer inside `.hvxgrp`.
    pub merge_into_single_layer: bool,
    /// Editable name when `merge_into_single_layer` is `true` (defaults to DXF filename stem).
    pub single_layer_name: String,
    /// Per-layer inventory extracted from the DXF file (for separate-layer selection).
    pub dxf_layers: Vec<DxfLayerSummary>,
    /// Selection flags synchronized 1:1 with `dxf_layers`.
    pub selected_dxf_layers: Vec<bool>,
    /// Cached parsed DXF data to avoid double-parsing on confirm.
    pub parsed_raw: Option<RawImportData>,
    /// Conflict policy when target layer name already exists in the `.hvxgrp` container.
    pub conflict_policy: LayerConflictPolicy,
    pub error: Option<String>,
}

/// Active tab inside the `File → Project Settings...` modal dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectSettingsTab {
    #[default]
    ProjectInfo,
    Units,
    MiningDefaults,
    Export,
    GpsCalibration,
}

/// Modal dialog state for editing project-level settings (`File → Project Settings...`).
#[derive(Debug, Clone)]
pub struct ProjectSettingsDialogState {
    pub active_tab: ProjectSettingsTab,
    pub draft_name: String,
    pub draft_crs: CrsInfo,
    pub draft_epsg_text: String,
    pub draft_origin: [f64; 3],
    pub draft_has_origin: bool,
    pub draft_settings: ProjectSettings,
    pub apply_defaults_to_current: bool,
    pub error: Option<String>,
}

/// Modal state asking the user whether to initialize an uninitialized folder as a Havex project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitProjectModalState {
    pub folder: PathBuf,
}

/// Modal state for importing/copying an `[External]` asset into `designs/` or `imports/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoptAssetModalState {
    pub target: ExternalTargetRef,
    pub source_path: PathBuf,
    pub target_folder: AdoptTargetFolder,
    pub subfolder: String,
    pub file_name: String,
    pub error: Option<String>,
}

/// Modal state requiring explicit confirmation before unlocking an `[External]` asset for in-place edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockExternalModalState {
    pub target: ExternalTargetRef,
    pub display_name: String,
    pub abs_path: PathBuf,
}

/// Modal state confirming conversion of a project-internal `.dgn` file into `.hvxgrp` and deleting the old `.dgn`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertDgnToHvxgrpModalState {
    pub dgn_path: PathBuf,
    pub hvxgrp_path: PathBuf,
}

/// Modal state shown when saving to a Read-Only `[External]` asset is blocked (`IoError::ReadOnlyExternalAsset`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlySaveModalState {
    pub layer_id: Option<String>,
    pub path: PathBuf,
    pub pending_bytes: Vec<u8>,
    pub message: String,
}

/// Modal state shown when disk fingerprint mismatch triggers `IoError::ExternalModificationConflict`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DgnConflictModalState {
    pub layer_id: Option<String>,
    pub path: PathBuf,
    pub pending_bytes: Vec<u8>,
    pub message: String,
}

/// Target item awaiting destructive deletion confirmation on disk (internal `.hvxgrp` / `.hvxsfc` only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteConfirmTarget {
    CadGroup {
        group_name: String,
        file_path: Option<PathBuf>,
        layer_count: usize,
    },
    CadLayer {
        boundary_id: String,
        layer_name: String,
        file_path: PathBuf,
    },
    SurfaceGroup {
        group_name: String,
        file_path: Option<PathBuf>,
        surface_count: usize,
    },
    Surface {
        surface_id: String,
        surface_name: String,
        file_path: PathBuf,
    },
    /// Homogeneous bulk deletion of multiple same-kind Layer Tree items.
    Batch {
        kind: SelectedTreeItemKind,
        disk_items: Vec<DeleteConfirmTarget>,
        memory_items: Vec<SelectedTreeItem>,
    },
}

impl DeleteConfirmTarget {
    fn display_label(&self) -> String {
        match self {
            Self::CadGroup { group_name, .. } | Self::SurfaceGroup { group_name, .. } => {
                group_name.clone()
            }
            Self::CadLayer { layer_name, .. } => layer_name.clone(),
            Self::Surface { surface_name, .. } => surface_name.clone(),
            Self::Batch { kind, .. } => kind.plural_label().to_string(),
        }
    }
}

/// Modal state requiring explicit confirmation before deleting a project container file or entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteConfirmModalState {
    pub target: DeleteConfirmTarget,
}

/// Payload size threshold (8 MB) above which Project Trash restore runs asynchronously in `worker.rs`.
pub const TRASH_ASYNC_THRESHOLD_BYTES: u64 = 8 * 1024 * 1024;

/// Irreversible Project Trash action awaiting explicit confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrashConfirmAction {
    PurgeEntry {
        trash_id: String,
        display_name: String,
        payload_len: u64,
    },
    EmptyTrash {
        item_count: usize,
        total_bytes: u64,
    },
}

/// Modal state requiring explicit confirmation before permanently purging Project Trash items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashConfirmModalState {
    pub action: TrashConfirmAction,
}

/// Default debounce window (milliseconds) for background live-saving of `.havex/project.json`.
pub const DEFAULT_LIVE_SAVE_DEBOUNCE_MS: u64 = 600;

/// Root application state decoupled from `eframe`/`egui` windowing so all core logic is unit-testable.
pub struct AppState {
    pub project_name: String,
    pub project_dir: Option<PathBuf>,
    pub project_mode: ProjectMode,
    pub is_legacy_v1_project: bool,
    pub minescape_description: Option<String>,
    pub project_crs: CrsInfo,
    pub project_origin: Option<[f64; 3]>,
    pub project_settings: ProjectSettings,
    /// External links persisted in `project.json` (strictly `AssetOrigin::External` only).
    pub external_links: Vec<ExternalLinkMeta>,
    /// Live availability status keyed by `ExternalLinkMeta::id`.
    pub external_link_statuses: BTreeMap<String, ExternalLinkStatus>,
    /// Cached physical workspace entries displayed in the Project Explorer panel.
    pub workspace_entries: Vec<ProjectFsEntry>,
    /// Search/filter query for Project Explorer (critical for 1,800+ MineScape `.dgn` files).
    pub project_explorer_search: String,
    /// Selected relative path in Project Explorer for visual highlight.
    pub selected_workspace_path: Option<String>,
    /// Disk fingerprints captured on load/save for 3-layer `.dgn` conflict detection.
    pub loaded_file_fingerprints: BTreeMap<PathBuf, FileFingerprint>,
    pub camera: Camera64,
    pub surfaces: Vec<SurfaceLayerState>,
    pub boundaries: Vec<BoundaryLayerState>,
    /// Explicit ordered CAD group names (supports empty groups created via `New Group`).
    pub cad_groups: Vec<String>,
    /// Explicit ordered Surface group names (supports empty groups created via `New Group`).
    pub surface_groups: Vec<String>,
    pub selected_tree_item: Option<SelectedTreeItem>,
    /// Homogeneous multi-selection in the Layer Tree (all entries share one `SelectedTreeItemKind`).
    pub selected_tree_items: Vec<SelectedTreeItem>,
    /// Anchor item for `Shift+Click` range selection in the Layer Tree.
    pub selection_anchor: Option<SelectedTreeItem>,
    /// Active tab at the bottom of the Layer Tree lower pane (`Properties` vs `Display`).
    pub lower_pane_tab: LowerPaneTab,
    /// Ordered layer IDs (surfaces + boundaries) for viewport display order; index `0` is top-most.
    pub display_order: Vec<String>,
    pub mesh_manager: MeshLayerManager,
    pub line_manager: LineLayerManager,
    pub point_manager: PointLayerManager,
    /// Dedicated GPU point overlay for highlighting vertices of visible elements (`V` toggle).
    pub vertex_manager: PointLayerManager,
    pub interaction_mode: InteractionMode,
    /// Persistent 3D rotation pivot in full `f64` UTM world space (set by `C`, stays fixed during pan).
    pub pivot_world: Option<Vec3>,
    pub show_pivot_axis: bool,
    /// Global master toggle for displaying DXF annotations (`TextKind::Annotation`) in the 3D viewport.
    pub show_annotations: bool,
    /// Non-modal floating `Home › Graphics › Contour` dialog state.
    pub contour_gen: contour_gen::ContourDialogState,
    /// Global toggle (`V` shortcut) to highlight vertices on all visible viewport elements.
    pub show_vertices: bool,
    pub is_orbiting: bool,
    /// Viewport-local drag start `[x, y]` while dragging a `W` Zoom Window rectangle.
    pub zoom_window_start: Option<[f32; 2]>,
    /// Viewport-local drag start `[x, y]` while drawing a rectangular calculation boundary box.
    pub draw_box_start: Option<[f32; 2]>,
    /// Active Shift+drag (add) / Ctrl+drag (remove) marquee state during polygon picking.
    pub pick_box_drag: Option<PickBoxDrag>,
    pub hover_pick: Option<PickResult>,
    pub last_click_pick: Option<PickResult>,
    pub measure_start: Option<Vec3>,
    pub measure_end: Option<Vec3>,
    pub measure_result: Option<Measure3DResult>,
    pub analyse: AnalyseState,
    pub draw: DrawState,
    pub edit: EditSessionState,
    pub element_inspect: ElementInspectState,
    pub selection: SelectionState,
    pub feedback: FeedbackConsoleState,
    pub section: SectionUiState,
    pub batch_section: BatchSectionUiState,
    pub volume: VolumePanelState,
    pub export_havvr: ExportHavvrUiState,
    pub gps_calibration: GpsCalibrationUiState,
    pub last_import_report: Option<DiagnosticReport>,
    pub diagnostics: DiagnosticsUiState,
    pub dgn_import_modal: Option<DgnImportModalState>,
    pub dxf_import_group_dialog: Option<DxfImportGroupDialogState>,
    pub group_dialog: Option<GroupDialogState>,
    pub layer_transfer_dialog: Option<LayerTransferDialogState>,
    pub build_tin_dialog: Option<BuildTinDialogState>,
    pub build_tin_preview: BuildTinPreviewState,
    pub project_settings_dialog: Option<ProjectSettingsDialogState>,
    pub init_project_modal: Option<InitProjectModalState>,
    pub adopt_asset_modal: Option<AdoptAssetModalState>,
    pub unlock_external_modal: Option<UnlockExternalModalState>,
    pub convert_dgn_modal: Option<ConvertDgnToHvxgrpModalState>,
    pub readonly_save_modal: Option<ReadOnlySaveModalState>,
    pub dgn_conflict_modal: Option<DgnConflictModalState>,
    pub delete_confirm_modal: Option<DeleteConfirmModalState>,
    /// Cached listing of `<project_root>/.havex/trash/` displayed in Project Explorer › Trash.
    pub trash_list: TrashListResult,
    /// Irreversible confirmation modal for Delete Permanently / Empty Trash.
    pub trash_confirm_modal: Option<TrashConfirmModalState>,
    pub live_save_dirty: bool,
    live_save_last_change: Option<Instant>,
    pub live_save_debounce_ms: u64,
    live_save_generation: u64,
    live_save_in_flight: Option<(u64, u64)>,
    pending_dxf_import_queue: VecDeque<(PathBuf, String)>,
    pub worker: WorkerManager,
    pub active_job: Option<ActiveJobStatus>,
    pub frame_stats: FrameRenderStats,
    pub fps: f32,
    pub status_message: String,
    pub last_error: Option<String>,
    /// RAM budget for hidden Warm CAD layers before oldest unpinned layers are evicted to Cold.
    pub cad_warm_cache_budget_bytes: usize,
    cad_cache_tick: u64,
    /// RAM budget for hidden Warm `.hvxsfc`-backed surfaces before oldest hidden surfaces are evicted to Cold.
    pub surface_warm_cache_budget_bytes: usize,
    surface_cache_tick: u64,
    pub tree_collapse_generation: u64,
    /// Active top Ribbon tab.
    pub active_ribbon_tab: RibbonTab,
    /// Whether the Ribbon command strip is collapsed to maximize viewport area.
    pub ribbon_collapsed: bool,
    /// Draft name input inside the `Bookmarks` dropdown for saving the current camera view.
    pub bookmark_name_draft: String,
    /// Open 3D CAD viewport tabs (`Home › New › CAD`), each with independent camera & layer visibility.
    pub viewports: Vec<CadViewportState>,
    /// Currently active CAD viewport tab ID (`None` when all CAD tabs are closed).
    pub active_viewport_id: Option<CadViewportId>,
    next_viewport_id: CadViewportId,
    next_layer_seq: u64,
    next_color_idx: usize,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// Construct an empty application state with a valid default `Camera64`.
    pub fn new() -> Self {
        let camera = Camera64::new([0.0, 0.0, 0.0]).unwrap_or_else(|_| Camera64 {
            project_origin: [0.0, 0.0, 0.0],
            target_rtc: glam::DVec3::ZERO,
            distance: 500.0,
            yaw_rad: 0.0,
            pitch_rad: 35.0_f64.to_radians(),
            fov_y_rad: 45.0_f64.to_radians(),
            near: 0.5,
            far: 50_000.0,
            projection: ProjectionMode::Perspective,
        });

        Self {
            project_name: "Untitled Havex Project".to_string(),
            project_dir: None,
            project_mode: ProjectMode::Native,
            is_legacy_v1_project: false,
            minescape_description: None,
            project_crs: CrsInfo::default(),
            project_origin: None,
            project_settings: ProjectSettings::default(),
            external_links: Vec::new(),
            external_link_statuses: BTreeMap::new(),
            workspace_entries: Vec::new(),
            project_explorer_search: String::new(),
            selected_workspace_path: None,
            loaded_file_fingerprints: BTreeMap::new(),
            camera: camera.clone(),
            surfaces: Vec::new(),
            boundaries: Vec::new(),
            cad_groups: Vec::new(),
            surface_groups: Vec::new(),
            selected_tree_item: None,
            selected_tree_items: Vec::new(),
            selection_anchor: None,
            lower_pane_tab: LowerPaneTab::Properties,
            display_order: Vec::new(),
            mesh_manager: MeshLayerManager::new(),
            line_manager: LineLayerManager::new(),
            point_manager: PointLayerManager::new(),
            vertex_manager: PointLayerManager::new(),
            interaction_mode: InteractionMode::Navigate,
            pivot_world: None,
            show_pivot_axis: false,
            show_annotations: false,
            contour_gen: contour_gen::ContourDialogState::default(),
            show_vertices: false,
            is_orbiting: false,
            zoom_window_start: None,
            draw_box_start: None,
            pick_box_drag: None,
            hover_pick: None,
            last_click_pick: None,
            measure_start: None,
            measure_end: None,
            measure_result: None,
            analyse: AnalyseState::default(),
            draw: DrawState::default(),
            edit: EditSessionState::default(),
            element_inspect: ElementInspectState::default(),
            selection: SelectionState::default(),
            feedback: FeedbackConsoleState::new(
                "Ready — Import DXF, DGN, CSV, .dat, or Open project folder.".to_string(),
            ),
            section: SectionUiState::default(),
            batch_section: BatchSectionUiState::default(),
            volume: VolumePanelState::default(),
            export_havvr: ExportHavvrUiState::default(),
            gps_calibration: GpsCalibrationUiState::load_default(),
            last_import_report: None,
            diagnostics: DiagnosticsUiState::default(),
            dgn_import_modal: None,
            dxf_import_group_dialog: None,
            group_dialog: None,
            layer_transfer_dialog: None,
            build_tin_dialog: None,
            build_tin_preview: BuildTinPreviewState::default(),
            project_settings_dialog: None,
            init_project_modal: None,
            adopt_asset_modal: None,
            unlock_external_modal: None,
            convert_dgn_modal: None,
            readonly_save_modal: None,
            dgn_conflict_modal: None,
            delete_confirm_modal: None,
            trash_list: TrashListResult::default(),
            trash_confirm_modal: None,
            live_save_dirty: false,
            live_save_last_change: None,
            live_save_debounce_ms: DEFAULT_LIVE_SAVE_DEBOUNCE_MS,
            live_save_generation: 0,
            live_save_in_flight: None,
            pending_dxf_import_queue: VecDeque::new(),
            worker: WorkerManager::new(),
            active_job: None,
            frame_stats: FrameRenderStats::default(),
            fps: 0.0,
            status_message: "Ready — Import DXF, DGN, CSV, .dat, or Open project folder."
                .to_string(),
            last_error: None,
            cad_warm_cache_budget_bytes: DEFAULT_CAD_WARM_CACHE_BUDGET_BYTES,
            cad_cache_tick: 0,
            surface_warm_cache_budget_bytes: DEFAULT_SURFACE_WARM_CACHE_BUDGET_BYTES,
            surface_cache_tick: 0,
            tree_collapse_generation: 0,
            active_ribbon_tab: RibbonTab::Home,
            ribbon_collapsed: false,
            bookmark_name_draft: String::new(),
            viewports: vec![CadViewportState::new(
                DEFAULT_CAD_VIEWPORT_ID,
                "CAD 1",
                camera.clone(),
            )],
            active_viewport_id: Some(DEFAULT_CAD_VIEWPORT_ID),
            next_viewport_id: DEFAULT_CAD_VIEWPORT_ID + 1,
            next_layer_seq: 1,
            next_color_idx: 0,
        }
    }

    /// Total number of annotation items (`TextKind::Annotation`) across all loaded layers.
    pub fn total_annotation_count(&self) -> usize {
        self.boundaries
            .iter()
            .map(BoundaryLayerState::annotation_count)
            .sum::<usize>()
    }

    /// Total number of plain CAD `TEXT` items (`TextKind::Text`) across all loaded layers.
    pub fn total_plain_text_count(&self) -> usize {
        self.boundaries
            .iter()
            .map(BoundaryLayerState::plain_text_count)
            .sum::<usize>()
    }

    fn alloc_layer_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}_{:03}", self.next_layer_seq);
        self.next_layer_seq += 1;
        id
    }

    fn next_palette_color(&mut self) -> [f32; 4] {
        let color = LAYER_PALETTE[self.next_color_idx % LAYER_PALETTE.len()];
        self.next_color_idx += 1;
        color
    }

    fn ensure_project_origin(&mut self, aabb: Aabb3) -> Result<[f64; 3], AppError> {
        if let Some(origin) = self.project_origin {
            return Ok(origin);
        }
        let origin = compute_project_origin(aabb);
        self.project_origin = Some(origin);
        self.camera.set_project_origin(origin)?;
        let _ = self.camera.fit_to_bounds(aabb, 16.0 / 9.0);
        Ok(origin)
    }

    /// Quick-import a DXF, CSV, or `.dat` file directly as a TIN surface layer.
    pub fn import_surface_file(&mut self, path: &Path) -> Result<String, AppError> {
        let (raw, mut report) = load_raw_file(path)?;
        let sanitize_cfg = SanitizeConfig::default();
        let sanitized = sanitize_raw_data(&raw, &sanitize_cfg, &mut report)?;

        let tin = if !sanitized.mesh.triangles.is_empty() {
            TinMesh::from_raw_mesh(
                &sanitized.mesh,
                sanitize_cfg.snap_tolerance,
                sanitize_cfg.min_triangle_area,
            )?
        } else if sanitized.vertices.len() >= 3 {
            build_cdt(
                &sanitized.vertices,
                &sanitized.breaklines,
                sanitize_cfg.min_triangle_area,
            )?
        } else {
            return Err(AppError::NoGeometryInFile(path.display().to_string()));
        };

        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Surface")
            .to_string();

        let warnings = report.warning_count();
        let hard_warnings = report.hard_warning_count();
        let sha = compute_file_sha256(path).ok();
        let now_unix = current_unix_timestamp();

        let id = self.add_surface_tin(name.clone(), tin, Some(path.to_path_buf()))?;
        let text_count = raw.texts.len();
        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == id) {
            surf.show_annotations = false;
            surf.diagnostics_warnings = warnings;
            surf.diagnostics_hard_warnings = hard_warnings;
            surf.audit_recipe = Some(LayerAuditRecipe {
                source_path: Some(path.display().to_string()),
                source_sha256: sha.clone(),
                imported_at_unix: Some(now_unix),
                sanitize: Some(SanitizeRecipe {
                    source_path: path.display().to_string(),
                    source_sha256: sha,
                    imported_at_unix: now_unix,
                    config: sanitize_cfg,
                }),
                ..LayerAuditRecipe::default()
            });
        }
        self.last_import_report = Some(report);

        self.status_message = if text_count > 0 {
            format!(
                "Imported surface '{name}' ({text_count} text labels, warnings: {warnings}, hard warnings: {hard_warnings})"
            )
        } else {
            format!(
                "Imported surface '{name}' (warnings: {warnings}, hard warnings: {hard_warnings})"
            )
        };
        self.last_error = None;
        Ok(id)
    }

    /// Quick-import closed boundary polygons from a DXF, CSV, or `.dat` file.
    pub fn import_boundary_file(&mut self, path: &Path) -> Result<String, AppError> {
        let (raw, report) = load_raw_file(path)?;
        let features =
            extract_boundary_features_with_mode(&raw, None, 0.001, BoundaryHoleMode::Independent)?;
        if features.is_empty() {
            return Err(AppError::NoBoundariesInFile(path.display().to_string()));
        }

        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Boundary")
            .to_string();

        let sha = compute_file_sha256(path).ok();
        let now_unix = current_unix_timestamp();
        let id = self.add_boundary_features(name.clone(), features, Some(path.to_path_buf()))?;
        let text_count = raw.texts.len();
        if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == id) {
            bnd.texts = raw.texts;
            bnd.show_texts = bnd.plain_text_count() > 0;
            bnd.show_annotations = false;
            bnd.audit_recipe = Some(LayerAuditRecipe {
                source_path: Some(path.display().to_string()),
                source_sha256: sha,
                imported_at_unix: Some(now_unix),
                ..LayerAuditRecipe::default()
            });
        }
        self.last_import_report = Some(report);
        self.status_message = if text_count > 0 {
            format!("Imported boundary layer '{name}' ({text_count} text labels)")
        } else {
            format!("Imported boundary layer '{name}'")
        };
        self.last_error = None;
        Ok(id)
    }

    /// Inspect a MineScape `.dgn` file and open the layer-selection modal.
    pub fn open_dgn_import_dialog(
        &mut self,
        path: PathBuf,
        import_as_boundary: bool,
    ) -> Result<(), AppError> {
        self.open_dgn_import_dialog_for_group(path, import_as_boundary, None)
    }

    /// Inspect a MineScape `.dgn` file and open the layer-selection modal, optionally
    /// targeting an existing CAD group to merge selected layers into.
    pub fn open_dgn_import_dialog_for_group(
        &mut self,
        path: PathBuf,
        import_as_boundary: bool,
        target_group: Option<String>,
    ) -> Result<(), AppError> {
        let summary = inspect_dgn_file(&path)?;
        if summary.layers.is_empty() {
            return Err(AppError::NoGeometryInFile(path.display().to_string()));
        }
        let selected = summary
            .layers
            .iter()
            .map(|l| {
                if import_as_boundary {
                    l.polygon_count > 0 || l.line_count > 0
                } else {
                    l.total_entities() > 0
                }
            })
            .collect();
        let count = summary.layers.len();
        let (conflicting_group, custom_group_name) = if target_group.is_none() {
            let file_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("design.dgn");
            let file_stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(file_name);
            let existing = self.find_conflicting_cad_group(file_name, file_stem);
            let suggested = self.suggest_unique_cad_group_name(file_stem);
            (existing, suggested)
        } else {
            (None, String::new())
        };
        let status_msg = if let Some(ref conflict) = conflicting_group {
            format!(
                "Loaded .dgn inventory ({count} layer(s)). Group '{conflict}' already exists — choose Merge or Custom Name."
            )
        } else {
            format!("Loaded .dgn inventory ({count} layer(s)). Select layers to import.")
        };
        self.dgn_import_modal = Some(DgnImportModalState {
            path,
            summary,
            selected,
            import_as_boundary,
            target_group,
            conflicting_group,
            conflict_mode: DgnGroupConflictMode::Merge,
            custom_group_name,
        });
        self.status_message = status_msg;
        self.last_error = None;
        Ok(())
    }

    /// Import one or more named layers from a MineScape `.dgn` file as surfaces or boundaries.
    pub fn import_dgn_layers(
        &mut self,
        path: &Path,
        layer_names: &[String],
        import_as_boundary: bool,
    ) -> Result<usize, AppError> {
        if layer_names.is_empty() {
            return Err(AppError::InvalidParameter(
                "select at least one .dgn layer to import".to_string(),
            ));
        }

        let sha = compute_file_sha256(path).ok();
        let now_unix = current_unix_timestamp();
        let sanitize_cfg = SanitizeConfig::default();
        let mut imported = 0usize;
        let mut skipped: Vec<String> = Vec::new();
        let mut last_report: Option<DiagnosticReport> = None;

        for layer_name in layer_names {
            let (raw, mut report) = read_dgn_file(
                path,
                &DgnReadOptions {
                    layer_filter: Some(vec![layer_name.clone()]),
                },
            )?;

            if import_as_boundary {
                let features = extract_boundary_features_with_mode(
                    &raw,
                    None,
                    0.001,
                    BoundaryHoleMode::Independent,
                )?;
                if features.is_empty() {
                    skipped.push(layer_name.clone());
                    continue;
                }
                let bid = self.add_boundary_features(
                    layer_name.clone(),
                    features,
                    Some(path.to_path_buf()),
                )?;
                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == bid) {
                    bnd.texts = raw.texts;
                    bnd.show_texts = bnd.plain_text_count() > 0;
                    bnd.show_annotations = false;
                    bnd.audit_recipe = Some(LayerAuditRecipe {
                        source_path: Some(path.display().to_string()),
                        source_sha256: sha.clone(),
                        imported_at_unix: Some(now_unix),
                        ..LayerAuditRecipe::default()
                    });
                }
                imported += 1;
                last_report = Some(report);
            } else {
                let sanitized = sanitize_raw_data(&raw, &sanitize_cfg, &mut report)?;
                let tin = if !sanitized.mesh.triangles.is_empty() {
                    TinMesh::from_raw_mesh(
                        &sanitized.mesh,
                        sanitize_cfg.snap_tolerance,
                        sanitize_cfg.min_triangle_area,
                    )?
                } else if sanitized.vertices.len() >= 3 {
                    build_cdt(
                        &sanitized.vertices,
                        &sanitized.breaklines,
                        sanitize_cfg.min_triangle_area,
                    )?
                } else {
                    skipped.push(layer_name.clone());
                    continue;
                };

                let warnings = report.warning_count();
                let hard_warnings = report.hard_warning_count();
                let sid =
                    self.add_surface_tin(layer_name.clone(), tin, Some(path.to_path_buf()))?;
                if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == sid) {
                    surf.source_layer_name = Some(layer_name.clone());
                    surf.show_annotations = false;
                    surf.diagnostics_warnings = warnings;
                    surf.diagnostics_hard_warnings = hard_warnings;
                    surf.audit_recipe = Some(LayerAuditRecipe {
                        source_path: Some(path.display().to_string()),
                        source_sha256: sha.clone(),
                        imported_at_unix: Some(now_unix),
                        sanitize: Some(SanitizeRecipe {
                            source_path: path.display().to_string(),
                            source_sha256: sha.clone(),
                            imported_at_unix: now_unix,
                            config: sanitize_cfg.clone(),
                        }),
                        ..LayerAuditRecipe::default()
                    });
                }
                imported += 1;
                last_report = Some(report);
            }
        }

        if let Some(rep) = last_report {
            self.last_import_report = Some(rep);
        }
        if imported == 0 {
            return Err(if import_as_boundary {
                AppError::NoBoundariesInFile(path.display().to_string())
            } else {
                AppError::NoGeometryInFile(path.display().to_string())
            });
        }

        let kind = if import_as_boundary {
            "boundary"
        } else {
            "surface"
        };
        self.status_message = if skipped.is_empty() {
            format!("Imported {imported} .dgn {kind} layer(s).")
        } else {
            format!(
                "Imported {imported} .dgn {kind} layer(s) (skipped {} with insufficient geometry: {}).",
                skipped.len(),
                skipped.join(", ")
            )
        };
        self.last_error = None;
        Ok(imported)
    }

    /// Add an already constructed `TinMesh` to the viewport state and register its GPU chunks.
    pub fn add_surface_tin(
        &mut self,
        name: impl Into<String>,
        tin: TinMesh,
        source_path: Option<PathBuf>,
    ) -> Result<String, AppError> {
        self.add_surface_tin_in_group(name, tin, source_path, None)
    }

    fn add_surface_tin_in_group(
        &mut self,
        name: impl Into<String>,
        tin: TinMesh,
        source_path: Option<PathBuf>,
        group_override: Option<String>,
    ) -> Result<String, AppError> {
        let origin = self.ensure_project_origin(tin.aabb)?;
        let bvh = FlatBvh::build(&tin);
        let id = self.alloc_layer_id("surf");
        let color = self.next_palette_color();

        let chunks = build_spatial_chunks(&tin, None, &ChunkBuildOptions::new(origin))?;
        let color_mode = ColorMode::Solid(color);
        let shading_mode = ShadingMode::Flat;

        self.mesh_manager.upsert_layer(
            id.clone(),
            chunks,
            origin[2],
            true,
            color_mode,
            shading_mode,
        );

        let active_area_2d_m2 = tin.area_2d();
        let cached_aabb = if tin.vertices.is_empty() {
            None
        } else {
            Some(tin.aabb)
        };
        let cached_vertex_count = tin.vertices.len();
        let cached_triangle_count = tin.triangles.len();
        let cached_breakline_count = tin.breakline_edges.len();
        let estimated_ram_bytes = SurfaceLayerState::estimate_tin_ram_bytes(&tin, &bvh);
        self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
        let tick = self.surface_cache_tick;

        let group_name = group_override.or_else(|| {
            source_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned)
        });
        let source_origin = source_path
            .as_deref()
            .and_then(|p| self.classify_source_origin(p));
        let source_status = source_path
            .as_deref()
            .map_or(ExternalLinkStatus::Available, |p| {
                if p.exists() {
                    ExternalLinkStatus::Available
                } else {
                    ExternalLinkStatus::Missing
                }
            });
        if let Some(ref p) = source_path {
            self.track_loaded_file_fingerprint(p);
        }
        let surface_name = name.into();
        if let Some(ref origin) = source_origin {
            let link_name = source_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or(&surface_name);
            self.register_external_link_if_needed(origin, link_name, None);
        }
        let entry = SurfaceLayerState {
            id: id.clone(),
            name: surface_name,
            source_path,
            source_layer_name: None,
            group_name,
            tin: Some(Arc::new(tin)),
            bvh: Some(Arc::new(bvh)),
            hvxsfc_cold_source: None,
            estimated_ram_bytes,
            last_access_tick: tick,
            cached_aabb,
            cached_vertex_count,
            cached_triangle_count,
            cached_breakline_count,
            active_area_2d_m2,
            visible: true,
            display_visible: true,
            show_mesh: true,
            show_wireframe: false,
            show_breaklines: false,
            show_contours: false,
            show_annotations: false,
            solid_color: color,
            wireframe_color: [0.12, 0.14, 0.18, 0.85],
            breakline_color: [0.98, 0.32, 0.20, 1.0],
            contour_major_color: [0.98, 0.82, 0.24, 1.0],
            contour_minor_color: [0.85, 0.88, 0.92, 0.65],
            color_choice: SurfaceColorChoice::Solid,
            shading_mode,
            contour_interval: 5.0,
            contour_major_interval: 25.0,
            contours_built_for: None,
            wireframe_built: false,
            breaklines_built: false,
            overdig_tolerance_m: 0.15,
            overdig_max_abs_dev_m: 2.0,
            overdig_design_layer_id: None,
            overdig_computed_for: None,
            diagnostics_warnings: 0,
            diagnostics_hard_warnings: 0,
            audit_recipe: None,
            source_origin,
            source_status,
        };

        let resolved_group = entry.resolved_group_name();
        self.surfaces.push(entry);
        self.ensure_surface_group(&resolved_group);
        self.sync_display_order();
        Ok(id)
    }

    /// Add extracted boundary features as a displayable/croppable boundary layer.
    pub fn add_boundary_features(
        &mut self,
        name: impl Into<String>,
        features: Vec<BoundaryFeature>,
        source_path: Option<PathBuf>,
    ) -> Result<String, AppError> {
        if features.is_empty() {
            return Err(AppError::InvalidParameter(
                "boundary layer requires at least one feature".to_string(),
            ));
        }
        let elev_z = self
            .surfaces
            .first()
            .and_then(|s| s.bounds_aabb())
            .map_or(0.0, |aabb| aabb.max.z + 0.25);
        let mut union_aabb = features[0].aabb_3d(elev_z);
        for feat in &features[1..] {
            union_aabb.expand_aabb(feat.aabb_3d(elev_z));
        }

        let origin = self.ensure_project_origin(union_aabb)?;
        let id = self.alloc_layer_id("bnd");
        let color = [0.98, 0.68, 0.12, 1.0];
        let geom = build_boundary_lines(&features, origin, elev_z, color);
        self.line_manager
            .upsert_overlay(id.clone(), LineKind::Boundary, geom, true);

        let file_group_name = source_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .map(ToOwned::to_owned);
        self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
        let tick = self.cad_cache_tick;
        let est_bytes = estimate_cad_layer_ram_bytes(None, &features, &[]);
        let resolved_group = file_group_name
            .clone()
            .unwrap_or_else(|| "Imported Layers".to_string());
        let source_origin = source_path
            .as_deref()
            .and_then(|p| self.classify_source_origin(p));
        let source_status = source_path
            .as_deref()
            .map_or(ExternalLinkStatus::Available, |p| {
                if p.exists() {
                    ExternalLinkStatus::Available
                } else {
                    ExternalLinkStatus::Missing
                }
            });
        if let Some(ref p) = source_path {
            self.track_loaded_file_fingerprint(p);
        }
        let bnd_name = name.into();
        if let Some(ref origin) = source_origin {
            let link_name = source_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or(&bnd_name);
            self.register_external_link_if_needed(origin, link_name, None);
        }
        self.boundaries.push(BoundaryLayerState {
            id: id.clone(),
            name: bnd_name,
            source_path,
            file_group_name,
            features,
            raw_data: None,
            cold_source: None,
            hvxgrp_cold_source: None,
            estimated_ram_bytes: est_bytes,
            last_access_tick: tick,
            bounds_aabb: Some(union_aabb),
            built_surface_id: None,
            visible: true,
            display_visible: true,
            color,
            line_width_px: DEFAULT_LINE_WIDTH_PX,
            linetype: LineTypePattern::Solid,
            use_entity_styles: true,
            elevation_z: elev_z,
            show_texts: false,
            show_annotations: false,
            texts: Vec::new(),
            audit_recipe: None,
            source_origin,
            source_status,
        });
        self.ensure_cad_group(&resolved_group);
        self.sync_display_order();
        Ok(id)
    }

    /// Register a single CAD sub-layer (points, strings, 3DFACE, texts, and extracted closed polygons)
    /// into Group 1 (`CAD Layers`) and upload its 3D vector overlay to `LineLayerManager`.
    pub fn add_cad_layer(
        &mut self,
        file_group_name: impl Into<String>,
        layer_name: impl Into<String>,
        mut raw_data: RawImportData,
        features: Vec<BoundaryFeature>,
        source_path: Option<PathBuf>,
        audit_recipe: Option<LayerAuditRecipe>,
    ) -> Result<String, AppError> {
        let elev_z = self
            .surfaces
            .first()
            .and_then(|s| s.bounds_aabb())
            .map_or(0.0, |aabb| aabb.max.z + 0.25);

        let mut union_aabb = compute_raw_data_aabb(&raw_data);
        for feat in &features {
            let b = feat.aabb_3d(elev_z);
            union_aabb = Some(match union_aabb {
                None => b,
                Some(mut cur) => {
                    cur.expand_aabb(b);
                    cur
                }
            });
        }

        if let Some(bb) = union_aabb {
            self.ensure_project_origin(bb)?;
        }

        let id = self.alloc_layer_id("cad");
        let layer_name_str = layer_name.into();
        let dxf_layer_style = raw_data
            .layer_styles
            .get(&layer_name_str)
            .or_else(|| raw_data.layer_styles.values().next());
        let first_entity_color = raw_data
            .polyline_styles
            .iter()
            .find_map(|s| s.as_ref().and_then(|e| e.color))
            .or_else(|| {
                raw_data
                    .mesh_triangle_colors
                    .iter()
                    .copied()
                    .flatten()
                    .next()
            })
            .or_else(|| raw_data.point_colors.iter().copied().flatten().next());
        let color = dxf_layer_style
            .and_then(|s| s.color)
            .or(first_entity_color)
            .unwrap_or_else(|| self.next_palette_color());
        let line_width_px = dxf_layer_style
            .and_then(|s| s.lineweight_mm)
            .map(lineweight_mm_to_px)
            .unwrap_or(DEFAULT_LINE_WIDTH_PX);
        let linetype = dxf_layer_style
            .map(|s| s.linetype.clone())
            .unwrap_or(LineTypePattern::Solid);
        // Move texts out of raw_data instead of cloning to avoid duplicating text memory.
        let texts = std::mem::take(&mut raw_data.texts);
        let show_texts = texts.iter().any(|t| !t.is_annotation());
        let show_annotations = false;
        self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
        let tick = self.cad_cache_tick;
        let est_bytes = estimate_cad_layer_ram_bytes(Some(&raw_data), &features, &texts);
        let source_origin = source_path
            .as_deref()
            .and_then(|p| self.classify_source_origin(p));
        let source_status = source_path
            .as_deref()
            .map_or(ExternalLinkStatus::Available, |p| {
                if p.exists() {
                    ExternalLinkStatus::Available
                } else {
                    ExternalLinkStatus::Missing
                }
            });
        if let Some(ref p) = source_path {
            self.track_loaded_file_fingerprint(p);
        }
        if let Some(ref origin) = source_origin {
            let link_name = source_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or(&layer_name_str);
            let sha = audit_recipe.as_ref().and_then(|r| r.source_sha256.clone());
            self.register_external_link_if_needed(origin, link_name, sha);
        }

        let bnd = BoundaryLayerState {
            id: id.clone(),
            name: layer_name_str,
            source_path,
            file_group_name: Some(file_group_name.into()),
            features,
            raw_data: Some(raw_data),
            cold_source: None,
            hvxgrp_cold_source: None,
            estimated_ram_bytes: est_bytes,
            last_access_tick: tick,
            bounds_aabb: union_aabb,
            built_surface_id: None,
            visible: false,
            display_visible: true,
            color,
            line_width_px,
            linetype,
            use_entity_styles: true,
            elevation_z: elev_z,
            show_texts,
            show_annotations,
            texts,
            audit_recipe,
            source_origin,
            source_status,
        };
        let resolved_group = bnd.resolved_file_group();
        self.boundaries.push(bnd);
        self.ensure_cad_group(&resolved_group);
        self.sync_display_order();
        Ok(id)
    }

    /// Synchronously import a DXF / CSV / `.dat` file into Group 1 (`CAD Layers`), split per CAD layer.
    pub fn import_cad_file(&mut self, path: &Path) -> Result<Vec<String>, AppError> {
        self.import_cad_file_into_group(path, None)
    }

    /// Synchronously import a DXF / CSV / `.dat` file into a specific CAD group (or the file name
    /// when `target_group` is `None`).
    pub fn import_cad_file_into_group(
        &mut self,
        path: &Path,
        target_group: Option<&str>,
    ) -> Result<Vec<String>, AppError> {
        let (raw, report) = load_raw_file(path)?;
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("CAD File")
            .to_string();
        let group_name = target_group
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| file_name.clone());
        let fallback_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Layer")
            .to_string();
        let split = split_raw_data_by_layer(raw, &fallback_name);
        if split.is_empty() {
            return Err(AppError::NoGeometryInFile(path.display().to_string()));
        }

        let sha = compute_file_sha256(path).ok();
        let now_unix = current_unix_timestamp();
        let mut ids = Vec::with_capacity(split.len());
        for (layer_name, layer_raw) in split {
            let features = extract_boundary_features_with_mode(
                &layer_raw,
                None,
                0.001,
                BoundaryHoleMode::Independent,
            )
            .unwrap_or_default();
            let recipe = Some(LayerAuditRecipe {
                source_path: Some(path.display().to_string()),
                source_sha256: sha.clone(),
                imported_at_unix: Some(now_unix),
                ..LayerAuditRecipe::default()
            });
            let id = self.add_cad_layer(
                group_name.clone(),
                layer_name,
                layer_raw,
                features,
                Some(path.to_path_buf()),
                recipe,
            )?;
            ids.push(id);
        }

        if let Some(first_id) = ids.first() {
            self.selected_tree_item = Some(SelectedTreeItem::CadLayer(first_id.clone()));
        }
        self.last_import_report = Some(report);
        self.status_message = format!(
            "Imported '{}' into group '{}' ({} CAD layer(s)).",
            file_name,
            group_name,
            ids.len()
        );
        self.last_error = None;
        Ok(ids)
    }

    /// Import selected layers from a MineScape `.dgn` file directly into Group 1 (`CAD Layers`),
    /// using the `.dgn` file name as the CAD group.
    pub fn import_dgn_cad_layers(
        &mut self,
        path: &Path,
        layer_names: &[String],
    ) -> Result<usize, AppError> {
        self.import_dgn_cad_layers_into_group(path, layer_names, None)
    }

    /// Import selected layers from a MineScape `.dgn` file into a specific CAD group (or the `.dgn`
    /// file name when `target_group` is `None`).
    ///
    /// Indexes the `.dgn` file in a single pass. When importing more than
    /// [`DGN_AUTO_COLD_LAYER_THRESHOLD`] layers at once, layers start Cold (`visible = false`,
    /// `raw_data = None`) and are loaded on demand via byte-range reads when toggled visible.
    pub fn import_dgn_cad_layers_into_group(
        &mut self,
        path: &Path,
        layer_names: &[String],
        target_group: Option<&str>,
    ) -> Result<usize, AppError> {
        if layer_names.is_empty() {
            return Err(AppError::InvalidParameter(
                "select at least one .dgn layer to import".to_string(),
            ));
        }

        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("design.dgn")
            .to_string();
        let group_name = target_group
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| file_name.clone());
        self.ensure_cad_group(&group_name);
        let index = index_dgn_file(path)?;
        let by_upper: std::collections::HashMap<String, DgnLayerIndex> = index
            .layers
            .into_iter()
            .map(|l| (l.summary.name.trim().to_ascii_uppercase(), l))
            .collect();

        let sha = compute_file_sha256(path).ok();
        let now_unix = current_unix_timestamp();
        let start_cold = layer_names.len() > DGN_AUTO_COLD_LAYER_THRESHOLD;
        let elev_z = self
            .surfaces
            .first()
            .and_then(|s| s.bounds_aabb())
            .map_or(0.0, |aabb| aabb.max.z + 0.25);

        let mut imported = 0usize;
        let mut first_id: Option<String> = None;
        let mut last_report: Option<DiagnosticReport> = None;

        for layer_name in layer_names {
            let key = layer_name.trim().to_ascii_uppercase();
            let Some(layer_idx) = by_upper.get(&key) else {
                continue;
            };
            let cold = DgnColdSource {
                path: path.to_path_buf(),
                origin: index.origin,
                layer_name: layer_idx.summary.name.clone(),
                records: layer_idx.records.clone(),
                summary: layer_idx.summary.clone(),
                total_record_bytes: layer_idx.total_record_bytes,
            };
            let recipe = Some(LayerAuditRecipe {
                source_path: Some(path.display().to_string()),
                source_sha256: sha.clone(),
                imported_at_unix: Some(now_unix),
                ..LayerAuditRecipe::default()
            });

            if start_cold {
                let id = self.alloc_layer_id("cad");
                let color = self.next_palette_color();
                self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
                let tick = self.cad_cache_tick;
                let source_origin = self.classify_source_origin(path);
                let source_status = if path.exists() {
                    ExternalLinkStatus::Available
                } else {
                    ExternalLinkStatus::Missing
                };
                self.track_loaded_file_fingerprint(path);
                if let Some(ref origin) = source_origin {
                    self.register_external_link_if_needed(origin, &file_name, sha.clone());
                }
                self.boundaries.push(BoundaryLayerState {
                    id: id.clone(),
                    name: cold.layer_name.clone(),
                    source_path: Some(path.to_path_buf()),
                    file_group_name: Some(group_name.clone()),
                    features: Vec::new(),
                    raw_data: None,
                    cold_source: Some(cold),
                    hvxgrp_cold_source: None,
                    estimated_ram_bytes: 0,
                    last_access_tick: tick,
                    bounds_aabb: None,
                    built_surface_id: None,
                    visible: false,
                    display_visible: true,
                    color,
                    line_width_px: DEFAULT_LINE_WIDTH_PX,
                    linetype: LineTypePattern::Solid,
                    use_entity_styles: true,
                    elevation_z: elev_z,
                    show_texts: false,
                    show_annotations: false,
                    texts: Vec::new(),
                    audit_recipe: recipe,
                    source_origin,
                    source_status,
                });
                if first_id.is_none() {
                    first_id = Some(id);
                }
                imported += 1;
            } else {
                let (raw, report) =
                    read_dgn_layer_from_index(path, index.origin, &cold.layer_name, &cold.records)?;
                let features = extract_boundary_features_with_mode(
                    &raw,
                    None,
                    0.001,
                    BoundaryHoleMode::Independent,
                )
                .unwrap_or_default();
                let id = self.add_cad_layer(
                    group_name.clone(),
                    cold.layer_name.clone(),
                    raw,
                    features,
                    Some(path.to_path_buf()),
                    recipe,
                )?;
                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == id) {
                    bnd.cold_source = Some(cold);
                }
                if first_id.is_none() {
                    first_id = Some(id);
                }
                imported += 1;
                last_report = Some(report);
            }
        }

        if let Some(rep) = last_report {
            self.last_import_report = Some(rep);
        }
        if let Some(fid) = first_id {
            self.selected_tree_item = Some(SelectedTreeItem::CadLayer(fid));
        }
        self.status_message = if start_cold {
            format!(
                "Indexed {imported} .dgn layer(s) into group '{group_name}' as hidden/on-demand (check layers to load)."
            )
        } else {
            format!("Imported {imported} .dgn CAD layer(s) into group '{group_name}'.")
        };
        self.last_error = None;
        Ok(imported)
    }

    /// Hydrate a Cold `.dgn` CAD layer on demand by reading only its byte-range records from disk.
    ///
    /// Returns `Ok(true)` if the layer was hydrated from disk, or `Ok(false)` if already resident.
    pub fn hydrate_cad_layer(&mut self, boundary_id: &str) -> Result<bool, AppError> {
        let idx = self
            .boundaries
            .iter()
            .position(|b| b.id == boundary_id)
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;

        if self.boundaries[idx].raw_data.is_some() {
            self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
            self.boundaries[idx].last_access_tick = self.cad_cache_tick;
            return Ok(false);
        }

        let (raw, maybe_report) = if let Some(cold) = self.boundaries[idx].cold_source.clone() {
            if cold
                .path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("hvxgrp"))
            {
                let fresh_index = inspect_hvxgrp_file(&cold.path)?;
                let entry = find_hvxgrp_entry(&fresh_index, &cold.layer_name)
                    .or_else(|| find_hvxgrp_entry(&fresh_index, &self.boundaries[idx].name))
                    .cloned()
                    .ok_or_else(|| {
                        IoError::InvalidHvxGrp(format!(
                            "layer '{}' not found in '{}'",
                            cold.layer_name,
                            cold.path.display()
                        ))
                    })?;
                let raw = read_hvxgrp_layer_by_name(&cold.path, &fresh_index, &entry.name)?;
                self.boundaries[idx].cold_source = None;
                self.boundaries[idx].hvxgrp_cold_source = Some(HvxGrpColdSource {
                    path: cold.path,
                    index: fresh_index,
                    entry,
                });
                (raw, None)
            } else {
                let (raw, report) = read_dgn_layer_from_index(
                    &cold.path,
                    cold.origin,
                    &cold.layer_name,
                    &cold.records,
                )?;
                (raw, Some(report))
            }
        } else if let Some(hvx_cold) = self.boundaries[idx].hvxgrp_cold_source.clone() {
            let raw = match read_hvxgrp_layer_by_name(
                &hvx_cold.path,
                &hvx_cold.index,
                &hvx_cold.entry.name,
            ) {
                Ok(raw) => raw,
                Err(_) => {
                    // Refresh TOC once in case the `.hvxgrp` container was rewritten on disk.
                    let fresh_index = inspect_hvxgrp_file(&hvx_cold.path)?;
                    let entry = find_hvxgrp_entry(&fresh_index, &hvx_cold.entry.name)
                        .or_else(|| find_hvxgrp_entry(&fresh_index, &self.boundaries[idx].name))
                        .cloned()
                        .ok_or_else(|| {
                            IoError::InvalidHvxGrp(format!(
                                "layer '{}' not found in '{}'",
                                hvx_cold.entry.name,
                                hvx_cold.path.display()
                            ))
                        })?;
                    let raw = read_hvxgrp_layer_by_name(&hvx_cold.path, &fresh_index, &entry.name)?;
                    self.boundaries[idx].hvxgrp_cold_source = Some(HvxGrpColdSource {
                        path: hvx_cold.path,
                        index: fresh_index,
                        entry,
                    });
                    raw
                }
            };
            (raw, None)
        } else {
            return Ok(false);
        };
        let features =
            extract_boundary_features_with_mode(&raw, None, 0.001, BoundaryHoleMode::Independent)
                .unwrap_or_default();

        let elev_z = self.boundaries[idx].elevation_z;
        let mut union_aabb = compute_raw_data_aabb(&raw);
        for feat in &features {
            let b = feat.aabb_3d(elev_z);
            union_aabb = Some(match union_aabb {
                None => b,
                Some(mut cur) => {
                    cur.expand_aabb(b);
                    cur
                }
            });
        }
        if let Some(bb) = union_aabb {
            self.ensure_project_origin(bb)?;
        }

        let first_entity_color = raw
            .polyline_styles
            .iter()
            .find_map(|s| s.as_ref().and_then(|e| e.color))
            .or_else(|| raw.mesh_triangle_colors.iter().copied().flatten().next())
            .or_else(|| raw.point_colors.iter().copied().flatten().next());
        let texts = raw.texts.clone();
        let show_texts = texts.iter().any(|t| !t.is_annotation());
        let est_bytes = estimate_cad_layer_ram_bytes(Some(&raw), &features, &texts);

        self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
        let tick = self.cad_cache_tick;
        let bnd = &mut self.boundaries[idx];
        if let Some(c) = first_entity_color {
            bnd.color = c;
        }
        bnd.features = features;
        bnd.raw_data = Some(raw);
        bnd.bounds_aabb = union_aabb;
        bnd.texts = texts;
        bnd.show_texts = show_texts;
        bnd.show_annotations = false;
        bnd.estimated_ram_bytes = est_bytes;
        bnd.last_access_tick = tick;
        if let Some(report) = maybe_report {
            self.last_import_report = Some(report);
        }
        Ok(true)
    }

    /// Returns `true` if a CAD/boundary layer is actively referenced by volume/plan-review
    /// calculations, picking, or an active/dirty edit session and therefore must not be evicted to Cold.
    pub fn is_boundary_pinned(&self, boundary_id: &str) -> bool {
        if self.edit.active_layer_id.as_deref() == Some(boundary_id)
            || self.is_layer_edit_dirty(boundary_id)
        {
            return true;
        }
        if self
            .volume
            .cut_fill_boundaries
            .entries
            .iter()
            .chain(self.volume.sr_boundaries.entries.iter())
            .chain(self.volume.overdig_boundaries.entries.iter())
            .chain(self.volume.plan_review_boundaries.entries.iter())
            .any(|e| e.boundary_layer_id == boundary_id)
        {
            return true;
        }
        if self.volume.plan_review.master_block_layer_id.as_deref() == Some(boundary_id) {
            return true;
        }
        match &self.interaction_mode {
            InteractionMode::PickVolumeBoundary { selected, .. }
            | InteractionMode::PickSurfaceCropBoundary { selected } => {
                selected.iter().any(|(bid, _)| bid == boundary_id)
            }
            _ => false,
        }
    }

    /// Evict oldest unpinned hidden Warm CAD layers back to Cold whenever total Warm RAM
    /// exceeds `cad_warm_cache_budget_bytes`. Returns `(evicted_layers, freed_bytes)`.
    pub fn enforce_cad_warm_cache_budget(&mut self) -> (usize, usize) {
        let mut candidates: Vec<(usize, u64, usize)> = self
            .boundaries
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                !b.visible
                    && b.raw_data.is_some()
                    && (b.cold_source.is_some() || b.hvxgrp_cold_source.is_some())
                    && !self.is_boundary_pinned(&b.id)
            })
            .map(|(idx, b)| (idx, b.last_access_tick, b.estimated_ram_bytes))
            .collect();

        let mut warm_total: usize = candidates.iter().map(|&(_, _, bytes)| bytes).sum();
        if warm_total <= self.cad_warm_cache_budget_bytes {
            return (0, 0);
        }

        // Oldest accessed first (LRU).
        candidates.sort_by_key(|&(_, tick, _)| tick);
        let mut evicted = 0usize;
        let mut freed = 0usize;
        for (idx, _, bytes) in candidates {
            if warm_total <= self.cad_warm_cache_budget_bytes {
                break;
            }
            let bnd = &mut self.boundaries[idx];
            bnd.raw_data = None;
            bnd.features = Vec::new();
            bnd.texts = Vec::new();
            bnd.estimated_ram_bytes = 0;
            warm_total = warm_total.saturating_sub(bytes);
            freed = freed.saturating_add(bytes);
            evicted += 1;
        }
        (evicted, freed)
    }

    /// Evict all unpinned hidden Cold-backed CAD layers immediately, regardless of Warm budget.
    pub fn evict_all_hidden_cold_layers(&mut self) -> (usize, usize) {
        let pinned_ids: std::collections::HashSet<String> = self
            .boundaries
            .iter()
            .filter(|b| self.is_boundary_pinned(&b.id))
            .map(|b| b.id.clone())
            .collect();
        let mut evicted = 0usize;
        let mut freed = 0usize;
        for bnd in &mut self.boundaries {
            if !bnd.visible
                && bnd.raw_data.is_some()
                && (bnd.cold_source.is_some() || bnd.hvxgrp_cold_source.is_some())
                && !pinned_ids.contains(&bnd.id)
            {
                freed = freed.saturating_add(bnd.estimated_ram_bytes);
                bnd.raw_data = None;
                bnd.features = Vec::new();
                bnd.texts = Vec::new();
                bnd.estimated_ram_bytes = 0;
                evicted += 1;
            }
        }
        (evicted, freed)
    }

    /// Evict oldest hidden Warm `.hvxsfc`-backed surfaces back to Cold whenever total Warm RAM
    /// exceeds `surface_warm_cache_budget_bytes`. Returns `(evicted_surfaces, freed_bytes)`.
    pub fn enforce_surface_warm_cache_budget(&mut self) -> (usize, usize) {
        let mut candidates: Vec<(usize, u64, usize)> = self
            .surfaces
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.is_displayed() && s.tin.is_some() && s.hvxsfc_cold_source.is_some())
            .map(|(idx, s)| (idx, s.last_access_tick, s.estimated_ram_bytes))
            .collect();

        let mut warm_total: usize = candidates.iter().map(|&(_, _, bytes)| bytes).sum();
        if warm_total <= self.surface_warm_cache_budget_bytes {
            return (0, 0);
        }

        // Oldest accessed first (LRU).
        candidates.sort_by_key(|&(_, tick, _)| tick);
        let mut evicted = 0usize;
        let mut freed = 0usize;
        for (idx, _, bytes) in candidates {
            if warm_total <= self.surface_warm_cache_budget_bytes {
                break;
            }
            let surf_id = {
                let surf = &mut self.surfaces[idx];
                surf.tin = None;
                surf.bvh = None;
                surf.estimated_ram_bytes = 0;
                surf.contours_built_for = None;
                surf.wireframe_built = false;
                surf.breaklines_built = false;
                surf.overdig_computed_for = None;
                surf.id.clone()
            };
            self.mesh_manager.remove_layer(&surf_id);
            self.line_manager.remove_layer_overlays(&surf_id);
            self.vertex_manager
                .remove_layer(&surface_vertex_key(&surf_id));
            warm_total = warm_total.saturating_sub(bytes);
            freed = freed.saturating_add(bytes);
            evicted += 1;
        }
        (evicted, freed)
    }

    /// Hydrate a Cold `.hvxsfc`-backed surface layer on demand, building its `FlatBvh` and
    /// uploading GPU chunks if displayed. No-op (updating LRU tick) if already hydrated.
    pub fn hydrate_surface_layer(&mut self, surface_id: &str) -> Result<(), AppError> {
        let idx = self
            .surfaces
            .iter()
            .position(|s| s.id == surface_id)
            .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;

        if self.surfaces[idx].tin.is_some() {
            self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
            self.surfaces[idx].last_access_tick = self.surface_cache_tick;
            return Ok(());
        }

        let cold = self.surfaces[idx]
            .hvxsfc_cold_source
            .clone()
            .ok_or_else(|| {
                AppError::InvalidParameter(format!(
                    "surface '{}' has no resident TIN or .hvxsfc backing source",
                    self.surfaces[idx].name
                ))
            })?;

        let data = read_hvxsfc_surface_by_name(&cold.path, &cold.index, &cold.entry.name)?;
        let origin = self.ensure_project_origin(data.tin.aabb)?;
        let bvh = FlatBvh::build(&data.tin);
        let ram_bytes = SurfaceLayerState::estimate_tin_ram_bytes(&data.tin, &bvh);
        let area_2d = data.tin.area_2d();
        let aabb = if data.tin.vertices.is_empty() {
            cold.entry.aabb
        } else {
            Some(data.tin.aabb)
        };
        let v_count = data.tin.vertices.len();
        let t_count = data.tin.triangles.len();
        let b_count = data.tin.breakline_edges.len();

        self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
        let tick = self.surface_cache_tick;

        let displayed = self.surfaces[idx].is_displayed();
        let show_mesh = self.surfaces[idx].show_mesh;
        let shading_mode = self.surfaces[idx].shading_mode;

        let tin_arc = Arc::new(data.tin);
        let bvh_arc = Arc::new(bvh);

        {
            let surf = &mut self.surfaces[idx];
            surf.tin = Some(Arc::clone(&tin_arc));
            surf.bvh = Some(bvh_arc);
            surf.estimated_ram_bytes = ram_bytes;
            surf.last_access_tick = tick;
            surf.cached_aabb = aabb;
            surf.cached_vertex_count = v_count;
            surf.cached_triangle_count = t_count;
            surf.cached_breakline_count = b_count;
            surf.active_area_2d_m2 = area_2d;
            surf.wireframe_built = false;
            surf.breaklines_built = false;
            surf.contours_built_for = None;
            surf.overdig_computed_for = None;
        }

        if displayed {
            let chunks = build_spatial_chunks(&tin_arc, None, &ChunkBuildOptions::new(origin))?;
            let color_mode = self.surfaces[idx].resolved_color_mode();
            self.mesh_manager.upsert_layer(
                surface_id.to_string(),
                chunks,
                origin[2],
                show_mesh,
                color_mode,
                shading_mode,
            );
        }

        Ok(())
    }

    /// Alias for [`Self::hydrate_surface_layer`] used before computations and exports.
    #[inline]
    pub fn ensure_surface_hydrated(&mut self, surface_id: &str) -> Result<(), AppError> {
        self.hydrate_surface_layer(surface_id)
    }

    /// List available `.hvxsfc` surface group names from both loaded groups and `<project_dir>/surface/`.
    pub fn available_hvxsfc_groups(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .ordered_surface_groups()
            .into_iter()
            .map(|(g, _)| g)
            .collect();
        if let Some(ref project_dir) = self.project_dir {
            let surface_dir = project_dir.join(PROJECT_SURFACE_DIR);
            if surface_dir.is_dir() {
                let mut files = Vec::new();
                collect_surface_files_recursive(&surface_dir, &mut files);
                for p in files {
                    let g = surface_group_display_name_from_path(&p);
                    if !names.iter().any(|e| e.eq_ignore_ascii_case(&g)) {
                        names.push(g);
                    }
                }
            }
        }
        names
    }

    /// Resolve the physical `.hvxsfc` file path for a target surface group name.
    /// When a project is open, maps to `<project_dir>/surface/<group>.hvxsfc`.
    /// When Standalone, returns `None` unless an existing surface in that group already has a `.hvxsfc` path.
    pub fn resolve_hvxsfc_group_path(&self, group_name: &str) -> Option<PathBuf> {
        let trimmed = group_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Check if an already-loaded `.hvxsfc` surface belongs to this group.
        if let Some(existing_path) = self.surfaces.iter().find_map(|s| {
            if s.resolved_group_name().eq_ignore_ascii_case(trimmed) {
                s.hvxsfc_cold_source.as_ref().map(|c| c.path.clone())
            } else {
                None
            }
        }) {
            return Some(existing_path);
        }
        if let Some(ref project_dir) = self.project_dir {
            let file_name = if trimmed.to_ascii_lowercase().ends_with(".hvxsfc") {
                trimmed.to_string()
            } else {
                format!("{trimmed}.hvxsfc")
            };
            return Some(project_dir.join(PROJECT_SURFACE_DIR).join(file_name));
        }
        None
    }

    /// Open the modal dialog to bake a TIN surface from a CAD layer into a `.hvxsfc` surface group.
    pub fn open_build_tin_dialog(&mut self, cad_layer_id: &str) -> Result<(), AppError> {
        self.hydrate_cad_layer(cad_layer_id)?;
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == cad_layer_id)
            .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.to_string()))?;

        let source_layer_name = bnd.name.clone();
        let cad_group_name = bnd.resolved_file_group();
        let default_color = bnd.color;
        let has_polygons = !bnd.features.is_empty();
        let existing_groups = self.available_hvxsfc_groups();

        let (create_new_group, selected_group, new_group_name) = if existing_groups.is_empty() {
            (true, String::new(), String::new())
        } else {
            let default_sel = existing_groups
                .iter()
                .find(|g| g.eq_ignore_ascii_case(&cad_group_name))
                .cloned()
                .unwrap_or_else(|| existing_groups[0].clone());
            (false, default_sel, String::new())
        };

        let crop_mode = if has_polygons {
            BuildSurfaceCropMode::OwnPolygon
        } else {
            BuildSurfaceCropMode::BoundaryLayer
        };

        let default_crop_bnd = if has_polygons {
            Some(cad_layer_id.to_string())
        } else {
            self.boundaries
                .iter()
                .find(|b| !b.features.is_empty())
                .map(|b| b.id.clone())
        };

        self.clear_build_tin_preview();
        self.build_tin_dialog = Some(BuildTinDialogState {
            source: BuildSurfaceDialogSource::CadLayer {
                cad_layer_id: cad_layer_id.to_string(),
                source_layer_name: source_layer_name.clone(),
            },
            selected_group,
            create_new_group,
            new_group_name,
            surface_name: source_layer_name,
            conflict_policy: SurfaceConflictPolicy::AutoRename,
            solid_color: default_color,
            trim_max_edge_enabled: false,
            trim_max_edge_length_m: 100.0,
            trim_preserve_breaklines: true,
            trim_boundary_only: false,
            crop_enabled: false,
            crop_mode,
            crop_boundary_layer_id: default_crop_bnd,
            crop_feature_id: None,
            crop_picked_polygons: Vec::new(),
            preview_enabled: true,
            preview_wireframe: true,
            error: None,
        });
        Ok(())
    }

    /// Switch the source CAD layer in an already-open `BuildTinDialogState`, hydrating the new
    /// layer, syncing default surface name/color/crop mode, and resetting the live 3D preview.
    pub fn set_build_tin_source_cad_layer(&mut self, cad_layer_id: &str) -> Result<(), AppError> {
        let (old_id, old_name) = match self.build_tin_dialog.as_ref().map(|d| &d.source) {
            Some(BuildSurfaceDialogSource::CadLayer {
                cad_layer_id,
                source_layer_name,
            }) => (cad_layer_id.clone(), source_layer_name.clone()),
            _ => return Ok(()),
        };
        if old_id == cad_layer_id {
            return Ok(());
        }

        let old_color = self
            .boundaries
            .iter()
            .find(|b| b.id == old_id)
            .map(|b| b.color);

        self.hydrate_cad_layer(cad_layer_id)?;
        let (new_name, new_color, has_polygons) = self
            .boundaries
            .iter()
            .find(|b| b.id == cad_layer_id)
            .map(|b| (b.name.clone(), b.color, !b.features.is_empty()))
            .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.to_string()))?;

        let fallback_crop_bnd = if has_polygons {
            Some(cad_layer_id.to_string())
        } else {
            self.boundaries
                .iter()
                .find(|b| !b.features.is_empty())
                .map(|b| b.id.clone())
        };

        if let Some(dialog) = self.build_tin_dialog.as_mut() {
            dialog.source = BuildSurfaceDialogSource::CadLayer {
                cad_layer_id: cad_layer_id.to_string(),
                source_layer_name: new_name.clone(),
            };
            if dialog.surface_name.trim().is_empty() || dialog.surface_name == old_name {
                dialog.surface_name = new_name;
            }
            if old_color.is_some_and(|c| dialog.solid_color == c) {
                dialog.solid_color = new_color;
            }
            if has_polygons {
                if dialog.crop_mode == BuildSurfaceCropMode::OwnPolygon {
                    dialog.crop_boundary_layer_id = Some(cad_layer_id.to_string());
                }
            } else if dialog.crop_mode == BuildSurfaceCropMode::OwnPolygon {
                dialog.crop_mode = BuildSurfaceCropMode::BoundaryLayer;
                dialog.crop_boundary_layer_id = fallback_crop_bnd;
                dialog.crop_feature_id = None;
            }
            dialog.error = None;
        }

        self.clear_build_tin_preview();
        Ok(())
    }

    /// Open the modal dialog to import & bake a surface file (`3DFACE` DXF / CSV / `.dat`) into a `.hvxsfc` surface group.
    pub fn open_import_surface_dialog(&mut self, path: PathBuf) {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("surface")
            .to_string();
        let existing_groups = self.available_hvxsfc_groups();
        let (create_new_group, selected_group, new_group_name) = if existing_groups.is_empty() {
            (true, String::new(), "topo".to_string())
        } else {
            (false, existing_groups[0].clone(), String::new())
        };
        let default_color = self.next_palette_color();
        let default_crop_bnd = self
            .boundaries
            .iter()
            .find(|b| !b.features.is_empty())
            .map(|b| b.id.clone());

        self.clear_build_tin_preview();
        self.build_tin_dialog = Some(BuildTinDialogState {
            source: BuildSurfaceDialogSource::ExternalFile { path },
            selected_group,
            create_new_group,
            new_group_name,
            surface_name: stem,
            conflict_policy: SurfaceConflictPolicy::AutoRename,
            solid_color: default_color,
            trim_max_edge_enabled: false,
            trim_max_edge_length_m: 100.0,
            trim_preserve_breaklines: true,
            trim_boundary_only: false,
            crop_enabled: false,
            crop_mode: BuildSurfaceCropMode::BoundaryLayer,
            crop_boundary_layer_id: default_crop_bnd,
            crop_feature_id: None,
            crop_picked_polygons: Vec::new(),
            preview_enabled: true,
            preview_wireframe: true,
            error: None,
        });
    }

    /// Close the Build TIN / Import Surface modal and release any live 3D preview resources.
    pub fn close_build_tin_dialog(&mut self) {
        self.build_tin_dialog = None;
        self.clear_build_tin_preview();
    }

    /// Remove the Build TIN live preview mesh/wireframe from GPU managers and free the cached base TIN.
    pub fn clear_build_tin_preview(&mut self) {
        self.build_tin_preview.generation = self.build_tin_preview.generation.wrapping_add(1);
        self.build_tin_preview.base_tin = None;
        self.build_tin_preview.base_crop_key = None;
        self.build_tin_preview.base_triangle_count = 0;
        self.build_tin_preview.last_key = None;
        self.build_tin_preview.pending_key = None;
        self.build_tin_preview.pending_since = None;
        self.build_tin_preview.in_flight = None;
        self.build_tin_preview.status = BuildTinPreviewStatus::Idle;
        self.build_tin_preview.last_color = None;
        self.build_tin_preview.last_wireframe = None;
        self.build_tin_preview.last_hidden_for_pick = false;
        self.mesh_manager.remove_layer(BUILD_TIN_PREVIEW_LAYER_ID);
        self.line_manager
            .remove_layer_overlays(BUILD_TIN_PREVIEW_LAYER_ID);
    }

    fn hide_build_tin_preview_layers(&mut self) {
        self.mesh_manager.remove_layer(BUILD_TIN_PREVIEW_LAYER_ID);
        self.line_manager
            .remove_layer_overlays(BUILD_TIN_PREVIEW_LAYER_ID);
        self.build_tin_preview.last_color = None;
        self.build_tin_preview.last_wireframe = None;
    }

    fn collect_dialog_source_payload(
        &mut self,
        source: &BuildSurfaceDialogSource,
    ) -> Result<BuildSurfaceSourcePayload, AppError> {
        match source {
            BuildSurfaceDialogSource::CadLayer {
                cad_layer_id,
                source_layer_name,
            } => {
                self.hydrate_cad_layer(cad_layer_id)?;
                let bnd = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == *cad_layer_id)
                    .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.clone()))?;
                let raw = bnd
                    .raw_data
                    .clone()
                    .ok_or_else(|| AppError::NoGeometryInFile(bnd.name.clone()))?;
                let source_sha256 = bnd
                    .audit_recipe
                    .as_ref()
                    .and_then(|r| r.source_sha256.clone());
                Ok(BuildSurfaceSourcePayload::CadLayer {
                    cad_layer_id: cad_layer_id.clone(),
                    source_layer_name: source_layer_name.clone(),
                    raw,
                    source_path: bnd.source_path.clone(),
                    source_sha256,
                })
            }
            BuildSurfaceDialogSource::ExternalFile { path } => {
                Ok(BuildSurfaceSourcePayload::ExternalFile { path: path.clone() })
            }
        }
    }

    fn apply_build_tin_preview_ready(
        &mut self,
        payload: BuildTinPreviewReadyPayload,
        solid_color: [f32; 4],
        show_wireframe: bool,
        hidden_for_pick: bool,
        elapsed_ms: f64,
        viewport_aspect: f64,
    ) {
        let had_origin = self.project_origin.is_some();
        if !had_origin {
            self.project_origin = Some(payload.used_origin);
            self.camera.project_origin = payload.used_origin;
            if self.surfaces.is_empty() && self.boundaries.is_empty() {
                let _ = self
                    .camera
                    .fit_to_bounds(payload.aabb, viewport_aspect.max(0.1));
            }
        }
        let origin_z = self.project_origin.unwrap_or(payload.used_origin)[2];
        let visible = !hidden_for_pick;

        self.mesh_manager.upsert_layer(
            BUILD_TIN_PREVIEW_LAYER_ID,
            payload.chunks,
            origin_z,
            visible,
            ColorMode::Solid(solid_color),
            ShadingMode::Flat,
        );
        self.mesh_manager
            .set_draw_order(BUILD_TIN_PREVIEW_LAYER_ID, 10_000);

        self.line_manager.upsert_overlay(
            BUILD_TIN_PREVIEW_LAYER_ID,
            LineKind::Wireframe,
            payload.wireframe,
            visible && show_wireframe,
        );
        self.line_manager
            .set_layer_draw_order(BUILD_TIN_PREVIEW_LAYER_ID, 10_001);

        self.build_tin_preview.last_color = Some(solid_color);
        self.build_tin_preview.last_wireframe = Some(show_wireframe);
        self.build_tin_preview.last_hidden_for_pick = hidden_for_pick;
        self.build_tin_preview.status = BuildTinPreviewStatus::Ready {
            triangle_count: payload.triangle_count,
            vertex_count: payload.vertex_count,
            area_2d_m2: payload.area_2d_m2,
            base_triangle_count: self.build_tin_preview.base_triangle_count,
            elapsed_ms,
        };
    }

    fn build_preview_payload_from_tin(
        preview_tin: &TinMesh,
        origin: [f64; 3],
    ) -> Result<BuildTinPreviewReadyPayload, String> {
        let chunks = build_spatial_chunks(preview_tin, None, &ChunkBuildOptions::new(origin))
            .map_err(|e| e.to_string())?;
        let wireframe = build_wireframe_lines(preview_tin, origin, [0.12, 0.14, 0.18, 0.85]);
        let aabb = preview_tin.aabb;
        Ok(BuildTinPreviewReadyPayload {
            chunks,
            wireframe,
            used_origin: origin,
            aabb,
            triangle_count: preview_tin.triangles.len(),
            vertex_count: preview_tin.vertices.len(),
            area_2d_m2: preview_tin.area_2d(),
        })
    }

    fn dispatch_build_tin_preview(
        &mut self,
        dialog: &BuildTinDialogState,
        key: BuildTinPreviewKey,
    ) {
        let crop_cache_key = key.crop_cache_key();
        self.build_tin_preview.last_key = Some(key);
        self.build_tin_preview.pending_key = None;
        self.build_tin_preview.pending_since = None;

        if dialog.trim_max_edge_enabled
            && (!dialog.trim_max_edge_length_m.is_finite() || dialog.trim_max_edge_length_m <= 0.0)
        {
            self.build_tin_preview.generation = self.build_tin_preview.generation.wrapping_add(1);
            self.build_tin_preview.in_flight = None;
            self.hide_build_tin_preview_layers();
            self.build_tin_preview.status =
                BuildTinPreviewStatus::Error("Max edge length must be finite and > 0".to_string());
            return;
        }

        let (crop_polygons, exclude_polygons) = match self.collect_dialog_crop_polygons(dialog) {
            Ok(polys) => polys,
            Err(err) => {
                self.build_tin_preview.generation =
                    self.build_tin_preview.generation.wrapping_add(1);
                self.build_tin_preview.in_flight = None;
                self.hide_build_tin_preview_layers();
                self.build_tin_preview.status = BuildTinPreviewStatus::Error(err.to_string());
                return;
            }
        };

        let cached_base = if self.build_tin_preview.base_crop_key.as_ref() == Some(&crop_cache_key)
        {
            self.build_tin_preview.base_tin.clone()
        } else {
            None
        };
        let source_payload = if cached_base.is_none() {
            match self.collect_dialog_source_payload(&dialog.source) {
                Ok(src) => Some(src),
                Err(err) => {
                    self.build_tin_preview.generation =
                        self.build_tin_preview.generation.wrapping_add(1);
                    self.build_tin_preview.in_flight = None;
                    self.hide_build_tin_preview_layers();
                    self.build_tin_preview.status = BuildTinPreviewStatus::Error(err.to_string());
                    return;
                }
            }
        } else {
            None
        };

        self.build_tin_preview.generation = self.build_tin_preview.generation.wrapping_add(1);
        let gen = self.build_tin_preview.generation;
        let surface_name = dialog.surface_name.clone();
        let trim_enabled = dialog.trim_max_edge_enabled;
        let trim_len = dialog.trim_max_edge_length_m;
        let trim_preserve = dialog.trim_preserve_breaklines;
        let trim_boundary_only = dialog.trim_boundary_only;
        let project_origin = self.project_origin;

        let (tx, rx) = std::sync::mpsc::channel();
        self.build_tin_preview.in_flight = Some(rx);
        self.build_tin_preview.status = BuildTinPreviewStatus::Computing;

        rayon::spawn(move || {
            let started = Instant::now();
            let (base_arc, newly_built_base, newly_built_crop_key) = match cached_base {
                Some(b) => (b, None, None),
                None => match source_payload {
                    Some(src) => {
                        let all_crop: Vec<havex_geom::BoundaryPolygon> = crop_polygons
                            .iter()
                            .chain(exclude_polygons.iter())
                            .cloned()
                            .collect();
                        match build_base_tin_from_source(src, &surface_name, &all_crop) {
                            Ok(tin) => {
                                let arc = Arc::new(tin);
                                (Arc::clone(&arc), Some(arc), Some(crop_cache_key))
                            }
                            Err(msg) => {
                                let _ = tx.send(BuildTinPreviewJobOutput {
                                    generation: gen,
                                    base_tin: None,
                                    base_crop_key: None,
                                    base_triangle_count: 0,
                                    result: Err(msg),
                                    elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                                });
                                return;
                            }
                        }
                    }
                    None => return,
                },
            };

            let base_triangle_count = base_arc.triangles.len();
            let result = apply_trim_and_crop_to_tin(
                &base_arc,
                trim_enabled,
                trim_len,
                trim_preserve,
                trim_boundary_only,
                &crop_polygons,
                &exclude_polygons,
                None,
            )
            .map_err(|e| match e {
                BakeSurfaceError::Cancelled(s) => format!("cancelled: {s}"),
                BakeSurfaceError::Failed(msg) => msg,
            })
            .and_then(|preview_tin| {
                let origin =
                    project_origin.unwrap_or_else(|| compute_project_origin(base_arc.aabb));
                Self::build_preview_payload_from_tin(&preview_tin, origin)
            });

            let _ = tx.send(BuildTinPreviewJobOutput {
                generation: gen,
                base_tin: newly_built_base,
                base_crop_key: newly_built_crop_key,
                base_triangle_count,
                result,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            });
        });
    }

    /// Poll and synchronize the live 3D TIN preview while `build_tin_dialog` is open.
    /// Non-blocking: runs base triangulation + trim/crop on `rayon` and updates GPU layers on completion.
    pub fn poll_build_tin_preview(&mut self, viewport_aspect: f64) {
        let Some(dialog) = self.build_tin_dialog.clone() else {
            if self.build_tin_preview.base_tin.is_some()
                || self.build_tin_preview.in_flight.is_some()
                || self.mesh_manager.get(BUILD_TIN_PREVIEW_LAYER_ID).is_some()
            {
                self.clear_build_tin_preview();
            }
            return;
        };

        let hidden_for_pick = matches!(
            self.interaction_mode,
            InteractionMode::PickSurfaceCropBoundary { .. }
        );

        // 1. Poll any in-flight background preview job.
        let received = match self.build_tin_preview.in_flight.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(out) => Some(Ok(out)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        if let Some(res) = received {
            self.build_tin_preview.in_flight = None;
            if let Ok(output) = res {
                if output.generation == self.build_tin_preview.generation {
                    if let Some(bt) = output.base_tin {
                        self.build_tin_preview.base_tin = Some(bt);
                        self.build_tin_preview.base_crop_key = output.base_crop_key;
                        self.build_tin_preview.base_triangle_count = output.base_triangle_count;
                    }
                    if dialog.preview_enabled {
                        match output.result {
                            Ok(payload) => {
                                self.apply_build_tin_preview_ready(
                                    payload,
                                    dialog.solid_color,
                                    dialog.preview_wireframe,
                                    hidden_for_pick,
                                    output.elapsed_ms,
                                    viewport_aspect,
                                );
                            }
                            Err(msg) => {
                                self.hide_build_tin_preview_layers();
                                self.build_tin_preview.status = BuildTinPreviewStatus::Error(msg);
                            }
                        }
                    }
                }
            }
        }

        // 2. If user disabled Live Preview, hide preview layers and stop scheduling work.
        if !dialog.preview_enabled {
            if self.mesh_manager.get(BUILD_TIN_PREVIEW_LAYER_ID).is_some()
                || self.build_tin_preview.last_key.is_some()
                || self.build_tin_preview.in_flight.is_some()
            {
                self.build_tin_preview.generation =
                    self.build_tin_preview.generation.wrapping_add(1);
                self.build_tin_preview.in_flight = None;
                self.build_tin_preview.last_key = None;
                self.build_tin_preview.pending_key = None;
                self.build_tin_preview.pending_since = None;
                self.build_tin_preview.status = BuildTinPreviewStatus::Idle;
                self.hide_build_tin_preview_layers();
            }
            return;
        }

        // 3. Hide preview mesh while picking crop polygons in 3D so CAD boundaries stay unobstructed.
        if hidden_for_pick != self.build_tin_preview.last_hidden_for_pick {
            let visible = !hidden_for_pick;
            let _ = self
                .mesh_manager
                .set_visibility(BUILD_TIN_PREVIEW_LAYER_ID, visible);
            let _ = self.line_manager.set_visibility(
                BUILD_TIN_PREVIEW_LAYER_ID,
                LineKind::Wireframe,
                visible && dialog.preview_wireframe,
            );
            self.build_tin_preview.last_hidden_for_pick = hidden_for_pick;
        }
        if hidden_for_pick {
            return;
        }

        // 4. Instantaneous style-only updates (color & wireframe toggle) without geometry rebuild.
        if self.build_tin_preview.last_color != Some(dialog.solid_color)
            && self
                .mesh_manager
                .set_style(
                    BUILD_TIN_PREVIEW_LAYER_ID,
                    ColorMode::Solid(dialog.solid_color),
                    ShadingMode::Flat,
                )
                .is_ok()
        {
            self.build_tin_preview.last_color = Some(dialog.solid_color);
        }
        if self.build_tin_preview.last_wireframe != Some(dialog.preview_wireframe)
            && self
                .line_manager
                .set_visibility(
                    BUILD_TIN_PREVIEW_LAYER_ID,
                    LineKind::Wireframe,
                    dialog.preview_wireframe,
                )
                .is_ok()
        {
            self.build_tin_preview.last_wireframe = Some(dialog.preview_wireframe);
        }

        // 5. Schedule geometry preview update when trim/crop options change.
        let key = BuildTinPreviewKey::from_dialog(&dialog);
        let needs_update = self.build_tin_preview.last_key.as_ref() != Some(&key);
        if needs_update {
            let should_debounce = self
                .build_tin_preview
                .last_key
                .as_ref()
                .is_some_and(|prev| prev.differs_only_in_trim_length(&key));
            if should_debounce {
                if self.build_tin_preview.pending_key.as_ref() != Some(&key) {
                    self.build_tin_preview.pending_key = Some(key);
                    self.build_tin_preview.pending_since = Some(Instant::now());
                }
            } else {
                self.dispatch_build_tin_preview(&dialog, key);
                return;
            }
        }

        if let (Some(pending_key), Some(since)) = (
            self.build_tin_preview.pending_key.clone(),
            self.build_tin_preview.pending_since,
        ) {
            if since.elapsed().as_millis() >= 100 {
                self.dispatch_build_tin_preview(&dialog, pending_key);
            }
        }
    }

    /// Synchronous helper to compute and apply the Build TIN live preview immediately.
    /// Useful for deterministic tests without waiting on background threads.
    pub fn refresh_build_tin_preview_sync(&mut self) -> Result<(), AppError> {
        let Some(dialog) = self.build_tin_dialog.clone() else {
            self.clear_build_tin_preview();
            return Ok(());
        };
        if !dialog.preview_enabled {
            self.hide_build_tin_preview_layers();
            self.build_tin_preview.last_key = None;
            self.build_tin_preview.status = BuildTinPreviewStatus::Idle;
            return Ok(());
        }

        let started = Instant::now();
        let key = BuildTinPreviewKey::from_dialog(&dialog);
        let crop_cache_key = key.crop_cache_key();
        self.build_tin_preview.last_key = Some(key);

        if dialog.trim_max_edge_enabled
            && (!dialog.trim_max_edge_length_m.is_finite() || dialog.trim_max_edge_length_m <= 0.0)
        {
            let msg = "Max edge length must be finite and > 0".to_string();
            self.hide_build_tin_preview_layers();
            self.build_tin_preview.status = BuildTinPreviewStatus::Error(msg.clone());
            return Err(AppError::InvalidParameter(msg));
        }

        let (crop_polygons, exclude_polygons) = match self.collect_dialog_crop_polygons(&dialog) {
            Ok(polys) => polys,
            Err(err) => {
                self.hide_build_tin_preview_layers();
                self.build_tin_preview.status = BuildTinPreviewStatus::Error(err.to_string());
                return Err(err);
            }
        };

        let all_crop: Vec<havex_geom::BoundaryPolygon> = crop_polygons
            .iter()
            .chain(exclude_polygons.iter())
            .cloned()
            .collect();
        let base_arc = if self.build_tin_preview.base_crop_key.as_ref() == Some(&crop_cache_key) {
            if let Some(b) = self.build_tin_preview.base_tin.clone() {
                b
            } else {
                let src = self.collect_dialog_source_payload(&dialog.source)?;
                let tin = build_base_tin_from_source(src, &dialog.surface_name, &all_crop)
                    .map_err(AppError::InvalidParameter)?;
                let arc = Arc::new(tin);
                self.build_tin_preview.base_triangle_count = arc.triangles.len();
                self.build_tin_preview.base_tin = Some(Arc::clone(&arc));
                self.build_tin_preview.base_crop_key = Some(crop_cache_key);
                arc
            }
        } else {
            let src = self.collect_dialog_source_payload(&dialog.source)?;
            let tin = build_base_tin_from_source(src, &dialog.surface_name, &all_crop)
                .map_err(AppError::InvalidParameter)?;
            let arc = Arc::new(tin);
            self.build_tin_preview.base_triangle_count = arc.triangles.len();
            self.build_tin_preview.base_tin = Some(Arc::clone(&arc));
            self.build_tin_preview.base_crop_key = Some(crop_cache_key);
            arc
        };

        let preview_tin = apply_trim_and_crop_to_tin(
            &base_arc,
            dialog.trim_max_edge_enabled,
            dialog.trim_max_edge_length_m,
            dialog.trim_preserve_breaklines,
            dialog.trim_boundary_only,
            &crop_polygons,
            &exclude_polygons,
            None,
        )
        .map_err(|e| {
            let msg = match e {
                BakeSurfaceError::Cancelled(s) => format!("cancelled: {s}"),
                BakeSurfaceError::Failed(m) => m,
            };
            self.hide_build_tin_preview_layers();
            self.build_tin_preview.status = BuildTinPreviewStatus::Error(msg.clone());
            AppError::InvalidParameter(msg)
        })?;

        let origin = self
            .project_origin
            .unwrap_or_else(|| compute_project_origin(base_arc.aabb));
        let payload = Self::build_preview_payload_from_tin(&preview_tin, origin)
            .map_err(AppError::InvalidParameter)?;
        let hidden_for_pick = matches!(
            self.interaction_mode,
            InteractionMode::PickSurfaceCropBoundary { .. }
        );
        self.apply_build_tin_preview_ready(
            payload,
            dialog.solid_color,
            dialog.preview_wireframe,
            hidden_for_pick,
            started.elapsed().as_secs_f64() * 1000.0,
            16.0 / 9.0,
        );
        Ok(())
    }

    /// Collect `(inclusive, exclusive)` crop boundary polygons selected in `dialog`
    /// (hydrating CAD layers if needed).
    fn collect_dialog_crop_polygons(
        &mut self,
        dialog: &BuildTinDialogState,
    ) -> Result<
        (
            Vec<havex_geom::BoundaryPolygon>,
            Vec<havex_geom::BoundaryPolygon>,
        ),
        AppError,
    > {
        if !dialog.crop_enabled {
            return Ok((Vec::new(), Vec::new()));
        }
        match dialog.crop_mode {
            BuildSurfaceCropMode::OwnPolygon => {
                let BuildSurfaceDialogSource::CadLayer { cad_layer_id, .. } = &dialog.source else {
                    return Err(AppError::InvalidParameter(
                        "Own Polygon crop is only available when building from a CAD layer"
                            .to_string(),
                    ));
                };
                self.hydrate_cad_layer(cad_layer_id)?;
                let bnd = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == *cad_layer_id)
                    .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.clone()))?;
                let polys: Vec<_> = bnd.features.iter().map(|f| f.polygon.clone()).collect();
                if polys.is_empty() {
                    return Err(AppError::InvalidParameter(format!(
                        "source CAD layer '{}' contains no closed polygons",
                        bnd.name
                    )));
                }
                Ok((polys, Vec::new()))
            }
            BuildSurfaceCropMode::BoundaryLayer => {
                let Some(bid) = dialog.crop_boundary_layer_id.as_deref() else {
                    return Err(AppError::InvalidParameter(
                        "select a boundary CAD layer when Crop to Boundary is enabled".to_string(),
                    ));
                };
                self.hydrate_cad_layer(bid)?;
                let bnd = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == bid)
                    .ok_or_else(|| AppError::LayerNotFound(bid.to_string()))?;
                let polys: Vec<_> = match dialog.crop_feature_id {
                    Some(fid) => bnd
                        .features
                        .iter()
                        .filter(|f| f.id == fid)
                        .map(|f| f.polygon.clone())
                        .collect(),
                    None => bnd.features.iter().map(|f| f.polygon.clone()).collect(),
                };
                if polys.is_empty() {
                    return Err(AppError::InvalidParameter(format!(
                        "selected boundary layer '{}' contains no matching closed polygons",
                        bnd.name
                    )));
                }
                Ok((polys, Vec::new()))
            }
            BuildSurfaceCropMode::PickedInViewport => {
                if dialog.crop_picked_polygons.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "pick at least one polygon in the 3D viewport when 'Pick in 3D' crop mode is selected"
                            .to_string(),
                    ));
                }
                let mut inclusive = Vec::new();
                let mut exclusive = Vec::new();
                for picked in &dialog.crop_picked_polygons {
                    self.hydrate_cad_layer(&picked.layer_id)?;
                    if let Some(bnd) = self.boundaries.iter().find(|b| b.id == picked.layer_id) {
                        if let Some(feat) = bnd.features.iter().find(|f| f.id == picked.feature_id)
                        {
                            match picked.role {
                                CropPolygonRole::Inclusive => {
                                    inclusive.push(feat.polygon.clone());
                                }
                                CropPolygonRole::Exclusive => {
                                    exclusive.push(feat.polygon.clone());
                                }
                            }
                        }
                    }
                }
                if inclusive.is_empty() && exclusive.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "picked crop polygons are no longer available in loaded CAD layers"
                            .to_string(),
                    ));
                }
                Ok((inclusive, exclusive))
            }
        }
    }

    /// Confirm the active `build_tin_dialog` and dispatch background `JobRequest::BuildAndSaveSurface`.
    pub fn confirm_build_tin_dialog(&mut self) -> Result<(), AppError> {
        let Some(dialog) = self.build_tin_dialog.clone() else {
            return Ok(());
        };
        let raw_group = if dialog.create_new_group {
            dialog.new_group_name.trim()
        } else {
            dialog.selected_group.trim()
        };
        if raw_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target surface group name cannot be empty".to_string(),
            ));
        }
        let target_group_name = raw_group
            .strip_suffix(".hvxsfc")
            .or_else(|| raw_group.strip_suffix(".HVXSFC"))
            .unwrap_or(raw_group)
            .trim()
            .to_string();
        if target_group_name.is_empty() {
            return Err(AppError::InvalidParameter(
                "target surface group name cannot be empty".to_string(),
            ));
        }
        let surface_name = dialog.surface_name.trim().to_string();
        if surface_name.is_empty() {
            return Err(AppError::InvalidParameter(
                "surface name cannot be empty".to_string(),
            ));
        }
        if dialog.trim_max_edge_enabled
            && (!dialog.trim_max_edge_length_m.is_finite() || dialog.trim_max_edge_length_m <= 0.0)
        {
            return Err(AppError::InvalidParameter(
                "max edge length must be finite and > 0".to_string(),
            ));
        }

        let (crop_polygons, exclude_polygons) = self.collect_dialog_crop_polygons(&dialog)?;

        let source_payload = match dialog.source {
            BuildSurfaceDialogSource::CadLayer {
                cad_layer_id,
                source_layer_name,
            } => {
                self.hydrate_cad_layer(&cad_layer_id)?;
                let bnd = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == cad_layer_id)
                    .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.clone()))?;
                let raw = bnd
                    .raw_data
                    .clone()
                    .ok_or_else(|| AppError::NoGeometryInFile(bnd.name.clone()))?;
                let source_sha256 = bnd
                    .audit_recipe
                    .as_ref()
                    .and_then(|r| r.source_sha256.clone());
                BuildSurfaceSourcePayload::CadLayer {
                    cad_layer_id,
                    source_layer_name,
                    raw,
                    source_path: bnd.source_path.clone(),
                    source_sha256,
                }
            }
            BuildSurfaceDialogSource::ExternalFile { path } => {
                BuildSurfaceSourcePayload::ExternalFile { path }
            }
        };

        let target_hvxsfc_path = self.resolve_hvxsfc_group_path(&target_group_name);
        let backup_dir = self
            .project_dir
            .as_ref()
            .map(|d| d.join(HAVEX_INTERNAL_DIR).join(PROJECT_BACKUPS_DIR));

        let options = BakeSurfaceOptions {
            surface_name: surface_name.clone(),
            solid_color: dialog.solid_color,
            conflict_policy: dialog.conflict_policy,
            trim_max_edge_enabled: dialog.trim_max_edge_enabled,
            trim_max_edge_length_m: dialog.trim_max_edge_length_m,
            trim_preserve_breaklines: dialog.trim_preserve_breaklines,
            trim_boundary_only: dialog.trim_boundary_only,
            crop_polygons,
            exclude_polygons,
        };

        let label = format!("Build Surface '{surface_name}'");
        let status = self.worker.submit(
            label,
            JobRequest::BuildAndSaveSurface {
                source: Box::new(source_payload),
                options,
                target_hvxsfc_path,
                target_group_name,
                project_dir: self.project_dir.clone(),
                project_mode: self.project_mode,
                backup_dir,
            },
        );
        self.active_job = Some(status);
        self.close_build_tin_dialog();
        Ok(())
    }

    /// Synchronous helper to bake a TIN surface (with optional trim + crop) and save into a `.hvxsfc`
    /// file, registering the resulting `SurfaceLayerState` immediately.
    pub fn build_and_save_surface_sync(
        &mut self,
        source: BuildSurfaceSourcePayload,
        options: BakeSurfaceOptions,
        target_group_name: &str,
        target_hvxsfc_path: Option<PathBuf>,
    ) -> Result<String, AppError> {
        let backup_dir = self
            .project_dir
            .as_ref()
            .map(|d| d.join(HAVEX_INTERNAL_DIR).join(PROJECT_BACKUPS_DIR));
        let baked = bake_surface_payload(
            source,
            &options,
            target_hvxsfc_path.as_deref(),
            backup_dir.as_deref(),
            None,
        )
        .map_err(|e| match e {
            BakeSurfaceError::Cancelled(s) => AppError::InvalidParameter(format!("cancelled: {s}")),
            BakeSurfaceError::Failed(msg) => AppError::InvalidParameter(msg),
        })?;

        self.register_baked_surface(
            baked.surface_name,
            target_group_name.to_string(),
            baked.cad_layer_id,
            baked.source_layer_name,
            options.solid_color,
            baked.tin,
            baked.bvh,
            target_hvxsfc_path,
            baked.hvxsfc_index,
            baked.hvxsfc_entry,
            baked.audit_recipe,
            baked.report,
            baked.warnings,
            baked.hard_warnings,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn register_baked_surface(
        &mut self,
        surface_name: String,
        target_group_name: String,
        cad_layer_id: Option<String>,
        source_layer_name: Option<String>,
        solid_color: [f32; 4],
        tin: TinMesh,
        bvh: FlatBvh,
        hvxsfc_path: Option<PathBuf>,
        hvxsfc_index: Option<HvxSfcIndex>,
        hvxsfc_entry: Option<HvxSfcSurfaceEntry>,
        audit_recipe: Option<LayerAuditRecipe>,
        report: DiagnosticReport,
        warnings: usize,
        hard_warnings: usize,
    ) -> Result<String, AppError> {
        // Refresh stale `HvxSfcIndex` on sibling surfaces backed by the same `.hvxsfc` file.
        if let (Some(ref path), Some(ref new_index)) = (&hvxsfc_path, &hvxsfc_index) {
            let key = normalize_path_key(path);
            for s in &mut self.surfaces {
                if let Some(ref mut cold) = s.hvxsfc_cold_source {
                    if normalize_path_key(&cold.path) == key {
                        cold.index = new_index.clone();
                        if let Some(updated_entry) = new_index
                            .surfaces
                            .iter()
                            .find(|e| e.name == cold.entry.name)
                        {
                            cold.entry = updated_entry.clone();
                        }
                    }
                }
            }
        }

        // If an existing surface in the same `.hvxsfc` has the same name (Overwrite policy), replace it cleanly.
        let existing_id = hvxsfc_path.as_ref().and_then(|p| {
            let key = normalize_path_key(p);
            self.surfaces.iter().find_map(|s| {
                if s.hvxsfc_cold_source.as_ref().is_some_and(|c| {
                    normalize_path_key(&c.path) == key && c.entry.name == surface_name
                }) {
                    Some(s.id.clone())
                } else {
                    None
                }
            })
        });
        if let Some(old_id) = existing_id {
            let _ = self.unload_surface(&old_id);
        }

        let origin = self.ensure_project_origin(tin.aabb)?;
        let id = self.alloc_layer_id("surf");
        let chunks = build_spatial_chunks(&tin, None, &ChunkBuildOptions::new(origin))?;
        let color_mode = ColorMode::Solid(solid_color);
        let shading_mode = ShadingMode::Flat;
        self.mesh_manager.upsert_layer(
            id.clone(),
            chunks,
            origin[2],
            true,
            color_mode,
            shading_mode,
        );

        let active_area_2d_m2 = tin.area_2d();
        let cached_aabb = if tin.vertices.is_empty() {
            None
        } else {
            Some(tin.aabb)
        };
        let cached_vertex_count = tin.vertices.len();
        let cached_triangle_count = tin.triangles.len();
        let cached_breakline_count = tin.breakline_edges.len();
        let estimated_ram_bytes = SurfaceLayerState::estimate_tin_ram_bytes(&tin, &bvh);
        self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
        let tick = self.surface_cache_tick;

        let hvxsfc_cold_source = match (&hvxsfc_path, hvxsfc_index, hvxsfc_entry) {
            (Some(p), Some(index), Some(entry)) => Some(HvxSfcColdSource {
                path: p.clone(),
                index,
                entry,
            }),
            _ => None,
        };

        let source_origin = hvxsfc_path
            .as_deref()
            .and_then(|p| self.classify_source_origin(p));
        let source_status = hvxsfc_path
            .as_deref()
            .map_or(ExternalLinkStatus::Available, |p| {
                if p.exists() {
                    ExternalLinkStatus::Available
                } else {
                    ExternalLinkStatus::Missing
                }
            });
        if let Some(ref p) = hvxsfc_path {
            self.track_loaded_file_fingerprint(p);
        }
        if let Some(ref orig) = source_origin {
            let link_name = hvxsfc_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or(&surface_name);
            self.register_external_link_if_needed(orig, link_name, None);
        }

        let group_display = if let Some(ref p) = hvxsfc_path {
            surface_group_display_name_from_path(p)
        } else {
            target_group_name
        };
        self.ensure_surface_group(&group_display);

        self.surfaces.push(SurfaceLayerState {
            id: id.clone(),
            name: surface_name.clone(),
            source_path: hvxsfc_path,
            source_layer_name,
            group_name: Some(group_display.clone()),
            tin: Some(Arc::new(tin)),
            bvh: Some(Arc::new(bvh)),
            hvxsfc_cold_source,
            estimated_ram_bytes,
            last_access_tick: tick,
            cached_aabb,
            cached_vertex_count,
            cached_triangle_count,
            cached_breakline_count,
            active_area_2d_m2,
            visible: true,
            display_visible: true,
            show_mesh: true,
            show_wireframe: false,
            show_breaklines: false,
            show_contours: false,
            show_annotations: false,
            solid_color,
            wireframe_color: [0.12, 0.14, 0.18, 0.85],
            breakline_color: [0.98, 0.32, 0.20, 1.0],
            contour_major_color: [0.98, 0.82, 0.24, 1.0],
            contour_minor_color: [0.85, 0.88, 0.92, 0.65],
            color_choice: SurfaceColorChoice::Solid,
            shading_mode,
            contour_interval: 5.0,
            contour_major_interval: 25.0,
            contours_built_for: None,
            wireframe_built: false,
            breaklines_built: false,
            overdig_tolerance_m: 0.15,
            overdig_max_abs_dev_m: 2.0,
            overdig_design_layer_id: None,
            overdig_computed_for: None,
            diagnostics_warnings: warnings,
            diagnostics_hard_warnings: hard_warnings,
            audit_recipe,
            source_origin,
            source_status,
        });

        if let Some(cid) = cad_layer_id {
            if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == cid) {
                bnd.built_surface_id = Some(id.clone());
            }
        }

        self.sync_display_order();
        self.selected_tree_item = Some(SelectedTreeItem::Surface(id.clone()));
        self.last_import_report = Some(report);
        self.status_message = format!(
            "Built surface '{surface_name}' in '{group_display}' ({cached_triangle_count} tris)."
        );
        self.last_error = None;
        Ok(id)
    }

    /// Build a TIN `SurfaceLayerState` (Group 2) from a single CAD layer in Group 1 (`CAD Layers`),
    /// defaulting surface name to the CAD layer name and group to the CAD layer's group.
    pub fn build_surface_from_cad_layer(&mut self, cad_layer_id: &str) -> Result<String, AppError> {
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == cad_layer_id)
            .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.to_string()))?;
        let default_name = bnd.name.clone();
        let default_group = bnd.resolved_file_group();
        self.build_surface_from_cad_layer_with_options(cad_layer_id, &default_name, &default_group)
    }

    /// Build a TIN `SurfaceLayerState` from a single CAD layer with an explicit surface name and
    /// target surface group (creating the surface group automatically if it does not yet exist).
    pub fn build_surface_from_cad_layer_with_options(
        &mut self,
        cad_layer_id: &str,
        surface_name: &str,
        surface_group: &str,
    ) -> Result<String, AppError> {
        let target_name = surface_name.trim();
        if target_name.is_empty() {
            return Err(AppError::InvalidParameter(
                "surface name cannot be empty".to_string(),
            ));
        }
        let target_group = surface_group.trim();
        if target_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "surface group name cannot be empty".to_string(),
            ));
        }
        let target_name = target_name.to_string();
        let target_group = target_group.to_string();

        self.hydrate_cad_layer(cad_layer_id)?;
        let idx = self
            .boundaries
            .iter()
            .position(|b| b.id == cad_layer_id)
            .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.to_string()))?;

        let raw = self.boundaries[idx]
            .raw_data
            .clone()
            .ok_or_else(|| AppError::NoGeometryInFile(self.boundaries[idx].name.clone()))?;
        let source_name = self.boundaries[idx].name.clone();
        let cad_color = self.boundaries[idx].color;
        let source_path = self.boundaries[idx].source_path.clone();
        let source_sha = self.boundaries[idx]
            .audit_recipe
            .as_ref()
            .and_then(|r| r.source_sha256.clone());

        let sanitize_cfg = SanitizeConfig::default();
        let mut report = DiagnosticReport::new("CAD");
        let sanitized = sanitize_raw_data(&raw, &sanitize_cfg, &mut report)?;

        let tin = if !sanitized.mesh.triangles.is_empty() {
            TinMesh::from_raw_mesh(
                &sanitized.mesh,
                sanitize_cfg.snap_tolerance,
                sanitize_cfg.min_triangle_area,
            )?
        } else if sanitized.vertices.len() >= 3 {
            build_cdt(
                &sanitized.vertices,
                &sanitized.breaklines,
                sanitize_cfg.min_triangle_area,
            )?
        } else {
            return Err(AppError::NoGeometryInFile(source_name));
        };

        let warnings = report.warning_count();
        let hard_warnings = report.hard_warning_count();
        let now_unix = current_unix_timestamp();
        let sid = self.add_surface_tin_in_group(
            target_name.clone(),
            tin,
            source_path.clone(),
            Some(target_group.clone()),
        )?;

        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == sid) {
            surf.source_layer_name = Some(source_name.clone());
            surf.group_name = Some(target_group.clone());
            surf.solid_color = cad_color;
            let _ =
                self.mesh_manager
                    .set_style(&sid, surf.resolved_color_mode(), surf.shading_mode);
            surf.diagnostics_warnings = warnings;
            surf.diagnostics_hard_warnings = hard_warnings;
            surf.audit_recipe = Some(LayerAuditRecipe {
                source_path: source_path.as_ref().map(|p| p.display().to_string()),
                source_sha256: source_sha.clone(),
                imported_at_unix: Some(now_unix),
                sanitize: Some(SanitizeRecipe {
                    source_path: source_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| source_name.clone()),
                    source_sha256: source_sha,
                    imported_at_unix: now_unix,
                    config: sanitize_cfg,
                }),
                ..LayerAuditRecipe::default()
            });
        }

        self.ensure_surface_group(&target_group);
        if let Some(cad) = self.boundaries.iter_mut().find(|b| b.id == cad_layer_id) {
            cad.built_surface_id = Some(sid.clone());
        }

        self.selected_tree_item = Some(SelectedTreeItem::Surface(sid.clone()));
        self.last_import_report = Some(report);
        self.status_message = format!(
            "Built surface '{target_name}' in group '{target_group}' (warnings: {warnings}, hard warnings: {hard_warnings})."
        );
        self.last_error = None;
        Ok(sid)
    }

    /// Ensure a CAD group exists in `cad_groups` while preserving insertion order.
    pub fn ensure_cad_group(&mut self, name: &str) {
        let trimmed = name.trim();
        if !trimmed.is_empty() && !self.cad_groups.iter().any(|g| g == trimmed) {
            self.cad_groups.push(trimmed.to_string());
        }
    }

    /// Ensure a Surface group exists in `surface_groups` while preserving insertion order.
    pub fn ensure_surface_group(&mut self, name: &str) {
        let trimmed = name.trim();
        if !trimmed.is_empty() && !self.surface_groups.iter().any(|g| g == trimmed) {
            self.surface_groups.push(trimmed.to_string());
        }
    }

    /// Collect CAD groups (including empty groups) with their member indices in ascending name order.
    pub fn ordered_cad_groups(&self) -> Vec<(String, Vec<usize>)> {
        if self.active_viewport_id.is_none() {
            return Vec::new();
        }
        let mut groups: Vec<(String, Vec<usize>)> = self
            .cad_groups
            .iter()
            .map(|g| (g.clone(), Vec::new()))
            .collect();
        for (idx, bnd) in self.boundaries.iter().enumerate() {
            if !self.is_boundary_in_active_viewport(&bnd.id) {
                continue;
            }
            let gname = bnd.resolved_file_group();
            if let Some((_, indices)) = groups.iter_mut().find(|(g, _)| g == &gname) {
                indices.push(idx);
            } else {
                groups.push((gname, vec![idx]));
            }
        }
        groups.sort_by(|(a, _), (b, _)| cmp_name_asc(a, b));
        for (_, indices) in &mut groups {
            indices.sort_by(|&a, &b| {
                cmp_name_asc(&self.boundaries[a].name, &self.boundaries[b].name)
                    .then_with(|| cmp_name_asc(&self.boundaries[a].id, &self.boundaries[b].id))
            });
        }
        groups
    }

    /// Collect Surface groups (including empty groups) with their member indices in ascending name order.
    pub fn ordered_surface_groups(&self) -> Vec<(String, Vec<usize>)> {
        if self.active_viewport_id.is_none() {
            return Vec::new();
        }
        let mut groups: Vec<(String, Vec<usize>)> = self
            .surface_groups
            .iter()
            .map(|g| (g.clone(), Vec::new()))
            .collect();
        for (idx, surf) in self.surfaces.iter().enumerate() {
            if !self.is_surface_in_active_viewport(&surf.id) {
                continue;
            }
            let gname = surf.resolved_group_name();
            if let Some((_, indices)) = groups.iter_mut().find(|(g, _)| g == &gname) {
                indices.push(idx);
            } else {
                groups.push((gname, vec![idx]));
            }
        }
        groups.sort_by(|(a, _), (b, _)| cmp_name_asc(a, b));
        for (_, indices) in &mut groups {
            indices.sort_by(|&a, &b| {
                cmp_name_asc(&self.surfaces[a].name, &self.surfaces[b].name)
                    .then_with(|| cmp_name_asc(&self.surfaces[a].id, &self.surfaces[b].id))
            });
        }
        groups
    }

    /// Generate a unique default name (`"New Group"`, `"New Group 2"`, ...) for a new group.
    pub fn next_default_group_name(&self, domain: GroupDomain) -> String {
        let existing: Vec<String> = match domain {
            GroupDomain::Cad => self
                .ordered_cad_groups()
                .into_iter()
                .map(|(g, _)| g)
                .collect(),
            GroupDomain::Surface => self
                .ordered_surface_groups()
                .into_iter()
                .map(|(g, _)| g)
                .collect(),
        };
        if !existing.iter().any(|g| g.eq_ignore_ascii_case("New Group")) {
            return "New Group".to_string();
        }
        for n in 2..=9999 {
            let candidate = format!("New Group {n}");
            if !existing.iter().any(|g| g.eq_ignore_ascii_case(&candidate)) {
                return candidate;
            }
        }
        "New Group".to_string()
    }

    /// Open the modal dialog to create a new CAD or Surface group.
    pub fn open_new_group_dialog(&mut self, domain: GroupDomain) {
        let default_name = self.next_default_group_name(domain);
        self.group_dialog = Some(GroupDialogState {
            mode: GroupDialogMode::Create { domain },
            input_name: default_name,
            error: None,
        });
    }

    /// Open the modal dialog to rename an existing CAD or Surface group.
    pub fn open_rename_group_dialog(&mut self, domain: GroupDomain, old_name: String) {
        self.group_dialog = Some(GroupDialogState {
            mode: GroupDialogMode::Rename {
                domain,
                old_name: old_name.clone(),
            },
            input_name: old_name,
            error: None,
        });
    }

    /// Generate the next available default CAD layer name inside `group_name`.
    pub fn next_default_cad_layer_name(&self, group_name: &str) -> String {
        let existing: Vec<&str> = self
            .boundaries
            .iter()
            .filter(|b| b.resolved_file_group().eq_ignore_ascii_case(group_name))
            .map(|b| b.name.as_str())
            .collect();
        if !existing.iter().any(|n| n.eq_ignore_ascii_case("New Layer")) {
            return "New Layer".to_string();
        }
        for n in 2..=9999 {
            let candidate = format!("New Layer {n}");
            if !existing.iter().any(|e| e.eq_ignore_ascii_case(&candidate)) {
                return candidate;
            }
        }
        "New Layer".to_string()
    }

    /// Open the modal dialog to create a new empty CAD layer inside `group_name`.
    pub fn open_new_cad_layer_dialog(&mut self, group_name: String) {
        let default_name = self.next_default_cad_layer_name(&group_name);
        self.group_dialog = Some(GroupDialogState {
            mode: GroupDialogMode::CreateLayer { group_name },
            input_name: default_name,
            error: None,
        });
    }

    /// Create a new empty CAD group under `CAD Layers`.
    pub fn create_cad_group(&mut self, name: &str) -> Result<String, AppError> {
        let trimmed = validate_group_name(name)?;
        if self
            .ordered_cad_groups()
            .iter()
            .any(|(g, _)| g.eq_ignore_ascii_case(&trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "CAD group '{trimmed}' already exists"
            )));
        }
        let created = trimmed;
        self.cad_groups.push(created.clone());
        self.selected_tree_item = Some(SelectedTreeItem::CadFile(created.clone()));
        self.status_message = format!("Created CAD group '{created}'.");
        self.last_error = None;
        self.mark_project_dirty();
        Ok(created)
    }

    /// Rename an existing CAD group and reassign all member layers to the new group name.
    /// If backed by an internal `<project>/group/<old>.hvxgrp`, renames the container file on disk.
    pub fn rename_cad_group(&mut self, old_name: &str, new_name: &str) -> Result<String, AppError> {
        self.ensure_cad_group_not_edit_locked(old_name, "rename")?;
        let trimmed = validate_group_name(new_name)?;
        if old_name == trimmed {
            return Ok(trimmed);
        }
        let existing = self.ordered_cad_groups();
        if !existing.iter().any(|(g, _)| g == old_name) {
            return Err(AppError::LayerNotFound(old_name.to_string()));
        }
        if existing
            .iter()
            .any(|(g, _)| g != old_name && g.eq_ignore_ascii_case(&trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "CAD group '{trimmed}' already exists"
            )));
        }

        let renamed = trimmed;
        if let Some(old_path) = self.resolve_deletable_cad_group_hvxgrp(old_name) {
            if let Some(parent) = old_path.parent() {
                let new_file_name = if renamed.to_ascii_lowercase().ends_with(".hvxgrp") {
                    renamed.clone()
                } else {
                    format!("{renamed}.hvxgrp")
                };
                let new_path = parent.join(new_file_name);
                if normalize_path_key(&old_path) != normalize_path_key(&new_path) {
                    if new_path.exists() {
                        return Err(AppError::InvalidParameter(format!(
                            "target group file '{}' already exists on disk",
                            new_path.display()
                        )));
                    }
                    std::fs::rename(&old_path, &new_path).map_err(IoError::Io)?;
                    self.loaded_file_fingerprints.remove(&old_path);
                    self.track_loaded_file_fingerprint(&new_path);
                    let new_origin = self.classify_source_origin(&new_path);
                    let old_key = normalize_path_key(&old_path);
                    for bnd in &mut self.boundaries {
                        if bnd.resolved_file_group() == old_name {
                            if bnd
                                .source_path
                                .as_deref()
                                .is_some_and(|p| normalize_path_key(p) == old_key)
                            {
                                bnd.source_path = Some(new_path.clone());
                                bnd.source_origin = new_origin.clone();
                            }
                            if let Some(ref mut cold) = bnd.hvxgrp_cold_source {
                                if normalize_path_key(&cold.path) == old_key {
                                    cold.path = new_path.clone();
                                }
                            }
                        }
                    }
                    self.refresh_workspace_entries_sync();
                }
            }
        }
        if let Some(slot) = self.cad_groups.iter_mut().find(|g| g.as_str() == old_name) {
            *slot = renamed.clone();
        } else {
            self.cad_groups.push(renamed.clone());
        }
        let mut renamed_member_ids = Vec::new();
        for bnd in &mut self.boundaries {
            if bnd.resolved_file_group() == old_name {
                bnd.file_group_name = Some(renamed.clone());
                renamed_member_ids.push(bnd.id.clone());
            }
        }
        for id in renamed_member_ids {
            self.edit.clear_layer_stack(&id);
        }
        self.rename_tree_item_in_selection(
            &SelectedTreeItem::CadFile(old_name.to_string()),
            SelectedTreeItem::CadFile(renamed.clone()),
        );
        self.status_message = format!("Renamed CAD group '{old_name}' to '{renamed}'.");
        self.last_error = None;
        self.mark_project_dirty();
        Ok(renamed)
    }

    /// Create a new empty Surface group under `Surfaces`.
    pub fn create_surface_group(&mut self, name: &str) -> Result<String, AppError> {
        let trimmed = validate_group_name(name)?;
        if self
            .ordered_surface_groups()
            .iter()
            .any(|(g, _)| g.eq_ignore_ascii_case(&trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "Surface group '{trimmed}' already exists"
            )));
        }
        let created = trimmed;
        self.surface_groups.push(created.clone());
        self.selected_tree_item = Some(SelectedTreeItem::SurfaceGroup(created.clone()));
        self.status_message = format!("Created surface group '{created}'.");
        self.last_error = None;
        self.mark_project_dirty();
        Ok(created)
    }

    /// Rename an existing Surface group and reassign all member surfaces to the new group name.
    /// If backed by an internal `<project>/surface/<old>.hvxsfc`, renames the container file on disk.
    pub fn rename_surface_group(
        &mut self,
        old_name: &str,
        new_name: &str,
    ) -> Result<String, AppError> {
        let trimmed = validate_group_name(new_name)?;
        if old_name == trimmed {
            return Ok(trimmed);
        }
        let existing = self.ordered_surface_groups();
        if !existing.iter().any(|(g, _)| g == old_name) {
            return Err(AppError::LayerNotFound(old_name.to_string()));
        }
        if existing
            .iter()
            .any(|(g, _)| g != old_name && g.eq_ignore_ascii_case(&trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "Surface group '{trimmed}' already exists"
            )));
        }

        let renamed = trimmed;
        if let Some(old_path) = self.resolve_deletable_surface_group_hvxsfc(old_name) {
            if let Some(parent) = old_path.parent() {
                let new_file_name = if renamed.to_ascii_lowercase().ends_with(".hvxsfc") {
                    renamed.clone()
                } else {
                    format!("{renamed}.hvxsfc")
                };
                let new_path = parent.join(new_file_name);
                if normalize_path_key(&old_path) != normalize_path_key(&new_path) {
                    if new_path.exists() {
                        return Err(AppError::InvalidParameter(format!(
                            "target surface group file '{}' already exists on disk",
                            new_path.display()
                        )));
                    }
                    std::fs::rename(&old_path, &new_path).map_err(IoError::Io)?;
                    self.loaded_file_fingerprints.remove(&old_path);
                    self.track_loaded_file_fingerprint(&new_path);
                    let new_origin = self.classify_source_origin(&new_path);
                    let old_key = normalize_path_key(&old_path);
                    for surf in &mut self.surfaces {
                        if surf.resolved_group_name() == old_name {
                            if surf
                                .source_path
                                .as_deref()
                                .is_some_and(|p| normalize_path_key(p) == old_key)
                            {
                                surf.source_path = Some(new_path.clone());
                                surf.source_origin = new_origin.clone();
                            }
                            if let Some(ref mut cold) = surf.hvxsfc_cold_source {
                                if normalize_path_key(&cold.path) == old_key {
                                    cold.path = new_path.clone();
                                }
                            }
                        }
                    }
                    self.refresh_workspace_entries_sync();
                }
            }
        }
        if let Some(slot) = self
            .surface_groups
            .iter_mut()
            .find(|g| g.as_str() == old_name)
        {
            *slot = renamed.clone();
        } else {
            self.surface_groups.push(renamed.clone());
        }
        for surf in &mut self.surfaces {
            if surf.resolved_group_name() == old_name {
                surf.group_name = Some(renamed.clone());
            }
        }
        self.rename_tree_item_in_selection(
            &SelectedTreeItem::SurfaceGroup(old_name.to_string()),
            SelectedTreeItem::SurfaceGroup(renamed.clone()),
        );
        self.status_message = format!("Renamed surface group '{old_name}' to '{renamed}'.");
        self.last_error = None;
        self.mark_project_dirty();
        Ok(renamed)
    }

    /// Unload all surfaces belonging to a Surface group and remove the group.
    pub fn unload_surface_group(&mut self, group_name: &str) -> usize {
        let ids: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| s.resolved_group_name() == group_name)
            .map(|s| s.id.clone())
            .collect();
        let mut removed = 0usize;
        for id in ids {
            if self.unload_surface(&id).is_ok() {
                removed += 1;
            }
        }
        self.surface_groups.retain(|g| g != group_name);
        self.remove_tree_item_from_selection(&SelectedTreeItem::SurfaceGroup(
            group_name.to_string(),
        ));
        self.status_message = if removed > 0 {
            format!("Unloaded surface group '{group_name}' ({removed} surface(s)).")
        } else {
            format!("Removed empty surface group '{group_name}'.")
        };
        removed
    }

    /// Unload all CAD layers belonging to a group in Group 1 (`CAD Layers`) and remove the group.
    pub fn unload_cad_file_group(&mut self, file_group_name: &str) -> usize {
        let removed_paths: Vec<String> = self
            .boundaries
            .iter()
            .filter(|b| b.resolved_file_group() == file_group_name)
            .filter_map(|b| b.source_path.as_deref().map(normalize_path_key))
            .collect();
        let ids: Vec<String> = self
            .boundaries
            .iter()
            .filter(|b| b.resolved_file_group() == file_group_name)
            .map(|b| b.id.clone())
            .collect();
        let mut removed = 0usize;
        for id in ids {
            if self.unload_boundary(&id).is_ok() {
                removed += 1;
            }
        }
        self.cad_groups.retain(|g| g != file_group_name);
        // Drop external_links entries that are no longer referenced by any remaining layer
        // so removed external groups do not reappear on next Save + Open Project.
        if !removed_paths.is_empty() {
            let mut dropped_ids = Vec::new();
            self.external_links.retain(|link| {
                let AssetOrigin::External { abs_path, .. } = &link.origin else {
                    return true;
                };
                let key = normalize_path_key(Path::new(abs_path));
                if !removed_paths.iter().any(|p| p == &key) {
                    return true;
                }
                let still_used = self.boundaries.iter().any(|b| {
                    b.source_path
                        .as_deref()
                        .is_some_and(|p| normalize_path_key(p) == key)
                }) || self.surfaces.iter().any(|s| {
                    s.source_path
                        .as_deref()
                        .is_some_and(|p| normalize_path_key(p) == key)
                });
                if !still_used {
                    dropped_ids.push(link.id.clone());
                }
                still_used
            });
            for id in dropped_ids {
                self.external_link_statuses.remove(&id);
            }
        }
        self.remove_tree_item_from_selection(&SelectedTreeItem::CadFile(
            file_group_name.to_string(),
        ));
        self.status_message = if removed > 0 {
            format!("Unloaded CAD group '{file_group_name}' ({removed} layer(s)).")
        } else {
            format!("Removed empty CAD group '{file_group_name}'.")
        };
        removed
    }

    /// Rebuild a CAD layer's line and point geometry in GPU managers after a color/style change.
    pub fn sync_boundary_layer_color(&mut self, boundary_id: &str) -> Result<(), AppError> {
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == boundary_id)
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
        if !bnd.visible {
            self.line_manager
                .remove_overlay(&bnd.id, LineKind::Boundary);
            self.point_manager.remove_layer(&bnd.id);
            self.vertex_manager
                .remove_layer(&boundary_vertex_key(&bnd.id));
            return Ok(());
        }
        let geom = build_cad_layer_lines(
            bnd,
            origin,
            &self.selection.hidden_elements,
            &self.selection.visual_overrides,
        );
        if geom.is_empty() {
            self.line_manager
                .remove_overlay(&bnd.id, LineKind::Boundary);
        } else {
            self.line_manager
                .upsert_overlay(bnd.id.clone(), LineKind::Boundary, geom, true);
        }
        let pt_geom = build_cad_layer_points(
            bnd,
            origin,
            &self.selection.hidden_elements,
            &self.selection.visual_overrides,
        );
        if pt_geom.is_empty() {
            self.point_manager.remove_layer(&bnd.id);
        } else {
            self.point_manager
                .upsert_layer(bnd.id.clone(), pt_geom, true);
        }
        let vkey = boundary_vertex_key(&bnd.id);
        if self.show_vertices && bnd.display_visible {
            let vtx_geom = build_cad_layer_vertices(bnd, origin, &self.selection.hidden_elements);
            if vtx_geom.is_empty() {
                self.vertex_manager.remove_layer(&vkey);
            } else {
                self.vertex_manager.upsert_layer(vkey, vtx_geom, true);
            }
        } else {
            self.vertex_manager.remove_layer(&vkey);
        }
        self.mark_project_dirty();
        Ok(())
    }

    /// Fit camera cleanly to a single closed polygon feature inside a CAD layer.
    pub fn zoom_to_boundary_feature(
        &mut self,
        boundary_id: &str,
        feature_id: u32,
        aspect: f64,
    ) -> Result<(), AppError> {
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == boundary_id)
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
        let feat = bnd
            .features
            .iter()
            .find(|f| f.id == feature_id)
            .ok_or_else(|| {
                AppError::InvalidParameter(format!("polygon #{feature_id} not found"))
            })?;
        let bounds = feat.aabb_3d(bnd.elevation_z);
        self.camera.fit_to_bounds(bounds, aspect)?;
        self.status_message = format!("Zoomed to polygon #{} '{}'.", feat.id, feat.label);
        Ok(())
    }

    /// Unload a single imported surface layer, releasing its GPU mesh/line buffers and clearing
    /// all stale references in volume, section, overdig, and picking state.
    pub fn unload_surface(&mut self, layer_id: &str) -> Result<String, AppError> {
        let idx = self
            .surfaces
            .iter()
            .position(|s| s.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        let removed = self.surfaces.remove(idx);

        self.mesh_manager.remove_layer(&removed.id);
        self.line_manager.remove_layer_overlays(&removed.id);
        self.vertex_manager
            .remove_layer(&surface_vertex_key(&removed.id));

        // Clear overdig design references pointing to the unloaded surface.
        let mut resync_ids = Vec::new();
        for surf in &mut self.surfaces {
            if surf.overdig_design_layer_id.as_deref() == Some(removed.id.as_str()) {
                surf.overdig_design_layer_id = None;
                surf.overdig_computed_for = None;
                if surf.color_choice == SurfaceColorChoice::OverdigDeviation {
                    surf.color_choice = SurfaceColorChoice::Solid;
                }
                resync_ids.push(surf.id.clone());
            }
        }
        for sid in resync_ids {
            let _ = self.sync_surface_layer(&sid);
        }

        // Clear picking & interaction references.
        if self
            .hover_pick
            .as_ref()
            .is_some_and(|p| p.layer_id == removed.id)
        {
            self.hover_pick = None;
        }
        if self
            .last_click_pick
            .as_ref()
            .is_some_and(|p| p.layer_id == removed.id)
        {
            self.last_click_pick = None;
        }

        // Clear section & volume references.
        if self.section.topo_layer_id.as_deref() == Some(removed.id.as_str()) {
            self.section.topo_layer_id = None;
        }
        if self.section.pit_base_layer_id.as_deref() == Some(removed.id.as_str()) {
            self.section.pit_base_layer_id = None;
        }
        for seam in &mut self.section.seams {
            if seam.roof_layer_id.as_deref() == Some(removed.id.as_str()) {
                seam.roof_layer_id = None;
            }
            if seam.floor_layer_id.as_deref() == Some(removed.id.as_str()) {
                seam.floor_layer_id = None;
            }
        }
        if self.volume.cut_fill_top_id.as_deref() == Some(removed.id.as_str()) {
            self.volume.cut_fill_top_id = None;
        }
        if self.volume.cut_fill_bottom_id.as_deref() == Some(removed.id.as_str()) {
            self.volume.cut_fill_bottom_id = None;
        }
        if self.volume.sr_topo_id.as_deref() == Some(removed.id.as_str()) {
            self.volume.sr_topo_id = None;
        }
        if self.volume.sr_pit_base_id.as_deref() == Some(removed.id.as_str()) {
            self.volume.sr_pit_base_id = None;
        }
        for seam in &mut self.volume.sr_seams {
            if seam.roof_layer_id.as_deref() == Some(removed.id.as_str()) {
                seam.roof_layer_id = None;
            }
            if seam.floor_layer_id.as_deref() == Some(removed.id.as_str()) {
                seam.floor_layer_id = None;
            }
        }
        if self.volume.overdig_actual_id.as_deref() == Some(removed.id.as_str()) {
            self.volume.overdig_actual_id = None;
        }
        if self.volume.overdig_design_id.as_deref() == Some(removed.id.as_str()) {
            self.volume.overdig_design_id = None;
        }

        for bnd in &mut self.boundaries {
            if bnd.built_surface_id.as_deref() == Some(removed.id.as_str()) {
                bnd.built_surface_id = None;
            }
        }
        self.display_order.retain(|id| id != &removed.id);
        self.remove_surface_from_all_viewports(&removed.id);
        self.remove_tree_item_from_selection(&SelectedTreeItem::Surface(removed.id.clone()));
        if self.surfaces.is_empty() && self.boundaries.is_empty() {
            self.reset_empty_scene_state();
        }
        self.status_message = format!("Unloaded surface '{}'.", removed.name);
        self.last_error = None;
        self.mark_project_dirty();
        Ok(removed.name)
    }

    /// Unload a single imported boundary layer, releasing its GPU overlay and restoring
    /// base TINs on any surface previously cropped by this boundary.
    pub fn unload_boundary(&mut self, layer_id: &str) -> Result<String, AppError> {
        self.ensure_cad_layer_not_edit_locked(layer_id, "remove")?;
        let idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        let removed = self.boundaries.remove(idx);
        self.edit.clear_layer_stack(&removed.id);

        self.line_manager.remove_layer_overlays(&removed.id);
        self.point_manager.remove_layer(&removed.id);
        self.vertex_manager
            .remove_layer(&boundary_vertex_key(&removed.id));
        if self
            .element_inspect
            .selected_elements
            .iter()
            .any(|e| e.layer_id == removed.id)
        {
            self.element_inspect
                .selected_elements
                .retain(|e| e.layer_id != removed.id);
            self.sync_viewport_selection_overlay();
        }
        self.selection.prune_layer(&removed.id);
        self.sync_hidden_ghost_overlay();

        match &mut self.interaction_mode {
            InteractionMode::PickVolumeBoundary { selected, .. }
            | InteractionMode::PickSurfaceCropBoundary { selected } => {
                selected.retain(|(bid, _)| bid != &removed.id);
            }
            _ => {}
        }
        if let Some(dialog) = self.build_tin_dialog.as_mut() {
            dialog
                .crop_picked_polygons
                .retain(|p| p.layer_id != removed.id);
        }

        // Clear volume boundary entries referencing the unloaded layer.
        self.volume
            .cut_fill_boundaries
            .entries
            .retain(|e| e.boundary_layer_id != removed.id);
        self.volume
            .sr_boundaries
            .entries
            .retain(|e| e.boundary_layer_id != removed.id);
        self.volume
            .overdig_boundaries
            .entries
            .retain(|e| e.boundary_layer_id != removed.id);

        self.display_order.retain(|id| id != &removed.id);
        self.remove_boundary_from_all_viewports(&removed.id);
        self.remove_tree_item_from_selection(&SelectedTreeItem::CadLayer(removed.id.clone()));
        if self.surfaces.is_empty() && self.boundaries.is_empty() {
            self.reset_empty_scene_state();
        }
        self.status_message = format!("Unloaded CAD layer '{}'.", removed.name);
        self.last_error = None;
        self.mark_project_dirty();
        Ok(removed.name)
    }

    /// Unload all imported surfaces, boundaries, overlays, and derived results cleanly.
    pub fn unload_all(&mut self) {
        let surface_count = self.surfaces.len();
        let boundary_count = self.boundaries.len();
        self.surfaces.clear();
        self.boundaries.clear();
        self.cad_groups.clear();
        self.surface_groups.clear();
        for vp in &mut self.viewports {
            vp.surface_ids.clear();
            vp.boundary_ids.clear();
            vp.cad_groups.clear();
            vp.surface_groups.clear();
            vp.display_order.clear();
            vp.selected_tree_item = None;
            vp.selected_tree_items.clear();
            vp.selection_anchor = None;
        }
        self.edit.clear_all();
        self.clear_tree_selection();
        self.display_order.clear();
        self.mesh_manager = MeshLayerManager::new();
        self.line_manager = LineLayerManager::new();
        self.point_manager = PointLayerManager::new();
        self.vertex_manager = PointLayerManager::new();
        self.element_inspect.selected_elements.clear();
        self.element_inspect.selected_dot_cache.clear();
        self.selection.clear_session_data();
        self.reset_empty_scene_state();
        self.last_import_report = None;
        self.diagnostics.focused_point = None;
        self.volume = VolumePanelState::default();
        self.batch_section = BatchSectionUiState::default();
        self.status_message = format!(
            "Unloaded all data ({surface_count} surface(s), {boundary_count} boundary layer(s))."
        );
        self.last_error = None;
    }

    fn reset_empty_scene_state(&mut self) {
        self.project_origin = None;
        self.interaction_mode = InteractionMode::Navigate;
        self.pivot_world = None;
        self.show_pivot_axis = false;
        self.is_orbiting = false;
        self.zoom_window_start = None;
        self.draw_box_start = None;
        self.pick_box_drag = None;
        self.hover_pick = None;
        self.last_click_pick = None;
        self.measure_start = None;
        self.measure_end = None;
        self.measure_result = None;
        self.section = SectionUiState::default();
        self.line_manager.remove_layer_overlays(MEASURE_OVERLAY_ID);
        self.line_manager
            .remove_layer_overlays(SECTION_LINE_OVERLAY_ID);
        self.line_manager
            .remove_layer_overlays(ISSUE_MARKER_OVERLAY_ID);
    }

    /// Active 3D rotation pivot in full `f64` UTM world space (explicit `C` pivot, or camera target).
    #[inline]
    pub fn active_pivot_world(&self) -> Vec3 {
        self.pivot_world
            .unwrap_or_else(|| self.camera.target_world())
    }

    /// Orbit the camera around the persistent 3D `pivot_world` (if set) or around `camera.target_rtc`.
    pub fn orbit_camera_around_pivot(&mut self, delta_yaw_rad: f64, delta_pitch_rad: f64) {
        if let Some(pivot) = self.pivot_world {
            let origin = self.camera.project_origin;
            let pivot_rtc = glam::DVec3::new(
                pivot.x - origin[0],
                pivot.y - origin[1],
                pivot.z - origin[2],
            );
            self.camera
                .orbit_around_pivot_rtc(pivot_rtc, delta_yaw_rad, delta_pitch_rad);
        } else {
            self.camera.orbit(delta_yaw_rad, delta_pitch_rad);
        }
    }

    /// Set the 3D orbit pivot to an exact `f64` world point without shifting the current camera view.
    pub fn set_pivot_center_world(&mut self, world: Vec3) {
        self.set_pivot_center_world_with_kind(world, "point");
    }

    fn set_pivot_center_world_with_kind(&mut self, world: Vec3, snap_kind: &str) {
        if !world.is_finite() {
            return;
        }
        let was_unset = self.pivot_world.is_none();
        self.pivot_world = Some(world);
        if was_unset {
            self.show_pivot_axis = true;
        }
        self.status_message = format!(
            "Pivot set ({snap_kind}): E={:.3} m, N={:.3} m, Z={:.3} m",
            world.x, world.y, world.z
        );
    }

    /// Set the 3D orbit pivot from a viewport screen coordinate (`C` key) by snapping to visible 3D
    /// entities under the cursor with strict priority:
    /// 1. Nearest visible vertex/point (TIN surface, boundary polygon, or raw CAD points/strings/3DFACE) within screen snap radius
    /// 2. Exact `f64` 3D surface triangle hit
    /// 3. Nearest visible segment/edge (boundary polygon or raw CAD strings/3DFACE) within screen snap radius
    /// 4. When no visible surface exists: nearest visible CAD vertex/point or segment/polygon edge anywhere in view
    /// 5. Fallback horizontal plane at current pivot elevation `Z`
    pub fn set_pivot_from_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<Vec3, AppError> {
        const VERTEX_SNAP_RADIUS_PX: f64 = 16.0;
        const EDGE_SNAP_RADIUS_PX: f64 = 12.0;
        const VERTEX_OVER_EDGE_BIAS_PX: f64 = 4.0;

        if !viewport_w.is_finite()
            || !viewport_h.is_finite()
            || viewport_w <= 0.0
            || viewport_h <= 0.0
        {
            return Err(AppError::InvalidParameter(
                "viewport dimensions must be finite and > 0".to_string(),
            ));
        }

        let has_visible_surface = self
            .surfaces
            .iter()
            .any(|s| s.visible && (s.show_mesh || s.show_wireframe || s.show_breaklines));
        let surface_hit = self.pick_screen_f64(screen_x, screen_y, viewport_w, viewport_h)?;
        let vp = self
            .camera
            .view_proj_reverse_z_f64(viewport_w / viewport_h)?;
        let origin = self.camera.project_origin;
        let max_eye_dist = surface_hit.as_ref().map(|h| h.t * 1.005 + 0.25);

        let project_f64 = |w: Vec3| -> Option<(f64, f64)> {
            let p_rtc = glam::DVec4::new(w.x - origin[0], w.y - origin[1], w.z - origin[2], 1.0);
            let clip = vp * p_rtc;
            if !clip.w.is_finite() || clip.w <= 1e-6 {
                return None;
            }
            let ndc_z = clip.z / clip.w;
            if !(0.0..=1.0).contains(&ndc_z) {
                return None;
            }
            let sx = ((clip.x / clip.w) + 1.0) * 0.5 * viewport_w;
            let sy = (1.0 - (clip.y / clip.w)) * 0.5 * viewport_h;
            Some((sx, sy))
        };

        // Priority 1: Visible vertex/point snap (surfaces + boundaries + raw CAD entities).
        let snap_r2 = VERTEX_SNAP_RADIUS_PX * VERTEX_SNAP_RADIUS_PX;
        let mut best_vertex: Option<(Vec3, f64, f64)> = None; // (world, screen_dist_sq, eye_dist)
        let mut best_any_vertex: Option<(Vec3, f64, f64)> = None;

        let update_vertex =
            |slot: &mut Option<(Vec3, f64, f64)>, w: Vec3, d2: f64, eye_dist: f64| {
                let better = match *slot {
                    None => true,
                    Some((_, best_d2, best_eye)) => {
                        if (d2 - best_d2).abs() < 1.0 {
                            eye_dist < best_eye
                        } else {
                            d2 < best_d2
                        }
                    }
                };
                if better {
                    *slot = Some((w, d2, eye_dist));
                }
            };

        let mut consider_vertex = |w: Vec3, track_unbounded: bool| {
            if !w.is_finite() {
                return;
            }
            let Some((sx, sy)) = project_f64(w) else {
                return;
            };
            let dx = sx - screen_x;
            let dy = sy - screen_y;
            let d2 = dx * dx + dy * dy;
            let eye_dist = self.camera.view_depth_world(w);
            if track_unbounded {
                update_vertex(&mut best_any_vertex, w, d2, eye_dist);
            }
            if d2 > snap_r2 {
                return;
            }
            if let Some(limit) = max_eye_dist {
                if eye_dist > limit {
                    return;
                }
            }
            update_vertex(&mut best_vertex, w, d2, eye_dist);
        };

        for surf in &self.surfaces {
            if !surf.visible || !(surf.show_mesh || surf.show_wireframe || surf.show_breaklines) {
                continue;
            }
            if let Some(tin) = surf.active_tin() {
                for &[x, y, z] in &tin.vertices {
                    consider_vertex(Vec3::new(x, y, z), false);
                }
            }
        }
        for bnd in &self.boundaries {
            if !bnd.visible {
                continue;
            }
            for feat in &bnd.features {
                for (i, &p) in feat.polygon.exterior.iter().enumerate() {
                    consider_vertex(
                        Vec3::new(p.x, p.y, feat.exterior_vertex_z(i, bnd.elevation_z)),
                        !has_visible_surface,
                    );
                }
                for (hole_idx, hole) in feat.polygon.holes.iter().enumerate() {
                    for (i, &p) in hole.iter().enumerate() {
                        consider_vertex(
                            Vec3::new(p.x, p.y, feat.hole_vertex_z(hole_idx, i, bnd.elevation_z)),
                            !has_visible_surface,
                        );
                    }
                }
            }
            if let Some(ref raw) = bnd.raw_data {
                for &pt in &raw.points.points {
                    consider_vertex(pt, !has_visible_surface);
                }
                for poly in &raw.strings.polylines {
                    for &pt in &poly.vertices {
                        consider_vertex(pt, !has_visible_surface);
                    }
                }
                for &pt in &raw.mesh.vertices {
                    consider_vertex(pt, !has_visible_surface);
                }
            }
        }

        if let Some((v, _, _)) = best_vertex {
            self.set_pivot_center_world_with_kind(v, "vertex");
            return Ok(v);
        }

        // Priority 2: Exact 3D surface triangle hit.
        if let Some(hit) = surface_hit {
            self.set_pivot_center_world_with_kind(hit.point, "surface");
            return Ok(hit.point);
        }

        // Priority 3: Nearest visible segment/edge (boundary polygons + raw CAD strings/3DFACE).
        let edge_r2 = EDGE_SNAP_RADIUS_PX * EDGE_SNAP_RADIUS_PX;
        let mut best_edge: Option<(Vec3, f64)> = None;
        let mut best_any_edge: Option<(Vec3, f64)> = None;
        let mut consider_segment = |a3: Vec3, b3: Vec3| {
            if !a3.is_finite() || !b3.is_finite() {
                return;
            }
            let (Some((ax, ay)), Some((bx, by))) = (project_f64(a3), project_f64(b3)) else {
                return;
            };
            let abx = bx - ax;
            let aby = by - ay;
            let len2 = abx * abx + aby * aby;
            let u = if len2 > 1e-12 {
                (((screen_x - ax) * abx + (screen_y - ay) * aby) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let px = ax + abx * u;
            let py = ay + aby * u;
            let d2 = (px - screen_x).powi(2) + (py - screen_y).powi(2);
            let need_pt = d2 <= edge_r2
                || (!has_visible_surface && best_any_edge.is_none_or(|(_, bd2)| d2 < bd2));
            if !need_pt {
                return;
            }
            let pt = Vec3::new(
                a3.x + (b3.x - a3.x) * u,
                a3.y + (b3.y - a3.y) * u,
                a3.z + (b3.z - a3.z) * u,
            );
            if !has_visible_surface && best_any_edge.is_none_or(|(_, bd2)| d2 < bd2) {
                best_any_edge = Some((pt, d2));
            }
            if d2 <= edge_r2 && best_edge.is_none_or(|(_, bd2)| d2 < bd2) {
                best_edge = Some((pt, d2));
            }
        };

        let consider_ring =
            |ring: &[Vec2],
             ring_z: &[f64],
             fallback_z: f64,
             consider_segment: &mut dyn FnMut(Vec3, Vec3)| {
                if ring.len() < 2 {
                    return;
                }
                let z_at = |idx: usize| {
                    ring_z
                        .get(idx)
                        .copied()
                        .filter(|z| z.is_finite())
                        .unwrap_or(fallback_z)
                };
                for i in 0..ring.len() {
                    let next = (i + 1) % ring.len();
                    let a2 = ring[i];
                    let b2 = ring[next];
                    consider_segment(
                        Vec3::new(a2.x, a2.y, z_at(i)),
                        Vec3::new(b2.x, b2.y, z_at(next)),
                    );
                }
            };

        for bnd in &self.boundaries {
            if !bnd.visible {
                continue;
            }
            for feat in &bnd.features {
                consider_ring(
                    &feat.polygon.exterior,
                    &feat.exterior_z,
                    bnd.elevation_z,
                    &mut consider_segment,
                );
                for (hole_idx, hole) in feat.polygon.holes.iter().enumerate() {
                    let hole_z = feat.holes_z.get(hole_idx).map(Vec::as_slice).unwrap_or(&[]);
                    consider_ring(hole, hole_z, bnd.elevation_z, &mut consider_segment);
                }
            }
            if let Some(ref raw) = bnd.raw_data {
                for poly in &raw.strings.polylines {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    for pair in poly.vertices.windows(2) {
                        consider_segment(pair[0], pair[1]);
                    }
                    if poly.closed && poly.vertices.len() >= 3 {
                        if let (Some(&last), Some(&first)) =
                            (poly.vertices.last(), poly.vertices.first())
                        {
                            consider_segment(last, first);
                        }
                    }
                }
                for &[i0, i1, i2] in &raw.mesh.triangles {
                    if let (Some(&v0), Some(&v1), Some(&v2)) = (
                        raw.mesh.vertices.get(i0 as usize),
                        raw.mesh.vertices.get(i1 as usize),
                        raw.mesh.vertices.get(i2 as usize),
                    ) {
                        consider_segment(v0, v1);
                        consider_segment(v1, v2);
                        consider_segment(v2, v0);
                    }
                }
            }
        }

        if let Some((pt, _)) = best_edge {
            self.set_pivot_center_world_with_kind(pt, "edge");
            return Ok(pt);
        }

        // Priority 4: No visible surface — auto-snap to nearest visible CAD vertex/point or segment.
        if !has_visible_surface {
            match (best_any_vertex, best_any_edge) {
                (Some((v, vd2, _)), Some((e, ed2))) => {
                    if vd2.sqrt() <= ed2.sqrt() + VERTEX_OVER_EDGE_BIAS_PX {
                        self.set_pivot_center_world_with_kind(v, "vertex");
                        return Ok(v);
                    }
                    self.set_pivot_center_world_with_kind(e, "edge");
                    return Ok(e);
                }
                (Some((v, _, _)), None) => {
                    self.set_pivot_center_world_with_kind(v, "vertex");
                    return Ok(v);
                }
                (None, Some((e, _))) => {
                    self.set_pivot_center_world_with_kind(e, "edge");
                    return Ok(e);
                }
                (None, None) => {}
            }
        }

        // Priority 5: Fallback horizontal plane at active pivot elevation Z.
        let ray = self
            .camera
            .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
        let target_z = self.active_pivot_world().z;
        if ray.direction.z.abs() > 1e-9 {
            let t = (target_z - ray.origin.z) / ray.direction.z;
            if t.is_finite() && t > 0.0 {
                let pt = Vec3::new(
                    ray.origin.x + ray.direction.x * t,
                    ray.origin.y + ray.direction.y * t,
                    target_z,
                );
                if pt.is_finite() {
                    self.set_pivot_center_world_with_kind(pt, "plane");
                    return Ok(pt);
                }
            }
        }

        let fallback = self.active_pivot_world();
        self.set_pivot_center_world_with_kind(fallback, "plane");
        Ok(fallback)
    }

    /// Synchronize a surface layer's visibility, color/shading style, and line overlays to GPU managers.
    ///
    /// Toggling visibility, solid/hypsometric color, shading, wireframe, breaklines, or contours
    /// NEVER marks the filled mesh `mesh_dirty` (`DEC-011`). Only switching the overdig design
    /// reference surface rebuilds chunk vertices to bake per-vertex `dz`.
    pub fn sync_surface_layer(&mut self, layer_id: &str) -> Result<(), AppError> {
        let idx = self
            .surfaces
            .iter()
            .position(|s| s.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;

        let displayed = self.surfaces[idx].is_displayed();
        if !displayed {
            self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
            self.surfaces[idx].last_access_tick = self.surface_cache_tick;
            let _ = self.mesh_manager.set_visibility(layer_id, false);
            let _ = self
                .line_manager
                .set_visibility(layer_id, LineKind::Wireframe, false);
            let _ = self
                .line_manager
                .set_visibility(layer_id, LineKind::Breaklines, false);
            let _ = self
                .line_manager
                .set_visibility(layer_id, LineKind::ContourMajor, false);
            let _ = self
                .line_manager
                .set_visibility(layer_id, LineKind::ContourMinor, false);
            let _ = self
                .vertex_manager
                .set_visibility(&surface_vertex_key(layer_id), false);
            self.enforce_surface_warm_cache_budget();
            self.mark_project_dirty();
            return Ok(());
        }

        // Displayed: auto-hydrate Cold `.hvxsfc` surfaces on demand.
        if self.surfaces[idx].tin.is_none() {
            self.hydrate_surface_layer(layer_id)?;
        } else {
            self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
            self.surfaces[idx].last_access_tick = self.surface_cache_tick;
        }

        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);

        // 1. Check whether OverdigDeviation needs per-vertex deviation recomputation.
        let needs_overdig_rebuild = self.surfaces[idx].color_choice
            == SurfaceColorChoice::OverdigDeviation
            && self.surfaces[idx].overdig_design_layer_id
                != self.surfaces[idx].overdig_computed_for;

        if needs_overdig_rebuild {
            let design_id = self.surfaces[idx].overdig_design_layer_id.clone();
            if let Some(ref did) = design_id {
                let _ = self.ensure_surface_hydrated(did);
            }
            let deviations: Option<Vec<f64>> = if let Some(ref did) = design_id {
                if let Some(design_idx) = self.surfaces.iter().position(|s| s.id == *did) {
                    if let (Some(actual_tin), Some(design_tin), Some(design_bvh)) = (
                        self.surfaces[idx].active_tin(),
                        self.surfaces[design_idx].active_tin(),
                        self.surfaces[design_idx].active_bvh(),
                    ) {
                        let mut devs = Vec::with_capacity(actual_tin.vertices.len());
                        for &[e, n, z] in &actual_tin.vertices {
                            let dz = match pick_vertical(design_tin, design_bvh, e, n)? {
                                Some(hit) => z - hit.point.z,
                                None => 0.0,
                            };
                            devs.push(dz);
                        }
                        Some(devs)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

            let surf = &mut self.surfaces[idx];
            if let Some(tin) = surf.active_tin() {
                let chunks = build_spatial_chunks(
                    tin,
                    deviations.as_deref(),
                    &ChunkBuildOptions::new(origin),
                )?;
                let color_mode = surf.resolved_color_mode();
                self.mesh_manager.upsert_layer(
                    surf.id.clone(),
                    chunks,
                    origin[2],
                    surf.show_mesh,
                    color_mode,
                    surf.shading_mode,
                );
                surf.overdig_computed_for = design_id;
            }
        } else {
            let surf = &self.surfaces[idx];
            if self
                .mesh_manager
                .set_visibility(&surf.id, surf.show_mesh)
                .is_err()
            {
                if let Some(tin) = surf.active_tin() {
                    let chunks = build_spatial_chunks(tin, None, &ChunkBuildOptions::new(origin))?;
                    let color_mode = surf.resolved_color_mode();
                    self.mesh_manager.upsert_layer(
                        surf.id.clone(),
                        chunks,
                        origin[2],
                        surf.show_mesh,
                        color_mode,
                        surf.shading_mode,
                    );
                }
            } else {
                let _ = self.mesh_manager.set_style(
                    &surf.id,
                    surf.resolved_color_mode(),
                    surf.shading_mode,
                );
            }
        }

        // 2. Sync independent line overlays (never touches mesh_manager.mesh_dirty).
        let surf = &mut self.surfaces[idx];
        let wf_visible = surf.show_wireframe;
        if wf_visible
            && (!surf.wireframe_built
                || !self
                    .line_manager
                    .has_renderable_overlay(&surf.id, LineKind::Wireframe))
        {
            if let Some(tin) = surf.active_tin() {
                let geom = build_wireframe_lines(tin, origin, surf.wireframe_color);
                self.line_manager
                    .upsert_overlay(surf.id.clone(), LineKind::Wireframe, geom, true);
                surf.wireframe_built = true;
            }
        } else if surf.wireframe_built {
            let _ = self
                .line_manager
                .set_visibility(&surf.id, LineKind::Wireframe, wf_visible);
        }

        let bl_visible = surf.show_breaklines;
        if bl_visible
            && (!surf.breaklines_built
                || !self
                    .line_manager
                    .has_renderable_overlay(&surf.id, LineKind::Breaklines))
        {
            if let Some(tin) = surf.active_tin() {
                let geom = build_breakline_lines(tin, origin, surf.breakline_color);
                self.line_manager
                    .upsert_overlay(surf.id.clone(), LineKind::Breaklines, geom, true);
                surf.breaklines_built = true;
            }
        } else if surf.breaklines_built {
            let _ = self
                .line_manager
                .set_visibility(&surf.id, LineKind::Breaklines, bl_visible);
        }

        let ct_visible = surf.show_contours;
        let interval = surf.contour_interval;
        let major_interval = surf.contour_major_interval;
        if ct_visible {
            if !interval.is_finite() || interval <= 0.0 {
                return Err(AppError::InvalidParameter(
                    "contour interval must be finite and > 0".to_string(),
                ));
            }
            let key = (interval.to_bits(), major_interval.to_bits());
            let has_contours = self
                .line_manager
                .has_renderable_overlay(&surf.id, LineKind::ContourMajor)
                || self
                    .line_manager
                    .has_renderable_overlay(&surf.id, LineKind::ContourMinor);
            if surf.contours_built_for != Some(key) || !has_contours {
                if let Some(tin) = surf.active_tin() {
                    let opts = ContourOptions {
                        interval,
                        major_interval: if major_interval.is_finite() && major_interval > 0.0 {
                            Some(major_interval)
                        } else {
                            None
                        },
                        z_min: None,
                        z_max: None,
                    };
                    let contours = extract_contours(tin, &opts)?;
                    let (major_geom, minor_geom) = build_contour_lines(
                        &contours,
                        origin,
                        surf.contour_major_color,
                        surf.contour_minor_color,
                    );
                    self.line_manager.upsert_overlay(
                        surf.id.clone(),
                        LineKind::ContourMajor,
                        major_geom,
                        true,
                    );
                    self.line_manager.upsert_overlay(
                        surf.id.clone(),
                        LineKind::ContourMinor,
                        minor_geom,
                        true,
                    );
                    surf.contours_built_for = Some(key);
                }
            } else {
                self.line_manager
                    .set_visibility(&surf.id, LineKind::ContourMajor, true)?;
                self.line_manager
                    .set_visibility(&surf.id, LineKind::ContourMinor, true)?;
            }
        } else if surf.contours_built_for.is_some() {
            self.line_manager
                .set_visibility(&surf.id, LineKind::ContourMajor, false)?;
            self.line_manager
                .set_visibility(&surf.id, LineKind::ContourMinor, false)?;
        }

        // Invalidate cached surface vertices so crop/color/wireframe changes never leave stale nodes.
        self.vertex_manager
            .remove_layer(&surface_vertex_key(layer_id));
        self.sync_surface_vertices(layer_id);
        self.mark_project_dirty();
        Ok(())
    }

    /// Synchronize a boundary / CAD layer's visibility with 3-tier Hot/Warm/Cold residency:
    /// - Visible: hydrates Cold `.dgn` layers on demand and builds GPU line overlay lazily.
    /// - Hidden: immediately drops GPU/CPU line overlay and enforces the Warm RAM LRU budget.
    pub fn sync_boundary_layer(&mut self, boundary_id: &str) -> Result<(), AppError> {
        let idx = self
            .boundaries
            .iter()
            .position(|b| b.id == boundary_id)
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
        let visible = self.boundaries[idx].visible;
        let display_visible = self.boundaries[idx].display_visible;
        if visible {
            if !display_visible {
                // Temporarily muted via Display tab lamp: keep GPU/Warm resources resident, just hide.
                let _ = self
                    .line_manager
                    .set_visibility(boundary_id, LineKind::Boundary, false);
                let _ = self.point_manager.set_visibility(boundary_id, false);
                let _ = self
                    .vertex_manager
                    .set_visibility(&boundary_vertex_key(boundary_id), false);
                return Ok(());
            }
            let had_origin = self.project_origin.is_some();
            let hydrated = self.hydrate_cad_layer(boundary_id)?;
            self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
            self.boundaries[idx].last_access_tick = self.cad_cache_tick;

            let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
            if !self
                .line_manager
                .has_renderable_overlay(boundary_id, LineKind::Boundary)
            {
                let geom = build_cad_layer_lines(
                    &self.boundaries[idx],
                    origin,
                    &self.selection.hidden_elements,
                    &self.selection.visual_overrides,
                );
                if !geom.is_empty() {
                    self.line_manager.upsert_overlay(
                        boundary_id.to_string(),
                        LineKind::Boundary,
                        geom,
                        true,
                    );
                }
            } else {
                self.line_manager
                    .set_visibility(boundary_id, LineKind::Boundary, true)?;
            }

            if !self.point_manager.has_renderable_layer(boundary_id) {
                let pt_geom = build_cad_layer_points(
                    &self.boundaries[idx],
                    origin,
                    &self.selection.hidden_elements,
                    &self.selection.visual_overrides,
                );
                if !pt_geom.is_empty() {
                    self.point_manager
                        .upsert_layer(boundary_id.to_string(), pt_geom, true);
                }
            } else {
                self.point_manager.set_visibility(boundary_id, true)?;
            }
            if hydrated && !had_origin {
                let _ = self.fit_camera_to_visible(16.0 / 9.0);
            }
            self.sync_boundary_vertices(boundary_id);
        } else {
            // Drop GPU + CPU line & point overlays immediately when hidden so hidden layers cost 0 bytes.
            self.line_manager
                .remove_overlay(boundary_id, LineKind::Boundary);
            self.point_manager.remove_layer(boundary_id);
            self.vertex_manager
                .remove_layer(&boundary_vertex_key(boundary_id));
            self.enforce_cad_warm_cache_budget();
        }
        if !self.element_inspect.selected_elements.is_empty() {
            self.sync_viewport_selection_overlay();
        }
        self.sync_display_order();
        self.mark_project_dirty();
        Ok(())
    }

    /// Enable or disable viewport vertex highlight mode (`V` shortcut / Graphics ribbon toggle).
    pub fn set_show_vertices(&mut self, show: bool) {
        self.show_vertices = show;
        if show {
            self.sync_all_visible_vertices();
            self.status_message = "Vertices ON (V)".to_string();
        } else {
            self.vertex_manager.set_all_visibility(false);
            self.status_message = "Vertices OFF (V)".to_string();
        }
    }

    /// Toggle viewport vertex highlight mode (`V` shortcut / Graphics ribbon toggle).
    pub fn toggle_vertices(&mut self) {
        self.set_show_vertices(!self.show_vertices);
    }

    fn sync_boundary_vertices(&mut self, boundary_id: &str) {
        let key = boundary_vertex_key(boundary_id);
        let Some(bnd) = self.boundaries.iter().find(|b| b.id == boundary_id) else {
            self.vertex_manager.remove_layer(&key);
            return;
        };
        if !bnd.visible {
            self.vertex_manager.remove_layer(&key);
            return;
        }
        if !self.show_vertices || !bnd.display_visible {
            let _ = self.vertex_manager.set_visibility(&key, false);
            return;
        }
        if !self.vertex_manager.has_renderable_layer(&key) {
            let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
            let geom = build_cad_layer_vertices(bnd, origin, &self.selection.hidden_elements);
            if !geom.is_empty() {
                self.vertex_manager.upsert_layer(key, geom, true);
            }
        } else {
            let _ = self.vertex_manager.set_visibility(&key, true);
        }
    }

    fn sync_surface_vertices(&mut self, layer_id: &str) {
        let key = surface_vertex_key(layer_id);
        let Some(surf) = self.surfaces.iter().find(|s| s.id == layer_id) else {
            self.vertex_manager.remove_layer(&key);
            return;
        };
        let active = self.show_vertices
            && surf.is_displayed()
            && (surf.show_mesh || surf.show_wireframe || surf.show_breaklines);
        if !active {
            let _ = self.vertex_manager.set_visibility(&key, false);
            return;
        }
        if !self.vertex_manager.has_renderable_layer(&key) {
            let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
            let geom = build_surface_layer_vertices(surf, origin);
            if !geom.is_empty() {
                self.vertex_manager.upsert_layer(key, geom, true);
            }
        } else {
            let _ = self.vertex_manager.set_visibility(&key, true);
        }
    }

    /// Ensure all currently visible surfaces & CAD layers have vertex overlays staged when
    /// `show_vertices` is enabled (cheap O(layers) check safe to call per frame).
    pub fn ensure_visible_vertices_synced(&mut self) {
        if !self.show_vertices {
            return;
        }
        let mut changed = false;
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        for bnd in &self.boundaries {
            let key = boundary_vertex_key(&bnd.id);
            if bnd.visible && bnd.display_visible && !self.vertex_manager.has_renderable_layer(&key)
            {
                let geom = build_cad_layer_vertices(bnd, origin, &self.selection.hidden_elements);
                if !geom.is_empty() {
                    self.vertex_manager.upsert_layer(key, geom, true);
                    changed = true;
                }
            }
        }
        for surf in &self.surfaces {
            let key = surface_vertex_key(&surf.id);
            let active = surf.is_displayed()
                && (surf.show_mesh || surf.show_wireframe || surf.show_breaklines);
            if active && !self.vertex_manager.has_renderable_layer(&key) {
                let geom = build_surface_layer_vertices(surf, origin);
                if !geom.is_empty() {
                    self.vertex_manager.upsert_layer(key, geom, true);
                    changed = true;
                }
            }
        }
        if changed {
            self.sync_display_order();
        }
    }

    fn sync_all_visible_vertices(&mut self) {
        let boundary_ids: Vec<String> = self.boundaries.iter().map(|b| b.id.clone()).collect();
        for id in boundary_ids {
            self.sync_boundary_vertices(&id);
        }
        let surface_ids: Vec<String> = self.surfaces.iter().map(|s| s.id.clone()).collect();
        for id in surface_ids {
            self.sync_surface_vertices(&id);
        }
        self.sync_display_order();
    }

    /// Synchronize `display_order` with loaded surfaces & boundaries and push ranks to GPU managers.
    /// Index `0` is top-most (highest `draw_order`, drawn last with micro reverse-Z bias).
    pub fn sync_display_order(&mut self) {
        self.display_order.retain(|id| {
            self.surfaces.iter().any(|s| s.id == *id) || self.boundaries.iter().any(|b| b.id == *id)
        });
        for surf in &self.surfaces {
            if !self.display_order.iter().any(|id| id == &surf.id) {
                self.display_order.insert(0, surf.id.clone());
            }
        }
        for bnd in &self.boundaries {
            if !self.display_order.iter().any(|id| id == &bnd.id) {
                self.display_order.insert(0, bnd.id.clone());
            }
        }

        let total = self.display_order.len() as i32;
        for (pos, id) in self.display_order.iter().enumerate() {
            let rank = total - 1 - pos as i32;
            self.mesh_manager.set_draw_order(id, rank);
            self.line_manager.set_layer_draw_order(id, rank);
            self.point_manager.set_draw_order(id, rank);
            self.vertex_manager
                .set_draw_order(&surface_vertex_key(id), rank);
            self.vertex_manager
                .set_draw_order(&boundary_vertex_key(id), rank);
        }
    }

    fn is_layer_checked(&self, layer_id: &str) -> bool {
        if let Some(s) = self.surfaces.iter().find(|s| s.id == layer_id) {
            return s.visible;
        }
        if let Some(b) = self.boundaries.iter().find(|b| b.id == layer_id) {
            return b.visible;
        }
        false
    }

    /// Return layer IDs currently checked (`visible == true`) in Layer Tree, ordered top-to-bottom.
    pub fn active_display_order_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        for id in &self.display_order {
            if self.is_layer_checked(id) {
                out.push(id.clone());
            }
        }
        // Include any checked layer not yet present in `display_order`.
        for surf in &self.surfaces {
            if surf.visible && !out.iter().any(|id| id == &surf.id) {
                out.push(surf.id.clone());
            }
        }
        for bnd in &self.boundaries {
            if bnd.visible && !out.iter().any(|id| id == &bnd.id) {
                out.push(bnd.id.clone());
            }
        }
        out
    }

    /// Move `layer_id` up by one visible slot in the Display order (higher priority on coplanar ties).
    pub fn move_display_layer_up(&mut self, layer_id: &str) -> bool {
        self.sync_display_order();
        let Some(pos) = self.display_order.iter().position(|id| id == layer_id) else {
            return false;
        };
        let Some(prev_pos) = (0..pos)
            .rev()
            .find(|&i| self.is_layer_checked(&self.display_order[i]))
        else {
            return false;
        };
        self.display_order.swap(pos, prev_pos);
        self.sync_display_order();
        true
    }

    /// Move `layer_id` down by one visible slot in the Display order (lower priority on coplanar ties).
    pub fn move_display_layer_down(&mut self, layer_id: &str) -> bool {
        self.sync_display_order();
        let Some(pos) = self.display_order.iter().position(|id| id == layer_id) else {
            return false;
        };
        let Some(next_pos) = ((pos + 1)..self.display_order.len())
            .find(|&i| self.is_layer_checked(&self.display_order[i]))
        else {
            return false;
        };
        self.display_order.swap(pos, next_pos);
        self.sync_display_order();
        true
    }

    /// Toggle temporary viewport visibility (lamp icon in Display tab) without unloading from Layer Tree.
    pub fn set_layer_display_visible(
        &mut self,
        layer_id: &str,
        display_visible: bool,
    ) -> Result<(), AppError> {
        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == layer_id) {
            surf.display_visible = display_visible;
            return self.sync_surface_layer(layer_id);
        }
        if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == layer_id) {
            bnd.display_visible = display_visible;
            return self.sync_boundary_layer(layer_id);
        }
        Err(AppError::LayerNotFound(layer_id.to_string()))
    }

    /// Enter interactive viewport polygon picking for a Volume Calculation tab.
    pub fn begin_pick_volume_boundary(&mut self, tab: VolumeCalcTab) -> Result<(), AppError> {
        if self.boundaries.iter().all(|b| !b.visible) {
            return Err(AppError::InvalidParameter(
                "load and show at least one boundary layer first".to_string(),
            ));
        }
        self.volume.boundaries_for_tab_mut(tab).enabled = true;
        let selected: Vec<(String, u32)> = self
            .volume
            .boundaries_for_tab(tab)
            .entries
            .iter()
            .filter(|e| e.custom_polygon.is_none())
            .map(|e| (e.boundary_layer_id.clone(), e.feature_id))
            .collect();
        let count = selected.len();
        self.interaction_mode = InteractionMode::PickVolumeBoundary { tab, selected };
        self.status_message = format!(
            "Pick volume boundaries ({count} selected): click polygon(s) in viewport to toggle, press Enter to confirm, Esc to cancel."
        );
        Ok(())
    }

    /// Enter interactive viewport box-drawing mode for a Volume / Plan Review calculation tab.
    pub fn begin_draw_volume_boundary_box(&mut self, tab: VolumeCalcTab) {
        self.volume.boundaries_for_tab_mut(tab).enabled = true;
        self.draw_box_start = None;
        self.pick_box_drag = None;
        self.interaction_mode = InteractionMode::DrawVolumeBoundaryBox { tab };
        self.status_message =
            "Draw boundary box: click-drag a rectangle in viewport (Esc to cancel).".to_string();
    }

    /// Cancel [`InteractionMode::DrawVolumeBoundaryBox`] without adding a box (`Esc` key).
    pub fn cancel_draw_volume_boundary_box(&mut self) {
        if matches!(
            self.interaction_mode,
            InteractionMode::DrawVolumeBoundaryBox { .. }
        ) {
            self.draw_box_start = None;
            self.interaction_mode = InteractionMode::Navigate;
            self.status_message = "Cancelled boundary box drawing.".to_string();
        }
    }

    /// Project a screen-space rectangle `(x0, y0) -> (x1, y1)` onto a horizontal reference plane
    /// in full `f64` UTM coordinates and append it as a custom [`VolumeBoundaryEntry`].
    pub fn commit_draw_volume_boundary_box_screen_f64(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<bool, AppError> {
        let tab = match self.interaction_mode {
            InteractionMode::DrawVolumeBoundaryBox { tab } => tab,
            _ => return Ok(false),
        };
        self.draw_box_start = None;

        if viewport_w <= 0.0 || viewport_h <= 0.0 {
            self.interaction_mode = InteractionMode::Navigate;
            return Ok(false);
        }
        if (x1 - x0).abs() < 4.0 || (y1 - y0).abs() < 4.0 {
            self.interaction_mode = InteractionMode::Navigate;
            self.status_message =
                "Boundary box too small — drag a wider rectangle to define a boundary.".to_string();
            return Ok(false);
        }

        let plane_z = self.reference_draw_plane_z();
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);
        let screen_corners = [
            (min_x, min_y),
            (max_x, min_y),
            (max_x, max_y),
            (min_x, max_y),
        ];

        let mut world_corners = Vec::with_capacity(4);
        for (sx, sy) in screen_corners {
            let ray = self
                .camera
                .screen_to_world_ray(sx, sy, viewport_w, viewport_h)?;
            if ray.direction.z.abs() <= 1e-9 {
                self.interaction_mode = InteractionMode::Navigate;
                return Err(AppError::InvalidParameter(
                    "camera ray is parallel to XY plane; tilt camera down or press T (Top view) to draw a box"
                        .to_string(),
                ));
            }
            let t = (plane_z - ray.origin.z) / ray.direction.z;
            if !t.is_finite() || t <= 0.0 {
                self.interaction_mode = InteractionMode::Navigate;
                return Err(AppError::InvalidParameter(
                    "drawn box extends above the horizon; tilt camera down or press T (Top view)"
                        .to_string(),
                ));
            }
            world_corners.push(Vec2::new(
                ray.origin.x + ray.direction.x * t,
                ray.origin.y + ray.direction.y * t,
            ));
        }

        // Ensure counter-clockwise winding for consistent polygon orientation.
        let mut signed_area2 = 0.0_f64;
        for i in 0..world_corners.len() {
            let a = world_corners[i];
            let b = world_corners[(i + 1) % world_corners.len()];
            signed_area2 += (a.x - world_corners[0].x) * (b.y - world_corners[0].y)
                - (b.x - world_corners[0].x) * (a.y - world_corners[0].y);
        }
        if signed_area2 < 0.0 {
            world_corners.reverse();
        }

        let polygon = BoundaryPolygon {
            exterior: world_corners,
            holes: Vec::new(),
        };
        let area_m2 = polygon.area_2d();
        if !area_m2.is_finite() || area_m2 <= 1e-4 {
            self.interaction_mode = InteractionMode::Navigate;
            return Err(AppError::InvalidParameter(
                "drawn boundary box has zero area".to_string(),
            ));
        }

        let cfg = self.volume.boundaries_for_tab_mut(tab);
        let next_id = cfg
            .entries
            .iter()
            .filter(|e| e.custom_polygon.is_some())
            .map(|e| e.feature_id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let name = format!("Box #{next_id}");
        cfg.enabled = true;
        cfg.entries.push(VolumeBoundaryEntry {
            boundary_layer_id: DRAWN_BOX_BOUNDARY_LAYER_ID.to_string(),
            feature_id: next_id,
            name: name.clone(),
            custom_polygon: Some(polygon),
        });
        self.interaction_mode = InteractionMode::Navigate;
        self.status_message = format!(
            "Added boundary '{name}' ({:.1} m² / {:.3} ha).",
            area_m2,
            area_m2 / 10_000.0
        );
        Ok(true)
    }

    /// Reference horizontal plane Z used for projecting drawn boxes and 2D overlays.
    pub fn reference_draw_plane_z(&self) -> f64 {
        self.surfaces
            .iter()
            .find(|s| s.visible)
            .and_then(|s| s.bounds_aabb())
            .map(|aabb| aabb.center().z)
            .or_else(|| {
                self.boundaries
                    .iter()
                    .find(|b| b.visible)
                    .map(|b| b.elevation_z)
            })
            .unwrap_or(0.0)
    }

    /// Project screen coordinates `(screen_x, screen_y)` onto the 2D XY plane for polygon picking.
    fn screen_to_boundary_pick_xy(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<Option<Vec2>, AppError> {
        let ray = self
            .camera
            .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;

        // 1. Try raycasting against visible surfaces for accurate 3D Z.
        let mut hit_xy: Option<Vec2> = None;
        if let Ok(Some(pick)) = self.pick_screen_f64(screen_x, screen_y, viewport_w, viewport_h) {
            hit_xy = Some(pick.point.xy());
        }

        // 2. Fallback: intersect ray with horizontal plane at visible boundary or surface Z.
        if hit_xy.is_none() && ray.direction.z.abs() > 1e-9 {
            let plane_z = self
                .boundaries
                .iter()
                .find(|b| b.visible)
                .map(|b| b.elevation_z)
                .or_else(|| {
                    self.surfaces
                        .iter()
                        .find(|s| s.visible)
                        .and_then(|s| s.bounds_aabb())
                        .map(|aabb| aabb.center().z)
                })
                .unwrap_or(0.0);
            let t = (plane_z - ray.origin.z) / ray.direction.z;
            if t > 0.0 && t.is_finite() {
                hit_xy = Some(Vec2::new(
                    ray.origin.x + ray.direction.x * t,
                    ray.origin.y + ray.direction.y * t,
                ));
            }
        }
        Ok(hit_xy)
    }

    fn find_visible_boundary_polygon_at_xy(&self, pt_xy: Vec2) -> Option<(String, u32)> {
        for bnd in &self.boundaries {
            if !bnd.visible {
                continue;
            }
            if let Some(feat_id) = pick_boundary_nearest_2d(&bnd.features, pt_xy) {
                return Some((bnd.id.clone(), feat_id));
            }
        }
        None
    }

    /// Toggle a polygon under screen coordinates `(screen_x, screen_y)` while in
    /// [`InteractionMode::PickVolumeBoundary`].
    pub fn toggle_pick_volume_boundary_at_screen(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<Option<(String, u32, bool)>, AppError> {
        if !matches!(
            self.interaction_mode,
            InteractionMode::PickVolumeBoundary { .. }
        ) {
            return Ok(None);
        }
        let Some(pt_xy) =
            self.screen_to_boundary_pick_xy(screen_x, screen_y, viewport_w, viewport_h)?
        else {
            return Ok(None);
        };
        self.toggle_pick_volume_boundary_xy(pt_xy)
    }

    /// Toggle the visible boundary polygon containing 2D UTM point `pt_xy` in active
    /// [`InteractionMode::PickVolumeBoundary`] mode.
    pub fn toggle_pick_volume_boundary_xy(
        &mut self,
        pt_xy: Vec2,
    ) -> Result<Option<(String, u32, bool)>, AppError> {
        if !matches!(
            self.interaction_mode,
            InteractionMode::PickVolumeBoundary { .. }
        ) {
            return Ok(None);
        }

        let Some((bnd_id, feat_id)) = self.find_visible_boundary_polygon_at_xy(pt_xy) else {
            return Ok(None);
        };

        let mut is_selected = false;
        let mut count = 0usize;
        if let InteractionMode::PickVolumeBoundary { selected, .. } = &mut self.interaction_mode {
            let key = (bnd_id.clone(), feat_id);
            if let Some(pos) = selected.iter().position(|k| k == &key) {
                selected.remove(pos);
                is_selected = false;
            } else {
                selected.push(key);
                is_selected = true;
            }
            count = selected.len();
        }

        let verb = if is_selected {
            "Selected"
        } else {
            "Deselected"
        };
        self.status_message = format!(
            "{verb} polygon #{feat_id} ({count} selected) — click more to toggle, press Enter to confirm, Esc to cancel."
        );
        Ok(Some((bnd_id, feat_id, is_selected)))
    }

    /// Enter interactive viewport polygon picking for the active Surface Creation (`BuildTinDialog`) modal.
    pub fn begin_pick_surface_crop_boundary(&mut self) -> Result<(), AppError> {
        let Some(dialog) = self.build_tin_dialog.as_ref() else {
            return Err(AppError::InvalidParameter(
                "surface creation dialog is not open".to_string(),
            ));
        };
        if !self
            .boundaries
            .iter()
            .any(|b| b.visible && !b.features.is_empty())
        {
            return Err(AppError::InvalidParameter(
                "load and show at least one CAD layer with closed polygons first".to_string(),
            ));
        }
        let selected: Vec<(String, u32)> = dialog
            .crop_picked_polygons
            .iter()
            .map(|p| (p.layer_id.clone(), p.feature_id))
            .collect();
        let count = selected.len();
        self.interaction_mode = InteractionMode::PickSurfaceCropBoundary { selected };
        self.status_message = format!(
            "Pick surface crop boundaries ({count} selected): click polygon(s) in viewport to toggle, Shift+Drag to add, Ctrl+Drag to remove, Enter to confirm, Esc to cancel."
        );
        Ok(())
    }

    /// Toggle a polygon under screen coordinates `(screen_x, screen_y)` while in
    /// [`InteractionMode::PickSurfaceCropBoundary`].
    pub fn toggle_pick_surface_crop_boundary_at_screen(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<Option<(String, u32, bool)>, AppError> {
        if !matches!(
            self.interaction_mode,
            InteractionMode::PickSurfaceCropBoundary { .. }
        ) {
            return Ok(None);
        }
        let Some(pt_xy) =
            self.screen_to_boundary_pick_xy(screen_x, screen_y, viewport_w, viewport_h)?
        else {
            return Ok(None);
        };
        self.toggle_pick_surface_crop_boundary_xy(pt_xy)
    }

    /// Toggle the visible boundary polygon containing 2D UTM point `pt_xy` in active
    /// [`InteractionMode::PickSurfaceCropBoundary`] mode.
    pub fn toggle_pick_surface_crop_boundary_xy(
        &mut self,
        pt_xy: Vec2,
    ) -> Result<Option<(String, u32, bool)>, AppError> {
        if !matches!(
            self.interaction_mode,
            InteractionMode::PickSurfaceCropBoundary { .. }
        ) {
            return Ok(None);
        }

        let Some((bnd_id, feat_id)) = self.find_visible_boundary_polygon_at_xy(pt_xy) else {
            return Ok(None);
        };

        let mut is_selected = false;
        let mut count = 0usize;
        if let InteractionMode::PickSurfaceCropBoundary { selected } = &mut self.interaction_mode {
            let key = (bnd_id.clone(), feat_id);
            if let Some(pos) = selected.iter().position(|k| k == &key) {
                selected.remove(pos);
                is_selected = false;
            } else {
                selected.push(key);
                is_selected = true;
            }
            count = selected.len();
        }

        let verb = if is_selected {
            "Selected"
        } else {
            "Deselected"
        };
        self.status_message = format!(
            "{verb} crop polygon #{feat_id} ({count} selected) — click more to toggle, press Enter to confirm, Esc to cancel."
        );
        Ok(Some((bnd_id, feat_id, is_selected)))
    }

    /// Commit the accumulated polygon selection in [`InteractionMode::PickSurfaceCropBoundary`] (`Enter` key).
    pub fn commit_pick_surface_crop_boundary(&mut self) -> Result<bool, AppError> {
        let selected = match &self.interaction_mode {
            InteractionMode::PickSurfaceCropBoundary { selected } => selected.clone(),
            _ => return Ok(false),
        };

        let count = selected.len();
        if let Some(dialog) = self.build_tin_dialog.as_mut() {
            let prev_roles: Vec<PickedCropPolygon> = dialog.crop_picked_polygons.clone();
            dialog.crop_picked_polygons = selected
                .into_iter()
                .map(|(layer_id, feature_id)| {
                    let role = prev_roles
                        .iter()
                        .find(|p| p.layer_id == layer_id && p.feature_id == feature_id)
                        .map(|p| p.role)
                        .unwrap_or(CropPolygonRole::Inclusive);
                    PickedCropPolygon {
                        layer_id,
                        feature_id,
                        role,
                    }
                })
                .collect();
            dialog.crop_enabled = true;
            dialog.crop_mode = BuildSurfaceCropMode::PickedInViewport;
            dialog.error = None;
        }
        self.interaction_mode = InteractionMode::Navigate;
        self.pick_box_drag = None;
        self.status_message = if count == 0 {
            "Surface crop polygon selection cleared.".to_string()
        } else {
            format!("Selected {count} crop polygon(s) for surface creation.")
        };
        Ok(true)
    }

    /// Cancel [`InteractionMode::PickSurfaceCropBoundary`] without modifying the dialog selection (`Esc` key).
    pub fn cancel_pick_surface_crop_boundary(&mut self) -> bool {
        if matches!(
            self.interaction_mode,
            InteractionMode::PickSurfaceCropBoundary { .. }
        ) {
            self.interaction_mode = InteractionMode::Navigate;
            self.pick_box_drag = None;
            self.status_message = "Cancelled surface crop boundary picking.".to_string();
            true
        } else {
            false
        }
    }

    /// Commit the accumulated polygon selection in [`InteractionMode::PickVolumeBoundary`] (`Enter` key).
    /// Preserves user-edited names for already-selected polygons and autofills ID + default label for new ones.
    pub fn commit_pick_volume_boundary(&mut self) -> Result<bool, AppError> {
        let (tab, selected) = match &self.interaction_mode {
            InteractionMode::PickVolumeBoundary { tab, selected } => (*tab, selected.clone()),
            _ => return Ok(false),
        };

        let existing = self.volume.boundaries_for_tab(tab).entries.clone();
        let mut new_entries: Vec<VolumeBoundaryEntry> = existing
            .iter()
            .filter(|e| e.custom_polygon.is_some())
            .cloned()
            .collect();
        for (bnd_id, feat_id) in &selected {
            if let Some(prev) = existing.iter().find(|e| {
                e.custom_polygon.is_none()
                    && e.boundary_layer_id == *bnd_id
                    && e.feature_id == *feat_id
            }) {
                new_entries.push(prev.clone());
            } else {
                let default_name = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == *bnd_id)
                    .and_then(|b| b.features.iter().find(|f| f.id == *feat_id))
                    .map(|f| {
                        if f.label.trim().is_empty() {
                            format!("Polygon #{feat_id}")
                        } else {
                            f.label.clone()
                        }
                    })
                    .unwrap_or_else(|| format!("Polygon #{feat_id}"));
                new_entries.push(VolumeBoundaryEntry {
                    boundary_layer_id: bnd_id.clone(),
                    feature_id: *feat_id,
                    name: default_name,
                    custom_polygon: None,
                });
            }
        }

        let count = new_entries.len();
        let cfg = self.volume.boundaries_for_tab_mut(tab);
        cfg.enabled = true;
        cfg.entries = new_entries;
        self.interaction_mode = InteractionMode::Navigate;
        self.pick_box_drag = None;
        self.status_message = if count == 0 {
            "Volume boundary list cleared (Full Overlap).".to_string()
        } else {
            format!("Selected {count} boundary polygon(s) for calculation.")
        };
        Ok(true)
    }

    /// Apply a crossing marquee box selection (`Shift+Drag` to add, `Ctrl+Drag` to remove)
    /// during [`InteractionMode::PickBoundary`] or [`InteractionMode::PickVolumeBoundary`].
    ///
    /// Any visible polygon whose boundary edges or vertices touch or intersect the screen
    /// rectangle is matched; a box drawn strictly inside a polygon without touching its edges
    /// does not match. Newly added polygons are appended in spatial drag-sweep order (projected
    /// along the drag vector from `(x0, y0)` to `(x1, y1)`), preserving existing order.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_pick_box_screen_f64(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        viewport_w: f64,
        viewport_h: f64,
        mode: PickBoxMode,
    ) -> Result<usize, AppError> {
        if !matches!(
            self.interaction_mode,
            InteractionMode::PickVolumeBoundary { .. }
                | InteractionMode::PickSurfaceCropBoundary { .. }
        ) {
            return Ok(0);
        }
        if viewport_w <= 0.0 || viewport_h <= 0.0 {
            return Ok(0);
        }

        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);

        let dx = x1 - x0;
        let dy = y1 - y0;
        let drag_len = dx.hypot(dy);
        let (ux, uy) = if drag_len > 1e-6 {
            (dx / drag_len, dy / drag_len)
        } else {
            (1.0, 0.0)
        };

        // Collect all visible candidate polygons crossing the screen-space marquee rect.
        let mut hits: Vec<(f64, usize, String, u32)> = Vec::new();
        for (layer_idx, bnd) in self.boundaries.iter().enumerate() {
            if !bnd.visible {
                continue;
            }
            if bnd.features.is_empty() {
                continue;
            }

            for feat in &bnd.features {
                let ring = &feat.polygon.exterior;
                if ring.len() < 3 {
                    continue;
                }
                let mut screen_ring: Vec<(f64, f64)> = Vec::with_capacity(ring.len());
                let mut sum_x = 0.0;
                let mut sum_y = 0.0;
                for (i, &p) in ring.iter().enumerate() {
                    let z = feat.exterior_vertex_z(i, bnd.elevation_z);
                    if let Some((sx, sy)) =
                        self.project_world_to_screen(Vec3::new(p.x, p.y, z), viewport_w, viewport_h)
                    {
                        let sx64 = f64::from(sx);
                        let sy64 = f64::from(sy);
                        screen_ring.push((sx64, sy64));
                        sum_x += sx64;
                        sum_y += sy64;
                    }
                }
                if screen_ring.len() < 2 {
                    continue;
                }
                if polygon_crosses_rect_2d(&screen_ring, min_x, min_y, max_x, max_y) {
                    let inv = 1.0 / (screen_ring.len() as f64);
                    let cx = sum_x * inv;
                    let cy = sum_y * inv;
                    let order_key = (cx - x0) * ux + (cy - y0) * uy;
                    hits.push((order_key, layer_idx, bnd.id.clone(), feat.id));
                }
            }
        }

        // Order matched polygons along drag direction (ties broken deterministically by layer & ID).
        hits.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.3.cmp(&b.3))
        });

        let mut changed = 0usize;
        let total_selected = match &mut self.interaction_mode {
            InteractionMode::PickVolumeBoundary { selected, .. }
            | InteractionMode::PickSurfaceCropBoundary { selected } => {
                for (_, _, bid, fid) in hits {
                    let key = (bid, fid);
                    match mode {
                        PickBoxMode::Add => {
                            if !selected.contains(&key) {
                                selected.push(key);
                                changed += 1;
                            }
                        }
                        PickBoxMode::Remove => {
                            if let Some(pos) = selected.iter().position(|k| k == &key) {
                                selected.remove(pos);
                                changed += 1;
                            }
                        }
                    }
                }
                selected.len()
            }
            _ => return Ok(0),
        };

        let verb = match mode {
            PickBoxMode::Add => "Added",
            PickBoxMode::Remove => "Deselected",
        };
        self.status_message = format!(
            "{verb} {changed} polygon(s) via box ({total_selected} selected) — Enter to confirm, Esc to cancel."
        );
        Ok(changed)
    }

    /// Cancel [`InteractionMode::PickVolumeBoundary`] without modifying the list (`Esc` key).
    pub fn cancel_pick_volume_boundary(&mut self) {
        if matches!(
            self.interaction_mode,
            InteractionMode::PickVolumeBoundary { .. }
        ) {
            self.interaction_mode = InteractionMode::Navigate;
            self.status_message = "Cancelled volume boundary picking.".to_string();
        }
    }

    /// Detect overlapping polygons among the currently configured boundary entries for `tab`.
    pub fn detect_volume_boundary_overlaps(&self, tab: VolumeCalcTab) -> Vec<String> {
        let cfg = self.volume.boundaries_for_tab(tab);
        if !cfg.enabled || cfg.entries.len() < 2 {
            return Vec::new();
        }
        let Ok(inputs) = self.resolve_volume_boundary_inputs(cfg) else {
            return Vec::new();
        };
        detect_boundary_overlaps(&inputs)
    }

    /// Evict GPU VRAM buffers for all hidden mesh and line layers, and evict unpinned hidden
    /// Cold-backed CAD layers from Warm RAM.
    pub fn evict_hidden_vram(&mut self) -> (usize, u64) {
        let (m_count, m_bytes) = self.mesh_manager.evict_hidden();
        let (l_count, l_bytes) = self.line_manager.evict_hidden();
        let (p_count, p_bytes) = self.point_manager.evict_hidden();
        let (v_count, v_bytes) = self.vertex_manager.evict_hidden();
        let (c_count, c_bytes) = self.evict_all_hidden_cold_layers();
        let total_count = m_count + l_count + p_count + v_count;
        let total_bytes = m_bytes + l_bytes + p_bytes + v_bytes;
        self.status_message = if c_count > 0 {
            format!(
                "Evicted {total_count} hidden GPU resource(s) ({:.2} MB VRAM) & {c_count} cached CAD layer(s) ({:.2} MB RAM)",
                total_bytes as f64 / (1024.0 * 1024.0),
                c_bytes as f64 / (1024.0 * 1024.0)
            )
        } else {
            format!(
                "Evicted {total_count} hidden GPU resource(s), freed {:.2} MB VRAM",
                total_bytes as f64 / (1024.0 * 1024.0)
            )
        };
        (total_count, total_bytes)
    }

    /// Orient camera to perpendicular top-down plan view (`T` hotkey) with North up and East right.
    pub fn set_top_view_north_up(&mut self) {
        self.set_camera_orientation(ViewOrientation::Top);
    }

    /// Orient camera to one of the 10 standard orthogonal / cardinal isometric presets.
    pub fn set_camera_orientation(&mut self, orientation: ViewOrientation) {
        self.camera.set_orientation(orientation);
        self.status_message = match orientation {
            ViewOrientation::Top => "Top view (North up, East right).".to_string(),
            _ => format!("View orientation: {}", orientation.label()),
        };
    }

    /// Capture current `Camera64` pose as a `CameraBookmark` in full `f64` UTM world coordinates.
    pub fn capture_camera_bookmark(&self, name: &str) -> Option<CameraBookmark> {
        let target = self.camera.target_world();
        CameraBookmark {
            name: name.to_string(),
            target_world: [target.x, target.y, target.z],
            distance: self.camera.distance,
            yaw_rad: self.camera.yaw_rad,
            pitch_rad: self.camera.pitch_rad,
            projection: self.project_settings.viewport_projection,
        }
        .sanitized()
    }

    /// Save (or overwrite by case-insensitive name) the current camera pose as a project bookmark.
    pub fn save_camera_bookmark(&mut self, name: &str) -> bool {
        let Some(bm) = self.capture_camera_bookmark(name) else {
            self.last_error = Some("Bookmark name cannot be empty.".to_string());
            return false;
        };
        let display_name = bm.name.clone();
        if let Some(existing) = self
            .project_settings
            .camera_bookmarks
            .iter_mut()
            .find(|b| b.name.eq_ignore_ascii_case(&display_name))
        {
            *existing = bm;
            self.status_message = format!("Updated view bookmark '{display_name}'.");
        } else {
            self.project_settings.camera_bookmarks.push(bm);
            self.status_message = format!("Saved view bookmark '{display_name}'.");
        }
        self.last_error = None;
        self.mark_project_dirty();
        true
    }

    /// Apply a saved camera bookmark by index, restoring exact UTM target, orbit angles, distance,
    /// and projection mode.
    pub fn apply_camera_bookmark(&mut self, index: usize) -> Result<(), AppError> {
        let Some(bm) = self
            .project_settings
            .camera_bookmarks
            .get(index)
            .and_then(CameraBookmark::sanitized)
        else {
            return Err(AppError::InvalidParameter(
                "camera bookmark not found or invalid".to_string(),
            ));
        };
        self.camera.set_target_world(bm.target_world)?;
        self.camera.distance = bm.distance;
        self.camera.yaw_rad = bm.yaw_rad;
        self.camera.pitch_rad = bm.pitch_rad;
        self.set_viewport_projection(bm.projection);
        self.status_message = format!("Applied view bookmark '{}'.", bm.name);
        self.last_error = None;
        Ok(())
    }

    /// Overwrite an existing bookmark's pose with the current camera view while keeping its name.
    pub fn update_camera_bookmark(&mut self, index: usize) -> bool {
        let Some(name) = self
            .project_settings
            .camera_bookmarks
            .get(index)
            .map(|b| b.name.clone())
        else {
            return false;
        };
        let Some(updated) = self.capture_camera_bookmark(&name) else {
            return false;
        };
        if let Some(slot) = self.project_settings.camera_bookmarks.get_mut(index) {
            *slot = updated;
            self.status_message = format!("Updated view bookmark '{name}'.");
            self.last_error = None;
            self.mark_project_dirty();
            return true;
        }
        false
    }

    /// Delete a saved camera bookmark by index.
    pub fn delete_camera_bookmark(&mut self, index: usize) -> bool {
        if index >= self.project_settings.camera_bookmarks.len() {
            return false;
        }
        let removed = self.project_settings.camera_bookmarks.remove(index);
        self.status_message = format!("Deleted view bookmark '{}'.", removed.name);
        self.last_error = None;
        self.mark_project_dirty();
        true
    }

    /// Export all saved project camera bookmarks to a portable `.hvxview` file.
    pub fn export_camera_bookmarks_hvxview(&mut self, path: &Path) -> Result<usize, AppError> {
        let count = save_view_bookmarks_hvxview(path, &self.project_settings.camera_bookmarks)?;
        self.status_message = format!("Exported {count} view bookmark(s) to '{}'.", path.display());
        self.last_error = None;
        Ok(count)
    }

    /// Import camera bookmarks from a `.hvxview` file, merging by case-insensitive name.
    pub fn import_camera_bookmarks_hvxview(&mut self, path: &Path) -> Result<usize, AppError> {
        let imported = load_view_bookmarks_hvxview(path)?;
        let count = imported.len();
        for bm in imported {
            if let Some(existing) = self
                .project_settings
                .camera_bookmarks
                .iter_mut()
                .find(|b| b.name.eq_ignore_ascii_case(&bm.name))
            {
                *existing = bm;
            } else {
                self.project_settings.camera_bookmarks.push(bm);
            }
        }
        if count > 0 {
            self.mark_project_dirty();
        }
        self.status_message = format!(
            "Imported {count} view bookmark(s) from '{}'.",
            path.display()
        );
        self.last_error = None;
        Ok(count)
    }

    /// Set the project's 3D viewport projection mode (`Perspective` or `Orthographic`),
    /// preserving scale at the active focus target.
    pub fn set_viewport_projection(&mut self, projection: ViewportProjection) {
        self.project_settings.viewport_projection = projection;
        self.camera.projection = match projection {
            ViewportProjection::Perspective => ProjectionMode::Perspective,
            ViewportProjection::Orthographic => ProjectionMode::Orthographic,
        };
        self.status_message = format!("3D Viewport projection: {}", projection.label());
        self.mark_project_dirty();
    }

    /// Toggle the 3D viewport projection between Perspective and Orthographic.
    pub fn toggle_viewport_projection(&mut self) {
        let next = match self.project_settings.viewport_projection {
            ViewportProjection::Perspective => ViewportProjection::Orthographic,
            ViewportProjection::Orthographic => ViewportProjection::Perspective,
        };
        self.set_viewport_projection(next);
    }

    /// Set the project's 3D viewport background color preset.
    pub fn set_viewport_background(&mut self, background: ViewportBackground) {
        self.project_settings.viewport_background = background;
        self.status_message = format!("3D Viewport background: {}", background.label());
        self.mark_project_dirty();
    }

    /// Cycle the 3D viewport background color (`Default -> Black -> White -> Blue -> Default`).
    pub fn cycle_viewport_background(&mut self) {
        let next = self.project_settings.viewport_background.next();
        self.set_viewport_background(next);
    }

    /// Zoom camera into a viewport-local rectangle `(x0, y0)..(x1, y1)` (`W` hotkey), keeping
    /// `pivot_world` unchanged.
    pub fn zoom_to_screen_window_f64(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<(), AppError> {
        if !viewport_w.is_finite()
            || !viewport_h.is_finite()
            || viewport_w <= 0.0
            || viewport_h <= 0.0
        {
            return Err(AppError::InvalidParameter(
                "viewport dimensions must be finite and > 0".to_string(),
            ));
        }
        let rect_w = (x1 - x0).abs();
        let rect_h = (y1 - y0).abs();
        if !rect_w.is_finite() || !rect_h.is_finite() || rect_w < 4.0 || rect_h < 4.0 {
            return Ok(());
        }

        let cx = 0.5 * (x0 + x1);
        let cy = 0.5 * (y0 + y1);

        let (target_world, depth_m) =
            if let Some(hit) = self.pick_screen_f64(cx, cy, viewport_w, viewport_h)? {
                (hit.point, hit.t)
            } else {
                let ray = self
                    .camera
                    .screen_to_world_ray(cx, cy, viewport_w, viewport_h)?;
                let plane_z = self.camera.target_world().z;
                if ray.direction.z.abs() > 1e-9 {
                    let t = (plane_z - ray.origin.z) / ray.direction.z;
                    if t.is_finite() && t > 0.0 {
                        let pt = Vec3::new(
                            ray.origin.x + ray.direction.x * t,
                            ray.origin.y + ray.direction.y * t,
                            plane_z,
                        );
                        if pt.is_finite() {
                            (pt, t)
                        } else {
                            (self.camera.target_world(), self.camera.distance)
                        }
                    } else {
                        (self.camera.target_world(), self.camera.distance)
                    }
                } else {
                    (self.camera.target_world(), self.camera.distance)
                }
            };

        let origin = self.camera.project_origin;
        self.camera.target_rtc = glam::DVec3::new(
            target_world.x - origin[0],
            target_world.y - origin[1],
            target_world.z - origin[2],
        );

        let scale = (rect_w / viewport_w)
            .max(rect_h / viewport_h)
            .clamp(0.02, 1.0);
        let base_dist = match self.camera.projection {
            ProjectionMode::Perspective => depth_m,
            ProjectionMode::Orthographic => self.camera.distance,
        };
        self.camera.distance = (base_dist * scale).clamp(MIN_CAMERA_DISTANCE, 1_000_000.0);
        self.status_message = format!(
            "Zoomed to window: E={:.2} m, N={:.2} m, Z={:.2} m",
            target_world.x, target_world.y, target_world.z
        );
        Ok(())
    }

    /// Fit camera tightly to the union AABB of active/visible surfaces and boundaries only.
    ///
    /// Hidden layers (unchecked in Layer Tree or lamp-disabled in Display) are never included.
    pub fn fit_camera_to_visible(&mut self, aspect: f64) -> Result<(), AppError> {
        let mut union: Option<Aabb3> = None;
        let expand_union = |union: &mut Option<Aabb3>, a: Aabb3| {
            *union = Some(match *union {
                None => a,
                Some(mut cur) => {
                    cur.expand_aabb(a);
                    cur
                }
            });
        };

        for surf in self.surfaces.iter().filter(|s| s.is_displayed()) {
            if let Some(bb) = surf.bounds_aabb() {
                expand_union(&mut union, bb);
            }
        }
        for bnd in self.boundaries.iter().filter(|b| b.is_displayed()) {
            if let Some(bb) = bnd.aabb_3d() {
                expand_union(&mut union, bb);
            }
        }

        if let Some(bounds) = union {
            self.camera.fit_to_bounds(bounds, aspect)?;
            self.status_message = "Zoom extents fitted to visible layers.".to_string();
        } else {
            self.status_message = "No visible layers to fit.".to_string();
        }
        Ok(())
    }

    /// Fit camera tightly to the union AABB of currently selected Layer Tree item(s)
    /// (surface, surface group, CAD layer, or CAD group).
    pub fn fit_camera_to_selected(&mut self, aspect: f64) -> Result<bool, AppError> {
        let selection = self.active_tree_selection();
        if selection.is_empty() {
            self.status_message = "Select a surface or CAD layer in Layer Tree to fit.".to_string();
            return Ok(false);
        }
        self.fit_camera_to_tree_items(&selection, aspect)
    }

    /// Fit camera tightly to the union AABB of one or more Layer Tree items
    /// (surface, surface group, CAD layer, or CAD group).
    pub fn fit_camera_to_tree_items(
        &mut self,
        items: &[SelectedTreeItem],
        aspect: f64,
    ) -> Result<bool, AppError> {
        if items.is_empty() {
            self.status_message = "No layer or surface selected to zoom to.".to_string();
            return Ok(false);
        }

        let mut union: Option<Aabb3> = None;
        let expand_union = |union: &mut Option<Aabb3>, a: Aabb3| {
            *union = Some(match *union {
                None => a,
                Some(mut cur) => {
                    cur.expand_aabb(a);
                    cur
                }
            });
        };

        for item in items {
            match item {
                SelectedTreeItem::Surface(id) => {
                    if let Some(bb) = self
                        .surfaces
                        .iter()
                        .find(|s| s.id == *id)
                        .and_then(SurfaceLayerState::bounds_aabb)
                    {
                        expand_union(&mut union, bb);
                    }
                }
                SelectedTreeItem::SurfaceGroup(group) => {
                    for surf in self
                        .surfaces
                        .iter()
                        .filter(|s| s.resolved_group_name() == group.as_str())
                    {
                        if let Some(bb) = surf.bounds_aabb() {
                            expand_union(&mut union, bb);
                        }
                    }
                }
                SelectedTreeItem::CadLayer(id) => {
                    if let Some(bb) = self
                        .boundaries
                        .iter()
                        .find(|b| b.id == *id)
                        .and_then(BoundaryLayerState::aabb_3d)
                    {
                        expand_union(&mut union, bb);
                    }
                }
                SelectedTreeItem::CadFile(group) => {
                    for bnd in self
                        .boundaries
                        .iter()
                        .filter(|b| b.resolved_file_group() == group.as_str())
                    {
                        if let Some(bb) = bnd.aabb_3d() {
                            expand_union(&mut union, bb);
                        }
                    }
                }
            }
        }

        if let Some(bounds) = union {
            self.camera.fit_to_bounds(bounds, aspect)?;
            self.status_message = format!("Fitted view to {} selected item(s).", items.len());
            Ok(true)
        } else {
            self.status_message = "Selected item(s) have no geometry bounds to fit.".to_string();
            Ok(false)
        }
    }

    /// Exact `f64` CPU raycast picking from viewport pixel `(screen_x, screen_y)` against all
    /// visible TIN surfaces (`DEC-001`, `DEC-011`). Never reads GPU depth buffers.
    pub fn pick_screen_f64(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<Option<PickResult>, AppError> {
        let ray = self
            .camera
            .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;

        let visible_surfaces: Vec<&SurfaceLayerState> = self
            .surfaces
            .iter()
            .filter(|s| s.is_displayed() && s.tin.is_some() && s.bvh.is_some())
            .collect();
        if visible_surfaces.is_empty() {
            return Ok(None);
        }

        let pairs: Vec<(&TinMesh, &FlatBvh)> = visible_surfaces
            .iter()
            .filter_map(|s| Some((s.active_tin()?, s.active_bvh()?)))
            .collect();

        let hit_opt = raycast_nearest_multi(&pairs, ray)?;
        Ok(hit_opt.map(|(surf_idx, hit)| {
            let surf = visible_surfaces[surf_idx];
            PickResult {
                layer_id: surf.id.clone(),
                layer_name: surf.name.clone(),
                triangle_index: hit.triangle_index,
                point: hit.point,
                slope_deg: hit.slope_deg,
                t: hit.t,
            }
        }))
    }

    /// Record a 3D measurement click on a picked UTM `f64` surface point.
    pub fn record_measure_point(&mut self, point: Vec3) {
        self.record_measure_point_with_source(PickedAnalysePoint {
            position: point,
            source: SnapSourceKind::Surface,
            layer_name: None,
        });
    }

    /// Clear active 3D measurement (Point-to-Point and Polyline) points and overlay.
    pub fn clear_measurement(&mut self) {
        self.measure_start = None;
        self.measure_end = None;
        self.measure_result = None;
        self.analyse.clear_measurements();
        self.line_manager.remove_layer_overlays(MEASURE_OVERLAY_ID);
    }

    fn rebuild_measure_overlay(&mut self, p1: Vec3, p2: Vec3) {
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let color = [1.0, 0.92, 0.15, 1.0];
        let mut geom = LineGeometry::default();
        let mut has_points = false;
        let len_m = p1.distance_3d(p2) as f32;
        geom.push_world_segment_styled(
            [p1.x, p1.y, p1.z],
            [p2.x, p2.y, p2.z],
            origin,
            color,
            LineStyle {
                width_px: 2.25,
                dash_pattern: [0.0; 4],
            },
            0.0,
            len_m,
            &mut has_points,
        );
        self.line_manager
            .upsert_overlay(MEASURE_OVERLAY_ID, LineKind::Boundary, geom, true);
    }

    /// Project a world UTM `f64` point into viewport pixel coordinates `(x, y)` if in front of near plane.
    pub fn project_world_to_screen(
        &self,
        world: Vec3,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(f32, f32)> {
        if viewport_w <= 0.0 || viewport_h <= 0.0 {
            return None;
        }
        let origin = self.camera.project_origin;
        let p_rtc = glam::DVec4::new(
            world.x - origin[0],
            world.y - origin[1],
            world.z - origin[2],
            1.0,
        );
        let vp = self
            .camera
            .view_proj_reverse_z_f64(viewport_w / viewport_h)
            .ok()?;
        let clip = vp * p_rtc;
        if !clip.w.is_finite() || clip.w <= 1e-6 {
            return None;
        }
        let ndc_x = clip.x / clip.w;
        let ndc_y = clip.y / clip.w;
        let ndc_z = clip.z / clip.w;
        // Reverse-Z valid clip depth is [0.0, 1.0].
        if !(0.0..=1.0).contains(&ndc_z) {
            return None;
        }
        let sx = (ndc_x + 1.0) * 0.5 * viewport_w;
        let sy = (1.0 - ndc_y) * 0.5 * viewport_h;
        Some((sx as f32, sy as f32))
    }

    /// Total estimated resident GPU VRAM bytes across meshes and line overlays.
    pub fn total_resident_vram_bytes(&self) -> u64 {
        self.mesh_manager.resident_vram_bytes() + self.line_manager.resident_vram_bytes()
    }

    // -------------------------------------------------------------------------
    // Milestone 5.2 — Cross-Section 2D, Volume / Multi-Seam SR / Overdig & Worker
    // -------------------------------------------------------------------------

    /// Append a 3D picked point to the active cross-section cut line draft.
    ///
    /// In `DrawSectionLine` mode, the 2nd point immediately finalizes and slices the cut line.
    /// In `DrawSectionPolyline` mode, points accumulate until [`Self::finish_section_polyline`].
    pub fn record_section_point(&mut self, point: Vec3, run_in_background: bool) {
        if self.interaction_mode == InteractionMode::DrawSectionLine
            && self.section.draft_points.len() >= 2
        {
            self.section.draft_points.clear();
        }
        self.section.draft_points.push(point);
        self.rebuild_section_line_overlay();

        let count = self.section.draft_points.len();
        if self.interaction_mode == InteractionMode::DrawSectionLine {
            if count == 1 {
                self.status_message = format!(
                    "Section start set: ({:.3}, {:.3}, {:.3}) — click end point",
                    point.x, point.y, point.z
                );
            } else if count >= 2 {
                if let Err(err) = self.finalize_section_draft(run_in_background) {
                    self.last_error = Some(err.to_string());
                } else {
                    self.interaction_mode = InteractionMode::Navigate;
                }
            }
        } else {
            self.status_message = format!(
                "Section polyline vertex #{count}: ({:.3}, {:.3}, {:.3}) — click next or right-click to finish",
                point.x, point.y, point.z
            );
        }
    }

    /// Finalize the current 3D section draft polyline into a validated `SectionPolyline` and slice it.
    pub fn finalize_section_draft(&mut self, run_in_background: bool) -> Result<(), AppError> {
        let pts_2d: Vec<Vec2> = self.section.draft_points.iter().map(|p| p.xy()).collect();
        let polyline = SectionPolyline::new(pts_2d)?;
        self.section.active_line = Some(polyline);
        self.rebuild_section_line_overlay();
        if run_in_background {
            self.dispatch_slice_section()
        } else {
            self.slice_active_section_sync()
        }
    }

    /// Set an explicit `SectionPolyline` (for programmatic or test use) and update the 3D overlay.
    pub fn set_section_polyline(&mut self, line: SectionPolyline) {
        let z_ref = self
            .surfaces
            .first()
            .and_then(|s| s.bounds_aabb())
            .map_or(0.0, |aabb| aabb.max.z + 0.5);
        self.section.draft_points = line
            .vertices()
            .iter()
            .map(|v| Vec3::new(v.x, v.y, z_ref))
            .collect();
        self.section.active_line = Some(line);
        self.rebuild_section_line_overlay();
        self.mark_project_dirty();
    }

    /// Clear active cross-section cut line, draft points, and 2D display data.
    pub fn clear_section(&mut self) {
        self.section.draft_points.clear();
        self.section.active_line = None;
        self.section.display = None;
        self.section.crosshair_chainage = None;
        self.line_manager
            .remove_layer_overlays(SECTION_LINE_OVERLAY_ID);
        self.status_message = "Cleared cross-section cut line.".to_string();
        self.mark_project_dirty();
    }

    /// Add an empty seam row to the Cross-Section 2D panel configuration.
    pub fn add_section_seam_row(&mut self) {
        let idx = self.section.seams.len();
        self.section.seams.push(SectionSeamSelection {
            name: format!("Seam {}", idx + 1),
            roof_layer_id: None,
            floor_layer_id: None,
            color: SEAM_PALETTE[idx % SEAM_PALETTE.len()],
        });
    }

    /// Add an empty seam row to the Multi-Seam SR panel configuration.
    pub fn add_sr_seam_row(&mut self) {
        let idx = self.volume.sr_seams.len();
        let md = self.project_settings.mining_defaults.sanitized();
        self.volume.sr_seams.push(SrSeamRowState {
            name: format!("Seam {}", idx + 1),
            roof_layer_id: None,
            floor_layer_id: None,
            sg: md.coal_sg,
            recovery: md.coal_recovery,
            cot_m: md.coal_cot_m,
        });
    }

    fn rebuild_section_line_overlay(&mut self) {
        if self.section.draft_points.len() < 2 {
            self.line_manager
                .remove_layer_overlays(SECTION_LINE_OVERLAY_ID);
            return;
        }
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let color = [0.22, 0.90, 0.96, 1.0];
        let mut geom = LineGeometry::default();
        let mut has_points = false;
        let style = LineStyle {
            width_px: 2.25,
            dash_pattern: [0.0; 4],
        };
        let mut cum = 0.0_f64;
        for pair in self.section.draft_points.windows(2) {
            let d0 = cum as f32;
            cum += pair[0].distance_3d(pair[1]);
            let d1 = cum as f32;
            geom.push_world_segment_styled(
                [pair[0].x, pair[0].y, pair[0].z],
                [pair[1].x, pair[1].y, pair[1].z],
                origin,
                color,
                style,
                d0,
                d1,
                &mut has_points,
            );
        }
        self.line_manager
            .upsert_overlay(SECTION_LINE_OVERLAY_ID, LineKind::Boundary, geom, true);
    }

    fn resolve_volume_boundary_inputs(
        &self,
        cfg: &VolumeBoundaryConfig,
    ) -> Result<Vec<NamedBoundaryInput>, AppError> {
        if !cfg.enabled || cfg.entries.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(cfg.entries.len());
        for entry in &cfg.entries {
            if let Some(ref poly) = entry.custom_polygon {
                let name = if entry.name.trim().is_empty() {
                    format!("Box #{}", entry.feature_id)
                } else {
                    entry.name.trim().to_string()
                };
                out.push(NamedBoundaryInput {
                    feature_id: entry.feature_id,
                    name,
                    polygon: poly.clone(),
                });
                continue;
            }
            let bnd = self
                .boundaries
                .iter()
                .find(|b| b.id == entry.boundary_layer_id)
                .ok_or_else(|| AppError::LayerNotFound(entry.boundary_layer_id.clone()))?;
            let feat = bnd
                .features
                .iter()
                .find(|f| f.id == entry.feature_id)
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!(
                        "polygon #{} not found in boundary layer '{}'",
                        entry.feature_id, bnd.name
                    ))
                })?;
            let name = if entry.name.trim().is_empty() {
                format!("#{}", entry.feature_id)
            } else {
                entry.name.trim().to_string()
            };
            out.push(NamedBoundaryInput {
                feature_id: entry.feature_id,
                name,
                polygon: feat.polygon.clone(),
            });
        }
        Ok(out)
    }

    fn volume_boundary_meta_for_config(
        &self,
        cfg: &VolumeBoundaryConfig,
    ) -> (Option<String>, BoundarySelection, bool) {
        if !cfg.enabled || cfg.entries.is_empty() {
            return (None, BoundarySelection::None, false);
        }
        if cfg.entries.iter().any(|e| e.custom_polygon.is_some()) {
            return (None, BoundarySelection::None, true);
        }
        let first_layer = cfg.entries[0].boundary_layer_id.clone();
        let same_layer = cfg
            .entries
            .iter()
            .all(|e| e.boundary_layer_id == first_layer);
        if same_layer {
            let feature_ids = cfg.entries.iter().map(|e| e.feature_id).collect();
            (
                Some(first_layer.clone()),
                BoundarySelection::SelectedFeatures {
                    layer_id: first_layer,
                    feature_ids,
                },
                true,
            )
        } else {
            (Some(first_layer), BoundarySelection::None, true)
        }
    }

    fn restore_volume_boundary_config(
        &self,
        boundary_source: Option<&str>,
        selection: &BoundarySelection,
    ) -> VolumeBoundaryConfig {
        match selection {
            BoundarySelection::SelectedFeatures {
                layer_id,
                feature_ids,
            } => {
                let entries = feature_ids
                    .iter()
                    .filter_map(|&fid| {
                        let bnd = self.boundaries.iter().find(|b| b.id == *layer_id)?;
                        let feat = bnd.features.iter().find(|f| f.id == fid)?;
                        Some(VolumeBoundaryEntry {
                            boundary_layer_id: layer_id.clone(),
                            feature_id: fid,
                            name: if feat.label.trim().is_empty() {
                                format!("Polygon #{fid}")
                            } else {
                                feat.label.clone()
                            },
                            custom_polygon: None,
                        })
                    })
                    .collect::<Vec<_>>();
                VolumeBoundaryConfig {
                    enabled: !entries.is_empty(),
                    entries,
                }
            }
            BoundarySelection::AllInLayer { layer_id } => {
                let entries = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == *layer_id)
                    .map(|bnd| {
                        bnd.features
                            .iter()
                            .map(|f| VolumeBoundaryEntry {
                                boundary_layer_id: layer_id.clone(),
                                feature_id: f.id,
                                name: if f.label.trim().is_empty() {
                                    format!("Polygon #{}", f.id)
                                } else {
                                    f.label.clone()
                                },
                                custom_polygon: None,
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                VolumeBoundaryConfig {
                    enabled: !entries.is_empty(),
                    entries,
                }
            }
            BoundarySelection::None => {
                if let Some(layer_id) = boundary_source {
                    let entries = self
                        .boundaries
                        .iter()
                        .find(|b| b.id == layer_id)
                        .map(|bnd| {
                            bnd.features
                                .iter()
                                .map(|f| VolumeBoundaryEntry {
                                    boundary_layer_id: layer_id.to_string(),
                                    feature_id: f.id,
                                    name: if f.label.trim().is_empty() {
                                        format!("Polygon #{}", f.id)
                                    } else {
                                        f.label.clone()
                                    },
                                    custom_polygon: None,
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    VolumeBoundaryConfig {
                        enabled: !entries.is_empty(),
                        entries,
                    }
                } else {
                    VolumeBoundaryConfig::default()
                }
            }
        }
    }

    fn surface_by_id(&self, id: &str) -> Result<&SurfaceLayerState, AppError> {
        self.surfaces
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| AppError::LayerNotFound(id.to_string()))
    }

    /// Ensure a surface is hydrated and return `(name, Arc<TinMesh>, Arc<FlatBvh>)`.
    fn hydrated_surface_tin_bvh(
        &mut self,
        layer_id: &str,
    ) -> Result<(String, Arc<TinMesh>, Arc<FlatBvh>), AppError> {
        self.ensure_surface_hydrated(layer_id)?;
        let s = self.surface_by_id(layer_id)?;
        let tin = s.active_tin_arc().ok_or_else(|| {
            AppError::InvalidParameter(format!("surface '{}' has no resident TIN mesh", s.name))
        })?;
        let bvh = s.active_bvh_arc().ok_or_else(|| {
            AppError::InvalidParameter(format!("surface '{}' has no resident BVH", s.name))
        })?;
        Ok((s.name.clone(), tin, bvh))
    }

    /// Synchronously slice the active cross-section polyline across Topo, Pit Base, Seams,
    /// and any additional visible surfaces (`f64` exact slicer from M5.1).
    pub fn slice_active_section_sync(&mut self) -> Result<(), AppError> {
        let start = std::time::Instant::now();
        let line =
            self.section.active_line.clone().ok_or_else(|| {
                AppError::InvalidParameter("no active section cut line".to_string())
            })?;

        let mut used_ids: Vec<String> = Vec::new();
        let topo_owned = match self.section.topo_layer_id.clone() {
            Some(id) => {
                used_ids.push(id.clone());
                Some(self.hydrated_surface_tin_bvh(&id)?)
            }
            None => None,
        };
        let base_owned = match self.section.pit_base_layer_id.clone() {
            Some(id) => {
                used_ids.push(id.clone());
                Some(self.hydrated_surface_tin_bvh(&id)?)
            }
            None => None,
        };

        let seam_rows: Vec<(String, String, String)> = self
            .section
            .seams
            .iter()
            .filter_map(|seam| {
                Some((
                    seam.name.clone(),
                    seam.roof_layer_id.clone()?,
                    seam.floor_layer_id.clone()?,
                ))
            })
            .collect();
        let mut seam_owned = Vec::with_capacity(seam_rows.len());
        for (sname, rid, fid) in seam_rows {
            used_ids.push(rid.clone());
            used_ids.push(fid.clone());
            let (_, r_tin, r_bvh) = self.hydrated_surface_tin_bvh(&rid)?;
            let (_, f_tin, f_bvh) = self.hydrated_surface_tin_bvh(&fid)?;
            seam_owned.push((sname, r_tin, r_bvh, f_tin, f_bvh));
        }

        let seam_specs: Vec<SeamSectionSpec<'_>> = seam_owned
            .iter()
            .map(|(name, r_tin, r_bvh, f_tin, f_bvh)| SeamSectionSpec {
                name: name.as_str(),
                roof: r_tin.as_ref(),
                roof_bvh: r_bvh.as_ref(),
                floor: f_tin.as_ref(),
                floor_bvh: f_bvh.as_ref(),
            })
            .collect();

        let topo_tuple = topo_owned
            .as_ref()
            .map(|(n, t, b)| (n.as_str(), t.as_ref(), b.as_ref()));
        let base_tuple = base_owned
            .as_ref()
            .map(|(n, t, b)| (n.as_str(), t.as_ref(), b.as_ref()));
        let result = slice_multi_seam_section(&line, topo_tuple, base_tuple, &seam_specs);

        let extra_ids: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| s.visible && !used_ids.iter().any(|u| u == &s.id))
            .map(|s| s.id.clone())
            .collect();
        let mut extra_profiles = Vec::new();
        for sid in extra_ids {
            let (sname, tin, bvh) = self.hydrated_surface_tin_bvh(&sid)?;
            let color = self
                .surfaces
                .iter()
                .find(|s| s.id == sid)
                .map_or([0.6, 0.7, 0.6, 1.0], |s| s.solid_color);
            let prof = slice_surface_with_bvh(&sname, &tin, &bvh, &line);
            extra_profiles.push((sname, color, prof));
        }

        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        let total_len = result.line.total_length();
        self.section.display = Some(SectionDisplayData {
            result,
            extra_profiles,
            elapsed_ms,
        });
        self.section.needs_fit_view = true;
        self.status_message =
            format!("Cross-section sliced ({total_len:.2} m) in {elapsed_ms:.1} ms.");
        self.last_error = None;
        Ok(())
    }

    /// Dispatch cross-section slicing onto the background `rayon` worker.
    pub fn dispatch_slice_section(&mut self) -> Result<(), AppError> {
        let line =
            self.section.active_line.clone().ok_or_else(|| {
                AppError::InvalidParameter("no active section cut line".to_string())
            })?;

        let mut used_ids: Vec<String> = Vec::new();
        let topo = match self.section.topo_layer_id.clone() {
            Some(id) => {
                used_ids.push(id.clone());
                Some(self.hydrated_surface_tin_bvh(&id)?)
            }
            None => None,
        };
        let pit_base = match self.section.pit_base_layer_id.clone() {
            Some(id) => {
                used_ids.push(id.clone());
                Some(self.hydrated_surface_tin_bvh(&id)?)
            }
            None => None,
        };

        let seam_rows: Vec<(String, String, String)> = self
            .section
            .seams
            .iter()
            .filter_map(|seam| {
                Some((
                    seam.name.clone(),
                    seam.roof_layer_id.clone()?,
                    seam.floor_layer_id.clone()?,
                ))
            })
            .collect();
        let mut seams = Vec::with_capacity(seam_rows.len());
        for (sname, rid, fid) in seam_rows {
            used_ids.push(rid.clone());
            used_ids.push(fid.clone());
            let (_, roof, roof_bvh) = self.hydrated_surface_tin_bvh(&rid)?;
            let (_, floor, floor_bvh) = self.hydrated_surface_tin_bvh(&fid)?;
            seams.push(OwnedSeamSectionInput {
                name: sname,
                roof,
                roof_bvh,
                floor,
                floor_bvh,
            });
        }

        let extra_ids: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| s.visible && !used_ids.iter().any(|u| u == &s.id))
            .map(|s| s.id.clone())
            .collect();
        let mut extra_surfaces = Vec::with_capacity(extra_ids.len());
        for sid in extra_ids {
            let (name, mesh, bvh) = self.hydrated_surface_tin_bvh(&sid)?;
            let color = self
                .surfaces
                .iter()
                .find(|s| s.id == sid)
                .map_or([0.6, 0.7, 0.6, 1.0], |s| s.solid_color);
            extra_surfaces.push(OwnedSurfaceSectionInput {
                id: sid,
                name,
                color,
                mesh,
                bvh,
            });
        }

        let status = self.worker.submit(
            "Slice Cross-Section",
            JobRequest::SliceCrossSection {
                line,
                topo,
                pit_base,
                seams,
                extra_surfaces,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Synchronously compute Exact TIN-to-TIN Cut/Fill volume from current `volume` panel state.
    pub fn compute_cut_fill_sync(&mut self) -> Result<TinVolumeResult, AppError> {
        let start = std::time::Instant::now();
        let top_id = self
            .volume
            .cut_fill_top_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Top surface".to_string()))?;
        let bot_id = self
            .volume
            .cut_fill_bottom_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Bottom surface".to_string()))?;

        let (top_name, top_tin, _) = self.hydrated_surface_tin_bvh(&top_id)?;
        let (bottom_name, bottom_tin, _) = self.hydrated_surface_tin_bvh(&bot_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.cut_fill_boundaries)?;
        let overlap_warnings = detect_boundary_overlaps(&boundaries);

        let (rows, result) = if boundaries.is_empty() {
            let r = compute_tin_volume(&top_tin, &bottom_tin, None)?;
            (
                vec![CutFillRowResult {
                    feature_id: None,
                    name: "GLOBAL".to_string(),
                    bench_label: None,
                    min_z: None,
                    max_z: None,
                    result: r,
                }],
                r,
            )
        } else {
            let mut rows = Vec::with_capacity(boundaries.len());
            for bnd in &boundaries {
                let r = compute_tin_volume(
                    &top_tin,
                    &bottom_tin,
                    Some(std::slice::from_ref(&bnd.polygon)),
                )?;
                rows.push(CutFillRowResult {
                    feature_id: Some(bnd.feature_id),
                    name: bnd.name.clone(),
                    bench_label: None,
                    min_z: None,
                    max_z: None,
                    result: r,
                });
            }
            let total = aggregate_cut_fill_rows(&rows);
            (rows, total)
        };
        let (overlap_summary, overlap_error) =
            compute_cut_fill_overlap_summary(&top_tin, &bottom_tin, &boundaries);
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        self.volume.last_cut_fill = Some(CutFillDisplayResult {
            top_name,
            bottom_name,
            rows,
            result,
            overlap_warnings,
            overlap_summary,
            overlap_error,
            elapsed_ms,
        });
        self.last_error = None;
        Ok(result)
    }

    /// Validate configured elevation slices when `elevation_breakdown_enabled` is active.
    pub fn validate_volume_elevation_slices(&self) -> Result<(), AppError> {
        if !self.volume.elevation_breakdown_enabled {
            return Ok(());
        }
        if self.volume.elevation_slices.is_empty() {
            return Err(AppError::InvalidParameter(
                "add at least one elevation slice or disable Break down by Elevation".to_string(),
            ));
        }
        for (idx, slice) in self.volume.elevation_slices.iter().enumerate() {
            if slice.label.trim().is_empty() {
                return Err(AppError::InvalidParameter(format!(
                    "elevation slice #{} has an empty label",
                    idx + 1
                )));
            }
        }
        validate_elevation_slices(&self.volume.elevation_slices)?;
        Ok(())
    }

    /// Dispatch the currently active Volume / Multi-Seam SR / Overdig calculation to the worker.
    pub fn dispatch_active_volume_job(&mut self) -> Result<(), AppError> {
        match self.volume.active_tab {
            VolumeCalcTab::CutFill | VolumeCalcTab::PlanReview => self.dispatch_cut_fill(),
            VolumeCalcTab::MultiSeamSr => self.dispatch_multi_seam_sr(),
            VolumeCalcTab::Overdig => self.dispatch_overdig(),
        }
    }

    fn surface_name_by_id(&self, id: Option<&str>) -> Option<String> {
        let sid = id?;
        self.surfaces
            .iter()
            .find(|s| s.id == sid)
            .map(|s| s.name.clone())
    }

    fn find_surface_id_by_name(&self, name: &str) -> Option<String> {
        self.surfaces
            .iter()
            .find(|s| s.name == name)
            .or_else(|| {
                self.surfaces
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(name))
            })
            .map(|s| s.id.clone())
    }

    fn find_boundary_layer_by_name(&self, name: &str) -> Option<&BoundaryLayerState> {
        self.boundaries.iter().find(|b| b.name == name).or_else(|| {
            self.boundaries
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case(name))
        })
    }

    fn serialize_boundary_spec(
        &self,
        cfg: &VolumeBoundaryConfig,
    ) -> (SpecBoundaryMode, Option<String>, Vec<String>) {
        if !cfg.enabled || cfg.entries.is_empty() {
            return (SpecBoundaryMode::None, None, Vec::new());
        }
        let mut layer_name: Option<String> = None;
        let mut labels = Vec::with_capacity(cfg.entries.len());
        for entry in &cfg.entries {
            if entry.custom_polygon.is_some() {
                continue;
            }
            if layer_name.is_none() {
                layer_name = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == entry.boundary_layer_id)
                    .map(|b| b.name.clone());
            }
            let trimmed = entry.name.trim();
            if !trimmed.is_empty() {
                labels.push(trimmed.to_string());
            } else if let Some(bnd) = self
                .boundaries
                .iter()
                .find(|b| b.id == entry.boundary_layer_id)
            {
                if let Some(feat) = bnd.features.iter().find(|f| f.id == entry.feature_id) {
                    labels.push(feat.label.clone());
                }
            }
        }
        if layer_name.is_none() {
            return (SpecBoundaryMode::None, None, Vec::new());
        }
        (SpecBoundaryMode::SelectedFeatures, layer_name, labels)
    }

    fn resolve_boundary_spec(
        &self,
        mode: SpecBoundaryMode,
        layer_name: Option<&str>,
        labels: &[String],
        warnings: &mut Vec<String>,
    ) -> VolumeBoundaryConfig {
        match mode {
            SpecBoundaryMode::None => VolumeBoundaryConfig::default(),
            SpecBoundaryMode::AllInLayer => {
                let Some(lname) = layer_name else {
                    warnings.push("Boundary layer name missing in specification.".to_string());
                    return VolumeBoundaryConfig::default();
                };
                let Some(bnd) = self.find_boundary_layer_by_name(lname) else {
                    warnings.push(format!("Boundary layer '{lname}' not found in project."));
                    return VolumeBoundaryConfig::default();
                };
                let entries = bnd
                    .features
                    .iter()
                    .map(|f| VolumeBoundaryEntry {
                        boundary_layer_id: bnd.id.clone(),
                        feature_id: f.id,
                        name: f.label.clone(),
                        custom_polygon: None,
                    })
                    .collect();
                VolumeBoundaryConfig {
                    enabled: true,
                    entries,
                }
            }
            SpecBoundaryMode::SelectedFeatures => {
                let Some(lname) = layer_name else {
                    warnings.push("Boundary layer name missing in specification.".to_string());
                    return VolumeBoundaryConfig::default();
                };
                let Some(bnd) = self.find_boundary_layer_by_name(lname) else {
                    warnings.push(format!("Boundary layer '{lname}' not found in project."));
                    return VolumeBoundaryConfig::default();
                };
                let mut entries = Vec::new();
                for lbl in labels {
                    let matched = bnd.features.iter().find(|f| f.label == *lbl).or_else(|| {
                        bnd.features
                            .iter()
                            .find(|f| f.label.eq_ignore_ascii_case(lbl))
                    });
                    if let Some(feat) = matched {
                        entries.push(VolumeBoundaryEntry {
                            boundary_layer_id: bnd.id.clone(),
                            feature_id: feat.id,
                            name: feat.label.clone(),
                            custom_polygon: None,
                        });
                    } else {
                        warnings.push(format!(
                            "Boundary feature '{lbl}' not found in layer '{}'.",
                            bnd.name
                        ));
                    }
                }
                VolumeBoundaryConfig {
                    enabled: !entries.is_empty(),
                    entries,
                }
            }
        }
    }

    /// Build a versioned [`FormSpecEnvelope`] from the currently active Volume / SR / Overdig form.
    pub fn build_active_form_spec(&self, name: &str) -> FormSpecEnvelope {
        let payload = match self.volume.active_tab {
            VolumeCalcTab::CutFill | VolumeCalcTab::PlanReview => {
                let (boundary_mode, boundary_layer_name, boundary_labels) =
                    self.serialize_boundary_spec(&self.volume.cut_fill_boundaries);
                FormSpecPayload::CutFill(CutFillSpec {
                    top_surface_name: self
                        .surface_name_by_id(self.volume.cut_fill_top_id.as_deref()),
                    bottom_surface_name: self
                        .surface_name_by_id(self.volume.cut_fill_bottom_id.as_deref()),
                    boundary_mode,
                    boundary_layer_name,
                    boundary_labels,
                    elevation_breakdown_enabled: self.volume.elevation_breakdown_enabled,
                    elevation_slices: self.volume.elevation_slices.clone(),
                    populate_preset: Some(self.volume.populate_preset.clone()),
                })
            }
            VolumeCalcTab::MultiSeamSr => {
                let (boundary_mode, boundary_layer_name, boundary_labels) =
                    self.serialize_boundary_spec(&self.volume.sr_boundaries);
                let seams = self
                    .volume
                    .sr_seams
                    .iter()
                    .map(|row| SeamSpecEntry {
                        name: row.name.clone(),
                        roof_surface_name: self.surface_name_by_id(row.roof_layer_id.as_deref()),
                        floor_surface_name: self.surface_name_by_id(row.floor_layer_id.as_deref()),
                        sg: row.sg,
                        recovery: row.recovery,
                        cot_m: row.cot_m,
                    })
                    .collect();
                FormSpecPayload::MultiSeamSr(MultiSeamSrSpec {
                    topo_surface_name: self.surface_name_by_id(self.volume.sr_topo_id.as_deref()),
                    pit_base_surface_name: self
                        .surface_name_by_id(self.volume.sr_pit_base_id.as_deref()),
                    seams,
                    boundary_mode,
                    boundary_layer_name,
                    boundary_labels,
                    elevation_breakdown_enabled: self.volume.elevation_breakdown_enabled,
                    elevation_slices: self.volume.elevation_slices.clone(),
                    populate_preset: Some(self.volume.populate_preset.clone()),
                })
            }
            VolumeCalcTab::Overdig => {
                let (boundary_mode, boundary_layer_name, boundary_labels) =
                    self.serialize_boundary_spec(&self.volume.overdig_boundaries);
                FormSpecPayload::Overdig(OverdigSpec {
                    actual_surface_name: self
                        .surface_name_by_id(self.volume.overdig_actual_id.as_deref()),
                    design_surface_name: self
                        .surface_name_by_id(self.volume.overdig_design_id.as_deref()),
                    tolerance_m: self.volume.overdig_tolerance_m,
                    boundary_mode,
                    boundary_layer_name,
                    boundary_labels,
                })
            }
        };

        FormSpecEnvelope {
            schema_version: FORM_SPEC_SCHEMA_VERSION,
            subcategory: SPEC_SUBCATEGORY_CALCULATE.to_string(),
            form: payload.form_id().to_string(),
            name: name.trim().to_string(),
            saved_at_utc: current_utc_iso8601(),
            payload,
        }
    }

    /// Apply a loaded [`FormSpecEnvelope`] to the active Volume / SR / Overdig form.
    ///
    /// Rejects form mismatches without mutating state. Missing surface or boundary layers are set
    /// to `None` while preserving all other fields, recording warnings both in
    /// `volume.spec_missing_layer_warnings` and the Feedback Console (`WARN`).
    pub fn apply_form_spec(
        &mut self,
        envelope: FormSpecEnvelope,
        source_path: Option<PathBuf>,
    ) -> Result<(), String> {
        let expected_form = self.volume.active_tab.spec_form_id();
        if envelope.form != expected_form || envelope.payload.form_id() != expected_form {
            return Err(format!(
                "Form mismatch: specification '{}' is for '{}', but active form is '{}'.",
                envelope.name, envelope.form, expected_form
            ));
        }

        let mut warnings = Vec::new();
        let match_surface =
            |state: &AppState, role: &str, name: Option<&str>, warnings: &mut Vec<String>| {
                let n = name?;
                if let Some(id) = state.find_surface_id_by_name(n) {
                    Some(id)
                } else {
                    warnings.push(format!("{role} surface '{n}' not found in project."));
                    None
                }
            };

        match envelope.payload {
            FormSpecPayload::CutFill(spec) => {
                let top_id =
                    match_surface(self, "Top", spec.top_surface_name.as_deref(), &mut warnings);
                let bot_id = match_surface(
                    self,
                    "Bottom",
                    spec.bottom_surface_name.as_deref(),
                    &mut warnings,
                );
                let bnd_cfg = self.resolve_boundary_spec(
                    spec.boundary_mode,
                    spec.boundary_layer_name.as_deref(),
                    &spec.boundary_labels,
                    &mut warnings,
                );
                self.volume.cut_fill_top_id = top_id;
                self.volume.cut_fill_bottom_id = bot_id;
                self.volume.cut_fill_boundaries = bnd_cfg;
                self.volume.elevation_breakdown_enabled = spec.elevation_breakdown_enabled;
                self.volume.elevation_slices = spec.elevation_slices;
                if let Some(preset) = spec.populate_preset {
                    self.volume.populate_preset = preset;
                }
            }
            FormSpecPayload::MultiSeamSr(spec) => {
                let topo_id = match_surface(
                    self,
                    "Topo",
                    spec.topo_surface_name.as_deref(),
                    &mut warnings,
                );
                let base_id = match_surface(
                    self,
                    "Pit Base",
                    spec.pit_base_surface_name.as_deref(),
                    &mut warnings,
                );
                let bnd_cfg = self.resolve_boundary_spec(
                    spec.boundary_mode,
                    spec.boundary_layer_name.as_deref(),
                    &spec.boundary_labels,
                    &mut warnings,
                );
                let mut seam_rows = Vec::with_capacity(spec.seams.len());
                for seam in spec.seams {
                    let roof_id = match_surface(
                        self,
                        &format!("Seam '{}' Roof", seam.name),
                        seam.roof_surface_name.as_deref(),
                        &mut warnings,
                    );
                    let floor_id = match_surface(
                        self,
                        &format!("Seam '{}' Floor", seam.name),
                        seam.floor_surface_name.as_deref(),
                        &mut warnings,
                    );
                    seam_rows.push(SrSeamRowState {
                        name: seam.name,
                        roof_layer_id: roof_id,
                        floor_layer_id: floor_id,
                        sg: seam.sg,
                        recovery: seam.recovery,
                        cot_m: seam.cot_m,
                    });
                }
                self.volume.sr_topo_id = topo_id;
                self.volume.sr_pit_base_id = base_id;
                self.volume.sr_boundaries = bnd_cfg;
                self.volume.sr_seams = seam_rows;
                self.volume.elevation_breakdown_enabled = spec.elevation_breakdown_enabled;
                self.volume.elevation_slices = spec.elevation_slices;
                if let Some(preset) = spec.populate_preset {
                    self.volume.populate_preset = preset;
                }
            }
            FormSpecPayload::Overdig(spec) => {
                let actual_id = match_surface(
                    self,
                    "Actual",
                    spec.actual_surface_name.as_deref(),
                    &mut warnings,
                );
                let design_id = match_surface(
                    self,
                    "Design",
                    spec.design_surface_name.as_deref(),
                    &mut warnings,
                );
                let bnd_cfg = self.resolve_boundary_spec(
                    spec.boundary_mode,
                    spec.boundary_layer_name.as_deref(),
                    &spec.boundary_labels,
                    &mut warnings,
                );
                self.volume.overdig_actual_id = actual_id;
                self.volume.overdig_design_id = design_id;
                self.volume.overdig_tolerance_m = spec.tolerance_m.max(0.0);
                self.volume.overdig_boundaries = bnd_cfg;
            }
            FormSpecPayload::SelectionFilter(_)
            | FormSpecPayload::SelectionSet(_)
            | FormSpecPayload::Contour(_) => {
                return Err(format!(
                    "Specification '{}' ({}) is not a volume calculation form.",
                    envelope.name, envelope.form
                ));
            }
        }

        self.volume.spec_missing_layer_warnings = warnings.clone();
        for w in &warnings {
            self.log_warn(format!("Loaded spec '{}': {w}", envelope.name));
        }
        self.volume.active_spec_name = Some(envelope.name.clone());
        self.volume.active_spec_path = source_path;
        self.status_message = if warnings.is_empty() {
            format!("Loaded form specification '{}'.", envelope.name)
        } else {
            format!(
                "Loaded form specification '{}' with {} missing-layer warning(s).",
                envelope.name,
                warnings.len()
            )
        };
        self.last_error = None;
        Ok(())
    }

    /// Copy only `elevation_slices` (and optional `populate_preset`) from another `.hvxspec`
    /// without modifying active surfaces, seams, or boundaries.
    pub fn copy_benches_from_spec(&mut self, envelope: &FormSpecEnvelope) -> Result<usize, String> {
        let (slices, preset) = match &envelope.payload {
            FormSpecPayload::CutFill(s) => (&s.elevation_slices, s.populate_preset.as_ref()),
            FormSpecPayload::MultiSeamSr(s) => (&s.elevation_slices, s.populate_preset.as_ref()),
            FormSpecPayload::Overdig(_)
            | FormSpecPayload::SelectionFilter(_)
            | FormSpecPayload::SelectionSet(_)
            | FormSpecPayload::Contour(_) => {
                return Err(format!(
                    "Specification '{}' ({}) does not contain elevation benches.",
                    envelope.name, envelope.form
                ));
            }
        };
        let count = slices.len();
        self.volume.elevation_slices = slices.clone();
        if count > 0 {
            self.volume.elevation_breakdown_enabled = true;
        }
        if let Some(p) = preset {
            self.volume.populate_preset = p.clone();
        }
        self.status_message = format!(
            "Copied {count} elevation bench(es) from specification '{}'.",
            envelope.name
        );
        self.last_error = None;
        Ok(count)
    }

    /// Save the active form specification into `<project_dir>/specs/<subcategory>/<form>/<name>.hvxspec`.
    pub fn save_active_form_spec_to_project(&mut self, name: &str) -> Result<PathBuf, String> {
        let root = self.project_dir.clone().ok_or_else(|| {
            "No project folder is open; use Save As to choose a file.".to_string()
        })?;
        let envelope = self.build_active_form_spec(name);
        let saved_path = save_form_spec_to_project(&root, &envelope).map_err(|e| e.to_string())?;
        self.volume.active_spec_name = Some(envelope.name.clone());
        self.volume.active_spec_path = Some(saved_path.clone());
        self.status_message = format!(
            "Saved form specification '{}' to {}",
            envelope.name,
            saved_path.display()
        );
        self.last_error = None;
        Ok(saved_path)
    }

    /// Save the active form specification to an arbitrary `.hvxspec` path on disk.
    pub fn save_active_form_spec_to_path(&mut self, path: &Path, name: &str) -> Result<(), String> {
        let envelope = self.build_active_form_spec(name);
        save_form_spec_to_path(path, &envelope).map_err(|e| e.to_string())?;
        self.volume.active_spec_name = Some(envelope.name.clone());
        self.volume.active_spec_path = Some(path.to_path_buf());
        self.status_message = format!(
            "Saved form specification '{}' to {}",
            envelope.name,
            path.display()
        );
        self.last_error = None;
        Ok(())
    }

    /// Dispatch Exact TIN-to-TIN Cut/Fill volume calculation to the background worker.
    pub fn dispatch_cut_fill(&mut self) -> Result<(), AppError> {
        self.validate_volume_elevation_slices()?;
        let top_id = self
            .volume
            .cut_fill_top_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Top surface".to_string()))?;
        let bot_id = self
            .volume
            .cut_fill_bottom_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Bottom surface".to_string()))?;

        let (top_name, top, _) = self.hydrated_surface_tin_bvh(&top_id)?;
        let (bottom_name, bottom, _) = self.hydrated_surface_tin_bvh(&bot_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.cut_fill_boundaries)?;
        let elevation_slices = if self.volume.elevation_breakdown_enabled {
            Some(self.volume.elevation_slices.clone())
        } else {
            None
        };

        let status = self.worker.submit(
            "Cut/Fill Volume",
            JobRequest::ComputeCutFill {
                top_name,
                top,
                bottom_name,
                bottom,
                boundaries,
                elevation_slices,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Synchronously compute Multi-Seam Stripping Ratio from current `volume` panel state.
    pub fn compute_multi_seam_sr_sync(&mut self) -> Result<MultiSeamGeomResult, AppError> {
        let start = std::time::Instant::now();
        let topo_id = self
            .volume
            .sr_topo_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Topo surface".to_string()))?;
        let base_id = self
            .volume
            .sr_pit_base_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Pit Base surface".to_string()))?;

        let (topo_name, topo_tin, _) = self.hydrated_surface_tin_bvh(&topo_id)?;
        let (pit_base_name, pit_base_tin, _) = self.hydrated_surface_tin_bvh(&base_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.sr_boundaries)?;
        let overlap_warnings = detect_boundary_overlaps(&boundaries);

        let sr_rows = self.volume.sr_seams.clone();
        let mut owned_seams = Vec::with_capacity(sr_rows.len());
        for row in sr_rows {
            let rid = row.roof_layer_id.ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Roof surface", row.name))
            })?;
            let fid = row.floor_layer_id.ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Floor surface", row.name))
            })?;
            let (_, roof_tin, _) = self.hydrated_surface_tin_bvh(&rid)?;
            let (_, floor_tin, _) = self.hydrated_surface_tin_bvh(&fid)?;
            owned_seams.push((
                row.name,
                roof_tin,
                floor_tin,
                row.sg,
                row.recovery,
                row.cot_m,
            ));
        }
        let seam_inputs: Vec<SeamInput<'_>> = owned_seams
            .iter()
            .map(|(name, roof, floor, sg, recovery, cot)| SeamInput {
                name: name.as_str(),
                roof: roof.as_ref(),
                floor: floor.as_ref(),
                sg: *sg,
                recovery: *recovery,
                cot: *cot,
            })
            .collect();

        let (rows, result) = if boundaries.is_empty() {
            let r = compute_multi_seam_sr(&topo_tin, &pit_base_tin, &seam_inputs, None)?;
            (
                vec![MultiSeamRowResult {
                    feature_id: None,
                    name: "GLOBAL".to_string(),
                    bench_label: None,
                    min_z: None,
                    max_z: None,
                    result: r.clone(),
                }],
                r,
            )
        } else {
            let mut rows = Vec::with_capacity(boundaries.len());
            for bnd in &boundaries {
                let r = compute_multi_seam_sr(
                    &topo_tin,
                    &pit_base_tin,
                    &seam_inputs,
                    Some(std::slice::from_ref(&bnd.polygon)),
                )?;
                rows.push(MultiSeamRowResult {
                    feature_id: Some(bnd.feature_id),
                    name: bnd.name.clone(),
                    bench_label: None,
                    min_z: None,
                    max_z: None,
                    result: r,
                });
            }
            let total = aggregate_multi_seam_rows(&rows);
            (rows, total)
        };
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        self.volume.last_multi_seam = Some(MultiSeamDisplayResult {
            topo_name,
            pit_base_name,
            rows,
            result: result.clone(),
            overlap_warnings,
            elapsed_ms,
        });
        self.last_error = None;
        Ok(result)
    }

    /// Dispatch Multi-Seam Stripping Ratio calculation to the background worker.
    pub fn dispatch_multi_seam_sr(&mut self) -> Result<(), AppError> {
        self.validate_volume_elevation_slices()?;
        let topo_id = self
            .volume
            .sr_topo_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Topo surface".to_string()))?;
        let base_id = self
            .volume
            .sr_pit_base_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Pit Base surface".to_string()))?;

        let (topo_name, topo, _) = self.hydrated_surface_tin_bvh(&topo_id)?;
        let (pit_base_name, pit_base, _) = self.hydrated_surface_tin_bvh(&base_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.sr_boundaries)?;
        let elevation_slices = if self.volume.elevation_breakdown_enabled {
            Some(self.volume.elevation_slices.clone())
        } else {
            None
        };

        let sr_rows = self.volume.sr_seams.clone();
        let mut seams = Vec::with_capacity(sr_rows.len());
        for row in sr_rows {
            let rid = row.roof_layer_id.ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Roof surface", row.name))
            })?;
            let fid = row.floor_layer_id.ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Floor surface", row.name))
            })?;
            let (_, roof, _) = self.hydrated_surface_tin_bvh(&rid)?;
            let (_, floor, _) = self.hydrated_surface_tin_bvh(&fid)?;
            seams.push(OwnedSeamSrInput {
                name: row.name,
                roof,
                floor,
                sg: row.sg,
                recovery: row.recovery,
                cot: row.cot_m,
            });
        }

        let status = self.worker.submit(
            "Multi-Seam SR",
            JobRequest::ComputeMultiSeamSr {
                topo_name,
                topo,
                pit_base_name,
                pit_base,
                seams,
                boundaries,
                elevation_slices,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Synchronously compute Overdig/Underdig (`±τ`) from current `volume` panel state.
    pub fn compute_overdig_sync(&mut self) -> Result<OverdigGeomResult, AppError> {
        let start = std::time::Instant::now();
        let actual_id = self
            .volume
            .overdig_actual_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Actual surface".to_string()))?;
        let design_id = self
            .volume
            .overdig_design_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Design surface".to_string()))?;

        let (actual_name, actual_tin, _) = self.hydrated_surface_tin_bvh(&actual_id)?;
        let (design_name, design_tin, _) = self.hydrated_surface_tin_bvh(&design_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.overdig_boundaries)?;
        let overlap_warnings = detect_boundary_overlaps(&boundaries);
        let tol = self.volume.overdig_tolerance_m;

        let (rows, result) = if boundaries.is_empty() {
            let r = compute_overdig_underdig(&actual_tin, &design_tin, tol, None)?;
            (
                vec![OverdigRowResult {
                    feature_id: None,
                    name: "GLOBAL".to_string(),
                    result: r,
                }],
                r,
            )
        } else {
            let mut rows = Vec::with_capacity(boundaries.len());
            for bnd in &boundaries {
                let r = compute_overdig_underdig(
                    &actual_tin,
                    &design_tin,
                    tol,
                    Some(std::slice::from_ref(&bnd.polygon)),
                )?;
                rows.push(OverdigRowResult {
                    feature_id: Some(bnd.feature_id),
                    name: bnd.name.clone(),
                    result: r,
                });
            }
            let total = aggregate_overdig_rows(&rows, tol);
            (rows, total)
        };
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        self.volume.last_overdig = Some(OverdigDisplayResult {
            actual_name,
            design_name,
            rows,
            result,
            overlap_warnings,
            elapsed_ms,
        });
        self.last_error = None;
        Ok(result)
    }

    /// Dispatch Overdig/Underdig calculation to the background worker.
    pub fn dispatch_overdig(&mut self) -> Result<(), AppError> {
        let actual_id = self
            .volume
            .overdig_actual_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Actual surface".to_string()))?;
        let design_id = self
            .volume
            .overdig_design_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("select Design surface".to_string()))?;

        let (actual_name, actual, _) = self.hydrated_surface_tin_bvh(&actual_id)?;
        let (design_name, design, _) = self.hydrated_surface_tin_bvh(&design_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.overdig_boundaries)?;

        let status = self.worker.submit(
            "Overdig / Underdig",
            JobRequest::ComputeOverdig {
                actual_name,
                actual,
                design_name,
                design,
                tolerance_m: self.volume.overdig_tolerance_m,
                boundaries,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Plan Review (Cut-Only / Fill-Only + 2D Overlays + 3D Rainbow + Havvr Export)
    // -------------------------------------------------------------------------

    fn sync_overlay_selection_list(
        boundaries: &[BoundaryLayerState],
        target: &mut Vec<PlanReviewOverlaySelection>,
    ) {
        let existing_ids: Vec<String> = boundaries.iter().map(|b| b.id.clone()).collect();
        target.retain(|ov| existing_ids.iter().any(|id| id == &ov.boundary_layer_id));

        for bnd in boundaries {
            if !target.iter().any(|ov| ov.boundary_layer_id == bnd.id) {
                target.push(PlanReviewOverlaySelection {
                    boundary_layer_id: bnd.id.clone(),
                    enabled: false,
                    custom_name: bnd.name.clone(),
                    color_hex: rgba_to_hex(bnd.color),
                    dash: OverlayDashStyle::Solid,
                });
            }
        }
    }

    /// Keep `self.volume.plan_review.overlays` synchronized with current CAD/boundary layers.
    pub fn sync_plan_review_overlays(&mut self) {
        Self::sync_overlay_selection_list(&self.boundaries, &mut self.volume.plan_review.overlays);
    }

    /// Keep `self.export_havvr.export_2d.layers` synchronized with current CAD/boundary layers.
    pub fn sync_havvr_2d_layers(&mut self) {
        Self::sync_overlay_selection_list(
            &self.boundaries,
            &mut self.export_havvr.export_2d.layers,
        );
    }

    /// Keep `self.export_havvr.export_3d.surfaces` synchronized with current TIN surface layers.
    pub fn sync_havvr_3d_surfaces(&mut self) {
        let existing_ids: Vec<String> = self.surfaces.iter().map(|s| s.id.clone()).collect();
        self.export_havvr
            .export_3d
            .surfaces
            .retain(|sel| existing_ids.iter().any(|id| id == &sel.surface_layer_id));

        for surf in &self.surfaces {
            if !self
                .export_havvr
                .export_3d
                .surfaces
                .iter()
                .any(|sel| sel.surface_layer_id == surf.id)
            {
                self.export_havvr
                    .export_3d
                    .surfaces
                    .push(Havvr3dSurfaceSelection {
                        surface_layer_id: surf.id.clone(),
                        enabled: false,
                        custom_name: surf.name.clone(),
                        color_hex: havex_io::ensure_contrast_hex_on_white(&rgba_to_hex(
                            surf.solid_color,
                        )),
                        dash: OverlayDashStyle::Solid,
                    });
            }
        }
    }

    /// Extract 2D vector paths for all checked `PlanReviewOverlaySelection` layers.
    pub fn extract_custom_overlays_for_plan_review(&mut self) -> Vec<CustomOverlaySpec> {
        self.sync_plan_review_overlays();
        let selections: Vec<PlanReviewOverlaySelection> = self
            .volume
            .plan_review
            .overlays
            .iter()
            .filter(|ov| ov.enabled)
            .cloned()
            .collect();
        self.extract_overlays_from_selections(selections)
    }

    /// Extract 2D vector paths (polylines/polygons only; standalone points are excluded)
    /// for all checked standalone `2D Export` layers.
    pub fn extract_havvr_2d_layers(&mut self) -> Vec<havex_io::Havvr2dLayerSpec> {
        self.sync_havvr_2d_layers();
        let selections: Vec<PlanReviewOverlaySelection> = self
            .export_havvr
            .export_2d
            .layers
            .iter()
            .filter(|ov| ov.enabled)
            .cloned()
            .collect();
        self.extract_overlays_from_selections(selections)
            .into_iter()
            .map(|ov| havex_io::Havvr2dLayerSpec {
                name: ov.name,
                color_hex: ov.color_hex,
                dash: ov.dash,
                paths: ov.paths,
                points: Vec::new(),
            })
            .collect()
    }

    fn extract_overlays_from_selections(
        &mut self,
        selections: Vec<PlanReviewOverlaySelection>,
    ) -> Vec<CustomOverlaySpec> {
        let mut out = Vec::new();
        for sel in selections {
            let needs_hydrate = self
                .boundaries
                .iter()
                .find(|b| b.id == sel.boundary_layer_id)
                .is_some_and(|b| {
                    b.raw_data.is_none()
                        && (b.cold_source.is_some() || b.hvxgrp_cold_source.is_some())
                });
            if needs_hydrate {
                let _ = self.hydrate_cad_layer(&sel.boundary_layer_id);
            }

            let Some(bnd) = self
                .boundaries
                .iter()
                .find(|b| b.id == sel.boundary_layer_id)
            else {
                continue;
            };

            let mut paths: Vec<Vec<[f64; 2]>> = Vec::new();
            if let Some(ref raw) = bnd.raw_data {
                for poly in &raw.strings.polylines {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let mut pts: Vec<[f64; 2]> = poly
                        .vertices
                        .iter()
                        .filter(|v| v.x.is_finite() && v.y.is_finite())
                        .map(|v| [v.x, v.y])
                        .collect();
                    if poly.closed && pts.len() >= 3 {
                        if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                            if (first[0] - last[0]).abs() > 1e-9
                                || (first[1] - last[1]).abs() > 1e-9
                            {
                                pts.push(first);
                            }
                        }
                    }
                    if pts.len() >= 2 {
                        paths.push(pts);
                    }
                }
            }
            if paths.is_empty() {
                for feat in &bnd.features {
                    if feat.polygon.exterior.len() >= 3 {
                        let mut ring: Vec<[f64; 2]> =
                            feat.polygon.exterior.iter().map(|p| [p.x, p.y]).collect();
                        if let Some(&first) = ring.first() {
                            ring.push(first);
                        }
                        paths.push(ring);
                    }
                    for hole in &feat.polygon.holes {
                        if hole.len() >= 3 {
                            let mut ring: Vec<[f64; 2]> = hole.iter().map(|p| [p.x, p.y]).collect();
                            if let Some(&first) = ring.first() {
                                ring.push(first);
                            }
                            paths.push(ring);
                        }
                    }
                }
            }

            if !paths.is_empty() {
                let trimmed = sel.custom_name.trim();
                let export_name = if trimmed.is_empty() {
                    bnd.name.clone()
                } else {
                    trimmed.to_string()
                };
                out.push(CustomOverlaySpec {
                    name: export_name,
                    color_hex: sel.color_hex.clone(),
                    dash: sel.dash,
                    paths,
                });
            }
        }
        out
    }

    /// Extract multi-color 2D pit design lines (`Garis Desain`) for the selected Plan Review
    /// design surface from its linked CAD layer(s) or source DXF file.
    #[allow(clippy::type_complexity)]
    pub fn extract_design_lines_for_plan_review(
        &mut self,
        design_id: &str,
    ) -> (Vec<(Vec<[f64; 2]>, String)>, Option<PathBuf>) {
        let mut matched_ids: Vec<String> = self
            .boundaries
            .iter()
            .filter(|b| b.built_surface_id.as_deref() == Some(design_id))
            .map(|b| b.id.clone())
            .collect();

        let surf_info = self.surfaces.iter().find(|s| s.id == design_id).map(|s| {
            (
                s.name.clone(),
                s.source_path.clone(),
                s.source_layer_name.clone(),
            )
        });

        if matched_ids.is_empty() {
            if let Some((surf_name, surf_path, surf_layer)) = &surf_info {
                if let Some(sp) = surf_path {
                    let by_path: Vec<(String, String)> = self
                        .boundaries
                        .iter()
                        .filter(|b| b.source_path.as_deref() == Some(sp.as_path()))
                        .map(|b| (b.id.clone(), b.name.clone()))
                        .collect();
                    if let Some(ln) = surf_layer.as_deref().filter(|s| !s.trim().is_empty()) {
                        let narrowed: Vec<String> = by_path
                            .iter()
                            .filter(|(_, name)| name.eq_ignore_ascii_case(ln))
                            .map(|(id, _)| id.clone())
                            .collect();
                        if !narrowed.is_empty() {
                            matched_ids = narrowed;
                        } else {
                            matched_ids = by_path.into_iter().map(|(id, _)| id).collect();
                        }
                    } else {
                        matched_ids = by_path.into_iter().map(|(id, _)| id).collect();
                    }
                }
                if matched_ids.is_empty() {
                    let target_name = surf_layer
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(surf_name.as_str());
                    matched_ids = self
                        .boundaries
                        .iter()
                        .filter(|b| b.name.eq_ignore_ascii_case(target_name))
                        .map(|b| b.id.clone())
                        .collect();
                }
            }
        }

        let mut lines: Vec<(Vec<[f64; 2]>, String)> = Vec::new();
        for id in &matched_ids {
            let needs_hydrate = self
                .boundaries
                .iter()
                .find(|b| b.id == *id)
                .is_some_and(|b| {
                    b.raw_data.is_none()
                        && (b.cold_source.is_some() || b.hvxgrp_cold_source.is_some())
                });
            if needs_hydrate {
                let _ = self.hydrate_cad_layer(id);
            }
            if let Some(bnd) = self.boundaries.iter().find(|b| b.id == *id) {
                if let Some(ref raw) = bnd.raw_data {
                    let fallback_hex = rgba_to_hex(bnd.color);
                    lines.extend(havex_io::extract_colored_design_lines_from_raw(
                        raw,
                        &fallback_hex,
                        bnd.use_entity_styles,
                    ));
                }
            }
        }

        let fallback_dxf = if lines.is_empty() {
            surf_info.and_then(|(_, sp, _)| {
                sp.filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("dxf"))
                })
            })
        } else {
            None
        };

        (lines, fallback_dxf)
    }

    /// Keep `self.volume.plan_review.extra_surfaces` synchronized with current TIN surface layers.
    pub fn sync_plan_review_extra_surfaces(&mut self) {
        let existing_ids: Vec<String> = self.surfaces.iter().map(|s| s.id.clone()).collect();
        self.volume
            .plan_review
            .extra_surfaces
            .retain(|sel| existing_ids.iter().any(|id| id == &sel.surface_layer_id));

        for surf in &self.surfaces {
            if !self
                .volume
                .plan_review
                .extra_surfaces
                .iter()
                .any(|sel| sel.surface_layer_id == surf.id)
            {
                self.volume
                    .plan_review
                    .extra_surfaces
                    .push(PlanReviewExtraSurfaceSelection {
                        surface_layer_id: surf.id.clone(),
                        enabled: false,
                        color_hex: rgba_to_hex(surf.solid_color),
                        dash: OverlayDashStyle::Solid,
                    });
            }
        }
    }

    /// Hydrate and collect all checked extra section surfaces for Havvr Viewer export,
    /// skipping the 3 core Plan Review surfaces already included in `arrays`/`tin`.
    pub fn extract_extra_surfaces_for_plan_review(
        &mut self,
        core_ids: [&str; 3],
    ) -> Result<Vec<crate::worker::ExtraSectionSurfacePayload>, AppError> {
        self.sync_plan_review_extra_surfaces();
        let selections: Vec<PlanReviewExtraSurfaceSelection> = self
            .volume
            .plan_review
            .extra_surfaces
            .iter()
            .filter(|sel| sel.enabled && !core_ids.contains(&sel.surface_layer_id.as_str()))
            .cloned()
            .collect();

        let mut out = Vec::with_capacity(selections.len());
        for sel in selections {
            let (name, tin, _) = self.hydrated_surface_tin_bvh(&sel.surface_layer_id)?;
            out.push((name, sel.color_hex, sel.dash, tin));
        }
        Ok(out)
    }

    /// Resolve a GPS calibration preset when `include_gps` is enabled.
    pub fn resolved_gps_for(
        &self,
        include_gps: bool,
        selected_preset: &Option<String>,
    ) -> Option<GeoRefCalibration> {
        if !include_gps {
            return None;
        }
        if let Some(ref name) = selected_preset {
            if let Some(entry) = self.gps_calibration.presets.get(name) {
                return Some(entry.calibration.clone());
            }
        }
        self.gps_calibration.presets.active_calibration().cloned()
    }

    /// Resolve the active GPS calibration for Plan Review Havvr export when `include_gps` is enabled.
    pub fn resolved_plan_review_gps(&self) -> Option<GeoRefCalibration> {
        self.resolved_gps_for(
            self.volume.plan_review.include_gps,
            &self.volume.plan_review.selected_gps_preset,
        )
    }

    /// Hydrate and collect all checked TIN surfaces for standalone Havvr 3D package export.
    pub fn extract_havvr_3d_surfaces(
        &mut self,
    ) -> Result<Vec<crate::worker::Havvr3dSurfacePayload>, AppError> {
        self.sync_havvr_3d_surfaces();
        let selections: Vec<Havvr3dSurfaceSelection> = self
            .export_havvr
            .export_3d
            .surfaces
            .iter()
            .filter(|sel| sel.enabled)
            .cloned()
            .collect();

        let mut out = Vec::with_capacity(selections.len());
        for sel in selections {
            let group = self
                .surfaces
                .iter()
                .find(|s| s.id == sel.surface_layer_id)
                .map(|s| s.resolved_group_name())
                .filter(|g| !g.trim().is_empty());
            let (default_name, tin, _) = self.hydrated_surface_tin_bvh(&sel.surface_layer_id)?;
            let trimmed = sel.custom_name.trim();
            let export_name = if trimmed.is_empty() {
                default_name
            } else {
                trimmed.to_string()
            };
            out.push(crate::worker::Havvr3dSurfacePayload {
                name: export_name,
                color_hex: sel.color_hex,
                dash: sel.dash,
                group,
                tin,
            });
        }
        Ok(out)
    }

    /// Dispatch exporting checked 2D CAD/boundary layers as a standalone Havvr 2D ZIP package.
    pub fn dispatch_export_havvr_2d_zip(&mut self, out_zip: PathBuf) -> Result<(), AppError> {
        let layers = self.extract_havvr_2d_layers();
        if layers.is_empty() {
            return Err(AppError::InvalidParameter(
                "centang minimal satu layer 2D yang memiliki geometri sebelum export".to_string(),
            ));
        }
        let geo_ref = if self.export_havvr.export_2d.include_gps {
            let cal = self
                .resolved_gps_for(true, &self.export_havvr.export_2d.selected_gps_preset)
                .ok_or_else(|| {
                    AppError::InvalidParameter(
                        "GPS Calibration aktif tetapi belum ada preset GPS tersimpan; buka Project Settings → GPS Calibration".to_string(),
                    )
                })?;
            Some(cal)
        } else {
            None
        };
        let title = self.export_havvr.export_2d.title.clone();
        if self.worker.is_busy() {
            return Err(AppError::InvalidParameter(
                "background worker sedang sibuk; tunggu selesai atau klik Cancel".to_string(),
            ));
        }
        let status = self.worker.submit(
            "Export Havvr 2D ZIP",
            JobRequest::ExportHavvr2dZip {
                out_zip,
                title,
                layers,
                geo_ref,
            },
        );
        self.active_job = Some(status);
        self.status_message = "Exporting Havvr 2D ZIP in background...".to_string();
        Ok(())
    }

    /// Dispatch exporting checked 3D TIN surfaces as a standalone Havvr 3D ZIP package.
    pub fn dispatch_export_havvr_3d_zip(&mut self, out_zip: PathBuf) -> Result<(), AppError> {
        let surfaces = self.extract_havvr_3d_surfaces()?;
        if surfaces.is_empty() {
            return Err(AppError::InvalidParameter(
                "centang minimal satu surface TIN 3D sebelum export".to_string(),
            ));
        }
        let geo_ref = if self.export_havvr.export_3d.include_gps {
            let cal = self
                .resolved_gps_for(true, &self.export_havvr.export_3d.selected_gps_preset)
                .ok_or_else(|| {
                    AppError::InvalidParameter(
                        "GPS Calibration aktif tetapi belum ada preset GPS tersimpan; buka Project Settings → GPS Calibration".to_string(),
                    )
                })?;
            Some(cal)
        } else {
            None
        };
        let title = self.export_havvr.export_3d.title.clone();
        if self.worker.is_busy() {
            return Err(AppError::InvalidParameter(
                "background worker sedang sibuk; tunggu selesai atau klik Cancel".to_string(),
            ));
        }
        let status = self.worker.submit(
            "Export Havvr 3D ZIP",
            JobRequest::ExportHavvr3dZip {
                out_zip,
                title,
                surfaces,
                geo_ref,
            },
        );
        self.active_job = Some(status);
        self.status_message = "Exporting Havvr 3D ZIP in background...".to_string();
        Ok(())
    }

    /// Dispatch Exact 3-Surface TIN-to-TIN Plan Review calculation onto the background worker.
    pub fn dispatch_plan_review(&mut self) -> Result<(), AppError> {
        let prev_id = self
            .volume
            .plan_review
            .topo_prev_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Topo Awal".to_string()))?;
        let design_id = self
            .volume
            .plan_review
            .design_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Desain".to_string()))?;
        let actual_id = self
            .volume
            .plan_review
            .topo_actual_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Topo Akhir".to_string()))?;

        let (_, topo_prev, _) = self.hydrated_surface_tin_bvh(&prev_id)?;
        let (_, design, _) = self.hydrated_surface_tin_bvh(&design_id)?;
        let (_, topo_actual, _) = self.hydrated_surface_tin_bvh(&actual_id)?;

        let eval_boundaries =
            self.resolve_volume_boundary_inputs(&self.volume.plan_review_boundaries)?;
        let eval_boundary = eval_boundaries.into_iter().next().map(|b| b.polygon);

        let blocks =
            if let Some(block_layer_id) = self.volume.plan_review.master_block_layer_id.clone() {
                let needs_hydrate = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == block_layer_id)
                    .is_some_and(|b| {
                        b.features.is_empty()
                            && b.raw_data.is_none()
                            && (b.cold_source.is_some() || b.hvxgrp_cold_source.is_some())
                    });
                if needs_hydrate {
                    let _ = self.hydrate_cad_layer(&block_layer_id);
                }
                self.boundaries
                    .iter()
                    .find(|b| b.id == block_layer_id)
                    .map(|b| b.features.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

        let pr = &self.volume.plan_review;
        let period_label = if pr.week_label.trim().is_empty() {
            match pr.mode {
                PlanReviewMode::Cut => "Review Penggalian".to_string(),
                PlanReviewMode::Fill => "Review Penimbunan".to_string(),
            }
        } else {
            pr.week_label.trim().to_string()
        };

        let status = self.worker.submit(
            "Plan Review",
            JobRequest::RunPlanReview {
                mode: pr.mode,
                period_label,
                topo_prev,
                design,
                topo_actual,
                tolerance_m: pr.tolerance_m,
                dz_interval_m: pr.dz_interval_m,
                dz_min_m: pr.dz_min_m,
                dz_max_m: pr.dz_max_m,
                eval_boundary,
                blocks,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting the latest Plan Review result as a 4-file Report ZIP or 5-file Havvr Viewer ZIP.
    pub fn dispatch_export_plan_review_zip(
        &mut self,
        out_zip: PathBuf,
        include_viewer: bool,
    ) -> Result<(), AppError> {
        let report = self
            .volume
            .plan_review
            .last_summary
            .clone()
            .ok_or_else(|| {
                AppError::InvalidParameter(
                    "jalankan Run Plan Review terlebih dahulu sebelum export".to_string(),
                )
            })?;

        let prev_id = self
            .volume
            .plan_review
            .topo_prev_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Topo Awal".to_string()))?;
        let design_id = self
            .volume
            .plan_review
            .design_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Desain".to_string()))?;
        let actual_id = self
            .volume
            .plan_review
            .topo_actual_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Topo Akhir".to_string()))?;

        let (prev_name, topo_prev, _) = self.hydrated_surface_tin_bvh(&prev_id)?;
        let (design_name, design, _) = self.hydrated_surface_tin_bvh(&design_id)?;
        let (actual_name, topo_actual, _) = self.hydrated_surface_tin_bvh(&actual_id)?;

        let eval_boundaries =
            self.resolve_volume_boundary_inputs(&self.volume.plan_review_boundaries)?;
        let eval_boundary = eval_boundaries.into_iter().next().map(|b| b.polygon);

        let master_blocks =
            if let Some(ref block_layer_id) = self.volume.plan_review.master_block_layer_id {
                self.boundaries
                    .iter()
                    .find(|b| b.id == *block_layer_id)
                    .map(|b| b.features.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

        let (design_lines, design_source_dxf) =
            self.extract_design_lines_for_plan_review(&design_id);
        let custom_overlays = self.extract_custom_overlays_for_plan_review();
        let extra_section_surfaces = if include_viewer {
            self.extract_extra_surfaces_for_plan_review([
                prev_id.as_str(),
                design_id.as_str(),
                actual_id.as_str(),
            ])?
        } else {
            Vec::new()
        };
        let geo_ref = if include_viewer && self.volume.plan_review.include_gps {
            let cal = self.resolved_plan_review_gps().ok_or_else(|| {
                AppError::InvalidParameter(
                    "Kalibrasi GPS dicentang tetapi belum ada preset GPS yang dipilih/tersimpan."
                        .to_string(),
                )
            })?;
            Some(cal)
        } else {
            None
        };

        let mut input_filenames = BTreeMap::new();
        input_filenames.insert("topo_prev".to_string(), prev_name);
        input_filenames.insert("design".to_string(), design_name);
        input_filenames.insert("topo_actual".to_string(), actual_name);

        let pr = &self.volume.plan_review;
        let md = &self.project_settings.mining_defaults;
        let label = if include_viewer {
            "Export Havvr Viewer (.zip)"
        } else {
            "Export Laporan Plan Review (.zip)"
        };

        let status = self.worker.submit(
            label,
            JobRequest::ExportPlanReviewZip {
                out_zip,
                report: Box::new(report),
                topo_prev,
                design,
                topo_actual,
                dz_interval_m: pr.dz_interval_m,
                dz_min_m: pr.dz_min_m,
                dz_max_m: pr.dz_max_m,
                show_topo_contours: pr.show_topo_contours,
                contour_minor_interval_m: md.contour_minor_interval_m,
                contour_major_interval_m: md.contour_major_interval_m,
                eval_boundary,
                master_blocks,
                design_lines,
                design_source_dxf,
                custom_overlays,
                extra_section_surfaces,
                input_filenames,
                include_viewer,
                geo_ref,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Toggle 3D Rainbow ΔZ preview on `topo_actual` in Viewport 3D using `FlatBvh` + `OverdigDeviation`.
    pub fn set_plan_review_rainbow_preview(&mut self, enabled: bool) -> Result<(), AppError> {
        self.volume.plan_review.preview_3d_rainbow = enabled;

        if !enabled {
            if let Some((surf_id, prev_choice, prev_tol, prev_max)) =
                self.volume.plan_review.saved_actual_style.take()
            {
                if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == surf_id) {
                    surf.color_choice = prev_choice;
                    surf.overdig_tolerance_m = prev_tol;
                    surf.overdig_max_abs_dev_m = prev_max;
                    surf.overdig_computed_for = None;
                }
                let _ = self.sync_surface_layer(&surf_id);
            }
            return Ok(());
        }

        let prev_id = self
            .volume
            .plan_review
            .topo_prev_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Topo Awal".to_string()))?;
        let design_id = self
            .volume
            .plan_review
            .design_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Desain".to_string()))?;
        let actual_id = self
            .volume
            .plan_review
            .topo_actual_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("pilih surface Topo Akhir".to_string()))?;

        let (_, prev_tin, prev_bvh) = self.hydrated_surface_tin_bvh(&prev_id)?;
        let (_, design_tin, design_bvh) = self.hydrated_surface_tin_bvh(&design_id)?;
        let (_, actual_tin, _) = self.hydrated_surface_tin_bvh(&actual_id)?;

        let mode = self.volume.plan_review.mode;
        let tol = self.volume.plan_review.tolerance_m.max(0.0);
        let max_dev = self
            .volume
            .plan_review
            .dz_max_m
            .abs()
            .max(self.volume.plan_review.dz_min_m.abs())
            .max(tol + 1.0);

        let mut deviations = Vec::with_capacity(actual_tin.vertices.len());
        for &[e, n, z_actual] in &actual_tin.vertices {
            let z_prev = pick_vertical(&prev_tin, &prev_bvh, e, n)?.map(|h| h.point.z);
            let z_design = pick_vertical(&design_tin, &design_bvh, e, n)?.map(|h| h.point.z);
            let dz = match (z_prev, z_design) {
                (Some(zp), Some(zd)) => match mode {
                    PlanReviewMode::Cut => {
                        let z_target = zp.min(zd);
                        z_actual - z_target
                    }
                    PlanReviewMode::Fill => {
                        let z_target = zp.max(zd);
                        let z_act_fill = z_actual.max(zp);
                        z_target - z_act_fill
                    }
                },
                (Some(zp), None) => match mode {
                    PlanReviewMode::Cut => z_actual - zp,
                    PlanReviewMode::Fill => zp - z_actual.max(zp),
                },
                _ => 0.0,
            };
            deviations.push(dz);
        }

        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let chunks = build_spatial_chunks(
            &actual_tin,
            Some(&deviations),
            &ChunkBuildOptions::new(origin),
        )?;

        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == actual_id) {
            if self.volume.plan_review.saved_actual_style.is_none() {
                self.volume.plan_review.saved_actual_style = Some((
                    actual_id.clone(),
                    surf.color_choice,
                    surf.overdig_tolerance_m,
                    surf.overdig_max_abs_dev_m,
                ));
            }
            surf.visible = true;
            surf.display_visible = true;
            surf.color_choice = SurfaceColorChoice::OverdigDeviation;
            surf.overdig_tolerance_m = tol;
            surf.overdig_max_abs_dev_m = max_dev;
            surf.overdig_computed_for = Some(format!("__plan_review__{design_id}"));
            let color_mode = surf.resolved_color_mode();
            self.mesh_manager.upsert_layer(
                surf.id.clone(),
                chunks,
                origin[2],
                surf.show_mesh,
                color_mode,
                surf.shading_mode,
            );
        }

        self.status_message = format!(
            "Preview Rainbow 3D aktif pada Topo Akhir (±{tol:.2} m, rentang ±{max_dev:.1} m)."
        );
        Ok(())
    }

    /// Focus `Camera64` in RTC `f64` on a Plan Review hotspot `(easting_m, northing_m)` at `z_actual`.
    pub fn zoom_to_plan_review_hotspot(
        &mut self,
        easting_m: f64,
        northing_m: f64,
    ) -> Result<(), AppError> {
        if !easting_m.is_finite() || !northing_m.is_finite() {
            return Err(AppError::InvalidParameter(
                "hotspot coordinate must be finite".to_string(),
            ));
        }

        let mut z_actual: Option<f64> = None;
        if let Some(actual_id) = self.volume.plan_review.topo_actual_id.clone() {
            if let Ok((_, tin, bvh)) = self.hydrated_surface_tin_bvh(&actual_id) {
                if let Ok(Some(hit)) = pick_vertical(&tin, &bvh, easting_m, northing_m) {
                    z_actual = Some(hit.point.z);
                } else if !tin.vertices.is_empty() {
                    z_actual = Some(0.5 * (tin.aabb.min.z + tin.aabb.max.z));
                }
            }
        }
        let z = z_actual.unwrap_or_else(|| self.project_origin.map_or(0.0, |o| o[2]));
        self.focus_camera_on_point(Vec3::new(easting_m, northing_m, z), 25.0)
    }

    /// Dispatch a surface file import (DXF / CSV / `.dat`) onto the background worker.
    pub fn dispatch_import_surface(&mut self, path: PathBuf) {
        let label = format!(
            "Import {}",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Surface")
        );
        let status = self
            .worker
            .submit(label, JobRequest::ImportSurface { path });
        self.active_job = Some(status);
    }

    /// Dispatch a CAD file import (DXF / CSV / `.dat`) into Group 1 (`CAD Layers`) onto the background worker.
    pub fn dispatch_import_cad_file(&mut self, path: PathBuf) {
        self.dispatch_import_cad_file_into_group(path, None);
    }

    /// Handle OS drag-and-drop file paths:
    /// - `.hvxgrp` opens the native compressed group container directly.
    /// - `.dgn` opens the MineScape DGN import modal as a new CAD group (same as Import Group).
    /// - `.dxf` opens the CAD group chooser modal so the user picks an existing or new `.hvxgrp` group.
    pub fn handle_dropped_files(&mut self, paths: Vec<PathBuf>) {
        let mut hvxgrp_paths = Vec::new();
        let mut dgn_paths = Vec::new();
        let mut dxf_paths = Vec::new();
        let mut launcher_path: Option<PathBuf> = None;
        for path in paths {
            match path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some(ext) if ext == HAVEX_LAUNCHER_EXT => {
                    if launcher_path.is_none() {
                        launcher_path = Some(path);
                    }
                }
                Some("hvxgrp") => hvxgrp_paths.push(path),
                Some("dgn") => dgn_paths.push(path),
                Some("dxf") => dxf_paths.push(path),
                _ => {}
            }
        }

        if let Some(launcher) = launcher_path {
            let project_dir = resolve_project_dir_from_path(&launcher);
            self.open_project_folder(project_dir);
            return;
        }

        if hvxgrp_paths.is_empty() && dgn_paths.is_empty() && dxf_paths.is_empty() {
            self.last_error =
                Some("Drag-and-drop supports .havex, .hvxgrp, .dgn, and .dxf files.".to_string());
            return;
        }

        for grp_path in hvxgrp_paths {
            if let Err(err) = self.open_hvxgrp_file(grp_path) {
                self.last_error = Some(err.to_string());
            }
        }

        if let Some(dgn_path) = dgn_paths.into_iter().next() {
            if let Err(err) = self.open_dgn_import_dialog_for_group(dgn_path, false, None) {
                self.last_error = Some(err.to_string());
            }
        }

        if !dxf_paths.is_empty() {
            self.open_dxf_import_group_dialog(dxf_paths);
        }
    }

    /// Open a startup path passed via CLI arguments (e.g. double-clicking `<project>.havex`,
    /// passing a project folder, or passing a `.hvxgrp` file).
    pub fn open_startup_path(&mut self, path: PathBuf) {
        if path.is_dir() || path_has_ext(&path, HAVEX_LAUNCHER_EXT) {
            let project_dir = resolve_project_dir_from_path(&path);
            self.open_project_folder(project_dir);
        } else if path_has_ext(&path, "hvxgrp") {
            if let Err(err) = self.open_hvxgrp_file(path) {
                self.last_error = Some(err.to_string());
            }
        } else if path_has_ext(&path, "hvxsfc") {
            if let Err(err) = self.open_hvxsfc_file(path) {
                self.last_error = Some(err.to_string());
            }
        }
    }

    /// Open a native `.hvxsfc` surface group container file into the Layer Tree (TOC-indexed, lazy-loaded).
    pub fn open_hvxsfc_file(&mut self, path: PathBuf) -> Result<usize, AppError> {
        self.open_hvxsfc_file_with_options(path, false, None)
    }

    /// Open a native `.hvxsfc` surface group container file with explicit cold-start and origin options.
    /// When `force_cold` is `true` or the container holds more than `HVXSFC_AUTO_COLD_SURFACE_THRESHOLD`
    /// surfaces, surfaces start Cold (`visible = false`, `tin = None`, `bvh = None`) without decompressing
    /// TIN payloads upfront.
    pub fn open_hvxsfc_file_with_options(
        &mut self,
        path: PathBuf,
        force_cold: bool,
        override_origin: Option<AssetOrigin>,
    ) -> Result<usize, AppError> {
        let index = inspect_hvxsfc_file(&path)?;
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("surface.hvxsfc")
            .to_string();
        let group_name = surface_group_display_name_from_path(&path);
        self.ensure_surface_group(&group_name);

        let sha = compute_file_sha256(&path).ok();
        let now_unix = current_unix_timestamp();
        let start_cold = force_cold || index.surfaces.len() > HVXSFC_AUTO_COLD_SURFACE_THRESHOLD;

        // Check if surfaces from this exact `.hvxsfc` path are already loaded in another CAD tab.
        // If so (and not force_cold), attach them to the active CAD viewport without duplicating RAM
        // or unloading them from the other tab.
        let key = normalize_path_key(&path);
        let existing_ids: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| {
                s.hvxsfc_cold_source
                    .as_ref()
                    .is_some_and(|c| normalize_path_key(&c.path) == key)
                    || s.source_path
                        .as_deref()
                        .is_some_and(|p| normalize_path_key(p) == key)
            })
            .map(|s| s.id.clone())
            .collect();
        if !force_cold
            && !existing_ids.is_empty()
            && existing_ids
                .iter()
                .all(|sid| !self.is_surface_in_active_viewport(sid))
        {
            for sid in &existing_ids {
                let make_vis = !start_cold;
                self.register_surface_in_active_viewport(sid, make_vis);
                if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == *sid) {
                    surf.visible = make_vis;
                }
                if make_vis {
                    let _ = self.sync_surface_layer(sid);
                }
            }
            self.sync_all_gpu_layer_visibility();
            self.status_message = format!(
                "Loaded {} surface(s) from '{group_name}' into active CAD viewport.",
                existing_ids.len()
            );
            return Ok(existing_ids.len());
        }
        // Remove stale surfaces already loaded in this viewport (skip those still claimed by other tabs).
        for sid in existing_ids {
            let _ = self.unload_surface_from_active_viewport(&sid);
        }

        let source_origin = override_origin
            .clone()
            .or_else(|| self.classify_source_origin(&path));
        let source_status = if path.exists() {
            ExternalLinkStatus::Available
        } else {
            ExternalLinkStatus::Missing
        };
        self.track_loaded_file_fingerprint(&path);
        if let Some(ref origin) = source_origin {
            self.register_external_link_if_needed(origin, &file_name, sha.clone());
        }

        let mut loaded_count = 0usize;
        let mut first_id: Option<String> = None;

        for entry in &index.surfaces {
            let cold = HvxSfcColdSource {
                path: path.clone(),
                index: index.clone(),
                entry: entry.clone(),
            };
            let recipe = Some(LayerAuditRecipe {
                source_path: Some(path.display().to_string()),
                source_sha256: sha.clone(),
                imported_at_unix: entry.imported_at_unix.or(Some(now_unix)),
                ..LayerAuditRecipe::default()
            });
            let id = self.alloc_layer_id("surf");
            self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
            let tick = self.surface_cache_tick;

            self.surfaces.push(SurfaceLayerState {
                id: id.clone(),
                name: entry.name.clone(),
                source_path: Some(path.clone()),
                source_layer_name: None,
                group_name: Some(group_name.clone()),
                tin: None,
                bvh: None,
                hvxsfc_cold_source: Some(cold),
                estimated_ram_bytes: 0,
                last_access_tick: tick,
                cached_aabb: entry.aabb,
                cached_vertex_count: entry.vertex_count,
                cached_triangle_count: entry.triangle_count,
                cached_breakline_count: entry.breakline_count,
                active_area_2d_m2: entry.area_2d_m2,
                visible: !start_cold,
                display_visible: true,
                show_mesh: true,
                show_wireframe: false,
                show_breaklines: false,
                show_contours: false,
                show_annotations: false,
                solid_color: entry.solid_color,
                wireframe_color: [0.12, 0.14, 0.18, 0.85],
                breakline_color: [0.98, 0.32, 0.20, 1.0],
                contour_major_color: [0.98, 0.82, 0.24, 1.0],
                contour_minor_color: [0.85, 0.88, 0.92, 0.65],
                color_choice: SurfaceColorChoice::Solid,
                shading_mode: ShadingMode::Flat,
                contour_interval: 5.0,
                contour_major_interval: 25.0,
                contours_built_for: None,
                wireframe_built: false,
                breaklines_built: false,
                overdig_tolerance_m: 0.15,
                overdig_max_abs_dev_m: 2.0,
                overdig_design_layer_id: None,
                overdig_computed_for: None,
                diagnostics_warnings: 0,
                diagnostics_hard_warnings: 0,
                audit_recipe: recipe,
                source_origin: source_origin.clone(),
                source_status,
            });

            if !start_cold {
                self.hydrate_surface_layer(&id)?;
            }
            if first_id.is_none() {
                first_id = Some(id);
            }
            loaded_count += 1;
        }

        self.sync_display_order();
        if !force_cold {
            if let Some(fid) = first_id {
                self.selected_tree_item = Some(SelectedTreeItem::Surface(fid));
            }
            self.status_message = if start_cold {
                format!(
                    "Opened .hvxsfc '{group_name}' ({loaded_count} surface(s), Cold lazy on-demand)."
                )
            } else {
                format!("Opened .hvxsfc '{group_name}' ({loaded_count} surface(s)).")
            };
            self.last_error = None;
        }
        Ok(loaded_count)
    }

    /// Returns `true` if `item` is currently selected in the Layer Tree.
    pub fn is_tree_item_selected(&self, item: &SelectedTreeItem) -> bool {
        self.selected_tree_items.contains(item) || self.selected_tree_item.as_ref() == Some(item)
    }

    /// Return the current homogeneous Layer Tree selection (always preserving order, deduplicated).
    pub fn active_tree_selection(&self) -> Vec<SelectedTreeItem> {
        if !self.selected_tree_items.is_empty() {
            return self.selected_tree_items.clone();
        }
        self.selected_tree_item
            .as_ref()
            .map(|item| vec![item.clone()])
            .unwrap_or_default()
    }

    /// Replace the Layer Tree selection with a single item and set it as the range anchor.
    pub fn select_single_tree_item(&mut self, item: SelectedTreeItem) {
        self.selected_tree_item = Some(item.clone());
        self.selected_tree_items = vec![item.clone()];
        self.selection_anchor = Some(item);
    }

    /// Replace the Layer Tree selection with a homogeneous batch of items.
    /// Rejects mixed kinds by keeping only items matching the first entry's kind.
    pub fn select_tree_items_batch(&mut self, items: Vec<SelectedTreeItem>) {
        let Some(first_kind) = items.first().map(SelectedTreeItem::kind) else {
            self.clear_tree_selection();
            return;
        };
        let mut deduped = Vec::with_capacity(items.len());
        for item in items {
            if item.kind() == first_kind && !deduped.contains(&item) {
                deduped.push(item);
            }
        }
        self.selected_tree_item = deduped.last().cloned();
        self.selection_anchor = deduped.first().cloned();
        self.selected_tree_items = deduped;
    }

    /// Clear all Layer Tree selection state.
    pub fn clear_tree_selection(&mut self) {
        self.selected_tree_item = None;
        self.selected_tree_items.clear();
        self.selection_anchor = None;
    }

    fn remove_tree_item_from_selection(&mut self, removed: &SelectedTreeItem) {
        self.selected_tree_items.retain(|it| it != removed);
        if self.selection_anchor.as_ref() == Some(removed) {
            self.selection_anchor = self.selected_tree_items.first().cloned();
        }
        if self.selected_tree_item.as_ref() == Some(removed) {
            self.selected_tree_item = self.selected_tree_items.last().cloned();
        }
    }

    fn rename_tree_item_in_selection(&mut self, old: &SelectedTreeItem, new: SelectedTreeItem) {
        for slot in &mut self.selected_tree_items {
            if slot == old {
                *slot = new.clone();
            }
        }
        if self.selection_anchor.as_ref() == Some(old) {
            self.selection_anchor = Some(new.clone());
        }
        if self.selected_tree_item.as_ref() == Some(old) {
            self.selected_tree_item = Some(new);
        }
    }

    /// Return all Layer Tree items of a given [`SelectedTreeItemKind`] in canonical display order.
    pub fn ordered_tree_items_for_kind(&self, kind: SelectedTreeItemKind) -> Vec<SelectedTreeItem> {
        match kind {
            SelectedTreeItemKind::CadGroup => self
                .ordered_cad_groups()
                .into_iter()
                .map(|(g, _)| SelectedTreeItem::CadFile(g))
                .collect(),
            SelectedTreeItemKind::CadLayer => self
                .ordered_cad_groups()
                .into_iter()
                .flat_map(|(_, members)| {
                    members
                        .into_iter()
                        .filter_map(|i| self.boundaries.get(i))
                        .map(|b| SelectedTreeItem::CadLayer(b.id.clone()))
                })
                .collect(),
            SelectedTreeItemKind::SurfaceGroup => self
                .ordered_surface_groups()
                .into_iter()
                .map(|(g, _)| SelectedTreeItem::SurfaceGroup(g))
                .collect(),
            SelectedTreeItemKind::Surface => self
                .ordered_surface_groups()
                .into_iter()
                .flat_map(|(_, members)| {
                    members
                        .into_iter()
                        .filter_map(|i| self.surfaces.get(i))
                        .map(|s| SelectedTreeItem::Surface(s.id.clone()))
                })
                .collect(),
        }
    }

    /// Handle a Layer Tree item click with optional `Ctrl` (toggle) and `Shift` (range) modifiers.
    ///
    /// Strictly enforces homogeneous multi-select:
    /// - Only same-kind Groups together OR same-kind Layers together
    /// - Never crosses Group <-> Layer
    /// - Never crosses CAD <-> Surface domain
    ///
    /// Clicking an incompatible kind with `Ctrl` or `Shift` resets selection to the newly clicked item.
    pub fn select_tree_item_click(
        &mut self,
        item: SelectedTreeItem,
        ctrl: bool,
        shift: bool,
        ordered_same_kind: &[SelectedTreeItem],
    ) {
        // Synchronize legacy single-item field if tests or callers set it directly.
        if self.selected_tree_items.is_empty() {
            if let Some(ref single) = self.selected_tree_item {
                self.selected_tree_items.push(single.clone());
                if self.selection_anchor.is_none() {
                    self.selection_anchor = Some(single.clone());
                }
            }
        }

        if !ctrl && !shift {
            self.select_single_tree_item(item);
            return;
        }

        let current_kind = self.selected_tree_items.first().map(SelectedTreeItem::kind);
        let new_kind = item.kind();

        if shift {
            let anchor = self
                .selection_anchor
                .as_ref()
                .or(self.selected_tree_item.as_ref())
                .cloned();
            if let Some(ref anchor_item) = anchor {
                if anchor_item.kind() == new_kind {
                    let a_pos = ordered_same_kind.iter().position(|x| x == anchor_item);
                    let b_pos = ordered_same_kind.iter().position(|x| x == &item);
                    if let (Some(ai), Some(bi)) = (a_pos, b_pos) {
                        let (lo, hi) = if ai <= bi { (ai, bi) } else { (bi, ai) };
                        let range_items = &ordered_same_kind[lo..=hi];
                        if ctrl && current_kind == Some(new_kind) {
                            for candidate in range_items {
                                if !self.selected_tree_items.contains(candidate) {
                                    self.selected_tree_items.push(candidate.clone());
                                }
                            }
                        } else {
                            self.selected_tree_items = range_items.to_vec();
                        }
                        self.selected_tree_item = Some(item);
                        return;
                    }
                }
            }
            // Incompatible kind or missing anchor: reset cleanly to the clicked item.
            self.select_single_tree_item(item);
            return;
        }

        // Ctrl+Click (toggle within same kind; incompatible kind switches selection cleanly).
        if current_kind != Some(new_kind) {
            self.select_single_tree_item(item);
            self.status_message = format!(
                "Selection switched to {} (multi-select requires same kind).",
                new_kind.plural_label()
            );
            return;
        }

        if let Some(pos) = self.selected_tree_items.iter().position(|x| x == &item) {
            self.selected_tree_items.remove(pos);
            self.selected_tree_item = self.selected_tree_items.last().cloned();
            if self.selected_tree_items.is_empty() {
                self.selection_anchor = None;
            } else if self.selection_anchor.as_ref() == Some(&item) {
                self.selection_anchor = self.selected_tree_items.last().cloned();
            }
        } else {
            self.selected_tree_items.push(item.clone());
            self.selected_tree_item = Some(item.clone());
            self.selection_anchor = Some(item);
        }
    }

    /// Convenience wrapper around [`Self::select_tree_item_click`] using canonical tree display order.
    pub fn select_tree_item_with_modifiers(
        &mut self,
        item: SelectedTreeItem,
        ctrl: bool,
        shift: bool,
    ) {
        let ordered = self.ordered_tree_items_for_kind(item.kind());
        self.select_tree_item_click(item, ctrl, shift, &ordered);
    }

    /// Returns `true` if a CAD group contains any `[External]` Read-Only (locked) layer.
    pub fn is_cad_group_read_only_external(&self, group_name: &str) -> bool {
        self.boundaries.iter().any(|b| {
            b.resolved_file_group().eq_ignore_ascii_case(group_name)
                && b.is_external()
                && !b.is_writable()
        })
    }

    /// Returns `true` if a Surface group contains any `[External]` Read-Only (locked) surface.
    pub fn is_surface_group_read_only_external(&self, group_name: &str) -> bool {
        self.surfaces.iter().any(|s| {
            s.resolved_group_name().eq_ignore_ascii_case(group_name)
                && s.is_external()
                && !s.is_writable()
        })
    }

    /// Returns `true` if `item` is (or contains) an `[External]` Read-Only (locked) asset.
    pub fn is_tree_item_read_only_external(&self, item: &SelectedTreeItem) -> bool {
        match item {
            SelectedTreeItem::CadFile(g) => self.is_cad_group_read_only_external(g),
            SelectedTreeItem::CadLayer(id) => self
                .boundaries
                .iter()
                .find(|b| b.id == *id)
                .is_some_and(|b| b.is_external() && !b.is_writable()),
            SelectedTreeItem::SurfaceGroup(g) => self.is_surface_group_read_only_external(g),
            SelectedTreeItem::Surface(id) => self
                .surfaces
                .iter()
                .find(|s| s.id == *id)
                .is_some_and(|s| s.is_external() && !s.is_writable()),
        }
    }

    /// Returns `true` if `item` is (or contains) a missing external asset on disk.
    pub fn is_tree_item_missing(&self, item: &SelectedTreeItem) -> bool {
        match item {
            SelectedTreeItem::CadFile(g) => self
                .boundaries
                .iter()
                .any(|b| b.resolved_file_group().eq_ignore_ascii_case(g) && b.is_missing()),
            SelectedTreeItem::CadLayer(id) => self
                .boundaries
                .iter()
                .find(|b| b.id == *id)
                .is_some_and(BoundaryLayerState::is_missing),
            SelectedTreeItem::SurfaceGroup(g) => self
                .surfaces
                .iter()
                .any(|s| s.resolved_group_name().eq_ignore_ascii_case(g) && s.is_missing()),
            SelectedTreeItem::Surface(id) => self
                .surfaces
                .iter()
                .find(|s| s.id == *id)
                .is_some_and(SurfaceLayerState::is_missing),
        }
    }

    /// Returns `true` if `item` maps to an internal `.hvxgrp`/`.hvxsfc` container eligible for disk deletion.
    pub fn is_tree_item_disk_deletable(&self, item: &SelectedTreeItem) -> bool {
        match item {
            SelectedTreeItem::CadFile(g) => self.resolve_deletable_cad_group_hvxgrp(g).is_some(),
            SelectedTreeItem::CadLayer(id) => self.resolve_deletable_cad_layer_hvxgrp(id).is_some(),
            SelectedTreeItem::SurfaceGroup(g) => {
                self.resolve_deletable_surface_group_hvxsfc(g).is_some()
            }
            SelectedTreeItem::Surface(id) => self.resolve_deletable_surface_hvxsfc(id).is_some(),
        }
    }

    /// Auto-index internal `surface/` `.hvxsfc` files and external `.hvxsfc` links into the
    /// Layer Tree as Cold/hidden surfaces on project open.
    fn auto_load_project_surfaces(&mut self, project_dir: &Path) -> usize {
        let mut loaded_groups = 0usize;
        let surface_dir = project_dir.join(PROJECT_SURFACE_DIR);
        if surface_dir.is_dir() {
            let mut sfc_files = Vec::new();
            collect_surface_files_recursive(&surface_dir, &mut sfc_files);
            for path in sfc_files {
                let key = normalize_path_key(&path);
                let already_loaded = self.surfaces.iter().any(|s| {
                    s.hvxsfc_cold_source
                        .as_ref()
                        .is_some_and(|c| normalize_path_key(&c.path) == key)
                        || s.source_path
                            .as_deref()
                            .is_some_and(|p| normalize_path_key(p) == key)
                });
                if already_loaded {
                    continue;
                }
                if self.open_hvxsfc_file_with_options(path, true, None).is_ok() {
                    loaded_groups += 1;
                }
            }
        }

        let ext_links = self.external_links.clone();
        for link in ext_links {
            let AssetOrigin::External { .. } = &link.origin else {
                continue;
            };
            let Ok((resolved, status)) = resolve_asset_path(project_dir, &link.origin) else {
                continue;
            };
            if status != ExternalLinkStatus::Available || !path_has_ext(&resolved, "hvxsfc") {
                continue;
            }
            let key = normalize_path_key(&resolved);
            let already_loaded = self.surfaces.iter().any(|s| {
                s.hvxsfc_cold_source
                    .as_ref()
                    .is_some_and(|c| normalize_path_key(&c.path) == key)
            });
            if already_loaded {
                continue;
            }
            if self
                .open_hvxsfc_file_with_options(resolved, true, Some(link.origin.clone()))
                .is_ok()
            {
                loaded_groups += 1;
            }
        }
        loaded_groups
    }

    /// Open a native `.hvxgrp` group container file into the Layer Tree (TOC-indexed, lazy-loaded).
    pub fn open_hvxgrp_file(&mut self, path: PathBuf) -> Result<usize, AppError> {
        self.open_hvxgrp_file_with_options(path, false, None)
    }

    /// Open a native `.hvxgrp` group container file with explicit cold-start and origin options.
    /// When `force_cold` is `true` (used during project auto-load / relink), all layers start
    /// hidden & cold without decompressing geometry upfront.
    pub fn open_hvxgrp_file_with_options(
        &mut self,
        path: PathBuf,
        force_cold: bool,
        override_origin: Option<AssetOrigin>,
    ) -> Result<usize, AppError> {
        let index = inspect_hvxgrp_file(&path)?;
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("group.hvxgrp")
            .to_string();
        let group_name = group_display_name_from_path(&path);
        self.ensure_cad_group(&group_name);

        let sha = compute_file_sha256(&path).ok();
        let now_unix = current_unix_timestamp();
        let start_cold = force_cold || index.layers.len() > DGN_AUTO_COLD_LAYER_THRESHOLD;
        let elev_z = self
            .surfaces
            .first()
            .and_then(|s| s.bounds_aabb())
            .map_or(0.0, |aabb| aabb.max.z + 0.25);

        // If layers from this exact `.hvxgrp` path are already loaded in another CAD tab,
        // attach them to the active CAD viewport without duplicating RAM or wiping the other tab.
        let existing_ids: Vec<String> = self
            .boundaries
            .iter()
            .filter(|b| b.source_path.as_deref() == Some(path.as_path()))
            .map(|b| b.id.clone())
            .collect();
        if !force_cold
            && !existing_ids.is_empty()
            && existing_ids
                .iter()
                .all(|bid| !self.is_boundary_in_active_viewport(bid))
        {
            for bid in &existing_ids {
                let make_vis = !start_cold;
                self.register_boundary_in_active_viewport(bid, make_vis);
                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == *bid) {
                    bnd.visible = make_vis;
                }
                if make_vis {
                    let _ = self.sync_boundary_layer(bid);
                }
            }
            self.sync_all_gpu_layer_visibility();
            self.status_message = format!(
                "Loaded {} CAD layer(s) from '{group_name}' into active CAD viewport.",
                existing_ids.len()
            );
            return Ok(existing_ids.len());
        }

        // Remove stale boundary entries in the active viewport only (preserving other CAD tabs).
        for bid in existing_ids {
            let _ = self.unload_boundary_from_active_viewport(&bid);
        }

        let mut loaded_count = 0usize;
        let mut first_id: Option<String> = None;

        for entry in &index.layers {
            let cold = HvxGrpColdSource {
                path: path.clone(),
                index: index.clone(),
                entry: entry.clone(),
            };
            let recipe = Some(LayerAuditRecipe {
                source_path: Some(path.display().to_string()),
                source_sha256: sha.clone(),
                imported_at_unix: entry.imported_at_unix.or(Some(now_unix)),
                ..LayerAuditRecipe::default()
            });

            if start_cold {
                let id = self.alloc_layer_id("cad");
                let color = self.next_palette_color();
                self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
                let tick = self.cad_cache_tick;
                let source_origin = override_origin
                    .clone()
                    .or_else(|| self.classify_source_origin(&path));
                let source_status = if path.exists() {
                    ExternalLinkStatus::Available
                } else {
                    ExternalLinkStatus::Missing
                };
                self.track_loaded_file_fingerprint(&path);
                if let Some(ref origin) = source_origin {
                    self.register_external_link_if_needed(origin, &file_name, sha.clone());
                }
                self.boundaries.push(BoundaryLayerState {
                    id: id.clone(),
                    name: entry.name.clone(),
                    source_path: Some(path.clone()),
                    file_group_name: Some(group_name.clone()),
                    features: Vec::new(),
                    raw_data: None,
                    cold_source: None,
                    hvxgrp_cold_source: Some(cold),
                    estimated_ram_bytes: 0,
                    last_access_tick: tick,
                    bounds_aabb: entry.aabb,
                    built_surface_id: None,
                    visible: false,
                    display_visible: true,
                    color,
                    line_width_px: DEFAULT_LINE_WIDTH_PX,
                    linetype: LineTypePattern::Solid,
                    use_entity_styles: true,
                    elevation_z: elev_z,
                    show_texts: false,
                    show_annotations: false,
                    texts: Vec::new(),
                    audit_recipe: recipe,
                    source_origin,
                    source_status,
                });
                if first_id.is_none() {
                    first_id = Some(id);
                }
                loaded_count += 1;
            } else {
                let raw = read_hvxgrp_layer_by_name(&path, &index, &entry.name)?;
                let features = extract_boundary_features_with_mode(
                    &raw,
                    None,
                    0.001,
                    BoundaryHoleMode::Independent,
                )
                .unwrap_or_default();
                let id = self.add_cad_layer(
                    group_name.clone(),
                    entry.name.clone(),
                    raw,
                    features,
                    Some(path.clone()),
                    recipe,
                )?;
                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == id) {
                    bnd.hvxgrp_cold_source = Some(cold);
                    if let Some(ref origin) = override_origin {
                        bnd.source_origin = Some(origin.clone());
                    }
                }
                if first_id.is_none() {
                    first_id = Some(id);
                }
                loaded_count += 1;
            }
        }

        if !force_cold {
            if let Some(fid) = first_id {
                self.selected_tree_item = Some(SelectedTreeItem::CadLayer(fid));
            }
            self.status_message = if start_cold {
                format!("Opened .hvxgrp '{group_name}' ({loaded_count} layer(s), lazy on-demand).")
            } else {
                format!("Opened .hvxgrp '{group_name}' ({loaded_count} layer(s)).")
            };
            self.last_error = None;
        }
        Ok(loaded_count)
    }

    /// Open a `.dgn` file as cold/hidden layers into the Layer Tree (TOC-indexed only).
    fn open_dgn_file_cold(
        &mut self,
        path: PathBuf,
        override_origin: Option<AssetOrigin>,
    ) -> Result<usize, AppError> {
        let index = index_dgn_file(&path)?;
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("design.dgn")
            .to_string();
        let group_name = file_name.clone();
        self.ensure_cad_group(&group_name);

        let sha = compute_file_sha256(&path).ok();
        let now_unix = current_unix_timestamp();
        let elev_z = self
            .surfaces
            .first()
            .and_then(|s| s.bounds_aabb())
            .map_or(0.0, |aabb| aabb.max.z + 0.25);

        self.boundaries
            .retain(|b| b.source_path.as_deref() != Some(path.as_path()));

        let source_origin = override_origin.or_else(|| self.classify_source_origin(&path));
        let source_status = if path.exists() {
            ExternalLinkStatus::Available
        } else {
            ExternalLinkStatus::Missing
        };
        self.track_loaded_file_fingerprint(&path);
        if let Some(ref origin) = source_origin {
            self.register_external_link_if_needed(origin, &file_name, sha.clone());
        }

        let mut loaded_count = 0usize;
        for layer_idx in &index.layers {
            let id = self.alloc_layer_id("cad");
            let color = self.next_palette_color();
            self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
            let tick = self.cad_cache_tick;
            let cold = DgnColdSource {
                path: path.clone(),
                origin: index.origin,
                layer_name: layer_idx.summary.name.clone(),
                records: layer_idx.records.clone(),
                summary: layer_idx.summary.clone(),
                total_record_bytes: layer_idx.total_record_bytes,
            };
            let recipe = Some(LayerAuditRecipe {
                source_path: Some(path.display().to_string()),
                source_sha256: sha.clone(),
                imported_at_unix: Some(now_unix),
                ..LayerAuditRecipe::default()
            });
            self.boundaries.push(BoundaryLayerState {
                id,
                name: layer_idx.summary.name.clone(),
                source_path: Some(path.clone()),
                file_group_name: Some(group_name.clone()),
                features: Vec::new(),
                raw_data: None,
                cold_source: Some(cold),
                hvxgrp_cold_source: None,
                estimated_ram_bytes: 0,
                last_access_tick: tick,
                bounds_aabb: None,
                built_surface_id: None,
                visible: false,
                display_visible: true,
                color,
                line_width_px: DEFAULT_LINE_WIDTH_PX,
                linetype: LineTypePattern::Solid,
                use_entity_styles: true,
                elevation_z: elev_z,
                show_texts: false,
                show_annotations: false,
                texts: Vec::new(),
                audit_recipe: recipe,
                source_origin: source_origin.clone(),
                source_status,
            });
            loaded_count += 1;
        }
        Ok(loaded_count)
    }

    /// Add a missing external group placeholder into the Layer Tree so the user sees
    /// `[External · Missing]` and can right-click `Relink File...`.
    fn add_missing_external_group_placeholder(&mut self, link: &ExternalLinkMeta) {
        let group_name = group_display_name_from_path(Path::new(&link.display_name));
        self.ensure_cad_group(&group_name);
        let source_path = match &link.origin {
            AssetOrigin::External { abs_path, .. } => Some(PathBuf::from(abs_path)),
            AssetOrigin::Internal { rel_path } => Some(PathBuf::from(rel_path)),
        };
        let id = self.alloc_layer_id("cad");
        let color = self.next_palette_color();
        self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
        let tick = self.cad_cache_tick;
        self.boundaries.push(BoundaryLayerState {
            id,
            name: MISSING_EXTERNAL_GROUP_PLACEHOLDER.to_string(),
            source_path,
            file_group_name: Some(group_name),
            features: Vec::new(),
            raw_data: None,
            cold_source: None,
            hvxgrp_cold_source: None,
            estimated_ram_bytes: 0,
            last_access_tick: tick,
            bounds_aabb: None,
            built_surface_id: None,
            visible: false,
            display_visible: true,
            color,
            line_width_px: DEFAULT_LINE_WIDTH_PX,
            linetype: LineTypePattern::Solid,
            use_entity_styles: true,
            elevation_z: 0.0,
            show_texts: false,
            show_annotations: false,
            texts: Vec::new(),
            audit_recipe: None,
            source_origin: Some(link.origin.clone()),
            source_status: ExternalLinkStatus::Missing,
        });
    }

    /// Re-scan `<project_dir>/group/` and external group links to pick up newly pasted
    /// `.hvxgrp` / `.dgn` files into the Layer Tree without disturbing existing visible layers.
    pub fn refresh_project_groups(&mut self) -> usize {
        let Some(project_dir) = self.project_dir.clone() else {
            self.status_message =
                "Open a project folder before refreshing project groups.".to_string();
            return 0;
        };
        let added_cad = self.auto_load_project_groups(&project_dir);
        let added_sfc = self.auto_load_project_surfaces(&project_dir);
        let added = added_cad + added_sfc;
        self.sync_display_order();
        self.dispatch_refresh_workspace();
        self.status_message = if added > 0 {
            format!("Refreshed project groups: loaded {added} new group(s) from project.")
        } else {
            "Refreshed project groups: already up to date.".to_string()
        };
        self.last_error = None;
        added
    }

    fn find_conflicting_cad_group(&self, file_name: &str, file_stem: &str) -> Option<String> {
        self.cad_groups
            .iter()
            .find(|g| g.eq_ignore_ascii_case(file_name) || g.eq_ignore_ascii_case(file_stem))
            .cloned()
    }

    fn suggest_unique_cad_group_name(&self, base_stem: &str) -> String {
        let stem = if base_stem.trim().is_empty() {
            "group"
        } else {
            base_stem.trim()
        };
        for suffix in 2..1000usize {
            let candidate = format!("{stem}_{suffix}");
            if !self
                .cad_groups
                .iter()
                .any(|g| g.eq_ignore_ascii_case(&candidate))
            {
                return candidate;
            }
        }
        format!("{stem}_copy")
    }

    /// Auto-index internal `group/` files (`.hvxgrp`, `.dgn`) and persisted external group links
    /// into the Layer Tree as cold/hidden layers on project open.
    fn auto_load_project_groups(&mut self, project_dir: &Path) -> usize {
        let mut loaded_groups = 0usize;

        // 1. Scan `<project_dir>/group/` recursively for `.hvxgrp` and `.dgn` files.
        let group_dir = project_dir.join(PROJECT_GROUP_DIR);
        if group_dir.is_dir() {
            let mut group_files = Vec::new();
            collect_group_files_recursive(&group_dir, &mut group_files);
            for path in group_files {
                let key = normalize_path_key(&path);
                let already_loaded = self.boundaries.iter().any(|b| {
                    b.source_path
                        .as_deref()
                        .is_some_and(|p| normalize_path_key(p) == key)
                });
                if already_loaded {
                    continue;
                }
                let res = if path_has_ext(&path, "hvxgrp") {
                    self.open_hvxgrp_file_with_options(path, true, None)
                } else if path_has_ext(&path, "dgn") {
                    self.open_dgn_file_cold(path, None)
                } else {
                    continue;
                };
                if res.is_ok() {
                    loaded_groups += 1;
                }
            }
        }

        // 2. Restore persisted external group links (`.hvxgrp` / `.dgn`), or show
        //    `[External · Missing]` placeholder if the file is unavailable on disk.
        let links = self.external_links.clone();
        for link in links {
            let AssetOrigin::External { ref abs_path, .. } = link.origin else {
                continue;
            };
            let is_group_file = path_has_ext(Path::new(abs_path), "hvxgrp")
                || path_has_ext(Path::new(abs_path), "dgn")
                || path_has_ext(Path::new(&link.display_name), "hvxgrp")
                || path_has_ext(Path::new(&link.display_name), "dgn");
            if !is_group_file {
                continue;
            }
            let abs_key = normalize_path_key(Path::new(abs_path));
            let already_loaded = self.boundaries.iter().any(|b| {
                b.source_path
                    .as_deref()
                    .is_some_and(|p| normalize_path_key(p) == abs_key)
            });
            if already_loaded {
                continue;
            }
            match resolve_asset_path(project_dir, &link.origin) {
                Ok((resolved, ExternalLinkStatus::Available)) => {
                    let res = if path_has_ext(&resolved, "hvxgrp") {
                        self.open_hvxgrp_file_with_options(
                            resolved,
                            true,
                            Some(link.origin.clone()),
                        )
                    } else if path_has_ext(&resolved, "dgn") {
                        self.open_dgn_file_cold(resolved, Some(link.origin.clone()))
                    } else {
                        continue;
                    };
                    if res.is_ok() {
                        loaded_groups += 1;
                    } else {
                        self.external_link_statuses
                            .insert(link.id.clone(), ExternalLinkStatus::Missing);
                        self.add_missing_external_group_placeholder(&link);
                    }
                }
                _ => {
                    self.external_link_statuses
                        .insert(link.id.clone(), ExternalLinkStatus::Missing);
                    self.add_missing_external_group_placeholder(&link);
                }
            }
        }

        loaded_groups
    }

    /// Resolve the backing `.hvxgrp` file path for a CAD group name.
    pub fn resolve_hvxgrp_path_for_group(
        &self,
        group_name: &str,
        fallback_dir: Option<&Path>,
    ) -> PathBuf {
        // Reuse existing `.hvxgrp` backing path if this group already has one.
        if let Some(existing) = self.boundaries.iter().find_map(|b| {
            if b.file_group_name.as_deref() == Some(group_name) {
                b.source_path.as_ref().filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("hvxgrp"))
                })
            } else {
                None
            }
        }) {
            return existing.clone();
        }

        let sanitized: String = group_name
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let stem_clean = sanitized.trim();
        let file_name = if stem_clean.is_empty() {
            "group.hvxgrp".to_string()
        } else if stem_clean.to_ascii_lowercase().ends_with(".hvxgrp") {
            stem_clean.to_string()
        } else {
            format!("{stem_clean}.hvxgrp")
        };

        if let Some(root) = self.project_dir.as_deref() {
            root.join(PROJECT_GROUP_DIR).join(file_name)
        } else if let Some(dir) = fallback_dir {
            dir.join(file_name)
        } else {
            PathBuf::from(file_name)
        }
    }

    /// Open the modal dialog allowing the user to pick or create a CAD `.hvxgrp` group for `.dxf` file(s).
    pub fn open_dxf_import_group_dialog(&mut self, paths: Vec<PathBuf>) {
        self.open_dxf_import_group_dialog_for_group(paths, None);
    }

    /// Open the DXF-into-Group import modal with optional pre-selected target group.
    ///
    /// Inspects internal DXF layers so the user can either merge into 1 layer (default top option)
    /// or check specific internal layers to import separately, and pick a conflict policy.
    pub fn open_dxf_import_group_dialog_for_group(
        &mut self,
        paths: Vec<PathBuf>,
        target_group: Option<String>,
    ) {
        if paths.is_empty() {
            return;
        }
        let existing_groups: Vec<String> = self
            .ordered_cad_groups()
            .into_iter()
            .map(|(g, _)| g)
            .collect();
        let first_stem = paths[0]
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "dxf_layer".to_string());
        let default_new_group = format!("{first_stem}.hvxgrp");

        let (create_new_group, selected_group) = if let Some(tgt) = target_group {
            if existing_groups.iter().any(|g| g == &tgt) {
                (false, tgt)
            } else {
                (true, String::new())
            }
        } else {
            let create_new = existing_groups.is_empty();
            let sel = existing_groups.into_iter().next().unwrap_or_default();
            (create_new, sel)
        };

        // Inspect single DXF immediately so the modal shows per-layer entity counts like `.dgn`.
        let (dxf_layers, selected_dxf_layers, parsed_raw, inspect_err) = if paths.len() == 1 {
            match inspect_dxf_layers(&paths[0], &DxfReadOptions::default()) {
                Ok((raw, summaries, _report)) => {
                    let sel = vec![true; summaries.len()];
                    (summaries, sel, Some(raw), None)
                }
                Err(err) => (Vec::new(), Vec::new(), None, Some(err.to_string())),
            }
        } else {
            (Vec::new(), Vec::new(), None, None)
        };

        self.dxf_import_group_dialog = Some(DxfImportGroupDialogState {
            paths,
            selected_group,
            create_new_group,
            new_group_name: default_new_group,
            merge_into_single_layer: true,
            single_layer_name: first_stem,
            dxf_layers,
            selected_dxf_layers,
            parsed_raw,
            conflict_policy: LayerConflictPolicy::AutoRename,
            error: inspect_err,
        });
        self.last_error = None;
    }

    /// Confirm the DXF-into-Group modal: partition selected DXF layer(s), immediately write
    /// compressed `.hvxgrp` to disk (in `group/` when in a project), and load into Layer Tree.
    pub fn confirm_dxf_import_into_hvxgrp(&mut self) -> Result<(PathBuf, Vec<String>), AppError> {
        let Some(dialog) = self.dxf_import_group_dialog.clone() else {
            return Err(AppError::InvalidParameter(
                "no active DXF import dialog".to_string(),
            ));
        };
        let target_group = if dialog.create_new_group {
            dialog.new_group_name.trim().to_string()
        } else {
            dialog.selected_group.trim().to_string()
        };
        if target_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "group name cannot be empty".to_string(),
            ));
        }
        if dialog.paths.is_empty() {
            return Err(AppError::InvalidParameter(
                "no .dxf files to import".to_string(),
            ));
        }

        let fallback_dir = dialog.paths[0].parent();
        let hvxgrp_path = self.resolve_hvxgrp_path_for_group(&target_group, fallback_dir);
        let group_display_name = hvxgrp_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&target_group)
            .to_string();

        let mut layer_inputs: Vec<HvxGrpLayerInput> = Vec::new();

        if dialog.paths.len() == 1 {
            let path = &dialog.paths[0];
            let raw = match dialog.parsed_raw {
                Some(r) => r,
                None => {
                    let (r, _, _) = inspect_dxf_layers(path, &DxfReadOptions::default())?;
                    r
                }
            };
            let source_file = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned);
            let source_sha256 = compute_file_sha256(path).ok();

            if dialog.merge_into_single_layer {
                let single_name = if dialog.single_layer_name.trim().is_empty() {
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("DXF_LAYER")
                        .to_string()
                } else {
                    dialog.single_layer_name.trim().to_string()
                };
                layer_inputs = partition_raw_import_for_hvxgrp(
                    &raw,
                    Some(&single_name),
                    &[],
                    source_file,
                    source_sha256,
                );
            } else {
                let selected_names: Vec<String> = dialog
                    .dxf_layers
                    .iter()
                    .zip(dialog.selected_dxf_layers.iter())
                    .filter(|&(_, &sel)| sel)
                    .map(|(l, _)| l.name.clone())
                    .collect();
                if selected_names.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "select at least one DXF layer to import".to_string(),
                    ));
                }
                layer_inputs = partition_raw_import_for_hvxgrp(
                    &raw,
                    None,
                    &selected_names,
                    source_file,
                    source_sha256,
                );
            }
        } else {
            for path in &dialog.paths {
                let (raw, _, _) = inspect_dxf_layers(path, &DxfReadOptions::default())?;
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("DXF_LAYER")
                    .to_string();
                let source_file = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned);
                let source_sha256 = compute_file_sha256(path).ok();
                let mut part = partition_raw_import_for_hvxgrp(
                    &raw,
                    Some(&stem),
                    &[],
                    source_file,
                    source_sha256,
                );
                layer_inputs.append(&mut part);
            }
        }

        let safe_opts = self.safe_write_opts_for(&hvxgrp_path);
        let (_updated_index, final_names, fp) = upsert_layers_into_hvxgrp(
            &hvxgrp_path,
            &layer_inputs,
            dialog.conflict_policy,
            &safe_opts,
        )
        .map_err(|err| self.handle_mutation_io_error(err))?;
        self.loaded_file_fingerprints
            .insert(hvxgrp_path.clone(), fp);

        // Open/refresh the `.hvxgrp` group in Layer Tree and refresh Project Explorer.
        self.open_hvxgrp_file(hvxgrp_path.clone())?;
        if let Some(root) = self.project_dir.as_deref() {
            if let Ok(entries) = list_project_workspace_entries(root, self.project_mode) {
                self.workspace_entries = entries;
            }
        }
        self.dxf_import_group_dialog = None;
        self.status_message = format!(
            "Saved {} layer(s) into '{}' ({}).",
            final_names.len(),
            group_display_name,
            hvxgrp_path.display()
        );
        self.last_error = None;
        Ok((hvxgrp_path, final_names))
    }

    /// Queue one or more `.dxf` files for background import into `target_group`.
    pub fn confirm_dxf_import_group(
        &mut self,
        paths: Vec<PathBuf>,
        target_group: &str,
    ) -> Result<usize, AppError> {
        let group = target_group.trim();
        if group.is_empty() {
            return Err(AppError::InvalidParameter(
                "group name cannot be empty".to_string(),
            ));
        }
        if paths.is_empty() {
            return Err(AppError::InvalidParameter(
                "no .dxf files to import".to_string(),
            ));
        }
        let count = paths.len();
        for path in paths {
            self.pending_dxf_import_queue
                .push_back((path, group.to_string()));
        }
        self.pump_pending_dxf_import();
        Ok(count)
    }

    fn pump_pending_dxf_import(&mut self) {
        if self.worker.is_busy() {
            return;
        }
        if let Some((path, group)) = self.pending_dxf_import_queue.pop_front() {
            self.dispatch_import_cad_file_into_group(path, Some(group));
        }
    }

    /// Dispatch a CAD file import (DXF / CSV / `.dat`) into a specific CAD group (or file name
    /// when `target_group` is `None`) onto the background worker.
    pub fn dispatch_import_cad_file_into_group(
        &mut self,
        path: PathBuf,
        target_group: Option<String>,
    ) {
        let label = format!(
            "Import {}",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("CAD File")
        );
        let status = self
            .worker
            .submit(label, JobRequest::ImportCadFile { path, target_group });
        self.active_job = Some(status);
    }

    /// Dispatch a boundary file import onto the background worker.
    pub fn dispatch_import_boundary(&mut self, path: PathBuf) {
        let label = format!(
            "Import Boundary {}",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Boundary")
        );
        let status = self
            .worker
            .submit(label, JobRequest::ImportBoundary { path });
        self.active_job = Some(status);
    }

    /// Request cooperative cancellation of the currently active background job.
    pub fn cancel_active_job(&mut self) {
        self.pending_dxf_import_queue.clear();
        if self.worker.cancel_active().is_some() {
            if let Some(ref mut job) = self.active_job {
                job.cancel_requested = true;
                job.message = "Cancelling...".to_string();
            }
            self.status_message = "Cancellation requested...".to_string();
        }
    }

    /// Poll background worker channels and apply completed job results to `AppState`.
    ///
    /// Returns `true` when a surface import completed (so the app can optionally fit camera).
    pub fn poll_worker(&mut self, viewport_aspect: f64) -> bool {
        let (updates, outcome) = self.worker.poll();
        for p in updates {
            if let Some(ref mut job) = self.active_job {
                if job.job_id == p.job_id {
                    job.fraction = p.fraction;
                    job.stage = p.stage;
                    job.message = p.message;
                }
            }
        }

        let Some(outcome) = outcome else {
            return false;
        };

        self.active_job = None;
        match outcome {
            JobOutcome::Completed { job_id, result } => match *result {
                JobResult::CadFileImported {
                    file_name,
                    target_group,
                    source_path,
                    source_sha256,
                    layers,
                    report,
                    elapsed_ms,
                } => {
                    let group_name = target_group
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| file_name.clone());
                    self.ensure_cad_group(&group_name);
                    let now_unix = current_unix_timestamp();
                    let mut first_id: Option<String> = None;
                    let mut imported = 0usize;
                    let mut total_polys = 0usize;
                    let mut last_err: Option<String> = None;
                    for CadLayerPayload {
                        layer_name,
                        raw_data,
                        features,
                    } in layers
                    {
                        total_polys += features.len();
                        let recipe = Some(LayerAuditRecipe {
                            source_path: Some(source_path.display().to_string()),
                            source_sha256: source_sha256.clone(),
                            imported_at_unix: Some(now_unix),
                            ..LayerAuditRecipe::default()
                        });
                        match self.add_cad_layer(
                            group_name.clone(),
                            layer_name,
                            raw_data,
                            features,
                            Some(source_path.clone()),
                            recipe,
                        ) {
                            Ok(id) => {
                                if first_id.is_none() {
                                    first_id = Some(id);
                                }
                                imported += 1;
                            }
                            Err(err) => {
                                last_err = Some(err.to_string());
                            }
                        }
                    }
                    if let Some(fid) = first_id {
                        self.selected_tree_item = Some(SelectedTreeItem::CadLayer(fid));
                    }
                    self.last_import_report = Some(report);
                    self.status_message = format!(
                        "Imported '{file_name}' into group '{group_name}' in {elapsed_ms:.0} ms ({imported} CAD layer(s), {total_polys} polygon(s))."
                    );
                    self.last_error = last_err;
                    self.pump_pending_dxf_import();
                    return imported > 0;
                }
                JobResult::SurfaceImported {
                    name,
                    source_path,
                    source_sha256,
                    tin,
                    texts,
                    report,
                    warnings,
                    hard_warnings,
                    elapsed_ms,
                } => match self.add_surface_tin(name.clone(), tin, Some(source_path.clone())) {
                    Ok(id) => {
                        let now_unix = current_unix_timestamp();
                        let text_count = texts.len();
                        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == id) {
                            surf.show_annotations = false;
                            surf.diagnostics_warnings = warnings;
                            surf.diagnostics_hard_warnings = hard_warnings;
                            surf.audit_recipe = Some(LayerAuditRecipe {
                                source_path: Some(source_path.display().to_string()),
                                source_sha256: source_sha256.clone(),
                                imported_at_unix: Some(now_unix),
                                sanitize: Some(SanitizeRecipe {
                                    source_path: source_path.display().to_string(),
                                    source_sha256,
                                    imported_at_unix: now_unix,
                                    config: SanitizeConfig::default(),
                                }),
                                ..LayerAuditRecipe::default()
                            });
                        }
                        self.last_import_report = Some(report);
                        let _ = self.fit_camera_to_visible(viewport_aspect);
                        self.status_message = if text_count > 0 {
                            format!(
                                "Imported '{name}' in {elapsed_ms:.0} ms ({text_count} texts, warnings: {warnings}, hard: {hard_warnings})"
                            )
                        } else {
                            format!(
                                "Imported '{name}' in {elapsed_ms:.0} ms (warnings: {warnings}, hard: {hard_warnings})"
                            )
                        };
                        self.last_error = None;
                        return true;
                    }
                    Err(err) => {
                        self.last_error = Some(err.to_string());
                    }
                },
                JobResult::BoundaryImported {
                    name,
                    source_path,
                    source_sha256,
                    features,
                    texts,
                    report,
                    elapsed_ms,
                } => match self.add_boundary_features(
                    name.clone(),
                    features,
                    Some(source_path.clone()),
                ) {
                    Ok(id) => {
                        let now_unix = current_unix_timestamp();
                        let text_count = texts.len();
                        if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == id) {
                            bnd.texts = texts;
                            bnd.show_texts = bnd.plain_text_count() > 0;
                            bnd.show_annotations = false;
                            bnd.audit_recipe = Some(LayerAuditRecipe {
                                source_path: Some(source_path.display().to_string()),
                                source_sha256,
                                imported_at_unix: Some(now_unix),
                                ..LayerAuditRecipe::default()
                            });
                        }
                        self.last_import_report = Some(report);
                        self.status_message = if text_count > 0 {
                            format!(
                                "Imported boundary '{name}' in {elapsed_ms:.0} ms ({text_count} texts)"
                            )
                        } else {
                            format!("Imported boundary '{name}' in {elapsed_ms:.0} ms")
                        };
                        self.last_error = None;
                    }
                    Err(err) => {
                        self.last_error = Some(err.to_string());
                    }
                },
                JobResult::CutFillComputed {
                    top_name,
                    bottom_name,
                    rows,
                    result,
                    overlap_warnings,
                    overlap_summary,
                    overlap_error,
                    elapsed_ms,
                } => {
                    let has_overlap = match &overlap_summary {
                        Some(summary) => !summary.pairs.is_empty(),
                        None => !overlap_warnings.is_empty(),
                    };
                    let overlap_note = if has_overlap {
                        " [OVERLAP WARNING]"
                    } else if overlap_error.is_some() {
                        " [OVERLAP ERROR]"
                    } else {
                        ""
                    };
                    self.status_message = format!(
                        "Cut/Fill ({top_name} vs {bottom_name}): Cut={:.2} BCM, Fill={:.2} BCM ({elapsed_ms:.1} ms){overlap_note}",
                        result.cut_volume_bcm, result.fill_volume_bcm
                    );
                    self.volume.last_cut_fill = Some(CutFillDisplayResult {
                        top_name,
                        bottom_name,
                        rows,
                        result,
                        overlap_warnings,
                        overlap_summary,
                        overlap_error,
                        elapsed_ms,
                    });
                    self.last_error = None;
                }
                JobResult::MultiSeamSrComputed {
                    topo_name,
                    pit_base_name,
                    rows,
                    result,
                    overlap_warnings,
                    elapsed_ms,
                } => {
                    let sr_str = havex_domain::format_sr(result.stripping_ratio);
                    let sr_display = if result.stripping_ratio.is_some() {
                        format!("{sr_str} BCM/ton")
                    } else {
                        sr_str
                    };
                    let overlap_note = if overlap_warnings.is_empty() {
                        ""
                    } else {
                        " [OVERLAP WARNING]"
                    };
                    self.status_message = format!(
                        "Multi-Seam SR: {sr_display} | Coal={:.2} t | Waste={:.2} BCM ({elapsed_ms:.1} ms){overlap_note}",
                        result.total_coal_ton, result.waste_bcm
                    );
                    self.volume.last_multi_seam = Some(MultiSeamDisplayResult {
                        topo_name,
                        pit_base_name,
                        rows,
                        result,
                        overlap_warnings,
                        elapsed_ms,
                    });
                    self.last_error = None;
                }
                JobResult::OverdigComputed {
                    actual_name,
                    design_name,
                    rows,
                    result,
                    overlap_warnings,
                    elapsed_ms,
                } => {
                    let overlap_note = if overlap_warnings.is_empty() {
                        ""
                    } else {
                        " [OVERLAP WARNING]"
                    };
                    self.status_message = format!(
                        "Overdig/Underdig (±{:.3} m): Overdig={:.2} BCM, Underdig={:.2} BCM ({elapsed_ms:.1} ms){overlap_note}",
                        result.tolerance_m, result.overdig_volume_bcm, result.underdig_volume_bcm
                    );
                    self.volume.last_overdig = Some(OverdigDisplayResult {
                        actual_name,
                        design_name,
                        rows,
                        result,
                        overlap_warnings,
                        elapsed_ms,
                    });
                    self.last_error = None;
                }
                JobResult::CrossSectionSliced {
                    result,
                    extra_profiles,
                    elapsed_ms,
                } => {
                    let len = result.line.total_length();
                    self.section.display = Some(SectionDisplayData {
                        result,
                        extra_profiles,
                        elapsed_ms,
                    });
                    self.section.needs_fit_view = true;
                    self.status_message =
                        format!("Cross-section sliced ({len:.2} m) in {elapsed_ms:.1} ms.");
                    self.last_error = None;
                }
                JobResult::BatchSectionComputed {
                    items,
                    extra_profiles_per_item,
                    elapsed_ms,
                } => {
                    let count = items.len();
                    self.batch_section.results = Some(BatchSectionDisplayData {
                        items,
                        extra_profiles_per_item,
                        elapsed_ms,
                    });
                    self.batch_section.selected_index = None;
                    if count > 0 {
                        let _ = self.select_batch_station(0);
                    }
                    self.status_message = format!(
                        "Batch cross-section generated {count} station(s) in {elapsed_ms:.1} ms."
                    );
                    self.last_error = None;
                }
                JobResult::ProjectSaved {
                    project_dir,
                    layer_count,
                    workspace_entries,
                    elapsed_ms,
                    silent,
                } => {
                    self.project_dir = Some(project_dir.clone());
                    self.is_legacy_v1_project = false;
                    self.workspace_entries = workspace_entries;
                    if let Some((in_flight_id, dispatched_gen)) = self.live_save_in_flight {
                        if in_flight_id == job_id {
                            self.live_save_in_flight = None;
                            if self.live_save_generation == dispatched_gen {
                                self.live_save_dirty = false;
                                self.live_save_last_change = None;
                            }
                        }
                    } else if !silent {
                        self.live_save_dirty = false;
                        self.live_save_last_change = None;
                    }
                    if !silent {
                        self.status_message = format!(
                            "Saved project ({layer_count} layer(s)) to '{}' in {elapsed_ms:.0} ms.",
                            project_dir.display()
                        );
                    }
                    self.last_error = None;
                }
                JobResult::ProjectLoaded {
                    project_dir,
                    open_kind,
                    bundle,
                    workspace_entries,
                    elapsed_ms,
                } => match self.apply_loaded_project_with_context(
                    project_dir.clone(),
                    open_kind,
                    *bundle,
                    workspace_entries,
                    viewport_aspect,
                ) {
                    Ok(layer_count) => {
                        let mode_note = match open_kind {
                            ProjectOpenKind::MinescapeSidecarNew => {
                                " [MineScape Sidecar — read-only until Save]"
                            }
                            ProjectOpenKind::HavexV1Legacy => {
                                " [Legacy v1 — will migrate to .havex/ v2 on Save]"
                            }
                            ProjectOpenKind::HavexV2 => "",
                            ProjectOpenKind::UninitializedFolder => "",
                        };
                        self.status_message = format!(
                            "Loaded project '{}' ({layer_count} layer(s)) in {elapsed_ms:.0} ms.{mode_note}",
                            project_dir.display()
                        );
                        self.last_error = None;
                        return true;
                    }
                    Err(err) => {
                        self.last_error = Some(err.to_string());
                    }
                },
                JobResult::WorkspaceScanned {
                    project_root,
                    entries,
                    external_link_statuses,
                    elapsed_ms,
                } => {
                    if self.project_dir.as_deref() == Some(project_root.as_path()) {
                        self.workspace_entries = entries;
                        self.external_link_statuses = external_link_statuses;
                        self.refresh_layer_source_statuses();
                        self.status_message =
                            format!("Refreshed Project Explorer in {elapsed_ms:.0} ms.");
                    }
                    self.last_error = None;
                }
                JobResult::ExternalAssetAdopted {
                    target,
                    old_source_path,
                    new_origin,
                    new_abs_path,
                    new_fingerprint,
                    workspace_entries,
                    elapsed_ms,
                } => {
                    if let Some(fp) = new_fingerprint {
                        self.loaded_file_fingerprints
                            .insert(new_abs_path.clone(), fp);
                    }
                    self.apply_adopted_origin_to_target(
                        &target,
                        &old_source_path,
                        &new_origin,
                        &new_abs_path,
                    );
                    self.workspace_entries = workspace_entries;
                    let rel_label = match &new_origin {
                        AssetOrigin::Internal { rel_path } => rel_path.as_str(),
                        AssetOrigin::External { abs_path, .. } => abs_path.as_str(),
                    };
                    self.status_message = format!(
                        "Imported external asset into project at '{rel_label}' in {elapsed_ms:.0} ms."
                    );
                    self.last_error = None;
                }
                JobResult::ProjectDgnConvertedToHvxgrp {
                    old_dgn_path,
                    new_hvxgrp_path,
                    new_origin,
                    new_index,
                    new_fingerprint,
                    workspace_entries,
                    elapsed_ms,
                } => {
                    self.loaded_file_fingerprints.remove(&old_dgn_path);
                    self.loaded_file_fingerprints
                        .insert(new_hvxgrp_path.clone(), new_fingerprint);
                    let old_key = normalize_path_key(&old_dgn_path);
                    let old_file_name = old_dgn_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(ToOwned::to_owned);
                    let new_group_name = group_display_name_from_path(&new_hvxgrp_path);
                    let mut old_group_names: Vec<String> = Vec::new();
                    for bnd in &mut self.boundaries {
                        if bnd
                            .source_path
                            .as_deref()
                            .is_some_and(|p| normalize_path_key(p) == old_key)
                        {
                            let prev_group = bnd.resolved_file_group().to_string();
                            bnd.source_path = Some(new_hvxgrp_path.clone());
                            bnd.source_origin = Some(new_origin.clone());
                            bnd.source_status = ExternalLinkStatus::Available;
                            rebind_boundary_cold_source(
                                bnd,
                                &new_hvxgrp_path,
                                Some(&new_index),
                                None,
                            );
                            if bnd.file_group_name.as_deref() == old_file_name.as_deref()
                                || prev_group
                                    .eq_ignore_ascii_case(old_file_name.as_deref().unwrap_or(""))
                            {
                                bnd.file_group_name = Some(new_group_name.clone());
                                if !old_group_names.contains(&prev_group) {
                                    old_group_names.push(prev_group);
                                }
                            }
                        }
                    }
                    for old_g in &old_group_names {
                        for g in &mut self.cad_groups {
                            if g == old_g {
                                *g = new_group_name.clone();
                            }
                        }
                        if matches!(
                            &self.selected_tree_item,
                            Some(SelectedTreeItem::CadFile(g)) if g == old_g
                        ) {
                            self.selected_tree_item =
                                Some(SelectedTreeItem::CadFile(new_group_name.clone()));
                        }
                    }
                    self.dedup_cad_groups();
                    self.workspace_entries = workspace_entries;
                    let rel_label = match &new_origin {
                        AssetOrigin::Internal { rel_path } => rel_path.as_str(),
                        AssetOrigin::External { abs_path, .. } => abs_path.as_str(),
                    };
                    self.status_message = format!(
                        "Converted .dgn to '{rel_label}' ({} layer(s)) and deleted old .dgn in {elapsed_ms:.0} ms.",
                        new_index.layers.len()
                    );
                    self.last_error = None;
                }
                JobResult::DesignBytesSaved {
                    layer_id,
                    path,
                    new_fingerprint,
                    new_internal_origin,
                    workspace_entries,
                    elapsed_ms,
                } => {
                    self.loaded_file_fingerprints
                        .insert(path.clone(), new_fingerprint);
                    if let Some(entries) = workspace_entries {
                        self.workspace_entries = entries;
                    }
                    if let Some(new_origin) = new_internal_origin {
                        if let Some(ref lid) = layer_id {
                            self.apply_layer_internal_copy(lid, &path, &new_origin);
                        }
                    }
                    self.status_message = format!(
                        "Saved '{}' safely with backup protection in {elapsed_ms:.0} ms.",
                        path.display()
                    );
                    self.last_error = None;
                }
                JobResult::DesignSaveBlockedReadOnly {
                    layer_id,
                    path,
                    bytes,
                    message,
                } => {
                    self.readonly_save_modal = Some(ReadOnlySaveModalState {
                        layer_id,
                        path,
                        pending_bytes: bytes,
                        message: message.clone(),
                    });
                    self.status_message = message;
                    self.last_error = None;
                }
                JobResult::DesignSaveConflict {
                    layer_id,
                    path,
                    bytes,
                    message,
                } => {
                    self.dgn_conflict_modal = Some(DgnConflictModalState {
                        layer_id,
                        path,
                        pending_bytes: bytes,
                        message: message.clone(),
                    });
                    self.status_message = message;
                    self.last_error = None;
                }
                JobResult::FileExported {
                    path,
                    description,
                    elapsed_ms,
                } => {
                    self.status_message = format!(
                        "Exported {description} to '{}' in {elapsed_ms:.0} ms.",
                        path.display()
                    );
                    self.last_error = None;
                }
                JobResult::SurfaceBuiltAndSaved {
                    surface_name,
                    target_group_name,
                    cad_layer_id,
                    source_layer_name,
                    solid_color,
                    tin,
                    bvh,
                    hvxsfc_path,
                    hvxsfc_index,
                    hvxsfc_entry,
                    audit_recipe,
                    report,
                    warnings,
                    hard_warnings,
                    workspace_entries,
                    elapsed_ms,
                } => {
                    if let Some(entries) = workspace_entries {
                        self.workspace_entries = entries;
                    }
                    match self.register_baked_surface(
                        surface_name.clone(),
                        target_group_name,
                        cad_layer_id,
                        source_layer_name,
                        solid_color,
                        tin,
                        bvh,
                        hvxsfc_path,
                        hvxsfc_index,
                        hvxsfc_entry,
                        audit_recipe,
                        report,
                        warnings,
                        hard_warnings,
                    ) {
                        Ok(_) => {
                            self.status_message = format!(
                                "Built & saved surface '{surface_name}' in {elapsed_ms:.0} ms."
                            );
                        }
                        Err(e) => {
                            self.last_error = Some(e.to_string());
                        }
                    }
                }
                JobResult::PlanReviewDone {
                    geom,
                    summary,
                    elapsed_ms,
                } => {
                    let compliance_pct = match summary.totals {
                        PlanReviewZoneMetrics::Cut { in_design, .. } => in_design.compliance_pct,
                        PlanReviewZoneMetrics::Fill { in_design, .. } => in_design.compliance_pct,
                    };
                    let mode_name = match summary.mode {
                        PlanReviewMode::Cut => "Cut",
                        PlanReviewMode::Fill => "Fill",
                    };
                    self.volume.plan_review.last_result = Some(*geom);
                    self.volume.plan_review.last_summary = Some(*summary);
                    self.status_message = format!(
                        "Plan Review ({mode_name}) selesai dalam {elapsed_ms:.0} ms | Compliance {compliance_pct:.1}%."
                    );
                    self.last_error = None;
                    if self.volume.plan_review.preview_3d_rainbow {
                        if let Err(err) = self.set_plan_review_rainbow_preview(true) {
                            self.last_error = Some(err.to_string());
                        }
                    }
                }
                JobResult::PlanReviewExportDone { result, elapsed_ms } => {
                    let kb = result.zip_size_bytes as f64 / 1024.0;
                    let kind = if result.included_viewer {
                        if result.included_gps {
                            "Havvr Viewer + GPS (5-file)"
                        } else {
                            "Havvr Viewer (5-file)"
                        }
                    } else {
                        "Laporan (4-file)"
                    };
                    let info = format!(
                        "Exported {kind}: {} ({kb:.1} KB, ds={:.2} m) in {elapsed_ms:.0} ms",
                        result.zip_path.display(),
                        result.effective_grid_spacing_m,
                    );
                    self.volume.plan_review.last_export_info = Some(info.clone());
                    self.status_message = info;
                    self.last_error = None;
                }
                JobResult::Havvr2dExportDone { result, elapsed_ms } => {
                    let kb = result.zip_size_bytes as f64 / 1024.0;
                    let gps_tag = if result.included_gps { " + GPS" } else { "" };
                    let info = format!(
                        "Exported Havvr 2D{gps_tag} ({} layer): {} ({kb:.1} KB) in {elapsed_ms:.0} ms",
                        result.item_count,
                        result.zip_path.display(),
                    );
                    record_havvr_export_seq(
                        &mut self.export_havvr.export_2d.last_export_date_seq,
                        "2D",
                        &result.zip_path,
                    );
                    self.export_havvr.export_2d.last_export_info = Some(info.clone());
                    self.status_message = info;
                    self.last_error = None;
                }
                JobResult::Havvr3dExportDone { result, elapsed_ms } => {
                    let kb = result.zip_size_bytes as f64 / 1024.0;
                    let gps_tag = if result.included_gps { " + GPS" } else { "" };
                    let warn_suffix = if result.warnings.is_empty() {
                        String::new()
                    } else {
                        format!(" [{} peringatan]", result.warnings.len())
                    };
                    let info = format!(
                        "Exported Havvr 3D{gps_tag} ({} surface): {} ({kb:.1} KB){warn_suffix} in {elapsed_ms:.0} ms",
                        result.item_count,
                        result.zip_path.display(),
                    );
                    record_havvr_export_seq(
                        &mut self.export_havvr.export_3d.last_export_date_seq,
                        "3D",
                        &result.zip_path,
                    );
                    self.export_havvr.export_3d.last_export_info = Some(info.clone());
                    self.status_message = info;
                    self.last_error = None;
                }
                JobResult::TrashRestored {
                    outcome,
                    elapsed_ms,
                } => {
                    let final_name = outcome.final_name.clone();
                    match self.apply_trash_restore_outcome(outcome) {
                        Ok(()) => {
                            self.status_message = format!(
                                "Restored '{final_name}' from Trash in {elapsed_ms:.0} ms."
                            );
                        }
                        Err(e) => {
                            self.last_error = Some(e.to_string());
                        }
                    }
                }
                JobResult::AnalyseSurfaceMetrics {
                    generation,
                    surface_id,
                    surface_name,
                    profile,
                    profile_metrics,
                    surface_area_metrics,
                    elapsed_ms: _,
                } => {
                    self.apply_analyse_surface_metrics_result(
                        generation,
                        surface_id,
                        surface_name,
                        profile,
                        profile_metrics,
                        surface_area_metrics,
                    );
                }
                JobResult::EditSurfaceOp {
                    layer_id,
                    surface_name,
                    op,
                    outputs,
                    outside_vertex_count,
                    inserted_vertex_count,
                    elapsed_ms,
                } => {
                    self.apply_edit_surface_op_worker_result(
                        layer_id,
                        surface_name,
                        op,
                        outputs,
                        outside_vertex_count,
                        inserted_vertex_count,
                        elapsed_ms,
                    );
                }
                JobResult::ContoursGenerated {
                    output_group_name,
                    output_layer_name,
                    append,
                    close_on_finish,
                    raw,
                    level_count,
                    polyline_count,
                    effective_interval,
                    elapsed_ms,
                } => {
                    if let Err(err) = self.apply_generated_contours_result(
                        output_group_name,
                        output_layer_name,
                        append,
                        close_on_finish,
                        raw,
                        level_count,
                        polyline_count,
                        effective_interval,
                        elapsed_ms,
                    ) {
                        self.last_error = Some(err.to_string());
                    }
                }
            },
            JobOutcome::Cancelled { job_id, stage } => {
                if self.live_save_in_flight.is_some_and(|(id, _)| id == job_id) {
                    self.live_save_in_flight = None;
                    self.live_save_dirty = true;
                }
                if self.analyse.analyse_job_id == Some(job_id) {
                    self.analyse.analyse_job_id = None;
                    self.analyse.is_computing_surface_metrics = false;
                    if self.analyse.pending_result_log_generation.take().is_some() {
                        self.emit_analyse_result_to_feedback();
                    }
                }
                self.status_message = format!("Background job cancelled at stage '{stage}'.");
            }
            JobOutcome::Failed { job_id, error } => {
                if self.live_save_in_flight.is_some_and(|(id, _)| id == job_id) {
                    self.live_save_in_flight = None;
                    self.live_save_dirty = true;
                }
                if self.analyse.analyse_job_id == Some(job_id) {
                    self.analyse.analyse_job_id = None;
                    self.analyse.is_computing_surface_metrics = false;
                    if self.analyse.pending_result_log_generation.take().is_some() {
                        self.emit_analyse_result_to_feedback();
                    }
                }
                self.last_error = Some(error);
            }
        }
        self.pump_pending_dxf_import();
        false
    }

    // -------------------------------------------------------------------------
    // Milestone 6.3 — Zoom-to-Issue, Batch Cross-Section, Save/Load & Export
    // -------------------------------------------------------------------------

    /// Focus `Camera64` directly on a full `f64` UTM world coordinate in local RTC space
    /// without degrading precision (`DEC-001`, `DEC-011`).
    pub fn focus_camera_on_point(
        &mut self,
        world_point: Vec3,
        radius_m: f64,
    ) -> Result<(), AppError> {
        if !world_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "zoom target coordinate must be finite".to_string(),
            ));
        }
        let origin = if let Some(o) = self.project_origin {
            o
        } else {
            let o = [
                world_point.x.floor(),
                world_point.y.floor(),
                world_point.z.floor(),
            ];
            self.project_origin = Some(o);
            self.camera.set_project_origin(o)?;
            o
        };

        self.camera.target_rtc = glam::DVec3::new(
            world_point.x - origin[0],
            world_point.y - origin[1],
            world_point.z - origin[2],
        );

        let inspect_radius = if radius_m.is_finite() && radius_m > 0.0 {
            radius_m
        } else {
            25.0
        };
        self.camera.distance = (inspect_radius * 2.5).clamp(5.0, 5_000.0);
        self.camera.near = (self.camera.distance * 0.002).clamp(0.05, 2.0);
        self.camera.far = (self.camera.distance * 40.0).max(self.camera.near + 500.0);

        self.diagnostics.focused_point = Some(world_point);
        self.rebuild_issue_marker_overlay(world_point, (inspect_radius * 0.25).clamp(1.0, 15.0));
        self.status_message = format!(
            "Focused on issue at E: {:.3} m, N: {:.3} m, Z: {:.3} m",
            world_point.x, world_point.y, world_point.z
        );
        Ok(())
    }

    /// Remove the 3D diagnostic issue crosshair overlay.
    pub fn clear_focused_issue_marker(&mut self) {
        self.diagnostics.focused_point = None;
        self.line_manager
            .remove_layer_overlays(ISSUE_MARKER_OVERLAY_ID);
    }

    fn rebuild_issue_marker_overlay(&mut self, center: Vec3, arm_m: f64) {
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let color = [1.0, 0.22, 0.22, 1.0];
        let segments = [
            (
                [center.x - arm_m, center.y, center.z],
                [center.x + arm_m, center.y, center.z],
            ),
            (
                [center.x, center.y - arm_m, center.z],
                [center.x, center.y + arm_m, center.z],
            ),
            (
                [center.x, center.y, center.z - arm_m],
                [center.x, center.y, center.z + arm_m],
            ),
        ];
        let mut geom = LineGeometry::default();
        let mut has_points = false;
        let style = LineStyle {
            width_px: 2.25,
            dash_pattern: [0.0; 4],
        };
        for (a, b) in segments {
            geom.push_world_segment_styled(
                a,
                b,
                origin,
                color,
                style,
                0.0,
                (arm_m * 2.0) as f32,
                &mut has_points,
            );
        }
        self.line_manager
            .upsert_overlay(ISSUE_MARKER_OVERLAY_ID, LineKind::Boundary, geom, true);
    }

    /// Capture the current Cross-Section cut line or 3D draft polyline as the Batch Section baseline.
    pub fn capture_batch_baseline_from_section(&mut self) -> Result<(), AppError> {
        if let Some(ref line) = self.section.active_line {
            self.batch_section.baseline_vertices =
                line.vertices().iter().map(|v| [v.x, v.y]).collect();
            self.status_message = format!(
                "Captured batch baseline ({} vertices, {:.1} m) from active section line.",
                self.batch_section.baseline_vertices.len(),
                line.total_length()
            );
            return Ok(());
        }
        if self.section.draft_points.len() >= 2 {
            self.batch_section.baseline_vertices = self
                .section
                .draft_points
                .iter()
                .map(|p| [p.x, p.y])
                .collect();
            self.status_message = format!(
                "Captured batch baseline ({} vertices) from viewport draft.",
                self.batch_section.baseline_vertices.len()
            );
            return Ok(());
        }
        Err(AppError::InvalidParameter(
            "draw a section line/polyline in Viewport 3D first or enter baseline coordinates"
                .to_string(),
        ))
    }

    /// Validate and construct a `SectionPolyline` from `batch_section.baseline_vertices`.
    pub fn build_batch_baseline_polyline(&self) -> Result<SectionPolyline, AppError> {
        Ok(SectionPolyline::from_arrays(
            &self.batch_section.baseline_vertices,
        )?)
    }

    /// Dispatch Batch Cross-Section slicing onto the background `rayon` worker.
    pub fn dispatch_batch_section(&mut self) -> Result<(), AppError> {
        let baseline = self.build_batch_baseline_polyline()?;
        let config = BatchSectionConfig {
            interval_m: self.batch_section.interval_m,
            left_width_m: self.batch_section.left_width_m,
            right_width_m: self.batch_section.right_width_m,
            start_station_m: self.batch_section.start_station_m,
            include_end_station: self.batch_section.include_end_station,
        };
        config.validate(baseline.total_length())?;

        let mut used_ids: Vec<String> = Vec::new();
        let topo = match self.section.topo_layer_id.clone() {
            Some(id) => {
                used_ids.push(id.clone());
                Some(self.hydrated_surface_tin_bvh(&id)?)
            }
            None => None,
        };
        let pit_base = match self.section.pit_base_layer_id.clone() {
            Some(id) => {
                used_ids.push(id.clone());
                Some(self.hydrated_surface_tin_bvh(&id)?)
            }
            None => None,
        };

        let seam_rows: Vec<(String, String, String)> = self
            .section
            .seams
            .iter()
            .filter_map(|seam| {
                Some((
                    seam.name.clone(),
                    seam.roof_layer_id.clone()?,
                    seam.floor_layer_id.clone()?,
                ))
            })
            .collect();
        let mut seams = Vec::with_capacity(seam_rows.len());
        for (sname, rid, fid) in seam_rows {
            used_ids.push(rid.clone());
            used_ids.push(fid.clone());
            let (_, roof, roof_bvh) = self.hydrated_surface_tin_bvh(&rid)?;
            let (_, floor, floor_bvh) = self.hydrated_surface_tin_bvh(&fid)?;
            seams.push(OwnedSeamSectionInput {
                name: sname,
                roof,
                roof_bvh,
                floor,
                floor_bvh,
            });
        }

        let extra_ids: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| s.visible && !used_ids.iter().any(|u| u == &s.id))
            .map(|s| s.id.clone())
            .collect();
        let mut extra_surfaces = Vec::with_capacity(extra_ids.len());
        for sid in extra_ids {
            let (name, mesh, bvh) = self.hydrated_surface_tin_bvh(&sid)?;
            let color = self
                .surfaces
                .iter()
                .find(|s| s.id == sid)
                .map_or([0.6, 0.7, 0.6, 1.0], |s| s.solid_color);
            extra_surfaces.push(OwnedSurfaceSectionInput {
                id: sid,
                name,
                color,
                mesh,
                bvh,
            });
        }

        if topo.is_none() && pit_base.is_none() && seams.is_empty() && extra_surfaces.is_empty() {
            return Err(AppError::InvalidParameter(
                "load at least one visible surface before running batch cross-section".to_string(),
            ));
        }

        let status = self.worker.submit(
            "Batch Cross-Section",
            JobRequest::RunBatchSection {
                baseline,
                config,
                topo,
                pit_base,
                seams,
                extra_surfaces,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Select a generated batch station by index and load it directly into the 2D Cross-Section
    /// preview panel and 3D cut-line overlay.
    pub fn select_batch_station(&mut self, index: usize) -> Result<(), AppError> {
        let Some(ref batch) = self.batch_section.results else {
            return Err(AppError::InvalidParameter(
                "no batch cross-section results available".to_string(),
            ));
        };
        let Some(item) = batch.items.get(index) else {
            return Err(AppError::InvalidParameter(format!(
                "batch station index {index} out of range ({})",
                batch.items.len()
            )));
        };

        let station_id = item.section_line.id.clone();
        let station_m = item.section_line.station_m;
        let cut_line = item.section_line.line.clone();
        let ms_result = item
            .multi_seam
            .clone()
            .unwrap_or_else(|| MultiSeamSectionResult {
                line: cut_line.clone(),
                topo: None,
                pit_base: None,
                seam_roofs: Vec::new(),
                seam_floors: Vec::new(),
                seams: Vec::new(),
            });
        let extras = batch
            .extra_profiles_per_item
            .get(index)
            .cloned()
            .unwrap_or_default();
        let elapsed_ms = batch.elapsed_ms;

        self.batch_section.selected_index = Some(index);
        self.set_section_polyline(cut_line);
        self.section.display = Some(SectionDisplayData {
            result: ms_result,
            extra_profiles: extras,
            elapsed_ms,
        });
        self.section.needs_fit_view = true;
        self.status_message =
            format!("Previewing batch station {station_id} (Ch {station_m:.1} m)");
        Ok(())
    }

    /// Dispatch exporting a surface TIN (`3DFACE` + optional breaklines) to DXF R12 via worker.
    pub fn dispatch_export_tin_dxf(
        &mut self,
        layer_id: &str,
        path: PathBuf,
        include_breaklines: bool,
    ) -> Result<(), AppError> {
        let (surf_name, mesh, _) = self.hydrated_surface_tin_bvh(layer_id)?;
        let breakline_layer = if include_breaklines && !mesh.breakline_edges.is_empty() {
            Some(format!("{surf_name}_BREAKLINES"))
        } else {
            None
        };
        let description = format!("TIN DXF ({surf_name})");
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::TinDxf {
                    mesh,
                    layer_name: surf_name,
                    breakline_layer,
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch extracting & exporting surface contours (major/minor) to DXF via worker.
    pub fn dispatch_export_contours_dxf(
        &mut self,
        layer_id: &str,
        path: PathBuf,
        mode: ContourDxfMode,
    ) -> Result<(), AppError> {
        let (surf_name, mesh, _) = self.hydrated_surface_tin_bvh(layer_id)?;
        let surf = self.surface_by_id(layer_id)?;
        if !surf.contour_interval.is_finite() || surf.contour_interval <= 0.0 {
            return Err(AppError::InvalidParameter(
                "contour interval must be finite and > 0".to_string(),
            ));
        }
        let options = ContourOptions {
            interval: surf.contour_interval,
            major_interval: if surf.contour_major_interval.is_finite()
                && surf.contour_major_interval > 0.0
            {
                Some(surf.contour_major_interval)
            } else {
                None
            },
            z_min: None,
            z_max: None,
        };
        let description = format!("Contours DXF ({surf_name})");
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::ContoursDxf {
                    mesh,
                    options,
                    major_layer: "CONTOUR_MAJOR".to_string(),
                    minor_layer: "CONTOUR_MINOR".to_string(),
                    mode,
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Collect all profiles from the currently displayed single cross-section.
    fn collect_active_section_profiles(&self) -> Result<Vec<SurfaceSectionProfile>, AppError> {
        let disp = self.section.display.as_ref().ok_or_else(|| {
            AppError::InvalidParameter("slice a cross-section first before exporting".to_string())
        })?;
        let mut profiles = Vec::new();
        if let Some(ref p) = disp.result.topo {
            profiles.push(p.clone());
        }
        if let Some(ref p) = disp.result.pit_base {
            profiles.push(p.clone());
        }
        profiles.extend(disp.result.seam_roofs.iter().cloned());
        profiles.extend(disp.result.seam_floors.iter().cloned());
        for (_, _, p) in &disp.extra_profiles {
            profiles.push(p.clone());
        }
        Ok(profiles)
    }

    /// Dispatch exporting the active single cross-section to DXF (2D sheet or 3D UTM) via worker.
    pub fn dispatch_export_single_section_dxf(
        &mut self,
        path: PathBuf,
        mode: SectionDxfMode,
    ) -> Result<(), AppError> {
        let profiles = self.collect_active_section_profiles()?;
        let description = "Cross-Section DXF".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::SingleSectionDxf {
                    profiles,
                    options: SectionDxfOptions {
                        mode,
                        layer_prefix: None,
                    },
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Open the `File → Project Settings...` modal dialog pre-populated with current project state.
    pub fn open_project_settings_dialog(&mut self) {
        self.open_project_settings_at_tab(ProjectSettingsTab::ProjectInfo);
    }

    /// Open the `File → Project Settings...` modal dialog directly on `tab`.
    pub fn open_project_settings_at_tab(&mut self, tab: ProjectSettingsTab) {
        self.project_settings_dialog = Some(ProjectSettingsDialogState {
            active_tab: tab,
            draft_name: self.project_name.clone(),
            draft_crs: self.project_crs.clone(),
            draft_epsg_text: self
                .project_crs
                .epsg
                .map(|e| e.to_string())
                .unwrap_or_default(),
            draft_origin: self.project_origin.unwrap_or([0.0, 0.0, 0.0]),
            draft_has_origin: self.project_origin.is_some(),
            draft_settings: self.project_settings.clone(),
            apply_defaults_to_current: false,
            error: None,
        });
    }

    /// Validate and apply edited project settings to `AppState`.
    pub fn apply_project_settings(
        &mut self,
        name: String,
        crs: CrsInfo,
        origin: Option<[f64; 3]>,
        settings: ProjectSettings,
        apply_defaults_to_current: bool,
    ) -> Result<(), AppError> {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err(AppError::InvalidParameter(
                "project name cannot be empty".to_string(),
            ));
        }

        let clean = settings.sanitized();
        if clean.info.lock_project_origin {
            if let Some(o) = origin {
                if !o.iter().all(|v| v.is_finite()) {
                    return Err(AppError::InvalidParameter(
                        "manual project origin must contain finite coordinates".to_string(),
                    ));
                }
                self.project_origin = Some(o);
                self.camera.set_project_origin(o)?;
            }
        }

        self.project_name = trimmed_name.to_string();
        self.project_crs = crs;
        self.project_settings = clean;
        self.camera.projection = match self.project_settings.viewport_projection {
            ViewportProjection::Perspective => ProjectionMode::Perspective,
            ViewportProjection::Orthographic => ProjectionMode::Orthographic,
        };
        self.surface_warm_cache_budget_bytes =
            (self.project_settings.surface_warm_cache_budget_mb as usize) * 1024 * 1024;
        self.enforce_surface_warm_cache_budget();

        if apply_defaults_to_current {
            let md = &self.project_settings.mining_defaults;
            self.volume.overdig_tolerance_m = md.overdig_tolerance_m;
            if (md.section_ve - 1.0).abs() > 1e-6 {
                let _ = self.section.view.set_vertical_exaggeration(md.section_ve);
            } else {
                self.section.view.lock_1_to_1 = true;
                self.section.view.vertical_exaggeration = 1.0;
            }
        }

        self.status_message = format!(
            "Project settings updated ({} | {} / {} / {}).",
            self.project_name,
            self.project_settings.units.length.symbol(),
            self.project_settings.units.volume.symbol(),
            self.project_settings.units.mass.symbol(),
        );
        self.mark_project_dirty();
        Ok(())
    }

    /// Dispatch exporting the active single cross-section points & seam thicknesses to CSV via worker.
    pub fn dispatch_export_single_section_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let profiles = self.collect_active_section_profiles()?;
        let seams = self
            .section
            .display
            .as_ref()
            .map(|d| d.result.seams.clone())
            .unwrap_or_default();
        let export = self.project_settings.export.sanitized();
        let description = "Cross-Section CSV".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::SingleSectionCsv {
                    section_id: "SEC_001".to_string(),
                    station_m: None,
                    profiles,
                    seams,
                    export,
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting batch cross-sections to DXF (2D sheet grid or 3D UTM) via worker.
    pub fn dispatch_export_batch_sections_dxf(
        &mut self,
        path: PathBuf,
        mode: SectionDxfMode,
    ) -> Result<(), AppError> {
        let items = self
            .batch_section
            .results
            .as_ref()
            .map(|b| b.items.clone())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                AppError::InvalidParameter(
                    "run batch cross-section first before exporting".to_string(),
                )
            })?;
        let description = format!("Batch Cross-Section DXF ({} stations)", items.len());
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::BatchSectionsDxf {
                    items,
                    options: SectionDxfOptions {
                        mode,
                        layer_prefix: None,
                    },
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting batch cross-sections to CSV via worker.
    pub fn dispatch_export_batch_sections_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let items = self
            .batch_section
            .results
            .as_ref()
            .map(|b| b.items.clone())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                AppError::InvalidParameter(
                    "run batch cross-section first before exporting".to_string(),
                )
            })?;
        let export = self.project_settings.export.sanitized();
        let description = format!("Batch Cross-Section CSV ({} stations)", items.len());
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::BatchSectionsCsv { items, export }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    fn build_cut_fill_report(&self) -> Result<VolumeReport, AppError> {
        let disp = self.volume.last_cut_fill.as_ref().ok_or_else(|| {
            AppError::InvalidParameter("compute Cut/Fill volume first before exporting".to_string())
        })?;
        let (boundary_source, boundary_selection, per_boundary) =
            self.volume_boundary_meta_for_config(&self.volume.cut_fill_boundaries);
        let rows: Vec<VolumeRowReport> = disp
            .rows
            .iter()
            .map(|r| {
                if let (Some(bench_label), Some(min_z), Some(max_z)) =
                    (r.bench_label.as_ref(), r.min_z, r.max_z)
                {
                    let slice = ElevationSlice {
                        label: bench_label.clone(),
                        min_z,
                        max_z,
                    };
                    VolumeRowReport::from_elevation_result(&r.name, &slice, r.result)
                } else {
                    VolumeRowReport::from_result(&r.name, r.result)
                }
            })
            .collect();
        let total = VolumeRowReport::from_result("TOTAL", disp.result);
        Ok(VolumeReport {
            recipe: VolumeRecipe {
                computed_at_unix: current_unix_timestamp(),
                config: VolumeConfig {
                    top_source: disp.top_name.clone(),
                    bottom_source: disp.bottom_name.clone(),
                    boundary_source,
                    boundary_selection,
                    per_boundary,
                    grid_check_cell_size: None,
                },
            },
            rows,
            total,
            grid_sanity: None,
            elapsed_ms: disp.elapsed_ms,
        })
    }

    fn build_multi_seam_sr_report(&self) -> Result<MultiSeamSrReport, AppError> {
        let disp = self.volume.last_multi_seam.as_ref().ok_or_else(|| {
            AppError::InvalidParameter("compute Multi-Seam SR first before exporting".to_string())
        })?;
        let (boundary_source, boundary_selection, per_boundary) =
            self.volume_boundary_meta_for_config(&self.volume.sr_boundaries);
        let rows: Vec<MultiSeamSrBlockReport> = disp
            .rows
            .iter()
            .map(|r| {
                if let (Some(bench_label), Some(min_z), Some(max_z)) =
                    (r.bench_label.as_ref(), r.min_z, r.max_z)
                {
                    let slice = ElevationSlice {
                        label: bench_label.clone(),
                        min_z,
                        max_z,
                    };
                    MultiSeamSrBlockReport::from_elevation_result(&r.name, &slice, r.result.clone())
                } else {
                    MultiSeamSrBlockReport::from_result(&r.name, r.result.clone())
                }
            })
            .collect();
        let total = MultiSeamSrBlockReport::from_result("TOTAL", disp.result.clone());
        let seams_cfg: Vec<SeamSpec> = self
            .volume
            .sr_seams
            .iter()
            .map(|r| SeamSpec {
                name: r.name.clone(),
                roof_source: r.roof_layer_id.clone().unwrap_or_default(),
                floor_source: r.floor_layer_id.clone().unwrap_or_default(),
                roof_layers: Vec::new(),
                floor_layers: Vec::new(),
                roof_from_3dface: false,
                floor_from_3dface: false,
                sg: r.sg,
                recovery: r.recovery,
                cot: r.cot_m,
            })
            .collect();
        Ok(MultiSeamSrReport {
            recipe: MultiSeamSrRecipe {
                computed_at_unix: current_unix_timestamp(),
                config: MultiSeamConfig {
                    topo_source: disp.topo_name.clone(),
                    pit_base_source: disp.pit_base_name.clone(),
                    topo_layers: Vec::new(),
                    pit_base_layers: Vec::new(),
                    topo_from_3dface: false,
                    pit_base_from_3dface: false,
                    seams: seams_cfg,
                    boundary_source,
                    boundary_selection,
                    per_boundary,
                },
            },
            rows,
            total,
            elapsed_ms: disp.elapsed_ms,
        })
    }

    fn build_overdig_report(&self) -> Result<OverdigReport, AppError> {
        let disp = self.volume.last_overdig.as_ref().ok_or_else(|| {
            AppError::InvalidParameter(
                "compute Overdig/Underdig first before exporting".to_string(),
            )
        })?;
        let (boundary_source, boundary_selection, per_boundary) =
            self.volume_boundary_meta_for_config(&self.volume.overdig_boundaries);
        let rows: Vec<OverdigRowReport> = disp
            .rows
            .iter()
            .map(|r| OverdigRowReport::from_result(&r.name, r.result))
            .collect();
        let total = OverdigRowReport::from_result("TOTAL", disp.result);
        Ok(OverdigReport {
            recipe: OverdigRecipe {
                computed_at_unix: current_unix_timestamp(),
                config: OverdigConfig {
                    actual_source: disp.actual_name.clone(),
                    design_source: disp.design_name.clone(),
                    tolerance_m: disp.result.tolerance_m,
                    boundary_source,
                    boundary_selection,
                    per_boundary,
                    grid_check_cell_size: None,
                },
            },
            rows,
            total,
            grid_sanity: None,
            elapsed_ms: disp.elapsed_ms,
        })
    }

    /// Export the currently active Volume / Multi-Seam SR / Overdig report synchronously to CSV.
    pub fn export_volume_report_csv(&self, path: &Path) -> Result<(), AppError> {
        let units = self.project_settings.units.sanitized();
        let export = self.project_settings.export.sanitized();
        match self.volume.active_tab {
            VolumeCalcTab::CutFill | VolumeCalcTab::PlanReview => {
                let report = self.build_cut_fill_report()?;
                write_volume_report_csv_with_options(path, &report, &units, &export)?;
            }
            VolumeCalcTab::MultiSeamSr => {
                let report = self.build_multi_seam_sr_report()?;
                write_multi_seam_sr_csv_with_options(path, &report, &units, &export)?;
            }
            VolumeCalcTab::Overdig => {
                let report = self.build_overdig_report()?;
                write_overdig_report_csv_with_options(path, &report, &units, &export)?;
            }
        }
        Ok(())
    }

    /// Dispatch exporting the last Cut/Fill volume result to CSV via worker.
    pub fn dispatch_export_cut_fill_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let report = self.build_cut_fill_report()?;
        let units = self.project_settings.units.sanitized();
        let export = self.project_settings.export.sanitized();
        let description = "Cut/Fill Volume CSV".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::CutFillCsv {
                    report,
                    units,
                    export,
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting the last Multi-Seam SR result (+ uncovered area) to CSV via worker.
    pub fn dispatch_export_multi_seam_sr_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let report = self.build_multi_seam_sr_report()?;
        let units = self.project_settings.units.sanitized();
        let export = self.project_settings.export.sanitized();
        let description = "Multi-Seam SR CSV".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::MultiSeamSrCsv {
                    report,
                    units,
                    export,
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting the last Overdig/Underdig result to CSV via worker.
    pub fn dispatch_export_overdig_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let report = self.build_overdig_report()?;
        let units = self.project_settings.units.sanitized();
        let export = self.project_settings.export.sanitized();
        let description = "Overdig/Underdig CSV".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::OverdigCsv {
                    report,
                    units,
                    export,
                }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }
}

fn derive_project_name_from_dir(project_dir: &Path) -> Option<String> {
    let raw = project_dir.file_name()?.to_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let stripped = raw
        .strip_suffix(".havex")
        .or_else(|| raw.strip_suffix(".HAVEX"))
        .unwrap_or(raw)
        .trim();
    if stripped.is_empty() {
        Some(raw.to_string())
    } else {
        Some(stripped.to_string())
    }
}

fn normalize_path_key(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canonical.to_string_lossy().replace('\\', "/");
    let trimmed = raw.strip_prefix("//?/").unwrap_or(&raw);
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn classify_path_against_project_root(project_root: &Path, path: &Path) -> AssetOrigin {
    let root_norm =
        std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let path_norm = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    if let Ok(rel) = path_norm.strip_prefix(&root_norm) {
        let rel_str = rel
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        if !rel_str.is_empty() {
            return AssetOrigin::Internal { rel_path: rel_str };
        }
    }

    let root_key = normalize_path_key(project_root);
    let path_key = normalize_path_key(path);
    let prefix = if root_key.ends_with('/') {
        root_key.clone()
    } else {
        format!("{root_key}/")
    };
    if path_key.starts_with(&prefix) {
        let orig_slash = path.to_string_lossy().replace('\\', "/");
        let orig_trimmed = orig_slash.strip_prefix("//?/").unwrap_or(&orig_slash);
        let root_slash = project_root.to_string_lossy().replace('\\', "/");
        let root_trimmed = root_slash.strip_prefix("//?/").unwrap_or(&root_slash);
        let root_len = root_trimmed.trim_end_matches('/').len();
        if orig_trimmed.len() > root_len + 1 {
            let rel_str = orig_trimmed[root_len + 1..]
                .trim_start_matches('/')
                .to_string();
            if !rel_str.is_empty() && !rel_str.contains("..") {
                return AssetOrigin::Internal { rel_path: rel_str };
            }
        }
    }

    let rel_path_hint = compute_relative_path_hint(project_root, path);
    AssetOrigin::External {
        abs_path: path.to_string_lossy().into_owned(),
        rel_path_hint,
        writable_unlocked: false,
    }
}

/// Compute a portable forward-slash relative path hint from `base` to `target` when both
/// share the same root/drive prefix. Returns `None` across different drives or non-absolute paths.
fn compute_relative_path_hint(base: &Path, target: &Path) -> Option<String> {
    use std::path::Component;

    let base_abs = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let target_abs = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());

    let base_comps: Vec<Component<'_>> = base_abs.components().collect();
    let target_comps: Vec<Component<'_>> = target_abs.components().collect();

    if base_comps.is_empty() || target_comps.is_empty() {
        return None;
    }

    // Must share identical Prefix (Windows drive) and RootDir.
    let mut common = 0usize;
    while common < base_comps.len() && common < target_comps.len() {
        let same = match (base_comps[common], target_comps[common]) {
            (Component::Prefix(a), Component::Prefix(b)) => a
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
            (Component::RootDir, Component::RootDir) => true,
            (Component::Normal(a), Component::Normal(b)) => {
                if cfg!(windows) {
                    a.to_string_lossy()
                        .eq_ignore_ascii_case(&b.to_string_lossy())
                } else {
                    a == b
                }
            }
            _ => false,
        };
        if same {
            common += 1;
        } else {
            break;
        }
    }

    // Require at least the drive/root to match.
    if common == 0 {
        return None;
    }
    if matches!(base_comps.first(), Some(Component::Prefix(_))) && common < 2 {
        return None;
    }

    let mut parts: Vec<String> = Vec::new();
    for comp in &base_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for comp in &target_comps[common..] {
        if let Component::Normal(s) = comp {
            parts.push(s.to_string_lossy().into_owned());
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn current_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn current_utc_iso8601() -> String {
    let secs = current_unix_timestamp() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    // Howard Hinnant's civil-from-days algorithm (UTC, proleptic Gregorian).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Liang-Barsky 2D segment vs axis-aligned rectangle intersection test (`[min_x, max_x] x [min_y, max_y]`).
#[allow(clippy::too_many_arguments)]
fn segment_intersects_rect_2d(
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
) -> bool {
    let dx = bx - ax;
    let dy = by - ay;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    let clip = |p: f64, q: f64, t0: &mut f64, t1: &mut f64| -> bool {
        if p.abs() <= 1e-15 {
            return q >= 0.0;
        }
        let r = q / p;
        if p < 0.0 {
            if r > *t1 {
                return false;
            }
            if r > *t0 {
                *t0 = r;
            }
        } else {
            if r < *t0 {
                return false;
            }
            if r < *t1 {
                *t1 = r;
            }
        }
        true
    };

    clip(-dx, ax - min_x, &mut t0, &mut t1)
        && clip(dx, max_x - ax, &mut t0, &mut t1)
        && clip(-dy, ay - min_y, &mut t0, &mut t1)
        && clip(dy, max_y - ay, &mut t0, &mut t1)
}

/// Returns `true` if any vertex or boundary edge of a 2D screen-space polygon touches or
/// intersects the axis-aligned rectangle `[min_x, max_x] x [min_y, max_y]`.
///
/// A rectangle lying strictly inside the polygon interior without touching any boundary edge
/// returns `false`.
fn polygon_crosses_rect_2d(
    ring: &[(f64, f64)],
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
) -> bool {
    if ring.is_empty() {
        return false;
    }
    // 1. Any vertex inside or on the rectangle.
    for &(vx, vy) in ring {
        if vx >= min_x && vx <= max_x && vy >= min_y && vy <= max_y {
            return true;
        }
    }
    // 2. Any polygon edge crosses or touches the rectangle.
    let n = ring.len();
    for i in 0..n {
        let (ax, ay) = ring[i];
        let (bx, by) = ring[(i + 1) % n];
        if segment_intersects_rect_2d(ax, ay, bx, by, min_x, min_y, max_x, max_y) {
            return true;
        }
    }
    false
}

fn cmp_name_asc(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
        .then_with(|| a.cmp(b))
}

fn path_has_ext(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(expected))
}

fn find_hvxgrp_entry<'a>(index: &'a HvxGrpIndex, layer_name: &str) -> Option<&'a HvxGrpLayerEntry> {
    if let Some(exact) = index.layers.iter().find(|l| l.name == layer_name) {
        return Some(exact);
    }
    let needle = layer_name.trim();
    index
        .layers
        .iter()
        .find(|l| l.name.trim().eq_ignore_ascii_case(needle))
}

/// Keep cold lazy-load descriptors in sync when a boundary layer's backing file moves or converts
/// (e.g., adopting a `.dgn` into `group/` auto-converts it to `.hvxgrp`).
fn rebind_boundary_cold_source(
    bnd: &mut BoundaryLayerState,
    new_path: &Path,
    hvxgrp_index: Option<&HvxGrpIndex>,
    dgn_index: Option<&DgnFileIndex>,
) {
    if path_has_ext(new_path, "hvxgrp") {
        let lookup_name = bnd
            .cold_source
            .as_ref()
            .map(|c| c.layer_name.as_str())
            .or_else(|| {
                bnd.hvxgrp_cold_source
                    .as_ref()
                    .map(|h| h.entry.name.as_str())
            })
            .unwrap_or(bnd.name.as_str())
            .to_string();
        bnd.cold_source = None;
        if let Some(idx) = hvxgrp_index {
            if let Some(entry) =
                find_hvxgrp_entry(idx, &lookup_name).or_else(|| find_hvxgrp_entry(idx, &bnd.name))
            {
                bnd.hvxgrp_cold_source = Some(HvxGrpColdSource {
                    path: new_path.to_path_buf(),
                    index: idx.clone(),
                    entry: entry.clone(),
                });
                return;
            }
        }
        if let Some(ref mut hc) = bnd.hvxgrp_cold_source {
            hc.path = new_path.to_path_buf();
        }
    } else if path_has_ext(new_path, "dgn") {
        bnd.hvxgrp_cold_source = None;
        if let Some(idx) = dgn_index {
            let needle = bnd
                .cold_source
                .as_ref()
                .map(|c| c.layer_name.as_str())
                .unwrap_or(bnd.name.as_str())
                .trim();
            if let Some(layer_idx) = idx
                .layers
                .iter()
                .find(|l| l.summary.name.trim().eq_ignore_ascii_case(needle))
            {
                bnd.cold_source = Some(DgnColdSource {
                    path: new_path.to_path_buf(),
                    origin: idx.origin,
                    layer_name: layer_idx.summary.name.clone(),
                    records: layer_idx.records.clone(),
                    summary: layer_idx.summary.clone(),
                    total_record_bytes: layer_idx.total_record_bytes,
                });
                return;
            }
        }
        if let Some(ref mut cold) = bnd.cold_source {
            cold.path = new_path.to_path_buf();
        }
    } else {
        bnd.cold_source = None;
        bnd.hvxgrp_cold_source = None;
    }
}

/// Display name for a surface group backed by a `.hvxsfc` file path.
pub fn surface_group_display_name_from_path(path: &Path) -> String {
    if path_has_ext(path, "hvxsfc") {
        path.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("surface")
            .to_string()
    } else {
        path.file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("surface")
            .to_string()
    }
}

/// Recursively collect `.hvxsfc` files inside a project's `surface/` directory
/// in deterministic sorted order.
fn collect_surface_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| !e.file_type().map(|t| t.is_symlink()).unwrap_or(true))
        .map(|e| e.path())
        .collect();
    paths.sort_by(|a, b| {
        let a_key = a.to_string_lossy().to_ascii_lowercase();
        let b_key = b.to_string_lossy().to_ascii_lowercase();
        a_key.cmp(&b_key).then_with(|| a.cmp(b))
    });
    for p in paths {
        if p.is_dir() {
            collect_surface_files_recursive(&p, out);
        } else if p.is_file() && path_has_ext(&p, "hvxsfc") {
            out.push(p);
        }
    }
}

/// Display name for a CAD group backed by a file path.
/// `.hvxgrp` containers omit the `.hvxgrp` extension in the Layer Tree;
/// other formats (e.g. `.dgn`) keep their filename until converted/adopted to `.hvxgrp`.
pub fn group_display_name_from_path(path: &Path) -> String {
    if path_has_ext(path, "hvxgrp") {
        path.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("group")
            .to_string()
    } else {
        path.file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("group")
            .to_string()
    }
}

/// Recursively collect `.hvxgrp` and `.dgn` files inside a project's `group/` directory
/// in deterministic sorted order.
fn collect_group_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| !e.file_type().map(|t| t.is_symlink()).unwrap_or(true))
        .map(|e| e.path())
        .collect();
    paths.sort_by(|a, b| {
        let a_key = a.to_string_lossy().to_ascii_lowercase();
        let b_key = b.to_string_lossy().to_ascii_lowercase();
        a_key.cmp(&b_key).then_with(|| a.cmp(b))
    });
    for p in paths {
        if p.is_dir() {
            collect_group_files_recursive(&p, out);
        } else if p.is_file() && (path_has_ext(&p, "hvxgrp") || path_has_ext(&p, "dgn")) {
            out.push(p);
        }
    }
}

/// Format an `[f32; 4]` RGBA color as uppercase `#RRGGBB` hex.
pub fn rgba_to_hex(rgba: [f32; 4]) -> String {
    let r = (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Parse a `#RRGGBB` hex string into `[u8; 3]` sRGB (falling back to dark slate on invalid input).
pub fn hex_to_srgb_u8(hex: &str) -> [u8; 3] {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    [0x11, 0x18, 0x27]
}

fn record_havvr_export_seq(
    slot: &mut Option<(String, u32)>,
    prefix: &str,
    exported_path: &std::path::Path,
) {
    let today = havex_io::havvr_today_yymmdd();
    if let Some((yymmdd, seq)) = havex_io::parse_havvr_package_date_seq(prefix, exported_path) {
        if yymmdd == today {
            let prev = slot
                .as_ref()
                .filter(|(d, _)| d == &today)
                .map_or(0, |(_, s)| *s);
            *slot = Some((today, prev.max(seq.saturating_add(1))));
            return;
        }
    }
    let next = match slot.as_ref() {
        Some((d, s)) if d == &today => s.saturating_add(1),
        _ => 1,
    };
    *slot = Some((today, next));
}

fn dedup_layer_name_in_group(existing_names: &[String], base_name: &str) -> String {
    if !existing_names
        .iter()
        .any(|n| n.eq_ignore_ascii_case(base_name))
    {
        return base_name.to_string();
    }
    for suffix in 2u32..100_000 {
        let candidate = format!("{base_name}_{suffix}");
        if !existing_names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    format!("{base_name}_copy")
}

/// Validate a CAD or Surface group name so it is safe both as a UI label and as a filename
/// stem inside `group/` or `surface/` (rejects path separators, `..`, and Windows illegal chars).
fn validate_group_name(name: &str) -> Result<String, AppError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidParameter(
            "group name cannot be empty".to_string(),
        ));
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return Err(AppError::InvalidParameter(format!(
            "group name '{trimmed}' cannot contain '..'"
        )));
    }
    if trimmed.chars().any(|c| {
        matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
    }) {
        return Err(AppError::InvalidParameter(format!(
            "group name '{trimmed}' contains invalid path/filename characters"
        )));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod ribbon_view_tests {
    use super::*;

    #[test]
    fn camera_bookmarks_crud_and_hvxview_roundtrip() -> Result<(), AppError> {
        let mut state = AppState::new();
        state
            .camera
            .set_project_origin([542_000.0, 9_876_000.0, 100.0])?;
        state
            .camera
            .set_target_world([542_345.5, 9_876_789.25, 112.0])?;
        state.camera.distance = 420.0;
        state.set_camera_orientation(ViewOrientation::Ne);
        state.set_viewport_projection(ViewportProjection::Orthographic);

        assert!(state.save_camera_bookmark("Pit NE Ortho"));
        assert_eq!(state.project_settings.camera_bookmarks.len(), 1);

        // Move camera elsewhere, then restore bookmark.
        state.set_camera_orientation(ViewOrientation::Top);
        state.camera.distance = 900.0;
        state.set_viewport_projection(ViewportProjection::Perspective);
        state.apply_camera_bookmark(0)?;

        let restored = state.camera.target_world();
        assert!((restored.x - 542_345.5).abs() < 1e-9);
        assert!((restored.y - 9_876_789.25).abs() < 1e-9);
        assert!((restored.z - 112.0).abs() < 1e-9);
        assert!((state.camera.distance - 420.0).abs() < 1e-9);
        assert_eq!(
            state.project_settings.viewport_projection,
            ViewportProjection::Orthographic
        );

        // Export & re-import .hvxview into a fresh AppState.
        let path =
            std::env::temp_dir().join(format!("havex_app_bookmark_{}.hvxview", std::process::id()));
        assert_eq!(state.export_camera_bookmarks_hvxview(&path)?, 1);

        let mut other = AppState::new();
        assert_eq!(other.import_camera_bookmarks_hvxview(&path)?, 1);
        assert_eq!(other.project_settings.camera_bookmarks.len(), 1);
        assert_eq!(
            other.project_settings.camera_bookmarks[0].name,
            "Pit NE Ortho"
        );

        assert!(other.delete_camera_bookmark(0));
        assert!(other.project_settings.camera_bookmarks.is_empty());

        let _ = std::fs::remove_file(&path);
        Ok(())
    }
}
