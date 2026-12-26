//! Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`) and Ribbon `Edit › Points`
//! Slice P2–P4 workflows (`Move`, `Move All`, `Insert`, `Insert All`, `Edit Z`,
//! `Update Select Vertices`, `Delete`, `Delete Range`, `Delete By Number`, `Reverse`,
//! `Reorder`, and `Filter`).
//!
//! All spatial calculations remain `f64` and delegate geometric operations to
//! `havex_geom::edit_points`. Every committed action produces exactly one [`EditChangeSet`]
//! scoped strictly to the active Hot `.hvxgrp` edit layer (`DEC-020`).

use std::collections::BTreeMap;

use havex_geom::{
    delete_polyline_vertices, filter_polyline_vertices, find_coincident_segments,
    find_coincident_vertices, identify_filtered_vertex_indices, insert_vertex_in_segment,
    intersect_ray_plane_z0, min_vertices_for_polyline, move_polyline_vertex, reorder_polyline,
    resolve_constrained_point, resolve_vertex_path_indices, reverse_polyline,
    update_polyline_vertices_delta_z, DraftingConstraints, EditZMode, GeomError, Vec3,
    VertexFilterMethod,
};

use super::analyse::SnapQueryMode;
use super::edit::{EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot};
use super::edit_session::{project_world_to_screen, EditTool};
use super::{AppError, AppState, FeedbackLevel, InteractionMode};

/// Default coincidence tolerance (meters) for `Move All` and `Insert All` (§5).
pub const DEFAULT_COINCIDENCE_TOLERANCE_M: f64 = 1e-4;

/// Default vertex filter tolerance (meters) for `Points › Filter` (§5).
pub const DEFAULT_FILTER_TOLERANCE_M: f64 = 0.1;

const POINTS_VERTEX_PICK_RADIUS_PX: f64 = 12.0;
const POINTS_SEGMENT_PICK_RADIUS_PX: f64 = 12.0;

/// Which Global Drafting Constraint field is currently being edited in the viewport HUD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftingConstraintField {
    /// `Ctrl+D` — horizontal 2D distance (meters) from the reference point.
    Distance2D,
    /// `Ctrl+A` — horizontal Grid Azimuth (degrees, `0° = North/+Y`, `90° = East/+X`, CW).
    AzimuthDeg,
    /// `Ctrl+F` — fixed world elevation `Z` (RL in meters).
    ElevationZ,
}

impl DraftingConstraintField {
    #[inline]
    pub fn label(self) -> &'static str {
        match self {
            Self::Distance2D => "Lock Distance 2D (m)",
            Self::AzimuthDeg => "Lock Grid Azimuth (°)",
            Self::ElevationZ => "Lock Elevation Z (m)",
        }
    }
}

/// Interactive state for Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`).
#[derive(Debug, Clone, Default)]
pub struct DraftingConstraintsState {
    pub constraints: DraftingConstraints,
    /// Inline HUD input currently open for numeric entry.
    pub active_input: Option<DraftingConstraintField>,
    /// Editable numeric text buffer for `active_input`.
    pub input_buffer: String,
    /// Requests one-shot keyboard focus on the HUD input widget.
    pub request_focus: bool,
    /// Validation error shown next to the HUD input when parsing fails.
    pub input_error: Option<String>,
}

impl DraftingConstraintsState {
    /// Returns `true` if at least one drafting constraint is currently locked.
    #[inline]
    pub fn is_any_locked(&self) -> bool {
        self.constraints.lock_distance_2d.is_some()
            || self.constraints.lock_azimuth_deg.is_some()
            || self.constraints.lock_z.is_some()
    }

    /// Returns `true` if the specified constraint field is currently locked.
    #[inline]
    pub fn is_field_locked(&self, field: DraftingConstraintField) -> bool {
        match field {
            DraftingConstraintField::Distance2D => self.constraints.lock_distance_2d.is_some(),
            DraftingConstraintField::AzimuthDeg => self.constraints.lock_azimuth_deg.is_some(),
            DraftingConstraintField::ElevationZ => self.constraints.lock_z.is_some(),
        }
    }

    /// Clear all active locks and close any inline HUD input.
    pub fn reset(&mut self) {
        self.constraints = DraftingConstraints::default();
        self.active_input = None;
        self.input_buffer.clear();
        self.request_focus = false;
        self.input_error = None;
    }

    /// Release a single lock field.
    pub fn clear_field(&mut self, field: DraftingConstraintField) {
        match field {
            DraftingConstraintField::Distance2D => self.constraints.lock_distance_2d = None,
            DraftingConstraintField::AzimuthDeg => self.constraints.lock_azimuth_deg = None,
            DraftingConstraintField::ElevationZ => self.constraints.lock_z = None,
        }
        if self.active_input == Some(field) {
            self.active_input = None;
            self.input_buffer.clear();
            self.request_focus = false;
            self.input_error = None;
        }
    }

    /// Toggle a constraint shortcut (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`):
    /// - If the field is already locked or its input is already open, release the lock and close input.
    /// - Otherwise open the HUD input prefilled with `default_value`.
    pub fn toggle_or_open(&mut self, field: DraftingConstraintField, default_value: f64) {
        if self.active_input == Some(field) || self.is_field_locked(field) {
            self.clear_field(field);
            return;
        }
        let formatted = match field {
            DraftingConstraintField::Distance2D | DraftingConstraintField::ElevationZ => {
                format!("{default_value:.3}")
            }
            DraftingConstraintField::AzimuthDeg => format!("{default_value:.2}"),
        };
        self.active_input = Some(field);
        self.input_buffer = formatted;
        self.request_focus = true;
        self.input_error = None;
    }

    /// Parse `input_buffer` and lock the currently active constraint field.
    pub fn confirm_input(&mut self) -> Result<DraftingConstraintField, String> {
        let Some(field) = self.active_input else {
            return Err("No active constraint input.".to_string());
        };
        let value: f64 = self
            .input_buffer
            .trim()
            .parse()
            .map_err(|_| "Enter a valid finite number.".to_string())?;
        if !value.is_finite() {
            return Err("Constraint value must be finite.".to_string());
        }
        match field {
            DraftingConstraintField::Distance2D => {
                if value < 0.0 {
                    return Err("Distance must be >= 0.".to_string());
                }
                self.constraints.lock_distance_2d = Some(value);
            }
            DraftingConstraintField::AzimuthDeg => {
                self.constraints.lock_azimuth_deg = Some(value.rem_euclid(360.0));
            }
            DraftingConstraintField::ElevationZ => {
                self.constraints.lock_z = Some(value);
            }
        }
        self.active_input = None;
        self.input_buffer.clear();
        self.request_focus = false;
        self.input_error = None;
        Ok(field)
    }

    /// Cancel the open HUD input (`Esc`), releasing that field's lock if set.
    pub fn cancel_input(&mut self) -> bool {
        let Some(field) = self.active_input.take() else {
            return false;
        };
        self.clear_field(field);
        true
    }

    /// Format a compact HUD badge string for active constraints (e.g. `D: 15.000 m | Az: 45.00° | Z: 120.500 m`).
    pub fn hud_badge_text(&self) -> Option<String> {
        let mut parts = Vec::with_capacity(3);
        if let Some(d) = self.constraints.lock_distance_2d {
            parts.push(format!("D: {d:.3} m"));
        }
        if let Some(az) = self.constraints.lock_azimuth_deg {
            parts.push(format!("Az: {az:.2}°"));
        }
        if let Some(z) = self.constraints.lock_z {
            parts.push(format!("Z: {z:.3} m"));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" | "))
        }
    }
}

/// Target vertex or standalone Point captured by `Points › Move`, `Points › Move All`, or `Points › Edit Z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointsMoveTarget {
    pub entity_kind: EditEntityKind,
    pub entity_id: u64,
    pub vertex_index: usize,
    pub original_pos: Vec3,
}

/// Target segment captured by `Points › Insert` or `Points › Insert All`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointsInsertTarget {
    pub entity_id: u64,
    pub segment_index: usize,
}

/// Interactive Path Picking tracker (§3.4) for `Update Select Vertices` and `Delete Range`.
///
/// Tracks the cumulative signed step offset from `start_vertex` as the pointer moves around
/// the polyline so closed polygons naturally follow either the short arc or the long arc
/// without jumping to the opposite side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VertexPathPickerState {
    pub entity_id: u64,
    pub num_vertices: usize,
    pub closed: bool,
    pub start_vertex: usize,
    pub hover_vertex: usize,
    /// Locked end vertex once the user clicks the second time.
    pub end_vertex: Option<usize>,
    /// Traversal direction (`+1` forward, `-1` backward, `0` at start).
    pub direction: i8,
    /// Cumulative signed steps from `start_vertex` (modulo `num_vertices` on closed polygons).
    pub signed_steps: isize,
}

impl VertexPathPickerState {
    /// Start path picking at `start_vertex` on `entity_id`.
    pub fn new(entity_id: u64, num_vertices: usize, closed: bool, start_vertex: usize) -> Self {
        Self {
            entity_id,
            num_vertices,
            closed,
            start_vertex,
            hover_vertex: start_vertex,
            end_vertex: None,
            direction: 0,
            signed_steps: 0,
        }
    }

    /// Returns `true` once the user has clicked the End vertex to lock the range.
    #[inline]
    pub fn is_locked(&self) -> bool {
        self.end_vertex.is_some()
    }

    /// Current endpoint of the active path (`end_vertex` if locked, else `hover_vertex`).
    #[inline]
    pub fn active_end(&self) -> usize {
        self.end_vertex.unwrap_or(self.hover_vertex)
    }

    /// Update the live hover vertex while following the pointer around the element.
    ///
    /// Returns `true` if `hover_vertex` or traversal direction changed.
    pub fn update_hover_vertex(&mut self, new_vertex: usize) -> bool {
        if self.is_locked() || self.num_vertices == 0 || new_vertex >= self.num_vertices {
            return false;
        }
        if new_vertex == self.hover_vertex {
            return false;
        }

        if !self.closed {
            self.hover_vertex = new_vertex;
            self.signed_steps = new_vertex as isize - self.start_vertex as isize;
            self.direction = match self.signed_steps.cmp(&0) {
                std::cmp::Ordering::Greater => 1,
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
            };
            return true;
        }

        let n = self.num_vertices;
        let prev = self.hover_vertex;
        let fwd = (new_vertex + n - prev) % n;
        let bwd = (prev + n - new_vertex) % n;

        let delta: isize = if fwd < bwd || (fwd == bwd && self.direction >= 0) {
            fwd as isize
        } else {
            -(bwd as isize)
        };

        let n_isize = n as isize;
        let next_signed = (self.signed_steps + delta) % n_isize;

        self.hover_vertex = new_vertex;
        self.signed_steps = next_signed;
        self.direction = match next_signed.cmp(&0) {
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
        };
        true
    }

    /// Lock the End vertex and return the ordered inclusive vertex indices.
    ///
    /// Clicking `start_vertex` a second time selects `[start_vertex]` (single vertex).
    pub fn lock_end(&mut self, end_vertex: usize) -> Vec<usize> {
        if self.num_vertices == 0 || end_vertex >= self.num_vertices {
            return Vec::new();
        }
        if end_vertex == self.start_vertex {
            self.hover_vertex = end_vertex;
            self.signed_steps = 0;
            self.direction = 0;
            self.end_vertex = Some(end_vertex);
        } else {
            self.update_hover_vertex(end_vertex);
            self.end_vertex = Some(end_vertex);
        }
        self.resolved_indices()
    }

    /// Resolve the ordered inclusive list of vertex indices along the active path.
    pub fn resolved_indices(&self) -> Vec<usize> {
        resolve_vertex_path_indices(
            self.num_vertices,
            self.closed,
            self.start_vertex,
            self.active_end(),
            self.direction,
        )
    }
}

/// Interactive state for `Points › Reorder` (start vertex picked, awaiting adjacent next vertex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointsReorderState {
    pub entity_id: u64,
    pub num_vertices: usize,
    pub closed: bool,
    pub start_vertex: usize,
    /// Adjacent neighbor currently hovered for direction preview (`(start + 1) % n` or `(start + n - 1) % n`).
    pub preview_next_vertex: Option<usize>,
}

impl PointsReorderState {
    /// Returns the two adjacent neighbor vertex indices modulo `num_vertices`: `(forward, backward)`.
    #[inline]
    pub fn adjacent_neighbors(&self) -> (usize, usize) {
        let n = self.num_vertices;
        ((self.start_vertex + 1) % n, (self.start_vertex + n - 1) % n)
    }

    /// Returns `true` if `candidate` is adjacent to `start_vertex` modulo `num_vertices`.
    #[inline]
    pub fn is_adjacent(&self, candidate: usize) -> bool {
        let (fwd, bwd) = self.adjacent_neighbors();
        candidate == fwd || candidate == bwd
    }

