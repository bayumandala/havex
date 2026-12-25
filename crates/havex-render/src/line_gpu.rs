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

/// Default screen-space stroke width (pixels) for solid 3D line overlays.
pub const DEFAULT_LINE_WIDTH_PX: f32 = 1.5;

/// Screen-space visual style for a 3D line segment (width + optional dash pattern).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineStyle {
    /// Line thickness in screen pixels (clamped to >= 1.0 in shader).
    pub width_px: f32,
    /// Dash pattern `[dash1_px, gap1_px, dash2_px, gap2_px]`; `dash1_px <= 0.0` means solid.
    pub dash_pattern: [f32; 4],
}

impl Default for LineStyle {
    fn default() -> Self {
        Self {
            width_px: DEFAULT_LINE_WIDTH_PX,
            dash_pattern: [0.0; 4],
        }
    }
}

/// GPU per-segment instance for instanced screen-space thick/dashed line quads (44 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct LineSegment {
    pub start_rtc: [f32; 3],
    pub end_rtc: [f32; 3],
    /// Packed sRGB RGBA8 color (`VertexFormat::Unorm8x4` -> `vec4<f32>` in shader).
    pub color_rgba8: [u8; 4],
    /// `[width_px, dist_start_m, dist_end_m]`
    pub style: [f32; 3],
    /// Packed dash pattern `[dash1, gap1, dash2, gap2]` in 0.5 px units (`0` = solid).
    pub dash_half_px: [u8; 4],
}

#[inline]
pub(crate) fn pack_rgba8(color: [f32; 4]) -> [u8; 4] {
    [
        (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[inline]
fn pack_dash_half_px(dash: [f32; 4]) -> [u8; 4] {
    [
        (dash[0].clamp(0.0, 127.5) * 2.0).round() as u8,
        (dash[1].clamp(0.0, 127.5) * 2.0).round() as u8,
        (dash[2].clamp(0.0, 127.5) * 2.0).round() as u8,
        (dash[3].clamp(0.0, 127.5) * 2.0).round() as u8,
    ]
}

impl LineSegment {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Unorm8x4,
        3 => Float32x3,
        4 => Uint8x4
    ];

    pub fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRIBUTES,
        }
    }

    /// Unpack sRGB RGBA color in `[0.0, 1.0]`.
    #[inline]
    pub fn color_rgba(&self) -> [f32; 4] {
        [
            f32::from(self.color_rgba8[0]) / 255.0,
            f32::from(self.color_rgba8[1]) / 255.0,
            f32::from(self.color_rgba8[2]) / 255.0,
            f32::from(self.color_rgba8[3]) / 255.0,
        ]
    }

    /// Unpack dash pattern `[dash1_px, gap1_px, dash2_px, gap2_px]`.
    #[inline]
    pub fn dash_pattern_px(&self) -> [f32; 4] {
        [
            f32::from(self.dash_half_px[0]) * 0.5,
            f32::from(self.dash_half_px[1]) * 0.5,
            f32::from(self.dash_half_px[2]) * 0.5,
            f32::from(self.dash_half_px[3]) * 0.5,
        ]
    }
}

/// Line shader uniform containing reverse-Z depth bias and viewport dimensions (32 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct LineUniform {
    /// `params[0]`: reverse-Z depth bias (positive value nudges lines slightly closer to near=1.0).
    /// `params[1]`: vertex highlight mode (`> 0.5` draws crisp CAD vertex nodes in `point.wgsl`).
    pub params: [f32; 4],
    /// `[viewport_width, viewport_height, 1.0 / width, 1.0 / height]`
    pub viewport: [f32; 4],
}

impl LineUniform {
    pub fn with_viewport(width: u32, height: u32) -> Self {
        let w = (width.max(1)) as f32;
        let h = (height.max(1)) as f32;
        Self {
            params: [1e-4, 0.0, 0.0, 0.0],
            viewport: [w, h, 1.0 / w, 1.0 / h],
        }
    }

    /// Build a projection-aware line uniform so Orthographic linear depth nudges lines
    /// by ~2 cm instead of `1e-4 * 2 * ortho_half_depth` (~10 m).
    pub fn with_viewport_and_camera(
        width: u32,
        height: u32,
        camera: &crate::camera::Camera64,
    ) -> Self {
        let mut u = Self::with_viewport(width, height);
        if camera.projection == crate::camera::ProjectionMode::Orthographic {
            u.params[0] = (0.02 / (2.0 * camera.ortho_half_depth())) as f32;
        }
        u
    }
}

