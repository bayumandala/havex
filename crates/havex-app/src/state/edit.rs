//! Headless CAD element edit command stack (`DEC-019`, `DEC-020`).
//!
//! Stores per-entity snapshots (`f64` geometry + parallel CAD attributes) so every edit tool
//! produces an atomic [`EditChangeSet`] with bit-exact undo/redo and invariant checks on
//! [`RawImportData`].

use havex_geom::{Polyline3D, TextAnnotation, Vec3};
use havex_io::{CadEntityStyle, CadMarkerStyle, EntityMetadata, LineTypePattern, RawImportData};
use std::collections::{HashSet, VecDeque};
use std::mem::size_of;
use thiserror::Error;

/// Default maximum number of undo/redo steps retained per layer edit stack.
pub const DEFAULT_MAX_EDIT_STEPS: usize = 200;

/// Default maximum estimated snapshot memory budget retained per layer edit stack (256 MiB).
pub const DEFAULT_MAX_EDIT_BYTES: usize = 256 * 1024 * 1024;

/// Editable CAD entity categories inside a `.hvxgrp` layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditEntityKind {
    Point,
    Polyline,
    Text,
}

/// Complete `f64` geometry and parallel attribute snapshot for one editable CAD entity.
#[derive(Debug, Clone, PartialEq)]
pub enum EntitySnapshot {
    Point {
        position: Vec3,
        layer: String,
        color: Option<[f32; 4]>,
        marker: Option<CadMarkerStyle>,
        metadata: Option<EntityMetadata>,
    },
    Polyline {
        polyline: Polyline3D,
        style: Option<CadEntityStyle>,
        metadata: Option<EntityMetadata>,
    },
    Text {
        annotation: TextAnnotation,
        metadata: Option<EntityMetadata>,
    },
}

impl EntitySnapshot {
    /// Returns the entity kind represented by this snapshot.
    #[inline]
    pub fn kind(&self) -> EditEntityKind {
        match self {
            Self::Point { .. } => EditEntityKind::Point,
            Self::Polyline { .. } => EditEntityKind::Polyline,
            Self::Text { .. } => EditEntityKind::Text,
        }
    }

    /// Returns the optional metadata stored on this snapshot.
    #[inline]
    pub fn metadata(&self) -> Option<&EntityMetadata> {
        match self {
            Self::Point { metadata, .. }
            | Self::Polyline { metadata, .. }
            | Self::Text { metadata, .. } => metadata.as_ref(),
        }
    }

    /// Returns a cloned snapshot with its `metadata` replaced (normalizing empty metadata to `None`).
    #[must_use]
    pub fn with_metadata(mut self, metadata: Option<EntityMetadata>) -> Self {
        let normalized = normalize_metadata_opt(metadata);
        match &mut self {
            Self::Point { metadata: m, .. }
            | Self::Polyline { metadata: m, .. }
            | Self::Text { metadata: m, .. } => *m = normalized,
        }
        self
    }

    /// Deterministic estimated memory footprint of this snapshot in bytes.
    pub fn estimated_bytes(&self) -> usize {
        let base = size_of::<Self>();
        match self {
            Self::Point {
                layer, metadata, ..
            } => base
                .saturating_add(layer.len())
                .saturating_add(metadata.as_ref().map_or(0, estimated_metadata_bytes)),
            Self::Polyline {
                polyline,
                style,
                metadata,
            } => {
                let verts = polyline.vertices.len().saturating_mul(size_of::<Vec3>());
                let sid = polyline.string_id.as_ref().map_or(0, String::len);
                let style_bytes = style.as_ref().map_or(0, estimated_style_bytes);
                let meta_bytes = metadata.as_ref().map_or(0, estimated_metadata_bytes);
                base.saturating_add(verts)
                    .saturating_add(polyline.layer.len())
                    .saturating_add(sid)
                    .saturating_add(style_bytes)
                    .saturating_add(meta_bytes)
            }
            Self::Text {
                annotation,
                metadata,
            } => base
                .saturating_add(annotation.text.len())
                .saturating_add(annotation.layer.len())
                .saturating_add(metadata.as_ref().map_or(0, estimated_metadata_bytes)),
        }
    }

