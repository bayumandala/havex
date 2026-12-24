//! Exact `f64` 3D snapping index (XY spatial grid) and ray–plane intersection (A1).
//!
//! All ray-to-vertex and ray-to-segment distance calculations run inside a [`LocalFrame`]
//! so coordinates in large UTM zones (`E ~ 500,000`, `N ~ 9,800,000`) retain sub-millimeter
//! accuracy.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::aabb::Aabb3;
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::raycast::Ray3D;

const PLANE_PARALLEL_EPS: f64 = 1e-12;
const SEG_LEN_SQ_EPS: f64 = 1e-24;
const MIN_CELL_SIZE: f64 = 1.0;
const MAX_CELL_SIZE: f64 = 500.0;
const MAX_DDA_STEPS: usize = 65_536;

/// Target primitive kind matched by a snap query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnapKind {
    Vertex,
    Segment,
}

/// Closest snap candidate hit by a camera ray within the requested world radius.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SnapHit {
    pub kind: SnapKind,
    /// Exact snapped UTM coordinate `(Easting, Northing, RL)`.
    pub position: Vec3,
    /// Distance along the validated unit ray from `ray.origin` (meters).
    pub ray_t: f64,
    /// Perpendicular 3D distance between the ray and `position` (meters).
    pub perp_distance: f64,
    /// Index of the matched vertex or segment inside [`SnapIndex`].
    pub primitive_index: usize,
    /// Linear interpolation parameter `u ∈ [0, 1]` along the segment (`None` for [`SnapKind::Vertex`]).
    pub segment_t: Option<f64>,
}

/// XY grid spatial index for fast `f64` vertex and segment snapping against a 3D camera ray.
#[derive(Debug, Clone)]
pub struct SnapIndex {
    frame: LocalFrame,
    vertices: Vec<Vec3>,
    segments: Vec<[Vec3; 2]>,
    cell_size: f64,
    bounds_local: Option<Aabb3>,
    vertex_cells: HashMap<(i64, i64), Vec<u32>>,
    segment_cells: HashMap<(i64, i64), Vec<u32>>,
}

impl SnapIndex {
    /// Build a [`SnapIndex`] from standalone 3D points and polylines `(vertices, closed)`.
    ///
    /// Polyline vertices are indexed as vertex snap targets and consecutive pairs (plus the
    /// closing edge when `closed == true` and `len >= 2`) are indexed as segment targets.
    /// Empty input produces a valid empty index whose queries return `Ok(None)`.
    pub fn build(points: &[Vec3], polylines: &[(&[Vec3], bool)]) -> Result<Self, GeomError> {
        let mut vertices = Vec::with_capacity(points.len());
        let mut segments = Vec::new();

        for &p in points {
            validate_finite(p)?;
            vertices.push(p);
        }

        for &(poly, closed) in polylines {
            for &p in poly {
                validate_finite(p)?;
                vertices.push(p);
            }
            if poly.len() >= 2 {
                for w in poly.windows(2) {
                    segments.push([w[0], w[1]]);
                }
                if closed {
                    if let (Some(&last), Some(&first)) = (poly.last(), poly.first()) {
                        segments.push([last, first]);
                    }
                }
            }
        }

        Self::from_vertices_and_segments(vertices, segments)
    }

    /// Build a [`SnapIndex`] directly from explicit vertex and segment lists.
    pub fn from_vertices_and_segments(
        vertices: Vec<Vec3>,
        segments: Vec<[Vec3; 2]>,
    ) -> Result<Self, GeomError> {
        for &v in &vertices {
            validate_finite(v)?;
        }
        for &[a, b] in &segments {
            validate_finite(a)?;
            validate_finite(b)?;
        }

        if vertices.is_empty() && segments.is_empty() {
            return Ok(Self {
                frame: LocalFrame::new(Vec3::ZERO),
                vertices,
                segments,
                cell_size: 10.0,
                bounds_local: None,
                vertex_cells: HashMap::new(),
                segment_cells: HashMap::new(),
            });
        }

        let origin = vertices
            .first()
            .copied()
            .or_else(|| segments.first().map(|s| s[0]))
            .unwrap_or(Vec3::ZERO);
        let frame = LocalFrame::new(origin);

        let mut bounds_local: Option<Aabb3> = None;
        for &v in &vertices {
            let lv = frame.to_local(v);
            expand_aabb3(&mut bounds_local, lv);
        }
        for &[a, b] in &segments {
            expand_aabb3(&mut bounds_local, frame.to_local(a));
            expand_aabb3(&mut bounds_local, frame.to_local(b));
        }

        let cell_size = compute_cell_size(bounds_local, vertices.len() + segments.len());
        let mut vertex_cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let mut segment_cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();

        for (idx, &v) in vertices.iter().enumerate() {
            let lv = frame.to_local(v);
            let cell = xy_to_cell(lv.xy(), cell_size);
            if let Ok(u_idx) = u32::try_from(idx) {
                vertex_cells.entry(cell).or_default().push(u_idx);
            }
        }

        for (idx, &[a, b]) in segments.iter().enumerate() {
            let la = frame.to_local(a).xy();
            let lb = frame.to_local(b).xy();
            if let Ok(u_idx) = u32::try_from(idx) {
                rasterize_segment_cells(la, lb, cell_size, |cell| {
                    segment_cells.entry(cell).or_default().push(u_idx);
                });
            }
        }

        Ok(Self {
            frame,
            vertices,
            segments,
            cell_size,
            bounds_local,
            vertex_cells,
            segment_cells,
        })
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty() && self.segments.is_empty()
    }

