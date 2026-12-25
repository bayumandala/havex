//! Sub-dialogs for Volume & SR configuration (Slice V4):
//! - `Populate Elevation Benches` generator with live preview (`Replace Table` / `Append to Table`)
//! - `Load Form Specification` / `Copy Benches from Specification` (`Name` + collapsible `Advanced` + `Browse...`)
//! - `Save Form Specification` (`Name` + existing dropdown + in-memory `rfd::FileDialog` fallback)

use crate::state::{AppState, SpecLoadDialogMode, VolumeCalcTab};
use egui::{Color32, Grid, RichText};
use havex_domain::{
    populate_elevation_slices, BenchDirection, BenchNameReference, SPEC_FORM_MULTI_SEAM_SR,
    SPEC_FORM_OVERDIG, SPEC_FORM_VOLUME_CUT_FILL, SPEC_SUBCATEGORY_CALCULATE,
};
use havex_io::{
    list_form_specs, list_spec_forms, list_spec_subcategories, load_form_spec_from_path,
    load_form_spec_from_project, PROJECT_SPECS_DIR,
};

/// Open the `Load Form Specification` dialog initialized to the active form (or `CopyBenches` mode).
pub fn open_load_spec_dialog(state: &mut AppState, mode: SpecLoadDialogMode) {
    let default_form = match mode {
        SpecLoadDialogMode::LoadFull => state.volume.active_tab.spec_form_id().to_string(),
        SpecLoadDialogMode::CopyBenches => state.volume.active_tab.spec_form_id().to_string(),
    };
    let dlg = &mut state.volume.spec_load_dialog;
    dlg.open = true;
    dlg.mode = mode;
    dlg.selected_subcategory = SPEC_SUBCATEGORY_CALCULATE.to_string();
    dlg.selected_form = default_form;
    dlg.selected_name.clear();
    dlg.advanced_open = false;
    dlg.external_path = None;
    dlg.error = None;
    dlg.mismatched_envelope_for_benches = None;

    // Pre-select the first available spec name if any exist in the project directory.
    if let Some(ref root) = state.project_dir {
        if let Ok(names) = list_form_specs(root, &dlg.selected_subcategory, &dlg.selected_form) {
            if let Some(first) = names.first() {
                dlg.selected_name = first.clone();
            }
        }
    }
}

/// Open the `Save Form Specification` dialog pre-filled with the active spec name (if any).
pub fn open_save_spec_dialog(state: &mut AppState) {
    let initial_name = state.volume.active_spec_name.clone().unwrap_or_default();
    let dlg = &mut state.volume.spec_save_dialog;
    dlg.open = true;
    dlg.name = initial_name;
    dlg.error = None;
}

