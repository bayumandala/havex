use crate::aabb::Aabb3;
use crate::bvh::FlatBvh;
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::primitives::BoundaryFeature;
use crate::tin::TinMesh;
use serde::{Deserialize, Serialize};

const TRAVERSAL_STACK_CAP: usize = 128;
const PARALLEL_DET_EPS: f64 = 1e-15;
const BARY_EPS: f64 = 1e-12;
const T_NEG_EPS: f64 = 1e-12;
const AABB_SLAB_EPS: f64 = 1e-12;
const TIE_T_EPS: f64 = 1e-12;

/// 3D ray in full `f64` UTM world coordinates.
///
/// Construct via [`Ray3D::new`] to validate finiteness and normalize `direction`.
/// Raycast functions also validate and normalize `direction` internally so `t`
/// is always exact 3D Euclidean distance in meters along the ray.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ray3D {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Ray3D {
    /// Create a validated `Ray3D` with unit-length `direction`.
    pub fn new(origin: Vec3, direction: Vec3) -> Result<Self, GeomError> {
        if !origin.is_finite() {
            return Err(GeomError::NonFiniteCoordinate(origin.x, origin.y, origin.z));
        }
        let dir = normalize_ray_direction(direction)?;
        Ok(Self {
            origin,
            direction: dir,
        })
    }

    /// Evaluate point along ray at distance `t`: `origin + direction * t`.
    #[inline]
    pub fn at(self, t: f64) -> Vec3 {
        self.origin + self.direction.scale(t)
    }
}

/// Exact `f64` intersection result between a [`Ray3D`] and a [`TinMesh`] triangle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RaycastHit {
    /// Index into [`TinMesh::triangles`].
    pub triangle_index: u32,
    /// Euclidean distance along the unit ray direction (`t >= 0.0`, meters).
    pub t: f64,
    /// Exact hit coordinates in full `f64` UTM world space.
    pub point: Vec3,
    /// Upward-oriented unit surface normal (`f64`).
    pub normal: Vec3,
    /// Barycentric weights `[w0, w1, w2]` corresponding to triangle vertices `[i0, i1, i2]`.
    pub barycentric: [f64; 3],
    /// Local surface slope angle from horizontal in degrees (`[0.0, 90.0]`).
    pub slope_deg: f64,
}

fn validate_ray(ray: Ray3D) -> Result<(Vec3, Vec3), GeomError> {
    if !ray.origin.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(
            ray.origin.x,
            ray.origin.y,
            ray.origin.z,
        ));
    }
    let dir = normalize_ray_direction(ray.direction)?;
    Ok((ray.origin, dir))
}

#[inline]
fn normalize_ray_direction(direction: Vec3) -> Result<Vec3, GeomError> {
    if !direction.is_finite() {
        return Err(GeomError::InvalidRayDirection(
            direction.x,
            direction.y,
            direction.z,
        ));
    }
    let len_sq = direction.length_sq();
    if !len_sq.is_finite() || len_sq <= 0.0 {
        return Err(GeomError::InvalidRayDirection(
            direction.x,
            direction.y,
            direction.z,
        ));
    }
    let inv_len = 1.0 / len_sq.sqrt();
    if !inv_len.is_finite() {
        return Err(GeomError::InvalidRayDirection(
            direction.x,
            direction.y,
            direction.z,
        ));
    }
    Ok(direction.scale(inv_len))
}

