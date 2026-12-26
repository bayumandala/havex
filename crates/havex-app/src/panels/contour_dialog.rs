//! Non-modal floating `Contour` dialog (`Home › Graphics › Contour`).
//!
//! Organized into `Setup | Graphics | Domain` tabs matching MineScape's Contour workflow
//! (`docs/specs/home-contour.md`), with `.hvxspec` Load/Save and `OK / Apply / Cancel`.

use crate::state::contour_gen::{ContourDialogTab, ContourSmoothingKind};
use crate::state::{
    AppState, HomeEditDialogKind, InteractionMode, STANDARD_CAD_COLORS, STANDARD_LINESTYLES,
    STANDARD_LINEWEIGHTS_MM,
};
use egui::{
    Color32, ComboBox, CornerRadius, Grid, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    Vec2 as EguiVec2,
};
use havex_domain::{AnnotationPlacement, ContourDataSourceKind, ContourLineStyleSpec};
use havex_geom::ContourLevelSpec;

/// Render the non-modal floating `Contour` dialog when `state.contour_gen.open` is true.
pub fn show_contour_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.contour_gen.open {
        return;
    }

    let mut window_open = state.contour_gen.open;
    let mut trigger_ok = false;
    let mut trigger_apply = false;
    let mut trigger_cancel = false;

    let (window, _just_opened) = crate::theme::centered_dialog_window(
        ctx,
        egui::Id::unique("home_graphics_contour_dialog"),
        "Contour",
        &mut window_open,
    );

    window
        .default_width(560.0)
        .min_width(460.0)
        .default_height(520.0)
        .resizable(true)
        .show(ctx, |ui| {
            // Top tab strip: Setup | Graphics | Domain + active spec badge
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut state.contour_gen.active_tab,
                    ContourDialogTab::Setup,
                    "Setup",
                );
                ui.selectable_value(
                    &mut state.contour_gen.active_tab,
                    ContourDialogTab::Graphics,
                    "Graphics",
                );
                ui.selectable_value(
                    &mut state.contour_gen.active_tab,
                    ContourDialogTab::Domain,
                    "Domain",
                );
                if let Some(ref spec_name) = state.contour_gen.active_spec_name {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.small(
                            RichText::new(format!("Spec: {spec_name}"))
                                .color(Color32::from_rgb(130, 195, 255)),
                        );
                    });
                }
            });
            ui.separator();

            let body_max_h = (ui.available_height() - 40.0).max(180.0);
            ScrollArea::vertical()
                .id_salt("contour_dialog_body_scroll")
                .max_height(body_max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| match state.contour_gen.active_tab {
                    ContourDialogTab::Setup => show_setup_tab(ui, state),
                    ContourDialogTab::Graphics => show_graphics_tab(ui, state),
                    ContourDialogTab::Domain => show_domain_tab(ui, state),
                });

            ui.separator();

            // Footer: Left = Load/Save Spec (.hvxspec); Right = OK / Apply / Cancel
            let busy = state.worker.is_busy();
            ui.horizontal(|ui| {
                let in_project = state.project_dir.is_some();
                if ui
                    .add_enabled(in_project && !busy, egui::Button::new("Load Spec..."))
                    .on_hover_text("Load saved Contour .hvxspec from specs/graphics/contour/")
                    .clicked()
                {
                    state.refresh_contour_spec_list();
                    state.contour_gen.spec_load_popup_open = true;
                }
                if ui
                    .add_enabled(in_project && !busy, egui::Button::new("Save Spec..."))
                    .on_hover_text("Save current Contour form to specs/graphics/contour/")
                    .clicked()
                {
                    if let Some(ref active) = state.contour_gen.active_spec_name {
                        state.contour_gen.spec_name_input = active.clone();
                    }
                    state.contour_gen.spec_save_popup_open = true;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        trigger_cancel = true;
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Apply"))
                        .on_hover_text("Generate contours and keep dialog open")
                        .clicked()
                    {
                        trigger_apply = true;
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("OK"))
                        .on_hover_text("Generate contours and close dialog")
                        .clicked()
                    {
                        trigger_ok = true;
                    }
                });
            });
        });

    if !window_open || trigger_cancel {
        state.close_contour_dialog();
    } else if trigger_ok {
        if let Err(err) = state.start_generate_contours_job(true) {
            state.last_error = Some(err.to_string());
        }
    } else if trigger_apply {
        if let Err(err) = state.start_generate_contours_job(false) {
            state.last_error = Some(err.to_string());
        }
    }

    show_contour_spec_popups(ctx, state);
}

