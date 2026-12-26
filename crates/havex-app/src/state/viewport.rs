//! Multi-viewport CAD tab state (`Home › New › CAD`).
//!
//! Each open CAD tab (`CAD 1`, `CAD 2`, ...) owns an independent `Camera64`, pivot,
//! display toggles, Layer Tree membership & per-layer visibility, and group lists while
//! sharing the project's loaded surface/boundary data pool and GPU buffers (zero VRAM
//! duplication).

use std::collections::BTreeMap;

use havex_geom::Vec3;
use havex_render::{Camera64, LineKind, ProjectionMode};

use super::{boundary_vertex_key, surface_vertex_key, AppState, SelectedTreeItem};

/// Stable identifier for a 3D CAD viewport tab (`PanelTab::Viewport3D(id)`).
pub type CadViewportId = u64;

/// Default initial CAD viewport tab ID created on application startup.
pub const DEFAULT_CAD_VIEWPORT_ID: CadViewportId = 1;

/// Independent per-tab state for a 3D CAD viewport.
#[derive(Debug, Clone)]
pub struct CadViewportState {
    pub id: CadViewportId,
    pub title: String,
    pub camera: Camera64,
    pub pivot_world: Option<Vec3>,
    pub show_pivot_axis: bool,
    pub show_annotations: bool,
    pub show_vertices: bool,
    /// Surface layer IDs loaded in this CAD tab -> visible flag for this tab.
    pub surface_ids: BTreeMap<String, bool>,
    /// Boundary (CAD) layer IDs loaded in this CAD tab -> visible flag for this tab.
    pub boundary_ids: BTreeMap<String, bool>,
    /// Explicit CAD group names listed in this CAD tab's Layer Tree.
    pub cad_groups: Vec<String>,
    /// Explicit Surface group names listed in this CAD tab's Layer Tree.
    pub surface_groups: Vec<String>,
    /// Viewport display order for layers in this CAD tab.
    pub display_order: Vec<String>,
    pub selected_tree_item: Option<SelectedTreeItem>,
    pub selected_tree_items: Vec<SelectedTreeItem>,
    pub selection_anchor: Option<SelectedTreeItem>,
}

impl CadViewportState {
    pub fn new(id: CadViewportId, title: impl Into<String>, camera: Camera64) -> Self {
        Self {
            id,
            title: title.into(),
            camera,
            pivot_world: None,
            show_pivot_axis: false,
            show_annotations: false,
            show_vertices: false,
            surface_ids: BTreeMap::new(),
            boundary_ids: BTreeMap::new(),
            cad_groups: Vec::new(),
            surface_groups: Vec::new(),
            display_order: Vec::new(),
            selected_tree_item: None,
            selected_tree_items: Vec::new(),
            selection_anchor: None,
        }
    }
}

pub(crate) fn default_cad_camera(origin: [f64; 3]) -> Camera64 {
    Camera64::new(origin).unwrap_or(Camera64 {
        project_origin: origin,
        target_rtc: glam::DVec3::ZERO,
        distance: 500.0,
        yaw_rad: 0.0,
        pitch_rad: 35.0_f64.to_radians(),
        fov_y_rad: 45.0_f64.to_radians(),
        near: 0.5,
        far: 50_000.0,
        projection: ProjectionMode::Perspective,
    })
}

impl AppState {
    /// Return the display title for a CAD viewport tab ID (e.g. `"CAD 1"`).
    pub fn cad_viewport_title(&self, id: CadViewportId) -> String {
        self.viewports
            .iter()
            .find(|v| v.id == id)
            .map(|v| v.title.clone())
            .unwrap_or_else(|| format!("CAD {id}"))
    }

    /// Return the active CAD viewport's title, if any CAD tab is open.
    pub fn active_cad_viewport_title(&self) -> Option<String> {
        let id = self.active_viewport_id?;
        Some(self.cad_viewport_title(id))
    }

    /// Return all currently open CAD viewport IDs and titles in creation order.
    pub fn open_cad_viewports(&self) -> Vec<(CadViewportId, String)> {
        self.viewports
            .iter()
            .map(|v| (v.id, v.title.clone()))
            .collect()
    }

    /// Check whether any CAD viewport OTHER than the active one claims `layer_id`.
    fn is_surface_claimed_by_other_viewport(&self, layer_id: &str) -> bool {
        self.viewports.iter().any(|vp| {
            Some(vp.id) != self.active_viewport_id && vp.surface_ids.contains_key(layer_id)
        })
    }

