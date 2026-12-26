//! Pure `f64` 2D/2.5D polygon boolean & editing operations for Havex Ribbon `Edit › Polygons`.
//!
//! Covers:
//! - [`split_polygon_by_element`]
//! - [`build_bounding_polygon_at_point`]
//! - [`intersect_polygons_2d`]
//! - [`exclude_polygon_2d`]
//! - [`merge_polygons_2d`]
//! - [`merge_polygons_all_2d`]
//!
//! All geometric predicates, planar arrangements, CDT builds, and ring extractions run in
//! full `f64` inside a [`LocalFrame`] so large UTM coordinates (`E ~ 500_000 m`,
//! `N ~ 9_800_000 m`) retain sub-nanometer precision.

use crate::aabb::Aabb2;
use crate::cdt::build_cdt;
use crate::edit_utilities::{
    build_poly_tris_local, clip_polyline_to_polygon_2d, extract_simple_rings_from_tris,
    interpolate_z_from_poly, point_in_ring_2d_local, point_on_segment_2d_param,
    segment_intersect_2d_params, segments_intersect_or_touch_2d, signed_area_2d_local_vec2,
    signed_area_2d_local_vec3, weld_arrangement_pt, ArrangementVertex, ClipPolygonMode,
    COINCIDENT_EPS, SLIVER_AREA_EPS, ZERO_LEN_EPS, ZERO_LEN_SQ_EPS,
};
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::orient2d_raw;
use crate::primitives::{BoundaryPolygon, Polyline3D};
use crate::tin::canonical_edge;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const EDGE_FLAG_PRIMARY: u8 = 1 << 0;
const EDGE_FLAG_BARRIER: u8 = 1 << 1;

// ---------------------------------------------------------------------------
// Public Options
// ---------------------------------------------------------------------------

/// Options shared across `Edit › Polygons` operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolygonOpOptions {
    /// When `true` (default), preserve interpolated 3D elevations from the source element(s).
    /// When `false`, flatten output vertices to a 2D drafting plane Z.
    pub preserve_3d_z: bool,
}

impl Default for PolygonOpOptions {
    fn default() -> Self {
        Self {
            preserve_3d_z: true,
        }
    }
}

// ---------------------------------------------------------------------------
// Internal Validation & Shared Helpers
// ---------------------------------------------------------------------------

#[inline]
fn validate_vec3(v: Vec3) -> Result<(), GeomError> {
    if !v.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(v.x, v.y, v.z));
    }
    Ok(())
}

fn dedup_ring_local(verts: &[Vec3]) -> Vec<Vec3> {
    let mut out = Vec::with_capacity(verts.len());
    for &v in verts {
        if out
            .last()
            .is_none_or(|prev: &Vec3| prev.xy().distance_sq(v.xy()) > ZERO_LEN_SQ_EPS)
        {
            out.push(v);
        }
    }
    while out.len() >= 2 && out[0].xy().distance_sq(out[out.len() - 1].xy()) <= ZERO_LEN_SQ_EPS {
        out.pop();
    }
    out
}

fn validate_closed_polygon(poly: &Polyline3D) -> Result<(), GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    if !poly.closed {
        return Err(GeomError::InvalidBoundaryPolygon(
            "polygon must be closed".to_string(),
        ));
    }
    if poly.vertices.len() < 3 {
        return Err(GeomError::InsufficientVertices {
            remaining: poly.vertices.len(),
            minimum: 3,
            closed: true,
        });
    }
    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let local_raw: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let local = dedup_ring_local(&local_raw);
    if local.len() < 3 || signed_area_2d_local_vec3(&local).abs() <= SLIVER_AREA_EPS {
        return Err(GeomError::InvalidBoundaryPolygon(
            "polygon has degenerate or zero 2D area".to_string(),
        ));
    }
    Ok(())
}

fn mean_z_world(verts: &[Vec3]) -> f64 {
    let Some(first) = verts.first() else {
        return 0.0;
    };
    let z0 = first.z;
    let sum_dz: f64 = verts.iter().map(|v| v.z - z0).sum();
    z0 + sum_dz / (verts.len() as f64)
}

fn flatten_polylines_z(polys: &mut [Polyline3D], z: f64) {
    for poly in polys {
        for v in &mut poly.vertices {
            v.z = z;
        }
    }
}

fn clone_closed_with_template(template: &Polyline3D, vertices: Vec<Vec3>) -> Polyline3D {
    Polyline3D {
        vertices,
        closed: true,
        layer: template.layer.clone(),
        string_id: template.string_id.clone(),
    }
}

fn lookup_arrangement_pt(
    xy: Vec2,
    verts: &[ArrangementVertex],
    buckets: &BTreeMap<(i64, i64), Vec<usize>>,
) -> Option<usize> {
    let inv = 1.0 / COINCIDENT_EPS;
    let tol_sq = COINCIDENT_EPS * COINCIDENT_EPS;
    let bx = (xy.x * inv).floor() as i64;
    let by = (xy.y * inv).floor() as i64;

    let mut best: Option<(usize, f64)> = None;
    for dx in -1..=1 {
        for dy in -1..=1 {
            if let Some(cands) = buckets.get(&(bx + dx, by + dy)) {
                for &cid in cands {
                    let d2 = verts[cid].pos.xy().distance_sq(xy);
                    if d2 <= tol_sq && best.is_none_or(|(_, bd2)| d2 < bd2) {
                        best = Some((cid, d2));
                    }
                }
            }
        }
    }
    best.map(|(id, _)| id)
}

