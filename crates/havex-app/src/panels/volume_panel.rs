//! Interactive Volume Cut/Fill, Multi-Seam Stripping Ratio, and Overdig/Underdig panel
//! (Milestone 5.2 + manual per-polygon boundary picking).
//!
//! Dispatches exact `f64` TIN-to-TIN calculations onto the background `rayon` worker
//! (`DEC-001`, `DEC-002`, `DEC-007`, `DEC-008`) and formats `Option<f64>` SR using
//! `havex_domain::format_sr` (`"N/A"` when coal tonnage is zero).

use crate::state::{AppState, CutFillDisplayResult, InteractionMode, VolumeCalcTab};
use crate::worker::{
    aggregate_cut_fill_rows, aggregate_multi_seam_rows, CutFillRowResult, MultiSeamRowResult,
};
use egui::{Color32, Grid, RichText, ScrollArea};
use havex_domain::UnitSettings;
use havex_geom::{MultiSeamGeomResult, OverdigGeomResult, SeamWarningSeverity, TinVolumeResult};
use havex_io::ExportCategory;

/// Formatted pairwise overlap volume breakdown for display in the Volume panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlapPairView {
    pub boundary_a: String,
    pub boundary_b: String,
    pub overlap_area: String,
    pub cut_volume: String,
    pub fill_volume: String,
    pub net_volume: String,
    pub cut_area: String,
    pub fill_area: String,
    pub coplanar_area: String,
    pub covered_area: String,
    pub uncovered_area: String,
}

/// Formatted total overlap difference (`Sum - Union`) breakdown for display in the Volume panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlapTotalView {
    pub excess_area: String,
    pub unique_overlap_area: String,
    pub cut_volume: String,
    pub fill_volume: String,
    pub net_volume: String,
    pub cut_area: String,
    pub fill_area: String,
    pub coplanar_area: String,
    pub covered_area: String,
    pub uncovered_area: String,
}

/// Display view model for the Cut/Fill overlap warning section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CutFillOverlapWarningView {
    /// No overlap present (or fewer than 2 boundaries): suppress overlap warning completely.
    None,
    /// Overlapping boundary pairs exist (`!pairs.is_empty()`).
    Overlaps {
        pairs: Vec<OverlapPairView>,
        total_difference: Box<OverlapTotalView>,
    },
    /// Overlap calculation failed with a non-fatal error message.
    Error {
        message: String,
        fallback_warnings: Vec<String>,
    },
}

/// Format a boundary index (`index_a` / `index_b`) to its corresponding boundary name and `feature_id`.
pub fn format_boundary_row_label(rows: &[CutFillRowResult], index: usize) -> String {
    let target_row = if rows.iter().any(|r| r.bench_label.is_some()) {
        let mut seen: Vec<(Option<u32>, &str)> = Vec::new();
        let mut matched: Option<&CutFillRowResult> = None;
        for row in rows {
            let key = (row.feature_id, row.name.as_str());
            if !seen.contains(&key) {
                if seen.len() == index {
                    matched = Some(row);
                    break;
                }
                seen.push(key);
            }
        }
        matched
    } else {
        rows.get(index)
    };
    match target_row {
        Some(row) => {
            let name = row.name.trim();
            match (name.is_empty(), row.feature_id) {
                (false, Some(fid)) => format!("{name} (#{fid})"),
                (false, None) => name.to_string(),
                (true, Some(fid)) => format!("#{fid}"),
                (true, None) => format!("Boundary #{}", index + 1),
            }
        }
        None => format!("Boundary #{}", index + 1),
    }
}

