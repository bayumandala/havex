use crate::state::{
    AppState, EditPointsSubMode, EditTool, EditToolPhase, EntitySnapshot, InteractionMode,
    PickBoxDrag, PickBoxMode, SnapQueryMode, SnapSourceKind,
};
use crate::theme;
use egui::{Color32, Pos2, Rect, Sense, Stroke, TextureId, Vec2 as EguiVec2};
use havex_geom::Vec3;

/// Output returned each frame from the 3D viewport panel to coordinate offscreen texture sizing.
#[derive(Debug, Clone, Copy)]
pub struct ViewportFrameOutput {
    /// Physical render target width in pixels (`>= 1`).
    pub physical_width: u32,
    /// Physical render target height in pixels (`>= 1`).
    pub physical_height: u32,
    /// Logical viewport aspect ratio (`width / height`).
    pub aspect: f64,
}

/// Compute symmetric multiplicative zoom factor from egui `smooth_scroll_delta.y`.
///
/// Uses an exponential step (`0.003` per scroll unit, ~2x faster than `0.0015`) so equal
/// zoom-in and zoom-out scrolls cancel exactly (`factor(+d) * factor(-d) == 1.0`).
#[inline]
pub fn scroll_zoom_factor(scroll_y: f64) -> f64 {
    const SCROLL_ZOOM_RATE: f64 = 0.003;
    if !scroll_y.is_finite() {
        return 1.0;
    }
    (-scroll_y * SCROLL_ZOOM_RATE).exp().clamp(0.25, 4.0)
}

