use crate::panels::cross_section::show_cross_section_panel;
use crate::panels::layer_tree::{show_layer_tree, LayerTreeAction};
use crate::panels::viewport3d::{show_viewport3d, ViewportFrameOutput};
use crate::panels::volume_panel::show_volume_panel;
use crate::state::{AppState, InteractionMode};
use egui::{Color32, RichText, TextureId};
use egui_dock::{DockArea, DockState, NodeIndex, Style, TabViewer};
use havex_render::{OffscreenRenderTarget, RenderPipelines};
use std::time::Instant;

/// Dockable panel tab identifiers for Milestone 4.3 & Milestone 5.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTab {
    LayerTree,
    Viewport3D,
    CrossSection,
    VolumeSr,
}

/// GPU resources owned by the desktop app, bound to `eframe`'s `egui_wgpu::RenderState`.
struct GpuViewportBridge {
    render_state: egui_wgpu::RenderState,
    pipelines: RenderPipelines,
    target: Option<OffscreenRenderTarget>,
    texture_id: Option<TextureId>,
}

impl GpuViewportBridge {
    fn new(render_state: egui_wgpu::RenderState) -> Self {
        let color_format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let pipelines = RenderPipelines::new(&render_state.device, color_format);
        Self {
            render_state,
            pipelines,
            target: None,
            texture_id: None,
        }
    }

    fn ensure_target(&mut self, width: u32, height: u32) -> Result<TextureId, String> {
        let w = width.max(1);
        let h = height.max(1);
        let needs_resize = self
            .target
            .as_ref()
            .is_none_or(|t| t.width != w || t.height != h);

        if needs_resize {
            let new_target = OffscreenRenderTarget::new(
                &self.render_state.device,
                w,
                h,
                self.pipelines.color_format,
            )
            .map_err(|e| e.to_string())?;

            let mut renderer = self.render_state.renderer.write();
            let tex_id = if let Some(existing_id) = self.texture_id {
                renderer.update_egui_texture_from_wgpu_texture(
                    &self.render_state.device,
                    &new_target.color_view,
                    wgpu::FilterMode::Linear,
                    existing_id,
                );
                existing_id
            } else {
                renderer.register_native_texture(
                    &self.render_state.device,
                    &new_target.color_view,
                    wgpu::FilterMode::Linear,
                )
            };
            self.texture_id = Some(tex_id);
            self.target = Some(new_target);
        }

        self.texture_id
            .ok_or_else(|| "offscreen viewport texture unavailable".to_string())
    }

    fn render_frame(
        &mut self,
        state: &mut AppState,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        self.ensure_target(width, height)?;
        let Some(target) = self.target.as_ref() else {
            return Ok(());
        };

        state.mesh_manager.sync_gpu(
            &self.render_state.device,
            &self.render_state.queue,
            &self.pipelines.material_bind_group_layout,
        );
        state.line_manager.sync_gpu(&self.render_state.device);

        let mut encoder =
            self.render_state
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("havex-app-viewport-encoder"),
                });

        let clear_color = wgpu::Color {
            r: 0.08,
            g: 0.10,
            b: 0.13,
            a: 1.0,
        };

        let stats = self
            .pipelines
            .render_scene(
                &self.render_state.queue,
                &mut encoder,
                &target.color_view,
                &target.depth_view,
                &state.camera,
                target.width,
                target.height,
                clear_color,
                &state.mesh_manager,
                &state.line_manager,
            )
            .map_err(|e| e.to_string())?;

        self.render_state
            .queue
            .submit(std::iter::once(encoder.finish()));
        state.frame_stats = stats;
        Ok(())
    }
}

/// Main Havex desktop application (`eframe` + `egui_dock` + `havex-render`).
pub struct HavexApp {
    pub state: AppState,
    dock_state: DockState<PanelTab>,
    gpu: Option<GpuViewportBridge>,
    last_frame_instant: Instant,
    viewport_output: ViewportFrameOutput,
}

