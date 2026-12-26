//! Minescape-inspired top Ribbon UI for Havex (`File ▾` + Ribbon Tabs + Grouped Command Strip).
//!
//! Layout guarantees:
//! - Fixed compact height (~26 px tab bar + ~82 px command strip) so the 3D viewport stays large.
//! - Each group uses intrinsic horizontal width and paints its centered caption directly inside
//!   its own bounds (never expanding to fill the window).
//! - Flat Minescape-style buttons (transparent idle, subtle highlight on hover/active) with crisp
//!   colored vector icons.

use crate::app::PanelTab;
use crate::state::{
    AppState, DrawTool, EditTool, HomeEditDialogKind, InteractionMode, RibbonTab, SelectedTreeItem,
    STANDARD_CAD_COLORS, STANDARD_LINESTYLES, STANDARD_LINEWEIGHTS_MM,
};
use egui::{Color32, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2 as EguiVec2};
use havex_domain::{CadFillPattern, CadMarkerStyle, ViewportProjection};
use havex_render::ViewOrientation;

const RIBBON_CONTROLS_H: f32 = 62.0;
const RIBBON_CAPTION_H: f32 = 14.0;
const RIBBON_GROUP_H: f32 = RIBBON_CONTROLS_H + RIBBON_CAPTION_H + 4.0;
const RIBBON_ROW_H: f32 = 19.0;

const COL_TAB_BAR_BG: Color32 = Color32::from_rgb(26, 28, 32);
const COL_RIBBON_BG: Color32 = Color32::from_rgb(40, 43, 49);
const COL_RIBBON_BORDER: Color32 = Color32::from_rgb(62, 66, 74);
const COL_DIVIDER: Color32 = Color32::from_rgb(66, 70, 79);
const COL_CAPTION: Color32 = Color32::from_rgb(156, 163, 175);
const COL_HOVER_BG: Color32 = Color32::from_rgb(60, 65, 75);
const COL_ACTIVE_BG: Color32 = Color32::from_rgb(48, 92, 138);
const COL_ACTIVE_STROKE: Color32 = Color32::from_rgb(92, 156, 224);
const COL_INPUT_BG: Color32 = Color32::from_rgb(30, 33, 38);

/// Actions emitted by the Ribbon UI to be executed by `HavexApp` (file dialogs, dock focus, exports).
#[derive(Debug, Default)]
pub struct RibbonAction {
    pub open_project: bool,
    pub save_project: bool,
    pub save_project_as: bool,
    pub open_project_settings: bool,
    pub new_cad_viewport: bool,
    pub open_surface_group_hvxsfc: bool,
    pub import_surface_file: bool,
    pub import_cad_group_dgn: bool,
    pub open_build_tin: bool,
    pub open_volume_setup: bool,
    pub open_contour_dialog: bool,
    pub fit_extents: bool,
    pub fit_selected: bool,
    pub set_orientation: Option<ViewOrientation>,
    pub export_bookmarks_hvxview: bool,
    pub import_bookmarks_hvxview: bool,
    pub focus_panel: Option<PanelTab>,
    pub export_tin_dxf: Option<(String, String)>,
    pub export_contours_2d_dxf: Option<(String, String)>,
    pub export_contours_3d_dxf: Option<(String, String)>,
    pub export_section_2d_dxf: bool,
    pub export_section_3d_dxf: bool,
    pub export_batch_2d_dxf: bool,
    pub export_batch_3d_dxf: bool,
    pub export_cut_fill_csv: bool,
    pub export_multi_seam_sr_csv: bool,
    pub export_overdig_csv: bool,
    pub export_section_csv: bool,
    pub export_batch_csv: bool,
}

/// Compact vector icon identifiers rendered via `egui::Painter` (zero external image dependency).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RibbonIcon {
    NewCad,
    FitExtents,
    ZoomWindow,
    FitSelected,
    Orientation(ViewOrientation),
    ProjectionMode,
    Bookmark,
    XyzAxis,
    Annotation,
    Vertices,
    CycleBackground,
    EvictVram,
    Contour,
    Navigate,
    BuildTin,
    VolumeSr,
    SnapSurface,
    SnapVertex,
    SnapSegment,
    MeasureP2p,
    MeasurePolyline,
    ClosedLoop,
    SwapPoints,
    ClearMeasure,
    AnalysePanel,
    ElementDetails,
    ElementStatistics,
    ConvertToPolygons,
    ConvertToLines,
    ConvertToPoints,
    DrawLineLarge,
    DrawPolygonLarge,
    SelectSimilar,
    SelectionFilter,
    LassoSelect,
    FindElements,
    HideElements,
    ShowElements,
    // Compact Edit tab icons
    SessionStart,
    SessionStop,
    SessionSave,
    SessionDiscard,
    EditUndo,
    EditRedo,
    StyleFill,
    StyleLineStyle,
    StyleLineWeight,
    StyleMarker,
    StyleReset,
    StyleSettings,
    ElemDelete,
    ElemProperties,
    ElemMove,
    ElemCopy,
    ElemRotate,
    ElemScale,
    ElemContinue,
    ElemConnect,
    ElemBreak,
    ElemSubdivide,
    ElemOffset,
    ElemExtend,
    ElemDrape,
    ElemProject,
    PointsEditZ,
    PointsInsert,
    PointsDelete,
    PointsMove,
    PointsReverse,
    PointsReorder,
    PointsFilter,
    SegDelete,
    SegMove,
    SegRotate,
    SegIntersectTrim,
    SegConnectToggle,
    SegGrade,
    PolySplit,
    PolyBounding,
    PolyIntersect,
    PolyExclude,
    PolyMerge,
    Poly3dToggle,
    PolyDeleteOrigToggle,
    UtilRepair,
    UtilSmooth,
    UtilClip,
    UtilBoundary,
}

/// Render the complete top Ribbon (Tab Bar + Collapsible Command Strip + Active Job Bar).
pub fn show_ribbon(ui: &mut egui::Ui, state: &mut AppState) -> RibbonAction {
    let mut action = RibbonAction::default();
    let busy = state.worker.is_busy();

    // Row 1: Dark tab strip (File dropdown + folder-style Ribbon tabs + collapse toggle)
    egui::Frame::NONE
        .fill(COL_TAB_BAR_BG)
        .inner_margin(Margin {
            left: 6,
            right: 6,
            top: 3,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_height(24.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = EguiVec2::new(2.0, 0.0);

                // File dropdown button
                ui.menu_button(
                    RichText::new("  File  ")
                        .size(12.0)
                        .color(Color32::from_rgb(228, 232, 238)),
                    |ui| {
                        ui.set_min_width(210.0);
                        if ui
                            .add_enabled(!busy, egui::Button::new("Open Project..."))
                            .clicked()
                        {
                            ui.close();
                            action.open_project = true;
                        }
                        let save_label = if state.is_project_mode() {
                            "Save Project (Ctrl+S)"
                        } else {
                            "Save Project... (Ctrl+S)"
                        };
                        if ui
                            .add_enabled(!busy, egui::Button::new(save_label))
                            .clicked()
                        {
                            ui.close();
                            action.save_project = true;
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new("Save Project As..."))
                            .clicked()
                        {
                            ui.close();
                            action.save_project_as = true;
                        }
                        ui.separator();
                        if ui
                            .add_enabled(!busy, egui::Button::new("Open .hvxsfc..."))
                            .clicked()
                        {
                            ui.close();
                            action.open_surface_group_hvxsfc = true;
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new("Import Surface..."))
                            .clicked()
                        {
                            ui.close();
                            action.import_surface_file = true;
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new("Import CAD (.dgn)..."))
                            .clicked()
                        {
                            ui.close();
                            action.import_cad_group_dgn = true;
                        }
                        ui.separator();
                        if ui.button("Project Settings...").clicked() {
                            ui.close();
                            action.open_project_settings = true;
                        }
                    },
                );

                // Ribbon tabs styled as Minescape folder tabs merged into the ribbon strip below
                for tab in RibbonTab::ALL {
                    let active = state.active_ribbon_tab == tab && !state.ribbon_collapsed;
                    let resp = ribbon_tab_button(ui, tab.label(), active);
                    if resp.clicked() {
                        state.active_ribbon_tab = tab;
                        state.ribbon_collapsed = false;
                    }
                    if resp.double_clicked() {
                        state.ribbon_collapsed = !state.ribbon_collapsed;
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle_icon = if state.ribbon_collapsed { "v" } else { "^" };
                    let toggle_tip = if state.ribbon_collapsed {
                        "Expand Ribbon"
                    } else {
                        "Collapse Ribbon (more viewport space)"
                    };
                    if ui
                        .small_button(toggle_icon)
                        .on_hover_text(toggle_tip)
                        .clicked()
                    {
                        state.ribbon_collapsed = !state.ribbon_collapsed;
                    }
                    ui.label(
                        RichText::new(&state.project_name)
                            .size(11.0)
                            .color(COL_CAPTION),
                    );
                });
            });
        });

    // Row 2: Compact fixed-height grouped command strip (identical height across all tabs)
    if !state.ribbon_collapsed {
        egui::Frame::NONE
            .fill(COL_RIBBON_BG)
            .stroke(Stroke::new(1.0, COL_RIBBON_BORDER))
            .inner_margin(Margin {
                left: 6,
                right: 6,
                top: 4,
                bottom: 3,
            })
            .show(ui, |ui| {
                // Zero-allocation floating scrollbar keeps identical strip height across all tabs.
                let mut scroll = egui::style::ScrollStyle::floating();
                scroll.bar_inner_margin = 0.0;
                scroll.bar_outer_margin = 0.0;
                scroll.floating_allocated_width = 0.0;
                ui.style_mut().spacing.scroll = scroll;
                ui.set_min_height(RIBBON_GROUP_H);
                ui.set_max_height(RIBBON_GROUP_H);
                egui::ScrollArea::horizontal()
                    .id_salt("havex_ribbon_scroll")
                    .min_scrolled_height(RIBBON_GROUP_H)
                    .max_height(RIBBON_GROUP_H)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.horizontal(|ui| {
                            ui.set_min_height(RIBBON_GROUP_H);
                            ui.set_max_height(RIBBON_GROUP_H);
                            ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 0.0);
                            apply_stable_ribbon_visuals(ui);
                            match state.active_ribbon_tab {
                                RibbonTab::Home => {
                                    show_home_tab_groups(ui, state, busy, &mut action)
                                }
                                RibbonTab::Edit => show_edit_tab_groups(ui, state, busy),
                                RibbonTab::Analyse => {
                                    show_analyse_tab_groups(ui, state, &mut action)
                                }
                            }
                        });
                    });
            });
    }

    // Row 3: Background worker progress bar (only when active)
    if let Some(job) = state.active_job.clone() {
        egui::Frame::NONE
            .fill(COL_TAB_BAR_BG)
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(&job.label);
                    ui.add(
                        egui::ProgressBar::new(job.fraction)
                            .desired_width(220.0)
                            .text(format!("{} — {}", job.stage, job.message)),
                    );
                    if ui
                        .add_enabled(!job.cancel_requested, egui::Button::new("Cancel"))
                        .clicked()
                    {
                        state.cancel_active_job();
                    }
                });
            });
    }

    action
}

fn ribbon_tab_button(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let text_galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.0),
        Color32::WHITE,
    );
    let size = EguiVec2::new(text_galley.size().x + 22.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if active {
            COL_RIBBON_BG
        } else if resp.hovered() {
            Color32::from_rgb(35, 38, 44)
        } else {
            Color32::TRANSPARENT
        };
        let corner = CornerRadius {
            nw: 3,
            ne: 3,
            sw: 0,
            se: 0,
        };
        ui.painter().rect_filled(rect, corner, bg);
        if active {
            let border = Stroke::new(1.0, COL_RIBBON_BORDER);
            ui.painter()
                .line_segment([rect.left_top(), rect.right_top()], border);
            ui.painter()
                .line_segment([rect.left_top(), rect.left_bottom()], border);
            ui.painter()
                .line_segment([rect.right_top(), rect.right_bottom()], border);
            // Accent bar at top of active tab
            ui.painter().line_segment(
                [
                    Pos2::new(rect.left() + 1.0, rect.top() + 0.5),
                    Pos2::new(rect.right() - 1.0, rect.top() + 0.5),
                ],
                Stroke::new(2.0, COL_ACTIVE_STROKE),
            );
        }
        let text_col = if active {
            Color32::from_rgb(242, 245, 250)
        } else {
            Color32::from_rgb(190, 196, 206)
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.0),
            text_col,
        );
    }
    resp
}

fn show_home_tab_groups(
    ui: &mut egui::Ui,
    state: &mut AppState,
    busy: bool,
    action: &mut RibbonAction,
) {
    // 0. NEW (New CAD viewport tab)
    ribbon_group(ui, "New", |ui| {
        if ribbon_large_button_w(
            ui,
            RibbonIcon::NewCad,
            "CAD",
            44.0,
            false,
            true,
            "New CAD: open a new empty 3D CAD viewport tab with independent camera & layers",
        )
        .clicked()
        {
            action.new_cad_viewport = true;
        }
    });

    ribbon_divider(ui);

    // 1. SNAP
    show_snap_ribbon_group(ui, state);

    ribbon_divider(ui);

    // 2. GRAPHICS (Large Contour on left + compact icon+label columns, including merged Tools)
    ribbon_group(ui, "Graphics", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;

        if ribbon_large_button_w(
            ui,
            RibbonIcon::Contour,
            "Contour",
            48.0,
            state.contour_gen.open,
            true,
            "Contour: generate elevation contour lines from Surface or CAD Layer(s)",
        )
        .clicked()
        {
            action.open_contour_dialog = true;
        }

        // Col 1: XYZ Axis, Annot, Vertices
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::XyzAxis,
                "XYZ Axis",
                62.0,
                state.show_pivot_axis,
                true,
                "XYZ Axis (Shift+A): toggle XYZ triad | C: set 3D rotation pivot",
            ) {
                state.show_pivot_axis = !state.show_pivot_axis;
            }

            let ann_count = state.total_annotation_count();
            let ann_tip = if ann_count > 0 {
                format!("Annotations ({ann_count}): toggle DXF MTEXT, DIMENSION, MLEADER, ATTRIB")
            } else {
                "Annotations: toggle DXF MTEXT, DIMENSION, MLEADER, ATTRIB".to_string()
            };
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::Annotation,
                "Annot",
                62.0,
                state.show_annotations,
                true,
                &ann_tip,
            ) {
                state.show_annotations = !state.show_annotations;
            }

            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::Vertices,
                "Vertices",
                62.0,
                state.show_vertices,
                true,
                "Vertices (V): show vertices clearly on all visible elements",
            ) {
                state.toggle_vertices();
            }
        });

        // Col 2: Bg, VRAM
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let bg = state.project_settings.viewport_background;
            let bg_tip = format!(
                "Cycle Background Colour (Current: {})\nDefault -> Black -> White -> Blue",
                bg.label()
            );
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::CycleBackground,
                "Bg",
                52.0,
                false,
                true,
                &bg_tip,
            ) {
                state.cycle_viewport_background();
            }

            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::EvictVram,
                "VRAM",
                52.0,
                false,
                true,
                "Evict VRAM: release GPU buffers for hidden layers",
            ) {
                state.evict_hidden_vram();
            }
        });

        // Col 3: Navigate, Zoom (merged from Tools)
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let nav_active = state.interaction_mode == InteractionMode::Navigate;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::Navigate,
                "Navigate",
                62.0,
                nav_active,
                true,
                "Standard 3D Pan / Orbit / Zoom",
            ) {
                state.interaction_mode = InteractionMode::Navigate;
            }

            let zoom_active = state.interaction_mode == InteractionMode::ZoomWindow;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ZoomWindow,
                "Zoom",
                62.0,
                zoom_active,
                true,
                "Zoom Window (W): drag a rectangle in viewport to zoom",
            ) {
                state.zoom_window_start = None;
                state.interaction_mode = if zoom_active {
                    InteractionMode::Navigate
                } else {
                    InteractionMode::ZoomWindow
                };
            }
        });
    });

    ribbon_divider(ui);

    // 3. VIEW (Fit ▾, Top ▾, Projection, Views ▾)
    ribbon_group(ui, "View", |ui| {
        let has_selection = !state.active_tree_selection().is_empty();

        // Split button: Fit ▾
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if ribbon_split_top_button(
                ui,
                RibbonIcon::FitExtents,
                46.0,
                false,
                "Fit (F): zoom extents to all visible layers",
            )
            .clicked()
            {
                action.fit_extents = true;
            }
            ui.menu_button(RichText::new("Fit ▾").size(11.0), |ui| {
                const FIT_MENU_W: f32 = 152.0;
                ui.set_width(FIT_MENU_W);
                if menu_icon_row(ui, RibbonIcon::FitExtents, "Fit (F)", FIT_MENU_W, true) {
                    ui.close();
                    action.fit_extents = true;
                }
                if menu_icon_row(
                    ui,
                    RibbonIcon::ZoomWindow,
                    "Fit To Window (W)",
                    FIT_MENU_W,
                    true,
                ) {
                    ui.close();
                    state.zoom_window_start = None;
                    state.interaction_mode = InteractionMode::ZoomWindow;
                }
                if menu_icon_row(
                    ui,
                    RibbonIcon::FitSelected,
                    "Fit Selected",
                    FIT_MENU_W,
                    has_selection,
                ) {
                    ui.close();
                    action.fit_selected = true;
                }
            });
        });

        // Split button: Top ▾ (10 standard orientations)
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if ribbon_split_top_button(
                ui,
                RibbonIcon::Orientation(ViewOrientation::Top),
                46.0,
                false,
                "Top (T): perpendicular top-down plan view (North up, East right)",
            )
            .clicked()
            {
                action.set_orientation = Some(ViewOrientation::Top);
            }
            ui.menu_button(RichText::new("Top ▾").size(11.0), |ui| {
                const TOP_MENU_W: f32 = 96.0;
                ui.set_width(TOP_MENU_W);
                for orient in ViewOrientation::ORTHOGONAL {
                    if menu_icon_row(
                        ui,
                        RibbonIcon::Orientation(orient),
                        orient.label(),
                        TOP_MENU_W,
                        true,
                    ) {
                        ui.close();
                        action.set_orientation = Some(orient);
                    }
                }
                ui.separator();
                for orient in ViewOrientation::ISOMETRIC {
                    if menu_icon_row(
                        ui,
                        RibbonIcon::Orientation(orient),
                        orient.label(),
                        TOP_MENU_W,
                        true,
                    ) {
                        ui.close();
                        action.set_orientation = Some(orient);
                    }
                }
            });
        });

        // Projection toggle (Ortho / Persp)
        let is_ortho =
            state.project_settings.viewport_projection == ViewportProjection::Orthographic;
        let proj_label = if is_ortho { "Ortho" } else { "Persp" };
        let proj_tip = if is_ortho {
            "Projection: Orthographic (Parallel)\nClick to switch to Perspective (3D)"
        } else {
            "Projection: Perspective (3D)\nClick to switch to Orthographic (Parallel)"
        };
        if ribbon_large_button(
            ui,
            RibbonIcon::ProjectionMode,
            proj_label,
            is_ortho,
            true,
            proj_tip,
        )
        .clicked()
        {
            state.toggle_viewport_projection();
        }

        // Views / Bookmarks ▾
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let has_bookmarks = !state.project_settings.camera_bookmarks.is_empty();
            ribbon_split_top_icon(ui, RibbonIcon::Bookmark, 46.0, has_bookmarks);
            egui::containers::menu::MenuButton::new(RichText::new("Views ▾").size(11.0))
                .config(
                    egui::containers::menu::MenuConfig::new()
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                )
                .ui(ui, |ui| {
                    show_bookmarks_menu(ui, state, busy, action);
                });
        });
    });

    ribbon_divider(ui);

    // 5. SELECTION (Select Similar, Filter, Lasso ▾, Find Elements ▾, Hide ▾, Show ▾ + Lasso Settings Launcher)
    show_home_selection_ribbon_group(ui, state, busy);

    ribbon_divider(ui);

    // 6. DRAW (Line, Polygon + 12-tool scrollable gallery)
    show_home_draw_ribbon_group(ui, state, busy);

    ribbon_divider(ui);

    // 7. DATA
    ribbon_group(ui, "Data", |ui| {
        let has_cad = !state.boundaries.is_empty();
        let build_tip = if has_cad {
            "Build TIN Surface from selected (or first) CAD layer"
        } else {
            "Import a CAD layer first to build a TIN surface"
        };
        if ribbon_large_button(
            ui,
            RibbonIcon::BuildTin,
            "Build\nTIN",
            false,
            !busy && has_cad,
            build_tip,
        )
        .clicked()
        {
            action.open_build_tin = true;
        }
    });

    ribbon_divider(ui);

    // 8. SLICING
    ribbon_group(ui, "Slicing", |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let sec_line_active = state.interaction_mode == InteractionMode::DrawSectionLine;
            if flat_toggle_button(
                ui,
                "Section Line",
                sec_line_active,
                "Click 2 points in 3D viewport to slice a cross-section",
            ) {
                state.section.draft_points.clear();
                state.interaction_mode = InteractionMode::DrawSectionLine;
            }
            let sec_poly_active = state.interaction_mode == InteractionMode::DrawSectionPolyline;
            if flat_toggle_button(
                ui,
                "Section Polyline",
                sec_poly_active,
                "Click multiple points in 3D viewport for polyline section",
            ) {
                state.section.draft_points.clear();
                state.interaction_mode = InteractionMode::DrawSectionPolyline;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                if flat_small_button(ui, "2D Panel", true, "Open / focus Cross-Section 2D panel") {
                    action.focus_panel = Some(PanelTab::CrossSection);
                }
                if flat_small_button(ui, "Batch", true, "Open / focus Batch Section panel") {
                    action.focus_panel = Some(PanelTab::BatchSection);
                }
            });
        });
    });

    ribbon_divider(ui);

    // 7. EXPORT
    ribbon_group(ui, "Export", |ui| {
        let first_surface = state
            .surfaces
            .iter()
            .find(|s| s.visible)
            .or_else(|| state.surfaces.first())
            .map(|s| (s.id.clone(), s.name.clone()));
        let has_section = state.section.display.is_some();
        let has_batch = state
            .batch_section
            .results
            .as_ref()
            .is_some_and(|r| !r.items.is_empty());
        let has_cut_fill = state.volume.last_cut_fill.is_some();
        let has_sr = state.volume.last_multi_seam.is_some();
        let has_overdig = state.volume.last_overdig.is_some();

        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            flat_menu_button(ui, "home_export_dxf_menu", "Export DXF ▾", true, |ui| {
                const EXPORT_DXF_W: f32 = 240.0;
                ui.set_width(EXPORT_DXF_W);
                if let Some((sid, sname)) = first_surface.clone() {
                    if menu_text_row(ui, &format!("TIN 3DFACE ({sname})..."), EXPORT_DXF_W, !busy) {
                        ui.close();
                        action.export_tin_dxf = Some((sid.clone(), sname.clone()));
                    }
                    if menu_text_row(
                        ui,
                        &format!("Contours LWPOLYLINE ({sname})..."),
                        EXPORT_DXF_W,
                        !busy,
                    ) {
                        ui.close();
                        action.export_contours_2d_dxf = Some((sid.clone(), sname.clone()));
                    }
                    if menu_text_row(
                        ui,
                        &format!("Contours 3D POLYLINE ({sname})..."),
                        EXPORT_DXF_W,
                        !busy,
                    ) {
                        ui.close();
                        action.export_contours_3d_dxf = Some((sid, sname));
                    }
                } else {
                    ui.weak("Import a surface to export TIN / Contours");
                }
                ui.separator();
                if menu_text_row(
                    ui,
                    "Cross-Section 2D Sheet (DXF)...",
                    EXPORT_DXF_W,
                    !busy && has_section,
                ) {
                    ui.close();
                    action.export_section_2d_dxf = true;
                }
                if menu_text_row(
                    ui,
                    "Cross-Section 3D UTM (DXF)...",
                    EXPORT_DXF_W,
                    !busy && has_section,
                ) {
                    ui.close();
                    action.export_section_3d_dxf = true;
                }
                if menu_text_row(
                    ui,
                    "Batch Sections 2D Sheet (DXF)...",
                    EXPORT_DXF_W,
                    !busy && has_batch,
                ) {
                    ui.close();
                    action.export_batch_2d_dxf = true;
                }
                if menu_text_row(
                    ui,
                    "Batch Sections 3D UTM (DXF)...",
                    EXPORT_DXF_W,
                    !busy && has_batch,
                ) {
                    ui.close();
                    action.export_batch_3d_dxf = true;
                }
            });

            flat_menu_button(ui, "home_export_csv_menu", "Export CSV ▾", true, |ui| {
                const EXPORT_CSV_W: f32 = 240.0;
                ui.set_width(EXPORT_CSV_W);
                if menu_text_row(
                    ui,
                    "Cut/Fill Volume (CSV)...",
                    EXPORT_CSV_W,
                    !busy && has_cut_fill,
                ) {
                    ui.close();
                    action.export_cut_fill_csv = true;
                }
                if menu_text_row(
                    ui,
                    "Multi-Seam SR + Uncovered (CSV)...",
                    EXPORT_CSV_W,
                    !busy && has_sr,
                ) {
                    ui.close();
                    action.export_multi_seam_sr_csv = true;
                }
                if menu_text_row(
                    ui,
                    "Overdig / Underdig (CSV)...",
                    EXPORT_CSV_W,
                    !busy && has_overdig,
                ) {
                    ui.close();
                    action.export_overdig_csv = true;
                }
                if menu_text_row(
                    ui,
                    "Cross-Section Points (CSV)...",
                    EXPORT_CSV_W,
                    !busy && has_section,
                ) {
                    ui.close();
                    action.export_section_csv = true;
                }
                if menu_text_row(
                    ui,
                    "Batch Sections Points (CSV)...",
                    EXPORT_CSV_W,
                    !busy && has_batch,
                ) {
                    ui.close();
                    action.export_batch_csv = true;
                }
            });

            if flat_small_button(
                ui,
                "Export Havvr",
                true,
                "Open / focus Export to Havvr panel",
            ) {
                action.focus_panel = Some(PanelTab::ExportToHavvr);
            }
        });
    });

    ribbon_divider(ui);

    // 8. PANELS
    ribbon_group(ui, "Panels", |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.menu_button(RichText::new("Workspace ▾").size(11.0), |ui| {
                const WORKSPACE_W: f32 = 165.0;
                ui.set_width(WORKSPACE_W);
                for (panel, label) in [
                    (PanelTab::LayerTree, "Layer Tree"),
                    (PanelTab::ProjectExplorer, "Project Explorer"),
                    (PanelTab::CrossSection, "Cross-Section 2D"),
                    (PanelTab::Feedback, "Feedback"),
                    (PanelTab::BatchSection, "Batch Section"),
                    (PanelTab::VolumeSr, "Volume & SR"),
                    (PanelTab::ExportToHavvr, "Export to Havvr"),
                    (PanelTab::Diagnostics, "Diagnostics"),
                ] {
                    if menu_text_row(ui, label, WORKSPACE_W, true) {
                        ui.close();
                        action.focus_panel = Some(panel);
                    }
                }
                ui.separator();
                for (vp_id, vp_title) in state.open_cad_viewports() {
                    if menu_text_row(ui, &vp_title, WORKSPACE_W, true) {
                        ui.close();
                        action.focus_panel = Some(PanelTab::Viewport3D(vp_id));
                    }
                }
                if menu_text_row(ui, "+ New CAD Viewport", WORKSPACE_W, true) {
                    ui.close();
                    action.new_cad_viewport = true;
                }
            });
            if flat_small_button(ui, "Diagnostics", true, "Open / focus Diagnostics panel") {
                action.focus_panel = Some(PanelTab::Diagnostics);
            }
        });
    });
}