/// Render the non-modal `Populate Elevation Benches` sub-dialog.
pub fn show_populate_benches_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.volume.populate_dialog.open {
        return;
    }

    let units = state.project_settings.units.sanitized();
    let lu = units.length.symbol();
    let mut window_open = state.volume.populate_dialog.open;
    let mut action_replace = false;
    let mut action_append = false;
    let mut action_cancel = false;

    let (window, _just_opened) = crate::theme::centered_dialog_window(
        ctx,
        egui::Id::unique("volume_populate_benches_dialog"),
        "Populate Elevation Benches",
        &mut window_open,
    );
    window
        .default_width(430.0)
        .min_width(360.0)
        .resizable(true)
        .show(ctx, |ui| {
            let preset = &mut state.volume.populate_dialog.preset;

            Grid::new("vol_populate_inputs_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label(format!("Start Elevation ({lu}):"));
                    let mut start_disp = units.length_from_m(preset.start_elevation);
                    if ui
                        .add(
                            egui::DragValue::new(&mut start_disp)
                                .speed(1.0)
                                .max_decimals(3),
                        )
                        .changed()
                    {
                        preset.start_elevation = units.length_to_m(start_disp);
                    }
                    ui.end_row();

                    ui.label(format!("End Elevation ({lu}):"));
                    let mut end_disp = units.length_from_m(preset.end_elevation);
                    if ui
                        .add(
                            egui::DragValue::new(&mut end_disp)
                                .speed(1.0)
                                .max_decimals(3),
                        )
                        .changed()
                    {
                        preset.end_elevation = units.length_to_m(end_disp);
                    }
                    ui.end_row();

                    ui.label(format!("Bench Height ({lu}):"));
                    let mut height_disp = units.length_from_m(preset.bench_height);
                    if ui
                        .add(
                            egui::DragValue::new(&mut height_disp)
                                .speed(0.5)
                                .range(0.0..=10_000.0)
                                .max_decimals(3),
                        )
                        .changed()
                    {
                        preset.bench_height = units.length_to_m(height_disp);
                    }
                    ui.end_row();

                    ui.label("Direction:");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut preset.direction, BenchDirection::Down, "Down");
                        ui.radio_value(&mut preset.direction, BenchDirection::Up, "Up");
                    });
                    ui.end_row();

                    ui.label("Name Reference:");
                    ui.horizontal(|ui| {
                        ui.radio_value(
                            &mut preset.name_reference,
                            BenchNameReference::Top,
                            "Top Elevation",
                        );
                        ui.radio_value(
                            &mut preset.name_reference,
                            BenchNameReference::Bottom,
                            "Bottom Elevation",
                        );
                    });
                    ui.end_row();

                    ui.label("Positive Prefix:");
                    ui.add(
                        egui::TextEdit::singleline(&mut preset.positive_prefix)
                            .desired_width(120.0)
                            .min_size(egui::vec2(120.0, 0.0))
                            .hint_text("e.g. P"),
                    );
                    ui.end_row();

                    ui.label("Negative Prefix:");
                    ui.add(
                        egui::TextEdit::singleline(&mut preset.negative_prefix)
                            .desired_width(120.0)
                            .min_size(egui::vec2(120.0, 0.0))
                            .hint_text("e.g. M or -"),
                    );
                    ui.end_row();

                    ui.label("Zero Padding:");
                    ui.add(egui::DragValue::new(&mut preset.zero_padding).range(0..=6));
                    ui.end_row();
                });

            ui.add_space(6.0);
            ui.separator();
            ui.strong("Live Preview");

            let preview = populate_elevation_slices(&state.volume.populate_dialog.preset);
            let is_valid = preview.is_ok();

            egui::Frame::group(ui.style()).show(ui, |ui| match &preview {
                Ok(slices) => {
                    ui.small(
                        RichText::new(format!("Total benches: {}", slices.len()))
                            .color(Color32::from_rgb(130, 195, 255)),
                    );
                    if slices.len() <= 5 {
                        for s in slices {
                            ui.monospace(format!(
                                "{}  [{} .. {}]",
                                s.label,
                                units.format_length(s.min_z),
                                units.format_length(s.max_z)
                            ));
                        }
                    } else {
                        for s in slices.iter().take(3) {
                            ui.monospace(format!(
                                "{}  [{} .. {}]",
                                s.label,
                                units.format_length(s.min_z),
                                units.format_length(s.max_z)
                            ));
                        }
                        ui.monospace("...");
                        for s in slices.iter().skip(slices.len().saturating_sub(2)) {
                            ui.monospace(format!(
                                "{}  [{} .. {}]",
                                s.label,
                                units.format_length(s.min_z),
                                units.format_length(s.max_z)
                            ));
                        }
                    }
                }
                Err(err) => {
                    ui.colored_label(Color32::from_rgb(245, 105, 105), format!("Error: {err}"));
                }
            });

            ui.add_space(6.0);
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Cancel").clicked() {
                    action_cancel = true;
                }
                if ui
                    .add_enabled(is_valid, egui::Button::new("Append to Table"))
                    .clicked()
                {
                    action_append = true;
                }
                if ui
                    .add_enabled(is_valid, egui::Button::new("Replace Table"))
                    .clicked()
                {
                    action_replace = true;
                }
            });
        });

    if action_replace || action_append {
        let preset = state.volume.populate_dialog.preset.clone();
        if let Ok(slices) = populate_elevation_slices(&preset) {
            if action_replace {
                state.volume.elevation_slices = slices;
            } else {
                state.volume.elevation_slices.extend(slices);
            }
            if !state.volume.elevation_slices.is_empty() {
                state.volume.elevation_breakdown_enabled = true;
            }
            state.volume.populate_preset = preset;
            window_open = false;
        }
    } else if action_cancel {
        window_open = false;
    }

    state.volume.populate_dialog.open = window_open;
}

