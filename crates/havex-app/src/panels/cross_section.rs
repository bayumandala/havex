//! Custom `egui::Painter` 2D Cross-Section panel (Milestone 5.2).
//!
//! Strictly avoids `egui_plot` (`DEC-011`) to guarantee locked `1:1` engineering aspect ratio,
//! explicit vertical exaggeration (`1x`, `2x`, `5x`, custom), dynamic chainage/elevation grid,
//! 2D pan/zoom, `(chainage, E, N, Z)` crosshair inspection, Cut/Fill zone hatching,
//! coal seam `Roof`/`Floor` polygons, and seam thickness annotations.

use crate::state::{AppState, InteractionMode, SectionDisplayData, SectionView2D};
use crate::theme;
use egui::{Align2, Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, Vec2 as EguiVec2};
use havex_geom::{SeamSectionProfile, SurfaceSectionProfile};

const LEFT_MARGIN: f32 = 64.0;
const RIGHT_MARGIN: f32 = 16.0;
const TOP_MARGIN: f32 = 14.0;
const BOTTOM_MARGIN: f32 = 34.0;

/// Exact `f64` 2D world-to-screen transform for the Cross-Section plot area.
#[derive(Debug, Clone, Copy)]
pub struct SectionTransform2D {
    pub plot_rect: Rect,
    pub center_chainage: f64,
    pub center_z: f64,
    pub px_per_meter_x: f64,
    pub px_per_meter_z: f64,
}

impl SectionTransform2D {
    pub fn from_view(plot_rect: Rect, view: &SectionView2D) -> Self {
        let px_x = view.px_per_meter_x.clamp(1e-4, 1e5);
        let px_z = (px_x * view.effective_ve()).clamp(1e-4, 1e6);
        Self {
            plot_rect,
            center_chainage: view.center_chainage,
            center_z: view.center_z,
            px_per_meter_x: px_x,
            px_per_meter_z: px_z,
        }
    }

    #[inline]
    pub fn world_to_screen(&self, chainage: f64, z: f64) -> Pos2 {
        let cx = f64::from(self.plot_rect.center().x);
        let cy = f64::from(self.plot_rect.center().y);
        let sx = cx + (chainage - self.center_chainage) * self.px_per_meter_x;
        let sy = cy - (z - self.center_z) * self.px_per_meter_z;
        Pos2::new(sx as f32, sy as f32)
    }

    #[inline]
    pub fn screen_to_world(&self, pos: Pos2) -> (f64, f64) {
        let cx = f64::from(self.plot_rect.center().x);
        let cy = f64::from(self.plot_rect.center().y);
        let chainage = self.center_chainage + (f64::from(pos.x) - cx) / self.px_per_meter_x;
        let z = self.center_z - (f64::from(pos.y) - cy) / self.px_per_meter_z;
        (chainage, z)
    }

    /// Visible `(min_chainage, max_chainage, min_z, max_z)` bounds of the plot area.
    pub fn visible_bounds(&self) -> (f64, f64, f64, f64) {
        let (c_min, z_max) = self.screen_to_world(self.plot_rect.min);
        let (c_max, z_min) = self.screen_to_world(self.plot_rect.max);
        (
            c_min.min(c_max),
            c_min.max(c_max),
            z_min.min(z_max),
            z_min.max(z_max),
        )
    }
}

/// Compute a clean engineering grid interval (`1, 2, 5 * 10^n`) for `span_m` and `target_ticks`.
pub fn nice_grid_step(span_m: f64, target_ticks: f64) -> f64 {
    if !span_m.is_finite() || span_m <= 0.0 || !target_ticks.is_finite() || target_ticks <= 0.0 {
        return 10.0;
    }
    let raw = span_m / target_ticks;
    let exp = raw.log10().floor();
    let mag = 10.0_f64.powf(exp);
    let norm = raw / mag;
    let mult = if norm <= 1.5 {
        1.0
    } else if norm <= 3.5 {
        2.0
    } else if norm <= 7.5 {
        5.0
    } else {
        10.0
    };
    (mult * mag).max(1e-6)
}

