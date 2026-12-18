use crate::camera::{Camera64, Frustum64};
use crate::chunk::world_to_rtc_f32;
use crate::error::RenderError;
use bytemuck::{Pod, Zeroable};
use std::collections::BTreeMap;
use wgpu::util::DeviceExt;

/// Minimum point count before far-camera LOD prefix decimation activates.
/// Layers at or below this count always draw 100% of their points at every zoom level.
pub const POINT_LOD_MIN_COUNT: usize = 50_000;

/// Compact GPU per-point instance (16 bytes: 82% smaller than two 44-byte `LineSegment` cross ticks).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct PointInstance {
    pub pos_rtc: [f32; 3],
    /// Packed sRGB RGBA8 color (`VertexFormat::Unorm8x4` -> `vec4<f32>` in shader).
    pub color_rgba8: [u8; 4],
}

#[inline]
fn pack_rgba8(color: [f32; 4]) -> [u8; 4] {
    [
        (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

impl PointInstance {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Unorm8x4
    ];

    pub fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }

    #[inline]
    pub fn color_rgba(&self) -> [f32; 4] {
        [
            f32::from(self.color_rgba8[0]) / 255.0,
            f32::from(self.color_rgba8[1]) / 255.0,
            f32::from(self.color_rgba8[2]) / 255.0,
            f32::from(self.color_rgba8[3]) / 255.0,
        ]
    }
}

/// CPU-side point cloud staging geometry in RTC `f32` space with an RTC `f64` AABB.
#[derive(Debug, Clone, Default)]
pub struct PointGeometry {
    pub points: Vec<PointInstance>,
    pub local_aabb_min: [f64; 3],
    pub local_aabb_max: [f64; 3],
}

impl PointGeometry {
    #[inline]
    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    #[inline]
    pub fn gpu_byte_size(&self) -> u64 {
        (self.points.len() * std::mem::size_of::<PointInstance>()) as u64
    }

    /// Free CPU staging buffer immediately after GPU upload.
    #[inline]
    pub fn release_cpu_points(&mut self) {
        self.points = Vec::new();
    }

    /// Append a world-space `f64` survey point, converting to RTC `f32` and updating the RTC `f64` AABB.
    pub fn push_world_point(
        &mut self,
        world: [f64; 3],
        origin: [f64; 3],
        color: [f32; 4],
        has_points: &mut bool,
    ) {
        if !world[0].is_finite() || !world[1].is_finite() || !world[2].is_finite() {
            return;
        }
        let local = [
            world[0] - origin[0],
            world[1] - origin[1],
            world[2] - origin[2],
        ];
        if !*has_points {
            self.local_aabb_min = local;
            self.local_aabb_max = local;
            *has_points = true;
        } else {
            for k in 0..3 {
                self.local_aabb_min[k] = self.local_aabb_min[k].min(local[k]);
                self.local_aabb_max[k] = self.local_aabb_max[k].max(local[k]);
            }
        }
        self.points.push(PointInstance {
            pos_rtc: world_to_rtc_f32(world, origin),
            color_rgba8: pack_rgba8(color),
        });
    }

    /// Deterministically permute points so any prefix `0..k` is spatially uniform for
    /// zero-memory-overhead LOD drawing when the camera is zoomed far out.
    pub fn apply_deterministic_lod_order(&mut self) {
        let n = self.points.len();
        if n <= POINT_LOD_MIN_COUNT {
            return;
        }
        // Deterministic Fisher-Yates shuffle using a fixed SplitMix64 stream (bit-exact across runs).
        let mut state = 0x9e37_79b9_7f4a_7c15_u64 ^ (n as u64);
        for i in (1..n).rev() {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            let j = (z as usize) % (i + 1);
            self.points.swap(i, j);
        }
    }
}

/// Compute how many prefix instances to draw from a deterministically shuffled point buffer
/// based on camera distance vs. the layer's 3D diagonal (zero extra memory).
#[must_use]
pub fn compute_point_lod_draw_count(
    total_points: u32,
    local_aabb_min: [f64; 3],
    local_aabb_max: [f64; 3],
    camera: &Camera64,
) -> u32 {
    let total = total_points as usize;
    if total <= POINT_LOD_MIN_COUNT {
        return total_points;
    }
    let dx = local_aabb_max[0] - local_aabb_min[0];
    let dy = local_aabb_max[1] - local_aabb_min[1];
    let dz = local_aabb_max[2] - local_aabb_min[2];
    let diag = (dx * dx + dy * dy + dz * dz).sqrt().max(1.0);

    let center = glam::DVec3::new(
        0.5 * (local_aabb_min[0] + local_aabb_max[0]),
        0.5 * (local_aabb_min[1] + local_aabb_max[1]),
        0.5 * (local_aabb_min[2] + local_aabb_max[2]),
    );
    let dist = camera.eye_rtc().distance(center).max(1.0);

    // Full 100% density whenever camera is within 1.2x layer diagonal; smoothly decimate farther out.
    let full_dist = diag * 1.2;
    if dist <= full_dist {
        return total_points;
    }
    let ratio = (full_dist / dist).clamp(0.0, 1.0);
    let fraction = (ratio * ratio).clamp(0.08, 1.0);
    let target = ((total as f64) * fraction).round() as usize;
    target.clamp(POINT_LOD_MIN_COUNT, total) as u32
}

struct GpuPointBuffer {
    instance_buffer: wgpu::Buffer,
    instance_count: u32,
    local_aabb_min: [f64; 3],
    local_aabb_max: [f64; 3],
    vram_bytes: u64,
}

/// CPU staging + optional GPU state for an independent point cloud layer.
pub struct PointLayerEntry {
    pub layer_id: String,
    pub visible: bool,
    /// Display-order rank (higher draws later, winning coplanar ties).
    pub draw_order: i32,
    pub cpu_geom: PointGeometry,
    pub dirty: bool,
    pub upload_count: u64,
    pub cpu_released: bool,
    gpu_buffer: Option<GpuPointBuffer>,
}

impl PointLayerEntry {
    #[inline]
    pub fn is_uploaded(&self) -> bool {
        self.gpu_buffer.is_some()
    }

    #[inline]
    pub fn has_renderable_data(&self) -> bool {
        self.gpu_buffer.is_some() || !self.cpu_geom.is_empty()
    }

    #[inline]
    pub fn resident_vram_bytes(&self) -> u64 {
        self.gpu_buffer.as_ref().map_or(0, |b| b.vram_bytes)
    }

    #[inline]
    pub fn resident_cpu_bytes(&self) -> u64 {
        self.cpu_geom.gpu_byte_size()
    }
}

/// Draw statistics emitted per frame for point cloud layers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PointDrawStats {
    pub visible_layers: usize,
    pub culled_layers: usize,
    pub drawn_points: usize,
}

