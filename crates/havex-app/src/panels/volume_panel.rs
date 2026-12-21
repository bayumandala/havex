//! Interactive Volume Cut/Fill, Multi-Seam Stripping Ratio, and Overdig/Underdig panel
//! (Milestone 5.2 + manual per-polygon boundary picking).
//!
//! Dispatches exact `f64` TIN-to-TIN calculations onto the background `rayon` worker
//! (`DEC-001`, `DEC-002`, `DEC-007`, `DEC-008`) and formats `Option<f64>` SR using
//! `havex_domain::format_sr` (`"N/A"` when coal tonnage is zero).

use crate::state::{hex_to_srgb_u8, AppState, InteractionMode, ProjectSettingsTab, VolumeCalcTab};
use egui::{Color32, Grid, RichText, ScrollArea};
use havex_domain::{
    OverlayDashStyle, PlanReviewSummaryReport, PlanReviewZoneMetrics, UnitSettings,
};
use havex_geom::{
    HotspotKind, MultiSeamGeomResult, OverdigGeomResult, PlanReviewMode, SeamWarningSeverity,
    TinVolumeResult,
};
use havex_io::{
    fmt_bcm, fmt_ha, fmt_id_dec, fmt_pct, suggest_plan_review_zip_filename, ExportCategory,
};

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
        ui.selectable_value(
            &mut state.volume.active_tab,
            VolumeCalcTab::PlanReview,
            "Plan Review",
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
        .show(ui, |ui| match state.volume.active_tab {
            VolumeCalcTab::CutFill => show_cut_fill_tab(ui, state, &surf_options),
            VolumeCalcTab::MultiSeamSr => show_multi_seam_tab(ui, state, &surf_options),
            VolumeCalcTab::Overdig => show_overdig_tab(ui, state, &surf_options),
            VolumeCalcTab::PlanReview => show_plan_review_tab(ui, state, &surf_options),
        });
}

