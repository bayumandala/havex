use crate::camera::Frustum64;
use crate::error::RenderError;
use bytemuck::{Pod, Zeroable};
use havex_geom::{Aabb3, TinMesh};
use std::collections::HashMap;

/// Default spatial chunk size targeting 32k–64k triangles per chunk (`DEC-011`).
pub const DEFAULT_CHUNK_TARGET_TRIANGLES: usize = 48_000;

/// Compact indexed GPU vertex for filled TIN meshes (20 bytes, 4-byte aligned).
///
/// Coordinates are stored in RTC `f32` (`world_f64 - origin_f64`) to eliminate UTM jitter.
/// Flat normals are computed in the fragment shader via `dpdx`/`dpdy`, while `normal_snorm8`
/// stores the area-weighted smooth vertex normal packed as `Snorm8x4` for optional smooth shading.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct MeshVertex {
    pub position_rtc: [f32; 3],
    /// Packed unit normal (`VertexFormat::Snorm8x4` -> `vec4<f32>` in `[-1, 1]`; `w = 0`).
    pub normal_snorm8: [i8; 4],
    /// Vertical deviation `dz = Z_actual - Z_design` in meters for overdig/underdig mode (`0.0` if unused).
    pub deviation: f32,
}

#[inline]
fn pack_normal_snorm8(n: [f32; 3]) -> [i8; 4] {
    [
        (n[0].clamp(-1.0, 1.0) * 127.0).round() as i8,
        (n[1].clamp(-1.0, 1.0) * 127.0).round() as i8,
        (n[2].clamp(-1.0, 1.0) * 127.0).round() as i8,
        0,
    ]
}

impl MeshVertex {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Snorm8x4,
        2 => Float32
    ];

    /// Vertex buffer layout descriptor for `wgpu` render pipelines.
    pub fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// Convert a single `f64` UTM world point to RTC `f32` by subtracting `origin` in `f64` first.
#[inline]
pub fn world_to_rtc_f32(world: [f64; 3], origin: [f64; 3]) -> [f32; 3] {
    [
        (world[0] - origin[0]) as f32,
        (world[1] - origin[1]) as f32,
        (world[2] - origin[2]) as f32,
    ]
}

/// Reconstruct an approximate `f64` world point from an RTC `f32` coordinate and its `origin`.
#[inline]
pub fn rtc_f32_to_world_f64(rtc: [f32; 3], origin: [f64; 3]) -> [f64; 3] {
    [
        origin[0] + f64::from(rtc[0]),
        origin[1] + f64::from(rtc[1]),
        origin[2] + f64::from(rtc[2]),
    ]
}

/// Compute a stable `f64` project origin at the center of an `Aabb3`.
#[inline]
pub fn compute_project_origin(aabb: Aabb3) -> [f64; 3] {
    [
        0.5 * (aabb.min.x + aabb.max.x),
        0.5 * (aabb.min.y + aabb.max.y),
        0.5 * (aabb.min.z + aabb.max.z),
    ]
}

/// Configuration for building spatial chunks from a [`TinMesh`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChunkBuildOptions {
    /// Maximum target triangles per spatial chunk (recommended 32,000–64,000).
    pub target_triangles_per_chunk: usize,
    /// Global project origin `[E, N, Z]` in `f64` UTM coordinates.
    pub project_origin: [f64; 3],
    /// If `true`, each chunk uses its own AABB center as vertex RTC origin and stores
    /// `chunk_offset_rtc` relative to `project_origin` (useful for multi-kilometer corridors).
    pub per_chunk_rtc: bool,
}

impl ChunkBuildOptions {
    pub const fn new(project_origin: [f64; 3]) -> Self {
        Self {
            target_triangles_per_chunk: DEFAULT_CHUNK_TARGET_TRIANGLES,
            project_origin,
            per_chunk_rtc: false,
        }
    }
}

/// CPU-side spatial chunk of a `TinMesh`, ready for lazy GPU upload and CPU frustum culling.
#[derive(Debug, Clone)]
pub struct SpatialChunk {
    pub chunk_index: usize,
    /// Vertex RTC origin in `f64` UTM space (equals `project_origin` unless `per_chunk_rtc` is enabled).
    pub vertex_origin: [f64; 3],
    /// Offset from `project_origin` to `vertex_origin` in RTC `f32` space (zero when sharing `project_origin`).
    pub chunk_offset_rtc: [f32; 3],
    /// Tight chunk AABB min in `project_origin` RTC `f64` space (for CPU frustum culling).
    pub local_aabb_min: [f64; 3],
    /// Tight chunk AABB max in `project_origin` RTC `f64` space (for CPU frustum culling).
    pub local_aabb_max: [f64; 3],
    /// Deduplicated chunk-local RTC vertices.
    pub vertices: Vec<MeshVertex>,
    /// Chunk-local indexed triangles (`len == 3 * triangle_count`).
    pub indices: Vec<u32>,
    pub triangle_count: usize,
}

