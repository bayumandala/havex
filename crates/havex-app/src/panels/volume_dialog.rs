//! Non-modal floating configuration window (`Volume & SR Setup`) for Cut/Fill,
//! Multi-Seam Stripping Ratio, and Overdig/Underdig (Slice V3).
//!
//! Keeps configuration inputs separate from the `Volume & SR` results dock panel so
//! users can orbit the 3D viewport and pick boundary polygons while tuning parameters.

use crate::app::PanelTab;
use crate::panels::spec_dialog::{
    open_load_spec_dialog, open_save_spec_dialog, show_load_form_spec_dialog,
    show_populate_benches_dialog, show_save_form_spec_dialog,
};
use crate::panels::volume_panel::{option_combo, show_boundary_calc_section};
use crate::state::{AppState, SpecLoadDialogMode, VolumeCalcTab, VolumeSetupTab};
use egui::{Color32, Grid, RichText, ScrollArea};
use egui_dock::DockState;
use havex_domain::check_elevation_slices_warnings;
use havex_geom::ElevationSlice;

/// Render the non-modal floating `Volume & SR Setup` configuration window.
pub fn show_volume_setup_dialog(
    ctx: &egui::Context,
    state: &mut AppState,
    dock_state: &mut DockState<PanelTab>,
) {
    if !state.volume.setup_dialog_open {
        return;
    }

    if state.volume.active_tab == VolumeCalcTab::PlanReview {
        state.volume.active_tab = VolumeCalcTab::CutFill;
    }

    let mut window_open = state.volume.setup_dialog_open;
    let mut trigger_ok = false;
    let mut trigger_apply = false;
    let mut trigger_cancel = false;
    let mut trigger_load_spec = false;
    let mut trigger_quick_save = false;
    let mut trigger_save_as = false;

    let (window, _just_opened) = crate::theme::centered_dialog_window(
        ctx,
        egui::Id::unique("volume_sr_setup_dialog"),
        "Volume & SR Setup",
        &mut window_open,
    );
    window
        .default_width(640.0)
        .min_width(480.0)
        .default_height(520.0)
        .resizable(true)
        .show(ctx, |ui| {
            // Top mode selector
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    &mut state.volume.active_tab,
                    VolumeCalcTab::CutFill,
                    "Cut/Fill",
                );
                ui.selectable_value(
                    &mut state.volume.active_tab,
                    VolumeCalcTab::MultiSeamSr,
                    "Multi-Seam SR",
                );
                ui.selectable_value(
                    &mut state.volume.active_tab,
                    VolumeCalcTab::Overdig,
                    "Overdig",
                );
                if let Some(ref spec_name) = state.volume.active_spec_name {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.small(
                            RichText::new(format!("Spec: {spec_name}"))
                                .color(Color32::from_rgb(130, 195, 255)),
                        );
                    });
                }
            });
            ui.separator();

            // Sub-tabs: Setup | Options
            ui.horizontal(|ui| {
                ui.selectable_value(&mut state.volume.setup_tab, VolumeSetupTab::Setup, "Setup");
                ui.selectable_value(
                    &mut state.volume.setup_tab,
                    VolumeSetupTab::Options,
                    "Options",
                );
            });
            ui.separator();

            let surf_options: Vec<(String, String)> = state
                .surfaces
                .iter()
                .map(|s| (s.id.clone(), s.name.clone()))
                .collect();

            let body_max_h = (ui.available_height() - 42.0).max(160.0);
            ScrollArea::vertical()
                .id_salt("vol_setup_dialog_scroll")
                .max_height(body_max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| match state.volume.setup_tab {
                    VolumeSetupTab::Setup => show_setup_tab(ui, state, &surf_options),
                    VolumeSetupTab::Options => show_options_tab(ui, state),
                });

            ui.separator();

            // Footer bar: left = Load Spec + Save / Save As...; right = OK / Apply / Cancel
            let busy = state.worker.is_busy();
            let elev_err = if state.volume.active_tab != VolumeCalcTab::Overdig
                && state.volume.elevation_breakdown_enabled
            {
                state.validate_volume_elevation_slices().err()
            } else {
                None
            };
            let can_run = !busy && elev_err.is_none();

            if let Some(ref err) = state.last_error {
                ui.label(
                    RichText::new(err)
                        .small()
                        .color(Color32::from_rgb(245, 105, 105)),
                );
            }

            ui.horizontal(|ui| {
                if ui
                    .button("Load Spec...")
                    .on_hover_text("Load a saved .hvxspec form specification")
                    .clicked()
                {
                    trigger_load_spec = true;
                }
                if ui
                    .button("Save")
                    .on_hover_text("Save to active form specification (or open Save As)")
                    .clicked()
                {
                    trigger_quick_save = true;
                }
                ui.menu_button("v", |ui| {
                    if ui.button("Save").clicked() {
                        ui.close();
                        trigger_quick_save = true;
                    }
                    if ui.button("Save As...").clicked() {
                        ui.close();
                        trigger_save_as = true;
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        trigger_cancel = true;
                    }
                    if ui
                        .add_enabled(can_run, egui::Button::new("Apply"))
                        .on_hover_text("Run calculation and keep this setup window open")
                        .clicked()
                    {
                        trigger_apply = true;
                    }
                    if ui
                        .add_enabled(can_run, egui::Button::new("OK"))
                        .on_hover_text("Run calculation and close this setup window")
                        .clicked()
                    {
                        trigger_ok = true;
                    }
                });
            });
        });

    if trigger_load_spec {
        open_load_spec_dialog(state, SpecLoadDialogMode::LoadFull);
    } else if trigger_save_as {
        open_save_spec_dialog(state);
    } else if trigger_quick_save {
        if let Some(active_name) = state.volume.active_spec_name.clone() {
            if state.project_dir.is_some() {
                if let Err(err) = state.save_active_form_spec_to_project(&active_name) {
                    state.last_error = Some(err);
                }
            } else if let Some(active_path) = state.volume.active_spec_path.clone() {
                if let Err(err) = state.save_active_form_spec_to_path(&active_path, &active_name) {
                    state.last_error = Some(err);
                }
            } else {
                open_save_spec_dialog(state);
            }
        } else {
            open_save_spec_dialog(state);
        }
    }

    if trigger_ok || trigger_apply {
        match state.dispatch_active_volume_job() {
            Ok(()) => {
                state.last_error = None;
                focus_volume_results_panel(dock_state);
                if trigger_ok {
                    window_open = false;
                }
            }
            Err(err) => {
                state.last_error = Some(err.to_string());
            }
        }
    } else if trigger_cancel {
        window_open = false;
    }

    state.volume.setup_dialog_open = window_open;

    // Render V4 sub-dialogs alongside the main setup window.
    show_populate_benches_dialog(ctx, state);
    show_load_form_spec_dialog(ctx, state);
    show_save_form_spec_dialog(ctx, state);
}

