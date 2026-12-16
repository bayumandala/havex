use crate::aabb::{Aabb2, Aabb3};
use crate::bvh::FlatBvh;
use crate::clip::{
    clean_ring, compute_ring_frame, signed_ring_area_local, triangulate_boundary_local,
};
use crate::convex_clip::{
    clip_convex_by_convex_local, integrate_linear_prism_volume, polygon_area_2d_local,
    split_convex_by_linear_threshold, PlaneZ, StackPoly2D,
};
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::primitives::BoundaryPolygon;
use crate::tin::TinMesh;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Coplanar elevation-difference threshold (meters): if `|dz| <= 1e-12` at all overlap vertices,
/// the overlap contributes exact `0.0` cut/fill volume and is counted as `coplanar_area_m2`.
pub const COPLANAR_DZ_EPS: f64 = 1e-12;

/// Exact TIN-to-TIN cut/fill analytical volume and area breakdown.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TinVolumeResult {
    pub cut_volume_bcm: f64,
    pub fill_volume_bcm: f64,
    pub net_volume_bcm: f64,
    pub cut_area_m2: f64,
    pub fill_area_m2: f64,
    pub coplanar_area_m2: f64,
    pub covered_area_m2: f64,
    pub boundary_area_m2: Option<f64>,
    pub uncovered_area_m2: f64,
}

/// Neumaier compensated accumulator for deterministic high-precision sequential summation.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NeumaierSum {
    sum: f64,
    comp: f64,
}

impl NeumaierSum {
    #[inline]
    pub(crate) fn add(&mut self, value: f64) {
        let t = self.sum + value;
        if self.sum.abs() >= value.abs() {
            self.comp += (self.sum - t) + value;
        } else {
            self.comp += (value - t) + self.sum;
        }
        self.sum = t;
    }

    #[inline]
    pub(crate) fn total(self) -> f64 {
        self.sum + self.comp
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TriAccum {
    cut_vol: f64,
    fill_vol: f64,
    cut_area: f64,
    fill_area: f64,
    coplanar_area: f64,
}

pub(crate) struct BoundaryMask {
    pub(crate) triangles: Vec<[Vec2; 3]>,
    pub(crate) bvh: FlatBvh,
    pub(crate) aabb: Aabb2,
    pub(crate) total_area_m2: f64,
}

pub(crate) fn build_boundary_mask(
    boundaries: &[BoundaryPolygon],
) -> Result<BoundaryMask, GeomError> {
    if boundaries.is_empty() {
        return Err(GeomError::InvalidBoundaryPolygon(
            "at least one boundary polygon is required".to_string(),
        ));
    }

    let mut world_tris: Vec<[Vec2; 3]> = Vec::new();
    let mut tri_aabbs: Vec<Aabb3> = Vec::new();
    let mut union_aabb: Option<Aabb2> = None;
    let mut total_area = NeumaierSum::default();

    for boundary in boundaries {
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
        let mut holes_area_sum = 0.0;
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
            holes_area_sum += h_area.abs();
            holes.push(cleaned);
        }

        total_area.add((ext_area.abs() - holes_area_sum).max(0.0));

        let b_bb = Aabb2::from_points(&exterior).ok_or_else(|| {
            GeomError::InvalidBoundaryPolygon("could not compute exterior AABB".to_string())
        })?;
        union_aabb = Some(match union_aabb {
            None => b_bb,
            Some(mut u) => {
                u.expand_aabb(b_bb);
                u
            }
        });

        let local_tris = triangulate_boundary_local(&exterior, &holes, frame)?;
        if local_tris.is_empty() {
            return Err(GeomError::InvalidBoundaryPolygon(
                "boundary polygon produced zero interior triangles".to_string(),
            ));
        }

        for [a, b, c] in local_tris {
            let wa = frame.to_world_2d(a);
            let wb = frame.to_world_2d(b);
            let wc = frame.to_world_2d(c);
            let mut bb = Aabb3::new(Vec3::new(wa.x, wa.y, 0.0), Vec3::new(wa.x, wa.y, 0.0));
            bb.expand_point(Vec3::new(wb.x, wb.y, 0.0));
            bb.expand_point(Vec3::new(wc.x, wc.y, 0.0));
            world_tris.push([wa, wb, wc]);
            tri_aabbs.push(bb);
        }
    }

    let aabb = union_aabb.ok_or_else(|| {
        GeomError::InvalidBoundaryPolygon("could not compute boundary union AABB".to_string())
    })?;
    let bvh = FlatBvh::build_from_aabbs(&tri_aabbs);

    Ok(BoundaryMask {
        triangles: world_tris,
        bvh,
        aabb,
        total_area_m2: total_area.total(),
    })
}

#[inline]
pub(crate) fn triangle_aabb2(a: Vec2, b: Vec2, c: Vec2) -> Aabb2 {
    let mut bb = Aabb2::from_two_points(a, b);
    bb.expand_point(c);
    bb
}

#[inline]
pub(crate) fn aabb2_intersection(a: Aabb2, b: Aabb2) -> Option<Aabb2> {
    let min_x = a.min.x.max(b.min.x);
    let min_y = a.min.y.max(b.min.y);
    let max_x = a.max.x.min(b.max.x);
    let max_y = a.max.y.min(b.max.y);
    if min_x <= max_x && min_y <= max_y {
        Some(Aabb2::new(Vec2::new(min_x, min_y), Vec2::new(max_x, max_y)))
    } else {
        None
    }
}

#[inline]
fn accumulate_overlap_poly(poly: &StackPoly2D, dz_field: PlaneZ, acc: &mut TriAccum) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return;
    }

    let is_coplanar = pts
        .iter()
        .all(|&p| dz_field.eval(p).abs() <= COPLANAR_DZ_EPS);
    if is_coplanar {
        acc.coplanar_area += polygon_area_2d_local(poly);
        return;
    }

    let (above, below) = split_convex_by_linear_threshold(poly, dz_field, 0.0);
    if !above.is_empty() {
        let v = integrate_linear_prism_volume(&above, dz_field).max(0.0);
        acc.cut_vol += v;
        acc.cut_area += polygon_area_2d_local(&above);
    }
    if !below.is_empty() {
        let v = (-integrate_linear_prism_volume(&below, dz_field)).max(0.0);
        acc.fill_vol += v;
        acc.fill_area += polygon_area_2d_local(&below);
    }
}