    /// Capture an existing entity's `(index, snapshot)` from `raw` by its stable `entity_id`.
    ///
    /// Returns `None` if `entity_id == 0`, the ID is not present, or the parallel arrays are
    /// shorter than the found index.
    pub fn capture_from_raw(
        raw: &RawImportData,
        kind: EditEntityKind,
        entity_id: u64,
    ) -> Option<(usize, Self)> {
        if entity_id == 0 {
            return None;
        }
        let metadata = raw.entity_metadata(entity_id).cloned();
        match kind {
            EditEntityKind::Point => {
                let index = raw
                    .entity_ids
                    .point_ids
                    .iter()
                    .position(|&id| id == entity_id)?;
                let position = *raw.points.points.get(index)?;
                let layer = raw.points.layers.get(index)?.clone();
                let color = *raw.point_colors.get(index)?;
                let marker = raw.point_markers.get(index).copied().flatten();
                Some((
                    index,
                    Self::Point {
                        position,
                        layer,
                        color,
                        marker,
                        metadata,
                    },
                ))
            }
            EditEntityKind::Polyline => {
                let index = raw
                    .entity_ids
                    .polyline_ids
                    .iter()
                    .position(|&id| id == entity_id)?;
                let polyline = raw.strings.polylines.get(index)?.clone();
                let style = raw.polyline_styles.get(index)?.clone();
                Some((
                    index,
                    Self::Polyline {
                        polyline,
                        style,
                        metadata,
                    },
                ))
            }
            EditEntityKind::Text => {
                let index = raw
                    .entity_ids
                    .text_ids
                    .iter()
                    .position(|&id| id == entity_id)?;
                let annotation = raw.texts.get(index)?.clone();
                Some((
                    index,
                    Self::Text {
                        annotation,
                        metadata,
                    },
                ))
            }
        }
    }
}

fn normalize_metadata_opt(metadata: Option<EntityMetadata>) -> Option<EntityMetadata> {
    let mut meta = metadata?;
    if meta.name.as_deref().is_some_and(str::is_empty) {
        meta.name = None;
    }
    if meta.group.as_deref().is_some_and(str::is_empty) {
        meta.group = None;
    }
    if meta.is_empty() {
        None
    } else {
        Some(meta)
    }
}

fn estimated_metadata_bytes(meta: &EntityMetadata) -> usize {
    let name_bytes = meta.name.as_ref().map_or(0, String::len);
    let group_bytes = meta.group.as_ref().map_or(0, String::len);
    let custom_bytes = meta.custom.iter().fold(0usize, |acc, (k, v)| {
        acc.saturating_add(k.len())
            .saturating_add(v.len())
            .saturating_add(size_of::<(String, String)>())
    });
    size_of::<EntityMetadata>()
        .saturating_add(name_bytes)
        .saturating_add(group_bytes)
        .saturating_add(custom_bytes)
}

fn estimated_style_bytes(style: &CadEntityStyle) -> usize {
    let name_bytes = style.linetype_name.as_ref().map_or(0, String::len);
    let pattern_bytes = match &style.linetype {
        Some(LineTypePattern::Custom { name, elements_mm }) => name
            .len()
            .saturating_add(elements_mm.len().saturating_mul(size_of::<f64>())),
        _ => 0,
    };
    name_bytes.saturating_add(pattern_bytes)
}

/// Atomic change to a single CAD entity (Add, Modify, or Delete).
#[derive(Debug, Clone, PartialEq)]
pub struct EntityChange {
    pub kind: EditEntityKind,
    pub entity_id: u64,
    pub index: usize,
    pub before: Option<EntitySnapshot>,
    pub after: Option<EntitySnapshot>,
}

impl EntityChange {
    /// Deterministic estimated memory footprint of this change in bytes.
    pub fn estimated_bytes(&self) -> usize {
        let before = self
            .before
            .as_ref()
            .map_or(0, EntitySnapshot::estimated_bytes);
        let after = self
            .after
            .as_ref()
            .map_or(0, EntitySnapshot::estimated_bytes);
        size_of::<Self>()
            .saturating_add(before)
            .saturating_add(after)
    }