/// Render the interactive Cross-Section 2D panel (controls + custom `egui::Painter` canvas).
pub fn show_cross_section_panel(ui: &mut egui::Ui, state: &mut AppState) {
    draw_controls_header(ui, state);
    ui.separator();

    let available = ui.available_size();
    let canvas_w = available.x.max(120.0);
    let canvas_h = available.y.max(120.0);

    let (canvas_rect, response) =
        ui.allocate_exact_size(EguiVec2::new(canvas_w, canvas_h), Sense::click_and_drag());

    let plot_rect = Rect::from_min_max(
        Pos2::new(
            canvas_rect.min.x + LEFT_MARGIN,
            canvas_rect.min.y + TOP_MARGIN,
        ),
        Pos2::new(
            (canvas_rect.max.x - RIGHT_MARGIN).max(canvas_rect.min.x + LEFT_MARGIN + 32.0),
            (canvas_rect.max.y - BOTTOM_MARGIN).max(canvas_rect.min.y + TOP_MARGIN + 32.0),
        ),
    );

    if state.section.needs_fit_view {
        if let Some(ref disp) = state.section.display {
            state.section.view.fit_to_result(
                &disp.result,
                &disp.extra_profiles,
                f64::from(plot_rect.width()),
                f64::from(plot_rect.height()),
            );
        }
        state.section.needs_fit_view = false;
    }

    // Interactive 2D pan & zoom anchored at cursor position.
    handle_canvas_pan_zoom(ui, &response, plot_rect, &mut state.section.view);

    let transform = SectionTransform2D::from_view(plot_rect, &state.section.view);

    // Background & plot frame.
    let painter = ui.painter_at(canvas_rect);
    painter.rect_filled(canvas_rect, 0.0, Color32::from_rgb(16, 20, 26));
    painter.rect_filled(plot_rect, 0.0, Color32::from_rgb(20, 25, 33));

    if state.section.view.show_grid {
        draw_grid_and_axes(
            &painter,
            canvas_rect,
            &transform,
            &state.project_settings.units,
        );
    } else {
        painter.rect_stroke(
            plot_rect,
            0.0,
            Stroke::new(1.0, Color32::from_rgb(72, 84, 98)),
            egui::StrokeKind::Inside,
        );
    }

    let plot_painter = ui.painter_at(plot_rect);

    if let Some(ref disp) = state.section.display {
        let units = state.project_settings.units.clone();
        draw_section_content(&plot_painter, &transform, disp, &state.section.view, state);
        draw_hover_crosshair(
            &plot_painter,
            &painter,
            &response,
            &transform,
            disp,
            &units,
            &mut state.section.crosshair_chainage,
        );
        draw_legend_badge(&plot_painter, plot_rect, disp, &state.section.view);
    } else {
        let msg = if state.section.draft_points.is_empty() {
            "Use 'Draw Line' or 'Draw Polyline' to cut a cross-section directly in Viewport 3D."
        } else {
            "Drafting section in Viewport 3D... Right-click or click 'Finish & Slice' to slice."
        };
        plot_painter.text(
            plot_rect.center(),
            Align2::CENTER_CENTER,
            msg,
            theme::font_ui(13.0),
            theme::TEXT_SECONDARY,
        );
    }
}