    #[inline]
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    #[inline]
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    #[inline]
    pub fn cell_size(&self) -> f64 {
        self.cell_size
    }

    /// Query the nearest vertex to `ray` within `max_world_radius` (meters).
    ///
    /// Returns the exact stored vertex coordinate. If multiple vertices lie within the radius,
    /// the candidate with the smallest perpendicular distance to the ray wins (tie-broken by
    /// smaller `ray_t`, then lower primitive index).
    pub fn query_nearest_vertex(
        &self,
        ray: Ray3D,
        max_world_radius: f64,
    ) -> Result<Option<SnapHit>, GeomError> {
        let (local_origin, dir) = self.prepare_query(ray, max_world_radius)?;
        if self.vertices.is_empty() {
            return Ok(None);
        }
        let Some(bounds) = self.bounds_local else {
            return Ok(None);
        };
        let Some((t_enter, t_exit)) =
            ray_aabb3_interval(local_origin, dir, bounds, max_world_radius)
        else {
            return Ok(None);
        };

        let p0 = (local_origin + dir.scale(t_enter)).xy();
        let p1 = (local_origin + dir.scale(t_exit)).xy();
        let pad_cells = (max_world_radius / self.cell_size).ceil() as i64;
        let max_dist_sq = max_world_radius * max_world_radius;

        let mut best: Option<SnapHit> = None;

        // If the search radius spans many grid cells, a direct scan avoids O(pad^2) cell probes.
        if pad_cells > 16 {
            for (idx, &world_v) in self.vertices.iter().enumerate() {
                let lv = self.frame.to_local(world_v);
                let rel = lv - local_origin;
                let t = rel.dot(dir);
                if t < 0.0 {
                    continue;
                }
                let closest_on_ray = local_origin + dir.scale(t);
                let dist_sq = (lv - closest_on_ray).length_sq();
                if dist_sq <= max_dist_sq {
                    let hit = SnapHit {
                        kind: SnapKind::Vertex,
                        position: world_v,
                        ray_t: t,
                        perp_distance: dist_sq.sqrt(),
                        primitive_index: idx,
                        segment_t: None,
                    };
                    if is_better_hit(&hit, &best) {
                        best = Some(hit);
                    }
                }
            }
            return Ok(best);
        }

        let mut visited_cells: HashSet<(i64, i64)> = HashSet::new();

        rasterize_segment_cells(p0, p1, self.cell_size, |(cx, cy)| {
            for dx in -pad_cells..=pad_cells {
                for dy in -pad_cells..=pad_cells {
                    let cell = (cx + dx, cy + dy);
                    if !visited_cells.insert(cell) {
                        continue;
                    }
                    let Some(indices) = self.vertex_cells.get(&cell) else {
                        continue;
                    };
                    for &idx_u32 in indices {
                        let idx = idx_u32 as usize;
                        let Some(&world_v) = self.vertices.get(idx) else {
                            continue;
                        };
                        let lv = self.frame.to_local(world_v);
                        let rel = lv - local_origin;
                        let t = rel.dot(dir);
                        if t < 0.0 {
                            continue;
                        }
                        let closest_on_ray = local_origin + dir.scale(t);
                        let dist_sq = (lv - closest_on_ray).length_sq();
                        if dist_sq <= max_dist_sq {
                            let hit = SnapHit {
                                kind: SnapKind::Vertex,
                                position: world_v,
                                ray_t: t,
                                perp_distance: dist_sq.sqrt(),
                                primitive_index: idx,
                                segment_t: None,
                            };
                            if is_better_hit(&hit, &best) {
                                best = Some(hit);
                            }
                        }
                    }
                }
            }
        });

        Ok(best)
    }

