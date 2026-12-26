//! State & orchestration for `Home › Graphics › Contour` (`docs/specs/home-contour.md`).

use crate::state::{
    AppError, AppState, EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot,
    HvxGrpColdSource, InteractionMode, SelectedTreeItem,
};
use crate::worker::{ContourJobSource, ContourJobStyleConfig, JobRequest};
use havex_domain::{
    AnnotationPlacement, ContourDataSourceKind, ContourDomainEntrySpec, ContourLineStyleSpec,
    ContourSpec, ElementAnnotation, FormSpecEnvelope, FormSpecPayload, SPEC_FORM_CONTOUR,
    SPEC_SUBCATEGORY_GRAPHICS,
};
use havex_geom::{
    AdvancedContourOptions, BoundaryPolygon, ContourDomain, ContourLevelSpec, ContourMode,
    ContourSmoothing, Vec2,
};
use havex_io::{
    extract_boundary_features_with_mode, list_form_specs, load_form_spec_from_project,
    save_form_spec_to_project, upsert_layers_into_hvxgrp, BoundaryHoleMode, HvxGrpLayerInput,
    IoError, LayerConflictPolicy, RawImportData,
};
use std::path::PathBuf;
use std::sync::Arc;

/// Active tab inside the non-modal floating `Contour` dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContourDialogTab {
    #[default]
    Setup,
    Graphics,
    Domain,
}

/// Single polygon domain row (Inclusive or Exclusive) selected for contour clipping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContourDomainEntry {
    pub layer_id: String,
    pub layer_name: String,
    pub feature_id: u32,
    pub polygon_label: String,
    pub inclusive: bool,
}

/// UI state for the `Home › Graphics › Contour` floating dialog.
#[derive(Debug, Clone)]
pub struct ContourDialogState {
    pub open: bool,
    pub active_tab: ContourDialogTab,

    // Setup — Data Source
    pub source_kind: ContourDataSourceKind,
    pub selected_surface_group: Option<String>,
    pub selected_surface_id: Option<String>,
    pub selected_layer_group: Option<String>,
    pub selected_layer_ids: Vec<String>,
    pub trim_max_edge_enabled: bool,
    pub trim_max_edge_length: f64,
    pub trim_edge_3d: bool,
    pub trim_preserve_breaklines: bool,
    pub trim_boundary_only: bool,

    // Setup — Output
    pub output_group_name: String,
    pub output_layer_name: String,
    pub append: bool,

    // Graphics — Levels & Style
    pub use_intervals: bool,
    pub auto_interval: bool,
    pub interval_m: f64,
    pub annotation_frequency: usize,
    pub custom_levels: Vec<ContourLevelSpec>,
    pub new_level_z: f64,
    pub new_level_label: String,
    pub use_colour_palette: bool,
    pub major_style: ContourLineStyleSpec,
    pub minor_style: ContourLineStyleSpec,
    pub value_style: ContourLineStyleSpec,
    pub smoothing_kind: ContourSmoothingKind,
    pub smoothing_sampling_factor: f64,

    // Graphics — Element-attached Annotation
    pub annotate_contours: bool,
    pub annotation_placement: AnnotationPlacement,
    pub annotation_offset: f32,
    pub annotation_spacing_m: f64,
    pub annotation_font_size: f32,
    pub annotation_orient_along_line: bool,

    // Domain — Polygons & Z Limits
    pub domain_entries: Vec<ContourDomainEntry>,
    pub domain_add_group: Option<String>,
    pub domain_add_layer_id: Option<String>,
    pub domain_add_feature_id: Option<u32>,
    pub domain_add_inclusive: bool,
    pub limit_z_min_enabled: bool,
    pub limit_z_min: f64,
    pub limit_z_max_enabled: bool,
    pub limit_z_max: f64,

    // .hvxspec persistence
    pub active_spec_name: Option<String>,
    pub active_spec_path: Option<PathBuf>,
    pub spec_name_input: String,
    pub spec_save_popup_open: bool,
    pub spec_load_popup_open: bool,
    pub cached_spec_names: Vec<String>,
}

/// UI selector for [`ContourSmoothing`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContourSmoothingKind {
    #[default]
    None,
    Default,
    Approximation,
}

impl ContourSmoothingKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Default => "Smooth (Standard)",
            Self::Approximation => "Approximation",
        }
    }
}

impl Default for ContourDialogState {
    fn default() -> Self {
        let d = ContourSpec::default();
        Self {
            open: false,
            active_tab: ContourDialogTab::Setup,
            source_kind: d.source_kind,
            selected_surface_group: None,
            selected_surface_id: None,
            selected_layer_group: None,
            selected_layer_ids: Vec::new(),
            trim_max_edge_enabled: d.trim_max_edge_enabled,
            trim_max_edge_length: d.trim_max_edge_length,
            trim_edge_3d: d.trim_edge_3d,
            trim_preserve_breaklines: d.trim_preserve_breaklines,
            trim_boundary_only: false,
            output_group_name: "contours".to_string(),
            output_layer_name: d.output_layer_name,
            append: d.append,
            use_intervals: d.use_intervals,
            auto_interval: false,
            interval_m: d.interval.unwrap_or(5.0),
            annotation_frequency: d.annotation_frequency,
            custom_levels: Vec::new(),
            new_level_z: 100.0,
            new_level_label: String::new(),
            use_colour_palette: d.use_colour_palette,
            major_style: d.major_style,
            minor_style: d.minor_style,
            value_style: d.value_style,
            smoothing_kind: ContourSmoothingKind::None,
            smoothing_sampling_factor: 2.0,
            annotate_contours: d.annotate_contours,
            annotation_placement: d.annotation_placement,
            annotation_offset: d.annotation_offset,
            annotation_spacing_m: d.annotation_spacing_m,
            annotation_font_size: d.annotation_font_size,
            annotation_orient_along_line: d.annotation_orient_along_line,
            domain_entries: Vec::new(),
            domain_add_group: None,
            domain_add_layer_id: None,
            domain_add_feature_id: None,
            domain_add_inclusive: true,
            limit_z_min_enabled: false,
            limit_z_min: 0.0,
            limit_z_max_enabled: false,
            limit_z_max: 1000.0,
            active_spec_name: None,
            active_spec_path: None,
            spec_name_input: "contour_default".to_string(),
            spec_save_popup_open: false,
            spec_load_popup_open: false,
            cached_spec_names: Vec::new(),
        }
    }
}

