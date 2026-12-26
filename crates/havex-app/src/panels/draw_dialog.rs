//! Floating tool windows for Ribbon `Home › Draw` and `Home › Edit` (`Default Settings` & `Add Custom Colours`).

use crate::state::{
    AppState, DrawTool, HomeEditDialogKind, InteractionMode, STANDARD_CAD_COLORS,
    STANDARD_LINESTYLES, STANDARD_LINEWEIGHTS_MM,
};
use egui::{Color32, CornerRadius, RichText, Stroke, Vec2 as EguiVec2};
use havex_domain::{CadFillPattern, CadMarkerStyle, MAX_CUSTOM_COLORS};
use havex_geom::{DRAW_MAX_REGULAR_SIDES, DRAW_MAX_SPLINE_SUBDIVISIONS};

/// Render all floating dialogs/tool windows for `Home › Draw` and `Home › Edit`.
pub fn show_draw_and_home_edit_dialogs(ctx: &egui::Context, state: &mut AppState) {
    show_active_draw_tool_window(ctx, state);
    show_home_edit_default_settings_dialog(ctx, state);
    show_home_edit_custom_colors_dialog(ctx, state);
}

fn show_active_draw_tool_window(ctx: &egui::Context, state: &mut AppState) {
    if state.interaction_mode != InteractionMode::Draw {
        return;
    }
    let Some(tool) = state.draw.active_tool else {
        return;
    };

    let mut open = true;
    let center = ctx.content_rect().center();
    egui::Window::new(format!("Draw — {}", tool.label()))
        .id(egui::Id::unique("havex_home_draw_tool_window"))
        .open(&mut open)
        .collapsible(true)
        .resizable(false)
        .default_width(250.0)
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(tool.prompt(state.draw.picked_points.len()))
                    .size(11.0)
                    .color(Color32::from_rgb(190, 210, 232)),
            );
            ui.separator();

            match tool {
                DrawTool::Text => {
                    ui.horizontal(|ui| {
                        ui.label("Text:");
                        ui.text_edit_singleline(&mut state.draw.params.text_content);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Height (m):");
                        ui.add(
                            egui::DragValue::new(&mut state.draw.params.text_height_m)
                                .speed(0.2)
                                .range(0.1..=500.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Rotation (°):");
                        ui.add(
                            egui::DragValue::new(&mut state.draw.params.text_rotation_deg)
                                .speed(1.0)
                                .range(-360.0..=360.0),
                        );
                    });
                }
                DrawTool::Parallelogram => {
                    ui.checkbox(
                        &mut state.draw.params.parallelogram_orthogonal,
                        "Orthogonal (Rotated Rectangle)",
                    );
                }
                DrawTool::RegularPolygon => {
                    ui.horizontal(|ui| {
                        ui.label("Sides:");
                        ui.add(
                            egui::DragValue::new(&mut state.draw.params.regular_polygon_sides)
                                .speed(0.2)
                                .range(3..=DRAW_MAX_REGULAR_SIDES),
                        );
                    });
                }
                DrawTool::CircleCenter
                | DrawTool::Circle3Pt
                | DrawTool::ConcentricCircles
                | DrawTool::Arc => {
                    ui.horizontal(|ui| {
                        ui.label("Chord Tol (m):");
                        ui.add(
                            egui::DragValue::new(&mut state.draw.params.chord_tol_m)
                                .speed(0.005)
                                .range(0.001..=10.0)
                                .fixed_decimals(3),
                        );
                    });
                }
                DrawTool::Spline => {
                    ui.horizontal(|ui| {
                        ui.label("Subdivisions:");
                        ui.add(
                            egui::DragValue::new(&mut state.draw.params.spline_subdivisions)
                                .speed(0.2)
                                .range(1..=DRAW_MAX_SPLINE_SUBDIVISIONS),
                        );
                    });
                    ui.checkbox(&mut state.draw.params.spline_closed, "Closed Curve");
                }
                DrawTool::Point | DrawTool::Line | DrawTool::Polygon | DrawTool::Rectangle => {}
            }

            // Optional fixed Z elevation override
            ui.horizontal(|ui| {
                ui.checkbox(&mut state.draw.params.override_z_enabled, "Fixed Z:");
                ui.add_enabled(
                    state.draw.params.override_z_enabled,
                    egui::DragValue::new(&mut state.draw.params.override_z_value)
                        .speed(0.5)
                        .fixed_decimals(3),
                );
            });

            if !state.draw.picked_points.is_empty() {
                ui.small(format!("Picked points: {}", state.draw.picked_points.len()));
            }

            ui.separator();
            ui.horizontal(|ui| {
                if tool.is_multi_point() {
                    let min_pts = match tool {
                        DrawTool::Polygon => 3,
                        DrawTool::Spline if state.draw.params.spline_closed => 3,
                        _ => 2,
                    };
                    if ui
                        .add_enabled(
                            state.draw.picked_points.len() >= min_pts,
                            egui::Button::new("Finish (Enter)"),
                        )
                        .clicked()
                    {
                        if let Err(err) = state.finalize_draw_entity() {
                            state.last_error = Some(err.to_string());
                        }
                    }
                }
                if ui
                    .add_enabled(
                        !state.draw.picked_points.is_empty(),
                        egui::Button::new("Undo Pt"),
                    )
                    .clicked()
                {
                    state.undo_last_draw_point();
                }
                if ui.button("Cancel (Esc)").clicked() {
                    state.cancel_draw_tool();
                }
            });
        });

    if !open {
        state.draw.clear_workflow();
        state.interaction_mode = InteractionMode::Navigate;
    }
}