impl Default for LineUniform {
    fn default() -> Self {
        Self::with_viewport(1280, 720)
    }
}

/// CPU-side instanced line segment geometry in RTC `f32` space with an RTC `f64` AABB for frustum culling.
#[derive(Debug, Clone, Default)]
pub struct LineGeometry {
    /// Disconnected 3D line segment instances (each rendered as a 2-triangle screen-space quad).
    pub segments: Vec<LineSegment>,
    pub local_aabb_min: [f64; 3],
    pub local_aabb_max: [f64; 3],
}

impl LineGeometry {
    #[inline]
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    #[inline]
    pub fn gpu_byte_size(&self) -> u64 {
        (self.segments.len() * std::mem::size_of::<LineSegment>()) as u64
    }

    /// Free the CPU-side staging segment buffer (called after uploading to GPU VRAM).
    #[inline]
    pub fn release_cpu_segments(&mut self) {
        self.segments = Vec::new();
    }

    /// Push a styled 3D world-space line segment with explicit pixel width, polyline distance, and dash pattern.
    #[allow(clippy::too_many_arguments)]
    pub fn push_world_segment_styled(
        &mut self,
        a_world: [f64; 3],
        b_world: [f64; 3],
        origin: [f64; 3],
        color: [f32; 4],
        style: LineStyle,
        dist_start_m: f32,
        dist_end_m: f32,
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
        let width_px = if style.width_px.is_finite() {
            style.width_px.clamp(1.0, 16.0)
        } else {
            DEFAULT_LINE_WIDTH_PX
        };
        self.segments.push(LineSegment {
            start_rtc: world_to_rtc_f32(a_world, origin),
            end_rtc: world_to_rtc_f32(b_world, origin),
            color_rgba8: pack_rgba8(color),
            style: [width_px, dist_start_m, dist_end_m],
            dash_half_px: pack_dash_half_px(style.dash_pattern),
        });
    }