    /// Validate structural consistency of this change (non-zero ID, snapshot kind match, non-noop).
    pub fn validate(&self) -> Result<(), EditStackError> {
        if self.entity_id == 0 {
            return Err(EditStackError::InvalidChange {
                reason: "entity_id must be >= 1".to_string(),
            });
        }
        if self.before.is_none() && self.after.is_none() {
            return Err(EditStackError::InvalidChange {
                reason: format!(
                    "change for entity_id {} must specify at least one of before/after",
                    self.entity_id
                ),
            });
        }
        if let Some(before) = &self.before {
            if before.kind() != self.kind {
                return Err(EditStackError::InvalidChange {
                    reason: format!(
                        "before snapshot kind {:?} does not match change kind {:?}",
                        before.kind(),
                        self.kind
                    ),
                });
            }
        }
        if let Some(after) = &self.after {
            if after.kind() != self.kind {
                return Err(EditStackError::InvalidChange {
                    reason: format!(
                        "after snapshot kind {:?} does not match change kind {:?}",
                        after.kind(),
                        self.kind
                    ),
                });
            }
        }
        Ok(())
    }
}

/// One undoable/redoable edit operation containing one or more entity changes.
#[derive(Debug, Clone, PartialEq)]
pub struct EditChangeSet {
    pub label: String,
    pub changes: Vec<EntityChange>,
}

impl EditChangeSet {
    /// Deterministic estimated memory footprint of this changeset in bytes.
    pub fn estimated_bytes(&self) -> usize {
        let changes_bytes = self
            .changes
            .iter()
            .fold(0usize, |acc, c| acc.saturating_add(c.estimated_bytes()));
        size_of::<Self>()
            .saturating_add(self.label.len())
            .saturating_add(changes_bytes)
    }
}

/// Structured errors returned by the headless edit command stack and invariant checks.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum EditStackError {
    #[error("edit changeset contains no changes")]
    EmptyChangeSet,

    #[error("invalid entity change: {reason}")]
    InvalidChange { reason: String },

    #[error("{kind:?} entity_id {entity_id} not found at expected slot")]
    EntityNotFound {
        kind: EditEntityKind,
        entity_id: u64,
    },

    #[error("duplicate entity_id {entity_id} detected")]
    DuplicateEntityId { entity_id: u64 },

    #[error("{kind:?} index {index} out of bounds for length {len}")]
    IndexOutOfBounds {
        kind: EditEntityKind,
        index: usize,
        len: usize,
    },

    #[error("raw import invariant violation: {reason}")]
    InvariantViolation { reason: String },

    #[error("nothing to undo")]
    NothingToUndo,

    #[error("nothing to redo")]
    NothingToRedo,

    #[error("saved state is no longer reachable in edit stack")]
    NoSavedState,
}

/// Allocate the next monotonic non-zero entity ID (`>= 1`) from `raw.entity_ids`.
///
/// Guarantees the returned ID is strictly greater than any existing ID in `raw.entity_ids`,
/// advances `next_entity_id`, and never decrements it.
pub fn allocate_next_entity_id(raw: &mut RawImportData) -> u64 {
    let max_existing = raw
        .entity_ids
        .point_ids
        .iter()
        .chain(raw.entity_ids.polyline_ids.iter())
        .chain(raw.entity_ids.mesh_triangle_ids.iter())
        .chain(raw.entity_ids.text_ids.iter())
        .copied()
        .max()
        .unwrap_or(0);

    let allocated = raw
        .entity_ids
        .next_entity_id
        .max(max_existing.saturating_add(1))
        .max(1);
    raw.entity_ids.next_entity_id = allocated.saturating_add(1);
    allocated
}

