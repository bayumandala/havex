//! Interactive Volume Cut/Fill, Multi-Seam Stripping Ratio, and Overdig/Underdig panel
//! (Milestone 5.2).
//!
//! Dispatches exact `f64` TIN-to-TIN calculations onto the background `rayon` worker
//! (`DEC-001`, `DEC-002`, `DEC-007`, `DEC-008`) and formats `Option<f64>` SR using
//! `havex_domain::format_sr` (`"N/A"` when coal tonnage is zero).

use crate::state::{AppState, VolumeCalcTab};
use egui::{Color32, Grid, RichText, ScrollArea};
use havex_domain::format_sr;
use havex_geom::SeamWarningSeverity;

/// Render the Volume / Multi-Seam SR / Overdig dock panel.
pub fn show_volume_panel(ui: &mut egui::Ui, state: &mut AppState) {
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(
            &mut state.volume.active_tab,
            VolumeCalcTab::CutFill,
            "Cut / Fill",
        );
        ui.selectable_value(
            &mut state.volume.active_tab,
            VolumeCalcTab::MultiSeamSr,
            "Multi-Seam SR",
        );
        ui.selectable_value(
            &mut state.volume.active_tab,
            VolumeCalcTab::Overdig,
            "Overdig (±τ)",
        );
    });
    ui.separator();

    let surf_options: Vec<(String, String)> = state
        .surfaces
        .iter()
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();
    let bnd_options: Vec<(String, String)> = state
        .boundaries
        .iter()
        .map(|b| (b.id.clone(), b.name.clone()))
        .collect();

    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| match state.volume.active_tab {
            VolumeCalcTab::CutFill => show_cut_fill_tab(ui, state, &surf_options, &bnd_options),
            VolumeCalcTab::MultiSeamSr => {
                show_multi_seam_tab(ui, state, &surf_options, &bnd_options)
            }
            VolumeCalcTab::Overdig => show_overdig_tab(ui, state, &surf_options, &bnd_options),
        });
}

fn show_cut_fill_tab(
    ui: &mut egui::Ui,
    state: &mut AppState,
    surf_options: &[(String, String)],
    bnd_options: &[(String, String)],
) {
    Grid::new("vol_cut_fill_inputs")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Top Surface:");
            option_combo(
                ui,
                "cf_top_combo",
                &mut state.volume.cut_fill_top_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Bottom Surface:");
            option_combo(
                ui,
                "cf_bot_combo",
                &mut state.volume.cut_fill_bottom_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Boundary (opt):");
            option_combo(
                ui,
                "cf_bnd_combo",
                &mut state.volume.cut_fill_boundary_id,
                bnd_options,
                "(Full Overlap)",
            );
            ui.end_row();
        });

    ui.add_space(6.0);
    let busy = state.worker.is_busy();
    if ui
        .add_enabled(!busy, egui::Button::new("Compute Exact Cut/Fill"))
        .clicked()
    {
        if let Err(err) = state.dispatch_cut_fill() {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(ref disp) = state.volume.last_cut_fill {
        ui.separator();
        ui.strong(format!(
            "Result: {} vs {} ({:.1} ms)",
            disp.top_name, disp.bottom_name, disp.elapsed_ms
        ));
        let r = &disp.result;
        Grid::new("vol_cut_fill_result")
            .num_columns(2)
            .striped(true)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                metric_row(ui, "Cut Volume", &format!("{:.3} BCM", r.cut_volume_bcm));
                metric_row(ui, "Fill Volume", &format!("{:.3} BCM", r.fill_volume_bcm));
                metric_row(ui, "Net Volume", &format!("{:+.3} BCM", r.net_volume_bcm));
                metric_row(ui, "Cut Area", &format!("{:.2} m²", r.cut_area_m2));
                metric_row(ui, "Fill Area", &format!("{:.2} m²", r.fill_area_m2));
                metric_row(
                    ui,
                    "Coplanar Area",
                    &format!("{:.2} m²", r.coplanar_area_m2),
                );
                metric_row(ui, "Covered Area", &format!("{:.2} m²", r.covered_area_m2));
                if let Some(ba) = r.boundary_area_m2 {
                    metric_row(ui, "Boundary Area", &format!("{ba:.2} m²"));
                }
                metric_row(
                    ui,
                    "Uncovered Area",
                    &format!("{:.2} m²", r.uncovered_area_m2),
                );
            });
    }
}

