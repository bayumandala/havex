use crate::state::{
    AppState, DraftingConstraintField, EditPointsSubMode, EditTool, EditToolPhase,
    EmbayedRepairMode, EntitySnapshot, InteractionMode, PickBoxDrag, PickBoxMode,
    SegmentRotatePhase, SetBoundaryApplyMode, SnapQueryMode, SnapSourceKind,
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

/// Render an inactive (side-by-side split) CAD viewport using its offscreen texture.
/// Returns `(output, activated)` where `activated` is `true` if the user clicked, dragged,
/// or scrolled inside this viewport to switch focus to it.
pub fn show_inactive_viewport3d(
    ui: &mut egui::Ui,
    state: &AppState,
    title: &str,
    texture_id: Option<TextureId>,
) -> (ViewportFrameOutput, bool) {
    let available = ui.available_size();
    let logical_w = available.x.max(1.0);
    let logical_h = available.y.max(1.0);
    let ppp = ui.ctx().pixels_per_point();
    let physical_width = ((logical_w * ppp).round() as u32).max(1);
    let physical_height = ((logical_h * ppp).round() as u32).max(1);

    let (rect, response) =
        ui.allocate_exact_size(EguiVec2::new(logical_w, logical_h), Sense::click_and_drag());

    if let Some(tex_id) = texture_id {
        let uv = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0));
        ui.painter().image(tex_id, rect, uv, Color32::WHITE);
    } else {
        let [r, g, b] = state.project_settings.viewport_background.srgb_u8();
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(r, g, b));
    }

    // Subtle top-left badge identifying this inactive split viewport.
    let badge_text = format!("{title} · Click to activate");
    let galley = ui.painter().layout_no_wrap(
        badge_text,
        theme::font_ui(theme::SIZE_MICRO),
        Color32::from_rgb(220, 228, 240),
    );
    let badge_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
        galley.size() + EguiVec2::new(12.0, 6.0),
    );
    ui.painter()
        .rect_filled(badge_rect, 4.0, Color32::from_black_alpha(160));
    ui.painter().galley(
        badge_rect.min + EguiVec2::new(6.0, 3.0),
        galley,
        Color32::WHITE,
    );

    let scrolled = response.hovered() && ui.input(|i| i.smooth_scroll_delta.y.abs() > 0.01);
    let activated = response.clicked()
        || response.secondary_clicked()
        || response.middle_clicked()
        || response.drag_started()
        || scrolled;

    (
        ViewportFrameOutput {
            physical_width,
            physical_height,
            aspect: f64::from(logical_w) / f64::from(logical_h),
        },
        activated,
    )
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
    let foreign_edit_owner = state.active_edit_foreign_viewport_title();
    let edit_allowed_here = foreign_edit_owner.is_none();
    if let Some(ref owner) = foreign_edit_owner {
        let banner = format!("Edit session active in {owner} — switch to {owner} to edit");
        let galley = ui.painter().layout_no_wrap(
            banner,
            theme::font_ui(theme::SIZE_MICRO),
            Color32::from_rgb(255, 224, 150),
        );
        let pill_size = galley.size() + EguiVec2::new(16.0, 8.0);
        let pill_rect =
            Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 18.0), pill_size);
        ui.painter().rect_filled(
            pill_rect,
            4.0,
            Color32::from_rgba_unmultiplied(46, 36, 16, 220),
        );
        ui.painter().rect_stroke(
            pill_rect,
            4.0,
            Stroke::new(1.0, Color32::from_rgb(232, 168, 72)),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(
            pill_rect.min + EguiVec2::new(8.0, 4.0),
            galley,
            Color32::WHITE,
        );
    }

    let delta = response.drag_delta();
    let is_navigate = state.interaction_mode == InteractionMode::Navigate || !edit_allowed_here;
    let is_pick_mode = matches!(
        state.interaction_mode,
        InteractionMode::PickVolumeBoundary { .. }
            | InteractionMode::PickSurfaceCropBoundary { .. }
            | InteractionMode::PickContourDomain { .. }
    );
    let is_draw_box_mode = matches!(
        state.interaction_mode,
        InteractionMode::DrawVolumeBoundaryBox { .. }
    );
    let is_edit_points_mode =
        edit_allowed_here && state.interaction_mode == InteractionMode::EditPoints;
    let is_edit_tool_mode =
        edit_allowed_here && state.interaction_mode == InteractionMode::EditTool;
    let is_draw_mode = edit_allowed_here && state.interaction_mode == InteractionMode::Draw;
    let is_points_tool_mode = is_edit_tool_mode && state.edit.active_tool.is_points_tool();
    let is_segments_tool_mode = is_edit_tool_mode && state.edit.active_tool.is_segments_tool();
    let is_polygons_tool_mode = is_edit_tool_mode && state.edit.active_tool.is_polygons_tool();
    let is_utilities_tool_mode = is_edit_tool_mode && state.edit.active_tool.is_utilities_tool();
    let is_utilities_select_mode = is_utilities_tool_mode
        && (matches!(
            state.edit.active_tool,
            EditTool::UtilitiesRepairDuplicates
                | EditTool::UtilitiesRepairSpikes
                | EditTool::UtilitiesSmoothString
                | EditTool::UtilitiesSmoothApproximation
                | EditTool::UtilitiesSmoothBezier
                | EditTool::UtilitiesClipSelectionSet
        ) || (state.edit.active_tool == EditTool::UtilitiesRepairEmbayed
            && state.edit.utilities_tool.embayed_mode == EmbayedRepairMode::Automatic)
            || (matches!(
                state.edit.active_tool,
                EditTool::UtilitiesSetToBoundary
                    | EditTool::UtilitiesTrimToBoundary
                    | EditTool::UtilitiesExtendToBoundary
            ) && state.edit.utilities_tool.set_boundary_mode == SetBoundaryApplyMode::All
                && state.edit.utilities_tool.set_boundary_ref.is_some()));
    let is_points_placing = is_points_tool_mode && state.edit.points_tool.is_placing_point();
    let is_segments_placing = is_segments_tool_mode
        && state
            .edit
            .segments_tool
            .is_placing_point(state.edit.active_tool);
    let is_segments_path_tracking =
        is_segments_tool_mode && state.edit.segments_tool.is_grade_path_tracking();
    let is_points_path_tracking = is_points_tool_mode && state.edit.points_tool.is_path_tracking();
    let is_points_reorder_tracking =
        is_points_tool_mode && state.edit.points_tool.is_reorder_tracking();
    let is_points_select_mode =
        is_points_tool_mode && state.edit.active_tool == EditTool::PointsFilter;
    let is_edit_tool_select = is_edit_tool_mode
        && !is_points_tool_mode
        && !is_segments_tool_mode
        && !is_polygons_tool_mode
        && !is_utilities_tool_mode
        && state.edit.tool_workflow.phase == EditToolPhase::SelectElements;
    let is_edit_tool_pick = is_edit_tool_mode
        && !is_points_tool_mode
        && !is_segments_tool_mode
        && !is_polygons_tool_mode
        && !is_utilities_tool_mode
        && state.edit.tool_workflow.phase == EditToolPhase::PickPoints;
    let (mod_shift, mod_ctrl) =
        ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
    let is_pick_box_mode = is_pick_mode
        || is_navigate
        || is_edit_tool_select
        || is_points_select_mode
        || is_utilities_select_mode;
    let is_pick_box_gesture =
        is_pick_box_mode && (mod_shift || mod_ctrl || state.pick_box_drag.is_some());
    let is_selection_tool_mode = matches!(
        state.interaction_mode,
        InteractionMode::LassoSelect
            | InteractionMode::PolygonFence
            | InteractionMode::PolygonElementFence
            | InteractionMode::PickVisible
            | InteractionMode::PickHideLayer
            | InteractionMode::PickRemoveLayer
            | InteractionMode::PickFilterElement
    );
    let can_primary_pan = !is_pick_box_gesture
        && !is_selection_tool_mode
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
            if let Some(pointer_pos) = response.hover_pos().filter(|p| rect.contains(*p)) {
                let sx = f64::from(pointer_pos.x - rect.min.x);
                let sy = f64::from(pointer_pos.y - rect.min.y);
                let vw = f64::from(rect.width());
                let vh = f64::from(rect.height());
                let anchor_world =
                    if state.camera.projection == havex_render::ProjectionMode::Perspective {
                        state
                            .pick_screen_f64(sx, sy, vw, vh)
                            .ok()
                            .flatten()
                            .map(|hit| hit.point)
                    } else {
                        None
                    };
                state
                    .camera
                    .zoom_at_screen(factor, sx, sy, vw, vh, anchor_world);
            } else {
                state.camera.zoom(factor);
            }
        }
    }

    // 2b. Global Drafting Constraints (`Ctrl+D`, `Ctrl+A`, `Ctrl+F`) & `Q` switch-segment hotkey.
    // Strictly guarded by `!egui_wants_keyboard_input()` so `Ctrl+A` never conflicts with text select-all.
    if !ui.ctx().egui_wants_keyboard_input() {
        if state.is_point_placement_active() {
            let (ctrl_d, ctrl_a, ctrl_f) = ui.input_mut(|i| {
                let d = i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::D,
                ));
                let a = if d {
                    false
                } else {
                    i.consume_shortcut(&egui::KeyboardShortcut::new(
                        egui::Modifiers::COMMAND,
                        egui::Key::A,
                    ))
                };
                let f = if d || a {
                    false
                } else {
                    i.consume_shortcut(&egui::KeyboardShortcut::new(
                        egui::Modifiers::COMMAND,
                        egui::Key::F,
                    ))
                };
                (d, a, f)
            });
            if ctrl_d {
                state.trigger_drafting_constraint_shortcut(DraftingConstraintField::Distance2D);
            } else if ctrl_a {
                state.trigger_drafting_constraint_shortcut(DraftingConstraintField::AzimuthDeg);
            } else if ctrl_f {
                state.trigger_drafting_constraint_shortcut(DraftingConstraintField::ElevationZ);
            }
        }

        if matches!(
            state.edit.active_tool,
            EditTool::PointsInsert | EditTool::PointsInsertAll
        ) && ui.input_mut(|i| {
            i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Q)
        }) {
            state.points_insert_switch_segment();
        }
    }

    // 2c. Viewport hotkeys:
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
    if !is_analyse_mode
        && !is_edit_points_mode
        && !is_edit_tool_pick
        && !is_points_placing
        && !is_draw_mode
    {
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

                    if is_analyse_mode
                        || is_edit_points_mode
                        || is_edit_tool_pick
                        || is_points_placing
                        || is_segments_placing
                        || is_draw_mode
                    {
                        if let Err(err) =
                            state.update_analyse_hover_preview(sx, sy, vw, vh, hit.as_ref())
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }

                    if is_draw_mode {
                        if let Some(pos) = state
                            .analyse
                            .hover_preview
                            .as_ref()
                            .and_then(|p| p.primary.as_ref())
                            .map(|p| p.position)
                            .or_else(|| hit.as_ref().map(|h| h.point))
                        {
                            state.update_draw_hover(pos);
                        }
                    }

                    if is_edit_tool_pick {
                        state.edit.tool_workflow.live_hover_point = state
                            .analyse
                            .hover_preview
                            .as_ref()
                            .and_then(|p| p.primary.as_ref())
                            .map(|p| p.position)
                            .or_else(|| hit.as_ref().map(|h| h.point));
                    }

                    if is_points_placing || is_points_path_tracking || is_points_reorder_tracking {
                        if let Err(err) = state.points_tool_update_hover_screen_f64(sx, sy, vw, vh)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }

                    if is_segments_placing || is_segments_path_tracking {
                        if let Err(err) =
                            state.segments_tool_update_hover_screen_f64(sx, sy, vw, vh)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }

                    // Bare `S` (force Vertex) / `E` (force Segment) hotkeys during Analyse, E3 Edit Tool, P2 Points, & S2 Segments pick modes.
                    // Strictly requires no modifiers so `Ctrl+S` Save Project keeps working.
                    if (is_analyse_mode
                        || is_edit_tool_pick
                        || is_points_placing
                        || is_segments_placing)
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
                            let res = if is_points_placing {
                                state
                                    .points_tool_click_screen_f64(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceVertex,
                                    )
                                    .map(|_| ())
                            } else if is_segments_placing {
                                state
                                    .segments_tool_click_screen_f64(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceVertex,
                                    )
                                    .map(|_| ())
                            } else if is_edit_tool_pick {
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
                            let res = if is_points_placing {
                                state
                                    .points_tool_click_screen_f64(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceSegment,
                                    )
                                    .map(|_| ())
                            } else if is_segments_placing {
                                state
                                    .segments_tool_click_screen_f64(
                                        sx,
                                        sy,
                                        vw,
                                        vh,
                                        SnapQueryMode::ForceSegment,
                                    )
                                    .map(|_| ())
                            } else if is_edit_tool_pick {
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
                        } else if matches!(
                            state.interaction_mode,
                            InteractionMode::PickContourDomain { .. }
                        ) {
                            if let Err(err) =
                                state.toggle_pick_contour_domain_at_screen(sx, sy, vw, vh)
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
                        } else if is_points_tool_mode {
                            if is_points_select_mode {
                                if let Err(err) = state
                                    .select_element_at_screen(sx, sy, vw, vh, mod_shift, mod_ctrl)
                                {
                                    state.last_error = Some(err.to_string());
                                }
                            } else if let Err(err) = state.points_tool_click_screen_f64(
                                sx,
                                sy,
                                vw,
                                vh,
                                SnapQueryMode::Auto,
                            ) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_segments_tool_mode {
                            if let Err(err) = state.segments_tool_click_screen_f64(
                                sx,
                                sy,
                                vw,
                                vh,
                                SnapQueryMode::Auto,
                            ) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_polygons_tool_mode {
                            if let Err(err) = state.polygons_tool_click_screen_f64(sx, sy, vw, vh) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_utilities_tool_mode {
                            let use_selection_click = (is_utilities_select_mode
                                && (mod_shift || mod_ctrl))
                                || matches!(
                                    state.edit.active_tool,
                                    EditTool::UtilitiesRepairSpikes
                                        | EditTool::UtilitiesSmoothString
                                        | EditTool::UtilitiesSmoothApproximation
                                        | EditTool::UtilitiesSmoothBezier
                                )
                                || (state.edit.active_tool == EditTool::UtilitiesRepairEmbayed
                                    && state.edit.utilities_tool.embayed_mode
                                        == EmbayedRepairMode::Automatic)
                                || (state.edit.active_tool == EditTool::UtilitiesClipSelectionSet
                                    && state.edit.utilities_tool.clip_boundary_ref.is_some())
                                || (matches!(
                                    state.edit.active_tool,
                                    EditTool::UtilitiesSetToBoundary
                                        | EditTool::UtilitiesTrimToBoundary
                                        | EditTool::UtilitiesExtendToBoundary
                                ) && state.edit.utilities_tool.set_boundary_ref.is_some()
                                    && state.edit.utilities_tool.set_boundary_mode
                                        == SetBoundaryApplyMode::All
                                    && state.active_layer_selected_polyline_ids().is_empty());

                            if use_selection_click {
                                if let Err(err) = state
                                    .select_element_at_screen(sx, sy, vw, vh, mod_shift, mod_ctrl)
                                {
                                    state.last_error = Some(err.to_string());
                                }
                            } else if let Err(err) = state.utilities_tool_click_screen_f64(
                                sx,
                                sy,
                                vw,
                                vh,
                                SnapQueryMode::Auto,
                            ) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if is_edit_tool_select {
                            let converted_direct = if state.edit.active_tool.is_convert_tool()
                                && !mod_shift
                                && !mod_ctrl
                            {
                                match state.edit_convert_click_at_screen(sx, sy, vw, vh) {
                                    Ok(converted) => converted,
                                    Err(err) => {
                                        state.last_error = Some(err.to_string());
                                        false
                                    }
                                }
                            } else {
                                false
                            };
                            if !converted_direct {
                                if let Err(err) = state
                                    .select_element_at_screen(sx, sy, vw, vh, mod_shift, mod_ctrl)
                                {
                                    state.last_error = Some(err.to_string());
                                }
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
                        } else if is_draw_mode {
                            let picked_pt = state
                                .analyse
                                .hover_preview
                                .as_ref()
                                .and_then(|p| p.primary.as_ref())
                                .map(|p| p.position)
                                .or_else(|| hit.as_ref().map(|h| h.point));
                            if let Some(pt) = picked_pt {
                                if let Err(err) = state.record_draw_point(pt) {
                                    state.last_error = Some(err.to_string());
                                }
                            }
                        } else if state.interaction_mode == InteractionMode::LassoSelect {
                            let pt = [sx as f32, sy as f32];
                            if !state.selection.lasso_recording {
                                state.selection.lasso_draft_screen.clear();
                                state.selection.lasso_draft_screen.push(pt);
                                state.selection.lasso_recording = true;
                                state.status_message =
                                    "Lasso Selection: move mouse to trace, click to close (Q/Esc to exit)."
                                        .to_string();
                            } else {
                                if state
                                    .selection
                                    .lasso_draft_screen
                                    .last()
                                    .is_none_or(|&last| {
                                        (last[0] - pt[0]).hypot(last[1] - pt[1]) >= 2.0
                                    })
                                {
                                    state.selection.lasso_draft_screen.push(pt);
                                }
                                let pts: Vec<havex_geom::Vec2> = state
                                    .selection
                                    .lasso_draft_screen
                                    .iter()
                                    .map(|&[x, y]| {
                                        havex_geom::Vec2::new(f64::from(x), f64::from(y))
                                    })
                                    .collect();
                                state.selection.lasso_draft_screen.clear();
                                state.selection.lasso_recording = false;
                                if let Err(err) =
                                    state.apply_lasso_screen_f64(&pts, vw, vh, mod_shift, mod_ctrl)
                                {
                                    state.last_error = Some(err.to_string());
                                }
                            }
                        } else if state.interaction_mode == InteractionMode::PolygonFence {
                            let pt = [sx as f32, sy as f32];
                            state.selection.polygon_fence_draft_screen.push(pt);
                            let n = state.selection.polygon_fence_draft_screen.len();
                            state.status_message = format!(
                                "Polygon Fence: {n} vertex(es) — Enter/Right-Click/Q to finish, Backspace undo, Esc cancel."
                            );
                        } else if state.interaction_mode == InteractionMode::PolygonElementFence {
                            if let Err(err) = state.apply_polygon_element_fence_at_screen(
                                sx, sy, vw, vh, mod_shift, mod_ctrl,
                            ) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if state.interaction_mode == InteractionMode::PickVisible {
                            if let Err(err) = state.pick_visible_element_at_screen(sx, sy, vw, vh) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if state.interaction_mode == InteractionMode::PickHideLayer {
                            if let Err(err) = state.pick_hide_layer_at_screen(sx, sy, vw, vh) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if state.interaction_mode == InteractionMode::PickRemoveLayer {
                            if let Err(err) = state.pick_remove_layer_at_screen(sx, sy, vw, vh) {
                                state.last_error = Some(err.to_string());
                            }
                        } else if state.interaction_mode == InteractionMode::PickFilterElement {
                            if let Err(err) =
                                state.pick_element_for_filter_at_screen(sx, sy, vw, vh)
                            {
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
                                | InteractionMode::PickSurfaceCropBoundary { .. }
                                | InteractionMode::PickContourDomain { .. } => {}
                                InteractionMode::DrawSectionLine
                                | InteractionMode::DrawSectionPolyline => {
                                    state.record_section_point(pick.point, true);
                                }
                                InteractionMode::ZoomWindow
                                | InteractionMode::EditPoints
                                | InteractionMode::EditTool
                                | InteractionMode::Draw
                                | InteractionMode::LassoSelect
                                | InteractionMode::PolygonFence
                                | InteractionMode::PolygonElementFence
                                | InteractionMode::PickVisible
                                | InteractionMode::PickHideLayer
                                | InteractionMode::PickRemoveLayer
                                | InteractionMode::PickFilterElement => {}
                            }
                        }
                    }
                    if state.interaction_mode == InteractionMode::LassoSelect
                        && state.selection.lasso_recording
                    {
                        let pt = [sx as f32, sy as f32];
                        if state
                            .selection
                            .lasso_draft_screen
                            .last()
                            .is_none_or(|&last| (last[0] - pt[0]).hypot(last[1] - pt[1]) >= 2.0)
                        {
                            state.selection.lasso_draft_screen.push(pt);
                        }
                    }
                    if response.clicked_by(egui::PointerButton::Secondary)
                        && state.interaction_mode == InteractionMode::PolygonFence
                        && state.selection.polygon_fence_draft_screen.len() >= 3
                    {
                        let pts: Vec<havex_geom::Vec2> = state
                            .selection
                            .polygon_fence_draft_screen
                            .iter()
                            .map(|&[x, y]| havex_geom::Vec2::new(f64::from(x), f64::from(y)))
                            .collect();
                        state.selection.polygon_fence_draft_screen.clear();
                        if let Err(err) =
                            state.apply_polygon_fence_screen_f64(&pts, vw, vh, mod_shift, mod_ctrl)
                        {
                            state.last_error = Some(err.to_string());
                        }
                    }
                    if response.clicked_by(egui::PointerButton::Secondary)
                        && state.interaction_mode == InteractionMode::Draw
                        && state.draw.active_tool.is_some_and(|t| t.is_multi_point())
                    {
                        if let Err(err) = state.finalize_draw_entity() {
                            state.last_error = Some(err.to_string());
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

    if state.interaction_mode == InteractionMode::EditTool
        && state.edit.active_tool == EditTool::SegmentsIntersectTrim
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space))
    {
        state.segments_intersect_toggle_z();
    }

    if is_polygons_tool_mode
        && state.edit.active_tool == EditTool::PolygonsSplit
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input_mut(|i| {
            i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Q)
        })
    {
        state.cancel_polygons_tool();
    }

    if is_utilities_tool_mode && !ui.ctx().egui_wants_keyboard_input() {
        if ui.input_mut(|i| {
            i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Space)
        }) {
            state.utilities_tool_space_key();
        } else if ui.input_mut(|i| {
            i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Q)
        }) {
            match state.edit.active_tool {
                EditTool::UtilitiesClipToPolygon
                | EditTool::UtilitiesClipSelectionSet
                | EditTool::UtilitiesClipFenceElements
                | EditTool::UtilitiesSetToBoundary
                | EditTool::UtilitiesTrimToBoundary
                | EditTool::UtilitiesExtendToBoundary => {
                    state.utilities_tool_switch_boundary();
                }
                EditTool::UtilitiesRepairSelfIntersections => {
                    if state.edit.utilities_tool.self_intersect_target_id.is_some() {
                        if let Err(err) = state.utilities_tool_confirm_key() {
                            state.last_error = Some(err.to_string());
                        }
                    } else {
                        state.cancel_utilities_tool();
                    }
                }
                EditTool::UtilitiesRepairEmbayed
                    if state.edit.utilities_tool.embayed_mode == EmbayedRepairMode::Manual =>
                {
                    if state.edit.utilities_tool.embayed_manual_end_idx.is_some() {
                        if let Err(err) = state.utilities_tool_confirm_key() {
                            state.last_error = Some(err.to_string());
                        }
                    } else {
                        state.cancel_utilities_tool();
                    }
                }
                EditTool::UtilitiesRepairDuplicates
                | EditTool::UtilitiesRepairEmbayed
                | EditTool::UtilitiesRepairSpikes => {
                    state.cancel_utilities_tool();
                }
                _ => {}
            }
        }
    }

    if is_selection_tool_mode
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input_mut(|i| {
            i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Q)
        })
    {
        if state.interaction_mode == InteractionMode::PolygonFence
            && state.selection.polygon_fence_draft_screen.len() >= 3
        {
            let pts: Vec<havex_geom::Vec2> = state
                .selection
                .polygon_fence_draft_screen
                .iter()
                .map(|&[x, y]| havex_geom::Vec2::new(f64::from(x), f64::from(y)))
                .collect();
            state.selection.polygon_fence_draft_screen.clear();
            let vw = f64::from(rect.width());
            let vh = f64::from(rect.height());
            if let Err(err) =
                state.apply_polygon_fence_screen_f64(&pts, vw, vh, mod_shift, mod_ctrl)
            {
                state.last_error = Some(err.to_string());
            }
        }
        state.cancel_selection_mode();
    }

    let approve_pressed = !ui.ctx().egui_wants_keyboard_input()
        && ui.input_mut(|i| {
            i.key_pressed(egui::Key::Enter)
                || (i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Space))
        });
    if approve_pressed {
        match state.interaction_mode {
            InteractionMode::PolygonFence => {
                if state.selection.polygon_fence_draft_screen.len() >= 3 {
                    let pts: Vec<havex_geom::Vec2> = state
                        .selection
                        .polygon_fence_draft_screen
                        .iter()
                        .map(|&[x, y]| havex_geom::Vec2::new(f64::from(x), f64::from(y)))
                        .collect();
                    state.selection.polygon_fence_draft_screen.clear();
                    let vw = f64::from(rect.width());
                    let vh = f64::from(rect.height());
                    if let Err(err) =
                        state.apply_polygon_fence_screen_f64(&pts, vw, vh, mod_shift, mod_ctrl)
                    {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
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
            InteractionMode::PickContourDomain { .. } => {
                state.interaction_mode = InteractionMode::Navigate;
                state.status_message = "Finished picking Contour Domain polygons.".to_string();
            }
            InteractionMode::MeasurePolyline => {
                if let Err(err) = state.finish_analyse_polyline() {
                    state.last_error = Some(err.to_string());
                }
            }
            InteractionMode::EditTool => {
                if state.edit.active_tool.is_segments_tool() {
                    if let Err(err) = state.segments_tool_confirm_enter() {
                        state.last_error = Some(err.to_string());
                    }
                } else if state.edit.active_tool.is_utilities_tool() {
                    if let Err(err) = state.utilities_tool_confirm_key() {
                        state.last_error = Some(err.to_string());
                    }
                } else if let Err(err) = state.edit_tool_confirm_selection() {
                    state.last_error = Some(err.to_string());
                }
            }
            InteractionMode::Draw => {
                if let Err(err) = state.finalize_draw_entity() {
                    state.last_error = Some(err.to_string());
                }
            }
            _ => {}
        }
    }

    if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Backspace)) {
        if state.interaction_mode == InteractionMode::PolygonFence {
            state.pop_polygon_fence_point();
        } else if state.interaction_mode == InteractionMode::Draw {
            state.undo_last_draw_point();
        } else if state.interaction_mode == InteractionMode::MeasurePolyline {
            state.pop_analyse_polyline_point();
        } else if state.interaction_mode == InteractionMode::EditTool
            && state.edit.active_tool.is_interactive_tool()
        {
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
            InteractionMode::Draw => {
                state.cancel_draw_tool();
            }
            InteractionMode::LassoSelect
            | InteractionMode::PolygonFence
            | InteractionMode::PolygonElementFence
            | InteractionMode::PickVisible
            | InteractionMode::PickHideLayer
            | InteractionMode::PickRemoveLayer
            | InteractionMode::PickFilterElement => {
                state.cancel_selection_mode();
            }
            InteractionMode::PickContourDomain { .. } => {
                state.interaction_mode = InteractionMode::Navigate;
            }
            InteractionMode::Navigate => {}
        }
    }

    // 4. Draw DXF text annotations, normal selection, 3D XYZ pivot axis, measurement markers,
    //    section preview, zoom window, hover tooltip, and Pickbox cursor.
    draw_cad_fill_and_markers_overlay(ui, state, rect);
    draw_text_annotations(ui, state, rect);
    draw_viewport_selection_overlay(ui, state, rect);
    draw_selection_fence_overlay(ui, state, rect, response.hover_pos());
    draw_home_draw_preview_overlay(ui, state, rect);
    draw_edit_points_overlay(ui, state, rect);
    draw_edit_tool_overlay(ui, state, rect);
    draw_points_tool_and_constraints_overlay(ui, state, rect);
    draw_segments_tool_overlay(ui, state, rect);
    draw_polygons_tool_overlay(ui, state, rect);
    draw_utilities_tool_overlay(ui, state, rect);
    draw_boundary_pick_overlay(ui, state, rect);
    draw_pivot_axis_overlay(ui, state, rect);
    draw_measure_overlay(ui, state, rect);
    draw_section_overlay(ui, state, rect);
    draw_zoom_window_overlay(ui, state, rect, response.interact_pointer_pos());
    draw_volume_boundary_box_overlay(ui, state, rect, response.interact_pointer_pos());
    draw_pick_box_overlay(ui, state, rect, response.interact_pointer_pos());
    draw_hover_element_tooltip(ui, state, rect, response.hover_pos(), is_pointer_dragging);
    draw_pickbox_cursor(ui, state, rect, response.hover_pos(), is_pointer_dragging);

    // 5. Draw compact top-left performance & telemetry HUD + Drafting Constraints HUD.
    draw_stats_hud(ui, state, rect);
    draw_drafting_constraints_hud(ui, state, rect);

    ViewportFrameOutput {
        physical_width,
        physical_height,
        aspect: f64::from(logical_w) / f64::from(logical_h),
    }
}

fn draw_boundary_pick_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let highlight_inc = Color32::from_rgb(0, 255, 224);
    let highlight_exc = Color32::from_rgb(255, 92, 92);

    let (selected_items, banner): (Vec<(String, u32, bool)>, Option<String>) = match &state
        .interaction_mode
    {
        InteractionMode::PickVolumeBoundary { selected, .. } => {
            let banner = format!(
                    "PICK VOLUME BOUNDARIES: {} selected  |  Click: toggle  |  Shift+Drag: box select  |  Ctrl+Drag: deselect  |  Enter: confirm  |  Esc: cancel",
                    selected.len()
                );
            let items = selected
                .iter()
                .map(|(bid, fid)| (bid.clone(), *fid, false))
                .collect();
            (items, Some(banner))
        }
        InteractionMode::PickSurfaceCropBoundary { selected } => {
            let banner = format!(
                    "PICK SURFACE CROP BOUNDARIES: {} selected  |  Click: toggle  |  Shift+Drag: box select  |  Ctrl+Drag: deselect  |  Enter: confirm  |  Esc: cancel",
                    selected.len()
                );
            let items = selected
                .iter()
                .map(|(bid, fid)| {
                    let is_exc = state.build_tin_dialog.as_ref().is_some_and(|dlg| {
                        dlg.crop_picked_polygons.iter().any(|p| {
                            p.layer_id == *bid
                                && p.feature_id == *fid
                                && p.role == crate::state::CropPolygonRole::Exclusive
                        })
                    });
                    (bid.clone(), *fid, is_exc)
                })
                .collect();
            (items, Some(banner))
        }
        _ => {
            let Some(dlg) = state.build_tin_dialog.as_ref() else {
                return;
            };
            if !dlg.crop_enabled
                || dlg.crop_mode != crate::state::BuildSurfaceCropMode::PickedInViewport
                || dlg.crop_picked_polygons.is_empty()
            {
                return;
            }
            let items = dlg
                .crop_picked_polygons
                .iter()
                .map(|p| {
                    (
                        p.layer_id.clone(),
                        p.feature_id,
                        p.role == crate::state::CropPolygonRole::Exclusive,
                    )
                })
                .collect();
            (items, None)
        }
    };

    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());

    for (order_idx, (bid, fid, is_exclusive)) in selected_items.iter().enumerate() {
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
        let color = if *is_exclusive {
            highlight_exc
        } else {
            highlight_inc
        };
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
            painter.add(egui::Shape::line(pts, Stroke::new(3.0, color)));
            // Draw 1-based selection order badge at polygon centroid.
            let num_text = if *is_exclusive {
                format!("{}-", order_idx + 1)
            } else {
                format!("{}", order_idx + 1)
            };
            let galley = painter.layout_no_wrap(
                num_text,
                theme::font_mono(theme::SIZE_MICRO),
                Color32::from_rgb(10, 16, 22),
            );
            let pill = Rect::from_center_size(center, galley.size() + egui::vec2(8.0, 4.0));
            painter.rect_filled(pill, 3.0, color);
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

    if let Some(banner) = banner {
        let pos = Pos2::new(rect.center().x, rect.min.y + 18.0);
        let galley = painter.layout_no_wrap(banner, theme::font_ui_medium(13.0), highlight_inc);
        let bg_rect = Rect::from_center_size(pos, galley.size() + egui::vec2(16.0, 8.0));
        painter.rect_filled(
            bg_rect,
            4.0,
            Color32::from_rgba_unmultiplied(12, 20, 28, 225),
        );
        painter.rect_stroke(
            bg_rect,
            4.0,
            Stroke::new(1.2, highlight_inc),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            Pos2::new(pos.x - galley.size().x * 0.5, pos.y - galley.size().y * 0.5),
            galley,
            highlight_inc,
        );
    }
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
        InteractionMode::Draw => "Draw",
        InteractionMode::LassoSelect => "Lasso Selection",
        InteractionMode::PolygonFence => "Polygon Fence",
        InteractionMode::PolygonElementFence => "Polygon Element Fence",
        InteractionMode::PickVisible => "Pick Visible",
        InteractionMode::PickHideLayer => "Hide Layer (Pick)",
        InteractionMode::PickRemoveLayer => "Remove Layer (Pick)",
        InteractionMode::PickFilterElement => "Pick Element for Filter",
        InteractionMode::PickContourDomain { inclusive: true } => "Pick Contour Domain (Inclusive)",
        InteractionMode::PickContourDomain { inclusive: false } => {
            "Pick Contour Domain (Exclusive)"
        }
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
        for (txt_idx, ann) in bnd.texts.iter().enumerate() {
            let is_ann = ann.is_annotation();
            if (is_ann && !show_ann) || (!is_ann && !show_txt) {
                continue;
            }
            let id = bnd
                .raw_data
                .as_ref()
                .and_then(|r| r.entity_ids.text_ids.get(txt_idx).copied())
                .filter(|&v| v > 0)
                .unwrap_or((txt_idx + 1) as u64);
            let is_hidden = state.selection.is_entity_hidden(
                &bnd.id,
                crate::state::InspectedElementKind::Text,
                id,
            );
            if is_hidden && state.interaction_mode != InteractionMode::PickVisible {
                continue;
            }
            if !draw_one(ann.position, &ann.text, is_ann) {
                return;
            }
        }
    }
    drop(draw_one);

    // Element-attached annotations (e.g. contour elevation labels stored in `CadEntityStyle::annotation`).
    if state.show_annotations {
        for bnd in &state.boundaries {
            if !bnd.is_displayed() || !bnd.show_annotations {
                continue;
            }
            if let Some(raw) = &bnd.raw_data {
                for (poly_idx, poly) in raw.strings.polylines.iter().enumerate() {
                    if drawn >= MAX_VISIBLE_LABELS {
                        return;
                    }
                    let Some(style) = raw.polyline_styles.get(poly_idx).and_then(|s| s.as_ref())
                    else {
                        continue;
                    };
                    let Some(elem_ann) = style.annotation.as_ref() else {
                        continue;
                    };
                    if elem_ann.text.trim().is_empty() || poly.vertices.len() < 2 {
                        continue;
                    }
                    let eid = raw
                        .entity_ids
                        .polyline_ids
                        .get(poly_idx)
                        .copied()
                        .filter(|&v| v > 0)
                        .unwrap_or((poly_idx + 1) as u64);
                    let kind = if poly.closed {
                        crate::state::InspectedElementKind::Polygon
                    } else {
                        crate::state::InspectedElementKind::Line
                    };
                    if state.selection.is_entity_hidden(&bnd.id, kind, eid)
                        && state.interaction_mode != InteractionMode::PickVisible
                    {
                        continue;
                    }

                    let line_color = style
                        .color
                        .map(|c| {
                            Color32::from_rgba_unmultiplied(
                                (c[0].clamp(0.0, 1.0) * 255.0) as u8,
                                (c[1].clamp(0.0, 1.0) * 255.0) as u8,
                                (c[2].clamp(0.0, 1.0) * 255.0) as u8,
                                255,
                            )
                        })
                        .unwrap_or(anno_color);

                    let samples = sample_polyline_annotation_anchors(
                        &poly.vertices,
                        poly.closed,
                        elem_ann.spacing_m,
                    );
                    let font = egui::FontId::proportional(elem_ann.font_size.clamp(6.0, 36.0));
                    for (pos_w, dir_w) in samples {
                        if drawn >= MAX_VISIBLE_LABELS {
                            return;
                        }
                        let Some(p0) = project_world_pt(&vp, origin, rect, vw, vh, pos_w) else {
                            continue;
                        };
                        if !cull_rect.contains(p0) {
                            continue;
                        }
                        let angle = if elem_ann.orient_along_line {
                            let p1 = project_world_pt(&vp, origin, rect, vw, vh, pos_w + dir_w);
                            if let Some(p1) = p1 {
                                let d = p1 - p0;
                                if d.length_sq() > 1e-4 {
                                    let mut a = d.y.atan2(d.x);
                                    if a > std::f32::consts::FRAC_PI_2 {
                                        a -= std::f32::consts::PI;
                                    } else if a < -std::f32::consts::FRAC_PI_2 {
                                        a += std::f32::consts::PI;
                                    }
                                    a
                                } else {
                                    0.0
                                }
                            } else {
                                0.0
                            }
                        } else {
                            0.0
                        };

                        // Screen-up normal perpendicular to `angle`: for horizontal line (angle=0), up is (0, -1).
                        let up = EguiVec2::new(angle.sin(), -angle.cos());
                        let center = p0 + up * (elem_ann.offset * elem_ann.font_size * 0.85);
                        let galley =
                            painter.layout_no_wrap(elem_ann.text.clone(), font.clone(), line_color);
                        let half = galley.size() * 0.5;
                        let (sin_a, cos_a) = angle.sin_cos();
                        // Rotate top-left offset `(-half.x, -half.y)` so text rotates around `center`.
                        let top_left = Pos2::new(
                            center.x - (half.x * cos_a - half.y * sin_a),
                            center.y - (half.x * sin_a + half.y * cos_a),
                        );

                        if elem_ann.offset.abs() < 0.15 {
                            let pad = EguiVec2::new(3.0, 1.0);
                            let bg = Rect::from_center_size(center, galley.size() + pad * 2.0);
                            painter.rect_filled(
                                bg,
                                2.0,
                                Color32::from_rgba_unmultiplied(20, 24, 30, 195),
                            );
                        }
                        let mut shape = egui::epaint::TextShape::new(top_left, galley, line_color);
                        shape.angle = angle;
                        painter.add(egui::Shape::Text(shape));
                        drawn += 1;
                    }
                }
            }
        }
    }

    // Highlight Contour Domain polygons (green = Inclusive, red = Exclusive) while Contour dialog is open.
    if state.contour_gen.open && !state.contour_gen.domain_entries.is_empty() {
        for entry in &state.contour_gen.domain_entries {
            let Some(bnd) = state.boundaries.iter().find(|b| b.id == entry.layer_id) else {
                continue;
            };
            let Some(feat) = bnd.features.iter().find(|f| f.id == entry.feature_id) else {
                continue;
            };
            let z = bnd.elevation_z;
            let mut pts = Vec::with_capacity(feat.polygon.exterior.len());
            for v in &feat.polygon.exterior {
                if let Some(sp) =
                    project_world_pt(&vp, origin, rect, vw, vh, Vec3::new(v.x, v.y, z))
                {
                    pts.push(sp);
                }
            }
            if pts.len() >= 3 {
                let col = if entry.inclusive {
                    Color32::from_rgb(76, 224, 128)
                } else {
                    Color32::from_rgb(245, 88, 88)
                };
                painter.add(egui::Shape::closed_line(pts, Stroke::new(2.2, col)));
            }
        }
    }
}

fn project_world_pt(
    vp: &glam::DMat4,
    origin: [f64; 3],
    rect: Rect,
    vw: f64,
    vh: f64,
    world: Vec3,
) -> Option<Pos2> {
    let clip = *vp
        * glam::DVec4::new(
            world.x - origin[0],
            world.y - origin[1],
            world.z - origin[2],
            1.0,
        );
    if clip.w <= 1e-9 || !clip.w.is_finite() {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if !(0.0..=1.0).contains(&ndc.z) || !ndc.x.is_finite() || !ndc.y.is_finite() {
        return None;
    }
    let sx = ((ndc.x + 1.0) * 0.5 * vw) as f32;
    let sy = ((1.0 - ndc.y) * 0.5 * vh) as f32;
    Some(Pos2::new(rect.min.x + sx, rect.min.y + sy))
}

/// Sample world-space `(anchor_pos, unit_tangent)` pairs along a 3D polyline in `LocalFrame` `f64`.
fn sample_polyline_annotation_anchors(
    vertices: &[Vec3],
    closed: bool,
    spacing_m: f64,
) -> Vec<(Vec3, Vec3)> {
    let n = vertices.len();
    if n < 2 {
        return Vec::new();
    }
    let seg_count = if closed && n >= 3 { n } else { n - 1 };
    let frame = havex_geom::LocalFrame::new(vertices[0]);
    let mut seg_lens = Vec::with_capacity(seg_count);
    let mut total_len = 0.0_f64;
    for i in 0..seg_count {
        let a = frame.to_local(vertices[i]).xy();
        let b = frame.to_local(vertices[(i + 1) % n]).xy();
        let l = a.distance(b);
        seg_lens.push(l);
        total_len += l;
    }
    if total_len <= 1e-6 {
        return Vec::new();
    }

    let targets: Vec<f64> = if !spacing_m.is_finite() || spacing_m <= 1e-3 || total_len <= spacing_m
    {
        vec![total_len * 0.5]
    } else {
        let count = ((total_len / spacing_m).floor() as usize).clamp(1, 32);
        let step = total_len / (count as f64 + 1.0);
        (1..=count).map(|k| step * (k as f64)).collect()
    };

    let mut out = Vec::with_capacity(targets.len());
    let mut acc = 0.0_f64;
    let mut t_idx = 0usize;
    for (i, &sl) in seg_lens.iter().enumerate() {
        let next_acc = acc + sl;
        while t_idx < targets.len() && targets[t_idx] <= next_acc + 1e-9 {
            let frac = if sl > 1e-12 {
                ((targets[t_idx] - acc) / sl).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let va = frame.to_local(vertices[i]);
            let vb = frame.to_local(vertices[(i + 1) % n]);
            let pos = Vec3::new(
                frame.origin.x + va.x + frac * (vb.x - va.x),
                frame.origin.y + va.y + frac * (vb.y - va.y),
                frame.origin.z + va.z + frac * (vb.z - va.z),
            );
            let diff = vb - va;
            let len = diff.length().max(1e-12);
            let dir = Vec3::new(diff.x / len, diff.y / len, diff.z / len);
            out.push((pos, dir));
            t_idx += 1;
        }
        acc = next_acc;
        if t_idx >= targets.len() {
            break;
        }
    }
    out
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
    let start_fill = Color32::from_rgb(50, 225, 95);
    let end_fill = Color32::from_rgb(255, 95, 65);
    let dot_outline = Stroke::new(1.2, Color32::from_rgb(8, 16, 22));
    let end_ring = Stroke::new(1.8, Color32::WHITE);

    // Draw Normal vertices first, then Start, then End on top so endpoints are unmistakable.
    for &(v, kind) in &state.element_inspect.selected_dot_cache {
        if kind != crate::state::SelectionDotKind::Normal {
            continue;
        }
        if let Some((sx, sy)) = state.project_world_to_screen(v, vw, vh) {
            let p = Pos2::new(rect.min.x + sx, rect.min.y + sy);
            painter.circle_filled(p, 3.8, highlight);
            painter.circle_stroke(p, 3.8, dot_outline);
        }
    }
    for &(v, kind) in &state.element_inspect.selected_dot_cache {
        if kind != crate::state::SelectionDotKind::Start {
            continue;
        }
        if let Some((sx, sy)) = state.project_world_to_screen(v, vw, vh) {
            let p = Pos2::new(rect.min.x + sx, rect.min.y + sy);
            painter.circle_filled(p, 5.2, start_fill);
            painter.circle_stroke(p, 5.2, dot_outline);
        }
    }
    for &(v, kind) in &state.element_inspect.selected_dot_cache {
        if kind != crate::state::SelectionDotKind::End {
            continue;
        }
        if let Some((sx, sy)) = state.project_world_to_screen(v, vw, vh) {
            let p = Pos2::new(rect.min.x + sx, rect.min.y + sy);
            painter.circle_filled(p, 7.2, end_fill);
            painter.circle_stroke(p, 7.2, end_ring);
            painter.circle_stroke(p, 8.2, dot_outline);
        }
    }
}

fn draw_selection_fence_overlay(
    ui: &egui::Ui,
    state: &AppState,
    rect: Rect,
    pointer_pos: Option<Pos2>,
) {
    let painter = ui.painter_at(rect);
    let stroke = Stroke::new(1.6, Color32::from_rgb(248, 212, 96));
    let closing_stroke = Stroke::new(1.1, Color32::from_rgba_unmultiplied(248, 212, 96, 150));

    match state.interaction_mode {
        InteractionMode::LassoSelect if !state.selection.lasso_draft_screen.is_empty() => {
            let pts: Vec<Pos2> = state
                .selection
                .lasso_draft_screen
                .iter()
                .map(|&[x, y]| Pos2::new(rect.min.x + x, rect.min.y + y))
                .collect();
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], stroke);
            }
            if let Some(&first) = pts.first() {
                painter.circle_filled(first, 3.5, Color32::from_rgb(248, 212, 96));
                if let Some(&last) = pts.last() {
                    if pts.len() >= 2 {
                        painter.line_segment([last, first], closing_stroke);
                    }
                }
            }
        }
        InteractionMode::PolygonFence if !state.selection.polygon_fence_draft_screen.is_empty() => {
            let pts: Vec<Pos2> = state
                .selection
                .polygon_fence_draft_screen
                .iter()
                .map(|&[x, y]| Pos2::new(rect.min.x + x, rect.min.y + y))
                .collect();
            for seg in pts.windows(2) {
                painter.line_segment([seg[0], seg[1]], stroke);
            }
            for &pt in &pts {
                painter.circle_filled(pt, 3.5, Color32::from_rgb(248, 212, 96));
            }
            if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                if let Some(cur) = pointer_pos.filter(|p| rect.contains(*p)) {
                    painter.line_segment([last, cur], closing_stroke);
                    if pts.len() >= 2 {
                        painter.line_segment([cur, first], closing_stroke);
                    }
                } else if pts.len() >= 3 {
                    painter.line_segment([last, first], closing_stroke);
                }
            }
        }
        _ => {}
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
    let hover = state.edit.tool_workflow.live_hover_point.or_else(|| {
        state
            .analyse
            .hover_preview
            .as_ref()
            .and_then(|h| h.primary.as_ref())
            .map(|p| p.position)
    });
    let live = state.compute_edit_tool_live_preview();
    if picked.is_empty()
        && hover.is_none()
        && live.polylines.is_empty()
        && live.points.is_empty()
        && live.guides.is_empty()
    {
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
    let preview_stroke = Stroke::new(1.6, Color32::from_rgba_unmultiplied(60, 235, 255, 220));
    let guide_stroke = Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 215, 80, 190));

    // Construction guide lines (Move/Copy vector, Rotate rays, Scale reference axis).
    for &(a, b) in &live.guides {
        if let (Some(sa), Some(sb)) = (project(a), project(b)) {
            painter.line_segment([sa, sb], guide_stroke);
        }
    }

    // Live transformed element preview polylines & points.
    for (verts, closed) in &live.polylines {
        let n = verts.len();
        if n < 2 {
            continue;
        }
        let segs = if *closed && n >= 3 { n } else { n - 1 };
        for i in 0..segs {
            if let (Some(sa), Some(sb)) = (project(verts[i]), project(verts[(i + 1) % n])) {
                painter.line_segment([sa, sb], preview_stroke);
            }
        }
    }
    for &pt in &live.points {
        if let Some(sp) = project(pt) {
            painter.circle_filled(sp, 3.8, Color32::from_rgba_unmultiplied(60, 235, 255, 220));
            painter.circle_stroke(sp, 3.8, Stroke::new(1.0, Color32::from_rgb(20, 22, 26)));
        }
    }

    if screen_pts.len() >= 2 && live.polylines.is_empty() {
        for pair in screen_pts.windows(2) {
            painter.line_segment([pair[0], pair[1]], line_stroke);
        }
    }
    if let (Some(&last_sp), Some(hover_w)) = (screen_pts.last(), hover) {
        if let Some(hover_sp) = project(hover_w) {
            if live.guides.is_empty()
                && live.polylines.is_empty()
                && matches!(
                    state.edit.active_tool,
                    EditTool::Move
                        | EditTool::Copy
                        | EditTool::CopyParallel
                        | EditTool::Rotate
                        | EditTool::Scale
                        | EditTool::Continue
                        | EditTool::BreakBetweenPoints
                )
            {
                painter.line_segment([last_sp, hover_sp], preview_stroke);
            }
        }
    }
    for sp in &screen_pts {
        painter.circle_filled(*sp, 4.0, Color32::from_rgb(255, 210, 60));
        painter.circle_stroke(*sp, 4.0, Stroke::new(1.2, Color32::from_rgb(20, 22, 26)));
    }
    if let (Some(hud), Some(hover_w)) = (live.hud_label.as_deref(), hover) {
        if let Some(hover_sp) = project(hover_w) {
            let label_pos = Pos2::new(hover_sp.x + 12.0, hover_sp.y - 14.0);
            let galley = painter.layout_no_wrap(
                hud.to_string(),
                egui::FontId::proportional(11.5),
                Color32::from_rgb(235, 245, 255),
            );
            let bg = Rect::from_min_size(
                Pos2::new(label_pos.x - 4.0, label_pos.y - 2.0),
                galley.size() + EguiVec2::new(8.0, 4.0),
            );
            painter.rect_filled(bg, 3.0, Color32::from_rgba_unmultiplied(16, 20, 28, 215));
            painter.galley(label_pos, galley, Color32::WHITE);
        }
    }
}

