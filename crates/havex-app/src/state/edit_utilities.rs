//! Ribbon `Edit › Utilities` workflows (Slices U2–U4):
//! - Repair Data (`Remove Duplicate Points`, `Remove Self-Intersections`, `Remove Embayed Sections`, `Remove Spikes`)
//! - Smooth String (`Smooth String` / `Ctrl+O`, `Smooth Approximation`, `Smooth Line Bezier`)
//! - Clip to Polygon (`Clip to Polygon`, `Clip Selection Set`, `Clip Fence Elements`)
//! - Set to Boundary (`Set to Boundary`, `Trim to Boundary`, `Extend to Boundary`)
//!
//! All spatial computations use `f64` via `havex_geom::edit_utilities`. Every committed
//! operation produces exactly one [`EditChangeSet`] scoped strictly to the active Hot
//! `.hvxgrp` edit layer (`DEC-020`), while boundary picking for `Clip to Polygon` and
//! `Set to Boundary` reads from any visible CAD layer without mutating non-active layers.

use std::collections::BTreeSet;

use havex_geom::{
    clip_point_to_polygon_2d, clip_polyline_to_polygon_2d, delete_polyline_vertices,
    detect_embayed_sections, find_self_intersection_candidates, identify_spike_indices,
    intersect_ray_plane_z0, min_vertices_for_polyline, polyline_touches_or_inside_polygon_2d,
    remove_duplicate_points, remove_embayed_section_manual, remove_embayed_sections_auto,
    remove_open_string_self_intersections, remove_spikes, set_open_polyline_at_point_to_boundary,
    set_polyline_to_boundary, smooth_approximation, smooth_line_bezier, smooth_string_default,
    trim_closed_polygon_to_boundary, BoundaryPolygon, BoundaryZMode, ClipPolygonMode, ClipScope,
    EmbayedRegion, GeomError, LocalFrame, Polyline3D, PolylineSide, SelfIntersectionCandidate,
    SetBoundaryOp, Vec3, DEFAULT_DUPLICATE_POINT_TOL_M, MAX_BEZIER_SMOOTH_VERTICES,
};
use havex_io::CadEntityStyle;

use super::analyse::SnapQueryMode;
use super::edit::{
    allocate_next_entity_id, EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot,
};
use super::edit_session::{project_world_to_screen, EditTool};
use super::{AppError, AppState, FeedbackLevel, InteractionMode};

const UTILITIES_PICK_RADIUS_PX: f64 = 12.0;
const CLOSED_ENDPOINT_EPS: f64 = 1e-9;

/// Operating mode for `Utilities › Repair Data › Remove Embayed Sections`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmbayedRepairMode {
    #[default]
    Automatic,
    Manual,
}

/// Output mode for `Utilities › Smooth String` commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SmoothOutputMode {
    #[default]
    UpdateExisting,
    CreateNew,
}

/// Application mode for `Utilities › Set to Boundary` commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SetBoundaryApplyMode {
    #[default]
    Interactive,
    All,
}

/// Live preview summary for `Remove Embayed Sections` (`Automatic` mode).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbayedAutoPreview {
    /// Total vertices (spikes + embayed) that will be removed if applied.
    pub total_removed_count: usize,
    /// Per-entity original vertex indices flagged for removal (spikes + embayed).
    pub per_entity_removed_indices: Vec<(u64, Vec<usize>)>,
    /// Per-entity detected embayed regions (indexed in the original input polyline).
    pub per_entity_regions: Vec<(u64, Vec<EmbayedRegion>)>,
    /// `true` if applying would violate the Minimum Vertex Guard on any target element.
    pub would_violate_guard: bool,
    /// Optional validation or guard warning.
    pub warning: Option<String>,
}

/// Live preview summary for `Remove Spikes`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpikesPreview {
    /// Total spike vertices that will be removed across all iterative passes.
    pub total_removed_count: usize,
    /// Per-entity original vertex indices flagged for removal across all iterative passes.
    pub per_entity_indices: Vec<(u64, Vec<usize>)>,
    /// `true` if applying would violate the Minimum Vertex Guard on any target element.
    pub would_violate_guard: bool,
    /// Optional validation or guard warning.
    pub warning: Option<String>,
}

/// Transient workflow & parameter state for Ribbon `Edit › Utilities` tools.
#[derive(Debug, Clone)]
pub struct UtilitiesToolState {
    // Repair Data
    pub duplicate_tolerance_m: f64,
    pub self_intersect_candidates: Vec<SelfIntersectionCandidate>,
    pub self_intersect_candidate_idx: usize,
    pub self_intersect_target_id: Option<u64>,
    pub embayed_mode: EmbayedRepairMode,
    pub embayed_max_neck_width: f64,
    pub embayed_remove_spikes_first: bool,
    pub embayed_spike_angle_deg: f64,
    pub embayed_manual_entity_id: Option<u64>,
    pub embayed_manual_start_idx: Option<usize>,
    pub embayed_manual_end_idx: Option<usize>,
    pub embayed_manual_keep_alternate: bool,
    pub spikes_max_angle_deg: f64,
    // Smooth String
    pub smooth_output_mode: SmoothOutputMode,
    pub smooth_sampling_factor: f64,
    pub bezier_sample_factor: f64,
    pub bezier_vertex_multiplier: usize,
    pub bezier_output_control_points: bool,
    // Clip to Polygon
    pub clip_mode: ClipPolygonMode,
    pub clip_boundary_ref: Option<(String, u64)>,
    // Set to Boundary
    pub set_boundary_mode: SetBoundaryApplyMode,
    pub set_boundary_z_mode: BoundaryZMode,
    pub set_boundary_ref: Option<(String, u64)>,
    // Shared status/error
    pub step_prompt: String,
    pub error_message: Option<String>,
}

impl Default for UtilitiesToolState {
    fn default() -> Self {
        Self {
            duplicate_tolerance_m: DEFAULT_DUPLICATE_POINT_TOL_M,
            self_intersect_candidates: Vec::new(),
            self_intersect_candidate_idx: 0,
            self_intersect_target_id: None,
            embayed_mode: EmbayedRepairMode::Automatic,
            embayed_max_neck_width: 5.0,
            embayed_remove_spikes_first: false,
            embayed_spike_angle_deg: 20.0,
            embayed_manual_entity_id: None,
            embayed_manual_start_idx: None,
            embayed_manual_end_idx: None,
            embayed_manual_keep_alternate: false,
            spikes_max_angle_deg: 20.0,
            smooth_output_mode: SmoothOutputMode::UpdateExisting,
            smooth_sampling_factor: 5.0,
            bezier_sample_factor: 6.0,
            bezier_vertex_multiplier: 20,
            bezier_output_control_points: false,
            clip_mode: ClipPolygonMode::DeleteOutside,
            clip_boundary_ref: None,
            set_boundary_mode: SetBoundaryApplyMode::Interactive,
            set_boundary_z_mode: BoundaryZMode::UseOriginalZ,
            set_boundary_ref: None,
            step_prompt: String::new(),
            error_message: None,
        }
    }
}

impl UtilitiesToolState {
    /// Reset transient pick/candidate state while preserving session parameter preferences.
    pub fn reset_workflow(&mut self) {
        self.self_intersect_candidates.clear();
        self.self_intersect_candidate_idx = 0;
        self.self_intersect_target_id = None;
        self.embayed_manual_entity_id = None;
        self.embayed_manual_start_idx = None;
        self.embayed_manual_end_idx = None;
        self.embayed_manual_keep_alternate = false;
        self.clip_boundary_ref = None;
        self.set_boundary_ref = None;
        self.step_prompt.clear();
        self.error_message = None;
    }

    /// Active self-intersection candidate loop highlighted for closed polygon repair.
    pub fn active_self_intersect_candidate(&self) -> Option<&SelfIntersectionCandidate> {
        if self.self_intersect_candidates.is_empty() {
            return None;
        }
        let idx = self.self_intersect_candidate_idx % self.self_intersect_candidates.len();
        self.self_intersect_candidates.get(idx)
    }
}

fn utilities_tool_name(tool: EditTool) -> &'static str {
    match tool {
        EditTool::UtilitiesRepairDuplicates => "Utilities › Remove Duplicate Points",
        EditTool::UtilitiesRepairSelfIntersections => "Utilities › Remove Self-Intersections",
        EditTool::UtilitiesRepairEmbayed => "Utilities › Remove Embayed Sections",
        EditTool::UtilitiesRepairSpikes => "Utilities › Remove Spikes",
        EditTool::UtilitiesSmoothString => "Utilities › Smooth String",
        EditTool::UtilitiesSmoothApproximation => "Utilities › Smooth Approximation",
        EditTool::UtilitiesSmoothBezier => "Utilities › Smooth Line Bezier",
        EditTool::UtilitiesClipToPolygon => "Utilities › Clip to Polygon",
        EditTool::UtilitiesClipSelectionSet => "Utilities › Clip Selection Set",
        EditTool::UtilitiesClipFenceElements => "Utilities › Clip Fence Elements",
        EditTool::UtilitiesSetToBoundary => "Utilities › Set to Boundary",
        EditTool::UtilitiesTrimToBoundary => "Utilities › Trim to Boundary",
        EditTool::UtilitiesExtendToBoundary => "Utilities › Extend to Boundary",
        _ => "Utilities",
    }
}

#[inline]
fn is_closed_or_looped(poly: &Polyline3D) -> bool {
    if poly.closed {
        return true;
    }
    let n = poly.vertices.len();
    n >= 4 && poly.vertices[0].distance_3d(poly.vertices[n - 1]) <= CLOSED_ENDPOINT_EPS
}

fn boundary_polygon_from_polyline(poly: &Polyline3D) -> Result<BoundaryPolygon, AppError> {
    if !is_closed_or_looped(poly) {
        return Err(AppError::InvalidParameter(
            "Clip boundary must be a closed polygon.".to_string(),
        ));
    }
    let mut ring: Vec<havex_geom::Vec2> = poly.vertices.iter().map(|v| v.xy()).collect();
    if ring.len() >= 2 && ring[0].distance(ring[ring.len() - 1]) <= CLOSED_ENDPOINT_EPS {
        ring.pop();
    }
    if ring.len() < 3 {
        return Err(AppError::Geom(GeomError::InvalidBoundaryPolygon(format!(
            "boundary polygon requires at least 3 distinct vertices, got {}",
            ring.len()
        ))));
    }
    let bp = BoundaryPolygon {
        exterior: ring,
        holes: Vec::new(),
    };
    if bp.area_2d() <= 1e-10 {
        return Err(AppError::Geom(GeomError::InvalidBoundaryPolygon(
            "boundary polygon area must be > 1e-10 m^2".to_string(),
        )));
    }
    Ok(bp)
}

