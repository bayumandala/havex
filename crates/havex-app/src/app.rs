use crate::panels::batch_section::show_batch_section_panel;
use crate::panels::cross_section::show_cross_section_panel;
use crate::panels::diagnostics::show_diagnostics_panel;
use crate::panels::export_havvr::show_export_havvr_panel;
use crate::panels::layer_tree::{show_layer_tree, LayerTreeAction};
use crate::panels::project_explorer::{show_project_explorer, ProjectExplorerAction};
use crate::panels::project_settings::show_project_settings_modal;
use crate::panels::viewport3d::{show_viewport3d, ViewportFrameOutput};
use crate::panels::volume_panel::show_volume_panel;
use crate::state::{
    AppState, BuildSurfaceCropMode, BuildSurfaceDialogSource, DeleteConfirmTarget,
    DgnGroupConflictMode, GroupDialogMode, GroupDomain, InteractionMode, LayerTransferMode,
    LayerTransferTargetKind, TrashConfirmAction,
};
use crate::worker::ExternalTargetRef;
use egui::{Color32, RichText, TextureId};
use egui_dock::{DockArea, DockState, NodeIndex, Style, TabViewer};
use havex_io::{
    AdoptTargetFolder, ContourDxfMode, ExportCategory, LayerConflictPolicy, SectionDxfMode,
    SurfaceConflictPolicy, PROJECT_GROUP_DIR, PROJECT_IMPORTS_DIR, PROJECT_SURFACE_DIR,
};
use havex_render::{OffscreenRenderTarget, RenderPipelines};
use std::time::Instant;

/// Dockable panel tab identifiers for Havex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTab {
    ProjectExplorer,
    LayerTree,
    Viewport3D,
    CrossSection,
    BatchSection,
    VolumeSr,
    ExportToHavvr,
    Diagnostics,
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
        state.point_manager.sync_gpu(&self.render_state.device);

        let mut encoder =
            self.render_state
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("havex-app-viewport-encoder"),
                });

        let [r, g, b, a] = state
            .project_settings
            .viewport_background
            .clear_color_linear();
        let clear_color = wgpu::Color { r, g, b, a };

        let stats = self
            .pipelines
            .render_scene_with_points(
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
                Some(&state.point_manager),
            )
            .map_err(|e| e.to_string())?;

        self.render_state
            .queue
            .submit(std::iter::once(encoder.finish()));
        state.frame_stats = stats;
        Ok(())
    }
}

/// File-picker request deferred by one frame so `egui` context menus close cleanly before
/// the blocking OS file dialog opens.
#[derive(Debug, Clone)]
enum PendingImportDialog {
    CadGroupDgn,
    CadLayerIntoGroup(String),
    SurfaceGroupHvxsfc,
    ImportSurfaceFile,
    RelinkExternal(ExternalTargetRef),
}

/// Main Havex desktop application (`eframe` + `egui_dock` + `havex-render`).
pub struct HavexApp {
    pub state: AppState,
    dock_state: DockState<PanelTab>,
    gpu: Option<GpuViewportBridge>,
    last_frame_instant: Instant,
    viewport_output: ViewportFrameOutput,
    pending_import_dialog: Option<PendingImportDialog>,
}