impl SpatialChunk {
    /// Estimated GPU VRAM footprint (vertex buffer + index buffer) in bytes.
    #[inline]
    pub fn gpu_byte_size(&self) -> u64 {
        let v_bytes = (self.vertices.len() * std::mem::size_of::<MeshVertex>()) as u64;
        let i_bytes = (self.indices.len() * std::mem::size_of::<u32>()) as u64;
        v_bytes + i_bytes
    }
}

#[derive(Clone, Copy)]
struct TriEntry {
    tri_idx: usize,
    centroid: [f64; 3],
}

/// Partition a `TinMesh` into spatially coherent chunks with local AABBs and RTC `f32` vertices.
///
/// Optionally attaches per-vertex vertical deviations (`deviations.len() == mesh.vertices.len()`)
/// for overdig/underdig color mapping (`DEC-007`).
pub fn build_spatial_chunks(
    mesh: &TinMesh,
    deviations: Option<&[f64]>,
    options: &ChunkBuildOptions,
) -> Result<Vec<SpatialChunk>, RenderError> {
    if options.target_triangles_per_chunk == 0 {
        return Err(RenderError::InvalidChunkTargetTriangles(0));
    }
    if !options.project_origin.iter().all(|v| v.is_finite()) {
        return Err(RenderError::InvalidOrigin(
            options.project_origin[0],
            options.project_origin[1],
            options.project_origin[2],
        ));
    }
    if let Some(devs) = deviations {
        if devs.len() != mesh.vertices.len() {
            return Err(RenderError::InvalidDeviationCount {
                expected: mesh.vertices.len(),
                actual: devs.len(),
            });
        }
    }
    if mesh.triangles.is_empty() {
        return Ok(Vec::new());
    }

    let vcount = mesh.vertices.len();
    let origin = options.project_origin;

    // 1. Validate indices, accumulate area-weighted smooth vertex normals in f64 local space,
    //    and compute triangle centroids in project_origin RTC space.
    let mut smooth_normals = vec![[0.0_f64; 3]; vcount];
    let mut entries = Vec::with_capacity(mesh.triangles.len());

    for (t_idx, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
        let (u0, u1, u2) = (i0 as usize, i1 as usize, i2 as usize);
        if u0 >= vcount {
            return Err(RenderError::MeshIndexOutOfBounds {
                triangle: t_idx,
                vertex_index: i0,
                vertex_count: vcount,
            });
        }
        if u1 >= vcount {
            return Err(RenderError::MeshIndexOutOfBounds {
                triangle: t_idx,
                vertex_index: i1,
                vertex_count: vcount,
            });
        }
        if u2 >= vcount {
            return Err(RenderError::MeshIndexOutOfBounds {
                triangle: t_idx,
                vertex_index: i2,
                vertex_count: vcount,
            });
        }

        let p0 = [
            mesh.vertices[u0][0] - origin[0],
            mesh.vertices[u0][1] - origin[1],
            mesh.vertices[u0][2] - origin[2],
        ];
        let p1 = [
            mesh.vertices[u1][0] - origin[0],
            mesh.vertices[u1][1] - origin[1],
            mesh.vertices[u1][2] - origin[2],
        ];
        let p2 = [
            mesh.vertices[u2][0] - origin[0],
            mesh.vertices[u2][1] - origin[1],
            mesh.vertices[u2][2] - origin[2],
        ];

        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let mut cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        // Enforce upward-facing normal convention for 2.5D terrain surfaces.
        if cross[2] < 0.0 {
            cross = [-cross[0], -cross[1], -cross[2]];
        }
        for &vi in &[u0, u1, u2] {
            smooth_normals[vi][0] += cross[0];
            smooth_normals[vi][1] += cross[1];
            smooth_normals[vi][2] += cross[2];
        }

        entries.push(TriEntry {
            tri_idx: t_idx,
            centroid: [
                (p0[0] + p1[0] + p2[0]) / 3.0,
                (p0[1] + p1[1] + p2[1]) / 3.0,
                (p0[2] + p1[2] + p2[2]) / 3.0,
            ],
        });
    }

    let unit_normals: Vec<[i8; 4]> = smooth_normals
        .into_iter()
        .map(|n| {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len > 1e-18 && len.is_finite() {
                pack_normal_snorm8([
                    (n[0] / len) as f32,
                    (n[1] / len) as f32,
                    (n[2] / len) as f32,
                ])
            } else {
                [0, 0, 127, 0]
            }
        })
        .collect();

    // 2. Recursively partition triangles along the longest centroid axis until each slice
    //    has <= target_triangles_per_chunk.
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut stack: Vec<(usize, usize)> = vec![(0, entries.len())];
    while let Some((start, end)) = stack.pop() {
        let len = end - start;
        if len <= options.target_triangles_per_chunk {
            ranges.push((start, end));
            continue;
        }
        let mut cmin = [f64::INFINITY; 3];
        let mut cmax = [f64::NEG_INFINITY; 3];
        for e in &entries[start..end] {
            for k in 0..3 {
                cmin[k] = cmin[k].min(e.centroid[k]);
                cmax[k] = cmax[k].max(e.centroid[k]);
            }
        }
        let dx = cmax[0] - cmin[0];
        let dy = cmax[1] - cmin[1];
        let dz = cmax[2] - cmin[2];
        let axis = if dx >= dy && dx >= dz {
            0
        } else if dy >= dz {
            1
        } else {
            2
        };

        let mid = start + len / 2;
        entries[start..end].select_nth_unstable_by(mid - start, |a, b| {
            a.centroid[axis]
                .total_cmp(&b.centroid[axis])
                .then_with(|| a.tri_idx.cmp(&b.tri_idx))
        });

        // Push right first so left is processed first (deterministic order).
        stack.push((mid, end));
        stack.push((start, mid));
    }

    // 3. Build deduplicated chunk-local vertex/index buffers and tight RTC AABBs.
    let mut chunks = Vec::with_capacity(ranges.len());
    for (chunk_index, (start, end)) in ranges.into_iter().enumerate() {
        let slice = &entries[start..end];
        let mut local_min = [f64::INFINITY; 3];
        let mut local_max = [f64::NEG_INFINITY; 3];

        for entry in slice {
            let tri = mesh.triangles[entry.tri_idx];
            for &vi in &tri {
                let w = mesh.vertices[vi as usize];
                for k in 0..3 {
                    let v = w[k] - origin[k];
                    local_min[k] = local_min[k].min(v);
                    local_max[k] = local_max[k].max(v);
                }
            }
        }

        let vertex_origin = if options.per_chunk_rtc {
            [
                origin[0] + 0.5 * (local_min[0] + local_max[0]),
                origin[1] + 0.5 * (local_min[1] + local_max[1]),
                origin[2] + 0.5 * (local_min[2] + local_max[2]),
            ]
        } else {
            origin
        };
        let chunk_offset_rtc = world_to_rtc_f32(vertex_origin, origin);

        let mut remap: HashMap<u32, u32> = HashMap::with_capacity(slice.len().min(vcount));
        let mut vertices: Vec<MeshVertex> = Vec::with_capacity(slice.len().min(vcount));
        let mut indices: Vec<u32> = Vec::with_capacity(slice.len() * 3);

        for entry in slice {
            let tri = mesh.triangles[entry.tri_idx];
            for &global_vi in &tri {
                let local_vi = match remap.get(&global_vi) {
                    Some(&idx) => idx,
                    None => {
                        let idx = vertices.len() as u32;
                        let g = global_vi as usize;
                        let pos = world_to_rtc_f32(mesh.vertices[g], vertex_origin);
                        let dev = deviations.map_or(0.0_f32, |d| d[g] as f32);
                        vertices.push(MeshVertex {
                            position_rtc: pos,
                            normal_snorm8: unit_normals[g],
                            deviation: dev,
                        });
                        remap.insert(global_vi, idx);
                        idx
                    }
                };
                indices.push(local_vi);
            }
        }

        chunks.push(SpatialChunk {
            chunk_index,
            vertex_origin,
            chunk_offset_rtc,
            local_aabb_min: local_min,
            local_aabb_max: local_max,
            vertices,
            indices,
            triangle_count: slice.len(),
        });
    }

    Ok(chunks)
}

/// CPU frustum culling: return indices of all chunks whose RTC AABB intersects `frustum`.
pub fn cull_chunks(chunks: &[SpatialChunk], frustum: &Frustum64) -> Vec<usize> {
    let mut visible = Vec::with_capacity(chunks.len());
    for (idx, chunk) in chunks.iter().enumerate() {
        if frustum.intersects_aabb_rtc(chunk.local_aabb_min, chunk.local_aabb_max) {
            visible.push(idx);
        }
    }
    visible
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_vertex_is_20_bytes_and_packs_unit_normal() {
        assert_eq!(std::mem::size_of::<MeshVertex>(), 20);
        let packed = pack_normal_snorm8([0.0, -0.6, 0.8]);
        assert_eq!(packed, [0, -76, 102, 0]);
        assert_eq!(pack_normal_snorm8([0.0, 0.0, 1.0]), [0, 0, 127, 0]);
    }
}
