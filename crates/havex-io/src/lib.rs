//! Input/output parsers (DXF ASCII, CSV/`.dat`), deterministic sanitization, and diagnostics.

pub mod ascii_reader;
pub mod benchmark_io;
pub mod cad_style;
pub mod csv_writer;
pub mod dgn_reader;
pub mod diagnostics;
pub mod dxf_reader;
pub mod dxf_writer;
pub mod error;
pub mod gps_presets_io;
pub mod havvr_payload;
pub mod hvxbin;
pub mod hvxgrp;
pub mod hvxsfc;
pub mod mnsproject;
pub mod plan_map_render;
pub mod plan_review_writer;
pub mod project_io;
pub mod safe_write;
pub mod sanitize;
pub mod spec_io;
pub mod trash;
pub mod view_bookmark;

pub use ascii_reader::{
    read_ascii_file, read_ascii_reader, AsciiColumnMap, AsciiFormatConfig, Delimiter,
};
pub use benchmark_io::{
    load_benchmark_manifest, resolve_manifest_path, write_benchmark_report_csv,
    write_benchmark_report_csv_writer, write_benchmark_report_markdown,
    write_benchmark_report_markdown_writer,
};
pub use cad_style::{
    aci_to_rgba, dxf_lineweight_to_mm, lineweight_mm_to_px, mincom_dgn_color_to_rgba,
    truecolor_to_rgba, AnnotationPlacement, CadEntityStyle, CadFillPattern, CadLayerStyle,
    CadMarkerStyle, ElementAnnotation, LineTypePattern,
};
pub use csv_writer::{
    write_analyse_csv, write_analyse_csv_with_delimiter, write_analyse_csv_writer,
    write_analyse_csv_writer_with_delimiter, write_batch_sections_csv,
    write_batch_sections_csv_with_options, write_batch_sections_csv_writer,
    write_batch_sections_csv_writer_with_options, write_multi_seam_sr_csv,
    write_multi_seam_sr_csv_with_options, write_multi_seam_sr_csv_writer,
    write_multi_seam_sr_csv_writer_with_options, write_overdig_report_csv,
    write_overdig_report_csv_with_options, write_overdig_report_csv_writer,
    write_overdig_report_csv_writer_with_options, write_section_csv,
    write_section_csv_with_options, write_section_csv_writer,
    write_section_csv_writer_with_options, write_volume_report_csv,
    write_volume_report_csv_with_options, write_volume_report_csv_writer,
    write_volume_report_csv_writer_with_options, AnalyseCsvSection,
};
pub use dgn_reader::{
    index_dgn_bytes, index_dgn_file, inspect_dgn_bytes, inspect_dgn_file, read_dgn_bytes,
    read_dgn_file, read_dgn_layer_from_index, DgnFileIndex, DgnFileSummary, DgnLayerIndex,
    DgnLayerSummary, DgnReadOptions, DgnRecordSlice, MINCOM_DGN_SIGNATURE,
    MINESCAPE_EXTENDED_DGN_SIGNATURE,
};
pub use diagnostics::{
    DiagnosticIssue, DiagnosticReport, LayerStats, QuarantinedPoint, Severity,
    UnsupportedEntityCount,
};
pub use dxf_reader::{
    read_dxf_file, read_dxf_reader, tessellate_polyline_bulges, DxfReadOptions, EntityIdTable,
    EntityMetadata, RawImportData,
};
pub use dxf_writer::{
    exclude_boundary_polylines_from_raw, extract_boundary_features,
    extract_boundary_features_with_mode, extract_boundary_polygon, write_analyse_dxf,
    write_analyse_dxf_writer, write_batch_sections_dxf, write_batch_sections_dxf_writer,
    write_contours_dxf, write_contours_dxf_with_mode, write_contours_dxf_with_mode_writer,
    write_contours_dxf_writer, write_section_dxf, write_section_dxf_writer, write_tin_dxf_3dface,
    write_tin_dxf_3dface_with_breaklines, write_tin_dxf_3dface_with_breaklines_writer,
    write_tin_dxf_3dface_writer, BoundaryHoleMode, ContourDxfMode, SectionDxfMode,
    SectionDxfOptions,
};
pub use error::IoError;
pub use gps_presets_io::{default_gps_presets_path, load_gps_presets, save_gps_presets};
pub use havvr_payload::{
    build_havvr_2d_payload, build_havvr_3d_payload, build_viewer_payload, decode_mask_zlib,
    decode_q16_zlib, decode_tin_u16_zlib, encode_mask_zlib, encode_q16_zlib, encode_tin_u16_zlib,
    ensure_contrast_hex_on_white, export_havvr_2d_zip, export_havvr_3d_zip, havvr_today_yymmdd,
    parse_havvr_package_date_seq, sanitize_havvr_slug, slugify_label,
    suggest_havvr_package_zip_filename, suggest_havvr_package_zip_filename_for_date,
    ExtraSectionSurfaceInput, Havvr2dExportInput, Havvr2dLayerSpec, Havvr3dExportInput,
    Havvr3dSurfaceInput, HavvrPackageExportResult, Q16ZlibArray, TinU16ZlibSurface,
    ViewerPayloadInput, HAVVR_REFERENCE_MODEL_JSON, Q16_DEFAULT_SCALE_M, Q16_MAX_INT,
    Q16_NAN_SENTINEL,
};
pub use hvxbin::{
    read_hvxbin_file, read_hvxbin_reader, write_hvxbin_file, write_hvxbin_file_with_options,
    write_hvxbin_writer, HvxBinData, HvxBinHeader, HvxGeometry, HvxGeometryKind,
    DEFAULT_ZSTD_LEVEL, FLAG_HAS_BREAKLINES, FLAG_HAS_PART_OFFSETS, FLAG_ZSTD_COMPRESSED,
    HVXBIN_HEADER_SIZE, HVXBIN_MAGIC, HVXBIN_SCHEMA_VERSION,
};
pub use hvxgrp::{
    convert_dgn_file_to_hvxgrp, create_empty_hvxgrp_file, delete_layer_from_hvxgrp,
    extract_raw_layer, insert_raw_layer, inspect_dxf_layers, inspect_hvxgrp_file,
    partition_raw_import_for_hvxgrp, read_hvxgrp_all_layers, read_hvxgrp_layer_by_name,
    rename_layer_in_hvxgrp, summarize_raw_import_layers, upsert_layers_into_hvxgrp,
    DxfLayerSummary, HvxGrpIndex, HvxGrpLayerEntry, HvxGrpLayerInput, LayerConflictPolicy,
    HVXGRP_FLAG_ZSTD, HVXGRP_HEADER_SIZE, HVXGRP_MAGIC, HVXGRP_SCHEMA_VERSION,
};
pub use hvxsfc::{
    create_empty_hvxsfc_file, delete_surface_from_hvxsfc, extract_raw_surface, insert_raw_surface,
    inspect_hvxsfc_file, read_hvxsfc_surface_by_name, rename_surface_in_hvxsfc,
    upsert_surfaces_into_hvxsfc, write_hvxsfc_file, HvxSfcIndex, HvxSfcSurfaceData,
    HvxSfcSurfaceEntry, HvxSfcSurfaceInput, SurfaceConflictPolicy, HVXSFC_FLAG_ZSTD,
    HVXSFC_HEADER_SIZE, HVXSFC_MAGIC, HVXSFC_SCHEMA_VERSION,
};
pub use mnsproject::{parse_mnsproject_file, parse_mnsproject_str, MnsProjectMeta};
pub use plan_map_render::{
    compute_grid_step, fmt_bcm, fmt_ha, fmt_id_dec, fmt_id_int, fmt_pct, rainbow_bin_colors,
    rainbow_bin_hex_colors, render_plan_map_png, render_presentation_map_png, PlanMapRenderOptions,
    PRESENTATION_MAP_HEIGHT_PX, PRESENTATION_MAP_WIDTH_PX, VIEWER_PLAN_PNG_MAX_PX,
};
pub use plan_review_writer::{
    apply_gps_zip_suffix, build_block_summary_csv, build_review_summary_json,
    build_review_summary_markdown, export_plan_review_zip, extract_colored_design_lines_from_raw,
    suggest_plan_review_zip_filename, PlanReviewExportInput, PlanReviewExportResult,
    DEFAULT_DESIGN_LINE_COLOR_HEX, ZIP_BUDGET_HARD_MAX_BYTES, ZIP_BUDGET_TARGET_BYTES,
};
pub use project_io::{
    adopt_dgn_as_hvxgrp, adopt_external_asset, compute_bytes_sha256, compute_file_sha256,
    detect_project_folder, ensure_export_dir, list_project_workspace_entries, load_project,
    project_launcher_filename, resolve_asset_path, resolve_project_dir_from_path, save_project,
    AdoptTargetFolder, ExportCategory, HavexProjectLauncher, ProjectBundle, ProjectFsEntry,
    ProjectOpenKind, HAVEX_INTERNAL_DIR, HAVEX_LAUNCHER_EXT, MINESCAPE_PROJECT_FILE,
    PROJECT_BACKUPS_DIR, PROJECT_DIAGNOSTICS_DIR, PROJECT_EXPORTS_DIR, PROJECT_GROUP_DIR,
    PROJECT_IMPORTS_DIR, PROJECT_LAYERS_DIR, PROJECT_MANIFEST_FILE, PROJECT_REPORTS_DIR,
    PROJECT_SPECS_DIR, PROJECT_SURFACE_DIR, PROJECT_TRASH_DIR,
};
pub use safe_write::{
    compute_file_fingerprint, safe_write_bytes_with_backup, FileFingerprint, SafeWriteOptions,
    DEFAULT_MAX_BACKUPS,
};
pub use sanitize::{sanitize_raw_data, SanitizedData};
pub use spec_io::{
    list_form_specs, list_spec_forms, list_spec_subcategories, load_form_spec_from_path,
    load_form_spec_from_project, save_form_spec_to_path, save_form_spec_to_project,
    FORM_SPEC_EXTENSION,
};
pub use trash::{
    empty_trash, list_trash, purge_trash_entry, restore_from_trash, trash_container_file,
    trash_layer, CorruptTrashEntry, RestoreOutcome, TrashEntry, TrashEntryMeta, TrashItemKind,
    TrashListResult, TrashManifest, TRASH_SCHEMA_VERSION,
};
pub use view_bookmark::{load_view_bookmarks_hvxview, save_view_bookmarks_hvxview};
