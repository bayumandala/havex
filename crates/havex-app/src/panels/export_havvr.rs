//! `Export to Havvr` dock panel (`Plan Review` | `2D Export` | `3D Export`).
//!
//! Houses the 3-surface Plan Review (Cut/Fill) workflow alongside standalone
//! multi-layer `2D Export` (`havvr-2d/1`) and multi-surface `3D Export`
//! (`havvr-3d/1`) ZIP packagers with optional GPS calibration (`_gps.zip`).

use crate::panels::volume_panel::{metric_row, option_combo, show_boundary_calc_section};
use crate::state::{hex_to_srgb_u8, AppState, ExportHavvrTab, ProjectSettingsTab, VolumeCalcTab};
use egui::{Color32, Grid, RichText, ScrollArea};
use havex_domain::{OverlayDashStyle, PlanReviewSummaryReport, PlanReviewZoneMetrics};
use havex_geom::{HotspotKind, PlanReviewMode};
use havex_io::{
    fmt_bcm, fmt_ha, fmt_id_dec, fmt_pct, havvr_today_yymmdd, suggest_havvr_package_zip_filename,
    suggest_plan_review_zip_filename, ExportCategory, HAVVR_REFERENCE_MODEL_JSON,
};

/// Render the `Export to Havvr` dock panel.
pub fn show_export_havvr_panel(ui: &mut egui::Ui, state: &mut AppState) {
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(
            &mut state.export_havvr.active_tab,
            ExportHavvrTab::PlanReview,
            "Plan Review",
        );
        ui.selectable_value(
            &mut state.export_havvr.active_tab,
            ExportHavvrTab::Export2D,
            "2D Export",
        );
        ui.selectable_value(
            &mut state.export_havvr.active_tab,
            ExportHavvrTab::Export3D,
            "3D Export",
        );
    });
    ui.separator();

    let surf_options: Vec<(String, String)> = state
        .surfaces
        .iter()
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();

    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| match state.export_havvr.active_tab {
            ExportHavvrTab::PlanReview => show_plan_review_tab(ui, state, &surf_options),
            ExportHavvrTab::Export2D => show_2d_export_tab(ui, state),
            ExportHavvrTab::Export3D => show_3d_export_tab(ui, state),
        });
}

fn dash_style_label(dash: OverlayDashStyle) -> &'static str {
    match dash {
        OverlayDashStyle::Solid => "Solid",
        OverlayDashStyle::Dashed => "Dashed",
        OverlayDashStyle::Dotted => "Dotted",
        OverlayDashStyle::DashDot => "DashDot",
    }
}

/// Shared GPS calibration opt-in UI used across Plan Review, 2D Export, and 3D Export.
/// Returns `true` when the user clicks the shortcut button to open GPS settings.
fn show_gps_calibration_selector(
    ui: &mut egui::Ui,
    state: &mut AppState,
    id_prefix: &str,
    include_gps: &mut bool,
    selected_gps_preset: &mut Option<String>,
) -> bool {
    let mut open_gps_settings = false;
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(include_gps, "Sertakan Kalibrasi GPS");
        if ui.small_button("Project Settings → GPS").clicked() {
            open_gps_settings = true;
        }
    });

    if *include_gps {
        let preset_names: Vec<String> = state
            .gps_calibration
            .presets
            .presets
            .iter()
            .map(|p| p.name.clone())
            .collect();
        if preset_names.is_empty() {
            ui.colored_label(
                Color32::from_rgb(242, 185, 65),
                "⚠ Belum ada preset GPS lokal. Klik 'Project Settings → GPS' untuk menyimpan preset.",
            );
        } else {
            if selected_gps_preset.is_none() {
                *selected_gps_preset = state
                    .gps_calibration
                    .presets
                    .active_preset
                    .clone()
                    .or_else(|| preset_names.first().cloned());
            }
            let current_name = selected_gps_preset
                .clone()
                .unwrap_or_else(|| "(Pilih Preset)".to_string());
            ui.horizontal(|ui| {
                ui.label("Preset GPS:");
                egui::ComboBox::from_id_salt((id_prefix, "gps_preset_combo"))
                    .width(150.0)
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for name in &preset_names {
                            ui.selectable_value(selected_gps_preset, Some(name.clone()), name);
                        }
                    });
            });
            if let Some(cal) = state.resolved_gps_for(true, selected_gps_preset) {
                ui.small(format!(
                    "UTM {}{} | dx={:.3} m, dy={:.3} m (otomatis akhiran _gps.zip)",
                    cal.utm_zone, cal.hemisphere, cal.dx_m, cal.dy_m
                ));
            }
        }
    }

    open_gps_settings
}