/// Render the interactive 3D viewport panel, handle `Camera64` orbit/pan/zoom, trigger `f64`
/// CPU raycast picking on hover/click, and draw 3D measurement HUD markers.
pub fn show_viewport3d(
    ui: &mut egui::Ui,
    state: &mut AppState,
    texture_id: Option<TextureId>,
) -> ViewportFrameOutput {
    let available = ui.available_size();
    let logical_w = available.x.max(1.0);
    let logical_h = available.y.max(1.0);
    let ppp = ui.ctx().pixels_per_point();
    let physical_width = ((logical_w * ppp).round() as u32).max(1);
    let physical_height = ((logical_h * ppp).round() as u32).max(1);

    let (rect, response) =
        ui.allocate_exact_size(EguiVec2::new(logical_w, logical_h), Sense::click_and_drag());

    // 1. Draw the offscreen wgpu color texture (or dark fallback if not yet initialized).
    if let Some(tex_id) = texture_id {
        let uv = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0));
        ui.painter().image(tex_id, rect, uv, Color32::WHITE);
    } else {
        let [r, g, b] = state.project_settings.viewport_background.srgb_u8();
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(r, g, b));
    }

    // 2. Camera64 orbit / pan / zoom controls (full f64).
    //    - Primary (left) drag: Pan in Navigate immediately, or after drag/long-press in click modes
    //      (disabled in ZoomWindow where primary drag draws the zoom box)
    //    - Middle drag: Orbit (3D rotate around pivot)
    //    - Secondary (right) drag: Disabled (reserved for future context menu)
    let delta = response.drag_delta();
    let is_navigate = state.interaction_mode == InteractionMode::Navigate;
    let is_pick_mode = matches!(
        state.interaction_mode,
        InteractionMode::PickVolumeBoundary { .. }
            | InteractionMode::PickSurfaceCropBoundary { .. }
    );
    let is_draw_box_mode = matches!(
        state.interaction_mode,
        InteractionMode::DrawVolumeBoundaryBox { .. }
    );
    let is_edit_points_mode = state.interaction_mode == InteractionMode::EditPoints;
    let is_edit_tool_mode = state.interaction_mode == InteractionMode::EditTool;
    let is_edit_tool_select =
        is_edit_tool_mode && state.edit.tool_workflow.phase == EditToolPhase::SelectElements;
    let is_edit_tool_pick =
        is_edit_tool_mode && state.edit.tool_workflow.phase == EditToolPhase::PickPoints;
    let (mod_shift, mod_ctrl) =
        ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
    let is_pick_box_mode = is_pick_mode || is_navigate || is_edit_tool_select;
    let is_pick_box_gesture =
        is_pick_box_mode && (mod_shift || mod_ctrl || state.pick_box_drag.is_some());
    let can_primary_pan = !is_pick_box_gesture
        && !(is_edit_points_mode && state.edit.edit_points.dragging.is_some())
        && (is_navigate
            || (state.interaction_mode != InteractionMode::ZoomWindow
                && !is_draw_box_mode
                && !is_edit_points_mode
                && !ui.input(|i| i.pointer.could_any_button_be_click())));

    if response.dragged_by(egui::PointerButton::Middle) {
        const ORBIT_SENSITIVITY: f64 = 0.006;
        state.is_orbiting = true;
        state.orbit_camera_around_pivot(
            -f64::from(delta.x) * ORBIT_SENSITIVITY,
            f64::from(delta.y) * ORBIT_SENSITIVITY,
        );
    } else {
        state.is_orbiting = false;
        if response.dragged_by(egui::PointerButton::Primary) && can_primary_pan {
            state.camera.pan_screen(
                f64::from(delta.x),
                f64::from(delta.y),
                f64::from(rect.height()),
            );
        }
    }

    if response.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.01 {
            let factor = scroll_zoom_factor(f64::from(scroll_y));
            state.camera.zoom(factor);
        }
    }

    // 2b. Viewport hotkeys:
    //     - Shift+A: toggle XYZ axis visibility on/off
    //     - C (Centre): snap 3D rotation pivot to entity under cursor (vertex priority > surface > edge)
    //     - T (Top): perpendicular top-down plan view (North up, East right)
    //     - F (Fit): zoom extents to all active/visible loaded data
    //     - W (Zoom Window): drag a rectangle to zoom into selected area
    if !ui.ctx().egui_wants_keyboard_input() {
        let (shift_a, key_c, key_t, key_f, key_w) = ui.input(|i| {
            let no_ctrl_alt = !i.modifiers.ctrl && !i.modifiers.alt;
            let bare = no_ctrl_alt && !i.modifiers.shift;
            (
                no_ctrl_alt && i.modifiers.shift && i.key_pressed(egui::Key::A),
                bare && i.key_pressed(egui::Key::C),
                bare && i.key_pressed(egui::Key::T),
                bare && i.key_pressed(egui::Key::F),
                bare && i.key_pressed(egui::Key::W),
            )
        });
        if shift_a {
            state.show_pivot_axis = !state.show_pivot_axis;
        }
        if key_c {
            if let Some(pointer_pos) = response.hover_pos().filter(|p| rect.contains(*p)) {
                let sx = f64::from(pointer_pos.x - rect.min.x);
                let sy = f64::from(pointer_pos.y - rect.min.y);
                let vw = f64::from(rect.width());
                let vh = f64::from(rect.height());
                if let Err(err) = state.set_pivot_from_screen_f64(sx, sy, vw, vh) {
                    state.last_error = Some(err.to_string());
                }
            }
        }
        if key_t {
            state.set_top_view_north_up();
        }
        if key_f {
            let aspect = f64::from(logical_w) / f64::from(logical_h);
            if let Err(err) = state.fit_camera_to_visible(aspect) {
                state.last_error = Some(err.to_string());
            }
        }
        if key_w {
            state.zoom_window_start = None;
            state.interaction_mode = InteractionMode::ZoomWindow;
            state.status_message =
                "Zoom Window (W): drag a rectangle in viewport (Esc to cancel).".to_string();
        }
    }

    // 2c. Zoom Window (W) drag interaction: primary drag draws selection box, release zooms in.
    if state.interaction_mode == InteractionMode::ZoomWindow {
        if response.drag_started_by(egui::PointerButton::Primary) {
            if let Some(pos) = response.interact_pointer_pos() {
                state.zoom_window_start = Some([
                    (pos.x - rect.min.x).clamp(0.0, rect.width()),
                    (pos.y - rect.min.y).clamp(0.0, rect.height()),
                ]);
            }
        }
        if response.drag_stopped_by(egui::PointerButton::Primary) {
            if let (Some([x0, y0]), Some(end_pos)) = (
                state.zoom_window_start.take(),
                response.interact_pointer_pos(),
            ) {
                let x1 = (end_pos.x - rect.min.x).clamp(0.0, rect.width());
                let y1 = (end_pos.y - rect.min.y).clamp(0.0, rect.height());
                if let Err(err) = state.zoom_to_screen_window_f64(
                    f64::from(x0),
                    f64::from(y0),
                    f64::from(x1),
                    f64::from(y1),
                    f64::from(rect.width()),
                    f64::from(rect.height()),
                ) {
                    state.last_error = Some(err.to_string());
                }
            }
            state.interaction_mode = InteractionMode::Navigate;
        }
    } else {
        state.zoom_window_start = None;
    }

    // 2c-bis. Draw Volume Boundary Box drag interaction: primary drag draws a rectangular calculation boundary.
    if is_draw_box_mode {
        if response.drag_started_by(egui::PointerButton::Primary) {
            let start_pos = ui
                .input(|i| i.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos());
            if let Some(pos) = start_pos {
                state.draw_box_start = Some([
                    (pos.x - rect.min.x).clamp(0.0, rect.width()),
                    (pos.y - rect.min.y).clamp(0.0, rect.height()),
                ]);
            }
        }
        if response.drag_stopped_by(egui::PointerButton::Primary) {
            if let (Some([x0, y0]), Some(end_pos)) =
                (state.draw_box_start.take(), response.interact_pointer_pos())
            {
                let x1 = (end_pos.x - rect.min.x).clamp(0.0, rect.width());
                let y1 = (end_pos.y - rect.min.y).clamp(0.0, rect.height());
                if let Err(err) = state.commit_draw_volume_boundary_box_screen_f64(
                    f64::from(x0),
                    f64::from(y0),
                    f64::from(x1),
                    f64::from(y1),
                    f64::from(rect.width()),
                    f64::from(rect.height()),
                ) {
                    state.last_error = Some(err.to_string());
                }
            }
        }
    } else {
        state.draw_box_start = None;
    }

    // 2d. Shift+Drag (box select / add) and Ctrl+Drag (box deselect / remove) during polygon picking
    //     or normal (`Navigate`) element selection.
    if is_pick_box_mode {
        if response.drag_started_by(egui::PointerButton::Primary) && (mod_shift || mod_ctrl) {
            if let Some(pos) = response.interact_pointer_pos() {
                let mode = if mod_ctrl {
                    PickBoxMode::Remove
                } else {
                    PickBoxMode::Add
                };
                state.pick_box_drag = Some(PickBoxDrag {
                    start: [
                        (pos.x - rect.min.x).clamp(0.0, rect.width()),
                        (pos.y - rect.min.y).clamp(0.0, rect.height()),
                    ],
                    mode,
                });
            }
        }
        if response.drag_stopped_by(egui::PointerButton::Primary) {
            if let Some(drag) = state.pick_box_drag.take() {
                if let Some(end_pos) = response.interact_pointer_pos() {
                    let x1 = (end_pos.x - rect.min.x).clamp(0.0, rect.width());
                    let y1 = (end_pos.y - rect.min.y).clamp(0.0, rect.height());
                    let res = if is_pick_mode {
                        state.apply_pick_box_screen_f64(
                            f64::from(drag.start[0]),
                            f64::from(drag.start[1]),
                            f64::from(x1),
                            f64::from(y1),
                            f64::from(rect.width()),
                            f64::from(rect.height()),
                            drag.mode,
                        )
                    } else {
                        state.apply_normal_select_box_screen_f64(
                            f64::from(drag.start[0]),
                            f64::from(drag.start[1]),
                            f64::from(x1),
                            f64::from(y1),
                            f64::from(rect.width()),
                            f64::from(rect.height()),
                            drag.mode,
                        )
                    };
                    if let Err(err) = res {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
        }
    } else {
        state.pick_box_drag = None;
    }

    // 2e. Edit › Edit Points vertex drag interaction (commits ONE EditChangeSet on release).
    if is_edit_points_mode {
        let vw = f64::from(rect.width());
        let vh = f64::from(rect.height());
        if state.edit.edit_points.sub_mode == EditPointsSubMode::MoveVertex {
            if response.drag_started_by(egui::PointerButton::Primary) {
                let start_pos = ui
                    .input(|i| i.pointer.press_origin())
                    .or_else(|| response.interact_pointer_pos());
                if let Some(pos) = start_pos {
                    let sx = f64::from((pos.x - rect.min.x).clamp(0.0, rect.width()));
                    let sy = f64::from((pos.y - rect.min.y).clamp(0.0, rect.height()));
                    if let Some((kind, eid, vi)) =
                        state.edit_points_pick_vertex_at_screen(sx, sy, vw, vh)
                    {
                        if let Err(err) = state.edit_points_begin_drag(kind, eid, vi) {
                            state.last_error = Some(err.to_string());
                        }
                    }
                }
            }
            if state.edit.edit_points.dragging.is_some()
                && response.dragged_by(egui::PointerButton::Primary)
            {
                if let Some(pos) = response.interact_pointer_pos() {
                    let sx = f64::from((pos.x - rect.min.x).clamp(0.0, rect.width()));
                    let sy = f64::from((pos.y - rect.min.y).clamp(0.0, rect.height()));
                    let snap_mode = if !ui.ctx().egui_wants_keyboard_input()
                        && ui.input(|i| i.modifiers.is_none() && i.key_down(egui::Key::S))
                    {
                        SnapQueryMode::ForceVertex
                    } else if !ui.ctx().egui_wants_keyboard_input()
                        && ui.input(|i| i.modifiers.is_none() && i.key_down(egui::Key::E))
                    {
                        SnapQueryMode::ForceSegment
                    } else {
                        SnapQueryMode::Auto
                    };
                    match state.resolve_analyse_pick_screen_f64(sx, sy, vw, vh, snap_mode) {
                        Ok(Some(picked)) => {
                            if let Err(err) = state.edit_points_update_drag(picked.position) {
                                state.last_error = Some(err.to_string());
                            }
                        }
                        Ok(None) => {}
                        Err(err) => {
                            state.last_error = Some(err.to_string());
                        }
                    }
                }
            }
            if response.drag_stopped_by(egui::PointerButton::Primary)
                && state.edit.edit_points.dragging.is_some()
            {
                if let Err(err) = state.edit_points_commit_drag() {
                    state.last_error = Some(err.to_string());
                }
            }
        }
    }

    // 3. Exact f64 CPU raycast picking on hover & click (never reads f32 GPU depth buffer).
    let is_analyse_mode = matches!(
        state.interaction_mode,
        InteractionMode::Measure3D | InteractionMode::MeasurePolyline
    );
    if !is_analyse_mode && !is_edit_points_mode && !is_edit_tool_pick {
        state.analyse.hover_preview = None;
    }

    let is_pointer_dragging = state.is_orbiting
        || state.pick_box_drag.is_some()
        || state.zoom_window_start.is_some()
        || state.draw_box_start.is_some()
        || response.dragged_by(egui::PointerButton::Primary)
        || response.dragged_by(egui::PointerButton::Middle);
    let is_scrolling = ui.input(|i| i.smooth_scroll_delta.y.abs() > 0.0);

    if let Some(pointer_pos) = response.hover_pos() {
        if rect.contains(pointer_pos) {
            let sx = f64::from(pointer_pos.x - rect.min.x);
            let sy = f64::from(pointer_pos.y - rect.min.y);
            let vw = f64::from(rect.width());
            let vh = f64::from(rect.height());

            if is_pointer_dragging || is_scrolling {
                state.clear_hover_element();
            } else {
                let now_secs = ui.input(|i| i.time);
                if let Some(wait_secs) = state.advance_hover_dwell(sx as f32, sy as f32, now_secs) {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(
                            wait_secs.max(0.016),
                        ));
                } else if let Err(err) = state.update_hover_element_at_screen(sx, sy, vw, vh) {
                    state.last_error = Some(err.to_string());
                }
            }

            match state.pick_screen_f64(sx, sy, vw, vh) {
                Ok(hit) => {
                    state.hover_pick = hit.clone();

                    if is_analyse_mode || is_edit_points_mode || is_edit_tool_pick {
                        if let Err(err) =
                            state.update_analyse_hover_preview(sx, sy, vw, vh, hit.as_ref())
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }

                    // Bare `S` (force Vertex) / `E` (force Segment) hotkeys during Analyse & E3 Edit Tool pick modes.
                    // Strictly requires no modifiers so `Ctrl+S` Save Project keeps working.
                    if (is_analyse_mode || is_edit_tool_pick)
                        && !ui.ctx().egui_wants_keyboard_input()
                    {
                        let (bare_s, bare_e) = ui.input_mut(|i| {
                            if !i.modifiers.is_none() {
                                return (false, false);
                            }
                            let s = i.consume_key(egui::Modifiers::NONE, egui::Key::S);
                            let e = if s {
                                false
                            } else {
                                i.consume_key(egui::Modifiers::NONE, egui::Key::E)
                            };
                            (s, e)
                        });
                        if bare_s {
                            let res = if is_edit_tool_pick {
                                state
                                    .edit_tool_pick_point_screen_f64(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceVertex,
                                    )
                                    .map(|_| ())
                            } else {
                                state
                                    .pick_and_record_analyse_point(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceVertex,
                                    )
                                    .map(|_| ())
                            };
                            if let Err(err) = res {
                                state.last_error = Some(err.to_string());
                            }
                        } else if bare_e {
                            let res = if is_edit_tool_pick {
                                state
                                    .edit_tool_pick_point_screen_f64(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceSegment,
                                    )
                                    .map(|_| ())
                            } else {
                                state
                                    .pick_and_record_analyse_point(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceSegment,
                                    )
                                    .map(|_| ())
                            };
                            if let Err(err) = res {
                                state.last_error = Some(err.to_string());
                            }
                        }
                    }

                    if response.clicked_by(egui::PointerButton::Primary) {
                        if matches!(
                            state.interaction_mode,
                            InteractionMode::PickVolumeBoundary { .. }
                        ) {
                            if let Err(err) =
                                state.toggle_pick_volume_boundary_at_screen(sx, sy, vw, vh)
                            {
                                state.last_error = Some(err.to_string());
                            }
                        } else if matches!(
                            state.interaction_mode,
                            InteractionMode::PickSurfaceCropBoundary { .. }
                        ) {
                            if let Err(err) =
                                state.toggle_pick_surface_crop_boundary_at_screen(sx, sy, vw, vh)
                            {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_analyse_mode {
                            if let Err(err) = state.pick_and_record_analyse_point(
                                sx,
                                sy,
                                vw,
                                vh,
                                SnapQueryMode::Auto,
                            ) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if matches!(
                            state.interaction_mode,
                            InteractionMode::InspectElementDetails
                                | InteractionMode::InspectElementStatistics
                        ) {
                            let open_details = matches!(
                                state.interaction_mode,
                                InteractionMode::InspectElementDetails
                            );
                            let open_stats = matches!(
                                state.interaction_mode,
                                InteractionMode::InspectElementStatistics
                            );
                            if let Err(err) = state.pick_element_at_screen(
                                sx,
                                sy,
                                vw,
                                vh,
                                open_details,
                                open_stats,
                            ) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_edit_points_mode {
                            match state.edit.edit_points.sub_mode {
                                EditPointsSubMode::MoveVertex => {
                                    if let Some((kind, eid, vi)) =
                                        state.edit_points_pick_vertex_at_screen(sx, sy, vw, vh)
                                    {
                                        if let Err(err) =
                                            state.edit_points_select_vertex(kind, eid, vi)
                                        {
                                            state.last_error = Some(err.to_string());
                                        }
                                    }
                                }
                                EditPointsSubMode::InsertVertex => {
                                    if let Some((eid, seg_idx, t)) =
                                        state.edit_points_pick_segment_at_screen(sx, sy, vw, vh)
                                    {
                                        if let Err(err) =
                                            state.edit_points_insert_vertex_at_t(eid, seg_idx, t)
                                        {
                                            state.last_error = Some(err.to_string());
                                        }
                                    }
                                }
                            }
                        } else if is_edit_tool_select {
                            if let Err(err) =
                                state.select_element_at_screen(sx, sy, vw, vh, mod_shift, mod_ctrl)
                            {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_edit_tool_pick {
                            if let Err(err) = state.edit_tool_pick_point_screen_f64(
                                sx,
                                sy,
                                vw,
                                vh,
                                SnapQueryMode::Auto,
                            ) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_navigate {
                            if let Err(err) =
                                state.select_element_at_screen(sx, sy, vw, vh, mod_shift, mod_ctrl)
                            {
                                state.last_error = Some(err.to_string());
                            }
                            if let Some(pick) = hit {
                                state.last_click_pick = Some(pick);
                            }
                        } else if let Some(pick) = hit {
                            match state.interaction_mode.clone() {
                                InteractionMode::Navigate => {}
                                InteractionMode::Measure3D
                                | InteractionMode::MeasurePolyline
                                | InteractionMode::InspectElementDetails
                                | InteractionMode::InspectElementStatistics => {}
                                InteractionMode::PickVolumeBoundary { .. }
                                | InteractionMode::DrawVolumeBoundaryBox { .. }
                                | InteractionMode::PickSurfaceCropBoundary { .. } => {}
                                InteractionMode::DrawSectionLine
                                | InteractionMode::DrawSectionPolyline => {
                                    state.record_section_point(pick.point, true);
                                }
                                InteractionMode::ZoomWindow
                                | InteractionMode::EditPoints
                                | InteractionMode::EditTool => {}
                            }
                        }
                    }
                    if response.clicked_by(egui::PointerButton::Secondary)
                        && state.interaction_mode == InteractionMode::DrawSectionPolyline
                        && state.section.draft_points.len() >= 2
                    {
                        if let Err(err) = state.finalize_section_draft(true) {
                            state.last_error = Some(err.to_string());
                        } else {
                            state.interaction_mode = InteractionMode::Navigate;
                        }
                    }
                }
                Err(err) => {
                    state.last_error = Some(err.to_string());
                }
            }
        } else {
            state.clear_hover_element();
        }
    } else {
        state.clear_hover_element();
    }

    if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        match state.interaction_mode {
            InteractionMode::PickVolumeBoundary { .. } => {
                if let Err(err) = state.commit_pick_volume_boundary() {
                    state.last_error = Some(err.to_string());
                }
            }
            InteractionMode::PickSurfaceCropBoundary { .. } => {
                if let Err(err) = state.commit_pick_surface_crop_boundary() {
                    state.last_error = Some(err.to_string());
                }
            }
            InteractionMode::MeasurePolyline => {
                if let Err(err) = state.finish_analyse_polyline() {
                    state.last_error = Some(err.to_string());
                }
            }
            InteractionMode::EditTool => {
                if let Err(err) = state.edit_tool_confirm_selection() {
                    state.last_error = Some(err.to_string());
                }
            }
            _ => {}
        }
    }

    if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Backspace)) {
        if state.interaction_mode == InteractionMode::MeasurePolyline {
            state.pop_analyse_polyline_point();
        } else if state.interaction_mode == InteractionMode::EditTool {
            state.edit_tool_pop_draft_point();
        }
    }

    if matches!(state.interaction_mode, InteractionMode::Navigate)
        && !state.element_inspect.selected_elements.is_empty()
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        state.clear_viewport_selection();
    }

    if !matches!(state.interaction_mode, InteractionMode::Navigate)
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        match state.interaction_mode {
            InteractionMode::DrawSectionLine | InteractionMode::DrawSectionPolyline => {
                state.interaction_mode = InteractionMode::Navigate;
                state.status_message = "Keluar dari mode gambar garis section.".to_string();
            }
            InteractionMode::ZoomWindow => {
                state.zoom_window_start = None;
                state.interaction_mode = InteractionMode::Navigate;
                state.status_message = "Zoom Window dibatalkan.".to_string();
            }
            InteractionMode::Measure3D | InteractionMode::MeasurePolyline => {
                state.cancel_analyse_mode();
            }
            InteractionMode::InspectElementDetails | InteractionMode::InspectElementStatistics => {
                state.interaction_mode = InteractionMode::Navigate;
                state.status_message = "Exited element inspection mode.".to_string();
            }
            InteractionMode::PickVolumeBoundary { .. } => {
                state.cancel_pick_volume_boundary();
            }
            InteractionMode::DrawVolumeBoundaryBox { .. } => {
                state.cancel_draw_volume_boundary_box();
            }
            InteractionMode::PickSurfaceCropBoundary { .. } => {
                state.cancel_pick_surface_crop_boundary();
            }
            InteractionMode::EditPoints | InteractionMode::EditTool => {
                state.handle_edit_escape_shortcut();
            }
            InteractionMode::Navigate => {}
        }
    }

    // 4. Draw DXF text annotations, normal selection, 3D XYZ pivot axis, measurement markers,
    //    section preview, zoom window, hover tooltip, and Pickbox cursor.
    draw_text_annotations(ui, state, rect);
    draw_viewport_selection_overlay(ui, state, rect);
    draw_edit_points_overlay(ui, state, rect);
    draw_edit_tool_overlay(ui, state, rect);
    draw_boundary_pick_overlay(ui, state, rect);
    draw_pivot_axis_overlay(ui, state, rect);
    draw_measure_overlay(ui, state, rect);
    draw_section_overlay(ui, state, rect);
    draw_zoom_window_overlay(ui, state, rect, response.interact_pointer_pos());
    draw_volume_boundary_box_overlay(ui, state, rect, response.interact_pointer_pos());
    draw_pick_box_overlay(ui, state, rect, response.interact_pointer_pos());
    draw_hover_element_tooltip(ui, state, rect, response.hover_pos(), is_pointer_dragging);
    draw_pickbox_cursor(ui, state, rect, response.hover_pos(), is_pointer_dragging);

    // 5. Draw compact top-left performance & telemetry HUD.
    draw_stats_hud(ui, state, rect);

    ViewportFrameOutput {
        physical_width,
        physical_height,
        aspect: f64::from(logical_w) / f64::from(logical_h),
    }
}

fn draw_boundary_pick_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let (selected_pairs, banner): (Vec<(String, u32)>, String) = match &state.interaction_mode {
        InteractionMode::PickVolumeBoundary { selected, .. } => {
            let banner = format!(
                "PICK VOLUME BOUNDARIES: {} selected  |  Click: toggle  |  Shift+Drag: box select  |  Ctrl+Drag: deselect  |  Enter: confirm  |  Esc: cancel",
                selected.len()
            );
            (selected.clone(), banner)
        }
        InteractionMode::PickSurfaceCropBoundary { selected } => {
            let banner = format!(
                "PICK SURFACE CROP BOUNDARIES: {} selected  |  Click: toggle  |  Shift+Drag: box select  |  Ctrl+Drag: deselect  |  Enter: confirm  |  Esc: cancel",
                selected.len()
            );
            (selected.clone(), banner)
        }
        _ => return,
    };

    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let highlight = Color32::from_rgb(0, 255, 224);

    for (order_idx, (bid, fid)) in selected_pairs.iter().enumerate() {
        let Some(bnd) = state.boundaries.iter().find(|b| b.id == *bid) else {
            continue;
        };
        let Some(feat) = bnd.features.iter().find(|f| f.id == *fid) else {
            continue;
        };
        let ring = &feat.polygon.exterior;
        if ring.len() < 2 {
            continue;
        }
        let mut pts: Vec<Pos2> = Vec::with_capacity(ring.len() + 1);
        let mut sum_x = 0.0_f32;
        let mut sum_y = 0.0_f32;
        for (i, &p) in ring.iter().enumerate() {
            let z = feat.exterior_vertex_z(i, bnd.elevation_z);
            let world = havex_geom::Vec3::new(p.x, p.y, z);
            if let Some((sx, sy)) = state.project_world_to_screen(world, vw, vh) {
                let pt = Pos2::new(rect.min.x + sx, rect.min.y + sy);
                sum_x += pt.x;
                sum_y += pt.y;
                pts.push(pt);
            }
        }
        let orig_len = pts.len();
        if orig_len >= 2 {
            let center = Pos2::new(sum_x / orig_len as f32, sum_y / orig_len as f32);
            if pts.first() != pts.last() {
                if let Some(&first) = pts.first() {
                    pts.push(first);
                }
            }
            painter.add(egui::Shape::line(pts, Stroke::new(3.0, highlight)));
            // Draw 1-based selection order badge at polygon centroid.
            let num_text = format!("{}", order_idx + 1);
            let galley = painter.layout_no_wrap(
                num_text,
                theme::font_mono(theme::SIZE_MICRO),
                Color32::from_rgb(10, 16, 22),
            );
            let pill = Rect::from_center_size(center, galley.size() + egui::vec2(8.0, 4.0));
            painter.rect_filled(pill, 3.0, highlight);
            painter.galley(
                Pos2::new(
                    center.x - galley.size().x * 0.5,
                    center.y - galley.size().y * 0.5,
                ),
                galley,
                Color32::from_rgb(10, 16, 22),
            );
        }
    }

    let pos = Pos2::new(rect.center().x, rect.min.y + 18.0);
    let galley = painter.layout_no_wrap(banner, theme::font_ui_medium(13.0), highlight);
    let bg_rect = Rect::from_center_size(pos, galley.size() + egui::vec2(16.0, 8.0));
    painter.rect_filled(
        bg_rect,
        4.0,
        Color32::from_rgba_unmultiplied(12, 20, 28, 225),
    );
    painter.rect_stroke(
        bg_rect,
        4.0,
        Stroke::new(1.2, highlight),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(pos.x - galley.size().x * 0.5, pos.y - galley.size().y * 0.5),
        galley,
        highlight,
    );
}

fn draw_snap_marker(
    painter: &egui::Painter,
    pos: Pos2,
    source: SnapSourceKind,
    radius: f32,
    fill: Color32,
    stroke: Stroke,
) {
    match source {
        SnapSourceKind::Surface => {
            painter.circle_filled(pos, radius, fill);
            painter.circle_stroke(pos, radius, stroke);
        }
        SnapSourceKind::Vertex => {
            let r = Rect::from_center_size(pos, EguiVec2::splat(radius * 2.0));
            painter.rect_filled(r, 0.0, fill);
            painter.rect_stroke(r, 0.0, stroke, egui::StrokeKind::Middle);
        }
        SnapSourceKind::Segment => {
            let h = radius * 1.15;
            let pts = vec![
                Pos2::new(pos.x, pos.y - h),
                Pos2::new(pos.x + h, pos.y + h * 0.85),
                Pos2::new(pos.x - h, pos.y + h * 0.85),
            ];
            painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
        }
        SnapSourceKind::PlaneZ0 => {
            let d = radius * 1.1;
            let cross_stroke = Stroke::new(stroke.width.max(2.0), fill);
            painter.line_segment(
                [
                    Pos2::new(pos.x - d, pos.y - d),
                    Pos2::new(pos.x + d, pos.y + d),
                ],
                cross_stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(pos.x - d, pos.y + d),
                    Pos2::new(pos.x + d, pos.y - d),
                ],
                cross_stroke,
            );
        }
    }
}

fn draw_measure_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let accent = Color32::from_rgb(255, 232, 48);
    let outline = Stroke::new(1.5, Color32::BLACK);

    // 1. Point-to-Point locked markers & line
    let p1_screen = state
        .measure_start
        .and_then(|p| state.project_world_to_screen(p, vw, vh))
        .map(|(x, y)| Pos2::new(rect.min.x + x, rect.min.y + y));

    let p2_screen = state
        .measure_end
        .and_then(|p| state.project_world_to_screen(p, vw, vh))
        .map(|(x, y)| Pos2::new(rect.min.x + x, rect.min.y + y));

    if let (Some(a), Some(b)) = (p1_screen, p2_screen) {
        painter.line_segment([a, b], Stroke::new(2.0, accent));
    }
    if let Some(a) = p1_screen {
        let src = state
            .analyse
            .p1_info
            .as_ref()
            .map_or(SnapSourceKind::Surface, |p| p.source);
        draw_snap_marker(&painter, a, src, 5.5, accent, outline);
        painter.text(
            a + EguiVec2::new(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            "P1",
            theme::font_mono(theme::SIZE_DATA),
            accent,
        );
    }
    if let Some(b) = p2_screen {
        let src = state
            .analyse
            .p2_info
            .as_ref()
            .map_or(SnapSourceKind::Surface, |p| p.source);
        draw_snap_marker(&painter, b, src, 5.5, accent, outline);
        painter.text(
            b + EguiVec2::new(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            "P2",
            theme::font_mono(theme::SIZE_DATA),
            accent,
        );
    }

    if let Some(res) = state.measure_result {
        let units = &state.project_settings.units;
        let grade_str = units.format_slope_deg(res.slope_deg);
        let text = format!(
            "3D: {} | 2D: {} | dZ: {} | Grade: {grade_str}",
            units.format_length(res.distance_3d),
            units.format_length(res.distance_2d),
            units.format_length_signed(res.delta_z),
        );
        let anchor = match (p1_screen, p2_screen) {
            (Some(a), Some(b)) => Pos2::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y) - 14.0),
            _ => Pos2::new(rect.center().x, rect.min.y + 42.0),
        };
        let galley = painter.layout_no_wrap(text, theme::font_mono(theme::SIZE_DATA), accent);
        let bg_rect = Rect::from_center_size(anchor, galley.size() + EguiVec2::new(12.0, 6.0));
        painter.rect_filled(bg_rect, 4.0, Color32::from_black_alpha(190));
        painter.galley(bg_rect.min + EguiVec2::new(6.0, 3.0), galley, accent);
    }

    // 2. Polyline / Area locked markers & segments
    if !state.analyse.polyline_points.is_empty() {
        let mut poly_screen: Vec<(usize, Pos2, SnapSourceKind)> =
            Vec::with_capacity(state.analyse.polyline_points.len());
        for (idx, pt) in state.analyse.polyline_points.iter().enumerate() {
            if let Some((x, y)) = state.project_world_to_screen(pt.position, vw, vh) {
                poly_screen.push((idx, Pos2::new(rect.min.x + x, rect.min.y + y), pt.source));
            }
        }
        for win in poly_screen.windows(2) {
            if win[1].0 == win[0].0 + 1 {
                painter.line_segment([win[0].1, win[1].1], Stroke::new(2.0, accent));
            }
        }
        if state.analyse.polyline_closed && state.analyse.polyline_points.len() >= 3 {
            if let (Some(&(first_idx, first_pos, _)), Some(&(last_idx, last_pos, _))) =
                (poly_screen.first(), poly_screen.last())
            {
                if first_idx == 0 && last_idx + 1 == state.analyse.polyline_points.len() {
                    painter.line_segment([last_pos, first_pos], Stroke::new(2.0, accent));
                }
            }
        }
        for (idx, pos, src) in &poly_screen {
            draw_snap_marker(&painter, *pos, *src, 5.5, accent, outline);
            painter.text(
                *pos + EguiVec2::new(8.0, -8.0),
                egui::Align2::LEFT_BOTTOM,
                format!("P{}", idx + 1),
                theme::font_mono(theme::SIZE_MICRO),
                accent,
            );
        }
        if let Some(ref metrics) = state.analyse.polyline_metrics {
            if metrics.point_count >= 2 {
                let units = &state.project_settings.units;
                let text = if let Some(area) = metrics.plan_area_m2 {
                    format!(
                        "Poly ({} pts, closed) | Perim 2D: {} | 3D: {} | Area: {}",
                        metrics.point_count,
                        units.format_length(metrics.total_length_2d),
                        units.format_length(metrics.total_length_3d),
                        units.format_area(area),
                    )
                } else {
                    format!(
                        "Poly ({} pts) | 2D: {} | 3D: {} | dZ: {}",
                        metrics.point_count,
                        units.format_length(metrics.total_length_2d),
                        units.format_length(metrics.total_length_3d),
                        units.format_length_signed(metrics.delta_z_total),
                    )
                };
                let anchor = Pos2::new(rect.center().x, rect.min.y + 42.0);
                let galley =
                    painter.layout_no_wrap(text, theme::font_mono(theme::SIZE_DATA), accent);
                let bg_rect =
                    Rect::from_center_size(anchor, galley.size() + EguiVec2::new(12.0, 6.0));
                painter.rect_filled(bg_rect, 4.0, Color32::from_black_alpha(190));
                painter.galley(bg_rect.min + EguiVec2::new(6.0, 3.0), galley, accent);
            }
        }
    }

    // 3. Hover snap preview markers (primary + S vertex candidate + E segment candidate)
    if let Some(ref preview) = state.analyse.hover_preview {
        let cand_v_col = Color32::from_rgba_unmultiplied(92, 224, 255, 200);
        let cand_e_col = Color32::from_rgba_unmultiplied(255, 168, 72, 200);
        let primary_col = Color32::from_rgba_unmultiplied(120, 255, 140, 235);

        if let Some(ref v_cand) = preview.vertex_candidate {
            if let Some((x, y)) = state.project_world_to_screen(v_cand.position, vw, vh) {
                let pos = Pos2::new(rect.min.x + x, rect.min.y + y);
                draw_snap_marker(
                    &painter,
                    pos,
                    SnapSourceKind::Vertex,
                    5.0,
                    Color32::TRANSPARENT,
                    Stroke::new(1.6, cand_v_col),
                );
                painter.text(
                    pos + EguiVec2::new(7.0, 7.0),
                    egui::Align2::LEFT_TOP,
                    "S",
                    theme::font_mono(theme::SIZE_MICRO),
                    cand_v_col,
                );
            }
        }
        if let Some(ref e_cand) = preview.segment_candidate {
            if let Some((x, y)) = state.project_world_to_screen(e_cand.position, vw, vh) {
                let pos = Pos2::new(rect.min.x + x, rect.min.y + y);
                draw_snap_marker(
                    &painter,
                    pos,
                    SnapSourceKind::Segment,
                    5.0,
                    Color32::TRANSPARENT,
                    Stroke::new(1.6, cand_e_col),
                );
                painter.text(
                    pos + EguiVec2::new(-12.0, 7.0),
                    egui::Align2::RIGHT_TOP,
                    "E",
                    theme::font_mono(theme::SIZE_MICRO),
                    cand_e_col,
                );
            }
        }
        if let Some(ref prim) = preview.primary {
            if let Some((x, y)) = state.project_world_to_screen(prim.position, vw, vh) {
                let pos = Pos2::new(rect.min.x + x, rect.min.y + y);
                // Subtle rubber-band from last active anchor point to hover preview.
                let anchor_world = match state.interaction_mode {
                    InteractionMode::Measure3D => {
                        if state.measure_end.is_none() {
                            state.measure_start
                        } else {
                            None
                        }
                    }
                    InteractionMode::MeasurePolyline => {
                        if !state.analyse.polyline_finished {
                            state.analyse.polyline_points.last().map(|p| p.position)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(aw) = anchor_world {
                    if let Some((ax, ay)) = state.project_world_to_screen(aw, vw, vh) {
                        let ap = Pos2::new(rect.min.x + ax, rect.min.y + ay);
                        painter.line_segment(
                            [ap, pos],
                            Stroke::new(1.4, Color32::from_rgba_unmultiplied(255, 232, 48, 150)),
                        );
                    }
                }
                draw_snap_marker(
                    &painter,
                    pos,
                    prim.source,
                    6.5,
                    Color32::from_rgba_unmultiplied(120, 255, 140, 70),
                    Stroke::new(1.8, primary_col),
                );
            }
        }
    }
}

fn draw_section_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    if state.section.draft_points.is_empty() {
        return;
    }
    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let cyan = Color32::from_rgb(56, 228, 245);

    let mut screen_pts: Vec<(usize, Pos2)> = Vec::with_capacity(state.section.draft_points.len());
    for (idx, &p) in state.section.draft_points.iter().enumerate() {
        if let Some((x, y)) = state.project_world_to_screen(p, vw, vh) {
            screen_pts.push((idx, Pos2::new(rect.min.x + x, rect.min.y + y)));
        }
    }

    for win in screen_pts.windows(2) {
        if win[1].0 == win[0].0 + 1 {
            painter.line_segment([win[0].1, win[1].1], Stroke::new(2.2, cyan));
        }
    }

    // Live rubber-band preview from last drafted vertex to hovered 3D surface point.
    if matches!(
        state.interaction_mode,
        InteractionMode::DrawSectionLine | InteractionMode::DrawSectionPolyline
    ) {
        if let (Some(&(_, last_pos)), Some(ref hover)) = (screen_pts.last(), &state.hover_pick) {
            if let Some((hx, hy)) = state.project_world_to_screen(hover.point, vw, vh) {
                let hp = Pos2::new(rect.min.x + hx, rect.min.y + hy);
                painter.line_segment(
                    [last_pos, hp],
                    Stroke::new(1.5, Color32::from_rgba_unmultiplied(56, 228, 245, 160)),
                );
            }
        }
    }

    for (idx, pos) in screen_pts {
        painter.circle_filled(pos, 4.5, cyan);
        painter.circle_stroke(pos, 4.5, Stroke::new(1.2, Color32::BLACK));
        painter.text(
            pos + EguiVec2::new(7.0, -7.0),
            egui::Align2::LEFT_BOTTOM,
            format!("S{idx}"),
            theme::font_mono(theme::SIZE_MICRO),
            cyan,
        );
    }
}

fn draw_stats_hud(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let painter = ui.painter_at(rect);
    let mode_label = match &state.interaction_mode {
        InteractionMode::Navigate => "Navigate",
        InteractionMode::Measure3D => "Measure 3D",
        InteractionMode::MeasurePolyline => "Polyline / Area",
        InteractionMode::InspectElementDetails => "Element Details (D)",
        InteractionMode::InspectElementStatistics => "Element Statistics",
        InteractionMode::PickVolumeBoundary { .. } => "Pick Volume Boundary",
        InteractionMode::DrawVolumeBoundaryBox { .. } => "Draw Boundary Box",
        InteractionMode::PickSurfaceCropBoundary { .. } => "Pick Surface Crop",
        InteractionMode::DrawSectionLine => "Section Line",
        InteractionMode::DrawSectionPolyline => "Section Polyline",
        InteractionMode::ZoomWindow => "Zoom Window (W)",
        InteractionMode::EditPoints => "Edit Points",
        InteractionMode::EditTool => "Edit Tool",
    };

    let stats = state.frame_stats;
    let total_chunks = stats.mesh.visible_chunks + stats.mesh.culled_chunks;
    let hud_text = format!(
        "FPS: {:5.1} | Mode: {} | Chunks: {}/{} (culled {}) | Tris: {} | Lines: {}",
        state.fps,
        mode_label,
        stats.mesh.visible_chunks,
        total_chunks,
        stats.mesh.culled_chunks,
        stats.mesh.drawn_triangles,
        stats.lines.drawn_segments,
    );

    let galley = painter.layout_no_wrap(
        hud_text,
        theme::font_mono(theme::SIZE_DATA),
        theme::TEXT_PRIMARY,
    );
    let pos = Pos2::new(rect.min.x + 10.0, rect.min.y + 10.0);
    let bg = Rect::from_min_size(pos, galley.size() + EguiVec2::new(12.0, 8.0));
    painter.rect_filled(bg, 4.0, Color32::from_black_alpha(170));
    painter.galley(pos + EguiVec2::new(6.0, 4.0), galley, theme::TEXT_PRIMARY);
}

fn draw_text_annotations(ui: &egui::Ui, state: &AppState, rect: Rect) {
    // shortcut: cap 2000 visible labels/frame to preserve 60 FPS; upgrade to spatial index/LOD if huge DXF text clouds are needed.
    const MAX_VISIBLE_LABELS: usize = 2000;

    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    if vw <= 1.0 || vh <= 1.0 {
        return;
    }
    let Ok(vp) = state.camera.view_proj_reverse_z_f64(vw / vh) else {
        return;
    };
    let origin = state.camera.project_origin;
    let cull_rect = rect.expand(40.0);
    let text_font = theme::font_mono(theme::SIZE_DATA);
    let anno_font = theme::font_ui(theme::SIZE_MICRO);
    let text_color = Color32::from_rgb(245, 248, 255);
    let shadow_color = Color32::from_black_alpha(200);
    let anno_bg = Color32::from_rgba_unmultiplied(30, 36, 46, 205);
    let anno_border = Stroke::new(1.0, Color32::from_rgb(245, 190, 75));
    let anno_color = Color32::from_rgb(255, 224, 138);

    let mut drawn = 0usize;
    let mut draw_one = |pos_world: Vec3, label: &str, is_annotation: bool| -> bool {
        if drawn >= MAX_VISIBLE_LABELS {
            return false;
        }
        let clip = vp
            * glam::DVec4::new(
                pos_world.x - origin[0],
                pos_world.y - origin[1],
                pos_world.z - origin[2],
                1.0,
            );
        if clip.w <= 1e-9 || !clip.w.is_finite() {
            return true;
        }
        let ndc = clip.truncate() / clip.w;
        if !(0.0..=1.0).contains(&ndc.z) || !ndc.x.is_finite() || !ndc.y.is_finite() {
            return true;
        }
        let sx = ((ndc.x + 1.0) * 0.5 * vw) as f32;
        let sy = ((1.0 - ndc.y) * 0.5 * vh) as f32;
        {
            let p = Pos2::new(rect.min.x + sx, rect.min.y + sy);
            if !cull_rect.contains(p) {
                return true;
            }
            if is_annotation {
                let galley =
                    painter.layout_no_wrap(label.to_string(), anno_font.clone(), anno_color);
                let pad = EguiVec2::new(5.0, 2.0);
                let bg = Rect::from_center_size(p, galley.size() + pad * 2.0);
                painter.rect(bg, 3.0, anno_bg, anno_border, egui::StrokeKind::Outside);
                painter.galley(bg.min + pad, galley, anno_color);
            } else {
                painter.text(
                    p + EguiVec2::new(1.0, 1.0),
                    egui::Align2::CENTER_CENTER,
                    label,
                    text_font.clone(),
                    shadow_color,
                );
                painter.text(
                    p,
                    egui::Align2::CENTER_CENTER,
                    label,
                    text_font.clone(),
                    text_color,
                );
            }
            drawn += 1;
        }
        drawn < MAX_VISIBLE_LABELS
    };

    for bnd in &state.boundaries {
        if !bnd.is_displayed() {
            continue;
        }
        let show_txt = bnd.show_texts;
        let show_ann = state.show_annotations && bnd.show_annotations;
        if !show_txt && !show_ann {
            continue;
        }
        for ann in &bnd.texts {
            let is_ann = ann.is_annotation();
            if (is_ann && !show_ann) || (!is_ann && !show_txt) {
                continue;
            }
            if !draw_one(ann.position, &ann.text, is_ann) {
                return;
            }
        }
    }
}

fn draw_pivot_axis_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    if !state.show_pivot_axis {
        return;
    }

    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let origin_world = state.active_pivot_world();

    let Some((ox, oy)) = state.project_world_to_screen(origin_world, vw, vh) else {
        return;
    };
    let origin_pos = Pos2::new(rect.min.x + ox, rect.min.y + oy);

    // Subtle trackball ring while actively orbiting around the XYZ pivot.
    if state.is_orbiting {
        let radius = (rect.width().min(rect.height()) * 0.36).max(32.0);
        painter.circle_stroke(
            origin_pos,
            radius,
            Stroke::new(1.2, Color32::from_rgba_unmultiplied(210, 225, 240, 110)),
        );
    }

    // Constant screen-space arm length (~14% of viewport half-height at pivot depth).
    let arm_m = match state.camera.projection {
        havex_render::ProjectionMode::Perspective => {
            let pivot_dist = origin_world.distance_3d(state.camera.eye_world()).max(0.1);
            (pivot_dist * (0.5 * state.camera.fov_y_rad).tan() * 0.14).max(0.1)
        }
        havex_render::ProjectionMode::Orthographic => {
            (state.camera.ortho_half_height() * 0.14).max(0.1)
        }
    };
    let axes = [
        (
            Vec3::new(origin_world.x + arm_m, origin_world.y, origin_world.z),
            Color32::from_rgb(235, 64, 52),
            "X",
        ),
        (
            Vec3::new(origin_world.x, origin_world.y + arm_m, origin_world.z),
            Color32::from_rgb(56, 214, 96),
            "Y",
        ),
        (
            Vec3::new(origin_world.x, origin_world.y, origin_world.z + arm_m),
            Color32::from_rgb(72, 152, 255),
            "Z",
        ),
    ];

    for (tip_world, color, label) in axes {
        let Some((tx, ty)) = state.project_world_to_screen(tip_world, vw, vh) else {
            continue;
        };
        let tip_pos = Pos2::new(rect.min.x + tx, rect.min.y + ty);
        painter.line_segment([origin_pos, tip_pos], Stroke::new(2.4, color));

        let dir = tip_pos - origin_pos;
        let len = dir.length();
        if len > 8.0 {
            let u = dir / len;
            let perp = EguiVec2::new(-u.y, u.x);
            let head_len = 9.0_f32.min(len * 0.35);
            let head_w = 4.0_f32;
            let p1 = tip_pos - u * head_len + perp * head_w;
            let p2 = tip_pos - u * head_len - perp * head_w;
            painter.line_segment([tip_pos, p1], Stroke::new(2.0, color));
            painter.line_segment([tip_pos, p2], Stroke::new(2.0, color));
            painter.text(
                tip_pos + u * 10.0,
                egui::Align2::CENTER_CENTER,
                label,
                theme::font_mono(theme::SIZE_DATA),
                color,
            );
        }
    }

    // Pivot center dot.
    painter.circle_filled(origin_pos, 4.0, Color32::WHITE);
    painter.circle_stroke(origin_pos, 4.0, Stroke::new(1.5, Color32::BLACK));
}

fn draw_zoom_window_overlay(
    ui: &egui::Ui,
    state: &AppState,
    rect: Rect,
    pointer_pos: Option<Pos2>,
) {
    if state.interaction_mode != InteractionMode::ZoomWindow {
        return;
    }
    let Some([sx, sy]) = state.zoom_window_start else {
        return;
    };
    let Some(cur) = pointer_pos else {
        return;
    };
    let p0 = Pos2::new(rect.min.x + sx, rect.min.y + sy);
    let p1 = Pos2::new(
        cur.x.clamp(rect.min.x, rect.max.x),
        cur.y.clamp(rect.min.y, rect.max.y),
    );
    let box_rect = Rect::from_two_pos(p0, p1);
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        box_rect,
        0.0,
        Color32::from_rgba_unmultiplied(64, 196, 255, 42),
    );
    painter.rect_stroke(
        box_rect,
        0.0,
        Stroke::new(1.6, Color32::from_rgb(96, 224, 255)),
        egui::StrokeKind::Middle,
    );
}

