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
    continue_polyline, drape_polyline, extend_polyline_to, linear_array, offset_polyline,
    project_to_rl, project_to_surface, rotate_xy_point, rotate_xy_points, scale_point,
    scale_points, subdivide_polyline, translate_point, translate_points, ConnectEndpoints,
    LocalFrame, OffsetOptions, OffsetSide, Polyline3D, PolylineEnd, SubdivideMode, Vec3,
    DEFAULT_MITER_LIMIT,
};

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
    #[default]
    AngleInput,
    TwoPickAngle,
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
    /// E4 Drape & Project › To Surface: selected reference surface ID.
    pub surface_target_id: Option<String>,
    /// E4 Project › To RL: constant target elevation RL (m).
    pub project_rl: f64,
    /// E5 Offset: horizontal offset distance `d` (m, `>= 0.0`).
    pub offset_distance: f64,
    /// E5 Offset: offset side (`Left` / `Right` / `Outward` / `Inward`).
    pub offset_side: OffsetSide,
    /// E5 Offset: vertical elevation shift `Δz` (m, negative allowed).
    pub offset_delta_z: f64,
    /// E5 Copy › Parallel: horizontal offset distance `d` (m, `>= 0.0`).
    pub parallel_distance: f64,
    /// E5 Copy › Parallel: offset side (`Left` / `Right` / `Outward` / `Inward`).
    pub parallel_side: OffsetSide,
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
            rotate_mode: RotateInputMode::AngleInput,
            rotate_angle_deg: 90.0,
            scale_xy: 1.0,
            scale_z: 1.0,
            continue_closed_new: false,
            continue_string_id: String::new(),
            connect_mode: ConnectInputMode::AutoNearest,
            subdivide_mode: SubdivideInputMode::MaxLength,
            subdivide_max_length: 10.0,
            subdivide_segments: 2,
            drape_insert_edge_intersections: true,
            surface_target_id: None,
            project_rl: 0.0,
            offset_distance: 5.0,
            offset_side: OffsetSide::Left,
            offset_delta_z: 0.0,
            parallel_distance: 5.0,
            parallel_side: OffsetSide::Left,
        }
    }
}

