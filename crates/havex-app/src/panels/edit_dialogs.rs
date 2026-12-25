//! Floating dialogs and confirmation modals for CAD Edit Session (E2):
//! - `Edit › Properties` floating window
//! - `Edit › Edit Points` compact tool palette & `< 2` vertex delete confirmation
//! - Dirty edit session confirmation modal (`Save` / `Discard` / `Cancel`)
//! - External modification conflict modal (`Reload from Disk` / `Cancel`)

use crate::state::{
    AppState, ConnectInputMode, EditPointsSubMode, EditTool, EditToolPhase, PendingDirtyAction,
    RotateInputMode, SubdivideInputMode,
};
use egui::{Color32, RichText};
use havex_geom::{ConnectEndpoints, OffsetSide, SubdivideMode, Vec3};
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

    egui::Window::new("Edit Properties")
        .id(egui::Id::unique("havex_edit_properties_window"))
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

    egui::Window::new("Edit Points")
        .id(egui::Id::unique("havex_edit_points_palette"))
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

fn show_edit_tool_window(ctx: &egui::Context, state: &mut AppState) {
    let tool = state.edit.active_tool;
    if !tool.is_interactive_tool() || !state.is_edit_session_active() {
        return;
    }

    let title = match tool {
        EditTool::Move => "Move",
        EditTool::CopyDuplicate => "Copy — Duplicate",
        EditTool::CopyCircular => "Copy — Circular",
        EditTool::CopyParallel => "Copy — Parallel",
        EditTool::Rotate => "Rotate",
        EditTool::Scale => "Scale",
        EditTool::Continue => "Continue",
        EditTool::Connect => "Connect",
        EditTool::BreakAtPoint => "Break — At Point",
        EditTool::BreakBetweenPoints => "Break — Between Points",
        EditTool::Subdivide => "Subdivide",
        EditTool::Extend => "Extend",
        EditTool::Drape => "Drape",
        EditTool::ProjectToRl => "Project — To RL",
        EditTool::ProjectToSurface => "Project — To Surface",
        EditTool::Offset => "Offset",
        _ => return,
    };

    let mut do_confirm_selection = false;
    let mut do_apply_numeric = false;
    let mut do_confirm_cold_apply = false;
    let mut do_finish_continue = false;
    let mut do_pop_continue = false;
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

    egui::Window::new(title)
        .id(egui::Id::unique("havex_e3_edit_tool_window"))
        .resizable(false)
        .collapsible(true)
        .default_width(275.0)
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
                ui.horizontal(|ui| {
                    if ui.button("Continue (Enter)").clicked() {
                        do_confirm_selection = true;
                    }
                    if ui.button("Cancel (Esc)").clicked() {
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
                EditTool::CopyDuplicate => {
                    egui::Grid::new("e3_copy_dup_grid")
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
                            "Angle Input",
                        );
                        ui.selectable_value(
                            &mut params.rotate_mode,
                            RotateInputMode::TwoPickAngle,
                            "2-Pick Angle",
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
                    }
                    ui.add_space(4.0);
                    if ui.button("Cancel (Esc)").clicked() {
                        do_cancel = true;
                    }
                }
                EditTool::Scale => {
                    egui::Grid::new("e3_scale_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Factor XY:");
                            ui.add(
                                egui::DragValue::new(&mut params.scale_xy)
                                    .speed(0.05)
                                    .max_decimals(4),
                            );
                            ui.end_row();
                            ui.label("Factor Z:");
                            ui.add(
                                egui::DragValue::new(&mut params.scale_z)
                                    .speed(0.05)
                                    .max_decimals(4),
                            );
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    if ui.button("Cancel (Esc)").clicked() {
                        do_cancel = true;
                    }
                }
                EditTool::Continue => {
                    let queued = state.edit.tool_workflow.picked_points.len();
                    ui.label(RichText::new(format!("Queued points: {queued}")).small());
                    if state
                        .edit
                        .tool_workflow
                        .continue_target_polyline_id
                        .is_none()
                    {
                        ui.checkbox(&mut params.continue_closed_new, "Closed string (≥ 3 pts)");
                        ui.horizontal(|ui| {
                            ui.label("String ID:");
                            ui.add(
                                egui::TextEdit::singleline(&mut params.continue_string_id)
                                    .desired_width(140.0)
                                    .hint_text("(optional)"),
                            );
                        });
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(queued > 0, egui::Button::new("Undo Pt"))
                            .clicked()
                        {
                            do_pop_continue = true;
                        }
                        if ui
                            .add_enabled(queued > 0, egui::Button::new("Finish (Enter)"))
                            .clicked()
                        {
                            do_finish_continue = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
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
                        ui.label("RL (m):");
                        ui.add(
                            egui::DragValue::new(&mut params.project_rl)
                                .speed(0.5)
                                .max_decimals(3),
                        );
                    });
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
                EditTool::Drape | EditTool::ProjectToSurface => {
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
                        if selected_is_cold && pending_confirm {
                            if ui
                                .button(
                                    RichText::new("Load Surface & Apply")
                                        .color(Color32::from_rgb(245, 195, 90)),
                                )
                                .clicked()
                            {
                                do_confirm_cold_apply = true;
                            }
                        } else if selected_is_cold {
                            if ui
                                .add_enabled(has_surface, egui::Button::new("Apply"))
                                .clicked()
                            {
                                state.edit.tool_workflow.pending_cold_surface_confirm =
                                    params.surface_target_id.clone();
                            }
                        } else if ui
                            .add_enabled(has_surface, egui::Button::new("Apply (Enter)"))
                            .clicked()
                        {
                            do_apply_numeric = true;
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            do_cancel = true;
                        }
                    });
                }
                EditTool::Offset => {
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
                            ui.label("Side:");
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut params.offset_side,
                                    OffsetSide::Left,
                                    "Left",
                                );
                                ui.selectable_value(
                                    &mut params.offset_side,
                                    OffsetSide::Right,
                                    "Right",
                                );
                                ui.selectable_value(
                                    &mut params.offset_side,
                                    OffsetSide::Outward,
                                    "Outward",
                                );
                                ui.selectable_value(
                                    &mut params.offset_side,
                                    OffsetSide::Inward,
                                    "Inward",
                                );
                            });
                            ui.end_row();
                            ui.label("Δz (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.offset_delta_z)
                                    .speed(0.2)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                        });
                    ui.label(
                        RichText::new("Outward / Inward apply to closed strings.")
                            .small()
                            .color(Color32::from_rgb(160, 170, 185)),
                    );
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
                EditTool::CopyParallel => {
                    egui::Grid::new("e5_copy_parallel_grid")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Distance d (m):");
                            ui.add(
                                egui::DragValue::new(&mut params.parallel_distance)
                                    .range(0.0..=1_000_000.0)
                                    .speed(0.5)
                                    .max_decimals(3),
                            );
                            ui.end_row();
                            ui.label("Side:");
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut params.parallel_side,
                                    OffsetSide::Left,
                                    "Left",
                                );
                                ui.selectable_value(
                                    &mut params.parallel_side,
                                    OffsetSide::Right,
                                    "Right",
                                );
                                ui.selectable_value(
                                    &mut params.parallel_side,
                                    OffsetSide::Outward,
                                    "Outward",
                                );
                                ui.selectable_value(
                                    &mut params.parallel_side,
                                    OffsetSide::Inward,
                                    "Inward",
                                );
                            });
                            ui.end_row();
                            ui.label("Δz:");
                            ui.label(
                                RichText::new("0.0 m (fixed)")
                                    .small()
                                    .color(Color32::from_rgb(180, 190, 205)),
                            );
                            ui.end_row();
                        });
                    ui.label(
                        RichText::new("Outward / Inward apply to closed strings.")
                            .small()
                            .color(Color32::from_rgb(160, 170, 185)),
                    );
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
                _ => {}
            }
        });

    if do_cancel {
        state.cancel_active_edit_tool();
    } else if do_confirm_selection {
        if let Err(err) = state.edit_tool_confirm_selection() {
            state.last_error = Some(err.to_string());
        }
    } else if do_pop_continue {
        state.edit_tool_pop_draft_point();
    } else if do_finish_continue {
        if let Err(err) = state.edit_tool_finish_continue() {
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
            EditTool::CopyDuplicate => {
                let d = state.edit.tool_params.copy_delta;
                let n = state.edit.tool_params.copy_count.max(1);
                state
                    .edit_copy_duplicate_selected(Vec3::new(d[0], d[1], d[2]), n)
                    .map(|_| ())
            }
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
            EditTool::Drape => {
                if let Some(surface_id) = state.edit.tool_params.surface_target_id.clone() {
                    let insert_edges = state.edit.tool_params.drape_insert_edge_intersections;
                    state
                        .edit_drape_selected_with_confirm(&surface_id, insert_edges, confirm_cold)
                        .map(|_| ())
                } else {
                    Err(crate::state::AppError::InvalidParameter(
                        "Select a reference surface first.".to_string(),
                    ))
                }
            }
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
            EditTool::Offset => {
                let d = state.edit.tool_params.offset_distance;
                let side = state.edit.tool_params.offset_side;
                let dz = state.edit.tool_params.offset_delta_z;
                state.edit_offset_selected(d, side, dz).map(|_| ())
            }
            EditTool::CopyParallel => {
                let d = state.edit.tool_params.parallel_distance;
                let side = state.edit.tool_params.parallel_side;
                state.edit_copy_parallel_selected(d, side).map(|_| ())
            }
            _ => Ok(()),
        };
        match res {
            Ok(()) => {
                state.edit.active_tool = EditTool::None;
                state.edit.tool_workflow.reset();
                if state.interaction_mode == crate::state::InteractionMode::EditTool {
                    state.interaction_mode = crate::state::InteractionMode::Navigate;
                }
                state.analyse.clear_hover();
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
