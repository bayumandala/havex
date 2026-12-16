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
    ui.horizontal_wrapped(|ui| {
        if ui.button("Fit Bounds").clicked() {
            action.fit_bounds = true;
        }
        if ui.button("Evict Hidden VRAM").clicked() {
            action.evict_hidden = true;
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
    let mut crop_updates: Vec<(String, bool, Option<String>, BoundarySelection)> = Vec::new();
    let mut dirty_boundary_ids: Vec<String> = Vec::new();
    let mut pick_boundary_target: Option<String> = None;

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.heading("Surfaces");
        if state.surfaces.is_empty() {
            ui.weak("No TIN surfaces loaded.");
        }

        for surf in &mut state.surfaces {
            let mut changed = false;
            let mut crop_changed = false;
            let tri_count = surf.active_tin().triangles.len();
            let base_tris = surf.base_tin.triangles.len();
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
                            let badge = if is_resident {
                                format!("GPU {:.1} MB", vram_bytes as f64 / (1024.0 * 1024.0))
                            } else {
                                "CPU".to_string()
                            };
                            ui.small(badge);
                        });
                    });

                    ui.small(if surf.crop_enabled && surf.cropped_tin.is_some() {
                        format!("Triangles: {tri_count} (cropped from {base_tris})")
                    } else {
                        format!("Triangles: {tri_count}")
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

                            if !boundary_options.is_empty() {
                                ui.separator();
                                ui.horizontal(|ui| {
                                    if ui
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
                                });

                                if surf.crop_enabled {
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
                                    ui.horizontal(|ui| {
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
                                        if ui.button("Pick").clicked() {
                                            pick_boundary_target = Some(surf.id.clone());
                                        }
                                        if ui.button("All").clicked() {
                                            if let Some(ref bid) = surf.crop_boundary_layer_id {
                                                surf.crop_selection =
                                                    BoundarySelection::AllInLayer {
                                                        layer_id: bid.clone(),
                                                    };
                                                crop_changed = true;
                                            }
                                        }
                                    });
                                }
                            }
                        });
                });
            });

            if crop_changed {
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
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut bnd.visible, &bnd.name).changed() {
                        dirty_boundary_ids.push(bnd.id.clone());
                    }
                    ui.small(format!("({} poly)", bnd.features.len()));
                });
            }
        }
    });

    if let Some(target_id) = pick_boundary_target {
        state.interaction_mode = InteractionMode::PickBoundary {
            target_surface_id: target_id,
        };
        state.status_message = "Click inside a boundary polygon in the 3D viewport to crop.".into();
    }

    for id in dirty_surface_ids {
        if let Err(err) = state.sync_surface_layer(&id) {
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

    action
}