fn show_analyse_tab_groups(ui: &mut egui::Ui, state: &mut AppState, action: &mut RibbonAction) {
    // 1. MEASURE
    ribbon_group(ui, "Measure", |ui| {
        let p2p_active = state.interaction_mode == InteractionMode::Measure3D;
        if ribbon_large_button_w(
            ui,
            RibbonIcon::MeasureP2p,
            "Point-to-\nPoint",
            56.0,
            p2p_active,
            true,
            "Measure 3D Point-to-Point distance, bearing & grade (S: vertex, E: segment)",
        )
        .clicked()
        {
            state.interaction_mode = if p2p_active {
                InteractionMode::Navigate
            } else {
                InteractionMode::Measure3D
            };
            if state.interaction_mode == InteractionMode::Navigate {
                state.analyse.clear_hover();
            }
        }

        let poly_active = state.interaction_mode == InteractionMode::MeasurePolyline;
        if ribbon_large_button_w(
            ui,
            RibbonIcon::MeasurePolyline,
            "Polyline\n/ Area",
            56.0,
            poly_active,
            true,
            "Measure multi-point Polyline & Area (Enter: finish, Backspace: undo, Esc: cancel)",
        )
        .clicked()
        {
            state.interaction_mode = if poly_active {
                InteractionMode::Navigate
            } else {
                InteractionMode::MeasurePolyline
            };
            if state.interaction_mode == InteractionMode::Navigate {
                state.analyse.clear_hover();
            }
        }

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let closed = state.analyse.polyline_closed;
            if flat_icon_toggle_button(
                ui,
                RibbonIcon::ClosedLoop,
                "Closed",
                closed,
                "Close polyline automatically to compute plan area & perimeter",
            ) {
                state.set_analyse_polyline_closed(!closed);
            }
            let can_swap = state.measure_start.is_some() && state.measure_end.is_some();
            if flat_icon_small_button(
                ui,
                RibbonIcon::SwapPoints,
                "Swap P1/P2",
                can_swap,
                "Swap P1 and P2 and recompute Point-to-Point metrics",
            ) {
                state.swap_measure_p1_p2();
            }
            let has_any = state.measure_start.is_some()
                || state.measure_result.is_some()
                || state.analyse.has_any_points();
            if flat_icon_small_button(
                ui,
                RibbonIcon::ClearMeasure,
                "Clear",
                has_any,
                "Clear active Point-to-Point / Polyline measurement",
            ) {
                state.clear_measurement();
            }
        });
    });

    ribbon_divider(ui);

    // 2. CALCULATE
    ribbon_group(ui, "Calculate", |ui| {
        if ribbon_large_button(
            ui,
            RibbonIcon::VolumeSr,
            "Volume\n& SR",
            state.volume.setup_dialog_open,
            true,
            "Open Volume & Multi-Seam Stripping Ratio Setup window",
        )
        .clicked()
        {
            state.volume.setup_dialog_open = true;
            action.open_volume_setup = true;
            action.focus_panel = Some(PanelTab::VolumeSr);
        }
    });

    ribbon_divider(ui);

    // 3. PROFILE
    ribbon_group(ui, "Profile", |ui| {
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_sized(
                    [44.0, 20.0],
                    egui::Label::new(RichText::new("Surface").size(11.0).color(COL_CAPTION)),
                );
                let selected_label = match state.analyse.profile_surface_id.as_deref() {
                    Some(sel_id) => state
                        .surfaces
                        .iter()
                        .find(|s| s.id == sel_id)
                        .map_or_else(|| "Auto".to_string(), |s| s.name.clone()),
                    None => match state.analyse.resolved_profile_surface_name.as_deref() {
                        Some(name) => format!("Auto ({name})"),
                        None => "Auto".to_string(),
                    },
                };
                let mut next_selection = state.analyse.profile_surface_id.clone();
                let mut changed = false;
                ribbon_input_scope(ui, |ui| {
                    egui::ComboBox::from_id_salt("havex_analyse_profile_surface")
                        .width(138.0)
                        .selected_text(RichText::new(selected_label).size(11.0))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    next_selection.is_none(),
                                    "Auto (First Hit / Visible)",
                                )
                                .clicked()
                            {
                                next_selection = None;
                                changed = true;
                            }
                            for surf in &state.surfaces {
                                let is_sel = next_selection.as_deref() == Some(surf.id.as_str());
                                let label = if surf.is_cold() {
                                    format!("{} (Cold)", surf.name)
                                } else {
                                    surf.name.clone()
                                };
                                if ui.selectable_label(is_sel, label).clicked() {
                                    next_selection = Some(surf.id.clone());
                                    changed = true;
                                }
                            }
                        });
                });
                if changed {
                    state.set_analyse_profile_surface(next_selection);
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_sized(
                    [44.0, 20.0],
                    egui::Label::new(RichText::new("Grade").size(11.0).color(COL_CAPTION)),
                );
                let mut threshold = state.analyse.grade_threshold_percent;
                let drag = ribbon_input_scope(ui, |ui| {
                    ui.add_sized(
                        [68.0, 20.0],
                        egui::DragValue::new(&mut threshold)
                            .range(0.0..=crate::state::MAX_GRADE_THRESHOLD_PERCENT)
                            .speed(0.5)
                            .max_decimals(1)
                            .suffix(" %"),
                    )
                    .on_hover_text("Grade exceedance threshold (%) along reference surface profile")
                });
                if drag.changed() {
                    state.set_analyse_grade_threshold(threshold);
                }
            });
        });

        if ribbon_large_button_w(
            ui,
            RibbonIcon::AnalysePanel,
            "Analyse\nPanel",
            54.0,
            false,
            true,
            "Open / focus Analyse results panel",
        )
        .clicked()
        {
            action.focus_panel = Some(PanelTab::Analyse);
        }
    });

    ribbon_divider(ui);

    // 4. INFORMATION (Element Details [D] + Element Statistics)
    ribbon_group(ui, "Information", |ui| {
        let details_active = state.interaction_mode == InteractionMode::InspectElementDetails;
        if ribbon_large_button_w(
            ui,
            RibbonIcon::ElementDetails,
            "Element\nDetails",
            56.0,
            details_active,
            true,
            "Element Details (D): click any element in 3D viewport to inspect vertices & attributes",
        )
        .clicked()
        {
            state.interaction_mode = if details_active {
                InteractionMode::Navigate
            } else {
                InteractionMode::InspectElementDetails
            };
            if state.interaction_mode == InteractionMode::InspectElementDetails {
                state.status_message =
                    "Element Details active — click an element in Viewport 3D (Esc to exit)"
                        .to_string();
            }
        }

        let stats_active = state.interaction_mode == InteractionMode::InspectElementStatistics;
        if ribbon_large_button_w(
            ui,
            RibbonIcon::ElementStatistics,
            "Element\nStatistics",
            60.0,
            stats_active,
            true,
            "Element Statistics: click any element in 3D viewport to inspect min/max, lengths, polygon areas & duplicates",
        )
        .clicked()
        {
            state.interaction_mode = if stats_active {
                InteractionMode::Navigate
            } else {
                InteractionMode::InspectElementStatistics
            };
            if state.interaction_mode == InteractionMode::InspectElementStatistics {
                state.status_message =
                    "Element Statistics active — click an element in Viewport 3D (Esc to exit)"
                        .to_string();
            }
        }
    });
}

fn show_snap_ribbon_group(ui: &mut egui::Ui, state: &mut AppState) {
    ribbon_group(ui, "Snap", |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if flat_icon_toggle_button(
                ui,
                RibbonIcon::SnapSurface,
                "Surface",
                state.analyse.snap_surface,
                "Snap left-click to visible TIN surfaces (default ON)",
            ) {
                state.analyse.snap_surface = !state.analyse.snap_surface;
                state.analyse.clear_hover();
            }
            if flat_icon_toggle_button(
                ui,
                RibbonIcon::SnapVertex,
                "Vertex",
                state.analyse.snap_vertex,
                "Snap left-click to nearest vertex (hotkey S always forces Vertex)",
            ) {
                state.analyse.snap_vertex = !state.analyse.snap_vertex;
                state.analyse.clear_hover();
            }
            if flat_icon_toggle_button(
                ui,
                RibbonIcon::SnapSegment,
                "Segment",
                state.analyse.snap_segment,
                "Snap left-click to nearest segment with interpolated Z (hotkey E always forces Segment)",
            ) {
                state.analyse.snap_segment = !state.analyse.snap_segment;
                state.analyse.clear_hover();
            }
        });

        ui.vertical(|ui| {
            ui.add_space(9.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new("Radius").size(11.0).color(COL_CAPTION));
            let mut radius = state.analyse.snap_radius_px;
            let drag = ribbon_input_scope(ui, |ui| {
                ui.add_sized(
                    [62.0, 20.0],
                    egui::DragValue::new(&mut radius)
                        .range(crate::state::MIN_SNAP_RADIUS_PX..=crate::state::MAX_SNAP_RADIUS_PX)
                        .speed(0.5)
                        .max_decimals(1)
                        .suffix(" px"),
                )
                .on_hover_text("Screen-space snap search radius in pixels")
            });
            if drag.changed() {
                state.analyse.snap_radius_px = radius.clamp(
                    crate::state::MIN_SNAP_RADIUS_PX,
                    crate::state::MAX_SNAP_RADIUS_PX,
                );
                state.analyse.clear_hover();
            }
        });
    });
}

