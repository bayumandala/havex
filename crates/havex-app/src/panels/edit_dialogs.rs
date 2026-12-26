//! Floating dialogs and confirmation modals for CAD Edit Session (E2):
//! - `Edit › Properties` floating window
//! - `Edit › Edit Points` compact tool palette & `< 2` vertex delete confirmation
//! - Dirty edit session confirmation modal (`Save` / `Discard` / `Cancel`)
//! - External modification conflict modal (`Reload from Disk` / `Cancel`)

use crate::state::{
    AppState, ConnectInputMode, DraftingConstraintField, DrapeTargetMode, EditPointsSubMode,
    EditTool, EditToolPhase, ElementOutputMode, EmbayedRepairMode, PendingDirtyAction,
    RotateInputMode, ScaleInputMode, SegmentIntersectPhase, SegmentRotatePhase,
    SetBoundaryApplyMode, SmoothOutputMode, SubdivideInputMode,
};
use egui::{Color32, RichText};
use havex_geom::{
    BoundaryZMode, ClipPolygonMode, ClipScope, ConnectEndpoints, GradeUnit, SubdivideMode, Vec3,
    MAX_BEZIER_SMOOTH_VERTICES,
};
use havex_io::LineTypePattern;

const STANDARD_LINETYPES: [LineTypePattern; 6] = [
    LineTypePattern::Solid,
    LineTypePattern::Dashed,
    LineTypePattern::Dotted,
    LineTypePattern::DashDot,
    LineTypePattern::DashDotDot,
    LineTypePattern::Center,
];

/// Render all E2 + E3 floating edit windows and modals.
/// Returns `true` if the user resolved a `CloseApp` dirty modal and the OS window should close now.
pub fn show_edit_dialogs(ctx: &egui::Context, state: &mut AppState) -> bool {
    show_edit_properties_window(ctx, state);
    show_edit_points_palette(ctx, state);
    show_points_tool_window(ctx, state);
    show_segments_tool_window(ctx, state);
    show_polygons_tool_window(ctx, state);
    show_utilities_tool_window(ctx, state);
    show_edit_tool_window(ctx, state);
    show_edit_points_delete_entity_modal(ctx, state);
    show_edit_conflict_modal(ctx, state);
    show_edit_dirty_confirm_modal(ctx, state)
}

fn show_edit_properties_window(ctx: &egui::Context, state: &mut AppState) {
    if !state.edit.properties_window_open || state.edit.properties_draft.is_none() {
        return;
    }

    let mut open = true;
    let mut apply_clicked = false;
    let mut close_clicked = false;
    let mut convert_action: Option<EditTool> = None;

    let center = ctx.content_rect().center();
    egui::Window::new("Edit Properties")
        .id(egui::Id::unique("havex_edit_properties_window"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .default_width(310.0)
        .show(ctx, |ui| {
            if let Some(draft) = state.edit.properties_draft.as_mut() {
                ui.label(
                    RichText::new(format!(
                        "Selected elements in active layer: {}",
                        draft.entity_refs.len()
                    ))
                    .small()
                    .color(Color32::from_rgb(180, 190, 205)),
                );
                ui.separator();

                if draft.has_polyline {
                    ui.strong("String / Polyline");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.apply_closed, "Closed");
                        ui.add_enabled(
                            draft.apply_closed,
                            egui::Checkbox::new(&mut draft.closed_value, "Closed loop"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.apply_string_id, "String ID");
                        ui.add_enabled(
                            draft.apply_string_id,
                            egui::TextEdit::singleline(&mut draft.string_id_value)
                                .desired_width(160.0)
                                .hint_text("(empty clears ID)"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.apply_linetype, "Linetype");
                        ui.add_enabled_ui(draft.apply_linetype, |ui| {
                            ui.checkbox(&mut draft.clear_linetype, "ByLayer");
                            if !draft.clear_linetype {
                                egui::ComboBox::from_id_salt("edit_prop_linetype")
                                    .selected_text(draft.linetype_value.display_label())
                                    .show_ui(ui, |ui| {
                                        for lt in &STANDARD_LINETYPES {
                                            ui.selectable_value(
                                                &mut draft.linetype_value,
                                                lt.clone(),
                                                lt.display_label(),
                                            );
                                        }
                                    });
                            }
                        });
                    });
                    ui.separator();
                }

                if draft.has_polyline || draft.has_point {
                    ui.strong("Color");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.apply_color, "Override Color");
                        ui.add_enabled_ui(draft.apply_color, |ui| {
                            ui.checkbox(&mut draft.clear_color, "ByLayer");
                            if !draft.clear_color {
                                let mut rgb = [
                                    draft.color_rgba[0],
                                    draft.color_rgba[1],
                                    draft.color_rgba[2],
                                ];
                                if ui.color_edit_button_rgb(&mut rgb).changed() {
                                    draft.color_rgba = [rgb[0], rgb[1], rgb[2], 1.0];
                                }
                            }
                        });
                    });
                    ui.separator();
                }

                if draft.has_text {
                    ui.strong("Text");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.apply_text, "Text");
                        ui.add_enabled(
                            draft.apply_text,
                            egui::TextEdit::singleline(&mut draft.text_value).desired_width(180.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.apply_text_height, "Height (m)");
                        ui.add_enabled(
                            draft.apply_text_height,
                            egui::DragValue::new(&mut draft.text_height_value)
                                .range(0.01..=1000.0)
                                .speed(0.1)
                                .max_decimals(3),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut draft.apply_text_rotation, "Rotation (°)");
                        ui.add_enabled(
                            draft.apply_text_rotation,
                            egui::DragValue::new(&mut draft.text_rotation_deg_value)
                                .range(-360.0..=360.0)
                                .speed(1.0)
                                .max_decimals(2),
                        );
                    });
                    ui.separator();
                }

                if draft.has_polyline || draft.has_point {
                    ui.strong("Convert Type");
                    ui.horizontal(|ui| {
                        if ui
                            .button("To Polygons")
                            .on_hover_text(
                                "Convert selected line(s) or 3+ points to closed polygon(s)",
                            )
                            .clicked()
                        {
                            convert_action = Some(EditTool::ConvertToPolygons);
                        }
                        if ui
                            .button("To Lines")
                            .on_hover_text(
                                "Convert selected polygon(s) or 2+ points to open line(s)",
                            )
                            .clicked()
                        {
                            convert_action = Some(EditTool::ConvertToLines);
                        }
                        if ui
                            .add_enabled(draft.has_polyline, egui::Button::new("To Points"))
                            .on_hover_text("Convert selected line(s)/polygon(s) into vertex points")
                            .clicked()
                        {
                            convert_action = Some(EditTool::ConvertToPoints);
                        }
                    });
                    ui.separator();
                }

                ui.horizontal(|ui| {
                    if ui.button("Apply").clicked() {
                        apply_clicked = true;
                    }
                    if ui.button("Close").clicked() {
                        close_clicked = true;
                    }
                });
            }
        });

    if let Some(conv) = convert_action {
        let res = match conv {
            EditTool::ConvertToPolygons => state.edit_convert_selected_to_polygons(),
            EditTool::ConvertToLines => state.edit_convert_selected_to_lines(),
            EditTool::ConvertToPoints => state.edit_convert_selected_to_points(),
            _ => Ok(0),
        };
        match res {
            Ok(count) if count > 0 => {
                state.clear_viewport_selection();
                state.close_edit_properties();
            }
            Ok(_) => {}
            Err(err) => {
                state.last_error = Some(err.to_string());
            }
        }
    }
    if apply_clicked {
        if let Err(err) = state.apply_edit_properties_draft() {
            state.last_error = Some(err.to_string());
        }
    }
    if !open || close_clicked {
        state.close_edit_properties();
    }
}