fn draw_controls_header(ui: &mut egui::Ui, state: &mut AppState) {
    let mut trigger_slice = false;
    let mut trigger_fit = false;
    let mut trigger_clear = false;
    let mut add_seam = false;
    let mut remove_seam_idx: Option<usize> = None;

    ui.horizontal_wrapped(|ui| {
        let line_active = state.interaction_mode == InteractionMode::DrawSectionLine;
        if ui.selectable_label(line_active, "Draw Line").clicked() {
            state.section.draft_points.clear();
            state.interaction_mode = InteractionMode::DrawSectionLine;
            state.status_message =
                "Section Line: click start and end point in Viewport 3D.".to_string();
        }

        let poly_active = state.interaction_mode == InteractionMode::DrawSectionPolyline;
        if ui.selectable_label(poly_active, "Draw Polyline").clicked() {
            state.section.draft_points.clear();
            state.interaction_mode = InteractionMode::DrawSectionPolyline;
            state.status_message =
                "Section Polyline: click vertices in Viewport 3D, then right-click or click Finish."
                    .to_string();
        }

        if state.section.draft_points.len() >= 2
            && state.interaction_mode == InteractionMode::DrawSectionPolyline
            && ui.button("Finish & Slice").clicked()
        {
            if let Err(err) = state.finalize_section_draft(true) {
                state.last_error = Some(err.to_string());
            } else {
                state.interaction_mode = InteractionMode::Navigate;
            }
        }

        if state.section.active_line.is_some() && ui.button("Re-Slice").clicked() {
            trigger_slice = true;
        }
        if (state.section.active_line.is_some() || !state.section.draft_points.is_empty())
            && ui.button("Clear").clicked()
        {
            trigger_clear = true;
        }

        ui.separator();

        // Locked 1:1 & explicit Vertical Exaggeration presets + custom value.
        let mut lock_1_to_1 = state.section.view.lock_1_to_1;
        if ui.checkbox(&mut lock_1_to_1, "Lock 1:1").changed() {
            state.section.view.lock_1_to_1 = lock_1_to_1;
            if lock_1_to_1 {
                state.section.view.vertical_exaggeration = 1.0;
                state.section.view.custom_ve_text = "1.00".to_string();
            }
        }

        ui.label("VE:");
        for (label, preset) in [("1x", 1.0_f64), ("2x", 2.0_f64), ("5x", 5.0_f64)] {
            let selected = (state.section.view.effective_ve() - preset).abs() <= 1e-6;
            if ui.selectable_label(selected, label).clicked() {
                let _ = state.section.view.set_vertical_exaggeration(preset);
            }
        }

        let ve_resp = ui.add(
            egui::TextEdit::singleline(&mut state.section.view.custom_ve_text)
                .desired_width(44.0)
                .hint_text("VE"),
        );
        if ve_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            match state.section.view.custom_ve_text.trim().parse::<f64>() {
                Ok(val) => {
                    if let Err(err) = state.section.view.set_vertical_exaggeration(val) {
                        state.last_error = Some(err.to_string());
                    }
                }
                Err(_) => {
                    state.last_error =
                        Some("Invalid custom vertical exaggeration value".to_string());
                }
            }
        }
        if ui.small_button("Apply VE").clicked() {
            match state.section.view.custom_ve_text.trim().parse::<f64>() {
                Ok(val) => {
                    if let Err(err) = state.section.view.set_vertical_exaggeration(val) {
                        state.last_error = Some(err.to_string());
                    }
                }
                Err(_) => {
                    state.last_error =
                        Some("Invalid custom vertical exaggeration value".to_string());
                }
            }
        }

        ui.separator();
        ui.checkbox(&mut state.section.view.show_grid, "Grid");
        ui.checkbox(&mut state.section.view.show_cut_fill_hatch, "Cut/Fill");
        ui.checkbox(&mut state.section.view.show_seam_annotations, "Seam Labels");
        if ui.button("Fit View").clicked() {
            trigger_fit = true;
        }
    });

    // Surface & Seam assignment row (collapsible to keep plot area generous).
    let surf_options: Vec<(String, String)> = state
        .surfaces
        .iter()
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();

    egui::CollapsingHeader::new("Section Surfaces & Seams")
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Topo:");
                surface_combo(
                    ui,
                    "sec_topo_combo",
                    &mut state.section.topo_layer_id,
                    &surf_options,
                );
                ui.label("Pit Base:");
                surface_combo(
                    ui,
                    "sec_base_combo",
                    &mut state.section.pit_base_layer_id,
                    &surf_options,
                );
                if ui.small_button("+ Add Seam").clicked() {
                    add_seam = true;
                }
            });

            let mut move_up_idx: Option<usize> = None;
            let mut move_down_idx: Option<usize> = None;
            let seam_len = state.section.seams.len();
            for (idx, seam) in state.section.seams.iter_mut().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut seam.name).desired_width(84.0));
                    ui.label("Roof:");
                    surface_combo(
                        ui,
                        &format!("sec_seam_roof_{idx}"),
                        &mut seam.roof_layer_id,
                        &surf_options,
                    );
                    ui.label("Floor:");
                    surface_combo(
                        ui,
                        &format!("sec_seam_floor_{idx}"),
                        &mut seam.floor_layer_id,
                        &surf_options,
                    );
                    if idx > 0 && ui.small_button("↑").clicked() {
                        move_up_idx = Some(idx);
                    }
                    if idx + 1 < seam_len && ui.small_button("↓").clicked() {
                        move_down_idx = Some(idx);
                    }
                    if ui.small_button("×").clicked() {
                        remove_seam_idx = Some(idx);
                    }
                });
            }
            if let Some(i) = move_up_idx {
                state.section.seams.swap(i - 1, i);
            }
            if let Some(i) = move_down_idx {
                state.section.seams.swap(i, i + 1);
            }
        });

    if add_seam {
        state.add_section_seam_row();
    }
    if let Some(idx) = remove_seam_idx {
        if idx < state.section.seams.len() {
            state.section.seams.remove(idx);
        }
    }
    if trigger_clear {
        state.clear_section();
        if matches!(
            state.interaction_mode,
            InteractionMode::DrawSectionLine | InteractionMode::DrawSectionPolyline
        ) {
            state.interaction_mode = InteractionMode::Navigate;
        }
    }
    if trigger_slice {
        if let Err(err) = state.dispatch_slice_section() {
            state.last_error = Some(err.to_string());
        }
    }
    if trigger_fit {
        state.section.needs_fit_view = true;
    }
}

fn surface_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    selected: &mut Option<String>,
    options: &[(String, String)],
) {
    let label = selected
        .as_deref()
        .and_then(|sid| options.iter().find(|(id, _)| id == sid))
        .map(|(_, n)| n.as_str())
        .unwrap_or("(None)");
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(label)
        .width(120.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, "(None)");
            for (id, name) in options {
                ui.selectable_value(selected, Some(id.clone()), name);
            }
        });
}