fn draw_points_tool_and_constraints_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let show_points = state.interaction_mode == InteractionMode::EditTool
        && state.edit.active_tool.is_points_tool();
    let show_constraints = state.is_point_placement_active()
        && state.edit.drafting_constraints.is_any_locked()
        && state.drafting_reference_point().is_some();
    if !show_points && !show_constraints {
        return;
    }

    let aspect = (f64::from(rect.width()) / f64::from(rect.height()).max(1.0)).max(1e-4);
    let Ok(vp) = state.camera.view_proj_reverse_z_f64(aspect) else {
        return;
    };
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let painter = ui.painter().with_clip_rect(rect);

    let project = |w: Vec3| -> Option<Pos2> {
        let (sx, sy) = crate::state::project_world_to_screen(&state.camera, vp, w, vw, vh)?;
        Some(Pos2::new(rect.min.x + sx as f32, rect.min.y + sy as f32))
    };

    // 1. Highlight affected polylines/segments and rubberband previews for Move / Move All / Insert / Insert All.
    if show_points {
        if let Some(raw) = state
            .edit
            .active_layer_id
            .as_deref()
            .and_then(|id| state.boundaries.iter().find(|b| b.id == id))
            .and_then(|b| b.raw_data.as_ref())
        {
            let highlight_stroke = Stroke::new(2.4, Color32::from_rgb(255, 195, 50));
            let preview_stroke =
                Stroke::new(1.8, Color32::from_rgba_unmultiplied(60, 235, 255, 220));
            let preview_pt = state.edit.points_tool.preview_point;

            // Highlight affected elements for Move / Move All (polyline vertices & standalone Points)
            for target in &state.edit.points_tool.move_targets {
                if target.entity_kind == crate::state::EditEntityKind::Point {
                    if let Some(orig_sp) = project(target.original_pos) {
                        painter.circle_filled(orig_sp, 5.0, Color32::from_rgb(255, 120, 40));
                        painter.circle_stroke(
                            orig_sp,
                            5.0,
                            Stroke::new(1.4, Color32::from_rgb(20, 22, 26)),
                        );
                        if let Some(dest) = preview_pt {
                            if let Some(dest_sp) = project(dest) {
                                painter.line_segment([orig_sp, dest_sp], preview_stroke);
                            }
                        }
                    }
                    continue;
                }
                let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                    EntitySnapshot::capture_from_raw(
                        raw,
                        crate::state::EditEntityKind::Polyline,
                        target.entity_id,
                    )
                else {
                    continue;
                };
                let n = polyline.vertices.len();
                let seg_count = polyline.segment_count();
                for s in 0..seg_count {
                    if let (Some(a), Some(b)) = (
                        project(polyline.vertices[s]),
                        project(polyline.vertices[(s + 1) % n]),
                    ) {
                        painter.line_segment([a, b], highlight_stroke);
                    }
                }
                if let Some(orig_sp) = project(target.original_pos) {
                    painter.circle_filled(orig_sp, 4.5, Color32::from_rgb(255, 120, 40));
                    painter.circle_stroke(
                        orig_sp,
                        4.5,
                        Stroke::new(1.2, Color32::from_rgb(20, 22, 26)),
                    );
                }
                if let Some(dest) = preview_pt {
                    if let Some(dest_sp) = project(dest) {
                        if target.vertex_index > 0 {
                            if let Some(prev_sp) =
                                project(polyline.vertices[target.vertex_index - 1])
                            {
                                painter.line_segment([prev_sp, dest_sp], preview_stroke);
                            }
                        } else if polyline.closed && n >= 2 {
                            if let Some(prev_sp) = project(polyline.vertices[n - 1]) {
                                painter.line_segment([prev_sp, dest_sp], preview_stroke);
                            }
                        }
                        if target.vertex_index + 1 < n {
                            if let Some(next_sp) =
                                project(polyline.vertices[target.vertex_index + 1])
                            {
                                painter.line_segment([dest_sp, next_sp], preview_stroke);
                            }
                        } else if polyline.closed && n >= 2 {
                            if let Some(next_sp) = project(polyline.vertices[0]) {
                                painter.line_segment([dest_sp, next_sp], preview_stroke);
                            }
                        }
                    }
                }
            }

            // Highlight affected segments for Insert / Insert All
            for target in &state.edit.points_tool.insert_targets {
                let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                    EntitySnapshot::capture_from_raw(
                        raw,
                        crate::state::EditEntityKind::Polyline,
                        target.entity_id,
                    )
                else {
                    continue;
                };
                let n = polyline.vertices.len();
                if target.segment_index >= polyline.segment_count() {
                    continue;
                }
                let va = polyline.vertices[target.segment_index];
                let vb = polyline.vertices[(target.segment_index + 1) % n];
                if let (Some(sa), Some(sb)) = (project(va), project(vb)) {
                    painter.line_segment([sa, sb], highlight_stroke);
                    if let Some(dest) = preview_pt {
                        if let Some(dest_sp) = project(dest) {
                            painter.line_segment([sa, dest_sp], preview_stroke);
                            painter.line_segment([dest_sp, sb], preview_stroke);
                        }
                    }
                }
            }

            // Highlight targeted vertex/point for `Points › Edit Z`
            if state.edit.active_tool == EditTool::PointsEditZ {
                if let Some(target) = state.edit.points_tool.edit_z_target {
                    if target.entity_kind == crate::state::EditEntityKind::Polyline {
                        if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                            EntitySnapshot::capture_from_raw(
                                raw,
                                crate::state::EditEntityKind::Polyline,
                                target.entity_id,
                            )
                        {
                            let n = polyline.vertices.len();
                            let seg_count = polyline.segment_count();
                            for s in 0..seg_count {
                                if let (Some(a), Some(b)) = (
                                    project(polyline.vertices[s]),
                                    project(polyline.vertices[(s + 1) % n]),
                                ) {
                                    painter.line_segment(
                                        [a, b],
                                        Stroke::new(
                                            1.8,
                                            Color32::from_rgba_unmultiplied(255, 195, 50, 160),
                                        ),
                                    );
                                }
                            }
                        }
                    }
                    if let Some(sp) = project(target.original_pos) {
                        painter.circle_filled(sp, 6.0, Color32::from_rgb(70, 235, 255));
                        painter.circle_stroke(
                            sp,
                            6.0,
                            Stroke::new(1.6, Color32::from_rgb(18, 20, 24)),
                        );
                        painter.circle_stroke(
                            sp,
                            10.0,
                            Stroke::new(1.4, Color32::from_rgb(255, 210, 50)),
                        );
                    }
                }
            }

            // 1b. Interactive Path Picking overlay (`Update Select Vertices` & `Delete Range`):
            //     Green marker on Start vertex, live highlighted path segments & vertices, End marker.
            if let Some(picker) = &state.edit.points_tool.path_picker {
                if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                    EntitySnapshot::capture_from_raw(
                        raw,
                        crate::state::EditEntityKind::Polyline,
                        picker.entity_id,
                    )
                {
                    let indices = picker.resolved_indices();
                    let is_delete = state.edit.active_tool == EditTool::PointsDeleteRange;
                    let path_col = if is_delete {
                        Color32::from_rgb(255, 95, 75)
                    } else {
                        Color32::from_rgb(70, 235, 255)
                    };
                    let path_stroke = Stroke::new(3.2, path_col);

                    for pair in indices.windows(2) {
                        if let (Some(&va), Some(&vb)) = (
                            polyline.vertices.get(pair[0]),
                            polyline.vertices.get(pair[1]),
                        ) {
                            if let (Some(sa), Some(sb)) = (project(va), project(vb)) {
                                painter.line_segment([sa, sb], path_stroke);
                            }
                        }
                    }
                    for &vi in &indices {
                        if let Some(&v) = polyline.vertices.get(vi) {
                            if let Some(sp) = project(v) {
                                painter.circle_filled(sp, 4.0, path_col);
                                painter.circle_stroke(
                                    sp,
                                    4.0,
                                    Stroke::new(1.2, Color32::from_rgb(18, 20, 24)),
                                );
                            }
                        }
                    }
                    // Green marker on Start vertex (§3.4)
                    if let Some(&sv) = polyline.vertices.get(picker.start_vertex) {
                        if let Some(sp) = project(sv) {
                            painter.circle_filled(sp, 6.0, Color32::from_rgb(50, 225, 95));
                            painter.circle_stroke(
                                sp,
                                6.0,
                                Stroke::new(1.6, Color32::from_rgb(15, 22, 18)),
                            );
                        }
                    }
                    // End / active hover marker (when distinct from Start)
                    let end_idx = picker.active_end();
                    if end_idx != picker.start_vertex {
                        if let Some(&ev) = polyline.vertices.get(end_idx) {
                            if let Some(sp) = project(ev) {
                                let end_col = if picker.is_locked() {
                                    Color32::from_rgb(255, 210, 50)
                                } else {
                                    path_col
                                };
                                painter.circle_filled(sp, 5.5, end_col);
                                painter.circle_stroke(
                                    sp,
                                    5.5,
                                    Stroke::new(1.5, Color32::from_rgb(18, 20, 24)),
                                );
                            }
                        }
                    }
                }
            }

            // 1c. 1-based vertex ID annotations (`1..=N`) for `Points › Delete By Number`.
            if state.edit.active_tool == EditTool::PointsDeleteByNumber {
                if let Some(eid) = state.edit.points_tool.delete_by_number_entity_id {
                    if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                        EntitySnapshot::capture_from_raw(
                            raw,
                            crate::state::EditEntityKind::Polyline,
                            eid,
                        )
                    {
                        let n = polyline.vertices.len();
                        let seg_count = polyline.segment_count();
                        for s in 0..seg_count {
                            if let (Some(a), Some(b)) = (
                                project(polyline.vertices[s]),
                                project(polyline.vertices[(s + 1) % n]),
                            ) {
                                painter.line_segment([a, b], highlight_stroke);
                            }
                        }
                        for (idx, &v) in polyline.vertices.iter().enumerate() {
                            let Some(sp) = project(v) else {
                                continue;
                            };
                            painter.circle_filled(sp, 3.8, Color32::from_rgb(255, 220, 75));
                            painter.circle_stroke(
                                sp,
                                3.8,
                                Stroke::new(1.1, Color32::from_rgb(18, 20, 24)),
                            );
                            let label = format!("{}", idx + 1);
                            let galley = painter.layout_no_wrap(
                                label,
                                theme::font_mono(theme::SIZE_MICRO),
                                Color32::from_rgb(245, 248, 252),
                            );
                            let badge_center = Pos2::new(sp.x + 11.0, sp.y - 10.0);
                            let pill = Rect::from_center_size(
                                badge_center,
                                galley.size() + egui::vec2(6.0, 2.0),
                            );
                            painter.rect_filled(
                                pill,
                                3.0,
                                Color32::from_rgba_unmultiplied(18, 24, 34, 225),
                            );
                            painter.rect_stroke(
                                pill,
                                3.0,
                                Stroke::new(1.0, Color32::from_rgb(255, 205, 65)),
                                egui::StrokeKind::Inside,
                            );
                            painter.galley(
                                Pos2::new(
                                    badge_center.x - galley.size().x * 0.5,
                                    badge_center.y - galley.size().y * 0.5,
                                ),
                                galley,
                                Color32::from_rgb(245, 248, 252),
                            );
                        }
                    }
                }
            }

            // 1d. Direction & new-order preview for `Points › Reorder`.
            if state.edit.active_tool == EditTool::PointsReorder {
                if let Some(rs) = &state.edit.points_tool.reorder_state {
                    if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                        EntitySnapshot::capture_from_raw(
                            raw,
                            crate::state::EditEntityKind::Polyline,
                            rs.entity_id,
                        )
                    {
                        let n = polyline.vertices.len();
                        let seg_count = polyline.segment_count();
                        for s in 0..seg_count {
                            if let (Some(a), Some(b)) = (
                                project(polyline.vertices[s]),
                                project(polyline.vertices[(s + 1) % n]),
                            ) {
                                painter.line_segment([a, b], highlight_stroke);
                            }
                        }

                        let (fwd, bwd) = rs.adjacent_neighbors();
                        for cand in [fwd, bwd] {
                            if let Some(&v) = polyline.vertices.get(cand) {
                                if let Some(sp) = project(v) {
                                    let is_hovered = rs.preview_next_vertex == Some(cand);
                                    let col = if is_hovered {
                                        Color32::from_rgb(70, 235, 255)
                                    } else {
                                        Color32::from_rgb(215, 225, 240)
                                    };
                                    let r = if is_hovered { 6.0 } else { 4.5 };
                                    painter.circle_filled(sp, r, col);
                                    painter.circle_stroke(
                                        sp,
                                        r,
                                        Stroke::new(1.4, Color32::from_rgb(18, 20, 24)),
                                    );
                                }
                            }
                        }

                        // Highlight active direction arrow from Start → Preview Next and show new 1-based order.
                        if let Some(order) = rs.preview_order() {
                            let dir_stroke = Stroke::new(3.2, Color32::from_rgb(70, 235, 255));
                            if let (Some(&v0), Some(&v1)) = (
                                order.first().and_then(|&i| polyline.vertices.get(i)),
                                order.get(1).and_then(|&i| polyline.vertices.get(i)),
                            ) {
                                if let (Some(sa), Some(sb)) = (project(v0), project(v1)) {
                                    painter.line_segment([sa, sb], dir_stroke);
                                    let dir = sb - sa;
                                    let len = dir.length();
                                    if len > 8.0 {
                                        let u = dir / len;
                                        let perp = EguiVec2::new(-u.y, u.x);
                                        let tip = sa + dir * 0.65;
                                        let left = tip - u * 9.0 + perp * 5.0;
                                        let right = tip - u * 9.0 - perp * 5.0;
                                        painter.line_segment([tip, left], dir_stroke);
                                        painter.line_segment([tip, right], dir_stroke);
                                    }
                                }
                            }
                            for (new_pos, &orig_idx) in order.iter().enumerate() {
                                let Some(&v) = polyline.vertices.get(orig_idx) else {
                                    continue;
                                };
                                let Some(sp) = project(v) else {
                                    continue;
                                };
                                let label = format!("{}", new_pos + 1);
                                let galley = painter.layout_no_wrap(
                                    label,
                                    theme::font_mono(theme::SIZE_MICRO),
                                    Color32::from_rgb(245, 248, 252),
                                );
                                let badge_center = Pos2::new(sp.x + 11.0, sp.y - 10.0);
                                let pill = Rect::from_center_size(
                                    badge_center,
                                    galley.size() + egui::vec2(6.0, 2.0),
                                );
                                painter.rect_filled(
                                    pill,
                                    3.0,
                                    Color32::from_rgba_unmultiplied(18, 28, 38, 225),
                                );
                                painter.rect_stroke(
                                    pill,
                                    3.0,
                                    Stroke::new(1.0, Color32::from_rgb(70, 235, 255)),
                                    egui::StrokeKind::Inside,
                                );
                                painter.galley(
                                    Pos2::new(
                                        badge_center.x - galley.size().x * 0.5,
                                        badge_center.y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    Color32::from_rgb(245, 248, 252),
                                );
                            }
                        }

                        // Green marker on new Start vertex
                        if let Some(&sv) = polyline.vertices.get(rs.start_vertex) {
                            if let Some(sp) = project(sv) {
                                painter.circle_filled(sp, 6.2, Color32::from_rgb(50, 225, 95));
                                painter.circle_stroke(
                                    sp,
                                    6.2,
                                    Stroke::new(1.6, Color32::from_rgb(15, 22, 18)),
                                );
                            }
                        }
                    }
                }
            }

            // 1e. Live red marker highlights for vertices slated for removal in `Points › Filter`.
            if state.edit.active_tool == EditTool::PointsFilter {
                let preview = state.points_filter_preview();
                let red_fill = Color32::from_rgb(245, 55, 55);
                let red_cross = Stroke::new(1.6, Color32::from_rgb(255, 235, 235));
                let dark_ring = Stroke::new(1.3, Color32::from_rgb(20, 12, 12));
                for (eid, remove_indices) in &preview.per_entity_indices {
                    let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                        EntitySnapshot::capture_from_raw(
                            raw,
                            crate::state::EditEntityKind::Polyline,
                            *eid,
                        )
                    else {
                        continue;
                    };
                    for &vi in remove_indices {
                        let Some(&v) = polyline.vertices.get(vi) else {
                            continue;
                        };
                        let Some(sp) = project(v) else {
                            continue;
                        };
                        painter.circle_filled(sp, 5.2, red_fill);
                        painter.circle_stroke(sp, 5.2, dark_ring);
                        painter.line_segment(
                            [
                                Pos2::new(sp.x - 2.6, sp.y - 2.6),
                                Pos2::new(sp.x + 2.6, sp.y + 2.6),
                            ],
                            red_cross,
                        );
                        painter.line_segment(
                            [
                                Pos2::new(sp.x - 2.6, sp.y + 2.6),
                                Pos2::new(sp.x + 2.6, sp.y - 2.6),
                            ],
                            red_cross,
                        );
                    }
                }
            }
        }
    }

    // 2. Projection guides for Global Drafting Constraints (Ctrl+D circle, Ctrl+A azimuth ray, preview vector).
    if let Some(ref_pt) = state.drafting_reference_point() {
        let constraints = &state.edit.drafting_constraints.constraints;
        let guide_z = constraints.lock_z.unwrap_or(ref_pt.z);
        let guide_stroke = Stroke::new(1.3, Color32::from_rgba_unmultiplied(80, 235, 255, 165));

        if let Some(d) = constraints.lock_distance_2d {
            if d > 0.0 {
                const SEGMENTS: usize = 48;
                let mut prev_sp: Option<Pos2> = None;
                for i in 0..=SEGMENTS {
                    let angle = (i as f64) * std::f64::consts::TAU / (SEGMENTS as f64);
                    let w = Vec3::new(
                        ref_pt.x + d * angle.sin(),
                        ref_pt.y + d * angle.cos(),
                        guide_z,
                    );
                    let cur_sp = project(w);
                    if let (Some(a), Some(b)) = (prev_sp, cur_sp) {
                        painter.line_segment([a, b], guide_stroke);
                    }
                    prev_sp = cur_sp;
                }
            }
        }

        if let Some(az_deg) = constraints.lock_azimuth_deg {
            let (sin_a, cos_a) = az_deg.to_radians().sin_cos();
            let ray_len = constraints.lock_distance_2d.unwrap_or_else(|| {
                state
                    .drafting_cursor_point()
                    .map(|c| (c.x - ref_pt.x).hypot(c.y - ref_pt.y).max(25.0))
                    .unwrap_or(50.0)
            });
            let start_w = Vec3::new(ref_pt.x, ref_pt.y, guide_z);
            let end_w = Vec3::new(
                ref_pt.x + ray_len * sin_a,
                ref_pt.y + ray_len * cos_a,
                guide_z,
            );
            if let (Some(a), Some(b)) = (project(start_w), project(end_w)) {
                painter.line_segment([a, b], guide_stroke);
            }
        }

        if let Some(preview_w) = state.edit.points_tool.preview_point {
            if let (Some(a), Some(b)) = (project(ref_pt), project(preview_w)) {
                painter.line_segment(
                    [a, b],
                    Stroke::new(1.4, Color32::from_rgba_unmultiplied(255, 230, 80, 200)),
                );
                painter.circle_filled(b, 4.0, Color32::from_rgb(80, 240, 255));
                painter.circle_stroke(b, 4.0, Stroke::new(1.2, Color32::from_rgb(15, 20, 26)));
            }
        }
    }
}