fn show_home_edit_default_settings_dialog(ctx: &egui::Context, state: &mut AppState) {
    if state.draw.home_edit_dialog != HomeEditDialogKind::DefaultSettings {
        return;
    }
    let mut draft = state
        .draw
        .default_settings_draft
        .clone()
        .unwrap_or_else(|| state.project_settings.default_design_attributes.clone());

    let mut open = true;
    let mut save_clicked = false;
    let mut cancel_clicked = false;

    let center = ctx.content_rect().center();
    egui::Window::new("Default Design Settings")
        .id(egui::Id::unique("havex_home_edit_default_settings"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(300.0)
        .show(ctx, |ui| {
            ui.label(
                RichText::new("Set default design attributes for newly drawn CAD elements.")
                    .size(11.0)
                    .color(Color32::from_rgb(175, 185, 198)),
            );
            ui.separator();

            egui::Grid::new("home_edit_default_settings_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Colour:");
                    ui.horizontal(|ui| {
                        let mut use_custom = draft.color.is_some();
                        if ui.checkbox(&mut use_custom, "Override").changed() {
                            draft.color = if use_custom {
                                Some([1.0, 1.0, 1.0, 1.0])
                            } else {
                                None
                            };
                        }
                        if let Some(ref mut rgba) = draft.color {
                            let mut rgb = [rgba[0], rgba[1], rgba[2]];
                            if ui.color_edit_button_rgb(&mut rgb).changed() {
                                *rgba = [rgb[0], rgb[1], rgb[2], 1.0];
                            }
                        } else {
                            ui.weak("ByLayer");
                        }
                    });
                    ui.end_row();

                    ui.label("Fill Pattern:");
                    let current_fp = draft.fill_pattern.unwrap_or(CadFillPattern::None);
                    egui::ComboBox::from_id_salt("default_attr_fill_pattern")
                        .selected_text(current_fp.display_label())
                        .show_ui(ui, |ui| {
                            for fp in CadFillPattern::ALL {
                                let selected = current_fp == fp;
                                if ui.selectable_label(selected, fp.display_label()).clicked() {
                                    draft.fill_pattern = if fp == CadFillPattern::None {
                                        None
                                    } else {
                                        Some(fp)
                                    };
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("Line Style:");
                    let current_lt = draft.linetype_name.as_deref().unwrap_or("ByLayer");
                    egui::ComboBox::from_id_salt("default_attr_line_style")
                        .selected_text(current_lt)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(draft.linetype_name.is_none(), "ByLayer")
                                .clicked()
                            {
                                draft.linetype_name = None;
                            }
                            for lt in STANDARD_LINESTYLES {
                                let lbl = lt.display_label();
                                if ui
                                    .selectable_label(
                                        draft.linetype_name.as_deref() == Some(lbl),
                                        lbl,
                                    )
                                    .clicked()
                                {
                                    draft.linetype_name = Some(lbl.to_string());
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("Line Weight:");
                    let lw_label = draft
                        .lineweight_mm
                        .map(|w| format!("{w:.2} mm"))
                        .unwrap_or_else(|| "ByLayer".to_string());
                    egui::ComboBox::from_id_salt("default_attr_line_weight")
                        .selected_text(lw_label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(draft.lineweight_mm.is_none(), "ByLayer")
                                .clicked()
                            {
                                draft.lineweight_mm = None;
                            }
                            for &w in STANDARD_LINEWEIGHTS_MM {
                                let sel = draft.lineweight_mm.is_some_and(|v| (v - w).abs() < 1e-3);
                                if ui.selectable_label(sel, format!("{w:.2} mm")).clicked() {
                                    draft.lineweight_mm = Some(w);
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("Marker:");
                    let current_mk = draft.marker.unwrap_or(CadMarkerStyle::Dot);
                    egui::ComboBox::from_id_salt("default_attr_marker")
                        .selected_text(current_mk.display_label())
                        .show_ui(ui, |ui| {
                            for mk in CadMarkerStyle::ALL {
                                if ui
                                    .selectable_label(current_mk == mk, mk.display_label())
                                    .clicked()
                                {
                                    draft.marker = if mk == CadMarkerStyle::Dot {
                                        None
                                    } else {
                                        Some(mk)
                                    };
                                }
                            }
                        });
                    ui.end_row();
                });

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Save Defaults").clicked() {
                    save_clicked = true;
                }
                if ui.button("Reset All to ByLayer").clicked() {
                    draft = havex_domain::CadDesignAttributes::default();
                }
                if ui.button("Cancel").clicked() {
                    cancel_clicked = true;
                }
            });
        });

    if save_clicked {
        state.save_default_design_attributes(draft);
        state.draw.default_settings_draft = None;
        state.draw.home_edit_dialog = HomeEditDialogKind::None;
    } else if cancel_clicked || !open {
        state.draw.default_settings_draft = None;
        state.draw.home_edit_dialog = HomeEditDialogKind::None;
    } else {
        state.draw.default_settings_draft = Some(draft);
    }
}

fn show_home_edit_custom_colors_dialog(ctx: &egui::Context, state: &mut AppState) {
    if state.draw.home_edit_dialog != HomeEditDialogKind::CustomColors {
        return;
    }

    let mut open = true;
    let mut remove_idx: Option<usize> = None;
    let mut add_rgba: Option<[f32; 4]> = None;
    let mut pick_rgba: Option<[f32; 4]> = None;

    let center = ctx.content_rect().center();
    egui::Window::new("Add Custom Colours")
        .id(egui::Id::unique("havex_home_edit_custom_colors"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .show(ctx, |ui| {
            let count = state.project_settings.custom_colors.len();
            ui.label(
                RichText::new(format!(
                    "Add up to {MAX_CUSTOM_COLORS} custom colours to the project CAD palette ({count}/{MAX_CUSTOM_COLORS})."
                ))
                .size(11.0)
                .color(Color32::from_rgb(175, 185, 198)),
            );
            ui.separator();

            ui.horizontal(|ui| {
                ui.label("New Colour:");
                let c = &mut state.draw.new_custom_color;
                let mut rgb = [c[0], c[1], c[2]];
                if ui.color_edit_button_rgb(&mut rgb).changed() {
                    *c = [rgb[0], rgb[1], rgb[2], 1.0];
                }
                if ui
                    .add_enabled(count < MAX_CUSTOM_COLORS, egui::Button::new("Add to Palette"))
                    .clicked()
                {
                    add_rgba = Some(*c);
                }
            });

            ui.add_space(6.0);
            ui.small("Standard CAD Palette (click to copy into picker):");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 4.0);
                for &(name, rgba) in STANDARD_CAD_COLORS {
                    let col = Color32::from_rgb(
                        (rgba[0] * 255.0) as u8,
                        (rgba[1] * 255.0) as u8,
                        (rgba[2] * 255.0) as u8,
                    );
                    let (rect, resp) =
                        ui.allocate_exact_size(EguiVec2::new(16.0, 16.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, CornerRadius::same(2), col);
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(2),
                        Stroke::new(1.0, Color32::from_gray(90)),
                        egui::StrokeKind::Inside,
                    );
                    if resp.on_hover_text(name).clicked() {
                        state.draw.new_custom_color = rgba;
                    }
                }
            });

            ui.add_space(6.0);
            ui.small("Custom Colours (click to apply, right-click to remove):");
            if state.project_settings.custom_colors.is_empty() {
                ui.weak("No custom colours added yet.");
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 4.0);
                    for (idx, &rgba) in state.project_settings.custom_colors.iter().enumerate() {
                        let col = Color32::from_rgb(
                            (rgba[0] * 255.0) as u8,
                            (rgba[1] * 255.0) as u8,
                            (rgba[2] * 255.0) as u8,
                        );
                        let (rect, resp) =
                            ui.allocate_exact_size(EguiVec2::new(18.0, 18.0), egui::Sense::click());
                        ui.painter().rect_filled(rect, CornerRadius::same(2), col);
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(2),
                            Stroke::new(1.0, Color32::from_gray(110)),
                            egui::StrokeKind::Inside,
                        );
                        let resp = resp.on_hover_text(format!(
                            "Custom #{}\nLeft-click: apply colour\nRight-click: remove",
                            idx + 1
                        ));
                        if resp.clicked() {
                            pick_rgba = Some(rgba);
                        }
                        if resp.secondary_clicked() {
                            remove_idx = Some(idx);
                        }
                    }
                });
            }

            ui.separator();
            if ui.button("Close").clicked() {
                state.draw.home_edit_dialog = HomeEditDialogKind::None;
            }
        });

    if let Some(rgba) = add_rgba {
        if let Err(err) = state.add_custom_color(rgba) {
            state.last_error = Some(err.to_string());
        }
    }
    if let Some(rgba) = pick_rgba {
        if let Err(err) = state.apply_home_edit_color(Some(rgba)) {
            state.last_error = Some(err.to_string());
        }
    }
    if let Some(idx) = remove_idx {
        state.remove_custom_color(idx);
    }
    if !open {
        state.draw.home_edit_dialog = HomeEditDialogKind::None;
    }
}