impl AppState {
    /// Open the floating `Home › Graphics › Contour` dialog with sensible defaults.
    pub fn open_contour_dialog(&mut self) {
        self.contour_gen.open = true;
        if self.contour_gen.selected_surface_id.is_none() {
            self.contour_gen.selected_surface_id = self
                .surfaces
                .iter()
                .find(|s| s.visible)
                .or_else(|| self.surfaces.first())
                .map(|s| s.id.clone());
        }
        if self.contour_gen.output_group_name.trim().is_empty() {
            if let Some(first_group) = self
                .boundaries
                .iter()
                .filter_map(|b| b.file_group_name.as_deref())
                .find(|g| !g.trim().is_empty())
                .map(ToOwned::to_owned)
            {
                self.contour_gen.output_group_name = first_group;
            } else {
                self.contour_gen.output_group_name = "contours".to_string();
            }
        }
        if self.contour_gen.domain_add_layer_id.is_none() {
            self.contour_gen.domain_add_layer_id = self
                .boundaries
                .iter()
                .find(|b| !b.features.is_empty())
                .map(|b| b.id.clone());
        }
        self.sync_contour_source_groups();
    }

    /// Sorted unique surface group names available in the workspace.
    pub fn contour_surface_groups(&self) -> Vec<String> {
        let mut groups: Vec<String> = self
            .surfaces
            .iter()
            .map(|s| s.resolved_group_name())
            .collect();
        groups.sort();
        groups.dedup();
        groups
    }

    /// Sorted unique CAD layer group names available in the workspace.
    pub fn contour_layer_groups(&self) -> Vec<String> {
        let mut groups: Vec<String> = self
            .boundaries
            .iter()
            .map(|b| b.resolved_file_group())
            .collect();
        groups.sort();
        groups.dedup();
        groups
    }

    /// Sorted unique CAD layer group names that contain at least one closed polygon.
    pub fn contour_domain_groups(&self) -> Vec<String> {
        let mut groups: Vec<String> = self
            .boundaries
            .iter()
            .filter(|b| !b.features.is_empty())
            .map(|b| b.resolved_file_group())
            .collect();
        groups.sort();
        groups.dedup();
        groups
    }

    /// Surfaces `(id, name)` belonging to the currently selected surface group.
    pub fn contour_surfaces_in_selected_group(&self) -> Vec<(String, String)> {
        let Some(ref grp) = self.contour_gen.selected_surface_group else {
            return Vec::new();
        };
        self.surfaces
            .iter()
            .filter(|s| s.resolved_group_name() == *grp)
            .map(|s| (s.id.clone(), s.name.clone()))
            .collect()
    }

    /// CAD layers `(id, name)` belonging to the currently selected layer group.
    pub fn contour_layers_in_selected_group(&self) -> Vec<(String, String)> {
        let Some(ref grp) = self.contour_gen.selected_layer_group else {
            return Vec::new();
        };
        self.boundaries
            .iter()
            .filter(|b| b.resolved_file_group() == *grp)
            .map(|b| (b.id.clone(), b.name.clone()))
            .collect()
    }

    /// CAD layers with polygons `(id, name)` belonging to the currently selected domain group.
    pub fn contour_domain_layers_in_selected_group(&self) -> Vec<(String, String)> {
        let Some(ref grp) = self.contour_gen.domain_add_group else {
            return Vec::new();
        };
        self.boundaries
            .iter()
            .filter(|b| !b.features.is_empty() && b.resolved_file_group() == *grp)
            .map(|b| (b.id.clone(), b.name.clone()))
            .collect()
    }

    /// Select a surface group and keep `selected_surface_id` within that group.
    pub fn set_contour_surface_group(&mut self, group: String) {
        self.contour_gen.selected_surface_group = Some(group.clone());
        let still_in_group = self
            .contour_gen
            .selected_surface_id
            .as_deref()
            .and_then(|id| self.surfaces.iter().find(|s| s.id == id))
            .is_some_and(|s| s.resolved_group_name() == group);
        if !still_in_group {
            self.contour_gen.selected_surface_id = self
                .surfaces
                .iter()
                .find(|s| s.resolved_group_name() == group)
                .map(|s| s.id.clone());
        }
    }

    /// Select a CAD layer group and prune `selected_layer_ids` to layers within that group.
    pub fn set_contour_layer_group(&mut self, group: String) {
        self.contour_gen.selected_layer_group = Some(group.clone());
        self.contour_gen.selected_layer_ids.retain(|lid| {
            self.boundaries
                .iter()
                .find(|b| b.id == *lid)
                .is_some_and(|b| b.resolved_file_group() == group)
        });
    }

