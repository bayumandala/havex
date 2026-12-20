use crate::state::{AppState, ProjectSettingsTab};
use egui::{Color32, RichText};
use havex_domain::{
    AreaUnit, AxisLabelConvention, CrsInfo, CsvDelimiter, DefaultContourDxfMode,
    DefaultSectionDxfMode, LengthUnit, MassUnit, ProjectSettings, SlopeFormat, UnitSettings,
    VolumeUnit, COMMON_UTM_PRESETS,
};

struct SettingsSubmit {
    name: String,
    crs: CrsInfo,
    origin: Option<[f64; 3]>,
    settings: ProjectSettings,
    apply_defaults: bool,
}

/// Render the `File → Project Settings...` modal dialog (4 tabs: Project Info, Units, Mining Defaults, Export).
pub fn show_project_settings_modal(ctx: &egui::Context, state: &mut AppState) {
    let mut submit: Option<SettingsSubmit> = None;
    let mut close_modal = false;

    if let Some(dialog) = state.project_settings_dialog.as_mut() {
        let mut open = true;
        egui::Window::new("Project Settings")
            .id(egui::Id::unique("havex_project_settings_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .min_width(460.0)
            .show(ctx, |ui| {
                // Tab bar
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::ProjectInfo,
                        "Project Info & CRS",
                    );
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::Units,
                        "Units & Format",
                    );
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::MiningDefaults,
                        "Mining Defaults",
                    );
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::Export,
                        "Export",
                    );
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| match dialog.active_tab {
                        ProjectSettingsTab::ProjectInfo => show_project_info_tab(ui, dialog),
                        ProjectSettingsTab::Units => show_units_tab(ui, dialog),
                        ProjectSettingsTab::MiningDefaults => show_mining_defaults_tab(ui, dialog),
                        ProjectSettingsTab::Export => show_export_tab(ui, dialog),
                    });

                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close_modal = true;
                }

                if let Some(ref err) = dialog.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(Color32::from_rgb(245, 110, 110)));
                }

                ui.separator();
                ui.horizontal(|ui| {
                    ui.small("Settings are saved in project.json when saving the .havex project.");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                        if ui.button("Apply & Save").clicked() {
                            let epsg_trimmed = dialog.draft_epsg_text.trim();
                            let parsed_epsg = if epsg_trimmed.is_empty() {
                                Ok(None)
                            } else {
                                epsg_trimmed.parse::<u32>().map(Some).map_err(|_| {
                                    "EPSG code must be a positive integer (e.g. 32750)".to_string()
                                })
                            };

                            match parsed_epsg {
                                Ok(epsg) => {
                                    let mut crs = dialog.draft_crs.clone();
                                    crs.epsg = epsg;
                                    let origin = if dialog.draft_settings.info.lock_project_origin
                                        || dialog.draft_has_origin
                                    {
                                        Some(dialog.draft_origin)
                                    } else {
                                        None
                                    };
                                    submit = Some(SettingsSubmit {
                                        name: dialog.draft_name.clone(),
                                        crs,
                                        origin,
                                        settings: dialog.draft_settings.clone(),
                                        apply_defaults: dialog.apply_defaults_to_current,
                                    });
                                }
                                Err(msg) => {
                                    dialog.error = Some(msg);
                                }
                            }
                        }
                    });
                });
            });

        if !open {
            close_modal = true;
        }
    }

    if let Some(sub) = submit {
        match state.apply_project_settings(
            sub.name,
            sub.crs,
            sub.origin,
            sub.settings,
            sub.apply_defaults,
        ) {
            Ok(()) => {
                state.project_settings_dialog = None;
            }
            Err(err) => {
                if let Some(dialog) = state.project_settings_dialog.as_mut() {
                    dialog.error = Some(err.to_string());
                }
            }
        }
    } else if close_modal {
        state.project_settings_dialog = None;
    }
}

