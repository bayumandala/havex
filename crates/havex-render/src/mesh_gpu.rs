use crate::camera::Frustum64;
use crate::chunk::SpatialChunk;
use crate::error::RenderError;
use bytemuck::{Pod, Zeroable};
use havex_domain::OverdigConfig;
use std::collections::BTreeMap;
use wgpu::util::DeviceExt;

/// Surface shading mode for filled TIN meshes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShadingMode {
    /// Flat per-triangle normals computed in fragment shader via `dpdx`/`dpdy` (`DEC-011`).
    #[default]
    Flat,
    /// Smooth interpolated vertex normals.
    Smooth,
}

impl ShadingMode {
    #[inline]
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Flat => 0,
            Self::Smooth => 1,
        }
    }
}

/// Surface color mapping mode for filled TIN meshes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColorMode {
    /// Uniform RGBA color.
    Solid([f32; 4]),
    /// Topographic hypsometric elevation ramp across `[z_min, z_max]` in world `f64` RL meters.
    HypsometricElevation { z_min: f64, z_max: f64 },
    /// Overdig / On-Grade / Underdig deviation colormap (`DEC-007`) with tolerance `±tolerance_m`.
    OverdigDeviation {
        tolerance_m: f64,
        max_abs_dev_m: f64,
    },
}

impl ColorMode {
    /// Construct an `OverdigDeviation` mode directly from `havex_domain::OverdigConfig`.
    pub fn from_overdig_config(
        config: &OverdigConfig,
        max_abs_dev_m: f64,
    ) -> Result<Self, RenderError> {
        if !config.tolerance_m.is_finite() || config.tolerance_m < 0.0 {
            return Err(RenderError::InvalidTolerance(config.tolerance_m));
        }
        let max_dev = if max_abs_dev_m.is_finite() && max_abs_dev_m > config.tolerance_m {
            max_abs_dev_m
        } else {
            config.tolerance_m + 1.0
        };
        Ok(Self::OverdigDeviation {
            tolerance_m: config.tolerance_m,
            max_abs_dev_m: max_dev,
        })
    }

    #[inline]
    pub const fn mode_id(self) -> u32 {
        match self {
            Self::Solid(_) => 0,
            Self::HypsometricElevation { .. } => 1,
            Self::OverdigDeviation { .. } => 2,
        }
    }
}

/// Micro reverse-Z depth bias step per display-order rank for coplanar TIN meshes.
/// Kept well below [`crate::line_gpu::LineUniform`]'s `1e-4` bias so lines/contours stay on top.
pub const MESH_ORDER_DEPTH_BIAS_STEP: f32 = 2e-7;

/// Upper cap on reverse-Z depth bias for display-ordered TIN meshes.
pub const MAX_MESH_ORDER_DEPTH_BIAS: f32 = 2e-5;

/// Compute reverse-Z micro depth bias (`>= 0.0`) from a mesh layer's display-order rank.
#[inline]
pub fn mesh_depth_bias_for_order(draw_order: i32) -> f32 {
    if draw_order <= 0 {
        0.0
    } else {
        ((draw_order as f32) * MESH_ORDER_DEPTH_BIAS_STEP).min(MAX_MESH_ORDER_DEPTH_BIAS)
    }
}

/// GPU material uniform uploaded per mesh chunk (64 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct MeshMaterialUniform {
    pub solid_color: [f32; 4],
    /// `[chunk_dx, chunk_dy, chunk_dz, reverse_z_depth_bias]`.
    pub chunk_offset_rtc: [f32; 4],
    /// `[z_min_rtc, z_max_rtc, tolerance_m, max_abs_dev_m]`.
    pub params: [f32; 4],
    /// `[color_mode_id, shading_mode_id, 0, 0]`.
    pub flags: [u32; 4],
}

impl MeshMaterialUniform {
    /// Build a GPU uniform from layer style, chunk RTC offset, and global project origin Z.
    pub fn build(
        color_mode: ColorMode,
        shading_mode: ShadingMode,
        chunk_offset_rtc: [f32; 3],
        project_origin_z: f64,
    ) -> Self {
        Self::build_with_bias(
            color_mode,
            shading_mode,
            chunk_offset_rtc,
            project_origin_z,
            0.0,
        )
    }

