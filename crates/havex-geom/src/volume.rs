use crate::aabb::{Aabb2, Aabb3};
use crate::bvh::FlatBvh;
use crate::clip::{
    triangulate_boundaries_overlaps_local, triangulate_boundaries_union_local,
    validate_boundary_polygon,
};
use crate::convex_clip::{
    area_plane_in_z_slice, clip_convex_by_convex_local, field_min_max,
    integrate_linear_prism_volume, integrate_prism_in_z_slice, polygon_area_2d_local,
    split_convex_by_linear_threshold, PlaneZ, StackPoly2D, SLIVER_AREA_EPS,
};
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::primitives::{boundary_polygons_overlap_2d, BoundaryPolygon};
use crate::tin::TinMesh;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

const OVERLAP_CHUNK_SIZE: usize = 512;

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

/// Horizontal elevation interval `[min_z, max_z]` (RL in meters) for per-bench volume breakdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElevationSlice {
    pub label: String,
    pub min_z: f64,
    pub max_z: f64,
}

/// Per-elevation-slice TIN-to-TIN cut/fill volume and area breakdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElevationVolumeResult {
    pub slice: ElevationSlice,
    pub result: TinVolumeResult,
}

/// Validate a list of [`ElevationSlice`] intervals.
///
/// Rejects any slice with non-finite bounds or `min_z >= max_z` with
/// [`GeomError::InvalidElevationRange`]. Empty slice lists, overlaps, and gaps
/// between slices are permitted.
pub fn validate_elevation_slices(slices: &[ElevationSlice]) -> Result<(), GeomError> {
    for slice in slices {
        if !slice.min_z.is_finite() || !slice.max_z.is_finite() || slice.min_z >= slice.max_z {
            return Err(GeomError::InvalidElevationRange {
                label: slice.label.clone(),
                min_z: slice.min_z,
                max_z: slice.max_z,
            });
        }
    }
    Ok(())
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
    let union = triangulate_boundaries_union_local(boundaries)?;
    let frame = union.frame;

    let mut world_tris: Vec<[Vec2; 3]> = Vec::with_capacity(union.triangles_local.len());
    let mut tri_aabbs: Vec<Aabb3> = Vec::with_capacity(union.triangles_local.len());

    for [a, b, c] in union.triangles_local {
        let wa = frame.to_world_2d(a);
        let wb = frame.to_world_2d(b);
        let wc = frame.to_world_2d(c);
        let mut bb = Aabb3::new(Vec3::new(wa.x, wa.y, 0.0), Vec3::new(wa.x, wa.y, 0.0));
        bb.expand_point(Vec3::new(wb.x, wb.y, 0.0));
        bb.expand_point(Vec3::new(wc.x, wc.y, 0.0));
        world_tris.push([wa, wb, wc]);
        tri_aabbs.push(bb);
    }

    let bvh = FlatBvh::build_from_aabbs(&tri_aabbs);

    Ok(BoundaryMask {
        triangles: world_tris,
        bvh,
        aabb: union.union_aabb,
        total_area_m2: union.total_area_m2,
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

#[allow(clippy::too_many_arguments)]
#[inline]
fn accumulate_overlap_poly_by_elevation(
    poly: &StackPoly2D,
    plane_top: PlaneZ,
    plane_bot: PlaneZ,
    dz_field: PlaneZ,
    origin_z: f64,
    slices: &[ElevationSlice],
    accs: &mut [TriAccum],
) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return;
    }

    let is_coplanar = pts
        .iter()
        .all(|&p| dz_field.eval(p).abs() <= COPLANAR_DZ_EPS);
    if is_coplanar {
        let (top_min, top_max) = field_min_max(poly, plane_top);
        for (si, slice) in slices.iter().enumerate() {
            let z_min_local = slice.min_z - origin_z;
            let z_max_local = slice.max_z - origin_z;
            if top_max < z_min_local || top_min > z_max_local {
                continue;
            }
            accs[si].coplanar_area +=
                area_plane_in_z_slice(poly, plane_top, z_min_local, z_max_local);
        }
        return;
    }

    let (above, below) = split_convex_by_linear_threshold(poly, dz_field, 0.0);

    if !above.is_empty() {
        let (_, hi_max) = field_min_max(&above, plane_top);
        let (lo_min, _) = field_min_max(&above, plane_bot);
        for (si, slice) in slices.iter().enumerate() {
            let z_min_local = slice.min_z - origin_z;
            let z_max_local = slice.max_z - origin_z;
            if hi_max <= z_min_local + COPLANAR_DZ_EPS || lo_min >= z_max_local - COPLANAR_DZ_EPS {
                continue;
            }
            let (vol, area) = integrate_prism_in_z_slice(
                &above,
                plane_bot,
                plane_top,
                z_min_local,
                z_max_local,
                COPLANAR_DZ_EPS,
            );
            accs[si].cut_vol += vol;
            accs[si].cut_area += area;
        }
    }

    if !below.is_empty() {
        let (_, hi_max) = field_min_max(&below, plane_bot);
        let (lo_min, _) = field_min_max(&below, plane_top);
        for (si, slice) in slices.iter().enumerate() {
            let z_min_local = slice.min_z - origin_z;
            let z_max_local = slice.max_z - origin_z;
            if hi_max <= z_min_local + COPLANAR_DZ_EPS || lo_min >= z_max_local - COPLANAR_DZ_EPS {
                continue;
            }
            let (vol, area) = integrate_prism_in_z_slice(
                &below,
                plane_top,
                plane_bot,
                z_min_local,
                z_max_local,
                COPLANAR_DZ_EPS,
            );
            accs[si].fill_vol += vol;
            accs[si].fill_area += area;
        }
    }
}

/// Compute exact analytical cut/fill volume between `top` and `bottom` TIN surfaces
/// broken down by horizontal elevation slices `[min_z, max_z]`, optionally clipped to
/// one or more `BoundaryPolygon`s.
///
/// Uses `f64` local origin shifts (`LocalFrame`), zero-allocation stack-based linear
/// clipping (`StackPoly2D` + `split_convex_by_linear_threshold`), iterative `FlatBvh`
/// traversal, and deterministic fixed-chunk `rayon` parallel evaluation followed by
/// sequential Neumaier compensated summation (`DEC-014`).
///
/// For any contiguous partition covering both surfaces' Z ranges, the sum of slice cut
/// and fill volumes equals [`compute_tin_volume`] within `f64` precision (`< 1e-9` relative).
pub fn compute_tin_volume_by_elevation(
    top: &TinMesh,
    bottom: &TinMesh,
    boundaries: Option<&[BoundaryPolygon]>,
    slices: &[ElevationSlice],
) -> Result<Vec<ElevationVolumeResult>, GeomError> {
    if top.triangles.is_empty() || bottom.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }

    validate_elevation_slices(slices)?;

    let boundary_mask = match boundaries {
        Some(polys) => Some(build_boundary_mask(polys)?),
        None => None,
    };

    if slices.is_empty() {
        return Ok(Vec::new());
    }

    let bottom_aabb_xy = bottom.aabb.xy();
    let top_aabb_xy = top.aabb.xy();

    let overlap_exists = top_aabb_xy.intersects(bottom_aabb_xy)
        && boundary_mask
            .as_ref()
            .is_none_or(|m| m.aabb.intersects(top_aabb_xy) && m.aabb.intersects(bottom_aabb_xy));

    if !overlap_exists {
        let (boundary_area_m2, uncovered_area_m2) = match &boundary_mask {
            Some(mask) => (Some(mask.total_area_m2), mask.total_area_m2),
            None => (None, top.area_2d()),
        };
        let zero = TinVolumeResult {
            cut_volume_bcm: 0.0,
            fill_volume_bcm: 0.0,
            net_volume_bcm: 0.0,
            cut_area_m2: 0.0,
            fill_area_m2: 0.0,
            coplanar_area_m2: 0.0,
            covered_area_m2: 0.0,
            boundary_area_m2,
            uncovered_area_m2,
        };
        return Ok(slices
            .iter()
            .map(|slice| ElevationVolumeResult {
                slice: slice.clone(),
                result: zero,
            })
            .collect());
    }

    let bottom_bvh = FlatBvh::build(bottom);
    let slice_count = slices.len();
    let top_len = top.triangles.len();
    let num_chunks = top_len.div_ceil(OVERLAP_CHUNK_SIZE);

    // Deterministic fixed-chunk parallel evaluation collected in chunk index order.
    let per_chunk: Vec<Vec<TriAccum>> = (0..num_chunks)
        .into_par_iter()
        .map_init(
            || (Vec::<u32>::with_capacity(32), Vec::<u32>::with_capacity(16)),
            |(bot_cands, bnd_cands), chunk_idx| {
                let mut accs = vec![TriAccum::default(); slice_count];
                let start = chunk_idx * OVERLAP_CHUNK_SIZE;
                let end = (start + OVERLAP_CHUNK_SIZE).min(top_len);

                for ti in start..end {
                    let &[i0, i1, i2] = &top.triangles[ti];
                    let (Some(a0), Some(a1), Some(a2)) = (
                        top.vertex_vec3(i0),
                        top.vertex_vec3(i1),
                        top.vertex_vec3(i2),
                    ) else {
                        continue;
                    };

                    let tri_top_bb = triangle_aabb2(a0.xy(), a1.xy(), a2.xy());
                    if !tri_top_bb.intersects(bottom_aabb_xy) {
                        continue;
                    }
                    if let Some(mask) = &boundary_mask {
                        if !tri_top_bb.intersects(mask.aabb) {
                            continue;
                        }
                    }

                    bot_cands.clear();
                    bottom_bvh.query_aabb_2d(tri_top_bb, bot_cands);
                    if bot_cands.is_empty() {
                        continue;
                    }

                    let frame = LocalFrame::new(a0);
                    let tl0 = Vec3::ZERO;
                    let tl1 = frame.to_local(a1);
                    let tl2 = frame.to_local(a2);
                    let Some(plane_top) = PlaneZ::from_triangle_local(tl0, tl1, tl2) else {
                        continue;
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
                                    accumulate_overlap_poly_by_elevation(
                                        &clipped,
                                        plane_top,
                                        plane_bot,
                                        dz_field,
                                        frame.origin.z,
                                        slices,
                                        &mut accs,
                                    );
                                }
                            }
                        } else {
                            accumulate_overlap_poly_by_elevation(
                                &overlap,
                                plane_top,
                                plane_bot,
                                dz_field,
                                frame.origin.z,
                                slices,
                                &mut accs,
                            );
                        }
                    }
                }

                accs
            },
        )
        .collect();

    // Deterministic sequential Neumaier compensated summation across chunks.
    let mut totals = vec![TriAccumNeumaier::default(); slice_count];
    for chunk_accs in per_chunk {
        for (dst, src) in totals.iter_mut().zip(chunk_accs) {
            dst.add_scaled(src, 1.0);
        }
    }

    let ref_top_area = if boundary_mask.is_none() {
        top.area_2d()
    } else {
        0.0
    };

    let results = slices
        .iter()
        .zip(totals)
        .map(|(slice, sum)| {
            let cut_volume_bcm = sum.cut_vol.total();
            let fill_volume_bcm = sum.fill_vol.total();
            let net_volume_bcm = cut_volume_bcm - fill_volume_bcm;
            let cut_area_m2 = sum.cut_area.total();
            let fill_area_m2 = sum.fill_area.total();
            let coplanar_area_m2 = sum.coplanar_area.total();
            let covered_area_m2 = cut_area_m2 + fill_area_m2 + coplanar_area_m2;

            let (boundary_area_m2, uncovered_area_m2) = match &boundary_mask {
                Some(mask) => (
                    Some(mask.total_area_m2),
                    (mask.total_area_m2 - covered_area_m2).max(0.0),
                ),
                None => (None, (ref_top_area - covered_area_m2).max(0.0)),
            };

            ElevationVolumeResult {
                slice: slice.clone(),
                result: TinVolumeResult {
                    cut_volume_bcm,
                    fill_volume_bcm,
                    net_volume_bcm,
                    cut_area_m2,
                    fill_area_m2,
                    coplanar_area_m2,
                    covered_area_m2,
                    boundary_area_m2,
                    uncovered_area_m2,
                },
            }
        })
        .collect();

    Ok(results)
}