    /// Select a Domain CAD group and keep `domain_add_layer_id` within that group.
    pub fn set_contour_domain_group(&mut self, group: String) {
        self.contour_gen.domain_add_group = Some(group.clone());
        let still_in_group = self
            .contour_gen
            .domain_add_layer_id
            .as_deref()
            .and_then(|id| self.boundaries.iter().find(|b| b.id == id))
            .is_some_and(|b| !b.features.is_empty() && b.resolved_file_group() == group);
        if !still_in_group {
            self.contour_gen.domain_add_layer_id = self
                .boundaries
                .iter()
                .find(|b| !b.features.is_empty() && b.resolved_file_group() == group)
                .map(|b| b.id.clone());
            self.contour_gen.domain_add_feature_id = None;
        }
    }

    /// Ensure contour dialog group selectors stay valid and synchronized with loaded data.
    pub fn sync_contour_source_groups(&mut self) {
        let surf_groups = self.contour_surface_groups();
        let valid_surf_group = self
            .contour_gen
            .selected_surface_group
            .as_deref()
            .is_some_and(|g| surf_groups.iter().any(|sg| sg == g));
        if !valid_surf_group {
            let inferred = self
                .contour_gen
                .selected_surface_id
                .as_deref()
                .and_then(|id| self.surfaces.iter().find(|s| s.id == id))
                .map(|s| s.resolved_group_name())
                .or_else(|| surf_groups.first().cloned());
            self.contour_gen.selected_surface_group = inferred;
        }
        if let Some(grp) = self.contour_gen.selected_surface_group.clone() {
            self.set_contour_surface_group(grp);
        } else {
            self.contour_gen.selected_surface_id = None;
        }

        let layer_groups = self.contour_layer_groups();
        let valid_layer_group = self
            .contour_gen
            .selected_layer_group
            .as_deref()
            .is_some_and(|g| layer_groups.iter().any(|lg| lg == g));
        if !valid_layer_group {
            let inferred = self
                .contour_gen
                .selected_layer_ids
                .first()
                .and_then(|id| self.boundaries.iter().find(|b| b.id == *id))
                .map(|b| b.resolved_file_group())
                .or_else(|| layer_groups.first().cloned());
            self.contour_gen.selected_layer_group = inferred;
        }
        if let Some(grp) = self.contour_gen.selected_layer_group.clone() {
            self.set_contour_layer_group(grp);
        } else {
            self.contour_gen.selected_layer_ids.clear();
        }

        let dom_groups = self.contour_domain_groups();
        let valid_dom_group = self
            .contour_gen
            .domain_add_group
            .as_deref()
            .is_some_and(|g| dom_groups.iter().any(|dg| dg == g));
        if !valid_dom_group {
            let inferred = self
                .contour_gen
                .domain_add_layer_id
                .as_deref()
                .and_then(|id| self.boundaries.iter().find(|b| b.id == id))
                .filter(|b| !b.features.is_empty())
                .map(|b| b.resolved_file_group())
                .or_else(|| dom_groups.first().cloned());
            self.contour_gen.domain_add_group = inferred;
        }
        if let Some(grp) = self.contour_gen.domain_add_group.clone() {
            self.set_contour_domain_group(grp);
        } else {
            self.contour_gen.domain_add_layer_id = None;
            self.contour_gen.domain_add_feature_id = None;
        }
    }

    /// Close the `Contour` dialog and cancel any active contour-domain viewport picking mode.
    pub fn close_contour_dialog(&mut self) {
        self.contour_gen.open = false;
        if matches!(
            self.interaction_mode,
            InteractionMode::PickContourDomain { .. }
        ) {
            self.interaction_mode = InteractionMode::Navigate;
        }
    }

    /// Enter viewport polygon picking mode to add Inclusive or Exclusive domain polygons.
    pub fn start_pick_contour_domain(&mut self, inclusive: bool) {
        self.contour_gen.domain_add_inclusive = inclusive;
        self.interaction_mode = InteractionMode::PickContourDomain { inclusive };
        let kind = if inclusive { "Inclusive" } else { "Exclusive" };
        self.status_message = format!(
            "Pick Contour Domain ({kind}): click polygon(s) in viewport to toggle. Enter/Esc to finish."
        );
    }

