//! Ribbon `Edit › Segments` Slice S2, S3 & S4 workflows (`Delete`, `Move`, `Move Centre`,
//! `Move Fixed`, `Intersect & Trim` + `Connect Intersected Segments`, `Grade`, `Uniform Grade`,
//! and `Rotate`).
//!
//! All spatial calculations remain `f64` and delegate geometric operations to
//! `havex_geom::edit_segments`. Every committed action produces exactly one [`EditChangeSet`]
//! scoped strictly to the active Hot `.hvxgrp` edit layer (`DEC-020`).

use havex_geom::{
    apply_grade_to_segment_range, apply_uniform_grade_to_segment_range,
    compute_segment_intersection_xy, delete_polyline_segment, intersect_and_trim_same_polyline,
    intersect_and_trim_two_polylines, intersect_ray_plane_z0, move_polyline_segment,
    rotate_polyline_segment, DeleteSegmentResult, GradeUnit, IntersectTrimResult, LocalFrame,
    Polyline3D, SegmentIntersectionPreview, SegmentMoveMode, TrimKeepSide, Vec3,
};

use super::analyse::SnapQueryMode;
use super::edit::{EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot};
use super::edit_points::VertexPathPickerState;
use super::edit_session::{project_world_to_screen, EditTool};
use super::{AppError, AppState, FeedbackLevel, InteractionMode};

const ROTATE_MIN_RADIUS_EPS: f64 = 1e-12;

/// Target segment captured by `Segments › Move*` or `Segments › Rotate`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentTarget {
    pub entity_id: u64,
    pub segment_index: usize,
    /// World `f64` point on the picked segment (used as displacement reference or rotate anchor).
    pub anchor_point: Vec3,
}

/// Interactive 3-step phase for `Segments › Rotate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SegmentRotatePhase {
    #[default]
    PickSegment,
    PickPivot,
    RotateDrag,
}

/// Interactive 3-step phase for `Segments › Intersect & Trim`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SegmentIntersectPhase {
    #[default]
    PickFirstSegment,
    PickSecondSegment,
    PreviewConfirm,
}

/// Picked segment with click parameter `t` (`0..=1`) indicating the kept side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentIntersectPick {
    pub entity_id: u64,
    pub segment_index: usize,
    /// Parameter along the picked segment (`0.0` at start vertex, `1.0` at end vertex).
    pub click_t: f64,
    /// World `f64` point on the picked segment where the user clicked.
    pub click_point: Vec3,
}

/// Live preview state for `Segments › Intersect & Trim` after both segments are picked.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentIntersectPreviewState {
    pub first: SegmentIntersectPick,
    pub second: SegmentIntersectPick,
    pub intersection: SegmentIntersectionPreview,
    pub keep1: TrimKeepSide,
    pub keep2: TrimKeepSide,
    /// `false` -> `Z1` (segment 1 elevation), `true` -> `Z2` (segment 2 elevation).
    pub use_z2: bool,
}

impl SegmentIntersectPreviewState {
    /// Active intersection point according to `use_z2` (`Z1` vs `Z2`).
    #[inline]
    pub fn active_point(&self) -> Vec3 {
        if self.use_z2 {
            self.intersection.point_z2
        } else {
            self.intersection.point_z1
        }
    }
}

/// Transient workflow state for Ribbon `Edit › Segments` tools.
#[derive(Debug, Clone)]
pub struct SegmentsToolState {
    /// Active picked segment for Move variants or Rotate.
    pub active_segment: Option<SegmentTarget>,
    /// Live preview destination point (after Global Drafting Constraints).
    pub preview_point: Option<Vec3>,
    /// 3-step phase for `Segments › Rotate`.
    pub rotate_phase: SegmentRotatePhase,
    /// Chosen rotation pivot (clicked point or segment midpoint via `Enter`).
    pub rotate_pivot: Option<Vec3>,
    /// Reference Grid North CW azimuth (radians) from `rotate_pivot` to the segment reference point.
    pub rotate_start_azimuth_rad: Option<f64>,
    /// Current clockwise rotation delta in degrees (synced with mouse drag and tool window input).
    pub rotate_angle_deg: f64,
    /// 3-step phase for `Segments › Intersect & Trim`.
    pub intersect_phase: SegmentIntersectPhase,
    /// First picked segment for `Segments › Intersect & Trim`.
    pub intersect_first: Option<SegmentIntersectPick>,
    /// Live preview state for `Segments › Intersect & Trim`.
    pub intersect_preview: Option<SegmentIntersectPreviewState>,
    /// Ribbon checkbox `Connect Intersected Segments` (persisted across tool switches).
    pub connect_intersected_segments: bool,
    /// Interactive segment path picker for `Segments › Grade` & `Segments › Uniform Grade`
    /// (reuses `VertexPathPickerState` over segment indices `0..segment_count`).
    pub grade_path_picker: Option<VertexPathPickerState>,
    /// `New Grade Value` input in `Grade Segments` tool window (persisted across picks).
    pub grade_value: f64,
    /// Grade unit dropdown (`%`, `1:n`, `Deg (°)`) in `Grade Segments` tool window.
    pub grade_unit: GradeUnit,
    /// Human-readable prompt describing the next step.
    pub step_prompt: String,
}

impl Default for SegmentsToolState {
    fn default() -> Self {
        Self {
            active_segment: None,
            preview_point: None,
            rotate_phase: SegmentRotatePhase::PickSegment,
            rotate_pivot: None,
            rotate_start_azimuth_rad: None,
            rotate_angle_deg: 0.0,
            intersect_phase: SegmentIntersectPhase::PickFirstSegment,
            intersect_first: None,
            intersect_preview: None,
            connect_intersected_segments: false,
            grade_path_picker: None,
            grade_value: 10.0,
            grade_unit: GradeUnit::Percent,
            step_prompt: String::new(),
        }
    }
}

impl SegmentsToolState {
    /// Clear transient workflow fields while preserving session preferences
    /// (`connect_intersected_segments`, `grade_value`, `grade_unit`).
    pub fn reset_workflow(&mut self) {
        self.active_segment = None;
        self.preview_point = None;
        self.rotate_phase = SegmentRotatePhase::PickSegment;
        self.rotate_pivot = None;
        self.rotate_start_azimuth_rad = None;
        self.rotate_angle_deg = 0.0;
        self.intersect_phase = SegmentIntersectPhase::PickFirstSegment;
        self.intersect_first = None;
        self.intersect_preview = None;
        self.grade_path_picker = None;
        self.step_prompt.clear();
    }

    /// Returns `true` when `Segments › Grade` / `Uniform Grade` is actively tracking mouse
    /// motion between the picked Start segment and the End segment.
    #[inline]
    pub fn is_grade_path_tracking(&self) -> bool {
        self.grade_path_picker
            .as_ref()
            .is_some_and(|p| !p.is_locked())
    }

    /// Returns `true` when the active Segments tool is placing/moving a point and accepts
    /// snap `S`/`E`, fallback `Z = 0.0`, and Global Drafting Constraints (`Ctrl+D`/`A`/`F`).
    #[inline]
    pub fn is_placing_point(&self, tool: EditTool) -> bool {
        match tool {
            EditTool::SegmentsMove | EditTool::SegmentsMoveCentre | EditTool::SegmentsMoveFixed => {
                self.active_segment.is_some()
            }
            EditTool::SegmentsRotate => matches!(
                self.rotate_phase,
                SegmentRotatePhase::PickPivot | SegmentRotatePhase::RotateDrag
            ),
            _ => false,
        }
    }
}

/// Convert a segment-index [`VertexPathPickerState`] (operating on `0..poly.segment_count()`)
/// into the ordered inclusive vertex indices along the picked segment range.
///
/// - Forward traversal (`direction >= 0`, including single segment `start == end`):
///   `[seg_0, seg_1, ..., seg_k, (seg_k + 1) % n]`.
/// - Backward traversal (`direction < 0`):
///   `[(seg_0 + 1) % n, seg_0, seg_1, ..., seg_k]`.
pub fn resolve_segment_path_vertex_indices(
    poly: &Polyline3D,
    picker: &VertexPathPickerState,
) -> Vec<usize> {
    let n = poly.vertices.len();
    if n < 2 {
        return Vec::new();
    }
    let segments = picker.resolved_indices();
    let Some(&first) = segments.first() else {
        return Vec::new();
    };
    let Some(&last) = segments.last() else {
        return Vec::new();
    };
    if picker.direction < 0 {
        std::iter::once((first + 1) % n)
            .chain(segments.iter().copied())
            .collect()
    } else {
        segments
            .iter()
            .copied()
            .chain(std::iter::once((last + 1) % n))
            .collect()
    }
}