impl HavexApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut dock_state = DockState::new(vec![PanelTab::Viewport3D]);
        let [viewport_node, _left_node] = dock_state.main_surface_mut().split_left(
            NodeIndex::root(),
            0.25,
            vec![PanelTab::LayerTree, PanelTab::VolumeSr],
        );
        let _ = dock_state.main_surface_mut().split_below(
            viewport_node,
            0.66,
            vec![PanelTab::CrossSection],
        );

        let gpu = cc.wgpu_render_state.clone().map(GpuViewportBridge::new);

        Self {
            state: AppState::new(),
            dock_state,
            gpu,
            last_frame_instant: Instant::now(),
            viewport_output: ViewportFrameOutput {
                physical_width: 1280,
                physical_height: 720,
                aspect: 16.0 / 9.0,
            },
        }
    }

    fn trigger_import_surface(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Import Surface (DXF / CSV / .dat)")
            .add_filter("Spatial Survey", &["dxf", "csv", "dat", "txt"])
            .pick_file()
        {
            self.state.dispatch_import_surface(path);
        }
    }

    fn trigger_import_boundary(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Import Boundary Polygon (DXF / CSV / .dat)")
            .add_filter("Boundary Files", &["dxf", "csv", "dat", "txt"])
            .pick_file()
        {
            self.state.dispatch_import_boundary(path);
        }
    }

    fn handle_layer_action(&mut self, action: LayerTreeAction) {
        if action.import_surface {
            self.trigger_import_surface();
        }
        if action.import_boundary {
            self.trigger_import_boundary();
        }
        if action.fit_bounds {
            if let Err(err) = self
                .state
                .fit_camera_to_visible(self.viewport_output.aspect)
            {
                self.state.last_error = Some(err.to_string());
            }
        }
        if action.evict_hidden {
            self.state.evict_hidden_vram();
        }
    }
}

struct HavexTabViewer<'a> {
    state: &'a mut AppState,
    texture_id: Option<TextureId>,
    layer_action: LayerTreeAction,
    viewport_output: ViewportFrameOutput,
}

impl TabViewer for HavexTabViewer<'_> {
    type Tab = PanelTab;

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        match tab {
            PanelTab::LayerTree => egui::Id::unique("havex_tab_layer_tree"),
            PanelTab::Viewport3D => egui::Id::unique("havex_tab_viewport_3d"),
            PanelTab::CrossSection => egui::Id::unique("havex_tab_cross_section"),
            PanelTab::VolumeSr => egui::Id::unique("havex_tab_volume_sr"),
        }
    }

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        match tab {
            PanelTab::LayerTree => "Layer Tree".into(),
            PanelTab::Viewport3D => "Viewport 3D".into(),
            PanelTab::CrossSection => "Cross-Section 2D".into(),
            PanelTab::VolumeSr => "Volume & SR".into(),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        match tab {
            PanelTab::LayerTree => {
                self.layer_action = show_layer_tree(ui, self.state);
            }
            PanelTab::Viewport3D => {
                self.viewport_output = show_viewport3d(ui, self.state, self.texture_id);
            }
            PanelTab::CrossSection => {
                show_cross_section_panel(ui, self.state);
            }
            PanelTab::VolumeSr => {
                show_volume_panel(ui, self.state);
            }
        }
    }

    fn is_closeable(&self, _tab: &Self::Tab) -> bool {
        false
    }
}

