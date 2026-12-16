//! Input/output parsers (DXF ASCII, CSV/`.dat`), deterministic sanitization, and diagnostics.

pub mod ascii_reader;
pub mod diagnostics;
pub mod dxf_reader;
pub mod error;
pub mod sanitize;

pub use ascii_reader::{
    read_ascii_file, read_ascii_reader, AsciiColumnMap, AsciiFormatConfig, Delimiter,
};
pub use diagnostics::{
    DiagnosticIssue, DiagnosticReport, LayerStats, QuarantinedPoint, Severity,
    UnsupportedEntityCount,
};
pub use dxf_reader::{
    read_dxf_file, read_dxf_reader, tessellate_polyline_bulges, DxfReadOptions, RawImportData,
};
pub use error::IoError;
pub use sanitize::{sanitize_raw_data, SanitizedData};