fn show_edit_tab_groups(ui: &mut egui::Ui, state: &mut AppState, busy: bool) {
    let eligible = state.eligible_edit_layers();
    if state
        .edit
        .selected_target_layer_id
        .as_ref()
        .is_none_or(|id| !eligible.iter().any(|(eid, _)| eid == id))
    {
        state.edit.selected_target_layer_id = eligible.first().map(|(id, _)| id.clone());
    }

    let session_active = state.is_edit_session_active();
    let edit_allowed_here = state.is_edit_allowed_in_active_viewport();
    let active_layer_dirty = state
        .active_edit_layer_id()
        .is_some_and(|id| state.is_layer_edit_dirty(id));
    let can_undo = state.edit_can_undo() && edit_allowed_here;
    let can_redo = state.edit_can_redo() && edit_allowed_here;
    let tools_enabled = !busy && session_active && edit_allowed_here;

    // 1. SNAP (identical to Home)
    show_snap_ribbon_group(ui, state);

    ribbon_divider(ui);

    // 2. SESSION (Layer ComboBox + 6 compact icon buttons: Start, Stop, Save, Discard, Undo, Redo)
    ribbon_group(ui, "Session", |ui| {
        ui.vertical(|ui| {
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            let selected_label = if let Some(active_name) = state.active_edit_layer_name() {
                if active_layer_dirty {
                    format!("{active_name} *")
                } else {
                    active_name.to_string()
                }
            } else if let Some(ref sel_id) = state.edit.selected_target_layer_id {
                eligible
                    .iter()
                    .find(|(id, _)| id == sel_id)
                    .map(|(_, lbl)| lbl.clone())
                    .unwrap_or_else(|| "(No Hot .hvxgrp)".to_string())
            } else {
                "(No Hot .hvxgrp)".to_string()
            };

            ui.add_enabled_ui(!busy && !session_active && !eligible.is_empty(), |ui| {
                ribbon_input_scope(ui, |ui| {
                    egui::ComboBox::from_id_salt("havex_edit_target_layer")
                        .width(126.0)
                        .selected_text(RichText::new(selected_label).size(11.0))
                        .show_ui(ui, |ui| {
                            for (id, label) in &eligible {
                                ui.selectable_value(
                                    &mut state.edit.selected_target_layer_id,
                                    Some(id.clone()),
                                    label,
                                );
                            }
                        });
                });
            });

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let can_start =
                    !busy && !session_active && state.edit.selected_target_layer_id.is_some();
                if ribbon_compact_icon_button_sized(
                    ui,
                    RibbonIcon::SessionStart,
                    EguiVec2::splat(20.0),
                    false,
                    can_start,
                    "Start Edit: start an edit session on the selected Hot .hvxgrp CAD layer",
                ) {
                    if let Some(target_id) = state.edit.selected_target_layer_id.clone() {
                        if let Err(err) = state.start_edit_session(&target_id) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                }
                if ribbon_compact_icon_button_sized(
                    ui,
                    RibbonIcon::SessionStop,
                    EguiVec2::splat(20.0),
                    false,
                    tools_enabled,
                    "Stop Edit: end the active edit session (prompts Save/Discard/Cancel if dirty)",
                ) {
                    state.request_stop_edit_session();
                }
                let save_tip = if active_layer_dirty {
                    "Save Edits (* unsaved changes): write active edit layer to its .hvxgrp container"
                } else {
                    "Save Edits: write active edit layer to its .hvxgrp container without ending the session"
                };
                if ribbon_compact_icon_button_sized(
                    ui,
                    RibbonIcon::SessionSave,
                    EguiVec2::splat(20.0),
                    active_layer_dirty,
                    tools_enabled && active_layer_dirty,
                    save_tip,
                ) {
                    if let Err(err) = state.save_active_edit_layer() {
                        state.last_error = Some(err.to_string());
                    }
                }
                if ribbon_compact_icon_button_sized(
                    ui,
                    RibbonIcon::SessionDiscard,
                    EguiVec2::splat(20.0),
                    false,
                    tools_enabled && active_layer_dirty,
                    "Discard Edits: revert in-memory edits to the last saved point (preserves redo steps)",
                ) {
                    if let Err(err) = state.discard_active_edit_layer() {
                        state.last_error = Some(err.to_string());
                    }
                }
                if ribbon_compact_icon_button_sized(
                    ui,
                    RibbonIcon::EditUndo,
                    EguiVec2::splat(20.0),
                    false,
                    tools_enabled && can_undo,
                    "Undo (Ctrl+Z): undo last edit changeset in active edit session",
                ) {
                    if let Err(err) = state.edit_undo() {
                        state.last_error = Some(err.to_string());
                    }
                }
                if ribbon_compact_icon_button_sized(
                    ui,
                    RibbonIcon::EditRedo,
                    EguiVec2::splat(20.0),
                    false,
                    tools_enabled && can_redo,
                    "Redo (Ctrl+Y): redo next edit changeset in active edit session",
                ) {
                    if let Err(err) = state.edit_redo() {
                        state.last_error = Some(err.to_string());
                    }
                }
            });
        });
    });

    ribbon_divider(ui);

    // 3. STYLE (compact icon+▾ dropdowns for Colour, Fill, Line Style, Weight, Marker, Reset + Settings)
    show_edit_style_ribbon_group(ui, state, busy);

    ribbon_divider(ui);

    // 4. CONVERT (To Polygons / To Lines / To Points split button)
    ribbon_group(ui, "Convert", |ui| {
        let primary_tool = if state.edit.last_convert_tool.is_convert_tool() {
            state.edit.last_convert_tool
        } else {
            EditTool::ConvertToPolygons
        };
        let (primary_icon, primary_label, primary_tip) = match primary_tool {
            EditTool::ConvertToLines => (
                RibbonIcon::ConvertToLines,
                "Lines ▾",
                "Convert To Lines: convert polygons or selected points (ordered by distribution) to open lines",
            ),
            EditTool::ConvertToPoints => (
                RibbonIcon::ConvertToPoints,
                "Points ▾",
                "Convert To Points: convert lines and polygons into vertex points",
            ),
            _ => (
                RibbonIcon::ConvertToPolygons,
                "Poly ▾",
                "Convert To Polygons: convert lines or selected points (ordered by distribution) to closed polygons",
            ),
        };
        let convert_active = session_active && state.edit.active_tool.is_convert_tool();

        ui.add_enabled_ui(tools_enabled, |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if ribbon_split_top_button(ui, primary_icon, 48.0, convert_active, primary_tip)
                    .clicked()
                {
                    if convert_active && state.edit.active_tool == primary_tool {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(primary_tool) {
                        state.last_error = Some(err.to_string());
                    }
                }
                ui.menu_button(RichText::new(primary_label).size(10.5), |ui| {
                    const CONVERT_MENU_W: f32 = 136.0;
                    ui.set_width(CONVERT_MENU_W);
                    if menu_icon_row(
                        ui,
                        RibbonIcon::ConvertToPolygons,
                        "To Polygons",
                        CONVERT_MENU_W,
                        true,
                    ) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ConvertToPolygons) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_icon_row(
                        ui,
                        RibbonIcon::ConvertToLines,
                        "To Lines",
                        CONVERT_MENU_W,
                        true,
                    ) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ConvertToLines) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_icon_row(
                        ui,
                        RibbonIcon::ConvertToPoints,
                        "To Points",
                        CONVERT_MENU_W,
                        true,
                    ) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ConvertToPoints) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                });
            });
        });
    });

    ribbon_divider(ui);

    // 5. ELEMENTS (5 compact 3-row icon+short-label columns, Minescape style)
    ribbon_group(ui, "Elements", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;

        // Col 1: Del, Props, Copy ▾
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let has_selection = !state.element_inspect.selected_elements.is_empty();
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemDelete,
                "Del",
                54.0,
                false,
                tools_enabled && has_selection,
                "Delete (Del): delete selected elements belonging to the active edit layer",
            ) {
                if let Err(err) = state.edit_delete_selected() {
                    state.last_error = Some(err.to_string());
                }
            }
            let props_active = session_active && state.edit.properties_window_open;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemProperties,
                "Props",
                54.0,
                props_active,
                tools_enabled,
                "Properties: edit closed flag, string ID, color, linetype, or text attributes",
            ) {
                if props_active {
                    state.close_edit_properties();
                } else if let Err(err) = state.open_edit_properties() {
                    state.last_error = Some(err.to_string());
                }
            }
            let copy_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::Copy
                        | EditTool::CopyDuplicate
                        | EditTool::CopyCircular
                        | EditTool::CopyParallel
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_elem_copy_menu",
                RibbonIcon::ElemCopy,
                "Copy",
                54.0,
                copy_active,
                tools_enabled,
                "Copy: Copy (with move), Duplicate (in place), Circular, or Parallel copy selected elements",
                |ui| {
                    const COPY_MENU_W: f32 = 132.0;
                    ui.set_width(COPY_MENU_W);
                    if menu_text_row(ui, "Copy", COPY_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::Copy) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Duplicate", COPY_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::CopyDuplicate) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Circular", COPY_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::CopyCircular) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Parallel", COPY_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::CopyParallel) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
        });

        // Col 2: Move, Rotate, Scale
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let move_active = session_active && state.edit.active_tool == EditTool::Move;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemMove,
                "Move",
                54.0,
                move_active,
                tools_enabled,
                "Move: move selected elements by 2 pick points or ΔE/ΔN/ΔZ",
            ) {
                if move_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Move) {
                    state.last_error = Some(err.to_string());
                }
            }
            let rotate_active = session_active && state.edit.active_tool == EditTool::Rotate;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemRotate,
                "Rotate",
                54.0,
                rotate_active,
                tools_enabled,
                "Rotate: rotate selected elements in XY around base point (Z unchanged)",
            ) {
                if rotate_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Rotate) {
                    state.last_error = Some(err.to_string());
                }
            }
            let scale_active = session_active && state.edit.active_tool == EditTool::Scale;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemScale,
                "Scale",
                54.0,
                scale_active,
                tools_enabled,
                "Scale: scale selected elements around base point (XY factor + optional Z factor)",
            ) {
                if scale_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Scale) {
                    state.last_error = Some(err.to_string());
                }
            }
        });

        // Col 3: Continue, Connect, Extend
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let continue_active = session_active && state.edit.active_tool == EditTool::Continue;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemContinue,
                "Continue",
                60.0,
                continue_active,
                tools_enabled,
                "Continue: extend open string from nearest end, or create new string/point",
            ) {
                if continue_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Continue) {
                    state.last_error = Some(err.to_string());
                }
            }
            let connect_active = session_active && state.edit.active_tool == EditTool::Connect;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemConnect,
                "Connect",
                60.0,
                connect_active,
                tools_enabled,
                "Connect: join 2 selected open strings into 1 string (second entity deleted)",
            ) {
                if connect_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Connect) {
                    state.last_error = Some(err.to_string());
                }
            }
            let extend_active =
                session_active && state.edit.active_tool == EditTool::ExtendElement;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemExtend,
                "Extend",
                60.0,
                extend_active,
                tools_enabled,
                "Extend: extend line along segment azimuth/grade, or expand polygon from last vertex",
            ) {
                if extend_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::ExtendElement) {
                    state.last_error = Some(err.to_string());
                }
            }
        });

        // Col 4: Break ▾, Subdiv, Offset
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let break_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::BreakAtPoint
                        | EditTool::BreakBetweenPoints
                        | EditTool::BreakExplodeVertexGroup
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_elem_break_menu",
                RibbonIcon::ElemBreak,
                "Break",
                58.0,
                break_active,
                tools_enabled,
                "Break: At Point, Between Points, or Explode Vertex Group",
                |ui| {
                    const BREAK_MENU_W: f32 = 168.0;
                    ui.set_width(BREAK_MENU_W);
                    if menu_text_row(ui, "At Point", BREAK_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::BreakAtPoint) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Between Points", BREAK_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::BreakBetweenPoints) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Explode Vertex Group", BREAK_MENU_W, true) {
                        ui.close();
                        if let Err(err) =
                            state.activate_edit_tool(EditTool::BreakExplodeVertexGroup)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
            let subdivide_active = session_active && state.edit.active_tool == EditTool::Subdivide;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemSubdivide,
                "Subdiv",
                58.0,
                subdivide_active,
                tools_enabled,
                "Subdivide: insert vertices along string segments by max length L or N segments",
            ) {
                if subdivide_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Subdivide) {
                    state.last_error = Some(err.to_string());
                }
            }
            let offset_active = session_active && state.edit.active_tool == EditTool::Offset;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemOffset,
                "Offset",
                58.0,
                offset_active,
                tools_enabled,
                "Offset: offset open or closed strings horizontally by distance d and optional Δz",
            ) {
                if offset_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Offset) {
                    state.last_error = Some(err.to_string());
                }
            }
        });

        // Col 5: Drape, Project ▾
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let drape_active = session_active && state.edit.active_tool == EditTool::Drape;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::ElemDrape,
                "Drape",
                60.0,
                drape_active,
                tools_enabled,
                "Drape: drape strings and points onto a reference TIN surface",
            ) {
                if drape_active {
                    state.cancel_active_edit_tool();
                } else if let Err(err) = state.activate_edit_tool(EditTool::Drape) {
                    state.last_error = Some(err.to_string());
                }
            }
            let project_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::ProjectToRl | EditTool::ProjectByHeight | EditTool::ProjectToSurface
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_elem_project_menu",
                RibbonIcon::ElemProject,
                "Project",
                60.0,
                project_active,
                tools_enabled,
                "Project: To RL, By Height, or To Surface",
                |ui| {
                    const PROJECT_MENU_W: f32 = 136.0;
                    ui.set_width(PROJECT_MENU_W);
                    if menu_text_row(ui, "To RL", PROJECT_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ProjectToRl) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "By Height", PROJECT_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ProjectByHeight) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "To Surface", PROJECT_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ProjectToSurface) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
        });
    });

    ribbon_divider(ui);

    // 6. POINTS (Minescape-style: Large Edit Z ▾ + 2 compact icon+short-label columns)
    ribbon_group(ui, "Points", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let edit_z_active = session_active
            && matches!(
                state.edit.active_tool,
                EditTool::PointsEditZ | EditTool::PointsUpdateSelectVertices
            );
        ribbon_large_icon_menu(
            ui,
            "edit_points_edit_z_menu",
            RibbonIcon::PointsEditZ,
            "Edit Z",
            40.0,
            edit_z_active,
            tools_enabled,
            "Edit Z: edit vertex elevation or update selected vertices",
            |ui| {
                const EDIT_Z_MENU_W: f32 = 164.0;
                ui.set_width(EDIT_Z_MENU_W);
                if menu_text_row(ui, "Edit Z", EDIT_Z_MENU_W, true) {
                    ui.close();
                    if let Err(err) = state.activate_points_tool(EditTool::PointsEditZ) {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Update Select Vertices", EDIT_Z_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_points_tool(EditTool::PointsUpdateSelectVertices)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
            },
        );

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let insert_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::PointsInsert | EditTool::PointsInsertAll
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_points_insert_menu",
                RibbonIcon::PointsInsert,
                "Insert",
                56.0,
                insert_active,
                tools_enabled,
                "Insert Point(s): Insert or Insert All",
                |ui| {
                    const INSERT_MENU_W: f32 = 136.0;
                    ui.set_width(INSERT_MENU_W);
                    if menu_text_row(ui, "Insert", INSERT_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_points_tool(EditTool::PointsInsert) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Insert All", INSERT_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_points_tool(EditTool::PointsInsertAll) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
            let del_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::PointsDelete
                        | EditTool::PointsDeleteRange
                        | EditTool::PointsDeleteByNumber
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_points_delete_menu",
                RibbonIcon::PointsDelete,
                "Delete",
                56.0,
                del_active,
                tools_enabled,
                "Delete Point(s): Delete, Delete Range, or Delete By Number",
                |ui| {
                    const DELETE_MENU_W: f32 = 152.0;
                    ui.set_width(DELETE_MENU_W);
                    if menu_text_row(ui, "Delete", DELETE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_points_tool(EditTool::PointsDelete) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Delete Range", DELETE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_points_tool(EditTool::PointsDeleteRange) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Delete By Number", DELETE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_points_tool(EditTool::PointsDeleteByNumber)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
            let move_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::PointsMove | EditTool::PointsMoveAll
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_points_move_menu",
                RibbonIcon::PointsMove,
                "Move",
                56.0,
                move_active,
                tools_enabled,
                "Move Point(s): Move or Move All",
                |ui| {
                    const MOVE_MENU_W: f32 = 132.0;
                    ui.set_width(MOVE_MENU_W);
                    if menu_text_row(ui, "Move", MOVE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_points_tool(EditTool::PointsMove) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Move All", MOVE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_points_tool(EditTool::PointsMoveAll) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::PointsReverse,
                "Reverse",
                56.0,
                session_active && state.edit.active_tool == EditTool::PointsReverse,
                tools_enabled,
                "Reverse: reverse vertex order of selected polyline(s) (or click a polyline)",
            ) {
                if let Err(err) = state.activate_points_tool(EditTool::PointsReverse) {
                    state.last_error = Some(err.to_string());
                }
            }
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::PointsReorder,
                "Reorder",
                56.0,
                session_active && state.edit.active_tool == EditTool::PointsReorder,
                tools_enabled,
                "Reorder: reorder start vertex and direction of a polyline (> 2 vertices)",
            ) {
                if let Err(err) = state.activate_points_tool(EditTool::PointsReorder) {
                    state.last_error = Some(err.to_string());
                }
            }
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::PointsFilter,
                "Filter",
                56.0,
                session_active && state.edit.active_tool == EditTool::PointsFilter,
                tools_enabled,
                "Filter Vertices: open Filter Vertices window to simplify vertices by tolerance",
            ) {
                if let Err(err) = state.activate_points_tool(EditTool::PointsFilter) {
                    state.last_error = Some(err.to_string());
                }
            }
        });
    });

    ribbon_divider(ui);

    // 7. SEGMENTS (2 compact 3-row icon+short-label columns)
    ribbon_group(ui, "Segments", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let seg_del_active =
                session_active && state.edit.active_tool == EditTool::SegmentsDelete;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::SegDelete,
                "Delete",
                56.0,
                seg_del_active,
                tools_enabled,
                "Delete Segment: delete clicked segment (polygon opens; open string splits into 2)",
            ) {
                if seg_del_active {
                    state.cancel_segments_tool();
                } else if let Err(err) = state.activate_segments_tool(EditTool::SegmentsDelete) {
                    state.last_error = Some(err.to_string());
                }
            }
            let seg_move_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::SegmentsMove
                        | EditTool::SegmentsMoveCentre
                        | EditTool::SegmentsMoveFixed
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_seg_move_menu",
                RibbonIcon::SegMove,
                "Move",
                56.0,
                seg_move_active,
                tools_enabled,
                "Move Segment: Move, Move Centre, or Move Fixed",
                |ui| {
                    const SEG_MOVE_MENU_W: f32 = 136.0;
                    ui.set_width(SEG_MOVE_MENU_W);
                    if menu_text_row(ui, "Move", SEG_MOVE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_segments_tool(EditTool::SegmentsMove) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Move Centre", SEG_MOVE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_segments_tool(EditTool::SegmentsMoveCentre)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Move Fixed", SEG_MOVE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_segments_tool(EditTool::SegmentsMoveFixed)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
            let seg_intersect_active =
                session_active && state.edit.active_tool == EditTool::SegmentsIntersectTrim;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::SegIntersectTrim,
                "Trim",
                56.0,
                seg_intersect_active,
                tools_enabled,
                "Intersect & Trim: intersect two segments and trim kept sides (Space toggles Z1/Z2)",
            ) {
                if seg_intersect_active {
                    state.cancel_segments_tool();
                } else if let Err(err) =
                    state.activate_segments_tool(EditTool::SegmentsIntersectTrim)
                {
                    state.last_error = Some(err.to_string());
                }
            }
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let seg_grade_active = session_active
                && matches!(
                    state.edit.active_tool,
                    EditTool::SegmentsGrade | EditTool::SegmentsUniformGrade
                );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_seg_grade_menu",
                RibbonIcon::SegGrade,
                "Grade",
                58.0,
                seg_grade_active,
                tools_enabled,
                "Grade: apply constant grade (%, 1:n, Deg) or uniform grade along segment range",
                |ui| {
                    const SEG_GRADE_MENU_W: f32 = 136.0;
                    ui.set_width(SEG_GRADE_MENU_W);
                    if menu_text_row(ui, "Grade", SEG_GRADE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_segments_tool(EditTool::SegmentsGrade) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Uniform Grade", SEG_GRADE_MENU_W, true) {
                        ui.close();
                        if let Err(err) =
                            state.activate_segments_tool(EditTool::SegmentsUniformGrade)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
            let seg_rot_active =
                session_active && state.edit.active_tool == EditTool::SegmentsRotate;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::SegRotate,
                "Rotate",
                58.0,
                seg_rot_active,
                tools_enabled,
                "Rotate Segment: rotate segment around custom pivot or midpoint (Enter)",
            ) {
                if seg_rot_active {
                    state.cancel_segments_tool();
                } else if let Err(err) = state.activate_segments_tool(EditTool::SegmentsRotate) {
                    state.last_error = Some(err.to_string());
                }
            }
            let connect_on = state.edit.segments_tool.connect_intersected_segments;
            let connect_tip = if connect_on {
                "Connect Intersected Segments (ON): auto-merge 2 intersected open strings into 1"
            } else {
                "Connect Intersected Segments (OFF): click to auto-merge 2 intersected open strings"
            };
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::SegConnectToggle,
                "Connect",
                58.0,
                connect_on,
                tools_enabled,
                connect_tip,
            ) {
                state.edit.segments_tool.connect_intersected_segments = !connect_on;
            }
        });
    });

    ribbon_divider(ui);

    // 8. POLYGONS (2 compact 3-row icon+short-label columns + compact 3D/Del toggles)
    ribbon_group(ui, "Polygons", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let split_active =
                session_active && state.edit.active_tool == EditTool::PolygonsSplit;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::PolySplit,
                "Split",
                62.0,
                split_active,
                tools_enabled,
                "Polygon Split: split a closed polygon in the active layer using any visible line or polygon",
            ) {
                if split_active {
                    state.cancel_polygons_tool();
                } else if let Err(err) = state.activate_polygons_tool(EditTool::PolygonsSplit) {
                    state.last_error = Some(err.to_string());
                }
            }
            let bounding_active =
                session_active && state.edit.active_tool == EditTool::PolygonsBounding;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::PolyBounding,
                "Bound",
                62.0,
                bounding_active,
                tools_enabled,
                "Bounding: build the tightest closed polygon enclosing a clicked seed point",
            ) {
                if bounding_active {
                    state.cancel_polygons_tool();
                } else if let Err(err) = state.activate_polygons_tool(EditTool::PolygonsBounding) {
                    state.last_error = Some(err.to_string());
                }
            }
            let intersect_active =
                session_active && state.edit.active_tool == EditTool::PolygonsIntersect;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::PolyIntersect,
                "Intersect",
                62.0,
                intersect_active,
                tools_enabled,
                "Intersect: create polygon(s) from the 2D/2.5D overlap of two closed polygons",
            ) {
                if intersect_active {
                    state.cancel_polygons_tool();
                } else if let Err(err) = state.activate_polygons_tool(EditTool::PolygonsIntersect) {
                    state.last_error = Some(err.to_string());
                }
            }
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let exclude_active =
                session_active && state.edit.active_tool == EditTool::PolygonsExclude;
            if ribbon_compact_icon_label_button(
                ui,
                RibbonIcon::PolyExclude,
                "Exclude",
                62.0,
                exclude_active,
                tools_enabled,
                "Exclude: subtract a second closed polygon from the first closed polygon",
            ) {
                if exclude_active {
                    state.cancel_polygons_tool();
                } else if let Err(err) = state.activate_polygons_tool(EditTool::PolygonsExclude) {
                    state.last_error = Some(err.to_string());
                }
            }
            let merge_active = session_active && state.edit.active_tool == EditTool::PolygonsMerge;
            ribbon_compact_icon_label_menu(
                ui,
                "edit_poly_merge_menu",
                RibbonIcon::PolyMerge,
                "Merge",
                62.0,
                merge_active,
                tools_enabled,
                "Merge: merge two picked closed polygons or all selected closed polygons",
                |ui| {
                    const MERGE_MENU_W: f32 = 152.0;
                    ui.set_width(MERGE_MENU_W);
                    if menu_text_row(ui, "Merge", MERGE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_polygons_tool(EditTool::PolygonsMerge) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "Merge All Selected", MERGE_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.execute_polygons_merge_all_selected() {
                            state.last_error = Some(err.to_string());
                        }
                    }
                },
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let use_3d = state.edit.polygons_tool.use_3d_polygon_drawing;
                let tip_3d = if use_3d {
                    "Use 3D Polygon Drawing (ON): preserve 3D elevations in polygon drawing & booleans"
                } else {
                    "Use 3D Polygon Drawing (OFF): flatten to 2D plane Z in polygon drawing & booleans"
                };
                if ribbon_compact_icon_button_sized(
                    ui,
                    RibbonIcon::Poly3dToggle,
                    EguiVec2::new(24.0, RIBBON_ROW_H),
                    use_3d,
                    !busy,
                    tip_3d,
                ) {
                    state.edit.polygons_tool.use_3d_polygon_drawing = !use_3d;
                }
                let del_orig = state.edit.polygons_tool.delete_original_polygons;
                let tip_del = if del_orig {
                    "Delete Original Polygons (ON): delete input polygons when polygon operations succeed"
                } else {
                    "Delete Original Polygons (OFF): keep input polygons when polygon operations succeed"
                };
                if ribbon_compact_icon_label_button(
                    ui,
                    RibbonIcon::PolyDeleteOrigToggle,
                    "Del",
                    36.0,
                    del_orig,
                    tools_enabled,
                    tip_del,
                ) {
                    state.edit.polygons_tool.delete_original_polygons = !del_orig;
                }
            });
        });
    });

    ribbon_divider(ui);

    // 9. UTILITIES (4 Minescape-style tall icon+label dropdowns: Repair, Smooth, Clip, Boundary)
    ribbon_group(ui, "Utilities", |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;

        let repair_active = session_active
            && matches!(
                state.edit.active_tool,
                EditTool::UtilitiesRepairDuplicates
                    | EditTool::UtilitiesRepairSelfIntersections
                    | EditTool::UtilitiesRepairEmbayed
                    | EditTool::UtilitiesRepairSpikes
            );
        ribbon_large_icon_menu(
            ui,
            "edit_util_repair_menu",
            RibbonIcon::UtilRepair,
            "Repair",
            42.0,
            repair_active,
            tools_enabled,
            "Repair Data: duplicates, self-intersections, embayed sections, spikes",
            |ui| {
                const REPAIR_MENU_W: f32 = 188.0;
                ui.set_width(REPAIR_MENU_W);
                if menu_text_row(ui, "Remove Duplicate Points", REPAIR_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesRepairDuplicates)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Remove Self-Intersections", REPAIR_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesRepairSelfIntersections)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Remove Embayed Sections", REPAIR_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesRepairEmbayed)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Remove Spikes", REPAIR_MENU_W, true) {
                    ui.close();
                    if let Err(err) = state.activate_utilities_tool(EditTool::UtilitiesRepairSpikes)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
            },
        );

        let smooth_active = session_active
            && matches!(
                state.edit.active_tool,
                EditTool::UtilitiesSmoothString
                    | EditTool::UtilitiesSmoothApproximation
                    | EditTool::UtilitiesSmoothBezier
            );
        ribbon_large_icon_menu(
            ui,
            "edit_util_smooth_menu",
            RibbonIcon::UtilSmooth,
            "Smooth",
            44.0,
            smooth_active,
            tools_enabled,
            "Smooth String: Smooth String (Ctrl+O), Approximation, Bezier",
            |ui| {
                const SMOOTH_MENU_W: f32 = 176.0;
                ui.set_width(SMOOTH_MENU_W);
                if menu_text_row_tip(
                    ui,
                    "Smooth String",
                    SMOOTH_MENU_W,
                    true,
                    "Smooth selected polyline(s) using default interpolation (Ctrl+O)",
                ) {
                    ui.close();
                    if let Err(err) = state.activate_utilities_tool(EditTool::UtilitiesSmoothString)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row_tip(
                    ui,
                    "Smooth Approximation",
                    SMOOTH_MENU_W,
                    true,
                    "Resample polyline(s) smoothly by Sampling Factor",
                ) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesSmoothApproximation)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row_tip(
                    ui,
                    "Smooth Line Bezier",
                    SMOOTH_MENU_W,
                    true,
                    "Cubic Bezier curve passing through all original vertices (cap 4,093)",
                ) {
                    ui.close();
                    if let Err(err) = state.activate_utilities_tool(EditTool::UtilitiesSmoothBezier)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
            },
        );

        let clip_active = session_active
            && matches!(
                state.edit.active_tool,
                EditTool::UtilitiesClipToPolygon
                    | EditTool::UtilitiesClipSelectionSet
                    | EditTool::UtilitiesClipFenceElements
            );
        ribbon_large_icon_menu(
            ui,
            "edit_util_clip_menu",
            RibbonIcon::UtilClip,
            "Clip",
            38.0,
            clip_active,
            tools_enabled,
            "Clip to Polygon: clip active-layer elements against a visible boundary polygon",
            |ui| {
                const CLIP_MENU_W: f32 = 172.0;
                ui.set_width(CLIP_MENU_W);
                if menu_text_row(ui, "Clip to Polygon", CLIP_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesClipToPolygon)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Clip Selection Set", CLIP_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesClipSelectionSet)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Clip Fence Elements", CLIP_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesClipFenceElements)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
            },
        );

        let bnd_active = session_active
            && matches!(
                state.edit.active_tool,
                EditTool::UtilitiesSetToBoundary
                    | EditTool::Extend
                    | EditTool::UtilitiesTrimToBoundary
                    | EditTool::UtilitiesExtendToBoundary
            );
        ribbon_large_icon_menu(
            ui,
            "edit_util_boundary_menu",
            RibbonIcon::UtilBoundary,
            "Bound",
            42.0,
            bnd_active,
            tools_enabled,
            "Set to Boundary: trim or extend active-layer open strings to a visible boundary",
            |ui| {
                const SET_BND_MENU_W: f32 = 168.0;
                ui.set_width(SET_BND_MENU_W);
                if menu_text_row(ui, "Set to Boundary", SET_BND_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesSetToBoundary)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row_tip(
                    ui,
                    "Extend to Element",
                    SET_BND_MENU_W,
                    true,
                    "Extend open string end segment to intersect a boundary polyline (Z follows grade)",
                ) {
                    ui.close();
                    if let Err(err) = state.activate_edit_tool(EditTool::Extend) {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Trim to Boundary", SET_BND_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesTrimToBoundary)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
                if menu_text_row(ui, "Extend to Boundary", SET_BND_MENU_W, true) {
                    ui.close();
                    if let Err(err) =
                        state.activate_utilities_tool(EditTool::UtilitiesExtendToBoundary)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
            },
        );
    });
}

/// Resolve the CAD layer ID to open in Build TIN (prefers currently selected CAD layer or group).
pub fn resolve_build_tin_cad_layer_id(state: &AppState) -> Option<String> {
    if let Some(SelectedTreeItem::CadLayer(id)) = state.selected_tree_item.as_ref() {
        return Some(id.clone());
    }
    if let Some(SelectedTreeItem::CadFile(group_name)) = state.selected_tree_item.as_ref() {
        if let Some((_, indices)) = state
            .ordered_cad_groups()
            .into_iter()
            .find(|(g, _)| g == group_name)
        {
            if let Some(bnd) = indices
                .iter()
                .filter_map(|&i| state.boundaries.get(i))
                .find(|b| b.visible && b.can_build_surface())
                .or_else(|| {
                    indices
                        .iter()
                        .filter_map(|&i| state.boundaries.get(i))
                        .find(|b| b.can_build_surface())
                })
                .or_else(|| indices.first().and_then(|&i| state.boundaries.get(i)))
            {
                return Some(bnd.id.clone());
            }
        }
    }
    state
        .boundaries
        .iter()
        .find(|b| b.visible && b.can_build_surface())
        .or_else(|| state.boundaries.iter().find(|b| b.can_build_surface()))
        .or_else(|| state.boundaries.iter().find(|b| b.visible))
        .or_else(|| state.boundaries.first())
        .map(|b| b.id.clone())
}