fn handle_canvas_pan_zoom(
    ui: &egui::Ui,
    response: &egui::Response,
    plot_rect: Rect,
    view: &mut SectionView2D,
) {
    if response.dragged_by(egui::PointerButton::Primary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        let d = response.drag_delta();
        let px_x = view.px_per_meter_x.max(1e-4);
        let px_z = view.px_per_meter_z().max(1e-4);
        view.center_chainage -= f64::from(d.x) / px_x;
        view.center_z += f64::from(d.y) / px_z;
    }

    if response.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.01 {
            let factor = (1.0 + f64::from(scroll_y) * 0.002).clamp(0.25, 4.0);
            if let Some(hover) = response.hover_pos() {
                let before = SectionTransform2D::from_view(plot_rect, view).screen_to_world(hover);
                view.px_per_meter_x = (view.px_per_meter_x * factor).clamp(1e-4, 1e5);
                let after = SectionTransform2D::from_view(plot_rect, view).screen_to_world(hover);
                view.center_chainage += before.0 - after.0;
                view.center_z += before.1 - after.1;
            } else {
                view.px_per_meter_x = (view.px_per_meter_x * factor).clamp(1e-4, 1e5);
            }
        }
    }
}

fn draw_grid_and_axes(
    painter: &Painter,
    canvas_rect: Rect,
    transform: &SectionTransform2D,
    units: &havex_domain::UnitSettings,
) {
    let plot_rect = transform.plot_rect;
    let (c_min, c_max, z_min, z_max) = transform.visible_bounds();

    let target_x_ticks = (f64::from(plot_rect.width()) / 90.0).clamp(3.0, 14.0);
    let target_z_ticks = (f64::from(plot_rect.height()) / 48.0).clamp(3.0, 12.0);
    let step_c_disp = nice_grid_step(units.length_from_m(c_max - c_min), target_x_ticks);
    let step_z_disp = nice_grid_step(units.length_from_m(z_max - z_min), target_z_ticks);
    let step_c = units.length_to_m(step_c_disp);
    let step_z = units.length_to_m(step_z_disp);

    let grid_stroke = Stroke::new(1.0, Color32::from_rgb(36, 44, 56));
    let axis_text = theme::TEXT_SECONDARY;
    let font = theme::font_mono(theme::SIZE_MICRO);

    // Vertical chainage grid lines & bottom labels.
    let c_start = (c_min / step_c).floor() * step_c;
    let mut c = c_start;
    let mut guard = 0usize;
    while c <= c_max + step_c * 0.5 && guard < 200 {
        let sx = transform.world_to_screen(c, z_min).x;
        if sx >= plot_rect.min.x - 1.0 && sx <= plot_rect.max.x + 1.0 {
            painter.line_segment(
                [
                    Pos2::new(sx, plot_rect.min.y),
                    Pos2::new(sx, plot_rect.max.y),
                ],
                grid_stroke,
            );
            let label = format_axis_val(units.length_from_m(c), step_c_disp);
            painter.text(
                Pos2::new(sx, plot_rect.max.y + 4.0),
                Align2::CENTER_TOP,
                label,
                font.clone(),
                axis_text,
            );
        }
        c += step_c;
        guard += 1;
    }

    // Horizontal elevation Z grid lines & left labels.
    let z_start = (z_min / step_z).floor() * step_z;
    let mut z = z_start;
    guard = 0;
    while z <= z_max + step_z * 0.5 && guard < 200 {
        let sy = transform.world_to_screen(c_min, z).y;
        if sy >= plot_rect.min.y - 1.0 && sy <= plot_rect.max.y + 1.0 {
            painter.line_segment(
                [
                    Pos2::new(plot_rect.min.x, sy),
                    Pos2::new(plot_rect.max.x, sy),
                ],
                grid_stroke,
            );
            let label = format_axis_val(units.length_from_m(z), step_z_disp);
            painter.text(
                Pos2::new(plot_rect.min.x - 6.0, sy),
                Align2::RIGHT_CENTER,
                label,
                font.clone(),
                axis_text,
            );
        }
        z += step_z;
        guard += 1;
    }

    // Axis titles & plot border.
    painter.rect_stroke(
        plot_rect,
        0.0,
        Stroke::new(1.0, Color32::from_rgb(76, 88, 104)),
        egui::StrokeKind::Inside,
    );
    let lu = units.length.symbol();
    let (_, _, az) = units.axis_labels.labels();
    painter.text(
        Pos2::new(plot_rect.center().x, canvas_rect.max.y - 3.0),
        Align2::CENTER_BOTTOM,
        format!("Chainage ({lu})"),
        theme::font_ui_medium(theme::SIZE_MICRO),
        theme::TEXT_MUTED,
    );
    painter.text(
        Pos2::new(canvas_rect.min.x + 6.0, plot_rect.min.y + 2.0),
        Align2::LEFT_TOP,
        format!("{az} ({lu})"),
        theme::font_ui_medium(theme::SIZE_MICRO),
        theme::TEXT_MUTED,
    );
}

