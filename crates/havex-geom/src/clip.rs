use crate::aabb::{Aabb2, Aabb3};
use crate::bvh::FlatBvh;
use crate::cdt::build_cdt;
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::{
    barycentric_z, orient2d_raw, point_in_triangle_2d, segment_intersects_strict_raw,
};
use crate::primitives::BoundaryPolygon;
use crate::tin::{canonical_ccw_triangle, canonical_edge, TinMesh};
use std::collections::{BTreeMap, BTreeSet};

const WELD_TOL: f64 = 1e-9;

/// Clip a `TinMesh` exactly against a closed 2D `BoundaryPolygon` (supporting convex/concave
/// exterior rings and optional interior holes).
///
/// Newly created boundary vertices receive exact `f64` elevations interpolated via
/// `barycentric_z` on the parent triangle's plane.
pub fn clip_tin_to_boundary(
    mesh: &TinMesh,
    bvh: &FlatBvh,
    boundary: &BoundaryPolygon,
    min_triangle_area: f64,
) -> Result<TinMesh, GeomError> {
    clip_tin_to_boundaries(mesh, bvh, std::slice::from_ref(boundary), min_triangle_area)
}

/// Clip a `TinMesh` exactly against one or more closed 2D `BoundaryPolygon`s and merge
/// all resulting triangles into a single welded, compacted `TinMesh`.
///
/// Polygons that do not intersect `mesh` are skipped; an error is returned only if
/// `boundaries` is empty, a polygon is invalid, or the combined result has zero triangles.
pub fn clip_tin_to_boundaries(
    mesh: &TinMesh,
    bvh: &FlatBvh,
    boundaries: &[BoundaryPolygon],
    min_triangle_area: f64,
) -> Result<TinMesh, GeomError> {
    if !min_triangle_area.is_finite() || min_triangle_area < 0.0 {
        return Err(GeomError::InvalidTolerance(min_triangle_area));
    }
    if mesh.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    if boundaries.is_empty() {
        return Err(GeomError::InvalidBoundaryPolygon(
            "at least one boundary polygon is required".to_string(),
        ));
    }

    let orig_breaklines: BTreeSet<[u32; 2]> = mesh
        .breakline_edges
        .iter()
        .map(|&[u, v]| canonical_edge(u, v))
        .collect();

    let weld_frame = LocalFrame::new(mesh.aabb.center());
    let mut out_vertices: Vec<[f64; 3]> = Vec::new();
    let mut out_local: Vec<Vec3> = Vec::new();
    let mut weld_buckets: BTreeMap<(i64, i64, i64), Vec<u32>> = BTreeMap::new();
    let mut out_triangles: Vec<[u32; 3]> = Vec::new();
    let mut out_breaklines: BTreeSet<[u32; 2]> = BTreeSet::new();

    let mut cand_tris: Vec<u32> = Vec::new();
    let mut b_cands: Vec<u32> = Vec::new();

    for boundary in boundaries {
        // 1. Validate and normalize exterior (CCW) and holes (CW).
        let mut exterior = clean_ring(&boundary.exterior, "exterior")?;
        let frame = compute_ring_frame(&exterior)?;

        let ext_area = signed_ring_area_local(&exterior, frame);
        if ext_area.abs() <= 1e-12 {
            return Err(GeomError::InvalidBoundaryPolygon(
                "exterior ring has zero area".to_string(),
            ));
        }
        if ext_area < 0.0 {
            exterior.reverse();
        }

        let mut holes: Vec<Vec<Vec2>> = Vec::with_capacity(boundary.holes.len());
        for (hi, hole) in boundary.holes.iter().enumerate() {
            let mut cleaned = clean_ring(hole, &format!("hole[{hi}]"))?;
            let h_area = signed_ring_area_local(&cleaned, frame);
            if h_area.abs() <= 1e-12 {
                return Err(GeomError::InvalidBoundaryPolygon(format!(
                    "hole[{hi}] has zero area"
                )));
            }
            if h_area > 0.0 {
                cleaned.reverse();
            }
            holes.push(cleaned);
        }

        let boundary_aabb = Aabb2::from_points(&exterior).ok_or_else(|| {
            GeomError::InvalidBoundaryPolygon("could not compute exterior AABB".to_string())
        })?;

        // Fast skip if this boundary does not overlap the mesh AABB at all.
        if !boundary_aabb.intersects(mesh.aabb.xy()) {
            continue;
        }

        // 2. Filter candidate TIN triangles via BVH.
        cand_tris.clear();
        bvh.query_aabb_2d(boundary_aabb, &mut cand_tris);
        if cand_tris.is_empty() {
            continue;
        }
        cand_tris.sort_unstable();
        cand_tris.dedup();

        // 3. Triangulate boundary polygon (exterior minus holes) via 2.5D CDT.
        let boundary_tris_local = triangulate_boundary_local(&exterior, &holes, frame)?;
        if boundary_tris_local.is_empty() {
            return Err(GeomError::InvalidBoundaryPolygon(
                "boundary polygon produced zero interior triangles".to_string(),
            ));
        }

        let boundary_tri_aabbs: Vec<Aabb3> = boundary_tris_local
            .iter()
            .map(|&[a, b, c]| {
                let wa = frame.to_world_2d(a);
                let wb = frame.to_world_2d(b);
                let wc = frame.to_world_2d(c);
                let mut bb = Aabb3::new(Vec3::new(wa.x, wa.y, 0.0), Vec3::new(wa.x, wa.y, 0.0));
                bb.expand_point(Vec3::new(wb.x, wb.y, 0.0));
                bb.expand_point(Vec3::new(wc.x, wc.y, 0.0));
                bb
            })
            .collect();
        let boundary_bvh = FlatBvh::build_from_aabbs(&boundary_tri_aabbs);

        let ext_local: Vec<Vec2> = exterior.iter().map(|&p| frame.to_local_2d(p)).collect();
        let holes_local: Vec<Vec<Vec2>> = holes
            .iter()
            .map(|h| h.iter().map(|&p| frame.to_local_2d(p)).collect())
            .collect();

        let mut all_boundary_edges_local: Vec<(Vec2, Vec2, Aabb2)> = Vec::new();
        push_ring_edges(&ext_local, &mut all_boundary_edges_local);
        for h in &holes_local {
            push_ring_edges(h, &mut all_boundary_edges_local);
        }

        let mut all_boundary_pts_local: Vec<Vec2> = Vec::new();
        all_boundary_pts_local.extend_from_slice(&ext_local);
        for h in &holes_local {
            all_boundary_pts_local.extend_from_slice(h);
        }

        for &tri_idx in &cand_tris {
            let Some(&[i0, i1, i2]) = mesh.triangles.get(tri_idx as usize) else {
                continue;
            };
            let (Some(a), Some(b), Some(c)) = (
                mesh.vertex_vec3(i0),
                mesh.vertex_vec3(i1),
                mesh.vertex_vec3(i2),
            ) else {
                continue;
            };

            let la = frame.to_local_2d(a.xy());
            let lb = frame.to_local_2d(b.xy());
            let lc = frame.to_local_2d(c.xy());
            let tri_local_bb = triangle_aabb2(la, lb, lc);

            let mut parent_bl_segs: [(Vec2, Vec2); 3] = [(Vec2::ZERO, Vec2::ZERO); 3];
            let mut parent_bl_count = 0usize;
            if !orig_breaklines.is_empty() {
                let tri_edges = [
                    (canonical_edge(i0, i1), la, lb),
                    (canonical_edge(i1, i2), lb, lc),
                    (canonical_edge(i2, i0), lc, la),
                ];
                for (e, p0, p1) in tri_edges {
                    if orig_breaklines.contains(&e) {
                        parent_bl_segs[parent_bl_count] = (p0, p1);
                        parent_bl_count += 1;
                    }
                }
            }

            let strictly_inside = is_strictly_inside_polygon(la, &ext_local, &holes_local)
                && is_strictly_inside_polygon(lb, &ext_local, &holes_local)
                && is_strictly_inside_polygon(lc, &ext_local, &holes_local)
                && !triangle_touches_boundary(
                    la,
                    lb,
                    lc,
                    tri_local_bb,
                    &all_boundary_edges_local,
                    &all_boundary_pts_local,
                );

            if strictly_inside {
                let w0 = weld_vertex(
                    a,
                    weld_frame,
                    &mut out_vertices,
                    &mut out_local,
                    &mut weld_buckets,
                );
                let w1 = weld_vertex(
                    b,
                    weld_frame,
                    &mut out_vertices,
                    &mut out_local,
                    &mut weld_buckets,
                );
                let w2 = weld_vertex(
                    c,
                    weld_frame,
                    &mut out_vertices,
                    &mut out_local,
                    &mut weld_buckets,
                );
                if w0 != w1 && w1 != w2 && w2 != w0 {
                    out_triangles.push(canonical_ccw_triangle([w0, w1, w2]));
                    if parent_bl_count > 0 {
                        if orig_breaklines.contains(&canonical_edge(i0, i1)) {
                            out_breaklines.insert(canonical_edge(w0, w1));
                        }
                        if orig_breaklines.contains(&canonical_edge(i1, i2)) {
                            out_breaklines.insert(canonical_edge(w1, w2));
                        }
                        if orig_breaklines.contains(&canonical_edge(i2, i0)) {
                            out_breaklines.insert(canonical_edge(w2, w0));
                        }
                    }
                }
                continue;
            }

            let tri_world_bb = triangle_aabb2(a.xy(), b.xy(), c.xy());
            b_cands.clear();
            boundary_bvh.query_aabb_2d(tri_world_bb, &mut b_cands);
            b_cands.sort_unstable();
            b_cands.dedup();

            for &bj in &b_cands {
                let clip_tri = boundary_tris_local[bj as usize];
                let mut poly = [Vec2::ZERO; 12];
                let poly_len =
                    clip_triangle_against_ccw_triangle([la, lb, lc], clip_tri, &mut poly);
                if poly_len < 3 {
                    continue;
                }

                let p0 = poly[0];
                for k in 1..(poly_len - 1) {
                    let p1 = poly[k];
                    let p2 = poly[k + 1];
                    let orient = orient2d_raw(p0, p1, p2);
                    let area = 0.5 * orient.abs();
                    if orient <= 0.0 || area < min_triangle_area {
                        continue;
                    }

                    let wp0_2d = frame.to_world_2d(p0);
                    let wp1_2d = frame.to_world_2d(p1);
                    let wp2_2d = frame.to_world_2d(p2);

                    let (Some(z0), Some(z1), Some(z2)) = (
                        barycentric_z(wp0_2d, a, b, c, frame),
                        barycentric_z(wp1_2d, a, b, c, frame),
                        barycentric_z(wp2_2d, a, b, c, frame),
                    ) else {
                        continue;
                    };

                    let w0 = weld_vertex(
                        Vec3::new(wp0_2d.x, wp0_2d.y, z0),
                        weld_frame,
                        &mut out_vertices,
                        &mut out_local,
                        &mut weld_buckets,
                    );
                    let w1 = weld_vertex(
                        Vec3::new(wp1_2d.x, wp1_2d.y, z1),
                        weld_frame,
                        &mut out_vertices,
                        &mut out_local,
                        &mut weld_buckets,
                    );
                    let w2 = weld_vertex(
                        Vec3::new(wp2_2d.x, wp2_2d.y, z2),
                        weld_frame,
                        &mut out_vertices,
                        &mut out_local,
                        &mut weld_buckets,
                    );

                    if w0 == w1 || w1 == w2 || w2 == w0 {
                        continue;
                    }
                    out_triangles.push(canonical_ccw_triangle([w0, w1, w2]));

                    if parent_bl_count > 0 {
                        let sub_edges = [(w0, w1, p0, p1), (w1, w2, p1, p2), (w2, w0, p2, p0)];
                        for (su, sv, sp, sq) in sub_edges {
                            for &(bl_a, bl_b) in &parent_bl_segs[..parent_bl_count] {
                                if point_on_segment_tol(sp, bl_a, bl_b, 1e-7)
                                    && point_on_segment_tol(sq, bl_a, bl_b, 1e-7)
                                {
                                    out_breaklines.insert(canonical_edge(su, sv));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if out_triangles.is_empty() {
        return Err(GeomError::DegenerateMesh(
            "clipping produced zero valid triangles inside boundaries".to_string(),
        ));
    }

    out_triangles.sort_unstable();
    out_triangles.dedup();

    let mut result = TinMesh {
        vertices: out_vertices,
        triangles: out_triangles,
        aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
        breakline_edges: out_breaklines.into_iter().collect(),
    };
    result.retain_present_breaklines();
    result.compact_vertices();
    result.recompute_aabb();
    Ok(result)
}

pub(crate) fn clean_ring(ring: &[Vec2], label: &str) -> Result<Vec<Vec2>, GeomError> {
    if ring.len() < 3 {
        return Err(GeomError::InvalidBoundaryPolygon(format!(
            "{label} requires at least 3 vertices, got {}",
            ring.len()
        )));
    }
    let mut cleaned: Vec<Vec2> = Vec::with_capacity(ring.len());
    for &p in ring {
        if !p.is_finite() {
            return Err(GeomError::NonFiniteCoordinate(p.x, p.y, 0.0));
        }
        if let Some(&prev) = cleaned.last() {
            if prev.distance_sq(p) <= 1e-24 {
                continue;
            }
        }
        cleaned.push(p);
    }
    if cleaned.len() >= 2 && cleaned[0].distance_sq(cleaned[cleaned.len() - 1]) <= 1e-24 {
        cleaned.pop();
    }
    if cleaned.len() < 3 {
        return Err(GeomError::InvalidBoundaryPolygon(format!(
            "{label} has fewer than 3 unique vertices after deduplication"
        )));
    }
    Ok(cleaned)
}

pub(crate) fn compute_ring_frame(ring: &[Vec2]) -> Result<LocalFrame, GeomError> {
    let n = ring.len() as f64;
    let mut sx = 0.0;
    let mut sy = 0.0;
    for &p in ring {
        sx += p.x;
        sy += p.y;
    }
    Ok(LocalFrame::new(Vec3::new(sx / n, sy / n, 0.0)))
}

pub(crate) fn signed_ring_area_local(ring: &[Vec2], frame: LocalFrame) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = frame.to_local_2d(ring[i]);
        let b = frame.to_local_2d(ring[(i + 1) % n]);
        sum += a.cross(b);
    }
    0.5 * sum
}

pub(crate) fn triangulate_boundary_local(
    exterior: &[Vec2],
    holes: &[Vec<Vec2>],
    frame: LocalFrame,
) -> Result<Vec<[Vec2; 3]>, GeomError> {
    let mut pts_3d: Vec<Vec3> = Vec::new();
    let mut edges: Vec<[u32; 2]> = Vec::new();
    let mut dedup: BTreeMap<(u64, u64), u32> = BTreeMap::new();

    let mut add_ring = |ring: &[Vec2]| {
        let mut ring_ids: Vec<u32> = Vec::with_capacity(ring.len());
        for &p in ring {
            let lp = frame.to_local_2d(p);
            let key = (lp.x.to_bits(), lp.y.to_bits());
            let id = if let Some(&existing) = dedup.get(&key) {
                existing
            } else {
                let new_id = pts_3d.len() as u32;
                pts_3d.push(Vec3::new(lp.x, lp.y, 0.0));
                dedup.insert(key, new_id);
                new_id
            };
            ring_ids.push(id);
        }
        let m = ring_ids.len();
        for i in 0..m {
            let u = ring_ids[i];
            let v = ring_ids[(i + 1) % m];
            if u != v {
                edges.push(canonical_edge(u, v));
            }
        }
    };

    add_ring(exterior);
    for h in holes {
        add_ring(h);
    }

    let cdt = build_cdt(&pts_3d, &edges, 1e-14)?;

    let ext_local: Vec<Vec2> = exterior.iter().map(|&p| frame.to_local_2d(p)).collect();
    let holes_local: Vec<Vec<Vec2>> = holes
        .iter()
        .map(|h| h.iter().map(|&p| frame.to_local_2d(p)).collect())
        .collect();

    let mut result = Vec::with_capacity(cdt.triangles.len());
    for &[i0, i1, i2] in &cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            cdt.vertex_vec3(i0),
            cdt.vertex_vec3(i1),
            cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        let a2 = a.xy();
        let b2 = b.xy();
        let c2 = c.xy();
        let centroid = Vec2::new((a2.x + b2.x + c2.x) / 3.0, (a2.y + b2.y + c2.y) / 3.0);
        if point_in_ring_raycast(centroid, &ext_local)
            && !holes_local
                .iter()
                .any(|h| point_in_ring_raycast(centroid, h))
        {
            result.push([a2, b2, c2]);
        }
    }
    Ok(result)
}

/// Standard ray-casting even-odd point-in-ring test in local 2D coordinates.
fn point_in_ring_raycast(pt: Vec2, ring: &[Vec2]) -> bool {
    let n = ring.len();
    let mut inside = false;
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let pi = ring[i];
        let pj = ring[j];
        let cond = (pi.y > pt.y) != (pj.y > pt.y);
        if cond {
            let x_int = pi.x + (pt.y - pi.y) * (pj.x - pi.x) / (pj.y - pi.y);
            if pt.x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn is_strictly_inside_polygon(pt: Vec2, ext: &[Vec2], holes: &[Vec<Vec2>]) -> bool {
    point_in_ring_raycast(pt, ext) && !holes.iter().any(|h| point_in_ring_raycast(pt, h))
}

fn push_ring_edges(ring: &[Vec2], out: &mut Vec<(Vec2, Vec2, Aabb2)>) {
    let n = ring.len();
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        out.push((a, b, Aabb2::from_two_points(a, b)));
    }
}

fn triangle_aabb2(a: Vec2, b: Vec2, c: Vec2) -> Aabb2 {
    let mut bb = Aabb2::from_two_points(a, b);
    bb.expand_point(c);
    bb
}

fn triangle_touches_boundary(
    a: Vec2,
    b: Vec2,
    c: Vec2,
    tri_bb: Aabb2,
    edges: &[(Vec2, Vec2, Aabb2)],
    pts: &[Vec2],
) -> bool {
    let tri_edges = [(a, b), (b, c), (c, a)];
    for &(ea, eb, ebb) in edges {
        if !tri_bb.intersects(ebb) {
            continue;
        }
        for &(ta, tb) in &tri_edges {
            if segment_intersects_strict_raw(ta, tb, ea, eb)
                || point_on_segment_tol(ta, ea, eb, 1e-9)
                || point_on_segment_tol(tb, ea, eb, 1e-9)
                || point_on_segment_tol(ea, ta, tb, 1e-9)
                || point_on_segment_tol(eb, ta, tb, 1e-9)
            {
                return true;
            }
        }
    }
    let zero_frame = LocalFrame::new(Vec3::ZERO);
    for &p in pts {
        if tri_bb.contains_point(p) && point_in_triangle_2d(p, a, b, c, zero_frame) {
            return true;
        }
    }
    false
}

/// Stack-allocated 2D Sutherland-Hodgman convex clipping of `subject` triangle against CCW `clip` triangle.
/// Writes up to 6 vertices into `out` and returns the vertex count.
fn clip_triangle_against_ccw_triangle(
    subject: [Vec2; 3],
    clip: [Vec2; 3],
    out: &mut [Vec2; 12],
) -> usize {
    let mut buf_a = [Vec2::ZERO; 12];
    let mut buf_b = [Vec2::ZERO; 12];
    buf_a[0] = subject[0];
    buf_a[1] = subject[1];
    buf_a[2] = subject[2];
    let mut len = 3usize;

    let clip_edges = [(clip[0], clip[1]), (clip[1], clip[2]), (clip[2], clip[0])];

    for (edge_a, edge_b) in clip_edges {
        if len == 0 {
            return 0;
        }
        let mut next_len = 0usize;
        let mut prev = buf_a[len - 1];
        let mut prev_in = orient2d_raw(edge_a, edge_b, prev) >= 0.0;

        for &curr in &buf_a[..len] {
            let curr_in = orient2d_raw(edge_a, edge_b, curr) >= 0.0;
            if curr_in {
                if !prev_in {
                    if let Some(inter) = line_segment_intersect(prev, curr, edge_a, edge_b) {
                        if next_len < 12 {
                            buf_b[next_len] = inter;
                            next_len += 1;
                        }
                    }
                }
                if next_len < 12 {
                    buf_b[next_len] = curr;
                    next_len += 1;
                }
            } else if prev_in {
                if let Some(inter) = line_segment_intersect(prev, curr, edge_a, edge_b) {
                    if next_len < 12 {
                        buf_b[next_len] = inter;
                        next_len += 1;
                    }
                }
            }
            prev = curr;
            prev_in = curr_in;
        }

        buf_a[..next_len].copy_from_slice(&buf_b[..next_len]);
        len = next_len;
    }

    // Deduplicate consecutive coincident vertices.
    let mut final_len = 0usize;
    for &p in &buf_a[..len] {
        if final_len > 0 && out[final_len - 1].distance_sq(p) <= 1e-24 {
            continue;
        }
        out[final_len] = p;
        final_len += 1;
    }
    if final_len >= 2 && out[0].distance_sq(out[final_len - 1]) <= 1e-24 {
        final_len -= 1;
    }
    final_len
}

#[inline]
fn line_segment_intersect(p0: Vec2, p1: Vec2, e0: Vec2, e1: Vec2) -> Option<Vec2> {
    let r = p1 - p0;
    let s = e1 - e0;
    let denom = r.cross(s);
    if !denom.is_finite() || denom.abs() <= 1e-24 {
        return None;
    }
    let t = (e0 - p0).cross(s) / denom;
    let t_clamped = t.clamp(0.0, 1.0);
    Some(Vec2::new(p0.x + t_clamped * r.x, p0.y + t_clamped * r.y))
}

#[inline]
fn point_on_segment_tol(p: Vec2, a: Vec2, b: Vec2, tol: f64) -> bool {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-24 {
        return p.distance_sq(a) <= tol * tol;
    }
    let ap = p - a;
    let t = ap.dot(ab) / len_sq;
    if t < -tol || t > 1.0 + tol {
        return false;
    }
    let proj = Vec2::new(
        a.x + t.clamp(0.0, 1.0) * ab.x,
        a.y + t.clamp(0.0, 1.0) * ab.y,
    );
    p.distance_sq(proj) <= tol * tol
}

fn weld_vertex(
    p: Vec3,
    frame: LocalFrame,
    vertices: &mut Vec<[f64; 3]>,
    local_pts: &mut Vec<Vec3>,
    buckets: &mut BTreeMap<(i64, i64, i64), Vec<u32>>,
) -> u32 {
    let lp = frame.to_local(p);
    let cell = WELD_TOL;
    let tol_sq = WELD_TOL * WELD_TOL;
    let cx = (lp.x / cell).floor() as i64;
    let cy = (lp.y / cell).floor() as i64;
    let cz = (lp.z / cell).floor() as i64;

    let mut best: Option<(u32, f64)> = None;
    for dx in -1..=1 {
        for dy in -1..=1 {
            for dz in -1..=1 {
                if let Some(bucket) = buckets.get(&(cx + dx, cy + dy, cz + dz)) {
                    for &cand in bucket {
                        if let Some(&cl) = local_pts.get(cand as usize) {
                            let d2 = (lp - cl).length_sq();
                            if d2 <= tol_sq {
                                let replace = match best {
                                    None => true,
                                    Some((b_id, b_d2)) => d2 < b_d2 || (d2 == b_d2 && cand < b_id),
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
        return id;
    }
    let id = vertices.len() as u32;
    vertices.push(p.to_array());
    local_pts.push(lp);
    buckets.entry((cx, cy, cz)).or_default().push(id);
    id
}