/// Exact analytical volume and area of the 2D intersection (`Poly A ∩ Poly B`)
/// between two boundary polygons evaluated against two TIN surfaces.
///
/// # Units
/// - Volumes (`*_bcm`): bank cubic meters (`m³`), `f64`.
/// - Areas (`*_m2`): horizontal planimetric square meters (`m²`), `f64`.
///
/// # Invariants
/// - `index_a < index_b`
/// - `overlap_area_m2 >= 0.0` (strictly `> SLIVER_AREA_EPS` for pairs emitted in [`TinVolumeOverlapSummary`])
/// - `cut_volume_bcm >= 0.0`, `fill_volume_bcm >= 0.0`
/// - `net_volume_bcm == cut_volume_bcm - fill_volume_bcm`
/// - `covered_area_m2 == cut_area_m2 + fill_area_m2 + coplanar_area_m2`
/// - `uncovered_area_m2 == (overlap_area_m2 - covered_area_m2).max(0.0)`
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TinVolumeOverlapPair {
    /// 0-based index of the first boundary polygon in the input slice (`index_a < index_b`).
    pub index_a: usize,
    /// 0-based index of the second boundary polygon in the input slice (`index_a < index_b`).
    pub index_b: usize,
    /// Exact 2D geometric area of `Poly A ∩ Poly B` (`m²`).
    pub overlap_area_m2: f64,
    /// Cut volume (`Z_top > Z_bottom`) inside `Poly A ∩ Poly B` (`BCM` / `m³`).
    pub cut_volume_bcm: f64,
    /// Fill volume (`Z_top < Z_bottom`) inside `Poly A ∩ Poly B` (`BCM` / `m³`).
    pub fill_volume_bcm: f64,
    /// Net volume (`cut_volume_bcm - fill_volume_bcm`) inside `Poly A ∩ Poly B` (`BCM` / `m³`).
    pub net_volume_bcm: f64,
    /// Planimetric area with cut (`m²`).
    pub cut_area_m2: f64,
    /// Planimetric area with fill (`m²`).
    pub fill_area_m2: f64,
    /// Planimetric area where `|Z_top - Z_bottom| <= COPLANAR_DZ_EPS` (`m²`).
    pub coplanar_area_m2: f64,
    /// Total planimetric area inside `Poly A ∩ Poly B` covered by both TIN surfaces (`m²`).
    pub covered_area_m2: f64,
    /// Planimetric area inside `Poly A ∩ Poly B` not covered by both TIN surfaces (`m²`).
    pub uncovered_area_m2: f64,
}