/// Verify that all parallel arrays in `raw` are strictly synchronized and all entity IDs are
/// non-zero, globally unique across all 4 ID vectors, and strictly `< next_entity_id`.
pub fn verify_raw_import_invariants(raw: &RawImportData) -> Result<(), EditStackError> {
    let pt_len = raw.points.points.len();
    if raw.points.layers.len() != pt_len
        || raw.point_colors.len() != pt_len
        || (!raw.point_markers.is_empty() && raw.point_markers.len() != pt_len)
        || raw.entity_ids.point_ids.len() != pt_len
    {
        return Err(EditStackError::InvariantViolation {
            reason: format!(
                "point arrays desynchronized: points={}, layers={}, colors={}, markers={}, ids={}",
                pt_len,
                raw.points.layers.len(),
                raw.point_colors.len(),
                raw.point_markers.len(),
                raw.entity_ids.point_ids.len()
            ),
        });
    }

    let pl_len = raw.strings.polylines.len();
    if raw.polyline_styles.len() != pl_len || raw.entity_ids.polyline_ids.len() != pl_len {
        return Err(EditStackError::InvariantViolation {
            reason: format!(
                "polyline arrays desynchronized: polylines={}, styles={}, ids={}",
                pl_len,
                raw.polyline_styles.len(),
                raw.entity_ids.polyline_ids.len()
            ),
        });
    }

    let mesh_len = raw.mesh.triangles.len();
    if raw.mesh.layers.len() != mesh_len
        || raw.mesh_triangle_colors.len() != mesh_len
        || raw.entity_ids.mesh_triangle_ids.len() != mesh_len
    {
        return Err(EditStackError::InvariantViolation {
            reason: format!(
                "mesh triangle arrays desynchronized: triangles={}, layers={}, colors={}, ids={}",
                mesh_len,
                raw.mesh.layers.len(),
                raw.mesh_triangle_colors.len(),
                raw.entity_ids.mesh_triangle_ids.len()
            ),
        });
    }

    let text_len = raw.texts.len();
    if raw.entity_ids.text_ids.len() != text_len {
        return Err(EditStackError::InvariantViolation {
            reason: format!(
                "text arrays desynchronized: texts={}, ids={}",
                text_len,
                raw.entity_ids.text_ids.len()
            ),
        });
    }

    let total_entities = pt_len + pl_len + mesh_len + text_len;
    let mut seen = HashSet::with_capacity(total_entities);
    for &id in raw
        .entity_ids
        .point_ids
        .iter()
        .chain(raw.entity_ids.polyline_ids.iter())
        .chain(raw.entity_ids.mesh_triangle_ids.iter())
        .chain(raw.entity_ids.text_ids.iter())
    {
        if id == 0 {
            return Err(EditStackError::InvariantViolation {
                reason: "entity_id must be non-zero (>= 1)".to_string(),
            });
        }
        if !seen.insert(id) {
            return Err(EditStackError::DuplicateEntityId { entity_id: id });
        }
        if id >= raw.entity_ids.next_entity_id {
            return Err(EditStackError::InvariantViolation {
                reason: format!(
                    "entity_id {} must be strictly less than next_entity_id {}",
                    id, raw.entity_ids.next_entity_id
                ),
            });
        }
    }

    Ok(())
}

/// In-memory per-layer undo/redo command stack with step/byte limits and save-point tracking.
#[derive(Debug, Clone)]
pub struct EditCommandStack {
    entries: VecDeque<EditChangeSet>,
    cursor: usize,
    saved_index: Option<usize>,
    max_steps: usize,
    max_bytes: usize,
    total_bytes: usize,
}

impl Default for EditCommandStack {
    fn default() -> Self {
        Self::new()
    }
}

