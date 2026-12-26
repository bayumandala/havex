//! Home › Selection state & engine (Slice SEL2):
//! - Global `FenceMatchMode` (`Inside` / `Crossing`) for Lasso, Polygon Fence,
//!   Polygon Element Fence, and normal marquee box selection.
//! - `LassoSettings` (`UseAllPoints` vs `FilterPolygon` + `Minimum Deviation`).
//! - Selection history (`last_selection`) and `Revert to Last Selection`.
//! - Non-destructive per-session `hidden_elements`, `Hide`, `Hide Layer`, `Remove Layer`
//!   (with dirty Edit Session confirmation guard), `Show` (isolate), `Pick Visible`
//!   (gray ghost overlay `__havex_hidden_ghost_overlay__`), and `All Visible`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use havex_domain::{
    CadMarkerStyle, FilterCriterionOp, FormSpecEnvelope, FormSpecPayload, SelectionFilterSpec,
    SelectionSetEntry, SelectionSetSpec, SPEC_FORM_SELECTION_FILTER, SPEC_FORM_SELECTION_SET,
    SPEC_SUBCATEGORY_SELECTION,
};
use havex_geom::{
    filter_lasso_points_2d, point_matches_fence_2d, point_matches_polygon_world_xy,
    polyline_matches_fence_2d, polyline_matches_polygon_world_xy, wildcard_match_ci,
    BoundaryPolygon, FenceMatchMode, Polyline3D, Vec2, Vec3,
};
use havex_io::{
    load_form_spec_from_path, load_form_spec_from_project, save_form_spec_to_path,
    save_form_spec_to_project, CadEntityStyle, EntityMetadata, LineTypePattern,
};
use havex_render::{LineGeometry, LineKind, LineStyle, PointGeometry};

use super::edit::{EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot};
use super::element_inspect::{
    aabb_visible_in_frustum, is_better_hit, is_polyline_closed, point_to_segment_dist_sq_2d,
    project_world_to_screen_f64, InspectedElementKind, ViewportElementRef,
};
use super::{
    boundary_vertex_key, build_cad_layer_lines, build_cad_layer_points, build_cad_layer_vertices,
    current_utc_iso8601, AppError, AppState, BoundaryLayerState, EditDirtyConfirmModal,
    FeedbackLevel, InteractionMode, PendingDirtyAction,
};

/// Internal GPU line overlay ID for hidden elements temporarily shown in gray during `Pick Visible`.
pub const HIDDEN_GHOST_OVERLAY_ID: &str = "__havex_hidden_ghost_overlay__";

/// Internal GPU point overlay ID for hidden point elements shown in gray during `Pick Visible`.
pub const HIDDEN_GHOST_POINTS_ID: &str = "__havex_hidden_ghost_points__";

/// Neutral gray color used to render hidden elements in `Pick Visible` mode.
pub const HIDDEN_GHOST_COLOR: [f32; 4] = [0.56, 0.59, 0.64, 0.90];

const PICK_VISIBLE_RADIUS_PX: f64 = 12.0;

/// Point retention policy for free-hand `Lasso Selection` (`Lasso Settings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LassoPointMode {
    #[default]
    UseAllPoints,
    FilterPolygon,
}

/// Settings for `Lasso Selection` opened via the `Selection` ribbon group Dialog Box Launcher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LassoSettings {
    pub point_mode: LassoPointMode,
    /// Minimum perpendicular deviation (pixels in screen-space) for `FilterPolygon`.
    pub min_deviation: f64,
}

impl Default for LassoSettings {
    fn default() -> Self {
        Self {
            point_mode: LassoPointMode::UseAllPoints,
            min_deviation: 0.0,
        }
    }
}

/// Scope hierarchy for `Select Similar` (`Selection Promotion`, spec §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectionPromotion {
    CurrentLayerOnly,
    CurrentGroupOrFile,
    #[default]
    AllVisibleLayers,
}

impl SelectionPromotion {
    pub fn label(self) -> &'static str {
        match self {
            Self::CurrentLayerOnly => "Current Layer Only",
            Self::CurrentGroupOrFile => "Current Group / File",
            Self::AllVisibleLayers => "All Visible Layers",
        }
    }
}

/// Active criteria for the `Select Similar` dialog (AND logic across checked fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectSimilarCriteria {
    pub like_object: bool,
    pub like_color: bool,
    pub like_line: bool,
    pub like_weight: bool,
    pub like_marker: bool,
    pub like_group: bool,
    pub promotion: SelectionPromotion,
}

impl Default for SelectSimilarCriteria {
    fn default() -> Self {
        Self {
            like_object: true,
            like_color: false,
            like_line: false,
            like_weight: false,
            like_marker: false,
            like_group: false,
            promotion: SelectionPromotion::AllVisibleLayers,
        }
    }
}

/// Spec dialog target under `specs/selection/` (`selection_filter` vs `selection_set`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectionSpecKind {
    #[default]
    Filter,
    SelectionSet,
}

impl SelectionSpecKind {
    pub fn form_id(self) -> &'static str {
        match self {
            Self::Filter => SPEC_FORM_SELECTION_FILTER,
            Self::SelectionSet => SPEC_FORM_SELECTION_SET,
        }
    }

    pub fn display_title(self) -> &'static str {
        match self {
            Self::Filter => "Selection Filter",
            Self::SelectionSet => "Selection Set",
        }
    }
}

/// Floating Load dialog state for `Load Filter` / `Load Selection` (`.hvxspec`).
#[derive(Debug, Clone, Default)]
pub struct SelectionSpecLoadDialogState {
    pub open: bool,
    pub kind: SelectionSpecKind,
    pub selected_name: String,
    pub external_path: Option<PathBuf>,
    pub error: Option<String>,
}

/// Floating Save dialog state for `Save Filter` / `Save Selection` (`.hvxspec`).
#[derive(Debug, Clone, Default)]
pub struct SelectionSpecSaveDialogState {
    pub open: bool,
    pub kind: SelectionSpecKind,
    pub name: String,
    pub error: Option<String>,
}

/// Sub-dialog state for `Selection Set Attributes` (non-destructive per-session Visual Overrides).
#[derive(Debug, Clone)]
pub struct VisualOverrideDialogState {
    pub open: bool,
    pub apply_color: bool,
    pub color: [f32; 4],
    pub apply_lineweight: bool,
    pub lineweight_mm: f32,
    pub apply_linetype: bool,
    pub linetype: LineTypePattern,
}

impl Default for VisualOverrideDialogState {
    fn default() -> Self {
        Self {
            open: false,
            apply_color: true,
            color: [1.0, 0.84, 0.20, 1.0],
            apply_lineweight: false,
            lineweight_mm: 0.35,
            apply_linetype: false,
            linetype: LineTypePattern::Solid,
        }
    }
}

/// Distinct attribute values gathered from loaded CAD layers for the `Filter` UI pickers.
#[derive(Debug, Clone, Default)]
pub struct FilterPickerOptions {
    pub colors: Vec<[f32; 4]>,
    pub linetypes: Vec<String>,
    pub weights: Vec<f32>,
    pub layers: Vec<String>,
    pub meta_keys: Vec<String>,
}

/// Resolved base CAD attributes for an element used by `Select Similar` and `Filter`.
#[derive(Debug, Clone)]
pub struct ResolvedCadElementAttrs {
    pub elem_ref: ViewportElementRef,
    pub layer_name: String,
    pub group_key: Option<String>,
    pub color: [f32; 4],
    pub linetype: Option<LineTypePattern>,
    pub linetype_name: Option<String>,
    pub lineweight_mm: Option<f32>,
    pub marker: Option<CadMarkerStyle>,
    pub element_name: Option<String>,
    pub group_tag: Option<String>,
    pub custom_metadata: BTreeMap<String, String>,
}

/// Built-in CAD element metadata key for element Name (cannot be removed).
pub const METADATA_KEY_NAME: &str = "Name";

/// Built-in CAD element metadata key for element Group (cannot be removed).
pub const METADATA_KEY_GROUP: &str = "Group";

/// Returns `true` if `key` refers to a built-in metadata field (`Name` or `Group`).
#[inline]
pub fn is_reserved_metadata_key(key: &str) -> bool {
    let trimmed = key.trim();
    trimmed.eq_ignore_ascii_case(METADATA_KEY_NAME)
        || trimmed.eq_ignore_ascii_case(METADATA_KEY_GROUP)
}

/// Dialog state for `Find Elements by Metadata` (`Find by Name` / `Find by Group` / `Find by Metadata`).
#[derive(Debug, Clone, Default)]
pub struct FindElementsDialogState {
    pub open: bool,
    pub metadata_name: String,
    pub search_string: String,
    pub last_match_count: Option<usize>,
    pub error: Option<String>,
}

/// Target mode for the per-selection metadata edit dialog (`Add Name Value`, `Add Group Value`, `Add Metadata`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SetMetadataDialogKind {
    Name,
    Group,
    #[default]
    Custom,
}

impl SetMetadataDialogKind {
    pub const fn window_title(self) -> &'static str {
        match self {
            Self::Name => "Set Metadata Name",
            Self::Group => "Set Metadata Group",
            Self::Custom => "Add Metadata",
        }
    }

    pub const fn locked_key(self) -> Option<&'static str> {
        match self {
            Self::Name => Some(METADATA_KEY_NAME),
            Self::Group => Some(METADATA_KEY_GROUP),
            Self::Custom => None,
        }
    }
}

/// Floating dialog state for `Add Name Value` / `Add Group Value` / `Add Metadata`.
#[derive(Debug, Clone, Default)]
pub struct SetMetadataDialogState {
    pub open: bool,
    pub kind: SetMetadataDialogKind,
    pub metadata_name: String,
    pub metadata_value: String,
    pub error: Option<String>,
}

/// Radio action in the layer-wide `Manage Metadata` dialog (spec §3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ManageMetadataAction {
    #[default]
    AddNew,
    UpdateExisting,
    RemoveSpecific,
}

impl ManageMetadataAction {
    pub const fn label(self) -> &'static str {
        match self {
            Self::AddNew => "Add new metadata to all Elements",
            Self::UpdateExisting => "Update metadata value on all Elements",
            Self::RemoveSpecific => "Remove specific metadata from all Elements",
        }
    }
}

/// Floating dialog state for layer-wide `Manage Metadata` (active Edit Session `.hvxgrp` layer only).
#[derive(Debug, Clone, Default)]
pub struct ManageMetadataDialogState {
    pub open: bool,
    pub layer_id: Option<String>,
    pub action: ManageMetadataAction,
    pub metadata_name: String,
    pub metadata_value: String,
    pub error: Option<String>,
}

/// Inline metadata edit draft for the `Attributes` tab in `Element Details` (`panels/element_inspect.rs`).
#[derive(Debug, Clone, Default)]
pub struct ElementDetailsMetadataDraft {
    pub target: Option<(String, u64)>,
    pub name: String,
    pub group: String,
    pub custom: Vec<(String, String)>,
    pub new_custom_key: String,
    pub new_custom_value: String,
    pub dirty: bool,
    pub error: Option<String>,
}

/// Per-session selection, fence, filter, visual override, and non-destructive visibility state.
#[derive(Debug, Clone)]
pub struct SelectionState {
    /// Global `Inside` / `Crossing` fence matching flags (shared by Lasso, Fences, and Drag Box).
    pub fence_mode: FenceMatchMode,
    /// `Lasso Settings` dialog configuration.
    pub lasso_settings: LassoSettings,
    /// Whether the `Lasso Settings` floating dialog is open.
    pub show_lasso_settings_dialog: bool,
    /// Snapshot of the previous selection set for `Revert to Last Selection`.
    pub last_selection: Vec<ViewportElementRef>,
    /// Elements temporarily hidden in-memory for the current session (non-destructive).
    pub hidden_elements: HashSet<ViewportElementRef>,
    /// Active viewport-local screen-space trail for `Lasso Selection`.
    pub lasso_draft_screen: Vec<[f32; 2]>,
    /// Whether the user has clicked the starting point and is actively tracing a lasso.
    pub lasso_recording: bool,
    /// Active viewport-local screen-space vertices for `Polygon Fence`.
    pub polygon_fence_draft_screen: Vec<[f32; 2]>,
    /// Whether the `Select Similar` dialog is open.
    pub show_select_similar_dialog: bool,
    /// Criteria & promotion scope for `Select Similar`.
    pub select_similar: SelectSimilarCriteria,
    /// Whether the non-modal floating `Filter` window is open.
    pub show_filter_window: bool,
    /// Active criteria in the floating `Filter` form.
    pub filter_spec: SelectionFilterSpec,
    /// Toggle for viewport selection highlight colours (`Selection Colours On/Off`).
    pub selection_colors_enabled: bool,
    /// Per-session non-destructive visual overrides (`Selection Set Attributes`).
    pub visual_overrides: HashMap<ViewportElementRef, CadEntityStyle>,
    /// Sub-dialog state for `Selection Set Attributes`.
    pub visual_override_dialog: VisualOverrideDialogState,
    /// Load `.hvxspec` dialog state for Filter / Selection Set.
    pub spec_load_dialog: SelectionSpecLoadDialogState,
    /// Save `.hvxspec` dialog state for Filter / Selection Set.
    pub spec_save_dialog: SelectionSpecSaveDialogState,
    /// `Find Elements by Metadata` dialog state (SEL4).
    pub find_elements_dialog: FindElementsDialogState,
    /// `Add Name Value` / `Add Group Value` / `Add Metadata` dialog state (SEL4).
    pub set_metadata_dialog: SetMetadataDialogState,
    /// Layer-wide `Manage Metadata` dialog state (SEL4).
    pub manage_metadata_dialog: ManageMetadataDialogState,
    /// Inline metadata edit draft for `Element Details › Attributes` (SEL4).
    pub details_metadata_draft: ElementDetailsMetadataDraft,
}

impl Default for SelectionState {
    fn default() -> Self {
        Self {
            fence_mode: FenceMatchMode::default(),
            lasso_settings: LassoSettings::default(),
            show_lasso_settings_dialog: false,
            last_selection: Vec::new(),
            hidden_elements: HashSet::new(),
            lasso_draft_screen: Vec::new(),
            lasso_recording: false,
            polygon_fence_draft_screen: Vec::new(),
            show_select_similar_dialog: false,
            select_similar: SelectSimilarCriteria::default(),
            show_filter_window: false,
            filter_spec: SelectionFilterSpec::default(),
            selection_colors_enabled: true,
            visual_overrides: HashMap::new(),
            visual_override_dialog: VisualOverrideDialogState::default(),
            spec_load_dialog: SelectionSpecLoadDialogState::default(),
            spec_save_dialog: SelectionSpecSaveDialogState::default(),
            find_elements_dialog: FindElementsDialogState::default(),
            set_metadata_dialog: SetMetadataDialogState::default(),
            manage_metadata_dialog: ManageMetadataDialogState::default(),
            details_metadata_draft: ElementDetailsMetadataDraft::default(),
        }
    }
}

