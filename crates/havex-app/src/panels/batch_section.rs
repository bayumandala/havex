//! Interactive Batch Cross-Section panel (Milestone 6.3).
//!
//! Configures a baseline (captured from viewport section line or entered manually), station
//! interval, and corridor width; dispatches parallel batch slicing onto the background worker;
//! lists generated stations for instant 2D Cross-Section preview; and exports DXF (2D sheet /
//! 3D UTM) & CSV via the background worker.

use crate::state::AppState;
use egui::{DragValue, Grid, RichText, ScrollArea};
use havex_io::{ExportCategory, SectionDxfMode};

/// Render the interactive Batch Cross-Section dock panel.
pub fn show_batch_section_panel(ui: &mut egui::Ui, state: &mut AppState) {
    let busy = state.worker.is_busy();

    // Baseline controls
    ui.horizontal_wrapped(|ui| {
        ui.strong("Baseline");
        if ui
            .button("Use Viewport Section Line")
            .on_hover_text("Copy active Cross-Section line or 3D draft polyline as batch baseline")
            .clicked()
        {
            if let Err(err) = state.capture_batch_baseline_from_section() {
                state.last_error = Some(err.to_string());
            }
        }
        if ui.small_button("+ Vertex").clicked() {
            let next_pt = match state.batch_section.baseline_vertices.last().copied() {
                Some([e, n]) => [e + 100.0, n],
                None => {
                    if let Some(origin) = state.project_origin {
                        [origin[0], origin[1]]
                    } else {
                        [0.0, 0.0]
                    }
                }
            };
            state.batch_section.baseline_vertices.push(next_pt);
        }
        if !state.batch_section.baseline_vertices.is_empty() && ui.small_button("Clear").clicked() {
            state.batch_section.baseline_vertices.clear();
            state.batch_section.results = None;
            state.batch_section.selected_index = None;
        }
    });

    if !state.batch_section.baseline_vertices.is_empty() {
        let mut remove_idx: Option<usize> = None;
        Grid::new("havex_batch_baseline_grid")
            .num_columns(4)
            .spacing([6.0, 4.0])
            .show(ui, |ui| {
                ui.small("#");
                ui.small("Easting (m)");
                ui.small("Northing (m)");
                ui.small("");
                ui.end_row();

                for (idx, pt) in state.batch_section.baseline_vertices.iter_mut().enumerate() {
                    ui.monospace(format!("P{}", idx + 1));
                    ui.add(DragValue::new(&mut pt[0]).speed(1.0).fixed_decimals(3));
                    ui.add(DragValue::new(&mut pt[1]).speed(1.0).fixed_decimals(3));
                    if ui.small_button("×").clicked() {
                        remove_idx = Some(idx);
                    }
                    ui.end_row();
                }
            });
        if let Some(idx) = remove_idx {
            state.batch_section.baseline_vertices.remove(idx);
        }
    } else {
        ui.small("Draw a Section Line/Polyline in Viewport 3D and click 'Use Viewport Section Line', or add vertices manually.");
    }

    ui.separator();

    // Interval & corridor parameters
    Grid::new("havex_batch_params_grid")
        .num_columns(4)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Interval (m):");
            ui.add(
                DragValue::new(&mut state.batch_section.interval_m)
                    .range(0.5..=10_000.0)
                    .speed(1.0)
                    .fixed_decimals(1),
            );
            ui.label("Start Station (m):");
            ui.add(
                DragValue::new(&mut state.batch_section.start_station_m)
                    .range(0.0..=1_000_000.0)
                    .speed(1.0)
                    .fixed_decimals(1),
            );
            ui.end_row();

            ui.label("Left Width (m):");
            ui.add(
                DragValue::new(&mut state.batch_section.left_width_m)
                    .range(0.0..=50_000.0)
                    .speed(1.0)
                    .fixed_decimals(1),
            );
            ui.label("Right Width (m):");
            ui.add(
                DragValue::new(&mut state.batch_section.right_width_m)
                    .range(0.0..=50_000.0)
                    .speed(1.0)
                    .fixed_decimals(1),
            );
            ui.end_row();
        });

    ui.horizontal_wrapped(|ui| {
        ui.checkbox(
            &mut state.batch_section.include_end_station,
            "Include end station",
        );
        ui.separator();
        if ui
            .add_enabled(!busy, egui::Button::new("Generate Batch Sections"))
            .clicked()
        {
            if let Err(err) = state.dispatch_batch_section() {
                state.last_error = Some(err.to_string());
            }
        }
    });

    // Export actions when batch results exist
    let has_results = state
        .batch_section
        .results
        .as_ref()
        .is_some_and(|r| !r.items.is_empty());

    if has_results {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong("Export Batch:");
            if ui
                .add_enabled(!busy, egui::Button::new("DXF 2D Sheet..."))
                .clicked()
            {
                if let Some(path) = export_save_file_dialog(
                    state,
                    ExportCategory::CadDxf,
                    "Export Batch Cross-Sections (DXF 2D Sheet)",
                    "batch_sections_2d.dxf",
                    "DXF ASCII",
                    &["dxf"],
                ) {
                    let mode = SectionDxfMode::Sheet2D {
                        vertical_exaggeration: state.section.view.effective_ve(),
                        row_spacing_m: 0.0,
                        col_spacing_m: 0.0,
                        columns: 1,
                    };
                    if let Err(err) = state.dispatch_export_batch_sections_dxf(path, mode) {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(!busy, egui::Button::new("DXF 3D UTM..."))
                .clicked()
            {
                if let Some(path) = export_save_file_dialog(
                    state,
                    ExportCategory::CadDxf,
                    "Export Batch Cross-Sections (DXF 3D UTM)",
                    "batch_sections_3d.dxf",
                    "DXF ASCII",
                    &["dxf"],
                ) {
                    if let Err(err) =
                        state.dispatch_export_batch_sections_dxf(path, SectionDxfMode::Utm3D)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui.add_enabled(!busy, egui::Button::new("CSV...")).clicked() {
                if let Some(path) = export_save_file_dialog(
                    state,
                    ExportCategory::ReportCsvOrExcel,
                    "Export Batch Cross-Sections (CSV)",
                    "batch_sections.csv",
                    "CSV",
                    &["csv"],
                ) {
                    if let Err(err) = state.dispatch_export_batch_sections_csv(path) {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
        });
    }

    ui.separator();

    // Station list (click any row to preview directly in Cross-Section 2D panel)
    let mut clicked_idx: Option<usize> = None;
    let selected_idx = state.batch_section.selected_index;

    if let Some(ref batch) = state.batch_section.results {
        ui.small(format!(
            "{} station(s) generated in {:.1} ms — click a station to preview in Cross-Section 2D",
            batch.items.len(),
            batch.elapsed_ms
        ));
        ScrollArea::vertical()
            .id_salt("havex_batch_stations_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Grid::new("havex_batch_stations_table")
                    .num_columns(5)
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        ui.strong("ID");
                        ui.strong("Station (m)");
                        ui.strong("Length (m)");
                        ui.strong("Profiles");
                        ui.strong("Center (E, N)");
                        ui.end_row();

                        for (idx, item) in batch.items.iter().enumerate() {
                            let is_sel = selected_idx == Some(idx);
                            let label = if is_sel {
                                RichText::new(&item.section_line.id).strong()
                            } else {
                                RichText::new(&item.section_line.id)
                            };
                            if ui.selectable_label(is_sel, label).clicked() {
                                clicked_idx = Some(idx);
                            }
                            ui.monospace(format!("{:.1}", item.section_line.station_m));
                            ui.monospace(format!("{:.1}", item.section_line.line.total_length()));
                            ui.monospace(format!("{}", item.profiles.len()));
                            ui.monospace(format!(
                                "{:.1}, {:.1}",
                                item.section_line.center.x, item.section_line.center.y
                            ));
                            ui.end_row();
                        }
                    });
            });
    } else {
        ui.weak("No batch stations generated yet.");
    }

    if let Some(idx) = clicked_idx {
        if let Err(err) = state.select_batch_station(idx) {
            state.last_error = Some(err.to_string());
        }
    }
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
