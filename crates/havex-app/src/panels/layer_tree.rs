use crate::state::{AppState, InteractionMode, SurfaceColorChoice};
use havex_domain::BoundarySelection;
use havex_render::ShadingMode;

/// Actions emitted by the Layer Tree panel to be executed by the app shell.
#[derive(Debug, Default)]
pub struct LayerTreeAction {
    pub import_surface: bool,
    pub import_boundary: bool,
    pub fit_bounds: bool,
    pub evict_hidden: bool,
}

/// Render the dockable Layer Tree panel for surfaces, display modes, contours, overdig, and cropping.
pub fn show_layer_tree(ui: &mut egui::Ui, state: &mut AppState) -> LayerTreeAction {
    let mut action = LayerTreeAction::default();

    ui.horizontal_wrapped(|ui| {
        if ui.button("Import Surface").clicked() {
            action.import_surface = true;
        }
        if ui.button("Import Boundary").clicked() {
            action.import_boundary = true;
        }
    });
    let has_data = !state.surfaces.is_empty() || !state.boundaries.is_empty();
    ui.horizontal_wrapped(|ui| {
        if ui.button("Fit Bounds").clicked() {
            action.fit_bounds = true;
        }
        if ui.button("Evict Hidden VRAM").clicked() {
            action.evict_hidden = true;
        }
        if ui
            .add_enabled(has_data, egui::Button::new("Unload All"))
            .on_hover_text("Unload all imported surfaces and boundaries")
            .clicked()
        {
            state.unload_all();
        }
    });

    let total_vram_mb = state.total_resident_vram_bytes() as f64 / (1024.0 * 1024.0);
    ui.small(format!(
        "Surfaces: {} | Boundaries: {} | Resident VRAM: {:.2} MB",
        state.surfaces.len(),
        state.boundaries.len(),
        total_vram_mb
    ));
    ui.separator();

    let surface_options: Vec<(String, String)> = state
        .surfaces
        .iter()
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect();
    let boundary_options: Vec<(String, String, usize)> = state
        .boundaries
        .iter()
        .map(|b| (b.id.clone(), b.name.clone(), b.features.len()))
        .collect();

    let mut dirty_surface_ids: Vec<String> = Vec::new();
    let mut edge_trim_updates: Vec<(String, bool, f64, bool, bool)> = Vec::new();
    let mut crop_updates: Vec<(String, bool, Option<String>, BoundarySelection)> = Vec::new();
    let mut dirty_boundary_ids: Vec<String> = Vec::new();
    let mut unload_surface_ids: Vec<String> = Vec::new();
    let mut unload_boundary_ids: Vec<String> = Vec::new();
    let mut pick_boundary_target: Option<String> = None;
    let mut extract_own_polygons_target: Option<String> = None;
    let mut commit_pick = false;
    let mut cancel_pick = false;

    let active_pick_state: Option<(String, usize)> = match &state.interaction_mode {
        InteractionMode::PickBoundary {
            target_surface_id,
            selected_feature_ids,
            ..
        } => Some((target_surface_id.clone(), selected_feature_ids.len())),
        _ => None,
    };

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.heading("Surfaces");
        if state.surfaces.is_empty() {
            ui.weak("No TIN surfaces loaded.");
        }

        for surf in &mut state.surfaces {
            let mut changed = false;
            let mut edge_trim_changed = false;
            let mut crop_changed = false;
            let tri_count = surf.active_tin().triangles.len();
            let base_tris = surf.base_tin.triangles.len();
            let area_m2 = surf.active_area_2d_m2;
            let (is_resident, vram_bytes) = state
                .mesh_manager
                .get(&surf.id)
                .map_or((false, 0), |e| (e.is_uploaded(), e.resident_vram_bytes()));

            let surf_id = surf.id.clone();
            ui.push_id(&surf_id, |ui| {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut surf.visible, "").changed() {
                            changed = true;
                        }
                        ui.strong(&surf.name);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("Unload")
                                .on_hover_text("Unload this surface from workspace & VRAM")
                                .clicked()
                            {
                                unload_surface_ids.push(surf_id.clone());
                            }
                            let badge = if is_resident {
                                format!("GPU {:.1} MB", vram_bytes as f64 / (1024.0 * 1024.0))
                            } else {
                                "CPU".to_string()
                            };
                            ui.small(badge);
                        });
                    });

                    ui.small(if tri_count != base_tris {
                        format!("Triangles: {tri_count} / {base_tris} | Area: {area_m2:.1} m²")
                    } else {
                        format!("Triangles: {tri_count} | Area: {area_m2:.1} m²")
                    });

                    egui::CollapsingHeader::new("Display & Style")
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if ui.checkbox(&mut surf.show_mesh, "Mesh").changed() {
                                    changed = true;
                                }
                                if ui.checkbox(&mut surf.show_wireframe, "Wireframe").changed() {
                                    changed = true;
                                }
                                if ui
                                    .checkbox(&mut surf.show_breaklines, "Breaklines")
                                    .changed()
                                {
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

                            if surf.show_contours {
                                ui.horizontal(|ui| {
                                    ui.label("Contour (m):");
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
                                        .checkbox(&mut surf.max_edge_boundary_only, "Boundary peel")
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

                            let can_extract_own = surf.source_path.is_some();
                            if !boundary_options.is_empty() || can_extract_own {
                                ui.separator();
                                ui.horizontal_wrapped(|ui| {
                                    if !boundary_options.is_empty()
                                        && ui
                                            .checkbox(&mut surf.crop_enabled, "Crop to Boundary")
                                            .changed()
                                    {
                                        if surf.crop_enabled
                                            && surf.crop_boundary_layer_id.is_none()
                                        {
                                            if let Some((first_bid, _, _)) =
                                                boundary_options.first()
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

                                if surf.crop_enabled && !boundary_options.is_empty() {
                                    let bnd_label = surf
                                        .crop_boundary_layer_id
                                        .as_deref()
                                        .and_then(|bid| {
                                            boundary_options
                                                .iter()
                                                .find(|(id, _, _)| id == bid)
                                                .map(|(_, n, _)| n.as_str())
                                        })
                                        .unwrap_or("(Select Boundary)");
                                    ui.horizontal_wrapped(|ui| {
                                        egui::ComboBox::from_id_salt("crop_bnd")
                                            .selected_text(bnd_label)
                                            .show_ui(ui, |ui| {
                                                for (bid, bname, count) in &boundary_options {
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
                                            .on_hover_text("Crop using all polygons in this boundary layer")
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
                                                    .on_hover_text("Apply crop to selected polygons (Enter)")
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
            });

            if edge_trim_changed {
                edge_trim_updates.push((
                    surf.id.clone(),
                    surf.max_edge_enabled,
                    surf.max_edge_length_m,
                    surf.max_edge_preserve_breaklines,
                    surf.max_edge_boundary_only,
                ));
            } else if crop_changed {
                crop_updates.push((
                    surf.id.clone(),
                    surf.crop_enabled,
                    surf.crop_boundary_layer_id.clone(),
                    surf.crop_selection.clone(),
                ));
            } else if changed {
                dirty_surface_ids.push(surf.id.clone());
            }
        }

        if !state.boundaries.is_empty() {
            ui.add_space(6.0);
            ui.heading("Boundaries");
            for bnd in &mut state.boundaries {
                let bnd_id = bnd.id.clone();
                ui.push_id(&bnd_id, |ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut bnd.visible, &bnd.name).changed() {
                            dirty_boundary_ids.push(bnd_id.clone());
                        }
                        ui.small(format!("({} poly)", bnd.features.len()));
                        if !bnd.texts.is_empty() {
                            ui.checkbox(&mut bnd.show_texts, format!("Text ({})", bnd.texts.len()));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("Unload")
                                .on_hover_text("Unload this boundary layer")
                                .clicked()
                            {
                                unload_boundary_ids.push(bnd_id.clone());
                            }
                        });
                    });
                });
            }
        }
    });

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

    for id in dirty_boundary_ids {
        if let Err(err) = state.sync_boundary_layer(&id) {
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

    action
}