impl EditCommandStack {
    /// Create an empty edit stack with default limits (`DEFAULT_MAX_EDIT_STEPS`, `DEFAULT_MAX_EDIT_BYTES`).
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_EDIT_STEPS, DEFAULT_MAX_EDIT_BYTES)
    }

    /// Create an empty edit stack with custom step and byte limits.
    pub fn with_limits(max_steps: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            cursor: 0,
            saved_index: Some(0),
            max_steps,
            max_bytes,
            total_bytes: 0,
        }
    }

    /// Validate and apply `changeset` to `raw`, pushing it onto the stack and clearing any redo branch.
    ///
    /// Validation runs before mutating `raw` so failed calls leave `raw` intact.
    pub fn apply(
        &mut self,
        raw: &mut RawImportData,
        changeset: EditChangeSet,
    ) -> Result<(), EditStackError> {
        if changeset.changes.is_empty() {
            return Err(EditStackError::EmptyChangeSet);
        }
        for change in &changeset.changes {
            change.validate()?;
        }
        verify_raw_import_invariants(raw)?;
        dry_run_forward(raw, &changeset.changes)?;

        apply_changes_forward(raw, &changeset.changes)?;
        verify_raw_import_invariants(raw)?;

        // Truncate any redo branch above cursor.
        while self.entries.len() > self.cursor {
            if let Some(removed) = self.entries.pop_back() {
                self.total_bytes = self.total_bytes.saturating_sub(removed.estimated_bytes());
            }
        }
        if self.saved_index.is_some_and(|saved| saved > self.cursor) {
            self.saved_index = None;
        }

        let entry_bytes = changeset.estimated_bytes();
        self.entries.push_back(changeset);
        self.cursor += 1;
        self.total_bytes = self.total_bytes.saturating_add(entry_bytes);

        self.enforce_limits();
        Ok(())
    }

    /// Undo the changeset immediately before `cursor`, reverting its changes in reverse order.
    pub fn undo(&mut self, raw: &mut RawImportData) -> Result<&EditChangeSet, EditStackError> {
        if self.cursor == 0 {
            return Err(EditStackError::NothingToUndo);
        }
        verify_raw_import_invariants(raw)?;

        let target_idx = self.cursor - 1;
        let changeset = self
            .entries
            .get(target_idx)
            .ok_or(EditStackError::NothingToUndo)?;
        dry_run_reverse(raw, &changeset.changes)?;

        apply_changes_reverse(raw, &changeset.changes)?;
        verify_raw_import_invariants(raw)?;

        self.cursor = target_idx;
        self.entries
            .get(target_idx)
            .ok_or(EditStackError::NothingToUndo)
    }

    /// Redo the changeset at `cursor`, re-applying its changes in forward order.
    pub fn redo(&mut self, raw: &mut RawImportData) -> Result<&EditChangeSet, EditStackError> {
        if self.cursor >= self.entries.len() {
            return Err(EditStackError::NothingToRedo);
        }
        verify_raw_import_invariants(raw)?;

        let target_idx = self.cursor;
        let changeset = self
            .entries
            .get(target_idx)
            .ok_or(EditStackError::NothingToRedo)?;
        dry_run_forward(raw, &changeset.changes)?;

        apply_changes_forward(raw, &changeset.changes)?;
        verify_raw_import_invariants(raw)?;

        self.cursor += 1;
        self.entries
            .get(target_idx)
            .ok_or(EditStackError::NothingToRedo)
    }

    /// Record the current `cursor` position as the saved state.
    pub fn mark_saved(&mut self) {
        self.saved_index = Some(self.cursor);
    }

    /// Returns the recorded save-point cursor index, or `None` if it was invalidated/evicted.
    #[inline]
    pub fn saved_index(&self) -> Option<usize> {
        self.saved_index
    }

    /// Returns `true` when the current cursor differs from the recorded save point.
    #[inline]
    pub fn is_dirty(&self) -> bool {
        self.saved_index != Some(self.cursor)
    }

    /// Current undo/redo cursor (`0..=len()`).
    #[inline]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Total number of changesets currently stored in the stack (undo + redo).
    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if the stack contains no changesets.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns `true` if at least one changeset can be undone.
    #[inline]
    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    /// Returns `true` if at least one changeset can be redone.
    #[inline]
    pub fn can_redo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    /// Total estimated bytes of all changesets currently held by the stack.
    #[inline]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Clear all stored changesets and reset cursor/save point to clean `0`.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.cursor = 0;
        self.saved_index = Some(0);
        self.total_bytes = 0;
    }

    /// Move `cursor` back to `saved_index` via undo/redo while preserving redo entries.
    ///
    /// Returns the number of steps undone or redone.
    pub fn discard_to_saved(&mut self, raw: &mut RawImportData) -> Result<usize, EditStackError> {
        let Some(target) = self.saved_index else {
            return Err(EditStackError::NoSavedState);
        };
        let mut steps = 0usize;
        while self.cursor > target {
            self.undo(raw)?;
            steps += 1;
        }
        while self.cursor < target {
            self.redo(raw)?;
            steps += 1;
        }
        Ok(steps)
    }

    fn enforce_limits(&mut self) {
        if self.max_steps == 0 {
            while let Some(evicted) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.estimated_bytes());
                self.cursor = self.cursor.saturating_sub(1);
                self.saved_index = match self.saved_index {
                    Some(0) | None => None,
                    Some(idx) => Some(idx - 1),
                };
            }
            return;
        }

        while (self.entries.len() > self.max_steps || self.total_bytes > self.max_bytes)
            && self.entries.len() > 1
        {
            if let Some(evicted) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.estimated_bytes());
                self.cursor = self.cursor.saturating_sub(1);
                self.saved_index = match self.saved_index {
                    Some(0) | None => None,
                    Some(idx) => Some(idx - 1),
                };
            }
        }
    }
}

struct DryRunIds {
    point_ids: Vec<u64>,
    polyline_ids: Vec<u64>,
    text_ids: Vec<u64>,
    all_ids: HashSet<u64>,
}

