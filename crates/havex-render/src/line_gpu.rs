use crate::camera::Frustum64;
use crate::chunk::world_to_rtc_f32;
use crate::error::RenderError;
use bytemuck::{Pod, Zeroable};
use havex_geom::{canonical_edge, BoundaryFeature, ContourResult, TinMesh};
use std::collections::{BTreeMap, HashSet};
use wgpu::util::DeviceExt;

/// Semantic kind of line overlay, stored independently from filled TIN mesh buffers (`DEC-011`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LineKind {
    Wireframe,
    Breaklines,
    ContourMajor,
    ContourMinor,
    Boundary,
}

/// GPU vertex for `LineList` overlays (28 bytes, 4-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct LineVertex {
    pub position_rtc: [f32; 3],
    pub color: [f32; 4],
}

impl LineVertex {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x4
    ];

    pub fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// Line shader uniform containing the small reverse-Z depth bias (16 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct LineUniform {
    /// `params[0]`: reverse-Z depth bias (positive value nudges lines slightly closer to near=1.0).
    pub params: [f32; 4],
}

impl Default for LineUniform {
    fn default() -> Self {
        Self {
            params: [1e-4, 0.0, 0.0, 0.0],
        }
    }
}

/// CPU-side `LineList` geometry in RTC `f32` space with an RTC `f64` AABB for frustum culling.
#[derive(Debug, Clone, Default)]
pub struct LineGeometry {
    /// Pairs of vertices forming disconnected line segments (`len % 2 == 0`).
    pub vertices: Vec<LineVertex>,
    pub local_aabb_min: [f64; 3],
    pub local_aabb_max: [f64; 3],
}

impl LineGeometry {
    #[inline]
    pub fn segment_count(&self) -> usize {
        self.vertices.len() / 2
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.vertices.len() < 2
    }

    #[inline]
    pub fn gpu_byte_size(&self) -> u64 {
        (self.vertices.len() * std::mem::size_of::<LineVertex>()) as u64
    }

    fn push_world_segment(
        &mut self,
        a_world: [f64; 3],
        b_world: [f64; 3],
        origin: [f64; 3],
        color: [f32; 4],
        has_points: &mut bool,
    ) {
        let a_local = [
            a_world[0] - origin[0],
            a_world[1] - origin[1],
            a_world[2] - origin[2],
        ];
        let b_local = [
            b_world[0] - origin[0],
            b_world[1] - origin[1],
            b_world[2] - origin[2],
        ];
        if !*has_points {
            self.local_aabb_min = a_local;
            self.local_aabb_max = a_local;
            *has_points = true;
        }
        for p in [a_local, b_local] {
            for k in 0..3 {
                self.local_aabb_min[k] = self.local_aabb_min[k].min(p[k]);
                self.local_aabb_max[k] = self.local_aabb_max[k].max(p[k]);
            }
        }
        self.vertices.push(LineVertex {
            position_rtc: world_to_rtc_f32(a_world, origin),
            color,
        });
        self.vertices.push(LineVertex {
            position_rtc: world_to_rtc_f32(b_world, origin),
            color,
        });
    }
}

/// Build deduplicated wireframe edges from a `TinMesh` in RTC `f32` space.
pub fn build_wireframe_lines(mesh: &TinMesh, origin: [f64; 3], color: [f32; 4]) -> LineGeometry {
    let mut geom = LineGeometry::default();
    let mut seen: HashSet<[u32; 2]> = HashSet::with_capacity(mesh.triangles.len() * 2);
    let mut has_points = false;

    for &[i0, i1, i2] in &mesh.triangles {
        for edge in [
            canonical_edge(i0, i1),
            canonical_edge(i1, i2),
            canonical_edge(i2, i0),
        ] {
            if seen.insert(edge) {
                if let (Some(&a), Some(&b)) = (
                    mesh.vertices.get(edge[0] as usize),
                    mesh.vertices.get(edge[1] as usize),
                ) {
                    geom.push_world_segment(a, b, origin, color, &mut has_points);
                }
            }
        }
    }
    geom
}

/// Build breakline segments from `TinMesh::breakline_edges` in RTC `f32` space.
pub fn build_breakline_lines(mesh: &TinMesh, origin: [f64; 3], color: [f32; 4]) -> LineGeometry {
    let mut geom = LineGeometry::default();
    geom.vertices.reserve(mesh.breakline_edges.len() * 2);
    let mut has_points = false;

    for &[u, v] in &mesh.breakline_edges {
        if let (Some(&a), Some(&b)) = (mesh.vertices.get(u as usize), mesh.vertices.get(v as usize))
        {
            geom.push_world_segment(a, b, origin, color, &mut has_points);
        }
    }
    geom
}

