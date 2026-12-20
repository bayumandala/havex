use std::path::PathBuf;
use thiserror::Error;

/// Structured error types for file parsing and sanitization in `havex-io`.
#[derive(Debug, Error)]
pub enum IoError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Binary DXF is not supported; please export as ASCII DXF (R12-2018)")]
    BinaryDxfUnsupported,

    #[error("DXF parse error at line {line}: {message}")]
    InvalidDxf { line: usize, message: String },

    #[error("Mincom DGN parse error: {0}")]
    InvalidDgn(String),

    #[error("ASCII/CSV parse error at line {line}: {message}")]
    InvalidAscii { line: usize, message: String },

    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("Invalid boundary polygon: {0}")]
    InvalidBoundary(String),

    #[error("Invalid .hvxbin file: {0}")]
    InvalidHvxBin(String),

    #[error("Invalid .hvxgrp file: {0}")]
    InvalidHvxGrp(String),

    #[error("Invalid .hvxsfc file: {0}")]
    InvalidHvxSfc(String),

    #[error("Unsupported {context} schema_version {found} (supported: {supported})")]
    UnsupportedSchemaVersion {
        context: &'static str,
        found: u32,
        supported: u32,
    },

    #[error("Invalid .havex project: {0}")]
    InvalidProject(String),

    #[error("Missing layer file for '{layer_id}': {path}")]
    MissingLayerFile { layer_id: String, path: String },

    #[error("External modification conflict detected for '{}'", path.display())]
    ExternalModificationConflict { path: PathBuf },

    #[error("Cannot write to read-only external asset '{}'", path.display())]
    ReadOnlyExternalAsset { path: PathBuf },

    #[error("Invalid .mnsproject file '{}': {reason}", path.display())]
    InvalidMnsProject { path: PathBuf, reason: String },
}
