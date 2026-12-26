use std::collections::{HashMap, HashSet};

use havex_geom::{
    compute_element_statistics, point_matches_fence_2d, polyline_edges_match_fence_2d,
    polyline_matches_fence_2d, Aabb3, ElementStatistics, Vec2, Vec3,
};
use havex_render::{Frustum64, LineGeometry, LineKind, LineStyle};

use super::{AppError, AppState, FeedbackLevel, InteractionMode, PickBoxMode};

pub const ELEMENT_INSPECT_OVERLAY_ID: &str = "__havex_element_inspect_overlay__";
pub const VIEWPORT_SELECTION_OVERLAY_ID: &str = "__havex_viewport_selection_overlay__";
pub const DEFAULT_DUPLICATE_TOL_M: f64 = 0.001;
/// Stationary cursor dwell delay before showing the floating hover element tooltip.
pub const HOVER_TOOLTIP_DWELL_SECS: f64 = 1.0;
/// Cap on 2D screen-space vertex dots drawn for normal-mode selection to preserve 60 FPS.
pub const MAX_SELECTION_VERTEX_DOTS: usize = 4000;
const HOVER_MOVE_EPS_PX: f32 = 0.5;
const ELEMENT_PICK_RADIUS_PX: f64 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InspectedElementKind {
    Point,
    Line,
    Polygon,
    Text,
    TinTriangle,
}

impl InspectedElementKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Point => "POINTS",
            Self::Line => "LINES",
            Self::Polygon => "POLYGONS",
            Self::Text => "TEXT",
            Self::TinTriangle => "TIN TRIANGLE",
        }
    }

    pub const fn title_label(self) -> &'static str {
        match self {
            Self::Point => "Points",
            Self::Line => "Lines",
            Self::Polygon => "Polygons",
            Self::Text => "Text",
            Self::TinTriangle => "TIN Triangle",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ElementDetailsTab {
    #[default]
    Vertices,
    Attributes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ElementStatsTab {
    #[default]
    Element,
    Polygon,
    Duplicates,
}

/// Snapshot of a picked viewport CAD or TIN element for Element Details & Element Statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectedElement {
    pub file_group: String,
    pub layer_name: String,
    pub layer_id: String,
    pub element_id: u64,
    pub kind: InspectedElementKind,
    pub closed: bool,
    pub vertices: Vec<Vec3>,
    pub hit_point: Vec3,
    pub line_color: Option<[f32; 4]>,
    pub line_style: Option<String>,
    pub line_weight_px: Option<f32>,
    pub annotation_kind: Option<String>,
    pub annotation_text: Option<String>,
    pub annotation_height: Option<f64>,
    pub annotation_rotation_deg: Option<f64>,
    pub stats: ElementStatistics,
}

/// Lightweight hover metadata for the MineScape-style floating element tooltip.
#[derive(Debug, Clone, PartialEq)]
pub struct HoverElementInfo {
    pub file_group: String,
    pub layer_name: String,
    pub layer_id: String,
    pub element_id: u64,
    pub kind: InspectedElementKind,
    pub hit_point: Vec3,
}

/// Stable identifier for a CAD element selected in normal (`Navigate`) viewport mode.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ViewportElementRef {
    pub layer_id: String,
    pub kind: InspectedElementKind,
    pub element_id: u64,
}

/// Role of a cached vertex dot on a selected CAD element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionDotKind {
    Normal,
    Start,
    End,
}

/// Floating dialog, hover tooltip & normal-mode selection state for viewport elements.
#[derive(Debug, Clone)]
pub struct ElementInspectState {
    pub selected: Option<InspectedElement>,
    pub show_details_window: bool,
    pub show_statistics_window: bool,
    pub details_tab: ElementDetailsTab,
    pub stats_tab: ElementStatsTab,
    pub duplicate_tol_m: f64,
    /// Element currently hovered under the viewport cursor (shown as floating tooltip).
    pub hover_element: Option<HoverElementInfo>,
    /// Elements selected in normal (`Navigate`) mode via click, Shift+click, or Shift/Ctrl box.
    pub selected_elements: Vec<ViewportElementRef>,
    /// Cached world-space vertex positions for selected elements (rebuilt only on selection/visibility change).
    pub selected_dot_cache: Vec<(Vec3, SelectionDotKind)>,
    /// Cached hover query signature to avoid re-scanning when pointer & camera are stationary.
    hover_cache_sig: Option<u64>,
    /// Last pointer screen position inside the viewport used to detect cursor stillness.
    hover_anchor_pos: Option<[f32; 2]>,
    /// Timestamp (seconds) since pointer stayed stationary at `hover_anchor_pos`.
    hover_still_since: Option<f64>,
}