impl SelectionState {
    /// Returns `true` if `elem` is currently hidden in-memory.
    #[inline]
    pub fn is_hidden(&self, elem: &ViewportElementRef) -> bool {
        self.hidden_elements.contains(elem)
    }

    /// Returns `true` if the specified `(layer_id, kind, element_id)` is currently hidden.
    #[inline]
    pub fn is_entity_hidden(
        &self,
        layer_id: &str,
        kind: InspectedElementKind,
        element_id: u64,
    ) -> bool {
        if self.hidden_elements.is_empty() {
            return false;
        }
        self.hidden_elements.contains(&ViewportElementRef {
            layer_id: layer_id.to_string(),
            kind,
            element_id,
        })
    }

    /// Clear transient screen-space lasso/fence drafts.
    pub fn clear_drafts(&mut self) {
        self.lasso_draft_screen.clear();
        self.lasso_recording = false;
        self.polygon_fence_draft_screen.clear();
    }

    /// Remove all session references to an unloaded layer.
    pub fn prune_layer(&mut self, layer_id: &str) {
        self.hidden_elements.retain(|e| e.layer_id != layer_id);
        self.last_selection.retain(|e| e.layer_id != layer_id);
        self.visual_overrides.retain(|e, _| e.layer_id != layer_id);
    }

    /// Clear all per-session hidden elements, visual overrides, history, and drafts (on `unload_all`).
    pub fn clear_session_data(&mut self) {
        self.last_selection.clear();
        self.hidden_elements.clear();
        self.visual_overrides.clear();
        self.clear_drafts();
    }
}

/// Canonical entity ID lookup for a CAD point in `layer`.
#[inline]
pub(crate) fn cad_point_entity_id(layer: &BoundaryLayerState, idx: usize) -> u64 {
    layer
        .raw_data
        .as_ref()
        .and_then(|r| r.entity_ids.point_ids.get(idx).copied())
        .filter(|&v| v > 0)
        .unwrap_or((idx + 1) as u64)
}

/// Canonical entity ID lookup for a CAD polyline/polygon in `layer`.
#[inline]
pub(crate) fn cad_polyline_entity_id(layer: &BoundaryLayerState, idx: usize) -> u64 {
    layer
        .raw_data
        .as_ref()
        .and_then(|r| r.entity_ids.polyline_ids.get(idx).copied())
        .filter(|&v| v > 0)
        .unwrap_or((idx + 1) as u64)
}

/// Canonical entity ID lookup for a CAD text/annotation in `layer`.
#[inline]
pub(crate) fn cad_text_entity_id(layer: &BoundaryLayerState, idx: usize) -> u64 {
    layer
        .raw_data
        .as_ref()
        .and_then(|r| r.entity_ids.text_ids.get(idx).copied())
        .filter(|&v| v > 0)
        .unwrap_or((idx + 1) as u64)
}

impl AppState {
    // -------------------------------------------------------------------------
    // Selection History (`last_selection` & `Revert to Last Selection`)
    // -------------------------------------------------------------------------

    /// Save the current `selected_elements` snapshot into `selection.last_selection`.
    pub(crate) fn snapshot_selection_history(&mut self) {
        self.selection.last_selection = self.element_inspect.selected_elements.clone();
    }

    /// Replace `selected_elements` with `next` (deduplicated, preserving order) and record
    /// the previous selection set in `last_selection` when the set actually changes.
    pub fn set_selected_elements_with_history(&mut self, next: Vec<ViewportElementRef>) -> usize {
        let mut deduped = Vec::with_capacity(next.len());
        let mut seen = HashSet::with_capacity(next.len());
        for item in next {
            if !self.selection.hidden_elements.contains(&item) && seen.insert(item.clone()) {
                deduped.push(item);
            }
        }
        if deduped != self.element_inspect.selected_elements {
            self.snapshot_selection_history();
            self.element_inspect.selected_elements = deduped;
            self.sync_viewport_selection_overlay();
        }
        self.element_inspect.selected_elements.len()
    }

    /// Swap `selected_elements` with `last_selection`, pruning any elements that are now
    /// hidden or belong to unloaded/non-displayed layers.
    pub fn revert_to_last_selection(&mut self) -> usize {
        let previous = std::mem::take(&mut self.selection.last_selection);
        self.selection.last_selection = std::mem::take(&mut self.element_inspect.selected_elements);

        let displayed_layers: HashSet<&str> = self
            .boundaries
            .iter()
            .filter(|b| b.is_displayed())
            .map(|b| b.id.as_str())
            .collect();
        let mut restored = Vec::with_capacity(previous.len());
        let mut seen = HashSet::with_capacity(previous.len());
        for item in previous {
            if displayed_layers.contains(item.layer_id.as_str())
                && !self.selection.hidden_elements.contains(&item)
                && seen.insert(item.clone())
            {
                restored.push(item);
            }
        }

        self.element_inspect.selected_elements = restored;
        self.sync_viewport_selection_overlay();
        let count = self.element_inspect.selected_elements.len();
        self.status_message = format!("Reverted selection ({count} element(s) selected).");
        count
    }

    // -------------------------------------------------------------------------
    // Mode Entry & Exit (Lasso, Polygon Fence, Polygon Element Fence, Pick Visible)
    // -------------------------------------------------------------------------

    /// Enter free-hand `Lasso Selection` mode.
    pub fn start_lasso_selection(&mut self) {
        self.selection.clear_drafts();
        self.interaction_mode = InteractionMode::LassoSelect;
        self.sync_hidden_ghost_overlay();
        self.status_message =
            "Lasso Selection: click to start tracing, click again to close (Q/Esc to exit)."
                .to_string();
    }

    /// Enter multi-point screen-space `Polygon Fence` mode.
    pub fn start_polygon_fence(&mut self) {
        self.selection.clear_drafts();
        self.interaction_mode = InteractionMode::PolygonFence;
        self.sync_hidden_ghost_overlay();
        self.status_message =
            "Polygon Fence: click vertices, Enter/Right-Click/Q to finish, Backspace to undo, Esc to cancel."
                .to_string();
    }

    /// Enter `Polygon Element Fence` mode (click an existing closed polygon in viewport).
    pub fn start_polygon_element_fence(&mut self) {
        self.selection.clear_drafts();
        self.interaction_mode = InteractionMode::PolygonElementFence;
        self.sync_hidden_ghost_overlay();
        self.status_message =
            "Polygon Element Fence: click an existing closed polygon in viewport (Q/Esc to exit)."
                .to_string();
    }

    /// Exit any active SEL2 selection/visibility interaction mode back to `Navigate`.
    pub fn cancel_selection_mode(&mut self) {
        let was_pick_visible = self.interaction_mode == InteractionMode::PickVisible;
        self.selection.clear_drafts();
        self.interaction_mode = InteractionMode::Navigate;
        if was_pick_visible {
            self.sync_hidden_ghost_overlay();
        }
        self.status_message = "Exited selection mode.".to_string();
    }

    /// Undo the last vertex placed in `Polygon Fence` draft.
    pub fn pop_polygon_fence_point(&mut self) {
        if self.selection.polygon_fence_draft_screen.pop().is_some() {
            let n = self.selection.polygon_fence_draft_screen.len();
            self.status_message = format!("Polygon Fence: {n} vertex(es) remaining.");
        }
    }

    // -------------------------------------------------------------------------
    // Fence Evaluation (Screen-Space 2D & World XY f64)
    // -------------------------------------------------------------------------

    /// Apply free-hand `Lasso Selection` in screen-space 2D, optionally filtering raw lasso
    /// points using `LassoSettings::min_deviation` when `LassoPointMode::FilterPolygon` is active.
    ///
    /// Returns `(selected_total, effective_fence_vertex_count)`.
    pub fn apply_lasso_screen_f64(
        &mut self,
        raw_points: &[Vec2],
        vw: f64,
        vh: f64,
        add_shift: bool,
        remove_ctrl: bool,
    ) -> Result<(usize, usize), AppError> {
        let fence: Vec<Vec2> = match self.selection.lasso_settings.point_mode {
            LassoPointMode::UseAllPoints => raw_points.to_vec(),
            LassoPointMode::FilterPolygon => {
                let filtered =
                    filter_lasso_points_2d(raw_points, self.selection.lasso_settings.min_deviation);
                if filtered.len() >= 3 {
                    filtered
                } else {
                    raw_points.to_vec()
                }
            }
        };
        if fence.len() < 3 {
            self.status_message = "Lasso Selection requires at least 3 points.".to_string();
            return Ok((self.element_inspect.selected_elements.len(), fence.len()));
        }
        let fence_len = fence.len();
        let total =
            self.apply_screen_fence_2d(&fence, vw, vh, add_shift, remove_ctrl, "Lasso Selection")?;
        Ok((total, fence_len))
    }

    /// Apply a multi-point `Polygon Fence` in screen-space 2D.
    pub fn apply_polygon_fence_screen_f64(
        &mut self,
        vertices: &[Vec2],
        vw: f64,
        vh: f64,
        add_shift: bool,
        remove_ctrl: bool,
    ) -> Result<usize, AppError> {
        if vertices.len() < 3 {
            self.status_message = "Polygon Fence requires at least 3 vertices.".to_string();
            return Ok(self.element_inspect.selected_elements.len());
        }
        self.apply_screen_fence_2d(vertices, vw, vh, add_shift, remove_ctrl, "Polygon Fence")
    }

    /// Evaluate a 2D screen-space fence polygon against all visible, non-hidden CAD elements.
    pub(crate) fn apply_screen_fence_2d(
        &mut self,
        fence: &[Vec2],
        vw: f64,
        vh: f64,
        add_shift: bool,
        remove_ctrl: bool,
        label: &str,
    ) -> Result<usize, AppError> {
        if vw <= 1.0 || vh <= 1.0 || fence.len() < 3 {
            return Ok(self.element_inspect.selected_elements.len());
        }
        let mode = self.selection.fence_mode;
        if mode.is_empty() {
            self.status_message =
                format!("{label}: both Inside and Crossing are OFF — no elements matched.");
            return Ok(self.element_inspect.selected_elements.len());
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
                    let id = cad_point_entity_id(layer, idx);
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Point,
                        element_id: id,
                    };
                    if self.selection.is_hidden(&key) {
                        continue;
                    }
                    if let Some((px, py, _)) = project_world_to_screen_f64(vp, origin, pt, vw, vh) {
                        if point_matches_fence_2d(Vec2::new(px, py), fence, mode) {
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
                    let kind = if is_closed {
                        InspectedElementKind::Polygon
                    } else {
                        InspectedElementKind::Line
                    };
                    let id = cad_polyline_entity_id(layer, poly_idx);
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
                    if screen_verts.len() >= 2
                        && polyline_matches_fence_2d(&screen_verts, is_closed, fence, mode)
                    {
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
                    if screen_verts.len() >= 3
                        && polyline_matches_fence_2d(&screen_verts, true, fence, mode)
                    {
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
                    let id = cad_text_entity_id(layer, txt_idx);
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
                        if point_matches_fence_2d(Vec2::new(px, py), fence, mode) {
                            matched.push(key);
                        }
                    }
                }
            }
        }

        let total = self.commit_fence_matches(matched, add_shift, remove_ctrl);
        self.status_message = format!("{label}: {total} element(s) selected.");
        Ok(total)
    }