/// Manages 16-byte instanced point cloud buffers independently from meshes and lines.
#[derive(Default)]
pub struct PointLayerManager {
    layers: BTreeMap<String, PointLayerEntry>,
    layer_orders: BTreeMap<String, i32>,
}

impl PointLayerManager {
    pub fn new() -> Self {
        Self {
            layers: BTreeMap::new(),
            layer_orders: BTreeMap::new(),
        }
    }

    /// Insert or replace a point layer's CPU geometry (lazy GPU upload + LOD prefix ordering).
    pub fn upsert_layer(
        &mut self,
        layer_id: impl Into<String>,
        mut geometry: PointGeometry,
        visible: bool,
    ) {
        let id = layer_id.into();
        geometry.apply_deterministic_lod_order();
        let prev_uploads = self.layers.get(&id).map_or(0, |e| e.upload_count);
        let draw_order = self.layer_orders.get(&id).copied().unwrap_or(0);
        self.layers.insert(
            id.clone(),
            PointLayerEntry {
                layer_id: id,
                visible,
                draw_order,
                cpu_geom: geometry,
                dirty: true,
                upload_count: prev_uploads,
                cpu_released: false,
                gpu_buffer: None,
            },
        );
    }

    /// Set display-order rank for `layer_id`.
    pub fn set_draw_order(&mut self, layer_id: &str, draw_order: i32) {
        self.layer_orders.insert(layer_id.to_string(), draw_order);
        if let Some(entry) = self.layers.get_mut(layer_id) {
            entry.draw_order = draw_order;
        }
    }

    /// Toggle visibility of a point layer.
    pub fn set_visibility(&mut self, layer_id: &str, visible: bool) -> Result<(), RenderError> {
        let entry = self
            .layers
            .get_mut(layer_id)
            .ok_or_else(|| RenderError::LayerNotFound(layer_id.to_string()))?;
        entry.visible = visible;
        Ok(())
    }

