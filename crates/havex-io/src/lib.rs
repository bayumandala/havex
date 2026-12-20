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
pub mod hvxbin;
pub mod hvxgrp;
pub mod hvxsfc;
pub mod mnsproject;
pub mod project_io;
pub mod safe_write;
pub mod sanitize;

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
    truecolor_to_rgba, CadEntityStyle, CadLayerStyle, LineTypePattern,
};
pub use csv_writer::{
    write_batch_sections_csv, write_batch_sections_csv_with_options,
    write_batch_sections_csv_writer, write_batch_sections_csv_writer_with_options,
    write_multi_seam_sr_csv, write_multi_seam_sr_csv_with_options, write_multi_seam_sr_csv_writer,
    write_multi_seam_sr_csv_writer_with_options, write_overdig_report_csv,
    write_overdig_report_csv_with_options, write_overdig_report_csv_writer,
    write_overdig_report_csv_writer_with_options, write_section_csv,
    write_section_csv_with_options, write_section_csv_writer,
    write_section_csv_writer_with_options, write_volume_report_csv,
    write_volume_report_csv_with_options, write_volume_report_csv_writer,
    write_volume_report_csv_writer_with_options,
};
pub use dgn_reader::{
    index_dgn_bytes, index_dgn_file, inspect_dgn_bytes, inspect_dgn_file, read_dgn_bytes,
    read_dgn_file, read_dgn_layer_from_index, DgnFileIndex, DgnFileSummary, DgnLayerIndex,
    DgnLayerSummary, DgnReadOptions, DgnRecordSlice, MINCOM_DGN_SIGNATURE,
};
pub use diagnostics::{
    DiagnosticIssue, DiagnosticReport, LayerStats, QuarantinedPoint, Severity,
    UnsupportedEntityCount,
};
pub use dxf_reader::{
    read_dxf_file, read_dxf_reader, tessellate_polyline_bulges, DxfReadOptions, RawImportData,
};
pub use dxf_writer::{
    extract_boundary_features, extract_boundary_features_with_mode, extract_boundary_polygon,
    write_batch_sections_dxf, write_batch_sections_dxf_writer, write_contours_dxf,
    write_contours_dxf_with_mode, write_contours_dxf_with_mode_writer, write_contours_dxf_writer,
    write_section_dxf, write_section_dxf_writer, write_tin_dxf_3dface,
    write_tin_dxf_3dface_with_breaklines, write_tin_dxf_3dface_with_breaklines_writer,
    write_tin_dxf_3dface_writer, BoundaryHoleMode, ContourDxfMode, SectionDxfMode,
    SectionDxfOptions,
};
pub use error::IoError;
pub use hvxbin::{
    read_hvxbin_file, read_hvxbin_reader, write_hvxbin_file, write_hvxbin_file_with_options,
    write_hvxbin_writer, HvxBinData, HvxBinHeader, HvxGeometry, HvxGeometryKind,
    DEFAULT_ZSTD_LEVEL, FLAG_HAS_BREAKLINES, FLAG_HAS_PART_OFFSETS, FLAG_ZSTD_COMPRESSED,
    HVXBIN_HEADER_SIZE, HVXBIN_MAGIC, HVXBIN_SCHEMA_VERSION,
};
pub use hvxgrp::{
    convert_dgn_file_to_hvxgrp, create_empty_hvxgrp_file, delete_layer_from_hvxgrp,
    inspect_dxf_layers, inspect_hvxgrp_file, partition_raw_import_for_hvxgrp,
    read_hvxgrp_all_layers, read_hvxgrp_layer_by_name, rename_layer_in_hvxgrp,
    summarize_raw_import_layers, upsert_layers_into_hvxgrp, DxfLayerSummary, HvxGrpIndex,
    HvxGrpLayerEntry, HvxGrpLayerInput, LayerConflictPolicy, HVXGRP_FLAG_ZSTD, HVXGRP_HEADER_SIZE,
    HVXGRP_MAGIC, HVXGRP_SCHEMA_VERSION,
};
pub use hvxsfc::{
    delete_surface_from_hvxsfc, inspect_hvxsfc_file, read_hvxsfc_surface_by_name,
    rename_surface_in_hvxsfc, upsert_surfaces_into_hvxsfc, write_hvxsfc_file, HvxSfcIndex,
    HvxSfcSurfaceData, HvxSfcSurfaceEntry, HvxSfcSurfaceInput, SurfaceConflictPolicy,
    HVXSFC_FLAG_ZSTD, HVXSFC_HEADER_SIZE, HVXSFC_MAGIC, HVXSFC_SCHEMA_VERSION,
};
pub use mnsproject::{parse_mnsproject_file, parse_mnsproject_str, MnsProjectMeta};
pub use project_io::{
    adopt_dgn_as_hvxgrp, adopt_external_asset, compute_bytes_sha256, compute_file_sha256,
    detect_project_folder, ensure_export_dir, list_project_workspace_entries, load_project,
    project_launcher_filename, resolve_asset_path, resolve_project_dir_from_path, save_project,
    AdoptTargetFolder, ExportCategory, HavexProjectLauncher, ProjectBundle, ProjectFsEntry,
    ProjectOpenKind, HAVEX_INTERNAL_DIR, HAVEX_LAUNCHER_EXT, MINESCAPE_PROJECT_FILE,
    PROJECT_BACKUPS_DIR, PROJECT_DIAGNOSTICS_DIR, PROJECT_EXPORTS_DIR, PROJECT_GROUP_DIR,
    PROJECT_IMPORTS_DIR, PROJECT_LAYERS_DIR, PROJECT_MANIFEST_FILE, PROJECT_REPORTS_DIR,
    PROJECT_SURFACE_DIR,
};
pub use safe_write::{
    compute_file_fingerprint, safe_write_bytes_with_backup, FileFingerprint, SafeWriteOptions,
    DEFAULT_MAX_BACKUPS,
};
pub use sanitize::{sanitize_raw_data, SanitizedData};