fn show_boundary_calc_section(ui: &mut egui::Ui, state: &mut AppState, tab: VolumeCalcTab) {
    let tab_tag = match tab {
        VolumeCalcTab::CutFill => "cf",
        VolumeCalcTab::MultiSeamSr => "sr",
        VolumeCalcTab::Overdig => "od",
        VolumeCalcTab::PlanReview => "pr",
    };

    ui.add_space(4.0);
    let enabled = state.volume.boundaries_for_tab(tab).enabled;
    if !enabled {
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Add Boundary Calculation").clicked() {
                state.volume.boundaries_for_tab_mut(tab).enabled = true;
            }
            ui.small(RichText::new("(Full Overlap)").weak());
        });
        return;
    }

    let is_picking_this = matches!(
        state.interaction_mode,
        InteractionMode::PickVolumeBoundary { tab: active, .. } if active == tab
    );
    let is_drawing_box_this = matches!(
        state.interaction_mode,
        InteractionMode::DrawVolumeBoundaryBox { tab: active } if active == tab
    );
    let has_visible_boundaries = state
        .boundaries
        .iter()
        .any(|b| b.visible && !b.features.is_empty());
    let multi_layer = state.boundaries.len() > 1;
    let layer_names: Vec<(String, String)> = state
        .boundaries
        .iter()
        .map(|b| (b.id.clone(), b.name.clone()))
        .collect();

    let mut remove_idx: Option<usize> = None;
    let mut clear_all = false;
    let mut disable_section = false;
    let mut start_pick = false;
    let mut cancel_pick = false;
    let mut start_draw_box = false;
    let mut cancel_draw_box = false;

    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Boundary Calculation");
            if is_picking_this {
                if ui
                    .button(
                        RichText::new("Picking... (Enter / Esc)")
                            .color(Color32::from_rgb(0, 235, 210)),
                    )
                    .clicked()
                {
                    cancel_pick = true;
                }
            } else if ui
                .add_enabled(
                    has_visible_boundaries,
                    egui::Button::new("Pick Polygons"),
                )
                .on_disabled_hover_text(
                    "Load and show at least one CAD layer with closed polygons first",
                )
                .clicked()
            {
                start_pick = true;
            }

            if is_drawing_box_this {
                if ui
                    .button(
                        RichText::new("Drawing Box... (Esc)")
                            .color(Color32::from_rgb(255, 200, 64)),
                    )
                    .clicked()
                {
                    cancel_draw_box = true;
                }
            } else if ui
                .button("Draw Box")
                .on_hover_text("Click-drag a rectangular boundary directly in the 3D viewport")
                .clicked()
            {
                start_draw_box = true;
            }

            if !state.volume.boundaries_for_tab(tab).entries.is_empty()
                && ui.small_button("Clear").clicked()
            {
                clear_all = true;
            }
            if ui.small_button("× Remove").clicked() {
                disable_section = true;
            }
        });

        let entries = &mut state.volume.boundaries_for_tab_mut(tab).entries;
        if entries.is_empty() {
            ui.small(
                RichText::new(
                    "Click 'Pick Polygons' to select CAD polygons, or 'Draw Box' to drag a rectangle in the 3D viewport.",
                )
                .weak(),
            );
        } else {
            ui.add_space(4.0);
            Grid::new(format!("vol_bnd_list_{tab_tag}"))
                .num_columns(3)
                .striped(true)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.strong("ID");
                    ui.strong("Name");
                    ui.label("");
                    ui.end_row();

                    for (idx, entry) in entries.iter_mut().enumerate() {
                        let id_label = if entry.custom_polygon.is_some() {
                            format!("Box #{}", entry.feature_id)
                        } else if multi_layer {
                            let lname = layer_names
                                .iter()
                                .find(|(id, _)| id == &entry.boundary_layer_id)
                                .map(|(_, n)| n.as_str())
                                .unwrap_or("Layer");
                            format!("{lname} #{}", entry.feature_id)
                        } else {
                            format!("#{}", entry.feature_id)
                        };
                        ui.monospace(id_label);
                        ui.add(
                            egui::TextEdit::singleline(&mut entry.name)
                                .desired_width(140.0)
                                .hint_text("Polygon name"),
                        );
                        if ui.small_button("×").clicked() {
                            remove_idx = Some(idx);
                        }
                        ui.end_row();
                    }
                });
        }
    });

    if let Some(i) = remove_idx {
        let entries = &mut state.volume.boundaries_for_tab_mut(tab).entries;
        if i < entries.len() {
            entries.remove(i);
        }
    }
    if clear_all {
        state.volume.boundaries_for_tab_mut(tab).entries.clear();
    }
    if disable_section {
        let cfg = state.volume.boundaries_for_tab_mut(tab);
        cfg.enabled = false;
        cfg.entries.clear();
        if is_picking_this {
            state.cancel_pick_volume_boundary();
        }
        if is_drawing_box_this {
            state.cancel_draw_volume_boundary_box();
        }
    } else if cancel_pick {
        state.cancel_pick_volume_boundary();
    } else if start_pick {
        if let Err(err) = state.begin_pick_volume_boundary(tab) {
            state.last_error = Some(err.to_string());
        }
    } else if cancel_draw_box {
        state.cancel_draw_volume_boundary_box();
    } else if start_draw_box {
        state.begin_draw_volume_boundary_box(tab);
    }

    let overlaps = state.detect_volume_boundary_overlaps(tab);
    show_overlap_warnings(ui, &overlaps);
}

fn show_overlap_warnings(ui: &mut egui::Ui, warnings: &[String]) {
    if warnings.is_empty() {
        return;
    }
    ui.add_space(4.0);
    let amber = Color32::from_rgb(242, 185, 65);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.colored_label(
            amber,
            "Warning: Overlapping boundary polygons detected (all polygons will still be calculated):",
        );
        for w in warnings {
            ui.colored_label(amber, format!("  • {w}"));
        }
    });
}

fn show_cut_fill_tab(ui: &mut egui::Ui, state: &mut AppState, surf_options: &[(String, String)]) {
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
        });

    show_boundary_calc_section(ui, state, VolumeCalcTab::CutFill);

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
        show_overlap_warnings(ui, &disp.overlap_warnings);

        let is_per_polygon =
            disp.rows.len() > 1 || disp.rows.first().is_some_and(|r| r.feature_id.is_some());

        if is_per_polygon {
            for (idx, row) in disp.rows.iter().enumerate() {
                ui.add_space(4.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    let header = match row.feature_id {
                        Some(fid) => format!("{} (#{fid})", row.name),
                        None => row.name.clone(),
                    };
                    ui.strong(header);
                    show_cut_fill_metrics(
                        ui,
                        &format!("vol_cf_row_{idx}"),
                        &row.result,
                        &state.project_settings.units,
                    );
                });
            }
            if disp.rows.len() > 1 {
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    let note = if disp.overlap_warnings.is_empty() {
                        format!("Total (Sum of {} Polygons)", disp.rows.len())
                    } else {
                        format!(
                            "Total (Arithmetic Sum of {} Polygons — includes overlap)",
                            disp.rows.len()
                        )
                    };
                    ui.strong(note);
                    show_cut_fill_metrics(
                        ui,
                        "vol_cf_total",
                        &disp.result,
                        &state.project_settings.units,
                    );
                });
            }
        } else {
            show_cut_fill_metrics(
                ui,
                "vol_cut_fill_result",
                &disp.result,
                &state.project_settings.units,
            );
        }
    }
}

