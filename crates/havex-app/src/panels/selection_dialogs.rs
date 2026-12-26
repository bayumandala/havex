//! Floating dialogs for `Home › Selection`:
//! - Slice SEL2: `Lasso Settings`
//! - Slice SEL3: `Select Similar`, non-modal floating `Filter` (with all 16 actions),
//!   `Selection Set Attributes` (per-session Visual Overrides), and `Load/Save .hvxspec`
//!   dialogs for `selection_filter` and `selection_set`.
//! - Slice SEL4: `Find Elements by Metadata`, `Set Metadata Name/Group/Add Metadata`,
//!   and layer-wide `Manage Metadata` (active Edit Session `.hvxgrp` layer only).

use crate::state::{
    marker_style_from_spec_str, marker_style_to_spec_str, AppState, InteractionMode,
    LassoPointMode, ManageMetadataAction, SelectionPromotion, SelectionSpecKind,
    SetMetadataDialogKind,
};
use egui::{Color32, Grid, RichText};
use havex_domain::{CadMarkerStyle, FilterCriterionOp, SPEC_SUBCATEGORY_SELECTION};
use havex_io::{list_form_specs, CadEntityStyle, LineTypePattern, PROJECT_SPECS_DIR};

/// Render all floating `Home › Selection` dialogs.
pub fn show_selection_dialogs(ctx: &egui::Context, state: &mut AppState) {
    show_lasso_settings_dialog(ctx, state);
    show_select_similar_dialog(ctx, state);
    show_filter_window(ctx, state);
    show_visual_overrides_dialog(ctx, state);
    show_selection_load_spec_dialog(ctx, state);
    show_selection_save_spec_dialog(ctx, state);
    show_find_elements_dialog(ctx, state);
    show_set_metadata_dialog(ctx, state);
    show_manage_metadata_dialog(ctx, state);
}

// =============================================================================
// 1. Lasso Settings (SEL2)
// =============================================================================

fn show_lasso_settings_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.show_lasso_settings_dialog {
        return;
    }

    let mut open = true;
    let mut close_clicked = false;

    let center = ctx.content_rect().center();
    egui::Window::new("Lasso Settings")
        .id(egui::Id::unique("havex_selection_lasso_settings_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.label("Lasso Polygon Point Handling:");
            ui.add_space(4.0);
            ui.radio_value(
                &mut state.selection.lasso_settings.point_mode,
                LassoPointMode::UseAllPoints,
                "Use All Lasso Points",
            );
            ui.radio_value(
                &mut state.selection.lasso_settings.point_mode,
                LassoPointMode::FilterPolygon,
                "Filter Lasso Selection Polygon",
            );

            ui.add_space(6.0);
            let filter_enabled =
                state.selection.lasso_settings.point_mode == LassoPointMode::FilterPolygon;
            ui.add_enabled_ui(filter_enabled, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Minimum Deviation:");
                    ui.add(
                        egui::DragValue::new(&mut state.selection.lasso_settings.min_deviation)
                            .range(0.0..=500.0)
                            .speed(0.5)
                            .max_decimals(2)
                            .suffix(" px"),
                    )
                    .on_hover_text(
                        "Intermediate lasso points closer than this perpendicular distance are removed.",
                    );
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    close_clicked = true;
                }
            });
        });

    if !open || close_clicked {
        state.selection.show_lasso_settings_dialog = false;
    }
}

// =============================================================================
// 2. Select Similar Dialog (SEL3 §3.1)
// =============================================================================

fn show_select_similar_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.show_select_similar_dialog {
        return;
    }

    let ref_attrs = state
        .select_similar_reference()
        .and_then(|r| state.resolve_cad_element_attrs(&r));

    let mut open = true;
    let mut trigger_ok = false;
    let mut trigger_cancel = false;

    let center = ctx.content_rect().center();
    egui::Window::new("Select Similar")
        .id(egui::Id::unique("havex_selection_select_similar_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(340.0)
        .show(ctx, |ui| {
            if let Some(ref attrs) = ref_attrs {
                ui.small(
                    RichText::new(format!(
                        "Reference: {} #{} on '{}'",
                        attrs.elem_ref.kind.title_label(),
                        attrs.elem_ref.element_id,
                        attrs.layer_name
                    ))
                    .color(Color32::from_rgb(130, 195, 255)),
                );
            } else {
                ui.colored_label(
                    Color32::from_rgb(245, 165, 90),
                    "No reference element selected.",
                );
            }

            ui.add_space(6.0);
            ui.strong("Criteria (AND):");
            let criteria = &mut state.selection.select_similar;
            ui.checkbox(
                &mut criteria.like_object,
                "Like Object (Point / Line / Polygon / Text)",
            );
            ui.checkbox(&mut criteria.like_color, "Like Colour (resolved RGBA)");
            let has_line_attrs = ref_attrs.as_ref().is_some_and(|a| a.linetype.is_some());
            ui.add_enabled(
                has_line_attrs,
                egui::Checkbox::new(&mut criteria.like_line, "Like Line (LineType)"),
            );
            let has_weight_attrs = ref_attrs
                .as_ref()
                .is_some_and(|a| a.lineweight_mm.is_some());
            ui.add_enabled(
                has_weight_attrs,
                egui::Checkbox::new(&mut criteria.like_weight, "Like Weight (Lineweight mm)"),
            );
            let has_marker_attrs = ref_attrs.as_ref().is_some_and(|a| a.marker.is_some());
            ui.add_enabled(
                has_marker_attrs,
                egui::Checkbox::new(&mut criteria.like_marker, "Like Marker (Point style)"),
            );
            ui.checkbox(&mut criteria.like_group, "Like Group (metadata tag)");

            ui.add_space(6.0);
            ui.separator();
            ui.strong("Selection Promotion:");
            ui.radio_value(
                &mut criteria.promotion,
                SelectionPromotion::CurrentLayerOnly,
                SelectionPromotion::CurrentLayerOnly.label(),
            );
            ui.radio_value(
                &mut criteria.promotion,
                SelectionPromotion::CurrentGroupOrFile,
                SelectionPromotion::CurrentGroupOrFile.label(),
            );
            ui.radio_value(
                &mut criteria.promotion,
                SelectionPromotion::AllVisibleLayers,
                SelectionPromotion::AllVisibleLayers.label(),
            );

            ui.add_space(8.0);
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    trigger_cancel = true;
                }
                if ui
                    .add_enabled(ref_attrs.is_some(), egui::Button::new("OK"))
                    .clicked()
                {
                    trigger_ok = true;
                }
            });
        });

    if trigger_ok {
        let criteria = state.selection.select_similar.clone();
        if let Err(err) = state.apply_select_similar(&criteria) {
            state.last_error = Some(err.to_string());
        } else {
            state.selection.show_select_similar_dialog = false;
        }
    } else if !open || trigger_cancel {
        state.selection.show_select_similar_dialog = false;
    }
}