    /// Build a GPU uniform including a reverse-Z micro depth bias for coplanar tie-breaking.
    pub fn build_with_bias(
        color_mode: ColorMode,
        shading_mode: ShadingMode,
        chunk_offset_rtc: [f32; 3],
        project_origin_z: f64,
        depth_bias: f32,
    ) -> Self {
        let (solid_color, params) = match color_mode {
            ColorMode::Solid(rgba) => (rgba, [0.0, 1.0, 0.15, 1.0]),
            ColorMode::HypsometricElevation { z_min, z_max } => (
                [1.0, 1.0, 1.0, 1.0],
                [
                    (z_min - project_origin_z) as f32,
                    (z_max - project_origin_z) as f32,
                    0.15,
                    1.0,
                ],
            ),
            ColorMode::OverdigDeviation {
                tolerance_m,
                max_abs_dev_m,
            } => (
                [1.0, 1.0, 1.0, 1.0],
                [0.0, 1.0, tolerance_m as f32, max_abs_dev_m as f32],
            ),
        };
        Self {
            solid_color,
            chunk_offset_rtc: [
                chunk_offset_rtc[0],
                chunk_offset_rtc[1],
                chunk_offset_rtc[2],
                depth_bias,
            ],
            params,
            flags: [color_mode.mode_id(), shading_mode.as_u32(), 0, 0],
        }
    }
}

/// GPU-resident resources for a single spatial chunk.
pub struct GpuMeshChunk {
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub uniform_buffer: wgpu::Buffer,
    pub uniform_bind_group: wgpu::BindGroup,
    pub index_count: u32,
    pub triangle_count: usize,
    pub local_aabb_min: [f64; 3],
    pub local_aabb_max: [f64; 3],
    pub chunk_offset_rtc: [f32; 3],
    pub vram_bytes: u64,
}

/// CPU + optional GPU state for a single TIN surface layer.
pub struct MeshLayerEntry {
    pub layer_id: String,
    pub visible: bool,
    /// Display-order rank (higher draws later with a micro reverse-Z depth bias for coplanar ties).
    pub draw_order: i32,
    pub color_mode: ColorMode,
    pub shading_mode: ShadingMode,
    pub project_origin_z: f64,
    pub cpu_chunks: Vec<SpatialChunk>,
    pub mesh_dirty: bool,
    pub style_dirty: bool,
    pub upload_count: u64,
    gpu_chunks: Option<Vec<GpuMeshChunk>>,
}

impl MeshLayerEntry {
    /// Returns `true` when GPU vertex/index buffers are currently resident in VRAM.
    #[inline]
    pub fn is_uploaded(&self) -> bool {
        self.gpu_chunks.is_some()
    }

    /// Estimated resident VRAM bytes for this layer (`0` if not uploaded or evicted).
    #[inline]
    pub fn resident_vram_bytes(&self) -> u64 {
        self.gpu_chunks
            .as_ref()
            .map_or(0, |chunks| chunks.iter().map(|c| c.vram_bytes).sum())
    }

    /// Estimated VRAM bytes required if this layer were uploaded.
    #[inline]
    pub fn cpu_estimated_vram_bytes(&self) -> u64 {
        self.cpu_chunks
            .iter()
            .map(|c| c.gpu_byte_size() + std::mem::size_of::<MeshMaterialUniform>() as u64)
            .sum()
    }

    /// Total triangle count across all spatial chunks.
    #[inline]
    pub fn triangle_count(&self) -> usize {
        self.cpu_chunks.iter().map(|c| c.triangle_count).sum()
    }
}

/// Draw statistics emitted per frame for filled TIN mesh rendering.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeshDrawStats {
    pub visible_chunks: usize,
    pub culled_chunks: usize,
    pub drawn_triangles: usize,
}

/// Manages filled TIN mesh layers with lazy GPU upload, VRAM eviction, and per-chunk culling.
///
/// Completely decoupled from [`crate::line_gpu::LineLayerManager`] so toggling wireframe,
/// breaklines, or contours never marks mesh layers dirty or triggers mesh buffer rebuilds.
#[derive(Default)]
pub struct MeshLayerManager {
    layers: BTreeMap<String, MeshLayerEntry>,
}

impl MeshLayerManager {
    pub fn new() -> Self {
        Self {
            layers: BTreeMap::new(),
        }
    }