fn show_edit_points_palette(ctx: &egui::Context, state: &mut AppState) {
    if state.edit.active_tool != EditTool::EditPoints || !state.is_edit_session_active() {
        return;
    }

    let mut close_tool = false;
    let mut delete_vertex_clicked = false;

    let center = ctx.content_rect().center();
    egui::Window::new("Edit Points")
        .id(egui::Id::unique("havex_edit_points_palette"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .resizable(false)
        .collapsible(true)
        .default_width(240.0)
        .show(ctx, |ui| {
            let active_label = match state.edit.edit_points.active_entity {
                Some((kind, eid)) => format!("{kind:?} #{eid}"),
                None => "None (click a vertex)".to_string(),
            };
            ui.label(RichText::new(format!("Target: {active_label}")).small());
            if let Some(vi) = state.edit.edit_points.selected_vertex {
                ui.label(RichText::new(format!("Selected vertex: #{}", vi + 1)).small());
            }
            ui.separator();

            ui.horizontal(|ui| {
                let is_move = state.edit.edit_points.sub_mode == EditPointsSubMode::MoveVertex;
                if ui.selectable_label(is_move, "Move Vertex").clicked() {
                    state.edit.edit_points.sub_mode = EditPointsSubMode::MoveVertex;
                }
                let is_insert = state.edit.edit_points.sub_mode == EditPointsSubMode::InsertVertex;
                if ui.selectable_label(is_insert, "Insert Vertex").clicked() {
                    state.edit.edit_points.sub_mode = EditPointsSubMode::InsertVertex;
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let can_del = state.edit.edit_points.selected_vertex.is_some();
                if ui
                    .add_enabled(can_del, egui::Button::new("Delete Vertex (Del)"))
                    .clicked()
                {
                    delete_vertex_clicked = true;
                }
                if ui.button("Done (Esc)").clicked() {
                    close_tool = true;
                }
            });
        });

    if delete_vertex_clicked {
        if let Err(err) = state.edit_points_delete_selected_vertex() {
            state.last_error = Some(err.to_string());
        }
    }
    if close_tool {
        state.deactivate_edit_points();
    }
}

fn show_points_tool_window(ctx: &egui::Context, state: &mut AppState) {
    let tool = state.edit.active_tool;
    if !tool.is_points_tool() || !state.is_edit_session_active() {
        return;
    }

    let title = match tool {
        EditTool::PointsMove => "Points — Move",
        EditTool::PointsMoveAll => "Points — Move All",
        EditTool::PointsInsert => "Points — Insert",
        EditTool::PointsInsertAll => "Points — Insert All",
        EditTool::PointsEditZ => "Points — Edit Z",
        EditTool::PointsUpdateSelectVertices => "Points — Update Select Vertices",
        EditTool::PointsDelete => "Points — Delete",
        EditTool::PointsDeleteRange => "Points — Delete Range",
        EditTool::PointsDeleteByNumber => "Points — Delete By Number",
        EditTool::PointsReverse => "Points — Reverse",
        EditTool::PointsReorder => "Points — Reorder",
        EditTool::PointsFilter => "Filter Vertices",
        _ => return,
    };

    let mut do_switch_segment = false;
    let mut do_clear_field: Option<DraftingConstraintField> = None;
    let mut do_apply_edit_z = false;
    let mut do_apply_update_select = false;
    let mut do_reset_path = false;
    let mut do_apply_delete_by_number = false;
    let mut do_clear_delete_by_number_entity = false;
    let mut do_reset_reorder = false;
    let mut do_apply_filter = false;
    let mut do_cancel = false;

    let selected_poly_count = if tool == EditTool::PointsFilter {
        state.active_layer_selected_polyline_ids().len()
    } else {
        0
    };
    let filter_preview = if tool == EditTool::PointsFilter {
        Some(state.points_filter_preview())
    } else {
        None
    };
    let delete_by_number_info: Option<(u64, usize, bool)> =
        if tool == EditTool::PointsDeleteByNumber {
            state
                .edit
                .points_tool
                .delete_by_number_entity_id
                .and_then(|eid| {
                    let active_id = state.edit.active_layer_id.as_deref()?;
                    let raw = state
                        .boundaries
                        .iter()
                        .find(|b| b.id == active_id)
                        .and_then(|b| b.raw_data.as_ref())?;
                    let (_, crate::state::EntitySnapshot::Polyline { polyline, .. }) =
                        crate::state::EntitySnapshot::capture_from_raw(
                            raw,
                            crate::state::EditEntityKind::Polyline,
                            eid,
                        )?
                    else {
                        return None;
                    };
                    Some((eid, polyline.vertices.len(), polyline.closed))
                })
        } else {
            None
        };

    let center = ctx.content_rect().center();
    egui::Window::new(title)
        .id(egui::Id::unique("havex_p2_points_tool_window"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .resizable(false)
        .collapsible(true)
        .default_width(290.0)
        .show(ctx, |ui| {
            let prompt = state.edit.points_tool.step_prompt.clone();
            if !prompt.is_empty() {
                ui.label(
                    RichText::new(prompt)
                        .small()
                        .color(Color32::from_rgb(175, 205, 235)),
                );
                ui.separator();
            }

            if matches!(tool, EditTool::PointsMoveAll | EditTool::PointsInsertAll) {
                ui.horizontal(|ui| {
                    ui.label("Coincidence Tol (m):");
                    ui.add(
                        egui::DragValue::new(&mut state.edit.points_tool.coincidence_tolerance)
                            .range(0.0..=10.0)
                            .speed(0.0001)
                            .max_decimals(5),
                    );
                });
            }

            match tool {
                EditTool::PointsMove | EditTool::PointsMoveAll => {
                    let count = state.edit.points_tool.move_targets.len();
                    if count > 0 {
                        ui.label(
                            RichText::new(format!("Affected vertices: {count}"))
                                .small()
                                .color(Color32::from_rgb(255, 215, 90)),
                        );
                    }
                }
                EditTool::PointsInsert | EditTool::PointsInsertAll => {
                    let count = state.edit.points_tool.insert_targets.len();
                    if count > 0 {
                        ui.label(
                            RichText::new(format!("Active segments: {count}"))
                                .small()
                                .color(Color32::from_rgb(255, 215, 90)),
                        );
                    }
                }
                EditTool::PointsEditZ => {
                    if let Some(target) = state.edit.points_tool.edit_z_target {
                        let target_desc = match target.entity_kind {
                            crate::state::EditEntityKind::Point => {
                                format!(
                                    "Point #{} (Current Z: {:.3} m)",
                                    target.entity_id, target.original_pos.z
                                )
                            }
                            crate::state::EditEntityKind::Polyline => {
                                format!(
                                    "Polyline #{} · Vertex #{} (Current Z: {:.3} m)",
                                    target.entity_id,
                                    target.vertex_index + 1,
                                    target.original_pos.z
                                )
                            }
                            crate::state::EditEntityKind::Text => String::new(),
                        };
                        ui.label(
                            RichText::new(target_desc)
                                .small()
                                .color(Color32::from_rgb(120, 235, 165)),
                        );
                    } else {
                        ui.label(
                            RichText::new(
                                "Click a vertex, point, or segment (nearest vertex) in the active layer.",
                            )
                            .small()
                            .color(Color32::from_rgb(255, 195, 90)),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.label("Mode:");
                        let abs_resp = ui.selectable_value(
                            &mut state.edit.points_tool.edit_z_mode,
                            havex_geom::EditZMode::Absolute,
                            "Absolute",
                        );
                        if abs_resp.clicked() {
                            if let Some(target) = state.edit.points_tool.edit_z_target {
                                state.edit.points_tool.edit_z_value = target.original_pos.z;
                            }
                        }
                        ui.selectable_value(
                            &mut state.edit.points_tool.edit_z_mode,
                            havex_geom::EditZMode::Relative,
                            "Relative (ΔZ)",
                        );
                    });
                    ui.horizontal(|ui| {
                        let lbl = match state.edit.points_tool.edit_z_mode {
                            havex_geom::EditZMode::Absolute => "Elevation Z (m):",
                            havex_geom::EditZMode::Relative => "Delta ΔZ (m):",
                        };
                        ui.label(lbl);
                        let resp = ui.add(
                            egui::DragValue::new(&mut state.edit.points_tool.edit_z_value)
                                .speed(0.1)
                                .max_decimals(4),
                        );
                        if resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && state.edit.points_tool.edit_z_target.is_some()
                        {
                            do_apply_edit_z = true;
                        }
                    });
                    if state.edit.points_tool.edit_z_target.is_some()
                        && !ui.ctx().egui_wants_keyboard_input()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        do_apply_edit_z = true;
                    }
                }
                EditTool::PointsUpdateSelectVertices => {
                    if let Some(picker) = &state.edit.points_tool.path_picker {
                        let count = picker.resolved_indices().len();
                        let status = if picker.is_locked() {
                            format!(
                                "Locked range: {count} vertex(es) (#{} → #{})",
                                picker.start_vertex + 1,
                                picker.active_end() + 1
                            )
                        } else {
                            format!(
                                "Tracking from Start #{} → #{} ({count} vertex(es))",
                                picker.start_vertex + 1,
                                picker.active_end() + 1
                            )
                        };
                        ui.label(
                            RichText::new(status)
                                .small()
                                .color(Color32::from_rgb(120, 235, 165)),
                        );
                        if picker.is_locked() {
                            ui.horizontal(|ui| {
                                ui.label("Relative ΔZ (m):");
                                let resp = ui.add(
                                    egui::DragValue::new(
                                        &mut state.edit.points_tool.update_select_delta_z,
                                    )
                                    .speed(0.1)
                                    .max_decimals(4),
                                );
                                if resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    do_apply_update_select = true;
                                }
                            });
                            if !ui.ctx().egui_wants_keyboard_input()
                                && ui.input(|i| {
                                    i.key_pressed(egui::Key::Enter)
                                        || (i.modifiers.is_none()
                                            && i.key_pressed(egui::Key::Space))
                                })
                            {
                                do_apply_update_select = true;
                            }
                        }
                    } else {
                        ui.label(
                            RichText::new("Click Start vertex on a polyline in the active layer.")
                                .small()
                                .color(Color32::from_rgb(180, 190, 205)),
                        );
                    }
                }
                EditTool::PointsDelete => {
                    ui.label(
                        RichText::new("Minimum Vertex Guard: open string ≥ 2, closed polygon ≥ 3.")
                            .small()
                            .color(Color32::from_rgb(165, 175, 190)),
                    );
                }
                EditTool::PointsDeleteRange => {
                    if let Some(picker) = &state.edit.points_tool.path_picker {
                        let count = picker.resolved_indices().len();
                        ui.label(
                            RichText::new(format!(
                                "Range to delete: #{} → #{} ({count} vertex(es))",
                                picker.start_vertex + 1,
                                picker.active_end() + 1
                            ))
                            .small()
                            .color(Color32::from_rgb(255, 130, 100)),
                        );
                    } else {
                        ui.label(
                            RichText::new(
                                "Click Start vertex, trace along element, click End vertex.",
                            )
                            .small()
                            .color(Color32::from_rgb(180, 190, 205)),
                        );
                    }
                    ui.label(
                        RichText::new("Minimum Vertex Guard: open string ≥ 2, closed polygon ≥ 3.")
                            .small()
                            .color(Color32::from_rgb(165, 175, 190)),
                    );
                }
                EditTool::PointsDeleteByNumber => {
                    if let Some((eid, n, closed)) = delete_by_number_info {
                        let kind = if closed {
                            "closed polygon"
                        } else {
                            "open string"
                        };
                        ui.label(
                            RichText::new(format!("Polyline #{eid} — {n} vertices ({kind})"))
                                .small()
                                .color(Color32::from_rgb(120, 235, 165)),
                        );
                        egui::Grid::new("havex_p3_delete_by_number_grid")
                            .num_columns(2)
                            .spacing([8.0, 4.0])
                            .show(ui, |ui| {
                                ui.label("Start Vertex:");
                                let r1 = ui.add(
                                    egui::TextEdit::singleline(
                                        &mut state.edit.points_tool.delete_by_number_start_text,
                                    )
                                    .desired_width(90.0)
                                    .hint_text("1"),
                                );
                                if r1.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    do_apply_delete_by_number = true;
                                }
                                ui.end_row();

                                ui.label("End Vertex:");
                                let r2 = ui.add(
                                    egui::TextEdit::singleline(
                                        &mut state.edit.points_tool.delete_by_number_end_text,
                                    )
                                    .desired_width(90.0)
                                    .hint_text(format!("{n}")),
                                );
                                if r2.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    do_apply_delete_by_number = true;
                                }
                                ui.end_row();
                            });
                        ui.label(
                            RichText::new(format!(
                                "Leave Start blank = 1, End blank = {n}. Guard: ≥ {}.",
                                havex_geom::min_vertices_for_polyline(closed)
                            ))
                            .small()
                            .color(Color32::from_rgb(155, 165, 180)),
                        );
                        if let Some(err) = &state.edit.points_tool.delete_by_number_error {
                            ui.label(
                                RichText::new(err)
                                    .small()
                                    .color(Color32::from_rgb(255, 115, 100)),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new(
                                "Click 1 polyline in the active layer to show vertex IDs (1..=N).",
                            )
                            .small()
                            .color(Color32::from_rgb(255, 195, 90)),
                        );
                    }
                }
                EditTool::PointsReverse => {
                    ui.label(
                        RichText::new(
                            "Click any polyline in the active layer to reverse its vertex order.",
                        )
                        .small()
                        .color(Color32::from_rgb(180, 190, 205)),
                    );
                }
                EditTool::PointsReorder => {
                    if let Some(rs) = &state.edit.points_tool.reorder_state {
                        let (fwd, bwd) = rs.adjacent_neighbors();
                        let kind = if rs.closed {
                            "closed polygon"
                        } else {
                            "open string (wrap-around)"
                        };
                        ui.label(
                            RichText::new(format!(
                                "Polyline #{} — {} vertices ({kind})",
                                rs.entity_id, rs.num_vertices
                            ))
                            .small()
                            .color(Color32::from_rgb(120, 235, 165)),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Start: #{} · Adjacent choices: #{} or #{}",
                                rs.start_vertex + 1,
                                fwd + 1,
                                bwd + 1
                            ))
                            .small()
                            .color(Color32::from_rgb(255, 215, 90)),
                        );
                        if let Some(next_v) = rs.preview_next_vertex {
                            ui.label(
                                RichText::new(format!(
                                    "Preview direction: #{} → #{} (click to confirm)",
                                    rs.start_vertex + 1,
                                    next_v + 1
                                ))
                                .small()
                                .color(Color32::from_rgb(80, 235, 255)),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new(
                                "Click the new Start vertex on a polyline (> 2 vertices) in the active layer.",
                            )
                            .small()
                            .color(Color32::from_rgb(180, 190, 205)),
                        );
                    }
                }
                EditTool::PointsFilter => {
                    ui.label(
                        RichText::new(format!(
                            "Selected polylines in active layer: {selected_poly_count}"
                        ))
                        .small()
                        .color(if selected_poly_count > 0 {
                            Color32::from_rgb(120, 235, 165)
                        } else {
                            Color32::from_rgb(255, 195, 90)
                        }),
                    );
                    egui::Grid::new("havex_p4_filter_vertices_grid")
                        .num_columns(2)
                        .spacing([8.0, 4.0])
                        .show(ui, |ui| {
                            ui.label("Tolerance (m):");
                            ui.add(
                                egui::DragValue::new(&mut state.edit.points_tool.filter_tolerance)
                                    .range(1e-6..=1e6)
                                    .speed(0.01)
                                    .max_decimals(5),
                            );
                            ui.end_row();

                            ui.label("Method:");
                            let methods = [
                                (havex_geom::VertexFilterMethod::Slope3D, "3D Slope"),
                                (
                                    havex_geom::VertexFilterMethod::Horizontal2D,
                                    "2D Horizontal",
                                ),
                                (havex_geom::VertexFilterMethod::FromSegment, "From Segment"),
                                (havex_geom::VertexFilterMethod::FromLine, "From Line"),
                                (havex_geom::VertexFilterMethod::DeltaX, "X"),
                                (havex_geom::VertexFilterMethod::DeltaY, "Y"),
                                (havex_geom::VertexFilterMethod::DeltaZ, "Z"),
                            ];
                            let cur_label = methods
                                .iter()
                                .find(|(m, _)| *m == state.edit.points_tool.filter_method)
                                .map(|(_, l)| *l)
                                .unwrap_or("3D Slope");
                            egui::ComboBox::from_id_salt("havex_p4_filter_method_combo")
                                .selected_text(cur_label)
                                .width(140.0)
                                .show_ui(ui, |ui| {
                                    for (m, lbl) in methods {
                                        ui.selectable_value(
                                            &mut state.edit.points_tool.filter_method,
                                            m,
                                            lbl,
                                        );
                                    }
                                });
                            ui.end_row();
                        });

                    if let Some(preview) = &filter_preview {
                        if selected_poly_count > 0 {
                            let count_color = if preview.would_violate_guard {
                                Color32::from_rgb(255, 100, 90)
                            } else if preview.remove_count > 0 {
                                Color32::from_rgb(255, 145, 95)
                            } else {
                                Color32::from_rgb(165, 175, 190)
                            };
                            ui.label(
                                RichText::new(format!(
                                    "Live preview: {} of {} vertex(es) will be removed (marked red)",
                                    preview.remove_count, preview.total_vertices
                                ))
                                .small()
                                .color(count_color),
                            );
                        }
                        if let Some(warn) = &preview.warning {
                            ui.label(
                                RichText::new(warn)
                                    .small()
                                    .color(Color32::from_rgb(255, 140, 80)),
                            );
                        }
                    }
                    ui.label(
                        RichText::new(
                            "Open string endpoints preserved. Guard: open ≥ 2, closed ≥ 3.",
                        )
                        .small()
                        .color(Color32::from_rgb(155, 165, 180)),
                    );
                    if let Some(err) = &state.edit.points_tool.filter_error {
                        ui.label(
                            RichText::new(err)
                                .small()
                                .color(Color32::from_rgb(255, 115, 100)),
                        );
                    }
                }
                _ => {}
            }

            if matches!(
                tool,
                EditTool::PointsMove
                    | EditTool::PointsMoveAll
                    | EditTool::PointsInsert
                    | EditTool::PointsInsertAll
            ) {
                if let Some(badge) = state.edit.drafting_constraints.hud_badge_text() {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Locks: {badge}"))
                                .small()
                                .color(Color32::from_rgb(90, 235, 255)),
                        );
                        if state
                            .edit
                            .drafting_constraints
                            .is_field_locked(DraftingConstraintField::Distance2D)
                            && ui.small_button("×D").clicked()
                        {
                            do_clear_field = Some(DraftingConstraintField::Distance2D);
                        }
                        if state
                            .edit
                            .drafting_constraints
                            .is_field_locked(DraftingConstraintField::AzimuthDeg)
                            && ui.small_button("×A").clicked()
                        {
                            do_clear_field = Some(DraftingConstraintField::AzimuthDeg);
                        }
                        if state
                            .edit
                            .drafting_constraints
                            .is_field_locked(DraftingConstraintField::ElevationZ)
                            && ui.small_button("×Z").clicked()
                        {
                            do_clear_field = Some(DraftingConstraintField::ElevationZ);
                        }
                    });
                }

                ui.label(
                    RichText::new("Constraints: Ctrl+D (Dist) · Ctrl+A (Azimuth) · Ctrl+F (Z)")
                        .small()
                        .color(Color32::from_rgb(145, 155, 170)),
                );
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                match tool {
                    EditTool::PointsInsert | EditTool::PointsInsertAll => {
                        let has_seg = !state.edit.points_tool.insert_targets.is_empty();
                        if ui
                            .add_enabled(has_seg, egui::Button::new("Switch Segment (Q)"))
                            .clicked()
                        {
                            do_switch_segment = true;
                        }
                    }
                    EditTool::PointsEditZ => {
                        let has_target = state.edit.points_tool.edit_z_target.is_some();
                        if ui
                            .add_enabled(has_target, egui::Button::new("Apply (Enter)"))
                            .clicked()
                        {
                            do_apply_edit_z = true;
                        }
                    }
                    EditTool::PointsUpdateSelectVertices => {
                        let locked = state
                            .edit
                            .points_tool
                            .path_picker
                            .as_ref()
                            .is_some_and(|p| p.is_locked());
                        if ui
                            .add_enabled(locked, egui::Button::new("Apply (Enter)"))
                            .clicked()
                        {
                            do_apply_update_select = true;
                        }
                        if state.edit.points_tool.path_picker.is_some()
                            && ui.button("Reselect").clicked()
                        {
                            do_reset_path = true;
                        }
                    }
                    EditTool::PointsDeleteRange => {
                        if state.edit.points_tool.path_picker.is_some()
                            && ui.button("Reset Start").clicked()
                        {
                            do_reset_path = true;
                        }
                    }
                    EditTool::PointsDeleteByNumber => {
                        if ui
                            .add_enabled(delete_by_number_info.is_some(), egui::Button::new("OK"))
                            .clicked()
                        {
                            do_apply_delete_by_number = true;
                        }
                        if delete_by_number_info.is_some() && ui.button("Change Element").clicked()
                        {
                            do_clear_delete_by_number_entity = true;
                        }
                    }
                    EditTool::PointsReorder => {
                        if state.edit.points_tool.reorder_state.is_some()
                            && ui.button("Reset Start").clicked()
                        {
                            do_reset_reorder = true;
                        }
                    }
                    EditTool::PointsFilter
                        if ui
                            .add_enabled(selected_poly_count > 0, egui::Button::new("Apply"))
                            .clicked() =>
                    {
                        do_apply_filter = true;
                    }
                    _ => {}
                }
                if ui.button("Done (Esc)").clicked() {
                    do_cancel = true;
                }
            });
        });

    if let Some(field) = do_clear_field {
        state.edit.drafting_constraints.clear_field(field);
    }
    if do_switch_segment {
        state.points_insert_switch_segment();
    }
    if do_apply_edit_z {
        let mode = state.edit.points_tool.edit_z_mode;
        let val = state.edit.points_tool.edit_z_value;
        if let Err(err) = state.points_edit_z_apply(mode, val) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_apply_update_select {
        let dz = state.edit.points_tool.update_select_delta_z;
        if let Err(err) = state.points_update_select_vertices_apply(dz) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_reset_path {
        state.points_path_reset();
    }
    if do_apply_delete_by_number {
        let start_s = state.edit.points_tool.delete_by_number_start_text.clone();
        let end_s = state.edit.points_tool.delete_by_number_end_text.clone();
        if let Err(err) = state.points_delete_by_number_apply(&start_s, &end_s) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_clear_delete_by_number_entity {
        state.edit.points_tool.delete_by_number_entity_id = None;
        state.edit.points_tool.delete_by_number_start_text.clear();
        state.edit.points_tool.delete_by_number_end_text.clear();
        state.edit.points_tool.delete_by_number_error = None;
    }
    if do_reset_reorder {
        state.points_reorder_reset();
    }
    if do_apply_filter {
        let method = state.edit.points_tool.filter_method;
        let tol = state.edit.points_tool.filter_tolerance;
        if let Err(err) = state.points_filter_apply(method, tol) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_cancel {
        state.cancel_points_tool();
    }
}

fn show_segments_tool_window(ctx: &egui::Context, state: &mut AppState) {
    let tool = state.edit.active_tool;
    if !tool.is_segments_tool() || !state.is_edit_session_active() {
        return;
    }

    let title = match tool {
        EditTool::SegmentsDelete => "Segments — Delete",
        EditTool::SegmentsMove => "Segments — Move",
        EditTool::SegmentsMoveCentre => "Segments — Move Centre",
        EditTool::SegmentsMoveFixed => "Segments — Move Fixed",
        EditTool::SegmentsIntersectTrim => "Segments — Intersect & Trim",
        EditTool::SegmentsGrade => "Grade Segments",
        EditTool::SegmentsUniformGrade => "Segments — Uniform Grade",
        EditTool::SegmentsRotate => "Segments — Rotate",
        _ => return,
    };

    let mut do_use_midpoint = false;
    let mut do_apply_rotate = false;
    let mut do_reset_pivot = false;
    let mut do_toggle_intersect_z = false;
    let mut do_apply_intersect = false;
    let mut do_repick_intersect = false;
    let mut do_apply_grade = false;
    let mut do_repick_grade = false;
    let mut do_clear_field: Option<DraftingConstraintField> = None;
    let mut do_cancel = false;

    let center = ctx.content_rect().center();
    egui::Window::new(title)
        .id(egui::Id::unique("havex_s2_segments_tool_window"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .resizable(false)
        .collapsible(true)
        .default_width(290.0)
        .show(ctx, |ui| {
            let prompt = state.edit.segments_tool.step_prompt.clone();
            if !prompt.is_empty() {
                ui.label(
                    RichText::new(prompt)
                        .small()
                        .color(Color32::from_rgb(175, 205, 235)),
                );
                ui.separator();
            }

            if let Some(seg) = state.edit.segments_tool.active_segment {
                ui.label(
                    RichText::new(format!(
                        "Active segment: Polyline #{} · Segment #{}",
                        seg.entity_id,
                        seg.segment_index + 1
                    ))
                    .small()
                    .color(Color32::from_rgb(255, 215, 90)),
                );
            }

            if tool == EditTool::SegmentsRotate {
                match state.edit.segments_tool.rotate_phase {
                    SegmentRotatePhase::PickSegment => {
                        ui.label(
                            RichText::new("Step 1/3: Click a segment in the active layer.")
                                .small()
                                .color(Color32::from_rgb(180, 190, 205)),
                        );
                    }
                    SegmentRotatePhase::PickPivot => {
                        ui.label(
                            RichText::new(
                                "Step 2/3: Click pivot point (S/E snap) or use segment midpoint.",
                            )
                            .small()
                            .color(Color32::from_rgb(120, 235, 165)),
                        );
                        if ui.button("Use Midpoint (Enter)").clicked() {
                            do_use_midpoint = true;
                        }
                    }
                    SegmentRotatePhase::RotateDrag => {
                        if let Some(pivot) = state.edit.segments_tool.rotate_pivot {
                            ui.label(
                                RichText::new(format!(
                                    "Pivot: E {:.3}, N {:.3}, Z {:.3}",
                                    pivot.x, pivot.y, pivot.z
                                ))
                                .small()
                                .color(Color32::from_rgb(120, 235, 165)),
                            );
                        }
                        ui.horizontal(|ui| {
                            ui.label("Angle (° CW):");
                            let resp = ui.add(
                                egui::DragValue::new(
                                    &mut state.edit.segments_tool.rotate_angle_deg,
                                )
                                .range(-360.0..=360.0)
                                .speed(0.5)
                                .max_decimals(3),
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                do_apply_rotate = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.button("Apply (Enter)").clicked() {
                                do_apply_rotate = true;
                            }
                            if ui.button("Repick Pivot").clicked() {
                                do_reset_pivot = true;
                            }
                        });
                    }
                }
            }

            if tool == EditTool::SegmentsIntersectTrim {
                ui.checkbox(
                    &mut state.edit.segments_tool.connect_intersected_segments,
                    "Connect Intersected Segments",
                );
                match state.edit.segments_tool.intersect_phase {
                    SegmentIntersectPhase::PickFirstSegment => {
                        ui.label(
                            RichText::new("Step 1/3: Click segment 1 on the side to keep.")
                                .small()
                                .color(Color32::from_rgb(180, 190, 205)),
                        );
                    }
                    SegmentIntersectPhase::PickSecondSegment => {
                        if let Some(first) = state.edit.segments_tool.intersect_first {
                            ui.label(
                                RichText::new(format!(
                                    "Segment 1: Polyline #{} · Segment #{}",
                                    first.entity_id,
                                    first.segment_index + 1
                                ))
                                .small()
                                .color(Color32::from_rgb(255, 215, 90)),
                            );
                        }
                        ui.label(
                            RichText::new("Step 2/3: Click segment 2 on the side to keep.")
                                .small()
                                .color(Color32::from_rgb(120, 235, 165)),
                        );
                    }
                    SegmentIntersectPhase::PreviewConfirm => {
                        if let Some(preview) = &state.edit.segments_tool.intersect_preview {
                            let pt = preview.active_point();
                            let z1 = preview.intersection.point_z1.z;
                            let z2 = preview.intersection.point_z2.z;
                            ui.label(
                                RichText::new(format!(
                                    "Intersection: E {:.3}, N {:.3}",
                                    pt.x, pt.y
                                ))
                                .small()
                                .color(Color32::from_rgb(120, 235, 165)),
                            );
                            let z_text = if preview.use_z2 {
                                format!("Z1: {z1:.3} m  |  Z2: {z2:.3} m [Active]")
                            } else {
                                format!("Z1: {z1:.3} m [Active]  |  Z2: {z2:.3} m")
                            };
                            ui.label(
                                RichText::new(z_text)
                                    .small()
                                    .color(Color32::from_rgb(60, 235, 255)),
                            );
                            ui.horizontal(|ui| {
                                if ui.button("Toggle Z1/Z2 (Space)").clicked() {
                                    do_toggle_intersect_z = true;
                                }
                                if ui.button("Apply (Enter)").clicked() {
                                    do_apply_intersect = true;
                                }
                                if ui.button("Repick").clicked() {
                                    do_repick_intersect = true;
                                }
                            });
                        }
                    }
                }
            }

            if matches!(tool, EditTool::SegmentsGrade | EditTool::SegmentsUniformGrade) {
                match &state.edit.segments_tool.grade_path_picker {
                    None => {
                        ui.label(
                            RichText::new("Step 1: Click start segment (green) in the active layer.")
                                .small()
                                .color(Color32::from_rgb(180, 190, 205)),
                        );
                    }
                    Some(picker) if !picker.is_locked() => {
                        let seg_count = picker.resolved_indices().len();
                        ui.label(
                            RichText::new(format!(
                                "Polyline #{} · Start Seg #{} -> Hover Seg #{} ({seg_count} segment(s))",
                                picker.entity_id,
                                picker.start_vertex + 1,
                                picker.hover_vertex + 1,
                            ))
                            .small()
                            .color(Color32::from_rgb(120, 235, 165)),
                        );
                        ui.label(
                            RichText::new(
                                "Step 2: Move cursor along element and click end segment (red).",
                            )
                            .small()
                            .color(Color32::from_rgb(180, 190, 205)),
                        );
                    }
                    Some(picker) => {
                        let seg_count = picker.resolved_indices().len();
                        ui.label(
                            RichText::new(format!(
                                "Locked: Polyline #{} · Seg #{} -> Seg #{} ({seg_count} segment(s))",
                                picker.entity_id,
                                picker.start_vertex + 1,
                                picker.active_end() + 1,
                            ))
                            .small()
                            .color(Color32::from_rgb(60, 235, 255)),
                        );
                    }
                }

                if tool == EditTool::SegmentsGrade {
                    ui.separator();
                    let unit_label = |u: GradeUnit| match u {
                        GradeUnit::Percent => "% (Persen)",
                        GradeUnit::RatioOneToN => "1:n (Rasio H:V)",
                        GradeUnit::Degrees => "Deg (°)",
                    };
                    ui.horizontal(|ui| {
                        ui.label("New Grade Value:");
                        let resp = ui.add(
                            egui::DragValue::new(&mut state.edit.segments_tool.grade_value)
                                .speed(0.1)
                                .max_decimals(4),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            do_apply_grade = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Unit:");
                        egui::ComboBox::from_id_salt("havex_s4_grade_unit_combo")
                            .selected_text(unit_label(state.edit.segments_tool.grade_unit))
                            .show_ui(ui, |ui| {
                                for u in [
                                    GradeUnit::Percent,
                                    GradeUnit::RatioOneToN,
                                    GradeUnit::Degrees,
                                ] {
                                    ui.selectable_value(
                                        &mut state.edit.segments_tool.grade_unit,
                                        u,
                                        unit_label(u),
                                    );
                                }
                            });
                    });
                    let is_locked = state
                        .edit
                        .segments_tool
                        .grade_path_picker
                        .as_ref()
                        .is_some_and(|p| p.is_locked());
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(is_locked, |ui| {
                            if ui.button("Apply (Enter)").clicked() {
                                do_apply_grade = true;
                            }
                        });
                        if state.edit.segments_tool.grade_path_picker.is_some()
                            && ui.button("Repick Range").clicked()
                        {
                            do_repick_grade = true;
                        }
                    });
                } else if state.edit.segments_tool.grade_path_picker.is_some()
                    && ui.button("Repick Start").clicked()
                {
                    do_repick_grade = true;
                }
            }

            if state.edit.drafting_constraints.is_any_locked() {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Locks:").small());
                    if let Some(d) = state.edit.drafting_constraints.constraints.lock_distance_2d {
                        if ui.small_button(format!("D: {d:.3} m ×")).clicked() {
                            do_clear_field = Some(DraftingConstraintField::Distance2D);
                        }
                    }
                    if let Some(az) = state.edit.drafting_constraints.constraints.lock_azimuth_deg {
                        if ui.small_button(format!("Az: {az:.2}° ×")).clicked() {
                            do_clear_field = Some(DraftingConstraintField::AzimuthDeg);
                        }
                    }
                    if let Some(z) = state.edit.drafting_constraints.constraints.lock_z {
                        if ui.small_button(format!("Z: {z:.3} m ×")).clicked() {
                            do_clear_field = Some(DraftingConstraintField::ElevationZ);
                        }
                    }
                });
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Done (Esc)").clicked() {
                    do_cancel = true;
                }
            });
        });

    if let Some(field) = do_clear_field {
        state.edit.drafting_constraints.clear_field(field);
    }
    if do_use_midpoint {
        if let Err(err) = state.segments_rotate_use_midpoint_pivot() {
            state.last_error = Some(err.to_string());
        }
    }
    if do_apply_rotate {
        if let Err(err) = state.segments_rotate_commit_current() {
            state.last_error = Some(err.to_string());
        }
    }
    if do_reset_pivot {
        if let Some(seg) = state.edit.segments_tool.active_segment {
            if let Err(err) = state.segments_rotate_select_segment(
                seg.entity_id,
                seg.segment_index,
                seg.anchor_point,
            ) {
                state.last_error = Some(err.to_string());
            }
        }
    }
    if do_toggle_intersect_z {
        state.segments_intersect_toggle_z();
    }
    if do_apply_intersect {
        if let Err(err) = state.segments_intersect_commit() {
            state.last_error = Some(err.to_string());
        }
    }
    if do_repick_intersect {
        state.edit.segments_tool.reset_workflow();
        state.edit.segments_tool.step_prompt =
            "Segments › Intersect & Trim (1/3): Click segment 1 on the side to keep (Esc to exit)."
                .to_string();
    }
    if do_apply_grade {
        if let Err(err) = state.segments_grade_apply_current() {
            state.last_error = Some(err.to_string());
        }
    }
    if do_repick_grade {
        state.edit.segments_tool.grade_path_picker = None;
        state.edit.segments_tool.step_prompt = if tool == EditTool::SegmentsGrade {
            "Segments › Grade (1/3): Click start segment (green) in the active layer (Esc to exit)."
                .to_string()
        } else {
            "Segments › Uniform Grade (1/2): Click start segment (green) in the active layer (Esc to exit)."
                .to_string()
        };
    }
    if do_cancel {
        state.cancel_segments_tool();
    }
}

fn show_polygons_tool_window(ctx: &egui::Context, state: &mut AppState) {
    let tool = state.edit.active_tool;
    if !tool.is_polygons_tool() || !state.is_edit_session_active() {
        return;
    }

    let title = match tool {
        EditTool::PolygonsSplit => "Polygons — Polygon Split",
        EditTool::PolygonsBounding => "Polygons — Bounding",
        EditTool::PolygonsIntersect => "Polygons — Intersect",
        EditTool::PolygonsExclude => "Polygons — Exclude",
        EditTool::PolygonsMerge => "Polygons — Merge",
        _ => "Polygons",
    };

    let mut open = true;
    let mut do_reset_pick = false;
    let mut do_cancel = false;

    egui::Window::new(title)
        .id(egui::Id::unique("havex_polygons_tool_window"))
        .default_pos(egui::pos2(300.0, 140.0))
        .constrain(true)
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .default_width(340.0)
        .show(ctx, |ui| {
            let prompt = state.edit.polygons_tool.step_prompt.clone();
            if !prompt.is_empty() {
                ui.label(
                    RichText::new(prompt)
                        .small()
                        .color(Color32::from_rgb(175, 205, 235)),
                );
                ui.separator();
            }

            let pt = &mut state.edit.polygons_tool;
            ui.checkbox(&mut pt.use_3d_polygon_drawing, "Use 3D Polygon Drawing");
            ui.checkbox(&mut pt.delete_original_polygons, "Delete Original Polygons");
            if tool == EditTool::PolygonsMerge {
                ui.checkbox(&mut pt.merge_use_first_plane, "Use plane of first polygon");
            }

            if let Some(err) = state.edit.polygons_tool.error_message.as_deref() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(err)
                        .small()
                        .color(Color32::from_rgb(245, 115, 115)),
                );
            }

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Reset Pick").clicked() {
                    do_reset_pick = true;
                }
                if ui.button("Close (Esc)").clicked() {
                    do_cancel = true;
                }
            });
        });

    if !open {
        do_cancel = true;
    }
    if do_reset_pick {
        state.polygons_tool_reset_pick();
    }
    if do_cancel {
        state.cancel_polygons_tool();
    }
}