fn show_2d_export_tab(ui: &mut egui::Ui, state: &mut AppState) {
    state.sync_havvr_2d_layers();
    let busy = state.worker.is_busy();

    ui.strong("Export Paket Layer 2D (Havvr)");
    ui.small(
        RichText::new(format!(
            "Pilih satu atau banyak layer vektor 2D untuk dikemas ke dalam paket .zip ({HAVVR_REFERENCE_MODEL_JSON})."
        ))
        .weak(),
    );
    ui.add_space(6.0);

    Grid::new("havvr_2d_meta_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Nama Paket:");
            ui.add(
                egui::TextEdit::singleline(&mut state.export_havvr.export_2d.title)
                    .desired_width(180.0)
                    .hint_text("mis. Batas LOM & Jalan"),
            );
            ui.end_row();
        });

    ui.add_space(6.0);
    let enabled_count = state
        .export_havvr
        .export_2d
        .layers
        .iter()
        .filter(|l| l.enabled)
        .count();
    let total_count = state.export_havvr.export_2d.layers.len();

    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("Layer 2D ({enabled_count}/{total_count} dipilih)"));
        if ui.small_button("Pilih Semua").clicked() {
            for layer in &mut state.export_havvr.export_2d.layers {
                layer.enabled = true;
            }
        }
        if ui.small_button("Kosongkan").clicked() {
            for layer in &mut state.export_havvr.export_2d.layers {
                layer.enabled = false;
            }
        }
    });

    ui.add_space(4.0);
    let grouped_layers: Vec<(String, Vec<(String, String)>)> = state
        .ordered_cad_groups()
        .into_iter()
        .filter_map(|(group_name, indices)| {
            let members: Vec<(String, String)> = indices
                .into_iter()
                .filter_map(|i| {
                    state
                        .boundaries
                        .get(i)
                        .map(|b| (b.id.clone(), b.name.clone()))
                })
                .collect();
            if members.is_empty() {
                None
            } else {
                Some((group_name, members))
            }
        })
        .collect();

    if grouped_layers.is_empty() {
        ui.small(RichText::new("Belum ada CAD/boundary layer di Layer Tree.").weak());
    } else {
        for (group_idx, (group_name, members)) in grouped_layers.iter().enumerate() {
            let active_in_group = members
                .iter()
                .filter(|(id, _)| {
                    state
                        .export_havvr
                        .export_2d
                        .layers
                        .iter()
                        .any(|o| o.boundary_layer_id == *id && o.enabled)
                })
                .count();
            let group_label = if active_in_group > 0 {
                format!("{group_name} ({active_in_group}/{})", members.len())
            } else {
                format!("{group_name} ({})", members.len())
            };

            egui::CollapsingHeader::new(group_label)
                .id_salt(("h2d_group", group_name.as_str()))
                .default_open(group_idx == 0)
                .show(ui, |ui| {
                    for (layer_id, layer_name) in members {
                        let Some(ov) = state
                            .export_havvr
                            .export_2d
                            .layers
                            .iter_mut()
                            .find(|o| o.boundary_layer_id == *layer_id)
                        else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut ov.enabled, layer_name);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    egui::ComboBox::from_id_salt(("h2d_dash", layer_id.as_str()))
                                        .width(82.0)
                                        .selected_text(dash_style_label(ov.dash))
                                        .show_ui(ui, |ui| {
                                            for style in [
                                                OverlayDashStyle::Solid,
                                                OverlayDashStyle::Dashed,
                                                OverlayDashStyle::Dotted,
                                                OverlayDashStyle::DashDot,
                                            ] {
                                                ui.selectable_value(
                                                    &mut ov.dash,
                                                    style,
                                                    dash_style_label(style),
                                                );
                                            }
                                        });
                                    let mut rgb = hex_to_srgb_u8(&ov.color_hex);
                                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                                        ov.color_hex =
                                            format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                                    }
                                },
                            );
                        });

                        if ov.enabled {
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                ui.small(RichText::new("↳ Nama:").weak());
                                let w = ui.available_width().max(130.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut ov.custom_name)
                                        .id_salt(("h2d_name", layer_id.as_str()))
                                        .hint_text(layer_name.as_str())
                                        .desired_width(w),
                                );
                            });
                        }
                    }
                });
        }
    }

    ui.add_space(8.0);
    let mut include_gps = state.export_havvr.export_2d.include_gps;
    let mut selected_preset = state.export_havvr.export_2d.selected_gps_preset.clone();
    let mut trigger_export: Option<std::path::PathBuf> = None;
    let mut open_gps_settings = false;

    egui::Frame::group(ui.style()).show(ui, |ui| {
        open_gps_settings =
            show_gps_calibration_selector(ui, state, "h2d", &mut include_gps, &mut selected_preset);
        state.export_havvr.export_2d.include_gps = include_gps;
        state.export_havvr.export_2d.selected_gps_preset = selected_preset;

        ui.add_space(6.0);
        if ui
            .add_enabled(
                !busy && enabled_count > 0,
                egui::Button::new("Export Paket 2D (.zip)"),
            )
            .clicked()
        {
            let export_dir = state.resolve_export_directory(ExportCategory::CadDxf);
            let today = havvr_today_yymmdd();
            let min_seq = state
                .export_havvr
                .export_2d
                .last_export_date_seq
                .as_ref()
                .filter(|(d, _)| d == &today)
                .map_or(0, |(_, s)| *s);
            let default_name = suggest_havvr_package_zip_filename(
                "2D",
                export_dir.as_deref(),
                include_gps,
                min_seq,
            );
            let mut dialog = rfd::FileDialog::new()
                .set_title("Export Paket Layer 2D untuk Havvr (.zip)")
                .set_file_name(&default_name)
                .add_filter("ZIP Archive", &["zip"]);
            if let Some(dir) = export_dir {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.save_file() {
                trigger_export = Some(path);
            }
        }

        if let Some(ref info) = state.export_havvr.export_2d.last_export_info {
            ui.add_space(4.0);
            ui.small(RichText::new(info).color(Color32::from_rgb(130, 210, 160)));
        }
    });

    if open_gps_settings {
        state.open_project_settings_at_tab(ProjectSettingsTab::GpsCalibration);
    }

    if let Some(path) = trigger_export {
        if let Err(err) = state.dispatch_export_havvr_2d_zip(path) {
            state.last_error = Some(err.to_string());
        }
    }
}