fn show_project_info_tab(ui: &mut egui::Ui, dialog: &mut crate::state::ProjectSettingsDialogState) {
    egui::Grid::new("proj_settings_info_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Project Name:");
            ui.add(egui::TextEdit::singleline(&mut dialog.draft_name).desired_width(300.0));
            ui.end_row();

            ui.label("Site / Pit:");
            ui.add(
                egui::TextEdit::singleline(&mut dialog.draft_settings.info.site_name)
                    .hint_text("Optional site or pit name")
                    .desired_width(300.0),
            );
            ui.end_row();

            ui.label("Description:");
            ui.add(
                egui::TextEdit::multiline(&mut dialog.draft_settings.info.description)
                    .desired_rows(2)
                    .desired_width(300.0),
            );
            ui.end_row();
        });

    ui.add_space(8.0);
    ui.strong("Coordinate Reference System (CRS)");
    ui.small("1 project = 1 UTM zone (metadata only, no automatic reprojection).");
    ui.add_space(4.0);

    egui::Grid::new("proj_settings_crs_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("UTM Preset:");
            let selected_preset = dialog
                .draft_crs
                .epsg
                .and_then(|e| COMMON_UTM_PRESETS.iter().find(|&&(code, _)| code == e))
                .map(|(code, name)| format!("EPSG:{code} — {name}"))
                .unwrap_or_else(|| "Custom / Unspecified".to_string());

            egui::ComboBox::from_id_salt("proj_settings_utm_preset")
                .width(300.0)
                .selected_text(selected_preset)
                .show_ui(ui, |ui| {
                    for &(code, name) in COMMON_UTM_PRESETS {
                        let label = format!("EPSG:{code} — {name}");
                        let active = dialog.draft_crs.epsg == Some(code);
                        if ui.selectable_label(active, label).clicked() {
                            dialog.draft_crs.epsg = Some(code);
                            dialog.draft_crs.name = name.to_string();
                            dialog.draft_epsg_text = code.to_string();
                        }
                    }
                });
            ui.end_row();

            ui.label("EPSG Code:");
            ui.add(
                egui::TextEdit::singleline(&mut dialog.draft_epsg_text)
                    .hint_text("e.g. 32750")
                    .desired_width(140.0),
            );
            ui.end_row();

            ui.label("CRS Name:");
            ui.add(egui::TextEdit::singleline(&mut dialog.draft_crs.name).desired_width(300.0));
            ui.end_row();
        });

    ui.add_space(8.0);
    ui.strong("Project RTC Origin (Canonical Meters)");
    ui.checkbox(
        &mut dialog.draft_settings.info.lock_project_origin,
        "Lock manual RTC origin [E, N, Z] (unchecked = auto from first layer)",
    );
    ui.add_enabled_ui(dialog.draft_settings.info.lock_project_origin, |ui| {
        ui.horizontal(|ui| {
            ui.label("E:");
            ui.add(
                egui::DragValue::new(&mut dialog.draft_origin[0])
                    .speed(10.0)
                    .fixed_decimals(3)
                    .suffix(" m"),
            );
            ui.label("N:");
            ui.add(
                egui::DragValue::new(&mut dialog.draft_origin[1])
                    .speed(10.0)
                    .fixed_decimals(3)
                    .suffix(" m"),
            );
            ui.label("Z:");
            ui.add(
                egui::DragValue::new(&mut dialog.draft_origin[2])
                    .speed(1.0)
                    .fixed_decimals(3)
                    .suffix(" m"),
            );
        });
    });
}