    /// Query the nearest point on any indexed segment to `ray` within `max_world_radius` (meters).
    ///
    /// The returned position lies on the segment with `Z` linearly interpolated between the
    /// segment endpoints (`A.z + u * (B.z - A.z)`).
    pub fn query_nearest_segment(
        &self,
        ray: Ray3D,
        max_world_radius: f64,
    ) -> Result<Option<SnapHit>, GeomError> {
        let (local_origin, dir) = self.prepare_query(ray, max_world_radius)?;
        if self.segments.is_empty() {
            return Ok(None);
        }
        let Some(bounds) = self.bounds_local else {
            return Ok(None);
        };
        let Some((t_enter, t_exit)) =
            ray_aabb3_interval(local_origin, dir, bounds, max_world_radius)
        else {
            return Ok(None);
        };

        let p0 = (local_origin + dir.scale(t_enter)).xy();
        let p1 = (local_origin + dir.scale(t_exit)).xy();
        let pad_cells = (max_world_radius / self.cell_size).ceil() as i64;
        let max_dist_sq = max_world_radius * max_world_radius;

        let mut best: Option<SnapHit> = None;

        if pad_cells > 16 {
            for (idx, &[world_a, world_b]) in self.segments.iter().enumerate() {
                let la = self.frame.to_local(world_a);
                let lb = self.frame.to_local(world_b);
                let (t, u, dist_sq, closest_seg_local) =
                    closest_ray_segment_local(local_origin, dir, la, lb);
                if dist_sq <= max_dist_sq {
                    let hit = SnapHit {
                        kind: SnapKind::Segment,
                        position: self.frame.to_world(closest_seg_local),
                        ray_t: t,
                        perp_distance: dist_sq.sqrt(),
                        primitive_index: idx,
                        segment_t: Some(u),
                    };
                    if is_better_hit(&hit, &best) {
                        best = Some(hit);
                    }
                }
            }
            return Ok(best);
        }

        let mut visited_cells: HashSet<(i64, i64)> = HashSet::new();
        let mut tested_segments: HashSet<u32> = HashSet::new();

        rasterize_segment_cells(p0, p1, self.cell_size, |(cx, cy)| {
            for dx in -pad_cells..=pad_cells {
                for dy in -pad_cells..=pad_cells {
                    let cell = (cx + dx, cy + dy);
                    if !visited_cells.insert(cell) {
                        continue;
                    }
                    let Some(indices) = self.segment_cells.get(&cell) else {
                        continue;
                    };
                    for &idx_u32 in indices {
                        if !tested_segments.insert(idx_u32) {
                            continue;
                        }
                        let idx = idx_u32 as usize;
                        let Some(&[world_a, world_b]) = self.segments.get(idx) else {
                            continue;
                        };
                        let la = self.frame.to_local(world_a);
                        let lb = self.frame.to_local(world_b);
                        let (t, u, dist_sq, closest_seg_local) =
                            closest_ray_segment_local(local_origin, dir, la, lb);
                        if dist_sq <= max_dist_sq {
                            let hit = SnapHit {
                                kind: SnapKind::Segment,
                                position: self.frame.to_world(closest_seg_local),
                                ray_t: t,
                                perp_distance: dist_sq.sqrt(),
                                primitive_index: idx,
                                segment_t: Some(u),
                            };
                            if is_better_hit(&hit, &best) {
                                best = Some(hit);
                            }
                        }
                    }
                }
            }
        });

        Ok(best)
    }

    fn prepare_query(&self, ray: Ray3D, max_world_radius: f64) -> Result<(Vec3, Vec3), GeomError> {
        if !max_world_radius.is_finite() || max_world_radius < 0.0 {
            return Err(GeomError::InvalidTolerance(max_world_radius));
        }
        let validated = Ray3D::new(ray.origin, ray.direction)?;
        Ok((self.frame.to_local(validated.origin), validated.direction))
    }
}

