use crate::state::{
    is_reserved_metadata_key, AppState, ElementDetailsMetadataDraft, ElementDetailsTab,
    ElementStatsTab, InspectedElement, InspectedElementKind,
};
use crate::theme;
use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Vec2 as EguiVec2};
use havex_io::EntityMetadata;
use std::collections::BTreeMap;

/// Render floating `Element Details` and `Element Statistics` windows when open.
pub fn show_element_inspect_dialogs(ctx: &egui::Context, state: &mut AppState) {
    let was_any_open =
        state.element_inspect.show_details_window || state.element_inspect.show_statistics_window;
    let mut open_stats_from_details = false;
    let mut open_details_from_stats = false;
    let mut do_report = false;
    let mut do_refresh_stats = false;

    if was_any_open && !ctx.egui_wants_keyboard_input() && theme::consume_escape_key(ctx) {
        state.element_inspect.show_details_window = false;
        state.element_inspect.show_statistics_window = false;
        state.sync_element_inspect_overlay();
        return;
    }

    // 1. Floating Element Details window
    if state.element_inspect.show_details_window {
        let Some(el) = state.element_inspect.selected.clone() else {
            state.element_inspect.show_details_window = false;
            state.sync_element_inspect_overlay();
            return;
        };

        let mut open = state.element_inspect.show_details_window;
        let title = format!("Element Details — {}", el.kind.title_label());
        let (window, _) = theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_element_details_window"),
            title,
            &mut open,
        );

        let mut close_clicked = false;
        let can_edit_metadata = el.kind != InspectedElementKind::TinTriangle
            && state.active_edit_layer_id() == Some(el.layer_id.as_str());
        let live_metadata = state.entity_metadata_for(&el.layer_id, el.element_id);
        let live_annotation = if matches!(
            el.kind,
            InspectedElementKind::Line | InspectedElementKind::Polygon
        ) {
            state.live_element_annotation(&el.layer_id, el.element_id)
        } else {
            None
        };
        let mut commit_metadata: Option<Option<EntityMetadata>> = None;
        let mut reset_metadata_draft = false;
        let mut commit_annotation: Option<Option<havex_domain::ElementAnnotation>> = None;

        window
            .resizable(true)
            .default_width(500.0)
            .default_height(460.0)
            .min_width(456.0)
            .min_height(320.0)
            .show(ctx, |ui| {
                show_general_header(ui, &el, false);
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut state.element_inspect.details_tab,
                        ElementDetailsTab::Vertices,
                        "Vertices",
                    );
                    ui.selectable_value(
                        &mut state.element_inspect.details_tab,
                        ElementDetailsTab::Attributes,
                        "Attributes",
                    );
                });
                ui.separator();

                let body_h = (ui.available_height() - 34.0).max(120.0);
                ui.allocate_ui_with_layout(
                    EguiVec2::new(ui.available_width(), body_h),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| match state.element_inspect.details_tab {
                        ElementDetailsTab::Vertices => show_vertices_tab(ui, &el),
                        ElementDetailsTab::Attributes => {
                            show_attributes_tab(
                                ui,
                                &el,
                                live_metadata.as_ref(),
                                live_annotation.as_ref(),
                                can_edit_metadata,
                                &mut state.selection.details_metadata_draft,
                                &mut commit_metadata,
                                &mut reset_metadata_draft,
                                &mut commit_annotation,
                            );
                        }
                    },
                );

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button("Report")
                        .on_hover_text(
                            "Log element summary to Feedback console and copy to clipboard",
                        )
                        .clicked()
                    {
                        do_report = true;
                    }
                    if ui
                        .button("Statistics")
                        .on_hover_text("Open Element Statistics for this element")
                        .clicked()
                    {
                        open_stats_from_details = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });

        if let Some(next_ann) = commit_annotation {
            if let Err(err) =
                state.set_single_element_annotation(&el.layer_id, el.element_id, next_ann)
            {
                state.last_error = Some(err.to_string());
            }
        }
        if let Some(next_meta) = commit_metadata {
            match state.set_single_element_metadata(&el.layer_id, el.kind, el.element_id, next_meta)
            {
                Ok(_) => {
                    state.selection.details_metadata_draft.dirty = false;
                    state.selection.details_metadata_draft.error = None;
                }
                Err(err) => {
                    state.selection.details_metadata_draft.error = Some(err.to_string());
                }
            }
        } else if reset_metadata_draft {
            state.selection.details_metadata_draft.dirty = false;
            state.selection.details_metadata_draft.error = None;
        }

        if close_clicked {
            open = false;
        }
        state.element_inspect.show_details_window = open;
    }

    // 2. Floating Element Statistics window
    if state.element_inspect.show_statistics_window {
        let Some(el) = state.element_inspect.selected.clone() else {
            state.element_inspect.show_statistics_window = false;
            state.sync_element_inspect_overlay();
            return;
        };

        let mut open = state.element_inspect.show_statistics_window;
        let (window, _) = theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_element_statistics_window"),
            "Element Statistics",
            &mut open,
        );

        let mut close_clicked = false;
        window
            .resizable(true)
            .default_width(560.0)
            .default_height(390.0)
            .min_width(536.0)
            .min_height(300.0)
            .show(ctx, |ui| {
                show_general_header(ui, &el, true);
                ui.add_space(6.0);

                let dup_count = el.stats.duplicates.len();
                let dup_label = if dup_count > 0 {
                    format!("Duplicates ({dup_count})")
                } else {
                    "Duplicates".to_string()
                };
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut state.element_inspect.stats_tab,
                        ElementStatsTab::Element,
                        "Element",
                    );
                    ui.selectable_value(
                        &mut state.element_inspect.stats_tab,
                        ElementStatsTab::Polygon,
                        "Polygon",
                    );
                    ui.selectable_value(
                        &mut state.element_inspect.stats_tab,
                        ElementStatsTab::Duplicates,
                        dup_label,
                    );
                });
                ui.separator();

                let body_h = (ui.available_height() - 34.0).max(120.0);
                ui.allocate_ui_with_layout(
                    EguiVec2::new(ui.available_width(), body_h),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| match state.element_inspect.stats_tab {
                        ElementStatsTab::Element => show_stats_element_tab(ui, &el),
                        ElementStatsTab::Polygon => {
                            if show_stats_polygon_tab(ui, &el) {
                                do_refresh_stats = true;
                            }
                        }
                        ElementStatsTab::Duplicates => {
                            if show_stats_duplicates_tab(
                                ui,
                                &el,
                                &mut state.element_inspect.duplicate_tol_m,
                            ) {
                                do_refresh_stats = true;
                            }
                        }
                    },
                );

                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button("Report")
                        .on_hover_text(
                            "Log element statistics to Feedback console and copy to clipboard",
                        )
                        .clicked()
                    {
                        do_report = true;
                    }
                    if ui
                        .button("Details")
                        .on_hover_text("Open Element Details for this element")
                        .clicked()
                    {
                        open_details_from_stats = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close_clicked = true;
                        }
                    });
                });
            });

        if close_clicked {
            open = false;
        }
        state.element_inspect.show_statistics_window = open;
    }

    if open_stats_from_details {
        state.element_inspect.show_statistics_window = true;
    }
    if open_details_from_stats {
        state.element_inspect.show_details_window = true;
    }
    if do_refresh_stats {
        state.refresh_inspected_element_statistics();
    }
    if do_report {
        if let Some(block) = state.report_inspected_element_to_feedback() {
            ctx.copy_text(block);
        }
    }

    let is_any_open =
        state.element_inspect.show_details_window || state.element_inspect.show_statistics_window;
    if was_any_open != is_any_open {
        state.sync_element_inspect_overlay();
    }
}

