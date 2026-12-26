//! Dockable Project Explorer panel (Project Storage v2 & MineScape Sidecar).
//!
//! Displays:
//! - Physical workspace folder tree (`designs/`, `imports/`, `exports/`, `reports/`, plus
//!   MineScape folders like `autocad/`, `data/`, `excel/` in `MinescapeSidecar` mode) with
//!   virtualized row rendering (`show_rows`) so folders with 1,800+ `.dgn` files stay 60 FPS.
//! - Real-time filename search/filter and non-blocking **Refresh**.
//! - Separate **`External Links`** section showing available and `[Missing]` external links
//!   with double-click open and right-click management actions.

use crate::state::AppState;
use crate::worker::ExternalTargetRef;
use egui::{Color32, RichText, Sense, Vec2 as EguiVec2};
use havex_domain::{AssetOrigin, ExternalLinkStatus, ProjectMode};
use havex_io::{ProjectFsEntry, TrashItemKind};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Actions emitted by the Project Explorer panel to be executed by the app shell.
#[derive(Debug, Default)]
pub struct ProjectExplorerAction {
    pub open_project: bool,
    pub refresh_workspace: bool,
    pub open_file: Option<PathBuf>,
    pub convert_dgn_to_hvxgrp: Option<PathBuf>,
    pub adopt_external_target: Option<ExternalTargetRef>,
    pub toggle_unlock_external_target: Option<ExternalTargetRef>,
    pub relink_external_target: Option<ExternalTargetRef>,
    pub restore_trash_id: Option<String>,
    pub purge_trash_id: Option<String>,
    pub empty_trash: bool,
    pub manage_metadata_layer_id: Option<String>,
}

fn trash_kind_label_and_color(kind: TrashItemKind) -> (&'static str, Color32) {
    match kind {
        TrashItemKind::CadLayer => ("CAD Layer", Color32::from_rgb(110, 210, 175)),
        TrashItemKind::Surface => ("Surface", Color32::from_rgb(235, 168, 92)),
        TrashItemKind::CadGroupFile => ("CAD Group", Color32::from_rgb(108, 188, 250)),
        TrashItemKind::SurfaceGroupFile => ("Surface Group", Color32::from_rgb(235, 192, 92)),
    }
}

/// Flattened visible row for O(visible) virtualized rendering inside `ScrollArea::show_rows`.
struct FlatTreeRow<'a> {
    depth: usize,
    entry: &'a ProjectFsEntry,
    is_open: bool,
    child_file_count: usize,
}

fn count_files_recursive(entry: &ProjectFsEntry) -> usize {
    if !entry.is_dir {
        return 1;
    }
    entry.children.iter().map(count_files_recursive).sum()
}

fn entry_matches_query(entry: &ProjectFsEntry, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if entry.name.to_ascii_lowercase().contains(query_lower)
        || entry.rel_path.to_ascii_lowercase().contains(query_lower)
    {
        return true;
    }
    if entry.is_dir {
        return entry
            .children
            .iter()
            .any(|child| entry_matches_query(child, query_lower));
    }
    false
}

fn collect_visible_rows<'a>(
    entries: &'a [ProjectFsEntry],
    depth: usize,
    query_lower: &str,
    expanded_dirs: &BTreeSet<String>,
    out: &mut Vec<FlatTreeRow<'a>>,
    matched_files: &mut usize,
) {
    for entry in entries {
        if !entry_matches_query(entry, query_lower) {
            continue;
        }
        if entry.is_dir {
            let is_open = !query_lower.is_empty() || expanded_dirs.contains(&entry.rel_path);
            let child_file_count = count_files_recursive(entry);
            out.push(FlatTreeRow {
                depth,
                entry,
                is_open,
                child_file_count,
            });
            if is_open {
                collect_visible_rows(
                    &entry.children,
                    depth + 1,
                    query_lower,
                    expanded_dirs,
                    out,
                    matched_files,
                );
            }
        } else {
            *matched_files += 1;
            out.push(FlatTreeRow {
                depth,
                entry,
                is_open: false,
                child_file_count: 0,
            });
        }
    }
}

