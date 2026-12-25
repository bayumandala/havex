use crate::state::{format_analyse_rows_tsv, AnalyseMeasurementKind, AppState};
use crate::theme;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2 as EguiVec2};
use havex_geom::SurfaceSectionProfile;
use havex_io::ExportCategory;

/// Actions emitted by the Analyse dock panel to be handled by `HavexApp`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AnalysePanelAction {
    pub open_cross_section: bool,
}

/// Render the `PanelTab::Analyse` dock panel with P2P/Polyline tables, mini surface profile,
/// grade exceedances, multi-surface elevations, and "Open in Cross Section" integration.
pub fn show_analyse_panel(ui: &mut egui::Ui, state: &mut AppState) -> AnalysePanelAction {
    let mut action = AnalysePanelAction::default();
    let kind = state.effective_analyse_kind();
    let summary_rows = state.analyse_summary_rows();
    let can_open_xs = state.can_open_analyse_in_cross_section();
    let has_results = !summary_rows.is_empty();

    // Header bar
    ui.horizontal_wrapped(|ui| {
        let mode_label = match kind {
            Some(AnalyseMeasurementKind::PointToPoint) => "Point-to-Point",
            Some(AnalyseMeasurementKind::Polyline) => {
                if state.analyse.polyline_closed {
                    "Polyline / Area (Closed)"
                } else {
                    "Polyline (Open)"
                }
            }
            None => "No Active Measurement",
        };
        ui.label(
            RichText::new(mode_label)
                .font(theme::font_ui_medium(theme::SIZE_UI))
                .color(theme::TEXT_PRIMARY),
        );

        ui.separator();

        if ui
            .add_enabled(has_results, egui::Button::new("Copy All"))
            .on_hover_text("Copy complete Analyse result block to clipboard")
            .clicked()
        {
            let text = state
                .format_analyse_result_block()
                .unwrap_or_else(|| format_analyse_rows_tsv(&summary_rows));
            ui.ctx().copy_text(text);
        }

        if ui
            .add_enabled(can_open_xs, egui::Button::new("Open in Cross Section"))
            .on_hover_text("Send active measurement path to Cross-Section 2D and slice")
            .clicked()
        {
            match state.open_analyse_in_cross_section() {
                Ok(true) => {
                    action.open_cross_section = true;
                }
                Ok(false) => {}
                Err(err) => {
                    state.last_error = Some(err.to_string());
                }
            }
        }

        ui.separator();

        if ui
            .add_enabled(has_results, egui::Button::new("Export CSV..."))
            .on_hover_text("Export active Analyse results to CSV (reports/)")
            .clicked()
        {
            if let Some(path) = export_save_file_dialog(
                state,
                ExportCategory::ReportCsvOrExcel,
                "Export Analyse Results (CSV)",
                "analyse_result.csv",
                "CSV",
                &["csv"],
            ) {
                match state.export_analyse_csv(&path) {
                    Ok(()) => {
                        state.status_message =
                            format!("Exported Analyse CSV to {}", path.display());
                    }
                    Err(err) => {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
        }

        if ui
            .add_enabled(has_results, egui::Button::new("Export DXF..."))
            .on_hover_text("Export active Analyse 3D line/polyline and label to DXF (exports/)")
            .clicked()
        {
            if let Some(path) = export_save_file_dialog(
                state,
                ExportCategory::CadDxf,
                "Export Analyse Geometry (DXF 3D)",
                "analyse_result.dxf",
                "DXF ASCII",
                &["dxf"],
            ) {
                match state.export_analyse_dxf(&path) {
                    Ok(()) => {
                        state.status_message =
                            format!("Exported Analyse DXF to {}", path.display());
                    }
                    Err(err) => {
                        state.last_error = Some(err.to_string());
                    }
                }
            }
        }

        if state.analyse.is_computing_surface_metrics {
            ui.spinner();
            ui.label(
                RichText::new("Computing profile...")
                    .font(theme::font_ui(theme::SIZE_MICRO))
                    .color(theme::TEXT_SECONDARY),
            );
        }
    });

    ui.separator();

    if kind.is_none() && summary_rows.is_empty() {
        ui.label(
            RichText::new(
                "Pick points in Viewport 3D using Ribbon › Analyse (Point-to-Point or Polyline / Area).",
            )
            .color(theme::TEXT_SECONDARY),
        );
        return action;
    }

    egui::ScrollArea::vertical()
        .id_salt("havex_analyse_panel_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. Summary table with per-row Copy
            if !summary_rows.is_empty() {
                egui::CollapsingHeader::new("Results")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("havex_analyse_summary_grid")
                            .num_columns(3)
                            .striped(true)
                            .spacing([8.0, 3.0])
                            .show(ui, |ui| {
                                for row in &summary_rows {
                                    ui.label(
                                        RichText::new(&row.label)
                                            .font(theme::font_ui(theme::SIZE_DATA))
                                            .color(theme::TEXT_SECONDARY),
                                    );
                                    ui.label(
                                        RichText::new(&row.value)
                                            .font(theme::font_mono(theme::SIZE_DATA))
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                    if ui
                                        .small_button("Copy")
                                        .on_hover_text("Copy value")
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(row.value.clone());
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            }

            // 2. Per-segment table (Polyline only)
            if kind == Some(AnalyseMeasurementKind::Polyline) {
                if let Some(ref poly) = state.analyse.polyline_metrics {
                    if !poly.segments.is_empty() {
                        ui.add_space(4.0);
                        egui::CollapsingHeader::new(format!("Segments ({})", poly.segments.len()))
                            .default_open(true)
                            .show(ui, |ui| {
                                if ui.small_button("Copy Segments").clicked() {
                                    let mut lines = vec![
                                        "#\tdE (m)\tdN (m)\tdZ (m)\t2D (m)\t3D (m)\tBearing\tGrade %"
                                            .to_string(),
                                    ];
                                    for seg in &poly.segments {
                                        let brg = seg.bearing_deg.map_or_else(
                                            || "-".to_string(),
                                            |b| format!("{b:.2}°"),
                                        );
                                        let grd = seg.grade_percent.map_or_else(
                                            || "Vert".to_string(),
                                            |g| format!("{g:+.2}%"),
                                        );
                                        lines.push(format!(
                                            "{}\t{:+.3}\t{:+.3}\t{:+.3}\t{:.3}\t{:.3}\t{brg}\t{grd}",
                                            seg.index + 1,
                                            seg.delta_e,
                                            seg.delta_n,
                                            seg.delta_z,
                                            seg.distance_2d,
                                            seg.distance_3d
                                        ));
                                    }
                                    ui.ctx().copy_text(lines.join("\n"));
                                }

                                egui::ScrollArea::horizontal()
                                    .id_salt("havex_analyse_segments_hscroll")
                                    .show(ui, |ui| {
                                        egui::Grid::new("havex_analyse_segments_grid")
                                            .num_columns(9)
                                            .striped(true)
                                            .spacing([6.0, 2.0])
                                            .show(ui, |ui| {
                                                for hdr in [
                                                    "#", "ΔE", "ΔN", "ΔZ", "2D (m)", "3D (m)",
                                                    "Bearing", "Grade %", "",
                                                ] {
                                                    ui.label(
                                                        RichText::new(hdr)
                                                            .font(theme::font_ui_medium(
                                                                theme::SIZE_MICRO,
                                                            ))
                                                            .color(theme::TEXT_SECONDARY),
                                                    );
                                                }
                                                ui.end_row();

                                                let mono = theme::font_mono(theme::SIZE_MICRO);
                                                for seg in &poly.segments {
                                                    let brg = seg.bearing_deg.map_or_else(
                                                        || "-".to_string(),
                                                        |b| format!("{b:.2}°"),
                                                    );
                                                    let grd = seg.grade_percent.map_or_else(
                                                        || "Vert".to_string(),
                                                        |g| format!("{g:+.2}%"),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("{}", seg.index + 1))
                                                            .font(mono.clone()),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("{:+.3}", seg.delta_e))
                                                            .font(mono.clone()),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("{:+.3}", seg.delta_n))
                                                            .font(mono.clone()),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("{:+.3}", seg.delta_z))
                                                            .font(mono.clone()),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{:.3}",
                                                            seg.distance_2d
                                                        ))
                                                        .font(mono.clone()),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{:.3}",
                                                            seg.distance_3d
                                                        ))
                                                        .font(mono.clone()),
                                                    );
                                                    ui.label(RichText::new(&brg).font(mono.clone()));
                                                    ui.label(RichText::new(&grd).font(mono.clone()));
                                                    if ui.small_button("Copy").clicked() {
                                                        let row_txt = format!(
                                                            "#{}\t{:+.3}\t{:+.3}\t{:+.3}\t{:.3}\t{:.3}\t{brg}\t{grd}",
                                                            seg.index + 1,
                                                            seg.delta_e,
                                                            seg.delta_n,
                                                            seg.delta_z,
                                                            seg.distance_2d,
                                                            seg.distance_3d
                                                        );
                                                        ui.ctx().copy_text(row_txt);
                                                    }
                                                    ui.end_row();
                                                }
                                            });
                                    });
                            });
                    }

                    // 2b. Interior Angles table (when >= 2 segments / >= 3 vertices)
                    if !poly.vertex_angles.is_empty() {
                        ui.add_space(4.0);
                        egui::CollapsingHeader::new(format!(
                            "Interior Angles ({})",
                            poly.vertex_angles.len()
                        ))
                        .default_open(true)
                        .show(ui, |ui| {
                            if ui.small_button("Copy Angles").clicked() {
                                let mut lines = vec![
                                    "Vertex\t2D Angle (°)\t3D Angle (°)".to_string(),
                                ];
                                for va in &poly.vertex_angles {
                                    let a2 = va
                                        .angle_2d_deg
                                        .map_or_else(|| "-".to_string(), |a| format!("{a:.2}°"));
                                    let a3 = va
                                        .angle_3d_deg
                                        .map_or_else(|| "-".to_string(), |a| format!("{a:.2}°"));
                                    lines.push(format!("V{}\t{a2}\t{a3}", va.vertex_index + 1));
                                }
                                ui.ctx().copy_text(lines.join("\n"));
                            }

                            egui::Grid::new("havex_analyse_angles_grid")
                                .num_columns(4)
                                .striped(true)
                                .spacing([8.0, 2.0])
                                .show(ui, |ui| {
                                    for hdr in ["Vertex", "2D Angle", "3D Angle", ""] {
                                        ui.label(
                                            RichText::new(hdr)
                                                .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                                .color(theme::TEXT_SECONDARY),
                                        );
                                    }
                                    ui.end_row();

                                    let mono = theme::font_mono(theme::SIZE_MICRO);
                                    for va in &poly.vertex_angles {
                                        let a2 = va.angle_2d_deg.map_or_else(
                                            || "-".to_string(),
                                            |a| format!("{a:.2}°"),
                                        );
                                        let a3 = va.angle_3d_deg.map_or_else(
                                            || "-".to_string(),
                                            |a| format!("{a:.2}°"),
                                        );
                                        ui.label(
                                            RichText::new(format!("V{}", va.vertex_index + 1))
                                                .font(mono.clone()),
                                        );
                                        ui.label(RichText::new(&a2).font(mono.clone()));
                                        ui.label(RichText::new(&a3).font(mono.clone()));
                                        if ui.small_button("Copy").clicked() {
                                            ui.ctx().copy_text(format!(
                                                "V{}\t{a2}\t{a3}",
                                                va.vertex_index + 1
                                            ));
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                    }
                }
            }

            // 3. Surface Profile & Mini Profile Painter (§4.3)
            if let Some(ref profile) = state.analyse.surface_profile {
                ui.add_space(4.0);
                let title = match state.analyse.resolved_profile_surface_name.as_deref() {
                    Some(name) => format!("Surface Profile — {name}"),
                    None => "Surface Profile".to_string(),
                };
                egui::CollapsingHeader::new(title)
                    .default_open(true)
                    .show(ui, |ui| {
                        let threshold = state.analyse.grade_threshold_percent;
                        draw_mini_profile_canvas(ui, profile, threshold);

                        if let Some(ref pm) = state.analyse.surface_profile_metrics {
                            ui.add_space(4.0);
                            if pm.grade_exceedances.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "No intervals exceed ±{threshold:.1}% grade threshold."
                                    ))
                                    .font(theme::font_ui(theme::SIZE_MICRO))
                                    .color(theme::TEXT_SECONDARY),
                                );
                            } else {
                                ui.label(
                                    RichText::new(format!(
                                        "Grade Exceedances (> {threshold:.1}%): {}",
                                        pm.grade_exceedances.len()
                                    ))
                                    .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                    .color(Color32::from_rgb(245, 130, 102)),
                                );
                                egui::Grid::new("havex_analyse_exceedance_grid")
                                    .num_columns(5)
                                    .striped(true)
                                    .spacing([6.0, 2.0])
                                    .show(ui, |ui| {
                                        for hdr in
                                            ["#", "Chainage (m)", "Plan (m)", "3D (m)", "Peak |%|"]
                                        {
                                            ui.label(
                                                RichText::new(hdr)
                                                    .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                                    .color(theme::TEXT_SECONDARY),
                                            );
                                        }
                                        ui.end_row();
                                        let mono = theme::font_mono(theme::SIZE_MICRO);
                                        for (idx, exc) in pm.grade_exceedances.iter().enumerate() {
                                            ui.label(
                                                RichText::new(format!("{}", idx + 1))
                                                    .font(mono.clone()),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{:.2} – {:.2}",
                                                    exc.start_chainage, exc.end_chainage
                                                ))
                                                .font(mono.clone()),
                                            );
                                            ui.label(
                                                RichText::new(format!("{:.2}", exc.plan_length_m))
                                                    .font(mono.clone()),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{:.2}",
                                                    exc.surface_length_3d_m
                                                ))
                                                .font(mono.clone()),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{:.2}%",
                                                    exc.peak_abs_grade_percent
                                                ))
                                                .font(mono.clone())
                                                .color(Color32::from_rgb(245, 110, 88)),
                                            );
                                            ui.end_row();
                                        }
                                    });
                            }
                        }
                    });
            }

            // 4. Multi-Surface Point Elevations + ΔZ
            if let Some(first_pt) = state.analyse.point_surface_elevations.first() {
                if !first_pt.surfaces.is_empty() {
                    ui.add_space(4.0);
                    let show_delta = first_pt.surfaces.len() > 1;
                    egui::CollapsingHeader::new("Multi-Surface Elevations")
                        .default_open(true)
                        .show(ui, |ui| {
                            egui::ScrollArea::horizontal()
                                .id_salt("havex_analyse_multi_surface_hscroll")
                                .show(ui, |ui| {
                                    let cols =
                                        1 + first_pt.surfaces.len() * if show_delta { 2 } else { 1 };
                                    egui::Grid::new("havex_analyse_multi_surface_grid")
                                        .num_columns(cols)
                                        .striped(true)
                                        .spacing([8.0, 2.0])
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new("Point")
                                                    .font(theme::font_ui_medium(theme::SIZE_MICRO))
                                                    .color(theme::TEXT_SECONDARY),
                                            );
                                            for s in &first_pt.surfaces {
                                                ui.label(
                                                    RichText::new(format!("{} Z", s.surface_name))
                                                        .font(theme::font_ui_medium(
                                                            theme::SIZE_MICRO,
                                                        ))
                                                        .color(theme::TEXT_SECONDARY),
                                                );
                                                if show_delta {
                                                    ui.label(
                                                        RichText::new("ΔZ")
                                                            .font(theme::font_ui_medium(
                                                                theme::SIZE_MICRO,
                                                            ))
                                                            .color(theme::TEXT_SECONDARY),
                                                    );
                                                }
                                            }
                                            ui.end_row();

                                            let mono = theme::font_mono(theme::SIZE_MICRO);
                                            for pt_el in &state.analyse.point_surface_elevations {
                                                ui.label(
                                                    RichText::new(&pt_el.label).font(mono.clone()),
                                                );
                                                for s in &pt_el.surfaces {
                                                    let z_txt = s.z.map_or_else(
                                                        || "-".to_string(),
                                                        |z| format!("{z:.3}"),
                                                    );
                                                    ui.label(
                                                        RichText::new(z_txt).font(mono.clone()),
                                                    );
                                                    if show_delta {
                                                        let dz_txt = s.delta_z_from_ref.map_or_else(
                                                            || "-".to_string(),
                                                            |dz| format!("{dz:+.3}"),
                                                        );
                                                        ui.label(
                                                            RichText::new(dz_txt)
                                                                .font(mono.clone())
                                                                .color(theme::TEXT_SECONDARY),
                                                        );
                                                    }
                                                }
                                                ui.end_row();
                                            }
                                        });
                                });
                        });
                }
            }
        });

    action
}