fn show_utilities_tool_window(ctx: &egui::Context, state: &mut AppState) {
    let tool = state.edit.active_tool;
    if !tool.is_utilities_tool() || !state.is_edit_session_active() {
        return;
    }

    let title = match tool {
        EditTool::UtilitiesRepairDuplicates => "Repair Data — Remove Duplicate Points",
        EditTool::UtilitiesRepairSelfIntersections => "Repair Data — Remove Self-Intersections",
        EditTool::UtilitiesRepairEmbayed => "Repair Data — Remove Embayed Sections",
        EditTool::UtilitiesRepairSpikes => "Remove Spikes",
        EditTool::UtilitiesSmoothString => "Smooth String",
        EditTool::UtilitiesSmoothApproximation => "Smooth Approximation",
        EditTool::UtilitiesSmoothBezier => "Smooth Line Bezier",
        EditTool::UtilitiesClipToPolygon => "Clip to Polygon",
        EditTool::UtilitiesClipSelectionSet => "Clip Selection Set",
        EditTool::UtilitiesClipFenceElements => "Clip Fence Elements",
        EditTool::UtilitiesSetToBoundary => "Set to Boundary",
        EditTool::UtilitiesTrimToBoundary => "Trim to Boundary",
        EditTool::UtilitiesExtendToBoundary => "Extend to Boundary",
        _ => return,
    };

    let selected_ids = state.active_layer_selected_polyline_ids();
    let selected_poly_count = selected_ids.len();

    let embayed_auto_preview = if tool == EditTool::UtilitiesRepairEmbayed
        && state.edit.utilities_tool.embayed_mode == EmbayedRepairMode::Automatic
    {
        Some(state.utilities_embayed_auto_preview(&selected_ids))
    } else {
        None
    };
    let spikes_preview = if tool == EditTool::UtilitiesRepairSpikes {
        Some(state.utilities_spikes_preview(
            &selected_ids,
            state.edit.utilities_tool.spikes_max_angle_deg,
        ))
    } else {
        None
    };

    let resolve_boundary_label = |bnd_ref: Option<&(String, u64)>| -> Option<String> {
        let (lid, eid) = bnd_ref?;
        let layer_name = state
            .boundaries
            .iter()
            .find(|b| &b.id == lid)
            .map(|b| b.name.as_str())
            .unwrap_or(lid.as_str());
        Some(format!("#{eid} ({layer_name})"))
    };
    let clip_boundary_label =
        resolve_boundary_label(state.edit.utilities_tool.clip_boundary_ref.as_ref());
    let set_boundary_label =
        resolve_boundary_label(state.edit.utilities_tool.set_boundary_ref.as_ref());

    let mut do_apply_duplicates = false;
    let mut do_cycle_self_intersect = false;
    let mut do_confirm_self_intersect = false;
    let mut do_apply_embayed_auto = false;
    let mut do_toggle_embayed_manual = false;
    let mut do_confirm_embayed_manual = false;
    let mut do_reset_embayed_manual = false;
    let mut do_apply_spikes = false;
    let mut do_apply_smooth = false;
    let mut do_switch_boundary = false;
    let mut do_apply_clip = false;
    let mut do_cancel = false;

    let center = ctx.content_rect().center();
    egui::Window::new(title)
        .id(egui::Id::unique("havex_u2_utilities_tool_window"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .resizable(false)
        .collapsible(true)
        .default_width(310.0)
        .show(ctx, |ui| {
            let prompt = state.edit.utilities_tool.step_prompt.clone();
            if !prompt.is_empty() {
                ui.label(
                    RichText::new(prompt)
                        .small()
                        .color(Color32::from_rgb(175, 205, 235)),
                );
                ui.separator();
            }

            let ut = &mut state.edit.utilities_tool;
            match tool {
                EditTool::UtilitiesRepairDuplicates => {
                    ui.label(
                        RichText::new(format!(
                            "Selected polylines in active layer: {selected_poly_count}"
                        ))
                        .small()
                        .color(if selected_poly_count > 0 {
                            Color32::from_rgb(120, 235, 165)
                        } else {
                            Color32::from_rgb(255, 195, 90)
                        }),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Tolerance (m):");
                        ui.add(
                            egui::DragValue::new(&mut ut.duplicate_tolerance_m)
                                .range(0.0..=1000.0)
                                .speed(0.0001)
                                .max_decimals(6),
                        );
                    });
                    ui.label(
                        RichText::new(
                            "Removes consecutive duplicates (or click elements one by one). Guard: open ≥ 2, closed ≥ 3.",
                        )
                        .small()
                        .color(Color32::from_rgb(155, 165, 180)),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(selected_poly_count > 0, egui::Button::new("Apply"))
                            .clicked()
                        {
                            do_apply_duplicates = true;
                        }
                        if ui.button("Exit (Q/Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::UtilitiesRepairSelfIntersections => {
                    if let Some(eid) = ut.self_intersect_target_id {
                        let total = ut.self_intersect_candidates.len();
                        let cur = if total > 0 {
                            (ut.self_intersect_candidate_idx % total) + 1
                        } else {
                            0
                        };
                        ui.label(
                            RichText::new(format!(
                                "Target Polyline #{eid} · Loop candidate {cur}/{total}"
                            ))
                            .small()
                            .color(Color32::from_rgb(80, 235, 255)),
                        );
                        ui.horizontal(|ui| {
                            if total > 1 && ui.button("Cycle Loop (Space)").clicked() {
                                do_cycle_self_intersect = true;
                            }
                            if ui.button("Confirm (Enter/Q)").clicked() {
                                do_confirm_self_intersect = true;
                            }
                            if ui.button("Exit (Q/Esc)").clicked() {
                                do_cancel = true;
                            }
                        });
                    } else {
                        ui.label(
                            RichText::new(
                                "Click a polyline in the active layer to detect 2D XY self-intersections.",
                            )
                            .small()
                            .color(Color32::from_rgb(180, 190, 205)),
                        );
                        if ui.button("Exit (Q/Esc)").clicked() {
                            do_cancel = true;
                        }
                    }
                }
                EditTool::UtilitiesRepairEmbayed => {
                    ui.horizontal(|ui| {
                        ui.label("Mode:");
                        ui.selectable_value(
                            &mut ut.embayed_mode,
                            EmbayedRepairMode::Automatic,
                            "Automatic",
                        );
                        ui.selectable_value(
                            &mut ut.embayed_mode,
                            EmbayedRepairMode::Manual,
                            "Manual",
                        );
                    });
                    ui.separator();

                    match ut.embayed_mode {
                        EmbayedRepairMode::Automatic => {
                            ui.label(
                                RichText::new(format!(
                                    "Selected polylines in active layer: {selected_poly_count}"
                                ))
                                .small()
                                .color(if selected_poly_count > 0 {
                                    Color32::from_rgb(120, 235, 165)
                                } else {
                                    Color32::from_rgb(255, 195, 90)
                                }),
                            );
                            ui.horizontal(|ui| {
                                ui.label("Max Neck Width (m):");
                                ui.add(
                                    egui::DragValue::new(&mut ut.embayed_max_neck_width)
                                        .range(1e-4..=1_000_000.0)
                                        .speed(0.1)
                                        .max_decimals(4),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut ut.embayed_remove_spikes_first, "Remove Spikes");
                                ui.label("Angle (°):");
                                ui.add_enabled(
                                    ut.embayed_remove_spikes_first,
                                    egui::DragValue::new(&mut ut.embayed_spike_angle_deg)
                                        .range(0.1..=180.0)
                                        .speed(0.5)
                                        .max_decimals(2),
                                );
                            });
                            if let Some(preview) = &embayed_auto_preview {
                                if selected_poly_count > 0 {
                                    let count_col = if preview.would_violate_guard {
                                        Color32::from_rgb(255, 100, 90)
                                    } else if preview.total_removed_count > 0 {
                                        Color32::from_rgb(255, 145, 95)
                                    } else {
                                        Color32::from_rgb(165, 175, 190)
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "Live preview: {} vertex(es) will be removed (marked red)",
                                            preview.total_removed_count
                                        ))
                                        .small()
                                        .color(count_col),
                                    );
                                }
                                if let Some(warn) = &preview.warning {
                                    ui.label(
                                        RichText::new(warn)
                                            .small()
                                            .color(Color32::from_rgb(255, 140, 80)),
                                    );
                                }
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(selected_poly_count > 0, egui::Button::new("Apply"))
                                    .clicked()
                                {
                                    do_apply_embayed_auto = true;
                                }
                                if ui.button("Exit (Q/Esc)").clicked() {
                                    do_cancel = true;
                                }
                            });
                        }
                        EmbayedRepairMode::Manual => {
                            if let Some(eid) = ut.embayed_manual_entity_id {
                                let start_lbl = ut
                                    .embayed_manual_start_idx
                                    .map_or_else(|| "-".to_string(), |v| format!("#{}", v + 1));
                                let end_lbl = ut
                                    .embayed_manual_end_idx
                                    .map_or_else(|| "pending".to_string(), |v| format!("#{}", v + 1));
                                ui.label(
                                    RichText::new(format!(
                                        "Polyline #{eid} · Start {start_lbl} → End {end_lbl}"
                                    ))
                                    .small()
                                    .color(Color32::from_rgb(120, 235, 165)),
                                );
                            } else {
                                ui.label(
                                    RichText::new(
                                        "Click Start vertex, then End vertex on a polyline in the active layer.",
                                    )
                                    .small()
                                    .color(Color32::from_rgb(180, 190, 205)),
                                );
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ut.embayed_manual_end_idx.is_some() {
                                    if ui.button("Switch Side (Space)").clicked() {
                                        do_toggle_embayed_manual = true;
                                    }
                                    if ui.button("Confirm (Enter/Q)").clicked() {
                                        do_confirm_embayed_manual = true;
                                    }
                                }
                                if ut.embayed_manual_start_idx.is_some()
                                    && ui.button("Reset").clicked()
                                {
                                    do_reset_embayed_manual = true;
                                }
                                if ui.button("Exit (Q/Esc)").clicked() {
                                    do_cancel = true;
                                }
                            });
                        }
                    }
                }
                EditTool::UtilitiesRepairSpikes => {
                    ui.label(
                        RichText::new(format!(
                            "Selected polylines in active layer: {selected_poly_count}"
                        ))
                        .small()
                        .color(if selected_poly_count > 0 {
                            Color32::from_rgb(120, 235, 165)
                        } else {
                            Color32::from_rgb(255, 195, 90)
                        }),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Max Spike Angle (°):");
                        ui.add(
                            egui::DragValue::new(&mut ut.spikes_max_angle_deg)
                                .range(0.1..=180.0)
                                .speed(0.5)
                                .max_decimals(2),
                        );
                    });
                    if let Some(preview) = &spikes_preview {
                        if selected_poly_count > 0 {
                            let count_col = if preview.would_violate_guard {
                                Color32::from_rgb(255, 100, 90)
                            } else if preview.total_removed_count > 0 {
                                Color32::from_rgb(255, 145, 95)
                            } else {
                                Color32::from_rgb(165, 175, 190)
                            };
                            ui.label(
                                RichText::new(format!(
                                    "Live preview: {} spike vertex(es) will be removed (marked red)",
                                    preview.total_removed_count
                                ))
                                .small()
                                .color(count_col),
                            );
                        }
                        if let Some(warn) = &preview.warning {
                            ui.label(
                                RichText::new(warn)
                                    .small()
                                    .color(Color32::from_rgb(255, 140, 80)),
                            );
                        }
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(selected_poly_count > 0, egui::Button::new("Apply"))
                            .clicked()
                        {
                            do_apply_spikes = true;
                        }
                        if ui.button("Exit (Q/Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::UtilitiesSmoothString
                | EditTool::UtilitiesSmoothApproximation
                | EditTool::UtilitiesSmoothBezier => {
                    ui.label(
                        RichText::new(format!(
                            "Selected polylines in active layer: {selected_poly_count}"
                        ))
                        .small()
                        .color(if selected_poly_count > 0 {
                            Color32::from_rgb(120, 235, 165)
                        } else {
                            Color32::from_rgb(255, 195, 90)
                        }),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Output:");
                        ui.selectable_value(
                            &mut ut.smooth_output_mode,
                            SmoothOutputMode::UpdateExisting,
                            "Update Existing",
                        );
                        ui.selectable_value(
                            &mut ut.smooth_output_mode,
                            SmoothOutputMode::CreateNew,
                            "Create New",
                        );
                    });

                    if tool == EditTool::UtilitiesSmoothApproximation {
                        ui.horizontal(|ui| {
                            ui.label("Sampling Factor:");
                            ui.add(
                                egui::DragValue::new(&mut ut.smooth_sampling_factor)
                                    .range(1.0..=100.0)
                                    .speed(0.5)
                                    .max_decimals(2),
                            );
                        });
                    } else if tool == EditTool::UtilitiesSmoothBezier {
                        egui::Grid::new("havex_u3_bezier_grid")
                            .num_columns(2)
                            .spacing([8.0, 4.0])
                            .show(ui, |ui| {
                                ui.label("Bezier Sample Factor:");
                                ui.add(
                                    egui::DragValue::new(&mut ut.bezier_sample_factor)
                                        .range(0.01..=50.0)
                                        .speed(0.2)
                                        .max_decimals(3),
                                );
                                ui.end_row();

                                ui.label("Vertex Multiplier:");
                                ui.add(
                                    egui::DragValue::new(&mut ut.bezier_vertex_multiplier)
                                        .range(1..=200)
                                        .speed(1),
                                );
                                ui.end_row();
                            });
                        ui.checkbox(&mut ut.bezier_output_control_points, "Output Control Points");
                        ui.label(
                            RichText::new(format!(
                                "Passes through all original vertices (cap {MAX_BEZIER_SMOOTH_VERTICES} vertices)."
                            ))
                            .small()
                            .color(Color32::from_rgb(155, 165, 180)),
                        );
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(selected_poly_count > 0, egui::Button::new("Apply"))
                            .clicked()
                        {
                            do_apply_smooth = true;
                        }
                        if ui.button("Done (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::UtilitiesClipToPolygon
                | EditTool::UtilitiesClipSelectionSet
                | EditTool::UtilitiesClipFenceElements => {
                    let bnd_txt = clip_boundary_label
                        .as_deref()
                        .unwrap_or("Not picked — click a visible closed polygon");
                    ui.label(
                        RichText::new(format!("Boundary: {bnd_txt}"))
                            .small()
                            .color(if clip_boundary_label.is_some() {
                                Color32::from_rgb(80, 235, 255)
                            } else {
                                Color32::from_rgb(255, 195, 90)
                            }),
                    );
                    if tool == EditTool::UtilitiesClipSelectionSet {
                        ui.label(
                            RichText::new(format!(
                                "Selected elements in active layer: {}",
                                state
                                    .element_inspect
                                    .selected_elements
                                    .iter()
                                    .filter(|e| Some(e.layer_id.as_str())
                                        == state.edit.active_layer_id.as_deref())
                                    .count()
                            ))
                            .small()
                            .color(Color32::from_rgb(165, 175, 190)),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut ut.clip_mode,
                            ClipPolygonMode::DeleteOutside,
                            "Delete Outside",
                        );
                        ui.selectable_value(
                            &mut ut.clip_mode,
                            ClipPolygonMode::DeleteInside,
                            "Delete Inside",
                        );
                        ui.selectable_value(
                            &mut ut.clip_mode,
                            ClipPolygonMode::KeepBoth,
                            "Keep Both",
                        );
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let has_bnd = ut.clip_boundary_ref.is_some();
                        if ui
                            .add_enabled(has_bnd, egui::Button::new("Switch Boundary (Q)"))
                            .clicked()
                        {
                            do_switch_boundary = true;
                        }
                        if ui
                            .add_enabled(has_bnd, egui::Button::new("Apply"))
                            .clicked()
                        {
                            do_apply_clip = true;
                        }
                        if ui.button("Done (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::UtilitiesSetToBoundary
                | EditTool::UtilitiesTrimToBoundary
                | EditTool::UtilitiesExtendToBoundary => {
                    let bnd_txt = set_boundary_label
                        .as_deref()
                        .unwrap_or("Not picked — click a visible boundary line/polygon");
                    ui.label(
                        RichText::new(format!("Boundary: {bnd_txt}"))
                            .small()
                            .color(if set_boundary_label.is_some() {
                                Color32::from_rgb(80, 235, 255)
                            } else {
                                Color32::from_rgb(255, 195, 90)
                            }),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Mode:");
                        ui.selectable_value(
                            &mut ut.set_boundary_mode,
                            SetBoundaryApplyMode::Interactive,
                            "Interactive",
                        );
                        ui.selectable_value(
                            &mut ut.set_boundary_mode,
                            SetBoundaryApplyMode::All,
                            "All",
                        );
                    });
                    ui.vertical(|ui| {
                        ui.label("Z Settings:");
                        ui.selectable_value(
                            &mut ut.set_boundary_z_mode,
                            BoundaryZMode::UseOriginalZ,
                            "Use original Z Values",
                        );
                        ui.selectable_value(
                            &mut ut.set_boundary_z_mode,
                            BoundaryZMode::UseBoundaryZ,
                            "Use the Boundary Line Z Values",
                        );
                    });
                    if ut.set_boundary_mode == SetBoundaryApplyMode::All {
                        let msg = if selected_poly_count > 0 {
                            format!(
                                "Selected elements: {selected_poly_count}. Click side in viewport to Apply."
                            )
                        } else {
                            "Select strings/polygons (Shift+Click / box select), then click side in viewport."
                                .to_string()
                        };
                        ui.label(
                            RichText::new(msg)
                                .small()
                                .color(Color32::from_rgb(120, 235, 165)),
                        );
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let has_bnd = ut.set_boundary_ref.is_some();
                        if ui
                            .add_enabled(has_bnd, egui::Button::new("Switch Boundary (Q)"))
                            .clicked()
                        {
                            do_switch_boundary = true;
                        }
                        if ui.button("Done (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                _ => {}
            }

            if let Some(err) = &ut.error_message {
                ui.separator();
                ui.label(
                    RichText::new(err)
                        .small()
                        .color(Color32::from_rgb(255, 115, 100)),
                );
            }
        });

    if do_apply_duplicates {
        let tol = state.edit.utilities_tool.duplicate_tolerance_m;
        if let Err(err) = state.utilities_repair_duplicates_apply(&selected_ids, tol) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_cycle_self_intersect {
        state.utilities_self_intersect_cycle();
    }
    if do_confirm_self_intersect {
        if let Err(err) = state.utilities_self_intersect_commit() {
            state.last_error = Some(err.to_string());
        }
    }
    if do_apply_embayed_auto {
        if let Err(err) = state.utilities_embayed_auto_apply(&selected_ids) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_toggle_embayed_manual {
        state.utilities_embayed_manual_toggle_side();
    }
    if do_confirm_embayed_manual {
        if let Err(err) = state.utilities_embayed_manual_commit() {
            state.last_error = Some(err.to_string());
        }
    }
    if do_reset_embayed_manual {
        state.edit.utilities_tool.embayed_manual_entity_id = None;
        state.edit.utilities_tool.embayed_manual_start_idx = None;
        state.edit.utilities_tool.embayed_manual_end_idx = None;
        state.edit.utilities_tool.embayed_manual_keep_alternate = false;
    }
    if do_apply_spikes {
        let ang = state.edit.utilities_tool.spikes_max_angle_deg;
        if let Err(err) = state.utilities_spikes_apply(&selected_ids, ang) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_apply_smooth {
        let res = match tool {
            EditTool::UtilitiesSmoothString => state
                .utilities_smooth_string_apply(&selected_ids)
                .map(|_| ()),
            EditTool::UtilitiesSmoothApproximation => state
                .utilities_smooth_approximation_apply(&selected_ids)
                .map(|_| ()),
            EditTool::UtilitiesSmoothBezier => state
                .utilities_smooth_bezier_apply(&selected_ids)
                .map(|_| ()),
            _ => Ok(()),
        };
        if let Err(err) = res {
            state.last_error = Some(err.to_string());
        }
    }
    if do_switch_boundary {
        state.utilities_tool_switch_boundary();
    }
    if do_apply_clip {
        let scope = match tool {
            EditTool::UtilitiesClipSelectionSet => ClipScope::SelectionSet,
            EditTool::UtilitiesClipFenceElements => ClipScope::FenceElements,
            _ => ClipScope::AllElements,
        };
        let mode = state.edit.utilities_tool.clip_mode;
        if let Err(err) = state.utilities_clip_apply(scope, mode) {
            state.last_error = Some(err.to_string());
        }
    }
    if do_cancel {
        state.cancel_utilities_tool();
    }
}

fn show_edit_tool_window(ctx: &egui::Context, state: &mut AppState) {
    let tool = state.edit.active_tool;
    if !tool.is_interactive_tool() || !state.is_edit_session_active() {
        return;
    }
    // `Continue`, `ExtendElement`, and confirmed `Offset` operate directly in the viewport without a blocking dialog.
    if matches!(tool, EditTool::Continue | EditTool::ExtendElement) {
        return;
    }
    if tool == EditTool::Offset && state.edit.tool_workflow.offset_dialog_confirmed {
        return;
    }
    if matches!(
        tool,
        EditTool::ProjectToRl | EditTool::ProjectByHeight | EditTool::ProjectToSurface
    ) && state.edit.tool_workflow.project_dialog_confirmed
    {
        return;
    }

    let title = match tool {
        EditTool::Move => "Move",
        EditTool::Copy => "Copy",
        EditTool::CopyDuplicate => "Copy — Duplicate",
        EditTool::CopyCircular => "Copy — Circular",
        EditTool::CopyParallel => "Copy — Parallel",
        EditTool::Rotate => "Rotate",
        EditTool::Scale => "Scale",
        EditTool::Connect => "Connect",
        EditTool::BreakAtPoint => "Break — At Point",
        EditTool::BreakBetweenPoints => "Break — Between Points",
        EditTool::BreakExplodeVertexGroup => "Break — Explode Vertex Group",
        EditTool::Subdivide => "Subdivide",
        EditTool::Extend => "Extend to Element",
        EditTool::Drape => "Drape",
        EditTool::ProjectToRl => "Project — To RL",
        EditTool::ProjectByHeight => "Project — By Height",
        EditTool::ProjectToSurface => "Project — To Surface",
        EditTool::Offset => "Offset",
        EditTool::ConvertToPolygons => "Convert — To Polygons",
        EditTool::ConvertToLines => "Convert — To Lines",
        EditTool::ConvertToPoints => "Convert — To Points",
        _ => return,
    };

    let mut do_confirm_selection = false;
    let mut do_apply_numeric = false;
    let mut do_confirm_offset_dialog = false;
    let mut do_confirm_project_dialog = false;
    let mut do_confirm_cold_apply = false;
    let mut do_repick_parallel = false;
    let mut do_repick_rotate_axis = false;
    let mut do_cancel = false;

    let surface_options: Vec<(String, String, bool)> = state
        .surfaces
        .iter()
        .map(|s| {
            let cold = s.is_cold() || s.tin.is_none();
            let label = if cold {
                format!("{} (Cold)", s.name)
            } else {
                s.name.clone()
            };
            (s.id.clone(), label, cold)
        })
        .collect();

    let center = ctx.content_rect().center();
    egui::Window::new(title)
        .id(egui::Id::unique("havex_e3_edit_tool_window"))
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .resizable(false)
        .collapsible(true)
        .default_width(285.0)
        .show(ctx, |ui| {
            let prompt = state.edit.tool_workflow.step_prompt.clone();
            if !prompt.is_empty() {
                ui.label(
                    RichText::new(prompt)
                        .small()
                        .color(Color32::from_rgb(175, 205, 235)),
                );
                ui.separator();
            }

            if state.edit.tool_workflow.phase == EditToolPhase::SelectElements {
                let confirm_label = if tool.is_convert_tool() {
                    "Convert Selected (Enter)"
                } else if tool == EditTool::CopyDuplicate {
                    "Duplicate Selected (Enter)"
                } else {
                    "Continue (Enter)"
                };
                let cancel_label = if tool.is_convert_tool() {
                    "Done (Esc)"
                } else {
                    "Cancel (Esc)"
                };
                ui.horizontal(|ui| {
                    if ui.button(confirm_label).clicked() {
                        do_confirm_selection = true;
                    }
                    if ui.button(cancel_label).clicked() {
                        do_cancel = true;
                    }
                });
                return;
            }

            let params = &mut state.edit.tool_params;
            match tool {
                EditTool::Move => {
                    egui::Grid::new("e3_move_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("ΔE (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.move_delta[0])
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("ΔN (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.move_delta[1])
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("ΔZ (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.move_delta[2])
                                    .speed(0.2)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply Δ").clicked() {
                            do_apply_numeric = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::Copy => {
                    egui::Grid::new("e3_copy_move_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("ΔE (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.copy_delta[0])
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("ΔN (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.copy_delta[1])
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("ΔZ (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.copy_delta[2])
                                    .speed(0.2)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("Copies (N):");
                            ui.add(
                                egui::DragValue::new(&mut params.copy_count)
                                    .range(1..=1000)
                                    .speed(1),
                            );
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            do_apply_numeric = true;
                        }
                        if ui.button("Done (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::CopyDuplicate => {
                    let dup_count = state.edit.tool_workflow.duplicate_confirm_count;
                    let target_name = state
                        .active_edit_layer_name()
                        .unwrap_or("active edit layer")
                        .to_string();
                    ui.label(format!(
                        "Duplicate {dup_count} element(s) in place into '{target_name}'?"
                    ));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(format!("Duplicate {dup_count} Element(s) (Enter)")).clicked() {
                            do_apply_numeric = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::CopyCircular => {
                    egui::Grid::new("e3_copy_circ_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Total Count (N):");
                            ui.add(
                                egui::DragValue::new(&mut params.circular_count)
                                    .range(2..=1000)
                                    .speed(1),
                            );
                            ui.end_row();
                            ui.label("Total Angle (°):");
                            ui.add(
                                egui::DragValue::new(&mut params.circular_total_angle_deg)
                                    .range(-360.0..=360.0)
                                    .speed(1.0)
                                    .max_decimals(2),
                            );
                            ui.end_row();
                        });
                    ui.checkbox(&mut params.circular_rotate_elements, "Rotate elements");
                    ui.add_space(4.0);
                    if ui.button("Cancel (Esc)").clicked() {
                        do_cancel = true;
                    }
                }
                EditTool::Rotate => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut params.rotate_mode,
                            RotateInputMode::AngleInput,
                            "XY Angle",
                        );
                        ui.selectable_value(
                            &mut params.rotate_mode,
                            RotateInputMode::TwoPickAngle,
                            "3D Axis (2-Pt)",
                        );
                    });
                    if params.rotate_mode == RotateInputMode::AngleInput {
                        ui.horizontal(|ui| {
                            ui.label("Angle (° CCW):");
                            ui.add(
                                egui::DragValue::new(&mut params.rotate_angle_deg)
                                    .range(-360.0..=360.0)
                                    .speed(1.0)
                                    .max_decimals(3),
                            );
                        });
                        ui.add_space(4.0);
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    } else {
                        let picked_count = state.edit.tool_workflow.picked_points.len();
                        let has_axis = picked_count >= 2;
                        egui::Grid::new("e3_rotate_axis_grid")
                            .num_columns(2)
                            .show(ui, |ui| {
                                ui.label("Axis Point 1/2:");
                                if let Some(p1) = state.edit.tool_workflow.picked_points.first() {
                                    ui.label(
                                        RichText::new(format!(
                                            "E {:.2}, N {:.2}, Z {:.2}",
                                            p1.x, p1.y, p1.z
                                        ))
                                        .small()
                                        .color(Color32::from_rgb(130, 225, 160)),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("Click in viewport…")
                                            .small()
                                            .color(Color32::from_rgb(235, 195, 110)),
                                    );
                                }
                                ui.end_row();
                                ui.label("Axis Point 2/2:");
                                if let Some(p2) = state.edit.tool_workflow.picked_points.get(1) {
                                    ui.label(
                                        RichText::new(format!(
                                            "E {:.2}, N {:.2}, Z {:.2}",
                                            p2.x, p2.y, p2.z
                                        ))
                                        .small()
                                        .color(Color32::from_rgb(130, 225, 160)),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("Click in viewport…")
                                            .small()
                                            .color(Color32::from_rgb(160, 170, 185)),
                                    );
                                }
                                ui.end_row();
                                ui.label("Angle (°):");
                                ui.add(
                                    egui::DragValue::new(&mut params.rotate_angle_deg)
                                        .range(-360.0..=360.0)
                                        .speed(1.0)
                                        .max_decimals(3),
                                );
                                ui.end_row();
                            });
                        ui.label(
                            RichText::new(
                                "Pick 2 points as 3D hinge axis, then Apply Angle or click 3rd point.",
                            )
                            .small()
                            .color(Color32::from_rgb(160, 170, 185)),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(has_axis, egui::Button::new("Apply (Enter)"))
                                .clicked()
                            {
                                do_apply_numeric = true;
                            }
                            if picked_count > 0 && ui.button("Re-pick").clicked() {
                                do_repick_rotate_axis = true;
                            }
                            if ui.button("Cancel (Esc)").clicked() {
                                do_cancel = true;
                            }
                        });
                    }
                }
                EditTool::Scale => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut params.scale_mode,
                            ScaleInputMode::TwoPickLine,
                            "2-Pick Line",
                        );
                        ui.selectable_value(
                            &mut params.scale_mode,
                            ScaleInputMode::FactorInput,
                            "Factor Input",
                        );
                    });
                    egui::Grid::new("e3_scale_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            if params.scale_mode == ScaleInputMode::FactorInput {
                                ui.label("Factor XY:");
                                ui.add(
                                    egui::DragValue::new(&mut params.scale_xy)
                                        .speed(0.05)
                                        .max_decimals(4),
                                );
                                ui.end_row();
                            }
                            ui.label("Elevation (Z):");
                            ui.label(
                                RichText::new("Preserved (XY only)")
                                    .small()
                                    .color(Color32::from_rgb(180, 190, 205)),
                            );
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    if ui.button("Cancel (Esc)").clicked() {
                        do_cancel = true;
                    }
                }
                EditTool::Connect => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut params.connect_mode,
                            ConnectInputMode::AutoNearest,
                            "Auto Nearest",
                        );
                        ui.selectable_value(
                            &mut params.connect_mode,
                            ConnectInputMode::PickEndpoints,
                            "Pick Endpoints",
                        );
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if params.connect_mode == ConnectInputMode::AutoNearest
                            && ui.button("Connect (Enter)").clicked()
                        {
                            do_apply_numeric = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::BreakAtPoint | EditTool::BreakBetweenPoints => {
                    let picked = state.edit.tool_workflow.picked_points.len();
                    let needed = if tool == EditTool::BreakAtPoint { 1 } else { 2 };
                    ui.label(RichText::new(format!("Picked points: {picked}/{needed}")).small());
                    ui.add_space(4.0);
                    if ui.button("Cancel (Esc)").clicked() {
                        do_cancel = true;
                    }
                }
                EditTool::Subdivide => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut params.subdivide_mode,
                            SubdivideInputMode::MaxLength,
                            "Max Length (L)",
                        );
                        ui.selectable_value(
                            &mut params.subdivide_mode,
                            SubdivideInputMode::SegmentsPerEdge,
                            "Segments (N)",
                        );
                    });
                    match params.subdivide_mode {
                        SubdivideInputMode::MaxLength => {
                            ui.horizontal(|ui| {
                                ui.label("Max Length (m):");
                                ui.add(
                                    egui::DragValue::new(&mut params.subdivide_max_length)
                                        .range(0.01..=100_000.0)
                                        .speed(0.5)
                                        .max_decimals(3),
                                );
                            });
                        }
                        SubdivideInputMode::SegmentsPerEdge => {
                            ui.horizontal(|ui| {
                                ui.label("Segments / edge:");
                                ui.add(
                                    egui::DragValue::new(&mut params.subdivide_segments)
                                        .range(1..=1000)
                                        .speed(1),
                                );
                            });
                        }
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply (Enter)").clicked() {
                            do_apply_numeric = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::Extend => {
                    ui.label(
                        RichText::new("Click a boundary polyline element in the 3D viewport.")
                            .small(),
                    );
                    ui.add_space(4.0);
                    if ui.button("Cancel (Esc)").clicked() {
                        do_cancel = true;
                    }
                }
                EditTool::ProjectToRl => {
                    ui.horizontal(|ui| {
                        ui.label("Output:");
                        ui.selectable_value(
                            &mut params.project_output_mode,
                            ElementOutputMode::EditExisting,
                            "Edit Existing",
                        );
                        ui.selectable_value(
                            &mut params.project_output_mode,
                            ElementOutputMode::CreateNew,
                            "Create New",
                        );
                    });
                    egui::Grid::new("e4_proj_rl_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("RL (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.project_rl)
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("Angle (°):");
                            ui.add(
                                egui::DragValue::new(&mut params.project_angle_deg)
                                    .range(1.0..=90.0)
                                    .speed(0.5)
                                    .max_decimals(2),
                            );
                            ui.end_row();
                            ui.label("Point density (m):");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::DragValue::new(&mut params.sampling_density_m)
                                        .range(0.0..=100_000.0)
                                        .speed(1.0)
                                        .max_decimals(2),
                                );
                                ui.label(
                                    RichText::new("(0 = off)")
                                        .small()
                                        .color(Color32::from_rgb(155, 165, 180)),
                                );
                            });
                            ui.end_row();
                        });
                    ui.label(
                        RichText::new(
                            "Click OK, then click an element and click direction/side (repeat until Esc).",
                        )
                        .small()
                        .color(Color32::from_rgb(160, 170, 185)),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("OK (Space/Enter)").clicked() {
                            do_confirm_project_dialog = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::ProjectByHeight => {
                    ui.horizontal(|ui| {
                        ui.label("Output:");
                        ui.selectable_value(
                            &mut params.project_output_mode,
                            ElementOutputMode::EditExisting,
                            "Edit Existing",
                        );
                        ui.selectable_value(
                            &mut params.project_output_mode,
                            ElementOutputMode::CreateNew,
                            "Create New",
                        );
                    });
                    egui::Grid::new("e4_proj_height_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Height ΔZ (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.project_height_delta_z)
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("Angle (°):");
                            ui.add(
                                egui::DragValue::new(&mut params.project_angle_deg)
                                    .range(1.0..=90.0)
                                    .speed(0.5)
                                    .max_decimals(2),
                            );
                            ui.end_row();
                            ui.label("Point density (m):");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::DragValue::new(&mut params.sampling_density_m)
                                        .range(0.0..=100_000.0)
                                        .speed(1.0)
                                        .max_decimals(2),
                                );
                                ui.label(
                                    RichText::new("(0 = off)")
                                        .small()
                                        .color(Color32::from_rgb(155, 165, 180)),
                                );
                            });
                            ui.end_row();
                        });
                    ui.label(
                        RichText::new(
                            "Positive ΔZ projects up, negative ΔZ projects down. Click OK, then click element & side (Esc to exit).",
                        )
                        .small()
                        .color(Color32::from_rgb(160, 170, 185)),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("OK (Space/Enter)").clicked() {
                            do_confirm_project_dialog = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::Drape | EditTool::ProjectToSurface => {
                    let out_mode = if tool == EditTool::Drape {
                        &mut params.drape_output_mode
                    } else {
                        &mut params.project_output_mode
                    };
                    ui.horizontal(|ui| {
                        ui.label("Output:");
                        ui.selectable_value(
                            out_mode,
                            ElementOutputMode::EditExisting,
                            "Edit Existing",
                        );
                        ui.selectable_value(out_mode, ElementOutputMode::CreateNew, "Create New");
                    });

                    if tool == EditTool::Drape {
                        ui.horizontal(|ui| {
                            ui.label("Target:");
                            ui.selectable_value(
                                &mut params.drape_target_mode,
                                DrapeTargetMode::Surface,
                                "Surface",
                            );
                            ui.selectable_value(
                                &mut params.drape_target_mode,
                                DrapeTargetMode::Elevation,
                                "Elevation (RL)",
                            );
                        });
                    }

                    if tool == EditTool::Drape
                        && params.drape_target_mode == DrapeTargetMode::Elevation
                    {
                        ui.horizontal(|ui| {
                            ui.label("Elevation RL (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.drape_elevation_rl)
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Point density (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.sampling_density_m)
                                    .range(0.0..=100_000.0)
                                    .speed(1.0)
                                    .max_decimals(2),
                            );
                            ui.label(
                                RichText::new("(0 = off)")
                                    .small()
                                    .color(Color32::from_rgb(155, 165, 180)),
                            );
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("Apply (Space/Enter)").clicked() {
                                do_apply_numeric = true;
                            }
                            if ui.button("Cancel (Esc)").clicked() {
                                do_cancel = true;
                            }
                        });
                    } else {
                        let selected_entry = params
                            .surface_target_id
                            .as_ref()
                            .and_then(|id| surface_options.iter().find(|(sid, _, _)| sid == id));
                        let selected_label = selected_entry
                            .map(|(_, lbl, _)| lbl.as_str())
                            .unwrap_or("(Select surface)");
                        let selected_is_cold = selected_entry.is_some_and(|(_, _, cold)| *cold);

                        ui.horizontal(|ui| {
                            ui.label("Surface:");
                            egui::ComboBox::from_id_salt("e4_edit_surface_target")
                                .width(175.0)
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for (sid, lbl, _) in &surface_options {
                                        if ui
                                            .selectable_value(
                                                &mut params.surface_target_id,
                                                Some(sid.clone()),
                                                lbl,
                                            )
                                            .changed()
                                        {
                                            state.edit.tool_workflow.pending_cold_surface_confirm =
                                                None;
                                        }
                                    }
                                });
                        });

                        if tool == EditTool::Drape {
                            ui.checkbox(
                                &mut params.drape_insert_edge_intersections,
                                "Insert vertices at TIN edges",
                            );
                            ui.horizontal(|ui| {
                                ui.label("Point density (m):");
                                ui.add(
                                    egui::DragValue::new(&mut params.sampling_density_m)
                                        .range(0.0..=100_000.0)
                                        .speed(1.0)
                                        .max_decimals(2),
                                );
                                ui.label(
                                    RichText::new("(0 = off)")
                                        .small()
                                        .color(Color32::from_rgb(155, 165, 180)),
                                );
                            });
                        } else {
                            ui.horizontal(|ui| {
                                ui.label("Angle (°):");
                                ui.add(
                                    egui::DragValue::new(&mut params.project_angle_deg)
                                        .range(1.0..=90.0)
                                        .speed(0.5)
                                        .max_decimals(2),
                                );
                                ui.label(
                                    RichText::new("(90° = vertical)")
                                        .small()
                                        .color(Color32::from_rgb(155, 165, 180)),
                                );
                            });
                            ui.checkbox(
                                &mut params.project_insert_edge_intersections,
                                "Insert vertices at TIN edges",
                            );
                            ui.horizontal(|ui| {
                                ui.label("Point density (m):");
                                ui.add(
                                    egui::DragValue::new(&mut params.sampling_density_m)
                                        .range(0.0..=100_000.0)
                                        .speed(1.0)
                                        .max_decimals(2),
                                );
                                ui.label(
                                    RichText::new("(0 = off)")
                                        .small()
                                        .color(Color32::from_rgb(155, 165, 180)),
                                );
                            });
                            ui.label(
                                RichText::new(
                                    "Click OK, then click an element and click direction/side (repeat until Esc).",
                                )
                                .small()
                                .color(Color32::from_rgb(160, 170, 185)),
                            );
                        }

                        if selected_is_cold {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "Selected surface is Cold (not loaded in memory). Confirm loading before applying.",
                                )
                                .small()
                                .color(Color32::from_rgb(245, 185, 80)),
                            );
                        }

                        let pending_confirm = params.surface_target_id.as_ref().is_some_and(|id| {
                            state
                                .edit
                                .tool_workflow
                                .pending_cold_surface_confirm
                                .as_deref()
                                == Some(id.as_str())
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let has_surface = params.surface_target_id.is_some();
                            let is_project = tool == EditTool::ProjectToSurface;
                            if selected_is_cold && pending_confirm {
                                let label = if is_project {
                                    "Load Surface & OK"
                                } else {
                                    "Load Surface & Apply"
                                };
                                if ui
                                    .button(
                                        RichText::new(label)
                                            .color(Color32::from_rgb(245, 195, 90)),
                                    )
                                    .clicked()
                                {
                                    if is_project {
                                        do_confirm_project_dialog = true;
                                        do_confirm_cold_apply = true;
                                    } else {
                                        do_confirm_cold_apply = true;
                                    }
                                }
                            } else if selected_is_cold {
                                let label = if is_project { "OK" } else { "Apply" };
                                if ui
                                    .add_enabled(has_surface, egui::Button::new(label))
                                    .clicked()
                                {
                                    state.edit.tool_workflow.pending_cold_surface_confirm =
                                        params.surface_target_id.clone();
                                }
                            } else {
                                let label = if is_project {
                                    "OK (Space/Enter)"
                                } else {
                                    "Apply (Space/Enter)"
                                };
                                if ui
                                    .add_enabled(has_surface, egui::Button::new(label))
                                    .clicked()
                                {
                                    if is_project {
                                        do_confirm_project_dialog = true;
                                    } else {
                                        do_apply_numeric = true;
                                    }
                                }
                            }
                            if ui.button("Cancel (Esc)").clicked() {
                                do_cancel = true;
                            }
                        });
                    }
                }
                EditTool::Offset => {
                    ui.horizontal(|ui| {
                        ui.label("Output:");
                        ui.selectable_value(
                            &mut params.offset_output_mode,
                            ElementOutputMode::CreateNew,
                            "Create New",
                        );
                        ui.selectable_value(
                            &mut params.offset_output_mode,
                            ElementOutputMode::EditExisting,
                            "Edit Existing",
                        );
                    });
                    egui::Grid::new("e5_offset_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Distance d (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.offset_distance)
                                    .range(0.0..=1_000_000.0)
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("Δz (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.offset_delta_z)
                                    .speed(0.2)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("Point density (m):");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::DragValue::new(&mut params.sampling_density_m)
                                        .range(0.0..=100_000.0)
                                        .speed(1.0)
                                        .max_decimals(2),
                                );
                                ui.label(
                                    RichText::new("(0 = off)")
                                        .small()
                                        .color(Color32::from_rgb(155, 165, 180)),
                                );
                            });
                            ui.end_row();
                        });
                    ui.label(
                        RichText::new(
                            "Click OK, then click an element and click target side (repeat until Esc).",
                        )
                        .small()
                        .color(Color32::from_rgb(160, 170, 185)),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("OK (Space/Enter)").clicked() {
                            do_confirm_offset_dialog = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::CopyParallel => {
                    let picked_count = state.edit.tool_workflow.picked_points.len();
                    let has_direction = picked_count >= 2;
                    egui::Grid::new("e5_copy_parallel_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Base point (1/2):");
                            if let Some(p1) = state.edit.tool_workflow.picked_points.first() {
                                ui.label(
                                    RichText::new(format!("E {:.2}, N {:.2}", p1.x, p1.y))
                                        .small()
                                        .color(Color32::from_rgb(130, 225, 160)),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Click in viewport…")
                                        .small()
                                        .color(Color32::from_rgb(235, 195, 110)),
                                );
                            }
                            ui.end_row();
                            ui.label("Direction (2/2):");
                            if let (Some(p1), Some(p2)) = (
                                state.edit.tool_workflow.picked_points.first(),
                                state.edit.tool_workflow.picked_points.get(1),
                            ) {
                                let d_local = havex_geom::LocalFrame::new(*p1).to_local(*p2);
                                let az_deg = (d_local.x.atan2(d_local.y).to_degrees() + 360.0) % 360.0;
                                ui.label(
                                    RichText::new(format!(
                                        "E {:.2}, N {:.2} (Az {:.1}°)",
                                        p2.x, p2.y, az_deg
                                    ))
                                    .small()
                                    .color(Color32::from_rgb(130, 225, 160)),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Click in viewport…")
                                        .small()
                                        .color(Color32::from_rgb(160, 170, 185)),
                                );
                            }
                            ui.end_row();
                            ui.label("Distance (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.parallel_distance)
                                    .range(0.001..=1_000_000.0)
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("Copies (N):");
                            ui.add(
                                egui::DragValue::new(&mut params.parallel_count)
                                    .range(1..=1000)
                                    .speed(1),
                            );
                            ui.end_row();
                            ui.label("Elevation:");
                            ui.label(
                                RichText::new("Preserved (XY only, ΔZ = 0)")
                                    .small()
                                    .color(Color32::from_rgb(180, 190, 205)),
                            );
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(has_direction, egui::Button::new("Apply (Enter)"))
                            .clicked()
                        {
                            do_apply_numeric = true;
                        }
                        if picked_count > 0 && ui.button("Re-pick").clicked() {
                            do_repick_parallel = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                _ => {}
            }
        });

    if do_cancel {
        state.cancel_active_edit_tool();
    } else if do_repick_parallel {
        state.edit.tool_workflow.picked_points.clear();
        state.edit.tool_workflow.step_prompt =
            "Copy Parallel: Pick reference base point (1/2) (Esc: cancel).".to_string();
    } else if do_repick_rotate_axis {
        state.edit.tool_workflow.picked_points.clear();
        state.edit.tool_workflow.step_prompt =
            "Rotate (3D Axis): Pick rotation axis start point (1/2) (Esc: cancel).".to_string();
    } else if do_confirm_offset_dialog {
        if let Err(err) = state.edit_tool_confirm_offset_dialog() {
            state.last_error = Some(err.to_string());
        }
    } else if do_confirm_project_dialog {
        if let Err(err) = state.edit_tool_confirm_project_dialog(do_confirm_cold_apply) {
            state.last_error = Some(err.to_string());
        }
    } else if do_confirm_selection {
        if let Err(err) = state.edit_tool_confirm_selection() {
            state.last_error = Some(err.to_string());
        }
    } else if do_apply_numeric || do_confirm_cold_apply {
        let confirm_cold = do_confirm_cold_apply;
        let res: Result<(), crate::state::AppError> = match tool {
            EditTool::Move => {
                let d = state.edit.tool_params.move_delta;
                state
                    .edit_move_selected(Vec3::new(d[0], d[1], d[2]))
                    .map(|_| ())
            }
            EditTool::Copy => {
                let d = state.edit.tool_params.copy_delta;
                let n = state.edit.tool_params.copy_count.max(1);
                state
                    .edit_copy_duplicate_selected(Vec3::new(d[0], d[1], d[2]), n)
                    .map(|_| ())
            }
            EditTool::CopyDuplicate => state.edit_duplicate_in_place_selected().map(|_| ()),
            EditTool::Connect => state
                .edit_connect_selected(ConnectEndpoints::AutoNearest)
                .map(|_| ()),
            EditTool::Subdivide => {
                let mode = match state.edit.tool_params.subdivide_mode {
                    SubdivideInputMode::MaxLength => {
                        SubdivideMode::MaxLength(state.edit.tool_params.subdivide_max_length)
                    }
                    SubdivideInputMode::SegmentsPerEdge => {
                        SubdivideMode::SegmentsPerEdge(state.edit.tool_params.subdivide_segments)
                    }
                };
                state.edit_subdivide_selected(mode).map(|_| ())
            }
            EditTool::ProjectToRl => {
                let rl = state.edit.tool_params.project_rl;
                state.edit_project_to_rl_selected(rl).map(|_| ())
            }
            EditTool::Drape => match state.edit.tool_params.drape_target_mode {
                DrapeTargetMode::Elevation => {
                    let rl = state.edit.tool_params.drape_elevation_rl;
                    state.edit_drape_to_elevation_selected(rl).map(|_| ())
                }
                DrapeTargetMode::Surface => {
                    if let Some(surface_id) = state.edit.tool_params.surface_target_id.clone() {
                        let insert_edges = state.edit.tool_params.drape_insert_edge_intersections;
                        state
                            .edit_drape_selected_with_confirm(
                                &surface_id,
                                insert_edges,
                                confirm_cold,
                            )
                            .map(|_| ())
                    } else {
                        Err(crate::state::AppError::InvalidParameter(
                            "Select a reference surface first.".to_string(),
                        ))
                    }
                }
            },
            EditTool::ProjectToSurface => {
                if let Some(surface_id) = state.edit.tool_params.surface_target_id.clone() {
                    state
                        .edit_project_to_surface_selected_with_confirm(&surface_id, confirm_cold)
                        .map(|_| ())
                } else {
                    Err(crate::state::AppError::InvalidParameter(
                        "Select a reference surface first.".to_string(),
                    ))
                }
            }
            EditTool::CopyParallel => {
                if state.edit.tool_workflow.picked_points.len() < 2 {
                    Err(crate::state::AppError::InvalidParameter(
                        "Copy Parallel: pick base point (1/2) and direction point (2/2) first."
                            .to_string(),
                    ))
                } else {
                    let base = state.edit.tool_workflow.picked_points[0];
                    let dir_pt = state.edit.tool_workflow.picked_points[1];
                    let d = state.edit.tool_params.parallel_distance;
                    let n = state.edit.tool_params.parallel_count.max(1);
                    state
                        .edit_copy_parallel_selected(base, dir_pt, d, n)
                        .map(|_| ())
                }
            }
            EditTool::Rotate
                if state.edit.tool_params.rotate_mode == RotateInputMode::TwoPickAngle =>
            {
                if state.edit.tool_workflow.picked_points.len() < 2 {
                    Err(crate::state::AppError::InvalidParameter(
                        "Rotate (3D Axis): pick axis start (1/2) and axis end (2/2) first."
                            .to_string(),
                    ))
                } else {
                    let axis_p1 = state.edit.tool_workflow.picked_points[0];
                    let axis_p2 = state.edit.tool_workflow.picked_points[1];
                    let angle = state.edit.tool_params.rotate_angle_deg;
                    state
                        .edit_rotate_around_axis_selected(axis_p1, axis_p2, angle)
                        .map(|_| ())
                }
            }
            _ => Ok(()),
        };
        match res {
            Ok(()) => {
                if tool != EditTool::Copy {
                    state.edit.active_tool = EditTool::None;
                    state.edit.tool_workflow.reset();
                    if state.interaction_mode == crate::state::InteractionMode::EditTool {
                        state.interaction_mode = crate::state::InteractionMode::Navigate;
                    }
                    state.analyse.clear_hover();
                }
            }
            Err(err) => {
                state.last_error = Some(err.to_string());
            }
        }
    }
}

fn show_edit_points_delete_entity_modal(ctx: &egui::Context, state: &mut AppState) {
    let Some(confirm) = state.edit.edit_points.delete_entity_confirm.clone() else {
        return;
    };

    let mut do_confirm = false;
    let mut do_cancel = false;

    egui::Window::new("Delete Polyline Entity?")
        .id(egui::Id::unique("havex_edit_points_delete_entity_modal"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_min_width(360.0);
            ui.label(format!(
                "Deleting vertex #{} leaves polyline #{} with fewer than 2 vertices.",
                confirm.vertex_index + 1,
                confirm.entity_id
            ));
            ui.add_space(4.0);
            ui.label("Delete the entire polyline entity? (Undoable with Ctrl+Z)");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .button(
                        RichText::new("Delete Polyline").color(Color32::from_rgb(245, 110, 110)),
                    )
                    .clicked()
                {
                    do_confirm = true;
                }
                if ui.button("Cancel").clicked() {
                    do_cancel = true;
                }
            });
        });

    if do_confirm {
        if let Err(err) = state.edit_points_confirm_delete_entity() {
            state.last_error = Some(err.to_string());
        }
    } else if do_cancel {
        state.edit_points_cancel_delete_entity();
    }
}

fn show_edit_conflict_modal(ctx: &egui::Context, state: &mut AppState) {
    let Some(modal) = state.edit.conflict_modal.clone() else {
        return;
    };

    let mut do_reload = false;
    let mut do_cancel = false;

    egui::Window::new("External File Modification Conflict")
        .id(egui::Id::unique("havex_edit_conflict_modal"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_min_width(420.0);
            ui.label(
                RichText::new(format!("Layer '{}' could not be saved.", modal.layer_name))
                    .strong()
                    .color(Color32::from_rgb(245, 180, 75)),
            );
            ui.add_space(4.0);
            ui.label(&modal.message);
            ui.add_space(4.0);
            ui.monospace(modal.path.display().to_string());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .button(
                        RichText::new("Reload from Disk (Discard Edits)")
                            .color(Color32::from_rgb(245, 110, 110)),
                    )
                    .clicked()
                {
                    do_reload = true;
                }
                if ui.button("Cancel (Keep In-Memory Edits)").clicked() {
                    do_cancel = true;
                }
            });
        });

    if do_reload {
        if let Err(err) = state.reload_edit_layer_from_disk(&modal.layer_id) {
            state.last_error = Some(err.to_string());
        }
    } else if do_cancel {
        state.cancel_edit_conflict_modal();
    }
}

