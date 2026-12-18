use crate::worker::{
    aggregate_cut_fill_rows, aggregate_multi_seam_rows, aggregate_overdig_rows,
    detect_boundary_overlaps, load_raw_file, split_raw_data_by_layer, ActiveJobStatus,
    CadLayerPayload, CutFillRowResult, ExportJobKind, JobOutcome, JobRequest, JobResult,
    MultiSeamRowResult, NamedBoundaryInput, OverdigRowResult, OwnedSeamSectionInput,
    OwnedSeamSrInput, OwnedSurfaceSectionInput, WorkerManager,
};
use havex_domain::{
    BoundarySelection, CrsInfo, LayerAuditRecipe, LayerKind, LayerMeta, MultiSeamConfig,
    MultiSeamSrBlockReport, MultiSeamSrRecipe, MultiSeamSrReport, OverdigConfig, OverdigRecipe,
    OverdigReport, OverdigRowReport, Project, SanitizeConfig, SanitizeRecipe, SeamSpec,
    SectionLineConfig, VolumeConfig, VolumeRecipe, VolumeReport, VolumeRowReport,
};
use havex_geom::{
    build_cdt, clip_tin_to_boundaries, compute_multi_seam_sr, compute_overdig_underdig,
    compute_tin_volume, extract_contours, filter_max_edge_length_scoped, pick_boundary_nearest_2d,
    pick_vertical, raycast_nearest_multi, slice_multi_seam_section, slice_surface_with_bvh, Aabb3,
    BatchSectionConfig, BatchSectionItem, BoundaryFeature, ContourOptions, EdgeLengthMode,
    EdgeTrimScope, FlatBvh, GeomError, LocalFrame, MultiSeamGeomResult, MultiSeamSectionResult,
    OverdigGeomResult, SeamInput, SeamSectionSpec, SectionPolyline, SurfaceSectionProfile,
    TextAnnotation, TinMesh, TinVolumeResult, Vec2, Vec3,
};
use havex_io::{
    compute_file_sha256, extract_boundary_features_with_mode, index_dgn_file, inspect_dgn_file,
    lineweight_mm_to_px, read_dgn_file, read_dgn_layer_from_index, sanitize_raw_data,
    BoundaryHoleMode, ContourDxfMode, DgnFileSummary, DgnLayerIndex, DgnLayerSummary,
    DgnReadOptions, DgnRecordSlice, DiagnosticReport, HvxGeometry, IoError, LineTypePattern,
    ProjectBundle, RawImportData, SectionDxfMode, SectionDxfOptions, Severity as DiagSeverity,
};
use havex_render::{
    build_boundary_lines, build_breakline_lines, build_contour_lines, build_spatial_chunks,
    build_wireframe_lines, compute_project_origin, Camera64, ChunkBuildOptions, ColorMode,
    FrameRenderStats, LineGeometry, LineKind, LineLayerManager, LineStyle, MeshLayerManager,
    PointGeometry, PointLayerManager, RenderError, ShadingMode, DEFAULT_LINE_WIDTH_PX,
    MIN_CAMERA_DISTANCE,
};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// Internal layer ID used in `LineLayerManager` for the 3D measurement overlay segment.
pub const MEASURE_OVERLAY_ID: &str = "__havex_measure_3d__";

/// Internal layer ID used in `LineLayerManager` for the 3D cross-section cut line overlay.
pub const SECTION_LINE_OVERLAY_ID: &str = "__havex_section_line__";

/// Internal layer ID used in `LineLayerManager` for the focused diagnostic issue 3D crosshair.
pub const ISSUE_MARKER_OVERLAY_ID: &str = "__havex_issue_marker__";

/// When importing more than this many `.dgn` layers at once, keep them Cold (`visible = false`,
/// `raw_data = None`) until toggled visible to minimize RAM usage.
pub const DGN_AUTO_COLD_LAYER_THRESHOLD: usize = 5;

/// Default RAM budget (48 MB) for keeping recently hidden Cold-backed CAD layers Warm for fast
/// re-toggle before evicting the oldest unpinned layers back to Cold.
pub const DEFAULT_CAD_WARM_CACHE_BUDGET_BYTES: usize = 48 * 1024 * 1024;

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
    PickBoundary {
        target_surface_id: String,
        boundary_layer_id: Option<String>,
        selected_feature_ids: Vec<u32>,
    },
    PickVolumeBoundary {
        tab: VolumeCalcTab,
        selected: Vec<(String, u32)>,
    },
    DrawSectionLine,
    DrawSectionPolyline,
    ZoomWindow,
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

/// Manually selected boundary polygon entry for per-polygon volume calculations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeBoundaryEntry {
    pub boundary_layer_id: String,
    pub feature_id: u32,
    /// User-editable display name for this polygon in results and CSV exports.
    pub name: String,
}

/// Manual boundary polygon list for a volume calculation tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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

/// State for the Volume / Multi-Seam SR / Overdig panel (`panels/volume_panel.rs`).
#[derive(Debug, Clone)]
pub struct VolumePanelState {
    pub active_tab: VolumeCalcTab,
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
}

impl VolumePanelState {
    pub fn boundaries_for_tab(&self, tab: VolumeCalcTab) -> &VolumeBoundaryConfig {
        match tab {
            VolumeCalcTab::CutFill => &self.cut_fill_boundaries,
            VolumeCalcTab::MultiSeamSr => &self.sr_boundaries,
            VolumeCalcTab::Overdig => &self.overdig_boundaries,
        }
    }

    pub fn boundaries_for_tab_mut(&mut self, tab: VolumeCalcTab) -> &mut VolumeBoundaryConfig {
        match tab {
            VolumeCalcTab::CutFill => &mut self.cut_fill_boundaries,
            VolumeCalcTab::MultiSeamSr => &mut self.sr_boundaries,
            VolumeCalcTab::Overdig => &mut self.overdig_boundaries,
        }
    }
}