fn show_general_header(ui: &mut egui::Ui, el: &InspectedElement, include_vertex_count: bool) {
    egui::Frame::NONE
        .fill(theme::SURFACE_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                labeled_field(ui, "File", &el.file_group, false);
                labeled_field(ui, "Layer", &el.layer_name, false);
                labeled_field(ui, "ID", &el.element_id.to_string(), true);
                if include_vertex_count {
                    labeled_field(ui, "Vertex Count", &el.stats.vertex_count.to_string(), true);
                }
            });
        });
}

fn labeled_field(ui: &mut egui::Ui, label: &str, value: &str, mono: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(
            RichText::new(label)
                .font(theme::font_ui(theme::SIZE_MICRO))
                .color(theme::TEXT_SECONDARY),
        );
        let rt = if mono {
            RichText::new(value)
                .font(theme::font_mono(theme::SIZE_DATA))
                .color(theme::TEXT_PRIMARY)
        } else {
            RichText::new(value)
                .font(theme::font_ui_medium(theme::SIZE_DATA))
                .color(theme::TEXT_PRIMARY)
        };
        ui.label(rt);
    });
}

fn show_vertices_tab(ui: &mut egui::Ui, el: &InspectedElement) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} vertices", el.vertices.len()))
                .font(theme::font_ui(theme::SIZE_MICRO))
                .color(theme::TEXT_SECONDARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Copy Vertices").clicked() {
                let mut lines = Vec::with_capacity(el.vertices.len() + 1);
                lines.push("#\tX (Easting)\tY (Northing)\tZ (RL)".to_string());
                for (i, v) in el.vertices.iter().enumerate() {
                    lines.push(format!("{}\t{:.3}\t{:.3}\t{:.3}", i + 1, v.x, v.y, v.z));
                }
                ui.ctx().copy_text(lines.join("\n"));
            }
        });
    });

    ui.add_space(4.0);

    // Fixed header row
    let col_widths = [48.0_f32, 132.0, 138.0, 108.0];
    egui::Frame::NONE
        .fill(theme::SURFACE_TABLE_HEADER)
        .inner_margin(Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for (hdr, w) in ["#", "X Coordinate", "Y Coordinate", "Z Coordinate"]
                    .iter()
                    .zip(col_widths)
                {
                    ui.add_sized(
                        [w, 16.0],
                        egui::Label::new(
                            RichText::new(*hdr)
                                .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                .color(theme::TEXT_SECONDARY),
                        ),
                    );
                }
            });
        });

    let row_h = 18.0_f32;
    let total_rows = el.vertices.len();
    let mono = theme::font_mono(theme::SIZE_MICRO);
    egui::ScrollArea::both()
        .id_salt("havex_element_details_vertices_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, total_rows, |ui, row_range| {
            for idx in row_range {
                let v = el.vertices[idx];
                let bg = if idx % 2 == 1 {
                    theme::SURFACE_ROW_STRIPE
                } else {
                    Color32::TRANSPARENT
                };
                egui::Frame::NONE
                    .fill(bg)
                    .inner_margin(Margin::symmetric(6, 1))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [col_widths[0], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("{}", idx + 1))
                                        .font(mono.clone())
                                        .color(theme::TEXT_SECONDARY),
                                ),
                            );
                            ui.add_sized(
                                [col_widths[1], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("{:.3}", v.x))
                                        .font(mono.clone())
                                        .color(theme::TEXT_PRIMARY),
                                ),
                            );
                            ui.add_sized(
                                [col_widths[2], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("{:.3}", v.y))
                                        .font(mono.clone())
                                        .color(theme::TEXT_PRIMARY),
                                ),
                            );
                            ui.add_sized(
                                [col_widths[3], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("{:.3}", v.z))
                                        .font(mono.clone())
                                        .color(theme::TEXT_PRIMARY),
                                ),
                            );
                        });
                    });
            }
        });
}