fn show_setup_tab(ui: &mut egui::Ui, state: &mut AppState) {
    state.sync_contour_source_groups();

    ui.strong("Data Source");
    ui.horizontal(|ui| {
        ui.radio_value(
            &mut state.contour_gen.source_kind,
            ContourDataSourceKind::Surface,
            "Surface",
        );
        ui.radio_value(
            &mut state.contour_gen.source_kind,
            ContourDataSourceKind::Layer,
            "Layer (CAD)",
        );
    });
    ui.add_space(4.0);

    match state.contour_gen.source_kind {
        ContourDataSourceKind::Surface => {
            let surf_groups = state.contour_surface_groups();
            let selected_group_label = state
                .contour_gen
                .selected_surface_group
                .clone()
                .unwrap_or_else(|| "<Select Group>".to_string());
            let mut next_group: Option<String> = None;

            let surf_options = state.contour_surfaces_in_selected_group();
            let selected_label = state
                .contour_gen
                .selected_surface_id
                .as_deref()
                .and_then(|id| {
                    surf_options
                        .iter()
                        .find(|(sid, _)| sid == id)
                        .map(|(_, n)| n.clone())
                })
                .unwrap_or_else(|| "<Select Surface>".to_string());

            Grid::new("contour_setup_surface_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Group:");
                    ComboBox::from_id_salt("contour_source_surface_group_combo")
                        .selected_text(selected_group_label)
                        .width(300.0)
                        .show_ui(ui, |ui| {
                            for grp in &surf_groups {
                                let is_sel = state.contour_gen.selected_surface_group.as_deref()
                                    == Some(grp.as_str());
                                if ui.selectable_label(is_sel, grp).clicked() {
                                    next_group = Some(grp.clone());
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("Surface:");
                    ComboBox::from_id_salt("contour_source_surface_combo")
                        .selected_text(selected_label)
                        .width(300.0)
                        .show_ui(ui, |ui| {
                            for (sid, sname) in &surf_options {
                                ui.selectable_value(
                                    &mut state.contour_gen.selected_surface_id,
                                    Some(sid.clone()),
                                    sname,
                                );
                            }
                        });
                    ui.end_row();
                });

            if let Some(grp) = next_group {
                state.set_contour_surface_group(grp);
            }
        }
        ContourDataSourceKind::Layer => {
            let layer_groups = state.contour_layer_groups();
            let selected_group_label = state
                .contour_gen
                .selected_layer_group
                .clone()
                .unwrap_or_else(|| "<Select Group>".to_string());
            let mut next_group: Option<String> = None;

            Grid::new("contour_setup_layer_group_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Group:");
                    ComboBox::from_id_salt("contour_source_layer_group_combo")
                        .selected_text(selected_group_label)
                        .width(300.0)
                        .show_ui(ui, |ui| {
                            for grp in &layer_groups {
                                let is_sel = state.contour_gen.selected_layer_group.as_deref()
                                    == Some(grp.as_str());
                                if ui.selectable_label(is_sel, grp).clicked() {
                                    next_group = Some(grp.clone());
                                }
                            }
                        });
                    ui.end_row();
                });

            if let Some(grp) = next_group {
                state.set_contour_layer_group(grp);
            }

            ui.add_space(4.0);
            ui.label("Source CAD Layer(s):");
            let layer_options = state.contour_layers_in_selected_group();
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("contour_source_layers_scroll")
                    .max_height(110.0)
                    .show(ui, |ui| {
                        if layer_options.is_empty() {
                            ui.weak("No CAD layers in selected group.");
                        }
                        for (lid, label) in &layer_options {
                            let mut checked = state.contour_gen.selected_layer_ids.contains(lid);
                            if ui.checkbox(&mut checked, label).changed() {
                                if checked {
                                    state.contour_gen.selected_layer_ids.push(lid.clone());
                                } else {
                                    state.contour_gen.selected_layer_ids.retain(|id| id != lid);
                                }
                            }
                        }
                    });
            });

            ui.add_space(6.0);
            ui.strong("Temporary TIN Trim Options");
            ui.checkbox(
                &mut state.contour_gen.trim_max_edge_enabled,
                "Trim long edges (Max Edge Length)",
            );
            if state.contour_gen.trim_max_edge_enabled {
                Grid::new("contour_tin_trim_grid")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Max Edge Length (m):");
                        ui.add(
                            egui::DragValue::new(&mut state.contour_gen.trim_max_edge_length)
                                .speed(1.0)
                                .range(0.1..=100_000.0)
                                .suffix(" m"),
                        );
                        ui.end_row();

                        ui.label("Edge Mode:");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut state.contour_gen.trim_edge_3d, false, "2D (XY)");
                            ui.radio_value(&mut state.contour_gen.trim_edge_3d, true, "3D (XYZ)");
                        });
                        ui.end_row();
                    });
                ui.checkbox(
                    &mut state.contour_gen.trim_preserve_breaklines,
                    "Preserve breaklines",
                );
                ui.checkbox(
                    &mut state.contour_gen.trim_boundary_only,
                    "Trim boundary edges only",
                );
            }
        }
    }

    ui.add_space(8.0);
    ui.separator();
    ui.strong("Output");

    let existing_groups: Vec<String> = {
        let mut g: Vec<String> = state
            .boundaries
            .iter()
            .filter_map(|b| b.file_group_name.clone())
            .filter(|n| !n.trim().is_empty())
            .collect();
        g.sort();
        g.dedup();
        g
    };

    Grid::new("contour_setup_output_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Design Group:");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.contour_gen.output_group_name)
                        .desired_width(180.0),
                );
                if !existing_groups.is_empty() {
                    ComboBox::from_id_salt("contour_output_group_pick")
                        .selected_text("Pick...")
                        .width(95.0)
                        .show_ui(ui, |ui| {
                            for grp in &existing_groups {
                                if ui.selectable_label(false, grp).clicked() {
                                    state.contour_gen.output_group_name = grp.clone();
                                }
                            }
                        });
                }
            });
            ui.end_row();

            ui.label("Output Layer:");
            ui.add(
                egui::TextEdit::singleline(&mut state.contour_gen.output_layer_name)
                    .desired_width(220.0),
            );
            ui.end_row();

            ui.label("");
            ui.checkbox(
                &mut state.contour_gen.append,
                "Append to existing layer (unchecked = overwrite)",
            );
            ui.end_row();
        });
}