    /// Pick a closed polygon element at screen pixel `(sx, sy)` and evaluate `Polygon Element Fence`
    /// in world XY `f64` (`LocalFrame`).
    pub fn apply_polygon_element_fence_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
        add_shift: bool,
        remove_ctrl: bool,
    ) -> Result<usize, AppError> {
        let Some(hit) = self.find_nearest_cad_element_hover(sx, sy, vw, vh, false)? else {
            self.status_message =
                "Polygon Element Fence: no closed polygon found under cursor.".to_string();
            return Ok(self.element_inspect.selected_elements.len());
        };
        if hit.kind != InspectedElementKind::Polygon {
            self.status_message = format!(
                "Polygon Element Fence requires a closed Polygon (clicked {}).",
                hit.kind.title_label()
            );
            return Ok(self.element_inspect.selected_elements.len());
        }
        let fence_ref = ViewportElementRef {
            layer_id: hit.layer_id,
            kind: hit.kind,
            element_id: hit.element_id,
        };
        self.apply_polygon_element_fence_by_ref(&fence_ref, add_shift, remove_ctrl)
    }

    /// Evaluate `Polygon Element Fence` using an existing closed polygon element in world XY `f64`.
    /// The fence polygon element itself is excluded from the matched set per spec §3.3.
    pub fn apply_polygon_element_fence_by_ref(
        &mut self,
        fence_ref: &ViewportElementRef,
        add_shift: bool,
        remove_ctrl: bool,
    ) -> Result<usize, AppError> {
        let mode = self.selection.fence_mode;
        if mode.is_empty() {
            self.status_message =
                "Polygon Element Fence: both Inside and Crossing are OFF — no elements matched."
                    .to_string();
            return Ok(self.element_inspect.selected_elements.len());
        }

        let Some(fence_poly) = self.resolve_polygon_boundary_world(fence_ref) else {
            return Err(AppError::InvalidParameter(
                "Selected element is not a valid closed polygon.".to_string(),
            ));
        };

        let mut matched: Vec<ViewportElementRef> = Vec::new();
        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            if let Some(ref raw) = layer.raw_data {
                for (idx, &pt) in raw.points.points.iter().enumerate() {
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Point,
                        element_id: cad_point_entity_id(layer, idx),
                    };
                    if &key == fence_ref || self.selection.is_hidden(&key) {
                        continue;
                    }
                    if point_matches_polygon_world_xy(pt, &fence_poly, mode) {
                        matched.push(key);
                    }
                }
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: if is_closed {
                            InspectedElementKind::Polygon
                        } else {
                            InspectedElementKind::Line
                        },
                        element_id: cad_polyline_entity_id(layer, poly_idx),
                    };
                    if &key == fence_ref || self.selection.is_hidden(&key) {
                        continue;
                    }
                    let mut eval_poly = poly.clone();
                    eval_poly.closed = is_closed;
                    if polyline_matches_polygon_world_xy(&eval_poly, &fence_poly, mode) {
                        matched.push(key);
                    }
                }
            } else if !layer.features.is_empty() {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let ring = &feat.polygon.exterior;
                    if ring.len() < 3 {
                        continue;
                    }
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Polygon,
                        element_id: u64::from(feat.id).max((feat_idx + 1) as u64),
                    };
                    if &key == fence_ref || self.selection.is_hidden(&key) {
                        continue;
                    }
                    let verts: Vec<Vec3> = ring
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            Vec3::new(p.x, p.y, feat.exterior_vertex_z(i, layer.elevation_z))
                        })
                        .collect();
                    let eval_poly = Polyline3D {
                        vertices: verts,
                        closed: true,
                        string_id: None,
                        layer: layer.name.clone(),
                    };
                    if polyline_matches_polygon_world_xy(&eval_poly, &fence_poly, mode) {
                        matched.push(key);
                    }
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
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Text,
                        element_id: cad_text_entity_id(layer, txt_idx),
                    };
                    if &key == fence_ref || self.selection.is_hidden(&key) {
                        continue;
                    }
                    if point_matches_polygon_world_xy(txt.position, &fence_poly, mode) {
                        matched.push(key);
                    }
                }
            }
        }

        let total = self.commit_fence_matches(matched, add_shift, remove_ctrl);
        self.status_message =
            format!("Polygon Element Fence (world XY): {total} element(s) selected.");
        Ok(total)
    }

    fn resolve_polygon_boundary_world(&self, elem: &ViewportElementRef) -> Option<BoundaryPolygon> {
        let layer = self.boundaries.iter().find(|b| b.id == elem.layer_id)?;
        if !layer.is_displayed() {
            return None;
        }
        if let Some(ref raw) = layer.raw_data {
            for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                if cad_polyline_entity_id(layer, poly_idx) == elem.element_id {
                    if !is_polyline_closed(&poly.vertices, poly.closed) || poly.vertices.len() < 3 {
                        return None;
                    }
                    let mut exterior: Vec<Vec2> = poly.vertices.iter().map(|v| v.xy()).collect();
                    if exterior.len() >= 4
                        && exterior[0].distance_sq(exterior[exterior.len() - 1]) <= 1e-18
                    {
                        exterior.pop();
                    }
                    if exterior.len() < 3 {
                        return None;
                    }
                    return Some(BoundaryPolygon {
                        exterior,
                        holes: Vec::new(),
                    });
                }
            }
        } else {
            for (feat_idx, feat) in layer.features.iter().enumerate() {
                let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                if id == elem.element_id && feat.polygon.exterior.len() >= 3 {
                    return Some(feat.polygon.clone());
                }
            }
        }
        None
    }

    fn commit_fence_matches(
        &mut self,
        matched: Vec<ViewportElementRef>,
        add_shift: bool,
        remove_ctrl: bool,
    ) -> usize {
        let next = if remove_ctrl {
            let remove_set: HashSet<ViewportElementRef> = matched.into_iter().collect();
            self.element_inspect
                .selected_elements
                .iter()
                .filter(|e| !remove_set.contains(*e))
                .cloned()
                .collect()
        } else if add_shift {
            let mut combined = self.element_inspect.selected_elements.clone();
            for item in matched {
                if !combined.contains(&item) {
                    combined.push(item);
                }
            }
            combined
        } else {
            matched
        };
        self.set_selected_elements_with_history(next)
    }

    // -------------------------------------------------------------------------
    // Hide & Show (Non-Destructive In-Memory Per Session)
    // -------------------------------------------------------------------------

    /// Hide all currently selected elements (in-memory per session), clear them from
    /// `selected_elements`, and rebuild GPU overlays for affected layers.
    pub fn hide_selected_elements(&mut self) -> usize {
        if self.element_inspect.selected_elements.is_empty() {
            self.status_message = "Hide: no elements selected.".to_string();
            return 0;
        }
        self.snapshot_selection_history();
        let to_hide = std::mem::take(&mut self.element_inspect.selected_elements);
        let mut affected_layers: HashSet<String> = HashSet::new();
        let mut newly_hidden = 0usize;
        for elem in to_hide {
            affected_layers.insert(elem.layer_id.clone());
            if self.selection.hidden_elements.insert(elem) {
                newly_hidden += 1;
            }
        }
        self.sync_viewport_selection_overlay();
        for layer_id in affected_layers {
            self.rebuild_cad_layer_gpu_overlays(&layer_id);
        }
        self.sync_hidden_ghost_overlay();
        self.status_message = format!("Hid {newly_hidden} element(s).");
        newly_hidden
    }

    /// Isolate display to ONLY `selected_elements`: hide all other visible CAD elements.
    /// If `selected_elements` is empty, does nothing and logs `INFO` per spec §3.6.
    pub fn show_only_selected_elements(&mut self) -> usize {
        if self.element_inspect.selected_elements.is_empty() {
            let msg = "Show: no elements selected — nothing hidden.".to_string();
            self.log_feedback(FeedbackLevel::Info, msg.clone());
            self.status_message = msg;
            return 0;
        }
        let keep: HashSet<ViewportElementRef> = self
            .element_inspect
            .selected_elements
            .iter()
            .cloned()
            .collect();
        let all_visible = self.collect_all_visible_cad_element_refs();
        let mut affected_layers: HashSet<String> = HashSet::new();
        let mut newly_hidden = 0usize;
        for elem in all_visible {
            if !keep.contains(&elem) {
                affected_layers.insert(elem.layer_id.clone());
                if self.selection.hidden_elements.insert(elem) {
                    newly_hidden += 1;
                }
            }
        }
        for layer_id in affected_layers {
            self.rebuild_cad_layer_gpu_overlays(&layer_id);
        }
        self.sync_viewport_selection_overlay();
        self.sync_hidden_ghost_overlay();
        self.status_message = format!(
            "Show: isolated {} element(s) ({newly_hidden} hidden).",
            keep.len()
        );
        newly_hidden
    }

    /// Restore all hidden elements (`hidden_elements.clear()`), exit `Pick Visible` if active,
    /// and rebuild GPU overlays for all affected layers.
    pub fn all_visible_elements(&mut self) -> usize {
        let restored = self.selection.hidden_elements.len();
        let affected_layers: HashSet<String> = self
            .selection
            .hidden_elements
            .iter()
            .map(|e| e.layer_id.clone())
            .collect();
        self.selection.hidden_elements.clear();
        if self.interaction_mode == InteractionMode::PickVisible {
            self.interaction_mode = InteractionMode::Navigate;
        }
        self.sync_hidden_ghost_overlay();
        for layer_id in affected_layers {
            self.rebuild_cad_layer_gpu_overlays(&layer_id);
        }
        self.sync_viewport_selection_overlay();
        self.status_message = format!("All Visible: restored {restored} hidden element(s).");
        restored
    }

    /// Enter `Pick Visible` mode: render all hidden elements temporarily in gray
    /// (`__havex_hidden_ghost_overlay__`) so the user can click them back to visible.
    pub fn start_pick_visible_mode(&mut self) {
        self.selection.clear_drafts();
        if self.selection.hidden_elements.is_empty() {
            let msg = "Pick Visible: there are no hidden elements to restore.".to_string();
            self.log_feedback(FeedbackLevel::Info, msg.clone());
            self.status_message = msg;
            return;
        }
        self.interaction_mode = InteractionMode::PickVisible;
        self.sync_hidden_ghost_overlay();
        self.status_message = format!(
            "Pick Visible: click gray hidden elements to restore ({} hidden; Q/Esc to exit).",
            self.selection.hidden_elements.len()
        );
    }

    /// Pick a hidden element at screen pixel `(sx, sy)` while in `Pick Visible` mode and
    /// restore it to visible immediately.
    pub fn pick_visible_element_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<ViewportElementRef>, AppError> {
        let Some(elem) = self.find_nearest_hidden_cad_element(sx, sy, vw, vh)? else {
            return Ok(None);
        };
        if self.selection.hidden_elements.remove(&elem) {
            self.rebuild_cad_layer_gpu_overlays(&elem.layer_id);
            self.sync_hidden_ghost_overlay();
            self.status_message = format!(
                "Restored {} #{} ({} hidden remaining; Q/Esc to exit).",
                elem.kind.title_label(),
                elem.element_id,
                self.selection.hidden_elements.len()
            );
            return Ok(Some(elem));
        }
        Ok(None)
    }

    /// Rebuild or clear the gray ghost overlays (`__havex_hidden_ghost_overlay__` and
    /// `__havex_hidden_ghost_points__`) used by `InteractionMode::PickVisible`.
    pub fn sync_hidden_ghost_overlay(&mut self) {
        if self.interaction_mode != InteractionMode::PickVisible
            || self.selection.hidden_elements.is_empty()
        {
            self.line_manager
                .remove_layer_overlays(HIDDEN_GHOST_OVERLAY_ID);
            self.point_manager.remove_layer(HIDDEN_GHOST_POINTS_ID);
            return;
        }

        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let style = LineStyle {
            width_px: 2.0,
            dash_pattern: [0.0; 4],
        };
        let mut line_geom = LineGeometry::default();
        let mut has_lines = false;
        let mut pt_geom = PointGeometry::default();
        let mut has_pts = false;

        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            if let Some(ref raw) = layer.raw_data {
                for (idx, &pt) in raw.points.points.iter().enumerate() {
                    let id = cad_point_entity_id(layer, idx);
                    if self
                        .selection
                        .is_entity_hidden(&layer.id, InspectedElementKind::Point, id)
                    {
                        pt_geom.push_world_point(
                            [pt.x, pt.y, pt.z],
                            origin,
                            HIDDEN_GHOST_COLOR,
                            &mut has_pts,
                        );
                    }
                }
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    let kind = if is_closed {
                        InspectedElementKind::Polygon
                    } else {
                        InspectedElementKind::Line
                    };
                    let id = cad_polyline_entity_id(layer, poly_idx);
                    if !self.selection.is_entity_hidden(&layer.id, kind, id) {
                        continue;
                    }
                    let mut cum = 0.0_f64;
                    for pair in poly.vertices.windows(2) {
                        let d0 = cum as f32;
                        cum += pair[0].distance_3d(pair[1]);
                        let d1 = cum as f32;
                        line_geom.push_world_segment_styled(
                            [pair[0].x, pair[0].y, pair[0].z],
                            [pair[1].x, pair[1].y, pair[1].z],
                            origin,
                            HIDDEN_GHOST_COLOR,
                            style,
                            d0,
                            d1,
                            &mut has_lines,
                        );
                    }
                    if is_closed && poly.vertices.len() >= 3 {
                        if let (Some(&last), Some(&first)) =
                            (poly.vertices.last(), poly.vertices.first())
                        {
                            let d0 = cum as f32;
                            cum += last.distance_3d(first);
                            let d1 = cum as f32;
                            line_geom.push_world_segment_styled(
                                [last.x, last.y, last.z],
                                [first.x, first.y, first.z],
                                origin,
                                HIDDEN_GHOST_COLOR,
                                style,
                                d0,
                                d1,
                                &mut has_lines,
                            );
                        }
                    }
                }
            } else if !layer.features.is_empty() {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                    if !self.selection.is_entity_hidden(
                        &layer.id,
                        InspectedElementKind::Polygon,
                        id,
                    ) {
                        continue;
                    }
                    let ring = &feat.polygon.exterior;
                    if ring.len() < 3 {
                        continue;
                    }
                    let mut cum = 0.0_f64;
                    for s in 0..ring.len() {
                        let a2 = ring[s];
                        let b2 = ring[(s + 1) % ring.len()];
                        let az = feat.exterior_vertex_z(s, layer.elevation_z);
                        let bz = feat.exterior_vertex_z((s + 1) % ring.len(), layer.elevation_z);
                        let a = Vec3::new(a2.x, a2.y, az);
                        let b = Vec3::new(b2.x, b2.y, bz);
                        let d0 = cum as f32;
                        cum += a.distance_3d(b);
                        let d1 = cum as f32;
                        line_geom.push_world_segment_styled(
                            [a.x, a.y, a.z],
                            [b.x, b.y, b.z],
                            origin,
                            HIDDEN_GHOST_COLOR,
                            style,
                            d0,
                            d1,
                            &mut has_lines,
                        );
                    }
                }
            }
        }

        if has_lines {
            self.line_manager.upsert_overlay(
                HIDDEN_GHOST_OVERLAY_ID,
                LineKind::Boundary,
                line_geom,
                true,
            );
        } else {
            self.line_manager
                .remove_layer_overlays(HIDDEN_GHOST_OVERLAY_ID);
        }
        if has_pts {
            self.point_manager
                .upsert_layer(HIDDEN_GHOST_POINTS_ID, pt_geom, true);
        } else {
            self.point_manager.remove_layer(HIDDEN_GHOST_POINTS_ID);
        }
    }

    /// Hide Layer: if elements are selected, hide their unique layer(s) (`visible = false`);
    /// otherwise enter `PickHideLayer` mode to click 1 element in the viewport.
    pub fn hide_layer_from_selection_or_pick(&mut self) -> Result<usize, AppError> {
        let layer_ids: Vec<String> = self
            .element_inspect
            .selected_elements
            .iter()
            .map(|e| e.layer_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if layer_ids.is_empty() {
            self.selection.clear_drafts();
            self.interaction_mode = InteractionMode::PickHideLayer;
            self.status_message =
                "Hide Layer: click an element in viewport to hide its layer (Q/Esc to exit)."
                    .to_string();
            return Ok(0);
        }
        let mut hidden_count = 0usize;
        for id in &layer_ids {
            if self.hide_cad_layer_by_id(id)? {
                hidden_count += 1;
            }
        }
        self.status_message = format!("Hid {hidden_count} layer(s).");
        Ok(hidden_count)
    }

    /// Pick 1 element at `(sx, sy)` and hide its layer (`visible = false`).
    pub fn pick_hide_layer_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<String>, AppError> {
        let Some(hit) = self.find_nearest_cad_element_hover(sx, sy, vw, vh, false)? else {
            self.status_message = "Hide Layer: no element found under cursor.".to_string();
            return Ok(None);
        };
        let layer_id = hit.layer_id;
        let layer_name = hit.layer_name;
        self.hide_cad_layer_by_id(&layer_id)?;
        self.interaction_mode = InteractionMode::Navigate;
        self.status_message = format!("Hid layer '{layer_name}'.");
        Ok(Some(layer_id))
    }

    /// Hide a specific CAD layer by ID (`visible = false`) and resync overlays.
    pub fn hide_cad_layer_by_id(&mut self, layer_id: &str) -> Result<bool, AppError> {
        let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == layer_id) else {
            return Err(AppError::LayerNotFound(layer_id.to_string()));
        };
        if !bnd.visible {
            return Ok(false);
        }
        bnd.visible = false;
        self.sync_boundary_layer(layer_id)?;
        self.sync_hidden_ghost_overlay();
        Ok(true)
    }

    /// Remove Layer: unload selected element's layer (or enter `PickRemoveLayer` if selection is
    /// empty) from memory. If the layer has unsaved edits in an Edit Session, opens the
    /// `EditDirtyConfirmModal` (Save / Discard / Cancel) instead of unloading immediately.
    pub fn remove_layer_from_selection_or_pick(&mut self) -> Result<usize, AppError> {
        let mut layer_ids: Vec<String> = Vec::new();
        for elem in &self.element_inspect.selected_elements {
            if !layer_ids.contains(&elem.layer_id) {
                layer_ids.push(elem.layer_id.clone());
            }
        }
        if layer_ids.is_empty() {
            self.selection.clear_drafts();
            self.interaction_mode = InteractionMode::PickRemoveLayer;
            self.status_message =
                "Remove Layer: click an element in viewport to unload its layer (Q/Esc to exit)."
                    .to_string();
            return Ok(0);
        }
        let mut removed = 0usize;
        for id in layer_ids {
            if self.request_remove_boundary_layer(&id)? {
                removed += 1;
            } else {
                // Pending dirty confirmation modal opened — stop processing further layers.
                break;
            }
        }
        Ok(removed)
    }

    /// Pick 1 element at `(sx, sy)` and request unloading its layer from memory.
    pub fn pick_remove_layer_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<String>, AppError> {
        let Some(hit) = self.find_nearest_cad_element_hover(sx, sy, vw, vh, false)? else {
            self.status_message = "Remove Layer: no element found under cursor.".to_string();
            return Ok(None);
        };
        let layer_id = hit.layer_id;
        self.interaction_mode = InteractionMode::Navigate;
        let unloaded_now = self.request_remove_boundary_layer(&layer_id)?;
        if unloaded_now {
            Ok(Some(layer_id))
        } else {
            Ok(None)
        }
    }

    /// Unload a CAD layer from memory with an Edit Session dirty guard:
    /// - If `layer_id` has unsaved edits in Edit Session, opens `EditDirtyConfirmModal`
    ///   with `PendingDirtyAction::RemoveLayer(layer_id)` and returns `Ok(false)`.
    /// - If `layer_id` is the active edit layer but is clean, stops the edit session cleanly
    ///   before calling `unload_boundary`.
    /// - Otherwise unloads the layer immediately and returns `Ok(true)`.
    pub fn request_remove_boundary_layer(&mut self, layer_id: &str) -> Result<bool, AppError> {
        let Some(layer_name) = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .map(|b| b.name.clone())
        else {
            return Err(AppError::LayerNotFound(layer_id.to_string()));
        };

        if self.is_layer_edit_dirty(layer_id) {
            self.edit.dirty_confirm_modal = Some(EditDirtyConfirmModal {
                action: PendingDirtyAction::RemoveLayer(layer_id.to_string()),
                dirty_layer_ids: vec![layer_id.to_string()],
                dirty_layer_names: vec![layer_name.clone()],
            });
            self.status_message = format!(
                "Layer '{layer_name}' has unsaved edits — confirm Save or Discard before removing."
            );
            return Ok(false);
        }

        if self.edit.active_layer_id.as_deref() == Some(layer_id) {
            self.stop_edit_session_clean_for_remove();
        }
        self.unload_boundary(layer_id)?;
        Ok(true)
    }

    /// Rebuild lines, points, and vertices GPU overlays for a displayed CAD layer,
    /// skipping any elements currently in `self.selection.hidden_elements`.
    pub fn rebuild_cad_layer_gpu_overlays(&mut self, boundary_id: &str) {
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let Some(bnd) = self.boundaries.iter().find(|b| b.id == boundary_id) else {
            return;
        };
        if !bnd.visible {
            self.line_manager
                .remove_overlay(boundary_id, LineKind::Boundary);
            self.point_manager.remove_layer(boundary_id);
            self.vertex_manager
                .remove_layer(&boundary_vertex_key(boundary_id));
            return;
        }
        let geom = build_cad_layer_lines(
            bnd,
            origin,
            &self.selection.hidden_elements,
            &self.selection.visual_overrides,
        );
        if geom.is_empty() {
            self.line_manager
                .remove_overlay(boundary_id, LineKind::Boundary);
        } else {
            self.line_manager.upsert_overlay(
                boundary_id.to_string(),
                LineKind::Boundary,
                geom,
                bnd.display_visible,
            );
        }

        let pt_geom = build_cad_layer_points(
            bnd,
            origin,
            &self.selection.hidden_elements,
            &self.selection.visual_overrides,
        );
        if pt_geom.is_empty() {
            self.point_manager.remove_layer(boundary_id);
        } else {
            self.point_manager
                .upsert_layer(boundary_id.to_string(), pt_geom, bnd.display_visible);
        }

        let vkey = boundary_vertex_key(boundary_id);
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
    }

    fn collect_all_visible_cad_element_refs(&self) -> Vec<ViewportElementRef> {
        let mut out = Vec::new();
        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            if let Some(ref raw) = layer.raw_data {
                for idx in 0..raw.points.points.len() {
                    out.push(ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Point,
                        element_id: cad_point_entity_id(layer, idx),
                    });
                }
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    out.push(ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: if is_closed {
                            InspectedElementKind::Polygon
                        } else {
                            InspectedElementKind::Line
                        },
                        element_id: cad_polyline_entity_id(layer, poly_idx),
                    });
                }
            } else {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    out.push(ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Polygon,
                        element_id: u64::from(feat.id).max((feat_idx + 1) as u64),
                    });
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
                    out.push(ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Text,
                        element_id: cad_text_entity_id(layer, txt_idx),
                    });
                }
            }
        }
        out
    }

    fn find_nearest_hidden_cad_element(
        &self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<ViewportElementRef>, AppError> {
        if vw <= 1.0 || vh <= 1.0 || self.selection.hidden_elements.is_empty() {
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
        let radius_px = self.analyse.snap_radius_px.max(PICK_VISIBLE_RADIUS_PX);
        let radius_sq = radius_px * radius_px;

        let mut best_pt: Option<(f64, f64, ViewportElementRef)> = None;
        let mut best_line: Option<(f64, f64, ViewportElementRef)> = None;

        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            if !aabb_visible_in_frustum(layer.bounds_aabb, origin, &frustum) {
                continue;
            }
            if let Some(ref raw) = layer.raw_data {
                for (idx, &pt) in raw.points.points.iter().enumerate() {
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Point,
                        element_id: cad_point_entity_id(layer, idx),
                    };
                    if !self.selection.is_hidden(&key) {
                        continue;
                    }
                    if let Some((px, py, depth)) =
                        project_world_to_screen_f64(vp, origin, pt, vw, vh)
                    {
                        let d2 = (px - sx).powi(2) + (py - sy).powi(2);
                        if d2 <= radius_sq && is_better_hit(&best_pt, d2, depth) {
                            best_pt = Some((d2, depth, key));
                        }
                    }
                }

                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: if is_closed {
                            InspectedElementKind::Polygon
                        } else {
                            InspectedElementKind::Line
                        },
                        element_id: cad_polyline_entity_id(layer, poly_idx),
                    };
                    if !self.selection.is_hidden(&key) {
                        continue;
                    }
                    let seg_count = if is_closed && poly.vertices.len() >= 3 {
                        poly.vertices.len()
                    } else {
                        poly.vertices.len() - 1
                    };
                    let mut poly_best: Option<(f64, f64, ())> = None;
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
                                poly_best = Some((d2, depth, ()));
                            }
                        }
                    }
                    if let Some((d2, depth, _)) = poly_best {
                        if is_better_hit(&best_line, d2, depth) {
                            best_line = Some((d2, depth, key));
                        }
                    }
                }
            } else if !layer.features.is_empty() {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Polygon,
                        element_id: u64::from(feat.id).max((feat_idx + 1) as u64),
                    };
                    if !self.selection.is_hidden(&key) {
                        continue;
                    }
                    let ring = &feat.polygon.exterior;
                    if ring.len() < 3 {
                        continue;
                    }
                    let mut poly_best: Option<(f64, f64, ())> = None;
                    for s in 0..ring.len() {
                        let a2 = ring[s];
                        let b2 = ring[(s + 1) % ring.len()];
                        let az = feat.exterior_vertex_z(s, layer.elevation_z);
                        let bz = feat.exterior_vertex_z((s + 1) % ring.len(), layer.elevation_z);
                        let Some((ax, ay, az_ndc)) = project_world_to_screen_f64(
                            vp,
                            origin,
                            Vec3::new(a2.x, a2.y, az),
                            vw,
                            vh,
                        ) else {
                            continue;
                        };
                        let Some((bx, by, bz_ndc)) = project_world_to_screen_f64(
                            vp,
                            origin,
                            Vec3::new(b2.x, b2.y, bz),
                            vw,
                            vh,
                        ) else {
                            continue;
                        };
                        let (d2, t) = point_to_segment_dist_sq_2d(sx, sy, ax, ay, bx, by);
                        if d2 <= radius_sq {
                            let depth = az_ndc + (bz_ndc - az_ndc) * t;
                            if is_better_hit(&poly_best, d2, depth) {
                                poly_best = Some((d2, depth, ()));
                            }
                        }
                    }
                    if let Some((d2, depth, _)) = poly_best {
                        if is_better_hit(&best_line, d2, depth) {
                            best_line = Some((d2, depth, key));
                        }
                    }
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
                    let key = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Text,
                        element_id: cad_text_entity_id(layer, txt_idx),
                    };
                    if !self.selection.is_hidden(&key) {
                        continue;
                    }
                    if let Some((px, py, depth)) =
                        project_world_to_screen_f64(vp, origin, txt.position, vw, vh)
                    {
                        let d2 = (px - sx).powi(2) + (py - sy).powi(2);
                        if d2 <= radius_sq && is_better_hit(&best_pt, d2, depth) {
                            best_pt = Some((d2, depth, key));
                        }
                    }
                }
            }
        }

        Ok(best_pt.or(best_line).map(|(_, _, k)| k))
    }
}

