use crate::worker::{
    load_raw_file, ActiveJobStatus, JobOutcome, JobRequest, JobResult, OwnedSeamSectionInput,
    OwnedSeamSrInput, OwnedSurfaceSectionInput, WorkerManager,
};
use havex_domain::{BoundarySelection, SanitizeConfig};
use havex_geom::{
    build_cdt, clip_tin_to_boundaries, compute_multi_seam_sr, compute_overdig_underdig,
    compute_tin_volume, extract_contours, pick_boundary_nearest_2d, pick_vertical,
    raycast_nearest_multi, slice_multi_seam_section, slice_surface_with_bvh, Aabb3,
    BoundaryFeature, BoundaryPolygon, ContourOptions, FlatBvh, GeomError, LocalFrame,
    MultiSeamGeomResult, MultiSeamSectionResult, OverdigGeomResult, SeamInput, SeamSectionSpec,
    SectionPolyline, SurfaceSectionProfile, TinMesh, TinVolumeResult, Vec2, Vec3,
};
use havex_io::{extract_boundary_features_with_mode, sanitize_raw_data, BoundaryHoleMode, IoError};
use havex_render::{
    build_boundary_lines, build_breakline_lines, build_contour_lines, build_spatial_chunks,
    build_wireframe_lines, compute_project_origin, world_to_rtc_f32, Camera64, ChunkBuildOptions,
    ColorMode, FrameRenderStats, LineGeometry, LineKind, LineLayerManager, LineVertex,
    MeshLayerManager, RenderError, ShadingMode,
};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Internal layer ID used in `LineLayerManager` for the 3D measurement overlay segment.
pub const MEASURE_OVERLAY_ID: &str = "__havex_measure_3d__";

/// Internal layer ID used in `LineLayerManager` for the 3D cross-section cut line overlay.
pub const SECTION_LINE_OVERLAY_ID: &str = "__havex_section_line__";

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

/// Active viewport interaction mode.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum InteractionMode {
    #[default]
    Navigate,
    Measure3D,
    PickBoundary {
        target_surface_id: String,
    },
    DrawSectionLine,
    DrawSectionPolyline,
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

/// Cached Cut/Fill calculation result displayed in `volume_panel.rs`.
#[derive(Debug, Clone)]
pub struct CutFillDisplayResult {
    pub top_name: String,
    pub bottom_name: String,
    pub result: TinVolumeResult,
    pub elapsed_ms: f64,
}

/// Cached Multi-Seam SR calculation result displayed in `volume_panel.rs`.
#[derive(Debug, Clone)]
pub struct MultiSeamDisplayResult {
    pub topo_name: String,
    pub pit_base_name: String,
    pub result: MultiSeamGeomResult,
    pub elapsed_ms: f64,
}

/// Cached Overdig/Underdig calculation result displayed in `volume_panel.rs`.
#[derive(Debug, Clone)]
pub struct OverdigDisplayResult {
    pub actual_name: String,
    pub design_name: String,
    pub result: OverdigGeomResult,
    pub elapsed_ms: f64,
}

/// State for the Volume / Multi-Seam SR / Overdig panel (`panels/volume_panel.rs`).
#[derive(Debug, Clone)]
pub struct VolumePanelState {
    pub active_tab: VolumeCalcTab,
    // Cut / Fill
    pub cut_fill_top_id: Option<String>,
    pub cut_fill_bottom_id: Option<String>,
    pub cut_fill_boundary_id: Option<String>,
    pub last_cut_fill: Option<CutFillDisplayResult>,
    // Multi-Seam SR
    pub sr_topo_id: Option<String>,
    pub sr_pit_base_id: Option<String>,
    pub sr_boundary_id: Option<String>,
    pub sr_seams: Vec<SrSeamRowState>,
    pub last_multi_seam: Option<MultiSeamDisplayResult>,
    // Overdig / Underdig
    pub overdig_actual_id: Option<String>,
    pub overdig_design_id: Option<String>,
    pub overdig_boundary_id: Option<String>,
    pub overdig_tolerance_m: f64,
    pub last_overdig: Option<OverdigDisplayResult>,
}