/// 3D ray-vs-AABB slab intersection test evaluated in `LocalFrame` `f64`.
///
/// Returns `Some(t_near)` (`t_near >= 0.0`) if the ray intersects the AABB within `[0.0, max_t]`.
#[inline]
pub fn ray_intersects_aabb_3d_local(
    ray_origin_local: Vec3,
    ray_dir: Vec3,
    aabb: Aabb3,
    frame: LocalFrame,
    max_t: f64,
) -> Option<f64> {
    let bmin = frame.to_local(aabb.min);
    let bmax = frame.to_local(aabb.max);

    let mut t_min = 0.0_f64;
    let mut t_max = max_t;

    // X slab
    if ray_dir.x == 0.0 {
        if ray_origin_local.x < bmin.x - AABB_SLAB_EPS
            || ray_origin_local.x > bmax.x + AABB_SLAB_EPS
        {
            return None;
        }
    } else {
        let inv = 1.0 / ray_dir.x;
        let mut t0 = (bmin.x - ray_origin_local.x) * inv;
        let mut t1 = (bmax.x - ray_origin_local.x) * inv;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        t_min = t_min.max(t0);
        t_max = t_max.min(t1);
        if t_min > t_max + AABB_SLAB_EPS {
            return None;
        }
    }

    // Y slab
    if ray_dir.y == 0.0 {
        if ray_origin_local.y < bmin.y - AABB_SLAB_EPS
            || ray_origin_local.y > bmax.y + AABB_SLAB_EPS
        {
            return None;
        }
    } else {
        let inv = 1.0 / ray_dir.y;
        let mut t0 = (bmin.y - ray_origin_local.y) * inv;
        let mut t1 = (bmax.y - ray_origin_local.y) * inv;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        t_min = t_min.max(t0);
        t_max = t_max.min(t1);
        if t_min > t_max + AABB_SLAB_EPS {
            return None;
        }
    }

    // Z slab
    if ray_dir.z == 0.0 {
        if ray_origin_local.z < bmin.z - AABB_SLAB_EPS
            || ray_origin_local.z > bmax.z + AABB_SLAB_EPS
        {
            return None;
        }
    } else {
        let inv = 1.0 / ray_dir.z;
        let mut t0 = (bmin.z - ray_origin_local.z) * inv;
        let mut t1 = (bmax.z - ray_origin_local.z) * inv;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        t_min = t_min.max(t0);
        t_max = t_max.min(t1);
        if t_min > t_max + AABB_SLAB_EPS {
            return None;
        }
    }

    if t_max >= -AABB_SLAB_EPS && t_min <= max_t + AABB_SLAB_EPS {
        Some(t_min.max(0.0))
    } else {
        None
    }
}

/// Möller–Trumbore `f64` ray-triangle intersection in `LocalFrame`.
#[inline]
fn intersect_triangle_local(
    tri_idx: u32,
    v0_local: Vec3,
    v1_local: Vec3,
    v2_local: Vec3,
    ray_origin_local: Vec3,
    ray_dir: Vec3,
    frame: LocalFrame,
) -> Option<RaycastHit> {
    let e1 = v1_local - v0_local;
    let e2 = v2_local - v0_local;
    let pvec = ray_dir.cross(e2);
    let det = e1.dot(pvec);
    if det.abs() < PARALLEL_DET_EPS {
        return None;
    }

    let inv_det = 1.0 / det;
    let tvec = ray_origin_local - v0_local;
    let u = tvec.dot(pvec) * inv_det;
    if !(-BARY_EPS..=1.0 + BARY_EPS).contains(&u) {
        return None;
    }

    let qvec = tvec.cross(e1);
    let v = ray_dir.dot(qvec) * inv_det;
    if v < -BARY_EPS || u + v > 1.0 + BARY_EPS {
        return None;
    }

    let raw_t = e2.dot(qvec) * inv_det;
    if raw_t < -T_NEG_EPS {
        return None;
    }
    let t = raw_t.max(0.0);

    let cross_n = e1.cross(e2);
    let n_len = cross_n.length();
    if n_len <= PARALLEL_DET_EPS {
        return None;
    }
    let normal = cross_n.scale(1.0 / n_len);
    let slope_deg = normal.z.abs().clamp(0.0, 1.0).acos().to_degrees();

    let w1 = u.clamp(0.0, 1.0);
    let w2 = v.clamp(0.0, 1.0);
    let w0 = (1.0 - w1 - w2).clamp(0.0, 1.0);
    let w_sum = w0 + w1 + w2;
    let barycentric = if w_sum > 0.0 {
        [w0 / w_sum, w1 / w_sum, w2 / w_sum]
    } else {
        [1.0, 0.0, 0.0]
    };

    let local_hit = ray_origin_local + ray_dir.scale(t);
    let point = frame.to_world(local_hit);

    Some(RaycastHit {
        triangle_index: tri_idx,
        t,
        point,
        normal,
        barycentric,
        slope_deg,
    })
}