// =============================================================================
// 3. Floating Non-Modal Filter Window (SEL3 §3.2 — All 16 Toolbar Actions)
// =============================================================================

fn criterion_op_button(ui: &mut egui::Ui, op: &mut FilterCriterionOp, id_salt: &str) {
    let (label, tip, fill) = match *op {
        FilterCriterionOp::Add => (
            "+",
            "Add (+): match elements satisfying this criterion (click to toggle to Remove '-')",
            Color32::from_rgb(38, 110, 68),
        ),
        FilterCriterionOp::Remove => (
            "-",
            "Remove (-): match elements NOT satisfying this criterion (click to toggle to Add '+')",
            Color32::from_rgb(138, 52, 52),
        ),
    };
    let resp = ui
        .push_id(id_salt, |ui| {
            ui.add(
                egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
                    .fill(fill)
                    .min_size(egui::vec2(22.0, 20.0)),
            )
        })
        .inner
        .on_hover_text(tip);
    if resp.clicked() {
        *op = match *op {
            FilterCriterionOp::Add => FilterCriterionOp::Remove,
            FilterCriterionOp::Remove => FilterCriterionOp::Add,
        };
    }
}

fn show_filter_window(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.show_filter_window {
        return;
    }

    let opts = state.collect_filter_picker_options();
    let palette_colors = opts.colors;
    let linetypes = opts.linetypes;
    let weights = opts.weights;
    let loaded_layers = opts.layers;
    let meta_keys = opts.meta_keys;
    let sel_count = state.element_inspect.selected_elements.len();
    let hidden_count = state.selection.hidden_elements.len();
    let has_last = !state.selection.last_selection.is_empty();
    let sel_colors_on = state.selection.selection_colors_enabled;
    let pick_mode_active = state.interaction_mode == InteractionMode::PickFilterElement;

    let mut open = true;
    let mut act_clear_sel = false;
    let mut act_filter_current = false;
    let mut act_filter_add_all = false;
    let mut act_toggle_sel_colors = false;
    let mut act_save_sel = false;
    let mut act_load_sel = false;
    let mut act_restore_hidden_not_matching = false;
    let mut act_show_hidden_matching = false;
    let mut act_load_filter = false;
    let mut act_save_filter = false;
    let mut act_clear_filter = false;
    let mut act_open_visual_overrides = false;
    let mut act_revert_sel = false;
    let mut act_hide_sel = false;
    let mut act_show_only_sel = false;
    let mut act_restore_all_hidden = false;
    let mut act_pick_element = false;

    let center = ctx.content_rect().center();
    egui::Window::new("Selection Filter")
        .id(egui::Id::unique("havex_selection_filter_window"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(true)
        .resizable(true)
        .default_width(470.0)
        .min_width(410.0)
        .show(ctx, |ui| {
            // 1. Live Selection Set Counter
            ui.horizontal(|ui| {
                ui.strong("Selection Set:");
                ui.label(
                    RichText::new(format!("{sel_count} element(s)"))
                        .strong()
                        .color(Color32::from_rgb(100, 225, 210)),
                );
                if hidden_count > 0 {
                    ui.separator();
                    ui.small(
                        RichText::new(format!("{hidden_count} hidden"))
                            .color(Color32::from_rgb(220, 185, 110)),
                    );
                }
                if !state.selection.visual_overrides.is_empty() {
                    ui.separator();
                    ui.small(
                        RichText::new(format!(
                            "{} override(s)",
                            state.selection.visual_overrides.len()
                        ))
                        .color(Color32::from_rgb(190, 165, 250)),
                    );
                }
            });

            ui.add_space(4.0);
            ui.separator();

            // 2. Criteria List (Checkbox + '+'/'-' Toggle + Picker/Input)
            let spec = &mut state.selection.filter_spec;
            Grid::new("havex_filter_criteria_grid")
                .num_columns(3)
                .spacing([6.0, 5.0])
                .show(ui, |ui| {
                    // Like Object
                    ui.checkbox(&mut spec.object_enabled, "Like Object");
                    criterion_op_button(ui, &mut spec.object_op, "flt_op_obj");
                    ui.horizontal(|ui| {
                        for kind_str in ["Point", "Line", "Polygon", "Text"] {
                            let mut checked = spec
                                .object_kinds
                                .iter()
                                .any(|k| k.eq_ignore_ascii_case(kind_str));
                            if ui.checkbox(&mut checked, kind_str).changed() {
                                spec.object_kinds
                                    .retain(|k| !k.eq_ignore_ascii_case(kind_str));
                                if checked {
                                    spec.object_kinds.push(kind_str.to_string());
                                }
                            }
                        }
                    });
                    ui.end_row();

                    // Like Colour
                    ui.checkbox(&mut spec.color_enabled, "Like Colour");
                    criterion_op_button(ui, &mut spec.color_op, "flt_op_col");
                    ui.horizontal(|ui| {
                        let mut rgba = spec.color_rgba.unwrap_or([1.0, 1.0, 1.0, 1.0]);
                        let mut c32 = rgba_to_color32(rgba);
                        if ui.color_edit_button_srgba(&mut c32).changed() {
                            rgba = color32_to_rgba(c32);
                            spec.color_rgba = Some(rgba);
                        }
                        if !palette_colors.is_empty() {
                            egui::ComboBox::from_id_salt("flt_color_palette_combo")
                                .selected_text("Layer palette")
                                .width(115.0)
                                .show_ui(ui, |ui| {
                                    for &c in &palette_colors {
                                        let label = format!(
                                            "#{:02X}{:02X}{:02X}",
                                            (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                                            (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                                            (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                                        );
                                        let swatch = rgba_to_color32(c);
                                        ui.horizontal(|ui| {
                                            ui.colored_label(swatch, "■");
                                            if ui.selectable_label(false, label).clicked() {
                                                spec.color_rgba = Some(c);
                                            }
                                        });
                                    }
                                });
                        }
                    });
                    ui.end_row();

                    // Like Line
                    ui.checkbox(&mut spec.linetype_enabled, "Like Line");
                    criterion_op_button(ui, &mut spec.linetype_op, "flt_op_line");
                    let cur_lt = spec
                        .linetype_name
                        .clone()
                        .unwrap_or_else(|| "Solid".to_string());
                    egui::ComboBox::from_id_salt("flt_linetype_combo")
                        .selected_text(&cur_lt)
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            for lt in &linetypes {
                                if ui
                                    .selectable_label(cur_lt.eq_ignore_ascii_case(lt), lt)
                                    .clicked()
                                {
                                    spec.linetype_name = Some(lt.clone());
                                }
                            }
                        });
                    ui.end_row();

                    // Like Weight
                    ui.checkbox(&mut spec.lineweight_enabled, "Like Weight");
                    criterion_op_button(ui, &mut spec.lineweight_op, "flt_op_weight");
                    ui.horizontal(|ui| {
                        let mut lw = spec.lineweight_mm.unwrap_or(0.25);
                        if ui
                            .add(
                                egui::DragValue::new(&mut lw)
                                    .range(0.0..=5.0)
                                    .speed(0.05)
                                    .max_decimals(2)
                                    .suffix(" mm"),
                            )
                            .changed()
                        {
                            spec.lineweight_mm = Some(lw);
                        }
                        if !weights.is_empty() {
                            egui::ComboBox::from_id_salt("flt_weight_combo")
                                .selected_text("Presets")
                                .width(85.0)
                                .show_ui(ui, |ui| {
                                    for &w in &weights {
                                        if ui
                                            .selectable_label(false, format!("{w:.2} mm"))
                                            .clicked()
                                        {
                                            spec.lineweight_mm = Some(w);
                                        }
                                    }
                                });
                        }
                    });
                    ui.end_row();

                    // Like Marker
                    ui.checkbox(&mut spec.marker_enabled, "Like Marker");
                    criterion_op_button(ui, &mut spec.marker_op, "flt_op_marker");
                    let cur_marker = spec
                        .marker_style
                        .as_deref()
                        .and_then(marker_style_from_spec_str)
                        .unwrap_or(CadMarkerStyle::Dot);
                    egui::ComboBox::from_id_salt("flt_marker_combo")
                        .selected_text(marker_style_to_spec_str(cur_marker))
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            for m in CadMarkerStyle::ALL {
                                let label = marker_style_to_spec_str(m);
                                if ui.selectable_label(cur_marker == m, label).clicked() {
                                    spec.marker_style = Some(label.to_string());
                                }
                            }
                        });
                    ui.end_row();

                    // Like Layer Wildcard
                    ui.checkbox(&mut spec.layer_enabled, "Like Layer Wildcard");
                    criterion_op_button(ui, &mut spec.layer_op, "flt_op_layer");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut spec.layer_wildcard)
                                .desired_width(145.0)
                                .hint_text("e.g. PIT_*"),
                        );
                        if !loaded_layers.is_empty() {
                            egui::ComboBox::from_id_salt("flt_layer_pick_combo")
                                .selected_text("▾")
                                .width(34.0)
                                .show_ui(ui, |ui| {
                                    for lyr in &loaded_layers {
                                        if ui.selectable_label(false, lyr).clicked() {
                                            spec.layer_wildcard = lyr.clone();
                                        }
                                    }
                                });
                        }
                    });
                    ui.end_row();

                    // Like Element Name
                    ui.checkbox(&mut spec.name_enabled, "Like Element Name");
                    criterion_op_button(ui, &mut spec.name_op, "flt_op_name");
                    ui.add(
                        egui::TextEdit::singleline(&mut spec.name_pattern)
                            .desired_width(190.0)
                            .hint_text("Name / string_id (*, ?)"),
                    );
                    ui.end_row();

                    // Like Group
                    ui.checkbox(&mut spec.group_enabled, "Like Group");
                    criterion_op_button(ui, &mut spec.group_op, "flt_op_group");
                    ui.add(
                        egui::TextEdit::singleline(&mut spec.group_pattern)
                            .desired_width(190.0)
                            .hint_text("Group tag (*, ?)"),
                    );
                    ui.end_row();

                    // Like Metadata
                    ui.checkbox(&mut spec.metadata_enabled, "Like Metadata");
                    criterion_op_button(ui, &mut spec.metadata_op, "flt_op_meta");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut spec.metadata_key)
                                .desired_width(78.0)
                                .hint_text("Key"),
                        );
                        if !meta_keys.is_empty() {
                            egui::ComboBox::from_id_salt("flt_meta_key_combo")
                                .selected_text("▾")
                                .width(28.0)
                                .show_ui(ui, |ui| {
                                    for k in &meta_keys {
                                        if ui.selectable_label(false, k).clicked() {
                                            spec.metadata_key = k.clone();
                                        }
                                    }
                                });
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut spec.metadata_pattern)
                                .desired_width(92.0)
                                .hint_text("Value (*, ?)"),
                        );
                    });
                    ui.end_row();
                });

            ui.add_space(6.0);
            ui.separator();
            ui.strong("Actions:");

            // 3. All 16 Toolbar Actions (grouped cleanly into compact rows)
            // Row A: Selection Evaluation & Pick (#2, #3, #16, #1, #12)
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new("Filter Current Set"))
                    .on_hover_text("Apply active criteria only to currently selected elements")
                    .clicked()
                {
                    act_filter_current = true;
                }
                if ui
                    .button("Filter & Add All")
                    .on_hover_text("Keep current selection and add all visible matching elements")
                    .clicked()
                {
                    act_filter_add_all = true;
                }
                let pick_btn = egui::Button::new(if pick_mode_active {
                    "Pick Element [Active]"
                } else {
                    "Pick Element"
                });
                if ui
                    .add(pick_btn)
                    .on_hover_text(
                        "Pick Element for a Filter: click 1 element in viewport to auto-fill criteria",
                    )
                    .clicked()
                {
                    act_pick_element = true;
                }
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new("Clear Selection"))
                    .on_hover_text("Clear active selection set")
                    .clicked()
                {
                    act_clear_sel = true;
                }
                if ui
                    .add_enabled(has_last || sel_count > 0, egui::Button::new("Revert Selection"))
                    .on_hover_text("Revert to Last Selection Set")
                    .clicked()
                {
                    act_revert_sel = true;
                }
            });

            // Row B: Display, Visual Overrides & Visibility (#4, #11, #13, #14, #15)
            ui.horizontal_wrapped(|ui| {
                let col_label = if sel_colors_on {
                    "Selection Colours: ON"
                } else {
                    "Selection Colours: OFF"
                };
                if ui
                    .button(col_label)
                    .on_hover_text("Toggle selection highlight colours in viewport (selection stays active)")
                    .clicked()
                {
                    act_toggle_sel_colors = true;
                }
                if ui
                    .button("Set Attributes...")
                    .on_hover_text(
                        "Selection Set Attributes: non-destructive per-session Visual Overrides",
                    )
                    .clicked()
                {
                    act_open_visual_overrides = true;
                }
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new("Hide Selection"))
                    .on_hover_text("Hide Selection Set (in-memory per session)")
                    .clicked()
                {
                    act_hide_sel = true;
                }
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new("Show Only Selection"))
                    .on_hover_text("Isolate display to only the active Selection Set")
                    .clicked()
                {
                    act_show_only_sel = true;
                }
                if ui
                    .add_enabled(hidden_count > 0, egui::Button::new("Restore Hidden"))
                    .on_hover_text("Restore all hidden elements (All Visible)")
                    .clicked()
                {
                    act_restore_all_hidden = true;
                }
            });

            // Row C: Hidden Filter Ops (#6, #7)
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        hidden_count > 0,
                        egui::Button::new("Restore Hidden on Options"),
                    )
                    .on_hover_text("Restore hidden elements that do NOT match active filter options")
                    .clicked()
                {
                    act_restore_hidden_not_matching = true;
                }
                if ui
                    .add_enabled(
                        hidden_count > 0,
                        egui::Button::new("Show Hidden Matching Options"),
                    )
                    .on_hover_text("Restore hidden elements that DO match active filter options")
                    .clicked()
                {
                    act_show_hidden_matching = true;
                }
            });

            // Row D: Spec Persistence & Filter Reset (#8, #9, #10, #5 Save & Load)
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Load Filter...")
                    .on_hover_text("Load Filter from specs/selection/selection_filter/*.hvxspec")
                    .clicked()
                {
                    act_load_filter = true;
                }
                if ui
                    .button("Save Filter...")
                    .on_hover_text("Save Filter to specs/selection/selection_filter/*.hvxspec")
                    .clicked()
                {
                    act_save_filter = true;
                }
                if ui
                    .button("Clear Filter")
                    .on_hover_text("Reset all filter criteria checkboxes and fields")
                    .clicked()
                {
                    act_clear_filter = true;
                }
                ui.separator();
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new("Save Selection..."))
                    .on_hover_text("Save Selection to specs/selection/selection_set/*.hvxspec")
                    .clicked()
                {
                    act_save_sel = true;
                }
                if ui
                    .button("Load Selection...")
                    .on_hover_text("Load Selection from specs/selection/selection_set/*.hvxspec")
                    .clicked()
                {
                    act_load_sel = true;
                }
            });
        });

    if !open {
        state.selection.show_filter_window = false;
    }

    if act_clear_sel {
        state.clear_viewport_selection();
    }
    if act_filter_current {
        state.filter_current_selection();
    }
    if act_filter_add_all {
        state.filter_and_add_all_elements();
    }
    if act_toggle_sel_colors {
        state.toggle_selection_colors();
    }
    if act_save_sel {
        open_selection_save_spec_dialog(state, SelectionSpecKind::SelectionSet);
    }
    if act_load_sel {
        open_selection_load_spec_dialog(state, SelectionSpecKind::SelectionSet);
    }
    if act_restore_hidden_not_matching {
        state.restore_hidden_elements_not_matching_filter();
    }
    if act_show_hidden_matching {
        state.show_hidden_elements_matching_filter();
    }
    if act_load_filter {
        open_selection_load_spec_dialog(state, SelectionSpecKind::Filter);
    }
    if act_save_filter {
        open_selection_save_spec_dialog(state, SelectionSpecKind::Filter);
    }
    if act_clear_filter {
        state.clear_filter_spec();
    }
    if act_open_visual_overrides {
        state.selection.visual_override_dialog.open = true;
    }
    if act_revert_sel {
        state.revert_to_last_selection();
    }
    if act_hide_sel {
        state.hide_selected_elements();
    }
    if act_show_only_sel {
        state.show_only_selected_elements();
    }
    if act_restore_all_hidden {
        state.all_visible_elements();
    }
    if act_pick_element {
        if pick_mode_active {
            state.cancel_selection_mode();
        } else {
            state.start_pick_filter_element_mode();
        }
    }
}

