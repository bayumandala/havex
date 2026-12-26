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
    if boundaries.is_empty() {
        return Err(GeomError::InvalidBoundaryPolygon(
            "at least one boundary polygon is required".to_string(),
        ));
    }
    clip_tin_to_inclusive_exclusive(mesh, bvh, boundaries, &[], min_triangle_area)
}

/// Clip a `TinMesh` exactly against optional `inclusive` and `exclusive` 2D `BoundaryPolygon`s.
///
/// Semantics:
/// - Both non-empty: keeps `Union(inclusive) \ Union(exclusive)` (`exclusive` always overrides
///   `inclusive`, independent of polygon order).
/// - `inclusive` empty and `exclusive` non-empty: keeps the full `mesh` minus `Union(exclusive)`.
/// - `exclusive` empty and `inclusive` non-empty: equivalent to [`clip_tin_to_boundaries`].
pub fn clip_tin_to_inclusive_exclusive(
    mesh: &TinMesh,
    bvh: &FlatBvh,
    inclusive: &[BoundaryPolygon],
    exclusive: &[BoundaryPolygon],
    min_triangle_area: f64,
) -> Result<TinMesh, GeomError> {
    if !min_triangle_area.is_finite() || min_triangle_area < 0.0 {
        return Err(GeomError::InvalidTolerance(min_triangle_area));
    }
    if mesh.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    if inclusive.is_empty() && exclusive.is_empty() {
        return Err(GeomError::InvalidBoundaryPolygon(
            "at least one boundary polygon is required".to_string(),
        ));
    }

    let synthetic_outer;
    let effective_inclusive: &[BoundaryPolygon] = if inclusive.is_empty() {
        let mesh_xy = mesh.aabb.xy();
        let pad =
            ((mesh_xy.max.x - mesh_xy.min.x).max(mesh_xy.max.y - mesh_xy.min.y) * 0.05).max(1.0);
        synthetic_outer = [BoundaryPolygon {
            exterior: vec![
                Vec2::new(mesh_xy.min.x - pad, mesh_xy.min.y - pad),
                Vec2::new(mesh_xy.max.x + pad, mesh_xy.min.y - pad),
                Vec2::new(mesh_xy.max.x + pad, mesh_xy.max.y + pad),
                Vec2::new(mesh_xy.min.x - pad, mesh_xy.max.y + pad),
            ],
            holes: Vec::new(),
        }];
        &synthetic_outer
    } else {
        inclusive
    };

    let (union, inclusive_count) = if exclusive.is_empty() {
        let u = triangulate_boundaries_union_local(effective_inclusive)?;
        let count = u.polygons_local.len();
        (u, count)
    } else {
        triangulate_inclusive_exclusive_local(effective_inclusive, exclusive)?
    };
    if !union.union_aabb.intersects(mesh.aabb.xy()) {
        return Err(GeomError::DegenerateMesh(
            "clipping produced zero valid triangles inside boundaries".to_string(),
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

    let frame = union.frame;
    let boundary_tris_local = union.triangles_local;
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

    let mut all_boundary_edges_local: Vec<(Vec2, Vec2, Aabb2)> = Vec::new();
    for (ext_local, holes_local, _) in &union.polygons_local {
        push_ring_edges(ext_local, &mut all_boundary_edges_local);
        for h in holes_local {
            push_ring_edges(h, &mut all_boundary_edges_local);
        }
    }
    let boundary_edge_aabbs: Vec<Aabb3> = all_boundary_edges_local
        .iter()
        .map(|(_, _, bb)| {
            Aabb3::new(
                Vec3::new(bb.min.x, bb.min.y, 0.0),
                Vec3::new(bb.max.x, bb.max.y, 0.0),
            )
        })
        .collect();
    let boundary_edge_bvh = FlatBvh::build_from_aabbs(&boundary_edge_aabbs);
    let mut edge_cands: Vec<u32> = Vec::with_capacity(32);

    // Filter candidate TIN triangles overlapping the union boundary AABB via BVH.
    bvh.query_aabb_2d(union.union_aabb, &mut cand_tris);
    if cand_tris.is_empty() {
        return Err(GeomError::DegenerateMesh(
            "clipping produced zero valid triangles inside boundaries".to_string(),
        ));
    }
    cand_tris.sort_unstable();
    cand_tris.dedup();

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

        let (inc_polys, exc_polys) = union.polygons_local.split_at(inclusive_count);
        let pt_strictly_in_domain = |pt: Vec2| -> bool {
            let in_inc = inc_polys.iter().any(|(ext_l, holes_l, bb_l)| {
                bb_l.contains_point(pt) && is_strictly_inside_polygon(pt, ext_l, holes_l)
            });
            if !in_inc {
                return false;
            }
            !exc_polys.iter().any(|(ext_l, holes_l, bb_l)| {
                bb_l.contains_point(pt)
                    && point_in_ring_raycast(pt, ext_l)
                    && !holes_l.iter().any(|h| point_in_ring_raycast(pt, h))
            })
        };
        let strictly_inside = !triangle_touches_boundary_indexed(
            la,
            lb,
            lc,
            tri_local_bb,
            &all_boundary_edges_local,
            &boundary_edge_bvh,
            &mut edge_cands,
        ) && pt_strictly_in_domain(la)
            && pt_strictly_in_domain(lb)
            && pt_strictly_in_domain(lc);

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
            let poly_len = clip_triangle_against_ccw_triangle([la, lb, lc], clip_tri, &mut poly);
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

/// Non-overlapping 2D geometric union triangulation of one or more boundary polygons.
pub(crate) struct UnionBoundaryTriangulation {
    pub(crate) frame: LocalFrame,
    pub(crate) triangles_local: Vec<[Vec2; 3]>,
    pub(crate) union_aabb: Aabb2,
    pub(crate) total_area_m2: f64,
    pub(crate) polygons_local: Vec<(Vec<Vec2>, Vec<Vec<Vec2>>, Aabb2)>,
}

/// Single triangle in the planar arrangement of overlapping boundary polygons,
/// tagged with the sorted 0-based indices of all polygons containing its interior (`len >= 2`).
pub(crate) struct OverlapArrangementTriangle {
    pub(crate) world_tri: [Vec2; 3],
    pub(crate) area_m2: f64,
    pub(crate) members: Vec<usize>,
}

/// Planar arrangement triangulation restricted to regions covered by 2 or more boundary polygons.
pub(crate) struct OverlapArrangement {
    pub(crate) triangles: Vec<OverlapArrangementTriangle>,
    pub(crate) aabb: Option<Aabb2>,
}

struct CleanedBoundary {
    exterior: Vec<Vec2>,
    holes: Vec<Vec<Vec2>>,
    aabb: Aabb2,
}

struct BoundaryArrangementCdt {
    frame: LocalFrame,
    cdt: TinMesh,
    union_aabb: Aabb2,
    polygons_local: Vec<(Vec<Vec2>, Vec<Vec<Vec2>>, Aabb2)>,
}

fn clean_boundary_polygon(boundary: &BoundaryPolygon) -> Result<CleanedBoundary, GeomError> {
    let mut exterior = clean_ring(&boundary.exterior, "exterior")?;
    let local_frame = compute_ring_frame(&exterior)?;
    let ext_area = signed_ring_area_local(&exterior, local_frame);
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
        let h_area = signed_ring_area_local(&cleaned, local_frame);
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

    let aabb = Aabb2::from_points(&exterior).ok_or_else(|| {
        GeomError::InvalidBoundaryPolygon("could not compute exterior AABB".to_string())
    })?;

    Ok(CleanedBoundary {
        exterior,
        holes,
        aabb,
    })
}

/// Validate a single `BoundaryPolygon` using the same finite-coordinate, deduplication,
/// and non-zero-area checks as union triangulation.
pub(crate) fn validate_boundary_polygon(boundary: &BoundaryPolygon) -> Result<(), GeomError> {
    clean_boundary_polygon(boundary).map(|_| ())
}

fn build_boundary_arrangement_cdt(
    boundaries: &[&BoundaryPolygon],
) -> Result<BoundaryArrangementCdt, GeomError> {
    if boundaries.is_empty() {
        return Err(GeomError::InvalidBoundaryPolygon(
            "at least one boundary polygon is required".to_string(),
        ));
    }

    let mut cleaned_world: Vec<(Vec<Vec2>, Vec<Vec<Vec2>>)> = Vec::with_capacity(boundaries.len());
    let mut union_aabb: Option<Aabb2> = None;
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut pt_count = 0usize;

    for boundary in boundaries {
        let cleaned = clean_boundary_polygon(boundary)?;
        union_aabb = Some(match union_aabb {
            None => cleaned.aabb,
            Some(mut u) => {
                u.expand_aabb(cleaned.aabb);
                u
            }
        });

        for &p in &cleaned.exterior {
            sx += p.x;
            sy += p.y;
            pt_count += 1;
        }
        cleaned_world.push((cleaned.exterior, cleaned.holes));
    }

    let union_aabb = union_aabb.ok_or_else(|| {
        GeomError::InvalidBoundaryPolygon("could not compute boundary union AABB".to_string())
    })?;
    let frame = if pt_count > 0 {
        LocalFrame::new(Vec3::new(
            sx / (pt_count as f64),
            sy / (pt_count as f64),
            0.0,
        ))
    } else {
        LocalFrame::new(Vec3::ZERO)
    };

    let mut pts_3d: Vec<Vec3> = Vec::new();
    let mut edges: Vec<[u32; 2]> = Vec::new();
    let inv_tol = 1.0 / WELD_TOL;
    let tol_sq = WELD_TOL * WELD_TOL;
    let mut pt_buckets: BTreeMap<(i64, i64), Vec<u32>> = BTreeMap::new();

    let mut weld_pt = |lp: Vec2| -> u32 {
        let bx = (lp.x * inv_tol).floor() as i64;
        let by = (lp.y * inv_tol).floor() as i64;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(cands) = pt_buckets.get(&(bx + dx, by + dy)) {
                    for &cid in cands {
                        if pts_3d[cid as usize].xy().distance_sq(lp) <= tol_sq {
                            return cid;
                        }
                    }
                }
            }
        }
        let id = pts_3d.len() as u32;
        pts_3d.push(Vec3::new(lp.x, lp.y, 0.0));
        pt_buckets.entry((bx, by)).or_default().push(id);
        id
    };

    let mut polygons_local: Vec<(Vec<Vec2>, Vec<Vec<Vec2>>, Aabb2)> =
        Vec::with_capacity(cleaned_world.len());

    for (ext, holes) in &cleaned_world {
        let ext_local: Vec<Vec2> = ext.iter().map(|&p| frame.to_local_2d(p)).collect();
        let holes_local: Vec<Vec<Vec2>> = holes
            .iter()
            .map(|h| h.iter().map(|&p| frame.to_local_2d(p)).collect())
            .collect();
        let bb_local = Aabb2::from_points(&ext_local).ok_or_else(|| {
            GeomError::InvalidBoundaryPolygon("could not compute local exterior AABB".to_string())
        })?;

        let mut add_ring_local = |ring: &[Vec2]| {
            let ring_ids: Vec<u32> = ring.iter().map(|&lp| weld_pt(lp)).collect();
            let m = ring_ids.len();
            for i in 0..m {
                let u = ring_ids[i];
                let v = ring_ids[(i + 1) % m];
                if u != v {
                    edges.push(canonical_edge(u, v));
                }
            }
        };

        add_ring_local(&ext_local);
        for h in &holes_local {
            add_ring_local(h);
        }
        polygons_local.push((ext_local, holes_local, bb_local));
    }

    let planar_edges = split_crossing_edges_local(&mut pts_3d, &edges);
    let cdt = build_cdt(&pts_3d, &planar_edges, 1e-14)?;

    Ok(BoundaryArrangementCdt {
        frame,
        cdt,
        union_aabb,
        polygons_local,
    })
}

/// Triangulate the exact 2D boolean difference `Union(inclusive) \ Union(exclusive)` into
/// pairwise-disjoint CCW triangles in a shared `LocalFrame`.
fn triangulate_inclusive_exclusive_local(
    inclusive: &[BoundaryPolygon],
    exclusive: &[BoundaryPolygon],
) -> Result<(UnionBoundaryTriangulation, usize), GeomError> {
    let mut refs: Vec<&BoundaryPolygon> = Vec::with_capacity(inclusive.len() + exclusive.len());
    refs.extend(inclusive.iter());
    refs.extend(exclusive.iter());
    let inc_count = inclusive.len();

    let arr = build_boundary_arrangement_cdt(&refs)?;
    let (inc_polys, exc_polys) = arr.polygons_local.split_at(inc_count);

    let mut triangles_local = Vec::with_capacity(arr.cdt.triangles.len());
    let mut area_sum = 0.0;
    let mut area_comp = 0.0;
    for &[i0, i1, i2] in &arr.cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            arr.cdt.vertex_vec3(i0),
            arr.cdt.vertex_vec3(i1),
            arr.cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        let a2 = a.xy();
        let b2 = b.xy();
        let c2 = c.xy();
        let centroid = Vec2::new((a2.x + b2.x + c2.x) / 3.0, (a2.y + b2.y + c2.y) / 3.0);
        let in_inc = inc_polys.iter().any(|(ext_l, holes_l, bb_l)| {
            bb_l.contains_point(centroid)
                && point_in_ring_raycast(centroid, ext_l)
                && !holes_l.iter().any(|h| point_in_ring_raycast(centroid, h))
        });
        if !in_inc {
            continue;
        }
        let in_exc = exc_polys.iter().any(|(ext_l, holes_l, bb_l)| {
            bb_l.contains_point(centroid)
                && point_in_ring_raycast(centroid, ext_l)
                && !holes_l.iter().any(|h| point_in_ring_raycast(centroid, h))
        });
        if !in_exc {
            let tri_area = 0.5 * orient2d_raw(a2, b2, c2).abs();
            let t = area_sum + tri_area;
            if area_sum.abs() >= tri_area.abs() {
                area_comp += (area_sum - t) + tri_area;
            } else {
                area_comp += (tri_area - t) + area_sum;
            }
            area_sum = t;
            triangles_local.push([a2, b2, c2]);
        }
    }

    if triangles_local.is_empty() {
        return Err(GeomError::DegenerateMesh(
            "clipping produced zero valid triangles after excluding polygons".to_string(),
        ));
    }

    Ok((
        UnionBoundaryTriangulation {
            frame: arr.frame,
            triangles_local,
            union_aabb: arr.union_aabb,
            total_area_m2: area_sum + area_comp,
            polygons_local: arr.polygons_local,
        },
        inc_count,
    ))
}

/// Triangulate the exact 2D geometric union of one or more `BoundaryPolygon`s into pairwise-disjoint
/// CCW triangles in a shared `LocalFrame`.
///
/// Prevents double-counting when a boundary layer contains overlapping, nested, or duplicate polygons.
pub(crate) fn triangulate_boundaries_union_local(
    boundaries: &[BoundaryPolygon],
) -> Result<UnionBoundaryTriangulation, GeomError> {
    let refs: Vec<&BoundaryPolygon> = boundaries.iter().collect();
    let arr = build_boundary_arrangement_cdt(&refs)?;

    let mut triangles_local = Vec::with_capacity(arr.cdt.triangles.len());
    let mut area_sum = 0.0;
    let mut area_comp = 0.0;
    for &[i0, i1, i2] in &arr.cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            arr.cdt.vertex_vec3(i0),
            arr.cdt.vertex_vec3(i1),
            arr.cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        let a2 = a.xy();
        let b2 = b.xy();
        let c2 = c.xy();
        let centroid = Vec2::new((a2.x + b2.x + c2.x) / 3.0, (a2.y + b2.y + c2.y) / 3.0);
        let inside_union = arr.polygons_local.iter().any(|(ext_l, holes_l, bb_l)| {
            bb_l.contains_point(centroid)
                && point_in_ring_raycast(centroid, ext_l)
                && !holes_l.iter().any(|h| point_in_ring_raycast(centroid, h))
        });
        if inside_union {
            let tri_area = 0.5 * orient2d_raw(a2, b2, c2).abs();
            // Neumaier compensated summation for exact union area.
            let t = area_sum + tri_area;
            if area_sum.abs() >= tri_area.abs() {
                area_comp += (area_sum - t) + tri_area;
            } else {
                area_comp += (tri_area - t) + area_sum;
            }
            area_sum = t;
            triangles_local.push([a2, b2, c2]);
        }
    }

    if triangles_local.is_empty() {
        return Err(GeomError::InvalidBoundaryPolygon(
            "boundary polygon produced zero interior triangles".to_string(),
        ));
    }

    Ok(UnionBoundaryTriangulation {
        frame: arr.frame,
        triangles_local,
        union_aabb: arr.union_aabb,
        total_area_m2: area_sum + area_comp,
        polygons_local: arr.polygons_local,
    })
}