// =============================================================================
// Slice SEL3: Select Similar, Floating Filter Form, Visual Overrides & .hvxspec
// =============================================================================

const COLOR_MATCH_EPS: f32 = (1.0 / 255.0) + 1e-6;
const LINEWEIGHT_MATCH_EPS: f32 = 1e-3;

/// Convert [`InspectedElementKind`] to canonical spec string (`"Point"`, `"Line"`, `"Polygon"`, `"Text"`).
pub fn element_kind_to_spec_str(kind: InspectedElementKind) -> &'static str {
    match kind {
        InspectedElementKind::Point => "Point",
        InspectedElementKind::Line => "Line",
        InspectedElementKind::Polygon => "Polygon",
        InspectedElementKind::Text => "Text",
        InspectedElementKind::TinTriangle => "TinTriangle",
    }
}

/// Parse canonical spec string into [`InspectedElementKind`] (case-insensitive).
pub fn element_kind_from_spec_str(s: &str) -> Option<InspectedElementKind> {
    match s.trim().to_ascii_lowercase().as_str() {
        "point" => Some(InspectedElementKind::Point),
        "line" => Some(InspectedElementKind::Line),
        "polygon" => Some(InspectedElementKind::Polygon),
        "text" => Some(InspectedElementKind::Text),
        _ => None,
    }
}

/// Convert [`CadMarkerStyle`] to canonical spec string.
pub fn marker_style_to_spec_str(style: CadMarkerStyle) -> &'static str {
    match style {
        CadMarkerStyle::Dot => "Dot",
        CadMarkerStyle::Plus => "Plus",
        CadMarkerStyle::Cross => "Cross",
        CadMarkerStyle::Square => "Square",
        CadMarkerStyle::Diamond => "Diamond",
        CadMarkerStyle::Triangle => "Triangle",
        CadMarkerStyle::Circle => "Circle",
    }
}

/// Parse canonical spec string into [`CadMarkerStyle`] (case-insensitive).
pub fn marker_style_from_spec_str(s: &str) -> Option<CadMarkerStyle> {
    match s.trim().to_ascii_lowercase().as_str() {
        "dot" => Some(CadMarkerStyle::Dot),
        "plus" => Some(CadMarkerStyle::Plus),
        "cross" => Some(CadMarkerStyle::Cross),
        "square" => Some(CadMarkerStyle::Square),
        "diamond" => Some(CadMarkerStyle::Diamond),
        "triangle" => Some(CadMarkerStyle::Triangle),
        "circle" => Some(CadMarkerStyle::Circle),
        _ => None,
    }
}

#[inline]
fn colors_match_rgba(a: [f32; 4], b: [f32; 4]) -> bool {
    (a[0] - b[0]).abs() <= COLOR_MATCH_EPS
        && (a[1] - b[1]).abs() <= COLOR_MATCH_EPS
        && (a[2] - b[2]).abs() <= COLOR_MATCH_EPS
        && (a[3] - b[3]).abs() <= COLOR_MATCH_EPS
}

#[inline]
fn lineweights_match_mm(a: f32, b: f32) -> bool {
    (a - b).abs() <= LINEWEIGHT_MATCH_EPS
}

#[inline]
fn linetypes_match(
    a_pat: Option<&LineTypePattern>,
    a_name: Option<&str>,
    b_pat: Option<&LineTypePattern>,
    b_name: Option<&str>,
) -> bool {
    match (a_pat, b_pat) {
        (Some(pa), Some(pb)) => {
            if pa == pb {
                return true;
            }
            if let (Some(na), Some(nb)) = (a_name, b_name) {
                return na.trim().eq_ignore_ascii_case(nb.trim());
            }
            pa.display_label().eq_ignore_ascii_case(pb.display_label())
        }
        (None, None) => true,
        _ => false,
    }
}

#[inline]
fn layer_group_key(layer: &BoundaryLayerState) -> Option<String> {
    if let Some(ref src) = layer.hvxgrp_cold_source {
        return Some(src.path.to_string_lossy().to_ascii_lowercase());
    }
    if let Some(ref p) = layer.source_path {
        return Some(p.to_string_lossy().to_ascii_lowercase());
    }
    if let Some(ref g) = layer.file_group_name {
        let trimmed = g.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_ascii_lowercase());
        }
    }
    None
}

#[inline]
fn fallback_layer_lineweight_mm(layer: &BoundaryLayerState, raw_layer_name: Option<&str>) -> f32 {
    if let Some(ref raw) = layer.raw_data {
        if let Some(name) = raw_layer_name {
            if let Some(mm) = raw.layer_styles.get(name).and_then(|s| s.lineweight_mm) {
                return mm;
            }
        }
        if let Some(mm) = raw
            .layer_styles
            .get(&layer.name)
            .and_then(|s| s.lineweight_mm)
        {
            return mm;
        }
    }
    // Inverse of `lineweight_mm_to_px` (`1.15 + mm * 3.0`), rounded to 0.01 mm.
    let approx = ((layer.line_width_px - 1.15) / 3.0).max(0.0);
    (approx * 100.0).round() / 100.0
}

#[inline]
fn apply_criterion_op(raw_match: bool, op: FilterCriterionOp) -> bool {
    match op {
        FilterCriterionOp::Add => raw_match,
        FilterCriterionOp::Remove => !raw_match,
    }
}