    /// Remove a point layer, freeing both CPU staging and GPU VRAM immediately.
    pub fn remove_layer(&mut self, layer_id: &str) -> bool {
        self.layers.remove(layer_id).is_some()
    }

    #[inline]
    pub fn get(&self, layer_id: &str) -> Option<&PointLayerEntry> {
        self.layers.get(layer_id)
    }

    #[inline]
    pub fn has_renderable_layer(&self, layer_id: &str) -> bool {
        self.layers
            .get(layer_id)
            .is_some_and(PointLayerEntry::has_renderable_data)
    }

    #[inline]
    pub fn resident_vram_bytes(&self) -> u64 {
        self.layers
            .values()
            .map(PointLayerEntry::resident_vram_bytes)
            .sum()
    }

    #[inline]
    pub fn resident_cpu_bytes(&self) -> u64 {
        self.layers
            .values()
            .map(PointLayerEntry::resident_cpu_bytes)
            .sum()
    }

    /// Lazily upload visible point layers to GPU VRAM and immediately release CPU staging points.
    pub fn sync_gpu(&mut self, device: &wgpu::Device) -> usize {
        let mut uploaded = 0;
        for entry in self.layers.values_mut() {
            if !entry.visible {
                continue;
            }
            if entry.gpu_buffer.is_none() || entry.dirty {
                if entry.cpu_geom.is_empty() {
                    if !entry.cpu_released {
                        entry.gpu_buffer = None;
                    }
                    entry.dirty = false;
                    continue;
                }
                let instance_buffer =
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("havex-point-ib"),
                        contents: bytemuck::cast_slice(&entry.cpu_geom.points),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                let vram_bytes = entry.cpu_geom.gpu_byte_size();
                let count = entry.cpu_geom.point_count() as u32;
                entry.gpu_buffer = Some(GpuPointBuffer {
                    instance_buffer,
                    instance_count: count,
                    local_aabb_min: entry.cpu_geom.local_aabb_min,
                    local_aabb_max: entry.cpu_geom.local_aabb_max,
                    vram_bytes,
                });
                entry.cpu_geom.release_cpu_points();
                entry.cpu_released = true;
                entry.dirty = false;
                entry.upload_count += 1;
                uploaded += 1;
            }
        }
        uploaded
    }

    /// Evict GPU buffers and any leftover CPU staging buffers for all hidden point layers.
    pub fn evict_hidden(&mut self) -> (usize, u64) {
        let mut evicted = 0usize;
        let mut freed = 0u64;
        for entry in self.layers.values_mut() {
            if !entry.visible {
                if entry.gpu_buffer.is_some() {
                    freed += entry.resident_vram_bytes();
                    entry.gpu_buffer = None;
                    evicted += 1;
                }
                if !entry.cpu_geom.is_empty() {
                    entry.cpu_geom.release_cpu_points();
                    entry.cpu_released = true;
                }
            }
        }
        (evicted, freed)
    }

    /// Draw all visible point layers passing CPU frustum culling using zero-memory LOD prefix draws,
    /// ordered from lowest to highest `draw_order`.
    pub fn draw_visible<'a>(
        &'a self,
        render_pass: &mut wgpu::RenderPass<'a>,
        frustum: &Frustum64,
        camera: &Camera64,
    ) -> PointDrawStats {
        let mut stats = PointDrawStats::default();
        let mut ordered: Vec<&PointLayerEntry> = self
            .layers
            .values()
            .filter(|e| e.visible && e.gpu_buffer.is_some())
            .collect();
        ordered.sort_by(|a, b| {
            a.draw_order
                .cmp(&b.draw_order)
                .then_with(|| a.layer_id.cmp(&b.layer_id))
        });

        for entry in ordered {
            let Some(gpu) = &entry.gpu_buffer else {
                continue;
            };
            if !frustum.intersects_aabb_rtc(gpu.local_aabb_min, gpu.local_aabb_max) {
                stats.culled_layers += 1;
                continue;
            }
            let draw_count = compute_point_lod_draw_count(
                gpu.instance_count,
                gpu.local_aabb_min,
                gpu.local_aabb_max,
                camera,
            );
            if draw_count == 0 {
                continue;
            }
            render_pass.set_vertex_buffer(0, gpu.instance_buffer.slice(..));
            render_pass.draw(0..6, 0..draw_count);
            stats.visible_layers += 1;
            stats.drawn_points += draw_count as usize;
        }
        stats
    }
}
