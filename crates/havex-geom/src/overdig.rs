use crate::bvh::FlatBvh;
use crate::convex_clip::{
    clip_convex_by_convex_local, integrate_linear_prism_volume, polygon_area_2d_local,
    split_convex_by_linear_threshold, PlaneZ, StackPoly2D,
};
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec3};
use crate::primitives::BoundaryPolygon;
use crate::tin::TinMesh;
use crate::volume::{
    aabb2_intersection, build_boundary_mask, triangle_aabb2, BoundaryMask, NeumaierSum,
    COPLANAR_DZ_EPS,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Exact analytical Overdig / On-Grade / Underdig result (`DEC-007`).
///
/// Sign convention: `dz = Z_actual - Z_design`.
/// - Overdig: `dz < -tolerance` (actual dug deeper than design).
/// - On-Grade: `|dz| <= tolerance`.
/// - Underdig: `dz > +tolerance` (actual sits above design).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct OverdigGeomResult {
    pub tolerance_m: f64,
    pub overdig_area_m2: f64,
    pub overdig_volume_bcm: f64,
    pub overdig_excess_beyond_tol_bcm: f64,
    pub on_grade_area_m2: f64,
    pub on_grade_net_volume_bcm: f64,
    pub underdig_area_m2: f64,
    pub underdig_volume_bcm: f64,
    pub underdig_excess_beyond_tol_bcm: f64,
    pub covered_area_m2: f64,
    pub boundary_area_m2: Option<f64>,
    pub uncovered_area_m2: f64,
    pub min_dz_m: Option<f64>,
    pub max_dz_m: Option<f64>,
    pub mean_dz_m: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
struct OverdigTriAccum {
    overdig_area: f64,
    overdig_vol: f64,
    overdig_excess: f64,
    on_grade_area: f64,
    on_grade_net_vol: f64,
    underdig_area: f64,
    underdig_vol: f64,
    underdig_excess: f64,
    signed_vol: f64,
    min_dz: f64,
    max_dz: f64,
    has_samples: bool,
}

impl Default for OverdigTriAccum {
    fn default() -> Self {
        Self {
            overdig_area: 0.0,
            overdig_vol: 0.0,
            overdig_excess: 0.0,
            on_grade_area: 0.0,
            on_grade_net_vol: 0.0,
            underdig_area: 0.0,
            underdig_vol: 0.0,
            underdig_excess: 0.0,
            signed_vol: 0.0,
            min_dz: f64::INFINITY,
            max_dz: f64::NEG_INFINITY,
            has_samples: false,
        }
    }
}

#[inline]
fn accumulate_overdig_poly(
    poly: &StackPoly2D,
    dz_field: PlaneZ,
    tolerance: f64,
    acc: &mut OverdigTriAccum,
) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return;
    }

    let mut local_min = f64::INFINITY;
    let mut local_max = f64::NEG_INFINITY;
    for &p in pts {
        let v = dz_field.eval(p);
        if v < local_min {
            local_min = v;
        }
        if v > local_max {
            local_max = v;
        }
    }
    acc.has_samples = true;
    if local_min < acc.min_dz {
        acc.min_dz = local_min;
    }
    if local_max > acc.max_dz {
        acc.max_dz = local_max;
    }

    acc.signed_vol += integrate_linear_prism_volume(poly, dz_field);

    // Coplanar / completely inside tolerance fast-path.
    if local_min >= -tolerance - COPLANAR_DZ_EPS && local_max <= tolerance + COPLANAR_DZ_EPS {
        let area = polygon_area_2d_local(poly);
        let net_vol = if local_min.abs() <= COPLANAR_DZ_EPS && local_max.abs() <= COPLANAR_DZ_EPS {
            0.0
        } else {
            integrate_linear_prism_volume(poly, dz_field)
        };
        acc.on_grade_area += area;
        acc.on_grade_net_vol += net_vol;
        return;
    }

    // Analytically split at `dz = -tolerance`, then at `dz = +tolerance`.
    let (ge_neg_tau, overdig_poly) = split_convex_by_linear_threshold(poly, dz_field, -tolerance);

    if !overdig_poly.is_empty() {
        let area = polygon_area_2d_local(&overdig_poly);
        let vol = (-integrate_linear_prism_volume(&overdig_poly, dz_field)).max(0.0);
        let excess = (vol - tolerance * area).max(0.0);
        acc.overdig_area += area;
        acc.overdig_vol += vol;
        acc.overdig_excess += excess;
    }

    if !ge_neg_tau.is_empty() {
        let (underdig_poly, on_grade_poly) =
            split_convex_by_linear_threshold(&ge_neg_tau, dz_field, tolerance);
        if !on_grade_poly.is_empty() {
            acc.on_grade_area += polygon_area_2d_local(&on_grade_poly);
            acc.on_grade_net_vol += integrate_linear_prism_volume(&on_grade_poly, dz_field);
        }
        if !underdig_poly.is_empty() {
            let area = polygon_area_2d_local(&underdig_poly);
            let vol = integrate_linear_prism_volume(&underdig_poly, dz_field).max(0.0);
            let excess = (vol - tolerance * area).max(0.0);
            acc.underdig_area += area;
            acc.underdig_vol += vol;
            acc.underdig_excess += excess;
        }
    }
}