    /// Preview of the new vertex index sequence when `preview_next_vertex` is set.
    pub fn preview_order(&self) -> Option<Vec<usize>> {
        let next = self.preview_next_vertex?;
        let n = self.num_vertices;
        let (fwd, bwd) = self.adjacent_neighbors();
        if next == fwd {
            Some((0..n).map(|k| (self.start_vertex + k) % n).collect())
        } else if next == bwd {
            Some(
                (0..n)
                    .map(|k| (self.start_vertex + n - (k % n)) % n)
                    .collect(),
            )
        } else {
            None
        }
    }
}

/// Live preview summary for `Points › Filter` (`Filter Vertices` window & red viewport markers).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PointsFilterPreview {
    /// Total vertices across all currently selected polylines in the active edit layer.
    pub total_vertices: usize,
    /// Total vertices that would be removed under the current `method` and `tolerance`.
    pub remove_count: usize,
    /// Per-entity vertex indices flagged for removal (used for red marker highlights in viewport).
    pub per_entity_indices: Vec<(u64, Vec<usize>)>,
    /// `true` if applying the current filter would violate the Minimum Vertex Guard on any element.
    pub would_violate_guard: bool,
    /// Optional warning (e.g. invalid tolerance, `FromLine` on closed polygon, or guard violation).
    pub warning: Option<String>,
}

/// Human-readable label for a [`VertexFilterMethod`] shown in the `Filter Vertices` dropdown.
pub fn vertex_filter_method_label(method: VertexFilterMethod) -> &'static str {
    match method {
        VertexFilterMethod::Slope3D => "3D Slope",
        VertexFilterMethod::Horizontal2D => "2D Horizontal",
        VertexFilterMethod::FromSegment => "From Segment",
        VertexFilterMethod::FromLine => "From Line",
        VertexFilterMethod::DeltaX => "X",
        VertexFilterMethod::DeltaY => "Y",
        VertexFilterMethod::DeltaZ => "Z",
    }
}

/// Transient workflow state for Ribbon `Edit › Points` tools (Slice P2–P4).
#[derive(Debug, Clone)]
pub struct PointsToolState {
    /// Coincidence tolerance in meters for `Move All` and `Insert All` (default `1e-4 m`).
    pub coincidence_tolerance: f64,
    /// Captured vertices for `PointsMove` (1) or `PointsMoveAll` (1+ coincident).
    pub move_targets: Vec<PointsMoveTarget>,
    /// Captured segments for `PointsInsert` (1) or `PointsInsertAll` (1+ coincident).
    pub insert_targets: Vec<PointsInsertTarget>,
    /// Reference point for drafting constraints & projection guides.
    pub reference_point: Option<Vec3>,
    /// Live constrained preview target point in world `f64` coordinates.
    pub preview_point: Option<Vec3>,
    /// Active Interactive Path Picking state (`Update Select Vertices` & `Delete Range`).
    pub path_picker: Option<VertexPathPickerState>,
    /// Target vertex or standalone Point captured by `Points › Edit Z`.
    pub edit_z_target: Option<PointsMoveTarget>,
    /// Mode for `Points › Edit Z` (`Absolute` or `Relative`).
    pub edit_z_mode: EditZMode,
    /// Elevation / ΔZ value for `Points › Edit Z`.
    pub edit_z_value: f64,
    /// Relative ΔZ value for `Points › Update Select Vertices`.
    pub update_select_delta_z: f64,
    /// Bound polyline entity ID for `Points › Delete By Number`.
    pub delete_by_number_entity_id: Option<u64>,
    /// 1-based Start Vertex text input (empty = `1`).
    pub delete_by_number_start_text: String,
    /// 1-based End Vertex text input (empty = `N`).
    pub delete_by_number_end_text: String,
    /// Inline validation error for `Delete By Number`.
    pub delete_by_number_error: Option<String>,
    /// Active Start/Next state for `Points › Reorder`.
    pub reorder_state: Option<PointsReorderState>,
    /// Selected method for `Points › Filter` (`Filter Vertices` window).
    pub filter_method: VertexFilterMethod,
    /// Tolerance (> 0.0, meters) for `Points › Filter`.
    pub filter_tolerance: f64,
    /// Inline error message for `Points › Filter`.
    pub filter_error: Option<String>,
    /// Human-readable next-step prompt.
    pub step_prompt: String,
}

impl Default for PointsToolState {
    fn default() -> Self {
        Self {
            coincidence_tolerance: DEFAULT_COINCIDENCE_TOLERANCE_M,
            move_targets: Vec::new(),
            insert_targets: Vec::new(),
            reference_point: None,
            preview_point: None,
            path_picker: None,
            edit_z_target: None,
            edit_z_mode: EditZMode::Absolute,
            edit_z_value: 0.0,
            update_select_delta_z: 0.0,
            delete_by_number_entity_id: None,
            delete_by_number_start_text: String::new(),
            delete_by_number_end_text: String::new(),
            delete_by_number_error: None,
            reorder_state: None,
            filter_method: VertexFilterMethod::Slope3D,
            filter_tolerance: DEFAULT_FILTER_TOLERANCE_M,
            filter_error: None,
            step_prompt: String::new(),
        }
    }
}

impl PointsToolState {
    /// Reset transient targets/preview while preserving session numeric inputs.
    pub fn reset_workflow(&mut self) {
        self.move_targets.clear();
        self.insert_targets.clear();
        self.reference_point = None;
        self.preview_point = None;
        self.path_picker = None;
        self.edit_z_target = None;
        self.delete_by_number_entity_id = None;
        self.delete_by_number_start_text.clear();
        self.delete_by_number_end_text.clear();
        self.delete_by_number_error = None;
        self.reorder_state = None;
        self.filter_error = None;
        self.step_prompt.clear();
    }

    /// Returns `true` if a vertex or segment anchor has been picked and the tool is awaiting a target point.
    #[inline]
    pub fn is_placing_point(&self) -> bool {
        !self.move_targets.is_empty() || !self.insert_targets.is_empty()
    }

    /// Returns `true` if Interactive Path Picking has a Start vertex and is actively tracking mouse motion.
    #[inline]
    pub fn is_path_tracking(&self) -> bool {
        self.path_picker.as_ref().is_some_and(|p| !p.is_locked())
    }

    /// Returns `true` if `Points › Reorder` has a Start vertex and is tracking hover toward an adjacent vertex.
    #[inline]
    pub fn is_reorder_tracking(&self) -> bool {
        self.reorder_state.is_some()
    }
}

fn points_tool_name(tool: EditTool) -> &'static str {
    match tool {
        EditTool::PointsMove => "Points › Move",
        EditTool::PointsMoveAll => "Points › Move All",
        EditTool::PointsInsert => "Points › Insert",
        EditTool::PointsInsertAll => "Points › Insert All",
        EditTool::PointsEditZ => "Points › Edit Z",
        EditTool::PointsUpdateSelectVertices => "Points › Update Select Vertices",
        EditTool::PointsDelete => "Points › Delete",
        EditTool::PointsDeleteRange => "Points › Delete Range",
        EditTool::PointsDeleteByNumber => "Points › Delete By Number",
        EditTool::PointsReverse => "Points › Reverse",
        EditTool::PointsReorder => "Points › Reorder",
        EditTool::PointsFilter => "Points › Filter",
        _ => "Points",
    }
}

impl AppState {
    // -------------------------------------------------------------------------
    // Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`)
    // -------------------------------------------------------------------------

    /// Returns `true` when the active edit tool is currently placing or moving a point and
    /// therefore accepts Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`).
    pub fn is_point_placement_active(&self) -> bool {
        if !self.is_edit_session_active() {
            return false;
        }
        if self.edit.active_tool.is_points_tool() {
            return self.edit.points_tool.is_placing_point();
        }
        if self.edit.active_tool.is_segments_tool() {
            return self
                .edit
                .segments_tool
                .is_placing_point(self.edit.active_tool);
        }
        if self.edit.active_tool.is_interactive_tool()
            && self.edit.tool_workflow.phase == super::EditToolPhase::PickPoints
        {
            return matches!(
                self.edit.active_tool,
                EditTool::Move
                    | EditTool::Copy
                    | EditTool::CopyParallel
                    | EditTool::Rotate
                    | EditTool::Continue
                    | EditTool::BreakAtPoint
                    | EditTool::BreakBetweenPoints
            );
        }
        false
    }

    /// Active reference point used by Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`).
    pub fn drafting_reference_point(&self) -> Option<Vec3> {
        if self.edit.active_tool.is_points_tool() {
            return self.edit.points_tool.reference_point;
        }
        if self.edit.active_tool.is_segments_tool() {
            if self.edit.active_tool == EditTool::SegmentsRotate
                && self.edit.segments_tool.rotate_phase == super::SegmentRotatePhase::RotateDrag
            {
                return self.edit.segments_tool.rotate_pivot;
            }
            return self
                .edit
                .segments_tool
                .active_segment
                .map(|s| s.anchor_point);
        }
        if self.edit.active_tool.is_interactive_tool() {
            return self.edit.tool_workflow.picked_points.last().copied();
        }
        None
    }

    /// Current unconstrained cursor position (if any) used to prefill `Ctrl+D` / `Ctrl+A` defaults.
    pub fn drafting_cursor_point(&self) -> Option<Vec3> {
        if self.edit.active_tool.is_points_tool() {
            if let Some(p) = self.edit.points_tool.preview_point {
                return Some(p);
            }
        }
        if self.edit.active_tool.is_segments_tool() {
            if let Some(p) = self.edit.segments_tool.preview_point {
                return Some(p);
            }
        }
        self.analyse
            .hover_preview
            .as_ref()
            .and_then(|h| h.primary.as_ref())
            .map(|p| p.position)
    }

    /// Apply active Global Drafting Constraints to `raw_target` relative to `reference`.
    pub fn resolve_point_with_drafting_constraints(
        &self,
        reference: Option<Vec3>,
        raw_target: Vec3,
    ) -> Result<Vec3, AppError> {
        if !self.edit.drafting_constraints.is_any_locked() {
            return Ok(raw_target);
        }
        let ref_pt = reference.unwrap_or(raw_target);
        resolve_constrained_point(
            ref_pt,
            raw_target,
            &self.edit.drafting_constraints.constraints,
        )
        .map_err(|e| AppError::InvalidParameter(e.to_string()))
    }

    /// Handle `Ctrl+D`, `Ctrl+A`, or `Ctrl+F` shortcut during point placement/movement.
    pub fn trigger_drafting_constraint_shortcut(&mut self, field: DraftingConstraintField) {
        if !self.is_point_placement_active() {
            return;
        }
        let reference = self.drafting_reference_point();
        let cursor = self.drafting_cursor_point();
        let default_val = match field {
            DraftingConstraintField::Distance2D => match (reference, cursor) {
                (Some(r), Some(c)) => (c.x - r.x).hypot(c.y - r.y),
                _ => 0.0,
            },
            DraftingConstraintField::AzimuthDeg => match (reference, cursor) {
                (Some(r), Some(c)) => {
                    let dx = c.x - r.x;
                    let dy = c.y - r.y;
                    if dx.hypot(dy) <= 1e-12 {
                        0.0
                    } else {
                        dx.atan2(dy).to_degrees().rem_euclid(360.0)
                    }
                }
                _ => 0.0,
            },
            DraftingConstraintField::ElevationZ => reference
                .map(|r| r.z)
                .or_else(|| cursor.map(|c| c.z))
                .unwrap_or(0.0),
        };
        self.edit
            .drafting_constraints
            .toggle_or_open(field, default_val);
    }

    /// Confirm the active inline HUD constraint input (`Enter`).
    pub fn confirm_drafting_constraint_input(&mut self) -> Result<(), AppError> {
        match self.edit.drafting_constraints.confirm_input() {
            Ok(field) => {
                let badge = self
                    .edit
                    .drafting_constraints
                    .hud_badge_text()
                    .unwrap_or_default();
                self.status_message = format!("{} locked ({badge}).", field.label());
                Ok(())
            }
            Err(err) => {
                self.edit.drafting_constraints.input_error = Some(err.clone());
                Err(AppError::InvalidParameter(err))
            }
        }
    }

    /// Cancel the open HUD constraint input (`Esc`), releasing its lock.
    pub fn cancel_drafting_constraint_input(&mut self) -> bool {
        self.edit.drafting_constraints.cancel_input()
    }

    /// Reset all Global Drafting Constraints (called automatically on tool commit, cancel, or switch).
    pub fn reset_drafting_constraints(&mut self) {
        self.edit.drafting_constraints.reset();
    }

    // -------------------------------------------------------------------------
    // Points Tool Lifecycle (`Move`, `Move All`, `Insert`, `Insert All`)
    // -------------------------------------------------------------------------