// =============================================================================
// 4. Selection Set Attributes — Visual Overrides Sub-Dialog (Action #11)
// =============================================================================

fn show_visual_overrides_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.visual_override_dialog.open {
        return;
    }

    let sel_count = state.element_inspect.selected_elements.len();
    let total_overrides = state.selection.visual_overrides.len();
    let mut open = true;
    let mut trigger_apply = false;
    let mut trigger_clear_sel = false;
    let mut trigger_clear_all = false;
    let mut trigger_close = false;

    let center = ctx.content_rect().center();
    egui::Window::new("Selection Set Attributes (Visual Overrides)")
        .id(egui::Id::unique("havex_selection_visual_overrides_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(350.0)
        .show(ctx, |ui| {
            ui.small(
                RichText::new(
                    "In-memory per-session visual overrides only (non-destructive to .hvxgrp).",
                )
                .color(Color32::from_rgb(160, 195, 225)),
            );
            ui.add_space(6.0);

            let dlg = &mut state.selection.visual_override_dialog;
            Grid::new("havex_visual_overrides_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.checkbox(&mut dlg.apply_color, "Override Colour");
                    let mut c32 = rgba_to_color32(dlg.color);
                    if ui
                        .add_enabled_ui(dlg.apply_color, |ui| ui.color_edit_button_srgba(&mut c32))
                        .inner
                        .changed()
                    {
                        dlg.color = color32_to_rgba(c32);
                    }
                    ui.end_row();

                    ui.checkbox(&mut dlg.apply_lineweight, "Override Weight");
                    ui.add_enabled(
                        dlg.apply_lineweight,
                        egui::DragValue::new(&mut dlg.lineweight_mm)
                            .range(0.0..=5.0)
                            .speed(0.05)
                            .max_decimals(2)
                            .suffix(" mm"),
                    );
                    ui.end_row();

                    ui.checkbox(&mut dlg.apply_linetype, "Override Line");
                    ui.add_enabled_ui(dlg.apply_linetype, |ui| {
                        let cur = dlg.linetype.display_label().to_string();
                        egui::ComboBox::from_id_salt("vis_ovr_linetype_combo")
                            .selected_text(cur)
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for pat in [
                                    LineTypePattern::Solid,
                                    LineTypePattern::Dashed,
                                    LineTypePattern::Dotted,
                                    LineTypePattern::DashDot,
                                    LineTypePattern::DashDotDot,
                                    LineTypePattern::Center,
                                ] {
                                    let lbl = pat.display_label().to_string();
                                    if ui.selectable_label(dlg.linetype == pat, lbl).clicked() {
                                        dlg.linetype = pat;
                                    }
                                }
                            });
                    });
                    ui.end_row();
                });

            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(sel_count > 0, egui::Button::new("Apply to Selection"))
                    .clicked()
                {
                    trigger_apply = true;
                }
                if ui
                    .add_enabled(
                        total_overrides > 0 && sel_count > 0,
                        egui::Button::new("Clear Selected"),
                    )
                    .clicked()
                {
                    trigger_clear_sel = true;
                }
                if ui
                    .add_enabled(total_overrides > 0, egui::Button::new("Clear All"))
                    .clicked()
                {
                    trigger_clear_all = true;
                }
                if ui.button("Close").clicked() {
                    trigger_close = true;
                }
            });
        });

    if trigger_apply {
        let dlg = &state.selection.visual_override_dialog;
        let style = CadEntityStyle {
            color: dlg.apply_color.then_some(dlg.color),
            lineweight_mm: dlg.apply_lineweight.then_some(dlg.lineweight_mm),
            linetype: dlg.apply_linetype.then(|| dlg.linetype.clone()),
            linetype_name: dlg
                .apply_linetype
                .then(|| dlg.linetype.display_label().to_string()),
            linetype_scale: None,
            fill_pattern: None,
            annotation: None,
        };
        state.apply_visual_overrides_to_selection(style);
    }
    if trigger_clear_sel {
        state.clear_visual_overrides(true);
    }
    if trigger_clear_all {
        state.clear_visual_overrides(false);
    }
    if !open || trigger_close {
        state.selection.visual_override_dialog.open = false;
    }
}