    /// Push a default solid 1.5 px 3D world-space line segment.
    pub fn push_world_segment(
        &mut self,
        a_world: [f64; 3],
        b_world: [f64; 3],
        origin: [f64; 3],
        color: [f32; 4],
        has_points: &mut bool,
    ) {
        let dx = b_world[0] - a_world[0];
        let dy = b_world[1] - a_world[1];
        let dz = b_world[2] - a_world[2];
        let len_m = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
        self.push_world_segment_styled(
            a_world,
            b_world,
            origin,
            color,
            LineStyle::default(),
            0.0,
            len_m,
            has_points,
        );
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
    geom.segments.reserve(mesh.breakline_edges.len());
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
    instance_buffer: wgpu::Buffer,
    instance_count: u32,
    segment_count: usize,
    local_aabb_min: [f64; 3],
    local_aabb_max: [f64; 3],
    vram_bytes: u64,
}

/// CPU + optional GPU state for an independent line overlay.
pub struct LineLayerEntry {
    pub key: LineOverlayKey,
    pub visible: bool,
    /// Display-order rank (higher draws later, winning coplanar ties).
    pub draw_order: i32,
    pub cpu_geom: LineGeometry,
    pub dirty: bool,
    pub upload_count: u64,
    /// `true` once `cpu_geom.segments` has been freed after GPU upload.
    pub cpu_released: bool,
    gpu_buffer: Option<GpuLineBuffer>,
}

impl LineLayerEntry {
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
    layer_orders: BTreeMap<String, i32>,
}

impl LineLayerManager {
    pub fn new() -> Self {
        Self {
            overlays: BTreeMap::new(),
            layer_orders: BTreeMap::new(),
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
        let draw_order = self.layer_orders.get(&key.layer_id).copied().unwrap_or(0);
        self.overlays.insert(
            key.clone(),
            LineLayerEntry {
                key,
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

    /// Set display-order rank for all line overlays belonging to `layer_id`.
    pub fn set_layer_draw_order(&mut self, layer_id: &str, draw_order: i32) {
        self.layer_orders.insert(layer_id.to_string(), draw_order);
        for (key, entry) in &mut self.overlays {
            if key.layer_id == layer_id {
                entry.draw_order = draw_order;
            }
        }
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
        self.layer_orders.remove(layer_id);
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

    /// Remove a single line overlay by `(layer_id, kind)`, freeing both CPU and GPU memory.
    pub fn remove_overlay(&mut self, layer_id: &str, kind: LineKind) -> bool {
        let key = LineOverlayKey::new(layer_id, kind);
        self.overlays.remove(&key).is_some()
    }

    /// Returns `true` if the overlay exists and still has either a live GPU buffer or CPU geometry.
    #[inline]
    pub fn has_renderable_overlay(&self, layer_id: &str, kind: LineKind) -> bool {
        self.get(layer_id, kind)
            .is_some_and(LineLayerEntry::has_renderable_data)
    }

    /// Total CPU staging bytes currently held across all line overlays.
    #[inline]
    pub fn resident_cpu_bytes(&self) -> u64 {
        self.overlays
            .values()
            .map(LineLayerEntry::resident_cpu_bytes)
            .sum()
    }

    /// Lazily upload visible line overlays to GPU VRAM and immediately release CPU staging segments.
    pub fn sync_gpu(&mut self, device: &wgpu::Device) -> usize {
        let mut uploaded = 0;
        for entry in self.overlays.values_mut() {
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
                        label: Some("havex-line-ib"),
                        contents: bytemuck::cast_slice(&entry.cpu_geom.segments),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                let vram_bytes = entry.cpu_geom.gpu_byte_size();
                let seg_count = entry.cpu_geom.segment_count();
                entry.gpu_buffer = Some(GpuLineBuffer {
                    instance_buffer,
                    instance_count: seg_count as u32,
                    segment_count: seg_count,
                    local_aabb_min: entry.cpu_geom.local_aabb_min,
                    local_aabb_max: entry.cpu_geom.local_aabb_max,
                    vram_bytes,
                });
                // Free CPU staging buffer immediately after GPU upload to keep RAM minimal.
                entry.cpu_geom.release_cpu_segments();
                entry.cpu_released = true;
                entry.dirty = false;
                entry.upload_count += 1;
                uploaded += 1;
            }
        }
        uploaded
    }

    /// Evict GPU buffers (and any leftover CPU staging buffers) for all hidden line overlays.
    pub fn evict_hidden(&mut self) -> (usize, u64) {
        let mut evicted = 0usize;
        let mut freed = 0u64;
        for entry in self.overlays.values_mut() {
            if !entry.visible {
                if entry.gpu_buffer.is_some() {
                    freed += entry.resident_vram_bytes();
                    entry.gpu_buffer = None;
                    evicted += 1;
                }
                if !entry.cpu_geom.is_empty() {
                    entry.cpu_geom.release_cpu_segments();
                    entry.cpu_released = true;
                }
            }
        }
        (evicted, freed)
    }

    /// Draw all visible line overlays passing CPU frustum culling, ordered by `draw_order`.
    pub fn draw_visible<'a>(
        &'a self,
        render_pass: &mut wgpu::RenderPass<'a>,
        frustum: &Frustum64,
    ) -> LineDrawStats {
        let mut stats = LineDrawStats::default();
        let mut ordered: Vec<&LineLayerEntry> = self
            .overlays
            .values()
            .filter(|e| e.visible && e.gpu_buffer.is_some())
            .collect();
        ordered.sort_by(|a, b| {
            a.draw_order
                .cmp(&b.draw_order)
                .then_with(|| a.key.layer_id.cmp(&b.key.layer_id))
                .then_with(|| a.key.kind.cmp(&b.key.kind))
        });

        for entry in ordered {
            let Some(gpu) = &entry.gpu_buffer else {
                continue;
            };
            if !frustum.intersects_aabb_rtc(gpu.local_aabb_min, gpu.local_aabb_max) {
                stats.culled_overlays += 1;
                continue;
            }
            render_pass.set_vertex_buffer(0, gpu.instance_buffer.slice(..));
            render_pass.draw(0..6, 0..gpu.instance_count);
            stats.visible_overlays += 1;
            stats.drawn_segments += gpu.segment_count;
        }
        stats
    }
}