/// Build the formatted overlap warning view from precomputed Cut/Fill results and active `UnitSettings`.
///
/// Never performs geometry or overlap recomputation on the UI thread.
pub fn build_cut_fill_overlap_warning_view(
    disp: &CutFillDisplayResult,
    units: &UnitSettings,
) -> CutFillOverlapWarningView {
    if let Some(ref err) = disp.overlap_error {
        return CutFillOverlapWarningView::Error {
            message: err.clone(),
            fallback_warnings: disp.overlap_warnings.clone(),
        };
    }

    let Some(ref summary) = disp.overlap_summary else {
        return CutFillOverlapWarningView::None;
    };

    if summary.pairs.is_empty() {
        return CutFillOverlapWarningView::None;
    }

    let pairs = summary
        .pairs
        .iter()
        .map(|pair| OverlapPairView {
            boundary_a: format_boundary_row_label(&disp.rows, pair.index_a),
            boundary_b: format_boundary_row_label(&disp.rows, pair.index_b),
            overlap_area: units.format_area(pair.overlap_area_m2),
            cut_volume: units.format_volume(pair.cut_volume_bcm),
            fill_volume: units.format_volume(pair.fill_volume_bcm),
            net_volume: units.format_volume_signed(pair.net_volume_bcm),
            cut_area: units.format_area(pair.cut_area_m2),
            fill_area: units.format_area(pair.fill_area_m2),
            coplanar_area: units.format_area(pair.coplanar_area_m2),
            covered_area: units.format_area(pair.covered_area_m2),
            uncovered_area: units.format_area(pair.uncovered_area_m2),
        })
        .collect();

    let tot = summary.total_difference;
    let total_difference = OverlapTotalView {
        excess_area: units.format_area(tot.excess_area_m2),
        unique_overlap_area: units.format_area(tot.unique_overlap_area_m2),
        cut_volume: units.format_volume(tot.cut_volume_bcm),
        fill_volume: units.format_volume(tot.fill_volume_bcm),
        net_volume: units.format_volume_signed(tot.net_volume_bcm),
        cut_area: units.format_area(tot.cut_area_m2),
        fill_area: units.format_area(tot.fill_area_m2),
        coplanar_area: units.format_area(tot.coplanar_area_m2),
        covered_area: units.format_area(tot.covered_area_m2),
        uncovered_area: units.format_area(tot.uncovered_area_m2),
    };

    CutFillOverlapWarningView::Overlaps {
        pairs,
        total_difference: Box::new(total_difference),
    }
}

/// Render the Volume / Multi-Seam SR / Overdig results dock panel.
pub fn show_volume_panel(ui: &mut egui::Ui, state: &mut AppState) {
    if state.volume.active_tab == VolumeCalcTab::PlanReview {
        state.volume.active_tab = VolumeCalcTab::CutFill;
    }

    let has_active_result = match state.volume.active_tab {
        VolumeCalcTab::CutFill | VolumeCalcTab::PlanReview => state.volume.last_cut_fill.is_some(),
        VolumeCalcTab::MultiSeamSr => state.volume.last_multi_seam.is_some(),
        VolumeCalcTab::Overdig => state.volume.last_overdig.is_some(),
    };

    ui.horizontal_wrapped(|ui| {
        if ui
            .button("Setup...")
            .on_hover_text("Open floating Volume & SR Setup window")
            .clicked()
        {
            state.volume.setup_dialog_open = true;
        }
        ui.separator();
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
            "Overdig (+/-tau)",
        );

        if let Some(ref spec_name) = state.volume.active_spec_name {
            ui.separator();
            ui.small(
                RichText::new(format!("Spec: {spec_name}")).color(Color32::from_rgb(130, 195, 255)),
            );
        }

        ui.separator();
        if ui
            .add_enabled(has_active_result, egui::Button::new("Export CSV..."))
            .on_hover_text("Export active Volume / SR / Overdig results to CSV (reports/)")
            .clicked()
        {
            let (title, default_file) = match state.volume.active_tab {
                VolumeCalcTab::CutFill | VolumeCalcTab::PlanReview => {
                    ("Export Cut/Fill Volume Report (CSV)", "volume_cut_fill.csv")
                }
                VolumeCalcTab::MultiSeamSr => {
                    ("Export Multi-Seam SR Report (CSV)", "multi_seam_sr.csv")
                }
                VolumeCalcTab::Overdig => (
                    "Export Overdig/Underdig Report (CSV)",
                    "overdig_underdig.csv",
                ),
            };
            if let Some(path) = export_save_file_dialog(
                state,
                ExportCategory::ReportCsvOrExcel,
                title,
                default_file,
                "CSV",
                &["csv"],
            ) {
                match state.export_volume_report_csv(&path) {
                    Ok(()) => {
                        state.status_message =
                            format!("Exported volume report CSV to {}", path.display());
                        state.last_error = None;
                    }
                    Err(err) => {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
        }
    });
    ui.separator();

    ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| match state.volume.active_tab {
            VolumeCalcTab::CutFill | VolumeCalcTab::PlanReview => show_cut_fill_results(ui, state),
            VolumeCalcTab::MultiSeamSr => show_multi_seam_results(ui, state),
            VolumeCalcTab::Overdig => show_overdig_results(ui, state),
        });
}

fn export_save_file_dialog(
    state: &AppState,
    category: ExportCategory,
    title: &str,
    file_name: &str,
    filter_name: &str,
    exts: &[&str],
) -> Option<std::path::PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(file_name)
        .add_filter(filter_name, exts);
    if let Some(dir) = state.resolve_export_directory(category) {
        dialog = dialog.set_directory(dir);
    }
    dialog.save_file()
}