fn format_axis_val(val: f64, step: f64) -> String {
    let clean = if val.abs() < step * 1e-6 { 0.0 } else { val };
    if step >= 1.0 {
        format!("{clean:.0}")
    } else if step >= 0.1 {
        format!("{clean:.1}")
    } else {
        format!("{clean:.2}")
    }
}

fn draw_section_content(
    painter: &Painter,
    transform: &SectionTransform2D,
    disp: &SectionDisplayData,
    view: &SectionView2D,
    state: &AppState,
) {
    let res = &disp.result;

    // 1. Polyline bend station markers (when multi-segment polyline).
    let vertex_ch = res.line.vertex_chainages();
    if vertex_ch.len() > 2 {
        let bend_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 210, 235, 90));
        for (vi, &ch) in vertex_ch
            .iter()
            .enumerate()
            .skip(1)
            .take(vertex_ch.len() - 2)
        {
            let sx = transform.world_to_screen(ch, transform.center_z).x;
            painter.line_segment(
                [
                    Pos2::new(sx, transform.plot_rect.min.y),
                    Pos2::new(sx, transform.plot_rect.max.y),
                ],
                bend_stroke,
            );
            painter.text(
                Pos2::new(sx + 3.0, transform.plot_rect.min.y + 4.0),
                Align2::LEFT_TOP,
                format!("V{vi} ({ch:.1}m)"),
                theme::font_mono(theme::SIZE_MICRO),
                Color32::from_rgb(135, 215, 240),
            );
        }
    }

    // 2. Cut / Fill zone hatching between Topo and Pit Base.
    if view.show_cut_fill_hatch {
        if let (Some(ref topo), Some(ref base)) = (&res.topo, &res.pit_base) {
            draw_cut_fill_zones(painter, transform, topo, base);
        }
    }

    // 3. Coal seam Roof/Floor filled polygons & thickness annotations.
    for (idx, seam) in res.seams.iter().enumerate() {
        let color_f = state
            .section
            .seams
            .iter()
            .find(|s| {
                s.name == seam.name && s.roof_layer_id.is_some() && s.floor_layer_id.is_some()
            })
            .or_else(|| state.section.seams.get(idx))
            .map_or([0.20, 0.22, 0.26, 0.85], |s| s.color);
        let fill = rgba_f32_to_color32(color_f, 185);
        let stroke_col = Color32::from_rgb(235, 195, 85);
        draw_seam_profile(
            painter,
            transform,
            seam,
            fill,
            stroke_col,
            view.show_seam_annotations,
            &state.project_settings.units,
        );
    }

    // 4. Extra visible surface profiles.
    for (_, color_f, prof) in &disp.extra_profiles {
        let col = rgba_f32_to_color32(*color_f, 230);
        draw_surface_profile(painter, transform, prof, Stroke::new(1.6, col));
    }

    // 5. Topo & Pit Base primary profiles on top for crisp readability.
    if let Some(ref topo) = res.topo {
        draw_surface_profile(
            painter,
            transform,
            topo,
            Stroke::new(2.2, Color32::from_rgb(104, 214, 128)),
        );
    }
    if let Some(ref base) = res.pit_base {
        draw_surface_profile(
            painter,
            transform,
            base,
            Stroke::new(2.2, Color32::from_rgb(245, 148, 72)),
        );
    }
}

fn draw_surface_profile(
    painter: &Painter,
    transform: &SectionTransform2D,
    profile: &SurfaceSectionProfile,
    stroke: Stroke,
) {
    for seg in &profile.segments {
        if seg.samples.len() < 2 {
            continue;
        }
        let pts: Vec<Pos2> = seg
            .samples
            .iter()
            .map(|s| transform.world_to_screen(s.chainage, s.z))
            .collect();
        painter.add(Shape::line(pts, stroke));
    }
}