impl HavexApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_with_startup_path(cc, None)
    }

    pub fn new_with_startup_path(
        cc: &eframe::CreationContext<'_>,
        startup_path: Option<std::path::PathBuf>,
    ) -> Self {
        crate::theme::configure_typography(&cc.egui_ctx);

        let mut dock_state = DockState::new(vec![PanelTab::Viewport3D]);
        let [viewport_node, _left_node] = dock_state.main_surface_mut().split_left(
            NodeIndex::root(),
            0.25,
            vec![
                PanelTab::LayerTree,
                PanelTab::ProjectExplorer,
                PanelTab::VolumeSr,
                PanelTab::ExportToHavvr,
            ],
        );
        let _ = dock_state.main_surface_mut().split_below(
            viewport_node,
            0.66,
            vec![
                PanelTab::CrossSection,
                PanelTab::BatchSection,
                PanelTab::Diagnostics,
            ],
        );

        let gpu = cc.wgpu_render_state.clone().map(GpuViewportBridge::new);
        let mut state = AppState::new();
        if let Some(path) = startup_path {
            state.open_startup_path(path);
        }

        Self {
            state,
            dock_state,
            gpu,
            last_frame_instant: Instant::now(),
            viewport_output: ViewportFrameOutput {
                physical_width: 1280,
                physical_height: 720,
                aspect: 16.0 / 9.0,
            },
            pending_import_dialog: None,
        }
    }

    fn trigger_open_project(&mut self) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Open Project Folder (Havex / MineScape)")
            .pick_folder()
        {
            self.state.open_project_folder(dir);
        }
    }

    fn trigger_save_project(&mut self) {
        if !self.state.dispatch_save_current_project() {
            self.trigger_save_project_as();
        }
    }

    fn trigger_save_project_as(&mut self) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Save Project As (Select or Create Project Folder)")
            .pick_folder()
        {
            self.state.dispatch_save_project(dir);
        }
    }

    fn export_save_file_dialog(
        &self,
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
        if let Some(dir) = self.state.resolve_export_directory(category) {
            dialog = dialog.set_directory(dir);
        }
        dialog.save_file()
    }

    fn show_export_menu(&mut self, ui: &mut egui::Ui, busy: bool) {
        let first_surface_id = self
            .state
            .surfaces
            .iter()
            .find(|s| s.visible)
            .or_else(|| self.state.surfaces.first())
            .map(|s| (s.id.clone(), s.name.clone()));
        let has_section = self.state.section.display.is_some();
        let has_batch = self
            .state
            .batch_section
            .results
            .as_ref()
            .is_some_and(|r| !r.items.is_empty());
        let has_cut_fill = self.state.volume.last_cut_fill.is_some();
        let has_sr = self.state.volume.last_multi_seam.is_some();
        let has_overdig = self.state.volume.last_overdig.is_some();

        ui.menu_button("Export", |ui| {
            ui.set_min_width(220.0);
            ui.label(RichText::new("DXF Exports").strong());

            if let Some((surf_id, surf_name)) = first_surface_id.clone() {
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(format!("TIN 3DFACE ({surf_name})...")),
                    )
                    .clicked()
                {
                    ui.close();
                    if let Some(path) = self.export_save_file_dialog(
                        ExportCategory::CadDxf,
                        "Export TIN to DXF R12 (3DFACE)",
                        &format!("{surf_name}_tin.dxf"),
                        "DXF ASCII",
                        &["dxf"],
                    ) {
                        if let Err(err) = self.state.dispatch_export_tin_dxf(&surf_id, path, true) {
                            self.state.last_error = Some(err.to_string());
                        }
                    }
                }
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(format!("Contours LWPOLYLINE ({surf_name})...")),
                    )
                    .clicked()
                {
                    ui.close();
                    if let Some(path) = self.export_save_file_dialog(
                        ExportCategory::CadDxf,
                        "Export Contours to DXF (LWPOLYLINE)",
                        &format!("{surf_name}_contours.dxf"),
                        "DXF ASCII",
                        &["dxf"],
                    ) {
                        if let Err(err) = self.state.dispatch_export_contours_dxf(
                            &surf_id,
                            path,
                            ContourDxfMode::LwPolyline,
                        ) {
                            self.state.last_error = Some(err.to_string());
                        }
                    }
                }
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(format!("Contours 3D POLYLINE ({surf_name})...")),
                    )
                    .clicked()
                {
                    ui.close();
                    if let Some(path) = self.export_save_file_dialog(
                        ExportCategory::CadDxf,
                        "Export Contours to DXF R12 (3D POLYLINE)",
                        &format!("{surf_name}_contours_3d.dxf"),
                        "DXF ASCII",
                        &["dxf"],
                    ) {
                        if let Err(err) = self.state.dispatch_export_contours_dxf(
                            &surf_id,
                            path,
                            ContourDxfMode::Polyline3D,
                        ) {
                            self.state.last_error = Some(err.to_string());
                        }
                    }
                }
            } else {
                ui.weak("Import a surface to export TIN / Contours");
            }

            if ui
                .add_enabled(
                    !busy && has_section,
                    egui::Button::new("Cross-Section 2D Sheet (DXF)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::CadDxf,
                    "Export Cross-Section DXF (2D Sheet)",
                    "cross_section_2d.dxf",
                    "DXF ASCII",
                    &["dxf"],
                ) {
                    let mode = SectionDxfMode::Sheet2D {
                        vertical_exaggeration: self.state.section.view.effective_ve(),
                        row_spacing_m: 0.0,
                        col_spacing_m: 0.0,
                        columns: 1,
                    };
                    if let Err(err) = self.state.dispatch_export_single_section_dxf(path, mode) {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(
                    !busy && has_section,
                    egui::Button::new("Cross-Section 3D UTM (DXF)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::CadDxf,
                    "Export Cross-Section DXF (3D UTM)",
                    "cross_section_3d.dxf",
                    "DXF ASCII",
                    &["dxf"],
                ) {
                    if let Err(err) = self
                        .state
                        .dispatch_export_single_section_dxf(path, SectionDxfMode::Utm3D)
                    {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(
                    !busy && has_batch,
                    egui::Button::new("Batch Sections 2D Sheet (DXF)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::CadDxf,
                    "Export Batch Cross-Sections DXF (2D Sheet)",
                    "batch_sections_2d.dxf",
                    "DXF ASCII",
                    &["dxf"],
                ) {
                    let mode = SectionDxfMode::Sheet2D {
                        vertical_exaggeration: self.state.section.view.effective_ve(),
                        row_spacing_m: 0.0,
                        col_spacing_m: 0.0,
                        columns: 1,
                    };
                    if let Err(err) = self.state.dispatch_export_batch_sections_dxf(path, mode) {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(
                    !busy && has_batch,
                    egui::Button::new("Batch Sections 3D UTM (DXF)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::CadDxf,
                    "Export Batch Cross-Sections DXF (3D UTM)",
                    "batch_sections_3d.dxf",
                    "DXF ASCII",
                    &["dxf"],
                ) {
                    if let Err(err) = self
                        .state
                        .dispatch_export_batch_sections_dxf(path, SectionDxfMode::Utm3D)
                    {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }

            ui.separator();
            ui.label(RichText::new("CSV Reports").strong());

            if ui
                .add_enabled(
                    !busy && has_cut_fill,
                    egui::Button::new("Cut/Fill Volume (CSV)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::ReportCsvOrExcel,
                    "Export Cut/Fill Volume Report (CSV)",
                    "volume_cut_fill.csv",
                    "CSV",
                    &["csv"],
                ) {
                    if let Err(err) = self.state.dispatch_export_cut_fill_csv(path) {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(
                    !busy && has_sr,
                    egui::Button::new("Multi-Seam SR + Uncovered (CSV)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::ReportCsvOrExcel,
                    "Export Multi-Seam SR Report (CSV)",
                    "multi_seam_sr.csv",
                    "CSV",
                    &["csv"],
                ) {
                    if let Err(err) = self.state.dispatch_export_multi_seam_sr_csv(path) {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(
                    !busy && has_overdig,
                    egui::Button::new("Overdig / Underdig (CSV)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::ReportCsvOrExcel,
                    "Export Overdig/Underdig Report (CSV)",
                    "overdig_underdig.csv",
                    "CSV",
                    &["csv"],
                ) {
                    if let Err(err) = self.state.dispatch_export_overdig_csv(path) {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(
                    !busy && has_section,
                    egui::Button::new("Cross-Section Points (CSV)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::ReportCsvOrExcel,
                    "Export Cross-Section Points (CSV)",
                    "cross_section.csv",
                    "CSV",
                    &["csv"],
                ) {
                    if let Err(err) = self.state.dispatch_export_single_section_csv(path) {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
            if ui
                .add_enabled(
                    !busy && has_batch,
                    egui::Button::new("Batch Sections Points (CSV)..."),
                )
                .clicked()
            {
                ui.close();
                if let Some(path) = self.export_save_file_dialog(
                    ExportCategory::ReportCsvOrExcel,
                    "Export Batch Cross-Sections (CSV)",
                    "batch_sections.csv",
                    "CSV",
                    &["csv"],
                ) {
                    if let Err(err) = self.state.dispatch_export_batch_sections_csv(path) {
                        self.state.last_error = Some(err.to_string());
                    }
                }
            }
        });
    }

    fn trigger_import_cad_group_dgn(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open / Import CAD Group (.hvxgrp / .dgn)")
            .add_filter(
                "Havex Group / MineScape Design (.hvxgrp, .dgn)",
                &["hvxgrp", "dgn"],
            )
            .pick_file()
        {
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("hvxgrp"))
            {
                if let Err(err) = self.state.open_hvxgrp_file(path) {
                    self.state.last_error = Some(err.to_string());
                }
            } else if let Err(err) = self
                .state
                .open_dgn_import_dialog_for_group(path, false, None)
            {
                self.state.last_error = Some(err.to_string());
            }
        }
    }

    fn trigger_import_cad_layer_into_group(&mut self, target_group: String) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title(format!(
                "Import Layer into '{target_group}' (DXF / DGN / HVXGRP)"
            ))
            .add_filter("CAD Files (DXF / DGN / HVXGRP)", &["dxf", "dgn", "hvxgrp"])
            .pick_file()
        {
            if is_dgn_path(&path) {
                if let Err(err) =
                    self.state
                        .open_dgn_import_dialog_for_group(path, false, Some(target_group))
                {
                    self.state.last_error = Some(err.to_string());
                }
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("hvxgrp"))
            {
                if let Err(err) = self.state.open_hvxgrp_file(path) {
                    self.state.last_error = Some(err.to_string());
                }
            } else {
                self.state
                    .open_dxf_import_group_dialog_for_group(vec![path], Some(target_group));
            }
        }
    }

    fn trigger_open_surface_group_hvxsfc(&mut self) {
        let mut dlg = rfd::FileDialog::new()
            .set_title("Open Surface Group (.hvxsfc)")
            .add_filter("Havex Surface Group (.hvxsfc)", &["hvxsfc"]);
        if let Some(ref project_dir) = self.state.project_dir {
            let sfc_dir = project_dir.join(PROJECT_SURFACE_DIR);
            if sfc_dir.is_dir() {
                dlg = dlg.set_directory(sfc_dir);
            }
        }
        if let Some(path) = dlg.pick_file() {
            if let Err(err) = self.state.open_hvxsfc_file(path) {
                self.state.last_error = Some(err.to_string());
            }
        }
    }

    fn trigger_import_surface_file(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Import Surface (.hvxsfc / .dxf / .csv / .dat)")
            .add_filter(
                "Surface Files (.hvxsfc, .dxf, .csv, .dat)",
                &["hvxsfc", "dxf", "csv", "dat", "txt", "xyz"],
            )
            .pick_file()
        {
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("hvxsfc"))
            {
                if let Err(err) = self.state.open_hvxsfc_file(path) {
                    self.state.last_error = Some(err.to_string());
                }
            } else {
                self.state.open_import_surface_dialog(path);
            }
        }
    }

    fn handle_layer_action(&mut self, action: LayerTreeAction) {
        if action.evict_hidden {
            self.state.evict_hidden_vram();
        }
        if let Some((cad_id, feat_id)) = action.zoom_to_polygon {
            if let Err(err) =
                self.state
                    .zoom_to_boundary_feature(&cad_id, feat_id, self.viewport_output.aspect)
            {
                self.state.last_error = Some(err.to_string());
            }
        }
        if action.import_cad_group_dgn {
            if self.state.worker.is_busy() {
                self.state.status_message =
                    "Wait for active background job to finish before importing.".to_string();
            } else {
                self.pending_import_dialog = Some(PendingImportDialog::CadGroupDgn);
            }
        }
        if let Some(group_name) = action.import_cad_layer_into_group {
            if self.state.worker.is_busy() {
                self.state.status_message =
                    "Wait for active background job to finish before importing.".to_string();
            } else {
                self.pending_import_dialog =
                    Some(PendingImportDialog::CadLayerIntoGroup(group_name));
            }
        }
        if action.open_surface_group_hvxsfc {
            if self.state.worker.is_busy() {
                self.state.status_message =
                    "Wait for active background job to finish before opening.".to_string();
            } else {
                self.pending_import_dialog = Some(PendingImportDialog::SurfaceGroupHvxsfc);
            }
        }
        if action.refresh_cad_groups {
            self.state.refresh_project_groups();
        }
        if let Some(target) = action.relink_external_target {
            self.pending_import_dialog = Some(PendingImportDialog::RelinkExternal(target));
        }
    }

    fn trigger_relink_external(&mut self, target: ExternalTargetRef) {
        if let Some(new_path) = rfd::FileDialog::new()
            .set_title("Relink External File")
            .add_filter("Spatial / CAD Files", &["dgn", "dxf", "dat", "csv"])
            .pick_file()
        {
            if let Err(err) = self.state.relink_external_asset(target, new_path) {
                self.state.last_error = Some(err.to_string());
            }
        }
    }

    fn handle_project_explorer_action(&mut self, action: ProjectExplorerAction) {
        if action.open_project {
            self.trigger_open_project();
        }
        if action.refresh_workspace && !self.state.worker.is_busy() {
            self.state.dispatch_refresh_workspace();
        }
        if let Some(path) = action.open_file {
            if let Err(err) = self.state.open_workspace_file(path) {
                self.state.last_error = Some(err.to_string());
            }
        }
        if let Some(dgn_path) = action.convert_dgn_to_hvxgrp {
            if let Err(err) = self.state.open_convert_project_dgn_modal(dgn_path) {
                self.state.last_error = Some(err.to_string());
            }
        }
        if let Some(target) = action.adopt_external_target {
            if let Err(err) = self.state.open_adopt_asset_modal(target) {
                self.state.last_error = Some(err.to_string());
            }
        }
        if let Some(target) = action.toggle_unlock_external_target {
            if let Err(err) = self.state.request_toggle_unlock_external(target) {
                self.state.last_error = Some(err.to_string());
            }
        }
        if let Some(target) = action.relink_external_target {
            self.pending_import_dialog = Some(PendingImportDialog::RelinkExternal(target));
        }
        if let Some(trash_id) = action.restore_trash_id {
            if let Err(err) = self.state.request_restore_trash_entry(&trash_id) {
                self.state.last_error = Some(err.to_string());
            }
        }
        if let Some(trash_id) = action.purge_trash_id {
            self.state.open_purge_trash_modal(&trash_id);
        }
        if action.empty_trash {
            self.state.open_empty_trash_modal();
        }
    }
}

struct HavexTabViewer<'a> {
    state: &'a mut AppState,
    texture_id: Option<TextureId>,
    layer_action: LayerTreeAction,
    project_explorer_action: ProjectExplorerAction,
    viewport_output: ViewportFrameOutput,
}

impl TabViewer for HavexTabViewer<'_> {
    type Tab = PanelTab;

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        match tab {
            PanelTab::ProjectExplorer => egui::Id::unique("havex_tab_project_explorer"),
            PanelTab::LayerTree => egui::Id::unique("havex_tab_layer_tree"),
            PanelTab::Viewport3D => egui::Id::unique("havex_tab_viewport_3d"),
            PanelTab::CrossSection => egui::Id::unique("havex_tab_cross_section"),
            PanelTab::BatchSection => egui::Id::unique("havex_tab_batch_section"),
            PanelTab::VolumeSr => egui::Id::unique("havex_tab_volume_sr"),
            PanelTab::ExportToHavvr => egui::Id::unique("havex_tab_export_to_havvr"),
            PanelTab::Diagnostics => egui::Id::unique("havex_tab_diagnostics"),
        }
    }

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        let label = match tab {
            PanelTab::ProjectExplorer => "Project Explorer".to_owned(),
            PanelTab::LayerTree => "Layer Tree".to_owned(),
            PanelTab::Viewport3D => "Viewport 3D".to_owned(),
            PanelTab::CrossSection => "Cross-Section 2D".to_owned(),
            PanelTab::BatchSection => "Batch Section".to_owned(),
            PanelTab::VolumeSr => "Volume & SR".to_owned(),
            PanelTab::ExportToHavvr => "Export to Havvr".to_owned(),
            PanelTab::Diagnostics => {
                if let Some(ref rep) = self.state.last_import_report {
                    let hard = rep.hard_warning_count();
                    if hard > 0 {
                        format!("Diagnostics ({hard} HARD)")
                    } else {
                        "Diagnostics".to_owned()
                    }
                } else {
                    "Diagnostics".to_owned()
                }
            }
        };
        crate::theme::text_ui_medium(label, crate::theme::SIZE_UI).into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        match tab {
            PanelTab::ProjectExplorer => {
                self.project_explorer_action = show_project_explorer(ui, self.state);
            }
            PanelTab::LayerTree => {
                self.layer_action = show_layer_tree(ui, self.state);
            }
            PanelTab::Viewport3D => {
                self.viewport_output = show_viewport3d(ui, self.state, self.texture_id);
            }
            PanelTab::CrossSection => {
                show_cross_section_panel(ui, self.state);
            }
            PanelTab::BatchSection => {
                show_batch_section_panel(ui, self.state);
            }
            PanelTab::VolumeSr => {
                show_volume_panel(ui, self.state);
            }
            PanelTab::ExportToHavvr => {
                show_export_havvr_panel(ui, self.state);
            }
            PanelTab::Diagnostics => {
                show_diagnostics_panel(ui, self.state);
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
        // Poll & synchronize Build TIN dialog live 3D preview (non-blocking).
        self.state
            .poll_build_tin_preview(self.viewport_output.aspect);

        // Global Ctrl+S shortcut for Save Project (routes to Save Project As in Standalone mode).
        if !self.state.worker.is_busy()
            && ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::S,
                ))
            })
        {
            self.trigger_save_project();
        }

        // Execute any deferred OS file-picker dialog after context menus have closed cleanly.
        if let Some(req) = self.pending_import_dialog.take() {
            match req {
                PendingImportDialog::CadGroupDgn => self.trigger_import_cad_group_dgn(),
                PendingImportDialog::CadLayerIntoGroup(group_name) => {
                    self.trigger_import_cad_layer_into_group(group_name);
                }
                PendingImportDialog::SurfaceGroupHvxsfc => self.trigger_open_surface_group_hvxsfc(),
                PendingImportDialog::ImportSurfaceFile => self.trigger_import_surface_file(),
                PendingImportDialog::RelinkExternal(target) => {
                    self.trigger_relink_external(target);
                }
            }
        }

        // Main Menu Bar
        egui::Panel::top("havex_menu_bar").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                let busy = self.state.worker.is_busy();
                ui.menu_button("File", |ui| {
                    ui.set_min_width(200.0);
                    if ui
                        .add_enabled(!busy, egui::Button::new("Open Project..."))
                        .clicked()
                    {
                        ui.close();
                        self.trigger_open_project();
                    }
                    let save_label = if self.state.is_project_mode() {
                        "Save Project (Ctrl+S)"
                    } else {
                        "Save Project... (Ctrl+S)"
                    };
                    if ui
                        .add_enabled(!busy, egui::Button::new(save_label))
                        .clicked()
                    {
                        ui.close();
                        self.trigger_save_project();
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Save Project As..."))
                        .clicked()
                    {
                        ui.close();
                        self.trigger_save_project_as();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(!busy, egui::Button::new("Open Surface Group (.hvxsfc)..."))
                        .clicked()
                    {
                        ui.close();
                        self.pending_import_dialog = Some(PendingImportDialog::SurfaceGroupHvxsfc);
                    }
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::new("Import Surface (DXF / CSV / .dat)..."),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.pending_import_dialog = Some(PendingImportDialog::ImportSurfaceFile);
                    }
                    ui.separator();
                    if ui.button("Project Settings...").clicked() {
                        ui.close();
                        self.state.open_project_settings_dialog();
                    }
                    ui.separator();
                    self.show_export_menu(ui, busy);
                });
            });
        });

        // CAD Icon Toolbar (below main menu bar)
        egui::Panel::top("havex_toolbar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if cad_icon_button(
                    ui,
                    CadToolIcon::FitExtents,
                    false,
                    "Fit (F): zoom extents to all active data",
                )
                .clicked()
                {
                    if let Err(err) = self
                        .state
                        .fit_camera_to_visible(self.viewport_output.aspect)
                    {
                        self.state.last_error = Some(err.to_string());
                    }
                }
                if cad_icon_button(
                    ui,
                    CadToolIcon::TopView,
                    false,
                    "Top (T): perpendicular top-down plan view (North up, East right)",
                )
                .clicked()
                {
                    self.state.set_top_view_north_up();
                }
                let is_ortho = self.state.project_settings.viewport_projection
                    == havex_domain::ViewportProjection::Orthographic;
                let proj_tooltip = if is_ortho {
                    "Projection: Orthographic (Parallel)\nClick to switch to Perspective (3D)"
                } else {
                    "Projection: Perspective (3D)\nClick to switch to Orthographic (Parallel)"
                };
                if cad_icon_button(ui, CadToolIcon::ProjectionMode, is_ortho, proj_tooltip)
                    .clicked()
                {
                    self.state.toggle_viewport_projection();
                }
                let zoom_win_active = self.state.interaction_mode == InteractionMode::ZoomWindow;
                if cad_icon_button(
                    ui,
                    CadToolIcon::ZoomWindow,
                    zoom_win_active,
                    "Zoom Window (W): drag a rectangle in viewport to zoom into selected area",
                )
                .clicked()
                {
                    self.state.zoom_window_start = None;
                    self.state.interaction_mode = if zoom_win_active {
                        InteractionMode::Navigate
                    } else {
                        InteractionMode::ZoomWindow
                    };
                }
                if cad_icon_button(
                    ui,
                    CadToolIcon::XyzAxis,
                    self.state.show_pivot_axis,
                    "XYZ Axis (Shift+A): toggle XYZ axis | C: set 3D rotation pivot at cursor (vertex-priority snap)",
                )
                .clicked()
                {
                    self.state.show_pivot_axis = !self.state.show_pivot_axis;
                }
                let ann_count = self.state.total_annotation_count();
                let ann_status = if self.state.show_annotations {
                    "ON"
                } else {
                    "OFF"
                };
                let ann_tooltip = if ann_count > 0 {
                    format!(
                        "Annotation: {ann_status} ({ann_count})\nON/OFF tampilan Annotation DXF (AcadAnnotative, MTEXT, DIMENSION, MLEADER, ATTRIB, layer/style annotation); entitas TEXT biasa tetap terpisah"
                    )
                } else {
                    format!(
                        "Annotation: {ann_status}\nON/OFF tampilan Annotation DXF (AcadAnnotative, MTEXT, DIMENSION, MLEADER, ATTRIB, layer/style annotation); entitas TEXT biasa tetap terpisah"
                    )
                };
                if cad_icon_button(
                    ui,
                    CadToolIcon::Annotation,
                    self.state.show_annotations,
                    &ann_tooltip,
                )
                .clicked()
                {
                    self.state.show_annotations = !self.state.show_annotations;
                }
                let bg = self.state.project_settings.viewport_background;
                let bg_tooltip = format!(
                    "Cycle Background Colour\nCurrent: {}\nClick to cycle: Default -> Black -> White -> Blue",
                    bg.label()
                );
                if cad_icon_button(ui, CadToolIcon::CycleBackground, false, &bg_tooltip).clicked() {
                    self.state.cycle_viewport_background();
                }

                ui.separator();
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

                let units = &self.state.project_settings.units;
                let (ax, ay, az) = units.axis_labels.labels();
                if let Some(pick) = active_pick {
                    ui.monospace(format!(
                        "{ax}: {} | {ay}: {} | {az}: {} | Layer: {} | Tri #{} | Slope: {}",
                        units.format_length(pick.point.x),
                        units.format_length(pick.point.y),
                        units.format_length(pick.point.z),
                        pick.layer_name,
                        pick.triangle_index,
                        units.format_slope_deg(pick.slope_deg),
                    ));
                } else {
                    ui.monospace(format!(
                        "{ax}: --- | {ay}: --- | {az}: --- | Layer: --- | Tri: ---"
                    ));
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

        // Central Dockable Area (Layer Tree + Project Explorer + Viewport 3D)
        let mut viewer = HavexTabViewer {
            state: &mut self.state,
            texture_id: tex_id,
            layer_action: LayerTreeAction::default(),
            project_explorer_action: ProjectExplorerAction::default(),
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
        let project_explorer_action = viewer.project_explorer_action;
        self.viewport_output = viewer.viewport_output;
        self.handle_layer_action(layer_action);
        self.handle_project_explorer_action(project_explorer_action);
        self.handle_drag_and_drop(&ctx);
        self.show_dgn_import_modal(&ctx);
        self.show_dxf_import_group_modal(&ctx);
        self.show_group_dialog_modal(&ctx);
        self.show_layer_transfer_modal(&ctx);
        self.show_build_tin_dialog_modal(&ctx);
        self.show_init_project_modal(&ctx);
        self.show_adopt_asset_modal(&ctx);
        self.show_unlock_external_modal(&ctx);
        self.show_convert_dgn_modal(&ctx);
        self.show_readonly_save_modal(&ctx);
        self.show_dgn_conflict_modal(&ctx);
        self.show_delete_confirm_modal(&ctx);
        self.show_trash_confirm_modal(&ctx);
        show_project_settings_modal(&ctx, &mut self.state);
        self.state.tick_live_save();

        if self.state.worker.is_busy()
            || self.state.build_tin_preview.has_pending_work()
            || self.pending_import_dialog.is_some()
        {
            ctx.request_repaint();
        } else if self.state.live_save_dirty && self.state.is_live_save_eligible() {
            ctx.request_repaint_after(std::time::Duration::from_millis(
                self.state.live_save_debounce_ms.max(100),
            ));
        }
    }

    fn on_exit(&mut self) {
        let _ = self.state.flush_live_save_sync();
    }
}

fn is_dgn_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("dgn"))
}

impl HavexApp {
    fn handle_drag_and_drop(&mut self, ctx: &egui::Context) {
        let is_hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if is_hovering {
            let rect = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("havex_file_drop_overlay"),
            ));
            painter.rect_filled(rect, 0.0, Color32::from_black_alpha(150));
            painter.rect_stroke(
                rect.shrink(12.0),
                6.0,
                egui::Stroke::new(2.0, Color32::from_rgb(100, 180, 255)),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drop .dgn (Import CAD Group) or .dxf (Choose CAD Group)",
                egui::FontId::proportional(20.0),
                Color32::WHITE,
            );
        }

        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.state.handle_dropped_files(dropped);
        }
    }

    fn show_dxf_import_group_modal(&mut self, ctx: &egui::Context) {
        let mut submit = false;
        let mut close_modal = false;

        let existing_groups: Vec<String> = self
            .state
            .ordered_cad_groups()
            .into_iter()
            .map(|(g, _)| g)
            .collect();

        if let Some(dialog) = self.state.dxf_import_group_dialog.as_mut() {
            if existing_groups.is_empty() {
                dialog.create_new_group = true;
            } else if !dialog.create_new_group
                && !existing_groups.iter().any(|g| g == &dialog.selected_group)
            {
                dialog.selected_group = existing_groups[0].clone();
            }

            let first_name = dialog
                .paths
                .first()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("drawing.dxf");
            let file_summary = if dialog.paths.len() > 1 {
                format!("{first_name} (+{} more)", dialog.paths.len() - 1)
            } else {
                first_name.to_string()
            };

            let mut open = true;
            egui::Window::new("Import DXF into Group (.hvxgrp)")
                .id(egui::Id::unique("havex_dxf_import_group_modal"))
                .order(egui::Order::Foreground)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(440.0)
                .show(ctx, |ui| {
                    ui.small(format!("File: {file_summary}"));
                    ui.add_space(4.0);

                    let mut enter_pressed = false;

                    if existing_groups.is_empty() {
                        ui.label("New Group (.hvxgrp):");
                        let grp_edit = ui.add(
                            egui::TextEdit::singleline(&mut dialog.new_group_name)
                                .hint_text("Type new group name (e.g. pit8.hvxgrp)...")
                                .desired_width(f32::INFINITY),
                        );
                        if grp_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            enter_pressed = true;
                        }
                    } else {
                        ui.label("Target Group (.hvxgrp):");
                        let selected_lbl = if dialog.create_new_group {
                            "+ New Group (.hvxgrp)..."
                        } else {
                            dialog.selected_group.as_str()
                        };
                        egui::ComboBox::from_id_salt("dxf_drop_cad_group_combo")
                            .width(ui.available_width())
                            .selected_text(selected_lbl)
                            .show_ui(ui, |ui| {
                                for g in &existing_groups {
                                    if ui
                                        .selectable_label(
                                            !dialog.create_new_group && dialog.selected_group == *g,
                                            g,
                                        )
                                        .clicked()
                                    {
                                        dialog.create_new_group = false;
                                        dialog.selected_group = g.clone();
                                    }
                                }
                                ui.separator();
                                if ui
                                    .selectable_label(
                                        dialog.create_new_group,
                                        "+ New Group (.hvxgrp)...",
                                    )
                                    .clicked()
                                {
                                    dialog.create_new_group = true;
                                }
                            });
                        if dialog.create_new_group {
                            let grp_edit = ui.add(
                                egui::TextEdit::singleline(&mut dialog.new_group_name)
                                    .hint_text("Type new group name (e.g. pit8.hvxgrp)...")
                                    .desired_width(f32::INFINITY),
                            );
                            if grp_edit.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                enter_pressed = true;
                            }
                        }
                    }

                    ui.add_space(6.0);
                    ui.separator();

                    // Top default option: merge all DXF entities into 1 layer.
                    if dialog.paths.len() == 1 {
                        ui.checkbox(
                            &mut dialog.merge_into_single_layer,
                            "Gabung jadi 1 layer (default)",
                        );
                        if dialog.merge_into_single_layer {
                            ui.horizontal(|ui| {
                                ui.label("Nama layer:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut dialog.single_layer_name)
                                        .desired_width(f32::INFINITY),
                                );
                            });
                        }

                        if !dialog.dxf_layers.is_empty() {
                            ui.add_space(4.0);
                            if !dialog.merge_into_single_layer {
                                ui.horizontal(|ui| {
                                    ui.small(format!(
                                        "Layer internal DXF ({} ditemukan):",
                                        dialog.dxf_layers.len()
                                    ));
                                    if ui.small_button("Select All").clicked() {
                                        dialog.selected_dxf_layers.fill(true);
                                    }
                                    if ui.small_button("Select None").clicked() {
                                        dialog.selected_dxf_layers.fill(false);
                                    }
                                });
                                egui::ScrollArea::vertical()
                                    .max_height(200.0)
                                    .show(ui, |ui| {
                                        for (idx, layer) in dialog.dxf_layers.iter().enumerate() {
                                            if let Some(checked) =
                                                dialog.selected_dxf_layers.get_mut(idx)
                                            {
                                                ui.horizontal(|ui| {
                                                    ui.checkbox(checked, &layer.name);
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.small(format!(
                                                                "{} pts | {} lines | {} 3DF | {} txt",
                                                                layer.point_count,
                                                                layer.line_count,
                                                                layer.triangle_count,
                                                                layer.text_count
                                                            ));
                                                        },
                                                    );
                                                });
                                            }
                                        }
                                    });
                            } else {
                                ui.small(format!(
                                    "{} layer internal DXF akan digabung ke 1 layer (style & warna tetap utuh).",
                                    dialog.dxf_layers.len()
                                ));
                            }
                        }
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Jika nama layer bentrok:");
                        ui.selectable_value(
                            &mut dialog.conflict_policy,
                            LayerConflictPolicy::AutoRename,
                            "Auto-Rename",
                        );
                        ui.selectable_value(
                            &mut dialog.conflict_policy,
                            LayerConflictPolicy::Overwrite,
                            "Timpa",
                        );
                        ui.selectable_value(
                            &mut dialog.conflict_policy,
                            LayerConflictPolicy::Merge,
                            "Gabung",
                        );
                    });

                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_modal = true;
                    }

                    if let Some(ref err) = dialog.error {
                        ui.label(RichText::new(err).color(Color32::from_rgb(245, 110, 110)));
                    }

                    let target_group = if dialog.create_new_group {
                        dialog.new_group_name.trim().to_string()
                    } else {
                        dialog.selected_group.trim().to_string()
                    };
                    let has_selected_layers = dialog.paths.len() > 1
                        || dialog.merge_into_single_layer
                        || dialog.dxf_layers.is_empty()
                        || dialog.selected_dxf_layers.iter().any(|&s| s);
                    let can_submit = !target_group.is_empty() && has_selected_layers;

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(can_submit, egui::Button::new("Import & Save .hvxgrp"))
                            .clicked()
                            || (enter_pressed && can_submit)
                        {
                            submit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                    });
                });

            if !open {
                close_modal = true;
            }
        }

        if submit {
            if let Err(err) = self.state.confirm_dxf_import_into_hvxgrp() {
                if let Some(dialog) = self.state.dxf_import_group_dialog.as_mut() {
                    dialog.error = Some(err.to_string());
                }
            }
        } else if close_modal {
            self.state.dxf_import_group_dialog = None;
        }
    }

    fn show_dgn_import_modal(&mut self, ctx: &egui::Context) {
        let mut do_import: Option<(std::path::PathBuf, Vec<String>, Option<String>)> = None;
        let mut close_modal = false;

        if let Some(modal) = self.state.dgn_import_modal.as_mut() {
            let file_label = modal
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("design.dgn")
                .to_string();
            let [ox, oy, oz] = modal.summary.origin;
            let target_group = modal.target_group.clone();
            let existing_groups = self.state.cad_groups.clone();

            let mut open = true;
            let modal_id = egui::Id::unique("havex_dgn_import_modal");
            egui::Window::new(format!("Import MineScape .dgn — {file_label}"))
                .id(modal_id)
                .order(egui::Order::Foreground)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(440.0)
                .show(ctx, |ui| {
                    ui.small(format!(
                        "Design Origin (UTM): E={ox:.3} m, N={oy:.3} m, Z={oz:.3} m"
                    ));
                    if let Some(ref grp) = target_group {
                        ui.small(format!(
                            "Selected layers will be merged into group '{grp}'."
                        ));
                    } else if let Some(ref existing) = modal.conflicting_group.clone() {
                        ui.add_space(4.0);
                        egui::Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 24))
                            .stroke(egui::Stroke::new(
                                1.0,
                                Color32::from_rgb(217, 119, 6),
                            ))
                            .corner_radius(4.0)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.colored_label(
                                    Color32::from_rgb(245, 180, 70),
                                    format!(
                                        "Group '{existing}' sudah ada. Pilih gabung (Merge) atau pisah dengan nama custom:"
                                    ),
                                );
                                ui.horizontal(|ui| {
                                    ui.radio_value(
                                        &mut modal.conflict_mode,
                                        DgnGroupConflictMode::Merge,
                                        format!("Merge ke '{existing}'"),
                                    );
                                    ui.radio_value(
                                        &mut modal.conflict_mode,
                                        DgnGroupConflictMode::SeparateCustom,
                                        "Pisah (Nama Custom)",
                                    );
                                });
                                if modal.conflict_mode == DgnGroupConflictMode::SeparateCustom {
                                    ui.horizontal(|ui| {
                                        ui.label("Nama Group:");
                                        ui.add(
                                            egui::TextEdit::singleline(
                                                &mut modal.custom_group_name,
                                            )
                                            .desired_width(220.0)
                                            .hint_text("e.g. pit8_v2"),
                                        );
                                    });
                                }
                            });
                        ui.add_space(4.0);
                    } else {
                        ui.small(format!(
                            "Selected layers will be imported as group '{file_label}' under CAD Layers."
                        ));
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button("Select All").clicked() {
                            modal.selected.fill(true);
                        }
                        if ui.small_button("Select None").clicked() {
                            modal.selected.fill(false);
                        }
                    });
                    ui.separator();

                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for (idx, layer) in modal.summary.layers.iter().enumerate() {
                                if let Some(checked) = modal.selected.get_mut(idx) {
                                    ui.horizontal(|ui| {
                                        ui.checkbox(checked, &layer.name);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.small(format!(
                                                    "{} pts | {} lines | {} poly | {} txt",
                                                    layer.point_count,
                                                    layer.line_count,
                                                    layer.polygon_count,
                                                    layer.text_count
                                                ));
                                            },
                                        );
                                    });
                                }
                            }
                        });

                    ui.separator();
                    let selected_names: Vec<String> = modal
                        .summary
                        .layers
                        .iter()
                        .zip(modal.selected.iter())
                        .filter(|&(_, &sel)| sel)
                        .map(|(l, _)| l.name.clone())
                        .collect();

                    if selected_names.len() > crate::state::DGN_AUTO_COLD_LAYER_THRESHOLD {
                        ui.small(format!(
                            "Selecting >{} layers: layers will start hidden (on-demand) to save RAM — check layers in Layer Tree to display.",
                            crate::state::DGN_AUTO_COLD_LAYER_THRESHOLD
                        ));
                    }

                    let custom_trimmed = modal.custom_group_name.trim();
                    let custom_conflict = modal.conflicting_group.is_some()
                        && modal.conflict_mode == DgnGroupConflictMode::SeparateCustom
                        && (custom_trimmed.is_empty()
                            || existing_groups
                                .iter()
                                .any(|g| g.eq_ignore_ascii_case(custom_trimmed)));
                    if custom_conflict {
                        ui.colored_label(
                            Color32::from_rgb(239, 68, 68),
                            if custom_trimmed.is_empty() {
                                "Nama group custom tidak boleh kosong."
                            } else {
                                "Nama group custom sudah dipakai; gunakan nama lain."
                            },
                        );
                    }

                    let resolved_target_group = if target_group.is_some() {
                        target_group.clone()
                    } else if let Some(ref existing) = modal.conflicting_group {
                        match modal.conflict_mode {
                            DgnGroupConflictMode::Merge => Some(existing.clone()),
                            DgnGroupConflictMode::SeparateCustom => {
                                Some(custom_trimmed.to_string())
                            }
                        }
                    } else {
                        None
                    };

                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !selected_names.is_empty() && !custom_conflict,
                                egui::Button::new(format!(
                                    "Import Selected ({})",
                                    selected_names.len()
                                )),
                            )
                            .clicked()
                        {
                            do_import =
                                Some((modal.path.clone(), selected_names, resolved_target_group));
                            close_modal = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                    });
                });

            if !open {
                close_modal = true;
            }
        }

        if close_modal {
            self.state.dgn_import_modal = None;
        }
        if let Some((path, layers, target_group)) = do_import {
            if let Err(err) =
                self.state
                    .import_dgn_cad_layers_into_group(&path, &layers, target_group.as_deref())
            {
                self.state.last_error = Some(err.to_string());
            }
        }
    }

    fn show_group_dialog_modal(&mut self, ctx: &egui::Context) {
        let mut submit: Option<(GroupDialogMode, String)> = None;
        let mut close_modal = false;

        if let Some(dialog) = self.state.group_dialog.as_mut() {
            let (title, action_label) = match &dialog.mode {
                GroupDialogMode::Create {
                    domain: GroupDomain::Cad,
                } => ("New CAD Group", "Create"),
                GroupDialogMode::Create {
                    domain: GroupDomain::Surface,
                } => ("New Surface Group", "Create"),
                GroupDialogMode::Rename {
                    domain: GroupDomain::Cad,
                    ..
                } => ("Rename CAD Group", "Rename"),
                GroupDialogMode::Rename {
                    domain: GroupDomain::Surface,
                    ..
                } => ("Rename Surface Group", "Rename"),
            };

            let mut open = true;
            egui::Window::new(title)
                .id(egui::Id::unique("havex_group_dialog_modal"))
                .order(egui::Order::Foreground)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(300.0)
                .show(ctx, |ui| {
                    ui.label("Group name:");
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut dialog.input_name)
                            .desired_width(f32::INFINITY),
                    );
                    if !edit.has_focus() {
                        edit.request_focus();
                    }
                    let enter_pressed =
                        edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_modal = true;
                    }

                    if let Some(ref err) = dialog.error {
                        ui.label(RichText::new(err).color(Color32::from_rgb(245, 110, 110)));
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let can_submit = !dialog.input_name.trim().is_empty();
                        if ui
                            .add_enabled(can_submit, egui::Button::new(action_label))
                            .clicked()
                            || (enter_pressed && can_submit)
                        {
                            submit = Some((dialog.mode.clone(), dialog.input_name.clone()));
                        }
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                    });
                });

            if !open {
                close_modal = true;
            }
        }

        if let Some((mode, name)) = submit {
            let res = match mode {
                GroupDialogMode::Create {
                    domain: GroupDomain::Cad,
                } => self.state.create_cad_group(&name),
                GroupDialogMode::Create {
                    domain: GroupDomain::Surface,
                } => self.state.create_surface_group(&name),
                GroupDialogMode::Rename {
                    domain: GroupDomain::Cad,
                    old_name,
                } => self.state.rename_cad_group(&old_name, &name),
                GroupDialogMode::Rename {
                    domain: GroupDomain::Surface,
                    old_name,
                } => self.state.rename_surface_group(&old_name, &name),
            };
            match res {
                Ok(_) => {
                    self.state.group_dialog = None;
                }
                Err(err) => {
                    if let Some(dialog) = self.state.group_dialog.as_mut() {
                        dialog.error = Some(err.to_string());
                    }
                }
            }
        } else if close_modal {
            self.state.group_dialog = None;
        }
    }

    fn show_layer_transfer_modal(&mut self, ctx: &egui::Context) {
        let mut submit = false;
        let mut close_modal = false;

        if let Some(dialog) = self.state.layer_transfer_dialog.as_mut() {
            let count = dialog.item_ids.len().max(1);
            let (title, action_label): (String, &str) =
                match (dialog.domain, dialog.target_kind, dialog.mode) {
                    (
                        GroupDomain::Cad,
                        LayerTransferTargetKind::Layers,
                        LayerTransferMode::Move,
                    ) => {
                        let t = if count > 1 {
                            format!("Move {count} CAD Layers to Group")
                        } else {
                            "Move CAD Layer to Group".to_string()
                        };
                        (t, "Move")
                    }
                    (
                        GroupDomain::Cad,
                        LayerTransferTargetKind::Layers,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Copy {count} CAD Layers to Group")
                        } else {
                            "Copy CAD Layer to Group".to_string()
                        };
                        (t, "Copy")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Layers,
                        LayerTransferMode::Move,
                    ) => {
                        let t = if count > 1 {
                            format!("Move {count} Surfaces to Group")
                        } else {
                            "Move Surface to Group".to_string()
                        };
                        (t, "Move")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Layers,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Copy {count} Surfaces to Group")
                        } else {
                            "Copy Surface to Group".to_string()
                        };
                        (t, "Copy")
                    }
                    (
                        GroupDomain::Cad,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Move,
                    ) => {
                        let t = if count > 1 {
                            format!("Move {count} CAD Groups to Group")
                        } else {
                            "Move CAD Group to Group".to_string()
                        };
                        (t, "Move")
                    }
                    (
                        GroupDomain::Cad,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Copy {count} CAD Groups to Group")
                        } else {
                            "Copy CAD Group to Group".to_string()
                        };
                        (t, "Copy")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Move,
                    ) => {
                        let t = if count > 1 {
                            format!("Move {count} Surface Groups to Group")
                        } else {
                            "Move Surface Group to Group".to_string()
                        };
                        (t, "Move")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Copy {count} Surface Groups to Group")
                        } else {
                            "Copy Surface Group to Group".to_string()
                        };
                        (t, "Copy")
                    }
                };

            let mut open = true;
            egui::Window::new(title)
                .id(egui::Id::unique("havex_layer_transfer_modal"))
                .order(egui::Order::Foreground)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(340.0)
                .show(ctx, |ui| {
                    let noun = match dialog.target_kind {
                        LayerTransferTargetKind::Layers => "Selection",
                        LayerTransferTargetKind::Groups => "Groups",
                    };
                    ui.small(format!(
                        "{noun}: {}  (from {})",
                        dialog.layer_name, dialog.source_group
                    ));
                    ui.add_space(4.0);

                    let has_existing = !dialog.available_groups.is_empty();
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(has_existing, |ui| {
                            if ui
                                .radio(!dialog.create_new_group, "Existing group")
                                .clicked()
                            {
                                dialog.create_new_group = false;
                                dialog.error = None;
                            }
                        });
                        if ui.radio(dialog.create_new_group, "New group").clicked() {
                            dialog.create_new_group = true;
                            dialog.error = None;
                        }
                    });

                    let mut enter_pressed = false;
                    if dialog.create_new_group || !has_existing {
                        dialog.create_new_group = true;
                        ui.label("New group name:");
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut dialog.new_group_name)
                                .desired_width(f32::INFINITY),
                        );
                        if !edit.has_focus() {
                            edit.request_focus();
                        }
                        enter_pressed =
                            edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    } else {
                        ui.label("Target group:");
                        egui::ComboBox::from_id_salt("havex_layer_transfer_target_group")
                            .width(ui.available_width())
                            .selected_text(&dialog.selected_group)
                            .show_ui(ui, |ui| {
                                for g in &dialog.available_groups {
                                    ui.selectable_value(&mut dialog.selected_group, g.clone(), g);
                                }
                            });
                    }

                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_modal = true;
                    }

                    if let Some(ref err) = dialog.error {
                        ui.add_space(2.0);
                        ui.label(RichText::new(err).color(Color32::from_rgb(245, 110, 110)));
                    }

                    ui.add_space(6.0);
                    let target_valid = if dialog.create_new_group {
                        !dialog.new_group_name.trim().is_empty()
                    } else {
                        !dialog.selected_group.trim().is_empty()
                    };
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(target_valid, egui::Button::new(action_label))
                            .clicked()
                            || (enter_pressed && target_valid)
                        {
                            submit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                    });
                });

            if !open {
                close_modal = true;
            }
        }

        if submit {
            if let Err(err) = self.state.confirm_layer_transfer_dialog_batch() {
                if let Some(dialog) = self.state.layer_transfer_dialog.as_mut() {
                    dialog.error = Some(err.to_string());
                }
            }
        } else if close_modal {
            self.state.layer_transfer_dialog = None;
        }
    }

    fn show_build_tin_dialog_modal(&mut self, ctx: &egui::Context) {
        if matches!(
            self.state.interaction_mode,
            InteractionMode::PickSurfaceCropBoundary { .. }
        ) {
            return;
        }

        let mut submit = false;
        let mut close_modal = false;
        let mut begin_pick_3d = false;

        let existing_groups = self.state.available_hvxsfc_groups();
        let polygon_layers: Vec<_> = self
            .state
            .boundaries
            .iter()
            .filter(|b| !b.features.is_empty())
            .map(|b| {
                let feats: Vec<(u32, String)> =
                    b.features.iter().map(|f| (f.id, f.label.clone())).collect();
                (b.id.clone(), b.name.clone(), feats)
            })
            .collect();
        let own_poly_count = self
            .state
            .build_tin_dialog
            .as_ref()
            .and_then(|d| match &d.source {
                BuildSurfaceDialogSource::CadLayer { cad_layer_id, .. } => self
                    .state
                    .boundaries
                    .iter()
                    .find(|b| b.id == *cad_layer_id)
                    .map(|b| b.features.len()),
                BuildSurfaceDialogSource::ExternalFile { .. } => None,
            })
            .unwrap_or(0);
        let source_has_own_polygons = own_poly_count > 0;
        let can_crop = source_has_own_polygons || !polygon_layers.is_empty();
        let has_project = self.state.project_dir.is_some();
        let preview_status = self.state.build_tin_preview.status.clone();

        if let Some(dialog) = self.state.build_tin_dialog.as_mut() {
            if existing_groups.is_empty() {
                dialog.create_new_group = true;
            } else if !dialog.create_new_group
                && !existing_groups.iter().any(|g| g == &dialog.selected_group)
            {
                dialog.selected_group = existing_groups[0].clone();
            }

            let (window_title, source_summary) = match &dialog.source {
                BuildSurfaceDialogSource::CadLayer {
                    source_layer_name, ..
                } => (
                    "Convert to TIN / Save Surface (.hvxsfc)",
                    format!("Source CAD Layer: {source_layer_name}"),
                ),
                BuildSurfaceDialogSource::ExternalFile { path } => (
                    "Import Surface (.hvxsfc)",
                    format!(
                        "Source File: {}",
                        path.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("surface")
                    ),
                ),
            };

            let mut open = true;
            let content_rect = ctx.content_rect();
            egui::Window::new(window_title)
                .id(egui::Id::unique("havex_build_tin_dialog_modal"))
                .order(egui::Order::Foreground)
                .default_pos(egui::pos2(
                    content_rect.left() + 300.0,
                    content_rect.top() + 72.0,
                ))
                .pivot(egui::Align2::LEFT_TOP)
                .open(&mut open)
                .collapsible(true)
                .resizable(true)
                .default_width(420.0)
                .show(ctx, |ui| {
                    ui.small(&source_summary);
                    if has_project {
                        ui.small("Baked mesh will be saved into surface/<group>.hvxsfc.");
                    } else {
                        ui.small("Standalone mode: baked mesh stays in memory (open a project to persist to surface/*.hvxsfc).");
                    }
                    ui.add_space(4.0);

                    let mut enter_pressed = false;

                    // Target Surface Group (.hvxsfc)
                    if existing_groups.is_empty() {
                        ui.label("New Surface Group (.hvxsfc):");
                        let grp_edit = ui.add(
                            egui::TextEdit::singleline(&mut dialog.new_group_name)
                                .hint_text("Type new surface group (e.g. topo.hvxsfc)...")
                                .desired_width(f32::INFINITY),
                        );
                        if grp_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            enter_pressed = true;
                        }
                    } else {
                        ui.label("Target Surface Group (.hvxsfc):");
                        let selected_lbl = if dialog.create_new_group {
                            "+ New Surface Group (.hvxsfc)..."
                        } else {
                            dialog.selected_group.as_str()
                        };
                        egui::ComboBox::from_id_salt("build_tin_surface_group_combo")
                            .width(ui.available_width())
                            .selected_text(selected_lbl)
                            .show_ui(ui, |ui| {
                                for g in &existing_groups {
                                    if ui
                                        .selectable_label(
                                            !dialog.create_new_group && dialog.selected_group == *g,
                                            g,
                                        )
                                        .clicked()
                                    {
                                        dialog.create_new_group = false;
                                        dialog.selected_group = g.clone();
                                    }
                                }
                                ui.separator();
                                if ui
                                    .selectable_label(
                                        dialog.create_new_group,
                                        "+ New Surface Group (.hvxsfc)...",
                                    )
                                    .clicked()
                                {
                                    dialog.create_new_group = true;
                                }
                            });
                        if dialog.create_new_group {
                            let grp_edit = ui.add(
                                egui::TextEdit::singleline(&mut dialog.new_group_name)
                                    .hint_text("Type new surface group (e.g. topo.hvxsfc)...")
                                    .desired_width(f32::INFINITY),
                            );
                            if grp_edit.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                enter_pressed = true;
                            }
                        }
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Surface Name:");
                        let surf_edit = ui.add(
                            egui::TextEdit::singleline(&mut dialog.surface_name)
                                .hint_text("Type surface name...")
                                .desired_width(ui.available_width() - 56.0),
                        );
                        if surf_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.color_edit_button_rgba_unmultiplied(&mut dialog.solid_color)
                            .on_hover_text("Default surface solid color");
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("On Name Conflict:");
                        ui.selectable_value(
                            &mut dialog.conflict_policy,
                            SurfaceConflictPolicy::AutoRename,
                            "Auto-Rename",
                        );
                        ui.selectable_value(
                            &mut dialog.conflict_policy,
                            SurfaceConflictPolicy::Overwrite,
                            "Overwrite",
                        );
                    });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.strong("Baked Geometry Options");

                    // Trim Long Edges
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut dialog.trim_max_edge_enabled, "Trim Long Edges")
                            .on_hover_text(
                                "Remove long bridge triangles before saving to .hvxsfc",
                            );
                        if dialog.trim_max_edge_enabled {
                            ui.label("Max (m):");
                            ui.add(
                                egui::DragValue::new(&mut dialog.trim_max_edge_length_m)
                                    .speed(1.0)
                                    .range(0.5..=5000.0),
                            );
                        }
                    });
                    if dialog.trim_max_edge_enabled {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(
                                &mut dialog.trim_preserve_breaklines,
                                "Preserve breaklines",
                            );
                            ui.checkbox(&mut dialog.trim_boundary_only, "Boundary peel only");
                        });
                    }

                    // Crop to Boundary
                    ui.add_space(4.0);
                    ui.add_enabled_ui(can_crop, |ui| {
                        ui.checkbox(&mut dialog.crop_enabled, "Crop to Boundary")
                            .on_hover_text(
                                "Clip baked TIN mesh to closed polygon(s) from source layer, another CAD layer, or 3D viewport selection",
                            );
                    });
                    if !can_crop {
                        ui.small("(Load a CAD layer with closed polygons to enable boundary cropping)");
                    } else if dialog.crop_enabled {
                        if !source_has_own_polygons
                            && dialog.crop_mode == BuildSurfaceCropMode::OwnPolygon
                        {
                            dialog.crop_mode = BuildSurfaceCropMode::BoundaryLayer;
                        }

                        ui.horizontal_wrapped(|ui| {
                            ui.add_enabled_ui(source_has_own_polygons, |ui| {
                                ui.selectable_value(
                                    &mut dialog.crop_mode,
                                    BuildSurfaceCropMode::OwnPolygon,
                                    format!("Own Polygon ({own_poly_count})"),
                                );
                            });
                            ui.add_enabled_ui(!polygon_layers.is_empty(), |ui| {
                                ui.selectable_value(
                                    &mut dialog.crop_mode,
                                    BuildSurfaceCropMode::BoundaryLayer,
                                    "CAD Layer",
                                );
                                ui.selectable_value(
                                    &mut dialog.crop_mode,
                                    BuildSurfaceCropMode::PickedInViewport,
                                    "Pick in 3D",
                                );
                            });
                        });

                        match dialog.crop_mode {
                            BuildSurfaceCropMode::OwnPolygon => {
                                ui.small(format!(
                                    "Uses {own_poly_count} closed polygon(s) from the source CAD layer."
                                ));
                                if !polygon_layers.is_empty()
                                    && ui.button("Pick in 3D Viewport...").clicked()
                                {
                                    begin_pick_3d = true;
                                }
                            }
                            BuildSurfaceCropMode::BoundaryLayer => {
                                if dialog.crop_boundary_layer_id.is_none()
                                    && !polygon_layers.is_empty()
                                {
                                    dialog.crop_boundary_layer_id = Some(polygon_layers[0].0.clone());
                                    dialog.crop_feature_id = None;
                                }
                                let selected_bnd_label = dialog
                                    .crop_boundary_layer_id
                                    .as_deref()
                                    .and_then(|bid| {
                                        polygon_layers
                                            .iter()
                                            .find(|(id, _, _)| id == bid)
                                            .map(|(_, n, f)| format!("{n} ({})", f.len()))
                                    })
                                    .unwrap_or_else(|| "(Select Boundary Layer)".to_string());
                                ui.horizontal(|ui| {
                                    ui.label("Boundary Layer:");
                                    egui::ComboBox::from_id_salt("build_tin_crop_bnd_combo")
                                        .selected_text(selected_bnd_label)
                                        .show_ui(ui, |ui| {
                                            for (bid, bname, feats) in &polygon_layers {
                                                if ui
                                                    .selectable_value(
                                                        &mut dialog.crop_boundary_layer_id,
                                                        Some(bid.clone()),
                                                        format!("{bname} ({})", feats.len()),
                                                    )
                                                    .changed()
                                                {
                                                    dialog.crop_feature_id = None;
                                                }
                                            }
                                        });
                                });

                                if let Some(ref bid) = dialog.crop_boundary_layer_id {
                                    if let Some((_, _, feats)) =
                                        polygon_layers.iter().find(|(id, _, _)| id == bid)
                                    {
                                        let poly_label = match dialog.crop_feature_id {
                                            None => format!("All polygons in layer ({})", feats.len()),
                                            Some(fid) => feats
                                                .iter()
                                                .find(|(id, _)| *id == fid)
                                                .map(|(id, lbl)| format!("#{id} {lbl}"))
                                                .unwrap_or_else(|| format!("Polygon #{fid}")),
                                        };
                                        ui.horizontal(|ui| {
                                            ui.label("Polygon:");
                                            egui::ComboBox::from_id_salt(
                                                "build_tin_crop_poly_combo",
                                            )
                                            .selected_text(poly_label)
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut dialog.crop_feature_id,
                                                    None,
                                                    format!(
                                                        "All polygons in layer ({})",
                                                        feats.len()
                                                    ),
                                                );
                                                ui.separator();
                                                for (fid, lbl) in feats {
                                                    ui.selectable_value(
                                                        &mut dialog.crop_feature_id,
                                                        Some(*fid),
                                                        format!("#{fid} {lbl}"),
                                                    );
                                                }
                                            });
                                        });
                                    }
                                }
                                if ui.button("Pick in 3D Viewport...").clicked() {
                                    begin_pick_3d = true;
                                }
                            }
                            BuildSurfaceCropMode::PickedInViewport => {
                                let picked_count = dialog.crop_picked_polygons.len();
                                ui.small(if picked_count == 0 {
                                    "No polygons picked yet. Click 'Pick in 3D Viewport...' to select.".to_string()
                                } else {
                                    format!("{picked_count} polygon(s) picked in 3D viewport.")
                                });
                                ui.horizontal(|ui| {
                                    if ui.button("Pick in 3D Viewport...").clicked() {
                                        begin_pick_3d = true;
                                    }
                                    if picked_count > 0 && ui.button("Clear").clicked() {
                                        dialog.crop_picked_polygons.clear();
                                    }
                                });
                            }
                        }
                    }

                    ui.add_space(6.0);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut dialog.preview_enabled, "Live 3D Preview")
                            .on_hover_text(
                                "Show real-time TIN preview in 3D viewport as Trim/Crop options change",
                            );
                        if dialog.preview_enabled {
                            ui.checkbox(&mut dialog.preview_wireframe, "Wireframe")
                                .on_hover_text("Show triangle edges on the live 3D preview");
                        }
                    });
                    if dialog.preview_enabled {
                        match &preview_status {
                            crate::state::BuildTinPreviewStatus::Idle => {}
                            crate::state::BuildTinPreviewStatus::Computing => {
                                ui.label(
                                    RichText::new("Updating 3D preview...")
                                        .small()
                                        .color(Color32::from_rgb(120, 190, 255)),
                                );
                            }
                            crate::state::BuildTinPreviewStatus::Ready {
                                triangle_count,
                                vertex_count,
                                area_2d_m2,
                                base_triangle_count,
                                elapsed_ms,
                            } => {
                                let tri_text = if *triangle_count != *base_triangle_count {
                                    format!("{triangle_count} tri (base {base_triangle_count})")
                                } else {
                                    format!("{triangle_count} tri")
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "Preview: {tri_text} | {vertex_count} vtx | Area: {area_2d_m2:.1} m² ({elapsed_ms:.0} ms)"
                                    ))
                                    .small()
                                    .color(Color32::from_rgb(120, 215, 155)),
                                );
                            }
                            crate::state::BuildTinPreviewStatus::Error(msg) => {
                                ui.label(
                                    RichText::new(format!("Preview: {msg}"))
                                        .small()
                                        .color(Color32::from_rgb(245, 175, 85)),
                                );
                            }
                        }
                    }

                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_modal = true;
                    }

                    if let Some(ref err) = dialog.error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).color(Color32::from_rgb(245, 110, 110)));
                    }

                    let target_group = if dialog.create_new_group {
                        dialog.new_group_name.trim().to_string()
                    } else {
                        dialog.selected_group.trim().to_string()
                    };
                    let target_surface = dialog.surface_name.trim().to_string();
                    let can_submit = !target_group.is_empty() && !target_surface.is_empty();
                    let submit_label = if has_project {
                        "Build & Save .hvxsfc"
                    } else {
                        "Build TIN"
                    };

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(can_submit, egui::Button::new(submit_label))
                            .clicked()
                            || (enter_pressed && can_submit)
                        {
                            submit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                    });
                });

            if !open {
                close_modal = true;
            }
        }

        if begin_pick_3d {
            if let Err(err) = self.state.begin_pick_surface_crop_boundary() {
                if let Some(dialog) = self.state.build_tin_dialog.as_mut() {
                    dialog.error = Some(err.to_string());
                }
            }
        } else if submit {
            if let Err(err) = self.state.confirm_build_tin_dialog() {
                if let Some(dialog) = self.state.build_tin_dialog.as_mut() {
                    dialog.error = Some(err.to_string());
                }
            }
        } else if close_modal {
            self.state.close_build_tin_dialog();
        }
    }

    fn show_init_project_modal(&mut self, ctx: &egui::Context) {
        let Some(folder) = self
            .state
            .init_project_modal
            .as_ref()
            .map(|m| m.folder.clone())
        else {
            return;
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        egui::Window::new("Initialize Havex Project")
            .id(egui::Id::unique("havex_init_project_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(400.0)
            .show(ctx, |ui| {
                ui.label("Folder ini belum merupakan proyek Havex. Inisialisasi sebagai proyek Havex?");
                ui.add_space(4.0);
                ui.label(
                    crate::theme::text_mono(folder.display().to_string(), crate::theme::SIZE_MICRO)
                        .color(crate::theme::TEXT_SECONDARY),
                );
                ui.add_space(4.0);
                ui.small(
                    "Jika Cancel, sesi tetap berada di mode Standalone tanpa membuat folder .havex/.",
                );
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("OK (Initialize)").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if !open {
            cancel = true;
        }
        if confirm {
            self.state.confirm_initialize_project_folder();
        } else if cancel {
            self.state.cancel_initialize_project_folder();
        }
    }

    fn show_adopt_asset_modal(&mut self, ctx: &egui::Context) {
        let mut submit = false;
        let mut close_modal = false;

        if let Some(modal) = self.state.adopt_asset_modal.as_mut() {
            let mut open = true;
            egui::Window::new("Import / Save As into Project")
                .id(egui::Id::unique("havex_adopt_asset_modal"))
                .order(egui::Order::Foreground)
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(420.0)
                .show(ctx, |ui| {
                    ui.small(format!("Source: {}", modal.source_path.display()));
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        ui.label("Target folder:");
                        ui.selectable_value(
                            &mut modal.target_folder,
                            AdoptTargetFolder::Group,
                            format!("{PROJECT_GROUP_DIR}/"),
                        );
                        ui.selectable_value(
                            &mut modal.target_folder,
                            AdoptTargetFolder::Surface,
                            format!("{PROJECT_SURFACE_DIR}/"),
                        );
                        ui.selectable_value(
                            &mut modal.target_folder,
                            AdoptTargetFolder::Imports,
                            format!("{PROJECT_IMPORTS_DIR}/"),
                        );
                    });

                    ui.add_space(4.0);
                    ui.label("Optional subfolder (e.g. pit8/2026-12):");
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.subfolder)
                            .desired_width(f32::INFINITY)
                            .hint_text("(root of selected folder)"),
                    );

                    ui.add_space(4.0);
                    ui.label("File name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut modal.file_name)
                            .desired_width(f32::INFINITY),
                    );

                    let base = match modal.target_folder {
                        AdoptTargetFolder::Group => PROJECT_GROUP_DIR,
                        AdoptTargetFolder::Surface => PROJECT_SURFACE_DIR,
                        AdoptTargetFolder::Imports => PROJECT_IMPORTS_DIR,
                    };
                    let sub_clean = modal.subfolder.trim().trim_matches(['/', '\\']);
                    let fname_clean = modal.file_name.trim();
                    let preview = if sub_clean.is_empty() {
                        format!("{base}/{fname_clean}")
                    } else {
                        format!("{base}/{sub_clean}/{fname_clean}")
                    };
                    ui.add_space(4.0);
                    ui.label(
                        crate::theme::text_mono(
                            format!("Destination: {preview}"),
                            crate::theme::SIZE_MICRO,
                        )
                        .color(crate::theme::TEXT_SECONDARY),
                    );

                    if let Some(ref err) = modal.error {
                        ui.label(RichText::new(err).color(Color32::from_rgb(245, 110, 110)));
                    }

                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_modal = true;
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let can_submit = !fname_clean.is_empty();
                        if ui
                            .add_enabled(can_submit, egui::Button::new("Import into Project"))
                            .clicked()
                        {
                            submit = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                    });
                });

            if !open {
                close_modal = true;
            }
        }

        if submit {
            if let Err(err) = self.state.confirm_adopt_external_asset() {
                if let Some(modal) = self.state.adopt_asset_modal.as_mut() {
                    modal.error = Some(err.to_string());
                } else {
                    self.state.last_error = Some(err.to_string());
                }
            }
        } else if close_modal {
            self.state.adopt_asset_modal = None;
        }
    }

    fn show_unlock_external_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.state.unlock_external_modal.clone() else {
            return;
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        egui::Window::new("Unlock External File for In-Place Edit")
            .id(egui::Id::unique("havex_unlock_external_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Unlocking '{}' allows Save operations to write directly to the external file outside this project:",
                        modal.display_name
                    ))
                    .color(Color32::from_rgb(245, 190, 95)),
                );
                ui.add_space(4.0);
                ui.label(
                    crate::theme::text_mono(
                        modal.abs_path.display().to_string(),
                        crate::theme::SIZE_MICRO,
                    )
                    .color(crate::theme::TEXT_SECONDARY),
                );
                ui.add_space(4.0);
                ui.small(
                    "To keep the original file untouched, choose Cancel and use 'Import / Save As into Project...' instead.",
                );
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Unlock Edit In-Place").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if !open {
            cancel = true;
        }
        if confirm {
            self.state.confirm_unlock_external_asset();
        } else if cancel {
            self.state.unlock_external_modal = None;
        }
    }

    fn show_convert_dgn_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.state.convert_dgn_modal.clone() else {
            return;
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        egui::Window::new("Convert .dgn to Havex (.hvxgrp)")
            .id(egui::Id::unique("havex_convert_dgn_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Convert this project .dgn file into a compressed .hvxgrp container and delete the old .dgn file?",
                    )
                    .color(Color32::from_rgb(245, 190, 95)),
                );
                ui.add_space(6.0);
                ui.label(
                    crate::theme::text_mono(
                        format!("Source (will be deleted): {}", modal.dgn_path.display()),
                        crate::theme::SIZE_MICRO,
                    )
                    .color(crate::theme::TEXT_SECONDARY),
                );
                ui.label(
                    crate::theme::text_mono(
                        format!("Output (.hvxgrp):        {}", modal.hvxgrp_path.display()),
                        crate::theme::SIZE_MICRO,
                    )
                    .color(Color32::from_rgb(110, 210, 175)),
                );
                ui.add_space(4.0);
                ui.small(
                    "The old .dgn is removed only after the new .hvxgrp is written atomically and verified.",
                );
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Convert & Delete .dgn").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if !open {
            cancel = true;
        }
        if confirm {
            if let Err(err) = self.state.confirm_convert_project_dgn_to_hvxgrp() {
                self.state.last_error = Some(err.to_string());
            }
        } else if cancel {
            self.state.convert_dgn_modal = None;
        }
    }

    fn show_readonly_save_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.state.readonly_save_modal.clone() else {
            return;
        };

        let in_project = self.state.is_project_mode();
        let mut do_import = false;
        let mut do_unlock = false;
        let mut cancel = false;
        let mut open = true;

        egui::Window::new("Read-Only External Asset")
            .id(egui::Id::unique("havex_readonly_save_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(&modal.message).color(Color32::from_rgb(245, 165, 75)),
                );
                ui.add_space(4.0);
                ui.small(
                    "External files are Read-Only by default to prevent accidental overwrites. Choose to copy into the project or explicitly unlock in-place editing:",
                );
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(in_project, egui::Button::new("Import into Project..."))
                        .on_disabled_hover_text("Open or save a project folder first")
                        .clicked()
                    {
                        do_import = true;
                    }
                    if ui.button("Unlock Edit In-Place...").clicked() {
                        do_unlock = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if !open {
            cancel = true;
        }
        if do_import {
            if let Err(err) = self.state.resolve_readonly_save_import_into_project() {
                self.state.last_error = Some(err.to_string());
            }
        } else if do_unlock {
            if let Err(err) = self.state.resolve_readonly_save_unlock() {
                self.state.last_error = Some(err.to_string());
            }
        } else if cancel {
            self.state.readonly_save_modal = None;
        }
    }

    fn show_dgn_conflict_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.state.dgn_conflict_modal.clone() else {
            return;
        };

        let mut choice_reload = false;
        let mut choice_overwrite = false;
        let mut choice_save_copy = false;
        let mut cancel = false;
        let mut open = true;

        egui::Window::new("External Modification Conflict")
            .id(egui::Id::unique("havex_dgn_conflict_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(&modal.message).color(Color32::from_rgb(245, 115, 95)),
                );
                ui.add_space(4.0);
                ui.small(
                    "This file was modified outside Havex since it was last loaded. Choose how to proceed:",
                );
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Reload from Disk").clicked() {
                        choice_reload = true;
                    }
                    if ui.button("Overwrite (Create Backup First)").clicked() {
                        choice_overwrite = true;
                    }
                    if ui.button("Save As Copy to designs/").clicked() {
                        choice_save_copy = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if !open {
            cancel = true;
        }
        if choice_reload {
            if let Err(err) = self.state.resolve_dgn_conflict_reload() {
                self.state.last_error = Some(err.to_string());
            }
        } else if choice_overwrite {
            if let Err(err) = self.state.resolve_dgn_conflict_overwrite_with_backup() {
                self.state.last_error = Some(err.to_string());
            }
        } else if choice_save_copy {
            if let Err(err) = self.state.resolve_dgn_conflict_save_copy_to_designs() {
                self.state.last_error = Some(err.to_string());
            }
        } else if cancel {
            self.state.dgn_conflict_modal = None;
        }
    }

    fn show_delete_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.state.delete_confirm_modal.clone() else {
            return;
        };

        let (title, summary, detail_path, note, confirm_label): (
            String,
            String,
            Option<String>,
            String,
            String,
        ) = match &modal.target {
            DeleteConfirmTarget::CadGroup {
                group_name,
                file_path,
                layer_count,
            } => (
                "Move to Trash".to_string(),
                format!("Move CAD group '{group_name}' ({layer_count} layer(s)) to Project Trash?"),
                file_path
                    .as_ref()
                    .map(|p| format!("File: {}", p.display())),
                "Item will be moved to Project Trash and can be restored from Project Explorer › Trash.".to_string(),
                "Move to Trash".to_string(),
            ),
            DeleteConfirmTarget::CadLayer {
                layer_name,
                file_path,
                ..
            } => (
                "Move to Trash".to_string(),
                format!("Move CAD layer '{layer_name}' to Project Trash?"),
                Some(format!("Container: {}", file_path.display())),
                "Item will be moved to Project Trash and can be restored from Project Explorer › Trash.".to_string(),
                "Move to Trash".to_string(),
            ),
            DeleteConfirmTarget::SurfaceGroup {
                group_name,
                file_path,
                surface_count,
            } => (
                "Move to Trash".to_string(),
                format!(
                    "Move surface group '{group_name}' ({surface_count} surface(s)) to Project Trash?"
                ),
                file_path
                    .as_ref()
                    .map(|p| format!("File: {}", p.display())),
                "Item will be moved to Project Trash and can be restored from Project Explorer › Trash.".to_string(),
                "Move to Trash".to_string(),
            ),
            DeleteConfirmTarget::Surface {
                surface_name,
                file_path,
                ..
            } => (
                "Move to Trash".to_string(),
                format!("Move surface '{surface_name}' to Project Trash?"),
                Some(format!("Container: {}", file_path.display())),
                "Item will be moved to Project Trash and can be restored from Project Explorer › Trash.".to_string(),
                "Move to Trash".to_string(),
            ),
            DeleteConfirmTarget::Batch {
                kind,
                disk_items,
                memory_items,
            } => {
                let disk_count = disk_items.len();
                let mem_count = memory_items.len();
                let total = disk_count + mem_count;
                let (title, summary, note, confirm_label) = if disk_count > 0 && mem_count > 0 {
                    (
                        format!("Move {disk_count} to Trash & Remove {mem_count}"),
                        format!(
                            "Move {disk_count} saved {} to Project Trash and remove {mem_count} unsaved in-memory item(s) from session?",
                            kind.plural_label()
                        ),
                        "Saved items can be restored from Project Explorer › Trash. Not saved on disk — removing from session cannot be restored from Trash.".to_string(),
                        format!("Confirm ({total} Items)"),
                    )
                } else if disk_count > 0 {
                    (
                        "Move to Trash".to_string(),
                        format!(
                            "Move {disk_count} {} to Project Trash?",
                            kind.plural_label()
                        ),
                        "Item will be moved to Project Trash and can be restored from Project Explorer › Trash.".to_string(),
                        format!("Move {disk_count} to Trash"),
                    )
                } else {
                    (
                        format!("Remove {mem_count} {}", kind.plural_label()),
                        format!(
                            "Remove {mem_count} unsaved {} from the current session?",
                            kind.plural_label()
                        ),
                        "Not saved on disk — removing from session cannot be restored from Trash.".to_string(),
                        format!("Remove {mem_count} Items"),
                    )
                };
                let mut preview: Vec<String> = disk_items
                    .iter()
                    .take(5)
                    .filter_map(|t| match t {
                        DeleteConfirmTarget::CadGroup { group_name, .. }
                        | DeleteConfirmTarget::SurfaceGroup { group_name, .. } => {
                            Some(group_name.clone())
                        }
                        DeleteConfirmTarget::CadLayer { layer_name, .. } => {
                            Some(layer_name.clone())
                        }
                        DeleteConfirmTarget::Surface { surface_name, .. } => {
                            Some(surface_name.clone())
                        }
                        DeleteConfirmTarget::Batch { .. } => None,
                    })
                    .collect();
                if disk_count > 5 {
                    preview.push(format!("... +{} more", disk_count - 5));
                }
                let detail = if preview.is_empty() {
                    None
                } else {
                    Some(format!("Items: {}", preview.join(", ")))
                };
                (title, summary, detail, note, confirm_label)
            }
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        egui::Window::new(title)
            .id(egui::Id::unique("havex_delete_confirm_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.label(RichText::new(&summary).color(Color32::from_rgb(245, 185, 85)));
                if let Some(ref path_line) = detail_path {
                    ui.add_space(4.0);
                    ui.label(
                        crate::theme::text_mono(path_line, crate::theme::SIZE_MICRO)
                            .color(crate::theme::TEXT_SECONDARY),
                    );
                }
                ui.add_space(4.0);
                ui.small(&note);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new(confirm_label).color(Color32::from_rgb(245, 185, 85)))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if !open {
            cancel = true;
        }
        if confirm {
            if let Err(err) = self.state.confirm_delete_modal() {
                self.state.last_error = Some(err.to_string());
            }
        } else if cancel {
            self.state.delete_confirm_modal = None;
        }
    }

    fn show_trash_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.state.trash_confirm_modal.clone() else {
            return;
        };

        let format_bytes = |bytes: u64| -> String {
            const KB: f64 = 1024.0;
            const MB: f64 = 1024.0 * 1024.0;
            const GB: f64 = 1024.0 * 1024.0 * 1024.0;
            let b = bytes as f64;
            if b >= GB {
                format!("{:.1} GB", b / GB)
            } else if b >= MB {
                format!("{:.1} MB", b / MB)
            } else if b >= KB {
                format!("{:.0} KB", b / KB)
            } else {
                format!("{bytes} B")
            }
        };

        let (title, body, confirm_label) = match &modal.action {
            TrashConfirmAction::PurgeEntry {
                display_name,
                payload_len,
                ..
            } => (
                "Delete Permanently".to_string(),
                format!(
                    "Permanently delete '{display_name}' ({}) from Project Trash? This action is irreversible and the item can no longer be restored.",
                    format_bytes(*payload_len)
                ),
                "Delete Permanently".to_string(),
            ),
            TrashConfirmAction::EmptyTrash {
                item_count,
                total_bytes,
            } => (
                "Empty Project Trash".to_string(),
                format!(
                    "Permanently delete all {item_count} item(s) ({}) from Project Trash? This action is irreversible and none of these items can be restored.",
                    format_bytes(*total_bytes)
                ),
                "Empty Trash".to_string(),
            ),
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        egui::Window::new(title)
            .id(egui::Id::unique("havex_trash_confirm_modal"))
            .order(egui::Order::Foreground)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.label(RichText::new(&body).color(Color32::from_rgb(245, 115, 95)));
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new(confirm_label).color(Color32::from_rgb(245, 115, 95)))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });

        if !open {
            cancel = true;
        }
        if confirm {
            if let Err(err) = self.state.confirm_trash_modal() {
                self.state.last_error = Some(err.to_string());
            }
        } else if cancel {
            self.state.trash_confirm_modal = None;
        }
    }
}