    /// Activate a Ribbon `Edit › Points` P2 tool inside an active edit session.
    pub fn activate_points_tool(&mut self, tool: EditTool) -> Result<(), AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "Start an edit session on a Hot .hvxgrp layer first.".to_string(),
            ));
        }
        if !tool.is_points_tool() {
            return Err(AppError::InvalidParameter(format!(
                "{:?} is not a Points tool.",
                tool
            )));
        }

        self.edit_points_cancel_drag();
        self.edit.properties_window_open = false;
        self.edit.properties_draft = None;
        self.edit.edit_points = Default::default();
        self.edit.tool_workflow.reset();
        self.edit.points_tool.reset_workflow();
        self.edit.segments_tool.reset_workflow();
        self.edit.polygons_tool.reset_workflow();
        self.edit.drafting_constraints.reset();

        self.edit.active_tool = tool;
        self.interaction_mode = InteractionMode::EditTool;
        self.last_error = None;

        let prompt = match tool {
            EditTool::PointsMove => {
                "Points › Move: Click a vertex, point, or segment (nearest vertex) in the active layer (Esc to exit)."
                    .to_string()
            }
            EditTool::PointsMoveAll => {
                "Points › Move All: Click a common vertex, point, or segment (nearest vertex) in the active layer (Esc to exit)."
                    .to_string()
            }
            EditTool::PointsInsert => {
                "Points › Insert: Click a polyline segment in the active layer (Q: switch segment, Esc: exit)."
                    .to_string()
            }
            EditTool::PointsInsertAll => {
                "Points › Insert All: Click a coincident segment/point in the active layer (Q: switch segment, Esc: exit)."
                    .to_string()
            }
            EditTool::PointsEditZ => {
                "Points › Edit Z: Click a vertex, point, or segment (nearest vertex) in the active layer, then enter Z and click Apply (Esc to exit)."
                    .to_string()
            }
            EditTool::PointsUpdateSelectVertices => {
                "Points › Update Select Vertices: Click Start vertex (click Start 2x = 1 vertex), move along element, click End vertex."
                    .to_string()
            }
            EditTool::PointsDelete => {
                "Points › Delete: Click vertices or points one by one in the active layer to delete (Esc to exit)."
                    .to_string()
            }
            EditTool::PointsDeleteRange => {
                "Points › Delete Range: Click Start vertex (click Start 2x = 1 vertex), move along element, click End vertex to delete."
                    .to_string()
            }
            EditTool::PointsDeleteByNumber => {
                let selected = self.active_layer_selected_polyline_ids();
                if selected.len() == 1 {
                    let eid = selected[0];
                    if let Ok(n) = self.bind_delete_by_number_entity(eid) {
                        format!(
                            "Points › Delete By Number: Polyline #{eid} ({n} vertices, 1..={n}). Enter Start/End Vertex (blank = 1 / {n}) and click OK."
                        )
                    } else {
                        "Points › Delete By Number: Click 1 polyline in the active layer to show 1-based vertex IDs."
                            .to_string()
                    }
                } else {
                    "Points › Delete By Number: Click 1 polyline in the active layer to show 1-based vertex IDs."
                        .to_string()
                }
            }
            EditTool::PointsReverse => {
                let selected = self.active_layer_selected_polyline_ids();
                if !selected.is_empty() {
                    self.edit.active_tool = EditTool::None;
                    self.interaction_mode = InteractionMode::Navigate;
                    self.points_reverse_entities(&selected)?;
                    return Ok(());
                }
                "Points › Reverse: Click a polyline in the active layer to reverse its vertex order (Esc to exit)."
                    .to_string()
            }
            EditTool::PointsReorder => {
                "Points › Reorder: Click the new Start vertex (or segment for nearest vertex) on a polyline (> 2 vertices) in the active layer (Esc to exit)."
                    .to_string()
            }
            EditTool::PointsFilter => {
                let selected_count = self.active_layer_selected_polyline_ids().len();
                if selected_count > 0 {
                    format!(
                        "Points › Filter: {selected_count} polyline(s) selected. Adjust Tolerance/Method, inspect red markers, and click Apply."
                    )
                } else {
                    "Points › Filter: Select one or more polylines in the active layer to preview and filter vertices."
                        .to_string()
                }
            }
            _ => String::new(),
        };
        self.set_points_tool_prompt(prompt);
        Ok(())
    }

    /// Cancel/exit the active `Edit › Points` tool and reset drafting constraints.
    pub fn cancel_points_tool(&mut self) {
        if !self.edit.active_tool.is_points_tool() {
            return;
        }
        let name = points_tool_name(self.edit.active_tool);
        self.edit.active_tool = EditTool::None;
        self.edit.points_tool.reset_workflow();
        self.edit.drafting_constraints.reset();
        if self.interaction_mode == InteractionMode::EditTool {
            self.interaction_mode = InteractionMode::Navigate;
        }
        self.analyse.clear_hover();
        let msg = format!("{name}: exited.");
        self.status_message = msg.clone();
        self.feedback.push(FeedbackLevel::Info, msg);
    }

    /// Switch back to segment selection (`Q` key) during `Points › Insert` or `Points › Insert All`.
    pub fn points_insert_switch_segment(&mut self) -> bool {
        if !matches!(
            self.edit.active_tool,
            EditTool::PointsInsert | EditTool::PointsInsertAll
        ) {
            return false;
        }
        self.edit.points_tool.insert_targets.clear();
        self.edit.points_tool.reference_point = None;
        self.edit.points_tool.preview_point = None;
        self.edit.drafting_constraints.reset();
        let msg = match self.edit.active_tool {
            EditTool::PointsInsert => {
                "Points › Insert: Switched — click another segment in the active layer (Esc to exit)."
            }
            _ => {
                "Points › Insert All: Switched — click another coincident segment in the active layer (Esc to exit)."
            }
        };
        self.set_points_tool_prompt(msg);
        true
    }

    fn set_points_tool_prompt(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.edit.points_tool.step_prompt = s.clone();
        self.status_message = s.clone();
        self.feedback.push(FeedbackLevel::Info, s);
    }

    // -------------------------------------------------------------------------
    // Screen-Space Picking Across All Polylines in Active Edit Layer
    // -------------------------------------------------------------------------

    /// Pick the nearest polyline vertex in the active edit layer within screen-space tolerance.
    /// Returns `(entity_id, vertex_index, world_pos)`.
    pub fn points_pick_vertex_at_screen(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(u64, usize, Vec3)> {
        let active_id = self.edit.active_layer_id.as_deref()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())?;
        let aspect = (viewport_w / viewport_h.max(1.0)).max(1e-4);
        let vp = self.camera.view_proj_reverse_z_f64(aspect).ok()?;

        let mut best: Option<(u64, usize, Vec3, f64)> = None;
        for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
            let Some(&entity_id) = raw.entity_ids.polyline_ids.get(poly_idx) else {
                continue;
            };
            for (v_idx, &v) in poly.vertices.iter().enumerate() {
                let Some((px, py)) =
                    project_world_to_screen(&self.camera, vp, v, viewport_w, viewport_h)
                else {
                    continue;
                };
                let d = (px - screen_x).hypot(py - screen_y);
                if d <= POINTS_VERTEX_PICK_RADIUS_PX && best.is_none_or(|b| d < b.3) {
                    best = Some((entity_id, v_idx, v, d));
                }
            }
        }
        best.map(|(eid, vi, pos, _)| (eid, vi, pos))
    }

    /// Pick the nearest polyline segment in the active edit layer within screen-space tolerance.
    /// Returns `(entity_id, segment_index, t, anchor_point_world)`.
    pub fn points_pick_segment_at_screen(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(u64, usize, f64, Vec3)> {
        let active_id = self.edit.active_layer_id.as_deref()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())?;
        let aspect = (viewport_w / viewport_h.max(1.0)).max(1e-4);
        let vp = self.camera.view_proj_reverse_z_f64(aspect).ok()?;

        let mut best: Option<(u64, usize, f64, Vec3, f64)> = None;
        for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
            let Some(&entity_id) = raw.entity_ids.polyline_ids.get(poly_idx) else {
                continue;
            };
            let n = poly.vertices.len();
            let seg_count = poly.segment_count();
            if seg_count == 0 {
                continue;
            }
            for seg_idx in 0..seg_count {
                let a = poly.vertices[seg_idx];
                let b = poly.vertices[(seg_idx + 1) % n];
                let Some((ax, ay)) =
                    project_world_to_screen(&self.camera, vp, a, viewport_w, viewport_h)
                else {
                    continue;
                };
                let Some((bx, by)) =
                    project_world_to_screen(&self.camera, vp, b, viewport_w, viewport_h)
                else {
                    continue;
                };
                let dx = bx - ax;
                let dy = by - ay;
                let len_sq = dx * dx + dy * dy;
                let t = if len_sq > 1e-12 {
                    (((screen_x - ax) * dx + (screen_y - ay) * dy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let px = ax + dx * t;
                let py = ay + dy * t;
                let dist = (screen_x - px).hypot(screen_y - py);
                if dist <= POINTS_SEGMENT_PICK_RADIUS_PX && best.is_none_or(|b| dist < b.4) {
                    let anchor = Vec3::new(
                        a.x + (b.x - a.x) * t,
                        a.y + (b.y - a.y) * t,
                        a.z + (b.z - a.z) * t,
                    );
                    best = Some((entity_id, seg_idx, t, anchor, dist));
                }
            }
        }
        best.map(|(eid, seg_idx, t, anchor, _)| (eid, seg_idx, t, anchor))
    }

    /// Pick the nearest polyline vertex OR standalone `Point` entity in the active edit layer
    /// within screen-space tolerance. Returns `(entity_kind, entity_id, vertex_index, world_pos)`.
    pub fn points_pick_vertex_or_point_at_screen(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(EditEntityKind, u64, usize, Vec3)> {
        let active_id = self.edit.active_layer_id.as_deref()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())?;
        let aspect = (viewport_w / viewport_h.max(1.0)).max(1e-4);
        let vp = self.camera.view_proj_reverse_z_f64(aspect).ok()?;

        let mut best: Option<(EditEntityKind, u64, usize, Vec3, f64)> = None;
        for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
            let Some(&entity_id) = raw.entity_ids.polyline_ids.get(poly_idx) else {
                continue;
            };
            for (v_idx, &v) in poly.vertices.iter().enumerate() {
                let Some((px, py)) =
                    project_world_to_screen(&self.camera, vp, v, viewport_w, viewport_h)
                else {
                    continue;
                };
                let d = (px - screen_x).hypot(py - screen_y);
                if d <= POINTS_VERTEX_PICK_RADIUS_PX && best.is_none_or(|b| d < b.4) {
                    best = Some((EditEntityKind::Polyline, entity_id, v_idx, v, d));
                }
            }
        }
        for (pt_idx, &pt) in raw.points.points.iter().enumerate() {
            let Some(&entity_id) = raw.entity_ids.point_ids.get(pt_idx) else {
                continue;
            };
            let Some((px, py)) =
                project_world_to_screen(&self.camera, vp, pt, viewport_w, viewport_h)
            else {
                continue;
            };
            let d = (px - screen_x).hypot(py - screen_y);
            if d <= POINTS_VERTEX_PICK_RADIUS_PX && best.is_none_or(|b| d < b.4) {
                best = Some((EditEntityKind::Point, entity_id, 0, pt, d));
            }
        }
        best.map(|(kind, eid, vi, pos, _)| (kind, eid, vi, pos))
    }

    /// Resolve a click on a polyline segment in the active edit layer to the nearest endpoint
    /// vertex of that segment (`t <= 0.5` → start vertex, `t > 0.5` → end vertex).
    pub fn points_pick_nearest_vertex_via_segment_at_screen(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(u64, usize, Vec3)> {
        let (eid, seg_idx, t, _) =
            self.points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)?;
        let active_id = self.edit.active_layer_id.as_deref()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())?;
        let (_, EntitySnapshot::Polyline { polyline, .. }) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)?
        else {
            return None;
        };
        let n = polyline.vertices.len();
        if n == 0 {
            return None;
        }
        // `t` is the orthogonal screen-space projection along the segment, so `t <= 0.5`
        // is equivalent to endpoint `seg_idx` being closer in screen space than `(seg_idx + 1) % n`.
        let v_idx = if t <= 0.5 { seg_idx } else { (seg_idx + 1) % n };
        polyline
            .vertices
            .get(v_idx)
            .copied()
            .map(|v| (eid, v_idx, v))
    }

    /// Pick a vertex or standalone Point directly, falling back to the nearest vertex on a clicked
    /// polyline segment (`Edit Z`, `Move`, `Move All`, `Delete`).
    pub fn points_pick_vertex_or_point_with_segment_fallback(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(EditEntityKind, u64, usize, Vec3)> {
        self.points_pick_vertex_or_point_at_screen(screen_x, screen_y, viewport_w, viewport_h)
            .or_else(|| {
                self.points_pick_nearest_vertex_via_segment_at_screen(
                    screen_x, screen_y, viewport_w, viewport_h,
                )
                .map(|(eid, vi, pos)| (EditEntityKind::Polyline, eid, vi, pos))
            })
    }

    /// Pick a polyline vertex directly, falling back to the nearest vertex on a clicked polyline
    /// segment (`Update Select Vertices`, `Delete Range`, `Reorder`).
    pub fn points_pick_polyline_vertex_with_segment_fallback(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(u64, usize, Vec3)> {
        self.points_pick_vertex_at_screen(screen_x, screen_y, viewport_w, viewport_h)
            .or_else(|| {
                self.points_pick_nearest_vertex_via_segment_at_screen(
                    screen_x, screen_y, viewport_w, viewport_h,
                )
            })
    }

    // -------------------------------------------------------------------------
    // Headless Workflows: Move / Move All & Insert / Insert All
    // -------------------------------------------------------------------------

    /// Select a polyline vertex to move for `Points › Move` or `Points › Move All`.
    ///
    /// Returns the number of captured vertex/point targets.
    pub fn points_move_select_vertex(
        &mut self,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<usize, AppError> {
        self.points_move_select_target(EditEntityKind::Polyline, entity_id, vertex_index)
    }

    /// Select a polyline vertex or standalone `Point` entity to move for `Points › Move` (1 target)
    /// or `Points › Move All` (all coincident vertices and standalone points in the active layer
    /// within `coincidence_tolerance`).
    ///
    /// Returns the number of captured targets.
    pub fn points_move_select_target(
        &mut self,
        entity_kind: EditEntityKind,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<usize, AppError> {
        let tool = self.edit.active_tool;
        if !matches!(tool, EditTool::PointsMove | EditTool::PointsMoveAll) {
            return Err(AppError::InvalidParameter(
                "Activate Points › Move or Points › Move All first.".to_string(),
            ));
        }
        if !matches!(
            entity_kind,
            EditEntityKind::Polyline | EditEntityKind::Point
        ) {
            return Err(AppError::InvalidParameter(
                "Points › Move only supports polyline vertices and Point entities.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let tol = self.edit.points_tool.coincidence_tolerance;
        if !tol.is_finite() || tol < 0.0 {
            return Err(AppError::InvalidParameter(format!(
                "Coincidence tolerance must be finite and >= 0, got {tol}"
            )));
        }

        let (reference, targets) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let orig_pos = match entity_kind {
                EditEntityKind::Polyline => {
                    let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
                    else {
                        return Err(AppError::InvalidParameter(format!(
                            "Polyline #{entity_id} not found in active edit layer."
                        )));
                    };
                    let Some(&pos) = polyline.vertices.get(vertex_index) else {
                        return Err(AppError::InvalidParameter(format!(
                            "Vertex index {vertex_index} out of bounds for polyline #{entity_id}."
                        )));
                    };
                    pos
                }
                EditEntityKind::Point => {
                    let Some((_, EntitySnapshot::Point { position, .. })) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, entity_id)
                    else {
                        return Err(AppError::InvalidParameter(format!(
                            "Point #{entity_id} not found in active edit layer."
                        )));
                    };
                    position
                }
                EditEntityKind::Text => unreachable!("validated above"),
            };

            let targets = if tool == EditTool::PointsMoveAll {
                let matches = find_coincident_vertices(&raw.strings.polylines, orig_pos, tol);
                let mut list = Vec::with_capacity(matches.len() + 1);
                for (poly_idx, v_idx) in matches {
                    if let (Some(&eid), Some(pl)) = (
                        raw.entity_ids.polyline_ids.get(poly_idx),
                        raw.strings.polylines.get(poly_idx),
                    ) {
                        if let Some(&vpos) = pl.vertices.get(v_idx) {
                            list.push(PointsMoveTarget {
                                entity_kind: EditEntityKind::Polyline,
                                entity_id: eid,
                                vertex_index: v_idx,
                                original_pos: vpos,
                            });
                        }
                    }
                }
                for (pt_idx, &pt) in raw.points.points.iter().enumerate() {
                    let dx = pt.x - orig_pos.x;
                    let dy = pt.y - orig_pos.y;
                    let dz = pt.z - orig_pos.z;
                    if (dx * dx + dy * dy + dz * dz).sqrt() <= tol {
                        if let Some(&eid) = raw.entity_ids.point_ids.get(pt_idx) {
                            list.push(PointsMoveTarget {
                                entity_kind: EditEntityKind::Point,
                                entity_id: eid,
                                vertex_index: 0,
                                original_pos: pt,
                            });
                        }
                    }
                }
                list
            } else {
                vec![PointsMoveTarget {
                    entity_kind,
                    entity_id,
                    vertex_index: if entity_kind == EditEntityKind::Point {
                        0
                    } else {
                        vertex_index
                    },
                    original_pos: orig_pos,
                }]
            };
            (orig_pos, targets)
        };

        let count = targets.len();
        self.edit.points_tool.move_targets = targets;
        self.edit.points_tool.reference_point = Some(reference);
        self.edit.points_tool.preview_point = Some(reference);
        self.edit.drafting_constraints.reset();

        let prompt = if tool == EditTool::PointsMoveAll {
            format!(
                "Points › Move All ({count} coincident vertex/point(s)): Pick destination (S/E snap, Ctrl+D/A/F lock, Esc cancel)."
            )
        } else if entity_kind == EditEntityKind::Point {
            format!(
                "Points › Move (Point #{entity_id}): Pick destination (S/E snap, Ctrl+D/A/F lock, Esc cancel)."
            )
        } else {
            format!(
                "Points › Move (vertex #{}): Pick destination (S/E snap, Ctrl+D/A/F lock, Esc cancel).",
                vertex_index + 1
            )
        };
        self.set_points_tool_prompt(prompt);
        Ok(count)
    }

    /// Commit the pending `Points › Move` or `Points › Move All` to `raw_target` (applying
    /// Global Drafting Constraints). Commits exactly ONE [`EditChangeSet`] and resets locks.
    ///
    /// Returns the number of modified entities.
    pub fn points_move_commit_to_point(&mut self, raw_target: Vec3) -> Result<usize, AppError> {
        let tool = self.edit.active_tool;
        if !matches!(tool, EditTool::PointsMove | EditTool::PointsMoveAll) {
            return Err(AppError::InvalidParameter(
                "Activate Points › Move or Points › Move All first.".to_string(),
            ));
        }
        if self.edit.points_tool.move_targets.is_empty() {
            return Err(AppError::InvalidParameter(
                "No vertex or point selected for Move.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };

        let resolved = self.resolve_point_with_drafting_constraints(
            self.edit.points_tool.reference_point,
            raw_target,
        )?;

        // Group target polyline vertex indices by entity_id and deduplicate Point entity IDs
        // so each entity produces at most 1 EntityChange.
        let mut poly_by_entity: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        let mut point_ids: Vec<u64> = Vec::new();
        for t in &self.edit.points_tool.move_targets {
            match t.entity_kind {
                EditEntityKind::Polyline => {
                    poly_by_entity
                        .entry(t.entity_id)
                        .or_default()
                        .push(t.vertex_index);
                }
                EditEntityKind::Point => {
                    if !point_ids.contains(&t.entity_id) {
                        point_ids.push(t.entity_id);
                    }
                }
                EditEntityKind::Text => {}
            }
        }

        let changes = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            let mut changes = Vec::with_capacity(poly_by_entity.len() + point_ids.len());
            for (entity_id, vertex_indices) in poly_by_entity {
                let Some((index, before)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
                else {
                    continue;
                };
                let (mut updated_poly, style, metadata) = match &before {
                    EntitySnapshot::Polyline {
                        polyline,
                        style,
                        metadata,
                    } => (polyline.clone(), style.clone(), metadata.clone()),
                    _ => continue,
                };
                for v_idx in vertex_indices {
                    updated_poly = move_polyline_vertex(&updated_poly, v_idx, resolved)
                        .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
                }
                let after = EntitySnapshot::Polyline {
                    polyline: updated_poly,
                    style,
                    metadata,
                };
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
            for entity_id in point_ids {
                let Some((index, before)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, entity_id)
                else {
                    continue;
                };
                let (layer, color, marker, metadata) = match &before {
                    EntitySnapshot::Point {
                        layer,
                        color,
                        marker,
                        metadata,
                        ..
                    } => (layer.clone(), *color, *marker, metadata.clone()),
                    _ => continue,
                };
                let after = EntitySnapshot::Point {
                    position: resolved,
                    layer,
                    color,
                    marker,
                    metadata,
                };
                if after != before {
                    changes.push(EntityChange {
                        kind: EditEntityKind::Point,
                        entity_id,
                        index,
                        before: Some(before),
                        after: Some(after),
                    });
                }
            }
            changes
        };

        let modified_count = changes.len();
        if modified_count > 0 {
            let label = if tool == EditTool::PointsMoveAll {
                format!("Move All vertices/points ({modified_count} element(s))")
            } else {
                "Move vertex/point".to_string()
            };
            let changeset = EditChangeSet { label, changes };
            self.apply_changeset_to_active_layer(changeset)?;
        }

        self.edit.points_tool.move_targets.clear();
        self.edit.points_tool.reference_point = None;
        self.edit.points_tool.preview_point = None;
        self.edit.drafting_constraints.reset();

        let prompt = if tool == EditTool::PointsMoveAll {
            format!(
                "Points › Move All: Moved {modified_count} element(s). Click another common vertex, point, or segment (Esc to exit)."
            )
        } else {
            "Points › Move: Moved. Click another vertex, point, or segment (Esc to exit)."
                .to_string()
        };
        self.set_points_tool_prompt(prompt);
        Ok(modified_count)
    }

    /// Select the target segment for `Points › Insert` (1 segment) or `Points › Insert All`
    /// (all coincident segments in the active layer within `coincidence_tolerance`).
    ///
    /// Returns the number of captured segment targets.
    pub fn points_insert_select_segment(
        &mut self,
        entity_id: u64,
        segment_index: usize,
        anchor_point: Vec3,
    ) -> Result<usize, AppError> {
        let tool = self.edit.active_tool;
        if !matches!(tool, EditTool::PointsInsert | EditTool::PointsInsertAll) {
            return Err(AppError::InvalidParameter(
                "Activate Points › Insert or Points › Insert All first.".to_string(),
            ));
        }
        if !anchor_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Anchor point must be finite.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let tol = self.edit.points_tool.coincidence_tolerance;
        if !tol.is_finite() || tol < 0.0 {
            return Err(AppError::InvalidParameter(format!(
                "Coincidence tolerance must be finite and >= 0, got {tol}"
            )));
        }

        let targets = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
            else {
                return Err(AppError::InvalidParameter(format!(
                    "Polyline #{entity_id} not found in active edit layer."
                )));
            };
            if segment_index >= polyline.segment_count() {
                return Err(AppError::InvalidParameter(format!(
                    "Segment index {segment_index} out of bounds for polyline #{entity_id}."
                )));
            }

            if tool == EditTool::PointsInsertAll {
                let matches = find_coincident_segments(&raw.strings.polylines, anchor_point, tol);
                let mut list = Vec::with_capacity(matches.len());
                for (poly_idx, seg_idx) in matches {
                    if let Some(&eid) = raw.entity_ids.polyline_ids.get(poly_idx) {
                        list.push(PointsInsertTarget {
                            entity_id: eid,
                            segment_index: seg_idx,
                        });
                    }
                }
                if list.is_empty() {
                    list.push(PointsInsertTarget {
                        entity_id,
                        segment_index,
                    });
                }
                list
            } else {
                vec![PointsInsertTarget {
                    entity_id,
                    segment_index,
                }]
            }
        };

        let count = targets.len();
        self.edit.points_tool.insert_targets = targets;
        self.edit.points_tool.reference_point = Some(anchor_point);
        self.edit.points_tool.preview_point = Some(anchor_point);
        self.edit.drafting_constraints.reset();

        let prompt = if tool == EditTool::PointsInsertAll {
            format!(
                "Points › Insert All ({count} coincident segment(s)): Pick new vertex position (S/E snap, Ctrl+D/A/F lock, Q switch, Esc exit)."
            )
        } else {
            format!(
                "Points › Insert (segment #{}): Pick new vertex position (click repeatedly, Q switch segment, Ctrl+D/A/F lock, Esc exit).",
                segment_index + 1
            )
        };
        self.set_points_tool_prompt(prompt);
        Ok(count)
    }

    /// Commit the pending `Points › Insert` or `Points › Insert All` at `raw_target`
    /// (applying Global Drafting Constraints). Commits exactly ONE [`EditChangeSet`].
    ///
    /// - For `PointsInsert`, advances `segment_index` by `+1` and updates `reference_point`
    ///   so repeated clicks continue inserting along the same segment until `Q` or `Esc`.
    /// - For `PointsInsertAll`, clears targets after committing all coincident elements.
    ///
    /// Returns the number of modified polyline entities.
    pub fn points_insert_commit_at_point(&mut self, raw_target: Vec3) -> Result<usize, AppError> {
        let tool = self.edit.active_tool;
        if !matches!(tool, EditTool::PointsInsert | EditTool::PointsInsertAll) {
            return Err(AppError::InvalidParameter(
                "Activate Points › Insert or Points › Insert All first.".to_string(),
            ));
        }
        if self.edit.points_tool.insert_targets.is_empty() {
            return Err(AppError::InvalidParameter(
                "No segment selected for Insert.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };

        let resolved = self.resolve_point_with_drafting_constraints(
            self.edit.points_tool.reference_point,
            raw_target,
        )?;

        // Group target segment indices by entity_id; insert in descending segment_index order
        // so multiple coincident segments on the same polyline keep valid indices.
        let mut by_entity: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for t in &self.edit.points_tool.insert_targets {
            by_entity
                .entry(t.entity_id)
                .or_default()
                .push(t.segment_index);
        }

        let changes = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            let mut changes = Vec::with_capacity(by_entity.len());
            for (entity_id, mut seg_indices) in by_entity {
                seg_indices.sort_unstable();
                seg_indices.dedup();
                seg_indices.reverse();

                let Some((index, before)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
                else {
                    continue;
                };
                let (mut updated_poly, style, metadata) = match &before {
                    EntitySnapshot::Polyline {
                        polyline,
                        style,
                        metadata,
                    } => (polyline.clone(), style.clone(), metadata.clone()),
                    _ => continue,
                };
                for seg_idx in seg_indices {
                    updated_poly = insert_vertex_in_segment(&updated_poly, seg_idx, resolved)
                        .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
                }
                let after = EntitySnapshot::Polyline {
                    polyline: updated_poly,
                    style,
                    metadata,
                };
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                });
            }
            changes
        };

        let modified_count = changes.len();
        if modified_count > 0 {
            let label = if tool == EditTool::PointsInsertAll {
                format!("Insert All vertices ({modified_count} element(s))")
            } else {
                "Insert vertex".to_string()
            };
            let changeset = EditChangeSet { label, changes };
            self.apply_changeset_to_active_layer(changeset)?;
        }

        self.edit.drafting_constraints.reset();

        if tool == EditTool::PointsInsert {
            if let Some(first) = self.edit.points_tool.insert_targets.first_mut() {
                first.segment_index += 1;
            }
            self.edit.points_tool.reference_point = Some(resolved);
            self.edit.points_tool.preview_point = Some(resolved);
            self.set_points_tool_prompt(
                "Points › Insert: Vertex inserted. Click to insert another, Q to switch segment, Esc to exit.",
            );
        } else {
            self.edit.points_tool.insert_targets.clear();
            self.edit.points_tool.reference_point = None;
            self.edit.points_tool.preview_point = None;
            self.set_points_tool_prompt(format!(
                "Points › Insert All: Inserted vertex into {modified_count} element(s). Click another coincident segment or Esc to exit."
            ));
        }

        Ok(modified_count)
    }

    // -------------------------------------------------------------------------
    // Slice P3 Workflows: Edit Z, Update Select Vertices, Delete, Delete Range,
    // Delete By Number, and Interactive Path Picking
    // -------------------------------------------------------------------------

    /// Return deduplicated polyline entity IDs currently selected inside the active edit layer.
    pub fn active_layer_selected_polyline_ids(&self) -> Vec<u64> {
        let Some(active_id) = self.edit.active_layer_id.as_deref() else {
            return Vec::new();
        };
        let Some(raw) = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
        else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for sel in &self.element_inspect.selected_elements {
            if sel.layer_id == active_id
                && raw.entity_ids.polyline_ids.contains(&sel.element_id)
                && !ids.contains(&sel.element_id)
            {
                ids.push(sel.element_id);
            }
        }
        ids
    }

    fn report_min_vertex_guard_rejection(
        &mut self,
        tool_label: &str,
        remaining: usize,
        minimum: usize,
        closed: bool,
    ) -> AppError {
        let kind = if closed {
            "Closed polygon"
        } else {
            "Open string"
        };
        let msg = format!(
            "{tool_label} rejected: {kind} requires at least {minimum} vertices (operation would leave {remaining}). Element was not modified."
        );
        self.status_message = msg.clone();
        self.last_error = Some(msg.clone());
        self.feedback.push(FeedbackLevel::Warn, msg.clone());
        AppError::InvalidParameter(msg)
    }

    fn map_delete_geom_error(&mut self, tool_label: &str, err: GeomError) -> AppError {
        match err {
            GeomError::InsufficientVertices {
                remaining,
                minimum,
                closed,
            } => self.report_min_vertex_guard_rejection(tool_label, remaining, minimum, closed),
            other => {
                let msg = format!("{tool_label} failed: {other}");
                self.status_message = msg.clone();
                self.last_error = Some(msg.clone());
                self.feedback.push(FeedbackLevel::Error, msg.clone());
                AppError::InvalidParameter(msg)
            }
        }
    }

    /// Select a single polyline vertex or standalone `Point` entity for `Points › Edit Z`.
    ///
    /// Prefills `edit_z_value` with the target's current `Z` when in `Absolute` mode.
    pub fn points_edit_z_select_target(
        &mut self,
        entity_kind: EditEntityKind,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<Vec3, AppError> {
        if self.edit.active_tool != EditTool::PointsEditZ {
            return Err(AppError::InvalidParameter(
                "Activate Points › Edit Z first.".to_string(),
            ));
        }
        if !matches!(
            entity_kind,
            EditEntityKind::Polyline | EditEntityKind::Point
        ) {
            return Err(AppError::InvalidParameter(
                "Points › Edit Z only supports polyline vertices and Point entities.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };

        let orig_pos = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            match entity_kind {
                EditEntityKind::Polyline => {
                    let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
                    else {
                        return Err(AppError::InvalidParameter(format!(
                            "Polyline #{entity_id} not found in active edit layer."
                        )));
                    };
                    let Some(&pos) = polyline.vertices.get(vertex_index) else {
                        return Err(AppError::InvalidParameter(format!(
                            "Vertex index {vertex_index} out of bounds for polyline #{entity_id}."
                        )));
                    };
                    pos
                }
                EditEntityKind::Point => {
                    let Some((_, EntitySnapshot::Point { position, .. })) =
                        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, entity_id)
                    else {
                        return Err(AppError::InvalidParameter(format!(
                            "Point #{entity_id} not found in active edit layer."
                        )));
                    };
                    position
                }
                EditEntityKind::Text => unreachable!("validated above"),
            }
        };

        let norm_vi = if entity_kind == EditEntityKind::Point {
            0
        } else {
            vertex_index
        };
        self.edit.points_tool.edit_z_target = Some(PointsMoveTarget {
            entity_kind,
            entity_id,
            vertex_index: norm_vi,
            original_pos: orig_pos,
        });
        if self.edit.points_tool.edit_z_mode == EditZMode::Absolute {
            self.edit.points_tool.edit_z_value = orig_pos.z;
        }
        let target_desc = match entity_kind {
            EditEntityKind::Point => format!("Point #{entity_id}"),
            EditEntityKind::Polyline => {
                format!("Polyline #{entity_id} vertex #{}", norm_vi + 1)
            }
            EditEntityKind::Text => unreachable!(),
        };
        self.set_points_tool_prompt(format!(
            "Points › Edit Z: Selected {target_desc} (Z = {:.3} m). Enter value and press Enter or Apply.",
            orig_pos.z
        ));
        Ok(orig_pos)
    }

    /// Apply `Points › Edit Z` (`Absolute` or `Relative ΔZ`) to the single targeted vertex or
    /// standalone `Point` in the active edit layer as one atomic [`EditChangeSet`].
    ///
    /// Returns `1` if the target was modified, or `0` if its `Z` was unchanged.
    pub fn points_edit_z_apply(&mut self, mode: EditZMode, value: f64) -> Result<usize, AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        }
        if !value.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Elevation value must be finite, got {value}"
            )));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let Some(target) = self.edit.points_tool.edit_z_target else {
            let msg = "Points › Edit Z: Click a vertex, point, or segment (nearest vertex) in the active layer first."
                .to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        };

        let (change, new_pos) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            match target.entity_kind {
                EditEntityKind::Polyline => {
                    let Some((index, before)) = EntitySnapshot::capture_from_raw(
                        raw,
                        EditEntityKind::Polyline,
                        target.entity_id,
                    ) else {
                        return Err(AppError::InvalidParameter(format!(
                            "Polyline #{} not found in active edit layer.",
                            target.entity_id
                        )));
                    };
                    let (mut updated_poly, style, metadata) = match &before {
                        EntitySnapshot::Polyline {
                            polyline,
                            style,
                            metadata,
                        } => (polyline.clone(), style.clone(), metadata.clone()),
                        _ => {
                            return Err(AppError::InvalidParameter(
                                "Target entity is not a polyline.".to_string(),
                            ))
                        }
                    };
                    let Some(v) = updated_poly.vertices.get_mut(target.vertex_index) else {
                        return Err(AppError::InvalidParameter(format!(
                            "Vertex index {} out of bounds for polyline #{}.",
                            target.vertex_index, target.entity_id
                        )));
                    };
                    v.z = match mode {
                        EditZMode::Absolute => value,
                        EditZMode::Relative => v.z + value,
                    };
                    let new_pos = *v;
                    let after = EntitySnapshot::Polyline {
                        polyline: updated_poly,
                        style,
                        metadata,
                    };
                    let ch = if after != before {
                        Some(EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id: target.entity_id,
                            index,
                            before: Some(before),
                            after: Some(after),
                        })
                    } else {
                        None
                    };
                    (ch, new_pos)
                }
                EditEntityKind::Point => {
                    let Some((index, before)) = EntitySnapshot::capture_from_raw(
                        raw,
                        EditEntityKind::Point,
                        target.entity_id,
                    ) else {
                        return Err(AppError::InvalidParameter(format!(
                            "Point #{} not found in active edit layer.",
                            target.entity_id
                        )));
                    };
                    let (position, layer, color, marker, metadata) = match &before {
                        EntitySnapshot::Point {
                            position,
                            layer,
                            color,
                            marker,
                            metadata,
                        } => (*position, layer.clone(), *color, *marker, metadata.clone()),
                        _ => {
                            return Err(AppError::InvalidParameter(
                                "Target entity is not a point.".to_string(),
                            ))
                        }
                    };
                    let new_z = match mode {
                        EditZMode::Absolute => value,
                        EditZMode::Relative => position.z + value,
                    };
                    let new_pos = Vec3::new(position.x, position.y, new_z);
                    let after = EntitySnapshot::Point {
                        position: new_pos,
                        layer,
                        color,
                        marker,
                        metadata,
                    };
                    let ch = if after != before {
                        Some(EntityChange {
                            kind: EditEntityKind::Point,
                            entity_id: target.entity_id,
                            index,
                            before: Some(before),
                            after: Some(after),
                        })
                    } else {
                        None
                    };
                    (ch, new_pos)
                }
                EditEntityKind::Text => {
                    return Err(AppError::InvalidParameter(
                        "Points › Edit Z only supports polyline vertices and Point entities."
                            .to_string(),
                    ))
                }
            }
        };

        let modified_count = usize::from(change.is_some());
        if let Some(ch) = change {
            let target_lbl = match target.entity_kind {
                EditEntityKind::Point => format!("Point #{}", target.entity_id),
                EditEntityKind::Polyline => format!("vertex #{}", target.vertex_index + 1),
                EditEntityKind::Text => unreachable!(),
            };
            let label = match mode {
                EditZMode::Absolute => format!("Edit Z ({target_lbl}) = {value:.3} m"),
                EditZMode::Relative => format!("Edit Z ({target_lbl}) ΔZ = {value:+.3} m"),
            };
            self.apply_changeset_to_active_layer(EditChangeSet {
                label,
                changes: vec![ch],
            })?;
        }

        self.edit.points_tool.edit_z_mode = mode;
        self.edit.points_tool.edit_z_value = value;
        if let Some(t) = self.edit.points_tool.edit_z_target.as_mut() {
            t.original_pos = new_pos;
        }
        let summary = match mode {
            EditZMode::Absolute => {
                format!("Points › Edit Z: Set Z = {:.3} m.", new_pos.z)
            }
            EditZMode::Relative => {
                format!(
                    "Points › Edit Z: Shifted ΔZ = {value:+.3} m (new Z = {:.3} m).",
                    new_pos.z
                )
            }
        };
        self.set_points_tool_prompt(summary);
        Ok(modified_count)
    }

    /// Start Interactive Path Picking (§3.4) at `(entity_id, vertex_index)` for
    /// `Update Select Vertices` or `Delete Range`.
    pub fn points_path_pick_start(
        &mut self,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<(), AppError> {
        let tool = self.edit.active_tool;
        if !matches!(
            tool,
            EditTool::PointsUpdateSelectVertices | EditTool::PointsDeleteRange
        ) {
            return Err(AppError::InvalidParameter(
                "Activate Update Select Vertices or Delete Range first.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let (num_vertices, closed) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
            else {
                return Err(AppError::InvalidParameter(format!(
                    "Polyline #{entity_id} not found in active edit layer."
                )));
            };
            if vertex_index >= polyline.vertices.len() {
                return Err(AppError::InvalidParameter(format!(
                    "Vertex index {vertex_index} out of bounds for polyline #{entity_id}."
                )));
            }
            (polyline.vertices.len(), polyline.closed)
        };

        self.edit.points_tool.path_picker = Some(VertexPathPickerState::new(
            entity_id,
            num_vertices,
            closed,
            vertex_index,
        ));
        let name = points_tool_name(tool);
        self.set_points_tool_prompt(format!(
            "{name}: Start vertex #{} set. Move cursor along element and click End vertex (click Start again = 1 vertex).",
            vertex_index + 1
        ));
        Ok(())
    }

    /// Advance Interactive Path Picking to `vertex_index` on the active polyline (headless or pointer driver).
    pub fn points_path_update_hover_vertex(&mut self, vertex_index: usize) -> bool {
        let Some(picker) = self.edit.points_tool.path_picker.as_mut() else {
            return false;
        };
        picker.update_hover_vertex(vertex_index)
    }

    /// Find the nearest vertex on `entity_id` in screen space (no hard radius cap so moving
    /// the mouse *around* the element smoothly tracks along its segments).
    fn nearest_vertex_on_entity_at_screen(
        &self,
        entity_id: u64,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<usize> {
        let active_id = self.edit.active_layer_id.as_deref()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())?;
        let (_, EntitySnapshot::Polyline { polyline, .. }) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)?
        else {
            return None;
        };
        let aspect = (viewport_w / viewport_h.max(1.0)).max(1e-4);
        let vp = self.camera.view_proj_reverse_z_f64(aspect).ok()?;

        let mut best: Option<(usize, f64)> = None;
        for (v_idx, &v) in polyline.vertices.iter().enumerate() {
            let Some((px, py)) =
                project_world_to_screen(&self.camera, vp, v, viewport_w, viewport_h)
            else {
                continue;
            };
            let d = (px - screen_x).hypot(py - screen_y);
            if best.is_none_or(|b| d < b.1) {
                best = Some((v_idx, d));
            }
        }
        best.map(|(vi, _)| vi)
    }

    /// Update Interactive Path Picking from screen-space pointer motion around the active element.
    pub fn points_path_update_hover_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> bool {
        let Some(entity_id) = self
            .edit
            .points_tool
            .path_picker
            .as_ref()
            .filter(|p| !p.is_locked())
            .map(|p| p.entity_id)
        else {
            return false;
        };
        let Some(nearest_v) = self.nearest_vertex_on_entity_at_screen(
            entity_id, screen_x, screen_y, viewport_w, viewport_h,
        ) else {
            return false;
        };
        self.points_path_update_hover_vertex(nearest_v)
    }

    /// Lock the End vertex for Interactive Path Picking.
    ///
    /// - For `PointsUpdateSelectVertices`: locks the range and waits for Relative `ΔZ` confirmation.
    /// - For `PointsDeleteRange`: locks the range and immediately commits the deletion (subject to
    ///   Minimum Vertex Guard).
    pub fn points_path_pick_end(&mut self, vertex_index: usize) -> Result<Vec<usize>, AppError> {
        let tool = self.edit.active_tool;
        if !matches!(
            tool,
            EditTool::PointsUpdateSelectVertices | EditTool::PointsDeleteRange
        ) {
            return Err(AppError::InvalidParameter(
                "Activate Update Select Vertices or Delete Range first.".to_string(),
            ));
        }
        let Some(picker) = self.edit.points_tool.path_picker.as_mut() else {
            return Err(AppError::InvalidParameter(
                "Pick Start vertex before picking End vertex.".to_string(),
            ));
        };
        if vertex_index >= picker.num_vertices {
            return Err(AppError::InvalidParameter(format!(
                "Vertex index {vertex_index} out of bounds for {} vertices.",
                picker.num_vertices
            )));
        }
        let indices = picker.lock_end(vertex_index);
        if tool == EditTool::PointsDeleteRange {
            self.points_delete_range_commit()?;
        } else {
            self.set_points_tool_prompt(format!(
                "Points › Update Select Vertices: {} vertex(es) locked (#{} → #{}). Enter Relative ΔZ and press Enter or click Apply.",
                indices.len(),
                indices.first().map(|i| i + 1).unwrap_or(0),
                indices.last().map(|i| i + 1).unwrap_or(0),
            ));
        }
        Ok(indices)
    }

    /// Clear the current Interactive Path Picking selection so the user can pick a new Start vertex.
    pub fn points_path_reset(&mut self) {
        self.edit.points_tool.path_picker = None;
        let name = points_tool_name(self.edit.active_tool);
        self.set_points_tool_prompt(format!(
            "{name}: Path cleared. Click Start vertex on a polyline in the active layer."
        ));
    }

    /// Apply `Points › Update Select Vertices` (**Relative `ΔZ` only**) to the locked vertex range
    /// in a single [`EditChangeSet`].
    ///
    /// Returns the number of updated vertices.
    pub fn points_update_select_vertices_apply(&mut self, delta_z: f64) -> Result<usize, AppError> {
        if self.edit.active_tool != EditTool::PointsUpdateSelectVertices {
            return Err(AppError::InvalidParameter(
                "Activate Points › Update Select Vertices first.".to_string(),
            ));
        }
        if !delta_z.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Relative ΔZ must be finite, got {delta_z}"
            )));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let Some(picker) = self.edit.points_tool.path_picker.clone() else {
            return Err(AppError::InvalidParameter(
                "Pick Start and End vertices first.".to_string(),
            ));
        };
        if !picker.is_locked() {
            return Err(AppError::InvalidParameter(
                "Click End vertex to lock the vertex range before applying ΔZ.".to_string(),
            ));
        }
        let indices = picker.resolved_indices();
        if indices.is_empty() {
            return Err(AppError::InvalidParameter(
                "Selected vertex range is empty.".to_string(),
            ));
        }

        let change = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let Some((index, before)) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, picker.entity_id)
            else {
                return Err(AppError::InvalidParameter(format!(
                    "Polyline #{} not found in active edit layer.",
                    picker.entity_id
                )));
            };
            let (poly, style, metadata) = match &before {
                EntitySnapshot::Polyline {
                    polyline,
                    style,
                    metadata,
                } => (polyline, style.clone(), metadata.clone()),
                _ => {
                    return Err(AppError::InvalidParameter(
                        "Target entity is not a polyline.".to_string(),
                    ))
                }
            };
            let updated = update_polyline_vertices_delta_z(poly, &indices, delta_z)
                .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
            let after = EntitySnapshot::Polyline {
                polyline: updated,
                style,
                metadata,
            };
            if after != before {
                Some(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: picker.entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                })
            } else {
                None
            }
        };

        let updated_count = indices.len();
        if let Some(ch) = change {
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!(
                    "Update Select Vertices ΔZ = {delta_z:+.3} m ({updated_count} vertex(es))"
                ),
                changes: vec![ch],
            })?;
        }

        self.edit.points_tool.update_select_delta_z = delta_z;
        self.edit.points_tool.path_picker = None;
        self.set_points_tool_prompt(format!(
            "Points › Update Select Vertices: Shifted {updated_count} vertex(es) by ΔZ = {delta_z:+.3} m. Click Start vertex for another range or Esc to exit."
        ));
        Ok(updated_count)
    }

    /// Delete a single polyline vertex OR standalone `Point` entity via `Points › Delete`.
    pub fn points_delete_target(
        &mut self,
        entity_kind: EditEntityKind,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<(), AppError> {
        match entity_kind {
            EditEntityKind::Polyline => self.points_delete_vertex(entity_id, vertex_index),
            EditEntityKind::Point => self.points_delete_point_entity(entity_id),
            EditEntityKind::Text => Err(AppError::InvalidParameter(
                "Points › Delete only supports polyline vertices and Point entities.".to_string(),
            )),
        }
    }

    /// Delete a standalone `Point` entity in the active edit layer in 1 [`EditChangeSet`].
    pub fn points_delete_point_entity(&mut self, entity_id: u64) -> Result<(), AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let capture = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, entity_id)
        };
        let Some((index, before)) = capture else {
            return Err(AppError::InvalidParameter(format!(
                "Point #{entity_id} not found in active edit layer."
            )));
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Delete Point #{entity_id}"),
            changes: vec![EntityChange {
                kind: EditEntityKind::Point,
                entity_id,
                index,
                before: Some(before),
                after: None,
            }],
        })?;
        self.set_points_tool_prompt(format!(
            "Points › Delete: Deleted Point #{entity_id}. Click another vertex or point, or Esc to exit."
        ));
        Ok(())
    }

    /// Delete a single vertex via `Points › Delete` (enforcing Minimum Vertex Guard §3.5).
    /// Commits 1 [`EditChangeSet`] on success; rejects cleanly without mutating data on guard failure.
    pub fn points_delete_vertex(
        &mut self,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<(), AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };

        let capture = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
        };
        let Some((index, before)) = capture else {
            return Err(AppError::InvalidParameter(format!(
                "Polyline #{entity_id} not found in active edit layer."
            )));
        };
        let (poly, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(
                    "Target entity is not a polyline.".to_string(),
                ))
            }
        };

        let updated = match delete_polyline_vertices(&poly, &[vertex_index]) {
            Ok(p) => p,
            Err(err) => return Err(self.map_delete_geom_error("Points › Delete", err)),
        };

        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Delete vertex #{}", vertex_index + 1),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }],
        })?;
        self.set_points_tool_prompt(format!(
            "Points › Delete: Deleted vertex #{} on polyline #{entity_id}. Click another vertex or Esc to exit.",
            vertex_index + 1
        ));
        Ok(())
    }

    /// Commit `Points › Delete Range` for the currently locked Interactive Path Picking range.
    /// Enforces Minimum Vertex Guard (§3.5) and writes 1 [`EditChangeSet`] on success.
    pub fn points_delete_range_commit(&mut self) -> Result<usize, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let Some(picker) = self.edit.points_tool.path_picker.clone() else {
            return Err(AppError::InvalidParameter(
                "Pick Start and End vertices first.".to_string(),
            ));
        };
        let indices = picker.resolved_indices();
        if indices.is_empty() {
            return Err(AppError::InvalidParameter(
                "Selected vertex range is empty.".to_string(),
            ));
        }

        let capture = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, picker.entity_id)
        };
        let Some((index, before)) = capture else {
            return Err(AppError::InvalidParameter(format!(
                "Polyline #{} not found in active edit layer.",
                picker.entity_id
            )));
        };
        let (poly, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(
                    "Target entity is not a polyline.".to_string(),
                ))
            }
        };

        let updated = match delete_polyline_vertices(&poly, &indices) {
            Ok(p) => p,
            Err(err) => {
                self.edit.points_tool.path_picker = None;
                return Err(self.map_delete_geom_error("Points › Delete Range", err));
            }
        };

        let deleted_count = indices.len();
        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Delete Range ({deleted_count} vertex(es))"),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: picker.entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }],
        })?;
        self.edit.points_tool.path_picker = None;
        self.set_points_tool_prompt(format!(
            "Points › Delete Range: Deleted {deleted_count} vertex(es) on polyline #{}. Click Start vertex for another range or Esc to exit.",
            picker.entity_id
        ));
        Ok(deleted_count)
    }

    fn bind_delete_by_number_entity(&mut self, entity_id: u64) -> Result<usize, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let n = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
            else {
                return Err(AppError::InvalidParameter(format!(
                    "Polyline #{entity_id} not found in active edit layer."
                )));
            };
            polyline.vertices.len()
        };
        self.edit.points_tool.delete_by_number_entity_id = Some(entity_id);
        self.edit.points_tool.delete_by_number_start_text.clear();
        self.edit.points_tool.delete_by_number_end_text.clear();
        self.edit.points_tool.delete_by_number_error = None;
        Ok(n)
    }

    /// Bind 1 polyline in the active layer for `Points › Delete By Number` (displaying 1-based
    /// vertex IDs `1..=N` in the viewport). Returns `N`.
    pub fn points_delete_by_number_select_entity(
        &mut self,
        entity_id: u64,
    ) -> Result<usize, AppError> {
        let n = self.bind_delete_by_number_entity(entity_id)?;
        self.set_points_tool_prompt(format!(
            "Points › Delete By Number: Polyline #{entity_id} ({n} vertices, 1..={n}). Enter Start/End Vertex (blank = 1 / {n}) and click OK."
        ));
        Ok(n)
    }

    /// Execute `Points › Delete By Number` with 1-based inclusive `[start_text..=end_text]`.
    /// Empty `start_text` defaults to `1`; empty `end_text` defaults to `N`.
    /// Enforces `1 <= start <= end <= N` and Minimum Vertex Guard (§3.5).
    ///
    /// Returns the number of deleted vertices.
    pub fn points_delete_by_number_apply(
        &mut self,
        start_text: &str,
        end_text: &str,
    ) -> Result<usize, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let Some(entity_id) = self.edit.points_tool.delete_by_number_entity_id else {
            let msg = "Points › Delete By Number: Select 1 polyline in the active layer first."
                .to_string();
            self.edit.points_tool.delete_by_number_error = Some(msg.clone());
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        };

        let capture = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
        };
        let Some((index, before)) = capture else {
            let msg = format!("Polyline #{entity_id} not found in active edit layer.");
            self.edit.points_tool.delete_by_number_error = Some(msg.clone());
            return Err(AppError::InvalidParameter(msg));
        };
        let (poly, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(
                    "Target entity is not a polyline.".to_string(),
                ))
            }
        };

        let n = poly.vertices.len();
        let start_1based: usize = if start_text.trim().is_empty() {
            1
        } else {
            match start_text.trim().parse::<usize>() {
                Ok(v) => v,
                Err(_) => {
                    let msg = format!(
                        "Invalid Start Vertex '{}': enter an integer in 1..={n} or leave blank for 1.",
                        start_text.trim()
                    );
                    self.edit.points_tool.delete_by_number_error = Some(msg.clone());
                    self.status_message = msg.clone();
                    self.feedback.push(FeedbackLevel::Warn, msg.clone());
                    return Err(AppError::InvalidParameter(msg));
                }
            }
        };
        let end_1based: usize = if end_text.trim().is_empty() {
            n
        } else {
            match end_text.trim().parse::<usize>() {
                Ok(v) => v,
                Err(_) => {
                    let msg = format!(
                        "Invalid End Vertex '{}': enter an integer in 1..={n} or leave blank for {n}.",
                        end_text.trim()
                    );
                    self.edit.points_tool.delete_by_number_error = Some(msg.clone());
                    self.status_message = msg.clone();
                    self.feedback.push(FeedbackLevel::Warn, msg.clone());
                    return Err(AppError::InvalidParameter(msg));
                }
            }
        };

        if start_1based < 1 || end_1based > n || start_1based > end_1based {
            let msg = format!(
                "Invalid vertex range {start_1based}..={end_1based}: must satisfy 1 <= Start <= End <= {n}."
            );
            self.edit.points_tool.delete_by_number_error = Some(msg.clone());
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        }

        let indices: Vec<usize> = ((start_1based - 1)..=(end_1based - 1)).collect();
        let updated = match delete_polyline_vertices(&poly, &indices) {
            Ok(p) => p,
            Err(err) => {
                let app_err = self.map_delete_geom_error("Points › Delete By Number", err);
                self.edit.points_tool.delete_by_number_error = Some(app_err.to_string());
                return Err(app_err);
            }
        };

        let deleted_count = indices.len();
        let remaining = updated.vertices.len();
        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!(
                "Delete By Number #{start_1based}..=#{end_1based} ({deleted_count} vertex(es))"
            ),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }],
        })?;
        self.edit.points_tool.delete_by_number_start_text.clear();
        self.edit.points_tool.delete_by_number_end_text.clear();
        self.edit.points_tool.delete_by_number_error = None;
        self.set_points_tool_prompt(format!(
            "Points › Delete By Number: Deleted vertices #{start_1based}..=#{end_1based} ({deleted_count} removed, {remaining} remaining)."
        ));
        Ok(deleted_count)
    }

    // -------------------------------------------------------------------------
    // Slice P4 Workflows: Reverse, Reorder, and Filter Vertices
    // -------------------------------------------------------------------------

    /// Reverse vertex order (`v[0..n]` → `v[n-1..0]`) on the given polyline `entity_ids`
    /// in the active edit layer as a single atomic [`EditChangeSet`].
    ///
    /// Returns the number of modified polylines.
    pub fn points_reverse_entities(&mut self, entity_ids: &[u64]) -> Result<usize, AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        if entity_ids.is_empty() {
            let msg =
                "Points › Reverse: Select or click at least one polyline in the active layer."
                    .to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        }

        let mut unique_ids = Vec::with_capacity(entity_ids.len());
        for &eid in entity_ids {
            if !unique_ids.contains(&eid) {
                unique_ids.push(eid);
            }
        }

        let changes = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            let mut changes = Vec::with_capacity(unique_ids.len());
            for eid in unique_ids {
                let Some((index, before)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                else {
                    return Err(AppError::InvalidParameter(format!(
                        "Polyline #{eid} not found in active edit layer."
                    )));
                };
                let (poly, style, metadata) = match &before {
                    EntitySnapshot::Polyline {
                        polyline,
                        style,
                        metadata,
                    } => (polyline, style.clone(), metadata.clone()),
                    _ => continue,
                };
                let reversed = reverse_polyline(poly);
                let after = EntitySnapshot::Polyline {
                    polyline: reversed,
                    style,
                    metadata,
                };
                if after != before {
                    changes.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id: eid,
                        index,
                        before: Some(before),
                        after: Some(after),
                    });
                }
            }
            changes
        };

        let modified_count = changes.len();
        if modified_count > 0 {
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!("Reverse vertices ({modified_count} element(s))"),
                changes,
            })?;
        }

        let msg = if modified_count > 0 {
            format!("Points › Reverse: Reversed vertex order on {modified_count} element(s).")
        } else {
            "Points › Reverse: Vertex order unchanged (palindromic or single-vertex element)."
                .to_string()
        };
        self.set_points_tool_prompt(msg);
        Ok(modified_count)
    }

    /// Reverse vertex order on all currently selected polylines in the active edit layer
    /// in a single [`EditChangeSet`].
    pub fn points_reverse_selected(&mut self) -> Result<usize, AppError> {
        let selected = self.active_layer_selected_polyline_ids();
        self.points_reverse_entities(&selected)
    }

    /// Reverse vertex order on a single polyline `entity_id` in the active edit layer
    /// in a single [`EditChangeSet`].
    pub fn points_reverse_entity(&mut self, entity_id: u64) -> Result<usize, AppError> {
        self.points_reverse_entities(&[entity_id])
    }

    /// Pick the new Start vertex for `Points › Reorder` on `entity_id`.
    ///
    /// Rejects elements with `<= 2` vertices without modifying data or pushing an `EditChangeSet`.
    pub fn points_reorder_pick_start(
        &mut self,
        entity_id: u64,
        start_vertex: usize,
    ) -> Result<(), AppError> {
        if self.edit.active_tool != EditTool::PointsReorder {
            return Err(AppError::InvalidParameter(
                "Activate Points › Reorder first.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };

        let (num_vertices, closed) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
            else {
                return Err(AppError::InvalidParameter(format!(
                    "Polyline #{entity_id} not found in active edit layer."
                )));
            };
            let n = polyline.vertices.len();
            if n <= 2 {
                let msg = format!(
                    "Points › Reorder rejected: polyline #{entity_id} has only {n} vertex(es) (requires > 2 vertices)."
                );
                self.status_message = msg.clone();
                self.last_error = Some(msg.clone());
                self.feedback.push(FeedbackLevel::Warn, msg.clone());
                return Err(AppError::InvalidParameter(msg));
            }
            if start_vertex >= n {
                return Err(AppError::InvalidParameter(format!(
                    "Start vertex index {start_vertex} out of bounds for polyline #{entity_id} ({n} vertices)."
                )));
            }
            (n, polyline.closed)
        };

        let state = PointsReorderState {
            entity_id,
            num_vertices,
            closed,
            start_vertex,
            preview_next_vertex: None,
        };
        let (fwd, bwd) = state.adjacent_neighbors();
        self.edit.points_tool.reorder_state = Some(state);
        self.set_points_tool_prompt(format!(
            "Points › Reorder: Start vertex #{} set on polyline #{entity_id}. Move cursor toward adjacent vertex #{} or #{} and click to confirm.",
            start_vertex + 1,
            fwd + 1,
            bwd + 1,
        ));
        Ok(())
    }

    /// Update the hovered adjacent neighbor for `Points › Reorder` direction preview.
    /// Returns `true` if `candidate_vertex` is adjacent to `start_vertex` and updated the preview.
    pub fn points_reorder_update_hover_neighbor(&mut self, candidate_vertex: usize) -> bool {
        let Some(rs) = self.edit.points_tool.reorder_state.as_mut() else {
            return false;
        };
        if !rs.is_adjacent(candidate_vertex) {
            return false;
        }
        if rs.preview_next_vertex == Some(candidate_vertex) {
            return false;
        }
        rs.preview_next_vertex = Some(candidate_vertex);
        true
    }

    /// Choose the closer of the two adjacent vertices in screen space for `Points › Reorder` preview.
    fn nearest_reorder_neighbor_at_screen(
        &self,
        rs: &PointsReorderState,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<usize> {
        let active_id = self.edit.active_layer_id.as_deref()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())?;
        let (_, EntitySnapshot::Polyline { polyline, .. }) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, rs.entity_id)?
        else {
            return None;
        };
        let aspect = (viewport_w / viewport_h.max(1.0)).max(1e-4);
        let vp = self.camera.view_proj_reverse_z_f64(aspect).ok()?;

        let (fwd, bwd) = rs.adjacent_neighbors();
        let mut best: Option<(usize, f64)> = None;
        for cand in [fwd, bwd] {
            let Some(&v) = polyline.vertices.get(cand) else {
                continue;
            };
            let Some((px, py)) =
                project_world_to_screen(&self.camera, vp, v, viewport_w, viewport_h)
            else {
                continue;
            };
            let d = (px - screen_x).hypot(py - screen_y);
            if best.is_none_or(|b| d < b.1) {
                best = Some((cand, d));
            }
        }
        best.map(|(vi, _)| vi)
    }

    /// Update `Points › Reorder` direction preview from screen-space pointer hover.
    pub fn points_reorder_update_hover_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> bool {
        let Some(rs) = self.edit.points_tool.reorder_state.clone() else {
            return false;
        };
        let Some(cand) = self
            .nearest_reorder_neighbor_at_screen(&rs, screen_x, screen_y, viewport_w, viewport_h)
        else {
            return false;
        };
        self.points_reorder_update_hover_neighbor(cand)
    }

    /// Confirm `Points › Reorder` using adjacent `next_vertex` and commit 1 [`EditChangeSet`].
    pub fn points_reorder_confirm_next(&mut self, next_vertex: usize) -> Result<(), AppError> {
        if self.edit.active_tool != EditTool::PointsReorder {
            return Err(AppError::InvalidParameter(
                "Activate Points › Reorder first.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let Some(rs) = self.edit.points_tool.reorder_state.clone() else {
            return Err(AppError::InvalidParameter(
                "Pick Start vertex before confirming Next vertex.".to_string(),
            ));
        };

        let capture = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, rs.entity_id)
        };
        let Some((index, before)) = capture else {
            return Err(AppError::InvalidParameter(format!(
                "Polyline #{} not found in active edit layer.",
                rs.entity_id
            )));
        };
        let (poly, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(
                    "Target entity is not a polyline.".to_string(),
                ))
            }
        };

        let reordered = match reorder_polyline(&poly, rs.start_vertex, next_vertex) {
            Ok(p) => p,
            Err(err) => {
                let msg = format!("Points › Reorder rejected: {err}");
                self.status_message = msg.clone();
                self.last_error = Some(msg.clone());
                self.feedback.push(FeedbackLevel::Warn, msg.clone());
                return Err(AppError::InvalidParameter(msg));
            }
        };

        let after = EntitySnapshot::Polyline {
            polyline: reordered,
            style,
            metadata,
        };
        if after != before {
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!(
                    "Reorder vertices (#{} → #{})",
                    rs.start_vertex + 1,
                    next_vertex + 1
                ),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: rs.entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                }],
            })?;
        }

        self.edit.points_tool.reorder_state = None;
        self.set_points_tool_prompt(format!(
            "Points › Reorder: Reordered polyline #{} starting at #{} → #{}. Click another Start vertex or Esc to exit.",
            rs.entity_id,
            rs.start_vertex + 1,
            next_vertex + 1,
        ));
        Ok(())
    }

    /// Clear the active `Points › Reorder` Start vertex so the user can pick a new one.
    pub fn points_reorder_reset(&mut self) {
        self.edit.points_tool.reorder_state = None;
        self.set_points_tool_prompt(
            "Points › Reorder: Reset. Click the new Start vertex on a polyline (> 2 vertices) in the active layer.",
        );
    }

    /// Compute the live preview of `Points › Filter` (`Filter Vertices` window & red viewport markers)
    /// for all selected polylines in the active edit layer under `method` and `tolerance`.
    pub fn points_filter_preview_with(
        &self,
        method: VertexFilterMethod,
        tolerance: f64,
    ) -> PointsFilterPreview {
        let mut preview = PointsFilterPreview::default();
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
        let selected_ids = self.active_layer_selected_polyline_ids();
        if selected_ids.is_empty() {
            return preview;
        }
        if !tolerance.is_finite() || tolerance <= 0.0 {
            preview.warning = Some(format!(
                "Tolerance must be finite and > 0.0 (got {tolerance})."
            ));
            return preview;
        }

        for eid in selected_ids {
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
            else {
                continue;
            };
            let n = polyline.vertices.len();
            preview.total_vertices += n;

            match identify_filtered_vertex_indices(&polyline, method, tolerance) {
                Ok(indices) => {
                    let remove_n = indices.len();
                    let remaining = n.saturating_sub(remove_n);
                    let minimum = min_vertices_for_polyline(polyline.closed);
                    if remaining < minimum {
                        preview.would_violate_guard = true;
                        if preview.warning.is_none() {
                            let kind = if polyline.closed {
                                "Closed polygon"
                            } else {
                                "Open string"
                            };
                            preview.warning = Some(format!(
                                "Minimum Vertex Guard: {kind} #{eid} would have {remaining} vertex(es) (min {minimum}); Apply will be rejected."
                            ));
                        }
                    }
                    preview.remove_count += remove_n;
                    if !indices.is_empty() {
                        preview.per_entity_indices.push((eid, indices));
                    }
                }
                Err(err) => {
                    if preview.warning.is_none() {
                        preview.warning = Some(err.to_string());
                    }
                }
            }
        }
        preview
    }

    /// Compute the live preview using the current `PointsToolState` `filter_method` and `filter_tolerance`.
    pub fn points_filter_preview(&self) -> PointsFilterPreview {
        self.points_filter_preview_with(
            self.edit.points_tool.filter_method,
            self.edit.points_tool.filter_tolerance,
        )
    }

    /// Apply `Points › Filter` (`Filter Vertices`) to all selected polylines in the active edit layer
    /// as a single atomic [`EditChangeSet`].
    ///
    /// Preserves open-string endpoints and enforces the Minimum Vertex Guard (`< 2` open / `< 3` closed).
    /// Returns the total number of removed vertices.
    pub fn points_filter_apply(
        &mut self,
        method: VertexFilterMethod,
        tolerance: f64,
    ) -> Result<usize, AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        self.edit.points_tool.filter_method = method;
        self.edit.points_tool.filter_tolerance = tolerance;
        self.edit.points_tool.filter_error = None;

        if !tolerance.is_finite() || tolerance <= 0.0 {
            let msg = format!(
                "Points › Filter rejected: Tolerance must be finite and > 0.0 (got {tolerance})."
            );
            self.edit.points_tool.filter_error = Some(msg.clone());
            self.status_message = msg.clone();
            self.last_error = Some(msg.clone());
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        }

        let selected_ids = self.active_layer_selected_polyline_ids();
        if selected_ids.is_empty() {
            let msg = "Points › Filter: Select at least one polyline in the active layer first."
                .to_string();
            self.edit.points_tool.filter_error = Some(msg.clone());
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        }

        // Capture all targets first so a rejection on any element leaves zero mutations.
        let targets: Vec<(u64, usize, EntitySnapshot)> = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut list = Vec::with_capacity(selected_ids.len());
            for eid in selected_ids {
                if let Some((index, before)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    list.push((eid, index, before));
                }
            }
            list
        };

        let mut changes = Vec::with_capacity(targets.len());
        let mut total_removed = 0usize;
        for (eid, index, before) in targets {
            let (poly, style, metadata) = match &before {
                EntitySnapshot::Polyline {
                    polyline,
                    style,
                    metadata,
                } => (polyline, style.clone(), metadata.clone()),
                _ => continue,
            };
            let (filtered, removed) = match filter_polyline_vertices(poly, method, tolerance) {
                Ok(res) => res,
                Err(err) => {
                    let app_err = self.map_delete_geom_error("Points › Filter", err);
                    self.edit.points_tool.filter_error = Some(app_err.to_string());
                    return Err(app_err);
                }
            };
            total_removed += removed;
            if removed > 0 {
                let after = EntitySnapshot::Polyline {
                    polyline: filtered,
                    style,
                    metadata,
                };
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: eid,
                    index,
                    before: Some(before),
                    after: Some(after),
                });
            }
        }

        let modified_count = changes.len();
        if !changes.is_empty() {
            let method_lbl = vertex_filter_method_label(method);
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!(
                    "Filter Vertices ({method_lbl}, tol={tolerance:.4} m, -{total_removed} vertex(es))"
                ),
                changes,
            })?;
        }

        let method_lbl = vertex_filter_method_label(method);
        self.set_points_tool_prompt(format!(
            "Points › Filter ({method_lbl}, tol={tolerance:.4} m): Removed {total_removed} vertex(es) across {modified_count} element(s)."
        ));
        Ok(total_removed)
    }

    // -------------------------------------------------------------------------
    // Viewport Screen-Space Drivers (Click + Silent Hover Preview)
    // -------------------------------------------------------------------------

    /// Handle a left-click (or `S`/`E` snap pick) in the 3D viewport while a `Points` tool is active.
    /// Returns `Ok(true)` if a vertex/segment/element was picked or a changeset was committed.
    pub fn points_tool_click_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        snap_mode: SnapQueryMode,
    ) -> Result<bool, AppError> {
        let tool = self.edit.active_tool;
        if !tool.is_points_tool() {
            return Ok(false);
        }

        match tool {
            EditTool::PointsEditZ => {
                let Some((kind, eid, v_idx, _)) = self
                    .points_pick_vertex_or_point_with_segment_fallback(
                        screen_x, screen_y, viewport_w, viewport_h,
                    )
                else {
                    self.status_message =
                        "No vertex, point, or segment found at click in active layer.".to_string();
                    return Ok(false);
                };
                self.points_edit_z_select_target(kind, eid, v_idx)?;
                Ok(true)
            }
            EditTool::PointsMove | EditTool::PointsMoveAll => {
                if self.edit.points_tool.move_targets.is_empty() {
                    let Some((kind, eid, v_idx, _)) = self
                        .points_pick_vertex_or_point_with_segment_fallback(
                            screen_x, screen_y, viewport_w, viewport_h,
                        )
                    else {
                        self.status_message =
                            "No vertex, point, or segment found at click in active layer."
                                .to_string();
                        return Ok(false);
                    };
                    self.points_move_select_target(kind, eid, v_idx)?;
                    Ok(true)
                } else {
                    let Some(picked) = self.resolve_analyse_pick_screen_f64(
                        screen_x, screen_y, viewport_w, viewport_h, snap_mode,
                    )?
                    else {
                        return Ok(false);
                    };
                    self.points_move_commit_to_point(picked.position)?;
                    Ok(true)
                }
            }
            EditTool::PointsInsert | EditTool::PointsInsertAll => {
                if self.edit.points_tool.insert_targets.is_empty() {
                    let Some((eid, seg_idx, _t, anchor)) = self
                        .points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                    else {
                        self.status_message =
                            "No polyline segment found at click in active layer.".to_string();
                        return Ok(false);
                    };
                    self.points_insert_select_segment(eid, seg_idx, anchor)?;
                    Ok(true)
                } else {
                    let Some(picked) = self.resolve_analyse_pick_screen_f64(
                        screen_x, screen_y, viewport_w, viewport_h, snap_mode,
                    )?
                    else {
                        return Ok(false);
                    };
                    self.points_insert_commit_at_point(picked.position)?;
                    Ok(true)
                }
            }
            EditTool::PointsDelete => {
                let Some((kind, eid, v_idx, _)) = self
                    .points_pick_vertex_or_point_with_segment_fallback(
                        screen_x, screen_y, viewport_w, viewport_h,
                    )
                else {
                    self.status_message =
                        "No vertex, point, or segment found at click in active layer.".to_string();
                    return Ok(false);
                };
                self.points_delete_target(kind, eid, v_idx)?;
                Ok(true)
            }
            EditTool::PointsUpdateSelectVertices | EditTool::PointsDeleteRange => {
                let active_unlocked_entity = self
                    .edit
                    .points_tool
                    .path_picker
                    .as_ref()
                    .filter(|p| !p.is_locked())
                    .map(|p| p.entity_id);
                if let Some(target_eid) = active_unlocked_entity {
                    let end_v = match self.points_pick_polyline_vertex_with_segment_fallback(
                        screen_x, screen_y, viewport_w, viewport_h,
                    ) {
                        Some((eid, v_idx, _)) if eid == target_eid => Some(v_idx),
                        _ => self.nearest_vertex_on_entity_at_screen(
                            target_eid, screen_x, screen_y, viewport_w, viewport_h,
                        ),
                    };
                    let Some(end_v) = end_v else {
                        return Ok(false);
                    };
                    self.points_path_pick_end(end_v)?;
                    Ok(true)
                } else {
                    let Some((eid, v_idx, _)) = self
                        .points_pick_polyline_vertex_with_segment_fallback(
                            screen_x, screen_y, viewport_w, viewport_h,
                        )
                    else {
                        self.status_message =
                            "No Start vertex or segment found at click in active layer."
                                .to_string();
                        return Ok(false);
                    };
                    self.points_path_pick_start(eid, v_idx)?;
                    Ok(true)
                }
            }
            EditTool::PointsDeleteByNumber => {
                let picked_eid = self
                    .points_pick_vertex_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                    .map(|(eid, _, _)| eid)
                    .or_else(|| {
                        self.points_pick_segment_at_screen(
                            screen_x, screen_y, viewport_w, viewport_h,
                        )
                        .map(|(eid, _, _, _)| eid)
                    });
                let Some(eid) = picked_eid else {
                    self.status_message = "No polyline found at click in active layer.".to_string();
                    return Ok(false);
                };
                self.points_delete_by_number_select_entity(eid)?;
                Ok(true)
            }
            EditTool::PointsReverse => {
                let picked_eid = self
                    .points_pick_vertex_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                    .map(|(eid, _, _)| eid)
                    .or_else(|| {
                        self.points_pick_segment_at_screen(
                            screen_x, screen_y, viewport_w, viewport_h,
                        )
                        .map(|(eid, _, _, _)| eid)
                    });
                let Some(eid) = picked_eid else {
                    self.status_message = "No polyline found at click in active layer.".to_string();
                    return Ok(false);
                };
                self.points_reverse_entity(eid)?;
                Ok(true)
            }
            EditTool::PointsReorder => {
                if let Some(rs) = self.edit.points_tool.reorder_state.clone() {
                    let next_v = match self.points_pick_polyline_vertex_with_segment_fallback(
                        screen_x, screen_y, viewport_w, viewport_h,
                    ) {
                        Some((eid, v_idx, _)) if eid == rs.entity_id && rs.is_adjacent(v_idx) => {
                            Some(v_idx)
                        }
                        _ => rs.preview_next_vertex.or_else(|| {
                            self.nearest_reorder_neighbor_at_screen(
                                &rs, screen_x, screen_y, viewport_w, viewport_h,
                            )
                        }),
                    };
                    let Some(next_v) = next_v else {
                        return Ok(false);
                    };
                    self.points_reorder_confirm_next(next_v)?;
                    Ok(true)
                } else {
                    let Some((eid, v_idx, _)) = self
                        .points_pick_polyline_vertex_with_segment_fallback(
                            screen_x, screen_y, viewport_w, viewport_h,
                        )
                    else {
                        self.status_message =
                            "No Start vertex or segment found at click in active layer."
                                .to_string();
                        return Ok(false);
                    };
                    self.points_reorder_pick_start(eid, v_idx)?;
                    Ok(true)
                }
            }
            _ => Ok(false),
        }
    }

    /// Update live preview during pointer hover (constrained placement OR Interactive Path Picking).
    pub fn points_tool_update_hover_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<(), AppError> {
        if !self.edit.active_tool.is_points_tool() {
            self.edit.points_tool.preview_point = None;
            return Ok(());
        }

        if self.edit.points_tool.is_path_tracking() {
            self.points_path_update_hover_screen_f64(screen_x, screen_y, viewport_w, viewport_h);
            return Ok(());
        }

        if self.edit.points_tool.is_reorder_tracking() {
            self.points_reorder_update_hover_screen_f64(screen_x, screen_y, viewport_w, viewport_h);
            return Ok(());
        }

        if !self.edit.points_tool.is_placing_point() {
            self.edit.points_tool.preview_point = None;
            return Ok(());
        }

        let raw_pos = if let Some(primary) = self
            .analyse
            .hover_preview
            .as_ref()
            .and_then(|h| h.primary.as_ref())
        {
            Some(primary.position)
        } else {
            let ray = self
                .camera
                .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
            intersect_ray_plane_z0(ray)?
        };

        if let Some(raw) = raw_pos {
            let resolved = self.resolve_point_with_drafting_constraints(
                self.edit.points_tool.reference_point,
                raw,
            )?;
            self.edit.points_tool.preview_point = Some(resolved);
        } else {
            self.edit.points_tool.preview_point = None;
        }
        Ok(())
    }
}