pub(crate) fn show_boundary_calc_section(
    ui: &mut egui::Ui,
    state: &mut AppState,
    tab: VolumeCalcTab,
) {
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
            if ui.small_button("Remove").clicked() {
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
            let name_width = (ui.available_width() - 180.0).max(110.0);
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
                            // Use min_size so egui::Grid expands the Name column beyond the header label width.
                            egui::TextEdit::singleline(&mut entry.name)
                                .desired_width(name_width)
                                .min_size(egui::vec2(name_width, 0.0))
                                .hint_text("Polygon name"),
                        );
                        if ui.small_button("x").clicked() {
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
            ui.colored_label(amber, format!("  - {w}"));
        }
    });
}

fn show_cut_fill_overlap_warning(
    ui: &mut egui::Ui,
    disp: &CutFillDisplayResult,
    units: &UnitSettings,
) {
    let view = build_cut_fill_overlap_warning_view(disp, units);
    let amber = Color32::from_rgb(242, 185, 65);

    match view {
        CutFillOverlapWarningView::None => {}
        CutFillOverlapWarningView::Error {
            message,
            fallback_warnings,
        } => {
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.colored_label(
                    amber,
                    format!("Warning: Boundary overlap volume check failed: {message}"),
                );
                for w in &fallback_warnings {
                    ui.colored_label(amber, format!("  - {w}"));
                }
            });
        }
        CutFillOverlapWarningView::Overlaps {
            pairs,
            total_difference,
        } => {
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.colored_label(
                    amber,
                    RichText::new("Warning: Overlapping Boundary Polygons Detected").strong(),
                );
                ui.small(
                    RichText::new(
                        "Per-polygon volumes and arithmetic sum include overlapping regions.",
                    )
                    .color(amber),
                );

                ui.add_space(4.0);
                ui.strong("Pairwise Overlap Breakdown");
                for (idx, pair) in pairs.iter().enumerate() {
                    ui.add_space(2.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.strong(format!("{} vs {}", pair.boundary_a, pair.boundary_b));
                        Grid::new(format!("vol_cf_overlap_pair_{idx}"))
                            .num_columns(2)
                            .striped(true)
                            .spacing([12.0, 2.0])
                            .show(ui, |ui| {
                                metric_row(ui, "Overlap Area", &pair.overlap_area);
                                metric_row(ui, "Cut Volume", &pair.cut_volume);
                                metric_row(ui, "Fill Volume", &pair.fill_volume);
                                metric_row(ui, "Net Volume", &pair.net_volume);
                                metric_row(ui, "Cut Area", &pair.cut_area);
                                metric_row(ui, "Fill Area", &pair.fill_area);
                                metric_row(ui, "Coplanar Area", &pair.coplanar_area);
                                metric_row(ui, "Covered Area", &pair.covered_area);
                                metric_row(ui, "Uncovered Area", &pair.uncovered_area);
                            });
                    });
                }

                ui.add_space(4.0);
                ui.strong("Total Overlap Difference (Sum - Union)");
                Grid::new("vol_cf_overlap_total_diff")
                    .num_columns(2)
                    .striped(true)
                    .spacing([12.0, 2.0])
                    .show(ui, |ui| {
                        metric_row(
                            ui,
                            "Excess Overlap Area (Sum - Union)",
                            &total_difference.excess_area,
                        );
                        metric_row(
                            ui,
                            "Unique Overlap Area",
                            &total_difference.unique_overlap_area,
                        );
                        metric_row(ui, "Cut Volume Diff", &total_difference.cut_volume);
                        metric_row(ui, "Fill Volume Diff", &total_difference.fill_volume);
                        metric_row(ui, "Net Volume Diff", &total_difference.net_volume);
                        metric_row(ui, "Cut Area Diff", &total_difference.cut_area);
                        metric_row(ui, "Fill Area Diff", &total_difference.fill_area);
                        metric_row(ui, "Coplanar Area Diff", &total_difference.coplanar_area);
                        metric_row(ui, "Covered Area Diff", &total_difference.covered_area);
                        metric_row(ui, "Uncovered Area Diff", &total_difference.uncovered_area);
                    });
            });
        }
    }
}