fn show_3d_export_tab(ui: &mut egui::Ui, state: &mut AppState) {
    state.sync_havvr_3d_surfaces();
    let busy = state.worker.is_busy();

    ui.strong("Export Paket Surface 3D TIN (Havvr)");
    ui.small(
        RichText::new(format!(
            "Pilih satu atau banyak surface TIN untuk dikemas ke dalam paket .zip ({HAVVR_REFERENCE_MODEL_JSON}, tin-u16-zlib-v1)."
        ))
        .weak(),
    );
    ui.add_space(6.0);

    Grid::new("havvr_3d_meta_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Nama Paket:");
            ui.add(
                egui::TextEdit::singleline(&mut state.export_havvr.export_3d.title)
                    .desired_width(180.0)
                    .hint_text("mis. Surface Pit & Seam"),
            );
            ui.end_row();
        });

    ui.add_space(6.0);
    let enabled_count = state
        .export_havvr
        .export_3d
        .surfaces
        .iter()
        .filter(|s| s.enabled)
        .count();
    let total_count = state.export_havvr.export_3d.surfaces.len();

    ui.horizontal_wrapped(|ui| {
        ui.strong(format!(
            "Surface TIN ({enabled_count}/{total_count} dipilih)"
        ));
        if ui.small_button("Pilih Semua").clicked() {
            for surf in &mut state.export_havvr.export_3d.surfaces {
                surf.enabled = true;
            }
        }
        if ui.small_button("Kosongkan").clicked() {
            for surf in &mut state.export_havvr.export_3d.surfaces {
                surf.enabled = false;
            }
        }
    });

    ui.add_space(4.0);
    let grouped_surfaces: Vec<(String, Vec<(String, String)>)> = state
        .ordered_surface_groups()
        .into_iter()
        .filter_map(|(group_name, indices)| {
            let members: Vec<(String, String)> = indices
                .into_iter()
                .filter_map(|i| {
                    state
                        .surfaces
                        .get(i)
                        .map(|s| (s.id.clone(), s.name.clone()))
                })
                .collect();
            if members.is_empty() {
                None
            } else {
                Some((group_name, members))
            }
        })
        .collect();

    if grouped_surfaces.is_empty() {
        ui.small(RichText::new("Belum ada surface TIN di Layer Tree.").weak());
    } else {
        for (group_idx, (group_name, members)) in grouped_surfaces.iter().enumerate() {
            let active_in_group = members
                .iter()
                .filter(|(id, _)| {
                    state
                        .export_havvr
                        .export_3d
                        .surfaces
                        .iter()
                        .any(|s| s.surface_layer_id == *id && s.enabled)
                })
                .count();
            let group_label = if active_in_group > 0 {
                format!("{group_name} ({active_in_group}/{})", members.len())
            } else {
                format!("{group_name} ({})", members.len())
            };

            egui::CollapsingHeader::new(group_label)
                .id_salt(("h3d_group", group_name.as_str()))
                .default_open(group_idx == 0)
                .show(ui, |ui| {
                    for (surf_id, surf_name) in members {
                        let Some(sel) = state
                            .export_havvr
                            .export_3d
                            .surfaces
                            .iter_mut()
                            .find(|s| s.surface_layer_id == *surf_id)
                        else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut sel.enabled, surf_name);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    egui::ComboBox::from_id_salt(("h3d_dash", surf_id.as_str()))
                                        .width(82.0)
                                        .selected_text(dash_style_label(sel.dash))
                                        .show_ui(ui, |ui| {
                                            for style in [
                                                OverlayDashStyle::Solid,
                                                OverlayDashStyle::Dashed,
                                                OverlayDashStyle::Dotted,
                                                OverlayDashStyle::DashDot,
                                            ] {
                                                ui.selectable_value(
                                                    &mut sel.dash,
                                                    style,
                                                    dash_style_label(style),
                                                );
                                            }
                                        });
                                    let mut rgb = hex_to_srgb_u8(&sel.color_hex);
                                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                                        sel.color_hex =
                                            format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                                    }
                                },
                            );
                        });

                        if sel.enabled {
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                ui.small(RichText::new("↳ Nama:").weak());
                                let w = ui.available_width().max(130.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut sel.custom_name)
                                        .id_salt(("h3d_name", surf_id.as_str()))
                                        .hint_text(surf_name.as_str())
                                        .desired_width(w),
                                );
                            });
                        }
                    }
                });
        }
    }

    ui.add_space(8.0);
    let mut include_gps = state.export_havvr.export_3d.include_gps;
    let mut selected_preset = state.export_havvr.export_3d.selected_gps_preset.clone();
    let mut trigger_export: Option<std::path::PathBuf> = None;
    let mut open_gps_settings = false;

    egui::Frame::group(ui.style()).show(ui, |ui| {
        open_gps_settings =
            show_gps_calibration_selector(ui, state, "h3d", &mut include_gps, &mut selected_preset);
        state.export_havvr.export_3d.include_gps = include_gps;
        state.export_havvr.export_3d.selected_gps_preset = selected_preset;

        ui.add_space(6.0);
        if ui
            .add_enabled(
                !busy && enabled_count > 0,
                egui::Button::new("Export Paket 3D (.zip)"),
            )
            .clicked()
        {
            let export_dir = state.resolve_export_directory(ExportCategory::CadDxf);
            let today = havvr_today_yymmdd();
            let min_seq = state
                .export_havvr
                .export_3d
                .last_export_date_seq
                .as_ref()
                .filter(|(d, _)| d == &today)
                .map_or(0, |(_, s)| *s);
            let default_name = suggest_havvr_package_zip_filename(
                "3D",
                export_dir.as_deref(),
                include_gps,
                min_seq,
            );
            let mut dialog = rfd::FileDialog::new()
                .set_title("Export Paket Surface 3D TIN untuk Havvr (.zip)")
                .set_file_name(&default_name)
                .add_filter("ZIP Archive", &["zip"]);
            if let Some(dir) = export_dir {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.save_file() {
                trigger_export = Some(path);
            }
        }

        if let Some(ref info) = state.export_havvr.export_3d.last_export_info {
            ui.add_space(4.0);
            ui.small(RichText::new(info).color(Color32::from_rgb(130, 210, 160)));
        }
    });

    if open_gps_settings {
        state.open_project_settings_at_tab(ProjectSettingsTab::GpsCalibration);
    }

    if let Some(path) = trigger_export {
        if let Err(err) = state.dispatch_export_havvr_3d_zip(path) {
            state.last_error = Some(err.to_string());
        }
    }
}