fn polyline_chainage_side(poly: &Polyline3D, point: Vec3) -> PolylineSide {
    let n = poly.vertices.len();
    if n < 2 {
        return PolylineSide::StartSide;
    }
    let Some(frame) = LocalFrame::from_points(&poly.vertices) else {
        return PolylineSide::StartSide;
    };
    let p_local = frame.to_local(point);
    let mut total_len = 0.0;
    let mut best_dist_sq = f64::INFINITY;
    let mut best_chainage = 0.0;

    for i in 0..(n - 1) {
        let a = frame.to_local(poly.vertices[i]);
        let b = frame.to_local(poly.vertices[i + 1]);
        let ab = b.xy() - a.xy();
        let len_sq = ab.length_sq();
        let seg_len = len_sq.sqrt();
        let t = if len_sq <= 1e-24 {
            0.0
        } else {
            ((p_local.xy() - a.xy()).dot(ab) / len_sq).clamp(0.0, 1.0)
        };
        let proj = a.xy() + ab.scale(t);
        let d2 = p_local.xy().distance_sq(proj);
        if d2 < best_dist_sq {
            best_dist_sq = d2;
            best_chainage = total_len + t * seg_len;
        }
        total_len += seg_len;
    }

    if best_chainage <= 0.5 * total_len {
        PolylineSide::StartSide
    } else {
        PolylineSide::EndSide
    }
}

fn nearest_endpoint_side(poly: &Polyline3D, reference_point: Vec3) -> PolylineSide {
    let Some(&first) = poly.vertices.first() else {
        return PolylineSide::StartSide;
    };
    let Some(&last) = poly.vertices.last() else {
        return PolylineSide::StartSide;
    };
    let frame = LocalFrame::new(reference_point);
    let d_start = frame.to_local(first).xy().length();
    let d_end = frame.to_local(last).xy().length();
    if d_start <= d_end {
        PolylineSide::StartSide
    } else {
        PolylineSide::EndSide
    }
}

