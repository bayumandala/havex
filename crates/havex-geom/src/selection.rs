//! Pure `f64` selection geometry utilities (2D screen-space & UTM world-XY fence matching,
//! lasso simplification, and case-insensitive wildcard matching).

use crate::aabb::Aabb2;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::{orient2d_raw, segment_intersects_strict_raw};
use crate::primitives::{BoundaryPolygon, Polyline3D};
use serde::{Deserialize, Serialize};

/// Geometric tolerance used in local-shifted `f64` fence tests.
const FENCE_EPS: f64 = 1e-9;
const FENCE_EPS_SQ: f64 = FENCE_EPS * FENCE_EPS;

/// Fence evaluation mode controlling whether completely-inside and/or boundary-crossing
/// elements match a fence polygon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FenceMatchMode {
    /// Match elements completely inside (or on the boundary of) the fence.
    pub inside: bool,
    /// Match elements that cross the fence boundary (or closed elements enclosing the fence).
    pub crossing: bool,
}

impl Default for FenceMatchMode {
    fn default() -> Self {
        Self {
            inside: true,
            crossing: true,
        }
    }
}

impl FenceMatchMode {
    /// Construct a `FenceMatchMode` with explicit `inside` and `crossing` flags.
    #[inline]
    #[must_use]
    pub const fn new(inside: bool, crossing: bool) -> Self {
        Self { inside, crossing }
    }

    /// Returns `true` when both `inside` and `crossing` are disabled.
    #[inline]
    #[must_use]
    pub const fn is_empty(self) -> bool {
        !self.inside && !self.crossing
    }
}

/// Simplify a 2D lasso polygon/polyline by filtering out intermediate points whose perpendicular
/// deviation from the simplified chord is strictly less than `min_deviation`.
///
/// Always preserves the first and last points. Evaluated in a `LocalFrame` (`f64`) so results
/// are invariant under large UTM offsets.
#[must_use]
pub fn filter_lasso_points_2d(points: &[Vec2], min_deviation: f64) -> Vec<Vec2> {
    if points.len() <= 2 || !min_deviation.is_finite() || min_deviation <= 0.0 {
        return points.to_vec();
    }

    let Some(origin) = points.iter().copied().find(|p| p.is_finite()) else {
        return points.to_vec();
    };
    let frame = LocalFrame::new(Vec3::new(origin.x, origin.y, 0.0));
    let local: Vec<Vec2> = points.iter().map(|&p| frame.to_local_2d(p)).collect();

    let n = local.len();
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;

    let min_dev_sq = min_deviation * min_deviation;
    let mut stack: Vec<(usize, usize)> = Vec::with_capacity(64);
    stack.push((0, n - 1));

    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let a = local[start];
        let b = local[end];
        if !a.is_finite() || !b.is_finite() {
            continue;
        }

        let mut max_dist_sq = -1.0_f64;
        let mut max_idx = start;
        for (i, &p) in local.iter().enumerate().take(end).skip(start + 1) {
            if !p.is_finite() {
                continue;
            }
            let d2 = point_to_segment_dist_sq(p, a, b);
            if d2 > max_dist_sq {
                max_dist_sq = d2;
                max_idx = i;
            }
        }

        if max_dist_sq >= min_dev_sq && max_idx > start && max_idx < end {
            keep[max_idx] = true;
            stack.push((start, max_idx));
            stack.push((max_idx, end));
        }
    }

    let mut out = Vec::with_capacity(n);
    for (i, &pt) in points.iter().enumerate() {
        if keep[i] {
            out.push(pt);
        }
    }
    out
}

/// Test whether a 2D point matches a closed 2D fence polygon under `mode`.
///
/// - Points strictly inside match when `mode.inside` is `true`.
/// - Points on the fence boundary match when `mode.inside || mode.crossing` is `true`.
/// - Points strictly outside never match.
#[must_use]
pub fn point_matches_fence_2d(point: Vec2, fence: &[Vec2], mode: FenceMatchMode) -> bool {
    if mode.is_empty() || !point.is_finite() || fence.len() < 3 {
        return false;
    }
    let Some(frame) = ring_origin_frame(fence) else {
        return false;
    };
    let ext_local: Vec<Vec2> = fence
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .map(|p| frame.to_local_2d(p))
        .collect();
    if ext_local.len() < 3 {
        return false;
    }
    let lp = frame.to_local_2d(point);
    point_matches_polygon_local(lp, &ext_local, &[], mode)
}

