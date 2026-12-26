//! Ribbon `Edit › Polygons` workflows:
//! - `Polygon Split` (split closed polygon in active layer by any visible open/closed element)
//! - `Bounding` (extract tightest enclosing polygon around clicked seed point from visible CAD elements)
//! - `Intersect` (2D/2.5D intersection of two closed polygons)
//! - `Exclude` (2D/2.5D difference: target minus exclusion polygon)
//! - `Merge` (2D/2.5D union of two closed polygons, with optional first-polygon plane)
//! - `Merge All Selected` (2D/2.5D union of `>= 2` selected closed polygons in active edit layer)
//!
//! All geometric calculations run in full `f64` via `havex_geom::edit_polygons`. Every mutation
//! commits as ONE atomic [`EditChangeSet`] scoped strictly to the active Hot `.hvxgrp` edit layer
//! (`DEC-020`), with monotonic `entity_id` allocation and targeted GPU/SnapIndex refresh.

use havex_geom::{
    build_bounding_polygon_at_point, exclude_polygon_2d, intersect_polygons_2d,
    intersect_ray_plane_z0, merge_polygons_2d, merge_polygons_all_2d, split_polygon_by_element,
    GeomError, PolygonOpOptions, Polyline3D, Vec3,
};
use havex_io::{CadEntityStyle, EntityMetadata};

use super::analyse::SnapQueryMode;
use super::edit::{
    allocate_next_entity_id, EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot,
};
use super::edit_session::EditTool;
use super::element_inspect::{InspectedElementKind, ViewportElementRef};
use super::{AppError, AppState, FeedbackLevel, InteractionMode};

/// Persistent user preferences and transient pick state for Ribbon `Edit › Polygons`.
#[derive(Debug, Clone)]
pub struct PolygonsToolState {
    /// When `true` (default), preserve interpolated 3D Z on polygon drawing and boolean outputs.
    /// When `false`, flatten Z to a 2D drafting plane.
    pub use_3d_polygon_drawing: bool,
    /// When `true`, delete input polygon(s) in the active edit layer when an operation succeeds.
    /// Defaults to `false` so originals are preserved unless explicitly requested.
    pub delete_original_polygons: bool,
    /// For `Merge`, when `true` (default) project output Z onto the first polygon's plane.
    pub merge_use_first_plane: bool,
    /// First picked element `(layer_id, entity_id)` for 2-step polygon tools.
    pub first_pick: Option<(String, u64)>,
    /// Current step instruction shown in status bar and floating tool window.
    pub step_prompt: String,
    /// Last validation or geometry error shown in the floating tool window.
    pub error_message: Option<String>,
}

impl Default for PolygonsToolState {
    fn default() -> Self {
        Self {
            use_3d_polygon_drawing: true,
            delete_original_polygons: false,
            merge_use_first_plane: true,
            first_pick: None,
            step_prompt: String::new(),
            error_message: None,
        }
    }
}

impl PolygonsToolState {
    /// Clear transient pick/prompt/error state while preserving user checkbox preferences.
    pub fn reset_workflow(&mut self) {
        self.first_pick = None;
        self.step_prompt.clear();
        self.error_message = None;
    }
}

fn polygons_tool_name(tool: EditTool) -> &'static str {
    match tool {
        EditTool::PolygonsSplit => "Polygons › Polygon Split",
        EditTool::PolygonsBounding => "Polygons › Bounding",
        EditTool::PolygonsIntersect => "Polygons › Intersect",
        EditTool::PolygonsExclude => "Polygons › Exclude",
        EditTool::PolygonsMerge => "Polygons › Merge",
        _ => "Polygons",
    }
}