impl eframe::App for HavexApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame_instant).as_secs_f32();
        self.last_frame_instant = now;
        if dt > 1e-5 {
            let inst_fps = 1.0 / dt;
            self.state.fps = if self.state.fps <= 0.0 {
                inst_fps
            } else {
                self.state.fps * 0.9 + inst_fps * 0.1
            };
        }

        // Poll background worker channels non-blockingly every frame.
        self.state.poll_worker(self.viewport_output.aspect);

        // Top Toolbar
        egui::Panel::top("havex_toolbar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("HAVEX");
                ui.separator();

                let busy = self.state.worker.is_busy();
                if ui
                    .add_enabled(!busy, egui::Button::new("Import Surface..."))
                    .clicked()
                {
                    self.trigger_import_surface();
                }
                if ui
                    .add_enabled(!busy, egui::Button::new("Import Boundary..."))
                    .clicked()
                {
                    self.trigger_import_boundary();
                }
                if ui.button("Fit to Bounds").clicked() {
                    if let Err(err) = self
                        .state
                        .fit_camera_to_visible(self.viewport_output.aspect)
                    {
                        self.state.last_error = Some(err.to_string());
                    }
                }
                if ui.button("Evict Hidden VRAM").clicked() {
                    self.state.evict_hidden_vram();
                }

                ui.separator();
                ui.label("Tool:");
                let nav_active = self.state.interaction_mode == InteractionMode::Navigate;
                if ui.selectable_label(nav_active, "Navigate").clicked() {
                    self.state.interaction_mode = InteractionMode::Navigate;
                }
                let meas_active = self.state.interaction_mode == InteractionMode::Measure3D;
                if ui.selectable_label(meas_active, "Measure 3D").clicked() {
                    self.state.interaction_mode = InteractionMode::Measure3D;
                }
                let sec_line_active =
                    self.state.interaction_mode == InteractionMode::DrawSectionLine;
                if ui
                    .selectable_label(sec_line_active, "Section Line")
                    .clicked()
                {
                    self.state.section.draft_points.clear();
                    self.state.interaction_mode = InteractionMode::DrawSectionLine;
                }
                let sec_poly_active =
                    self.state.interaction_mode == InteractionMode::DrawSectionPolyline;
                if ui
                    .selectable_label(sec_poly_active, "Section Polyline")
                    .clicked()
                {
                    self.state.section.draft_points.clear();
                    self.state.interaction_mode = InteractionMode::DrawSectionPolyline;
                }
                if (self.state.measure_start.is_some() || self.state.measure_result.is_some())
                    && ui.button("Clear Measure").clicked()
                {
                    self.state.clear_measurement();
                }
            });

            if let Some(job) = self.state.active_job.clone() {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong(&job.label);
                    ui.add(
                        egui::ProgressBar::new(job.fraction)
                            .desired_width(220.0)
                            .text(format!("{} — {}", job.stage, job.message)),
                    );
                    if ui
                        .add_enabled(!job.cancel_requested, egui::Button::new("Cancel"))
                        .clicked()
                    {
                        self.state.cancel_active_job();
                    }
                });
            }
        });

        // Bottom Status Bar (UTM f64 readout to 0.001 m precision)
        egui::Panel::bottom("havex_status_bar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let active_pick = self
                    .state
                    .hover_pick
                    .as_ref()
                    .or(self.state.last_click_pick.as_ref());

                if let Some(pick) = active_pick {
                    ui.monospace(format!(
                        "E: {:.3} m | N: {:.3} m | Z: {:.3} m | Layer: {} | Tri #{} | Slope: {:.1}°",
                        pick.point.x,
                        pick.point.y,
                        pick.point.z,
                        pick.layer_name,
                        pick.triangle_index,
                        pick.slope_deg
                    ));
                } else {
                    ui.monospace("E: --- | N: --- | Z: --- | Layer: --- | Tri: ---");
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(err) = self.state.last_error.clone() {
                        if ui.small_button("×").clicked() {
                            self.state.last_error = None;
                        }
                        ui.label(
                            RichText::new(format!("Error: {err}"))
                                .color(Color32::from_rgb(245, 110, 110)),
                        );
                    } else {
                        ui.small(&self.state.status_message);
                    }
                });
            });
        });

        // Render current 3D scene into offscreen wgpu texture before displaying dock panels.
        if let Some(gpu) = self.gpu.as_mut() {
            if let Err(err) = gpu.render_frame(
                &mut self.state,
                self.viewport_output.physical_width,
                self.viewport_output.physical_height,
            ) {
                self.state.last_error = Some(err);
            }
        }
        let tex_id = self.gpu.as_ref().and_then(|g| g.texture_id);

        // Central Dockable Area (Layer Tree + Viewport 3D)
        let mut viewer = HavexTabViewer {
            state: &mut self.state,
            texture_id: tex_id,
            layer_action: LayerTreeAction::default(),
            viewport_output: self.viewport_output,
        };

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                DockArea::new(&mut self.dock_state)
                    .style(Style::from_egui(ui.style().as_ref()))
                    .show_inside(ui, &mut viewer);
            });

        let layer_action = viewer.layer_action;
        self.viewport_output = viewer.viewport_output;
        self.handle_layer_action(layer_action);

        ctx.request_repaint();
    }
}

/// Launch the native Havex desktop window using `eframe` with `wgpu` (DX12 / Vulkan).
pub fn run_desktop_app() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Havex — 3D Mining Spatial Engine (v0.1)")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0]),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: egui_wgpu::WgpuConfiguration::default(),
        ..Default::default()
    };

    eframe::run_native(
        "Havex",
        options,
        Box::new(|cc| Ok(Box::new(HavexApp::new(cc)))),
    )
}
