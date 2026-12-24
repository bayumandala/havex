use crate::state::{AppState, GpsCalibrationUiState, GpsInputMode, ProjectSettingsTab};
use egui::{Color32, RichText};
use havex_domain::{
    AreaUnit, AxisLabelConvention, CrsInfo, CsvDelimiter, DefaultContourDxfMode,
    DefaultSectionDxfMode, LengthUnit, MassUnit, ProjectSettings, SlopeFormat, UnitSettings,
    ViewportBackground, ViewportProjection, VolumeUnit, COMMON_UTM_PRESETS,
};
use havex_geom::{utm_epsg, BenchmarkPoint};

struct SettingsSubmit {
    name: String,
    crs: CrsInfo,
    origin: Option<[f64; 3]>,
    settings: ProjectSettings,
    apply_defaults: bool,
}

/// Render modal `File → Pengaturan Proyek...` (5 tab: Info Proyek, Satuan, Default Tambang, Ekspor, Kalibrasi GPS).
pub fn show_project_settings_modal(ctx: &egui::Context, state: &mut AppState) {
    let mut submit: Option<SettingsSubmit> = None;
    let mut close_modal = false;

    let gps_cal = &mut state.gps_calibration;
    if let Some(dialog) = state.project_settings_dialog.as_mut() {
        let mut open = true;
        let (window, _just_opened) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_project_settings_modal"),
            "Pengaturan Proyek",
            &mut open,
        );
        window
            .resizable(true)
            .default_width(600.0)
            .min_width(500.0)
            .show(ctx, |ui| {
                // Tab bar
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::ProjectInfo,
                        "Info Proyek & CRS",
                    );
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::Units,
                        "Satuan & Format",
                    );
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::MiningDefaults,
                        "Default Tambang",
                    );
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::Export,
                        "Ekspor",
                    );
                    ui.selectable_value(
                        &mut dialog.active_tab,
                        ProjectSettingsTab::GpsCalibration,
                        "Kalibrasi GPS (Havvr)",
                    );
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .min_scrolled_height(360.0)
                    .max_height(400.0)
                    .show(ui, |ui| match dialog.active_tab {
                        ProjectSettingsTab::ProjectInfo => show_project_info_tab(ui, dialog),
                        ProjectSettingsTab::Units => show_units_tab(ui, dialog),
                        ProjectSettingsTab::MiningDefaults => show_mining_defaults_tab(ui, dialog),
                        ProjectSettingsTab::Export => show_export_tab(ui, dialog),
                        ProjectSettingsTab::GpsCalibration => {
                            show_gps_calibration_tab(ui, gps_cal);
                        }
                    });

                if crate::theme::consume_escape_key(ctx) {
                    close_modal = true;
                }

                if let Some(ref err) = dialog.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(crate::theme::COLOR_ERROR));
                }

                ui.separator();
                ui.horizontal(|ui| {
                    ui.small("Pengaturan disimpan ke project.json saat menyimpan proyek .havex.");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(crate::theme::primary_button("Terapkan & Simpan")).clicked() {
                            let epsg_trimmed = dialog.draft_epsg_text.trim();
                            let parsed_epsg = if epsg_trimmed.is_empty() {
                                Ok(None)
                            } else {
                                epsg_trimmed.parse::<u32>().map(Some).map_err(|_| {
                                    "[Info Proyek & CRS] Kode EPSG harus berupa bilangan bulat positif (mis. 32750).".to_string()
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
                        if ui.button("Batal").clicked() {
                            close_modal = true;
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
            ui.label("Nama Proyek:");
            ui.add(egui::TextEdit::singleline(&mut dialog.draft_name).desired_width(300.0));
            ui.end_row();

            ui.label("Site / Pit:");
            ui.add(
                egui::TextEdit::singleline(&mut dialog.draft_settings.info.site_name)
                    .hint_text("Nama site atau pit (opsional)")
                    .desired_width(300.0),
            );
            ui.end_row();

            ui.label("Deskripsi:");
            ui.add(
                egui::TextEdit::multiline(&mut dialog.draft_settings.info.description)
                    .desired_rows(2)
                    .desired_width(300.0),
            );
            ui.end_row();
        });

    ui.add_space(8.0);
    ui.strong("Sistem Referensi Koordinat (CRS)");
    ui.small("1 proyek = 1 zona UTM (hanya metadata, tanpa reproyeksi otomatis).");
    ui.add_space(4.0);

    egui::Grid::new("proj_settings_crs_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Preset UTM:");
            let selected_preset = dialog
                .draft_crs
                .epsg
                .and_then(|e| COMMON_UTM_PRESETS.iter().find(|&&(code, _)| code == e))
                .map(|(code, name)| format!("EPSG:{code} — {name}"))
                .unwrap_or_else(|| "Kustom / Belum Ditentukan".to_string());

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

            ui.label("Kode EPSG:");
            ui.add(
                egui::TextEdit::singleline(&mut dialog.draft_epsg_text)
                    .hint_text("mis. 32750")
                    .desired_width(140.0),
            );
            ui.end_row();

            ui.label("Nama CRS:");
            ui.add(egui::TextEdit::singleline(&mut dialog.draft_crs.name).desired_width(300.0));
            ui.end_row();
        });

    ui.add_space(8.0);
    ui.strong("Origin RTC Proyek (Meter Kanonik)");
    ui.checkbox(
        &mut dialog.draft_settings.info.lock_project_origin,
        "Kunci origin RTC manual [E, N, Z] (tidak dicentang = otomatis dari layer pertama)",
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

    ui.add_space(8.0);
    ui.separator();
    ui.strong("Viewport 3D");
    ui.small("Mode proyeksi disimpan per proyek (bisa juga diubah dari toolbar viewport).");
    ui.add_space(4.0);
    egui::Grid::new("proj_settings_viewport_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Mode Proyeksi:");
            egui::ComboBox::from_id_salt("proj_settings_viewport_projection")
                .width(240.0)
                .selected_text(dialog.draft_settings.viewport_projection.label())
                .show_ui(ui, |ui| {
                    for mode in [
                        ViewportProjection::Perspective,
                        ViewportProjection::Orthographic,
                    ] {
                        ui.selectable_value(
                            &mut dialog.draft_settings.viewport_projection,
                            mode,
                            mode.label(),
                        );
                    }
                });
            ui.end_row();

            ui.label("Warna Latar:");
            egui::ComboBox::from_id_salt("proj_settings_viewport_background")
                .width(240.0)
                .selected_text(dialog.draft_settings.viewport_background.label())
                .show_ui(ui, |ui| {
                    for bg in ViewportBackground::ALL {
                        ui.selectable_value(
                            &mut dialog.draft_settings.viewport_background,
                            bg,
                            bg.label(),
                        );
                    }
                });
            ui.end_row();
        });
}

fn show_units_tab(ui: &mut egui::Ui, dialog: &mut crate::state::ProjectSettingsDialogState) {
    ui.horizontal(|ui| {
        ui.strong("Preset Cepat:");
        if ui.button("Metrik (SI)").clicked() {
            dialog.draft_settings.units = UnitSettings::metric_si();
        }
        if ui.button("Imperial (US)").clicked() {
            dialog.draft_settings.units = UnitSettings::imperial_us();
        }
    });
    ui.small(
        "Impor/ekspor geometri (DXF/DGN/hvxbin) tetap dalam meter kanonik. Satuan terpilih berlaku untuk tampilan UI, input, dan laporan CSV.",
    );
    ui.add_space(6.0);

    let units = &mut dialog.draft_settings.units;
    egui::Grid::new("proj_settings_units_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Panjang / Elevasi:");
            egui::ComboBox::from_id_salt("proj_unit_length")
                .width(240.0)
                .selected_text(units.length.label())
                .show_ui(ui, |ui| {
                    for &opt in &LengthUnit::ALL {
                        ui.selectable_value(&mut units.length, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Luas:");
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

            ui.label("Massa Batubara:");
            egui::ComboBox::from_id_salt("proj_unit_mass")
                .width(240.0)
                .selected_text(units.mass.label())
                .show_ui(ui, |ui| {
                    for &opt in &MassUnit::ALL {
                        ui.selectable_value(&mut units.mass, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Kemiringan / Grade:");
            egui::ComboBox::from_id_salt("proj_unit_slope")
                .width(240.0)
                .selected_text(units.slope.label())
                .show_ui(ui, |ui| {
                    for &opt in &SlopeFormat::ALL {
                        ui.selectable_value(&mut units.slope, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Label Sumbu:");
            egui::ComboBox::from_id_salt("proj_unit_axes")
                .width(240.0)
                .selected_text(units.axis_labels.label())
                .show_ui(ui, |ui| {
                    for &opt in &AxisLabelConvention::ALL {
                        ui.selectable_value(&mut units.axis_labels, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Desimal Koordinat:");
            ui.add(egui::DragValue::new(&mut units.coord_decimals).range(0..=6));
            ui.end_row();

            ui.label("Desimal Luas / Vol / Massa:");
            ui.add(egui::DragValue::new(&mut units.metric_decimals).range(0..=4));
            ui.end_row();

            ui.label("Desimal Stripping Ratio:");
            ui.add(egui::DragValue::new(&mut units.sr_decimals).range(0..=4));
            ui.end_row();
        });

    ui.add_space(6.0);
    let (ax, ay, az) = units.axis_labels.labels();
    ui.group(|ui| {
        ui.small(RichText::new("Pratinjau").strong());
        ui.monospace(format!(
            "{ax}: {} | {ay}: {} | {az}: {} | Slope: {}",
            units.format_length(500_123.456),
            units.format_length(9_800_456.789),
            units.format_length(125.500),
            units.format_slope_deg(30.0),
        ));
        ui.monospace(format!(
            "Vol: {} | Luas: {} | Massa: {} | SR: {}",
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

    ui.small("Nilai bawaan teknik untuk baris seam baru, cek overdig, kontur, dan penampang.");
    ui.add_space(6.0);

    egui::Grid::new("proj_settings_mining_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("SG Batubara Default:");
            ui.add(
                egui::DragValue::new(&mut md.coal_sg)
                    .speed(0.01)
                    .range(0.1..=10.0)
                    .fixed_decimals(2)
                    .suffix(" t/m³"),
            );
            ui.end_row();

            ui.label("Recovery Batubara Default:");
            ui.add(
                egui::DragValue::new(&mut md.coal_recovery)
                    .speed(0.01)
                    .range(0.01..=1.0)
                    .fixed_decimals(2),
            );
            ui.end_row();

            ui.label("Cut-off Thickness (CoT) Default:");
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

            ui.label("Toleransi Overdig (±τ) Default:");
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

            ui.label("Interval Kontur Minor Default:");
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

            ui.label("Interval Kontur Mayor Default:");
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

            ui.label("VE Cross-Section Default:");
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
        "Perbarui juga form toleransi Overdig & VE Cross-Section yang sedang aktif saat Terapkan",
    );

    ui.add_space(10.0);
    ui.separator();
    ui.strong("Memori & Cache");
    ui.small(
        "Surface .hvxsfc yang disembunyikan tetap Warm di RAM hingga batas ini agar tampil instan; surface terlama akan dieviksi ke Cold.",
    );
    ui.add_space(4.0);
    egui::Grid::new("proj_settings_memory_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Batas Warm Cache Surface:");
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
        "Laporan kalkulasi CSV memakai sistem satuan & pemisah di bawah. Geometri DXF selalu diekspor dalam meter kanonik.",
    );
    ui.add_space(6.0);

    egui::Grid::new("proj_settings_export_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Pemisah Kolom CSV:");
            egui::ComboBox::from_id_salt("proj_export_csv_delim")
                .width(240.0)
                .selected_text(export.csv_delimiter.label())
                .show_ui(ui, |ui| {
                    for &opt in &CsvDelimiter::ALL {
                        ui.selectable_value(&mut export.csv_delimiter, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Presisi Desimal CSV:");
            ui.add(egui::DragValue::new(&mut export.csv_decimals).range(0..=6));
            ui.end_row();

            ui.label("Mode Kontur DXF Default:");
            egui::ComboBox::from_id_salt("proj_export_dxf_contour")
                .width(240.0)
                .selected_text(export.dxf_contour_mode.label())
                .show_ui(ui, |ui| {
                    for &opt in &DefaultContourDxfMode::ALL {
                        ui.selectable_value(&mut export.dxf_contour_mode, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Mode Penampang DXF Default:");
            egui::ComboBox::from_id_salt("proj_export_dxf_section")
                .width(240.0)
                .selected_text(export.dxf_section_mode.label())
                .show_ui(ui, |ui| {
                    for &opt in &DefaultSectionDxfMode::ALL {
                        ui.selectable_value(&mut export.dxf_section_mode, opt, opt.label());
                    }
                });
            ui.end_row();

            ui.label("Desimal Koordinat DXF (min 6):");
            ui.add(egui::DragValue::new(&mut export.dxf_decimals).range(6..=9));
            ui.end_row();
        });
}

fn show_gps_calibration_tab(ui: &mut egui::Ui, gps: &mut GpsCalibrationUiState) {
    ui.strong("Kalibrasi GPS (Havvr Android Viewer)");
    ui.small(
        "Preset kalibrasi disimpan lokal di mesin ini (%LOCALAPPDATA%\\Havex\\gps_presets.json) dan TIDAK pernah ditulis ke project.json / folder .havex/.",
    );
    ui.small(format!("Lokasi file lokal: {}", gps.presets_path.display()));
    ui.add_space(6.0);

    // Preset selector + Save / Delete controls
    let preset_names: Vec<String> = gps.presets.presets.iter().map(|p| p.name.clone()).collect();
    let selected_label = gps
        .presets
        .active_preset
        .as_deref()
        .unwrap_or("(Belum ada preset aktif)");

    let mut select_preset: Option<String> = None;
    let mut delete_active = false;
    let mut save_preset = false;

    ui.horizontal_wrapped(|ui| {
        ui.label("Preset Tersimpan:");
        egui::ComboBox::from_id_salt("gps_cal_preset_combo")
            .width(180.0)
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                for name in &preset_names {
                    let active = gps.presets.active_preset.as_deref() == Some(name.as_str());
                    if ui.selectable_label(active, name).clicked() {
                        select_preset = Some(name.clone());
                    }
                }
            });
        if ui
            .add_enabled(
                gps.presets.active_preset.is_some(),
                egui::Button::new("Hapus Preset"),
            )
            .clicked()
        {
            delete_active = true;
        }
    });

    if let Some(name) = select_preset {
        gps.presets.active_preset = Some(name.clone());
        gps.load_preset_into_editor(&name);
    }
    if delete_active {
        if let Some(active) = gps.presets.active_preset.clone() {
            if let Err(err) = gps.delete_preset(&active) {
                gps.status_msg = Some(format!("Gagal hapus preset: {err}"));
            }
        }
    }

    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label("Nama Preset:");
        ui.add(
            egui::TextEdit::singleline(&mut gps.editing_name)
                .desired_width(180.0)
                .hint_text("mis. Site_P8_50S"),
        );
        if ui.button("Simpan Preset").clicked() {
            save_preset = true;
        }
    });

    ui.add_space(6.0);
    // UTM Zone & Hemisphere
    ui.horizontal_wrapped(|ui| {
        ui.label("Zona UTM:");
        ui.add(egui::DragValue::new(&mut gps.utm_zone).range(1..=60));
        ui.label("Belahan:");
        ui.selectable_value(&mut gps.hemisphere, 'S', "S (Selatan)");
        ui.selectable_value(&mut gps.hemisphere, 'N', "N (Utara)");
        if let Ok(epsg) = utm_epsg(gps.utm_zone, gps.hemisphere) {
            ui.monospace(format!("EPSG:{epsg}"));
        }
    });

    ui.add_space(6.0);
    ui.separator();

    // Mode toggle
    ui.horizontal(|ui| {
        ui.selectable_value(
            &mut gps.input_mode,
            GpsInputMode::DirectTranslation,
            "Translasi Langsung (dx, dy)",
        );
        ui.selectable_value(
            &mut gps.input_mode,
            GpsInputMode::BenchmarkFit,
            "Fit Titik Kontrol Benchmark",
        );
    });
    ui.add_space(4.0);

    match gps.input_mode {
        GpsInputMode::DirectTranslation => {
            ui.small("E_peta = E_UTM(lat, lon) + dx,   N_peta = N_UTM(lat, lon) + dy");
            egui::Grid::new("gps_direct_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("dx (Easting offset):");
                    ui.add(
                        egui::DragValue::new(&mut gps.dx_m)
                            .speed(0.1)
                            .fixed_decimals(4)
                            .suffix(" m"),
                    );
                    ui.end_row();

                    ui.label("dy (Northing offset):");
                    ui.add(
                        egui::DragValue::new(&mut gps.dy_m)
                            .speed(0.1)
                            .fixed_decimals(4)
                            .suffix(" m"),
                    );
                    ui.end_row();
                });
        }
        GpsInputMode::BenchmarkFit => {
            ui.small(
                "Masukkan minimal 1 titik kontrol (disarankan 2–4 titik): koordinat peta lokal (E_peta, N_peta) dan GPS WGS84 (Lat, Lon).",
            );
            let mut remove_row: Option<usize> = None;
            egui::Grid::new("gps_benchmark_grid")
                .num_columns(5)
                .striped(true)
                .spacing([6.0, 4.0])
                .show(ui, |ui| {
                    ui.strong("E_peta (m)");
                    ui.strong("N_peta (m)");
                    ui.strong("Lat (°)");
                    ui.strong("Lon (°)");
                    ui.label("");
                    ui.end_row();

                    for (idx, row) in gps.benchmark_rows.iter_mut().enumerate() {
                        ui.add(
                            egui::DragValue::new(&mut row.e_map)
                                .speed(1.0)
                                .fixed_decimals(3),
                        );
                        ui.add(
                            egui::DragValue::new(&mut row.n_map)
                                .speed(1.0)
                                .fixed_decimals(3),
                        );
                        ui.add(
                            egui::DragValue::new(&mut row.lat)
                                .speed(0.0001)
                                .range(-80.0..=84.0)
                                .fixed_decimals(6),
                        );
                        ui.add(
                            egui::DragValue::new(&mut row.lon)
                                .speed(0.0001)
                                .range(-180.0..=180.0)
                                .fixed_decimals(6),
                        );
                        if ui.small_button("×").clicked() {
                            remove_row = Some(idx);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = remove_row {
                if i < gps.benchmark_rows.len() {
                    gps.benchmark_rows.remove(i);
                }
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("+ Tambah Titik").clicked() {
                    gps.benchmark_rows.push(BenchmarkPoint {
                        e_map: 500_000.0,
                        n_map: 9_800_000.0,
                        lat: -1.8,
                        lon: 117.0,
                    });
                }
                if ui
                    .add_enabled(
                        !gps.benchmark_rows.is_empty(),
                        egui::Button::new("Hitung Fit"),
                    )
                    .clicked()
                {
                    if let Err(err) = gps.fit_benchmarks() {
                        gps.status_msg = Some(format!("Fit gagal: {err}"));
                    }
                }
            });

            ui.add_space(4.0);
            ui.monospace(format!(
                "Hasil: dx = {:.4} m | dy = {:.4} m",
                gps.dx_m, gps.dy_m
            ));
            if let Some(res) = gps.last_fit_residual_m {
                ui.monospace(format!("Residu Maks (m): {res:.4} m"));
            }
        }
    }

    if save_preset {
        if let Err(err) = gps.save_current_preset() {
            gps.status_msg = Some(format!("Gagal simpan preset: {err}"));
        }
    }

    if let Some(ref msg) = gps.status_msg {
        ui.add_space(6.0);
        ui.small(RichText::new(msg).color(Color32::from_rgb(130, 210, 160)));
    }
}