fn show_cut_fill_results(ui: &mut egui::Ui, state: &AppState) {
    let Some(ref disp) = state.volume.last_cut_fill else {
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "No Cut/Fill results yet. Click 'Setup...' to configure surfaces and run a calculation.",
            )
            .weak(),
        );
        return;
    };

    let units = &state.project_settings.units;
    ui.strong(format!(
        "Result: {} vs {} ({:.1} ms)",
        disp.top_name, disp.bottom_name, disp.elapsed_ms
    ));
    show_cut_fill_overlap_warning(ui, disp, units);

    let has_elevation = disp.rows.iter().any(|r| r.bench_label.is_some());
    if has_elevation {
        ui.add_space(4.0);
        show_cut_fill_elevation_flat_table(ui, &disp.rows, &disp.result, units);
        return;
    }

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
                show_cut_fill_metrics(ui, &format!("vol_cf_row_{idx}"), &row.result, units);
            });
        }
        if disp.rows.len() > 1 {
            ui.add_space(6.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                let has_overlap = match &disp.overlap_summary {
                    Some(summary) => !summary.pairs.is_empty(),
                    None => !disp.overlap_warnings.is_empty(),
                };
                let note = if !has_overlap {
                    format!("Total (Sum of {} Polygons)", disp.rows.len())
                } else {
                    format!(
                        "Total (Arithmetic Sum of {} Polygons - includes overlap)",
                        disp.rows.len()
                    )
                };
                ui.strong(note);
                show_cut_fill_metrics(ui, "vol_cf_total", &disp.result, units);
            });
        }
    } else {
        show_cut_fill_metrics(ui, "vol_cut_fill_result", &disp.result, units);
    }
}

fn format_opt_elev(value: Option<f64>, units: &UnitSettings) -> String {
    match value {
        Some(v) if v.is_finite() => units.format_length(v),
        _ => "-".to_string(),
    }
}

fn show_cut_fill_elevation_flat_table(
    ui: &mut egui::Ui,
    rows: &[CutFillRowResult],
    total: &TinVolumeResult,
    units: &UnitSettings,
) {
    // Partition contiguous rows into boundary groups.
    let mut groups: Vec<&[CutFillRowResult]> = Vec::new();
    let mut start = 0;
    while start < rows.len() {
        let key = (rows[start].feature_id, rows[start].name.as_str());
        let mut end = start + 1;
        while end < rows.len() && (rows[end].feature_id, rows[end].name.as_str()) == key {
            end += 1;
        }
        groups.push(&rows[start..end]);
        start = end;
    }
    let multi_boundary = groups.len() > 1;

    Grid::new("vol_cf_elev_flat_table")
        .num_columns(10)
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            ui.strong("Boundary");
            ui.strong("Bench");
            ui.strong("Min Z");
            ui.strong("Max Z");
            ui.strong("Cut");
            ui.strong("Fill");
            ui.strong("Net");
            ui.strong("Cut Area");
            ui.strong("Fill Area");
            ui.strong("Covered Area");
            ui.end_row();

            for group in &groups {
                for row in *group {
                    let bnd_label = match row.feature_id {
                        Some(fid) => format!("{} (#{fid})", row.name),
                        None => row.name.clone(),
                    };
                    ui.label(bnd_label);
                    ui.monospace(row.bench_label.as_deref().unwrap_or("-"));
                    ui.monospace(format_opt_elev(row.min_z, units));
                    ui.monospace(format_opt_elev(row.max_z, units));
                    ui.monospace(units.format_volume(row.result.cut_volume_bcm));
                    ui.monospace(units.format_volume(row.result.fill_volume_bcm));
                    ui.monospace(units.format_volume_signed(row.result.net_volume_bcm));
                    ui.monospace(units.format_area(row.result.cut_area_m2));
                    ui.monospace(units.format_area(row.result.fill_area_m2));
                    ui.monospace(units.format_area(row.result.covered_area_m2));
                    ui.end_row();
                }

                if multi_boundary {
                    if let Some(first) = group.first() {
                        let sub = aggregate_cut_fill_rows(group);
                        let bnd_label = match first.feature_id {
                            Some(fid) => format!("{} (#{fid})", first.name),
                            None => first.name.clone(),
                        };
                        ui.strong(bnd_label);
                        ui.strong("Subtotal");
                        ui.monospace("-");
                        ui.monospace("-");
                        ui.strong(units.format_volume(sub.cut_volume_bcm));
                        ui.strong(units.format_volume(sub.fill_volume_bcm));
                        ui.strong(units.format_volume_signed(sub.net_volume_bcm));
                        ui.strong(units.format_area(sub.cut_area_m2));
                        ui.strong(units.format_area(sub.fill_area_m2));
                        ui.strong(units.format_area(sub.covered_area_m2));
                        ui.end_row();
                    }
                }
            }

            ui.strong("TOTAL");
            ui.strong("-");
            ui.monospace("-");
            ui.monospace("-");
            ui.strong(units.format_volume(total.cut_volume_bcm));
            ui.strong(units.format_volume(total.fill_volume_bcm));
            ui.strong(units.format_volume_signed(total.net_volume_bcm));
            ui.strong(units.format_area(total.cut_area_m2));
            ui.strong(units.format_area(total.fill_area_m2));
            ui.strong(units.format_area(total.covered_area_m2));
            ui.end_row();
        });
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
                    "Warning: Covered Area ({}) > Boundary Area ({}) - overlapping 2D triangles detected in input surface TIN.",
                    units.format_area(r.covered_area_m2),
                    units.format_area(ba),
                ),
            );
        }
    }
}

