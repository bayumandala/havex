use crate::aabb::Aabb3;
use crate::error::GeomError;
use crate::math::{triangle_area_2d_local, triangle_area_3d_local, LocalFrame, Vec3};
use crate::predicates::orient2d_local;
use crate::primitives::RawTriangleMesh;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Canonical undirected edge `[min(u, v), max(u, v)]`.
#[inline]
pub const fn canonical_edge(u: u32, v: u32) -> [u32; 2] {
    if u <= v {
        [u, v]
    } else {
        [v, u]
    }
}

/// Cache-friendly indexed 2.5D Triangulated Irregular Network (TIN) in full `f64` UTM coordinates.
///
/// Invariants:
/// - Every triangle `[i0, i1, i2]` is strictly counter-clockwise (CCW) in XY projection.
/// - Every triangle has 2D XY area `>= min_triangle_area` (default `1e-10 m^2`).
/// - `breakline_edges` contains unique canonical `[min, max]` edges sorted lexicographically.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinMesh {
    /// Original `f64` UTM coordinates `[Easting, Northing, RL]`.
    pub vertices: Vec<[f64; 3]>,
    /// CCW-oriented triangle vertex index triplets.
    pub triangles: Vec<[u32; 3]>,
    /// 3D axis-aligned bounding box of `vertices`.
    pub aabb: Aabb3,
    /// Locked constraint edges `[min, max]`, sorted and deduplicated.
    pub breakline_edges: Vec<[u32; 2]>,
}

impl TinMesh {
    /// Number of triangles in the mesh.
    #[inline]
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Number of vertices in the mesh.
    #[inline]
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Fetch a vertex as `Vec3` without panicking.
    #[inline]
    pub fn vertex_vec3(&self, idx: u32) -> Option<Vec3> {
        self.vertices
            .get(idx as usize)
            .copied()
            .map(Vec3::from_array)
    }

    /// Total 2D projected area (XY plane) in square meters.
    pub fn area_2d(&self) -> f64 {
        let mut total = 0.0;
        for &[i0, i1, i2] in &self.triangles {
            if let (Some(a), Some(b), Some(c)) = (
                self.vertex_vec3(i0),
                self.vertex_vec3(i1),
                self.vertex_vec3(i2),
            ) {
                total += triangle_area_2d_local(a, b, c);
            }
        }
        total
    }

    /// Total 3D surface area in square meters.
    pub fn area_3d(&self) -> f64 {
        let mut total = 0.0;
        for &[i0, i1, i2] in &self.triangles {
            if let (Some(a), Some(b), Some(c)) = (
                self.vertex_vec3(i0),
                self.vertex_vec3(i1),
                self.vertex_vec3(i2),
            ) {
                total += triangle_area_3d_local(a, b, c);
            }
        }
        total
    }

    /// 2D horizontal distance (XY) between two vertex indices.
    #[inline]
    pub fn edge_length_2d(&self, u: u32, v: u32) -> Option<f64> {
        let a = self.vertex_vec3(u)?;
        let b = self.vertex_vec3(v)?;
        Some(a.distance_2d(b))
    }

    /// 3D slope distance between two vertex indices.
    #[inline]
    pub fn edge_length_3d(&self, u: u32, v: u32) -> Option<f64> {
        let a = self.vertex_vec3(u)?;
        let b = self.vertex_vec3(v)?;
        Some(a.distance_3d(b))
    }

    /// Recompute `self.aabb` from `self.vertices`.
    pub fn recompute_aabb(&mut self) {
        let mut iter = self.vertices.iter().copied().map(Vec3::from_array);
        if let Some(first) = iter.next() {
            let mut bb = Aabb3::new(first, first);
            for p in iter {
                bb.expand_point(p);
            }
            self.aabb = bb;
        } else {
            self.aabb = Aabb3::new(Vec3::ZERO, Vec3::ZERO);
        }
    }