fn draw_volume_boundary_box_overlay(
    ui: &egui::Ui,
    state: &AppState,
    rect: Rect,
    pointer_pos: Option<Pos2>,
) {
    let painter = ui.painter_at(rect);
    let accent = Color32::from_rgb(255, 200, 64);

    // 1. Render committed custom drawn boxes for the active Volume/Plan Review tab.
    let active_tab = match state.interaction_mode {
        InteractionMode::DrawVolumeBoundaryBox { tab } => tab,
        _ => state.volume.active_tab,
    };
    let bnd_cfg = state.volume.boundaries_for_tab(active_tab);
    if bnd_cfg.enabled {
        let vw = f64::from(rect.width());
        let vh = f64::from(rect.height());
        let z = state.reference_draw_plane_z();
        for entry in &bnd_cfg.entries {
            let Some(ref poly) = entry.custom_polygon else {
                continue;
            };
            if poly.exterior.len() < 3 {
                continue;
            }
            let mut pts: Vec<Pos2> = Vec::with_capacity(poly.exterior.len() + 1);
            let mut sum_x = 0.0_f32;
            let mut sum_y = 0.0_f32;
            for &p in &poly.exterior {
                let world = havex_geom::Vec3::new(p.x, p.y, z);
                if let Some((sx, sy)) = state.project_world_to_screen(world, vw, vh) {
                    let pt = Pos2::new(rect.min.x + sx, rect.min.y + sy);
                    sum_x += pt.x;
                    sum_y += pt.y;
                    pts.push(pt);
                }
            }
            let n = pts.len();
            if n >= 3 {
                let center = Pos2::new(sum_x / n as f32, sum_y / n as f32);
                if let Some(&first) = pts.first() {
                    pts.push(first);
                }
                painter.add(egui::Shape::line(pts, Stroke::new(2.2, accent)));
                let label = if entry.name.trim().is_empty() {
                    format!("Box #{}", entry.feature_id)
                } else {
                    entry.name.clone()
                };
                let galley = painter.layout_no_wrap(
                    label,
                    theme::font_mono(theme::SIZE_MICRO),
                    Color32::from_rgb(12, 16, 22),
                );
                let pill = Rect::from_center_size(center, galley.size() + egui::vec2(8.0, 4.0));
                painter.rect_filled(pill, 3.0, accent);
                painter.galley(
                    Pos2::new(
                        center.x - galley.size().x * 0.5,
                        center.y - galley.size().y * 0.5,
                    ),
                    galley,
                    Color32::from_rgb(12, 16, 22),
                );
            }
        }
    }

    // 2. Render live banner and drag rectangle while actively drawing a box.
    if !matches!(
        state.interaction_mode,
        InteractionMode::DrawVolumeBoundaryBox { .. }
    ) {
        return;
    }

    let banner = "DRAW BOUNDARY BOX: drag a rectangle in viewport  |  Esc: cancel";
    let pos = Pos2::new(rect.center().x, rect.min.y + 18.0);
    let galley = painter.layout_no_wrap(banner.to_string(), theme::font_ui_medium(13.0), accent);
    let bg_rect = Rect::from_center_size(pos, galley.size() + egui::vec2(16.0, 8.0));
    painter.rect_filled(
        bg_rect,
        4.0,
        Color32::from_rgba_unmultiplied(18, 20, 26, 225),
    );
    painter.rect_stroke(
        bg_rect,
        4.0,
        Stroke::new(1.2, accent),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(pos.x - galley.size().x * 0.5, pos.y - galley.size().y * 0.5),
        galley,
        accent,
    );

    let (Some([sx, sy]), Some(cur)) = (state.draw_box_start, pointer_pos) else {
        return;
    };
    let p0 = Pos2::new(rect.min.x + sx, rect.min.y + sy);
    let p1 = Pos2::new(
        cur.x.clamp(rect.min.x, rect.max.x),
        cur.y.clamp(rect.min.y, rect.max.y),
    );
    let box_rect = Rect::from_two_pos(p0, p1);
    painter.rect_filled(
        box_rect,
        0.0,
        Color32::from_rgba_unmultiplied(255, 200, 64, 38),
    );
    painter.rect_stroke(
        box_rect,
        0.0,
        Stroke::new(1.8, accent),
        egui::StrokeKind::Middle,
    );
}