fn sync_details_metadata_draft(
    draft: &mut ElementDetailsMetadataDraft,
    el: &InspectedElement,
    live: Option<&EntityMetadata>,
) {
    let target = Some((el.layer_id.clone(), el.element_id));
    if draft.target != target || !draft.dirty {
        draft.target = target;
        draft.name = live.and_then(|m| m.name.clone()).unwrap_or_default();
        draft.group = live.and_then(|m| m.group.clone()).unwrap_or_default();
        draft.custom = live
            .map(|m| {
                m.custom
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        draft.new_custom_key.clear();
        draft.new_custom_value.clear();
        draft.dirty = false;
        draft.error = None;
    }
}

fn build_metadata_from_draft(draft: &ElementDetailsMetadataDraft) -> Option<EntityMetadata> {
    let mut custom = BTreeMap::new();
    for (k, v) in &draft.custom {
        let tk = k.trim();
        if !tk.is_empty() && !is_reserved_metadata_key(tk) && !v.is_empty() {
            custom.insert(tk.to_string(), v.clone());
        }
    }
    let meta = EntityMetadata {
        name: (!draft.name.is_empty()).then(|| draft.name.clone()),
        group: (!draft.group.is_empty()).then(|| draft.group.clone()),
        custom,
    };
    if meta.is_empty() {
        None
    } else {
        Some(meta)
    }
}

#[allow(clippy::too_many_arguments)]
fn show_attributes_tab(
    ui: &mut egui::Ui,
    el: &InspectedElement,
    live_metadata: Option<&EntityMetadata>,
    live_annotation: Option<&havex_domain::ElementAnnotation>,
    can_edit_metadata: bool,
    draft: &mut ElementDetailsMetadataDraft,
    commit_metadata: &mut Option<Option<EntityMetadata>>,
    reset_metadata_draft: &mut bool,
    commit_annotation: &mut Option<Option<havex_domain::ElementAnnotation>>,
) {
    sync_details_metadata_draft(draft, el, live_metadata);

    egui::ScrollArea::vertical()
        .id_salt("havex_element_details_attrs_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            section_card(ui, "Object", |ui| {
                egui::Grid::new("havex_elem_attr_obj_grid")
                    .num_columns(2)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Type").color(theme::TEXT_SECONDARY));
                        ui.label(el.kind.title_label());
                        ui.end_row();

                        ui.label(RichText::new("Closed").color(theme::TEXT_SECONDARY));
                        ui.label(if el.closed { "Yes" } else { "No" });
                        ui.end_row();

                        ui.label(RichText::new("Vertex Count").color(theme::TEXT_SECONDARY));
                        ui.label(theme::text_mono(
                            el.stats.vertex_count.to_string(),
                            theme::SIZE_DATA,
                        ));
                        ui.end_row();
                    });
            });

            ui.add_space(6.0);

            section_card(ui, "Lines", |ui| {
                egui::Grid::new("havex_elem_attr_lines_grid")
                    .num_columns(2)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Colour").color(theme::TEXT_SECONDARY));
                        if let Some(rgba) = el.line_color {
                            let c = Color32::from_rgba_unmultiplied(
                                (rgba[0].clamp(0.0, 1.0) * 255.0) as u8,
                                (rgba[1].clamp(0.0, 1.0) * 255.0) as u8,
                                (rgba[2].clamp(0.0, 1.0) * 255.0) as u8,
                                255,
                            );
                            ui.horizontal(|ui| {
                                let (swatch, _) = ui.allocate_exact_size(
                                    EguiVec2::new(18.0, 14.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect(
                                    swatch,
                                    CornerRadius::same(2),
                                    c,
                                    Stroke::new(1.0, theme::BORDER_SWATCH),
                                    egui::StrokeKind::Inside,
                                );
                                ui.label(theme::text_mono(
                                    format!("RGB({}, {}, {})", c.r(), c.g(), c.b()),
                                    theme::SIZE_MICRO,
                                ));
                            });
                        } else {
                            ui.label(RichText::new("-").color(theme::TEXT_MUTED));
                        }
                        ui.end_row();

                        ui.label(RichText::new("Style").color(theme::TEXT_SECONDARY));
                        ui.label(el.line_style.as_deref().unwrap_or("-"));
                        ui.end_row();

                        ui.label(RichText::new("Weight").color(theme::TEXT_SECONDARY));
                        if let Some(w) = el.line_weight_px {
                            ui.label(theme::text_mono(format!("{w:.2} px"), theme::SIZE_DATA));
                        } else {
                            ui.label(RichText::new("-").color(theme::TEXT_MUTED));
                        }
                        ui.end_row();
                    });
            });

            if el.kind == InspectedElementKind::Text || el.annotation_text.is_some() {
                ui.add_space(6.0);
                section_card(ui, "Annotation", |ui| {
                    egui::Grid::new("havex_elem_attr_anno_grid")
                        .num_columns(2)
                        .spacing([14.0, 4.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Type").color(theme::TEXT_SECONDARY));
                            ui.label(el.annotation_kind.as_deref().unwrap_or("Text"));
                            ui.end_row();

                            ui.label(RichText::new("String").color(theme::TEXT_SECONDARY));
                            ui.label(el.annotation_text.as_deref().unwrap_or(""));
                            ui.end_row();

                            if let Some(h) = el.annotation_height {
                                ui.label(RichText::new("Height").color(theme::TEXT_SECONDARY));
                                ui.label(theme::text_mono(format!("{h:.3} m"), theme::SIZE_DATA));
                                ui.end_row();
                            }
                            if let Some(rot) = el.annotation_rotation_deg {
                                ui.label(RichText::new("Rotation").color(theme::TEXT_SECONDARY));
                                ui.label(theme::text_mono(format!("{rot:.2}°"), theme::SIZE_DATA));
                                ui.end_row();
                            }
                        });
                });
            }

            if el.kind != InspectedElementKind::TinTriangle {
                ui.add_space(6.0);
                if matches!(
                    el.kind,
                    InspectedElementKind::Line | InspectedElementKind::Polygon
                ) {
                    section_card(ui, "Element Annotation", |ui| {
                        let mut enabled = live_annotation.is_some();
                        if ui
                            .checkbox(
                                &mut enabled,
                                "Show annotation (with Graphics > Annotations)",
                            )
                            .changed()
                        {
                            if enabled {
                                let default_z = el
                                    .vertices
                                    .first()
                                    .map(|v| {
                                        let s = format!("{:.3}", v.z);
                                        s.trim_end_matches('0').trim_end_matches('.').to_string()
                                    })
                                    .unwrap_or_else(|| "0".to_string());
                                *commit_annotation = Some(Some(havex_domain::ElementAnnotation {
                                    text: default_z,
                                    ..Default::default()
                                }));
                            } else {
                                *commit_annotation = Some(None);
                            }
                        }

                        if let Some(cur) = live_annotation {
                            let mut next = cur.clone();
                            let mut changed = false;
                            egui::Grid::new("havex_elem_attr_ann_grid")
                                .num_columns(2)
                                .spacing([12.0, 4.0])
                                .show(ui, |ui| {
                                    ui.label(RichText::new("Label").color(theme::TEXT_SECONDARY));
                                    if ui
                                        .add(
                                            egui::TextEdit::singleline(&mut next.text)
                                                .desired_width(180.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.end_row();

                                    ui.label(
                                        RichText::new("Placement").color(theme::TEXT_SECONDARY),
                                    );
                                    ui.horizontal(|ui| {
                                        for p in havex_domain::AnnotationPlacement::ALL {
                                            if ui
                                                .selectable_label(
                                                    next.placement == p,
                                                    p.display_label(),
                                                )
                                                .clicked()
                                            {
                                                next.placement = p;
                                                next.offset = p.default_offset();
                                                changed = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    ui.label(RichText::new("Offset").color(theme::TEXT_SECONDARY));
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut next.offset)
                                                .speed(0.1)
                                                .range(-5.0..=5.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.end_row();

                                    ui.label(
                                        RichText::new("Spacing (m)").color(theme::TEXT_SECONDARY),
                                    );
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut next.spacing_m)
                                                .speed(5.0)
                                                .range(0.0..=10_000.0)
                                                .suffix(" m"),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.end_row();

                                    ui.label(
                                        RichText::new("Font Size").color(theme::TEXT_SECONDARY),
                                    );
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut next.font_size)
                                                .speed(0.5)
                                                .range(6.0..=36.0)
                                                .suffix(" pt"),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.end_row();

                                    ui.label("");
                                    if ui
                                        .checkbox(&mut next.orient_along_line, "Orient along line")
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.end_row();
                                });
                            if changed {
                                *commit_annotation = Some(Some(next));
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
                section_card(ui, "Metadata", |ui| {
                    if can_edit_metadata {
                        egui::Grid::new("havex_elem_attr_meta_edit_grid")
                            .num_columns(2)
                            .spacing([12.0, 4.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Name").color(theme::TEXT_SECONDARY));
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut draft.name)
                                            .desired_width(240.0),
                                    )
                                    .changed()
                                {
                                    draft.dirty = true;
                                }
                                ui.end_row();

                                ui.label(RichText::new("Group").color(theme::TEXT_SECONDARY));
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut draft.group)
                                            .desired_width(240.0),
                                    )
                                    .changed()
                                {
                                    draft.dirty = true;
                                }
                                ui.end_row();
                            });

                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Custom Metadata")
                                .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                .color(theme::TEXT_SECONDARY),
                        );

                        let mut remove_idx: Option<usize> = None;
                        for (idx, (k, v)) in draft.custom.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(k.as_str())
                                        .font(theme::font_mono(theme::SIZE_MICRO))
                                        .color(theme::TEXT_PRIMARY),
                                );
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(v)
                                            .id_salt(("havex_meta_val", idx))
                                            .desired_width(170.0),
                                    )
                                    .changed()
                                {
                                    draft.dirty = true;
                                }
                                if ui.small_button("×").on_hover_text("Remove tag").clicked() {
                                    remove_idx = Some(idx);
                                }
                            });
                        }
                        if let Some(idx) = remove_idx {
                            draft.custom.remove(idx);
                            draft.dirty = true;
                        }

                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.new_custom_key)
                                    .desired_width(110.0)
                                    .hint_text("Key"),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.new_custom_value)
                                    .desired_width(130.0)
                                    .hint_text("Value"),
                            );
                            let can_add = !draft.new_custom_key.trim().is_empty()
                                && !is_reserved_metadata_key(&draft.new_custom_key)
                                && !draft.new_custom_value.is_empty();
                            if ui
                                .add_enabled(can_add, egui::Button::new("Add").small())
                                .clicked()
                            {
                                let key = draft.new_custom_key.trim().to_string();
                                let val = draft.new_custom_value.clone();
                                if let Some((_, existing_val)) = draft
                                    .custom
                                    .iter_mut()
                                    .find(|(k, _)| k.eq_ignore_ascii_case(&key))
                                {
                                    *existing_val = val;
                                } else {
                                    draft.custom.push((key, val));
                                }
                                draft.new_custom_key.clear();
                                draft.new_custom_value.clear();
                                draft.dirty = true;
                            }
                        });

                        if let Some(ref err) = draft.error {
                            ui.colored_label(Color32::from_rgb(245, 105, 105), err);
                        }

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(draft.dirty, egui::Button::new("Apply Metadata"))
                                .clicked()
                            {
                                *commit_metadata = Some(build_metadata_from_draft(draft));
                            }
                            if ui
                                .add_enabled(draft.dirty, egui::Button::new("Reset"))
                                .clicked()
                            {
                                *reset_metadata_draft = true;
                            }
                        });
                    } else {
                        egui::Grid::new("havex_elem_attr_meta_ro_grid")
                            .num_columns(2)
                            .spacing([14.0, 4.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Name").color(theme::TEXT_SECONDARY));
                                ui.label(
                                    live_metadata
                                        .and_then(|m| m.name.as_deref())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or("-"),
                                );
                                ui.end_row();

                                ui.label(RichText::new("Group").color(theme::TEXT_SECONDARY));
                                ui.label(
                                    live_metadata
                                        .and_then(|m| m.group.as_deref())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or("-"),
                                );
                                ui.end_row();

                                if let Some(meta) = live_metadata {
                                    for (k, v) in &meta.custom {
                                        ui.label(
                                            RichText::new(k.as_str()).color(theme::TEXT_SECONDARY),
                                        );
                                        ui.label(v.as_str());
                                        ui.end_row();
                                    }
                                }
                            });
                        ui.add_space(4.0);
                        ui.small(
                            RichText::new("Start Edit Session on this layer to edit metadata.")
                                .color(theme::TEXT_MUTED),
                        );
                    }
                });
            }
        });
}