// =============================================================================
// 5. Load / Save `.hvxspec` Dialogs (Actions #5, #8, #9 — spec_dialog.rs pattern)
// =============================================================================

pub fn open_selection_load_spec_dialog(state: &mut AppState, kind: SelectionSpecKind) {
    let dlg = &mut state.selection.spec_load_dialog;
    dlg.open = true;
    dlg.kind = kind;
    dlg.selected_name.clear();
    dlg.external_path = None;
    dlg.error = None;

    if let Some(ref root) = state.project_dir {
        if let Ok(names) = list_form_specs(root, SPEC_SUBCATEGORY_SELECTION, kind.form_id()) {
            if let Some(first) = names.first() {
                dlg.selected_name = first.clone();
            }
        }
    }
}

pub fn open_selection_save_spec_dialog(state: &mut AppState, kind: SelectionSpecKind) {
    let dlg = &mut state.selection.spec_save_dialog;
    dlg.open = true;
    dlg.kind = kind;
    dlg.error = None;
}

fn show_selection_load_spec_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.spec_load_dialog.open {
        return;
    }

    let kind = state.selection.spec_load_dialog.kind;
    let title = format!("Load {}", kind.display_title());
    let project_root = state.project_dir.clone();
    let spec_names = project_root
        .as_deref()
        .and_then(|r| list_form_specs(r, SPEC_SUBCATEGORY_SELECTION, kind.form_id()).ok())
        .unwrap_or_default();

    if state.selection.spec_load_dialog.external_path.is_none()
        && !spec_names.is_empty()
        && !spec_names
            .iter()
            .any(|n| n == &state.selection.spec_load_dialog.selected_name)
    {
        if let Some(first) = spec_names.first() {
            state.selection.spec_load_dialog.selected_name = first.clone();
        }
    }

    let mut open = true;
    let mut trigger_ok = false;
    let mut trigger_cancel = false;
    let mut trigger_browse = false;

    let center = ctx.content_rect().center();
    egui::Window::new(title)
        .id(egui::Id::unique("havex_selection_load_spec_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(390.0)
        .show(ctx, |ui| {
            let dlg = &mut state.selection.spec_load_dialog;
            Grid::new("havex_sel_load_spec_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Name:");
                    if let Some(ext_lbl) = dlg.external_path.as_ref().map(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("external.hvxspec")
                            .to_string()
                    }) {
                        ui.horizontal(|ui| {
                            ui.monospace(ext_lbl);
                            if ui.small_button("x").clicked() {
                                dlg.external_path = None;
                            }
                        });
                    } else {
                        let selected = if dlg.selected_name.is_empty() {
                            if spec_names.is_empty() {
                                "(No specs found)"
                            } else {
                                "(Select)"
                            }
                        } else {
                            dlg.selected_name.as_str()
                        };
                        egui::ComboBox::from_id_salt("havex_sel_load_name_combo")
                            .selected_text(selected)
                            .width(230.0)
                            .show_ui(ui, |ui| {
                                for n in &spec_names {
                                    ui.selectable_value(&mut dlg.selected_name, n.clone(), n);
                                }
                            });
                    }
                    ui.end_row();
                });

            ui.add_space(4.0);
            if ui
                .button("Browse...")
                .on_hover_text("Load a .hvxspec file from another folder")
                .clicked()
            {
                trigger_browse = true;
            }

            if let Some(ref err) = dlg.error {
                ui.add_space(4.0);
                ui.colored_label(Color32::from_rgb(245, 105, 105), err);
            }

            ui.add_space(8.0);
            ui.separator();
            let can_ok = dlg.external_path.is_some() || !dlg.selected_name.trim().is_empty();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    trigger_cancel = true;
                }
                if ui.add_enabled(can_ok, egui::Button::new("OK")).clicked() {
                    trigger_ok = true;
                }
            });
        });

    if trigger_browse {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Havex Form Spec", &["hvxspec"])
            .pick_file()
        {
            state.selection.spec_load_dialog.external_path = Some(path);
            state.selection.spec_load_dialog.error = None;
        }
    }

    if trigger_ok {
        let ext = state.selection.spec_load_dialog.external_path.clone();
        let name = state.selection.spec_load_dialog.selected_name.clone();
        let res = match kind {
            SelectionSpecKind::Filter => {
                if let Some(path) = ext {
                    state.load_filter_spec_from_path(&path)
                } else {
                    state.load_filter_spec_from_project(&name)
                }
            }
            SelectionSpecKind::SelectionSet => {
                let r = if let Some(path) = ext {
                    state.load_selection_set_from_path(&path)
                } else {
                    state.load_selection_set_from_project(&name)
                };
                r.map(|_| ())
            }
        };
        match res {
            Ok(()) => {
                state.selection.spec_load_dialog.open = false;
                state.selection.spec_load_dialog.error = None;
            }
            Err(err) => {
                state.selection.spec_load_dialog.error = Some(err.to_string());
            }
        }
    } else if !open || trigger_cancel {
        state.selection.spec_load_dialog.open = false;
    }
}