fn draw_pick_box_overlay(ui: &egui::Ui, state: &AppState, rect: Rect, pointer_pos: Option<Pos2>) {
    let Some(drag) = state.pick_box_drag else {
        return;
    };
    let Some(cur) = pointer_pos else {
        return;
    };
    let p0 = Pos2::new(rect.min.x + drag.start[0], rect.min.y + drag.start[1]);
    let p1 = Pos2::new(
        cur.x.clamp(rect.min.x, rect.max.x),
        cur.y.clamp(rect.min.y, rect.max.y),
    );
    let box_rect = Rect::from_two_pos(p0, p1);
    let (fill, stroke, label) = match drag.mode {
        PickBoxMode::Add => (
            Color32::from_rgba_unmultiplied(0, 235, 210, 38),
            Color32::from_rgb(0, 255, 224),
            "+ Select (Shift)",
        ),
        PickBoxMode::Remove => (
            Color32::from_rgba_unmultiplied(255, 85, 85, 42),
            Color32::from_rgb(255, 110, 110),
            "- Deselect (Ctrl)",
        ),
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(box_rect, 0.0, fill);
    painter.rect_stroke(
        box_rect,
        0.0,
        Stroke::new(1.6, stroke),
        egui::StrokeKind::Middle,
    );
    painter.text(
        Pos2::new(
            box_rect.min.x + 4.0,
            (box_rect.min.y - 4.0).max(rect.min.y + 12.0),
        ),
        egui::Align2::LEFT_BOTTOM,
        label,
        theme::font_ui_medium(theme::SIZE_MICRO),
        stroke,
    );
}

fn draw_viewport_selection_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    if state.element_inspect.selected_dot_cache.is_empty() {
        return;
    }

    // Lines are rendered on the GPU via `VIEWPORT_SELECTION_OVERLAY_ID`; only project cached dots.
    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let highlight = Color32::from_rgb(0, 255, 224);
    let dot_outline = Stroke::new(1.2, Color32::from_rgb(8, 16, 22));

    for &v in &state.element_inspect.selected_dot_cache {
        if let Some((sx, sy)) = state.project_world_to_screen(v, vw, vh) {
            let p = Pos2::new(rect.min.x + sx, rect.min.y + sy);
            painter.circle_filled(p, 3.8, highlight);
            painter.circle_stroke(p, 3.8, dot_outline);
        }
    }
}