fn polygons_tool_initial_prompt(tool: EditTool) -> String {
    match tool {
        EditTool::PolygonsSplit => {
            "Polygon Split (1/2): Click splitting line or polygon on any visible layer (Q/Esc exit)."
                .to_string()
        }
        EditTool::PolygonsBounding => {
            "Bounding: Click inside an area enclosed by visible lines/polygons (Esc exit)."
                .to_string()
        }
        EditTool::PolygonsIntersect => {
            "Intersect (1/2): Click first closed polygon on any visible layer (Esc exit)."
                .to_string()
        }
        EditTool::PolygonsExclude => {
            "Exclude (1/2): Click target closed polygon to modify on any visible layer (Esc exit)."
                .to_string()
        }
        EditTool::PolygonsMerge => {
            "Merge (1/2): Click first closed polygon on any visible layer (Esc exit).".to_string()
        }
        _ => String::new(),
    }
}

#[inline]
fn is_valid_closed_polygon(poly: &Polyline3D) -> bool {
    poly.closed && poly.vertices.len() >= 3
}

impl AppState {
    // -------------------------------------------------------------------------
    // Lifecycle
    // -------------------------------------------------------------------------

    /// Activate a Ribbon `Edit › Polygons` interactive tool inside an active edit session.
    pub fn activate_polygons_tool(&mut self, tool: EditTool) -> Result<(), AppError> {
        if !self.is_edit_session_active() {
            return Err(AppError::InvalidParameter(
                "Start an edit session on a Hot .hvxgrp layer first.".to_string(),
            ));
        }
        if !tool.is_polygons_tool() {
            return Err(AppError::InvalidParameter(format!(
                "{tool:?} is not a Polygons tool."
            )));
        }

        self.edit_points_cancel_drag();
        self.edit.properties_window_open = false;
        self.edit.properties_draft = None;
        self.edit.edit_points = Default::default();
        self.edit.tool_workflow.reset();
        self.edit.points_tool.reset_workflow();
        self.edit.segments_tool.reset_workflow();
        self.edit.utilities_tool.reset_workflow();
        self.edit.polygons_tool.reset_workflow();
        self.edit.drafting_constraints.reset();

        self.edit.active_tool = tool;
        self.interaction_mode = InteractionMode::EditTool;
        self.last_error = None;

        let prompt = polygons_tool_initial_prompt(tool);
        self.set_polygons_tool_prompt(prompt);
        Ok(())
    }

    /// Cancel/exit the active `Edit › Polygons` tool without mutating layer data.
    pub fn cancel_polygons_tool(&mut self) {
        if !self.edit.active_tool.is_polygons_tool() {
            return;
        }
        let name = polygons_tool_name(self.edit.active_tool);
        self.edit.active_tool = EditTool::None;
        self.edit.polygons_tool.reset_workflow();
        self.edit.drafting_constraints.reset();
        if self.interaction_mode == InteractionMode::EditTool {
            self.interaction_mode = InteractionMode::Navigate;
        }
        self.analyse.clear_hover();
        let msg = format!("{name}: exited.");
        self.status_message = msg.clone();
        self.feedback.push(FeedbackLevel::Info, msg);
    }

    /// Reset the current pick step while keeping the active Polygons tool and user preferences.
    pub fn polygons_tool_reset_pick(&mut self) {
        let tool = self.edit.active_tool;
        self.edit.polygons_tool.first_pick = None;
        self.edit.polygons_tool.error_message = None;
        if tool.is_polygons_tool() {
            let prompt = polygons_tool_initial_prompt(tool);
            self.set_polygons_tool_prompt(prompt);
        }
    }

    fn set_polygons_tool_prompt(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.edit.polygons_tool.step_prompt = s.clone();
        self.status_message = s.clone();
        self.feedback.push(FeedbackLevel::Info, s);
    }

    fn record_polygons_error(&mut self, msg: impl Into<String>) -> AppError {
        let s = msg.into();
        self.edit.polygons_tool.error_message = Some(s.clone());
        self.status_message = s.clone();
        self.last_error = Some(s.clone());
        self.feedback.push(FeedbackLevel::Warn, s.clone());
        AppError::InvalidParameter(s)
    }

    fn map_polygons_geom_error(&mut self, label: &str, err: GeomError) -> AppError {
        self.record_polygons_error(format!("{label} failed: {err}"))
    }

    fn polygons_op_options(&self) -> PolygonOpOptions {
        PolygonOpOptions {
            preserve_3d_z: self.edit.polygons_tool.use_3d_polygon_drawing,
        }
    }