fn show_plan_review_tab(
    ui: &mut egui::Ui,
    state: &mut AppState,
    surf_options: &[(String, String)],
) {
    state.sync_plan_review_overlays();
    state.sync_plan_review_extra_surfaces();

    let bnd_options: Vec<(String, String)> = state
        .boundaries
        .iter()
        .map(|b| (b.id.clone(), b.name.clone()))
        .collect();

    // 1. Mode toggle (Cut-Only vs Fill-Only)
    ui.horizontal(|ui| {
        ui.label("Mode:");
        let prev_mode = state.volume.plan_review.mode;
        ui.selectable_value(
            &mut state.volume.plan_review.mode,
            PlanReviewMode::Cut,
            "Penggalian (Cut)",
        );
        ui.selectable_value(
            &mut state.volume.plan_review.mode,
            PlanReviewMode::Fill,
            "Penimbunan (Fill)",
        );
        if state.volume.plan_review.mode != prev_mode {
            let lbl = state.volume.plan_review.week_label.trim();
            if lbl.is_empty() || lbl == "Review Penggalian" || lbl == "Review Penimbunan" {
                state.volume.plan_review.week_label = match state.volume.plan_review.mode {
                    PlanReviewMode::Cut => "Review Penggalian".to_string(),
                    PlanReviewMode::Fill => "Review Penimbunan".to_string(),
                };
            }
        }
    });

    ui.add_space(4.0);
    // 2. Surface & Parameter Inputs
    Grid::new("plan_review_inputs")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Topo Awal:");
            option_combo(
                ui,
                "pr_topo_prev_combo",
                &mut state.volume.plan_review.topo_prev_id,
                surf_options,
                "(Pilih)",
            );
            ui.end_row();

            ui.label("Desain:");
            option_combo(
                ui,
                "pr_design_combo",
                &mut state.volume.plan_review.design_id,
                surf_options,
                "(Pilih)",
            );
            ui.end_row();

            ui.label("Topo Akhir:");
            option_combo(
                ui,
                "pr_topo_actual_combo",
                &mut state.volume.plan_review.topo_actual_id,
                surf_options,
                "(Pilih)",
            );
            ui.end_row();

            ui.label("Label Periode:");
            ui.add(
                egui::TextEdit::singleline(&mut state.volume.plan_review.week_label)
                    .desired_width(160.0)
                    .hint_text("mis. W51 Penggalian"),
            );
            ui.end_row();

            ui.label("Toleransi (±m):");
            ui.add(
                egui::DragValue::new(&mut state.volume.plan_review.tolerance_m)
                    .speed(0.1)
                    .range(0.0..=50.0)
                    .fixed_decimals(2)
                    .suffix(" m"),
            );
            ui.end_row();

            ui.label("Interval ΔZ:");
            ui.add(
                egui::DragValue::new(&mut state.volume.plan_review.dz_interval_m)
                    .speed(0.1)
                    .range(0.1..=50.0)
                    .fixed_decimals(2)
                    .suffix(" m"),
            );
            ui.end_row();

            ui.label("Rentang ΔZ:");
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut state.volume.plan_review.dz_min_m)
                        .speed(0.5)
                        .range(-200.0..=-0.1)
                        .fixed_decimals(1)
                        .suffix(" m"),
                );
                ui.label("s/d");
                ui.add(
                    egui::DragValue::new(&mut state.volume.plan_review.dz_max_m)
                        .speed(0.5)
                        .range(0.1..=200.0)
                        .fixed_decimals(1)
                        .suffix(" m"),
                );
            });
            ui.end_row();

            ui.label("Master Block:");
            option_combo(
                ui,
                "pr_master_block_combo",
                &mut state.volume.plan_review.master_block_layer_id,
                &bnd_options,
                "(Opsional)",
            );
            ui.end_row();
        });

    ui.checkbox(
        &mut state.volume.plan_review.show_topo_contours,
        "Tampilkan Kontur Topo Akhir pada Peta",
    );

    // 3. Optional Evaluation Boundary (reusing Pick Polygons / Draw Box)
    show_boundary_calc_section(ui, state, VolumeCalcTab::PlanReview);

    // 4. Run Plan Review & Preview Rainbow 3D
    ui.add_space(6.0);
    let busy = state.worker.is_busy();
    let mut toggle_rainbow: Option<bool> = None;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(!busy, egui::Button::new("Run Plan Review"))
            .clicked()
        {
            if let Err(err) = state.dispatch_plan_review() {
                state.last_error = Some(err.to_string());
            }
        }
        let mut preview = state.volume.plan_review.preview_3d_rainbow;
        if ui.checkbox(&mut preview, "Preview Rainbow 3D").changed() {
            toggle_rainbow = Some(preview);
        }
    });
    if let Some(val) = toggle_rainbow {
        if let Err(err) = state.set_plan_review_rainbow_preview(val) {
            state.volume.plan_review.preview_3d_rainbow = false;
            state.last_error = Some(err.to_string());
        }
    }

    // 5. Results Summary + Per-Block + Clickable Hotspots + Export
    let Some(summary) = state.volume.plan_review.last_summary.clone() else {
        return;
    };

    ui.separator();
    ui.strong(format!(
        "{} — Exact TIN-to-TIN (±{} m, {:.0} ms)",
        summary.period_label,
        fmt_id_dec(summary.tolerance_m, 2),
        summary.elapsed_ms,
    ));

    show_plan_review_kpis(ui, &summary);

    if !summary.warnings.is_empty() {
        let amber = Color32::from_rgb(242, 185, 65);
        for w in &summary.warnings {
            ui.colored_label(amber, format!("⚠ {w}"));
        }
    }

    // Per-Block collapsible table
    if !summary.per_block.is_empty() {
        ui.add_space(4.0);
        egui::CollapsingHeader::new(format!("Per Blok ({})", summary.per_block.len()))
            .id_salt("pr_per_block_hdr")
            .default_open(false)
            .show(ui, |ui| {
                Grid::new("pr_per_block_grid")
                    .num_columns(5)
                    .striped(true)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.strong("Blok");
                        ui.strong("Luas (ha)");
                        ui.strong("Compliance");
                        ui.strong("Plan (BCM)");
                        ui.strong("Actual (BCM)");
                        ui.end_row();

                        for blk in &summary.per_block {
                            let (area_m2, comp, plan_v, act_v) = match blk.metrics {
                                PlanReviewZoneMetrics::Cut { in_design, .. } => (
                                    in_design.total_area_m2,
                                    in_design.compliance_pct,
                                    in_design.planned_cut_volume_bcm,
                                    in_design.actual_cut_volume_bcm,
                                ),
                                PlanReviewZoneMetrics::Fill { in_design, .. } => (
                                    in_design.total_area_m2,
                                    in_design.compliance_pct,
                                    in_design.planned_fill_volume_bcm,
                                    in_design.actual_fill_volume_bcm,
                                ),
                            };
                            ui.label(&blk.block_name);
                            ui.monospace(fmt_ha(area_m2));
                            ui.monospace(fmt_pct(comp));
                            ui.monospace(fmt_bcm(plan_v));
                            ui.monospace(fmt_bcm(act_v));
                            ui.end_row();
                        }
                    });
            });
    }

    // Clickable Hotspots table (Zoom-to-Hotspot)
    let mut zoom_hotspot: Option<(f64, f64)> = None;
    if !summary.hotspots.is_empty() {
        ui.add_space(4.0);
        egui::CollapsingHeader::new(format!("Top Hotspots ({})", summary.hotspots.len()))
            .id_salt("pr_hotspots_hdr")
            .default_open(true)
            .show(ui, |ui| {
                Grid::new("pr_hotspots_grid")
                    .num_columns(5)
                    .striped(true)
                    .spacing([6.0, 4.0])
                    .show(ui, |ui| {
                        ui.strong("Jenis");
                        ui.strong("ΔZ (m)");
                        ui.strong("Easting");
                        ui.strong("Northing");
                        ui.strong("");
                        ui.end_row();

                        for (idx, h) in summary.hotspots.iter().enumerate() {
                            let (badge, color) = match h.kind {
                                HotspotKind::Overdig => ("OVERDIG", Color32::from_rgb(235, 85, 85)),
                                HotspotKind::Underdig => {
                                    ("UNDERDIG", Color32::from_rgb(80, 165, 240))
                                }
                                HotspotKind::Overfill => {
                                    ("OVERFILL", Color32::from_rgb(235, 85, 85))
                                }
                                HotspotKind::Underfill => {
                                    ("UNDERFILL", Color32::from_rgb(80, 165, 240))
                                }
                            };
                            ui.label(RichText::new(badge).color(color).strong());
                            ui.monospace(format!("{} m", fmt_id_dec(h.dz_m, 2)));
                            ui.monospace(format!("{:.1}", h.x));
                            ui.monospace(format!("{:.1}", h.y));
                            ui.push_id(idx, |ui| {
                                if ui.small_button("Zoom").clicked() {
                                    zoom_hotspot = Some((h.x, h.y));
                                }
                            });
                            ui.end_row();
                        }
                    });
            });
    }
    if let Some((e, n)) = zoom_hotspot {
        if let Err(err) = state.zoom_to_plan_review_hotspot(e, n) {
            state.last_error = Some(err.to_string());
        }
    }

    // 6. Export Section (4-file Report ZIP & 5-file Havvr Viewer ZIP + Custom Overlays + GPS opt-in)
    ui.add_space(6.0);
    let mut trigger_export: Option<(std::path::PathBuf, bool)> = None;
    let mut open_gps_settings = false;

    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.strong("Export Plan Review & Havvr Viewer");

        // Grouped 2D Custom Overlays selector (matches Layer Tree CAD groups, collapsed by default)
        ui.add_space(4.0);
        let enabled_overlay_count = state
            .volume
            .plan_review
            .overlays
            .iter()
            .filter(|o| o.enabled)
            .count();
        egui::CollapsingHeader::new(format!(
            "Lampiran Layer 2D (Custom Overlays) [{enabled_overlay_count} aktif]"
        ))
        .id_salt("pr_custom_overlays_hdr")
        .default_open(false)
        .show(ui, |ui| {
            let grouped_layers: Vec<(String, Vec<(String, String)>)> = state
                .ordered_cad_groups()
                .into_iter()
                .filter_map(|(group_name, indices)| {
                    let members: Vec<(String, String)> = indices
                        .into_iter()
                        .filter_map(|i| {
                            state
                                .boundaries
                                .get(i)
                                .map(|b| (b.id.clone(), b.name.clone()))
                        })
                        .collect();
                    if members.is_empty() {
                        None
                    } else {
                        Some((group_name, members))
                    }
                })
                .collect();

            if grouped_layers.is_empty() {
                ui.small(RichText::new("Belum ada CAD/boundary layer di Layer Tree.").weak());
            } else {
                for (group_idx, (group_name, members)) in grouped_layers.iter().enumerate() {
                    let active_in_group = members
                        .iter()
                        .filter(|(id, _)| {
                            state
                                .volume
                                .plan_review
                                .overlays
                                .iter()
                                .any(|o| o.boundary_layer_id == *id && o.enabled)
                        })
                        .count();
                    let group_label = if active_in_group > 0 {
                        format!("{group_name} ({active_in_group}/{})", members.len())
                    } else {
                        format!("{group_name} ({})", members.len())
                    };

                    egui::CollapsingHeader::new(group_label)
                        .id_salt(("pr_ov_group", group_name.as_str()))
                        .default_open(false)
                        .show(ui, |ui| {
                            Grid::new(format!("pr_overlays_grid_{group_idx}"))
                                .num_columns(2)
                                .striped(true)
                                .spacing([6.0, 4.0])
                                .show(ui, |ui| {
                                    for (layer_id, layer_name) in members {
                                        let Some(ov) = state
                                            .volume
                                            .plan_review
                                            .overlays
                                            .iter_mut()
                                            .find(|o| o.boundary_layer_id == *layer_id)
                                        else {
                                            continue;
                                        };
                                        ui.checkbox(&mut ov.enabled, layer_name);

                                        egui::ComboBox::from_id_salt((
                                            "pr_ov_dash",
                                            layer_id.as_str(),
                                        ))
                                        .width(82.0)
                                        .selected_text(dash_style_label(ov.dash))
                                        .show_ui(
                                            ui,
                                            |ui| {
                                                for style in [
                                                    OverlayDashStyle::Solid,
                                                    OverlayDashStyle::Dashed,
                                                    OverlayDashStyle::Dotted,
                                                    OverlayDashStyle::DashDot,
                                                ] {
                                                    ui.selectable_value(
                                                        &mut ov.dash,
                                                        style,
                                                        dash_style_label(style),
                                                    );
                                                }
                                            },
                                        );
                                        ui.end_row();

                                        if ov.enabled {
                                            ui.horizontal(|ui| {
                                                ui.add_space(16.0);
                                                ui.small(RichText::new("↳ Nama:").weak());
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut ov.custom_name)
                                                        .id_salt(("pr_ov_name", layer_id.as_str()))
                                                        .hint_text(layer_name.as_str())
                                                        .desired_width(135.0),
                                                );
                                            });
                                            ui.label("");
                                            ui.end_row();
                                        }
                                    }
                                });
                        });
                }
            }
        });

        // Grouped extra TIN surfaces for Havvr Viewer cross-section (collapsed by default)
        let core_surf_ids: [Option<&str>; 3] = [
            state.volume.plan_review.topo_prev_id.as_deref(),
            state.volume.plan_review.design_id.as_deref(),
            state.volume.plan_review.topo_actual_id.as_deref(),
        ];
        let is_core_surface = |id: &str| core_surf_ids.contains(&Some(id));
        let enabled_extra_surf_count = state
            .volume
            .plan_review
            .extra_surfaces
            .iter()
            .filter(|s| s.enabled && !is_core_surface(&s.surface_layer_id))
            .count();
        let grouped_extra_surfaces: Vec<(String, Vec<(String, String)>)> = state
            .ordered_surface_groups()
            .into_iter()
            .filter_map(|(group_name, indices)| {
                let members: Vec<(String, String)> = indices
                    .into_iter()
                    .filter_map(|i| {
                        state.surfaces.get(i).and_then(|s| {
                            if is_core_surface(&s.id) {
                                None
                            } else {
                                Some((s.id.clone(), s.name.clone()))
                            }
                        })
                    })
                    .collect();
                if members.is_empty() {
                    None
                } else {
                    Some((group_name, members))
                }
            })
            .collect();

        egui::CollapsingHeader::new(format!(
            "Lampiran Surface Section (Havvr) [{enabled_extra_surf_count} aktif]"
        ))
        .id_salt("pr_extra_surfaces_hdr")
        .default_open(false)
        .show(ui, |ui| {
            if grouped_extra_surfaces.is_empty() {
                ui.small(
                    RichText::new(
                        "Belum ada surface tambahan selain Topo Awal, Desain, dan Topo Akhir.",
                    )
                    .weak(),
                );
            } else {
                for (group_idx, (group_name, members)) in grouped_extra_surfaces.iter().enumerate()
                {
                    let active_in_group = members
                        .iter()
                        .filter(|(id, _)| {
                            state
                                .volume
                                .plan_review
                                .extra_surfaces
                                .iter()
                                .any(|s| s.surface_layer_id == *id && s.enabled)
                        })
                        .count();
                    let group_label = if active_in_group > 0 {
                        format!("{group_name} ({active_in_group}/{})", members.len())
                    } else {
                        format!("{group_name} ({})", members.len())
                    };

                    egui::CollapsingHeader::new(group_label)
                        .id_salt(("pr_extra_surf_group", group_name.as_str()))
                        .default_open(false)
                        .show(ui, |ui| {
                            Grid::new(format!("pr_extra_surfaces_grid_{group_idx}"))
                                .num_columns(3)
                                .striped(true)
                                .spacing([6.0, 4.0])
                                .show(ui, |ui| {
                                    for (surf_id, surf_name) in members {
                                        let Some(sel) = state
                                            .volume
                                            .plan_review
                                            .extra_surfaces
                                            .iter_mut()
                                            .find(|s| s.surface_layer_id == *surf_id)
                                        else {
                                            continue;
                                        };
                                        ui.checkbox(&mut sel.enabled, surf_name);

                                        let mut rgb = hex_to_srgb_u8(&sel.color_hex);
                                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                                            sel.color_hex = format!(
                                                "#{:02X}{:02X}{:02X}",
                                                rgb[0], rgb[1], rgb[2]
                                            );
                                        }

                                        egui::ComboBox::from_id_salt((
                                            "pr_extra_surf_dash",
                                            surf_id.as_str(),
                                        ))
                                        .width(82.0)
                                        .selected_text(dash_style_label(sel.dash))
                                        .show_ui(
                                            ui,
                                            |ui| {
                                                for style in [
                                                    OverlayDashStyle::Solid,
                                                    OverlayDashStyle::Dashed,
                                                    OverlayDashStyle::Dotted,
                                                    OverlayDashStyle::DashDot,
                                                ] {
                                                    ui.selectable_value(
                                                        &mut sel.dash,
                                                        style,
                                                        dash_style_label(style),
                                                    );
                                                }
                                            },
                                        );
                                        ui.end_row();
                                    }
                                });
                        });
                }
            }
        });

        ui.add_space(4.0);
        let mut include_gps = state.volume.plan_review.include_gps;
        let mut selected_preset = state.volume.plan_review.selected_gps_preset.clone();
        open_gps_settings =
            show_gps_calibration_selector(ui, state, "pr", &mut include_gps, &mut selected_preset);
        state.volume.plan_review.include_gps = include_gps;
        state.volume.plan_review.selected_gps_preset = selected_preset;

        ui.add_space(4.0);
        let week_label = state.volume.plan_review.week_label.clone();

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Export Laporan (.zip)"))
                .clicked()
            {
                let default_name = suggest_plan_review_zip_filename(&week_label, false);
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Export Laporan Plan Review (4-file ZIP)")
                    .set_file_name(&default_name)
                    .add_filter("ZIP Archive", &["zip"]);
                if let Some(dir) = state.resolve_export_directory(ExportCategory::CadDxf) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(path) = dialog.save_file() {
                    trigger_export = Some((path, false));
                }
            }

            if ui
                .add_enabled(!busy, egui::Button::new("Export Havvr Viewer (.zip)"))
                .clicked()
            {
                let default_name = suggest_plan_review_zip_filename(&week_label, include_gps);
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Export Paket Havvr Android Viewer (5-file ZIP)")
                    .set_file_name(&default_name)
                    .add_filter("ZIP Archive", &["zip"]);
                if let Some(dir) = state.resolve_export_directory(ExportCategory::CadDxf) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(path) = dialog.save_file() {
                    trigger_export = Some((path, true));
                }
            }
        });

        if let Some(ref info) = state.volume.plan_review.last_export_info {
            ui.add_space(4.0);
            ui.small(RichText::new(info).color(Color32::from_rgb(130, 210, 160)));
        }
    });

    if open_gps_settings {
        state.open_project_settings_at_tab(ProjectSettingsTab::GpsCalibration);
    }

    if let Some((path, include_viewer)) = trigger_export {
        if let Err(err) = state.dispatch_export_plan_review_zip(path, include_viewer) {
            state.last_error = Some(err.to_string());
        }
    }
}

