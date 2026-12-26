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

    #[error("insufficient points for triangulation: got {count}, need at least 3")]
    InsufficientPoints { count: usize },

    #[error("all input points are collinear in XY projection")]
    CollinearPoints,

    #[error("invalid breakline vertex index [{u}, {v}] for {vertex_count} vertices")]
    InvalidBreaklineIndex { u: u32, v: u32, vertex_count: usize },

    #[error("failed to recover constraint breakline [{u}, {v}]: {reason}")]
    ConstraintRecoveryFailed { u: u32, v: u32, reason: String },

    #[error("invalid boundary polygon: {0}")]
    InvalidBoundaryPolygon(String),

    #[error("degenerate mesh: {0}")]
    DegenerateMesh(String),

    #[error("invalid parameter: {0}")]
    InvalidParameter(String),

    #[error("invalid grid cell size: {0} (must be finite and > 0)")]
    InvalidGridCellSize(f64),

    #[error("invalid coal density (SG): {0} (must be finite and > 0)")]
    InvalidDensity(f64),

    #[error("invalid coal recovery factor: {0} (must be finite and in (0, 1])")]
    InvalidRecovery(f64),

    #[error("invalid cut-off thickness (CoT): {0} (must be finite and >= 0)")]
    InvalidCutOffThickness(f64),

    #[error("invalid contour interval: {0} (must be finite and > 0)")]
    InvalidContourInterval(f64),

    #[error("invalid major contour interval: {0} (must be finite and > 0)")]
    InvalidMajorContourInterval(f64),

    #[error("invalid contour elevation range: z_min ({z_min}) > z_max ({z_max}) or non-finite")]
    InvalidContourRange { z_min: f64, z_max: f64 },

    #[error("invalid ray direction: ({0}, {1}, {2}) (must be finite and non-zero)")]
    InvalidRayDirection(f64, f64, f64),

    #[error(
        "invalid elevation slice range '{label}': min_z ({min_z}) >= max_z ({max_z}) or non-finite"
    )]
    InvalidElevationRange {
        label: String,
        min_z: f64,
        max_z: f64,
    },

    #[error(
        "insufficient vertices remaining: {remaining} (minimum {minimum} required for {})",
        if *closed { "closed polygon" } else { "open polyline" }
    )]
    InsufficientVertices {
        remaining: usize,
        minimum: usize,
        closed: bool,
    },
}