impl Default for VolumePanelState {
    fn default() -> Self {
        Self {
            active_tab: VolumeCalcTab::CutFill,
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
    /// Compute exact 3D distance, 2D distance, `delta_z`, and slope using `LocalFrame` `f64`.
    pub fn compute(p1: Vec3, p2: Vec3) -> Self {
        let frame = LocalFrame::new(p1);
        let d = frame.to_local(p2);
        let distance_2d = d.x.hypot(d.y);
        let delta_z = d.z;
        let distance_3d = distance_2d.hypot(delta_z);
        let slope_deg = if distance_3d <= 1e-15 {
            0.0
        } else {
            delta_z.abs().atan2(distance_2d).to_degrees()
        };
        let slope_percent = if distance_2d > 1e-12 {
            Some((delta_z / distance_2d) * 100.0)
        } else {
            None
        };

        Self {
            p1,
            p2,
            distance_3d,
            distance_2d,
            delta_z,
            slope_deg,
            slope_percent,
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

/// State for a single TIN surface layer loaded into the viewport.
pub struct SurfaceLayerState {
    pub id: String,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub source_layer_name: Option<String>,
    /// Parent group label shown 1 level below `Surfaces` in the Layer Tree.
    pub group_name: Option<String>,
    pub base_tin: Arc<TinMesh>,
    pub base_bvh: Arc<FlatBvh>,
    pub trimmed_tin: Option<Arc<TinMesh>>,
    pub trimmed_bvh: Option<Arc<FlatBvh>>,
    pub cropped_tin: Option<Arc<TinMesh>>,
    pub cropped_bvh: Option<Arc<FlatBvh>>,
    pub active_area_2d_m2: f64,
    pub visible: bool,
    /// Temporary viewport display toggle from the Display tab (lamp icon), independent of Layer Tree `visible`.
    pub display_visible: bool,
    pub show_mesh: bool,
    pub show_wireframe: bool,
    pub show_breaklines: bool,
    pub show_contours: bool,
    pub show_texts: bool,
    pub show_annotations: bool,
    pub texts: Vec<TextAnnotation>,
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
    pub max_edge_enabled: bool,
    pub max_edge_length_m: f64,
    pub max_edge_preserve_breaklines: bool,
    pub max_edge_boundary_only: bool,
    pub crop_enabled: bool,
    pub crop_boundary_layer_id: Option<String>,
    pub own_boundary_layer_id: Option<String>,
    pub crop_selection: BoundarySelection,
    pub diagnostics_warnings: usize,
    pub diagnostics_hard_warnings: usize,
    pub audit_recipe: Option<LayerAuditRecipe>,
}

impl SurfaceLayerState {
    /// Currently displayed TIN (cropped when `crop_enabled`, else edge-trimmed when
    /// `max_edge_enabled`, else base TIN).
    #[inline]
    pub fn active_tin(&self) -> &TinMesh {
        if self.crop_enabled {
            if let Some(ref cropped) = self.cropped_tin {
                return cropped.as_ref();
            }
        }
        if self.max_edge_enabled {
            if let Some(ref trimmed) = self.trimmed_tin {
                return trimmed.as_ref();
            }
        }
        self.base_tin.as_ref()
    }

    /// Cheap zero-copy shared handle to [`Self::active_tin`] for background workers.
    #[inline]
    pub fn active_tin_arc(&self) -> Arc<TinMesh> {
        if self.crop_enabled {
            if let Some(ref cropped) = self.cropped_tin {
                return Arc::clone(cropped);
            }
        }
        if self.max_edge_enabled {
            if let Some(ref trimmed) = self.trimmed_tin {
                return Arc::clone(trimmed);
            }
        }
        Arc::clone(&self.base_tin)
    }

    /// BVH matching [`Self::active_tin`].
    #[inline]
    pub fn active_bvh(&self) -> &FlatBvh {
        if self.crop_enabled {
            if let Some(ref cropped_bvh) = self.cropped_bvh {
                return cropped_bvh.as_ref();
            }
        }
        if self.max_edge_enabled {
            if let Some(ref trimmed_bvh) = self.trimmed_bvh {
                return trimmed_bvh.as_ref();
            }
        }
        self.base_bvh.as_ref()
    }

    /// Cheap zero-copy shared handle to [`Self::active_bvh`] for background workers.
    #[inline]
    pub fn active_bvh_arc(&self) -> Arc<FlatBvh> {
        if self.crop_enabled {
            if let Some(ref cropped_bvh) = self.cropped_bvh {
                return Arc::clone(cropped_bvh);
            }
        }
        if self.max_edge_enabled {
            if let Some(ref trimmed_bvh) = self.trimmed_bvh {
                return Arc::clone(trimmed_bvh);
            }
        }
        Arc::clone(&self.base_bvh)
    }

    /// Resolve the `havex_render::ColorMode` corresponding to this layer's current UI selection.
    pub fn resolved_color_mode(&self) -> ColorMode {
        match self.color_choice {
            SurfaceColorChoice::Solid => ColorMode::Solid(self.solid_color),
            SurfaceColorChoice::Hypsometric => {
                let aabb = self.active_tin().aabb;
                ColorMode::HypsometricElevation {
                    z_min: aabb.min.z,
                    z_max: aabb.max.z,
                }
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

/// Active selection in the Layer Tree panel, driving the bottom Properties inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectedTreeItem {
    CadFile(String),
    CadLayer(String),
    SurfaceGroup(String),
    Surface(String),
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
}

impl SurfaceLayerState {
    /// Returns `true` when this surface is both checked in Layer Tree and lamp-enabled in Display.
    #[inline]
    pub fn is_displayed(&self) -> bool {
        self.visible && self.display_visible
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

    pub fn plain_text_count(&self) -> usize {
        self.texts.iter().filter(|t| !t.is_annotation()).count()
    }

    pub fn annotation_count(&self) -> usize {
        self.texts.iter().filter(|t| t.is_annotation()).count()
    }
}

impl BoundaryLayerState {
    /// Returns `true` when this CAD layer is both checked in Layer Tree and lamp-enabled in Display.
    #[inline]
    pub fn is_displayed(&self) -> bool {
        self.visible && self.display_visible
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
        self.raw_data.is_none() && self.cold_source.is_some()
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
        "empty".to_string()
    }

    pub fn plain_text_count(&self) -> usize {
        self.texts.iter().filter(|t| !t.is_annotation()).count()
    }

    pub fn annotation_count(&self) -> usize {
        self.texts.iter().filter(|t| t.is_annotation()).count()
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

fn build_cad_layer_lines(bnd: &BoundaryLayerState, origin: [f64; 3]) -> LineGeometry {
    let Some(ref raw) = bnd.raw_data else {
        return build_boundary_lines(&bnd.features, origin, bnd.elevation_z, bnd.color);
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
        let ent = if bnd.use_entity_styles {
            raw.polyline_styles
                .get(poly_idx)
                .and_then(|opt| opt.as_ref())
        } else {
            None
        };
        let color = ent.and_then(|e| e.color).unwrap_or(bnd.color);
        let width_px = ent
            .and_then(|e| e.lineweight_mm)
            .map(lineweight_mm_to_px)
            .unwrap_or(bnd.line_width_px);
        let scale = ent.and_then(|e| e.linetype_scale).unwrap_or(1.0);
        let dash_pattern = ent.and_then(|e| e.linetype.as_ref()).map_or_else(
            || bnd.linetype.to_gpu_dash_params(scale),
            |lt| lt.to_gpu_dash_params(scale),
        );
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
    if geom.is_empty() && !bnd.features.is_empty() {
        return build_boundary_lines(&bnd.features, origin, bnd.elevation_z, bnd.color);
    }

    geom
}

fn build_cad_layer_points(bnd: &BoundaryLayerState, origin: [f64; 3]) -> PointGeometry {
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
        let pt_color = if bnd.use_entity_styles {
            raw.point_colors
                .get(pt_idx)
                .copied()
                .flatten()
                .unwrap_or(bnd.color)
        } else {
            bnd.color
        };
        geom.push_world_point([pt.x, pt.y, pt.z], origin, pt_color, &mut has_points);
    }
    geom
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
}

/// Modal state for creating or renaming a group in the Layer Tree.
#[derive(Debug, Clone)]
pub struct GroupDialogState {
    pub mode: GroupDialogMode,
    pub input_name: String,
    pub error: Option<String>,
}

/// Modal state for building a TIN surface from a CAD layer (group selection/creation + surface name).
#[derive(Debug, Clone)]
pub struct BuildTinDialogState {
    pub cad_layer_id: String,
    pub source_layer_name: String,
    pub selected_group: String,
    pub create_new_group: bool,
    pub new_group_name: String,
    pub surface_name: String,
    pub error: Option<String>,
}

/// Modal state for choosing or creating a target CAD group when dropping `.dxf` file(s).
#[derive(Debug, Clone)]
pub struct DxfImportGroupDialogState {
    pub paths: Vec<PathBuf>,
    pub selected_group: String,
    pub create_new_group: bool,
    pub new_group_name: String,
    pub error: Option<String>,
}

/// Root application state decoupled from `eframe`/`egui` windowing so all core logic is unit-testable.
pub struct AppState {
    pub project_name: String,
    pub project_dir: Option<PathBuf>,
    pub project_crs: CrsInfo,
    pub project_origin: Option<[f64; 3]>,
    pub camera: Camera64,
    pub surfaces: Vec<SurfaceLayerState>,
    pub boundaries: Vec<BoundaryLayerState>,
    /// Explicit ordered CAD group names (supports empty groups created via `New Group`).
    pub cad_groups: Vec<String>,
    /// Explicit ordered Surface group names (supports empty groups created via `New Group`).
    pub surface_groups: Vec<String>,
    pub selected_tree_item: Option<SelectedTreeItem>,
    /// Active tab at the bottom of the Layer Tree lower pane (`Properties` vs `Display`).
    pub lower_pane_tab: LowerPaneTab,
    /// Ordered layer IDs (surfaces + boundaries) for viewport display order; index `0` is top-most.
    pub display_order: Vec<String>,
    pub mesh_manager: MeshLayerManager,
    pub line_manager: LineLayerManager,
    pub point_manager: PointLayerManager,
    pub interaction_mode: InteractionMode,
    /// Persistent 3D rotation pivot in full `f64` UTM world space (set by `C`, stays fixed during pan).
    pub pivot_world: Option<Vec3>,
    pub show_pivot_axis: bool,
    /// Global master toggle for displaying DXF annotations (`TextKind::Annotation`) in the 3D viewport.
    pub show_annotations: bool,
    pub is_orbiting: bool,
    /// Viewport-local drag start `[x, y]` while dragging a `W` Zoom Window rectangle.
    pub zoom_window_start: Option<[f32; 2]>,
    /// Active Shift+drag (add) / Ctrl+drag (remove) marquee state during polygon picking.
    pub pick_box_drag: Option<PickBoxDrag>,
    pub hover_pick: Option<PickResult>,
    pub last_click_pick: Option<PickResult>,
    pub measure_start: Option<Vec3>,
    pub measure_end: Option<Vec3>,
    pub measure_result: Option<Measure3DResult>,
    pub section: SectionUiState,
    pub batch_section: BatchSectionUiState,
    pub volume: VolumePanelState,
    pub last_import_report: Option<DiagnosticReport>,
    pub diagnostics: DiagnosticsUiState,
    pub dgn_import_modal: Option<DgnImportModalState>,
    pub dxf_import_group_dialog: Option<DxfImportGroupDialogState>,
    pub group_dialog: Option<GroupDialogState>,
    pub build_tin_dialog: Option<BuildTinDialogState>,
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
        });

        Self {
            project_name: "Untitled Havex Project".to_string(),
            project_dir: None,
            project_crs: CrsInfo::default(),
            project_origin: None,
            camera,
            surfaces: Vec::new(),
            boundaries: Vec::new(),
            cad_groups: Vec::new(),
            surface_groups: Vec::new(),
            selected_tree_item: None,
            lower_pane_tab: LowerPaneTab::Properties,
            display_order: Vec::new(),
            mesh_manager: MeshLayerManager::new(),
            line_manager: LineLayerManager::new(),
            point_manager: PointLayerManager::new(),
            interaction_mode: InteractionMode::Navigate,
            pivot_world: None,
            show_pivot_axis: false,
            show_annotations: false,
            is_orbiting: false,
            zoom_window_start: None,
            pick_box_drag: None,
            hover_pick: None,
            last_click_pick: None,
            measure_start: None,
            measure_end: None,
            measure_result: None,
            section: SectionUiState::default(),
            batch_section: BatchSectionUiState::default(),
            volume: VolumePanelState::default(),
            last_import_report: None,
            diagnostics: DiagnosticsUiState::default(),
            dgn_import_modal: None,
            dxf_import_group_dialog: None,
            group_dialog: None,
            build_tin_dialog: None,
            pending_dxf_import_queue: VecDeque::new(),
            worker: WorkerManager::new(),
            active_job: None,
            frame_stats: FrameRenderStats::default(),
            fps: 0.0,
            status_message: "Ready — Import DXF, DGN, CSV, .dat, or Open .havex project."
                .to_string(),
            last_error: None,
            cad_warm_cache_budget_bytes: DEFAULT_CAD_WARM_CACHE_BUDGET_BYTES,
            cad_cache_tick: 0,
            next_layer_seq: 1,
            next_color_idx: 0,
        }
    }

    /// Total number of annotation items (`TextKind::Annotation`) across all loaded layers.
    pub fn total_annotation_count(&self) -> usize {
        self.surfaces
            .iter()
            .map(SurfaceLayerState::annotation_count)
            .sum::<usize>()
            + self
                .boundaries
                .iter()
                .map(BoundaryLayerState::annotation_count)
                .sum::<usize>()
    }

    /// Total number of plain CAD `TEXT` items (`TextKind::Text`) across all loaded layers.
    pub fn total_plain_text_count(&self) -> usize {
        self.surfaces
            .iter()
            .map(SurfaceLayerState::plain_text_count)
            .sum::<usize>()
            + self
                .boundaries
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
            surf.texts = raw.texts;
            surf.show_texts = surf.plain_text_count() > 0;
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
        self.dgn_import_modal = Some(DgnImportModalState {
            path,
            summary,
            selected,
            import_as_boundary,
            target_group,
        });
        self.status_message =
            format!("Loaded .dgn inventory ({count} layer(s)). Select layers to import.");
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
                    surf.texts = raw.texts;
                    surf.show_texts = surf.plain_text_count() > 0;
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
        let group_name = group_override.or_else(|| {
            source_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned)
        });
        let entry = SurfaceLayerState {
            id: id.clone(),
            name: name.into(),
            source_path,
            source_layer_name: None,
            group_name,
            base_tin: Arc::new(tin),
            base_bvh: Arc::new(bvh),
            trimmed_tin: None,
            trimmed_bvh: None,
            cropped_tin: None,
            cropped_bvh: None,
            active_area_2d_m2,
            visible: true,
            display_visible: true,
            show_mesh: true,
            show_wireframe: false,
            show_breaklines: false,
            show_contours: false,
            show_texts: false,
            show_annotations: false,
            texts: Vec::new(),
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
            max_edge_enabled: false,
            max_edge_length_m: 50.0,
            max_edge_preserve_breaklines: true,
            max_edge_boundary_only: true,
            crop_enabled: false,
            crop_boundary_layer_id: None,
            own_boundary_layer_id: None,
            crop_selection: BoundarySelection::None,
            diagnostics_warnings: 0,
            diagnostics_hard_warnings: 0,
            audit_recipe: None,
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
            .map_or(0.0, |s| s.active_tin().aabb.max.z + 0.25);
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
        self.boundaries.push(BoundaryLayerState {
            id: id.clone(),
            name: name.into(),
            source_path,
            file_group_name,
            features,
            raw_data: None,
            cold_source: None,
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
            .map_or(0.0, |s| s.active_tin().aabb.max.z + 0.25);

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

        let bnd = BoundaryLayerState {
            id: id.clone(),
            name: layer_name_str,
            source_path,
            file_group_name: Some(file_group_name.into()),
            features,
            raw_data: Some(raw_data),
            cold_source: None,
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
            .map_or(0.0, |s| s.active_tin().aabb.max.z + 0.25);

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
                self.boundaries.push(BoundaryLayerState {
                    id: id.clone(),
                    name: cold.layer_name.clone(),
                    source_path: Some(path.to_path_buf()),
                    file_group_name: Some(group_name.clone()),
                    features: Vec::new(),
                    raw_data: None,
                    cold_source: Some(cold),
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

        let Some(cold) = self.boundaries[idx].cold_source.clone() else {
            return Ok(false);
        };

        let (mut raw, report) =
            read_dgn_layer_from_index(&cold.path, cold.origin, &cold.layer_name, &cold.records)?;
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
        let texts = std::mem::take(&mut raw.texts);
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
        self.last_import_report = Some(report);
        Ok(true)
    }

    /// Returns `true` if a CAD/boundary layer is actively referenced by cropping, volume
    /// calculations, or picking and therefore must not be evicted to Cold.
    pub fn is_boundary_pinned(&self, boundary_id: &str) -> bool {
        if self.surfaces.iter().any(|s| {
            s.crop_boundary_layer_id.as_deref() == Some(boundary_id)
                || s.own_boundary_layer_id.as_deref() == Some(boundary_id)
        }) {
            return true;
        }
        if self
            .volume
            .cut_fill_boundaries
            .entries
            .iter()
            .chain(self.volume.sr_boundaries.entries.iter())
            .chain(self.volume.overdig_boundaries.entries.iter())
            .any(|e| e.boundary_layer_id == boundary_id)
        {
            return true;
        }
        match &self.interaction_mode {
            InteractionMode::PickBoundary {
                boundary_layer_id, ..
            } => boundary_layer_id.as_deref() == Some(boundary_id),
            InteractionMode::PickVolumeBoundary { selected, .. } => {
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
                    && b.cold_source.is_some()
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
                && bnd.cold_source.is_some()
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

    /// Open the modal dialog to build a TIN surface from a CAD layer, letting the user
    /// choose an existing surface group (or type a new one if none exist) and edit the surface name.
    pub fn open_build_tin_dialog(&mut self, cad_layer_id: &str) -> Result<(), AppError> {
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == cad_layer_id)
            .ok_or_else(|| AppError::LayerNotFound(cad_layer_id.to_string()))?;

        let source_layer_name = bnd.name.clone();
        let cad_group_name = bnd.resolved_file_group();
        let existing_groups: Vec<String> = self
            .ordered_surface_groups()
            .into_iter()
            .map(|(g, _)| g)
            .collect();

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

        self.build_tin_dialog = Some(BuildTinDialogState {
            cad_layer_id: cad_layer_id.to_string(),
            source_layer_name: source_layer_name.clone(),
            selected_group,
            create_new_group,
            new_group_name,
            surface_name: source_layer_name,
            error: None,
        });
        Ok(())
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
        let has_polygons = !self.boundaries[idx].features.is_empty();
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
            if has_polygons {
                surf.own_boundary_layer_id = Some(cad_layer_id.to_string());
                surf.crop_boundary_layer_id = Some(cad_layer_id.to_string());
            }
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

    /// Collect CAD groups (including empty groups) with their member indices in deterministic order.
    pub fn ordered_cad_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = self
            .cad_groups
            .iter()
            .map(|g| (g.clone(), Vec::new()))
            .collect();
        for (idx, bnd) in self.boundaries.iter().enumerate() {
            let gname = bnd.resolved_file_group();
            if let Some((_, indices)) = groups.iter_mut().find(|(g, _)| g == &gname) {
                indices.push(idx);
            } else {
                groups.push((gname, vec![idx]));
            }
        }
        groups
    }

    /// Collect Surface groups (including empty groups) with their member indices in deterministic order.
    pub fn ordered_surface_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = self
            .surface_groups
            .iter()
            .map(|g| (g.clone(), Vec::new()))
            .collect();
        for (idx, surf) in self.surfaces.iter().enumerate() {
            let gname = surf.resolved_group_name();
            if let Some((_, indices)) = groups.iter_mut().find(|(g, _)| g == &gname) {
                indices.push(idx);
            } else {
                groups.push((gname, vec![idx]));
            }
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

    /// Create a new empty CAD group under `CAD Layers`.
    pub fn create_cad_group(&mut self, name: &str) -> Result<String, AppError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidParameter(
                "group name cannot be empty".to_string(),
            ));
        }
        if self
            .ordered_cad_groups()
            .iter()
            .any(|(g, _)| g.eq_ignore_ascii_case(trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "CAD group '{trimmed}' already exists"
            )));
        }
        let created = trimmed.to_string();
        self.cad_groups.push(created.clone());
        self.selected_tree_item = Some(SelectedTreeItem::CadFile(created.clone()));
        self.status_message = format!("Created CAD group '{created}'.");
        self.last_error = None;
        Ok(created)
    }

    /// Rename an existing CAD group and reassign all member layers to the new group name.
    pub fn rename_cad_group(&mut self, old_name: &str, new_name: &str) -> Result<String, AppError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidParameter(
                "group name cannot be empty".to_string(),
            ));
        }
        if old_name == trimmed {
            return Ok(trimmed.to_string());
        }
        let existing = self.ordered_cad_groups();
        if !existing.iter().any(|(g, _)| g == old_name) {
            return Err(AppError::LayerNotFound(old_name.to_string()));
        }
        if existing
            .iter()
            .any(|(g, _)| g != old_name && g.eq_ignore_ascii_case(trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "CAD group '{trimmed}' already exists"
            )));
        }

        let renamed = trimmed.to_string();
        if let Some(slot) = self.cad_groups.iter_mut().find(|g| g.as_str() == old_name) {
            *slot = renamed.clone();
        } else {
            self.cad_groups.push(renamed.clone());
        }
        for bnd in &mut self.boundaries {
            if bnd.resolved_file_group() == old_name {
                bnd.file_group_name = Some(renamed.clone());
            }
        }
        if matches!(
            &self.selected_tree_item,
            Some(SelectedTreeItem::CadFile(g)) if g == old_name
        ) {
            self.selected_tree_item = Some(SelectedTreeItem::CadFile(renamed.clone()));
        }
        self.status_message = format!("Renamed CAD group '{old_name}' to '{renamed}'.");
        self.last_error = None;
        Ok(renamed)
    }

    /// Create a new empty Surface group under `Surfaces`.
    pub fn create_surface_group(&mut self, name: &str) -> Result<String, AppError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidParameter(
                "group name cannot be empty".to_string(),
            ));
        }
        if self
            .ordered_surface_groups()
            .iter()
            .any(|(g, _)| g.eq_ignore_ascii_case(trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "Surface group '{trimmed}' already exists"
            )));
        }
        let created = trimmed.to_string();
        self.surface_groups.push(created.clone());
        self.selected_tree_item = Some(SelectedTreeItem::SurfaceGroup(created.clone()));
        self.status_message = format!("Created surface group '{created}'.");
        self.last_error = None;
        Ok(created)
    }

    /// Rename an existing Surface group and reassign all member surfaces to the new group name.
    pub fn rename_surface_group(
        &mut self,
        old_name: &str,
        new_name: &str,
    ) -> Result<String, AppError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidParameter(
                "group name cannot be empty".to_string(),
            ));
        }
        if old_name == trimmed {
            return Ok(trimmed.to_string());
        }
        let existing = self.ordered_surface_groups();
        if !existing.iter().any(|(g, _)| g == old_name) {
            return Err(AppError::LayerNotFound(old_name.to_string()));
        }
        if existing
            .iter()
            .any(|(g, _)| g != old_name && g.eq_ignore_ascii_case(trimmed))
        {
            return Err(AppError::InvalidParameter(format!(
                "Surface group '{trimmed}' already exists"
            )));
        }

        let renamed = trimmed.to_string();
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
        if matches!(
            &self.selected_tree_item,
            Some(SelectedTreeItem::SurfaceGroup(g)) if g == old_name
        ) {
            self.selected_tree_item = Some(SelectedTreeItem::SurfaceGroup(renamed.clone()));
        }
        self.status_message = format!("Renamed surface group '{old_name}' to '{renamed}'.");
        self.last_error = None;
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
        if matches!(
            &self.selected_tree_item,
            Some(SelectedTreeItem::SurfaceGroup(g)) if g == group_name
        ) {
            self.selected_tree_item = None;
        }
        self.status_message = if removed > 0 {
            format!("Unloaded surface group '{group_name}' ({removed} surface(s)).")
        } else {
            format!("Removed empty surface group '{group_name}'.")
        };
        removed
    }

    /// Unload all CAD layers belonging to a group in Group 1 (`CAD Layers`) and remove the group.
    pub fn unload_cad_file_group(&mut self, file_group_name: &str) -> usize {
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
        if matches!(
            &self.selected_tree_item,
            Some(SelectedTreeItem::CadFile(g)) if g == file_group_name
        ) {
            self.selected_tree_item = None;
        }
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
            return Ok(());
        }
        let geom = build_cad_layer_lines(bnd, origin);
        if geom.is_empty() {
            self.line_manager
                .remove_overlay(&bnd.id, LineKind::Boundary);
        } else {
            self.line_manager
                .upsert_overlay(bnd.id.clone(), LineKind::Boundary, geom, true);
        }
        let pt_geom = build_cad_layer_points(bnd, origin);
        if pt_geom.is_empty() {
            self.point_manager.remove_layer(&bnd.id);
        } else {
            self.point_manager
                .upsert_layer(bnd.id.clone(), pt_geom, true);
        }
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
        if matches!(
            &self.interaction_mode,
            InteractionMode::PickBoundary { target_surface_id, .. } if target_surface_id == &removed.id
        ) {
            self.interaction_mode = InteractionMode::Navigate;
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
        if matches!(
            &self.selected_tree_item,
            Some(SelectedTreeItem::Surface(id)) if id == &removed.id
        ) {
            self.selected_tree_item = None;
        }
        if self.surfaces.is_empty() && self.boundaries.is_empty() {
            self.reset_empty_scene_state();
        }
        self.status_message = format!("Unloaded surface '{}'.", removed.name);
        self.last_error = None;
        Ok(removed.name)
    }

    /// Unload a single imported boundary layer, releasing its GPU overlay and restoring
    /// base TINs on any surface previously cropped by this boundary.
    pub fn unload_boundary(&mut self, layer_id: &str) -> Result<String, AppError> {
        let idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        let removed = self.boundaries.remove(idx);

        self.line_manager.remove_layer_overlays(&removed.id);
        self.point_manager.remove_layer(&removed.id);

        // Restore uncropped base TIN on any surface referencing this boundary.
        let affected_surfaces: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| s.crop_boundary_layer_id.as_deref() == Some(removed.id.as_str()))
            .map(|s| s.id.clone())
            .collect();
        for sid in affected_surfaces {
            let _ = self.apply_surface_crop(&sid, false, None, BoundarySelection::None);
        }
        for surf in &mut self.surfaces {
            if surf.own_boundary_layer_id.as_deref() == Some(removed.id.as_str()) {
                surf.own_boundary_layer_id = None;
            }
        }
        if matches!(
            &self.interaction_mode,
            InteractionMode::PickBoundary {
                boundary_layer_id: Some(bid),
                ..
            } if bid == &removed.id
        ) {
            self.interaction_mode = InteractionMode::Navigate;
        }

        if let InteractionMode::PickVolumeBoundary { selected, .. } = &mut self.interaction_mode {
            selected.retain(|(bid, _)| bid != &removed.id);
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

        if matches!(
            &self.selected_tree_item,
            Some(SelectedTreeItem::CadLayer(id)) if id == &removed.id
        ) {
            self.selected_tree_item = None;
        }
        if self.surfaces.is_empty() && self.boundaries.is_empty() {
            self.reset_empty_scene_state();
        }
        self.status_message = format!("Unloaded CAD layer '{}'.", removed.name);
        self.last_error = None;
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
        self.selected_tree_item = None;
        self.display_order.clear();
        self.mesh_manager = MeshLayerManager::new();
        self.line_manager = LineLayerManager::new();
        self.point_manager = PointLayerManager::new();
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

    /// Set the 3D orbit pivot to an exact `f64` world point and center the camera on it.
    pub fn set_pivot_center_world(&mut self, world: Vec3) {
        self.set_pivot_center_world_with_kind(world, "point");
    }

    fn set_pivot_center_world_with_kind(&mut self, world: Vec3, snap_kind: &str) {
        if !world.is_finite() {
            return;
        }
        let was_unset = self.pivot_world.is_none();
        self.pivot_world = Some(world);
        let origin = self.camera.project_origin;
        self.camera.target_rtc = glam::DVec3::new(
            world.x - origin[0],
            world.y - origin[1],
            world.z - origin[2],
        );
        if was_unset {
            self.show_pivot_axis = true;
        }
        self.status_message = format!(
            "Centre pivot ({snap_kind}): E={:.3} m, N={:.3} m, Z={:.3} m",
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
        let eye_world = self.camera.eye_world();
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
            let eye_dist = w.distance_3d(eye_world);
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
            for &[x, y, z] in &surf.active_tin().vertices {
                consider_vertex(Vec3::new(x, y, z), false);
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
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let idx = self
            .surfaces
            .iter()
            .position(|s| s.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;

        // 1. Check whether OverdigDeviation needs per-vertex deviation recomputation.
        let needs_overdig_rebuild = self.surfaces[idx].color_choice
            == SurfaceColorChoice::OverdigDeviation
            && self.surfaces[idx].overdig_design_layer_id
                != self.surfaces[idx].overdig_computed_for;

        if needs_overdig_rebuild {
            let design_id = self.surfaces[idx].overdig_design_layer_id.clone();
            let deviations: Option<Vec<f64>> = if let Some(ref did) = design_id {
                if let Some(design_idx) = self.surfaces.iter().position(|s| s.id == *did) {
                    let actual_tin = self.surfaces[idx].active_tin();
                    let design_tin = self.surfaces[design_idx].active_tin();
                    let design_bvh = self.surfaces[design_idx].active_bvh();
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
            };

            let surf = &mut self.surfaces[idx];
            let displayed = surf.is_displayed();
            let chunks = build_spatial_chunks(
                surf.active_tin(),
                deviations.as_deref(),
                &ChunkBuildOptions::new(origin),
            )?;
            let color_mode = surf.resolved_color_mode();
            self.mesh_manager.upsert_layer(
                surf.id.clone(),
                chunks,
                origin[2],
                displayed && surf.show_mesh,
                color_mode,
                surf.shading_mode,
            );
            surf.overdig_computed_for = design_id;
        } else {
            let surf = &self.surfaces[idx];
            self.mesh_manager
                .set_visibility(&surf.id, surf.is_displayed() && surf.show_mesh)?;
            self.mesh_manager
                .set_style(&surf.id, surf.resolved_color_mode(), surf.shading_mode)?;
        }

        // 2. Sync independent line overlays (never touches mesh_manager.mesh_dirty).
        let surf = &mut self.surfaces[idx];
        let displayed = surf.is_displayed();
        let wf_visible = displayed && surf.show_wireframe;
        if wf_visible
            && (!surf.wireframe_built
                || !self
                    .line_manager
                    .has_renderable_overlay(&surf.id, LineKind::Wireframe))
        {
            let geom = build_wireframe_lines(surf.active_tin(), origin, surf.wireframe_color);
            self.line_manager
                .upsert_overlay(surf.id.clone(), LineKind::Wireframe, geom, true);
            surf.wireframe_built = true;
        } else if surf.wireframe_built {
            let _ = self
                .line_manager
                .set_visibility(&surf.id, LineKind::Wireframe, wf_visible);
        }

        let bl_visible = displayed && surf.show_breaklines;
        if bl_visible
            && (!surf.breaklines_built
                || !self
                    .line_manager
                    .has_renderable_overlay(&surf.id, LineKind::Breaklines))
        {
            let geom = build_breakline_lines(surf.active_tin(), origin, surf.breakline_color);
            self.line_manager
                .upsert_overlay(surf.id.clone(), LineKind::Breaklines, geom, true);
            surf.breaklines_built = true;
        } else if surf.breaklines_built {
            let _ = self
                .line_manager
                .set_visibility(&surf.id, LineKind::Breaklines, bl_visible);
        }

        let ct_visible = displayed && surf.show_contours;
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
                let contours = extract_contours(surf.active_tin(), &opts)?;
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
                let geom = build_cad_layer_lines(&self.boundaries[idx], origin);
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
                let pt_geom = build_cad_layer_points(&self.boundaries[idx], origin);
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
        } else {
            // Drop GPU + CPU line & point overlays immediately when hidden so hidden layers cost 0 bytes.
            self.line_manager
                .remove_overlay(boundary_id, LineKind::Boundary);
            self.point_manager.remove_layer(boundary_id);
            self.enforce_cad_warm_cache_budget();
        }
        self.sync_display_order();
        Ok(())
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

    /// Apply or disable non-destructive max-edge-length trimming on a surface layer,
    /// composing cleanly with any active Crop to Boundary.
    pub fn apply_surface_edge_filter(
        &mut self,
        surface_id: &str,
        enabled: bool,
        max_edge_length_m: f64,
        preserve_breaklines: bool,
        boundary_only: bool,
    ) -> Result<(), AppError> {
        let s_idx = self
            .surfaces
            .iter()
            .position(|s| s.id == surface_id)
            .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;

        let new_trimmed = if enabled {
            let scope = if boundary_only {
                EdgeTrimScope::BoundaryPeel
            } else {
                EdgeTrimScope::AllTriangles
            };
            let trimmed = filter_max_edge_length_scoped(
                &self.surfaces[s_idx].base_tin,
                max_edge_length_m,
                EdgeLengthMode::Plan2D,
                preserve_breaklines,
                scope,
            )?;
            let trimmed_bvh = FlatBvh::build(&trimmed);
            Some((trimmed, trimmed_bvh))
        } else {
            None
        };

        let surf = &mut self.surfaces[s_idx];
        surf.max_edge_enabled = enabled;
        surf.max_edge_length_m = max_edge_length_m;
        surf.max_edge_preserve_breaklines = preserve_breaklines;
        surf.max_edge_boundary_only = boundary_only;
        if let Some((tin, bvh)) = new_trimmed {
            surf.trimmed_tin = Some(Arc::new(tin));
            surf.trimmed_bvh = Some(Arc::new(bvh));
        } else {
            surf.trimmed_tin = None;
            surf.trimmed_bvh = None;
        }

        let crop_enabled = surf.crop_enabled;
        let crop_bid = surf.crop_boundary_layer_id.clone();
        let crop_sel = surf.crop_selection.clone();
        self.apply_surface_crop(surface_id, crop_enabled, crop_bid, crop_sel)
    }

    /// Apply or disable non-destructive Crop to Boundary on a surface layer using `BoundarySelection`.
    pub fn apply_surface_crop(
        &mut self,
        surface_id: &str,
        enabled: bool,
        boundary_layer_id: Option<String>,
        selection: BoundarySelection,
    ) -> Result<(), AppError> {
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let s_idx = self
            .surfaces
            .iter()
            .position(|s| s.id == surface_id)
            .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;

        let polygons = if enabled {
            if let Some(ref bid) = boundary_layer_id {
                let bnd = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == *bid)
                    .ok_or_else(|| AppError::LayerNotFound(bid.clone()))?;
                let selected: Vec<_> = match &selection {
                    BoundarySelection::None => Vec::new(),
                    BoundarySelection::AllInLayer { .. } => {
                        bnd.features.iter().map(|f| f.polygon.clone()).collect()
                    }
                    BoundarySelection::SelectedFeatures { feature_ids, .. } => bnd
                        .features
                        .iter()
                        .filter(|f| feature_ids.contains(&f.id))
                        .map(|f| f.polygon.clone())
                        .collect(),
                };
                selected
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        let surf = &mut self.surfaces[s_idx];
        surf.crop_enabled = enabled;
        surf.crop_boundary_layer_id = boundary_layer_id;
        surf.crop_selection = selection;

        if enabled && !polygons.is_empty() {
            let (src_tin, src_bvh) = if surf.max_edge_enabled {
                match (&surf.trimmed_tin, &surf.trimmed_bvh) {
                    (Some(t), Some(b)) => (t.as_ref(), b.as_ref()),
                    _ => (surf.base_tin.as_ref(), surf.base_bvh.as_ref()),
                }
            } else {
                (surf.base_tin.as_ref(), surf.base_bvh.as_ref())
            };
            let clipped = clip_tin_to_boundaries(src_tin, src_bvh, &polygons, 1e-10)?;
            let clipped_bvh = FlatBvh::build(&clipped);
            surf.cropped_tin = Some(Arc::new(clipped));
            surf.cropped_bvh = Some(Arc::new(clipped_bvh));
        } else {
            surf.cropped_tin = None;
            surf.cropped_bvh = None;
        }

        // Rebuild mesh chunks and invalidate cached line overlays for this surface only.
        surf.active_area_2d_m2 = surf.active_tin().area_2d();
        surf.wireframe_built = false;
        surf.breaklines_built = false;
        surf.contours_built_for = None;
        surf.overdig_computed_for = None;

        let chunks =
            build_spatial_chunks(surf.active_tin(), None, &ChunkBuildOptions::new(origin))?;
        self.mesh_manager.upsert_layer(
            surf.id.clone(),
            chunks,
            origin[2],
            surf.visible && surf.show_mesh,
            surf.resolved_color_mode(),
            surf.shading_mode,
        );
        self.line_manager.remove_layer_overlays(&surf.id);
        let id = surf.id.clone();
        self.sync_surface_layer(&id)
    }

    /// Extract closed polygons embedded in a surface's own source file on demand, link them as a
    /// boundary layer, and immediately apply an `AllInLayer` crop (user can then switch to `Pick`
    /// to select specific polygons).
    pub fn extract_own_polygons_for_surface(
        &mut self,
        surface_id: &str,
    ) -> Result<String, AppError> {
        let s_idx = self
            .surfaces
            .iter()
            .position(|s| s.id == surface_id)
            .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;

        // Reuse existing extracted own-polygons boundary layer if still loaded.
        if let Some(existing_bid) = self.surfaces[s_idx].own_boundary_layer_id.clone() {
            if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == existing_bid) {
                bnd.visible = true;
                let bid = bnd.id.clone();
                let count = bnd.features.len();
                self.sync_boundary_layer(&bid)?;
                self.apply_surface_crop(
                    surface_id,
                    true,
                    Some(bid.clone()),
                    BoundarySelection::AllInLayer {
                        layer_id: bid.clone(),
                    },
                )?;
                self.status_message = format!(
                    "Cropped surface using {count} own polygon(s). Use 'All' or 'Pick' (+ Enter) to customize."
                );
                return Ok(bid);
            }
        }

        let source_path = self.surfaces[s_idx].source_path.clone().ok_or_else(|| {
            AppError::InvalidParameter(
                "surface has no source file path to extract polygons from".to_string(),
            )
        })?;
        let surf_name = self.surfaces[s_idx].name.clone();
        let source_layer_name = self.surfaces[s_idx].source_layer_name.clone();

        let (raw, _report) =
            crate::worker::load_raw_file_layer(&source_path, source_layer_name.as_deref())?;
        let features =
            extract_boundary_features_with_mode(&raw, None, 0.001, BoundaryHoleMode::Independent)?;
        if features.is_empty() {
            return Err(AppError::NoBoundariesInFile(
                source_path.display().to_string(),
            ));
        }

        let count = features.len();
        let bnd_name = format!("{surf_name} [Polygons]");
        let bid = self.add_boundary_features(bnd_name, features, Some(source_path))?;
        self.surfaces[s_idx].own_boundary_layer_id = Some(bid.clone());

        self.apply_surface_crop(
            surface_id,
            true,
            Some(bid.clone()),
            BoundarySelection::AllInLayer {
                layer_id: bid.clone(),
            },
        )?;
        self.status_message = format!(
            "Extracted {count} own polygon(s) and cropped '{surf_name}'. Click 'Pick' to select specific polygons (+ Enter) or 'All'."
        );
        self.last_error = None;
        Ok(bid)
    }

    /// Enter multi-polygon interactive picking mode for `target_surface_id`.
    /// Clicking polygons toggles them; pressing `Enter` (or [`Self::commit_pick_boundary`]) applies
    /// the crop, and `Esc` (or [`Self::cancel_pick_boundary`]) cancels.
    pub fn begin_pick_boundary_for_surface(
        &mut self,
        target_surface_id: &str,
    ) -> Result<(), AppError> {
        let surf = self
            .surfaces
            .iter()
            .find(|s| s.id == target_surface_id)
            .ok_or_else(|| AppError::LayerNotFound(target_surface_id.to_string()))?;

        let boundary_layer_id = surf
            .crop_boundary_layer_id
            .clone()
            .or_else(|| surf.own_boundary_layer_id.clone())
            .or_else(|| self.boundaries.first().map(|b| b.id.clone()));

        let selected_feature_ids = match (&boundary_layer_id, &surf.crop_selection) {
            (
                Some(bid),
                BoundarySelection::SelectedFeatures {
                    layer_id,
                    feature_ids,
                },
            ) if layer_id == bid => feature_ids.clone(),
            _ => Vec::new(),
        };

        // Ensure the target boundary layer is visible so the user can see and click polygons.
        if let Some(ref bid) = boundary_layer_id {
            if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == *bid) {
                if !bnd.visible {
                    bnd.visible = true;
                    let id = bnd.id.clone();
                    let _ = self.sync_boundary_layer(&id);
                }
            }
        }

        let count = selected_feature_ids.len();
        self.interaction_mode = InteractionMode::PickBoundary {
            target_surface_id: target_surface_id.to_string(),
            boundary_layer_id,
            selected_feature_ids,
        };
        self.status_message = format!(
            "Pick polygons ({count} selected): click polygon(s) to toggle, press Enter to crop, Esc to cancel."
        );
        Ok(())
    }

    /// Toggle a polygon under screen coordinates `(screen_x, screen_y)` while in
    /// [`InteractionMode::PickBoundary`]. Raycasts against the uncropped `base_tin` first, then
    /// falls back to a horizontal plane at the boundary/surface elevation so polygons outside the
    /// currently cropped mesh remain clickable.
    pub fn toggle_pick_boundary_at_screen(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<Option<(String, u32, bool)>, AppError> {
        let (target_surface_id, locked_bnd_id) = match &self.interaction_mode {
            InteractionMode::PickBoundary {
                target_surface_id,
                boundary_layer_id,
                ..
            } => (target_surface_id.clone(), boundary_layer_id.clone()),
            _ => return Ok(None),
        };

        let ray = self
            .camera
            .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;

        // 1. Try exact raycast against the target surface's uncropped base TIN.
        let mut hit_xy: Option<Vec2> = None;
        if let Some(surf) = self.surfaces.iter().find(|s| s.id == target_surface_id) {
            if let Ok(Some(hit)) = havex_geom::raycast_nearest(&surf.base_tin, &surf.base_bvh, ray)
            {
                hit_xy = Some(hit.point.xy());
            }
        }

        // 2. Fallback: intersect ray with horizontal plane at boundary or surface Z.
        if hit_xy.is_none() && ray.direction.z.abs() > 1e-9 {
            let plane_z = locked_bnd_id
                .as_deref()
                .and_then(|bid| self.boundaries.iter().find(|b| b.id == bid))
                .map(|b| b.elevation_z)
                .or_else(|| {
                    self.surfaces
                        .iter()
                        .find(|s| s.id == target_surface_id)
                        .map(|s| s.base_tin.aabb.center().z)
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

        let Some(pt_xy) = hit_xy else {
            return Ok(None);
        };
        self.toggle_pick_boundary_xy(pt_xy)
    }

    /// Toggle the boundary polygon containing 2D UTM point `pt_xy` in active `PickBoundary` mode.
    /// Returns `Some((boundary_layer_id, feature_id, is_now_selected))` when a polygon was hit.
    pub fn toggle_pick_boundary_xy(
        &mut self,
        pt_xy: Vec2,
    ) -> Result<Option<(String, u32, bool)>, AppError> {
        let locked_bnd_id = match &self.interaction_mode {
            InteractionMode::PickBoundary {
                boundary_layer_id, ..
            } => boundary_layer_id.clone(),
            _ => return Ok(None),
        };

        let mut found: Option<(String, u32)> = None;
        if let Some(ref bid) = locked_bnd_id {
            if let Some(bnd) = self.boundaries.iter().find(|b| b.id == *bid) {
                if let Some(feat_id) = pick_boundary_nearest_2d(&bnd.features, pt_xy) {
                    found = Some((bnd.id.clone(), feat_id));
                }
            }
        }
        if found.is_none() {
            for bnd in &self.boundaries {
                if !bnd.visible {
                    continue;
                }
                if let Some(feat_id) = pick_boundary_nearest_2d(&bnd.features, pt_xy) {
                    found = Some((bnd.id.clone(), feat_id));
                    break;
                }
            }
        }

        let Some((bnd_id, feat_id)) = found else {
            return Ok(None);
        };

        let mut is_selected = false;
        let mut count = 0usize;
        if let InteractionMode::PickBoundary {
            boundary_layer_id,
            selected_feature_ids,
            ..
        } = &mut self.interaction_mode
        {
            if boundary_layer_id.as_deref() != Some(bnd_id.as_str()) {
                *boundary_layer_id = Some(bnd_id.clone());
                selected_feature_ids.clear();
            }
            if let Some(pos) = selected_feature_ids.iter().position(|&id| id == feat_id) {
                selected_feature_ids.remove(pos);
                is_selected = false;
            } else {
                selected_feature_ids.push(feat_id);
                is_selected = true;
            }
            count = selected_feature_ids.len();
        }

        let verb = if is_selected {
            "Selected"
        } else {
            "Deselected"
        };
        self.status_message = format!(
            "{verb} polygon #{feat_id} ({count} selected) — click more to toggle, press Enter to crop, Esc to cancel."
        );
        Ok(Some((bnd_id, feat_id, is_selected)))
    }

    /// Commit the accumulated polygon selection in [`InteractionMode::PickBoundary`] (`Enter` key).
    /// Returns `Ok(true)` if crop was applied, or `Ok(false)` if no polygons were selected.
    pub fn commit_pick_boundary(&mut self) -> Result<bool, AppError> {
        let (target_surface_id, boundary_layer_id, selected_feature_ids) =
            match &self.interaction_mode {
                InteractionMode::PickBoundary {
                    target_surface_id,
                    boundary_layer_id,
                    selected_feature_ids,
                } => (
                    target_surface_id.clone(),
                    boundary_layer_id.clone(),
                    selected_feature_ids.clone(),
                ),
                _ => return Ok(false),
            };

        if selected_feature_ids.is_empty() {
            self.status_message =
                "No polygons selected. Click at least one polygon, or press Esc to cancel."
                    .to_string();
            return Ok(false);
        }
        let Some(bnd_id) = boundary_layer_id else {
            self.interaction_mode = InteractionMode::Navigate;
            return Ok(false);
        };

        let count = selected_feature_ids.len();
        self.apply_surface_crop(
            &target_surface_id,
            true,
            Some(bnd_id.clone()),
            BoundarySelection::SelectedFeatures {
                layer_id: bnd_id,
                feature_ids: selected_feature_ids,
            },
        )?;
        self.interaction_mode = InteractionMode::Navigate;
        self.status_message = format!("Cropped surface to {count} selected polygon(s).");
        Ok(true)
    }

    /// Cancel [`InteractionMode::PickBoundary`] without modifying the active crop (`Esc` key).
    pub fn cancel_pick_boundary(&mut self) {
        if matches!(self.interaction_mode, InteractionMode::PickBoundary { .. }) {
            self.interaction_mode = InteractionMode::Navigate;
            self.status_message = "Cancelled polygon picking.".to_string();
        }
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
            .map(|e| (e.boundary_layer_id.clone(), e.feature_id))
            .collect();
        let count = selected.len();
        self.interaction_mode = InteractionMode::PickVolumeBoundary { tab, selected };
        self.status_message = format!(
            "Pick volume boundaries ({count} selected): click polygon(s) in viewport to toggle, press Enter to confirm, Esc to cancel."
        );
        Ok(())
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
                        .map(|s| s.active_tin().aabb.center().z)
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

        let Some(pt_xy) = hit_xy else {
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

        let mut found: Option<(String, u32)> = None;
        for bnd in &self.boundaries {
            if !bnd.visible {
                continue;
            }
            if let Some(feat_id) = pick_boundary_nearest_2d(&bnd.features, pt_xy) {
                found = Some((bnd.id.clone(), feat_id));
                break;
            }
        }

        let Some((bnd_id, feat_id)) = found else {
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

    /// Commit the accumulated polygon selection in [`InteractionMode::PickVolumeBoundary`] (`Enter` key).
    /// Preserves user-edited names for already-selected polygons and autofills ID + default label for new ones.
    pub fn commit_pick_volume_boundary(&mut self) -> Result<bool, AppError> {
        let (tab, selected) = match &self.interaction_mode {
            InteractionMode::PickVolumeBoundary { tab, selected } => (*tab, selected.clone()),
            _ => return Ok(false),
        };

        let existing = self.volume.boundaries_for_tab(tab).entries.clone();
        let mut new_entries = Vec::with_capacity(selected.len());
        for (bnd_id, feat_id) in &selected {
            if let Some(prev) = existing
                .iter()
                .find(|e| e.boundary_layer_id == *bnd_id && e.feature_id == *feat_id)
            {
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
        let is_crop_pick = matches!(self.interaction_mode, InteractionMode::PickBoundary { .. });
        let is_vol_pick = matches!(
            self.interaction_mode,
            InteractionMode::PickVolumeBoundary { .. }
        );
        if !is_crop_pick && !is_vol_pick {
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

        let locked_bnd_id = match &self.interaction_mode {
            InteractionMode::PickBoundary {
                boundary_layer_id, ..
            } => boundary_layer_id.clone(),
            _ => None,
        };

        // Collect all visible candidate polygons crossing the screen-space marquee rect.
        let mut hits: Vec<(f64, usize, String, u32)> = Vec::new();
        for (layer_idx, bnd) in self.boundaries.iter().enumerate() {
            if let Some(ref locked) = locked_bnd_id {
                if &bnd.id != locked {
                    continue;
                }
            } else if !bnd.visible {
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
            InteractionMode::PickBoundary {
                boundary_layer_id,
                selected_feature_ids,
                ..
            } => {
                // If not yet locked to a layer, lock to the first matched layer on Add.
                if boundary_layer_id.is_none() && mode == PickBoxMode::Add {
                    if let Some((_, _, first_bid, _)) = hits.first() {
                        *boundary_layer_id = Some(first_bid.clone());
                    }
                }
                let active_bid = boundary_layer_id.clone();
                for (_, _, bid, fid) in hits {
                    if active_bid.as_deref().is_some_and(|ab| ab != bid) {
                        continue;
                    }
                    match mode {
                        PickBoxMode::Add => {
                            if !selected_feature_ids.contains(&fid) {
                                selected_feature_ids.push(fid);
                                changed += 1;
                            }
                        }
                        PickBoxMode::Remove => {
                            if let Some(pos) = selected_feature_ids.iter().position(|&id| id == fid)
                            {
                                selected_feature_ids.remove(pos);
                                changed += 1;
                            }
                        }
                    }
                }
                selected_feature_ids.len()
            }
            InteractionMode::PickVolumeBoundary { selected, .. } => {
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

    /// Single-step helper: pick one boundary feature at UTM 2D point `(e, n)` and apply crop.
    pub fn pick_boundary_for_surface(
        &mut self,
        target_surface_id: &str,
        pt_xy: Vec2,
    ) -> Result<Option<(String, u32)>, AppError> {
        let mut found: Option<(String, u32)> = None;
        for bnd in &self.boundaries {
            if !bnd.visible {
                continue;
            }
            if let Some(feat_id) = pick_boundary_nearest_2d(&bnd.features, pt_xy) {
                found = Some((bnd.id.clone(), feat_id));
                break;
            }
        }

        if let Some((bnd_id, feat_id)) = found.clone() {
            self.apply_surface_crop(
                target_surface_id,
                true,
                Some(bnd_id.clone()),
                BoundarySelection::SelectedFeatures {
                    layer_id: bnd_id,
                    feature_ids: vec![feat_id],
                },
            )?;
            self.interaction_mode = InteractionMode::Navigate;
            self.status_message = format!("Cropped surface to boundary feature #{feat_id}");
        }
        Ok(found)
    }

    /// Evict GPU VRAM buffers for all hidden mesh and line layers, and evict unpinned hidden
    /// Cold-backed CAD layers from Warm RAM.
    pub fn evict_hidden_vram(&mut self) -> (usize, u64) {
        let (m_count, m_bytes) = self.mesh_manager.evict_hidden();
        let (l_count, l_bytes) = self.line_manager.evict_hidden();
        let (p_count, p_bytes) = self.point_manager.evict_hidden();
        let (c_count, c_bytes) = self.evict_all_hidden_cold_layers();
        let total_count = m_count + l_count + p_count;
        let total_bytes = m_bytes + l_bytes + p_bytes;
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
        self.camera.set_top_view_north_up();
        self.status_message = "Top view (North up, East right).".to_string();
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
        self.camera.distance = (depth_m * scale).clamp(MIN_CAMERA_DISTANCE, 1_000_000.0);
        self.status_message = format!(
            "Zoomed to window: E={:.2} m, N={:.2} m, Z={:.2} m",
            target_world.x, target_world.y, target_world.z
        );
        Ok(())
    }

    /// Fit camera to the union AABB of all visible surfaces and boundaries (or all loaded data if none visible).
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

        for surf in self.surfaces.iter().filter(|s| s.visible) {
            expand_union(&mut union, surf.active_tin().aabb);
        }
        for bnd in self.boundaries.iter().filter(|b| b.visible) {
            if let Some(bb) = bnd.aabb_3d() {
                expand_union(&mut union, bb);
            }
        }
        if union.is_none() {
            for surf in &self.surfaces {
                expand_union(&mut union, surf.active_tin().aabb);
            }
            for bnd in &self.boundaries {
                if let Some(bb) = bnd.aabb_3d() {
                    expand_union(&mut union, bb);
                }
            }
        }
        if let Some(bounds) = union {
            self.camera.fit_to_bounds(bounds, aspect)?;
            self.status_message = "Zoom extents fitted to active data.".to_string();
        }
        Ok(())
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

        let visible_surfaces: Vec<&SurfaceLayerState> =
            self.surfaces.iter().filter(|s| s.is_displayed()).collect();
        if visible_surfaces.is_empty() {
            return Ok(None);
        }

        let pairs: Vec<(&TinMesh, &FlatBvh)> = visible_surfaces
            .iter()
            .map(|s| (s.active_tin(), s.active_bvh()))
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
        if self.measure_start.is_none() || self.measure_end.is_some() {
            self.measure_start = Some(point);
            self.measure_end = None;
            self.measure_result = None;
            self.line_manager.remove_layer_overlays(MEASURE_OVERLAY_ID);
            self.status_message = format!(
                "Measure 3D P1 set: ({:.3}, {:.3}, {:.3}) — click second point",
                point.x, point.y, point.z
            );
        } else if let Some(p1) = self.measure_start {
            let res = Measure3DResult::compute(p1, point);
            self.measure_end = Some(point);
            self.measure_result = Some(res);
            self.rebuild_measure_overlay(p1, point);
            self.status_message = format!(
                "Measure 3D: 3D={:.3} m | 2D={:.3} m | dZ={:+.3} m | Slope={:.2} deg",
                res.distance_3d, res.distance_2d, res.delta_z, res.slope_deg
            );
        }
    }

    /// Clear active 3D measurement points and overlay.
    pub fn clear_measurement(&mut self) {
        self.measure_start = None;
        self.measure_end = None;
        self.measure_result = None;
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
            .map_or(0.0, |s| s.active_tin().aabb.max.z + 0.5);
        self.section.draft_points = line
            .vertices()
            .iter()
            .map(|v| Vec3::new(v.x, v.y, z_ref))
            .collect();
        self.section.active_line = Some(line);
        self.rebuild_section_line_overlay();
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
        self.volume.sr_seams.push(SrSeamRowState {
            name: format!("Seam {}", idx + 1),
            roof_layer_id: None,
            floor_layer_id: None,
            sg: 1.30,
            recovery: 1.0,
            cot_m: 0.0,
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

    /// Synchronously slice the active cross-section polyline across Topo, Pit Base, Seams,
    /// and any additional visible surfaces (`f64` exact slicer from M5.1).
    pub fn slice_active_section_sync(&mut self) -> Result<(), AppError> {
        let start = std::time::Instant::now();
        let line =
            self.section.active_line.clone().ok_or_else(|| {
                AppError::InvalidParameter("no active section cut line".to_string())
            })?;

        let topo_surf = match self.section.topo_layer_id.as_deref() {
            Some(id) => Some(self.surface_by_id(id)?),
            None => None,
        };
        let base_surf = match self.section.pit_base_layer_id.as_deref() {
            Some(id) => Some(self.surface_by_id(id)?),
            None => None,
        };

        let mut seam_refs: Vec<(&str, &SurfaceLayerState, &SurfaceLayerState)> = Vec::new();
        let mut used_ids: Vec<String> = Vec::new();
        if let Some(s) = topo_surf {
            used_ids.push(s.id.clone());
        }
        if let Some(s) = base_surf {
            used_ids.push(s.id.clone());
        }

        for seam in &self.section.seams {
            if let (Some(rid), Some(fid)) = (
                seam.roof_layer_id.as_deref(),
                seam.floor_layer_id.as_deref(),
            ) {
                let roof = self.surface_by_id(rid)?;
                let floor = self.surface_by_id(fid)?;
                used_ids.push(roof.id.clone());
                used_ids.push(floor.id.clone());
                seam_refs.push((seam.name.as_str(), roof, floor));
            }
        }

        let seam_specs: Vec<SeamSectionSpec<'_>> = seam_refs
            .iter()
            .map(|(name, roof, floor)| SeamSectionSpec {
                name,
                roof: roof.active_tin(),
                roof_bvh: roof.active_bvh(),
                floor: floor.active_tin(),
                floor_bvh: floor.active_bvh(),
            })
            .collect();

        let topo_tuple = topo_surf.map(|s| (s.name.as_str(), s.active_tin(), s.active_bvh()));
        let base_tuple = base_surf.map(|s| (s.name.as_str(), s.active_tin(), s.active_bvh()));
        let result = slice_multi_seam_section(&line, topo_tuple, base_tuple, &seam_specs);

        let mut extra_profiles = Vec::new();
        for surf in self.surfaces.iter().filter(|s| s.visible) {
            if used_ids.iter().any(|u| u == &surf.id) {
                continue;
            }
            let prof =
                slice_surface_with_bvh(&surf.name, surf.active_tin(), surf.active_bvh(), &line);
            extra_profiles.push((surf.name.clone(), surf.solid_color, prof));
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
        let topo = match self.section.topo_layer_id.as_deref() {
            Some(id) => {
                let s = self.surface_by_id(id)?;
                used_ids.push(s.id.clone());
                Some((s.name.clone(), s.active_tin_arc(), s.active_bvh_arc()))
            }
            None => None,
        };
        let pit_base = match self.section.pit_base_layer_id.as_deref() {
            Some(id) => {
                let s = self.surface_by_id(id)?;
                used_ids.push(s.id.clone());
                Some((s.name.clone(), s.active_tin_arc(), s.active_bvh_arc()))
            }
            None => None,
        };

        let mut seams = Vec::new();
        for seam in &self.section.seams {
            if let (Some(rid), Some(fid)) = (
                seam.roof_layer_id.as_deref(),
                seam.floor_layer_id.as_deref(),
            ) {
                let roof = self.surface_by_id(rid)?;
                let floor = self.surface_by_id(fid)?;
                used_ids.push(roof.id.clone());
                used_ids.push(floor.id.clone());
                seams.push(OwnedSeamSectionInput {
                    name: seam.name.clone(),
                    roof: roof.active_tin_arc(),
                    roof_bvh: roof.active_bvh_arc(),
                    floor: floor.active_tin_arc(),
                    floor_bvh: floor.active_bvh_arc(),
                });
            }
        }

        let extra_surfaces: Vec<OwnedSurfaceSectionInput> = self
            .surfaces
            .iter()
            .filter(|s| s.visible && !used_ids.iter().any(|u| u == &s.id))
            .map(|s| OwnedSurfaceSectionInput {
                id: s.id.clone(),
                name: s.name.clone(),
                color: s.solid_color,
                mesh: s.active_tin_arc(),
                bvh: s.active_bvh_arc(),
            })
            .collect();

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
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Top surface".to_string()))?;
        let bot_id = self
            .volume
            .cut_fill_bottom_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Bottom surface".to_string()))?;

        let top = self.surface_by_id(top_id)?;
        let bottom = self.surface_by_id(bot_id)?;
        let top_name = top.name.clone();
        let bottom_name = bottom.name.clone();
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.cut_fill_boundaries)?;
        let overlap_warnings = detect_boundary_overlaps(&boundaries);

        let (rows, result) = if boundaries.is_empty() {
            let r = compute_tin_volume(top.active_tin(), bottom.active_tin(), None)?;
            (
                vec![CutFillRowResult {
                    feature_id: None,
                    name: "GLOBAL".to_string(),
                    result: r,
                }],
                r,
            )
        } else {
            let mut rows = Vec::with_capacity(boundaries.len());
            for bnd in &boundaries {
                let r = compute_tin_volume(
                    top.active_tin(),
                    bottom.active_tin(),
                    Some(std::slice::from_ref(&bnd.polygon)),
                )?;
                rows.push(CutFillRowResult {
                    feature_id: Some(bnd.feature_id),
                    name: bnd.name.clone(),
                    result: r,
                });
            }
            let total = aggregate_cut_fill_rows(&rows);
            (rows, total)
        };
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        self.volume.last_cut_fill = Some(CutFillDisplayResult {
            top_name,
            bottom_name,
            rows,
            result,
            overlap_warnings,
            elapsed_ms,
        });
        self.last_error = None;
        Ok(result)
    }

    /// Dispatch Exact TIN-to-TIN Cut/Fill volume calculation to the background worker.
    pub fn dispatch_cut_fill(&mut self) -> Result<(), AppError> {
        let top_id = self
            .volume
            .cut_fill_top_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Top surface".to_string()))?;
        let bot_id = self
            .volume
            .cut_fill_bottom_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Bottom surface".to_string()))?;

        let top = self.surface_by_id(top_id)?;
        let bottom = self.surface_by_id(bot_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.cut_fill_boundaries)?;

        let status = self.worker.submit(
            "Cut/Fill Volume",
            JobRequest::ComputeCutFill {
                top_name: top.name.clone(),
                top: top.active_tin_arc(),
                bottom_name: bottom.name.clone(),
                bottom: bottom.active_tin_arc(),
                boundaries,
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
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Topo surface".to_string()))?;
        let base_id = self
            .volume
            .sr_pit_base_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Pit Base surface".to_string()))?;

        let topo = self.surface_by_id(topo_id)?;
        let pit_base = self.surface_by_id(base_id)?;
        let topo_name = topo.name.clone();
        let pit_base_name = pit_base.name.clone();
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.sr_boundaries)?;
        let overlap_warnings = detect_boundary_overlaps(&boundaries);

        let mut seam_inputs: Vec<SeamInput<'_>> = Vec::with_capacity(self.volume.sr_seams.len());
        for row in &self.volume.sr_seams {
            let rid = row.roof_layer_id.as_deref().ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Roof surface", row.name))
            })?;
            let fid = row.floor_layer_id.as_deref().ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Floor surface", row.name))
            })?;
            let roof = self.surface_by_id(rid)?;
            let floor = self.surface_by_id(fid)?;
            seam_inputs.push(SeamInput {
                name: row.name.as_str(),
                roof: roof.active_tin(),
                floor: floor.active_tin(),
                sg: row.sg,
                recovery: row.recovery,
                cot: row.cot_m,
            });
        }

        let (rows, result) = if boundaries.is_empty() {
            let r = compute_multi_seam_sr(
                topo.active_tin(),
                pit_base.active_tin(),
                &seam_inputs,
                None,
            )?;
            (
                vec![MultiSeamRowResult {
                    feature_id: None,
                    name: "GLOBAL".to_string(),
                    result: r.clone(),
                }],
                r,
            )
        } else {
            let mut rows = Vec::with_capacity(boundaries.len());
            for bnd in &boundaries {
                let r = compute_multi_seam_sr(
                    topo.active_tin(),
                    pit_base.active_tin(),
                    &seam_inputs,
                    Some(std::slice::from_ref(&bnd.polygon)),
                )?;
                rows.push(MultiSeamRowResult {
                    feature_id: Some(bnd.feature_id),
                    name: bnd.name.clone(),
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
        let topo_id = self
            .volume
            .sr_topo_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Topo surface".to_string()))?;
        let base_id = self
            .volume
            .sr_pit_base_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Pit Base surface".to_string()))?;

        let topo = self.surface_by_id(topo_id)?;
        let pit_base = self.surface_by_id(base_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.sr_boundaries)?;

        let mut seams = Vec::with_capacity(self.volume.sr_seams.len());
        for row in &self.volume.sr_seams {
            let rid = row.roof_layer_id.as_deref().ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Roof surface", row.name))
            })?;
            let fid = row.floor_layer_id.as_deref().ok_or_else(|| {
                AppError::InvalidParameter(format!("seam '{}' missing Floor surface", row.name))
            })?;
            let roof = self.surface_by_id(rid)?;
            let floor = self.surface_by_id(fid)?;
            seams.push(OwnedSeamSrInput {
                name: row.name.clone(),
                roof: roof.active_tin_arc(),
                floor: floor.active_tin_arc(),
                sg: row.sg,
                recovery: row.recovery,
                cot: row.cot_m,
            });
        }

        let status = self.worker.submit(
            "Multi-Seam SR",
            JobRequest::ComputeMultiSeamSr {
                topo_name: topo.name.clone(),
                topo: topo.active_tin_arc(),
                pit_base_name: pit_base.name.clone(),
                pit_base: pit_base.active_tin_arc(),
                seams,
                boundaries,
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
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Actual surface".to_string()))?;
        let design_id = self
            .volume
            .overdig_design_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Design surface".to_string()))?;

        let actual = self.surface_by_id(actual_id)?;
        let design = self.surface_by_id(design_id)?;
        let actual_name = actual.name.clone();
        let design_name = design.name.clone();
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.overdig_boundaries)?;
        let overlap_warnings = detect_boundary_overlaps(&boundaries);
        let tol = self.volume.overdig_tolerance_m;

        let (rows, result) = if boundaries.is_empty() {
            let r = compute_overdig_underdig(actual.active_tin(), design.active_tin(), tol, None)?;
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
                    actual.active_tin(),
                    design.active_tin(),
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
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Actual surface".to_string()))?;
        let design_id = self
            .volume
            .overdig_design_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("select Design surface".to_string()))?;

        let actual = self.surface_by_id(actual_id)?;
        let design = self.surface_by_id(design_id)?;
        let boundaries = self.resolve_volume_boundary_inputs(&self.volume.overdig_boundaries)?;

        let status = self.worker.submit(
            "Overdig / Underdig",
            JobRequest::ComputeOverdig {
                actual_name: actual.name.clone(),
                actual: actual.active_tin_arc(),
                design_name: design.name.clone(),
                design: design.active_tin_arc(),
                tolerance_m: self.volume.overdig_tolerance_m,
                boundaries,
            },
        );
        self.active_job = Some(status);
        Ok(())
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
    /// - `.dgn` opens the MineScape DGN import modal as a new CAD group (same as Import Group).
    /// - `.dxf` opens the CAD group chooser modal so the user picks an existing or new group.
    pub fn handle_dropped_files(&mut self, paths: Vec<PathBuf>) {
        let mut dgn_paths = Vec::new();
        let mut dxf_paths = Vec::new();
        for path in paths {
            match path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("dgn") => dgn_paths.push(path),
                Some("dxf") => dxf_paths.push(path),
                _ => {}
            }
        }

        if dgn_paths.is_empty() && dxf_paths.is_empty() {
            self.last_error = Some("Drag-and-drop only supports .dgn and .dxf files.".to_string());
            return;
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

    /// Open the modal dialog allowing the user to pick or create a CAD group for dropped `.dxf` file(s).
    pub fn open_dxf_import_group_dialog(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let existing_groups: Vec<String> = self
            .ordered_cad_groups()
            .into_iter()
            .map(|(g, _)| g)
            .collect();
        let default_new_group = paths[0]
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| self.next_default_group_name(GroupDomain::Cad));
        let create_new_group = existing_groups.is_empty();
        let selected_group = existing_groups.into_iter().next().unwrap_or_default();
        self.dxf_import_group_dialog = Some(DxfImportGroupDialogState {
            paths,
            selected_group,
            create_new_group,
            new_group_name: default_new_group,
            error: None,
        });
        self.last_error = None;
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
            JobOutcome::Completed { result, .. } => match *result {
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
                            surf.texts = texts;
                            surf.show_texts = surf.plain_text_count() > 0;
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
                    elapsed_ms,
                } => {
                    let overlap_note = if overlap_warnings.is_empty() {
                        ""
                    } else {
                        " [OVERLAP WARNING]"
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
                    elapsed_ms,
                } => {
                    self.project_dir = Some(project_dir.clone());
                    self.status_message = format!(
                        "Saved project ({layer_count} layer(s)) to '{}' in {elapsed_ms:.0} ms.",
                        project_dir.display()
                    );
                    self.last_error = None;
                }
                JobResult::ProjectLoaded {
                    project_dir,
                    bundle,
                    elapsed_ms,
                } => match self.apply_loaded_project(project_dir.clone(), *bundle, viewport_aspect)
                {
                    Ok(layer_count) => {
                        self.status_message = format!(
                            "Loaded project '{}' ({layer_count} layer(s)) in {elapsed_ms:.0} ms.",
                            project_dir.display()
                        );
                        self.last_error = None;
                        return true;
                    }
                    Err(err) => {
                        self.last_error = Some(err.to_string());
                    }
                },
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
            },
            JobOutcome::Cancelled { stage, .. } => {
                self.status_message = format!("Background job cancelled at stage '{stage}'.");
            }
            JobOutcome::Failed { error, .. } => {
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
        let topo = match self.section.topo_layer_id.as_deref() {
            Some(id) => {
                let s = self.surface_by_id(id)?;
                used_ids.push(s.id.clone());
                Some((s.name.clone(), s.active_tin_arc(), s.active_bvh_arc()))
            }
            None => None,
        };
        let pit_base = match self.section.pit_base_layer_id.as_deref() {
            Some(id) => {
                let s = self.surface_by_id(id)?;
                used_ids.push(s.id.clone());
                Some((s.name.clone(), s.active_tin_arc(), s.active_bvh_arc()))
            }
            None => None,
        };

        let mut seams = Vec::new();
        for seam in &self.section.seams {
            if let (Some(rid), Some(fid)) = (
                seam.roof_layer_id.as_deref(),
                seam.floor_layer_id.as_deref(),
            ) {
                let roof = self.surface_by_id(rid)?;
                let floor = self.surface_by_id(fid)?;
                used_ids.push(roof.id.clone());
                used_ids.push(floor.id.clone());
                seams.push(OwnedSeamSectionInput {
                    name: seam.name.clone(),
                    roof: roof.active_tin_arc(),
                    roof_bvh: roof.active_bvh_arc(),
                    floor: floor.active_tin_arc(),
                    floor_bvh: floor.active_bvh_arc(),
                });
            }
        }

        let extra_surfaces: Vec<OwnedSurfaceSectionInput> = self
            .surfaces
            .iter()
            .filter(|s| s.visible && !used_ids.iter().any(|u| u == &s.id))
            .map(|s| OwnedSurfaceSectionInput {
                id: s.id.clone(),
                name: s.name.clone(),
                color: s.solid_color,
                mesh: s.active_tin_arc(),
                bvh: s.active_bvh_arc(),
            })
            .collect();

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

    /// Build a complete `.havex/` `ProjectBundle` from the current `AppState` (layers,
    /// `project_origin`, audit recipes, SR/Overdig/Section configs, and `last_import_report`).
    pub fn build_project_bundle(&self, project_name: Option<&str>) -> ProjectBundle {
        let name = project_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.project_name);

        let mut project = Project::new(name, self.project_crs.clone());
        project.project_origin = self.project_origin;

        let mut geometries: BTreeMap<String, HvxGeometry> = BTreeMap::new();

        for surf in &self.surfaces {
            let mut meta = LayerMeta::new(&surf.id, &surf.name, LayerKind::SurfaceTin);
            meta.visible = surf.visible;
            meta.aabb = Some(surf.base_tin.aabb);
            meta.recipe = surf.audit_recipe.clone();
            project.layers.push(meta);
            geometries.insert(
                surf.id.clone(),
                HvxGeometry::TinMesh((*surf.base_tin).clone()),
            );
        }

        for bnd in &self.boundaries {
            if bnd.features.len() == 1 {
                let feat = &bnd.features[0];
                let mut meta = LayerMeta::new(&bnd.id, &bnd.name, LayerKind::BoundaryPolygon);
                meta.visible = bnd.visible;
                meta.aabb = Some(feat.aabb_3d(bnd.elevation_z));
                meta.recipe = bnd.audit_recipe.clone();
                project.layers.push(meta);
                geometries.insert(
                    bnd.id.clone(),
                    HvxGeometry::BoundaryPolygon(feat.polygon.clone()),
                );
            } else {
                for feat in &bnd.features {
                    let fid = format!("{}_f{:03}", bnd.id, feat.id);
                    let fname = format!("{}::{}", bnd.name, feat.label);
                    let mut meta = LayerMeta::new(&fid, fname, LayerKind::BoundaryPolygon);
                    meta.visible = bnd.visible;
                    meta.aabb = Some(feat.aabb_3d(bnd.elevation_z));
                    meta.recipe = bnd.audit_recipe.clone();
                    project.layers.push(meta);
                    geometries.insert(fid, HvxGeometry::BoundaryPolygon(feat.polygon.clone()));
                }
            }
        }

        if let (Some(topo_id), Some(base_id)) = (
            self.volume.sr_topo_id.as_deref(),
            self.volume.sr_pit_base_id.as_deref(),
        ) {
            let seams: Vec<SeamSpec> = self
                .volume
                .sr_seams
                .iter()
                .filter_map(|row| {
                    let r = row.roof_layer_id.as_ref()?;
                    let f = row.floor_layer_id.as_ref()?;
                    Some(SeamSpec {
                        name: row.name.clone(),
                        roof_source: r.clone(),
                        floor_source: f.clone(),
                        roof_layers: Vec::new(),
                        floor_layers: Vec::new(),
                        roof_from_3dface: false,
                        floor_from_3dface: false,
                        sg: row.sg,
                        recovery: row.recovery,
                        cot: row.cot_m,
                    })
                })
                .collect();
            let (sr_bnd_source, sr_bnd_sel, sr_per_bnd) =
                self.volume_boundary_meta_for_config(&self.volume.sr_boundaries);
            project.sr_configs.push(MultiSeamConfig {
                topo_source: topo_id.to_string(),
                pit_base_source: base_id.to_string(),
                topo_layers: Vec::new(),
                pit_base_layers: Vec::new(),
                topo_from_3dface: false,
                pit_base_from_3dface: false,
                seams,
                boundary_source: sr_bnd_source,
                boundary_selection: sr_bnd_sel,
                per_boundary: sr_per_bnd,
            });
        }

        if let (Some(actual_id), Some(design_id)) = (
            self.volume.overdig_actual_id.as_deref(),
            self.volume.overdig_design_id.as_deref(),
        ) {
            let (od_bnd_source, od_bnd_sel, od_per_bnd) =
                self.volume_boundary_meta_for_config(&self.volume.overdig_boundaries);
            project.overdig_configs.push(OverdigConfig {
                actual_source: actual_id.to_string(),
                design_source: design_id.to_string(),
                tolerance_m: self.volume.overdig_tolerance_m,
                boundary_source: od_bnd_source,
                boundary_selection: od_bnd_sel,
                per_boundary: od_per_bnd,
                grid_check_cell_size: None,
            });
        }

        if let Some(ref line) = self.section.active_line {
            let mut surface_ids = Vec::new();
            if let Some(ref t) = self.section.topo_layer_id {
                surface_ids.push(t.clone());
            }
            if let Some(ref b) = self.section.pit_base_layer_id {
                surface_ids.push(b.clone());
            }
            project.section_configs.push(SectionLineConfig {
                id: "active_section".to_string(),
                name: "Active Cross-Section".to_string(),
                vertices: line.vertices().iter().map(|v| [v.x, v.y]).collect(),
                vertical_exaggeration: self.section.view.effective_ve(),
                surface_layer_ids: surface_ids,
            });
        }

        if self.last_import_report.is_some() {
            project.last_import_report_path = Some(Project::DEFAULT_DIAGNOSTICS_PATH.to_string());
        }

        ProjectBundle {
            project,
            geometries,
            last_import_report: self.last_import_report.clone(),
        }
    }

    /// Dispatch saving the current workspace into a `.havex/` directory via the background worker.
    pub fn dispatch_save_project(&mut self, project_dir: PathBuf) {
        let derived_name = project_dir
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string);
        if let Some(ref name) = derived_name {
            self.project_name = name.clone();
        }
        let bundle = self.build_project_bundle(derived_name.as_deref());
        let label = format!("Save {}", self.project_name);
        let status = self.worker.submit(
            label,
            JobRequest::SaveProject {
                project_dir,
                bundle: Box::new(bundle),
            },
        );
        self.active_job = Some(status);
    }

    /// Dispatch loading a `.havex/` project directory via the background worker.
    pub fn dispatch_load_project(&mut self, project_dir: PathBuf) {
        let label = format!(
            "Open {}",
            project_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Project")
        );
        let status = self
            .worker
            .submit(label, JobRequest::LoadProject { project_dir });
        self.active_job = Some(status);
    }

    /// Replace current `AppState` workspace contents with a loaded `.havex/` `ProjectBundle`.
    pub fn apply_loaded_project(
        &mut self,
        project_dir: PathBuf,
        mut bundle: ProjectBundle,
        viewport_aspect: f64,
    ) -> Result<usize, AppError> {
        self.surfaces.clear();
        self.boundaries.clear();
        self.mesh_manager = MeshLayerManager::new();
        self.line_manager = LineLayerManager::new();
        self.point_manager = PointLayerManager::new();
        self.hover_pick = None;
        self.last_click_pick = None;
        self.clear_measurement();
        self.section = SectionUiState::default();
        self.batch_section = BatchSectionUiState::default();
        self.volume = VolumePanelState::default();
        self.diagnostics = DiagnosticsUiState::default();
        self.next_color_idx = 0;
        self.next_layer_seq = 1;

        self.project_name = bundle.project.name.clone();
        self.project_dir = Some(project_dir);
        self.project_crs = bundle.project.crs.clone();
        self.project_origin = bundle.project.project_origin;
        if let Some(origin) = self.project_origin {
            self.camera.set_project_origin(origin)?;
        }

        let mut loaded_count = 0usize;
        for meta in &bundle.project.layers {
            let Some(geom) = bundle.geometries.remove(&meta.id) else {
                continue;
            };
            match geom {
                HvxGeometry::TinMesh(tin) => {
                    let origin = self.ensure_project_origin(tin.aabb)?;
                    let bvh = FlatBvh::build(&tin);
                    let color = self.next_palette_color();
                    let chunks = build_spatial_chunks(&tin, None, &ChunkBuildOptions::new(origin))?;
                    let color_mode = ColorMode::Solid(color);
                    let shading_mode = ShadingMode::Flat;

                    self.mesh_manager.upsert_layer(
                        meta.id.clone(),
                        chunks,
                        origin[2],
                        meta.visible,
                        color_mode,
                        shading_mode,
                    );

                    let source_path = meta
                        .recipe
                        .as_ref()
                        .and_then(|r| r.source_path.as_ref())
                        .map(PathBuf::from);

                    let active_area_2d_m2 = tin.area_2d();
                    let group_name = source_path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .map(ToOwned::to_owned);
                    let resolved_group =
                        group_name.clone().unwrap_or_else(|| "Surfaces".to_string());
                    self.surfaces.push(SurfaceLayerState {
                        id: meta.id.clone(),
                        name: meta.name.clone(),
                        source_path,
                        source_layer_name: None,
                        group_name,
                        base_tin: Arc::new(tin),
                        base_bvh: Arc::new(bvh),
                        trimmed_tin: None,
                        trimmed_bvh: None,
                        cropped_tin: None,
                        cropped_bvh: None,
                        active_area_2d_m2,
                        visible: meta.visible,
                        display_visible: true,
                        show_mesh: true,
                        show_wireframe: false,
                        show_breaklines: false,
                        show_contours: false,
                        show_texts: false,
                        show_annotations: false,
                        texts: Vec::new(),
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
                        max_edge_enabled: false,
                        max_edge_length_m: 50.0,
                        max_edge_preserve_breaklines: true,
                        max_edge_boundary_only: true,
                        crop_enabled: false,
                        crop_boundary_layer_id: None,
                        own_boundary_layer_id: None,
                        crop_selection: BoundarySelection::None,
                        diagnostics_warnings: 0,
                        diagnostics_hard_warnings: 0,
                        audit_recipe: meta.recipe.clone(),
                    });
                    self.ensure_surface_group(&resolved_group);
                    loaded_count += 1;
                }
                HvxGeometry::BoundaryPolygon(polygon) => {
                    if let Some(aabb2) = polygon.aabb() {
                        let elev_z = meta
                            .aabb
                            .map(|a| a.max.z)
                            .or_else(|| {
                                self.surfaces
                                    .first()
                                    .map(|s| s.active_tin().aabb.max.z + 0.25)
                            })
                            .unwrap_or(0.0);
                        let area_2d = polygon.area_2d();
                        let feature = BoundaryFeature {
                            id: 1,
                            label: meta.name.clone(),
                            source_layer: meta.name.clone(),
                            polygon,
                            aabb: aabb2,
                            area_2d,
                            exterior_z: Vec::new(),
                            holes_z: Vec::new(),
                        };
                        let union_aabb = Aabb3::new(
                            Vec3::new(aabb2.min.x, aabb2.min.y, elev_z),
                            Vec3::new(aabb2.max.x, aabb2.max.y, elev_z),
                        );
                        let origin = self.ensure_project_origin(union_aabb)?;
                        let color = [0.98, 0.68, 0.12, 1.0];
                        let geom = build_boundary_lines(
                            std::slice::from_ref(&feature),
                            origin,
                            elev_z,
                            color,
                        );
                        self.line_manager.upsert_overlay(
                            meta.id.clone(),
                            LineKind::Boundary,
                            geom,
                            meta.visible,
                        );
                        let source_path = meta
                            .recipe
                            .as_ref()
                            .and_then(|r| r.source_path.as_ref())
                            .map(PathBuf::from);
                        let file_group_name = source_path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .map(ToOwned::to_owned);
                        self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
                        let tick = self.cad_cache_tick;
                        let est_bytes =
                            estimate_cad_layer_ram_bytes(None, std::slice::from_ref(&feature), &[]);
                        let resolved_cad_group = file_group_name
                            .clone()
                            .unwrap_or_else(|| "Imported Layers".to_string());
                        self.boundaries.push(BoundaryLayerState {
                            id: meta.id.clone(),
                            name: meta.name.clone(),
                            source_path,
                            file_group_name,
                            features: vec![feature],
                            raw_data: None,
                            cold_source: None,
                            estimated_ram_bytes: est_bytes,
                            last_access_tick: tick,
                            bounds_aabb: Some(union_aabb),
                            built_surface_id: None,
                            visible: meta.visible,
                            display_visible: true,
                            color,
                            line_width_px: DEFAULT_LINE_WIDTH_PX,
                            linetype: LineTypePattern::Solid,
                            use_entity_styles: true,
                            elevation_z: elev_z,
                            show_texts: false,
                            show_annotations: false,
                            texts: Vec::new(),
                            audit_recipe: meta.recipe.clone(),
                        });
                        self.ensure_cad_group(&resolved_cad_group);
                        loaded_count += 1;
                    }
                }
                HvxGeometry::PointCloud(_) | HvxGeometry::StringSet(_) => {}
            }
        }
        self.next_layer_seq = (loaded_count as u64) + 1;
        self.sync_display_order();

        // Restore SR config
        if let Some(sr_cfg) = bundle.project.sr_configs.first() {
            self.volume.sr_topo_id = Some(sr_cfg.topo_source.clone());
            self.volume.sr_pit_base_id = Some(sr_cfg.pit_base_source.clone());
            self.volume.sr_boundaries = self.restore_volume_boundary_config(
                sr_cfg.boundary_source.as_deref(),
                &sr_cfg.boundary_selection,
            );
            self.volume.sr_seams = sr_cfg
                .seams
                .iter()
                .map(|s| SrSeamRowState {
                    name: s.name.clone(),
                    roof_layer_id: Some(s.roof_source.clone()),
                    floor_layer_id: Some(s.floor_source.clone()),
                    sg: s.sg,
                    recovery: s.recovery,
                    cot_m: s.cot,
                })
                .collect();
        }

        // Restore Overdig config
        if let Some(od_cfg) = bundle.project.overdig_configs.first() {
            self.volume.overdig_actual_id = Some(od_cfg.actual_source.clone());
            self.volume.overdig_design_id = Some(od_cfg.design_source.clone());
            self.volume.overdig_boundaries = self.restore_volume_boundary_config(
                od_cfg.boundary_source.as_deref(),
                &od_cfg.boundary_selection,
            );
            self.volume.overdig_tolerance_m = od_cfg.tolerance_m;
        }

        // Restore active section config
        if let Some(sec_cfg) = bundle.project.section_configs.first() {
            if let Ok(line) = SectionPolyline::from_arrays(&sec_cfg.vertices) {
                self.set_section_polyline(line);
                let _ = self
                    .section
                    .view
                    .set_vertical_exaggeration(sec_cfg.vertical_exaggeration);
                self.section.topo_layer_id = sec_cfg.surface_layer_ids.first().cloned();
                self.section.pit_base_layer_id = sec_cfg.surface_layer_ids.get(1).cloned();
            }
        }

        // Restore diagnostic report
        self.last_import_report = bundle.last_import_report;

        let _ = self.fit_camera_to_visible(viewport_aspect);
        Ok(loaded_count)
    }

    /// Dispatch exporting a surface TIN (`3DFACE` + optional breaklines) to DXF R12 via worker.
    pub fn dispatch_export_tin_dxf(
        &mut self,
        layer_id: &str,
        path: PathBuf,
        include_breaklines: bool,
    ) -> Result<(), AppError> {
        let surf = self.surface_by_id(layer_id)?;
        let breakline_layer = if include_breaklines && !surf.active_tin().breakline_edges.is_empty()
        {
            Some(format!("{}_BREAKLINES", surf.name))
        } else {
            None
        };
        let description = format!("TIN DXF ({})", surf.name);
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::TinDxf {
                    mesh: surf.active_tin_arc(),
                    layer_name: surf.name.clone(),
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
        let description = format!("Contours DXF ({})", surf.name);
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::ContoursDxf {
                    mesh: surf.active_tin_arc(),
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

    /// Dispatch exporting the active single cross-section points & seam thicknesses to CSV via worker.
    pub fn dispatch_export_single_section_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let profiles = self.collect_active_section_profiles()?;
        let seams = self
            .section
            .display
            .as_ref()
            .map(|d| d.result.seams.clone())
            .unwrap_or_default();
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
        let description = format!("Batch Cross-Section CSV ({} stations)", items.len());
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::BatchSectionsCsv { items }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting the last Cut/Fill volume result to CSV via worker.
    pub fn dispatch_export_cut_fill_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let disp = self.volume.last_cut_fill.as_ref().ok_or_else(|| {
            AppError::InvalidParameter("compute Cut/Fill volume first before exporting".to_string())
        })?;
        let (boundary_source, boundary_selection, per_boundary) =
            self.volume_boundary_meta_for_config(&self.volume.cut_fill_boundaries);
        let rows: Vec<VolumeRowReport> = disp
            .rows
            .iter()
            .map(|r| VolumeRowReport::from_result(&r.name, r.result))
            .collect();
        let total = VolumeRowReport::from_result("TOTAL", disp.result);
        let report = VolumeReport {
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
        };
        let description = "Cut/Fill Volume CSV".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::CutFillCsv { report }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting the last Multi-Seam SR result (+ uncovered area) to CSV via worker.
    pub fn dispatch_export_multi_seam_sr_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
        let disp = self.volume.last_multi_seam.as_ref().ok_or_else(|| {
            AppError::InvalidParameter("compute Multi-Seam SR first before exporting".to_string())
        })?;
        let (boundary_source, boundary_selection, per_boundary) =
            self.volume_boundary_meta_for_config(&self.volume.sr_boundaries);
        let rows: Vec<MultiSeamSrBlockReport> = disp
            .rows
            .iter()
            .map(|r| MultiSeamSrBlockReport::from_result(&r.name, r.result.clone()))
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
        let report = MultiSeamSrReport {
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
        };
        let description = "Multi-Seam SR CSV".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::MultiSeamSrCsv { report }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Dispatch exporting the last Overdig/Underdig result to CSV via worker.
    pub fn dispatch_export_overdig_csv(&mut self, path: PathBuf) -> Result<(), AppError> {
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
        let report = OverdigReport {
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
        };
        let description = "Overdig/Underdig CSV".to_string();
        let status = self.worker.submit(
            description.clone(),
            JobRequest::ExportFile {
                path,
                description,
                kind: Box::new(ExportJobKind::OverdigCsv { report }),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }
}

fn current_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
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