/// Compute exact analytical cut/fill volume between `top` and `bottom` TIN surfaces,
/// optionally clipped to one or more `BoundaryPolygon`s (supporting concave polygons,
/// interior holes, and disjoint multi-polygon blocks).
///
/// Uses `f64` local origin shifts (`LocalFrame`), stack-allocated 2D Sutherland-Hodgman
/// clipping (`StackPoly2D`, zero heap allocations per triangle pair), iterative `FlatBvh`
/// traversal, and deterministic `rayon` parallel evaluation followed by sequential
/// Neumaier compensated summation.
pub fn compute_tin_volume(
    top: &TinMesh,
    bottom: &TinMesh,
    boundaries: Option<&[BoundaryPolygon]>,
) -> Result<TinVolumeResult, GeomError> {
    if top.triangles.is_empty() || bottom.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }

    let boundary_mask = match boundaries {
        Some(polys) => Some(build_boundary_mask(polys)?),
        None => None,
    };

    let bottom_aabb_xy = bottom.aabb.xy();
    let top_aabb_xy = top.aabb.xy();

    // Fast path when footprints do not overlap at all (returns 0.0 volume, not an error).
    let overlap_exists = top_aabb_xy.intersects(bottom_aabb_xy)
        && boundary_mask
            .as_ref()
            .is_none_or(|m| m.aabb.intersects(top_aabb_xy) && m.aabb.intersects(bottom_aabb_xy));

    if !overlap_exists {
        let (boundary_area_m2, uncovered_area_m2) = match &boundary_mask {
            Some(mask) => (Some(mask.total_area_m2), mask.total_area_m2),
            None => (None, top.area_2d()),
        };
        return Ok(TinVolumeResult {
            cut_volume_bcm: 0.0,
            fill_volume_bcm: 0.0,
            net_volume_bcm: 0.0,
            cut_area_m2: 0.0,
            fill_area_m2: 0.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: 0.0,
            boundary_area_m2,
            uncovered_area_m2,
        });
    }

    let bottom_bvh = FlatBvh::build(bottom);

    // Parallel per-triangle evaluation collected in deterministic triangle index order.
    let per_tri: Vec<TriAccum> = (0..top.triangles.len())
        .into_par_iter()
        .map_init(
            || (Vec::<u32>::with_capacity(32), Vec::<u32>::with_capacity(16)),
            |(bot_cands, bnd_cands), ti| {
                let mut acc = TriAccum::default();
                let &[i0, i1, i2] = &top.triangles[ti];
                let (Some(a0), Some(a1), Some(a2)) = (
                    top.vertex_vec3(i0),
                    top.vertex_vec3(i1),
                    top.vertex_vec3(i2),
                ) else {
                    return acc;
                };

                let tri_top_bb = triangle_aabb2(a0.xy(), a1.xy(), a2.xy());
                if !tri_top_bb.intersects(bottom_aabb_xy) {
                    return acc;
                }
                if let Some(mask) = &boundary_mask {
                    if !tri_top_bb.intersects(mask.aabb) {
                        return acc;
                    }
                }

                bot_cands.clear();
                bottom_bvh.query_aabb_2d(tri_top_bb, bot_cands);
                if bot_cands.is_empty() {
                    return acc;
                }

                // Local origin shift anchored at `tri_top.v0` (full f64 precision on UTM).
                let frame = LocalFrame::new(a0);
                let tl0 = Vec3::ZERO;
                let tl1 = frame.to_local(a1);
                let tl2 = frame.to_local(a2);
                let Some(plane_top) = PlaneZ::from_triangle_local(tl0, tl1, tl2) else {
                    return acc;
                };
                let top_poly = StackPoly2D::from_triangle(tl0.xy(), tl1.xy(), tl2.xy());

                for &bi in bot_cands.iter() {
                    let Some(&[j0, j1, j2]) = bottom.triangles.get(bi as usize) else {
                        continue;
                    };
                    let (Some(b0), Some(b1), Some(b2)) = (
                        bottom.vertex_vec3(j0),
                        bottom.vertex_vec3(j1),
                        bottom.vertex_vec3(j2),
                    ) else {
                        continue;
                    };

                    let tri_bot_bb = triangle_aabb2(b0.xy(), b1.xy(), b2.xy());
                    let Some(pair_bb) = aabb2_intersection(tri_top_bb, tri_bot_bb) else {
                        continue;
                    };
                    if let Some(mask) = &boundary_mask {
                        if !pair_bb.intersects(mask.aabb) {
                            continue;
                        }
                    }

                    let bl0 = frame.to_local(b0);
                    let bl1 = frame.to_local(b1);
                    let bl2 = frame.to_local(b2);
                    let Some(plane_bot) = PlaneZ::from_triangle_local(bl0, bl1, bl2) else {
                        continue;
                    };

                    let bot_poly = StackPoly2D::from_triangle(bl0.xy(), bl1.xy(), bl2.xy());
                    let overlap = clip_convex_by_convex_local(&top_poly, &bot_poly);
                    if overlap.is_empty() {
                        continue;
                    }

                    let dz_field = plane_top.sub(&plane_bot);

                    if let Some(mask) = &boundary_mask {
                        bnd_cands.clear();
                        mask.bvh.query_aabb_2d(pair_bb, bnd_cands);
                        for &bk in bnd_cands.iter() {
                            let Some(&[w0, w1, w2]) = mask.triangles.get(bk as usize) else {
                                continue;
                            };
                            let bnd_poly = StackPoly2D::from_triangle(
                                frame.to_local_2d(w0),
                                frame.to_local_2d(w1),
                                frame.to_local_2d(w2),
                            );
                            let clipped = clip_convex_by_convex_local(&overlap, &bnd_poly);
                            if !clipped.is_empty() {
                                accumulate_overlap_poly(&clipped, dz_field, &mut acc);
                            }
                        }
                    } else {
                        accumulate_overlap_poly(&overlap, dz_field, &mut acc);
                    }
                }

                acc
            },
        )
        .collect();

    // Deterministic sequential compensated summation across indexed per-triangle results.
    let mut cut_vol = NeumaierSum::default();
    let mut fill_vol = NeumaierSum::default();
    let mut cut_area = NeumaierSum::default();
    let mut fill_area = NeumaierSum::default();
    let mut coplanar_area = NeumaierSum::default();

    for acc in per_tri {
        cut_vol.add(acc.cut_vol);
        fill_vol.add(acc.fill_vol);
        cut_area.add(acc.cut_area);
        fill_area.add(acc.fill_area);
        coplanar_area.add(acc.coplanar_area);
    }

    let cut_volume_bcm = cut_vol.total();
    let fill_volume_bcm = fill_vol.total();
    let net_volume_bcm = cut_volume_bcm - fill_volume_bcm;
    let cut_area_m2 = cut_area.total();
    let fill_area_m2 = fill_area.total();
    let coplanar_area_m2 = coplanar_area.total();
    let covered_area_m2 = cut_area_m2 + fill_area_m2 + coplanar_area_m2;

    let (boundary_area_m2, uncovered_area_m2) = match &boundary_mask {
        Some(mask) => (
            Some(mask.total_area_m2),
            (mask.total_area_m2 - covered_area_m2).max(0.0),
        ),
        None => (None, (top.area_2d() - covered_area_m2).max(0.0)),
    };

    Ok(TinVolumeResult {
        cut_volume_bcm,
        fill_volume_bcm,
        net_volume_bcm,
        cut_area_m2,
        fill_area_m2,
        coplanar_area_m2,
        covered_area_m2,
        boundary_area_m2,
        uncovered_area_m2,
    })
}