impl DryRunIds {
    fn from_raw(raw: &RawImportData) -> Self {
        let mut all_ids = HashSet::with_capacity(
            raw.entity_ids.point_ids.len()
                + raw.entity_ids.polyline_ids.len()
                + raw.entity_ids.mesh_triangle_ids.len()
                + raw.entity_ids.text_ids.len(),
        );
        for &id in raw
            .entity_ids
            .point_ids
            .iter()
            .chain(raw.entity_ids.polyline_ids.iter())
            .chain(raw.entity_ids.mesh_triangle_ids.iter())
            .chain(raw.entity_ids.text_ids.iter())
        {
            all_ids.insert(id);
        }
        Self {
            point_ids: raw.entity_ids.point_ids.clone(),
            polyline_ids: raw.entity_ids.polyline_ids.clone(),
            text_ids: raw.entity_ids.text_ids.clone(),
            all_ids,
        }
    }

    fn ids_mut(&mut self, kind: EditEntityKind) -> &mut Vec<u64> {
        match kind {
            EditEntityKind::Point => &mut self.point_ids,
            EditEntityKind::Polyline => &mut self.polyline_ids,
            EditEntityKind::Text => &mut self.text_ids,
        }
    }

    fn simulate_insert(
        &mut self,
        kind: EditEntityKind,
        index: usize,
        entity_id: u64,
    ) -> Result<(), EditStackError> {
        if self.all_ids.contains(&entity_id) {
            return Err(EditStackError::DuplicateEntityId { entity_id });
        }
        let ids = self.ids_mut(kind);
        if index > ids.len() {
            return Err(EditStackError::IndexOutOfBounds {
                kind,
                index,
                len: ids.len(),
            });
        }
        ids.insert(index, entity_id);
        self.all_ids.insert(entity_id);
        Ok(())
    }

    fn simulate_modify(
        &mut self,
        kind: EditEntityKind,
        index: usize,
        entity_id: u64,
    ) -> Result<(), EditStackError> {
        let ids = self.ids_mut(kind);
        if index >= ids.len() {
            return Err(EditStackError::IndexOutOfBounds {
                kind,
                index,
                len: ids.len(),
            });
        }
        if ids[index] != entity_id {
            return Err(EditStackError::EntityNotFound { kind, entity_id });
        }
        Ok(())
    }

    fn simulate_remove(
        &mut self,
        kind: EditEntityKind,
        index: usize,
        entity_id: u64,
    ) -> Result<(), EditStackError> {
        let ids = self.ids_mut(kind);
        if index >= ids.len() {
            return Err(EditStackError::IndexOutOfBounds {
                kind,
                index,
                len: ids.len(),
            });
        }
        if ids[index] != entity_id {
            return Err(EditStackError::EntityNotFound { kind, entity_id });
        }
        ids.remove(index);
        self.all_ids.remove(&entity_id);
        Ok(())
    }
}

fn dry_run_forward(raw: &RawImportData, changes: &[EntityChange]) -> Result<(), EditStackError> {
    let mut sim = DryRunIds::from_raw(raw);
    for change in changes {
        match (&change.before, &change.after) {
            (None, Some(_)) => sim.simulate_insert(change.kind, change.index, change.entity_id)?,
            (Some(_), Some(_)) => {
                sim.simulate_modify(change.kind, change.index, change.entity_id)?
            }
            (Some(_), None) => sim.simulate_remove(change.kind, change.index, change.entity_id)?,
            (None, None) => {
                return Err(EditStackError::InvalidChange {
                    reason: format!(
                        "change for entity_id {} has neither before nor after",
                        change.entity_id
                    ),
                });
            }
        }
    }
    Ok(())
}

fn dry_run_reverse(raw: &RawImportData, changes: &[EntityChange]) -> Result<(), EditStackError> {
    let mut sim = DryRunIds::from_raw(raw);
    for change in changes.iter().rev() {
        match (&change.before, &change.after) {
            (None, Some(_)) => sim.simulate_remove(change.kind, change.index, change.entity_id)?,
            (Some(_), Some(_)) => {
                sim.simulate_modify(change.kind, change.index, change.entity_id)?
            }
            (Some(_), None) => sim.simulate_insert(change.kind, change.index, change.entity_id)?,
            (None, None) => {
                return Err(EditStackError::InvalidChange {
                    reason: format!(
                        "change for entity_id {} has neither before nor after",
                        change.entity_id
                    ),
                });
            }
        }
    }
    Ok(())
}