/// Format an `f64` coordinate with thousands separators and 2 decimals (e.g. `421,321.37`).
fn format_coord_grouped(val: f64) -> String {
    if !val.is_finite() {
        return "-".to_string();
    }
    let neg = val < 0.0;
    let formatted = format!("{:.2}", val.abs());
    let (int_part, frac_part) = formatted.split_once('.').unwrap_or((&formatted, "00"));
    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3 + 5);
    if neg {
        grouped.push('-');
    }
    let len = int_part.len();
    for (i, ch) in int_part.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    grouped.push('.');
    grouped.push_str(frac_part);
    grouped
}

fn draw_hover_element_tooltip(
    ui: &egui::Ui,
    state: &AppState,
    rect: Rect,
    pointer_pos: Option<Pos2>,
    is_pointer_dragging: bool,
) {
    if is_pointer_dragging {
        return;
    }
    let Some(pos) = pointer_pos.filter(|p| rect.contains(*p)) else {
        return;
    };
    let Some(ref info) = state.element_inspect.hover_element else {
        return;
    };

    let painter = ui.painter_at(rect);
    let header_font = theme::font_ui_medium(theme::SIZE_MICRO);
    let body_font = theme::font_mono(theme::SIZE_MICRO);
    let label_color = theme::TEXT_SECONDARY;
    let value_color = theme::TEXT_PRIMARY;
    let header_text_color = Color32::WHITE;
    let header_bg = theme::TOOLTIP_HEADER_BG;
    let body_bg = theme::TOOLTIP_BODY_BG;
    let border = Stroke::new(1.0, theme::TOOLTIP_BORDER);

    let rows: [(&str, String); 6] = [
        ("Design file:", info.file_group.clone()),
        ("Layer name:", info.layer_name.clone()),
        ("Element ID:", info.element_id.to_string()),
        ("X :", format_coord_grouped(info.hit_point.x)),
        ("Y :", format_coord_grouped(info.hit_point.y)),
        ("Z :", format_coord_grouped(info.hit_point.z)),
    ];

    let header_galley = painter.layout_no_wrap(
        info.kind.label().to_string(),
        header_font,
        header_text_color,
    );
    let mut label_galleys = Vec::with_capacity(rows.len());
    let mut value_galleys = Vec::with_capacity(rows.len());
    let mut max_label_w = 0.0_f32;
    let mut max_value_w = 0.0_f32;
    let mut row_h = 11.0_f32;
    let row_count = rows.len();
    for (lbl, val) in rows {
        let lg = painter.layout_no_wrap(lbl.to_string(), body_font.clone(), label_color);
        let vg = painter.layout_no_wrap(val, body_font.clone(), value_color);
        max_label_w = max_label_w.max(lg.size().x);
        max_value_w = max_value_w.max(vg.size().x);
        row_h = row_h.max(lg.size().y).max(vg.size().y);
        label_galleys.push(lg);
        value_galleys.push(vg);
    }

    let pad_x = 5.0_f32;
    let pad_y = 2.0_f32;
    let col_gap = 6.0_f32;
    // Trim 1.5px of font line-height leading so rows sit tightly together without overlap.
    let row_step = (row_h - 1.5).max(11.0);
    let header_h = header_galley.size().y + 3.0;
    let body_h = (row_count as f32) * row_step + pad_y * 2.0 + 1.0;
    let box_w = (max_label_w + col_gap + max_value_w + pad_x * 2.0)
        .max(header_galley.size().x + pad_x * 2.0)
        .max(136.0);
    let box_h = header_h + body_h;

    // Position slightly below-right of cursor, flipping/clamping inside viewport rect.
    let mut x = pos.x + 12.0;
    let mut y = pos.y + 14.0;
    if x + box_w > rect.max.x - 6.0 {
        x = (pos.x - box_w - 10.0).max(rect.min.x + 6.0);
    }
    if y + box_h > rect.max.y - 6.0 {
        y = (pos.y - box_h - 10.0).max(rect.min.y + 6.0);
    }

    let card_rect = Rect::from_min_size(Pos2::new(x, y), EguiVec2::new(box_w, box_h));
    let header_rect = Rect::from_min_size(card_rect.min, EguiVec2::new(box_w, header_h));

    // Subtle drop shadow
    painter.rect_filled(
        card_rect.translate(EguiVec2::new(2.0, 2.0)),
        2.0,
        Color32::from_black_alpha(75),
    );
    painter.rect_filled(card_rect, 2.0, body_bg);
    painter.rect_filled(header_rect, 0.0, header_bg);
    painter.rect_stroke(card_rect, 2.0, border, egui::StrokeKind::Outside);

    painter.galley(
        Pos2::new(
            header_rect.min.x + pad_x,
            header_rect.center().y - header_galley.size().y * 0.5,
        ),
        header_galley,
        header_text_color,
    );

    let mut cur_y = header_rect.max.y + pad_y;
    let val_x = card_rect.min.x + pad_x + max_label_w + col_gap;
    for (lg, vg) in label_galleys.into_iter().zip(value_galleys) {
        painter.galley(Pos2::new(card_rect.min.x + pad_x, cur_y), lg, label_color);
        painter.galley(Pos2::new(val_x, cur_y), vg, value_color);
        cur_y += row_step;
    }
}