fn show_cut_fill_metrics(
    ui: &mut egui::Ui,
    grid_id: &str,
    r: &TinVolumeResult,
    units: &UnitSettings,
) {
    Grid::new(grid_id)
        .num_columns(2)
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            metric_row(ui, "Cut Volume", &units.format_volume(r.cut_volume_bcm));
            metric_row(ui, "Fill Volume", &units.format_volume(r.fill_volume_bcm));
            metric_row(
                ui,
                "Net Volume",
                &units.format_volume_signed(r.net_volume_bcm),
            );
            metric_row(ui, "Cut Area", &units.format_area(r.cut_area_m2));
            metric_row(ui, "Fill Area", &units.format_area(r.fill_area_m2));
            metric_row(ui, "Coplanar Area", &units.format_area(r.coplanar_area_m2));
            metric_row(ui, "Covered Area", &units.format_area(r.covered_area_m2));
            if let Some(ba) = r.boundary_area_m2 {
                metric_row(ui, "Boundary Area", &units.format_area(ba));
            }
            metric_row(
                ui,
                "Uncovered Area",
                &units.format_area(r.uncovered_area_m2),
            );
        });
    if let Some(ba) = r.boundary_area_m2 {
        if r.covered_area_m2 > ba + 1e-2 {
            ui.add_space(4.0);
            ui.colored_label(
                Color32::from_rgb(240, 170, 60),
                format!(
                    "Warning: Covered Area ({}) > Boundary Area ({}) — overlapping 2D triangles detected in input surface TIN.",
                    units.format_area(r.covered_area_m2),
                    units.format_area(ba),
                ),
            );
        }
    }
}

fn show_multi_seam_tab(ui: &mut egui::Ui, state: &mut AppState, surf_options: &[(String, String)]) {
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
        });

    show_boundary_calc_section(ui, state, VolumeCalcTab::MultiSeamSr);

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
        ui.separator();
        ui.strong(format!(
            "Multi-Seam SR: {} → {} ({:.1} ms)",
            disp.topo_name, disp.pit_base_name, disp.elapsed_ms
        ));
        show_overlap_warnings(ui, &disp.overlap_warnings);

        let is_per_polygon =
            disp.rows.len() > 1 || disp.rows.first().is_some_and(|r| r.feature_id.is_some());

        if is_per_polygon {
            for (idx, row) in disp.rows.iter().enumerate() {
                ui.add_space(4.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    let header = match row.feature_id {
                        Some(fid) => format!("{} (#{fid})", row.name),
                        None => row.name.clone(),
                    };
                    ui.strong(header);
                    show_multi_seam_metrics(
                        ui,
                        &format!("sr_row_{idx}"),
                        &row.result,
                        &state.project_settings.units,
                    );
                });
            }
            if disp.rows.len() > 1 {
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    let note = if disp.overlap_warnings.is_empty() {
                        format!("Total (Sum of {} Polygons)", disp.rows.len())
                    } else {
                        format!(
                            "Total (Arithmetic Sum of {} Polygons — includes overlap)",
                            disp.rows.len()
                        )
                    };
                    ui.strong(note);
                    show_multi_seam_metrics(
                        ui,
                        "sr_total",
                        &disp.result,
                        &state.project_settings.units,
                    );
                });
            }
        } else {
            show_multi_seam_metrics(
                ui,
                "vol_sr_summary",
                &disp.result,
                &state.project_settings.units,
            );
        }
    }
}