fn show_selection_save_spec_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.spec_save_dialog.open {
        return;
    }

    let kind = state.selection.spec_save_dialog.kind;
    let title = format!("Save {}", kind.display_title());
    let project_root = state.project_dir.clone();
    let existing = project_root
        .as_deref()
        .and_then(|r| list_form_specs(r, SPEC_SUBCATEGORY_SELECTION, kind.form_id()).ok())
        .unwrap_or_default();

    let mut open = true;
    let mut trigger_save = false;
    let mut trigger_cancel = false;

    let center = ctx.content_rect().center();
    egui::Window::new(title)
        .id(egui::Id::unique("havex_selection_save_spec_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(390.0)
        .show(ctx, |ui| {
            let dlg = &mut state.selection.spec_save_dialog;
            ui.small(
                RichText::new(format!(
                    "Location: {}/{}/{}/",
                    PROJECT_SPECS_DIR,
                    SPEC_SUBCATEGORY_SELECTION,
                    kind.form_id()
                ))
                .color(Color32::from_rgb(160, 195, 225)),
            );
            ui.add_space(4.0);

            Grid::new("havex_sel_save_spec_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.name)
                            .desired_width(230.0)
                            .hint_text("e.g. pit08_crest"),
                    );
                    ui.end_row();

                    if !existing.is_empty() {
                        ui.label("Existing:");
                        egui::ComboBox::from_id_salt("havex_sel_save_existing_combo")
                            .selected_text("Pick to overwrite...")
                            .width(230.0)
                            .show_ui(ui, |ui| {
                                for n in &existing {
                                    if ui.selectable_label(false, n).clicked() {
                                        dlg.name = n.clone();
                                    }
                                }
                            });
                        ui.end_row();
                    }
                });

            if let Some(ref err) = dlg.error {
                ui.add_space(4.0);
                ui.colored_label(Color32::from_rgb(245, 105, 105), err);
            }

            ui.add_space(8.0);
            ui.separator();
            let can_save = !dlg.name.trim().is_empty();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    trigger_cancel = true;
                }
                if ui
                    .add_enabled(can_save, egui::Button::new("Save"))
                    .clicked()
                {
                    trigger_save = true;
                }
            });
        });

    if trigger_save {
        let name = state.selection.spec_save_dialog.name.trim().to_string();
        let res = if state.project_dir.is_some() {
            match kind {
                SelectionSpecKind::Filter => state.save_filter_spec_to_project(&name).map(|_| ()),
                SelectionSpecKind::SelectionSet => {
                    state.save_selection_set_to_project(&name).map(|_| ())
                }
            }
        } else if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{name}.hvxspec"))
            .add_filter("Havex Form Spec", &["hvxspec"])
            .save_file()
        {
            match kind {
                SelectionSpecKind::Filter => state.save_filter_spec_to_path(&path, &name),
                SelectionSpecKind::SelectionSet => state.save_selection_set_to_path(&path, &name),
            }
        } else {
            Ok(())
        };

        match res {
            Ok(()) => {
                state.selection.spec_save_dialog.open = false;
                state.selection.spec_save_dialog.error = None;
            }
            Err(err) => {
                state.selection.spec_save_dialog.error = Some(err.to_string());
            }
        }
    } else if !open || trigger_cancel {
        state.selection.spec_save_dialog.open = false;
    }
}