    /// Check whether any CAD viewport OTHER than the active one claims `layer_id`.
    fn is_boundary_claimed_by_other_viewport(&self, layer_id: &str) -> bool {
        self.viewports.iter().any(|vp| {
            Some(vp.id) != self.active_viewport_id && vp.boundary_ids.contains_key(layer_id)
        })
    }

    /// Check whether a surface layer belongs to the currently active CAD viewport.
    ///
    /// Layers not yet claimed by any other viewport automatically belong to the active
    /// viewport so existing single-viewport flows and tests remain 100% compatible.
    pub fn is_surface_in_active_viewport(&self, layer_id: &str) -> bool {
        let Some(active_id) = self.active_viewport_id else {
            return false;
        };
        if let Some(vp) = self.viewports.iter().find(|v| v.id == active_id) {
            if vp.surface_ids.contains_key(layer_id) {
                return true;
            }
        }
        !self.is_surface_claimed_by_other_viewport(layer_id)
    }

    /// Check whether a CAD boundary layer belongs to the currently active CAD viewport.
    pub fn is_boundary_in_active_viewport(&self, layer_id: &str) -> bool {
        let Some(active_id) = self.active_viewport_id else {
            return false;
        };
        if let Some(vp) = self.viewports.iter().find(|v| v.id == active_id) {
            if vp.boundary_ids.contains_key(layer_id) {
                return true;
            }
        }
        !self.is_boundary_claimed_by_other_viewport(layer_id)
    }

    /// Count of surfaces belonging to the currently active CAD viewport.
    pub fn active_viewport_surface_count(&self) -> usize {
        self.surfaces
            .iter()
            .filter(|s| self.is_surface_in_active_viewport(&s.id))
            .count()
    }

    /// Count of CAD layers belonging to the currently active CAD viewport.
    pub fn active_viewport_boundary_count(&self) -> usize {
        self.boundaries
            .iter()
            .filter(|b| self.is_boundary_in_active_viewport(&b.id))
            .count()
    }