impl Default for VolumePanelState {
    fn default() -> Self {
        Self {
            active_tab: VolumeCalcTab::CutFill,
            cut_fill_top_id: None,
            cut_fill_bottom_id: None,
            cut_fill_boundary_id: None,
            last_cut_fill: None,
            sr_topo_id: None,
            sr_pit_base_id: None,
            sr_boundary_id: None,
            sr_seams: Vec::new(),
            last_multi_seam: None,
            overdig_actual_id: None,
            overdig_design_id: None,
            overdig_boundary_id: None,
            overdig_tolerance_m: 0.15,
            last_overdig: None,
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

/// State for a single TIN surface layer loaded into the viewport.
pub struct SurfaceLayerState {
    pub id: String,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub base_tin: TinMesh,
    pub base_bvh: FlatBvh,
    pub cropped_tin: Option<TinMesh>,
    pub cropped_bvh: Option<FlatBvh>,
    pub visible: bool,
    pub show_mesh: bool,
    pub show_wireframe: bool,
    pub show_breaklines: bool,
    pub show_contours: bool,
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
    pub crop_enabled: bool,
    pub crop_boundary_layer_id: Option<String>,
    pub crop_selection: BoundarySelection,
    pub diagnostics_warnings: usize,
    pub diagnostics_hard_warnings: usize,
}

impl SurfaceLayerState {
    /// Currently displayed TIN (cropped when `crop_enabled` and a cropped mesh exists, else base TIN).
    #[inline]
    pub fn active_tin(&self) -> &TinMesh {
        if self.crop_enabled {
            self.cropped_tin.as_ref().unwrap_or(&self.base_tin)
        } else {
            &self.base_tin
        }
    }

    /// BVH matching [`Self::active_tin`].
    #[inline]
    pub fn active_bvh(&self) -> &FlatBvh {
        if self.crop_enabled {
            self.cropped_bvh.as_ref().unwrap_or(&self.base_bvh)
        } else {
            &self.base_bvh
        }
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

/// State for an imported closed 2D boundary polygon layer (used for display and non-destructive cropping).
pub struct BoundaryLayerState {
    pub id: String,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub features: Vec<BoundaryFeature>,
    pub visible: bool,
    pub color: [f32; 4],
    pub elevation_z: f64,
}

/// Root application state decoupled from `eframe`/`egui` windowing so all core logic is unit-testable.
pub struct AppState {
    pub project_origin: Option<[f64; 3]>,
    pub camera: Camera64,
    pub surfaces: Vec<SurfaceLayerState>,
    pub boundaries: Vec<BoundaryLayerState>,
    pub mesh_manager: MeshLayerManager,
    pub line_manager: LineLayerManager,
    pub interaction_mode: InteractionMode,
    pub hover_pick: Option<PickResult>,
    pub last_click_pick: Option<PickResult>,
    pub measure_start: Option<Vec3>,
    pub measure_end: Option<Vec3>,
    pub measure_result: Option<Measure3DResult>,
    pub section: SectionUiState,
    pub volume: VolumePanelState,
    pub worker: WorkerManager,
    pub active_job: Option<ActiveJobStatus>,
    pub frame_stats: FrameRenderStats,
    pub fps: f32,
    pub status_message: String,
    pub last_error: Option<String>,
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
            project_origin: None,
            camera,
            surfaces: Vec::new(),
            boundaries: Vec::new(),
            mesh_manager: MeshLayerManager::new(),
            line_manager: LineLayerManager::new(),
            interaction_mode: InteractionMode::Navigate,
            hover_pick: None,
            last_click_pick: None,
            measure_start: None,
            measure_end: None,
            measure_result: None,
            section: SectionUiState::default(),
            volume: VolumePanelState::default(),
            worker: WorkerManager::new(),
            active_job: None,
            frame_stats: FrameRenderStats::default(),
            fps: 0.0,
            status_message: "Ready — Import DXF, CSV, or .dat to inspect in 3D.".to_string(),
            last_error: None,
            next_layer_seq: 1,
            next_color_idx: 0,
        }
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

        let warnings = report
            .issues
            .iter()
            .filter(|i| matches!(i.severity, havex_io::Severity::Warning))
            .count();
        let hard_warnings = report
            .issues
            .iter()
            .filter(|i| matches!(i.severity, havex_io::Severity::HardWarning))
            .count();

        let id = self.add_surface_tin(name.clone(), tin, Some(path.to_path_buf()))?;
        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == id) {
            surf.diagnostics_warnings = warnings;
            surf.diagnostics_hard_warnings = hard_warnings;
        }

        self.status_message = format!(
            "Imported surface '{name}' (warnings: {warnings}, hard warnings: {hard_warnings})"
        );
        self.last_error = None;
        Ok(id)
    }

    /// Quick-import closed boundary polygons from a DXF, CSV, or `.dat` file.
    pub fn import_boundary_file(&mut self, path: &Path) -> Result<String, AppError> {
        let (raw, _report) = load_raw_file(path)?;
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

        let id = self.add_boundary_features(name.clone(), features, Some(path.to_path_buf()))?;
        self.status_message = format!("Imported boundary layer '{name}'");
        self.last_error = None;
        Ok(id)
    }

    /// Add an already constructed `TinMesh` to the viewport state and register its GPU chunks.
    pub fn add_surface_tin(
        &mut self,
        name: impl Into<String>,
        tin: TinMesh,
        source_path: Option<PathBuf>,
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

        let entry = SurfaceLayerState {
            id: id.clone(),
            name: name.into(),
            source_path,
            base_tin: tin,
            base_bvh: bvh,
            cropped_tin: None,
            cropped_bvh: None,
            visible: true,
            show_mesh: true,
            show_wireframe: false,
            show_breaklines: false,
            show_contours: false,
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
            crop_enabled: false,
            crop_boundary_layer_id: None,
            crop_selection: BoundarySelection::None,
            diagnostics_warnings: 0,
            diagnostics_hard_warnings: 0,
        };

        self.surfaces.push(entry);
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
        let p0 = Vec3::new(features[0].aabb.min.x, features[0].aabb.min.y, elev_z);
        let mut union_aabb = Aabb3::new(p0, p0);
        for feat in &features {
            union_aabb.expand_point(Vec3::new(feat.aabb.min.x, feat.aabb.min.y, elev_z));
            union_aabb.expand_point(Vec3::new(feat.aabb.max.x, feat.aabb.max.y, elev_z));
        }

        let origin = self.ensure_project_origin(union_aabb)?;
        let id = self.alloc_layer_id("bnd");
        let color = [0.98, 0.68, 0.12, 1.0];
        let geom = build_boundary_lines(&features, origin, elev_z, color);
        self.line_manager
            .upsert_overlay(id.clone(), LineKind::Boundary, geom, true);

        self.boundaries.push(BoundaryLayerState {
            id: id.clone(),
            name: name.into(),
            source_path,
            features,
            visible: true,
            color,
            elevation_z: elev_z,
        });
        Ok(id)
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
                surf.visible && surf.show_mesh,
                color_mode,
                surf.shading_mode,
            );
            surf.overdig_computed_for = design_id;
        } else {
            let surf = &self.surfaces[idx];
            self.mesh_manager
                .set_visibility(&surf.id, surf.visible && surf.show_mesh)?;
            self.mesh_manager
                .set_style(&surf.id, surf.resolved_color_mode(), surf.shading_mode)?;
        }

        // 2. Sync independent line overlays (never touches mesh_manager.mesh_dirty).
        let surf = &mut self.surfaces[idx];
        let wf_visible = surf.visible && surf.show_wireframe;
        if wf_visible && !surf.wireframe_built {
            let geom = build_wireframe_lines(surf.active_tin(), origin, surf.wireframe_color);
            self.line_manager
                .upsert_overlay(surf.id.clone(), LineKind::Wireframe, geom, true);
            surf.wireframe_built = true;
        } else if surf.wireframe_built {
            self.line_manager
                .set_visibility(&surf.id, LineKind::Wireframe, wf_visible)?;
        }

        let bl_visible = surf.visible && surf.show_breaklines;
        if bl_visible && !surf.breaklines_built {
            let geom = build_breakline_lines(surf.active_tin(), origin, surf.breakline_color);
            self.line_manager
                .upsert_overlay(surf.id.clone(), LineKind::Breaklines, geom, true);
            surf.breaklines_built = true;
        } else if surf.breaklines_built {
            self.line_manager
                .set_visibility(&surf.id, LineKind::Breaklines, bl_visible)?;
        }

        let ct_visible = surf.visible && surf.show_contours;
        let interval = surf.contour_interval;
        let major_interval = surf.contour_major_interval;
        if ct_visible {
            if !interval.is_finite() || interval <= 0.0 {
                return Err(AppError::InvalidParameter(
                    "contour interval must be finite and > 0".to_string(),
                ));
            }
            let key = (interval.to_bits(), major_interval.to_bits());
            if surf.contours_built_for != Some(key) {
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

    /// Synchronize a boundary layer's visibility to `LineLayerManager`.
    pub fn sync_boundary_layer(&mut self, boundary_id: &str) -> Result<(), AppError> {
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == boundary_id)
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
        self.line_manager
            .set_visibility(&bnd.id, LineKind::Boundary, bnd.visible)?;
        Ok(())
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
            let clipped = clip_tin_to_boundaries(&surf.base_tin, &surf.base_bvh, &polygons, 1e-10)?;
            let clipped_bvh = FlatBvh::build(&clipped);
            surf.cropped_tin = Some(clipped);
            surf.cropped_bvh = Some(clipped_bvh);
        } else {
            surf.cropped_tin = None;
            surf.cropped_bvh = None;
        }

        // Rebuild mesh chunks and invalidate cached line overlays for this surface only.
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

    /// Pick a boundary feature at UTM 2D point `(e, n)` and apply it as a crop to `target_surface_id`.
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

    /// Evict GPU VRAM buffers for all hidden mesh and line layers while preserving CPU data.
    pub fn evict_hidden_vram(&mut self) -> (usize, u64) {
        let (m_count, m_bytes) = self.mesh_manager.evict_hidden();
        let (l_count, l_bytes) = self.line_manager.evict_hidden();
        let total_count = m_count + l_count;
        let total_bytes = m_bytes + l_bytes;
        self.status_message = format!(
            "Evicted {total_count} hidden GPU resource(s), freed {:.2} MB VRAM",
            total_bytes as f64 / (1024.0 * 1024.0)
        );
        (total_count, total_bytes)
    }

    /// Fit camera to the union AABB of all visible surfaces (or all surfaces if none visible).
    pub fn fit_camera_to_visible(&mut self, aspect: f64) -> Result<(), AppError> {
        let mut union: Option<Aabb3> = None;
        for surf in self.surfaces.iter().filter(|s| s.visible) {
            let a = surf.active_tin().aabb;
            union = Some(match union {
                None => a,
                Some(mut cur) => {
                    cur.expand_aabb(a);
                    cur
                }
            });
        }
        if union.is_none() {
            for surf in &self.surfaces {
                let a = surf.active_tin().aabb;
                union = Some(match union {
                    None => a,
                    Some(mut cur) => {
                        cur.expand_aabb(a);
                        cur
                    }
                });
            }
        }
        if let Some(bounds) = union {
            self.camera.fit_to_bounds(bounds, aspect)?;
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
            self.surfaces.iter().filter(|s| s.visible).collect();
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
        let a_local = [p1.x - origin[0], p1.y - origin[1], p1.z - origin[2]];
        let b_local = [p2.x - origin[0], p2.y - origin[1], p2.z - origin[2]];
        let min = [
            a_local[0].min(b_local[0]),
            a_local[1].min(b_local[1]),
            a_local[2].min(b_local[2]),
        ];
        let max = [
            a_local[0].max(b_local[0]),
            a_local[1].max(b_local[1]),
            a_local[2].max(b_local[2]),
        ];
        let color = [1.0, 0.92, 0.15, 1.0];
        let geom = LineGeometry {
            vertices: vec![
                LineVertex {
                    position_rtc: world_to_rtc_f32([p1.x, p1.y, p1.z], origin),
                    color,
                },
                LineVertex {
                    position_rtc: world_to_rtc_f32([p2.x, p2.y, p2.z], origin),
                    color,
                },
            ],
            local_aabb_min: min,
            local_aabb_max: max,
        };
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
        let mut vertices = Vec::with_capacity((self.section.draft_points.len() - 1) * 2);
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];

        for pair in self.section.draft_points.windows(2) {
            for p in pair {
                let loc = [p.x - origin[0], p.y - origin[1], p.z - origin[2]];
                for axis in 0..3 {
                    min[axis] = min[axis].min(loc[axis]);
                    max[axis] = max[axis].max(loc[axis]);
                }
                vertices.push(LineVertex {
                    position_rtc: world_to_rtc_f32([p.x, p.y, p.z], origin),
                    color,
                });
            }
        }

        let geom = LineGeometry {
            vertices,
            local_aabb_min: min,
            local_aabb_max: max,
        };
        self.line_manager
            .upsert_overlay(SECTION_LINE_OVERLAY_ID, LineKind::Boundary, geom, true);
    }

    fn resolve_boundary_polygons(
        &self,
        boundary_layer_id: Option<&str>,
    ) -> Result<Option<Vec<BoundaryPolygon>>, AppError> {
        let Some(bid) = boundary_layer_id else {
            return Ok(None);
        };
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == bid)
            .ok_or_else(|| AppError::LayerNotFound(bid.to_string()))?;
        let polys: Vec<BoundaryPolygon> = bnd.features.iter().map(|f| f.polygon.clone()).collect();
        if polys.is_empty() {
            Ok(None)
        } else {
            Ok(Some(polys))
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
                Some((
                    s.name.clone(),
                    s.active_tin().clone(),
                    s.active_bvh().clone(),
                ))
            }
            None => None,
        };
        let pit_base = match self.section.pit_base_layer_id.as_deref() {
            Some(id) => {
                let s = self.surface_by_id(id)?;
                used_ids.push(s.id.clone());
                Some((
                    s.name.clone(),
                    s.active_tin().clone(),
                    s.active_bvh().clone(),
                ))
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
                    roof: roof.active_tin().clone(),
                    roof_bvh: roof.active_bvh().clone(),
                    floor: floor.active_tin().clone(),
                    floor_bvh: floor.active_bvh().clone(),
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
                mesh: s.active_tin().clone(),
                bvh: s.active_bvh().clone(),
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
        let boundaries =
            self.resolve_boundary_polygons(self.volume.cut_fill_boundary_id.as_deref())?;

        let result =
            compute_tin_volume(top.active_tin(), bottom.active_tin(), boundaries.as_deref())?;
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        self.volume.last_cut_fill = Some(CutFillDisplayResult {
            top_name,
            bottom_name,
            result,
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
        let boundaries =
            self.resolve_boundary_polygons(self.volume.cut_fill_boundary_id.as_deref())?;

        let status = self.worker.submit(
            "Cut/Fill Volume",
            JobRequest::ComputeCutFill {
                top_name: top.name.clone(),
                top: top.active_tin().clone(),
                bottom_name: bottom.name.clone(),
                bottom: bottom.active_tin().clone(),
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
        let boundaries = self.resolve_boundary_polygons(self.volume.sr_boundary_id.as_deref())?;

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

        let result = compute_multi_seam_sr(
            topo.active_tin(),
            pit_base.active_tin(),
            &seam_inputs,
            boundaries.as_deref(),
        )?;
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        self.volume.last_multi_seam = Some(MultiSeamDisplayResult {
            topo_name,
            pit_base_name,
            result: result.clone(),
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
        let boundaries = self.resolve_boundary_polygons(self.volume.sr_boundary_id.as_deref())?;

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
                roof: roof.active_tin().clone(),
                floor: floor.active_tin().clone(),
                sg: row.sg,
                recovery: row.recovery,
                cot: row.cot_m,
            });
        }

        let status = self.worker.submit(
            "Multi-Seam SR",
            JobRequest::ComputeMultiSeamSr {
                topo_name: topo.name.clone(),
                topo: topo.active_tin().clone(),
                pit_base_name: pit_base.name.clone(),
                pit_base: pit_base.active_tin().clone(),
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
        let boundaries =
            self.resolve_boundary_polygons(self.volume.overdig_boundary_id.as_deref())?;

        let result = compute_overdig_underdig(
            actual.active_tin(),
            design.active_tin(),
            self.volume.overdig_tolerance_m,
            boundaries.as_deref(),
        )?;
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        self.volume.last_overdig = Some(OverdigDisplayResult {
            actual_name,
            design_name,
            result,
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
        let boundaries =
            self.resolve_boundary_polygons(self.volume.overdig_boundary_id.as_deref())?;

        let status = self.worker.submit(
            "Overdig / Underdig",
            JobRequest::ComputeOverdig {
                actual_name: actual.name.clone(),
                actual: actual.active_tin().clone(),
                design_name: design.name.clone(),
                design: design.active_tin().clone(),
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
                JobResult::SurfaceImported {
                    name,
                    source_path,
                    tin,
                    warnings,
                    hard_warnings,
                    elapsed_ms,
                } => match self.add_surface_tin(name.clone(), tin, Some(source_path)) {
                    Ok(id) => {
                        if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == id) {
                            surf.diagnostics_warnings = warnings;
                            surf.diagnostics_hard_warnings = hard_warnings;
                        }
                        let _ = self.fit_camera_to_visible(viewport_aspect);
                        self.status_message = format!(
                                "Imported '{name}' in {elapsed_ms:.0} ms (warnings: {warnings}, hard: {hard_warnings})"
                            );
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
                    features,
                    elapsed_ms,
                } => match self.add_boundary_features(name.clone(), features, Some(source_path)) {
                    Ok(_) => {
                        self.status_message =
                            format!("Imported boundary '{name}' in {elapsed_ms:.0} ms");
                        self.last_error = None;
                    }
                    Err(err) => {
                        self.last_error = Some(err.to_string());
                    }
                },
                JobResult::CutFillComputed {
                    top_name,
                    bottom_name,
                    result,
                    elapsed_ms,
                } => {
                    self.status_message = format!(
                        "Cut/Fill ({top_name} vs {bottom_name}): Cut={:.2} BCM, Fill={:.2} BCM ({elapsed_ms:.1} ms)",
                        result.cut_volume_bcm, result.fill_volume_bcm
                    );
                    self.volume.last_cut_fill = Some(CutFillDisplayResult {
                        top_name,
                        bottom_name,
                        result,
                        elapsed_ms,
                    });
                    self.last_error = None;
                }
                JobResult::MultiSeamSrComputed {
                    topo_name,
                    pit_base_name,
                    result,
                    elapsed_ms,
                } => {
                    let sr_str = havex_domain::format_sr(result.stripping_ratio);
                    let sr_display = if result.stripping_ratio.is_some() {
                        format!("{sr_str} BCM/ton")
                    } else {
                        sr_str
                    };
                    self.status_message = format!(
                        "Multi-Seam SR: {sr_display} | Coal={:.2} t | Waste={:.2} BCM ({elapsed_ms:.1} ms)",
                        result.total_coal_ton, result.waste_bcm
                    );
                    self.volume.last_multi_seam = Some(MultiSeamDisplayResult {
                        topo_name,
                        pit_base_name,
                        result,
                        elapsed_ms,
                    });
                    self.last_error = None;
                }
                JobResult::OverdigComputed {
                    actual_name,
                    design_name,
                    result,
                    elapsed_ms,
                } => {
                    self.status_message = format!(
                        "Overdig/Underdig (±{:.3} m): Overdig={:.2} BCM, Underdig={:.2} BCM ({elapsed_ms:.1} ms)",
                        result.tolerance_m, result.overdig_volume_bcm, result.underdig_volume_bcm
                    );
                    self.volume.last_overdig = Some(OverdigDisplayResult {
                        actual_name,
                        design_name,
                        result,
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
            },
            JobOutcome::Cancelled { stage, .. } => {
                self.status_message = format!("Background job cancelled at stage '{stage}'.");
            }
            JobOutcome::Failed { error, .. } => {
                self.last_error = Some(error);
            }
        }
        false
    }
}