impl Default for ElementInspectState {
    fn default() -> Self {
        Self {
            selected: None,
            show_details_window: false,
            show_statistics_window: false,
            details_tab: ElementDetailsTab::Vertices,
            stats_tab: ElementStatsTab::Element,
            duplicate_tol_m: DEFAULT_DUPLICATE_TOL_M,
            hover_element: None,
            selected_elements: Vec::new(),
            selected_dot_cache: Vec::new(),
            hover_cache_sig: None,
            hover_anchor_pos: None,
            hover_still_since: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum PickedCadEntity {
    Point { idx: usize },
    Polyline { idx: usize },
    Feature { idx: usize },
    Text { idx: usize },
}

struct CadEntityHit {
    layer_idx: usize,
    entity: PickedCadEntity,
    element_id: u64,
    kind: InspectedElementKind,
    hit_point: Vec3,
}

struct InspectedElementDraft {
    file_group: String,
    layer_name: String,
    layer_id: String,
    element_id: u64,
    kind: InspectedElementKind,
    closed: bool,
    vertices: Vec<Vec3>,
    hit_point: Vec3,
    line_color: Option<[f32; 4]>,
    line_style: Option<String>,
    line_weight_px: Option<f32>,
    annotation_kind: Option<String>,
    annotation_text: Option<String>,
    annotation_height: Option<f64>,
    annotation_rotation_deg: Option<f64>,
}

impl AppState {
    /// Current camera unit view direction in world coordinates (`target - eye`), if valid.
    pub fn camera_view_direction_world(&self) -> Option<Vec3> {
        let dir = self.camera.target_world() - self.camera.eye_world();
        let len = dir.length();
        if dir.is_finite() && len > 1e-12 {
            Some(dir.scale(1.0 / len))
        } else {
            None
        }
    }

    /// Recompute statistics (e.g. `Area View` after orbiting camera or changing duplicate tolerance).
    pub fn refresh_inspected_element_statistics(&mut self) {
        let view_dir = self.camera_view_direction_world();
        let tol = self.element_inspect.duplicate_tol_m;
        if let Some(el) = self.element_inspect.selected.as_mut() {
            if let Ok(stats) = compute_element_statistics(&el.vertices, el.closed, view_dir, tol) {
                el.stats = stats;
            }
        }
    }

    /// Sync inspected element GPU highlight overlay; call only when selection or window open state changes.
    pub fn sync_element_inspect_overlay(&mut self) {
        let keep_highlight =
            self.element_inspect.show_details_window || self.element_inspect.show_statistics_window;
        if !keep_highlight {
            self.line_manager
                .remove_layer_overlays(ELEMENT_INSPECT_OVERLAY_ID);
            return;
        }
        let Some(ref el) = self.element_inspect.selected else {
            self.line_manager
                .remove_layer_overlays(ELEMENT_INSPECT_OVERLAY_ID);
            return;
        };

        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let color = [0.25, 0.88, 1.0, 1.0];
        let style = LineStyle {
            width_px: 2.6,
            dash_pattern: [0.0; 4],
        };
        let mut geom = LineGeometry::default();
        let mut has_points = false;
        let mut cum = 0.0_f64;

        if el.vertices.len() >= 2 {
            for pair in el.vertices.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let d0 = cum as f32;
                cum += a.distance_3d(b);
                let d1 = cum as f32;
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
            if el.closed && el.vertices.len() >= 3 {
                if let (Some(&last), Some(&first)) = (el.vertices.last(), el.vertices.first()) {
                    let d0 = cum as f32;
                    cum += last.distance_3d(first);
                    let d1 = cum as f32;
                    geom.push_world_segment_styled(
                        [last.x, last.y, last.z],
                        [first.x, first.y, first.z],
                        origin,
                        color,
                        style,
                        d0,
                        d1,
                        &mut has_points,
                    );
                }
            }
        } else if let Some(&pt) = el.vertices.first() {
            // Small 3D crosshair around picked point / text anchor.
            let arm = (self.camera.distance * 0.012).clamp(0.25, 25.0);
            for (a, b) in [
                (
                    Vec3::new(pt.x - arm, pt.y, pt.z),
                    Vec3::new(pt.x + arm, pt.y, pt.z),
                ),
                (
                    Vec3::new(pt.x, pt.y - arm, pt.z),
                    Vec3::new(pt.x, pt.y + arm, pt.z),
                ),
            ] {
                geom.push_world_segment_styled(
                    [a.x, a.y, a.z],
                    [b.x, b.y, b.z],
                    origin,
                    color,
                    style,
                    0.0,
                    (2.0 * arm) as f32,
                    &mut has_points,
                );
            }
        }

        if has_points {
            self.line_manager.upsert_overlay(
                ELEMENT_INSPECT_OVERLAY_ID,
                LineKind::Boundary,
                geom,
                true,
            );
        } else {
            self.line_manager
                .remove_layer_overlays(ELEMENT_INSPECT_OVERLAY_ID);
        }
    }

    /// Rebuild cached GPU line overlay and vertex dot list for normal-mode `selected_elements`
    /// in O(N + M) time. Call whenever selection or boundary layer visibility changes.
    pub fn sync_viewport_selection_overlay(&mut self) {
        self.element_inspect.selected_dot_cache.clear();
        if !self.selection.selection_colors_enabled
            || self.element_inspect.selected_elements.is_empty()
        {
            self.line_manager
                .remove_layer_overlays(VIEWPORT_SELECTION_OVERLAY_ID);
            return;
        }

        let mut by_layer: HashMap<&str, HashSet<(InspectedElementKind, u64)>> = HashMap::new();
        for elem in &self.element_inspect.selected_elements {
            if self.selection.is_hidden(elem) {
                continue;
            }
            by_layer
                .entry(elem.layer_id.as_str())
                .or_default()
                .insert((elem.kind, elem.element_id));
        }

        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let color = [0.0, 1.0, 0.88, 1.0];
        let style = LineStyle {
            width_px: 3.0,
            dash_pattern: [0.0; 4],
        };
        let mut geom = LineGeometry::default();
        let mut has_lines = false;
        let mut dots = Vec::new();

        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            let Some(wanted) = by_layer.get(layer.id.as_str()) else {
                continue;
            };

            if let Some(ref raw) = layer.raw_data {
                for (idx, &pt) in raw.points.points.iter().enumerate() {
                    let id = raw
                        .entity_ids
                        .point_ids
                        .get(idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((idx + 1) as u64);
                    if wanted.contains(&(InspectedElementKind::Point, id))
                        && dots.len() < MAX_SELECTION_VERTEX_DOTS
                    {
                        dots.push((pt, SelectionDotKind::Normal));
                    }
                }
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    let id = raw
                        .entity_ids
                        .polyline_ids
                        .get(poly_idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((poly_idx + 1) as u64);
                    if !wanted.contains(&(InspectedElementKind::Line, id))
                        && !wanted.contains(&(InspectedElementKind::Polygon, id))
                    {
                        continue;
                    }
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    push_selection_polyline(
                        &poly.vertices,
                        is_closed,
                        origin,
                        color,
                        style,
                        &mut geom,
                        &mut has_lines,
                        &mut dots,
                    );
                }
            } else {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                    if !wanted.contains(&(InspectedElementKind::Polygon, id)) {
                        continue;
                    }
                    let verts: Vec<Vec3> = feat
                        .polygon
                        .exterior
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            Vec3::new(p.x, p.y, feat.exterior_vertex_z(i, layer.elevation_z))
                        })
                        .collect();
                    push_selection_polyline(
                        &verts,
                        true,
                        origin,
                        color,
                        style,
                        &mut geom,
                        &mut has_lines,
                        &mut dots,
                    );
                }
            }

            if layer.show_texts || layer.show_annotations {
                for (txt_idx, txt) in layer.texts.iter().enumerate() {
                    if txt.is_annotation() && !layer.show_annotations {
                        continue;
                    }
                    if !txt.is_annotation() && !layer.show_texts {
                        continue;
                    }
                    let id = layer
                        .raw_data
                        .as_ref()
                        .and_then(|r| r.entity_ids.text_ids.get(txt_idx).copied())
                        .filter(|&v| v > 0)
                        .unwrap_or((txt_idx + 1) as u64);
                    if wanted.contains(&(InspectedElementKind::Text, id))
                        && dots.len() < MAX_SELECTION_VERTEX_DOTS
                    {
                        dots.push((txt.position, SelectionDotKind::Normal));
                    }
                }
            }
        }

        self.element_inspect.selected_dot_cache = dots;
        if has_lines {
            self.line_manager.upsert_overlay(
                VIEWPORT_SELECTION_OVERLAY_ID,
                LineKind::Boundary,
                geom,
                true,
            );
        } else {
            self.line_manager
                .remove_layer_overlays(VIEWPORT_SELECTION_OVERLAY_ID);
        }
    }