/// Cast a 3D `f64` ray against a [`TinMesh`] accelerated by [`FlatBvh`], returning the nearest
/// hit with `t >= 0.0` (with deterministic tie-breaking by smallest `triangle_index`).
pub fn raycast_nearest(
    tin: &TinMesh,
    bvh: &FlatBvh,
    ray: Ray3D,
) -> Result<Option<RaycastHit>, GeomError> {
    let (origin, dir) = validate_ray(ray)?;
    if bvh.is_empty() || tin.triangles.is_empty() {
        return Ok(None);
    }

    let frame = LocalFrame::new(tin.aabb.center());
    let ray_origin_local = frame.to_local(origin);

    if ray_intersects_aabb_3d_local(
        ray_origin_local,
        dir,
        bvh.nodes[0].aabb,
        frame,
        f64::INFINITY,
    )
    .is_none()
    {
        return Ok(None);
    }

    let mut stack = [0u32; TRAVERSAL_STACK_CAP];
    let mut sp = 1usize;
    let mut best: Option<RaycastHit> = None;
    let mut best_t = f64::INFINITY;

    while sp > 0 {
        sp -= 1;
        let node_idx = stack[sp];
        let node = bvh.nodes[node_idx as usize];

        let Some(node_t) = ray_intersects_aabb_3d_local(
            ray_origin_local,
            dir,
            node.aabb,
            frame,
            best_t + TIE_T_EPS,
        ) else {
            continue;
        };
        if node_t > best_t + TIE_T_EPS {
            continue;
        }

        if node.count > 0 {
            let start = node.first_or_right as usize;
            let end = start + node.count as usize;
            for &tri_idx in &bvh.prim_indices[start..end] {
                let Some(&[i0, i1, i2]) = tin.triangles.get(tri_idx as usize) else {
                    continue;
                };
                let (Some(a), Some(b), Some(c)) = (
                    tin.vertex_vec3(i0),
                    tin.vertex_vec3(i1),
                    tin.vertex_vec3(i2),
                ) else {
                    continue;
                };

                if let Some(hit) = intersect_triangle_local(
                    tri_idx,
                    frame.to_local(a),
                    frame.to_local(b),
                    frame.to_local(c),
                    ray_origin_local,
                    dir,
                    frame,
                ) {
                    let is_better = match best {
                        None => true,
                        Some(cur) => {
                            if (hit.t - cur.t).abs() <= TIE_T_EPS {
                                hit.triangle_index < cur.triangle_index
                            } else {
                                hit.t < cur.t
                            }
                        }
                    };
                    if is_better {
                        best_t = hit.t;
                        best = Some(hit);
                    }
                }
            }
        } else {
            let left = node_idx + 1;
            let right = node.first_or_right;
            let t_left = ray_intersects_aabb_3d_local(
                ray_origin_local,
                dir,
                bvh.nodes[left as usize].aabb,
                frame,
                best_t + TIE_T_EPS,
            );
            let t_right = ray_intersects_aabb_3d_local(
                ray_origin_local,
                dir,
                bvh.nodes[right as usize].aabb,
                frame,
                best_t + TIE_T_EPS,
            );

            match (t_left, t_right) {
                (Some(tl), Some(tr)) => {
                    // Push farther child first so nearer child is popped first.
                    if sp + 2 <= TRAVERSAL_STACK_CAP {
                        if tl <= tr {
                            stack[sp] = right;
                            stack[sp + 1] = left;
                        } else {
                            stack[sp] = left;
                            stack[sp + 1] = right;
                        }
                        sp += 2;
                    }
                }
                (Some(_), None) => {
                    if sp < TRAVERSAL_STACK_CAP {
                        stack[sp] = left;
                        sp += 1;
                    }
                }
                (None, Some(_)) => {
                    if sp < TRAVERSAL_STACK_CAP {
                        stack[sp] = right;
                        sp += 1;
                    }
                }
                (None, None) => {}
            }
        }
    }

    Ok(best)
}