    /// Insert or replace a mesh layer's CPU chunks.
    ///
    /// Does **not** immediately allocate VRAM; call [`Self::sync_gpu`] to lazily upload visible layers.
    pub fn upsert_layer(
        &mut self,
        layer_id: impl Into<String>,
        chunks: Vec<SpatialChunk>,
        project_origin_z: f64,
        visible: bool,
        color_mode: ColorMode,
        shading_mode: ShadingMode,
    ) {
        let id = layer_id.into();
        let (prev_uploads, prev_order) = self
            .layers
            .get(&id)
            .map_or((0, 0), |e| (e.upload_count, e.draw_order));
        self.layers.insert(
            id.clone(),
            MeshLayerEntry {
                layer_id: id,
                visible,
                draw_order: prev_order,
                color_mode,
                shading_mode,
                project_origin_z,
                cpu_chunks: chunks,
                mesh_dirty: true,
                style_dirty: true,
                upload_count: prev_uploads,
                gpu_chunks: None,
            },
        );
    }

    /// Remove a layer completely, immediately releasing any resident GPU buffers.
    pub fn remove_layer(&mut self, layer_id: &str) -> bool {
        self.layers.remove(layer_id).is_some()
    }

    /// Toggle visibility of an existing layer without touching its mesh dirty flag.
    pub fn set_visibility(&mut self, layer_id: &str, visible: bool) -> Result<(), RenderError> {
        let entry = self
            .layers
            .get_mut(layer_id)
            .ok_or_else(|| RenderError::LayerNotFound(layer_id.to_string()))?;
        entry.visible = visible;
        Ok(())
    }

    /// Update display-order rank without rebuilding vertex/index buffers (`mesh_dirty` stays false).
    pub fn set_draw_order(&mut self, layer_id: &str, draw_order: i32) {
        if let Some(entry) = self.layers.get_mut(layer_id) {
            if entry.draw_order != draw_order {
                entry.draw_order = draw_order;
                entry.style_dirty = true;
            }
        }
    }

    /// Update shading/color style without rebuilding vertex/index buffers (`mesh_dirty` stays false).
    pub fn set_style(
        &mut self,
        layer_id: &str,
        color_mode: ColorMode,
        shading_mode: ShadingMode,
    ) -> Result<(), RenderError> {
        let entry = self
            .layers
            .get_mut(layer_id)
            .ok_or_else(|| RenderError::LayerNotFound(layer_id.to_string()))?;
        entry.color_mode = color_mode;
        entry.shading_mode = shading_mode;
        entry.style_dirty = true;
        Ok(())
    }

    /// Inspect a layer entry by ID.
    #[inline]
    pub fn get(&self, layer_id: &str) -> Option<&MeshLayerEntry> {
        self.layers.get(layer_id)
    }

    /// Number of registered mesh layers.
    #[inline]
    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    /// Total estimated resident VRAM bytes across all currently uploaded mesh layers.
    pub fn resident_vram_bytes(&self) -> u64 {
        self.layers.values().map(|e| e.resident_vram_bytes()).sum()
    }

    /// Returns IDs of visible layers that need GPU upload (not yet uploaded or `mesh_dirty`).
    pub fn pending_upload_layers(&self) -> Vec<&str> {
        self.layers
            .values()
            .filter(|e| e.visible && (e.gpu_chunks.is_none() || e.mesh_dirty))
            .map(|e| e.layer_id.as_str())
            .collect()
    }

