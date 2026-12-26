//! Edit session lifecycle, per-layer undo/redo persistence (`DEC-020`), Save/Discard/Conflict
//! handling, and E2 CAD element edit tools (`Edit Points`, `Delete`, `Properties`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use havex_geom::Vec3;
use havex_io::{
    compute_file_fingerprint, extract_boundary_features_with_mode, inspect_hvxgrp_file,
    read_hvxgrp_layer_by_name, upsert_layers_into_hvxgrp, BoundaryHoleMode, CadEntityStyle,
    HvxGrpLayerInput, IoError, LayerConflictPolicy, LineTypePattern, RawImportData,
};
use havex_render::{LineKind, ProjectionMode};

use super::edit::{
    verify_raw_import_invariants, EditChangeSet, EditCommandStack, EditEntityKind, EntityChange,
    EntitySnapshot,
};
use super::edit_points::{DraftingConstraintsState, PointsToolState};
use super::edit_polygons::PolygonsToolState;
use super::edit_segments::SegmentsToolState;
use super::edit_tools::{EditToolParams, EditToolWorkflowState};
use super::edit_utilities::UtilitiesToolState;
use super::element_inspect::InspectedElementKind;
use super::{
    boundary_vertex_key, build_cad_layer_lines, build_cad_layer_points, build_cad_layer_vertices,
    compute_raw_data_aabb, estimate_cad_layer_ram_bytes, find_hvxgrp_entry, AppError, AppState,
    BoundaryLayerState, FeedbackLevel, HvxGrpColdSource, InteractionMode,
};

const EDIT_VERTEX_PICK_RADIUS_PX: f64 = 12.0;
const EDIT_SEGMENT_PICK_RADIUS_PX: f64 = 12.0;

/// Active sub-tool inside an edit session (E2 + E3 + E4 + E5 scope).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditTool {
    #[default]
    None,
    EditPoints,
    Properties,
    Move,
    Copy,
    CopyDuplicate,
    CopyCircular,
    CopyParallel,
    Rotate,
    Scale,
    Continue,
    Connect,
    BreakAtPoint,
    BreakBetweenPoints,
    BreakExplodeVertexGroup,
    Subdivide,
    Extend,
    ExtendElement,
    Drape,
    ProjectToRl,
    ProjectByHeight,
    ProjectToSurface,
    Offset,
    ConvertToPolygons,
    ConvertToLines,
    ConvertToPoints,
    PointsMove,
    PointsMoveAll,
    PointsInsert,
    PointsInsertAll,
    PointsEditZ,
    PointsUpdateSelectVertices,
    PointsDelete,
    PointsDeleteRange,
    PointsDeleteByNumber,
    PointsReverse,
    PointsReorder,
    PointsFilter,
    SegmentsDelete,
    SegmentsMove,
    SegmentsMoveCentre,
    SegmentsMoveFixed,
    SegmentsIntersectTrim,
    SegmentsGrade,
    SegmentsUniformGrade,
    SegmentsRotate,
    PolygonsSplit,
    PolygonsBounding,
    PolygonsIntersect,
    PolygonsExclude,
    PolygonsMerge,
    UtilitiesRepairDuplicates,
    UtilitiesRepairSelfIntersections,
    UtilitiesRepairEmbayed,
    UtilitiesRepairSpikes,
    UtilitiesSmoothString,
    UtilitiesSmoothApproximation,
    UtilitiesSmoothBezier,
    UtilitiesClipToPolygon,
    UtilitiesClipSelectionSet,
    UtilitiesClipFenceElements,
    UtilitiesSetToBoundary,
    UtilitiesTrimToBoundary,
    UtilitiesExtendToBoundary,
}

impl EditTool {
    /// Returns `true` for interactive E3 transform & string-structure tools.
    #[inline]
    pub fn is_e3_tool(self) -> bool {
        matches!(
            self,
            Self::Move
                | Self::Copy
                | Self::CopyDuplicate
                | Self::CopyCircular
                | Self::Rotate
                | Self::Scale
                | Self::Continue
                | Self::Connect
                | Self::BreakAtPoint
                | Self::BreakBetweenPoints
                | Self::BreakExplodeVertexGroup
                | Self::Subdivide
        )
    }

    /// Returns `true` for E4 extend, drape, and project tools.
    #[inline]
    pub fn is_e4_tool(self) -> bool {
        matches!(
            self,
            Self::Extend
                | Self::ExtendElement
                | Self::Drape
                | Self::ProjectToRl
                | Self::ProjectByHeight
                | Self::ProjectToSurface
        )
    }

    /// Returns `true` for E5 offset and copy-parallel tools.
    #[inline]
    pub fn is_e5_tool(self) -> bool {
        matches!(self, Self::Offset | Self::CopyParallel)
    }

    /// Returns `true` for CAD element type conversion tools (`To Polygons`, `To Lines`, `To Points`).
    #[inline]
    pub fn is_convert_tool(self) -> bool {
        matches!(
            self,
            Self::ConvertToPolygons | Self::ConvertToLines | Self::ConvertToPoints
        )
    }

    /// Returns `true` for interactive edit tools managed by `EditToolWorkflowState`.
    #[inline]
    pub fn is_interactive_tool(self) -> bool {
        self.is_e3_tool() || self.is_e4_tool() || self.is_e5_tool() || self.is_convert_tool()
    }

    /// Returns `true` for Ribbon `Edit › Points` vertex editing tools (Slice P2+).
    #[inline]
    pub fn is_points_tool(self) -> bool {
        matches!(
            self,
            Self::PointsMove
                | Self::PointsMoveAll
                | Self::PointsInsert
                | Self::PointsInsertAll
                | Self::PointsEditZ
                | Self::PointsUpdateSelectVertices
                | Self::PointsDelete
                | Self::PointsDeleteRange
                | Self::PointsDeleteByNumber
                | Self::PointsReverse
                | Self::PointsReorder
                | Self::PointsFilter
        )
    }

    /// Returns `true` for Ribbon `Edit › Segments` segment editing tools (Slice S2+).
    #[inline]
    pub fn is_segments_tool(self) -> bool {
        matches!(
            self,
            Self::SegmentsDelete
                | Self::SegmentsMove
                | Self::SegmentsMoveCentre
                | Self::SegmentsMoveFixed
                | Self::SegmentsIntersectTrim
                | Self::SegmentsGrade
                | Self::SegmentsUniformGrade
                | Self::SegmentsRotate
        )
    }

    /// Returns `true` for Ribbon `Edit › Polygons` polygon editing tools.
    #[inline]
    pub fn is_polygons_tool(self) -> bool {
        matches!(
            self,
            Self::PolygonsSplit
                | Self::PolygonsBounding
                | Self::PolygonsIntersect
                | Self::PolygonsExclude
                | Self::PolygonsMerge
        )
    }

    /// Returns `true` for Ribbon `Edit › Utilities` tools (Slices U2–U4).
    #[inline]
    pub fn is_utilities_tool(self) -> bool {
        matches!(
            self,
            Self::UtilitiesRepairDuplicates
                | Self::UtilitiesRepairSelfIntersections
                | Self::UtilitiesRepairEmbayed
                | Self::UtilitiesRepairSpikes
                | Self::UtilitiesSmoothString
                | Self::UtilitiesSmoothApproximation
                | Self::UtilitiesSmoothBezier
                | Self::UtilitiesClipToPolygon
                | Self::UtilitiesClipSelectionSet
                | Self::UtilitiesClipFenceElements
                | Self::UtilitiesSetToBoundary
                | Self::UtilitiesTrimToBoundary
                | Self::UtilitiesExtendToBoundary
        )
    }
}

/// Active sub-mode inside `Edit › Edit Points`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditPointsSubMode {
    #[default]
    MoveVertex,
    InsertVertex,
}

/// Live vertex drag state inside `Edit › Edit Points` (committed as ONE `EditChangeSet` on release).
#[derive(Debug, Clone)]
pub struct EditPointsDragState {
    pub layer_id: String,
    pub entity_kind: EditEntityKind,
    pub entity_id: u64,
    pub vertex_index: usize,
    pub original_snapshot: EntitySnapshot,
    pub original_pos: Vec3,
    pub current_pos: Vec3,
}

/// Confirmation modal state shown when deleting a vertex would leave a polyline with `< 2` vertices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPointsDeleteEntityConfirm {
    pub layer_id: String,
    pub entity_id: u64,
    pub vertex_index: usize,
}

/// State for `Edit › Edit Points`.
#[derive(Debug, Clone, Default)]
pub struct EditPointsState {
    pub sub_mode: EditPointsSubMode,
    pub active_entity: Option<(EditEntityKind, u64)>,
    pub selected_vertex: Option<usize>,
    pub dragging: Option<EditPointsDragState>,
    pub delete_entity_confirm: Option<EditPointsDeleteEntityConfirm>,
}

/// Headless patch payload for `Edit › Properties` (every applied patch commits ONE `EditChangeSet`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditPropertiesPatch {
    pub closed: Option<bool>,
    pub string_id: Option<Option<String>>,
    pub color: Option<Option<[f32; 4]>>,
    pub linetype: Option<Option<LineTypePattern>>,
    pub text: Option<String>,
    pub text_height: Option<f64>,
    pub text_rotation_deg: Option<f64>,
}

/// UI draft buffer for the floating `Edit › Properties` window.
#[derive(Debug, Clone)]
pub struct EditPropertiesDraft {
    pub layer_id: String,
    pub entity_refs: Vec<(EditEntityKind, u64)>,
    pub has_polyline: bool,
    pub has_point: bool,
    pub has_text: bool,
    pub apply_closed: bool,
    pub closed_value: bool,
    pub apply_string_id: bool,
    pub string_id_value: String,
    pub apply_color: bool,
    pub clear_color: bool,
    pub color_rgba: [f32; 4],
    pub apply_linetype: bool,
    pub clear_linetype: bool,
    pub linetype_value: LineTypePattern,
    pub apply_text: bool,
    pub text_value: String,
    pub apply_text_height: bool,
    pub text_height_value: f64,
    pub apply_text_rotation: bool,
    pub text_rotation_deg_value: f64,
}