fn draw_mini_profile_canvas(
    ui: &mut egui::Ui,
    profile: &SurfaceSectionProfile,
    grade_threshold_percent: f64,
) {
    let desired = EguiVec2::new(ui.available_width().max(180.0), 150.0);
    let (rect, _resp) = ui.allocate_exact_size(desired, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter_at(rect);
    let bg = Color32::from_rgb(18, 21, 27);
    let border = Color32::from_rgb(52, 58, 68);
    let grid_col = Color32::from_rgb(36, 41, 50);
    let text_col = Color32::from_rgb(160, 168, 180);
    let normal_col = Color32::from_rgb(76, 214, 192);
    let exceed_col = Color32::from_rgb(245, 92, 68);

    painter.rect_filled(rect, 3.0, bg);
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let pad_left = 46.0_f32;
    let pad_right = 10.0_f32;
    let pad_top = 18.0_f32;
    let pad_bottom = 20.0_f32;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_left, rect.top() + pad_top),
        Pos2::new(
            (rect.right() - pad_right).max(rect.left() + pad_left + 10.0),
            (rect.bottom() - pad_bottom).max(rect.top() + pad_top + 10.0),
        ),
    );

    let mut ch_min = f64::INFINITY;
    let mut ch_max = f64::NEG_INFINITY;
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    let mut sample_count = 0usize;

    for seg in &profile.segments {
        for s in &seg.samples {
            if s.chainage.is_finite() && s.z.is_finite() {
                ch_min = ch_min.min(s.chainage);
                ch_max = ch_max.max(s.chainage);
                z_min = z_min.min(s.z);
                z_max = z_max.max(s.z);
                sample_count += 1;
            }
        }
    }

    if sample_count < 2 || !ch_min.is_finite() || !z_min.is_finite() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "No surface samples along path",
            theme::font_ui(theme::SIZE_MICRO),
            text_col,
        );
        return;
    }

    let ch_lo = ch_min.min(0.0);
    let ch_hi = if (ch_max - ch_lo).abs() <= 1e-9 {
        ch_lo + 1.0
    } else {
        ch_max
    };

    let z_span_raw = (z_max - z_min).abs();
    let z_pad = if z_span_raw <= 1e-6 {
        1.0
    } else {
        z_span_raw * 0.12
    };
    let z_lo = z_min - z_pad;
    let z_hi = z_max + z_pad;

    let to_screen = |ch: f64, z: f64| -> Pos2 {
        let tx = ((ch - ch_lo) / (ch_hi - ch_lo)).clamp(0.0, 1.0) as f32;
        let ty = ((z - z_lo) / (z_hi - z_lo)).clamp(0.0, 1.0) as f32;
        Pos2::new(
            plot.left() + tx * plot.width(),
            plot.bottom() - ty * plot.height(),
        )
    };

    // Grid lines (3 horizontal, 4 vertical)
    let font_micro = theme::font_mono(9.5);
    for i in 0..=2 {
        let frac = i as f64 / 2.0;
        let z_val = z_lo + frac * (z_hi - z_lo);
        let y = plot.bottom() - (frac as f32) * plot.height();
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0, grid_col),
        );
        painter.text(
            Pos2::new(plot.left() - 4.0, y),
            egui::Align2::RIGHT_CENTER,
            format!("{z_val:.1}"),
            font_micro.clone(),
            text_col,
        );
    }
    for i in 0..=3 {
        let frac = i as f64 / 3.0;
        let ch_val = ch_lo + frac * (ch_hi - ch_lo);
        let x = plot.left() + (frac as f32) * plot.width();
        painter.line_segment(
            [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
            Stroke::new(1.0, grid_col),
        );
        painter.text(
            Pos2::new(x, plot.bottom() + 3.0),
            egui::Align2::CENTER_TOP,
            format!("{ch_val:.0}m"),
            font_micro.clone(),
            text_col,
        );
    }

    // Draw each SectionProfileSegment independently to preserve gaps.
    for seg in &profile.segments {
        for pair in seg.samples.windows(2) {
            let s0 = pair[0];
            let s1 = pair[1];
            let d_ch = (s1.chainage - s0.chainage).abs();
            let abs_grade = if d_ch > 1e-12 {
                ((s1.z - s0.z) / d_ch).abs() * 100.0
            } else {
                0.0
            };
            let exceeds = abs_grade > grade_threshold_percent + 1e-9;
            let stroke = if exceeds {
                Stroke::new(2.4, exceed_col)
            } else {
                Stroke::new(1.8, normal_col)
            };
            painter.line_segment(
                [to_screen(s0.chainage, s0.z), to_screen(s1.chainage, s1.z)],
                stroke,
            );
        }
    }

    // Compact legend in top-right header strip
    let legend_y = rect.top() + 9.0;
    let normal_x = rect.left() + pad_left;
    painter.line_segment(
        [
            Pos2::new(normal_x, legend_y),
            Pos2::new(normal_x + 12.0, legend_y),
        ],
        Stroke::new(2.0, normal_col),
    );
    painter.text(
        Pos2::new(normal_x + 15.0, legend_y),
        egui::Align2::LEFT_CENTER,
        "Normal",
        font_micro.clone(),
        text_col,
    );
    let exc_x = normal_x + 64.0;
    painter.line_segment(
        [
            Pos2::new(exc_x, legend_y),
            Pos2::new(exc_x + 12.0, legend_y),
        ],
        Stroke::new(2.4, exceed_col),
    );
    painter.text(
        Pos2::new(exc_x + 15.0, legend_y),
        egui::Align2::LEFT_CENTER,
        format!(">{grade_threshold_percent:.1}%"),
        font_micro,
        exceed_col,
    );
}

fn export_save_file_dialog(
    state: &AppState,
    category: ExportCategory,
    title: &str,
    file_name: &str,
    filter_name: &str,
    exts: &[&str],
) -> Option<std::path::PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(file_name)
        .add_filter(filter_name, exts);
    if let Some(dir) = state.resolve_export_directory(category) {
        dialog = dialog.set_directory(dir);
    }
    dialog.save_file()
}
