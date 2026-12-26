//! E3 CAD element transform & string-structure tools built on top of `havex-geom/src/edit.rs`
//! and `EditCommandStack` (`DEC-019`, `DEC-020`).
//!
//! Every operation commits atomically as a single [`EditChangeSet`] (one `Ctrl+Z` reverts the
//! entire operation), adds new entities to the active edit layer with monotonic `entity_id`s,
//! ignores unsupported entity types or elements from other layers with a `WARN` in Feedback,
//! and leaves all data untouched when cancelled via `Esc`.

use std::sync::Arc;

use havex_geom::{
    break_polyline_at, break_polyline_between, circular_array, connect_polylines,
    continue_polyline, drape_polyline_with_density, extend_open_polyline_straight,
    extend_polygon_append, extend_polyline_to, linear_array, offset_polyline,
    offset_side_from_point_xy, order_points_to_line, order_points_to_polygon, project_by_height,
    project_by_height_angled, project_to_rl, project_to_rl_angled, project_to_rl_angled_with_ref,
    project_to_surface, project_to_surface_with_density, resample_polyline_density,
    rotate_around_axis_point, rotate_around_axis_points, rotate_xy_point, rotate_xy_points,
    scale_point, scale_points, subdivide_polyline, translate_point, translate_points,
    ConnectEndpoints, LocalFrame, OffsetOptions, OffsetSide, Polyline3D, PolylineEnd,
    SamplingDensityOptions, SubdivideMode, Vec3, DEFAULT_MITER_LIMIT, DEFAULT_SAMPLING_DENSITY_M,
};
use havex_io::CadEntityStyle;

use crate::worker::{
    EditSurfaceEntityInput, EditSurfaceEntityOutput, EditSurfaceOpKind, JobRequest,
};

use super::analyse::SnapQueryMode;
use super::edit::{
    allocate_next_entity_id, EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot,
};
use super::edit_session::EditTool;
use super::element_inspect::InspectedElementKind;
use super::{AppError, AppState, FeedbackLevel, InteractionMode};

/// TIN triangle count threshold above which Drape and Project › To Surface run in `worker.rs`.
pub const EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD: usize = 20_000;

/// Outcome of an E4 surface elevation edit operation (Drape / Project › To Surface).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditSurfaceDispatch {
    /// Applied synchronously in-memory (`<= EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD` triangles).
    AppliedSync {
        entity_count: usize,
        outside_vertex_count: usize,
        inserted_vertex_count: usize,
    },
    /// Dispatched to the background worker (`> EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD` triangles).
    DispatchedWorker { job_id: u64 },
}

/// Tolerance (in degrees) matching `havex_geom::edit::circular_array` full-circle detection.
const FULL_CIRCLE_EPS_DEG: f64 = 1e-9;

/// Input mode for the `Rotate` tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RotateInputMode {
    AngleInput,
    #[default]
    TwoPickAngle,
}

/// Input mode for the `Scale` tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScaleInputMode {
    /// Pick 1 = center, Pick 2 = 1:1 reference point, mouse moves along center->ref line with live preview.
    #[default]
    TwoPickLine,
    /// Pick 1 = center, apply explicit numeric XY/Z scale factors.
    FactorInput,
}

/// Output mode for `Offset`, `Drape`, and `Project` tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ElementOutputMode {
    #[default]
    EditExisting,
    CreateNew,
}

/// Target mode for the `Drape` tool (`Surface` TIN or constant `Elevation` RL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrapeTargetMode {
    #[default]
    Surface,
    Elevation,
}

/// Live preview geometry computed in `f64` for interactive Elements tools (`Move`, `Copy`,
/// `Rotate`, `Scale`, `Offset`, `Extend`, `Continue`).
#[derive(Debug, Clone, Default)]
pub struct EditToolLivePreview {
    /// Preview polylines `(vertices, closed)`.
    pub polylines: Vec<(Vec<Vec3>, bool)>,
    /// Preview points (points & text positions).
    pub points: Vec<Vec3>,
    /// Construction guide lines `(start, end)`.
    pub guides: Vec<(Vec3, Vec3)>,
    /// Optional compact HUD label shown near cursor (e.g. angle / scale factor).
    pub hud_label: Option<String>,
}

/// Input mode for the `Subdivide` tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubdivideInputMode {
    #[default]
    MaxLength,
    SegmentsPerEdge,
}

/// Input mode for the `Connect` tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectInputMode {
    #[default]
    AutoNearest,
    PickEndpoints,
}

/// Session-persistent numeric parameters for E3 & E4 edit tools (defaults remembered per session).
#[derive(Debug, Clone, PartialEq)]
pub struct EditToolParams {
    pub move_delta: [f64; 3],
    pub copy_delta: [f64; 3],
    pub copy_count: usize,
    pub circular_count: usize,
    pub circular_total_angle_deg: f64,
    pub circular_rotate_elements: bool,
    pub rotate_mode: RotateInputMode,
    pub rotate_angle_deg: f64,
    pub scale_mode: ScaleInputMode,
    pub scale_xy: f64,
    pub scale_z: f64,
    pub continue_closed_new: bool,
    pub continue_string_id: String,
    pub connect_mode: ConnectInputMode,
    pub subdivide_mode: SubdivideInputMode,
    pub subdivide_max_length: f64,
    pub subdivide_segments: usize,
    /// E4 Drape: insert new vertices at TIN triangle edge crossings (default ON).
    pub drape_insert_edge_intersections: bool,
    /// Drape target mode (`Surface` or constant `Elevation` RL).
    pub drape_target_mode: DrapeTargetMode,
    /// Drape constant elevation RL (m) when `drape_target_mode == Elevation`.
    pub drape_elevation_rl: f64,
    /// Output mode for Drape (`EditExisting` vs `CreateNew`).
    pub drape_output_mode: ElementOutputMode,
    /// E4 Drape & Project › To Surface: selected reference surface ID.
    pub surface_target_id: Option<String>,
    /// E4 Project › To RL: constant target elevation RL (m).
    pub project_rl: f64,
    /// E4 Project › By Height: relative vertical elevation shift ΔZ (m, positive = up, negative = down).
    pub project_height_delta_z: f64,
    /// Project angle in degrees `(0, 90]`, where `90°` is vertical projection.
    pub project_angle_deg: f64,
    /// Horizontal offset side used when `project_angle_deg < 90°`.
    pub project_angle_side: OffsetSide,
    /// Output mode for Project (`EditExisting` vs `CreateNew`).
    pub project_output_mode: ElementOutputMode,
    /// Project › To Surface: insert exact vertices at TIN triangle edge intersections (default ON).
    pub project_insert_edge_intersections: bool,
    /// E5 Offset: horizontal offset distance `d` (m, `>= 0.0`).
    pub offset_distance: f64,
    /// E5 Offset: offset side (`Left` / `Right` / `Outward` / `Inward`).
    pub offset_side: OffsetSide,
    /// E5 Offset: vertical elevation shift `Δz` (m, negative allowed).
    pub offset_delta_z: f64,
    /// Output mode for Offset (`CreateNew` vs `EditExisting`).
    pub offset_output_mode: ElementOutputMode,
    /// E5 Copy › Parallel: step distance along picked XY direction (m, `> 0.0`).
    pub parallel_distance: f64,
    /// E5 Copy › Parallel: number of copies to create along the direction (`>= 1`).
    pub parallel_count: usize,
    /// Angle-preserving output vertex spacing in meters for `Project`, `Drape`, and `Offset`
    /// (`0.0` = disabled / keep original vertices, default `20.0 m`).
    pub sampling_density_m: f64,
}

impl EditToolParams {
    /// Convert `sampling_density_m` into [`SamplingDensityOptions`] (`0.0` = disabled).
    #[must_use]
    pub fn sampling_density_options(&self) -> SamplingDensityOptions {
        let spacing = if self.sampling_density_m.is_finite() && self.sampling_density_m > 0.0 {
            self.sampling_density_m
        } else {
            0.0
        };
        SamplingDensityOptions::with_spacing(spacing)
    }
}

impl Default for EditToolParams {
    fn default() -> Self {
        Self {
            move_delta: [0.0, 0.0, 0.0],
            copy_delta: [10.0, 0.0, 0.0],
            copy_count: 1,
            circular_count: 6,
            circular_total_angle_deg: 360.0,
            circular_rotate_elements: true,
            rotate_mode: RotateInputMode::TwoPickAngle,
            rotate_angle_deg: 90.0,
            scale_mode: ScaleInputMode::TwoPickLine,
            scale_xy: 1.0,
            scale_z: 1.0,
            continue_closed_new: false,
            continue_string_id: String::new(),
            connect_mode: ConnectInputMode::AutoNearest,
            subdivide_mode: SubdivideInputMode::MaxLength,
            subdivide_max_length: 10.0,
            subdivide_segments: 2,
            drape_insert_edge_intersections: true,
            drape_target_mode: DrapeTargetMode::Surface,
            drape_elevation_rl: 0.0,
            drape_output_mode: ElementOutputMode::EditExisting,
            surface_target_id: None,
            project_rl: 0.0,
            project_height_delta_z: -10.0,
            project_angle_deg: 90.0,
            project_angle_side: OffsetSide::Outward,
            project_output_mode: ElementOutputMode::EditExisting,
            project_insert_edge_intersections: true,
            offset_distance: 5.0,
            offset_side: OffsetSide::Left,
            offset_delta_z: 0.0,
            offset_output_mode: ElementOutputMode::CreateNew,
            parallel_distance: 5.0,
            parallel_count: 1,
            sampling_density_m: DEFAULT_SAMPLING_DENSITY_M,
        }
    }
}

/// Uniform interactive phase for E3 edit tools (§4 of `docs/specs/edit-elements.md`).
/// Reference to a source CAD entity on any visible, loaded layer (active edit layer or read-only layer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntityRef {
    pub layer_id: String,
    pub kind: EditEntityKind,
    pub entity_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditToolPhase {
    #[default]
    Idle,
    /// Waiting for the user to select eligible element(s) in the active edit layer, then press `Enter`.
    SelectElements,
    /// Picking snapped point(s) in the viewport or confirming numeric parameters in the tool window.
    PickPoints,
}

/// Transient interactive workflow state for the active E3/E4 edit tool (cleared on commit or `Esc`).
#[derive(Debug, Clone, Default)]
pub struct EditToolWorkflowState {
    pub phase: EditToolPhase,
    /// Picked points in world `f64` coordinates (e.g. from/to, base/ref, break points, or Continue draft).
    pub picked_points: Vec<Vec3>,
    /// Optional target open polyline `entity_id` for `Continue` (`None` = waiting to pick nearest open string).
    pub continue_target_polyline_id: Option<u64>,
    /// Chosen endpoint of `continue_target_polyline_id` (determined on first pick).
    pub continue_end: Option<PolylineEnd>,
    /// `Offset`: `true` after user confirms the distance dialog and enters interactive pick-element -> pick-side loop.
    pub offset_dialog_confirmed: bool,
    /// `Offset`: active polyline `(source_layer_id, entity_id)` waiting for 2nd click to pick offset side.
    pub offset_target_polyline: Option<(String, u64)>,
    /// `ProjectToRl` / `ProjectByHeight` / `ProjectToSurface`: `true` after user confirms parameters dialog and enters
    /// persistent pick-element -> pick-direction loop until `Esc`.
    pub project_dialog_confirmed: bool,
    /// `ProjectToRl` / `ProjectByHeight` / `ProjectToSurface`: active source entity waiting for 2nd click (direction/side).
    pub project_target_entity: Option<SourceEntityRef>,
    /// `CopyDuplicate`: number of selected visible elements pending confirmation to duplicate in place.
    pub duplicate_confirm_count: usize,
    /// `ProjectToRl` / `ProjectToSurface`: world hit point on the picked segment (Click 1) used to anchor signed batter direction.
    pub project_pick_point: Option<Vec3>,
    /// `ExtendElement`: active line/polygon `entity_id` being extended.
    pub extend_element_target_id: Option<u64>,
    /// `ExtendElement`: `true` when `extend_element_target_id` is a closed polygon.
    pub extend_element_is_polygon: bool,
    /// `ExtendElement`: chosen end (`Start`/`End`) for open-line straight extend.
    pub extend_element_end: Option<PolylineEnd>,
    /// Current snapped/hover world `f64` cursor point for real-time live previews.
    pub live_hover_point: Option<Vec3>,
    /// Pending explicit user confirmation to hydrate a Cold reference surface before Drape / Project › To Surface.
    pub pending_cold_surface_confirm: Option<String>,
    /// Human-readable prompt describing the next expected user step.
    pub step_prompt: String,
}

impl EditToolWorkflowState {
    pub fn reset(&mut self) {
        self.phase = EditToolPhase::Idle;
        self.picked_points.clear();
        self.continue_target_polyline_id = None;
        self.continue_end = None;
        self.offset_dialog_confirmed = false;
        self.offset_target_polyline = None;
        self.project_dialog_confirmed = false;
        self.project_target_entity = None;
        self.duplicate_confirm_count = 0;
        self.project_pick_point = None;
        self.extend_element_target_id = None;
        self.extend_element_is_polygon = false;
        self.extend_element_end = None;
        self.live_hover_point = None;
        self.pending_cold_surface_confirm = None;
        self.step_prompt.clear();
    }
}

fn tool_display_name(tool: EditTool) -> &'static str {
    match tool {
        EditTool::None => "None",
        EditTool::EditPoints => "Edit Points",
        EditTool::Properties => "Properties",
        EditTool::Move => "Move",
        EditTool::Copy => "Copy",
        EditTool::CopyDuplicate => "Duplicate",
        EditTool::CopyCircular => "Copy Circular",
        EditTool::CopyParallel => "Copy Parallel",
        EditTool::Rotate => "Rotate",
        EditTool::Scale => "Scale",
        EditTool::Continue => "Continue",
        EditTool::Connect => "Connect",
        EditTool::BreakAtPoint => "Break At Point",
        EditTool::BreakBetweenPoints => "Break Between Points",
        EditTool::BreakExplodeVertexGroup => "Explode Vertex Group",
        EditTool::Subdivide => "Subdivide",
        EditTool::Extend => "Extend to Element",
        EditTool::ExtendElement => "Extend",
        EditTool::Drape => "Drape",
        EditTool::ProjectToRl => "Project To RL",
        EditTool::ProjectByHeight => "Project By Height",
        EditTool::ProjectToSurface => "Project To Surface",
        EditTool::Offset => "Offset",
        EditTool::ConvertToPolygons => "Convert To Polygons",
        EditTool::ConvertToLines => "Convert To Lines",
        EditTool::ConvertToPoints => "Convert To Points",
        EditTool::PointsMove => "Points Move",
        EditTool::PointsMoveAll => "Points Move All",
        EditTool::PointsInsert => "Points Insert",
        EditTool::PointsInsertAll => "Points Insert All",
        EditTool::PointsEditZ => "Points Edit Z",
        EditTool::PointsUpdateSelectVertices => "Points Update Select Vertices",
        EditTool::PointsDelete => "Points Delete",
        EditTool::PointsDeleteRange => "Points Delete Range",
        EditTool::PointsDeleteByNumber => "Points Delete By Number",
        EditTool::PointsReverse => "Points Reverse",
        EditTool::PointsReorder => "Points Reorder",
        EditTool::PointsFilter => "Points Filter",
        EditTool::SegmentsDelete => "Segments Delete",
        EditTool::SegmentsMove => "Segments Move",
        EditTool::SegmentsMoveCentre => "Segments Move Centre",
        EditTool::SegmentsMoveFixed => "Segments Move Fixed",
        EditTool::SegmentsIntersectTrim => "Segments Intersect & Trim",
        EditTool::SegmentsGrade => "Segments Grade",
        EditTool::SegmentsUniformGrade => "Segments Uniform Grade",
        EditTool::SegmentsRotate => "Segments Rotate",
        EditTool::PolygonsSplit => "Polygon Split",
        EditTool::PolygonsBounding => "Bounding",
        EditTool::PolygonsIntersect => "Intersect",
        EditTool::PolygonsExclude => "Exclude",
        EditTool::PolygonsMerge => "Merge",
        EditTool::UtilitiesRepairDuplicates => "Remove Duplicate Points",
        EditTool::UtilitiesRepairSelfIntersections => "Remove Self-Intersections",
        EditTool::UtilitiesRepairEmbayed => "Remove Embayed Sections",
        EditTool::UtilitiesRepairSpikes => "Remove Spikes",
        EditTool::UtilitiesSmoothString => "Smooth String",
        EditTool::UtilitiesSmoothApproximation => "Smooth Approximation",
        EditTool::UtilitiesSmoothBezier => "Smooth Line Bezier",
        EditTool::UtilitiesClipToPolygon => "Clip to Polygon",
        EditTool::UtilitiesClipSelectionSet => "Clip Selection Set",
        EditTool::UtilitiesClipFenceElements => "Clip Fence Elements",
        EditTool::UtilitiesSetToBoundary => "Set to Boundary",
        EditTool::UtilitiesTrimToBoundary => "Trim to Boundary",
        EditTool::UtilitiesExtendToBoundary => "Extend to Boundary",
    }
}

fn circular_step_deg(count: usize, total_angle_deg: f64) -> f64 {
    if total_angle_deg.abs() >= 360.0 - FULL_CIRCLE_EPS_DEG {
        total_angle_deg / (count as f64)
    } else if count <= 1 {
        0.0
    } else {
        total_angle_deg / ((count - 1) as f64)
    }
}

fn nearest_polyline_end(vertices: &[Vec3], pick: Vec3) -> PolylineEnd {
    let Some(&first) = vertices.first() else {
        return PolylineEnd::End;
    };
    let Some(&last) = vertices.last() else {
        return PolylineEnd::End;
    };
    let frame = LocalFrame::new(pick);
    let d_start = frame.to_local(first).length_sq();
    let d_end = frame.to_local(last).length_sq();
    if d_start < d_end {
        PolylineEnd::Start
    } else {
        PolylineEnd::End
    }
}

/// Compute XY scale factor by projecting `target - base` onto the 1:1 reference line `base -> ref_pt`.
fn compute_scale_factor_along_line(
    base: Vec3,
    ref_pt: Vec3,
    target: Vec3,
) -> Result<f64, AppError> {
    let frame = LocalFrame::new(base);
    let r = frame.to_local_2d(ref_pt.xy());
    let r_len_sq = r.length_sq();
    if !r_len_sq.is_finite() || r_len_sq <= 1e-24 {
        return Err(AppError::InvalidParameter(
            "Scale 1:1 reference point must not coincide with center in XY.".to_string(),
        ));
    }
    let t = frame.to_local_2d(target.xy());
    let factor = t.dot(r) / r_len_sq;
    if !factor.is_finite() || factor.abs() < 1e-4 {
        return Err(AppError::InvalidParameter(
            "Scale factor along reference line is too close to zero.".to_string(),
        ));
    }
    Ok(factor)
}

impl AppState {
    // -------------------------------------------------------------------------
    // Shared Helpers: Filtering & Prompts
    // -------------------------------------------------------------------------

    fn push_edit_tool_prompt(&mut self, prompt: impl Into<String>) {
        let msg = prompt.into();
        self.edit.tool_workflow.step_prompt = msg.clone();
        self.status_message = msg.clone();
        self.feedback.push(FeedbackLevel::Info, msg);
    }