impl EditPropertiesDraft {
    /// Convert checked UI fields into an [`EditPropertiesPatch`].
    pub fn to_patch(&self) -> EditPropertiesPatch {
        EditPropertiesPatch {
            closed: if self.has_polyline && self.apply_closed {
                Some(self.closed_value)
            } else {
                None
            },
            string_id: if self.has_polyline && self.apply_string_id {
                let trimmed = self.string_id_value.trim();
                if trimmed.is_empty() {
                    Some(None)
                } else {
                    Some(Some(trimmed.to_string()))
                }
            } else {
                None
            },
            color: if (self.has_polyline || self.has_point) && self.apply_color {
                if self.clear_color {
                    Some(None)
                } else {
                    Some(Some(self.color_rgba))
                }
            } else {
                None
            },
            linetype: if self.has_polyline && self.apply_linetype {
                if self.clear_linetype {
                    Some(None)
                } else {
                    Some(Some(self.linetype_value.clone()))
                }
            } else {
                None
            },
            text: if self.has_text && self.apply_text {
                Some(self.text_value.clone())
            } else {
                None
            },
            text_height: if self.has_text && self.apply_text_height {
                Some(self.text_height_value)
            } else {
                None
            },
            text_rotation_deg: if self.has_text && self.apply_text_rotation {
                Some(self.text_rotation_deg_value)
            } else {
                None
            },
        }
    }
}

/// Deferred lifecycle action paused behind the dirty-edits confirmation modal (`Save` / `Discard` / `Cancel`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingDirtyAction {
    StopEdit,
    OpenProject(PathBuf),
    NewOrCloseProject,
    CloseApp,
    RemoveLayer(String),
}

/// Confirmation modal shown when dirty edit layers exist on Stop Edit, Project switch/close, or App close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditDirtyConfirmModal {
    pub action: PendingDirtyAction,
    pub dirty_layer_ids: Vec<String>,
    pub dirty_layer_names: Vec<String>,
}

/// Confirmation modal shown when `Save Edits` hits `IoError::ExternalModificationConflict`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditConflictModal {
    pub layer_id: String,
    pub layer_name: String,
    pub path: PathBuf,
    pub message: String,
}

/// Per-application CAD edit session state (`DEC-020`).
#[derive(Debug, Default)]
pub struct EditSessionState {
    /// Currently active edit session target layer ID (at most one Hot `.hvxgrp` layer).
    pub active_layer_id: Option<String>,
    /// CAD viewport tab ID that owns the active edit session (protects other CAD tabs from edits).
    pub owner_viewport_id: Option<super::CadViewportId>,
    /// Selected layer ID in the Ribbon `Edit › Session` dropdown before clicking `Start Edit`.
    pub selected_target_layer_id: Option<String>,
    /// Per-layer undo/redo stacks surviving Save Edits, Save Project, and Stop Edit (`DEC-020`).
    pub stacks: HashMap<String, EditCommandStack>,
    /// Currently active edit tool (E2, E3, E4, E5, or Convert).
    pub active_tool: EditTool,
    /// Last chosen Convert sub-tool for the `Edit › Convert` split button (defaults to `ConvertToPolygons`).
    pub last_convert_tool: EditTool,
    /// State for `Edit › Edit Points`.
    pub edit_points: EditPointsState,
    /// Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`) active during point placement/movement.
    pub drafting_constraints: DraftingConstraintsState,
    /// Transient workflow state for Ribbon `Edit › Points` Slice P2 tools.
    pub points_tool: PointsToolState,
    /// Transient workflow state for Ribbon `Edit › Segments` Slice S2+ tools.
    pub segments_tool: SegmentsToolState,
    /// Persistent preferences & transient pick state for Ribbon `Edit › Polygons` tools.
    pub polygons_tool: PolygonsToolState,
    /// Transient workflow & parameter state for Ribbon `Edit › Utilities` Slices U2–U4 tools.
    pub utilities_tool: UtilitiesToolState,
    /// Session-persistent default parameters for E3 tools.
    pub tool_params: EditToolParams,
    /// Transient workflow state for the active E3 tool.
    pub tool_workflow: EditToolWorkflowState,
    /// Whether the floating `Edit › Properties` window is open.
    pub properties_window_open: bool,
    /// Active draft buffer for `Edit › Properties`.
    pub properties_draft: Option<EditPropertiesDraft>,
    /// Dirty confirmation modal (`Save` / `Discard` / `Cancel`).
    pub dirty_confirm_modal: Option<EditDirtyConfirmModal>,
    /// External modification conflict modal (`Reload from Disk` / `Cancel`).
    pub conflict_modal: Option<EditConflictModal>,
    /// Set to `true` once the user confirms closing the application window after resolving dirty edits.
    pub allow_app_close: bool,
}

impl EditSessionState {
    pub fn clear_layer_stack(&mut self, layer_id: &str) {
        self.stacks.remove(layer_id);
        if self.active_layer_id.as_deref() == Some(layer_id) {
            self.active_layer_id = None;
            self.owner_viewport_id = None;
            self.active_tool = EditTool::None;
            self.edit_points = EditPointsState::default();
            self.drafting_constraints.reset();
            self.points_tool.reset_workflow();
            self.segments_tool.reset_workflow();
            self.polygons_tool.reset_workflow();
            self.utilities_tool.reset_workflow();
            self.tool_workflow.reset();
            self.properties_window_open = false;
            self.properties_draft = None;
        }
        if self.selected_target_layer_id.as_deref() == Some(layer_id) {
            self.selected_target_layer_id = None;
        }
        if self
            .conflict_modal
            .as_ref()
            .is_some_and(|m| m.layer_id == layer_id)
        {
            self.conflict_modal = None;
        }
    }

    pub fn clear_all(&mut self) {
        self.active_layer_id = None;
        self.owner_viewport_id = None;
        self.selected_target_layer_id = None;
        self.stacks.clear();
        self.active_tool = EditTool::None;
        self.edit_points = EditPointsState::default();
        self.drafting_constraints.reset();
        self.points_tool.reset_workflow();
        self.segments_tool.reset_workflow();
        self.polygons_tool.reset_workflow();
        self.utilities_tool.reset_workflow();
        self.tool_workflow.reset();
        self.properties_window_open = false;
        self.properties_draft = None;
        self.dirty_confirm_modal = None;
        self.conflict_modal = None;
        self.allow_app_close = false;
    }
}

fn inspected_to_edit_kind(kind: InspectedElementKind) -> Option<EditEntityKind> {
    match kind {
        InspectedElementKind::Point => Some(EditEntityKind::Point),
        InspectedElementKind::Line | InspectedElementKind::Polygon => {
            Some(EditEntityKind::Polyline)
        }
        InspectedElementKind::Text => Some(EditEntityKind::Text),
        InspectedElementKind::TinTriangle => None,
    }
}

fn is_layer_eligible_for_edit(bnd: &BoundaryLayerState) -> Result<(), String> {
    if bnd.hvxgrp_cold_source.is_none() {
        return Err(format!(
            "Layer '{}' is not a .hvxgrp CAD layer. Convert it to .hvxgrp before editing.",
            bnd.name
        ));
    }
    if bnd.is_missing() {
        return Err(format!(
            "Layer '{}' source .hvxgrp file is missing on disk.",
            bnd.name
        ));
    }
    if !bnd.is_writable() {
        return Err(format!(
            "Layer '{}' is Read-Only External and cannot be edited in place.",
            bnd.name
        ));
    }
    if !bnd.visible || bnd.raw_data.is_none() {
        return Err(format!(
            "Layer '{}' is not Hot (must be visible and loaded in memory) before starting edit.",
            bnd.name
        ));
    }
    Ok(())
}

fn sync_boundary_derived_from_raw(bnd: &mut BoundaryLayerState) {
    if let Some(ref raw) = bnd.raw_data {
        bnd.texts = raw.texts.clone();
        if !raw.strings.polylines.is_empty() {
            bnd.features =
                extract_boundary_features_with_mode(raw, None, 0.01, BoundaryHoleMode::Independent)
                    .unwrap_or_default();
        } else {
            bnd.features.clear();
        }
        bnd.bounds_aabb = compute_raw_data_aabb(raw);
        bnd.estimated_ram_bytes =
            estimate_cad_layer_ram_bytes(Some(raw), &bnd.features, &bnd.texts);
    }
}

impl AppState {
    // -------------------------------------------------------------------------
    // Query helpers
    // -------------------------------------------------------------------------

    /// Returns `true` when an edit session is currently active.
    #[inline]
    pub fn is_edit_session_active(&self) -> bool {
        self.edit.active_layer_id.is_some()
    }

    /// Returns the active edit session layer ID, if any.
    #[inline]
    pub fn active_edit_layer_id(&self) -> Option<&str> {
        self.edit.active_layer_id.as_deref()
    }

    /// Returns the display name of the currently active edit layer, if any.
    pub fn active_edit_layer_name(&self) -> Option<&str> {
        let id = self.edit.active_layer_id.as_deref()?;
        self.boundaries
            .iter()
            .find(|b| b.id == id)
            .map(|b| b.name.as_str())
    }

    /// Returns the CAD group name containing the currently active edit layer, if any.
    pub fn active_edit_group_name(&self) -> Option<String> {
        let id = self.edit.active_layer_id.as_deref()?;
        self.boundaries
            .iter()
            .find(|b| b.id == id)
            .map(|b| b.resolved_file_group())
    }

    /// Returns `true` if `layer_id` has unsaved edits in its command stack (`cursor != saved_index`).
    #[inline]
    pub fn is_layer_edit_dirty(&self, layer_id: &str) -> bool {
        self.edit
            .stacks
            .get(layer_id)
            .is_some_and(EditCommandStack::is_dirty)
    }

    /// Returns `true` if `layer_id` is locked against structural mutations (delete/rename/move/transfer).
    #[inline]
    pub fn is_layer_edit_locked(&self, layer_id: &str) -> bool {
        self.is_layer_edit_dirty(layer_id)
    }

    /// Returns the first dirty member layer name if `group_name` contains any edit-locked layer.
    pub fn is_cad_group_edit_locked(&self, group_name: &str) -> Option<String> {
        self.boundaries
            .iter()
            .find(|b| b.resolved_file_group() == group_name && self.is_layer_edit_locked(&b.id))
            .map(|b| b.name.clone())
    }

    /// Returns `true` if any loaded layer has unsaved in-memory edits.
    pub fn has_any_dirty_edit_layers(&self) -> bool {
        self.edit
            .stacks
            .iter()
            .any(|(id, stack)| stack.is_dirty() && self.boundaries.iter().any(|b| b.id == *id))
    }

    /// Returns all layer IDs currently carrying unsaved edits (deterministic Layer Tree order).
    pub fn dirty_edit_layer_ids(&self) -> Vec<String> {
        self.boundaries
            .iter()
            .filter(|b| self.is_layer_edit_dirty(&b.id))
            .map(|b| b.id.clone())
            .collect()
    }

    /// Returns all Hot `.hvxgrp` layers eligible to enter an edit session as `(layer_id, display_label)`.
    pub fn eligible_edit_layers(&self) -> Vec<(String, String)> {
        self.boundaries
            .iter()
            .filter(|b| is_layer_eligible_for_edit(b).is_ok())
            .map(|b| {
                let grp = b.resolved_file_group();
                (b.id.clone(), format!("{grp} / {}", b.name))
            })
            .collect()
    }

