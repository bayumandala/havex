//! Minescape-inspired top Ribbon UI for Havex (`File ▾` + Ribbon Tabs + Grouped Command Strip).
//!
//! Layout guarantees:
//! - Fixed compact height (~26 px tab bar + ~82 px command strip) so the 3D viewport stays large.
//! - Each group uses intrinsic horizontal width and paints its centered caption directly inside
//!   its own bounds (never expanding to fill the window).
//! - Flat Minescape-style buttons (transparent idle, subtle highlight on hover/active) with crisp
//!   colored vector icons.

use crate::app::PanelTab;
use crate::state::{AppState, EditTool, InteractionMode, RibbonTab, SelectedTreeItem};
use egui::{Color32, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2 as EguiVec2};
use havex_domain::ViewportProjection;
use havex_render::ViewOrientation;

const RIBBON_CONTROLS_H: f32 = 58.0;
const RIBBON_CAPTION_H: f32 = 14.0;
const RIBBON_GROUP_H: f32 = RIBBON_CONTROLS_H + RIBBON_CAPTION_H + 4.0;
const RIBBON_ROW_H: f32 = 18.0;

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
    pub open_surface_group_hvxsfc: bool,
    pub import_surface_file: bool,
    pub import_cad_group_dgn: bool,
    pub open_build_tin: bool,
    pub open_volume_setup: bool,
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

    // Row 2: Compact fixed-height grouped command strip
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
                ui.set_min_height(RIBBON_GROUP_H);
                ui.set_max_height(RIBBON_GROUP_H + 14.0);
                egui::ScrollArea::horizontal()
                    .id_salt("havex_ribbon_scroll")
                    .max_height(RIBBON_GROUP_H + 14.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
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
    // 1. DATA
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

    // 2. VIEW (Fit ▾, Top ▾, Projection, Views ▾)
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

    // 3. GRAPHICS (icon-only, explanations in tooltips)
    ribbon_group(ui, "Graphics", |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ribbon_icon_only_button(
                    ui,
                    RibbonIcon::XyzAxis,
                    state.show_pivot_axis,
                    "XYZ Axis (Shift+A): toggle XYZ triad | C: set 3D rotation pivot",
                ) {
                    state.show_pivot_axis = !state.show_pivot_axis;
                }

                let ann_count = state.total_annotation_count();
                let ann_tip = if ann_count > 0 {
                    format!(
                        "Annotations ({ann_count}): toggle DXF MTEXT, DIMENSION, MLEADER, ATTRIB"
                    )
                } else {
                    "Annotations: toggle DXF MTEXT, DIMENSION, MLEADER, ATTRIB".to_string()
                };
                if ribbon_icon_only_button(
                    ui,
                    RibbonIcon::Annotation,
                    state.show_annotations,
                    &ann_tip,
                ) {
                    state.show_annotations = !state.show_annotations;
                }

                if ribbon_icon_only_button(
                    ui,
                    RibbonIcon::Vertices,
                    state.show_vertices,
                    "Vertices (V): show vertices clearly on all visible elements",
                ) {
                    state.toggle_vertices();
                }
            });

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let bg = state.project_settings.viewport_background;
                let bg_tip = format!(
                    "Cycle Background Colour (Current: {})\nDefault -> Black -> White -> Blue",
                    bg.label()
                );
                if ribbon_icon_only_button(ui, RibbonIcon::CycleBackground, false, &bg_tip) {
                    state.cycle_viewport_background();
                }

                if ribbon_icon_only_button(
                    ui,
                    RibbonIcon::EvictVram,
                    false,
                    "Evict VRAM: release GPU buffers for hidden layers",
                ) {
                    state.evict_hidden_vram();
                }
            });
        });
    });

    ribbon_divider(ui);

    // 4. TOOLS
    ribbon_group(ui, "Tools", |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let nav_active = state.interaction_mode == InteractionMode::Navigate;
            if flat_toggle_button(ui, "Navigate", nav_active, "Standard 3D Pan / Orbit / Zoom") {
                state.interaction_mode = InteractionMode::Navigate;
            }
            let zoom_active = state.interaction_mode == InteractionMode::ZoomWindow;
            if flat_toggle_button(
                ui,
                "Zoom Window (W)",
                zoom_active,
                "Drag a rectangle in viewport to zoom",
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

    // 5. SNAP (global viewport picking/snapping controls)
    show_snap_ribbon_group(ui, state);

    ribbon_divider(ui);

    // 6. SLICING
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
            ui.menu_button(RichText::new("Export DXF ▾").size(11.0), |ui| {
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

            ui.menu_button(RichText::new("Export CSV ▾").size(11.0), |ui| {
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
                    (PanelTab::Viewport3D, "Viewport 3D"),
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
    let active_layer_dirty = state
        .active_edit_layer_id()
        .is_some_and(|id| state.is_layer_edit_dirty(id));
    let can_undo = state.edit_can_undo();
    let can_redo = state.edit_can_redo();

    // 1. SESSION
    ribbon_group(ui, "Session", |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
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
                        .width(168.0)
                        .selected_text(selected_label)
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
                ui.spacing_mut().item_spacing.x = 4.0;
                let can_start =
                    !busy && !session_active && state.edit.selected_target_layer_id.is_some();
                if flat_small_button(
                    ui,
                    "Start Edit",
                    can_start,
                    "Start an edit session on the selected Hot .hvxgrp CAD layer",
                ) {
                    if let Some(target_id) = state.edit.selected_target_layer_id.clone() {
                        if let Err(err) = state.start_edit_session(&target_id) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                }
                if flat_small_button(
                    ui,
                    "Stop Edit",
                    !busy && session_active,
                    "End the active edit session (prompts Save/Discard/Cancel if dirty)",
                ) {
                    state.request_stop_edit_session();
                }
            });
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let save_label = if active_layer_dirty {
                "Save Edits *"
            } else {
                "Save Edits"
            };
            if flat_small_button(
                ui,
                save_label,
                !busy && session_active && active_layer_dirty,
                "Save active edit layer to its .hvxgrp container without ending the session",
            ) {
                if let Err(err) = state.save_active_edit_layer() {
                    state.last_error = Some(err.to_string());
                }
            }
            if flat_small_button(
                ui,
                "Discard Edits",
                !busy && session_active && active_layer_dirty,
                "Revert in-memory edits to the last saved point (preserves redo steps)",
            ) {
                if let Err(err) = state.discard_active_edit_layer() {
                    state.last_error = Some(err.to_string());
                }
            }
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if flat_small_button(
                ui,
                "Undo (Ctrl+Z)",
                !busy && session_active && can_undo,
                "Undo last edit changeset in active edit session",
            ) {
                if let Err(err) = state.edit_undo() {
                    state.last_error = Some(err.to_string());
                }
            }
            if flat_small_button(
                ui,
                "Redo (Ctrl+Y)",
                !busy && session_active && can_redo,
                "Redo next edit changeset in active edit session",
            ) {
                if let Err(err) = state.edit_redo() {
                    state.last_error = Some(err.to_string());
                }
            }
        });
    });

    ribbon_divider(ui);

    // 2. ELEMENTS (E2: Edit Points, Delete, Properties; E3: Move, Copy, Rotate, Scale, Continue, Connect, Break, Subdivide)
    ribbon_group(ui, "Elements", |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let edit_pts_active = session_active && state.edit.active_tool == EditTool::EditPoints;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Edit Points",
                    edit_pts_active,
                    "Drag vertices (with Snap), insert vertex on segment, or delete vertex",
                ) {
                    if edit_pts_active {
                        state.deactivate_edit_points();
                    } else if let Err(err) = state.activate_edit_points() {
                        state.last_error = Some(err.to_string());
                    }
                }
            });

            let has_selection = !state.element_inspect.selected_elements.is_empty();
            if flat_small_button(
                ui,
                "Delete (Del)",
                !busy && session_active && has_selection,
                "Delete selected elements belonging to the active edit layer",
            ) {
                if let Err(err) = state.edit_delete_selected() {
                    state.last_error = Some(err.to_string());
                }
            }

            let props_active = session_active && state.edit.properties_window_open;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Properties",
                    props_active,
                    "Edit closed flag, string ID, color, linetype, or text attributes",
                ) {
                    if props_active {
                        state.close_edit_properties();
                    } else if let Err(err) = state.open_edit_properties() {
                        state.last_error = Some(err.to_string());
                    }
                }
            });
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let move_active = session_active && state.edit.active_tool == EditTool::Move;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Move",
                    move_active,
                    "Move selected elements by 2 pick points or ΔE/ΔN/ΔZ",
                ) {
                    if move_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Move) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });

            ui.add_enabled_ui(!busy && session_active, |ui| {
                ui.menu_button(RichText::new("Copy ▾").size(11.0), |ui| {
                    const COPY_MENU_W: f32 = 132.0;
                    ui.set_width(COPY_MENU_W);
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
                });
            });

            let rotate_active = session_active && state.edit.active_tool == EditTool::Rotate;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Rotate",
                    rotate_active,
                    "Rotate selected elements in XY around base point (Z unchanged)",
                ) {
                    if rotate_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Rotate) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let scale_active = session_active && state.edit.active_tool == EditTool::Scale;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Scale",
                    scale_active,
                    "Scale selected elements around base point (XY factor + optional Z factor)",
                ) {
                    if scale_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Scale) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });

            let continue_active = session_active && state.edit.active_tool == EditTool::Continue;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Continue",
                    continue_active,
                    "Extend open string from nearest end, or create new string/point when nothing is selected",
                ) {
                    if continue_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Continue) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });

            let connect_active = session_active && state.edit.active_tool == EditTool::Connect;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Connect",
                    connect_active,
                    "Join 2 selected open strings into 1 string (second entity deleted)",
                ) {
                    if connect_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Connect) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                ui.menu_button(RichText::new("Break ▾").size(11.0), |ui| {
                    const BREAK_MENU_W: f32 = 148.0;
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
                });
            });

            let subdivide_active = session_active && state.edit.active_tool == EditTool::Subdivide;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Subdivide",
                    subdivide_active,
                    "Insert vertices along string segments by max length L or N segments per edge",
                ) {
                    if subdivide_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Subdivide) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });

            let offset_active = session_active && state.edit.active_tool == EditTool::Offset;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Offset",
                    offset_active,
                    "Offset open or closed strings horizontally by distance d and optional Δz (creates new string)",
                ) {
                    if offset_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Offset) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });
        });

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let extend_active = session_active && state.edit.active_tool == EditTool::Extend;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Extend",
                    extend_active,
                    "Extend open string end segment to intersect a boundary polyline (Z follows grade)",
                ) {
                    if extend_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Extend) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });

            let drape_active = session_active && state.edit.active_tool == EditTool::Drape;
            ui.add_enabled_ui(!busy && session_active, |ui| {
                if flat_toggle_button(
                    ui,
                    "Drape",
                    drape_active,
                    "Drape strings and points onto a reference TIN surface (optionally inserting vertices at TIN edges)",
                ) {
                    if drape_active {
                        state.cancel_active_edit_tool();
                    } else if let Err(err) = state.activate_edit_tool(EditTool::Drape) {
                        state.last_error = Some(err.to_string());
                    }
                }
            });

            ui.add_enabled_ui(!busy && session_active, |ui| {
                ui.menu_button(RichText::new("Project ▾").size(11.0), |ui| {
                    const PROJECT_MENU_W: f32 = 136.0;
                    ui.set_width(PROJECT_MENU_W);
                    if menu_text_row(ui, "To RL", PROJECT_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ProjectToRl) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if menu_text_row(ui, "To Surface", PROJECT_MENU_W, true) {
                        ui.close();
                        if let Err(err) = state.activate_edit_tool(EditTool::ProjectToSurface) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                });
            });
        });
    });

    ribbon_divider(ui);

    // 3. SNAP (reuses Analyse snap state without duplication)
    show_snap_ribbon_group(ui, state);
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
            ui.set_min_height(RIBBON_CONTROLS_H);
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
    let size = EguiVec2::new(width, 36.0);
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
    let size = EguiVec2::new(width, 36.0);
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

fn ribbon_icon_only_button(
    ui: &mut egui::Ui,
    icon: RibbonIcon,
    selected: bool,
    tooltip: &str,
) -> bool {
    let size = EguiVec2::splat(26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let (bg, border) = if selected {
            (COL_ACTIVE_BG, Stroke::new(1.0, COL_ACTIVE_STROKE))
        } else if resp.hovered() {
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
        let icon_rect = Rect::from_center_size(rect.center(), EguiVec2::splat(16.0));
        let fg = Color32::from_rgb(232, 236, 242);
        paint_ribbon_icon(ui.painter(), icon_rect, icon, fg, selected);
    }
    resp.on_hover_text(tooltip).clicked()
}

fn menu_text_row(ui: &mut egui::Ui, label: &str, row_w: f32, enabled: bool) -> bool {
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
            ui.painter().text(
                Pos2::new(rect.left() + 8.0, rect.center().y),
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

        for (tab, min_dividers) in [(RibbonTab::Home, 7usize), (RibbonTab::Analyse, 3usize)] {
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
}
