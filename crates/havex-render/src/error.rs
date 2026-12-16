use thiserror::Error;

/// Structured error type for the `havex-render` 3D GPU pipeline.
#[derive(Debug, Error)]
pub enum RenderError {
    #[error("no suitable wgpu adapter found for requested backends")]
    NoSuitableAdapter,

    #[error("failed to request wgpu device: {0}")]
    RequestDeviceFailed(String),

    #[error("invalid non-finite RTC origin: [{0}, {1}, {2}]")]
    InvalidOrigin(f64, f64, f64),

    #[error("invalid viewport dimensions: {width}x{height} (both must be > 0)")]
    InvalidViewport { width: u32, height: u32 },

    #[error("invalid camera parameter: {0}")]
    InvalidCameraParameter(&'static str),

    #[error("invalid chunk target triangle count: {0} (must be > 0)")]
    InvalidChunkTargetTriangles(usize),

    #[error("invalid overdig tolerance: {0} (must be finite and >= 0)")]
    InvalidTolerance(f64),

    #[error("vertex deviation slice length mismatch: expected {expected}, got {actual}")]
    InvalidDeviationCount { expected: usize, actual: usize },

    #[error("triangle {triangle} references out-of-bounds vertex index {vertex_index} (vertex_count = {vertex_count})")]
    MeshIndexOutOfBounds {
        triangle: usize,
        vertex_index: u32,
        vertex_count: usize,
    },

    #[error("empty geometry input: {0}")]
    EmptyGeometry(&'static str),

    #[error("layer not found: {0}")]
    LayerNotFound(String),

    #[error("geometry error: {0}")]
    Geom(#[from] havex_geom::GeomError),
}