/// Planarize a set of tagged 2D/2.5D edges `(u, v, flags)` using an X-sweep AABB pre-filter.
///
/// Handles interior crossings, T-junctions, and collinear overlaps. When two edges merge,
/// their `flags` bitmasks are OR'd. Crossing vertices receive interpolated Z (preferring
/// `EDGE_FLAG_PRIMARY` edges when `prefer_primary_z` is true, else averaging both edges).
fn planarize_tagged_edges(
    verts: &mut Vec<ArrangementVertex>,
    buckets: &mut BTreeMap<(i64, i64), Vec<usize>>,
    edges: &mut Vec<(usize, usize, u8)>,
    prefer_primary_z: bool,
) {
    for _pass in 0..8 {
        let edge_count = edges.len();
        if edge_count < 2 {
            break;
        }

        let bbs: Vec<Aabb2> = edges
            .iter()
            .map(|&(u, v, _)| Aabb2::from_two_points(verts[u].pos.xy(), verts[v].pos.xy()))
            .collect();
        let mut order: Vec<usize> = (0..edge_count).collect();
        order.sort_by(|&a, &b| {
            bbs[a]
                .min
                .x
                .total_cmp(&bbs[b].min.x)
                .then_with(|| bbs[a].min.y.total_cmp(&bbs[b].min.y))
                .then_with(|| a.cmp(&b))
        });

        let mut splits: Vec<Vec<(f64, usize)>> = vec![Vec::new(); edge_count];
        let mut any_split = false;

        for pos_i in 0..edge_count {
            let i = order[pos_i];
            let (u1, v1, f1) = edges[i];
            let a = verts[u1].pos.xy();
            let b = verts[v1].pos.xy();
            let bb1 = bbs[i];
            let is_prim1 = (f1 & EDGE_FLAG_PRIMARY) != 0;

            for &j in &order[(pos_i + 1)..] {
                let bb2 = bbs[j];
                if bb2.min.x > bb1.max.x + COINCIDENT_EPS {
                    break;
                }
                if bb1.max.y < bb2.min.y - COINCIDENT_EPS || bb2.max.y < bb1.min.y - COINCIDENT_EPS
                {
                    continue;
                }

                let (u2, v2, f2) = edges[j];
                if (u1 == u2 && v1 == v2) || (u1 == v2 && v1 == u2) {
                    continue;
                }
                let c = verts[u2].pos.xy();
                let d = verts[v2].pos.xy();
                let is_prim2 = (f2 & EDGE_FLAG_PRIMARY) != 0;

                // Endpoint-on-edge splits (T-junctions & collinear overlaps).
                if u2 != u1 && u2 != v1 {
                    if let Some(t) = point_on_segment_2d_param(c, a, b, COINCIDENT_EPS) {
                        if t > 0.0
                            && t < 1.0
                            && c.distance(a) > COINCIDENT_EPS
                            && c.distance(b) > COINCIDENT_EPS
                        {
                            if prefer_primary_z && is_prim1 && !verts[u2].has_poly_z {
                                verts[u2].pos.z =
                                    verts[u1].pos.z + t * (verts[v1].pos.z - verts[u1].pos.z);
                                verts[u2].has_poly_z = true;
                            }
                            splits[i].push((t, u2));
                            any_split = true;
                        }
                    }
                }
                if v2 != u1 && v2 != v1 {
                    if let Some(t) = point_on_segment_2d_param(d, a, b, COINCIDENT_EPS) {
                        if t > 0.0
                            && t < 1.0
                            && d.distance(a) > COINCIDENT_EPS
                            && d.distance(b) > COINCIDENT_EPS
                        {
                            if prefer_primary_z && is_prim1 && !verts[v2].has_poly_z {
                                verts[v2].pos.z =
                                    verts[u1].pos.z + t * (verts[v1].pos.z - verts[u1].pos.z);
                                verts[v2].has_poly_z = true;
                            }
                            splits[i].push((t, v2));
                            any_split = true;
                        }
                    }
                }
                if u1 != u2 && u1 != v2 {
                    if let Some(u) = point_on_segment_2d_param(a, c, d, COINCIDENT_EPS) {
                        if u > 0.0
                            && u < 1.0
                            && a.distance(c) > COINCIDENT_EPS
                            && a.distance(d) > COINCIDENT_EPS
                        {
                            if prefer_primary_z && is_prim2 && !verts[u1].has_poly_z {
                                verts[u1].pos.z =
                                    verts[u2].pos.z + u * (verts[v2].pos.z - verts[u2].pos.z);
                                verts[u1].has_poly_z = true;
                            }
                            splits[j].push((u, u1));
                            any_split = true;
                        }
                    }
                }
                if v1 != u2 && v1 != v2 {
                    if let Some(u) = point_on_segment_2d_param(b, c, d, COINCIDENT_EPS) {
                        if u > 0.0
                            && u < 1.0
                            && b.distance(c) > COINCIDENT_EPS
                            && b.distance(d) > COINCIDENT_EPS
                        {
                            if prefer_primary_z && is_prim2 && !verts[v1].has_poly_z {
                                verts[v1].pos.z =
                                    verts[u2].pos.z + u * (verts[v2].pos.z - verts[u2].pos.z);
                                verts[v1].has_poly_z = true;
                            }
                            splits[j].push((u, v1));
                            any_split = true;
                        }
                    }
                }

                // Proper interior crossings.
                if u1 != u2 && u1 != v2 && v1 != u2 && v1 != v2 {
                    if let Some((t1, t2)) = segment_intersect_2d_params(a, b, c, d) {
                        let p_xy = a + (b - a).scale(t1);
                        let z1 = verts[u1].pos.z + t1 * (verts[v1].pos.z - verts[u1].pos.z);
                        let z2 = verts[u2].pos.z + t2 * (verts[v2].pos.z - verts[u2].pos.z);
                        let (z, from_poly) = if prefer_primary_z {
                            if is_prim1 {
                                (z1, true)
                            } else if is_prim2 {
                                (z2, true)
                            } else {
                                (0.5 * (z1 + z2), false)
                            }
                        } else {
                            (0.5 * (z1 + z2), false)
                        };
                        let vid = weld_arrangement_pt(p_xy, z, from_poly, verts, buckets);
                        if vid != u1 && vid != v1 {
                            splits[i].push((t1, vid));
                            any_split = true;
                        }
                        if vid != u2 && vid != v2 {
                            splits[j].push((t2, vid));
                            any_split = true;
                        }
                    }
                }
            }
        }

        if !any_split {
            break;
        }

        let mut next_map: BTreeMap<(usize, usize), u8> = BTreeMap::new();
        for (idx, &(u, v, flags)) in edges.iter().enumerate() {
            if splits[idx].is_empty() {
                if u != v {
                    let key = (u.min(v), u.max(v));
                    next_map
                        .entry(key)
                        .and_modify(|e| *e |= flags)
                        .or_insert(flags);
                }
                continue;
            }
            splits[idx].sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut prev = u;
            for &(_, mid) in &splits[idx] {
                if mid != prev && mid != v {
                    let key = (prev.min(mid), prev.max(mid));
                    next_map
                        .entry(key)
                        .and_modify(|e| *e |= flags)
                        .or_insert(flags);
                    prev = mid;
                }
            }
            if prev != v {
                let key = (prev.min(v), prev.max(v));
                next_map
                    .entry(key)
                    .and_modify(|e| *e |= flags)
                    .or_insert(flags);
            }
        }
        *edges = next_map.into_iter().map(|((u, v), f)| (u, v, f)).collect();
    }
}