/// Returns `true` when the active interaction mode uses the CAD Pickbox cursor instead of the
/// default OS pointer.
#[inline]
pub fn is_pickbox_cursor_mode(mode: &InteractionMode) -> bool {
    !matches!(mode, InteractionMode::Navigate)
}

fn draw_pickbox_cursor(
    ui: &egui::Ui,
    state: &AppState,
    rect: Rect,
    pointer_pos: Option<Pos2>,
    is_pointer_dragging: bool,
) {
    if !is_pickbox_cursor_mode(&state.interaction_mode) || is_pointer_dragging {
        return;
    }
    let Some(pos) = pointer_pos.filter(|p| rect.contains(*p)) else {
        return;
    };

    ui.ctx().set_cursor_icon(egui::CursorIcon::None);

    let painter = ui.painter_at(rect);
    let pick_rect = Rect::from_center_size(pos, EguiVec2::splat(12.0));
    painter.rect_stroke(
        pick_rect,
        0.0,
        Stroke::new(3.0, Color32::from_black_alpha(190)),
        egui::StrokeKind::Middle,
    );
    painter.rect_stroke(
        pick_rect,
        0.0,
        Stroke::new(1.5, Color32::from_rgb(245, 250, 255)),
        egui::StrokeKind::Middle,
    );
    painter.circle_filled(pos, 1.3, Color32::from_rgb(0, 255, 224));
}