fn draw_cut_fill_zones(
    painter: &Painter,
    transform: &SectionTransform2D,
    topo: &SurfaceSectionProfile,
    base: &SurfaceSectionProfile,
) {
    let cut_fill_col = Color32::from_rgba_unmultiplied(235, 95, 72, 55);
    let cut_hatch_col = Color32::from_rgba_unmultiplied(245, 125, 95, 115);
    let fill_zone_col = Color32::from_rgba_unmultiplied(72, 165, 240, 55);
    let fill_hatch_col = Color32::from_rgba_unmultiplied(100, 190, 250, 115);

    for t_seg in &topo.segments {
        let t0 = t_seg.start_chainage();
        let t1 = t_seg.end_chainage();
        for b_seg in &base.segments {
            let b0 = b_seg.start_chainage();
            let b1 = b_seg.end_chainage();
            let c_lo = t0.max(b0);
            let c_hi = t1.min(b1);
            if c_hi - c_lo <= 1e-7 {
                continue;
            }

            let mut breaks = Vec::new();
            breaks.push(c_lo);
            breaks.push(c_hi);
            for s in &t_seg.samples {
                if s.chainage > c_lo + 1e-9 && s.chainage < c_hi - 1e-9 {
                    breaks.push(s.chainage);
                }
            }
            for s in &b_seg.samples {
                if s.chainage > c_lo + 1e-9 && s.chainage < c_hi - 1e-9 {
                    breaks.push(s.chainage);
                }
            }
            breaks.sort_by(f64::total_cmp);
            breaks.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);

            for win in breaks.windows(2) {
                let c0 = win[0];
                let c1 = win[1];
                if c1 - c0 <= 1e-9 {
                    continue;
                }
                let (Some(zt0), Some(zt1), Some(zb0), Some(zb1)) = (
                    t_seg.elevation_at(c0),
                    t_seg.elevation_at(c1),
                    b_seg.elevation_at(c0),
                    b_seg.elevation_at(c1),
                ) else {
                    continue;
                };
                let d0 = zt0 - zb0;
                let d1 = zt1 - zb1;

                // Split exactly at daylight zero-cut crossing if sign changes.
                if (d0 > 1e-9 && d1 < -1e-9) || (d0 < -1e-9 && d1 > 1e-9) {
                    let frac = (d0 / (d0 - d1)).clamp(0.0, 1.0);
                    let cm = c0 + frac * (c1 - c0);
                    let zm = zt0 + frac * (zt1 - zt0);
                    draw_cut_fill_trapezoid(
                        painter,
                        transform,
                        c0,
                        cm,
                        zt0,
                        zm,
                        zb0,
                        zm,
                        d0 > 0.0,
                        cut_fill_col,
                        cut_hatch_col,
                        fill_zone_col,
                        fill_hatch_col,
                    );
                    draw_cut_fill_trapezoid(
                        painter,
                        transform,
                        cm,
                        c1,
                        zm,
                        zt1,
                        zm,
                        zb1,
                        d1 > 0.0,
                        cut_fill_col,
                        cut_hatch_col,
                        fill_zone_col,
                        fill_hatch_col,
                    );
                } else if d0.abs() > 1e-9 || d1.abs() > 1e-9 {
                    let is_cut = (d0 + d1) >= 0.0;
                    draw_cut_fill_trapezoid(
                        painter,
                        transform,
                        c0,
                        c1,
                        zt0,
                        zt1,
                        zb0,
                        zb1,
                        is_cut,
                        cut_fill_col,
                        cut_hatch_col,
                        fill_zone_col,
                        fill_hatch_col,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_cut_fill_trapezoid(
    painter: &Painter,
    transform: &SectionTransform2D,
    c0: f64,
    c1: f64,
    zt0: f64,
    zt1: f64,
    zb0: f64,
    zb1: f64,
    is_cut: bool,
    cut_fill: Color32,
    cut_hatch: Color32,
    fill_fill: Color32,
    fill_hatch: Color32,
) {
    let p_t0 = transform.world_to_screen(c0, zt0);
    let p_t1 = transform.world_to_screen(c1, zt1);
    let p_b1 = transform.world_to_screen(c1, zb1);
    let p_b0 = transform.world_to_screen(c0, zb0);

    let fill_col = if is_cut { cut_fill } else { fill_fill };
    let hatch_col = if is_cut { cut_hatch } else { fill_hatch };

    // Convex quad polygon (top-left -> top-right -> bottom-right -> bottom-left).
    painter.add(Shape::convex_polygon(
        vec![p_t0, p_t1, p_b1, p_b0],
        fill_col,
        Stroke::NONE,
    ));

    // Clean vertical/diagonal engineering hatch ticks spaced every ~12 px in screen space.
    let dx_px = (p_t1.x - p_t0.x).abs();
    if dx_px >= 6.0 {
        let steps = (dx_px / 12.0).floor() as usize;
        let hatch_stroke = Stroke::new(1.0, hatch_col);
        for k in 1..=steps {
            let t = k as f32 / (steps as f32 + 1.0);
            let top_pt = Pos2::new(
                p_t0.x + t * (p_t1.x - p_t0.x),
                p_t0.y + t * (p_t1.y - p_t0.y),
            );
            let bot_pt = Pos2::new(
                p_b0.x + t * (p_b1.x - p_b0.x),
                p_b0.y + t * (p_b1.y - p_b0.y),
            );
            painter.line_segment([top_pt, bot_pt], hatch_stroke);
        }
    }
}

fn draw_seam_profile(
    painter: &Painter,
    transform: &SectionTransform2D,
    seam: &SeamSectionProfile,
    fill_col: Color32,
    outline_col: Color32,
    show_annotations: bool,
    units: &havex_domain::UnitSettings,
) {
    let outline_stroke = Stroke::new(1.3, outline_col);

    for interval in &seam.intervals {
        if interval.samples.len() < 2 {
            continue;
        }

        // Fill as adjacent convex trapezoids so curved/undulating seams never self-intersect.
        let mut roof_pts = Vec::with_capacity(interval.samples.len());
        let mut floor_pts = Vec::with_capacity(interval.samples.len());
        let mut best_sample = interval.samples[0];

        for &s in &interval.samples {
            roof_pts.push(transform.world_to_screen(s.chainage, s.z_roof));
            floor_pts.push(transform.world_to_screen(s.chainage, s.z_floor));
            if s.thickness > best_sample.thickness {
                best_sample = s;
            }
        }

        for i in 0..(interval.samples.len() - 1) {
            if interval.samples[i].thickness <= 1e-6 && interval.samples[i + 1].thickness <= 1e-6 {
                continue;
            }
            let quad = vec![roof_pts[i], roof_pts[i + 1], floor_pts[i + 1], floor_pts[i]];
            painter.add(Shape::convex_polygon(quad, fill_col, Stroke::NONE));
        }

        painter.add(Shape::line(roof_pts, outline_stroke));
        painter.add(Shape::line(floor_pts, outline_stroke));

        if show_annotations && best_sample.thickness > 1e-4 {
            let mid_z = 0.5 * (best_sample.z_roof + best_sample.z_floor);
            let anchor = transform.world_to_screen(best_sample.chainage, mid_z);
            let top_p = transform.world_to_screen(best_sample.chainage, best_sample.z_roof);
            let bot_p = transform.world_to_screen(best_sample.chainage, best_sample.z_floor);

            // Dimension tick line showing seam thickness at the annotated station.
            painter.line_segment(
                [top_p, bot_p],
                Stroke::new(1.5, Color32::from_rgb(255, 232, 95)),
            );

            let label = format!(
                "{}: {}",
                seam.name,
                units.format_length(best_sample.thickness)
            );
            let galley = painter.layout_no_wrap(
                label,
                theme::font_mono(theme::SIZE_MICRO),
                Color32::from_rgb(255, 240, 140),
            );
            let bg = Rect::from_center_size(
                anchor + EguiVec2::new(0.0, -10.0),
                galley.size() + EguiVec2::new(8.0, 4.0),
            );
            painter.rect_filled(bg, 3.0, Color32::from_black_alpha(190));
            painter.galley(
                bg.min + EguiVec2::new(4.0, 2.0),
                galley,
                Color32::from_rgb(255, 240, 140),
            );
        }
    }
}

fn draw_hover_crosshair(
    plot_painter: &Painter,
    canvas_painter: &Painter,
    response: &egui::Response,
    transform: &SectionTransform2D,
    disp: &SectionDisplayData,
    units: &havex_domain::UnitSettings,
    crosshair_chainage: &mut Option<f64>,
) {
    let Some(hover) = response.hover_pos() else {
        *crosshair_chainage = None;
        return;
    };
    if !transform.plot_rect.contains(hover) {
        *crosshair_chainage = None;
        return;
    }

    let (ch, z_cursor) = transform.screen_to_world(hover);
    *crosshair_chainage = Some(ch);

    let cross_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(220, 232, 245, 140));
    plot_painter.line_segment(
        [
            Pos2::new(hover.x, transform.plot_rect.min.y),
            Pos2::new(hover.x, transform.plot_rect.max.y),
        ],
        cross_stroke,
    );
    plot_painter.line_segment(
        [
            Pos2::new(transform.plot_rect.min.x, hover.y),
            Pos2::new(transform.plot_rect.max.x, hover.y),
        ],
        cross_stroke,
    );

    let mut lines = Vec::new();
    let (ax, ay, az) = units.axis_labels.labels();
    if let Some(pt) = disp.result.line.point_at_chainage(ch) {
        lines.push(format!(
            "Ch: {} | {ax}: {} | {ay}: {} | {az}: {}",
            units.format_length(ch),
            units.format_length_value(pt.x),
            units.format_length_value(pt.y),
            units.format_length(z_cursor),
        ));
    } else {
        lines.push(format!(
            "Ch: {} | {az}: {} (outside cut line)",
            units.format_length(ch),
            units.format_length(z_cursor),
        ));
    }

    if let Some(ref topo) = disp.result.topo {
        if let Some(zt) = topo.elevation_at(ch) {
            lines.push(format!("{}: {}", topo.name, units.format_length(zt)));
        }
    }
    if let Some(ref base) = disp.result.pit_base {
        if let Some(zb) = base.elevation_at(ch) {
            lines.push(format!("{}: {}", base.name, units.format_length(zb)));
        }
    }
    if let (Some(ref topo), Some(ref base)) = (&disp.result.topo, &disp.result.pit_base) {
        if let (Some(zt), Some(zb)) = (topo.elevation_at(ch), base.elevation_at(ch)) {
            let dz = zt - zb;
            let tag = if dz >= 0.0 { "Cut" } else { "Fill" };
            lines.push(format!("dZ ({tag}): {}", units.format_length_signed(dz)));
        }
    }
    for seam in &disp.result.seams {
        if let Some(th) = evaluate_seam_thickness_at(seam, ch) {
            lines.push(format!(
                "{} thickness: {}",
                seam.name,
                units.format_length(th)
            ));
        }
    }

    let text = lines.join("\n");
    let galley = canvas_painter.layout_no_wrap(
        text,
        theme::font_mono(theme::SIZE_MICRO),
        theme::TEXT_PRIMARY,
    );
    let box_size = galley.size() + EguiVec2::new(12.0, 8.0);
    let mut box_pos = Pos2::new(hover.x + 12.0, hover.y + 12.0);
    if box_pos.x + box_size.x > transform.plot_rect.max.x {
        box_pos.x = (hover.x - 12.0 - box_size.x).max(transform.plot_rect.min.x + 4.0);
    }
    if box_pos.y + box_size.y > transform.plot_rect.max.y {
        box_pos.y = (hover.y - 12.0 - box_size.y).max(transform.plot_rect.min.y + 4.0);
    }
    let bg = Rect::from_min_size(box_pos, box_size);
    canvas_painter.rect_filled(bg, 4.0, Color32::from_black_alpha(205));
    canvas_painter.rect_stroke(
        bg,
        4.0,
        Stroke::new(1.0, Color32::from_rgb(90, 108, 130)),
        egui::StrokeKind::Inside,
    );
    canvas_painter.galley(
        bg.min + EguiVec2::new(6.0, 4.0),
        galley,
        Color32::from_rgb(232, 240, 248),
    );
}

fn draw_legend_badge(
    painter: &Painter,
    plot_rect: Rect,
    disp: &SectionDisplayData,
    view: &SectionView2D,
) {
    let ratio_text = if view.lock_1_to_1 {
        "Scale 1:1 (Locked)".to_string()
    } else {
        format!("VE: {:.2}x", view.effective_ve())
    };
    let badge = format!(
        "Len: {:.2} m | Segs: {} | {} | {:.1} ms",
        disp.result.line.total_length(),
        disp.result.line.segment_count(),
        ratio_text,
        disp.elapsed_ms,
    );
    let galley = painter.layout_no_wrap(
        badge,
        theme::font_mono(theme::SIZE_MICRO),
        theme::TEXT_PRIMARY,
    );
    let pos = Pos2::new(
        plot_rect.max.x - galley.size().x - 16.0,
        plot_rect.min.y + 6.0,
    );
    let bg = Rect::from_min_size(pos, galley.size() + EguiVec2::new(10.0, 6.0));
    painter.rect_filled(bg, 3.0, Color32::from_black_alpha(180));
    painter.galley(
        pos + EguiVec2::new(5.0, 3.0),
        galley,
        Color32::from_rgb(215, 226, 238),
    );
}

fn evaluate_seam_thickness_at(seam: &SeamSectionProfile, chainage: f64) -> Option<f64> {
    for iv in &seam.intervals {
        if iv.samples.len() < 2 {
            continue;
        }
        let c0 = iv.start_chainage();
        let c1 = iv.end_chainage();
        if chainage < c0 - 1e-7 || chainage > c1 + 1e-7 {
            continue;
        }
        let c = chainage.clamp(c0, c1);
        let idx = iv
            .samples
            .partition_point(|s| s.chainage <= c)
            .saturating_sub(1)
            .min(iv.samples.len() - 2);
        let s0 = iv.samples[idx];
        let s1 = iv.samples[idx + 1];
        let dc = s1.chainage - s0.chainage;
        if dc <= 1e-11 {
            return Some(s0.thickness);
        }
        let t = ((c - s0.chainage) / dc).clamp(0.0, 1.0);
        return Some(s0.thickness + t * (s1.thickness - s0.thickness));
    }
    None
}

fn rgba_f32_to_color32(c: [f32; 4], alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        alpha,
    )
}