fn show_bookmarks_menu(
    ui: &mut egui::Ui,
    state: &mut AppState,
    busy: bool,
    action: &mut RibbonAction,
) {
    const VIEWS_MENU_W: f32 = 248.0;
    ui.set_width(VIEWS_MENU_W);
    ui.set_max_width(VIEWS_MENU_W);
    ui.label(RichText::new("Saved Camera Views").strong());

    if state.project_settings.camera_bookmarks.is_empty() {
        ui.weak("No saved views yet.");
    } else {
        let mut apply_idx: Option<usize> = None;
        let mut update_idx: Option<usize> = None;
        let mut delete_idx: Option<usize> = None;

        for (idx, bm) in state.project_settings.camera_bookmarks.iter().enumerate() {
            ui.horizontal(|ui| {
                let tip = format!(
                    "E={:.2}, N={:.2}, Z={:.2} | Dist={:.1} m | {}",
                    bm.target_world[0],
                    bm.target_world[1],
                    bm.target_world[2],
                    bm.distance,
                    bm.projection.label()
                );
                if ui.button(&bm.name).on_hover_text(tip).clicked() {
                    apply_idx = Some(idx);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("×")
                        .on_hover_text("Delete bookmark")
                        .clicked()
                    {
                        delete_idx = Some(idx);
                    }
                    if ui
                        .small_button("Update")
                        .on_hover_text("Overwrite bookmark with current camera view")
                        .clicked()
                    {
                        update_idx = Some(idx);
                    }
                });
            });
        }

        if let Some(idx) = apply_idx {
            if let Err(err) = state.apply_camera_bookmark(idx) {
                state.last_error = Some(err.to_string());
            }
            ui.close();
        } else if let Some(idx) = update_idx {
            state.update_camera_bookmark(idx);
        } else if let Some(idx) = delete_idx {
            state.delete_camera_bookmark(idx);
        }
    }

    ui.separator();
    ui.horizontal(|ui| {
        let resp = ui
            .add(
                egui::TextEdit::singleline(&mut state.bookmark_name_draft)
                    .desired_width(184.0)
                    .hint_text("View name..."),
            )
            .on_hover_cursor(egui::CursorIcon::Default);
        let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let save_clicked = ui.button("Save").clicked();
        if (enter_pressed || save_clicked) && !state.bookmark_name_draft.trim().is_empty() {
            let name = state.bookmark_name_draft.trim().to_string();
            if state.save_camera_bookmark(&name) {
                state.bookmark_name_draft.clear();
            }
        }
    });

    ui.separator();
    ui.horizontal(|ui| {
        let has_bookmarks = !state.project_settings.camera_bookmarks.is_empty();
        if ui
            .add_enabled(
                !busy && has_bookmarks,
                egui::Button::new("Export .hvxview..."),
            )
            .clicked()
        {
            ui.close();
            action.export_bookmarks_hvxview = true;
        }
        if ui
            .add_enabled(!busy, egui::Button::new("Import .hvxview..."))
            .clicked()
        {
            ui.close();
            action.import_bookmarks_hvxview = true;
        }
    });
}

/// Intrinsic-width Ribbon group: controls in a fixed-height top band, centered caption painted
/// directly below without expanding to the parent's width.
fn ribbon_group(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = EguiVec2::new(0.0, 2.0);
        let controls_resp = ui.horizontal(|ui| {
            ui.set_height(RIBBON_CONTROLS_H);
            ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 2.0);
            add_contents(ui);
        });
        let width = controls_resp.response.rect.width().max(44.0);
        let (cap_rect, _) =
            ui.allocate_exact_size(EguiVec2::new(width, RIBBON_CAPTION_H), Sense::hover());
        if ui.is_rect_visible(cap_rect) {
            ui.painter().text(
                cap_rect.center(),
                egui::Align2::CENTER_CENTER,
                title,
                egui::FontId::proportional(10.0),
                COL_CAPTION,
            );
        }
    });
}

/// Intrinsic-width Ribbon group with a Minescape/Office-style Dialog Box Launcher (`⤢`)
/// pinned to the bottom-right corner of the caption strip. Returns `true` when the launcher is clicked.
fn ribbon_group_with_launcher(
    ui: &mut egui::Ui,
    title: &str,
    launcher_tooltip: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut launcher_clicked = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = EguiVec2::new(0.0, 2.0);
        let controls_resp = ui.horizontal(|ui| {
            ui.set_height(RIBBON_CONTROLS_H);
            ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 2.0);
            add_contents(ui);
        });
        let width = controls_resp.response.rect.width().max(56.0);
        let (cap_rect, _) =
            ui.allocate_exact_size(EguiVec2::new(width, RIBBON_CAPTION_H), Sense::hover());
        if ui.is_rect_visible(cap_rect) {
            ui.painter().text(
                cap_rect.center(),
                egui::Align2::CENTER_CENTER,
                title,
                egui::FontId::proportional(10.0),
                COL_CAPTION,
            );
        }
        let launcher_rect = Rect::from_min_max(
            Pos2::new(cap_rect.right() - 14.0, cap_rect.top()),
            cap_rect.right_bottom(),
        );
        let launcher_resp = ui
            .interact(
                launcher_rect,
                ui.scope_id().with(("ribbon_launcher", title)),
                Sense::click(),
            )
            .on_hover_text(launcher_tooltip);
        if ui.is_rect_visible(launcher_rect) {
            if launcher_resp.hovered() {
                ui.painter()
                    .rect_filled(launcher_rect, CornerRadius::same(2), COL_HOVER_BG);
            }
            let fg = if launcher_resp.hovered() {
                Color32::from_rgb(235, 240, 248)
            } else {
                COL_CAPTION
            };
            let st = Stroke::new(1.0, fg);
            let r = launcher_rect.shrink(3.0);
            // Tiny bottom-right dialog launcher arrow glyph
            ui.painter().line_segment([r.left_top(), r.right_top()], st);
            ui.painter()
                .line_segment([r.left_top(), r.left_bottom()], st);
            ui.painter()
                .line_segment([r.center(), r.right_bottom()], st);
            ui.painter().line_segment(
                [Pos2::new(r.right() - 3.0, r.bottom()), r.right_bottom()],
                st,
            );
            ui.painter().line_segment(
                [Pos2::new(r.right(), r.bottom() - 3.0), r.right_bottom()],
                st,
            );
        }
        launcher_clicked = launcher_resp.clicked();
    });
    launcher_clicked
}

fn ribbon_divider(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(EguiVec2::new(7.0, RIBBON_GROUP_H - 4.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let x = rect.center().x;
        ui.painter().line_segment(
            [
                Pos2::new(x, rect.top() + 3.0),
                Pos2::new(x, rect.bottom() - 3.0),
            ],
            Stroke::new(1.0, COL_DIVIDER),
        );
    }
}

/// Normalize widget expansion and stroke widths inside the Ribbon command strip so hovering or
/// opening any button/menu never shifts neighboring controls or section dividers by even 1 px.
fn apply_stable_ribbon_visuals(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = RIBBON_ROW_H;
    ui.spacing_mut().button_padding = EguiVec2::new(4.0, 1.0);

    let w = &mut ui.visuals_mut().widgets;
    w.noninteractive.expansion = 0.0;
    w.inactive.expansion = 0.0;
    w.hovered.expansion = 0.0;
    w.active.expansion = 0.0;
    w.open.expansion = 0.0;

    w.inactive.bg_fill = Color32::TRANSPARENT;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::new(1.0, Color32::TRANSPARENT);

    w.hovered.bg_fill = COL_HOVER_BG;
    w.hovered.weak_bg_fill = COL_HOVER_BG;
    w.hovered.bg_stroke = Stroke::new(1.0, COL_RIBBON_BORDER);

    w.active.bg_fill = COL_ACTIVE_BG;
    w.active.weak_bg_fill = COL_ACTIVE_BG;
    w.active.bg_stroke = Stroke::new(1.0, COL_ACTIVE_STROKE);

    w.open.bg_fill = COL_HOVER_BG;
    w.open.weak_bg_fill = COL_HOVER_BG;
    w.open.bg_stroke = Stroke::new(1.0, COL_ACTIVE_STROKE);
}

fn ribbon_input_scope<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.bg_fill = COL_INPUT_BG;
        w.inactive.weak_bg_fill = COL_INPUT_BG;
        w.inactive.bg_stroke = Stroke::new(1.0, COL_RIBBON_BORDER);
        w.hovered.bg_fill = Color32::from_rgb(36, 40, 47);
        w.hovered.weak_bg_fill = Color32::from_rgb(36, 40, 47);
        w.hovered.bg_stroke = Stroke::new(1.0, COL_ACTIVE_STROKE);
        add_contents(ui)
    })
    .inner
}

fn flat_small_button(ui: &mut egui::Ui, label: &str, enabled: bool, tooltip: &str) -> bool {
    paint_flat_label_button(ui, label, false, enabled, tooltip)
}

fn flat_menu_button(
    ui: &mut egui::Ui,
    id_salt: &str,
    label: &str,
    enabled: bool,
    add_menu: impl FnOnce(&mut egui::Ui),
) {
    ui.add_enabled_ui(enabled, |ui| {
        let font = egui::FontId::proportional(11.0);
        let text_w = ui
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let size = EguiVec2::new(text_w + 10.0, RIBBON_ROW_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let popup_id = ui.make_persistent_id(id_salt);
        let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        if ui.is_rect_visible(rect) {
            let (bg, border) = if is_open {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(2),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(228, 232, 238)
            } else {
                Color32::from_rgb(120, 126, 136)
            };
            ui.painter().text(
                Pos2::new(rect.left() + 5.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                font,
                fg,
            );
        }
        egui::Popup::menu(&resp).id(popup_id).show(add_menu);
    });
}

fn flat_toggle_button(ui: &mut egui::Ui, label: &str, selected: bool, tooltip: &str) -> bool {
    paint_flat_label_button(ui, label, selected, true, tooltip)
}

fn flat_icon_small_button(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    label: &str,
    enabled: bool,
    tooltip: &str,
) -> bool {
    paint_flat_icon_label_button(ui, icon, label, false, enabled, tooltip)
}

fn flat_icon_toggle_button(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    label: &str,
    selected: bool,
    tooltip: &str,
) -> bool {
    paint_flat_icon_label_button(ui, icon, label, selected, true, tooltip)
}

fn paint_flat_icon_label_button(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    label: &str,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let font = egui::FontId::proportional(11.0);
        let text_w = ui
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let size = EguiVec2::new(text_w + 26.0, RIBBON_ROW_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if ui.is_rect_visible(rect) {
            let (bg, border) = if selected {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(2),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(228, 232, 238)
            } else {
                Color32::from_rgb(120, 126, 136)
            };
            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 10.0, rect.center().y),
                EguiVec2::splat(13.0),
            );
            paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, selected);
            ui.painter().text(
                Pos2::new(rect.left() + 20.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                font,
                fg,
            );
        }
        resp.on_hover_text(tooltip).clicked()
    })
    .inner
}

fn paint_flat_label_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let font = egui::FontId::proportional(11.0);
        let text_w = ui
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let size = EguiVec2::new(text_w + 10.0, RIBBON_ROW_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if ui.is_rect_visible(rect) {
            let (bg, border) = if selected {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(2),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(228, 232, 238)
            } else {
                Color32::from_rgb(120, 126, 136)
            };
            ui.painter().text(
                Pos2::new(rect.left() + ui.spacing().button_padding.x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                font,
                fg,
            );
        }
        resp.on_hover_text(tooltip).clicked()
    })
    .inner
}

fn ribbon_split_top_button(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    width: f32,
    selected: bool,
    tooltip: &str,
) -> egui::Response {
    let size = EguiVec2::new(width, 38.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if selected {
            COL_ACTIVE_BG
        } else if response.hovered() {
            COL_HOVER_BG
        } else {
            Color32::TRANSPARENT
        };
        let border = if selected {
            Stroke::new(1.0, COL_ACTIVE_STROKE)
        } else {
            Stroke::NONE
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(3),
            bg,
            border,
            egui::StrokeKind::Inside,
        );
        let icon_rect = Rect::from_center_size(rect.center(), EguiVec2::splat(24.0));
        paint_ribbon_icon(
            ui.painter(),
            icon_rect,
            icon,
            Color32::from_rgb(232, 236, 242),
            selected,
        );
    }
    response.on_hover_text(tooltip)
}

fn ribbon_split_top_icon(ui: &mut egui::Ui, icon: RibbonIcon, width: f32, active: bool) {
    let size = EguiVec2::new(width, 38.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let icon_rect = Rect::from_center_size(rect.center(), EguiVec2::splat(24.0));
        paint_ribbon_icon(
            ui.painter(),
            icon_rect,
            icon,
            Color32::from_rgb(232, 236, 242),
            active,
        );
    }
}

fn paint_small_caret(painter: &egui::Painter, center: Pos2, fg: Color32) {
    let pts = vec![
        Pos2::new(center.x - 2.6, center.y - 1.3),
        Pos2::new(center.x + 2.6, center.y - 1.3),
        Pos2::new(center.x, center.y + 1.9),
    ];
    painter.add(egui::Shape::convex_polygon(pts, fg, Stroke::NONE));
}

fn ribbon_compact_icon_button_sized(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    size: EguiVec2,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if ui.is_rect_visible(rect) {
            let (bg, border) = if selected {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(2),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(228, 232, 238)
            } else {
                Color32::from_rgb(112, 118, 128)
            };
            let icon_side = (size.y - 5.0).min(15.0);
            let icon_rect = Rect::from_center_size(rect.center(), EguiVec2::splat(icon_side));
            paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, selected);
        }
        resp.on_hover_text(tooltip).clicked()
    })
    .inner
}

fn ribbon_compact_icon_label_button(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    label: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let size = EguiVec2::new(width, RIBBON_ROW_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if ui.is_rect_visible(rect) {
            let (bg, border) = if selected {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(2),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(228, 232, 238)
            } else {
                Color32::from_rgb(112, 118, 128)
            };
            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 8.5, rect.center().y),
                EguiVec2::splat(12.0),
            );
            paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, selected);
            ui.painter().text(
                Pos2::new(rect.left() + 17.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(10.0),
                fg,
            );
        }
        resp.on_hover_text(tooltip).clicked()
    })
    .inner
}

#[allow(clippy::too_many_arguments)]
fn ribbon_compact_icon_label_menu(
    ui: &mut egui::Ui,
    id_salt: &str,
    icon: RibbonIcon,
    label: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tooltip: &str,
    add_menu: impl FnOnce(&mut egui::Ui),
) {
    ui.add_enabled_ui(enabled, |ui| {
        let size = EguiVec2::new(width, RIBBON_ROW_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let popup_id = ui.make_persistent_id(id_salt);
        let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        if ui.is_rect_visible(rect) {
            let (bg, border) = if selected || is_open {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(2),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(228, 232, 238)
            } else {
                Color32::from_rgb(112, 118, 128)
            };
            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 8.5, rect.center().y),
                EguiVec2::splat(12.0),
            );
            paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, selected);
            ui.painter().text(
                Pos2::new(rect.left() + 17.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(10.0),
                fg,
            );
            paint_small_caret(
                ui.painter(),
                Pos2::new(rect.right() - 5.5, rect.center().y + 0.5),
                fg,
            );
        }
        let resp = resp.on_hover_text(tooltip);
        egui::Popup::menu(&resp).id(popup_id).show(add_menu);
    });
}

#[allow(clippy::too_many_arguments)]
fn ribbon_color_swatch_menu(
    ui: &mut egui::Ui,
    id_salt: &str,
    swatch_col: Color32,
    label: &str,
    width: f32,
    enabled: bool,
    tooltip: &str,
    add_menu: impl FnOnce(&mut egui::Ui),
) {
    ui.add_enabled_ui(enabled, |ui| {
        let size = EguiVec2::new(width, RIBBON_ROW_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let popup_id = ui.make_persistent_id(id_salt);
        let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        if ui.is_rect_visible(rect) {
            let (bg, border) = if is_open {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(2),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let sw_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 8.5, rect.center().y),
                EguiVec2::splat(11.0),
            );
            ui.painter()
                .rect_filled(sw_rect, CornerRadius::same(2), swatch_col);
            ui.painter().rect_stroke(
                sw_rect,
                CornerRadius::same(2),
                Stroke::new(1.0, Color32::from_gray(95)),
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(228, 232, 238)
            } else {
                Color32::from_rgb(112, 118, 128)
            };
            ui.painter().text(
                Pos2::new(rect.left() + 17.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(10.0),
                fg,
            );
            paint_small_caret(
                ui.painter(),
                Pos2::new(rect.right() - 5.5, rect.center().y + 0.5),
                fg,
            );
        }
        let resp = resp.on_hover_text(tooltip);
        egui::Popup::menu(&resp).id(popup_id).show(add_menu);
    });
}

#[allow(clippy::too_many_arguments)]
fn ribbon_large_icon_menu(
    ui: &mut egui::Ui,
    id_salt: &str,
    icon: RibbonIcon,
    label: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tooltip: &str,
    add_menu: impl FnOnce(&mut egui::Ui),
) {
    ui.add_enabled_ui(enabled, |ui| {
        let size = EguiVec2::new(width, RIBBON_CONTROLS_H);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let popup_id = ui.make_persistent_id(id_salt);
        let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        if ui.is_rect_visible(rect) {
            let (bg, border) = if selected || is_open {
                (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
            } else if resp.hovered() && enabled {
                (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(3),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(232, 236, 242)
            } else {
                Color32::from_rgb(112, 118, 128)
            };
            let icon_center = Pos2::new(rect.center().x, rect.top() + 19.0);
            let icon_rect = Rect::from_center_size(icon_center, EguiVec2::splat(22.0));
            paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, selected);
            ui.painter().text(
                Pos2::new(rect.center().x, rect.bottom() - 16.0),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(10.0),
                fg,
            );
            paint_small_caret(
                ui.painter(),
                Pos2::new(rect.center().x, rect.bottom() - 5.0),
                fg,
            );
        }
        let resp = resp.on_hover_text(tooltip);
        egui::Popup::menu(&resp).id(popup_id).show(add_menu);
    });
}

fn ribbon_large_button(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    label: &str,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    ribbon_large_button_w(ui, icon, label, 48.0, selected, enabled, tooltip)
}

fn ribbon_large_button_w(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    label: &str,
    width: f32,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        let size = EguiVec2::new(width, RIBBON_CONTROLS_H);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        if ui.is_rect_visible(rect) {
            let bg = if selected {
                COL_ACTIVE_BG
            } else if response.hovered() && enabled {
                COL_HOVER_BG
            } else {
                Color32::TRANSPARENT
            };
            let border = if selected {
                Stroke::new(1.0, COL_ACTIVE_STROKE)
            } else {
                Stroke::NONE
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(3),
                bg,
                border,
                egui::StrokeKind::Inside,
            );
            let fg = if enabled {
                Color32::from_rgb(232, 236, 242)
            } else {
                Color32::from_rgb(120, 126, 136)
            };
            let icon_center = Pos2::new(rect.center().x, rect.top() + 17.0);
            let icon_rect = Rect::from_center_size(icon_center, EguiVec2::splat(22.0));
            paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, selected);
            ui.painter().text(
                Pos2::new(rect.center().x, rect.bottom() - 13.0),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(10.5),
                fg,
            );
        }
        response.on_hover_text(tooltip)
    })
    .inner
}

fn menu_text_row(ui: &mut egui::Ui, label: &str, row_w: f32, enabled: bool) -> bool {
    menu_text_row_impl(ui, label, row_w, enabled, None)
}

fn menu_text_row_tip(
    ui: &mut egui::Ui,
    label: &str,
    row_w: f32,
    enabled: bool,
    tooltip: &str,
) -> bool {
    menu_text_row_impl(ui, label, row_w, enabled, Some(tooltip))
}

fn menu_text_row_impl(
    ui: &mut egui::Ui,
    label: &str,
    row_w: f32,
    enabled: bool,
    tooltip: Option<&str>,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, mut resp) = ui.allocate_exact_size(EguiVec2::new(row_w, 22.0), Sense::click());
        if ui.is_rect_visible(rect) {
            if enabled && resp.hovered() {
                ui.painter().rect(
                    rect,
                    CornerRadius::same(2),
                    COL_HOVER_BG,
                    Stroke::new(1.0, COL_RIBBON_BORDER),
                    egui::StrokeKind::Inside,
                );
            }
            let fg = if enabled {
                Color32::from_rgb(232, 236, 242)
            } else {
                Color32::from_rgb(120, 126, 136)
            };
            ui.painter().text(
                Pos2::new(rect.left() + 8.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(12.0),
                fg,
            );
        }
        if let Some(tip) = tooltip {
            resp = resp.on_hover_text(tip);
        }
        resp.clicked()
    })
    .inner
}

fn menu_icon_row(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    label: &str,
    row_w: f32,
    enabled: bool,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, resp) = ui.allocate_exact_size(EguiVec2::new(row_w, 22.0), Sense::click());
        if ui.is_rect_visible(rect) {
            if enabled && resp.hovered() {
                ui.painter().rect(
                    rect,
                    CornerRadius::same(2),
                    COL_HOVER_BG,
                    Stroke::new(1.0, COL_RIBBON_BORDER),
                    egui::StrokeKind::Inside,
                );
            }
            let fg = if enabled {
                Color32::from_rgb(232, 236, 242)
            } else {
                Color32::from_rgb(120, 126, 136)
            };
            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 12.0, rect.center().y),
                EguiVec2::splat(15.0),
            );
            paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, false);
            ui.painter().text(
                Pos2::new(rect.left() + 26.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(12.0),
                fg,
            );
        }
        resp.clicked()
    })
    .inner
}

