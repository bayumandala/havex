//! Storage mutation operations for AppState: safe delete, Project Trash, layer/group transfer, rename, and cold index refresh.

use super::*;

impl AppState {
    /// Returns `true` if `path` is an internal project container file with `expected_ext`
    /// (`"hvxgrp"` or `"hvxsfc"`). External files outside the project folder and `.dgn` files
    /// ALWAYS return `false`.
    fn is_internal_deletable_path(&self, path: &Path, expected_ext: &str) -> bool {
        if path_has_ext(path, "dgn") || !path_has_ext(path, expected_ext) {
            return false;
        }
        let Some(ref root) = self.project_dir else {
            return false;
        };
        matches!(
            classify_path_against_project_root(root, path),
            AssetOrigin::Internal { .. }
        )
    }

    /// Synchronously refresh `workspace_entries` and `trash_list` after an immediate on-disk
    /// file mutation (delete, trash, restore, or rename of `.hvxgrp` / `.hvxsfc`).
    pub(super) fn refresh_workspace_entries_sync(&mut self) {
        if let Some(ref root) = self.project_dir {
            if let Ok(entries) = list_project_workspace_entries(root, self.project_mode) {
                self.workspace_entries = entries;
            }
        }
        self.refresh_trash_list_sync();
    }

    /// Synchronously refresh the cached `Project Explorer › Trash` listing from `<project_root>/.havex/trash/`.
    pub fn refresh_trash_list_sync(&mut self) {
        if let Some(ref root) = self.project_dir {
            match list_trash(root) {
                Ok(list) => self.trash_list = list,
                Err(_) => self.trash_list = TrashListResult::default(),
            }
        } else {
            self.trash_list = TrashListResult::default();
        }
    }