fn show_edit_dirty_confirm_modal(ctx: &egui::Context, state: &mut AppState) -> bool {
    let Some(modal) = state.edit.dirty_confirm_modal.clone() else {
        return false;
    };

    let mut do_save = false;
    let mut do_discard = false;
    let mut do_cancel = false;

    let heading = match modal.action {
        PendingDirtyAction::StopEdit => "Unsaved Edits — Stop Edit",
        PendingDirtyAction::OpenProject(_) => "Unsaved Edits — Open Project",
        PendingDirtyAction::NewOrCloseProject => "Unsaved Edits — Close Project",
        PendingDirtyAction::CloseApp => "Unsaved Edits — Exit Havex",
        PendingDirtyAction::RemoveLayer(_) => "Unsaved Edits — Remove Layer",
    };

    egui::Window::new(heading)
        .id(egui::Id::unique("havex_edit_dirty_confirm_modal"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_min_width(380.0);
            ui.label("The following layer(s) have unsaved CAD edits:");
            ui.add_space(4.0);
            for name in &modal.dirty_layer_names {
                ui.label(RichText::new(format!("  • {name}")).strong());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    do_save = true;
                }
                if ui
                    .button(RichText::new("Discard").color(Color32::from_rgb(245, 130, 90)))
                    .clicked()
                {
                    do_discard = true;
                }
                if ui.button("Cancel").clicked() {
                    do_cancel = true;
                }
            });
        });

    let was_close_app = modal.action == PendingDirtyAction::CloseApp;
    if do_save {
        match state.resolve_dirty_confirm_save() {
            Ok(_) => return was_close_app && state.edit.allow_app_close,
            Err(err) => {
                state.last_error = Some(err.to_string());
                return false;
            }
        }
    } else if do_discard {
        match state.resolve_dirty_confirm_discard() {
            Ok(_) => return was_close_app && state.edit.allow_app_close,
            Err(err) => {
                state.last_error = Some(err.to_string());
                return false;
            }
        }
    } else if do_cancel {
        state.cancel_dirty_confirm_modal();
    }
    false
}
