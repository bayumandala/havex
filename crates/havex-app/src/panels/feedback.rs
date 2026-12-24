use crate::state::{AppState, FeedbackLevel, FEEDBACK_MAX_ENTRIES};
use crate::theme;
use egui::{Color32, RichText};
use havex_io::ExportCategory;

/// Distinct monospace color per Feedback Console level.
pub fn feedback_level_color(level: FeedbackLevel) -> Color32 {
    match level {
        FeedbackLevel::Info => Color32::from_rgb(175, 200, 228),
        FeedbackLevel::Result => Color32::from_rgb(112, 226, 148),
        FeedbackLevel::Warn => Color32::from_rgb(245, 200, 86),
        FeedbackLevel::Error => Color32::from_rgb(245, 110, 110),
    }
}

/// Render the session-only Feedback Console dock panel.
pub fn show_feedback_panel(ui: &mut egui::Ui, state: &mut AppState) {
    state.feedback.is_tab_active = true;
    state.feedback.has_unread_error = false;

    ui.horizontal_wrapped(|ui| {
        level_filter_toggle(
            ui,
            "INFO",
            FeedbackLevel::Info,
            &mut state.feedback.show_info,
        );
        level_filter_toggle(
            ui,
            "RESULT",
            FeedbackLevel::Result,
            &mut state.feedback.show_result,
        );
        level_filter_toggle(
            ui,
            "WARN",
            FeedbackLevel::Warn,
            &mut state.feedback.show_warn,
        );
        level_filter_toggle(
            ui,
            "ERROR",
            FeedbackLevel::Error,
            &mut state.feedback.show_error,
        );

        ui.separator();
        ui.checkbox(&mut state.feedback.auto_scroll, "Auto-scroll");

        ui.separator();
        if ui.button("Copy All").clicked() {
            let text = state.feedback.format_filtered_text();
            ui.ctx().copy_text(text);
        }
        if ui
            .button("Save Log…")
            .on_hover_text("Save all session Feedback entries to a .txt file (reports/)")
            .clicked()
        {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Save Feedback Log")
                .set_file_name("feedback_log.txt")
                .add_filter("Text Log", &["txt"]);
            if let Some(dir) = state.resolve_export_directory(ExportCategory::ReportCsvOrExcel) {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.save_file() {
                match state.save_feedback_log(&path) {
                    Ok(count) => {
                        state.status_message =
                            format!("Saved Feedback log ({count} entries) to {}", path.display());
                    }
                    Err(err) => {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
        }
        if ui.button("Clear").clicked() {
            state.clear_feedback();
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    state.feedback.entries().len(),
                    FEEDBACK_MAX_ENTRIES
                ))
                .font(theme::font_mono(theme::SIZE_MICRO))
                .color(theme::TEXT_SECONDARY),
            );
        });
    });

    ui.separator();

    let visible_indices: Vec<usize> = state
        .feedback
        .entries()
        .iter()
        .enumerate()
        .filter_map(|(idx, e)| state.feedback.is_level_visible(e.level).then_some(idx))
        .collect();

    let row_height = ui.text_style_height(&egui::TextStyle::Monospace) + 2.0;
    let auto_scroll = state.feedback.auto_scroll;
    state.feedback.scroll_to_bottom_pending = false;

    egui::Frame::NONE
        .fill(Color32::from_rgb(16, 19, 24))
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            let scroll = egui::ScrollArea::vertical()
                .id_salt("havex_feedback_console_scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(auto_scroll);
            scroll.show_rows(ui, row_height, visible_indices.len(), |ui, row_range| {
                let entries = state.feedback.entries();
                let font = theme::font_mono(theme::SIZE_DATA);
                for vis_row in row_range {
                    let Some(&entry_idx) = visible_indices.get(vis_row) else {
                        continue;
                    };
                    let Some(entry) = entries.get(entry_idx) else {
                        continue;
                    };
                    let color = feedback_level_color(entry.level);
                    let line = format!(
                        "[{}] [{:<6}] {}",
                        entry.timestamp,
                        entry.level.label(),
                        entry.message
                    );
                    ui.label(RichText::new(line).font(font.clone()).color(color));
                }
            });
        });
}

fn level_filter_toggle(ui: &mut egui::Ui, label: &str, level: FeedbackLevel, enabled: &mut bool) {
    let color = if *enabled {
        feedback_level_color(level)
    } else {
        theme::TEXT_SECONDARY
    };
    let resp = ui.selectable_label(
        *enabled,
        RichText::new(label)
            .font(theme::font_mono(theme::SIZE_MICRO))
            .color(color),
    );
    if resp.clicked() {
        *enabled = !*enabled;
    }
}