    fn collect_active_layer_entities_for_tool(
        &mut self,
        tool_name: &str,
        allowed: &[EditEntityKind],
    ) -> Result<Vec<(EditEntityKind, u64)>, AppError> {
        let all = self.collect_active_layer_selected_entities()?;
        let mut filtered = Vec::with_capacity(all.len());
        let mut unsupported = 0usize;
        for (kind, eid) in all {
            if allowed.contains(&kind) {
                filtered.push((kind, eid));
            } else {
                unsupported += 1;
            }
        }
        if unsupported > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!("{tool_name}: ignored {unsupported} unsupported selected element(s)."),
            );
        }
        Ok(filtered)
    }

    fn collect_visible_layer_entities_for_tool(
        &mut self,
        tool_name: &str,
        allowed: &[EditEntityKind],
    ) -> Result<Vec<SourceEntityRef>, AppError> {
        let all = self.collect_visible_layer_selected_entities()?;
        let mut filtered = Vec::with_capacity(all.len());
        let mut unsupported = 0usize;
        for src in all {
            if allowed.contains(&src.kind) {
                filtered.push(src);
            } else {
                unsupported += 1;
            }
        }
        if unsupported > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!("{tool_name}: ignored {unsupported} unsupported selected element(s)."),
            );
        }
        Ok(filtered)
    }

    fn capture_source_snapshot(
        &self,
        layer_id: &str,
        kind: EditEntityKind,
        entity_id: u64,
    ) -> Option<(usize, EntitySnapshot)> {
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .and_then(|b| b.raw_data.as_ref())?;
        EntitySnapshot::capture_from_raw(raw, kind, entity_id)
    }

    fn collect_active_layer_open_polylines(
        &mut self,
        tool_name: &str,
    ) -> Result<Vec<u64>, AppError> {
        let polylines =
            self.collect_active_layer_entities_for_tool(tool_name, &[EditEntityKind::Polyline])?;
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut open_ids = Vec::with_capacity(polylines.len());
        let mut closed_ignored = 0usize;
        for (_, eid) in polylines {
            if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
            {
                if polyline.closed {
                    closed_ignored += 1;
                } else {
                    open_ids.push(eid);
                }
            }
        }
        if closed_ignored > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "{tool_name}: ignored {closed_ignored} closed polyline(s) (open strings required)."
                ),
            );
        }
        Ok(open_ids)
    }

    fn active_layer_name_owned(&self) -> Result<(String, String), AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let name = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .map(|b| b.name.clone())
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
        Ok((active_id, name))
    }

    // -------------------------------------------------------------------------
    // Interactive Tool Lifecycle (Ribbon -> SelectElements -> PickPoints -> Commit / Esc)
    // -------------------------------------------------------------------------

    /// Activate an E3 edit tool inside an active edit session.
    ///
    /// Follows §4 uniform interaction pattern:
    /// - Uses active selection immediately if eligible elements are already selected.
    /// - Otherwise enters `SelectElements` and prompts the user to select + press `Enter`
    ///   (except `Continue`, which creates a new string/point when no open string is selected).
    pub fn activate_edit_tool(&mut self, tool: EditTool) -> Result<(), AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "Start an edit session on a Hot .hvxgrp layer first.".to_string(),
            ));
        }
        if !tool.is_interactive_tool() {
            return Err(AppError::InvalidParameter(format!(
                "{} is not an interactive edit tool.",
                tool_display_name(tool)
            )));
        }

        // Clean up any previous tool state without altering committed edits.
        self.edit_points_cancel_drag();
        self.edit.properties_window_open = false;
        self.edit.properties_draft = None;
        self.edit.edit_points = Default::default();
        self.edit.points_tool.reset_workflow();
        self.edit.segments_tool.reset_workflow();
        self.edit.polygons_tool.reset_workflow();
        self.edit.drafting_constraints.reset();
        self.edit.tool_workflow.reset();
        self.edit.active_tool = tool;
        if tool.is_convert_tool() {
            self.edit.last_convert_tool = tool;
        }
        self.interaction_mode = InteractionMode::EditTool;
        self.last_error = None;

        self.advance_edit_tool_from_selection()
    }

    /// Cancel the active E3/E4 edit tool without modifying any layer data (`Esc`).
    pub fn cancel_active_edit_tool(&mut self) {
        if self.edit.active_tool.is_interactive_tool() {
            let name = tool_display_name(self.edit.active_tool);
            self.edit.active_tool = EditTool::None;
            self.edit.tool_workflow.reset();
            self.edit.drafting_constraints.reset();
            if self.interaction_mode == InteractionMode::EditTool {
                self.interaction_mode = InteractionMode::Navigate;
            }
            self.analyse.clear_hover();
            let msg = format!("{name}: cancelled (no data changed).");
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
        }
    }

    /// Advance from `SelectElements` to `PickPoints` when the user presses `Enter` (or clicks Next).
    pub fn edit_tool_confirm_selection(&mut self) -> Result<(), AppError> {
        if !self.edit.active_tool.is_interactive_tool() {
            return Ok(());
        }
        if self.edit.tool_workflow.phase == EditToolPhase::SelectElements {
            if self.edit.active_tool.is_convert_tool() {
                let converted = match self.edit.active_tool {
                    EditTool::ConvertToPolygons => self.edit_convert_selected_to_polygons()?,
                    EditTool::ConvertToLines => self.edit_convert_selected_to_lines()?,
                    EditTool::ConvertToPoints => self.edit_convert_selected_to_points()?,
                    _ => 0,
                };
                if converted > 0 {
                    self.clear_viewport_selection();
                }
                return Ok(());
            }
            return self.advance_edit_tool_from_selection();
        }
        if self.edit.tool_workflow.phase == EditToolPhase::PickPoints {
            match self.edit.active_tool {
                EditTool::Continue => {
                    let _ = self.edit_tool_finish_continue()?;
                }
                EditTool::ExtendElement if self.edit.tool_workflow.extend_element_is_polygon => {
                    let _ = self.edit_tool_finish_extend_polygon()?;
                }
                EditTool::Offset if !self.edit.tool_workflow.offset_dialog_confirmed => {
                    self.edit_tool_confirm_offset_dialog()?;
                }
                EditTool::Subdivide => {
                    let mode = match self.edit.tool_params.subdivide_mode {
                        SubdivideInputMode::MaxLength => {
                            SubdivideMode::MaxLength(self.edit.tool_params.subdivide_max_length)
                        }
                        SubdivideInputMode::SegmentsPerEdge => {
                            SubdivideMode::SegmentsPerEdge(self.edit.tool_params.subdivide_segments)
                        }
                    };
                    let _ = self.edit_subdivide_selected(mode)?;
                    self.finish_edit_tool_after_commit();
                }
                EditTool::Connect
                    if self.edit.tool_params.connect_mode == ConnectInputMode::AutoNearest =>
                {
                    let _ = self.edit_connect_selected(ConnectEndpoints::AutoNearest)?;
                    self.finish_edit_tool_after_commit();
                }
                EditTool::ProjectToRl | EditTool::ProjectByHeight | EditTool::ProjectToSurface
                    if !self.edit.tool_workflow.project_dialog_confirmed =>
                {
                    self.edit_tool_confirm_project_dialog(false)?;
                }
                EditTool::Drape => match self.edit.tool_params.drape_target_mode {
                    DrapeTargetMode::Elevation => {
                        let rl = self.edit.tool_params.drape_elevation_rl;
                        let _ = self.edit_drape_to_elevation_selected(rl)?;
                        self.finish_edit_tool_after_commit();
                    }
                    DrapeTargetMode::Surface => {
                        if let Some(surface_id) = self.edit.tool_params.surface_target_id.clone() {
                            let insert_edges =
                                self.edit.tool_params.drape_insert_edge_intersections;
                            let _ = self.edit_drape_selected(&surface_id, insert_edges)?;
                            self.finish_edit_tool_after_commit();
                        }
                    }
                },
                EditTool::CopyDuplicate => {
                    let _ = self.edit_duplicate_in_place_selected()?;
                    self.finish_edit_tool_after_commit();
                }
                EditTool::CopyParallel => {
                    if self.edit.tool_workflow.picked_points.len() < 2 {
                        return Err(AppError::InvalidParameter(
                            "Copy Parallel: pick base point (1/2) and direction point (2/2) first."
                                .to_string(),
                        ));
                    }
                    let base = self.edit.tool_workflow.picked_points[0];
                    let dir_pt = self.edit.tool_workflow.picked_points[1];
                    let d = self.edit.tool_params.parallel_distance;
                    let count = self.edit.tool_params.parallel_count.max(1);
                    let _ = self.edit_copy_parallel_selected(base, dir_pt, d, count)?;
                    self.finish_edit_tool_after_commit();
                }
                EditTool::Rotate
                    if self.edit.tool_params.rotate_mode == RotateInputMode::TwoPickAngle =>
                {
                    if self.edit.tool_workflow.picked_points.len() < 2 {
                        return Err(AppError::InvalidParameter(
                            "Rotate (3D Axis): pick axis start (1/2) and axis end (2/2) first."
                                .to_string(),
                        ));
                    }
                    let axis_p1 = self.edit.tool_workflow.picked_points[0];
                    let axis_p2 = self.edit.tool_workflow.picked_points[1];
                    let angle = self.edit.tool_params.rotate_angle_deg;
                    let _ = self.edit_rotate_around_axis_selected(axis_p1, axis_p2, angle)?;
                    self.finish_edit_tool_after_commit();
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn advance_edit_tool_from_selection(&mut self) -> Result<(), AppError> {
        let tool = self.edit.active_tool;
        let name = tool_display_name(tool);
        match tool {
            EditTool::Move | EditTool::Rotate | EditTool::Scale => {
                let targets = self.collect_active_layer_entities_for_tool(
                    name,
                    &[
                        EditEntityKind::Point,
                        EditEntityKind::Polyline,
                        EditEntityKind::Text,
                    ],
                )?;
                if targets.is_empty() {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(format!(
                        "{name}: Select element(s) in active layer, then press Enter (Esc to cancel)."
                    ));
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                    self.edit.tool_workflow.picked_points.clear();
                    let prompt = match tool {
                        EditTool::Move => format!(
                            "Move ({} selected): Pick base point (1/2) or enter ΔE/ΔN/ΔZ and click Apply.",
                            targets.len()
                        ),
                        EditTool::Rotate => match self.edit.tool_params.rotate_mode {
                            RotateInputMode::AngleInput => format!(
                                "Rotate ({} selected): Pick base point to rotate by {:.2}°.",
                                targets.len(),
                                self.edit.tool_params.rotate_angle_deg
                            ),
                            RotateInputMode::TwoPickAngle => format!(
                                "Rotate ({} selected): Pick 3D rotation axis start point (1/2) (Esc: cancel).",
                                targets.len()
                            ),
                        },
                        EditTool::Scale => match self.edit.tool_params.scale_mode {
                            ScaleInputMode::TwoPickLine => format!(
                                "Scale ({} selected): Pick scale center point (1/3).",
                                targets.len()
                            ),
                            ScaleInputMode::FactorInput => format!(
                                "Scale ({} selected): Pick base point to scale XY={:.3}x (Z preserved).",
                                targets.len(),
                                self.edit.tool_params.scale_xy,
                            ),
                        },
                        _ => String::new(),
                    };
                    self.push_edit_tool_prompt(prompt);
                }
            }
            EditTool::Copy
            | EditTool::CopyDuplicate
            | EditTool::CopyCircular
            | EditTool::CopyParallel => {
                let targets = self.collect_visible_layer_entities_for_tool(
                    name,
                    &[
                        EditEntityKind::Point,
                        EditEntityKind::Polyline,
                        EditEntityKind::Text,
                    ],
                )?;
                if targets.is_empty() {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.edit.tool_workflow.duplicate_confirm_count = 0;
                    self.push_edit_tool_prompt(format!(
                        "{name}: Select 1 or more element(s) from any visible layer, then press Enter (Esc to cancel)."
                    ));
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                    self.edit.tool_workflow.picked_points.clear();
                    let prompt = match tool {
                        EditTool::Copy => format!(
                            "Copy ({} selected): Pick base point (1/2) or enter ΔE/ΔN/ΔZ & Count and click Apply (Esc to exit).",
                            targets.len()
                        ),
                        EditTool::CopyDuplicate => {
                            self.edit.tool_workflow.duplicate_confirm_count = targets.len();
                            let active_name = self
                                .active_edit_layer_name()
                                .unwrap_or("active layer")
                                .to_string();
                            format!(
                                "Duplicate: Confirm duplicating {} element(s) into '{active_name}'?",
                                targets.len()
                            )
                        }
                        EditTool::CopyCircular => format!(
                            "Copy Circular ({} selected): Pick rotation center point.",
                            targets.len()
                        ),
                        EditTool::CopyParallel => format!(
                            "Copy Parallel ({} selected): Pick reference base point (1/2) (Esc: cancel).",
                            targets.len()
                        ),
                        _ => String::new(),
                    };
                    self.push_edit_tool_prompt(prompt);
                }
            }
            EditTool::Continue => {
                self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                self.edit.tool_workflow.picked_points.clear();
                self.edit.tool_workflow.continue_target_polyline_id = None;
                self.edit.tool_workflow.continue_end = None;
                self.push_edit_tool_prompt(
                    "Continue: Click near an open string end to choose where to continue (Ctrl+Z/Backspace: undo point, Space/Enter: finish string, Esc: exit).",
                );
            }
            EditTool::Offset => {
                self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                self.edit.tool_workflow.picked_points.clear();
                self.edit.tool_workflow.offset_dialog_confirmed = false;
                self.edit.tool_workflow.offset_target_polyline = None;
                self.push_edit_tool_prompt(
                    "Offset: Set distance & options, then click OK (or press Space/Enter) to pick element.",
                );
            }
            EditTool::ExtendElement => {
                self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                self.edit.tool_workflow.picked_points.clear();
                self.edit.tool_workflow.extend_element_target_id = None;
                self.edit.tool_workflow.extend_element_is_polygon = false;
                self.edit.tool_workflow.extend_element_end = None;
                self.push_edit_tool_prompt(
                    "Extend: Click a line (straight extend) or polygon (expand from last vertex) in active layer (Esc to exit).",
                );
            }
            EditTool::BreakExplodeVertexGroup => {
                let count = self.edit_explode_vertex_groups_selected()?;
                if count > 0 {
                    self.finish_edit_tool_after_commit();
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(
                        "Explode Vertex Group: Select grouped vertices in active layer, then press Space/Enter (Esc to cancel).",
                    );
                }
            }
            EditTool::Connect => {
                let open_ids = self.collect_active_layer_open_polylines(name)?;
                if open_ids.len() < 2 {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(format!(
                        "Connect: Select 2 open strings in active layer ({} selected), then press Enter (Esc to cancel).",
                        open_ids.len()
                    ));
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                    self.edit.tool_workflow.picked_points.clear();
                    let prompt = match self.edit.tool_params.connect_mode {
                        ConnectInputMode::AutoNearest => {
                            "Connect: Press Enter or click Apply to join nearest endpoints (or switch to Pick Endpoints)."
                                .to_string()
                        }
                        ConnectInputMode::PickEndpoints => {
                            "Connect: Pick endpoint on first open string (1/2).".to_string()
                        }
                    };
                    self.push_edit_tool_prompt(prompt);
                }
            }
            EditTool::BreakAtPoint | EditTool::BreakBetweenPoints | EditTool::Subdivide => {
                if tool == EditTool::BreakAtPoint {
                    let exploded = self.edit_explode_vertex_groups_selected()?;
                    if exploded > 0 {
                        self.finish_edit_tool_after_commit();
                        return Ok(());
                    }
                }
                let polylines =
                    self.collect_active_layer_entities_for_tool(name, &[EditEntityKind::Polyline])?;
                if polylines.is_empty() {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(format!(
                        "{name}: Select string(s) in active layer, then press Space/Enter (Esc to cancel)."
                    ));
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                    self.edit.tool_workflow.picked_points.clear();
                    let prompt = match tool {
                        EditTool::BreakAtPoint => format!(
                            "Break At Point ({} string(s)): Pick break point on string.",
                            polylines.len()
                        ),
                        EditTool::BreakBetweenPoints => format!(
                            "Break Between Points ({} string(s)): Pick first break point (1/2).",
                            polylines.len()
                        ),
                        EditTool::Subdivide => format!(
                            "Subdivide ({} string(s)): Set max length L or segments N and click Apply (or press Space/Enter).",
                            polylines.len()
                        ),
                        _ => String::new(),
                    };
                    self.push_edit_tool_prompt(prompt);
                }
            }
            EditTool::Extend => {
                let open_ids = self.collect_active_layer_open_polylines(name)?;
                if open_ids.is_empty() {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(
                        "Extend: Select open string(s) in active layer, then press Enter (Esc to cancel).",
                    );
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                    self.edit.tool_workflow.picked_points.clear();
                    self.push_edit_tool_prompt(format!(
                        "Extend ({} open string(s)): Click boundary polyline element in viewport (Esc to cancel).",
                        open_ids.len()
                    ));
                }
            }
            EditTool::ProjectToSurface | EditTool::ProjectToRl | EditTool::ProjectByHeight => {
                self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                self.edit.tool_workflow.picked_points.clear();
                self.edit.tool_workflow.pending_cold_surface_confirm = None;
                self.edit.tool_workflow.project_dialog_confirmed = false;
                self.edit.tool_workflow.project_target_entity = None;
                self.edit.tool_workflow.project_pick_point = None;
                if tool == EditTool::ProjectToSurface {
                    let valid = self
                        .edit
                        .tool_params
                        .surface_target_id
                        .as_ref()
                        .is_some_and(|id| self.surfaces.iter().any(|s| s.id == *id));
                    if !valid {
                        self.edit.tool_params.surface_target_id = self
                            .surfaces
                            .iter()
                            .find(|s| !s.is_cold() && s.is_displayed())
                            .or_else(|| self.surfaces.iter().find(|s| !s.is_cold()))
                            .or_else(|| self.surfaces.first())
                            .map(|s| s.id.clone());
                    }
                }
                let prompt = match tool {
                    EditTool::ProjectToSurface => {
                        "Project To Surface: Set parameters and click OK (or Space/Enter), then click element and direction/side (Esc to exit)."
                    }
                    EditTool::ProjectByHeight => {
                        "Project By Height: Set ΔZ and angle, click OK (or Space/Enter), then click element and direction/side (Esc to exit)."
                    }
                    EditTool::ProjectToRl => {
                        "Project To RL: Set parameters and click OK (or Space/Enter), then click element and direction/side (Esc to exit)."
                    }
                    _ => "",
                };
                self.push_edit_tool_prompt(prompt);
            }
            EditTool::Drape => {
                let targets = self.collect_visible_layer_entities_for_tool(
                    name,
                    &[EditEntityKind::Point, EditEntityKind::Polyline],
                )?;
                if targets.is_empty() {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(format!(
                        "{name}: Select string(s) or point(s) from any visible layer, then press Enter (Esc to cancel)."
                    ));
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                    self.edit.tool_workflow.picked_points.clear();
                    self.edit.tool_workflow.pending_cold_surface_confirm = None;
                    let valid = self
                        .edit
                        .tool_params
                        .surface_target_id
                        .as_ref()
                        .is_some_and(|id| self.surfaces.iter().any(|s| s.id == *id));
                    if !valid {
                        self.edit.tool_params.surface_target_id = self
                            .surfaces
                            .iter()
                            .find(|s| !s.is_cold() && s.is_displayed())
                            .or_else(|| self.surfaces.iter().find(|s| !s.is_cold()))
                            .or_else(|| self.surfaces.first())
                            .map(|s| s.id.clone());
                    }
                    self.push_edit_tool_prompt(format!(
                        "Drape ({} element(s)): Choose reference surface and click Apply.",
                        targets.len()
                    ));
                }
            }
            EditTool::ConvertToPolygons | EditTool::ConvertToLines | EditTool::ConvertToPoints => {
                let targets = self.collect_active_layer_entities_for_tool(
                    name,
                    &[EditEntityKind::Point, EditEntityKind::Polyline],
                )?;
                if !targets.is_empty() {
                    let converted = match tool {
                        EditTool::ConvertToPolygons => {
                            self.edit_convert_entities_to_polygons(&targets)?
                        }
                        EditTool::ConvertToLines => {
                            self.edit_convert_entities_to_lines(&targets)?
                        }
                        EditTool::ConvertToPoints => {
                            self.edit_convert_entities_to_points(&targets)?
                        }
                        _ => 0,
                    };
                    if converted > 0 {
                        self.clear_viewport_selection();
                        self.finish_edit_tool_after_commit();
                        return Ok(());
                    }
                }
                self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                let prompt = match tool {
                    EditTool::ConvertToPolygons => {
                        "Convert To Polygons: Click a line to convert, or select 3+ points (Shift+click/box) and press Enter (Esc to exit)."
                    }
                    EditTool::ConvertToLines => {
                        "Convert To Lines: Click a polygon to convert, or select 2+ points (Shift+click/box) and press Enter (Esc to exit)."
                    }
                    EditTool::ConvertToPoints => {
                        "Convert To Points: Click a line or polygon to convert, or box-select and press Enter (Esc to exit)."
                    }
                    _ => "",
                };
                self.push_edit_tool_prompt(prompt);
            }
            _ => {}
        }
        Ok(())
    }

    fn finish_edit_tool_after_commit(&mut self) {
        self.edit.active_tool = EditTool::None;
        self.edit.tool_workflow.reset();
        self.edit.drafting_constraints.reset();
        if self.interaction_mode == InteractionMode::EditTool {
            self.interaction_mode = InteractionMode::Navigate;
        }
        self.analyse.clear_hover();
    }

    /// Resolve a snapped 3D point from viewport screen coordinates using Analyse snap rules
    /// (Vertex/Segment/Surface + fallback Plane Z=0) and feed it to the active E3/E4 edit tool.
    pub fn edit_tool_pick_point_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        snap_mode: SnapQueryMode,
    ) -> Result<bool, AppError> {
        if self.edit.active_tool == EditTool::Offset
            && self.edit.tool_workflow.phase == EditToolPhase::PickPoints
        {
            if !self.edit.tool_workflow.offset_dialog_confirmed {
                return Ok(false);
            }
            if self.edit.tool_workflow.offset_target_polyline.is_none() {
                if self.edit.active_layer_id.is_none() {
                    return Ok(false);
                }
                let Some(hit) = self.find_nearest_cad_element_hover(
                    screen_x, screen_y, viewport_w, viewport_h, false,
                )?
                else {
                    self.push_edit_tool_prompt(
                        "Offset: No line/polygon found at click. Click an element on any visible layer (Esc to exit).",
                    );
                    return Ok(false);
                };
                let is_loaded = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == hit.layer_id)
                    .is_some_and(|b| b.is_displayed() && b.raw_data.is_some());
                if !is_loaded
                    || !matches!(
                        hit.kind,
                        InspectedElementKind::Line | InspectedElementKind::Polygon
                    )
                {
                    self.feedback.push(
                        FeedbackLevel::Warn,
                        "Offset: click a visible line or polygon.",
                    );
                    return Ok(false);
                }
                self.edit.tool_workflow.offset_target_polyline =
                    Some((hit.layer_id.clone(), hit.element_id));
                self.push_edit_tool_prompt(format!(
                    "Offset (element #{} from '{}'): Move cursor to desired side and click to offset (Esc to cancel).",
                    hit.element_id, hit.layer_name
                ));
                return Ok(false);
            }
        }

        if matches!(
            self.edit.active_tool,
            EditTool::ProjectToRl | EditTool::ProjectByHeight | EditTool::ProjectToSurface
        ) && self.edit.tool_workflow.phase == EditToolPhase::PickPoints
        {
            if !self.edit.tool_workflow.project_dialog_confirmed {
                return Ok(false);
            }
            if self.edit.tool_workflow.project_target_entity.is_none() {
                if self.edit.active_layer_id.is_none() {
                    return Ok(false);
                }
                let Some(hit) = self.find_nearest_cad_element_hover(
                    screen_x, screen_y, viewport_w, viewport_h, false,
                )?
                else {
                    self.push_edit_tool_prompt(
                        "Project: No element found at click. Click a line, polygon, or point on any visible layer (Esc to exit).",
                    );
                    return Ok(false);
                };
                let is_loaded = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == hit.layer_id)
                    .is_some_and(|b| b.is_displayed() && b.raw_data.is_some());
                if !is_loaded {
                    self.feedback.push(
                        FeedbackLevel::Warn,
                        "Project: click a visible line, polygon, or point.",
                    );
                    return Ok(false);
                }
                let kind = match hit.kind {
                    InspectedElementKind::Line | InspectedElementKind::Polygon => {
                        EditEntityKind::Polyline
                    }
                    InspectedElementKind::Point => EditEntityKind::Point,
                    _ => {
                        self.feedback.push(
                            FeedbackLevel::Warn,
                            "Project: only Line, Polygon, and Point elements are supported.",
                        );
                        return Ok(false);
                    }
                };
                self.edit.tool_workflow.project_target_entity = Some(SourceEntityRef {
                    layer_id: hit.layer_id.clone(),
                    kind,
                    entity_id: hit.element_id,
                });
                self.edit.tool_workflow.project_pick_point = Some(hit.hit_point);
                self.push_edit_tool_prompt(format!(
                    "Project (element #{} from '{}'): Click desired projection direction/side to apply (Esc to exit).",
                    hit.element_id, hit.layer_name
                ));
                return Ok(false);
            }
        }

        if self.edit.active_tool == EditTool::ExtendElement
            && self.edit.tool_workflow.phase == EditToolPhase::PickPoints
            && self.edit.tool_workflow.extend_element_target_id.is_none()
        {
            let Some(active_id) = self.edit.active_layer_id.clone() else {
                return Ok(false);
            };
            let Some(hit) = self.find_nearest_cad_element_hover(
                screen_x, screen_y, viewport_w, viewport_h, false,
            )?
            else {
                self.push_edit_tool_prompt(
                    "Extend: No element found at click. Click a line or polygon in active layer (Esc to exit).",
                );
                return Ok(false);
            };
            if hit.layer_id != active_id {
                self.feedback.push(
                    FeedbackLevel::Warn,
                    "Extend: click a line or polygon in the active edit layer.",
                );
                return Ok(false);
            }
            match hit.kind {
                InspectedElementKind::Line => {
                    let chosen_end = self
                        .boundaries
                        .iter()
                        .find(|b| b.id == active_id)
                        .and_then(|b| b.raw_data.as_ref())
                        .and_then(|raw| {
                            EntitySnapshot::capture_from_raw(
                                raw,
                                EditEntityKind::Polyline,
                                hit.element_id,
                            )
                        })
                        .and_then(|(_, snap)| match snap {
                            EntitySnapshot::Polyline { polyline, .. } => {
                                Some(nearest_polyline_end(&polyline.vertices, hit.hit_point))
                            }
                            _ => None,
                        })
                        .unwrap_or(PolylineEnd::End);
                    self.edit.tool_workflow.extend_element_target_id = Some(hit.element_id);
                    self.edit.tool_workflow.extend_element_is_polygon = false;
                    self.edit.tool_workflow.extend_element_end = Some(chosen_end);
                    self.edit.tool_workflow.picked_points.clear();
                    self.push_edit_tool_prompt(format!(
                        "Extend Line #{}: Move cursor along segment azimuth/grade and click to extend (Esc to cancel).",
                        hit.element_id
                    ));
                }
                InspectedElementKind::Polygon => {
                    self.edit.tool_workflow.extend_element_target_id = Some(hit.element_id);
                    self.edit.tool_workflow.extend_element_is_polygon = true;
                    self.edit.tool_workflow.extend_element_end = None;
                    self.edit.tool_workflow.picked_points.clear();
                    self.push_edit_tool_prompt(format!(
                        "Extend Polygon #{}: Click new vertices from last vertex, Space/Enter to finish (Esc to cancel).",
                        hit.element_id
                    ));
                }
                InspectedElementKind::Point => {
                    self.push_edit_tool_prompt(
                        "Extend Vertex: belum tersedia. Pilih line atau polygon (Esc to exit).",
                    );
                }
                _ => {
                    self.feedback.push(
                        FeedbackLevel::Warn,
                        "Extend: only Line and Polygon are supported.",
                    );
                }
            }
            return Ok(false);
        }

        if self.edit.active_tool == EditTool::Extend
            && self.edit.tool_workflow.phase == EditToolPhase::PickPoints
        {
            let Some(hit) = self.find_nearest_cad_element_hover(
                screen_x, screen_y, viewport_w, viewport_h, false,
            )?
            else {
                self.push_edit_tool_prompt(
                    "Extend: No boundary polyline found at click. Click a polyline element (Esc to cancel).",
                );
                return Ok(false);
            };
            if !matches!(
                hit.kind,
                InspectedElementKind::Line | InspectedElementKind::Polygon
            ) {
                self.feedback.push(
                    FeedbackLevel::Warn,
                    "Extend: clicked element is not a polyline boundary.",
                );
                return Ok(false);
            }
            let count = self.edit_extend_selected_to_element(
                &hit.layer_id,
                hit.element_id,
                None,
                Some(hit.hit_point),
            )?;
            if count > 0 {
                self.finish_edit_tool_after_commit();
                return Ok(true);
            }
            return Ok(false);
        }

        let Some(picked) = self.resolve_analyse_pick_screen_f64(
            screen_x, screen_y, viewport_w, viewport_h, snap_mode,
        )?
        else {
            return Ok(false);
        };
        let resolved = self.resolve_point_with_drafting_constraints(
            self.drafting_reference_point(),
            picked.position,
        )?;
        let committed = self.edit_tool_handle_picked_point(resolved)?;
        if committed {
            self.edit.drafting_constraints.reset();
        }
        Ok(committed)
    }

    /// Feed a world `f64` point into the active E3 edit tool state machine.
    /// Returns `Ok(true)` if the tool completed and committed an `EditChangeSet`.
    pub fn edit_tool_handle_picked_point(&mut self, point: Vec3) -> Result<bool, AppError> {
        if !point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Picked point coordinates must be finite.".to_string(),
            ));
        }
        if self.edit.tool_workflow.phase != EditToolPhase::PickPoints {
            return Ok(false);
        }

        let tool = self.edit.active_tool;
        match tool {
            EditTool::Move => {
                if self.edit.tool_workflow.picked_points.is_empty() {
                    self.edit.tool_workflow.picked_points.push(point);
                    self.push_edit_tool_prompt(
                        "Move: Pick destination point (2/2) (S: vertex, E: segment, Esc: cancel).",
                    );
                    Ok(false)
                } else {
                    let from = self.edit.tool_workflow.picked_points[0];
                    let delta = LocalFrame::new(from).to_local(point);
                    self.edit.tool_params.move_delta = [delta.x, delta.y, delta.z];
                    let _ = self.edit_move_selected(delta)?;
                    self.finish_edit_tool_after_commit();
                    Ok(true)
                }
            }
            EditTool::Copy => {
                if self.edit.tool_workflow.picked_points.is_empty() {
                    self.edit.tool_workflow.picked_points.push(point);
                    self.push_edit_tool_prompt(format!(
                        "Copy (count={}): Pick destination point — click repeatedly to place more copies (Backspace: re-pick base, Esc: exit).",
                        self.edit.tool_params.copy_count
                    ));
                    Ok(false)
                } else {
                    let from = self.edit.tool_workflow.picked_points[0];
                    let delta = LocalFrame::new(from).to_local(point);
                    self.edit.tool_params.copy_delta = [delta.x, delta.y, delta.z];
                    let count = self.edit.tool_params.copy_count.max(1);
                    let created = self.edit_copy_duplicate_selected(delta, count)?;
                    self.push_edit_tool_prompt(format!(
                        "Copy: Placed {} element(s). Click next destination point (Backspace: re-pick base, Esc: exit).",
                        created.len()
                    ));
                    Ok(true)
                }
            }
            EditTool::CopyDuplicate => Ok(false),
            EditTool::CopyCircular => {
                let count = self.edit.tool_params.circular_count;
                let total_angle = self.edit.tool_params.circular_total_angle_deg;
                let rotate_elems = self.edit.tool_params.circular_rotate_elements;
                let _ =
                    self.edit_copy_circular_selected(point, count, total_angle, rotate_elems)?;
                self.finish_edit_tool_after_commit();
                Ok(true)
            }
            EditTool::CopyParallel => {
                let picked_len = self.edit.tool_workflow.picked_points.len();
                if picked_len == 0 {
                    self.edit.tool_workflow.picked_points.push(point);
                    self.push_edit_tool_prompt(
                        "Copy Parallel: Pick direction point (2/2) (S: vertex, E: segment, Esc: cancel).",
                    );
                    Ok(false)
                } else {
                    let base = self.edit.tool_workflow.picked_points[0];
                    let d_local = LocalFrame::new(base).to_local(point);
                    if d_local.x.hypot(d_local.y) <= 1e-12 {
                        return Err(AppError::InvalidParameter(
                            "Copy Parallel: direction point must differ from base point in XY."
                                .to_string(),
                        ));
                    }
                    if picked_len == 1 {
                        self.edit.tool_workflow.picked_points.push(point);
                    } else {
                        self.edit.tool_workflow.picked_points[1] = point;
                    }
                    self.push_edit_tool_prompt(
                        "Copy Parallel: Direction locked. Set Distance (m) and Copies (N), then click Apply or press Enter (Backspace: re-pick, Esc: cancel).",
                    );
                    Ok(false)
                }
            }
            EditTool::Rotate => match self.edit.tool_params.rotate_mode {
                RotateInputMode::AngleInput => {
                    let angle = self.edit.tool_params.rotate_angle_deg;
                    let _ = self.edit_rotate_selected(point, angle)?;
                    self.finish_edit_tool_after_commit();
                    Ok(true)
                }
                RotateInputMode::TwoPickAngle => {
                    let picked_len = self.edit.tool_workflow.picked_points.len();
                    if picked_len == 0 {
                        self.edit.tool_workflow.picked_points.push(point);
                        self.push_edit_tool_prompt(
                            "Rotate (3D Axis): Pick rotation axis end point (2/2) (Esc: cancel).",
                        );
                        Ok(false)
                    } else if picked_len == 1 {
                        let axis_p1 = self.edit.tool_workflow.picked_points[0];
                        if LocalFrame::new(axis_p1).to_local(point).length() <= 1e-12 {
                            return Err(AppError::InvalidParameter(
                                "Rotate (3D Axis): axis end point must differ from start point."
                                    .to_string(),
                            ));
                        }
                        self.edit.tool_workflow.picked_points.push(point);
                        self.push_edit_tool_prompt(
                            "Rotate (3D Axis): Axis locked. Enter Angle (°) and click Apply/Enter, or click 3rd point in viewport (Backspace: re-pick, Esc: cancel).",
                        );
                        Ok(false)
                    } else {
                        let axis_p1 = self.edit.tool_workflow.picked_points[0];
                        let axis_p2 = self.edit.tool_workflow.picked_points[1];
                        let angle_deg =
                            self.compute_axis_rotation_angle_for_selected(axis_p1, axis_p2, point)?;
                        self.edit.tool_params.rotate_angle_deg = angle_deg;
                        let _ =
                            self.edit_rotate_around_axis_selected(axis_p1, axis_p2, angle_deg)?;
                        self.finish_edit_tool_after_commit();
                        Ok(true)
                    }
                }
            },
            EditTool::Scale => match self.edit.tool_params.scale_mode {
                ScaleInputMode::FactorInput => {
                    let sxy = self.edit.tool_params.scale_xy;
                    // Scale operates in XY only (elevation Z preserved).
                    let _ = self.edit_scale_selected(point, sxy, 1.0)?;
                    self.finish_edit_tool_after_commit();
                    Ok(true)
                }
                ScaleInputMode::TwoPickLine => {
                    let picked_len = self.edit.tool_workflow.picked_points.len();
                    if picked_len == 0 {
                        self.edit.tool_workflow.picked_points.push(point);
                        self.push_edit_tool_prompt(
                            "Scale: Pick 1:1 reference point (2/3) (Esc: cancel).",
                        );
                        Ok(false)
                    } else if picked_len == 1 {
                        let base = self.edit.tool_workflow.picked_points[0];
                        let r_vec = LocalFrame::new(base).to_local(point);
                        if r_vec.x * r_vec.x + r_vec.y * r_vec.y <= 1e-24 {
                            return Err(AppError::InvalidParameter(
                                "Reference point must not coincide with scale center in XY."
                                    .to_string(),
                            ));
                        }
                        self.edit.tool_workflow.picked_points.push(point);
                        self.push_edit_tool_prompt(
                            "Scale: Move cursor along reference line and click target scale point (3/3) (Esc: cancel).",
                        );
                        Ok(false)
                    } else {
                        let base = self.edit.tool_workflow.picked_points[0];
                        let ref_pt = self.edit.tool_workflow.picked_points[1];
                        let factor = compute_scale_factor_along_line(base, ref_pt, point)?;
                        self.edit.tool_params.scale_xy = factor;
                        // Scale operates in XY only (elevation Z preserved).
                        let _ = self.edit_scale_selected(base, factor, 1.0)?;
                        self.finish_edit_tool_after_commit();
                        Ok(true)
                    }
                }
            },
            EditTool::Continue => {
                if self
                    .edit
                    .tool_workflow
                    .continue_target_polyline_id
                    .is_none()
                {
                    let Some((nearest_id, chosen_end, _end_pos)) =
                        self.find_nearest_open_polyline_end(point)?
                    else {
                        self.push_edit_tool_prompt(
                            "Continue: No open strings found in active edit layer (Esc to exit).",
                        );
                        return Ok(false);
                    };
                    self.edit.tool_workflow.continue_target_polyline_id = Some(nearest_id);
                    self.edit.tool_workflow.continue_end = Some(chosen_end);
                    let end_label = match chosen_end {
                        PolylineEnd::Start => "start",
                        PolylineEnd::End => "end",
                    };
                    self.push_edit_tool_prompt(format!(
                        "Continue (open string #{nearest_id} from {end_label}): Click next vertex, Ctrl+Z/Backspace undo point, Space/Enter finish string, Esc exit."
                    ));
                    return Ok(false);
                }
                self.edit.tool_workflow.picked_points.push(point);
                let n = self.edit.tool_workflow.picked_points.len();
                self.push_edit_tool_prompt(format!(
                    "Continue: {n} point(s) queued. Pick next point, Ctrl+Z/Backspace undo point, Space/Enter finish string, Esc exit."
                ));
                Ok(false)
            }
            EditTool::ProjectToRl | EditTool::ProjectByHeight | EditTool::ProjectToSurface => {
                if !self.edit.tool_workflow.project_dialog_confirmed {
                    return Ok(false);
                }
                if let Some(target) = self.edit.tool_workflow.project_target_entity.clone() {
                    let active_id = self.edit.active_layer_id.clone().ok_or_else(|| {
                        AppError::InvalidParameter("No active edit session.".to_string())
                    })?;
                    let side = match target.kind {
                        EditEntityKind::Polyline => {
                            let Some((_, EntitySnapshot::Polyline { polyline, .. })) = self
                                .capture_source_snapshot(
                                    &target.layer_id,
                                    EditEntityKind::Polyline,
                                    target.entity_id,
                                )
                            else {
                                self.edit.tool_workflow.project_target_entity = None;
                                self.edit.tool_workflow.project_pick_point = None;
                                return Ok(false);
                            };
                            offset_side_from_point_xy(&polyline.vertices, polyline.closed, point)
                        }
                        _ => OffsetSide::Outward,
                    };
                    let ref_point = self.edit.tool_workflow.project_pick_point.or(Some(point));
                    let angle_deg = self.edit.tool_params.project_angle_deg;
                    let create_new = self.edit.tool_params.project_output_mode
                        == ElementOutputMode::CreateNew
                        || target.layer_id != active_id;
                    self.edit.tool_params.project_angle_side = side;
                    if tool == EditTool::ProjectToRl {
                        let rl = self.edit.tool_params.project_rl;
                        self.edit_project_single_entity_to_rl_from_layer(
                            &target.layer_id,
                            target.kind,
                            target.entity_id,
                            rl,
                            angle_deg,
                            side,
                            ref_point,
                            create_new,
                        )?;
                    } else if tool == EditTool::ProjectByHeight {
                        let dz = self.edit.tool_params.project_height_delta_z;
                        self.edit_project_single_entity_by_height_from_layer(
                            &target.layer_id,
                            target.kind,
                            target.entity_id,
                            dz,
                            angle_deg,
                            side,
                            create_new,
                        )?;
                    } else {
                        let surface_id = self
                            .edit
                            .tool_params
                            .surface_target_id
                            .clone()
                            .ok_or_else(|| {
                                AppError::InvalidParameter(
                                    "Project To Surface: select a reference surface first."
                                        .to_string(),
                                )
                            })?;
                        self.edit_project_single_entity_to_surface_from_layer(
                            &target.layer_id,
                            target.kind,
                            target.entity_id,
                            &surface_id,
                            angle_deg,
                            side,
                            ref_point,
                            create_new,
                        )?;
                    }
                    self.edit.tool_workflow.project_target_entity = None;
                    self.edit.tool_workflow.project_pick_point = None;
                    self.push_edit_tool_prompt(format!(
                        "Projected element #{}. Click next element to project (Esc to exit).",
                        target.entity_id
                    ));
                    return Ok(false);
                }
                Ok(false)
            }
            EditTool::Offset => {
                if !self.edit.tool_workflow.offset_dialog_confirmed {
                    return Ok(false);
                }
                if let Some((src_layer_id, eid)) =
                    self.edit.tool_workflow.offset_target_polyline.clone()
                {
                    let active_id = self.edit.active_layer_id.clone().ok_or_else(|| {
                        AppError::InvalidParameter("No active edit session.".to_string())
                    })?;
                    let side = {
                        let Some((_, EntitySnapshot::Polyline { polyline, .. })) = self
                            .capture_source_snapshot(&src_layer_id, EditEntityKind::Polyline, eid)
                        else {
                            self.edit.tool_workflow.offset_target_polyline = None;
                            return Ok(false);
                        };
                        offset_side_from_point_xy(&polyline.vertices, polyline.closed, point)
                    };
                    let d = self.edit.tool_params.offset_distance;
                    let dz = self.edit.tool_params.offset_delta_z;
                    let output_mode = if src_layer_id != active_id {
                        ElementOutputMode::CreateNew
                    } else {
                        self.edit.tool_params.offset_output_mode
                    };
                    self.edit.tool_params.offset_side = side;
                    self.edit_offset_single_polyline_from_layer(
                        &src_layer_id,
                        eid,
                        d,
                        side,
                        dz,
                        output_mode,
                    )?;
                    self.edit.tool_workflow.offset_target_polyline = None;
                    self.push_edit_tool_prompt(
                        "Offset applied. Click next line/polygon to offset (Esc to exit).",
                    );
                    return Ok(true);
                }
                Ok(false)
            }
            EditTool::ExtendElement => {
                let Some(eid) = self.edit.tool_workflow.extend_element_target_id else {
                    return Ok(false);
                };
                if self.edit.tool_workflow.extend_element_is_polygon {
                    self.edit.tool_workflow.picked_points.push(point);
                    let n = self.edit.tool_workflow.picked_points.len();
                    self.push_edit_tool_prompt(format!(
                        "Extend Polygon #{eid}: {n} vertex(es) queued. Pick next vertex, Backspace undo, Space/Enter finish, Esc cancel."
                    ));
                    Ok(false)
                } else {
                    let end = self
                        .edit
                        .tool_workflow
                        .extend_element_end
                        .unwrap_or(PolylineEnd::End);
                    self.edit_extend_element_line(eid, end, point)?;
                    self.edit.tool_workflow.extend_element_target_id = None;
                    self.edit.tool_workflow.extend_element_end = None;
                    self.edit.tool_workflow.picked_points.clear();
                    self.push_edit_tool_prompt(
                        "Line extended. Click next line/polygon to extend (Esc to exit).",
                    );
                    Ok(true)
                }
            }
            EditTool::Connect => {
                if self.edit.tool_params.connect_mode == ConnectInputMode::AutoNearest {
                    let _ = self.edit_connect_selected(ConnectEndpoints::AutoNearest)?;
                    self.finish_edit_tool_after_commit();
                    Ok(true)
                } else if self.edit.tool_workflow.picked_points.is_empty() {
                    self.edit.tool_workflow.picked_points.push(point);
                    self.push_edit_tool_prompt(
                        "Connect: Pick endpoint on second open string (2/2).",
                    );
                    Ok(false)
                } else {
                    let p1 = self.edit.tool_workflow.picked_points[0];
                    let p2 = point;
                    let open_ids = self.collect_active_layer_open_polylines("Connect")?;
                    if open_ids.len() < 2 {
                        return Err(AppError::InvalidParameter(
                            "Connect requires 2 selected open strings in active layer.".to_string(),
                        ));
                    }
                    let (active_id, _) = self.active_layer_name_owned()?;
                    let raw = self
                        .boundaries
                        .iter()
                        .find(|b| b.id == active_id)
                        .and_then(|b| b.raw_data.as_ref())
                        .ok_or(AppError::LayerNotFound(active_id))?;
                    let first_end = EntitySnapshot::capture_from_raw(
                        raw,
                        EditEntityKind::Polyline,
                        open_ids[0],
                    )
                    .and_then(|(_, s)| match s {
                        EntitySnapshot::Polyline { polyline, .. } => {
                            Some(nearest_polyline_end(&polyline.vertices, p1))
                        }
                        _ => None,
                    })
                    .unwrap_or(PolylineEnd::End);
                    let second_end = EntitySnapshot::capture_from_raw(
                        raw,
                        EditEntityKind::Polyline,
                        open_ids[1],
                    )
                    .and_then(|(_, s)| match s {
                        EntitySnapshot::Polyline { polyline, .. } => {
                            Some(nearest_polyline_end(&polyline.vertices, p2))
                        }
                        _ => None,
                    })
                    .unwrap_or(PolylineEnd::Start);
                    let _ = self.edit_connect_selected(ConnectEndpoints::Specified {
                        first_end,
                        second_end,
                    })?;
                    self.finish_edit_tool_after_commit();
                    Ok(true)
                }
            }
            EditTool::BreakAtPoint => {
                let _ = self.edit_break_at_point_selected(point)?;
                self.finish_edit_tool_after_commit();
                Ok(true)
            }
            EditTool::BreakBetweenPoints => {
                if self.edit.tool_workflow.picked_points.is_empty() {
                    self.edit.tool_workflow.picked_points.push(point);
                    self.push_edit_tool_prompt(
                        "Break Between Points: Pick second break point (2/2) (Esc: cancel).",
                    );
                    Ok(false)
                } else {
                    let point_a = self.edit.tool_workflow.picked_points[0];
                    let _ = self.edit_break_between_points_selected(point_a, point)?;
                    self.finish_edit_tool_after_commit();
                    Ok(true)
                }
            }
            _ => Ok(false),
        }
    }

    /// Pop the last queued point during `Continue` or `ExtendElement` polygon (`Backspace`).
    pub fn edit_tool_pop_draft_point(&mut self) {
        if self.edit.active_tool == EditTool::Continue
            && self.edit.tool_workflow.picked_points.pop().is_some()
        {
            if self.edit.tool_workflow.picked_points.is_empty() {
                self.edit.tool_workflow.continue_end = None;
            }
            let n = self.edit.tool_workflow.picked_points.len();
            self.status_message = format!("Continue: {n} point(s) remaining.");
        } else if self.edit.active_tool == EditTool::ExtendElement
            && self.edit.tool_workflow.extend_element_is_polygon
            && self.edit.tool_workflow.picked_points.pop().is_some()
        {
            let n = self.edit.tool_workflow.picked_points.len();
            self.status_message = format!("Extend Polygon: {n} point(s) remaining.");
        } else if self.edit.active_tool == EditTool::Copy
            && self.edit.tool_workflow.picked_points.pop().is_some()
        {
            self.push_edit_tool_prompt(
                "Copy: Pick base point (1/2) or enter ΔE/ΔN/ΔZ & Count and click Apply (Esc to exit).",
            );
        } else if self.edit.active_tool == EditTool::CopyParallel
            && self.edit.tool_workflow.picked_points.pop().is_some()
        {
            let prompt = if self.edit.tool_workflow.picked_points.is_empty() {
                "Copy Parallel: Pick reference base point (1/2) (Esc: cancel)."
            } else {
                "Copy Parallel: Pick direction point (2/2) (S: vertex, E: segment, Esc: cancel)."
            };
            self.push_edit_tool_prompt(prompt);
        } else if self.edit.active_tool == EditTool::Rotate
            && self.edit.tool_params.rotate_mode == RotateInputMode::TwoPickAngle
            && self.edit.tool_workflow.picked_points.pop().is_some()
        {
            let prompt = if self.edit.tool_workflow.picked_points.is_empty() {
                "Rotate (3D Axis): Pick rotation axis start point (1/2) (Esc: cancel)."
            } else {
                "Rotate (3D Axis): Pick rotation axis end point (2/2) (Esc: cancel)."
            };
            self.push_edit_tool_prompt(prompt);
        }
    }

    /// Confirm the `Offset` parameter dialog (`OK` / `Space` / `Enter`) and enter the
    /// persistent pick-element -> pick-side loop.
    pub fn edit_tool_confirm_offset_dialog(&mut self) -> Result<(), AppError> {
        let d = self.edit.tool_params.offset_distance;
        let dz = self.edit.tool_params.offset_delta_z;
        if !d.is_finite() || d < 0.0 {
            return Err(AppError::InvalidParameter(format!(
                "Offset distance must be finite and >= 0.0, got {d}."
            )));
        }
        if !dz.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Offset Δz must be finite, got {dz}."
            )));
        }
        self.edit.tool_workflow.offset_dialog_confirmed = true;
        self.edit.tool_workflow.offset_target_polyline = None;
        self.push_edit_tool_prompt(
            "Offset: Click a line or polygon on any visible layer, then click target side (Esc to exit).",
        );
        Ok(())
    }

    /// Confirm the `Project` (`To RL` / `To Surface`) parameter dialog (`OK` / `Space` / `Enter`)
    /// and enter the persistent pick-element -> pick-direction loop until `Esc`.
    pub fn edit_tool_confirm_project_dialog(
        &mut self,
        confirm_cold_hydrate: bool,
    ) -> Result<(), AppError> {
        let angle = self.edit.tool_params.project_angle_deg;
        if !angle.is_finite() || angle <= 0.0 || angle > 90.0 {
            return Err(AppError::InvalidParameter(format!(
                "Project angle must be in (0°, 90°], got {angle}."
            )));
        }
        match self.edit.active_tool {
            EditTool::ProjectToRl => {
                let rl = self.edit.tool_params.project_rl;
                if !rl.is_finite() {
                    return Err(AppError::InvalidParameter(format!(
                        "Project target RL must be finite, got {rl}."
                    )));
                }
                self.edit.tool_workflow.project_dialog_confirmed = true;
                self.edit.tool_workflow.project_target_entity = None;
                self.edit.tool_workflow.project_pick_point = None;
                self.push_edit_tool_prompt(format!(
                    "Project To RL ({rl:.2} m, {angle:.1}°): Click an element on any visible layer, then click direction/side (Esc to exit)."
                ));
                Ok(())
            }
            EditTool::ProjectByHeight => {
                let dz = self.edit.tool_params.project_height_delta_z;
                if !dz.is_finite() {
                    return Err(AppError::InvalidParameter(format!(
                        "Project height ΔZ must be finite, got {dz}."
                    )));
                }
                self.edit.tool_workflow.project_dialog_confirmed = true;
                self.edit.tool_workflow.project_target_entity = None;
                self.edit.tool_workflow.project_pick_point = None;
                self.push_edit_tool_prompt(format!(
                    "Project By Height ({dz:+.2} m, {angle:.1}°): Click an element on any visible layer, then click direction/side (Esc to exit)."
                ));
                Ok(())
            }
            EditTool::ProjectToSurface => {
                let surface_id =
                    self.edit
                        .tool_params
                        .surface_target_id
                        .clone()
                        .ok_or_else(|| {
                            AppError::InvalidParameter(
                                "Project To Surface: select a reference surface first.".to_string(),
                            )
                        })?;
                let (surf_name, is_cold) = {
                    let surf = self
                        .surfaces
                        .iter()
                        .find(|s| s.id == surface_id)
                        .ok_or_else(|| AppError::LayerNotFound(surface_id.clone()))?;
                    (
                        surf.name.clone(),
                        surf.is_cold() || surf.tin.is_none() || surf.bvh.is_none(),
                    )
                };
                if is_cold {
                    if !confirm_cold_hydrate {
                        let msg = format!(
                            "Project To Surface: surface '{surf_name}' is Cold (not loaded in memory). Confirm loading before continuing."
                        );
                        self.status_message = msg.clone();
                        self.feedback.push(FeedbackLevel::Warn, msg.clone());
                        return Err(AppError::InvalidParameter(msg));
                    }
                    self.hydrate_surface_layer(&surface_id)?;
                }
                self.edit.tool_workflow.pending_cold_surface_confirm = None;
                self.edit.tool_workflow.project_dialog_confirmed = true;
                self.edit.tool_workflow.project_target_entity = None;
                self.push_edit_tool_prompt(format!(
                    "Project To Surface ('{surf_name}', {angle:.1}°): Click an element on any visible layer, then click direction/side (Esc to exit)."
                ));
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Finish the interactive `Continue` tool for the current open string, committing all queued
    /// vertices as ONE `EditChangeSet`, and stay in `Continue` mode for the next open string.
    pub fn edit_tool_finish_continue(&mut self) -> Result<Option<u64>, AppError> {
        if self.edit.active_tool != EditTool::Continue {
            return Ok(None);
        }
        let Some(target_id) = self.edit.tool_workflow.continue_target_polyline_id else {
            self.push_edit_tool_prompt(
                "Continue: Click near an open string first (open strings only, Esc to exit).",
            );
            return Ok(None);
        };
        let points = self.edit.tool_workflow.picked_points.clone();
        if points.is_empty() {
            self.push_edit_tool_prompt("Continue: Pick at least 1 point before finishing.");
            return Ok(None);
        }
        let end = self.edit.tool_workflow.continue_end;
        let entity_id = self.edit_continue_or_create(Some(target_id), end, &points, false, None)?;
        // Persistent Continue mode: reset current string state and stay ready for next open string.
        self.edit.tool_workflow.picked_points.clear();
        self.edit.tool_workflow.continue_target_polyline_id = None;
        self.edit.tool_workflow.continue_end = None;
        self.push_edit_tool_prompt(format!(
            "Continued open string #{entity_id}. Click near another open string to continue (Esc to exit)."
        ));
        Ok(Some(entity_id))
    }

    /// Finish the interactive `ExtendElement` polygon append workflow and stay in `ExtendElement` mode.
    pub fn edit_tool_finish_extend_polygon(&mut self) -> Result<Option<u64>, AppError> {
        if self.edit.active_tool != EditTool::ExtendElement
            || !self.edit.tool_workflow.extend_element_is_polygon
        {
            return Ok(None);
        }
        let Some(eid) = self.edit.tool_workflow.extend_element_target_id else {
            return Ok(None);
        };
        let points = self.edit.tool_workflow.picked_points.clone();
        if points.is_empty() {
            self.push_edit_tool_prompt("Extend Polygon: Pick at least 1 vertex before finishing.");
            return Ok(None);
        }
        self.edit_extend_element_polygon(eid, &points)?;
        self.edit.tool_workflow.picked_points.clear();
        self.edit.tool_workflow.extend_element_target_id = None;
        self.edit.tool_workflow.extend_element_is_polygon = false;
        self.push_edit_tool_prompt(format!(
            "Extended polygon #{eid}. Click next line/polygon to extend (Esc to exit)."
        ));
        Ok(Some(eid))
    }

    /// Find the open polyline in the active edit layer whose start or end vertex is closest to `pick`.
    fn find_nearest_open_polyline_end(
        &self,
        pick: Vec3,
    ) -> Result<Option<(u64, PolylineEnd, Vec3)>, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let frame = LocalFrame::new(pick);
        let mut best: Option<(u64, PolylineEnd, Vec3, f64)> = None;
        for (idx, poly) in raw.strings.polylines.iter().enumerate() {
            if poly.closed || poly.vertices.len() < 2 {
                continue;
            }
            let eid = raw
                .entity_ids
                .polyline_ids
                .get(idx)
                .copied()
                .filter(|&v| v > 0)
                .unwrap_or((idx + 1) as u64);
            let first = poly.vertices[0];
            let last = poly.vertices[poly.vertices.len() - 1];
            let d_start = frame.to_local_2d(first.xy()).length_sq();
            let d_end = frame.to_local_2d(last.xy()).length_sq();
            let (end, pos, d2) = if d_start <= d_end {
                (PolylineEnd::Start, first, d_start)
            } else {
                (PolylineEnd::End, last, d_end)
            };
            if best.is_none_or(|(_, _, _, bd)| d2 < bd) {
                best = Some((eid, end, pos, d2));
            }
        }
        Ok(best.map(|(id, end, pos, _)| (id, end, pos)))
    }

    /// Compute real-time `f64` live preview geometry for interactive Elements tools.
    pub fn compute_edit_tool_live_preview(&self) -> EditToolLivePreview {
        let mut preview = EditToolLivePreview::default();
        if !self.is_edit_session_active()
            || self.edit.tool_workflow.phase != EditToolPhase::PickPoints
        {
            return preview;
        }
        let hover = self.edit.tool_workflow.live_hover_point;
        let picked = &self.edit.tool_workflow.picked_points;
        // CopyParallel & 3D-Axis Rotate keep showing locked preview after Pick 2 even when cursor moves to the dialog.
        let keep_preview_without_hover = picked.len() >= 2
            && (self.edit.active_tool == EditTool::CopyParallel
                || (self.edit.active_tool == EditTool::Rotate
                    && self.edit.tool_params.rotate_mode == RotateInputMode::TwoPickAngle));
        if hover.is_none() && !keep_preview_without_hover {
            return preview;
        }
        let Some(active_id) = self.edit.active_layer_id.as_deref() else {
            return preview;
        };
        let Some(raw) = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
        else {
            return preview;
        };

        let collect_selected_snaps = || -> Vec<EntitySnapshot> {
            let mut out = Vec::new();
            for sel in &self.element_inspect.selected_elements {
                if sel.layer_id != active_id {
                    continue;
                }
                let kind = match sel.kind {
                    InspectedElementKind::Point => EditEntityKind::Point,
                    InspectedElementKind::Line | InspectedElementKind::Polygon => {
                        EditEntityKind::Polyline
                    }
                    InspectedElementKind::Text => EditEntityKind::Text,
                    _ => continue,
                };
                if let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, sel.element_id)
                {
                    out.push(snap);
                }
            }
            out
        };

        let collect_visible_selected_snaps = || -> Vec<EntitySnapshot> {
            let mut out = Vec::new();
            for sel in &self.element_inspect.selected_elements {
                let Some(src_raw) = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == sel.layer_id && b.is_displayed())
                    .and_then(|b| b.raw_data.as_ref())
                else {
                    continue;
                };
                let kind = match sel.kind {
                    InspectedElementKind::Point => EditEntityKind::Point,
                    InspectedElementKind::Line | InspectedElementKind::Polygon => {
                        EditEntityKind::Polyline
                    }
                    InspectedElementKind::Text => EditEntityKind::Text,
                    _ => continue,
                };
                if let Some((_, snap)) =
                    EntitySnapshot::capture_from_raw(src_raw, kind, sel.element_id)
                {
                    out.push(snap);
                }
            }
            out
        };

        if self.edit.active_tool == EditTool::CopyParallel {
            let target_dir_pt = if picked.len() >= 2 {
                Some(picked[1])
            } else {
                hover
            };
            if let (Some(&base), Some(dir_pt)) = (picked.first(), target_dir_pt) {
                preview.guides.push((base, dir_pt));
                let d_local = LocalFrame::new(base).to_local(dir_pt);
                let len_xy = d_local.x.hypot(d_local.y);
                let dist = self.edit.tool_params.parallel_distance;
                if len_xy > 1e-12 && dist.is_finite() && dist > 0.0 {
                    let step = Vec3::new(
                        (d_local.x / len_xy) * dist,
                        (d_local.y / len_xy) * dist,
                        0.0,
                    );
                    let count = self.edit.tool_params.parallel_count.clamp(1, 50);
                    for snap in collect_visible_selected_snaps() {
                        match snap {
                            EntitySnapshot::Point { position, .. } => {
                                if let Ok(copies) = linear_array(&[position], step, count) {
                                    for c in copies {
                                        if let Some(&p) = c.first() {
                                            preview.points.push(p);
                                        }
                                    }
                                }
                            }
                            EntitySnapshot::Polyline { polyline, .. } => {
                                if let Ok(copies) = linear_array(&polyline.vertices, step, count) {
                                    for c in copies {
                                        preview.polylines.push((c, polyline.closed));
                                    }
                                }
                            }
                            EntitySnapshot::Text { annotation, .. } => {
                                if let Ok(copies) =
                                    linear_array(&[annotation.position], step, count)
                                {
                                    for c in copies {
                                        if let Some(&p) = c.first() {
                                            preview.points.push(p);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    preview.hud_label = Some(format!(
                        "Copy Parallel ×{}  d={:.2} m (ΔZ=0)",
                        self.edit.tool_params.parallel_count, dist
                    ));
                }
            }
            return preview;
        }

        if self.edit.active_tool == EditTool::Rotate
            && self.edit.tool_params.rotate_mode == RotateInputMode::TwoPickAngle
        {
            if picked.len() == 1 {
                if let Some(h) = hover {
                    preview.guides.push((picked[0], h));
                }
            } else if picked.len() >= 2 {
                let axis_p1 = picked[0];
                let axis_p2 = picked[1];
                preview.guides.push((axis_p1, axis_p2));
                let snaps = collect_selected_snaps();
                let angle_deg = if let Some(h) = hover {
                    compute_axis_angle_from_snapshots(axis_p1, axis_p2, &snaps, h)
                        .unwrap_or(self.edit.tool_params.rotate_angle_deg)
                } else {
                    self.edit.tool_params.rotate_angle_deg
                };
                if angle_deg.is_finite() {
                    for snap in &snaps {
                        match snap {
                            EntitySnapshot::Point { position, .. } => {
                                if let Ok(p) =
                                    rotate_around_axis_point(*position, axis_p1, axis_p2, angle_deg)
                                {
                                    preview.points.push(p);
                                }
                            }
                            EntitySnapshot::Polyline { polyline, .. } => {
                                if let Ok(v) = rotate_around_axis_points(
                                    &polyline.vertices,
                                    axis_p1,
                                    axis_p2,
                                    angle_deg,
                                ) {
                                    preview.polylines.push((v, polyline.closed));
                                }
                            }
                            EntitySnapshot::Text { annotation, .. } => {
                                if let Ok(p) = rotate_around_axis_point(
                                    annotation.position,
                                    axis_p1,
                                    axis_p2,
                                    angle_deg,
                                ) {
                                    preview.points.push(p);
                                }
                            }
                        }
                    }
                    preview.hud_label = Some(format!("Rotate Axis {angle_deg:+.2}°"));
                }
            }
            return preview;
        }

        let Some(hover) = hover else {
            return preview;
        };
        match self.edit.active_tool {
            EditTool::Move => {
                if let Some(&base) = picked.first() {
                    let delta = LocalFrame::new(base).to_local(hover);
                    preview.guides.push((base, hover));
                    for snap in collect_selected_snaps() {
                        match snap {
                            EntitySnapshot::Point { position, .. } => {
                                if let Ok(p) = translate_point(position, delta) {
                                    preview.points.push(p);
                                }
                            }
                            EntitySnapshot::Polyline { polyline, .. } => {
                                if let Ok(v) = translate_points(&polyline.vertices, delta) {
                                    preview.polylines.push((v, polyline.closed));
                                }
                            }
                            EntitySnapshot::Text { annotation, .. } => {
                                if let Ok(p) = translate_point(annotation.position, delta) {
                                    preview.points.push(p);
                                }
                            }
                        }
                    }
                    preview.hud_label = Some(format!(
                        "ΔE {:.2}  ΔN {:.2}  ΔZ {:.2}",
                        delta.x, delta.y, delta.z
                    ));
                }
            }
            EditTool::Copy => {
                if let Some(&base) = picked.first() {
                    let step = LocalFrame::new(base).to_local(hover);
                    let count = self.edit.tool_params.copy_count.clamp(1, 50);
                    preview.guides.push((base, hover));
                    for snap in collect_visible_selected_snaps() {
                        match snap {
                            EntitySnapshot::Point { position, .. } => {
                                if let Ok(copies) = linear_array(&[position], step, count) {
                                    for c in copies {
                                        if let Some(&p) = c.first() {
                                            preview.points.push(p);
                                        }
                                    }
                                }
                            }
                            EntitySnapshot::Polyline { polyline, .. } => {
                                if let Ok(copies) = linear_array(&polyline.vertices, step, count) {
                                    for c in copies {
                                        preview.polylines.push((c, polyline.closed));
                                    }
                                }
                            }
                            EntitySnapshot::Text { annotation, .. } => {
                                if let Ok(copies) =
                                    linear_array(&[annotation.position], step, count)
                                {
                                    for c in copies {
                                        if let Some(&p) = c.first() {
                                            preview.points.push(p);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    preview.hud_label = Some(format!(
                        "Copy ×{}  ΔE {:.2}  ΔN {:.2}",
                        self.edit.tool_params.copy_count, step.x, step.y
                    ));
                }
            }
            EditTool::Rotate => {}
            EditTool::Scale => {
                if self.edit.tool_params.scale_mode == ScaleInputMode::TwoPickLine {
                    if picked.len() == 1 {
                        preview.guides.push((picked[0], hover));
                    } else if picked.len() >= 2 {
                        let base = picked[0];
                        let ref_pt = picked[1];
                        preview.guides.push((base, ref_pt));
                        if let Ok(factor) = compute_scale_factor_along_line(base, ref_pt, hover) {
                            let frame = LocalFrame::new(base);
                            let r_local = frame.to_local(ref_pt);
                            let proj_end = frame.to_world(Vec3::new(
                                r_local.x * factor,
                                r_local.y * factor,
                                r_local.z,
                            ));
                            preview.guides.push((base, proj_end));
                            // Scale operates in XY only (Z preserved).
                            for snap in collect_selected_snaps() {
                                match snap {
                                    EntitySnapshot::Point { position, .. } => {
                                        if let Ok(p) = scale_point(position, base, factor, 1.0) {
                                            preview.points.push(p);
                                        }
                                    }
                                    EntitySnapshot::Polyline { polyline, .. } => {
                                        if let Ok(v) =
                                            scale_points(&polyline.vertices, base, factor, 1.0)
                                        {
                                            preview.polylines.push((v, polyline.closed));
                                        }
                                    }
                                    EntitySnapshot::Text { annotation, .. } => {
                                        if let Ok(p) =
                                            scale_point(annotation.position, base, factor, 1.0)
                                        {
                                            preview.points.push(p);
                                        }
                                    }
                                }
                            }
                            preview.hud_label = Some(format!("Scale XY {:.3}x", factor));
                        }
                    }
                }
            }
            EditTool::ProjectToRl | EditTool::ProjectByHeight | EditTool::ProjectToSurface => {
                if self.edit.tool_workflow.project_dialog_confirmed {
                    if let Some(ref target) = self.edit.tool_workflow.project_target_entity {
                        if target.kind == EditEntityKind::Polyline {
                            if let Some((_, EntitySnapshot::Polyline { polyline, .. })) = self
                                .capture_source_snapshot(
                                    &target.layer_id,
                                    EditEntityKind::Polyline,
                                    target.entity_id,
                                )
                            {
                                let side = offset_side_from_point_xy(
                                    &polyline.vertices,
                                    polyline.closed,
                                    hover,
                                );
                                let ref_point =
                                    self.edit.tool_workflow.project_pick_point.or(Some(hover));
                                let angle = self.edit.tool_params.project_angle_deg;
                                let density = self.edit.tool_params.sampling_density_options();
                                if self.edit.active_tool == EditTool::ProjectToRl {
                                    let rl = self.edit.tool_params.project_rl;
                                    if let Ok(verts) = project_to_rl_angled_with_ref(
                                        &polyline.vertices,
                                        polyline.closed,
                                        rl,
                                        angle,
                                        side,
                                        ref_point,
                                    )
                                    .and_then(|v| {
                                        resample_polyline_density(&v, polyline.closed, density)
                                    }) {
                                        preview.polylines.push((verts, polyline.closed));
                                        preview.hud_label = Some(format!(
                                            "Project RL {rl:.2} m ({angle:.1}°, {side:?})"
                                        ));
                                    }
                                } else if self.edit.active_tool == EditTool::ProjectByHeight {
                                    let dz = self.edit.tool_params.project_height_delta_z;
                                    if let Ok(verts) = project_by_height_angled(
                                        &polyline.vertices,
                                        polyline.closed,
                                        dz,
                                        angle,
                                        side,
                                    )
                                    .and_then(|v| {
                                        resample_polyline_density(&v, polyline.closed, density)
                                    }) {
                                        preview.polylines.push((verts, polyline.closed));
                                        preview.hud_label = Some(format!(
                                            "Project ΔZ {dz:+.2} m ({angle:.1}°, {side:?})"
                                        ));
                                    }
                                } else if let Some(surf_id) =
                                    self.edit.tool_params.surface_target_id.as_deref()
                                {
                                    if let Some(surf) =
                                        self.surfaces.iter().find(|s| s.id == surf_id)
                                    {
                                        if let (Some(tin), Some(bvh)) = (&surf.tin, &surf.bvh) {
                                            if let Ok(res) = project_to_surface_with_density(
                                                &polyline.vertices,
                                                polyline.closed,
                                                tin,
                                                bvh,
                                                angle,
                                                side,
                                                ref_point,
                                                self.edit
                                                    .tool_params
                                                    .project_insert_edge_intersections,
                                                density,
                                            ) {
                                                preview
                                                    .polylines
                                                    .push((res.vertices, polyline.closed));
                                                preview.hud_label = Some(format!(
                                                    "Project Surface ({angle:.1}°, {side:?})"
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            EditTool::Offset => {
                if self.edit.tool_workflow.offset_dialog_confirmed {
                    if let Some((ref src_layer_id, eid)) =
                        self.edit.tool_workflow.offset_target_polyline
                    {
                        if let Some((_, EntitySnapshot::Polyline { polyline, .. })) = self
                            .capture_source_snapshot(src_layer_id, EditEntityKind::Polyline, eid)
                        {
                            let side = offset_side_from_point_xy(
                                &polyline.vertices,
                                polyline.closed,
                                hover,
                            );
                            let opts = OffsetOptions {
                                distance: self.edit.tool_params.offset_distance,
                                side,
                                delta_z: self.edit.tool_params.offset_delta_z,
                                miter_limit: DEFAULT_MITER_LIMIT,
                            };
                            let density = self.edit.tool_params.sampling_density_options();
                            if let Ok(verts) =
                                offset_polyline(&polyline.vertices, polyline.closed, opts).and_then(
                                    |v| resample_polyline_density(&v, polyline.closed, density),
                                )
                            {
                                preview.polylines.push((verts, polyline.closed));
                                preview.hud_label =
                                    Some(format!("Offset {:.2} m ({:?})", opts.distance, side));
                            }
                        }
                    }
                }
            }
            EditTool::ExtendElement => {
                if let Some(eid) = self.edit.tool_workflow.extend_element_target_id {
                    if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                    {
                        if self.edit.tool_workflow.extend_element_is_polygon {
                            let mut draft = picked.clone();
                            draft.push(hover);
                            if let Ok(verts) = extend_polygon_append(&polyline.vertices, &draft) {
                                preview.polylines.push((verts, true));
                            }
                        } else {
                            let end = self
                                .edit
                                .tool_workflow
                                .extend_element_end
                                .unwrap_or(PolylineEnd::End);
                            if let Ok(verts) =
                                extend_open_polyline_straight(&polyline.vertices, end, hover)
                            {
                                preview.polylines.push((verts, false));
                            }
                        }
                    }
                }
            }
            EditTool::Continue => {
                if let Some(eid) = self.edit.tool_workflow.continue_target_polyline_id {
                    if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                    {
                        let end = self
                            .edit
                            .tool_workflow
                            .continue_end
                            .unwrap_or_else(|| nearest_polyline_end(&polyline.vertices, hover));
                        let mut draft = picked.clone();
                        draft.push(hover);
                        if let Ok(verts) = continue_polyline(&polyline.vertices, end, &draft) {
                            preview.polylines.push((verts, false));
                        }
                    }
                }
            }
            _ => {}
        }
        preview
    }

    // -------------------------------------------------------------------------
    // Headless E3 Tool Operations (each commits EXACTLY ONE EditChangeSet)
    // -------------------------------------------------------------------------

    /// Move all selected active-layer entities (Point, Polyline, Text) by `delta` (`f64`)
    /// as ONE `EditChangeSet`.
    pub fn edit_move_selected(&mut self, delta: Vec3) -> Result<usize, AppError> {
        if !delta.is_finite() {
            return Err(AppError::InvalidParameter(
                "Move delta must be finite.".to_string(),
            ));
        }
        let (active_id, _) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Move",
            &[
                EditEntityKind::Point,
                EditEntityKind::Polyline,
                EditEntityKind::Text,
            ],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::with_capacity(targets.len());
        for (kind, entity_id) in targets {
            let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
            else {
                continue;
            };
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Point { position, .. } => {
                    *position = translate_point(*position, delta)?;
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    polyline.vertices = translate_points(&polyline.vertices, delta)?;
                }
                EntitySnapshot::Text { annotation, .. } => {
                    annotation.position = translate_point(annotation.position, delta)?;
                }
            }
            changes.push(EntityChange {
                kind,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            });
        }
        if changes.is_empty() {
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Move {count} element(s)"),
            changes,
        })?;
        Ok(count)
    }

    /// Copy › Duplicate: create `count` linear copies of selected active-layer entities at
    /// `1..=count` multiples of `step` into the active edit layer as ONE `EditChangeSet`.
    /// Returns the newly created `entity_id`s.
    pub fn edit_copy_duplicate_selected(
        &mut self,
        step: Vec3,
        count: usize,
    ) -> Result<Vec<u64>, AppError> {
        self.edit_linear_copy_selected("Copy", step, count)
            .map(|items| items.into_iter().map(|(_, id)| id).collect())
    }

    /// Copy › Duplicate: create 1 in-place copy (`Δ = 0, 0, 0`) of selected elements from any
    /// visible CAD layer into the active edit layer as ONE `EditChangeSet`, then select the
    /// newly created elements in the active edit layer.
    pub fn edit_duplicate_in_place_selected(&mut self) -> Result<Vec<u64>, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        let created = self.edit_linear_copy_selected("Duplicate", Vec3::ZERO, 1)?;
        if !created.is_empty() {
            let new_selection: Vec<super::ViewportElementRef> = created
                .iter()
                .map(|&(kind, entity_id)| super::ViewportElementRef {
                    layer_id: active_id.clone(),
                    kind,
                    element_id: entity_id,
                })
                .collect();
            self.element_inspect.selected_elements = new_selection;
            self.sync_viewport_selection_overlay();
        }
        Ok(created.into_iter().map(|(_, id)| id).collect())
    }

    fn edit_linear_copy_selected(
        &mut self,
        tool_name: &str,
        step: Vec3,
        count: usize,
    ) -> Result<Vec<(InspectedElementKind, u64)>, AppError> {
        if !step.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "{tool_name} step must be finite."
            )));
        }
        if count == 0 {
            return Err(AppError::InvalidParameter(format!(
                "{tool_name} count must be >= 1."
            )));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let targets = self.collect_visible_layer_entities_for_tool(
            tool_name,
            &[
                EditEntityKind::Point,
                EditEntityKind::Polyline,
                EditEntityKind::Text,
            ],
        )?;
        if targets.is_empty() {
            return Ok(Vec::new());
        }

        // Capture source snapshots first (read-only across visible layers), then allocate new IDs on active raw_data.
        let (captured, mut next_pt_idx, mut next_pl_idx, mut next_tx_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pt_len = active_raw.points.points.len();
            let pl_len = active_raw.strings.polylines.len();
            let tx_len = active_raw.texts.len();
            let mut snaps = Vec::with_capacity(targets.len());
            for src in targets {
                if let Some((_, snap)) =
                    self.capture_source_snapshot(&src.layer_id, src.kind, src.entity_id)
                {
                    snaps.push((src.kind, snap));
                }
            }
            (snaps, pt_len, pl_len, tx_len)
        };

        let mut changes = Vec::with_capacity(captured.len() * count);
        let mut created_ids = Vec::with_capacity(captured.len() * count);

        for (kind, snap) in captured {
            match snap {
                EntitySnapshot::Point {
                    position,
                    color,
                    marker,
                    metadata,
                    ..
                } => {
                    let copies = linear_array(&[position], step, count)?;
                    for copy in copies {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        created_ids.push((InspectedElementKind::Point, new_id));
                        changes.push(EntityChange {
                            kind,
                            entity_id: new_id,
                            index: next_pt_idx,
                            before: None,
                            after: Some(EntitySnapshot::Point {
                                position: copy[0],
                                layer: active_name.clone(),
                                color,
                                marker,
                                metadata: metadata.clone(),
                            }),
                        });
                        next_pt_idx += 1;
                    }
                }
                EntitySnapshot::Polyline {
                    polyline,
                    style,
                    metadata,
                } => {
                    let copies = linear_array(&polyline.vertices, step, count)?;
                    let inspected_kind = if polyline.closed {
                        InspectedElementKind::Polygon
                    } else {
                        InspectedElementKind::Line
                    };
                    for copy_verts in copies {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        created_ids.push((inspected_kind, new_id));
                        let mut new_poly = polyline.clone();
                        new_poly.vertices = copy_verts;
                        new_poly.layer = active_name.clone();
                        changes.push(EntityChange {
                            kind,
                            entity_id: new_id,
                            index: next_pl_idx,
                            before: None,
                            after: Some(EntitySnapshot::Polyline {
                                polyline: new_poly,
                                style: style.clone(),
                                metadata: metadata.clone(),
                            }),
                        });
                        next_pl_idx += 1;
                    }
                }
                EntitySnapshot::Text {
                    annotation,
                    metadata,
                } => {
                    let copies = linear_array(&[annotation.position], step, count)?;
                    for copy in copies {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        created_ids.push((InspectedElementKind::Text, new_id));
                        let mut new_ann = annotation.clone();
                        new_ann.position = copy[0];
                        new_ann.layer = active_name.clone();
                        changes.push(EntityChange {
                            kind,
                            entity_id: new_id,
                            index: next_tx_idx,
                            before: None,
                            after: Some(EntitySnapshot::Text {
                                annotation: new_ann,
                                metadata: metadata.clone(),
                            }),
                        });
                        next_tx_idx += 1;
                    }
                }
            }
        }

        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let created_count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("{tool_name} ({created_count} element(s))"),
            changes,
        })?;
        Ok(created_ids)
    }

    /// Copy › Circular: arrange `count` total items around `center` over `total_angle_deg`,
    /// adding `count - 1` new copies (`k = 1..count`, keeping the original at `k = 0`) into the
    /// active edit layer as ONE `EditChangeSet`.
    pub fn edit_copy_circular_selected(
        &mut self,
        center: Vec3,
        count: usize,
        total_angle_deg: f64,
        rotate_elements: bool,
    ) -> Result<Vec<u64>, AppError> {
        if !center.is_finite() {
            return Err(AppError::InvalidParameter(
                "Copy Circular center must be finite.".to_string(),
            ));
        }
        if count < 2 {
            return Err(AppError::InvalidParameter(
                "Copy Circular count must be >= 2 (original + at least 1 copy).".to_string(),
            ));
        }
        if !total_angle_deg.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Copy Circular total angle must be finite, got {total_angle_deg}"
            )));
        }

        let (active_id, active_name) = self.active_layer_name_owned()?;
        let targets = self.collect_visible_layer_entities_for_tool(
            "Copy Circular",
            &[
                EditEntityKind::Point,
                EditEntityKind::Polyline,
                EditEntityKind::Text,
            ],
        )?;
        if targets.is_empty() {
            return Ok(Vec::new());
        }

        let (captured, mut next_pt_idx, mut next_pl_idx, mut next_tx_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pt_len = active_raw.points.points.len();
            let pl_len = active_raw.strings.polylines.len();
            let tx_len = active_raw.texts.len();
            let mut snaps = Vec::with_capacity(targets.len());
            for src in targets {
                if let Some((_, snap)) =
                    self.capture_source_snapshot(&src.layer_id, src.kind, src.entity_id)
                {
                    snaps.push((src.kind, snap));
                }
            }
            (snaps, pt_len, pl_len, tx_len)
        };

        let step_deg = circular_step_deg(count, total_angle_deg);
        let mut changes = Vec::with_capacity(captured.len() * (count - 1));
        let mut created_ids = Vec::with_capacity(captured.len() * (count - 1));

        for (kind, snap) in captured {
            match snap {
                EntitySnapshot::Point {
                    position,
                    color,
                    metadata,
                    ..
                } => {
                    let copies = circular_array(
                        &[position],
                        center,
                        count,
                        total_angle_deg,
                        rotate_elements,
                    )?;
                    for copy in copies.into_iter().skip(1) {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        created_ids.push(new_id);
                        changes.push(EntityChange {
                            kind,
                            entity_id: new_id,
                            index: next_pt_idx,
                            before: None,
                            after: Some(EntitySnapshot::Point {
                                position: copy[0],
                                layer: active_name.clone(),
                                color,
                                marker: None,
                                metadata: metadata.clone(),
                            }),
                        });
                        next_pt_idx += 1;
                    }
                }
                EntitySnapshot::Polyline {
                    polyline,
                    style,
                    metadata,
                } => {
                    let copies = circular_array(
                        &polyline.vertices,
                        center,
                        count,
                        total_angle_deg,
                        rotate_elements,
                    )?;
                    for copy_verts in copies.into_iter().skip(1) {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        created_ids.push(new_id);
                        let mut new_poly = polyline.clone();
                        new_poly.vertices = copy_verts;
                        new_poly.layer = active_name.clone();
                        changes.push(EntityChange {
                            kind,
                            entity_id: new_id,
                            index: next_pl_idx,
                            before: None,
                            after: Some(EntitySnapshot::Polyline {
                                polyline: new_poly,
                                style: style.clone(),
                                metadata: metadata.clone(),
                            }),
                        });
                        next_pl_idx += 1;
                    }
                }
                EntitySnapshot::Text {
                    annotation,
                    metadata,
                } => {
                    let copies = circular_array(
                        &[annotation.position],
                        center,
                        count,
                        total_angle_deg,
                        rotate_elements,
                    )?;
                    for (idx, copy) in copies.into_iter().enumerate().skip(1) {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        created_ids.push(new_id);
                        let mut new_ann = annotation.clone();
                        new_ann.position = copy[0];
                        new_ann.layer = active_name.clone();
                        if rotate_elements {
                            new_ann.rotation_deg += (idx as f64) * step_deg;
                        }
                        changes.push(EntityChange {
                            kind,
                            entity_id: new_id,
                            index: next_tx_idx,
                            before: None,
                            after: Some(EntitySnapshot::Text {
                                annotation: new_ann,
                                metadata: metadata.clone(),
                            }),
                        });
                        next_tx_idx += 1;
                    }
                }
            }
        }

        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let created_count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Copy Circular ({created_count} element(s))"),
            changes,
        })?;
        Ok(created_ids)
    }

    fn compute_axis_rotation_angle_for_selected(
        &self,
        axis_p1: Vec3,
        axis_p2: Vec3,
        target_pt: Vec3,
    ) -> Result<f64, AppError> {
        let active_id = self
            .edit
            .active_layer_id
            .as_deref()
            .ok_or_else(|| AppError::InvalidParameter("No active edit session.".to_string()))?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or_else(|| AppError::LayerNotFound(active_id.to_string()))?;
        let mut snaps = Vec::new();
        for sel in &self.element_inspect.selected_elements {
            if sel.layer_id != active_id {
                continue;
            }
            let kind = match sel.kind {
                InspectedElementKind::Point => EditEntityKind::Point,
                InspectedElementKind::Line | InspectedElementKind::Polygon => {
                    EditEntityKind::Polyline
                }
                InspectedElementKind::Text => EditEntityKind::Text,
                _ => continue,
            };
            if let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, sel.element_id) {
                snaps.push(snap);
            }
        }
        compute_axis_angle_from_snapshots(axis_p1, axis_p2, &snaps, target_pt).ok_or_else(|| {
            AppError::InvalidParameter(
                "Rotate (3D Axis): picked 3rd point lies on the rotation axis.".to_string(),
            )
        })
    }

    /// Rotate selected active-layer entities around the 3D hinge line `axis_p1 -> axis_p2`
    /// by `angle_deg` degrees (right-hand rule). Commits ONE `EditChangeSet`.
    pub fn edit_rotate_around_axis_selected(
        &mut self,
        axis_p1: Vec3,
        axis_p2: Vec3,
        angle_deg: f64,
    ) -> Result<usize, AppError> {
        if !axis_p1.is_finite() || !axis_p2.is_finite() {
            return Err(AppError::InvalidParameter(
                "Rotate axis points must be finite.".to_string(),
            ));
        }
        if !angle_deg.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Rotate angle must be finite, got {angle_deg}"
            )));
        }
        let (active_id, _) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Rotate",
            &[
                EditEntityKind::Point,
                EditEntityKind::Polyline,
                EditEntityKind::Text,
            ],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::with_capacity(targets.len());
        for (kind, entity_id) in targets {
            let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
            else {
                continue;
            };
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Point { position, .. } => {
                    *position = rotate_around_axis_point(*position, axis_p1, axis_p2, angle_deg)?;
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    polyline.vertices =
                        rotate_around_axis_points(&polyline.vertices, axis_p1, axis_p2, angle_deg)?;
                }
                EntitySnapshot::Text { annotation, .. } => {
                    annotation.position =
                        rotate_around_axis_point(annotation.position, axis_p1, axis_p2, angle_deg)?;
                }
            }
            changes.push(EntityChange {
                kind,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            });
        }
        if changes.is_empty() {
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Rotate {count} element(s) around 3D axis"),
            changes,
        })?;
        Ok(count)
    }

    /// Rotate selected active-layer entities in the XY plane around `base` by `angle_deg` (CCW).
    /// Z is preserved unchanged; text rotation follows `angle_deg`. Commits ONE `EditChangeSet`.
    pub fn edit_rotate_selected(&mut self, base: Vec3, angle_deg: f64) -> Result<usize, AppError> {
        if !base.is_finite() {
            return Err(AppError::InvalidParameter(
                "Rotate base point must be finite.".to_string(),
            ));
        }
        if !angle_deg.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Rotate angle must be finite, got {angle_deg}"
            )));
        }
        let (active_id, _) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Rotate",
            &[
                EditEntityKind::Point,
                EditEntityKind::Polyline,
                EditEntityKind::Text,
            ],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::with_capacity(targets.len());
        for (kind, entity_id) in targets {
            let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
            else {
                continue;
            };
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Point { position, .. } => {
                    *position = rotate_xy_point(*position, base, angle_deg)?;
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    polyline.vertices = rotate_xy_points(&polyline.vertices, base, angle_deg)?;
                }
                EntitySnapshot::Text { annotation, .. } => {
                    annotation.position = rotate_xy_point(annotation.position, base, angle_deg)?;
                    annotation.rotation_deg += angle_deg;
                }
            }
            changes.push(EntityChange {
                kind,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            });
        }
        if changes.is_empty() {
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Rotate {count} element(s) by {angle_deg:.2}°"),
            changes,
        })?;
        Ok(count)
    }

    /// Scale selected active-layer entities around `base` by `scale_xy` and `scale_z`.
    /// Text height scales by `|scale_xy|`. Commits ONE `EditChangeSet`.
    pub fn edit_scale_selected(
        &mut self,
        base: Vec3,
        scale_xy: f64,
        scale_z: f64,
    ) -> Result<usize, AppError> {
        if !base.is_finite() {
            return Err(AppError::InvalidParameter(
                "Scale base point must be finite.".to_string(),
            ));
        }
        if !scale_xy.is_finite() || scale_xy == 0.0 {
            return Err(AppError::InvalidParameter(format!(
                "Scale XY factor must be finite and non-zero, got {scale_xy}"
            )));
        }
        if !scale_z.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Scale Z factor must be finite, got {scale_z}"
            )));
        }

        let (active_id, _) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Scale",
            &[
                EditEntityKind::Point,
                EditEntityKind::Polyline,
                EditEntityKind::Text,
            ],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::with_capacity(targets.len());
        for (kind, entity_id) in targets {
            let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
            else {
                continue;
            };
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Point { position, .. } => {
                    *position = scale_point(*position, base, scale_xy, scale_z)?;
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    polyline.vertices = scale_points(&polyline.vertices, base, scale_xy, scale_z)?;
                }
                EntitySnapshot::Text { annotation, .. } => {
                    annotation.position =
                        scale_point(annotation.position, base, scale_xy, scale_z)?;
                    annotation.height = (annotation.height * scale_xy.abs()).max(1e-6);
                }
            }
            changes.push(EntityChange {
                kind,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            });
        }
        if changes.is_empty() {
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Scale {count} element(s) (XY={scale_xy:.3}, Z={scale_z:.3})"),
            changes,
        })?;
        Ok(count)
    }

    /// Continue an existing open polyline (`target_polyline_id = Some(id)`) by appending `points`
    /// from `end` (or nearest end to `points[0]` when `end` is `None`), OR create a new Point
    /// (when `points.len() == 1`) / Polyline (when `points.len() >= 2`) in the active edit layer
    /// when `target_polyline_id` is `None`.
    ///
    /// Commits ONE `EditChangeSet` and returns the modified or newly allocated `entity_id`.
    pub fn edit_continue_or_create(
        &mut self,
        target_polyline_id: Option<u64>,
        end: Option<PolylineEnd>,
        points: &[Vec3],
        closed_if_new: bool,
        string_id_if_new: Option<String>,
    ) -> Result<u64, AppError> {
        if points.is_empty() {
            return Err(AppError::InvalidParameter(
                "Continue requires at least 1 point.".to_string(),
            ));
        }
        for &p in points {
            if !p.is_finite() {
                return Err(AppError::InvalidParameter(
                    "Continue point coordinates must be finite.".to_string(),
                ));
            }
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;

        if let Some(entity_id) = target_polyline_id {
            let (index, before, resolved_end) = {
                let raw = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == active_id)
                    .and_then(|b| b.raw_data.as_ref())
                    .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
                let Some((index, before)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
                else {
                    return Err(AppError::InvalidParameter(format!(
                        "Polyline #{entity_id} not found in active edit layer."
                    )));
                };
                let chosen = match &before {
                    EntitySnapshot::Polyline { polyline, .. } => {
                        if polyline.closed {
                            return Err(AppError::InvalidParameter(
                                "Continue only applies to open strings.".to_string(),
                            ));
                        }
                        end.unwrap_or_else(|| nearest_polyline_end(&polyline.vertices, points[0]))
                    }
                    _ => PolylineEnd::End,
                };
                (index, before, chosen)
            };

            let mut after = before.clone();
            if let EntitySnapshot::Polyline { polyline, .. } = &mut after {
                polyline.vertices = continue_polyline(&polyline.vertices, resolved_end, points)?;
            }
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!(
                    "Continue string #{entity_id} (+{} vertex(es))",
                    points.len()
                ),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                }],
            })?;
            return Ok(entity_id);
        }

        // No target polyline -> create new Point (1 point) or new Polyline (2+ points) in active layer.
        if points.len() == 1 {
            let next_idx = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .map(|r| r.points.points.len())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!("Create point #{new_id}"),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: new_id,
                    index: next_idx,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position: points[0],
                        layer: active_name,
                        color: None,
                        marker: None,
                        metadata: None,
                    }),
                }],
            })?;
            Ok(new_id)
        } else {
            let next_idx = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .map(|r| r.strings.polylines.len())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            let new_poly = Polyline3D {
                vertices: points.to_vec(),
                closed: closed_if_new && points.len() >= 3,
                layer: active_name,
                string_id: string_id_if_new,
            };
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!("Create string #{new_id} ({} vertices)", points.len()),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: new_id,
                    index: next_idx,
                    before: None,
                    after: Some(EntitySnapshot::Polyline {
                        polyline: new_poly,
                        style: None,
                        metadata: None,
                    }),
                }],
            })?;
            Ok(new_id)
        }
    }

    /// Connect 2 selected open strings in the active edit layer into 1 open string.
    /// The first string retains its `entity_id` and attributes; the second string is deleted.
    /// Commits ONE `EditChangeSet` and returns the surviving first `entity_id`.
    pub fn edit_connect_selected(&mut self, mode: ConnectEndpoints) -> Result<u64, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        let open_ids = self.collect_active_layer_open_polylines("Connect")?;
        if open_ids.len() < 2 {
            return Err(AppError::InvalidParameter(format!(
                "Connect requires 2 open strings in active layer, found {}.",
                open_ids.len()
            )));
        }
        if open_ids.len() > 2 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "Connect: {} open strings selected; connecting the first 2.",
                    open_ids.len()
                ),
            );
        }

        let first_id = open_ids[0];
        let second_id = open_ids[1];
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let Some((idx1, before1)) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, first_id)
        else {
            return Err(AppError::InvalidParameter(format!(
                "First polyline #{first_id} not found."
            )));
        };
        let Some((idx2, before2)) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, second_id)
        else {
            return Err(AppError::InvalidParameter(format!(
                "Second polyline #{second_id} not found."
            )));
        };

        let merged_vertices = match (&before1, &before2) {
            (
                EntitySnapshot::Polyline { polyline: p1, .. },
                EntitySnapshot::Polyline { polyline: p2, .. },
            ) => connect_polylines(&p1.vertices, &p2.vertices, mode)?,
            _ => {
                return Err(AppError::InvalidParameter(
                    "Connect only applies to open polylines.".to_string(),
                ));
            }
        };

        let mut after1 = before1.clone();
        if let EntitySnapshot::Polyline { polyline, .. } = &mut after1 {
            polyline.vertices = merged_vertices;
            polyline.closed = false;
        }

        // Modify first at its original index, then remove second at its original index.
        // Reverse order (insert second at idx2, then restore first at idx1) is always index-safe.
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Connect strings #{first_id} + #{second_id}"),
            changes: vec![
                EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: first_id,
                    index: idx1,
                    before: Some(before1),
                    after: Some(after1),
                },
                EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: second_id,
                    index: idx2,
                    before: Some(before2),
                    after: None,
                },
            ],
        })?;
        Ok(first_id)
    }

    /// Break › At Point: break selected active-layer polyline(s) at `pick_point`.
    /// - Open polyline splits into 2 open polylines (original modified + 1 new entity).
    /// - Closed polyline opens into 1 open polyline (original modified).
    ///
    /// Commits ONE `EditChangeSet` and returns the number of affected polylines.
    pub fn edit_break_at_point_selected(&mut self, pick_point: Vec3) -> Result<usize, AppError> {
        if !pick_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Break point must be finite.".to_string(),
            ));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Break At Point",
            &[EditEntityKind::Polyline],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }

        let (captured, mut next_pl_idx) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut items = Vec::with_capacity(targets.len());
            for (_, eid) in targets {
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    items.push((eid, index, snap));
                }
            }
            (items, raw.strings.polylines.len())
        };

        let mut modify_changes = Vec::new();
        let mut insert_changes = Vec::new();
        let mut affected = 0usize;

        for (entity_id, index, before) in captured {
            let EntitySnapshot::Polyline {
                ref polyline,
                ref style,
                ref metadata,
            } = before
            else {
                continue;
            };
            let parts = break_polyline_at(&polyline.vertices, polyline.closed, pick_point)?;
            if parts.is_empty() {
                continue;
            }
            affected += 1;

            let mut after = before.clone();
            if let EntitySnapshot::Polyline {
                polyline: ref mut p,
                ..
            } = after
            {
                p.vertices = parts[0].clone();
                p.closed = false;
            }
            modify_changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before.clone()),
                after: Some(after),
            });

            for extra_verts in parts.into_iter().skip(1) {
                let new_id = self.allocate_id_on_active_layer(&active_id)?;
                let mut new_poly = polyline.clone();
                new_poly.vertices = extra_verts;
                new_poly.closed = false;
                new_poly.layer = active_name.clone();
                insert_changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: new_id,
                    index: next_pl_idx,
                    before: None,
                    after: Some(EntitySnapshot::Polyline {
                        polyline: new_poly,
                        style: style.clone(),
                        metadata: metadata.clone(),
                    }),
                });
                next_pl_idx += 1;
            }
        }

        if modify_changes.is_empty() && insert_changes.is_empty() {
            return Ok(0);
        }

        let mut changes = modify_changes;
        changes.extend(insert_changes);
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Break At Point ({affected} string(s))"),
            changes,
        })?;
        Ok(affected)
    }

    /// Break › Between Points: remove the span between `point_a` and `point_b` on selected
    /// active-layer polyline(s), producing 0, 1, or 2 open polylines per input string.
    /// Commits ONE `EditChangeSet` and returns the number of affected polylines.
    pub fn edit_break_between_points_selected(
        &mut self,
        point_a: Vec3,
        point_b: Vec3,
    ) -> Result<usize, AppError> {
        if !point_a.is_finite() || !point_b.is_finite() {
            return Err(AppError::InvalidParameter(
                "Break points must be finite.".to_string(),
            ));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Break Between Points",
            &[EditEntityKind::Polyline],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }

        let (captured, initial_pl_len) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut items = Vec::with_capacity(targets.len());
            for (_, eid) in targets {
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    items.push((eid, index, snap));
                }
            }
            (items, raw.strings.polylines.len())
        };

        let mut modify_changes = Vec::new();
        let mut delete_changes = Vec::new();
        let mut pending_inserts: Vec<(
            Polyline3D,
            Option<havex_io::CadEntityStyle>,
            Option<havex_io::EntityMetadata>,
        )> = Vec::new();
        let mut affected = 0usize;

        for (entity_id, index, before) in captured {
            let EntitySnapshot::Polyline {
                ref polyline,
                ref style,
                ref metadata,
            } = before
            else {
                continue;
            };
            let parts =
                break_polyline_between(&polyline.vertices, polyline.closed, point_a, point_b)?;
            affected += 1;
            if parts.is_empty() {
                delete_changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: None,
                });
            } else {
                let mut after = before.clone();
                if let EntitySnapshot::Polyline {
                    polyline: ref mut p,
                    ..
                } = after
                {
                    p.vertices = parts[0].clone();
                    p.closed = false;
                }
                modify_changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before.clone()),
                    after: Some(after),
                });
                for extra_verts in parts.into_iter().skip(1) {
                    let mut new_poly = polyline.clone();
                    new_poly.vertices = extra_verts;
                    new_poly.closed = false;
                    new_poly.layer = active_name.clone();
                    pending_inserts.push((new_poly, style.clone(), metadata.clone()));
                }
            }
        }

        if modify_changes.is_empty() && delete_changes.is_empty() && pending_inserts.is_empty() {
            return Ok(0);
        }

        // Order: 1) modifies (original indices), 2) deletes descending by index, 3) appends at post-delete len.
        delete_changes.sort_by_key(|a| std::cmp::Reverse(a.index));
        let base_pl_idx = initial_pl_len.saturating_sub(delete_changes.len());
        let mut insert_changes = Vec::with_capacity(pending_inserts.len());
        for (offset, (new_poly, style, metadata)) in pending_inserts.into_iter().enumerate() {
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            insert_changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: new_id,
                index: base_pl_idx + offset,
                before: None,
                after: Some(EntitySnapshot::Polyline {
                    polyline: new_poly,
                    style,
                    metadata,
                }),
            });
        }

        let mut changes = modify_changes;
        changes.extend(delete_changes);
        changes.extend(insert_changes);
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Break Between Points ({affected} string(s))"),
            changes,
        })?;
        Ok(affected)
    }

    /// Subdivide selected active-layer polyline(s) by `SubdivideMode::MaxLength(L)` or
    /// `SubdivideMode::SegmentsPerEdge(N)` with linear Z interpolation. Commits ONE `EditChangeSet`.
    pub fn edit_subdivide_selected(&mut self, mode: SubdivideMode) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        let targets =
            self.collect_active_layer_entities_for_tool("Subdivide", &[EditEntityKind::Polyline])?;
        if targets.is_empty() {
            return Ok(0);
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::with_capacity(targets.len());
        for (_, entity_id) in targets {
            let Some((index, before)) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
            else {
                continue;
            };
            let mut after = before.clone();
            if let EntitySnapshot::Polyline { polyline, .. } = &mut after {
                polyline.vertices = subdivide_polyline(&polyline.vertices, polyline.closed, mode)?;
            }
            if after != before {
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                });
            }
        }
        if changes.is_empty() {
            self.status_message = "Subdivide: no segments needed subdivision.".to_string();
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Subdivide {count} string(s)"),
            changes,
        })?;
        Ok(count)
    }

    // -------------------------------------------------------------------------
    // Headless E4 Tool Operations (Extend, Drape, Project › To RL / To Surface)
    // -------------------------------------------------------------------------

    /// Extend selected active-layer open polyline(s) to `boundary_segments` in XY (Z follows
    /// the end segment grade).
    ///
    /// - If `end` is `Some(e)`, extends that explicit end; otherwise picks the end nearest to
    ///   `reference_point` (or `PolylineEnd::End` if `reference_point` is `None`).
    /// - Commits ONE `EditChangeSet` when at least one polyline intersects `boundary_segments`.
    /// - If no intersection is found, leaves geometry unchanged, does NOT push an `EditChangeSet`,
    ///   logs a `WARN` in Feedback, and returns `Ok(0)`.
    pub fn edit_extend_selected_to_segments(
        &mut self,
        boundary_segments: &[(Vec3, Vec3)],
        end: Option<PolylineEnd>,
        reference_point: Option<Vec3>,
    ) -> Result<usize, AppError> {
        self.edit_extend_selected_to_segments_inner(boundary_segments, end, reference_point, None)
    }

    /// Extend selected active-layer open polyline(s) to a boundary polyline element identified
    /// by `(boundary_layer_id, boundary_entity_id)` from any loaded CAD layer.
    pub fn edit_extend_selected_to_element(
        &mut self,
        boundary_layer_id: &str,
        boundary_entity_id: u64,
        end: Option<PolylineEnd>,
        reference_point: Option<Vec3>,
    ) -> Result<usize, AppError> {
        let boundary_raw = self
            .boundaries
            .iter()
            .find(|b| b.id == boundary_layer_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or_else(|| AppError::LayerNotFound(boundary_layer_id.to_string()))?;

        let Some((_, EntitySnapshot::Polyline { polyline, .. })) = EntitySnapshot::capture_from_raw(
            boundary_raw,
            EditEntityKind::Polyline,
            boundary_entity_id,
        ) else {
            return Err(AppError::InvalidParameter(format!(
                "Boundary element #{boundary_entity_id} in layer '{boundary_layer_id}' is not a polyline."
            )));
        };

        let mut segments = Vec::with_capacity(polyline.vertices.len());
        for pair in polyline.vertices.windows(2) {
            segments.push((pair[0], pair[1]));
        }
        if polyline.closed && polyline.vertices.len() >= 3 {
            if let (Some(&last), Some(&first)) =
                (polyline.vertices.last(), polyline.vertices.first())
            {
                segments.push((last, first));
            }
        }
        if segments.is_empty() {
            return Err(AppError::InvalidParameter(
                "Boundary polyline has no segments.".to_string(),
            ));
        }

        let exclude_self = if self.edit.active_layer_id.as_deref() == Some(boundary_layer_id) {
            Some(boundary_entity_id)
        } else {
            None
        };
        self.edit_extend_selected_to_segments_inner(&segments, end, reference_point, exclude_self)
    }

    fn edit_extend_selected_to_segments_inner(
        &mut self,
        boundary_segments: &[(Vec3, Vec3)],
        end: Option<PolylineEnd>,
        reference_point: Option<Vec3>,
        exclude_entity_id: Option<u64>,
    ) -> Result<usize, AppError> {
        if boundary_segments.is_empty() {
            return Err(AppError::InvalidParameter(
                "Extend requires at least one boundary segment.".to_string(),
            ));
        }
        let (active_id, _) = self.active_layer_name_owned()?;
        let open_ids = self.collect_active_layer_open_polylines("Extend")?;
        if open_ids.is_empty() {
            return Ok(0);
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::with_capacity(open_ids.len());
        let mut no_hit_count = 0usize;
        for entity_id in open_ids {
            if exclude_entity_id == Some(entity_id) {
                continue;
            }
            let Some((index, before)) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
            else {
                continue;
            };
            let EntitySnapshot::Polyline { ref polyline, .. } = before else {
                continue;
            };
            let chosen_end = end.unwrap_or_else(|| match reference_point {
                Some(ref_pt) => nearest_polyline_end(&polyline.vertices, ref_pt),
                None => PolylineEnd::End,
            });
            match extend_polyline_to(&polyline.vertices, chosen_end, boundary_segments)? {
                Some(new_verts) => {
                    let mut after = before.clone();
                    if let EntitySnapshot::Polyline {
                        polyline: ref mut pl,
                        ..
                    } = after
                    {
                        pl.vertices = new_verts;
                    }
                    changes.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id,
                        index,
                        before: Some(before),
                        after: Some(after),
                    });
                }
                None => {
                    no_hit_count += 1;
                }
            }
        }

        if changes.is_empty() {
            let msg = "Extend: no intersection with boundary element.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            return Ok(0);
        }

        if no_hit_count > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "Extend: {no_hit_count} string(s) had no intersection with boundary element."
                ),
            );
        }

        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Extend {count} string(s)"),
            changes,
        })?;
        Ok(count)
    }

    /// Break › Explode Vertex Group: clear `metadata.group` on selected Point entities in the
    /// active edit layer so grouped vertices become independent standalone vertices.
    /// Commits ONE `EditChangeSet` and returns the number of exploded vertices.
    pub fn edit_explode_vertex_groups_selected(&mut self) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Explode Vertex Group",
            &[EditEntityKind::Point],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::new();
        for (_, entity_id) in targets {
            let Some((index, before)) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, entity_id)
            else {
                continue;
            };
            let has_group = before
                .metadata()
                .and_then(|m| m.group.as_deref())
                .is_some_and(|g| !g.is_empty());
            if !has_group {
                continue;
            }
            let mut meta = before.metadata().cloned().unwrap_or_default();
            meta.group = None;
            let after = before.clone().with_metadata(Some(meta));
            changes.push(EntityChange {
                kind: EditEntityKind::Point,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            });
        }
        if changes.is_empty() {
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Explode Vertex Group ({count} vertex(es))"),
            changes,
        })?;
        Ok(count)
    }

    /// Elements › Extend (Line): extend an open polyline's end segment straight along its
    /// exact 3D azimuth & grade to `target_point` in ONE `EditChangeSet`.
    pub fn edit_extend_element_line(
        &mut self,
        entity_id: u64,
        end: PolylineEnd,
        target_point: Vec3,
    ) -> Result<(), AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        let (index, before) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or(AppError::LayerNotFound(active_id))?;
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id).ok_or_else(
                || {
                    AppError::InvalidParameter(format!(
                        "Polyline #{entity_id} not found in active edit layer."
                    ))
                },
            )?
        };
        let mut after = before.clone();
        if let EntitySnapshot::Polyline { polyline, .. } = &mut after {
            if polyline.closed {
                return Err(AppError::InvalidParameter(
                    "Extend Line requires an open string.".to_string(),
                ));
            }
            polyline.vertices =
                extend_open_polyline_straight(&polyline.vertices, end, target_point)?;
        }
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Extend Line #{entity_id}"),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }],
        })?;
        Ok(())
    }

    /// Elements › Extend (Polygon): append new vertices after the last vertex of a closed polygon,
    /// replacing the closing edge `(last -> first)` with `(last -> new_vertices... -> first)`.
    pub fn edit_extend_element_polygon(
        &mut self,
        entity_id: u64,
        new_vertices: &[Vec3],
    ) -> Result<(), AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        let (index, before) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or(AppError::LayerNotFound(active_id))?;
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id).ok_or_else(
                || {
                    AppError::InvalidParameter(format!(
                        "Polygon #{entity_id} not found in active edit layer."
                    ))
                },
            )?
        };
        let mut after = before.clone();
        if let EntitySnapshot::Polyline { polyline, .. } = &mut after {
            if !polyline.closed {
                return Err(AppError::InvalidParameter(
                    "Extend Polygon requires a closed polygon.".to_string(),
                ));
            }
            polyline.vertices = extend_polygon_append(&polyline.vertices, new_vertices)?;
        }
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!(
                "Extend Polygon #{entity_id} (+{} vertex(es))",
                new_vertices.len()
            ),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }],
        })?;
        Ok(())
    }

    /// Drape › To Elevation (RL): set Z of selected active-layer polylines/points to constant `rl`,
    /// honoring `tool_params.drape_output_mode` (`EditExisting` or `CreateNew`).
    pub fn edit_drape_to_elevation_selected(&mut self, rl: f64) -> Result<usize, AppError> {
        let create_new = self.edit.tool_params.drape_output_mode == ElementOutputMode::CreateNew;
        self.edit_project_to_rl_inner("Drape to RL", rl, 90.0, OffsetSide::Outward, create_new)
    }

    /// Project › To RL: set Z of selected active-layer polylines and points to a constant `rl` (`f64`),
    /// honoring `project_angle_deg`, `project_angle_side`, and `project_output_mode`.
    /// Project a single active-layer entity (`Point` or `Polyline`) to `rl` at `angle_deg` toward
    /// `side`, committing ONE `EditChangeSet`.
    #[allow(clippy::too_many_arguments)]
    pub fn edit_project_single_entity_to_rl(
        &mut self,
        kind: EditEntityKind,
        entity_id: u64,
        rl: f64,
        angle_deg: f64,
        side: OffsetSide,
        ref_point: Option<Vec3>,
        create_new: bool,
    ) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        self.edit_project_single_entity_to_rl_from_layer(
            &active_id, kind, entity_id, rl, angle_deg, side, ref_point, create_new,
        )
    }

    /// Project a single entity (`Point` or `Polyline`) from any visible loaded `source_layer_id`
    /// to `rl` at `angle_deg` toward `side`, committing ONE `EditChangeSet` to the active edit layer.
    /// Non-edit source layers are always read-only (output is created as a new element in active layer).
    #[allow(clippy::too_many_arguments)]
    pub fn edit_project_single_entity_to_rl_from_layer(
        &mut self,
        source_layer_id: &str,
        kind: EditEntityKind,
        entity_id: u64,
        rl: f64,
        angle_deg: f64,
        side: OffsetSide,
        ref_point: Option<Vec3>,
        create_new: bool,
    ) -> Result<usize, AppError> {
        if !rl.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Project To RL target elevation must be finite, got {rl}."
            )));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let eff_create_new = create_new || source_layer_id != active_id;
        let (index, before, next_pt_idx, next_pl_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pt_len = active_raw.points.points.len();
            let pl_len = active_raw.strings.polylines.len();
            let Some((idx, snap)) = self.capture_source_snapshot(source_layer_id, kind, entity_id)
            else {
                return Ok(0);
            };
            (idx, snap, pt_len, pl_len)
        };
        let mut after = before.clone();
        match &mut after {
            EntitySnapshot::Point {
                position, layer, ..
            } => {
                let projected = project_to_rl(&[*position], rl)?;
                if let Some(&p) = projected.first() {
                    *position = p;
                }
                if eff_create_new {
                    *layer = active_name;
                }
            }
            EntitySnapshot::Polyline { polyline, .. } => {
                let density = self.edit.tool_params.sampling_density_options();
                let projected = project_to_rl_angled_with_ref(
                    &polyline.vertices,
                    polyline.closed,
                    rl,
                    angle_deg,
                    side,
                    ref_point,
                )?;
                polyline.vertices =
                    resample_polyline_density(&projected, polyline.closed, density)?;
                if eff_create_new {
                    polyline.layer = active_name;
                }
            }
            EntitySnapshot::Text { .. } => return Ok(0),
        }
        let change = if eff_create_new {
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            let new_idx = match kind {
                EditEntityKind::Point => next_pt_idx,
                EditEntityKind::Polyline => next_pl_idx,
                EditEntityKind::Text => return Ok(0),
            };
            EntityChange {
                kind,
                entity_id: new_id,
                index: new_idx,
                before: None,
                after: Some(after),
            }
        } else {
            EntityChange {
                kind,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Project To RL 1 element(s) to RL {rl:.3} m"),
            changes: vec![change],
        })?;
        Ok(1)
    }

    /// Project a single active-layer entity (`Point` or `Polyline`) by relative height `delta_z`
    /// at `angle_deg` toward `side`, committing ONE `EditChangeSet`.
    pub fn edit_project_single_entity_by_height(
        &mut self,
        kind: EditEntityKind,
        entity_id: u64,
        delta_z: f64,
        angle_deg: f64,
        side: OffsetSide,
        create_new: bool,
    ) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        self.edit_project_single_entity_by_height_from_layer(
            &active_id, kind, entity_id, delta_z, angle_deg, side, create_new,
        )
    }

    /// Project a single entity (`Point` or `Polyline`) from any visible loaded `source_layer_id`
    /// by relative height `delta_z` at `angle_deg` toward `side`, committing ONE `EditChangeSet`.
    #[allow(clippy::too_many_arguments)]
    pub fn edit_project_single_entity_by_height_from_layer(
        &mut self,
        source_layer_id: &str,
        kind: EditEntityKind,
        entity_id: u64,
        delta_z: f64,
        angle_deg: f64,
        side: OffsetSide,
        create_new: bool,
    ) -> Result<usize, AppError> {
        if !delta_z.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Project By Height ΔZ must be finite, got {delta_z}."
            )));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let eff_create_new = create_new || source_layer_id != active_id;
        let (index, before, next_pt_idx, next_pl_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pt_len = active_raw.points.points.len();
            let pl_len = active_raw.strings.polylines.len();
            let Some((idx, snap)) = self.capture_source_snapshot(source_layer_id, kind, entity_id)
            else {
                return Ok(0);
            };
            (idx, snap, pt_len, pl_len)
        };
        let mut after = before.clone();
        match &mut after {
            EntitySnapshot::Point {
                position, layer, ..
            } => {
                let projected = project_by_height(&[*position], delta_z)?;
                if let Some(&p) = projected.first() {
                    *position = p;
                }
                if eff_create_new {
                    *layer = active_name;
                }
            }
            EntitySnapshot::Polyline { polyline, .. } => {
                let density = self.edit.tool_params.sampling_density_options();
                let projected = project_by_height_angled(
                    &polyline.vertices,
                    polyline.closed,
                    delta_z,
                    angle_deg,
                    side,
                )?;
                polyline.vertices =
                    resample_polyline_density(&projected, polyline.closed, density)?;
                if eff_create_new {
                    polyline.layer = active_name;
                }
            }
            EntitySnapshot::Text { .. } => return Ok(0),
        }
        let change = if eff_create_new {
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            let new_idx = match kind {
                EditEntityKind::Point => next_pt_idx,
                EditEntityKind::Polyline => next_pl_idx,
                EditEntityKind::Text => return Ok(0),
            };
            EntityChange {
                kind,
                entity_id: new_id,
                index: new_idx,
                before: None,
                after: Some(after),
            }
        } else {
            EntityChange {
                kind,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Project By Height 1 element(s) by ΔZ {delta_z:+.3} m"),
            changes: vec![change],
        })?;
        Ok(1)
    }

    /// Project a single active-layer entity (`Point` or `Polyline`) to `surface_id` at `angle_deg`
    /// toward `side`, committing ONE `EditChangeSet`.
    #[allow(clippy::too_many_arguments)]
    pub fn edit_project_single_entity_to_surface(
        &mut self,
        kind: EditEntityKind,
        entity_id: u64,
        surface_id: &str,
        angle_deg: f64,
        side: OffsetSide,
        ref_point: Option<Vec3>,
        create_new: bool,
    ) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        self.edit_project_single_entity_to_surface_from_layer(
            &active_id, kind, entity_id, surface_id, angle_deg, side, ref_point, create_new,
        )
    }

    /// Project a single entity (`Point` or `Polyline`) from any visible loaded `source_layer_id`
    /// to `surface_id` at `angle_deg` toward `side`, committing ONE `EditChangeSet`.
    #[allow(clippy::too_many_arguments)]
    pub fn edit_project_single_entity_to_surface_from_layer(
        &mut self,
        source_layer_id: &str,
        kind: EditEntityKind,
        entity_id: u64,
        surface_id: &str,
        angle_deg: f64,
        side: OffsetSide,
        ref_point: Option<Vec3>,
        create_new: bool,
    ) -> Result<usize, AppError> {
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let eff_create_new = create_new || source_layer_id != active_id;
        let (surf_name, tin, bvh) = {
            let surf = self
                .surfaces
                .iter()
                .find(|s| s.id == surface_id)
                .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;
            let tin = surf.tin.as_ref().map(Arc::clone).ok_or_else(|| {
                AppError::InvalidParameter(format!(
                    "Project To Surface: surface '{}' is Cold or has no loaded TIN.",
                    surf.name
                ))
            })?;
            let bvh = surf.bvh.as_ref().map(Arc::clone).ok_or_else(|| {
                AppError::InvalidParameter(format!(
                    "Project To Surface: surface '{}' has no loaded spatial index.",
                    surf.name
                ))
            })?;
            (surf.name.clone(), tin, bvh)
        };
        let (index, before, next_pt_idx, next_pl_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pt_len = active_raw.points.points.len();
            let pl_len = active_raw.strings.polylines.len();
            let Some((idx, snap)) = self.capture_source_snapshot(source_layer_id, kind, entity_id)
            else {
                return Ok(0);
            };
            (idx, snap, pt_len, pl_len)
        };
        let mut outside = 0usize;
        let mut after = before.clone();
        match &mut after {
            EntitySnapshot::Point {
                position, layer, ..
            } => {
                let res = project_to_surface(&[*position], &tin, &bvh)?;
                outside += res.outside_vertex_count;
                if let Some(&p) = res.vertices.first() {
                    *position = p;
                }
                if eff_create_new {
                    *layer = active_name;
                }
            }
            EntitySnapshot::Polyline { polyline, .. } => {
                let density = self.edit.tool_params.sampling_density_options();
                let insert_edges = self.edit.tool_params.project_insert_edge_intersections;
                let res = project_to_surface_with_density(
                    &polyline.vertices,
                    polyline.closed,
                    &tin,
                    &bvh,
                    angle_deg,
                    side,
                    ref_point,
                    insert_edges,
                    density,
                )?;
                outside += res.outside_vertex_count;
                polyline.vertices = res.vertices;
                if eff_create_new {
                    polyline.layer = active_name;
                }
            }
            EntitySnapshot::Text { .. } => return Ok(0),
        }
        let change = if eff_create_new {
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            let new_idx = match kind {
                EditEntityKind::Point => next_pt_idx,
                EditEntityKind::Polyline => next_pl_idx,
                EditEntityKind::Text => return Ok(0),
            };
            EntityChange {
                kind,
                entity_id: new_id,
                index: new_idx,
                before: None,
                after: Some(after),
            }
        } else {
            EntityChange {
                kind,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Project To Surface 1 element(s) on '{surf_name}'"),
            changes: vec![change],
        })?;
        if outside > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "Project To Surface: {outside} vertex(es) fell outside surface '{surf_name}' and kept original Z."
                ),
            );
        }
        Ok(1)
    }

    /// Texts are ignored with `WARN`. Commits ONE `EditChangeSet`.
    pub fn edit_project_to_rl_selected(&mut self, rl: f64) -> Result<usize, AppError> {
        let angle = self.edit.tool_params.project_angle_deg;
        let side = self.edit.tool_params.project_angle_side;
        let create_new = self.edit.tool_params.project_output_mode == ElementOutputMode::CreateNew;
        self.edit_project_to_rl_inner("Project To RL", rl, angle, side, create_new)
    }

    fn edit_project_to_rl_inner(
        &mut self,
        op_name: &str,
        rl: f64,
        angle_deg: f64,
        side: OffsetSide,
        create_new: bool,
    ) -> Result<usize, AppError> {
        if !rl.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "{op_name} target elevation must be finite, got {rl}."
            )));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let targets = self.collect_visible_layer_entities_for_tool(
            op_name,
            &[EditEntityKind::Point, EditEntityKind::Polyline],
        )?;
        if targets.is_empty() {
            return Ok(0);
        }

        let (captured, mut next_pt_idx, mut next_pl_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pt_len = active_raw.points.points.len();
            let pl_len = active_raw.strings.polylines.len();
            let mut items = Vec::with_capacity(targets.len());
            for src in targets {
                if let Some((idx, snap)) =
                    self.capture_source_snapshot(&src.layer_id, src.kind, src.entity_id)
                {
                    items.push((src.layer_id, src.kind, src.entity_id, idx, snap));
                }
            }
            (items, pt_len, pl_len)
        };

        let mut changes = Vec::with_capacity(captured.len());
        for (src_layer_id, kind, entity_id, index, before) in captured {
            let eff_create_new = create_new || src_layer_id != active_id;
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Point {
                    position, layer, ..
                } => {
                    let projected = project_to_rl(&[*position], rl)?;
                    if let Some(&p) = projected.first() {
                        *position = p;
                    }
                    if eff_create_new {
                        *layer = active_name.clone();
                    }
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    let density = self.edit.tool_params.sampling_density_options();
                    let projected = project_to_rl_angled(
                        &polyline.vertices,
                        polyline.closed,
                        rl,
                        angle_deg,
                        side,
                    )?;
                    polyline.vertices =
                        resample_polyline_density(&projected, polyline.closed, density)?;
                    if eff_create_new {
                        polyline.layer = active_name.clone();
                    }
                }
                EntitySnapshot::Text { .. } => continue,
            }
            if eff_create_new {
                let new_id = self.allocate_id_on_active_layer(&active_id)?;
                let new_idx = match kind {
                    EditEntityKind::Point => {
                        let i = next_pt_idx;
                        next_pt_idx += 1;
                        i
                    }
                    EditEntityKind::Polyline => {
                        let i = next_pl_idx;
                        next_pl_idx += 1;
                        i
                    }
                    EditEntityKind::Text => continue,
                };
                changes.push(EntityChange {
                    kind,
                    entity_id: new_id,
                    index: new_idx,
                    before: None,
                    after: Some(after),
                });
            } else {
                changes.push(EntityChange {
                    kind,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                });
            }
        }
        if changes.is_empty() {
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("{op_name} {count} element(s) to RL {rl:.3} m"),
            changes,
        })?;
        Ok(count)
    }

    /// Drape selected active-layer polylines (open & closed) and points onto `surface_id`.
    ///
    /// Rejects Cold surfaces without silently hydrating them. Use
    /// [`Self::edit_drape_selected_with_confirm`] with `confirm_cold_hydrate = true` after
    /// explicit user confirmation.
    pub fn edit_drape_selected(
        &mut self,
        surface_id: &str,
        insert_edge_intersections: bool,
    ) -> Result<EditSurfaceDispatch, AppError> {
        self.edit_drape_selected_with_confirm(surface_id, insert_edge_intersections, false)
    }

    /// Drape selected active-layer polylines and points onto `surface_id`, optionally hydrating
    /// a Cold surface only when `confirm_cold_hydrate` is explicitly `true`.
    pub fn edit_drape_selected_with_confirm(
        &mut self,
        surface_id: &str,
        insert_edge_intersections: bool,
        confirm_cold_hydrate: bool,
    ) -> Result<EditSurfaceDispatch, AppError> {
        let create_new = self.edit.tool_params.drape_output_mode == ElementOutputMode::CreateNew;
        let sampling_density_m = self.edit.tool_params.sampling_density_options().spacing_m;
        self.run_edit_surface_op(
            surface_id,
            EditSurfaceOpKind::Drape {
                insert_edge_intersections,
                create_new,
                sampling_density_m,
            },
            confirm_cold_hydrate,
        )
    }

    /// Project › To Surface: update Z of selected active-layer polylines and points from
    /// `surface_id` without inserting new vertices.
    ///
    /// Rejects Cold surfaces without silently hydrating them. Use
    /// [`Self::edit_project_to_surface_selected_with_confirm`] with `confirm_cold_hydrate = true`
    /// after explicit user confirmation.
    pub fn edit_project_to_surface_selected(
        &mut self,
        surface_id: &str,
    ) -> Result<EditSurfaceDispatch, AppError> {
        self.edit_project_to_surface_selected_with_confirm(surface_id, false)
    }

    /// Project › To Surface with explicit Cold surface hydration confirmation flag.
    pub fn edit_project_to_surface_selected_with_confirm(
        &mut self,
        surface_id: &str,
        confirm_cold_hydrate: bool,
    ) -> Result<EditSurfaceDispatch, AppError> {
        let angle_deg = self.edit.tool_params.project_angle_deg;
        let side = self.edit.tool_params.project_angle_side;
        let create_new = self.edit.tool_params.project_output_mode == ElementOutputMode::CreateNew;
        let insert_edge_intersections = self.edit.tool_params.project_insert_edge_intersections;
        let sampling_density_m = self.edit.tool_params.sampling_density_options().spacing_m;
        self.run_edit_surface_op(
            surface_id,
            EditSurfaceOpKind::ProjectToSurface {
                angle_deg,
                side,
                create_new,
                insert_edge_intersections,
                sampling_density_m,
            },
            confirm_cold_hydrate,
        )
    }

    fn run_edit_surface_op(
        &mut self,
        surface_id: &str,
        op: EditSurfaceOpKind,
        confirm_cold_hydrate: bool,
    ) -> Result<EditSurfaceDispatch, AppError> {
        let (op_name, create_new) = match op {
            EditSurfaceOpKind::Drape { create_new, .. } => ("Drape", create_new),
            EditSurfaceOpKind::ProjectToSurface { create_new, .. } => {
                ("Project To Surface", create_new)
            }
        };
        let (active_id, active_name) = self.active_layer_name_owned()?;

        // Cold Surface Guard: NEVER silently hydrate a Cold surface.
        let (surf_name, is_cold) = {
            let surf = self
                .surfaces
                .iter()
                .find(|s| s.id == surface_id)
                .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;
            (
                surf.name.clone(),
                surf.is_cold() || surf.tin.is_none() || surf.bvh.is_none(),
            )
        };
        if is_cold {
            if !confirm_cold_hydrate {
                let msg = format!(
                    "{op_name}: surface '{surf_name}' is Cold (not loaded in memory). Confirm loading before applying."
                );
                self.status_message = msg.clone();
                self.feedback.push(FeedbackLevel::Warn, msg.clone());
                return Err(AppError::InvalidParameter(msg));
            }
            self.hydrate_surface_layer(surface_id)?;
        }

        let (tin, bvh) = {
            let surf = self
                .surfaces
                .iter()
                .find(|s| s.id == surface_id)
                .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;
            let tin = surf.tin.as_ref().map(Arc::clone).ok_or_else(|| {
                AppError::InvalidParameter(format!(
                    "{op_name}: surface '{surf_name}' has no loaded TIN mesh."
                ))
            })?;
            let bvh = surf.bvh.as_ref().map(Arc::clone).ok_or_else(|| {
                AppError::InvalidParameter(format!(
                    "{op_name}: surface '{surf_name}' has no loaded spatial index."
                ))
            })?;
            (tin, bvh)
        };

        let targets = self.collect_visible_layer_entities_for_tool(
            op_name,
            &[EditEntityKind::Point, EditEntityKind::Polyline],
        )?;
        if targets.is_empty() {
            return Ok(EditSurfaceDispatch::AppliedSync {
                entity_count: 0,
                outside_vertex_count: 0,
                inserted_vertex_count: 0,
            });
        }

        // Heavy surface (> 20,000 triangles) -> offload to background worker.
        if tin.triangles.len() > EDIT_SURFACE_WORKER_TRIANGLE_THRESHOLD {
            let entities = {
                let mut list = Vec::with_capacity(targets.len());
                for src in targets {
                    let Some((_, snap)) =
                        self.capture_source_snapshot(&src.layer_id, src.kind, src.entity_id)
                    else {
                        continue;
                    };
                    match snap {
                        EntitySnapshot::Point { position, .. } => {
                            list.push(EditSurfaceEntityInput::Point {
                                source_layer_id: src.layer_id,
                                entity_id: src.entity_id,
                                position,
                            });
                        }
                        EntitySnapshot::Polyline { polyline, .. } => {
                            list.push(EditSurfaceEntityInput::Polyline {
                                source_layer_id: src.layer_id,
                                entity_id: src.entity_id,
                                vertices: polyline.vertices,
                                closed: polyline.closed,
                            });
                        }
                        EntitySnapshot::Text { .. } => {}
                    }
                }
                list
            };
            if entities.is_empty() {
                return Ok(EditSurfaceDispatch::AppliedSync {
                    entity_count: 0,
                    outside_vertex_count: 0,
                    inserted_vertex_count: 0,
                });
            }
            let job = self.worker.submit(
                format!("{op_name} on '{surf_name}'"),
                JobRequest::RunEditSurfaceOp {
                    layer_id: active_id,
                    surface_name: surf_name.clone(),
                    op,
                    tin,
                    bvh,
                    entities,
                },
            );
            let job_id = job.job_id;
            let msg = format!("{op_name}: running on heavy surface '{surf_name}' in background...");
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(EditSurfaceDispatch::DispatchedWorker { job_id });
        }

        // Synchronous path (<= 20,000 triangles).
        let (captured, mut next_pt_idx, mut next_pl_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pt_len = active_raw.points.points.len();
            let pl_len = active_raw.strings.polylines.len();
            let mut items = Vec::with_capacity(targets.len());
            for src in targets {
                if let Some((index, before)) =
                    self.capture_source_snapshot(&src.layer_id, src.kind, src.entity_id)
                {
                    items.push((src.layer_id, src.kind, src.entity_id, index, before));
                }
            }
            (items, pt_len, pl_len)
        };

        let mut changes = Vec::with_capacity(captured.len());
        let mut outside_vertex_count = 0usize;
        let mut inserted_vertex_count = 0usize;

        for (src_layer_id, kind, entity_id, index, before) in captured {
            let eff_create_new = create_new || src_layer_id != active_id;
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Point {
                    position, layer, ..
                } => {
                    let res = project_to_surface(&[*position], &tin, &bvh)?;
                    outside_vertex_count += res.outside_vertex_count;
                    if let Some(&p) = res.vertices.first() {
                        *position = p;
                    }
                    if eff_create_new {
                        *layer = active_name.clone();
                    }
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    let res = match op {
                        EditSurfaceOpKind::Drape {
                            insert_edge_intersections,
                            sampling_density_m,
                            ..
                        } => drape_polyline_with_density(
                            &polyline.vertices,
                            polyline.closed,
                            &tin,
                            &bvh,
                            insert_edge_intersections,
                            SamplingDensityOptions::with_spacing(sampling_density_m),
                        )?,
                        EditSurfaceOpKind::ProjectToSurface {
                            angle_deg,
                            side,
                            insert_edge_intersections,
                            sampling_density_m,
                            ..
                        } => project_to_surface_with_density(
                            &polyline.vertices,
                            polyline.closed,
                            &tin,
                            &bvh,
                            angle_deg,
                            side,
                            None,
                            insert_edge_intersections,
                            SamplingDensityOptions::with_spacing(sampling_density_m),
                        )?,
                    };
                    outside_vertex_count += res.outside_vertex_count;
                    inserted_vertex_count += res.inserted_vertex_count;
                    polyline.vertices = res.vertices;
                    if eff_create_new {
                        polyline.layer = active_name.clone();
                    }
                }
                EntitySnapshot::Text { .. } => continue,
            }
            if eff_create_new {
                let new_id = self.allocate_id_on_active_layer(&active_id)?;
                let new_idx = match kind {
                    EditEntityKind::Point => {
                        let i = next_pt_idx;
                        next_pt_idx += 1;
                        i
                    }
                    EditEntityKind::Polyline => {
                        let i = next_pl_idx;
                        next_pl_idx += 1;
                        i
                    }
                    EditEntityKind::Text => continue,
                };
                changes.push(EntityChange {
                    kind,
                    entity_id: new_id,
                    index: new_idx,
                    before: None,
                    after: Some(after),
                });
            } else {
                changes.push(EntityChange {
                    kind,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                });
            }
        }

        if changes.is_empty() {
            return Ok(EditSurfaceDispatch::AppliedSync {
                entity_count: 0,
                outside_vertex_count,
                inserted_vertex_count,
            });
        }

        let entity_count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("{op_name} {entity_count} element(s) on '{surf_name}'"),
            changes,
        })?;
        if outside_vertex_count > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "{op_name}: {outside_vertex_count} vertex/vertices fell outside surface '{surf_name}' (original Z kept)."
                ),
            );
        }
        Ok(EditSurfaceDispatch::AppliedSync {
            entity_count,
            outside_vertex_count,
            inserted_vertex_count,
        })
    }

    /// Commit completed background `JobResult::EditSurfaceOp` as ONE `EditChangeSet` when the
    /// active edit session is still targeting `layer_id`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_edit_surface_op_worker_result(
        &mut self,
        layer_id: String,
        surface_name: String,
        op: EditSurfaceOpKind,
        outputs: Vec<EditSurfaceEntityOutput>,
        outside_vertex_count: usize,
        inserted_vertex_count: usize,
        elapsed_ms: f64,
    ) {
        let (op_name, create_new) = match op {
            EditSurfaceOpKind::Drape { create_new, .. } => ("Drape", create_new),
            EditSurfaceOpKind::ProjectToSurface { create_new, .. } => {
                ("Project To Surface", create_new)
            }
        };
        if self.edit.active_layer_id.as_deref() != Some(layer_id.as_str()) {
            let msg = format!(
                "{op_name}: background result discarded because active edit session changed."
            );
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            return;
        }
        let Some((layer_name, mut next_pt_idx, mut next_pl_idx)) = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .and_then(|b| {
                let raw = b.raw_data.as_ref()?;
                Some((
                    b.name.clone(),
                    raw.points.points.len(),
                    raw.strings.polylines.len(),
                ))
            })
        else {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!("{op_name}: target layer '{layer_id}' is no longer loaded."),
            );
            return;
        };

        let mut captured_map = Vec::with_capacity(outputs.len());
        for out in &outputs {
            match out {
                EditSurfaceEntityOutput::Point {
                    source_layer_id,
                    entity_id,
                    ..
                } => {
                    if let Some((idx, snap)) = self.capture_source_snapshot(
                        source_layer_id,
                        EditEntityKind::Point,
                        *entity_id,
                    ) {
                        captured_map.push((
                            source_layer_id.clone(),
                            EditEntityKind::Point,
                            *entity_id,
                            idx,
                            snap,
                        ));
                    }
                }
                EditSurfaceEntityOutput::Polyline {
                    source_layer_id,
                    entity_id,
                    ..
                } => {
                    if let Some((idx, snap)) = self.capture_source_snapshot(
                        source_layer_id,
                        EditEntityKind::Polyline,
                        *entity_id,
                    ) {
                        captured_map.push((
                            source_layer_id.clone(),
                            EditEntityKind::Polyline,
                            *entity_id,
                            idx,
                            snap,
                        ));
                    }
                }
            }
        }

        let mut changes = Vec::with_capacity(outputs.len());
        for out in outputs {
            match out {
                EditSurfaceEntityOutput::Point {
                    source_layer_id,
                    entity_id,
                    position,
                } => {
                    if let Some((_, _, _, index, before)) =
                        captured_map.iter().find(|(lid, k, id, _, _)| {
                            lid == &source_layer_id
                                && *k == EditEntityKind::Point
                                && *id == entity_id
                        })
                    {
                        let eff_create_new = create_new || source_layer_id != layer_id;
                        let mut after = before.clone();
                        if let EntitySnapshot::Point {
                            position: ref mut p,
                            ref mut layer,
                            ..
                        } = after
                        {
                            *p = position;
                            if eff_create_new {
                                *layer = layer_name.clone();
                            }
                        }
                        if eff_create_new {
                            if let Ok(new_id) = self.allocate_id_on_active_layer(&layer_id) {
                                changes.push(EntityChange {
                                    kind: EditEntityKind::Point,
                                    entity_id: new_id,
                                    index: next_pt_idx,
                                    before: None,
                                    after: Some(after),
                                });
                                next_pt_idx += 1;
                            }
                        } else {
                            changes.push(EntityChange {
                                kind: EditEntityKind::Point,
                                entity_id,
                                index: *index,
                                before: Some(before.clone()),
                                after: Some(after),
                            });
                        }
                    }
                }
                EditSurfaceEntityOutput::Polyline {
                    source_layer_id,
                    entity_id,
                    vertices,
                } => {
                    if let Some((_, _, _, index, before)) =
                        captured_map.iter().find(|(lid, k, id, _, _)| {
                            lid == &source_layer_id
                                && *k == EditEntityKind::Polyline
                                && *id == entity_id
                        })
                    {
                        let eff_create_new = create_new || source_layer_id != layer_id;
                        let mut after = before.clone();
                        if let EntitySnapshot::Polyline {
                            polyline: ref mut pl,
                            ..
                        } = after
                        {
                            pl.vertices = vertices;
                            if eff_create_new {
                                pl.layer = layer_name.clone();
                            }
                        }
                        if eff_create_new {
                            if let Ok(new_id) = self.allocate_id_on_active_layer(&layer_id) {
                                changes.push(EntityChange {
                                    kind: EditEntityKind::Polyline,
                                    entity_id: new_id,
                                    index: next_pl_idx,
                                    before: None,
                                    after: Some(after),
                                });
                                next_pl_idx += 1;
                            }
                        } else {
                            changes.push(EntityChange {
                                kind: EditEntityKind::Polyline,
                                entity_id,
                                index: *index,
                                before: Some(before.clone()),
                                after: Some(after),
                            });
                        }
                    }
                }
            }
        }

        if changes.is_empty() {
            return;
        }
        let count = changes.len();
        let label = format!("{op_name} {count} element(s) on '{surface_name}'");
        if let Err(err) = self.apply_changeset_to_active_layer(EditChangeSet { label, changes }) {
            self.last_error = Some(err.to_string());
            return;
        }
        if outside_vertex_count > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "{op_name}: {outside_vertex_count} vertex/vertices fell outside surface '{surface_name}' (original Z kept)."
                ),
            );
        }
        let extra = if inserted_vertex_count > 0 {
            format!(", +{inserted_vertex_count} inserted vertices")
        } else {
            String::new()
        };
        let msg = format!(
            "{op_name}: updated {count} element(s) on '{surface_name}'{extra} in {elapsed_ms:.0} ms."
        );
        self.status_message = msg.clone();
        self.feedback.push(FeedbackLevel::Info, msg);
    }

    // -------------------------------------------------------------------------
    // Headless E5 Tool Operations (Offset & Copy › Parallel)
    // -------------------------------------------------------------------------

    /// Offset a single polyline in the active edit layer by `distance` toward `side` (+ `delta_z`),
    /// honoring `output_mode` (`CreateNew` or `EditExisting`), as ONE `EditChangeSet`.
    pub fn edit_offset_single_polyline(
        &mut self,
        entity_id: u64,
        distance: f64,
        side: OffsetSide,
        delta_z: f64,
        output_mode: ElementOutputMode,
    ) -> Result<(), AppError> {
        let (active_id, _) = self.active_layer_name_owned()?;
        self.edit_offset_single_polyline_from_layer(
            &active_id,
            entity_id,
            distance,
            side,
            delta_z,
            output_mode,
        )
    }

    /// Offset a single polyline from any visible loaded `source_layer_id` by `distance` toward
    /// `side` (+ `delta_z`), committing ONE `EditChangeSet` into the active edit layer.
    /// Non-edit source layers are always read-only (output is created as a new polyline).
    pub fn edit_offset_single_polyline_from_layer(
        &mut self,
        source_layer_id: &str,
        entity_id: u64,
        distance: f64,
        side: OffsetSide,
        delta_z: f64,
        output_mode: ElementOutputMode,
    ) -> Result<(), AppError> {
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let eff_edit_existing =
            output_mode == ElementOutputMode::EditExisting && source_layer_id == active_id;
        let (index, before, next_pl_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pl_len = active_raw.strings.polylines.len();
            let (idx, snap) = self
                .capture_source_snapshot(source_layer_id, EditEntityKind::Polyline, entity_id)
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!(
                        "Polyline #{entity_id} not found in layer '{source_layer_id}'."
                    ))
                })?;
            (idx, snap, pl_len)
        };
        let EntitySnapshot::Polyline {
            ref polyline,
            ref style,
            ref metadata,
        } = before
        else {
            return Err(AppError::InvalidParameter(
                "Offset requires a polyline or polygon.".to_string(),
            ));
        };
        let options = OffsetOptions {
            distance,
            side,
            delta_z,
            miter_limit: DEFAULT_MITER_LIMIT,
        };
        let density = self.edit.tool_params.sampling_density_options();
        let raw_vertices = offset_polyline(&polyline.vertices, polyline.closed, options)?;
        let new_vertices = resample_polyline_density(&raw_vertices, polyline.closed, density)?;
        let new_poly = Polyline3D {
            vertices: new_vertices,
            closed: polyline.closed,
            layer: active_name,
            string_id: polyline.string_id.clone(),
        };
        let change = if eff_edit_existing {
            EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before.clone()),
                after: Some(EntitySnapshot::Polyline {
                    polyline: new_poly,
                    style: style.clone(),
                    metadata: metadata.clone(),
                }),
            }
        } else {
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: new_id,
                index: next_pl_idx,
                before: None,
                after: Some(EntitySnapshot::Polyline {
                    polyline: new_poly,
                    style: style.clone(),
                    metadata: metadata.clone(),
                }),
            }
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Offset string #{entity_id}"),
            changes: vec![change],
        })?;
        Ok(())
    }

    /// Offset selected active-layer polylines (open or closed) horizontally by `distance` (m)
    /// toward `side` and vertically by `delta_z` (m), honoring `tool_params.offset_output_mode`.
    pub fn edit_offset_selected(
        &mut self,
        distance: f64,
        side: OffsetSide,
        delta_z: f64,
    ) -> Result<usize, AppError> {
        let create_new = self.edit.tool_params.offset_output_mode == ElementOutputMode::CreateNew;
        self.edit_offset_selected_inner("Offset", distance, side, delta_z, create_new)
    }

    /// Copy › Parallel: create `count` parallel copies of selected active-layer entities
    /// (`Point`, `Polyline`, `Text`) along the XY unit direction from `base` to `direction_point`,
    /// spaced by `distance` (m) per copy, preserving each element's original elevation (`ΔZ = 0.0`).
    ///
    /// Creates new entities in the active edit layer and commits all created entities
    /// in ONE `EditChangeSet`.
    pub fn edit_copy_parallel_selected(
        &mut self,
        base: Vec3,
        direction_point: Vec3,
        distance: f64,
        count: usize,
    ) -> Result<Vec<u64>, AppError> {
        if !base.is_finite() || !direction_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Copy Parallel: base and direction points must be finite.".to_string(),
            ));
        }
        if !distance.is_finite() || distance <= 0.0 {
            return Err(AppError::InvalidParameter(format!(
                "Copy Parallel: distance must be finite and > 0.0, got {distance}."
            )));
        }
        if count == 0 {
            return Err(AppError::InvalidParameter(
                "Copy Parallel: count must be >= 1.".to_string(),
            ));
        }
        let d_local = LocalFrame::new(base).to_local(direction_point);
        let len_xy = d_local.x.hypot(d_local.y);
        if len_xy <= 1e-12 {
            return Err(AppError::InvalidParameter(
                "Copy Parallel: base point and direction point must be distinct in XY.".to_string(),
            ));
        }
        let step = Vec3::new(
            (d_local.x / len_xy) * distance,
            (d_local.y / len_xy) * distance,
            0.0,
        );
        self.edit_linear_copy_selected("Copy Parallel", step, count)
            .map(|items| items.into_iter().map(|(_, id)| id).collect())
    }

    fn edit_offset_selected_inner(
        &mut self,
        tool_name: &str,
        distance: f64,
        side: OffsetSide,
        delta_z: f64,
        create_new: bool,
    ) -> Result<usize, AppError> {
        if !distance.is_finite() || distance < 0.0 {
            return Err(AppError::InvalidParameter(format!(
                "{tool_name}: distance must be finite and >= 0.0, got {distance}."
            )));
        }
        if !delta_z.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "{tool_name}: Δz must be finite, got {delta_z}."
            )));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let targets =
            self.collect_visible_layer_entities_for_tool(tool_name, &[EditEntityKind::Polyline])?;
        if targets.is_empty() {
            return Ok(0);
        }

        let (captured, mut next_pl_idx) = {
            let active_raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let pl_len = active_raw.strings.polylines.len();
            let mut items = Vec::with_capacity(targets.len());
            for src in targets {
                if let Some((index, snap)) = self.capture_source_snapshot(
                    &src.layer_id,
                    EditEntityKind::Polyline,
                    src.entity_id,
                ) {
                    items.push((src.layer_id, src.entity_id, index, snap));
                }
            }
            (items, pl_len)
        };

        let options = OffsetOptions {
            distance,
            side,
            delta_z,
            miter_limit: DEFAULT_MITER_LIMIT,
        };

        let density = self.edit.tool_params.sampling_density_options();
        let mut changes = Vec::with_capacity(captured.len());
        let mut last_err: Option<String> = None;

        for (src_layer_id, src_id, index, snap) in captured {
            let eff_create_new = create_new || src_layer_id != active_id;
            let EntitySnapshot::Polyline {
                ref polyline,
                ref style,
                ref metadata,
            } = snap
            else {
                continue;
            };
            match offset_polyline(&polyline.vertices, polyline.closed, options)
                .and_then(|v| resample_polyline_density(&v, polyline.closed, density))
            {
                Ok(new_vertices) => {
                    let new_poly = Polyline3D {
                        vertices: new_vertices,
                        closed: polyline.closed,
                        layer: active_name.clone(),
                        string_id: polyline.string_id.clone(),
                    };
                    if eff_create_new {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        changes.push(EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id: new_id,
                            index: next_pl_idx,
                            before: None,
                            after: Some(EntitySnapshot::Polyline {
                                polyline: new_poly,
                                style: style.clone(),
                                metadata: metadata.clone(),
                            }),
                        });
                        next_pl_idx += 1;
                    } else {
                        let style_cloned = style.clone();
                        let metadata_cloned = metadata.clone();
                        changes.push(EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id: src_id,
                            index,
                            before: Some(snap),
                            after: Some(EntitySnapshot::Polyline {
                                polyline: new_poly,
                                style: style_cloned,
                                metadata: metadata_cloned,
                            }),
                        });
                    }
                }
                Err(err) => {
                    let warn_msg = format!("{tool_name}: skipped string #{src_id} ({err}).");
                    self.feedback.push(FeedbackLevel::Warn, warn_msg.clone());
                    last_err = Some(warn_msg);
                }
            }
        }

        if changes.is_empty() {
            let err_msg = last_err
                .unwrap_or_else(|| format!("{tool_name}: no selected strings could be offset."));
            self.status_message = err_msg.clone();
            return Err(AppError::InvalidParameter(err_msg));
        }

        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("{tool_name} ({count} string(s))"),
            changes,
        })?;
        Ok(count)
    }

    // -------------------------------------------------------------------------
    // Convert Tools: To Polygons, To Lines, To Points
    // -------------------------------------------------------------------------

    /// Handle a direct viewport click while a Convert tool (`To Polygons`, `To Lines`, `To Points`)
    /// is active. Returns `Ok(true)` if the clicked element was converted immediately.
    pub fn edit_convert_click_at_screen(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<bool, AppError> {
        let tool = self.edit.active_tool;
        if !tool.is_convert_tool() {
            return Ok(false);
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let Some(hit) =
            self.find_nearest_cad_element_hover(screen_x, screen_y, viewport_w, viewport_h, false)?
        else {
            return Ok(false);
        };
        if hit.layer_id != active_id {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "{}: ignored element in layer '{}' (active edit layer is '{}').",
                    tool_display_name(tool),
                    hit.layer_name,
                    self.active_edit_layer_name().unwrap_or(&active_id)
                ),
            );
            return Ok(false);
        }

        let single_target = match (tool, hit.kind) {
            (EditTool::ConvertToPolygons, InspectedElementKind::Line) => {
                Some((EditEntityKind::Polyline, hit.element_id))
            }
            (EditTool::ConvertToLines, InspectedElementKind::Polygon) => {
                Some((EditEntityKind::Polyline, hit.element_id))
            }
            (
                EditTool::ConvertToPoints,
                InspectedElementKind::Line | InspectedElementKind::Polygon,
            ) => Some((EditEntityKind::Polyline, hit.element_id)),
            _ => None,
        };

        if let Some(target) = single_target {
            let converted = match tool {
                EditTool::ConvertToPolygons => self.edit_convert_entities_to_polygons(&[target])?,
                EditTool::ConvertToLines => self.edit_convert_entities_to_lines(&[target])?,
                EditTool::ConvertToPoints => self.edit_convert_entities_to_points(&[target])?,
                _ => 0,
            };
            return Ok(converted > 0);
        }
        Ok(false)
    }

    /// Convert selected active-layer Lines (`>= 3` vertices) and/or scattered Points (`>= 3` points,
    /// ordered spatially around their centroid) into closed Polygons as ONE `EditChangeSet`.
    pub fn edit_convert_selected_to_polygons(&mut self) -> Result<usize, AppError> {
        let targets = self.collect_active_layer_entities_for_tool(
            "Convert To Polygons",
            &[EditEntityKind::Polyline, EditEntityKind::Point],
        )?;
        self.edit_convert_entities_to_polygons(&targets)
    }

    fn edit_convert_entities_to_polygons(
        &mut self,
        targets: &[(EditEntityKind, u64)],
    ) -> Result<usize, AppError> {
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let (raw_pl_len, captured_polylines, captured_points) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            let mut pls = Vec::new();
            let mut pts = Vec::new();
            for &(kind, eid) in targets {
                match kind {
                    EditEntityKind::Polyline => {
                        if let Some((idx, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid)
                        {
                            pls.push((idx, eid, snap));
                        }
                    }
                    EditEntityKind::Point => {
                        if let Some((idx, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid)
                        {
                            pts.push((idx, eid, snap));
                        }
                    }
                    EditEntityKind::Text => {}
                }
            }
            (raw.strings.polylines.len(), pls, pts)
        };

        let mut changes = Vec::new();
        let mut converted_count = 0usize;

        for (index, entity_id, before) in captured_polylines {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            if polyline.closed {
                continue;
            }
            if polyline.vertices.len() < 3 {
                self.feedback.push(
                    FeedbackLevel::Warn,
                    format!(
                        "Convert To Polygons: skipped line #{entity_id} (requires at least 3 vertices, has {}).",
                        polyline.vertices.len()
                    ),
                );
                continue;
            }
            let mut after_poly = polyline.clone();
            after_poly.closed = true;
            changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before.clone()),
                after: Some(EntitySnapshot::Polyline {
                    polyline: after_poly,
                    style: style.clone(),
                    metadata: metadata.clone(),
                }),
            });
            converted_count += 1;
        }

        if !captured_points.is_empty() {
            if captured_points.len() < 3 {
                self.feedback.push(
                    FeedbackLevel::Warn,
                    format!(
                        "Convert To Polygons: need at least 3 points to form a polygon (selected {}).",
                        captured_points.len()
                    ),
                );
            } else {
                let mut coords = Vec::with_capacity(captured_points.len());
                let mut first_color: Option<[f32; 4]> = None;
                for (_, _, snap) in &captured_points {
                    if let EntitySnapshot::Point {
                        position, color, ..
                    } = snap
                    {
                        coords.push(*position);
                        if first_color.is_none() {
                            first_color = *color;
                        }
                    }
                }
                let ordered = order_points_to_polygon(&coords)?;

                // Delete source points in descending index order so undo restores exact slots.
                let mut pt_deletes = captured_points;
                pt_deletes.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (index, entity_id, snap) in pt_deletes {
                    changes.push(EntityChange {
                        kind: EditEntityKind::Point,
                        entity_id,
                        index,
                        before: Some(snap),
                        after: None,
                    });
                }

                let new_id = self.allocate_id_on_active_layer(&active_id)?;
                let style = first_color.map(|c| CadEntityStyle {
                    color: Some(c),
                    ..Default::default()
                });
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: new_id,
                    index: raw_pl_len,
                    before: None,
                    after: Some(EntitySnapshot::Polyline {
                        polyline: Polyline3D {
                            vertices: ordered,
                            closed: true,
                            layer: active_name,
                            string_id: None,
                        },
                        style,
                        metadata: None,
                    }),
                });
                converted_count += 1;
            }
        }

        if changes.is_empty() {
            self.status_message =
                "Convert To Polygons: no eligible elements converted.".to_string();
            return Ok(0);
        }

        let label = format!("Convert To Polygons ({converted_count} element(s))");
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: label.clone(),
            changes,
        })?;
        self.feedback.push(FeedbackLevel::Info, label);
        Ok(converted_count)
    }

    /// Convert selected active-layer Polygons (to open Lines) and/or scattered Points (`>= 2`
    /// points, ordered spatially along a nearest-neighbor chain) into open Lines as ONE `EditChangeSet`.
    pub fn edit_convert_selected_to_lines(&mut self) -> Result<usize, AppError> {
        let targets = self.collect_active_layer_entities_for_tool(
            "Convert To Lines",
            &[EditEntityKind::Polyline, EditEntityKind::Point],
        )?;
        self.edit_convert_entities_to_lines(&targets)
    }

    fn edit_convert_entities_to_lines(
        &mut self,
        targets: &[(EditEntityKind, u64)],
    ) -> Result<usize, AppError> {
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let (raw_pl_len, captured_polylines, captured_points) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            let mut pls = Vec::new();
            let mut pts = Vec::new();
            for &(kind, eid) in targets {
                match kind {
                    EditEntityKind::Polyline => {
                        if let Some((idx, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid)
                        {
                            pls.push((idx, eid, snap));
                        }
                    }
                    EditEntityKind::Point => {
                        if let Some((idx, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid)
                        {
                            pts.push((idx, eid, snap));
                        }
                    }
                    EditEntityKind::Text => {}
                }
            }
            (raw.strings.polylines.len(), pls, pts)
        };

        let mut changes = Vec::new();
        let mut converted_count = 0usize;

        for (index, entity_id, before) in captured_polylines {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            if !polyline.closed {
                continue;
            }
            let mut after_poly = polyline.clone();
            after_poly.closed = false;
            changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before.clone()),
                after: Some(EntitySnapshot::Polyline {
                    polyline: after_poly,
                    style: style.clone(),
                    metadata: metadata.clone(),
                }),
            });
            converted_count += 1;
        }

        if !captured_points.is_empty() {
            if captured_points.len() < 2 {
                self.feedback.push(
                    FeedbackLevel::Warn,
                    "Convert To Lines: need at least 2 points to form a line (selected 1)."
                        .to_string(),
                );
            } else {
                let mut coords = Vec::with_capacity(captured_points.len());
                let mut first_color: Option<[f32; 4]> = None;
                for (_, _, snap) in &captured_points {
                    if let EntitySnapshot::Point {
                        position, color, ..
                    } = snap
                    {
                        coords.push(*position);
                        if first_color.is_none() {
                            first_color = *color;
                        }
                    }
                }
                let ordered = order_points_to_line(&coords)?;

                let mut pt_deletes = captured_points;
                pt_deletes.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (index, entity_id, snap) in pt_deletes {
                    changes.push(EntityChange {
                        kind: EditEntityKind::Point,
                        entity_id,
                        index,
                        before: Some(snap),
                        after: None,
                    });
                }

                let new_id = self.allocate_id_on_active_layer(&active_id)?;
                let style = first_color.map(|c| CadEntityStyle {
                    color: Some(c),
                    ..Default::default()
                });
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: new_id,
                    index: raw_pl_len,
                    before: None,
                    after: Some(EntitySnapshot::Polyline {
                        polyline: Polyline3D {
                            vertices: ordered,
                            closed: false,
                            layer: active_name,
                            string_id: None,
                        },
                        style,
                        metadata: None,
                    }),
                });
                converted_count += 1;
            }
        }

        if changes.is_empty() {
            self.status_message = "Convert To Lines: no eligible elements converted.".to_string();
            return Ok(0);
        }

        let label = format!("Convert To Lines ({converted_count} element(s))");
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: label.clone(),
            changes,
        })?;
        self.feedback.push(FeedbackLevel::Info, label);
        Ok(converted_count)
    }

    /// Convert selected active-layer Lines and Polygons into individual `Point` entities at each
    /// vertex (deleting source polylines) as ONE `EditChangeSet`.
    pub fn edit_convert_selected_to_points(&mut self) -> Result<usize, AppError> {
        let targets = self.collect_active_layer_entities_for_tool(
            "Convert To Points",
            &[EditEntityKind::Polyline],
        )?;
        self.edit_convert_entities_to_points(&targets)
    }

    fn edit_convert_entities_to_points(
        &mut self,
        targets: &[(EditEntityKind, u64)],
    ) -> Result<usize, AppError> {
        let (active_id, _active_name) = self.active_layer_name_owned()?;
        let (mut next_pt_idx, mut captured_polylines) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            let mut pls = Vec::new();
            for &(kind, eid) in targets {
                if kind == EditEntityKind::Polyline {
                    if let Some((idx, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid) {
                        pls.push((idx, eid, snap));
                    }
                }
            }
            (raw.points.points.len(), pls)
        };

        if captured_polylines.is_empty() {
            self.status_message = "Convert To Points: no eligible elements converted.".to_string();
            return Ok(0);
        }

        // Delete polylines in descending index order so undo restores exact indices.
        captured_polylines.sort_by_key(|a| std::cmp::Reverse(a.0));

        let mut changes = Vec::new();
        let mut created_points = 0usize;

        for (index, entity_id, snap) in &captured_polylines {
            changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: *entity_id,
                index: *index,
                before: Some(snap.clone()),
                after: None,
            });
        }

        for (_, _, snap) in captured_polylines {
            let EntitySnapshot::Polyline {
                polyline, style, ..
            } = snap
            else {
                continue;
            };
            let color = style.and_then(|s| s.color);
            for position in polyline.vertices {
                let new_id = self.allocate_id_on_active_layer(&active_id)?;
                changes.push(EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: new_id,
                    index: next_pt_idx,
                    before: None,
                    after: Some(EntitySnapshot::Point {
                        position,
                        layer: polyline.layer.clone(),
                        color,
                        marker: None,
                        metadata: None,
                    }),
                });
                next_pt_idx += 1;
                created_points += 1;
            }
        }

        if changes.is_empty() {
            self.status_message = "Convert To Points: no eligible elements converted.".to_string();
            return Ok(0);
        }

        let label = format!("Convert To Points ({created_points} point(s))");
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: label.clone(),
            changes,
        })?;
        self.feedback.push(FeedbackLevel::Info, label);
        Ok(created_points)
    }

    pub(crate) fn allocate_id_on_active_layer(&mut self, active_id: &str) -> Result<u64, AppError> {
        let raw = self
            .boundaries
            .iter_mut()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_mut())
            .ok_or_else(|| AppError::LayerNotFound(active_id.to_string()))?;
        Ok(allocate_next_entity_id(raw))
    }
}