fn draw_edit_points_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    if state.interaction_mode != InteractionMode::EditPoints {
        return;
    }
    let Some(active_id) = state.edit.active_layer_id.as_deref() else {
        return;
    };
    let Some((kind, eid)) = state.edit.edit_points.active_entity else {
        return;
    };
    let Some(raw) = state
        .boundaries
        .iter()
        .find(|b| b.id == active_id)
        .and_then(|b| b.raw_data.as_ref())
    else {
        return;
    };
    let Some((_, snap)) = EntitySnapshot::capture_from_raw(raw, kind, eid) else {
        return;
    };
    let aspect = (f64::from(rect.width()) / f64::from(rect.height()).max(1.0)).max(1e-4);
    let Ok(vp) = state.camera.view_proj_reverse_z_f64(aspect) else {
        return;
    };
    let painter = ui.painter().with_clip_rect(rect);

    let vertices: Vec<Vec3> = match snap {
        EntitySnapshot::Point { position, .. } => vec![position],
        EntitySnapshot::Polyline { polyline, .. } => polyline.vertices,
        EntitySnapshot::Text { .. } => Vec::new(),
    };

    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    for (vi, &v) in vertices.iter().enumerate() {
        let Some((sx, sy)) = crate::state::project_world_to_screen(&state.camera, vp, v, vw, vh)
        else {
            continue;
        };
        let sp = Pos2::new(rect.min.x + sx as f32, rect.min.y + sy as f32);
        let is_selected = state.edit.edit_points.selected_vertex == Some(vi);
        let half = if is_selected { 5.0 } else { 3.5 };
        let handle_rect = Rect::from_center_size(sp, EguiVec2::splat(half * 2.0));
        let fill = if is_selected {
            Color32::from_rgb(255, 110, 40)
        } else {
            Color32::from_rgb(255, 225, 65)
        };
        painter.rect_filled(handle_rect, 1.0, fill);
        painter.rect_stroke(
            handle_rect,
            1.0,
            Stroke::new(1.2, Color32::from_rgb(20, 22, 26)),
            egui::StrokeKind::Outside,
        );
    }
}

