use crate::state::{AppState, InteractionMode, SelectedTreeItem, SurfaceColorChoice};
use egui::{Color32, RichText, Sense, Vec2 as EguiVec2};
use havex_domain::BoundarySelection;
use havex_render::ShadingMode;

/// Actions emitted by the Layer Tree panel to be executed by the app shell.
#[derive(Debug, Default)]
pub struct LayerTreeAction {
    pub evict_hidden: bool,
    pub zoom_to_polygon: Option<(String, u32)>,
}

fn format_compact_count(n: usize) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn color32_from_rgba_f32(rgba: [f32; 4]) -> Color32 {
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(
        to_u8(rgba[0]),
        to_u8(rgba[1]),
        to_u8(rgba[2]),
        to_u8(rgba[3]),
    )
}

fn paint_color_swatch(ui: &mut egui::Ui, rgba: [f32; 4]) {
    let (rect, _) = ui.allocate_exact_size(EguiVec2::new(10.0, 10.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 2.0, color32_from_rgba_f32(rgba));
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(0.5, Color32::from_gray(120)),
        egui::StrokeKind::Inside,
    );
}

/// Render the dockable Layer Tree panel:
/// - Upper pane: compact 2-group tree (`CAD Layers` grouped by file -> sub-layers, and `Surfaces`).
/// - Lower pane: contextual Properties inspector for the currently selected item.
pub fn show_layer_tree(ui: &mut egui::Ui, state: &mut AppState) -> LayerTreeAction {
    let mut action = LayerTreeAction::default();

    // Collect CAD file groups in deterministic insertion order.
    let mut file_groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (idx, bnd) in state.boundaries.iter().enumerate() {
        let gname = bnd.resolved_file_group();
        if let Some((_, indices)) = file_groups.iter_mut().find(|(g, _)| g == &gname) {
            indices.push(idx);
        } else {
            file_groups.push((gname, vec![idx]));
        }
    }

    // Compact header bar (no duplicate Import/Fit buttons — those live in the Top Bar).
    let has_data = !state.surfaces.is_empty() || !state.boundaries.is_empty();
    let total_vram_mb = state.total_resident_vram_bytes() as f64 / (1024.0 * 1024.0);
    ui.horizontal(|ui| {
        ui.small(format!(
            "CAD: {} ({}) | Surf: {} | VRAM: {:.1} MB",
            file_groups.len(),
            state.boundaries.len(),
            state.surfaces.len(),
            total_vram_mb
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(has_data, egui::Button::new("Unload").small())
                .on_hover_text("Unload all CAD layers and surfaces")
                .clicked()
            {
                state.unload_all();
            }
            if ui
                .add_enabled(
                    !state.surfaces.is_empty(),
                    egui::Button::new("Free VRAM").small(),
                )
                .on_hover_text("Evict hidden surface meshes from GPU VRAM")
                .clicked()
            {
                action.evict_hidden = true;
            }
        });
    });
    ui.separator();

    // Pending mutations collected during UI pass and executed cleanly after borrows end.
    let mut dirty_surface_ids: Vec<String> = Vec::new();
    let mut edge_trim_updates: Vec<(String, bool, f64, bool, bool)> = Vec::new();
    let mut crop_updates: Vec<(String, bool, Option<String>, BoundarySelection)> = Vec::new();
    let mut dirty_boundary_vis_ids: Vec<String> = Vec::new();
    let mut dirty_boundary_color_ids: Vec<String> = Vec::new();
    let mut unload_surface_ids: Vec<String> = Vec::new();
    let mut unload_boundary_ids: Vec<String> = Vec::new();
    let mut unload_file_groups: Vec<String> = Vec::new();
    let mut build_surface_cad_id: Option<String> = None;
    let mut pick_boundary_target: Option<String> = None;
    let mut extract_own_polygons_target: Option<String> = None;
    let mut commit_pick = false;
    let mut cancel_pick = false;

    let available_h = ui.available_height();
    let tree_max_h = (available_h * 0.52).clamp(140.0, 420.0);

    // -------------------------------------------------------------------------
    // Upper Pane: Compact 2-Group Layer Tree
    // -------------------------------------------------------------------------
    egui::ScrollArea::vertical()
        .id_salt("layer_tree_scroll")
        .max_height(tree_max_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Group 1: CAD Layers (File -> Sub-layers)
            egui::CollapsingHeader::new(
                RichText::new(format!("CAD Layers ({})", state.boundaries.len())).strong(),
            )
            .id_salt("group_cad_layers")
            .default_open(true)
            .show(ui, |ui| {
                if file_groups.is_empty() {
                    ui.weak("No CAD data loaded. Click Import... in the top bar.");
                }

                for (group_name, member_indices) in &file_groups {
                    let any_visible = member_indices
                        .iter()
                        .any(|&i| state.boundaries.get(i).is_some_and(|b| b.visible));
                    let mut group_vis = any_visible;
                    let group_selected = matches!(
                        &state.selected_tree_item,
                        Some(SelectedTreeItem::CadFile(g)) if g == group_name
                    );

                    ui.push_id(group_name, |ui| {
                        let header_id = ui.make_persistent_id(("cad_file_node", group_name));
                        let mut cstate = egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            header_id,
                            true,
                        );

                        let header_resp = ui.horizontal(|ui| {
                            let toggle_lbl = if cstate.is_open() { "▾" } else { "▸" };
                            if ui.small_button(toggle_lbl).clicked() {
                                cstate.toggle(ui);
                            }
                            if ui.checkbox(&mut group_vis, "").changed() {
                                for &i in member_indices {
                                    if let Some(bnd) = state.boundaries.get_mut(i) {
                                        if bnd.visible != group_vis {
                                            bnd.visible = group_vis;
                                            dirty_boundary_vis_ids.push(bnd.id.clone());
                                        }
                                    }
                                }
                            }
                            if ui
                                .selectable_label(group_selected, RichText::new(group_name).strong())
                                .clicked()
                            {
                                state.selected_tree_item =
                                    Some(SelectedTreeItem::CadFile(group_name.clone()));
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Unload all layers from this file")
                                        .clicked()
                                    {
                                        unload_file_groups.push(group_name.clone());
                                    }
                                    ui.weak(format!("{}L", member_indices.len()));
                                },
                            );
                        });

                        cstate.show_body_indented(&header_resp.response, ui, |ui| {
                            for &idx in member_indices {
                                let Some(bnd) = state.boundaries.get_mut(idx) else {
                                    continue;
                                };
                                let bnd_id = bnd.id.clone();
                                let is_sel = matches!(
                                    &state.selected_tree_item,
                                    Some(SelectedTreeItem::CadLayer(id)) if id == &bnd_id
                                );
                                let can_build = bnd.can_build_surface();
                                let has_surface = bnd.built_surface_id.is_some();
                                let badge = bnd.entity_summary_badge();

                                ui.push_id(&bnd_id, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut bnd.visible, "").changed() {
                                            dirty_boundary_vis_ids.push(bnd_id.clone());
                                        }
                                        paint_color_swatch(ui, bnd.color);
                                        if ui.selectable_label(is_sel, &bnd.name).clicked() {
                                            state.selected_tree_item =
                                                Some(SelectedTreeItem::CadLayer(bnd_id.clone()));
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button("×")
                                                    .on_hover_text("Unload this CAD layer")
                                                    .clicked()
                                                {
                                                    unload_boundary_ids.push(bnd_id.clone());
                                                }
                                                if can_build {
                                                    let btn_lbl = if has_surface { "TIN" } else { "+TIN" };
                                                    if ui
                                                        .small_button(btn_lbl)
                                                        .on_hover_text(
                                                            "Build a TIN surface from this CAD layer",
                                                        )
                                                        .clicked()
                                                    {
                                                        build_surface_cad_id = Some(bnd_id.clone());
                                                    }
                                                }
                                                ui.weak(badge);
                                            },
                                        );
                                    });
                                });
                            }
                        });
                    });
                }
            });

            ui.add_space(4.0);

            // Group 2: Surfaces (processed TIN meshes)
            egui::CollapsingHeader::new(
                RichText::new(format!("Surfaces ({})", state.surfaces.len())).strong(),
            )
            .id_salt("group_surfaces")
            .default_open(true)
            .show(ui, |ui| {
                if state.surfaces.is_empty() {
                    ui.weak("No surfaces yet. Click +TIN on a CAD layer.");
                }

                for surf in &mut state.surfaces {
                    let surf_id = surf.id.clone();
                    let is_sel = matches!(
                        &state.selected_tree_item,
                        Some(SelectedTreeItem::Surface(id)) if id == &surf_id
                    );
                    let tri_count = surf.active_tin().triangles.len();
                    let swatch_color = match surf.color_choice {
                        SurfaceColorChoice::Solid => surf.solid_color,
                        SurfaceColorChoice::Hypsometric => [0.35, 0.72, 0.65, 1.0],
                        SurfaceColorChoice::OverdigDeviation => [0.85, 0.42, 0.35, 1.0],
                    };

                    ui.push_id(&surf_id, |ui| {
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut surf.visible, "").changed() {
                                dirty_surface_ids.push(surf_id.clone());
                            }
                            paint_color_swatch(ui, swatch_color);
                            if ui.selectable_label(is_sel, &surf.name).clicked() {
                                state.selected_tree_item =
                                    Some(SelectedTreeItem::Surface(surf_id.clone()));
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Unload this surface")
                                        .clicked()
                                    {
                                        unload_surface_ids.push(surf_id.clone());
                                    }
                                    ui.weak(format!("{} tri", format_compact_count(tri_count)));
                                },
                            );
                        });
                    });
                }
            });
        });

    ui.separator();

    // -------------------------------------------------------------------------
    // Lower Pane: Contextual Properties Inspector
    // -------------------------------------------------------------------------
    let surface_options: Vec<(String, String)> = state
        .surfaces
        .iter()
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();
    // Only CAD layers containing closed polygons can be used for Crop to Polygon.
    let polygon_layer_options: Vec<(String, String, usize)> = state
        .boundaries
        .iter()
        .filter(|b| !b.features.is_empty())
        .map(|b| (b.id.clone(), b.name.clone(), b.features.len()))
        .collect();
    let active_pick_state: Option<(String, usize)> = match &state.interaction_mode {
        InteractionMode::PickBoundary {
            target_surface_id,
            selected_feature_ids,
            ..
        } => Some((target_surface_id.clone(), selected_feature_ids.len())),
        _ => None,
    };

    let selected = state.selected_tree_item.clone();
    egui::ScrollArea::vertical()
        .id_salt("layer_properties_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match selected {
            None => {
                ui.weak("Select a CAD layer or Surface above to inspect its properties.");
            }
            Some(SelectedTreeItem::CadFile(ref group_name)) => {
                let members: Vec<usize> = state
                    .boundaries
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.resolved_file_group() == *group_name)
                    .map(|(i, _)| i)
                    .collect();
                if members.is_empty() {
                    ui.weak("Selected file group is no longer loaded.");
                } else {
                    let poly_total: usize = members
                        .iter()
                        .map(|&i| state.boundaries[i].features.len())
                        .sum();
                    let text_total: usize = members
                        .iter()
                        .map(|&i| state.boundaries[i].texts.len())
                        .sum();
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.strong(group_name);
                            ui.weak("(CAD File)");
                        });
                        ui.small(format!(
                            "Layers: {} | Closed polygons: {} | Texts: {}",
                            members.len(),
                            poly_total,
                            text_total
                        ));
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("Show All").clicked() {
                                for &i in &members {
                                    if let Some(bnd) = state.boundaries.get_mut(i) {
                                        if !bnd.visible {
                                            bnd.visible = true;
                                            dirty_boundary_vis_ids.push(bnd.id.clone());
                                        }
                                    }
                                }
                            }
                            if ui.small_button("Hide All").clicked() {
                                for &i in &members {
                                    if let Some(bnd) = state.boundaries.get_mut(i) {
                                        if bnd.visible {
                                            bnd.visible = false;
                                            dirty_boundary_vis_ids.push(bnd.id.clone());
                                        }
                                    }
                                }
                            }
                            if ui.small_button("Unload File").clicked() {
                                unload_file_groups.push(group_name.clone());
                            }
                        });
                    });
                }
            }
            Some(SelectedTreeItem::CadLayer(ref cad_id)) => {
                if let Some(bnd) = state.boundaries.iter_mut().find(|b| b.id == *cad_id) {
                    let can_build = bnd.can_build_surface();
                    let (str_cnt, face_cnt, pt_cnt) = bnd.raw_data.as_ref().map_or((0, 0, 0), |r| {
                        (
                            r.strings.polylines.len(),
                            r.mesh.triangles.len(),
                            r.points.len(),
                        )
                    });
                    let poly_cnt = bnd.features.len();

                    ui.push_id(("props_cad", cad_id), |ui| {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.strong(&bnd.name);
                                ui.weak("(CAD Layer)");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Unload").clicked() {
                                            unload_boundary_ids.push(cad_id.clone());
                                        }
                                    },
                                );
                            });

                            ui.small(format!(
                                "Strings: {str_cnt} | 3DFACE: {face_cnt} | Points: {pt_cnt} | Polygons: {poly_cnt}"
                            ));

                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add_enabled(can_build, egui::Button::new("Build Surface (TIN)"))
                                    .on_hover_text(
                                        "Generate a TIN surface in Surfaces group from this CAD layer (uses 3DFACE directly or builds 2.5D CDT)",
                                    )
                                    .clicked()
                                {
                                    build_surface_cad_id = Some(cad_id.clone());
                                }
                                ui.label("Color:");
                                if ui
                                    .color_edit_button_rgba_unmultiplied(&mut bnd.color)
                                    .changed()
                                {
                                    dirty_boundary_color_ids.push(cad_id.clone());
                                }
                                if !bnd.texts.is_empty() {
                                    ui.checkbox(
                                        &mut bnd.show_texts,
                                        format!("Text ({})", bnd.texts.len()),
                                    );
                                }
                            });

                            if !bnd.features.is_empty() {
                                ui.separator();
                                ui.small(format!(
                                    "Closed Polygons ({poly_cnt}) — pickable in 3D for Crop & Volume:"
                                ));
                                egui::ScrollArea::vertical()
                                    .id_salt(("cad_poly_list", cad_id))
                                    .max_height(130.0)
                                    .show(ui, |ui| {
                                        for feat in &bnd.features {
                                            ui.horizontal(|ui| {
                                                ui.small(format!(
                                                    "#{} {} ({:.0} m²)",
                                                    feat.id, feat.label, feat.area_2d
                                                ));
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if ui
                                                            .small_button("Zoom")
                                                            .on_hover_text(
                                                                "Zoom camera to this polygon",
                                                            )
                                                            .clicked()
                                                        {
                                                            action.zoom_to_polygon =
                                                                Some((cad_id.clone(), feat.id));
                                                        }
                                                    },
                                                );
                                            });
                                        }
                                    });
                            }
                        });
                    });
                } else {
                    ui.weak("Selected CAD layer is no longer loaded.");
                }
            }
            Some(SelectedTreeItem::Surface(ref surf_id)) => {
                let (is_resident, vram_bytes) = state
                    .mesh_manager
                    .get(surf_id)
                    .map_or((false, 0), |e| (e.is_uploaded(), e.resident_vram_bytes()));

                if let Some(surf) = state.surfaces.iter_mut().find(|s| s.id == *surf_id) {
                    let mut changed = false;
                    let mut edge_trim_changed = false;
                    let mut crop_changed = false;
                    let tri_count = surf.active_tin().triangles.len();
                    let base_tris = surf.base_tin.triangles.len();
                    let area_m2 = surf.active_area_2d_m2;

                    ui.push_id(("props_surf", surf_id), |ui| {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.strong(&surf.name);
                                ui.weak("(Surface)");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Unload").clicked() {
                                            unload_surface_ids.push(surf_id.clone());
                                        }
                                        let badge = if is_resident {
                                            format!(
                                                "GPU {:.1} MB",
                                                vram_bytes as f64 / (1024.0 * 1024.0)
                                            )
                                        } else {
                                            "CPU".to_string()
                                        };
                                        ui.small(badge);
                                    },
                                );
                            });

                            ui.small(if tri_count != base_tris {
                                format!(
                                    "Triangles: {tri_count} / {base_tris} | Area: {area_m2:.1} m²"
                                )
                            } else {
                                format!("Triangles: {tri_count} | Area: {area_m2:.1} m²")
                            });

                            ui.separator();

                            // Display checkboxes: Mesh and Contours only (Wireframe & Breaklines removed).
                            ui.horizontal_wrapped(|ui| {
                                if ui.checkbox(&mut surf.show_mesh, "Mesh").changed() {
                                    changed = true;
                                }
                                if ui.checkbox(&mut surf.show_contours, "Contours").changed() {
                                    changed = true;
                                }
                                if !surf.texts.is_empty() {
                                    ui.checkbox(
                                        &mut surf.show_texts,
                                        format!("Text ({})", surf.texts.len()),
                                    );
                                }
                            });

                            if surf.show_contours {
                                ui.horizontal(|ui| {
                                    ui.label("Interval (m):");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.contour_interval)
                                                .speed(0.5)
                                                .range(0.1..=500.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.label("Major:");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.contour_major_interval)
                                                .speed(1.0)
                                                .range(0.5..=2000.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                });
                            }

                            ui.horizontal(|ui| {
                                ui.label("Shading:");
                                if ui
                                    .selectable_value(
                                        &mut surf.shading_mode,
                                        ShadingMode::Flat,
                                        "Flat",
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut surf.shading_mode,
                                        ShadingMode::Smooth,
                                        "Smooth",
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label("Color:");
                                egui::ComboBox::from_id_salt("color_mode")
                                    .selected_text(match surf.color_choice {
                                        SurfaceColorChoice::Solid => "Solid",
                                        SurfaceColorChoice::Hypsometric => "Hypsometric",
                                        SurfaceColorChoice::OverdigDeviation => "Overdig/Underdig",
                                    })
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_value(
                                                &mut surf.color_choice,
                                                SurfaceColorChoice::Solid,
                                                "Solid",
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                        if ui
                                            .selectable_value(
                                                &mut surf.color_choice,
                                                SurfaceColorChoice::Hypsometric,
                                                "Hypsometric",
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                        if ui
                                            .selectable_value(
                                                &mut surf.color_choice,
                                                SurfaceColorChoice::OverdigDeviation,
                                                "Overdig/Underdig",
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                    });

                                if surf.color_choice == SurfaceColorChoice::Solid
                                    && ui
                                        .color_edit_button_rgba_unmultiplied(&mut surf.solid_color)
                                        .changed()
                                {
                                    changed = true;
                                }
                            });

                            if surf.color_choice == SurfaceColorChoice::Hypsometric {
                                let aabb = surf.active_tin().aabb;
                                ui.small(format!(
                                    "Elevation Z: {:.2} m .. {:.2} m",
                                    aabb.min.z, aabb.max.z
                                ));
                            }

                            if surf.color_choice == SurfaceColorChoice::OverdigDeviation {
                                let selected_design_label = surf
                                    .overdig_design_layer_id
                                    .as_deref()
                                    .and_then(|id| {
                                        surface_options
                                            .iter()
                                            .find(|(oid, _)| oid == id)
                                            .map(|(_, n)| n.as_str())
                                    })
                                    .unwrap_or("(Select Design Surface)");

                                ui.horizontal(|ui| {
                                    ui.label("Design:");
                                    egui::ComboBox::from_id_salt("overdig_design")
                                        .selected_text(selected_design_label)
                                        .show_ui(ui, |ui| {
                                            for (oid, oname) in &surface_options {
                                                if oid == &surf.id {
                                                    continue;
                                                }
                                                if ui
                                                    .selectable_value(
                                                        &mut surf.overdig_design_layer_id,
                                                        Some(oid.clone()),
                                                        oname,
                                                    )
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                            }
                                        });
                                });

                                ui.horizontal(|ui| {
                                    ui.label("Tol ±τ (m):");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.overdig_tolerance_m)
                                                .speed(0.01)
                                                .range(0.0..=50.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.label("Max:");
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut surf.overdig_max_abs_dev_m)
                                                .speed(0.1)
                                                .range(0.1..=200.0),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                });
                            }

                            // Edge trimming
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .checkbox(&mut surf.max_edge_enabled, "Trim Long Edges")
                                    .on_hover_text(
                                        "Remove long bridge triangles (equivalent to Minescape Max Side Length)",
                                    )
                                    .changed()
                                {
                                    edge_trim_changed = true;
                                }
                                if surf.max_edge_enabled {
                                    ui.label("Max (m):");
                                    let dv = ui.add(
                                        egui::DragValue::new(&mut surf.max_edge_length_m)
                                            .speed(1.0)
                                            .range(0.5..=5000.0),
                                    );
                                    if dv.drag_stopped() || dv.lost_focus() {
                                        edge_trim_changed = true;
                                    }
                                    if ui.small_button("Apply").clicked() {
                                        edge_trim_changed = true;
                                    }
                                }
                            });
                            if surf.max_edge_enabled {
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .checkbox(
                                            &mut surf.max_edge_boundary_only,
                                            "Boundary peel",
                                        )
                                        .on_hover_text(
                                            "Peel only exterior bridge triangles without punching interior holes",
                                        )
                                        .changed()
                                    {
                                        edge_trim_changed = true;
                                    }
                                    if ui
                                        .checkbox(
                                            &mut surf.max_edge_preserve_breaklines,
                                            "Keep breaklines",
                                        )
                                        .on_hover_text(
                                            "Do not trim edges belonging to breakline strings",
                                        )
                                        .changed()
                                    {
                                        edge_trim_changed = true;
                                    }
                                });
                            }

                            // Non-destructive Crop to Polygon (using closed polygons from CAD Layers)
                            let can_extract_own = surf.source_path.is_some();
                            if !polygon_layer_options.is_empty() || can_extract_own {
                                ui.separator();
                                ui.horizontal_wrapped(|ui| {
                                    if !polygon_layer_options.is_empty()
                                        && ui
                                            .checkbox(&mut surf.crop_enabled, "Crop to Polygon")
                                            .changed()
                                    {
                                        if surf.crop_enabled
                                            && surf.crop_boundary_layer_id.is_none()
                                        {
                                            if let Some((first_bid, _, _)) =
                                                polygon_layer_options.first()
                                            {
                                                surf.crop_boundary_layer_id =
                                                    Some(first_bid.clone());
                                                surf.crop_selection =
                                                    BoundarySelection::AllInLayer {
                                                        layer_id: first_bid.clone(),
                                                    };
                                            }
                                        }
                                        crop_changed = true;
                                    }
                                    if can_extract_own
                                        && ui
                                            .small_button("Crop from Own Polygons")
                                            .on_hover_text(
                                                "Extract closed polygons embedded in this surface's source file, then choose All or Pick specific polygons",
                                            )
                                            .clicked()
                                    {
                                        extract_own_polygons_target = Some(surf.id.clone());
                                    }
                                });

                                if surf.crop_enabled && !polygon_layer_options.is_empty() {
                                    let bnd_label = surf
                                        .crop_boundary_layer_id
                                        .as_deref()
                                        .and_then(|bid| {
                                            polygon_layer_options
                                                .iter()
                                                .find(|(id, _, _)| id == bid)
                                                .map(|(_, n, _)| n.as_str())
                                        })
                                        .unwrap_or("(Select CAD Polygon Layer)");
                                    ui.horizontal_wrapped(|ui| {
                                        egui::ComboBox::from_id_salt("crop_bnd")
                                            .selected_text(bnd_label)
                                            .show_ui(ui, |ui| {
                                                for (bid, bname, count) in &polygon_layer_options {
                                                    if ui
                                                        .selectable_value(
                                                            &mut surf.crop_boundary_layer_id,
                                                            Some(bid.clone()),
                                                            format!("{bname} ({count})"),
                                                        )
                                                        .changed()
                                                    {
                                                        surf.crop_selection =
                                                            BoundarySelection::AllInLayer {
                                                                layer_id: bid.clone(),
                                                            };
                                                        crop_changed = true;
                                                    }
                                                }
                                            });
                                        let is_picking_this = active_pick_state
                                            .as_ref()
                                            .is_some_and(|(sid, _)| sid == &surf.id);
                                        if ui
                                            .button("All")
                                            .on_hover_text(
                                                "Crop using all polygons in this CAD layer",
                                            )
                                            .clicked()
                                        {
                                            if let Some(ref bid) = surf.crop_boundary_layer_id {
                                                surf.crop_selection =
                                                    BoundarySelection::AllInLayer {
                                                        layer_id: bid.clone(),
                                                    };
                                                crop_changed = true;
                                            }
                                        }
                                        if ui
                                            .selectable_label(is_picking_this, "Pick")
                                            .on_hover_text(
                                                "Click 1 or more polygons in 3D viewport to toggle, then press Enter to apply",
                                            )
                                            .clicked()
                                        {
                                            pick_boundary_target = Some(surf.id.clone());
                                        }
                                        if let Some((sid, sel_count)) = &active_pick_state {
                                            if sid == &surf.id {
                                                if ui
                                                    .add_enabled(
                                                        *sel_count > 0,
                                                        egui::Button::new(format!(
                                                            "Apply ({sel_count})"
                                                        )),
                                                    )
                                                    .on_hover_text(
                                                        "Apply crop to selected polygons (Enter)",
                                                    )
                                                    .clicked()
                                                {
                                                    commit_pick = true;
                                                }
                                                if ui
                                                    .small_button("Cancel")
                                                    .on_hover_text("Cancel polygon picking (Esc)")
                                                    .clicked()
                                                {
                                                    cancel_pick = true;
                                                }
                                            }
                                        }
                                    });
                                    let sel_summary = match &surf.crop_selection {
                                        BoundarySelection::AllInLayer { .. } => {
                                            "Selection: All polygons".to_string()
                                        }
                                        BoundarySelection::SelectedFeatures {
                                            feature_ids, ..
                                        } => format!(
                                            "Selection: {} polygon(s) ({})",
                                            feature_ids.len(),
                                            feature_ids
                                                .iter()
                                                .take(6)
                                                .map(|id| format!("#{id}"))
                                                .collect::<Vec<_>>()
                                                .join(", ")
                                        ),
                                        BoundarySelection::None => "Selection: None".to_string(),
                                    };
                                    ui.small(sel_summary);
                                }
                            }
                        });
                    });

                    if edge_trim_changed {
                        edge_trim_updates.push((
                            surf_id.clone(),
                            surf.max_edge_enabled,
                            surf.max_edge_length_m,
                            surf.max_edge_preserve_breaklines,
                            surf.max_edge_boundary_only,
                        ));
                    } else if crop_changed {
                        crop_updates.push((
                            surf_id.clone(),
                            surf.crop_enabled,
                            surf.crop_boundary_layer_id.clone(),
                            surf.crop_selection.clone(),
                        ));
                    } else if changed {
                        dirty_surface_ids.push(surf_id.clone());
                    }
                } else {
                    ui.weak("Selected surface is no longer loaded.");
                }
            }
        });

    // Execute deferred state mutations cleanly.
    if let Some(cad_id) = build_surface_cad_id {
        if let Err(err) = state.build_surface_from_cad_layer(&cad_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(target_id) = extract_own_polygons_target {
        if let Err(err) = state.extract_own_polygons_for_surface(&target_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if let Some(target_id) = pick_boundary_target {
        if let Err(err) = state.begin_pick_boundary_for_surface(&target_id) {
            state.last_error = Some(err.to_string());
        }
    }

    if commit_pick {
        if let Err(err) = state.commit_pick_boundary() {
            state.last_error = Some(err.to_string());
        }
    }

    if cancel_pick {
        state.cancel_pick_boundary();
    }

    for id in dirty_surface_ids {
        if let Err(err) = state.sync_surface_layer(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for (surf_id, enabled, max_len, preserve_bl, boundary_only) in edge_trim_updates {
        if let Err(err) =
            state.apply_surface_edge_filter(&surf_id, enabled, max_len, preserve_bl, boundary_only)
        {
            state.last_error = Some(err.to_string());
        }
    }

    for (surf_id, enabled, bnd_id, sel) in crop_updates {
        if let Err(err) = state.apply_surface_crop(&surf_id, enabled, bnd_id, sel) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in dirty_boundary_vis_ids {
        if let Err(err) = state.sync_boundary_layer(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in dirty_boundary_color_ids {
        if let Err(err) = state.sync_boundary_layer_color(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in unload_surface_ids {
        if let Err(err) = state.unload_surface(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for id in unload_boundary_ids {
        if let Err(err) = state.unload_boundary(&id) {
            state.last_error = Some(err.to_string());
        }
    }

    for group_name in unload_file_groups {
        state.unload_cad_file_group(&group_name);
    }

    action
}