fn paint_ribbon_icon(
    painter: &egui::Painter,
    r: Rect,
    icon: RibbonIcon,
    fg: Color32,
    selected: bool,
) {
    let w = r.width();
    let h = r.height();
    let p = |nx: f32, ny: f32| Pos2::new(r.left() + nx * w, r.top() + ny * h);

    match icon {
        RibbonIcon::NewCad => {
            // 3D XYZ triad with crisp arrowheads + gold 8-point "New" starburst badge.
            let axis_col = Color32::from_rgb(236, 240, 246);
            let axis_stroke = Stroke::new(1.5, axis_col);
            let origin = p(0.42, 0.58);
            let z_tip = p(0.42, 0.14);
            let x_tip = p(0.10, 0.86);
            let y_tip = p(0.82, 0.84);

            painter.line_segment([origin, z_tip], axis_stroke);
            painter.line_segment([origin, x_tip], axis_stroke);
            painter.line_segment([origin, y_tip], axis_stroke);
            painter.circle_filled(origin, 1.8, axis_col);

            // Arrowheads
            painter.add(egui::Shape::convex_polygon(
                vec![z_tip, p(0.35, 0.25), p(0.49, 0.25)],
                axis_col,
                Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![x_tip, p(0.14, 0.74), p(0.22, 0.84)],
                axis_col,
                Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![y_tip, p(0.70, 0.84), p(0.76, 0.73)],
                axis_col,
                Stroke::NONE,
            ));

            // Gold 8-ray starburst in top-right corner
            let sc = p(0.75, 0.26);
            let sr = w.min(h) * 0.20;
            let star_col = Color32::from_rgb(232, 168, 72);
            let star_stroke = Stroke::new(1.5, star_col);
            for k in 0..8 {
                let ang = (k as f32) * std::f32::consts::FRAC_PI_4;
                let tip = Pos2::new(sc.x + ang.cos() * sr, sc.y + ang.sin() * sr);
                painter.line_segment([sc, tip], star_stroke);
            }
            painter.circle_filled(sc, 1.6, Color32::from_rgb(255, 224, 150));
        }
        RibbonIcon::FitExtents => {
            // Minescape-inspired globe + clean white ring
            let c = r.center();
            let rad = w.min(h) * 0.44;
            painter.circle_filled(c, rad, Color32::from_rgb(235, 240, 245));
            painter.circle_filled(
                Pos2::new(c.x - rad * 0.25, c.y - rad * 0.15),
                rad * 0.42,
                Color32::from_rgb(76, 175, 118),
            );
            painter.circle_filled(
                Pos2::new(c.x + rad * 0.28, c.y + rad * 0.18),
                rad * 0.36,
                Color32::from_rgb(66, 158, 108),
            );
            painter.circle_stroke(c, rad, Stroke::new(1.3, Color32::from_rgb(190, 200, 212)));
        }
        RibbonIcon::ZoomWindow => {
            let box_rect = Rect::from_min_max(p(0.04, 0.04), p(0.72, 0.72));
            painter.rect_stroke(
                box_rect,
                1.0,
                Stroke::new(1.1, fg),
                egui::StrokeKind::Inside,
            );
            let lens_center = p(0.64, 0.64);
            let lens_r = w.min(h) * 0.22;
            painter.circle_filled(
                lens_center,
                lens_r,
                Color32::from_rgba_unmultiplied(110, 185, 245, 95),
            );
            painter.circle_stroke(lens_center, lens_r, Stroke::new(1.3, fg));
            let handle_start =
                Pos2::new(lens_center.x + lens_r * 0.72, lens_center.y + lens_r * 0.72);
            painter.line_segment([handle_start, p(0.98, 0.98)], Stroke::new(1.8, fg));
        }
        RibbonIcon::FitSelected => {
            let box_rect = Rect::from_min_max(p(0.08, 0.08), p(0.76, 0.76));
            painter.rect_stroke(
                box_rect,
                1.0,
                Stroke::new(1.1, Color32::from_rgb(112, 198, 255)),
                egui::StrokeKind::Inside,
            );
            painter.line_segment([p(0.42, 0.42), p(0.94, 0.94)], Stroke::new(1.6, fg));
            painter.circle_filled(p(0.42, 0.42), 2.1, Color32::from_rgb(112, 198, 255));
        }
        RibbonIcon::Orientation(orient) => {
            paint_orientation_cube(painter, r, orient, fg);
        }
        RibbonIcon::ProjectionMode => {
            let accent = if selected {
                Color32::from_rgb(112, 198, 255)
            } else {
                fg
            };
            let front_stroke = Stroke::new(1.3, accent);
            let back_stroke = Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 155),
            );
            if selected {
                let f = [p(0.08, 0.34), p(0.66, 0.34), p(0.66, 0.92), p(0.08, 0.92)];
                let b = [p(0.34, 0.08), p(0.92, 0.08), p(0.92, 0.66), p(0.34, 0.66)];
                for i in 0..4 {
                    painter.line_segment([b[i], b[(i + 1) % 4]], back_stroke);
                    painter.line_segment([f[i], b[i]], back_stroke);
                    painter.line_segment([f[i], f[(i + 1) % 4]], front_stroke);
                }
            } else {
                let f = [p(0.08, 0.28), p(0.72, 0.28), p(0.72, 0.92), p(0.08, 0.92)];
                let b = [p(0.46, 0.08), p(0.92, 0.08), p(0.92, 0.54), p(0.46, 0.54)];
                for i in 0..4 {
                    painter.line_segment([b[i], b[(i + 1) % 4]], back_stroke);
                    painter.line_segment([f[i], b[i]], back_stroke);
                    painter.line_segment([f[i], f[(i + 1) % 4]], front_stroke);
                }
            }
        }
        RibbonIcon::Bookmark => {
            let gold = Color32::from_rgb(240, 186, 78);
            let pts = vec![
                p(0.24, 0.08),
                p(0.76, 0.08),
                p(0.76, 0.92),
                p(0.50, 0.68),
                p(0.24, 0.92),
            ];
            if selected {
                painter.add(egui::Shape::convex_polygon(
                    vec![p(0.24, 0.08), p(0.76, 0.08), p(0.76, 0.68), p(0.24, 0.68)],
                    Color32::from_rgba_unmultiplied(240, 186, 78, 175),
                    Stroke::NONE,
                ));
            }
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.4, gold)));
        }
        RibbonIcon::XyzAxis => {
            let alpha = if selected { 255 } else { 200 };
            let col_x = Color32::from_rgba_unmultiplied(240, 92, 92, alpha);
            let col_y = Color32::from_rgba_unmultiplied(92, 215, 118, alpha);
            let col_z = Color32::from_rgba_unmultiplied(92, 165, 255, alpha);
            let origin = p(0.32, 0.68);
            painter.line_segment([origin, p(0.32, 0.06)], Stroke::new(1.6, col_z));
            painter.line_segment([origin, p(0.94, 0.68)], Stroke::new(1.6, col_x));
            painter.line_segment([origin, p(0.06, 0.94)], Stroke::new(1.6, col_y));
            painter.circle_filled(origin, 1.5, fg);
        }
        RibbonIcon::Annotation => {
            let a_stroke = Stroke::new(1.4, Color32::from_rgb(236, 210, 130));
            painter.line_segment([p(0.20, 0.76), p(0.50, 0.08)], a_stroke);
            painter.line_segment([p(0.50, 0.08), p(0.80, 0.76)], a_stroke);
            painter.line_segment([p(0.31, 0.54), p(0.69, 0.54)], a_stroke);
            painter.line_segment([p(0.10, 0.94), p(0.90, 0.94)], Stroke::new(1.2, fg));
        }
        RibbonIcon::Vertices => {
            let edge = Stroke::new(1.2, fg);
            let pts = [p(0.14, 0.78), p(0.36, 0.24), p(0.68, 0.62), p(0.86, 0.22)];
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], edge);
            }
            let node_size = (w.min(h) * 0.24).max(3.6);
            let fill = if selected {
                Color32::from_rgb(255, 214, 92)
            } else {
                Color32::from_rgb(104, 210, 255)
            };
            let rim = Stroke::new(1.0, Color32::from_rgb(24, 28, 34));
            for &pt in &pts {
                let node_r = Rect::from_center_size(pt, EguiVec2::splat(node_size));
                painter.rect_filled(node_r, CornerRadius::same(1), fill);
                painter.rect_stroke(node_r, CornerRadius::same(1), rim, egui::StrokeKind::Middle);
            }
        }
        RibbonIcon::CycleBackground => {
            let c = r.center();
            let rad = w.min(h) * 0.31;
            let off = rad * 0.62;
            let top = Pos2::new(c.x, c.y - off);
            let left = Pos2::new(c.x - off * 0.866, c.y + off * 0.52);
            let right = Pos2::new(c.x + off * 0.866, c.y + off * 0.52);
            painter.circle_filled(top, rad, Color32::from_rgb(76, 161, 232));
            painter.circle_filled(left, rad, Color32::from_rgb(232, 83, 96));
            painter.circle_filled(right, rad, Color32::from_rgb(92, 199, 130));
            painter.circle_filled(Pos2::new(c.x, c.y + off * 0.04), rad * 0.40, Color32::WHITE);
        }
        RibbonIcon::EvictVram => {
            // GPU chip body + pins + warm clear/evict cross
            let chip = Rect::from_min_max(p(0.22, 0.22), p(0.78, 0.78));
            painter.rect_filled(
                chip,
                CornerRadius::same(2),
                Color32::from_rgba_unmultiplied(110, 185, 245, 55),
            );
            let pin = Stroke::new(1.2, fg);
            painter.rect_stroke(chip, 2.0, pin, egui::StrokeKind::Inside);
            for t in [0.35_f32, 0.65_f32] {
                painter.line_segment([p(t, 0.06), p(t, 0.22)], pin);
                painter.line_segment([p(t, 0.78), p(t, 0.94)], pin);
                painter.line_segment([p(0.06, t), p(0.22, t)], pin);
                painter.line_segment([p(0.78, t), p(0.94, t)], pin);
            }
            let clear = Stroke::new(1.5, Color32::from_rgb(242, 152, 74));
            painter.line_segment([p(0.36, 0.36), p(0.64, 0.64)], clear);
            painter.line_segment([p(0.64, 0.36), p(0.36, 0.64)], clear);
        }
        RibbonIcon::Contour => {
            // Nested topographic contour rings (outer major gold, inner minor cyan)
            let major = Stroke::new(1.5, Color32::from_rgb(245, 185, 66));
            let minor = Stroke::new(1.1, Color32::from_rgb(120, 200, 245));
            let outer = vec![
                p(0.14, 0.42),
                p(0.32, 0.16),
                p(0.72, 0.20),
                p(0.88, 0.48),
                p(0.76, 0.80),
                p(0.34, 0.84),
                p(0.14, 0.64),
            ];
            painter.add(egui::Shape::closed_line(outer, major));
            let inner = vec![
                p(0.32, 0.46),
                p(0.46, 0.32),
                p(0.68, 0.38),
                p(0.66, 0.64),
                p(0.42, 0.66),
            ];
            painter.add(egui::Shape::closed_line(inner, minor));
            painter.circle_filled(p(0.52, 0.50), 1.6, Color32::from_rgb(245, 185, 66));
        }
        RibbonIcon::Navigate => {
            // Crisp pointer arrow + subtle orbit accent
            let fill = if selected {
                Color32::from_rgb(112, 198, 255)
            } else {
                fg
            };
            let arrow = vec![
                p(0.22, 0.12),
                p(0.22, 0.84),
                p(0.42, 0.64),
                p(0.60, 0.88),
                p(0.72, 0.80),
                p(0.54, 0.56),
                p(0.82, 0.56),
            ];
            painter.add(egui::Shape::closed_line(arrow, Stroke::new(1.3, fill)));
        }
        RibbonIcon::BuildTin => {
            let a = p(0.10, 0.84);
            let b = p(0.50, 0.14);
            let c = p(0.90, 0.84);
            let m = p(0.50, 0.58);
            painter.add(egui::Shape::convex_polygon(
                vec![a, b, c],
                Color32::from_rgba_unmultiplied(84, 188, 152, 70),
                Stroke::NONE,
            ));
            let s = Stroke::new(1.3, Color32::from_rgb(104, 212, 174));
            painter.line_segment([a, b], s);
            painter.line_segment([b, c], s);
            painter.line_segment([c, a], s);
            painter.line_segment([a, m], s);
            painter.line_segment([b, m], s);
            painter.line_segment([c, m], s);
        }
        RibbonIcon::VolumeSr => {
            let fill = Color32::from_rgba_unmultiplied(92, 185, 240, 120);
            painter.add(egui::Shape::convex_polygon(
                vec![p(0.12, 0.55), p(0.50, 0.35), p(0.88, 0.55), p(0.50, 0.75)],
                fill,
                Stroke::NONE,
            ));
            let s = Stroke::new(1.25, Color32::from_rgb(122, 202, 250));
            painter.line_segment([p(0.12, 0.35), p(0.50, 0.15)], s);
            painter.line_segment([p(0.50, 0.15), p(0.88, 0.35)], s);
            painter.line_segment([p(0.88, 0.35), p(0.50, 0.55)], s);
            painter.line_segment([p(0.50, 0.55), p(0.12, 0.35)], s);
            painter.line_segment([p(0.12, 0.35), p(0.12, 0.72)], s);
            painter.line_segment([p(0.50, 0.55), p(0.50, 0.92)], s);
            painter.line_segment([p(0.88, 0.35), p(0.88, 0.72)], s);
            painter.line_segment([p(0.12, 0.72), p(0.50, 0.92)], s);
            painter.line_segment([p(0.50, 0.92), p(0.88, 0.72)], s);
        }
        RibbonIcon::SnapSurface => {
            let top = p(0.50, 0.10);
            let right = p(0.92, 0.50);
            let bot = p(0.50, 0.90);
            let left = p(0.08, 0.50);
            let alpha = if selected { 115 } else { 65 };
            painter.add(egui::Shape::convex_polygon(
                vec![top, right, bot, left],
                Color32::from_rgba_unmultiplied(84, 188, 152, alpha),
                Stroke::NONE,
            ));
            let s = Stroke::new(1.2, Color32::from_rgb(104, 212, 174));
            painter.add(egui::Shape::closed_line(vec![top, right, bot, left], s));
            painter.line_segment(
                [left, right],
                Stroke::new(0.9, Color32::from_rgba_unmultiplied(104, 212, 174, 150)),
            );
            painter.circle_filled(
                r.center(),
                (w.min(h) * 0.16).max(2.0),
                Color32::from_rgb(240, 186, 78),
            );
        }
        RibbonIcon::SnapVertex => {
            let line = Stroke::new(1.25, fg);
            let vtx = p(0.50, 0.36);
            painter.line_segment([p(0.10, 0.84), vtx], line);
            painter.line_segment([vtx, p(0.90, 0.76)], line);
            let box_r = Rect::from_center_size(vtx, EguiVec2::splat((w.min(h) * 0.38).max(4.5)));
            painter.rect_filled(
                box_r,
                CornerRadius::same(1),
                Color32::from_rgba_unmultiplied(92, 185, 240, if selected { 160 } else { 95 }),
            );
            painter.rect_stroke(
                box_r,
                1.0,
                Stroke::new(1.3, Color32::from_rgb(112, 198, 255)),
                egui::StrokeKind::Inside,
            );
        }
        RibbonIcon::SnapSegment => {
            painter.line_segment([p(0.12, 0.86), p(0.88, 0.14)], Stroke::new(1.4, fg));
            let mid = p(0.50, 0.50);
            let amber = Color32::from_rgb(240, 186, 78);
            painter.line_segment([p(0.32, 0.32), p(0.68, 0.68)], Stroke::new(1.2, amber));
            painter.circle_filled(mid, (w.min(h) * 0.17).max(2.0), amber);
        }
        RibbonIcon::MeasureP2p => {
            let p1 = p(0.16, 0.82);
            let p2 = p(0.84, 0.18);
            let sky = Color32::from_rgb(112, 198, 255);
            let gold = Color32::from_rgb(240, 186, 78);
            // Subtle right-triangle ΔH / ΔZ projection hint
            let corner = p(0.84, 0.82);
            let dim = Stroke::new(1.0, Color32::from_rgba_unmultiplied(156, 166, 180, 145));
            painter.line_segment([p1, corner], dim);
            painter.line_segment([corner, p2], dim);
            // Primary 3D slope line + endpoints
            painter.line_segment([p1, p2], Stroke::new(1.6, sky));
            let dot_r = (w.min(h) * 0.12).max(2.2);
            painter.circle_filled(p1, dot_r, gold);
            painter.circle_filled(p2, dot_r, gold);
        }
        RibbonIcon::MeasurePolyline => {
            let pts = vec![p(0.14, 0.78), p(0.36, 0.24), p(0.76, 0.34), p(0.86, 0.82)];
            painter.add(egui::Shape::convex_polygon(
                pts.clone(),
                Color32::from_rgba_unmultiplied(84, 188, 152, if selected { 105 } else { 65 }),
                Stroke::NONE,
            ));
            let s = Stroke::new(1.35, Color32::from_rgb(104, 212, 174));
            for pair in pts.windows(2) {
                painter.line_segment([pair[0], pair[1]], s);
            }
            painter.line_segment(
                [pts[3], pts[0]],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(104, 212, 174, 145)),
            );
            let gold = Color32::from_rgb(240, 186, 78);
            let dot_r = (w.min(h) * 0.10).max(1.8);
            for pt in pts {
                painter.circle_filled(pt, dot_r, gold);
            }
        }
        RibbonIcon::ClosedLoop => {
            let pts = vec![p(0.18, 0.78), p(0.24, 0.22), p(0.78, 0.22), p(0.84, 0.78)];
            let col = if selected {
                Color32::from_rgb(104, 212, 174)
            } else {
                fg
            };
            if selected {
                painter.add(egui::Shape::convex_polygon(
                    pts.clone(),
                    Color32::from_rgba_unmultiplied(84, 188, 152, 85),
                    Stroke::NONE,
                ));
            }
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.25, col)));
        }
        RibbonIcon::SwapPoints => {
            let top_col = Color32::from_rgb(112, 198, 255);
            let s_top = Stroke::new(1.3, top_col);
            let s_bot = Stroke::new(1.3, fg);
            // Top arrow ->
            painter.line_segment([p(0.14, 0.32), p(0.86, 0.32)], s_top);
            painter.line_segment([p(0.66, 0.14), p(0.86, 0.32)], s_top);
            painter.line_segment([p(0.66, 0.50), p(0.86, 0.32)], s_top);
            // Bottom arrow <-
            painter.line_segment([p(0.86, 0.68), p(0.14, 0.68)], s_bot);
            painter.line_segment([p(0.34, 0.50), p(0.14, 0.68)], s_bot);
            painter.line_segment([p(0.34, 0.86), p(0.14, 0.68)], s_bot);
        }
        RibbonIcon::ClearMeasure => {
            let clear = Stroke::new(1.5, Color32::from_rgb(242, 152, 74));
            painter.line_segment([p(0.22, 0.22), p(0.78, 0.78)], clear);
            painter.line_segment([p(0.78, 0.22), p(0.22, 0.78)], clear);
        }
        RibbonIcon::AnalysePanel => {
            // Elevation profile curve over axes (matches Home's BuildTin / VolumeSr craft)
            let axis = Stroke::new(
                1.15,
                Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 175),
            );
            painter.line_segment([p(0.12, 0.14), p(0.12, 0.86)], axis);
            painter.line_segment([p(0.12, 0.86), p(0.90, 0.86)], axis);

            let c0 = p(0.14, 0.72);
            let c1 = p(0.38, 0.44);
            let c2 = p(0.62, 0.56);
            let c3 = p(0.88, 0.22);
            // Subtle fill under profile segments
            let fill = Color32::from_rgba_unmultiplied(92, 185, 240, 65);
            painter.add(egui::Shape::convex_polygon(
                vec![c0, c1, p(0.38, 0.85), p(0.14, 0.85)],
                fill,
                Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![c1, c2, p(0.62, 0.85), p(0.38, 0.85)],
                fill,
                Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![c2, c3, p(0.88, 0.85), p(0.62, 0.85)],
                fill,
                Stroke::NONE,
            ));

            let curve = Stroke::new(1.5, Color32::from_rgb(112, 198, 255));
            painter.line_segment([c0, c1], curve);
            painter.line_segment([c1, c2], curve);
            painter.line_segment([c2, c3], curve);
            painter.circle_filled(
                c3,
                (w.min(h) * 0.10).max(1.8),
                Color32::from_rgb(240, 186, 78),
            );
        }
        RibbonIcon::ElementDetails => {
            // Crisp blue info circle + white 'i' (Minescape-inspired, Havex palette)
            let c = r.center();
            let rad = w.min(h) * 0.44;
            painter.circle_filled(c, rad, Color32::from_rgb(56, 124, 196));
            painter.circle_stroke(c, rad, Stroke::new(1.2, Color32::from_rgb(122, 192, 248)));
            // Dot of 'i'
            painter.circle_filled(p(0.50, 0.30), (w.min(h) * 0.08).max(1.5), Color32::WHITE);
            // Stem of 'i'
            painter.line_segment(
                [p(0.50, 0.44), p(0.50, 0.76)],
                Stroke::new((w.min(h) * 0.13).max(2.0), Color32::WHITE),
            );
        }
        RibbonIcon::ElementStatistics => {
            // Crisp geometric Sigma (Σ)
            let s = Stroke::new(1.8, Color32::from_rgb(235, 240, 246));
            let accent = Stroke::new(1.3, Color32::from_rgb(112, 198, 255));
            let tl = p(0.20, 0.14);
            let tr = p(0.82, 0.14);
            let mid = p(0.54, 0.50);
            let bl = p(0.20, 0.86);
            let br = p(0.82, 0.86);
            painter.line_segment([tr, tl], s);
            painter.line_segment([tl, mid], s);
            painter.line_segment([mid, bl], s);
            painter.line_segment([bl, br], s);
            // Subtle serif ticks on top-right & bottom-right
            painter.line_segment([tr, p(0.82, 0.26)], accent);
            painter.line_segment([br, p(0.82, 0.74)], accent);
        }
        RibbonIcon::ConvertToPolygons => {
            // Yellow convert arrow badge (top-left) + closed polygon outline
            let badge_c = p(0.26, 0.24);
            let badge_r = r.width() * 0.19;
            let gold = Color32::from_rgb(240, 185, 66);
            painter.circle_stroke(badge_c, badge_r, Stroke::new(1.3, gold));
            painter.line_segment([p(0.18, 0.24), p(0.34, 0.24)], Stroke::new(1.3, gold));
            painter.line_segment([p(0.28, 0.18), p(0.34, 0.24)], Stroke::new(1.2, gold));
            painter.line_segment([p(0.28, 0.30), p(0.34, 0.24)], Stroke::new(1.2, gold));

            let poly_stroke = Stroke::new(1.5, Color32::from_rgb(220, 228, 238));
            let pts = [
                p(0.30, 0.84),
                p(0.84, 0.84),
                p(0.68, 0.56),
                p(0.84, 0.32),
                p(0.46, 0.32),
            ];
            for pair in pts.windows(2) {
                painter.line_segment([pair[0], pair[1]], poly_stroke);
            }
            painter.line_segment([pts[pts.len() - 1], pts[0]], poly_stroke);
            for pt in pts {
                painter.circle_filled(pt, 1.5, Color32::from_rgb(112, 198, 255));
            }
        }
        RibbonIcon::ConvertToLines => {
            // Yellow convert arrow badge (top-left) + diagonal line with endpoints
            let badge_c = p(0.26, 0.24);
            let badge_r = r.width() * 0.19;
            let gold = Color32::from_rgb(240, 185, 66);
            painter.circle_stroke(badge_c, badge_r, Stroke::new(1.3, gold));
            painter.line_segment([p(0.18, 0.24), p(0.34, 0.24)], Stroke::new(1.3, gold));
            painter.line_segment([p(0.28, 0.18), p(0.34, 0.24)], Stroke::new(1.2, gold));
            painter.line_segment([p(0.28, 0.30), p(0.34, 0.24)], Stroke::new(1.2, gold));

            let a = p(0.22, 0.84);
            let b = p(0.84, 0.22);
            painter.line_segment([a, b], Stroke::new(1.6, Color32::from_rgb(220, 228, 238)));
            painter.circle_filled(a, 2.0, Color32::from_rgb(112, 198, 255));
            painter.circle_filled(b, 2.0, Color32::from_rgb(112, 198, 255));
        }
        RibbonIcon::ConvertToPoints => {
            // Yellow convert arrow (top-left) + scattered point dots
            let gold = Color32::from_rgb(240, 185, 66);
            painter.line_segment([p(0.14, 0.24), p(0.42, 0.24)], Stroke::new(1.5, gold));
            painter.line_segment([p(0.33, 0.15), p(0.42, 0.24)], Stroke::new(1.4, gold));
            painter.line_segment([p(0.33, 0.33), p(0.42, 0.24)], Stroke::new(1.4, gold));

            let dot_col = Color32::from_rgb(230, 236, 244);
            for pt in [
                p(0.74, 0.24),
                p(0.76, 0.56),
                p(0.68, 0.82),
                p(0.28, 0.78),
                p(0.38, 0.54),
            ] {
                painter.circle_filled(pt, 2.1, dot_col);
            }
        }
        RibbonIcon::DrawLineLarge => {
            // Minescape Home > Draw > Line: diagonal white/light line with 2 bright blue square endpoints
            let a = p(0.20, 0.80);
            let b = p(0.80, 0.20);
            let line_col = if selected {
                Color32::WHITE
            } else {
                Color32::from_rgb(220, 226, 235)
            };
            painter.line_segment([a, b], Stroke::new(1.7, line_col));
            let sq = Color32::from_rgb(82, 182, 248);
            for pt in [a, b] {
                painter.rect_filled(
                    Rect::from_center_size(pt, EguiVec2::splat(4.5)),
                    CornerRadius::ZERO,
                    sq,
                );
            }
        }
        RibbonIcon::DrawPolygonLarge => {
            // Minescape Home > Draw > Polygon: concave chevron-right polygon with 4 bright blue corner squares
            let tl = p(0.20, 0.20);
            let tr = p(0.80, 0.20);
            let mid = p(0.54, 0.50);
            let br = p(0.80, 0.80);
            let bl = p(0.20, 0.80);
            let line_col = if selected {
                Color32::WHITE
            } else {
                Color32::from_rgb(220, 226, 235)
            };
            let st = Stroke::new(1.5, line_col);
            painter.line_segment([tl, tr], st);
            painter.line_segment([tr, mid], st);
            painter.line_segment([mid, br], st);
            painter.line_segment([br, bl], st);
            painter.line_segment([bl, tl], st);
            let sq = Color32::from_rgb(82, 182, 248);
            for pt in [tl, tr, br, bl] {
                painter.rect_filled(
                    Rect::from_center_size(pt, EguiVec2::splat(4.5)),
                    CornerRadius::ZERO,
                    sq,
                );
            }
        }
        RibbonIcon::SelectSimilar => {
            let s1 = Stroke::new(1.3, Color32::from_rgb(112, 198, 255));
            let s2 = Stroke::new(1.3, fg);
            painter.rect_stroke(
                Rect::from_min_max(p(0.14, 0.14), p(0.56, 0.56)),
                1.0,
                s1,
                egui::StrokeKind::Inside,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(0.44, 0.44), p(0.86, 0.86)),
                1.0,
                s2,
                egui::StrokeKind::Inside,
            );
        }
        RibbonIcon::SelectionFilter => {
            let col = if selected {
                Color32::from_rgb(112, 198, 255)
            } else {
                fg
            };
            let pts = vec![
                p(0.14, 0.16),
                p(0.86, 0.16),
                p(0.58, 0.50),
                p(0.58, 0.84),
                p(0.42, 0.76),
                p(0.42, 0.50),
            ];
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.3, col)));
        }
        RibbonIcon::LassoSelect => {
            let col = if selected {
                Color32::from_rgb(248, 212, 96)
            } else {
                Color32::from_rgb(112, 198, 255)
            };
            let pts = vec![
                p(0.20, 0.42),
                p(0.32, 0.16),
                p(0.68, 0.14),
                p(0.86, 0.36),
                p(0.76, 0.66),
                p(0.44, 0.72),
            ];
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.4, col)));
            painter.circle_filled(p(0.44, 0.72), 2.4, Color32::from_rgb(248, 212, 96));
            painter.line_segment([p(0.44, 0.72), p(0.28, 0.90)], Stroke::new(1.4, fg));
        }
        RibbonIcon::FindElements => {
            let lens = p(0.42, 0.42);
            let rad = w.min(h) * 0.26;
            painter.circle_stroke(lens, rad, Stroke::new(1.4, fg));
            painter.line_segment([p(0.62, 0.62), p(0.86, 0.86)], Stroke::new(1.8, fg));
        }
        RibbonIcon::HideElements => {
            let st = Stroke::new(1.3, fg);
            painter.line_segment([p(0.12, 0.50), p(0.50, 0.26)], st);
            painter.line_segment([p(0.50, 0.26), p(0.88, 0.50)], st);
            painter.line_segment([p(0.12, 0.50), p(0.50, 0.74)], st);
            painter.line_segment([p(0.50, 0.74), p(0.88, 0.50)], st);
            painter.line_segment(
                [p(0.18, 0.82), p(0.82, 0.18)],
                Stroke::new(1.6, Color32::from_rgb(242, 132, 92)),
            );
        }
        RibbonIcon::ShowElements => {
            let col = if selected {
                Color32::from_rgb(104, 212, 174)
            } else {
                fg
            };
            let st = Stroke::new(1.3, col);
            painter.line_segment([p(0.12, 0.50), p(0.50, 0.26)], st);
            painter.line_segment([p(0.50, 0.26), p(0.88, 0.50)], st);
            painter.line_segment([p(0.12, 0.50), p(0.50, 0.74)], st);
            painter.line_segment([p(0.50, 0.74), p(0.88, 0.50)], st);
            painter.circle_filled(
                p(0.50, 0.50),
                (w.min(h) * 0.14).max(2.2),
                Color32::from_rgb(104, 212, 174),
            );
        }
        RibbonIcon::SessionStart => {
            let col = if selected {
                Color32::from_rgb(104, 212, 174)
            } else {
                Color32::from_rgb(92, 198, 134)
            };
            painter.add(egui::Shape::convex_polygon(
                vec![p(0.24, 0.16), p(0.84, 0.50), p(0.24, 0.84)],
                col,
                Stroke::NONE,
            ));
        }
        RibbonIcon::SessionStop => {
            let col = Color32::from_rgb(236, 108, 96);
            let sq = Rect::from_min_max(p(0.22, 0.22), p(0.78, 0.78));
            painter.rect_filled(sq, CornerRadius::same(1), col);
        }
        RibbonIcon::SessionSave => {
            let sky = Color32::from_rgb(112, 198, 255);
            let body = Rect::from_min_max(p(0.16, 0.14), p(0.84, 0.86));
            painter.rect_stroke(
                body,
                CornerRadius::same(1),
                Stroke::new(1.3, sky),
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_max(p(0.30, 0.16), p(0.68, 0.42)),
                CornerRadius::ZERO,
                sky,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(0.28, 0.54), p(0.72, 0.84)),
                CornerRadius::ZERO,
                Stroke::new(1.1, fg),
                egui::StrokeKind::Inside,
            );
            if selected {
                painter.circle_filled(p(0.84, 0.18), 2.8, Color32::from_rgb(245, 185, 66));
            }
        }
        RibbonIcon::SessionDiscard => {
            let coral = Color32::from_rgb(242, 132, 92);
            let st = Stroke::new(1.5, coral);
            painter.line_segment([p(0.22, 0.22), p(0.78, 0.78)], st);
            painter.line_segment([p(0.78, 0.22), p(0.22, 0.78)], st);
        }
        RibbonIcon::EditUndo => {
            let st = Stroke::new(1.45, Color32::from_rgb(112, 198, 255));
            let pts = [
                p(0.22, 0.36),
                p(0.66, 0.36),
                p(0.82, 0.50),
                p(0.82, 0.68),
                p(0.64, 0.80),
                p(0.36, 0.80),
            ];
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], st);
            }
            painter.line_segment([p(0.22, 0.36), p(0.40, 0.20)], st);
            painter.line_segment([p(0.22, 0.36), p(0.40, 0.52)], st);
        }
        RibbonIcon::EditRedo => {
            let st = Stroke::new(1.45, Color32::from_rgb(112, 198, 255));
            let pts = [
                p(0.78, 0.36),
                p(0.34, 0.36),
                p(0.18, 0.50),
                p(0.18, 0.68),
                p(0.36, 0.80),
                p(0.64, 0.80),
            ];
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], st);
            }
            painter.line_segment([p(0.78, 0.36), p(0.60, 0.20)], st);
            painter.line_segment([p(0.78, 0.36), p(0.60, 0.52)], st);
        }
        RibbonIcon::StyleFill => {
            let box_r = Rect::from_min_max(p(0.14, 0.14), p(0.86, 0.86));
            painter.rect_stroke(
                box_r,
                CornerRadius::same(1),
                Stroke::new(1.2, fg),
                egui::StrokeKind::Inside,
            );
            let h = Stroke::new(1.0, Color32::from_rgb(112, 198, 255));
            painter.line_segment([p(0.16, 0.52), p(0.52, 0.16)], h);
            painter.line_segment([p(0.16, 0.84), p(0.84, 0.16)], h);
            painter.line_segment([p(0.48, 0.84), p(0.84, 0.48)], h);
        }
        RibbonIcon::StyleLineStyle => {
            let st = Stroke::new(1.5, fg);
            painter.line_segment([p(0.10, 0.26), p(0.90, 0.26)], st);
            painter.line_segment([p(0.10, 0.52), p(0.42, 0.52)], st);
            painter.line_segment([p(0.58, 0.52), p(0.90, 0.52)], st);
            for x in [0.16_f32, 0.38, 0.62, 0.84] {
                painter.circle_filled(p(x, 0.78), 1.2, Color32::from_rgb(112, 198, 255));
            }
        }
        RibbonIcon::StyleLineWeight => {
            painter.line_segment([p(0.10, 0.24), p(0.90, 0.24)], Stroke::new(1.0, fg));
            painter.line_segment([p(0.10, 0.50), p(0.90, 0.50)], Stroke::new(2.0, fg));
            painter.line_segment(
                [p(0.10, 0.78), p(0.90, 0.78)],
                Stroke::new(3.2, Color32::from_rgb(112, 198, 255)),
            );
        }
        RibbonIcon::StyleMarker => {
            let c = r.center();
            let rad = w.min(h) * 0.30;
            painter.circle_stroke(c, rad, Stroke::new(1.2, Color32::from_rgb(240, 186, 78)));
            painter.line_segment([p(0.50, 0.08), p(0.50, 0.92)], Stroke::new(1.1, fg));
            painter.line_segment([p(0.08, 0.50), p(0.92, 0.50)], Stroke::new(1.1, fg));
        }
        RibbonIcon::StyleReset => {
            let st = Stroke::new(1.35, Color32::from_rgb(240, 186, 78));
            let pts = [
                p(0.76, 0.32),
                p(0.54, 0.16),
                p(0.26, 0.28),
                p(0.22, 0.58),
                p(0.42, 0.82),
                p(0.74, 0.74),
            ];
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], st);
            }
            painter.line_segment([p(0.76, 0.32), p(0.78, 0.14)], st);
            painter.line_segment([p(0.76, 0.32), p(0.58, 0.34)], st);
        }
        RibbonIcon::StyleSettings => {
            let c = r.center();
            let rad = w.min(h) * 0.26;
            painter.circle_stroke(c, rad, Stroke::new(1.4, fg));
            for i in 0..6 {
                let a = std::f32::consts::TAU * (i as f32) / 6.0;
                let inner = Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin());
                let outer = Pos2::new(c.x + (rad + 2.4) * a.cos(), c.y + (rad + 2.4) * a.sin());
                painter.line_segment([inner, outer], Stroke::new(1.4, fg));
            }
        }
        RibbonIcon::ElemDelete => {
            let st = Stroke::new(1.3, Color32::from_rgb(242, 118, 96));
            painter.line_segment([p(0.20, 0.26), p(0.80, 0.26)], st);
            painter.line_segment([p(0.38, 0.14), p(0.62, 0.14)], st);
            painter.rect_stroke(
                Rect::from_min_max(p(0.26, 0.26), p(0.74, 0.86)),
                CornerRadius::same(1),
                st,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([p(0.42, 0.40), p(0.42, 0.74)], Stroke::new(1.1, fg));
            painter.line_segment([p(0.58, 0.40), p(0.58, 0.74)], Stroke::new(1.1, fg));
        }
        RibbonIcon::ElemProperties => {
            let st = Stroke::new(1.3, fg);
            for y in [0.24_f32, 0.50, 0.76] {
                painter.line_segment([p(0.14, y), p(0.86, y)], st);
            }
            let knob = Color32::from_rgb(112, 198, 255);
            painter.circle_filled(p(0.34, 0.24), 2.1, knob);
            painter.circle_filled(p(0.68, 0.50), 2.1, knob);
            painter.circle_filled(p(0.42, 0.76), 2.1, knob);
        }
        RibbonIcon::ElemMove => {
            let st = Stroke::new(1.3, Color32::from_rgb(112, 198, 255));
            painter.line_segment([p(0.50, 0.10), p(0.50, 0.90)], st);
            painter.line_segment([p(0.10, 0.50), p(0.90, 0.50)], st);
            painter.line_segment([p(0.38, 0.22), p(0.50, 0.10)], st);
            painter.line_segment([p(0.62, 0.22), p(0.50, 0.10)], st);
            painter.line_segment([p(0.38, 0.78), p(0.50, 0.90)], st);
            painter.line_segment([p(0.62, 0.78), p(0.50, 0.90)], st);
            painter.line_segment([p(0.22, 0.38), p(0.10, 0.50)], st);
            painter.line_segment([p(0.22, 0.62), p(0.10, 0.50)], st);
            painter.line_segment([p(0.78, 0.38), p(0.90, 0.50)], st);
            painter.line_segment([p(0.78, 0.62), p(0.90, 0.50)], st);
        }
        RibbonIcon::ElemCopy => {
            let s1 = Stroke::new(1.3, fg);
            let s2 = Stroke::new(1.4, Color32::from_rgb(112, 198, 255));
            painter.line_segment([p(0.14, 0.66), p(0.64, 0.16)], s1);
            painter.line_segment([p(0.36, 0.86), p(0.86, 0.36)], s2);
            painter.circle_filled(p(0.36, 0.86), 1.6, Color32::from_rgb(240, 186, 78));
            painter.circle_filled(p(0.86, 0.36), 1.6, Color32::from_rgb(240, 186, 78));
        }
        RibbonIcon::ElemRotate => {
            let st = Stroke::new(1.4, Color32::from_rgb(104, 212, 174));
            let pts = [
                p(0.78, 0.28),
                p(0.52, 0.14),
                p(0.22, 0.28),
                p(0.18, 0.58),
                p(0.36, 0.82),
                p(0.70, 0.82),
            ];
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], st);
            }
            painter.line_segment([p(0.78, 0.28), p(0.80, 0.10)], st);
            painter.line_segment([p(0.78, 0.28), p(0.60, 0.32)], st);
        }
        RibbonIcon::ElemScale => {
            let outer = Rect::from_min_max(p(0.14, 0.14), p(0.86, 0.86));
            let inner = Rect::from_min_max(p(0.14, 0.46), p(0.54, 0.86));
            painter.rect_stroke(
                outer,
                CornerRadius::same(1),
                Stroke::new(1.2, fg),
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(
                inner,
                CornerRadius::same(1),
                Color32::from_rgba_unmultiplied(112, 198, 255, 165),
            );
            painter.line_segment(
                [p(0.54, 0.46), p(0.82, 0.18)],
                Stroke::new(1.3, Color32::from_rgb(240, 186, 78)),
            );
        }
        RibbonIcon::ElemContinue => {
            let st = Stroke::new(1.4, fg);
            painter.line_segment([p(0.10, 0.56), p(0.50, 0.56)], st);
            painter.line_segment(
                [p(0.58, 0.56), p(0.88, 0.56)],
                Stroke::new(1.4, Color32::from_rgb(104, 212, 174)),
            );
            painter.circle_filled(p(0.50, 0.56), 2.0, Color32::from_rgb(240, 186, 78));
            painter.circle_filled(p(0.88, 0.56), 1.8, Color32::from_rgb(104, 212, 174));
        }
        RibbonIcon::ElemConnect => {
            let st = Stroke::new(1.4, fg);
            painter.line_segment([p(0.14, 0.24), p(0.64, 0.24)], st);
            painter.line_segment([p(0.36, 0.78), p(0.86, 0.78)], st);
            painter.line_segment(
                [p(0.64, 0.24), p(0.36, 0.78)],
                Stroke::new(1.4, Color32::from_rgb(112, 198, 255)),
            );
            painter.circle_filled(p(0.64, 0.24), 1.8, Color32::from_rgb(240, 186, 78));
            painter.circle_filled(p(0.36, 0.78), 1.8, Color32::from_rgb(240, 186, 78));
        }
        RibbonIcon::ElemBreak => {
            let st = Stroke::new(1.4, fg);
            painter.line_segment([p(0.12, 0.84), p(0.38, 0.58)], st);
            painter.line_segment([p(0.62, 0.34), p(0.88, 0.12)], st);
            let cut = Stroke::new(1.4, Color32::from_rgb(242, 132, 92));
            painter.line_segment([p(0.38, 0.34), p(0.62, 0.58)], cut);
            painter.line_segment([p(0.62, 0.34), p(0.38, 0.58)], cut);
        }
        RibbonIcon::ElemSubdivide => {
            painter.line_segment([p(0.14, 0.82), p(0.86, 0.18)], Stroke::new(1.3, fg));
            let dot = Color32::from_rgb(112, 198, 255);
            for t in [0.14_f32, 0.38, 0.62, 0.86] {
                painter.circle_filled(p(t, 0.96 - t), 1.9, dot);
            }
        }
        RibbonIcon::ElemOffset => {
            painter.line_segment([p(0.14, 0.76), p(0.64, 0.18)], Stroke::new(1.3, fg));
            painter.line_segment(
                [p(0.38, 0.86), p(0.88, 0.28)],
                Stroke::new(1.4, Color32::from_rgb(104, 212, 174)),
            );
            painter.line_segment(
                [p(0.38, 0.48), p(0.62, 0.58)],
                Stroke::new(1.2, Color32::from_rgb(240, 186, 78)),
            );
        }
        RibbonIcon::ElemExtend => {
            painter.line_segment([p(0.14, 0.82), p(0.56, 0.40)], Stroke::new(1.5, fg));
            let ext = Stroke::new(1.4, Color32::from_rgb(112, 198, 255));
            painter.line_segment([p(0.62, 0.34), p(0.86, 0.14)], ext);
            painter.line_segment([p(0.70, 0.14), p(0.86, 0.14)], ext);
            painter.line_segment([p(0.86, 0.30), p(0.86, 0.14)], ext);
        }
        RibbonIcon::ElemDrape => {
            let surf = Stroke::new(1.2, Color32::from_rgb(104, 212, 174));
            let pts = [p(0.10, 0.76), p(0.36, 0.52), p(0.64, 0.66), p(0.90, 0.42)];
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], surf);
            }
            let drop = Stroke::new(1.3, Color32::from_rgb(240, 186, 78));
            painter.line_segment([p(0.50, 0.12), p(0.50, 0.48)], drop);
            painter.line_segment([p(0.38, 0.36), p(0.50, 0.48)], drop);
            painter.line_segment([p(0.62, 0.36), p(0.50, 0.48)], drop);
        }
        RibbonIcon::ElemProject => {
            painter.line_segment([p(0.14, 0.24), p(0.86, 0.24)], Stroke::new(1.4, fg));
            painter.line_segment(
                [p(0.14, 0.78), p(0.86, 0.78)],
                Stroke::new(1.4, Color32::from_rgb(112, 198, 255)),
            );
            let arr = Stroke::new(1.2, Color32::from_rgb(240, 186, 78));
            painter.line_segment([p(0.50, 0.32), p(0.50, 0.70)], arr);
            painter.line_segment([p(0.38, 0.58), p(0.50, 0.70)], arr);
            painter.line_segment([p(0.62, 0.58), p(0.50, 0.70)], arr);
        }
        RibbonIcon::PointsEditZ => {
            let st = Stroke::new(1.8, fg);
            painter.line_segment([p(0.20, 0.18), p(0.76, 0.18)], st);
            painter.line_segment([p(0.76, 0.18), p(0.20, 0.80)], st);
            painter.line_segment([p(0.20, 0.80), p(0.76, 0.80)], st);
            painter.line_segment(
                [p(0.64, 0.68), p(0.90, 0.42)],
                Stroke::new(1.8, Color32::from_rgb(240, 186, 78)),
            );
        }
        RibbonIcon::PointsInsert => {
            painter.line_segment([p(0.12, 0.78), p(0.88, 0.22)], Stroke::new(1.2, fg));
            let plus = Stroke::new(1.5, Color32::from_rgb(104, 212, 174));
            painter.line_segment([p(0.50, 0.26), p(0.50, 0.74)], plus);
            painter.line_segment([p(0.26, 0.50), p(0.74, 0.50)], plus);
        }
        RibbonIcon::PointsDelete => {
            painter.line_segment([p(0.12, 0.78), p(0.88, 0.22)], Stroke::new(1.2, fg));
            let x_st = Stroke::new(1.5, Color32::from_rgb(242, 118, 96));
            painter.line_segment([p(0.34, 0.34), p(0.66, 0.66)], x_st);
            painter.line_segment([p(0.66, 0.34), p(0.34, 0.66)], x_st);
        }
        RibbonIcon::PointsMove => {
            painter.line_segment([p(0.12, 0.78), p(0.46, 0.44)], Stroke::new(1.2, fg));
            painter.line_segment([p(0.46, 0.44), p(0.88, 0.72)], Stroke::new(1.2, fg));
            painter.circle_filled(p(0.46, 0.44), 2.4, Color32::from_rgb(112, 198, 255));
            let arr = Stroke::new(1.2, Color32::from_rgb(240, 186, 78));
            painter.line_segment([p(0.46, 0.44), p(0.68, 0.18)], arr);
        }
        RibbonIcon::PointsReverse => {
            let st = Stroke::new(1.4, Color32::from_rgb(112, 198, 255));
            painter.line_segment([p(0.20, 0.30), p(0.82, 0.30)], st);
            painter.line_segment([p(0.64, 0.16), p(0.82, 0.30)], st);
            painter.line_segment([p(0.64, 0.44), p(0.82, 0.30)], st);
            let st2 = Stroke::new(1.4, Color32::from_rgb(240, 186, 78));
            painter.line_segment([p(0.80, 0.70), p(0.18, 0.70)], st2);
            painter.line_segment([p(0.36, 0.56), p(0.18, 0.70)], st2);
            painter.line_segment([p(0.36, 0.84), p(0.18, 0.70)], st2);
        }
        RibbonIcon::PointsReorder => {
            let dot = Color32::from_rgb(112, 198, 255);
            painter.circle_filled(p(0.24, 0.26), 2.1, Color32::from_rgb(104, 212, 174));
            painter.circle_filled(p(0.76, 0.30), 1.9, dot);
            painter.circle_filled(p(0.70, 0.78), 1.9, dot);
            painter.circle_filled(p(0.24, 0.74), 1.9, Color32::from_rgb(240, 186, 78));
            let st = Stroke::new(1.1, fg);
            painter.line_segment([p(0.30, 0.26), p(0.70, 0.30)], st);
            painter.line_segment([p(0.75, 0.36), p(0.70, 0.72)], st);
        }
        RibbonIcon::PointsFilter => {
            let pts = vec![
                p(0.16, 0.16),
                p(0.84, 0.16),
                p(0.58, 0.52),
                p(0.58, 0.84),
                p(0.42, 0.76),
                p(0.42, 0.52),
            ];
            painter.add(egui::Shape::closed_line(
                pts,
                Stroke::new(1.3, Color32::from_rgb(112, 198, 255)),
            ));
        }
        RibbonIcon::SegDelete => {
            painter.line_segment([p(0.12, 0.82), p(0.88, 0.18)], Stroke::new(1.5, fg));
            let x_st = Stroke::new(1.5, Color32::from_rgb(242, 118, 96));
            painter.line_segment([p(0.24, 0.20), p(0.52, 0.48)], x_st);
            painter.line_segment([p(0.52, 0.20), p(0.24, 0.48)], x_st);
        }
        RibbonIcon::SegMove => {
            painter.line_segment([p(0.14, 0.68), p(0.68, 0.16)], Stroke::new(1.4, fg));
            painter.line_segment(
                [p(0.34, 0.86), p(0.88, 0.34)],
                Stroke::new(1.4, Color32::from_rgb(112, 198, 255)),
            );
            painter.line_segment(
                [p(0.42, 0.42), p(0.62, 0.62)],
                Stroke::new(1.3, Color32::from_rgb(240, 186, 78)),
            );
        }
        RibbonIcon::SegRotate => {
            painter.line_segment([p(0.18, 0.76), p(0.82, 0.30)], Stroke::new(1.5, fg));
            painter.circle_filled(p(0.50, 0.53), 2.0, Color32::from_rgb(240, 186, 78));
            let arc = Stroke::new(1.2, Color32::from_rgb(104, 212, 174));
            painter.line_segment([p(0.70, 0.16), p(0.86, 0.30)], arc);
            painter.line_segment([p(0.86, 0.30), p(0.84, 0.52)], arc);
        }
        RibbonIcon::SegIntersectTrim => {
            painter.line_segment([p(0.14, 0.82), p(0.84, 0.18)], Stroke::new(1.4, fg));
            painter.line_segment(
                [p(0.16, 0.22), p(0.50, 0.50)],
                Stroke::new(1.5, Color32::from_rgb(112, 198, 255)),
            );
            painter.line_segment(
                [p(0.56, 0.56), p(0.84, 0.80)],
                Stroke::new(1.1, Color32::from_rgb(242, 118, 96)),
            );
            painter.circle_filled(p(0.50, 0.50), 2.1, Color32::from_rgb(240, 186, 78));
        }
        RibbonIcon::SegConnectToggle => {
            let col = if selected {
                Color32::from_rgb(104, 212, 174)
            } else {
                fg
            };
            painter.line_segment([p(0.14, 0.76), p(0.50, 0.36)], Stroke::new(1.5, col));
            painter.line_segment([p(0.50, 0.36), p(0.86, 0.76)], Stroke::new(1.5, col));
            painter.circle_filled(p(0.50, 0.36), 2.5, Color32::from_rgb(240, 186, 78));
        }
        RibbonIcon::SegGrade => {
            painter.line_segment(
                [p(0.12, 0.82), p(0.88, 0.82)],
                Stroke::new(1.1, Color32::from_rgb(140, 148, 160)),
            );
            painter.line_segment(
                [p(0.12, 0.82), p(0.86, 0.22)],
                Stroke::new(1.6, Color32::from_rgb(104, 212, 174)),
            );
            painter.line_segment(
                [p(0.86, 0.22), p(0.86, 0.82)],
                Stroke::new(1.1, Color32::from_rgb(240, 186, 78)),
            );
        }
        RibbonIcon::PolySplit => {
            let box_r = Rect::from_min_max(p(0.16, 0.16), p(0.84, 0.84));
            painter.rect_stroke(
                box_r,
                CornerRadius::same(1),
                Stroke::new(1.3, fg),
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [p(0.12, 0.58), p(0.88, 0.42)],
                Stroke::new(1.5, Color32::from_rgb(242, 132, 92)),
            );
        }
        RibbonIcon::PolyBounding => {
            let pts = vec![p(0.22, 0.22), p(0.78, 0.18), p(0.86, 0.76), p(0.18, 0.82)];
            painter.add(egui::Shape::closed_line(
                pts,
                Stroke::new(1.3, Color32::from_rgb(112, 198, 255)),
            ));
            painter.circle_filled(p(0.50, 0.50), 2.4, Color32::from_rgb(240, 186, 78));
        }
        RibbonIcon::PolyIntersect => {
            let c1 = p(0.38, 0.50);
            let c2 = p(0.62, 0.50);
            let rad = w.min(h) * 0.30;
            painter.circle_stroke(c1, rad, Stroke::new(1.2, fg));
            painter.circle_stroke(c2, rad, Stroke::new(1.2, fg));
            painter.circle_filled(p(0.50, 0.50), rad * 0.52, Color32::from_rgb(112, 198, 255));
        }
        RibbonIcon::PolyExclude => {
            let c1 = p(0.38, 0.50);
            let c2 = p(0.62, 0.50);
            let rad = w.min(h) * 0.30;
            painter.circle_filled(
                c1,
                rad * 0.85,
                Color32::from_rgba_unmultiplied(112, 198, 255, 160),
            );
            painter.circle_filled(c2, rad * 0.85, COL_RIBBON_BG);
            painter.circle_stroke(c1, rad, Stroke::new(1.2, fg));
            painter.circle_stroke(c2, rad, Stroke::new(1.2, Color32::from_rgb(242, 132, 92)));
        }
        RibbonIcon::PolyMerge => {
            let c1 = p(0.38, 0.50);
            let c2 = p(0.62, 0.50);
            let rad = w.min(h) * 0.30;
            let fill = Color32::from_rgba_unmultiplied(104, 212, 174, 145);
            painter.circle_filled(c1, rad, fill);
            painter.circle_filled(c2, rad, fill);
            painter.circle_stroke(c1, rad, Stroke::new(1.2, fg));
            painter.circle_stroke(c2, rad, Stroke::new(1.2, fg));
        }
        RibbonIcon::Poly3dToggle => {
            let col = if selected {
                Color32::from_rgb(112, 198, 255)
            } else {
                fg
            };
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "3D",
                egui::FontId::proportional(10.0),
                col,
            );
        }
        RibbonIcon::PolyDeleteOrigToggle => {
            let box_r = Rect::from_min_max(p(0.14, 0.18), p(0.68, 0.72));
            painter.rect_stroke(
                box_r,
                CornerRadius::same(1),
                Stroke::new(1.2, fg),
                egui::StrokeKind::Inside,
            );
            let x_col = if selected {
                Color32::from_rgb(242, 118, 96)
            } else {
                fg
            };
            let st = Stroke::new(1.5, x_col);
            painter.line_segment([p(0.52, 0.52), p(0.88, 0.88)], st);
            painter.line_segment([p(0.88, 0.52), p(0.52, 0.88)], st);
        }
        RibbonIcon::UtilRepair => {
            // Minescape-inspired two-tone eraser block
            let top = vec![p(0.46, 0.16), p(0.84, 0.42), p(0.64, 0.66), p(0.26, 0.40)];
            let bot = vec![p(0.26, 0.40), p(0.64, 0.66), p(0.48, 0.86), p(0.12, 0.60)];
            painter.add(egui::Shape::convex_polygon(
                top,
                Color32::from_rgb(76, 146, 214),
                Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                bot,
                Color32::from_rgb(218, 98, 86),
                Stroke::NONE,
            ));
            painter.line_segment([p(0.12, 0.88), p(0.88, 0.88)], Stroke::new(1.2, fg));
        }
        RibbonIcon::UtilSmooth => {
            let st = Stroke::new(1.6, Color32::from_rgb(112, 198, 255));
            let pts = [
                p(0.14, 0.78),
                p(0.26, 0.30),
                p(0.48, 0.24),
                p(0.62, 0.72),
                p(0.86, 0.22),
            ];
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], st);
            }
            painter.circle_filled(pts[0], 1.8, Color32::from_rgb(240, 186, 78));
            painter.circle_filled(pts[4], 1.8, Color32::from_rgb(240, 186, 78));
        }
        RibbonIcon::UtilClip => {
            let box_r = Rect::from_min_max(p(0.16, 0.16), p(0.76, 0.76));
            painter.rect_stroke(
                box_r,
                CornerRadius::same(1),
                Stroke::new(1.3, fg),
                egui::StrokeKind::Inside,
            );
            let cut = Stroke::new(1.4, Color32::from_rgb(242, 152, 74));
            painter.line_segment([p(0.50, 0.50), p(0.88, 0.88)], cut);
            painter.line_segment([p(0.88, 0.50), p(0.50, 0.88)], cut);
        }
        RibbonIcon::UtilBoundary => {
            painter.line_segment(
                [p(0.14, 0.44), p(0.86, 0.44)],
                Stroke::new(1.5, Color32::from_rgb(112, 198, 255)),
            );
            painter.line_segment([p(0.24, 0.84), p(0.66, 0.44)], Stroke::new(1.5, fg));
            painter.line_segment(
                [p(0.66, 0.44), p(0.82, 0.20)],
                Stroke::new(1.1, Color32::from_rgb(140, 148, 160)),
            );
            painter.circle_filled(p(0.66, 0.44), 2.1, Color32::from_rgb(240, 186, 78));
        }
    }
}

