use crate::state::{
    AppState, GroupDomain, InteractionMode, LowerPaneTab, SelectedTreeItem, SurfaceColorChoice,
};
use crate::worker::ExternalTargetRef;
use egui::{Color32, RichText, Sense, Vec2 as EguiVec2};
use havex_domain::{AssetOrigin, BoundarySelection, ExternalLinkStatus};
use havex_io::LineTypePattern;
use havex_render::ShadingMode;

/// Actions emitted by the Layer Tree panel to be executed by the app shell.
#[derive(Debug, Default)]
pub struct LayerTreeAction {
    pub evict_hidden: bool,
    pub zoom_to_polygon: Option<(String, u32)>,
    /// Right-click `CAD Layers` -> `Import Group` (opens `.dgn`-only file picker).
    pub import_cad_group_dgn: bool,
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

    // Collect CAD and Surface groups (including empty groups) in deterministic insertion order.
    let file_groups = state.ordered_cad_groups();
    let surface_groups = state.ordered_surface_groups();

    // Compact header bar (no duplicate Import/Fit buttons — those live in the Top Bar).
    let has_data = !state.surfaces.is_empty()
        || !state.boundaries.is_empty()
        || !state.cad_groups.is_empty()
        || !state.surface_groups.is_empty();
    let total_vram_mb = state.total_resident_vram_bytes() as f64 / (1024.0 * 1024.0);
    let layer_tree_font_size = crate::theme::SIZE_DATA;

