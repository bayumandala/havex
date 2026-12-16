use thiserror::Error;

/// Errors produced by geometric primitives and calculations.
#[derive(Debug, Error)]
pub enum GeomError {
    #[error("non-finite coordinate encountered: ({0}, {1}, {2})")]
    NonFiniteCoordinate(f64, f64, f64),
    #[error("empty geometry input")]
    EmptyInput,
    #[error("invalid tolerance value: {0}")]
    InvalidTolerance(f64),
}