    /// Resolve the internal `.hvxgrp` container file for a CAD group if it is eligible for disk deletion.
    /// Returns `None` for `[External]` groups, `.dgn` files, or standalone files outside a project folder.
    pub fn resolve_deletable_cad_group_hvxgrp(&self, group_name: &str) -> Option<PathBuf> {
        let members: Vec<&BoundaryLayerState> = self
            .boundaries
            .iter()
            .filter(|b| b.resolved_file_group() == group_name)
            .collect();
        if members.iter().any(|b| {
            b.is_external()
                || b.cold_source.is_some()
                || b.source_path
                    .as_deref()
                    .is_some_and(|p| path_has_ext(p, "dgn"))
        }) {
            return None;
        }
        for bnd in &members {
            if let Some(ref cold) = bnd.hvxgrp_cold_source {
                if self.is_internal_deletable_path(&cold.path, "hvxgrp") && cold.path.is_file() {
                    return Some(cold.path.clone());
                }
            }
            if let Some(ref path) = bnd.source_path {
                if self.is_internal_deletable_path(path, "hvxgrp") && path.is_file() {
                    return Some(path.clone());
                }
            }
        }
        if let Some(ref root) = self.project_dir {
            let trimmed = group_name.trim();
            if !trimmed.is_empty() {
                let file_name = if trimmed.to_ascii_lowercase().ends_with(".hvxgrp") {
                    trimmed.to_string()
                } else {
                    format!("{trimmed}.hvxgrp")
                };
                let candidate = root.join(PROJECT_GROUP_DIR).join(file_name);
                if self.is_internal_deletable_path(&candidate, "hvxgrp") && candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// Resolve the internal `.hvxgrp` container file and layer name for a CAD layer if eligible for disk deletion.
    /// Returns `None` for `[External]` layers, `.dgn` files, or standalone layers outside a project folder.
    pub fn resolve_deletable_cad_layer_hvxgrp(
        &self,
        boundary_id: &str,
    ) -> Option<(PathBuf, String)> {
        let bnd = self.boundaries.iter().find(|b| b.id == boundary_id)?;
        if bnd.is_external()
            || bnd.cold_source.is_some()
            || bnd
                .source_path
                .as_deref()
                .is_some_and(|p| path_has_ext(p, "dgn"))
        {
            return None;
        }
        if let Some(ref cold) = bnd.hvxgrp_cold_source {
            if self.is_internal_deletable_path(&cold.path, "hvxgrp") && cold.path.is_file() {
                return Some((cold.path.clone(), cold.entry.name.clone()));
            }
        }
        None
    }

    /// Resolve the internal `.hvxsfc` container file for a Surface group if it is eligible for disk deletion.
    /// Returns `None` for `[External]` surface groups or standalone files outside a project folder.
    pub fn resolve_deletable_surface_group_hvxsfc(&self, group_name: &str) -> Option<PathBuf> {
        let members: Vec<&SurfaceLayerState> = self
            .surfaces
            .iter()
            .filter(|s| s.resolved_group_name() == group_name)
            .collect();
        if members.iter().any(|s| s.is_external()) {
            return None;
        }
        for surf in &members {
            if let Some(ref cold) = surf.hvxsfc_cold_source {
                if self.is_internal_deletable_path(&cold.path, "hvxsfc") && cold.path.is_file() {
                    return Some(cold.path.clone());
                }
            }
            if let Some(ref path) = surf.source_path {
                if self.is_internal_deletable_path(path, "hvxsfc") && path.is_file() {
                    return Some(path.clone());
                }
            }
        }
        if let Some(ref root) = self.project_dir {
            let trimmed = group_name.trim();
            if !trimmed.is_empty() {
                let file_name = if trimmed.to_ascii_lowercase().ends_with(".hvxsfc") {
                    trimmed.to_string()
                } else {
                    format!("{trimmed}.hvxsfc")
                };
                let candidate = root.join(PROJECT_SURFACE_DIR).join(file_name);
                if self.is_internal_deletable_path(&candidate, "hvxsfc") && candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// Resolve the internal `.hvxsfc` container file and surface name for a Surface if eligible for disk deletion.
    /// Returns `None` for `[External]` surfaces or standalone files outside a project folder.
    pub fn resolve_deletable_surface_hvxsfc(&self, surface_id: &str) -> Option<(PathBuf, String)> {
        let surf = self.surfaces.iter().find(|s| s.id == surface_id)?;
        if surf.is_external() {
            return None;
        }
        if let Some(ref cold) = surf.hvxsfc_cold_source {
            if self.is_internal_deletable_path(&cold.path, "hvxsfc") && cold.path.is_file() {
                return Some((cold.path.clone(), cold.entry.name.clone()));
            }
        }
        None
    }

    /// Open the confirmation modal to delete a CAD group (and its internal `.hvxgrp` file if present).
    /// External and `.dgn` groups are never deleted from disk — they are unloaded from the Layer Tree only.
    pub fn request_delete_cad_group(&mut self, group_name: &str) {
        if self
            .ensure_cad_group_not_edit_locked(group_name, "delete")
            .is_err()
        {
            return;
        }
        let layer_count = self
            .boundaries
            .iter()
            .filter(|b| b.resolved_file_group() == group_name)
            .count();
        if let Some(file_path) = self.resolve_deletable_cad_group_hvxgrp(group_name) {
            self.delete_confirm_modal = Some(DeleteConfirmModalState {
                target: DeleteConfirmTarget::CadGroup {
                    group_name: group_name.to_string(),
                    file_path: Some(file_path),
                    layer_count,
                },
            });
        } else {
            self.unload_cad_file_group(group_name);
            self.mark_project_dirty();
        }
    }

    /// Open the confirmation modal to delete a CAD layer from its internal `.hvxgrp` container.
    /// External, `.dgn`, and standalone layers are unloaded from the Layer Tree without touching disk.
    pub fn request_delete_cad_layer(&mut self, boundary_id: &str) {
        if self
            .ensure_cad_layer_not_edit_locked(boundary_id, "delete")
            .is_err()
        {
            return;
        }
        if let Some((file_path, layer_name)) = self.resolve_deletable_cad_layer_hvxgrp(boundary_id)
        {
            self.delete_confirm_modal = Some(DeleteConfirmModalState {
                target: DeleteConfirmTarget::CadLayer {
                    boundary_id: boundary_id.to_string(),
                    layer_name,
                    file_path,
                },
            });
        } else if let Err(err) = self.unload_boundary(boundary_id) {
            self.last_error = Some(err.to_string());
        }
    }

    /// Open the confirmation modal to delete a Surface group (and its internal `.hvxsfc` file if present).
    /// External surface groups are never deleted from disk — they are unloaded from the Layer Tree only.
    pub fn request_delete_surface_group(&mut self, group_name: &str) {
        let surface_count = self
            .surfaces
            .iter()
            .filter(|s| s.resolved_group_name() == group_name)
            .count();
        if let Some(file_path) = self.resolve_deletable_surface_group_hvxsfc(group_name) {
            self.delete_confirm_modal = Some(DeleteConfirmModalState {
                target: DeleteConfirmTarget::SurfaceGroup {
                    group_name: group_name.to_string(),
                    file_path: Some(file_path),
                    surface_count,
                },
            });
        } else {
            self.unload_surface_group(group_name);
            self.mark_project_dirty();
        }
    }

    /// Open the confirmation modal to delete a Surface from its internal `.hvxsfc` container.
    /// External and standalone surfaces are unloaded from the Layer Tree without touching disk.
    pub fn request_delete_surface(&mut self, surface_id: &str) {
        if let Some((file_path, surface_name)) = self.resolve_deletable_surface_hvxsfc(surface_id) {
            self.delete_confirm_modal = Some(DeleteConfirmModalState {
                target: DeleteConfirmTarget::Surface {
                    surface_id: surface_id.to_string(),
                    surface_name,
                    file_path,
                },
            });
        } else if let Err(err) = self.unload_surface(surface_id) {
            self.last_error = Some(err.to_string());
        }
    }

    /// Request bulk deletion for a homogeneous list of Layer Tree items.
    ///
    /// Guards:
    /// - Rejects empty or heterogeneous (mixed-kind) batches.
    /// - Blocks deletion if any item is `[External]` Read-Only (locked); use Unload instead.
    /// - Internal `.hvxgrp` / `.hvxsfc` items require explicit modal confirmation (`DeleteConfirmTarget::Batch`).
    /// - Non-disk-backed items are unloaded immediately with full state and VRAM cleanup.
    pub fn request_delete_tree_items(
        &mut self,
        items: &[SelectedTreeItem],
    ) -> Result<(), AppError> {
        let Some(first) = items.first() else {
            return Err(AppError::InvalidParameter(
                "no Layer Tree items selected".to_string(),
            ));
        };
        let kind = first.kind();
        let mut deduped: Vec<SelectedTreeItem> = Vec::with_capacity(items.len());
        for item in items {
            if item.kind() != kind {
                return Err(AppError::InvalidParameter(
                    "bulk delete requires homogeneous selection of the same kind".to_string(),
                ));
            }
            if !deduped.contains(item) {
                deduped.push(item.clone());
            }
        }

        if deduped
            .iter()
            .any(|item| self.is_tree_item_read_only_external(item))
        {
            return Err(AppError::InvalidParameter(
                "cannot delete: selection contains [External] Read-Only item(s) — unlock or use Unload instead".to_string(),
            ));
        }

        if deduped.len() == 1 {
            match &deduped[0] {
                SelectedTreeItem::CadFile(g) => self.request_delete_cad_group(g),
                SelectedTreeItem::CadLayer(id) => self.request_delete_cad_layer(id),
                SelectedTreeItem::SurfaceGroup(g) => self.request_delete_surface_group(g),
                SelectedTreeItem::Surface(id) => self.request_delete_surface(id),
            }
            return Ok(());
        }

        let mut disk_items: Vec<DeleteConfirmTarget> = Vec::new();
        let mut memory_items: Vec<SelectedTreeItem> = Vec::new();

        for item in &deduped {
            match item {
                SelectedTreeItem::CadFile(group_name) => {
                    if let Some(file_path) = self.resolve_deletable_cad_group_hvxgrp(group_name) {
                        let layer_count = self
                            .boundaries
                            .iter()
                            .filter(|b| b.resolved_file_group() == *group_name)
                            .count();
                        disk_items.push(DeleteConfirmTarget::CadGroup {
                            group_name: group_name.clone(),
                            file_path: Some(file_path),
                            layer_count,
                        });
                    } else {
                        memory_items.push(item.clone());
                    }
                }
                SelectedTreeItem::CadLayer(boundary_id) => {
                    if let Some((file_path, layer_name)) =
                        self.resolve_deletable_cad_layer_hvxgrp(boundary_id)
                    {
                        disk_items.push(DeleteConfirmTarget::CadLayer {
                            boundary_id: boundary_id.clone(),
                            layer_name,
                            file_path,
                        });
                    } else {
                        memory_items.push(item.clone());
                    }
                }
                SelectedTreeItem::SurfaceGroup(group_name) => {
                    if let Some(file_path) = self.resolve_deletable_surface_group_hvxsfc(group_name)
                    {
                        let surface_count = self
                            .surfaces
                            .iter()
                            .filter(|s| s.resolved_group_name() == *group_name)
                            .count();
                        disk_items.push(DeleteConfirmTarget::SurfaceGroup {
                            group_name: group_name.clone(),
                            file_path: Some(file_path),
                            surface_count,
                        });
                    } else {
                        memory_items.push(item.clone());
                    }
                }
                SelectedTreeItem::Surface(surface_id) => {
                    if let Some((file_path, surface_name)) =
                        self.resolve_deletable_surface_hvxsfc(surface_id)
                    {
                        disk_items.push(DeleteConfirmTarget::Surface {
                            surface_id: surface_id.clone(),
                            surface_name,
                            file_path,
                        });
                    } else {
                        memory_items.push(item.clone());
                    }
                }
            }
        }

        if !disk_items.is_empty() {
            self.delete_confirm_modal = Some(DeleteConfirmModalState {
                target: DeleteConfirmTarget::Batch {
                    kind,
                    disk_items,
                    memory_items,
                },
            });
            self.last_error = None;
            return Ok(());
        }

        let removed = self.unload_tree_items_batch(&memory_items)?;
        self.status_message = format!("Deleted {removed} {}.", kind.plural_label());
        self.mark_project_dirty();
        self.last_error = None;
        Ok(())
    }

    /// Request bulk deletion for the active Layer Tree selection.
    pub fn request_delete_selected_tree_items(&mut self) -> Result<(), AppError> {
        let items = self.active_tree_selection();
        self.request_delete_tree_items(&items)
    }

    /// Non-destructively unload a homogeneous batch of Layer Tree items (never touches disk files),
    /// releasing all GPU mesh/line/point VRAM and cleaning up stale references.
    pub fn unload_tree_items_batch(
        &mut self,
        items: &[SelectedTreeItem],
    ) -> Result<usize, AppError> {
        let Some(first) = items.first() else {
            return Ok(0);
        };
        let kind = first.kind();
        let mut deduped: Vec<SelectedTreeItem> = Vec::with_capacity(items.len());
        for item in items {
            if item.kind() != kind {
                return Err(AppError::InvalidParameter(
                    "bulk unload requires homogeneous selection of the same kind".to_string(),
                ));
            }
            if !deduped.contains(item) {
                deduped.push(item.clone());
            }
        }

        let mut removed = 0usize;
        for item in &deduped {
            match item {
                SelectedTreeItem::CadFile(group_name) => {
                    self.unload_cad_file_group(group_name);
                    removed += 1;
                }
                SelectedTreeItem::CadLayer(boundary_id) => {
                    if self.unload_boundary(boundary_id).is_ok() {
                        removed += 1;
                    }
                }
                SelectedTreeItem::SurfaceGroup(group_name) => {
                    self.unload_surface_group(group_name);
                    removed += 1;
                }
                SelectedTreeItem::Surface(surface_id) => {
                    if self.unload_surface(surface_id).is_ok() {
                        removed += 1;
                    }
                }
            }
        }
        self.status_message = format!("Unloaded {removed} {}.", kind.plural_label());
        self.mark_project_dirty();
        self.last_error = None;
        Ok(removed)
    }

    fn execute_delete_confirm_target(
        &mut self,
        target: DeleteConfirmTarget,
    ) -> Result<(), AppError> {
        match target {
            DeleteConfirmTarget::CadGroup {
                group_name,
                file_path,
                ..
            } => {
                self.ensure_cad_group_not_edit_locked(&group_name, "delete")?;
                // Disk-before-memory (`DEC-018`): move container to Project Trash before unloading.
                let trashed_disk = if let Some(path) = file_path {
                    if self.is_internal_deletable_path(&path, "hvxgrp") && path.is_file() {
                        if let Some(project_root) = self.project_dir.clone() {
                            let expected_fp = self.loaded_file_fingerprints.get(&path).cloned();
                            trash_container_file(
                                &project_root,
                                &path,
                                TrashItemKind::CadGroupFile,
                                &group_name,
                                expected_fp.as_ref(),
                            )
                            .map_err(|err| self.handle_mutation_io_error(err))?;
                        } else {
                            std::fs::remove_file(&path).map_err(IoError::Io)?;
                        }
                        self.loaded_file_fingerprints.remove(&path);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                self.unload_cad_file_group(&group_name);
                if trashed_disk {
                    self.refresh_workspace_entries_sync();
                    self.status_message = format!(
                        "Moved '{group_name}' to Trash — restore from Project Explorer › Trash."
                    );
                } else {
                    self.status_message = format!("Removed CAD group '{group_name}' from session.");
                }
                self.mark_project_dirty();
            }
            DeleteConfirmTarget::CadLayer { boundary_id, .. } => {
                let removed = self.delete_cad_layer_and_persist(&boundary_id)?;
                self.status_message =
                    format!("Moved '{removed}' to Trash — restore from Project Explorer › Trash.");
            }
            DeleteConfirmTarget::SurfaceGroup {
                group_name,
                file_path,
                ..
            } => {
                // Disk-before-memory (`DEC-018`): move container to Project Trash before unloading.
                let trashed_disk = if let Some(path) = file_path {
                    if self.is_internal_deletable_path(&path, "hvxsfc") && path.is_file() {
                        if let Some(project_root) = self.project_dir.clone() {
                            let expected_fp = self.loaded_file_fingerprints.get(&path).cloned();
                            trash_container_file(
                                &project_root,
                                &path,
                                TrashItemKind::SurfaceGroupFile,
                                &group_name,
                                expected_fp.as_ref(),
                            )
                            .map_err(|err| self.handle_mutation_io_error(err))?;
                        } else {
                            std::fs::remove_file(&path).map_err(IoError::Io)?;
                        }
                        self.loaded_file_fingerprints.remove(&path);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                self.unload_surface_group(&group_name);
                if trashed_disk {
                    self.refresh_workspace_entries_sync();
                    self.status_message = format!(
                        "Moved '{group_name}' to Trash — restore from Project Explorer › Trash."
                    );
                } else {
                    self.status_message =
                        format!("Removed surface group '{group_name}' from session.");
                }
                self.mark_project_dirty();
            }
            DeleteConfirmTarget::Surface { surface_id, .. } => {
                let removed = self.delete_surface_and_persist(&surface_id)?;
                self.status_message =
                    format!("Moved '{removed}' to Trash — restore from Project Explorer › Trash.");
            }
            DeleteConfirmTarget::Batch {
                kind,
                disk_items,
                memory_items,
            } => {
                let mut trashed_count = 0usize;
                let mut removed_mem_count = 0usize;
                let mut failures: Vec<(String, String)> = Vec::new();
                for sub in disk_items {
                    let label = sub.display_label();
                    self.last_error = None;
                    match self.execute_delete_confirm_target(sub) {
                        Ok(()) => trashed_count += 1,
                        Err(err) => {
                            let reason = self.last_error.take().unwrap_or_else(|| err.to_string());
                            failures.push((label, reason));
                        }
                    }
                }
                if !memory_items.is_empty() {
                    match self.unload_tree_items_batch(&memory_items) {
                        Ok(mem_count) => removed_mem_count += mem_count,
                        Err(err) => failures.push((
                            format!("{} in-memory {}", memory_items.len(), kind.plural_label()),
                            err.to_string(),
                        )),
                    }
                }
                let deleted_count = trashed_count + removed_mem_count;
                if deleted_count > 0 {
                    self.mark_project_dirty();
                }
                if failures.is_empty() {
                    self.status_message = if trashed_count > 0 && removed_mem_count > 0 {
                        format!(
                            "Moved {trashed_count} {} to Trash and removed {removed_mem_count} in-memory item(s) — restore trashed items from Project Explorer › Trash.",
                            kind.plural_label()
                        )
                    } else if trashed_count > 0 {
                        format!(
                            "Moved {trashed_count} {} to Trash — restore from Project Explorer › Trash.",
                            kind.plural_label()
                        )
                    } else {
                        format!(
                            "Removed {removed_mem_count} in-memory {}.",
                            kind.plural_label()
                        )
                    };
                    self.last_error = None;
                } else {
                    let detail = failures
                        .iter()
                        .map(|(name, reason)| format!("{name}: {reason}"))
                        .collect::<Vec<_>>()
                        .join("; ");
                    let summary = format!(
                        "Deleted {deleted_count} item(s), {} failed: {detail}",
                        failures.len()
                    );
                    self.status_message = summary.clone();
                    self.last_error = Some(summary);
                }
            }
        }
        Ok(())
    }

    /// Execute the pending destructive delete confirmation modal.
    pub fn confirm_delete_modal(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.delete_confirm_modal.take() else {
            return Ok(());
        };
        self.last_error = None;
        self.execute_delete_confirm_target(modal.target)?;
        Ok(())
    }

    /// Build `SafeWriteOptions` for mutating `path`, binding the last loaded `FileFingerprint`
    /// so external modifications are rejected before overwriting.
    pub(crate) fn safe_write_opts_for(&self, path: &Path) -> SafeWriteOptions {
        let backup_dir = self
            .project_dir
            .as_ref()
            .map(|d| d.join(HAVEX_INTERNAL_DIR).join(PROJECT_BACKUPS_DIR));
        let expected_fingerprint = self.loaded_file_fingerprints.get(path).cloned();
        SafeWriteOptions {
            backup_dir,
            max_backups: DEFAULT_MAX_BACKUPS,
            expected_fingerprint,
        }
    }

    /// Handle an `IoError` returned by a disk mutation: on `ExternalModificationConflict`,
    /// refresh the cold container index without mutating in-memory Layer Tree items and record
    /// a clear user-facing message in `status_message` and `last_error`.
    pub(super) fn handle_mutation_io_error(&mut self, err: IoError) -> AppError {
        if let IoError::ExternalModificationConflict { ref path } = err {
            if path.is_file() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase());
                match ext.as_deref() {
                    Some("hvxgrp") => {
                        if let Ok(index) = inspect_hvxgrp_file(path) {
                            self.refresh_hvxgrp_cold_indices(path, &index);
                        }
                    }
                    Some("hvxsfc") => {
                        if let Ok(index) = inspect_hvxsfc_file(path) {
                            self.refresh_hvxsfc_cold_indices(path, &index);
                        }
                    }
                    _ => {}
                }
            }
            let display_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| path.display().to_string());
            let msg = format!(
                "File '{display_name}' changed outside Havex. Reload the group before modifying."
            );
            self.status_message = msg.clone();
            self.last_error = Some(msg);
        }
        AppError::Io(err)
    }

    /// Delete a CAD layer both from its internal `.hvxgrp` container on disk (first, moving to
    /// Project Trash when a project is open) and from the Layer Tree.
    /// External files and `.dgn` files are never modified or deleted.
    pub fn delete_cad_layer_and_persist(&mut self, boundary_id: &str) -> Result<String, AppError> {
        self.ensure_cad_layer_not_edit_locked(boundary_id, "delete")?;
        let group_display_name = self
            .boundaries
            .iter()
            .find(|b| b.id == boundary_id)
            .map(|b| b.resolved_file_group())
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
        let cold_info = self.resolve_deletable_cad_layer_hvxgrp(boundary_id);

        // Disk-before-memory (`DEC-018`): if disk rewrite fails, in-memory state stays intact.
        let disk_updated = if let Some((path, entry_name)) = cold_info {
            if path.is_file() {
                let safe_opts = self.safe_write_opts_for(&path);
                if let Some(project_root) = self.project_dir.clone() {
                    trash_layer(
                        &project_root,
                        &path,
                        &entry_name,
                        TrashItemKind::CadLayer,
                        &group_display_name,
                        &safe_opts,
                    )
                    .map_err(|err| self.handle_mutation_io_error(err))?;
                    let new_index = inspect_hvxgrp_file(&path)?;
                    let fp = compute_file_fingerprint(&path)?;
                    Some((path, new_index, fp))
                } else {
                    let (new_index, fp) = delete_layer_from_hvxgrp(&path, &entry_name, &safe_opts)
                        .map_err(|err| self.handle_mutation_io_error(err))?;
                    Some((path, new_index, fp))
                }
            } else {
                None
            }
        } else {
            None
        };

        let removed_name = self.unload_boundary(boundary_id)?;
        if let Some((path, new_index, fp)) = disk_updated {
            self.refresh_hvxgrp_cold_indices(&path, &new_index);
            self.loaded_file_fingerprints.insert(path, fp);
            self.refresh_workspace_entries_sync();
        }
        self.mark_project_dirty();
        Ok(removed_name)
    }

    pub(super) fn refresh_hvxgrp_cold_indices(&mut self, path: &Path, new_index: &HvxGrpIndex) {
        let key = normalize_path_key(path);
        for b in &mut self.boundaries {
            if let Some(ref mut cold) = b.hvxgrp_cold_source {
                if normalize_path_key(&cold.path) == key {
                    cold.index = new_index.clone();
                    if let Some(updated_entry) =
                        new_index.layers.iter().find(|e| e.name == cold.entry.name)
                    {
                        cold.entry = updated_entry.clone();
                    }
                }
            }
        }
    }

    /// Delete a surface both from its internal `.hvxsfc` container on disk (first, moving to
    /// Project Trash when a project is open) and from the Layer Tree.
    /// External files outside the project folder are never modified.
    pub fn delete_surface_and_persist(&mut self, layer_id: &str) -> Result<String, AppError> {
        let group_display_name = self
            .surfaces
            .iter()
            .find(|s| s.id == layer_id)
            .map(|s| s.resolved_group_name())
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;
        let cold_info = self.resolve_deletable_surface_hvxsfc(layer_id);

        // Disk-before-memory (`DEC-018`): if disk rewrite fails, in-memory state stays intact.
        let disk_updated = if let Some((path, entry_name)) = cold_info {
            if path.is_file() {
                let safe_opts = self.safe_write_opts_for(&path);
                if let Some(project_root) = self.project_dir.clone() {
                    trash_layer(
                        &project_root,
                        &path,
                        &entry_name,
                        TrashItemKind::Surface,
                        &group_display_name,
                        &safe_opts,
                    )
                    .map_err(|err| self.handle_mutation_io_error(err))?;
                    let new_index = inspect_hvxsfc_file(&path)?;
                    let fp = compute_file_fingerprint(&path)?;
                    Some((path, new_index, fp))
                } else {
                    let (new_index, fp) =
                        delete_surface_from_hvxsfc(&path, &entry_name, &safe_opts)
                            .map_err(|err| self.handle_mutation_io_error(err))?;
                    Some((path, new_index, fp))
                }
            } else {
                None
            }
        } else {
            None
        };

        let removed_name = self.unload_surface(layer_id)?;
        if let Some((path, new_index, fp)) = disk_updated {
            self.refresh_hvxsfc_cold_indices(&path, &new_index);
            self.loaded_file_fingerprints.insert(path, fp);
            self.refresh_workspace_entries_sync();
        }
        self.mark_project_dirty();
        Ok(removed_name)
    }

    /// Open the irreversible confirmation modal to permanently purge a single Project Trash entry.
    pub fn open_purge_trash_modal(&mut self, trash_id: &str) {
        if let Some(entry) = self
            .trash_list
            .entries
            .iter()
            .find(|e| e.manifest.trash_id == trash_id)
        {
            let display_name = entry
                .manifest
                .original_entry_name
                .clone()
                .unwrap_or_else(|| entry.manifest.group_display_name.clone());
            self.trash_confirm_modal = Some(TrashConfirmModalState {
                action: TrashConfirmAction::PurgeEntry {
                    trash_id: trash_id.to_string(),
                    display_name,
                    payload_len: entry.manifest.payload_len,
                },
            });
        }
    }

    /// Open the irreversible confirmation modal to permanently empty Project Trash.
    pub fn open_empty_trash_modal(&mut self) {
        self.refresh_trash_list_sync();
        let item_count = self.trash_list.entries.len() + self.trash_list.corrupt.len();
        if item_count == 0 {
            return;
        }
        let total_bytes: u64 = self
            .trash_list
            .entries
            .iter()
            .map(|e| e.manifest.payload_len)
            .sum();
        self.trash_confirm_modal = Some(TrashConfirmModalState {
            action: TrashConfirmAction::EmptyTrash {
                item_count,
                total_bytes,
            },
        });
    }

    /// Execute the pending irreversible Project Trash confirmation modal.
    pub fn confirm_trash_modal(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.trash_confirm_modal.take() else {
            return Ok(());
        };
        let Some(project_root) = self.project_dir.clone() else {
            return Err(AppError::InvalidParameter(
                "no project is currently open".to_string(),
            ));
        };
        match modal.action {
            TrashConfirmAction::PurgeEntry {
                trash_id,
                display_name,
                ..
            } => {
                purge_trash_entry(&project_root, &trash_id)?;
                self.refresh_trash_list_sync();
                self.status_message =
                    format!("Permanently deleted '{display_name}' from Project Trash.");
                self.last_error = None;
            }
            TrashConfirmAction::EmptyTrash { .. } => {
                let removed = empty_trash(&project_root)?;
                self.refresh_trash_list_sync();
                self.status_message =
                    format!("Emptied Project Trash ({removed} item(s) permanently deleted).");
                self.last_error = None;
            }
        }
        Ok(())
    }

    /// Restore a Project Trash entry: dispatches to the background worker if its payload exceeds
    /// [`TRASH_ASYNC_THRESHOLD_BYTES`] so the UI stays 60 FPS, otherwise restores synchronously.
    pub fn request_restore_trash_entry(&mut self, trash_id: &str) -> Result<(), AppError> {
        let Some(project_root) = self.project_dir.clone() else {
            return Err(AppError::InvalidParameter(
                "no project is currently open".to_string(),
            ));
        };
        if let Some(entry) = self
            .trash_list
            .entries
            .iter()
            .find(|e| e.manifest.trash_id == trash_id)
            .cloned()
        {
            if entry.manifest.payload_len > TRASH_ASYNC_THRESHOLD_BYTES {
                let target_path = project_root.join(&entry.manifest.original_rel_path);
                let safe_opts = self.safe_write_opts_for(&target_path);
                let status = self.worker.submit(
                    "Restore from Trash",
                    JobRequest::RestoreFromTrash {
                        project_root,
                        trash_id: trash_id.to_string(),
                        safe_opts,
                    },
                );
                self.active_job = Some(status);
                return Ok(());
            }
        }
        let _ = self.restore_trash_entry_sync(trash_id)?;
        Ok(())
    }

    /// Synchronously restore a Project Trash entry and reload it into the Layer Tree as a cold item.
    pub fn restore_trash_entry_sync(&mut self, trash_id: &str) -> Result<RestoreOutcome, AppError> {
        let Some(project_root) = self.project_dir.clone() else {
            return Err(AppError::InvalidParameter(
                "no project is currently open".to_string(),
            ));
        };
        let target_path = self
            .trash_list
            .entries
            .iter()
            .find(|e| e.manifest.trash_id == trash_id)
            .map(|e| project_root.join(&e.manifest.original_rel_path));
        let safe_opts = target_path
            .as_deref()
            .map(|p| self.safe_write_opts_for(p))
            .unwrap_or_else(|| SafeWriteOptions {
                backup_dir: Some(
                    project_root
                        .join(HAVEX_INTERNAL_DIR)
                        .join(PROJECT_BACKUPS_DIR),
                ),
                max_backups: DEFAULT_MAX_BACKUPS,
                expected_fingerprint: None,
            });
        let outcome = restore_from_trash(&project_root, trash_id, &safe_opts)
            .map_err(|err| self.handle_mutation_io_error(err))?;
        self.apply_trash_restore_outcome(outcome.clone())?;
        Ok(outcome)
    }

    pub(super) fn apply_trash_restore_outcome(
        &mut self,
        outcome: RestoreOutcome,
    ) -> Result<(), AppError> {
        let path = outcome.restored_container_path.clone();
        self.loaded_file_fingerprints
            .insert(path.clone(), outcome.fingerprint.clone());
        self.refresh_workspace_entries_sync();

        match outcome.kind {
            TrashItemKind::CadLayer => {
                let index = inspect_hvxgrp_file(&path)?;
                self.refresh_hvxgrp_cold_indices(&path, &index);
                if let Some(entry) = find_hvxgrp_entry(&index, &outcome.final_name).cloned() {
                    let group_name = group_display_name_from_path(&path);
                    self.ensure_cad_group(&group_name);
                    let key = normalize_path_key(&path);
                    let already_present = self.boundaries.iter().any(|b| {
                        b.name == entry.name
                            && b.hvxgrp_cold_source
                                .as_ref()
                                .is_some_and(|c| normalize_path_key(&c.path) == key)
                    });
                    if !already_present {
                        let id = self.alloc_layer_id("cad");
                        let color = self.next_palette_color();
                        self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
                        let tick = self.cad_cache_tick;
                        let sha = compute_file_sha256(&path).ok();
                        let now_unix = current_unix_timestamp();
                        let source_origin = self.classify_source_origin(&path);
                        let elev_z = entry.aabb.map(|a| 0.5 * (a.min.z + a.max.z)).unwrap_or(0.0);
                        let cold = HvxGrpColdSource {
                            path: path.clone(),
                            index,
                            entry: entry.clone(),
                        };
                        let recipe = Some(LayerAuditRecipe {
                            source_path: Some(path.display().to_string()),
                            source_sha256: sha,
                            imported_at_unix: entry.imported_at_unix.or(Some(now_unix)),
                            ..LayerAuditRecipe::default()
                        });
                        self.boundaries.push(BoundaryLayerState {
                            id,
                            name: entry.name,
                            source_path: Some(path),
                            file_group_name: Some(group_name),
                            features: Vec::new(),
                            raw_data: None,
                            cold_source: None,
                            hvxgrp_cold_source: Some(cold),
                            estimated_ram_bytes: 0,
                            last_access_tick: tick,
                            bounds_aabb: entry.aabb,
                            built_surface_id: None,
                            visible: false,
                            display_visible: true,
                            color,
                            line_width_px: DEFAULT_LINE_WIDTH_PX,
                            linetype: LineTypePattern::Solid,
                            use_entity_styles: true,
                            elevation_z: elev_z,
                            show_texts: false,
                            show_annotations: false,
                            texts: Vec::new(),
                            audit_recipe: recipe,
                            source_origin,
                            source_status: ExternalLinkStatus::Available,
                        });
                        self.sync_display_order();
                    }
                }
            }
            TrashItemKind::Surface => {
                let index = inspect_hvxsfc_file(&path)?;
                self.refresh_hvxsfc_cold_indices(&path, &index);
                if let Some(entry) = index
                    .surfaces
                    .iter()
                    .find(|e| e.name == outcome.final_name)
                    .cloned()
                {
                    let group_name = surface_group_display_name_from_path(&path);
                    self.ensure_surface_group(&group_name);
                    let key = normalize_path_key(&path);
                    let already_present = self.surfaces.iter().any(|s| {
                        s.name == entry.name
                            && s.hvxsfc_cold_source
                                .as_ref()
                                .is_some_and(|c| normalize_path_key(&c.path) == key)
                    });
                    if !already_present {
                        let id = self.alloc_layer_id("surf");
                        self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
                        let tick = self.surface_cache_tick;
                        let sha = compute_file_sha256(&path).ok();
                        let now_unix = current_unix_timestamp();
                        let source_origin = self.classify_source_origin(&path);
                        let cold = HvxSfcColdSource {
                            path: path.clone(),
                            index,
                            entry: entry.clone(),
                        };
                        let recipe = Some(LayerAuditRecipe {
                            source_path: Some(path.display().to_string()),
                            source_sha256: sha,
                            imported_at_unix: entry.imported_at_unix.or(Some(now_unix)),
                            ..LayerAuditRecipe::default()
                        });
                        self.surfaces.push(SurfaceLayerState {
                            id,
                            name: entry.name,
                            source_path: Some(path),
                            source_layer_name: None,
                            group_name: Some(group_name),
                            tin: None,
                            bvh: None,
                            hvxsfc_cold_source: Some(cold),
                            estimated_ram_bytes: 0,
                            last_access_tick: tick,
                            cached_aabb: entry.aabb,
                            cached_vertex_count: entry.vertex_count,
                            cached_triangle_count: entry.triangle_count,
                            cached_breakline_count: entry.breakline_count,
                            active_area_2d_m2: entry.area_2d_m2,
                            visible: false,
                            display_visible: true,
                            show_mesh: true,
                            show_wireframe: false,
                            show_breaklines: false,
                            show_contours: false,
                            show_annotations: false,
                            solid_color: entry.solid_color,
                            wireframe_color: [0.12, 0.14, 0.18, 0.85],
                            breakline_color: [0.98, 0.32, 0.20, 1.0],
                            contour_major_color: [0.98, 0.82, 0.24, 1.0],
                            contour_minor_color: [0.85, 0.88, 0.92, 0.65],
                            color_choice: SurfaceColorChoice::Solid,
                            shading_mode: ShadingMode::Flat,
                            contour_interval: 5.0,
                            contour_major_interval: 25.0,
                            contours_built_for: None,
                            wireframe_built: false,
                            breaklines_built: false,
                            overdig_tolerance_m: 0.15,
                            overdig_max_abs_dev_m: 2.0,
                            overdig_design_layer_id: None,
                            overdig_computed_for: None,
                            diagnostics_warnings: 0,
                            diagnostics_hard_warnings: 0,
                            audit_recipe: recipe,
                            source_origin,
                            source_status: ExternalLinkStatus::Available,
                        });
                        self.sync_display_order();
                    }
                }
            }
            TrashItemKind::CadGroupFile => {
                let _ = self.open_hvxgrp_file_with_options(path, true, None)?;
            }
            TrashItemKind::SurfaceGroupFile => {
                let _ = self.open_hvxsfc_file_with_options(path, true, None)?;
            }
        }

        self.status_message = if outcome.renamed {
            format!(
                "Restored '{}' from Trash (renamed to avoid conflict).",
                outcome.final_name
            )
        } else {
            format!("Restored '{}' from Trash.", outcome.final_name)
        };
        self.mark_project_dirty();
        self.last_error = None;
        Ok(())
    }

    /// Open the modal dialog to move or copy a single CAD layer or Surface to another group.
    pub fn open_layer_transfer_dialog(
        &mut self,
        domain: GroupDomain,
        mode: LayerTransferMode,
        layer_id: &str,
    ) -> Result<(), AppError> {
        self.open_layer_transfer_dialog_batch(domain, mode, &[layer_id.to_string()])
    }

    /// Open the modal dialog to move or copy one or more homogeneous CAD layers or Surfaces to another group.
    pub fn open_layer_transfer_dialog_batch(
        &mut self,
        domain: GroupDomain,
        mode: LayerTransferMode,
        layer_ids: &[String],
    ) -> Result<(), AppError> {
        if layer_ids.is_empty() {
            return Err(AppError::InvalidParameter(
                "no layers selected for transfer".to_string(),
            ));
        }
        let mut deduped: Vec<String> = Vec::with_capacity(layer_ids.len());
        for id in layer_ids {
            if !deduped.contains(id) {
                deduped.push(id.clone());
            }
        }

        let (summary_name, source_groups, all_writable_groups): (String, Vec<String>, Vec<String>) =
            match domain {
                GroupDomain::Cad => {
                    let mut names = Vec::with_capacity(deduped.len());
                    let mut groups = Vec::new();
                    for id in &deduped {
                        let bnd = self
                            .boundaries
                            .iter()
                            .find(|b| b.id == *id)
                            .ok_or_else(|| AppError::LayerNotFound(id.clone()))?;
                        if bnd.is_missing() {
                            return Err(AppError::InvalidParameter(format!(
                                "CAD layer '{}' source file is missing on disk",
                                bnd.name
                            )));
                        }
                        if mode == LayerTransferMode::Move
                            && bnd.is_external()
                            && !bnd.is_writable()
                        {
                            return Err(AppError::InvalidParameter(format!(
                                "cannot move [External] Read-Only CAD layer '{}' — use Copy or unlock first",
                                bnd.name
                            )));
                        }
                        names.push(bnd.name.clone());
                        let g = bnd.resolved_file_group();
                        if !groups.iter().any(|x: &String| x.eq_ignore_ascii_case(&g)) {
                            groups.push(g);
                        }
                    }
                    let summary = if names.len() == 1 {
                        names[0].clone()
                    } else {
                        format!("{} CAD layers", names.len())
                    };
                    let writable = self
                        .ordered_cad_groups()
                        .into_iter()
                        .map(|(g, _)| g)
                        .filter(|g| !self.is_cad_group_read_only_external(g))
                        .collect();
                    (summary, groups, writable)
                }
                GroupDomain::Surface => {
                    let mut names = Vec::with_capacity(deduped.len());
                    let mut groups = Vec::new();
                    for id in &deduped {
                        let surf = self
                            .surfaces
                            .iter()
                            .find(|s| s.id == *id)
                            .ok_or_else(|| AppError::LayerNotFound(id.clone()))?;
                        if surf.is_missing() {
                            return Err(AppError::InvalidParameter(format!(
                                "surface '{}' source file is missing on disk",
                                surf.name
                            )));
                        }
                        if mode == LayerTransferMode::Move
                            && surf.is_external()
                            && !surf.is_writable()
                        {
                            return Err(AppError::InvalidParameter(format!(
                                "cannot move [External] Read-Only surface '{}' — use Copy or unlock first",
                                surf.name
                            )));
                        }
                        names.push(surf.name.clone());
                        let g = surf.resolved_group_name();
                        if !groups.iter().any(|x: &String| x.eq_ignore_ascii_case(&g)) {
                            groups.push(g);
                        }
                    }
                    let summary = if names.len() == 1 {
                        names[0].clone()
                    } else {
                        format!("{} surfaces", names.len())
                    };
                    let writable = self
                        .ordered_surface_groups()
                        .into_iter()
                        .map(|(g, _)| g)
                        .filter(|g| !self.is_surface_group_read_only_external(g))
                        .collect();
                    (summary, groups, writable)
                }
            };

        let single_source = if source_groups.len() == 1 {
            Some(source_groups[0].clone())
        } else {
            None
        };
        let source_label = if let Some(ref g) = single_source {
            g.clone()
        } else {
            format!("{} groups", source_groups.len())
        };

        let available_groups: Vec<String> = match (mode, &single_source) {
            (LayerTransferMode::Move, Some(src)) => all_writable_groups
                .into_iter()
                .filter(|g| !g.eq_ignore_ascii_case(src))
                .collect(),
            _ => all_writable_groups,
        };

        let default_selected = available_groups
            .iter()
            .find(|g| single_source.as_deref() != Some(g.as_str()))
            .or_else(|| available_groups.first())
            .cloned()
            .unwrap_or_default();
        let create_new_group = available_groups.is_empty();
        let new_group_name = self.next_default_group_name(domain);

        self.layer_transfer_dialog = Some(LayerTransferDialogState {
            domain,
            mode,
            target_kind: LayerTransferTargetKind::Layers,
            layer_id: deduped[0].clone(),
            item_ids: deduped,
            layer_name: summary_name,
            source_group: source_label,
            available_groups,
            selected_group: default_selected,
            create_new_group,
            new_group_name,
            error: None,
        });
        self.last_error = None;
        Ok(())
    }

    /// Open the modal dialog to move or copy one or more homogeneous CAD or Surface groups into a target group.
    pub fn open_group_transfer_dialog_batch(
        &mut self,
        domain: GroupDomain,
        mode: LayerTransferMode,
        group_names: &[String],
    ) -> Result<(), AppError> {
        if group_names.is_empty() {
            return Err(AppError::InvalidParameter(
                "no groups selected for transfer".to_string(),
            ));
        }
        let mut deduped: Vec<String> = Vec::with_capacity(group_names.len());
        for g in group_names {
            if !deduped.iter().any(|x| x.eq_ignore_ascii_case(g)) {
                deduped.push(g.clone());
            }
        }

        let all_writable_groups: Vec<String> = match domain {
            GroupDomain::Cad => {
                let existing = self.ordered_cad_groups();
                for g in &deduped {
                    if !existing.iter().any(|(eg, _)| eg.eq_ignore_ascii_case(g)) {
                        return Err(AppError::LayerNotFound(g.clone()));
                    }
                    if self.is_tree_item_missing(&SelectedTreeItem::CadFile(g.clone())) {
                        return Err(AppError::InvalidParameter(format!(
                            "CAD group '{g}' contains missing file(s) on disk"
                        )));
                    }
                    if mode == LayerTransferMode::Move && self.is_cad_group_read_only_external(g) {
                        return Err(AppError::InvalidParameter(format!(
                            "cannot move [External] Read-Only CAD group '{g}' — use Copy or unlock first"
                        )));
                    }
                }
                existing
                    .into_iter()
                    .map(|(g, _)| g)
                    .filter(|g| !self.is_cad_group_read_only_external(g))
                    .collect()
            }
            GroupDomain::Surface => {
                let existing = self.ordered_surface_groups();
                for g in &deduped {
                    if !existing.iter().any(|(eg, _)| eg.eq_ignore_ascii_case(g)) {
                        return Err(AppError::LayerNotFound(g.clone()));
                    }
                    if self.is_tree_item_missing(&SelectedTreeItem::SurfaceGroup(g.clone())) {
                        return Err(AppError::InvalidParameter(format!(
                            "surface group '{g}' contains missing file(s) on disk"
                        )));
                    }
                    if mode == LayerTransferMode::Move
                        && self.is_surface_group_read_only_external(g)
                    {
                        return Err(AppError::InvalidParameter(format!(
                            "cannot move [External] Read-Only surface group '{g}' — use Copy or unlock first"
                        )));
                    }
                }
                existing
                    .into_iter()
                    .map(|(g, _)| g)
                    .filter(|g| !self.is_surface_group_read_only_external(g))
                    .collect()
            }
        };

        let available_groups: Vec<String> = match mode {
            LayerTransferMode::Move => all_writable_groups
                .into_iter()
                .filter(|g| !deduped.iter().any(|s| s.eq_ignore_ascii_case(g)))
                .collect(),
            LayerTransferMode::Copy => all_writable_groups,
        };
        let default_selected = available_groups.first().cloned().unwrap_or_default();
        let create_new_group = available_groups.is_empty();
        let new_group_name = self.next_default_group_name(domain);
        let summary_name = if deduped.len() == 1 {
            deduped[0].clone()
        } else {
            format!(
                "{} {}",
                deduped.len(),
                match domain {
                    GroupDomain::Cad => "CAD groups",
                    GroupDomain::Surface => "surface groups",
                }
            )
        };

        self.layer_transfer_dialog = Some(LayerTransferDialogState {
            domain,
            mode,
            target_kind: LayerTransferTargetKind::Groups,
            layer_id: deduped[0].clone(),
            item_ids: deduped,
            layer_name: summary_name,
            source_group: "Layer Tree".to_string(),
            available_groups,
            selected_group: default_selected,
            create_new_group,
            new_group_name,
            error: None,
        });
        self.last_error = None;
        Ok(())
    }

    /// Open the Move / Copy transfer dialog for the active homogeneous Layer Tree selection.
    pub fn open_transfer_dialog_for_selection(
        &mut self,
        mode: LayerTransferMode,
    ) -> Result<(), AppError> {
        let selection = self.active_tree_selection();
        let Some(first) = selection.first() else {
            return Err(AppError::InvalidParameter(
                "no Layer Tree items selected".to_string(),
            ));
        };
        let kind = first.kind();
        if selection.iter().any(|it| it.kind() != kind) {
            return Err(AppError::InvalidParameter(
                "transfer requires homogeneous selection of the same kind".to_string(),
            ));
        }
        match kind {
            SelectedTreeItemKind::CadGroup => {
                let groups: Vec<String> = selection
                    .into_iter()
                    .filter_map(|it| match it {
                        SelectedTreeItem::CadFile(g) => Some(g),
                        _ => None,
                    })
                    .collect();
                self.open_group_transfer_dialog_batch(GroupDomain::Cad, mode, &groups)
            }
            SelectedTreeItemKind::CadLayer => {
                let ids: Vec<String> = selection
                    .into_iter()
                    .filter_map(|it| match it {
                        SelectedTreeItem::CadLayer(id) => Some(id),
                        _ => None,
                    })
                    .collect();
                self.open_layer_transfer_dialog_batch(GroupDomain::Cad, mode, &ids)
            }
            SelectedTreeItemKind::SurfaceGroup => {
                let groups: Vec<String> = selection
                    .into_iter()
                    .filter_map(|it| match it {
                        SelectedTreeItem::SurfaceGroup(g) => Some(g),
                        _ => None,
                    })
                    .collect();
                self.open_group_transfer_dialog_batch(GroupDomain::Surface, mode, &groups)
            }
            SelectedTreeItemKind::Surface => {
                let ids: Vec<String> = selection
                    .into_iter()
                    .filter_map(|it| match it {
                        SelectedTreeItem::Surface(id) => Some(id),
                        _ => None,
                    })
                    .collect();
                self.open_layer_transfer_dialog_batch(GroupDomain::Surface, mode, &ids)
            }
        }
    }

    /// Execute the active Layer Transfer (Move / Copy) modal dialog for all targeted items.
    pub fn confirm_layer_transfer_dialog_batch(&mut self) -> Result<Vec<String>, AppError> {
        let Some(dialog) = self.layer_transfer_dialog.clone() else {
            return Err(AppError::InvalidParameter(
                "no active layer transfer dialog".to_string(),
            ));
        };
        let target_group = if dialog.create_new_group {
            dialog.new_group_name.trim().to_string()
        } else {
            dialog.selected_group.trim().to_string()
        };
        if target_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target group name cannot be empty".to_string(),
            ));
        }

        let ids: Vec<String> = if dialog.item_ids.is_empty() {
            vec![dialog.layer_id.clone()]
        } else {
            dialog.item_ids.clone()
        };

        let result_ids = match (dialog.domain, dialog.target_kind) {
            (GroupDomain::Cad, LayerTransferTargetKind::Layers) => {
                self.transfer_cad_layers_to_group_batch(&ids, &target_group, dialog.mode)?
            }
            (GroupDomain::Surface, LayerTransferTargetKind::Layers) => {
                self.transfer_surfaces_to_group_batch(&ids, &target_group, dialog.mode)?
            }
            (GroupDomain::Cad, LayerTransferTargetKind::Groups) => {
                self.transfer_cad_groups_to_group_batch(&ids, &target_group, dialog.mode)?
            }
            (GroupDomain::Surface, LayerTransferTargetKind::Groups) => {
                self.transfer_surface_groups_to_group_batch(&ids, &target_group, dialog.mode)?
            }
        };
        self.layer_transfer_dialog = None;
        Ok(result_ids)
    }

    /// Execute the active Layer Transfer (Move / Copy) modal dialog and return the primary resulting ID.
    pub fn confirm_layer_transfer_dialog(&mut self) -> Result<String, AppError> {
        let results = self.confirm_layer_transfer_dialog_batch()?;
        Ok(results.into_iter().next().unwrap_or_default())
    }

    /// Bulk Move or Copy multiple CAD layers into `target_group` with Read-Only guards and safe auto-rename.
    pub fn transfer_cad_layers_to_group_batch(
        &mut self,
        boundary_ids: &[String],
        target_group: &str,
        mode: LayerTransferMode,
    ) -> Result<Vec<String>, AppError> {
        let trimmed_group = target_group.trim();
        if trimmed_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target group name cannot be empty".to_string(),
            ));
        }
        if boundary_ids.is_empty() {
            return Err(AppError::InvalidParameter(
                "no CAD layers specified for transfer".to_string(),
            ));
        }
        if self.is_cad_group_read_only_external(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "cannot transfer into [External] Read-Only CAD group '{trimmed_group}'"
            )));
        }

        let mut deduped: Vec<String> = Vec::with_capacity(boundary_ids.len());
        for id in boundary_ids {
            if !deduped.contains(id) {
                deduped.push(id.clone());
            }
        }

        // Preflight validate every item before mutating any state or disk files.
        let mut eligible: Vec<String> = Vec::with_capacity(deduped.len());
        let mut skipped_same_group = 0usize;
        for id in &deduped {
            self.ensure_cad_layer_not_edit_locked(id, "transfer")?;
            let bnd = self
                .boundaries
                .iter()
                .find(|b| b.id == *id)
                .ok_or_else(|| AppError::LayerNotFound(id.clone()))?;
            if bnd.is_missing() {
                return Err(AppError::InvalidParameter(format!(
                    "CAD layer '{}' source file is missing on disk",
                    bnd.name
                )));
            }
            if mode == LayerTransferMode::Move && bnd.is_external() && !bnd.is_writable() {
                return Err(AppError::InvalidParameter(format!(
                    "cannot move [External] Read-Only CAD layer '{}' — use Copy or unlock first",
                    bnd.name
                )));
            }
            if mode == LayerTransferMode::Move
                && bnd
                    .resolved_file_group()
                    .eq_ignore_ascii_case(trimmed_group)
            {
                skipped_same_group += 1;
            } else {
                eligible.push(id.clone());
            }
        }
        if eligible.is_empty() {
            return Err(AppError::InvalidParameter(format!(
                "all selected CAD layers are already in group '{trimmed_group}'"
            )));
        }

        let mut result_ids: Vec<String> = Vec::with_capacity(eligible.len());
        for id in &eligible {
            let res_id = self.transfer_cad_layer_to_group(id, trimmed_group, mode)?;
            result_ids.push(res_id);
        }

        let selected: Vec<SelectedTreeItem> = result_ids
            .iter()
            .cloned()
            .map(SelectedTreeItem::CadLayer)
            .collect();
        self.select_tree_items_batch(selected);
        let verb = match mode {
            LayerTransferMode::Move => "Moved",
            LayerTransferMode::Copy => "Copied",
        };
        if result_ids.len() > 1 || skipped_same_group > 0 {
            self.status_message = if skipped_same_group > 0 {
                format!(
                    "{verb} {} CAD layer(s) to '{trimmed_group}' ({skipped_same_group} already in target).",
                    result_ids.len()
                )
            } else {
                format!(
                    "{verb} {} CAD layer(s) to '{trimmed_group}'.",
                    result_ids.len()
                )
            };
        }
        Ok(result_ids)
    }

    /// Bulk Move or Copy multiple Surfaces into `target_group` with Read-Only guards and safe auto-rename.
    pub fn transfer_surfaces_to_group_batch(
        &mut self,
        surface_ids: &[String],
        target_group: &str,
        mode: LayerTransferMode,
    ) -> Result<Vec<String>, AppError> {
        let trimmed_group = target_group.trim();
        if trimmed_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target group name cannot be empty".to_string(),
            ));
        }
        if surface_ids.is_empty() {
            return Err(AppError::InvalidParameter(
                "no surfaces specified for transfer".to_string(),
            ));
        }
        if self.is_surface_group_read_only_external(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "cannot transfer into [External] Read-Only surface group '{trimmed_group}'"
            )));
        }

        let mut deduped: Vec<String> = Vec::with_capacity(surface_ids.len());
        for id in surface_ids {
            if !deduped.contains(id) {
                deduped.push(id.clone());
            }
        }

        let mut eligible: Vec<String> = Vec::with_capacity(deduped.len());
        let mut skipped_same_group = 0usize;
        for id in &deduped {
            let surf = self
                .surfaces
                .iter()
                .find(|s| s.id == *id)
                .ok_or_else(|| AppError::LayerNotFound(id.clone()))?;
            if surf.is_missing() {
                return Err(AppError::InvalidParameter(format!(
                    "surface '{}' source file is missing on disk",
                    surf.name
                )));
            }
            if mode == LayerTransferMode::Move && surf.is_external() && !surf.is_writable() {
                return Err(AppError::InvalidParameter(format!(
                    "cannot move [External] Read-Only surface '{}' — use Copy or unlock first",
                    surf.name
                )));
            }
            if mode == LayerTransferMode::Move
                && surf
                    .resolved_group_name()
                    .eq_ignore_ascii_case(trimmed_group)
            {
                skipped_same_group += 1;
            } else {
                eligible.push(id.clone());
            }
        }
        if eligible.is_empty() {
            return Err(AppError::InvalidParameter(format!(
                "all selected surfaces are already in group '{trimmed_group}'"
            )));
        }

        let mut result_ids: Vec<String> = Vec::with_capacity(eligible.len());
        for id in &eligible {
            let res_id = self.transfer_surface_to_group(id, trimmed_group, mode)?;
            result_ids.push(res_id);
        }

        let selected: Vec<SelectedTreeItem> = result_ids
            .iter()
            .cloned()
            .map(SelectedTreeItem::Surface)
            .collect();
        self.select_tree_items_batch(selected);
        let verb = match mode {
            LayerTransferMode::Move => "Moved",
            LayerTransferMode::Copy => "Copied",
        };
        if result_ids.len() > 1 || skipped_same_group > 0 {
            self.status_message = if skipped_same_group > 0 {
                format!(
                    "{verb} {} surface(s) to '{trimmed_group}' ({skipped_same_group} already in target).",
                    result_ids.len()
                )
            } else {
                format!(
                    "{verb} {} surface(s) to '{trimmed_group}'.",
                    result_ids.len()
                )
            };
        }
        Ok(result_ids)
    }

    /// Bulk Move or Copy all member layers of one or more CAD groups into `target_group`.
    /// On Move, empty source groups (and their internal `.hvxgrp` files) are cleaned up;
    /// `[External]` Read-Only groups are blocked on Move and never mutated on disk.
    pub fn transfer_cad_groups_to_group_batch(
        &mut self,
        group_names: &[String],
        target_group: &str,
        mode: LayerTransferMode,
    ) -> Result<Vec<String>, AppError> {
        let trimmed_group = target_group.trim();
        if trimmed_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target group name cannot be empty".to_string(),
            ));
        }
        if group_names.is_empty() {
            return Err(AppError::InvalidParameter(
                "no CAD groups specified for transfer".to_string(),
            ));
        }
        if self.is_cad_group_read_only_external(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "cannot transfer into [External] Read-Only CAD group '{trimmed_group}'"
            )));
        }

        let existing = self.ordered_cad_groups();
        let mut deduped: Vec<String> = Vec::with_capacity(group_names.len());
        for g in group_names {
            if !deduped.iter().any(|x| x.eq_ignore_ascii_case(g)) {
                deduped.push(g.clone());
            }
        }

        let mut member_ids: Vec<String> = Vec::new();
        let mut removable_sources: Vec<(String, Option<PathBuf>)> = Vec::new();

        for g in &deduped {
            let Some((canonical_g, indices)) =
                existing.iter().find(|(eg, _)| eg.eq_ignore_ascii_case(g))
            else {
                return Err(AppError::LayerNotFound(g.clone()));
            };
            self.ensure_cad_group_not_edit_locked(canonical_g, "transfer")?;
            if self.is_tree_item_missing(&SelectedTreeItem::CadFile(canonical_g.clone())) {
                return Err(AppError::InvalidParameter(format!(
                    "CAD group '{canonical_g}' contains missing file(s) on disk"
                )));
            }
            if mode == LayerTransferMode::Move && self.is_cad_group_read_only_external(canonical_g)
            {
                return Err(AppError::InvalidParameter(format!(
                    "cannot move [External] Read-Only CAD group '{canonical_g}' — use Copy or unlock first"
                )));
            }
            if mode == LayerTransferMode::Move && canonical_g.eq_ignore_ascii_case(trimmed_group) {
                continue;
            }
            for &idx in indices {
                if let Some(bnd) = self.boundaries.get(idx) {
                    member_ids.push(bnd.id.clone());
                }
            }
            if mode == LayerTransferMode::Move {
                let deletable = self.resolve_deletable_cad_group_hvxgrp(canonical_g);
                removable_sources.push((canonical_g.clone(), deletable));
            }
        }

        if mode == LayerTransferMode::Move && removable_sources.is_empty() {
            return Err(AppError::InvalidParameter(format!(
                "selected CAD group is already '{trimmed_group}'"
            )));
        }

        self.ensure_cad_group(trimmed_group);
        let mut result_ids = Vec::with_capacity(member_ids.len());
        for id in &member_ids {
            let res_id = self.transfer_cad_layer_to_group(id, trimmed_group, mode)?;
            result_ids.push(res_id);
        }

        if mode == LayerTransferMode::Move {
            for (src_group, deletable_path) in removable_sources {
                self.cad_groups
                    .retain(|g| !g.eq_ignore_ascii_case(&src_group));
                if let Some(path) = deletable_path {
                    if self.is_internal_deletable_path(&path, "hvxgrp") && path.is_file() {
                        let still_referenced = self.boundaries.iter().any(|b| {
                            b.source_path
                                .as_deref()
                                .is_some_and(|p| normalize_path_key(p) == normalize_path_key(&path))
                        });
                        if !still_referenced {
                            if let Some(project_root) = self.project_dir.clone() {
                                let expected_fp = self.loaded_file_fingerprints.get(&path).cloned();
                                trash_container_file(
                                    &project_root,
                                    &path,
                                    TrashItemKind::CadGroupFile,
                                    &src_group,
                                    expected_fp.as_ref(),
                                )
                                .map_err(|err| self.handle_mutation_io_error(err))?;
                            } else {
                                std::fs::remove_file(&path).map_err(IoError::Io)?;
                            }
                            self.loaded_file_fingerprints.remove(&path);
                        }
                    }
                }
            }
            self.refresh_workspace_entries_sync();
        }

        let resolved = self
            .ordered_cad_groups()
            .into_iter()
            .find(|(g, _)| g.eq_ignore_ascii_case(trimmed_group))
            .map(|(g, _)| g)
            .unwrap_or_else(|| trimmed_group.to_string());
        self.select_single_tree_item(SelectedTreeItem::CadFile(resolved.clone()));
        let verb = match mode {
            LayerTransferMode::Move => "Moved",
            LayerTransferMode::Copy => "Copied",
        };
        self.status_message = format!(
            "{verb} {} CAD group(s) ({} layer(s)) into '{resolved}'.",
            deduped.len(),
            result_ids.len()
        );
        self.mark_project_dirty();
        self.last_error = None;
        Ok(result_ids)
    }

    /// Bulk Move or Copy all member surfaces of one or more Surface groups into `target_group`.
    /// On Move, empty source groups (and their internal `.hvxsfc` files) are cleaned up;
    /// `[External]` Read-Only groups are blocked on Move and never mutated on disk.
    pub fn transfer_surface_groups_to_group_batch(
        &mut self,
        group_names: &[String],
        target_group: &str,
        mode: LayerTransferMode,
    ) -> Result<Vec<String>, AppError> {
        let trimmed_group = target_group.trim();
        if trimmed_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target group name cannot be empty".to_string(),
            ));
        }
        if group_names.is_empty() {
            return Err(AppError::InvalidParameter(
                "no surface groups specified for transfer".to_string(),
            ));
        }
        if self.is_surface_group_read_only_external(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "cannot transfer into [External] Read-Only surface group '{trimmed_group}'"
            )));
        }

        let existing = self.ordered_surface_groups();
        let mut deduped: Vec<String> = Vec::with_capacity(group_names.len());
        for g in group_names {
            if !deduped.iter().any(|x| x.eq_ignore_ascii_case(g)) {
                deduped.push(g.clone());
            }
        }

        let mut member_ids: Vec<String> = Vec::new();
        let mut removable_sources: Vec<(String, Option<PathBuf>)> = Vec::new();

        for g in &deduped {
            let Some((canonical_g, indices)) =
                existing.iter().find(|(eg, _)| eg.eq_ignore_ascii_case(g))
            else {
                return Err(AppError::LayerNotFound(g.clone()));
            };
            self.ensure_cad_group_not_edit_locked(canonical_g, "transfer")?;
            if self.is_tree_item_missing(&SelectedTreeItem::SurfaceGroup(canonical_g.clone())) {
                return Err(AppError::InvalidParameter(format!(
                    "surface group '{canonical_g}' contains missing file(s) on disk"
                )));
            }
            if mode == LayerTransferMode::Move
                && self.is_surface_group_read_only_external(canonical_g)
            {
                return Err(AppError::InvalidParameter(format!(
                    "cannot move [External] Read-Only surface group '{canonical_g}' — use Copy or unlock first"
                )));
            }
            if mode == LayerTransferMode::Move && canonical_g.eq_ignore_ascii_case(trimmed_group) {
                continue;
            }
            for &idx in indices {
                if let Some(surf) = self.surfaces.get(idx) {
                    member_ids.push(surf.id.clone());
                }
            }
            if mode == LayerTransferMode::Move {
                let deletable = self.resolve_deletable_surface_group_hvxsfc(canonical_g);
                removable_sources.push((canonical_g.clone(), deletable));
            }
        }

        if mode == LayerTransferMode::Move && removable_sources.is_empty() {
            return Err(AppError::InvalidParameter(format!(
                "selected surface group is already '{trimmed_group}'"
            )));
        }

        self.ensure_surface_group(trimmed_group);
        let mut result_ids = Vec::with_capacity(member_ids.len());
        for id in &member_ids {
            let res_id = self.transfer_surface_to_group(id, trimmed_group, mode)?;
            result_ids.push(res_id);
        }

        if mode == LayerTransferMode::Move {
            for (src_group, deletable_path) in removable_sources {
                self.surface_groups
                    .retain(|g| !g.eq_ignore_ascii_case(&src_group));
                if let Some(path) = deletable_path {
                    if self.is_internal_deletable_path(&path, "hvxsfc") && path.is_file() {
                        let still_referenced = self.surfaces.iter().any(|s| {
                            s.source_path
                                .as_deref()
                                .is_some_and(|p| normalize_path_key(p) == normalize_path_key(&path))
                        });
                        if !still_referenced {
                            if let Some(project_root) = self.project_dir.clone() {
                                let expected_fp = self.loaded_file_fingerprints.get(&path).cloned();
                                trash_container_file(
                                    &project_root,
                                    &path,
                                    TrashItemKind::SurfaceGroupFile,
                                    &src_group,
                                    expected_fp.as_ref(),
                                )
                                .map_err(|err| self.handle_mutation_io_error(err))?;
                            } else {
                                std::fs::remove_file(&path).map_err(IoError::Io)?;
                            }
                            self.loaded_file_fingerprints.remove(&path);
                        }
                    }
                }
            }
            self.refresh_workspace_entries_sync();
        }

        let resolved = self
            .ordered_surface_groups()
            .into_iter()
            .find(|(g, _)| g.eq_ignore_ascii_case(trimmed_group))
            .map(|(g, _)| g)
            .unwrap_or_else(|| trimmed_group.to_string());
        self.select_single_tree_item(SelectedTreeItem::SurfaceGroup(resolved.clone()));
        let verb = match mode {
            LayerTransferMode::Move => "Moved",
            LayerTransferMode::Copy => "Copied",
        };
        self.status_message = format!(
            "{verb} {} surface group(s) ({} surface(s)) into '{resolved}'.",
            deduped.len(),
            result_ids.len()
        );
        self.mark_project_dirty();
        self.last_error = None;
        Ok(result_ids)
    }

    /// Create a new empty CAD layer inside `group_name`.
    /// Persists into the group's `.hvxgrp` container when backed by a writable project container.
    pub fn create_empty_cad_layer(
        &mut self,
        group_name: &str,
        layer_name: &str,
    ) -> Result<String, AppError> {
        let trimmed_group = group_name.trim();
        if trimmed_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "group name cannot be empty".to_string(),
            ));
        }
        let trimmed_layer = layer_name.trim();
        if trimmed_layer.is_empty() {
            return Err(AppError::InvalidParameter(
                "layer name cannot be empty".to_string(),
            ));
        }
        if trimmed_layer.chars().any(char::is_control) {
            return Err(AppError::InvalidParameter(format!(
                "layer name '{trimmed_layer}' contains invalid control characters"
            )));
        }

        let resolved_group = self
            .ordered_cad_groups()
            .into_iter()
            .find(|(g, _)| g.eq_ignore_ascii_case(trimmed_group))
            .map(|(g, _)| g)
            .ok_or_else(|| AppError::LayerNotFound(trimmed_group.to_string()))?;

        if self.is_cad_group_read_only_external(&resolved_group) {
            return Err(AppError::InvalidParameter(format!(
                "Cannot create layer in External Read-Only CAD group '{resolved_group}'."
            )));
        }
        if self.boundaries.iter().any(|b| {
            b.resolved_file_group()
                .eq_ignore_ascii_case(&resolved_group)
                && b.name.eq_ignore_ascii_case(trimmed_layer)
        }) {
            return Err(AppError::InvalidParameter(format!(
                "Layer '{trimmed_layer}' already exists in CAD group '{resolved_group}'."
            )));
        }

        let mut raw = RawImportData::default();
        raw.ensure_entity_ids();

        let (id, final_name) =
            if let Some(target_path) = self.resolve_writable_cad_group_hvxgrp(&resolved_group) {
                if let Some(parent) = target_path.parent() {
                    std::fs::create_dir_all(parent).map_err(IoError::Io)?;
                }
                let safe_opts = self.safe_write_opts_for(&target_path);
                let input = HvxGrpLayerInput {
                    name: trimmed_layer.to_string(),
                    data: raw.clone(),
                    source_file: None,
                    source_sha256: None,
                };
                let (new_index, final_names, fp) = upsert_layers_into_hvxgrp(
                    &target_path,
                    &[input],
                    LayerConflictPolicy::AutoRename,
                    &safe_opts,
                )
                .map_err(|err| self.handle_mutation_io_error(err))?;
                let final_name = final_names
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| trimmed_layer.to_string());
                let new_entry = find_hvxgrp_entry(&new_index, &final_name)
                    .cloned()
                    .ok_or_else(|| {
                        IoError::InvalidHvxGrp(format!(
                            "created layer '{final_name}' missing from '{}'",
                            target_path.display()
                        ))
                    })?;

                self.refresh_hvxgrp_cold_indices(&target_path, &new_index);
                self.loaded_file_fingerprints
                    .insert(target_path.clone(), fp);

                let id = self.add_cad_layer(
                    resolved_group.clone(),
                    final_name.clone(),
                    raw,
                    Vec::new(),
                    Some(target_path.clone()),
                    None,
                )?;
                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == id) {
                    bnd.hvxgrp_cold_source = Some(HvxGrpColdSource {
                        path: target_path,
                        index: new_index,
                        entry: new_entry,
                    });
                    bnd.visible = true;
                }
                self.refresh_workspace_entries_sync();
                (id, final_name)
            } else {
                let final_name = trimmed_layer.to_string();
                let id = self.add_cad_layer(
                    resolved_group.clone(),
                    final_name.clone(),
                    raw,
                    Vec::new(),
                    None,
                    None,
                )?;
                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == id) {
                    bnd.visible = true;
                }
                (id, final_name)
            };

        self.select_single_tree_item(SelectedTreeItem::CadLayer(id.clone()));
        self.status_message =
            format!("Created empty CAD layer '{final_name}' in '{resolved_group}'.");
        self.last_error = None;
        self.mark_project_dirty();
        Ok(id)
    }

    pub(crate) fn resolve_writable_cad_group_hvxgrp(&self, target_group: &str) -> Option<PathBuf> {
        if let Some(existing) = self.boundaries.iter().find_map(|b| {
            if b.resolved_file_group().eq_ignore_ascii_case(target_group)
                && (!b.is_external() || b.is_writable())
            {
                if let Some(ref cold) = b.hvxgrp_cold_source {
                    if path_has_ext(&cold.path, "hvxgrp") {
                        return Some(cold.path.clone());
                    }
                }
                if let Some(ref p) = b.source_path {
                    if path_has_ext(p, "hvxgrp") {
                        return Some(p.clone());
                    }
                }
            }
            None
        }) {
            return Some(existing);
        }
        if self.project_dir.is_some() && self.project_mode == ProjectMode::Native {
            return Some(self.resolve_hvxgrp_path_for_group(target_group, None));
        }
        None
    }

    fn resolve_writable_surface_group_hvxsfc(&self, target_group: &str) -> Option<PathBuf> {
        if let Some(existing) = self.surfaces.iter().find_map(|s| {
            if s.resolved_group_name().eq_ignore_ascii_case(target_group)
                && (!s.is_external() || s.is_writable())
            {
                if let Some(ref cold) = s.hvxsfc_cold_source {
                    if path_has_ext(&cold.path, "hvxsfc") {
                        return Some(cold.path.clone());
                    }
                }
                if let Some(ref p) = s.source_path {
                    if path_has_ext(p, "hvxsfc") {
                        return Some(p.clone());
                    }
                }
            }
            None
        }) {
            return Some(existing);
        }
        if self.project_dir.is_some() && self.project_mode == ProjectMode::Native {
            return self.resolve_hvxsfc_group_path(target_group);
        }
        None
    }

    /// Move or copy a CAD layer into `target_group`.
    /// Persists into target `.hvxgrp` when backed by a writable project container, and deletes from
    /// source `.hvxgrp` on Move ONLY for internal `.hvxgrp` containers (never mutates `[External]` or `.dgn`).
    pub fn transfer_cad_layer_to_group(
        &mut self,
        boundary_id: &str,
        target_group: &str,
        mode: LayerTransferMode,
    ) -> Result<String, AppError> {
        let trimmed_group = target_group.trim();
        if trimmed_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target group name cannot be empty".to_string(),
            ));
        }
        self.ensure_cad_layer_not_edit_locked(boundary_id, "transfer")?;

        let src_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == boundary_id)
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
        if self.boundaries[src_idx].is_missing() {
            return Err(AppError::InvalidParameter(format!(
                "CAD layer '{}' source file is missing on disk",
                self.boundaries[src_idx].name
            )));
        }
        if mode == LayerTransferMode::Move
            && self.boundaries[src_idx].is_external()
            && !self.boundaries[src_idx].is_writable()
        {
            return Err(AppError::InvalidParameter(format!(
                "cannot move [External] Read-Only CAD layer '{}' — use Copy or unlock first",
                self.boundaries[src_idx].name
            )));
        }
        if self.is_cad_group_read_only_external(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "cannot transfer into [External] Read-Only CAD group '{trimmed_group}'"
            )));
        }
        let source_group = self.boundaries[src_idx].resolved_file_group();
        if mode == LayerTransferMode::Move && source_group.eq_ignore_ascii_case(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "CAD layer '{}' is already in group '{source_group}'",
                self.boundaries[src_idx].name
            )));
        }

        // Preserve exact existing group casing if the target group is already loaded.
        let existing_group_name = self
            .ordered_cad_groups()
            .into_iter()
            .find(|(g, _)| g.eq_ignore_ascii_case(trimmed_group))
            .map(|(g, _)| g);
        let source_deletable_hvxgrp = if mode == LayerTransferMode::Move {
            self.resolve_deletable_cad_layer_hvxgrp(boundary_id)
        } else {
            None
        };
        let target_hvxgrp_path = self.resolve_writable_cad_group_hvxgrp(trimmed_group);

        if let Some(target_path) = target_hvxgrp_path {
            self.hydrate_cad_layer(boundary_id)?;
            let src_idx = self
                .boundaries
                .iter()
                .position(|b| b.id == boundary_id)
                .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;

            let src_name = self.boundaries[src_idx].name.clone();
            let raw_clone = self.boundaries[src_idx]
                .raw_data
                .clone()
                .unwrap_or_default();
            let source_file = self.boundaries[src_idx]
                .source_path
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned);
            let source_sha256 = self.boundaries[src_idx]
                .audit_recipe
                .as_ref()
                .and_then(|r| r.source_sha256.clone());

            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent).map_err(IoError::Io)?;
            }
            let target_safe_opts = self.safe_write_opts_for(&target_path);
            let input = HvxGrpLayerInput {
                name: src_name.clone(),
                data: raw_clone,
                source_file,
                source_sha256,
            };
            let (new_index, final_names, fp) = upsert_layers_into_hvxgrp(
                &target_path,
                &[input],
                LayerConflictPolicy::AutoRename,
                &target_safe_opts,
            )
            .map_err(|err| self.handle_mutation_io_error(err))?;
            let final_name = final_names
                .into_iter()
                .next()
                .unwrap_or_else(|| src_name.clone());
            let new_entry = find_hvxgrp_entry(&new_index, &final_name)
                .cloned()
                .ok_or_else(|| {
                    IoError::InvalidHvxGrp(format!(
                        "upserted layer '{final_name}' missing from '{}'",
                        target_path.display()
                    ))
                })?;

            let resolved_group =
                existing_group_name.unwrap_or_else(|| group_display_name_from_path(&target_path));
            let new_origin = self.classify_source_origin(&target_path);

            let result_id = match mode {
                LayerTransferMode::Move => {
                    if let Some((src_path, src_entry_name)) = source_deletable_hvxgrp {
                        if normalize_path_key(&src_path) != normalize_path_key(&target_path)
                            && src_path.is_file()
                        {
                            let src_safe_opts = self.safe_write_opts_for(&src_path);
                            match delete_layer_from_hvxgrp(
                                &src_path,
                                &src_entry_name,
                                &src_safe_opts,
                            ) {
                                Ok((src_index, src_fp)) => {
                                    self.refresh_hvxgrp_cold_indices(&src_path, &src_index);
                                    self.loaded_file_fingerprints.insert(src_path, src_fp);
                                }
                                Err(src_err) => {
                                    let mut rollback_opts = self.safe_write_opts_for(&target_path);
                                    rollback_opts.expected_fingerprint = Some(fp.clone());
                                    match delete_layer_from_hvxgrp(
                                        &target_path,
                                        &final_name,
                                        &rollback_opts,
                                    ) {
                                        Ok((rb_index, rb_fp)) => {
                                            self.loaded_file_fingerprints
                                                .insert(target_path.clone(), rb_fp);
                                            self.refresh_hvxgrp_cold_indices(
                                                &target_path,
                                                &rb_index,
                                            );
                                            return Err(self.handle_mutation_io_error(src_err));
                                        }
                                        Err(rb_err) => {
                                            self.loaded_file_fingerprints
                                                .insert(target_path.clone(), fp);
                                            self.refresh_hvxgrp_cold_indices(
                                                &target_path,
                                                &new_index,
                                            );
                                            let src_err_text = src_err.to_string();
                                            let _ = self.handle_mutation_io_error(src_err);
                                            let msg = format!(
                                                "Move failed while deleting source '{}' ({src_err_text}) and rollback of '{}' in target '{}' also failed ({rb_err}). A copy now exists in both groups.",
                                                src_path.display(),
                                                final_name,
                                                target_path.display(),
                                            );
                                            self.status_message = msg.clone();
                                            self.last_error = Some(msg.clone());
                                            return Err(AppError::Io(IoError::Io(
                                                std::io::Error::other(msg),
                                            )));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    self.loaded_file_fingerprints
                        .insert(target_path.clone(), fp);
                    self.refresh_hvxgrp_cold_indices(&target_path, &new_index);
                    self.ensure_cad_group(&resolved_group);
                    let new_cold = HvxGrpColdSource {
                        path: target_path.clone(),
                        index: new_index,
                        entry: new_entry,
                    };
                    if let Some(bnd) = self.boundaries.get_mut(src_idx) {
                        bnd.name = final_name.clone();
                        bnd.file_group_name = Some(resolved_group.clone());
                        bnd.source_path = Some(target_path);
                        bnd.source_origin = new_origin;
                        bnd.source_status = ExternalLinkStatus::Available;
                        bnd.cold_source = None;
                        bnd.hvxgrp_cold_source = Some(new_cold);
                    }
                    self.edit.clear_layer_stack(boundary_id);
                    self.selected_tree_item =
                        Some(SelectedTreeItem::CadLayer(boundary_id.to_string()));
                    self.status_message =
                        format!("Moved CAD layer '{final_name}' to group '{resolved_group}'.");
                    boundary_id.to_string()
                }
                LayerTransferMode::Copy => {
                    self.loaded_file_fingerprints
                        .insert(target_path.clone(), fp);
                    self.refresh_hvxgrp_cold_indices(&target_path, &new_index);
                    self.ensure_cad_group(&resolved_group);
                    let new_cold = HvxGrpColdSource {
                        path: target_path.clone(),
                        index: new_index,
                        entry: new_entry,
                    };
                    let new_id = self.alloc_layer_id("cad");
                    self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
                    let tick = self.cad_cache_tick;
                    let src = &self.boundaries[src_idx];
                    let cloned = BoundaryLayerState {
                        id: new_id.clone(),
                        name: final_name.clone(),
                        source_path: Some(target_path),
                        file_group_name: Some(resolved_group.clone()),
                        features: src.features.clone(),
                        raw_data: src.raw_data.clone(),
                        cold_source: None,
                        hvxgrp_cold_source: Some(new_cold),
                        estimated_ram_bytes: src.estimated_ram_bytes,
                        last_access_tick: tick,
                        bounds_aabb: src.bounds_aabb,
                        built_surface_id: None,
                        visible: src.visible,
                        display_visible: src.display_visible,
                        color: src.color,
                        line_width_px: src.line_width_px,
                        linetype: src.linetype.clone(),
                        use_entity_styles: src.use_entity_styles,
                        elevation_z: src.elevation_z,
                        show_texts: src.show_texts,
                        show_annotations: src.show_annotations,
                        texts: src.texts.clone(),
                        audit_recipe: src.audit_recipe.clone(),
                        source_origin: new_origin,
                        source_status: ExternalLinkStatus::Available,
                    };
                    self.boundaries.push(cloned);
                    self.sync_boundary_layer(&new_id)?;
                    self.selected_tree_item = Some(SelectedTreeItem::CadLayer(new_id.clone()));
                    self.status_message =
                        format!("Copied CAD layer '{final_name}' to group '{resolved_group}'.");
                    new_id
                }
            };
            self.refresh_workspace_entries_sync();
            self.mark_project_dirty();
            self.last_error = None;
            return Ok(result_id);
        }

        // In-memory transfer (Standalone / Scratch / Sidecar — no disk mutation).
        let resolved_group = existing_group_name.unwrap_or_else(|| trimmed_group.to_string());
        self.ensure_cad_group(&resolved_group);
        let existing_names: Vec<String> = self
            .boundaries
            .iter()
            .filter(|b| {
                b.resolved_file_group()
                    .eq_ignore_ascii_case(&resolved_group)
            })
            .map(|b| b.name.clone())
            .collect();

        let result_id = match mode {
            LayerTransferMode::Move => {
                let final_name =
                    dedup_layer_name_in_group(&existing_names, &self.boundaries[src_idx].name);
                if let Some(bnd) = self.boundaries.get_mut(src_idx) {
                    bnd.name = final_name.clone();
                    bnd.file_group_name = Some(resolved_group.clone());
                }
                self.selected_tree_item = Some(SelectedTreeItem::CadLayer(boundary_id.to_string()));
                self.status_message =
                    format!("Moved CAD layer '{final_name}' to group '{resolved_group}'.");
                boundary_id.to_string()
            }
            LayerTransferMode::Copy => {
                self.hydrate_cad_layer(boundary_id)?;
                let src_idx = self
                    .boundaries
                    .iter()
                    .position(|b| b.id == boundary_id)
                    .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
                let final_name =
                    dedup_layer_name_in_group(&existing_names, &self.boundaries[src_idx].name);
                let new_id = self.alloc_layer_id("cad");
                self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
                let tick = self.cad_cache_tick;
                let src = &self.boundaries[src_idx];
                let cloned = BoundaryLayerState {
                    id: new_id.clone(),
                    name: final_name.clone(),
                    source_path: None,
                    file_group_name: Some(resolved_group.clone()),
                    features: src.features.clone(),
                    raw_data: src.raw_data.clone(),
                    cold_source: None,
                    hvxgrp_cold_source: None,
                    estimated_ram_bytes: src.estimated_ram_bytes,
                    last_access_tick: tick,
                    bounds_aabb: src.bounds_aabb,
                    built_surface_id: None,
                    visible: src.visible,
                    display_visible: src.display_visible,
                    color: src.color,
                    line_width_px: src.line_width_px,
                    linetype: src.linetype.clone(),
                    use_entity_styles: src.use_entity_styles,
                    elevation_z: src.elevation_z,
                    show_texts: src.show_texts,
                    show_annotations: src.show_annotations,
                    texts: src.texts.clone(),
                    audit_recipe: src.audit_recipe.clone(),
                    source_origin: None,
                    source_status: ExternalLinkStatus::Available,
                };
                self.boundaries.push(cloned);
                self.sync_boundary_layer(&new_id)?;
                self.selected_tree_item = Some(SelectedTreeItem::CadLayer(new_id.clone()));
                self.status_message =
                    format!("Copied CAD layer '{final_name}' to group '{resolved_group}'.");
                new_id
            }
        };
        self.mark_project_dirty();
        self.last_error = None;
        Ok(result_id)
    }

    /// Move or copy a Surface layer into `target_group`.
    /// Persists into target `.hvxsfc` when backed by a writable project container, and deletes from
    /// source `.hvxsfc` on Move ONLY for internal `.hvxsfc` containers (never mutates `[External]`).
    pub fn transfer_surface_to_group(
        &mut self,
        surface_id: &str,
        target_group: &str,
        mode: LayerTransferMode,
    ) -> Result<String, AppError> {
        let trimmed_group = target_group.trim();
        if trimmed_group.is_empty() {
            return Err(AppError::InvalidParameter(
                "target group name cannot be empty".to_string(),
            ));
        }

        let src_idx = self
            .surfaces
            .iter()
            .position(|s| s.id == surface_id)
            .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;
        if self.surfaces[src_idx].is_missing() {
            return Err(AppError::InvalidParameter(format!(
                "surface '{}' source file is missing on disk",
                self.surfaces[src_idx].name
            )));
        }
        if mode == LayerTransferMode::Move
            && self.surfaces[src_idx].is_external()
            && !self.surfaces[src_idx].is_writable()
        {
            return Err(AppError::InvalidParameter(format!(
                "cannot move [External] Read-Only surface '{}' — use Copy or unlock first",
                self.surfaces[src_idx].name
            )));
        }
        if self.is_surface_group_read_only_external(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "cannot transfer into [External] Read-Only surface group '{trimmed_group}'"
            )));
        }
        let source_group = self.surfaces[src_idx].resolved_group_name();
        if mode == LayerTransferMode::Move && source_group.eq_ignore_ascii_case(trimmed_group) {
            return Err(AppError::InvalidParameter(format!(
                "surface '{}' is already in group '{source_group}'",
                self.surfaces[src_idx].name
            )));
        }

        let existing_group_name = self
            .ordered_surface_groups()
            .into_iter()
            .find(|(g, _)| g.eq_ignore_ascii_case(trimmed_group))
            .map(|(g, _)| g);
        let source_deletable_hvxsfc = if mode == LayerTransferMode::Move {
            self.resolve_deletable_surface_hvxsfc(surface_id)
        } else {
            None
        };
        let target_hvxsfc_path = self.resolve_writable_surface_group_hvxsfc(trimmed_group);

        if let Some(target_path) = target_hvxsfc_path {
            self.hydrate_surface_layer(surface_id)?;
            let src_idx = self
                .surfaces
                .iter()
                .position(|s| s.id == surface_id)
                .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;

            let src_name = self.surfaces[src_idx].name.clone();
            let tin_clone = self.surfaces[src_idx]
                .tin
                .as_deref()
                .cloned()
                .ok_or_else(|| {
                    AppError::InvalidParameter(format!(
                        "surface '{src_name}' has no resident TIN mesh"
                    ))
                })?;
            let solid_color = self.surfaces[src_idx].solid_color;
            let audit_recipe = self.surfaces[src_idx].audit_recipe.clone();
            let source_file = self.surfaces[src_idx]
                .source_path
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned);
            let source_sha256 = audit_recipe.as_ref().and_then(|r| r.source_sha256.clone());

            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent).map_err(IoError::Io)?;
            }
            let target_safe_opts = self.safe_write_opts_for(&target_path);
            let input = HvxSfcSurfaceInput {
                name: src_name.clone(),
                tin: tin_clone,
                solid_color,
                audit_recipe,
                source_file,
                source_sha256,
            };
            let (new_index, final_names, fp) = upsert_surfaces_into_hvxsfc(
                &target_path,
                &[input],
                SurfaceConflictPolicy::AutoRename,
                &target_safe_opts,
            )
            .map_err(|err| self.handle_mutation_io_error(err))?;
            let final_name = final_names
                .into_iter()
                .next()
                .unwrap_or_else(|| src_name.clone());
            let new_entry = new_index
                .surfaces
                .iter()
                .find(|e| e.name == final_name)
                .cloned()
                .ok_or_else(|| {
                    IoError::InvalidHvxSfc(format!(
                        "upserted surface '{final_name}' missing from '{}'",
                        target_path.display()
                    ))
                })?;

            let resolved_group = existing_group_name
                .unwrap_or_else(|| surface_group_display_name_from_path(&target_path));
            let new_origin = self.classify_source_origin(&target_path);

            let result_id = match mode {
                LayerTransferMode::Move => {
                    if let Some((src_path, src_entry_name)) = source_deletable_hvxsfc {
                        if normalize_path_key(&src_path) != normalize_path_key(&target_path)
                            && src_path.is_file()
                        {
                            let src_safe_opts = self.safe_write_opts_for(&src_path);
                            match delete_surface_from_hvxsfc(
                                &src_path,
                                &src_entry_name,
                                &src_safe_opts,
                            ) {
                                Ok((src_index, src_fp)) => {
                                    self.refresh_hvxsfc_cold_indices(&src_path, &src_index);
                                    self.loaded_file_fingerprints.insert(src_path, src_fp);
                                }
                                Err(src_err) => {
                                    let mut rollback_opts = self.safe_write_opts_for(&target_path);
                                    rollback_opts.expected_fingerprint = Some(fp.clone());
                                    match delete_surface_from_hvxsfc(
                                        &target_path,
                                        &final_name,
                                        &rollback_opts,
                                    ) {
                                        Ok((rb_index, rb_fp)) => {
                                            self.loaded_file_fingerprints
                                                .insert(target_path.clone(), rb_fp);
                                            self.refresh_hvxsfc_cold_indices(
                                                &target_path,
                                                &rb_index,
                                            );
                                            return Err(self.handle_mutation_io_error(src_err));
                                        }
                                        Err(rb_err) => {
                                            self.loaded_file_fingerprints
                                                .insert(target_path.clone(), fp);
                                            self.refresh_hvxsfc_cold_indices(
                                                &target_path,
                                                &new_index,
                                            );
                                            let src_err_text = src_err.to_string();
                                            let _ = self.handle_mutation_io_error(src_err);
                                            let msg = format!(
                                                "Move failed while deleting source '{}' ({src_err_text}) and rollback of '{}' in target '{}' also failed ({rb_err}). A copy now exists in both groups.",
                                                src_path.display(),
                                                final_name,
                                                target_path.display(),
                                            );
                                            self.status_message = msg.clone();
                                            self.last_error = Some(msg.clone());
                                            return Err(AppError::Io(IoError::Io(
                                                std::io::Error::other(msg),
                                            )));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    self.loaded_file_fingerprints
                        .insert(target_path.clone(), fp);
                    self.refresh_hvxsfc_cold_indices(&target_path, &new_index);
                    self.ensure_surface_group(&resolved_group);
                    let new_cold = HvxSfcColdSource {
                        path: target_path.clone(),
                        index: new_index,
                        entry: new_entry,
                    };
                    if let Some(surf) = self.surfaces.get_mut(src_idx) {
                        surf.name = final_name.clone();
                        surf.group_name = Some(resolved_group.clone());
                        surf.source_path = Some(target_path);
                        surf.source_origin = new_origin;
                        surf.source_status = ExternalLinkStatus::Available;
                        surf.hvxsfc_cold_source = Some(new_cold);
                    }
                    self.selected_tree_item =
                        Some(SelectedTreeItem::Surface(surface_id.to_string()));
                    self.status_message =
                        format!("Moved surface '{final_name}' to group '{resolved_group}'.");
                    surface_id.to_string()
                }
                LayerTransferMode::Copy => {
                    self.loaded_file_fingerprints
                        .insert(target_path.clone(), fp);
                    self.refresh_hvxsfc_cold_indices(&target_path, &new_index);
                    self.ensure_surface_group(&resolved_group);
                    let new_cold = HvxSfcColdSource {
                        path: target_path.clone(),
                        index: new_index,
                        entry: new_entry,
                    };
                    let new_id = self.alloc_layer_id("surf");
                    self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
                    let tick = self.surface_cache_tick;
                    let src = &self.surfaces[src_idx];
                    let cloned = SurfaceLayerState {
                        id: new_id.clone(),
                        name: final_name.clone(),
                        source_path: Some(target_path),
                        source_layer_name: src.source_layer_name.clone(),
                        group_name: Some(resolved_group.clone()),
                        tin: src.tin.clone(),
                        bvh: src.bvh.clone(),
                        hvxsfc_cold_source: Some(new_cold),
                        estimated_ram_bytes: src.estimated_ram_bytes,
                        last_access_tick: tick,
                        cached_aabb: src.cached_aabb,
                        cached_vertex_count: src.cached_vertex_count,
                        cached_triangle_count: src.cached_triangle_count,
                        cached_breakline_count: src.cached_breakline_count,
                        active_area_2d_m2: src.active_area_2d_m2,
                        visible: src.visible,
                        display_visible: src.display_visible,
                        show_mesh: src.show_mesh,
                        show_wireframe: src.show_wireframe,
                        show_breaklines: src.show_breaklines,
                        show_contours: src.show_contours,
                        show_annotations: src.show_annotations,
                        solid_color: src.solid_color,
                        wireframe_color: src.wireframe_color,
                        breakline_color: src.breakline_color,
                        contour_major_color: src.contour_major_color,
                        contour_minor_color: src.contour_minor_color,
                        color_choice: src.color_choice,
                        shading_mode: src.shading_mode,
                        contour_interval: src.contour_interval,
                        contour_major_interval: src.contour_major_interval,
                        contours_built_for: None,
                        wireframe_built: false,
                        breaklines_built: false,
                        overdig_tolerance_m: src.overdig_tolerance_m,
                        overdig_max_abs_dev_m: src.overdig_max_abs_dev_m,
                        overdig_design_layer_id: src.overdig_design_layer_id.clone(),
                        overdig_computed_for: None,
                        diagnostics_warnings: src.diagnostics_warnings,
                        diagnostics_hard_warnings: src.diagnostics_hard_warnings,
                        audit_recipe: src.audit_recipe.clone(),
                        source_origin: new_origin,
                        source_status: ExternalLinkStatus::Available,
                    };
                    self.surfaces.push(cloned);
                    self.sync_surface_layer(&new_id)?;
                    self.selected_tree_item = Some(SelectedTreeItem::Surface(new_id.clone()));
                    self.status_message =
                        format!("Copied surface '{final_name}' to group '{resolved_group}'.");
                    new_id
                }
            };
            self.refresh_workspace_entries_sync();
            self.mark_project_dirty();
            self.last_error = None;
            return Ok(result_id);
        }

        // In-memory transfer (Standalone / Scratch / Sidecar — no disk mutation).
        let resolved_group = existing_group_name.unwrap_or_else(|| trimmed_group.to_string());
        self.ensure_surface_group(&resolved_group);
        let existing_names: Vec<String> = self
            .surfaces
            .iter()
            .filter(|s| {
                s.resolved_group_name()
                    .eq_ignore_ascii_case(&resolved_group)
            })
            .map(|s| s.name.clone())
            .collect();

        let result_id = match mode {
            LayerTransferMode::Move => {
                let final_name =
                    dedup_layer_name_in_group(&existing_names, &self.surfaces[src_idx].name);
                if let Some(surf) = self.surfaces.get_mut(src_idx) {
                    surf.name = final_name.clone();
                    surf.group_name = Some(resolved_group.clone());
                }
                self.selected_tree_item = Some(SelectedTreeItem::Surface(surface_id.to_string()));
                self.status_message =
                    format!("Moved surface '{final_name}' to group '{resolved_group}'.");
                surface_id.to_string()
            }
            LayerTransferMode::Copy => {
                self.hydrate_surface_layer(surface_id)?;
                let src_idx = self
                    .surfaces
                    .iter()
                    .position(|s| s.id == surface_id)
                    .ok_or_else(|| AppError::LayerNotFound(surface_id.to_string()))?;
                let final_name =
                    dedup_layer_name_in_group(&existing_names, &self.surfaces[src_idx].name);
                let new_id = self.alloc_layer_id("surf");
                self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
                let tick = self.surface_cache_tick;
                let src = &self.surfaces[src_idx];
                let cloned = SurfaceLayerState {
                    id: new_id.clone(),
                    name: final_name.clone(),
                    source_path: None,
                    source_layer_name: src.source_layer_name.clone(),
                    group_name: Some(resolved_group.clone()),
                    tin: src.tin.clone(),
                    bvh: src.bvh.clone(),
                    hvxsfc_cold_source: None,
                    estimated_ram_bytes: src.estimated_ram_bytes,
                    last_access_tick: tick,
                    cached_aabb: src.cached_aabb,
                    cached_vertex_count: src.cached_vertex_count,
                    cached_triangle_count: src.cached_triangle_count,
                    cached_breakline_count: src.cached_breakline_count,
                    active_area_2d_m2: src.active_area_2d_m2,
                    visible: src.visible,
                    display_visible: src.display_visible,
                    show_mesh: src.show_mesh,
                    show_wireframe: src.show_wireframe,
                    show_breaklines: src.show_breaklines,
                    show_contours: src.show_contours,
                    show_annotations: src.show_annotations,
                    solid_color: src.solid_color,
                    wireframe_color: src.wireframe_color,
                    breakline_color: src.breakline_color,
                    contour_major_color: src.contour_major_color,
                    contour_minor_color: src.contour_minor_color,
                    color_choice: src.color_choice,
                    shading_mode: src.shading_mode,
                    contour_interval: src.contour_interval,
                    contour_major_interval: src.contour_major_interval,
                    contours_built_for: None,
                    wireframe_built: false,
                    breaklines_built: false,
                    overdig_tolerance_m: src.overdig_tolerance_m,
                    overdig_max_abs_dev_m: src.overdig_max_abs_dev_m,
                    overdig_design_layer_id: src.overdig_design_layer_id.clone(),
                    overdig_computed_for: None,
                    diagnostics_warnings: src.diagnostics_warnings,
                    diagnostics_hard_warnings: src.diagnostics_hard_warnings,
                    audit_recipe: src.audit_recipe.clone(),
                    source_origin: None,
                    source_status: ExternalLinkStatus::Available,
                };
                self.surfaces.push(cloned);
                self.sync_surface_layer(&new_id)?;
                self.selected_tree_item = Some(SelectedTreeItem::Surface(new_id.clone()));
                self.status_message =
                    format!("Copied surface '{final_name}' to group '{resolved_group}'.");
                new_id
            }
        };
        self.mark_project_dirty();
        self.last_error = None;
        Ok(result_id)
    }

    /// Rename a surface in the Layer Tree and (if backed by a writable `.hvxsfc` container)
    /// update its name inside the `.hvxsfc` file on disk.
    pub fn rename_surface_layer(
        &mut self,
        layer_id: &str,
        new_name: &str,
    ) -> Result<String, AppError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidParameter(
                "surface name cannot be empty".to_string(),
            ));
        }
        let idx = self
            .surfaces
            .iter()
            .position(|s| s.id == layer_id)
            .ok_or_else(|| AppError::LayerNotFound(layer_id.to_string()))?;

        let old_name = self.surfaces[idx].name.clone();
        if old_name == trimmed {
            return Ok(old_name);
        }

        let cold_info = {
            let s = &self.surfaces[idx];
            let can_write = !s.is_external() || s.is_writable();
            if can_write {
                s.hvxsfc_cold_source
                    .as_ref()
                    .map(|c| (c.path.clone(), c.entry.name.clone()))
            } else {
                None
            }
        };

        if let Some((path, entry_name)) = cold_info {
            if path.is_file() {
                let safe_opts = self.safe_write_opts_for(&path);
                let (new_index, fp) =
                    rename_surface_in_hvxsfc(&path, &entry_name, trimmed, &safe_opts)
                        .map_err(|err| self.handle_mutation_io_error(err))?;
                self.surfaces[idx].name = trimmed.to_string();
                if let Some(ref mut cold) = self.surfaces[idx].hvxsfc_cold_source {
                    cold.entry.name = trimmed.to_string();
                }
                self.refresh_hvxsfc_cold_indices(&path, &new_index);
                self.loaded_file_fingerprints.insert(path, fp);
            } else {
                self.surfaces[idx].name = trimmed.to_string();
            }
        } else {
            self.surfaces[idx].name = trimmed.to_string();
        }

        self.status_message = format!("Renamed surface '{old_name}' -> '{trimmed}'.");
        self.mark_project_dirty();
        Ok(trimmed.to_string())
    }

    fn refresh_hvxsfc_cold_indices(&mut self, path: &Path, new_index: &HvxSfcIndex) {
        let key = normalize_path_key(path);
        for s in &mut self.surfaces {
            if let Some(ref mut cold) = s.hvxsfc_cold_source {
                if normalize_path_key(&cold.path) == key {
                    cold.index = new_index.clone();
                    if let Some(updated_entry) = new_index
                        .surfaces
                        .iter()
                        .find(|e| e.name == cold.entry.name)
                    {
                        cold.entry = updated_entry.clone();
                    }
                }
            }
        }
    }
}