/// Build separate major and minor contour line geometries from M4.1 [`ContourResult`].
pub fn build_contour_lines(
    contours: &ContourResult,
    origin: [f64; 3],
    major_color: [f32; 4],
    minor_color: [f32; 4],
) -> (LineGeometry, LineGeometry) {
    let mut major = LineGeometry::default();
    let mut minor = LineGeometry::default();
    let mut has_major = false;
    let mut has_minor = false;

    for poly in &contours.polylines {
        let n = poly.points.len();
        if n < 2 {
            continue;
        }
        let segs = poly.segment_count();
        let (target, color, has_pts) = if poly.is_major {
            (&mut major, major_color, &mut has_major)
        } else {
            (&mut minor, minor_color, &mut has_minor)
        };
        for i in 0..segs {
            let a = poly.points[i];
            let b = poly.points[(i + 1) % n];
            target.push_world_segment([a.x, a.y, a.z], [b.x, b.y, b.z], origin, color, has_pts);
        }
    }

    (major, minor)
}

/// Build closed boundary polygon lines (exterior + holes) from [`BoundaryFeature`]s.
/// Uses each feature's per-vertex `Z` (`exterior_z` / `holes_z`) when present, falling back to `elevation_z`.
pub fn build_boundary_lines(
    boundaries: &[BoundaryFeature],
    origin: [f64; 3],
    elevation_z: f64,
    color: [f32; 4],
) -> LineGeometry {
    let mut geom = LineGeometry::default();
    let mut has_points = false;

    for feat in boundaries {
        let ext = &feat.polygon.exterior;
        let ext_n = ext.len();
        if ext_n >= 2 {
            for i in 0..ext_n {
                let next = (i + 1) % ext_n;
                let a = ext[i];
                let b = ext[next];
                let az = feat.exterior_vertex_z(i, elevation_z);
                let bz = feat.exterior_vertex_z(next, elevation_z);
                geom.push_world_segment(
                    [a.x, a.y, az],
                    [b.x, b.y, bz],
                    origin,
                    color,
                    &mut has_points,
                );
            }
        }
        for (hole_idx, hole) in feat.polygon.holes.iter().enumerate() {
            let n = hole.len();
            if n < 2 {
                continue;
            }
            for i in 0..n {
                let next = (i + 1) % n;
                let a = hole[i];
                let b = hole[next];
                let az = feat.hole_vertex_z(hole_idx, i, elevation_z);
                let bz = feat.hole_vertex_z(hole_idx, next, elevation_z);
                geom.push_world_segment(
                    [a.x, a.y, az],
                    [b.x, b.y, bz],
                    origin,
                    color,
                    &mut has_points,
                );
            }
        }
    }
    geom
}

/// Key uniquely identifying a line overlay belonging to a layer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineOverlayKey {
    pub layer_id: String,
    pub kind: LineKind,
}

impl LineOverlayKey {
    pub fn new(layer_id: impl Into<String>, kind: LineKind) -> Self {
        Self {
            layer_id: layer_id.into(),
            kind,
        }
    }
}

struct GpuLineBuffer {
    vertex_buffer: wgpu::Buffer,
    vertex_count: u32,
    segment_count: usize,
    local_aabb_min: [f64; 3],
    local_aabb_max: [f64; 3],
    vram_bytes: u64,
}

/// CPU + optional GPU state for an independent line overlay.
pub struct LineLayerEntry {
    pub key: LineOverlayKey,
    pub visible: bool,
    pub cpu_geom: LineGeometry,
    pub dirty: bool,
    pub upload_count: u64,
    gpu_buffer: Option<GpuLineBuffer>,
}

impl LineLayerEntry {
    #[inline]
    pub fn is_uploaded(&self) -> bool {
        self.gpu_buffer.is_some()
    }

    #[inline]
    pub fn resident_vram_bytes(&self) -> u64 {
        self.gpu_buffer.as_ref().map_or(0, |b| b.vram_bytes)
    }
}

/// Draw statistics emitted per frame for line overlays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineDrawStats {
    pub visible_overlays: usize,
    pub culled_overlays: usize,
    pub drawn_segments: usize,
}

/// Manages wireframe, breakline, contour, and boundary line overlays completely independently
/// from [`crate::mesh_gpu::MeshLayerManager`].
#[derive(Default)]
pub struct LineLayerManager {
    overlays: BTreeMap<LineOverlayKey, LineLayerEntry>,
}

impl LineLayerManager {
    pub fn new() -> Self {
        Self {
            overlays: BTreeMap::new(),
        }
    }