fn draw_segments_tool_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let tool = state.edit.active_tool;
    if state.interaction_mode != InteractionMode::EditTool || !tool.is_segments_tool() {
        return;
    }
    let Some(raw) = state
        .edit
        .active_layer_id
        .as_deref()
        .and_then(|id| state.boundaries.iter().find(|b| b.id == id))
        .and_then(|b| b.raw_data.as_ref())
    else {
        return;
    };

    let aspect = (f64::from(rect.width()) / f64::from(rect.height()).max(1.0)).max(1e-4);
    let Ok(vp) = state.camera.view_proj_reverse_z_f64(aspect) else {
        return;
    };
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let painter = ui.painter().with_clip_rect(rect);

    let project = |w: Vec3| -> Option<Pos2> {
        let (sx, sy) = crate::state::project_world_to_screen(&state.camera, vp, w, vw, vh)?;
        Some(Pos2::new(rect.min.x + sx as f32, rect.min.y + sy as f32))
    };

    if matches!(
        tool,
        EditTool::SegmentsGrade | EditTool::SegmentsUniformGrade
    ) {
        if let Some(picker) = &state.edit.segments_tool.grade_path_picker {
            if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(
                    raw,
                    crate::state::EditEntityKind::Polyline,
                    picker.entity_id,
                )
            {
                let n = polyline.vertices.len();
                let seg_count = polyline.segment_count();
                let ordered_verts =
                    crate::state::resolve_segment_path_vertex_indices(&polyline, picker);
                let path_stroke = Stroke::new(3.2, Color32::from_rgb(60, 235, 255));
                for pair in ordered_verts.windows(2) {
                    if let (Some(&va), Some(&vb)) = (
                        polyline.vertices.get(pair[0]),
                        polyline.vertices.get(pair[1]),
                    ) {
                        if let (Some(sa), Some(sb)) = (project(va), project(vb)) {
                            painter.line_segment([sa, sb], path_stroke);
                        }
                    }
                }
                let seg_midpoint = |seg_idx: usize| -> Option<Vec3> {
                    if seg_idx >= seg_count {
                        return None;
                    }
                    let a = polyline.vertices[seg_idx];
                    let b = polyline.vertices[(seg_idx + 1) % n];
                    Some(Vec3::new(
                        0.5 * (a.x + b.x),
                        0.5 * (a.y + b.y),
                        0.5 * (a.z + b.z),
                    ))
                };
                // Green marker on Start segment
                if let Some(mid) = seg_midpoint(picker.start_vertex) {
                    if let Some(sp) = project(mid) {
                        painter.circle_filled(sp, 6.0, Color32::from_rgb(50, 225, 95));
                        painter.circle_stroke(
                            sp,
                            6.0,
                            Stroke::new(1.6, Color32::from_rgb(15, 22, 18)),
                        );
                    }
                }
                // Red marker on End / active hover segment
                let end_seg = picker.active_end();
                if let Some(mid) = seg_midpoint(end_seg) {
                    if let Some(sp) = project(mid) {
                        if end_seg == picker.start_vertex {
                            painter.circle_stroke(
                                sp,
                                9.0,
                                Stroke::new(2.2, Color32::from_rgb(240, 75, 75)),
                            );
                        } else {
                            painter.circle_filled(sp, 6.0, Color32::from_rgb(240, 75, 75));
                            painter.circle_stroke(
                                sp,
                                6.0,
                                Stroke::new(1.6, Color32::from_rgb(24, 16, 16)),
                            );
                        }
                    }
                }
            }
        }
        return;
    }

    if tool == EditTool::SegmentsIntersectTrim {
        // Highlight picked segment 1 (+ kept-side click dot).
        if let Some(first) = state.edit.segments_tool.intersect_first {
            if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(
                    raw,
                    crate::state::EditEntityKind::Polyline,
                    first.entity_id,
                )
            {
                let n = polyline.vertices.len();
                if first.segment_index < polyline.segment_count() {
                    let va = polyline.vertices[first.segment_index];
                    let vb = polyline.vertices[(first.segment_index + 1) % n];
                    if let (Some(sa), Some(sb)) = (project(va), project(vb)) {
                        painter.line_segment(
                            [sa, sb],
                            Stroke::new(3.0, Color32::from_rgb(255, 195, 50)),
                        );
                    }
                }
            }
            if let Some(sc) = project(first.click_point) {
                painter.circle_filled(sc, 4.0, Color32::from_rgb(80, 245, 150));
            }
        }

        if let Some(preview) = &state.edit.segments_tool.intersect_preview {
            // Highlight picked segment 2 (+ kept-side click dot).
            if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                EntitySnapshot::capture_from_raw(
                    raw,
                    crate::state::EditEntityKind::Polyline,
                    preview.second.entity_id,
                )
            {
                let n = polyline.vertices.len();
                if preview.second.segment_index < polyline.segment_count() {
                    let va = polyline.vertices[preview.second.segment_index];
                    let vb = polyline.vertices[(preview.second.segment_index + 1) % n];
                    if let (Some(sa), Some(sb)) = (project(va), project(vb)) {
                        painter.line_segment(
                            [sa, sb],
                            Stroke::new(3.0, Color32::from_rgb(255, 155, 65)),
                        );
                    }
                }
            }
            if let Some(sc) = project(preview.second.click_point) {
                painter.circle_filled(sc, 4.0, Color32::from_rgb(80, 245, 150));
            }

            // Draw trimmed preview polyline(s) in cyan.
            let preview_stroke =
                Stroke::new(2.4, Color32::from_rgba_unmultiplied(60, 235, 255, 235));
            for poly in state.segments_intersect_preview_polylines() {
                let pn = poly.vertices.len();
                let p_segs = poly.segment_count();
                for s in 0..p_segs {
                    if let (Some(a), Some(b)) = (
                        project(poly.vertices[s]),
                        project(poly.vertices[(s + 1) % pn]),
                    ) {
                        painter.line_segment([a, b], preview_stroke);
                    }
                }
            }

            // Draw intersection point crosshair + active elevation HUD (`Z1` vs `Z2`).
            let active_pt = preview.active_point();
            if let Some(sp) = project(active_pt) {
                let col = Color32::from_rgb(80, 245, 150);
                painter.circle_filled(sp, 5.5, col);
                painter.circle_stroke(sp, 5.5, Stroke::new(1.5, Color32::from_rgb(16, 20, 24)));
                let arm = 10.0;
                painter.line_segment(
                    [Pos2::new(sp.x - arm, sp.y), Pos2::new(sp.x + arm, sp.y)],
                    Stroke::new(1.3, col),
                );
                painter.line_segment(
                    [Pos2::new(sp.x, sp.y - arm), Pos2::new(sp.x, sp.y + arm)],
                    Stroke::new(1.3, col),
                );

                let z1 = preview.intersection.point_z1.z;
                let z2 = preview.intersection.point_z2.z;
                let label = if preview.use_z2 {
                    format!("Z2*: {z2:.3} m | Z1: {z1:.3} m  [Space: toggle]")
                } else {
                    format!("Z1*: {z1:.3} m | Z2: {z2:.3} m  [Space: toggle]")
                };
                let galley = painter.layout_no_wrap(
                    label,
                    theme::font_mono(theme::SIZE_MICRO),
                    Color32::from_rgb(245, 248, 252),
                );
                let badge_pos = Pos2::new(sp.x + 12.0, sp.y - 24.0);
                let pill = Rect::from_min_size(badge_pos, galley.size() + egui::vec2(10.0, 4.0));
                painter.rect_filled(pill, 3.0, Color32::from_rgba_unmultiplied(18, 26, 36, 235));
                painter.rect_stroke(
                    pill,
                    3.0,
                    Stroke::new(1.0, Color32::from_rgb(60, 235, 255)),
                    egui::StrokeKind::Inside,
                );
                painter.galley(
                    Pos2::new(pill.min.x + 5.0, pill.min.y + 2.0),
                    galley,
                    Color32::from_rgb(245, 248, 252),
                );
            }
        }
        return;
    }

    let Some(seg) = state.edit.segments_tool.active_segment else {
        return;
    };
    let Some((_, EntitySnapshot::Polyline { polyline, .. })) = EntitySnapshot::capture_from_raw(
        raw,
        crate::state::EditEntityKind::Polyline,
        seg.entity_id,
    ) else {
        return;
    };

    // 1. Highlight original active segment in amber.
    let n = polyline.vertices.len();
    if seg.segment_index < polyline.segment_count() {
        let va = polyline.vertices[seg.segment_index];
        let vb = polyline.vertices[(seg.segment_index + 1) % n];
        if let (Some(sa), Some(sb)) = (project(va), project(vb)) {
            painter.line_segment([sa, sb], Stroke::new(3.0, Color32::from_rgb(255, 195, 50)));
        }
    }

    // 2. Draw live preview polyline (moved or rotated segment + adjacent segments) in cyan.
    let preview_poly = match tool {
        EditTool::SegmentsMove | EditTool::SegmentsMoveCentre | EditTool::SegmentsMoveFixed => {
            state.segments_move_preview_polyline()
        }
        EditTool::SegmentsRotate => state.segments_rotate_preview_polyline(),
        _ => None,
    };
    if let Some(preview) = preview_poly {
        let preview_stroke = Stroke::new(2.2, Color32::from_rgba_unmultiplied(60, 235, 255, 230));
        let pn = preview.vertices.len();
        let p_segs = preview.segment_count();
        for s in 0..p_segs {
            if let (Some(a), Some(b)) = (
                project(preview.vertices[s]),
                project(preview.vertices[(s + 1) % pn]),
            ) {
                painter.line_segment([a, b], preview_stroke);
            }
        }
    }

    // 3. Draw pivot marker & live angle HUD for `Segments › Rotate`.
    if tool == EditTool::SegmentsRotate {
        if let Some(pivot) = state.edit.segments_tool.rotate_pivot {
            if let Some(sp) = project(pivot) {
                let col = Color32::from_rgb(80, 245, 150);
                painter.circle_filled(sp, 5.0, col);
                painter.circle_stroke(sp, 5.0, Stroke::new(1.4, Color32::from_rgb(16, 20, 24)));
                let arm = 9.0;
                painter.line_segment(
                    [Pos2::new(sp.x - arm, sp.y), Pos2::new(sp.x + arm, sp.y)],
                    Stroke::new(1.2, col),
                );
                painter.line_segment(
                    [Pos2::new(sp.x, sp.y - arm), Pos2::new(sp.x, sp.y + arm)],
                    Stroke::new(1.2, col),
                );

                if state.edit.segments_tool.rotate_phase == SegmentRotatePhase::RotateDrag {
                    let label = format!(
                        "Angle: {:+.2}° CW",
                        state.edit.segments_tool.rotate_angle_deg
                    );
                    let galley = painter.layout_no_wrap(
                        label,
                        theme::font_mono(theme::SIZE_MICRO),
                        Color32::from_rgb(245, 248, 252),
                    );
                    let badge_pos = Pos2::new(sp.x + 12.0, sp.y - 24.0);
                    let pill =
                        Rect::from_min_size(badge_pos, galley.size() + egui::vec2(10.0, 4.0));
                    painter.rect_filled(
                        pill,
                        3.0,
                        Color32::from_rgba_unmultiplied(18, 26, 36, 230),
                    );
                    painter.rect_stroke(
                        pill,
                        3.0,
                        Stroke::new(1.0, Color32::from_rgb(60, 235, 255)),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(
                        Pos2::new(pill.min.x + 5.0, pill.min.y + 2.0),
                        galley,
                        Color32::from_rgb(245, 248, 252),
                    );
                }
            }
        }
    }
}

