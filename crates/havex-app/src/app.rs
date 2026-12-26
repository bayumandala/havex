use crate::panels::analyse::{show_analyse_panel, AnalysePanelAction};
use crate::panels::batch_section::show_batch_section_panel;
use crate::panels::contour_dialog::show_contour_dialog;
use crate::panels::cross_section::show_cross_section_panel;
use crate::panels::diagnostics::show_diagnostics_panel;
use crate::panels::draw_dialog::show_draw_and_home_edit_dialogs;
use crate::panels::edit_dialogs::show_edit_dialogs;
use crate::panels::element_inspect::show_element_inspect_dialogs;
use crate::panels::export_havvr::show_export_havvr_panel;
use crate::panels::feedback::show_feedback_panel;
use crate::panels::layer_tree::{show_layer_tree, LayerTreeAction};
use crate::panels::project_explorer::{show_project_explorer, ProjectExplorerAction};
use crate::panels::project_settings::show_project_settings_modal;
use crate::panels::ribbon::{resolve_build_tin_cad_layer_id, show_ribbon, RibbonAction};
use crate::panels::selection_dialogs::show_selection_dialogs;
use crate::panels::viewport3d::{show_inactive_viewport3d, show_viewport3d, ViewportFrameOutput};
use crate::panels::volume_dialog::show_volume_setup_dialog;
use crate::panels::volume_panel::show_volume_panel;
use crate::state::{
    AppState, BuildSurfaceCropMode, BuildSurfaceDialogSource, CadViewportId, DeleteConfirmTarget,
    DgnGroupConflictMode, GroupDialogMode, GroupDomain, InteractionMode, LayerTransferMode,
    LayerTransferTargetKind, TrashConfirmAction, DEFAULT_CAD_VIEWPORT_ID,
};
use crate::worker::ExternalTargetRef;
use egui::{Color32, RichText, TextureId};
use egui_dock::{DockArea, DockState, NodeIndex, Style, TabViewer};
use havex_io::{
    AdoptTargetFolder, ContourDxfMode, ExportCategory, LayerConflictPolicy, SectionDxfMode,
    SurfaceConflictPolicy, PROJECT_GROUP_DIR, PROJECT_IMPORTS_DIR, PROJECT_SURFACE_DIR,
};
use havex_render::{OffscreenRenderTarget, RenderPipelines};
use std::collections::BTreeMap;
use std::time::Instant;

/// Dockable panel tab identifiers for Havex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTab {
    ProjectExplorer,
    LayerTree,
    Analyse,
    Viewport3D(CadViewportId),
    CrossSection,
    Feedback,
    BatchSection,
    VolumeSr,
    ExportToHavvr,
    Diagnostics,
}

struct ViewportGpuTarget {
    target: OffscreenRenderTarget,
    texture_id: TextureId,
}

/// GPU resources owned by the desktop app, bound to `eframe`'s `egui_wgpu::RenderState`.
struct GpuViewportBridge {
    render_state: egui_wgpu::RenderState,
    pipelines: RenderPipelines,
    targets: BTreeMap<CadViewportId, ViewportGpuTarget>,
}

impl GpuViewportBridge {
    fn new(render_state: egui_wgpu::RenderState) -> Self {
        let color_format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let pipelines = RenderPipelines::new(&render_state.device, color_format);
        Self {
            render_state,
            pipelines,
            targets: BTreeMap::new(),
        }
    }

    fn texture_ids(&self) -> BTreeMap<CadViewportId, TextureId> {
        self.targets
            .iter()
            .map(|(&id, entry)| (id, entry.texture_id))
            .collect()
    }

    fn remove_target(&mut self, id: CadViewportId) {
        if let Some(removed) = self.targets.remove(&id) {
            let mut renderer = self.render_state.renderer.write();
            renderer.free_texture(&removed.texture_id);
        }
    }

    fn ensure_target(
        &mut self,
        id: CadViewportId,
        width: u32,
        height: u32,
    ) -> Result<TextureId, String> {
        let w = width.max(1);
        let h = height.max(1);
        let needs_resize = self
            .targets
            .get(&id)
            .is_none_or(|t| t.target.width != w || t.target.height != h);

        if needs_resize {
            let new_target = OffscreenRenderTarget::new(
                &self.render_state.device,
                w,
                h,
                self.pipelines.color_format,
            )
            .map_err(|e| e.to_string())?;

            let mut renderer = self.render_state.renderer.write();
            let tex_id = if let Some(existing) = self.targets.get(&id) {
                renderer.update_egui_texture_from_wgpu_texture(
                    &self.render_state.device,
                    &new_target.color_view,
                    wgpu::FilterMode::Linear,
                    existing.texture_id,
                );
                existing.texture_id
            } else {
                renderer.register_native_texture(
                    &self.render_state.device,
                    &new_target.color_view,
                    wgpu::FilterMode::Linear,
                )
            };
            self.targets.insert(
                id,
                ViewportGpuTarget {
                    target: new_target,
                    texture_id: tex_id,
                },
            );
        }

        self.targets
            .get(&id)
            .map(|t| t.texture_id)
            .ok_or_else(|| "offscreen viewport texture unavailable".to_string())
    }

    fn render_viewports(
        &mut self,
        state: &mut AppState,
        visible_outputs: &BTreeMap<CadViewportId, ViewportFrameOutput>,
    ) -> Result<(), String> {
        if visible_outputs.is_empty() {
            return Ok(());
        }

        state.mesh_manager.sync_gpu(
            &self.render_state.device,
            &self.render_state.queue,
            &self.pipelines.material_bind_group_layout,
        );
        state.line_manager.sync_gpu(&self.render_state.device);
        state.point_manager.sync_gpu(&self.render_state.device);
        if state.show_vertices || state.viewports.iter().any(|v| v.show_vertices) {
            state.ensure_visible_vertices_synced();
            state.vertex_manager.sync_gpu(&self.render_state.device);
        }

        let [r, g, b, a] = state
            .project_settings
            .viewport_background
            .clear_color_linear();
        let clear_color = wgpu::Color { r, g, b, a };
        let active_id = state.active_viewport_id;
        let mut rendered_inactive = false;

        for (&vp_id, output) in visible_outputs {
            if !state.viewports.iter().any(|v| v.id == vp_id) {
                continue;
            }
            self.ensure_target(vp_id, output.physical_width, output.physical_height)?;

            let (camera, show_verts) = if Some(vp_id) == active_id {
                if rendered_inactive {
                    state.sync_all_gpu_layer_visibility();
                    rendered_inactive = false;
                }
                (state.camera.clone(), state.show_vertices)
            } else if let Some((cam, sv)) = state.prepare_inactive_viewport_for_render(vp_id) {
                rendered_inactive = true;
                (cam, sv)
            } else {
                continue;
            };

            let Some(entry) = self.targets.get(&vp_id) else {
                continue;
            };
            let mut encoder =
                self.render_state
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("havex-app-viewport-encoder"),
                    });

            let stats = self
                .pipelines
                .render_scene_with_points_and_vertices(
                    &self.render_state.queue,
                    &mut encoder,
                    &entry.target.color_view,
                    &entry.target.depth_view,
                    &camera,
                    entry.target.width,
                    entry.target.height,
                    clear_color,
                    &state.mesh_manager,
                    &state.line_manager,
                    Some(&state.point_manager),
                    show_verts.then_some(&state.vertex_manager),
                    show_verts,
                )
                .map_err(|e| e.to_string())?;