fn show_home_selection_ribbon_group(ui: &mut egui::Ui, state: &mut AppState, busy: bool) {
    let open_lasso_settings = ribbon_group_with_launcher(
        ui,
        "Selection",
        "Lasso Settings: configure Lasso point filtering and Minimum Deviation",
        |ui| {
            if busy {
                ui.disable();
            }
            // 1. Select Similar (active when at least 1 reference element is selected)
            let has_ref_sel = !state.element_inspect.selected_elements.is_empty();
            let select_similar_tip = if has_ref_sel {
                "Select Similar: add elements with matching attributes to the selection set"
            } else {
                "Select Similar: select at least one reference element first"
            };
            if ribbon_large_button_w(
                ui,
                RibbonIcon::SelectSimilar,
                "Select\nSimilar",
                48.0,
                has_ref_sel,
                state.selection.show_select_similar_dialog,
                select_similar_tip,
            )
            .clicked()
            {
                state.open_select_similar_dialog();
            }

            // 2. Filter (floating non-modal Filter form)
            if ribbon_large_button_w(
                ui,
                RibbonIcon::SelectionFilter,
                "Filter",
                42.0,
                true,
                state.selection.show_filter_window,
                "Filter: open non-modal Selection Filter & Selection Set manager",
            )
            .clicked()
            {
                state.selection.show_filter_window = !state.selection.show_filter_window;
            }

            // 3. Lasso ▾ (split button)
            let lasso_active = matches!(
                state.interaction_mode,
                InteractionMode::LassoSelect
                    | InteractionMode::PolygonFence
                    | InteractionMode::PolygonElementFence
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if ribbon_split_top_button(
                    ui,
                    RibbonIcon::LassoSelect,
                    48.0,
                    lasso_active,
                    "Lasso Selection: free-hand 2D screen-space lasso (Q/Esc to exit)",
                )
                .clicked()
                {
                    if state.interaction_mode == InteractionMode::LassoSelect {
                        state.cancel_selection_mode();
                    } else {
                        state.start_lasso_selection();
                    }
                }
                ui.menu_button(RichText::new("Lasso ▾").size(11.0), |ui| {
                    const LASSO_MENU_W: f32 = 178.0;
                    ui.set_width(LASSO_MENU_W);
                    if menu_text_row(ui, "Lasso Selection", LASSO_MENU_W, true) {
                        ui.close();
                        state.start_lasso_selection();
                    }
                    if menu_text_row(ui, "Polygon Fence", LASSO_MENU_W, true) {
                        ui.close();
                        state.start_polygon_fence();
                    }
                    if menu_text_row(ui, "Polygon Element Fence", LASSO_MENU_W, true) {
                        ui.close();
                        state.start_polygon_element_fence();
                    }
                    ui.separator();
                    let has_sel = !state.element_inspect.selected_elements.is_empty();
                    if menu_text_row(ui, "Clear Selection", LASSO_MENU_W, has_sel) {
                        ui.close();
                        state.clear_viewport_selection();
                    }
                    let has_last = !state.selection.last_selection.is_empty();
                    if menu_text_row(
                        ui,
                        "Revert to Last Selection",
                        LASSO_MENU_W,
                        has_last || has_sel,
                    ) {
                        ui.close();
                        state.revert_to_last_selection();
                    }
                    ui.separator();
                    ui.checkbox(&mut state.selection.fence_mode.inside, "Inside");
                    ui.checkbox(&mut state.selection.fence_mode.crossing, "Crossing");
                });
            });

            // 4. Find Elements ▾ (SEL4: Find by Name/Group/Metadata + Edit Metadata)
            let find_active = state.selection.find_elements_dialog.open
                || state.selection.set_metadata_dialog.open;
            let in_edit_session = state.is_edit_session_active();
            let has_cad_layers = !state.boundaries.is_empty();
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if ribbon_split_top_button(
                    ui,
                    RibbonIcon::FindElements,
                    56.0,
                    find_active,
                    "Find Elements by Metadata (read-only across loaded visible CAD layers)",
                )
                .clicked()
                {
                    state.open_find_elements_dialog(None);
                }
                ui.menu_button(RichText::new("Find ▾").size(11.0), |ui| {
                    const FIND_MENU_W: f32 = 164.0;
                    ui.set_width(FIND_MENU_W);
                    if menu_text_row(ui, "Find by Name", FIND_MENU_W, has_cad_layers) {
                        ui.close();
                        state.open_find_elements_dialog(Some(crate::state::METADATA_KEY_NAME));
                    }
                    if menu_text_row(ui, "Find by Group", FIND_MENU_W, has_cad_layers) {
                        ui.close();
                        state.open_find_elements_dialog(Some(crate::state::METADATA_KEY_GROUP));
                    }
                    if menu_text_row(ui, "Find by Metadata", FIND_MENU_W, has_cad_layers) {
                        ui.close();
                        state.open_find_elements_dialog(None);
                    }
                    ui.separator();
                    let edit_tip = "Requires an active Edit Session on a .hvxgrp layer";
                    let add_name_resp = ui
                        .add_enabled(
                            in_edit_session,
                            egui::Button::new("Add Name Value")
                                .min_size(egui::vec2(FIND_MENU_W, 20.0)),
                        )
                        .on_disabled_hover_text(edit_tip);
                    if add_name_resp.clicked() {
                        ui.close();
                        if let Err(err) = state
                            .open_set_metadata_dialog(crate::state::SetMetadataDialogKind::Name)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    let add_group_resp = ui
                        .add_enabled(
                            in_edit_session,
                            egui::Button::new("Add Group Value")
                                .min_size(egui::vec2(FIND_MENU_W, 20.0)),
                        )
                        .on_disabled_hover_text(edit_tip);
                    if add_group_resp.clicked() {
                        ui.close();
                        if let Err(err) = state
                            .open_set_metadata_dialog(crate::state::SetMetadataDialogKind::Group)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    let add_meta_resp = ui
                        .add_enabled(
                            in_edit_session,
                            egui::Button::new("Add Metadata")
                                .min_size(egui::vec2(FIND_MENU_W, 20.0)),
                        )
                        .on_disabled_hover_text(edit_tip);
                    if add_meta_resp.clicked() {
                        ui.close();
                        if let Err(err) = state
                            .open_set_metadata_dialog(crate::state::SetMetadataDialogKind::Custom)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                });
            });

            // 5. Hide ▾ (split button)
            let hide_active = matches!(
                state.interaction_mode,
                InteractionMode::PickHideLayer | InteractionMode::PickRemoveLayer
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if ribbon_split_top_button(
                    ui,
                    RibbonIcon::HideElements,
                    46.0,
                    hide_active,
                    "Hide: hide selected elements for this session (non-destructive)",
                )
                .clicked()
                {
                    state.hide_selected_elements();
                }
                ui.menu_button(RichText::new("Hide ▾").size(11.0), |ui| {
                    const HIDE_MENU_W: f32 = 140.0;
                    ui.set_width(HIDE_MENU_W);
                    let has_sel = !state.element_inspect.selected_elements.is_empty();
                    if menu_text_row(ui, "Hide", HIDE_MENU_W, has_sel) {
                        ui.close();
                        state.hide_selected_elements();
                    }
                    if menu_text_row(ui, "Hide Layer", HIDE_MENU_W, !state.boundaries.is_empty()) {
                        ui.close();
                        if let Err(err) = state.hide_layer_from_selection_or_pick() {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(
                        ui,
                        "Remove Layer",
                        HIDE_MENU_W,
                        !state.boundaries.is_empty(),
                    ) {
                        ui.close();
                        if let Err(err) = state.remove_layer_from_selection_or_pick() {
                            state.last_error = Some(err.to_string());
                        }
                    }
                });
            });

            // 6. Show ▾ (split button)
            let show_active = state.interaction_mode == InteractionMode::PickVisible;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if ribbon_split_top_button(
                    ui,
                    RibbonIcon::ShowElements,
                    48.0,
                    show_active,
                    "Show: isolate only the currently selected elements",
                )
                .clicked()
                {
                    state.show_only_selected_elements();
                }
                ui.menu_button(RichText::new("Show ▾").size(11.0), |ui| {
                    const SHOW_MENU_W: f32 = 140.0;
                    ui.set_width(SHOW_MENU_W);
                    let has_sel = !state.element_inspect.selected_elements.is_empty();
                    if menu_text_row(ui, "Show", SHOW_MENU_W, has_sel) {
                        ui.close();
                        state.show_only_selected_elements();
                    }
                    let has_hidden = !state.selection.hidden_elements.is_empty();
                    if menu_text_row(ui, "Pick Visible", SHOW_MENU_W, has_hidden) {
                        ui.close();
                        state.start_pick_visible_mode();
                    }
                    if menu_text_row(ui, "All Visible", SHOW_MENU_W, has_hidden) {
                        ui.close();
                        state.all_visible_elements();
                    }
                });
            });
        },
    );

    if open_lasso_settings {
        state.selection.show_lasso_settings_dialog = true;
    }
}