fn show_multi_seam_tab(
    ui: &mut egui::Ui,
    state: &mut AppState,
    surf_options: &[(String, String)],
    bnd_options: &[(String, String)],
) {
    Grid::new("vol_sr_inputs")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Topo Surface:");
            option_combo(
                ui,
                "sr_topo_combo",
                &mut state.volume.sr_topo_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Pit Base Surface:");
            option_combo(
                ui,
                "sr_base_combo",
                &mut state.volume.sr_pit_base_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Boundary (opt):");
            option_combo(
                ui,
                "sr_bnd_combo",
                &mut state.volume.sr_boundary_id,
                bnd_options,
                "(Full Overlap)",
            );
            ui.end_row();
        });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.strong("Coal Seams (Top → Bottom):");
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
                ui.add(egui::TextEdit::singleline(&mut row.name).desired_width(92.0));
                if idx > 0 && ui.small_button("↑").clicked() {
                    move_up_idx = Some(idx);
                }
                if idx + 1 < seam_len && ui.small_button("↓").clicked() {
                    move_down_idx = Some(idx);
                }
                if ui.small_button("×").clicked() {
                    remove_idx = Some(idx);
                }
            });

            Grid::new(format!("sr_seam_grid_{idx}"))
                .num_columns(2)
                .spacing([6.0, 4.0])
                .show(ui, |ui| {
                    ui.label("Roof:");
                    option_combo(
                        ui,
                        &format!("sr_roof_{idx}"),
                        &mut row.roof_layer_id,
                        surf_options,
                        "(Select)",
                    );
                    ui.end_row();

                    ui.label("Floor:");
                    option_combo(
                        ui,
                        &format!("sr_floor_{idx}"),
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
                        .suffix(" t/m³"),
                );
                ui.label("Rec:");
                ui.add(
                    egui::DragValue::new(&mut row.recovery)
                        .speed(0.01)
                        .range(0.01..=1.0),
                );
                ui.label("CoT:");
                ui.add(
                    egui::DragValue::new(&mut row.cot_m)
                        .speed(0.05)
                        .range(0.0..=50.0)
                        .suffix(" m"),
                );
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

    ui.add_space(6.0);
    let busy = state.worker.is_busy();
    if ui
        .add_enabled(!busy, egui::Button::new("Compute Multi-Seam SR"))
        .clicked()
    {
        if let Err(err) = state.dispatch_multi_seam_sr() {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(ref disp) = state.volume.last_multi_seam {
        let r = &disp.result;
        ui.separator();
        ui.strong(format!(
            "Multi-Seam SR: {} → {} ({:.1} ms)",
            disp.topo_name, disp.pit_base_name, disp.elapsed_ms
        ));

        let sr_text = format_sr(r.stripping_ratio);
        Grid::new("vol_sr_summary")
            .num_columns(2)
            .striped(true)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                metric_row(
                    ui,
                    "Stripping Ratio",
                    &if r.stripping_ratio.is_some() {
                        format!("{sr_text} BCM/ton")
                    } else {
                        sr_text.clone()
                    },
                );
                metric_row(
                    ui,
                    "Total Excavation (Cut)",
                    &format!("{:.3} BCM", r.total_excavation_bcm),
                );
                metric_row(ui, "Waste (OB + IB)", &format!("{:.3} BCM", r.waste_bcm));
                metric_row(
                    ui,
                    "Total Coal Volume",
                    &format!("{:.3} BCM", r.total_coal_bcm),
                );
                metric_row(
                    ui,
                    "Total Coal Tonnage",
                    &format!("{:.3} MT", r.total_coal_ton),
                );
                metric_row(
                    ui,
                    "Cut Footprint Area",
                    &format!("{:.2} m²", r.cut_footprint_area_m2),
                );
                metric_row(
                    ui,
                    "Global Covered Area",
                    &format!("{:.2} m²", r.global_covered_area_m2),
                );
                metric_row(
                    ui,
                    "Global Uncovered Area",
                    &format!("{:.2} m²", r.global_uncovered_area_m2),
                );
            });

        if !r.seams.is_empty() {
            ui.add_space(6.0);
            ui.strong("Per-Seam Breakdown:");
            for (idx, s) in r.seams.iter().enumerate() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.strong(format!(
                        "{} (SG {:.2}, Rec {:.2}, CoT {:.2} m)",
                        s.name, s.sg, s.recovery, s.cot
                    ));
                    Grid::new(format!("sr_res_seam_{idx}_{}", s.name))
                        .num_columns(2)
                        .spacing([10.0, 2.0])
                        .show(ui, |ui| {
                            metric_row(ui, "Coal Volume", &format!("{:.3} BCM", s.coal_volume_bcm));
                            metric_row(ui, "Coal Tonnage", &format!("{:.3} MT", s.coal_tonnage_mt));
                            metric_row(
                                ui,
                                "Below-CoT (→ Waste)",
                                &format!("{:.3} BCM", s.below_cot_volume_bcm),
                            );
                            metric_row(
                                ui,
                                "Seam Covered Area",
                                &format!("{:.2} m²", s.seam_covered_area_m2),
                            );
                            metric_row(
                                ui,
                                "Seam Uncovered Area",
                                &format!("{:.2} m²", s.seam_uncovered_area_m2),
                            );
                            if s.inverted_area_m2 > 0.0 {
                                metric_row(
                                    ui,
                                    "Inverted Area",
                                    &format!("{:.2} m²", s.inverted_area_m2),
                                );
                            }
                            if s.overlap_clamped_area_m2 > 0.0 {
                                metric_row(
                                    ui,
                                    "Overlap Clamped",
                                    &format!("{:.2} m²", s.overlap_clamped_area_m2),
                                );
                            }
                        });
                });
            }
        }

        if !r.warnings.is_empty() {
            ui.add_space(6.0);
            ui.strong("Engineering Warnings:");
            for w in &r.warnings {
                let (tag, color) = match w.severity {
                    SeamWarningSeverity::HardWarning => {
                        ("[HARD WARNING]", Color32::from_rgb(245, 105, 105))
                    }
                    SeamWarningSeverity::Warning => ("[WARNING]", Color32::from_rgb(242, 195, 78)),
                };
                ui.label(
                    RichText::new(format!(
                        "{tag} {} ({}): {} (area {:.2} m²)",
                        w.code, w.seam_name, w.message, w.affected_area_m2
                    ))
                    .color(color),
                );
            }
        }
    }
}