    /// Register a surface ID as belonging to the active CAD viewport.
    pub fn register_surface_in_active_viewport(&mut self, layer_id: &str, visible: bool) {
        let Some(active_id) = self.active_viewport_id else {
            return;
        };
        if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
            vp.surface_ids.insert(layer_id.to_string(), visible);
        }
    }

    /// Register a CAD boundary ID as belonging to the active CAD viewport.
    pub fn register_boundary_in_active_viewport(&mut self, layer_id: &str, visible: bool) {
        let Some(active_id) = self.active_viewport_id else {
            return;
        };
        if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
            vp.boundary_ids.insert(layer_id.to_string(), visible);
        }
    }

    /// Remove a deleted surface ID from all CAD viewports.
    pub(crate) fn remove_surface_from_all_viewports(&mut self, layer_id: &str) {
        for vp in &mut self.viewports {
            vp.surface_ids.remove(layer_id);
            vp.display_order.retain(|id| id != layer_id);
        }
    }

    /// Remove a deleted boundary ID from all CAD viewports.
    pub(crate) fn remove_boundary_from_all_viewports(&mut self, layer_id: &str) {
        for vp in &mut self.viewports {
            vp.boundary_ids.remove(layer_id);
            vp.display_order.retain(|id| id != layer_id);
        }
    }

    /// Snapshot live `AppState` viewport fields into the currently active `CadViewportState`.
    pub fn snapshot_active_viewport(&mut self) {
        let Some(active_id) = self.active_viewport_id else {
            return;
        };
        let active_surfaces: BTreeMap<String, bool> = self
            .surfaces
            .iter()
            .filter(|s| self.is_surface_in_active_viewport(&s.id))
            .map(|s| (s.id.clone(), s.visible))
            .collect();
        let active_boundaries: BTreeMap<String, bool> = self
            .boundaries
            .iter()
            .filter(|b| self.is_boundary_in_active_viewport(&b.id))
            .map(|b| (b.id.clone(), b.visible))
            .collect();

        if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
            vp.camera = self.camera.clone();
            vp.pivot_world = self.pivot_world;
            vp.show_pivot_axis = self.show_pivot_axis;
            vp.show_annotations = self.show_annotations;
            vp.show_vertices = self.show_vertices;
            vp.surface_ids = active_surfaces;
            vp.boundary_ids = active_boundaries;
            vp.cad_groups = self.cad_groups.clone();
            vp.surface_groups = self.surface_groups.clone();
            vp.display_order = self.display_order.clone();
            vp.selected_tree_item = self.selected_tree_item.clone();
            vp.selected_tree_items = self.selected_tree_items.clone();
            vp.selection_anchor = self.selection_anchor.clone();
        }
    }

    /// Synchronize GPU layer manager visibility flags (`mesh`, `line`, `point`, `vertex`)
    /// to match the current `visible` flags of `self.surfaces` and `self.boundaries`.
    pub fn sync_all_gpu_layer_visibility(&mut self) {
        let show_vertices = self.show_vertices;
        for surf in &self.surfaces {
            let _ = self.mesh_manager.set_visibility(&surf.id, surf.visible);
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::Wireframe,
                surf.visible && surf.show_wireframe,
            );
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::Breaklines,
                surf.visible && surf.show_breaklines,
            );
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::ContourMajor,
                surf.visible && surf.show_contours,
            );
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::ContourMinor,
                surf.visible && surf.show_contours,
            );
            let _ = self
                .vertex_manager
                .set_visibility(&surface_vertex_key(&surf.id), show_vertices && surf.visible);
        }
        for bnd in &self.boundaries {
            let _ = self.mesh_manager.set_visibility(&bnd.id, bnd.visible);
            let _ = self
                .line_manager
                .set_visibility(&bnd.id, LineKind::Boundary, bnd.visible);
            let _ = self.point_manager.set_visibility(&bnd.id, bnd.visible);
            let _ = self
                .vertex_manager
                .set_visibility(&boundary_vertex_key(&bnd.id), show_vertices && bnd.visible);
        }
    }

    /// Temporarily apply another (inactive split) CAD viewport's visibility flags to the GPU
    /// layer managers and return its `(Camera64, show_vertices)` for offscreen rendering.
    ///
    /// Call [`Self::sync_all_gpu_layer_visibility`] after rendering to restore the active tab.
    pub fn prepare_inactive_viewport_for_render(
        &mut self,
        id: CadViewportId,
    ) -> Option<(Camera64, bool)> {
        let vp = self.viewports.iter().find(|v| v.id == id)?.clone();
        for surf in &self.surfaces {
            let vis = vp.surface_ids.get(&surf.id).copied().unwrap_or(false);
            let _ = self.mesh_manager.set_visibility(&surf.id, vis);
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::Wireframe,
                vis && surf.show_wireframe,
            );
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::Breaklines,
                vis && surf.show_breaklines,
            );
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::ContourMajor,
                vis && surf.show_contours,
            );
            let _ = self.line_manager.set_visibility(
                &surf.id,
                LineKind::ContourMinor,
                vis && surf.show_contours,
            );
            let _ = self
                .vertex_manager
                .set_visibility(&surface_vertex_key(&surf.id), vp.show_vertices && vis);
        }
        for bnd in &self.boundaries {
            let vis = vp.boundary_ids.get(&bnd.id).copied().unwrap_or(false);
            let _ = self.mesh_manager.set_visibility(&bnd.id, vis);
            let _ = self
                .line_manager
                .set_visibility(&bnd.id, LineKind::Boundary, vis);
            let _ = self.point_manager.set_visibility(&bnd.id, vis);
            let _ = self
                .vertex_manager
                .set_visibility(&boundary_vertex_key(&bnd.id), vp.show_vertices && vis);
        }
        Some((vp.camera, vp.show_vertices))
    }

    /// Clear transient viewport-local gesture/hover state when switching tabs.
    fn clear_transient_viewport_interaction(&mut self) {
        self.is_orbiting = false;
        self.zoom_window_start = None;
        self.draw_box_start = None;
        self.pick_box_drag = None;
        self.hover_pick = None;
        self.last_click_pick = None;
    }

    /// Create a new empty CAD viewport tab (`CAD N`) and switch to it.
    pub fn new_cad_viewport(&mut self) -> CadViewportId {
        self.snapshot_active_viewport();

        let id = self.next_viewport_id;
        self.next_viewport_id = self.next_viewport_id.saturating_add(1);
        let title = format!("CAD {id}");
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let cam = default_cad_camera(origin);
        self.viewports
            .push(CadViewportState::new(id, title.clone(), cam));
        self.switch_active_viewport(id);
        self.status_message = format!("Opened new CAD viewport '{title}'.");
        id
    }

    /// Switch the active CAD viewport to `id`, snapshotting the previous tab and restoring `id`.
    pub fn switch_active_viewport(&mut self, id: CadViewportId) -> bool {
        if self.active_viewport_id == Some(id) {
            return true;
        }
        if !self.viewports.iter().any(|v| v.id == id) {
            return false;
        }

        self.snapshot_active_viewport();
        let Some(target) = self.viewports.iter().find(|v| v.id == id).cloned() else {
            return false;
        };

        self.active_viewport_id = Some(id);
        self.camera = target.camera;
        self.pivot_world = target.pivot_world;
        self.show_pivot_axis = target.show_pivot_axis;
        self.show_annotations = target.show_annotations;
        self.show_vertices = target.show_vertices;
        self.cad_groups = target.cad_groups;
        self.surface_groups = target.surface_groups;
        self.display_order = target.display_order;
        self.selected_tree_item = target.selected_tree_item;
        self.selected_tree_items = target.selected_tree_items;
        self.selection_anchor = target.selection_anchor;

        for surf in &mut self.surfaces {
            surf.visible = target.surface_ids.get(&surf.id).copied().unwrap_or(false);
        }
        for bnd in &mut self.boundaries {
            bnd.visible = target.boundary_ids.get(&bnd.id).copied().unwrap_or(false);
        }

        self.clear_transient_viewport_interaction();
        self.sync_all_gpu_layer_visibility();
        true
    }

    /// Check whether closing CAD viewport `id` is permitted right now.
    ///
    /// Closing is blocked if `id` owns an active edit session with unsaved edits so the
    /// user never loses work silently.
    pub fn can_close_cad_viewport(&self, id: CadViewportId) -> Result<(), String> {
        if self.edit.owner_viewport_id == Some(id) {
            if let Some(layer_id) = self.edit.active_layer_id.as_deref() {
                if self.is_layer_edit_dirty(layer_id) {
                    let title = self.cad_viewport_title(id);
                    return Err(format!(
                        "Cannot close '{title}' while its active edit session has unsaved edits. Save or Discard edits first."
                    ));
                }
            }
        }
        Ok(())
    }

    /// Close CAD viewport `id`, cleaning up its tab state and switching to another open tab
    /// (or leaving 0 open CAD tabs if it was the last one).
    ///
    /// Returns `false` if closing is blocked (e.g. unsaved edit session).
    pub fn close_cad_viewport(&mut self, id: CadViewportId) -> bool {
        if let Err(msg) = self.can_close_cad_viewport(id) {
            self.status_message = msg.clone();
            self.last_error = Some(msg);
            return false;
        }

        // If this tab owns a clean edit session, stop it cleanly before closing.
        if self.edit.owner_viewport_id == Some(id) {
            let _ = self.stop_edit_session();
        }

        let was_active = self.active_viewport_id == Some(id);
        let closed_title = self.cad_viewport_title(id);
        let Some(pos) = self.viewports.iter().position(|v| v.id == id) else {
            return false;
        };
        self.viewports.remove(pos);

        if was_active {
            self.active_viewport_id = None;
            if let Some(next_id) = self
                .viewports
                .get(pos.saturating_sub(1))
                .or_else(|| self.viewports.first())
                .map(|v| v.id)
            {
                self.switch_active_viewport(next_id);
            } else {
                // No CAD tabs open: hide everything in the live view until user opens New CAD.
                self.cad_groups.clear();
                self.surface_groups.clear();
                self.display_order.clear();
                self.clear_tree_selection();
                for surf in &mut self.surfaces {
                    surf.visible = false;
                }
                for bnd in &mut self.boundaries {
                    bnd.visible = false;
                }
                self.clear_transient_viewport_interaction();
                self.sync_all_gpu_layer_visibility();
            }
        }

        self.status_message = format!("Closed CAD viewport '{closed_title}'.");
        true
    }

    /// Unload all layers belonging to the active CAD viewport.
    ///
    /// If only one CAD viewport is open, performs a full [`Self::unload_all`]. When multiple
    /// CAD viewports are open, layers shared with other tabs are only detached from the active
    /// tab while unshared layers are unloaded from RAM/VRAM.
    pub fn unload_active_viewport(&mut self) {
        if self.viewports.len() <= 1 {
            self.unload_all();
            return;
        }
        let Some(active_id) = self.active_viewport_id else {
            return;
        };

        let surf_ids: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| self.is_surface_in_active_viewport(&s.id))
            .map(|s| s.id.clone())
            .collect();
        let bnd_ids: Vec<String> = self
            .boundaries
            .iter()
            .filter(|b| self.is_boundary_in_active_viewport(&b.id))
            .map(|b| b.id.clone())
            .collect();

        let mut detached_or_unloaded = 0usize;
        for sid in surf_ids {
            if self.is_surface_claimed_by_other_viewport(&sid) {
                if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
                    vp.surface_ids.remove(&sid);
                }
                if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == sid) {
                    surf.visible = false;
                }
                detached_or_unloaded += 1;
            } else if self.unload_surface(&sid).is_ok() {
                detached_or_unloaded += 1;
            }
        }
        for bid in bnd_ids {
            if self.is_boundary_claimed_by_other_viewport(&bid) {
                if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
                    vp.boundary_ids.remove(&bid);
                }
                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == bid) {
                    bnd.visible = false;
                }
                detached_or_unloaded += 1;
            } else if self.unload_boundary(&bid).is_ok() {
                detached_or_unloaded += 1;
            }
        }

        self.cad_groups.clear();
        self.surface_groups.clear();
        self.display_order.clear();
        self.clear_tree_selection();
        if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
            vp.surface_ids.clear();
            vp.boundary_ids.clear();
            vp.cad_groups.clear();
            vp.surface_groups.clear();
            vp.display_order.clear();
        }
        self.sync_all_gpu_layer_visibility();
        self.status_message = format!(
            "Cleared {detached_or_unloaded} layer(s) from '{}'.",
            self.cad_viewport_title(active_id)
        );
    }

    /// Detach a single surface from the active CAD viewport (or fully unload it if unshared).
    pub fn unload_surface_from_active_viewport(
        &mut self,
        layer_id: &str,
    ) -> Result<String, super::AppError> {
        if self.viewports.len() > 1 && self.is_surface_claimed_by_other_viewport(layer_id) {
            let name = self
                .surfaces
                .iter()
                .find(|s| s.id == layer_id)
                .map(|s| s.name.clone())
                .ok_or_else(|| super::AppError::LayerNotFound(layer_id.to_string()))?;
            if let Some(active_id) = self.active_viewport_id {
                if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
                    vp.surface_ids.remove(layer_id);
                    vp.display_order.retain(|id| id != layer_id);
                }
            }
            if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == layer_id) {
                surf.visible = false;
            }
            self.display_order.retain(|id| id != layer_id);
            self.remove_tree_item_from_selection(&SelectedTreeItem::Surface(layer_id.to_string()));
            self.sync_all_gpu_layer_visibility();
            self.status_message = format!("Removed surface '{name}' from active CAD viewport.");
            return Ok(name);
        }
        self.unload_surface(layer_id)
    }

    /// Detach a single CAD layer from the active CAD viewport (or fully unload it if unshared).
    pub fn unload_boundary_from_active_viewport(
        &mut self,
        layer_id: &str,
    ) -> Result<String, super::AppError> {
        if self.viewports.len() > 1 && self.is_boundary_claimed_by_other_viewport(layer_id) {
            let name = self
                .boundaries
                .iter()
                .find(|b| b.id == layer_id)
                .map(|b| b.name.clone())
                .ok_or_else(|| super::AppError::LayerNotFound(layer_id.to_string()))?;
            if let Some(active_id) = self.active_viewport_id {
                if let Some(vp) = self.viewports.iter_mut().find(|v| v.id == active_id) {
                    vp.boundary_ids.remove(layer_id);
                    vp.display_order.retain(|id| id != layer_id);
                }
            }
            if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == layer_id) {
                bnd.visible = false;
            }
            self.display_order.retain(|id| id != layer_id);
            self.remove_tree_item_from_selection(&SelectedTreeItem::CadLayer(layer_id.to_string()));
            self.sync_all_gpu_layer_visibility();
            self.status_message = format!("Removed CAD layer '{name}' from active CAD viewport.");
            return Ok(name);
        }
        self.unload_boundary(layer_id)
    }

    /// Whether editing/drawing on the active edit session is allowed in the currently active CAD tab.
    ///
    /// Returns `true` when no edit session is active, or when the active CAD tab is the one that
    /// owns the edit session. Returns `false` when viewing a different CAD tab while an edit
    /// session is active elsewhere (safe isolation).
    pub fn is_edit_allowed_in_active_viewport(&self) -> bool {
        if self.edit.active_layer_id.is_none() {
            return true;
        }
        match (self.edit.owner_viewport_id, self.active_viewport_id) {
            (Some(owner), Some(active)) => owner == active,
            (Some(_), None) => false,
            (None, _) => true,
        }
    }

    /// If an edit session is active in a DIFFERENT CAD tab than the currently active one,
    /// return that owning tab's title (e.g. `"CAD 1"`).
    pub fn active_edit_foreign_viewport_title(&self) -> Option<String> {
        self.edit.active_layer_id.as_ref()?;
        let owner = self.edit.owner_viewport_id?;
        if self.active_viewport_id == Some(owner) {
            return None;
        }
        Some(self.cad_viewport_title(owner))
    }
}