fn apply_changes_forward(
    raw: &mut RawImportData,
    changes: &[EntityChange],
) -> Result<(), EditStackError> {
    for change in changes {
        match (&change.before, &change.after) {
            (None, Some(after)) => insert_snapshot(raw, change.index, change.entity_id, after)?,
            (Some(_), Some(after)) => replace_snapshot(raw, change.index, change.entity_id, after)?,
            (Some(_), None) => remove_entity(raw, change.kind, change.index, change.entity_id)?,
            (None, None) => {
                return Err(EditStackError::InvalidChange {
                    reason: format!(
                        "change for entity_id {} has neither before nor after",
                        change.entity_id
                    ),
                });
            }
        }
    }
    Ok(())
}

fn apply_changes_reverse(
    raw: &mut RawImportData,
    changes: &[EntityChange],
) -> Result<(), EditStackError> {
    for change in changes.iter().rev() {
        match (&change.before, &change.after) {
            (None, Some(_)) => remove_entity(raw, change.kind, change.index, change.entity_id)?,
            (Some(before), Some(_)) => {
                replace_snapshot(raw, change.index, change.entity_id, before)?
            }
            (Some(before), None) => insert_snapshot(raw, change.index, change.entity_id, before)?,
            (None, None) => {
                return Err(EditStackError::InvalidChange {
                    reason: format!(
                        "change for entity_id {} has neither before nor after",
                        change.entity_id
                    ),
                });
            }
        }
    }
    Ok(())
}

fn insert_snapshot(
    raw: &mut RawImportData,
    index: usize,
    entity_id: u64,
    snapshot: &EntitySnapshot,
) -> Result<(), EditStackError> {
    match snapshot {
        EntitySnapshot::Point {
            position,
            layer,
            color,
            marker,
            metadata,
        } => {
            let len = raw.points.points.len();
            if index > len {
                return Err(EditStackError::IndexOutOfBounds {
                    kind: EditEntityKind::Point,
                    index,
                    len,
                });
            }
            if raw.point_markers.len() < len {
                raw.point_markers.resize(len, None);
            }
            raw.points.points.insert(index, *position);
            raw.points.layers.insert(index, layer.clone());
            raw.point_colors.insert(index, *color);
            raw.point_markers.insert(index, *marker);
            raw.entity_ids.point_ids.insert(index, entity_id);
            raw.set_entity_metadata(entity_id, metadata.clone());
        }
        EntitySnapshot::Polyline {
            polyline,
            style,
            metadata,
        } => {
            let len = raw.strings.polylines.len();
            if index > len {
                return Err(EditStackError::IndexOutOfBounds {
                    kind: EditEntityKind::Polyline,
                    index,
                    len,
                });
            }
            raw.strings.polylines.insert(index, polyline.clone());
            raw.polyline_styles.insert(index, style.clone());
            raw.entity_ids.polyline_ids.insert(index, entity_id);
            raw.set_entity_metadata(entity_id, metadata.clone());
        }
        EntitySnapshot::Text {
            annotation,
            metadata,
        } => {
            let len = raw.texts.len();
            if index > len {
                return Err(EditStackError::IndexOutOfBounds {
                    kind: EditEntityKind::Text,
                    index,
                    len,
                });
            }
            raw.texts.insert(index, annotation.clone());
            raw.entity_ids.text_ids.insert(index, entity_id);
            raw.set_entity_metadata(entity_id, metadata.clone());
        }
    }
    // Keep next_entity_id strictly greater than any inserted entity_id and never decrement it.
    let min_next = entity_id.saturating_add(1);
    if raw.entity_ids.next_entity_id < min_next {
        raw.entity_ids.next_entity_id = min_next;
    }
    Ok(())
}

