//! Input/output parsers (DXF ASCII, CSV/`.dat`), deterministic sanitization, and diagnostics.

pub mod ascii_reader;
pub mod benchmark_io;
pub mod csv_writer;
pub mod diagnostics;
pub mod dxf_reader;
pub mod dxf_writer;
pub mod error;
pub mod sanitize;

pub use ascii_reader::{
    read_ascii_file, read_ascii_reader, AsciiColumnMap, AsciiFormatConfig, Delimiter,
};
pub use benchmark_io::{
    load_benchmark_manifest, resolve_manifest_path, write_benchmark_report_csv,
    write_benchmark_report_csv_writer, write_benchmark_report_markdown,
    write_benchmark_report_markdown_writer,
};
pub use csv_writer::{
    write_multi_seam_sr_csv, write_multi_seam_sr_csv_writer, write_overdig_report_csv,
    write_overdig_report_csv_writer, write_volume_report_csv, write_volume_report_csv_writer,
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
    write_contours_dxf, write_contours_dxf_writer, write_tin_dxf_3dface,
    write_tin_dxf_3dface_with_breaklines, write_tin_dxf_3dface_with_breaklines_writer,
    write_tin_dxf_3dface_writer, BoundaryHoleMode,
};
pub use error::IoError;
pub use sanitize::{sanitize_raw_data, SanitizedData};
