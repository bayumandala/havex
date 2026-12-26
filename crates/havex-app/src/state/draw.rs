//! State and headless workflow engine for Ribbon `Home › Edit` (Design Attributes)
//! and `Home › Draw` (12 interactive `f64` CAD drawing tools).

use havex_domain::{CadDesignAttributes, CadFillPattern, CadMarkerStyle, MAX_CUSTOM_COLORS};
use havex_geom::{
    build_arc_3pt, build_circle_3pt, build_circle_center_radius, build_concentric_circles,
    build_parallelogram_3pt, build_rectangle_2pt, build_regular_polygon, build_spline_curve,
    resolve_constrained_point, Polyline3D, TextAnnotation, TextKind, Vec3,
    DRAW_DEFAULT_CHORD_TOL_M, DRAW_MAX_REGULAR_SIDES, DRAW_MAX_SPLINE_SUBDIVISIONS,
};
use havex_io::{CadEntityStyle, EntityMetadata, LineTypePattern};

use super::edit::{
    allocate_next_entity_id, EditChangeSet, EditEntityKind, EntityChange, EntitySnapshot,
};
use super::{AppError, AppState, FeedbackLevel, InteractionMode, SelectedTreeItem};

/// Standard 16-color CAD palette shown in `Home › Edit › Colour`.
pub const STANDARD_CAD_COLORS: &[(&str, [f32; 4])] = &[
    ("White", [1.0, 1.0, 1.0, 1.0]),
    ("Red", [0.95, 0.25, 0.25, 1.0]),
    ("Yellow", [0.98, 0.88, 0.22, 1.0]),
    ("Green", [0.22, 0.85, 0.35, 1.0]),
    ("Cyan", [0.20, 0.85, 0.92, 1.0]),
    ("Blue", [0.28, 0.55, 0.98, 1.0]),
    ("Magenta", [0.90, 0.32, 0.88, 1.0]),
    ("Orange", [0.98, 0.58, 0.18, 1.0]),
    ("Brown", [0.65, 0.42, 0.22, 1.0]),
    ("Lime", [0.62, 0.92, 0.24, 1.0]),
    ("Teal", [0.16, 0.68, 0.62, 1.0]),
    ("Sky", [0.45, 0.78, 0.98, 1.0]),
    ("Purple", [0.62, 0.38, 0.92, 1.0]),
    ("Pink", [0.96, 0.58, 0.74, 1.0]),
    ("Light Gray", [0.75, 0.78, 0.82, 1.0]),
    ("Dark Gray", [0.42, 0.45, 0.50, 1.0]),
];

/// Standard CAD line weights (millimeters) shown in `Home › Edit › Line Weight`.
pub const STANDARD_LINEWEIGHTS_MM: &[f32] = &[0.13, 0.18, 0.25, 0.35, 0.50, 0.70, 1.00, 1.40, 2.00];

/// Standard CAD line styles shown in `Home › Edit › Line Style`.
pub const STANDARD_LINESTYLES: &[LineTypePattern] = &[
    LineTypePattern::Solid,
    LineTypePattern::Dashed,
    LineTypePattern::Dotted,
    LineTypePattern::DashDot,
    LineTypePattern::DashDotDot,
    LineTypePattern::Center,
];

/// The 12 interactive CAD drawing tools in `Home › Draw`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrawTool {
    Text,
    Point,
    Line,
    Polygon,
    Rectangle,
    Parallelogram,
    Arc,
    Spline,
    RegularPolygon,
    CircleCenter,
    Circle3Pt,
    ConcentricCircles,
}