fn show_graphics_tab(ui: &mut egui::Ui, state: &mut AppState) {
    ui.strong("Contour Levels (Lines)");
    ui.horizontal(|ui| {
        ui.radio_value(&mut state.contour_gen.use_intervals, true, "Use Intervals");
        ui.radio_value(&mut state.contour_gen.use_intervals, false, "Use Levels");
    });
    ui.add_space(4.0);

    if state.contour_gen.use_intervals {
        Grid::new("contour_intervals_grid")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Contour Interval:");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut state.contour_gen.auto_interval, "Auto (<= 160)");
                    ui.add_enabled(
                        !state.contour_gen.auto_interval,
                        egui::DragValue::new(&mut state.contour_gen.interval_m)
                            .speed(0.5)
                            .range(0.01..=10_000.0)
                            .suffix(" m"),
                    );
                });
                ui.end_row();

                ui.label("Annotation Frequency:");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.contour_gen.annotation_frequency)
                            .range(0..=100),
                    );
                    ui.weak("(every Nth contour = Major & annotated; 0 = none)");
                });
                ui.end_row();
            });
    } else {
        ui.horizontal(|ui| {
            ui.label("Elevation:");
            ui.add(
                egui::DragValue::new(&mut state.contour_gen.new_level_z)
                    .speed(0.5)
                    .suffix(" m"),
            );
            ui.label("Label:");
            ui.add(
                egui::TextEdit::singleline(&mut state.contour_gen.new_level_label)
                    .desired_width(110.0)
                    .hint_text("optional"),
            );
            if ui.button("+ Add").clicked() {
                let lbl = state.contour_gen.new_level_label.trim().to_string();
                state.contour_gen.custom_levels.push(ContourLevelSpec {
                    elevation: state.contour_gen.new_level_z,
                    label: (!lbl.is_empty()).then_some(lbl),
                });
                state.contour_gen.new_level_label.clear();
            }
        });
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("contour_custom_levels_scroll")
                .max_height(100.0)
                .show(ui, |ui| {
                    if state.contour_gen.custom_levels.is_empty() {
                        ui.weak("No levels added yet.");
                    }
                    let mut remove_idx = None;
                    for (idx, lv) in state.contour_gen.custom_levels.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut lv.elevation)
                                    .speed(0.5)
                                    .suffix(" m"),
                            );
                            let mut lbl = lv.label.clone().unwrap_or_default();
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut lbl)
                                        .desired_width(140.0)
                                        .hint_text("(auto Z)"),
                                )
                                .changed()
                            {
                                lv.label = (!lbl.trim().is_empty()).then_some(lbl);
                            }
                            if ui.small_button("x").clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    }
                    if let Some(i) = remove_idx {
                        state.contour_gen.custom_levels.remove(i);
                    }
                });
        });
    }

    ui.add_space(6.0);
    ui.separator();
    ui.strong("Line Styles & Smoothing");
    ui.checkbox(
        &mut state.contour_gen.use_colour_palette,
        "Use Colour Palette (color lines by elevation)",
    );

    let mut open_custom_colors = false;
    let custom_colors = &state.project_settings.custom_colors;
    if state.contour_gen.use_intervals {
        show_line_style_row(
            ui,
            "Major Contour",
            "major",
            &mut state.contour_gen.major_style,
            !state.contour_gen.use_colour_palette,
            custom_colors,
            &mut open_custom_colors,
        );
        show_line_style_row(
            ui,
            "Minor Contour",
            "minor",
            &mut state.contour_gen.minor_style,
            !state.contour_gen.use_colour_palette,
            custom_colors,
            &mut open_custom_colors,
        );
    } else {
        show_line_style_row(
            ui,
            "Value Contour",
            "value",
            &mut state.contour_gen.value_style,
            !state.contour_gen.use_colour_palette,
            custom_colors,
            &mut open_custom_colors,
        );
    }
    if open_custom_colors {
        state.draw.home_edit_dialog = HomeEditDialogKind::CustomColors;
    }

    ui.horizontal(|ui| {
        ui.label("Smoothing:");
        ComboBox::from_id_salt("contour_smoothing_combo")
            .selected_text(state.contour_gen.smoothing_kind.label())
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut state.contour_gen.smoothing_kind,
                    ContourSmoothingKind::None,
                    ContourSmoothingKind::None.label(),
                );
                ui.selectable_value(
                    &mut state.contour_gen.smoothing_kind,
                    ContourSmoothingKind::Default,
                    ContourSmoothingKind::Default.label(),
                );
                ui.selectable_value(
                    &mut state.contour_gen.smoothing_kind,
                    ContourSmoothingKind::Approximation,
                    ContourSmoothingKind::Approximation.label(),
                );
            });
        if state.contour_gen.smoothing_kind == ContourSmoothingKind::Approximation {
            ui.label("Factor:");
            ui.add(
                egui::DragValue::new(&mut state.contour_gen.smoothing_sampling_factor)
                    .speed(0.25)
                    .range(1.0..=16.0),
            );
        }
    });

    ui.add_space(6.0);
    ui.separator();
    ui.strong("Element Annotation (toggled by Home > Graphics > Annotations)");
    ui.checkbox(
        &mut state.contour_gen.annotate_contours,
        "Attach elevation annotation to Major / Value contours",
    );
    if state.contour_gen.annotate_contours {
        Grid::new("contour_annotation_grid")
            .num_columns(2)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                ui.label("Placement:");
                ui.horizontal(|ui| {
                    for p in AnnotationPlacement::ALL {
                        if ui
                            .selectable_label(
                                state.contour_gen.annotation_placement == p,
                                p.display_label(),
                            )
                            .clicked()
                        {
                            state.contour_gen.annotation_placement = p;
                            state.contour_gen.annotation_offset = p.default_offset();
                        }
                    }
                });
                ui.end_row();

                ui.label("Offset (font units):");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.contour_gen.annotation_offset)
                            .speed(0.1)
                            .range(-5.0..=5.0),
                    );
                    ui.weak("(>0 above, 0 on line, <0 below)");
                });
                ui.end_row();

                ui.label("Repeat Spacing (m):");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut state.contour_gen.annotation_spacing_m)
                            .speed(5.0)
                            .range(0.0..=10_000.0)
                            .suffix(" m"),
                    );
                    ui.weak("(0 = single label at midpoint)");
                });
                ui.end_row();

                ui.label("Font Size:");
                ui.add(
                    egui::DragValue::new(&mut state.contour_gen.annotation_font_size)
                        .speed(0.5)
                        .range(6.0..=36.0)
                        .suffix(" pt"),
                );
                ui.end_row();

                ui.label("");
                ui.checkbox(
                    &mut state.contour_gen.annotation_orient_along_line,
                    "Orient text along contour line (auto-upright)",
                );
                ui.end_row();
            });
    }
}