fn rgba_to_color32(rgba: [f32; 4]) -> Color32 {
    Color32::from_rgb(
        (rgba[0].clamp(0.0, 1.0) * 255.0) as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0) as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0) as u8,
    )
}

fn show_edit_style_ribbon_group(ui: &mut egui::Ui, state: &mut AppState, busy: bool) {
    ribbon_group(ui, "Style", |ui| {
        let enabled = !busy;
        ui.spacing_mut().item_spacing.x = 2.0;

        // Column 1: Colour swatch ▾, Fill Pattern ▾, Line Style ▾
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            let active_col = state.draw.active_attributes.color;
            let sw_col = active_col
                .map(rgba_to_color32)
                .unwrap_or(Color32::from_rgb(130, 136, 148));
            let col_tip = if active_col.is_some() {
                "Colour: change colour for selected element(s) or set active draw colour"
            } else {
                "Colour (ByLayer): change colour for selected element(s) or set active draw colour"
            };
            ribbon_color_swatch_menu(
                ui,
                "edit_style_color_menu",
                sw_col,
                "Colour",
                58.0,
                enabled,
                col_tip,
                |ui| {
                    ui.set_min_width(184.0);
                    if ui
                        .selectable_label(active_col.is_none(), "ByLayer (Default)")
                        .clicked()
                    {
                        ui.close();
                        if let Err(err) = state.apply_home_edit_color(None) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    ui.separator();
                    ui.small("Standard Colours:");
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 4.0);
                        for &(name, rgba) in STANDARD_CAD_COLORS {
                            let c = rgba_to_color32(rgba);
                            let (r, resp) =
                                ui.allocate_exact_size(EguiVec2::splat(16.0), Sense::click());
                            ui.painter().rect_filled(r, CornerRadius::same(2), c);
                            ui.painter().rect_stroke(
                                r,
                                CornerRadius::same(2),
                                Stroke::new(1.0, Color32::from_gray(90)),
                                egui::StrokeKind::Inside,
                            );
                            if resp.on_hover_text(name).clicked() {
                                ui.close();
                                if let Err(err) = state.apply_home_edit_color(Some(rgba)) {
                                    state.last_error = Some(err.to_string());
                                }
                            }
                        }
                    });
                    if !state.project_settings.custom_colors.is_empty() {
                        ui.separator();
                        ui.small("Custom Colours:");
                        let custom = state.project_settings.custom_colors.clone();
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 4.0);
                            for (idx, rgba) in custom.into_iter().enumerate() {
                                let c = rgba_to_color32(rgba);
                                let (r, resp) =
                                    ui.allocate_exact_size(EguiVec2::splat(16.0), Sense::click());
                                ui.painter().rect_filled(r, CornerRadius::same(2), c);
                                ui.painter().rect_stroke(
                                    r,
                                    CornerRadius::same(2),
                                    Stroke::new(1.0, Color32::from_gray(95)),
                                    egui::StrokeKind::Inside,
                                );
                                if resp
                                    .on_hover_text(format!("Custom Colour #{}", idx + 1))
                                    .clicked()
                                {
                                    ui.close();
                                    if let Err(err) = state.apply_home_edit_color(Some(rgba)) {
                                        state.last_error = Some(err.to_string());
                                    }
                                }
                            }
                        });
                    }
                    ui.separator();
                    if ui.button("Add Custom Colours...").clicked() {
                        ui.close();
                        state.draw.home_edit_dialog = HomeEditDialogKind::CustomColors;
                    }
                },
            );

            let cur_fill = state
                .draw
                .active_attributes
                .fill_pattern
                .unwrap_or(CadFillPattern::None);
            let fill_tip = format!(
                "Fill Pattern ({}): change fill/hatch pattern for selected or new polygons",
                cur_fill.display_label()
            );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_style_fill_menu",
                RibbonIcon::StyleFill,
                "Fill",
                58.0,
                cur_fill != CadFillPattern::None,
                enabled,
                &fill_tip,
                |ui| {
                    ui.set_min_width(132.0);
                    for fp in CadFillPattern::ALL {
                        if ui
                            .selectable_label(cur_fill == fp, fp.display_label())
                            .clicked()
                        {
                            ui.close();
                            let val = if fp == CadFillPattern::None {
                                None
                            } else {
                                Some(fp)
                            };
                            if let Err(err) = state.apply_home_edit_fill_pattern(val) {
                                state.last_error = Some(err.to_string());
                            }
                        }
                    }
                },
            );

            let cur_lt = state
                .draw
                .active_attributes
                .linetype_name
                .as_deref()
                .unwrap_or("ByLayer");
            let lt_tip = format!(
                "Line Style ({cur_lt}): change dash pattern for selected element(s) or new lines"
            );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_style_linetype_menu",
                RibbonIcon::StyleLineStyle,
                "Style",
                58.0,
                state.draw.active_attributes.linetype_name.is_some(),
                enabled,
                &lt_tip,
                |ui| {
                    ui.set_min_width(132.0);
                    if ui
                        .selectable_label(
                            state.draw.active_attributes.linetype_name.is_none(),
                            "ByLayer",
                        )
                        .clicked()
                    {
                        ui.close();
                        if let Err(err) = state.apply_home_edit_linetype(None) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    for lt in STANDARD_LINESTYLES {
                        let lbl = lt.display_label();
                        if ui
                            .selectable_label(
                                state.draw.active_attributes.linetype_name.as_deref() == Some(lbl),
                                lbl,
                            )
                            .clicked()
                        {
                            ui.close();
                            if let Err(err) = state.apply_home_edit_linetype(Some(lt.clone())) {
                                state.last_error = Some(err.to_string());
                            }
                        }
                    }
                },
            );
        });

        // Column 2: Line Weight ▾, Marker ▾, Reset + Settings ▾
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            let cur_lw = state.draw.active_attributes.lineweight_mm;
            let lw_tip = cur_lw.map_or_else(
                || "Line Weight (ByLayer): change stroke weight for selected or new lines".into(),
                |w| format!("Line Weight ({w:.2} mm): change stroke weight for selected or new lines"),
            );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_style_weight_menu",
                RibbonIcon::StyleLineWeight,
                "Weight",
                60.0,
                cur_lw.is_some(),
                enabled,
                &lw_tip,
                |ui| {
                    ui.set_min_width(116.0);
                    if ui.selectable_label(cur_lw.is_none(), "ByLayer").clicked() {
                        ui.close();
                        if let Err(err) = state.apply_home_edit_lineweight(None) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    for &w in STANDARD_LINEWEIGHTS_MM {
                        let sel = cur_lw.is_some_and(|v| (v - w).abs() < 1e-3);
                        if ui.selectable_label(sel, format!("{w:.2} mm")).clicked() {
                            ui.close();
                            if let Err(err) = state.apply_home_edit_lineweight(Some(w)) {
                                state.last_error = Some(err.to_string());
                            }
                        }
                    }
                },
            );

            let cur_mk = state
                .draw
                .active_attributes
                .marker
                .unwrap_or(CadMarkerStyle::Dot);
            let mk_tip = format!(
                "Marker ({}): change point symbol style for selected or new points",
                cur_mk.display_label()
            );
            ribbon_compact_icon_label_menu(
                ui,
                "edit_style_marker_menu",
                RibbonIcon::StyleMarker,
                "Marker",
                60.0,
                state.draw.active_attributes.marker.is_some(),
                enabled,
                &mk_tip,
                |ui| {
                    ui.set_min_width(126.0);
                    for mk in CadMarkerStyle::ALL {
                        if ui
                            .selectable_label(cur_mk == mk, mk.display_label())
                            .clicked()
                        {
                            ui.close();
                            let val = if mk == CadMarkerStyle::Dot {
                                None
                            } else {
                                Some(mk)
                            };
                            if let Err(err) = state.apply_home_edit_marker(val) {
                                state.last_error = Some(err.to_string());
                            }
                        }
                    }
                },
            );

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if ribbon_compact_icon_label_button(
                    ui,
                    RibbonIcon::StyleReset,
                    "Reset",
                    42.0,
                    false,
                    enabled,
                    "Reset: reset selected element(s) to default design attributes (or active Draw style)",
                ) {
                    if let Err(err) = state.apply_home_edit_reset() {
                        state.last_error = Some(err.to_string());
                    }
                }
                let popup_id = ui.make_persistent_id("edit_style_settings_menu");
                let (rect, resp) =
                    ui.allocate_exact_size(EguiVec2::new(16.0, RIBBON_ROW_H), Sense::click());
                let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
                if ui.is_rect_visible(rect) {
                    let (bg, border) = if is_open {
                        (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
                    } else if resp.hovered() && enabled {
                        (COL_HOVER_BG, Stroke::new(1.0, COL_RIBBON_BORDER))
                    } else {
                        (Color32::TRANSPARENT, Stroke::NONE)
                    };
                    ui.painter().rect(
                        rect,
                        CornerRadius::same(2),
                        bg,
                        border,
                        egui::StrokeKind::Inside,
                    );
                    let fg = if enabled {
                        Color32::from_rgb(228, 232, 238)
                    } else {
                        Color32::from_rgb(112, 118, 128)
                    };
                    let icon_rect =
                        Rect::from_center_size(rect.center(), EguiVec2::splat(13.0));
                    paint_ribbon_icon(
                        ui.painter(),
                        icon_rect,
                        RibbonIcon::StyleSettings,
                        fg,
                        is_open,
                    );
                }
                let resp = resp.on_hover_text("Default Settings & Add Custom Colours (up to 50)");
                egui::Popup::menu(&resp).id(popup_id).show(|ui| {
                    ui.set_min_width(165.0);
                    if ui.button("Default Settings...").clicked() {
                        ui.close();
                        state.draw.default_settings_draft =
                            Some(state.project_settings.default_design_attributes.clone());
                        state.draw.home_edit_dialog = HomeEditDialogKind::DefaultSettings;
                    }
                    if ui.button("Add Custom Colours...").clicked() {
                        ui.close();
                        state.draw.home_edit_dialog = HomeEditDialogKind::CustomColors;
                    }
                });
            });
        });
    });
}