    ui.horizontal_wrapped(|ui| {
        ui.label(
            crate::theme::text_mono(
                format!(
                    "CAD: {} ({}) | Surf: {} ({}) | VRAM: {:.1} MB",
                    file_groups.len(),
                    state.boundaries.len(),
                    surface_groups.len(),
                    state.surfaces.len(),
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
            .on_hover_text("Unload all CAD layers and surfaces")
            .clicked()
        {
            state.unload_all();
        }
    });
    ui.separator();

    // Pending mutations collected during UI pass and executed cleanly after borrows end.
    let mut dirty_surface_ids: Vec<String> = Vec::new();
    let mut edge_trim_updates: Vec<(String, bool, f64, bool, bool)> = Vec::new();
    let mut crop_updates: Vec<(String, bool, Option<String>, BoundarySelection)> = Vec::new();
    let mut dirty_boundary_vis_ids: Vec<String> = Vec::new();
    let mut dirty_boundary_color_ids: Vec<String> = Vec::new();
    let mut unload_surface_ids: Vec<String> = Vec::new();
    let mut unload_surface_groups: Vec<String> = Vec::new();
    let mut unload_boundary_ids: Vec<String> = Vec::new();
    let mut unload_file_groups: Vec<String> = Vec::new();
    let mut open_new_group: Option<GroupDomain> = None;
    let mut open_rename_group: Option<(GroupDomain, String)> = None;
    let mut build_surface_cad_id: Option<String> = None;
    let mut pick_boundary_target: Option<String> = None;
    let mut extract_own_polygons_target: Option<String> = None;
    let mut adopt_external_target: Option<ExternalTargetRef> = None;
    let mut toggle_unlock_external_target: Option<ExternalTargetRef> = None;
    let mut save_dgn_boundary_id: Option<String> = None;
    let mut commit_pick = false;
    let mut cancel_pick = false;
    let in_project_mode = state.is_project_mode();
    let worker_busy = state.worker.is_busy();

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
            let cad_header = egui::CollapsingHeader::new(crate::theme::text_ui_medium(
                format!("CAD Layers ({})", state.boundaries.len()),
                crate::theme::SIZE_UI,
            ))
            .id_salt("group_cad_layers")
            .default_open(true)
            .show(ui, |ui| {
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
                    let group_selected = matches!(
                        &state.selected_tree_item,
                        Some(SelectedTreeItem::CadFile(g)) if g == group_name
                    );

                    ui.push_id(group_name, |ui| {
                        let header_id = ui.make_persistent_id(("cad_file_node", group_name));
                        let mut cstate =
                            egui::collapsing_header::CollapsingState::load_with_default_open(
                                ui.ctx(),
                                header_id,
                                true,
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
                                state.selected_tree_item =
                                    Some(SelectedTreeItem::CadFile(group_name.clone()));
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

                            lbl_resp.context_menu(|ui| {
                                if ui.button("Import Layer...").clicked() {
                                    action.import_cad_layer_into_group = Some(group_name.clone());
                                    ui.close();
                                }
                                if ui.button("Rename Group...").clicked() {
                                    open_rename_group =
                                        Some((GroupDomain::Cad, group_name.clone()));
                                    ui.close();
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
                                if ui.button("Remove Group").clicked() {
                                    unload_file_groups.push(group_name.clone());
                                    ui.close();
                                }
                            });
                            if let Some((ref ext_orig, ext_status)) = group_ext_info {
                                paint_external_badge(ui, Some(ext_orig), ext_status);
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
                                    ui.weak("Empty group. Right-click group to Import Layer.");
                                }
                                for &idx in member_indices {
                                    let Some(bnd) = state.boundaries.get_mut(idx) else {
                                        continue;
                                    };
                                    let bnd_id = bnd.id.clone();
                                    let is_sel = matches!(
                                        &state.selected_tree_item,
                                        Some(SelectedTreeItem::CadLayer(id)) if id == &bnd_id
                                    );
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
                                    let origin_clone = bnd.source_origin.clone();
                                    let status_copy = bnd.source_status;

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
                                                .selectable_label(
                                                    is_sel,
                                                    crate::theme::text_mono(
                                                        &bnd.name,
                                                        tree_font_size,
                                                    ),
                                                )
                                                .on_hover_text(&bnd.name);
                                            if lbl_resp.clicked() {
                                                state.selected_tree_item = Some(
                                                    SelectedTreeItem::CadLayer(bnd_id.clone()),
                                                );
                                            }
                                            lbl_resp.context_menu(|ui| {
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
                                                if ui.button("Remove Layer").clicked() {
                                                    unload_boundary_ids.push(bnd_id.clone());
                                                    ui.close();
                                                }
                                            });
                                            paint_external_badge(
                                                ui,
                                                origin_clone.as_ref(),
                                                status_copy,
                                            );
                                        });
                                    });
                                }
                            });
                        });
                    });
                }
            });
            cad_header.header_response.context_menu(|ui| {
                if ui.button("Import Group...").clicked() {
                    action.import_cad_group_dgn = true;
                    ui.close();
                }
                if ui.button("New Group...").clicked() {
                    open_new_group = Some(GroupDomain::Cad);
                    ui.close();
                }
            });

            ui.add_space(2.0);

            // Group 2: Surfaces (Group -> TIN Surfaces)
            let surf_header =
                egui::CollapsingHeader::new(crate::theme::text_ui_medium(
                    format!("Surfaces ({})", state.surfaces.len()),
                    crate::theme::SIZE_UI,
                ))
                .id_salt("group_surfaces")
                .default_open(true)
                .show(ui, |ui| {
                    if surface_groups.is_empty() {
                        ui.weak("No surfaces yet. Right-click a CAD layer to Build TIN Surface.");
                    }

                    for (group_name, member_indices) in &surface_groups {
                        let any_visible = member_indices
                            .iter()
                            .any(|&i| state.surfaces.get(i).is_some_and(|s| s.visible));
                        let mut group_vis = any_visible;
                        let group_selected = matches!(
                            &state.selected_tree_item,
                            Some(SelectedTreeItem::SurfaceGroup(g)) if g == group_name
                        );

                        ui.push_id(("surf_group", group_name), |ui| {
                            let header_id = ui.make_persistent_id(("surf_group_node", group_name));
                            let mut cstate =
                                egui::collapsing_header::CollapsingState::load_with_default_open(
                                    ui.ctx(),
                                    header_id,
                                    true,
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
                                    state.selected_tree_item =
                                        Some(SelectedTreeItem::SurfaceGroup(group_name.clone()));
                                }
                                lbl_resp.context_menu(|ui| {
                                    if ui.button("Rename Group...").clicked() {
                                        open_rename_group =
                                            Some((GroupDomain::Surface, group_name.clone()));
                                        ui.close();
                                    }
                                    ui.separator();
                                    if ui.button("Remove Group").clicked() {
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
                                let is_sel = matches!(
                                    &state.selected_tree_item,
                                    Some(SelectedTreeItem::Surface(id)) if id == &surf_id
                                );
                                let swatch_color = match surf.color_choice {
                                    SurfaceColorChoice::Solid => surf.solid_color,
                                    SurfaceColorChoice::Hypsometric => [0.35, 0.72, 0.65, 1.0],
                                    SurfaceColorChoice::OverdigDeviation => [0.85, 0.42, 0.35, 1.0],
                                };
                                let is_external = surf.is_external();
                                let is_writable = surf.is_writable();
                                let is_missing = surf.is_missing();
                                let origin_clone = surf.source_origin.clone();
                                let status_copy = surf.source_status;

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
                                            .on_hover_text(&surf.name);
                                        if lbl_resp.clicked() {
                                            state.selected_tree_item =
                                                Some(SelectedTreeItem::Surface(surf_id.clone()));
                                        }
                                        lbl_resp.context_menu(|ui| {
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
                                            if ui.button("Remove Surface").clicked() {
                                                unload_surface_ids.push(surf_id.clone());
                                                ui.close();
                                            }
                                        });
                                        paint_external_badge(
                                            ui,
                                            origin_clone.as_ref(),
                                            status_copy,
                                        );
                                    });
                                });
                            }
                            });
                            });
                        });
                    }
                });
            surf_header.header_response.context_menu(|ui| {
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
            // Only CAD layers containing closed polygons can be used for Crop to Polygon.
            let polygon_layer_options: Vec<(String, String, usize)> = state
                .boundaries
                .iter()
                .filter(|b| !b.features.is_empty())
                .map(|b| (b.id.clone(), b.name.clone(), b.features.len()))
                .collect();
            let active_pick_state: Option<(String, usize)> = match &state.interaction_mode {
                InteractionMode::PickBoundary {
                    target_surface_id,
                    selected_feature_ids,
                    ..
                } => Some((target_surface_id.clone(), selected_feature_ids.len())),
                _ => None,
            };

            let selected = state.selected_tree_item.clone();
            egui::ScrollArea::both()
        .id_salt("layer_properties_scroll")
        .max_height(lower_content_h)
        .min_scrolled_height(lower_content_h)
        .auto_shrink([false, false])
        .show(ui, |ui| match selected {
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
                            if ui.small_button("Remove Group").clicked() {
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
                        .map(|&i| state.surfaces[i].active_tin().triangles.len())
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
                            if ui.small_button("Remove Group").clicked() {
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
                    let mut edge_trim_changed = false;
                    let mut crop_changed = false;
                    let tri_count = surf.active_tin().triangles.len();
                    let base_tris = surf.base_tin.triangles.len();
                    let area_m2 = surf.active_area_2d_m2;

                    ui.push_id(("props_surf", surf_id), |ui| {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                ui.strong(&surf.name);
                                ui.weak("(Surface)");
                                let badge = if is_resident {
                                    format!(
                                        "GPU {:.1} MB",
                                        vram_bytes as f64 / (1024.0 * 1024.0)
                                    )
                                } else {
                                    "CPU".to_string()
                                };
                                ui.small(badge);
                                if ui.small_button("Unload").clicked() {
                                    unload_surface_ids.push(surf_id.clone());
                                }
                            });

                            ui.small(if tri_count != base_tris {
                                format!(
                                    "Triangles: {tri_count} / {base_tris} | Area: {area_m2:.1} m²"
                                )
                            } else {
                                format!("Triangles: {tri_count} | Area: {area_m2:.1} m²")
                            });

                            ui.separator();

                            // Display checkboxes: Mesh and Contours only (Wireframe & Breaklines removed).
                            ui.horizontal_wrapped(|ui| {
                                if ui.checkbox(&mut surf.show_mesh, "Mesh").changed() {
                                    changed = true;
                                }
                                if ui.checkbox(&mut surf.show_contours, "Contours").changed() {
                                    changed = true;
                                }
                                let plain_txt_cnt = surf.plain_text_count();
                                if plain_txt_cnt > 0 {
                                    ui.checkbox(
                                        &mut surf.show_texts,
                                        format!("Text ({plain_txt_cnt})"),
                                    );
                                }
                                let anno_cnt = surf.annotation_count();
                                if anno_cnt > 0 {
                                    ui.checkbox(
                                        &mut surf.show_annotations,
                                        format!("Annotation ({anno_cnt})"),
                                    );
                                }
                            });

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
                                let aabb = surf.active_tin().aabb;
                                ui.small(format!(
                                    "Elevation Z: {:.2} m .. {:.2} m",
                                    aabb.min.z, aabb.max.z
                                ));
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

                            // Edge trimming
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .checkbox(&mut surf.max_edge_enabled, "Trim Long Edges")
                                    .on_hover_text(
                                        "Remove long bridge triangles (equivalent to Minescape Max Side Length)",
                                    )
                                    .changed()
                                {
                                    edge_trim_changed = true;
                                }
                                if surf.max_edge_enabled {
                                    ui.label("Max (m):");
                                    let dv = ui.add(
                                        egui::DragValue::new(&mut surf.max_edge_length_m)
                                            .speed(1.0)
                                            .range(0.5..=5000.0),
                                    );
                                    if dv.drag_stopped() || dv.lost_focus() {
                                        edge_trim_changed = true;
                                    }
                                    if ui.small_button("Apply").clicked() {
                                        edge_trim_changed = true;
                                    }
                                }
                            });
                            if surf.max_edge_enabled {
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .checkbox(
                                            &mut surf.max_edge_boundary_only,
                                            "Boundary peel",
                                        )
                                        .on_hover_text(
                                            "Peel only exterior bridge triangles without punching interior holes",
                                        )
                                        .changed()
                                    {
                                        edge_trim_changed = true;
                                    }
                                    if ui
                                        .checkbox(
                                            &mut surf.max_edge_preserve_breaklines,
                                            "Keep breaklines",
                                        )
                                        .on_hover_text(
                                            "Do not trim edges belonging to breakline strings",
                                        )
                                        .changed()
                                    {
                                        edge_trim_changed = true;
                                    }
                                });
                            }

                            // Non-destructive Crop to Polygon (using closed polygons from CAD Layers)
                            let can_extract_own = surf.source_path.is_some();
                            if !polygon_layer_options.is_empty() || can_extract_own {
                                ui.separator();
                                ui.horizontal_wrapped(|ui| {
                                    if !polygon_layer_options.is_empty()
                                        && ui
                                            .checkbox(&mut surf.crop_enabled, "Crop to Polygon")
                                            .changed()
                                    {
                                        if surf.crop_enabled
                                            && surf.crop_boundary_layer_id.is_none()
                                        {
                                            if let Some((first_bid, _, _)) =
                                                polygon_layer_options.first()
                                            {
                                                surf.crop_boundary_layer_id =
                                                    Some(first_bid.clone());
                                                surf.crop_selection =
                                                    BoundarySelection::AllInLayer {
                                                        layer_id: first_bid.clone(),
                                                    };
                                            }
                                        }
                                        crop_changed = true;
                                    }
                                    if can_extract_own
                                        && ui
                                            .small_button("Crop from Own Polygons")
                                            .on_hover_text(
                                                "Extract closed polygons embedded in this surface's source file, then choose All or Pick specific polygons",
                                            )
                                            .clicked()
                                    {
                                        extract_own_polygons_target = Some(surf.id.clone());
                                    }
                                });

                                if surf.crop_enabled && !polygon_layer_options.is_empty() {
                                    let bnd_label = surf
                                        .crop_boundary_layer_id
                                        .as_deref()
                                        .and_then(|bid| {
                                            polygon_layer_options
                                                .iter()
                                                .find(|(id, _, _)| id == bid)
                                                .map(|(_, n, _)| n.as_str())
                                        })
                                        .unwrap_or("(Select CAD Polygon Layer)");
                                    ui.horizontal_wrapped(|ui| {
                                        egui::ComboBox::from_id_salt("crop_bnd")
                                            .selected_text(bnd_label)
                                            .show_ui(ui, |ui| {
                                                for (bid, bname, count) in &polygon_layer_options {
                                                    if ui
                                                        .selectable_value(
                                                            &mut surf.crop_boundary_layer_id,
                                                            Some(bid.clone()),
                                                            format!("{bname} ({count})"),
                                                        )
                                                        .changed()
                                                    {
                                                        surf.crop_selection =
                                                            BoundarySelection::AllInLayer {
                                                                layer_id: bid.clone(),
                                                            };
                                                        crop_changed = true;
                                                    }
                                                }
                                            });
                                        let is_picking_this = active_pick_state
                                            .as_ref()
                                            .is_some_and(|(sid, _)| sid == &surf.id);
                                        if ui
                                            .button("All")
                                            .on_hover_text(
                                                "Crop using all polygons in this CAD layer",
                                            )
                                            .clicked()
                                        {
                                            if let Some(ref bid) = surf.crop_boundary_layer_id {
                                                surf.crop_selection =
                                                    BoundarySelection::AllInLayer {
                                                        layer_id: bid.clone(),
                                                    };
                                                crop_changed = true;
                                            }
                                        }
                                        if ui
                                            .selectable_label(is_picking_this, "Pick")
                                            .on_hover_text(
                                                "Click 1 or more polygons in 3D viewport to toggle, then press Enter to apply",
                                            )
                                            .clicked()
                                        {
                                            pick_boundary_target = Some(surf.id.clone());
                                        }
                                        if let Some((sid, sel_count)) = &active_pick_state {
                                            if sid == &surf.id {
                                                if ui
                                                    .add_enabled(
                                                        *sel_count > 0,
                                                        egui::Button::new(format!(
                                                            "Apply ({sel_count})"
                                                        )),
                                                    )
                                                    .on_hover_text(
                                                        "Apply crop to selected polygons (Enter)",
                                                    )
                                                    .clicked()
                                                {
                                                    commit_pick = true;
                                                }
                                                if ui
                                                    .small_button("Cancel")
                                                    .on_hover_text("Cancel polygon picking (Esc)")
                                                    .clicked()
                                                {
                                                    cancel_pick = true;
                                                }
                                            }
                                        }
                                    });
                                    let sel_summary = match &surf.crop_selection {
                                        BoundarySelection::AllInLayer { .. } => {
                                            "Selection: All polygons".to_string()
                                        }
                                        BoundarySelection::SelectedFeatures {
                                            feature_ids, ..
                                        } => format!(
                                            "Selection: {} polygon(s) ({})",
                                            feature_ids.len(),
                                            feature_ids
                                                .iter()
                                                .take(6)
                                                .map(|id| format!("#{id}"))
                                                .collect::<Vec<_>>()
                                                .join(", ")
                                        ),
                                        BoundarySelection::None => "Selection: None".to_string(),
                                    };
                                    ui.small(sel_summary);
                                }
                            }
                        });
                    });

                    if edge_trim_changed {
                        edge_trim_updates.push((
                            surf_id.clone(),
                            surf.max_edge_enabled,
                            surf.max_edge_length_m,
                            surf.max_edge_preserve_breaklines,
                            surf.max_edge_boundary_only,
                        ));
                    } else if crop_changed {
                        crop_updates.push((
                            surf_id.clone(),
                            surf.crop_enabled,
                            surf.crop_boundary_layer_id.clone(),
                            surf.crop_selection.clone(),
                        ));
                    } else if changed {
                        dirty_surface_ids.push(surf_id.clone());
                    }
                } else {
                    ui.weak("Selected surface is no longer loaded.");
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
                            let is_sel = match &state.selected_tree_item {
                                Some(SelectedTreeItem::Surface(id)) => is_surface && id == layer_id,
                                Some(SelectedTreeItem::CadLayer(id)) => {
                                    !is_surface && id == layer_id
                                }
                                _ => false,
                            };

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
                                        state.selected_tree_item = Some(if is_surface {
                                            SelectedTreeItem::Surface(layer_id.clone())
                                        } else {
                                            SelectedTreeItem::CadLayer(layer_id.clone())
                                        });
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

    if let Some(target_id) = extract_own_polygons_target {
        if let Err(err) = state.extract_own_polygons_for_surface(&target_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(target_id) = pick_boundary_target {
        if let Err(err) = state.begin_pick_boundary_for_surface(&target_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if commit_pick {
        if let Err(err) = state.commit_pick_boundary() {
            state.last_error = Some(err.to_string());
        }
    }

    if cancel_pick {
        state.cancel_pick_boundary();
    }

    for id in dirty_surface_ids {
        if let Err(err) = state.sync_surface_layer(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for (surf_id, enabled, max_len, preserve_bl, boundary_only) in edge_trim_updates {
        if let Err(err) =
            state.apply_surface_edge_filter(&surf_id, enabled, max_len, preserve_bl, boundary_only)
        {
            state.last_error = Some(err.to_string());
        }
    }

    for (surf_id, enabled, bnd_id, sel) in crop_updates {
        if let Err(err) = state.apply_surface_crop(&surf_id, enabled, bnd_id, sel) {
            state.last_error = Some(err.to_string());
        }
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
        if let Err(err) = state.unload_surface(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in unload_boundary_ids {
        if let Err(err) = state.unload_boundary(&id) {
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

    if let Some((domain, old_name)) = open_rename_group {
        state.open_rename_group_dialog(domain, old_name);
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

    action
}