    /// Returns `true` if `Undo` is currently available in the active edit session.
    pub fn edit_can_undo(&self) -> bool {
        let Some(id) = self.edit.active_layer_id.as_deref() else {
            return false;
        };
        self.edit
            .stacks
            .get(id)
            .is_some_and(EditCommandStack::can_undo)
    }

    /// Returns `true` if `Redo` is currently available in the active edit session.
    pub fn edit_can_redo(&self) -> bool {
        let Some(id) = self.edit.active_layer_id.as_deref() else {
            return false;
        };
        self.edit
            .stacks
            .get(id)
            .is_some_and(EditCommandStack::can_redo)
    }

    /// Inspect a layer's command stack (read-only).
    pub fn edit_stack_for_layer(&self, layer_id: &str) -> Option<&EditCommandStack> {
        self.edit.stacks.get(layer_id)
    }

    /// Guard helper for structural mutations (delete / rename / move / transfer).
    pub(crate) fn ensure_cad_layer_not_edit_locked(
        &mut self,
        boundary_id: &str,
        operation: &str,
    ) -> Result<(), AppError> {
        if self.is_layer_edit_locked(boundary_id) {
            let name = self
                .boundaries
                .iter()
                .find(|b| b.id == boundary_id)
                .map(|b| b.name.as_str())
                .unwrap_or(boundary_id);
            let msg = format!(
                "Cannot {operation} layer '{name}' while it has unsaved edits. Save or Discard edits first."
            );
            self.status_message = msg.clone();
            self.last_error = Some(msg.clone());
            return Err(AppError::InvalidParameter(msg));
        }
        Ok(())
    }

    /// Guard helper for CAD group structural mutations (delete / rename / move / transfer).
    pub(crate) fn ensure_cad_group_not_edit_locked(
        &mut self,
        group_name: &str,
        operation: &str,
    ) -> Result<(), AppError> {
        if let Some(layer_name) = self.is_cad_group_edit_locked(group_name) {
            let msg = format!(
                "Cannot {operation} CAD group '{group_name}' because layer '{layer_name}' has unsaved edits. Save or Discard edits first."
            );
            self.status_message = msg.clone();
            self.last_error = Some(msg.clone());
            return Err(AppError::InvalidParameter(msg));
        }
        Ok(())
    }

    /// Clear a single layer's command stack (called on reload, delete, rename, move, transfer).
    pub fn clear_edit_stack_for_layer(&mut self, layer_id: &str) {
        self.edit.clear_layer_stack(layer_id);
    }

    /// Clear all per-layer edit stacks (called on project switch/close/reset).
    pub fn clear_all_edit_stacks(&mut self) {
        self.edit.clear_all();
    }

    // -------------------------------------------------------------------------
    // Edit Session Lifecycle
    // -------------------------------------------------------------------------

    /// Start an edit session on a Hot `.hvxgrp` layer. Restores any existing per-layer undo stack (`DEC-020`).
    pub fn start_edit_session(&mut self, layer_id: &str) -> Result<(), AppError> {
        if self.edit.active_layer_id.as_deref() == Some(layer_id) {
            return Ok(());
        }
        if let Some(prev_id) = self.edit.active_layer_id.clone() {
            if self.is_layer_edit_dirty(&prev_id) {
                let prev_name = self
                    .boundaries
                    .iter()
                    .find(|b| b.id == prev_id)
                    .map(|b| b.name.as_str())
                    .unwrap_or(&prev_id);
                let msg = format!(
                    "Active edit layer '{prev_name}' has unsaved edits. Save, Discard, or Stop Edit first."
                );
                self.status_message = msg.clone();
                self.last_error = Some(msg.clone());
                return Err(AppError::InvalidParameter(msg));
            }
            self.stop_edit_session_internal();
        }

        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;

        if let Err(reason) = is_layer_eligible_for_edit(&self.boundaries[bnd_idx]) {
            self.status_message = reason.clone();
            self.last_error = Some(reason.clone());
            return Err(AppError::InvalidParameter(reason));
        }

        // Ensure entity_ids and parallel arrays satisfy invariants before editing.
        let existing_texts = self.boundaries[bnd_idx].texts.clone();
        if let Some(ref mut raw) = self.boundaries[bnd_idx].raw_data {
            if raw.texts.is_empty() && !existing_texts.is_empty() {
                raw.texts = existing_texts;
            }
            raw.ensure_entity_ids();
            if raw.point_colors.len() < raw.points.points.len() {
                raw.point_colors.resize(raw.points.points.len(), None);
            }
            if raw.point_markers.len() < raw.points.points.len() {
                raw.point_markers.resize(raw.points.points.len(), None);
            }
            if raw.polyline_styles.len() < raw.strings.polylines.len() {
                raw.polyline_styles
                    .resize(raw.strings.polylines.len(), None);
            }
            if raw.mesh_triangle_colors.len() < raw.mesh.triangles.len() {
                raw.mesh_triangle_colors
                    .resize(raw.mesh.triangles.len(), None);
            }
            verify_raw_import_invariants(raw)
                .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        }

        let layer_name = self.boundaries[bnd_idx].name.clone();
        self.edit.active_layer_id = Some(layer_id.to_string());
        self.edit.owner_viewport_id = self.active_viewport_id;
        self.edit.selected_target_layer_id = Some(layer_id.to_string());
        self.edit.stacks.entry(layer_id.to_string()).or_default();
        self.edit.active_tool = EditTool::None;
        self.edit.edit_points = EditPointsState::default();
        self.edit.drafting_constraints.reset();
        self.edit.points_tool.reset_workflow();
        self.edit.segments_tool.reset_workflow();
        self.edit.polygons_tool.reset_workflow();
        self.edit.utilities_tool.reset_workflow();
        self.edit.tool_workflow.reset();
        self.edit.properties_window_open = false;
        self.edit.properties_draft = None;

        self.status_message = format!("Edit session started on '{layer_name}'.");
        self.last_error = None;
        Ok(())
    }

    fn stop_edit_session_internal(&mut self) {
        self.edit_points_cancel_drag();
        self.edit.active_layer_id = None;
        self.edit.owner_viewport_id = None;
        self.edit.active_tool = EditTool::None;
        self.edit.edit_points = EditPointsState::default();
        self.edit.drafting_constraints.reset();
        self.edit.points_tool.reset_workflow();
        self.edit.segments_tool.reset_workflow();
        self.edit.polygons_tool.reset_workflow();
        self.edit.utilities_tool.reset_workflow();
        self.edit.tool_workflow.reset();
        self.edit.properties_window_open = false;
        self.edit.properties_draft = None;
        if matches!(
            self.interaction_mode,
            InteractionMode::EditPoints | InteractionMode::EditTool
        ) {
            self.interaction_mode = InteractionMode::Navigate;
        }
    }