fn draw_drafting_constraints_hud(ui: &egui::Ui, state: &mut AppState, rect: Rect) {
    let badge = state.edit.drafting_constraints.hud_badge_text();
    let active_input = state.edit.drafting_constraints.active_input;
    if badge.is_none() && active_input.is_none() {
        return;
    }

    let hud_pos = Pos2::new(rect.min.x + 12.0, rect.max.y - 44.0);

    if let Some(badge_text) = badge {
        let painter = ui.painter().with_clip_rect(rect);
        let galley = painter.layout_no_wrap(
            badge_text,
            egui::FontId::monospace(12.0),
            Color32::from_rgb(110, 245, 255),
        );
        let pad = EguiVec2::new(8.0, 4.0);
        let bg_rect = Rect::from_min_size(hud_pos, galley.size() + pad * 2.0);
        painter.rect_filled(
            bg_rect,
            4.0,
            Color32::from_rgba_unmultiplied(16, 22, 30, 220),
        );
        painter.rect_stroke(
            bg_rect,
            4.0,
            Stroke::new(1.0, Color32::from_rgb(60, 175, 205)),
            egui::StrokeKind::Inside,
        );
        painter.galley(bg_rect.min + pad, galley, Color32::WHITE);
    }

    if let Some(field) = active_input {
        let input_pos = Pos2::new(rect.min.x + 12.0, rect.max.y - 84.0);
        let mut do_confirm = false;
        let mut do_cancel = false;

        egui::Area::new(egui::Id::unique("havex_drafting_constraint_input_hud"))
            .fixed_pos(input_pos)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style())
                    .fill(Color32::from_rgba_unmultiplied(18, 24, 34, 240))
                    .stroke(Stroke::new(1.2, Color32::from_rgb(80, 215, 245)))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{}:", field.label()))
                                    .small()
                                    .color(Color32::from_rgb(175, 225, 245)),
                            );
                            let resp = ui.add(
                                egui::TextEdit::singleline(
                                    &mut state.edit.drafting_constraints.input_buffer,
                                )
                                .desired_width(92.0),
                            );
                            if state.edit.drafting_constraints.request_focus {
                                resp.request_focus();
                                state.edit.drafting_constraints.request_focus = false;
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                do_confirm = true;
                            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                do_cancel = true;
                            }
                            if ui.small_button("OK").clicked() {
                                do_confirm = true;
                            }
                            if ui.small_button("Esc").clicked() {
                                do_cancel = true;
                            }
                        });
                        if let Some(ref err) = state.edit.drafting_constraints.input_error {
                            ui.label(
                                egui::RichText::new(err)
                                    .small()
                                    .color(Color32::from_rgb(255, 110, 95)),
                            );
                        }
                    });
            });

        if do_confirm {
            let _ = state.confirm_drafting_constraint_input();
        } else if do_cancel {
            state.cancel_drafting_constraint_input();
        }
    }
}