    fn active_layer_info_for_polygons(&self) -> Result<(String, String, usize), AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(AppError::InvalidParameter(
                "Start an edit session on a Hot .hvxgrp layer first.".to_string(),
            ));
        };
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
        let raw = bnd
            .raw_data
            .as_ref()
            .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
        Ok((active_id, bnd.name.clone(), raw.strings.polylines.len()))
    }

    fn capture_active_polyline_for_polygons(
        &self,
        active_id: &str,
        entity_id: u64,
    ) -> Result<(usize, EntitySnapshot), AppError> {
        let raw = self
            .boundaries
            .iter()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_ref())
            .ok_or_else(|| AppError::LayerNotFound(active_id.to_string()))?;
        EntitySnapshot::capture_from_raw(raw, EditEntityKind::Polyline, entity_id).ok_or_else(
            || {
                AppError::InvalidParameter(format!(
                    "Polyline #{entity_id} not found in active edit layer."
                ))
            },
        )
    }

    fn allocate_polygon_entity_id(&mut self, active_id: &str) -> Result<u64, AppError> {
        let raw = self
            .boundaries
            .iter_mut()
            .find(|b| b.id == active_id)
            .and_then(|b| b.raw_data.as_mut())
            .ok_or_else(|| AppError::LayerNotFound(active_id.to_string()))?;
        Ok(allocate_next_entity_id(raw))
    }

    /// Commit a single atomic `EditChangeSet` that optionally deletes specified active-layer
    /// polylines (sorted descending by index) and appends new polylines with monotonic IDs.
    /// Returns the newly allocated entity IDs.
    fn commit_polygon_operation(
        &mut self,
        label: String,
        active_id: &str,
        active_name: &str,
        orig_pl_len: usize,
        delete_ids: &[u64],
        new_polylines: Vec<(Polyline3D, Option<CadEntityStyle>, Option<EntityMetadata>)>,
    ) -> Result<Vec<u64>, AppError> {
        let mut unique_delete_ids = Vec::with_capacity(delete_ids.len());
        for &eid in delete_ids {
            if !unique_delete_ids.contains(&eid) {
                unique_delete_ids.push(eid);
            }
        }

        let mut pl_deletes = Vec::with_capacity(unique_delete_ids.len());
        for eid in unique_delete_ids {
            let (index, before) = self.capture_active_polyline_for_polygons(active_id, eid)?;
            pl_deletes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: eid,
                index,
                before: Some(before),
                after: None,
            });
        }
        pl_deletes.sort_by_key(|c| std::cmp::Reverse(c.index));

        let insert_base_idx = orig_pl_len.saturating_sub(pl_deletes.len());
        let mut pl_inserts = Vec::with_capacity(new_polylines.len());
        let mut created_ids = Vec::with_capacity(new_polylines.len());

        for (k, (mut poly, style, metadata)) in new_polylines.into_iter().enumerate() {
            poly.layer = active_name.to_string();
            poly.closed = true;
            let new_id = self.allocate_polygon_entity_id(active_id)?;
            created_ids.push(new_id);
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

        let mut changes = Vec::with_capacity(pl_deletes.len() + pl_inserts.len());
        changes.extend(pl_deletes);
        changes.extend(pl_inserts);

        if changes.is_empty() {
            return Ok(Vec::new());
        }

        self.apply_changeset_to_active_layer(EditChangeSet { label, changes })?;
        Ok(created_ids)
    }

    fn style_and_meta_from_ref_or_default(
        &self,
        active_id: &str,
        poly_ref: (&str, u64),
    ) -> (Option<CadEntityStyle>, Option<EntityMetadata>) {
        if poly_ref.0 == active_id {
            if let Ok((
                _,
                EntitySnapshot::Polyline {
                    style, metadata, ..
                },
            )) = self.capture_active_polyline_for_polygons(active_id, poly_ref.1)
            {
                return (style, metadata);
            }
        }
        (self.draw.build_polyline_style(true), None)
    }

    // -------------------------------------------------------------------------
    // Headless / Testable Polygon Operations
    // -------------------------------------------------------------------------

    /// Split a closed polygon in the active edit layer using any visible open/closed element.
    /// Returns the number of newly created polygons.
    pub fn apply_polygons_split(
        &mut self,
        splitter_ref: (&str, u64),
        target_id: u64,
    ) -> Result<usize, AppError> {
        self.edit.polygons_tool.error_message = None;
        let (active_id, active_name, orig_pl_len) = self.active_layer_info_for_polygons()?;

        if splitter_ref.0 == active_id && splitter_ref.1 == target_id {
            return Err(
                self.record_polygons_error("Polygon Split: cannot split a polygon with itself.")
            );
        }

        let (splitter_poly, _) = self
            .read_visible_boundary_geometry(splitter_ref.0, splitter_ref.1)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;

        let (_, target_snap) = self
            .capture_active_polyline_for_polygons(&active_id, target_id)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;
        let EntitySnapshot::Polyline {
            polyline: target_poly,
            style,
            metadata,
        } = target_snap
        else {
            return Err(self.record_polygons_error(format!(
                "Polygon Split: target #{target_id} is not a polyline."
            )));
        };

        if !is_valid_closed_polygon(&target_poly) {
            return Err(self.record_polygons_error(format!(
                "Polygon Split: target #{target_id} must be a closed polygon with at least 3 vertices."
            )));
        }

        let options = self.polygons_op_options();
        let pieces = split_polygon_by_element(&target_poly, &splitter_poly, options)
            .map_err(|err| self.map_polygons_geom_error("Polygon Split", err))?;

        let delete_ids = if self.edit.polygons_tool.delete_original_polygons {
            vec![target_id]
        } else {
            Vec::new()
        };
        let payload: Vec<_> = pieces
            .into_iter()
            .map(|p| (p, style.clone(), metadata.clone()))
            .collect();
        let created = self.commit_polygon_operation(
            format!("Polygon Split (#{target_id})"),
            &active_id,
            &active_name,
            orig_pl_len,
            &delete_ids,
            payload,
        )?;
        let count = created.len();
        self.edit.polygons_tool.first_pick = None;
        self.set_polygons_tool_prompt(format!(
            "Polygon Split: created {count} polygon(s). {}",
            polygons_tool_initial_prompt(EditTool::PolygonsSplit)
        ));
        Ok(count)
    }

    /// Build the tightest enclosing polygon around `seed_point` from all visible CAD elements
    /// and add it to the active edit layer in ONE `EditChangeSet`.
    pub fn apply_polygons_bounding_at_point(&mut self, seed_point: Vec3) -> Result<u64, AppError> {
        self.edit.polygons_tool.error_message = None;
        let (active_id, active_name, orig_pl_len) = self.active_layer_info_for_polygons()?;

        let mut elements: Vec<Polyline3D> = Vec::new();
        for layer in &self.boundaries {
            if !layer.is_displayed() {
                continue;
            }
            if let Some(ref raw) = layer.raw_data {
                for poly in &raw.strings.polylines {
                    if poly.vertices.len() >= 2 {
                        elements.push(poly.clone());
                    }
                }
            } else if !layer.features.is_empty() {
                for feat in &layer.features {
                    let ring = &feat.polygon.exterior;
                    if ring.len() >= 3 {
                        let verts: Vec<Vec3> = ring
                            .iter()
                            .enumerate()
                            .map(|(i, p)| {
                                Vec3::new(p.x, p.y, feat.exterior_vertex_z(i, layer.elevation_z))
                            })
                            .collect();
                        elements.push(Polyline3D {
                            vertices: verts,
                            closed: true,
                            layer: layer.name.clone(),
                            string_id: Some(feat.label.clone()),
                        });
                    }
                }
            }
        }

        if elements.is_empty() {
            return Err(
                self.record_polygons_error("Bounding: no visible CAD lines or polygons available.")
            );
        }

        let options = self.polygons_op_options();
        let bounding = build_bounding_polygon_at_point(seed_point, &elements, options)
            .map_err(|err| self.map_polygons_geom_error("Bounding", err))?;

        let style = self.draw.build_polyline_style(true);
        let created = self.commit_polygon_operation(
            "Bounding Polygon".to_string(),
            &active_id,
            &active_name,
            orig_pl_len,
            &[],
            vec![(bounding, style, None)],
        )?;
        let new_id = created.first().copied().ok_or_else(|| {
            AppError::InvalidParameter("Bounding: failed to allocate polygon entity.".to_string())
        })?;
        self.set_polygons_tool_prompt(format!(
            "Bounding: created polygon #{new_id}. {}",
            polygons_tool_initial_prompt(EditTool::PolygonsBounding)
        ));
        Ok(new_id)
    }

    /// Intersect two distinct closed polygons from any visible CAD layer(s).
    /// Returns the number of newly created polygons (`0` when disjoint).
    pub fn apply_polygons_intersect(
        &mut self,
        poly_a_ref: (&str, u64),
        poly_b_ref: (&str, u64),
    ) -> Result<usize, AppError> {
        self.edit.polygons_tool.error_message = None;
        let (active_id, active_name, orig_pl_len) = self.active_layer_info_for_polygons()?;

        if poly_a_ref == poly_b_ref {
            return Err(self.record_polygons_error("Intersect: pick two distinct closed polygons."));
        }

        let (poly_a, _) = self
            .read_visible_boundary_geometry(poly_a_ref.0, poly_a_ref.1)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;
        let (poly_b, _) = self
            .read_visible_boundary_geometry(poly_b_ref.0, poly_b_ref.1)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;

        if !is_valid_closed_polygon(&poly_a) || !is_valid_closed_polygon(&poly_b) {
            return Err(self.record_polygons_error(
                "Intersect: both picked elements must be closed polygons.",
            ));
        }

        let options = self.polygons_op_options();
        let pieces = intersect_polygons_2d(&poly_a, &poly_b, options)
            .map_err(|err| self.map_polygons_geom_error("Intersect", err))?;

        if pieces.is_empty() {
            self.edit.polygons_tool.first_pick = None;
            let msg = "Intersect: polygons do not overlap (0 polygons created).".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            self.edit.polygons_tool.step_prompt =
                polygons_tool_initial_prompt(EditTool::PolygonsIntersect);
            return Ok(0);
        }

        let mut delete_ids = Vec::new();
        if self.edit.polygons_tool.delete_original_polygons {
            if poly_a_ref.0 == active_id {
                delete_ids.push(poly_a_ref.1);
            }
            if poly_b_ref.0 == active_id {
                delete_ids.push(poly_b_ref.1);
            }
        }

        let (style, metadata) = self.style_and_meta_from_ref_or_default(&active_id, poly_a_ref);
        let payload: Vec<_> = pieces
            .into_iter()
            .map(|p| (p, style.clone(), metadata.clone()))
            .collect();
        let created = self.commit_polygon_operation(
            "Intersect Polygons".to_string(),
            &active_id,
            &active_name,
            orig_pl_len,
            &delete_ids,
            payload,
        )?;
        let count = created.len();
        self.edit.polygons_tool.first_pick = None;
        self.set_polygons_tool_prompt(format!(
            "Intersect: created {count} polygon(s). {}",
            polygons_tool_initial_prompt(EditTool::PolygonsIntersect)
        ));
        Ok(count)
    }

    /// Exclude `exclusion_ref` from `target_ref` (2D/2.5D difference: target minus exclusion).
    /// Returns the number of newly created polygons.
    pub fn apply_polygons_exclude(
        &mut self,
        target_ref: (&str, u64),
        exclusion_ref: (&str, u64),
    ) -> Result<usize, AppError> {
        self.edit.polygons_tool.error_message = None;
        let (active_id, active_name, orig_pl_len) = self.active_layer_info_for_polygons()?;

        if target_ref == exclusion_ref {
            return Err(self.record_polygons_error("Exclude: pick two distinct closed polygons."));
        }

        let (target_poly, _) = self
            .read_visible_boundary_geometry(target_ref.0, target_ref.1)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;
        let (exclusion_poly, _) = self
            .read_visible_boundary_geometry(exclusion_ref.0, exclusion_ref.1)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;

        if !is_valid_closed_polygon(&target_poly) || !is_valid_closed_polygon(&exclusion_poly) {
            return Err(self
                .record_polygons_error("Exclude: both picked elements must be closed polygons."));
        }

        let options = self.polygons_op_options();
        let pieces = exclude_polygon_2d(&target_poly, &exclusion_poly, options)
            .map_err(|err| self.map_polygons_geom_error("Exclude", err))?;

        let mut delete_ids = Vec::new();
        if self.edit.polygons_tool.delete_original_polygons && target_ref.0 == active_id {
            delete_ids.push(target_ref.1);
        }

        if pieces.is_empty() && delete_ids.is_empty() {
            self.edit.polygons_tool.first_pick = None;
            let msg = "Exclude: exclusion fully covers target (0 polygons created).".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            self.edit.polygons_tool.step_prompt =
                polygons_tool_initial_prompt(EditTool::PolygonsExclude);
            return Ok(0);
        }

        let (style, metadata) = self.style_and_meta_from_ref_or_default(&active_id, target_ref);
        let payload: Vec<_> = pieces
            .into_iter()
            .map(|p| (p, style.clone(), metadata.clone()))
            .collect();
        let created = self.commit_polygon_operation(
            "Exclude Polygon".to_string(),
            &active_id,
            &active_name,
            orig_pl_len,
            &delete_ids,
            payload,
        )?;
        let count = created.len();
        self.edit.polygons_tool.first_pick = None;
        self.set_polygons_tool_prompt(format!(
            "Exclude: created {count} polygon(s). {}",
            polygons_tool_initial_prompt(EditTool::PolygonsExclude)
        ));
        Ok(count)
    }

    /// Merge (union) two distinct closed polygons from any visible CAD layer(s).
    /// Returns the number of newly created polygons.
    pub fn apply_polygons_merge(
        &mut self,
        poly_a_ref: (&str, u64),
        poly_b_ref: (&str, u64),
    ) -> Result<usize, AppError> {
        self.edit.polygons_tool.error_message = None;
        let (active_id, active_name, orig_pl_len) = self.active_layer_info_for_polygons()?;

        if poly_a_ref == poly_b_ref {
            return Err(self.record_polygons_error("Merge: pick two distinct closed polygons."));
        }

        let (poly_a, _) = self
            .read_visible_boundary_geometry(poly_a_ref.0, poly_a_ref.1)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;
        let (poly_b, _) = self
            .read_visible_boundary_geometry(poly_b_ref.0, poly_b_ref.1)
            .map_err(|e| self.record_polygons_error(e.to_string()))?;

        if !is_valid_closed_polygon(&poly_a) || !is_valid_closed_polygon(&poly_b) {
            return Err(
                self.record_polygons_error("Merge: both picked elements must be closed polygons.")
            );
        }

        let options = self.polygons_op_options();
        let use_first_plane = self.edit.polygons_tool.merge_use_first_plane;
        let pieces = merge_polygons_2d(&poly_a, &poly_b, use_first_plane, options)
            .map_err(|err| self.map_polygons_geom_error("Merge", err))?;

        if pieces.is_empty() {
            self.edit.polygons_tool.first_pick = None;
            let msg = "Merge: produced 0 polygons.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            self.edit.polygons_tool.step_prompt =
                polygons_tool_initial_prompt(EditTool::PolygonsMerge);
            return Ok(0);
        }

        let mut delete_ids = Vec::new();
        if self.edit.polygons_tool.delete_original_polygons {
            if poly_a_ref.0 == active_id {
                delete_ids.push(poly_a_ref.1);
            }
            if poly_b_ref.0 == active_id {
                delete_ids.push(poly_b_ref.1);
            }
        }

        let (style, metadata) = self.style_and_meta_from_ref_or_default(&active_id, poly_a_ref);
        let payload: Vec<_> = pieces
            .into_iter()
            .map(|p| (p, style.clone(), metadata.clone()))
            .collect();
        let created = self.commit_polygon_operation(
            "Merge Polygons".to_string(),
            &active_id,
            &active_name,
            orig_pl_len,
            &delete_ids,
            payload,
        )?;
        let count = created.len();
        self.edit.polygons_tool.first_pick = None;
        self.set_polygons_tool_prompt(format!(
            "Merge: created {count} polygon(s). {}",
            polygons_tool_initial_prompt(EditTool::PolygonsMerge)
        ));
        Ok(count)
    }

    /// Merge all currently selected closed polygons (`>= 2`) in the active edit layer
    /// in ONE atomic `EditChangeSet` and update selection to the newly created merged polygon(s).
    pub fn execute_polygons_merge_all_selected(&mut self) -> Result<usize, AppError> {
        self.edit.polygons_tool.error_message = None;
        let (active_id, active_name, orig_pl_len) = self.active_layer_info_for_polygons()?;

        let selected_ids = self.active_layer_selected_polyline_ids();
        let mut input_ids = Vec::new();
        let mut input_polys = Vec::new();
        let mut first_style: Option<CadEntityStyle> = None;
        let mut first_meta: Option<EntityMetadata> = None;

        for eid in selected_ids {
            if input_ids.contains(&eid) {
                continue;
            }
            let Ok((
                _,
                EntitySnapshot::Polyline {
                    polyline,
                    style,
                    metadata,
                },
            )) = self.capture_active_polyline_for_polygons(&active_id, eid)
            else {
                continue;
            };
            if is_valid_closed_polygon(&polyline) {
                if input_ids.is_empty() {
                    first_style = style;
                    first_meta = metadata;
                }
                input_ids.push(eid);
                input_polys.push(polyline);
            }
        }

        if input_polys.len() < 2 {
            return Err(self.record_polygons_error(format!(
                "Merge All Selected requires at least 2 selected closed polygons in the active edit layer (found {}).",
                input_polys.len()
            )));
        }

        let options = self.polygons_op_options();
        let pieces = merge_polygons_all_2d(&input_polys, options)
            .map_err(|err| self.map_polygons_geom_error("Merge All Selected", err))?;

        if pieces.is_empty() {
            let msg = "Merge All Selected: produced 0 polygons.".to_string();
            self.status_message = msg.clone();
            self.feedback.push(FeedbackLevel::Warn, msg);
            return Ok(0);
        }

        let delete_ids = if self.edit.polygons_tool.delete_original_polygons {
            input_ids
        } else {
            Vec::new()
        };

        let style = first_style.or_else(|| self.draw.build_polyline_style(true));
        let payload: Vec<_> = pieces
            .into_iter()
            .map(|p| (p, style.clone(), first_meta.clone()))
            .collect();
        let created = self.commit_polygon_operation(
            format!("Merge All Selected ({} polygons)", input_polys.len()),
            &active_id,
            &active_name,
            orig_pl_len,
            &delete_ids,
            payload,
        )?;
        let count = created.len();

        self.element_inspect.selected_elements = created
            .into_iter()
            .map(|eid| ViewportElementRef {
                layer_id: active_id.clone(),
                kind: InspectedElementKind::Polygon,
                element_id: eid,
            })
            .collect();
        self.sync_viewport_selection_overlay();

        let msg = format!(
            "Merge All Selected: merged {} polygon(s) into {count} polygon(s).",
            input_polys.len()
        );
        self.status_message = msg.clone();
        self.feedback.push(FeedbackLevel::Info, msg);
        Ok(count)
    }

    // -------------------------------------------------------------------------
    // Viewport Click Dispatch
    // -------------------------------------------------------------------------

    /// Handle left-click in viewport when an `Edit › Polygons` tool is active.
    pub fn polygons_tool_click_screen_f64(
        &mut self,
        sx: f64,
        sy: f64,
        vw: f64,
        vh: f64,
    ) -> Result<(), AppError> {
        let tool = self.edit.active_tool;
        if !tool.is_polygons_tool() {
            return Ok(());
        }
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Err(
                self.record_polygons_error("Start an edit session on a Hot .hvxgrp layer first.")
            );
        };

        match tool {
            EditTool::PolygonsBounding => {
                let seed_point = if let Some(picked) =
                    self.resolve_analyse_pick_screen_f64(sx, sy, vw, vh, SnapQueryMode::Auto)?
                {
                    picked.position
                } else {
                    let ray = self.camera.screen_to_world_ray(sx, sy, vw, vh)?;
                    let Some(p) = intersect_ray_plane_z0(ray)? else {
                        return Err(self.record_polygons_error(
                            "Bounding: could not project click onto Z=0 plane.",
                        ));
                    };
                    p
                };
                self.apply_polygons_bounding_at_point(seed_point)?;
                Ok(())
            }
            EditTool::PolygonsSplit => {
                let Some((lid, eid, poly)) =
                    self.pick_visible_boundary_at_screen(sx, sy, vw, vh)?
                else {
                    self.status_message =
                        "Polygon Split: no polyline/polygon found at click.".to_string();
                    return Ok(());
                };
                if let Some((splitter_lid, splitter_eid)) =
                    self.edit.polygons_tool.first_pick.clone()
                {
                    if lid != active_id {
                        return Err(self.record_polygons_error(
                            "Polygon Split (2/2): target polygon must belong to the active edit layer.",
                        ));
                    }
                    if !is_valid_closed_polygon(&poly) {
                        return Err(self.record_polygons_error(
                            "Polygon Split (2/2): target element must be a closed polygon.",
                        ));
                    }
                    self.apply_polygons_split((&splitter_lid, splitter_eid), eid)?;
                } else {
                    self.edit.polygons_tool.first_pick = Some((lid, eid));
                    self.edit.polygons_tool.error_message = None;
                    self.set_polygons_tool_prompt(format!(
                        "Polygon Split (2/2): Splitter #{eid} selected. Click closed target polygon in active edit layer (Q/Esc exit)."
                    ));
                }
                Ok(())
            }
            EditTool::PolygonsIntersect | EditTool::PolygonsExclude | EditTool::PolygonsMerge => {
                let Some((lid, eid, poly)) =
                    self.pick_visible_boundary_at_screen(sx, sy, vw, vh)?
                else {
                    self.status_message = format!(
                        "{}: no closed polygon found at click.",
                        polygons_tool_name(tool)
                    );
                    return Ok(());
                };
                if !is_valid_closed_polygon(&poly) {
                    return Err(self.record_polygons_error(format!(
                        "{}: picked element #{eid} is not a closed polygon.",
                        polygons_tool_name(tool)
                    )));
                }
                if let Some((first_lid, first_eid)) = self.edit.polygons_tool.first_pick.clone() {
                    if first_lid == lid && first_eid == eid {
                        return Err(self.record_polygons_error(format!(
                            "{}: pick a different closed polygon for step 2.",
                            polygons_tool_name(tool)
                        )));
                    }
                    match tool {
                        EditTool::PolygonsIntersect => {
                            self.apply_polygons_intersect((&first_lid, first_eid), (&lid, eid))?;
                        }
                        EditTool::PolygonsExclude => {
                            self.apply_polygons_exclude((&first_lid, first_eid), (&lid, eid))?;
                        }
                        EditTool::PolygonsMerge => {
                            self.apply_polygons_merge((&first_lid, first_eid), (&lid, eid))?;
                        }
                        _ => {}
                    }
                } else {
                    self.edit.polygons_tool.first_pick = Some((lid, eid));
                    self.edit.polygons_tool.error_message = None;
                    let step2 = match tool {
                        EditTool::PolygonsIntersect => format!(
                            "Intersect (2/2): Polygon #{eid} selected. Click second closed polygon (Esc exit)."
                        ),
                        EditTool::PolygonsExclude => format!(
                            "Exclude (2/2): Target #{eid} selected. Click exclusion closed polygon (Esc exit)."
                        ),
                        EditTool::PolygonsMerge => format!(
                            "Merge (2/2): First polygon #{eid} selected. Click second closed polygon (Esc exit)."
                        ),
                        _ => String::new(),
                    };
                    self.set_polygons_tool_prompt(step2);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