fn draw_edit_tool_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    if state.interaction_mode != InteractionMode::EditTool
        || state.edit.tool_workflow.phase != EditToolPhase::PickPoints
    {
        return;
    }
    let picked = &state.edit.tool_workflow.picked_points;
    let hover = state
        .analyse
        .hover_preview
        .as_ref()
        .and_then(|h| h.primary.as_ref())
        .map(|p| p.position);
    if picked.is_empty() && hover.is_none() {
        return;
    }

    let aspect = (f64::from(rect.width()) / f64::from(rect.height()).max(1.0)).max(1e-4);
    let Ok(vp) = state.camera.view_proj_reverse_z_f64(aspect) else {
        return;
    };
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let painter = ui.painter().with_clip_rect(rect);

    let project = |w: havex_geom::Vec3| -> Option<Pos2> {
        let (sx, sy) = crate::state::project_world_to_screen(&state.camera, vp, w, vw, vh)?;
        Some(Pos2::new(rect.min.x + sx as f32, rect.min.y + sy as f32))
    };

    let screen_pts: Vec<Pos2> = picked.iter().filter_map(|&p| project(p)).collect();
    let line_stroke = Stroke::new(1.8, Color32::from_rgb(80, 220, 255));
    let preview_stroke = Stroke::new(1.3, Color32::from_rgba_unmultiplied(80, 220, 255, 175));

    if screen_pts.len() >= 2 {
        for pair in screen_pts.windows(2) {
            painter.line_segment([pair[0], pair[1]], line_stroke);
        }
    }
    if let (Some(&last_sp), Some(hover_w)) = (screen_pts.last(), hover) {
        if let Some(hover_sp) = project(hover_w) {
            if matches!(
                state.edit.active_tool,
                EditTool::Move
                    | EditTool::CopyDuplicate
                    | EditTool::Rotate
                    | EditTool::Continue
                    | EditTool::BreakBetweenPoints
            ) {
                painter.line_segment([last_sp, hover_sp], preview_stroke);
            }
        }
    }
    for sp in &screen_pts {
        painter.circle_filled(*sp, 4.0, Color32::from_rgb(255, 210, 60));
        painter.circle_stroke(*sp, 4.0, Stroke::new(1.2, Color32::from_rgb(20, 22, 26)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_viewport(
        ctx: &egui::Context,
        state: &mut AppState,
        time: f64,
        events: Vec<egui::Event>,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, EguiVec2::new(800.0, 600.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = show_viewport3d(ui, state, None);
            });
        });
        out.textures_delta.clear();
    }

    fn pick_boundary_mode() -> InteractionMode {
        InteractionMode::PickVolumeBoundary {
            tab: crate::state::VolumeCalcTab::CutFill,
            selected: Vec::new(),
        }
    }

    #[test]
    fn primary_drag_pans_in_pick_boundary_mode() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.interaction_mode = pick_boundary_mode();
        let initial_target = state.camera.target_world();

        // Warm-up frame so viewport widget exists.
        step_viewport(&ctx, &mut state, 0.0, vec![]);
        // Press primary at (200, 200), then drag beyond click threshold.
        step_viewport(
            &ctx,
            &mut state,
            0.05,
            vec![
                egui::Event::PointerMoved(Pos2::new(200.0, 200.0)),
                egui::Event::PointerButton {
                    pos: Pos2::new(200.0, 200.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        step_viewport(
            &ctx,
            &mut state,
            0.10,
            vec![egui::Event::PointerMoved(Pos2::new(260.0, 240.0))],
        );
        step_viewport(
            &ctx,
            &mut state,
            0.15,
            vec![egui::Event::PointerButton {
                pos: Pos2::new(260.0, 240.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );

        let moved = state.camera.target_world().distance_3d(initial_target);
        assert!(
            moved > 1e-3,
            "expected camera target to pan during primary drag in PickBoundary mode, moved={moved}"
        );
    }

    #[test]
    fn quick_click_with_tiny_jitter_does_not_pan_in_pick_boundary_mode() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.interaction_mode = pick_boundary_mode();
        let initial_target = state.camera.target_world();

        step_viewport(&ctx, &mut state, 0.0, vec![]);
        step_viewport(
            &ctx,
            &mut state,
            0.05,
            vec![
                egui::Event::PointerMoved(Pos2::new(200.0, 200.0)),
                egui::Event::PointerButton {
                    pos: Pos2::new(200.0, 200.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        step_viewport(
            &ctx,
            &mut state,
            0.08,
            vec![
                egui::Event::PointerMoved(Pos2::new(201.0, 201.0)),
                egui::Event::PointerButton {
                    pos: Pos2::new(201.0, 201.0),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );

        let moved = state.camera.target_world().distance_3d(initial_target);
        assert!(
            moved < 1e-9,
            "expected no pan on quick click in PickBoundary mode, moved={moved}"
        );
    }

    #[test]
    fn primary_drag_does_not_pan_in_zoom_window_mode() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.interaction_mode = InteractionMode::ZoomWindow;
        let initial_target = state.camera.target_world();

        step_viewport(&ctx, &mut state, 0.0, vec![]);
        step_viewport(
            &ctx,
            &mut state,
            0.05,
            vec![
                egui::Event::PointerMoved(Pos2::new(200.0, 200.0)),
                egui::Event::PointerButton {
                    pos: Pos2::new(200.0, 200.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        step_viewport(
            &ctx,
            &mut state,
            0.10,
            vec![egui::Event::PointerMoved(Pos2::new(300.0, 280.0))],
        );

        let moved = state.camera.target_world().distance_3d(initial_target);
        assert!(
            moved < 1e-9,
            "expected no pan during ZoomWindow drag, moved={moved}"
        );
    }

    #[test]
    fn primary_drag_draws_volume_boundary_box_without_panning() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.set_top_view_north_up();
        state.begin_draw_volume_boundary_box(crate::state::VolumeCalcTab::PlanReview);
        let initial_target = state.camera.target_world();

        step_viewport(&ctx, &mut state, 0.0, vec![]);
        step_viewport(
            &ctx,
            &mut state,
            0.05,
            vec![
                egui::Event::PointerMoved(Pos2::new(200.0, 180.0)),
                egui::Event::PointerButton {
                    pos: Pos2::new(200.0, 180.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        step_viewport(
            &ctx,
            &mut state,
            0.10,
            vec![egui::Event::PointerMoved(Pos2::new(420.0, 360.0))],
        );
        step_viewport(
            &ctx,
            &mut state,
            0.15,
            vec![egui::Event::PointerButton {
                pos: Pos2::new(420.0, 360.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );

        let moved = state.camera.target_world().distance_3d(initial_target);
        assert!(
            moved < 1e-9,
            "expected no pan during DrawVolumeBoundaryBox drag, moved={moved}"
        );
        assert_eq!(state.interaction_mode, InteractionMode::Navigate);
        let cfg = state
            .volume
            .boundaries_for_tab(crate::state::VolumeCalcTab::PlanReview);
        assert!(cfg.enabled);
        assert_eq!(cfg.entries.len(), 1);
        assert_eq!(cfg.entries[0].name, "Box #1");
        let Some(poly) = cfg.entries[0].custom_polygon.as_ref() else {
            panic!("custom_polygon should be populated");
        };
        assert_eq!(poly.exterior.len(), 4);
        assert!(poly.area_2d() > 1.0);
    }

    #[test]
    fn format_coord_grouped_formats_utm_coordinates() {
        assert_eq!(format_coord_grouped(421_321.37), "421,321.37");
        assert_eq!(format_coord_grouped(9_690_880.89), "9,690,880.89");
        assert_eq!(format_coord_grouped(15.17), "15.17");
        assert_eq!(format_coord_grouped(-1_234.5), "-1,234.50");
        assert_eq!(format_coord_grouped(f64::NAN), "-");
    }

    #[test]
    fn pickbox_cursor_active_in_selection_modes_and_default_in_navigate() {
        assert!(!is_pickbox_cursor_mode(&InteractionMode::Navigate));
        assert!(is_pickbox_cursor_mode(&pick_boundary_mode()));
        assert!(is_pickbox_cursor_mode(
            &InteractionMode::PickSurfaceCropBoundary {
                selected: Vec::new()
            }
        ));
        assert!(is_pickbox_cursor_mode(
            &InteractionMode::InspectElementDetails
        ));
        assert!(is_pickbox_cursor_mode(
            &InteractionMode::InspectElementStatistics
        ));
        assert!(is_pickbox_cursor_mode(&InteractionMode::Measure3D));
        assert!(is_pickbox_cursor_mode(&InteractionMode::DrawSectionLine));
    }

    #[test]
    fn hover_tooltip_and_normal_selection_click_shift_ctrl_box_utm() {
        use crate::state::InspectedElementKind;
        use havex_geom::{Polyline3D, StringSet};
        use havex_io::{EntityIdTable, RawImportData};

        let mut state = AppState::new();
        let e0 = 421_300.0_f64;
        let n0 = 9_690_880.0_f64;
        let z0 = 15.17_f64;

        let line1 = Polyline3D {
            layer: "251119_P08_COMB".to_string(),
            string_id: None,
            closed: false,
            vertices: vec![Vec3::new(e0, n0, z0), Vec3::new(e0 + 40.0, n0, z0)],
        };
        let poly2 = Polyline3D {
            layer: "251119_P08_COMB".to_string(),
            string_id: None,
            closed: true,
            vertices: vec![
                Vec3::new(e0, n0 + 30.0, z0),
                Vec3::new(e0 + 40.0, n0 + 30.0, z0),
                Vec3::new(e0 + 40.0, n0 + 60.0, z0),
                Vec3::new(e0, n0 + 60.0, z0),
            ],
        };

        let raw = RawImportData {
            strings: StringSet {
                polylines: vec![line1, poly2],
            },
            entity_ids: EntityIdTable {
                point_ids: Vec::new(),
                polyline_ids: vec![168_340, 168_341],
                text_ids: Vec::new(),
                mesh_triangle_ids: Vec::new(),
                next_entity_id: 168_342,
            },
            ..Default::default()
        };

        let layer = crate::state::BoundaryLayerState {
            id: "cad_1".to_string(),
            name: "251119_P08_COMB".to_string(),
            source_path: None,
            file_group_name: Some("251119_p814_combine".to_string()),
            features: Vec::new(),
            raw_data: Some(raw),
            cold_source: None,
            hvxgrp_cold_source: None,
            estimated_ram_bytes: 0,
            last_access_tick: 0,
            bounds_aabb: Some(havex_geom::Aabb3::new(
                Vec3::new(e0, n0, z0),
                Vec3::new(e0 + 40.0, n0 + 60.0, z0),
            )),
            built_surface_id: None,
            visible: true,
            display_visible: true,
            color: [1.0, 1.0, 1.0, 1.0],
            line_width_px: 1.5,
            linetype: havex_io::LineTypePattern::default(),
            use_entity_styles: false,
            elevation_z: z0,
            show_texts: true,
            show_annotations: true,
            texts: Vec::new(),
            audit_recipe: None,
            source_origin: None,
            source_status: havex_domain::ExternalLinkStatus::Available,
        };
        state.boundaries.push(layer);
        state.project_origin = Some([e0 + 20.0, n0 + 30.0, z0]);
        state.camera.project_origin = [e0 + 20.0, n0 + 30.0, z0];
        state.set_top_view_north_up();
        assert!(state.fit_camera_to_visible(800.0 / 600.0).is_ok());

        let vw = 800.0;
        let vh = 600.0;
        let line_mid = Vec3::new(e0 + 20.0, n0, z0);
        let poly_edge = Vec3::new(e0 + 20.0, n0 + 30.0, z0);
        let Some((lx, ly)) = state.project_world_to_screen(line_mid, vw, vh) else {
            panic!("line midpoint should project to screen");
        };
        let Some((px, py)) = state.project_world_to_screen(poly_edge, vw, vh) else {
            panic!("polygon edge should project to screen");
        };

        // 1. Hover on line edge populates MineScape-style tooltip info in f64 UTM.
        assert!(state
            .update_hover_element_at_screen(f64::from(lx), f64::from(ly), vw, vh)
            .is_ok());
        let Some(hover) = state.element_inspect.hover_element.as_ref() else {
            panic!("hover element should be detected");
        };
        assert_eq!(hover.kind, InspectedElementKind::Line);
        assert_eq!(hover.file_group, "251119_p814_combine");
        assert_eq!(hover.layer_name, "251119_P08_COMB");
        assert_eq!(hover.element_id, 168_340);
        assert!((hover.hit_point.x - line_mid.x).abs() < 1e-2);
        assert!((hover.hit_point.y - line_mid.y).abs() < 1e-2);
        assert!((hover.hit_point.z - z0).abs() < 1e-6);

        // Moving pointer to empty corner clears hover tooltip.
        assert!(state
            .update_hover_element_at_screen(5.0, 5.0, vw, vh)
            .is_ok());
        assert!(state.element_inspect.hover_element.is_none());

        // 2. Single click selects line1; Shift+click adds poly2; Ctrl+click deselects line1.
        assert_eq!(
            state
                .select_element_at_screen(f64::from(lx), f64::from(ly), vw, vh, false, false)
                .ok(),
            Some(1)
        );
        assert_eq!(
            state.element_inspect.selected_elements[0].element_id,
            168_340
        );

        assert_eq!(
            state
                .select_element_at_screen(f64::from(px), f64::from(py), vw, vh, true, false)
                .ok(),
            Some(2)
        );

        assert_eq!(
            state
                .select_element_at_screen(f64::from(lx), f64::from(ly), vw, vh, false, true)
                .ok(),
            Some(1)
        );
        assert_eq!(
            state.element_inspect.selected_elements[0].element_id,
            168_341
        );

        // Resolving selected polygon returns all 4 vertices and closed=true for dot/highlight overlay.
        let Some((verts, closed)) =
            state.resolve_selected_element_vertices(&state.element_inspect.selected_elements[0])
        else {
            panic!("selected polygon vertices should resolve");
        };
        assert_eq!(verts.len(), 4);
        assert!(closed);

        // Clicking empty space clears selection.
        assert_eq!(
            state
                .select_element_at_screen(5.0, 5.0, vw, vh, false, false)
                .ok(),
            Some(0)
        );

        // 3. Marquee box Shift+Drag adds both elements; Ctrl+Drag removes line1.
        let added = state
            .apply_normal_select_box_screen_f64(0.0, 0.0, vw, vh, vw, vh, PickBoxMode::Add)
            .ok();
        assert_eq!(added, Some(2));
        assert_eq!(state.element_inspect.selected_elements.len(), 2);

        let removed = state
            .apply_normal_select_box_screen_f64(
                f64::from(lx) - 10.0,
                f64::from(ly) - 10.0,
                f64::from(lx) + 10.0,
                f64::from(ly) + 10.0,
                vw,
                vh,
                PickBoxMode::Remove,
            )
            .ok();
        assert_eq!(removed, Some(1));
        assert_eq!(state.element_inspect.selected_elements.len(), 1);
        assert_eq!(
            state.element_inspect.selected_elements[0].element_id,
            168_341
        );
    }

    #[test]
    fn navigate_shift_drag_draws_selection_box_without_panning() {
        let ctx = egui::Context::default();
        let mut state = AppState::new();
        state.interaction_mode = InteractionMode::Navigate;
        let initial_target = state.camera.target_world();

        let step_with_mods = |state: &mut AppState,
                              time: f64,
                              modifiers: egui::Modifiers,
                              events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, EguiVec2::new(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.ctx().input_mut(|i| i.modifiers = modifiers);
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = show_viewport3d(ui, state, None);
                });
            });
            out.textures_delta.clear();
        };

        step_with_mods(&mut state, 0.0, egui::Modifiers::NONE, vec![]);
        step_with_mods(
            &mut state,
            0.05,
            egui::Modifiers::SHIFT,
            vec![
                egui::Event::PointerMoved(Pos2::new(200.0, 200.0)),
                egui::Event::PointerButton {
                    pos: Pos2::new(200.0, 200.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::SHIFT,
                },
            ],
        );
        step_with_mods(
            &mut state,
            0.10,
            egui::Modifiers::SHIFT,
            vec![egui::Event::PointerMoved(Pos2::new(340.0, 320.0))],
        );

        let moved = state.camera.target_world().distance_3d(initial_target);
        assert!(
            moved < 1e-9,
            "expected no pan during Shift+Drag marquee select in Navigate mode, moved={moved}"
        );
        assert!(state.pick_box_drag.is_some());
    }

    #[test]
    fn hover_tooltip_requires_one_second_stationary_cursor() {
        let mut state = AppState::new();
        // Initial pointer position starts the 1.0s dwell timer.
        assert_eq!(state.advance_hover_dwell(120.0, 240.0, 10.0), Some(1.0));
        // Still stationary at +0.6s -> 0.4s remaining.
        let Some(rem) = state.advance_hover_dwell(120.2, 240.1, 10.6) else {
            panic!("expected dwell wait before 1.0s");
        };
        assert!((rem - 0.4).abs() < 1e-6);
        // Stationary at +1.0s -> ready (None).
        assert_eq!(state.advance_hover_dwell(120.0, 240.0, 11.0), None);
        // Moving cursor resets timer immediately.
        assert_eq!(state.advance_hover_dwell(130.0, 240.0, 11.2), Some(1.0));
        assert!(state.element_inspect.hover_element.is_none());
    }
}