    /// Insert or replace a line overlay's CPU geometry (lazy GPU upload).
    pub fn upsert_overlay(
        &mut self,
        layer_id: impl Into<String>,
        kind: LineKind,
        geometry: LineGeometry,
        visible: bool,
    ) {
        let key = LineOverlayKey::new(layer_id, kind);
        let prev_uploads = self.overlays.get(&key).map_or(0, |e| e.upload_count);
        self.overlays.insert(
            key.clone(),
            LineLayerEntry {
                key,
                visible,
                cpu_geom: geometry,
                dirty: true,
                upload_count: prev_uploads,
                gpu_buffer: None,
            },
        );
    }

    /// Toggle visibility of a line overlay (never touches any mesh layer).
    pub fn set_visibility(
        &mut self,
        layer_id: &str,
        kind: LineKind,
        visible: bool,
    ) -> Result<(), RenderError> {
        let key = LineOverlayKey::new(layer_id, kind);
        let entry = self
            .overlays
            .get_mut(&key)
            .ok_or_else(|| RenderError::LayerNotFound(format!("{layer_id}:{kind:?}")))?;
        entry.visible = visible;
        Ok(())
    }

    /// Remove all line overlays associated with `layer_id`.
    pub fn remove_layer_overlays(&mut self, layer_id: &str) -> usize {
        let keys: Vec<LineOverlayKey> = self
            .overlays
            .keys()
            .filter(|k| k.layer_id == layer_id)
            .cloned()
            .collect();
        let count = keys.len();
        for k in keys {
            self.overlays.remove(&k);
        }
        count
    }

    #[inline]
    pub fn get(&self, layer_id: &str, kind: LineKind) -> Option<&LineLayerEntry> {
        let key = LineOverlayKey::new(layer_id, kind);
        self.overlays.get(&key)
    }

    #[inline]
    pub fn resident_vram_bytes(&self) -> u64 {
        self.overlays
            .values()
            .map(|e| e.resident_vram_bytes())
            .sum()
    }

    /// Lazily upload visible line overlays to GPU VRAM.
    pub fn sync_gpu(&mut self, device: &wgpu::Device) -> usize {
        let mut uploaded = 0;
        for entry in self.overlays.values_mut() {
            if !entry.visible {
                continue;
            }
            if entry.gpu_buffer.is_none() || entry.dirty {
                if entry.cpu_geom.is_empty() {
                    entry.gpu_buffer = None;
                    entry.dirty = false;
                    continue;
                }
                let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("havex-line-vb"),
                    contents: bytemuck::cast_slice(&entry.cpu_geom.vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                let vram_bytes = entry.cpu_geom.gpu_byte_size();
                entry.gpu_buffer = Some(GpuLineBuffer {
                    vertex_buffer,
                    vertex_count: entry.cpu_geom.vertices.len() as u32,
                    segment_count: entry.cpu_geom.segment_count(),
                    local_aabb_min: entry.cpu_geom.local_aabb_min,
                    local_aabb_max: entry.cpu_geom.local_aabb_max,
                    vram_bytes,
                });
                entry.dirty = false;
                entry.upload_count += 1;
                uploaded += 1;
            }
        }
        uploaded
    }

    /// Evict GPU buffers for all hidden line overlays.
    pub fn evict_hidden(&mut self) -> (usize, u64) {
        let mut evicted = 0usize;
        let mut freed = 0u64;
        for entry in self.overlays.values_mut() {
            if !entry.visible && entry.gpu_buffer.is_some() {
                freed += entry.resident_vram_bytes();
                entry.gpu_buffer = None;
                evicted += 1;
            }
        }
        (evicted, freed)
    }

    /// Draw all visible line overlays passing CPU frustum culling.
    pub fn draw_visible<'a>(
        &'a self,
        render_pass: &mut wgpu::RenderPass<'a>,
        frustum: &Frustum64,
    ) -> LineDrawStats {
        let mut stats = LineDrawStats::default();
        for entry in self.overlays.values() {
            if !entry.visible {
                continue;
            }
            let Some(gpu) = &entry.gpu_buffer else {
                continue;
            };
            if !frustum.intersects_aabb_rtc(gpu.local_aabb_min, gpu.local_aabb_max) {
                stats.culled_overlays += 1;
                continue;
            }
            render_pass.set_vertex_buffer(0, gpu.vertex_buffer.slice(..));
            render_pass.draw(0..gpu.vertex_count, 0..1);
            stats.visible_overlays += 1;
            stats.drawn_segments += gpu.segment_count;
        }
        stats
    }
}