    /// Build a valid CCW `TinMesh` from a `RawTriangleMesh` (e.g., DXF `3DFACE`)
    /// using deterministic local spatial-hash vertex welding.
    pub fn from_raw_mesh(
        raw: &RawTriangleMesh,
        snap_tolerance: f64,
        min_triangle_area: f64,
    ) -> Result<Self, GeomError> {
        if !snap_tolerance.is_finite() || snap_tolerance < 0.0 {
            return Err(GeomError::InvalidTolerance(snap_tolerance));
        }
        if !min_triangle_area.is_finite() || min_triangle_area < 0.0 {
            return Err(GeomError::InvalidTolerance(min_triangle_area));
        }
        if raw.triangles.is_empty() {
            return Err(GeomError::EmptyInput);
        }

        let frame = LocalFrame::from_points(&raw.vertices).ok_or(GeomError::EmptyInput)?;

        let mut welded_vertices: Vec<[f64; 3]> = Vec::new();
        let mut welded_local: Vec<Vec3> = Vec::new();

        // Deterministic spatial hash buckets keyed by integer cell coordinates or exact f64 bits.
        let mut cell_buckets: BTreeMap<(i64, i64, i64), Vec<u32>> = BTreeMap::new();
        let mut exact_buckets: BTreeMap<(u64, u64, u64), u32> = BTreeMap::new();
        let tol_sq = snap_tolerance * snap_tolerance;
        let cell_size = if snap_tolerance > 0.0 {
            snap_tolerance
        } else {
            1.0
        };

        let mut weld_point = |p: Vec3| -> Result<(u32, Vec3), GeomError> {
            if !p.is_finite() {
                return Err(GeomError::NonFiniteCoordinate(p.x, p.y, p.z));
            }
            if snap_tolerance == 0.0 {
                let key = (p.x.to_bits(), p.y.to_bits(), p.z.to_bits());
                if let Some(&existing) = exact_buckets.get(&key) {
                    return Ok((
                        existing,
                        Vec3::from_array(welded_vertices[existing as usize]),
                    ));
                }
                let id = welded_vertices.len() as u32;
                welded_vertices.push(p.to_array());
                exact_buckets.insert(key, id);
                return Ok((id, p));
            }

            let lp = frame.to_local(p);
            let cx = (lp.x / cell_size).floor() as i64;
            let cy = (lp.y / cell_size).floor() as i64;
            let cz = (lp.z / cell_size).floor() as i64;

            let mut best: Option<(u32, f64)> = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(bucket) = cell_buckets.get(&(cx + dx, cy + dy, cz + dz)) {
                            for &cand in bucket {
                                if let Some(&cl) = welded_local.get(cand as usize) {
                                    let d2 = (lp - cl).length_sq();
                                    if d2 <= tol_sq {
                                        let replace = match best {
                                            None => true,
                                            Some((b_id, b_d2)) => {
                                                d2 < b_d2 || (d2 == b_d2 && cand < b_id)
                                            }
                                        };
                                        if replace {
                                            best = Some((cand, d2));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some((id, _)) = best {
                return Ok((id, Vec3::from_array(welded_vertices[id as usize])));
            }

            let id = welded_vertices.len() as u32;
            welded_vertices.push(p.to_array());
            welded_local.push(lp);
            cell_buckets.entry((cx, cy, cz)).or_default().push(id);
            Ok((id, p))
        };

        let mut triangles: Vec<[u32; 3]> = Vec::with_capacity(raw.triangles.len());
        for &[i0, i1, i2] in &raw.triangles {
            let Some(&p0) = raw.vertices.get(i0 as usize) else {
                continue;
            };
            let Some(&p1) = raw.vertices.get(i1 as usize) else {
                continue;
            };
            let Some(&p2) = raw.vertices.get(i2 as usize) else {
                continue;
            };

            let (w0, a) = weld_point(p0)?;
            let (w1, b) = weld_point(p1)?;
            let (w2, c) = weld_point(p2)?;
            if w0 == w1 || w1 == w2 || w2 == w0 {
                continue;
            }

            let orient = orient2d_local(a.xy(), b.xy(), c.xy(), frame);
            let area = 0.5 * orient.abs();
            if area < min_triangle_area || orient == 0.0 {
                continue;
            }

            let tri = if orient > 0.0 {
                [w0, w1, w2]
            } else {
                [w0, w2, w1]
            };
            triangles.push(canonical_ccw_triangle(tri));
        }

        if triangles.is_empty() {
            return Err(GeomError::DegenerateMesh(
                "no valid non-degenerate triangles remain after welding".to_string(),
            ));
        }

        triangles.sort_unstable();
        triangles.dedup();

        let mut mesh = Self {
            vertices: welded_vertices,
            triangles,
            aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
            breakline_edges: Vec::new(),
        };
        mesh.compact_vertices();
        mesh.recompute_aabb();
        Ok(mesh)
    }

    /// Remove vertices not referenced by any triangle and deterministically remap
    /// `triangles` and `breakline_edges`.
    pub fn compact_vertices(&mut self) {
        let mut used = vec![false; self.vertices.len()];
        for &[i0, i1, i2] in &self.triangles {
            if let Some(slot) = used.get_mut(i0 as usize) {
                *slot = true;
            }
            if let Some(slot) = used.get_mut(i1 as usize) {
                *slot = true;
            }
            if let Some(slot) = used.get_mut(i2 as usize) {
                *slot = true;
            }
        }

        let mut remap: Vec<Option<u32>> = vec![None; self.vertices.len()];
        let mut new_vertices: Vec<[f64; 3]> = Vec::with_capacity(self.vertices.len());
        for (old_idx, (&v, &is_used)) in self.vertices.iter().zip(used.iter()).enumerate() {
            if is_used {
                let new_idx = new_vertices.len() as u32;
                remap[old_idx] = Some(new_idx);
                new_vertices.push(v);
            }
        }

        let mut new_triangles: Vec<[u32; 3]> = Vec::with_capacity(self.triangles.len());
        for &[i0, i1, i2] in &self.triangles {
            if let (Some(n0), Some(n1), Some(n2)) = (
                remap.get(i0 as usize).copied().flatten(),
                remap.get(i1 as usize).copied().flatten(),
                remap.get(i2 as usize).copied().flatten(),
            ) {
                new_triangles.push(canonical_ccw_triangle([n0, n1, n2]));
            }
        }

        let mut new_breaklines: Vec<[u32; 2]> = Vec::with_capacity(self.breakline_edges.len());
        for &[u, v] in &self.breakline_edges {
            if let (Some(nu), Some(nv)) = (
                remap.get(u as usize).copied().flatten(),
                remap.get(v as usize).copied().flatten(),
            ) {
                if nu != nv {
                    new_breaklines.push(canonical_edge(nu, nv));
                }
            }
        }
        new_breaklines.sort_unstable();
        new_breaklines.dedup();

        self.vertices = new_vertices;
        self.triangles = new_triangles;
        self.breakline_edges = new_breaklines;
    }

    /// Filter `breakline_edges` so only canonical edges actually present in `self.triangles` remain.
    pub fn retain_present_breaklines(&mut self) {
        if self.breakline_edges.is_empty() {
            return;
        }
        let mut present_edges: BTreeSet<[u32; 2]> = BTreeSet::new();
        for &[a, b, c] in &self.triangles {
            present_edges.insert(canonical_edge(a, b));
            present_edges.insert(canonical_edge(b, c));
            present_edges.insert(canonical_edge(c, a));
        }
        self.breakline_edges
            .retain(|&e| present_edges.contains(&canonical_edge(e[0], e[1])));
        for e in &mut self.breakline_edges {
            *e = canonical_edge(e[0], e[1]);
        }
        self.breakline_edges.sort_unstable();
        self.breakline_edges.dedup();
    }
}

/// Rotate a CCW triangle so its smallest vertex index is first (preserves CCW orientation).
#[inline]
pub(crate) fn canonical_ccw_triangle(tri: [u32; 3]) -> [u32; 3] {
    if tri[0] <= tri[1] && tri[0] <= tri[2] {
        tri
    } else if tri[1] <= tri[0] && tri[1] <= tri[2] {
        [tri[1], tri[2], tri[0]]
    } else {
        [tri[2], tri[0], tri[1]]
    }
}