fn draw_polygons_tool_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let tool = state.edit.active_tool;
    if state.interaction_mode != InteractionMode::EditTool || !tool.is_polygons_tool() {
        return;
    }
    let Some((lid, eid)) = state.edit.polygons_tool.first_pick.as_ref() else {
        return;
    };
    let Ok((poly, opt_bp)) = state.read_visible_boundary_geometry(lid, *eid) else {
        return;
    };

    let aspect = (f64::from(rect.width()) / f64::from(rect.height()).max(1.0)).max(1e-4);
    let Ok(vp) = state.camera.view_proj_reverse_z_f64(aspect) else {
        return;
    };
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let painter = ui.painter().with_clip_rect(rect);

    let project = |w: Vec3| -> Option<Pos2> {
        let (sx, sy) = crate::state::project_world_to_screen(&state.camera, vp, w, vw, vh)?;
        Some(Pos2::new(rect.min.x + sx as f32, rect.min.y + sy as f32))
    };

    let pick_stroke = Stroke::new(3.0, Color32::from_rgb(0, 255, 224));
    let n = poly.vertices.len();
    let seg_count = poly.segment_count();
    for s in 0..seg_count {
        if let (Some(a), Some(b)) = (
            project(poly.vertices[s]),
            project(poly.vertices[(s + 1) % n]),
        ) {
            painter.line_segment([a, b], pick_stroke);
        }
    }
    if let Some(bp) = opt_bp {
        let z_ref = poly.vertices.first().map_or(0.0, |v| v.z);
        for hole in &bp.holes {
            let hn = hole.len();
            if hn < 3 {
                continue;
            }
            for s in 0..hn {
                let ha = Vec3::new(hole[s].x, hole[s].y, z_ref);
                let hb = Vec3::new(hole[(s + 1) % hn].x, hole[(s + 1) % hn].y, z_ref);
                if let (Some(a), Some(b)) = (project(ha), project(hb)) {
                    painter.line_segment([a, b], pick_stroke);
                }
            }
        }
    }
}