/// Render the non-modal `Load Form Specification` / `Copy Benches from Specification` sub-dialog.
pub fn show_load_form_spec_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.volume.spec_load_dialog.open {
        return;
    }

    let mode = state.volume.spec_load_dialog.mode;
    let title = match mode {
        SpecLoadDialogMode::LoadFull => "Load Form Specification",
        SpecLoadDialogMode::CopyBenches => "Copy Benches from Specification",
    };

    let mut window_open = state.volume.spec_load_dialog.open;
    let mut trigger_ok = false;
    let mut trigger_cancel = false;
    let mut trigger_browse = false;
    let mut trigger_copy_benches_only = false;

    let project_root = state.project_dir.clone();
    let cur_sub = state.volume.spec_load_dialog.selected_subcategory.clone();
    let cur_form = state.volume.spec_load_dialog.selected_form.clone();

    let mut subcategories = project_root
        .as_deref()
        .and_then(|r| list_spec_subcategories(r).ok())
        .unwrap_or_default();
    if !subcategories
        .iter()
        .any(|s| s == SPEC_SUBCATEGORY_CALCULATE)
    {
        subcategories.push(SPEC_SUBCATEGORY_CALCULATE.to_string());
    }
    if !cur_sub.is_empty() && !subcategories.iter().any(|s| s == &cur_sub) {
        subcategories.push(cur_sub.clone());
    }
    subcategories.sort();

    let mut forms = project_root
        .as_deref()
        .and_then(|r| list_spec_forms(r, &cur_sub).ok())
        .unwrap_or_default();
    for std_form in [
        SPEC_FORM_VOLUME_CUT_FILL,
        SPEC_FORM_MULTI_SEAM_SR,
        SPEC_FORM_OVERDIG,
    ] {
        if !forms.iter().any(|f| f == std_form) {
            forms.push(std_form.to_string());
        }
    }
    if !cur_form.is_empty() && !forms.iter().any(|f| f == &cur_form) {
        forms.push(cur_form.clone());
    }
    forms.sort();

    let spec_names = project_root
        .as_deref()
        .and_then(|r| list_form_specs(r, &cur_sub, &cur_form).ok())
        .unwrap_or_default();

    // Ensure selected_name stays valid if project spec list changed.
    if state.volume.spec_load_dialog.external_path.is_none()
        && !spec_names.is_empty()
        && !spec_names
            .iter()
            .any(|n| n == &state.volume.spec_load_dialog.selected_name)
    {
        if let Some(first) = spec_names.first() {
            state.volume.spec_load_dialog.selected_name = first.clone();
        }
    }

    let (window, _just_opened) = crate::theme::centered_dialog_window(
        ctx,
        egui::Id::unique("volume_load_form_spec_dialog"),
        title,
        &mut window_open,
    );
    window
        .default_width(440.0)
        .min_width(360.0)
        .resizable(true)
        .show(ctx, |ui| {
            let dlg = &mut state.volume.spec_load_dialog;

            Grid::new("vol_spec_load_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Name:");
                    if let Some(ext_label) = dlg.external_path.as_ref().map(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("external.hvxspec")
                            .to_string()
                    }) {
                        ui.horizontal(|ui| {
                            ui.monospace(ext_label);
                            if ui
                                .small_button("x")
                                .on_hover_text("Clear external file")
                                .clicked()
                            {
                                dlg.external_path = None;
                            }
                        });
                    } else {
                        let selected_text = if dlg.selected_name.is_empty() {
                            if spec_names.is_empty() {
                                "(No specs found)"
                            } else {
                                "(Select)"
                            }
                        } else {
                            dlg.selected_name.as_str()
                        };
                        egui::ComboBox::from_id_salt("vol_spec_load_name_combo")
                            .selected_text(selected_text)
                            .width(240.0)
                            .show_ui(ui, |ui| {
                                for n in &spec_names {
                                    ui.selectable_value(&mut dlg.selected_name, n.clone(), n);
                                }
                            });
                    }
                    ui.end_row();
                });

            ui.add_space(4.0);
            let adv_resp = egui::CollapsingHeader::new("Advanced")
                .id_salt("vol_spec_load_advanced")
                .default_open(dlg.advanced_open)
                .show(ui, |ui| {
                    Grid::new("vol_spec_load_adv_grid")
                        .num_columns(2)
                        .spacing([10.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Subcategory:");
                            let prev_sub = dlg.selected_subcategory.clone();
                            egui::ComboBox::from_id_salt("vol_spec_load_sub_combo")
                                .selected_text(&dlg.selected_subcategory)
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for s in &subcategories {
                                        ui.selectable_value(
                                            &mut dlg.selected_subcategory,
                                            s.clone(),
                                            s,
                                        );
                                    }
                                });
                            if dlg.selected_subcategory != prev_sub {
                                dlg.external_path = None;
                                dlg.selected_name.clear();
                                dlg.error = None;
                                dlg.mismatched_envelope_for_benches = None;
                            }
                            ui.end_row();

                            ui.label("Form:");
                            let prev_form = dlg.selected_form.clone();
                            egui::ComboBox::from_id_salt("vol_spec_load_form_combo")
                                .selected_text(&dlg.selected_form)
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for f in &forms {
                                        ui.selectable_value(&mut dlg.selected_form, f.clone(), f);
                                    }
                                });
                            if dlg.selected_form != prev_form {
                                dlg.external_path = None;
                                dlg.selected_name.clear();
                                dlg.error = None;
                                dlg.mismatched_envelope_for_benches = None;
                            }
                            ui.end_row();
                        });

                    ui.add_space(4.0);
                    if ui
                        .button("Browse...")
                        .on_hover_text("Load a .hvxspec file from another folder or project")
                        .clicked()
                    {
                        trigger_browse = true;
                    }
                });
            dlg.advanced_open = adv_resp.body_returned.is_some();

            if let Some(ref err) = dlg.error {
                ui.add_space(6.0);
                ui.colored_label(Color32::from_rgb(245, 105, 105), err);
            }

            if dlg.mismatched_envelope_for_benches.is_some() {
                ui.add_space(4.0);
                if ui
                    .button("Copy Benches Only")
                    .on_hover_text(
                        "Import only the elevation slices from this specification without replacing active surfaces",
                    )
                    .clicked()
                {
                    trigger_copy_benches_only = true;
                }
            }

            ui.add_space(6.0);
            ui.separator();
            let can_ok = dlg.external_path.is_some()
                || (project_root.is_some() && !dlg.selected_name.trim().is_empty());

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
        let mut fd = rfd::FileDialog::new()
            .set_title("Browse Form Specification (.hvxspec)")
            .add_filter("Havex Form Spec", &["hvxspec"]);
        if let Some(ref root) = state.project_dir {
            let specs_dir = root.join(PROJECT_SPECS_DIR);
            if specs_dir.is_dir() {
                fd = fd.set_directory(specs_dir);
            } else {
                fd = fd.set_directory(root);
            }
        }
        if let Some(path) = fd.pick_file() {
            state.volume.spec_load_dialog.external_path = Some(path);
            state.volume.spec_load_dialog.error = None;
            state
                .volume
                .spec_load_dialog
                .mismatched_envelope_for_benches = None;
        }
    } else if trigger_copy_benches_only {
        if let Some(env) = state
            .volume
            .spec_load_dialog
            .mismatched_envelope_for_benches
            .take()
        {
            match state.copy_benches_from_spec(&env) {
                Ok(_) => {
                    state.volume.spec_load_dialog.error = None;
                    window_open = false;
                }
                Err(err) => {
                    state.volume.spec_load_dialog.error = Some(err);
                }
            }
        }
    } else if trigger_ok {
        let load_res = if let Some(ext_path) = state.volume.spec_load_dialog.external_path.clone() {
            load_form_spec_from_path(&ext_path).map(|env| (env, Some(ext_path)))
        } else if let Some(root) = state.project_dir.clone() {
            let sub = state.volume.spec_load_dialog.selected_subcategory.clone();
            let frm = state.volume.spec_load_dialog.selected_form.clone();
            let name = state.volume.spec_load_dialog.selected_name.clone();
            load_form_spec_from_project(&root, &sub, &frm, &name).map(|env| {
                let path = root
                    .join(PROJECT_SPECS_DIR)
                    .join(&sub)
                    .join(&frm)
                    .join(format!("{name}.hvxspec"));
                (env, Some(path))
            })
        } else {
            Err(havex_io::IoError::InvalidConfig(
                "No project folder open; use Advanced > Browse... to pick a .hvxspec file."
                    .to_string(),
            ))
        };

        match load_res {
            Ok((env, path)) => match mode {
                SpecLoadDialogMode::CopyBenches => match state.copy_benches_from_spec(&env) {
                    Ok(_) => {
                        state.volume.spec_load_dialog.error = None;
                        state
                            .volume
                            .spec_load_dialog
                            .mismatched_envelope_for_benches = None;
                        window_open = false;
                    }
                    Err(err) => {
                        state.volume.spec_load_dialog.error = Some(err);
                    }
                },
                SpecLoadDialogMode::LoadFull => match state.apply_form_spec(env.clone(), path) {
                    Ok(()) => {
                        state.volume.spec_load_dialog.error = None;
                        state
                            .volume
                            .spec_load_dialog
                            .mismatched_envelope_for_benches = None;
                        window_open = false;
                    }
                    Err(err) => {
                        let can_copy_benches = state.volume.active_tab != VolumeCalcTab::Overdig
                            && env
                                .payload
                                .elevation_slices()
                                .is_some_and(|slices| !slices.is_empty());
                        state.volume.spec_load_dialog.error = Some(err);
                        state
                            .volume
                            .spec_load_dialog
                            .mismatched_envelope_for_benches = can_copy_benches.then_some(env);
                    }
                },
            },
            Err(err) => {
                state.volume.spec_load_dialog.error = Some(err.to_string());
                state
                    .volume
                    .spec_load_dialog
                    .mismatched_envelope_for_benches = None;
            }
        }
    } else if trigger_cancel {
        window_open = false;
    }

    state.volume.spec_load_dialog.open = window_open;
}