    /// Stop the active edit session immediately (only allowed when clean; preserves per-layer stack per `DEC-020`).
    pub fn stop_edit_session(&mut self) -> Result<(), AppError> {
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return Ok(());
        };
        if self.is_layer_edit_dirty(&layer_id) {
            let name = self
                .boundaries
                .iter()
                .find(|b| b.id == layer_id)
                .map(|b| b.name.as_str())
                .unwrap_or(&layer_id);
            return Err(AppError::InvalidParameter(format!(
                "Layer '{name}' has unsaved edits. Save or Discard before stopping edit."
            )));
        }
        let name = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .map(|b| b.name.clone())
            .unwrap_or(layer_id);
        self.stop_edit_session_internal();
        self.status_message = format!("Edit session stopped for '{name}'.");
        self.last_error = None;
        Ok(())
    }

    /// Start an edit session from the Layer Tree context menu.
    /// Automatically hydrates and makes a writable `.hvxgrp` layer visible before starting.
    pub fn start_edit_session_from_tree(&mut self, layer_id: &str) -> Result<(), AppError> {
        if self.edit.active_layer_id.as_deref() == Some(layer_id) {
            return Ok(());
        }
        if let Some(prev_id) = self.edit.active_layer_id.as_deref() {
            if self.is_layer_edit_dirty(prev_id) {
                return self.start_edit_session(layer_id);
            }
        }
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        let bnd = &self.boundaries[bnd_idx];
        if bnd.hvxgrp_cold_source.is_none() || bnd.is_missing() || !bnd.is_writable() {
            return self.start_edit_session(layer_id);
        }
        let needs_sync = !bnd.visible || bnd.raw_data.is_none();
        if needs_sync {
            self.boundaries[bnd_idx].visible = true;
            self.sync_boundary_layer(layer_id)?;
        }
        self.start_edit_session(layer_id)
    }

    /// Save any dirty edits on the active edit layer, then close the edit session.
    /// If saving fails (e.g. external modification conflict), the session remains open so no edits are lost.
    pub fn save_and_close_edit_session(&mut self) -> Result<(), AppError> {
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return Ok(());
        };
        if self.is_layer_edit_dirty(&layer_id) {
            self.save_edit_layer(&layer_id)?;
        }
        self.stop_edit_session()
    }

    /// Request stopping the active edit session: opens the `Save / Discard / Cancel` modal if dirty,
    /// or stops immediately if clean.
    pub fn request_stop_edit_session(&mut self) {
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return;
        };
        if self.is_layer_edit_dirty(&layer_id) {
            let name = self
                .boundaries
                .iter()
                .find(|b| b.id == layer_id)
                .map(|b| b.name.clone())
                .unwrap_or_else(|| layer_id.clone());
            self.edit.dirty_confirm_modal = Some(EditDirtyConfirmModal {
                action: PendingDirtyAction::StopEdit,
                dirty_layer_ids: vec![layer_id],
                dirty_layer_names: vec![name],
            });
        } else {
            let _ = self.stop_edit_session();
        }
    }

    /// Request opening another project folder; opens dirty confirmation modal if any edit layer is dirty.
    /// Returns `true` if opened immediately, `false` if paused behind the dirty confirmation modal.
    pub fn request_open_project_folder_with_dirty_check(&mut self, dir: PathBuf) -> bool {
        let dirty_ids = self.dirty_edit_layer_ids();
        if dirty_ids.is_empty() {
            self.open_project_folder(dir);
            true
        } else {
            let dirty_names = self.resolve_layer_names(&dirty_ids);
            self.edit.dirty_confirm_modal = Some(EditDirtyConfirmModal {
                action: PendingDirtyAction::OpenProject(dir),
                dirty_layer_ids: dirty_ids,
                dirty_layer_names: dirty_names,
            });
            false
        }
    }

    /// Request closing the application window; returns `true` if safe to close immediately,
    /// or `false` after opening the dirty confirmation modal.
    pub fn request_close_app_with_dirty_check(&mut self) -> bool {
        if self.edit.allow_app_close {
            return true;
        }
        let dirty_ids = self.dirty_edit_layer_ids();
        if dirty_ids.is_empty() {
            true
        } else {
            let dirty_names = self.resolve_layer_names(&dirty_ids);
            self.edit.dirty_confirm_modal = Some(EditDirtyConfirmModal {
                action: PendingDirtyAction::CloseApp,
                dirty_layer_ids: dirty_ids,
                dirty_layer_names: dirty_names,
            });
            false
        }
    }

    fn resolve_layer_names(&self, ids: &[String]) -> Vec<String> {
        ids.iter()
            .map(|id| {
                self.boundaries
                    .iter()
                    .find(|b| b.id == *id)
                    .map(|b| b.name.clone())
                    .unwrap_or_else(|| id.clone())
            })
            .collect()
    }

    /// Resolve the dirty confirmation modal by saving all dirty edit layers, then executing the pending action.
    pub fn resolve_dirty_confirm_save(&mut self) -> Result<bool, AppError> {
        let Some(modal) = self.edit.dirty_confirm_modal.take() else {
            return Ok(false);
        };
        for id in &modal.dirty_layer_ids {
            if self.is_layer_edit_dirty(id) {
                self.save_edit_layer(id)?;
            }
        }
        self.execute_pending_dirty_action(modal.action);
        Ok(true)
    }

    /// Resolve the dirty confirmation modal by discarding all dirty edit layers, then executing the pending action.
    pub fn resolve_dirty_confirm_discard(&mut self) -> Result<bool, AppError> {
        let Some(modal) = self.edit.dirty_confirm_modal.take() else {
            return Ok(false);
        };
        for id in &modal.dirty_layer_ids {
            if self.is_layer_edit_dirty(id) {
                self.discard_edit_layer(id)?;
            }
        }
        self.execute_pending_dirty_action(modal.action);
        Ok(true)
    }

    /// Cancel the dirty confirmation modal without modifying edits or executing the pending action.
    pub fn cancel_dirty_confirm_modal(&mut self) {
        self.edit.dirty_confirm_modal = None;
    }

    pub(super) fn stop_edit_session_clean_for_remove(&mut self) {
        self.stop_edit_session_internal();
    }

    fn execute_pending_dirty_action(&mut self, action: PendingDirtyAction) {
        match action {
            PendingDirtyAction::StopEdit => {
                self.stop_edit_session_internal();
                self.status_message = "Edit session stopped.".to_string();
            }
            PendingDirtyAction::OpenProject(dir) => {
                self.open_project_folder(dir);
            }
            PendingDirtyAction::NewOrCloseProject => {
                self.unload_all();
            }
            PendingDirtyAction::CloseApp => {
                self.edit.allow_app_close = true;
            }
            PendingDirtyAction::RemoveLayer(layer_id) => {
                if self.edit.active_layer_id.as_deref() == Some(layer_id.as_str()) {
                    self.stop_edit_session_internal();
                }
                if let Err(err) = self.unload_boundary(&layer_id) {
                    self.last_error = Some(err.to_string());
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Undo / Redo & Keyboard Shortcuts
    // -------------------------------------------------------------------------

    /// Undo the latest changeset on the active edit layer.
    pub fn edit_undo(&mut self) -> Result<String, AppError> {
        if let Some(owner) = self.active_edit_foreign_viewport_title() {
            return Err(AppError::InvalidParameter(format!(
                "Edit session is active in '{owner}'. Switch to '{owner}' to undo."
            )));
        }
        self.edit_points_cancel_drag();
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.clone()))?;
        let raw = self.boundaries[bnd_idx].raw_data.as_mut().ok_or_else(|| {
            AppError::InvalidParameter("Active edit layer has no loaded geometry.".to_string())
        })?;
        let stack = self
            .edit
            .stacks
            .get_mut(&layer_id)
            .ok_or_else(|| AppError::InvalidParameter("Edit stack missing.".to_string()))?;

        let label = stack
            .undo(raw)
            .map(|cs| cs.label.clone())
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;

        self.refresh_edited_layer(&layer_id);
        self.status_message = format!("Undo: {label}");
        self.last_error = None;
        Ok(label)
    }

    /// Redo the next changeset on the active edit layer.
    pub fn edit_redo(&mut self) -> Result<String, AppError> {
        if let Some(owner) = self.active_edit_foreign_viewport_title() {
            return Err(AppError::InvalidParameter(format!(
                "Edit session is active in '{owner}'. Switch to '{owner}' to redo."
            )));
        }
        self.edit_points_cancel_drag();
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.clone()))?;
        let raw = self.boundaries[bnd_idx].raw_data.as_mut().ok_or_else(|| {
            AppError::InvalidParameter("Active edit layer has no loaded geometry.".to_string())
        })?;
        let stack = self
            .edit
            .stacks
            .get_mut(&layer_id)
            .ok_or_else(|| AppError::InvalidParameter("Edit stack missing.".to_string()))?;

        let label = stack
            .redo(raw)
            .map(|cs| cs.label.clone())
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;

        self.refresh_edited_layer(&layer_id);
        self.status_message = format!("Redo: {label}");
        self.last_error = None;
        Ok(label)
    }

    /// Dispatch `Ctrl+Z`: active ONLY inside an edit session (`DEC-018`). Returns `false` outside edit mode.
    /// During `Continue` or `ExtendElement` (extend polygon) with drafted points, removes only the last
    /// drafted vertex without undoing the previous committed `EditChangeSet`.
    pub fn handle_edit_undo_shortcut(&mut self) -> bool {
        if !self.is_edit_session_active() {
            return false;
        }
        if self.interaction_mode == InteractionMode::EditTool
            && matches!(
                self.edit.active_tool,
                EditTool::Continue | EditTool::ExtendElement
            )
            && !self.edit.tool_workflow.picked_points.is_empty()
        {
            self.edit_tool_pop_draft_point();
            return true;
        }
        if !self.edit_can_undo() {
            return true;
        }
        if let Err(err) = self.edit_undo() {
            self.last_error = Some(err.to_string());
        }
        true
    }

    /// Dispatch `Ctrl+Y` / `Ctrl+Shift+Z`: active ONLY inside an edit session (`DEC-018`).
    pub fn handle_edit_redo_shortcut(&mut self) -> bool {
        if !self.is_edit_session_active() {
            return false;
        }
        if !self.edit_can_redo() {
            return true;
        }
        if let Err(err) = self.edit_redo() {
            self.last_error = Some(err.to_string());
        }
        true
    }

    /// Dispatch `Delete` key inside an edit session: deletes selected vertex in Edit Points mode,
    /// or deletes selected active-layer entities otherwise. Returns `false` outside edit session.
    pub fn handle_edit_delete_shortcut(&mut self) -> bool {
        if !self.is_edit_session_active() {
            return false;
        }
        if self.edit.active_tool == EditTool::EditPoints
            && self.edit.edit_points.selected_vertex.is_some()
        {
            if let Err(err) = self.edit_points_delete_selected_vertex() {
                self.last_error = Some(err.to_string());
            }
            return true;
        }
        if let Err(err) = self.edit_delete_selected() {
            self.last_error = Some(err.to_string());
        }
        true
    }

    /// Dispatch `Esc` inside an edit session: cancels active edit tool without reverting committed changesets.
    pub fn handle_edit_escape_shortcut(&mut self) -> bool {
        if !self.is_edit_session_active() {
            return false;
        }
        if self.edit.drafting_constraints.cancel_input() {
            self.status_message = "Drafting constraint input cancelled.".to_string();
            return true;
        }
        if self.edit.edit_points.dragging.is_some() {
            self.edit_points_cancel_drag();
            self.status_message = "Vertex drag cancelled.".to_string();
            return true;
        }
        if self.edit.edit_points.delete_entity_confirm.is_some() {
            self.edit_points_cancel_delete_entity();
            return true;
        }
        if self.edit.active_tool.is_points_tool() {
            self.cancel_points_tool();
            return true;
        }
        if self.edit.active_tool.is_segments_tool() {
            self.cancel_segments_tool();
            return true;
        }
        if self.edit.active_tool.is_polygons_tool() {
            self.cancel_polygons_tool();
            return true;
        }
        if self.edit.active_tool.is_utilities_tool() {
            self.cancel_utilities_tool();
            return true;
        }
        if self.edit.active_tool.is_interactive_tool() {
            self.cancel_active_edit_tool();
            return true;
        }
        if self.edit.active_tool != EditTool::None || self.edit.properties_window_open {
            self.edit.active_tool = EditTool::None;
            self.edit.edit_points = EditPointsState::default();
            self.edit.tool_workflow.reset();
            self.edit.properties_window_open = false;
            self.edit.properties_draft = None;
            if matches!(
                self.interaction_mode,
                InteractionMode::EditPoints | InteractionMode::EditTool
            ) {
                self.interaction_mode = InteractionMode::Navigate;
            }
            self.status_message = "Cancelled active edit tool.".to_string();
            return true;
        }
        false
    }

    // -------------------------------------------------------------------------
    // Save Edits, Discard Edits, Conflict Handling & Reload
    // -------------------------------------------------------------------------

    /// Save `layer_id` edits to its `.hvxgrp` v2 container using `safe_write_opts_for` without ending
    /// the edit session or clearing the undo stack (`DEC-020`).
    pub fn save_edit_layer(&mut self, layer_id: &str) -> Result<(), AppError> {
        self.edit_points_cancel_drag();
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;

        let cold = self.boundaries[bnd_idx]
            .hvxgrp_cold_source
            .clone()
            .ok_or_else(|| {
                AppError::InvalidParameter(format!(
                    "Layer '{}' is not backed by a .hvxgrp container.",
                    self.boundaries[bnd_idx].name
                ))
            })?;
        let layer_name = self.boundaries[bnd_idx].name.clone();
        let mut raw_clone = self.boundaries[bnd_idx].raw_data.clone().ok_or_else(|| {
            AppError::InvalidParameter(format!(
                "Layer '{layer_name}' has no loaded geometry in memory."
            ))
        })?;
        raw_clone.ensure_entity_ids();
        verify_raw_import_invariants(&raw_clone)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;

        let source_file = self.boundaries[bnd_idx]
            .source_path
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .map(ToOwned::to_owned);
        let source_sha256 = self.boundaries[bnd_idx]
            .audit_recipe
            .as_ref()
            .and_then(|r| r.source_sha256.clone());

        let safe_opts = self.safe_write_opts_for(&cold.path);
        let input = HvxGrpLayerInput {
            name: cold.entry.name.clone(),
            data: raw_clone,
            source_file,
            source_sha256,
        };

        match upsert_layers_into_hvxgrp(
            &cold.path,
            &[input],
            LayerConflictPolicy::Overwrite,
            &safe_opts,
        ) {
            Ok((new_index, _, fp)) => {
                self.refresh_hvxgrp_cold_indices(&cold.path, &new_index);
                self.loaded_file_fingerprints.insert(cold.path.clone(), fp);
                if let Some(stack) = self.edit.stacks.get_mut(layer_id) {
                    stack.mark_saved();
                }
                self.status_message = format!("Saved edits for '{layer_name}'.");
                self.last_error = None;
                Ok(())
            }
            Err(IoError::ExternalModificationConflict { path }) => {
                // Memory (`RawImportData`) and undo stack remain completely untouched and dirty.
                let display_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| path.display().to_string());
                let msg = format!(
                    "File '{display_name}' was modified outside Havex. Reload from disk (discards unsaved edits) or Cancel to keep in-memory edits."
                );
                self.edit.conflict_modal = Some(EditConflictModal {
                    layer_id: layer_id.to_string(),
                    layer_name,
                    path: path.clone(),
                    message: msg.clone(),
                });
                self.status_message = msg.clone();
                self.last_error = Some(msg);
                Err(AppError::Io(IoError::ExternalModificationConflict { path }))
            }
            Err(err) => {
                let app_err = self.handle_mutation_io_error(err);
                Err(app_err)
            }
        }
    }

    /// Save the currently active edit layer to its `.hvxgrp` container.
    pub fn save_active_edit_layer(&mut self) -> Result<(), AppError> {
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        self.save_edit_layer(&layer_id)
    }

    /// Save all dirty `.hvxgrp` edit layers (called by `Save Project` before writing `project.json`).
    pub fn save_dirty_edit_layers(&mut self) -> Result<usize, AppError> {
        let dirty_ids = self.dirty_edit_layer_ids();
        let mut saved = 0usize;
        for id in dirty_ids {
            self.save_edit_layer(&id)?;
            saved += 1;
        }
        Ok(saved)
    }

    /// Discard unsaved edits for `layer_id` back to `saved_index` in memory (NO disk read),
    /// preserving redo steps above `saved_index` (`DEC-020`).
    pub fn discard_edit_layer(&mut self, layer_id: &str) -> Result<usize, AppError> {
        self.edit_points_cancel_drag();
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        let raw = self.boundaries[bnd_idx].raw_data.as_mut().ok_or_else(|| {
            AppError::InvalidParameter("Layer has no loaded geometry in memory.".to_string())
        })?;
        let stack = self
            .edit
            .stacks
            .get_mut(layer_id)
            .ok_or_else(|| AppError::InvalidParameter("Edit stack missing.".to_string()))?;
        let steps = stack
            .discard_to_saved(raw)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.refresh_edited_layer(layer_id);
        let name = self.boundaries[bnd_idx].name.clone();
        self.status_message = format!("Discarded {steps} edit step(s) on '{name}'.");
        self.last_error = None;
        Ok(steps)
    }

    /// Discard unsaved edits on the currently active edit layer.
    pub fn discard_active_edit_layer(&mut self) -> Result<usize, AppError> {
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        self.discard_edit_layer(&layer_id)
    }

    /// Reload `layer_id` fresh from its `.hvxgrp` file on disk, clearing its undo stack (`DEC-020`)
    /// and refreshing GPU/snap/selection overlays.
    pub fn reload_edit_layer_from_disk(&mut self, layer_id: &str) -> Result<(), AppError> {
        self.edit_points_cancel_drag();
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        let cold = self.boundaries[bnd_idx]
            .hvxgrp_cold_source
            .clone()
            .ok_or_else(|| {
                AppError::InvalidParameter(format!(
                    "Layer '{}' is not backed by a .hvxgrp container.",
                    self.boundaries[bnd_idx].name
                ))
            })?;

        let new_index = inspect_hvxgrp_file(&cold.path)?;
        let fp = compute_file_fingerprint(&cold.path)?;
        let mut raw = read_hvxgrp_layer_by_name(&cold.path, &new_index, &cold.entry.name)?;
        raw.ensure_entity_ids();
        let updated_entry = find_hvxgrp_entry(&new_index, &cold.entry.name)
            .cloned()
            .unwrap_or(cold.entry);

        self.boundaries[bnd_idx].raw_data = Some(raw);
        self.boundaries[bnd_idx].hvxgrp_cold_source = Some(HvxGrpColdSource {
            path: cold.path.clone(),
            index: new_index.clone(),
            entry: updated_entry,
        });
        self.refresh_hvxgrp_cold_indices(&cold.path, &new_index);
        self.loaded_file_fingerprints.insert(cold.path, fp);

        // Clear per-layer undo stack on reload from disk (`DEC-020`), keeping session active if open.
        if let Some(stack) = self.edit.stacks.get_mut(layer_id) {
            stack.clear();
        } else {
            self.edit.stacks.remove(layer_id);
        }
        if self
            .edit
            .conflict_modal
            .as_ref()
            .is_some_and(|m| m.layer_id == layer_id)
        {
            self.edit.conflict_modal = None;
        }

        self.refresh_edited_layer(layer_id);
        let name = self.boundaries[bnd_idx].name.clone();
        self.status_message = format!("Reloaded '{name}' from disk and cleared undo stack.");
        self.last_error = None;
        Ok(())
    }

    /// Dismiss the external modification conflict modal without touching in-memory edits.
    pub fn cancel_edit_conflict_modal(&mut self) {
        self.edit.conflict_modal = None;
    }

    // -------------------------------------------------------------------------
    // Targeted Refresh (ONLY the modified layer)
    // -------------------------------------------------------------------------

    /// Rebuild GPU overlays, invalidate `SnapIndex`, and sync selection overlay ONLY for `layer_id`.
    pub fn refresh_edited_layer(&mut self, layer_id: &str) {
        let Some(bnd_idx) = self.boundaries.iter().position(|b| b.id == layer_id) else {
            return;
        };
        sync_boundary_derived_from_raw(&mut self.boundaries[bnd_idx]);

        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let bnd = &self.boundaries[bnd_idx];
        if bnd.visible {
            let line_geom = build_cad_layer_lines(
                bnd,
                origin,
                &self.selection.hidden_elements,
                &self.selection.visual_overrides,
            );
            if line_geom.is_empty() {
                self.line_manager
                    .remove_overlay(layer_id, LineKind::Boundary);
            } else {
                self.line_manager.upsert_overlay(
                    layer_id.to_string(),
                    LineKind::Boundary,
                    line_geom,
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
                self.point_manager.remove_layer(layer_id);
            } else {
                self.point_manager
                    .upsert_layer(layer_id.to_string(), pt_geom, bnd.display_visible);
            }

            let vkey = boundary_vertex_key(layer_id);
            if self.show_vertices && bnd.display_visible {
                let vtx_geom =
                    build_cad_layer_vertices(bnd, origin, &self.selection.hidden_elements);
                if vtx_geom.is_empty() {
                    self.vertex_manager.remove_layer(&vkey);
                } else {
                    self.vertex_manager.upsert_layer(vkey, vtx_geom, true);
                }
            }
        }

        // Invalidate ONLY the modified layer's SnapIndex cache.
        self.invalidate_snap_index_for_layer(layer_id);

        // Prune selection references that no longer exist in `layer_id` and resync selection overlay.
        self.prune_selection_for_layer(layer_id);
        self.sync_viewport_selection_overlay();

        // Keep Edit Points active entity valid.
        if let Some((kind, eid)) = self.edit.edit_points.active_entity {
            let still_exists = self
                .boundaries
                .get(bnd_idx)
                .and_then(|b| b.raw_data.as_ref())
                .is_some_and(|raw| EntitySnapshot::capture_from_raw(raw, kind, eid).is_some());
            if !still_exists {
                self.edit.edit_points.active_entity = None;
                self.edit.edit_points.selected_vertex = None;
            }
        }
    }

    fn prune_selection_for_layer(&mut self, layer_id: &str) {
        let Some(raw) = self
            .boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .and_then(|b| b.raw_data.as_ref())
        else {
            return;
        };
        let pt_ids: HashSet<u64> = raw.entity_ids.point_ids.iter().copied().collect();
        let pl_ids: HashSet<u64> = raw.entity_ids.polyline_ids.iter().copied().collect();
        let tx_ids: HashSet<u64> = raw.entity_ids.text_ids.iter().copied().collect();

        self.element_inspect.selected_elements.retain(|el| {
            if el.layer_id != layer_id {
                return true;
            }
            match el.kind {
                InspectedElementKind::Point => pt_ids.contains(&el.element_id),
                InspectedElementKind::Line | InspectedElementKind::Polygon => {
                    pl_ids.contains(&el.element_id)
                }
                InspectedElementKind::Text => tx_ids.contains(&el.element_id),
                InspectedElementKind::TinTriangle => false,
            }
        });
    }

    // -------------------------------------------------------------------------
    // Shared Selection Filtering & Commit Helper
    // -------------------------------------------------------------------------

    pub(super) fn collect_active_layer_selected_entities(
        &mut self,
    ) -> Result<Vec<(EditEntityKind, u64)>, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let active_name = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| active_id.clone());

        let mut seen = HashSet::new();
        let mut eligible = Vec::new();
        let mut ignored_other_layers = 0usize;

        for sel in &self.element_inspect.selected_elements {
            if sel.layer_id != active_id {
                ignored_other_layers += 1;
                continue;
            }
            if let Some(kind) = inspected_to_edit_kind(sel.kind) {
                if seen.insert((kind, sel.element_id)) {
                    eligible.push((kind, sel.element_id));
                }
            }
        }

        if ignored_other_layers > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "Ignored {ignored_other_layers} selected element(s) outside active edit layer '{active_name}'."
                ),
            );
        }

        Ok(eligible)
    }

    /// Collects selected CAD entities from any currently visible, loaded CAD layer
    /// (including non-edit read-only source layers). Requires an active edit session.
    pub(super) fn collect_visible_layer_selected_entities(
        &mut self,
    ) -> Result<Vec<super::SourceEntityRef>, AppError> {
        if self.edit.active_layer_id.is_none() {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        }

        let mut seen = HashSet::new();
        let mut eligible = Vec::new();
        let mut ignored_unavailable = 0usize;

        for sel in &self.element_inspect.selected_elements {
            let is_visible_loaded = self
                .boundaries
                .iter()
                .find(|b| b.id == sel.layer_id)
                .is_some_and(|b| b.is_displayed() && b.raw_data.is_some());
            if !is_visible_loaded {
                ignored_unavailable += 1;
                continue;
            }
            if let Some(kind) = inspected_to_edit_kind(sel.kind) {
                if seen.insert((sel.layer_id.clone(), kind, sel.element_id)) {
                    eligible.push(super::SourceEntityRef {
                        layer_id: sel.layer_id.clone(),
                        kind,
                        entity_id: sel.element_id,
                    });
                }
            }
        }

        if ignored_unavailable > 0 {
            self.feedback.push(
                FeedbackLevel::Warn,
                format!(
                    "Ignored {ignored_unavailable} selected element(s) on hidden or unloaded layer(s)."
                ),
            );
        }

        Ok(eligible)
    }

    pub(super) fn apply_changeset_to_active_layer(
        &mut self,
        changeset: EditChangeSet,
    ) -> Result<(), AppError> {
        let Some(layer_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.clone()))?;
        let raw = self.boundaries[bnd_idx].raw_data.as_mut().ok_or_else(|| {
            AppError::InvalidParameter("Active edit layer has no loaded geometry.".to_string())
        })?;
        let stack = self.edit.stacks.entry(layer_id.clone()).or_default();
        let label = changeset.label.clone();
        stack
            .apply(raw, changeset)
            .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        self.refresh_edited_layer(&layer_id);
        self.status_message = label;
        self.last_error = None;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Tool: Edit › Delete
    // -------------------------------------------------------------------------

    /// Delete all selected entities belonging to the active edit layer as ONE `EditChangeSet`.
    /// Selected elements from other layers are ignored with a `WARN` entry in Feedback.
    pub fn edit_delete_selected(&mut self) -> Result<usize, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let targets = self.collect_active_layer_selected_entities()?;
        if targets.is_empty() {
            self.status_message =
                "No selected elements in active edit layer to delete.".to_string();
            return Ok(0);
        }

        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == active_id)
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
        let raw = self.boundaries[bnd_idx].raw_data.as_ref().ok_or_else(|| {
            AppError::InvalidParameter("Active edit layer has no loaded geometry.".to_string())
        })?;

        let mut changes = Vec::with_capacity(targets.len());
        for (kind, entity_id) in targets {
            if let Some((index, snapshot)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
            {
                changes.push(EntityChange {
                    kind,
                    entity_id,
                    index,
                    before: Some(snapshot),
                    after: None,
                });
            }
        }
        if changes.is_empty() {
            return Ok(0);
        }

        // Order removals by descending index per kind so sequential forward removal and reverse
        // re-insertion restore exact original indices.
        changes.sort_by(|a, b| {
            let kind_ord = (a.kind as u8).cmp(&(b.kind as u8));
            if kind_ord != std::cmp::Ordering::Equal {
                kind_ord
            } else {
                b.index.cmp(&a.index)
            }
        });

        let deleted_count = changes.len();
        let changeset = EditChangeSet {
            label: format!("Delete {deleted_count} element(s)"),
            changes,
        };
        self.apply_changeset_to_active_layer(changeset)?;
        Ok(deleted_count)
    }

    // -------------------------------------------------------------------------
    // Tool: Edit › Edit Points
    // -------------------------------------------------------------------------

    /// Activate `Edit › Edit Points` on the first selected polyline or point in the active edit layer.
    pub fn activate_edit_points(&mut self) -> Result<(), AppError> {
        let targets = self.collect_active_layer_selected_entities()?;
        let picked = targets
            .into_iter()
            .find(|(kind, _)| matches!(kind, EditEntityKind::Polyline | EditEntityKind::Point));

        self.edit.points_tool.reset_workflow();
        self.edit.segments_tool.reset_workflow();
        self.edit.polygons_tool.reset_workflow();
        self.edit.utilities_tool.reset_workflow();
        self.edit.tool_workflow.reset();
        self.edit.active_tool = EditTool::EditPoints;
        self.edit.edit_points.sub_mode = EditPointsSubMode::MoveVertex;
        self.edit.edit_points.active_entity = picked;
        self.edit.edit_points.selected_vertex = None;
        self.edit.edit_points.dragging = None;
        self.edit.edit_points.delete_entity_confirm = None;
        self.interaction_mode = InteractionMode::EditPoints;

        if picked.is_some() {
            self.status_message =
                "Edit Points active — drag vertex to move, switch to Insert to add vertex, Delete to remove vertex (Esc to exit)."
                    .to_string();
        } else {
            self.status_message =
                "Edit Points active — select a string/polyline or point in the active edit layer."
                    .to_string();
        }
        Ok(())
    }

    /// Exit `Edit › Edit Points` cleanly (cancelling any in-progress drag).
    pub fn deactivate_edit_points(&mut self) {
        self.edit_points_cancel_drag();
        self.edit.active_tool = EditTool::None;
        self.edit.edit_points = EditPointsState::default();
        if self.interaction_mode == InteractionMode::EditPoints {
            self.interaction_mode = InteractionMode::Navigate;
        }
    }

    /// Select a specific entity & vertex for `Edit › Edit Points`.
    pub fn edit_points_select_vertex(
        &mut self,
        entity_kind: EditEntityKind,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<(), AppError> {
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
        let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, entity_kind, entity_id) else {
            return Err(AppError::InvalidParameter(format!(
                "Entity {entity_id} not found in active edit layer."
            )));
        };
        match snap {
            EntitySnapshot::Point { .. } if vertex_index == 0 => {}
            EntitySnapshot::Polyline { ref polyline, .. }
                if vertex_index < polyline.vertices.len() => {}
            _ => {
                return Err(AppError::InvalidParameter(format!(
                    "Vertex index {vertex_index} out of bounds for entity {entity_id}."
                )));
            }
        }
        self.edit.edit_points.active_entity = Some((entity_kind, entity_id));
        self.edit.edit_points.selected_vertex = Some(vertex_index);
        Ok(())
    }

    /// Begin dragging a vertex (captures `original_snapshot`; live updates do NOT push to stack).
    pub fn edit_points_begin_drag(
        &mut self,
        entity_kind: EditEntityKind,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<(), AppError> {
        self.edit_points_cancel_drag();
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
        let Some((_, original_snapshot)) =
            EntitySnapshot::capture_from_raw(raw, entity_kind, entity_id)
        else {
            return Err(AppError::InvalidParameter(format!(
                "Entity {entity_id} not found in active edit layer."
            )));
        };
        let original_pos = match &original_snapshot {
            EntitySnapshot::Point { position, .. } if vertex_index == 0 => *position,
            EntitySnapshot::Polyline { polyline, .. } => {
                *polyline.vertices.get(vertex_index).ok_or_else(|| {
                    AppError::InvalidParameter(format!(
                        "Vertex index {vertex_index} out of bounds."
                    ))
                })?
            }
            _ => {
                return Err(AppError::InvalidParameter(
                    "Edit Points only supports Point and Polyline entities.".to_string(),
                ));
            }
        };

        self.edit.edit_points.active_entity = Some((entity_kind, entity_id));
        self.edit.edit_points.selected_vertex = Some(vertex_index);
        self.edit.edit_points.dragging = Some(EditPointsDragState {
            layer_id: active_id,
            entity_kind,
            entity_id,
            vertex_index,
            original_snapshot,
            original_pos,
            current_pos: original_pos,
        });
        Ok(())
    }

    /// Update the dragged vertex position live for 3D preview without pushing a changeset.
    pub fn edit_points_update_drag(&mut self, new_pos: Vec3) -> Result<(), AppError> {
        if !new_pos.is_finite() {
            return Err(AppError::InvalidParameter(
                "Drag target position must be finite.".to_string(),
            ));
        }
        let Some(drag) = self.edit.edit_points.dragging.as_mut() else {
            return Ok(());
        };
        if drag.current_pos == new_pos {
            return Ok(());
        }
        drag.current_pos = new_pos;
        let layer_id = drag.layer_id.clone();
        let kind = drag.entity_kind;
        let entity_id = drag.entity_id;
        let vertex_index = drag.vertex_index;

        if let Some(raw) = self
            .boundaries
            .iter_mut()
            .find(|b| b.id == layer_id)
            .and_then(|b| b.raw_data.as_mut())
        {
            match kind {
                EditEntityKind::Point => {
                    if let Some(idx) = raw
                        .entity_ids
                        .point_ids
                        .iter()
                        .position(|&id| id == entity_id)
                    {
                        if let Some(pt) = raw.points.points.get_mut(idx) {
                            *pt = new_pos;
                        }
                    }
                }
                EditEntityKind::Polyline => {
                    if let Some(idx) = raw
                        .entity_ids
                        .polyline_ids
                        .iter()
                        .position(|&id| id == entity_id)
                    {
                        if let Some(poly) = raw.strings.polylines.get_mut(idx) {
                            if let Some(v) = poly.vertices.get_mut(vertex_index) {
                                *v = new_pos;
                            }
                        }
                    }
                }
                EditEntityKind::Text => {}
            }
        }
        self.refresh_edited_layer(&layer_id);
        Ok(())
    }

    /// Commit the active vertex drag as ONE `EditChangeSet`. Returns `Ok(false)` if vertex did not move.
    pub fn edit_points_commit_drag(&mut self) -> Result<bool, AppError> {
        let Some(drag) = self.edit.edit_points.dragging.take() else {
            return Ok(false);
        };
        if drag.current_pos == drag.original_pos {
            return Ok(false);
        }

        // Build `after` snapshot from `original_snapshot` + `drag.current_pos`, and restore
        // `original_snapshot` into `raw_data` before letting `EditCommandStack::apply` commit atomically.
        let mut after_snapshot = drag.original_snapshot.clone();
        match &mut after_snapshot {
            EntitySnapshot::Point { position, .. } => {
                *position = drag.current_pos;
            }
            EntitySnapshot::Polyline { polyline, .. } => {
                if let Some(v) = polyline.vertices.get_mut(drag.vertex_index) {
                    *v = drag.current_pos;
                }
            }
            EntitySnapshot::Text { .. } => return Ok(false),
        }

        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == drag.layer_id)
            .ok_or_else(|| AppError::LayerNotFound(drag.layer_id.clone()))?;
        let raw = self.boundaries[bnd_idx].raw_data.as_mut().ok_or_else(|| {
            AppError::InvalidParameter("Active edit layer has no loaded geometry.".to_string())
        })?;

        let entity_index = match drag.entity_kind {
            EditEntityKind::Point => {
                let idx = raw
                    .entity_ids
                    .point_ids
                    .iter()
                    .position(|&id| id == drag.entity_id)
                    .ok_or_else(|| {
                        AppError::InvalidParameter(format!("Point {} not found.", drag.entity_id))
                    })?;
                if let EntitySnapshot::Point { position, .. } = &drag.original_snapshot {
                    if let Some(p) = raw.points.points.get_mut(idx) {
                        *p = *position;
                    }
                }
                idx
            }
            EditEntityKind::Polyline => {
                let idx = raw
                    .entity_ids
                    .polyline_ids
                    .iter()
                    .position(|&id| id == drag.entity_id)
                    .ok_or_else(|| {
                        AppError::InvalidParameter(format!(
                            "Polyline {} not found.",
                            drag.entity_id
                        ))
                    })?;
                if let EntitySnapshot::Polyline { polyline, .. } = &drag.original_snapshot {
                    if let Some(pl) = raw.strings.polylines.get_mut(idx) {
                        *pl = polyline.clone();
                    }
                }
                idx
            }
            EditEntityKind::Text => return Ok(false),
        };

        let changeset = EditChangeSet {
            label: format!("Move vertex #{}", drag.vertex_index + 1),
            changes: vec![EntityChange {
                kind: drag.entity_kind,
                entity_id: drag.entity_id,
                index: entity_index,
                before: Some(drag.original_snapshot),
                after: Some(after_snapshot),
            }],
        };
        self.apply_changeset_to_active_layer(changeset)?;
        Ok(true)
    }

    /// Cancel an in-progress vertex drag, restoring the original vertex position without touching the stack.
    pub fn edit_points_cancel_drag(&mut self) {
        let Some(drag) = self.edit.edit_points.dragging.take() else {
            return;
        };
        if let Some(raw) = self
            .boundaries
            .iter_mut()
            .find(|b| b.id == drag.layer_id)
            .and_then(|b| b.raw_data.as_mut())
        {
            match &drag.original_snapshot {
                EntitySnapshot::Point { position, .. } => {
                    if let Some(idx) = raw
                        .entity_ids
                        .point_ids
                        .iter()
                        .position(|&id| id == drag.entity_id)
                    {
                        if let Some(p) = raw.points.points.get_mut(idx) {
                            *p = *position;
                        }
                    }
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    if let Some(idx) = raw
                        .entity_ids
                        .polyline_ids
                        .iter()
                        .position(|&id| id == drag.entity_id)
                    {
                        if let Some(pl) = raw.strings.polylines.get_mut(idx) {
                            *pl = polyline.clone();
                        }
                    }
                }
                EntitySnapshot::Text { .. } => {}
            }
        }
        self.refresh_edited_layer(&drag.layer_id);
    }

    /// Insert a vertex at `position` (`f64`) on `segment_index` of `entity_id` (polyline) in the active edit layer.
    /// Commits ONE `EditChangeSet` and returns the inserted vertex index.
    pub fn edit_points_insert_vertex_on_segment(
        &mut self,
        entity_id: u64,
        segment_index: usize,
        position: Vec3,
    ) -> Result<usize, AppError> {
        if !position.is_finite() {
            return Err(AppError::InvalidParameter(
                "Inserted vertex position must be finite.".to_string(),
            ));
        }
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
        let Some((index, before)) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
        else {
            return Err(AppError::InvalidParameter(format!(
                "Polyline {entity_id} not found in active edit layer."
            )));
        };

        let mut after = before.clone();
        let insert_idx = match &mut after {
            EntitySnapshot::Polyline { polyline, .. } => {
                let n = polyline.vertices.len();
                let max_seg = if polyline.closed {
                    n
                } else {
                    n.saturating_sub(1)
                };
                if n < 2 || segment_index >= max_seg {
                    return Err(AppError::InvalidParameter(format!(
                        "Segment index {segment_index} out of bounds for polyline with {n} vertices."
                    )));
                }
                let idx = (segment_index + 1).min(n);
                polyline.vertices.insert(idx, position);
                idx
            }
            _ => unreachable!("captured Polyline snapshot"),
        };

        let changeset = EditChangeSet {
            label: format!("Insert vertex #{}", insert_idx + 1),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }],
        };
        self.apply_changeset_to_active_layer(changeset)?;
        self.edit.edit_points.active_entity = Some((EditEntityKind::Polyline, entity_id));
        self.edit.edit_points.selected_vertex = Some(insert_idx);
        Ok(insert_idx)
    }

    /// Insert a vertex linearly interpolated at `t in [0, 1]` along `segment_index` (full `f64`, including Z).
    pub fn edit_points_insert_vertex_at_t(
        &mut self,
        entity_id: u64,
        segment_index: usize,
        t: f64,
    ) -> Result<usize, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let t_clamped = t.clamp(0.0, 1.0);
        let pos = {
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
                    "Polyline {entity_id} not found in active edit layer."
                )));
            };
            let n = polyline.vertices.len();
            let max_seg = if polyline.closed {
                n
            } else {
                n.saturating_sub(1)
            };
            if n < 2 || segment_index >= max_seg {
                return Err(AppError::InvalidParameter(format!(
                    "Segment index {segment_index} out of bounds."
                )));
            }
            let a = polyline.vertices[segment_index];
            let b = polyline.vertices[(segment_index + 1) % n];
            Vec3::new(
                a.x + (b.x - a.x) * t_clamped,
                a.y + (b.y - a.y) * t_clamped,
                a.z + (b.z - a.z) * t_clamped,
            )
        };
        self.edit_points_insert_vertex_on_segment(entity_id, segment_index, pos)
    }

    /// Delete `vertex_index` from polyline `entity_id`.
    /// - If the polyline has `> 2` vertices, removes the vertex immediately as ONE `EditChangeSet` and returns `Ok(true)`.
    /// - If removing the vertex would leave `< 2` vertices, opens `delete_entity_confirm` without mutating and returns `Ok(false)`.
    pub fn edit_points_request_delete_vertex(
        &mut self,
        entity_id: u64,
        vertex_index: usize,
    ) -> Result<bool, AppError> {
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
        let Some((index, before)) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id)
        else {
            return Err(AppError::InvalidParameter(format!(
                "Polyline {entity_id} not found in active edit layer."
            )));
        };

        let vert_len = match &before {
            EntitySnapshot::Polyline { polyline, .. } => polyline.vertices.len(),
            _ => 0,
        };
        if vertex_index >= vert_len {
            return Err(AppError::InvalidParameter(format!(
                "Vertex index {vertex_index} out of bounds for polyline with {vert_len} vertices."
            )));
        }

        if vert_len <= 2 {
            self.edit.edit_points.delete_entity_confirm = Some(EditPointsDeleteEntityConfirm {
                layer_id: active_id,
                entity_id,
                vertex_index,
            });
            self.status_message =
                "Deleting this vertex leaves < 2 vertices. Confirm deleting the entire polyline?"
                    .to_string();
            return Ok(false);
        }

        let mut after = before.clone();
        if let EntitySnapshot::Polyline { polyline, .. } = &mut after {
            polyline.vertices.remove(vertex_index);
        }

        let changeset = EditChangeSet {
            label: format!("Delete vertex #{}", vertex_index + 1),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id,
                index,
                before: Some(before),
                after: Some(after),
            }],
        };
        self.apply_changeset_to_active_layer(changeset)?;
        let new_len = vert_len - 1;
        self.edit.edit_points.selected_vertex = if new_len > 0 {
            Some(vertex_index.min(new_len - 1))
        } else {
            None
        };
        Ok(true)
    }

    /// Delete the currently selected vertex in `Edit › Edit Points`.
    pub fn edit_points_delete_selected_vertex(&mut self) -> Result<bool, AppError> {
        let Some((kind, entity_id)) = self.edit.edit_points.active_entity else {
            return Ok(false);
        };
        let Some(v_idx) = self.edit.edit_points.selected_vertex else {
            return Ok(false);
        };
        match kind {
            EditEntityKind::Polyline => self.edit_points_request_delete_vertex(entity_id, v_idx),
            EditEntityKind::Point => {
                // Deleting the sole point vertex deletes the point entity.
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
                let Some((index, before)) =
                    EntitySnapshot::capture_from_raw(raw, EditEntityKind::Point, entity_id)
                else {
                    return Ok(false);
                };
                let changeset = EditChangeSet {
                    label: "Delete point".to_string(),
                    changes: vec![EntityChange {
                        kind: EditEntityKind::Point,
                        entity_id,
                        index,
                        before: Some(before),
                        after: None,
                    }],
                };
                self.apply_changeset_to_active_layer(changeset)?;
                self.edit.edit_points.active_entity = None;
                self.edit.edit_points.selected_vertex = None;
                Ok(true)
            }
            EditEntityKind::Text => Ok(false),
        }
    }

    /// Confirm deleting the entire polyline entity when vertex deletion would leave `< 2` vertices.
    pub fn edit_points_confirm_delete_entity(&mut self) -> Result<bool, AppError> {
        let Some(confirm) = self.edit.edit_points.delete_entity_confirm.take() else {
            return Ok(false);
        };
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == confirm.layer_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or_else(|| AppError::LayerNotFound(confirm.layer_id.clone()))?;
        let Some((index, before)) =
            EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, confirm.entity_id)
        else {
            return Ok(false);
        };
        let changeset = EditChangeSet {
            label: "Delete polyline (< 2 vertices)".to_string(),
            changes: vec![EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: confirm.entity_id,
                index,
                before: Some(before),
                after: None,
            }],
        };
        self.apply_changeset_to_active_layer(changeset)?;
        self.edit.edit_points.active_entity = None;
        self.edit.edit_points.selected_vertex = None;
        Ok(true)
    }

    /// Cancel the `< 2` vertex entity-delete confirmation without changing data.
    pub fn edit_points_cancel_delete_entity(&mut self) {
        self.edit.edit_points.delete_entity_confirm = None;
        self.status_message = "Vertex deletion cancelled.".to_string();
    }

    /// Pick the nearest vertex of the active `Edit Points` entity (or any selected active-layer
    /// polyline/point) within screen-space pixel tolerance.
    pub fn edit_points_pick_vertex_at_screen(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(EditEntityKind, u64, usize)> {
        let active_id = self.edit.active_layer_id.as_deref()?;
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())?;
        let vp = self
            .camera
            .view_proj_reverse_z_f64(viewport_w / viewport_h)
            .ok()?;

        let mut candidates: Vec<(EditEntityKind, u64)> = Vec::new();
        if let Some(pair) = self.edit.edit_points.active_entity {
            candidates.push(pair);
        } else {
            for sel in &self.element_inspect.selected_elements {
                if sel.layer_id == active_id {
                    if let Some(kind) = inspected_to_edit_kind(sel.kind) {
                        if matches!(kind, EditEntityKind::Polyline | EditEntityKind::Point)
                            && !candidates.contains(&(kind, sel.element_id))
                        {
                            candidates.push((kind, sel.element_id));
                        }
                    }
                }
            }
        }

        let mut best: Option<(EditEntityKind, u64, usize, f64)> = None;
        for &(kind, eid) in &candidates {
            let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid) else {
                continue;
            };
            match snap {
                EntitySnapshot::Point { position, .. } => {
                    if let Some((px, py)) =
                        project_world_to_screen(&self.camera, vp, position, viewport_w, viewport_h)
                    {
                        let d = (px - screen_x).hypot(py - screen_y);
                        if d <= EDIT_VERTEX_PICK_RADIUS_PX && best.is_none_or(|b| d < b.3) {
                            best = Some((kind, eid, 0, d));
                        }
                    }
                }
                EntitySnapshot::Polyline { polyline, .. } => {
                    for (vi, &v) in polyline.vertices.iter().enumerate() {
                        if let Some((px, py)) =
                            project_world_to_screen(&self.camera, vp, v, viewport_w, viewport_h)
                        {
                            let d = (px - screen_x).hypot(py - screen_y);
                            if d <= EDIT_VERTEX_PICK_RADIUS_PX && best.is_none_or(|b| d < b.3) {
                                best = Some((kind, eid, vi, d));
                            }
                        }
                    }
                }
                EntitySnapshot::Text { .. } => {}
            }
        }
        if let Some((k, id, vi, _)) = best {
            return Some((k, id, vi));
        }

        // Fallback: clicking a candidate polyline segment resolves to its nearest endpoint vertex.
        let mut best_seg: Option<(u64, usize, f64)> = None;
        for &(kind, eid) in &candidates {
            if kind != EditEntityKind::Polyline {
                continue;
            }
            let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, eid)
            else {
                continue;
            };
            let n = polyline.vertices.len();
            if n < 2 {
                continue;
            }
            let seg_count = if polyline.closed { n } else { n - 1 };
            for seg_idx in 0..seg_count {
                let a = polyline.vertices[seg_idx];
                let b = polyline.vertices[(seg_idx + 1) % n];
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
                if dist <= EDIT_SEGMENT_PICK_RADIUS_PX && best_seg.is_none_or(|b| dist < b.2) {
                    let v_idx = if t <= 0.5 { seg_idx } else { (seg_idx + 1) % n };
                    best_seg = Some((eid, v_idx, dist));
                }
            }
        }
        best_seg.map(|(eid, vi, _)| (EditEntityKind::Polyline, eid, vi))
    }

    /// Pick the nearest segment of the active `Edit Points` polyline in screen space, returning
    /// `(entity_id, segment_index, t_along_segment)`.
    pub fn edit_points_pick_segment_at_screen(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Option<(u64, usize, f64)> {
        let active_id = self.edit.active_layer_id.as_deref()?;
        let (EditEntityKind::Polyline, entity_id) = self.edit.edit_points.active_entity? else {
            return None;
        };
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
        if n < 2 {
            return None;
        }
        let vp = self
            .camera
            .view_proj_reverse_z_f64(viewport_w / viewport_h)
            .ok()?;

        let seg_count = if polyline.closed { n } else { n - 1 };
        let mut best: Option<(usize, f64, f64)> = None;
        for seg_idx in 0..seg_count {
            let a = polyline.vertices[seg_idx];
            let b = polyline.vertices[(seg_idx + 1) % n];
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
            if dist <= EDIT_SEGMENT_PICK_RADIUS_PX && best.is_none_or(|b| dist < b.2) {
                best = Some((seg_idx, t, dist));
            }
        }
        best.map(|(seg_idx, t, _)| (entity_id, seg_idx, t))
    }

    // -------------------------------------------------------------------------
    // Tool: Edit › Properties
    // -------------------------------------------------------------------------

    /// Open the floating `Edit › Properties` window populated from selected entities in the active edit layer.
    pub fn open_edit_properties(&mut self) -> Result<(), AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        let targets = self.collect_active_layer_selected_entities()?;
        if targets.is_empty() {
            self.status_message =
                "Select at least one element in the active edit layer to edit properties."
                    .to_string();
            return Ok(());
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

        let mut has_polyline = false;
        let mut has_point = false;
        let mut has_text = false;
        let mut closed_value = false;
        let mut string_id_value = String::new();
        let mut color_rgba = [1.0, 1.0, 1.0, 1.0];
        let mut linetype_value = LineTypePattern::Solid;
        let mut text_value = String::new();
        let mut text_height_value = 2.0;
        let mut text_rotation_deg_value = 0.0;

        for &(kind, eid) in &targets {
            let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid) else {
                continue;
            };
            match snap {
                EntitySnapshot::Polyline {
                    polyline, style, ..
                } => {
                    if !has_polyline {
                        closed_value = polyline.closed;
                        string_id_value = polyline.string_id.unwrap_or_default();
                        if let Some(st) = style {
                            if let Some(c) = st.color {
                                color_rgba = c;
                            }
                            if let Some(lt) = st.linetype {
                                linetype_value = lt;
                            }
                        }
                    }
                    has_polyline = true;
                }
                EntitySnapshot::Point { color, .. } => {
                    if !has_point && !has_polyline {
                        if let Some(c) = color {
                            color_rgba = c;
                        }
                    }
                    has_point = true;
                }
                EntitySnapshot::Text { annotation, .. } => {
                    if !has_text {
                        text_value = annotation.text;
                        text_height_value = annotation.height;
                        text_rotation_deg_value = annotation.rotation_deg;
                    }
                    has_text = true;
                }
            }
        }

        self.edit.points_tool.reset_workflow();
        self.edit.segments_tool.reset_workflow();
        self.edit.polygons_tool.reset_workflow();
        self.edit.utilities_tool.reset_workflow();
        self.edit.tool_workflow.reset();
        self.edit.active_tool = EditTool::Properties;
        self.edit.properties_window_open = true;
        self.edit.properties_draft = Some(EditPropertiesDraft {
            layer_id: active_id,
            entity_refs: targets,
            has_polyline,
            has_point,
            has_text,
            apply_closed: false,
            closed_value,
            apply_string_id: false,
            string_id_value,
            apply_color: false,
            clear_color: false,
            color_rgba,
            apply_linetype: false,
            clear_linetype: false,
            linetype_value,
            apply_text: false,
            text_value,
            apply_text_height: false,
            text_height_value,
            apply_text_rotation: false,
            text_rotation_deg_value,
        });
        Ok(())
    }

    /// Close the floating `Edit › Properties` window.
    pub fn close_edit_properties(&mut self) {
        self.edit.properties_window_open = false;
        self.edit.properties_draft = None;
        if self.edit.active_tool == EditTool::Properties {
            self.edit.active_tool = EditTool::None;
        }
    }

    /// Apply an [`EditPropertiesPatch`] to the currently selected active-layer entities as ONE `EditChangeSet`.
    /// Returns the number of modified entities.
    pub fn apply_edit_properties(
        &mut self,
        patch: &EditPropertiesPatch,
    ) -> Result<usize, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "No active edit session.".to_string(),
            ));
        };
        if let Some(h) = patch.text_height {
            if !h.is_finite() || h <= 0.0 {
                return Err(AppError::InvalidParameter(format!(
                    "Text height must be finite and > 0, got {h}"
                )));
            }
        }
        if let Some(rot) = patch.text_rotation_deg {
            if !rot.is_finite() {
                return Err(AppError::InvalidParameter(format!(
                    "Text rotation must be finite, got {rot}"
                )));
            }
        }

        let targets = self.collect_active_layer_selected_entities()?;
        if targets.is_empty() {
            return Ok(0);
        }

        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;

        let mut changes = Vec::new();
        for (kind, entity_id) in targets {
            let Some((index, before)) = EntitySnapshot::capture_from_raw(raw, kind, entity_id)
            else {
                continue;
            };
            let mut after = before.clone();
            match &mut after {
                EntitySnapshot::Polyline {
                    polyline, style, ..
                } => {
                    if let Some(closed) = patch.closed {
                        polyline.closed = closed;
                    }
                    if let Some(ref sid) = patch.string_id {
                        polyline.string_id = sid.clone();
                    }
                    if patch.color.is_some() || patch.linetype.is_some() {
                        let st = style.get_or_insert_with(CadEntityStyle::default);
                        if let Some(col) = patch.color {
                            st.color = col;
                        }
                        if let Some(ref lt) = patch.linetype {
                            st.linetype = lt.clone();
                            st.linetype_name = lt.as_ref().map(|p| p.display_label().to_string());
                        }
                        if st.is_empty() {
                            *style = None;
                        }
                    }
                }
                EntitySnapshot::Point { color, .. } => {
                    if let Some(col) = patch.color {
                        *color = col;
                    }
                }
                EntitySnapshot::Text { annotation, .. } => {
                    if let Some(ref txt) = patch.text {
                        annotation.text = txt.clone();
                    }
                    if let Some(h) = patch.text_height {
                        annotation.height = h;
                    }
                    if let Some(rot) = patch.text_rotation_deg {
                        annotation.rotation_deg = rot;
                    }
                }
            }

            if after != before {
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
            self.status_message = "No property changes to apply.".to_string();
            return Ok(0);
        }

        let count = changes.len();
        let changeset = EditChangeSet {
            label: format!("Edit Properties ({count} element(s))"),
            changes,
        };
        self.apply_changeset_to_active_layer(changeset)?;
        Ok(count)
    }

    /// Apply the current UI `EditPropertiesDraft` as ONE `EditChangeSet`.
    pub fn apply_edit_properties_draft(&mut self) -> Result<usize, AppError> {
        let Some(draft) = self.edit.properties_draft.clone() else {
            return Ok(0);
        };
        let patch = draft.to_patch();
        self.apply_edit_properties(&patch)
    }
}