    /// Lazily upload visible layers to GPU VRAM and refresh uniforms for style-dirty layers.
    ///
    /// Hidden layers (`visible == false`) are **never** uploaded.
    pub fn sync_gpu(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        material_bind_group_layout: &wgpu::BindGroupLayout,
    ) -> usize {
        let mut uploaded_layers = 0;

        for entry in self.layers.values_mut() {
            if !entry.visible {
                continue;
            }

            if entry.gpu_chunks.is_none() || entry.mesh_dirty {
                let mut gpu_list = Vec::with_capacity(entry.cpu_chunks.len());
                for chunk in &entry.cpu_chunks {
                    if chunk.vertices.is_empty() || chunk.indices.is_empty() {
                        continue;
                    }
                    let vertex_buffer =
                        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("havex-mesh-vb"),
                            contents: bytemuck::cast_slice(&chunk.vertices),
                            usage: wgpu::BufferUsages::VERTEX,
                        });
                    let index_buffer =
                        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("havex-mesh-ib"),
                            contents: bytemuck::cast_slice(&chunk.indices),
                            usage: wgpu::BufferUsages::INDEX,
                        });
                    let uniform = MeshMaterialUniform::build_with_bias(
                        entry.color_mode,
                        entry.shading_mode,
                        chunk.chunk_offset_rtc,
                        entry.project_origin_z,
                        mesh_depth_bias_for_order(entry.draw_order),
                    );
                    let uniform_buffer =
                        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("havex-mesh-mat-ub"),
                            contents: bytemuck::bytes_of(&uniform),
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        });
                    let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("havex-mesh-mat-bg"),
                        layout: material_bind_group_layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform_buffer.as_entire_binding(),
                        }],
                    });
                    let vram_bytes =
                        chunk.gpu_byte_size() + std::mem::size_of::<MeshMaterialUniform>() as u64;

                    gpu_list.push(GpuMeshChunk {
                        vertex_buffer,
                        index_buffer,
                        uniform_buffer,
                        uniform_bind_group,
                        index_count: chunk.indices.len() as u32,
                        triangle_count: chunk.triangle_count,
                        local_aabb_min: chunk.local_aabb_min,
                        local_aabb_max: chunk.local_aabb_max,
                        chunk_offset_rtc: chunk.chunk_offset_rtc,
                        vram_bytes,
                    });
                }

                entry.gpu_chunks = Some(gpu_list);
                entry.mesh_dirty = false;
                entry.style_dirty = false;
                entry.upload_count += 1;
                uploaded_layers += 1;
            } else if entry.style_dirty {
                if let Some(gpu_chunks) = &entry.gpu_chunks {
                    let depth_bias = mesh_depth_bias_for_order(entry.draw_order);
                    for chunk in gpu_chunks {
                        let uniform = MeshMaterialUniform::build_with_bias(
                            entry.color_mode,
                            entry.shading_mode,
                            chunk.chunk_offset_rtc,
                            entry.project_origin_z,
                            depth_bias,
                        );
                        queue.write_buffer(&chunk.uniform_buffer, 0, bytemuck::bytes_of(&uniform));
                    }
                }
                entry.style_dirty = false;
            }
        }

        uploaded_layers
    }

    /// Evict GPU buffers for a single layer, freeing its VRAM while preserving CPU chunks.
    ///
    /// Returns the number of VRAM bytes released (`0` if not resident).
    pub fn evict_layer(&mut self, layer_id: &str) -> u64 {
        if let Some(entry) = self.layers.get_mut(layer_id) {
            let freed = entry.resident_vram_bytes();
            entry.gpu_chunks = None;
            freed
        } else {
            0
        }
    }

    /// Evict GPU buffers for all currently hidden (`visible == false`) layers.
    ///
    /// Returns `(evicted_layer_count, freed_vram_bytes)`.
    pub fn evict_hidden(&mut self) -> (usize, u64) {
        let mut evicted = 0usize;
        let mut freed_bytes = 0u64;
        for entry in self.layers.values_mut() {
            if !entry.visible && entry.gpu_chunks.is_some() {
                freed_bytes += entry.resident_vram_bytes();
                entry.gpu_chunks = None;
                evicted += 1;
            }
        }
        (evicted, freed_bytes)
    }

    /// Record indexed draw calls for all visible uploaded mesh chunks passing CPU frustum culling,
    /// ordered from lowest to highest `draw_order` (higher rank draws last with micro depth bias).
    pub fn draw_visible<'a>(
        &'a self,
        render_pass: &mut wgpu::RenderPass<'a>,
        frustum: &Frustum64,
    ) -> MeshDrawStats {
        let mut stats = MeshDrawStats::default();
        let mut ordered: Vec<&MeshLayerEntry> = self
            .layers
            .values()
            .filter(|e| e.visible && e.gpu_chunks.is_some())
            .collect();
        ordered.sort_by(|a, b| {
            a.draw_order
                .cmp(&b.draw_order)
                .then_with(|| a.layer_id.cmp(&b.layer_id))
        });

        for entry in ordered {
            let Some(gpu_chunks) = &entry.gpu_chunks else {
                continue;
            };
            for chunk in gpu_chunks {
                if !frustum.intersects_aabb_rtc(chunk.local_aabb_min, chunk.local_aabb_max) {
                    stats.culled_chunks += 1;
                    continue;
                }
                render_pass.set_bind_group(1, &chunk.uniform_bind_group, &[]);
                render_pass.set_vertex_buffer(0, chunk.vertex_buffer.slice(..));
                render_pass
                    .set_index_buffer(chunk.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                render_pass.draw_indexed(0..chunk.index_count, 0, 0..1);

                stats.visible_chunks += 1;
                stats.drawn_triangles += chunk.triangle_count;
            }
        }

        stats
    }
}