fn rgba_to_color32(rgba: [f32; 4]) -> Color32 {
    Color32::from_rgb(
        (rgba[0].clamp(0.0, 1.0) * 255.0) as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0) as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0) as u8,
    )
}

fn same_rgb(a: [f32; 4], b: [f32; 4]) -> bool {
    (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01 && (a[2] - b[2]).abs() < 0.01
}

fn color_display_name(rgba: [f32; 4], custom_colors: &[[f32; 4]]) -> String {
    if let Some(&(name, _)) = STANDARD_CAD_COLORS
        .iter()
        .find(|&&(_, c)| same_rgb(c, rgba))
    {
        return name.to_string();
    }
    if let Some(idx) = custom_colors.iter().position(|&c| same_rgb(c, rgba)) {
        return format!("Custom #{}", idx + 1);
    }
    let c = rgba_to_color32(rgba);
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

fn show_line_style_row(
    ui: &mut egui::Ui,
    label: &str,
    id_salt: &str,
    style: &mut ContourLineStyleSpec,
    enable_color: bool,
    custom_colors: &[[f32; 4]],
    open_custom_colors: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.label(format!("{label}:"));
        ui.add_enabled_ui(enable_color, |ui| {
            let sw_col = rgba_to_color32(style.color);
            let col_label = color_display_name(style.color, custom_colors);
            let popup_id = ui.make_persistent_id(format!("contour_color_menu_{id_salt}"));
            let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
            let (rect, resp) = ui.allocate_exact_size(EguiVec2::new(104.0, 20.0), Sense::click());
            if ui.is_rect_visible(rect) {
                let bg = if is_open {
                    ui.visuals().widgets.open.bg_fill
                } else if resp.hovered() && enable_color {
                    ui.visuals().widgets.hovered.bg_fill
                } else {
                    ui.visuals().widgets.inactive.bg_fill
                };
                let border = if is_open {
                    ui.visuals().widgets.open.bg_stroke
                } else if resp.hovered() && enable_color {
                    ui.visuals().widgets.hovered.bg_stroke
                } else {
                    ui.visuals().widgets.inactive.bg_stroke
                };
                ui.painter().rect(
                    rect,
                    CornerRadius::same(3),
                    bg,
                    border,
                    egui::StrokeKind::Inside,
                );
                let sw_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 10.0, rect.center().y),
                    EguiVec2::splat(12.0),
                );
                ui.painter()
                    .rect_filled(sw_rect, CornerRadius::same(2), sw_col);
                ui.painter().rect_stroke(
                    sw_rect,
                    CornerRadius::same(2),
                    Stroke::new(1.0, Color32::from_gray(95)),
                    egui::StrokeKind::Inside,
                );
                let fg = if enable_color {
                    ui.visuals().text_color()
                } else {
                    ui.visuals().weak_text_color()
                };
                ui.painter().text(
                    Pos2::new(rect.left() + 20.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &col_label,
                    egui::FontId::proportional(11.0),
                    fg,
                );
                ui.painter().text(
                    Pos2::new(rect.right() - 8.0, rect.center().y),
                    egui::Align2::CENTER_CENTER,
                    "▾",
                    egui::FontId::proportional(10.0),
                    fg,
                );
            }
            let resp = resp.on_hover_text("Select standard or custom CAD colour");
            egui::Popup::menu(&resp).id(popup_id).show(|ui| {
                ui.set_min_width(184.0);
                ui.small("Standard Colours:");
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 4.0);
                    for &(name, rgba) in STANDARD_CAD_COLORS {
                        let c = rgba_to_color32(rgba);
                        let active = same_rgb(style.color, rgba);
                        let (r, sw_resp) =
                            ui.allocate_exact_size(EguiVec2::splat(16.0), Sense::click());
                        ui.painter().rect_filled(r, CornerRadius::same(2), c);
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::same(2),
                            if active {
                                Stroke::new(2.0, Color32::WHITE)
                            } else {
                                Stroke::new(1.0, Color32::from_gray(90))
                            },
                            egui::StrokeKind::Inside,
                        );
                        if sw_resp.on_hover_text(name).clicked() {
                            style.color = rgba;
                            ui.close();
                        }
                    }
                });
                if !custom_colors.is_empty() {
                    ui.separator();
                    ui.small("Custom Colours:");
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 4.0);
                        for (idx, &rgba) in custom_colors.iter().enumerate() {
                            let c = rgba_to_color32(rgba);
                            let active = same_rgb(style.color, rgba);
                            let (r, sw_resp) =
                                ui.allocate_exact_size(EguiVec2::splat(16.0), Sense::click());
                            ui.painter().rect_filled(r, CornerRadius::same(2), c);
                            ui.painter().rect_stroke(
                                r,
                                CornerRadius::same(2),
                                if active {
                                    Stroke::new(2.0, Color32::WHITE)
                                } else {
                                    Stroke::new(1.0, Color32::from_gray(95))
                                },
                                egui::StrokeKind::Inside,
                            );
                            if sw_resp
                                .on_hover_text(format!("Custom Colour #{}", idx + 1))
                                .clicked()
                            {
                                style.color = rgba;
                                ui.close();
                            }
                        }
                    });
                }
                ui.separator();
                if ui.button("Add Custom Colours...").clicked() {
                    *open_custom_colors = true;
                    ui.close();
                }
            });
        });
        ComboBox::from_id_salt(format!("contour_lt_{id_salt}"))
            .selected_text(&style.linetype_name)
            .width(105.0)
            .show_ui(ui, |ui| {
                for lt in STANDARD_LINESTYLES {
                    let lt_name = lt.display_label();
                    ui.selectable_value(&mut style.linetype_name, lt_name.to_string(), lt_name);
                }
            });
        ComboBox::from_id_salt(format!("contour_lw_{id_salt}"))
            .selected_text(format!("{:.2} mm", style.lineweight_mm))
            .width(78.0)
            .show_ui(ui, |ui| {
                for &lw in STANDARD_LINEWEIGHTS_MM {
                    ui.selectable_value(&mut style.lineweight_mm, lw, format!("{lw:.2} mm"));
                }
            });
    });
}