fn show_overdig_tab(
    ui: &mut egui::Ui,
    state: &mut AppState,
    surf_options: &[(String, String)],
    bnd_options: &[(String, String)],
) {
    Grid::new("vol_overdig_inputs")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Actual Surface:");
            option_combo(
                ui,
                "od_actual_combo",
                &mut state.volume.overdig_actual_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Design Surface:");
            option_combo(
                ui,
                "od_design_combo",
                &mut state.volume.overdig_design_id,
                surf_options,
                "(Select)",
            );
            ui.end_row();

            ui.label("Tolerance (±τ):");
            ui.add(
                egui::DragValue::new(&mut state.volume.overdig_tolerance_m)
                    .speed(0.01)
                    .range(0.0..=20.0)
                    .suffix(" m"),
            );
            ui.end_row();

            ui.label("Boundary (opt):");
            option_combo(
                ui,
                "od_bnd_combo",
                &mut state.volume.overdig_boundary_id,
                bnd_options,
                "(Full Overlap)",
            );
            ui.end_row();
        });

    ui.add_space(6.0);
    let busy = state.worker.is_busy();
    if ui
        .add_enabled(!busy, egui::Button::new("Compute Overdig / Underdig"))
        .clicked()
    {
        if let Err(err) = state.dispatch_overdig() {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(ref disp) = state.volume.last_overdig {
        let r = &disp.result;
        ui.separator();
        ui.strong(format!(
            "Overdig/Underdig: {} vs {} (±{:.3} m, {:.1} ms)",
            disp.actual_name, disp.design_name, r.tolerance_m, disp.elapsed_ms
        ));
        ui.small("Convention: dZ = Z_actual - Z_design (negative = Overdig, positive = Underdig)");

        Grid::new("vol_overdig_result")
            .num_columns(2)
            .striped(true)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                metric_row(
                    ui,
                    "Overdig Vol (dZ < -τ)",
                    &format!("{:.3} BCM", r.overdig_volume_bcm),
                );
                metric_row(
                    ui,
                    "Overdig Excess (> τ)",
                    &format!("{:.3} BCM", r.overdig_excess_beyond_tol_bcm),
                );
                metric_row(ui, "Overdig Area", &format!("{:.2} m²", r.overdig_area_m2));
                metric_row(
                    ui,
                    "On-Grade Area (|dZ| ≤ τ)",
                    &format!("{:.2} m²", r.on_grade_area_m2),
                );
                metric_row(
                    ui,
                    "On-Grade Net Vol",
                    &format!("{:+.3} BCM", r.on_grade_net_volume_bcm),
                );
                metric_row(
                    ui,
                    "Underdig Vol (dZ > +τ)",
                    &format!("{:.3} BCM", r.underdig_volume_bcm),
                );
                metric_row(
                    ui,
                    "Underdig Excess (> τ)",
                    &format!("{:.3} BCM", r.underdig_excess_beyond_tol_bcm),
                );
                metric_row(
                    ui,
                    "Underdig Area",
                    &format!("{:.2} m²", r.underdig_area_m2),
                );
                metric_row(ui, "Covered Area", &format!("{:.2} m²", r.covered_area_m2));
                metric_row(
                    ui,
                    "Uncovered Area",
                    &format!("{:.2} m²", r.uncovered_area_m2),
                );
                if let (Some(lo), Some(hi), Some(mean)) = (r.min_dz_m, r.max_dz_m, r.mean_dz_m) {
                    metric_row(
                        ui,
                        "dZ Min / Mean / Max",
                        &format!("{lo:+.3} / {mean:+.3} / {hi:+.3} m"),
                    );
                }
            });
    }
}

fn option_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    selected: &mut Option<String>,
    options: &[(String, String)],
    none_label: &str,
) {
    let text = selected
        .as_deref()
        .and_then(|sid| options.iter().find(|(id, _)| id == sid))
        .map(|(_, n)| n.as_str())
        .unwrap_or(none_label);
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(text)
        .width(150.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, none_label);
            for (id, name) in options {
                ui.selectable_value(selected, Some(id.clone()), name);
            }
        });
}

fn metric_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(label);
    ui.monospace(value);
    ui.end_row();
}