/// Exact total overlap difference `Sum(volume per-polygon) - Volume(Union)` across a set of
/// boundary polygons, accurate for 2, 3, or more mutually overlapping polygons.
///
/// Every 2D region covered by `k >= 2` polygons is integrated with exact excess multiplicity
/// weight `(k - 1)`, avoiding the double-counting error of summing pairwise overlaps
/// (which weights triple+ overlaps by `k * (k - 1) / 2`) and avoiding catastrophic cancellation
/// from subtracting large total volumes.
///
/// # Units
/// - Volumes (`*_bcm`): bank cubic meters (`m³`), `f64`.
/// - Areas (`*_m2`): horizontal planimetric square meters (`m²`), `f64`.
///
/// # Invariants
/// - `excess_area_m2 == Sum(Area(P_i)) - Area(Union(P_i)) >= 0.0`
/// - `unique_overlap_area_m2 == Area({p : multiplicity(p) >= 2}) >= 0.0`
/// - `unique_overlap_area_m2 <= excess_area_m2` (equal when no 3+ polygons overlap)
/// - `cut_volume_bcm >= 0.0`, `fill_volume_bcm >= 0.0`
/// - `net_volume_bcm == cut_volume_bcm - fill_volume_bcm` (may be positive, negative, or zero)
/// - `covered_area_m2 == cut_area_m2 + fill_area_m2 + coplanar_area_m2`
/// - `uncovered_area_m2 == (excess_area_m2 - covered_area_m2).max(0.0)`
/// - All fields are exact `0.0` when no polygons overlap.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TinVolumeOverlapTotal {
    /// Total duplicated boundary area: `Sum(Area(P_i)) - Area(Union(P_i))` (`m²`).
    pub excess_area_m2: f64,
    /// Unique planimetric footprint area covered by 2 or more polygons (`m²`).
    pub unique_overlap_area_m2: f64,
    /// Total duplicated cut volume: `Sum(cut(P_i)) - cut(Union(P_i))` (`BCM` / `m³`).
    pub cut_volume_bcm: f64,
    /// Total duplicated fill volume: `Sum(fill(P_i)) - fill(Union(P_i))` (`BCM` / `m³`).
    pub fill_volume_bcm: f64,
    /// Total duplicated net volume: `Sum(net(P_i)) - net(Union(P_i))` (`BCM` / `m³`).
    pub net_volume_bcm: f64,
    /// Total duplicated cut planimetric area (`m²`).
    pub cut_area_m2: f64,
    /// Total duplicated fill planimetric area (`m²`).
    pub fill_area_m2: f64,
    /// Total duplicated coplanar planimetric area (`m²`).
    pub coplanar_area_m2: f64,
    /// Total duplicated covered planimetric area (`m²`).
    pub covered_area_m2: f64,
    /// Total duplicated uncovered planimetric area (`m²`).
    pub uncovered_area_m2: f64,
}

/// Complete overlap breakdown for a set of boundary polygons evaluated against two TIN surfaces.
///
/// # Invariants
/// - `pairs` is deterministically sorted by `(index_a, index_b)` with `index_a < index_b`
///   and contains only pairs with strictly positive 2D overlap area (`overlap_area_m2 > SLIVER_AREA_EPS`).
/// - `total_difference` equals `Sum(volume per-polygon) - Volume(Union)` across all input polygons.
/// - When `pairs.is_empty()`, every field in `total_difference` is exact `0.0`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TinVolumeOverlapSummary {
    /// Pairwise overlap volume and area for every pair `(i, j)` (`i < j`) with positive 2D overlap.
    pub pairs: Vec<TinVolumeOverlapPair>,
    /// Exact total overlap difference `Sum(volume per-polygon) - Volume(Union)`.
    pub total_difference: TinVolumeOverlapTotal,
}

#[derive(Debug, Clone, Copy, Default)]
struct TriAccumNeumaier {
    cut_vol: NeumaierSum,
    fill_vol: NeumaierSum,
    cut_area: NeumaierSum,
    fill_area: NeumaierSum,
    coplanar_area: NeumaierSum,
}

impl TriAccumNeumaier {
    #[inline]
    fn add_scaled(&mut self, acc: TriAccum, weight: f64) {
        self.cut_vol.add(acc.cut_vol * weight);
        self.fill_vol.add(acc.fill_vol * weight);
        self.cut_area.add(acc.cut_area * weight);
        self.fill_area.add(acc.fill_area * weight);
        self.coplanar_area.add(acc.coplanar_area * weight);
    }

    #[inline]
    fn merge(&mut self, other: &Self) {
        self.cut_vol.add(other.cut_vol.total());
        self.fill_vol.add(other.fill_vol.total());
        self.cut_area.add(other.cut_area.total());
        self.fill_area.add(other.fill_area.total());
        self.coplanar_area.add(other.coplanar_area.total());
    }
}

/// Compute exact analytical cut/fill volume and area of the 2D intersection (`poly_a ∩ poly_b`)
/// between two boundary polygons on `top` and `bottom` TIN surfaces.
///
/// Uses full `f64` precision with local origin shifts (`LocalFrame`) for large UTM coordinates
/// and deterministic `rayon` + Neumaier compensated reduction.
///
/// If `poly_a` and `poly_b` do not overlap (disjoint, edge/corner touching, or inside a hole),
/// returns `Ok` with `index_a = 0`, `index_b = 1`, and all area/volume fields equal to `0.0`.
pub fn compute_tin_volume_overlap_pair(
    top: &TinMesh,
    bottom: &TinMesh,
    poly_a: &BoundaryPolygon,
    poly_b: &BoundaryPolygon,
) -> Result<TinVolumeOverlapPair, GeomError> {
    let summary = compute_tin_volume_overlaps_refs(top, bottom, &[poly_a, poly_b])?;
    Ok(summary
        .pairs
        .into_iter()
        .next()
        .unwrap_or(TinVolumeOverlapPair {
            index_a: 0,
            index_b: 1,
            ..TinVolumeOverlapPair::default()
        }))
}

/// Compute exact analytical pairwise overlap volumes (`Poly A ∩ Poly B`) and the exact total
/// overlap difference `Sum(volume per-polygon) - Volume(Union)` for a slice of boundary polygons.
///
/// Unlike summing pairwise overlaps directly (which over-counts regions covered by 3 or more
/// polygons), `total_difference` integrates each overlap region with exact multiplicity weight
/// `k - 1`, matching `Sum(volume per-polygon) - Volume(Union)` at full `f64` precision on UTM
/// coordinates while keeping existing per-polygon calculations untouched.
///
/// Non-overlapping polygons are skipped via connected-component decomposition of the 2D overlap
/// graph; if fewer than 2 polygons are provided or no pair overlaps, returns empty `pairs` and
/// exact `0.0` `total_difference`.
pub fn compute_tin_volume_overlaps(
    top: &TinMesh,
    bottom: &TinMesh,
    boundaries: &[BoundaryPolygon],
) -> Result<TinVolumeOverlapSummary, GeomError> {
    let refs: Vec<&BoundaryPolygon> = boundaries.iter().collect();
    compute_tin_volume_overlaps_refs(top, bottom, &refs)
}