/// Triangulate the exact 2D overlap regions (`multiplicity >= 2`) of two or more `BoundaryPolygon`s
/// in a shared `LocalFrame`.
///
/// Each returned triangle is strictly interior to every polygon listed in `members` (sorted ascending)
/// and strictly exterior to all other polygons, enabling exact pairwise intersection (`A ∩ B`) and
/// exact `Sum(per-polygon) - Union` weighting (`weight = members.len() - 1`) without double-counting.
pub(crate) fn triangulate_boundaries_overlaps_local(
    boundaries: &[&BoundaryPolygon],
) -> Result<OverlapArrangement, GeomError> {
    if boundaries.len() < 2 {
        for boundary in boundaries {
            validate_boundary_polygon(boundary)?;
        }
        return Ok(OverlapArrangement {
            triangles: Vec::new(),
            aabb: None,
        });
    }

    let arr = build_boundary_arrangement_cdt(boundaries)?;
    let mut triangles = Vec::new();
    let mut overlap_aabb: Option<Aabb2> = None;

    for &[i0, i1, i2] in &arr.cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            arr.cdt.vertex_vec3(i0),
            arr.cdt.vertex_vec3(i1),
            arr.cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        let a2 = a.xy();
        let b2 = b.xy();
        let c2 = c.xy();
        let tri_area = 0.5 * orient2d_raw(a2, b2, c2).abs();
        if tri_area <= 1e-14 {
            continue;
        }
        let centroid = Vec2::new((a2.x + b2.x + c2.x) / 3.0, (a2.y + b2.y + c2.y) / 3.0);

        let mut members = Vec::new();
        for (poly_idx, (ext_l, holes_l, bb_l)) in arr.polygons_local.iter().enumerate() {
            if bb_l.contains_point(centroid)
                && point_in_ring_raycast(centroid, ext_l)
                && !holes_l.iter().any(|h| point_in_ring_raycast(centroid, h))
            {
                members.push(poly_idx);
            }
        }

        if members.len() >= 2 {
            let wa = arr.frame.to_world_2d(a2);
            let wb = arr.frame.to_world_2d(b2);
            let wc = arr.frame.to_world_2d(c2);
            let tri_bb = triangle_aabb2(wa, wb, wc);
            overlap_aabb = Some(match overlap_aabb {
                None => tri_bb,
                Some(mut bb) => {
                    bb.expand_aabb(tri_bb);
                    bb
                }
            });
            triangles.push(OverlapArrangementTriangle {
                world_tri: [wa, wb, wc],
                area_m2: tri_area,
                members,
            });
        }
    }

    Ok(OverlapArrangement {
        triangles,
        aabb: overlap_aabb,
    })
}

