//! Project I/O, lifecycle, external link management, DGN conflict resolution, and workspace operations for AppState.

use super::*;

impl AppState {
    /// Build a complete `.havex/` `ProjectBundle` from the current `AppState` (layers,
    /// `project_origin`, audit recipes, SR/Overdig/Section configs, and `last_import_report`).
    pub fn build_project_bundle(&self, project_name: Option<&str>) -> ProjectBundle {
        let name = project_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.project_name);

        let mut project = Project::new(name, self.project_crs.clone());
        project.mode = self.project_mode;
        project.project_origin = self.project_origin;
        project.minescape_description = self.minescape_description.clone();
        project.settings = self.project_settings.sanitized();

        // Enforce Review 1 invariant: `external_links` may only contain `AssetOrigin::External`.
        project.external_links = self
            .external_links
            .iter()
            .filter(|link| matches!(link.origin, AssetOrigin::External { .. }))
            .cloned()
            .collect();
        // Ensure external CAD group files loaded in Layer Tree are persisted in `external_links`
        // even if their layers are cold or have no closed boundary polygons.
        for bnd in &self.boundaries {
            let Some(AssetOrigin::External { abs_path, .. }) = &bnd.source_origin else {
                continue;
            };
            let key = normalize_path_key(Path::new(abs_path));
            let already_listed = project.external_links.iter().any(|l| {
                matches!(&l.origin, AssetOrigin::External { abs_path: p, .. } if normalize_path_key(Path::new(p)) == key)
            });
            if !already_listed {
                let display_name = bnd
                    .file_group_name
                    .clone()
                    .or_else(|| {
                        Path::new(abs_path)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(ToOwned::to_owned)
                    })
                    .unwrap_or_else(|| bnd.name.clone());
                let id = format!("ext_{:03}", project.external_links.len() + 1);
                project.external_links.push(ExternalLinkMeta {
                    id,
                    display_name,
                    origin: bnd.source_origin.clone().unwrap_or(AssetOrigin::External {
                        abs_path: abs_path.clone(),
                        rel_path_hint: None,
                        writable_unlocked: false,
                    }),
                    last_known_sha256: bnd
                        .audit_recipe
                        .as_ref()
                        .and_then(|r| r.source_sha256.clone()),
                });
            }
        }

        let mut geometries: BTreeMap<String, HvxGeometry> = BTreeMap::new();

        for surf in &self.surfaces {
            let is_hvxsfc_backed = surf.hvxsfc_cold_source.is_some()
                || surf
                    .source_path
                    .as_deref()
                    .is_some_and(|p| path_has_ext(p, "hvxsfc"));
            let mut meta = LayerMeta::new(&surf.id, &surf.name, LayerKind::SurfaceTin);
            meta.visible = surf.visible;
            meta.aabb = surf.bounds_aabb();
            meta.recipe = surf.audit_recipe.clone();
            meta.group_name = surf.group_name.clone();
            meta.source_origin = surf.source_origin.clone();
            if is_hvxsfc_backed {
                // `.hvxsfc`-backed surfaces store their authoritative baked TIN inside the `.hvxsfc`
                // container and are restored by `auto_load_project_surfaces` (no duplicate `.hvxbin`).
                if let Some(AssetOrigin::External { abs_path, .. }) = &surf.source_origin {
                    let key = normalize_path_key(Path::new(abs_path));
                    let already_listed = project.external_links.iter().any(|l| {
                        matches!(&l.origin, AssetOrigin::External { abs_path: p, .. } if normalize_path_key(Path::new(p)) == key)
                    });
                    if !already_listed {
                        let display_name =
                            surf.group_name.clone().unwrap_or_else(|| surf.name.clone());
                        let id = format!("ext_{:03}", project.external_links.len() + 1);
                        project.external_links.push(ExternalLinkMeta {
                            id,
                            display_name,
                            origin: surf.source_origin.clone().unwrap_or(AssetOrigin::External {
                                abs_path: abs_path.clone(),
                                rel_path_hint: None,
                                writable_unlocked: false,
                            }),
                            last_known_sha256: surf
                                .audit_recipe
                                .as_ref()
                                .and_then(|r| r.source_sha256.clone()),
                        });
                    }
                }
            } else if let Some(ref tin) = surf.tin {
                project.layers.push(meta);
                geometries.insert(surf.id.clone(), HvxGeometry::TinMesh((**tin).clone()));
            }
        }

        for bnd in &self.boundaries {
            // Skip container-backed CAD layers (`.hvxgrp` / `.dgn`): their authoritative geometry
            // lives in the container file and is restored cleanly by `auto_load_project_groups`.
            // Persisting their extracted `features` as `.hvxbin` `BoundaryPolygon` fragments would
            // explode hydrated layers into `LAYER::LAYER#1..#N` entries and shadow the container.
            let is_container_backed = bnd.hvxgrp_cold_source.is_some()
                || bnd.cold_source.is_some()
                || bnd
                    .source_path
                    .as_deref()
                    .is_some_and(|p| path_has_ext(p, "hvxgrp") || path_has_ext(p, "dgn"));
            if is_container_backed {
                continue;
            }
            if bnd.features.len() == 1 {
                let feat = &bnd.features[0];
                let mut meta = LayerMeta::new(&bnd.id, &bnd.name, LayerKind::BoundaryPolygon);
                meta.visible = bnd.visible;
                meta.aabb = Some(feat.aabb_3d(bnd.elevation_z));
                meta.recipe = bnd.audit_recipe.clone();
                meta.group_name = bnd.file_group_name.clone();
                meta.source_origin = bnd.source_origin.clone();
                project.layers.push(meta);
                geometries.insert(
                    bnd.id.clone(),
                    HvxGeometry::BoundaryPolygon(feat.polygon.clone()),
                );
            } else {
                for feat in &bnd.features {
                    let fid = format!("{}_f{:03}", bnd.id, feat.id);
                    let fname = format!("{}::{}", bnd.name, feat.label);
                    let mut meta = LayerMeta::new(&fid, fname, LayerKind::BoundaryPolygon);
                    meta.visible = bnd.visible;
                    meta.aabb = Some(feat.aabb_3d(bnd.elevation_z));
                    meta.recipe = bnd.audit_recipe.clone();
                    meta.group_name = bnd.file_group_name.clone();
                    meta.source_origin = bnd.source_origin.clone();
                    project.layers.push(meta);
                    geometries.insert(fid, HvxGeometry::BoundaryPolygon(feat.polygon.clone()));
                }
            }
        }

        if let (Some(topo_id), Some(base_id)) = (
            self.volume.sr_topo_id.as_deref(),
            self.volume.sr_pit_base_id.as_deref(),
        ) {
            let seams: Vec<SeamSpec> = self
                .volume
                .sr_seams
                .iter()
                .filter_map(|row| {
                    let r = row.roof_layer_id.as_ref()?;
                    let f = row.floor_layer_id.as_ref()?;
                    Some(SeamSpec {
                        name: row.name.clone(),
                        roof_source: r.clone(),
                        floor_source: f.clone(),
                        roof_layers: Vec::new(),
                        floor_layers: Vec::new(),
                        roof_from_3dface: false,
                        floor_from_3dface: false,
                        sg: row.sg,
                        recovery: row.recovery,
                        cot: row.cot_m,
                    })
                })
                .collect();
            let (sr_bnd_source, sr_bnd_sel, sr_per_bnd) =
                self.volume_boundary_meta_for_config(&self.volume.sr_boundaries);
            project.sr_configs.push(MultiSeamConfig {
                topo_source: topo_id.to_string(),
                pit_base_source: base_id.to_string(),
                topo_layers: Vec::new(),
                pit_base_layers: Vec::new(),
                topo_from_3dface: false,
                pit_base_from_3dface: false,
                seams,
                boundary_source: sr_bnd_source,
                boundary_selection: sr_bnd_sel,
                per_boundary: sr_per_bnd,
            });
        }

        if let (Some(actual_id), Some(design_id)) = (
            self.volume.overdig_actual_id.as_deref(),
            self.volume.overdig_design_id.as_deref(),
        ) {
            let (od_bnd_source, od_bnd_sel, od_per_bnd) =
                self.volume_boundary_meta_for_config(&self.volume.overdig_boundaries);
            project.overdig_configs.push(OverdigConfig {
                actual_source: actual_id.to_string(),
                design_source: design_id.to_string(),
                tolerance_m: self.volume.overdig_tolerance_m,
                boundary_source: od_bnd_source,
                boundary_selection: od_bnd_sel,
                per_boundary: od_per_bnd,
                grid_check_cell_size: None,
            });
        }

        if let Some(ref line) = self.section.active_line {
            let mut surface_ids = Vec::new();
            if let Some(ref t) = self.section.topo_layer_id {
                surface_ids.push(t.clone());
            }
            if let Some(ref b) = self.section.pit_base_layer_id {
                surface_ids.push(b.clone());
            }
            project.section_configs.push(SectionLineConfig {
                id: "active_section".to_string(),
                name: "Active Cross-Section".to_string(),
                vertices: line.vertices().iter().map(|v| [v.x, v.y]).collect(),
                vertical_exaggeration: self.section.view.effective_ve(),
                surface_layer_ids: surface_ids,
            });
        }