/// Evaluate whether `attrs` satisfies all enabled criteria in `spec` (AND across criteria,
/// with per-criterion `+` Add / `-` Remove polarity).
pub fn element_matches_filter_spec(
    attrs: &ResolvedCadElementAttrs,
    spec: &SelectionFilterSpec,
) -> bool {
    if spec.object_enabled {
        let elem_str = element_kind_to_spec_str(attrs.elem_ref.kind);
        let raw = spec
            .object_kinds
            .iter()
            .any(|k| k.trim().eq_ignore_ascii_case(elem_str));
        if !apply_criterion_op(raw, spec.object_op) {
            return false;
        }
    }

    if spec.color_enabled {
        let raw = spec
            .color_rgba
            .is_some_and(|target| colors_match_rgba(attrs.color, target));
        if !apply_criterion_op(raw, spec.color_op) {
            return false;
        }
    }

    if spec.linetype_enabled {
        let raw = match spec.linetype_name.as_deref().map(str::trim) {
            Some(target) if !target.is_empty() => {
                let target_pat = LineTypePattern::from_dxf_ltype(target, None);
                attrs.linetype.as_ref().is_some_and(|pat| {
                    pat == &target_pat
                        || pat.display_label().eq_ignore_ascii_case(target)
                        || attrs
                            .linetype_name
                            .as_deref()
                            .is_some_and(|n| n.trim().eq_ignore_ascii_case(target))
                })
            }
            _ => false,
        };
        if !apply_criterion_op(raw, spec.linetype_op) {
            return false;
        }
    }

    if spec.lineweight_enabled {
        let raw = match (spec.lineweight_mm, attrs.lineweight_mm) {
            (Some(target), Some(actual)) => lineweights_match_mm(actual, target),
            _ => false,
        };
        if !apply_criterion_op(raw, spec.lineweight_op) {
            return false;
        }
    }

    if spec.marker_enabled {
        let raw = spec
            .marker_style
            .as_deref()
            .and_then(marker_style_from_spec_str)
            .is_some_and(|target| attrs.marker == Some(target));
        if !apply_criterion_op(raw, spec.marker_op) {
            return false;
        }
    }

    if spec.layer_enabled {
        let pat = spec.layer_wildcard.trim();
        let raw = !pat.is_empty() && wildcard_match_ci(pat, &attrs.layer_name);
        if !apply_criterion_op(raw, spec.layer_op) {
            return false;
        }
    }

    if spec.name_enabled {
        let pat = spec.name_pattern.trim();
        let raw = !pat.is_empty()
            && attrs
                .element_name
                .as_deref()
                .is_some_and(|n| wildcard_match_ci(pat, n));
        if !apply_criterion_op(raw, spec.name_op) {
            return false;
        }
    }

    if spec.group_enabled {
        let pat = spec.group_pattern.trim();
        let raw = !pat.is_empty()
            && attrs
                .group_tag
                .as_deref()
                .is_some_and(|g| wildcard_match_ci(pat, g));
        if !apply_criterion_op(raw, spec.group_op) {
            return false;
        }
    }

    if spec.metadata_enabled {
        let key = spec.metadata_key.trim();
        let val_pat = spec.metadata_pattern.trim();
        let raw = if key.is_empty() {
            if val_pat.is_empty() {
                !attrs.custom_metadata.is_empty()
            } else {
                attrs
                    .custom_metadata
                    .values()
                    .any(|v| wildcard_match_ci(val_pat, v))
            }
        } else {
            let found = attrs
                .custom_metadata
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.as_str())
                .or_else(|| {
                    if key.eq_ignore_ascii_case("name") {
                        attrs.element_name.as_deref()
                    } else if key.eq_ignore_ascii_case("group") {
                        attrs.group_tag.as_deref()
                    } else {
                        None
                    }
                });
            match found {
                Some(v) => val_pat.is_empty() || wildcard_match_ci(val_pat, v),
                None => false,
            }
        };
        if !apply_criterion_op(raw, spec.metadata_op) {
            return false;
        }
    }

    true
}

impl AppState {
    // -------------------------------------------------------------------------
    // Element Attribute Resolution & UI Option Collectors
    // -------------------------------------------------------------------------

    /// Resolve base CAD attributes for a specific `ViewportElementRef` (even if hidden).
    pub fn resolve_cad_element_attrs(
        &self,
        elem_ref: &ViewportElementRef,
    ) -> Option<ResolvedCadElementAttrs> {
        let layer = self.boundaries.iter().find(|b| b.id == elem_ref.layer_id)?;
        let gkey = layer_group_key(layer);

        if let Some(ref raw) = layer.raw_data {
            let meta = raw.entity_metadata(elem_ref.element_id);
            let meta_name = meta.and_then(|m| m.name.clone()).filter(|s| !s.is_empty());
            let meta_group = meta.and_then(|m| m.group.clone()).filter(|s| !s.is_empty());
            let custom_metadata = meta.map(|m| m.custom.clone()).unwrap_or_default();

            match elem_ref.kind {
                InspectedElementKind::Point => {
                    for (idx, _) in raw.points.points.iter().enumerate() {
                        if cad_point_entity_id(layer, idx) == elem_ref.element_id {
                            let color = if layer.use_entity_styles {
                                raw.point_colors
                                    .get(idx)
                                    .copied()
                                    .flatten()
                                    .unwrap_or(layer.color)
                            } else {
                                layer.color
                            };
                            let marker = raw
                                .point_markers
                                .get(idx)
                                .copied()
                                .flatten()
                                .unwrap_or(CadMarkerStyle::Dot);
                            return Some(ResolvedCadElementAttrs {
                                elem_ref: elem_ref.clone(),
                                layer_name: layer.name.clone(),
                                group_key: gkey,
                                color,
                                linetype: None,
                                linetype_name: None,
                                lineweight_mm: None,
                                marker: Some(marker),
                                element_name: meta_name,
                                group_tag: meta_group,
                                custom_metadata,
                            });
                        }
                    }
                }
                InspectedElementKind::Line | InspectedElementKind::Polygon => {
                    for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                        if poly.vertices.len() < 2 {
                            continue;
                        }
                        if cad_polyline_entity_id(layer, poly_idx) == elem_ref.element_id {
                            let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                            let actual_kind = if is_closed {
                                InspectedElementKind::Polygon
                            } else {
                                InspectedElementKind::Line
                            };
                            if actual_kind != elem_ref.kind {
                                continue;
                            }
                            let ent = if layer.use_entity_styles {
                                raw.polyline_styles.get(poly_idx).and_then(|o| o.as_ref())
                            } else {
                                None
                            };
                            let color = ent.and_then(|e| e.color).unwrap_or(layer.color);
                            let lt = ent
                                .and_then(|e| e.linetype.clone())
                                .unwrap_or_else(|| layer.linetype.clone());
                            let lt_name = ent
                                .and_then(|e| e.linetype_name.clone())
                                .unwrap_or_else(|| lt.display_label().to_string());
                            let lw = ent.and_then(|e| e.lineweight_mm).unwrap_or_else(|| {
                                fallback_layer_lineweight_mm(layer, Some(&poly.layer))
                            });
                            let element_name = meta_name
                                .or_else(|| poly.string_id.clone().filter(|s| !s.is_empty()));
                            return Some(ResolvedCadElementAttrs {
                                elem_ref: elem_ref.clone(),
                                layer_name: layer.name.clone(),
                                group_key: gkey,
                                color,
                                linetype: Some(lt),
                                linetype_name: Some(lt_name),
                                lineweight_mm: Some(lw),
                                marker: None,
                                element_name,
                                group_tag: meta_group,
                                custom_metadata,
                            });
                        }
                    }
                }
                InspectedElementKind::Text => {
                    for (txt_idx, _) in layer.texts.iter().enumerate() {
                        if cad_text_entity_id(layer, txt_idx) == elem_ref.element_id {
                            return Some(ResolvedCadElementAttrs {
                                elem_ref: elem_ref.clone(),
                                layer_name: layer.name.clone(),
                                group_key: gkey,
                                color: layer.color,
                                linetype: None,
                                linetype_name: None,
                                lineweight_mm: None,
                                marker: None,
                                element_name: meta_name,
                                group_tag: meta_group,
                                custom_metadata,
                            });
                        }
                    }
                }
                InspectedElementKind::TinTriangle => return None,
            }
        } else if elem_ref.kind == InspectedElementKind::Polygon {
            for (feat_idx, feat) in layer.features.iter().enumerate() {
                let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                if id == elem_ref.element_id {
                    let lt = layer.linetype.clone();
                    let lt_name = lt.display_label().to_string();
                    let lw = fallback_layer_lineweight_mm(layer, None);
                    return Some(ResolvedCadElementAttrs {
                        elem_ref: elem_ref.clone(),
                        layer_name: layer.name.clone(),
                        group_key: gkey,
                        color: layer.color,
                        linetype: Some(lt),
                        linetype_name: Some(lt_name),
                        lineweight_mm: Some(lw),
                        marker: None,
                        element_name: Some(feat.label.clone()).filter(|s| !s.is_empty()),
                        group_tag: None,
                        custom_metadata: BTreeMap::new(),
                    });
                }
            }
        }