fn show_domain_tab(ui: &mut egui::Ui, state: &mut AppState) {
    ui.strong("Polygon Domains (Inclusive / Exclusive)");
    ui.weak("Inclusive = keep inside union; Exclusive = cut out. Empty = full surface extent.");
    ui.add_space(4.0);

    // Viewport Pick buttons
    let picking_inc = matches!(
        state.interaction_mode,
        InteractionMode::PickContourDomain { inclusive: true }
    );
    let picking_exc = matches!(
        state.interaction_mode,
        InteractionMode::PickContourDomain { inclusive: false }
    );
    ui.horizontal(|ui| {
        if ui
            .selectable_label(picking_inc, "Pick Inclusive (Viewport)")
            .on_hover_text("Click closed polygons in 3D viewport to add/remove as Inclusive")
            .clicked()
        {
            if picking_inc {
                state.interaction_mode = InteractionMode::Navigate;
            } else {
                state.start_pick_contour_domain(true);
            }
        }
        if ui
            .selectable_label(picking_exc, "Pick Exclusive (Viewport)")
            .on_hover_text("Click closed polygons in 3D viewport to add/remove as Exclusive")
            .clicked()
        {
            if picking_exc {
                state.interaction_mode = InteractionMode::Navigate;
            } else {
                state.start_pick_contour_domain(false);
            }
        }
        if !state.contour_gen.domain_entries.is_empty() && ui.button("Clear All").clicked() {
            state.contour_gen.domain_entries.clear();
        }
    });

    ui.add_space(4.0);
    // Add polygon from CAD layer dropdown (Group -> Layer -> Polygon)
    state.sync_contour_source_groups();
    let domain_groups = state.contour_domain_groups();

    if !domain_groups.is_empty() {
        let sel_group_label = state
            .contour_gen
            .domain_add_group
            .clone()
            .unwrap_or_else(|| "<Group>".to_string());
        let mut next_dom_group: Option<String> = None;

        let layers_with_polys = state.contour_domain_layers_in_selected_group();

        let sel_layer_label = state
            .contour_gen
            .domain_add_layer_id
            .as_deref()
            .and_then(|id| {
                layers_with_polys
                    .iter()
                    .find(|(lid, _)| lid == id)
                    .map(|(_, n)| n.clone())
            })
            .unwrap_or_else(|| "<Layer>".to_string());

        let feat_options: Vec<(u32, String)> = state
            .contour_gen
            .domain_add_layer_id
            .as_deref()
            .and_then(|lid| state.boundaries.iter().find(|b| b.id == lid))
            .map(|b| b.features.iter().map(|f| (f.id, f.label.clone())).collect())
            .unwrap_or_default();

        let sel_feat_label = state
            .contour_gen
            .domain_add_feature_id
            .and_then(|fid| {
                feat_options
                    .iter()
                    .find(|(id, _)| *id == fid)
                    .map(|(_, l)| l.clone())
            })
            .unwrap_or_else(|| "<Polygon>".to_string());

        ui.horizontal(|ui| {
            ui.label("Group:");
            ComboBox::from_id_salt("contour_domain_group_combo")
                .selected_text(sel_group_label)
                .width(140.0)
                .show_ui(ui, |ui| {
                    for grp in &domain_groups {
                        let is_sel =
                            state.contour_gen.domain_add_group.as_deref() == Some(grp.as_str());
                        if ui.selectable_label(is_sel, grp).clicked() {
                            next_dom_group = Some(grp.clone());
                        }
                    }
                });
            ui.label("Layer:");
            ComboBox::from_id_salt("contour_domain_layer_combo")
                .selected_text(sel_layer_label)
                .width(150.0)
                .show_ui(ui, |ui| {
                    for (lid, lname) in &layers_with_polys {
                        if ui
                            .selectable_value(
                                &mut state.contour_gen.domain_add_layer_id,
                                Some(lid.clone()),
                                lname,
                            )
                            .changed()
                        {
                            state.contour_gen.domain_add_feature_id = None;
                        }
                    }
                });
        });
        if let Some(grp) = next_dom_group {
            state.set_contour_domain_group(grp);
        }

        ui.horizontal(|ui| {
            ui.label("Polygon:");
            ComboBox::from_id_salt("contour_domain_poly_combo")
                .selected_text(sel_feat_label)
                .width(140.0)
                .show_ui(ui, |ui| {
                    for (fid, flabel) in &feat_options {
                        ui.selectable_value(
                            &mut state.contour_gen.domain_add_feature_id,
                            Some(*fid),
                            flabel,
                        );
                    }
                });
            if ui
                .selectable_label(state.contour_gen.domain_add_inclusive, "Inc")
                .clicked()
            {
                state.contour_gen.domain_add_inclusive = true;
            }
            if ui
                .selectable_label(!state.contour_gen.domain_add_inclusive, "Exc")
                .clicked()
            {
                state.contour_gen.domain_add_inclusive = false;
            }
            let can_add = state.contour_gen.domain_add_layer_id.is_some()
                && state.contour_gen.domain_add_feature_id.is_some();
            if ui
                .add_enabled(can_add, egui::Button::new("+ Add"))
                .clicked()
            {
                if let (Some(lid), Some(fid)) = (
                    state.contour_gen.domain_add_layer_id.clone(),
                    state.contour_gen.domain_add_feature_id,
                ) {
                    let inc = state.contour_gen.domain_add_inclusive;
                    state.toggle_contour_domain_entry(&lid, fid, inc);
                }
            }
        });
    }

    // Selected domain polygons table
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ScrollArea::vertical()
            .id_salt("contour_domain_list_scroll")
            .max_height(130.0)
            .show(ui, |ui| {
                if state.contour_gen.domain_entries.is_empty() {
                    ui.weak("No polygon domain active (full extent).");
                }
                let mut remove_idx = None;
                for (idx, entry) in state.contour_gen.domain_entries.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let badge_col = if entry.inclusive {
                            Color32::from_rgb(76, 204, 118)
                        } else {
                            Color32::from_rgb(235, 92, 92)
                        };
                        let badge_txt = if entry.inclusive {
                            "Inclusive"
                        } else {
                            "Exclusive"
                        };
                        if ui
                            .button(RichText::new(badge_txt).color(badge_col))
                            .on_hover_text("Click to switch between Inclusive and Exclusive")
                            .clicked()
                        {
                            entry.inclusive = !entry.inclusive;
                        }
                        ui.label(format!("{} — {}", entry.layer_name, entry.polygon_label));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("x").clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    });
                }
                if let Some(i) = remove_idx {
                    state.contour_gen.domain_entries.remove(i);
                }
            });
    });

    ui.add_space(8.0);
    ui.separator();
    ui.strong("Elevation Limits");
    Grid::new("contour_limits_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.checkbox(&mut state.contour_gen.limit_z_min_enabled, "Minimum Level:");
            ui.add_enabled(
                state.contour_gen.limit_z_min_enabled,
                egui::DragValue::new(&mut state.contour_gen.limit_z_min)
                    .speed(1.0)
                    .suffix(" m"),
            );
            ui.end_row();

            ui.checkbox(&mut state.contour_gen.limit_z_max_enabled, "Maximum Level:");
            ui.add_enabled(
                state.contour_gen.limit_z_max_enabled,
                egui::DragValue::new(&mut state.contour_gen.limit_z_max)
                    .speed(1.0)
                    .suffix(" m"),
            );
            ui.end_row();
        });
}