fn show_stats_element_tab(ui: &mut egui::Ui, el: &InspectedElement) {
    let s = &el.stats;
    let mono = theme::font_mono(theme::SIZE_MICRO);

    egui::ScrollArea::vertical()
        .id_salt("havex_element_stats_elem_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("havex_elem_stats_table")
                .num_columns(6)
                .striped(true)
                .spacing([10.0, 4.0])
                .show(ui, |ui| {
                    for hdr in [
                        "",
                        "Minimum",
                        "Min. Vertex",
                        "Maximum",
                        "Max. Vertex",
                        "Average",
                    ] {
                        ui.label(
                            RichText::new(hdr)
                                .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                .color(theme::TEXT_SECONDARY),
                        );
                    }
                    ui.end_row();

                    let stat_rows = [
                        ("X", s.x, 3usize),
                        ("Y", s.y, 3),
                        ("Z", s.z, 3),
                        ("Grade (%)", s.grade_percent, 2),
                        ("Segment Length", s.segment_length, 3),
                    ];
                    for (label, range, prec) in stat_rows {
                        ui.label(
                            RichText::new(label)
                                .font(theme::font_ui(theme::SIZE_DATA))
                                .color(theme::TEXT_SECONDARY),
                        );
                        if let Some(r) = range {
                            right_aligned_mono(ui, format!("{:.*}", prec, r.min), &mono, None);
                            right_aligned_mono(
                                ui,
                                format!("{}", r.min_vertex),
                                &mono,
                                Some(theme::TEXT_SECONDARY),
                            );
                            right_aligned_mono(ui, format!("{:.*}", prec, r.max), &mono, None);
                            right_aligned_mono(
                                ui,
                                format!("{}", r.max_vertex),
                                &mono,
                                Some(theme::TEXT_SECONDARY),
                            );
                            right_aligned_mono(ui, format!("{:.*}", prec, r.average), &mono, None);
                        } else {
                            for _ in 0..5 {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(RichText::new("-").color(theme::TEXT_MUTED));
                                    },
                                );
                            }
                        }
                        ui.end_row();
                    }
                });

            ui.add_space(10.0);

            section_card(ui, "Length", |ui| {
                egui::Grid::new("havex_elem_stats_length_grid")
                    .num_columns(3)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        for (lbl, val) in [
                            ("Total Length", s.total_length_3d),
                            ("Horizontal", s.horizontal_length_2d),
                            ("Vertical", s.vertical_length),
                        ] {
                            ui.label(RichText::new(lbl).color(theme::TEXT_SECONDARY));
                            ui.label(theme::text_mono(format!("{val:.3}"), theme::SIZE_DATA));
                            ui.label(
                                RichText::new("metres")
                                    .font(theme::font_ui(theme::SIZE_MICRO))
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.end_row();
                        }
                    });
            });
        });
}