// =============================================================================
// 7. Find Elements by Metadata Dialog (SEL4 §3.4)
// =============================================================================

fn show_find_elements_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.find_elements_dialog.open {
        return;
    }

    let available_keys = state.collect_all_metadata_keys();
    let mut open = true;
    let mut trigger_apply = false;
    let mut trigger_ok = false;
    let mut trigger_cancel = false;

    let center = ctx.content_rect().center();
    egui::Window::new("Find Elements by Metadata")
        .id(egui::Id::unique("havex_selection_find_elements_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .show(ctx, |ui| {
            let dlg = &mut state.selection.find_elements_dialog;
            Grid::new("havex_find_elements_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Metadata Name:");
                    let selected_label = if dlg.metadata_name.is_empty() {
                        "Select metadata..."
                    } else {
                        dlg.metadata_name.as_str()
                    };
                    egui::ComboBox::from_id_salt("havex_find_elements_meta_combo")
                        .selected_text(selected_label)
                        .width(230.0)
                        .show_ui(ui, |ui| {
                            for key in &available_keys {
                                if ui
                                    .selectable_label(
                                        dlg.metadata_name.eq_ignore_ascii_case(key),
                                        key,
                                    )
                                    .clicked()
                                {
                                    dlg.metadata_name = key.clone();
                                    dlg.error = None;
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("Search string:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut dlg.search_string)
                            .desired_width(230.0)
                            .hint_text("case-insensitive substring"),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        trigger_ok = true;
                    }
                    ui.end_row();
                });

            if let Some(count) = dlg.last_match_count {
                ui.add_space(4.0);
                ui.small(
                    RichText::new(format!("Matched {count} element(s) in visible CAD layers."))
                        .color(Color32::from_rgb(100, 225, 210)),
                );
            }
            if let Some(ref err) = dlg.error {
                ui.add_space(4.0);
                ui.colored_label(Color32::from_rgb(245, 105, 105), err);
            }

            ui.add_space(8.0);
            ui.separator();
            let can_run = !dlg.metadata_name.trim().is_empty();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    trigger_cancel = true;
                }
                if ui.add_enabled(can_run, egui::Button::new("OK")).clicked() {
                    trigger_ok = true;
                }
                if ui
                    .add_enabled(can_run, egui::Button::new("Apply"))
                    .clicked()
                {
                    trigger_apply = true;
                }
            });
        });

    if trigger_apply || trigger_ok {
        let key = state.selection.find_elements_dialog.metadata_name.clone();
        let search = state.selection.find_elements_dialog.search_string.clone();
        match state.find_elements_by_metadata(&key, &search) {
            Ok(_) => {
                if trigger_ok {
                    state.selection.find_elements_dialog.open = false;
                }
            }
            Err(err) => {
                state.selection.find_elements_dialog.error = Some(err.to_string());
            }
        }
    } else if !open || trigger_cancel {
        state.selection.find_elements_dialog.open = false;
    }
}