fn focus_volume_results_panel(dock_state: &mut DockState<PanelTab>) {
    if let Some(loc) = dock_state.find_tab(&PanelTab::VolumeSr) {
        let _ = dock_state.set_active_tab(loc);
    } else {
        dock_state.push_to_focused_leaf(PanelTab::VolumeSr);
    }
}

fn show_setup_tab(ui: &mut egui::Ui, state: &mut AppState, surf_options: &[(String, String)]) {
    if !state.volume.spec_missing_layer_warnings.is_empty() {
        let amber = Color32::from_rgb(242, 185, 65);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.colored_label(
                amber,
                RichText::new("Warning: Some layers from the loaded specification were not found:")
                    .strong(),
            );
            for w in &state.volume.spec_missing_layer_warnings {
                ui.colored_label(amber, format!("  - {w}"));
            }
        });
        ui.add_space(6.0);
    }

    match state.volume.active_tab {
        VolumeCalcTab::CutFill | VolumeCalcTab::PlanReview => {
            show_cut_fill_setup(ui, state, surf_options);
        }
        VolumeCalcTab::MultiSeamSr => {
            show_multi_seam_setup(ui, state, surf_options);
        }
        VolumeCalcTab::Overdig => {
            show_overdig_setup(ui, state, surf_options);
        }
    }
}