fn show_stats_polygon_tab(ui: &mut egui::Ui, el: &InspectedElement) -> bool {
    let mut refresh = false;
    let s = &el.stats;

    if !s.closed || s.area_plan_m2.is_none() {
        ui.label(
            RichText::new(
                "Polygon area requires a closed polyline or polygon with at least 3 unique vertices.",
            )
            .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(6.0);
    }

    egui::Grid::new("havex_elem_stats_poly_grid")
        .num_columns(3)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label(RichText::new("Area Plan").color(theme::TEXT_SECONDARY));
            if let Some(a) = s.area_plan_m2 {
                ui.label(theme::text_mono(
                    format!("{a:.3} m²  ({:.4} ha)", a / 10_000.0),
                    theme::SIZE_DATA,
                ));
            } else {
                ui.label(RichText::new("-").color(theme::TEXT_MUTED));
            }
            ui.label("");
            ui.end_row();

            ui.label(RichText::new("Area View").color(theme::TEXT_SECONDARY));
            if let Some(a) = s.area_view_m2 {
                ui.label(theme::text_mono(format!("{a:.3} m²"), theme::SIZE_DATA));
            } else {
                ui.label(RichText::new("-").color(theme::TEXT_MUTED));
            }
            if ui
                .small_button("Refresh")
                .on_hover_text("Recompute Area View from current 3D camera direction")
                .clicked()
            {
                refresh = true;
            }
            ui.end_row();

            ui.label(RichText::new("Area in Plane").color(theme::TEXT_SECONDARY));
            if let Some(a) = s.area_in_plane_m2 {
                ui.label(theme::text_mono(format!("{a:.3} m²"), theme::SIZE_DATA));
            } else {
                ui.label(RichText::new("-").color(theme::TEXT_MUTED));
            }
            ui.label(
                RichText::new("sq. metres")
                    .font(theme::font_ui(theme::SIZE_MICRO))
                    .color(theme::TEXT_MUTED),
            );
            ui.end_row();

            ui.label(RichText::new("Weighted Centre").color(theme::TEXT_SECONDARY));
            if let Some(c) = s.weighted_centre {
                ui.label(theme::text_mono(
                    format!("E {:.3}   N {:.3}   Z {:.3}", c.x, c.y, c.z),
                    theme::SIZE_DATA,
                ));
            } else {
                ui.label(RichText::new("-").color(theme::TEXT_MUTED));
            }
            ui.label("");
            ui.end_row();
        });

    refresh
}