fn replace_snapshot(
    raw: &mut RawImportData,
    index: usize,
    entity_id: u64,
    snapshot: &EntitySnapshot,
) -> Result<(), EditStackError> {
    match snapshot {
        EntitySnapshot::Point {
            position,
            layer,
            color,
            marker,
            metadata,
        } => {
            let len = raw.entity_ids.point_ids.len();
            let Some(&actual_id) = raw.entity_ids.point_ids.get(index) else {
                return Err(EditStackError::IndexOutOfBounds {
                    kind: EditEntityKind::Point,
                    index,
                    len,
                });
            };
            if actual_id != entity_id {
                return Err(EditStackError::EntityNotFound {
                    kind: EditEntityKind::Point,
                    entity_id,
                });
            }
            if raw.point_markers.len() < len {
                raw.point_markers.resize(len, None);
            }
            if let Some(slot) = raw.points.points.get_mut(index) {
                *slot = *position;
            }
            if let Some(slot) = raw.points.layers.get_mut(index) {
                *slot = layer.clone();
            }
            if let Some(slot) = raw.point_colors.get_mut(index) {
                *slot = *color;
            }
            if let Some(slot) = raw.point_markers.get_mut(index) {
                *slot = *marker;
            }
            raw.set_entity_metadata(entity_id, metadata.clone());
        }
        EntitySnapshot::Polyline {
            polyline,
            style,
            metadata,
        } => {
            let len = raw.entity_ids.polyline_ids.len();
            let Some(&actual_id) = raw.entity_ids.polyline_ids.get(index) else {
                return Err(EditStackError::IndexOutOfBounds {
                    kind: EditEntityKind::Polyline,
                    index,
                    len,
                });
            };
            if actual_id != entity_id {
                return Err(EditStackError::EntityNotFound {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                });
            }
            if let Some(slot) = raw.strings.polylines.get_mut(index) {
                *slot = polyline.clone();
            }
            if let Some(slot) = raw.polyline_styles.get_mut(index) {
                *slot = style.clone();
            }
            raw.set_entity_metadata(entity_id, metadata.clone());
        }
        EntitySnapshot::Text {
            annotation,
            metadata,
        } => {
            let len = raw.entity_ids.text_ids.len();
            let Some(&actual_id) = raw.entity_ids.text_ids.get(index) else {
                return Err(EditStackError::IndexOutOfBounds {
                    kind: EditEntityKind::Text,
                    index,
                    len,
                });
            };
            if actual_id != entity_id {
                return Err(EditStackError::EntityNotFound {
                    kind: EditEntityKind::Text,
                    entity_id,
                });
            }
            if let Some(slot) = raw.texts.get_mut(index) {
                *slot = annotation.clone();
            }
            raw.set_entity_metadata(entity_id, metadata.clone());
        }
    }
    Ok(())
}

fn remove_entity(
    raw: &mut RawImportData,
    kind: EditEntityKind,
    index: usize,
    entity_id: u64,
) -> Result<(), EditStackError> {
    match kind {
        EditEntityKind::Point => {
            let len = raw.entity_ids.point_ids.len();
            let Some(&actual_id) = raw.entity_ids.point_ids.get(index) else {
                return Err(EditStackError::IndexOutOfBounds { kind, index, len });
            };
            if actual_id != entity_id {
                return Err(EditStackError::EntityNotFound { kind, entity_id });
            }
            raw.points.points.remove(index);
            raw.points.layers.remove(index);
            raw.point_colors.remove(index);
            if index < raw.point_markers.len() {
                raw.point_markers.remove(index);
            }
            raw.entity_ids.point_ids.remove(index);
            raw.entity_metadata.remove(&entity_id);
        }
        EditEntityKind::Polyline => {
            let len = raw.entity_ids.polyline_ids.len();
            let Some(&actual_id) = raw.entity_ids.polyline_ids.get(index) else {
                return Err(EditStackError::IndexOutOfBounds { kind, index, len });
            };
            if actual_id != entity_id {
                return Err(EditStackError::EntityNotFound { kind, entity_id });
            }
            raw.strings.polylines.remove(index);
            raw.polyline_styles.remove(index);
            raw.entity_ids.polyline_ids.remove(index);
            raw.entity_metadata.remove(&entity_id);
        }
        EditEntityKind::Text => {
            let len = raw.entity_ids.text_ids.len();
            let Some(&actual_id) = raw.entity_ids.text_ids.get(index) else {
                return Err(EditStackError::IndexOutOfBounds { kind, index, len });
            };
            if actual_id != entity_id {
                return Err(EditStackError::EntityNotFound { kind, entity_id });
            }
            raw.texts.remove(index);
            raw.entity_ids.text_ids.remove(index);
            raw.entity_metadata.remove(&entity_id);
        }
    }
    Ok(())
}
