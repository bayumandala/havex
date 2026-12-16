use crate::state::{AppState, InteractionMode};
use egui::{Color32, FontId, Pos2, Rect, Sense, Stroke, TextureId, Vec2 as EguiVec2};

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
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(18, 22, 28));
    }

    // 2. Camera64 orbit / pan / zoom controls (full f64).
    let delta = response.drag_delta();
    let shift_held = ui.input(|i| i.modifiers.shift);
    let is_navigate = state.interaction_mode == InteractionMode::Navigate;

    if response.dragged_by(egui::PointerButton::Middle)
        || (response.dragged_by(egui::PointerButton::Primary) && shift_held)
    {
        state.camera.pan_screen(
            f64::from(delta.x),
            f64::from(delta.y),
            f64::from(rect.height()),
        );
    } else if response.dragged_by(egui::PointerButton::Secondary)
        || (response.dragged_by(egui::PointerButton::Primary) && is_navigate && !shift_held)
    {
        const ORBIT_SENSITIVITY: f64 = 0.006;
        state.camera.orbit(
            -f64::from(delta.x) * ORBIT_SENSITIVITY,
            f64::from(delta.y) * ORBIT_SENSITIVITY,
        );
    }

    if response.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.01 {
            let factor = (1.0 - f64::from(scroll_y) * 0.0015).clamp(0.25, 4.0);
            state.camera.zoom(factor);
        }
    }

    // 3. Exact f64 CPU raycast picking on hover & click (never reads f32 GPU depth buffer).
    if let Some(pointer_pos) = response.hover_pos() {
        if rect.contains(pointer_pos) {
            let sx = f64::from(pointer_pos.x - rect.min.x);
            let sy = f64::from(pointer_pos.y - rect.min.y);
            let vw = f64::from(rect.width());
            let vh = f64::from(rect.height());

            match state.pick_screen_f64(sx, sy, vw, vh) {
                Ok(hit) => {
                    state.hover_pick = hit.clone();
                    if response.clicked_by(egui::PointerButton::Primary) {
                        if let Some(pick) = hit {
                            match state.interaction_mode.clone() {
                                InteractionMode::Navigate => {
                                    state.last_click_pick = Some(pick);
                                }
                                InteractionMode::Measure3D => {
                                    state.record_measure_point(pick.point);
                                }
                                InteractionMode::PickBoundary { target_surface_id } => {
                                    if let Err(err) = state.pick_boundary_for_surface(
                                        &target_surface_id,
                                        pick.point.xy(),
                                    ) {
                                        state.last_error = Some(err.to_string());
                                    }
                                }
                                InteractionMode::DrawSectionLine
                                | InteractionMode::DrawSectionPolyline => {
                                    state.record_section_point(pick.point, true);
                                }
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
        }
    }

    if ui.input(|i| i.key_pressed(egui::Key::Escape))
        && matches!(
            state.interaction_mode,
            InteractionMode::DrawSectionLine | InteractionMode::DrawSectionPolyline
        )
    {
        state.interaction_mode = InteractionMode::Navigate;
        state.status_message = "Exited section drawing mode.".to_string();
    }

    // 4. Draw 3D measurement markers & cross-section cut-line preview projected from f64 world space.
    draw_measure_overlay(ui, state, rect);
    draw_section_overlay(ui, state, rect);

    // 5. Draw compact top-left performance & telemetry HUD.
    draw_stats_hud(ui, state, rect);

    ViewportFrameOutput {
        physical_width,
        physical_height,
        aspect: f64::from(logical_w) / f64::from(logical_h),
    }
}

fn draw_measure_overlay(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let painter = ui.painter_at(rect);
    let vw = f64::from(rect.width());
    let vh = f64::from(rect.height());

    let p1_screen = state
        .measure_start
        .and_then(|p| state.project_world_to_screen(p, vw, vh))
        .map(|(x, y)| Pos2::new(rect.min.x + x, rect.min.y + y));

    let p2_screen = state
        .measure_end
        .and_then(|p| state.project_world_to_screen(p, vw, vh))
        .map(|(x, y)| Pos2::new(rect.min.x + x, rect.min.y + y));

    let accent = Color32::from_rgb(255, 232, 48);
    if let (Some(a), Some(b)) = (p1_screen, p2_screen) {
        painter.line_segment([a, b], Stroke::new(2.0, accent));
    }
    if let Some(a) = p1_screen {
        painter.circle_filled(a, 5.0, accent);
        painter.circle_stroke(a, 5.0, Stroke::new(1.5, Color32::BLACK));
        painter.text(
            a + EguiVec2::new(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            "P1",
            FontId::monospace(12.0),
            accent,
        );
    }
    if let Some(b) = p2_screen {
        painter.circle_filled(b, 5.0, accent);
        painter.circle_stroke(b, 5.0, Stroke::new(1.5, Color32::BLACK));
        painter.text(
            b + EguiVec2::new(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            "P2",
            FontId::monospace(12.0),
            accent,
        );
    }

    if let Some(res) = state.measure_result {
        let grade_str = match res.slope_percent {
            Some(pct) => format!("{pct:+.2}% ({:.2}°)", res.slope_deg),
            None => format!("Vertical ({:.2}°)", res.slope_deg),
        };
        let text = format!(
            "3D: {:.3} m | 2D: {:.3} m | dZ: {:+.3} m | Grade: {grade_str}",
            res.distance_3d, res.distance_2d, res.delta_z
        );
        let anchor = match (p1_screen, p2_screen) {
            (Some(a), Some(b)) => Pos2::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y) - 14.0),
            _ => Pos2::new(rect.center().x, rect.min.y + 42.0),
        };
        let galley = painter.layout_no_wrap(text, FontId::monospace(12.0), accent);
        let bg_rect = Rect::from_center_size(anchor, galley.size() + EguiVec2::new(12.0, 6.0));
        painter.rect_filled(bg_rect, 4.0, Color32::from_black_alpha(190));
        painter.galley(bg_rect.min + EguiVec2::new(6.0, 3.0), galley, accent);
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
            FontId::monospace(11.0),
            cyan,
        );
    }
}

fn draw_stats_hud(ui: &egui::Ui, state: &AppState, rect: Rect) {
    let painter = ui.painter_at(rect);
    let mode_label = match &state.interaction_mode {
        InteractionMode::Navigate => "Navigate",
        InteractionMode::Measure3D => "Measure 3D",
        InteractionMode::PickBoundary { .. } => "Pick Boundary",
        InteractionMode::DrawSectionLine => "Section Line",
        InteractionMode::DrawSectionPolyline => "Section Polyline",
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
        FontId::monospace(11.5),
        Color32::from_rgb(228, 236, 245),
    );
    let pos = Pos2::new(rect.min.x + 10.0, rect.min.y + 10.0);
    let bg = Rect::from_min_size(pos, galley.size() + EguiVec2::new(12.0, 8.0));
    painter.rect_filled(bg, 4.0, Color32::from_black_alpha(170));
    painter.galley(
        pos + EguiVec2::new(6.0, 4.0),
        galley,
        Color32::from_rgb(228, 236, 245),
    );
}