    /// Pick the closest visible CAD or TIN element at screen pixel `(sx, sy)` in `f64`,
    /// populate `element_inspect.selected`, open the requested floating dialog, and log to Feedback.
    pub fn pick_element_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
        open_details: bool,
        open_statistics: bool,
    ) -> Result<bool, AppError> {
        let chosen = if let Some(hit) = self.find_nearest_cad_entity(sx, sy, vw, vh)? {
            self.build_draft_from_cad_hit(&hit)
        } else {
            self.pick_tin_triangle_draft(sx, sy, vw, vh)?
        };

        let Some(draft) = chosen else {
            self.status_message = "No element found under cursor.".to_string();
            return Ok(false);
        };

        let view_dir = self.camera_view_direction_world();
        let stats = compute_element_statistics(
            &draft.vertices,
            draft.closed,
            view_dir,
            self.element_inspect.duplicate_tol_m,
        )?;

        let element = InspectedElement {
            file_group: draft.file_group,
            layer_name: draft.layer_name,
            layer_id: draft.layer_id,
            element_id: draft.element_id,
            kind: draft.kind,
            closed: draft.closed,
            vertices: draft.vertices,
            hit_point: draft.hit_point,
            line_color: draft.line_color,
            line_style: draft.line_style,
            line_weight_px: draft.line_weight_px,
            annotation_kind: draft.annotation_kind,
            annotation_text: draft.annotation_text,
            annotation_height: draft.annotation_height,
            annotation_rotation_deg: draft.annotation_rotation_deg,
            stats,
        };

        // MineScape-style 1-line summary logged to Feedback console.
        let summary_line = format!(
            "ID:{} Object:{} Layer:{} X:{:.6} Y:{:.6} Z:{:.3}",
            element.element_id,
            element.kind.label(),
            element.layer_name,
            element.hit_point.x,
            element.hit_point.y,
            element.hit_point.z,
        );
        self.log_feedback(FeedbackLevel::Info, summary_line.clone());
        self.status_message = summary_line;

        self.element_inspect.selected = Some(element);
        if open_details {
            self.element_inspect.show_details_window = true;
        }
        if open_statistics {
            self.element_inspect.show_statistics_window = true;
        }
        self.sync_element_inspect_overlay();
        Ok(true)
    }

    /// Clear hover tooltip state (called when pointer leaves viewport or while orbiting/dragging).
    pub fn clear_hover_element(&mut self) {
        self.element_inspect.hover_element = None;
        self.element_inspect.hover_cache_sig = None;
        self.element_inspect.hover_anchor_pos = None;
        self.element_inspect.hover_still_since = None;
    }

    /// Track cursor stillness for the hover tooltip dwell delay.
    ///
    /// Returns `None` once the cursor has remained stationary for at least
    /// [`HOVER_TOOLTIP_DWELL_SECS`]; otherwise clears the visible tooltip and returns
    /// `Some(remaining_secs)` so the viewport can schedule a repaint.
    pub fn advance_hover_dwell(&mut self, sx: f32, sy: f32, now_secs: f64) -> Option<f64> {
        let same_spot = self
            .element_inspect
            .hover_anchor_pos
            .is_some_and(|[ax, ay]| (sx - ax).hypot(sy - ay) <= HOVER_MOVE_EPS_PX);
        if same_spot {
            let start = *self
                .element_inspect
                .hover_still_since
                .get_or_insert(now_secs);
            let elapsed = (now_secs - start).max(0.0);
            if elapsed >= HOVER_TOOLTIP_DWELL_SECS {
                return None;
            }
            self.element_inspect.hover_element = None;
            self.element_inspect.hover_cache_sig = None;
            Some(HOVER_TOOLTIP_DWELL_SECS - elapsed)
        } else {
            self.element_inspect.hover_anchor_pos = Some([sx, sy]);
            self.element_inspect.hover_still_since = Some(now_secs);
            self.element_inspect.hover_element = None;
            self.element_inspect.hover_cache_sig = None;
            Some(HOVER_TOOLTIP_DWELL_SECS)
        }
    }

    /// Clear all normal-mode selected viewport elements.
    pub fn clear_viewport_selection(&mut self) {
        if !self.element_inspect.selected_elements.is_empty() {
            self.snapshot_selection_history();
            self.element_inspect.selected_elements.clear();
            self.sync_viewport_selection_overlay();
            self.status_message = "Selection cleared.".to_string();
        }
    }

    /// Lightweight hover lookup for the MineScape-style floating tooltip (no vertex clone or stats).
    pub fn update_hover_element_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<(), AppError> {
        if vw <= 1.0 || vh <= 1.0 {
            self.clear_hover_element();
            return Ok(());
        }
        let include_tin_fallback = matches!(
            self.interaction_mode,
            InteractionMode::InspectElementDetails | InteractionMode::InspectElementStatistics
        );
        let sig = self.compute_hover_cache_signature(sx, sy, vw, vh, include_tin_fallback);
        if self.element_inspect.hover_cache_sig == Some(sig) {
            return Ok(());
        }
        let hit = self.find_nearest_cad_element_hover(sx, sy, vw, vh, include_tin_fallback)?;
        self.element_inspect.hover_element = hit;
        self.element_inspect.hover_cache_sig = Some(sig);
        Ok(())
    }

    /// Select, add (`Shift+Click`), or deselect (`Ctrl+Click`) a CAD element in normal (`Navigate`) mode.
    pub fn select_element_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
        add_shift: bool,
        remove_ctrl: bool,
    ) -> Result<usize, AppError> {
        let hit = self.find_nearest_cad_element_hover(sx, sy, vw, vh, false)?;
        let prev = self.element_inspect.selected_elements.clone();
        match hit {
            Some(info) => {
                // Expand click to all points sharing the same vertex group (`EntityMetadata.group`).
                let mut keys = vec![ViewportElementRef {
                    layer_id: info.layer_id.clone(),
                    kind: info.kind,
                    element_id: info.element_id,
                }];
                if info.kind == InspectedElementKind::Point {
                    if let Some(raw) = self
                        .boundaries
                        .iter()
                        .find(|b| b.id == info.layer_id)
                        .and_then(|b| b.raw_data.as_ref())
                    {
                        if let Some(grp) = raw
                            .entity_metadata(info.element_id)
                            .and_then(|m| m.group.as_deref())
                            .filter(|g| !g.is_empty())
                        {
                            for idx in 0..raw.points.points.len() {
                                let pid = raw
                                    .entity_ids
                                    .point_ids
                                    .get(idx)
                                    .copied()
                                    .filter(|&v| v > 0)
                                    .unwrap_or((idx + 1) as u64);
                                if pid == info.element_id {
                                    continue;
                                }
                                if raw.entity_metadata(pid).and_then(|m| m.group.as_deref())
                                    == Some(grp)
                                {
                                    let member = ViewportElementRef {
                                        layer_id: info.layer_id.clone(),
                                        kind: InspectedElementKind::Point,
                                        element_id: pid,
                                    };
                                    if !self.selection.is_hidden(&member) {
                                        keys.push(member);
                                    }
                                }
                            }
                        }
                    }
                }
                let selected = &mut self.element_inspect.selected_elements;
                if remove_ctrl {
                    selected.retain(|e| !keys.contains(e));
                } else if add_shift {
                    for key in keys {
                        if !selected.contains(&key) {
                            selected.push(key);
                        }
                    }
                } else {
                    selected.clear();
                    selected.extend(keys);
                }
            }
            None => {
                if !add_shift && !remove_ctrl {
                    self.element_inspect.selected_elements.clear();
                }
            }
        }
        let changed = self.element_inspect.selected_elements != prev;
        if changed {
            self.selection.last_selection = prev;
        }
        let count = self.element_inspect.selected_elements.len();
        self.sync_viewport_selection_overlay();
        if count == 0 {
            self.status_message = "Selection cleared.".to_string();
        } else {
            self.status_message = format!("Selected {count} element(s) (Esc to clear).");
        }
        Ok(count)
    }

    /// Marquee box select (`Shift+Drag`) or deselect (`Ctrl+Drag`) CAD elements in normal (`Navigate`) mode.
    /// Respects global `selection.fence_mode` (`Inside` / `Crossing`) and skips `selection.hidden_elements`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_normal_select_box_screen_f64(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        vw: f64,
        vh: f64,
        mode: PickBoxMode,
    ) -> Result<usize, AppError> {
        if vw <= 1.0 || vh <= 1.0 {
            return Ok(0);
        }
        let fence_mode = self.selection.fence_mode;
        if fence_mode.is_empty() {
            self.status_message =
                "Box select: both Inside and Crossing are OFF — no elements matched.".to_string();
            return Ok(0);
        }
        let aspect = vw / vh;
        let vp = self
            .camera
            .view_proj_reverse_z_f64(aspect)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        let frustum = self
            .camera
            .frustum_f64(aspect)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);
        let box_fence = [
            Vec2::new(min_x, min_y),
            Vec2::new(max_x, min_y),
            Vec2::new(max_x, max_y),
            Vec2::new(min_x, max_y),
        ];

        let mut matched: Vec<ViewportElementRef> = Vec::new();
        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            if !aabb_visible_in_frustum(layer.bounds_aabb, origin, &frustum) {
                continue;
            }
            if let Some(ref raw) = layer.raw_data {
                // 1. CAD Points
                for (idx, &pt) in raw.points.points.iter().enumerate() {
                    let id = raw
                        .entity_ids
                        .point_ids
                        .get(idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((idx + 1) as u64);
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Point,
                        element_id: id,
                    };
                    if self.selection.is_hidden(&key) {
                        continue;
                    }
                    if let Some((px, py, _)) = project_world_to_screen_f64(vp, origin, pt, vw, vh) {
                        if point_matches_fence_2d(Vec2::new(px, py), &box_fence, fence_mode) {
                            matched.push(key);
                        }
                    }
                }

                // 2. CAD Polylines / Polygons
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    let id = raw
                        .entity_ids
                        .polyline_ids
                        .get(poly_idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((poly_idx + 1) as u64);
                    let kind = if is_closed {
                        InspectedElementKind::Polygon
                    } else {
                        InspectedElementKind::Line
                    };
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind,
                        element_id: id,
                    };
                    if self.selection.is_hidden(&key) {
                        continue;
                    }
                    let screen_verts: Vec<Vec2> = poly
                        .vertices
                        .iter()
                        .filter_map(|&v| {
                            project_world_to_screen_f64(vp, origin, v, vw, vh)
                                .map(|(px, py, _)| Vec2::new(px, py))
                        })
                        .collect();
                    let edit_edge_only = self.is_edit_session_active();
                    let matches_box = if edit_edge_only {
                        polyline_edges_match_fence_2d(
                            &screen_verts,
                            is_closed,
                            &box_fence,
                            fence_mode,
                        )
                    } else {
                        polyline_matches_fence_2d(&screen_verts, is_closed, &box_fence, fence_mode)
                    };
                    if screen_verts.len() >= 2 && matches_box {
                        matched.push(key);
                    }
                }
            } else if !layer.features.is_empty() {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let ring = &feat.polygon.exterior;
                    if ring.len() < 3 {
                        continue;
                    }
                    let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Polygon,
                        element_id: id,
                    };
                    if self.selection.is_hidden(&key) {
                        continue;
                    }
                    let screen_verts: Vec<Vec2> = ring
                        .iter()
                        .enumerate()
                        .filter_map(|(i, p)| {
                            let z = feat.exterior_vertex_z(i, layer.elevation_z);
                            project_world_to_screen_f64(vp, origin, Vec3::new(p.x, p.y, z), vw, vh)
                                .map(|(px, py, _)| Vec2::new(px, py))
                        })
                        .collect();
                    let edit_edge_only = self.is_edit_session_active();
                    let matches_box = if edit_edge_only {
                        polyline_edges_match_fence_2d(&screen_verts, true, &box_fence, fence_mode)
                    } else {
                        polyline_matches_fence_2d(&screen_verts, true, &box_fence, fence_mode)
                    };
                    if screen_verts.len() >= 3 && matches_box {
                        matched.push(key);
                    }
                }
            }

            // 3. CAD Text / Annotations
            if layer.show_texts || layer.show_annotations {
                for (txt_idx, txt) in layer.texts.iter().enumerate() {
                    if txt.is_annotation() && !layer.show_annotations {
                        continue;
                    }
                    if !txt.is_annotation() && !layer.show_texts {
                        continue;
                    }
                    let id = layer
                        .raw_data
                        .as_ref()
                        .and_then(|r| r.entity_ids.text_ids.get(txt_idx).copied())
                        .filter(|&v| v > 0)
                        .unwrap_or((txt_idx + 1) as u64);
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Text,
                        element_id: id,
                    };
                    if self.selection.is_hidden(&key) {
                        continue;
                    }
                    if let Some((px, py, _)) =
                        project_world_to_screen_f64(vp, origin, txt.position, vw, vh)
                    {
                        if point_matches_fence_2d(Vec2::new(px, py), &box_fence, fence_mode) {
                            matched.push(key);
                        }
                    }
                }
            }
        }

        let prev = self.element_inspect.selected_elements.clone();
        let mut changed = 0usize;
        let selected = &mut self.element_inspect.selected_elements;
        for key in matched {
            match mode {
                PickBoxMode::Add => {
                    if !selected.contains(&key) {
                        selected.push(key);
                        changed += 1;
                    }
                }
                PickBoxMode::Remove => {
                    if let Some(pos) = selected.iter().position(|e| e == &key) {
                        selected.remove(pos);
                        changed += 1;
                    }
                }
            }
        }
        if changed > 0 {
            self.selection.last_selection = prev;
        }
        let total = self.element_inspect.selected_elements.len();
        self.sync_viewport_selection_overlay();
        let verb = match mode {
            PickBoxMode::Add => "Selected",
            PickBoxMode::Remove => "Deselected",
        };
        self.status_message =
            format!("{verb} {changed} element(s) via box ({total} selected — Esc to clear).");
        Ok(changed)
    }

    /// Resolve a selected [`ViewportElementRef`] to its world-space vertices and closed flag.
    /// Returns `None` if the layer is hidden or gone.
    pub fn resolve_selected_element_vertices(
        &self,
        elem: &ViewportElementRef,
    ) -> Option<(Vec<Vec3>, bool)> {
        let layer = self.boundaries.iter().find(|b| b.id == elem.layer_id)?;
        if !layer.is_displayed() {
            return None;
        }
        match elem.kind {
            InspectedElementKind::Point => {
                let raw = layer.raw_data.as_ref()?;
                for (idx, &pt) in raw.points.points.iter().enumerate() {
                    let id = raw
                        .entity_ids
                        .point_ids
                        .get(idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((idx + 1) as u64);
                    if id == elem.element_id {
                        return Some((vec![pt], false));
                    }
                }
                None
            }
            InspectedElementKind::Line | InspectedElementKind::Polygon => {
                if let Some(ref raw) = layer.raw_data {
                    for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                        let id = raw
                            .entity_ids
                            .polyline_ids
                            .get(poly_idx)
                            .copied()
                            .filter(|&v| v > 0)
                            .unwrap_or((poly_idx + 1) as u64);
                        if id == elem.element_id {
                            let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                            return Some((poly.vertices.clone(), is_closed));
                        }
                    }
                } else {
                    for (feat_idx, feat) in layer.features.iter().enumerate() {
                        let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                        if id == elem.element_id {
                            let verts: Vec<Vec3> = feat
                                .polygon
                                .exterior
                                .iter()
                                .enumerate()
                                .map(|(i, p)| {
                                    Vec3::new(
                                        p.x,
                                        p.y,
                                        feat.exterior_vertex_z(i, layer.elevation_z),
                                    )
                                })
                                .collect();
                            return Some((verts, true));
                        }
                    }
                }
                None
            }
            InspectedElementKind::Text => {
                for (txt_idx, txt) in layer.texts.iter().enumerate() {
                    let id = layer
                        .raw_data
                        .as_ref()
                        .and_then(|r| r.entity_ids.text_ids.get(txt_idx).copied())
                        .filter(|&v| v > 0)
                        .unwrap_or((txt_idx + 1) as u64);
                    if id == elem.element_id {
                        return Some((vec![txt.position], false));
                    }
                }
                None
            }
            InspectedElementKind::TinTriangle => None,
        }
    }

    fn compute_hover_cache_signature(
        &self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
        include_tin_fallback: bool,
    ) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut h = DefaultHasher::new();
        (sx.round() as i32).hash(&mut h);
        (sy.round() as i32).hash(&mut h);
        (vw.round() as i32).hash(&mut h);
        (vh.round() as i32).hash(&mut h);
        self.camera.yaw_rad.to_bits().hash(&mut h);
        self.camera.pitch_rad.to_bits().hash(&mut h);
        self.camera.distance.to_bits().hash(&mut h);
        let t = self.camera.target_world();
        t.x.to_bits().hash(&mut h);
        t.y.to_bits().hash(&mut h);
        t.z.to_bits().hash(&mut h);
        include_tin_fallback.hash(&mut h);
        self.selection.hidden_elements.len().hash(&mut h);
        self.boundaries.len().hash(&mut h);
        for b in &self.boundaries {
            b.is_displayed().hash(&mut h);
            b.show_texts.hash(&mut h);
            b.show_annotations.hash(&mut h);
        }
        h.finish()
    }

    /// Single canonical CAD entity picker shared by hover tooltip, normal click, and Element Details/Statistics.
    fn find_nearest_cad_entity(
        &self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<CadEntityHit>, AppError> {
        if vw <= 1.0 || vh <= 1.0 {
            return Ok(None);
        }
        let aspect = vw / vh;
        let vp = self
            .camera
            .view_proj_reverse_z_f64(aspect)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        let frustum = self
            .camera
            .frustum_f64(aspect)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let radius_px = self.analyse.snap_radius_px.max(ELEMENT_PICK_RADIUS_PX);
        let radius_sq = radius_px * radius_px;

        let mut best_point_or_text: Option<(f64, f64, CadEntityHit)> = None;
        let mut best_line_or_poly: Option<(f64, f64, CadEntityHit)> = None;

        for (layer_idx, layer) in self.boundaries.iter().enumerate() {
            if !layer.is_displayed() {
                continue;
            }
            if !aabb_visible_in_frustum(layer.bounds_aabb, origin, &frustum) {
                continue;
            }

            if let Some(ref raw) = layer.raw_data {
                // 1. CAD Points
                for (idx, &pt) in raw.points.points.iter().enumerate() {
                    let id = raw
                        .entity_ids
                        .point_ids
                        .get(idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((idx + 1) as u64);
                    if self
                        .selection
                        .is_entity_hidden(&layer.id, InspectedElementKind::Point, id)
                    {
                        continue;
                    }
                    if let Some((px, py, depth)) =
                        project_world_to_screen_f64(vp, origin, pt, vw, vh)
                    {
                        let d2 = (px - sx).powi(2) + (py - sy).powi(2);
                        if d2 <= radius_sq && is_better_hit(&best_point_or_text, d2, depth) {
                            best_point_or_text = Some((
                                d2,
                                depth,
                                CadEntityHit {
                                    layer_idx,
                                    entity: PickedCadEntity::Point { idx },
                                    element_id: id,
                                    kind: InspectedElementKind::Point,
                                    hit_point: pt,
                                },
                            ));
                        }
                    }
                }

                // 2. CAD Polylines / Polygons
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let id = raw
                        .entity_ids
                        .polyline_ids
                        .get(poly_idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((poly_idx + 1) as u64);
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    let kind = if is_closed {
                        InspectedElementKind::Polygon
                    } else {
                        InspectedElementKind::Line
                    };
                    if self.selection.is_entity_hidden(&layer.id, kind, id) {
                        continue;
                    }
                    let seg_count = if poly.closed && poly.vertices.len() >= 3 {
                        poly.vertices.len()
                    } else {
                        poly.vertices.len() - 1
                    };
                    let mut poly_best: Option<(f64, f64, Vec3)> = None;
                    for s in 0..seg_count {
                        let a = poly.vertices[s];
                        let b = poly.vertices[(s + 1) % poly.vertices.len()];
                        let Some((ax, ay, az)) = project_world_to_screen_f64(vp, origin, a, vw, vh)
                        else {
                            continue;
                        };
                        let Some((bx, by, bz)) = project_world_to_screen_f64(vp, origin, b, vw, vh)
                        else {
                            continue;
                        };
                        let (d2, t) = point_to_segment_dist_sq_2d(sx, sy, ax, ay, bx, by);
                        if d2 <= radius_sq {
                            let depth = az + (bz - az) * t;
                            if is_better_hit(&poly_best, d2, depth) {
                                let hit = Vec3::new(
                                    a.x + (b.x - a.x) * t,
                                    a.y + (b.y - a.y) * t,
                                    a.z + (b.z - a.z) * t,
                                );
                                poly_best = Some((d2, depth, hit));
                            }
                        }
                    }
                    if let Some((d2, depth, hit_point)) = poly_best {
                        if is_better_hit(&best_line_or_poly, d2, depth) {
                            best_line_or_poly = Some((
                                d2,
                                depth,
                                CadEntityHit {
                                    layer_idx,
                                    entity: PickedCadEntity::Polyline { idx: poly_idx },
                                    element_id: id,
                                    kind,
                                    hit_point,
                                },
                            ));
                        }
                    }
                }
            } else if !layer.features.is_empty() {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let ring = &feat.polygon.exterior;
                    if ring.len() < 3 {
                        continue;
                    }
                    let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                    if self
                        .selection
                        .is_entity_hidden(&layer.id, InspectedElementKind::Polygon, id)
                    {
                        continue;
                    }
                    let mut poly_best: Option<(f64, f64, Vec3)> = None;
                    for s in 0..ring.len() {
                        let a2 = ring[s];
                        let b2 = ring[(s + 1) % ring.len()];
                        let az = feat.exterior_vertex_z(s, layer.elevation_z);
                        let bz = feat.exterior_vertex_z((s + 1) % ring.len(), layer.elevation_z);
                        let a = Vec3::new(a2.x, a2.y, az);
                        let b = Vec3::new(b2.x, b2.y, bz);
                        let Some((ax, ay, az_ndc)) =
                            project_world_to_screen_f64(vp, origin, a, vw, vh)
                        else {
                            continue;
                        };
                        let Some((bx, by, bz_ndc)) =
                            project_world_to_screen_f64(vp, origin, b, vw, vh)
                        else {
                            continue;
                        };
                        let (d2, t) = point_to_segment_dist_sq_2d(sx, sy, ax, ay, bx, by);
                        if d2 <= radius_sq {
                            let depth = az_ndc + (bz_ndc - az_ndc) * t;
                            if is_better_hit(&poly_best, d2, depth) {
                                let hit = Vec3::new(
                                    a.x + (b.x - a.x) * t,
                                    a.y + (b.y - a.y) * t,
                                    a.z + (b.z - a.z) * t,
                                );
                                poly_best = Some((d2, depth, hit));
                            }
                        }
                    }
                    if let Some((d2, depth, hit_point)) = poly_best {
                        if is_better_hit(&best_line_or_poly, d2, depth) {
                            let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                            best_line_or_poly = Some((
                                d2,
                                depth,
                                CadEntityHit {
                                    layer_idx,
                                    entity: PickedCadEntity::Feature { idx: feat_idx },
                                    element_id: id,
                                    kind: InspectedElementKind::Polygon,
                                    hit_point,
                                },
                            ));
                        }
                    }
                }
            }

            // 3. CAD Text / Annotations
            if layer.show_texts || layer.show_annotations {
                for (txt_idx, txt) in layer.texts.iter().enumerate() {
                    if txt.is_annotation() && !layer.show_annotations {
                        continue;
                    }
                    if !txt.is_annotation() && !layer.show_texts {
                        continue;
                    }
                    let id = layer
                        .raw_data
                        .as_ref()
                        .and_then(|r| r.entity_ids.text_ids.get(txt_idx).copied())
                        .filter(|&v| v > 0)
                        .unwrap_or((txt_idx + 1) as u64);
                    if self
                        .selection
                        .is_entity_hidden(&layer.id, InspectedElementKind::Text, id)
                    {
                        continue;
                    }
                    if let Some((px, py, depth)) =
                        project_world_to_screen_f64(vp, origin, txt.position, vw, vh)
                    {
                        let d2 = (px - sx).powi(2) + (py - sy).powi(2);
                        if d2 <= radius_sq && is_better_hit(&best_point_or_text, d2, depth) {
                            best_point_or_text = Some((
                                d2,
                                depth,
                                CadEntityHit {
                                    layer_idx,
                                    entity: PickedCadEntity::Text { idx: txt_idx },
                                    element_id: id,
                                    kind: InspectedElementKind::Text,
                                    hit_point: txt.position,
                                },
                            ));
                        }
                    }
                }
            }
        }

        Ok(best_point_or_text
            .or(best_line_or_poly)
            .map(|(_, _, hit)| hit))
    }

    fn build_draft_from_cad_hit(&self, hit: &CadEntityHit) -> Option<InspectedElementDraft> {
        let layer = self.boundaries.get(hit.layer_idx)?;
        let file_group = layer_file_group_label(layer);

        match hit.entity {
            PickedCadEntity::Point { idx } => {
                let raw = layer.raw_data.as_ref()?;
                let &pt = raw.points.points.get(idx)?;
                let color = raw
                    .point_colors
                    .get(idx)
                    .copied()
                    .flatten()
                    .unwrap_or(layer.color);
                Some(InspectedElementDraft {
                    file_group,
                    layer_name: layer.name.clone(),
                    layer_id: layer.id.clone(),
                    element_id: hit.element_id,
                    kind: InspectedElementKind::Point,
                    closed: false,
                    vertices: vec![pt],
                    hit_point: hit.hit_point,
                    line_color: Some(color),
                    line_style: None,
                    line_weight_px: None,
                    annotation_kind: None,
                    annotation_text: None,
                    annotation_height: None,
                    annotation_rotation_deg: None,
                })
            }
            PickedCadEntity::Polyline { idx } => {
                let raw = layer.raw_data.as_ref()?;
                let poly = raw.strings.polylines.get(idx)?;
                let ent_style = raw.polyline_styles.get(idx).and_then(|s| s.as_ref());
                let color = if layer.use_entity_styles {
                    ent_style.and_then(|s| s.color).unwrap_or(layer.color)
                } else {
                    layer.color
                };
                let ltype = if layer.use_entity_styles {
                    ent_style
                        .and_then(|s| s.linetype.as_ref())
                        .unwrap_or(&layer.linetype)
                } else {
                    &layer.linetype
                };
                let weight = if layer.use_entity_styles {
                    ent_style
                        .and_then(|s| s.lineweight_mm)
                        .unwrap_or(layer.line_width_px)
                } else {
                    layer.line_width_px
                };
                let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                Some(InspectedElementDraft {
                    file_group,
                    layer_name: layer.name.clone(),
                    layer_id: layer.id.clone(),
                    element_id: hit.element_id,
                    kind: hit.kind,
                    closed: is_closed,
                    vertices: poly.vertices.clone(),
                    hit_point: hit.hit_point,
                    line_color: Some(color),
                    line_style: Some(ltype.display_label().to_string()),
                    line_weight_px: Some(weight),
                    annotation_kind: None,
                    annotation_text: None,
                    annotation_height: None,
                    annotation_rotation_deg: None,
                })
            }
            PickedCadEntity::Feature { idx } => {
                let feat = layer.features.get(idx)?;
                let vertices: Vec<Vec3> = feat
                    .polygon
                    .exterior
                    .iter()
                    .enumerate()
                    .map(|(i, p)| Vec3::new(p.x, p.y, feat.exterior_vertex_z(i, layer.elevation_z)))
                    .collect();
                Some(InspectedElementDraft {
                    file_group,
                    layer_name: layer.name.clone(),
                    layer_id: layer.id.clone(),
                    element_id: hit.element_id,
                    kind: InspectedElementKind::Polygon,
                    closed: true,
                    vertices,
                    hit_point: hit.hit_point,
                    line_color: Some(layer.color),
                    line_style: Some(layer.linetype.display_label().to_string()),
                    line_weight_px: Some(layer.line_width_px),
                    annotation_kind: None,
                    annotation_text: None,
                    annotation_height: None,
                    annotation_rotation_deg: None,
                })
            }
            PickedCadEntity::Text { idx } => {
                let txt = layer.texts.get(idx)?;
                Some(InspectedElementDraft {
                    file_group,
                    layer_name: layer.name.clone(),
                    layer_id: layer.id.clone(),
                    element_id: hit.element_id,
                    kind: InspectedElementKind::Text,
                    closed: false,
                    vertices: vec![txt.position],
                    hit_point: hit.hit_point,
                    line_color: Some(layer.color),
                    line_style: None,
                    line_weight_px: None,
                    annotation_kind: Some(format!("{:?}", txt.kind)),
                    annotation_text: Some(txt.text.clone()),
                    annotation_height: Some(txt.height),
                    annotation_rotation_deg: Some(txt.rotation_deg),
                })
            }
        }
    }

    pub(super) fn find_nearest_cad_element_hover(
        &self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
        include_tin_fallback: bool,
    ) -> Result<Option<HoverElementInfo>, AppError> {
        if let Some(hit) = self.find_nearest_cad_entity(sx, sy, vw, vh)? {
            let layer = &self.boundaries[hit.layer_idx];
            return Ok(Some(HoverElementInfo {
                file_group: layer_file_group_label(layer),
                layer_name: layer.name.clone(),
                layer_id: layer.id.clone(),
                element_id: hit.element_id,
                kind: hit.kind,
                hit_point: hit.hit_point,
            }));
        }

        if include_tin_fallback {
            if let Some(draft) = self.pick_tin_triangle_draft(sx, sy, vw, vh)? {
                return Ok(Some(HoverElementInfo {
                    file_group: draft.file_group,
                    layer_name: draft.layer_name,
                    layer_id: draft.layer_id,
                    element_id: draft.element_id,
                    kind: draft.kind,
                    hit_point: draft.hit_point,
                }));
            }
        }

        Ok(None)
    }

    /// Format full copy-ready report block for the currently inspected element and log to Feedback.
    pub fn report_inspected_element_to_feedback(&mut self) -> Option<String> {
        let el = self.element_inspect.selected.as_ref()?;
        let mut lines = Vec::new();
        lines.push(format!(
            "=== ELEMENT REPORT: {} (ID {}) ===",
            el.kind.title_label(),
            el.element_id
        ));
        lines.push(format!("File   : {}", el.file_group));
        lines.push(format!("Layer  : {}", el.layer_name));
        lines.push(format!(
            "Count  : {} vertices ({})",
            el.stats.vertex_count,
            if el.stats.closed { "Closed" } else { "Open" }
        ));
        if let Some(x) = el.stats.x {
            lines.push(format!(
                "X (E)  : Min={:.3} (#{}) | Max={:.3} (#{}) | Avg={:.3}",
                x.min, x.min_vertex, x.max, x.max_vertex, x.average
            ));
        }
        if let Some(y) = el.stats.y {
            lines.push(format!(
                "Y (N)  : Min={:.3} (#{}) | Max={:.3} (#{}) | Avg={:.3}",
                y.min, y.min_vertex, y.max, y.max_vertex, y.average
            ));
        }
        if let Some(z) = el.stats.z {
            lines.push(format!(
                "Z (RL) : Min={:.3} (#{}) | Max={:.3} (#{}) | Avg={:.3}",
                z.min, z.min_vertex, z.max, z.max_vertex, z.average
            ));
        }
        lines.push(format!(
            "Length : Total={:.3} m | Horiz={:.3} m | Vert={:.3} m",
            el.stats.total_length_3d, el.stats.horizontal_length_2d, el.stats.vertical_length
        ));
        if let Some(area) = el.stats.area_plan_m2 {
            lines.push(format!("Area Plan     : {area:.3} m²"));
        }
        if let Some(area) = el.stats.area_view_m2 {
            lines.push(format!("Area View     : {area:.3} m²"));
        }
        if let Some(area) = el.stats.area_in_plane_m2 {
            lines.push(format!("Area in Plane : {area:.3} m²"));
        }
        if let Some(c) = el.stats.weighted_centre {
            lines.push(format!(
                "Weighted Ctr  : ({:.3}, {:.3}, {:.3})",
                c.x, c.y, c.z
            ));
        }
        if !el.stats.duplicates.is_empty() {
            lines.push(format!(
                "Duplicates    : {} (tol {:.4} m)",
                el.stats.duplicates.len(),
                self.element_inspect.duplicate_tol_m
            ));
        }
        let block = lines.join("\n");
        self.log_feedback(FeedbackLevel::Result, block.clone());
        Some(block)
    }

    fn pick_tin_triangle_draft(
        &self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<InspectedElementDraft>, AppError> {
        let Some(hit) = self.pick_screen_f64(sx, sy, vw, vh)? else {
            return Ok(None);
        };
        let Some(surf) = self.surfaces.iter().find(|s| s.id == hit.layer_id) else {
            return Ok(None);
        };
        let Some(tin) = surf.active_tin() else {
            return Ok(None);
        };
        let Some(&tri) = tin.triangles.get(hit.triangle_index as usize) else {
            return Ok(None);
        };
        let (Some(&v0), Some(&v1), Some(&v2)) = (
            tin.vertices.get(tri[0] as usize),
            tin.vertices.get(tri[1] as usize),
            tin.vertices.get(tri[2] as usize),
        ) else {
            return Ok(None);
        };
        let file_group = surf
            .source_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "(Surface)".to_string());
        Ok(Some(InspectedElementDraft {
            file_group,
            layer_name: surf.name.clone(),
            layer_id: surf.id.clone(),
            element_id: (hit.triangle_index + 1) as u64,
            kind: InspectedElementKind::TinTriangle,
            closed: true,
            vertices: vec![
                Vec3::new(v0[0], v0[1], v0[2]),
                Vec3::new(v1[0], v1[1], v1[2]),
                Vec3::new(v2[0], v2[1], v2[2]),
            ],
            hit_point: hit.point,
            line_color: Some(surf.solid_color),
            line_style: Some("Solid".to_string()),
            line_weight_px: Some(1.0),
            annotation_kind: None,
            annotation_text: None,
            annotation_height: None,
            annotation_rotation_deg: None,
        }))
    }
}