fn format_size_compact(bytes: u64) -> String {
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
}

fn extension_tag_and_color(name: &str) -> (&'static str, Color32) {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("hvxgrp") => ("HVX", Color32::from_rgb(110, 210, 175)),
        Some("hvxsfc") => ("SFC", Color32::from_rgb(235, 168, 92)),
        Some("dgn") => ("DGN", Color32::from_rgb(108, 188, 250)),
        Some("dxf") => ("DXF", Color32::from_rgb(120, 212, 162)),
        Some("dat") => ("DAT", Color32::from_rgb(235, 192, 92)),
        Some("csv") => ("CSV", Color32::from_rgb(218, 152, 232)),
        Some("xlsx" | "xls") => ("XLS", Color32::from_rgb(112, 200, 130)),
        _ => ("FILE", crate::theme::TEXT_MUTED),
    }
}

/// Render the dockable Project Explorer panel.
pub fn show_project_explorer(ui: &mut egui::Ui, state: &mut AppState) -> ProjectExplorerAction {
    let mut action = ProjectExplorerAction::default();
    let busy = state.worker.is_busy();
    let font_data = crate::theme::SIZE_DATA;

    // -------------------------------------------------------------------------
    // Header: Mode badge + project title + Refresh / Open Project
    // -------------------------------------------------------------------------
    ui.horizontal_wrapped(|ui| {
        if let Some(ref root) = state.project_dir {
            let (badge_text, badge_color) = match state.project_mode {
                ProjectMode::Native => ("Native", Color32::from_rgb(110, 195, 145)),
                ProjectMode::MinescapeSidecar => {
                    ("MineScape Sidecar", Color32::from_rgb(95, 195, 225))
                }
            };
            ui.label(
                crate::theme::text_ui_medium(format!("[{badge_text}]"), crate::theme::SIZE_MICRO)
                    .color(badge_color),
            );
            if state.is_legacy_v1_project {
                ui.label(
                    crate::theme::text_ui_medium("[v1 Legacy]", crate::theme::SIZE_MICRO)
                        .color(Color32::from_rgb(245, 185, 75)),
                );
            }
            let mut hover = format!("Project root: {}", root.display());
            if let Some(ref desc) = state.minescape_description {
                if !desc.trim().is_empty() {
                    hover.push_str(&format!("\nDescription: {desc}"));
                }
            }
            if let Some([ox, oy, oz]) = state.project_origin {
                hover.push_str(&format!("\nOrigin: E={ox:.3}, N={oy:.3}, Z={oz:.3}"));
            }
            ui.label(
                crate::theme::text_ui_medium(&state.project_name, crate::theme::SIZE_UI)
                    .color(crate::theme::TEXT_PRIMARY),
            )
            .on_hover_text(hover);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!busy, egui::Button::new("Refresh").small())
                    .on_hover_text("Rescan project folder and external link statuses")
                    .clicked()
                {
                    action.refresh_workspace = true;
                }
            });
        } else {
            ui.label(
                crate::theme::text_ui_medium("[Standalone]", crate::theme::SIZE_MICRO)
                    .color(crate::theme::TEXT_SECONDARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!busy, egui::Button::new("Open Project...").small())
                    .on_hover_text("Open a Havex v2, legacy .havex, or MineScape project folder")
                    .clicked()
                {
                    action.open_project = true;
                }
            });
        }
    });

    // Search / Filter bar
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let clear_w = if state.project_explorer_search.is_empty() {
            0.0
        } else {
            24.0
        };
        let input_w = (ui.available_width() - clear_w).max(80.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.project_explorer_search)
                .desired_width(input_w)
                .hint_text("Filter files (e.g. pit8, .dgn)..."),
        );
        if !state.project_explorer_search.is_empty() && ui.small_button("×").clicked() {
            state.project_explorer_search.clear();
        }
    });
    ui.separator();

    // Persistent expanded directory set stored in egui memory (keyed by project root).
    let expanded_id = ui.make_persistent_id((
        "havex_project_explorer_expanded_dirs",
        state.tree_collapse_generation,
    ));
    let mut expanded_dirs: BTreeSet<String> = ui.ctx().data_mut(|d| {
        d.get_persisted_mut_or_default::<BTreeSet<String>>(expanded_id)
            .clone()
    });

    let available_h = ui.available_height().max(120.0);
    let splitter_h = 8.0_f32;
    let min_pane_h = 64.0_f32.min((available_h - splitter_h) * 0.4).max(32.0);
    let max_tree_h = (available_h - splitter_h - min_pane_h).max(min_pane_h);

    let split_id = ui.make_persistent_id("project_explorer_split_ratio");
    let split_ratio = ui
        .ctx()
        .data_mut(|d| *d.get_persisted_mut_or(split_id, 0.70_f32));
    let tree_h = (available_h * split_ratio).clamp(min_pane_h, max_tree_h);

    // -------------------------------------------------------------------------
    // Upper Pane: Physical Project Folder Tree (virtualized rows)
    // -------------------------------------------------------------------------
    let query_lower = state.project_explorer_search.trim().to_ascii_lowercase();
    let mut toggle_dir: Option<String> = None;

    if let Some(project_root) = state.project_dir.clone() {
        let mut flat_rows: Vec<FlatTreeRow<'_>> = Vec::new();
        let mut matched_files = 0usize;
        collect_visible_rows(
            &state.workspace_entries,
            0,
            &query_lower,
            &expanded_dirs,
            &mut flat_rows,
            &mut matched_files,
        );

        let header_h = if !query_lower.is_empty() { 18.0 } else { 0.0 };
        if !query_lower.is_empty() {
            ui.label(
                crate::theme::text_mono(
                    format!("{matched_files} matching file(s)"),
                    crate::theme::SIZE_MICRO,
                )
                .color(crate::theme::TEXT_SECONDARY),
            );
        }

        let scroll_h = (tree_h - header_h).max(40.0);
        let row_height = (font_data + 6.0).max(18.0);

        if state.workspace_entries.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("project_explorer_empty_scroll")
                .min_scrolled_height(scroll_h)
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.weak("No workspace files yet.");
                    ui.small(
                        "Folders (group/, surface/, imports/, exports/, reports/) are created on-demand.",
                    );
                });
        } else if flat_rows.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("project_explorer_nomatch_scroll")
                .min_scrolled_height(scroll_h)
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.weak("No files match the current filter.");
                });
        } else {
            let active_edit_hvxgrp: Option<(String, PathBuf)> =
                state.active_edit_layer_id().and_then(|lid| {
                    let layer = state.boundaries.iter().find(|b| b.id == lid)?;
                    let src = layer.source_path.clone()?;
                    Some((lid.to_string(), src))
                });
            let project_mode = state.project_mode;

            egui::ScrollArea::both()
                .id_salt("project_explorer_tree_scroll")
                .min_scrolled_height(scroll_h)
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show_rows(ui, row_height, flat_rows.len(), |ui, row_range| {
                    ui.spacing_mut().item_spacing = EguiVec2::new(4.0, 2.0);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);

                    for idx in row_range {
                        let row = &flat_rows[idx];
                        let entry = row.entry;
                        let indent_px = (row.depth as f32) * 14.0;
                        let is_selected = state.selected_workspace_path.as_deref()
                            == Some(entry.rel_path.as_str());

                        ui.push_id(&entry.rel_path, |ui| {
                            ui.horizontal(|ui| {
                                if indent_px > 0.0 {
                                    ui.add_space(indent_px);
                                }
                                if entry.is_dir {
                                    let arrow = if row.is_open { "▾" } else { "▸" };
                                    if ui.small_button(arrow).clicked() {
                                        toggle_dir = Some(entry.rel_path.clone());
                                    }
                                    let lbl = ui
                                        .selectable_label(
                                            is_selected,
                                            crate::theme::text_ui_medium(
                                                format!("{}/", entry.name),
                                                crate::theme::SIZE_UI,
                                            ),
                                        )
                                        .on_hover_text(&entry.rel_path);
                                    if lbl.clicked() {
                                        state.selected_workspace_path =
                                            Some(entry.rel_path.clone());
                                        toggle_dir = Some(entry.rel_path.clone());
                                    }
                                    ui.label(
                                        crate::theme::text_mono(
                                            format!("({})", row.child_file_count),
                                            crate::theme::SIZE_MICRO,
                                        )
                                        .color(crate::theme::TEXT_MUTED),
                                    );
                                } else {
                                    let (tag, tag_color) = extension_tag_and_color(&entry.name);
                                    ui.label(
                                        crate::theme::text_mono(tag, crate::theme::SIZE_MICRO)
                                            .color(tag_color),
                                    );
                                    let full_path = project_root.join(&entry.rel_path);
                                    let hover = match entry.size_bytes {
                                        Some(sz) => format!(
                                            "{} ({})\nDouble-click to open/load into viewport",
                                            entry.rel_path,
                                            format_size_compact(sz)
                                        ),
                                        None => format!(
                                            "{}\nDouble-click to open/load into viewport",
                                            entry.rel_path
                                        ),
                                    };
                                    let resp = ui
                                        .selectable_label(
                                            is_selected,
                                            crate::theme::text_mono(&entry.name, font_data),
                                        )
                                        .on_hover_text(hover);
                                    if resp.clicked() {
                                        state.selected_workspace_path =
                                            Some(entry.rel_path.clone());
                                    }
                                    if resp.double_clicked() && !busy {
                                        action.open_file = Some(full_path.clone());
                                    }
                                    let is_native_project_dgn =
                                        project_mode == ProjectMode::Native
                                            && full_path
                                                .extension()
                                                .and_then(|e| e.to_str())
                                                .is_some_and(|e| e.eq_ignore_ascii_case("dgn"));
                                    let is_hvxgrp_file = full_path
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .is_some_and(|e| e.eq_ignore_ascii_case("hvxgrp"));
                                    let active_edit_in_this_hvxgrp = if is_hvxgrp_file {
                                        active_edit_hvxgrp.as_ref().and_then(|(lid, src)| {
                                            if src == &full_path {
                                                Some(lid.clone())
                                            } else {
                                                None
                                            }
                                        })
                                    } else {
                                        None
                                    };
                                    resp.context_menu(|ui| {
                                        if ui
                                            .add_enabled(
                                                !busy,
                                                egui::Button::new("Open / Load to Viewport"),
                                            )
                                            .clicked()
                                        {
                                            action.open_file = Some(full_path.clone());
                                            ui.close();
                                        }
                                        if is_hvxgrp_file {
                                            ui.separator();
                                            let can_manage =
                                                !busy && active_edit_in_this_hvxgrp.is_some();
                                            if ui
                                                .add_enabled(
                                                    can_manage,
                                                    egui::Button::new("Manage Metadata..."),
                                                )
                                                .on_disabled_hover_text(
                                                    "Start an Edit Session on a layer in this .hvxgrp to manage metadata",
                                                )
                                                .clicked()
                                            {
                                                action.manage_metadata_layer_id =
                                                    active_edit_in_this_hvxgrp.clone();
                                                ui.close();
                                            }
                                        }
                                        if is_native_project_dgn {
                                            ui.separator();
                                            if ui
                                                .add_enabled(
                                                    !busy,
                                                    egui::Button::new(
                                                        "Convert to Havex (.hvxgrp)...",
                                                    ),
                                                )
                                                .on_hover_text(
                                                    "Convert this .dgn into a compressed .hvxgrp and delete the old .dgn",
                                                )
                                                .clicked()
                                            {
                                                action.convert_dgn_to_hvxgrp =
                                                    Some(full_path.clone());
                                                ui.close();
                                            }
                                        }
                                    });
                                    if let Some(sz) = entry.size_bytes {
                                        ui.label(
                                            crate::theme::text_mono(
                                                format_size_compact(sz),
                                                crate::theme::SIZE_MICRO,
                                            )
                                            .color(crate::theme::TEXT_MUTED),
                                        );
                                    }
                                }
                            });
                        });
                    }
                });
        }
    } else {
        egui::ScrollArea::vertical()
            .id_salt("project_explorer_standalone_scroll")
            .min_scrolled_height(tree_h)
            .max_height(tree_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(8.0);
                ui.weak("Standalone Mode — no project folder open.");
                ui.small("Use File -> Open Project... to open a Havex or MineScape project folder, or drag-and-drop .dgn/.dxf files directly.");
            });
    }

    if let Some(dir_rel) = toggle_dir {
        if !expanded_dirs.remove(&dir_rel) {
            expanded_dirs.insert(dir_rel);
        }
        ui.ctx()
            .data_mut(|d| d.insert_persisted(expanded_id, expanded_dirs));
    }

    // -------------------------------------------------------------------------
    // Interactive horizontal splitter between Folder Tree and External Links
    // -------------------------------------------------------------------------
    let (splitter_rect, splitter_resp) = ui.allocate_exact_size(
        EguiVec2::new(ui.available_width(), splitter_h),
        Sense::click_and_drag(),
    );
    if splitter_resp.hovered() || splitter_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if splitter_resp.dragged() {
        let new_tree_h = (tree_h + splitter_resp.drag_delta().y).clamp(min_pane_h, max_tree_h);
        let new_ratio = (new_tree_h / available_h).clamp(0.15, 0.88);
        ui.ctx()
            .data_mut(|d| d.insert_persisted(split_id, new_ratio));
    } else if splitter_resp.double_clicked() {
        ui.ctx()
            .data_mut(|d| d.insert_persisted(split_id, 0.70_f32));
    }
    if ui.is_rect_visible(splitter_rect) {
        let y = splitter_rect.center().y;
        let line_color = if splitter_resp.dragged() {
            ui.visuals().selection.stroke.color
        } else if splitter_resp.hovered() {
            ui.visuals().widgets.hovered.fg_stroke.color
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        let painter = ui.painter();
        painter.line_segment(
            [
                egui::pos2(splitter_rect.left(), y),
                egui::pos2(splitter_rect.right(), y),
            ],
            egui::Stroke::new(1.0, line_color),
        );
    }

    // -------------------------------------------------------------------------
    // Lower Section: External Links
    // -------------------------------------------------------------------------
    let ext_links_snapshot: Vec<_> = state
        .external_links
        .iter()
        .filter(|link| matches!(link.origin, AssetOrigin::External { .. }))
        .filter(|link| {
            if query_lower.is_empty() {
                return true;
            }
            let path_matches = match &link.origin {
                AssetOrigin::External { abs_path, .. } => {
                    abs_path.to_ascii_lowercase().contains(&query_lower)
                }
                AssetOrigin::Internal { .. } => false,
            };
            link.display_name
                .to_ascii_lowercase()
                .contains(&query_lower)
                || path_matches
        })
        .cloned()
        .collect();

    ui.horizontal(|ui| {
        ui.label(
            crate::theme::text_ui_medium(
                format!("External Links ({})", state.external_links.len()),
                crate::theme::SIZE_UI,
            )
            .color(crate::theme::TEXT_PRIMARY),
        );
    });
    ui.add_space(2.0);

    let lower_avail_h = ui.available_height().max(72.0);
    let trash_reserve_h = if state.project_dir.is_some() {
        (lower_avail_h * 0.42).clamp(32.0, 180.0)
    } else {
        0.0
    };
    let ext_scroll_h = (lower_avail_h - trash_reserve_h).max(40.0);
    egui::ScrollArea::both()
        .id_salt("project_explorer_external_links_scroll")
        .min_scrolled_height(ext_scroll_h)
        .max_height(ext_scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if ext_links_snapshot.is_empty() {
                if state.external_links.is_empty() {
                    ui.weak("No external links.");
                } else {
                    ui.weak("No external links match the filter.");
                }
                return;
            }

            let in_project = state.is_project_mode();
            for link in &ext_links_snapshot {
                let status = state.external_link_status(&link.id);
                let is_missing = status == ExternalLinkStatus::Missing;
                let (abs_path_str, rel_hint, writable_unlocked) = match &link.origin {
                    AssetOrigin::External {
                        abs_path,
                        rel_path_hint,
                        writable_unlocked,
                    } => (
                        abs_path.as_str(),
                        rel_path_hint.as_deref(),
                        *writable_unlocked,
                    ),
                    AssetOrigin::Internal { .. } => continue,
                };
                let resolved_path = state.resolve_external_link_path(link);

                ui.push_id(&link.id, |ui| {
                    ui.horizontal(|ui| {
                        let mut hover = format!("External path: {abs_path_str}");
                        if let Some(hint) = rel_hint {
                            hover.push_str(&format!("\nRelative hint: {hint}"));
                        }
                        hover.push_str(if is_missing {
                            "\nStatus: Missing on disk (Right-click -> Relink File...)"
                        } else if writable_unlocked {
                            "\nStatus: Unlocked for in-place editing"
                        } else {
                            "\nStatus: Read-Only by default (Double-click to load)"
                        });

                        let name_text = if is_missing {
                            crate::theme::text_mono(&link.display_name, font_data)
                                .color(Color32::from_rgb(245, 165, 65))
                        } else {
                            crate::theme::text_mono(&link.display_name, font_data)
                        };

                        let resp = ui.selectable_label(false, name_text).on_hover_text(hover);

                        if is_missing {
                            ui.label(
                                RichText::new("[Missing]")
                                    .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                                    .color(Color32::from_rgb(245, 140, 65)),
                            );
                        } else if writable_unlocked {
                            ui.label(
                                RichText::new("[Unlocked]")
                                    .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                                    .color(Color32::from_rgb(240, 175, 80)),
                            );
                        } else {
                            ui.label(
                                RichText::new("[RO]")
                                    .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                                    .color(crate::theme::TEXT_SECONDARY),
                            );
                        }

                        if resp.double_clicked() && !busy {
                            if let Some(ref p) = resolved_path {
                                action.open_file = Some(p.clone());
                            }
                        }

                        resp.context_menu(|ui| {
                            if ui
                                .add_enabled(
                                    !busy && resolved_path.is_some(),
                                    egui::Button::new("Open / Load to Viewport"),
                                )
                                .clicked()
                            {
                                if let Some(ref p) = resolved_path {
                                    action.open_file = Some(p.clone());
                                }
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    !busy && in_project && !is_missing,
                                    egui::Button::new("Import / Save As into Project..."),
                                )
                                .clicked()
                            {
                                action.adopt_external_target =
                                    Some(ExternalTargetRef::ExternalLink(link.id.clone()));
                                ui.close();
                            }
                            let unlock_label = if writable_unlocked {
                                "Lock Read-Only"
                            } else {
                                "Unlock Edit In-Place..."
                            };
                            if ui.button(unlock_label).clicked() {
                                action.toggle_unlock_external_target =
                                    Some(ExternalTargetRef::ExternalLink(link.id.clone()));
                                ui.close();
                            }
                            if ui.button("Relink File...").clicked() {
                                action.relink_external_target =
                                    Some(ExternalTargetRef::ExternalLink(link.id.clone()));
                                ui.close();
                            }
                        });
                    });
                });
            }
        });

    // -------------------------------------------------------------------------
    // Project Trash Section (active only when a project folder is open)
    // -------------------------------------------------------------------------
    if state.project_dir.is_some() {
        ui.separator();
        let entry_count = state.trash_list.entries.len();
        let corrupt_count = state.trash_list.corrupt.len();
        let header_title = format!("Trash ({entry_count})");

        egui::CollapsingHeader::new(
            crate::theme::text_ui_medium(header_title, crate::theme::SIZE_UI)
                .color(crate::theme::TEXT_PRIMARY),
        )
        .id_salt("project_explorer_trash_section")
        .default_open(entry_count > 0 || corrupt_count > 0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if corrupt_count > 0 {
                    ui.label(
                        RichText::new(format!("[! {corrupt_count} corrupt]"))
                            .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                            .color(Color32::from_rgb(245, 165, 65)),
                    )
                    .on_hover_text(
                        "One or more entries in .havex/trash/ have corrupt manifests and cannot be restored.",
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !busy && (entry_count > 0 || corrupt_count > 0),
                            egui::Button::new("Empty Trash").small(),
                        )
                        .on_hover_text("Permanently delete all items in Project Trash")
                        .clicked()
                    {
                        action.empty_trash = true;
                    }
                });
            });

            if entry_count == 0 && corrupt_count == 0 {
                ui.weak("Trash is empty.");
                return;
            }

            let trash_scroll_h = ui.available_height().max(48.0);
            egui::ScrollArea::both()
                .id_salt("project_explorer_trash_scroll")
                .max_height(trash_scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    for entry in &state.trash_list.entries {
                        let m = &entry.manifest;
                        let (kind_label, kind_color) = trash_kind_label_and_color(m.kind);
                        let display_name = m
                            .original_entry_name
                            .as_deref()
                            .unwrap_or(m.group_display_name.as_str());
                        let size_str = format_size_compact(m.payload_len);
                        let hover = format!(
                            "Name: {display_name}\nKind: {kind_label}\nOriginal Group: {}\nDeleted (UTC): {}\nSize: {size_str}\nOriginal Path: {}",
                            m.group_display_name, m.deleted_at_utc, m.original_rel_path
                        );

                        ui.push_id(&m.trash_id, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("[{kind_label}]"))
                                        .font(crate::theme::font_mono(crate::theme::SIZE_MICRO))
                                        .color(kind_color),
                                );
                                let resp = ui
                                    .label(crate::theme::text_mono(display_name, font_data))
                                    .on_hover_text(hover);
                                ui.label(
                                    crate::theme::text_mono(
                                        format!(
                                            "{} · {} · {size_str}",
                                            m.group_display_name, m.deleted_at_utc
                                        ),
                                        crate::theme::SIZE_MICRO,
                                    )
                                    .color(crate::theme::TEXT_SECONDARY),
                                );
                                if ui
                                    .add_enabled(!busy, egui::Button::new("Restore").small())
                                    .clicked()
                                {
                                    action.restore_trash_id = Some(m.trash_id.clone());
                                }
                                if ui
                                    .add_enabled(
                                        !busy,
                                        egui::Button::new(
                                            RichText::new("×")
                                                .color(Color32::from_rgb(245, 115, 95)),
                                        )
                                        .small(),
                                    )
                                    .on_hover_text("Delete Permanently...")
                                    .clicked()
                                {
                                    action.purge_trash_id = Some(m.trash_id.clone());
                                }

                                resp.context_menu(|ui| {
                                    if ui
                                        .add_enabled(!busy, egui::Button::new("Restore"))
                                        .clicked()
                                    {
                                        action.restore_trash_id = Some(m.trash_id.clone());
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(
                                                RichText::new("Delete Permanently...")
                                                    .color(Color32::from_rgb(245, 115, 95)),
                                            ),
                                        )
                                        .clicked()
                                    {
                                        action.purge_trash_id = Some(m.trash_id.clone());
                                        ui.close();
                                    }
                                });
                            });
                        });
                    }
                });
        });
    }

    action
}