fn show_units_tab(ui: &mut egui::Ui, dialog: &mut crate::state::ProjectSettingsDialogState) {
    ui.horizontal(|ui| {
        ui.strong("Quick Preset:");
        if ui.button("Metric (SI)").clicked() {
            dialog.draft_settings.units = UnitSettings::metric_si();
        }
        if ui.button("Imperial (US)").clicked() {
            dialog.draft_settings.units = UnitSettings::imperial_us();
        }
    });
    ui.small(
        "Geometry import/export (DXF/DGN/hvxbin) stays in canonical meters. Selected units apply to UI display, inputs, and CSV calculation reports.",
    );
    ui.add_space(6.0);

    let units = &mut dialog.draft_settings.units;
    egui::Grid::new("proj_settings_units_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Length / Elevation:");
            egui::ComboBox::from_id_salt("proj_unit_length")
                .width(240.0)
                .selected_text(units.length.label())
                .show_ui(ui, |ui| {
                    for &opt in &LengthUnit::ALL {
                        ui.selectable_value(&mut units.length, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Area:");
            egui::ComboBox::from_id_salt("proj_unit_area")
                .width(240.0)
                .selected_text(units.area.label())
                .show_ui(ui, |ui| {
                    for &opt in &AreaUnit::ALL {
                        ui.selectable_value(&mut units.area, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Volume:");
            egui::ComboBox::from_id_salt("proj_unit_volume")
                .width(240.0)
                .selected_text(units.volume.label())
                .show_ui(ui, |ui| {
                    for &opt in &VolumeUnit::ALL {
                        ui.selectable_value(&mut units.volume, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Coal Mass:");
            egui::ComboBox::from_id_salt("proj_unit_mass")
                .width(240.0)
                .selected_text(units.mass.label())
                .show_ui(ui, |ui| {
                    for &opt in &MassUnit::ALL {
                        ui.selectable_value(&mut units.mass, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Slope / Grade:");
            egui::ComboBox::from_id_salt("proj_unit_slope")
                .width(240.0)
                .selected_text(units.slope.label())
                .show_ui(ui, |ui| {
                    for &opt in &SlopeFormat::ALL {
                        ui.selectable_value(&mut units.slope, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Axis Labels:");
            egui::ComboBox::from_id_salt("proj_unit_axes")
                .width(240.0)
                .selected_text(units.axis_labels.label())
                .show_ui(ui, |ui| {
                    for &opt in &AxisLabelConvention::ALL {
                        ui.selectable_value(&mut units.axis_labels, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Coordinate Decimals:");
            ui.add(egui::DragValue::new(&mut units.coord_decimals).range(0..=6));
            ui.end_row();

            ui.label("Area / Vol / Mass Decimals:");
            ui.add(egui::DragValue::new(&mut units.metric_decimals).range(0..=4));
            ui.end_row();

            ui.label("Stripping Ratio Decimals:");
            ui.add(egui::DragValue::new(&mut units.sr_decimals).range(0..=4));
            ui.end_row();
        });

    ui.add_space(6.0);
    let (ax, ay, az) = units.axis_labels.labels();
    ui.group(|ui| {
        ui.small(RichText::new("Preview").strong());
        ui.monospace(format!(
            "{ax}: {} | {ay}: {} | {az}: {} | Slope: {}",
            units.format_length(500_123.456),
            units.format_length(9_800_456.789),
            units.format_length(125.500),
            units.format_slope_deg(30.0),
        ));
        ui.monospace(format!(
            "Vol: {} | Area: {} | Mass: {} | SR: {}",
            units.format_volume(12_500.0),
            units.format_area(10_000.0),
            units.format_mass(3_250.0),
            units.format_sr(Some(3.85)),
        ));
    });
}

fn show_mining_defaults_tab(
    ui: &mut egui::Ui,
    dialog: &mut crate::state::ProjectSettingsDialogState,
) {
    let units = dialog.draft_settings.units.clone();
    let lu = units.length.symbol();
    let md = &mut dialog.draft_settings.mining_defaults;

    ui.small(
        "Default engineering values for new seam rows, overdig checks, contours, and sections.",
    );
    ui.add_space(6.0);

    egui::Grid::new("proj_settings_mining_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Default Coal SG:");
            ui.add(
                egui::DragValue::new(&mut md.coal_sg)
                    .speed(0.01)
                    .range(0.1..=10.0)
                    .fixed_decimals(2)
                    .suffix(" t/m³"),
            );
            ui.end_row();

            ui.label("Default Coal Recovery:");
            ui.add(
                egui::DragValue::new(&mut md.coal_recovery)
                    .speed(0.01)
                    .range(0.01..=1.0)
                    .fixed_decimals(2),
            );
            ui.end_row();

            ui.label("Default Cut-off Thickness (CoT):");
            let mut cot_disp = units.length_from_m(md.coal_cot_m);
            if ui
                .add(
                    egui::DragValue::new(&mut cot_disp)
                        .speed(0.05)
                        .range(0.0..=100.0)
                        .fixed_decimals(units.coord_prec().min(3))
                        .suffix(format!(" {lu}")),
                )
                .changed()
            {
                md.coal_cot_m = units.length_to_m(cot_disp).max(0.0);
            }
            ui.end_row();

            ui.label("Default Overdig Tolerance (±τ):");
            let mut tol_disp = units.length_from_m(md.overdig_tolerance_m);
            if ui
                .add(
                    egui::DragValue::new(&mut tol_disp)
                        .speed(0.02)
                        .range(0.0..=100.0)
                        .fixed_decimals(units.coord_prec().min(3))
                        .suffix(format!(" {lu}")),
                )
                .changed()
            {
                md.overdig_tolerance_m = units.length_to_m(tol_disp).max(0.0);
            }
            ui.end_row();

            ui.label("Default Contour Minor Interval:");
            let mut minor_disp = units.length_from_m(md.contour_minor_interval_m);
            if ui
                .add(
                    egui::DragValue::new(&mut minor_disp)
                        .speed(0.25)
                        .range(0.01..=1000.0)
                        .fixed_decimals(2)
                        .suffix(format!(" {lu}")),
                )
                .changed()
            {
                md.contour_minor_interval_m = units.length_to_m(minor_disp).max(0.01);
            }
            ui.end_row();

            ui.label("Default Contour Major Interval:");
            let mut major_disp = units.length_from_m(md.contour_major_interval_m);
            if ui
                .add(
                    egui::DragValue::new(&mut major_disp)
                        .speed(0.5)
                        .range(0.01..=10_000.0)
                        .fixed_decimals(2)
                        .suffix(format!(" {lu}")),
                )
                .changed()
            {
                md.contour_major_interval_m = units
                    .length_to_m(major_disp)
                    .max(md.contour_minor_interval_m);
            }
            ui.end_row();

            ui.label("Default Cross-Section VE:");
            ui.add(
                egui::DragValue::new(&mut md.section_ve)
                    .speed(0.25)
                    .range(0.1..=50.0)
                    .fixed_decimals(1)
                    .suffix("x"),
            );
            ui.end_row();
        });

    ui.add_space(6.0);
    ui.checkbox(
        &mut dialog.apply_defaults_to_current,
        "Also update active Overdig tolerance & Cross-Section VE forms on Apply",
    );

    ui.add_space(10.0);
    ui.separator();
    ui.strong("Memory & Cache");
    ui.small(
        "Hidden .hvxsfc surfaces stay Warm in RAM up to this budget for instant re-toggle; oldest hidden surfaces evict back to Cold.",
    );
    ui.add_space(4.0);
    egui::Grid::new("proj_settings_memory_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Surface Warm Cache Budget:");
            ui.add(
                egui::DragValue::new(&mut dialog.draft_settings.surface_warm_cache_budget_mb)
                    .speed(16.0)
                    .range(32..=4096)
                    .suffix(" MiB"),
            );
            ui.end_row();
        });
}

fn show_export_tab(ui: &mut egui::Ui, dialog: &mut crate::state::ProjectSettingsDialogState) {
    let export = &mut dialog.draft_settings.export;
    ui.small(
        "CSV calculation reports use the project unit system & delimiter below. DXF geometry always exports in canonical meters.",
    );
    ui.add_space(6.0);

    egui::Grid::new("proj_settings_export_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("CSV Delimiter:");
            egui::ComboBox::from_id_salt("proj_export_csv_delim")
                .width(240.0)
                .selected_text(export.csv_delimiter.label())
                .show_ui(ui, |ui| {
                    for &opt in &CsvDelimiter::ALL {
                        ui.selectable_value(&mut export.csv_delimiter, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("CSV Decimal Precision:");
            ui.add(egui::DragValue::new(&mut export.csv_decimals).range(0..=6));
            ui.end_row();

            ui.label("Default DXF Contour Mode:");
            egui::ComboBox::from_id_salt("proj_export_dxf_contour")
                .width(240.0)
                .selected_text(export.dxf_contour_mode.label())
                .show_ui(ui, |ui| {
                    for &opt in &DefaultContourDxfMode::ALL {
                        ui.selectable_value(&mut export.dxf_contour_mode, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Default DXF Section Mode:");
            egui::ComboBox::from_id_salt("proj_export_dxf_section")
                .width(240.0)
                .selected_text(export.dxf_section_mode.label())
                .show_ui(ui, |ui| {
                    for &opt in &DefaultSectionDxfMode::ALL {
                        ui.selectable_value(&mut export.dxf_section_mode, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("DXF Coordinate Decimals (min 6):");
            ui.add(egui::DragValue::new(&mut export.dxf_decimals).range(6..=9));
            ui.end_row();
        });
}