fn point_in_or_on_ring_2d_local(pt: Vec2, ring: &[Vec2]) -> bool {
    if point_in_ring_2d_local(pt, ring) {
        return true;
    }
    let n = ring.len();
    for i in 0..n {
        if point_on_segment_2d_param(pt, ring[i], ring[(i + 1) % n], COINCIDENT_EPS).is_some() {
            return true;
        }
    }
    false
}

fn rings_overlap_or_touch_2d_local(ring_a: &[Vec2], ring_b: &[Vec2]) -> bool {
    let na = ring_a.len();
    let nb = ring_b.len();
    if na < 3 || nb < 3 {
        return false;
    }
    for i in 0..na {
        let a0 = ring_a[i];
        let a1 = ring_a[(i + 1) % na];
        for j in 0..nb {
            let b0 = ring_b[j];
            let b1 = ring_b[(j + 1) % nb];
            if segments_intersect_or_touch_2d(a0, a1, b0, b1, COINCIDENT_EPS) {
                return true;
            }
        }
    }
    ring_a.iter().any(|&p| point_in_ring_2d_local(p, ring_b))
        || ring_b.iter().any(|&p| point_in_ring_2d_local(p, ring_a))
}

fn ring_aabb_2d(ring: &[Vec2]) -> Option<Aabb2> {
    let first = *ring.first()?;
    let mut bb = Aabb2::new(first, first);
    for &p in &ring[1..] {
        bb.expand_point(p);
    }
    Some(bb)
}

fn aabb_intersects_eps(a: Aabb2, b: Aabb2, eps: f64) -> bool {
    !(a.max.x < b.min.x - eps
        || b.max.x < a.min.x - eps
        || a.max.y < b.min.y - eps
        || b.max.y < a.min.y - eps)
}