fn grade_unit_short_label(unit: GradeUnit) -> &'static str {
    match unit {
        GradeUnit::Percent => "%",
        GradeUnit::RatioOneToN => "1:n",
        GradeUnit::Degrees => "°",
    }
}

fn segments_tool_name(tool: EditTool) -> &'static str {
    match tool {
        EditTool::SegmentsDelete => "Segments › Delete",
        EditTool::SegmentsMove => "Segments › Move",
        EditTool::SegmentsMoveCentre => "Segments › Move Centre",
        EditTool::SegmentsMoveFixed => "Segments › Move Fixed",
        EditTool::SegmentsIntersectTrim => "Segments › Intersect & Trim",
        EditTool::SegmentsGrade => "Segments › Grade",
        EditTool::SegmentsUniformGrade => "Segments › Uniform Grade",
        EditTool::SegmentsRotate => "Segments › Rotate",
        _ => "Segments",
    }
}

/// Determine which side of a segment to keep based on the click parameter `click_t` (`0..=1`)
/// relative to the XY intersection parameter `intersection_t`.
fn determine_trim_keep_side(click_t: f64, intersection_t: f64) -> TrimKeepSide {
    if intersection_t <= 0.0 {
        TrimKeepSide::KeepEnd
    } else if intersection_t >= 1.0 || click_t <= intersection_t {
        TrimKeepSide::KeepStart
    } else {
        TrimKeepSide::KeepEnd
    }
}

fn segment_move_mode_for_tool(tool: EditTool) -> Option<SegmentMoveMode> {
    match tool {
        EditTool::SegmentsMove => Some(SegmentMoveMode::Free),
        EditTool::SegmentsMoveCentre => Some(SegmentMoveMode::CentrePerpendicular),
        EditTool::SegmentsMoveFixed => Some(SegmentMoveMode::FixedAdjacentBearings),
        _ => None,
    }
}

/// Grid North clockwise azimuth in radians (`0 = +Y North`, `+π/2 = +X East`) from `origin` to `pt`.
fn grid_azimuth_cw_rad(origin: Vec3, pt: Vec3) -> Option<f64> {
    let local = LocalFrame::new(origin).to_local(pt);
    if local.x.hypot(local.y) <= ROTATE_MIN_RADIUS_EPS {
        return None;
    }
    Some(local.x.atan2(local.y))
}

/// Normalize signed angle difference in radians into `(-π, π]`.
fn normalize_signed_rad(rad: f64) -> f64 {
    let two_pi = std::f64::consts::TAU;
    let mut a = (rad + std::f64::consts::PI).rem_euclid(two_pi) - std::f64::consts::PI;
    if a <= -std::f64::consts::PI {
        a += two_pi;
    }
    a
}

impl AppState {
    // -------------------------------------------------------------------------
    // Segments Tool Lifecycle
    // -------------------------------------------------------------------------