fn show_multi_seam_metrics(
    ui: &mut egui::Ui,
    id_prefix: &str,
    r: &MultiSeamGeomResult,
    units: &UnitSettings,
) {
    Grid::new(format!("{id_prefix}_summary"))
        .num_columns(2)
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            metric_row(ui, "Stripping Ratio", &units.format_sr(r.stripping_ratio));
            metric_row(
                ui,
                "Total Excavation (Cut)",
                &units.format_volume(r.total_excavation_bcm),
            );
            metric_row(ui, "Waste (OB + IB)", &units.format_volume(r.waste_bcm));
            metric_row(
                ui,
                "Total Coal Volume",
                &units.format_volume(r.total_coal_bcm),
            );
            metric_row(
                ui,
                "Total Coal Tonnage",
                &units.format_mass(r.total_coal_ton),
            );
            metric_row(
                ui,
                "Cut Footprint Area",
                &units.format_area(r.cut_footprint_area_m2),
            );
            metric_row(
                ui,
                "Global Covered Area",
                &units.format_area(r.global_covered_area_m2),
            );
            metric_row(
                ui,
                "Global Uncovered Area",
                &units.format_area(r.global_uncovered_area_m2),
            );
        });

    if !r.seams.is_empty() {
        ui.add_space(4.0);
        ui.strong("Per-Seam Breakdown:");
        for (idx, s) in r.seams.iter().enumerate() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.strong(format!(
                    "{} (SG {:.2}, Rec {:.2}, CoT {})",
                    s.name,
                    s.sg,
                    s.recovery,
                    units.format_length(s.cot)
                ));
                Grid::new(format!("{id_prefix}_seam_{idx}_{}", s.name))
                    .num_columns(2)
                    .spacing([10.0, 2.0])
                    .show(ui, |ui| {
                        metric_row(ui, "Coal Volume", &units.format_volume(s.coal_volume_bcm));
                        metric_row(ui, "Coal Tonnage", &units.format_mass(s.coal_tonnage_mt));
                        metric_row(
                            ui,
                            "Below-CoT (→ Waste)",
                            &units.format_volume(s.below_cot_volume_bcm),
                        );
                        metric_row(
                            ui,
                            "Seam Covered Area",
                            &units.format_area(s.seam_covered_area_m2),
                        );
                        metric_row(
                            ui,
                            "Seam Uncovered Area",
                            &units.format_area(s.seam_uncovered_area_m2),
                        );
                        if s.inverted_area_m2 > 0.0 {
                            metric_row(ui, "Inverted Area", &units.format_area(s.inverted_area_m2));
                        }
                        if s.overlap_clamped_area_m2 > 0.0 {
                            metric_row(
                                ui,
                                "Overlap Clamped",
                                &units.format_area(s.overlap_clamped_area_m2),
                            );
                        }
                    });
            });
        }
    }

    if !r.warnings.is_empty() {
        ui.add_space(4.0);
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
                    "{tag} {} ({}): {} (area {})",
                    w.code,
                    w.seam_name,
                    w.message,
                    units.format_area(w.affected_area_m2)
                ))
                .color(color),
            );
        }
    }
}

fn show_overdig_tab(ui: &mut egui::Ui, state: &mut AppState, surf_options: &[(String, String)]) {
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
        let units = &state.project_settings.units;
        ui.separator();
        ui.strong(format!(
            "Overdig/Underdig: {} vs {} (±{}, {:.1} ms)",
            disp.actual_name,
            disp.design_name,
            units.format_length(disp.result.tolerance_m),
            disp.elapsed_ms
        ));
        ui.small("Convention: dZ = Z_actual - Z_design (negative = Overdig, positive = Underdig)");
        show_overlap_warnings(ui, &disp.overlap_warnings);

        let is_per_polygon =
            disp.rows.len() > 1 || disp.rows.first().is_some_and(|r| r.feature_id.is_some());

        if is_per_polygon {
            for (idx, row) in disp.rows.iter().enumerate() {
                ui.add_space(4.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    let header = match row.feature_id {
                        Some(fid) => format!("{} (#{fid})", row.name),
                        None => row.name.clone(),
                    };
                    ui.strong(header);
                    show_overdig_metrics(ui, &format!("vol_od_row_{idx}"), &row.result, units);
                });
            }
            if disp.rows.len() > 1 {
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    let note = if disp.overlap_warnings.is_empty() {
                        format!("Total (Sum of {} Polygons)", disp.rows.len())
                    } else {
                        format!(
                            "Total (Arithmetic Sum of {} Polygons — includes overlap)",
                            disp.rows.len()
                        )
                    };
                    ui.strong(note);
                    show_overdig_metrics(ui, "vol_od_total", &disp.result, units);
                });
            }
        } else {
            show_overdig_metrics(ui, "vol_overdig_result", &disp.result, units);
        }
    }
}

