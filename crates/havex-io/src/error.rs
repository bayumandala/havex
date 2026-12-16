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

    #[error("ASCII/CSV parse error at line {line}: {message}")]
    InvalidAscii { line: usize, message: String },

    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("Invalid boundary polygon: {0}")]
    InvalidBoundary(String),
}