/// Intersect a 3D ray with the horizontal plane `Z = z_plane` (absolute RL) using a [`LocalFrame`].
///
/// Returns `Ok(None)` when the ray is parallel to the plane (`|dir.z| <= 1e-12`) or when the
/// intersection lies behind the ray origin (`t < 0`).
pub fn intersect_ray_horizontal_plane(ray: Ray3D, z_plane: f64) -> Result<Option<Vec3>, GeomError> {
    if !z_plane.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "z_plane must be finite, got {z_plane}"
        )));
    }
    let validated = Ray3D::new(ray.origin, ray.direction)?;
    if validated.direction.z.abs() <= PLANE_PARALLEL_EPS {
        return Ok(None);
    }

    let frame = LocalFrame::new(Vec3::new(validated.origin.x, validated.origin.y, 0.0));
    let local_o = frame.to_local(validated.origin);
    let t = (z_plane - local_o.z) / validated.direction.z;
    if !t.is_finite() || t < 0.0 {
        return Ok(None);
    }

    let local_hit = Vec3::new(
        local_o.x + validated.direction.x * t,
        local_o.y + validated.direction.y * t,
        z_plane,
    );
    Ok(Some(frame.to_world(local_hit)))
}

/// Intersect a 3D ray with the absolute elevation plane `Z = 0.0`.
///
/// Returns `Ok(None)` if the ray is parallel to `Z = 0` or hits behind the ray origin.
#[inline]
pub fn intersect_ray_plane_z0(ray: Ray3D) -> Result<Option<Vec3>, GeomError> {
    intersect_ray_horizontal_plane(ray, 0.0)
}

/// Closest approach between ray `R(t) = o + d * t` (`t >= 0`, `|d| == 1`) and
/// segment `S(u) = a + (b - a) * u` (`u ∈ [0, 1]`).
/// Returns `(t, u, dist_sq, closest_point_on_segment)`.
fn closest_ray_segment_local(o: Vec3, d: Vec3, a: Vec3, b: Vec3) -> (f64, f64, f64, Vec3) {
    let e_vec = b - a;
    let c = e_vec.dot(e_vec);
    let w0 = o - a;

    if c <= SEG_LEN_SQ_EPS {
        let t = (-d.dot(w0)).max(0.0);
        let r = o + d.scale(t);
        return (t, 0.0, (a - r).length_sq(), a);
    }

    let b_dot = d.dot(e_vec);
    let d_dot = d.dot(w0);
    let e_dot = e_vec.dot(w0);
    let denom = c - b_dot * b_dot; // since |d| == 1, a_dot = 1

    let (mut t, mut u) = if denom <= SEG_LEN_SQ_EPS {
        // Ray is parallel to segment: evaluate both endpoints and ray origin projection.
        let t0 = (-d_dot).max(0.0);
        let p0_sq = (a - (o + d.scale(t0))).length_sq();
        let t1 = (b_dot - d_dot).max(0.0);
        let p1_sq = (b - (o + d.scale(t1))).length_sq();
        if p0_sq <= p1_sq {
            (t0, 0.0)
        } else {
            (t1, 1.0)
        }
    } else {
        let t_raw = (b_dot * e_dot - c * d_dot) / denom;
        let u_raw = (e_dot - b_dot * d_dot) / denom;
        (t_raw, u_raw)
    };

    if t < 0.0 {
        t = 0.0;
        u = (e_dot / c).clamp(0.0, 1.0);
    } else if u < 0.0 {
        u = 0.0;
        t = (-d_dot).max(0.0);
        if t == 0.0 {
            u = (e_dot / c).clamp(0.0, 1.0);
        }
    } else if u > 1.0 {
        u = 1.0;
        t = (b_dot - d_dot).max(0.0);
        if t == 0.0 {
            u = (e_dot / c).clamp(0.0, 1.0);
        }
    }

    let s_pt = a + e_vec.scale(u);
    let r_pt = o + d.scale(t);
    (t, u, (s_pt - r_pt).length_sq(), s_pt)
}

fn is_better_hit(candidate: &SnapHit, current: &Option<SnapHit>) -> bool {
    let Some(cur) = current else {
        return true;
    };
    const TIE_EPS: f64 = 1e-12;
    if (candidate.perp_distance - cur.perp_distance).abs() > TIE_EPS {
        candidate.perp_distance < cur.perp_distance
    } else if (candidate.ray_t - cur.ray_t).abs() > TIE_EPS {
        candidate.ray_t < cur.ray_t
    } else {
        candidate.primitive_index < cur.primitive_index
    }
}