/// Test whether a 2D open or closed polyline matches a closed 2D fence polygon under `mode`.
///
/// Correctly handles concave fence polygons (including chords crossing a concave bay) and
/// closed elements that completely enclose the fence.
#[must_use]
pub fn polyline_matches_fence_2d(
    vertices: &[Vec2],
    closed: bool,
    fence: &[Vec2],
    mode: FenceMatchMode,
) -> bool {
    polyline_matches_fence_2d_impl(vertices, closed, fence, mode, true)
}

/// Test whether a 2D open or closed polyline's edges/vertices match a closed 2D fence polygon
/// under `mode`, WITHOUT matching a closed polygon purely because its interior encloses the fence.
/// Used in Edit Mode drag-box selection so selecting inside an empty polygon interior does not
/// select the polygon unless the box touches its edges.
#[must_use]
pub fn polyline_edges_match_fence_2d(
    vertices: &[Vec2],
    closed: bool,
    fence: &[Vec2],
    mode: FenceMatchMode,
) -> bool {
    polyline_matches_fence_2d_impl(vertices, closed, fence, mode, false)
}

fn polyline_matches_fence_2d_impl(
    vertices: &[Vec2],
    closed: bool,
    fence: &[Vec2],
    mode: FenceMatchMode,
    match_enclosed_interior: bool,
) -> bool {
    if mode.is_empty() || vertices.is_empty() || fence.len() < 3 {
        return false;
    }
    if vertices.len() == 1 {
        return point_matches_fence_2d(vertices[0], fence, mode);
    }
    let Some(frame) = ring_origin_frame(fence) else {
        return false;
    };
    let ext_local: Vec<Vec2> = fence
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .map(|p| frame.to_local_2d(p))
        .collect();
    if ext_local.len() < 3 {
        return false;
    }
    let verts_local: Vec<Vec2> = vertices
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .map(|p| frame.to_local_2d(p))
        .collect();
    if verts_local.is_empty() {
        return false;
    }
    polyline_matches_polygon_local(
        &verts_local,
        closed,
        &ext_local,
        &[],
        mode,
        match_enclosed_interior,
    )
}

/// Test whether a 3D world point (projected to XY) matches a `BoundaryPolygon` (with optional
/// interior holes) under `mode`, evaluated in a `LocalFrame` `f64` for UTM precision.
#[must_use]
pub fn point_matches_polygon_world_xy(
    point: Vec3,
    fence: &BoundaryPolygon,
    mode: FenceMatchMode,
) -> bool {
    let pt2 = point.xy();
    if mode.is_empty() || !pt2.is_finite() || fence.exterior.len() < 3 {
        return false;
    }
    let Some((frame, ext_local, holes_local)) = boundary_to_local(fence) else {
        return false;
    };
    let lp = frame.to_local_2d(pt2);
    point_matches_polygon_local(lp, &ext_local, &holes_local, mode)
}

/// Test whether a 3D world polyline (projected to XY) matches a `BoundaryPolygon` (with optional
/// interior holes) under `mode`, evaluated in a `LocalFrame` `f64` for UTM precision.
#[must_use]
pub fn polyline_matches_polygon_world_xy(
    poly: &Polyline3D,
    fence: &BoundaryPolygon,
    mode: FenceMatchMode,
) -> bool {
    if mode.is_empty() || poly.vertices.is_empty() || fence.exterior.len() < 3 {
        return false;
    }
    if poly.vertices.len() == 1 {
        return point_matches_polygon_world_xy(poly.vertices[0], fence, mode);
    }
    let Some((frame, ext_local, holes_local)) = boundary_to_local(fence) else {
        return false;
    };
    let verts_local: Vec<Vec2> = poly
        .vertices
        .iter()
        .map(|v| v.xy())
        .filter(|p| p.is_finite())
        .map(|p| frame.to_local_2d(p))
        .collect();
    if verts_local.is_empty() {
        return false;
    }
    polyline_matches_polygon_local(
        &verts_local,
        poly.closed,
        &ext_local,
        &holes_local,
        mode,
        true,
    )
}

/// Case-insensitive wildcard matching supporting `*` (zero or more characters) and `?`
/// (any single character).
#[must_use]
pub fn wildcard_match_ci(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let txt: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();

    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }

    pi == pat.len()
}

fn ring_origin_frame(ring: &[Vec2]) -> Option<LocalFrame> {
    let first = ring.iter().copied().find(|p| p.is_finite())?;
    Some(LocalFrame::new(Vec3::new(first.x, first.y, 0.0)))
}