/// Deterministically split any strictly crossing 2D boundary constraint edges in local `f64`
/// coordinates using an $O(N \log N)$ `FlatBvh` broadphase before calling `build_cdt`.
///
/// This prevents `ConstraintRecoveryFailed` on real-world digitized CAD/mining boundary polygons
/// containing self-intersecting corners (e.g. tiny bowties or crossing ring segments).
fn split_crossing_edges_local(pts: &mut Vec<Vec3>, raw_edges: &[[u32; 2]]) -> Vec<[u32; 2]> {
    let mut edges: Vec<[u32; 2]> = raw_edges
        .iter()
        .copied()
        .filter(|&[u, v]| u != v)
        .map(|[u, v]| canonical_edge(u, v))
        .collect();
    edges.sort_unstable();
    edges.dedup();

    if edges.len() < 2 {
        return edges;
    }

    let inv_tol = 1.0 / WELD_TOL;
    let mut pt_buckets: BTreeMap<(i64, i64), Vec<u32>> = BTreeMap::new();
    for (idx, p) in pts.iter().enumerate() {
        let bx = (p.x * inv_tol).floor() as i64;
        let by = (p.y * inv_tol).floor() as i64;
        pt_buckets.entry((bx, by)).or_default().push(idx as u32);
    }

    let weld_local_pt =
        |p: Vec2, pts: &mut Vec<Vec3>, buckets: &mut BTreeMap<(i64, i64), Vec<u32>>| -> u32 {
            let bx = (p.x * inv_tol).floor() as i64;
            let by = (p.y * inv_tol).floor() as i64;
            let tol_sq = WELD_TOL * WELD_TOL;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if let Some(cands) = buckets.get(&(bx + dx, by + dy)) {
                        for &cid in cands {
                            let cp = pts[cid as usize].xy();
                            if cp.distance_sq(p) <= tol_sq {
                                return cid;
                            }
                        }
                    }
                }
            }
            let new_id = pts.len() as u32;
            pts.push(Vec3::new(p.x, p.y, 0.0));
            buckets.entry((bx, by)).or_default().push(new_id);
            new_id
        };

    // Up to 4 planarization passes (normal non-crossing polygons finish on pass 0).
    for _pass in 0..4 {
        let edge_aabbs: Vec<Aabb3> = edges
            .iter()
            .map(|&[u, v]| {
                let a = pts[u as usize];
                let b = pts[v as usize];
                Aabb3::new(
                    Vec3::new(a.x.min(b.x), a.y.min(b.y), 0.0),
                    Vec3::new(a.x.max(b.x), a.y.max(b.y), 0.0),
                )
            })
            .collect();
        let edge_bvh = FlatBvh::build_from_aabbs(&edge_aabbs);

        let mut splits: Vec<Vec<(f64, u32)>> = vec![Vec::new(); edges.len()];
        let mut cands: Vec<u32> = Vec::new();
        let mut found_any = false;

        for i in 0..edges.len() {
            let [u1, v1] = edges[i];
            let a = pts[u1 as usize].xy();
            let b = pts[v1 as usize].xy();
            let bb = Aabb2::from_two_points(a, b);

            cands.clear();
            edge_bvh.query_aabb_2d(bb, &mut cands);
            cands.sort_unstable();
            cands.dedup();

            for &j_u32 in &cands {
                let j = j_u32 as usize;
                if j <= i {
                    continue;
                }
                let [u2, v2] = edges[j];
                if u1 == u2 || u1 == v2 || v1 == u2 || v1 == v2 {
                    continue;
                }
                let c = pts[u2 as usize].xy();
                let d = pts[v2 as usize].xy();

                if !segment_intersects_strict_raw(a, b, c, d) {
                    continue;
                }
                if let Some((t1, t2, p_int)) = segment_intersection_params_2d(a, b, c, d) {
                    let vid = weld_local_pt(p_int, pts, &mut pt_buckets);
                    splits[i].push((t1, vid));
                    splits[j].push((t2, vid));
                    found_any = true;
                }
            }
        }

        if !found_any {
            break;
        }

        let mut next_edges: Vec<[u32; 2]> = Vec::with_capacity(edges.len() * 2);
        for (i, &[u, v]) in edges.iter().enumerate() {
            if splits[i].is_empty() {
                next_edges.push(canonical_edge(u, v));
                continue;
            }
            splits[i].sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut prev = u;
            for &(_, mid) in &splits[i] {
                if mid != prev && mid != v {
                    next_edges.push(canonical_edge(prev, mid));
                    prev = mid;
                }
            }
            if prev != v {
                next_edges.push(canonical_edge(prev, v));
            }
        }

        next_edges.sort_unstable();
        next_edges.dedup();
        edges = next_edges;
    }

    edges
}