impl DrawTool {
    /// Gallery order matching MineScape `Home › Draw` (5 columns × 3 rows, 12 items).
    pub const GALLERY_ORDER: [Self; 12] = [
        Self::Text,
        Self::Point,
        Self::Line,
        Self::Polygon,
        Self::Rectangle,
        Self::Parallelogram,
        Self::Arc,
        Self::Spline,
        Self::RegularPolygon,
        Self::CircleCenter,
        Self::Circle3Pt,
        Self::ConcentricCircles,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Point => "Point",
            Self::Line => "Line",
            Self::Polygon => "Polygon",
            Self::Rectangle => "Rectangle",
            Self::Parallelogram => "Parallelogram",
            Self::Arc => "Arc (3-Point)",
            Self::Spline => "Curve / Spline",
            Self::RegularPolygon => "Regular Polygon",
            Self::CircleCenter => "Circle (Center-Radius)",
            Self::Circle3Pt => "Circle (3-Point)",
            Self::ConcentricCircles => "Concentric Circles",
        }
    }

    pub fn prompt(self, picked: usize) -> &'static str {
        match self {
            Self::Text => "Draw Text: click placement point in viewport (Esc to exit).",
            Self::Point => match picked {
                0 => "Draw Vertex (X): click vertices to place as a group (Space/Enter/Right-Click to finish, Esc to exit).",
                _ => "Draw Vertex (X): click next vertex, or Space/Enter/Right-Click to finish (Backspace undo).",
            },
            Self::Line => match picked {
                0 => "Draw Line (L): click start point (S/E snap, Ctrl+D/A/F constraints).",
                1 => "Draw Line (L): click next vertex (Backspace undo, Esc cancel).",
                _ => "Draw Line (L): click next vertex, or Space/Enter/Right-Click to finish.",
            },
            Self::Polygon => match picked {
                0 => "Draw Polygon (P): click first vertex.",
                1 => "Draw Polygon (P): click second vertex.",
                2 => "Draw Polygon (P): click third vertex.",
                _ => "Draw Polygon (P): click next vertex, or Space/Enter/Right-Click to close.",
            },
            Self::Rectangle => match picked {
                0 => "Draw Rectangle: click first corner.",
                _ => "Draw Rectangle: click opposite corner.",
            },
            Self::Parallelogram => match picked {
                0 => "Draw Parallelogram: click P1 (base start).",
                1 => "Draw Parallelogram: click P2 (base end).",
                _ => "Draw Parallelogram: click P3 (width & direction).",
            },
            Self::Arc => match picked {
                0 => "Draw Arc: click P1 (arc start).",
                1 => "Draw Arc: click P2 (point on arc).",
                _ => "Draw Arc: click P3 (arc end).",
            },
            Self::Spline => match picked {
                0 => "Draw Curve / Spline: click first control point.",
                1 => "Draw Curve / Spline: click second control point.",
                _ => "Draw Curve / Spline: click next control point, or Enter / Right-Click to finish.",
            },
            Self::RegularPolygon => match picked {
                0 => "Draw Regular Polygon: click center point.",
                _ => "Draw Regular Polygon: click first vertex / radius point.",
            },
            Self::CircleCenter => match picked {
                0 => "Draw Circle: click center point.",
                _ => "Draw Circle: click radius point.",
            },
            Self::Circle3Pt => match picked {
                0 => "Draw 3-Point Circle: click P1 on circumference.",
                1 => "Draw 3-Point Circle: click P2 on circumference.",
                _ => "Draw 3-Point Circle: click P3 on circumference.",
            },
            Self::ConcentricCircles => match picked {
                0 => "Draw Concentric Circles: click shared center point.",
                1 => "Draw Concentric Circles: click first radius point (R1).",
                _ => "Draw Concentric Circles: click second radius point (R2).",
            },
        }
    }

    /// Returns `true` for multi-point tools finalized with `Enter` / `Space` / Right-Click.
    #[inline]
    pub fn is_multi_point(self) -> bool {
        matches!(
            self,
            Self::Point | Self::Line | Self::Polygon | Self::Spline
        )
    }
}

/// Active modal/floating popup launched from `Home › Edit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeEditDialogKind {
    #[default]
    None,
    DefaultSettings,
    CustomColors,
}

/// User-configurable parameters for `Home › Draw` tools.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawParams {
    pub text_content: String,
    pub text_height_m: f64,
    pub text_rotation_deg: f64,
    pub parallelogram_orthogonal: bool,
    pub regular_polygon_sides: usize,
    pub chord_tol_m: f64,
    pub spline_subdivisions: usize,
    pub spline_closed: bool,
    pub override_z_enabled: bool,
    pub override_z_value: f64,
}

impl Default for DrawParams {
    fn default() -> Self {
        Self {
            text_content: "TEXT".to_string(),
            text_height_m: 5.0,
            text_rotation_deg: 0.0,
            parallelogram_orthogonal: false,
            regular_polygon_sides: 6,
            chord_tol_m: DRAW_DEFAULT_CHORD_TOL_M,
            spline_subdivisions: 8,
            spline_closed: false,
            override_z_enabled: false,
            override_z_value: 0.0,
        }
    }
}

/// Session state for Ribbon `Home › Edit` (Design Attributes) and `Home › Draw`.
#[derive(Debug, Clone)]
pub struct DrawState {
    pub active_tool: Option<DrawTool>,
    pub picked_points: Vec<Vec3>,
    pub hover_point: Option<Vec3>,
    pub params: DrawParams,
    /// Current active design attributes applied to newly drawn entities (and synced by `Home › Edit`).
    pub active_attributes: CadDesignAttributes,
    /// Visible top row index (0..=1) of the 5-column `Home › Draw` gallery.
    pub gallery_scroll_row: usize,
    /// Active floating dialog launched from `Home › Edit` (`Default Settings` / `Add Custom Colours`).
    pub home_edit_dialog: HomeEditDialogKind,
    /// Draft RGBA picker color inside `Add Custom Colours`.
    pub new_custom_color: [f32; 4],
    /// Draft attributes inside `Default Settings`.
    pub default_settings_draft: Option<CadDesignAttributes>,
}

impl Default for DrawState {
    fn default() -> Self {
        Self {
            active_tool: None,
            picked_points: Vec::new(),
            hover_point: None,
            params: DrawParams::default(),
            active_attributes: CadDesignAttributes::default(),
            gallery_scroll_row: 0,
            home_edit_dialog: HomeEditDialogKind::None,
            new_custom_color: [0.25, 0.75, 0.95, 1.0],
            default_settings_draft: None,
        }
    }
}

impl DrawState {
    /// Reset transient drawing points/tool without erasing active design attributes.
    pub fn clear_workflow(&mut self) {
        self.active_tool = None;
        self.picked_points.clear();
        self.hover_point = None;
    }

    /// Build a [`CadEntityStyle`] from `active_attributes` for newly drawn polylines/polygons.
    pub fn build_polyline_style(&self, closed: bool) -> Option<CadEntityStyle> {
        let a = &self.active_attributes;
        let linetype = a
            .linetype_name
            .as_deref()
            .map(|name| LineTypePattern::from_dxf_ltype(name, None));
        let fill_pattern = if closed {
            a.fill_pattern.filter(|&fp| fp != CadFillPattern::None)
        } else {
            None
        };
        let style = CadEntityStyle {
            color: a.color,
            lineweight_mm: a.lineweight_mm,
            linetype_name: a.linetype_name.clone(),
            linetype,
            linetype_scale: None,
            fill_pattern,
            annotation: None,
        };
        if style.is_empty() {
            None
        } else {
            Some(style)
        }
    }
}