/// Compact 1:1 CAD toolbar icon identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CadToolIcon {
    FitExtents,
    TopView,
    ProjectionMode,
    ZoomWindow,
    XyzAxis,
    Annotation,
    CycleBackground,
}

/// Square 1:1 CAD-style icon button matching the current toolbar button height.
fn cad_icon_button(
    ui: &mut egui::Ui,
    icon: CadToolIcon,
    selected: bool,
    tooltip: &str,
) -> egui::Response {
    let side = ui.spacing().interact_size.y.max(20.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        let bg_fill = if selected {
            visuals.bg_fill
        } else if response.hovered() {
            visuals.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        let border = if selected || response.hovered() {
            visuals.bg_stroke
        } else {
            egui::Stroke::new(0.5, ui.visuals().widgets.noninteractive.bg_stroke.color)
        };
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            bg_fill,
            border,
            egui::StrokeKind::Inside,
        );
        paint_cad_icon(
            ui.painter(),
            rect.shrink(3.5),
            icon,
            visuals.fg_stroke.color,
            selected,
        );
    }
    response.on_hover_text(tooltip)
}

fn paint_cad_icon(
    painter: &egui::Painter,
    r: egui::Rect,
    icon: CadToolIcon,
    fg: Color32,
    selected: bool,
) {
    let stroke = egui::Stroke::new(1.35, fg);
    let w = r.width();
    let h = r.height();
    let p = |nx: f32, ny: f32| egui::pos2(r.left() + nx * w, r.top() + ny * h);

    match icon {
        CadToolIcon::FitExtents => {
            // 4 corner brackets + center target square
            let arm = 0.28;
            // Top-left
            painter.line_segment([p(0.0, arm), p(0.0, 0.0)], stroke);
            painter.line_segment([p(0.0, 0.0), p(arm, 0.0)], stroke);
            // Top-right
            painter.line_segment([p(1.0 - arm, 0.0), p(1.0, 0.0)], stroke);
            painter.line_segment([p(1.0, 0.0), p(1.0, arm)], stroke);
            // Bottom-left
            painter.line_segment([p(0.0, 1.0 - arm), p(0.0, 1.0)], stroke);
            painter.line_segment([p(0.0, 1.0), p(arm, 1.0)], stroke);
            // Bottom-right
            painter.line_segment([p(1.0 - arm, 1.0), p(1.0, 1.0)], stroke);
            painter.line_segment([p(1.0, 1.0), p(1.0, 1.0 - arm)], stroke);
            // Center box
            let c = egui::Rect::from_min_max(p(0.35, 0.35), p(0.65, 0.65));
            painter.rect_filled(c, 1.0, fg);
        }
        CadToolIcon::TopView => {
            // Isometric cube with highlighted top face
            let top = p(0.50, 0.02);
            let right_top = p(0.95, 0.26);
            let center = p(0.50, 0.50);
            let left_top = p(0.05, 0.26);
            let right_bot = p(0.95, 0.74);
            let bottom = p(0.50, 0.98);
            let left_bot = p(0.05, 0.74);

            let top_fill = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 150);
            painter.add(egui::Shape::convex_polygon(
                vec![top, right_top, center, left_top],
                top_fill,
                egui::Stroke::NONE,
            ));
            let outline = egui::Stroke::new(1.15, fg);
            painter.line_segment([top, right_top], outline);
            painter.line_segment([right_top, right_bot], outline);
            painter.line_segment([right_bot, bottom], outline);
            painter.line_segment([bottom, left_bot], outline);
            painter.line_segment([left_bot, left_top], outline);
            painter.line_segment([left_top, top], outline);
            painter.line_segment([left_top, center], outline);
            painter.line_segment([right_top, center], outline);
            painter.line_segment([center, bottom], outline);
        }
        CadToolIcon::ProjectionMode => {
            let front_stroke = egui::Stroke::new(1.3, fg);
            let back_stroke = egui::Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 160),
            );
            if selected {
                // Orthographic (Parallel): equal-size front & back squares with parallel edges.
                let f = [p(0.06, 0.34), p(0.66, 0.34), p(0.66, 0.94), p(0.06, 0.94)];
                let b = [p(0.34, 0.06), p(0.94, 0.06), p(0.94, 0.66), p(0.34, 0.66)];
                for i in 0..4 {
                    painter.line_segment([b[i], b[(i + 1) % 4]], back_stroke);
                    painter.line_segment([f[i], b[i]], back_stroke);
                    painter.line_segment([f[i], f[(i + 1) % 4]], front_stroke);
                }
            } else {
                // Perspective (3D): larger front square tapering to smaller back square.
                let f = [p(0.06, 0.28), p(0.72, 0.28), p(0.72, 0.94), p(0.06, 0.94)];
                let b = [p(0.46, 0.06), p(0.92, 0.06), p(0.92, 0.52), p(0.46, 0.52)];
                for i in 0..4 {
                    painter.line_segment([b[i], b[(i + 1) % 4]], back_stroke);
                    painter.line_segment([f[i], b[i]], back_stroke);
                    painter.line_segment([f[i], f[(i + 1) % 4]], front_stroke);
                }
            }
        }
        CadToolIcon::ZoomWindow => {
            // Selection box (upper-left) + magnifying glass (lower-right)
            let box_rect = egui::Rect::from_min_max(p(0.0, 0.0), p(0.72, 0.72));
            painter.rect_stroke(
                box_rect,
                1.0,
                egui::Stroke::new(1.1, fg),
                egui::StrokeKind::Inside,
            );
            let lens_center = p(0.64, 0.64);
            let lens_r = w.min(h) * 0.22;
            painter.circle_stroke(lens_center, lens_r, egui::Stroke::new(1.3, fg));
            let handle_start =
                egui::pos2(lens_center.x + lens_r * 0.72, lens_center.y + lens_r * 0.72);
            painter.line_segment([handle_start, p(1.0, 1.0)], egui::Stroke::new(1.6, fg));
        }
        CadToolIcon::XyzAxis => {
            // Classic CAD RGB XYZ triad
            let alpha = if selected { 255 } else { 190 };
            let col_x = Color32::from_rgba_unmultiplied(240, 92, 92, alpha);
            let col_y = Color32::from_rgba_unmultiplied(92, 215, 118, alpha);
            let col_z = Color32::from_rgba_unmultiplied(92, 165, 255, alpha);
            let origin = p(0.32, 0.68);
            painter.line_segment([origin, p(0.32, 0.06)], egui::Stroke::new(1.6, col_z));
            painter.line_segment([origin, p(0.94, 0.68)], egui::Stroke::new(1.6, col_x));
            painter.line_segment([origin, p(0.06, 0.94)], egui::Stroke::new(1.6, col_y));
            painter.circle_filled(origin, 1.6, fg);
        }
        CadToolIcon::Annotation => {
            // Crisp CAD annotation 'A' with callout underline
            let a_stroke = egui::Stroke::new(1.4, fg);
            painter.line_segment([p(0.20, 0.76), p(0.50, 0.08)], a_stroke);
            painter.line_segment([p(0.50, 0.08), p(0.80, 0.76)], a_stroke);
            painter.line_segment([p(0.31, 0.54), p(0.69, 0.54)], a_stroke);
            painter.line_segment([p(0.10, 0.94), p(0.90, 0.94)], egui::Stroke::new(1.3, fg));
        }
        CadToolIcon::CycleBackground => {
            // RGB Venn diagram (3 overlapping circles: Blue top, Red bottom-left, Green bottom-right)
            // with additive-style overlap accents and white center.
            let c = r.center();
            let rad = w.min(h) * 0.31;
            let off = rad * 0.62;
            let top = egui::pos2(c.x, c.y - off);
            let left = egui::pos2(c.x - off * 0.866, c.y + off * 0.52);
            let right = egui::pos2(c.x + off * 0.866, c.y + off * 0.52);

            painter.circle_filled(top, rad, Color32::from_rgb(76, 161, 232));
            painter.circle_filled(left, rad, Color32::from_rgb(232, 83, 96));
            painter.circle_filled(right, rad, Color32::from_rgb(92, 199, 130));

            let mid_r = rad * 0.44;
            // Red + Blue overlap (purple)
            painter.circle_filled(
                egui::pos2((top.x + left.x) * 0.5, (top.y + left.y) * 0.5),
                mid_r,
                Color32::from_rgb(156, 122, 214),
            );
            // Blue + Green overlap (cyan)
            painter.circle_filled(
                egui::pos2((top.x + right.x) * 0.5, (top.y + right.y) * 0.5),
                mid_r,
                Color32::from_rgb(72, 200, 206),
            );
            // Red + Green overlap (yellow)
            painter.circle_filled(
                egui::pos2((left.x + right.x) * 0.5, (left.y + right.y) * 0.5),
                mid_r,
                Color32::from_rgb(245, 216, 102),
            );
            // Center triple-overlap (white)
            painter.circle_filled(
                egui::pos2(c.x, c.y + off * 0.04),
                rad * 0.40,
                Color32::WHITE,
            );
        }
    }
}

/// Launch the native Havex desktop window using `eframe` with `wgpu` (DX12 / Vulkan).
pub fn run_desktop_app() -> Result<(), eframe::Error> {
    run_desktop_app_with_startup_path(None)
}

/// Launch the native Havex desktop window and optionally open a project folder,
/// `<project>.havex` launcher file, or `.hvxgrp` file immediately on startup.
pub fn run_desktop_app_with_startup_path(
    startup_path: Option<std::path::PathBuf>,
) -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Havex — 3D Mining Spatial Engine (v0.1)")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_drag_and_drop(true),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: egui_wgpu::WgpuConfiguration::default(),
        ..Default::default()
    };

    eframe::run_native(
        "Havex",
        options,
        Box::new(move |cc| Ok(Box::new(HavexApp::new_with_startup_path(cc, startup_path)))),
    )
}