fn boundary_to_local(fence: &BoundaryPolygon) -> Option<(LocalFrame, Vec<Vec2>, Vec<Vec<Vec2>>)> {
    let frame = ring_origin_frame(&fence.exterior)?;
    let ext_local: Vec<Vec2> = fence
        .exterior
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .map(|p| frame.to_local_2d(p))
        .collect();
    if ext_local.len() < 3 {
        return None;
    }
    let holes_local: Vec<Vec<Vec2>> = fence
        .holes
        .iter()
        .map(|h| {
            h.iter()
                .copied()
                .filter(|p| p.is_finite())
                .map(|p| frame.to_local_2d(p))
                .collect::<Vec<_>>()
        })
        .filter(|h| h.len() >= 3)
        .collect();
    Some((frame, ext_local, holes_local))
}

#[inline]
fn point_to_segment_dist_sq(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-24 {
        return p.distance_sq(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = Vec2::new(a.x + t * ab.x, a.y + t * ab.y);
    p.distance_sq(proj)
}

#[inline]
fn point_on_segment_local(p: Vec2, a: Vec2, b: Vec2) -> bool {
    let min_x = a.x.min(b.x) - FENCE_EPS;
    let max_x = a.x.max(b.x) + FENCE_EPS;
    let min_y = a.y.min(b.y) - FENCE_EPS;
    let max_y = a.y.max(b.y) + FENCE_EPS;
    if p.x < min_x || p.x > max_x || p.y < min_y || p.y > max_y {
        return false;
    }
    point_to_segment_dist_sq(p, a, b) <= FENCE_EPS_SQ
}

fn point_on_ring_local(p: Vec2, ring: &[Vec2]) -> bool {
    let n = ring.len();
    for i in 0..n {
        if point_on_segment_local(p, ring[i], ring[(i + 1) % n]) {
            return true;
        }
    }
    false
}

fn point_in_ring_raycast_local(pt: Vec2, ring: &[Vec2]) -> bool {
    let n = ring.len();
    let mut inside = false;
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let pi = ring[i];
        let pj = ring[j];
        if (pi.y > pt.y) != (pj.y > pt.y) {
            let x_int = pi.x + (pt.y - pi.y) * (pj.x - pi.x) / (pj.y - pi.y);
            if pt.x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn point_on_polygon_boundary_local(pt: Vec2, ext: &[Vec2], holes: &[Vec<Vec2>]) -> bool {
    if point_on_ring_local(pt, ext) {
        return true;
    }
    holes.iter().any(|h| point_on_ring_local(pt, h))
}

fn point_in_or_on_polygon_local(pt: Vec2, ext: &[Vec2], holes: &[Vec<Vec2>]) -> bool {
    let in_ext = point_on_ring_local(pt, ext) || point_in_ring_raycast_local(pt, ext);
    if !in_ext {
        return false;
    }
    for hole in holes {
        if !point_on_ring_local(pt, hole) && point_in_ring_raycast_local(pt, hole) {
            return false;
        }
    }
    true
}

fn point_matches_polygon_local(
    pt: Vec2,
    ext: &[Vec2],
    holes: &[Vec<Vec2>],
    mode: FenceMatchMode,
) -> bool {
    if !point_in_or_on_polygon_local(pt, ext, holes) {
        return false;
    }
    if mode.inside {
        return true;
    }
    mode.crossing && point_on_polygon_boundary_local(pt, ext, holes)
}

fn collect_ring_edges_local(ring: &[Vec2], out: &mut Vec<(Vec2, Vec2)>) {
    let n = ring.len();
    for i in 0..n {
        out.push((ring[i], ring[(i + 1) % n]));
    }
}

/// Compute parameter `t in [0, 1]` along segment `(a, b)` where it intersects segment `(c, d)`
/// (either strictly or touching at an endpoint/interior).
fn segment_intersection_t_local(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Option<f64> {
    let r = b - a;
    let s = d - c;
    let denom = r.cross(s);
    if !denom.is_finite() || denom.abs() <= 1e-18 {
        return None;
    }
    let ca = c - a;
    let t = ca.cross(s) / denom;
    let u = ca.cross(r) / denom;
    if (-FENCE_EPS..=1.0 + FENCE_EPS).contains(&t) && (-FENCE_EPS..=1.0 + FENCE_EPS).contains(&u) {
        Some(t.clamp(0.0, 1.0))
    } else {
        None
    }
}

fn polyline_matches_polygon_local(
    verts: &[Vec2],
    closed: bool,
    ext: &[Vec2],
    holes: &[Vec<Vec2>],
    mode: FenceMatchMode,
    match_enclosed_interior: bool,
) -> bool {
    if verts.len() == 1 {
        return point_matches_polygon_local(verts[0], ext, holes, mode);
    }

    let (Some(poly_bb), Some(fence_bb)) = (Aabb2::from_points(verts), Aabb2::from_points(ext))
    else {
        return false;
    };
    let expanded_fence_bb = Aabb2::new(
        Vec2::new(fence_bb.min.x - FENCE_EPS, fence_bb.min.y - FENCE_EPS),
        Vec2::new(fence_bb.max.x + FENCE_EPS, fence_bb.max.y + FENCE_EPS),
    );
    if !poly_bb.intersects(expanded_fence_bb) {
        return false;
    }

    let mut all_verts_in_or_on = true;
    let mut any_vert_in_or_on = false;
    for &v in verts {
        if point_in_or_on_polygon_local(v, ext, holes) {
            any_vert_in_or_on = true;
        } else {
            all_verts_in_or_on = false;
        }
    }

    let mut fence_edges = Vec::with_capacity(ext.len() + holes.iter().map(Vec::len).sum::<usize>());
    collect_ring_edges_local(ext, &mut fence_edges);
    for h in holes {
        collect_ring_edges_local(h, &mut fence_edges);
    }

    let seg_count = if closed && verts.len() >= 3 {
        verts.len()
    } else {
        verts.len().saturating_sub(1)
    };

    let mut leaves_fence = !all_verts_in_or_on;
    let mut has_boundary_crossing = false;
    let mut has_interior_sample = false;
    let mut ts: Vec<f64> = Vec::with_capacity(16);

    for i in 0..seg_count {
        let a = verts[i];
        let b = verts[(i + 1) % verts.len()];
        let seg_bb = Aabb2::from_two_points(a, b);
        let seg_len_sq = a.distance_sq(b);

        ts.clear();
        ts.push(0.0);
        ts.push(1.0);

        for &(ea, eb) in &fence_edges {
            let e_min_x = ea.x.min(eb.x) - FENCE_EPS;
            let e_max_x = ea.x.max(eb.x) + FENCE_EPS;
            let e_min_y = ea.y.min(eb.y) - FENCE_EPS;
            let e_max_y = ea.y.max(eb.y) + FENCE_EPS;
            if seg_bb.max.x < e_min_x
                || seg_bb.min.x > e_max_x
                || seg_bb.max.y < e_min_y
                || seg_bb.min.y > e_max_y
            {
                continue;
            }

            if segment_intersects_strict_raw(a, b, ea, eb) {
                has_boundary_crossing = true;
            }
            if let Some(t) = segment_intersection_t_local(a, b, ea, eb) {
                ts.push(t);
            }
            // Capture collinear/vertex touches along segment (a, b) so concave bay chords split cleanly.
            if seg_len_sq > 1e-24 {
                let ab = b - a;
                for &vtx in &[ea, eb] {
                    if orient2d_raw(a, b, vtx).abs() <= FENCE_EPS * seg_len_sq.sqrt()
                        && point_on_segment_local(vtx, a, b)
                    {
                        let t = ((vtx - a).dot(ab) / seg_len_sq).clamp(0.0, 1.0);
                        ts.push(t);
                    }
                }
            }
        }

        ts.sort_by(f64::total_cmp);
        let mut prev_t = ts[0];
        for &curr_t in &ts[1..] {
            if curr_t - prev_t <= 1e-12 {
                continue;
            }
            let mid_t = 0.5 * (prev_t + curr_t);
            let mid = Vec2::new(a.x + mid_t * (b.x - a.x), a.y + mid_t * (b.y - a.y));
            if point_in_or_on_polygon_local(mid, ext, holes) {
                has_interior_sample = true;
            } else {
                leaves_fence = true;
            }
            prev_t = curr_t;
        }
    }

    let is_inside = all_verts_in_or_on && !leaves_fence;
    if is_inside {
        return mode.inside;
    }

    if !mode.crossing {
        return false;
    }

    if has_boundary_crossing || any_vert_in_or_on || has_interior_sample {
        return true;
    }

    // Closed element completely enclosing the fence polygon counts as Crossing when enabled.
    if match_enclosed_interior && closed && verts.len() >= 3 {
        if let Some(&f0) = ext.first() {
            if point_on_ring_local(f0, verts) || point_in_ring_raycast_local(f0, verts) {
                return true;
            }
        }
    }

    false
}