impl AppState {
    /// Sync `draw.active_attributes` from `project_settings.default_design_attributes`.
    pub fn sync_draw_attributes_from_project_defaults(&mut self) {
        self.draw.active_attributes = self.project_settings.default_design_attributes.sanitized();
    }

    /// Resolve a Hot `.hvxgrp` boundary layer suitable for auto-starting an Edit Session for Draw.
    fn resolve_draw_target_layer_id(&self) -> Option<String> {
        if let Some(active) = self.edit.active_layer_id.as_ref() {
            return Some(active.clone());
        }
        // Prefer currently selected boundary layer in Layer Tree if editable.
        for item in self.active_tree_selection() {
            if let SelectedTreeItem::CadLayer(id) = item {
                if self.is_layer_editable_hvxgrp(&id) {
                    return Some(id);
                }
            }
        }
        // Prefer selected target in Edit Session dropdown if editable.
        if let Some(target) = self.edit.selected_target_layer_id.as_ref() {
            if self.is_layer_editable_hvxgrp(target) {
                return Some(target.clone());
            }
        }
        // Fallback: first visible editable Hot `.hvxgrp` boundary layer.
        self.boundaries
            .iter()
            .find(|b| b.visible && self.is_layer_editable_hvxgrp(&b.id))
            .or_else(|| {
                self.boundaries
                    .iter()
                    .find(|b| self.is_layer_editable_hvxgrp(&b.id))
            })
            .map(|b| b.id.clone())
    }

    /// Returns `true` if `layer_id` is a loaded Hot `.hvxgrp` layer (or in-memory editable CAD layer).
    fn is_layer_editable_hvxgrp(&self, layer_id: &str) -> bool {
        self.boundaries
            .iter()
            .find(|b| b.id == layer_id)
            .is_some_and(|b| {
                b.visible && b.hvxgrp_cold_source.is_some() && b.raw_data.is_some() && !b.is_cold()
            })
    }

    /// Activate one of the 12 `Home › Draw` tools, auto-starting an Edit Session if needed.
    pub fn activate_draw_tool(&mut self, tool: DrawTool) -> Result<(), AppError> {
        if self.edit.active_layer_id.is_none() {
            let Some(target_id) = self.resolve_draw_target_layer_id() else {
                let msg =
                    "Draw requires an editable CAD (.hvxgrp) layer. Open or create a CAD layer first.";
                self.status_message = msg.to_string();
                self.log_feedback(FeedbackLevel::Warn, msg);
                return Err(AppError::InvalidParameter(msg.to_string()));
            };
            self.start_edit_session(&target_id)?;
        }

        // Toggle off if clicking the same active draw tool.
        if self.interaction_mode == InteractionMode::Draw && self.draw.active_tool == Some(tool) {
            self.draw.clear_workflow();
            self.interaction_mode = InteractionMode::Navigate;
            self.status_message = format!("Draw {}: exited.", tool.label());
            return Ok(());
        }

        self.edit.active_tool = super::EditTool::None;
        self.draw.active_tool = Some(tool);
        self.draw.picked_points.clear();
        self.draw.hover_point = None;
        self.interaction_mode = InteractionMode::Draw;
        self.status_message = tool.prompt(0).to_string();
        Ok(())
    }

    /// Cancel current draw draft (`Esc`): clears picked points first, or exits Draw mode when empty.
    pub fn cancel_draw_tool(&mut self) {
        if !self.draw.picked_points.is_empty() {
            self.draw.picked_points.clear();
            self.draw.hover_point = None;
            if let Some(tool) = self.draw.active_tool {
                self.status_message = format!("Draft cleared. {}", tool.prompt(0));
            }
        } else {
            self.draw.clear_workflow();
            if self.interaction_mode == InteractionMode::Draw {
                self.interaction_mode = InteractionMode::Navigate;
            }
            self.status_message = "Draw mode cancelled.".to_string();
        }
    }

    /// Remove the last picked point (`Backspace`) while drawing.
    pub fn undo_last_draw_point(&mut self) {
        if self.draw.picked_points.pop().is_some() {
            if let Some(tool) = self.draw.active_tool {
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
            }
        }
    }

    /// Apply optional Z override, 2D polygon drafting plane, and Global Drafting Constraints (`Ctrl+D`/`Ctrl+A`/`Ctrl+F`).
    fn resolve_draw_point(&self, raw_point: Vec3) -> Vec3 {
        let mut pt = raw_point;
        if self.draw.params.override_z_enabled && self.draw.params.override_z_value.is_finite() {
            pt.z = self.draw.params.override_z_value;
        } else if !self.edit.polygons_tool.use_3d_polygon_drawing
            && matches!(
                self.draw.active_tool,
                Some(
                    DrawTool::Polygon
                        | DrawTool::Rectangle
                        | DrawTool::Parallelogram
                        | DrawTool::RegularPolygon
                        | DrawTool::CircleCenter
                        | DrawTool::Circle3Pt
                        | DrawTool::ConcentricCircles
                )
            )
        {
            if let Some(first) = self.draw.picked_points.first() {
                pt.z = first.z;
            }
        }
        if let Some(&anchor) = self.draw.picked_points.last() {
            if self.edit.drafting_constraints.is_any_locked() {
                if let Ok(constrained) = resolve_constrained_point(
                    anchor,
                    pt,
                    &self.edit.drafting_constraints.constraints,
                ) {
                    pt = constrained;
                }
            }
        }
        pt
    }