fn show_stats_duplicates_tab(
    ui: &mut egui::Ui,
    el: &InspectedElement,
    duplicate_tol_m: &mut f64,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Tolerance").color(theme::TEXT_SECONDARY));
        let drag = ui
            .add(
                egui::DragValue::new(duplicate_tol_m)
                    .range(0.0001..=10.0)
                    .speed(0.0005)
                    .max_decimals(4)
                    .suffix(" m"),
            )
            .on_hover_text("3D distance tolerance for duplicate vertex detection");
        if drag.changed() {
            *duplicate_tol_m = duplicate_tol_m.clamp(0.0001, 10.0);
            changed = true;
        }
        ui.separator();
        let count = el.stats.duplicates.len();
        let msg = if count == 0 {
            "No duplicate vertices detected".to_string()
        } else {
            format!("{count} duplicate vertex(es) found")
        };
        let col = if count == 0 {
            theme::COLOR_SUCCESS
        } else {
            theme::COLOR_WARNING
        };
        ui.label(RichText::new(msg).color(col));
    });

    ui.add_space(6.0);

    if el.stats.duplicates.is_empty() {
        return changed;
    }

    let mono = theme::font_mono(theme::SIZE_MICRO);
    let row_h = 18.0_f32;
    let col_w = [56.0_f32, 62.0, 92.0, 74.0, 105.0, 105.0];

    egui::Frame::NONE
        .fill(theme::SURFACE_TABLE_HEADER)
        .inner_margin(Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for (hdr, w) in ["Vertex", "Matches", "Kind", "Dist (m)", "X (E)", "Y (N)"]
                    .iter()
                    .zip(col_w)
                {
                    ui.add_sized(
                        [w, 16.0],
                        egui::Label::new(
                            RichText::new(*hdr)
                                .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                .color(theme::TEXT_SECONDARY),
                        ),
                    );
                }
            });
        });

    egui::ScrollArea::both()
        .id_salt("havex_element_stats_dups_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, el.stats.duplicates.len(), |ui, range| {
            for idx in range {
                let d = el.stats.duplicates[idx];
                let bg = if idx % 2 == 1 {
                    theme::SURFACE_ROW_STRIPE
                } else {
                    Color32::TRANSPARENT
                };
                egui::Frame::NONE
                    .fill(bg)
                    .inner_margin(Margin::symmetric(6, 1))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [col_w[0], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("#{}", d.vertex_index))
                                        .font(mono.clone()),
                                ),
                            );
                            ui.add_sized(
                                [col_w[1], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("#{}", d.matches_vertex))
                                        .font(mono.clone())
                                        .color(theme::TEXT_SECONDARY),
                                ),
                            );
                            ui.add_sized(
                                [col_w[2], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(if d.consecutive {
                                        "Consecutive"
                                    } else {
                                        "Non-adjacent"
                                    })
                                    .font(theme::font_ui(theme::SIZE_MICRO)),
                                ),
                            );
                            ui.add_sized(
                                [col_w[3], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("{:.4}", d.distance_m))
                                        .font(mono.clone()),
                                ),
                            );
                            ui.add_sized(
                                [col_w[4], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("{:.3}", d.position.x))
                                        .font(mono.clone()),
                                ),
                            );
                            ui.add_sized(
                                [col_w[5], row_h - 2.0],
                                egui::Label::new(
                                    RichText::new(format!("{:.3}", d.position.y))
                                        .font(mono.clone()),
                                ),
                            );
                        });
                    });
            }
        });

    changed
}

fn right_aligned_mono(
    ui: &mut egui::Ui,
    text: String,
    font: &egui::FontId,
    color: Option<Color32>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let mut rt = RichText::new(text).font(font.clone());
        if let Some(c) = color {
            rt = rt.color(c);
        }
        ui.label(rt);
    });
}

fn section_card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(theme::SURFACE_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.label(
                RichText::new(title)
                    .font(theme::font_ui_medium(theme::SIZE_MICRO))
                    .color(theme::COLOR_INFO),
            );
            ui.add_space(4.0);
            add_contents(ui);
        });
}