        None
    }

    /// Collect resolved attributes for all CAD elements across displayed layers.
    fn collect_displayed_cad_element_attrs(
        &self,
        include_hidden: bool,
    ) -> Vec<ResolvedCadElementAttrs> {
        let mut out = Vec::new();
        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            let gkey = layer_group_key(layer);
            if let Some(ref raw) = layer.raw_data {
                for idx in 0..raw.points.points.len() {
                    let id = cad_point_entity_id(layer, idx);
                    let elem_ref = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Point,
                        element_id: id,
                    };
                    if !include_hidden && self.selection.is_hidden(&elem_ref) {
                        continue;
                    }
                    let meta = raw.entity_metadata(id);
                    let color = if layer.use_entity_styles {
                        raw.point_colors
                            .get(idx)
                            .copied()
                            .flatten()
                            .unwrap_or(layer.color)
                    } else {
                        layer.color
                    };
                    let marker = raw
                        .point_markers
                        .get(idx)
                        .copied()
                        .flatten()
                        .unwrap_or(CadMarkerStyle::Dot);
                    out.push(ResolvedCadElementAttrs {
                        elem_ref,
                        layer_name: layer.name.clone(),
                        group_key: gkey.clone(),
                        color,
                        linetype: None,
                        linetype_name: None,
                        lineweight_mm: None,
                        marker: Some(marker),
                        element_name: meta.and_then(|m| m.name.clone()).filter(|s| !s.is_empty()),
                        group_tag: meta.and_then(|m| m.group.clone()).filter(|s| !s.is_empty()),
                        custom_metadata: meta.map(|m| m.custom.clone()).unwrap_or_default(),
                    });
                }

                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if poly.vertices.len() < 2 {
                        continue;
                    }
                    let is_closed = is_polyline_closed(&poly.vertices, poly.closed);
                    let kind = if is_closed {
                        InspectedElementKind::Polygon
                    } else {
                        InspectedElementKind::Line
                    };
                    let id = cad_polyline_entity_id(layer, poly_idx);
                    let elem_ref = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind,
                        element_id: id,
                    };
                    if !include_hidden && self.selection.is_hidden(&elem_ref) {
                        continue;
                    }
                    let meta = raw.entity_metadata(id);
                    let ent = if layer.use_entity_styles {
                        raw.polyline_styles.get(poly_idx).and_then(|o| o.as_ref())
                    } else {
                        None
                    };
                    let color = ent.and_then(|e| e.color).unwrap_or(layer.color);
                    let lt = ent
                        .and_then(|e| e.linetype.clone())
                        .unwrap_or_else(|| layer.linetype.clone());
                    let lt_name = ent
                        .and_then(|e| e.linetype_name.clone())
                        .unwrap_or_else(|| lt.display_label().to_string());
                    let lw = ent
                        .and_then(|e| e.lineweight_mm)
                        .unwrap_or_else(|| fallback_layer_lineweight_mm(layer, Some(&poly.layer)));
                    let element_name = meta
                        .and_then(|m| m.name.clone())
                        .filter(|s| !s.is_empty())
                        .or_else(|| poly.string_id.clone().filter(|s| !s.is_empty()));
                    out.push(ResolvedCadElementAttrs {
                        elem_ref,
                        layer_name: layer.name.clone(),
                        group_key: gkey.clone(),
                        color,
                        linetype: Some(lt),
                        linetype_name: Some(lt_name),
                        lineweight_mm: Some(lw),
                        marker: None,
                        element_name,
                        group_tag: meta.and_then(|m| m.group.clone()).filter(|s| !s.is_empty()),
                        custom_metadata: meta.map(|m| m.custom.clone()).unwrap_or_default(),
                    });
                }
            } else {
                for (feat_idx, feat) in layer.features.iter().enumerate() {
                    let id = u64::from(feat.id).max((feat_idx + 1) as u64);
                    let elem_ref = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Polygon,
                        element_id: id,
                    };
                    if !include_hidden && self.selection.is_hidden(&elem_ref) {
                        continue;
                    }
                    let lt = layer.linetype.clone();
                    let lt_name = lt.display_label().to_string();
                    let lw = fallback_layer_lineweight_mm(layer, None);
                    out.push(ResolvedCadElementAttrs {
                        elem_ref,
                        layer_name: layer.name.clone(),
                        group_key: gkey.clone(),
                        color: layer.color,
                        linetype: Some(lt),
                        linetype_name: Some(lt_name),
                        lineweight_mm: Some(lw),
                        marker: None,
                        element_name: Some(feat.label.clone()).filter(|s| !s.is_empty()),
                        group_tag: None,
                        custom_metadata: BTreeMap::new(),
                    });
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
                    let id = cad_text_entity_id(layer, txt_idx);
                    let elem_ref = ViewportElementRef {
                        layer_id: layer.id.clone(),
                        kind: InspectedElementKind::Text,
                        element_id: id,
                    };
                    if !include_hidden && self.selection.is_hidden(&elem_ref) {
                        continue;
                    }
                    let meta = layer.raw_data.as_ref().and_then(|r| r.entity_metadata(id));
                    out.push(ResolvedCadElementAttrs {
                        elem_ref,
                        layer_name: layer.name.clone(),
                        group_key: gkey.clone(),
                        color: layer.color,
                        linetype: None,
                        linetype_name: None,
                        lineweight_mm: None,
                        marker: None,
                        element_name: meta.and_then(|m| m.name.clone()).filter(|s| !s.is_empty()),
                        group_tag: meta.and_then(|m| m.group.clone()).filter(|s| !s.is_empty()),
                        custom_metadata: meta.map(|m| m.custom.clone()).unwrap_or_default(),
                    });
                }
            }
        }
        out
    }

    /// Collect distinct colors, linetypes, lineweights, layer names, and custom metadata keys
    /// currently present in loaded CAD layers for the `Filter` UI pickers.
    pub fn collect_filter_picker_options(&self) -> FilterPickerOptions {
        let mut colors: Vec<[f32; 4]> = Vec::new();
        let mut linetypes: Vec<String> = vec![
            "Solid".to_string(),
            "Dashed".to_string(),
            "Dotted".to_string(),
            "Dash-Dot".to_string(),
            "Dash-Dot-Dot".to_string(),
            "Center".to_string(),
        ];
        let mut weights: Vec<f32> = Vec::new();
        let mut layers: Vec<String> = Vec::new();
        let mut meta_keys: Vec<String> = Vec::new();

        for layer in &self.boundaries {
            if !layers.iter().any(|l| l == &layer.name) {
                layers.push(layer.name.clone());
            }
            if !colors.iter().any(|&c| colors_match_rgba(c, layer.color)) {
                colors.push(layer.color);
            }
            let lt_lbl = layer.linetype.display_label().to_string();
            if !linetypes.iter().any(|l| l.eq_ignore_ascii_case(&lt_lbl)) {
                linetypes.push(lt_lbl);
            }
            let layer_lw = fallback_layer_lineweight_mm(layer, None);
            if !weights.iter().any(|&w| lineweights_match_mm(w, layer_lw)) {
                weights.push(layer_lw);
            }
            if let Some(ref raw) = layer.raw_data {
                for c in raw.point_colors.iter().flatten() {
                    if !colors.iter().any(|&x| colors_match_rgba(x, *c)) {
                        colors.push(*c);
                    }
                }
                for st in raw.polyline_styles.iter().flatten() {
                    if let Some(c) = st.color {
                        if !colors.iter().any(|&x| colors_match_rgba(x, c)) {
                            colors.push(c);
                        }
                    }
                    if let Some(mm) = st.lineweight_mm {
                        if !weights.iter().any(|&w| lineweights_match_mm(w, mm)) {
                            weights.push(mm);
                        }
                    }
                    if let Some(ref name) = st.linetype_name {
                        let t = name.trim();
                        if !t.is_empty() && !linetypes.iter().any(|l| l.eq_ignore_ascii_case(t)) {
                            linetypes.push(t.to_string());
                        }
                    }
                }
                for meta in raw.entity_metadata.values() {
                    for k in meta.custom.keys() {
                        if !meta_keys.iter().any(|x| x.eq_ignore_ascii_case(k)) {
                            meta_keys.push(k.clone());
                        }
                    }
                }
            }
        }

        weights.sort_by(|a, b| a.total_cmp(b));
        layers.sort();
        meta_keys.sort();
        FilterPickerOptions {
            colors,
            linetypes,
            weights,
            layers,
            meta_keys,
        }
    }

    // -------------------------------------------------------------------------
    // Select Similar (Spec §3.1)
    // -------------------------------------------------------------------------

    /// Primary reference element for `Select Similar` (the last element in `selected_elements`).
    pub fn select_similar_reference(&self) -> Option<ViewportElementRef> {
        self.element_inspect.selected_elements.last().cloned()
    }

    /// Open the `Select Similar` dialog if at least one reference element is selected.
    pub fn open_select_similar_dialog(&mut self) -> bool {
        if self.select_similar_reference().is_none() {
            self.status_message =
                "Select Similar requires at least one selected reference element.".to_string();
            return false;
        }
        self.selection.show_select_similar_dialog = true;
        true
    }

    /// Execute `Select Similar` using the last selected element as reference, applying AND logic
    /// across enabled criteria and the chosen [`SelectionPromotion`] scope.
    ///
    /// Adds matching non-hidden elements to `selected_elements` (deduplicated, saving history)
    /// and returns the number of newly added elements.
    pub fn apply_select_similar(
        &mut self,
        criteria: &SelectSimilarCriteria,
    ) -> Result<usize, AppError> {
        let Some(ref_elem) = self.select_similar_reference() else {
            return Err(AppError::InvalidParameter(
                "Select Similar requires at least one selected reference element.".to_string(),
            ));
        };
        let Some(ref_attrs) = self.resolve_cad_element_attrs(&ref_elem) else {
            return Err(AppError::InvalidParameter(
                "Reference element could not be resolved in loaded CAD layers.".to_string(),
            ));
        };

        let candidates = self.collect_displayed_cad_element_attrs(false);
        let mut combined = self.element_inspect.selected_elements.clone();
        let mut seen: HashSet<ViewportElementRef> = combined.iter().cloned().collect();
        let mut newly_added = 0usize;

        for cand in candidates {
            // 1. Selection Promotion scope check
            let in_scope = match criteria.promotion {
                SelectionPromotion::CurrentLayerOnly => {
                    cand.elem_ref.layer_id == ref_attrs.elem_ref.layer_id
                }
                SelectionPromotion::CurrentGroupOrFile => {
                    cand.elem_ref.layer_id == ref_attrs.elem_ref.layer_id
                        || (ref_attrs.group_key.is_some() && cand.group_key == ref_attrs.group_key)
                }
                SelectionPromotion::AllVisibleLayers => true,
            };
            if !in_scope {
                continue;
            }

            // 2. AND criteria checks
            if criteria.like_object && cand.elem_ref.kind != ref_attrs.elem_ref.kind {
                continue;
            }
            if criteria.like_color && !colors_match_rgba(cand.color, ref_attrs.color) {
                continue;
            }
            if criteria.like_line
                && (ref_attrs.linetype.is_none()
                    || !linetypes_match(
                        cand.linetype.as_ref(),
                        cand.linetype_name.as_deref(),
                        ref_attrs.linetype.as_ref(),
                        ref_attrs.linetype_name.as_deref(),
                    ))
            {
                continue;
            }
            if criteria.like_weight {
                let matched = match (cand.lineweight_mm, ref_attrs.lineweight_mm) {
                    (Some(a), Some(b)) => lineweights_match_mm(a, b),
                    _ => false,
                };
                if !matched {
                    continue;
                }
            }
            if criteria.like_marker
                && (ref_attrs.marker.is_none() || cand.marker != ref_attrs.marker)
            {
                continue;
            }
            if criteria.like_group {
                let matched = match (cand.group_tag.as_deref(), ref_attrs.group_tag.as_deref()) {
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    (None, None) => true,
                    _ => false,
                };
                if !matched {
                    continue;
                }
            }

            if seen.insert(cand.elem_ref.clone()) {
                combined.push(cand.elem_ref);
                newly_added += 1;
            }
        }

        let total = self.set_selected_elements_with_history(combined);
        self.status_message = format!(
            "Select Similar ({}): added {newly_added} element(s) ({total} total selected).",
            criteria.promotion.label()
        );
        Ok(newly_added)
    }

    // -------------------------------------------------------------------------
    // Floating Filter Form — All 16 Actions (Spec §3.2)
    // -------------------------------------------------------------------------

    /// Action #2: `Filter Current Set` — retain only elements in `selected_elements` that match
    /// the active `selection.filter_spec` criteria.
    pub fn filter_current_selection(&mut self) -> usize {
        let spec = self.selection.filter_spec.clone();
        let mut kept = Vec::new();
        for elem in &self.element_inspect.selected_elements {
            if self.selection.is_hidden(elem) {
                continue;
            }
            if let Some(attrs) = self.resolve_cad_element_attrs(elem) {
                if element_matches_filter_spec(&attrs, &spec) {
                    kept.push(elem.clone());
                }
            }
        }
        let total = self.set_selected_elements_with_history(kept);
        self.status_message = format!("Filter Current Set: {total} element(s) remain selected.");
        total
    }

    /// Action #3: `Filter and Add All Elements` — keep existing `selected_elements` and add all
    /// displayed non-hidden CAD elements that match `selection.filter_spec`.
    pub fn filter_and_add_all_elements(&mut self) -> usize {
        let spec = self.selection.filter_spec.clone();
        let candidates = self.collect_displayed_cad_element_attrs(false);
        let mut combined = self.element_inspect.selected_elements.clone();
        let mut seen: HashSet<ViewportElementRef> = combined.iter().cloned().collect();
        let mut added = 0usize;

        for attrs in candidates {
            if element_matches_filter_spec(&attrs, &spec) && seen.insert(attrs.elem_ref.clone()) {
                combined.push(attrs.elem_ref);
                added += 1;
            }
        }
        let total = self.set_selected_elements_with_history(combined);
        self.status_message =
            format!("Filter and Add All Elements: added {added} element(s) ({total} total).");
        total
    }

    /// Action #4: `Selection Colours On/Off` — toggle viewport selection highlight colours
    /// while keeping `selected_elements` active in memory.
    pub fn toggle_selection_colors(&mut self) -> bool {
        let next = !self.selection.selection_colors_enabled;
        self.set_selection_colors_enabled(next);
        next
    }

    /// Explicitly set `Selection Colours` highlight state.
    pub fn set_selection_colors_enabled(&mut self, enabled: bool) {
        self.selection.selection_colors_enabled = enabled;
        self.sync_viewport_selection_overlay();
        self.status_message = if enabled {
            "Selection Colours: ON.".to_string()
        } else {
            "Selection Colours: OFF (selection remains active in memory).".to_string()
        };
    }

    /// Action #6: `Restore Hidden Elements on Options` — unhide elements in `hidden_elements`
    /// that do **NOT** match the active filter criteria.
    pub fn restore_hidden_elements_not_matching_filter(&mut self) -> usize {
        self.restore_hidden_elements_by_filter(false)
    }

    /// Action #7: `Show Hidden Elements Matching Options` — unhide elements in `hidden_elements`
    /// that **DO** match the active filter criteria.
    pub fn show_hidden_elements_matching_filter(&mut self) -> usize {
        self.restore_hidden_elements_by_filter(true)
    }

    fn restore_hidden_elements_by_filter(&mut self, restore_matching: bool) -> usize {
        if self.selection.hidden_elements.is_empty() {
            self.status_message = "No hidden elements to restore.".to_string();
            return 0;
        }
        let spec = self.selection.filter_spec.clone();
        let hidden_snapshot: Vec<ViewportElementRef> =
            self.selection.hidden_elements.iter().cloned().collect();
        let mut to_restore = Vec::new();
        for elem in hidden_snapshot {
            if let Some(attrs) = self.resolve_cad_element_attrs(&elem) {
                let matched = element_matches_filter_spec(&attrs, &spec);
                if matched == restore_matching {
                    to_restore.push(elem);
                }
            }
        }
        let mut affected_layers: HashSet<String> = HashSet::new();
        for elem in &to_restore {
            if self.selection.hidden_elements.remove(elem) {
                affected_layers.insert(elem.layer_id.clone());
            }
        }
        for layer_id in affected_layers {
            self.rebuild_cad_layer_gpu_overlays(&layer_id);
        }
        self.sync_hidden_ghost_overlay();
        self.sync_viewport_selection_overlay();
        let count = to_restore.len();
        self.status_message = if restore_matching {
            format!("Show Hidden Elements Matching Options: restored {count} element(s).")
        } else {
            format!("Restore Hidden Elements on Options: restored {count} element(s).")
        };
        count
    }

    /// Action #10: `Clear Filter` — reset all filter criteria checkboxes and inputs.
    pub fn clear_filter_spec(&mut self) {
        self.selection.filter_spec = SelectionFilterSpec::default();
        self.status_message = "Filter criteria cleared.".to_string();
    }

    /// Action #11: `Selection Set Attributes` — apply non-destructive in-memory visual overrides
    /// (`color`, `lineweight_mm`, `linetype`) to `selected_elements` for the current session.
    pub fn apply_visual_overrides_to_selection(&mut self, style: CadEntityStyle) -> usize {
        if self.element_inspect.selected_elements.is_empty() {
            self.status_message = "Visual Overrides: no elements selected.".to_string();
            return 0;
        }
        if style.is_empty() {
            self.status_message = "Visual Overrides: no override attribute enabled.".to_string();
            return 0;
        }
        let mut affected_layers: HashSet<String> = HashSet::new();
        let mut updated = 0usize;
        for elem in &self.element_inspect.selected_elements {
            let entry = self
                .selection
                .visual_overrides
                .entry(elem.clone())
                .or_default();
            if style.color.is_some() {
                entry.color = style.color;
            }
            if style.lineweight_mm.is_some() {
                entry.lineweight_mm = style.lineweight_mm;
            }
            if style.linetype.is_some() {
                entry.linetype = style.linetype.clone();
                entry.linetype_name = style
                    .linetype
                    .as_ref()
                    .map(|lt| lt.display_label().to_string());
            }
            affected_layers.insert(elem.layer_id.clone());
            updated += 1;
        }
        for layer_id in affected_layers {
            self.rebuild_cad_layer_gpu_overlays(&layer_id);
        }
        self.status_message =
            format!("Applied session visual overrides to {updated} selected element(s).");
        updated
    }

    /// Action #11 companion: clear per-session visual overrides for `selected_elements`
    /// (or all overrides if `selected_elements` is empty).
    pub fn clear_visual_overrides(&mut self, selected_only: bool) -> usize {
        let mut affected_layers: HashSet<String> = HashSet::new();
        let mut cleared = 0usize;
        if selected_only && !self.element_inspect.selected_elements.is_empty() {
            for elem in &self.element_inspect.selected_elements {
                if self.selection.visual_overrides.remove(elem).is_some() {
                    affected_layers.insert(elem.layer_id.clone());
                    cleared += 1;
                }
            }
        } else {
            for elem in self.selection.visual_overrides.keys() {
                affected_layers.insert(elem.layer_id.clone());
            }
            cleared = self.selection.visual_overrides.len();
            self.selection.visual_overrides.clear();
        }
        for layer_id in affected_layers {
            self.rebuild_cad_layer_gpu_overlays(&layer_id);
        }
        self.status_message = format!("Cleared {cleared} session visual override(s).");
        cleared
    }

    /// Action #16: `Pick Element for a Filter` — enter single-click pick mode in viewport.
    pub fn start_pick_filter_element_mode(&mut self) {
        self.selection.clear_drafts();
        self.selection.show_filter_window = true;
        self.interaction_mode = InteractionMode::PickFilterElement;
        self.status_message =
            "Pick Element for a Filter: click an element in viewport to populate filter criteria (Q/Esc to cancel)."
                .to_string();
    }

    /// Action #16 viewport handler: click 1 element at `(sx, sy)` and auto-populate `filter_spec`.
    pub fn pick_element_for_filter_at_screen(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<Option<ViewportElementRef>, AppError> {
        let Some(hit) = self.find_nearest_cad_element_hover(sx, sy, vw, vh, false)? else {
            self.status_message =
                "Pick Element for a Filter: no element found under cursor.".to_string();
            return Ok(None);
        };
        let elem_ref = ViewportElementRef {
            layer_id: hit.layer_id,
            kind: hit.kind,
            element_id: hit.element_id,
        };
        self.populate_filter_from_element(&elem_ref)?;
        self.interaction_mode = InteractionMode::Navigate;
        Ok(Some(elem_ref))
    }

    /// Populate `selection.filter_spec` directly from the resolved attributes of `elem_ref`.
    pub fn populate_filter_from_element(
        &mut self,
        elem_ref: &ViewportElementRef,
    ) -> Result<(), AppError> {
        let Some(attrs) = self.resolve_cad_element_attrs(elem_ref) else {
            return Err(AppError::InvalidParameter(
                "Could not resolve attributes for picked element.".to_string(),
            ));
        };

        let first_custom = attrs.custom_metadata.iter().next();
        let spec = SelectionFilterSpec {
            object_enabled: true,
            object_op: FilterCriterionOp::Add,
            object_kinds: vec![element_kind_to_spec_str(attrs.elem_ref.kind).to_string()],
            color_enabled: true,
            color_op: FilterCriterionOp::Add,
            color_rgba: Some(attrs.color),
            linetype_enabled: attrs.linetype_name.is_some(),
            linetype_op: FilterCriterionOp::Add,
            linetype_name: attrs.linetype_name.clone(),
            lineweight_enabled: attrs.lineweight_mm.is_some(),
            lineweight_op: FilterCriterionOp::Add,
            lineweight_mm: attrs.lineweight_mm,
            marker_enabled: attrs.marker.is_some(),
            marker_op: FilterCriterionOp::Add,
            marker_style: attrs
                .marker
                .map(|m| marker_style_to_spec_str(m).to_string()),
            layer_enabled: true,
            layer_op: FilterCriterionOp::Add,
            layer_wildcard: attrs.layer_name.clone(),
            name_enabled: attrs.element_name.is_some(),
            name_op: FilterCriterionOp::Add,
            name_pattern: attrs.element_name.clone().unwrap_or_default(),
            group_enabled: attrs.group_tag.is_some(),
            group_op: FilterCriterionOp::Add,
            group_pattern: attrs.group_tag.clone().unwrap_or_default(),
            metadata_enabled: first_custom.is_some(),
            metadata_op: FilterCriterionOp::Add,
            metadata_key: first_custom.map(|(k, _)| k.clone()).unwrap_or_default(),
            metadata_pattern: first_custom.map(|(_, v)| v.clone()).unwrap_or_default(),
        };

        self.selection.filter_spec = spec;
        self.selection.show_filter_window = true;
        self.status_message = format!(
            "Populated Filter from {} #{} on layer '{}'.",
            elem_ref.kind.title_label(),
            elem_ref.element_id,
            attrs.layer_name
        );
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Save / Load Filter & Selection Set `.hvxspec` (Actions #5, #8, #9)
    // -------------------------------------------------------------------------

    /// Action #9: Save active `selection.filter_spec` to `specs/selection/selection_filter/<name>.hvxspec`.
    pub fn save_filter_spec_to_project(&mut self, name: &str) -> Result<PathBuf, AppError> {
        let Some(ref root) = self.project_dir else {
            return Err(AppError::InvalidParameter(
                "No project folder open — use external path save.".to_string(),
            ));
        };
        let env = FormSpecEnvelope::new(
            name.trim(),
            current_utc_iso8601(),
            FormSpecPayload::SelectionFilter(self.selection.filter_spec.clone()),
        );
        let path = save_form_spec_to_project(root, &env)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.status_message = format!("Saved Selection Filter '{}'.", env.name);
        Ok(path)
    }

    /// Save active `selection.filter_spec` to an explicit `.hvxspec` path.
    pub fn save_filter_spec_to_path(&mut self, path: &Path, name: &str) -> Result<(), AppError> {
        let env = FormSpecEnvelope::new(
            name.trim(),
            current_utc_iso8601(),
            FormSpecPayload::SelectionFilter(self.selection.filter_spec.clone()),
        );
        save_form_spec_to_path(path, &env)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.status_message = format!("Saved Selection Filter to '{}'.", path.display());
        Ok(())
    }

    /// Action #8: Load `SelectionFilterSpec` from `specs/selection/selection_filter/<name>.hvxspec`.
    pub fn load_filter_spec_from_project(&mut self, name: &str) -> Result<(), AppError> {
        let Some(ref root) = self.project_dir else {
            return Err(AppError::InvalidParameter(
                "No project folder open.".to_string(),
            ));
        };
        let env = load_form_spec_from_project(
            root,
            SPEC_SUBCATEGORY_SELECTION,
            SPEC_FORM_SELECTION_FILTER,
            name.trim(),
        )
        .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.apply_loaded_filter_envelope(env)
    }

    /// Load `SelectionFilterSpec` from an explicit `.hvxspec` file path.
    pub fn load_filter_spec_from_path(&mut self, path: &Path) -> Result<(), AppError> {
        let env = load_form_spec_from_path(path)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.apply_loaded_filter_envelope(env)
    }

    fn apply_loaded_filter_envelope(&mut self, env: FormSpecEnvelope) -> Result<(), AppError> {
        match env.payload {
            FormSpecPayload::SelectionFilter(spec) => {
                self.selection.filter_spec = spec;
                self.status_message = format!("Loaded Selection Filter '{}'.", env.name);
                Ok(())
            }
            _ => Err(AppError::InvalidParameter(format!(
                "Specification '{}' is form '{}', expected '{}'.",
                env.name, env.form, SPEC_FORM_SELECTION_FILTER
            ))),
        }
    }

    fn build_selection_set_spec(&self) -> SelectionSetSpec {
        let layer_names: HashMap<&str, &str> = self
            .boundaries
            .iter()
            .map(|b| (b.id.as_str(), b.name.as_str()))
            .collect();
        let entries = self
            .element_inspect
            .selected_elements
            .iter()
            .filter_map(|elem| {
                let layer_name = layer_names.get(elem.layer_id.as_str())?;
                Some(SelectionSetEntry {
                    layer_name: (*layer_name).to_string(),
                    kind: element_kind_to_spec_str(elem.kind).to_string(),
                    entity_id: elem.element_id,
                })
            })
            .collect();
        SelectionSetSpec { entries }
    }

    /// Action #5 (Save): Save `selected_elements` to `specs/selection/selection_set/<name>.hvxspec`.
    pub fn save_selection_set_to_project(&mut self, name: &str) -> Result<PathBuf, AppError> {
        let Some(ref root) = self.project_dir else {
            return Err(AppError::InvalidParameter(
                "No project folder open — use external path save.".to_string(),
            ));
        };
        let spec = self.build_selection_set_spec();
        let count = spec.entries.len();
        let env = FormSpecEnvelope::new(
            name.trim(),
            current_utc_iso8601(),
            FormSpecPayload::SelectionSet(spec),
        );
        let path = save_form_spec_to_project(root, &env)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.status_message = format!("Saved Selection Set '{}' ({count} element(s)).", env.name);
        Ok(path)
    }

    /// Save `selected_elements` to an explicit `.hvxspec` path.
    pub fn save_selection_set_to_path(&mut self, path: &Path, name: &str) -> Result<(), AppError> {
        let spec = self.build_selection_set_spec();
        let count = spec.entries.len();
        let env = FormSpecEnvelope::new(
            name.trim(),
            current_utc_iso8601(),
            FormSpecPayload::SelectionSet(spec),
        );
        save_form_spec_to_path(path, &env)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.status_message = format!(
            "Saved Selection Set to '{}' ({count} element(s)).",
            path.display()
        );
        Ok(())
    }

    /// Action #5 (Load): Load `SelectionSetSpec` from `specs/selection/selection_set/<name>.hvxspec`.
    /// Missing layers or entities are skipped with a `WARN` entry logged to Feedback Console.
    /// Returns `(loaded_count, missing_count)`.
    pub fn load_selection_set_from_project(
        &mut self,
        name: &str,
    ) -> Result<(usize, usize), AppError> {
        let Some(ref root) = self.project_dir else {
            return Err(AppError::InvalidParameter(
                "No project folder open.".to_string(),
            ));
        };
        let env = load_form_spec_from_project(
            root,
            SPEC_SUBCATEGORY_SELECTION,
            SPEC_FORM_SELECTION_SET,
            name.trim(),
        )
        .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.apply_loaded_selection_set_envelope(env)
    }

    /// Load `SelectionSetSpec` from an explicit `.hvxspec` file path.
    /// Returns `(loaded_count, missing_count)`.
    pub fn load_selection_set_from_path(
        &mut self,
        path: &Path,
    ) -> Result<(usize, usize), AppError> {
        let env = load_form_spec_from_path(path)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.apply_loaded_selection_set_envelope(env)
    }

    fn apply_loaded_selection_set_envelope(
        &mut self,
        env: FormSpecEnvelope,
    ) -> Result<(usize, usize), AppError> {
        let spec = match env.payload {
            FormSpecPayload::SelectionSet(s) => s,
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Specification '{}' is form '{}', expected '{}'.",
                    env.name, env.form, SPEC_FORM_SELECTION_SET
                )));
            }
        };

        let mut resolved = Vec::new();
        let mut missing = 0usize;
        for entry in &spec.entries {
            let Some(kind) = element_kind_from_spec_str(&entry.kind) else {
                missing += 1;
                self.log_feedback(
                    FeedbackLevel::Warn,
                    format!(
                        "Load Selection '{}': unsupported entity kind '{}' (#{}) on layer '{}' — skipped.",
                        env.name, entry.kind, entry.entity_id, entry.layer_name
                    ),
                );
                continue;
            };
            let layer_match = self
                .boundaries
                .iter()
                .find(|b| b.name == entry.layer_name)
                .or_else(|| {
                    self.boundaries
                        .iter()
                        .find(|b| b.name.eq_ignore_ascii_case(&entry.layer_name))
                });
            let Some(layer) = layer_match else {
                missing += 1;
                self.log_feedback(
                    FeedbackLevel::Warn,
                    format!(
                        "Load Selection '{}': layer '{}' not found for {} #{} — skipped.",
                        env.name, entry.layer_name, entry.kind, entry.entity_id
                    ),
                );
                continue;
            };
            let elem_ref = ViewportElementRef {
                layer_id: layer.id.clone(),
                kind,
                element_id: entry.entity_id,
            };
            if self.resolve_cad_element_attrs(&elem_ref).is_some() {
                resolved.push(elem_ref);
            } else {
                missing += 1;
                self.log_feedback(
                    FeedbackLevel::Warn,
                    format!(
                        "Load Selection '{}': {} #{} not found on layer '{}' — skipped.",
                        env.name, entry.kind, entry.entity_id, entry.layer_name
                    ),
                );
            }
        }

        let loaded = self.set_selected_elements_with_history(resolved);
        self.status_message = if missing > 0 {
            format!(
                "Loaded Selection Set '{}': {loaded} element(s) selected ({missing} missing — see Feedback).",
                env.name
            )
        } else {
            format!(
                "Loaded Selection Set '{}': {loaded} element(s) selected.",
                env.name
            )
        };
        Ok((loaded, missing))
    }

    // -------------------------------------------------------------------------
    // SEL4: Find Elements & Metadata Editing (`DEC-020`)
    // -------------------------------------------------------------------------

    /// Read-only lookup of sparse [`EntityMetadata`] for `(layer_id, entity_id)`.
    pub fn entity_metadata_for(&self, layer_id: &str, entity_id: u64) -> Option<EntityMetadata> {
        if entity_id == 0 {
            return None;
        }
        self.boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .and_then(|b| b.raw_data.as_ref())
            .and_then(|raw| raw.entity_metadata(entity_id))
            .cloned()
    }

    /// Collect all available metadata keys across loaded CAD layers (`Name`, `Group`, plus sorted
    /// distinct custom metadata keys).
    pub fn collect_all_metadata_keys(&self) -> Vec<String> {
        let mut keys = vec![
            METADATA_KEY_NAME.to_string(),
            METADATA_KEY_GROUP.to_string(),
        ];
        let mut custom_keys: Vec<String> = Vec::new();
        for layer in &self.boundaries {
            let Some(ref raw) = layer.raw_data else {
                continue;
            };
            for meta in raw.entity_metadata.values() {
                for k in meta.custom.keys() {
                    if !is_reserved_metadata_key(k)
                        && !custom_keys.iter().any(|x| x.eq_ignore_ascii_case(k))
                    {
                        custom_keys.push(k.clone());
                    }
                }
            }
        }
        custom_keys.sort_by_key(|k| k.to_ascii_lowercase());
        keys.extend(custom_keys);
        keys
    }

    /// Collect distinct metadata keys present on a specific layer.
    ///
    /// When `include_builtin` is `true`, `Name` and `Group` are included at the front.
    pub fn collect_layer_metadata_keys(
        &self,
        layer_id: &str,
        include_builtin: bool,
    ) -> Vec<String> {
        let mut keys = Vec::new();
        if include_builtin {
            keys.push(METADATA_KEY_NAME.to_string());
            keys.push(METADATA_KEY_GROUP.to_string());
        }
        let mut custom_keys: Vec<String> = Vec::new();
        if let Some(raw) = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .and_then(|b| b.raw_data.as_ref())
        {
            for meta in raw.entity_metadata.values() {
                for k in meta.custom.keys() {
                    if !is_reserved_metadata_key(k)
                        && !custom_keys.iter().any(|x| x.eq_ignore_ascii_case(k))
                    {
                        custom_keys.push(k.clone());
                    }
                }
            }
        }
        custom_keys.sort_by_key(|k| k.to_ascii_lowercase());
        keys.extend(custom_keys);
        keys
    }

    /// Open `Find Elements by Metadata` dialog (read-only; available inside or outside Edit Session).
    pub fn open_find_elements_dialog(&mut self, preselect_key: Option<&str>) {
        self.selection.find_elements_dialog.open = true;
        self.selection.find_elements_dialog.metadata_name =
            preselect_key.map(ToOwned::to_owned).unwrap_or_default();
        self.selection.find_elements_dialog.error = None;
        self.selection.find_elements_dialog.last_match_count = None;
    }

    /// Execute `Find Elements by Metadata` (read-only across all visible, loaded, non-hidden CAD layers).
    ///
    /// Performs case-insensitive substring matching on `search_string`, highlights matched elements
    /// in `selected_elements` (preserving selection history), and logs the count to Feedback Console.
    pub fn find_elements_by_metadata(
        &mut self,
        metadata_name: &str,
        search_string: &str,
    ) -> Result<usize, AppError> {
        let key = metadata_name.trim();
        if key.is_empty() {
            return Err(AppError::InvalidParameter(
                "Please select or enter a Metadata Name.".to_string(),
            ));
        }
        let needle = search_string.to_ascii_lowercase();
        let candidates = self.collect_displayed_cad_element_attrs(false);
        let mut matched = Vec::new();

        for attrs in candidates {
            let value_opt: Option<&str> = if key.eq_ignore_ascii_case(METADATA_KEY_NAME) {
                attrs.element_name.as_deref()
            } else if key.eq_ignore_ascii_case(METADATA_KEY_GROUP) {
                attrs.group_tag.as_deref()
            } else {
                attrs
                    .custom_metadata
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map(|(_, v)| v.as_str())
            };

            let Some(val) = value_opt else {
                continue;
            };
            if val.is_empty() {
                continue;
            }
            if needle.is_empty() || val.to_ascii_lowercase().contains(&needle) {
                matched.push(attrs.elem_ref);
            }
        }

        let count = self.set_selected_elements_with_history(matched);
        self.selection.find_elements_dialog.last_match_count = Some(count);
        self.selection.find_elements_dialog.error = None;
        let msg =
            format!("Find Elements ({key} contains '{search_string}'): found {count} element(s).");
        self.log_feedback(FeedbackLevel::Info, msg.clone());
        self.status_message = msg;
        Ok(count)
    }

    fn require_active_edit_metadata_layer(&self) -> Result<String, AppError> {
        let Some(layer_id) = self.active_edit_layer_id().map(ToOwned::to_owned) else {
            return Err(AppError::InvalidParameter(
                "Metadata editing requires an active Edit Session on a .hvxgrp layer.".to_string(),
            ));
        };
        let Some(layer) = self.boundaries.iter().find(|b| b.id == layer_id) else {
            return Err(AppError::InvalidParameter(format!(
                "Active edit layer '{layer_id}' is no longer loaded."
            )));
        };
        let is_hvxgrp = layer
            .source_path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("hvxgrp"));
        if !is_hvxgrp {
            return Err(AppError::InvalidParameter(format!(
                "Layer '{}' is not a .hvxgrp CAD layer.",
                layer.name
            )));
        }
        if layer.raw_data.is_none() {
            return Err(AppError::InvalidParameter(format!(
                "Layer '{}' has no editable CAD raw data loaded.",
                layer.name
            )));
        }
        Ok(layer_id)
    }

    fn commit_metadata_changeset(
        &mut self,
        layer_id: &str,
        label: String,
        changes: Vec<EntityChange>,
    ) -> Result<usize, AppError> {
        let changed_count = changes.len();
        if changed_count == 0 {
            return Ok(0);
        }
        let changeset = EditChangeSet { label, changes };
        {
            let layer = self
                .boundaries
                .iter_mut()
                .find(|b| b.id == layer_id)
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!("Layer '{layer_id}' not found."))
                })?;
            let raw = layer.raw_data.as_mut().ok_or_else(|| {
                AppError::InvalidParameter(format!("Layer '{}' has no raw CAD data.", layer.name))
            })?;
            let stack = self.edit.stacks.entry(layer_id.to_string()).or_default();
            stack
                .apply(raw, changeset)
                .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        }
        self.refresh_edited_layer(layer_id);
        self.selection.details_metadata_draft.dirty = false;
        self.selection.details_metadata_draft.error = None;
        Ok(changed_count)
    }

    /// Open `Add Name Value`, `Add Group Value`, or `Add Metadata` dialog.
    ///
    /// Rejected outside an active Edit Session.
    pub fn open_set_metadata_dialog(
        &mut self,
        kind: SetMetadataDialogKind,
    ) -> Result<(), AppError> {
        let _layer_id = self.require_active_edit_metadata_layer()?;
        self.selection.set_metadata_dialog.open = true;
        self.selection.set_metadata_dialog.kind = kind;
        self.selection.set_metadata_dialog.metadata_name =
            kind.locked_key().map(ToOwned::to_owned).unwrap_or_default();
        self.selection.set_metadata_dialog.metadata_value.clear();
        self.selection.set_metadata_dialog.error = None;
        Ok(())
    }

    /// Set `Name`, `Group`, or custom metadata on all currently selected elements belonging to
    /// the active `.hvxgrp` Edit Session layer in a single atomic `EditChangeSet`.
    pub fn set_metadata_on_selected_elements(
        &mut self,
        metadata_name: &str,
        metadata_value: &str,
    ) -> Result<usize, AppError> {
        let layer_id = self.require_active_edit_metadata_layer()?;
        let key = metadata_name.trim();
        if key.is_empty() {
            return Err(AppError::InvalidParameter(
                "Metadata Name cannot be empty.".to_string(),
            ));
        }

        let mut targets: Vec<(EditEntityKind, u64)> = Vec::new();
        let mut seen: HashSet<(EditEntityKind, u64)> = HashSet::new();
        for elem in &self.element_inspect.selected_elements {
            if elem.layer_id != layer_id {
                continue;
            }
            let Some(kind) = inspected_kind_to_edit_kind(elem.kind) else {
                continue;
            };
            if seen.insert((kind, elem.element_id)) {
                targets.push((kind, elem.element_id));
            }
        }
        if targets.is_empty() {
            return Err(AppError::InvalidParameter(
                "Select at least one element on the active edit layer first.".to_string(),
            ));
        }

        let changes = {
            let layer = self
                .boundaries
                .iter()
                .find(|b| b.id == layer_id)
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!("Layer '{layer_id}' not found."))
                })?;
            let raw = layer.raw_data.as_ref().ok_or_else(|| {
                AppError::InvalidParameter(format!("Layer '{}' has no raw CAD data.", layer.name))
            })?;

            let mut changes = Vec::with_capacity(targets.len());
            for (kind, entity_id) in targets {
                let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
                else {
                    continue;
                };
                let mut meta = before.metadata().cloned().unwrap_or_default();
                apply_metadata_key_value(&mut meta, key, metadata_value);
                let after = before.clone().with_metadata(Some(meta));
                if before != after {
                    changes.push(EntityChange {
                        kind,
                        entity_id,
                        index,
                        before: Some(before),
                        after: Some(after),
                    });
                }
            }
            changes
        };

        let label = format!("Set Metadata '{key}'");
        let updated = self.commit_metadata_changeset(&layer_id, label, changes)?;
        let msg = if updated == 0 {
            format!("Metadata '{key}': selected element(s) already have that value.")
        } else {
            format!("Metadata '{key}' updated on {updated} element(s).")
        };
        self.log_feedback(FeedbackLevel::Info, msg.clone());
        self.status_message = msg;
        Ok(updated)
    }

    /// Convenience wrapper for `Add Name Value` (locked key `"Name"`).
    pub fn add_name_value_to_selected(&mut self, value: &str) -> Result<usize, AppError> {
        self.set_metadata_on_selected_elements(METADATA_KEY_NAME, value)
    }

    /// Convenience wrapper for `Add Group Value` (locked key `"Group"`).
    pub fn add_group_value_to_selected(&mut self, value: &str) -> Result<usize, AppError> {
        self.set_metadata_on_selected_elements(METADATA_KEY_GROUP, value)
    }

    /// Convenience wrapper for `Add Metadata` (creates or updates a custom/built-in tag).
    pub fn add_custom_metadata_to_selected(
        &mut self,
        key: &str,
        value: &str,
    ) -> Result<usize, AppError> {
        self.set_metadata_on_selected_elements(key, value)
    }

    /// Update metadata on a single element from `Element Details › Attributes` in 1 `EditChangeSet`.
    ///
    /// Allowed ONLY when `layer_id` is the currently active `.hvxgrp` Edit Session layer.
    pub fn set_single_element_metadata(
        &mut self,
        layer_id: &str,
        kind: InspectedElementKind,
        entity_id: u64,
        metadata: Option<EntityMetadata>,
    ) -> Result<bool, AppError> {
        let active_layer_id = self.require_active_edit_metadata_layer()?;
        if active_layer_id != layer_id {
            return Err(AppError::InvalidParameter(
                "Element metadata can only be edited on the active Edit Session layer.".to_string(),
            ));
        }
        let Some(edit_kind) = inspected_kind_to_edit_kind(kind) else {
            return Err(AppError::InvalidParameter(
                "Metadata editing is only supported for CAD Point, Line, Polygon, and Text elements."
                    .to_string(),
            ));
        };

        let change_opt = {
            let layer = self
                .boundaries
                .iter()
                .find(|b| b.id == layer_id)
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!("Layer '{layer_id}' not found."))
                })?;
            let raw = layer.raw_data.as_ref().ok_or_else(|| {
                AppError::InvalidParameter(format!("Layer '{}' has no raw CAD data.", layer.name))
            })?;
            let (index, before) = EntitySnapshot::capture_from_raw(raw, edit_kind, entity_id)
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!(
                        "Element #{entity_id} not found on layer '{}'.",
                        layer.name
                    ))
                })?;
            let after = before.clone().with_metadata(metadata);
            if before == after {
                None
            } else {
                Some(EntityChange {
                    kind: edit_kind,
                    entity_id,
                    index,
                    before: Some(before),
                    after: Some(after),
                })
            }
        };

        let Some(change) = change_opt else {
            return Ok(false);
        };
        self.commit_metadata_changeset(
            layer_id,
            format!("Edit Element #{entity_id} Metadata"),
            vec![change],
        )?;
        let msg = format!("Updated metadata on element #{entity_id}.");
        self.log_feedback(FeedbackLevel::Info, msg.clone());
        self.status_message = msg;
        Ok(true)
    }

    /// Open the layer-wide `Manage Metadata` dialog for `layer_id`.
    ///
    /// Active ONLY when `layer_id` is the currently active `.hvxgrp` Edit Session layer.
    pub fn open_manage_metadata_dialog(&mut self, layer_id: &str) -> Result<(), AppError> {
        let active_layer_id = self.require_active_edit_metadata_layer()?;
        if active_layer_id != layer_id {
            return Err(AppError::InvalidParameter(
                "Manage Metadata is only available for the active Edit Session layer.".to_string(),
            ));
        }
        self.selection.manage_metadata_dialog.open = true;
        self.selection.manage_metadata_dialog.layer_id = Some(layer_id.to_string());
        self.selection.manage_metadata_dialog.action = ManageMetadataAction::AddNew;
        self.selection.manage_metadata_dialog.metadata_name.clear();
        self.selection.manage_metadata_dialog.metadata_value.clear();
        self.selection.manage_metadata_dialog.error = None;
        Ok(())
    }

    /// Execute layer-wide `Manage Metadata` (`AddNew` / `UpdateExisting` / `RemoveSpecific`) on
    /// every editable CAD element in `layer_id` as a single atomic `EditChangeSet`.
    ///
    /// Rejects non-active layers and forbids removing built-in `Name` or `Group` metadata.
    pub fn apply_manage_metadata(
        &mut self,
        layer_id: &str,
        action: ManageMetadataAction,
        metadata_name: &str,
        metadata_value: &str,
    ) -> Result<usize, AppError> {
        let active_layer_id = self.require_active_edit_metadata_layer()?;
        if active_layer_id != layer_id {
            return Err(AppError::InvalidParameter(
                "Manage Metadata is only available for the active Edit Session layer.".to_string(),
            ));
        }
        let key = metadata_name.trim();
        if key.is_empty() {
            return Err(AppError::InvalidParameter(
                "Metadata Name cannot be empty.".to_string(),
            ));
        }
        if action == ManageMetadataAction::RemoveSpecific && is_reserved_metadata_key(key) {
            return Err(AppError::InvalidParameter(
                "Built-in metadata 'Name' and 'Group' cannot be removed.".to_string(),
            ));
        }

        let (layer_name, changes) = {
            let layer = self
                .boundaries
                .iter()
                .find(|b| b.id == layer_id)
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!("Layer '{layer_id}' not found."))
                })?;
            let raw = layer.raw_data.as_ref().ok_or_else(|| {
                AppError::InvalidParameter(format!("Layer '{}' has no raw CAD data.", layer.name))
            })?;

            if action == ManageMetadataAction::UpdateExisting && !is_reserved_metadata_key(key) {
                let exists = raw.entity_metadata.values().any(|m| {
                    m.custom
                        .keys()
                        .any(|existing| existing.eq_ignore_ascii_case(key))
                });
                if !exists {
                    return Err(AppError::InvalidParameter(format!(
                        "Metadata '{key}' does not exist on layer '{}'.",
                        layer.name
                    )));
                }
            }

            let mut all_targets: Vec<(EditEntityKind, u64)> = Vec::with_capacity(
                raw.entity_ids.point_ids.len()
                    + raw.entity_ids.polyline_ids.len()
                    + raw.entity_ids.text_ids.len(),
            );
            for &id in &raw.entity_ids.point_ids {
                if id > 0 {
                    all_targets.push((EditEntityKind::Point, id));
                }
            }
            for &id in &raw.entity_ids.polyline_ids {
                if id > 0 {
                    all_targets.push((EditEntityKind::Polyline, id));
                }
            }
            for &id in &raw.entity_ids.text_ids {
                if id > 0 {
                    all_targets.push((EditEntityKind::Text, id));
                }
            }

            let mut changes = Vec::new();
            for (kind, entity_id) in all_targets {
                let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
                else {
                    continue;
                };
                let mut meta = before.metadata().cloned().unwrap_or_default();
                match action {
                    ManageMetadataAction::AddNew | ManageMetadataAction::UpdateExisting => {
                        apply_metadata_key_value(&mut meta, key, metadata_value);
                    }
                    ManageMetadataAction::RemoveSpecific => {
                        remove_custom_metadata_key_ci(&mut meta, key);
                    }
                }
                let after = before.clone().with_metadata(Some(meta));
                if before != after {
                    changes.push(EntityChange {
                        kind,
                        entity_id,
                        index,
                        before: Some(before),
                        after: Some(after),
                    });
                }
            }
            (layer.name.clone(), changes)
        };

        let label = format!("Manage Metadata ({}): '{key}'", action.label());
        let updated = self.commit_metadata_changeset(layer_id, label, changes)?;
        let msg = format!(
            "Manage Metadata on '{}' ({}): updated {updated} element(s).",
            layer_name,
            action.label()
        );
        self.log_feedback(FeedbackLevel::Info, msg.clone());
        self.status_message = msg;
        Ok(updated)
    }
}