fn point_to_seg_dist_sq_2d(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> (f64, f64) {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq > 1e-12 {
        (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cx = ax + dx * t;
    let cy = ay + dy * t;
    ((px - cx).powi(2) + (py - cy).powi(2), t)
}

fn iterative_spike_original_indices(
    poly: &Polyline3D,
    max_angle_deg: f64,
) -> Result<Vec<usize>, GeomError> {
    let mut working_poly = poly.clone();
    let mut working_indices: Vec<usize> = (0..poly.vertices.len()).collect();
    let mut removed_orig = Vec::new();

    loop {
        let spikes = identify_spike_indices(&working_poly, max_angle_deg)?;
        if spikes.is_empty() {
            break;
        }
        working_poly = delete_polyline_vertices(&working_poly, &spikes)?;
        let mut mask = vec![false; working_indices.len()];
        for idx in spikes {
            if let Some(&orig) = working_indices.get(idx) {
                removed_orig.push(orig);
            }
            if let Some(slot) = mask.get_mut(idx) {
                *slot = true;
            }
        }
        working_indices = working_indices
            .into_iter()
            .enumerate()
            .filter_map(|(pos, orig)| (!mask[pos]).then_some(orig))
            .collect();
    }

    removed_orig.sort_unstable();
    Ok(removed_orig)
}

impl AppState {
    // -------------------------------------------------------------------------
    // Utilities Lifecycle
    // -------------------------------------------------------------------------

    /// Activate a Ribbon `Edit › Utilities` tool inside an active edit session.
    pub fn activate_utilities_tool(&mut self, tool: EditTool) -> Result<(), AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "Start an edit session on a Hot .hvxgrp layer first.".to_string(),
            ));
        }
        if !tool.is_utilities_tool() {
            return Err(AppError::InvalidParameter(format!(
                "{tool:?} is not a Utilities tool."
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
        self.edit.utilities_tool.reset_workflow();
        self.edit.drafting_constraints.reset();

        self.edit.active_tool = tool;
        self.interaction_mode = InteractionMode::EditTool;
        self.last_error = None;

        let selected_count = self.active_layer_selected_polyline_ids().len();
        let prompt = match tool {
            EditTool::UtilitiesRepairDuplicates => {
                if selected_count > 0 {
                    format!(
                        "Remove Duplicate Points: {selected_count} polyline(s) selected. Adjust tolerance and click Apply, or click element(s) (Esc/Q exit)."
                    )
                } else {
                    "Remove Duplicate Points: Select polyline(s) and click Apply, or click element(s) one by one (Esc/Q exit)."
                        .to_string()
                }
            }
            EditTool::UtilitiesRepairSelfIntersections => {
                "Remove Self-Intersections: Click a polyline in the active layer (closed: Space to cycle kept loop, click/Enter/Q to apply; Esc exit)."
                    .to_string()
            }
            EditTool::UtilitiesRepairEmbayed => {
                "Remove Embayed Sections: Configure Automatic or pick Start/End in Manual mode (Space to toggle side, click/Enter/Q apply; Esc exit)."
                    .to_string()
            }
            EditTool::UtilitiesRepairSpikes => {
                "Remove Spikes: Select polyline(s), inspect red spike preview, and click Apply (Esc exit)."
                    .to_string()
            }
            EditTool::UtilitiesSmoothString => {
                if selected_count > 0 {
                    format!(
                        "Smooth String: {selected_count} polyline(s) selected. Choose Update Existing or Create New and click Apply (Ctrl+O)."
                    )
                } else {
                    "Smooth String: Select polyline(s) in the active layer, choose Update Existing / Create New, and click Apply."
                        .to_string()
                }
            }
            EditTool::UtilitiesSmoothApproximation => {
                "Smooth Approximation: Select polyline(s), set Sampling Factor, choose Update Existing / Create New, and click Apply."
                    .to_string()
            }
            EditTool::UtilitiesSmoothBezier => {
                "Smooth Line Bezier: Select polyline(s), set Sample Factor & Vertex Multiplier (cap 4093), and click Apply."
                    .to_string()
            }
            EditTool::UtilitiesClipToPolygon
            | EditTool::UtilitiesClipSelectionSet
            | EditTool::UtilitiesClipFenceElements => {
                "Clip to Polygon (1/2): Click a closed boundary polygon on any visible layer (Q switch boundary, Esc exit)."
                    .to_string()
            }
            EditTool::UtilitiesSetToBoundary
            | EditTool::UtilitiesTrimToBoundary
            | EditTool::UtilitiesExtendToBoundary => {
                "Set to Boundary (1/2): Click a reference boundary line/polygon on any visible layer (Q switch boundary, Esc exit)."
                    .to_string()
            }
            _ => String::new(),
        };
        self.set_utilities_tool_prompt(prompt);
        Ok(())
    }

    /// Cancel/exit the active `Edit › Utilities` tool without mutating layer data.
    pub fn cancel_utilities_tool(&mut self) {
        if !self.edit.active_tool.is_utilities_tool() {
            return;
        }
        let name = utilities_tool_name(self.edit.active_tool);
        self.edit.active_tool = EditTool::None;
        self.edit.utilities_tool.reset_workflow();
        self.edit.drafting_constraints.reset();
        if self.interaction_mode == InteractionMode::EditTool {
            self.interaction_mode = InteractionMode::Navigate;
        }
        self.analyse.clear_hover();
        let msg = format!("{name}: exited.");
        self.status_message = msg.clone();
        self.feedback.push(FeedbackLevel::Info, msg);
    }

    fn set_utilities_tool_prompt(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.edit.utilities_tool.step_prompt = s.clone();
        self.status_message = s.clone();
        self.feedback.push(FeedbackLevel::Info, s);
    }

    fn utilities_capture_active_polyline(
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

    fn active_layer_name_for_utilities(&self) -> Result<(String, String), AppError> {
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

    fn allocate_utility_entity_id(&mut self, active_id: &str) -> Result<u64, AppError> {
        let raw = self
            .boundaries
            .iter_mut()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_mut())
            .ok_or_else(|| AppError::LayerNotFound(active_id.to_string()))?;
        Ok(allocate_next_entity_id(raw))
    }

    fn map_utilities_geom_error(&mut self, tool_label: &str, err: GeomError) -> AppError {
        let msg = match err {
            GeomError::InsufficientVertices {
                remaining,
                minimum,
                closed,
            } => {
                let kind = if closed {
                    "Closed polygon"
                } else {
                    "Open string"
                };
                format!(
                    "{tool_label} rejected: {kind} requires at least {minimum} vertices (would leave {remaining})."
                )
            }
            other => format!("{tool_label} rejected: {other}"),
        };
        self.edit.utilities_tool.error_message = Some(msg.clone());
        self.status_message = msg.clone();
        self.last_error = Some(msg.clone());
        self.feedback.push(FeedbackLevel::Warn, msg.clone());
        AppError::InvalidParameter(msg)
    }

    fn resolve_dedup_polyline_ids(&self, entity_ids: &[u64]) -> Vec<u64> {
        let mut unique = Vec::with_capacity(entity_ids.len());
        for &eid in entity_ids {
            if !unique.contains(&eid) {
                unique.push(eid);
            }
        }
        unique
    }

    // -------------------------------------------------------------------------
    // Cross-Layer Read-Only Visible Boundary Picking
    // -------------------------------------------------------------------------

    /// Pick the nearest polyline or polygon boundary from **any visible CAD layer**
    /// (`bnd.is_displayed()`) at screen coordinates `(sx, sy)` without mutating any layer.
    pub fn pick_visible_boundary_at_screen(
        &self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<(String, u64, Polyline3D)>, AppError> {
        if vw <= 1.0 || vh <= 1.0 {
            return Ok(None);
        }
        let aspect = vw / vh;
        let vp = self
            .camera
            .view_proj_reverse_z_f64(aspect)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        let radius_px = self.analyse.snap_radius_px.max(UTILITIES_PICK_RADIUS_PX);
        let radius_sq = radius_px * radius_px;

        let mut best: Option<(f64, String, u64, Polyline3D)> = None;

        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            if let Some(ref raw) = layer.raw_data {
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    let n = poly.vertices.len();
                    if n < 2 {
                        continue;
                    }
                    let seg_count = poly.segment_count();
                    let mut poly_best_d2 = f64::INFINITY;
                    for s in 0..seg_count {
                        let a = poly.vertices[s];
                        let b = poly.vertices[(s + 1) % n];
                        let Some((ax, ay)) = project_world_to_screen(&self.camera, vp, a, vw, vh)
                        else {
                            continue;
                        };
                        let Some((bx, by)) = project_world_to_screen(&self.camera, vp, b, vw, vh)
                        else {
                            continue;
                        };
                        let (d2, _) = point_to_seg_dist_sq_2d(sx, sy, ax, ay, bx, by);
                        if d2 <= radius_sq && d2 < poly_best_d2 {
                            poly_best_d2 = d2;
                        }
                    }
                    if poly_best_d2 <= radius_sq && best.as_ref().is_none_or(|b| poly_best_d2 < b.0)
                    {
                        let eid = raw
                            .entity_ids
                            .polyline_ids
                            .get(poly_idx)
                            .copied()
                            .filter(|&v| v > 0)
                            .unwrap_or((poly_idx + 1) as u64);
                        best = Some((poly_best_d2, layer.id.clone(), eid, poly.clone()));
                    }
                }
            } else if !layer.features.is_empty() {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let ring = &feat.polygon.exterior;
                    let n = ring.len();
                    if n < 3 {
                        continue;
                    }
                    let mut poly_best_d2 = f64::INFINITY;
                    for s in 0..n {
                        let a2 = ring[s];
                        let b2 = ring[(s + 1) % n];
                        let az = feat.exterior_vertex_z(s, layer.elevation_z);
                        let bz = feat.exterior_vertex_z((s + 1) % n, layer.elevation_z);
                        let Some((ax, ay)) = project_world_to_screen(
                            &self.camera,
                            vp,
                            Vec3::new(a2.x, a2.y, az),
                            vw,
                            vh,
                        ) else {
                            continue;
                        };
                        let Some((bx, by)) = project_world_to_screen(
                            &self.camera,
                            vp,
                            Vec3::new(b2.x, b2.y, bz),
                            vw,
                            vh,
                        ) else {
                            continue;
                        };
                        let (d2, _) = point_to_seg_dist_sq_2d(sx, sy, ax, ay, bx, by);
                        if d2 <= radius_sq && d2 < poly_best_d2 {
                            poly_best_d2 = d2;
                        }
                    }
                    if poly_best_d2 <= radius_sq && best.as_ref().is_none_or(|b| poly_best_d2 < b.0)
                    {
                        let eid = u64::from(feat.id).max((feat_idx + 1) as u64);
                        let verts: Vec<Vec3> = ring
                            .iter()
                            .enumerate()
                            .map(|(i, p)| {
                                Vec3::new(p.x, p.y, feat.exterior_vertex_z(i, layer.elevation_z))
                            })
                            .collect();
                        let poly = Polyline3D {
                            vertices: verts,
                            closed: true,
                            layer: layer.name.clone(),
                            string_id: Some(feat.label.clone()),
                        };
                        best = Some((poly_best_d2, layer.id.clone(), eid, poly));
                    }
                }
            }
        }

        Ok(best.map(|(_, lid, eid, poly)| (lid, eid, poly)))
    }

    /// Read-only extraction of a polyline (and optional `BoundaryPolygon` preserving holes
    /// when backed by `BoundaryFeature`) from any visible CAD layer.
    pub fn read_visible_boundary_geometry(
        &self,
        layer_id: &str,
        entity_id: u64,
    ) -> Result<(Polyline3D, Option<BoundaryPolygon>), AppError> {
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        if !bnd.is_displayed() {
            return Err(AppError::InvalidParameter(format!(
                "Boundary layer '{}' must be visible before picking.",
                bnd.name
            )));
        }

        if let Some(ref raw) = bnd.raw_data {
            if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
            {
                return Ok((polyline, None));
            }
            for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                let id = raw
                    .entity_ids
                    .polyline_ids
                    .get(poly_idx)
                    .copied()
                    .filter(|&v| v > 0)
                    .unwrap_or((poly_idx + 1) as u64);
                if id == entity_id {
                    return Ok((poly.clone(), None));
                }
            }
        }

        for (feat_idx, feat) in bnd.features.iter().enumerate() {
            let id = u64::from(feat.id).max((feat_idx + 1) as u64);
            if id == entity_id {
                let verts: Vec<Vec3> = feat
                    .polygon
                    .exterior
                    .iter()
                    .enumerate()
                    .map(|(i, p)| Vec3::new(p.x, p.y, feat.exterior_vertex_z(i, bnd.elevation_z)))
                    .collect();
                let poly = Polyline3D {
                    vertices: verts,
                    closed: true,
                    layer: bnd.name.clone(),
                    string_id: Some(feat.label.clone()),
                };
                return Ok((poly, Some(feat.polygon.clone())));
            }
        }

        Err(AppError::InvalidParameter(format!(
            "Boundary element #{entity_id} not found in visible layer '{}'.",
            bnd.name
        )))
    }

    // -------------------------------------------------------------------------
    // 1. Repair Data
    // -------------------------------------------------------------------------

    /// Remove consecutive duplicate vertices within `tolerance` on `entity_ids` in the
    /// active edit layer as ONE [`EditChangeSet`]. Returns total removed vertices.
    pub fn utilities_repair_duplicates_apply(
        &mut self,
        entity_ids: &[u64],
        tolerance: f64,
    ) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_for_utilities()?;
        if !tolerance.is_finite() || tolerance < 0.0 {
            let err = AppError::Geom(GeomError::InvalidTolerance(tolerance));
            self.edit.utilities_tool.error_message = Some(err.to_string());
            self.feedback.push(FeedbackLevel::Warn, err.to_string());
            return Err(err);
        }
        self.edit.utilities_tool.duplicate_tolerance_m = tolerance;
        self.edit.utilities_tool.error_message = None;

        let ids = self.resolve_dedup_polyline_ids(entity_ids);
        if ids.is_empty() {
            let msg = "Remove Duplicate Points: No polylines selected.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(0);
        }

        let captured = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut list = Vec::with_capacity(ids.len());
            for eid in ids {
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    list.push((eid, index, snap));
                }
            }
            list
        };

        let mut changes = Vec::new();
        let mut total_removed = 0usize;
        for (eid, index, before) in captured {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            let (cleaned, removed) = match remove_duplicate_points(polyline, tolerance) {
                Ok(res) => res,
                Err(err) => {
                    return Err(self.map_utilities_geom_error("Remove Duplicate Points", err));
                }
            };
            if removed > 0 {
                total_removed += removed;
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: eid,
                    index,
                    before: Some(before.clone()),
                    after: Some(EntitySnapshot::Polyline {
                        polyline: cleaned,
                        style: style.clone(),
                        metadata: metadata.clone(),
                    }),
                });
            }
        }

        if changes.is_empty() {
            let msg = format!(
                "Remove Duplicate Points: 0 duplicate vertices found within tolerance {tolerance:.6} m."
            );
            self.set_utilities_tool_prompt(msg);
            return Ok(0);
        }

        let modified_entities = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Remove Duplicate Points (-{total_removed} vertex(es))"),
            changes,
        })?;
        self.set_utilities_tool_prompt(format!(
            "Remove Duplicate Points: Removed {total_removed} duplicate vertex(es) across {modified_entities} element(s)."
        ));
        Ok(total_removed)
    }

    /// Inspect `entity_id` in the active edit layer for 2D XY self-intersections.
    ///
    /// - For closed polygons: populates `self_intersect_candidates` and returns candidate count.
    /// - For open strings: detects whether at least 1 self-intersection loop can be removed
    ///   and returns `removed_loop_count` (preparing `self_intersect_target_id` for commit).
    pub fn utilities_self_intersect_select(&mut self, entity_id: u64) -> Result<usize, AppError> {
        let (_, _, snap) = self.utilities_capture_active_polyline(entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snap else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{entity_id} is not a polyline."
            )));
        };

        self.edit.utilities_tool.self_intersect_candidates.clear();
        self.edit.utilities_tool.self_intersect_candidate_idx = 0;
        self.edit.utilities_tool.self_intersect_target_id = None;
        self.edit.utilities_tool.error_message = None;

        if polyline.closed {
            let cands = find_self_intersection_candidates(&polyline);
            let count = cands.len();
            if count == 0 {
                self.set_utilities_tool_prompt(format!(
                    "Remove Self-Intersections: No 2D XY self-intersections found on polygon #{entity_id}."
                ));
                return Ok(0);
            }
            self.edit.utilities_tool.self_intersect_candidates = cands;
            self.edit.utilities_tool.self_intersect_target_id = Some(entity_id);
            self.set_utilities_tool_prompt(format!(
                "Remove Self-Intersections (polygon #{entity_id}): {count} loop candidate(s). Press Space to cycle, click/Enter/Q to keep highlighted loop."
            ));
            Ok(count)
        } else {
            let (cleaned, loops) = match remove_open_string_self_intersections(&polyline) {
                Ok(res) => res,
                Err(err) => {
                    return Err(self.map_utilities_geom_error("Remove Self-Intersections", err));
                }
            };
            if loops == 0 {
                self.set_utilities_tool_prompt(format!(
                    "Remove Self-Intersections: No 2D XY self-intersections found on open string #{entity_id}."
                ));
                return Ok(0);
            }
            self.edit.utilities_tool.self_intersect_target_id = Some(entity_id);
            self.edit
                .utilities_tool
                .self_intersect_candidates
                .push(SelfIntersectionCandidate {
                    kept_polygon: cleaned,
                    intersection_point: polyline.vertices[0],
                });
            self.set_utilities_tool_prompt(format!(
                "Remove Self-Intersections (open string #{entity_id}): {loops} loop(s) detected. Click/Enter/Q to clean."
            ));
            Ok(loops)
        }
    }

    /// Cycle through `self_intersect_candidates` (`Space` bar) and return the active index.
    pub fn utilities_self_intersect_cycle(&mut self) -> usize {
        let len = self.edit.utilities_tool.self_intersect_candidates.len();
        if len == 0 {
            self.edit.utilities_tool.self_intersect_candidate_idx = 0;
            return 0;
        }
        let next = (self.edit.utilities_tool.self_intersect_candidate_idx + 1) % len;
        self.edit.utilities_tool.self_intersect_candidate_idx = next;
        if let Some(eid) = self.edit.utilities_tool.self_intersect_target_id {
            self.set_utilities_tool_prompt(format!(
                "Remove Self-Intersections (#{eid}): Candidate {}/{len} highlighted. Click/Enter/Q to apply.",
                next + 1
            ));
        }
        next
    }

    /// Commit the selected closed-polygon loop candidate (or open-string loop removal) as ONE
    /// [`EditChangeSet`]. Returns `Ok(false)` cleanly when no target/change is active.
    pub fn utilities_self_intersect_commit(&mut self) -> Result<bool, AppError> {
        let Some(entity_id) = self.edit.utilities_tool.self_intersect_target_id else {
            let msg = "Remove Self-Intersections: Pick a polyline first.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(false);
        };

        let (_, index, before) = self.utilities_capture_active_polyline(entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline, style.clone(), metadata.clone()),
            _ => return Ok(false),
        };

        let updated = if polyline.closed {
            let Some(cand) = self
                .edit
                .utilities_tool
                .active_self_intersect_candidate()
                .cloned()
            else {
                self.edit.utilities_tool.self_intersect_target_id = None;
                self.edit.utilities_tool.self_intersect_candidates.clear();
                self.edit.utilities_tool.self_intersect_candidate_idx = 0;
                self.set_utilities_tool_prompt(
                    "Remove Self-Intersections: No loop candidates available.",
                );
                return Ok(false);
            };
            cand.kept_polygon
        } else {
            let (cleaned, loops) = match remove_open_string_self_intersections(polyline) {
                Ok(res) => res,
                Err(err) => {
                    return Err(self.map_utilities_geom_error("Remove Self-Intersections", err));
                }
            };
            if loops == 0 {
                self.edit.utilities_tool.self_intersect_target_id = None;
                self.edit.utilities_tool.self_intersect_candidates.clear();
                self.edit.utilities_tool.self_intersect_candidate_idx = 0;
                self.set_utilities_tool_prompt(format!(
                    "Remove Self-Intersections: No loops to remove on #{entity_id}."
                ));
                return Ok(false);
            }
            cleaned
        };

        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };
        let changed = after != before;
        if changed {
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!("Remove Self-Intersections (#{entity_id})"),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                }],
            })?;
        }

        self.edit.utilities_tool.self_intersect_target_id = None;
        self.edit.utilities_tool.self_intersect_candidates.clear();
        self.edit.utilities_tool.self_intersect_candidate_idx = 0;
        self.set_utilities_tool_prompt(format!(
            "Remove Self-Intersections: Cleaned polyline #{entity_id}. Pick another polyline or Esc to exit."
        ));
        Ok(changed)
    }

    /// Compute the live preview for `Remove Embayed Sections` (`Automatic` mode), tracking
    /// original vertex indices across all iterative spike passes + embayed pass so
    /// `total_removed_count == applied_removed_count` exactly.
    pub fn utilities_embayed_auto_preview(&self, entity_ids: &[u64]) -> EmbayedAutoPreview {
        let mut preview = EmbayedAutoPreview::default();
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

        let max_neck = self.edit.utilities_tool.embayed_max_neck_width;
        if !max_neck.is_finite() || max_neck <= 0.0 {
            preview.warning = Some(format!(
                "Max Neck Width must be finite and > 0 (got {max_neck})."
            ));
            return preview;
        }
        let spike_angle_opt = if self.edit.utilities_tool.embayed_remove_spikes_first {
            let ang = self.edit.utilities_tool.embayed_spike_angle_deg;
            if !ang.is_finite() || ang <= 0.0 || ang > 180.0 {
                preview.warning = Some(format!(
                    "Remove Spikes angle must be finite and in (0, 180] (got {ang})."
                ));
                return preview;
            }
            Some(ang)
        } else {
            None
        };

        for eid in self.resolve_dedup_polyline_ids(entity_ids) {
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
            else {
                continue;
            };

            let spike_orig = if let Some(ang) = spike_angle_opt {
                match iterative_spike_original_indices(&polyline, ang) {
                    Ok(v) => v,
                    Err(GeomError::InsufficientVertices {
                        remaining,
                        minimum,
                        closed,
                    }) => {
                        preview.would_violate_guard = true;
                        let kind = if closed {
                            "Closed polygon"
                        } else {
                            "Open string"
                        };
                        preview.warning.get_or_insert_with(|| {
                            format!(
                                "Minimum Vertex Guard: {kind} #{eid} would have {remaining} vertex(es) (min {minimum})."
                            )
                        });
                        continue;
                    }
                    Err(err) => {
                        preview.warning.get_or_insert_with(|| err.to_string());
                        continue;
                    }
                }
            } else {
                Vec::new()
            };

            let regions = match detect_embayed_sections(&polyline, max_neck, spike_angle_opt) {
                Ok(r) => r,
                Err(GeomError::InsufficientVertices {
                    remaining,
                    minimum,
                    closed,
                }) => {
                    preview.would_violate_guard = true;
                    let kind = if closed {
                        "Closed polygon"
                    } else {
                        "Open string"
                    };
                    preview.warning.get_or_insert_with(|| {
                        format!(
                            "Minimum Vertex Guard: {kind} #{eid} would have {remaining} vertex(es) (min {minimum})."
                        )
                    });
                    continue;
                }
                Err(err) => {
                    preview.warning.get_or_insert_with(|| err.to_string());
                    continue;
                }
            };

            let mut all_removed: BTreeSet<usize> = spike_orig.into_iter().collect();
            for reg in &regions {
                for &idx in &reg.removed_indices {
                    all_removed.insert(idx);
                }
            }
            let min_v = min_vertices_for_polyline(polyline.closed);
            if polyline.vertices.len().saturating_sub(all_removed.len()) < min_v {
                preview.would_violate_guard = true;
            }
            if !all_removed.is_empty() {
                preview.total_removed_count += all_removed.len();
                preview
                    .per_entity_removed_indices
                    .push((eid, all_removed.into_iter().collect()));
            }
            if !regions.is_empty() {
                preview.per_entity_regions.push((eid, regions));
            }
        }

        preview
    }

    /// Apply `Remove Embayed Sections` (`Automatic` mode) across `entity_ids` in ONE
    /// [`EditChangeSet`]. Returns the exact total number of removed vertices (`spike + embayed`).
    pub fn utilities_embayed_auto_apply(&mut self, entity_ids: &[u64]) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_for_utilities()?;
        self.edit.utilities_tool.error_message = None;

        let max_neck = self.edit.utilities_tool.embayed_max_neck_width;
        if !max_neck.is_finite() || max_neck <= 0.0 {
            return Err(self.map_utilities_geom_error(
                "Remove Embayed Sections",
                GeomError::InvalidParameter(format!(
                    "max_neck_width must be finite and > 0, got {max_neck}"
                )),
            ));
        }
        let spike_angle_opt = if self.edit.utilities_tool.embayed_remove_spikes_first {
            let ang = self.edit.utilities_tool.embayed_spike_angle_deg;
            if !ang.is_finite() || ang <= 0.0 || ang > 180.0 {
                return Err(self.map_utilities_geom_error(
                    "Remove Embayed Sections",
                    GeomError::InvalidParameter(format!(
                        "spike angle must be finite and in (0, 180], got {ang}"
                    )),
                ));
            }
            Some(ang)
        } else {
            None
        };

        let ids = self.resolve_dedup_polyline_ids(entity_ids);
        if ids.is_empty() {
            let msg = "Remove Embayed Sections: No polylines selected.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(0);
        }

        let captured = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut list = Vec::with_capacity(ids.len());
            for eid in ids {
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    list.push((eid, index, snap));
                }
            }
            list
        };

        let mut changes = Vec::new();
        let mut total_removed = 0usize;
        for (eid, index, before) in captured {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            let (cleaned, removed) =
                match remove_embayed_sections_auto(polyline, max_neck, spike_angle_opt) {
                    Ok(res) => res,
                    Err(err) => {
                        return Err(self.map_utilities_geom_error("Remove Embayed Sections", err));
                    }
                };
            if removed > 0 {
                total_removed += removed;
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: eid,
                    index,
                    before: Some(before.clone()),
                    after: Some(EntitySnapshot::Polyline {
                        polyline: cleaned,
                        style: style.clone(),
                        metadata: metadata.clone(),
                    }),
                });
            }
        }

        if changes.is_empty() {
            self.set_utilities_tool_prompt(
                "Remove Embayed Sections: 0 embayed vertices detected.".to_string(),
            );
            return Ok(0);
        }

        let modified = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Remove Embayed Sections (-{total_removed} vertex(es))"),
            changes,
        })?;
        self.set_utilities_tool_prompt(format!(
            "Remove Embayed Sections: Removed {total_removed} vertex(es) across {modified} element(s)."
        ));
        Ok(total_removed)
    }

    /// Pick Start or End vertex for Manual `Remove Embayed Sections`.
    pub fn utilities_embayed_manual_pick(
        &mut self,
        entity_id: u64,
        vertex_idx: usize,
    ) -> Result<(), AppError> {
        let (_, _, snap) = self.utilities_capture_active_polyline(entity_id)?;
        let EntitySnapshot::Polyline { polyline, .. } = snap else {
            return Err(AppError::InvalidParameter(format!(
                "Entity #{entity_id} is not a polyline."
            )));
        };
        let n = polyline.vertices.len();
        if vertex_idx >= n {
            return Err(AppError::InvalidParameter(format!(
                "Vertex index {vertex_idx} out of bounds for polyline #{entity_id} ({n} vertices)."
            )));
        }
        self.edit.utilities_tool.error_message = None;

        let same_entity = self.edit.utilities_tool.embayed_manual_entity_id == Some(entity_id);
        let has_start = self.edit.utilities_tool.embayed_manual_start_idx.is_some();

        if !same_entity || !has_start {
            self.edit.utilities_tool.embayed_manual_entity_id = Some(entity_id);
            self.edit.utilities_tool.embayed_manual_start_idx = Some(vertex_idx);
            self.edit.utilities_tool.embayed_manual_end_idx = None;
            self.edit.utilities_tool.embayed_manual_keep_alternate = false;
            self.set_utilities_tool_prompt(format!(
                "Remove Embayed (Manual, #{entity_id}): Start vertex #{} set. Click End vertex.",
                vertex_idx + 1
            ));
        } else {
            let start_idx = self
                .edit
                .utilities_tool
                .embayed_manual_start_idx
                .unwrap_or(vertex_idx);
            if vertex_idx == start_idx {
                return Err(AppError::InvalidParameter(
                    "Manual embayed Start and End vertices must be distinct.".to_string(),
                ));
            }
            self.edit.utilities_tool.embayed_manual_end_idx = Some(vertex_idx);
            self.set_utilities_tool_prompt(format!(
                "Remove Embayed (Manual, #{entity_id}): Range #{} → #{} ready. Press Space to switch side, click/Enter/Q to apply.",
                start_idx + 1,
                vertex_idx + 1
            ));
        }
        Ok(())
    }

    /// Toggle which arc between Manual Start and End vertices will be deleted (`Space` bar).
    pub fn utilities_embayed_manual_toggle_side(&mut self) -> bool {
        let next = !self.edit.utilities_tool.embayed_manual_keep_alternate;
        self.edit.utilities_tool.embayed_manual_keep_alternate = next;
        if let (Some(eid), Some(s), Some(e)) = (
            self.edit.utilities_tool.embayed_manual_entity_id,
            self.edit.utilities_tool.embayed_manual_start_idx,
            self.edit.utilities_tool.embayed_manual_end_idx,
        ) {
            self.set_utilities_tool_prompt(format!(
                "Remove Embayed (Manual, #{eid}): Range #{} → #{} (alternate={next}). Click/Enter/Q to apply.",
                s + 1,
                e + 1
            ));
        }
        next
    }

    /// Preview vertex indices that would be removed by the pending Manual embayed selection.
    pub fn utilities_embayed_manual_preview_indices(&self) -> Option<(u64, Vec<usize>)> {
        let eid = self.edit.utilities_tool.embayed_manual_entity_id?;
        let start = self.edit.utilities_tool.embayed_manual_start_idx?;
        let end = self.edit.utilities_tool.embayed_manual_end_idx?;
        let (_, _, snap) = self.utilities_capture_active_polyline(eid).ok()?;
        let EntitySnapshot::Polyline { polyline, .. } = snap else {
            return None;
        };
        let n = polyline.vertices.len();
        if start >= n || end >= n || start == end {
            return None;
        }
        if !polyline.closed {
            let lo = start.min(end);
            let hi = start.max(end);
            return Some((eid, ((lo + 1)..hi).collect()));
        }
        let frame = LocalFrame::from_points(&polyline.vertices)?;
        let pts: Vec<havex_geom::Vec2> = polyline
            .vertices
            .iter()
            .map(|&v| frame.to_local_2d(v.xy()))
            .collect();
        let arc = |from: usize, to: usize| -> (f64, Vec<usize>) {
            let mut len = 0.0;
            let mut cur = from;
            let mut inter = Vec::new();
            for _ in 0..n {
                let nxt = (cur + 1) % n;
                len += pts[cur].distance(pts[nxt]);
                if nxt == to {
                    break;
                }
                inter.push(nxt);
                cur = nxt;
            }
            (len, inter)
        };
        let (fwd_len, fwd_inter) = arc(start, end);
        let (bwd_len, bwd_inter) = arc(end, start);
        let fwd_default = fwd_len <= bwd_len + CLOSED_ENDPOINT_EPS;
        let use_fwd = if self.edit.utilities_tool.embayed_manual_keep_alternate {
            !fwd_default
        } else {
            fwd_default
        };
        Some((eid, if use_fwd { fwd_inter } else { bwd_inter }))
    }

    /// Commit the pending Manual `Remove Embayed Sections` operation as ONE [`EditChangeSet`].
    pub fn utilities_embayed_manual_commit(&mut self) -> Result<bool, AppError> {
        let (Some(entity_id), Some(start_idx), Some(end_idx)) = (
            self.edit.utilities_tool.embayed_manual_entity_id,
            self.edit.utilities_tool.embayed_manual_start_idx,
            self.edit.utilities_tool.embayed_manual_end_idx,
        ) else {
            let msg = "Remove Embayed (Manual): Pick Start and End vertices first.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(false);
        };
        let keep_alternate = self.edit.utilities_tool.embayed_manual_keep_alternate;
        let (_, index, before) = self.utilities_capture_active_polyline(entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline, style.clone(), metadata.clone()),
            _ => return Ok(false),
        };

        let updated =
            match remove_embayed_section_manual(polyline, start_idx, end_idx, keep_alternate) {
                Ok(p) => p,
                Err(err) => {
                    return Err(
                        self.map_utilities_geom_error("Remove Embayed Sections (Manual)", err)
                    );
                }
            };

        let after = EntitySnapshot::Polyline {
            polyline: updated,
            style,
            metadata,
        };
        let changed = after != before;
        if changed {
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!(
                    "Remove Embayed Manual (#{} → #{})",
                    start_idx + 1,
                    end_idx + 1
                ),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                }],
            })?;
        }

        self.edit.utilities_tool.embayed_manual_entity_id = None;
        self.edit.utilities_tool.embayed_manual_start_idx = None;
        self.edit.utilities_tool.embayed_manual_end_idx = None;
        self.edit.utilities_tool.embayed_manual_keep_alternate = false;
        self.set_utilities_tool_prompt(format!(
            "Remove Embayed (Manual): Applied on #{entity_id}. Pick Start vertex for another section or Esc to exit."
        ));
        Ok(changed)
    }

    /// Compute live preview for `Remove Spikes`, tracking original vertex indices across all
    /// iterative passes so `total_removed_count == applied_removed_count` exactly.
    pub fn utilities_spikes_preview(
        &self,
        entity_ids: &[u64],
        max_angle_deg: f64,
    ) -> SpikesPreview {
        let mut preview = SpikesPreview::default();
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
        if !max_angle_deg.is_finite() || max_angle_deg <= 0.0 || max_angle_deg > 180.0 {
            preview.warning = Some(format!(
                "Max Spike Angle must be finite and in (0, 180] (got {max_angle_deg})."
            ));
            return preview;
        }

        for eid in self.resolve_dedup_polyline_ids(entity_ids) {
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
            else {
                continue;
            };
            match iterative_spike_original_indices(&polyline, max_angle_deg) {
                Ok(indices) => {
                    if !indices.is_empty() {
                        preview.total_removed_count += indices.len();
                        preview.per_entity_indices.push((eid, indices));
                    }
                }
                Err(GeomError::InsufficientVertices {
                    remaining,
                    minimum,
                    closed,
                }) => {
                    preview.would_violate_guard = true;
                    let kind = if closed {
                        "Closed polygon"
                    } else {
                        "Open string"
                    };
                    preview.warning.get_or_insert_with(|| {
                        format!(
                            "Minimum Vertex Guard: {kind} #{eid} would have {remaining} vertex(es) (min {minimum})."
                        )
                    });
                }
                Err(err) => {
                    preview.warning.get_or_insert_with(|| err.to_string());
                }
            }
        }
        preview
    }

    /// Apply iterative `Remove Spikes` across `entity_ids` in ONE [`EditChangeSet`].
    /// Returns the exact total number of removed spike vertices.
    pub fn utilities_spikes_apply(
        &mut self,
        entity_ids: &[u64],
        max_angle_deg: f64,
    ) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_for_utilities()?;
        self.edit.utilities_tool.spikes_max_angle_deg = max_angle_deg;
        self.edit.utilities_tool.error_message = None;

        if !max_angle_deg.is_finite() || max_angle_deg <= 0.0 || max_angle_deg > 180.0 {
            return Err(self.map_utilities_geom_error(
                "Remove Spikes",
                GeomError::InvalidParameter(format!(
                    "max_angle_deg must be finite and in (0, 180], got {max_angle_deg}"
                )),
            ));
        }

        let ids = self.resolve_dedup_polyline_ids(entity_ids);
        if ids.is_empty() {
            let msg = "Remove Spikes: No polylines selected.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(0);
        }

        let captured = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut list = Vec::with_capacity(ids.len());
            for eid in ids {
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    list.push((eid, index, snap));
                }
            }
            list
        };

        let mut changes = Vec::new();
        let mut total_removed = 0usize;
        for (eid, index, before) in captured {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            let (cleaned, removed) = match remove_spikes(polyline, max_angle_deg) {
                Ok(res) => res,
                Err(err) => {
                    return Err(self.map_utilities_geom_error("Remove Spikes", err));
                }
            };
            if removed > 0 {
                total_removed += removed;
                changes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: eid,
                    index,
                    before: Some(before.clone()),
                    after: Some(EntitySnapshot::Polyline {
                        polyline: cleaned,
                        style: style.clone(),
                        metadata: metadata.clone(),
                    }),
                });
            }
        }

        if changes.is_empty() {
            self.set_utilities_tool_prompt(format!(
                "Remove Spikes (< {max_angle_deg:.1}°): 0 spike vertices found."
            ));
            return Ok(0);
        }

        let modified = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Remove Spikes (< {max_angle_deg:.1}°, -{total_removed} vertex(es))"),
            changes,
        })?;
        self.set_utilities_tool_prompt(format!(
            "Remove Spikes: Removed {total_removed} spike vertex(es) across {modified} element(s)."
        ));
        Ok(total_removed)
    }

    // -------------------------------------------------------------------------
    // 2. Smooth String
    // -------------------------------------------------------------------------

    /// Apply fast default smoothing (`smooth_string_default`) on `entity_ids` in ONE
    /// [`EditChangeSet`], respecting `smooth_output_mode` (`UpdateExisting` vs `CreateNew`).
    pub fn utilities_smooth_string_apply(&mut self, entity_ids: &[u64]) -> Result<usize, AppError> {
        self.utilities_smooth_non_bezier_impl("Smooth String", entity_ids, |poly| {
            smooth_string_default(poly)
        })
    }

    /// Apply uniform B-spline approximation (`smooth_approximation`) on `entity_ids` in ONE
    /// [`EditChangeSet`], respecting `smooth_output_mode` (`UpdateExisting` vs `CreateNew`).
    pub fn utilities_smooth_approximation_apply(
        &mut self,
        entity_ids: &[u64],
    ) -> Result<usize, AppError> {
        let factor = self.edit.utilities_tool.smooth_sampling_factor;
        self.utilities_smooth_non_bezier_impl("Smooth Approximation", entity_ids, move |poly| {
            smooth_approximation(poly, factor)
        })
    }

    fn utilities_smooth_non_bezier_impl<F>(
        &mut self,
        tool_label: &str,
        entity_ids: &[u64],
        mut f: F,
    ) -> Result<usize, AppError>
    where
        F: FnMut(&Polyline3D) -> Result<Polyline3D, GeomError>,
    {
        let (active_id, active_name) = self.active_layer_name_for_utilities()?;
        self.edit.utilities_tool.error_message = None;
        let ids = self.resolve_dedup_polyline_ids(entity_ids);
        if ids.is_empty() {
            let msg = format!("{tool_label}: No polylines selected.");
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(0);
        }

        let output_mode = self.edit.utilities_tool.smooth_output_mode;
        let (captured, mut next_pl_idx) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut list = Vec::with_capacity(ids.len());
            for eid in ids {
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    list.push((eid, index, snap));
                }
            }
            (list, raw.strings.polylines.len())
        };

        let mut changes = Vec::new();
        for (eid, index, before) in captured {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            let mut smoothed = match f(polyline) {
                Ok(p) => p,
                Err(err) => {
                    return Err(self.map_utilities_geom_error(tool_label, err));
                }
            };
            smoothed.layer = active_name.clone();
            match output_mode {
                SmoothOutputMode::UpdateExisting => {
                    let after = EntitySnapshot::Polyline {
                        polyline: smoothed,
                        style: style.clone(),
                        metadata: metadata.clone(),
                    };
                    if after != before {
                        changes.push(EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id: eid,
                            index,
                            before: Some(before.clone()),
                            after: Some(after),
                        });
                    }
                }
                SmoothOutputMode::CreateNew => {
                    let new_id = self.allocate_utility_entity_id(&active_id)?;
                    changes.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id: new_id,
                        index: next_pl_idx,
                        before: None,
                        after: Some(EntitySnapshot::Polyline {
                            polyline: smoothed,
                            style: style.clone(),
                            metadata: metadata.clone(),
                        }),
                    });
                    next_pl_idx += 1;
                }
            }
        }

        if changes.is_empty() {
            self.set_utilities_tool_prompt(format!("{tool_label}: Geometry unchanged."));
            return Ok(0);
        }

        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("{tool_label} ({count} element(s))"),
            changes,
        })?;
        let verb = match output_mode {
            SmoothOutputMode::UpdateExisting => "Updated",
            SmoothOutputMode::CreateNew => "Created",
        };
        self.set_utilities_tool_prompt(format!("{tool_label}: {verb} {count} polyline(s)."));
        Ok(count)
    }

    /// Collect Bezier control points across `entity_ids` for live viewport preview when
    /// `bezier_output_control_points` is enabled.
    pub fn utilities_smooth_bezier_preview(&self, entity_ids: &[u64]) -> Vec<Vec3> {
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
        let sf = self.edit.utilities_tool.bezier_sample_factor;
        let mult = self.edit.utilities_tool.bezier_vertex_multiplier;
        let mut pts = Vec::new();
        for eid in self.resolve_dedup_polyline_ids(entity_ids) {
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
            else {
                continue;
            };
            if let Ok(res) = smooth_line_bezier(&polyline, sf, mult) {
                pts.extend(res.control_points);
            }
        }
        pts
    }

    /// Apply cubic Bezier smoothing (`smooth_line_bezier`) across `entity_ids` in ONE
    /// [`EditChangeSet`], returning `(modified_or_created_polylines, effective_multiplier)`.
    ///
    /// - Skips polylines exceeding `4093` vertices with `WARN` in Feedback Console; returns
    ///   `InvalidParameter` if zero polylines succeed.
    /// - If `bezier_output_control_points` is `true`, appends all Bezier control points as
    ///   `EditEntityKind::Point` entities inside the same `EditChangeSet`.
    pub fn utilities_smooth_bezier_apply(
        &mut self,
        entity_ids: &[u64],
    ) -> Result<(usize, usize), AppError> {
        let (active_id, active_name) = self.active_layer_name_for_utilities()?;
        self.edit.utilities_tool.error_message = None;

        let sf = self.edit.utilities_tool.bezier_sample_factor;
        let mult = self.edit.utilities_tool.bezier_vertex_multiplier;
        if !sf.is_finite() || sf <= 0.0 {
            return Err(self.map_utilities_geom_error(
                "Smooth Line Bezier",
                GeomError::InvalidParameter(format!(
                    "sample_factor must be finite and > 0, got {sf}"
                )),
            ));
        }
        if mult < 1 {
            return Err(self.map_utilities_geom_error(
                "Smooth Line Bezier",
                GeomError::InvalidParameter("vertex_multiplier must be >= 1".to_string()),
            ));
        }

        let ids = self.resolve_dedup_polyline_ids(entity_ids);
        if ids.is_empty() {
            let msg = "Smooth Line Bezier: No polylines selected.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok((0, 0));
        }

        let output_mode = self.edit.utilities_tool.smooth_output_mode;
        let emit_ctrl_pts = self.edit.utilities_tool.bezier_output_control_points;

        let (captured, mut next_pl_idx, mut next_pt_idx) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut list = Vec::with_capacity(ids.len());
            for eid in ids {
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    list.push((eid, index, snap));
                }
            }
            (list, raw.strings.polylines.len(), raw.points.points.len())
        };

        if captured.is_empty() {
            let msg = "Smooth Line Bezier: No matching polylines in active layer.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok((0, 0));
        }

        let mut poly_changes = Vec::new();
        let mut ctrl_points_to_add: Vec<(Vec3, Option<[f32; 4]>)> = Vec::new();
        let mut poly_count = 0usize;
        let mut min_effective_mult: Option<usize> = None;
        let mut last_skip_reason: Option<String> = None;

        for (eid, index, before) in captured {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            if polyline.vertices.len() > MAX_BEZIER_SMOOTH_VERTICES {
                let warn_msg = format!(
                    "Smooth Line Bezier: skipped polyline #{eid} ({} vertices exceeds {MAX_BEZIER_SMOOTH_VERTICES} limit).",
                    polyline.vertices.len()
                );
                self.feedback.push(FeedbackLevel::Warn, warn_msg.clone());
                last_skip_reason = Some(warn_msg);
                continue;
            }
            let mut res = match smooth_line_bezier(polyline, sf, mult) {
                Ok(r) => r,
                Err(err) => {
                    let warn_msg = format!("Smooth Line Bezier: skipped polyline #{eid} ({err}).");
                    self.feedback.push(FeedbackLevel::Warn, warn_msg.clone());
                    last_skip_reason = Some(warn_msg);
                    continue;
                }
            };

            min_effective_mult = Some(min_effective_mult.map_or(res.effective_multiplier, |m| {
                m.min(res.effective_multiplier)
            }));
            res.polyline.layer = active_name.clone();
            let pt_color = style.as_ref().and_then(|s| s.color);
            if emit_ctrl_pts {
                for cp in res.control_points {
                    ctrl_points_to_add.push((cp, pt_color));
                }
            }

            match output_mode {
                SmoothOutputMode::UpdateExisting => {
                    let after = EntitySnapshot::Polyline {
                        polyline: res.polyline,
                        style: style.clone(),
                        metadata: metadata.clone(),
                    };
                    if after != before {
                        poly_changes.push(EntityChange {
                            kind: EditEntityKind::Polyline,
                            entity_id: eid,
                            index,
                            before: Some(before.clone()),
                            after: Some(after),
                        });
                    }
                    poly_count += 1;
                }
                SmoothOutputMode::CreateNew => {
                    let new_id = self.allocate_utility_entity_id(&active_id)?;
                    poly_changes.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id: new_id,
                        index: next_pl_idx,
                        before: None,
                        after: Some(EntitySnapshot::Polyline {
                            polyline: res.polyline,
                            style: style.clone(),
                            metadata: metadata.clone(),
                        }),
                    });
                    next_pl_idx += 1;
                    poly_count += 1;
                }
            }
        }

        if poly_count == 0 {
            let err_msg = last_skip_reason.unwrap_or_else(|| {
                "Smooth Line Bezier: no polylines could be smoothed.".to_string()
            });
            self.edit.utilities_tool.error_message = Some(err_msg.clone());
            self.status_message = err_msg.clone();
            return Err(AppError::InvalidParameter(err_msg));
        }

        let mut changes = poly_changes;
        let ctrl_pt_count = ctrl_points_to_add.len();
        for (cp, color) in ctrl_points_to_add {
            let new_pt_id = self.allocate_utility_entity_id(&active_id)?;
            changes.push(EntityChange {
                kind: EditEntityKind::Point,
                entity_id: new_pt_id,
                index: next_pt_idx,
                before: None,
                after: Some(EntitySnapshot::Point {
                    position: cp,
                    layer: active_name.clone(),
                    color,
                    marker: None,
                    metadata: None,
                }),
            });
            next_pt_idx += 1;
        }

        let effective_mult = min_effective_mult.unwrap_or(mult);
        if changes.is_empty() {
            self.set_utilities_tool_prompt(
                "Smooth Line Bezier: Geometry unchanged (no changeset committed).",
            );
            return Ok((poly_count, effective_mult));
        }

        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!(
                "Smooth Line Bezier ({poly_count} string(s), mult={effective_mult}, +{ctrl_pt_count} ctrl pts)"
            ),
            changes,
        })?;
        self.set_utilities_tool_prompt(format!(
            "Smooth Line Bezier: Processed {poly_count} string(s) (effective multiplier={effective_mult}, +{ctrl_pt_count} control point(s))."
        ));
        Ok((poly_count, effective_mult))
    }

    /// `Ctrl+O` shortcut inside an active Edit Session:
    /// - If active-layer polylines are selected, immediately runs `utilities_smooth_string_apply`
    ///   in ONE `EditChangeSet`.
    /// - If selection is empty, activates `UtilitiesSmoothString` and logs `INFO`.
    pub fn trigger_smooth_string_shortcut(&mut self) -> Result<usize, AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "Start an edit session on a Hot .hvxgrp layer first.".to_string(),
            ));
        }
        let selected = self.active_layer_selected_polyline_ids();
        if selected.is_empty() {
            self.activate_utilities_tool(EditTool::UtilitiesSmoothString)?;
            self.feedback.push(
                FeedbackLevel::Info,
                "Smooth String (Ctrl+O): Selection is empty — select polyline(s) to smooth.",
            );
            return Ok(0);
        }
        self.utilities_smooth_string_apply(&selected)
    }

    // -------------------------------------------------------------------------
    // 3. Clip to Polygon
    // -------------------------------------------------------------------------

    /// Bind a visible closed polygon `(layer_id, entity_id)` (from any visible CAD layer,
    /// read-only) as the clipping boundary for `Clip to Polygon`.
    pub fn utilities_clip_set_boundary(
        &mut self,
        layer_id: &str,
        entity_id: u64,
    ) -> Result<(), AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        }
        let (poly, feat_poly) = self.read_visible_boundary_geometry(layer_id, entity_id)?;
        let bp = match feat_poly {
            Some(bp) => {
                if bp.exterior.len() < 3 || bp.area_2d() <= 1e-10 {
                    return Err(AppError::Geom(GeomError::InvalidBoundaryPolygon(
                        "boundary feature is degenerate".to_string(),
                    )));
                }
                bp
            }
            None => boundary_polygon_from_polyline(&poly)?,
        };
        let _ = bp;
        self.edit.utilities_tool.clip_boundary_ref = Some((layer_id.to_string(), entity_id));
        self.edit.utilities_tool.error_message = None;
        let layer_name = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .map(|b| b.name.as_str())
            .unwrap_or(layer_id);
        self.set_utilities_tool_prompt(format!(
            "Clip to Polygon: Boundary #{entity_id} from '{layer_name}' set. Choose mode and click Apply (Q to switch boundary)."
        ));
        Ok(())
    }

    /// Apply `Clip to Polygon` (`AllElements`, `SelectionSet`, or `FenceElements`) using
    /// `mode` (`DeleteOutside`, `DeleteInside`, or `KeepBoth`) in ONE [`EditChangeSet`].
    ///
    /// - Boundary layer (if non-active) remains strictly read-only.
    /// - If boundary lives in the active edit layer, the boundary entity itself is excluded
    ///   across all `ClipScope`s.
    /// - `Text` entities are untouched.
    /// - Returns the number of modified/split/deleted source elements.
    pub fn utilities_clip_apply(
        &mut self,
        scope: ClipScope,
        mode: ClipPolygonMode,
    ) -> Result<usize, AppError> {
        let (active_id, active_name) = self.active_layer_name_for_utilities()?;
        self.edit.utilities_tool.clip_mode = mode;
        self.edit.utilities_tool.error_message = None;

        let Some((bnd_layer_id, bnd_entity_id)) =
            self.edit.utilities_tool.clip_boundary_ref.clone()
        else {
            let msg = "Clip to Polygon: Pick a closed boundary polygon first.".to_string();
            self.edit.utilities_tool.error_message = Some(msg.clone());
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        };

        let (bnd_poly, feat_poly) =
            self.read_visible_boundary_geometry(&bnd_layer_id, bnd_entity_id)?;
        let boundary = match feat_poly {
            Some(bp) => bp,
            None => boundary_polygon_from_polyline(&bnd_poly)?,
        };

        let exclude_boundary_id = (bnd_layer_id == active_id).then_some(bnd_entity_id);

        let selected_entities = if scope == ClipScope::SelectionSet {
            self.collect_active_layer_selected_entities()?
        } else {
            Vec::new()
        };

        let (orig_pt_len, orig_pl_len, target_polylines, target_points) = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

            let mut pls = Vec::new();
            let mut pts = Vec::new();

            match scope {
                ClipScope::AllElements | ClipScope::FenceElements => {
                    for (idx, &eid) in raw.entity_ids.polyline_ids.iter().enumerate() {
                        if exclude_boundary_id == Some(eid) {
                            continue;
                        }
                        if let Some((index, snap)) =
                            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                        {
                            if scope == ClipScope::FenceElements {
                                if let EntitySnapshot::Polyline { ref polyline, .. } = snap {
                                    if !polyline_touches_or_inside_polygon_2d(polyline, &boundary) {
                                        continue;
                                    }
                                }
                            }
                            pls.push((eid, index, snap));
                        } else {
                            let _ = idx;
                        }
                    }
                    for &eid in &raw.entity_ids.point_ids {
                        if let Some((index, snap)) =
                            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, eid)
                        {
                            if scope == ClipScope::FenceElements {
                                if let EntitySnapshot::Point { position, .. } = snap {
                                    if !boundary.contains_point_2d(position.xy()) {
                                        continue;
                                    }
                                }
                            }
                            pts.push((eid, index, snap));
                        }
                    }
                }
                ClipScope::SelectionSet => {
                    for (kind, eid) in selected_entities {
                        match kind {
                            EditEntityKind::Polyline => {
                                if exclude_boundary_id == Some(eid) {
                                    continue;
                                }
                                if let Some((index, snap)) = EntitySnapshot::capture_from_raw(
                                    raw,
                                    EditEntityKind::Polyline,
                                    eid,
                                ) {
                                    pls.push((eid, index, snap));
                                }
                            }
                            EditEntityKind::Point => {
                                if let Some((index, snap)) = EntitySnapshot::capture_from_raw(
                                    raw,
                                    EditEntityKind::Point,
                                    eid,
                                ) {
                                    pts.push((eid, index, snap));
                                }
                            }
                            EditEntityKind::Text => {}
                        }
                    }
                }
            }

            (
                raw.points.points.len(),
                raw.strings.polylines.len(),
                pls,
                pts,
            )
        };

        let _ = orig_pt_len;
        let mut pt_deletes: Vec<EntityChange> = Vec::new();
        let mut pl_modifies: Vec<EntityChange> = Vec::new();
        let mut pl_deletes: Vec<EntityChange> = Vec::new();
        let mut pl_inserts_payload: Vec<(
            Polyline3D,
            Option<CadEntityStyle>,
            Option<havex_io::EntityMetadata>,
        )> = Vec::new();
        let mut affected_sources = 0usize;

        for (eid, index, before) in target_points {
            let EntitySnapshot::Point { position, .. } = &before else {
                continue;
            };
            if !clip_point_to_polygon_2d(*position, &boundary, mode) {
                pt_deletes.push(EntityChange {
                    kind: EditEntityKind::Point,
                    entity_id: eid,
                    index,
                    before: Some(before),
                    after: None,
                });
                affected_sources += 1;
            }
        }

        for (eid, index, before) in target_polylines {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            let pieces = match clip_polyline_to_polygon_2d(polyline, &boundary, mode) {
                Ok(p) => p,
                Err(err) => {
                    return Err(self.map_utilities_geom_error("Clip to Polygon", err));
                }
            };
            if pieces.is_empty() {
                pl_deletes.push(EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id: eid,
                    index,
                    before: Some(before.clone()),
                    after: None,
                });
                affected_sources += 1;
            } else if pieces.len() == 1 {
                let mut first = pieces[0].clone();
                first.layer = active_name.clone();
                if first != *polyline {
                    pl_modifies.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id: eid,
                        index,
                        before: Some(before.clone()),
                        after: Some(EntitySnapshot::Polyline {
                            polyline: first,
                            style: style.clone(),
                            metadata: metadata.clone(),
                        }),
                    });
                    affected_sources += 1;
                }
            } else {
                let mut iter = pieces.into_iter();
                if let Some(mut first) = iter.next() {
                    first.layer = active_name.clone();
                    pl_modifies.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id: eid,
                        index,
                        before: Some(before.clone()),
                        after: Some(EntitySnapshot::Polyline {
                            polyline: first,
                            style: style.clone(),
                            metadata: metadata.clone(),
                        }),
                    });
                }
                for mut extra in iter {
                    extra.layer = active_name.clone();
                    pl_inserts_payload.push((extra, style.clone(), metadata.clone()));
                }
                affected_sources += 1;
            }
        }

        // Strict EditChangeSet ordering per EditEntityKind:
        // Modifications -> Deletions (descending index) -> Insertions (from orig_len - deleted_count).
        pt_deletes.sort_by_key(|a| std::cmp::Reverse(a.index));
        pl_deletes.sort_by_key(|a| std::cmp::Reverse(a.index));

        let deleted_pl_count = pl_deletes.len();
        let insert_base_idx = orig_pl_len.saturating_sub(deleted_pl_count);
        let mut pl_inserts = Vec::with_capacity(pl_inserts_payload.len());
        for (k, (poly, style, metadata)) in pl_inserts_payload.into_iter().enumerate() {
            let new_id = self.allocate_utility_entity_id(&active_id)?;
            pl_inserts.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: new_id,
                index: insert_base_idx + k,
                before: None,
                after: Some(EntitySnapshot::Polyline {
                    polyline: poly,
                    style,
                    metadata,
                }),
            });
        }

        let mut changes = Vec::with_capacity(
            pt_deletes.len() + pl_modifies.len() + pl_deletes.len() + pl_inserts.len(),
        );
        changes.extend(pt_deletes);
        changes.extend(pl_modifies);
        changes.extend(pl_deletes);
        changes.extend(pl_inserts);

        if changes.is_empty() {
            self.set_utilities_tool_prompt(
                "Clip to Polygon: No elements affected (0 changes).".to_string(),
            );
            return Ok(0);
        }

        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Clip to Polygon ({affected_sources} element(s))"),
            changes,
        })?;
        self.set_utilities_tool_prompt(format!(
            "Clip to Polygon: Processed {affected_sources} element(s)."
        ));
        Ok(affected_sources)
    }

    // -------------------------------------------------------------------------
    // 4. Set to Boundary
    // -------------------------------------------------------------------------

    /// Bind a visible reference boundary polyline/polygon `(layer_id, entity_id)` (from any
    /// visible CAD layer, read-only) for `Set to Boundary`, `Trim to Boundary`, or `Extend to Boundary`.
    pub fn utilities_set_boundary_pick_reference(
        &mut self,
        layer_id: &str,
        entity_id: u64,
    ) -> Result<(), AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        }
        let (poly, _) = self.read_visible_boundary_geometry(layer_id, entity_id)?;
        if poly.vertices.len() < 2 {
            return Err(AppError::InvalidParameter(
                "Reference boundary must have at least 2 vertices.".to_string(),
            ));
        }
        self.edit.utilities_tool.set_boundary_ref = Some((layer_id.to_string(), entity_id));
        self.edit.utilities_tool.error_message = None;
        let layer_name = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .map(|b| b.name.as_str())
            .unwrap_or(layer_id);
        let prompt = match self.edit.utilities_tool.set_boundary_mode {
            SetBoundaryApplyMode::Interactive => format!(
                "Set to Boundary: Reference #{entity_id} from '{layer_name}' set. Click string/polygon side to trim/extend (Q switch boundary, Esc exit)."
            ),
            SetBoundaryApplyMode::All => format!(
                "Set to Boundary (All): Reference #{entity_id} from '{layer_name}' set. Select strings/polygons, click side reference point (or Apply), Q switch boundary."
            ),
        };
        self.set_utilities_tool_prompt(prompt);
        Ok(())
    }

    fn current_set_boundary_op(&self) -> SetBoundaryOp {
        match self.edit.active_tool {
            EditTool::UtilitiesTrimToBoundary => SetBoundaryOp::TrimOnly,
            EditTool::UtilitiesExtendToBoundary => SetBoundaryOp::ExtendOnly,
            _ => SetBoundaryOp::SetAuto,
        }
    }

    /// Apply `Set to Boundary` / `Trim to Boundary` / `Extend to Boundary` interactively on a
    /// single open string `entity_id` in the active edit layer, determining `StartSide` vs
    /// `EndSide` from `click_point` chainage along the string.
    ///
    /// Commits 1 [`EditChangeSet`] when modified and returns `Ok(true)`.
    pub fn utilities_set_boundary_interactive_click(
        &mut self,
        entity_id: u64,
        click_point: Vec3,
    ) -> Result<bool, AppError> {
        let (active_id, _) = self.active_layer_name_for_utilities()?;
        if !click_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Click point must be finite.".to_string(),
            ));
        }
        let Some((bnd_layer_id, bnd_entity_id)) = self.edit.utilities_tool.set_boundary_ref.clone()
        else {
            let msg = "Set to Boundary: Pick a reference boundary first.".to_string();
            self.edit.utilities_tool.error_message = Some(msg.clone());
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        };
        if bnd_layer_id == active_id && bnd_entity_id == entity_id {
            let msg = "Set to Boundary: Cannot trim/extend the boundary against itself.";
            self.feedback.push(FeedbackLevel::Warn, msg);
            self.status_message = msg.to_string();
            return Ok(false);
        }

        let (boundary, _) = self.read_visible_boundary_geometry(&bnd_layer_id, bnd_entity_id)?;
        let (_, index, before) = self.utilities_capture_active_polyline(entity_id)?;
        let (polyline, style, metadata) = match &before {
            EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } => (polyline, style.clone(), metadata.clone()),
            _ => return Ok(false),
        };
        let op = self.current_set_boundary_op();
        let z_mode = self.edit.utilities_tool.set_boundary_z_mode;
        let was_closed = polyline.closed;

        let pieces: Option<Vec<Polyline3D>> = if was_closed {
            if op == SetBoundaryOp::ExtendOnly {
                let msg = format!(
                    "Extend to Boundary: skipped closed polygon #{entity_id} (open string required)."
                );
                self.feedback.push(FeedbackLevel::Warn, msg.clone());
                self.status_message = msg;
                return Ok(false);
            }
            match trim_closed_polygon_to_boundary(polyline, &boundary, click_point, op, z_mode) {
                Ok(opt) => opt.map(|p| vec![p]),
                Err(err) => {
                    return Err(self.map_utilities_geom_error("Set to Boundary", err));
                }
            }
        } else {
            let side = polyline_chainage_side(polyline, click_point);
            match set_open_polyline_at_point_to_boundary(
                polyline,
                &boundary,
                click_point,
                side,
                op,
                z_mode,
            ) {
                Ok(opt) => opt,
                Err(err) => {
                    return Err(self.map_utilities_geom_error("Set to Boundary", err));
                }
            }
        };

        let Some(mut pieces) = pieces else {
            let prompt = if was_closed {
                format!(
                    "Set to Boundary: Polygon #{entity_id} needs at least 2 boundary intersections to trim."
                )
            } else {
                format!("Set to Boundary: No applicable intersection for string #{entity_id}.")
            };
            self.set_utilities_tool_prompt(prompt);
            return Ok(false);
        };

        if pieces.is_empty() {
            self.apply_changeset_to_active_layer(EditChangeSet {
                label: format!("Set to Boundary (remove #{entity_id})"),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index,
                    before: Some(before),
                    after: None,
                }],
            })?;
            self.set_utilities_tool_prompt(format!(
                "Set to Boundary: Trimmed remaining span — removed element #{entity_id}. Click another element or Esc to exit."
            ));
            return Ok(true);
        }

        let first = pieces.remove(0);
        let after_first = EntitySnapshot::Polyline {
            polyline: first,
            style: style.clone(),
            metadata: metadata.clone(),
        };
        if pieces.is_empty() && after_first == before {
            return Ok(false);
        }

        let orig_pl_len = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .map(|r| r.strings.polylines.len())
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

        let mut changes = vec![EntityChange {
            kind: EditEntityKind::Polyline,
            entity_id,
            index,
            before: Some(before),
            after: Some(after_first),
        }];

        let split_count = pieces.len();
        for (k, extra) in pieces.into_iter().enumerate() {
            let new_id = self.allocate_utility_entity_id(&active_id)?;
            changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: new_id,
                index: orig_pl_len + k,
                before: None,
                after: Some(EntitySnapshot::Polyline {
                    polyline: extra,
                    style: style.clone(),
                    metadata: metadata.clone(),
                }),
            });
        }

        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Set to Boundary (#{entity_id})"),
            changes,
        })?;
        let done_prompt = if was_closed {
            format!(
                "Set to Boundary: Trimmed polygon #{entity_id} to open line. Click another element or Esc to exit."
            )
        } else if split_count > 0 {
            format!(
                "Set to Boundary: Trimmed interior span of string #{entity_id} into {} open lines. Click another element or Esc to exit.",
                split_count + 1
            )
        } else {
            format!(
                "Set to Boundary: Updated string #{entity_id}. Click another element or Esc to exit."
            )
        };
        self.set_utilities_tool_prompt(done_prompt);
        Ok(true)
    }

    /// Apply `Set to Boundary` / `Trim to Boundary` / `Extend to Boundary` across all
    /// `entity_ids` in ONE [`EditChangeSet`], picking `StartSide` vs `EndSide` per open string
    /// by nearest endpoint to `side_reference_point` (`dist(ref, v[0]) <= dist(ref, v[n-1])`).
    ///
    /// Rejects `> 1000` intersections with `WARN` before mutating.
    pub fn utilities_set_boundary_all_apply(
        &mut self,
        entity_ids: &[u64],
        side_reference_point: Vec3,
    ) -> Result<usize, AppError> {
        let (active_id, _) = self.active_layer_name_for_utilities()?;
        self.edit.utilities_tool.error_message = None;

        if !side_reference_point.is_finite() {
            return Err(AppError::InvalidParameter(
                "Side reference point must be finite.".to_string(),
            ));
        }
        let Some((bnd_layer_id, bnd_entity_id)) = self.edit.utilities_tool.set_boundary_ref.clone()
        else {
            let msg = "Set to Boundary: Pick a reference boundary first.".to_string();
            self.edit.utilities_tool.error_message = Some(msg.clone());
            self.feedback.push(FeedbackLevel::Warn, msg.clone());
            return Err(AppError::InvalidParameter(msg));
        };

        let (boundary, _) = self.read_visible_boundary_geometry(&bnd_layer_id, bnd_entity_id)?;
        let exclude_id = (bnd_layer_id == active_id).then_some(bnd_entity_id);
        let ids = self.resolve_dedup_polyline_ids(entity_ids);
        if ids.is_empty() {
            let msg = "Set to Boundary: No open strings selected.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Info, msg);
            return Ok(0);
        }

        let captured = {
            let raw = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .and_then(|b| b.raw_data.as_ref())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let mut list = Vec::with_capacity(ids.len());
            for eid in ids {
                if exclude_id == Some(eid) {
                    continue;
                }
                if let Some((index, snap)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
                {
                    list.push((eid, index, snap));
                }
            }
            list
        };

        let op = self.current_set_boundary_op();
        let z_mode = self.edit.utilities_tool.set_boundary_z_mode;
        let mut changes = Vec::new();
        let mut closed_skipped = 0usize;

        for (eid, index, before) in captured {
            let EntitySnapshot::Polyline {
                polyline,
                style,
                metadata,
            } = &before
            else {
                continue;
            };
            let res = if polyline.closed {
                if op == SetBoundaryOp::ExtendOnly {
                    closed_skipped += 1;
                    continue;
                }
                match trim_closed_polygon_to_boundary(
                    polyline,
                    &boundary,
                    side_reference_point,
                    op,
                    z_mode,
                ) {
                    Ok(opt) => opt,
                    Err(err) => {
                        return Err(self.map_utilities_geom_error("Set to Boundary", err));
                    }
                }
            } else {
                let side = nearest_endpoint_side(polyline, side_reference_point);
                match set_polyline_to_boundary(polyline, &boundary, side, op, z_mode) {
                    Ok(opt) => opt,
                    Err(err) => {
                        return Err(self.map_utilities_geom_error("Set to Boundary", err));
                    }
                }
            };
            if let Some(updated) = res {
                let after = EntitySnapshot::Polyline {
                    polyline: updated,
                    style: style.clone(),
                    metadata: metadata.clone(),
                };
                if after != before {
                    changes.push(EntityChange {
                        kind: EditEntityKind::Polyline,
                        entity_id: eid,
                        index,
                        before: Some(before.clone()),
                        after: Some(after),
                    });
                }
            }
        }

        if closed_skipped > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!("Extend to Boundary: skipped {closed_skipped} closed polygon(s) (open strings required)."),
            );
        }

        if changes.is_empty() {
            self.set_utilities_tool_prompt(
                "Set to Boundary: No intersections/extensions applied (0 changes).".to_string(),
            );
            return Ok(0);
        }

        let modified = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Set to Boundary ({modified} element(s))"),
            changes,
        })?;
        self.set_utilities_tool_prompt(format!("Set to Boundary: Updated {modified} element(s)."));
        Ok(modified)
    }

    // -------------------------------------------------------------------------
    // Viewport Screen-Space Drivers
    // -------------------------------------------------------------------------

    /// Switch/re-pick the active boundary reference (`Q` key) during `Clip to Polygon` or
    /// `Set to Boundary`.
    pub fn utilities_tool_switch_boundary(&mut self) -> bool {
        match self.edit.active_tool {
            EditTool::UtilitiesClipToPolygon
            | EditTool::UtilitiesClipSelectionSet
            | EditTool::UtilitiesClipFenceElements => {
                self.edit.utilities_tool.clip_boundary_ref = None;
                self.set_utilities_tool_prompt(
                    "Clip to Polygon: Boundary cleared — click a new closed boundary polygon on any visible layer.",
                );
                true
            }
            EditTool::UtilitiesSetToBoundary
            | EditTool::UtilitiesTrimToBoundary
            | EditTool::UtilitiesExtendToBoundary => {
                self.edit.utilities_tool.set_boundary_ref = None;
                self.set_utilities_tool_prompt(
                    "Set to Boundary: Reference cleared — click a new boundary line/polygon on any visible layer.",
                );
                true
            }
            _ => false,
        }
    }

    /// Handle `Space` bar during active `Utilities` tools (`Remove Self-Intersections` candidate
    /// cycling or Manual `Remove Embayed Sections` side toggle).
    pub fn utilities_tool_space_key(&mut self) -> bool {
        match self.edit.active_tool {
            EditTool::UtilitiesRepairSelfIntersections => {
                if !self
                    .edit
                    .utilities_tool
                    .self_intersect_candidates
                    .is_empty()
                {
                    self.utilities_self_intersect_cycle();
                    return true;
                }
                false
            }
            EditTool::UtilitiesRepairEmbayed
                if self.edit.utilities_tool.embayed_mode == EmbayedRepairMode::Manual =>
            {
                if self.edit.utilities_tool.embayed_manual_end_idx.is_some() {
                    self.utilities_embayed_manual_toggle_side();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Handle `Enter` or `Q` confirmation in `Remove Self-Intersections` or Manual `Remove Embayed`.
    pub fn utilities_tool_confirm_key(&mut self) -> Result<bool, AppError> {
        match self.edit.active_tool {
            EditTool::UtilitiesRepairSelfIntersections => self.utilities_self_intersect_commit(),
            EditTool::UtilitiesRepairEmbayed
                if self.edit.utilities_tool.embayed_mode == EmbayedRepairMode::Manual =>
            {
                self.utilities_embayed_manual_commit()
            }
            _ => Ok(false),
        }
    }

    /// Handle a primary left-click in the 3D viewport while a `Utilities` tool is active.
    pub fn utilities_tool_click_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        snap_mode: SnapQueryMode,
    ) -> Result<bool, AppError> {
        let tool = self.edit.active_tool;
        if !tool.is_utilities_tool() {
            return Ok(false);
        }

        match tool {
            EditTool::UtilitiesRepairDuplicates => {
                let Some((eid, _, _, _)) =
                    self.points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                else {
                    self.status_message = "No polyline found at click in active layer.".to_string();
                    return Ok(false);
                };
                let tol = self.edit.utilities_tool.duplicate_tolerance_m;
                let removed = self.utilities_repair_duplicates_apply(&[eid], tol)?;
                Ok(removed > 0)
            }
            EditTool::UtilitiesRepairSelfIntersections => {
                if self.edit.utilities_tool.self_intersect_target_id.is_some() {
                    return self.utilities_self_intersect_commit();
                }
                let Some((eid, _, _, _)) =
                    self.points_pick_segment_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                else {
                    self.status_message = "No polyline found at click in active layer.".to_string();
                    return Ok(false);
                };
                let count = self.utilities_self_intersect_select(eid)?;
                Ok(count > 0)
            }
            EditTool::UtilitiesRepairEmbayed => {
                if self.edit.utilities_tool.embayed_mode != EmbayedRepairMode::Manual {
                    return Ok(false);
                }
                if self.edit.utilities_tool.embayed_manual_end_idx.is_some() {
                    return self.utilities_embayed_manual_commit();
                }
                let Some((eid, v_idx, _)) =
                    self.points_pick_vertex_at_screen(screen_x, screen_y, viewport_w, viewport_h)
                else {
                    self.status_message = "No vertex found at click in active layer.".to_string();
                    return Ok(false);
                };
                self.utilities_embayed_manual_pick(eid, v_idx)?;
                Ok(true)
            }
            EditTool::UtilitiesClipToPolygon
            | EditTool::UtilitiesClipSelectionSet
            | EditTool::UtilitiesClipFenceElements => {
                let Some((lid, eid, _)) = self
                    .pick_visible_boundary_at_screen(screen_x, screen_y, viewport_w, viewport_h)?
                else {
                    self.status_message = "No visible boundary polygon found at click.".to_string();
                    return Ok(false);
                };
                self.utilities_clip_set_boundary(&lid, eid)?;
                Ok(true)
            }
            EditTool::UtilitiesSetToBoundary
            | EditTool::UtilitiesTrimToBoundary
            | EditTool::UtilitiesExtendToBoundary => {
                if self.edit.utilities_tool.set_boundary_ref.is_none() {
                    let Some((lid, eid, _)) = self.pick_visible_boundary_at_screen(
                        screen_x, screen_y, viewport_w, viewport_h,
                    )?
                    else {
                        self.status_message =
                            "No visible boundary polyline found at click.".to_string();
                        return Ok(false);
                    };
                    self.utilities_set_boundary_pick_reference(&lid, eid)?;
                    return Ok(true);
                }
                match self.edit.utilities_tool.set_boundary_mode {
                    SetBoundaryApplyMode::Interactive => {
                        let Some((eid, _, _, anchor)) = self.points_pick_segment_at_screen(
                            screen_x, screen_y, viewport_w, viewport_h,
                        ) else {
                            self.status_message =
                                "No open string segment found at click in active layer."
                                    .to_string();
                            return Ok(false);
                        };
                        self.utilities_set_boundary_interactive_click(eid, anchor)
                    }
                    SetBoundaryApplyMode::All => {
                        let ids = self.active_layer_selected_polyline_ids();
                        if ids.is_empty() {
                            self.status_message =
                                "Select open strings in the active layer before clicking side."
                                    .to_string();
                            return Ok(false);
                        }
                        let ref_pt = if let Some(picked) = self.resolve_analyse_pick_screen_f64(
                            screen_x, screen_y, viewport_w, viewport_h, snap_mode,
                        )? {
                            picked.position
                        } else {
                            let ray = self
                                .camera
                                .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
                            let Some(p) = intersect_ray_plane_z0(ray)? else {
                                return Ok(false);
                            };
                            p
                        };
                        let modified = self.utilities_set_boundary_all_apply(&ids, ref_pt)?;
                        Ok(modified > 0)
                    }
                }
            }
            _ => Ok(false),
        }
    }
}