fn find_overlap_components(boundaries: &[&BoundaryPolygon]) -> Vec<Vec<usize>> {
    let n = boundaries.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        for j in (i + 1)..n {
            if boundary_polygons_overlap_2d(boundaries[i], boundaries[j]) {
                adj[i].push(j);
                adj[j].push(i);
            }
        }
    }

    let mut visited = vec![false; n];
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut queue = VecDeque::new();

    for start in 0..n {
        if visited[start] || adj[start].is_empty() {
            continue;
        }
        visited[start] = true;
        queue.push_back(start);
        let mut comp = Vec::new();
        while let Some(u) = queue.pop_front() {
            comp.push(u);
            for &v in &adj[u] {
                if !visited[v] {
                    visited[v] = true;
                    queue.push_back(v);
                }
            }
        }
        comp.sort_unstable();
        components.push(comp);
    }

    components
}

fn compute_tin_volume_overlaps_refs(
    top: &TinMesh,
    bottom: &TinMesh,
    boundaries: &[&BoundaryPolygon],
) -> Result<TinVolumeOverlapSummary, GeomError> {
    if top.triangles.is_empty() || bottom.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }

    for boundary in boundaries {
        validate_boundary_polygon(boundary)?;
    }

    if boundaries.len() < 2 {
        return Ok(TinVolumeOverlapSummary::default());
    }

    let components = find_overlap_components(boundaries);
    if components.is_empty() {
        return Ok(TinVolumeOverlapSummary::default());
    }

    let top_aabb_xy = top.aabb.xy();
    let bottom_aabb_xy = bottom.aabb.xy();
    let tin_footprints_overlap = top_aabb_xy.intersects(bottom_aabb_xy);
    let mut bottom_bvh_opt: Option<FlatBvh> = None;

    let mut out_pairs: Vec<TinVolumeOverlapPair> = Vec::new();
    let mut total_excess_area = NeumaierSum::default();
    let mut total_unique_area = NeumaierSum::default();
    let mut total_acc = TriAccumNeumaier::default();

    for comp_indices in components {
        let comp_refs: Vec<&BoundaryPolygon> =
            comp_indices.iter().map(|&idx| boundaries[idx]).collect();
        let arrangement = triangulate_boundaries_overlaps_local(&comp_refs)?;
        let Some(mask_aabb) = arrangement.aabb else {
            continue;
        };
        if arrangement.triangles.is_empty() {
            continue;
        }

        let mut pair_map: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut pair_keys: Vec<(usize, usize)> = Vec::new();
        let mut pair_area_sums: Vec<NeumaierSum> = Vec::new();
        let mut comp_excess_area = NeumaierSum::default();
        let mut comp_unique_area = NeumaierSum::default();

        let tri_count = arrangement.triangles.len();
        let mut world_tris: Vec<[Vec2; 3]> = Vec::with_capacity(tri_count);
        let mut tri_aabbs: Vec<Aabb3> = Vec::with_capacity(tri_count);
        let mut tri_excess_weights: Vec<f64> = Vec::with_capacity(tri_count);
        let mut tri_pair_slot_ranges: Vec<(usize, usize)> = Vec::with_capacity(tri_count);
        let mut flat_pair_slots: Vec<usize> = Vec::new();

        for tri in &arrangement.triangles {
            let k = tri.members.len();
            let excess_w = (k.saturating_sub(1)) as f64;
            comp_unique_area.add(tri.area_m2);
            comp_excess_area.add(tri.area_m2 * excess_w);

            let slot_start = flat_pair_slots.len();
            for mi in 0..k {
                for mj in (mi + 1)..k {
                    let key = (tri.members[mi], tri.members[mj]);
                    let slot = match pair_map.get(&key) {
                        Some(&s) => s,
                        None => {
                            let s = pair_keys.len();
                            pair_map.insert(key, s);
                            pair_keys.push(key);
                            pair_area_sums.push(NeumaierSum::default());
                            s
                        }
                    };
                    pair_area_sums[slot].add(tri.area_m2);
                    flat_pair_slots.push(slot);
                }
            }
            let slot_end = flat_pair_slots.len();

            let [wa, wb, wc] = tri.world_tri;
            let mut bb = Aabb3::new(Vec3::new(wa.x, wa.y, 0.0), Vec3::new(wa.x, wa.y, 0.0));
            bb.expand_point(Vec3::new(wb.x, wb.y, 0.0));
            bb.expand_point(Vec3::new(wc.x, wc.y, 0.0));

            world_tris.push(tri.world_tri);
            tri_aabbs.push(bb);
            tri_excess_weights.push(excess_w);
            tri_pair_slot_ranges.push((slot_start, slot_end));
        }

        let num_pairs = pair_keys.len();
        let mut comp_total_acc = TriAccumNeumaier::default();
        let mut comp_pair_accs = vec![TriAccumNeumaier::default(); num_pairs];

        let should_integrate = tin_footprints_overlap
            && mask_aabb.intersects(top_aabb_xy)
            && mask_aabb.intersects(bottom_aabb_xy);

        if should_integrate {
            let mask_bvh = FlatBvh::build_from_aabbs(&tri_aabbs);
            let bottom_bvh = bottom_bvh_opt.get_or_insert_with(|| FlatBvh::build(bottom));
            let top_len = top.triangles.len();
            let num_chunks = top_len.div_ceil(OVERLAP_CHUNK_SIZE);

            // Deterministic fixed-chunk parallel evaluation (independent of thread count).
            let chunk_results: Vec<(TriAccumNeumaier, Vec<TriAccumNeumaier>)> = (0..num_chunks)
                .into_par_iter()
                .map_init(
                    || (Vec::<u32>::with_capacity(32), Vec::<u32>::with_capacity(16)),
                    |(bot_cands, bnd_cands), chunk_idx| {
                        let mut local_total = TriAccumNeumaier::default();
                        let mut local_pairs = vec![TriAccumNeumaier::default(); num_pairs];
                        let start = chunk_idx * OVERLAP_CHUNK_SIZE;
                        let end = (start + OVERLAP_CHUNK_SIZE).min(top_len);

                        for ti in start..end {
                            let &[i0, i1, i2] = &top.triangles[ti];
                            let (Some(a0), Some(a1), Some(a2)) = (
                                top.vertex_vec3(i0),
                                top.vertex_vec3(i1),
                                top.vertex_vec3(i2),
                            ) else {
                                continue;
                            };

                            let tri_top_bb = triangle_aabb2(a0.xy(), a1.xy(), a2.xy());
                            if !tri_top_bb.intersects(bottom_aabb_xy)
                                || !tri_top_bb.intersects(mask_aabb)
                            {
                                continue;
                            }

                            bot_cands.clear();
                            bottom_bvh.query_aabb_2d(tri_top_bb, bot_cands);
                            if bot_cands.is_empty() {
                                continue;
                            }

                            let frame = LocalFrame::new(a0);
                            let tl0 = Vec3::ZERO;
                            let tl1 = frame.to_local(a1);
                            let tl2 = frame.to_local(a2);
                            let Some(plane_top) = PlaneZ::from_triangle_local(tl0, tl1, tl2) else {
                                continue;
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
                                let Some(pair_bb) = aabb2_intersection(tri_top_bb, tri_bot_bb)
                                else {
                                    continue;
                                };
                                if !pair_bb.intersects(mask_aabb) {
                                    continue;
                                }

                                let bl0 = frame.to_local(b0);
                                let bl1 = frame.to_local(b1);
                                let bl2 = frame.to_local(b2);
                                let Some(plane_bot) = PlaneZ::from_triangle_local(bl0, bl1, bl2)
                                else {
                                    continue;
                                };

                                let bot_poly =
                                    StackPoly2D::from_triangle(bl0.xy(), bl1.xy(), bl2.xy());
                                let overlap = clip_convex_by_convex_local(&top_poly, &bot_poly);
                                if overlap.is_empty() {
                                    continue;
                                }

                                let dz_field = plane_top.sub(&plane_bot);

                                bnd_cands.clear();
                                mask_bvh.query_aabb_2d(pair_bb, bnd_cands);
                                for &bk in bnd_cands.iter() {
                                    let bk_idx = bk as usize;
                                    let Some(&[w0, w1, w2]) = world_tris.get(bk_idx) else {
                                        continue;
                                    };
                                    let bnd_poly = StackPoly2D::from_triangle(
                                        frame.to_local_2d(w0),
                                        frame.to_local_2d(w1),
                                        frame.to_local_2d(w2),
                                    );
                                    let clipped = clip_convex_by_convex_local(&overlap, &bnd_poly);
                                    if clipped.is_empty() {
                                        continue;
                                    }

                                    let mut cell = TriAccum::default();
                                    accumulate_overlap_poly(&clipped, dz_field, &mut cell);

                                    local_total.add_scaled(cell, tri_excess_weights[bk_idx]);
                                    let (s0, s1) = tri_pair_slot_ranges[bk_idx];
                                    for &pair_slot in &flat_pair_slots[s0..s1] {
                                        local_pairs[pair_slot].add_scaled(cell, 1.0);
                                    }
                                }
                            }
                        }

                        (local_total, local_pairs)
                    },
                )
                .collect();

            for (chunk_total, chunk_pairs) in &chunk_results {
                comp_total_acc.merge(chunk_total);
                for (dst, src) in comp_pair_accs.iter_mut().zip(chunk_pairs.iter()) {
                    dst.merge(src);
                }
            }
        }

        let mut comp_emitted_any = false;
        for (slot, &(la, lb)) in pair_keys.iter().enumerate() {
            let overlap_area_m2 = pair_area_sums[slot].total();
            if overlap_area_m2 <= SLIVER_AREA_EPS {
                continue;
            }
            comp_emitted_any = true;
            let p_acc = &comp_pair_accs[slot];
            let cut_volume_bcm = p_acc.cut_vol.total();
            let fill_volume_bcm = p_acc.fill_vol.total();
            let net_volume_bcm = cut_volume_bcm - fill_volume_bcm;
            let cut_area_m2 = p_acc.cut_area.total();
            let fill_area_m2 = p_acc.fill_area.total();
            let coplanar_area_m2 = p_acc.coplanar_area.total();
            let covered_area_m2 = cut_area_m2 + fill_area_m2 + coplanar_area_m2;
            let uncovered_area_m2 = (overlap_area_m2 - covered_area_m2).max(0.0);

            out_pairs.push(TinVolumeOverlapPair {
                index_a: comp_indices[la],
                index_b: comp_indices[lb],
                overlap_area_m2,
                cut_volume_bcm,
                fill_volume_bcm,
                net_volume_bcm,
                cut_area_m2,
                fill_area_m2,
                coplanar_area_m2,
                covered_area_m2,
                uncovered_area_m2,
            });
        }

        if comp_emitted_any {
            total_excess_area.add(comp_excess_area.total());
            total_unique_area.add(comp_unique_area.total());
            total_acc.merge(&comp_total_acc);
        }
    }

    if out_pairs.is_empty() {
        return Ok(TinVolumeOverlapSummary::default());
    }

    out_pairs.sort_by_key(|p| (p.index_a, p.index_b));

    let excess_area_m2 = total_excess_area.total();
    let unique_overlap_area_m2 = total_unique_area.total();
    let cut_volume_bcm = total_acc.cut_vol.total();
    let fill_volume_bcm = total_acc.fill_vol.total();
    let net_volume_bcm = cut_volume_bcm - fill_volume_bcm;
    let cut_area_m2 = total_acc.cut_area.total();
    let fill_area_m2 = total_acc.fill_area.total();
    let coplanar_area_m2 = total_acc.coplanar_area.total();
    let covered_area_m2 = cut_area_m2 + fill_area_m2 + coplanar_area_m2;
    let uncovered_area_m2 = (excess_area_m2 - covered_area_m2).max(0.0);

    Ok(TinVolumeOverlapSummary {
        pairs: out_pairs,
        total_difference: TinVolumeOverlapTotal {
            excess_area_m2,
            unique_overlap_area_m2,
            cut_volume_bcm,
            fill_volume_bcm,
            net_volume_bcm,
            cut_area_m2,
            fill_area_m2,
            coplanar_area_m2,
            covered_area_m2,
            uncovered_area_m2,
        },
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::cdt::build_cdt;

    const REL_TOL: f64 = 1e-9;

    fn assert_close(actual: f64, expected: f64, label: &str) {
        assert!(
            actual.is_finite(),
            "{label}: actual is not finite ({actual})"
        );
        let denom = expected.abs().max(1.0);
        let rel = (actual - expected).abs() / denom;
        assert!(
            rel < REL_TOL,
            "{label}: actual={actual:.12}, expected={expected:.12}, rel_err={rel:.3e} >= {REL_TOL:.1e}"
        );
    }

    fn make_shifted_grid(
        origin: Vec3,
        dx: f64,
        dy: f64,
        nx: usize,
        ny: usize,
        z_fn: impl Fn(f64, f64) -> f64,
    ) -> TinMesh {
        let mut pts = Vec::with_capacity((nx + 1) * (ny + 1));
        for iy in 0..=ny {
            for ix in 0..=nx {
                let lx = ix as f64 * dx;
                let ly = iy as f64 * dy;
                pts.push(Vec3::new(
                    origin.x + lx,
                    origin.y + ly,
                    origin.z + z_fn(lx, ly),
                ));
            }
        }
        build_cdt(&pts, &[], 1e-10).unwrap()
    }

    fn make_rect(ox: f64, oy: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> BoundaryPolygon {
        BoundaryPolygon {
            exterior: vec![
                Vec2::new(ox + x0, oy + y0),
                Vec2::new(ox + x1, oy + y0),
                Vec2::new(ox + x1, oy + y1),
                Vec2::new(ox + x0, oy + y1),
            ],
            holes: Vec::new(),
        }
    }

    #[test]
    fn overlap_two_polygons_flat_and_sloped_cut_fill_utm() {
        let origin = Vec3::new(523_456.75, 9_567_890.25, 100.0);

        // 1) Flat cut surface: dz = +7.5 m over [0, 40]^2.
        let top_flat = make_shifted_grid(origin, 10.0, 10.0, 4, 4, |_, _| 20.0);
        let bot_flat = make_shifted_grid(origin, 8.0, 8.0, 5, 5, |_, _| 12.5);

        let poly_a = make_rect(origin.x, origin.y, 0.0, 0.0, 20.0, 20.0);
        let poly_b = make_rect(origin.x, origin.y, 10.0, 5.0, 30.0, 25.0);

        // Existing per-polygon behavior remains full and unchanged.
        let vol_a =
            compute_tin_volume(&top_flat, &bot_flat, Some(std::slice::from_ref(&poly_a))).unwrap();
        let vol_b =
            compute_tin_volume(&top_flat, &bot_flat, Some(std::slice::from_ref(&poly_b))).unwrap();
        let vol_u = compute_tin_volume(
            &top_flat,
            &bot_flat,
            Some(&[poly_a.clone(), poly_b.clone()]),
        )
        .unwrap();
        assert_close(vol_a.cut_volume_bcm, 3000.0, "poly A full cut");
        assert_close(vol_b.cut_volume_bcm, 3000.0, "poly B full cut");
        assert_close(vol_u.cut_volume_bcm, 4875.0, "union cut");

        // Pairwise API: A ∩ B = [10, 20] x [5, 20] => area = 150 m^2, cut = 1125 BCM.
        let pair = compute_tin_volume_overlap_pair(&top_flat, &bot_flat, &poly_a, &poly_b).unwrap();
        assert_eq!(pair.index_a, 0);
        assert_eq!(pair.index_b, 1);
        assert_close(pair.overlap_area_m2, 150.0, "flat pair area");
        assert_close(pair.cut_volume_bcm, 1125.0, "flat pair cut");
        assert_eq!(pair.fill_volume_bcm, 0.0);
        assert_close(pair.net_volume_bcm, 1125.0, "flat pair net");
        assert_close(pair.covered_area_m2, 150.0, "flat pair covered");
        assert!(pair.uncovered_area_m2 < 1e-10);

        let summary =
            compute_tin_volume_overlaps(&top_flat, &bot_flat, &[poly_a.clone(), poly_b.clone()])
                .unwrap();
        assert_eq!(summary.pairs.len(), 1);
        assert_eq!(summary.pairs[0], pair);
        assert_close(
            summary.total_difference.excess_area_m2,
            150.0,
            "flat total excess area",
        );
        assert_close(
            summary.total_difference.unique_overlap_area_m2,
            150.0,
            "flat total unique area",
        );
        assert_close(
            summary.total_difference.cut_volume_bcm,
            (vol_a.cut_volume_bcm + vol_b.cut_volume_bcm) - vol_u.cut_volume_bcm,
            "flat total diff == Sum - Union",
        );

        // 2) Sloped daylight surface with net < 0 inside overlap:
        //    dz(lx, ly) = lx - 17.0 on A ∩ B = [10, 20] x [5, 20].
        //    Fill on [10, 17] x [5, 20]: area = 105 m^2, avg |dz| = 3.5 => fill = 367.5 BCM.
        //    Cut  on [17, 20] x [5, 20]: area = 45 m^2,  avg dz  = 1.5 => cut  =  67.5 BCM.
        //    Net = 67.5 - 367.5 = -300.0 BCM.
        let top_slope = make_shifted_grid(origin, 6.0, 6.0, 5, 5, |lx, _| lx);
        let bot_slope = make_shifted_grid(origin, 7.5, 7.5, 4, 4, |_, _| 17.0);

        let sloped_pair =
            compute_tin_volume_overlap_pair(&top_slope, &bot_slope, &poly_a, &poly_b).unwrap();
        assert_close(sloped_pair.overlap_area_m2, 150.0, "sloped overlap area");
        assert_close(sloped_pair.cut_area_m2, 45.0, "sloped cut area");
        assert_close(sloped_pair.fill_area_m2, 105.0, "sloped fill area");
        assert_close(sloped_pair.cut_volume_bcm, 67.5, "sloped cut volume");
        assert_close(sloped_pair.fill_volume_bcm, 367.5, "sloped fill volume");
        assert_close(sloped_pair.net_volume_bcm, -300.0, "sloped net volume");

        let sloped_summary =
            compute_tin_volume_overlaps(&top_slope, &bot_slope, &[poly_a, poly_b]).unwrap();
        assert_close(
            sloped_summary.total_difference.cut_volume_bcm,
            67.5,
            "sloped total cut",
        );
        assert_close(
            sloped_summary.total_difference.fill_volume_bcm,
            367.5,
            "sloped total fill",
        );
        assert_close(
            sloped_summary.total_difference.net_volume_bcm,
            -300.0,
            "sloped total net",
        );
    }

    #[test]
    fn overlap_three_polygons_triple_intersection_sum_minus_union_vs_raw_pairwise_utm() {
        let origin = Vec3::new(512_345.5, 9_543_210.25, 250.0);

        // Three 20x20 squares with non-empty triple intersection T = [10, 20] x [10, 20] (100 m^2):
        // A = [0, 20] x [0, 20]   (400 m^2)
        // B = [10, 30] x [0, 20]  (400 m^2)
        // C = [10, 30] x [10, 30] (400 m^2)
        // A ∩ B = [10, 20] x [0, 20]  (200 m^2)
        // A ∩ C = [10, 20] x [10, 20] (100 m^2)
        // B ∩ C = [10, 30] x [10, 20] (200 m^2)
        // Raw pairwise area sum = 500 m^2
        // Union area = 800 m^2 => Sum - Union excess area = 1200 - 800 = 400 m^2
        // Unique overlap footprint (m >= 2) = 300 m^2
        let a = make_rect(origin.x, origin.y, 0.0, 0.0, 20.0, 20.0);
        let b = make_rect(origin.x, origin.y, 10.0, 0.0, 30.0, 20.0);
        let c = make_rect(origin.x, origin.y, 10.0, 10.0, 30.0, 30.0);
        let polys = [a, b, c];

        // Part A: Flat cut surface, dz = +10.0 m.
        let top_flat = make_shifted_grid(origin, 10.0, 10.0, 4, 4, |_, _| 30.0);
        let bot_flat = make_shifted_grid(origin, 8.0, 8.0, 5, 5, |_, _| 20.0);

        let sum_flat = compute_tin_volume_overlaps(&top_flat, &bot_flat, &polys).unwrap();
        assert_eq!(sum_flat.pairs.len(), 3);
        assert_eq!(
            (sum_flat.pairs[0].index_a, sum_flat.pairs[0].index_b),
            (0, 1)
        );
        assert_eq!(
            (sum_flat.pairs[1].index_a, sum_flat.pairs[1].index_b),
            (0, 2)
        );
        assert_eq!(
            (sum_flat.pairs[2].index_a, sum_flat.pairs[2].index_b),
            (1, 2)
        );

        assert_close(sum_flat.pairs[0].overlap_area_m2, 200.0, "A∩B area");
        assert_close(sum_flat.pairs[0].cut_volume_bcm, 2000.0, "A∩B cut");
        assert_close(sum_flat.pairs[1].overlap_area_m2, 100.0, "A∩C area");
        assert_close(sum_flat.pairs[1].cut_volume_bcm, 1000.0, "A∩C cut");
        assert_close(sum_flat.pairs[2].overlap_area_m2, 200.0, "B∩C area");
        assert_close(sum_flat.pairs[2].cut_volume_bcm, 2000.0, "B∩C cut");

        let raw_pair_area: f64 = sum_flat.pairs.iter().map(|p| p.overlap_area_m2).sum();
        let raw_pair_cut: f64 = sum_flat.pairs.iter().map(|p| p.cut_volume_bcm).sum();
        assert_close(raw_pair_area, 500.0, "raw pairwise area");
        assert_close(raw_pair_cut, 5000.0, "raw pairwise cut");

        // Exact Sum - Union must be 400 m^2 and 4000 BCM (NOT 500 m^2 / 5000 BCM).
        assert_close(
            sum_flat.total_difference.excess_area_m2,
            400.0,
            "3-poly excess area",
        );
        assert_close(
            sum_flat.total_difference.unique_overlap_area_m2,
            300.0,
            "3-poly unique overlap area",
        );
        assert_close(
            sum_flat.total_difference.cut_volume_bcm,
            4000.0,
            "3-poly total diff cut",
        );
        assert_eq!(sum_flat.total_difference.fill_volume_bcm, 0.0);
        assert_close(
            sum_flat.total_difference.net_volume_bcm,
            4000.0,
            "3-poly total diff net",
        );
        assert!(
            (raw_pair_cut - sum_flat.total_difference.cut_volume_bcm - 1000.0).abs() < 1e-6,
            "raw pairwise sum must differ from Sum - Union by exact triple-overlap volume (1000 BCM)"
        );

        // Cross-check directly against Sum(compute_tin_volume(P_i)) - compute_tin_volume(Union).
        let per_poly: Vec<TinVolumeResult> = polys
            .iter()
            .map(|p| {
                compute_tin_volume(&top_flat, &bot_flat, Some(std::slice::from_ref(p))).unwrap()
            })
            .collect();
        let union_res = compute_tin_volume(&top_flat, &bot_flat, Some(&polys)).unwrap();
        let expected_cut_diff: f64 =
            per_poly.iter().map(|r| r.cut_volume_bcm).sum::<f64>() - union_res.cut_volume_bcm;
        assert_close(
            sum_flat.total_difference.cut_volume_bcm,
            expected_cut_diff,
            "3-poly flat matches direct Sum - Union",
        );

        // Part B: Sloped surface dz(lx, ly) = 2*lx - ly - 20 crossing zero inside the triple
        // intersection T = [10, 20] x [10, 20].
        // Analytical values on T: cut(T) = 250/3 BCM, fill(T) = 1750/3 BCM, net(T) = -500 BCM.
        // Thus raw_pairwise_sum - total_difference == (cut(T), fill(T), net(T)) exactly.
        let top_slope = make_shifted_grid(origin, 6.0, 6.0, 6, 6, |lx, ly| 2.0 * lx - ly);
        let bot_slope = make_shifted_grid(origin, 7.5, 7.5, 5, 5, |_, _| 20.0);

        let sum_slope = compute_tin_volume_overlaps(&top_slope, &bot_slope, &polys).unwrap();
        let per_slope: Vec<TinVolumeResult> = polys
            .iter()
            .map(|p| {
                compute_tin_volume(&top_slope, &bot_slope, Some(std::slice::from_ref(p))).unwrap()
            })
            .collect();
        let union_slope = compute_tin_volume(&top_slope, &bot_slope, Some(&polys)).unwrap();

        let sum_cut: f64 = per_slope.iter().map(|r| r.cut_volume_bcm).sum();
        let sum_fill: f64 = per_slope.iter().map(|r| r.fill_volume_bcm).sum();
        let sum_net: f64 = per_slope.iter().map(|r| r.net_volume_bcm).sum();

        assert_close(
            sum_slope.total_difference.cut_volume_bcm,
            sum_cut - union_slope.cut_volume_bcm,
            "3-poly sloped cut == Sum - Union",
        );
        assert_close(
            sum_slope.total_difference.fill_volume_bcm,
            sum_fill - union_slope.fill_volume_bcm,
            "3-poly sloped fill == Sum - Union",
        );
        assert_close(
            sum_slope.total_difference.net_volume_bcm,
            sum_net - union_slope.net_volume_bcm,
            "3-poly sloped net == Sum - Union",
        );

        let raw_slope_cut: f64 = sum_slope.pairs.iter().map(|p| p.cut_volume_bcm).sum();
        let raw_slope_fill: f64 = sum_slope.pairs.iter().map(|p| p.fill_volume_bcm).sum();
        let raw_slope_net: f64 = sum_slope.pairs.iter().map(|p| p.net_volume_bcm).sum();
        assert_close(
            raw_slope_cut - sum_slope.total_difference.cut_volume_bcm,
            250.0 / 3.0,
            "3-poly sloped raw - total cut == cut(T)",
        );
        assert_close(
            raw_slope_fill - sum_slope.total_difference.fill_volume_bcm,
            1750.0 / 3.0,
            "3-poly sloped raw - total fill == fill(T)",
        );
        assert_close(
            raw_slope_net - sum_slope.total_difference.net_volume_bcm,
            -500.0,
            "3-poly sloped raw - total net == net(T)",
        );
    }

    #[test]
    fn overlap_edge_cases_holes_components_utm_invariance_determinism_and_errors() {
        let origin = Vec3::new(540_000.0, 9_620_000.0, 50.0);
        let top = make_shifted_grid(origin, 10.0, 10.0, 10, 10, |lx, ly| {
            30.0 + 0.1 * lx - 0.05 * ly
        });
        let bot = make_shifted_grid(origin, 10.0, 10.0, 10, 10, |lx, ly| {
            25.0 - 0.05 * lx + 0.08 * ly
        });

        // 1) Disjoint, edge-touching, and corner-touching polygons => empty pairs, exact 0.0.
        let r0 = make_rect(origin.x, origin.y, 0.0, 0.0, 10.0, 10.0);
        let r_edge = make_rect(origin.x, origin.y, 10.0, 0.0, 20.0, 10.0);
        let r_corner = make_rect(origin.x, origin.y, 20.0, 10.0, 30.0, 20.0);
        let r_disjoint = make_rect(origin.x, origin.y, 50.0, 50.0, 60.0, 60.0);
        let no_ov = compute_tin_volume_overlaps(
            &top,
            &bot,
            &[r0.clone(), r_edge, r_corner, r_disjoint.clone()],
        )
        .unwrap();
        assert!(no_ov.pairs.is_empty());
        assert_eq!(no_ov.total_difference, TinVolumeOverlapTotal::default());

        let zero_pair = compute_tin_volume_overlap_pair(&top, &bot, &r0, &r_disjoint).unwrap();
        assert_eq!(zero_pair.overlap_area_m2, 0.0);
        assert_eq!(zero_pair.cut_volume_bcm, 0.0);
        assert_eq!(zero_pair.fill_volume_bcm, 0.0);
        assert_eq!(zero_pair.net_volume_bcm, 0.0);

        // 2) Polygon with hole: inner polygon inside hole has 0 overlap; crossing polygon excludes hole.
        let flat_top = make_shifted_grid(origin, 20.0, 20.0, 5, 5, |_, _| 15.0);
        let flat_bot = make_shifted_grid(origin, 20.0, 20.0, 5, 5, |_, _| 10.0);
        let donut = BoundaryPolygon {
            exterior: vec![
                Vec2::new(origin.x, origin.y),
                Vec2::new(origin.x + 40.0, origin.y),
                Vec2::new(origin.x + 40.0, origin.y + 40.0),
                Vec2::new(origin.x, origin.y + 40.0),
            ],
            holes: vec![vec![
                Vec2::new(origin.x + 10.0, origin.y + 10.0),
                Vec2::new(origin.x + 10.0, origin.y + 30.0),
                Vec2::new(origin.x + 30.0, origin.y + 30.0),
                Vec2::new(origin.x + 30.0, origin.y + 10.0),
            ]],
        };
        let inside_hole = make_rect(origin.x, origin.y, 12.0, 12.0, 28.0, 28.0);
        let hole_pair =
            compute_tin_volume_overlap_pair(&flat_top, &flat_bot, &donut, &inside_hole).unwrap();
        assert_eq!(hole_pair.overlap_area_m2, 0.0);
        assert_eq!(hole_pair.cut_volume_bcm, 0.0);

        // Strip [20, 40] x [10, 30] (area 400): half is inside hole [20, 30]x[10, 30] (200),
        // half is solid ring [30, 40]x[10, 30] (200) => volume = 200 * 5 = 1000 BCM.
        let crosses_ring = make_rect(origin.x, origin.y, 20.0, 10.0, 40.0, 30.0);
        let ring_pair =
            compute_tin_volume_overlap_pair(&flat_top, &flat_bot, &donut, &crosses_ring).unwrap();
        assert_close(ring_pair.overlap_area_m2, 200.0, "donut overlap area");
        assert_close(ring_pair.cut_volume_bcm, 1000.0, "donut overlap cut");

        // 3) Multiple disconnected components + non-overlapping bystander + outside-TIN overlap.
        let c1_a = make_rect(origin.x, origin.y, 0.0, 0.0, 20.0, 10.0);
        let c1_b = make_rect(origin.x, origin.y, 10.0, 0.0, 30.0, 10.0); // overlap 100 m^2, 500 BCM
        let bystander = make_rect(origin.x, origin.y, 40.0, 0.0, 50.0, 10.0);
        let c2_a = make_rect(origin.x, origin.y, 60.0, 60.0, 80.0, 80.0);
        let c2_b = make_rect(origin.x, origin.y, 70.0, 70.0, 90.0, 90.0); // overlap 100 m^2, 500 BCM
        let multi =
            compute_tin_volume_overlaps(&flat_top, &flat_bot, &[c1_a, c1_b, bystander, c2_a, c2_b])
                .unwrap();
        assert_eq!(multi.pairs.len(), 2);
        assert_eq!((multi.pairs[0].index_a, multi.pairs[0].index_b), (0, 1));
        assert_eq!((multi.pairs[1].index_a, multi.pairs[1].index_b), (3, 4));
        assert_close(
            multi.total_difference.excess_area_m2,
            200.0,
            "multi-comp excess area",
        );
        assert_close(
            multi.total_difference.cut_volume_bcm,
            1000.0,
            "multi-comp cut",
        );

        // Overlap completely outside TIN footprint => uncovered_area_m2 == overlap_area_m2, vol == 0.
        let out_a = make_rect(origin.x, origin.y, 200.0, 200.0, 220.0, 220.0);
        let out_b = make_rect(origin.x, origin.y, 210.0, 200.0, 230.0, 220.0);
        let out_pair =
            compute_tin_volume_overlap_pair(&flat_top, &flat_bot, &out_a, &out_b).unwrap();
        assert_close(out_pair.overlap_area_m2, 200.0, "outside TIN overlap area");
        assert_close(out_pair.uncovered_area_m2, 200.0, "outside TIN uncovered");
        assert_eq!(out_pair.covered_area_m2, 0.0);
        assert_eq!(out_pair.cut_volume_bcm, 0.0);

        // 4) UTM translation invariance & bit-exact determinism.
        let top_local = make_shifted_grid(Vec3::ZERO, 10.0, 10.0, 10, 10, |lx, ly| {
            30.0 + 0.1 * lx - 0.05 * ly
        });
        let bot_local = make_shifted_grid(Vec3::ZERO, 10.0, 10.0, 10, 10, |lx, ly| {
            25.0 - 0.05 * lx + 0.08 * ly
        });
        let p_local = [
            make_rect(0.0, 0.0, 10.0, 10.0, 50.0, 50.0),
            make_rect(0.0, 0.0, 30.0, 10.0, 70.0, 50.0),
            make_rect(0.0, 0.0, 30.0, 30.0, 70.0, 70.0),
        ];
        let p_utm = [
            make_rect(origin.x, origin.y, 10.0, 10.0, 50.0, 50.0),
            make_rect(origin.x, origin.y, 30.0, 10.0, 70.0, 50.0),
            make_rect(origin.x, origin.y, 30.0, 30.0, 70.0, 70.0),
        ];
        let res_local = compute_tin_volume_overlaps(&top_local, &bot_local, &p_local).unwrap();
        let res_utm = compute_tin_volume_overlaps(&top, &bot, &p_utm).unwrap();
        assert_close(
            res_utm.total_difference.cut_volume_bcm,
            res_local.total_difference.cut_volume_bcm,
            "UTM invariance cut",
        );
        assert_close(
            res_utm.total_difference.fill_volume_bcm,
            res_local.total_difference.fill_volume_bcm,
            "UTM invariance fill",
        );
        assert_close(
            res_utm.total_difference.net_volume_bcm,
            res_local.total_difference.net_volume_bcm,
            "UTM invariance net",
        );
        for _ in 0..4 {
            let again = compute_tin_volume_overlaps(&top, &bot, &p_utm).unwrap();
            assert_eq!(
                again.total_difference.cut_volume_bcm.to_bits(),
                res_utm.total_difference.cut_volume_bcm.to_bits()
            );
            assert_eq!(
                again.total_difference.fill_volume_bcm.to_bits(),
                res_utm.total_difference.fill_volume_bcm.to_bits()
            );
        }

        // 5) Error handling: empty TIN and invalid polygons.
        let empty_tin = TinMesh {
            vertices: Vec::new(),
            triangles: Vec::new(),
            aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
            breakline_edges: Vec::new(),
        };
        assert!(matches!(
            compute_tin_volume_overlaps(&empty_tin, &bot, &p_utm),
            Err(GeomError::EmptyInput)
        ));
        let invalid_poly = BoundaryPolygon {
            exterior: vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)],
            holes: Vec::new(),
        };
        assert!(matches!(
            compute_tin_volume_overlaps(&top, &bot, &[invalid_poly]),
            Err(GeomError::InvalidBoundaryPolygon(_))
        ));
        let nan_poly = BoundaryPolygon {
            exterior: vec![
                Vec2::new(f64::NAN, 0.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(0.0, 1.0),
            ],
            holes: Vec::new(),
        };
        assert!(matches!(
            compute_tin_volume_overlap_pair(&top, &bot, &r0, &nan_poly),
            Err(GeomError::NonFiniteCoordinate(_, _, _))
        ));
    }
}