    /// Toggle a polygon clicked in the 3D viewport into `contour_gen.domain_entries`.
    pub fn toggle_pick_contour_domain_at_screen(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> Result<bool, AppError> {
        let InteractionMode::PickContourDomain { inclusive } = self.interaction_mode else {
            return Ok(false);
        };
        let Some(pt_xy) =
            self.screen_to_boundary_pick_xy(screen_x, screen_y, viewport_w, viewport_h)?
        else {
            return Ok(false);
        };
        self.toggle_pick_contour_domain_xy(pt_xy, inclusive)
    }

    /// Toggle a visible boundary polygon containing 2D UTM point `pt_xy` in `contour_gen.domain_entries`.
    pub fn toggle_pick_contour_domain_xy(
        &mut self,
        pt_xy: Vec2,
        inclusive: bool,
    ) -> Result<bool, AppError> {
        let Some((bnd_id, feat_id)) = self.find_visible_boundary_polygon_at_xy(pt_xy) else {
            self.status_message = "No visible closed polygon found at clicked point.".to_string();
            return Ok(false);
        };
        self.toggle_contour_domain_entry(&bnd_id, feat_id, inclusive);
        Ok(true)
    }

    /// Add, flip, or remove a polygon entry in `contour_gen.domain_entries`.
    pub fn toggle_contour_domain_entry(
        &mut self,
        layer_id: &str,
        feature_id: u32,
        inclusive: bool,
    ) {
        if let Some(pos) = self
            .contour_gen
            .domain_entries
            .iter()
            .position(|e| e.layer_id == layer_id && e.feature_id == feature_id)
        {
            if self.contour_gen.domain_entries[pos].inclusive == inclusive {
                let removed = self.contour_gen.domain_entries.remove(pos);
                self.status_message = format!(
                    "Removed '{}' ({}) from Contour Domain.",
                    removed.polygon_label, removed.layer_name
                );
            } else {
                self.contour_gen.domain_entries[pos].inclusive = inclusive;
                let kind = if inclusive { "Inclusive" } else { "Exclusive" };
                let label = self.contour_gen.domain_entries[pos].polygon_label.clone();
                self.status_message = format!("Updated '{label}' in Contour Domain to {kind}.");
            }
            return;
        }

        let Some(bnd) = self.boundaries.iter().find(|b| b.id == layer_id) else {
            return;
        };
        let Some(feat) = bnd.features.iter().find(|f| f.id == feature_id) else {
            return;
        };
        let entry = ContourDomainEntry {
            layer_id: bnd.id.clone(),
            layer_name: bnd.name.clone(),
            feature_id: feat.id,
            polygon_label: feat.label.clone(),
            inclusive,
        };
        let kind = if inclusive { "Inclusive" } else { "Exclusive" };
        self.status_message = format!(
            "Added '{}' ({}) as {kind} Contour Domain.",
            entry.polygon_label, entry.layer_name
        );
        self.contour_gen.domain_entries.push(entry);
    }

    /// Build a serializable [`ContourSpec`] from the current dialog state.
    pub fn build_contour_spec(&self) -> ContourSpec {
        let c = &self.contour_gen;
        let surface_name = c.selected_surface_id.as_ref().and_then(|id| {
            self.surfaces
                .iter()
                .find(|s| &s.id == id)
                .map(|s| s.name.clone())
        });
        let source_layer_names = c
            .selected_layer_ids
            .iter()
            .filter_map(|id| {
                self.boundaries
                    .iter()
                    .find(|b| &b.id == id)
                    .map(|b| b.name.clone())
            })
            .collect();
        let smoothing = match c.smoothing_kind {
            ContourSmoothingKind::None => ContourSmoothing::None,
            ContourSmoothingKind::Default => ContourSmoothing::Default,
            ContourSmoothingKind::Approximation => ContourSmoothing::Approximation {
                sampling_factor: c.smoothing_sampling_factor.max(1.0),
            },
        };
        ContourSpec {
            source_kind: c.source_kind,
            surface_name,
            source_layer_names,
            trim_max_edge_enabled: c.trim_max_edge_enabled,
            trim_max_edge_length: c.trim_max_edge_length,
            trim_edge_3d: c.trim_edge_3d,
            trim_preserve_breaklines: c.trim_preserve_breaklines,
            output_group_name: Some(c.output_group_name.clone()),
            output_layer_name: c.output_layer_name.clone(),
            append: c.append,
            use_intervals: c.use_intervals,
            interval: if c.auto_interval {
                None
            } else {
                Some(c.interval_m)
            },
            annotation_frequency: c.annotation_frequency,
            custom_levels: c.custom_levels.clone(),
            use_colour_palette: c.use_colour_palette,
            major_style: c.major_style.clone(),
            minor_style: c.minor_style.clone(),
            value_style: c.value_style.clone(),
            smoothing,
            annotate_contours: c.annotate_contours,
            annotation_placement: c.annotation_placement,
            annotation_offset: c.annotation_offset,
            annotation_spacing_m: c.annotation_spacing_m,
            annotation_font_size: c.annotation_font_size,
            annotation_orient_along_line: c.annotation_orient_along_line,
            domain_entries: c
                .domain_entries
                .iter()
                .map(|e| ContourDomainEntrySpec {
                    layer_name: e.layer_name.clone(),
                    polygon_label: e.polygon_label.clone(),
                    inclusive: e.inclusive,
                })
                .collect(),
            z_min: c.limit_z_min_enabled.then_some(c.limit_z_min),
            z_max: c.limit_z_max_enabled.then_some(c.limit_z_max),
        }
    }

    /// Apply a loaded [`ContourSpec`] into the dialog state, auto-matching surfaces/layers by name.
    pub fn apply_contour_spec(
        &mut self,
        spec: &ContourSpec,
        spec_name: Option<String>,
        spec_path: Option<PathBuf>,
    ) {
        let mut warnings: Vec<String> = Vec::new();
        let surf_id = spec.surface_name.as_deref().and_then(|name| {
            let found = self
                .surfaces
                .iter()
                .find(|s| s.name == name)
                .or_else(|| {
                    self.surfaces
                        .iter()
                        .find(|s| s.name.eq_ignore_ascii_case(name))
                })
                .map(|s| s.id.clone());
            if found.is_none() {
                warnings.push(format!("Surface '{name}' not found in workspace."));
            }
            found
        });

        let mut layer_ids = Vec::new();
        for lname in &spec.source_layer_names {
            if let Some(b) = self
                .boundaries
                .iter()
                .find(|b| b.name == *lname)
                .or_else(|| {
                    self.boundaries
                        .iter()
                        .find(|b| b.name.eq_ignore_ascii_case(lname))
                })
            {
                layer_ids.push(b.id.clone());
            } else {
                warnings.push(format!("Source layer '{lname}' not found in workspace."));
            }
        }

        let mut domain_entries = Vec::new();
        for d in &spec.domain_entries {
            if let Some(b) = self
                .boundaries
                .iter()
                .find(|b| b.name == d.layer_name)
                .or_else(|| {
                    self.boundaries
                        .iter()
                        .find(|b| b.name.eq_ignore_ascii_case(&d.layer_name))
                })
            {
                if let Some(f) = b
                    .features
                    .iter()
                    .find(|f| f.label == d.polygon_label)
                    .or_else(|| {
                        b.features
                            .iter()
                            .find(|f| f.label.eq_ignore_ascii_case(&d.polygon_label))
                    })
                {
                    domain_entries.push(ContourDomainEntry {
                        layer_id: b.id.clone(),
                        layer_name: b.name.clone(),
                        feature_id: f.id,
                        polygon_label: f.label.clone(),
                        inclusive: d.inclusive,
                    });
                } else {
                    warnings.push(format!(
                        "Domain polygon '{}' not found in layer '{}'.",
                        d.polygon_label, d.layer_name
                    ));
                }
            } else {
                warnings.push(format!(
                    "Domain layer '{}' not found in workspace.",
                    d.layer_name
                ));
            }
        }

        let surf_group = surf_id
            .as_deref()
            .and_then(|id| self.surfaces.iter().find(|s| s.id == id))
            .map(|s| s.resolved_group_name());
        let layer_group = layer_ids
            .first()
            .and_then(|id| self.boundaries.iter().find(|b| b.id == *id))
            .map(|b| b.resolved_file_group());

        let c = &mut self.contour_gen;
        c.source_kind = spec.source_kind;
        c.selected_surface_group = surf_group;
        c.selected_surface_id = surf_id;
        c.selected_layer_group = layer_group;
        c.selected_layer_ids = layer_ids;
        c.trim_max_edge_enabled = spec.trim_max_edge_enabled;
        c.trim_max_edge_length = spec.trim_max_edge_length;
        c.trim_edge_3d = spec.trim_edge_3d;
        c.trim_preserve_breaklines = spec.trim_preserve_breaklines;
        if let Some(ref g) = spec.output_group_name {
            c.output_group_name = g.clone();
        }
        c.output_layer_name = spec.output_layer_name.clone();
        c.append = spec.append;
        c.use_intervals = spec.use_intervals;
        c.auto_interval = spec.interval.is_none();
        if let Some(iv) = spec.interval {
            c.interval_m = iv;
        }
        c.annotation_frequency = spec.annotation_frequency;
        c.custom_levels = spec.custom_levels.clone();
        c.use_colour_palette = spec.use_colour_palette;
        c.major_style = spec.major_style.clone();
        c.minor_style = spec.minor_style.clone();
        c.value_style = spec.value_style.clone();
        match spec.smoothing {
            ContourSmoothing::None => c.smoothing_kind = ContourSmoothingKind::None,
            ContourSmoothing::Default => c.smoothing_kind = ContourSmoothingKind::Default,
            ContourSmoothing::Approximation { sampling_factor } => {
                c.smoothing_kind = ContourSmoothingKind::Approximation;
                c.smoothing_sampling_factor = sampling_factor;
            }
        }
        c.annotate_contours = spec.annotate_contours;
        c.annotation_placement = spec.annotation_placement;
        c.annotation_offset = spec.annotation_offset;
        c.annotation_spacing_m = spec.annotation_spacing_m;
        c.annotation_font_size = spec.annotation_font_size;
        c.annotation_orient_along_line = spec.annotation_orient_along_line;
        c.domain_entries = domain_entries;
        c.limit_z_min_enabled = spec.z_min.is_some();
        if let Some(z) = spec.z_min {
            c.limit_z_min = z;
        }
        c.limit_z_max_enabled = spec.z_max.is_some();
        if let Some(z) = spec.z_max {
            c.limit_z_max = z;
        }
        c.active_spec_name = spec_name.clone();
        c.active_spec_path = spec_path;

        for w in &warnings {
            self.log_warn(format!("Contour spec: {w}"));
        }
        let label = spec_name.as_deref().unwrap_or("contour");
        self.status_message = if warnings.is_empty() {
            format!("Loaded contour specification '{label}'.")
        } else {
            format!(
                "Loaded contour specification '{label}' with {} warning(s).",
                warnings.len()
            )
        };
    }

    /// Refresh cached `.hvxspec` names under `specs/graphics/contour/`.
    pub fn refresh_contour_spec_list(&mut self) {
        self.contour_gen.cached_spec_names = self
            .project_dir
            .as_deref()
            .and_then(|root| {
                list_form_specs(root, SPEC_SUBCATEGORY_GRAPHICS, SPEC_FORM_CONTOUR).ok()
            })
            .unwrap_or_default();
    }

    /// Save the current Contour dialog settings to `<project>/specs/graphics/contour/<name>.hvxspec`.
    pub fn save_contour_spec_to_project(&mut self, name: &str) -> Result<PathBuf, AppError> {
        let root = self.project_dir.clone().ok_or_else(|| {
            AppError::InvalidParameter(
                "Save Project first before saving a project contour specification.".to_string(),
            )
        })?;
        let trimmed = name.trim();
        let spec = self.build_contour_spec();
        let env = FormSpecEnvelope::new(
            trimmed,
            chrono_free_utc_now(),
            FormSpecPayload::Contour(spec),
        );
        let saved = save_form_spec_to_project(&root, &env)?;
        self.contour_gen.active_spec_name = Some(trimmed.to_string());
        self.contour_gen.active_spec_path = Some(saved.clone());
        self.refresh_contour_spec_list();
        self.status_message = format!("Saved contour specification '{trimmed}'.");
        Ok(saved)
    }

    /// Load a Contour `.hvxspec` from `<project>/specs/graphics/contour/<name>.hvxspec`.
    pub fn load_contour_spec_from_project(&mut self, name: &str) -> Result<(), AppError> {
        let root = self.project_dir.clone().ok_or_else(|| {
            AppError::InvalidParameter("No active project directory.".to_string())
        })?;
        let env =
            load_form_spec_from_project(&root, SPEC_SUBCATEGORY_GRAPHICS, SPEC_FORM_CONTOUR, name)?;
        match env.payload {
            FormSpecPayload::Contour(spec) => {
                self.apply_contour_spec(&spec, Some(env.name), None);
                Ok(())
            }
            _ => Err(AppError::InvalidParameter(format!(
                "Specification '{name}' is not a Contour specification."
            ))),
        }
    }

    /// Validate settings and submit [`JobRequest::GenerateContours`] to the background worker.
    pub fn start_generate_contours_job(&mut self, close_on_finish: bool) -> Result<(), AppError> {
        let output_layer = self.contour_gen.output_layer_name.trim().to_string();
        if output_layer.is_empty() {
            return Err(AppError::InvalidParameter(
                "Output Layer name must not be empty.".to_string(),
            ));
        }
        let output_group = {
            let g = self.contour_gen.output_group_name.trim();
            if g.is_empty() {
                "contours".to_string()
            } else {
                g.to_string()
            }
        };

        // 1. Resolve source (Surface or CAD Layer(s))
        let source = match self.contour_gen.source_kind {
            ContourDataSourceKind::Surface => {
                let surf_id = self
                    .contour_gen
                    .selected_surface_id
                    .clone()
                    .ok_or_else(|| {
                        AppError::InvalidParameter("Select a source Surface first.".to_string())
                    })?;
                self.hydrate_surface_layer(&surf_id)?;
                let surf = self
                    .surfaces
                    .iter()
                    .find(|s| s.id == surf_id)
                    .ok_or_else(|| {
                        AppError::InvalidParameter("Selected Surface no longer exists.".to_string())
                    })?;
                let tin = surf.tin.as_ref().ok_or_else(|| {
                    AppError::InvalidParameter(format!(
                        "Surface '{}' has no loaded TIN mesh.",
                        surf.name
                    ))
                })?;
                ContourJobSource::Surface {
                    name: surf.name.clone(),
                    tin: Arc::clone(tin),
                }
            }
            ContourDataSourceKind::Layer => {
                if self.contour_gen.selected_layer_ids.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "Select at least one source CAD Layer.".to_string(),
                    ));
                }
                let layer_ids = self.contour_gen.selected_layer_ids.clone();
                let mut combined = RawImportData::default();
                let mut layer_names = Vec::new();
                for lid in &layer_ids {
                    let _ = self.hydrate_cad_layer(lid);
                    if let Some(bnd) = self.boundaries.iter().find(|b| b.id == *lid) {
                        layer_names.push(bnd.name.clone());
                        if let Some(raw) = &bnd.raw_data {
                            for (i, pt) in raw.points.points.iter().enumerate() {
                                let l = raw
                                    .points
                                    .layers
                                    .get(i)
                                    .map(String::as_str)
                                    .unwrap_or(&bnd.name);
                                combined.points.push(*pt, l);
                            }
                            combined
                                .strings
                                .polylines
                                .extend(raw.strings.polylines.iter().cloned());
                            for (ti, tri) in raw.mesh.triangles.iter().enumerate() {
                                let (Some(&v0), Some(&v1), Some(&v2)) = (
                                    raw.mesh.vertices.get(tri[0] as usize),
                                    raw.mesh.vertices.get(tri[1] as usize),
                                    raw.mesh.vertices.get(tri[2] as usize),
                                ) else {
                                    continue;
                                };
                                let l = raw
                                    .mesh
                                    .layers
                                    .get(ti)
                                    .map(String::as_str)
                                    .unwrap_or(&bnd.name);
                                combined.mesh.push_triangle(v0, v1, v2, l);
                            }
                        }
                    }
                }
                if combined.points.points.is_empty()
                    && combined.strings.polylines.is_empty()
                    && combined.mesh.triangles.is_empty()
                {
                    return Err(AppError::InvalidParameter(
                        "Selected CAD layer(s) contain no points, strings, or 3DFACE geometry."
                            .to_string(),
                    ));
                }
                ContourJobSource::CadLayers {
                    layer_names,
                    raw: combined,
                    trim_max_edge_enabled: self.contour_gen.trim_max_edge_enabled,
                    trim_max_edge_length_m: self.contour_gen.trim_max_edge_length,
                    trim_edge_3d: self.contour_gen.trim_edge_3d,
                    trim_preserve_breaklines: self.contour_gen.trim_preserve_breaklines,
                    trim_boundary_only: self.contour_gen.trim_boundary_only,
                }
            }
        };

        // 2. Resolve contour mode, limits, domain polygons, and smoothing
        let mode = if self.contour_gen.use_intervals {
            let interval = if self.contour_gen.auto_interval {
                None
            } else {
                if !self.contour_gen.interval_m.is_finite() || self.contour_gen.interval_m <= 0.0 {
                    return Err(AppError::InvalidParameter(
                        "Contour Interval must be > 0.".to_string(),
                    ));
                }
                Some(self.contour_gen.interval_m)
            };
            ContourMode::Intervals {
                interval,
                annotation_frequency: self.contour_gen.annotation_frequency,
            }
        } else {
            if self.contour_gen.custom_levels.is_empty() {
                return Err(AppError::InvalidParameter(
                    "Add at least one elevation level in Use Levels mode.".to_string(),
                ));
            }
            ContourMode::Levels(self.contour_gen.custom_levels.clone())
        };

        let mut inclusive: Vec<BoundaryPolygon> = Vec::new();
        let mut exclusive: Vec<BoundaryPolygon> = Vec::new();
        for entry in &self.contour_gen.domain_entries {
            if let Some(bnd) = self.boundaries.iter().find(|b| b.id == entry.layer_id) {
                if let Some(feat) = bnd.features.iter().find(|f| f.id == entry.feature_id) {
                    if entry.inclusive {
                        inclusive.push(feat.polygon.clone());
                    } else {
                        exclusive.push(feat.polygon.clone());
                    }
                }
            }
        }

        let smoothing = match self.contour_gen.smoothing_kind {
            ContourSmoothingKind::None => ContourSmoothing::None,
            ContourSmoothingKind::Default => ContourSmoothing::Default,
            ContourSmoothingKind::Approximation => ContourSmoothing::Approximation {
                sampling_factor: self.contour_gen.smoothing_sampling_factor.max(1.0),
            },
        };

        let options = AdvancedContourOptions {
            mode,
            z_min: self
                .contour_gen
                .limit_z_min_enabled
                .then_some(self.contour_gen.limit_z_min),
            z_max: self
                .contour_gen
                .limit_z_max_enabled
                .then_some(self.contour_gen.limit_z_max),
            domain: ContourDomain {
                inclusive,
                exclusive,
            },
            smoothing,
        };

        let style = ContourJobStyleConfig {
            major_style: self.contour_gen.major_style.clone(),
            minor_style: self.contour_gen.minor_style.clone(),
            value_style: self.contour_gen.value_style.clone(),
            use_colour_palette: self.contour_gen.use_colour_palette,
            annotate_contours: self.contour_gen.annotate_contours,
            annotation_placement: self.contour_gen.annotation_placement,
            annotation_offset: self.contour_gen.annotation_offset,
            annotation_spacing_m: self.contour_gen.annotation_spacing_m,
            annotation_font_size: self.contour_gen.annotation_font_size,
            annotation_orient_along_line: self.contour_gen.annotation_orient_along_line,
        };

        let job = self.worker.submit(
            format!("Generate Contours ({output_layer})"),
            JobRequest::GenerateContours {
                source: Box::new(source),
                options,
                style,
                output_group_name: output_group,
                output_layer_name: output_layer,
                append: self.contour_gen.append,
                close_on_finish,
            },
        );
        self.active_job = Some(job);
        Ok(())
    }

    /// Persist and display generated contours returned from the background worker.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_generated_contours_result(
        &mut self,
        output_group_name: String,
        output_layer_name: String,
        append: bool,
        close_on_finish: bool,
        mut new_raw: RawImportData,
        level_count: usize,
        polyline_count: usize,
        effective_interval: Option<f64>,
        elapsed_ms: f64,
    ) -> Result<(), AppError> {
        let resolved_group = self
            .boundaries
            .iter()
            .filter_map(|b| b.file_group_name.as_deref())
            .find(|g| g.eq_ignore_ascii_case(&output_group_name))
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| output_group_name.clone());
        let existing_idx = self.boundaries.iter().position(|b| {
            b.file_group_name
                .as_deref()
                .is_some_and(|g| g.eq_ignore_ascii_case(&resolved_group))
                && b.name.eq_ignore_ascii_case(&output_layer_name)
        });

        let final_raw = if append {
            if let Some(idx) = existing_idx {
                let lid = self.boundaries[idx].id.clone();
                let _ = self.hydrate_cad_layer(&lid);
                let mut merged = self.boundaries[idx].raw_data.clone().unwrap_or_default();
                merged.ensure_entity_ids();
                let next_start = merged.entity_ids.next_entity_id.max(1);
                let new_count = new_raw.strings.polylines.len();
                merged.strings.polylines.extend(new_raw.strings.polylines);
                merged.polyline_styles.extend(new_raw.polyline_styles);
                for offset in 0..new_count {
                    merged
                        .entity_ids
                        .polyline_ids
                        .push(next_start + offset as u64);
                }
                merged.entity_ids.next_entity_id = next_start + new_count as u64;
                merged
            } else {
                new_raw.ensure_entity_ids();
                new_raw
            }
        } else {
            new_raw.ensure_entity_ids();
            new_raw
        };

        let features = extract_boundary_features_with_mode(
            &final_raw,
            None,
            1e-3,
            BoundaryHoleMode::Independent,
        )
        .unwrap_or_default();

        let mut cold_source: Option<HvxGrpColdSource> = None;
        let mut persisted_path: Option<PathBuf> = None;
        if let Some(target_path) = self.resolve_writable_cad_group_hvxgrp(&resolved_group) {
            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent).map_err(IoError::Io)?;
            }
            let safe_opts = self.safe_write_opts_for(&target_path);
            let input = HvxGrpLayerInput {
                name: output_layer_name.clone(),
                data: final_raw.clone(),
                source_file: None,
                source_sha256: None,
            };
            let (new_index, final_names, fp) = upsert_layers_into_hvxgrp(
                &target_path,
                &[input],
                LayerConflictPolicy::Overwrite,
                &safe_opts,
            )
            .map_err(|err| self.handle_mutation_io_error(err))?;
            let final_name = final_names
                .into_iter()
                .next()
                .unwrap_or_else(|| output_layer_name.clone());
            self.refresh_hvxgrp_cold_indices(&target_path, &new_index);
            self.loaded_file_fingerprints
                .insert(target_path.clone(), fp);
            if let Some(entry) = new_index
                .layers
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(&final_name))
                .cloned()
            {
                cold_source = Some(HvxGrpColdSource {
                    path: target_path.clone(),
                    index: new_index,
                    entry,
                });
            }
            persisted_path = Some(target_path);
            self.refresh_workspace_entries_sync();
        }

        let target_id = if let Some(idx) = existing_idx {
            let bnd = &mut self.boundaries[idx];
            bnd.raw_data = Some(final_raw);
            bnd.features = features;
            bnd.visible = true;
            bnd.show_annotations = true;
            if let Some(cs) = cold_source {
                bnd.hvxgrp_cold_source = Some(cs);
            }
            if let Some(p) = persisted_path {
                bnd.source_path = Some(p);
            }
            bnd.id.clone()
        } else {
            let id = self.add_cad_layer(
                resolved_group.clone(),
                output_layer_name.clone(),
                final_raw,
                features,
                persisted_path,
                None,
            )?;
            if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == id) {
                bnd.visible = true;
                bnd.show_annotations = true;
                if let Some(cs) = cold_source {
                    bnd.hvxgrp_cold_source = Some(cs);
                }
            }
            id
        };

        self.line_manager.remove_layer_overlays(&target_id);
        self.invalidate_snap_index_for_layer(&target_id);
        self.select_single_tree_item(SelectedTreeItem::CadLayer(target_id));

        let iv_note = effective_interval
            .map(|iv| format!(", interval {iv:.3} m"))
            .unwrap_or_default();
        self.status_message = format!(
            "Generated {polyline_count} contour line(s) across {level_count} level(s){iv_note} into '{resolved_group}/{output_layer_name}' ({elapsed_ms:.0} ms)."
        );
        self.log_info(self.status_message.clone());
        if close_on_finish {
            self.close_contour_dialog();
        }
        Ok(())
    }

    /// Fetch the live element-attached [`ElementAnnotation`] for a polyline entity, if any.
    pub fn live_element_annotation(
        &self,
        layer_id: &str,
        entity_id: u64,
    ) -> Option<ElementAnnotation> {
        let bnd = self.boundaries.iter().find(|b| b.id == layer_id)?;
        let raw = bnd.raw_data.as_ref()?;
        let idx = raw
            .entity_ids
            .polyline_ids
            .iter()
            .position(|&id| id == entity_id)
            .or_else(|| {
                entity_id
                    .checked_sub(1)
                    .map(|i| i as usize)
                    .filter(|&i| i < raw.strings.polylines.len())
            })?;
        raw.polyline_styles
            .get(idx)
            .and_then(|s| s.as_ref())
            .and_then(|st| st.annotation.clone())
    }

    /// Update or clear the element-attached [`ElementAnnotation`] on a single polyline entity.
    ///
    /// When the target layer is the active Edit Session layer, records an [`EditChangeSet`]
    /// on the layer's undo/redo stack (`DEC-020`).
    pub fn set_single_element_annotation(
        &mut self,
        layer_id: &str,
        entity_id: u64,
        annotation: Option<ElementAnnotation>,
    ) -> Result<(), AppError> {
        let bnd_idx = self
            .boundaries
            .iter()
            .position(|b| b.id == layer_id)
            .ok_or_else(|| AppError::InvalidParameter("Target layer not found.".to_string()))?;

        let raw = self.boundaries[bnd_idx].raw_data.as_mut().ok_or_else(|| {
            AppError::InvalidParameter("Target layer is not hydrated.".to_string())
        })?;
        raw.ensure_entity_ids();
        let poly_idx = raw
            .entity_ids
            .polyline_ids
            .iter()
            .position(|&id| id == entity_id)
            .ok_or_else(|| {
                AppError::InvalidParameter(format!("Polyline entity #{entity_id} not found."))
            })?;

        if raw.polyline_styles.len() < raw.strings.polylines.len() {
            raw.polyline_styles
                .resize(raw.strings.polylines.len(), None);
        }

        let before_style = raw.polyline_styles[poly_idx].clone();
        let before_meta = raw.entity_metadata.get(&entity_id).cloned();
        let before_poly = raw.strings.polylines[poly_idx].clone();

        let mut next_style = before_style.clone().unwrap_or_default();
        next_style.annotation = annotation.clone();
        let after_style = if next_style.is_empty() {
            None
        } else {
            Some(next_style)
        };

        let in_edit_session = self.edit.active_layer_id.as_deref() == Some(layer_id);
        if in_edit_session {
            let before = EntitySnapshot::Polyline {
                polyline: before_poly.clone(),
                style: before_style,
                metadata: before_meta.clone(),
            };
            let after = EntitySnapshot::Polyline {
                polyline: before_poly,
                style: after_style.clone(),
                metadata: before_meta,
            };
            let cs = EditChangeSet {
                label: "Edit Element Annotation".to_string(),
                changes: vec![EntityChange {
                    kind: EditEntityKind::Polyline,
                    entity_id,
                    index: poly_idx,
                    before: Some(before),
                    after: Some(after),
                }],
            };
            let stack = self.edit.stacks.entry(layer_id.to_string()).or_default();
            stack
                .apply(raw, cs)
                .map_err(|e| AppError::InvalidParameter(e.to_string()))?;
        } else {
            raw.polyline_styles[poly_idx] = after_style;
        }

        if annotation.is_some() {
            self.boundaries[bnd_idx].show_annotations = true;
        }
        self.status_message = if annotation.is_some() {
            format!("Updated annotation on element #{entity_id}.")
        } else {
            format!("Cleared annotation on element #{entity_id}.")
        };
        Ok(())
    }
}

fn chrono_free_utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{secs}")
}