/// Cast a 3D `f64` ray against a [`TinMesh`] accelerated by [`FlatBvh`], returning all
/// intersections with `t >= 0.0` sorted deterministically by ascending `t`, then `triangle_index`.
pub fn raycast_all(tin: &TinMesh, bvh: &FlatBvh, ray: Ray3D) -> Result<Vec<RaycastHit>, GeomError> {
    let (origin, dir) = validate_ray(ray)?;
    if bvh.is_empty() || tin.triangles.is_empty() {
        return Ok(Vec::new());
    }

    let frame = LocalFrame::new(tin.aabb.center());
    let ray_origin_local = frame.to_local(origin);

    if ray_intersects_aabb_3d_local(
        ray_origin_local,
        dir,
        bvh.nodes[0].aabb,
        frame,
        f64::INFINITY,
    )
    .is_none()
    {
        return Ok(Vec::new());
    }

    let mut stack = [0u32; TRAVERSAL_STACK_CAP];
    let mut sp = 1usize;
    let mut hits: Vec<RaycastHit> = Vec::new();

    while sp > 0 {
        sp -= 1;
        let node_idx = stack[sp];
        let node = bvh.nodes[node_idx as usize];

        if ray_intersects_aabb_3d_local(ray_origin_local, dir, node.aabb, frame, f64::INFINITY)
            .is_none()
        {
            continue;
        }

        if node.count > 0 {
            let start = node.first_or_right as usize;
            let end = start + node.count as usize;
            for &tri_idx in &bvh.prim_indices[start..end] {
                let Some(&[i0, i1, i2]) = tin.triangles.get(tri_idx as usize) else {
                    continue;
                };
                let (Some(a), Some(b), Some(c)) = (
                    tin.vertex_vec3(i0),
                    tin.vertex_vec3(i1),
                    tin.vertex_vec3(i2),
                ) else {
                    continue;
                };

                if let Some(hit) = intersect_triangle_local(
                    tri_idx,
                    frame.to_local(a),
                    frame.to_local(b),
                    frame.to_local(c),
                    ray_origin_local,
                    dir,
                    frame,
                ) {
                    hits.push(hit);
                }
            }
        } else {
            let left = node_idx + 1;
            let right = node.first_or_right;
            if sp + 2 <= TRAVERSAL_STACK_CAP {
                stack[sp] = right;
                stack[sp + 1] = left;
                sp += 2;
            }
        }
    }

    hits.sort_by(|a, b| {
        a.t.total_cmp(&b.t)
            .then_with(|| a.triangle_index.cmp(&b.triangle_index))
    });
    Ok(hits)
}

/// Vertical top-down pick at `(easting, northing)` in UTM `f64` against a [`TinMesh`] and [`FlatBvh`].
///
/// Casts a downward unit ray `(0, 0, -1)` from `z = tin.aabb.max.z + 1.0`.
pub fn pick_vertical(
    tin: &TinMesh,
    bvh: &FlatBvh,
    easting: f64,
    northing: f64,
) -> Result<Option<RaycastHit>, GeomError> {
    if !easting.is_finite() || !northing.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(easting, northing, 0.0));
    }
    if bvh.is_empty() || tin.triangles.is_empty() {
        return Ok(None);
    }
    let ray = Ray3D {
        origin: Vec3::new(easting, northing, tin.aabb.max.z + 1.0),
        direction: Vec3::new(0.0, 0.0, -1.0),
    };
    raycast_nearest(tin, bvh, ray)
}

/// Cast a 3D `f64` ray against multiple `(TinMesh, FlatBvh)` surfaces, returning the nearest
/// `(surface_index, RaycastHit)` with deterministic tie-breaking by `t`, `surface_index`,
/// and `triangle_index`.
pub fn raycast_nearest_multi(
    surfaces: &[(&TinMesh, &FlatBvh)],
    ray: Ray3D,
) -> Result<Option<(usize, RaycastHit)>, GeomError> {
    let validated = Ray3D::new(ray.origin, ray.direction)?;
    let mut best: Option<(usize, RaycastHit)> = None;

    for (surf_idx, &(tin, bvh)) in surfaces.iter().enumerate() {
        if let Some(hit) = raycast_nearest(tin, bvh, validated)? {
            let is_better = match best {
                None => true,
                Some((cur_surf, cur_hit)) => {
                    if (hit.t - cur_hit.t).abs() <= TIE_T_EPS {
                        (surf_idx, hit.triangle_index) < (cur_surf, cur_hit.triangle_index)
                    } else {
                        hit.t < cur_hit.t
                    }
                }
            };
            if is_better {
                best = Some((surf_idx, hit));
            }
        }
    }

    Ok(best)
}

/// Pick all [`BoundaryFeature`] IDs containing 2D UTM point `pt` (respecting interior holes via
/// [`crate::BoundaryPolygon::contains_point_2d`]).
///
/// Returned IDs are sorted deterministically by ascending `area_2d` (smallest enclosing feature
/// first, ideal for nested mining benches/blocks), then by ascending `id`.
pub fn pick_boundary_2d(features: &[BoundaryFeature], pt: Vec2) -> Vec<u32> {
    if !pt.is_finite() {
        return Vec::new();
    }
    let mut matches: Vec<(f64, u32)> = features
        .iter()
        .filter(|f| f.aabb.contains_point(pt) && f.polygon.contains_point_2d(pt))
        .map(|f| (f.area_2d, f.id))
        .collect();
    matches.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    matches.into_iter().map(|(_, id)| id).collect()
}

/// Pick the smallest-area [`BoundaryFeature`] ID containing 2D UTM point `pt`, if any.
pub fn pick_boundary_nearest_2d(features: &[BoundaryFeature], pt: Vec2) -> Option<u32> {
    pick_boundary_2d(features, pt).into_iter().next()
}