/// Compute exact analytical Overdig / On-Grade / Underdig areas, volumes, excess volumes beyond
/// tolerance, and area-weighted deviation statistics between `actual` and `design` TIN surfaces.
///
/// Sign convention (`DEC-007`): `dz = Z_actual - Z_design`.
pub fn compute_overdig_underdig(
    actual: &TinMesh,
    design: &TinMesh,
    tolerance: f64,
    boundaries: Option<&[BoundaryPolygon]>,
) -> Result<OverdigGeomResult, GeomError> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(GeomError::InvalidTolerance(tolerance));
    }
    if actual.triangles.is_empty() || design.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }

    let boundary_mask: Option<BoundaryMask> = match boundaries {
        Some(polys) => Some(build_boundary_mask(polys)?),
        None => None,
    };

    let actual_aabb_xy = actual.aabb.xy();
    let design_aabb_xy = design.aabb.xy();

    let overlap_exists = actual_aabb_xy.intersects(design_aabb_xy)
        && boundary_mask
            .as_ref()
            .is_none_or(|m| m.aabb.intersects(actual_aabb_xy) && m.aabb.intersects(design_aabb_xy));

    if !overlap_exists {
        let (boundary_area_m2, uncovered_area_m2) = match &boundary_mask {
            Some(mask) => (Some(mask.total_area_m2), mask.total_area_m2),
            None => (None, actual.area_2d()),
        };
        return Ok(OverdigGeomResult {
            tolerance_m: tolerance,
            boundary_area_m2,
            uncovered_area_m2,
            ..OverdigGeomResult::default()
        });
    }

    let design_bvh = FlatBvh::build(design);

    // Parallel per-triangle evaluation collected in deterministic triangle index order.
    let per_tri: Vec<OverdigTriAccum> = (0..actual.triangles.len())
        .into_par_iter()
        .map_init(
            || (Vec::<u32>::with_capacity(32), Vec::<u32>::with_capacity(16)),
            |(des_cands, bnd_cands), ti| {
                let mut acc = OverdigTriAccum::default();
                let &[i0, i1, i2] = &actual.triangles[ti];
                let (Some(a0), Some(a1), Some(a2)) = (
                    actual.vertex_vec3(i0),
                    actual.vertex_vec3(i1),
                    actual.vertex_vec3(i2),
                ) else {
                    return acc;
                };

                let tri_act_bb = triangle_aabb2(a0.xy(), a1.xy(), a2.xy());
                if !tri_act_bb.intersects(design_aabb_xy) {
                    return acc;
                }
                if let Some(mask) = &boundary_mask {
                    if !tri_act_bb.intersects(mask.aabb) {
                        return acc;
                    }
                }

                des_cands.clear();
                design_bvh.query_aabb_2d(tri_act_bb, des_cands);
                if des_cands.is_empty() {
                    return acc;
                }

                let frame = LocalFrame::new(a0);
                let al0 = Vec3::ZERO;
                let al1 = frame.to_local(a1);
                let al2 = frame.to_local(a2);
                let Some(plane_actual) = PlaneZ::from_triangle_local(al0, al1, al2) else {
                    return acc;
                };
                let act_poly = StackPoly2D::from_triangle(al0.xy(), al1.xy(), al2.xy());

                for &di in des_cands.iter() {
                    let Some(&[j0, j1, j2]) = design.triangles.get(di as usize) else {
                        continue;
                    };
                    let (Some(d0), Some(d1), Some(d2)) = (
                        design.vertex_vec3(j0),
                        design.vertex_vec3(j1),
                        design.vertex_vec3(j2),
                    ) else {
                        continue;
                    };

                    let tri_des_bb = triangle_aabb2(d0.xy(), d1.xy(), d2.xy());
                    let Some(pair_bb) = aabb2_intersection(tri_act_bb, tri_des_bb) else {
                        continue;
                    };
                    if let Some(mask) = &boundary_mask {
                        if !pair_bb.intersects(mask.aabb) {
                            continue;
                        }
                    }

                    let dl0 = frame.to_local(d0);
                    let dl1 = frame.to_local(d1);
                    let dl2 = frame.to_local(d2);
                    let Some(plane_design) = PlaneZ::from_triangle_local(dl0, dl1, dl2) else {
                        continue;
                    };

                    let des_poly = StackPoly2D::from_triangle(dl0.xy(), dl1.xy(), dl2.xy());
                    let overlap = clip_convex_by_convex_local(&act_poly, &des_poly);
                    if overlap.is_empty() {
                        continue;
                    }

                    // Mandatory sign convention: dz = Z_actual - Z_design.
                    let dz_field = plane_actual.sub(&plane_design);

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
                                accumulate_overdig_poly(&clipped, dz_field, tolerance, &mut acc);
                            }
                        }
                    } else {
                        accumulate_overdig_poly(&overlap, dz_field, tolerance, &mut acc);
                    }
                }

                acc
            },
        )
        .collect();

    // Deterministic sequential Neumaier compensated summation.
    let mut overdig_area = NeumaierSum::default();
    let mut overdig_vol = NeumaierSum::default();
    let mut overdig_excess = NeumaierSum::default();
    let mut on_grade_area = NeumaierSum::default();
    let mut on_grade_net_vol = NeumaierSum::default();
    let mut underdig_area = NeumaierSum::default();
    let mut underdig_vol = NeumaierSum::default();
    let mut underdig_excess = NeumaierSum::default();
    let mut signed_vol = NeumaierSum::default();
    let mut min_dz = f64::INFINITY;
    let mut max_dz = f64::NEG_INFINITY;
    let mut has_samples = false;

    for acc in per_tri {
        overdig_area.add(acc.overdig_area);
        overdig_vol.add(acc.overdig_vol);
        overdig_excess.add(acc.overdig_excess);
        on_grade_area.add(acc.on_grade_area);
        on_grade_net_vol.add(acc.on_grade_net_vol);
        underdig_area.add(acc.underdig_area);
        underdig_vol.add(acc.underdig_vol);
        underdig_excess.add(acc.underdig_excess);
        signed_vol.add(acc.signed_vol);
        if acc.has_samples {
            has_samples = true;
            if acc.min_dz < min_dz {
                min_dz = acc.min_dz;
            }
            if acc.max_dz > max_dz {
                max_dz = acc.max_dz;
            }
        }
    }

    let overdig_area_m2 = overdig_area.total();
    let on_grade_area_m2 = on_grade_area.total();
    let underdig_area_m2 = underdig_area.total();
    let covered_area_m2 = overdig_area_m2 + on_grade_area_m2 + underdig_area_m2;

    let (boundary_area_m2, uncovered_area_m2) = match &boundary_mask {
        Some(mask) => (
            Some(mask.total_area_m2),
            (mask.total_area_m2 - covered_area_m2).max(0.0),
        ),
        None => (None, (actual.area_2d() - covered_area_m2).max(0.0)),
    };

    let (min_dz_m, max_dz_m, mean_dz_m) = if has_samples && covered_area_m2 > 0.0 {
        (
            Some(min_dz),
            Some(max_dz),
            Some(signed_vol.total() / covered_area_m2),
        )
    } else {
        (None, None, None)
    };

    Ok(OverdigGeomResult {
        tolerance_m: tolerance,
        overdig_area_m2,
        overdig_volume_bcm: overdig_vol.total(),
        overdig_excess_beyond_tol_bcm: overdig_excess.total(),
        on_grade_area_m2,
        on_grade_net_volume_bcm: on_grade_net_vol.total(),
        underdig_area_m2,
        underdig_volume_bcm: underdig_vol.total(),
        underdig_excess_beyond_tol_bcm: underdig_excess.total(),
        covered_area_m2,
        boundary_area_m2,
        uncovered_area_m2,
        min_dz_m,
        max_dz_m,
        mean_dz_m,
    })
}