fn show_plan_review_kpis(ui: &mut egui::Ui, summary: &PlanReviewSummaryReport) {
    match summary.totals {
        PlanReviewZoneMetrics::Cut {
            in_design,
            out_of_design,
        } => {
            ui.add_space(4.0);
            ui.strong("Dalam Desain (Cut-Only)");
            Grid::new("pr_kpi_cut_in")
                .num_columns(2)
                .striped(true)
                .spacing([12.0, 3.0])
                .show(ui, |ui| {
                    metric_row(ui, "Compliance", &fmt_pct(in_design.compliance_pct));
                    metric_row(
                        ui,
                        "Luas Total / On-Design",
                        &format!(
                            "{} / {}",
                            fmt_ha(in_design.total_area_m2),
                            fmt_ha(in_design.on_design_area_m2)
                        ),
                    );
                    metric_row(
                        ui,
                        "Luas Overdig / Underdig",
                        &format!(
                            "{} / {}",
                            fmt_ha(in_design.overdig_area_m2),
                            fmt_ha(in_design.underdig_area_m2)
                        ),
                    );
                    metric_row(
                        ui,
                        "Plan Cut / Actual Cut",
                        &format!(
                            "{} / {}",
                            fmt_bcm(in_design.planned_cut_volume_bcm),
                            fmt_bcm(in_design.actual_cut_volume_bcm)
                        ),
                    );
                    metric_row(
                        ui,
                        "Vol On-Design",
                        &fmt_bcm(in_design.on_design_volume_bcm),
                    );
                    metric_row(
                        ui,
                        "Vol Overdig / Underdig",
                        &format!(
                            "{} / {}",
                            fmt_bcm(in_design.overdig_volume_bcm),
                            fmt_bcm(in_design.underdig_volume_bcm)
                        ),
                    );
                });

            ui.add_space(4.0);
            ui.strong("Luar Desain");
            Grid::new("pr_kpi_cut_out")
                .num_columns(2)
                .striped(true)
                .spacing([12.0, 3.0])
                .show(ui, |ui| {
                    metric_row(
                        ui,
                        "Unplanned Overdig",
                        &format!(
                            "{} ({})",
                            fmt_bcm(out_of_design.unplanned_overdig_volume_bcm),
                            fmt_ha(out_of_design.unplanned_overdig_area_m2)
                        ),
                    );
                    metric_row(
                        ui,
                        "Out-of-Design Fill",
                        &format!(
                            "{} ({})",
                            fmt_bcm(out_of_design.out_of_design_fill_volume_bcm),
                            fmt_ha(out_of_design.out_of_design_fill_area_m2)
                        ),
                    );
                });
        }
        PlanReviewZoneMetrics::Fill {
            in_design,
            out_of_design,
        } => {
            ui.add_space(4.0);
            ui.strong("Dalam Desain (Fill-Only)");
            Grid::new("pr_kpi_fill_in")
                .num_columns(2)
                .striped(true)
                .spacing([12.0, 3.0])
                .show(ui, |ui| {
                    metric_row(ui, "Compliance", &fmt_pct(in_design.compliance_pct));
                    metric_row(
                        ui,
                        "Luas Total / On-Design",
                        &format!(
                            "{} / {}",
                            fmt_ha(in_design.total_area_m2),
                            fmt_ha(in_design.on_design_area_m2)
                        ),
                    );
                    metric_row(
                        ui,
                        "Luas Overfill / Underfill",
                        &format!(
                            "{} / {}",
                            fmt_ha(in_design.overfill_area_m2),
                            fmt_ha(in_design.underfill_area_m2)
                        ),
                    );
                    metric_row(
                        ui,
                        "Plan Fill / Actual Fill",
                        &format!(
                            "{} / {}",
                            fmt_bcm(in_design.planned_fill_volume_bcm),
                            fmt_bcm(in_design.actual_fill_volume_bcm)
                        ),
                    );
                    metric_row(
                        ui,
                        "Vol On-Design",
                        &fmt_bcm(in_design.on_design_volume_bcm),
                    );
                    metric_row(
                        ui,
                        "Vol Overfill / Underfill",
                        &format!(
                            "{} / {}",
                            fmt_bcm(in_design.overfill_volume_bcm),
                            fmt_bcm(in_design.underfill_volume_bcm)
                        ),
                    );
                });

            ui.add_space(4.0);
            ui.strong("Luar Desain");
            Grid::new("pr_kpi_fill_out")
                .num_columns(2)
                .striped(true)
                .spacing([12.0, 3.0])
                .show(ui, |ui| {
                    metric_row(
                        ui,
                        "Unplanned Fill",
                        &format!(
                            "{} ({})",
                            fmt_bcm(out_of_design.unplanned_fill_volume_bcm),
                            fmt_ha(out_of_design.unplanned_fill_area_m2)
                        ),
                    );
                    metric_row(
                        ui,
                        "Unchanged Area",
                        &fmt_ha(out_of_design.unchanged_area_m2),
                    );
                });
        }
    }
}
