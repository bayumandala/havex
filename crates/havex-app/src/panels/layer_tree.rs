use crate::state::{
    AppState, GroupDomain, LayerTransferMode, LowerPaneTab, SelectedTreeItem, SurfaceColorChoice,
};
use crate::worker::ExternalTargetRef;
use egui::{Color32, RichText, Sense, Vec2 as EguiVec2};
use havex_domain::{AssetOrigin, ExternalLinkStatus, ProjectMode};
use havex_io::LineTypePattern;
use havex_render::ShadingMode;

/// Actions emitted by the Layer Tree panel to be executed by the app shell.
#[derive(Debug, Default)]
pub struct LayerTreeAction {
    pub evict_hidden: bool,
    pub zoom_to_polygon: Option<(String, u32)>,
    /// Right-click a layer, surface, group, or multi-selection -> `Zoom to`.
    pub zoom_to_items: Option<Vec<SelectedTreeItem>>,
    /// Right-click `CAD Layers` -> `Import Group` (opens `.dgn`-only file picker).
    pub import_cad_group_dgn: bool,
    /// Right-click `CAD Layers` -> `Refresh Groups` (re-scans `group/` for newly added `.hvxgrp`/`.dgn`).
    pub refresh_cad_groups: bool,
    /// Right-click `Surfaces` -> `Open Surface Group (.hvxsfc)...`.
    pub open_surface_group_hvxsfc: bool,
    /// Right-click a CAD group -> `Import Layer` (opens `.dgn` / `.dxf` file picker into this group).
    pub import_cad_layer_into_group: Option<String>,
    /// Right-click an `[External]` item -> `Relink File...` (opens OS file picker deferred by 1 frame).
    pub relink_external_target: Option<ExternalTargetRef>,
}

/// Draw a tiny vector padlock icon (closed = Read-Only, open = Unlocked) with zero emoji dependency.
fn paint_lock_icon(ui: &mut egui::Ui, locked: bool, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(EguiVec2::new(11.0, 12.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let stroke = egui::Stroke::new(1.1, color);
    // Padlock body (lower half)
    let body = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 1.5, rect.center().y),
        egui::pos2(rect.right() - 1.5, rect.bottom() - 1.0),
    );
    p.rect_stroke(body, 1.2, stroke, egui::StrokeKind::Inside);
    // Shackle (upper arch)
    let cx = rect.center().x;
    let top_y = rect.top() + 1.5;
    let mid_y = body.top();
    let half_w = 2.4;
    p.line_segment(
        [
            egui::pos2(cx - half_w, mid_y),
            egui::pos2(cx - half_w, top_y + 1.5),
        ],
        stroke,
    );
    p.line_segment(
        [
            egui::pos2(cx - half_w, top_y + 1.5),
            egui::pos2(cx + half_w, top_y + 1.5),
        ],
        stroke,
    );
    if locked {
        p.line_segment(
            [
                egui::pos2(cx + half_w, top_y + 1.5),
                egui::pos2(cx + half_w, mid_y),
            ],
            stroke,
        );
    } else {
        p.line_segment(
            [
                egui::pos2(cx + half_w, top_y + 1.5),
                egui::pos2(cx + half_w, top_y + 3.2),
            ],
            stroke,
        );
    }
}