/// 3D ray–AABB slab test returning `[t_enter, t_exit]` with `t_enter >= 0.0`,
/// after expanding `bounds` on all axes by `pad`.
fn ray_aabb3_interval(origin: Vec3, dir: Vec3, bounds: Aabb3, pad: f64) -> Option<(f64, f64)> {
    let min = [bounds.min.x - pad, bounds.min.y - pad, bounds.min.z - pad];
    let max = [bounds.max.x + pad, bounds.max.y + pad, bounds.max.z + pad];
    let orig = [origin.x, origin.y, origin.z];
    let d = [dir.x, dir.y, dir.z];

    let mut t_min = 0.0_f64;
    let mut t_max = f64::INFINITY;

    for i in 0..3 {
        if d[i].abs() <= 1e-15 {
            if orig[i] < min[i] || orig[i] > max[i] {
                return None;
            }
        } else {
            let inv = 1.0 / d[i];
            let mut t0 = (min[i] - orig[i]) * inv;
            let mut t1 = (max[i] - orig[i]) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_max < t_min {
                return None;
            }
        }
    }

    if t_max < 0.0 || !t_min.is_finite() {
        return None;
    }
    Some((t_min, t_max))
}

#[inline]
fn xy_to_cell(p: Vec2, cell_size: f64) -> (i64, i64) {
    (
        (p.x / cell_size).floor() as i64,
        (p.y / cell_size).floor() as i64,
    )
}

/// 2D Amanatides–Woo grid traversal visiting every cell crossed by segment `p0 -> p1`.
fn rasterize_segment_cells(p0: Vec2, p1: Vec2, cell_size: f64, mut visit: impl FnMut((i64, i64))) {
    let (mut cx, mut cy) = xy_to_cell(p0, cell_size);
    let (end_x, end_y) = xy_to_cell(p1, cell_size);
    visit((cx, cy));
    if cx == end_x && cy == end_y {
        return;
    }

    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;

    let step_x: i64 = if dx > 0.0 {
        1
    } else if dx < 0.0 {
        -1
    } else {
        0
    };
    let step_y: i64 = if dy > 0.0 {
        1
    } else if dy < 0.0 {
        -1
    } else {
        0
    };

    let (mut t_max_x, t_delta_x) = if step_x != 0 {
        let next_boundary_x = if step_x > 0 {
            (cx + 1) as f64 * cell_size
        } else {
            cx as f64 * cell_size
        };
        ((next_boundary_x - p0.x) / dx, (cell_size / dx).abs())
    } else {
        (f64::INFINITY, f64::INFINITY)
    };

    let (mut t_max_y, t_delta_y) = if step_y != 0 {
        let next_boundary_y = if step_y > 0 {
            (cy + 1) as f64 * cell_size
        } else {
            cy as f64 * cell_size
        };
        ((next_boundary_y - p0.y) / dy, (cell_size / dy).abs())
    } else {
        (f64::INFINITY, f64::INFINITY)
    };

    for _ in 0..MAX_DDA_STEPS {
        if cx == end_x && cy == end_y {
            break;
        }
        let next_x = if cx == end_x { f64::INFINITY } else { t_max_x };
        let next_y = if cy == end_y { f64::INFINITY } else { t_max_y };
        if next_x <= next_y {
            cx += step_x;
            t_max_x += t_delta_x;
        } else {
            cy += step_y;
            t_max_y += t_delta_y;
        }
        visit((cx, cy));
    }
}

fn compute_cell_size(bounds_local: Option<Aabb3>, entity_count: usize) -> f64 {
    let Some(bb) = bounds_local else {
        return 10.0;
    };
    let width = (bb.max.x - bb.min.x).max(1.0);
    let height = (bb.max.y - bb.min.y).max(1.0);
    let area = width * height;
    let count = (entity_count.max(1)) as f64;
    // Target ~4 entities per cell on average, clamped to sensible mining coordinates.
    ((area / count) * 4.0)
        .sqrt()
        .clamp(MIN_CELL_SIZE, MAX_CELL_SIZE)
}

fn expand_aabb3(acc: &mut Option<Aabb3>, p: Vec3) {
    match acc {
        Some(bb) => {
            bb.min.x = bb.min.x.min(p.x);
            bb.min.y = bb.min.y.min(p.y);
            bb.min.z = bb.min.z.min(p.z);
            bb.max.x = bb.max.x.max(p.x);
            bb.max.y = bb.max.y.max(p.y);
            bb.max.z = bb.max.z.max(p.z);
        }
        None => {
            *acc = Some(Aabb3::new(p, p));
        }
    }
}

#[inline]
fn validate_finite(p: Vec3) -> Result<(), GeomError> {
    if !p.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(p.x, p.y, p.z));
    }
    Ok(())
}
