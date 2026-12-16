//! Interactive Diagnostic Report panel (Milestone 6.3).
//!
//! Displays sanitization & import diagnostics (`DiagnosticReport`), provides category/severity
//! filters (Hard Warning, Warning, Info, Quarantined/Outlier, Unsupported Entities), text/layer
//! search, and **Zoom-to-Issue** focusing `Camera64` directly on the exact UTM `f64` coordinate.

use crate::state::{AppState, DiagnosticEntryKind};
use egui::{Color32, RichText, ScrollArea};
use havex_geom::Vec3;

/// Render the interactive Diagnostic Report dock panel.
pub fn show_diagnostics_panel(ui: &mut egui::Ui, state: &mut AppState) {
    let Some(report) = state.last_import_report.clone() else {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            ui.weak("No diagnostic report loaded yet.");
            ui.small("Import a DXF, CSV, or .dat file (or open a .havex project) to inspect QA/QC diagnostics.");
        });
        return;
    };

    // Summary header bar
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("Source: {}", report.source_format));
        ui.separator();
        ui.label(format!(
            "Pts: {} | Polylines: {} | Tris: {}",
            report.total_points_in, report.total_polylines_in, report.total_triangles_in
        ));
        ui.separator();
        ui.label(
            RichText::new(format!("Hard: {}", report.hard_warning_count()))
                .color(Color32::from_rgb(245, 95, 95))
                .strong(),
        );
        ui.label(
            RichText::new(format!("Warn: {}", report.warning_count()))
                .color(Color32::from_rgb(245, 190, 70)),
        );
        ui.label(format!("Quarantined: {}", report.quarantined_points.len()));
        ui.label(format!(
            "Unsupported: {}",
            report.unsupported_entities.len()
        ));

        if state.diagnostics.focused_point.is_some() && ui.small_button("Clear Marker").clicked() {
            state.clear_focused_issue_marker();
        }
    });

    ui.separator();

    // Filter & Search bar
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut state.diagnostics.show_hard_warnings, "Hard Warning");
        ui.checkbox(&mut state.diagnostics.show_warnings, "Warning");
        ui.checkbox(&mut state.diagnostics.show_info, "Info");
        ui.checkbox(
            &mut state.diagnostics.show_quarantined,
            "Outlier/Quarantine",
        );
        ui.checkbox(&mut state.diagnostics.show_unsupported, "Unsupported");
        ui.separator();
        ui.label("Search:");
        ui.add(
            egui::TextEdit::singleline(&mut state.diagnostics.search_query)
                .desired_width(180.0)
                .hint_text("code, layer, message..."),
        );
        if !state.diagnostics.search_query.is_empty() && ui.small_button("×").clicked() {
            state.diagnostics.search_query.clear();
        }
    });

    let entries = state.diagnostics.collect_filtered_entries(&report);
    ui.small(format!(
        "Showing {} diagnostic item(s) | Snapped dup: {} | Z conflicts: {} | Breakline splits: {} (hard: {}) | Degenerate tris: {} | Non-manifold: {}",
        entries.len(),
        report.snapped_duplicates,
        report.z_conflict_count,
        report.breakline_splits,
        report.breakline_hard_warnings,
        report.degenerate_triangles_removed,
        report.non_manifold_edges
    ));
    ui.separator();

    let mut zoom_target: Option<Vec3> = None;

    ScrollArea::vertical()
        .id_salt("havex_diagnostics_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if entries.is_empty() {
                ui.weak("No diagnostic items match the active filters.");
                return;
            }

            for (idx, entry) in entries.iter().enumerate() {
                let (badge, color) = match entry.kind {
                    DiagnosticEntryKind::HardWarning => ("HARD", Color32::from_rgb(245, 85, 85)),
                    DiagnosticEntryKind::Warning => ("WARN", Color32::from_rgb(245, 190, 70)),
                    DiagnosticEntryKind::Info => ("INFO", Color32::from_rgb(130, 190, 245)),
                    DiagnosticEntryKind::QuarantinedOutlier => {
                        ("OUTLIER", Color32::from_rgb(240, 130, 60))
                    }
                    DiagnosticEntryKind::UnsupportedEntity => {
                        ("UNSUP", Color32::from_rgb(180, 150, 230))
                    }
                };

                ui.push_id(idx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("[{badge}]")).color(color).strong());
                        ui.monospace(&entry.code);
                        if let Some(ref layer) = entry.layer {
                            ui.label(RichText::new(format!("({layer})")).weak());
                        }
                        if let Some(loc) = entry.location {
                            ui.monospace(format!("E:{:.2} N:{:.2} Z:{:.2}", loc.x, loc.y, loc.z));
                            if ui.small_button("Zoom").clicked() {
                                zoom_target = Some(loc);
                            }
                        }
                    });
                    ui.label(&entry.message);
                });
                ui.separator();
            }
        });

    if let Some(target) = zoom_target {
        if let Err(err) = state.focus_camera_on_point(target, 25.0) {
            state.last_error = Some(err.to_string());
        }
    }
}