    /// Activate a Ribbon `Edit › Segments` S2 tool inside an active edit session.
    pub fn activate_segments_tool(&mut self, tool: EditTool) -> Result<(), AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "Start an edit session on a Hot .hvxgrp layer first.".to_string(),
            ));
        }
        if !tool.is_segments_tool() {
            return Err(AppError::InvalidParameter(format!(
                "{:?} is not a Segments tool.",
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
            EditTool::SegmentsDelete => {
                "Segments › Delete: Click a segment in the active layer to delete (polygon opens, open string splits; Esc to exit)."
            }
            EditTool::SegmentsMove => {
                "Segments › Move: Click a segment in the active layer to move (Esc to exit)."
            }
            EditTool::SegmentsMoveCentre => {
                "Segments › Move Centre: Click a segment in the active layer to offset perpendicularly (Esc to exit)."
            }
            EditTool::SegmentsMoveFixed => {
                "Segments › Move Fixed: Click a segment in the active layer to move while preserving adjacent bearings (Esc to exit)."
            }
            EditTool::SegmentsIntersectTrim => {
                "Segments › Intersect & Trim (1/3): Click segment 1 on the side to keep (Esc to exit)."
            }
            EditTool::SegmentsGrade => {
                "Segments › Grade (1/3): Click start segment (green) in the active layer (Esc to exit)."
            }
            EditTool::SegmentsUniformGrade => {
                "Segments › Uniform Grade (1/2): Click start segment (green) in the active layer (Esc to exit)."
            }
            EditTool::SegmentsRotate => {
                "Segments › Rotate (1/3): Click a segment in the active layer to rotate (Esc to exit)."
            }
            _ => "",
        };
        self.set_segments_tool_prompt(prompt);
        Ok(())
    }

    /// Cancel/exit the active `Edit › Segments` tool without modifying layer data.
    pub fn cancel_segments_tool(&mut self) {
        if !self.edit.active_tool.is_segments_tool() {
            return;
        }
        let name = segments_tool_name(self.edit.active_tool);
        self.edit.active_tool = EditTool::None;
        self.edit.segments_tool.reset_workflow();
        self.edit.drafting_constraints.reset();
        if self.interaction_mode == InteractionMode::EditTool {
            self.interaction_mode = InteractionMode::Navigate;
        }
        self.analyse.clear_hover();
        let msg = format!("{name}: exited.");
        self.status_message = msg.clone();
        self.feedback.push(FeedbackLevel::Info, msg);
    }

    fn set_segments_tool_prompt(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.edit.segments_tool.step_prompt = s.clone();
        self.status_message = s.clone();
        self.feedback.push(FeedbackLevel::Info, s);
    }

    fn capture_active_layer_polyline(
        &self,
        entity_id: u64,
    ) -> Result<(String, usize, EntitySnapshot), AppError> {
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
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
        let Some((index, snapshot)) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
        else {
            return Err(AppError::InvalidParameter(format!(
                "Polyline #{entity_id} not found in active edit layer."
            )));
        };
        Ok((active_id, index, snapshot))
    }

    /// Resolve a screen-space target point using snap (`Auto` / `ForceVertex` / `ForceSegment`)
    /// with fallback to horizontal plane `Z = 0.0` in empty space.
    fn resolve_segments_raw_target_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        snap_mode: SnapQueryMode,
    ) -> Result<Option<Vec3>, AppError> {
        if let Some(picked) = self.resolve_analyse_pick_screen_f64(
            screen_x, screen_y, viewport_w, viewport_h, snap_mode,
        )? {
            return Ok(Some(picked.position));
        }
        let ray = self
            .camera
            .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
        Ok(intersect_ray_plane_z0(ray)?)
    }

    /// Apply Global Drafting Constraints to a segment move target.
    ///
    /// For `CentrePerpendicular` and `FixedAdjacentBearings`, when `Ctrl+D` (`lock_distance_2d`)
    /// is locked without `Ctrl+A` (`lock_azimuth_deg`), the locked distance is applied directly
    /// along the perpendicular normal direction (signed by the cursor side), matching §4 2b.
    fn resolve_segment_move_target(
        &self,
        poly: &Polyline3D,
        segment_index: usize,
        mode: SegmentMoveMode,
        reference: Vec3,
        raw_target: Vec3,
    ) -> Result<Vec3, AppError> {
        let constraints = &self.edit.drafting_constraints.constraints;
        if matches!(
            mode,
            SegmentMoveMode::CentrePerpendicular | SegmentMoveMode::FixedAdjacentBearings
        ) && constraints.lock_distance_2d.is_some()
            && constraints.lock_azimuth_deg.is_none()
        {
            let locked_d = constraints.lock_distance_2d.unwrap_or(0.0);
            let n = poly.vertices.len();
            if segment_index < poly.segment_count() {
                let a = poly.vertices[segment_index];
                let b = poly.vertices[(segment_index + 1) % n];
                let seg_vec = LocalFrame::new(a).to_local(b);
                let seg_len = seg_vec.x.hypot(seg_vec.y);
                if seg_len > 1e-12 {
                    let nx = -seg_vec.y / seg_len;
                    let ny = seg_vec.x / seg_len;
                    let delta = LocalFrame::new(reference).to_local(raw_target);
                    let dot = delta.x * nx + delta.y * ny;
                    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
                    let z = constraints.lock_z.unwrap_or(raw_target.z);
                    return Ok(Vec3::new(
                        reference.x + nx * sign * locked_d,
                        reference.y + ny * sign * locked_d,
                        z,
                    ));
                }
            }
        }
        self.resolve_point_with_drafting_constraints(Some(reference), raw_target)
    }

    // -------------------------------------------------------------------------
    // 1. Segments › Delete
    // -------------------------------------------------------------------------

    /// Delete `segment_index` from polyline `entity_id` in the active edit layer as ONE atomic
    /// [`EditChangeSet`]:
    /// - Closed polygon -> opens into 1 open string (same vertex count).
    /// - Open string interior segment -> splits into 2 open strings (second gets a fresh
    ///   monotonic `entity_id` and copies style/color/string_id).
    /// - Open string end segment -> shortens end (rejected if `< 2` vertices remain).
    ///
    /// Returns the number of resulting polylines (`1` or `2`).
    pub fn segments_delete_at(
        &mut self,
        entity_id: u64,
        segment_index: usize,
    ) -> Result<usize, AppError> {
        let (active_id, index, before) = self.capture_active_layer_polyline(entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Entity #{entity_id} is not a polyline."
                )));
            }
        };

        let result = delete_polyline_segment(&polyline, segment_index).map_err(|e| {
            let msg = format!("Segments › Delete rejected: {e}");
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            self.status_message = msg;
            AppError::Geom(e)
        })?;

        let (label, changes, resulting_count) = match result {
            DeleteSegmentResult::OpenedSingle(opened) => {
                let change = EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(EntitySnapshot::Polyline {
                        polyline: opened,
                        style,
                        metadata,
                    }),
                };
                (
                    "Delete segment (open polygon)".to_string(),
                    vec![change],
                    1usize,
                )
            }
            DeleteSegmentResult::Shortened(shortened) => {
                let change = EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(EntitySnapshot::Polyline {
                        polyline: shortened,
                        style,
                        metadata,
                    }),
                };
                (
                    "Delete segment (shorten string)".to_string(),
                    vec![change],
                    1usize,
                )
            }
            DeleteSegmentResult::SplitTwo(left, right) => {
                let insert_index = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == active_id)
                    .and_then(|b| b.raw_data.as_ref())
                    .map(|raw| raw.strings.polylines.len())
                    .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
                let new_id = self.allocate_id_on_active_layer(&active_id)?;
                let modify_change = EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(EntitySnapshot::Polyline {
                        polyline: left,
                        style: style.clone(),
                        metadata: metadata.clone(),
                    }),
                };
                let insert_change = EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: new_id,
                    index: insert_index,
                    before: None,
                    after: Some(EntitySnapshot::Polyline {
                        polyline: right,
                        style,
                        metadata,
                    }),
                };
                (
                    "Delete segment (split string)".to_string(),
                    vec![modify_change, insert_change],
                    2usize,
                )
            }
        };

        self.apply_changeset_to_active_layer(EditChangeSet { label, changes })?;
        let prompt = if resulting_count == 2 {
            "Segments › Delete: Split open string into 2 strings. Click another segment or Esc to exit."
        } else {
            "Segments › Delete: Segment deleted. Click another segment or Esc to exit."
        };
        self.set_segments_tool_prompt(prompt);
        Ok(resulting_count)
    }

    // -------------------------------------------------------------------------
    // 2. Segments › Move / Move Centre / Move Fixed
    // -------------------------------------------------------------------------

    /// Select a segment in the active edit layer to move with `SegmentsMove`,
    /// `SegmentsMoveCentre`, or `SegmentsMoveFixed`.
    pub fn segments_move_select(
        &mut self,
        entity_id: u64,
        segment_index: usize,
        anchor_point: Vec3,
    ) -> Result<(), AppError> {
        let tool = self.edit.active_tool;
        if segment_move_mode_for_tool(tool).is_none() {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Move, Move Centre, or Move Fixed first.".to_string(),
            ));
        }
        if !anchor_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Anchor point must be finite.".to_string(),
            ));
        }
        let (_, _, snapshot) = self.capture_active_layer_polyline(entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{entity_id} is not a polyline."
            )));
        };
        if segment_index >= polyline.segment_count() {
            return Err(AppError::InvalidParameter(format!(
                "Segment index {segment_index} out of bounds for polyline #{entity_id}."
            )));
        }

        self.edit.segments_tool.active_segment = Some(SegmentTarget {
            entity_id,
            segment_index,
            anchor_point,
        });
        self.edit.segments_tool.preview_point = Some(anchor_point);
        self.edit.drafting_constraints.reset();

        let name = segments_tool_name(tool);
        self.set_segments_tool_prompt(format!(
            "{name} (segment #{}): Pick destination (S/E snap, Ctrl+D/A/F lock, Esc cancel).",
            segment_index + 1
        ));
        Ok(())
    }

    /// Compute the live preview polyline for an active `Segments › Move*` operation.
    pub fn segments_move_preview_polyline(&self) -> Option<Polyline3D> {
        let mode = segment_move_mode_for_tool(self.edit.active_tool)?;
        let seg = self.edit.segments_tool.active_segment?;
        let target = self.edit.segments_tool.preview_point?;
        let (_, _, snapshot) = self.capture_active_layer_polyline(seg.entity_id).ok()?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return None;
        };
        move_polyline_segment(&polyline, seg.segment_index, mode, seg.anchor_point, target).ok()
    }

    /// Commit the pending `Segments › Move*` to `raw_target` (applying Global Drafting Constraints)
    /// as ONE atomic [`EditChangeSet`].
    pub fn segments_move_commit_to_point(&mut self, raw_target: Vec3) -> Result<bool, AppError> {
        let tool = self.edit.active_tool;
        let Some(mode) = segment_move_mode_for_tool(tool) else {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Move, Move Centre, or Move Fixed first.".to_string(),
            ));
        };
        let Some(seg) = self.edit.segments_tool.active_segment else {
            return Err(AppError::InvalidParameter(
                "No segment selected to move.".to_string(),
            ));
        };
        let (_, index, before) = self.capture_active_layer_polyline(seg.entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Entity #{} is not a polyline.",
                    seg.entity_id
                )));
            }
        };

        let resolved = self.resolve_segment_move_target(
            &polyline,
            seg.segment_index,
            mode,
            seg.anchor_point,
            raw_target,
        )?;
        let updated = move_polyline_segment(
            &polyline,
            seg.segment_index,
            mode,
            seg.anchor_point,
            resolved,
        )?;
        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };

        let changed = after != before;
        if changed {
            let label = match mode {
                SegmentMoveMode::Free => "Move segment".to_string(),
                SegmentMoveMode::CentrePerpendicular => "Move segment (Centre)".to_string(),
                SegmentMoveMode::FixedAdjacentBearings => "Move segment (Fixed)".to_string(),
            };
            self.apply_changeset_to_active_layer(EditChangeSet {
                label,
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: seg.entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                }],
            })?;
        }

        self.edit.segments_tool.active_segment = None;
        self.edit.segments_tool.preview_point = None;
        self.edit.drafting_constraints.reset();

        let name = segments_tool_name(tool);
        self.set_segments_tool_prompt(format!(
            "{name}: Segment moved. Click another segment or Esc to exit."
        ));
        Ok(changed)
    }

    // -------------------------------------------------------------------------
    // 3. Segments › Rotate (3-step workflow)
    // -------------------------------------------------------------------------

    /// Step 1 of `Segments › Rotate`: pick the segment to rotate.
    pub fn segments_rotate_select_segment(
        &mut self,
        entity_id: u64,
        segment_index: usize,
        anchor_point: Vec3,
    ) -> Result<(), AppError> {
        if self.edit.active_tool != EditTool::SegmentsRotate {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Rotate first.".to_string(),
            ));
        }
        if !anchor_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Anchor point must be finite.".to_string(),
            ));
        }
        let (_, _, snapshot) = self.capture_active_layer_polyline(entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{entity_id} is not a polyline."
            )));
        };
        if segment_index >= polyline.segment_count() {
            return Err(AppError::InvalidParameter(format!(
                "Segment index {segment_index} out of bounds for polyline #{entity_id}."
            )));
        }

        self.edit.segments_tool.active_segment = Some(SegmentTarget {
            entity_id,
            segment_index,
            anchor_point,
        });
        self.edit.segments_tool.rotate_phase = SegmentRotatePhase::PickPivot;
        self.edit.segments_tool.rotate_pivot = None;
        self.edit.segments_tool.rotate_start_azimuth_rad = None;
        self.edit.segments_tool.rotate_angle_deg = 0.0;
        self.edit.segments_tool.preview_point = Some(anchor_point);
        self.edit.drafting_constraints.reset();

        self.set_segments_tool_prompt(format!(
            "Segments › Rotate (2/3, segment #{}): Click rotation pivot (S/E snap) or press Enter for segment midpoint.",
            segment_index + 1
        ));
        Ok(())
    }

    /// Step 2a of `Segments › Rotate`: set a custom rotation pivot (with Global Drafting Constraints).
    pub fn segments_rotate_set_pivot(&mut self, raw_pivot: Vec3) -> Result<Vec3, AppError> {
        if self.edit.active_tool != EditTool::SegmentsRotate {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Rotate first.".to_string(),
            ));
        }
        let Some(seg) = self.edit.segments_tool.active_segment else {
            return Err(AppError::InvalidParameter(
                "Select a segment before setting the rotation pivot.".to_string(),
            ));
        };
        let pivot =
            self.resolve_point_with_drafting_constraints(Some(seg.anchor_point), raw_pivot)?;
        self.finish_rotate_set_pivot(seg, pivot)?;
        Ok(pivot)
    }

    /// Step 2b of `Segments › Rotate`: use the exact `f64` midpoint of the selected segment (`Enter`).
    pub fn segments_rotate_use_midpoint_pivot(&mut self) -> Result<Vec3, AppError> {
        if self.edit.active_tool != EditTool::SegmentsRotate {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Rotate first.".to_string(),
            ));
        }
        let Some(seg) = self.edit.segments_tool.active_segment else {
            return Err(AppError::InvalidParameter(
                "Select a segment before choosing midpoint pivot.".to_string(),
            ));
        };
        let (_, _, snapshot) = self.capture_active_layer_polyline(seg.entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{} is not a polyline.",
                seg.entity_id
            )));
        };
        let n = polyline.vertices.len();
        let a = polyline.vertices[seg.segment_index];
        let b = polyline.vertices[(seg.segment_index + 1) % n];
        let frame = LocalFrame::new(a);
        let b_local = frame.to_local(b);
        let mid = frame.to_world(Vec3::new(b_local.x * 0.5, b_local.y * 0.5, b_local.z * 0.5));
        self.finish_rotate_set_pivot(seg, mid)?;
        Ok(mid)
    }

    fn finish_rotate_set_pivot(&mut self, seg: SegmentTarget, pivot: Vec3) -> Result<(), AppError> {
        let (_, _, snapshot) = self.capture_active_layer_polyline(seg.entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{} is not a polyline.",
                seg.entity_id
            )));
        };
        let n = polyline.vertices.len();
        let a = polyline.vertices[seg.segment_index];
        let b = polyline.vertices[(seg.segment_index + 1) % n];

        // Choose a non-degenerate reference azimuth from `pivot` toward the segment:
        // prefer segment endpoint `b`, fallback to `a`, fallback to `0.0` (North).
        let start_az = grid_azimuth_cw_rad(pivot, b)
            .or_else(|| grid_azimuth_cw_rad(pivot, a))
            .unwrap_or(0.0);

        self.edit.segments_tool.rotate_pivot = Some(pivot);
        self.edit.segments_tool.rotate_start_azimuth_rad = Some(start_az);
        self.edit.segments_tool.rotate_angle_deg = 0.0;
        self.edit.segments_tool.rotate_phase = SegmentRotatePhase::RotateDrag;
        self.edit.segments_tool.preview_point = Some(b);
        self.edit.drafting_constraints.reset();

        self.set_segments_tool_prompt(
            "Segments › Rotate (3/3): Move mouse to rotate (Ctrl+A/D/F, S/E snap, or Angle (°) input), click or press Enter to apply.",
        );
        Ok(())
    }

    /// Update `rotate_angle_deg` from a world target point (applying Global Drafting Constraints
    /// relative to `rotate_pivot`).
    pub fn segments_rotate_update_from_point(&mut self, raw_target: Vec3) -> Result<f64, AppError> {
        if self.edit.active_tool != EditTool::SegmentsRotate
            || self.edit.segments_tool.rotate_phase != SegmentRotatePhase::RotateDrag
        {
            return Ok(self.edit.segments_tool.rotate_angle_deg);
        }
        let Some(pivot) = self.edit.segments_tool.rotate_pivot else {
            return Ok(0.0);
        };
        let resolved = self.resolve_point_with_drafting_constraints(Some(pivot), raw_target)?;
        self.edit.segments_tool.preview_point = Some(resolved);

        let cur_az = self
            .edit
            .drafting_constraints
            .constraints
            .lock_azimuth_deg
            .map(f64::to_radians)
            .or_else(|| grid_azimuth_cw_rad(pivot, resolved));
        if let Some(cur_az) = cur_az {
            let start_az = self
                .edit
                .segments_tool
                .rotate_start_azimuth_rad
                .unwrap_or(0.0);
            let delta_rad = normalize_signed_rad(cur_az - start_az);
            self.edit.segments_tool.rotate_angle_deg = delta_rad.to_degrees();
        }
        Ok(self.edit.segments_tool.rotate_angle_deg)
    }

    /// Compute the live preview polyline for `Segments › Rotate` in `RotateDrag` phase.
    pub fn segments_rotate_preview_polyline(&self) -> Option<Polyline3D> {
        if self.edit.active_tool != EditTool::SegmentsRotate
            || self.edit.segments_tool.rotate_phase != SegmentRotatePhase::RotateDrag
        {
            return None;
        }
        let seg = self.edit.segments_tool.active_segment?;
        let pivot = self.edit.segments_tool.rotate_pivot?;
        let angle_deg = self.edit.segments_tool.rotate_angle_deg;
        if !angle_deg.is_finite() {
            return None;
        }
        let (_, _, snapshot) = self.capture_active_layer_polyline(seg.entity_id).ok()?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return None;
        };
        rotate_polyline_segment(&polyline, seg.segment_index, pivot, angle_deg.to_radians()).ok()
    }

    /// Step 3 of `Segments › Rotate`: commit rotation by `delta_deg_cw` degrees clockwise
    /// around the active pivot as ONE atomic [`EditChangeSet`].
    pub fn segments_rotate_commit_angle_deg(
        &mut self,
        delta_deg_cw: f64,
    ) -> Result<bool, AppError> {
        if self.edit.active_tool != EditTool::SegmentsRotate {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Rotate first.".to_string(),
            ));
        }
        if !delta_deg_cw.is_finite() {
            return Err(AppError::InvalidParameter(format!(
                "Rotation angle must be finite, got {delta_deg_cw}"
            )));
        }
        let Some(seg) = self.edit.segments_tool.active_segment else {
            return Err(AppError::InvalidParameter(
                "No segment selected to rotate.".to_string(),
            ));
        };
        let Some(pivot) = self.edit.segments_tool.rotate_pivot else {
            return Err(AppError::InvalidParameter(
                "Pick a rotation pivot or press Enter for midpoint first.".to_string(),
            ));
        };

        let (_, index, before) = self.capture_active_layer_polyline(seg.entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Entity #{} is not a polyline.",
                    seg.entity_id
                )));
            }
        };

        let updated = rotate_polyline_segment(
            &polyline,
            seg.segment_index,
            pivot,
            delta_deg_cw.to_radians(),
        )?;
        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };

        let changed = after != before;
        if changed {
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!("Rotate segment ({delta_deg_cw:.2}°)"),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: seg.entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                }],
            })?;
        }

        self.edit.segments_tool.reset_workflow();
        self.edit.drafting_constraints.reset();
        self.set_segments_tool_prompt(
            "Segments › Rotate: Segment rotated. Click another segment or Esc to exit.",
        );
        Ok(changed)
    }

    /// Commit `Segments › Rotate` using the current `rotate_angle_deg`.
    pub fn segments_rotate_commit_current(&mut self) -> Result<bool, AppError> {
        let angle = self.edit.segments_tool.rotate_angle_deg;
        self.segments_rotate_commit_angle_deg(angle)
    }

    // -------------------------------------------------------------------------
    // 4. Segments › Intersect & Trim (+ Connect Intersected Segments)
    // -------------------------------------------------------------------------

    /// Step 1 of `Segments › Intersect & Trim`: pick segment 1 on the side to keep.
    pub fn segments_intersect_pick_first(
        &mut self,
        entity_id: u64,
        segment_index: usize,
        click_t: f64,
        click_point: Vec3,
    ) -> Result<(), AppError> {
        if self.edit.active_tool != EditTool::SegmentsIntersectTrim {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Intersect & Trim first.".to_string(),
            ));
        }
        if !click_t.is_finite() || !click_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Segment pick parameters must be finite.".to_string(),
            ));
        }
        let (_, _, snapshot) = self.capture_active_layer_polyline(entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{entity_id} is not a polyline."
            )));
        };
        if segment_index >= polyline.segment_count() {
            return Err(AppError::InvalidParameter(format!(
                "Segment index {segment_index} out of bounds for polyline #{entity_id}."
            )));
        }

        self.edit.segments_tool.intersect_first = Some(SegmentIntersectPick {
            entity_id,
            segment_index,
            click_t: click_t.clamp(0.0, 1.0),
            click_point,
        });
        self.edit.segments_tool.intersect_preview = None;
        self.edit.segments_tool.intersect_phase = SegmentIntersectPhase::PickSecondSegment;

        self.set_segments_tool_prompt(format!(
            "Segments › Intersect & Trim (2/3, seg 1: #{} S{}): Click segment 2 on the side to keep (Esc to exit).",
            entity_id,
            segment_index + 1
        ));
        Ok(())
    }

    /// Step 2 of `Segments › Intersect & Trim`: pick segment 2 on the side to keep.
    ///
    /// Computes the XY intersection (including virtual extensions). If segments are parallel,
    /// collinear, identical, or cannot be trimmed validly, emits a `WARN` in Feedback, resets
    /// the pick state cleanly without mutating layer data, and returns `Ok(false)`.
    pub fn segments_intersect_pick_second(
        &mut self,
        entity_id: u64,
        segment_index: usize,
        click_t: f64,
        click_point: Vec3,
    ) -> Result<bool, AppError> {
        if self.edit.active_tool != EditTool::SegmentsIntersectTrim {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Intersect & Trim first.".to_string(),
            ));
        }
        if !click_t.is_finite() || !click_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Segment pick parameters must be finite.".to_string(),
            ));
        }
        let Some(first) = self.edit.segments_tool.intersect_first else {
            return Err(AppError::InvalidParameter(
                "Pick segment 1 before picking segment 2.".to_string(),
            ));
        };

        let (_, _, snap1) = self.capture_active_layer_polyline(first.entity_id)?;
        let EntitySnapshot::Polyline {
            polyline: poly1, ..
        } = snap1
        else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{} is not a polyline.",
                first.entity_id
            )));
        };
        let (_, _, snap2) = self.capture_active_layer_polyline(entity_id)?;
        let EntitySnapshot::Polyline {
            polyline: poly2, ..
        } = snap2
        else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{entity_id} is not a polyline."
            )));
        };
        if segment_index >= poly2.segment_count() {
            return Err(AppError::InvalidParameter(format!(
                "Segment index {segment_index} out of bounds for polyline #{entity_id}."
            )));
        }

        if first.entity_id == entity_id && first.segment_index == segment_index {
            let msg =
                "Segments › Intersect & Trim: Cannot intersect a segment with itself. Cancelled."
                    .to_string();
            self.edit.segments_tool.reset_workflow();
            self.edit.segments_tool.step_prompt =
                "Segments › Intersect & Trim (1/3): Click segment 1 on the side to keep (Esc to exit)."
                    .to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            return Ok(false);
        }

        let n1 = poly1.vertices.len();
        let n2 = poly2.vertices.len();
        let a0 = poly1.vertices[first.segment_index];
        let a1 = poly1.vertices[(first.segment_index + 1) % n1];
        let b0 = poly2.vertices[segment_index];
        let b1 = poly2.vertices[(segment_index + 1) % n2];

        let Some(intersection) = compute_segment_intersection_xy(a0, a1, b0, b1) else {
            let msg =
                "Segments › Intersect & Trim: Segments are parallel/collinear and do not intersect in XY. Cancelled."
                    .to_string();
            self.edit.segments_tool.reset_workflow();
            self.edit.segments_tool.step_prompt =
                "Segments › Intersect & Trim (1/3): Click segment 1 on the side to keep (Esc to exit)."
                    .to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            return Ok(false);
        };

        let second = SegmentIntersectPick {
            entity_id,
            segment_index,
            click_t: click_t.clamp(0.0, 1.0),
            click_point,
        };
        let keep1 = determine_trim_keep_side(first.click_t, intersection.t1);
        let keep2 = determine_trim_keep_side(second.click_t, intersection.t2);

        // Validate geometry upfront so invalid same-polyline side combinations or `< 2` vertex
        // collapses emit WARN cleanly before entering PreviewConfirm.
        let validation = if first.entity_id == second.entity_id {
            intersect_and_trim_same_polyline(
                &poly1,
                first.segment_index,
                keep1,
                second.segment_index,
                keep2,
                false,
            )
            .map(|_| ())
        } else {
            intersect_and_trim_two_polylines(
                &poly1,
                first.segment_index,
                keep1,
                &poly2,
                second.segment_index,
                keep2,
                false,
                self.edit.segments_tool.connect_intersected_segments,
            )
            .map(|_| ())
        };

        if let Err(err) = validation {
            let msg = format!("Segments › Intersect & Trim rejected: {err}");
            self.edit.segments_tool.reset_workflow();
            self.edit.segments_tool.step_prompt =
                "Segments › Intersect & Trim (1/3): Click segment 1 on the side to keep (Esc to exit)."
                    .to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            return Ok(false);
        }

        self.edit.segments_tool.intersect_preview = Some(SegmentIntersectPreviewState {
            first,
            second,
            intersection,
            keep1,
            keep2,
            use_z2: false,
        });
        self.edit.segments_tool.intersect_phase = SegmentIntersectPhase::PreviewConfirm;

        self.set_segments_tool_prompt(format!(
            "Segments › Intersect & Trim (3/3): Active Z1 = {:.3} m (Z2 = {:.3} m). Space to toggle Z1/Z2, Click/Enter to confirm, Esc to cancel.",
            intersection.point_z1.z, intersection.point_z2.z
        ));
        Ok(true)
    }

    /// Toggle the active intersection elevation between `Z1` (segment 1) and `Z2` (segment 2).
    /// Returns `Some(use_z2)` when a preview is active, or `None` otherwise.
    pub fn segments_intersect_toggle_z(&mut self) -> Option<bool> {
        if self.edit.active_tool != EditTool::SegmentsIntersectTrim
            || self.edit.segments_tool.intersect_phase != SegmentIntersectPhase::PreviewConfirm
        {
            return None;
        }
        let preview = self.edit.segments_tool.intersect_preview.as_mut()?;
        preview.use_z2 = !preview.use_z2;
        let use_z2 = preview.use_z2;
        let z1 = preview.intersection.point_z1.z;
        let z2 = preview.intersection.point_z2.z;
        let active_label = if use_z2 {
            format!("Z2 = {z2:.3} m (Z1 = {z1:.3} m)")
        } else {
            format!("Z1 = {z1:.3} m (Z2 = {z2:.3} m)")
        };
        self.set_segments_tool_prompt(format!(
            "Segments › Intersect & Trim (3/3): Active {active_label}. Space to toggle Z1/Z2, Click/Enter to confirm, Esc to cancel."
        ));
        Some(use_z2)
    }

    /// Compute the live preview trimmed polyline(s) for `Segments › Intersect & Trim`.
    pub fn segments_intersect_preview_polylines(&self) -> Vec<Polyline3D> {
        if self.edit.active_tool != EditTool::SegmentsIntersectTrim
            || self.edit.segments_tool.intersect_phase != SegmentIntersectPhase::PreviewConfirm
        {
            return Vec::new();
        }
        let Some(preview) = &self.edit.segments_tool.intersect_preview else {
            return Vec::new();
        };
        let Ok((
            _,
            _,
            EntitySnapshot::Polyline {
                polyline: poly1, ..
            },
        )) = self.capture_active_layer_polyline(preview.first.entity_id)
        else {
            return Vec::new();
        };

        if preview.first.entity_id == preview.second.entity_id {
            return intersect_and_trim_same_polyline(
                &poly1,
                preview.first.segment_index,
                preview.keep1,
                preview.second.segment_index,
                preview.keep2,
                preview.use_z2,
            )
            .map(|p| vec![p])
            .unwrap_or_default();
        }

        let Ok((
            _,
            _,
            EntitySnapshot::Polyline {
                polyline: poly2, ..
            },
        )) = self.capture_active_layer_polyline(preview.second.entity_id)
        else {
            return Vec::new();
        };
        match intersect_and_trim_two_polylines(
            &poly1,
            preview.first.segment_index,
            preview.keep1,
            &poly2,
            preview.second.segment_index,
            preview.keep2,
            preview.use_z2,
            self.edit.segments_tool.connect_intersected_segments,
        ) {
            Ok(IntersectTrimResult::Separate(a, b)) => vec![a, b],
            Ok(IntersectTrimResult::Connected(merged)) => vec![merged],
            Err(_) => Vec::new(),
        }
    }

    /// Step 3 of `Segments › Intersect & Trim`: commit the active preview as ONE atomic
    /// [`EditChangeSet`] (including 2->1 merge when `connect_intersected_segments` is checked
    /// on two different open strings).
    pub fn segments_intersect_commit(&mut self) -> Result<bool, AppError> {
        if self.edit.active_tool != EditTool::SegmentsIntersectTrim {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Intersect & Trim first.".to_string(),
            ));
        }
        let Some(preview) = self.edit.segments_tool.intersect_preview.clone() else {
            return Err(AppError::InvalidParameter(
                "Pick two intersecting segments before confirming trim.".to_string(),
            ));
        };

        let connect = self.edit.segments_tool.connect_intersected_segments;
        let z_tag = if preview.use_z2 { "Z2" } else { "Z1" };
        let active_z = preview.active_point().z;

        let (_, idx1, before1) = self.capture_active_layer_polyline(preview.first.entity_id)?;
        let (poly1, style1, metadata1) = match &before1 {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Entity #{} is not a polyline.",
                    preview.first.entity_id
                )));
            }
        };

        let (label, changes, summary) = if preview.first.entity_id == preview.second.entity_id {
            let trimmed = intersect_and_trim_same_polyline(
                &poly1,
                preview.first.segment_index,
                preview.keep1,
                preview.second.segment_index,
                preview.keep2,
                preview.use_z2,
            )?;
            let after1 = EntitySnapshot::Polyline {
                polyline: trimmed,
                style: style1,
                metadata: metadata1,
            };
            (
                format!("Intersect & Trim (same element, {z_tag})"),
                vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: preview.first.entity_id,
                    index: idx1,
                    before: Some(before1),
                    after: Some(after1),
                }],
                format!(
                    "Segments › Intersect & Trim: Trimmed element #{} at {z_tag} = {active_z:.3} m. Click segment 1 or Esc to exit.",
                    preview.first.entity_id
                ),
            )
        } else {
            let (_, idx2, before2) =
                self.capture_active_layer_polyline(preview.second.entity_id)?;
            let (poly2, style2, metadata2) = match &before2 {
                EntitySnapshot::Polyline {
                    polyline,
                    style,
                    metadata,
                } => (polyline.clone(), style.clone(), metadata.clone()),
                _ => {
                    return Err(AppError::InvalidParameter(format!(
                        "Entity #{} is not a polyline.",
                        preview.second.entity_id
                    )));
                }
            };

            match intersect_and_trim_two_polylines(
                &poly1,
                preview.first.segment_index,
                preview.keep1,
                &poly2,
                preview.second.segment_index,
                preview.keep2,
                preview.use_z2,
                connect,
            )? {
                IntersectTrimResult::Separate(trimmed1, trimmed2) => (
                    format!("Intersect & Trim (2 elements, {z_tag})"),
                    vec![
                        EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id: preview.first.entity_id,
                            index: idx1,
                            before: Some(before1),
                            after: Some(EntitySnapshot::Polyline {
                                polyline: trimmed1,
                                style: style1,
                                metadata: metadata1,
                            }),
                        },
                        EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id: preview.second.entity_id,
                            index: idx2,
                            before: Some(before2),
                            after: Some(EntitySnapshot::Polyline {
                                polyline: trimmed2,
                                style: style2,
                                metadata: metadata2,
                            }),
                        },
                    ],
                    format!(
                        "Segments › Intersect & Trim: Trimmed elements #{} & #{} at {z_tag} = {active_z:.3} m. Click segment 1 or Esc to exit.",
                        preview.first.entity_id, preview.second.entity_id
                    ),
                ),
                IntersectTrimResult::Connected(merged) => {
                    // Modify first at its original index, then remove second at its original index.
                    // Reverse order (insert second at idx2, then restore first at idx1) is index-safe.
                    (
                        format!("Intersect & Trim + Connect ({z_tag})"),
                        vec![
                            EntityChange {
                                kind: EditEntityKind::Polyline,
                                entity_id: preview.first.entity_id,
                                index: idx1,
                                before: Some(before1),
                                after: Some(EntitySnapshot::Polyline {
                                    polyline: merged,
                                    style: style1,
                                    metadata: metadata1,
                                }),
                            },
                            EntityChange {
                                kind: EditEntityKind::Polyline,
                                entity_id: preview.second.entity_id,
                                index: idx2,
                                before: Some(before2),
                                after: None,
                            },
                        ],
                        format!(
                            "Segments › Intersect & Trim: Trimmed & connected #{} + #{} into #{} at {z_tag} = {active_z:.3} m. Click segment 1 or Esc to exit.",
                            preview.first.entity_id,
                            preview.second.entity_id,
                            preview.first.entity_id
                        ),
                    )
                }
            }
        };

        self.apply_changeset_to_active_layer(EditChangeSet { label, changes })?;
        self.edit.segments_tool.reset_workflow();
        self.set_segments_tool_prompt(summary);
        Ok(true)
    }

    // -------------------------------------------------------------------------
    // 5. Segments › Grade & Uniform Grade (Interactive Path Picking)
    // -------------------------------------------------------------------------

    /// Step 1 of `Segments › Grade` / `Uniform Grade`: pick the start segment (green marker)
    /// on `entity_id` in the active edit layer.
    pub fn segments_grade_pick_start(
        &mut self,
        entity_id: u64,
        segment_index: usize,
    ) -> Result<(), AppError> {
        let tool = self.edit.active_tool;
        if !matches!(
            tool,
            EditTool::SegmentsGrade | EditTool::SegmentsUniformGrade
        ) {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Grade or Segments › Uniform Grade first.".to_string(),
            ));
        }
        let (_, _, snapshot) = self.capture_active_layer_polyline(entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snapshot else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{entity_id} is not a polyline."
            )));
        };
        let seg_count = polyline.segment_count();
        if segment_index >= seg_count {
            return Err(AppError::InvalidParameter(format!(
                "Segment index {segment_index} out of bounds for polyline #{entity_id} ({seg_count} segments)."
            )));
        }

        self.edit.segments_tool.grade_path_picker = Some(VertexPathPickerState::new(
            entity_id,
            seg_count,
            polyline.closed,
            segment_index,
        ));
        let name = segments_tool_name(tool);
        self.set_segments_tool_prompt(format!(
            "{name}: Start segment #{} set. Move cursor along element and click End segment (click same segment = 1 segment).",
            segment_index + 1
        ));
        Ok(())
    }

    /// Advance Interactive Path Picking to `segment_index` on the active polyline.
    pub fn segments_grade_update_hover_segment(&mut self, segment_index: usize) -> bool {
        let Some(picker) = self.edit.segments_tool.grade_path_picker.as_mut() else {
            return false;
        };
        picker.update_hover_vertex(segment_index)
    }

    /// Find the nearest segment on `entity_id` in screen space (no hard radius cap so moving
    /// the mouse around the element smoothly tracks along its segments).
    fn nearest_segment_on_entity_at_screen(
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
        let n = polyline.vertices.len();
        let seg_count = polyline.segment_count();
        if seg_count == 0 {
            return None;
        }
        let aspect = (viewport_w / viewport_h.max(1.0)).max(1e-4);
        let vp = self.camera.view_proj_reverse_z_f64(aspect).ok()?;

        let mut best: Option<(usize, f64)> = None;
        for s in 0..seg_count {
            let Some((ax, ay)) = project_world_to_screen(
                &self.camera,
                vp,
                polyline.vertices[s],
                viewport_w,
                viewport_h,
            ) else {
                continue;
            };
            let Some((bx, by)) = project_world_to_screen(
                &self.camera,
                vp,
                polyline.vertices[(s + 1) % n],
                viewport_w,
                viewport_h,
            ) else {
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
            let px = ax + t * dx;
            let py = ay + t * dy;
            let d = (screen_x - px).hypot(screen_y - py);
            if best.is_none_or(|b| d < b.1) {
                best = Some((s, d));
            }
        }
        best.map(|(si, _)| si)
    }

    /// Update Interactive Path Picking for `Segments › Grade` / `Uniform Grade` from pointer motion.
    pub fn segments_grade_update_hover_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> bool {
        let Some(entity_id) = self
            .edit
            .segments_tool
            .grade_path_picker
            .as_ref()
            .filter(|p| !p.is_locked())
            .map(|p| p.entity_id)
        else {
            return false;
        };
        let Some(nearest_seg) = self.nearest_segment_on_entity_at_screen(
            entity_id, screen_x, screen_y, viewport_w, viewport_h,
        ) else {
            return false;
        };
        self.segments_grade_update_hover_segment(nearest_seg)
    }

    /// Step 2 of `Segments › Grade` / `Uniform Grade`: lock the End segment (red marker).
    ///
    /// - For `Segments › Uniform Grade`: immediately applies `apply_uniform_grade_to_segment_range`
    ///   as ONE atomic [`EditChangeSet`] and resets the picker for the next range.
    /// - For `Segments › Grade`: locks the range and waits for `Apply` / `Enter` in `Grade Segments`.
    ///
    /// Returns the ordered inclusive vertex indices along the picked segment range.
    pub fn segments_grade_pick_end(
        &mut self,
        segment_index: usize,
    ) -> Result<Vec<usize>, AppError> {
        let tool = self.edit.active_tool;
        if !matches!(
            tool,
            EditTool::SegmentsGrade | EditTool::SegmentsUniformGrade
        ) {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Grade or Segments › Uniform Grade first.".to_string(),
            ));
        }
        let Some(picker) = self.edit.segments_tool.grade_path_picker.as_mut() else {
            return Err(AppError::InvalidParameter(
                "Pick a start segment before picking the end segment.".to_string(),
            ));
        };
        if segment_index >= picker.num_vertices {
            return Err(AppError::InvalidParameter(format!(
                "Segment index {segment_index} out of bounds for polyline #{} ({} segments).",
                picker.entity_id, picker.num_vertices
            )));
        }
        picker.lock_end(segment_index);
        let locked_picker = picker.clone();

        let (_, idx, before) = self.capture_active_layer_polyline(locked_picker.entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Entity #{} is not a polyline.",
                    locked_picker.entity_id
                )));
            }
        };
        let ordered_vertices = resolve_segment_path_vertex_indices(&polyline, &locked_picker);
        if ordered_vertices.len() < 2 {
            return Err(AppError::InvalidParameter(
                "Picked segment range resolved fewer than 2 vertices.".to_string(),
            ));
        }
        let seg_count = ordered_vertices.len() - 1;

        if tool == EditTool::SegmentsUniformGrade {
            let updated = apply_uniform_grade_to_segment_range(&polyline, &ordered_vertices)
                .map_err(|e| {
                    let msg = format!("Segments › Uniform Grade rejected: {e}");
                    self.feedback.push(FeedbackLevel::Warn, msg.clone());
                    self.status_message = msg;
                    AppError::Geom(e)
                })?;
            let after = EntitySnapshot::Polyline {
                polyline: updated,
                style,
                metadata,
            };
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!("Uniform Grade ({seg_count} segment(s))"),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: locked_picker.entity_id,
                    index: idx,
                    before: Some(before),
                    after: Some(after),
                }],
            })?;
            self.edit.segments_tool.grade_path_picker = None;
            self.set_segments_tool_prompt(format!(
                "Segments › Uniform Grade: Graded {seg_count} segment(s) on polyline #{}. Click next start segment or Esc to exit.",
                locked_picker.entity_id
            ));
            return Ok(ordered_vertices);
        }

        self.set_segments_tool_prompt(format!(
            "Segments › Grade (3/3): {seg_count} segment(s) locked ({} vertices). Enter New Grade Value & unit, then Apply / Enter.",
            ordered_vertices.len()
        ));
        Ok(ordered_vertices)
    }

    /// Step 3 of `Segments › Grade`: apply `value` in `unit` (`%`, `1:n`, `Deg (°)`) to the
    /// locked segment range as ONE atomic [`EditChangeSet`].
    ///
    /// Invalid values (non-finite, `0.0` for `1:n`, `|deg| >= 90°`) are rejected cleanly with a
    /// `FeedbackLevel::Warn` entry without modifying layer geometry or undo stack.
    pub fn segments_grade_apply(&mut self, value: f64, unit: GradeUnit) -> Result<usize, AppError> {
        if self.edit.active_tool != EditTool::SegmentsGrade {
            return Err(AppError::InvalidParameter(
                "Activate Segments › Grade first.".to_string(),
            ));
        }
        let Some(picker) = self.edit.segments_tool.grade_path_picker.clone() else {
            return Err(AppError::InvalidParameter(
                "Pick start and end segments before applying Grade.".to_string(),
            ));
        };
        if !picker.is_locked() {
            return Err(AppError::InvalidParameter(
                "Click an end segment to lock the range before applying Grade.".to_string(),
            ));
        }

        let (_, idx, before) = self.capture_active_layer_polyline(picker.entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline.clone(), style.clone(), metadata.clone()),
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Entity #{} is not a polyline.",
                    picker.entity_id
                )));
            }
        };
        let ordered_vertices = resolve_segment_path_vertex_indices(&polyline, &picker);
        let updated = apply_grade_to_segment_range(&polyline, &ordered_vertices, value, unit)
            .map_err(|e| {
                let msg = format!("Segments › Grade rejected: {e}");
                self.feedback.push(FeedbackLevel::Warn, msg.clone());
                self.status_message = msg;
                AppError::Geom(e)
            })?;

        self.edit.segments_tool.grade_value = value;
        self.edit.segments_tool.grade_unit = unit;

        let seg_count = ordered_vertices.len().saturating_sub(1);
        let unit_tag = grade_unit_short_label(unit);
        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Grade Segments ({value:+.3}{unit_tag}, {seg_count} segment(s))"),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: picker.entity_id,
                index: idx,
                before: Some(before),
                after: Some(after),
            }],
        })?;
        self.edit.segments_tool.grade_path_picker = None;
        self.set_segments_tool_prompt(format!(
            "Segments › Grade: Applied {value:+.3} {unit_tag} across {seg_count} segment(s) on polyline #{}. Click next start segment or Esc to exit.",
            picker.entity_id
        ));
        Ok(ordered_vertices.len())
    }

    /// Apply the current `grade_value` and `grade_unit` stored in `SegmentsToolState`.
    pub fn segments_grade_apply_current(&mut self) -> Result<usize, AppError> {
        self.segments_grade_apply(
            self.edit.segments_tool.grade_value,
            self.edit.segments_tool.grade_unit,
        )
    }

    // -------------------------------------------------------------------------
    // Viewport Screen-Space Dispatch (Click, Hover, Enter)
    // -------------------------------------------------------------------------

    /// Handle `Enter` inside a `Segments` tool:
    /// - `Rotate` step 2 (`PickPivot`): sets midpoint pivot and advances to `RotateDrag`.
    /// - `Rotate` step 3 (`RotateDrag`): commits current `rotate_angle_deg`.
    /// - `Intersect & Trim` step 3 (`PreviewConfirm`): commits the active trim preview.
    /// - `Grade` step 3 (locked segment range): commits current `grade_value` & `grade_unit`.
    pub fn segments_tool_confirm_enter(&mut self) -> Result<bool, AppError> {
        match self.edit.active_tool {
            EditTool::SegmentsRotate => match self.edit.segments_tool.rotate_phase {
                SegmentRotatePhase::PickPivot => {
                    self.segments_rotate_use_midpoint_pivot()?;
                    Ok(true)
                }
                SegmentRotatePhase::RotateDrag => self.segments_rotate_commit_current(),
                SegmentRotatePhase::PickSegment => Ok(false),
            },
            EditTool::SegmentsIntersectTrim => {
                if self.edit.segments_tool.intersect_phase == SegmentIntersectPhase::PreviewConfirm
                {
                    self.segments_intersect_commit()
                } else {
                    Ok(false)
                }
            }
            EditTool::SegmentsGrade => {
                if self
                    .edit
                    .segments_tool
                    .grade_path_picker
                    .as_ref()
                    .is_some_and(|p| p.is_locked())
                {
                    self.segments_grade_apply_current()?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            _ => Ok(false),
        }
    }

    /// Handle a viewport click (or bare `S` / `E` snap trigger) for the active `Segments` tool.
    pub fn segments_tool_click_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        snap_mode: SnapQueryMode,
    ) -> Result<bool, AppError> {
        let tool = self.edit.active_tool;
        if !tool.is_segments_tool() {
            return Ok(false);
        }

        match tool {
            EditTool::SegmentsDelete => {
                let Some((eid, seg_idx, _t, _anchor)) =
                    self.points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                else {
                    self.feedback.push(
                        FeedbackLevel::Warn,
                        "Segments › Delete: No segment found in active layer at click.",
                    );
                    return Ok(false);
                };
                self.segments_delete_at(eid, seg_idx)?;
                Ok(true)
            }
            EditTool::SegmentsMove | EditTool::SegmentsMoveCentre | EditTool::SegmentsMoveFixed => {
                if self.edit.segments_tool.active_segment.is_none() {
                    let Some((eid, seg_idx, _t, anchor)) = self
                        .points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                    else {
                        self.feedback.push(
                            FeedbackLevel::Warn,
                            format!(
                                "{}: No segment found in active layer at click.",
                                segments_tool_name(tool)
                            ),
                        );
                        return Ok(false);
                    };
                    self.segments_move_select(eid, seg_idx, anchor)?;
                    Ok(false)
                } else {
                    let Some(raw_target) = self.resolve_segments_raw_target_screen_f64(
                        screen_x, screen_y, viewport_w, viewport_h, snap_mode,
                    )?
                    else {
                        return Ok(false);
                    };
                    self.segments_move_commit_to_point(raw_target)
                }
            }
            EditTool::SegmentsRotate => match self.edit.segments_tool.rotate_phase {
                SegmentRotatePhase::PickSegment => {
                    let Some((eid, seg_idx, _t, anchor)) = self
                        .points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                    else {
                        self.feedback.push(
                            FeedbackLevel::Warn,
                            "Segments › Rotate: No segment found in active layer at click.",
                        );
                        return Ok(false);
                    };
                    self.segments_rotate_select_segment(eid, seg_idx, anchor)?;
                    Ok(false)
                }
                SegmentRotatePhase::PickPivot => {
                    let Some(raw_pivot) = self.resolve_segments_raw_target_screen_f64(
                        screen_x, screen_y, viewport_w, viewport_h, snap_mode,
                    )?
                    else {
                        return Ok(false);
                    };
                    self.segments_rotate_set_pivot(raw_pivot)?;
                    Ok(false)
                }
                SegmentRotatePhase::RotateDrag => {
                    let Some(raw_target) = self.resolve_segments_raw_target_screen_f64(
                        screen_x, screen_y, viewport_w, viewport_h, snap_mode,
                    )?
                    else {
                        return Ok(false);
                    };
                    let angle = self.segments_rotate_update_from_point(raw_target)?;
                    self.segments_rotate_commit_angle_deg(angle)
                }
            },
            EditTool::SegmentsIntersectTrim => match self.edit.segments_tool.intersect_phase {
                SegmentIntersectPhase::PickFirstSegment => {
                    let Some((eid, seg_idx, t, anchor)) = self
                        .points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                    else {
                        self.feedback.push(
                            FeedbackLevel::Warn,
                            "Segments › Intersect & Trim: No segment found in active layer at click.",
                        );
                        return Ok(false);
                    };
                    self.segments_intersect_pick_first(eid, seg_idx, t, anchor)?;
                    Ok(false)
                }
                SegmentIntersectPhase::PickSecondSegment => {
                    let Some((eid, seg_idx, t, anchor)) = self
                        .points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                    else {
                        self.feedback.push(
                            FeedbackLevel::Warn,
                            "Segments › Intersect & Trim: No segment found in active layer at click.",
                        );
                        return Ok(false);
                    };
                    self.segments_intersect_pick_second(eid, seg_idx, t, anchor)?;
                    Ok(false)
                }
                SegmentIntersectPhase::PreviewConfirm => self.segments_intersect_commit(),
            },
            EditTool::SegmentsGrade | EditTool::SegmentsUniformGrade => {
                match self.edit.segments_tool.grade_path_picker.clone() {
                    None => {
                        let Some((eid, seg_idx, _t, _anchor)) = self.points_pick_segment_at_screen(
                            screen_x, screen_y, viewport_w, viewport_h,
                        ) else {
                            self.feedback.push(
                                FeedbackLevel::Warn,
                                format!(
                                    "{}: No segment found in active layer at click.",
                                    segments_tool_name(tool)
                                ),
                            );
                            return Ok(false);
                        };
                        self.segments_grade_pick_start(eid, seg_idx)?;
                        Ok(false)
                    }
                    Some(picker) if !picker.is_locked() => {
                        let Some(seg_idx) = self.nearest_segment_on_entity_at_screen(
                            picker.entity_id,
                            screen_x,
                            screen_y,
                            viewport_w,
                            viewport_h,
                        ) else {
                            return Ok(false);
                        };
                        self.segments_grade_pick_end(seg_idx)?;
                        Ok(tool == EditTool::SegmentsUniformGrade)
                    }
                    Some(_) => Ok(false),
                }
            }
            _ => Ok(false),
        }
    }

    /// Update live preview point / rotation angle / grade path during pointer movement in `Segments` tools.
    pub fn segments_tool_update_hover_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<(), AppError> {
        let tool = self.edit.active_tool;
        if self.edit.segments_tool.is_grade_path_tracking() {
            let _ = self
                .segments_grade_update_hover_screen_f64(screen_x, screen_y, viewport_w, viewport_h);
            return Ok(());
        }
        if !self.edit.segments_tool.is_placing_point(tool) {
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

        let Some(raw_pos) = raw_pos else {
            self.edit.segments_tool.preview_point = None;
            return Ok(());
        };

        if let Some(mode) = segment_move_mode_for_tool(tool) {
            if let Some(seg) = self.edit.segments_tool.active_segment {
                if let Ok((_, _, EntitySnapshot::Polyline { polyline, .. })) =
                    self.capture_active_layer_polyline(seg.entity_id)
                {
                    let resolved = self.resolve_segment_move_target(
                        &polyline,
                        seg.segment_index,
                        mode,
                        seg.anchor_point,
                        raw_pos,
                    )?;
                    self.edit.segments_tool.preview_point = Some(resolved);
                }
            }
            return Ok(());
        }

        if tool == EditTool::SegmentsRotate {
            match self.edit.segments_tool.rotate_phase {
                SegmentRotatePhase::PickPivot => {
                    let ref_pt = self
                        .edit
                        .segments_tool
                        .active_segment
                        .map(|s| s.anchor_point);
                    let resolved = self.resolve_point_with_drafting_constraints(ref_pt, raw_pos)?;
                    self.edit.segments_tool.preview_point = Some(resolved);
                }
                SegmentRotatePhase::RotateDrag => {
                    let _ = self.segments_rotate_update_from_point(raw_pos)?;
                }
                SegmentRotatePhase::PickSegment => {}
            }
        }

        Ok(())
    }
}