/// Compute exact 2D line-segment intersection parameters `(t1, t2)` and intersection point
/// for two strictly crossing segments `(a, b)` and `(c, d)`.
fn segment_intersection_params_2d(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Option<(f64, f64, Vec2)> {
    let r = b - a;
    let s = d - c;
    let denom = r.cross(s);
    if !denom.is_finite() || denom.abs() <= 1e-18 {
        return None;
    }
    let ca = c - a;
    let t1 = (ca.cross(s) / denom).clamp(0.0, 1.0);
    let t2 = (ca.cross(r) / denom).clamp(0.0, 1.0);
    let p = a + r.scale(t1);
    if !p.is_finite() {
        return None;
    }
    Some((t1, t2, p))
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

fn triangle_touches_boundary_indexed(
    a: Vec2,
    b: Vec2,
    c: Vec2,
    tri_bb: Aabb2,
    edges: &[(Vec2, Vec2, Aabb2)],
    edge_bvh: &FlatBvh,
    edge_cands: &mut Vec<u32>,
) -> bool {
    edge_cands.clear();
    edge_bvh.query_aabb_2d(tri_bb, edge_cands);
    if edge_cands.is_empty() {
        return false;
    }
    let tri_edges = [(a, b), (b, c), (c, a)];
    let zero_frame = LocalFrame::new(Vec3::ZERO);
    for &ei in edge_cands.iter() {
        let Some(&(ea, eb, ebb)) = edges.get(ei as usize) else {
            continue;
        };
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
        if (tri_bb.contains_point(ea) && point_in_triangle_2d(ea, a, b, c, zero_frame))
            || (tri_bb.contains_point(eb) && point_in_triangle_2d(eb, a, b, c, zero_frame))
        {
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod inclusive_exclusive_tests {
    use super::*;
    use crate::raycast::pick_vertical;

    const UTM_E: f64 = 520_000.0;
    const UTM_N: f64 = 9_850_000.0;

    fn rect_poly(x0: f64, y0: f64, x1: f64, y1: f64) -> BoundaryPolygon {
        BoundaryPolygon {
            exterior: vec![
                Vec2::new(x0, y0),
                Vec2::new(x1, y0),
                Vec2::new(x1, y1),
                Vec2::new(x0, y1),
            ],
            holes: Vec::new(),
        }
    }

    fn sloped_grid_tin_utm() -> TinMesh {
        let mut pts = Vec::new();
        for iy in 0..=4 {
            for ix in 0..=4 {
                let x = UTM_E + ix as f64 * 25.0;
                let y = UTM_N + iy as f64 * 25.0;
                let z = 100.0 + 0.1 * (x - UTM_E) + 0.05 * (y - UTM_N);
                pts.push(Vec3::new(x, y, z));
            }
        }
        build_cdt(&pts, &[], 1e-10).unwrap()
    }

    #[test]
    fn clip_inclusive_minus_exclusive_hole_utm() {
        let tin = sloped_grid_tin_utm();
        let bvh = FlatBvh::build(&tin);
        let inc = [rect_poly(
            UTM_E + 10.0,
            UTM_N + 10.0,
            UTM_E + 90.0,
            UTM_N + 90.0,
        )];
        let exc = [rect_poly(
            UTM_E + 40.0,
            UTM_N + 40.0,
            UTM_E + 60.0,
            UTM_N + 60.0,
        )];

        let clipped = clip_tin_to_inclusive_exclusive(&tin, &bvh, &inc, &exc, 1e-10).unwrap();
        assert!(
            (clipped.area_2d() - 6000.0).abs() < 1e-6,
            "expected 6400 - 400 = 6000 m^2, got {}",
            clipped.area_2d()
        );

        let clipped_bvh = FlatBvh::build(&clipped);
        assert!(
            pick_vertical(&clipped, &clipped_bvh, UTM_E + 50.0, UTM_N + 50.0)
                .unwrap()
                .is_none(),
            "center of exclusive hole must have no surface"
        );
        let hit = pick_vertical(&clipped, &clipped_bvh, UTM_E + 20.0, UTM_N + 20.0)
            .unwrap()
            .expect("point inside inclusive ring outside hole must hit");
        let expected_z = 100.0 + 0.1 * 20.0 + 0.05 * 20.0;
        assert!((hit.point.z - expected_z).abs() < 1e-6);
    }

    #[test]
    fn clip_exclusive_only_punches_hole_in_full_tin_utm() {
        let tin = sloped_grid_tin_utm();
        let bvh = FlatBvh::build(&tin);
        let exc = [rect_poly(
            UTM_E + 40.0,
            UTM_N + 40.0,
            UTM_E + 60.0,
            UTM_N + 60.0,
        )];

        let clipped = clip_tin_to_inclusive_exclusive(&tin, &bvh, &[], &exc, 1e-10).unwrap();
        assert!(
            (clipped.area_2d() - 9600.0).abs() < 1e-6,
            "expected 10000 - 400 = 9600 m^2, got {}",
            clipped.area_2d()
        );

        let clipped_bvh = FlatBvh::build(&clipped);
        assert!(
            pick_vertical(&clipped, &clipped_bvh, UTM_E + 50.0, UTM_N + 50.0)
                .unwrap()
                .is_none(),
            "exclusive-only center must be empty"
        );
        assert!(
            pick_vertical(&clipped, &clipped_bvh, UTM_E + 5.0, UTM_N + 5.0)
                .unwrap()
                .is_some(),
            "outer corner of full TIN must remain intact"
        );
    }

    #[test]
    fn clip_exclusive_partial_overlap_and_total_cover() {
        let tin = sloped_grid_tin_utm();
        let bvh = FlatBvh::build(&tin);
        let inc = [rect_poly(UTM_E, UTM_N, UTM_E + 80.0, UTM_N + 80.0)];
        let exc_notch = [rect_poly(
            UTM_E + 60.0,
            UTM_N + 20.0,
            UTM_E + 100.0,
            UTM_N + 60.0,
        )];

        let clipped = clip_tin_to_inclusive_exclusive(&tin, &bvh, &inc, &exc_notch, 1e-10).unwrap();
        assert!(
            (clipped.area_2d() - 5600.0).abs() < 1e-6,
            "expected 6400 - 800 = 5600 m^2, got {}",
            clipped.area_2d()
        );

        let exc_total = [rect_poly(
            UTM_E - 5.0,
            UTM_N - 5.0,
            UTM_E + 90.0,
            UTM_N + 90.0,
        )];
        let err = clip_tin_to_inclusive_exclusive(&tin, &bvh, &inc, &exc_total, 1e-10);
        assert!(
            matches!(err, Err(GeomError::DegenerateMesh(_))),
            "expected DegenerateMesh when exclusive covers entire inclusive domain, got {err:?}"
        );
    }
}