#[allow(clippy::too_many_arguments)]
fn push_selection_polyline(
    vertices: &[Vec3],
    closed: bool,
    origin: [f64; 3],
    color: [f32; 4],
    style: LineStyle,
    geom: &mut LineGeometry,
    has_lines: &mut bool,
    dots: &mut Vec<(Vec3, SelectionDotKind)>,
) {
    if vertices.is_empty() {
        return;
    }
    let mut cum = 0.0_f64;
    if vertices.len() >= 2 {
        for pair in vertices.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let d0 = cum as f32;
            cum += a.distance_3d(b);
            let d1 = cum as f32;
            geom.push_world_segment_styled(
                [a.x, a.y, a.z],
                [b.x, b.y, b.z],
                origin,
                color,
                style,
                d0,
                d1,
                has_lines,
            );
        }
        if closed && vertices.len() >= 3 {
            if let (Some(&last), Some(&first)) = (vertices.last(), vertices.first()) {
                if last.distance_3d(first) > 1e-9 {
                    let d0 = cum as f32;
                    cum += last.distance_3d(first);
                    let d1 = cum as f32;
                    geom.push_world_segment_styled(
                        [last.x, last.y, last.z],
                        [first.x, first.y, first.z],
                        origin,
                        color,
                        style,
                        d0,
                        d1,
                        has_lines,
                    );
                }
            }
        }
    }
    let effective_len = if closed
        && vertices.len() >= 2
        && vertices
            .last()
            .zip(vertices.first())
            .is_some_and(|(l, f)| l.distance_3d(*f) <= 1e-9)
    {
        vertices.len() - 1
    } else {
        vertices.len()
    };
    for (idx, &v) in vertices.iter().take(effective_len).enumerate() {
        if dots.len() >= MAX_SELECTION_VERTEX_DOTS {
            break;
        }
        let kind = if idx == 0 {
            SelectionDotKind::Start
        } else if idx + 1 == effective_len {
            SelectionDotKind::End
        } else {
            SelectionDotKind::Normal
        };
        dots.push((v, kind));
    }
}