fn inspected_kind_to_edit_kind(kind: InspectedElementKind) -> Option<EditEntityKind> {
    match kind {
        InspectedElementKind::Point => Some(EditEntityKind::Point),
        InspectedElementKind::Line | InspectedElementKind::Polygon => {
            Some(EditEntityKind::Polyline)
        }
        InspectedElementKind::Text => Some(EditEntityKind::Text),
        InspectedElementKind::TinTriangle => None,
    }
}

fn remove_custom_metadata_key_ci(meta: &mut EntityMetadata, key: &str) {
    let matching_keys: Vec<String> = meta
        .custom
        .keys()
        .filter(|k| k.eq_ignore_ascii_case(key))
        .cloned()
        .collect();
    for k in matching_keys {
        meta.custom.remove(&k);
    }
}

fn apply_metadata_key_value(meta: &mut EntityMetadata, key: &str, value: &str) {
    let trimmed_key = key.trim();
    if trimmed_key.eq_ignore_ascii_case(METADATA_KEY_NAME) {
        meta.name = if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        };
    } else if trimmed_key.eq_ignore_ascii_case(METADATA_KEY_GROUP) {
        meta.group = if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        };
    } else {
        remove_custom_metadata_key_ci(meta, trimmed_key);
        if !value.is_empty() {
            meta.custom
                .insert(trimmed_key.to_string(), value.to_string());
        }
    }
}