fn draw_utilities_tool_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let tool = state.edit.active_tool;
    if state.interaction_mode != InteractionMode::EditTool || !tool.is_utilities_tool() {
        return;
    }

    let aspect = (f64::from(rect.width()) / f64::from(rect.height()).max(1.0)).max(1e-4);
    let Ok(vp) = state.camera.view_proj_reverse_z_f64(aspect) else {
        return;
    };
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());
    let painter = ui.painter().with_clip_rect(rect);

    let project = |w: Vec3| -> Option<Pos2> {
        let (sx, sy) = crate::state::project_world_to_screen(&state.camera, vp, w, vw, vh)?;
        Some(Pos2::new(rect.min.x + sx as f32, rect.min.y + sy as f32))
    };

    let draw_red_marker = |sp: Pos2| {
        let red_fill = Color32::from_rgb(245, 55, 55);
        let red_cross = Stroke::new(1.6, Color32::from_rgb(255, 235, 235));
        let dark_ring = Stroke::new(1.3, Color32::from_rgb(20, 12, 12));
        painter.circle_filled(sp, 5.2, red_fill);
        painter.circle_stroke(sp, 5.2, dark_ring);
        painter.line_segment(
            [
                Pos2::new(sp.x - 2.6, sp.y - 2.6),
                Pos2::new(sp.x + 2.6, sp.y + 2.6),
            ],
            red_cross,
        );
        painter.line_segment(
            [
                Pos2::new(sp.x - 2.6, sp.y + 2.6),
                Pos2::new(sp.x + 2.6, sp.y - 2.6),
            ],
            red_cross,
        );
    };

    let active_raw = state
        .edit
        .active_layer_id
        .as_deref()
        .and_then(|id| state.boundaries.iter().find(|b| b.id == id))
        .and_then(|b| b.raw_data.as_ref());
    let selected_ids = state.active_layer_selected_polyline_ids();

    match tool {
        EditTool::UtilitiesRepairSpikes => {
            let Some(raw) = active_raw else {
                return;
            };
            let preview = state.utilities_spikes_preview(
                &selected_ids,
                state.edit.utilities_tool.spikes_max_angle_deg,
            );
            for (eid, indices) in &preview.per_entity_indices {
                let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                    EntitySnapshot::capture_from_raw(
                        raw,
                        crate::state::EditEntityKind::Polyline,
                        *eid,
                    )
                else {
                    continue;
                };
                for &vi in indices {
                    if let Some(sp) = polyline.vertices.get(vi).and_then(|&v| project(v)) {
                        draw_red_marker(sp);
                    }
                }
            }
        }
        EditTool::UtilitiesRepairEmbayed => {
            let Some(raw) = active_raw else {
                return;
            };
            match state.edit.utilities_tool.embayed_mode {
                EmbayedRepairMode::Automatic => {
                    let preview = state.utilities_embayed_auto_preview(&selected_ids);
                    let red_stroke = Stroke::new(3.0, Color32::from_rgb(245, 65, 65));
                    for (eid, regions) in &preview.per_entity_regions {
                        let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                            EntitySnapshot::capture_from_raw(
                                raw,
                                crate::state::EditEntityKind::Polyline,
                                *eid,
                            )
                        else {
                            continue;
                        };
                        for reg in regions {
                            let mut chain = Vec::with_capacity(reg.removed_indices.len() + 2);
                            chain.push(reg.start_idx);
                            chain.extend_from_slice(&reg.removed_indices);
                            chain.push(reg.end_idx);
                            for pair in chain.windows(2) {
                                if let (Some(a), Some(b)) = (
                                    polyline.vertices.get(pair[0]).and_then(|&v| project(v)),
                                    polyline.vertices.get(pair[1]).and_then(|&v| project(v)),
                                ) {
                                    painter.line_segment([a, b], red_stroke);
                                }
                            }
                        }
                    }
                    for (eid, indices) in &preview.per_entity_removed_indices {
                        let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                            EntitySnapshot::capture_from_raw(
                                raw,
                                crate::state::EditEntityKind::Polyline,
                                *eid,
                            )
                        else {
                            continue;
                        };
                        for &vi in indices {
                            if let Some(sp) = polyline.vertices.get(vi).and_then(|&v| project(v)) {
                                draw_red_marker(sp);
                            }
                        }
                    }
                }
                EmbayedRepairMode::Manual => {
                    if let Some(eid) = state.edit.utilities_tool.embayed_manual_entity_id {
                        if let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                            EntitySnapshot::capture_from_raw(
                                raw,
                                crate::state::EditEntityKind::Polyline,
                                eid,
                            )
                        {
                            if let Some((preview_eid, indices)) =
                                state.utilities_embayed_manual_preview_indices()
                            {
                                if preview_eid == eid {
                                    let red_stroke =
                                        Stroke::new(3.0, Color32::from_rgb(245, 65, 65));
                                    if let (Some(s), Some(e)) = (
                                        state.edit.utilities_tool.embayed_manual_start_idx,
                                        state.edit.utilities_tool.embayed_manual_end_idx,
                                    ) {
                                        let mut chain = Vec::with_capacity(indices.len() + 2);
                                        chain.push(s);
                                        chain.extend_from_slice(&indices);
                                        chain.push(e);
                                        for pair in chain.windows(2) {
                                            if let (Some(a), Some(b)) = (
                                                polyline
                                                    .vertices
                                                    .get(pair[0])
                                                    .and_then(|&v| project(v)),
                                                polyline
                                                    .vertices
                                                    .get(pair[1])
                                                    .and_then(|&v| project(v)),
                                            ) {
                                                painter.line_segment([a, b], red_stroke);
                                            }
                                        }
                                    }
                                    for &vi in &indices {
                                        if let Some(sp) =
                                            polyline.vertices.get(vi).and_then(|&v| project(v))
                                        {
                                            draw_red_marker(sp);
                                        }
                                    }
                                }
                            }
                            if let Some(s) = state.edit.utilities_tool.embayed_manual_start_idx {
                                if let Some(sp) = polyline.vertices.get(s).and_then(|&v| project(v))
                                {
                                    painter.circle_filled(sp, 6.0, Color32::from_rgb(50, 225, 95));
                                    painter.circle_stroke(
                                        sp,
                                        6.0,
                                        Stroke::new(1.5, Color32::from_rgb(15, 22, 18)),
                                    );
                                }
                            }
                            if let Some(e) = state.edit.utilities_tool.embayed_manual_end_idx {
                                if let Some(sp) = polyline.vertices.get(e).and_then(|&v| project(v))
                                {
                                    painter.circle_filled(sp, 6.0, Color32::from_rgb(255, 200, 60));
                                    painter.circle_stroke(
                                        sp,
                                        6.0,
                                        Stroke::new(1.5, Color32::from_rgb(22, 18, 12)),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        EditTool::UtilitiesRepairSelfIntersections => {
            if state.edit.utilities_tool.self_intersect_target_id.is_some() {
                if let Some(cand) = state.edit.utilities_tool.active_self_intersect_candidate() {
                    let cyan = Color32::from_rgb(60, 235, 255);
                    let stroke = Stroke::new(3.0, cyan);
                    let n = cand.kept_polygon.vertices.len();
                    let seg_count = cand.kept_polygon.segment_count();
                    for s in 0..seg_count {
                        if let (Some(a), Some(b)) = (
                            project(cand.kept_polygon.vertices[s]),
                            project(cand.kept_polygon.vertices[(s + 1) % n]),
                        ) {
                            painter.line_segment([a, b], stroke);
                        }
                    }
                    if let Some(ip) = project(cand.intersection_point) {
                        let col = Color32::from_rgb(255, 225, 70);
                        painter.circle_filled(ip, 5.5, col);
                        painter.circle_stroke(
                            ip,
                            5.5,
                            Stroke::new(1.5, Color32::from_rgb(18, 20, 24)),
                        );
                        let arm = 9.0;
                        painter.line_segment(
                            [Pos2::new(ip.x - arm, ip.y), Pos2::new(ip.x + arm, ip.y)],
                            Stroke::new(1.4, col),
                        );
                        painter.line_segment(
                            [Pos2::new(ip.x, ip.y - arm), Pos2::new(ip.x, ip.y + arm)],
                            Stroke::new(1.4, col),
                        );
                    }
                }
            }
        }
        EditTool::UtilitiesSmoothBezier => {
            if state.edit.utilities_tool.bezier_output_control_points && !selected_ids.is_empty() {
                let ctrl_pts = state.utilities_smooth_bezier_preview(&selected_ids);
                let fill = Color32::from_rgb(255, 165, 65);
                let stroke = Stroke::new(1.2, Color32::from_rgb(20, 18, 16));
                for pt in ctrl_pts {
                    if let Some(sp) = project(pt) {
                        let r = Rect::from_center_size(sp, EguiVec2::splat(6.5));
                        painter.rect_filled(r, 1.0, fill);
                        painter.rect_stroke(r, 1.0, stroke, egui::StrokeKind::Outside);
                    }
                }
            }
        }
        EditTool::UtilitiesClipToPolygon
        | EditTool::UtilitiesClipSelectionSet
        | EditTool::UtilitiesClipFenceElements
        | EditTool::UtilitiesSetToBoundary
        | EditTool::UtilitiesTrimToBoundary
        | EditTool::UtilitiesExtendToBoundary => {
            let is_clip = matches!(
                tool,
                EditTool::UtilitiesClipToPolygon
                    | EditTool::UtilitiesClipSelectionSet
                    | EditTool::UtilitiesClipFenceElements
            );
            let bnd_ref = if is_clip {
                state.edit.utilities_tool.clip_boundary_ref.as_ref()
            } else {
                state.edit.utilities_tool.set_boundary_ref.as_ref()
            };
            if let Some((lid, eid)) = bnd_ref {
                if let Ok((bnd_poly, opt_bp)) = state.read_visible_boundary_geometry(lid, *eid) {
                    let bnd_col = Color32::from_rgb(0, 255, 224);
                    let bnd_stroke = Stroke::new(3.0, bnd_col);
                    let n = bnd_poly.vertices.len();
                    let seg_count = bnd_poly.segment_count();
                    for s in 0..seg_count {
                        if let (Some(a), Some(b)) = (
                            project(bnd_poly.vertices[s]),
                            project(bnd_poly.vertices[(s + 1) % n]),
                        ) {
                            painter.line_segment([a, b], bnd_stroke);
                        }
                    }
                    if let Some(bp) = opt_bp {
                        let z_ref = bnd_poly.vertices.first().map_or(0.0, |v| v.z);
                        for hole in &bp.holes {
                            let hn = hole.len();
                            if hn < 3 {
                                continue;
                            }
                            for s in 0..hn {
                                let ha = Vec3::new(hole[s].x, hole[s].y, z_ref);
                                let hb =
                                    Vec3::new(hole[(s + 1) % hn].x, hole[(s + 1) % hn].y, z_ref);
                                if let (Some(a), Some(b)) = (project(ha), project(hb)) {
                                    painter.line_segment([a, b], bnd_stroke);
                                }
                            }
                        }
                    }
                }
            }

            if !is_clip && state.edit.utilities_tool.set_boundary_mode == SetBoundaryApplyMode::All
            {
                if let Some(raw) = active_raw {
                    for eid in selected_ids {
                        let Some((_, EntitySnapshot::Polyline { polyline, .. })) =
                            EntitySnapshot::capture_from_raw(
                                raw,
                                crate::state::EditEntityKind::Polyline,
                                eid,
                            )
                        else {
                            continue;
                        };
                        if !polyline.closed && polyline.vertices.len() >= 2 {
                            if let Some(sp) = project(polyline.vertices[0]) {
                                painter.circle_filled(sp, 7.5, Color32::from_rgb(80, 240, 140));
                                painter.circle_stroke(
                                    sp,
                                    7.5,
                                    Stroke::new(1.8, Color32::from_rgb(16, 22, 18)),
                                );
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// Render CAD polygon `Fill Pattern` (solid translucent or scanline hatch) and custom point `Marker`
/// symbols for all visible CAD layers in screen space.
fn draw_cad_fill_and_markers_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    use havex_domain::{CadFillPattern, CadMarkerStyle};

    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());

    for bnd in &state.boundaries {
        if !bnd.visible {
            continue;
        }
        let Some(raw) = bnd.raw_data.as_ref() else {
            continue;
        };

        let layer_rgba = bnd.color;
        let to_c32 = |rgba: [f32; 4], alpha: u8| -> Color32 {
            Color32::from_rgba_unmultiplied(
                (rgba[0].clamp(0.0, 1.0) * 255.0) as u8,
                (rgba[1].clamp(0.0, 1.0) * 255.0) as u8,
                (rgba[2].clamp(0.0, 1.0) * 255.0) as u8,
                alpha,
            )
        };

        // 1. Polygon Fill Patterns (Solid / Hatch45 / Hatch135 / CrossHatch / Horizontal / Vertical)
        for (idx, poly) in raw.strings.polylines.iter().enumerate() {
            if !poly.closed || poly.vertices.len() < 3 {
                continue;
            }
            let poly_id = raw
                .entity_ids
                .polyline_ids
                .get(idx)
                .copied()
                .filter(|&v| v > 0)
                .unwrap_or((idx + 1) as u64);
            if state.selection.is_entity_hidden(
                &bnd.id,
                crate::state::InspectedElementKind::Polygon,
                poly_id,
            ) {
                continue;
            }
            let style = raw.polyline_styles.get(idx).and_then(|s| s.as_ref());
            let Some(fp) = style
                .and_then(|s| s.fill_pattern)
                .filter(|&fp| fp != CadFillPattern::None)
            else {
                continue;
            };
            let rgba = style.and_then(|s| s.color).unwrap_or(layer_rgba);

            let mut screen_pts = Vec::with_capacity(poly.vertices.len());
            let mut all_valid = true;
            for &v in &poly.vertices {
                if let Some((sx, sy)) = state.project_world_to_screen(v, vw, vh) {
                    screen_pts.push(Pos2::new(rect.min.x + sx, rect.min.y + sy));
                } else {
                    all_valid = false;
                    break;
                }
            }
            if !all_valid || screen_pts.len() < 3 {
                continue;
            }
            paint_polygon_fill_pattern(
                &painter,
                &screen_pts,
                fp,
                to_c32(rgba, 72),
                to_c32(rgba, 175),
            );
        }

        // 2. Point Marker Styles (non-Dot symbols rendered crisply in screen space)
        if !raw.point_markers.is_empty() {
            for (idx, &pt) in raw.points.points.iter().enumerate() {
                let pt_id = raw
                    .entity_ids
                    .point_ids
                    .get(idx)
                    .copied()
                    .filter(|&v| v > 0)
                    .unwrap_or((idx + 1) as u64);
                if state.selection.is_entity_hidden(
                    &bnd.id,
                    crate::state::InspectedElementKind::Point,
                    pt_id,
                ) {
                    continue;
                }
                let Some(marker) = raw
                    .point_markers
                    .get(idx)
                    .copied()
                    .flatten()
                    .filter(|&m| m != CadMarkerStyle::Dot)
                else {
                    continue;
                };
                let Some((sx, sy)) = state.project_world_to_screen(pt, vw, vh) else {
                    continue;
                };
                let pos = Pos2::new(rect.min.x + sx, rect.min.y + sy);
                if !rect.contains(pos) {
                    continue;
                }
                let rgba = raw
                    .point_colors
                    .get(idx)
                    .copied()
                    .flatten()
                    .unwrap_or(layer_rgba);
                let col = to_c32(rgba, 240);
                paint_cad_point_marker(&painter, pos, marker, col);
            }
        }
    }
}

/// Paint a screen-space fill or hatch pattern inside an arbitrary (convex or concave) polygon.
fn paint_polygon_fill_pattern(
    painter: &egui::Painter,
    pts: &[Pos2],
    pattern: havex_domain::CadFillPattern,
    fill_col: Color32,
    hatch_col: Color32,
) {
    use havex_domain::CadFillPattern;
    if pts.len() < 3 {
        return;
    }

    // Scanline helper in an arbitrary rotated 2D frame (angle_rad = 0 -> horizontal lines).
    let paint_scanlines = |angle_rad: f32, spacing: f32, stroke: Stroke| {
        let (sin_a, cos_a) = angle_rad.sin_cos();
        let rot =
            |p: Pos2| -> (f32, f32) { (p.x * cos_a + p.y * sin_a, -p.x * sin_a + p.y * cos_a) };
        let inv =
            |u: f32, v: f32| -> Pos2 { Pos2::new(u * cos_a - v * sin_a, u * sin_a + v * cos_a) };

        let rpts: Vec<(f32, f32)> = pts.iter().map(|&p| rot(p)).collect();
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for &(_, v) in &rpts {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
        if !min_v.is_finite() || !max_v.is_finite() || max_v - min_v < 1.0 {
            return;
        }

        // Cap scanline count to keep frame time fast even when zoomed way in.
        let step = spacing.max((max_v - min_v) / 220.0);
        let mut v = (min_v / step).ceil() * step;
        let mut xs = Vec::with_capacity(16);
        let n = rpts.len();
        while v < max_v {
            xs.clear();
            for i in 0..n {
                let (x0, y0) = rpts[i];
                let (x1, y1) = rpts[(i + 1) % n];
                if (y0 <= v && y1 > v) || (y1 <= v && y0 > v) {
                    let t = (v - y0) / (y1 - y0);
                    xs.push(x0 + t * (x1 - x0));
                }
            }
            xs.sort_by(f32::total_cmp);
            for pair in xs.as_chunks::<2>().0 {
                if pair[1] - pair[0] > 0.5 {
                    painter.line_segment([inv(pair[0], v), inv(pair[1], v)], stroke);
                }
            }
            v += step;
        }
    };

    match pattern {
        CadFillPattern::None => {}
        CadFillPattern::Solid => {
            // Subtle horizontal fill bands work cleanly for both convex and concave polygons.
            paint_scanlines(0.0, 2.0, Stroke::new(2.2, fill_col));
        }
        CadFillPattern::Horizontal => {
            paint_scanlines(0.0, 7.0, Stroke::new(1.1, hatch_col));
        }
        CadFillPattern::Vertical => {
            paint_scanlines(
                std::f32::consts::FRAC_PI_2,
                7.0,
                Stroke::new(1.1, hatch_col),
            );
        }
        CadFillPattern::Hatch45 => {
            paint_scanlines(
                std::f32::consts::FRAC_PI_4,
                7.5,
                Stroke::new(1.1, hatch_col),
            );
        }
        CadFillPattern::Hatch135 => {
            paint_scanlines(
                -std::f32::consts::FRAC_PI_4,
                7.5,
                Stroke::new(1.1, hatch_col),
            );
        }
        CadFillPattern::CrossHatch => {
            paint_scanlines(
                std::f32::consts::FRAC_PI_4,
                8.5,
                Stroke::new(1.0, hatch_col),
            );
            paint_scanlines(
                -std::f32::consts::FRAC_PI_4,
                8.5,
                Stroke::new(1.0, hatch_col),
            );
        }
    }
}

fn paint_cad_point_marker(
    painter: &egui::Painter,
    c: Pos2,
    marker: havex_domain::CadMarkerStyle,
    col: Color32,
) {
    use havex_domain::CadMarkerStyle;
    let r = 4.5_f32;
    let st = Stroke::new(1.5, col);
    match marker {
        CadMarkerStyle::Dot => {
            painter.circle_filled(c, 2.5, col);
        }
        CadMarkerStyle::Plus => {
            painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], st);
            painter.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r)], st);
        }
        CadMarkerStyle::Cross => {
            let d = r * 0.82;
            painter.line_segment(
                [Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)],
                st,
            );
            painter.line_segment(
                [Pos2::new(c.x - d, c.y + d), Pos2::new(c.x + d, c.y - d)],
                st,
            );
        }
        CadMarkerStyle::Square => {
            painter.rect_stroke(
                Rect::from_center_size(c, egui::vec2(r * 1.8, r * 1.8)),
                0.0,
                st,
                egui::StrokeKind::Middle,
            );
        }
        CadMarkerStyle::Diamond => {
            let pts = [
                Pos2::new(c.x, c.y - r),
                Pos2::new(c.x + r, c.y),
                Pos2::new(c.x, c.y + r),
                Pos2::new(c.x - r, c.y),
                Pos2::new(c.x, c.y - r),
            ];
            painter.add(egui::Shape::line(pts.to_vec(), st));
        }
        CadMarkerStyle::Triangle => {
            let pts = [
                Pos2::new(c.x, c.y - r),
                Pos2::new(c.x + r * 0.9, c.y + r * 0.75),
                Pos2::new(c.x - r * 0.9, c.y + r * 0.75),
                Pos2::new(c.x, c.y - r),
            ];
            painter.add(egui::Shape::line(pts.to_vec(), st));
        }
        CadMarkerStyle::Circle => {
            painter.circle_stroke(c, r, st);
        }
    }
}

/// Render live 3D drawing preview (picked points, rubber-band shape, banner) for `Home › Draw`.
fn draw_home_draw_preview_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    if state.interaction_mode != InteractionMode::Draw {
        return;
    }
    let Some(tool) = state.draw.active_tool else {
        return;
    };

    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());

    let preview_col = state
        .draw
        .active_attributes
        .color
        .map(|c| {
            Color32::from_rgb(
                (c[0].clamp(0.0, 1.0) * 255.0) as u8,
                (c[1].clamp(0.0, 1.0) * 255.0) as u8,
                (c[2].clamp(0.0, 1.0) * 255.0) as u8,
            )
        })
        .unwrap_or(Color32::from_rgb(76, 206, 255));

    // Paint preview polylines
    for poly in state.compute_draw_preview_polylines() {
        let mut pts = Vec::with_capacity(poly.vertices.len() + 1);
        for &v in &poly.vertices {
            if let Some((sx, sy)) = state.project_world_to_screen(v, vw, vh) {
                pts.push(Pos2::new(rect.min.x + sx, rect.min.y + sy));
            }
        }
        if pts.len() >= 2 {
            if poly.closed {
                if let Some(&first) = pts.first() {
                    pts.push(first);
                }
            }
            painter.add(egui::Shape::line(pts, Stroke::new(2.0, preview_col)));
        }
    }

    // Paint picked vertex markers
    for &pt in &state.draw.picked_points {
        if let Some((sx, sy)) = state.project_world_to_screen(pt, vw, vh) {
            let p = Pos2::new(rect.min.x + sx, rect.min.y + sy);
            painter.rect_filled(
                Rect::from_center_size(p, egui::vec2(6.0, 6.0)),
                0.0,
                Color32::from_rgb(82, 182, 248),
            );
            painter.rect_stroke(
                Rect::from_center_size(p, egui::vec2(6.0, 6.0)),
                0.0,
                Stroke::new(1.0, Color32::WHITE),
                egui::StrokeKind::Outside,
            );
        }
    }

    // Paint top status banner
    let banner = format!(
        "DRAW {}: {}",
        tool.label().to_uppercase(),
        tool.prompt(state.draw.picked_points.len())
    );
    let pos = Pos2::new(rect.center().x, rect.min.y + 18.0);
    let galley = painter.layout_no_wrap(
        banner,
        theme::font_ui_medium(12.5),
        Color32::from_rgb(130, 218, 255),
    );
    let bg_rect = Rect::from_center_size(pos, galley.size() + egui::vec2(16.0, 8.0));
    painter.rect_filled(
        bg_rect,
        4.0,
        Color32::from_rgba_unmultiplied(12, 20, 28, 220),
    );
    painter.rect_stroke(
        bg_rect,
        4.0,
        Stroke::new(1.1, Color32::from_rgb(82, 182, 248)),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(pos.x - galley.size().x * 0.5, pos.y - galley.size().y * 0.5),
        galley,
        Color32::from_rgb(130, 218, 255),
    );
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