fn show_home_draw_ribbon_group(ui: &mut egui::Ui, state: &mut AppState, busy: bool) {
    ribbon_group(ui, "Draw", |ui| {
        let is_draw_mode = state.interaction_mode == InteractionMode::Draw;
        let active_tool = if is_draw_mode {
            state.draw.active_tool
        } else {
            None
        };

        // Large Line button
        if ribbon_large_button_w(
            ui,
            RibbonIcon::DrawLineLarge,
            "Line",
            44.0,
            active_tool == Some(DrawTool::Line),
            !busy,
            "Draw Line (open multi-segment polyline in active CAD layer)",
        )
        .clicked()
        {
            if let Err(err) = state.activate_draw_tool(DrawTool::Line) {
                state.last_error = Some(err.to_string());
            }
        }

        // Large Polygon button
        if ribbon_large_button_w(
            ui,
            RibbonIcon::DrawPolygonLarge,
            "Polygon",
            52.0,
            active_tool == Some(DrawTool::Polygon),
            !busy,
            "Draw Polygon (closed multi-vertex polygon in active CAD layer)",
        )
        .clicked()
        {
            if let Err(err) = state.activate_draw_tool(DrawTool::Polygon) {
                state.last_error = Some(err.to_string());
            }
        }

        // Bordered 5-column × 3-row gallery box with ▲ / ▼ scroll buttons (Minescape layout)
        ui.vertical(|ui| {
            ui.add_space(5.0);
            egui::Frame::NONE
                .fill(COL_INPUT_BG)
                .stroke(Stroke::new(1.0, COL_RIBBON_BORDER))
                .corner_radius(CornerRadius::same(2))
                .inner_margin(Margin::same(1))
                .show(ui, |ui| {
                    ui.spacing_mut().interact_size.y = 14.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = EguiVec2::new(2.0, 0.0);

                        // 5 columns × 3 visible rows (19×15 px cells, fits RIBBON_CONTROLS_H)
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing = EguiVec2::new(0.0, 1.0);
                            let top_row = state.draw.gallery_scroll_row.min(1);
                            for vis_row in 0..3 {
                                let row_idx = top_row + vis_row;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = EguiVec2::new(1.0, 0.0);
                                    for col in 0..5 {
                                        let idx = row_idx * 5 + col;
                                        if let Some(&tool) = DrawTool::GALLERY_ORDER.get(idx) {
                                            let selected = active_tool == Some(tool);
                                            if draw_gallery_icon_button(ui, tool, selected, !busy) {
                                                if let Err(err) = state.activate_draw_tool(tool) {
                                                    state.last_error = Some(err.to_string());
                                                }
                                            }
                                        } else {
                                            let _ = ui.allocate_exact_size(
                                                EguiVec2::new(19.0, 15.0),
                                                Sense::hover(),
                                            );
                                        }
                                    }
                                });
                            }
                        });

                        // Vertical ▲ / ▼ scroll arrows on right edge of gallery
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing = EguiVec2::new(0.0, 1.0);
                            let up_enabled = state.draw.gallery_scroll_row > 0;
                            if draw_gallery_arrow_button(ui, true, up_enabled) {
                                state.draw.gallery_scroll_row =
                                    state.draw.gallery_scroll_row.saturating_sub(1);
                            }
                            let down_enabled = state.draw.gallery_scroll_row == 0;
                            if draw_gallery_arrow_button(ui, false, down_enabled) {
                                state.draw.gallery_scroll_row = 1;
                            }
                        });
                    });
                });
        });
    });
}

fn draw_gallery_arrow_button(ui: &mut egui::Ui, up: bool, enabled: bool) -> bool {
    let size = EguiVec2::new(12.0, 22.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let bg = if enabled && resp.hovered() {
            COL_HOVER_BG
        } else {
            Color32::from_rgb(36, 39, 45)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(1), bg);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(1),
            Stroke::new(0.8, COL_RIBBON_BORDER),
            egui::StrokeKind::Inside,
        );
        let fg = if enabled {
            Color32::from_rgb(205, 212, 222)
        } else {
            Color32::from_rgb(96, 102, 112)
        };
        let c = rect.center();
        let dy = if up { -2.0 } else { 2.0 };
        let st = Stroke::new(1.3, fg);
        ui.painter().line_segment(
            [Pos2::new(c.x - 3.0, c.y - dy), Pos2::new(c.x, c.y + dy)],
            st,
        );
        ui.painter().line_segment(
            [Pos2::new(c.x, c.y + dy), Pos2::new(c.x + 3.0, c.y - dy)],
            st,
        );
    }
    enabled && resp.clicked()
}

fn draw_gallery_icon_button(
    ui: &mut egui::Ui,
    tool: DrawTool,
    selected: bool,
    enabled: bool,
) -> bool {
    let size = EguiVec2::new(19.0, 15.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let bg = if selected {
            COL_ACTIVE_BG
        } else if enabled && resp.hovered() {
            COL_HOVER_BG
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, CornerRadius::same(2), bg);
        if selected {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(2),
                Stroke::new(1.0, COL_ACTIVE_STROKE),
                egui::StrokeKind::Inside,
            );
        }
        let fg = if !enabled {
            Color32::from_rgb(100, 105, 114)
        } else if selected {
            Color32::WHITE
        } else {
            Color32::from_rgb(220, 226, 234)
        };
        paint_draw_gallery_icon(
            ui.painter(),
            rect.shrink2(EguiVec2::new(3.0, 2.0)),
            tool,
            fg,
        );
    }
    let resp = resp.on_hover_text(tool.label());
    enabled && resp.clicked()
}

fn paint_draw_gallery_icon(painter: &egui::Painter, r: Rect, tool: DrawTool, fg: Color32) {
    let p = |nx: f32, ny: f32| Pos2::new(r.left() + nx * r.width(), r.top() + ny * r.height());
    let st = Stroke::new(1.15, fg);
    let dot_r = 1.4;
    match tool {
        DrawTool::Text => {
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "A",
                egui::FontId::proportional(12.5),
                fg,
            );
        }
        DrawTool::Point => {
            for pt in [p(0.22, 0.25), p(0.75, 0.20), p(0.28, 0.78), p(0.72, 0.65)] {
                painter.circle_filled(pt, 1.5, fg);
            }
        }
        DrawTool::Line => {
            let a = p(0.16, 0.84);
            let b = p(0.84, 0.16);
            painter.line_segment([a, b], st);
            painter.circle_filled(a, dot_r, fg);
            painter.circle_filled(b, dot_r, fg);
        }
        DrawTool::Polygon => {
            let pts = [
                p(0.18, 0.16),
                p(0.82, 0.16),
                p(0.54, 0.50),
                p(0.82, 0.84),
                p(0.18, 0.84),
            ];
            for i in 0..pts.len() {
                painter.line_segment([pts[i], pts[(i + 1) % pts.len()]], st);
            }
        }
        DrawTool::Rectangle => {
            let rect = Rect::from_min_max(p(0.15, 0.20), p(0.85, 0.80));
            painter.rect_stroke(rect, CornerRadius::ZERO, st, egui::StrokeKind::Middle);
            painter.circle_filled(rect.left_bottom(), dot_r, fg);
            painter.circle_filled(rect.right_top(), dot_r, fg);
        }
        DrawTool::Parallelogram => {
            let pts = [p(0.30, 0.24), p(0.88, 0.24), p(0.70, 0.78), p(0.12, 0.78)];
            for i in 0..4 {
                painter.line_segment([pts[i], pts[(i + 1) % 4]], st);
            }
        }
        DrawTool::Arc => {
            let pts = [p(0.18, 0.82), p(0.24, 0.48), p(0.46, 0.26), p(0.82, 0.18)];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], st);
            }
            painter.circle_filled(pts[0], dot_r, fg);
            painter.circle_filled(pts[3], dot_r, fg);
        }
        DrawTool::Spline => {
            let pts = [
                p(0.15, 0.82),
                p(0.28, 0.34),
                p(0.50, 0.52),
                p(0.72, 0.68),
                p(0.85, 0.20),
            ];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], st);
            }
            painter.circle_filled(pts[0], dot_r, fg);
            painter.circle_filled(pts[4], dot_r, fg);
        }
        DrawTool::RegularPolygon => {
            let c = r.center();
            let rad = r.width().min(r.height()) * 0.44;
            let mut pts = Vec::with_capacity(5);
            for i in 0..5 {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * (i as f32) / 5.0;
                pts.push(Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin()));
            }
            for i in 0..5 {
                painter.line_segment([pts[i], pts[(i + 1) % 5]], st);
            }
        }
        DrawTool::CircleCenter => {
            let c = r.center();
            let rad = r.width().min(r.height()) * 0.44;
            painter.circle_stroke(c, rad, st);
            painter.circle_filled(c, dot_r, fg);
        }
        DrawTool::Circle3Pt => {
            let c = r.center();
            let rad = r.width().min(r.height()) * 0.44;
            painter.circle_stroke(c, rad, st);
            for deg in [-135.0_f32, -15.0, 105.0] {
                let a = deg.to_radians();
                painter.circle_filled(
                    Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin()),
                    dot_r,
                    fg,
                );
            }
        }
        DrawTool::ConcentricCircles => {
            let c = r.center();
            let rad = r.width().min(r.height()) * 0.44;
            painter.circle_stroke(c, rad, st);
            painter.circle_stroke(c, rad * 0.56, st);
        }
    }
}

fn paint_orientation_cube(painter: &egui::Painter, r: Rect, orient: ViewOrientation, fg: Color32) {
    let w = r.width();
    let h = r.height();
    let p = |nx: f32, ny: f32| Pos2::new(r.left() + nx * w, r.top() + ny * h);

    let top = p(0.50, 0.04);
    let right_top = p(0.94, 0.27);
    let center = p(0.50, 0.50);
    let left_top = p(0.06, 0.27);
    let right_bot = p(0.94, 0.73);
    let bottom = p(0.50, 0.96);
    let left_bot = p(0.06, 0.73);

    let hi = Color32::from_rgba_unmultiplied(245, 248, 252, 220);
    let soft = Color32::from_rgba_unmultiplied(220, 228, 238, 95);

    match orient {
        ViewOrientation::Top => {
            painter.add(egui::Shape::convex_polygon(
                vec![top, right_top, center, left_top],
                hi,
                Stroke::NONE,
            ));
        }
        ViewOrientation::Bottom => {
            painter.add(egui::Shape::convex_polygon(
                vec![center, right_bot, bottom, left_bot],
                hi,
                Stroke::NONE,
            ));
        }
        ViewOrientation::Left | ViewOrientation::Front => {
            painter.add(egui::Shape::convex_polygon(
                vec![left_top, center, bottom, left_bot],
                hi,
                Stroke::NONE,
            ));
        }
        ViewOrientation::Right | ViewOrientation::Back => {
            painter.add(egui::Shape::convex_polygon(
                vec![center, right_top, right_bot, bottom],
                hi,
                Stroke::NONE,
            ));
        }
        ViewOrientation::Ne | ViewOrientation::Nw | ViewOrientation::Se | ViewOrientation::Sw => {
            painter.add(egui::Shape::convex_polygon(
                vec![top, right_top, center, left_top],
                soft,
                Stroke::NONE,
            ));
            let corner = match orient {
                ViewOrientation::Ne => right_top,
                ViewOrientation::Nw => left_top,
                ViewOrientation::Se => right_bot,
                ViewOrientation::Sw => left_bot,
                _ => center,
            };
            painter.circle_filled(corner, (w.min(h) * 0.16).max(2.0), hi);
        }
    }

    let outline = Stroke::new(1.15, fg);
    painter.line_segment([top, right_top], outline);
    painter.line_segment([right_top, right_bot], outline);
    painter.line_segment([right_bot, bottom], outline);
    painter.line_segment([bottom, left_bot], outline);
    painter.line_segment([left_bot, left_top], outline);
    painter.line_segment([left_top, top], outline);
    painter.line_segment([left_top, center], outline);
    painter.line_segment([right_top, center], outline);
    painter.line_segment([center, bottom], outline);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ribbon_panel_stays_compact_and_does_not_expand_vertically() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        let mut ribbon_height = 0.0_f32;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                EguiVec2::new(1440.0, 900.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let resp = egui::Panel::top("havex_ribbon_test")
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let _ = show_ribbon(ui, &mut state);
                });
            ribbon_height = resp.response.rect.height();
        });
        out.textures_delta.clear();
        assert!(
            ribbon_height > 70.0 && ribbon_height < 130.0,
            "expected compact ribbon height (~105 px), got {ribbon_height}"
        );
    }

    fn collect_divider_xs(shapes: &[egui::epaint::ClippedShape]) -> Vec<f32> {
        let mut xs = Vec::new();
        for clipped in shapes {
            if let egui::Shape::LineSegment { points, stroke } = &clipped.shape {
                if stroke.color == COL_DIVIDER && (points[0].x - points[1].x).abs() < 0.01 {
                    xs.push(points[0].x);
                }
            }
        }
        xs.sort_by(f32::total_cmp);
        xs
    }

    #[test]
    fn ribbon_dividers_do_not_shift_on_hover() {
        let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(1440.0, 900.0));

        for (tab, min_dividers) in [
            (RibbonTab::Home, 7usize),
            (RibbonTab::Edit, 8usize),
            (RibbonTab::Analyse, 3usize),
        ] {
            let ctx = egui::Context::default();
            let mut state = AppState::new();
            state.active_ribbon_tab = tab;

            // Warm up 2 idle frames so layout settles.
            let mut baseline_xs = Vec::new();
            for _ in 0..2 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        egui::Panel::top("havex_ribbon_hover_test")
                            .frame(egui::Frame::NONE)
                            .show(ui, |ui| {
                                let _ = show_ribbon(ui, &mut state);
                            });
                    },
                );
                baseline_xs = collect_divider_xs(&out.shapes);
                out.textures_delta.clear();
            }
            assert!(
                baseline_xs.len() >= min_dividers,
                "tab {:?}: expected >= {min_dividers} section dividers, found {}",
                tab,
                baseline_xs.len()
            );

            // Sweep hover across all ribbon controls (top & bottom rows of the command strip).
            for y in [44.0_f32, 66.0_f32, 82.0_f32] {
                for step in 0..45 {
                    let x = 12.0 + (step as f32) * 18.0;
                    let mut out = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events: vec![egui::Event::PointerMoved(Pos2::new(x, y))],
                            ..Default::default()
                        },
                        |ui| {
                            egui::Panel::top("havex_ribbon_hover_test")
                                .frame(egui::Frame::NONE)
                                .show(ui, |ui| {
                                    let _ = show_ribbon(ui, &mut state);
                                });
                        },
                    );
                    let xs = collect_divider_xs(&out.shapes);
                    out.textures_delta.clear();
                    assert_eq!(
                        xs.len(),
                        baseline_xs.len(),
                        "tab {:?}: divider count changed at hover ({x}, {y})",
                        tab
                    );
                    for (idx, (a, b)) in baseline_xs.iter().zip(xs.iter()).enumerate() {
                        assert!(
                            (a - b).abs() < 0.01,
                            "tab {:?}: divider #{idx} shifted from {a} to {b} when hovering ({x}, {y})",
                            tab
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bookmarks_menu_stays_compact_and_keeps_visible_cursor_on_text_hover() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        assert!(state.save_camera_bookmark("Pit Overview"));
        let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(1440.0, 900.0));

        // Frame 1: measure popup width and capture TextEdit center.
        let mut menu_rect = Rect::NOTHING;
        let mut input_center = Pos2::ZERO;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let area_resp = egui::Area::new(egui::Id::unique("views_menu_test_area"))
                    .fixed_pos(Pos2::new(100.0, 100.0))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            let mut action = RibbonAction::default();
                            show_bookmarks_menu(ui, &mut state, false, &mut action);
                            input_center =
                                ui.min_rect().center_bottom() - EguiVec2::new(30.0, 38.0);
                        });
                    });
                menu_rect = area_resp.response.rect;
            },
        );
        out.textures_delta.clear();
        assert!(
            menu_rect.width() <= 275.0,
            "Views dropdown width expanded too wide: {}",
            menu_rect.width()
        );

        // Frame 2: hover over the TextEdit and verify cursor does not become dark I-beam Text cursor.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::PointerMoved(input_center)],
                ..Default::default()
            },
            |ui| {
                egui::Area::new(egui::Id::unique("views_menu_test_area"))
                    .fixed_pos(Pos2::new(100.0, 100.0))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            let mut action = RibbonAction::default();
                            show_bookmarks_menu(ui, &mut state, false, &mut action);
                        });
                    });
            },
        );
        out.textures_delta.clear();
        assert_ne!(
            out.platform_output.cursor_icon,
            egui::CursorIcon::Text,
            "hovering bookmark name input should not switch to invisible dark-theme I-beam cursor"
        );
    }

    #[test]
    fn ribbon_group_order_home_and_edit() {
        let collect_captions = |tab: RibbonTab| -> Vec<String> {
            let ctx = egui::Context::default();
            let mut state = AppState::new();
            state.active_ribbon_tab = tab;
            let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(3200.0, 200.0));
            let mut items: Vec<(f32, String)> = Vec::new();
            for _ in 0..2 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        egui::Panel::top("havex_ribbon_order_test")
                            .frame(egui::Frame::NONE)
                            .show(ui, |ui| {
                                let _ = show_ribbon(ui, &mut state);
                            });
                    },
                );
                items.clear();
                for clipped in &out.shapes {
                    if let egui::Shape::Text(t) = &clipped.shape {
                        let is_caption = t.pos.y > 75.0
                            && t.galley.job.sections.first().is_some_and(|s| {
                                s.format.color == COL_CAPTION
                                    && (s.format.font_id.size - 10.0).abs() < 0.1
                            });
                        if is_caption {
                            items.push((t.pos.x, t.galley.text().to_string()));
                        }
                    }
                }
                out.textures_delta.clear();
            }
            items.sort_by(|a, b| a.0.total_cmp(&b.0));
            items.into_iter().map(|(_, s)| s).collect()
        };

        assert_eq!(
            collect_captions(RibbonTab::Home),
            vec![
                "New",
                "Snap",
                "Graphics",
                "View",
                "Selection",
                "Draw",
                "Data",
                "Slicing",
                "Export",
                "Panels",
            ]
        );

        assert_eq!(
            collect_captions(RibbonTab::Edit),
            vec![
                "Snap",
                "Session",
                "Style",
                "Convert",
                "Elements",
                "Points",
                "Segments",
                "Polygons",
                "Utilities",
            ]
        );
    }

    #[test]
    fn ribbon_height_is_identical_across_all_tabs() {
        for screen_w in [2400.0_f32, 1440.0_f32] {
            let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(screen_w, 900.0));
            let mut heights = Vec::new();
            for tab in RibbonTab::ALL {
                let ctx = egui::Context::default();
                let mut state = AppState::new();
                state.active_ribbon_tab = tab;
                let mut h = 0.0_f32;
                let mut cap_ys: Vec<(String, f32)> = Vec::new();
                for _ in 0..2 {
                    let mut out = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ui| {
                            let resp = egui::Panel::top("havex_ribbon_uniform_h_test")
                                .frame(egui::Frame::NONE)
                                .show(ui, |ui| {
                                    let _ = show_ribbon(ui, &mut state);
                                });
                            h = resp.response.rect.height();
                        },
                    );
                    cap_ys.clear();
                    for clipped in &out.shapes {
                        if let egui::Shape::Text(t) = &clipped.shape {
                            let is_caption = t.pos.y > 75.0
                                && t.galley.job.sections.first().is_some_and(|s| {
                                    s.format.color == COL_CAPTION
                                        && (s.format.font_id.size - 10.0).abs() < 0.1
                                });
                            if is_caption {
                                cap_ys.push((t.galley.text().to_string(), t.pos.y));
                            }
                        }
                    }
                    out.textures_delta.clear();
                }
                heights.push((tab, h, cap_ys));
            }
            let first_h = heights[0].1;
            let first_cap_y = heights[0].2[0].1;
            for (tab, h, cap_ys) in &heights {
                assert!(
                    (*h - first_h).abs() < 0.01,
                    "screen_w={screen_w}: expected identical ribbon height across all tabs, got {heights:?} (diff on {tab:?})"
                );
                for (name, y) in cap_ys {
                    assert!(
                        (*y - first_cap_y).abs() < 0.01,
                        "screen_w={screen_w}: caption '{name}' on {tab:?} misaligned vertically ({y} vs {first_cap_y})"
                    );
                }
            }
        }
    }

    #[test]
    fn edit_ribbon_fits_within_1280px_without_horizontal_scroll() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.active_ribbon_tab = RibbonTab::Edit;
        let screen = Rect::from_min_size(Pos2::ZERO, EguiVec2::new(2000.0, 200.0));
        let mut max_caption_right = 0.0_f32;
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    egui::Panel::top("havex_edit_ribbon_width_test")
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            let _ = show_ribbon(ui, &mut state);
                        });
                },
            );
            max_caption_right = 0.0;
            for clipped in &out.shapes {
                if let egui::Shape::Text(t) = &clipped.shape {
                    let is_caption = t.pos.y > 75.0
                        && t.galley.job.sections.first().is_some_and(|s| {
                            s.format.color == COL_CAPTION
                                && (s.format.font_id.size - 10.0).abs() < 0.1
                        });
                    if is_caption {
                        max_caption_right = max_caption_right.max(t.pos.x + t.galley.size().x);
                    }
                }
            }
            out.textures_delta.clear();
        }
        assert!(
            max_caption_right > 500.0 && max_caption_right <= 1480.0,
            "Edit ribbon content should stay compact without excessive horizontal scroll, got right edge {max_caption_right:.1} px"
        );
    }
}