// =============================================================================
// 8. Add Name Value / Add Group Value / Add Metadata Dialog (SEL4 §3.4)
// =============================================================================

fn show_set_metadata_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.set_metadata_dialog.open {
        return;
    }

    let active_layer_id = state.active_edit_layer_id().map(ToOwned::to_owned);
    let active_layer_name = state
        .active_edit_layer_name()
        .unwrap_or("(no active edit layer)")
        .to_string();
    let existing_keys = active_layer_id
        .as_deref()
        .map(|id| state.collect_layer_metadata_keys(id, false))
        .unwrap_or_default();
    let selected_on_active = active_layer_id.as_deref().map_or(0, |lid| {
        state
            .element_inspect
            .selected_elements
            .iter()
            .filter(|e| e.layer_id == lid)
            .count()
    });

    let kind = state.selection.set_metadata_dialog.kind;
    let mut open = true;
    let mut trigger_ok = false;
    let mut trigger_cancel = false;

    let center = ctx.content_rect().center();
    egui::Window::new(kind.window_title())
        .id(egui::Id::unique("havex_selection_set_metadata_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .show(ctx, |ui| {
            ui.small(
                RichText::new(format!(
                    "Active Edit Layer: {active_layer_name}  ({selected_on_active} selected element(s))"
                ))
                .color(Color32::from_rgb(130, 195, 255)),
            );
            ui.add_space(6.0);

            let dlg = &mut state.selection.set_metadata_dialog;
            Grid::new("havex_set_metadata_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Metadata Name:");
                    if let Some(locked) = kind.locked_key() {
                        let mut locked_str = locked.to_string();
                        ui.add_enabled(
                            false,
                            egui::TextEdit::singleline(&mut locked_str).desired_width(220.0),
                        );
                    } else {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut dlg.metadata_name)
                                    .desired_width(150.0)
                                    .hint_text("e.g. Seam"),
                            );
                            if !existing_keys.is_empty() {
                                egui::ComboBox::from_id_salt("havex_set_meta_existing_combo")
                                    .selected_text("Existing")
                                    .width(86.0)
                                    .show_ui(ui, |ui| {
                                        for k in &existing_keys {
                                            if ui.selectable_label(false, k).clicked() {
                                                dlg.metadata_name = k.clone();
                                            }
                                        }
                                    });
                            }
                        });
                    }
                    ui.end_row();

                    ui.label("Metadata Value:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut dlg.metadata_value)
                            .desired_width(220.0)
                            .hint_text("Enter value"),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        trigger_ok = true;
                    }
                    ui.end_row();
                });

            if let Some(ref err) = dlg.error {
                ui.add_space(4.0);
                ui.colored_label(Color32::from_rgb(245, 105, 105), err);
            }

            ui.add_space(8.0);
            ui.separator();
            let key_non_empty = kind.locked_key().is_some() || !dlg.metadata_name.trim().is_empty();
            let can_commit = active_layer_id.is_some() && selected_on_active > 0 && key_non_empty;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    trigger_cancel = true;
                }
                if ui
                    .add_enabled(can_commit, egui::Button::new("OK"))
                    .clicked()
                {
                    trigger_ok = true;
                }
            });
        });

    if trigger_ok {
        let key = match kind {
            SetMetadataDialogKind::Name => crate::state::METADATA_KEY_NAME.to_string(),
            SetMetadataDialogKind::Group => crate::state::METADATA_KEY_GROUP.to_string(),
            SetMetadataDialogKind::Custom => {
                state.selection.set_metadata_dialog.metadata_name.clone()
            }
        };
        let value = state.selection.set_metadata_dialog.metadata_value.clone();
        match state.set_metadata_on_selected_elements(&key, &value) {
            Ok(_) => {
                state.selection.set_metadata_dialog.open = false;
                state.selection.set_metadata_dialog.error = None;
            }
            Err(err) => {
                state.selection.set_metadata_dialog.error = Some(err.to_string());
            }
        }
    } else if !open || trigger_cancel {
        state.selection.set_metadata_dialog.open = false;
    }
}

// =============================================================================
// 9. Manage Metadata Dialog — Layer-wide Bulk Edit (SEL4 §3.4)
// =============================================================================