        if self.last_import_report.is_some() {
            project.last_import_report_path = Some(Project::DEFAULT_DIAGNOSTICS_PATH.to_string());
        }

        ProjectBundle {
            project,
            geometries,
            last_import_report: self.last_import_report.clone(),
        }
    }

    /// Returns `true` when automatic live-saving to `.havex/project.json` is active.
    /// Strictly requires an initialized Havex v2 `.havex/` directory so read-only MineScape
    /// sidecar folders are never mutated before explicit initialization/Save.
    pub fn is_live_save_eligible(&self) -> bool {
        self.project_dir
            .as_ref()
            .is_some_and(|dir| dir.join(HAVEX_INTERNAL_DIR).is_dir())
    }

    /// Mark the active project state as dirty so debounced live-saving persists `.havex/project.json`.
    pub fn mark_project_dirty(&mut self) {
        if self.is_live_save_eligible() {
            self.live_save_dirty = true;
            self.live_save_last_change = Some(Instant::now());
            self.live_save_generation = self.live_save_generation.wrapping_add(1);
        }
    }

    /// Per-frame live-save tick: when dirty, eligible, idle, and past the debounce window,
    /// dispatches a silent background `SaveProject` job.
    pub fn tick_live_save(&mut self) -> bool {
        if !self.live_save_dirty
            || self.live_save_in_flight.is_some()
            || !self.is_live_save_eligible()
            || self.worker.is_busy()
        {
            return false;
        }
        let elapsed_ok = self
            .live_save_last_change
            .is_none_or(|t| t.elapsed().as_millis() >= u128::from(self.live_save_debounce_ms));
        if !elapsed_ok {
            return false;
        }
        let Some(project_dir) = self.project_dir.clone() else {
            return false;
        };
        let dispatched_gen = self.live_save_generation;
        let job_id = self.dispatch_save_project_with_mode(project_dir, true);
        self.live_save_in_flight = Some((job_id, dispatched_gen));
        true
    }

    /// Synchronously flush pending live-save changes (called on app exit so no progress is lost).
    pub fn flush_live_save_sync(&mut self) -> Result<bool, AppError> {
        if !self.live_save_dirty || !self.is_live_save_eligible() {
            return Ok(false);
        }
        let Some(project_dir) = self.project_dir.clone() else {
            return Ok(false);
        };
        let derived_name = derive_project_name_from_dir(&project_dir);
        let bundle = self.build_project_bundle(derived_name.as_deref());
        save_project(&project_dir, &bundle)?;
        self.live_save_dirty = false;
        self.live_save_last_change = None;
        self.live_save_in_flight = None;
        Ok(true)
    }

    /// Save any dirty `.hvxgrp` edit layers first, then dispatch saving the project directory
    /// (`.havex/` v2 layout) via the background worker. Fails cleanly if an edit save fails/conflicts.
    pub fn save_project_with_edits(&mut self, project_dir: PathBuf) -> Result<(), AppError> {
        if self.has_any_dirty_edit_layers() {
            self.save_dirty_edit_layers()?;
        }
        let dispatched_gen = self.live_save_generation;
        let job_id = self.dispatch_save_project_with_mode(project_dir, false);
        self.live_save_in_flight = Some((job_id, dispatched_gen));
        Ok(())
    }

    /// Save dirty `.hvxgrp` edit layers and dispatch saving the active project directory.
    /// Returns `Ok(true)` if dispatched, `Ok(false)` if Standalone, or `Err` on edit save failure/conflict.
    pub fn save_current_project_with_edits(&mut self) -> Result<bool, AppError> {
        if let Some(dir) = self.project_dir.clone() {
            self.save_project_with_edits(dir)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Dispatch saving the current workspace into a project directory (`.havex/` v2 layout)
    /// via the background worker. Saves any dirty `.hvxgrp` edit layers first.
    pub fn dispatch_save_project(&mut self, project_dir: PathBuf) {
        if let Err(err) = self.save_project_with_edits(project_dir) {
            self.last_error = Some(err.to_string());
        }
    }

    fn dispatch_save_project_with_mode(&mut self, project_dir: PathBuf, silent: bool) -> u64 {
        let derived_name = derive_project_name_from_dir(&project_dir);
        if let Some(ref name) = derived_name {
            self.project_name = name.clone();
        }
        if self.project_dir.is_none() {
            self.project_dir = Some(project_dir.clone());
            self.reclassify_loaded_sources_for_project(&project_dir);
        }
        let bundle = self.build_project_bundle(derived_name.as_deref());
        let label = if silent {
            format!("Live Save {}", self.project_name)
        } else {
            format!("Save {}", self.project_name)
        };
        let status = self.worker.submit(
            label,
            JobRequest::SaveProject {
                project_dir,
                bundle: Box::new(bundle),
                silent,
            },
        );
        let job_id = status.job_id;
        self.active_job = Some(status);
        job_id
    }

    /// Save directly to the currently active project directory when in Project Mode.
    /// Returns `true` if a background save was dispatched, or `false` if Standalone (caller should
    /// open Save Project As).
    pub fn dispatch_save_current_project(&mut self) -> bool {
        if let Some(dir) = self.project_dir.clone() {
            self.dispatch_save_project(dir);
            true
        } else {
            false
        }
    }

    /// Dispatch loading a project directory (Havex v2, legacy v1, or MineScape sidecar) via worker.
    pub fn dispatch_load_project(&mut self, project_dir: PathBuf) {
        let label = format!(
            "Open {}",
            project_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Project")
        );
        let status = self
            .worker
            .submit(label, JobRequest::LoadProject { project_dir });
        self.active_job = Some(status);
    }

    /// Replace current `AppState` workspace contents with a loaded `ProjectBundle`.
    pub fn apply_loaded_project(
        &mut self,
        project_dir: PathBuf,
        bundle: ProjectBundle,
        viewport_aspect: f64,
    ) -> Result<usize, AppError> {
        let open_kind = detect_project_folder(&project_dir);
        self.apply_loaded_project_with_context(
            project_dir,
            open_kind,
            bundle,
            Vec::new(),
            viewport_aspect,
        )
    }

    pub(super) fn apply_loaded_project_with_context(
        &mut self,
        project_dir: PathBuf,
        open_kind: ProjectOpenKind,
        mut bundle: ProjectBundle,
        workspace_entries: Vec<ProjectFsEntry>,
        viewport_aspect: f64,
    ) -> Result<usize, AppError> {
        self.surfaces.clear();
        self.boundaries.clear();
        self.cad_groups.clear();
        self.surface_groups.clear();
        self.edit.clear_all();
        self.external_links.clear();
        self.external_link_statuses.clear();
        self.loaded_file_fingerprints.clear();
        self.selected_tree_item = None;
        self.selected_tree_items.clear();
        self.selection_anchor = None;
        self.selected_workspace_path = None;
        self.pivot_world = None;
        self.interaction_mode = InteractionMode::Navigate;
        self.mesh_manager = MeshLayerManager::new();
        self.line_manager = LineLayerManager::new();
        self.point_manager = PointLayerManager::new();
        self.hover_pick = None;
        self.last_click_pick = None;
        self.clear_measurement();
        self.section = SectionUiState::default();
        self.batch_section = BatchSectionUiState::default();
        self.volume = VolumePanelState::default();
        self.export_havvr = ExportHavvrUiState::default();
        self.diagnostics = DiagnosticsUiState::default();
        self.clear_build_tin_preview();
        self.build_tin_dialog = None;
        self.dgn_import_modal = None;
        self.dxf_import_group_dialog = None;
        self.group_dialog = None;
        self.layer_transfer_dialog = None;
        self.project_settings_dialog = None;
        self.init_project_modal = None;
        self.adopt_asset_modal = None;
        self.unlock_external_modal = None;
        self.convert_dgn_modal = None;
        self.readonly_save_modal = None;
        self.dgn_conflict_modal = None;
        self.delete_confirm_modal = None;
        self.trash_confirm_modal = None;
        self.pending_dxf_import_queue.clear();
        self.live_save_dirty = false;
        self.live_save_last_change = None;
        self.live_save_in_flight = None;
        self.tree_collapse_generation = self.tree_collapse_generation.wrapping_add(1);
        self.next_color_idx = 0;
        self.next_layer_seq = 1;
        self.analyse.invalidate_all();

        self.project_name = bundle.project.name.clone();
        self.project_dir = Some(project_dir.clone());
        self.project_mode = bundle.project.mode;
        self.is_legacy_v1_project = open_kind == ProjectOpenKind::HavexV1Legacy;
        self.minescape_description = bundle.project.minescape_description.clone();
        self.workspace_entries = workspace_entries;
        self.refresh_trash_list_sync();
        self.project_crs = bundle.project.crs.clone();
        self.project_origin = bundle.project.project_origin;
        self.project_settings = bundle.project.settings.sanitized();
        self.sync_draw_attributes_from_project_defaults();
        self.camera.projection = match self.project_settings.viewport_projection {
            ViewportProjection::Perspective => ProjectionMode::Perspective,
            ViewportProjection::Orthographic => ProjectionMode::Orthographic,
        };
        self.surface_warm_cache_budget_bytes =
            (self.project_settings.surface_warm_cache_budget_mb as usize) * 1024 * 1024;
        self.volume.overdig_tolerance_m = self.project_settings.mining_defaults.overdig_tolerance_m;
        if (self.project_settings.mining_defaults.section_ve - 1.0).abs() > 1e-6 {
            let _ = self
                .section
                .view
                .set_vertical_exaggeration(self.project_settings.mining_defaults.section_ve);
        }
        if let Some(origin) = self.project_origin {
            self.camera.set_project_origin(origin)?;
        }

        // Restore external links (strictly `AssetOrigin::External` only per Review 1 invariant).
        for link in bundle.project.external_links.iter() {
            if matches!(link.origin, AssetOrigin::External { .. }) {
                let status = resolve_asset_path(&project_dir, &link.origin)
                    .map(|(resolved, st)| {
                        if st == ExternalLinkStatus::Available {
                            if let Ok(fp) = compute_file_fingerprint(&resolved) {
                                self.loaded_file_fingerprints.insert(resolved, fp);
                            }
                        }
                        st
                    })
                    .unwrap_or(ExternalLinkStatus::Missing);
                self.external_link_statuses.insert(link.id.clone(), status);
                self.external_links.push(link.clone());
            }
        }

        let mut loaded_count = 0usize;
        for meta in &bundle.project.layers {
            let Some(geom) = bundle.geometries.remove(&meta.id) else {
                continue;
            };
            let (resolved_source_path, source_status) = match &meta.source_origin {
                Some(origin) => match resolve_asset_path(&project_dir, origin) {
                    Ok((resolved, st)) => {
                        if st == ExternalLinkStatus::Available {
                            if let Ok(fp) = compute_file_fingerprint(&resolved) {
                                self.loaded_file_fingerprints.insert(resolved.clone(), fp);
                            }
                        }
                        (Some(resolved), st)
                    }
                    Err(_) => (None, ExternalLinkStatus::Missing),
                },
                None => {
                    let p = meta
                        .recipe
                        .as_ref()
                        .and_then(|r| r.source_path.as_ref())
                        .map(PathBuf::from);
                    (p, ExternalLinkStatus::Available)
                }
            };
            if let Some(ref origin) = meta.source_origin {
                let link_name = resolved_source_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or(&meta.name);
                let sha = meta.recipe.as_ref().and_then(|r| r.source_sha256.clone());
                self.register_external_link_if_needed(origin, link_name, sha);
            }
            match geom {
                HvxGeometry::TinMesh(tin) => {
                    let origin = self.ensure_project_origin(tin.aabb)?;
                    let bvh = FlatBvh::build(&tin);
                    let color = self.next_palette_color();
                    let chunks = build_spatial_chunks(&tin, None, &ChunkBuildOptions::new(origin))?;
                    let color_mode = ColorMode::Solid(color);
                    let shading_mode = ShadingMode::Flat;

                    self.mesh_manager.upsert_layer(
                        meta.id.clone(),
                        chunks,
                        origin[2],
                        meta.visible,
                        color_mode,
                        shading_mode,
                    );

                    let active_area_2d_m2 = tin.area_2d();
                    let cached_aabb = if tin.vertices.is_empty() {
                        None
                    } else {
                        Some(tin.aabb)
                    };
                    let cached_vertex_count = tin.vertices.len();
                    let cached_triangle_count = tin.triangles.len();
                    let cached_breakline_count = tin.breakline_edges.len();
                    let estimated_ram_bytes = SurfaceLayerState::estimate_tin_ram_bytes(&tin, &bvh);
                    self.surface_cache_tick = self.surface_cache_tick.saturating_add(1);
                    let tick = self.surface_cache_tick;
                    let group_name = meta.group_name.clone().or_else(|| {
                        resolved_source_path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .map(ToOwned::to_owned)
                    });
                    let resolved_group =
                        group_name.clone().unwrap_or_else(|| "Surfaces".to_string());
                    self.surfaces.push(SurfaceLayerState {
                        id: meta.id.clone(),
                        name: meta.name.clone(),
                        source_path: resolved_source_path,
                        source_layer_name: None,
                        group_name,
                        tin: Some(Arc::new(tin)),
                        bvh: Some(Arc::new(bvh)),
                        hvxsfc_cold_source: None,
                        estimated_ram_bytes,
                        last_access_tick: tick,
                        cached_aabb,
                        cached_vertex_count,
                        cached_triangle_count,
                        cached_breakline_count,
                        active_area_2d_m2,
                        visible: meta.visible,
                        display_visible: true,
                        show_mesh: true,
                        show_wireframe: false,
                        show_breaklines: false,
                        show_contours: false,
                        show_annotations: false,
                        solid_color: color,
                        wireframe_color: [0.12, 0.14, 0.18, 0.85],
                        breakline_color: [0.98, 0.32, 0.20, 1.0],
                        contour_major_color: [0.98, 0.82, 0.24, 1.0],
                        contour_minor_color: [0.85, 0.88, 0.92, 0.65],
                        color_choice: SurfaceColorChoice::Solid,
                        shading_mode,
                        contour_interval: 5.0,
                        contour_major_interval: 25.0,
                        contours_built_for: None,
                        wireframe_built: false,
                        breaklines_built: false,
                        overdig_tolerance_m: 0.15,
                        overdig_max_abs_dev_m: 2.0,
                        overdig_design_layer_id: None,
                        overdig_computed_for: None,
                        diagnostics_warnings: 0,
                        diagnostics_hard_warnings: 0,
                        audit_recipe: meta.recipe.clone(),
                        source_origin: meta.source_origin.clone(),
                        source_status,
                    });
                    self.ensure_surface_group(&resolved_group);
                    loaded_count += 1;
                }
                HvxGeometry::BoundaryPolygon(polygon) => {
                    if let Some(aabb2) = polygon.aabb() {
                        let elev_z = meta
                            .aabb
                            .map(|a| a.max.z)
                            .or_else(|| {
                                self.surfaces
                                    .first()
                                    .and_then(|s| s.bounds_aabb())
                                    .map(|aabb| aabb.max.z + 0.25)
                            })
                            .unwrap_or(0.0);
                        let area_2d = polygon.area_2d();
                        let feature = BoundaryFeature {
                            id: 1,
                            label: meta.name.clone(),
                            source_layer: meta.name.clone(),
                            polygon,
                            aabb: aabb2,
                            area_2d,
                            exterior_z: Vec::new(),
                            holes_z: Vec::new(),
                        };
                        let union_aabb = Aabb3::new(
                            Vec3::new(aabb2.min.x, aabb2.min.y, elev_z),
                            Vec3::new(aabb2.max.x, aabb2.max.y, elev_z),
                        );
                        let origin = self.ensure_project_origin(union_aabb)?;
                        let color = [0.98, 0.68, 0.12, 1.0];
                        let geom = build_boundary_lines(
                            std::slice::from_ref(&feature),
                            origin,
                            elev_z,
                            color,
                        );
                        self.line_manager.upsert_overlay(
                            meta.id.clone(),
                            LineKind::Boundary,
                            geom,
                            meta.visible,
                        );
                        let file_group_name = meta.group_name.clone().or_else(|| {
                            resolved_source_path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .and_then(|s| s.to_str())
                                .map(ToOwned::to_owned)
                        });
                        self.cad_cache_tick = self.cad_cache_tick.saturating_add(1);
                        let tick = self.cad_cache_tick;
                        let est_bytes =
                            estimate_cad_layer_ram_bytes(None, std::slice::from_ref(&feature), &[]);
                        let resolved_cad_group = file_group_name
                            .clone()
                            .unwrap_or_else(|| "Imported Layers".to_string());
                        self.boundaries.push(BoundaryLayerState {
                            id: meta.id.clone(),
                            name: meta.name.clone(),
                            source_path: resolved_source_path,
                            file_group_name,
                            features: vec![feature],
                            raw_data: None,
                            cold_source: None,
                            hvxgrp_cold_source: None,
                            estimated_ram_bytes: est_bytes,
                            last_access_tick: tick,
                            bounds_aabb: Some(union_aabb),
                            built_surface_id: None,
                            visible: meta.visible,
                            display_visible: true,
                            color,
                            line_width_px: DEFAULT_LINE_WIDTH_PX,
                            linetype: LineTypePattern::Solid,
                            use_entity_styles: true,
                            elevation_z: elev_z,
                            show_texts: false,
                            show_annotations: false,
                            texts: Vec::new(),
                            audit_recipe: meta.recipe.clone(),
                            source_origin: meta.source_origin.clone(),
                            source_status,
                        });
                        self.ensure_cad_group(&resolved_cad_group);
                        loaded_count += 1;
                    }
                }
                HvxGeometry::PointCloud(_) | HvxGeometry::StringSet(_) => {}
            }
        }
        self.next_layer_seq = (loaded_count as u64) + 1;
        let _ = self.auto_load_project_groups(&project_dir);
        let _ = self.auto_load_project_surfaces(&project_dir);
        // Restore visibility of `.hvxsfc`-backed surfaces recorded in the project manifest.
        let mut to_hydrate = Vec::new();
        for meta in &bundle.project.layers {
            if meta.kind != LayerKind::SurfaceTin || !meta.visible {
                continue;
            }
            if let Some(surf) = self.surfaces.iter_mut().find(|s| {
                s.hvxsfc_cold_source.is_some()
                    && s.name == meta.name
                    && (meta.group_name.is_none() || s.group_name == meta.group_name)
            }) {
                surf.visible = true;
                to_hydrate.push(surf.id.clone());
            }
        }
        for sid in to_hydrate {
            let _ = self.sync_surface_layer(&sid);
        }
        self.sync_display_order();

        // Restore SR config
        if let Some(sr_cfg) = bundle.project.sr_configs.first() {
            self.volume.sr_topo_id = Some(sr_cfg.topo_source.clone());
            self.volume.sr_pit_base_id = Some(sr_cfg.pit_base_source.clone());
            self.volume.sr_boundaries = self.restore_volume_boundary_config(
                sr_cfg.boundary_source.as_deref(),
                &sr_cfg.boundary_selection,
            );
            self.volume.sr_seams = sr_cfg
                .seams
                .iter()
                .map(|s| SrSeamRowState {
                    name: s.name.clone(),
                    roof_layer_id: Some(s.roof_source.clone()),
                    floor_layer_id: Some(s.floor_source.clone()),
                    sg: s.sg,
                    recovery: s.recovery,
                    cot_m: s.cot,
                })
                .collect();
        }

        // Restore Overdig config
        if let Some(od_cfg) = bundle.project.overdig_configs.first() {
            self.volume.overdig_actual_id = Some(od_cfg.actual_source.clone());
            self.volume.overdig_design_id = Some(od_cfg.design_source.clone());
            self.volume.overdig_boundaries = self.restore_volume_boundary_config(
                od_cfg.boundary_source.as_deref(),
                &od_cfg.boundary_selection,
            );
            self.volume.overdig_tolerance_m = od_cfg.tolerance_m;
        }

        // Restore active section config
        if let Some(sec_cfg) = bundle.project.section_configs.first() {
            if let Ok(line) = SectionPolyline::from_arrays(&sec_cfg.vertices) {
                self.set_section_polyline(line);
                let _ = self
                    .section
                    .view
                    .set_vertical_exaggeration(sec_cfg.vertical_exaggeration);
                self.section.topo_layer_id = sec_cfg.surface_layer_ids.first().cloned();
                self.section.pit_base_layer_id = sec_cfg.surface_layer_ids.get(1).cloned();
            }
        }

        // Restore diagnostic report
        self.last_import_report = bundle.last_import_report;

        let _ = self.fit_camera_to_visible(viewport_aspect);
        self.live_save_dirty = false;
        self.live_save_last_change = None;
        Ok(loaded_count)
    }

    // -------------------------------------------------------------------------
    // Project Storage v2, External Links, Export Routing & Safe .dgn Save Flows
    // -------------------------------------------------------------------------

    /// Returns `true` when a project folder is currently active (Native or MineScape Sidecar).
    #[inline]
    pub fn is_project_mode(&self) -> bool {
        self.project_dir.is_some()
    }

    /// Inspect `dir` using `detect_project_folder` without mutating disk:
    /// - `HavexV2` / `HavexV1Legacy` / `MinescapeSidecarNew` -> dispatch background load immediately.
    /// - `UninitializedFolder` -> open the confirmation modal without leaving Standalone mode.
    pub fn open_project_folder(&mut self, dir: PathBuf) -> ProjectOpenKind {
        self.tree_collapse_generation = self.tree_collapse_generation.wrapping_add(1);
        let kind = detect_project_folder(&dir);
        match kind {
            ProjectOpenKind::HavexV2
            | ProjectOpenKind::HavexV1Legacy
            | ProjectOpenKind::MinescapeSidecarNew => {
                self.init_project_modal = None;
                self.dispatch_load_project(dir);
            }
            ProjectOpenKind::UninitializedFolder => {
                self.status_message =
                    format!("Folder '{}' is not yet a Havex project.", dir.display());
                self.init_project_modal = Some(InitProjectModalState { folder: dir });
            }
        }
        kind
    }

    /// Confirm initializing the selected uninitialized folder as an in-memory Havex v2 project.
    /// Does not create `.havex/` on disk until the user executes Save Project.
    pub fn confirm_initialize_project_folder(&mut self) -> bool {
        let Some(modal) = self.init_project_modal.take() else {
            return false;
        };
        let folder = modal.folder;
        if let Some(name) = derive_project_name_from_dir(&folder) {
            self.project_name = name;
        }
        self.project_dir = Some(folder.clone());
        self.project_mode = ProjectMode::Native;
        self.is_legacy_v1_project = false;
        self.minescape_description = None;
        self.reclassify_loaded_sources_for_project(&folder);
        self.status_message = format!(
            "Initialized Havex project '{}' in memory (press Ctrl+S to write .havex/).",
            folder.display()
        );
        self.last_error = None;
        self.dispatch_refresh_workspace();
        true
    }

    /// Cancel initializing an uninitialized folder, staying in Standalone mode with zero disk writes.
    pub fn cancel_initialize_project_folder(&mut self) {
        self.init_project_modal = None;
        self.status_message =
            "Project initialization cancelled — remaining in Standalone mode.".to_string();
    }

    /// Refresh the Project Explorer workspace tree and External Link availability via background worker.
    pub fn dispatch_refresh_workspace(&mut self) {
        let Some(project_root) = self.project_dir.clone() else {
            return;
        };
        let external_links: Vec<(String, AssetOrigin)> = self
            .external_links
            .iter()
            .filter(|l| matches!(l.origin, AssetOrigin::External { .. }))
            .map(|l| (l.id.clone(), l.origin.clone()))
            .collect();
        let status = self.worker.submit(
            "Refresh Project Explorer",
            JobRequest::ScanProjectWorkspace {
                project_root,
                mode: self.project_mode,
                external_links,
            },
        );
        self.active_job = Some(status);
    }

    /// Resolve the default export directory for `category` when Project Mode is active
    /// (`exports/` for DXF, `reports/` for CSV/Excel), creating the folder on-demand.
    /// Returns `None` in Standalone mode.
    pub fn resolve_export_directory(&self, category: ExportCategory) -> Option<PathBuf> {
        let root = self.project_dir.as_deref()?;
        ensure_export_dir(root, category).ok()
    }

    /// Classify `path` relative to the active project root as `Internal` or `External` (Read-Only).
    /// Returns `None` in Standalone mode.
    pub fn classify_source_origin(&self, path: &Path) -> Option<AssetOrigin> {
        let root = self.project_dir.as_deref()?;
        Some(classify_path_against_project_root(root, path))
    }

    /// Register an `AssetOrigin::External` entry into `self.external_links` (deduplicated).
    /// Strictly ignores `AssetOrigin::Internal` to uphold Review 1's invariant.
    pub fn register_external_link_if_needed(
        &mut self,
        origin: &AssetOrigin,
        display_name: &str,
        sha256: Option<String>,
    ) {
        let AssetOrigin::External {
            abs_path,
            rel_path_hint,
            writable_unlocked,
        } = origin
        else {
            return;
        };

        let key = normalize_path_key(Path::new(abs_path));
        if let Some(existing_idx) = self.external_links.iter().position(|link| {
            matches!(&link.origin, AssetOrigin::External { abs_path: p, .. } if normalize_path_key(Path::new(p)) == key)
        }) {
            let new_origin = AssetOrigin::External {
                abs_path: abs_path.clone(),
                rel_path_hint: rel_path_hint.clone(),
                writable_unlocked: *writable_unlocked,
            };
            let existing_id = self.external_links[existing_idx].id.clone();
            self.external_links[existing_idx].origin = new_origin.clone();
            if sha256.is_some() {
                self.external_links[existing_idx].last_known_sha256 = sha256;
            }
            let status = self.resolve_origin_status(&new_origin);
            self.external_link_statuses.insert(existing_id, status);
            return;
        }

        let id = self.alloc_layer_id("ext");
        let name = if display_name.trim().is_empty() {
            Path::new(abs_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("External Asset")
                .to_string()
        } else {
            display_name.to_string()
        };
        let status = self.resolve_origin_status(origin);
        self.external_link_statuses.insert(id.clone(), status);
        self.external_links.push(ExternalLinkMeta {
            id,
            display_name: name,
            origin: origin.clone(),
            last_known_sha256: sha256,
        });
    }

    /// Open a workspace file (double-clicked in Project Explorer or External Links) into the viewport.
    pub fn open_workspace_file(&mut self, path: PathBuf) -> Result<(), AppError> {
        if !path.is_file() {
            return Err(AppError::InvalidParameter(format!(
                "file '{}' does not exist on disk",
                path.display()
            )));
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "hvxgrp" => {
                self.open_hvxgrp_file(path)?;
            }
            "hvxsfc" => {
                self.open_hvxsfc_file(path)?;
            }
            "dgn" => {
                self.open_dgn_import_dialog_for_group(path, false, None)?;
            }
            "dxf" => {
                self.open_dxf_import_group_dialog(vec![path]);
            }
            "dat" | "csv" | "txt" | "xyz" => {
                self.dispatch_import_cad_file(path);
            }
            _ => {
                self.status_message = format!(
                    "Unsupported file type '{}' — supported: .hvxgrp, .hvxsfc, .dgn, .dxf, .dat, .csv",
                    path.display()
                );
            }
        }
        Ok(())
    }

    /// Open the "Import / Save As into Project..." modal for an external target.
    pub fn open_adopt_asset_modal(&mut self, target: ExternalTargetRef) -> Result<(), AppError> {
        if self.project_dir.is_none() {
            return Err(AppError::InvalidParameter(
                "Open or save a project folder before importing external assets into the project."
                    .to_string(),
            ));
        }
        let source_path = self.resolve_target_source_path(&target).ok_or_else(|| {
            AppError::InvalidParameter("selected item has no backing file path".to_string())
        })?;
        if !source_path.is_file() {
            return Err(AppError::InvalidParameter(format!(
                "external file '{}' is missing on disk; relink it first",
                source_path.display()
            )));
        }
        let target_folder = if source_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("dgn") || e.eq_ignore_ascii_case("hvxgrp"))
        {
            AdoptTargetFolder::Group
        } else {
            AdoptTargetFolder::Imports
        };
        let file_name = source_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("asset.dgn")
            .to_string();

        self.adopt_asset_modal = Some(AdoptAssetModalState {
            target,
            source_path,
            target_folder,
            subfolder: String::new(),
            file_name,
            error: None,
        });
        Ok(())
    }

    /// Dispatch adopting the external asset configured in `adopt_asset_modal` via background worker.
    pub fn confirm_adopt_external_asset(&mut self) -> Result<(), AppError> {
        let project_root = self
            .project_dir
            .clone()
            .ok_or_else(|| AppError::InvalidParameter("no active project folder".to_string()))?;
        let Some(modal) = self.adopt_asset_modal.clone() else {
            return Ok(());
        };
        let file_name = modal.file_name.trim();
        if file_name.is_empty() {
            if let Some(m) = self.adopt_asset_modal.as_mut() {
                m.error = Some("File name cannot be empty.".to_string());
            }
            return Err(AppError::InvalidParameter(
                "file name cannot be empty".to_string(),
            ));
        }
        let subfolder = {
            let trimmed = modal.subfolder.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };

        self.adopt_asset_modal = None;
        let label = format!("Import '{}' into Project", file_name);
        let status = self.worker.submit(
            label,
            JobRequest::AdoptExternalAsset {
                target: modal.target,
                project_root,
                mode: self.project_mode,
                source_path: modal.source_path,
                target_folder: modal.target_folder,
                subfolder,
                file_name_override: Some(file_name.to_string()),
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Toggle Unlock Edit In-Place / Lock Read-Only for an external target.
    /// Locking happens immediately; unlocking requires explicit confirmation via `unlock_external_modal`.
    pub fn request_toggle_unlock_external(
        &mut self,
        target: ExternalTargetRef,
    ) -> Result<(), AppError> {
        let (is_unlocked, display_name, abs_path) =
            self.inspect_external_target(&target).ok_or_else(|| {
                AppError::InvalidParameter("selected item is not an external asset".to_string())
            })?;

        if is_unlocked {
            self.set_external_writable_unlocked(&target, &abs_path, false);
            self.status_message = format!("Locked external asset '{display_name}' as Read-Only.");
        } else {
            self.unlock_external_modal = Some(UnlockExternalModalState {
                target,
                display_name,
                abs_path,
            });
        }
        Ok(())
    }

    /// Confirm unlocking an `[External]` asset for in-place editing after explicit user acknowledgement.
    pub fn confirm_unlock_external_asset(&mut self) -> bool {
        let Some(modal) = self.unlock_external_modal.take() else {
            return false;
        };
        self.set_external_writable_unlocked(&modal.target, &modal.abs_path, true);
        self.status_message = format!(
            "Unlocked '{}' for in-place editing (Save will write to '{}').",
            modal.display_name,
            modal.abs_path.display()
        );
        self.last_error = None;
        self.mark_project_dirty();
        true
    }

    /// Open confirmation modal to convert a project-internal `.dgn` file to `.hvxgrp` and delete the old `.dgn`.
    ///
    /// Strictly restricted to `ProjectMode::Native` projects and files located inside `project_dir`
    /// so MineScape Sidecar and external `.dgn` files are never deleted.
    pub fn open_convert_project_dgn_modal(&mut self, dgn_path: PathBuf) -> Result<(), AppError> {
        let Some(ref project_root) = self.project_dir else {
            return Err(AppError::InvalidParameter(
                "open a Havex Native project before converting .dgn files".to_string(),
            ));
        };
        if self.project_mode != ProjectMode::Native {
            return Err(AppError::InvalidParameter(
                "converting & deleting .dgn is disabled in MineScape Sidecar mode to protect MineScape files"
                    .to_string(),
            ));
        }
        if !path_has_ext(&dgn_path, "dgn") {
            return Err(AppError::InvalidParameter(format!(
                "'{}' is not a .dgn file",
                dgn_path.display()
            )));
        }
        if !dgn_path.is_file() {
            return Err(AppError::InvalidParameter(format!(
                "file '{}' does not exist on disk",
                dgn_path.display()
            )));
        }
        if !matches!(
            self.classify_source_origin(&dgn_path),
            Some(AssetOrigin::Internal { .. })
        ) {
            return Err(AppError::InvalidParameter(format!(
                "'{}' is outside project folder '{}'; use 'Import / Save As into Project...' instead",
                dgn_path.display(),
                project_root.display()
            )));
        }
        let hvxgrp_path = dgn_path.with_extension("hvxgrp");
        self.convert_dgn_modal = Some(ConvertDgnToHvxgrpModalState {
            dgn_path,
            hvxgrp_path,
        });
        Ok(())
    }

    /// Confirm conversion of a project-internal `.dgn` to `.hvxgrp` and deletion of the old `.dgn` via background worker.
    pub fn confirm_convert_project_dgn_to_hvxgrp(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.convert_dgn_modal.take() else {
            return Ok(());
        };
        let Some(project_root) = self.project_dir.clone() else {
            return Err(AppError::InvalidParameter(
                "no active project folder".to_string(),
            ));
        };
        if self.project_mode != ProjectMode::Native {
            return Err(AppError::InvalidParameter(
                "converting & deleting .dgn is only allowed in Native project mode".to_string(),
            ));
        }
        let backup_dir = Some(
            project_root
                .join(HAVEX_INTERNAL_DIR)
                .join(PROJECT_BACKUPS_DIR),
        );
        let label = format!(
            "Convert {} -> .hvxgrp",
            modal
                .dgn_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("design.dgn")
        );
        let status = self.worker.submit(
            label,
            JobRequest::ConvertProjectDgnToHvxgrp {
                project_root,
                mode: self.project_mode,
                dgn_path: modal.dgn_path,
                hvxgrp_path: modal.hvxgrp_path,
                backup_dir,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Relink a missing or moved `[External]` asset to `new_path`, updating `abs_path` and `rel_path_hint`.
    pub fn relink_external_asset(
        &mut self,
        target: ExternalTargetRef,
        new_path: PathBuf,
    ) -> Result<(), AppError> {
        let old_path = self.resolve_target_source_path(&target);
        let old_unlocked = self
            .inspect_external_target(&target)
            .map(|(unlocked, _, _)| unlocked)
            .unwrap_or(false);

        let rel_path_hint = self
            .project_dir
            .as_deref()
            .and_then(|root| compute_relative_path_hint(root, &new_path));
        let new_origin = AssetOrigin::External {
            abs_path: new_path.to_string_lossy().into_owned(),
            rel_path_hint,
            writable_unlocked: old_unlocked,
        };
        let new_status = if new_path.exists() {
            ExternalLinkStatus::Available
        } else {
            ExternalLinkStatus::Missing
        };
        if new_status == ExternalLinkStatus::Available {
            self.track_loaded_file_fingerprint(&new_path);
        }

        let old_key = old_path.as_deref().map(normalize_path_key);
        let matches_old_path = |p: Option<&Path>| -> bool {
            match (old_key.as_deref(), p) {
                (Some(k), Some(cur)) => normalize_path_key(cur) == k,
                _ => false,
            }
        };

        for surf in &mut self.surfaces {
            let is_direct = matches!(&target, ExternalTargetRef::Surface(id) if id == &surf.id);
            if is_direct || matches_old_path(surf.source_path.as_deref()) {
                surf.source_path = Some(new_path.clone());
                surf.source_origin = Some(new_origin.clone());
                surf.source_status = new_status;
            }
        }
        let hvxgrp_index = if path_has_ext(&new_path, "hvxgrp") {
            inspect_hvxgrp_file(&new_path).ok()
        } else {
            None
        };
        let dgn_index = if path_has_ext(&new_path, "dgn") && new_path.is_file() {
            index_dgn_file(&new_path).ok()
        } else {
            None
        };
        let mut placeholder_groups_to_reload: Vec<String> = Vec::new();
        for bnd in &mut self.boundaries {
            let is_direct = match &target {
                ExternalTargetRef::Boundary(id) => id == &bnd.id,
                ExternalTargetRef::CadGroup(g) => bnd.resolved_file_group() == *g,
                _ => false,
            };
            if is_direct || matches_old_path(bnd.source_path.as_deref()) {
                if bnd.name == MISSING_EXTERNAL_GROUP_PLACEHOLDER {
                    let g = bnd.resolved_file_group().to_string();
                    if !placeholder_groups_to_reload.contains(&g) {
                        placeholder_groups_to_reload.push(g);
                    }
                }
                bnd.source_path = Some(new_path.clone());
                bnd.source_origin = Some(new_origin.clone());
                bnd.source_status = new_status;
                rebind_boundary_cold_source(
                    bnd,
                    &new_path,
                    hvxgrp_index.as_ref(),
                    dgn_index.as_ref(),
                );
            }
        }

        // If the relinked target was a missing external group placeholder and the new file
        // is an available `.hvxgrp` or `.dgn`, replace the placeholder with real cold layers.
        if !placeholder_groups_to_reload.is_empty()
            && new_status == ExternalLinkStatus::Available
            && (path_has_ext(&new_path, "hvxgrp") || path_has_ext(&new_path, "dgn"))
        {
            self.boundaries.retain(|b| {
                !(b.name == MISSING_EXTERNAL_GROUP_PLACEHOLDER
                    && placeholder_groups_to_reload
                        .iter()
                        .any(|g| g.as_str() == b.resolved_file_group()))
            });
            for old_group in &placeholder_groups_to_reload {
                let still_has_members = self
                    .boundaries
                    .iter()
                    .any(|b| b.resolved_file_group() == old_group.as_str());
                if !still_has_members {
                    self.cad_groups.retain(|g| g != old_group);
                }
            }
            if path_has_ext(&new_path, "hvxgrp") {
                let _ = self.open_hvxgrp_file_with_options(
                    new_path.clone(),
                    true,
                    Some(new_origin.clone()),
                );
            } else if path_has_ext(&new_path, "dgn") {
                let _ = self.open_dgn_file_cold(new_path.clone(), Some(new_origin.clone()));
            }
            self.sync_display_order();
        }

        let new_display = new_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("External Asset")
            .to_string();
        let mut updated_link = false;
        for link in &mut self.external_links {
            let is_direct =
                matches!(&target, ExternalTargetRef::ExternalLink(id) if id == &link.id);
            let is_same_old = matches!(&link.origin, AssetOrigin::External { abs_path, .. } if matches_old_path(Some(Path::new(abs_path))));
            if is_direct || is_same_old {
                link.origin = new_origin.clone();
                link.display_name = new_display.clone();
                self.external_link_statuses
                    .insert(link.id.clone(), new_status);
                updated_link = true;
            }
        }
        if !updated_link {
            self.register_external_link_if_needed(&new_origin, &new_display, None);
        }

        self.status_message = format!("Relinked external file to '{}'.", new_path.display());
        self.last_error = None;
        self.mark_project_dirty();
        Ok(())
    }

    /// Save design file bytes (`.dgn` etc.) through 3-layer safe write protection via background worker:
    /// - Immediately rejects Read-Only `[External]` assets with `IoError::ReadOnlyExternalAsset`
    ///   and opens `readonly_save_modal` (offering Import into Project or Unlock Edit In-Place).
    /// - Passes tracked `FileFingerprint` so external modifications trigger `dgn_conflict_modal`.
    pub fn dispatch_save_design_bytes(
        &mut self,
        layer_id: Option<String>,
        target_path: PathBuf,
        bytes: Vec<u8>,
    ) -> Result<(), AppError> {
        let source_origin = self.lookup_origin_for_save(layer_id.as_deref(), &target_path);
        if matches!(
            source_origin,
            Some(AssetOrigin::External {
                writable_unlocked: false,
                ..
            })
        ) {
            let err = IoError::ReadOnlyExternalAsset {
                path: target_path.clone(),
            };
            self.readonly_save_modal = Some(ReadOnlySaveModalState {
                layer_id,
                path: target_path,
                pending_bytes: bytes,
                message: err.to_string(),
            });
            self.status_message = err.to_string();
            return Err(AppError::Io(err));
        }

        let expected_fingerprint = self.loaded_file_fingerprints.get(&target_path).cloned();
        let backup_dir = self
            .project_dir
            .as_ref()
            .map(|root| root.join(HAVEX_INTERNAL_DIR).join(PROJECT_BACKUPS_DIR));
        let refresh_project_root = self
            .project_dir
            .as_ref()
            .map(|root| (root.clone(), self.project_mode));
        let label = format!(
            "Save {}",
            target_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("design")
        );
        let status = self.worker.submit(
            label,
            JobRequest::SaveDesignBytes {
                layer_id,
                target_path,
                bytes,
                source_origin,
                backup_dir,
                max_backups: DEFAULT_MAX_BACKUPS,
                expected_fingerprint,
                new_internal_origin: None,
                refresh_project_root,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Trigger a protected save for a CAD layer's backing `.dgn` file.
    pub fn dispatch_save_dgn_layer_file(&mut self, boundary_id: &str) -> Result<(), AppError> {
        let bnd = self
            .boundaries
            .iter()
            .find(|b| b.id == boundary_id)
            .ok_or_else(|| AppError::LayerNotFound(boundary_id.to_string()))?;
        let path = bnd.source_path.clone().ok_or_else(|| {
            AppError::InvalidParameter("selected CAD layer has no source file path".to_string())
        })?;
        let bytes = std::fs::read(&path).map_err(IoError::from)?;
        self.dispatch_save_design_bytes(Some(boundary_id.to_string()), path, bytes)
    }

    /// From the Read-Only External Save modal, transition to "Import / Save As into Project...".
    pub fn resolve_readonly_save_import_into_project(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.readonly_save_modal.take() else {
            return Ok(());
        };
        let target = self
            .find_target_for_path(modal.layer_id.as_deref(), &modal.path)
            .ok_or_else(|| {
                AppError::InvalidParameter("could not locate external asset to import".to_string())
            })?;
        self.open_adopt_asset_modal(target)
    }

    /// From the Read-Only External Save modal, transition to the explicit Unlock confirmation modal.
    pub fn resolve_readonly_save_unlock(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.readonly_save_modal.take() else {
            return Ok(());
        };
        let target = self
            .find_target_for_path(modal.layer_id.as_deref(), &modal.path)
            .ok_or_else(|| {
                AppError::InvalidParameter("could not locate external asset to unlock".to_string())
            })?;
        self.request_toggle_unlock_external(target)
    }

    /// Conflict Choice 1: Reload from Disk — discard pending bytes and refresh disk fingerprint/data.
    pub fn resolve_dgn_conflict_reload(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.dgn_conflict_modal.take() else {
            return Ok(());
        };
        let path = modal.path;
        if path.is_file() {
            let fp = compute_file_fingerprint(&path)?;
            self.loaded_file_fingerprints.insert(path.clone(), fp);
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("dgn"))
            {
                let key = normalize_path_key(&path);
                let matching_ids: Vec<(String, String)> = self
                    .boundaries
                    .iter()
                    .filter(|b| {
                        b.source_path
                            .as_deref()
                            .is_some_and(|p| normalize_path_key(p) == key)
                    })
                    .map(|b| (b.id.clone(), b.name.clone()))
                    .collect();
                if !matching_ids.is_empty() {
                    if let Ok(index) = index_dgn_file(&path) {
                        let by_upper: std::collections::HashMap<String, DgnLayerIndex> = index
                            .layers
                            .into_iter()
                            .map(|l| (l.summary.name.trim().to_ascii_uppercase(), l))
                            .collect();
                        for (bid, bname) in matching_ids {
                            if let Some(layer_idx) =
                                by_upper.get(&bname.trim().to_ascii_uppercase())
                            {
                                if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == bid)
                                {
                                    let was_loaded = bnd.raw_data.is_some();
                                    bnd.cold_source = Some(DgnColdSource {
                                        path: path.clone(),
                                        origin: index.origin,
                                        layer_name: layer_idx.summary.name.clone(),
                                        records: layer_idx.records.clone(),
                                        summary: layer_idx.summary.clone(),
                                        total_record_bytes: layer_idx.total_record_bytes,
                                    });
                                    bnd.raw_data = None;
                                    if was_loaded {
                                        let _ = self.hydrate_cad_layer(&bid);
                                        let _ = self.sync_boundary_layer(&bid);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        self.status_message = format!(
            "Reloaded '{}' from disk; pending conflicting write discarded.",
            path.display()
        );
        self.last_error = None;
        Ok(())
    }

    /// Conflict Choice 2: Overwrite (Create Backup First) — bypasses expected fingerprint check
    /// while forcing a rolling backup before atomic rename.
    pub fn resolve_dgn_conflict_overwrite_with_backup(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.dgn_conflict_modal.take() else {
            return Ok(());
        };
        let backup_dir = self
            .project_dir
            .as_ref()
            .map(|root| root.join(HAVEX_INTERNAL_DIR).join(PROJECT_BACKUPS_DIR))
            .unwrap_or_else(|| {
                modal
                    .path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(HAVEX_INTERNAL_DIR)
                    .join(PROJECT_BACKUPS_DIR)
            });
        let source_origin = self.lookup_origin_for_save(modal.layer_id.as_deref(), &modal.path);
        let refresh_project_root = self
            .project_dir
            .as_ref()
            .map(|root| (root.clone(), self.project_mode));
        let status = self.worker.submit(
            "Overwrite with Backup",
            JobRequest::SaveDesignBytes {
                layer_id: modal.layer_id,
                target_path: modal.path,
                bytes: modal.pending_bytes,
                source_origin,
                backup_dir: Some(backup_dir),
                max_backups: DEFAULT_MAX_BACKUPS,
                // Intentional: user explicitly confirmed overwriting despite external conflict.
                expected_fingerprint: None,
                new_internal_origin: None,
                refresh_project_root,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Conflict Choice 3: Save As Copy into `group/` — writes atomically to a non-conflicting
    /// file in `<project_root>/group/` without touching the conflicting file.
    pub fn resolve_dgn_conflict_save_copy_to_designs(&mut self) -> Result<(), AppError> {
        let Some(modal) = self.dgn_conflict_modal.take() else {
            return Ok(());
        };
        let group_dir = match self.project_dir.as_deref() {
            Some(root) => root.join(PROJECT_GROUP_DIR),
            None => modal
                .path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(PROJECT_GROUP_DIR),
        };
        let stem = modal
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("design");
        let ext = modal.path.extension().and_then(|s| s.to_str());
        let ts = current_unix_timestamp();
        let mut copy_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem}_copy_{ts}.{e}"),
            _ => format!("{stem}_copy_{ts}"),
        };
        let mut candidate = group_dir.join(&copy_name);
        let mut suffix = 1u32;
        while candidate.exists() {
            copy_name = match ext {
                Some(e) if !e.is_empty() => format!("{stem}_copy_{ts}_{suffix}.{e}"),
                _ => format!("{stem}_copy_{ts}_{suffix}"),
            };
            candidate = group_dir.join(&copy_name);
            suffix += 1;
        }

        let new_internal_origin = self.project_dir.as_ref().map(|_| AssetOrigin::Internal {
            rel_path: format!("{PROJECT_GROUP_DIR}/{copy_name}"),
        });
        let refresh_project_root = self
            .project_dir
            .as_ref()
            .map(|root| (root.clone(), self.project_mode));
        let status = self.worker.submit(
            format!("Save Copy to group/{copy_name}"),
            JobRequest::SaveDesignBytes {
                layer_id: modal.layer_id,
                target_path: candidate,
                bytes: modal.pending_bytes,
                source_origin: new_internal_origin.clone(),
                backup_dir: None,
                max_backups: DEFAULT_MAX_BACKUPS,
                // Intentional: always writes a brand-new non-conflicting copy file.
                expected_fingerprint: None,
                new_internal_origin,
                refresh_project_root,
            },
        );
        self.active_job = Some(status);
        Ok(())
    }

    /// Return the external link availability status for `link_id`.
    pub fn external_link_status(&self, link_id: &str) -> ExternalLinkStatus {
        self.external_link_statuses
            .get(link_id)
            .copied()
            .unwrap_or(ExternalLinkStatus::Available)
    }

    /// Resolve the current on-disk path for an `ExternalLinkMeta` entry (if available).
    pub fn resolve_external_link_path(&self, link: &ExternalLinkMeta) -> Option<PathBuf> {
        if let Some(ref root) = self.project_dir {
            if let Ok((resolved, status)) = resolve_asset_path(root, &link.origin) {
                if status == ExternalLinkStatus::Available {
                    return Some(resolved);
                }
            }
        }
        match &link.origin {
            AssetOrigin::External { abs_path, .. } => {
                let p = PathBuf::from(abs_path);
                p.exists().then_some(p)
            }
            AssetOrigin::Internal { .. } => None,
        }
    }

    pub(super) fn track_loaded_file_fingerprint(&mut self, path: &Path) {
        if path.is_file() {
            if let Ok(fp) = compute_file_fingerprint(path) {
                self.loaded_file_fingerprints.insert(path.to_path_buf(), fp);
            }
        }
    }

    fn resolve_origin_status(&self, origin: &AssetOrigin) -> ExternalLinkStatus {
        if let Some(ref root) = self.project_dir {
            resolve_asset_path(root, origin)
                .map(|(_, st)| st)
                .unwrap_or(ExternalLinkStatus::Missing)
        } else {
            match origin {
                AssetOrigin::External { abs_path, .. } => {
                    if Path::new(abs_path).exists() {
                        ExternalLinkStatus::Available
                    } else {
                        ExternalLinkStatus::Missing
                    }
                }
                AssetOrigin::Internal { rel_path } => {
                    if Path::new(rel_path).exists() {
                        ExternalLinkStatus::Available
                    } else {
                        ExternalLinkStatus::Missing
                    }
                }
            }
        }
    }

    fn reclassify_loaded_sources_for_project(&mut self, project_root: &Path) {
        let mut to_register: Vec<(AssetOrigin, String, Option<String>)> = Vec::new();
        for surf in &mut self.surfaces {
            if let Some(ref p) = surf.source_path {
                let origin = classify_path_against_project_root(project_root, p);
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&surf.name)
                    .to_string();
                let sha = surf
                    .audit_recipe
                    .as_ref()
                    .and_then(|r| r.source_sha256.clone());
                to_register.push((origin.clone(), name, sha));
                surf.source_origin = Some(origin);
            }
        }
        for bnd in &mut self.boundaries {
            if let Some(ref p) = bnd.source_path {
                let origin = classify_path_against_project_root(project_root, p);
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&bnd.name)
                    .to_string();
                let sha = bnd
                    .audit_recipe
                    .as_ref()
                    .and_then(|r| r.source_sha256.clone());
                to_register.push((origin.clone(), name, sha));
                bnd.source_origin = Some(origin);
            }
        }
        for (origin, name, sha) in to_register {
            self.register_external_link_if_needed(&origin, &name, sha);
        }
    }

    pub(super) fn refresh_layer_source_statuses(&mut self) {
        let Some(ref root) = self.project_dir else {
            return;
        };
        for surf in &mut self.surfaces {
            if let Some(ref origin) = surf.source_origin {
                surf.source_status = resolve_asset_path(root, origin)
                    .map(|(_, st)| st)
                    .unwrap_or(ExternalLinkStatus::Missing);
            }
        }
        for bnd in &mut self.boundaries {
            if let Some(ref origin) = bnd.source_origin {
                bnd.source_status = resolve_asset_path(root, origin)
                    .map(|(_, st)| st)
                    .unwrap_or(ExternalLinkStatus::Missing);
            }
        }
    }

    fn resolve_target_source_path(&self, target: &ExternalTargetRef) -> Option<PathBuf> {
        match target {
            ExternalTargetRef::Surface(id) => {
                self.surfaces
                    .iter()
                    .find(|s| s.id == *id)
                    .and_then(|s| match &s.source_origin {
                        Some(AssetOrigin::External { abs_path, .. }) => {
                            Some(PathBuf::from(abs_path))
                        }
                        _ => s.source_path.clone(),
                    })
            }
            ExternalTargetRef::Boundary(id) => self
                .boundaries
                .iter()
                .find(|b| b.id == *id)
                .and_then(|b| match &b.source_origin {
                    Some(AssetOrigin::External { abs_path, .. }) => Some(PathBuf::from(abs_path)),
                    _ => b.source_path.clone(),
                }),
            ExternalTargetRef::CadGroup(group) => self
                .boundaries
                .iter()
                .find(|b| b.resolved_file_group() == *group && b.is_external())
                .and_then(|b| match &b.source_origin {
                    Some(AssetOrigin::External { abs_path, .. }) => Some(PathBuf::from(abs_path)),
                    _ => b.source_path.clone(),
                }),
            ExternalTargetRef::ExternalLink(link_id) => self
                .external_links
                .iter()
                .find(|l| l.id == *link_id)
                .and_then(|l| match &l.origin {
                    AssetOrigin::External { abs_path, .. } => Some(PathBuf::from(abs_path)),
                    AssetOrigin::Internal { .. } => None,
                }),
        }
    }

    fn inspect_external_target(
        &self,
        target: &ExternalTargetRef,
    ) -> Option<(bool, String, PathBuf)> {
        match target {
            ExternalTargetRef::Surface(id) => {
                let s = self.surfaces.iter().find(|s| s.id == *id)?;
                if let Some(AssetOrigin::External {
                    abs_path,
                    writable_unlocked,
                    ..
                }) = &s.source_origin
                {
                    Some((*writable_unlocked, s.name.clone(), PathBuf::from(abs_path)))
                } else {
                    None
                }
            }
            ExternalTargetRef::Boundary(id) => {
                let b = self.boundaries.iter().find(|b| b.id == *id)?;
                if let Some(AssetOrigin::External {
                    abs_path,
                    writable_unlocked,
                    ..
                }) = &b.source_origin
                {
                    Some((*writable_unlocked, b.name.clone(), PathBuf::from(abs_path)))
                } else {
                    None
                }
            }
            ExternalTargetRef::CadGroup(group) => {
                let b = self
                    .boundaries
                    .iter()
                    .find(|b| b.resolved_file_group() == *group && b.is_external())?;
                if let Some(AssetOrigin::External {
                    abs_path,
                    writable_unlocked,
                    ..
                }) = &b.source_origin
                {
                    Some((*writable_unlocked, group.clone(), PathBuf::from(abs_path)))
                } else {
                    None
                }
            }
            ExternalTargetRef::ExternalLink(link_id) => {
                let l = self.external_links.iter().find(|l| l.id == *link_id)?;
                if let AssetOrigin::External {
                    abs_path,
                    writable_unlocked,
                    ..
                } = &l.origin
                {
                    Some((
                        *writable_unlocked,
                        l.display_name.clone(),
                        PathBuf::from(abs_path),
                    ))
                } else {
                    None
                }
            }
        }
    }

    fn set_external_writable_unlocked(
        &mut self,
        target: &ExternalTargetRef,
        abs_path: &Path,
        unlocked: bool,
    ) {
        let key = normalize_path_key(abs_path);
        for surf in &mut self.surfaces {
            let direct = matches!(target, ExternalTargetRef::Surface(id) if id == &surf.id);
            if let Some(AssetOrigin::External {
                abs_path: p,
                writable_unlocked,
                ..
            }) = &mut surf.source_origin
            {
                if direct || normalize_path_key(Path::new(p)) == key {
                    *writable_unlocked = unlocked;
                }
            }
        }
        for bnd in &mut self.boundaries {
            let direct = match target {
                ExternalTargetRef::Boundary(id) => id == &bnd.id,
                ExternalTargetRef::CadGroup(g) => bnd.resolved_file_group() == *g,
                _ => false,
            };
            if let Some(AssetOrigin::External {
                abs_path: p,
                writable_unlocked,
                ..
            }) = &mut bnd.source_origin
            {
                if direct || normalize_path_key(Path::new(p)) == key {
                    *writable_unlocked = unlocked;
                }
            }
        }
        for link in &mut self.external_links {
            let direct = matches!(target, ExternalTargetRef::ExternalLink(id) if id == &link.id);
            if let AssetOrigin::External {
                abs_path: p,
                writable_unlocked,
                ..
            } = &mut link.origin
            {
                if direct || normalize_path_key(Path::new(p)) == key {
                    *writable_unlocked = unlocked;
                }
            }
        }
    }

    pub(super) fn apply_adopted_origin_to_target(
        &mut self,
        target: &ExternalTargetRef,
        old_source_path: &Path,
        new_origin: &AssetOrigin,
        new_abs_path: &Path,
    ) {
        let old_key = normalize_path_key(old_source_path);
        let matches_old =
            |p: Option<&Path>| -> bool { p.is_some_and(|cur| normalize_path_key(cur) == old_key) };

        for surf in &mut self.surfaces {
            let direct = matches!(target, ExternalTargetRef::Surface(id) if id == &surf.id);
            if direct || matches_old(surf.source_path.as_deref()) {
                surf.source_origin = Some(new_origin.clone());
                surf.source_path = Some(new_abs_path.to_path_buf());
                surf.source_status = ExternalLinkStatus::Available;
            }
        }
        let hvxgrp_index = if path_has_ext(new_abs_path, "hvxgrp") {
            inspect_hvxgrp_file(new_abs_path).ok()
        } else {
            None
        };
        let new_hvxgrp_group_name = if path_has_ext(new_abs_path, "hvxgrp") {
            Some(group_display_name_from_path(new_abs_path))
        } else {
            None
        };
        let mut renamed_from: Vec<String> = Vec::new();
        for bnd in &mut self.boundaries {
            let direct = match target {
                ExternalTargetRef::Boundary(id) => id == &bnd.id,
                ExternalTargetRef::CadGroup(g) => bnd.resolved_file_group() == *g,
                _ => false,
            };
            if direct || matches_old(bnd.source_path.as_deref()) {
                let prev_group = bnd.resolved_file_group().to_string();
                bnd.source_origin = Some(new_origin.clone());
                bnd.source_path = Some(new_abs_path.to_path_buf());
                bnd.source_status = ExternalLinkStatus::Available;
                rebind_boundary_cold_source(bnd, new_abs_path, hvxgrp_index.as_ref(), None);
                if let Some(ref new_g) = new_hvxgrp_group_name {
                    bnd.file_group_name = Some(new_g.clone());
                    if prev_group != *new_g && !renamed_from.contains(&prev_group) {
                        renamed_from.push(prev_group);
                    }
                }
            }
        }
        if let Some(ref new_g) = new_hvxgrp_group_name {
            for old_g in &renamed_from {
                for g in &mut self.cad_groups {
                    if g == old_g {
                        *g = new_g.clone();
                    }
                }
                if matches!(
                    &self.selected_tree_item,
                    Some(SelectedTreeItem::CadFile(g)) if g == old_g
                ) {
                    self.selected_tree_item = Some(SelectedTreeItem::CadFile(new_g.clone()));
                }
            }
            self.ensure_cad_group(new_g);
            self.dedup_cad_groups();
        }

        // Remove adopted entry from `external_links` since `external_links` must only hold External items.
        self.external_links.retain(|link| {
            let is_direct = matches!(target, ExternalTargetRef::ExternalLink(id) if id == &link.id);
            let is_same_old = matches!(&link.origin, AssetOrigin::External { abs_path, .. } if normalize_path_key(Path::new(abs_path)) == old_key);
            if is_direct || is_same_old {
                self.external_link_statuses.remove(&link.id);
                false
            } else {
                matches!(link.origin, AssetOrigin::External { .. })
            }
        });
    }

    pub(super) fn dedup_cad_groups(&mut self) {
        let mut seen = Vec::with_capacity(self.cad_groups.len());
        self.cad_groups.retain(|g| {
            if seen.iter().any(|s: &String| s == g) {
                false
            } else {
                seen.push(g.clone());
                true
            }
        });
    }

    pub(super) fn apply_layer_internal_copy(
        &mut self,
        layer_id: &str,
        new_abs_path: &Path,
        new_origin: &AssetOrigin,
    ) {
        let hvxgrp_index = if path_has_ext(new_abs_path, "hvxgrp") {
            inspect_hvxgrp_file(new_abs_path).ok()
        } else {
            None
        };
        if let Some(bnd) = self.boundaries.iter_mut().find(|b| b.id == layer_id) {
            bnd.source_path = Some(new_abs_path.to_path_buf());
            bnd.source_origin = Some(new_origin.clone());
            bnd.source_status = ExternalLinkStatus::Available;
            rebind_boundary_cold_source(bnd, new_abs_path, hvxgrp_index.as_ref(), None);
        } else if let Some(surf) = self.surfaces.iter_mut().find(|s| s.id == layer_id) {
            surf.source_path = Some(new_abs_path.to_path_buf());
            surf.source_origin = Some(new_origin.clone());
            surf.source_status = ExternalLinkStatus::Available;
        }
    }

    fn lookup_origin_for_save(
        &self,
        layer_id: Option<&str>,
        target_path: &Path,
    ) -> Option<AssetOrigin> {
        if let Some(lid) = layer_id {
            if let Some(b) = self.boundaries.iter().find(|b| b.id == lid) {
                if b.source_origin.is_some() {
                    return b.source_origin.clone();
                }
            }
            if let Some(s) = self.surfaces.iter().find(|s| s.id == lid) {
                if s.source_origin.is_some() {
                    return s.source_origin.clone();
                }
            }
        }
        let key = normalize_path_key(target_path);
        for b in &self.boundaries {
            if b.source_path
                .as_deref()
                .is_some_and(|p| normalize_path_key(p) == key)
                && b.source_origin.is_some()
            {
                return b.source_origin.clone();
            }
        }
        for s in &self.surfaces {
            if s.source_path
                .as_deref()
                .is_some_and(|p| normalize_path_key(p) == key)
                && s.source_origin.is_some()
            {
                return s.source_origin.clone();
            }
        }
        for link in &self.external_links {
            if let AssetOrigin::External { abs_path, .. } = &link.origin {
                if normalize_path_key(Path::new(abs_path)) == key {
                    return Some(link.origin.clone());
                }
            }
        }
        self.classify_source_origin(target_path)
    }

    fn find_target_for_path(
        &self,
        layer_id: Option<&str>,
        path: &Path,
    ) -> Option<ExternalTargetRef> {
        if let Some(lid) = layer_id {
            if self.boundaries.iter().any(|b| b.id == lid) {
                return Some(ExternalTargetRef::Boundary(lid.to_string()));
            }
            if self.surfaces.iter().any(|s| s.id == lid) {
                return Some(ExternalTargetRef::Surface(lid.to_string()));
            }
        }
        let key = normalize_path_key(path);
        if let Some(b) = self.boundaries.iter().find(|b| {
            b.source_path
                .as_deref()
                .is_some_and(|p| normalize_path_key(p) == key)
        }) {
            return Some(ExternalTargetRef::Boundary(b.id.clone()));
        }
        if let Some(s) = self.surfaces.iter().find(|s| {
            s.source_path
                .as_deref()
                .is_some_and(|p| normalize_path_key(p) == key)
        }) {
            return Some(ExternalTargetRef::Surface(s.id.clone()));
        }
        if let Some(link) = self.external_links.iter().find(|l| {
            matches!(&l.origin, AssetOrigin::External { abs_path, .. } if normalize_path_key(Path::new(abs_path)) == key)
        }) {
            return Some(ExternalTargetRef::ExternalLink(link.id.clone()));
        }
        None
    }
}