/// Fit a least-squares plane `z = a*x + b*y + c` to local 3D vertices.
/// Falls back to a horizontal plane `(0, 0, mean_z)` when XY points are collinear.
fn fit_plane_z_local(pts: &[Vec3]) -> (f64, f64, f64) {
    if pts.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let n = pts.len() as f64;
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut sz = 0.0;
    let mut sxx = 0.0;
    let mut sxy = 0.0;
    let mut syy = 0.0;
    let mut sxz = 0.0;
    let mut syz = 0.0;
    for &p in pts {
        sx += p.x;
        sy += p.y;
        sz += p.z;
        sxx += p.x * p.x;
        sxy += p.x * p.y;
        syy += p.y * p.y;
        sxz += p.x * p.z;
        syz += p.y * p.z;
    }

    let mean_z = sz / n;
    let mut m = [[sxx, sxy, sx, sxz], [sxy, syy, sy, syz], [sx, sy, n, sz]];

    // Gaussian elimination with partial pivoting (3x3).
    for col in 0..3 {
        let mut pivot_row = col;
        let mut pivot_abs = m[col][col].abs();
        for (r, row) in m.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > pivot_abs {
                pivot_abs = v;
                pivot_row = r;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs <= 1e-18 {
            return (0.0, 0.0, mean_z);
        }
        if pivot_row != col {
            m.swap(col, pivot_row);
        }
        let diag = m[col][col];
        for r in (col + 1)..3 {
            let factor = m[r][col] / diag;
            for c in col..4 {
                m[r][c] -= factor * m[col][c];
            }
        }
    }

    let c_val = m[2][3] / m[2][2];
    let b_val = (m[1][3] - m[1][2] * c_val) / m[1][1];
    let a_val = (m[0][3] - m[0][2] * c_val - m[0][1] * b_val) / m[0][0];
    if a_val.is_finite() && b_val.is_finite() && c_val.is_finite() {
        (a_val, b_val, c_val)
    } else {
        (0.0, 0.0, mean_z)
    }
}

fn sort_rings_deterministic(rings: &mut [Vec<Vec3>]) {
    rings.sort_by(|a, b| {
        let key = |r: &[Vec3]| -> (f64, f64) {
            let mut mx = f64::INFINITY;
            let mut my = f64::INFINITY;
            for v in r {
                if v.x < mx {
                    mx = v.x;
                }
                if v.y < my {
                    my = v.y;
                }
            }
            (mx, my)
        };
        let ka = key(a);
        let kb = key(b);
        ka.0.total_cmp(&kb.0).then_with(|| ka.1.total_cmp(&kb.1))
    });
}

// ---------------------------------------------------------------------------
// 1. Split Polygon by Element
// ---------------------------------------------------------------------------

/// Split a closed `polygon` using an open or closed `splitter` element in XY `LocalFrame` `f64`.
///
/// Returns `>= 2` closed polygons preserving `polygon.layer` and `polygon.string_id`.
/// Returns an error if `splitter` does not divide `polygon` into at least 2 regions.
pub fn split_polygon_by_element(
    polygon: &Polyline3D,
    splitter: &Polyline3D,
    options: PolygonOpOptions,
) -> Result<Vec<Polyline3D>, GeomError> {
    validate_closed_polygon(polygon)?;
    if splitter.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &splitter.vertices {
        validate_vec3(v)?;
    }
    let min_splitter = if splitter.closed { 3 } else { 2 };
    if splitter.vertices.len() < min_splitter {
        return Err(GeomError::InsufficientVertices {
            remaining: splitter.vertices.len(),
            minimum: min_splitter,
            closed: splitter.closed,
        });
    }

    let frame = LocalFrame::from_points(&polygon.vertices).ok_or(GeomError::EmptyInput)?;
    let poly_local_raw: Vec<Vec3> = polygon
        .vertices
        .iter()
        .map(|&v| frame.to_local(v))
        .collect();
    let poly_local = dedup_ring_local(&poly_local_raw);
    if poly_local.len() < 3 || signed_area_2d_local_vec3(&poly_local).abs() <= SLIVER_AREA_EPS {
        return Err(GeomError::InvalidBoundaryPolygon(
            "polygon has degenerate or zero 2D area".to_string(),
        ));
    }

    let poly_tris = build_poly_tris_local(&poly_local);
    let zero_frame = LocalFrame::new(Vec3::ZERO);

    let mut verts: Vec<ArrangementVertex> = Vec::new();
    let mut buckets: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut edges: Vec<(usize, usize, u8)> = Vec::new();

    // Add polygon boundary edges.
    let pn = poly_local.len();
    let poly_ids: Vec<usize> = poly_local
        .iter()
        .map(|&v| weld_arrangement_pt(v.xy(), v.z, true, &mut verts, &mut buckets))
        .collect();
    for i in 0..pn {
        let u = poly_ids[i];
        let v = poly_ids[(i + 1) % pn];
        if u != v {
            edges.push((u, v, EDGE_FLAG_PRIMARY));
        }
    }

    // Add splitter edges (open or closed).
    let splitter_local: Vec<Vec3> = splitter
        .vertices
        .iter()
        .map(|&v| frame.to_local(v))
        .collect();
    let sn = splitter_local.len();
    let splitter_ids: Vec<usize> = splitter_local
        .iter()
        .map(|&v| {
            let z = interpolate_z_from_poly(v.xy(), &poly_tris, &poly_local, zero_frame);
            weld_arrangement_pt(v.xy(), z, false, &mut verts, &mut buckets)
        })
        .collect();
    let seg_count = splitter.segment_count();
    for i in 0..seg_count {
        let u = splitter_ids[i];
        let v = splitter_ids[(i + 1) % sn];
        if u != v {
            edges.push((u, v, EDGE_FLAG_BARRIER));
        }
    }

    // Deduplicate initial edges while preserving combined flags.
    let mut init_map: BTreeMap<(usize, usize), u8> = BTreeMap::new();
    for (u, v, f) in edges {
        let key = (u.min(v), u.max(v));
        init_map.entry(key).and_modify(|e| *e |= f).or_insert(f);
    }
    let mut edges: Vec<(usize, usize, u8)> =
        init_map.into_iter().map(|((u, v), f)| (u, v, f)).collect();

    planarize_tagged_edges(&mut verts, &mut buckets, &mut edges, true);

    let mut barrier_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut cdt_edges: Vec<[u32; 2]> = Vec::with_capacity(edges.len());
    for &(u, v, f) in &edges {
        if u != v {
            cdt_edges.push(canonical_edge(u as u32, v as u32));
            if (f & EDGE_FLAG_BARRIER) != 0 {
                barrier_edges.insert((u.min(v), u.max(v)));
            }
        }
    }
    cdt_edges.sort_unstable();
    cdt_edges.dedup();

    let pts_3d: Vec<Vec3> = verts.iter().map(|v| v.pos).collect();
    let cdt = build_cdt(&pts_3d, &cdt_edges, 1e-12)?;
    let poly_ring_2d: Vec<Vec2> = poly_local.iter().map(|v| v.xy()).collect();

    // Keep triangles strictly inside `polygon`, recording arrangement vertex IDs.
    let mut kept_tris: Vec<[Vec3; 3]> = Vec::new();
    let mut kept_tri_ids: Vec<[usize; 3]> = Vec::new();
    let mut non_barrier_edge_to_tris: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();

    for &[i0, i1, i2] in &cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            cdt.vertex_vec3(i0),
            cdt.vertex_vec3(i1),
            cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        let orient = orient2d_raw(a.xy(), b.xy(), c.xy());
        if 0.5 * orient.abs() <= 1e-14 {
            continue;
        }
        let cent = Vec2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        if !point_in_ring_2d_local(cent, &poly_ring_2d) {
            continue;
        }
        let (Some(u0), Some(u1), Some(u2)) = (
            lookup_arrangement_pt(a.xy(), &verts, &buckets),
            lookup_arrangement_pt(b.xy(), &verts, &buckets),
            lookup_arrangement_pt(c.xy(), &verts, &buckets),
        ) else {
            continue;
        };
        let (tri_pts, tri_ids) = if orient >= 0.0 {
            ([a, b, c], [u0, u1, u2])
        } else {
            ([a, c, b], [u0, u2, u1])
        };

        let ti = kept_tris.len();
        kept_tris.push(tri_pts);
        kept_tri_ids.push(tri_ids);

        for k in 0..3 {
            let eu = tri_ids[k];
            let ev = tri_ids[(k + 1) % 3];
            let key = (eu.min(ev), eu.max(ev));
            if !barrier_edges.contains(&key) {
                non_barrier_edge_to_tris.entry(key).or_default().push(ti);
            }
        }
    }

    // Partition kept triangles into connected components separated by barrier edges.
    let mut visited = vec![false; kept_tris.len()];
    let mut queue = VecDeque::new();
    let mut all_rings_local: Vec<Vec<Vec3>> = Vec::new();

    for start in 0..kept_tris.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        queue.push_back(start);
        let mut comp_tris: Vec<[Vec3; 3]> = Vec::new();

        while let Some(ti) = queue.pop_front() {
            comp_tris.push(kept_tris[ti]);
            let ids = kept_tri_ids[ti];
            for k in 0..3 {
                let key = (ids[k].min(ids[(k + 1) % 3]), ids[k].max(ids[(k + 1) % 3]));
                if let Some(nbs) = non_barrier_edge_to_tris.get(&key) {
                    for &nb in nbs {
                        if !visited[nb] {
                            visited[nb] = true;
                            queue.push_back(nb);
                        }
                    }
                }
            }
        }

        extract_simple_rings_from_tris(&comp_tris, 0, &mut all_rings_local);
    }

    all_rings_local
        .retain(|r| r.len() >= 3 && signed_area_2d_local_vec3(r).abs() >= SLIVER_AREA_EPS);
    if all_rings_local.len() < 2 {
        return Err(GeomError::InvalidParameter(
            "Splitting element does not divide the selected polygon".to_string(),
        ));
    }

    sort_rings_deterministic(&mut all_rings_local);

    let flat_z = mean_z_world(&polygon.vertices);
    let mut out = Vec::with_capacity(all_rings_local.len());
    for ring_local in all_rings_local {
        let world_verts: Vec<Vec3> = ring_local
            .into_iter()
            .map(|v| {
                let z_local = if options.preserve_3d_z {
                    interpolate_z_from_poly(v.xy(), &poly_tris, &poly_local, zero_frame)
                } else {
                    flat_z - frame.origin.z
                };
                frame.to_world(Vec3::new(v.x, v.y, z_local))
            })
            .collect();
        out.push(clone_closed_with_template(polygon, world_verts));
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// 2. Build Bounding Polygon at Seed Point
// ---------------------------------------------------------------------------

/// Build the tightest closed bounding polygon enclosing `seed_point` formed by `elements`
/// (open polylines and/or closed polygons) in XY `LocalFrame` `f64`.
///
/// Overhanging tails and internal dangling spurs are pruned before half-edge face tracing.
pub fn build_bounding_polygon_at_point(
    seed_point: Vec3,
    elements: &[Polyline3D],
    options: PolygonOpOptions,
) -> Result<Polyline3D, GeomError> {
    validate_vec3(seed_point)?;
    if elements.is_empty() {
        return Err(GeomError::InvalidParameter(
            "Clicked point is not enclosed by elements".to_string(),
        ));
    }
    for el in elements {
        for &v in &el.vertices {
            validate_vec3(v)?;
        }
    }

    // Center LocalFrame at seed_point so seed_xy = (0, 0) with maximum UTM precision.
    let frame = LocalFrame::new(seed_point);
    let mut verts: Vec<ArrangementVertex> = Vec::new();
    let mut buckets: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut edge_set: BTreeSet<(usize, usize)> = BTreeSet::new();

    for el in elements {
        let n = el.vertices.len();
        let segs = el.segment_count();
        if segs == 0 {
            continue;
        }
        let ids: Vec<usize> = el
            .vertices
            .iter()
            .map(|&v| {
                let lv = frame.to_local(v);
                weld_arrangement_pt(lv.xy(), lv.z, false, &mut verts, &mut buckets)
            })
            .collect();
        for i in 0..segs {
            let u = ids[i];
            let v = ids[(i + 1) % n];
            if u != v && verts[u].pos.xy().distance(verts[v].pos.xy()) > COINCIDENT_EPS {
                edge_set.insert((u.min(v), u.max(v)));
            }
        }
    }

    if edge_set.is_empty() {
        return Err(GeomError::InvalidParameter(
            "Clicked point is not enclosed by elements".to_string(),
        ));
    }

    let mut edges: Vec<(usize, usize, u8)> =
        edge_set.into_iter().map(|(u, v)| (u, v, 0u8)).collect();
    planarize_tagged_edges(&mut verts, &mut buckets, &mut edges, false);

    // Build undirected adjacency and iteratively prune degree-1 (dangling) vertices/spurs.
    let v_count = verts.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); v_count];
    for &(u, v, _) in &edges {
        if u != v {
            adj[u].push(v);
            adj[v].push(u);
        }
    }
    for nbs in &mut adj {
        nbs.sort_unstable();
        nbs.dedup();
    }

    let mut deg1_queue: VecDeque<usize> = VecDeque::new();
    for (u, nbs) in adj.iter().enumerate() {
        if nbs.len() == 1 {
            deg1_queue.push_back(u);
        }
    }
    while let Some(u) = deg1_queue.pop_front() {
        if adj[u].len() != 1 {
            continue;
        }
        let v = adj[u][0];
        adj[u].clear();
        adj[v].retain(|&w| w != u);
        if adj[v].len() == 1 {
            deg1_queue.push_back(v);
        }
    }

    // Collect surviving undirected edges.
    let mut active_edges: Vec<(usize, usize)> = Vec::new();
    let mut active_verts: Vec<usize> = Vec::new();
    for (u, nbs) in adj.iter().enumerate() {
        if nbs.len() >= 2 {
            active_verts.push(u);
            for &v in nbs {
                if u < v {
                    active_edges.push((u, v));
                }
            }
        }
    }

    if active_edges.len() < 3 {
        return Err(GeomError::InvalidParameter(
            "Clicked point is not enclosed by elements".to_string(),
        ));
    }

    // Pick a deterministic ray direction from seed_xy = (0, 0) that avoids hitting any vertex.
    const RAY_ANGLES: [f64; 8] = [0.0, 0.137, 0.419, 0.913, 1.471, 2.133, 2.817, 3.711];
    let mut chosen_dir = Vec2::new(1.0, 0.0);
    for &ang in &RAY_ANGLES {
        let dir = Vec2::new(ang.cos(), ang.sin());
        let hits_vertex = active_verts.iter().any(|&vid| {
            let p = verts[vid].pos.xy();
            let along = p.dot(dir);
            let perp = p.cross(dir).abs();
            along >= -COINCIDENT_EPS && perp <= 1e-8
        });
        if !hits_vertex {
            chosen_dir = dir;
            break;
        }
    }

    // Find all active edges intersected by the positive ray `p(t) = t * chosen_dir, t > 0`.
    let mut ray_hits: Vec<(f64, usize, usize)> = Vec::new();
    for &(u, v) in &active_edges {
        let a = verts[u].pos.xy();
        let b = verts[v].pos.xy();
        let ab = b - a;
        let denom = chosen_dir.cross(ab);
        if denom.abs() <= ZERO_LEN_EPS {
            continue;
        }
        // Solve: t * chosen_dir = a + s * ab  =>  t = (a x ab) / (dir x ab), s = (a x dir) / (dir x ab)
        let t = a.cross(ab) / denom;
        let s = a.cross(chosen_dir) / denom;
        if t.is_finite()
            && s.is_finite()
            && t > COINCIDENT_EPS
            && (-COINCIDENT_EPS..=1.0 + COINCIDENT_EPS).contains(&s)
        {
            ray_hits.push((t, u, v));
        }
    }

    ray_hits.sort_by(|x, y| x.0.total_cmp(&y.0));

    let seed_xy = Vec2::ZERO;
    let max_steps = active_edges.len() * 2 + 4;

    for &(_t, u, v) in &ray_hits {
        let orient = orient2d_raw(verts[u].pos.xy(), verts[v].pos.xy(), seed_xy);
        let (start_u, start_v) = if orient > 0.0 {
            (u, v)
        } else if orient < 0.0 {
            (v, u)
        } else {
            continue;
        };

        // Trace the minimal CCW face (interior on the left of each directed half-edge)
        // by choosing the outgoing edge with the smallest clockwise angle from `back = cur_u - cur_v`.
        let mut loop_ids: Vec<usize> = vec![start_u];
        let mut cur_u = start_u;
        let mut cur_v = start_v;
        let mut closed_ok = false;

        for _ in 0..max_steps {
            loop_ids.push(cur_v);
            let nbs = &adj[cur_v];
            if nbs.len() < 2 {
                break;
            }
            let back = verts[cur_u].pos.xy() - verts[cur_v].pos.xy();
            let back_ang = back.y.atan2(back.x);

            let mut best_next: Option<usize> = None;
            let mut best_cw_delta = f64::INFINITY;
            for &cand in nbs {
                if cand == cur_u {
                    continue;
                }
                let out = verts[cand].pos.xy() - verts[cur_v].pos.xy();
                let out_ang = out.y.atan2(out.x);
                let mut cw_delta = (back_ang - out_ang).rem_euclid(std::f64::consts::TAU);
                if cw_delta <= 1e-12 {
                    cw_delta = std::f64::consts::TAU;
                }
                if cw_delta < best_cw_delta {
                    best_cw_delta = cw_delta;
                    best_next = Some(cand);
                }
            }

            let Some(next_v) = best_next else {
                break;
            };
            cur_u = cur_v;
            cur_v = next_v;
            if cur_u == start_u && cur_v == start_v {
                closed_ok = true;
                break;
            }
        }

        if !closed_ok {
            continue;
        }
        // `loop_ids` ends with `start_u` (pushed when `cur_v == start_u`), remove duplicate closing id.
        if loop_ids.last() == Some(&start_u) {
            loop_ids.pop();
        }
        if loop_ids.len() < 3 {
            continue;
        }

        let ring_2d: Vec<Vec2> = loop_ids.iter().map(|&id| verts[id].pos.xy()).collect();
        let area = signed_area_2d_local_vec2(&ring_2d);
        if area <= SLIVER_AREA_EPS {
            continue;
        }
        if !point_in_ring_2d_local(seed_xy, &ring_2d) {
            continue;
        }

        let world_verts: Vec<Vec3> = loop_ids
            .into_iter()
            .map(|id| {
                let p = verts[id].pos;
                if options.preserve_3d_z {
                    frame.to_world(p)
                } else {
                    let w = frame.to_world(p);
                    Vec3::new(w.x, w.y, seed_point.z)
                }
            })
            .collect();

        return Ok(Polyline3D {
            vertices: world_verts,
            closed: true,
            layer: String::new(),
            string_id: None,
        });
    }

    Err(GeomError::InvalidParameter(
        "Clicked point is not enclosed by elements".to_string(),
    ))
}