fn show_cut_fill_setup(ui: &mut egui::Ui, state: &mut AppState, surf_options: &[(String, String)]) {
    Grid::new("vol_dialog_cut_fill_inputs")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Top Surface:");
            option_combo(
                ui,
                "vol_dlg_cf_top_combo",
                &mut state.volume.cut_fill_top_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Bottom Surface:");
            option_combo(
                ui,
                "vol_dlg_cf_bot_combo",
                &mut state.volume.cut_fill_bottom_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();
        });

    show_boundary_calc_section(ui, state, VolumeCalcTab::CutFill);
}

fn show_multi_seam_setup(
    ui: &mut egui::Ui,
    state: &mut AppState,
    surf_options: &[(String, String)],
) {
    Grid::new("vol_dialog_sr_inputs")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Topo Surface:");
            option_combo(
                ui,
                "vol_dlg_sr_topo_combo",
                &mut state.volume.sr_topo_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Pit Base Surface:");
            option_combo(
                ui,
                "vol_dlg_sr_base_combo",
                &mut state.volume.sr_pit_base_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();
        });

    show_boundary_calc_section(ui, state, VolumeCalcTab::MultiSeamSr);

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.strong("Coal Seams (Top -> Bottom):");
        if ui.small_button("+ Add Seam").clicked() {
            state.add_sr_seam_row();
        }
    });

    let mut remove_idx: Option<usize> = None;
    let mut move_up_idx: Option<usize> = None;
    let mut move_down_idx: Option<usize> = None;
    let seam_len = state.volume.sr_seams.len();

    for (idx, row) in state.volume.sr_seams.iter_mut().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("#{}:", idx + 1));
                ui.add(egui::TextEdit::singleline(&mut row.name).desired_width(110.0));
                if idx > 0 && ui.small_button("^").clicked() {
                    move_up_idx = Some(idx);
                }
                if idx + 1 < seam_len && ui.small_button("v").clicked() {
                    move_down_idx = Some(idx);
                }
                if ui.small_button("x").clicked() {
                    remove_idx = Some(idx);
                }
            });

            Grid::new(format!("vol_dlg_sr_seam_grid_{idx}"))
                .num_columns(2)
                .spacing([6.0, 4.0])
                .show(ui, |ui| {
                    ui.label("Roof:");
                    option_combo(
                        ui,
                        &format!("vol_dlg_sr_roof_{idx}"),
                        &mut row.roof_layer_id,
                        surf_options,
                        "(Select)",
                    );
                    ui.end_row();

                    ui.label("Floor:");
                    option_combo(
                        ui,
                        &format!("vol_dlg_sr_floor_{idx}"),
                        &mut row.floor_layer_id,
                        surf_options,
                        "(Select)",
                    );
                    ui.end_row();
                });

            ui.horizontal_wrapped(|ui| {
                ui.label("SG:");
                ui.add(
                    egui::DragValue::new(&mut row.sg)
                        .speed(0.01)
                        .range(0.1..=5.0)
                        .suffix(" t/m3"),
                );
                ui.label("Rec:");
                ui.add(
                    egui::DragValue::new(&mut row.recovery)
                        .speed(0.01)
                        .range(0.01..=1.0),
                );
                ui.label("CoT:");
                let mut cot_disp = state.project_settings.units.length_from_m(row.cot_m);
                let lu = state.project_settings.units.length.symbol();
                if ui
                    .add(
                        egui::DragValue::new(&mut cot_disp)
                            .speed(0.05)
                            .range(0.0..=500.0)
                            .suffix(format!(" {lu}")),
                    )
                    .changed()
                {
                    row.cot_m = state.project_settings.units.length_to_m(cot_disp).max(0.0);
                }
            });
        });
    }

    if let Some(i) = move_up_idx {
        state.volume.sr_seams.swap(i - 1, i);
    }
    if let Some(i) = move_down_idx {
        state.volume.sr_seams.swap(i, i + 1);
    }
    if let Some(i) = remove_idx {
        if i < state.volume.sr_seams.len() {
            state.volume.sr_seams.remove(i);
        }
    }
}