/// Compute signed rotation angle (degrees, right-hand rule around `axis_p1 -> axis_p2`)
/// from the selected elements' centroid (or fallback perpendicular vector) to `target_pt`.
fn compute_axis_angle_from_snapshots(
    axis_p1: Vec3,
    axis_p2: Vec3,
    snaps: &[EntitySnapshot],
    target_pt: Vec3,
) -> Option<f64> {
    let frame = LocalFrame::new(axis_p1);
    let axis_vec = frame.to_local(axis_p2);
    let axis_len = axis_vec.length();
    if !axis_len.is_finite() || axis_len <= 1e-12 {
        return None;
    }
    let axis = Vec3::new(
        axis_vec.x / axis_len,
        axis_vec.y / axis_len,
        axis_vec.z / axis_len,
    );

    let project_perp = |v: Vec3| -> Vec3 {
        let proj = v.dot(axis);
        Vec3::new(
            v.x - axis.x * proj,
            v.y - axis.y * proj,
            v.z - axis.z * proj,
        )
    };

    let t_perp = project_perp(frame.to_local(target_pt));
    let t_len = t_perp.length();
    if !t_len.is_finite() || t_len <= 1e-12 {
        return None;
    }
    let t_hat = Vec3::new(t_perp.x / t_len, t_perp.y / t_len, t_perp.z / t_len);

    // Use centroid of selected elements as reference radial direction when it lies off-axis.
    let mut sum = Vec3::ZERO;
    let mut count = 0usize;
    for snap in snaps {
        match snap {
            EntitySnapshot::Point { position, .. } => {
                let loc = frame.to_local(*position);
                sum = Vec3::new(sum.x + loc.x, sum.y + loc.y, sum.z + loc.z);
                count += 1;
            }
            EntitySnapshot::Polyline { polyline, .. } => {
                for &v in &polyline.vertices {
                    let loc = frame.to_local(v);
                    sum = Vec3::new(sum.x + loc.x, sum.y + loc.y, sum.z + loc.z);
                    count += 1;
                }
            }
            EntitySnapshot::Text { annotation, .. } => {
                let loc = frame.to_local(annotation.position);
                sum = Vec3::new(sum.x + loc.x, sum.y + loc.y, sum.z + loc.z);
                count += 1;
            }
        }
    }
    let mut ref_perp = if count > 0 {
        let inv = 1.0 / (count as f64);
        project_perp(Vec3::new(sum.x * inv, sum.y * inv, sum.z * inv))
    } else {
        Vec3::ZERO
    };
    if ref_perp.length() <= 1e-9 {
        // Fallback perpendicular reference vector when selection centroid lies on the hinge line.
        let fallback = if axis.z.abs() < 0.9 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            Vec3::new(1.0, 0.0, 0.0)
        };
        ref_perp = project_perp(fallback);
    }
    let r_len = ref_perp.length();
    if r_len <= 1e-12 {
        return None;
    }
    let r_hat = Vec3::new(ref_perp.x / r_len, ref_perp.y / r_len, ref_perp.z / r_len);
    let sin_a = axis.dot(r_hat.cross(t_hat));
    let cos_a = r_hat.dot(t_hat);
    Some(sin_a.atan2(cos_a).to_degrees())
}