fn show_manage_metadata_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.selection.manage_metadata_dialog.open {
        return;
    }

    let Some(layer_id) = state.selection.manage_metadata_dialog.layer_id.clone() else {
        state.selection.manage_metadata_dialog.open = false;
        return;
    };
    let is_still_active = state.active_edit_layer_id() == Some(layer_id.as_str());
    let layer_name = state
        .boundaries
        .iter()
        .find(|b| b.id == layer_id)
        .map(|b| b.name.clone())
        .unwrap_or_else(|| layer_id.clone());
    let all_existing_keys = state.collect_layer_metadata_keys(&layer_id, true);
    let removable_custom_keys = state.collect_layer_metadata_keys(&layer_id, false);

    let mut open = true;
    let mut trigger_apply = false;
    let mut trigger_ok = false;
    let mut trigger_cancel = false;

    let center = ctx.content_rect().center();
    egui::Window::new(format!("Manage Metadata — {layer_name}"))
        .id(egui::Id::unique("havex_selection_manage_metadata_dialog"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .show(ctx, |ui| {
            if !is_still_active {
                ui.colored_label(
                    Color32::from_rgb(245, 165, 90),
                    "Edit Session for this layer is no longer active.",
                );
                ui.add_space(6.0);
            }

            let dlg = &mut state.selection.manage_metadata_dialog;
            let prev_action = dlg.action;
            ui.radio_value(
                &mut dlg.action,
                ManageMetadataAction::AddNew,
                ManageMetadataAction::AddNew.label(),
            );
            ui.radio_value(
                &mut dlg.action,
                ManageMetadataAction::UpdateExisting,
                ManageMetadataAction::UpdateExisting.label(),
            );
            ui.radio_value(
                &mut dlg.action,
                ManageMetadataAction::RemoveSpecific,
                ManageMetadataAction::RemoveSpecific.label(),
            );
            if dlg.action != prev_action {
                dlg.error = None;
                if dlg.action == ManageMetadataAction::RemoveSpecific
                    && crate::state::is_reserved_metadata_key(&dlg.metadata_name)
                {
                    dlg.metadata_name.clear();
                }
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            Grid::new("havex_manage_metadata_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Metadata Name:");
                    match dlg.action {
                        ManageMetadataAction::AddNew => {
                            ui.add(
                                egui::TextEdit::singleline(&mut dlg.metadata_name)
                                    .desired_width(230.0)
                                    .hint_text("e.g. PitBlock"),
                            );
                        }
                        ManageMetadataAction::UpdateExisting => {
                            let selected_lbl = if dlg.metadata_name.is_empty() {
                                "Select existing metadata..."
                            } else {
                                dlg.metadata_name.as_str()
                            };
                            egui::ComboBox::from_id_salt("havex_manage_meta_update_combo")
                                .selected_text(selected_lbl)
                                .width(230.0)
                                .show_ui(ui, |ui| {
                                    for k in &all_existing_keys {
                                        if ui
                                            .selectable_label(
                                                dlg.metadata_name.eq_ignore_ascii_case(k),
                                                k,
                                            )
                                            .clicked()
                                        {
                                            dlg.metadata_name = k.clone();
                                            dlg.error = None;
                                        }
                                    }
                                });
                        }
                        ManageMetadataAction::RemoveSpecific => {
                            let selected_lbl = if dlg.metadata_name.is_empty() {
                                if removable_custom_keys.is_empty() {
                                    "(no custom metadata)"
                                } else {
                                    "Select custom metadata..."
                                }
                            } else {
                                dlg.metadata_name.as_str()
                            };
                            egui::ComboBox::from_id_salt("havex_manage_meta_remove_combo")
                                .selected_text(selected_lbl)
                                .width(230.0)
                                .show_ui(ui, |ui| {
                                    for k in &removable_custom_keys {
                                        if ui
                                            .selectable_label(
                                                dlg.metadata_name.eq_ignore_ascii_case(k),
                                                k,
                                            )
                                            .clicked()
                                        {
                                            dlg.metadata_name = k.clone();
                                            dlg.error = None;
                                        }
                                    }
                                });
                        }
                    }
                    ui.end_row();

                    if dlg.action != ManageMetadataAction::RemoveSpecific {
                        let val_label = if dlg.action == ManageMetadataAction::UpdateExisting {
                            "New Value:"
                        } else {
                            "Metadata Value:"
                        };
                        ui.label(val_label);
                        ui.add(
                            egui::TextEdit::singleline(&mut dlg.metadata_value)
                                .desired_width(230.0)
                                .hint_text("Value applied to all elements"),
                        );
                        ui.end_row();
                    }
                });

            if dlg.action == ManageMetadataAction::RemoveSpecific {
                ui.add_space(4.0);
                ui.small(
                    RichText::new("Built-in 'Name' and 'Group' metadata cannot be removed.")
                        .color(Color32::from_rgb(175, 185, 200)),
                );
            }

            if let Some(ref err) = dlg.error {
                ui.add_space(4.0);
                ui.colored_label(Color32::from_rgb(245, 105, 105), err);
            }

            ui.add_space(8.0);
            ui.separator();
            let can_run = is_still_active
                && !dlg.metadata_name.trim().is_empty()
                && !(dlg.action == ManageMetadataAction::RemoveSpecific
                    && crate::state::is_reserved_metadata_key(&dlg.metadata_name));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    trigger_cancel = true;
                }
                if ui.add_enabled(can_run, egui::Button::new("OK")).clicked() {
                    trigger_ok = true;
                }
                if ui
                    .add_enabled(can_run, egui::Button::new("Apply"))
                    .clicked()
                {
                    trigger_apply = true;
                }
            });
        });

    if trigger_apply || trigger_ok {
        let action = state.selection.manage_metadata_dialog.action;
        let key = state.selection.manage_metadata_dialog.metadata_name.clone();
        let val = state
            .selection
            .manage_metadata_dialog
            .metadata_value
            .clone();
        match state.apply_manage_metadata(&layer_id, action, &key, &val) {
            Ok(_) => {
                state.selection.manage_metadata_dialog.error = None;
                if trigger_ok {
                    state.selection.manage_metadata_dialog.open = false;
                }
            }
            Err(err) => {
                state.selection.manage_metadata_dialog.error = Some(err.to_string());
            }
        }
    } else if !open || trigger_cancel {
        state.selection.manage_metadata_dialog.open = false;
    }
}

fn rgba_to_color32(rgba: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn color32_to_rgba(c: Color32) -> [f32; 4] {
    [
        f32::from(c.r()) / 255.0,
        f32::from(c.g()) / 255.0,
        f32::from(c.b()) / 255.0,
        f32::from(c.a()) / 255.0,
    ]
}