/// Uniform interactive phase for E3 edit tools (§4 of `docs/specs/edit-elements.md`).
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
    /// Optional target open polyline `entity_id` for `Continue` (`None` = create new string/point).
    pub continue_target_polyline_id: Option<u64>,
    /// Chosen endpoint of `continue_target_polyline_id` (determined on first pick).
    pub continue_end: Option<PolylineEnd>,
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
        EditTool::CopyDuplicate => "Copy Duplicate",
        EditTool::CopyCircular => "Copy Circular",
        EditTool::CopyParallel => "Copy Parallel",
        EditTool::Rotate => "Rotate",
        EditTool::Scale => "Scale",
        EditTool::Continue => "Continue",
        EditTool::Connect => "Connect",
        EditTool::BreakAtPoint => "Break At Point",
        EditTool::BreakBetweenPoints => "Break Between Points",
        EditTool::Subdivide => "Subdivide",
        EditTool::Extend => "Extend",
        EditTool::Drape => "Drape",
        EditTool::ProjectToRl => "Project To RL",
        EditTool::ProjectToSurface => "Project To Surface",
        EditTool::Offset => "Offset",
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
        self.edit.tool_workflow.reset();
        self.edit.active_tool = tool;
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
            return self.advance_edit_tool_from_selection();
        }
        if self.edit.tool_workflow.phase == EditToolPhase::PickPoints {
            match self.edit.active_tool {
                EditTool::Continue => {
                    let _ = self.edit_tool_finish_continue()?;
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
                EditTool::ProjectToRl => {
                    let rl = self.edit.tool_params.project_rl;
                    let _ = self.edit_project_to_rl_selected(rl)?;
                    self.finish_edit_tool_after_commit();
                }
                EditTool::Drape => {
                    if let Some(surface_id) = self.edit.tool_params.surface_target_id.clone() {
                        let insert_edges = self.edit.tool_params.drape_insert_edge_intersections;
                        let _ = self.edit_drape_selected(&surface_id, insert_edges)?;
                        self.finish_edit_tool_after_commit();
                    }
                }
                EditTool::ProjectToSurface => {
                    if let Some(surface_id) = self.edit.tool_params.surface_target_id.clone() {
                        let _ = self.edit_project_to_surface_selected(&surface_id)?;
                        self.finish_edit_tool_after_commit();
                    }
                }
                EditTool::Offset => {
                    let d = self.edit.tool_params.offset_distance;
                    let side = self.edit.tool_params.offset_side;
                    let dz = self.edit.tool_params.offset_delta_z;
                    let _ = self.edit_offset_selected(d, side, dz)?;
                    self.finish_edit_tool_after_commit();
                }
                EditTool::CopyParallel => {
                    let d = self.edit.tool_params.parallel_distance;
                    let side = self.edit.tool_params.parallel_side;
                    let _ = self.edit_copy_parallel_selected(d, side)?;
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
            EditTool::Move
            | EditTool::CopyDuplicate
            | EditTool::CopyCircular
            | EditTool::Rotate
            | EditTool::Scale => {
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
                        EditTool::CopyDuplicate => format!(
                            "Copy Duplicate ({} selected): Pick base point (1/2) or enter ΔE/ΔN/ΔZ & Count and click Apply.",
                            targets.len()
                        ),
                        EditTool::CopyCircular => format!(
                            "Copy Circular ({} selected): Pick rotation center point.",
                            targets.len()
                        ),
                        EditTool::Rotate => match self.edit.tool_params.rotate_mode {
                            RotateInputMode::AngleInput => format!(
                                "Rotate ({} selected): Pick base point to rotate by {:.2}°.",
                                targets.len(),
                                self.edit.tool_params.rotate_angle_deg
                            ),
                            RotateInputMode::TwoPickAngle => format!(
                                "Rotate ({} selected): Pick base point (1/3).",
                                targets.len()
                            ),
                        },
                        EditTool::Scale => format!(
                            "Scale ({} selected): Pick base point to scale (XY={:.3}, Z={:.3}).",
                            targets.len(),
                            self.edit.tool_params.scale_xy,
                            self.edit.tool_params.scale_z
                        ),
                        _ => String::new(),
                    };
                    self.push_edit_tool_prompt(prompt);
                }
            }
            EditTool::Continue => {
                let open_ids = self.collect_active_layer_open_polylines(name)?;
                self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                self.edit.tool_workflow.picked_points.clear();
                self.edit.tool_workflow.continue_end = None;
                if let Some(&first_id) = open_ids.first() {
                    self.edit.tool_workflow.continue_target_polyline_id = Some(first_id);
                    self.push_edit_tool_prompt(format!(
                        "Continue (string #{first_id}): Pick new vertices from nearest end, Enter to finish, Esc to cancel."
                    ));
                } else {
                    self.edit.tool_workflow.continue_target_polyline_id = None;
                    self.push_edit_tool_prompt(
                        "Continue (Create New): Pick 1 point for Point or 2+ points for String in active layer, Enter to finish, Esc to cancel.",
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
            EditTool::BreakAtPoint
            | EditTool::BreakBetweenPoints
            | EditTool::Subdivide
            | EditTool::Offset
            | EditTool::CopyParallel => {
                let polylines =
                    self.collect_active_layer_entities_for_tool(name, &[EditEntityKind::Polyline])?;
                if polylines.is_empty() {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(format!(
                        "{name}: Select string(s) in active layer, then press Enter (Esc to cancel)."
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
                            "Subdivide ({} string(s)): Set max length L or segments N and click Apply (or press Enter).",
                            polylines.len()
                        ),
                        EditTool::Offset => format!(
                            "Offset ({} string(s)): Set distance d, side, and Δz, then click Apply (or press Enter).",
                            polylines.len()
                        ),
                        EditTool::CopyParallel => format!(
                            "Copy Parallel ({} string(s)): Set distance d and side (Δz = 0.0 m), then click Apply (or press Enter).",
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
            EditTool::Drape | EditTool::ProjectToSurface | EditTool::ProjectToRl => {
                let targets = self.collect_active_layer_entities_for_tool(
                    name,
                    &[EditEntityKind::Point, EditEntityKind::Polyline],
                )?;
                if targets.is_empty() {
                    self.edit.tool_workflow.phase = EditToolPhase::SelectElements;
                    self.push_edit_tool_prompt(format!(
                        "{name}: Select string(s) or point(s) in active layer, then press Enter (Esc to cancel)."
                    ));
                } else {
                    self.edit.tool_workflow.phase = EditToolPhase::PickPoints;
                    self.edit.tool_workflow.picked_points.clear();
                    self.edit.tool_workflow.pending_cold_surface_confirm = None;
                    if matches!(tool, EditTool::Drape | EditTool::ProjectToSurface) {
                        // Default reference surface to first non-Cold visible surface if unset/stale.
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
                        EditTool::Drape => format!(
                            "Drape ({} element(s)): Choose reference surface and click Apply.",
                            targets.len()
                        ),
                        EditTool::ProjectToSurface => format!(
                            "Project To Surface ({} element(s)): Choose reference surface and click Apply.",
                            targets.len()
                        ),
                        EditTool::ProjectToRl => format!(
                            "Project To RL ({} element(s)): Enter target RL (m) and click Apply (or press Enter).",
                            targets.len()
                        ),
                        _ => String::new(),
                    };
                    self.push_edit_tool_prompt(prompt);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn finish_edit_tool_after_commit(&mut self) {
        self.edit.active_tool = EditTool::None;
        self.edit.tool_workflow.reset();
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
        self.edit_tool_handle_picked_point(picked.position)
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
            EditTool::CopyDuplicate => {
                if self.edit.tool_workflow.picked_points.is_empty() {
                    self.edit.tool_workflow.picked_points.push(point);
                    self.push_edit_tool_prompt(format!(
                        "Copy Duplicate (count={}): Pick destination point (2/2) (Esc: cancel).",
                        self.edit.tool_params.copy_count
                    ));
                    Ok(false)
                } else {
                    let from = self.edit.tool_workflow.picked_points[0];
                    let delta = LocalFrame::new(from).to_local(point);
                    self.edit.tool_params.copy_delta = [delta.x, delta.y, delta.z];
                    let count = self.edit.tool_params.copy_count.max(1);
                    let _ = self.edit_copy_duplicate_selected(delta, count)?;
                    self.finish_edit_tool_after_commit();
                    Ok(true)
                }
            }
            EditTool::CopyCircular => {
                let count = self.edit.tool_params.circular_count;
                let total_angle = self.edit.tool_params.circular_total_angle_deg;
                let rotate_elems = self.edit.tool_params.circular_rotate_elements;
                let _ =
                    self.edit_copy_circular_selected(point, count, total_angle, rotate_elems)?;
                self.finish_edit_tool_after_commit();
                Ok(true)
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
                        self.push_edit_tool_prompt("Rotate: Pick reference direction point (2/3).");
                        Ok(false)
                    } else if picked_len == 1 {
                        self.edit.tool_workflow.picked_points.push(point);
                        self.push_edit_tool_prompt("Rotate: Pick target direction point (3/3).");
                        Ok(false)
                    } else {
                        let base = self.edit.tool_workflow.picked_points[0];
                        let ref_pt = self.edit.tool_workflow.picked_points[1];
                        let frame = LocalFrame::new(base);
                        let r = frame.to_local(ref_pt);
                        let t = frame.to_local(point);
                        if r.x * r.x + r.y * r.y <= 1e-24 || t.x * t.x + t.y * t.y <= 1e-24 {
                            return Err(AppError::InvalidParameter(
                                "Reference and target points must not coincide with base point in XY."
                                    .to_string(),
                            ));
                        }
                        let angle_deg = (t.y.atan2(t.x) - r.y.atan2(r.x)).to_degrees();
                        self.edit.tool_params.rotate_angle_deg = angle_deg;
                        let _ = self.edit_rotate_selected(base, angle_deg)?;
                        self.finish_edit_tool_after_commit();
                        Ok(true)
                    }
                }
            },
            EditTool::Scale => {
                let sxy = self.edit.tool_params.scale_xy;
                let sz = self.edit.tool_params.scale_z;
                let _ = self.edit_scale_selected(point, sxy, sz)?;
                self.finish_edit_tool_after_commit();
                Ok(true)
            }
            EditTool::Continue => {
                if self.edit.tool_workflow.picked_points.is_empty() {
                    if let Some(target_id) = self.edit.tool_workflow.continue_target_polyline_id {
                        let active_id = self.edit.active_layer_id.clone().ok_or_else(|| {
                            AppError::InvalidParameter("No active edit session.".to_string())
                        })?;
                        let chosen_end = self
                            .boundaries
                            .iter()
                            .find(|b| b.id == active_id)
                            .and_then(|b| b.raw_data.as_ref())
                            .and_then(|raw| {
                                EntitySnapshot::capture_from_raw(
                                    raw,
                                    EditEntityKind::Polyline,
                                    target_id,
                                )
                            })
                            .and_then(|(_, snap)| match snap {
                                EntitySnapshot::Polyline { polyline, .. } => {
                                    Some(nearest_polyline_end(&polyline.vertices, point))
                                }
                                _ => None,
                            });
                        self.edit.tool_workflow.continue_end = chosen_end;
                    }
                }
                self.edit.tool_workflow.picked_points.push(point);
                let n = self.edit.tool_workflow.picked_points.len();
                self.push_edit_tool_prompt(format!(
                    "Continue: {n} point(s) queued. Pick next point, Backspace to undo, Enter to finish, Esc to cancel."
                ));
                Ok(false)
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

    /// Pop the last queued point during `Continue` (`Backspace`).
    pub fn edit_tool_pop_draft_point(&mut self) {
        if self.edit.active_tool == EditTool::Continue
            && self.edit.tool_workflow.picked_points.pop().is_some()
        {
            if self.edit.tool_workflow.picked_points.is_empty() {
                self.edit.tool_workflow.continue_end = None;
            }
            let n = self.edit.tool_workflow.picked_points.len();
            self.status_message = format!("Continue: {n} point(s) remaining.");
        }
    }

    /// Finish the interactive `Continue` tool, committing all queued vertices as ONE `EditChangeSet`.
    pub fn edit_tool_finish_continue(&mut self) -> Result<Option<u64>, AppError> {
        if self.edit.active_tool != EditTool::Continue {
            return Ok(None);
        }
        let points = self.edit.tool_workflow.picked_points.clone();
        if points.is_empty() {
            self.push_edit_tool_prompt("Continue: Pick at least 1 point before finishing.");
            return Ok(None);
        }
        let target_id = self.edit.tool_workflow.continue_target_polyline_id;
        let end = self.edit.tool_workflow.continue_end;
        let closed = self.edit.tool_params.continue_closed_new;
        let sid_trimmed = self.edit.tool_params.continue_string_id.trim();
        let string_id = if sid_trimmed.is_empty() {
            None
        } else {
            Some(sid_trimmed.to_string())
        };
        let entity_id = self.edit_continue_or_create(target_id, end, &points, closed, string_id)?;
        self.finish_edit_tool_after_commit();
        Ok(Some(entity_id))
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
                EntitySnapshot::Text { annotation } => {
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
        if !step.is_finite() {
            return Err(AppError::InvalidParameter(
                "Copy Duplicate step must be finite.".to_string(),
            ));
        }
        if count == 0 {
            return Err(AppError::InvalidParameter(
                "Copy Duplicate count must be >= 1.".to_string(),
            ));
        }
        let (active_id, active_name) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Copy Duplicate",
            &[
                EditEntityKind::Point,
                EditEntityKind::Polyline,
                EditEntityKind::Text,
            ],
        )?;
        if targets.is_empty() {
            return Ok(Vec::new());
        }

        // Capture source snapshots first (read-only), then allocate new IDs on raw_data.
        let (captured, mut next_pt_idx, mut next_pl_idx, mut next_tx_idx) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut snaps = Vec::with_capacity(targets.len());
            for (kind, eid) in targets {
                if let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid) {
                    snaps.push((kind, snap));
                }
            }
            (
                snaps,
                raw.points.points.len(),
                raw.strings.polylines.len(),
                raw.texts.len(),
            )
        };

        let mut changes = Vec::with_capacity(captured.len() * count);
        let mut created_ids = Vec::with_capacity(captured.len() * count);

        for (kind, snap) in captured {
            match snap {
                EntitySnapshot::Point {
                    position, color, ..
                } => {
                    let copies = linear_array(&[position], step, count)?;
                    for copy in copies {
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
                            }),
                        });
                        next_pt_idx += 1;
                    }
                }
                EntitySnapshot::Polyline { polyline, style } => {
                    let copies = linear_array(&polyline.vertices, step, count)?;
                    for copy_verts in copies {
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
                            }),
                        });
                        next_pl_idx += 1;
                    }
                }
                EntitySnapshot::Text { annotation } => {
                    let copies = linear_array(&[annotation.position], step, count)?;
                    for copy in copies {
                        let new_id = self.allocate_id_on_active_layer(&active_id)?;
                        created_ids.push(new_id);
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
            label: format!("Copy Duplicate ({created_count} element(s))"),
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
        let targets = self.collect_active_layer_entities_for_tool(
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
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut snaps = Vec::with_capacity(targets.len());
            for (kind, eid) in targets {
                if let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid) {
                    snaps.push((kind, snap));
                }
            }
            (
                snaps,
                raw.points.points.len(),
                raw.strings.polylines.len(),
                raw.texts.len(),
            )
        };

        let step_deg = circular_step_deg(count, total_angle_deg);
        let mut changes = Vec::with_capacity(captured.len() * (count - 1));
        let mut created_ids = Vec::with_capacity(captured.len() * (count - 1));

        for (kind, snap) in captured {
            match snap {
                EntitySnapshot::Point {
                    position, color, ..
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
                            }),
                        });
                        next_pt_idx += 1;
                    }
                }
                EntitySnapshot::Polyline { polyline, style } => {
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
                            }),
                        });
                        next_pl_idx += 1;
                    }
                }
                EntitySnapshot::Text { annotation } => {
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
                EntitySnapshot::Text { annotation } => {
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
                EntitySnapshot::Text { annotation } => {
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
        let mut pending_inserts: Vec<(Polyline3D, Option<havex_io::CadEntityStyle>)> = Vec::new();
        let mut affected = 0usize;

        for (entity_id, index, before) in captured {
            let EntitySnapshot::Polyline {
                ref polyline,
                ref style,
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
                    pending_inserts.push((new_poly, style.clone()));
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
        for (offset, (new_poly, style)) in pending_inserts.into_iter().enumerate() {
            let new_id = self.allocate_id_on_active_layer(&active_id)?;
            insert_changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: new_id,
                index: base_pl_idx + offset,
                before: None,
                after: Some(EntitySnapshot::Polyline {
                    polyline: new_poly,
                    style,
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

    /// Project › To RL: set all Z coordinates of selected active-layer polylines and points
    /// to a constant `rl` (`f64`). Texts are ignored with `WARN`. Commits ONE `EditChangeSet`.
    pub fn edit_project_to_rl_selected(&mut self, rl: f64) -> Result<usize, AppError> {
        if !rl.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Project To RL target elevation must be finite, got {rl}."
            )));
        }
        let (active_id, _) = self.active_layer_name_owned()?;
        let targets = self.collect_active_layer_entities_for_tool(
            "Project To RL",
            &[EditEntityKind::Point, EditEntityKind::Polyline],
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
                    let projected = project_to_rl(&[*position], rl)?;
                    if let Some(&p) = projected.first() {
                        *position = p;
                    }
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    polyline.vertices = project_to_rl(&polyline.vertices, rl)?;
                }
                EntitySnapshot::Text { .. } => continue,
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
            label: format!("Project {count} element(s) to RL {rl:.3} m"),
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
        self.run_edit_surface_op(
            surface_id,
            EditSurfaceOpKind::Drape {
                insert_edge_intersections,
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
        self.run_edit_surface_op(
            surface_id,
            EditSurfaceOpKind::ProjectToSurface,
            confirm_cold_hydrate,
        )
    }

    fn run_edit_surface_op(
        &mut self,
        surface_id: &str,
        op: EditSurfaceOpKind,
        confirm_cold_hydrate: bool,
    ) -> Result<EditSurfaceDispatch, AppError> {
        let op_name = match op {
            EditSurfaceOpKind::Drape { .. } => "Drape",
            EditSurfaceOpKind::ProjectToSurface => "Project To Surface",
        };
        let (active_id, _) = self.active_layer_name_owned()?;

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

        let targets = self.collect_active_layer_entities_for_tool(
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
                let raw = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == active_id)
                    .and_then(|b| b.raw_data.as_ref())
                    .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
                let mut list = Vec::with_capacity(targets.len());
                for (kind, entity_id) in targets {
                    let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
                    else {
                        continue;
                    };
                    match snap {
                        EntitySnapshot::Point { position, .. } => {
                            list.push(EditSurfaceEntityInput::Point {
                                entity_id,
                                position,
                            });
                        }
                        EntitySnapshot::Polyline { polyline, .. } => {
                            list.push(EditSurfaceEntityInput::Polyline {
                                entity_id,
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
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or(AppError::LayerNotFound(active_id))?;

        let mut changes = Vec::with_capacity(targets.len());
        let mut outside_vertex_count = 0usize;
        let mut inserted_vertex_count = 0usize;

        for (kind, entity_id) in targets {
            let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
            else {
                continue;
            };
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Point { position, .. } => {
                    let res = project_to_surface(&[*position], &tin, &bvh)?;
                    outside_vertex_count += res.outside_vertex_count;
                    if let Some(&p) = res.vertices.first() {
                        *position = p;
                    }
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    let res = match op {
                        EditSurfaceOpKind::Drape {
                            insert_edge_intersections,
                        } => drape_polyline(
                            &polyline.vertices,
                            polyline.closed,
                            &tin,
                            &bvh,
                            insert_edge_intersections,
                        )?,
                        EditSurfaceOpKind::ProjectToSurface => {
                            project_to_surface(&polyline.vertices, &tin, &bvh)?
                        }
                    };
                    outside_vertex_count += res.outside_vertex_count;
                    inserted_vertex_count += res.inserted_vertex_count;
                    polyline.vertices = res.vertices;
                }
                EntitySnapshot::Text { .. } => continue,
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
        let op_name = match op {
            EditSurfaceOpKind::Drape { .. } => "Drape",
            EditSurfaceOpKind::ProjectToSurface => "Project To Surface",
        };
        if self.edit.active_layer_id.as_deref() != Some(layer_id.as_str()) {
            let msg = format!(
                "{op_name}: background result discarded because active edit session changed."
            );
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            return;
        }
        let Some(raw) = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .and_then(|b| b.raw_data.as_ref())
        else {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!("{op_name}: target layer '{layer_id}' is no longer loaded."),
            );
            return;
        };

        let mut changes = Vec::with_capacity(outputs.len());
        for out in outputs {
            match out {
                EditSurfaceEntityOutput::Point {
                    entity_id,
                    position,
                } => {
                    if let Some((index, before)) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, entity_id)
                    {
                        let mut after = before.clone();
                        if let EntitySnapshot::Point {
                            position: ref mut p,
                            ..
                        } = after
                        {
                            *p = position;
                        }
                        changes.push(EntityChange {
                            kind: EditEntityKind::Point,
                            entity_id,
                            index,
                            before: Some(before),
                            after: Some(after),
                        });
                    }
                }
                EditSurfaceEntityOutput::Polyline {
                    entity_id,
                    vertices,
                } => {
                    if let Some((index, before)) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
                    {
                        let mut after = before.clone();
                        if let EntitySnapshot::Polyline {
                            polyline: ref mut pl,
                            ..
                        } = after
                        {
                            pl.vertices = vertices;
                        }
                        changes.push(EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id,
                            index,
                            before: Some(before),
                            after: Some(after),
                        });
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

    /// Offset selected active-layer polylines (open or closed) horizontally by `distance` (m)
    /// toward `side` and vertically by `delta_z` (m).
    ///
    /// Creates new polyline entities in the active edit layer (preserving originals, `closed`,
    /// `string_id`, and `polyline_style`) and commits all created entities in ONE `EditChangeSet`.
    pub fn edit_offset_selected(
        &mut self,
        distance: f64,
        side: OffsetSide,
        delta_z: f64,
    ) -> Result<usize, AppError> {
        self.edit_offset_selected_inner("Offset", distance, side, delta_z)
    }

    /// Copy › Parallel: create parallel copies of selected active-layer polylines at horizontal
    /// offset `distance` (m) toward `side` with `Δz = 0.0` fixed.
    ///
    /// Creates new polyline entities in the active edit layer and commits all created entities
    /// in ONE `EditChangeSet`.
    pub fn edit_copy_parallel_selected(
        &mut self,
        distance: f64,
        side: OffsetSide,
    ) -> Result<usize, AppError> {
        self.edit_offset_selected_inner("Copy Parallel", distance, side, 0.0)
    }

    fn edit_offset_selected_inner(
        &mut self,
        tool_name: &str,
        distance: f64,
        side: OffsetSide,
        delta_z: f64,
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
            self.collect_active_layer_entities_for_tool(tool_name, &[EditEntityKind::Polyline])?;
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
                if let Some((_, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    items.push((eid, snap));
                }
            }
            (items, raw.strings.polylines.len())
        };

        let options = OffsetOptions {
            distance,
            side,
            delta_z,
            miter_limit: DEFAULT_MITER_LIMIT,
        };

        let mut changes = Vec::with_capacity(captured.len());
        let mut last_err: Option<String> = None;

        for (src_id, snap) in captured {
            let EntitySnapshot::Polyline { polyline, style } = snap else {
                continue;
            };
            match offset_polyline(&polyline.vertices, polyline.closed, options) {
                Ok(new_vertices) => {
                    let new_id = self.allocate_id_on_active_layer(&active_id)?;
                    let new_poly = Polyline3D {
                        vertices: new_vertices,
                        closed: polyline.closed,
                        layer: active_name.clone(),
                        string_id: polyline.string_id.clone(),
                    };
                    changes.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id: new_id,
                        index: next_pl_idx,
                        before: None,
                        after: Some(EntitySnapshot::Polyline {
                            polyline: new_poly,
                            style,
                        }),
                    });
                    next_pl_idx += 1;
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

    fn allocate_id_on_active_layer(&mut self, active_id: &str) -> Result<u64, AppError> {
        let raw = self
            .boundaries
            .iter_mut()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_mut())
            .ok_or_else(|| AppError::LayerNotFound(active_id.to_string()))?;
        Ok(allocate_next_entity_id(raw))
    }
}