fn show_multi_seam_results(ui: &mut egui::Ui, state: &AppState) {
    let Some(ref disp) = state.volume.last_multi_seam else {
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "No Multi-Seam SR results yet. Click 'Setup...' to configure surfaces/seams and run a calculation.",
            )
            .weak(),
        );
        return;
    };

    let units = &state.project_settings.units;
    ui.strong(format!(
        "Multi-Seam SR: {} -> {} ({:.1} ms)",
        disp.topo_name, disp.pit_base_name, disp.elapsed_ms
    ));
    show_overlap_warnings(ui, &disp.overlap_warnings);

    let has_elevation = disp.rows.iter().any(|r| r.bench_label.is_some());
    if has_elevation {
        ui.add_space(4.0);
        show_multi_seam_elevation_flat_table(ui, &disp.rows, &disp.result, units);
        return;
    }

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
                show_multi_seam_metrics(ui, &format!("sr_row_{idx}"), &row.result, units);
            });
        }
        if disp.rows.len() > 1 {
            ui.add_space(6.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                let note = if disp.overlap_warnings.is_empty() {
                    format!("Total (Sum of {} Polygons)", disp.rows.len())
                } else {
                    format!(
                        "Total (Arithmetic Sum of {} Polygons - includes overlap)",
                        disp.rows.len()
                    )
                };
                ui.strong(note);
                show_multi_seam_metrics(ui, "sr_total", &disp.result, units);
            });
        }
    } else {
        show_multi_seam_metrics(ui, "vol_sr_summary", &disp.result, units);
    }
}