/// Draw a stacked isometric planes icon (matching "Design Data") for the `CAD Layers` root node.
fn paint_cad_layers_icon(ui: &mut egui::Ui, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(EguiVec2::new(14.0, 12.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = |u: f32, v: f32| {
        egui::pos2(
            rect.left() + u * rect.width(),
            rect.top() + v * rect.height(),
        )
    };
    let painter = ui.painter();
    let stroke = egui::Stroke::new(1.3, color);

    // Top solid skewed parallelogram.
    painter.add(egui::Shape::convex_polygon(
        vec![p(0.34, 0.06), p(0.94, 0.06), p(0.66, 0.40), p(0.06, 0.40)],
        color,
        egui::Stroke::NONE,
    ));
    // Middle and bottom visible plane edges separated by equal ~1.8 px dark gaps.
    painter.add(egui::Shape::line(
        vec![p(0.06, 0.61), p(0.66, 0.61), p(0.94, 0.27)],
        stroke,
    ));
    painter.add(egui::Shape::line(
        vec![p(0.06, 0.87), p(0.66, 0.87), p(0.94, 0.53)],
        stroke,
    ));
    resp
}

/// Draw a subdivided wireframe triangle icon (matching "Mesh") for the `Surfaces` root node.
fn paint_surfaces_icon(ui: &mut egui::Ui, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(EguiVec2::new(14.0, 12.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = |u: f32, v: f32| {
        egui::pos2(
            rect.left() + u * rect.width(),
            rect.top() + v * rect.height(),
        )
    };
    let painter = ui.painter();

    let top = p(0.50, 0.09);
    let bl = p(0.09, 0.91);
    let br = p(0.91, 0.91);
    let ml = p(0.295, 0.50);
    let mr = p(0.705, 0.50);
    let mb = p(0.50, 0.91);

    painter.add(egui::Shape::closed_line(
        vec![top, br, bl],
        egui::Stroke::new(1.25, color),
    ));
    painter.add(egui::Shape::closed_line(
        vec![ml, mr, mb],
        egui::Stroke::new(1.1, color),
    ));
    resp
}

fn show_root_group_header(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: String,
    paint_icon: fn(&mut egui::Ui, Color32) -> egui::Response,
    add_body: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let id = ui.make_persistent_id(id_salt);
    let cstate =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let (toggle_resp, header_inner, _body_resp) = cstate
        .show_header(ui, |ui| {
            let icon_color = ui.visuals().text_color();
            let icon_resp = paint_icon(ui, icon_color);
            let label_resp = ui.add(
                egui::Label::new(crate::theme::text_ui_medium(title, crate::theme::SIZE_UI))
                    .selectable(false)
                    .sense(Sense::click()),
            );
            icon_resp.union(label_resp)
        })
        .body(add_body);

    let content_resp = header_inner.inner;
    if content_resp.clicked() {
        let mut next =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
        next.toggle(ui);
        next.store(ui.ctx());
    }
    toggle_resp.union(content_resp)
}

/// Render the `[External]` / `[External · Missing]` badge beside a Layer Tree item.
fn paint_external_badge(
    ui: &mut egui::Ui,
    source_origin: Option<&AssetOrigin>,
    source_status: ExternalLinkStatus,
) {
    let Some(AssetOrigin::External {
        abs_path,
        writable_unlocked,
        ..
    }) = source_origin
    else {
        return;
    };

    if source_status == ExternalLinkStatus::Missing {
        let warn_color = Color32::from_rgb(245, 145, 65);
        ui.label(
            RichText::new("[External · Missing]")
                .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                .color(warn_color),
        )
        .on_hover_text(format!(
            "External file not found on disk:\n{abs_path}\nRight-click -> Relink File..."
        ));
    } else if *writable_unlocked {
        let unlocked_color = Color32::from_rgb(240, 175, 75);
        paint_lock_icon(ui, false, unlocked_color);
        ui.label(
            RichText::new("[External · Unlocked]")
                .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                .color(unlocked_color),
        )
        .on_hover_text(format!(
            "External file unlocked for in-place editing:\n{abs_path}\nSave will write directly to this external path."
        ));
    } else {
        let ro_color = Color32::from_rgb(215, 180, 110);
        paint_lock_icon(ui, true, ro_color);
        ui.label(
            RichText::new("[External]")
                .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                .color(ro_color),
        )
        .on_hover_text(format!(
            "External file (Read-Only by default):\n{abs_path}\nRight-click to Import into Project or Unlock Edit In-Place."
        ));
    }
}

fn color32_from_rgba_f32(rgba: [f32; 4]) -> Color32 {
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(
        to_u8(rgba[0]),
        to_u8(rgba[1]),
        to_u8(rgba[2]),
        to_u8(rgba[3]),
    )
}

fn paint_color_swatch(ui: &mut egui::Ui, rgba: [f32; 4]) {
    let (rect, _) = ui.allocate_exact_size(EguiVec2::new(9.0, 9.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 2.0, color32_from_rgba_f32(rgba));
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(0.5, Color32::from_gray(120)),
        egui::StrokeKind::Inside,
    );
}

/// Compact vector lightbulb toggle button for the Display tab (no font/emoji dependency).
fn paint_lamp_button(ui: &mut egui::Ui, is_on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(EguiVec2::new(18.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, 3.0, ui.visuals().widgets.hovered.bg_fill);
        }
        let cx = rect.center().x;
        let bulb_center = egui::pos2(cx, rect.center().y - 1.5);
        let radius = 4.2;
        if is_on {
            p.circle_filled(
                bulb_center,
                radius + 1.5,
                Color32::from_rgba_unmultiplied(255, 205, 65, 55),
            );
            p.circle_filled(bulb_center, radius, Color32::from_rgb(252, 206, 68));
            p.circle_stroke(
                bulb_center,
                radius,
                egui::Stroke::new(1.0, Color32::from_rgb(205, 145, 20)),
            );
        } else {
            p.circle_stroke(
                bulb_center,
                radius,
                egui::Stroke::new(1.1, Color32::from_gray(115)),
            );
        }
        // Bulb screw base (two tiny horizontal bars below the bulb)
        let base_color = if is_on {
            Color32::from_gray(200)
        } else {
            Color32::from_gray(105)
        };
        let base_y1 = bulb_center.y + radius + 1.2;
        let base_y2 = base_y1 + 2.0;
        p.line_segment(
            [egui::pos2(cx - 2.2, base_y1), egui::pos2(cx + 2.2, base_y1)],
            egui::Stroke::new(1.2, base_color),
        );
        p.line_segment(
            [egui::pos2(cx - 1.5, base_y2), egui::pos2(cx + 1.5, base_y2)],
            egui::Stroke::new(1.2, base_color),
        );
    }
    resp
}

/// Render the dockable Layer Tree panel:
/// - Upper pane: compact 2-group tree (`CAD Layers` grouped by file -> sub-layers, and `Surfaces`).
/// - Lower pane: contextual Properties inspector for the currently selected item.
pub fn show_layer_tree(ui: &mut egui::Ui, state: &mut AppState) -> LayerTreeAction {
    let mut action = LayerTreeAction::default();

    if state.active_viewport_id.is_none() {
        ui.vertical_centered(|ui| {
            ui.add_space(18.0);
            ui.weak("No CAD viewport open.");
            ui.weak("Click Home › New › CAD to open a new 3D CAD viewport tab.");
        });
        return action;
    }

    // Collect CAD and Surface groups (including empty groups) in deterministic insertion order.
    let file_groups = state.ordered_cad_groups();
    let surface_groups = state.ordered_surface_groups();
    let active_cad_count = state.active_viewport_boundary_count();
    let active_surf_count = state.active_viewport_surface_count();

    // Compact header bar (no duplicate Import/Fit buttons — those live in the Top Bar).
    let has_data = active_surf_count > 0
        || active_cad_count > 0
        || !state.cad_groups.is_empty()
        || !state.surface_groups.is_empty();
    let total_vram_mb = state.total_resident_vram_bytes() as f64 / (1024.0 * 1024.0);
    let layer_tree_font_size = crate::theme::SIZE_DATA;

    ui.horizontal_wrapped(|ui| {
        if state.viewports.len() > 1 {
            if let Some(vp_title) = state.active_cad_viewport_title() {
                ui.label(
                    RichText::new(format!("[{vp_title}]"))
                        .font(crate::theme::font_mono(layer_tree_font_size))
                        .color(Color32::from_rgb(130, 195, 255)),
                );
            }
        }
        ui.label(
            crate::theme::text_mono(
                format!(
                    "CAD: {} ({}) | Surf: {} ({}) | VRAM: {:.1} MB",
                    file_groups.len(),
                    active_cad_count,
                    surface_groups.len(),
                    active_surf_count,
                    total_vram_mb
                ),
                layer_tree_font_size,
            )
            .color(crate::theme::TEXT_SECONDARY),
        );
        if ui
            .add_enabled(
                !state.surfaces.is_empty(),
                egui::Button::new("Free VRAM").small(),
            )
            .on_hover_text("Evict hidden surface meshes from GPU VRAM")
            .clicked()
        {
            action.evict_hidden = true;
        }
        if ui
            .add_enabled(has_data, egui::Button::new("Unload").small())
            .on_hover_text("Unload all CAD layers and surfaces from active CAD viewport")
            .clicked()
        {
            state.unload_active_viewport();
        }
    });
    ui.separator();

    // Pending mutations collected during UI pass and executed cleanly after borrows end.
    let mut dirty_surface_ids: Vec<String> = Vec::new();
    let mut dirty_boundary_vis_ids: Vec<String> = Vec::new();
    let mut dirty_boundary_color_ids: Vec<String> = Vec::new();
    let mut unload_surface_ids: Vec<String> = Vec::new();
    let mut delete_surface_ids: Vec<String> = Vec::new();
    let mut hydrate_surface_ids: Vec<String> = Vec::new();
    let mut unload_surface_groups: Vec<String> = Vec::new();
    let mut delete_surface_groups: Vec<String> = Vec::new();
    let mut unload_boundary_ids: Vec<String> = Vec::new();
    let mut delete_boundary_ids: Vec<String> = Vec::new();
    let mut unload_file_groups: Vec<String> = Vec::new();
    let mut delete_file_groups: Vec<String> = Vec::new();
    let mut open_new_group: Option<GroupDomain> = None;
    let mut open_new_cad_layer_in_group: Option<String> = None;
    let mut open_rename_group: Option<(GroupDomain, String)> = None;
    let mut start_edit_layer_id: Option<String> = None;
    let mut save_active_edit = false;
    let mut save_and_close_edit = false;
    let mut close_active_edit = false;
    let mut manage_metadata_layer_id: Option<String> = None;
    let mut open_layer_transfer: Option<(GroupDomain, LayerTransferMode, String)> = None;
    let mut open_group_transfer: Option<(GroupDomain, LayerTransferMode, Vec<String>)> = None;
    let mut open_transfer_selection: Option<LayerTransferMode> = None;
    let mut bulk_delete_items: Option<Vec<SelectedTreeItem>> = None;
    let mut bulk_unload_items: Option<Vec<SelectedTreeItem>> = None;
    let mut build_surface_cad_id: Option<String> = None;
    let mut adopt_external_target: Option<ExternalTargetRef> = None;
    let mut toggle_unlock_external_target: Option<ExternalTargetRef> = None;
    let mut save_dgn_boundary_id: Option<String> = None;
    let mut convert_project_dgn_path: Option<std::path::PathBuf> = None;
    let in_project_mode = state.is_project_mode();
    let is_native_project = in_project_mode && state.project_mode == ProjectMode::Native;
    let worker_busy = state.worker.is_busy();
    let active_edit_layer_id = state.active_edit_layer_id().map(ToOwned::to_owned);
    let active_edit_layer_name = state.active_edit_layer_name().map(ToOwned::to_owned);
    let active_edit_group_name = state.active_edit_group_name();
    let active_edit_dirty = active_edit_layer_id
        .as_deref()
        .is_some_and(|id| state.is_layer_edit_dirty(id));
    const EDITING_ACCENT: Color32 = crate::theme::COLOR_WARNING;

    // Canonical display-order lists per homogeneous kind for Shift+Click range selection.
    let ordered_cad_group_items: Vec<SelectedTreeItem> = file_groups
        .iter()
        .map(|(g, _)| SelectedTreeItem::CadFile(g.clone()))
        .collect();
    let ordered_cad_layer_items: Vec<SelectedTreeItem> = file_groups
        .iter()
        .flat_map(|(_, members)| {
            members
                .iter()
                .filter_map(|&i| state.boundaries.get(i))
                .map(|b| SelectedTreeItem::CadLayer(b.id.clone()))
        })
        .collect();
    let ordered_surf_group_items: Vec<SelectedTreeItem> = surface_groups
        .iter()
        .map(|(g, _)| SelectedTreeItem::SurfaceGroup(g.clone()))
        .collect();
    let ordered_surf_items: Vec<SelectedTreeItem> = surface_groups
        .iter()
        .flat_map(|(_, members)| {
            members
                .iter()
                .filter_map(|&i| state.surfaces.get(i))
                .map(|s| SelectedTreeItem::Surface(s.id.clone()))
        })
        .collect();
    let (click_ctrl, click_shift) =
        ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
    let initial_sel = state.active_tree_selection();
    let bulk_flags = compute_bulk_selection_flags(state, &initial_sel);

    let available_h = ui.available_height().max(120.0);
    let splitter_h = 8.0_f32;
    let min_pane_h = 72.0_f32.min((available_h - splitter_h) * 0.4).max(32.0);
    let max_tree_h = (available_h - splitter_h - min_pane_h).max(min_pane_h);

    let split_id = ui.make_persistent_id("layer_tree_properties_split_ratio");
    let split_ratio = ui
        .ctx()
        .data_mut(|d| *d.get_persisted_mut_or(split_id, 0.60_f32));
    let tree_h = (available_h * split_ratio).clamp(min_pane_h, max_tree_h);

    // -------------------------------------------------------------------------
    // Upper Pane: Compact 2-Group Layer Tree
    // -------------------------------------------------------------------------
    egui::ScrollArea::both()
        .id_salt("layer_tree_scroll")
        .min_scrolled_height(tree_h)
        .max_height(tree_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let tree_font_size = layer_tree_font_size;
            let spacing = ui.spacing_mut();
            spacing.item_spacing = EguiVec2::new(4.0, 0.0);
            spacing.interact_size.y = tree_font_size.ceil();
            spacing.button_padding = EguiVec2::new(2.0, 0.0);
            spacing.indent = 12.0;
            spacing.icon_width = 12.0;
            // Extend text instead of truncating so ScrollArea::both can scroll full layer names.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);

            // Group 1: CAD Layers (Group -> Sub-layers)
            let cad_header_resp = show_root_group_header(
                ui,
                "group_cad_layers",
                format!("CAD Layers ({active_cad_count})"),
                paint_cad_layers_icon,
                |ui| {
                if file_groups.is_empty() {
                    ui.weak(
                        "No CAD groups yet. Right-click CAD Layers to Import Group or New Group.",
                    );
                }

                for (group_name, member_indices) in &file_groups {
                    let any_visible = member_indices
                        .iter()
                        .any(|&i| state.boundaries.get(i).is_some_and(|b| b.visible));
                    let mut group_vis = any_visible;
                    let group_item = SelectedTreeItem::CadFile(group_name.clone());
                    let group_selected = state.is_tree_item_selected(&group_item);
                    let group_has_active_edit =
                        active_edit_group_name.as_deref() == Some(group_name.as_str());

                    ui.push_id(group_name, |ui| {
                        let header_id = ui.make_persistent_id((
                            "cad_file_node",
                            state.tree_collapse_generation,
                            group_name,
                        ));
                        let mut cstate =
                            egui::collapsing_header::CollapsingState::load_with_default_open(
                                ui.ctx(),
                                header_id,
                                false,
                            );

                        let mut group_label_text_x = ui.cursor().min.x;
                        let _header_resp = ui.horizontal(|ui| {
                            let toggle_lbl = if cstate.is_open() { "▾" } else { "▸" };
                            if ui.small_button(toggle_lbl).clicked() {
                                cstate.toggle(ui);
                            }
                            if ui
                                .add_enabled(
                                    !member_indices.is_empty(),
                                    egui::Checkbox::without_text(&mut group_vis),
                                )
                                .changed()
                            {
                                for &i in member_indices {
                                    if let Some(bnd) = state.boundaries.get_mut(i) {
                                        if bnd.visible != group_vis {
                                            bnd.visible = group_vis;
                                            dirty_boundary_vis_ids.push(bnd.id.clone());
                                        }
                                    }
                                }
                            }
                            let mut group_text = crate::theme::text_ui_medium(
                                group_name.as_str(),
                                crate::theme::SIZE_UI,
                            );
                            if group_has_active_edit {
                                group_text = group_text.italics().strong().color(EDITING_ACCENT);
                            }
                            let group_hover = if group_has_active_edit {
                                let edited_name =
                                    active_edit_layer_name.as_deref().unwrap_or("layer");
                                if active_edit_dirty {
                                    format!(
                                        "{group_name}\nEditing layer '{edited_name}' (unsaved changes)"
                                    )
                                } else {
                                    format!("{group_name}\nEditing layer '{edited_name}'")
                                }
                            } else {
                                group_name.clone()
                            };
                            let lbl_resp = ui
                                .selectable_label(group_selected, group_text)
                                .on_hover_text(&group_hover);
                            group_label_text_x =
                                lbl_resp.rect.min.x + ui.spacing().button_padding.x;
                            if lbl_resp.clicked() {
                                state.select_tree_item_click(
                                    group_item.clone(),
                                    click_ctrl,
                                    click_shift,
                                    &ordered_cad_group_items,
                                );
                            }
                            if lbl_resp.secondary_clicked()
                                && !state.is_tree_item_selected(&group_item)
                            {
                                state.select_single_tree_item(group_item.clone());
                            }
                            let group_ext_info: Option<(AssetOrigin, ExternalLinkStatus)> = {
                                let mut found: Option<(AssetOrigin, ExternalLinkStatus)> = None;
                                for &i in member_indices {
                                    if let Some(b) = state.boundaries.get(i) {
                                        if let Some(ref orig) = b.source_origin {
                                            if matches!(orig, AssetOrigin::External { .. }) {
                                                match &found {
                                                    None => {
                                                        found =
                                                            Some((orig.clone(), b.source_status));
                                                    }
                                                    Some((_, st))
                                                        if *st != ExternalLinkStatus::Missing
                                                            && b.source_status
                                                                == ExternalLinkStatus::Missing =>
                                                    {
                                                        found =
                                                            Some((orig.clone(), b.source_status));
                                                    }
                                                    _ => {}
                                                }
                                            }
                                        }
                                    }
                                }
                                found
                            };

                            let group_internal_dgn_path: Option<std::path::PathBuf> =
                                if is_native_project && group_ext_info.is_none() {
                                    member_indices.iter().find_map(|&i| {
                                        let b = state.boundaries.get(i)?;
                                        if b.is_external() || b.is_missing() {
                                            return None;
                                        }
                                        let p = b.source_path.as_deref()?;
                                        p.extension()
                                            .and_then(|e| e.to_str())
                                            .is_some_and(|e| e.eq_ignore_ascii_case("dgn"))
                                            .then(|| p.to_path_buf())
                                    })
                                } else {
                                    None
                                };

                            let active_sel = state.active_tree_selection();
                            let use_bulk_menu = active_sel.len() > 1
                                && state.is_tree_item_selected(&group_item);
                            let group_ro_external =
                                state.is_cad_group_read_only_external(group_name);
                            let group_has_missing = state.is_tree_item_missing(&group_item);

                            lbl_resp.context_menu(|ui| {
                                if use_bulk_menu {
                                    show_bulk_selection_context_menu(
                                        ui,
                                        &active_sel,
                                        compute_bulk_selection_flags(state, &active_sel),
                                        worker_busy,
                                        &mut action.zoom_to_items,
                                        &mut open_transfer_selection,
                                        &mut bulk_delete_items,
                                        &mut bulk_unload_items,
                                    );
                                    return;
                                }
                                if ui.button("Zoom to").clicked() {
                                    action.zoom_to_items = Some(vec![group_item.clone()]);
                                    ui.close();
                                }
                                ui.separator();
                                if ui
                                    .add_enabled(
                                        !worker_busy && !group_has_missing && !group_ro_external,
                                        egui::Button::new("New Layer..."),
                                    )
                                    .on_disabled_hover_text(
                                        "External Read-Only or missing CAD group cannot add new layers",
                                    )
                                    .clicked()
                                {
                                    open_new_cad_layer_in_group = Some(group_name.clone());
                                    ui.close();
                                }
                                if ui.button("Import Layer...").clicked() {
                                    action.import_cad_layer_into_group = Some(group_name.clone());
                                    ui.close();
                                }
                                if ui.button("Rename Group...").clicked() {
                                    open_rename_group =
                                        Some((GroupDomain::Cad, group_name.clone()));
                                    ui.close();
                                }
                                ui.separator();
                                if ui
                                    .add_enabled(
                                        !worker_busy && !group_has_missing && !group_ro_external,
                                        egui::Button::new("Move Group to..."),
                                    )
                                    .on_disabled_hover_text(
                                        "External Read-Only or missing CAD group cannot be moved (use Copy or Unlock)",
                                    )
                                    .clicked()
                                {
                                    open_group_transfer = Some((
                                        GroupDomain::Cad,
                                        LayerTransferMode::Move,
                                        vec![group_name.clone()],
                                    ));
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(
                                        !worker_busy && !group_has_missing,
                                        egui::Button::new("Copy Group to..."),
                                    )
                                    .clicked()
                                {
                                    open_group_transfer = Some((
                                        GroupDomain::Cad,
                                        LayerTransferMode::Copy,
                                        vec![group_name.clone()],
                                    ));
                                    ui.close();
                                }
                                if let Some(ref dgn_path) = group_internal_dgn_path {
                                    ui.separator();
                                    if ui
                                        .add_enabled(
                                            !worker_busy,
                                            egui::Button::new("Convert to Havex (.hvxgrp)..."),
                                        )
                                        .on_hover_text(
                                            "Convert this project .dgn to .hvxgrp and delete the old .dgn",
                                        )
                                        .clicked()
                                    {
                                        convert_project_dgn_path = Some(dgn_path.clone());
                                        ui.close();
                                    }
                                }
                                if let Some((ref ext_orig, ext_status)) = group_ext_info {
                                    ui.separator();
                                    let is_missing = ext_status == ExternalLinkStatus::Missing;
                                    let is_unlocked = matches!(
                                        ext_orig,
                                        AssetOrigin::External {
                                            writable_unlocked: true,
                                            ..
                                        }
                                    );
                                    if ui
                                        .add_enabled(
                                            !worker_busy && in_project_mode && !is_missing,
                                            egui::Button::new("Import / Save As into Project..."),
                                        )
                                        .clicked()
                                    {
                                        adopt_external_target =
                                            Some(ExternalTargetRef::CadGroup(group_name.clone()));
                                        ui.close();
                                    }
                                    let unlock_lbl = if is_unlocked {
                                        "Lock Read-Only"
                                    } else {
                                        "Unlock Edit In-Place..."
                                    };
                                    if ui.button(unlock_lbl).clicked() {
                                        toggle_unlock_external_target =
                                            Some(ExternalTargetRef::CadGroup(group_name.clone()));
                                        ui.close();
                                    }
                                    if ui.button("Relink File...").clicked() {
                                        action.relink_external_target =
                                            Some(ExternalTargetRef::CadGroup(group_name.clone()));
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                let can_delete_group = state
                                    .resolve_deletable_cad_group_hvxgrp(group_name)
                                    .is_some();
                                if can_delete_group {
                                    if ui
                                        .button("Delete Group...")
                                        .on_hover_text(
                                            "Delete this CAD group and its .hvxgrp file from disk",
                                        )
                                        .clicked()
                                    {
                                        delete_file_groups.push(group_name.clone());
                                        ui.close();
                                    }
                                } else if ui
                                    .button("Unload Group")
                                    .on_hover_text(
                                        "Unload from Layer Tree only (external and .dgn files are never deleted)",
                                    )
                                    .clicked()
                                {
                                    unload_file_groups.push(group_name.clone());
                                    ui.close();
                                }
                            });
                            if let Some((ref ext_orig, ext_status)) = group_ext_info {
                                paint_external_badge(ui, Some(ext_orig), ext_status);
                            }
                            if group_has_active_edit {
                                let badge_lbl = if active_edit_dirty {
                                    "[Editing*]"
                                } else {
                                    "[Editing]"
                                };
                                ui.label(
                                    crate::theme::text_mono(badge_lbl, crate::theme::SIZE_MICRO)
                                        .italics()
                                        .color(EDITING_ACCENT),
                                )
                                .on_hover_text(&group_hover);
                            }
                            ui.label(
                                crate::theme::text_mono(
                                    format!("{}L", member_indices.len()),
                                    crate::theme::SIZE_MICRO,
                                )
                                .color(crate::theme::TEXT_MUTED),
                            );
                        });

                        cstate.show_body_unindented(ui, |ui| {
                            let mut body_rect = ui.available_rect_before_wrap();
                            body_rect.min.x = group_label_text_x.clamp(
                                body_rect.min.x,
                                (body_rect.max.x - 24.0).max(body_rect.min.x),
                            );
                            ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                                if member_indices.is_empty() {
                                    ui.weak("Empty group. Right-click group to create New Layer or Import Layer.");
                                }
                                for &idx in member_indices {
                                    let Some(bnd) = state.boundaries.get_mut(idx) else {
                                        continue;
                                    };
                                    let bnd_id = bnd.id.clone();
                                    let cad_item = SelectedTreeItem::CadLayer(bnd_id.clone());
                                    let is_sel = state.selected_tree_items.contains(&cad_item)
                                        || state.selected_tree_item.as_ref() == Some(&cad_item);
                                    let use_bulk_menu =
                                        initial_sel.len() > 1 && initial_sel.contains(&cad_item);
                                    let mut clicked_cad_row = false;
                                    let mut right_clicked_cad_row = false;
                                    let can_build = bnd.can_build_surface();
                                    let has_surface = bnd.built_surface_id.is_some();
                                    let is_external = bnd.is_external();
                                    let is_writable = bnd.is_writable();
                                    let is_missing = bnd.is_missing();
                                    let is_dgn_backed = bnd
                                        .source_path
                                        .as_deref()
                                        .and_then(|p| p.extension())
                                        .and_then(|e| e.to_str())
                                        .is_some_and(|e| e.eq_ignore_ascii_case("dgn"));
                                    let is_hvxgrp_layer = bnd.hvxgrp_cold_source.is_some();
                                    let internal_dgn_path = if is_native_project
                                        && is_dgn_backed
                                        && !is_external
                                        && !is_missing
                                    {
                                        bnd.source_path.clone()
                                    } else {
                                        None
                                    };
                                    let is_editing_this =
                                        active_edit_layer_id.as_deref() == Some(bnd_id.as_str());
                                    let is_this_dirty = is_editing_this && active_edit_dirty;
                                    let other_edit_dirty = !is_editing_this && active_edit_dirty;
                                    let origin_clone = bnd.source_origin.clone();
                                    let status_copy = bnd.source_status;
                                    let mut layer_text =
                                        crate::theme::text_mono(&bnd.name, tree_font_size);
                                    if is_editing_this {
                                        layer_text =
                                            layer_text.italics().strong().color(EDITING_ACCENT);
                                    }
                                    let layer_hover = if is_editing_this {
                                        if is_this_dirty {
                                            format!("{} (Editing — unsaved changes)", bnd.name)
                                        } else {
                                            format!("{} (Editing)", bnd.name)
                                        }
                                    } else {
                                        bnd.name.clone()
                                    };

                                    ui.push_id(&bnd_id, |ui| {
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(egui::Checkbox::without_text(&mut bnd.visible))
                                                .changed()
                                            {
                                                dirty_boundary_vis_ids.push(bnd_id.clone());
                                            }
                                            paint_color_swatch(ui, bnd.color);
                                            let lbl_resp = ui
                                                .selectable_label(is_sel, layer_text)
                                                .on_hover_text(&layer_hover);
                                            if lbl_resp.clicked() {
                                                clicked_cad_row = true;
                                            }
                                            if lbl_resp.secondary_clicked() && !is_sel {
                                                right_clicked_cad_row = true;
                                            }
                                            lbl_resp.context_menu(|ui| {
                                                if use_bulk_menu {
                                                    show_bulk_selection_context_menu(
                                                        ui,
                                                        &initial_sel,
                                                        bulk_flags,
                                                        worker_busy,
                                                        &mut action.zoom_to_items,
                                                        &mut open_transfer_selection,
                                                        &mut bulk_delete_items,
                                                        &mut bulk_unload_items,
                                                    );
                                                    return;
                                                }
                                                if ui.button("Zoom to").clicked() {
                                                    action.zoom_to_items = Some(vec![
                                                        SelectedTreeItem::CadLayer(bnd_id.clone()),
                                                    ]);
                                                    ui.close();
                                                }
                                                ui.separator();
                                                if is_editing_this {
                                                    let save_lbl = if is_this_dirty {
                                                        "Save Edits *"
                                                    } else {
                                                        "Save Edits"
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            !worker_busy && is_this_dirty,
                                                            egui::Button::new(save_lbl),
                                                        )
                                                        .on_hover_text(
                                                            "Save changes to .hvxgrp without closing edit session",
                                                        )
                                                        .clicked()
                                                    {
                                                        save_active_edit = true;
                                                        ui.close();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            !worker_busy,
                                                            egui::Button::new("Save & Close Edit"),
                                                        )
                                                        .on_hover_text(
                                                            "Save pending changes (if any) and close edit session",
                                                        )
                                                        .clicked()
                                                    {
                                                        save_and_close_edit = true;
                                                        ui.close();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            !worker_busy,
                                                            egui::Button::new("Close Edit"),
                                                        )
                                                        .on_hover_text(
                                                            "End edit session (prompts Save/Discard/Cancel if unsaved changes exist)",
                                                        )
                                                        .clicked()
                                                    {
                                                        close_active_edit = true;
                                                        ui.close();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            !worker_busy,
                                                            egui::Button::new("Manage Metadata..."),
                                                        )
                                                        .on_hover_text(
                                                            "Add, update, or remove metadata across all elements in this active edit layer",
                                                        )
                                                        .clicked()
                                                    {
                                                        manage_metadata_layer_id =
                                                            Some(bnd_id.clone());
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                } else {
                                                    let can_start_edit = !worker_busy
                                                        && is_hvxgrp_layer
                                                        && !is_missing
                                                        && is_writable
                                                        && !other_edit_dirty;
                                                    let start_disabled_reason = if other_edit_dirty {
                                                        "Save or Discard active dirty edit layer first"
                                                    } else if !is_hvxgrp_layer {
                                                        "Only .hvxgrp CAD layers can be edited"
                                                    } else if is_missing {
                                                        "Source .hvxgrp file is missing on disk"
                                                    } else if !is_writable {
                                                        "External Read-Only layer cannot be edited in place"
                                                    } else {
                                                        "Wait for background job to finish"
                                                    };
                                                    if ui
                                                        .add_enabled(
                                                            can_start_edit,
                                                            egui::Button::new("Start Edit"),
                                                        )
                                                        .on_disabled_hover_text(
                                                            start_disabled_reason,
                                                        )
                                                        .clicked()
                                                    {
                                                        start_edit_layer_id = Some(bnd_id.clone());
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                }
                                                if can_build {
                                                    let tin_lbl = if has_surface {
                                                        "Rebuild TIN Surface..."
                                                    } else {
                                                        "Build TIN Surface..."
                                                    };
                                                    if ui.button(tin_lbl).clicked() {
                                                        build_surface_cad_id = Some(bnd_id.clone());
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                }
                                                let can_move_single = !worker_busy
                                                    && !is_missing
                                                    && (!is_external || is_writable);
                                                if ui
                                                    .add_enabled(
                                                        can_move_single,
                                                        egui::Button::new("Move to Group..."),
                                                    )
                                                    .on_disabled_hover_text(
                                                        "External Read-Only or missing layer cannot be moved (use Copy or Unlock)",
                                                    )
                                                    .clicked()
                                                {
                                                    open_layer_transfer = Some((
                                                        GroupDomain::Cad,
                                                        LayerTransferMode::Move,
                                                        bnd_id.clone(),
                                                    ));
                                                    ui.close();
                                                }
                                                if ui
                                                    .add_enabled(
                                                        !worker_busy && !is_missing,
                                                        egui::Button::new("Copy to Group..."),
                                                    )
                                                    .clicked()
                                                {
                                                    open_layer_transfer = Some((
                                                        GroupDomain::Cad,
                                                        LayerTransferMode::Copy,
                                                        bnd_id.clone(),
                                                    ));
                                                    ui.close();
                                                }
                                                ui.separator();
                                                if is_dgn_backed {
                                                    if ui
                                                        .add_enabled(
                                                            !worker_busy && !is_missing,
                                                            egui::Button::new("Save Design (.dgn)"),
                                                        )
                                                        .clicked()
                                                    {
                                                        save_dgn_boundary_id = Some(bnd_id.clone());
                                                        ui.close();
                                                    }
                                                    if let Some(ref dgn_path) = internal_dgn_path {
                                                        if ui
                                                            .add_enabled(
                                                                !worker_busy,
                                                                egui::Button::new(
                                                                    "Convert to Havex (.hvxgrp)...",
                                                                ),
                                                            )
                                                            .on_hover_text(
                                                                "Convert this project .dgn to .hvxgrp and delete the old .dgn",
                                                            )
                                                            .clicked()
                                                        {
                                                            convert_project_dgn_path =
                                                                Some(dgn_path.clone());
                                                            ui.close();
                                                        }
                                                    }
                                                    ui.separator();
                                                }
                                                if is_external {
                                                    if ui
                                                        .add_enabled(
                                                            !worker_busy
                                                                && in_project_mode
                                                                && !is_missing,
                                                            egui::Button::new(
                                                                "Import / Save As into Project...",
                                                            ),
                                                        )
                                                        .clicked()
                                                    {
                                                        adopt_external_target =
                                                            Some(ExternalTargetRef::Boundary(
                                                                bnd_id.clone(),
                                                            ));
                                                        ui.close();
                                                    }
                                                    let unlock_lbl = if is_writable {
                                                        "Lock Read-Only"
                                                    } else {
                                                        "Unlock Edit In-Place..."
                                                    };
                                                    if ui.button(unlock_lbl).clicked() {
                                                        toggle_unlock_external_target =
                                                            Some(ExternalTargetRef::Boundary(
                                                                bnd_id.clone(),
                                                            ));
                                                        ui.close();
                                                    }
                                                    if ui.button("Relink File...").clicked() {
                                                        action.relink_external_target =
                                                            Some(ExternalTargetRef::Boundary(
                                                                bnd_id.clone(),
                                                            ));
                                                        ui.close();
                                                    }
                                                    ui.separator();
                                                }
                                                let can_delete_layer = !is_external
                                                    && !is_dgn_backed
                                                    && in_project_mode
                                                    && is_hvxgrp_layer;
                                                if can_delete_layer {
                                                    if ui
                                                        .button("Delete Layer...")
                                                        .on_hover_text(
                                                            "Delete this layer permanently from its .hvxgrp file",
                                                        )
                                                        .clicked()
                                                    {
                                                        delete_boundary_ids.push(bnd_id.clone());
                                                        ui.close();
                                                    }
                                                } else if ui
                                                    .button("Unload Layer")
                                                    .on_hover_text(
                                                        "Unload from Layer Tree only (external and .dgn files are never deleted)",
                                                    )
                                                    .clicked()
                                                {
                                                    unload_boundary_ids.push(bnd_id.clone());
                                                    ui.close();
                                                }
                                            });
                                            if is_editing_this {
                                                let badge_lbl = if is_this_dirty {
                                                    "[Editing*]"
                                                } else {
                                                    "[Editing]"
                                                };
                                                ui.label(
                                                    crate::theme::text_mono(
                                                        badge_lbl,
                                                        crate::theme::SIZE_MICRO,
                                                    )
                                                    .italics()
                                                    .color(EDITING_ACCENT),
                                                )
                                                .on_hover_text(&layer_hover);
                                            }
                                            paint_external_badge(
                                                ui,
                                                origin_clone.as_ref(),
                                                status_copy,
                                            );
                                        });
                                    });
                                    if clicked_cad_row {
                                        state.select_tree_item_click(
                                            cad_item,
                                            click_ctrl,
                                            click_shift,
                                            &ordered_cad_layer_items,
                                        );
                                    } else if right_clicked_cad_row {
                                        state.select_single_tree_item(cad_item);
                                    }
                                }
                            });
                        });
                    });
                }
            });
            cad_header_resp.context_menu(|ui| {
                if ui.button("Import Group...").clicked() {
                    action.import_cad_group_dgn = true;
                    ui.close();
                }
                if ui.button("New Group...").clicked() {
                    open_new_group = Some(GroupDomain::Cad);
                    ui.close();
                }
                if state.is_project_mode() {
                    ui.separator();
                    if ui
                        .button("Refresh Groups")
                        .on_hover_text(
                            "Re-scan project group/ folder for newly pasted .hvxgrp or .dgn files",
                        )
                        .clicked()
                    {
                        action.refresh_cad_groups = true;
                        ui.close();
                    }
                }
            });

            ui.add_space(2.0);

            // Group 2: Surfaces (Group -> TIN Surfaces)
            let surf_header_resp = show_root_group_header(
                ui,
                "group_surfaces",
                format!("Surfaces ({active_surf_count})"),
                paint_surfaces_icon,
                |ui| {
                    if surface_groups.is_empty() {
                        ui.weak("No surfaces yet. Right-click a CAD layer to Build TIN Surface.");
                    }

                    for (group_name, member_indices) in &surface_groups {
                        let any_visible = member_indices
                            .iter()
                            .any(|&i| state.surfaces.get(i).is_some_and(|s| s.visible));
                        let mut group_vis = any_visible;
                        let group_item = SelectedTreeItem::SurfaceGroup(group_name.clone());
                        let group_selected = state.is_tree_item_selected(&group_item);

                        ui.push_id(("surf_group", group_name), |ui| {
                            let header_id = ui.make_persistent_id((
                                "surf_group_node",
                                state.tree_collapse_generation,
                                group_name,
                            ));
                            let mut cstate =
                                egui::collapsing_header::CollapsingState::load_with_default_open(
                                    ui.ctx(),
                                    header_id,
                                    false,
                                );

                            let mut group_label_text_x = ui.cursor().min.x;
                            let _header_resp = ui.horizontal(|ui| {
                                let toggle_lbl = if cstate.is_open() { "▾" } else { "▸" };
                                if ui.small_button(toggle_lbl).clicked() {
                                    cstate.toggle(ui);
                                }
                                if ui
                                    .add_enabled(
                                        !member_indices.is_empty(),
                                        egui::Checkbox::without_text(&mut group_vis),
                                    )
                                    .changed()
                                {
                                    for &i in member_indices {
                                        if let Some(surf) = state.surfaces.get_mut(i) {
                                            if surf.visible != group_vis {
                                                surf.visible = group_vis;
                                                dirty_surface_ids.push(surf.id.clone());
                                            }
                                        }
                                    }
                                }
                                let lbl_resp = ui
                                    .selectable_label(
                                        group_selected,
                                        crate::theme::text_ui_medium(
                                            group_name.as_str(),
                                            crate::theme::SIZE_UI,
                                        ),
                                    )
                                    .on_hover_text(group_name.as_str());
                                group_label_text_x =
                                    lbl_resp.rect.min.x + ui.spacing().button_padding.x;
                                if lbl_resp.clicked() {
                                    state.select_tree_item_click(
                                        group_item.clone(),
                                        click_ctrl,
                                        click_shift,
                                        &ordered_surf_group_items,
                                    );
                                }
                                if lbl_resp.secondary_clicked()
                                    && !state.is_tree_item_selected(&group_item)
                                {
                                    state.select_single_tree_item(group_item.clone());
                                }
                                let active_sel = state.active_tree_selection();
                                let use_bulk_menu = active_sel.len() > 1
                                    && state.is_tree_item_selected(&group_item);
                                let sfc_group_ro_ext =
                                    state.is_surface_group_read_only_external(group_name);
                                let sfc_group_missing = state.is_tree_item_missing(&group_item);
                                lbl_resp.context_menu(|ui| {
                                    if use_bulk_menu {
                                        show_bulk_selection_context_menu(
                                            ui,
                                            &active_sel,
                                            compute_bulk_selection_flags(state, &active_sel),
                                            worker_busy,
                                            &mut action.zoom_to_items,
                                            &mut open_transfer_selection,
                                            &mut bulk_delete_items,
                                            &mut bulk_unload_items,
                                        );
                                        return;
                                    }
                                    if ui.button("Zoom to").clicked() {
                                        action.zoom_to_items = Some(vec![group_item.clone()]);
                                        ui.close();
                                    }
                                    ui.separator();
                                    if ui.button("Rename Group...").clicked() {
                                        open_rename_group =
                                            Some((GroupDomain::Surface, group_name.clone()));
                                        ui.close();
                                    }
                                    ui.separator();
                                    if ui
                                        .add_enabled(
                                            !worker_busy && !sfc_group_missing && !sfc_group_ro_ext,
                                            egui::Button::new("Move Group to..."),
                                        )
                                        .on_disabled_hover_text(
                                            "External Read-Only or missing surface group cannot be moved (use Copy or Unlock)",
                                        )
                                        .clicked()
                                    {
                                        open_group_transfer = Some((
                                            GroupDomain::Surface,
                                            LayerTransferMode::Move,
                                            vec![group_name.clone()],
                                        ));
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(
                                            !worker_busy && !sfc_group_missing,
                                            egui::Button::new("Copy Group to..."),
                                        )
                                        .clicked()
                                    {
                                        open_group_transfer = Some((
                                            GroupDomain::Surface,
                                            LayerTransferMode::Copy,
                                            vec![group_name.clone()],
                                        ));
                                        ui.close();
                                    }
                                    ui.separator();
                                    let can_delete_sfc_group = state
                                        .resolve_deletable_surface_group_hvxsfc(group_name)
                                        .is_some();
                                    if can_delete_sfc_group {
                                        if ui
                                            .button("Delete Group...")
                                            .on_hover_text(
                                                "Delete this surface group and its .hvxsfc file from disk",
                                            )
                                            .clicked()
                                        {
                                            delete_surface_groups.push(group_name.clone());
                                            ui.close();
                                        }
                                    } else if ui
                                        .button("Unload Group")
                                        .on_hover_text(
                                            "Unload from Layer Tree only (external files are never deleted)",
                                        )
                                        .clicked()
                                    {
                                        unload_surface_groups.push(group_name.clone());
                                        ui.close();
                                    }
                                });
                                ui.label(
                                    crate::theme::text_mono(
                                        format!("{}S", member_indices.len()),
                                        crate::theme::SIZE_MICRO,
                                    )
                                    .color(crate::theme::TEXT_MUTED),
                                );
                            });

                            cstate.show_body_unindented(ui, |ui| {
                                let mut body_rect = ui.available_rect_before_wrap();
                                body_rect.min.x = group_label_text_x.clamp(
                                    body_rect.min.x,
                                    (body_rect.max.x - 24.0).max(body_rect.min.x),
                                );
                                ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                            if member_indices.is_empty() {
                                ui.weak("Empty surface group.");
                            }
                            for &idx in member_indices {
                                let Some(surf) = state.surfaces.get_mut(idx) else {
                                    continue;
                                };
                                let surf_id = surf.id.clone();
                                let surf_item = SelectedTreeItem::Surface(surf_id.clone());
                                let is_sel = state.selected_tree_items.contains(&surf_item)
                                    || state.selected_tree_item.as_ref() == Some(&surf_item);
                                let use_bulk_menu =
                                    initial_sel.len() > 1 && initial_sel.contains(&surf_item);
                                let mut clicked_surf_row = false;
                                let mut right_clicked_surf_row = false;
                                let swatch_color = match surf.color_choice {
                                    SurfaceColorChoice::Solid => surf.solid_color,
                                    SurfaceColorChoice::Hypsometric => [0.35, 0.72, 0.65, 1.0],
                                    SurfaceColorChoice::OverdigDeviation => [0.85, 0.42, 0.35, 1.0],
                                };
                                let is_external = surf.is_external();
                                let is_writable = surf.is_writable();
                                let is_missing = surf.is_missing();
                                let is_cold = surf.is_cold();
                                let is_hvxsfc = surf.hvxsfc_cold_source.is_some();
                                let tri_count = surf.triangle_count();
                                let origin_clone = surf.source_origin.clone();
                                let status_copy = surf.source_status;
                                let hover_text = if is_cold {
                                    format!("{} ({tri_count} tris) [Cold — toggle visible to load]", surf.name)
                                } else {
                                    format!("{} ({tri_count} tris)", surf.name)
                                };

                                ui.push_id(&surf_id, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(egui::Checkbox::without_text(&mut surf.visible))
                                            .changed()
                                        {
                                            dirty_surface_ids.push(surf_id.clone());
                                        }
                                        paint_color_swatch(ui, swatch_color);
                                        let lbl_resp = ui
                                            .selectable_label(
                                                is_sel,
                                                crate::theme::text_mono(&surf.name, tree_font_size),
                                            )
                                            .on_hover_text(&hover_text);
                                        if lbl_resp.clicked() {
                                            clicked_surf_row = true;
                                        }
                                        if lbl_resp.secondary_clicked() && !is_sel {
                                            right_clicked_surf_row = true;
                                        }
                                        lbl_resp.context_menu(|ui| {
                                            if use_bulk_menu {
                                                show_bulk_selection_context_menu(
                                                    ui,
                                                    &initial_sel,
                                                    bulk_flags,
                                                    worker_busy,
                                                    &mut action.zoom_to_items,
                                                    &mut open_transfer_selection,
                                                    &mut bulk_delete_items,
                                                    &mut bulk_unload_items,
                                                );
                                                return;
                                            }
                                            if ui.button("Zoom to").clicked() {
                                                action.zoom_to_items = Some(vec![
                                                    SelectedTreeItem::Surface(surf_id.clone()),
                                                ]);
                                                ui.close();
                                            }
                                            ui.separator();
                                            let can_move_single = !worker_busy
                                                && !is_missing
                                                && (!is_external || is_writable);
                                            if ui
                                                .add_enabled(
                                                    can_move_single,
                                                    egui::Button::new("Move to Group..."),
                                                )
                                                .on_disabled_hover_text(
                                                    "External Read-Only or missing surface cannot be moved (use Copy or Unlock)",
                                                )
                                                .clicked()
                                            {
                                                open_layer_transfer = Some((
                                                    GroupDomain::Surface,
                                                    LayerTransferMode::Move,
                                                    surf_id.clone(),
                                                ));
                                                ui.close();
                                            }
                                            if ui
                                                .add_enabled(
                                                    !worker_busy && !is_missing,
                                                    egui::Button::new("Copy to Group..."),
                                                )
                                                .clicked()
                                            {
                                                open_layer_transfer = Some((
                                                    GroupDomain::Surface,
                                                    LayerTransferMode::Copy,
                                                    surf_id.clone(),
                                                ));
                                                ui.close();
                                            }
                                            ui.separator();
                                            if is_external {
                                                if ui
                                                    .add_enabled(
                                                        !worker_busy
                                                            && in_project_mode
                                                            && !is_missing,
                                                        egui::Button::new(
                                                            "Import / Save As into Project...",
                                                        ),
                                                    )
                                                    .clicked()
                                                {
                                                    adopt_external_target = Some(
                                                        ExternalTargetRef::Surface(surf_id.clone()),
                                                    );
                                                    ui.close();
                                                }
                                                let unlock_lbl = if is_writable {
                                                    "Lock Read-Only"
                                                } else {
                                                    "Unlock Edit In-Place..."
                                                };
                                                if ui.button(unlock_lbl).clicked() {
                                                    toggle_unlock_external_target = Some(
                                                        ExternalTargetRef::Surface(surf_id.clone()),
                                                    );
                                                    ui.close();
                                                }
                                                if ui.button("Relink File...").clicked() {
                                                    action.relink_external_target = Some(
                                                        ExternalTargetRef::Surface(surf_id.clone()),
                                                    );
                                                    ui.close();
                                                }
                                                ui.separator();
                                            }
                                            if is_hvxsfc && !is_external && in_project_mode {
                                                if ui
                                                    .button("Delete Surface...")
                                                    .on_hover_text(
                                                        "Delete this surface permanently from its .hvxsfc file",
                                                    )
                                                    .clicked()
                                                {
                                                    delete_surface_ids.push(surf_id.clone());
                                                    ui.close();
                                                }
                                            } else if ui
                                                .button("Unload Surface")
                                                .on_hover_text(
                                                    "Unload from Layer Tree only (external files are never deleted)",
                                                )
                                                .clicked()
                                            {
                                                unload_surface_ids.push(surf_id.clone());
                                                ui.close();
                                            }
                                        });
                                        if is_cold {
                                            ui.label(
                                                crate::theme::text_mono(
                                                    "[Cold]",
                                                    crate::theme::SIZE_MICRO,
                                                )
                                                .color(Color32::from_rgb(130, 175, 220)),
                                            );
                                        }
                                        paint_external_badge(
                                            ui,
                                            origin_clone.as_ref(),
                                            status_copy,
                                        );
                                    });
                                });
                                if clicked_surf_row {
                                    state.select_tree_item_click(
                                        surf_item,
                                        click_ctrl,
                                        click_shift,
                                        &ordered_surf_items,
                                    );
                                } else if right_clicked_surf_row {
                                    state.select_single_tree_item(surf_item);
                                }
                            }
                            });
                            });
                        });
                    }
                });
            surf_header_resp.context_menu(|ui| {
                if ui.button("+ Open Surface Group (.hvxsfc)...").clicked() {
                    action.open_surface_group_hvxsfc = true;
                    ui.close();
                }
                if ui.button("New Group...").clicked() {
                    open_new_group = Some(GroupDomain::Surface);
                    ui.close();
                }
            });
        });

    // Interactive horizontal splitter between Layer Tree (upper) and Properties (lower).
    let (splitter_rect, splitter_resp) = ui.allocate_exact_size(
        EguiVec2::new(ui.available_width(), splitter_h),
        Sense::click_and_drag(),
    );
    if splitter_resp.hovered() || splitter_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if splitter_resp.dragged() {
        let new_tree_h = (tree_h + splitter_resp.drag_delta().y).clamp(min_pane_h, max_tree_h);
        let new_ratio = (new_tree_h / available_h).clamp(0.1, 0.9);
        ui.ctx()
            .data_mut(|d| d.insert_persisted(split_id, new_ratio));
    } else if splitter_resp.double_clicked() {
        ui.ctx()
            .data_mut(|d| d.insert_persisted(split_id, 0.52_f32));
    }
    if ui.is_rect_visible(splitter_rect) {
        let y = splitter_rect.center().y;
        let line_color = if splitter_resp.dragged() {
            ui.visuals().selection.stroke.color
        } else if splitter_resp.hovered() {
            ui.visuals().widgets.hovered.fg_stroke.color
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        let painter = ui.painter();
        painter.line_segment(
            [
                egui::pos2(splitter_rect.left(), y),
                egui::pos2(splitter_rect.right(), y),
            ],
            egui::Stroke::new(1.0, line_color),
        );
        let grip_half_w = 18.0_f32.min(splitter_rect.width() * 0.2);
        painter.line_segment(
            [
                egui::pos2(splitter_rect.center().x - grip_half_w, y),
                egui::pos2(splitter_rect.center().x + grip_half_w, y),
            ],
            egui::Stroke::new(2.5, line_color),
        );
    }

    // -------------------------------------------------------------------------
    // Lower Pane: Contextual Properties Inspector / Display Order Tab
    // -------------------------------------------------------------------------
    let mut display_toggle: Option<(String, bool)> = None;
    let mut display_move_up: Option<String> = None;
    let mut display_move_down: Option<String> = None;

    let active_display_ids = state.active_display_order_ids();
    let bottom_tab_bar_h = (layer_tree_font_size + 16.0).max(26.0);
    let lower_content_h = (ui.available_height() - bottom_tab_bar_h).max(40.0);

    match state.lower_pane_tab {
        LowerPaneTab::Properties => {
            let surface_options: Vec<(String, String)> = state
                .surfaces
                .iter()
                .map(|s| (s.id.clone(), s.name.clone()))
                .collect();

            let active_selection = state.active_tree_selection();
            let selected = state.selected_tree_item.clone();
            egui::ScrollArea::both()
        .id_salt("layer_properties_scroll")
        .max_height(lower_content_h)
        .min_scrolled_height(lower_content_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if active_selection.len() > 1 {
                let kind = active_selection[0].kind();
                let count = active_selection.len();
                let sel_flags = compute_bulk_selection_flags(state, &active_selection);
                let mut clear_sel = false;

                ui.group(|ui| {
                    ui.strong(format!("{count} {} selected", kind.plural_label()));
                    if sel_flags.any_ro_external {
                        ui.small(
                            RichText::new(
                                "Contains [External] Read-Only item(s): Move & Delete blocked (use Copy or Unload).",
                            )
                            .color(Color32::from_rgb(240, 185, 75)),
                        );
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !worker_busy
                                    && !sel_flags.any_missing
                                    && !sel_flags.any_ro_external,
                                egui::Button::new("Move to Group...").small(),
                            )
                            .clicked()
                        {
                            open_transfer_selection = Some(LayerTransferMode::Move);
                        }
                        if ui
                            .add_enabled(
                                !worker_busy && !sel_flags.any_missing,
                                egui::Button::new("Copy to Group...").small(),
                            )
                            .clicked()
                        {
                            open_transfer_selection = Some(LayerTransferMode::Copy);
                        }
                        if !sel_flags.any_ro_external {
                            let del_lbl = if sel_flags.any_disk_deletable {
                                "Delete..."
                            } else {
                                "Delete"
                            };
                            if ui
                                .add_enabled(!worker_busy, egui::Button::new(del_lbl).small())
                                .clicked()
                            {
                                bulk_delete_items = Some(active_selection.clone());
                            }
                        } else if ui
                            .add_enabled(!worker_busy, egui::Button::new("Unload Selected").small())
                            .clicked()
                        {
                            bulk_unload_items = Some(active_selection.clone());
                        }
                        if ui.small_button("Clear Selection").clicked() {
                            clear_sel = true;
                        }
                    });
                });
                if clear_sel {
                    state.clear_tree_selection();
                }
                return;
            }
            match selected {
            None => {
                ui.weak("Select a CAD layer or Surface above to inspect its properties.");
            }
            Some(SelectedTreeItem::CadFile(ref group_name)) => {
                let exists = state.cad_groups.iter().any(|g| g == group_name)
                    || state
                        .boundaries
                        .iter()
                        .any(|b| b.resolved_file_group() == *group_name);
                let members: Vec<usize> = state
                    .boundaries
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.resolved_file_group() == *group_name)
                    .map(|(i, _)| i)
                    .collect();
                if !exists {
                    ui.weak("Selected CAD group is no longer loaded.");
                } else {
                    let poly_total: usize = members
                        .iter()
                        .map(|&i| state.boundaries[i].features.len())
                        .sum();
                    let text_total: usize = members
                        .iter()
                        .map(|&i| state.boundaries[i].plain_text_count())
                        .sum();
                    let anno_total: usize = members
                        .iter()
                        .map(|&i| state.boundaries[i].annotation_count())
                        .sum();
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            ui.strong(group_name);
                            ui.weak("(CAD Group)");
                        });
                        ui.small(format!(
                            "Layers: {} | Closed polygons: {} | Texts: {} | Annotations: {}",
                            members.len(),
                            poly_total,
                            text_total,
                            anno_total
                        ));
                        ui.horizontal_wrapped(|ui| {
                            let group_ro_ext = state.is_cad_group_read_only_external(group_name);
                            if ui
                                .add_enabled(
                                    !worker_busy && !group_ro_ext,
                                    egui::Button::new("New Layer...").small(),
                                )
                                .clicked()
                            {
                                open_new_cad_layer_in_group = Some(group_name.clone());
                            }
                            if ui.small_button("Import Layer...").clicked() {
                                action.import_cad_layer_into_group = Some(group_name.clone());
                            }
                            if ui.small_button("Rename...").clicked() {
                                open_rename_group = Some((GroupDomain::Cad, group_name.clone()));
                            }
                            if !members.is_empty() && ui.small_button("Show All").clicked() {
                                for &i in &members {
                                    if let Some(bnd) = state.boundaries.get_mut(i) {
                                        if !bnd.visible {
                                            bnd.visible = true;
                                            dirty_boundary_vis_ids.push(bnd.id.clone());
                                        }
                                    }
                                }
                            }
                            if !members.is_empty() && ui.small_button("Hide All").clicked() {
                                for &i in &members {
                                    if let Some(bnd) = state.boundaries.get_mut(i) {
                                        if bnd.visible {
                                            bnd.visible = false;
                                            dirty_boundary_vis_ids.push(bnd.id.clone());
                                        }
                                    }
                                }
                            }
                            if state
                                .resolve_deletable_cad_group_hvxgrp(group_name)
                                .is_some()
                            {
                                if ui.small_button("Delete Group...").clicked() {
                                    delete_file_groups.push(group_name.clone());
                                }
                            } else if ui.small_button("Unload Group").clicked() {
                                unload_file_groups.push(group_name.clone());
                            }
                        });
                    });
                }
            }
            Some(SelectedTreeItem::SurfaceGroup(ref group_name)) => {
                let exists = state.surface_groups.iter().any(|g| g == group_name)
                    || state
                        .surfaces
                        .iter()
                        .any(|s| s.resolved_group_name() == *group_name);
                let members: Vec<usize> = state
                    .surfaces
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.resolved_group_name() == *group_name)
                    .map(|(i, _)| i)
                    .collect();
                if !exists {
                    ui.weak("Selected surface group is no longer loaded.");
                } else {
                    let tri_total: usize = members
                        .iter()
                        .map(|&i| state.surfaces[i].triangle_count())
                        .sum();
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            ui.strong(group_name);
                            ui.weak("(Surface Group)");
                        });
                        ui.small(format!(
                            "Surfaces: {} | Total triangles: {}",
                            members.len(),
                            tri_total
                        ));
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("Rename...").clicked() {
                                open_rename_group =
                                    Some((GroupDomain::Surface, group_name.clone()));
                            }
                            if !members.is_empty() && ui.small_button("Show All").clicked() {
                                for &i in &members {
                                    if let Some(surf) = state.surfaces.get_mut(i) {
                                        if !surf.visible {
                                            surf.visible = true;
                                            dirty_surface_ids.push(surf.id.clone());
                                        }
                                    }
                                }
                            }
                            if !members.is_empty() && ui.small_button("Hide All").clicked() {
                                for &i in &members {
                                    if let Some(surf) = state.surfaces.get_mut(i) {
                                        if surf.visible {
                                            surf.visible = false;
                                            dirty_surface_ids.push(surf.id.clone());
                                        }
                                    }
                                }
                            }
                            if state
                                .resolve_deletable_surface_group_hvxsfc(group_name)
                                .is_some()
                            {
                                if ui.small_button("Delete Group...").clicked() {
                                    delete_surface_groups.push(group_name.clone());
                                }
                            } else if ui.small_button("Unload Group").clicked() {
                                unload_surface_groups.push(group_name.clone());
                            }
                        });
                    });
                }
            }
            Some(SelectedTreeItem::CadLayer(ref cad_id)) => {
                if let Some(bnd) = state.boundaries.iter_mut().find(|b| b.id == *cad_id) {
                    let can_build = bnd.can_build_surface();
                    let (str_cnt, face_cnt, pt_cnt) = bnd.raw_data.as_ref().map_or((0, 0, 0), |r| {
                        (
                            r.strings.polylines.len(),
                            r.mesh.triangles.len(),
                            r.points.len(),
                        )
                    });
                    let poly_cnt = bnd.features.len();

                    ui.push_id(("props_cad", cad_id), |ui| {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                ui.strong(&bnd.name);
                                ui.weak("(CAD Layer)");
                                if ui.small_button("Unload").clicked() {
                                    unload_boundary_ids.push(cad_id.clone());
                                }
                            });

                            ui.small(format!(
                                "Strings: {str_cnt} | 3DFACE: {face_cnt} | Points: {pt_cnt} | Polygons: {poly_cnt}"
                            ));
                            if let Some(ref origin) = bnd.source_origin {
                                match origin {
                                    AssetOrigin::Internal { rel_path } => {
                                        ui.small(format!("Project Asset: {rel_path}"));
                                    }
                                    AssetOrigin::External {
                                        abs_path,
                                        writable_unlocked,
                                        ..
                                    } => {
                                        let is_missing =
                                            bnd.source_status == ExternalLinkStatus::Missing;
                                        ui.horizontal_wrapped(|ui| {
                                            paint_external_badge(
                                                ui,
                                                Some(origin),
                                                bnd.source_status,
                                            );
                                            ui.small(abs_path);
                                        });
                                        ui.horizontal_wrapped(|ui| {
                                            if ui
                                                .add_enabled(
                                                    !worker_busy
                                                        && in_project_mode
                                                        && !is_missing,
                                                    egui::Button::new("Import into Project...")
                                                        .small(),
                                                )
                                                .clicked()
                                            {
                                                adopt_external_target =
                                                    Some(ExternalTargetRef::Boundary(
                                                        cad_id.clone(),
                                                    ));
                                            }
                                            let lbl = if *writable_unlocked {
                                                "Lock Read-Only"
                                            } else {
                                                "Unlock Edit In-Place..."
                                            };
                                            if ui.small_button(lbl).clicked() {
                                                toggle_unlock_external_target =
                                                    Some(ExternalTargetRef::Boundary(
                                                        cad_id.clone(),
                                                    ));
                                            }
                                            if ui.small_button("Relink File...").clicked() {
                                                action.relink_external_target =
                                                    Some(ExternalTargetRef::Boundary(
                                                        cad_id.clone(),
                                                    ));
                                            }
                                        });
                                    }
                                }
                            }

                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add_enabled(can_build, egui::Button::new("Build Surface (TIN)"))
                                    .on_hover_text(
                                        "Generate a TIN surface in Surfaces group from this CAD layer (uses 3DFACE directly or builds 2.5D CDT)",
                                    )
                                    .clicked()
                                {
                                    build_surface_cad_id = Some(cad_id.clone());
                                }
                                ui.label("Color:");
                                if ui
                                    .color_edit_button_rgba_unmultiplied(&mut bnd.color)
                                    .changed()
                                {
                                    dirty_boundary_color_ids.push(cad_id.clone());
                                }
                                ui.label("Width:");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut bnd.line_width_px)
                                            .speed(0.1)
                                            .range(1.0..=8.0)
                                            .suffix(" px"),
                                    )
                                    .changed()
                                {
                                    dirty_boundary_color_ids.push(cad_id.clone());
                                }
                                let prev_lt = bnd.linetype.clone();
                                egui::ComboBox::from_id_salt(("cad_ltype", cad_id))
                                    .width(86.0)
                                    .selected_text(bnd.linetype.display_label())
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut bnd.linetype,
                                            LineTypePattern::Solid,
                                            "Solid",
                                        );
                                        ui.selectable_value(
                                            &mut bnd.linetype,
                                            LineTypePattern::Dashed,
                                            "Dashed",
                                        );
                                        ui.selectable_value(
                                            &mut bnd.linetype,
                                            LineTypePattern::Dotted,
                                            "Dotted",
                                        );
                                        ui.selectable_value(
                                            &mut bnd.linetype,
                                            LineTypePattern::DashDot,
                                            "Dash-Dot",
                                        );
                                        ui.selectable_value(
                                            &mut bnd.linetype,
                                            LineTypePattern::DashDotDot,
                                            "Dash-Dot-Dot",
                                        );
                                        ui.selectable_value(
                                            &mut bnd.linetype,
                                            LineTypePattern::Center,
                                            "Center",
                                        );
                                    });
                                if bnd.linetype != prev_lt {
                                    dirty_boundary_color_ids.push(cad_id.clone());
                                }
                                if ui
                                    .checkbox(&mut bnd.use_entity_styles, "CAD Entity Style")
                                    .on_hover_text(
                                        "Respect per-entity DXF color, lineweight, and linetype overrides (uncheck to force layer style)",
                                    )
                                    .changed()
                                {
                                    dirty_boundary_color_ids.push(cad_id.clone());
                                }
                                let plain_txt_cnt = bnd.plain_text_count();
                                if plain_txt_cnt > 0 {
                                    ui.checkbox(
                                        &mut bnd.show_texts,
                                        format!("Text ({plain_txt_cnt})"),
                                    );
                                }
                                let anno_cnt = bnd.annotation_count();
                                if anno_cnt > 0 {
                                    ui.checkbox(
                                        &mut bnd.show_annotations,
                                        format!("Annotation ({anno_cnt})"),
                                    );
                                }
                            });

                            if !bnd.features.is_empty() {
                                ui.separator();
                                ui.small(format!(
                                    "Closed Polygons ({poly_cnt}) — pickable in 3D for Crop & Volume:"
                                ));
                                egui::ScrollArea::both()
                                    .id_salt(("cad_poly_list", cad_id))
                                    .max_height(130.0)
                                    .show(ui, |ui| {
                                        ui.style_mut().wrap_mode =
                                            Some(egui::TextWrapMode::Extend);
                                        for feat in &bnd.features {
                                            ui.horizontal(|ui| {
                                                if ui
                                                    .small_button("Zoom")
                                                    .on_hover_text("Zoom camera to this polygon")
                                                    .clicked()
                                                {
                                                    action.zoom_to_polygon =
                                                        Some((cad_id.clone(), feat.id));
                                                }
                                                ui.small(format!(
                                                    "#{} {} ({:.0} m²)",
                                                    feat.id, feat.label, feat.area_2d
                                                ));
                                            });
                                        }
                                    });
                            }
                        });
                    });
                } else {
                    ui.weak("Selected CAD layer is no longer loaded.");
                }
            }
            Some(SelectedTreeItem::Surface(ref surf_id)) => {
                let (is_resident, vram_bytes) = state
                    .mesh_manager
                    .get(surf_id)
                    .map_or((false, 0), |e| (e.is_uploaded(), e.resident_vram_bytes()));

                if let Some(surf) = state.surfaces.iter_mut().find(|s| s.id == *surf_id) {
                    let mut changed = false;
                    let tri_count = surf.triangle_count();
                    let vtx_count = surf.vertex_count();
                    let area_m2 = surf.active_area_2d_m2;
                    let is_cold = surf.is_cold();

                    ui.push_id(("props_surf", surf_id), |ui| {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                ui.strong(&surf.name);
                                ui.weak("(Surface)");
                                let badge = if is_cold {
                                    "Cold".to_string()
                                } else if is_resident {
                                    format!(
                                        "GPU {:.1} MB",
                                        vram_bytes as f64 / (1024.0 * 1024.0)
                                    )
                                } else {
                                    "Warm".to_string()
                                };
                                ui.small(badge);
                                if is_cold && ui.small_button("Load").clicked() {
                                    hydrate_surface_ids.push(surf_id.clone());
                                }
                                if ui.small_button("Unload").clicked() {
                                    unload_surface_ids.push(surf_id.clone());
                                }
                            });

                            ui.small(format!(
                                "Vertices: {vtx_count} | Triangles: {tri_count} | Area: {area_m2:.1} m²"
                            ));

                            ui.separator();

                            // Visual display toggles (Mesh, Wireframe, Breaklines, Contours)
                            ui.horizontal_wrapped(|ui| {
                                if ui.checkbox(&mut surf.show_mesh, "Mesh").changed() {
                                    changed = true;
                                }
                                if ui.checkbox(&mut surf.show_wireframe, "Wireframe").changed() {
                                    changed = true;
                                }
                                if ui.checkbox(&mut surf.show_breaklines, "Breaklines").changed() {
                                    changed = true;
                                }
                                if ui.checkbox(&mut surf.show_contours, "Contours").changed() {
                                    changed = true;
                                }
                            });

                            if surf.show_wireframe || surf.show_breaklines {
                                ui.horizontal_wrapped(|ui| {
                                    if surf.show_wireframe {
                                        ui.label("Wire:");
                                        if ui
                                            .color_edit_button_rgba_unmultiplied(
                                                &mut surf.wireframe_color,
                                            )
                                            .changed()
                                        {
                                            surf.wireframe_built = false;
                                            changed = true;
                                        }
                                    }
                                    if surf.show_breaklines {
                                        ui.label("Break:");
                                        if ui
                                            .color_edit_button_rgba_unmultiplied(
                                                &mut surf.breakline_color,
                                            )
                                            .changed()
                                        {
                                            surf.breaklines_built = false;
                                            changed = true;
                                        }
                                    }
                                });
                            }

                            if surf.show_contours {
                                ui.horizontal(|ui| {
                                    ui.label("Interval (m):");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.contour_interval)
                                                .speed(0.5)
                                                .range(0.1..=500.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.label("Major:");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.contour_major_interval)
                                                .speed(1.0)
                                                .range(0.5..=2000.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                });
                            }

                            ui.horizontal(|ui| {
                                ui.label("Shading:");
                                if ui
                                    .selectable_value(
                                        &mut surf.shading_mode,
                                        ShadingMode::Flat,
                                        "Flat",
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut surf.shading_mode,
                                        ShadingMode::Smooth,
                                        "Smooth",
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Color:");
                                egui::ComboBox::from_id_salt("color_mode")
                                    .selected_text(match surf.color_choice {
                                        SurfaceColorChoice::Solid => "Solid",
                                        SurfaceColorChoice::Hypsometric => "Hypsometric",
                                        SurfaceColorChoice::OverdigDeviation => "Overdig/Underdig",
                                    })
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_value(
                                                &mut surf.color_choice,
                                                SurfaceColorChoice::Solid,
                                                "Solid",
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                        if ui
                                            .selectable_value(
                                                &mut surf.color_choice,
                                                SurfaceColorChoice::Hypsometric,
                                                "Hypsometric",
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                        if ui
                                            .selectable_value(
                                                &mut surf.color_choice,
                                                SurfaceColorChoice::OverdigDeviation,
                                                "Overdig/Underdig",
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                    });

                                if surf.color_choice == SurfaceColorChoice::Solid
                                    && ui
                                        .color_edit_button_rgba_unmultiplied(&mut surf.solid_color)
                                        .changed()
                                {
                                    changed = true;
                                }
                            });

                            if surf.color_choice == SurfaceColorChoice::Hypsometric {
                                if let Some(aabb) = surf.bounds_aabb() {
                                    ui.small(format!(
                                        "Elevation Z: {:.2} m .. {:.2} m",
                                        aabb.min.z, aabb.max.z
                                    ));
                                }
                            }

                            if surf.color_choice == SurfaceColorChoice::OverdigDeviation {
                                let selected_design_label = surf
                                    .overdig_design_layer_id
                                    .as_deref()
                                    .and_then(|id| {
                                        surface_options
                                            .iter()
                                            .find(|(oid, _)| oid == id)
                                            .map(|(_, n)| n.as_str())
                                    })
                                    .unwrap_or("(Select Design Surface)");

                                ui.horizontal(|ui| {
                                    ui.label("Design:");
                                    egui::ComboBox::from_id_salt("overdig_design")
                                        .selected_text(selected_design_label)
                                        .show_ui(ui, |ui| {
                                            for (oid, oname) in &surface_options {
                                                if oid == &surf.id {
                                                    continue;
                                                }
                                                if ui
                                                    .selectable_value(
                                                        &mut surf.overdig_design_layer_id,
                                                        Some(oid.clone()),
                                                        oname,
                                                    )
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                            }
                                        });
                                });

                                ui.horizontal(|ui| {
                                    ui.label("Tol ±τ (m):");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.overdig_tolerance_m)
                                                .speed(0.01)
                                                .range(0.0..=50.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.label("Max:");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.overdig_max_abs_dev_m)
                                                .speed(0.1)
                                                .range(0.1..=200.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                });
                            }
                        });
                    });

                    if changed {
                        dirty_surface_ids.push(surf_id.clone());
                    }
                } else {
                    ui.weak("Selected surface is no longer loaded.");
                }
            }
        }
        });
        }
        LowerPaneTab::Display => {
            egui::ScrollArea::both()
                .id_salt("layer_display_order_scroll")
                .max_height(lower_content_h)
                .min_scrolled_height(lower_content_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.horizontal(|ui| {
                        ui.small(
                            RichText::new("Top = front on coplanar overlap (3D depth preserved)")
                                .weak(),
                        );
                    });
                    ui.separator();

                    if active_display_ids.is_empty() {
                        ui.weak("No active layers checked in Layer Tree.");
                    } else {
                        let list_len = active_display_ids.len();
                        let row_font = layer_tree_font_size;

                        for (idx, layer_id) in active_display_ids.iter().enumerate() {
                            let info: Option<(&str, [f32; 4], bool, bool)> =
                                if let Some(s) = state.surfaces.iter().find(|s| s.id == *layer_id) {
                                    Some((s.name.as_str(), s.solid_color, s.display_visible, true))
                                } else {
                                    state
                                        .boundaries
                                        .iter()
                                        .find(|b| b.id == *layer_id)
                                        .map(|b| (b.name.as_str(), b.color, b.display_visible, false))
                                };
                            let Some((name, color, lamp_on, is_surface)) = info else {
                                continue;
                            };
                            let name_owned = name.to_string();
                            let disp_item = if is_surface {
                                SelectedTreeItem::Surface(layer_id.clone())
                            } else {
                                SelectedTreeItem::CadLayer(layer_id.clone())
                            };
                            let is_sel = state.is_tree_item_selected(&disp_item);

                            ui.push_id(layer_id, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 3.0;
                                    let lamp_resp = paint_lamp_button(ui, lamp_on).on_hover_text(
                                        if lamp_on {
                                            "Turn off temporarily in viewport (stays loaded in Layer Tree)"
                                        } else {
                                            "Turn on in viewport"
                                        },
                                    );
                                    if lamp_resp.clicked() {
                                        display_toggle = Some((layer_id.clone(), !lamp_on));
                                    }

                                    if ui
                                        .add_enabled(idx > 0, egui::Button::new("↑").small())
                                        .on_hover_text("Move up in display order")
                                        .clicked()
                                    {
                                        display_move_up = Some(layer_id.clone());
                                    }
                                    if ui
                                        .add_enabled(
                                            idx + 1 < list_len,
                                            egui::Button::new("↓").small(),
                                        )
                                        .on_hover_text("Move down in display order")
                                        .clicked()
                                    {
                                        display_move_down = Some(layer_id.clone());
                                    }

                                    paint_color_swatch(ui, color);
                                    ui.small(
                                        RichText::new(if is_surface { "S" } else { "C" }).weak(),
                                    );

                                    let mut label_text = RichText::new(&name_owned).size(row_font);
                                    if !lamp_on {
                                        label_text = label_text.weak();
                                    }
                                    if ui
                                        .selectable_label(is_sel, label_text)
                                        .on_hover_text(&name_owned)
                                        .clicked()
                                    {
                                        state.select_single_tree_item(disp_item);
                                    }
                                });
                            });
                        }
                    }
                });
        }
    }

    // Bottom sub-tab bar pinned at the bottom of the lower pane (`Properties` | `Display`).
    ui.separator();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if ui
            .selectable_label(
                state.lower_pane_tab == LowerPaneTab::Properties,
                RichText::new("Properties").size(layer_tree_font_size),
            )
            .clicked()
        {
            state.lower_pane_tab = LowerPaneTab::Properties;
        }
        let display_label = if active_display_ids.is_empty() {
            "Display".to_string()
        } else {
            format!("Display ({})", active_display_ids.len())
        };
        if ui
            .selectable_label(
                state.lower_pane_tab == LowerPaneTab::Display,
                RichText::new(display_label).size(layer_tree_font_size),
            )
            .clicked()
        {
            state.lower_pane_tab = LowerPaneTab::Display;
        }
    });

    // Execute deferred state mutations cleanly.
    if let Some((layer_id, lamp_on)) = display_toggle {
        if let Err(err) = state.set_layer_display_visible(&layer_id, lamp_on) {
            state.last_error = Some(err.to_string());
        }
    }
    if let Some(layer_id) = display_move_up {
        state.move_display_layer_up(&layer_id);
    }
    if let Some(layer_id) = display_move_down {
        state.move_display_layer_down(&layer_id);
    }
    if let Some(cad_id) = build_surface_cad_id {
        if let Err(err) = state.open_build_tin_dialog(&cad_id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in hydrate_surface_ids {
        if let Err(err) = state.hydrate_surface_layer(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in dirty_surface_ids {
        if let Err(err) = state.sync_surface_layer(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in delete_surface_ids {
        state.request_delete_surface(&id);
    }

    for id in delete_boundary_ids {
        state.request_delete_cad_layer(&id);
    }

    for group_name in delete_file_groups {
        state.request_delete_cad_group(&group_name);
    }

    for group_name in delete_surface_groups {
        state.request_delete_surface_group(&group_name);
    }

    for id in dirty_boundary_vis_ids {
        if let Err(err) = state.sync_boundary_layer(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in dirty_boundary_color_ids {
        if let Err(err) = state.sync_boundary_layer_color(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in unload_surface_ids {
        if let Err(err) = state.unload_surface_from_active_viewport(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in unload_boundary_ids {
        if let Err(err) = state.unload_boundary_from_active_viewport(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for group_name in unload_file_groups {
        state.unload_cad_file_group(&group_name);
    }

    for group_name in unload_surface_groups {
        state.unload_surface_group(&group_name);
    }

    if let Some(domain) = open_new_group {
        state.open_new_group_dialog(domain);
    }

    if let Some(group_name) = open_new_cad_layer_in_group {
        state.open_new_cad_layer_dialog(group_name);
    }

    if let Some((domain, old_name)) = open_rename_group {
        state.open_rename_group_dialog(domain, old_name);
    }

    if let Some(layer_id) = start_edit_layer_id {
        if let Err(err) = state.start_edit_session_from_tree(&layer_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if save_active_edit {
        if let Err(err) = state.save_active_edit_layer() {
            state.last_error = Some(err.to_string());
        }
    }

    if save_and_close_edit {
        if let Err(err) = state.save_and_close_edit_session() {
            state.last_error = Some(err.to_string());
        }
    }

    if close_active_edit {
        state.request_stop_edit_session();
    }

    if let Some(layer_id) = manage_metadata_layer_id {
        if let Err(err) = state.open_manage_metadata_dialog(&layer_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some((domain, mode, layer_id)) = open_layer_transfer {
        if let Err(err) = state.open_layer_transfer_dialog(domain, mode, &layer_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some((domain, mode, groups)) = open_group_transfer {
        if let Err(err) = state.open_group_transfer_dialog_batch(domain, mode, &groups) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(mode) = open_transfer_selection {
        if let Err(err) = state.open_transfer_dialog_for_selection(mode) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(items) = bulk_delete_items {
        if let Err(err) = state.request_delete_tree_items(&items) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(items) = bulk_unload_items {
        if let Err(err) = state.unload_tree_items_batch(&items) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(target) = adopt_external_target {
        if let Err(err) = state.open_adopt_asset_modal(target) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(target) = toggle_unlock_external_target {
        if let Err(err) = state.request_toggle_unlock_external(target) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(boundary_id) = save_dgn_boundary_id {
        if let Err(err) = state.dispatch_save_dgn_layer_file(&boundary_id) {
            if !matches!(
                err,
                crate::state::AppError::Io(havex_io::IoError::ReadOnlyExternalAsset { .. })
            ) {
                state.last_error = Some(err.to_string());
            }
        }
    }

    if let Some(dgn_path) = convert_project_dgn_path {
        if let Err(err) = state.open_convert_project_dgn_modal(dgn_path) {
            state.last_error = Some(err.to_string());
        }
    }

    action
}

#[derive(Debug, Clone, Copy)]
struct BulkSelectionFlags {
    any_ro_external: bool,
    any_missing: bool,
    any_disk_deletable: bool,
}

fn compute_bulk_selection_flags(
    state: &AppState,
    selection: &[SelectedTreeItem],
) -> BulkSelectionFlags {
    BulkSelectionFlags {
        any_ro_external: selection
            .iter()
            .any(|it| state.is_tree_item_read_only_external(it)),
        any_missing: selection.iter().any(|it| state.is_tree_item_missing(it)),
        any_disk_deletable: selection
            .iter()
            .any(|it| state.is_tree_item_disk_deletable(it)),
    }
}

#[allow(clippy::too_many_arguments)]
fn show_bulk_selection_context_menu(
    ui: &mut egui::Ui,
    selection: &[SelectedTreeItem],
    flags: BulkSelectionFlags,
    worker_busy: bool,
    zoom_to_items: &mut Option<Vec<SelectedTreeItem>>,
    open_transfer_selection: &mut Option<LayerTransferMode>,
    bulk_delete_items: &mut Option<Vec<SelectedTreeItem>>,
    bulk_unload_items: &mut Option<Vec<SelectedTreeItem>>,
) {
    let Some(first) = selection.first() else {
        return;
    };
    let count = selection.len();
    let kind = first.kind().plural_label();
    ui.strong(format!("{count} {kind} selected"));
    ui.separator();

    if ui.button("Zoom to").clicked() {
        *zoom_to_items = Some(selection.to_vec());
        ui.close();
    }
    ui.separator();

    if ui
        .add_enabled(
            !worker_busy && !flags.any_missing && !flags.any_ro_external,
            egui::Button::new(format!("Move {count} {kind} to Group...")),
        )
        .on_disabled_hover_text(
            "Cannot move selection containing [External] Read-Only or missing item(s) (use Copy or Unlock)",
        )
        .clicked()
    {
        *open_transfer_selection = Some(LayerTransferMode::Move);
        ui.close();
    }
    if ui
        .add_enabled(
            !worker_busy && !flags.any_missing,
            egui::Button::new(format!("Copy {count} {kind} to Group...")),
        )
        .clicked()
    {
        *open_transfer_selection = Some(LayerTransferMode::Copy);
        ui.close();
    }
    ui.separator();

    if flags.any_ro_external {
        ui.add_enabled(
            false,
            egui::Button::new(format!("Delete {count} {kind}... (Read-Only)")),
        )
        .on_disabled_hover_text(
            "Selection contains [External] Read-Only item(s); external files are never deleted",
        );
        if ui
            .add_enabled(
                !worker_busy,
                egui::Button::new(format!("Unload {count} {kind}")),
            )
            .on_hover_text("Unload from Layer Tree only (external files are never deleted)")
            .clicked()
        {
            *bulk_unload_items = Some(selection.to_vec());
            ui.close();
        }
    } else if flags.any_disk_deletable {
        if ui
            .add_enabled(
                !worker_busy,
                egui::Button::new(format!("Delete {count} {kind}...")),
            )
            .on_hover_text("Delete selected internal project items from disk")
            .clicked()
        {
            *bulk_delete_items = Some(selection.to_vec());
            ui.close();
        }
    } else if ui
        .add_enabled(
            !worker_busy,
            egui::Button::new(format!("Delete {count} {kind}")),
        )
        .on_hover_text("Remove selected items from Layer Tree and release VRAM")
        .clicked()
    {
        *bulk_delete_items = Some(selection.to_vec());
        ui.close();
    }
}