            self.render_state
                .queue
                .submit(std::iter::once(encoder.finish()));
            if Some(vp_id) == active_id {
                state.frame_stats = stats;
            }
        }

        if rendered_inactive {
            state.sync_all_gpu_layer_visibility();
        }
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
    viewport_outputs: BTreeMap<CadViewportId, ViewportFrameOutput>,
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

        let mut dock_state = DockState::new(vec![PanelTab::Viewport3D(DEFAULT_CAD_VIEWPORT_ID)]);
        let [viewport_node, _left_node] = dock_state.main_surface_mut().split_left(
            NodeIndex::root(),
            0.25,
            vec![
                PanelTab::LayerTree,
                PanelTab::ProjectExplorer,
                PanelTab::Analyse,
                PanelTab::VolumeSr,
                PanelTab::ExportToHavvr,
            ],
        );
        let _ = dock_state.main_surface_mut().split_below(
            viewport_node,
            0.66,
            vec![
                PanelTab::CrossSection,
                PanelTab::Feedback,
                PanelTab::BatchSection,
                PanelTab::Diagnostics,
            ],
        );

        let gpu = cc.wgpu_render_state.clone().map(GpuViewportBridge::new);
        let mut state = AppState::new();
        if let Some(path) = startup_path {
            state.open_startup_path(path);
        }

        let mut viewport_outputs = BTreeMap::new();
        viewport_outputs.insert(
            DEFAULT_CAD_VIEWPORT_ID,
            ViewportFrameOutput {
                physical_width: 1280,
                physical_height: 720,
                aspect: 16.0 / 9.0,
            },
        );

        Self {
            state,
            dock_state,
            gpu,
            last_frame_instant: Instant::now(),
            viewport_outputs,
            pending_import_dialog: None,
        }
    }

    fn active_viewport_aspect(&self) -> f64 {
        self.state
            .active_viewport_id
            .and_then(|id| self.viewport_outputs.get(&id))
            .or_else(|| self.viewport_outputs.values().next())
            .map_or(16.0 / 9.0, |o| o.aspect)
    }

    fn open_new_cad_viewport(&mut self) {
        let new_id = self.state.new_cad_viewport();
        let new_tab = PanelTab::Viewport3D(new_id);
        self.viewport_outputs.insert(
            new_id,
            ViewportFrameOutput {
                physical_width: 1280,
                physical_height: 720,
                aspect: self.active_viewport_aspect(),
            },
        );

        // Prefer inserting alongside an existing CAD viewport tab in the same dock leaf.
        let existing_cad_loc = self
            .state
            .viewports
            .iter()
            .filter(|v| v.id != new_id)
            .find_map(|v| self.dock_state.find_tab(&PanelTab::Viewport3D(v.id)));

        if let Some(tab_path) = existing_cad_loc {
            self.dock_state
                .set_focused_node_and_surface(egui_dock::NodePath {
                    surface: tab_path.surface,
                    node: tab_path.node,
                });
            self.dock_state.push_to_focused_leaf(new_tab);
        } else {
            self.dock_state.push_to_focused_leaf(new_tab);
        }
        if let Some(loc) = self.dock_state.find_tab(&new_tab) {
            let _ = self.dock_state.set_active_tab(loc);
        }
    }

    fn trigger_open_project(&mut self) {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Open Project Folder (Havex / MineScape)")
            .pick_folder()
        {
            self.state.request_open_project_folder_with_dirty_check(dir);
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

    fn focus_or_open_panel(&mut self, tab: PanelTab) {
        if let PanelTab::Viewport3D(id) = tab {
            self.state.switch_active_viewport(id);
        }
        if let Some(loc) = self.dock_state.find_tab(&tab) {
            let _ = self.dock_state.set_active_tab(loc);
        } else {
            self.dock_state.push_to_focused_leaf(tab);
        }
    }

    fn handle_ribbon_action(&mut self, action: RibbonAction) {
        if action.new_cad_viewport {
            self.open_new_cad_viewport();
        }
        if action.open_project {
            self.trigger_open_project();
        }
        if action.save_project {
            self.trigger_save_project();
        }
        if action.save_project_as {
            self.trigger_save_project_as();
        }
        if action.open_project_settings {
            self.state.open_project_settings_dialog();
        }
        if action.open_surface_group_hvxsfc {
            self.pending_import_dialog = Some(PendingImportDialog::SurfaceGroupHvxsfc);
        }
        if action.import_surface_file {
            self.pending_import_dialog = Some(PendingImportDialog::ImportSurfaceFile);
        }
        if action.import_cad_group_dgn {
            self.pending_import_dialog = Some(PendingImportDialog::CadGroupDgn);
        }
        if action.open_build_tin {
            if let Some(cad_id) = resolve_build_tin_cad_layer_id(&self.state) {
                if let Err(err) = self.state.open_build_tin_dialog(&cad_id) {
                    self.state.last_error = Some(err.to_string());
                }
            }
        }
        if action.fit_extents {
            if let Err(err) = self
                .state
                .fit_camera_to_visible(self.active_viewport_aspect())
            {
                self.state.last_error = Some(err.to_string());
            }
        }
        if action.fit_selected {
            if let Err(err) = self
                .state
                .fit_camera_to_selected(self.active_viewport_aspect())
            {
                self.state.last_error = Some(err.to_string());
            }
        }
        if let Some(orient) = action.set_orientation {
            self.state.set_camera_orientation(orient);
        }
        if action.export_bookmarks_hvxview {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Export Camera View Bookmarks (.hvxview)")
                .set_file_name("views.hvxview")
                .add_filter("Havex View Bookmarks", &["hvxview"]);
            if let Some(dir) = self.state.project_dir.as_ref() {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.save_file() {
                if let Err(err) = self.state.export_camera_bookmarks_hvxview(&path) {
                    self.state.last_error = Some(err.to_string());
                }
            }
        }
        if action.import_bookmarks_hvxview {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Import Camera View Bookmarks (.hvxview)")
                .add_filter("Havex View Bookmarks", &["hvxview"]);
            if let Some(dir) = self.state.project_dir.as_ref() {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.pick_file() {
                if let Err(err) = self.state.import_camera_bookmarks_hvxview(&path) {
                    self.state.last_error = Some(err.to_string());
                }
            }
        }
        if action.open_volume_setup {
            self.state.volume.setup_dialog_open = true;
        }
        if action.open_contour_dialog {
            self.state.open_contour_dialog();
        }
        if let Some(panel) = action.focus_panel {
            self.focus_or_open_panel(panel);
        }
        if let Some((surf_id, surf_name)) = action.export_tin_dxf {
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
        if let Some((surf_id, surf_name)) = action.export_contours_2d_dxf {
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
        if let Some((surf_id, surf_name)) = action.export_contours_3d_dxf {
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
        if action.export_section_2d_dxf {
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
        if action.export_section_3d_dxf {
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
        if action.export_batch_2d_dxf {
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
        if action.export_batch_3d_dxf {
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
        if action.export_cut_fill_csv {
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
        if action.export_multi_seam_sr_csv {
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
        if action.export_overdig_csv {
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
        if action.export_section_csv {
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
        if action.export_batch_csv {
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
                    .zoom_to_boundary_feature(&cad_id, feat_id, self.active_viewport_aspect())
            {
                self.state.last_error = Some(err.to_string());
            }
        }
        if let Some(items) = action.zoom_to_items {
            if let Err(err) = self
                .state
                .fit_camera_to_tree_items(&items, self.active_viewport_aspect())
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
        if let Some(layer_id) = action.manage_metadata_layer_id {
            if let Err(err) = self.state.open_manage_metadata_dialog(&layer_id) {
                self.state.last_error = Some(err.to_string());
            }
        }
    }
}

struct HavexTabViewer<'a> {
    state: &'a mut AppState,
    textures: BTreeMap<CadViewportId, TextureId>,
    layer_action: LayerTreeAction,
    project_explorer_action: ProjectExplorerAction,
    analyse_action: AnalysePanelAction,
    viewport_outputs: BTreeMap<CadViewportId, ViewportFrameOutput>,
    visible_cad_tabs: Vec<CadViewportId>,
    requested_activate_viewport: Option<CadViewportId>,
    closed_viewports: Vec<CadViewportId>,
}

impl TabViewer for HavexTabViewer<'_> {
    type Tab = PanelTab;

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        match tab {
            PanelTab::ProjectExplorer => egui::Id::unique("havex_tab_project_explorer"),
            PanelTab::LayerTree => egui::Id::unique("havex_tab_layer_tree"),
            PanelTab::Analyse => egui::Id::unique("havex_tab_analyse"),
            PanelTab::Viewport3D(id) => egui::Id::unique(("havex_tab_viewport_3d", *id)),
            PanelTab::CrossSection => egui::Id::unique("havex_tab_cross_section"),
            PanelTab::Feedback => egui::Id::unique("havex_tab_feedback"),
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
            PanelTab::Analyse => "Analyse".to_owned(),
            PanelTab::Viewport3D(id) => self.state.cad_viewport_title(*id),
            PanelTab::CrossSection => "Cross-Section 2D".to_owned(),
            PanelTab::Feedback => {
                if self.state.feedback.has_unread_error {
                    "Feedback ●".to_owned()
                } else {
                    "Feedback".to_owned()
                }
            }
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
            PanelTab::Analyse => {
                self.analyse_action = show_analyse_panel(ui, self.state);
            }
            PanelTab::Viewport3D(id) => {
                let vp_id = *id;
                self.visible_cad_tabs.push(vp_id);
                let tex_id = self.textures.get(&vp_id).copied();
                if self.state.active_viewport_id == Some(vp_id) {
                    let out = show_viewport3d(ui, self.state, tex_id);
                    self.viewport_outputs.insert(vp_id, out);
                } else {
                    let title = self.state.cad_viewport_title(vp_id);
                    let (out, activated) = show_inactive_viewport3d(ui, self.state, &title, tex_id);
                    self.viewport_outputs.insert(vp_id, out);
                    if activated {
                        self.requested_activate_viewport = Some(vp_id);
                    }
                }
            }
            PanelTab::CrossSection => {
                show_cross_section_panel(ui, self.state);
            }
            PanelTab::Feedback => {
                show_feedback_panel(ui, self.state);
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

    fn is_closeable(&self, tab: &Self::Tab) -> bool {
        matches!(tab, PanelTab::Viewport3D(_))
    }

    fn on_close(&mut self, tab: &mut Self::Tab) -> egui_dock::tab_viewer::OnCloseResponse {
        if let PanelTab::Viewport3D(id) = *tab {
            if self.state.close_cad_viewport(id) {
                self.closed_viewports.push(id);
                return egui_dock::tab_viewer::OnCloseResponse::Close;
            }
            return egui_dock::tab_viewer::OnCloseResponse::Ignore;
        }
        egui_dock::tab_viewer::OnCloseResponse::Ignore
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
        let active_aspect = self.active_viewport_aspect();
        self.state.poll_worker(active_aspect);
        // Poll & synchronize Build TIN dialog live 3D preview (non-blocking).
        self.state.poll_build_tin_preview(active_aspect);

        // Intercept OS window close when any edit layer has unsaved edits.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.state.request_close_app_with_dirty_check()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }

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

        // Global Ribbon tab number shortcuts (`1` = Home, `2` = Edit, `3` = Analyse, ...).
        // Inactive when any text/numeric widget has keyboard focus.
        if !ctx.egui_wants_keyboard_input() {
            const RIBBON_KEYS: [egui::Key; 9] = [
                egui::Key::Num1,
                egui::Key::Num2,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::Num6,
                egui::Key::Num7,
                egui::Key::Num8,
                egui::Key::Num9,
            ];
            for (idx, tab) in crate::state::RibbonTab::ALL.iter().copied().enumerate() {
                if let Some(&key) = RIBBON_KEYS.get(idx) {
                    if ctx.input_mut(|i| {
                        i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, key)
                    }) {
                        self.state.active_ribbon_tab = tab;
                        self.state.ribbon_collapsed = false;
                        break;
                    }
                }
            }
        }

        // Edit Session keyboard shortcuts (`DEC-018`): active ONLY when an edit session is active
        // and no text widget has focus. Outside edit mode, Ctrl+Z / Ctrl+Y are strict no-ops.
        if !self.state.worker.is_busy()
            && !ctx.egui_wants_keyboard_input()
            && self.state.is_edit_session_active()
        {
            let redo_pressed = ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::Z,
                )) || i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::Y,
                ))
            });
            if redo_pressed {
                self.state.handle_edit_redo_shortcut();
            } else if ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::Z,
                ))
            }) {
                self.state.handle_edit_undo_shortcut();
            } else if ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::O,
                ))
            }) {
                if let Err(err) = self.state.trigger_smooth_string_shortcut() {
                    self.state.last_error = Some(err.to_string());
                }
            } else if ctx.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
            }) {
                self.state.handle_edit_delete_shortcut();
            } else if ctx.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::L)
            }) {
                if let Err(err) = self.state.activate_draw_tool(crate::state::DrawTool::Line) {
                    self.state.last_error = Some(err.to_string());
                }
            } else if ctx.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::P)
            }) {
                if let Err(err) = self
                    .state
                    .activate_draw_tool(crate::state::DrawTool::Polygon)
                {
                    self.state.last_error = Some(err.to_string());
                }
            } else if ctx.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::X)
            }) {
                if let Err(err) = self.state.activate_draw_tool(crate::state::DrawTool::Point) {
                    self.state.last_error = Some(err.to_string());
                }
            } else if (self.state.edit.active_tool != crate::state::EditTool::None
                || self.state.edit.properties_window_open
                || self.state.edit.edit_points.dragging.is_some())
                && ctx.input_mut(|i| {
                    i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                })
            {
                self.state.handle_edit_escape_shortcut();
            }
        }

        // Global bare `D` shortcut for Element Details inspection mode.
        if !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::D)
            })
        {
            if self.state.interaction_mode == InteractionMode::InspectElementDetails {
                self.state.interaction_mode = InteractionMode::Navigate;
                self.state.status_message = "Exited Element Details mode.".to_string();
            } else {
                self.state.interaction_mode = InteractionMode::InspectElementDetails;
                self.state.status_message =
                    "Element Details active (D) — click an element in Viewport 3D (Esc to exit)"
                        .to_string();
            }
        }

        // Global bare `V` shortcut to toggle viewport vertex highlighting on/off.
        if !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::V)
            })
        {
            self.state.toggle_vertices();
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

        // Top Ribbon (File menu + Ribbon tabs + grouped command strip + active job bar)
        let mut ribbon_action = RibbonAction::default();
        egui::Panel::top("havex_ribbon")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                ribbon_action = show_ribbon(ui, &mut self.state);
            });
        self.handle_ribbon_action(ribbon_action);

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

        // Render all currently visible 3D CAD viewports into their offscreen wgpu textures.
        if let Some(gpu) = self.gpu.as_mut() {
            if let Err(err) = gpu.render_viewports(&mut self.state, &self.viewport_outputs) {
                self.state.last_error = Some(err);
            }
        }
        let textures = self
            .gpu
            .as_ref()
            .map(GpuViewportBridge::texture_ids)
            .unwrap_or_default();

        // Reset active flag before DockArea renders; Feedback sets it true if visible this frame.
        self.state.feedback.is_tab_active = false;

        // Central Dockable Area (Layer Tree + Project Explorer + CAD Viewport(s))
        let mut viewer = HavexTabViewer {
            state: &mut self.state,
            textures,
            layer_action: LayerTreeAction::default(),
            project_explorer_action: ProjectExplorerAction::default(),
            analyse_action: AnalysePanelAction::default(),
            viewport_outputs: BTreeMap::new(),
            visible_cad_tabs: Vec::new(),
            requested_activate_viewport: None,
            closed_viewports: Vec::new(),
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
        let analyse_action = viewer.analyse_action;
        let visible_cad_tabs = viewer.visible_cad_tabs;
        let requested_activate = viewer.requested_activate_viewport;
        let closed_viewports = viewer.closed_viewports;
        self.viewport_outputs = viewer.viewport_outputs;

        for closed_id in closed_viewports {
            self.viewport_outputs.remove(&closed_id);
            if let Some(gpu) = self.gpu.as_mut() {
                gpu.remove_target(closed_id);
            }
        }

        // Sync active CAD viewport when user clicks an inactive split tab or switches tabs in a leaf.
        let mut switched_viewport = false;
        if let Some(req_id) = requested_activate {
            switched_viewport = self.state.switch_active_viewport(req_id);
        } else if !visible_cad_tabs.is_empty()
            && !self
                .state
                .active_viewport_id
                .is_some_and(|aid| visible_cad_tabs.contains(&aid))
        {
            switched_viewport = self.state.switch_active_viewport(visible_cad_tabs[0]);
        }
        if switched_viewport {
            ctx.request_repaint();
        }
        self.handle_layer_action(layer_action);
        self.handle_project_explorer_action(project_explorer_action);
        if analyse_action.open_cross_section {
            self.focus_or_open_panel(PanelTab::CrossSection);
        }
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
        show_element_inspect_dialogs(&ctx, &mut self.state);
        show_volume_setup_dialog(&ctx, &mut self.state, &mut self.dock_state);
        show_contour_dialog(&ctx, &mut self.state);
        show_draw_and_home_edit_dialogs(&ctx, &mut self.state);
        show_selection_dialogs(&ctx, &mut self.state);
        if show_edit_dialogs(&ctx, &mut self.state) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.state.tick_live_save();
        self.state.sync_feedback_from_status();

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
        self.state.clear_all_edit_stacks();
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
                format!("{first_name} (+{} lainnya)", dialog.paths.len() - 1)
            } else {
                first_name.to_string()
            };

            let mut open = true;
            let modal_id = egui::Id::unique("havex_dxf_import_group_modal");
            let (window, just_opened) = crate::theme::centered_dialog_window(
                ctx,
                modal_id,
                "Impor DXF ke Group (.hvxgrp)",
                &mut open,
            );
            let filter_key = modal_id.with("layer_filter");
            let mut layer_filter = if just_opened {
                String::new()
            } else {
                ctx.data_mut(|d| d.get_temp::<String>(filter_key).unwrap_or_default())
            };

            window
                .resizable(true)
                .default_width(470.0)
                .min_width(400.0)
                .show(ctx, |ui| {
                    ui.small(format!("File: {file_summary}"));
                    ui.add_space(6.0);

                    let mut enter_pressed = false;

                    egui::Grid::new("dxf_import_target_grid")
                        .num_columns(2)
                        .spacing([10.0, 6.0])
                        .show(ui, |ui| {
                            if existing_groups.is_empty() {
                                ui.label("Group Baru (.hvxgrp):");
                                let grp_edit = ui.add(
                                    egui::TextEdit::singleline(&mut dialog.new_group_name)
                                        .hint_text("Ketik nama group baru (mis. pit8.hvxgrp)...")
                                        .desired_width(280.0),
                                );
                                if just_opened {
                                    grp_edit.request_focus();
                                }
                                if grp_edit.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    enter_pressed = true;
                                }
                                ui.end_row();
                            } else {
                                ui.label("Group Tujuan (.hvxgrp):");
                                let selected_lbl = if dialog.create_new_group {
                                    "+ Group Baru (.hvxgrp)..."
                                } else {
                                    dialog.selected_group.as_str()
                                };
                                egui::ComboBox::from_id_salt("dxf_drop_cad_group_combo")
                                    .width(280.0)
                                    .selected_text(selected_lbl)
                                    .show_ui(ui, |ui| {
                                        for g in &existing_groups {
                                            if ui
                                                .selectable_label(
                                                    !dialog.create_new_group
                                                        && dialog.selected_group == *g,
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
                                                "+ Group Baru (.hvxgrp)...",
                                            )
                                            .clicked()
                                        {
                                            dialog.create_new_group = true;
                                        }
                                    });
                                ui.end_row();

                                if dialog.create_new_group {
                                    ui.label("Nama Group Baru:");
                                    let grp_edit = ui.add(
                                        egui::TextEdit::singleline(&mut dialog.new_group_name)
                                            .hint_text(
                                                "Ketik nama group baru (mis. pit8.hvxgrp)...",
                                            )
                                            .desired_width(280.0),
                                    );
                                    if grp_edit.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    {
                                        enter_pressed = true;
                                    }
                                    ui.end_row();
                                }
                            }
                        });

                    ui.add_space(6.0);
                    ui.separator();

                    // Top default option: merge all DXF entities into 1 layer.
                    if dialog.paths.len() == 1 {
                        ui.checkbox(
                            &mut dialog.merge_into_single_layer,
                            "Gabung semua entitas ke 1 layer (default)",
                        );
                        if dialog.merge_into_single_layer {
                            ui.horizontal(|ui| {
                                ui.label("Nama layer:");
                                let layer_edit = ui.add(
                                    egui::TextEdit::singleline(&mut dialog.single_layer_name)
                                        .desired_width(f32::INFINITY),
                                );
                                if layer_edit.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    enter_pressed = true;
                                }
                            });
                        }

                        if !dialog.dxf_layers.is_empty() {
                            ui.add_space(4.0);
                            if !dialog.merge_into_single_layer {
                                let selected_count =
                                    dialog.selected_dxf_layers.iter().filter(|&&s| s).count();
                                let total_count = dialog.dxf_layers.len();
                                ui.horizontal(|ui| {
                                    ui.small(format!(
                                        "Layer internal DXF ({selected_count}/{total_count} dipilih):"
                                    ));
                                    if ui.small_button("Pilih Semua").clicked() {
                                        dialog.selected_dxf_layers.fill(true);
                                    }
                                    if ui.small_button("Kosongkan").clicked() {
                                        dialog.selected_dxf_layers.fill(false);
                                    }
                                });
                                ui.add(
                                    egui::TextEdit::singleline(&mut layer_filter)
                                        .hint_text("Cari nama layer DXF...")
                                        .desired_width(f32::INFINITY),
                                );
                                let q = layer_filter.trim().to_ascii_lowercase();
                                ui.add_space(2.0);
                                egui::ScrollArea::vertical()
                                    .max_height(200.0)
                                    .show(ui, |ui| {
                                        for (idx, layer) in dialog.dxf_layers.iter().enumerate() {
                                            if !q.is_empty()
                                                && !layer.name.to_ascii_lowercase().contains(&q)
                                            {
                                                continue;
                                            }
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
                                                                "{} titik | {} garis | {} 3DF | {} teks",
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
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Jika nama layer bentrok:");
                        ui.selectable_value(
                            &mut dialog.conflict_policy,
                            LayerConflictPolicy::AutoRename,
                            "Ubah Nama Otomatis",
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

                    if crate::theme::consume_escape_key(ctx) {
                        close_modal = true;
                    }

                    if let Some(ref err) = dialog.error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).color(crate::theme::COLOR_ERROR));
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
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    can_submit,
                                    crate::theme::primary_button("Impor & Simpan .hvxgrp"),
                                )
                                .clicked()
                                || (enter_pressed && can_submit)
                            {
                                submit = true;
                            }
                            if ui.button("Batal").clicked() {
                                close_modal = true;
                            }
                        });
                    });
                });

            ctx.data_mut(|d| d.insert_temp(filter_key, layer_filter));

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
            let (window, just_opened) = crate::theme::centered_dialog_window(
                ctx,
                modal_id,
                format!("Impor MineScape .dgn — {file_label}"),
                &mut open,
            );
            let filter_key = modal_id.with("layer_filter");
            let mut layer_filter = if just_opened {
                String::new()
            } else {
                ctx.data_mut(|d| d.get_temp::<String>(filter_key).unwrap_or_default())
            };

            window
                .resizable(true)
                .default_width(470.0)
                .min_width(400.0)
                .show(ctx, |ui| {
                    ui.small(format!(
                        "Origin Desain (UTM): E={ox:.3} m, N={oy:.3} m, Z={oz:.3} m"
                    ));
                    if let Some(ref grp) = target_group {
                        ui.small(format!(
                            "Layer terpilih akan digabung ke group '{grp}'."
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
                                    crate::theme::COLOR_WARNING,
                                    format!(
                                        "Group '{existing}' sudah ada. Pilih gabung atau pisah dengan nama kustom:"
                                    ),
                                );
                                ui.horizontal(|ui| {
                                    ui.radio_value(
                                        &mut modal.conflict_mode,
                                        DgnGroupConflictMode::Merge,
                                        format!("Gabung ke '{existing}'"),
                                    );
                                    ui.radio_value(
                                        &mut modal.conflict_mode,
                                        DgnGroupConflictMode::SeparateCustom,
                                        "Pisah (Nama Kustom)",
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
                                            .hint_text("mis. pit8_v2"),
                                        );
                                    });
                                }
                            });
                        ui.add_space(4.0);
                    } else {
                        ui.small(format!(
                            "Layer terpilih akan diimpor sebagai group '{file_label}' di bawah Layer CAD."
                        ));
                    }

                    let selected_count = modal.selected.iter().filter(|&&s| s).count();
                    let total_count = modal.summary.layers.len();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.small(format!("{selected_count}/{total_count} layer dipilih"));
                        if ui.small_button("Pilih Semua").clicked() {
                            modal.selected.fill(true);
                        }
                        if ui.small_button("Kosongkan").clicked() {
                            modal.selected.fill(false);
                        }
                    });
                    ui.add(
                        egui::TextEdit::singleline(&mut layer_filter)
                            .hint_text("Cari nama layer .dgn...")
                            .desired_width(f32::INFINITY),
                    );
                    let q = layer_filter.trim().to_ascii_lowercase();
                    ui.separator();

                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for (idx, layer) in modal.summary.layers.iter().enumerate() {
                                if !q.is_empty() && !layer.name.to_ascii_lowercase().contains(&q) {
                                    continue;
                                }
                                if let Some(checked) = modal.selected.get_mut(idx) {
                                    ui.horizontal(|ui| {
                                        ui.checkbox(checked, &layer.name);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.small(format!(
                                                    "{} titik | {} garis | {} poli | {} teks",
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
                            "Memilih >{} layer: layer akan disembunyikan dulu (on-demand) untuk menghemat RAM — centang di Layer Tree untuk menampilkan.",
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
                            crate::theme::COLOR_ERROR,
                            if custom_trimmed.is_empty() {
                                "Nama group kustom tidak boleh kosong."
                            } else {
                                "Nama group kustom sudah dipakai; gunakan nama lain."
                            },
                        );
                    }

                    if crate::theme::consume_escape_key(ctx) {
                        close_modal = true;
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

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    !selected_names.is_empty() && !custom_conflict,
                                    crate::theme::primary_button(format!(
                                        "Impor Terpilih ({})",
                                        selected_names.len()
                                    )),
                                )
                                .clicked()
                            {
                                do_import = Some((
                                    modal.path.clone(),
                                    selected_names,
                                    resolved_target_group,
                                ));
                                close_modal = true;
                            }
                            if ui.button("Batal").clicked() {
                                close_modal = true;
                            }
                        });
                    });
                });

            ctx.data_mut(|d| d.insert_temp(filter_key, layer_filter));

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
            let (title, field_label, action_label) = match &dialog.mode {
                GroupDialogMode::Create {
                    domain: GroupDomain::Cad,
                } => ("Group CAD Baru", "Nama group:", "Buat"),
                GroupDialogMode::Create {
                    domain: GroupDomain::Surface,
                } => ("Group Surface Baru", "Nama group:", "Buat"),
                GroupDialogMode::Rename {
                    domain: GroupDomain::Cad,
                    ..
                } => ("Ubah Nama Group CAD", "Nama group:", "Simpan"),
                GroupDialogMode::Rename {
                    domain: GroupDomain::Surface,
                    ..
                } => ("Ubah Nama Group Surface", "Nama group:", "Simpan"),
                GroupDialogMode::CreateLayer { .. } => ("Layer CAD Baru", "Nama layer:", "Buat"),
            };

            let mut open = true;
            let (window, just_opened) = crate::theme::centered_dialog_window(
                ctx,
                egui::Id::unique("havex_group_dialog_modal"),
                title,
                &mut open,
            );
            window.default_width(340.0).show(ctx, |ui| {
                if let GroupDialogMode::CreateLayer { ref group_name } = dialog.mode {
                    ui.small(format!("Group: {group_name}"));
                    ui.add_space(2.0);
                }
                ui.label(field_label);
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut dialog.input_name).desired_width(f32::INFINITY),
                );
                if just_opened {
                    edit.request_focus();
                }
                let enter_pressed =
                    edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if crate::theme::consume_escape_key(ctx) {
                    close_modal = true;
                }

                if let Some(ref err) = dialog.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(crate::theme::COLOR_ERROR));
                }

                ui.add_space(6.0);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_submit = !dialog.input_name.trim().is_empty();
                        if ui
                            .add_enabled(can_submit, crate::theme::primary_button(action_label))
                            .clicked()
                            || (enter_pressed && can_submit)
                        {
                            submit = Some((dialog.mode.clone(), dialog.input_name.clone()));
                        }
                        if ui.button("Batal").clicked() {
                            close_modal = true;
                        }
                    });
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
                GroupDialogMode::CreateLayer { group_name } => self
                    .state
                    .create_empty_cad_layer(&group_name, &name)
                    .map(|_| String::new()),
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
                            format!("Pindahkan {count} Layer CAD ke Group")
                        } else {
                            "Pindahkan Layer CAD ke Group".to_string()
                        };
                        (t, "Pindahkan")
                    }
                    (
                        GroupDomain::Cad,
                        LayerTransferTargetKind::Layers,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Salin {count} Layer CAD ke Group")
                        } else {
                            "Salin Layer CAD ke Group".to_string()
                        };
                        (t, "Salin")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Layers,
                        LayerTransferMode::Move,
                    ) => {
                        let t = if count > 1 {
                            format!("Pindahkan {count} Surface ke Group")
                        } else {
                            "Pindahkan Surface ke Group".to_string()
                        };
                        (t, "Pindahkan")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Layers,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Salin {count} Surface ke Group")
                        } else {
                            "Salin Surface ke Group".to_string()
                        };
                        (t, "Salin")
                    }
                    (
                        GroupDomain::Cad,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Move,
                    ) => {
                        let t = if count > 1 {
                            format!("Pindahkan {count} Group CAD ke Group")
                        } else {
                            "Pindahkan Group CAD ke Group".to_string()
                        };
                        (t, "Pindahkan")
                    }
                    (
                        GroupDomain::Cad,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Salin {count} Group CAD ke Group")
                        } else {
                            "Salin Group CAD ke Group".to_string()
                        };
                        (t, "Salin")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Move,
                    ) => {
                        let t = if count > 1 {
                            format!("Pindahkan {count} Group Surface ke Group")
                        } else {
                            "Pindahkan Group Surface ke Group".to_string()
                        };
                        (t, "Pindahkan")
                    }
                    (
                        GroupDomain::Surface,
                        LayerTransferTargetKind::Groups,
                        LayerTransferMode::Copy,
                    ) => {
                        let t = if count > 1 {
                            format!("Salin {count} Group Surface ke Group")
                        } else {
                            "Salin Group Surface ke Group".to_string()
                        };
                        (t, "Salin")
                    }
                };

            let mut open = true;
            let (window, just_opened) = crate::theme::centered_dialog_window(
                ctx,
                egui::Id::unique("havex_layer_transfer_modal"),
                title,
                &mut open,
            );
            window.default_width(360.0).show(ctx, |ui| {
                let noun = match dialog.target_kind {
                    LayerTransferTargetKind::Layers => "Pilihan",
                    LayerTransferTargetKind::Groups => "Group",
                };
                ui.small(format!(
                    "{noun}: {}  (dari {})",
                    dialog.layer_name, dialog.source_group
                ));
                ui.add_space(6.0);

                let has_existing = !dialog.available_groups.is_empty();
                let mut switched_to_new = false;
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(has_existing, |ui| {
                        if ui
                            .radio(!dialog.create_new_group, "Group yang ada")
                            .clicked()
                        {
                            dialog.create_new_group = false;
                            dialog.error = None;
                        }
                    });
                    if ui.radio(dialog.create_new_group, "Group baru").clicked() {
                        if !dialog.create_new_group {
                            switched_to_new = true;
                        }
                        dialog.create_new_group = true;
                        dialog.error = None;
                    }
                });

                let mut enter_pressed = false;
                if dialog.create_new_group || !has_existing {
                    dialog.create_new_group = true;
                    ui.label("Nama group baru:");
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut dialog.new_group_name)
                            .desired_width(f32::INFINITY),
                    );
                    if just_opened || switched_to_new {
                        edit.request_focus();
                    }
                    enter_pressed =
                        edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                } else {
                    ui.label("Group tujuan:");
                    egui::ComboBox::from_id_salt("havex_layer_transfer_target_group")
                        .width(ui.available_width())
                        .selected_text(&dialog.selected_group)
                        .show_ui(ui, |ui| {
                            for g in &dialog.available_groups {
                                ui.selectable_value(&mut dialog.selected_group, g.clone(), g);
                            }
                        });
                }

                if crate::theme::consume_escape_key(ctx) {
                    close_modal = true;
                }

                if let Some(ref err) = dialog.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(crate::theme::COLOR_ERROR));
                }

                ui.add_space(6.0);
                ui.separator();
                let target_valid = if dialog.create_new_group {
                    !dialog.new_group_name.trim().is_empty()
                } else {
                    !dialog.selected_group.trim().is_empty()
                };
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(target_valid, crate::theme::primary_button(action_label))
                            .clicked()
                            || (enter_pressed && target_valid)
                        {
                            submit = true;
                        }
                        if ui.button("Batal").clicked() {
                            close_modal = true;
                        }
                    });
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
        let mut pending_source_cad_layer_id: Option<String> = None;

        let existing_groups = self.state.available_hvxsfc_groups();
        let cad_source_groups: Vec<_> = self
            .state
            .ordered_cad_groups()
            .into_iter()
            .filter_map(|(group_name, indices)| {
                let layers: Vec<_> = indices
                    .into_iter()
                    .filter_map(|i| self.state.boundaries.get(i))
                    .map(|b| (b.id.clone(), b.name.clone(), b.can_build_surface()))
                    .collect();
                if layers.is_empty() {
                    None
                } else {
                    Some((group_name, layers))
                }
            })
            .collect();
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
                    "Buat TIN / Simpan Surface (.hvxsfc)",
                    format!("Sumber Layer CAD: {source_layer_name}"),
                ),
                BuildSurfaceDialogSource::ExternalFile { path } => (
                    "Impor Surface (.hvxsfc)",
                    format!(
                        "File Sumber: {}",
                        path.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("surface")
                    ),
                ),
            };

            let mut open = true;
            let max_body_height = (ctx.content_rect().height() * 0.62).clamp(240.0, 480.0);
            let (window, just_opened) = crate::theme::centered_dialog_window(
                ctx,
                egui::Id::unique("havex_build_tin_dialog_modal"),
                window_title,
                &mut open,
            );
            window
                .collapsible(true)
                .resizable(true)
                .default_width(460.0)
                .min_width(380.0)
                .show(ctx, |ui| {
                    ui.small(&source_summary);
                    if has_project {
                        ui.small("Mesh TIN hasil bake akan disimpan ke surface/<group>.hvxsfc.");
                    } else {
                        ui.small("Mode standalone: mesh TIN disimpan di memori (buka proyek untuk menyimpan ke surface/*.hvxsfc).");
                    }
                    ui.add_space(6.0);

                    let mut enter_pressed = false;

                    egui::ScrollArea::vertical()
                        .max_height(max_body_height)
                        .show(ui, |ui| {
                            egui::Grid::new("build_tin_target_grid")
                                .num_columns(2)
                                .spacing([10.0, 6.0])
                                .show(ui, |ui| {
                                    // Source CAD Group & Layer (editable when building from CAD)
                                    if let BuildSurfaceDialogSource::CadLayer {
                                        ref cad_layer_id,
                                        ref source_layer_name,
                                    } = dialog.source
                                    {
                                        if !cad_source_groups.is_empty() {
                                            let current_group_idx = cad_source_groups
                                                .iter()
                                                .position(|(_, layers)| {
                                                    layers
                                                        .iter()
                                                        .any(|(id, _, _)| id == cad_layer_id)
                                                })
                                                .unwrap_or(0);
                                            let current_group_name =
                                                cad_source_groups[current_group_idx].0.as_str();

                                            ui.label("Group Layer Asal:");
                                            egui::ComboBox::from_id_salt(
                                                "build_tin_source_cad_group_combo",
                                            )
                                            .width(260.0)
                                            .selected_text(current_group_name)
                                            .show_ui(ui, |ui| {
                                                for (gidx, (gname, layers)) in
                                                    cad_source_groups.iter().enumerate()
                                                {
                                                    let is_sel = gidx == current_group_idx;
                                                    let first_buildable = layers
                                                        .iter()
                                                        .find(|(_, _, can_build)| *can_build);
                                                    let resp = ui.add_enabled(
                                                        first_buildable.is_some() || is_sel,
                                                        egui::Button::selectable(is_sel, gname),
                                                    );
                                                    if first_buildable.is_none() && !is_sel {
                                                        resp.on_disabled_hover_text(
                                                            "Group tidak memiliki layer dengan geometri yang cukup untuk TIN",
                                                        );
                                                    } else if resp.clicked() && !is_sel {
                                                        if let Some((next_id, _, _)) =
                                                            first_buildable
                                                        {
                                                            pending_source_cad_layer_id =
                                                                Some(next_id.clone());
                                                        }
                                                    }
                                                }
                                            });
                                            ui.end_row();

                                            let current_layers =
                                                &cad_source_groups[current_group_idx].1;
                                            ui.label("Layer Asal:");
                                            egui::ComboBox::from_id_salt(
                                                "build_tin_source_cad_layer_combo",
                                            )
                                            .width(260.0)
                                            .selected_text(source_layer_name.as_str())
                                            .show_ui(ui, |ui| {
                                                for (lid, lname, can_build) in current_layers {
                                                    let is_sel = lid == cad_layer_id;
                                                    let resp = ui.add_enabled(
                                                        *can_build || is_sel,
                                                        egui::Button::selectable(is_sel, lname),
                                                    );
                                                    if !*can_build && !is_sel {
                                                        resp.on_disabled_hover_text(
                                                            "Layer tidak memiliki cukup geometri untuk TIN",
                                                        );
                                                    } else if resp.clicked() && !is_sel {
                                                        pending_source_cad_layer_id =
                                                            Some(lid.clone());
                                                    }
                                                }
                                            });
                                            ui.end_row();
                                        }
                                    }

                                    // Target Surface Group (.hvxsfc)
                                    if existing_groups.is_empty() {
                                        ui.label("Group Surface Baru:");
                                        let grp_edit = ui.add(
                                            egui::TextEdit::singleline(&mut dialog.new_group_name)
                                                .hint_text(
                                                    "Ketik nama group (mis. topo.hvxsfc)...",
                                                )
                                                .desired_width(260.0),
                                        );
                                        if just_opened && dialog.new_group_name.trim().is_empty() {
                                            grp_edit.request_focus();
                                        }
                                        if grp_edit.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        {
                                            enter_pressed = true;
                                        }
                                        ui.end_row();
                                    } else {
                                        ui.label("Group Surface Tujuan:");
                                        let selected_lbl = if dialog.create_new_group {
                                            "+ Group Surface Baru (.hvxsfc)..."
                                        } else {
                                            dialog.selected_group.as_str()
                                        };
                                        egui::ComboBox::from_id_salt(
                                            "build_tin_surface_group_combo",
                                        )
                                        .width(260.0)
                                        .selected_text(selected_lbl)
                                        .show_ui(ui, |ui| {
                                            for g in &existing_groups {
                                                if ui
                                                    .selectable_label(
                                                        !dialog.create_new_group
                                                            && dialog.selected_group == *g,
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
                                                    "+ Group Surface Baru (.hvxsfc)...",
                                                )
                                                .clicked()
                                            {
                                                dialog.create_new_group = true;
                                            }
                                        });
                                        ui.end_row();

                                        if dialog.create_new_group {
                                            ui.label("Nama Group Baru:");
                                            let grp_edit = ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut dialog.new_group_name,
                                                )
                                                .hint_text(
                                                    "Ketik nama group (mis. topo.hvxsfc)...",
                                                )
                                                .desired_width(260.0),
                                            );
                                            if grp_edit.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                enter_pressed = true;
                                            }
                                            ui.end_row();
                                        }
                                    }

                                    ui.label("Nama Surface:");
                                    ui.horizontal(|ui| {
                                        let surf_edit = ui.add(
                                            egui::TextEdit::singleline(&mut dialog.surface_name)
                                                .hint_text("Ketik nama surface...")
                                                .desired_width(214.0),
                                        );
                                        if surf_edit.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        {
                                            enter_pressed = true;
                                        }
                                        ui.color_edit_button_rgba_unmultiplied(
                                            &mut dialog.solid_color,
                                        )
                                        .on_hover_text("Warna solid default surface");
                                    });
                                    ui.end_row();

                                    ui.label("Jika Nama Bentrok:");
                                    ui.horizontal(|ui| {
                                        ui.selectable_value(
                                            &mut dialog.conflict_policy,
                                            SurfaceConflictPolicy::AutoRename,
                                            "Ubah Nama Otomatis",
                                        );
                                        ui.selectable_value(
                                            &mut dialog.conflict_policy,
                                            SurfaceConflictPolicy::Overwrite,
                                            "Timpa",
                                        );
                                    });
                                    ui.end_row();
                                });

                            ui.add_space(6.0);
                            ui.separator();
                            ui.strong("Opsi Geometri TIN");
                            ui.add_space(2.0);

                            // Potong Sisi Panjang (Trim Long Edges)
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(
                                    &mut dialog.trim_max_edge_enabled,
                                    "Potong Sisi Panjang",
                                )
                                .on_hover_text(
                                    "Hapus segitiga jembatan panjang sebelum disimpan ke .hvxsfc",
                                );
                                if dialog.trim_max_edge_enabled {
                                    ui.label("Maks (m):");
                                    ui.add(
                                        egui::DragValue::new(&mut dialog.trim_max_edge_length_m)
                                            .speed(1.0)
                                            .range(0.5..=5000.0),
                                    );
                                }
                            });
                            if dialog.trim_max_edge_enabled {
                                ui.indent("build_tin_trim_opts", |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.checkbox(
                                            &mut dialog.trim_preserve_breaklines,
                                            "Pertahankan breakline",
                                        );
                                        ui.checkbox(
                                            &mut dialog.trim_boundary_only,
                                            "Kupas tepi luar saja",
                                        );
                                    });
                                });
                            }

                            // Potong ke Batas (Crop to Boundary)
                            ui.add_space(4.0);
                            ui.add_enabled_ui(can_crop, |ui| {
                                ui.checkbox(&mut dialog.crop_enabled, "Potong ke Batas (Crop)")
                                    .on_hover_text(
                                        "Potong mesh TIN menggunakan poligon tertutup dari layer sumber, layer CAD lain, atau pilihan di viewport 3D",
                                    );
                            });
                            if !can_crop {
                                ui.small(
                                    "(Muat minimal satu layer CAD dengan poligon tertutup untuk mengaktifkan crop)",
                                );
                            } else if dialog.crop_enabled {
                                if !source_has_own_polygons
                                    && dialog.crop_mode == BuildSurfaceCropMode::OwnPolygon
                                {
                                    dialog.crop_mode = BuildSurfaceCropMode::BoundaryLayer;
                                }

                                ui.indent("build_tin_crop_opts", |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.add_enabled_ui(source_has_own_polygons, |ui| {
                                            ui.selectable_value(
                                                &mut dialog.crop_mode,
                                                BuildSurfaceCropMode::OwnPolygon,
                                                format!("Poligon Sumber ({own_poly_count})"),
                                            );
                                        });
                                        ui.add_enabled_ui(!polygon_layers.is_empty(), |ui| {
                                            ui.selectable_value(
                                                &mut dialog.crop_mode,
                                                BuildSurfaceCropMode::BoundaryLayer,
                                                "Layer CAD",
                                            );
                                            ui.selectable_value(
                                                &mut dialog.crop_mode,
                                                BuildSurfaceCropMode::PickedInViewport,
                                                "Pilih di 3D",
                                            );
                                        });
                                    });
                                    ui.add_space(2.0);

                                    match dialog.crop_mode {
                                        BuildSurfaceCropMode::OwnPolygon => {
                                            ui.small(format!(
                                                "Memakai {own_poly_count} poligon tertutup dari layer CAD sumber."
                                            ));
                                        }
                                        BuildSurfaceCropMode::BoundaryLayer => {
                                            if dialog.crop_boundary_layer_id.is_none()
                                                && !polygon_layers.is_empty()
                                            {
                                                dialog.crop_boundary_layer_id =
                                                    Some(polygon_layers[0].0.clone());
                                                dialog.crop_feature_id = None;
                                            }
                                            let selected_bnd_label = dialog
                                                .crop_boundary_layer_id
                                                .as_deref()
                                                .and_then(|bid| {
                                                    polygon_layers
                                                        .iter()
                                                        .find(|(id, _, _)| id == bid)
                                                        .map(|(_, n, f)| {
                                                            format!("{n} ({})", f.len())
                                                        })
                                                })
                                                .unwrap_or_else(|| {
                                                    "(Pilih Layer Batas)".to_string()
                                                });
                                            egui::Grid::new("build_tin_crop_bnd_grid")
                                                .num_columns(2)
                                                .spacing([8.0, 4.0])
                                                .show(ui, |ui| {
                                                    ui.label("Layer Batas:");
                                                    egui::ComboBox::from_id_salt(
                                                        "build_tin_crop_bnd_combo",
                                                    )
                                                    .width(220.0)
                                                    .selected_text(selected_bnd_label)
                                                    .show_ui(ui, |ui| {
                                                        for (bid, bname, feats) in &polygon_layers {
                                                            if ui
                                                                .selectable_value(
                                                                    &mut dialog
                                                                        .crop_boundary_layer_id,
                                                                    Some(bid.clone()),
                                                                    format!(
                                                                        "{bname} ({})",
                                                                        feats.len()
                                                                    ),
                                                                )
                                                                .changed()
                                                            {
                                                                dialog.crop_feature_id = None;
                                                            }
                                                        }
                                                    });
                                                    ui.end_row();

                                                    if let Some(ref bid) =
                                                        dialog.crop_boundary_layer_id
                                                    {
                                                        if let Some((_, _, feats)) = polygon_layers
                                                            .iter()
                                                            .find(|(id, _, _)| id == bid)
                                                        {
                                                            let poly_label =
                                                                match dialog.crop_feature_id {
                                                                    None => format!(
                                                                        "Semua poligon di layer ({})",
                                                                        feats.len()
                                                                    ),
                                                                    Some(fid) => feats
                                                                        .iter()
                                                                        .find(|(id, _)| *id == fid)
                                                                        .map(|(id, lbl)| {
                                                                            format!("#{id} {lbl}")
                                                                        })
                                                                        .unwrap_or_else(|| {
                                                                            format!("Poligon #{fid}")
                                                                        }),
                                                                };
                                                            ui.label("Poligon:");
                                                            egui::ComboBox::from_id_salt(
                                                                "build_tin_crop_poly_combo",
                                                            )
                                                            .width(220.0)
                                                            .selected_text(poly_label)
                                                            .show_ui(ui, |ui| {
                                                                ui.selectable_value(
                                                                    &mut dialog.crop_feature_id,
                                                                    None,
                                                                    format!(
                                                                        "Semua poligon di layer ({})",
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
                                                            ui.end_row();
                                                        }
                                                    }
                                                });
                                        }
                                        BuildSurfaceCropMode::PickedInViewport => {
                                            let picked_count = dialog.crop_picked_polygons.len();
                                            let inc_count = dialog
                                                .crop_picked_polygons
                                                .iter()
                                                .filter(|p| {
                                                    p.role
                                                        == crate::state::CropPolygonRole::Inclusive
                                                })
                                                .count();
                                            let exc_count = picked_count.saturating_sub(inc_count);
                                            ui.small(if picked_count == 0 {
                                                "Belum ada poligon dipilih. Klik tombol di bawah untuk memilih di viewport 3D (Esc untuk kembali ke dialog ini).".to_string()
                                            } else {
                                                format!(
                                                    "{picked_count} poligon dipilih ({inc_count} Inclusive, {exc_count} Exclusive)."
                                                )
                                            });
                                            ui.horizontal(|ui| {
                                                if ui.button("Pilih di Viewport 3D...").clicked() {
                                                    begin_pick_3d = true;
                                                }
                                                if picked_count > 0 && ui.button("Hapus Pilihan").clicked() {
                                                    dialog.crop_picked_polygons.clear();
                                                }
                                            });
                                            if !dialog.crop_picked_polygons.is_empty() {
                                                ui.add_space(4.0);
                                                let mut remove_idx: Option<usize> = None;
                                                egui::ScrollArea::vertical()
                                                    .id_salt("build_tin_picked_polys_scroll")
                                                    .max_height(130.0)
                                                    .show(ui, |ui| {
                                                        for (idx, picked) in dialog
                                                            .crop_picked_polygons
                                                            .iter_mut()
                                                            .enumerate()
                                                        {
                                                            let label = polygon_layers
                                                                .iter()
                                                                .find(|(bid, _, _)| {
                                                                    *bid == picked.layer_id
                                                                })
                                                                .map(|(_, bname, feats)| {
                                                                    feats
                                                                        .iter()
                                                                        .find(|(fid, _)| {
                                                                            *fid == picked
                                                                                .feature_id
                                                                        })
                                                                        .map(|(_, flbl)| {
                                                                            format!(
                                                                                "{}. {} #{} {}",
                                                                                idx + 1,
                                                                                bname,
                                                                                picked.feature_id,
                                                                                flbl
                                                                            )
                                                                        })
                                                                        .unwrap_or_else(|| {
                                                                            format!(
                                                                                "{}. {} #{}",
                                                                                idx + 1,
                                                                                bname,
                                                                                picked.feature_id
                                                                            )
                                                                        })
                                                                })
                                                                .unwrap_or_else(|| {
                                                                    format!(
                                                                        "{}. Poligon #{}",
                                                                        idx + 1,
                                                                        picked.feature_id
                                                                    )
                                                                });
                                                            ui.horizontal(|ui| {
                                                                let is_exc = picked.role
                                                                    == crate::state::CropPolygonRole::Exclusive;
                                                                let dot_color = if is_exc {
                                                                    egui::Color32::from_rgb(
                                                                        255, 92, 92,
                                                                    )
                                                                } else {
                                                                    egui::Color32::from_rgb(
                                                                        0, 224, 198,
                                                                    )
                                                                };
                                                                ui.label(
                                                                    RichText::new("●")
                                                                        .small()
                                                                        .color(dot_color),
                                                                );
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(label).small(),
                                                                    )
                                                                    .truncate(),
                                                                );
                                                                ui.with_layout(
                                                                    egui::Layout::right_to_left(
                                                                        egui::Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        if ui
                                                                            .small_button("×")
                                                                            .on_hover_text(
                                                                                "Hapus poligon ini",
                                                                            )
                                                                            .clicked()
                                                                        {
                                                                            remove_idx = Some(idx);
                                                                        }
                                                                        ui.selectable_value(
                                                                            &mut picked.role,
                                                                            crate::state::CropPolygonRole::Exclusive,
                                                                            RichText::new("Excl")
                                                                                .small()
                                                                                .color(
                                                                                    if is_exc {
                                                                                        crate::theme::COLOR_ERROR
                                                                                    } else {
                                                                                        crate::theme::TEXT_SECONDARY
                                                                                    },
                                                                                ),
                                                                        )
                                                                        .on_hover_text(
                                                                            "Exclusive: melubangi surface pada area poligon ini",
                                                                        );
                                                                        ui.selectable_value(
                                                                            &mut picked.role,
                                                                            crate::state::CropPolygonRole::Inclusive,
                                                                            RichText::new("Incl")
                                                                                .small()
                                                                                .color(
                                                                                    if !is_exc {
                                                                                        crate::theme::COLOR_SUCCESS
                                                                                    } else {
                                                                                        crate::theme::TEXT_SECONDARY
                                                                                    },
                                                                                ),
                                                                        )
                                                                        .on_hover_text(
                                                                            "Inclusive: mempertahankan surface di dalam poligon ini",
                                                                        );
                                                                    },
                                                                );
                                                            });
                                                        }
                                                    });
                                                if let Some(rm) = remove_idx {
                                                    dialog.crop_picked_polygons.remove(rm);
                                                }
                                            }
                                        }
                                    }
                                });
                            }

                            ui.add_space(6.0);
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(&mut dialog.preview_enabled, "Pratinjau 3D Langsung")
                                    .on_hover_text(
                                        "Tampilkan pratinjau TIN secara real-time di viewport 3D saat opsi Trim/Crop diubah",
                                    );
                                if dialog.preview_enabled {
                                    ui.checkbox(&mut dialog.preview_wireframe, "Wireframe")
                                        .on_hover_text("Tampilkan garis segitiga pada pratinjau 3D");
                                }
                            });
                            if dialog.preview_enabled {
                                match &preview_status {
                                    crate::state::BuildTinPreviewStatus::Idle => {}
                                    crate::state::BuildTinPreviewStatus::Computing => {
                                        ui.label(
                                            RichText::new("Memperbarui pratinjau 3D...")
                                                .small()
                                                .color(crate::theme::COLOR_INFO),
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
                                            format!(
                                                "{triangle_count} tri (awal {base_triangle_count})"
                                            )
                                        } else {
                                            format!("{triangle_count} tri")
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "Pratinjau: {tri_text} | {vertex_count} vtx | Luas: {area_2d_m2:.1} m² ({elapsed_ms:.0} ms)"
                                            ))
                                            .small()
                                            .color(crate::theme::COLOR_SUCCESS),
                                        );
                                    }
                                    crate::state::BuildTinPreviewStatus::Error(msg) => {
                                        ui.label(
                                            RichText::new(format!("Pratinjau: {msg}"))
                                                .small()
                                                .color(crate::theme::COLOR_WARNING),
                                        );
                                    }
                                }
                            }
                        });

                    if crate::theme::consume_escape_key(ctx) {
                        close_modal = true;
                    }

                    if let Some(ref err) = dialog.error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).color(crate::theme::COLOR_ERROR));
                    }

                    let target_group = if dialog.create_new_group {
                        dialog.new_group_name.trim().to_string()
                    } else {
                        dialog.selected_group.trim().to_string()
                    };
                    let target_surface = dialog.surface_name.trim().to_string();
                    let can_submit = !target_group.is_empty() && !target_surface.is_empty();
                    if !can_submit {
                        let missing = match (target_group.is_empty(), target_surface.is_empty()) {
                            (true, true) => "Isi nama group surface dan nama surface terlebih dahulu.",
                            (true, false) => "Isi nama group surface terlebih dahulu.",
                            (false, true) => "Isi nama surface terlebih dahulu.",
                            (false, false) => "",
                        };
                        ui.small(RichText::new(missing).color(crate::theme::COLOR_WARNING));
                    }
                    let submit_label = if has_project {
                        "Buat & Simpan .hvxsfc"
                    } else {
                        "Buat TIN"
                    };

                    ui.add_space(6.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(can_submit, crate::theme::primary_button(submit_label))
                                .clicked()
                                || (enter_pressed && can_submit)
                            {
                                submit = true;
                            }
                            if ui.button("Batal").clicked() {
                                close_modal = true;
                            }
                        });
                    });
                });

            if !open {
                close_modal = true;
            }
        }

        if let Some(new_cad_id) = pending_source_cad_layer_id {
            if let Err(err) = self.state.set_build_tin_source_cad_layer(&new_cad_id) {
                if let Some(dialog) = self.state.build_tin_dialog.as_mut() {
                    dialog.error = Some(err.to_string());
                }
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
        let (window, _) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_init_project_modal"),
            "Inisialisasi Proyek Havex",
            &mut open,
        );
        window.default_width(420.0).show(ctx, |ui| {
            ui.label("Folder ini belum merupakan proyek Havex. Inisialisasi sebagai proyek Havex?");
            ui.add_space(4.0);
            ui.label(
                crate::theme::text_mono(folder.display().to_string(), crate::theme::SIZE_MICRO)
                    .color(crate::theme::TEXT_SECONDARY),
            );
            ui.add_space(4.0);
            ui.small(
                "Jika Batal, sesi tetap berada di mode Standalone tanpa membuat folder .havex/.",
            );
            if crate::theme::consume_escape_key(ctx) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(crate::theme::primary_button("Inisialisasi Proyek"))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Batal").clicked() {
                        cancel = true;
                    }
                });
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
            let (window, _) = crate::theme::centered_dialog_window(
                ctx,
                egui::Id::unique("havex_adopt_asset_modal"),
                "Impor / Simpan Sebagai ke Proyek",
                &mut open,
            );
            window.default_width(440.0).show(ctx, |ui| {
                ui.small(format!("Sumber: {}", modal.source_path.display()));
                ui.add_space(6.0);

                let mut enter_pressed = false;
                egui::Grid::new("adopt_asset_form_grid")
                    .num_columns(2)
                    .spacing([10.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Folder tujuan:");
                        ui.horizontal(|ui| {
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
                        ui.end_row();

                        ui.label("Subfolder (opsional):");
                        let sub_edit = ui.add(
                            egui::TextEdit::singleline(&mut modal.subfolder)
                                .desired_width(270.0)
                                .hint_text("mis. pit8/2026-12 (kosong = root folder)"),
                        );
                        if sub_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label("Nama file:");
                        let fname_edit = ui.add(
                            egui::TextEdit::singleline(&mut modal.file_name).desired_width(270.0),
                        );
                        if fname_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });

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
                ui.add_space(6.0);
                ui.label(
                    crate::theme::text_mono(format!("Tujuan: {preview}"), crate::theme::SIZE_MICRO)
                        .color(crate::theme::TEXT_SECONDARY),
                );

                if let Some(ref err) = modal.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(crate::theme::COLOR_ERROR));
                }

                if crate::theme::consume_escape_key(ctx) {
                    close_modal = true;
                }

                ui.add_space(8.0);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_submit = !fname_clean.is_empty();
                        if ui
                            .add_enabled(
                                can_submit,
                                crate::theme::primary_button("Impor ke Proyek"),
                            )
                            .clicked()
                            || (enter_pressed && can_submit)
                        {
                            submit = true;
                        }
                        if ui.button("Batal").clicked() {
                            close_modal = true;
                        }
                    });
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
        let (window, _) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_unlock_external_modal"),
            "Buka Kunci File Eksternal untuk Edit Langsung",
            &mut open,
        );
        window.default_width(440.0).show(ctx, |ui| {
            ui.label(
                RichText::new(format!(
                    "Membuka kunci '{}' mengizinkan operasi Simpan menulis langsung ke file eksternal di luar proyek ini:",
                    modal.display_name
                ))
                .color(crate::theme::COLOR_WARNING),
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
                "Agar file asli tetap aman tanpa diubah, pilih Batal lalu gunakan 'Impor / Simpan Sebagai ke Proyek...'.",
            );
            if crate::theme::consume_escape_key(ctx) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(crate::theme::warning_button("Buka Kunci Edit Langsung"))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Batal").clicked() {
                        cancel = true;
                    }
                });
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
        let (window, _) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_convert_dgn_modal"),
            "Konversi .dgn ke Havex (.hvxgrp)",
            &mut open,
        );
        window.default_width(480.0).show(ctx, |ui| {
            ui.label(
                RichText::new(
                    "Konversi file .dgn proyek ini menjadi kontainer terkompresi .hvxgrp dan hapus file .dgn lama?",
                )
                .color(crate::theme::COLOR_WARNING),
            );
            ui.add_space(6.0);
            ui.label(
                crate::theme::text_mono(
                    format!("Sumber (akan dihapus): {}", modal.dgn_path.display()),
                    crate::theme::SIZE_MICRO,
                )
                .color(crate::theme::TEXT_SECONDARY),
            );
            ui.label(
                crate::theme::text_mono(
                    format!("Hasil (.hvxgrp):       {}", modal.hvxgrp_path.display()),
                    crate::theme::SIZE_MICRO,
                )
                .color(crate::theme::COLOR_SUCCESS),
            );
            ui.add_space(4.0);
            ui.small(
                "File .dgn lama hanya dihapus setelah file .hvxgrp baru berhasil ditulis secara atomik dan terverifikasi.",
            );
            if crate::theme::consume_escape_key(ctx) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(crate::theme::warning_button("Konversi & Hapus .dgn"))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Batal").clicked() {
                        cancel = true;
                    }
                });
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

        let (window, _) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_readonly_save_modal"),
            "Aset Eksternal Hanya-Baca",
            &mut open,
        );
        window.default_width(460.0).show(ctx, |ui| {
            ui.label(RichText::new(&modal.message).color(crate::theme::COLOR_WARNING));
            ui.add_space(4.0);
            ui.small(
                "File eksternal bersifat Hanya-Baca secara default untuk mencegah penimpaan tak sengaja. Pilih salin ke dalam proyek atau buka kunci edit langsung:",
            );
            if crate::theme::consume_escape_key(ctx) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(in_project, crate::theme::primary_button("Impor ke Proyek..."))
                        .on_disabled_hover_text("Buka atau simpan folder proyek terlebih dahulu")
                        .clicked()
                    {
                        do_import = true;
                    }
                    if ui
                        .add(crate::theme::warning_button("Buka Kunci Edit..."))
                        .clicked()
                    {
                        do_unlock = true;
                    }
                    if ui.button("Batal").clicked() {
                        cancel = true;
                    }
                });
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

        let (window, _) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_dgn_conflict_modal"),
            "Konflik Modifikasi Eksternal",
            &mut open,
        );
        window.default_width(500.0).show(ctx, |ui| {
            ui.label(RichText::new(&modal.message).color(crate::theme::COLOR_ERROR));
            ui.add_space(4.0);
            ui.small(
                "File ini telah dimodifikasi di luar Havex sejak terakhir dimuat. Pilih tindakan:",
            );
            if crate::theme::consume_escape_key(ctx) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(crate::theme::primary_button("Muat Ulang dari Disk"))
                    .clicked()
                {
                    choice_reload = true;
                }
                if ui
                    .add(crate::theme::warning_button("Timpa (Buat Cadangan Dulu)"))
                    .clicked()
                {
                    choice_overwrite = true;
                }
                if ui
                    .button(format!("Simpan Salinan ke {PROJECT_GROUP_DIR}/"))
                    .clicked()
                {
                    choice_save_copy = true;
                }
                if ui.button("Batal").clicked() {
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
                "Pindahkan ke Sampah".to_string(),
                format!("Pindahkan group CAD '{group_name}' ({layer_count} layer) ke Sampah Proyek?"),
                file_path
                    .as_ref()
                    .map(|p| format!("File: {}", p.display())),
                "Item akan dipindahkan ke Sampah Proyek dan dapat dipulihkan dari Project Explorer › Trash.".to_string(),
                "Pindahkan ke Sampah".to_string(),
            ),
            DeleteConfirmTarget::CadLayer {
                layer_name,
                file_path,
                ..
            } => (
                "Pindahkan ke Sampah".to_string(),
                format!("Pindahkan layer CAD '{layer_name}' ke Sampah Proyek?"),
                Some(format!("Kontainer: {}", file_path.display())),
                "Item akan dipindahkan ke Sampah Proyek dan dapat dipulihkan dari Project Explorer › Trash.".to_string(),
                "Pindahkan ke Sampah".to_string(),
            ),
            DeleteConfirmTarget::SurfaceGroup {
                group_name,
                file_path,
                surface_count,
            } => (
                "Pindahkan ke Sampah".to_string(),
                format!(
                    "Pindahkan group surface '{group_name}' ({surface_count} surface) ke Sampah Proyek?"
                ),
                file_path
                    .as_ref()
                    .map(|p| format!("File: {}", p.display())),
                "Item akan dipindahkan ke Sampah Proyek dan dapat dipulihkan dari Project Explorer › Trash.".to_string(),
                "Pindahkan ke Sampah".to_string(),
            ),
            DeleteConfirmTarget::Surface {
                surface_name,
                file_path,
                ..
            } => (
                "Pindahkan ke Sampah".to_string(),
                format!("Pindahkan surface '{surface_name}' ke Sampah Proyek?"),
                Some(format!("Kontainer: {}", file_path.display())),
                "Item akan dipindahkan ke Sampah Proyek dan dapat dipulihkan dari Project Explorer › Trash.".to_string(),
                "Pindahkan ke Sampah".to_string(),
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
                        format!("Pindahkan {disk_count} ke Sampah & Hapus {mem_count}"),
                        format!(
                            "Pindahkan {disk_count} {} tersimpan ke Sampah Proyek dan hapus {mem_count} item memori belum tersimpan dari sesi?",
                            kind.plural_label()
                        ),
                        "Item tersimpan dapat dipulihkan dari Project Explorer › Trash. Item memori belum tersimpan di disk sehingga tidak bisa dipulihkan dari Sampah.".to_string(),
                        format!("Konfirmasi ({total} Item)"),
                    )
                } else if disk_count > 0 {
                    (
                        "Pindahkan ke Sampah".to_string(),
                        format!(
                            "Pindahkan {disk_count} {} ke Sampah Proyek?",
                            kind.plural_label()
                        ),
                        "Item akan dipindahkan ke Sampah Proyek dan dapat dipulihkan dari Project Explorer › Trash.".to_string(),
                        format!("Pindahkan {disk_count} ke Sampah"),
                    )
                } else {
                    (
                        format!("Hapus {mem_count} {}", kind.plural_label()),
                        format!(
                            "Hapus {mem_count} {} belum tersimpan dari sesi saat ini?",
                            kind.plural_label()
                        ),
                        "Belum tersimpan di disk — menghapus dari sesi tidak dapat dipulihkan dari Sampah.".to_string(),
                        format!("Hapus {mem_count} Item"),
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
                    preview.push(format!("... +{} lainnya", disk_count - 5));
                }
                let detail = if preview.is_empty() {
                    None
                } else {
                    Some(format!("Item: {}", preview.join(", ")))
                };
                (title, summary, detail, note, confirm_label)
            }
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        let (window, _) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_delete_confirm_modal"),
            title,
            &mut open,
        );
        window.default_width(450.0).show(ctx, |ui| {
            ui.label(RichText::new(&summary).color(crate::theme::COLOR_WARNING));
            if let Some(ref path_line) = detail_path {
                ui.add_space(4.0);
                ui.label(
                    crate::theme::text_mono(path_line, crate::theme::SIZE_MICRO)
                        .color(crate::theme::TEXT_SECONDARY),
                );
            }
            ui.add_space(4.0);
            ui.small(&note);
            if crate::theme::consume_escape_key(ctx) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(crate::theme::warning_button(confirm_label))
                        .clicked()
                    {
                        confirm = true;
                    }
                    if ui.button("Batal").clicked() {
                        cancel = true;
                    }
                });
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
                "Hapus Permanen".to_string(),
                format!(
                    "Hapus permanen '{display_name}' ({}) dari Sampah Proyek? Tindakan ini tidak dapat dibatalkan dan item tidak bisa dipulihkan lagi.",
                    format_bytes(*payload_len)
                ),
                "Hapus Permanen".to_string(),
            ),
            TrashConfirmAction::EmptyTrash {
                item_count,
                total_bytes,
            } => (
                "Kosongkan Sampah Proyek".to_string(),
                format!(
                    "Hapus permanen seluruh {item_count} item ({}) dari Sampah Proyek? Tindakan ini tidak dapat dibatalkan dan semua item tidak bisa dipulihkan lagi.",
                    format_bytes(*total_bytes)
                ),
                "Kosongkan Sampah".to_string(),
            ),
        };

        let mut confirm = false;
        let mut cancel = false;
        let mut open = true;
        let (window, _) = crate::theme::centered_dialog_window(
            ctx,
            egui::Id::unique("havex_trash_confirm_modal"),
            title,
            &mut open,
        );
        window.default_width(450.0).show(ctx, |ui| {
            ui.label(RichText::new(&body).color(crate::theme::COLOR_ERROR));
            if crate::theme::consume_escape_key(ctx) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(crate::theme::danger_button(confirm_label)).clicked() {
                        confirm = true;
                    }
                    if ui.button("Batal").clicked() {
                        cancel = true;
                    }
                });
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

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icons/havex_256.png");

/// Decode the embedded Havex desktop icon PNG into RGBA `IconData` for the native window & taskbar.
fn load_app_icon() -> Option<egui::IconData> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(APP_ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &[r, g, b] in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        _ => return None,
    };
    Some(egui::IconData {
        rgba,
        width: info.width,
        height: info.height,
    })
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
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Havex — 3D Mining Spatial Engine (v0.1)")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([960.0, 600.0])
        .with_drag_and_drop(true);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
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

#[cfg(test)]
mod icon_tests {
    use super::load_app_icon;

    #[test]
    fn embedded_app_icon_decodes_as_256px_rounded_rgba() {
        let Some(icon) = load_app_icon() else {
            panic!("embedded havex_256.png must decode");
        };
        assert_eq!(icon.width, 256);
        assert_eq!(icon.height, 256);
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        // Outer corner is transparent (rounded square), center pixel is opaque.
        assert_eq!(icon.rgba[3], 0);
        let center_alpha = icon.rgba[(128 * 256 + 128) * 4 + 3];
        assert_eq!(center_alpha, 255);
    }
}
