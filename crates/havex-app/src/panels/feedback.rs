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

    let auto_scroll = state.feedback.auto_scroll;
    state.feedback.scroll_to_bottom_pending = false;
    let (display_text, display_spans) = state.feedback.visible_display_buffer();

    egui::Frame::NONE
        .fill(theme::SURFACE_CONSOLE)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            let scroll = egui::ScrollArea::vertical()
                .id_salt("havex_feedback_console_scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(auto_scroll);
            scroll.show(ui, |ui| {
                let font = theme::font_mono(theme::SIZE_DATA);
                let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
                    let text = buf.as_str();
                    let mut job = egui::text::LayoutJob::default();
                    job.wrap.max_width = wrap_width;
                    let mut offset = 0usize;
                    for &(byte_len, level) in display_spans {
                        let end = offset.saturating_add(byte_len).min(text.len());
                        if let Some(slice) = text.get(offset..end) {
                            job.append(
                                slice,
                                0.0,
                                egui::TextFormat::simple(font.clone(), feedback_level_color(level)),
                            );
                        }
                        offset = end;
                    }
                    if offset < text.len() {
                        if let Some(rest) = text.get(offset..) {
                            job.append(
                                rest,
                                0.0,
                                egui::TextFormat::simple(font.clone(), theme::TEXT_PRIMARY),
                            );
                        }
                    }
                    ui.fonts_mut(|f| f.layout_job(job))
                };

                // Read-only TextEdit (`&str` buffer): enables drag-select, double/triple click,
                // Ctrl+A, and Ctrl+C natively while preventing edits.
                let mut text_ref: &str = display_text;
                let output = egui::TextEdit::multiline(&mut text_ref)
                    .id(egui::Id::unique("havex_feedback_console_text"))
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .desired_rows(1)
                    .min_size(ui.available_size())
                    .layouter(&mut layouter)
                    .show(ui);

                let selected = output
                    .cursor_range
                    .map(|range| {
                        egui::TextBuffer::char_range(&display_text, range.as_sorted_char_range())
                    })
                    .unwrap_or("");
                let has_selection = !selected.is_empty();

                output.response.context_menu(|ui| {
                    if ui
                        .add_enabled(has_selection, egui::Button::new("Copy"))
                        .clicked()
                    {
                        ui.ctx().copy_text(selected.to_owned());
                        ui.close();
                    }
                    if ui
                        .add_enabled(!display_text.is_empty(), egui::Button::new("Select All"))
                        .clicked()
                    {
                        let mut edit_state = output.state.clone();
                        let char_count = display_text.chars().count();
                        edit_state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(char_count),
                            )));
                        edit_state.store(ui.ctx(), output.response.id);
                        ui.memory_mut(|m| m.request_focus(output.response.id));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(!display_text.is_empty(), egui::Button::new("Copy All"))
                        .clicked()
                    {
                        ui.ctx().copy_text(display_text.to_owned());
                        ui.close();
                    }
                });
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