// ---------------------------------------------------------------------------
// 3. Intersect Polygons 2D
// ---------------------------------------------------------------------------

/// Compute the 2D intersection `poly_a ∩ poly_b` of two closed polygons.
///
/// Returns `Ok(Vec::new())` when the polygons are disjoint.
pub fn intersect_polygons_2d(
    poly_a: &Polyline3D,
    poly_b: &Polyline3D,
    options: PolygonOpOptions,
) -> Result<Vec<Polyline3D>, GeomError> {
    validate_closed_polygon(poly_a)?;
    validate_closed_polygon(poly_b)?;

    let bnd_b = BoundaryPolygon {
        exterior: poly_b.vertices.iter().map(|v| v.xy()).collect(),
        holes: Vec::new(),
    };
    let mut out = clip_polyline_to_polygon_2d(poly_a, &bnd_b, ClipPolygonMode::DeleteOutside)?;
    if !options.preserve_3d_z {
        let flat_z = mean_z_world(&poly_a.vertices);
        flatten_polylines_z(&mut out, flat_z);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 4. Exclude Polygon 2D
// ---------------------------------------------------------------------------

/// Compute the 2D difference `target \ exclusion` of two closed polygons.
///
/// Preserves Z interpolated from `target` (or flattens to `target` drafting plane Z
/// when `!options.preserve_3d_z`).
pub fn exclude_polygon_2d(
    target: &Polyline3D,
    exclusion: &Polyline3D,
    options: PolygonOpOptions,
) -> Result<Vec<Polyline3D>, GeomError> {
    validate_closed_polygon(target)?;
    validate_closed_polygon(exclusion)?;

    let bnd_excl = BoundaryPolygon {
        exterior: exclusion.vertices.iter().map(|v| v.xy()).collect(),
        holes: Vec::new(),
    };
    let mut out = clip_polyline_to_polygon_2d(target, &bnd_excl, ClipPolygonMode::DeleteInside)?;
    if !options.preserve_3d_z {
        let flat_z = mean_z_world(&target.vertices);
        flatten_polylines_z(&mut out, flat_z);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 5. Merge Polygons 2D (Pair)
// ---------------------------------------------------------------------------

/// Compute the 2D union `poly_a ∪ poly_b` of two overlapping or touching closed polygons.
///
/// Returns an error if the polygons do not overlap or touch in 2D.
pub fn merge_polygons_2d(
    poly_a: &Polyline3D,
    poly_b: &Polyline3D,
    use_first_plane: bool,
    options: PolygonOpOptions,
) -> Result<Vec<Polyline3D>, GeomError> {
    validate_closed_polygon(poly_a)?;
    validate_closed_polygon(poly_b)?;

    let frame = LocalFrame::from_points(&poly_a.vertices).ok_or(GeomError::EmptyInput)?;
    let a_local = dedup_ring_local(
        &poly_a
            .vertices
            .iter()
            .map(|&v| frame.to_local(v))
            .collect::<Vec<_>>(),
    );
    let b_local = dedup_ring_local(
        &poly_b
            .vertices
            .iter()
            .map(|&v| frame.to_local(v))
            .collect::<Vec<_>>(),
    );
    let ring_a: Vec<Vec2> = a_local.iter().map(|v| v.xy()).collect();
    let ring_b: Vec<Vec2> = b_local.iter().map(|v| v.xy()).collect();

    let (Some(bb_a), Some(bb_b)) = (ring_aabb_2d(&ring_a), ring_aabb_2d(&ring_b)) else {
        return Err(GeomError::InvalidBoundaryPolygon(
            "polygon has degenerate or zero 2D area".to_string(),
        ));
    };
    if !aabb_intersects_eps(bb_a, bb_b, COINCIDENT_EPS)
        || !rings_overlap_or_touch_2d_local(&ring_a, &ring_b)
    {
        return Err(GeomError::InvalidParameter(
            "Selected polygons do not overlap or touch".to_string(),
        ));
    }

    let mut verts: Vec<ArrangementVertex> = Vec::new();
    let mut buckets: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut edge_map: BTreeMap<(usize, usize), u8> = BTreeMap::new();

    let add_ring = |ring_3d: &[Vec3],
                    flag: u8,
                    verts: &mut Vec<ArrangementVertex>,
                    buckets: &mut BTreeMap<(i64, i64), Vec<usize>>,
                    edge_map: &mut BTreeMap<(usize, usize), u8>| {
        let is_primary = (flag & EDGE_FLAG_PRIMARY) != 0;
        let ids: Vec<usize> = ring_3d
            .iter()
            .map(|&v| weld_arrangement_pt(v.xy(), v.z, is_primary, verts, buckets))
            .collect();
        let n = ids.len();
        for i in 0..n {
            let u = ids[i];
            let v = ids[(i + 1) % n];
            if u != v {
                let key = (u.min(v), u.max(v));
                edge_map
                    .entry(key)
                    .and_modify(|e| *e |= flag)
                    .or_insert(flag);
            }
        }
    };

    add_ring(
        &a_local,
        EDGE_FLAG_PRIMARY,
        &mut verts,
        &mut buckets,
        &mut edge_map,
    );
    add_ring(&b_local, 0, &mut verts, &mut buckets, &mut edge_map);

    let mut edges: Vec<(usize, usize, u8)> =
        edge_map.into_iter().map(|((u, v), f)| (u, v, f)).collect();
    planarize_tagged_edges(&mut verts, &mut buckets, &mut edges, true);

    let pts_3d: Vec<Vec3> = verts.iter().map(|v| v.pos).collect();
    let mut cdt_edges: Vec<[u32; 2]> = edges
        .iter()
        .filter(|&&(u, v, _)| u != v)
        .map(|&(u, v, _)| canonical_edge(u as u32, v as u32))
        .collect();
    cdt_edges.sort_unstable();
    cdt_edges.dedup();

    let cdt = build_cdt(&pts_3d, &cdt_edges, 1e-12)?;
    let mut union_tris: Vec<[Vec3; 3]> = Vec::new();
    for &[i0, i1, i2] in &cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            cdt.vertex_vec3(i0),
            cdt.vertex_vec3(i1),
            cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        let orient = orient2d_raw(a.xy(), b.xy(), c.xy());
        if 0.5 * orient.abs() <= 1e-14 {
            continue;
        }
        let cent = Vec2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        if point_in_ring_2d_local(cent, &ring_a) || point_in_ring_2d_local(cent, &ring_b) {
            let tri = if orient >= 0.0 { [a, b, c] } else { [a, c, b] };
            union_tris.push(tri);
        }
    }

    let mut rings_local: Vec<Vec<Vec3>> = Vec::new();
    extract_simple_rings_from_tris(&union_tris, 0, &mut rings_local);
    rings_local.retain(|r| r.len() >= 3 && signed_area_2d_local_vec3(r).abs() >= SLIVER_AREA_EPS);
    sort_rings_deterministic(&mut rings_local);

    let tris_a = build_poly_tris_local(&a_local);
    let tris_b = build_poly_tris_local(&b_local);
    let plane_a = fit_plane_z_local(&a_local);
    let zero_frame = LocalFrame::new(Vec3::ZERO);
    let flat_z_local = mean_z_world(&poly_a.vertices) - frame.origin.z;

    let mut out = Vec::with_capacity(rings_local.len());
    for ring_local in rings_local {
        let world_verts: Vec<Vec3> = ring_local
            .into_iter()
            .map(|v| {
                let xy = v.xy();
                let z_local = if !options.preserve_3d_z {
                    flat_z_local
                } else if use_first_plane {
                    if point_in_or_on_ring_2d_local(xy, &ring_a) {
                        interpolate_z_from_poly(xy, &tris_a, &a_local, zero_frame)
                    } else {
                        plane_a.0 * xy.x + plane_a.1 * xy.y + plane_a.2
                    }
                } else if point_in_or_on_ring_2d_local(xy, &ring_a) {
                    interpolate_z_from_poly(xy, &tris_a, &a_local, zero_frame)
                } else {
                    interpolate_z_from_poly(xy, &tris_b, &b_local, zero_frame)
                };
                frame.to_world(Vec3::new(xy.x, xy.y, z_local))
            })
            .collect();
        out.push(clone_closed_with_template(poly_a, world_verts));
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// 6. Merge Polygons All 2D (Batch Connected Components)
// ---------------------------------------------------------------------------

/// Merge all overlapping or touching polygons in `polygons` into their 2D union per
/// connected component.
///
/// Requires `polygons.len() >= 2`. Disjoint components of size 1 are returned unchanged
/// (flattened to their mean Z if `!options.preserve_3d_z`). Output ordering is deterministic.
pub fn merge_polygons_all_2d(
    polygons: &[Polyline3D],
    options: PolygonOpOptions,
) -> Result<Vec<Polyline3D>, GeomError> {
    if polygons.len() < 2 {
        return Err(GeomError::InvalidParameter(format!(
            "merge_polygons_all_2d requires at least 2 polygons, got {}",
            polygons.len()
        )));
    }
    for poly in polygons {
        validate_closed_polygon(poly)?;
    }

    let n = polygons.len();
    let global_frame =
        LocalFrame::from_points(&polygons[0].vertices).ok_or(GeomError::EmptyInput)?;
    let mut rings_global: Vec<Vec<Vec2>> = Vec::with_capacity(n);
    let mut bbs_global: Vec<Aabb2> = Vec::with_capacity(n);

    for poly in polygons {
        let local_3d = dedup_ring_local(
            &poly
                .vertices
                .iter()
                .map(|&v| global_frame.to_local(v))
                .collect::<Vec<_>>(),
        );
        let ring_2d: Vec<Vec2> = local_3d.iter().map(|v| v.xy()).collect();
        let bb = ring_aabb_2d(&ring_2d).ok_or_else(|| {
            GeomError::InvalidBoundaryPolygon("polygon has degenerate or zero 2D area".to_string())
        })?;
        rings_global.push(ring_2d);
        bbs_global.push(bb);
    }

    // Build adjacency between overlapping/touching polygons.
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        for j in (i + 1)..n {
            if aabb_intersects_eps(bbs_global[i], bbs_global[j], COINCIDENT_EPS)
                && rings_overlap_or_touch_2d_local(&rings_global[i], &rings_global[j])
            {
                adj[i].push(j);
                adj[j].push(i);
            }
        }
    }

    // Deterministic connected components ordered by smallest member index.
    let mut visited = vec![false; n];
    let mut queue = VecDeque::new();
    let mut out: Vec<Polyline3D> = Vec::new();

    for start in 0..n {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        queue.push_back(start);
        let mut comp: Vec<usize> = Vec::new();
        while let Some(u) = queue.pop_front() {
            comp.push(u);
            for &nb in &adj[u] {
                if !visited[nb] {
                    visited[nb] = true;
                    queue.push_back(nb);
                }
            }
        }
        comp.sort_unstable();

        if comp.len() == 1 {
            let mut single = polygons[comp[0]].clone();
            if !options.preserve_3d_z {
                let flat_z = mean_z_world(&single.vertices);
                for v in &mut single.vertices {
                    v.z = flat_z;
                }
            }
            out.push(single);
            continue;
        }

        let primary = &polygons[comp[0]];
        let comp_frame = LocalFrame::from_points(&primary.vertices).ok_or(GeomError::EmptyInput)?;

        let mut comp_locals: Vec<Vec<Vec3>> = Vec::with_capacity(comp.len());
        let mut comp_rings_2d: Vec<Vec<Vec2>> = Vec::with_capacity(comp.len());
        let mut verts: Vec<ArrangementVertex> = Vec::new();
        let mut buckets: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
        let mut edge_map: BTreeMap<(usize, usize), u8> = BTreeMap::new();

        for (local_idx, &poly_idx) in comp.iter().enumerate() {
            let local_3d = dedup_ring_local(
                &polygons[poly_idx]
                    .vertices
                    .iter()
                    .map(|&v| comp_frame.to_local(v))
                    .collect::<Vec<_>>(),
            );
            let ring_2d: Vec<Vec2> = local_3d.iter().map(|v| v.xy()).collect();
            let flag = if local_idx == 0 { EDGE_FLAG_PRIMARY } else { 0 };
            let ids: Vec<usize> = local_3d
                .iter()
                .map(|&v| {
                    weld_arrangement_pt(v.xy(), v.z, local_idx == 0, &mut verts, &mut buckets)
                })
                .collect();
            let m = ids.len();
            for i in 0..m {
                let u = ids[i];
                let v = ids[(i + 1) % m];
                if u != v {
                    let key = (u.min(v), u.max(v));
                    edge_map
                        .entry(key)
                        .and_modify(|e| *e |= flag)
                        .or_insert(flag);
                }
            }
            comp_locals.push(local_3d);
            comp_rings_2d.push(ring_2d);
        }

        let mut edges: Vec<(usize, usize, u8)> =
            edge_map.into_iter().map(|((u, v), f)| (u, v, f)).collect();
        planarize_tagged_edges(&mut verts, &mut buckets, &mut edges, true);

        let pts_3d: Vec<Vec3> = verts.iter().map(|v| v.pos).collect();
        let mut cdt_edges: Vec<[u32; 2]> = edges
            .iter()
            .filter(|&&(u, v, _)| u != v)
            .map(|&(u, v, _)| canonical_edge(u as u32, v as u32))
            .collect();
        cdt_edges.sort_unstable();
        cdt_edges.dedup();

        let cdt = build_cdt(&pts_3d, &cdt_edges, 1e-12)?;
        let mut union_tris: Vec<[Vec3; 3]> = Vec::new();
        for &[i0, i1, i2] in &cdt.triangles {
            let (Some(a), Some(b), Some(c)) = (
                cdt.vertex_vec3(i0),
                cdt.vertex_vec3(i1),
                cdt.vertex_vec3(i2),
            ) else {
                continue;
            };
            let orient = orient2d_raw(a.xy(), b.xy(), c.xy());
            if 0.5 * orient.abs() <= 1e-14 {
                continue;
            }
            let cent = Vec2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
            if comp_rings_2d
                .iter()
                .any(|r| point_in_ring_2d_local(cent, r))
            {
                let tri = if orient >= 0.0 { [a, b, c] } else { [a, c, b] };
                union_tris.push(tri);
            }
        }

        let mut rings_local: Vec<Vec<Vec3>> = Vec::new();
        extract_simple_rings_from_tris(&union_tris, 0, &mut rings_local);
        rings_local
            .retain(|r| r.len() >= 3 && signed_area_2d_local_vec3(r).abs() >= SLIVER_AREA_EPS);
        sort_rings_deterministic(&mut rings_local);

        let comp_tris: Vec<Vec<[Vec3; 3]>> = comp_locals
            .iter()
            .map(|p| build_poly_tris_local(p))
            .collect();
        let zero_frame = LocalFrame::new(Vec3::ZERO);
        let flat_z_local = mean_z_world(&primary.vertices) - comp_frame.origin.z;

        for ring_local in rings_local {
            let world_verts: Vec<Vec3> = ring_local
                .into_iter()
                .map(|v| {
                    let xy = v.xy();
                    let z_local = if !options.preserve_3d_z {
                        flat_z_local
                    } else if let Some(owner) = comp_rings_2d
                        .iter()
                        .position(|r| point_in_or_on_ring_2d_local(xy, r))
                    {
                        interpolate_z_from_poly(
                            xy,
                            &comp_tris[owner],
                            &comp_locals[owner],
                            zero_frame,
                        )
                    } else {
                        interpolate_z_from_poly(xy, &comp_tris[0], &comp_locals[0], zero_frame)
                    };
                    comp_frame.to_world(Vec3::new(xy.x, xy.y, z_local))
                })
                .collect();
            out.push(clone_closed_with_template(primary, world_verts));
        }
    }

    Ok(out)
}