fn layer_file_group_label(layer: &super::BoundaryLayerState) -> String {
    layer
        .file_group_name
        .clone()
        .or_else(|| {
            layer
                .source_path
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "(Standalone)".to_string())
}

#[inline]
pub(super) fn is_polyline_closed(vertices: &[Vec3], explicit_closed: bool) -> bool {
    explicit_closed
        || (vertices.len() >= 4 && vertices[0].distance_3d(vertices[vertices.len() - 1]) <= 1e-9)
}

#[inline]
pub(super) fn aabb_visible_in_frustum(
    aabb: Option<Aabb3>,
    origin: [f64; 3],
    frustum: &Frustum64,
) -> bool {
    let Some(b) = aabb else {
        return true;
    };
    let min_rtc = [
        b.min.x - origin[0],
        b.min.y - origin[1],
        b.min.z - origin[2],
    ];
    let max_rtc = [
        b.max.x - origin[0],
        b.max.y - origin[1],
        b.max.z - origin[2],
    ];
    frustum.intersects_aabb_rtc(min_rtc, max_rtc)
}

#[inline]
pub(super) fn is_better_hit<T>(current: &Option<(f64, f64, T)>, dist_sq: f64, depth: f64) -> bool {
    match current {
        None => true,
        Some((best_d2, best_depth, _)) => {
            dist_sq + 1e-6 < *best_d2 || ((dist_sq - *best_d2).abs() <= 1e-6 && depth > *best_depth)
        }
    }
}

pub(super) fn project_world_to_screen_f64(
    vp: glam::DMat4,
    origin: [f64; 3],
    world: Vec3,
    vw: f64,
    vh: f64,
) -> Option<(f64, f64, f64)> {
    let rtc = glam::DVec4::new(
        world.x - origin[0],
        world.y - origin[1],
        world.z - origin[2],
        1.0,
    );
    let clip = vp * rtc;
    if clip.w.abs() <= 1e-12 {
        return None;
    }
    let inv_w = 1.0 / clip.w;
    let ndc_x = clip.x * inv_w;
    let ndc_y = clip.y * inv_w;
    let ndc_z = clip.z * inv_w;
    // Finite reverse-Z: near = 1.0, far = 0.0
    if !(0.0..=1.0).contains(&ndc_z) {
        return None;
    }
    let sx = (ndc_x * 0.5 + 0.5) * vw;
    let sy = (0.5 - ndc_y * 0.5) * vh;
    Some((sx, sy, ndc_z))
}

pub(super) fn point_to_segment_dist_sq_2d(
    px: f64,
    py: f64,
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
) -> (f64, f64) {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-12 {
        return ((px - ax).powi(2) + (py - ay).powi(2), 0.0);
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0);
    let cx = ax + abx * t;
    let cy = ay + aby * t;
    ((px - cx).powi(2) + (py - cy).powi(2), t)
}