fn show_overdig_setup(ui: &mut egui::Ui, state: &mut AppState, surf_options: &[(String, String)]) {
    Grid::new("vol_dialog_overdig_inputs")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Actual Surface:");
            option_combo(
                ui,
                "vol_dlg_od_actual_combo",
                &mut state.volume.overdig_actual_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Design Surface:");
            option_combo(
                ui,
                "vol_dlg_od_design_combo",
                &mut state.volume.overdig_design_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Tolerance (+/-tau):");
            let mut tol_disp = state
                .project_settings
                .units
                .length_from_m(state.volume.overdig_tolerance_m);
            let lu = state.project_settings.units.length.symbol();
            if ui
                .add(
                    egui::DragValue::new(&mut tol_disp)
                        .speed(0.01)
                        .range(0.0..=200.0)
                        .suffix(format!(" {lu}")),
                )
                .changed()
            {
                state.volume.overdig_tolerance_m =
                    state.project_settings.units.length_to_m(tol_disp).max(0.0);
            }
            ui.end_row();
        });

    show_boundary_calc_section(ui, state, VolumeCalcTab::Overdig);
}

fn show_options_tab(ui: &mut egui::Ui, state: &mut AppState) {
    if state.volume.active_tab == VolumeCalcTab::Overdig {
        ui.add_space(6.0);
        ui.label(
            RichText::new("Elevation breakdown is not enabled for Overdig/Underdig in this phase.")
                .weak(),
        );
        return;
    }

    ui.checkbox(
        &mut state.volume.elevation_breakdown_enabled,
        "Break down by Elevation",
    );
    ui.add_space(4.0);

    // Toolbar above the elevation slice table
    let has_rows = !state.volume.elevation_slices.is_empty();
    let can_sort = state.volume.elevation_slices.len() > 1;
    let mut open_populate = false;
    let mut open_copy_benches = false;
    ui.horizontal_wrapped(|ui| {
        if ui
            .button("Populate...")
            .on_hover_text("Generate contiguous elevation benches automatically")
            .clicked()
        {
            open_populate = true;
        }
        if ui
            .button("Copy Benches from Spec...")
            .on_hover_text("Import only elevation benches from another .hvxspec file")
            .clicked()
        {
            open_copy_benches = true;
        }
        if ui
            .add_enabled(has_rows, egui::Button::new("Clear"))
            .on_hover_text("Remove all elevation slices")
            .clicked()
        {
            state.volume.elevation_slices.clear();
        }
        if ui
            .add_enabled(can_sort, egui::Button::new("Sort (Top->Bottom)"))
            .on_hover_text("Sort slices descending by Maximum Elevation")
            .clicked()
        {
            state.volume.elevation_slices.sort_by(|a, b| {
                b.max_z
                    .total_cmp(&a.max_z)
                    .then_with(|| b.min_z.total_cmp(&a.min_z))
            });
        }
    });
    if open_populate {
        state.volume.populate_dialog.preset = state.volume.populate_preset.clone();
        state.volume.populate_dialog.open = true;
    }
    if open_copy_benches {
        open_load_spec_dialog(state, SpecLoadDialogMode::CopyBenches);
    }
    ui.add_space(4.0);

    let units = state.project_settings.units.sanitized();
    let lu = units.length.symbol();
    let mut remove_idx: Option<usize> = None;

    egui::Frame::group(ui.style()).show(ui, |ui| {
        if state.volume.elevation_slices.is_empty() {
            ui.small(
                RichText::new(
                    "No elevation slices configured. Click '+' below to add a bench interval.",
                )
                .weak(),
            );
        } else {
            Grid::new("vol_dialog_elev_slices_grid")
                .num_columns(5)
                .striped(true)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.strong("#");
                    ui.strong("Label");
                    ui.strong(format!("Minimum Elevation ({lu})"));
                    ui.strong(format!("Maximum Elevation ({lu})"));
                    ui.label("");
                    ui.end_row();

                    for (idx, slice) in state.volume.elevation_slices.iter_mut().enumerate() {
                        ui.monospace(format!("{}", idx + 1));
                        // Use min_size so egui::Grid expands the Label column to fit >= 10 chars.
                        let label_width = 130.0;
                        ui.add(
                            egui::TextEdit::singleline(&mut slice.label)
                                .desired_width(label_width)
                                .min_size(egui::vec2(label_width, 0.0))
                                .hint_text("e.g. P120"),
                        );

                        let mut min_disp = units.length_from_m(slice.min_z);
                        if ui
                            .add(
                                egui::DragValue::new(&mut min_disp)
                                    .speed(0.5)
                                    .max_decimals(3),
                            )
                            .changed()
                        {
                            slice.min_z = units.length_to_m(min_disp);
                        }

                        let mut max_disp = units.length_from_m(slice.max_z);
                        if ui
                            .add(
                                egui::DragValue::new(&mut max_disp)
                                    .speed(0.5)
                                    .max_decimals(3),
                            )
                            .changed()
                        {
                            slice.max_z = units.length_to_m(max_disp);
                        }

                        if ui.small_button("x").on_hover_text("Delete row").clicked() {
                            remove_idx = Some(idx);
                        }
                        ui.end_row();
                    }
                });
        }

        ui.add_space(4.0);
        if ui
            .small_button("+")
            .on_hover_text("Append a manual elevation slice row")
            .clicked()
        {
            let next_num = state.volume.elevation_slices.len() + 1;
            let (min_z, max_z) = match state.volume.elevation_slices.last() {
                Some(prev) if prev.min_z.is_finite() => (prev.min_z - 10.0, prev.min_z),
                _ => (0.0, 10.0),
            };
            state.volume.elevation_slices.push(ElevationSlice {
                label: format!("B{next_num}"),
                min_z,
                max_z,
            });
        }
    });

    if let Some(i) = remove_idx {
        if i < state.volume.elevation_slices.len() {
            state.volume.elevation_slices.remove(i);
        }
    }

    // Compact validation status below table
    if state.volume.elevation_breakdown_enabled || !state.volume.elevation_slices.is_empty() {
        ui.add_space(4.0);
        let validation_err = if state.volume.elevation_breakdown_enabled {
            state
                .validate_volume_elevation_slices()
                .err()
                .map(|e| e.to_string())
        } else {
            let empty_label_err = state
                .volume
                .elevation_slices
                .iter()
                .enumerate()
                .find(|(_, s)| s.label.trim().is_empty())
                .map(|(i, _)| format!("elevation slice #{} has an empty label", i + 1));
            empty_label_err.or_else(|| {
                havex_geom::validate_elevation_slices(&state.volume.elevation_slices)
                    .err()
                    .map(|e| e.to_string())
            })
        };
        if let Some(err) = validation_err {
            ui.colored_label(
                Color32::from_rgb(245, 105, 105),
                format!("Validation error: {err}"),
            );
        } else {
            let warnings = check_elevation_slices_warnings(&state.volume.elevation_slices);
            if !warnings.is_empty() {
                let amber = Color32::from_rgb(242, 185, 65);
                for w in warnings {
                    ui.colored_label(amber, format!("Warning: {w}"));
                }
            }
        }
    }
}