/// Render the non-modal `Save Form Specification` sub-dialog.
pub fn show_save_form_spec_dialog(ctx: &egui::Context, state: &mut AppState) {
    if !state.volume.spec_save_dialog.open {
        return;
    }

    let mut window_open = state.volume.spec_save_dialog.open;
    let mut trigger_save = false;
    let mut trigger_cancel = false;

    let active_form = state.volume.active_tab.spec_form_id();
    let existing_names = state
        .project_dir
        .as_deref()
        .and_then(|r| list_form_specs(r, SPEC_SUBCATEGORY_CALCULATE, active_form).ok())
        .unwrap_or_default();
    let in_memory_mode = state.project_dir.is_none();

    let (window, _just_opened) = crate::theme::centered_dialog_window(
        ctx,
        egui::Id::unique("volume_save_form_spec_dialog"),
        "Save Form Specification",
        &mut window_open,
    );
    window
        .default_width(420.0)
        .min_width(340.0)
        .resizable(true)
        .show(ctx, |ui| {
            let dlg = &mut state.volume.spec_save_dialog;

            Grid::new("vol_spec_save_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut dlg.name)
                            .desired_width(240.0)
                            .min_size(egui::vec2(240.0, 0.0))
                            .hint_text("e.g. pit8_monthly"),
                    );
                    ui.end_row();

                    if !existing_names.is_empty() {
                        ui.label("Existing:");
                        egui::ComboBox::from_id_salt("vol_spec_save_existing_combo")
                            .selected_text("(Pick existing to overwrite)")
                            .width(240.0)
                            .show_ui(ui, |ui| {
                                for n in &existing_names {
                                    if ui.selectable_label(dlg.name == *n, n).clicked() {
                                        dlg.name = n.clone();
                                    }
                                }
                            });
                        ui.end_row();
                    }
                });

            if in_memory_mode {
                ui.add_space(4.0);
                ui.small(
                    RichText::new(
                        "Project is not saved on disk. Clicking Save will open a file dialog to save as *.hvxspec.",
                    )
                    .weak(),
                );
            }

            if let Some(ref err) = dlg.error {
                ui.add_space(4.0);
                ui.colored_label(Color32::from_rgb(245, 105, 105), err);
            }

            ui.add_space(6.0);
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
        let name = state.volume.spec_save_dialog.name.trim().to_string();
        if state.project_dir.is_some() {
            match state.save_active_form_spec_to_project(&name) {
                Ok(_) => {
                    state.volume.spec_save_dialog.error = None;
                    window_open = false;
                }
                Err(err) => {
                    state.volume.spec_save_dialog.error = Some(err);
                }
            }
        } else {
            let default_file = if name.ends_with(".hvxspec") {
                name.clone()
            } else {
                format!("{name}.hvxspec")
            };
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Save Form Specification (.hvxspec)")
                .set_file_name(&default_file)
                .add_filter("Havex Form Spec", &["hvxspec"])
                .save_file()
            {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&name)
                    .to_string();
                match state.save_active_form_spec_to_path(&path, &stem) {
                    Ok(()) => {
                        state.volume.spec_save_dialog.error = None;
                        window_open = false;
                    }
                    Err(err) => {
                        state.volume.spec_save_dialog.error = Some(err);
                    }
                }
            }
        }
    } else if trigger_cancel {
        window_open = false;
    }

    state.volume.spec_save_dialog.open = window_open;
}