fn show_multi_seam_elevation_flat_table(
    ui: &mut egui::Ui,
    rows: &[MultiSeamRowResult],
    total: &MultiSeamGeomResult,
    units: &UnitSettings,
) {
    let mut groups: Vec<&[MultiSeamRowResult]> = Vec::new();
    let mut start = 0;
    while start < rows.len() {
        let key = (rows[start].feature_id, rows[start].name.as_str());
        let mut end = start + 1;
        while end < rows.len() && (rows[end].feature_id, rows[end].name.as_str()) == key {
            end += 1;
        }
        groups.push(&rows[start..end]);
        start = end;
    }
    let multi_boundary = groups.len() > 1;

    Grid::new("vol_sr_elev_flat_table")
        .num_columns(9)
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            ui.strong("Boundary");
            ui.strong("Bench");
            ui.strong("Min Z");
            ui.strong("Max Z");
            ui.strong("Excavation");
            ui.strong("Coal Vol");
            ui.strong("Coal Ton");
            ui.strong("Waste");
            ui.strong("SR");
            ui.end_row();

            for group in &groups {
                for row in *group {
                    let bnd_label = match row.feature_id {
                        Some(fid) => format!("{} (#{fid})", row.name),
                        None => row.name.clone(),
                    };
                    let r = &row.result;
                    ui.label(bnd_label);
                    ui.monospace(row.bench_label.as_deref().unwrap_or("-"));
                    ui.monospace(format_opt_elev(row.min_z, units));
                    ui.monospace(format_opt_elev(row.max_z, units));
                    ui.monospace(units.format_volume(r.total_excavation_bcm));
                    ui.monospace(units.format_volume(r.total_coal_bcm));
                    ui.monospace(units.format_mass(r.total_coal_ton));
                    ui.monospace(units.format_volume(r.waste_bcm));
                    ui.monospace(units.format_sr(r.stripping_ratio));
                    ui.end_row();
                }

                if multi_boundary {
                    if let Some(first) = group.first() {
                        let sub = aggregate_multi_seam_rows(group);
                        let bnd_label = match first.feature_id {
                            Some(fid) => format!("{} (#{fid})", first.name),
                            None => first.name.clone(),
                        };
                        ui.strong(bnd_label);
                        ui.strong("Subtotal");
                        ui.monospace("-");
                        ui.monospace("-");
                        ui.strong(units.format_volume(sub.total_excavation_bcm));
                        ui.strong(units.format_volume(sub.total_coal_bcm));
                        ui.strong(units.format_mass(sub.total_coal_ton));
                        ui.strong(units.format_volume(sub.waste_bcm));
                        ui.strong(units.format_sr(sub.stripping_ratio));
                        ui.end_row();
                    }
                }
            }

            ui.strong("TOTAL");
            ui.strong("-");
            ui.monospace("-");
            ui.monospace("-");
            ui.strong(units.format_volume(total.total_excavation_bcm));
            ui.strong(units.format_volume(total.total_coal_bcm));
            ui.strong(units.format_mass(total.total_coal_ton));
            ui.strong(units.format_volume(total.waste_bcm));
            ui.strong(units.format_sr(total.stripping_ratio));
            ui.end_row();
        });

    let any_seams = rows.iter().any(|r| !r.result.seams.is_empty());
    if any_seams {
        ui.add_space(8.0);
        ui.strong("Per-Seam Breakdown:");
        Grid::new("vol_sr_elev_seam_flat_table")
            .num_columns(7)
            .striped(true)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                ui.strong("Boundary");
                ui.strong("Bench");
                ui.strong("Seam");
                ui.strong("Coal Vol");
                ui.strong("Coal Ton");
                ui.strong("Below CoT");
                ui.strong("Uncovered Area");
                ui.end_row();

                for row in rows {
                    let bnd_label = match row.feature_id {
                        Some(fid) => format!("{} (#{fid})", row.name),
                        None => row.name.clone(),
                    };
                    let bench_label = row.bench_label.as_deref().unwrap_or("-");
                    for s in &row.result.seams {
                        ui.label(&bnd_label);
                        ui.monospace(bench_label);
                        ui.label(&s.name);
                        ui.monospace(units.format_volume(s.coal_volume_bcm));
                        ui.monospace(units.format_mass(s.coal_tonnage_mt));
                        ui.monospace(units.format_volume(s.below_cot_volume_bcm));
                        ui.monospace(units.format_area(s.seam_uncovered_area_m2));
                        ui.end_row();
                    }
                }
            });
    }

    if !total.warnings.is_empty() {
        ui.add_space(6.0);
        ui.strong("Engineering Warnings:");
        for w in &total.warnings {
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
                            "Below-CoT (-> Waste)",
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

fn show_overdig_results(ui: &mut egui::Ui, state: &AppState) {
    let Some(ref disp) = state.volume.last_overdig else {
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "No Overdig/Underdig results yet. Click 'Setup...' to configure surfaces and run a calculation.",
            )
            .weak(),
        );
        return;
    };

    let units = &state.project_settings.units;
    ui.strong(format!(
        "Overdig/Underdig: {} vs {} (+/-{}, {:.1} ms)",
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
                        "Total (Arithmetic Sum of {} Polygons - includes overlap)",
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
                "Overdig Vol (dZ < -tau)",
                &units.format_volume(r.overdig_volume_bcm),
            );
            metric_row(
                ui,
                "Overdig Excess (> tau)",
                &units.format_volume(r.overdig_excess_beyond_tol_bcm),
            );
            metric_row(ui, "Overdig Area", &units.format_area(r.overdig_area_m2));
            metric_row(
                ui,
                "On-Grade Area (|dZ| <= tau)",
                &units.format_area(r.on_grade_area_m2),
            );
            metric_row(
                ui,
                "On-Grade Net Vol",
                &units.format_volume_signed(r.on_grade_net_volume_bcm),
            );
            metric_row(
                ui,
                "Underdig Vol (dZ > +tau)",
                &units.format_volume(r.underdig_volume_bcm),
            );
            metric_row(
                ui,
                "Underdig Excess (> tau)",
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

pub(crate) fn option_combo(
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

pub(crate) fn metric_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(label);
    ui.monospace(value);
    ui.end_row();
}