fn show_overdig_metrics(
    ui: &mut egui::Ui,
    grid_id: &str,
    r: &OverdigGeomResult,
    units: &UnitSettings,
) {
    Grid::new(grid_id)
        .num_columns(2)
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            metric_row(
                ui,
                "Overdig Vol (dZ < -τ)",
                &units.format_volume(r.overdig_volume_bcm),
            );
            metric_row(
                ui,
                "Overdig Excess (> τ)",
                &units.format_volume(r.overdig_excess_beyond_tol_bcm),
            );
            metric_row(ui, "Overdig Area", &units.format_area(r.overdig_area_m2));
            metric_row(
                ui,
                "On-Grade Area (|dZ| ≤ τ)",
                &units.format_area(r.on_grade_area_m2),
            );
            metric_row(
                ui,
                "On-Grade Net Vol",
                &units.format_volume_signed(r.on_grade_net_volume_bcm),
            );
            metric_row(
                ui,
                "Underdig Vol (dZ > +τ)",
                &units.format_volume(r.underdig_volume_bcm),
            );
            metric_row(
                ui,
                "Underdig Excess (> τ)",
                &units.format_volume(r.underdig_excess_beyond_tol_bcm),
            );
            metric_row(ui, "Underdig Area", &units.format_area(r.underdig_area_m2));
            metric_row(ui, "Covered Area", &units.format_area(r.covered_area_m2));
            metric_row(
                ui,
                "Uncovered Area",
                &units.format_area(r.uncovered_area_m2),
            );
            if let (Some(lo), Some(hi), Some(mean)) = (r.min_dz_m, r.max_dz_m, r.mean_dz_m) {
                metric_row(
                    ui,
                    "dZ Min / Mean / Max",
                    &format!(
                        "{} / {} / {}",
                        units.format_length_signed(lo),
                        units.format_length_signed(mean),
                        units.format_length_signed(hi),
                    ),
                );
            }
        });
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

fn dash_style_label(dash: OverlayDashStyle) -> &'static str {
    match dash {
        OverlayDashStyle::Solid => "Solid",
        OverlayDashStyle::Dashed => "Dashed",
        OverlayDashStyle::Dotted => "Dotted",
        OverlayDashStyle::DashDot => "DashDot",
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

    // 6. Results Summary + Per-Block + Clickable Hotspots + Export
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
                                .num_columns(3)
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

                                        let mut rgb = hex_to_srgb_u8(&ov.color_hex);
                                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                                            ov.color_hex = format!(
                                                "#{:02X}{:02X}{:02X}",
                                                rgb[0], rgb[1], rgb[2]
                                            );
                                        }

                                        egui::ComboBox::from_id_salt((
                                            "pr_ov_dash",
                                            layer_id.as_str(),
                                        ))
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
                                        ui.end_row();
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
                for (group_idx, (group_name, members)) in grouped_extra_surfaces.iter().enumerate() {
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
                                        ui.end_row();
                                    }
                                });
                        });
                }
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(
                &mut state.volume.plan_review.include_gps,
                "Sertakan Kalibrasi GPS",
            );
            if ui.small_button("Project Settings → GPS").clicked() {
                open_gps_settings = true;
            }
        });

        if state.volume.plan_review.include_gps {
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
                if state.volume.plan_review.selected_gps_preset.is_none() {
                    state.volume.plan_review.selected_gps_preset = state
                        .gps_calibration
                        .presets
                        .active_preset
                        .clone()
                        .or_else(|| preset_names.first().cloned());
                }
                let current_name = state
                    .volume
                    .plan_review
                    .selected_gps_preset
                    .clone()
                    .unwrap_or_else(|| "(Pilih Preset)".to_string());
                ui.horizontal(|ui| {
                    ui.label("Preset GPS:");
                    egui::ComboBox::from_id_salt("pr_gps_preset_combo")
                        .width(150.0)
                        .selected_text(current_name)
                        .show_ui(ui, |ui| {
                            for name in &preset_names {
                                ui.selectable_value(
                                    &mut state.volume.plan_review.selected_gps_preset,
                                    Some(name.clone()),
                                    name,
                                );
                            }
                        });
                });
                if let Some(cal) = state.resolved_plan_review_gps() {
                    ui.small(format!(
                        "UTM {}{} | dx={:.3} m, dy={:.3} m (otomatis akhiran _gps.zip)",
                        cal.utm_zone, cal.hemisphere, cal.dx_m, cal.dy_m
                    ));
                }
            }
        }

        ui.add_space(4.0);
        let week_label = state.volume.plan_review.week_label.clone();
        let include_gps = state.volume.plan_review.include_gps;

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