fn show_contour_spec_popups(ctx: &egui::Context, state: &mut AppState) {
    if state.contour_gen.spec_save_popup_open {
        let mut open = true;
        let mut do_save = false;
        egui::Window::new("Save Contour Specification")
            .id(egui::Id::unique("contour_save_spec_popup"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.text_edit_singleline(&mut state.contour_gen.spec_name_input);
                });
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        do_save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        state.contour_gen.spec_save_popup_open = false;
                    }
                });
            });
        if !open {
            state.contour_gen.spec_save_popup_open = false;
        }
        if do_save {
            let name = state.contour_gen.spec_name_input.clone();
            match state.save_contour_spec_to_project(&name) {
                Ok(_) => state.contour_gen.spec_save_popup_open = false,
                Err(e) => state.last_error = Some(e.to_string()),
            }
        }
    }

    if state.contour_gen.spec_load_popup_open {
        let mut open = true;
        let mut load_name: Option<String> = None;
        egui::Window::new("Load Contour Specification")
            .id(egui::Id::unique("contour_load_spec_popup"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                if state.contour_gen.cached_spec_names.is_empty() {
                    ui.weak("No saved contour specifications in specs/graphics/contour/.");
                } else {
                    for name in &state.contour_gen.cached_spec_names {
                        if ui.selectable_label(false, name).clicked() {
                            load_name = Some(name.clone());
                        }
                    }
                }
            });
        if !open {
            state.contour_gen.spec_load_popup_open = false;
        }
        if let Some(name) = load_name {
            match state.load_contour_spec_from_project(&name) {
                Ok(()) => state.contour_gen.spec_load_popup_open = false,
                Err(e) => state.last_error = Some(e.to_string()),
            }
        }
    }
}