    /// Update live viewport cursor hover point for real-time shape preview.
    pub fn update_draw_hover(&mut self, raw_point: Vec3) {
        let pt = self.resolve_draw_point(raw_point);
        self.draw.hover_point = Some(pt);
    }

    /// Record a picked 3D point for the active `DrawTool`.
    /// Returns `Ok(true)` when an entity was committed, `Ok(false)` when awaiting more points.
    pub fn record_draw_point(&mut self, raw_point: Vec3) -> Result<bool, AppError> {
        let Some(tool) = self.draw.active_tool else {
            return Ok(false);
        };
        let pt = self.resolve_draw_point(raw_point);

        match tool {
            DrawTool::Point => {
                self.draw.picked_points.push(pt);
                let count = self.draw.picked_points.len();
                self.status_message = format!(
                    "Vertex {count} queued at ({:.3}, {:.3}, {:.3}). {}",
                    pt.x,
                    pt.y,
                    pt.z,
                    tool.prompt(count)
                );
                Ok(false)
            }
            DrawTool::Text => {
                let text = self.draw.params.text_content.trim().to_string();
                if text.is_empty() {
                    let msg = "Draw Text: enter non-empty text in the Draw tool window first.";
                    self.status_message = msg.to_string();
                    return Err(AppError::InvalidParameter(msg.to_string()));
                }
                self.commit_drawn_text(pt, text)?;
                self.draw.picked_points.clear();
                self.status_message = format!(
                    "Text created at ({:.3}, {:.3}, {:.3}). {}",
                    pt.x,
                    pt.y,
                    pt.z,
                    tool.prompt(0)
                );
                Ok(true)
            }
            DrawTool::Line | DrawTool::Polygon | DrawTool::Spline => {
                self.draw.picked_points.push(pt);
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
            DrawTool::Rectangle => {
                self.draw.picked_points.push(pt);
                if self.draw.picked_points.len() >= 2 {
                    let p1 = self.draw.picked_points[0];
                    let p2 = self.draw.picked_points[1];
                    let poly = build_rectangle_2pt(p1, p2)?;
                    self.commit_drawn_polylines("Draw Rectangle", vec![poly])?;
                    self.draw.picked_points.clear();
                    self.status_message = format!("Rectangle created. {}", tool.prompt(0));
                    return Ok(true);
                }
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
            DrawTool::RegularPolygon => {
                self.draw.picked_points.push(pt);
                if self.draw.picked_points.len() >= 2 {
                    let center = self.draw.picked_points[0];
                    let vertex = self.draw.picked_points[1];
                    let sides = self
                        .draw
                        .params
                        .regular_polygon_sides
                        .clamp(3, DRAW_MAX_REGULAR_SIDES);
                    let poly = build_regular_polygon(center, vertex, sides)?;
                    self.commit_drawn_polylines(
                        &format!("Draw Regular Polygon ({sides}-gon)"),
                        vec![poly],
                    )?;
                    self.draw.picked_points.clear();
                    self.status_message =
                        format!("Regular {sides}-gon created. {}", tool.prompt(0));
                    return Ok(true);
                }
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
            DrawTool::CircleCenter => {
                self.draw.picked_points.push(pt);
                if self.draw.picked_points.len() >= 2 {
                    let center = self.draw.picked_points[0];
                    let rpt = self.draw.picked_points[1];
                    let tol = self.draw.params.chord_tol_m.max(1e-4);
                    let poly = build_circle_center_radius(center, rpt, tol)?;
                    self.commit_drawn_polylines("Draw Circle (Center)", vec![poly])?;
                    self.draw.picked_points.clear();
                    self.status_message = format!("Circle created. {}", tool.prompt(0));
                    return Ok(true);
                }
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
            DrawTool::Parallelogram => {
                self.draw.picked_points.push(pt);
                if self.draw.picked_points.len() >= 3 {
                    let p1 = self.draw.picked_points[0];
                    let p2 = self.draw.picked_points[1];
                    let p3 = self.draw.picked_points[2];
                    let poly = build_parallelogram_3pt(
                        p1,
                        p2,
                        p3,
                        self.draw.params.parallelogram_orthogonal,
                    )?;
                    self.commit_drawn_polylines("Draw Parallelogram", vec![poly])?;
                    self.draw.picked_points.clear();
                    self.status_message = format!("Parallelogram created. {}", tool.prompt(0));
                    return Ok(true);
                }
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
            DrawTool::Circle3Pt => {
                self.draw.picked_points.push(pt);
                if self.draw.picked_points.len() >= 3 {
                    let p1 = self.draw.picked_points[0];
                    let p2 = self.draw.picked_points[1];
                    let p3 = self.draw.picked_points[2];
                    let tol = self.draw.params.chord_tol_m.max(1e-4);
                    let poly = build_circle_3pt(p1, p2, p3, tol)?;
                    self.commit_drawn_polylines("Draw Circle (3-Point)", vec![poly])?;
                    self.draw.picked_points.clear();
                    self.status_message = format!("3-Point Circle created. {}", tool.prompt(0));
                    return Ok(true);
                }
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
            DrawTool::ConcentricCircles => {
                self.draw.picked_points.push(pt);
                if self.draw.picked_points.len() >= 3 {
                    let center = self.draw.picked_points[0];
                    let r1 = self.draw.picked_points[1];
                    let r2 = self.draw.picked_points[2];
                    let tol = self.draw.params.chord_tol_m.max(1e-4);
                    let [c1, c2] = build_concentric_circles(center, r1, r2, tol)?;
                    self.commit_drawn_polylines("Draw Concentric Circles", vec![c1, c2])?;
                    self.draw.picked_points.clear();
                    self.status_message = format!("Concentric Circles created. {}", tool.prompt(0));
                    return Ok(true);
                }
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
            DrawTool::Arc => {
                self.draw.picked_points.push(pt);
                if self.draw.picked_points.len() >= 3 {
                    let p1 = self.draw.picked_points[0];
                    let p2 = self.draw.picked_points[1];
                    let p3 = self.draw.picked_points[2];
                    let tol = self.draw.params.chord_tol_m.max(1e-4);
                    let poly = build_arc_3pt(p1, p2, p3, tol)?;
                    self.commit_drawn_polylines("Draw Arc (3-Point)", vec![poly])?;
                    self.draw.picked_points.clear();
                    self.status_message = format!("Arc created. {}", tool.prompt(0));
                    return Ok(true);
                }
                self.status_message = tool.prompt(self.draw.picked_points.len()).to_string();
                Ok(false)
            }
        }
    }

    /// Finalize a multi-point draw tool (`Point`, `Line`, `Polygon`, `Spline`) on `Enter`/`Space`/Right-Click.
    pub fn finalize_draw_entity(&mut self) -> Result<bool, AppError> {
        let Some(tool) = self.draw.active_tool else {
            return Ok(false);
        };
        let pts = self.draw.picked_points.clone();
        match tool {
            DrawTool::Point => {
                if pts.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "Draw Vertex requires at least 1 point.".to_string(),
                    ));
                }
                let count = pts.len();
                if count == 1 {
                    self.commit_drawn_point(pts[0])?;
                    self.status_message = format!("Vertex created. {}", tool.prompt(0));
                } else {
                    self.commit_drawn_vertex_group(&pts)?;
                    self.status_message = format!(
                        "Vertex group ({count} vertices) created. {}",
                        tool.prompt(0)
                    );
                }
                self.draw.picked_points.clear();
                Ok(true)
            }
            DrawTool::Line => {
                if pts.len() < 2 {
                    return Err(AppError::InvalidParameter(
                        "Draw Line requires at least 2 points.".to_string(),
                    ));
                }
                let poly = Polyline3D {
                    vertices: pts,
                    closed: false,
                    layer: String::new(),
                    string_id: None,
                };
                self.commit_drawn_polylines("Draw Line", vec![poly])?;
                self.draw.picked_points.clear();
                self.status_message = format!("Line created. {}", tool.prompt(0));
                Ok(true)
            }
            DrawTool::Polygon => {
                if pts.len() < 3 {
                    return Err(AppError::InvalidParameter(
                        "Draw Polygon requires at least 3 points.".to_string(),
                    ));
                }
                let poly = Polyline3D {
                    vertices: pts,
                    closed: true,
                    layer: String::new(),
                    string_id: None,
                };
                self.commit_drawn_polylines("Draw Polygon", vec![poly])?;
                self.draw.picked_points.clear();
                self.status_message = format!("Polygon created. {}", tool.prompt(0));
                Ok(true)
            }
            DrawTool::Spline => {
                let closed = self.draw.params.spline_closed;
                let subdiv = self
                    .draw
                    .params
                    .spline_subdivisions
                    .clamp(1, DRAW_MAX_SPLINE_SUBDIVISIONS);
                let poly = build_spline_curve(&pts, closed, subdiv)?;
                self.commit_drawn_polylines("Draw Curve / Spline", vec![poly])?;
                self.draw.picked_points.clear();
                self.status_message = format!("Curve / Spline created. {}", tool.prompt(0));
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Compute real-time 3D preview polylines for the viewport overlay.
    pub fn compute_draw_preview_polylines(&self) -> Vec<Polyline3D> {
        let Some(tool) = self.draw.active_tool else {
            return Vec::new();
        };
        let pts = &self.draw.picked_points;
        let hover = self.draw.hover_point;
        let tol = self.draw.params.chord_tol_m.max(1e-4);

        match tool {
            DrawTool::Point | DrawTool::Text => Vec::new(),
            DrawTool::Line => {
                let mut v = pts.clone();
                if let Some(h) = hover {
                    v.push(h);
                }
                if v.len() >= 2 {
                    vec![Polyline3D {
                        vertices: v,
                        closed: false,
                        layer: String::new(),
                        string_id: None,
                    }]
                } else {
                    Vec::new()
                }
            }
            DrawTool::Polygon => {
                let mut v = pts.clone();
                if let Some(h) = hover {
                    v.push(h);
                }
                if v.len() >= 2 {
                    vec![Polyline3D {
                        closed: v.len() >= 3,
                        vertices: v,
                        layer: String::new(),
                        string_id: None,
                    }]
                } else {
                    Vec::new()
                }
            }
            DrawTool::Rectangle => {
                if let (Some(&p1), Some(p2)) = (pts.first(), hover) {
                    build_rectangle_2pt(p1, p2)
                        .map(|p| vec![p])
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            }
            DrawTool::Parallelogram => match (pts.len(), hover) {
                (1, Some(h)) => vec![Polyline3D {
                    vertices: vec![pts[0], h],
                    closed: false,
                    layer: String::new(),
                    string_id: None,
                }],
                (2, Some(h)) => build_parallelogram_3pt(
                    pts[0],
                    pts[1],
                    h,
                    self.draw.params.parallelogram_orthogonal,
                )
                .map(|p| vec![p])
                .unwrap_or_else(|_| {
                    vec![Polyline3D {
                        vertices: vec![pts[0], pts[1]],
                        closed: false,
                        layer: String::new(),
                        string_id: None,
                    }]
                }),
                _ => Vec::new(),
            },
            DrawTool::RegularPolygon => {
                if let (Some(&c), Some(h)) = (pts.first(), hover) {
                    let sides = self
                        .draw
                        .params
                        .regular_polygon_sides
                        .clamp(3, DRAW_MAX_REGULAR_SIDES);
                    build_regular_polygon(c, h, sides)
                        .map(|p| vec![p])
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            }
            DrawTool::CircleCenter => {
                if let (Some(&c), Some(h)) = (pts.first(), hover) {
                    build_circle_center_radius(c, h, tol)
                        .map(|p| vec![p])
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            }
            DrawTool::Circle3Pt => match (pts.len(), hover) {
                (1, Some(h)) => vec![Polyline3D {
                    vertices: vec![pts[0], h],
                    closed: false,
                    layer: String::new(),
                    string_id: None,
                }],
                (2, Some(h)) => build_circle_3pt(pts[0], pts[1], h, tol)
                    .map(|p| vec![p])
                    .unwrap_or_else(|_| {
                        vec![Polyline3D {
                            vertices: vec![pts[0], pts[1], h],
                            closed: false,
                            layer: String::new(),
                            string_id: None,
                        }]
                    }),
                _ => Vec::new(),
            },
            DrawTool::ConcentricCircles => match (pts.len(), hover) {
                (1, Some(h)) => build_circle_center_radius(pts[0], h, tol)
                    .map(|p| vec![p])
                    .unwrap_or_default(),
                (2, Some(h)) => {
                    let mut out = Vec::new();
                    if let Ok(c1) = build_circle_center_radius(pts[0], pts[1], tol) {
                        out.push(c1);
                    }
                    if let Ok(c2) = build_circle_center_radius(pts[0], h, tol) {
                        out.push(c2);
                    }
                    out
                }
                _ => Vec::new(),
            },
            DrawTool::Arc => match (pts.len(), hover) {
                (1, Some(h)) => vec![Polyline3D {
                    vertices: vec![pts[0], h],
                    closed: false,
                    layer: String::new(),
                    string_id: None,
                }],
                (2, Some(h)) => build_arc_3pt(pts[0], pts[1], h, tol)
                    .map(|p| vec![p])
                    .unwrap_or_else(|_| {
                        vec![Polyline3D {
                            vertices: vec![pts[0], pts[1], h],
                            closed: false,
                            layer: String::new(),
                            string_id: None,
                        }]
                    }),
                _ => Vec::new(),
            },
            DrawTool::Spline => {
                let mut v = pts.clone();
                if let Some(h) = hover {
                    v.push(h);
                }
                if v.len() >= 2 {
                    let subdiv = self
                        .draw
                        .params
                        .spline_subdivisions
                        .clamp(1, DRAW_MAX_SPLINE_SUBDIVISIONS);
                    build_spline_curve(&v, self.draw.params.spline_closed && v.len() >= 3, subdiv)
                        .map(|p| vec![p])
                        .unwrap_or_else(|_| {
                            vec![Polyline3D {
                                vertices: v,
                                closed: false,
                                layer: String::new(),
                                string_id: None,
                            }]
                        })
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn commit_drawn_point(&mut self, position: Vec3) -> Result<u64, AppError> {
        let active_id = self
            .edit
            .active_layer_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("No active edit session.".to_string()))?;
        let (layer_name, next_idx, new_id) = {
            let bnd = self
                .boundaries
                .iter_mut()
                .find(|b| b.id == active_id)
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let name = bnd.name.clone();
            let raw = bnd
                .raw_data
                .as_mut()
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let idx = raw.points.points.len();
            let id = allocate_next_entity_id(raw);
            (name, idx, id)
        };
        let color = self.draw.active_attributes.color;
        let marker = self.draw.active_attributes.marker;
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Draw Point #{new_id}"),
            changes: vec![EntityChange {
                kind: EditEntityKind::Point,
                entity_id: new_id,
                index: next_idx,
                before: None,
                after: Some(EntitySnapshot::Point {
                    position,
                    layer: layer_name,
                    color,
                    marker,
                    metadata: None,
                }),
            }],
        })?;
        Ok(new_id)
    }

    fn commit_drawn_vertex_group(&mut self, positions: &[Vec3]) -> Result<Vec<u64>, AppError> {
        let active_id = self
            .edit
            .active_layer_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("No active edit session.".to_string()))?;
        let (layer_name, mut next_idx) = {
            let bnd = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let len = bnd
                .raw_data
                .as_ref()
                .map(|r| r.points.points.len())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            (bnd.name.clone(), len)
        };
        let color = self.draw.active_attributes.color;
        let marker = self.draw.active_attributes.marker;
        let mut created_ids = Vec::with_capacity(positions.len());
        for _ in positions {
            let new_id = {
                let raw = self
                    .boundaries
                    .iter_mut()
                    .find(|b| b.id == active_id)
                    .and_then(|b| b.raw_data.as_mut())
                    .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
                allocate_next_entity_id(raw)
            };
            created_ids.push(new_id);
        }
        let group_name = format!("VGRP_{}", created_ids[0]);
        let mut changes = Vec::with_capacity(positions.len());
        for (&position, &new_id) in positions.iter().zip(&created_ids) {
            changes.push(EntityChange {
                kind: EditEntityKind::Point,
                entity_id: new_id,
                index: next_idx,
                before: None,
                after: Some(EntitySnapshot::Point {
                    position,
                    layer: layer_name.clone(),
                    color,
                    marker,
                    metadata: Some(EntityMetadata {
                        name: None,
                        group: Some(group_name.clone()),
                        custom: std::collections::BTreeMap::new(),
                    }),
                }),
            });
            next_idx += 1;
        }
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Draw Vertex Group ({} vertices)", positions.len()),
            changes,
        })?;
        Ok(created_ids)
    }

    fn commit_drawn_text(&mut self, position: Vec3, text: String) -> Result<u64, AppError> {
        let active_id = self
            .edit
            .active_layer_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("No active edit session.".to_string()))?;
        let (layer_name, next_idx, new_id) = {
            let bnd = self
                .boundaries
                .iter_mut()
                .find(|b| b.id == active_id)
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let name = bnd.name.clone();
            let raw = bnd
                .raw_data
                .as_mut()
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let idx = raw.texts.len();
            let id = allocate_next_entity_id(raw);
            (name, idx, id)
        };
        let height = self.draw.params.text_height_m.clamp(0.1, 1000.0);
        let rotation_deg = self.draw.params.text_rotation_deg;
        let annotation = TextAnnotation {
            position,
            text,
            height,
            rotation_deg,
            layer: layer_name,
            kind: TextKind::Text,
        };
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("Draw Text #{new_id}"),
            changes: vec![EntityChange {
                kind: EditEntityKind::Text,
                entity_id: new_id,
                index: next_idx,
                before: None,
                after: Some(EntitySnapshot::Text {
                    annotation,
                    metadata: None,
                }),
            }],
        })?;
        Ok(new_id)
    }

    fn commit_drawn_polylines(
        &mut self,
        label: &str,
        polylines: Vec<Polyline3D>,
    ) -> Result<Vec<u64>, AppError> {
        let active_id = self
            .edit
            .active_layer_id
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("No active edit session.".to_string()))?;
        let mut created_ids = Vec::with_capacity(polylines.len());
        let mut changes = Vec::with_capacity(polylines.len());

        let (layer_name, mut next_idx) = {
            let bnd = self
                .boundaries
                .iter()
                .find(|b| b.id == active_id)
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            let len = bnd
                .raw_data
                .as_ref()
                .map(|r| r.strings.polylines.len())
                .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
            (bnd.name.clone(), len)
        };

        for mut poly in polylines {
            let new_id = {
                let raw = self
                    .boundaries
                    .iter_mut()
                    .find(|b| b.id == active_id)
                    .and_then(|b| b.raw_data.as_mut())
                    .ok_or_else(|| AppError::LayerNotFound(active_id.clone()))?;
                allocate_next_entity_id(raw)
            };
            poly.layer = layer_name.clone();
            let style = self.draw.build_polyline_style(poly.closed);
            created_ids.push(new_id);
            changes.push(EntityChange {
                kind: EditEntityKind::Polyline,
                entity_id: new_id,
                index: next_idx,
                before: None,
                after: Some(EntitySnapshot::Polyline {
                    polyline: poly,
                    style,
                    metadata: None,
                }),
            });
            next_idx += 1;
        }

        self.apply_changeset_to_active_layer(EditChangeSet {
            label: label.to_string(),
            changes,
        })?;
        Ok(created_ids)
    }

    // -------------------------------------------------------------------------
    // Home › Edit (Dual-Mode Design Attributes: Active Draw Style + Selected Elements)
    // -------------------------------------------------------------------------

    /// Apply a mutation closure to all selected entities in the active Edit Session (if any).
    /// Returns the number of modified entities (0 if no active edit session or no selection).
    fn apply_home_edit_to_selection(
        &mut self,
        label: &str,
        mutator: impl Fn(&mut EntitySnapshot) -> bool,
    ) -> Result<usize, AppError> {
        let Some(active_id) = self.edit.active_layer_id.clone() else {
            return Ok(0);
        };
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
            if mutator(&mut after) && after != before {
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
            return Ok(0);
        }
        let count = changes.len();
        self.apply_changeset_to_active_layer(EditChangeSet {
            label: format!("{label} ({count} element(s))"),
            changes,
        })?;
        Ok(count)
    }

    /// `Home › Edit › Colour`: updates active draw colour and applies to selected elements if any.
    pub fn apply_home_edit_color(&mut self, color: Option<[f32; 4]>) -> Result<usize, AppError> {
        self.draw.active_attributes.color = color;
        let updated = self.apply_home_edit_to_selection("Home Edit Colour", |snap| match snap {
            EntitySnapshot::Point { color: c, .. } => {
                *c = color;
                true
            }
            EntitySnapshot::Polyline { style, .. } => {
                let st = style.get_or_insert_with(CadEntityStyle::default);
                st.color = color;
                if st.is_empty() {
                    *style = None;
                }
                true
            }
            EntitySnapshot::Text { .. } => false,
        })?;
        if updated > 0 {
            self.status_message = format!("Colour updated on {updated} selected element(s).");
        }
        Ok(updated)
    }

    /// `Home › Edit › Fill Pattern`: updates active fill pattern and applies to selected closed polygons.
    pub fn apply_home_edit_fill_pattern(
        &mut self,
        fill_pattern: Option<CadFillPattern>,
    ) -> Result<usize, AppError> {
        self.draw.active_attributes.fill_pattern = fill_pattern;
        let normalized = fill_pattern.filter(|&fp| fp != CadFillPattern::None);
        let updated =
            self.apply_home_edit_to_selection("Home Edit Fill Pattern", |snap| match snap {
                EntitySnapshot::Polyline {
                    polyline, style, ..
                } if polyline.closed => {
                    let st = style.get_or_insert_with(CadEntityStyle::default);
                    st.fill_pattern = normalized;
                    if st.is_empty() {
                        *style = None;
                    }
                    true
                }
                _ => false,
            })?;
        if updated > 0 {
            self.status_message = format!("Fill Pattern updated on {updated} polygon(s).");
        }
        Ok(updated)
    }

    /// `Home › Edit › Line Style`: updates active line style and applies to selected polylines/polygons.
    pub fn apply_home_edit_linetype(
        &mut self,
        linetype: Option<LineTypePattern>,
    ) -> Result<usize, AppError> {
        self.draw.active_attributes.linetype_name =
            linetype.as_ref().map(|lt| lt.display_label().to_string());
        let updated =
            self.apply_home_edit_to_selection("Home Edit Line Style", |snap| match snap {
                EntitySnapshot::Polyline { style, .. } => {
                    let st = style.get_or_insert_with(CadEntityStyle::default);
                    st.linetype = linetype.clone();
                    st.linetype_name = linetype.as_ref().map(|lt| lt.display_label().to_string());
                    if st.is_empty() {
                        *style = None;
                    }
                    true
                }
                _ => false,
            })?;
        if updated > 0 {
            self.status_message = format!("Line Style updated on {updated} element(s).");
        }
        Ok(updated)
    }

    /// `Home › Edit › Line Weight`: updates active line weight and applies to selected polylines/polygons.
    pub fn apply_home_edit_lineweight(&mut self, lw: Option<f32>) -> Result<usize, AppError> {
        self.draw.active_attributes.lineweight_mm = lw;
        let updated =
            self.apply_home_edit_to_selection("Home Edit Line Weight", |snap| match snap {
                EntitySnapshot::Polyline { style, .. } => {
                    let st = style.get_or_insert_with(CadEntityStyle::default);
                    st.lineweight_mm = lw;
                    if st.is_empty() {
                        *style = None;
                    }
                    true
                }
                _ => false,
            })?;
        if updated > 0 {
            self.status_message = format!("Line Weight updated on {updated} element(s).");
        }
        Ok(updated)
    }

    /// `Home › Edit › Marker`: updates active point marker and applies to selected point elements.
    pub fn apply_home_edit_marker(
        &mut self,
        marker: Option<CadMarkerStyle>,
    ) -> Result<usize, AppError> {
        self.draw.active_attributes.marker = marker;
        let updated = self.apply_home_edit_to_selection("Home Edit Marker", |snap| match snap {
            EntitySnapshot::Point { marker: m, .. } => {
                *m = marker;
                true
            }
            _ => false,
        })?;
        if updated > 0 {
            self.status_message = format!("Marker style updated on {updated} point(s).");
        }
        Ok(updated)
    }

    /// `Home › Edit › Reset`: resets selected element(s) to default design attributes (`ByLayer`),
    /// or resets active draw attributes to `ProjectSettings.default_design_attributes` if no selection.
    pub fn apply_home_edit_reset(&mut self) -> Result<usize, AppError> {
        let updated = self.apply_home_edit_to_selection("Home Edit Reset", |snap| match snap {
            EntitySnapshot::Point { color, marker, .. } => {
                let changed = color.is_some() || marker.is_some();
                *color = None;
                *marker = None;
                changed
            }
            EntitySnapshot::Polyline { style, .. } => {
                let changed = style.is_some();
                *style = None;
                changed
            }
            EntitySnapshot::Text { .. } => false,
        })?;
        self.sync_draw_attributes_from_project_defaults();
        if updated > 0 {
            self.status_message =
                format!("Reset {updated} selected element(s) to default design attributes.");
        } else {
            self.status_message = "Active Draw attributes reset to Default Settings.".to_string();
        }
        Ok(updated)
    }

    /// Add a custom color to `project_settings.custom_colors` (up to `MAX_CUSTOM_COLORS = 50`).
    pub fn add_custom_color(&mut self, rgba: [f32; 4]) -> Result<(), AppError> {
        if self.project_settings.custom_colors.len() >= MAX_CUSTOM_COLORS {
            return Err(AppError::InvalidParameter(format!(
                "Maximum of {MAX_CUSTOM_COLORS} custom colours reached."
            )));
        }
        let clean = [
            rgba[0].clamp(0.0, 1.0),
            rgba[1].clamp(0.0, 1.0),
            rgba[2].clamp(0.0, 1.0),
            1.0,
        ];
        self.project_settings.custom_colors.push(clean);
        self.mark_project_dirty();
        self.status_message = format!(
            "Added custom colour ({}/{}).",
            self.project_settings.custom_colors.len(),
            MAX_CUSTOM_COLORS
        );
        Ok(())
    }

    /// Remove a custom color at `index` from `project_settings.custom_colors`.
    pub fn remove_custom_color(&mut self, index: usize) {
        if index < self.project_settings.custom_colors.len() {
            self.project_settings.custom_colors.remove(index);
            self.mark_project_dirty();
        }
    }

    /// Persist `Default Settings` into `project_settings` and sync active draw attributes.
    pub fn save_default_design_attributes(&mut self, attrs: CadDesignAttributes) {
        let clean = attrs.sanitized();
        self.project_settings.default_design_attributes = clean.clone();
        self.draw.active_attributes = clean;
        self.mark_project_dirty();
        self.status_message = "Default design attributes saved to project settings.".to_string();
    }
}
