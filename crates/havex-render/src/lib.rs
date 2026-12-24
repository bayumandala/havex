//! Havex 3D GPU renderer (`wgpu`, RTC `f32`, reverse-Z, spatial chunking, `f64` camera & ray).

pub mod camera;
pub mod chunk;
pub mod context;
pub mod error;
pub mod line_gpu;
pub mod mesh_gpu;
pub mod point_gpu;

pub use camera::{
    Camera64, CameraUniform, Frustum64, Plane64, ProjectionMode, ViewOrientation, MAX_PITCH_RAD,
    MIN_CAMERA_DISTANCE,
};
pub use chunk::{
    build_spatial_chunks, compute_project_origin, cull_chunks, rtc_f32_to_world_f64,
    world_to_rtc_f32, ChunkBuildOptions, MeshVertex, SpatialChunk, DEFAULT_CHUNK_TARGET_TRIANGLES,
};
pub use context::{
    create_reverse_z_depth_texture, FrameRenderStats, OffscreenRenderTarget, RenderContext,
    RenderContextConfig, RenderPipelines, LINE_SHADER_WGSL, MESH_SHADER_WGSL, POINT_SHADER_WGSL,
    REVERSE_Z_CLEAR_VALUE, REVERSE_Z_COMPARE, REVERSE_Z_DEPTH_FORMAT,
};
pub use error::RenderError;
pub use line_gpu::{
    build_boundary_lines, build_breakline_lines, build_contour_lines, build_wireframe_lines,
    LineDrawStats, LineGeometry, LineKind, LineLayerEntry, LineLayerManager, LineOverlayKey,
    LineSegment, LineStyle, LineUniform, DEFAULT_LINE_WIDTH_PX,
};
pub use mesh_gpu::{
    ColorMode, GpuMeshChunk, MeshDrawStats, MeshLayerEntry, MeshLayerManager, MeshMaterialUniform,
    ShadingMode,
};
pub use point_gpu::{
    compute_point_lod_draw_count, PointDrawStats, PointGeometry, PointInstance, PointLayerEntry,
    PointLayerManager, POINT_LOD_MIN_COUNT,
};