/// Project a world `f64` position into viewport screen pixels `(px, py)` (top-left origin).
pub(crate) fn project_world_to_screen(
    camera: &havex_render::Camera64,
    vp: glam::DMat4,
    world: Vec3,
    viewport_w: f64,
    viewport_h: f64,
) -> Option<(f64, f64)> {
    let rtc = glam::DVec4::new(
        world.x - camera.project_origin[0],
        world.y - camera.project_origin[1],
        world.z - camera.project_origin[2],
        1.0,
    );
    let clip = vp * rtc;
    if camera.projection == ProjectionMode::Perspective && clip.w <= 1e-6 {
        return None;
    }
    if clip.w.abs() <= 1e-12 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if !ndc.x.is_finite() || !ndc.y.is_finite() || !ndc.z.is_finite() {
        return None;
    }
    if ndc.z < 0.0 || ndc.z > 1.0 {
        return None;
    }
    let sx = (ndc.x * 0.5 + 0.5) * viewport_w;
    let sy = (0.5 - ndc.y * 0.5) * viewport_h;
    Some((sx, sy))
}

#[allow(dead_code)]
fn _raw_has_any_entities(raw: &RawImportData) -> bool {
    !raw.points.points.is_empty()
        || !raw.strings.polylines.is_empty()
        || !raw.texts.is_empty()
        || !raw.mesh.triangles.is_empty()
}
