use crate::aabb::Aabb2;
use crate::bvh::FlatBvh;
use crate::convex_clip::{
    area_plane_in_z_slice, clip_convex_by_convex_local, field_min_max,
    integrate_linear_prism_volume, integrate_prism_in_z_slice, polygon_area_2d_local,
    split_convex_by_linear_threshold, PlaneZ, StackPoly2D, STACK_POLY_CAP,
};
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec3};
use crate::primitives::BoundaryPolygon;
use crate::tin::TinMesh;
use crate::volume::{
    aabb2_intersection, build_boundary_mask, triangle_aabb2, validate_elevation_slices,
    BoundaryMask, ElevationSlice, NeumaierSum, COPLANAR_DZ_EPS,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Threshold (meters) above which vertical seam overlap or seam inversion triggers clamping & warnings.
pub const SEAM_ANOMALY_EPS: f64 = 1e-9;

/// Minimum coal tonnage (MT) required to compute a finite Stripping Ratio (`BCM/ton`).
pub const SR_MIN_COAL_TON: f64 = 1e-12;

/// Input specification for a single coal seam (ordered top-to-bottom stratigraphically).
#[derive(Debug, Clone, Copy)]
pub struct SeamInput<'a> {
    pub name: &'a str,
    pub roof: &'a TinMesh,
    pub floor: &'a TinMesh,
    pub sg: f64,
    pub recovery: f64,
    pub cot: f64,
}

/// Severity level for engineering warnings emitted during multi-seam evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeamWarningSeverity {
    Warning,
    HardWarning,
}

/// Engineering warning produced by multi-seam stratigraphic validation (`DEC-008`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeamWarning {
    pub severity: SeamWarningSeverity,
    pub code: String,
    pub seam_name: String,
    pub message: String,
    pub affected_area_m2: f64,
}

/// Analytical geometry metrics for a single coal seam within the active cut footprint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeamGeomResult {
    pub name: String,
    pub sg: f64,
    pub recovery: f64,
    pub cot: f64,
    pub coal_volume_bcm: f64,
    pub coal_tonnage_mt: f64,
    pub coal_area_m2: f64,
    pub below_cot_volume_bcm: f64,
    pub below_cot_area_m2: f64,
    pub seam_covered_area_m2: f64,
    pub seam_uncovered_area_m2: f64,
    pub inverted_area_m2: f64,
    pub overlap_clamped_area_m2: f64,
}

/// Complete analytical Multi-Seam Stripping Ratio result (`DEC-007`, `DEC-008`, `DEC-011`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSeamGeomResult {
    /// Pure cut volume (`Z_topo > Z_base`), never net volume (`DEC-007`).
    pub total_excavation_bcm: f64,
    pub total_coal_bcm: f64,
    pub total_coal_ton: f64,
    pub waste_bcm: f64,
    /// `Some(waste_bcm / total_coal_ton)` when `total_coal_ton > 1e-12`, else `None` (`"N/A"`).
    pub stripping_ratio: Option<f64>,
    pub global_covered_area_m2: f64,
    pub cut_footprint_area_m2: f64,
    pub boundary_area_m2: Option<f64>,
    pub global_uncovered_area_m2: f64,
    pub seams: Vec<SeamGeomResult>,
    pub warnings: Vec<SeamWarning>,
}

/// Per-elevation-slice analytical Multi-Seam Stripping Ratio result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElevationMultiSeamResult {
    pub slice: ElevationSlice,
    pub result: MultiSeamGeomResult,
}

struct PreparedSeam<'a> {
    input: SeamInput<'a>,
    roof_bvh: FlatBvh,
    floor_bvh: FlatBvh,
    overlap_aabb_xy: Option<Aabb2>,
}

#[derive(Debug, Clone, Copy, Default)]
struct SeamTriAccum {
    coal_vol: f64,
    coal_area: f64,
    below_cot_vol: f64,
    below_cot_area: f64,
    seam_covered_area: f64,
    inverted_area: f64,
    overlap_clamped_area: f64,
}

#[derive(Debug, Clone)]
struct MultiSeamTriAccum {
    excavation_vol: f64,
    cut_footprint_area: f64,
    global_covered_area: f64,
    seams: Vec<SeamTriAccum>,
}

impl MultiSeamTriAccum {
    fn new(seam_count: usize) -> Self {
        Self {
            excavation_vol: 0.0,
            cut_footprint_area: 0.0,
            global_covered_area: 0.0,
            seams: vec![SeamTriAccum::default(); seam_count],
        }
    }
}

struct WorkerScratch {
    base_cands: Vec<u32>,
    bnd_cands: Vec<u32>,
    roof_cands: Vec<u32>,
    floor_cands: Vec<u32>,
    active_pieces: Vec<(StackPoly2D, PlaneZ)>,
    next_remaining: Vec<(StackPoly2D, PlaneZ)>,
    done_pieces: Vec<(StackPoly2D, PlaneZ)>,
}

impl WorkerScratch {
    fn new() -> Self {
        Self {
            base_cands: Vec::with_capacity(32),
            bnd_cands: Vec::with_capacity(16),
            roof_cands: Vec::with_capacity(16),
            floor_cands: Vec::with_capacity(16),
            active_pieces: Vec::with_capacity(16),
            next_remaining: Vec::with_capacity(16),
            done_pieces: Vec::with_capacity(16),
        }
    }
}

#[inline]
fn poly_aabb2_local(poly: &StackPoly2D) -> Option<Aabb2> {
    let pts = poly.as_slice();
    let &first = pts.first()?;
    let mut bb = Aabb2::new(first, first);
    for &p in &pts[1..] {
        bb.expand_point(p);
    }
    Some(bb)
}

#[inline]
fn poly_world_aabb2(poly: &StackPoly2D, frame: LocalFrame) -> Option<Aabb2> {
    let local_bb = poly_aabb2_local(poly)?;
    Some(Aabb2::new(
        frame.to_world_2d(local_bb.min),
        frame.to_world_2d(local_bb.max),
    ))
}

/// Analytically clamp a linear `plane` to `[lower, upper]` over `poly`, returning up to 3
/// convex pieces on the stack (zero heap allocation).
#[inline]
fn clamp_plane_to_interval(
    poly: &StackPoly2D,
    plane: PlaneZ,
    lower: PlaneZ,
    upper: PlaneZ,
) -> ([(StackPoly2D, PlaneZ); 3], usize) {
    let mut out = [(StackPoly2D::new(), plane); 3];
    let mut count = 0usize;

    let diff_upper = plane.sub(&upper);
    let (u_min, u_max) = field_min_max(poly, diff_upper);

    if u_min >= 0.0 {
        out[0] = (*poly, upper);
        return (out, 1);
    }

    let le_upper = if u_max <= 0.0 {
        *poly
    } else {
        let (above, below) = split_convex_by_linear_threshold(poly, diff_upper, 0.0);
        if !above.is_empty() {
            out[count] = (above, upper);
            count += 1;
        }
        below
    };

    if le_upper.is_empty() {
        return (out, count);
    }

    let diff_lower = plane.sub(&lower);
    let (l_min, l_max) = field_min_max(&le_upper, diff_lower);

    if l_min >= 0.0 {
        out[count] = (le_upper, plane);
        count += 1;
    } else if l_max <= 0.0 {
        out[count] = (le_upper, lower);
        count += 1;
    } else {
        let (above, below) = split_convex_by_linear_threshold(&le_upper, diff_lower, 0.0);
        if !above.is_empty() {
            out[count] = (above, plane);
            count += 1;
        }
        if !below.is_empty() {
            out[count] = (below, lower);
            count += 1;
        }
    }

    (out, count)
}

/// Analytically clamp a linear `plane` to `<= upper` over `poly`, returning up to 2 stack pieces.
#[inline]
fn clamp_plane_upper(
    poly: &StackPoly2D,
    plane: PlaneZ,
    upper: PlaneZ,
) -> ([(StackPoly2D, PlaneZ); 2], usize) {
    let mut out = [(StackPoly2D::new(), plane); 2];
    let diff = plane.sub(&upper);
    let (min_v, max_v) = field_min_max(poly, diff);
    if max_v <= 0.0 {
        out[0] = (*poly, plane);
        return (out, 1);
    }
    if min_v >= 0.0 {
        out[0] = (*poly, upper);
        return (out, 1);
    }
    let (above, below) = split_convex_by_linear_threshold(poly, diff, 0.0);
    let mut count = 0usize;
    if !above.is_empty() {
        out[count] = (above, upper);
        count += 1;
    }
    if !below.is_empty() {
        out[count] = (below, plane);
        count += 1;
    }
    (out, count)
}

/// Push a polygon into a piece list, fan-triangulating if it approaches `STACK_POLY_CAP`
/// so subsequent linear splits can never overflow fixed stack capacity.
#[inline]
fn push_piece_safe(out: &mut Vec<(StackPoly2D, PlaneZ)>, poly: StackPoly2D, ceiling: PlaneZ) {
    if poly.is_empty() {
        return;
    }
    if poly.len() < STACK_POLY_CAP - 2 {
        out.push((poly, ceiling));
    } else {
        let pts = poly.as_slice();
        let p0 = pts[0];
        for k in 1..(pts.len() - 1) {
            let tri = StackPoly2D::from_triangle(p0, pts[k], pts[k + 1]);
            if polygon_area_2d_local(&tri) >= crate::convex_clip::SLIVER_AREA_EPS {
                out.push((tri, ceiling));
            }
        }
    }
}

/// Subtract CCW convex `clip_ccw` from `subject`: pushes disjoint convex pieces of
/// `subject \ clip_ccw` into `out_outside` with `ceiling`, and returns `subject ∩ clip_ccw`.
fn subtract_convex_poly_local(
    subject: &StackPoly2D,
    clip_ccw: &StackPoly2D,
    ceiling: PlaneZ,
    out_outside: &mut Vec<(StackPoly2D, PlaneZ)>,
) -> StackPoly2D {
    let clip_pts = clip_ccw.as_slice();
    if subject.len() < 3 || clip_pts.len() < 3 {
        return StackPoly2D::new();
    }

    let mut rem = *subject;
    let clip_n = clip_pts.len();

    for ci in 0..clip_n {
        if rem.len() < 3 {
            return StackPoly2D::new();
        }
        let a = clip_pts[ci];
        let b = clip_pts[(ci + 1) % clip_n];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        // Signed 2D cross product `(b - a) x (p - a) >= 0` is inside CCW edge `(a, b)`.
        let edge_plane = PlaneZ {
            a: -dy,
            b: dx,
            c: dy * a.x - dx * a.y,
        };
        let (inside, outside) = split_convex_by_linear_threshold(&rem, edge_plane, 0.0);
        if !outside.is_empty() {
            push_piece_safe(out_outside, outside, ceiling);
        }
        rem = inside;
    }

    rem
}

#[inline]
fn evaluate_cot_on_valid(
    valid_poly: &StackPoly2D,
    thickness: PlaneZ,
    z_floor: PlaneZ,
    ceiling: PlaneZ,
    cot: f64,
    seam_acc: &mut SeamTriAccum,
    mut emit_ceiling: Option<&mut Vec<(StackPoly2D, PlaneZ)>>,
) {
    if valid_poly.is_empty() {
        return;
    }
    let (_, max_t) = field_min_max(valid_poly, thickness);
    if max_t <= COPLANAR_DZ_EPS {
        if let Some(out) = emit_ceiling {
            push_piece_safe(out, *valid_poly, ceiling);
        }
        return;
    }

    if cot > 0.0 {
        let (coal_poly, below_poly) = split_convex_by_linear_threshold(valid_poly, thickness, cot);
        if !coal_poly.is_empty() {
            seam_acc.coal_vol += integrate_linear_prism_volume(&coal_poly, thickness).max(0.0);
            seam_acc.coal_area += polygon_area_2d_local(&coal_poly);
            if let Some(out) = emit_ceiling.as_deref_mut() {
                push_piece_safe(out, coal_poly, z_floor);
            }
        }
        if !below_poly.is_empty() {
            seam_acc.below_cot_vol +=
                integrate_linear_prism_volume(&below_poly, thickness).max(0.0);
            seam_acc.below_cot_area += polygon_area_2d_local(&below_poly);
            if let Some(out) = emit_ceiling {
                push_piece_safe(out, below_poly, z_floor);
            }
        }
    } else {
        seam_acc.coal_vol += integrate_linear_prism_volume(valid_poly, thickness).max(0.0);
        seam_acc.coal_area += polygon_area_2d_local(valid_poly);
        if let Some(out) = emit_ceiling {
            push_piece_safe(out, *valid_poly, z_floor);
        }
    }
}

#[inline]
fn evaluate_inverted_and_cot(
    poly: &StackPoly2D,
    z_roof: PlaneZ,
    z_floor: PlaneZ,
    ceiling: PlaneZ,
    cot: f64,
    seam_acc: &mut SeamTriAccum,
    mut emit_ceiling: Option<&mut Vec<(StackPoly2D, PlaneZ)>>,
) {
    if poly.is_empty() {
        return;
    }
    let thickness = z_roof.sub(&z_floor);
    let (min_t, _) = field_min_max(poly, thickness);
    if min_t < -SEAM_ANOMALY_EPS {
        let (valid_poly, inv_poly) = split_convex_by_linear_threshold(poly, thickness, 0.0);
        if !inv_poly.is_empty() {
            seam_acc.inverted_area += polygon_area_2d_local(&inv_poly);
            if let Some(out) = emit_ceiling.as_deref_mut() {
                push_piece_safe(out, inv_poly, ceiling);
            }
        }
        if !valid_poly.is_empty() {
            evaluate_cot_on_valid(
                &valid_poly,
                thickness,
                z_floor,
                ceiling,
                cot,
                seam_acc,
                emit_ceiling,
            );
        }
    } else {
        evaluate_cot_on_valid(
            poly,
            thickness,
            z_floor,
            ceiling,
            cot,
            seam_acc,
            emit_ceiling,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_seam_on_overlap(
    overlap: &StackPoly2D,
    plane_base: PlaneZ,
    plane_topo: PlaneZ,
    ceiling: PlaneZ,
    plane_roof: PlaneZ,
    plane_floor: PlaneZ,
    cot: f64,
    seam_acc: &mut SeamTriAccum,
    mut emit_ceiling: Option<&mut Vec<(StackPoly2D, PlaneZ)>>,
) {
    if overlap.is_empty() {
        return;
    }

    seam_acc.seam_covered_area += polygon_area_2d_local(overlap);

    let (roof_pieces, roof_n) =
        clamp_plane_to_interval(overlap, plane_roof, plane_base, plane_topo);
    for &(r_poly, z_roof) in &roof_pieces[..roof_n] {
        let (floor_pieces, floor_n) =
            clamp_plane_to_interval(&r_poly, plane_floor, plane_base, plane_topo);
        for &(rf_poly, z_floor) in &floor_pieces[..floor_n] {
            let over_diff = z_roof.sub(&ceiling);
            let (_, max_over) = field_min_max(&rf_poly, over_diff);

            if max_over > SEAM_ANOMALY_EPS {
                let (over_poly, ok_poly) =
                    split_convex_by_linear_threshold(&rf_poly, over_diff, 0.0);
                if !ok_poly.is_empty() {
                    let (zf_ok_pieces, zf_ok_n) = clamp_plane_upper(&ok_poly, z_floor, ceiling);
                    for &(p, zf_c) in &zf_ok_pieces[..zf_ok_n] {
                        evaluate_inverted_and_cot(
                            &p,
                            z_roof,
                            zf_c,
                            ceiling,
                            cot,
                            seam_acc,
                            emit_ceiling.as_deref_mut(),
                        );
                    }
                }
                if !over_poly.is_empty() {
                    seam_acc.overlap_clamped_area += polygon_area_2d_local(&over_poly);
                    let (zf_ov_pieces, zf_ov_n) = clamp_plane_upper(&over_poly, z_floor, ceiling);
                    for &(p, zf_c) in &zf_ov_pieces[..zf_ov_n] {
                        evaluate_inverted_and_cot(
                            &p,
                            ceiling,
                            zf_c,
                            ceiling,
                            cot,
                            seam_acc,
                            emit_ceiling.as_deref_mut(),
                        );
                    }
                }
            } else {
                let (zf_pieces, zf_n) = clamp_plane_upper(&rf_poly, z_floor, ceiling);
                for &(p, zf_c) in &zf_pieces[..zf_n] {
                    evaluate_inverted_and_cot(
                        &p,
                        z_roof,
                        zf_c,
                        ceiling,
                        cot,
                        seam_acc,
                        emit_ceiling.as_deref_mut(),
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_cut_polygon(
    cut_poly: &StackPoly2D,
    plane_topo: PlaneZ,
    plane_base: PlaneZ,
    frame: LocalFrame,
    seams: &[PreparedSeam<'_>],
    scratch: &mut WorkerScratch,
    acc: &mut MultiSeamTriAccum,
) {
    let dz_cut = plane_topo.sub(&plane_base);
    let cut_vol = integrate_linear_prism_volume(cut_poly, dz_cut).max(0.0);
    let cut_area = polygon_area_2d_local(cut_poly);
    acc.excavation_vol += cut_vol;
    acc.cut_footprint_area += cut_area;

    if seams.is_empty() {
        return;
    }

    let Some(cut_world_bb) = poly_world_aabb2(cut_poly, frame) else {
        return;
    };

    scratch.active_pieces.clear();
    scratch.active_pieces.push((*cut_poly, plane_topo));

    for (si, seam) in seams.iter().enumerate() {
        let Some(seam_bb) = seam.overlap_aabb_xy else {
            continue;
        };
        if !cut_world_bb.intersects(seam_bb) {
            continue;
        }

        scratch.roof_cands.clear();
        seam.roof_bvh
            .query_aabb_2d(cut_world_bb, &mut scratch.roof_cands);
        if scratch.roof_cands.is_empty() {
            continue;
        }

        scratch.floor_cands.clear();
        seam.floor_bvh
            .query_aabb_2d(cut_world_bb, &mut scratch.floor_cands);
        if scratch.floor_cands.is_empty() {
            continue;
        }

        // Only maintain ceiling partition if any lower seam's AABB intersects this cut polygon.
        let need_lower_ceiling = seams[(si + 1)..].iter().any(|lower| {
            lower
                .overlap_aabb_xy
                .is_some_and(|bb| cut_world_bb.intersects(bb))
        });

        let seam_acc = &mut acc.seams[si];
        let roof_mesh = seam.input.roof;
        let floor_mesh = seam.input.floor;
        let cot = seam.input.cot;

        if !need_lower_ceiling {
            for &ri in &scratch.roof_cands {
                let Some(&[r0, r1, r2]) = roof_mesh.triangles.get(ri as usize) else {
                    continue;
                };
                let (Some(rv0), Some(rv1), Some(rv2)) = (
                    roof_mesh.vertex_vec3(r0),
                    roof_mesh.vertex_vec3(r1),
                    roof_mesh.vertex_vec3(r2),
                ) else {
                    continue;
                };
                let roof_bb = triangle_aabb2(rv0.xy(), rv1.xy(), rv2.xy());
                if !roof_bb.intersects(cut_world_bb) {
                    continue;
                }
                let rl0 = frame.to_local(rv0);
                let rl1 = frame.to_local(rv1);
                let rl2 = frame.to_local(rv2);
                let Some(plane_roof) = PlaneZ::from_triangle_local(rl0, rl1, rl2) else {
                    continue;
                };
                let roof_poly = StackPoly2D::from_triangle(rl0.xy(), rl1.xy(), rl2.xy());

                for &fi in &scratch.floor_cands {
                    let Some(&[f0, f1, f2]) = floor_mesh.triangles.get(fi as usize) else {
                        continue;
                    };
                    let (Some(fv0), Some(fv1), Some(fv2)) = (
                        floor_mesh.vertex_vec3(f0),
                        floor_mesh.vertex_vec3(f1),
                        floor_mesh.vertex_vec3(f2),
                    ) else {
                        continue;
                    };
                    let floor_bb = triangle_aabb2(fv0.xy(), fv1.xy(), fv2.xy());
                    if !floor_bb.intersects(roof_bb) || !floor_bb.intersects(cut_world_bb) {
                        continue;
                    }
                    let fl0 = frame.to_local(fv0);
                    let fl1 = frame.to_local(fv1);
                    let fl2 = frame.to_local(fv2);
                    let Some(plane_floor) = PlaneZ::from_triangle_local(fl0, fl1, fl2) else {
                        continue;
                    };
                    let floor_poly = StackPoly2D::from_triangle(fl0.xy(), fl1.xy(), fl2.xy());
                    let seam_cell = clip_convex_by_convex_local(&roof_poly, &floor_poly);
                    if seam_cell.is_empty() {
                        continue;
                    }
                    let Some(cell_bb) = poly_aabb2_local(&seam_cell) else {
                        continue;
                    };

                    for &(piece_poly, ceiling) in &scratch.active_pieces {
                        if let Some(p_bb) = poly_aabb2_local(&piece_poly) {
                            if !p_bb.intersects(cell_bb) {
                                continue;
                            }
                        }
                        let overlap = clip_convex_by_convex_local(&piece_poly, &seam_cell);
                        if !overlap.is_empty() {
                            evaluate_seam_on_overlap(
                                &overlap,
                                plane_base,
                                plane_topo,
                                ceiling,
                                plane_roof,
                                plane_floor,
                                cot,
                                seam_acc,
                                None,
                            );
                        }
                    }
                }
            }
            continue;
        }

        // Maintain exact disjoint ceiling partition for lower seams.
        scratch.done_pieces.clear();
        for &ri in &scratch.roof_cands {
            if scratch.active_pieces.is_empty() {
                break;
            }
            let Some(&[r0, r1, r2]) = roof_mesh.triangles.get(ri as usize) else {
                continue;
            };
            let (Some(rv0), Some(rv1), Some(rv2)) = (
                roof_mesh.vertex_vec3(r0),
                roof_mesh.vertex_vec3(r1),
                roof_mesh.vertex_vec3(r2),
            ) else {
                continue;
            };
            let roof_bb = triangle_aabb2(rv0.xy(), rv1.xy(), rv2.xy());
            if !roof_bb.intersects(cut_world_bb) {
                continue;
            }
            let rl0 = frame.to_local(rv0);
            let rl1 = frame.to_local(rv1);
            let rl2 = frame.to_local(rv2);
            let Some(plane_roof) = PlaneZ::from_triangle_local(rl0, rl1, rl2) else {
                continue;
            };
            let roof_poly = StackPoly2D::from_triangle(rl0.xy(), rl1.xy(), rl2.xy());

            for &fi in &scratch.floor_cands {
                if scratch.active_pieces.is_empty() {
                    break;
                }
                let Some(&[f0, f1, f2]) = floor_mesh.triangles.get(fi as usize) else {
                    continue;
                };
                let (Some(fv0), Some(fv1), Some(fv2)) = (
                    floor_mesh.vertex_vec3(f0),
                    floor_mesh.vertex_vec3(f1),
                    floor_mesh.vertex_vec3(f2),
                ) else {
                    continue;
                };
                let floor_bb = triangle_aabb2(fv0.xy(), fv1.xy(), fv2.xy());
                if !floor_bb.intersects(roof_bb) || !floor_bb.intersects(cut_world_bb) {
                    continue;
                }
                let fl0 = frame.to_local(fv0);
                let fl1 = frame.to_local(fv1);
                let fl2 = frame.to_local(fv2);
                let Some(plane_floor) = PlaneZ::from_triangle_local(fl0, fl1, fl2) else {
                    continue;
                };
                let floor_poly = StackPoly2D::from_triangle(fl0.xy(), fl1.xy(), fl2.xy());
                let seam_cell = clip_convex_by_convex_local(&roof_poly, &floor_poly);
                if seam_cell.is_empty() {
                    continue;
                }
                let Some(cell_bb) = poly_aabb2_local(&seam_cell) else {
                    continue;
                };

                scratch.next_remaining.clear();
                for &(piece_poly, ceiling) in &scratch.active_pieces {
                    let intersects =
                        poly_aabb2_local(&piece_poly).is_some_and(|p_bb| p_bb.intersects(cell_bb));
                    if !intersects {
                        scratch.next_remaining.push((piece_poly, ceiling));
                        continue;
                    }
                    let overlap = subtract_convex_poly_local(
                        &piece_poly,
                        &seam_cell,
                        ceiling,
                        &mut scratch.next_remaining,
                    );
                    if !overlap.is_empty() {
                        evaluate_seam_on_overlap(
                            &overlap,
                            plane_base,
                            plane_topo,
                            ceiling,
                            plane_roof,
                            plane_floor,
                            cot,
                            seam_acc,
                            Some(&mut scratch.done_pieces),
                        );
                    }
                }
                std::mem::swap(&mut scratch.active_pieces, &mut scratch.next_remaining);
            }
        }

        // Uncovered pieces keep their previous ceiling; covered pieces carry their updated ceiling.
        scratch.active_pieces.append(&mut scratch.done_pieces);
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_global_overlap(
    poly: &StackPoly2D,
    plane_topo: PlaneZ,
    plane_base: PlaneZ,
    frame: LocalFrame,
    seams: &[PreparedSeam<'_>],
    scratch: &mut WorkerScratch,
    acc: &mut MultiSeamTriAccum,
) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return;
    }

    acc.global_covered_area += polygon_area_2d_local(poly);

    let dz_field = plane_topo.sub(&plane_base);
    let is_coplanar = pts
        .iter()
        .all(|&p| dz_field.eval(p).abs() <= COPLANAR_DZ_EPS);
    if is_coplanar {
        return;
    }

    // Pure cut zone only (`Z_topo > Z_base`, DEC-007).
    let (cut_poly, _fill_poly) = split_convex_by_linear_threshold(poly, dz_field, 0.0);
    if !cut_poly.is_empty() {
        process_cut_polygon(
            &cut_poly, plane_topo, plane_base, frame, seams, scratch, acc,
        );
    }
}

/// Compute exact analytical Multi-Seam Stripping Ratio (`BCM/ton`) with `[pit_base, topo]`
/// clamping, vertical overlap protection, inverted-seam clamping, analytical Cut-off Thickness
/// (CoT), and separated global + per-seam uncovered area (`DEC-007`, `DEC-008`, `DEC-011`).
///
/// Seams in `seams` MUST be ordered stratigraphically from **top to bottom**.
pub fn compute_multi_seam_sr(
    topo: &TinMesh,
    pit_base: &TinMesh,
    seams: &[SeamInput<'_>],
    boundaries: Option<&[BoundaryPolygon]>,
) -> Result<MultiSeamGeomResult, GeomError> {
    if topo.triangles.is_empty() || pit_base.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }

    for seam in seams {
        if !seam.sg.is_finite() || seam.sg <= 0.0 {
            return Err(GeomError::InvalidDensity(seam.sg));
        }
        if !seam.recovery.is_finite() || seam.recovery <= 0.0 || seam.recovery > 1.0 {
            return Err(GeomError::InvalidRecovery(seam.recovery));
        }
        if !seam.cot.is_finite() || seam.cot < 0.0 {
            return Err(GeomError::InvalidCutOffThickness(seam.cot));
        }
        if seam.roof.triangles.is_empty() || seam.floor.triangles.is_empty() {
            return Err(GeomError::EmptyInput);
        }
    }

    let boundary_mask: Option<BoundaryMask> = match boundaries {
        Some(polys) => Some(build_boundary_mask(polys)?),
        None => None,
    };

    let topo_aabb_xy = topo.aabb.xy();
    let base_aabb_xy = pit_base.aabb.xy();

    let overlap_exists = topo_aabb_xy.intersects(base_aabb_xy)
        && boundary_mask
            .as_ref()
            .is_none_or(|m| m.aabb.intersects(topo_aabb_xy) && m.aabb.intersects(base_aabb_xy));

    if !overlap_exists {
        let (boundary_area_m2, global_uncovered_area_m2) = match &boundary_mask {
            Some(mask) => (Some(mask.total_area_m2), mask.total_area_m2),
            None => (None, topo.area_2d()),
        };
        let seam_results = seams
            .iter()
            .map(|s| SeamGeomResult {
                name: s.name.to_string(),
                sg: s.sg,
                recovery: s.recovery,
                cot: s.cot,
                coal_volume_bcm: 0.0,
                coal_tonnage_mt: 0.0,
                coal_area_m2: 0.0,
                below_cot_volume_bcm: 0.0,
                below_cot_area_m2: 0.0,
                seam_covered_area_m2: 0.0,
                seam_uncovered_area_m2: 0.0,
                inverted_area_m2: 0.0,
                overlap_clamped_area_m2: 0.0,
            })
            .collect();
        return Ok(MultiSeamGeomResult {
            total_excavation_bcm: 0.0,
            total_coal_bcm: 0.0,
            total_coal_ton: 0.0,
            waste_bcm: 0.0,
            stripping_ratio: None,
            global_covered_area_m2: 0.0,
            cut_footprint_area_m2: 0.0,
            boundary_area_m2,
            global_uncovered_area_m2,
            seams: seam_results,
            warnings: Vec::new(),
        });
    }

    let base_bvh = FlatBvh::build(pit_base);
    let prepared_seams: Vec<PreparedSeam<'_>> = seams
        .iter()
        .map(|&input| {
            let overlap_aabb_xy = aabb2_intersection(input.roof.aabb.xy(), input.floor.aabb.xy());
            PreparedSeam {
                input,
                roof_bvh: FlatBvh::build(input.roof),
                floor_bvh: FlatBvh::build(input.floor),
                overlap_aabb_xy,
            }
        })
        .collect();

    let seam_count = prepared_seams.len();
    const MULTI_SEAM_CHUNK_SIZE: usize = 512;
    let tri_count = topo.triangles.len();
    let num_chunks = tri_count.div_ceil(MULTI_SEAM_CHUNK_SIZE);

    // Parallel fixed-chunk evaluation collected in deterministic chunk order.
    let per_chunk: Vec<MultiSeamTriAccum> = (0..num_chunks)
        .into_par_iter()
        .map_init(WorkerScratch::new, |scratch, chunk_idx| {
            let start = chunk_idx * MULTI_SEAM_CHUNK_SIZE;
            let end = (start + MULTI_SEAM_CHUNK_SIZE).min(tri_count);
            let mut acc = MultiSeamTriAccum::new(seam_count);

            for ti in start..end {
                let &[i0, i1, i2] = &topo.triangles[ti];
                let (Some(a0), Some(a1), Some(a2)) = (
                    topo.vertex_vec3(i0),
                    topo.vertex_vec3(i1),
                    topo.vertex_vec3(i2),
                ) else {
                    continue;
                };

                let tri_topo_bb = triangle_aabb2(a0.xy(), a1.xy(), a2.xy());
                if !tri_topo_bb.intersects(base_aabb_xy) {
                    continue;
                }
                if let Some(mask) = &boundary_mask {
                    if !tri_topo_bb.intersects(mask.aabb) {
                        continue;
                    }
                }

                scratch.base_cands.clear();
                base_bvh.query_aabb_2d(tri_topo_bb, &mut scratch.base_cands);
                if scratch.base_cands.is_empty() {
                    continue;
                }

                let frame = LocalFrame::new(a0);
                let tl0 = Vec3::ZERO;
                let tl1 = frame.to_local(a1);
                let tl2 = frame.to_local(a2);
                let Some(plane_topo) = PlaneZ::from_triangle_local(tl0, tl1, tl2) else {
                    continue;
                };
                let topo_poly = StackPoly2D::from_triangle(tl0.xy(), tl1.xy(), tl2.xy());

                for bi_idx in 0..scratch.base_cands.len() {
                    let bi = scratch.base_cands[bi_idx];
                    let Some(&[j0, j1, j2]) = pit_base.triangles.get(bi as usize) else {
                        continue;
                    };
                    let (Some(b0), Some(b1), Some(b2)) = (
                        pit_base.vertex_vec3(j0),
                        pit_base.vertex_vec3(j1),
                        pit_base.vertex_vec3(j2),
                    ) else {
                        continue;
                    };

                    let tri_base_bb = triangle_aabb2(b0.xy(), b1.xy(), b2.xy());
                    let Some(pair_bb) = aabb2_intersection(tri_topo_bb, tri_base_bb) else {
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
                    let Some(plane_base) = PlaneZ::from_triangle_local(bl0, bl1, bl2) else {
                        continue;
                    };

                    let base_poly = StackPoly2D::from_triangle(bl0.xy(), bl1.xy(), bl2.xy());
                    let overlap = clip_convex_by_convex_local(&topo_poly, &base_poly);
                    if overlap.is_empty() {
                        continue;
                    }

                    if let Some(mask) = &boundary_mask {
                        scratch.bnd_cands.clear();
                        mask.bvh.query_aabb_2d(pair_bb, &mut scratch.bnd_cands);
                        for bk_idx in 0..scratch.bnd_cands.len() {
                            let bk = scratch.bnd_cands[bk_idx];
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
                                handle_global_overlap(
                                    &clipped,
                                    plane_topo,
                                    plane_base,
                                    frame,
                                    &prepared_seams,
                                    scratch,
                                    &mut acc,
                                );
                            }
                        }
                    } else {
                        handle_global_overlap(
                            &overlap,
                            plane_topo,
                            plane_base,
                            frame,
                            &prepared_seams,
                            scratch,
                            &mut acc,
                        );
                    }
                }
            }

            acc
        })
        .collect();

    // Deterministic sequential Neumaier compensated summation.
    let mut total_excav = NeumaierSum::default();
    let mut cut_footprint = NeumaierSum::default();
    let mut global_covered = NeumaierSum::default();

    let mut seam_coal_vol = vec![NeumaierSum::default(); seam_count];
    let mut seam_coal_area = vec![NeumaierSum::default(); seam_count];
    let mut seam_below_cot_vol = vec![NeumaierSum::default(); seam_count];
    let mut seam_below_cot_area = vec![NeumaierSum::default(); seam_count];
    let mut seam_covered = vec![NeumaierSum::default(); seam_count];
    let mut seam_inverted = vec![NeumaierSum::default(); seam_count];
    let mut seam_overlap = vec![NeumaierSum::default(); seam_count];

    for acc in per_chunk {
        total_excav.add(acc.excavation_vol);
        cut_footprint.add(acc.cut_footprint_area);
        global_covered.add(acc.global_covered_area);
        for si in 0..seam_count {
            let s = acc.seams[si];
            seam_coal_vol[si].add(s.coal_vol);
            seam_coal_area[si].add(s.coal_area);
            seam_below_cot_vol[si].add(s.below_cot_vol);
            seam_below_cot_area[si].add(s.below_cot_area);
            seam_covered[si].add(s.seam_covered_area);
            seam_inverted[si].add(s.inverted_area);
            seam_overlap[si].add(s.overlap_clamped_area);
        }
    }

    let total_excavation_bcm = total_excav.total();
    let cut_footprint_area_m2 = cut_footprint.total();
    let global_covered_area_m2 = global_covered.total();

    let (boundary_area_m2, global_uncovered_area_m2) = match &boundary_mask {
        Some(mask) => (
            Some(mask.total_area_m2),
            (mask.total_area_m2 - global_covered_area_m2).max(0.0),
        ),
        None => (None, (topo.area_2d() - global_covered_area_m2).max(0.0)),
    };

    let mut total_coal_bcm_sum = NeumaierSum::default();
    let mut total_coal_ton_sum = NeumaierSum::default();
    let mut seam_results = Vec::with_capacity(seam_count);
    let mut warnings = Vec::new();

    for (si, seam) in seams.iter().enumerate() {
        let coal_volume_bcm = seam_coal_vol[si].total();
        let coal_tonnage_mt = coal_volume_bcm * seam.sg * seam.recovery;
        let coal_area_m2 = seam_coal_area[si].total();
        let below_cot_volume_bcm = seam_below_cot_vol[si].total();
        let below_cot_area_m2 = seam_below_cot_area[si].total();
        let seam_covered_area_m2 = seam_covered[si].total();
        let seam_uncovered_area_m2 = (cut_footprint_area_m2 - seam_covered_area_m2).max(0.0);
        let inverted_area_m2 = seam_inverted[si].total();
        let overlap_clamped_area_m2 = seam_overlap[si].total();

        total_coal_bcm_sum.add(coal_volume_bcm);
        total_coal_ton_sum.add(coal_tonnage_mt);

        if overlap_clamped_area_m2 > 0.0 {
            warnings.push(SeamWarning {
                severity: SeamWarningSeverity::HardWarning,
                code: "SEAM_VERTICAL_OVERLAP".to_string(),
                seam_name: seam.name.to_string(),
                message: format!(
                    "seam '{}' roof exceeded upper seam floor ceiling over {:.3} m^2; clamped to prevent double-counting",
                    seam.name, overlap_clamped_area_m2
                ),
                affected_area_m2: overlap_clamped_area_m2,
            });
        }
        if inverted_area_m2 > 0.0 {
            warnings.push(SeamWarning {
                severity: SeamWarningSeverity::Warning,
                code: "INVERTED_SEAM".to_string(),
                seam_name: seam.name.to_string(),
                message: format!(
                    "seam '{}' has floor above roof (inverted) over {:.3} m^2; thickness clamped to 0.0 m",
                    seam.name, inverted_area_m2
                ),
                affected_area_m2: inverted_area_m2,
            });
        }

        seam_results.push(SeamGeomResult {
            name: seam.name.to_string(),
            sg: seam.sg,
            recovery: seam.recovery,
            cot: seam.cot,
            coal_volume_bcm,
            coal_tonnage_mt,
            coal_area_m2,
            below_cot_volume_bcm,
            below_cot_area_m2,
            seam_covered_area_m2,
            seam_uncovered_area_m2,
            inverted_area_m2,
            overlap_clamped_area_m2,
        });
    }

    let total_coal_bcm = total_coal_bcm_sum.total();
    let total_coal_ton = total_coal_ton_sum.total();
    let waste_bcm = (total_excavation_bcm - total_coal_bcm).max(0.0);
    let stripping_ratio = if total_coal_ton > SR_MIN_COAL_TON {
        Some(waste_bcm / total_coal_ton)
    } else {
        None
    };

    Ok(MultiSeamGeomResult {
        total_excavation_bcm,
        total_coal_bcm,
        total_coal_ton,
        waste_bcm,
        stripping_ratio,
        global_covered_area_m2,
        cut_footprint_area_m2,
        boundary_area_m2,
        global_uncovered_area_m2,
        seams: seam_results,
        warnings,
    })
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn accumulate_coal_prism_by_elevation(
    poly: &StackPoly2D,
    z_floor: PlaneZ,
    z_roof: PlaneZ,
    origin_z: f64,
    slices: &[ElevationSlice],
    seam_idx: usize,
    is_below_cot: bool,
    slice_accs: &mut [MultiSeamTriAccum],
) {
    if poly.is_empty() {
        return;
    }
    let (_, hi_max) = field_min_max(poly, z_roof);
    let (lo_min, _) = field_min_max(poly, z_floor);
    for (ki, slice) in slices.iter().enumerate() {
        let z_min_local = slice.min_z - origin_z;
        let z_max_local = slice.max_z - origin_z;
        if hi_max <= z_min_local + COPLANAR_DZ_EPS || lo_min >= z_max_local - COPLANAR_DZ_EPS {
            continue;
        }
        let (vol, area) = integrate_prism_in_z_slice(
            poly,
            z_floor,
            z_roof,
            z_min_local,
            z_max_local,
            COPLANAR_DZ_EPS,
        );
        let seam_acc = &mut slice_accs[ki].seams[seam_idx];
        if is_below_cot {
            seam_acc.below_cot_vol += vol;
            seam_acc.below_cot_area += area;
        } else {
            seam_acc.coal_vol += vol;
            seam_acc.coal_area += area;
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn evaluate_cot_on_valid_by_elevation(
    valid_poly: &StackPoly2D,
    thickness: PlaneZ,
    z_roof: PlaneZ,
    z_floor: PlaneZ,
    ceiling: PlaneZ,
    cot: f64,
    origin_z: f64,
    slices: &[ElevationSlice],
    seam_idx: usize,
    slice_accs: &mut [MultiSeamTriAccum],
    mut emit_ceiling: Option<&mut Vec<(StackPoly2D, PlaneZ)>>,
) {
    if valid_poly.is_empty() {
        return;
    }
    let (_, max_t) = field_min_max(valid_poly, thickness);
    if max_t <= COPLANAR_DZ_EPS {
        if let Some(out) = emit_ceiling {
            push_piece_safe(out, *valid_poly, ceiling);
        }
        return;
    }

    // CoT is evaluated against FULL seam thickness (before bench clipping) so a seam
    // split across a bench boundary is never falsely discarded as below-CoT.
    if cot > 0.0 {
        let (coal_poly, below_poly) = split_convex_by_linear_threshold(valid_poly, thickness, cot);
        if !coal_poly.is_empty() {
            accumulate_coal_prism_by_elevation(
                &coal_poly, z_floor, z_roof, origin_z, slices, seam_idx, false, slice_accs,
            );
            if let Some(out) = emit_ceiling.as_deref_mut() {
                push_piece_safe(out, coal_poly, z_floor);
            }
        }
        if !below_poly.is_empty() {
            accumulate_coal_prism_by_elevation(
                &below_poly,
                z_floor,
                z_roof,
                origin_z,
                slices,
                seam_idx,
                true,
                slice_accs,
            );
            if let Some(out) = emit_ceiling {
                push_piece_safe(out, below_poly, z_floor);
            }
        }
    } else {
        accumulate_coal_prism_by_elevation(
            valid_poly, z_floor, z_roof, origin_z, slices, seam_idx, false, slice_accs,
        );
        if let Some(out) = emit_ceiling {
            push_piece_safe(out, *valid_poly, z_floor);
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn evaluate_inverted_and_cot_by_elevation(
    poly: &StackPoly2D,
    z_roof: PlaneZ,
    z_floor: PlaneZ,
    ceiling: PlaneZ,
    cot: f64,
    origin_z: f64,
    slices: &[ElevationSlice],
    seam_idx: usize,
    slice_accs: &mut [MultiSeamTriAccum],
    mut emit_ceiling: Option<&mut Vec<(StackPoly2D, PlaneZ)>>,
) {
    if poly.is_empty() {
        return;
    }
    let thickness = z_roof.sub(&z_floor);
    let (min_t, _) = field_min_max(poly, thickness);
    if min_t < -SEAM_ANOMALY_EPS {
        let (valid_poly, inv_poly) = split_convex_by_linear_threshold(poly, thickness, 0.0);
        if !inv_poly.is_empty() {
            let (_, hi_max) = field_min_max(&inv_poly, z_floor);
            let (lo_min, _) = field_min_max(&inv_poly, z_roof);
            for (ki, slice) in slices.iter().enumerate() {
                let z_min_local = slice.min_z - origin_z;
                let z_max_local = slice.max_z - origin_z;
                if hi_max <= z_min_local + COPLANAR_DZ_EPS
                    || lo_min >= z_max_local - COPLANAR_DZ_EPS
                {
                    continue;
                }
                let (_, area) = integrate_prism_in_z_slice(
                    &inv_poly,
                    z_roof,
                    z_floor,
                    z_min_local,
                    z_max_local,
                    COPLANAR_DZ_EPS,
                );
                slice_accs[ki].seams[seam_idx].inverted_area += area;
            }
            if let Some(out) = emit_ceiling.as_deref_mut() {
                push_piece_safe(out, inv_poly, ceiling);
            }
        }
        if !valid_poly.is_empty() {
            evaluate_cot_on_valid_by_elevation(
                &valid_poly,
                thickness,
                z_roof,
                z_floor,
                ceiling,
                cot,
                origin_z,
                slices,
                seam_idx,
                slice_accs,
                emit_ceiling,
            );
        }
    } else {
        evaluate_cot_on_valid_by_elevation(
            poly,
            thickness,
            z_roof,
            z_floor,
            ceiling,
            cot,
            origin_z,
            slices,
            seam_idx,
            slice_accs,
            emit_ceiling,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_seam_on_overlap_by_elevation(
    overlap: &StackPoly2D,
    plane_base: PlaneZ,
    plane_topo: PlaneZ,
    ceiling: PlaneZ,
    plane_roof: PlaneZ,
    plane_floor: PlaneZ,
    cot: f64,
    origin_z: f64,
    slices: &[ElevationSlice],
    seam_idx: usize,
    slice_accs: &mut [MultiSeamTriAccum],
    mut emit_ceiling: Option<&mut Vec<(StackPoly2D, PlaneZ)>>,
) {
    if overlap.is_empty() {
        return;
    }

    // Record per-slice seam coverage consistent with each slice's cut footprint.
    let (_, topo_max) = field_min_max(overlap, plane_topo);
    let (base_min, _) = field_min_max(overlap, plane_base);
    for (ki, slice) in slices.iter().enumerate() {
        let z_min_local = slice.min_z - origin_z;
        let z_max_local = slice.max_z - origin_z;
        if topo_max <= z_min_local + COPLANAR_DZ_EPS || base_min >= z_max_local - COPLANAR_DZ_EPS {
            continue;
        }
        let (_, cov_area) = integrate_prism_in_z_slice(
            overlap,
            plane_base,
            plane_topo,
            z_min_local,
            z_max_local,
            COPLANAR_DZ_EPS,
        );
        slice_accs[ki].seams[seam_idx].seam_covered_area += cov_area;
    }

    let (roof_pieces, roof_n) =
        clamp_plane_to_interval(overlap, plane_roof, plane_base, plane_topo);
    for &(r_poly, z_roof) in &roof_pieces[..roof_n] {
        let (floor_pieces, floor_n) =
            clamp_plane_to_interval(&r_poly, plane_floor, plane_base, plane_topo);
        for &(rf_poly, z_floor) in &floor_pieces[..floor_n] {
            let over_diff = z_roof.sub(&ceiling);
            let (_, max_over) = field_min_max(&rf_poly, over_diff);

            if max_over > SEAM_ANOMALY_EPS {
                let (over_poly, ok_poly) =
                    split_convex_by_linear_threshold(&rf_poly, over_diff, 0.0);
                if !ok_poly.is_empty() {
                    let (zf_ok_pieces, zf_ok_n) = clamp_plane_upper(&ok_poly, z_floor, ceiling);
                    for &(p, zf_c) in &zf_ok_pieces[..zf_ok_n] {
                        evaluate_inverted_and_cot_by_elevation(
                            &p,
                            z_roof,
                            zf_c,
                            ceiling,
                            cot,
                            origin_z,
                            slices,
                            seam_idx,
                            slice_accs,
                            emit_ceiling.as_deref_mut(),
                        );
                    }
                }
                if !over_poly.is_empty() {
                    let (_, ov_hi_max) = field_min_max(&over_poly, z_roof);
                    let (ov_lo_min, _) = field_min_max(&over_poly, ceiling);
                    for (ki, slice) in slices.iter().enumerate() {
                        let z_min_local = slice.min_z - origin_z;
                        let z_max_local = slice.max_z - origin_z;
                        if ov_hi_max <= z_min_local + COPLANAR_DZ_EPS
                            || ov_lo_min >= z_max_local - COPLANAR_DZ_EPS
                        {
                            continue;
                        }
                        let (_, ov_area) = integrate_prism_in_z_slice(
                            &over_poly,
                            ceiling,
                            z_roof,
                            z_min_local,
                            z_max_local,
                            COPLANAR_DZ_EPS,
                        );
                        slice_accs[ki].seams[seam_idx].overlap_clamped_area += ov_area;
                    }
                    let (zf_ov_pieces, zf_ov_n) = clamp_plane_upper(&over_poly, z_floor, ceiling);
                    for &(p, zf_c) in &zf_ov_pieces[..zf_ov_n] {
                        evaluate_inverted_and_cot_by_elevation(
                            &p,
                            ceiling,
                            zf_c,
                            ceiling,
                            cot,
                            origin_z,
                            slices,
                            seam_idx,
                            slice_accs,
                            emit_ceiling.as_deref_mut(),
                        );
                    }
                }
            } else {
                let (zf_pieces, zf_n) = clamp_plane_upper(&rf_poly, z_floor, ceiling);
                for &(p, zf_c) in &zf_pieces[..zf_n] {
                    evaluate_inverted_and_cot_by_elevation(
                        &p,
                        z_roof,
                        zf_c,
                        ceiling,
                        cot,
                        origin_z,
                        slices,
                        seam_idx,
                        slice_accs,
                        emit_ceiling.as_deref_mut(),
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_cut_polygon_by_elevation(
    cut_poly: &StackPoly2D,
    plane_topo: PlaneZ,
    plane_base: PlaneZ,
    frame: LocalFrame,
    seams: &[PreparedSeam<'_>],
    slices: &[ElevationSlice],
    scratch: &mut WorkerScratch,
    slice_accs: &mut [MultiSeamTriAccum],
) {
    let origin_z = frame.origin.z;
    let (_, topo_max) = field_min_max(cut_poly, plane_topo);
    let (base_min, _) = field_min_max(cut_poly, plane_base);
    let mut any_slice_hit = false;

    for (ki, slice) in slices.iter().enumerate() {
        let z_min_local = slice.min_z - origin_z;
        let z_max_local = slice.max_z - origin_z;
        if topo_max <= z_min_local + COPLANAR_DZ_EPS || base_min >= z_max_local - COPLANAR_DZ_EPS {
            continue;
        }
        let (vol, area) = integrate_prism_in_z_slice(
            cut_poly,
            plane_base,
            plane_topo,
            z_min_local,
            z_max_local,
            COPLANAR_DZ_EPS,
        );
        if vol > 0.0 || area > 0.0 {
            any_slice_hit = true;
            slice_accs[ki].excavation_vol += vol;
            slice_accs[ki].cut_footprint_area += area;
            slice_accs[ki].global_covered_area += area;
        }
    }

    if !any_slice_hit || seams.is_empty() {
        return;
    }

    let Some(cut_world_bb) = poly_world_aabb2(cut_poly, frame) else {
        return;
    };

    scratch.active_pieces.clear();
    scratch.active_pieces.push((*cut_poly, plane_topo));

    for (si, seam) in seams.iter().enumerate() {
        let Some(seam_bb) = seam.overlap_aabb_xy else {
            continue;
        };
        if !cut_world_bb.intersects(seam_bb) {
            continue;
        }

        scratch.roof_cands.clear();
        seam.roof_bvh
            .query_aabb_2d(cut_world_bb, &mut scratch.roof_cands);
        if scratch.roof_cands.is_empty() {
            continue;
        }

        scratch.floor_cands.clear();
        seam.floor_bvh
            .query_aabb_2d(cut_world_bb, &mut scratch.floor_cands);
        if scratch.floor_cands.is_empty() {
            continue;
        }

        let need_lower_ceiling = seams[(si + 1)..].iter().any(|lower| {
            lower
                .overlap_aabb_xy
                .is_some_and(|bb| cut_world_bb.intersects(bb))
        });

        let roof_mesh = seam.input.roof;
        let floor_mesh = seam.input.floor;
        let cot = seam.input.cot;

        if !need_lower_ceiling {
            for &ri in &scratch.roof_cands {
                let Some(&[r0, r1, r2]) = roof_mesh.triangles.get(ri as usize) else {
                    continue;
                };
                let (Some(rv0), Some(rv1), Some(rv2)) = (
                    roof_mesh.vertex_vec3(r0),
                    roof_mesh.vertex_vec3(r1),
                    roof_mesh.vertex_vec3(r2),
                ) else {
                    continue;
                };
                let roof_bb = triangle_aabb2(rv0.xy(), rv1.xy(), rv2.xy());
                if !roof_bb.intersects(cut_world_bb) {
                    continue;
                }
                let rl0 = frame.to_local(rv0);
                let rl1 = frame.to_local(rv1);
                let rl2 = frame.to_local(rv2);
                let Some(plane_roof) = PlaneZ::from_triangle_local(rl0, rl1, rl2) else {
                    continue;
                };
                let roof_poly = StackPoly2D::from_triangle(rl0.xy(), rl1.xy(), rl2.xy());

                for &fi in &scratch.floor_cands {
                    let Some(&[f0, f1, f2]) = floor_mesh.triangles.get(fi as usize) else {
                        continue;
                    };
                    let (Some(fv0), Some(fv1), Some(fv2)) = (
                        floor_mesh.vertex_vec3(f0),
                        floor_mesh.vertex_vec3(f1),
                        floor_mesh.vertex_vec3(f2),
                    ) else {
                        continue;
                    };
                    let floor_bb = triangle_aabb2(fv0.xy(), fv1.xy(), fv2.xy());
                    if !floor_bb.intersects(roof_bb) || !floor_bb.intersects(cut_world_bb) {
                        continue;
                    }
                    let fl0 = frame.to_local(fv0);
                    let fl1 = frame.to_local(fv1);
                    let fl2 = frame.to_local(fv2);
                    let Some(plane_floor) = PlaneZ::from_triangle_local(fl0, fl1, fl2) else {
                        continue;
                    };
                    let floor_poly = StackPoly2D::from_triangle(fl0.xy(), fl1.xy(), fl2.xy());
                    let seam_cell = clip_convex_by_convex_local(&roof_poly, &floor_poly);
                    if seam_cell.is_empty() {
                        continue;
                    }
                    let Some(cell_bb) = poly_aabb2_local(&seam_cell) else {
                        continue;
                    };

                    for &(piece_poly, ceiling) in &scratch.active_pieces {
                        if let Some(p_bb) = poly_aabb2_local(&piece_poly) {
                            if !p_bb.intersects(cell_bb) {
                                continue;
                            }
                        }
                        let overlap = clip_convex_by_convex_local(&piece_poly, &seam_cell);
                        if !overlap.is_empty() {
                            evaluate_seam_on_overlap_by_elevation(
                                &overlap,
                                plane_base,
                                plane_topo,
                                ceiling,
                                plane_roof,
                                plane_floor,
                                cot,
                                origin_z,
                                slices,
                                si,
                                slice_accs,
                                None,
                            );
                        }
                    }
                }
            }
            continue;
        }

        scratch.done_pieces.clear();
        for &ri in &scratch.roof_cands {
            if scratch.active_pieces.is_empty() {
                break;
            }
            let Some(&[r0, r1, r2]) = roof_mesh.triangles.get(ri as usize) else {
                continue;
            };
            let (Some(rv0), Some(rv1), Some(rv2)) = (
                roof_mesh.vertex_vec3(r0),
                roof_mesh.vertex_vec3(r1),
                roof_mesh.vertex_vec3(r2),
            ) else {
                continue;
            };
            let roof_bb = triangle_aabb2(rv0.xy(), rv1.xy(), rv2.xy());
            if !roof_bb.intersects(cut_world_bb) {
                continue;
            }
            let rl0 = frame.to_local(rv0);
            let rl1 = frame.to_local(rv1);
            let rl2 = frame.to_local(rv2);
            let Some(plane_roof) = PlaneZ::from_triangle_local(rl0, rl1, rl2) else {
                continue;
            };
            let roof_poly = StackPoly2D::from_triangle(rl0.xy(), rl1.xy(), rl2.xy());

            for &fi in &scratch.floor_cands {
                if scratch.active_pieces.is_empty() {
                    break;
                }
                let Some(&[f0, f1, f2]) = floor_mesh.triangles.get(fi as usize) else {
                    continue;
                };
                let (Some(fv0), Some(fv1), Some(fv2)) = (
                    floor_mesh.vertex_vec3(f0),
                    floor_mesh.vertex_vec3(f1),
                    floor_mesh.vertex_vec3(f2),
                ) else {
                    continue;
                };
                let floor_bb = triangle_aabb2(fv0.xy(), fv1.xy(), fv2.xy());
                if !floor_bb.intersects(roof_bb) || !floor_bb.intersects(cut_world_bb) {
                    continue;
                }
                let fl0 = frame.to_local(fv0);
                let fl1 = frame.to_local(fv1);
                let fl2 = frame.to_local(fv2);
                let Some(plane_floor) = PlaneZ::from_triangle_local(fl0, fl1, fl2) else {
                    continue;
                };
                let floor_poly = StackPoly2D::from_triangle(fl0.xy(), fl1.xy(), fl2.xy());
                let seam_cell = clip_convex_by_convex_local(&roof_poly, &floor_poly);
                if seam_cell.is_empty() {
                    continue;
                }
                let Some(cell_bb) = poly_aabb2_local(&seam_cell) else {
                    continue;
                };

                scratch.next_remaining.clear();
                for &(piece_poly, ceiling) in &scratch.active_pieces {
                    let intersects =
                        poly_aabb2_local(&piece_poly).is_some_and(|p_bb| p_bb.intersects(cell_bb));
                    if !intersects {
                        scratch.next_remaining.push((piece_poly, ceiling));
                        continue;
                    }
                    let overlap = subtract_convex_poly_local(
                        &piece_poly,
                        &seam_cell,
                        ceiling,
                        &mut scratch.next_remaining,
                    );
                    if !overlap.is_empty() {
                        evaluate_seam_on_overlap_by_elevation(
                            &overlap,
                            plane_base,
                            plane_topo,
                            ceiling,
                            plane_roof,
                            plane_floor,
                            cot,
                            origin_z,
                            slices,
                            si,
                            slice_accs,
                            Some(&mut scratch.done_pieces),
                        );
                    }
                }
                std::mem::swap(&mut scratch.active_pieces, &mut scratch.next_remaining);
            }
        }

        scratch.active_pieces.append(&mut scratch.done_pieces);
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_global_overlap_by_elevation(
    poly: &StackPoly2D,
    plane_topo: PlaneZ,
    plane_base: PlaneZ,
    frame: LocalFrame,
    seams: &[PreparedSeam<'_>],
    slices: &[ElevationSlice],
    scratch: &mut WorkerScratch,
    slice_accs: &mut [MultiSeamTriAccum],
) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return;
    }

    let origin_z = frame.origin.z;
    let dz_field = plane_topo.sub(&plane_base);
    let is_coplanar = pts
        .iter()
        .all(|&p| dz_field.eval(p).abs() <= COPLANAR_DZ_EPS);
    if is_coplanar {
        let (top_min, top_max) = field_min_max(poly, plane_topo);
        for (ki, slice) in slices.iter().enumerate() {
            let z_min_local = slice.min_z - origin_z;
            let z_max_local = slice.max_z - origin_z;
            if top_max < z_min_local || top_min > z_max_local {
                continue;
            }
            slice_accs[ki].global_covered_area +=
                area_plane_in_z_slice(poly, plane_topo, z_min_local, z_max_local);
        }
        return;
    }

    let (cut_poly, fill_poly) = split_convex_by_linear_threshold(poly, dz_field, 0.0);
    if !fill_poly.is_empty() {
        let (_, base_max) = field_min_max(&fill_poly, plane_base);
        let (topo_min, _) = field_min_max(&fill_poly, plane_topo);
        for (ki, slice) in slices.iter().enumerate() {
            let z_min_local = slice.min_z - origin_z;
            let z_max_local = slice.max_z - origin_z;
            if base_max <= z_min_local + COPLANAR_DZ_EPS
                || topo_min >= z_max_local - COPLANAR_DZ_EPS
            {
                continue;
            }
            let (_, area) = integrate_prism_in_z_slice(
                &fill_poly,
                plane_topo,
                plane_base,
                z_min_local,
                z_max_local,
                COPLANAR_DZ_EPS,
            );
            slice_accs[ki].global_covered_area += area;
        }
    }
    if !cut_poly.is_empty() {
        process_cut_polygon_by_elevation(
            &cut_poly, plane_topo, plane_base, frame, seams, slices, scratch, slice_accs,
        );
    }
}

/// Compute exact analytical Multi-Seam Stripping Ratio (`BCM/ton`) broken down by
/// horizontal elevation slices `[min_z, max_z]`.
///
/// Consistent with `DEC-007`, `DEC-008`, and `DEC-014`:
/// - `total_excavation_bcm` in each slice is pure cut (`Z_topo > Z_base`) clipped to `[min_z, max_z]`.
/// - Seams are evaluated in top-to-bottom stratigraphic order with `[pit_base, topo]` and
///   upper-seam ceiling clamping.
/// - Cut-off Thickness (CoT) is evaluated against **full** seam thickness (before bench clipping)
///   so seams split across a bench boundary are never falsely discarded as below-CoT.
/// - `waste_bcm = (total_excavation_bcm - total_coal_bcm).max(0.0)`, and `stripping_ratio` is
///   `None` when `total_coal_ton <= SR_MIN_COAL_TON`.
/// - Deterministic fixed-chunk `rayon` reduction + sequential Neumaier summation.
pub fn compute_multi_seam_sr_by_elevation(
    topo: &TinMesh,
    pit_base: &TinMesh,
    seams: &[SeamInput<'_>],
    boundaries: Option<&[BoundaryPolygon]>,
    slices: &[ElevationSlice],
) -> Result<Vec<ElevationMultiSeamResult>, GeomError> {
    if topo.triangles.is_empty() || pit_base.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }

    for seam in seams {
        if !seam.sg.is_finite() || seam.sg <= 0.0 {
            return Err(GeomError::InvalidDensity(seam.sg));
        }
        if !seam.recovery.is_finite() || seam.recovery <= 0.0 || seam.recovery > 1.0 {
            return Err(GeomError::InvalidRecovery(seam.recovery));
        }
        if !seam.cot.is_finite() || seam.cot < 0.0 {
            return Err(GeomError::InvalidCutOffThickness(seam.cot));
        }
        if seam.roof.triangles.is_empty() || seam.floor.triangles.is_empty() {
            return Err(GeomError::EmptyInput);
        }
    }

    validate_elevation_slices(slices)?;

    let boundary_mask: Option<BoundaryMask> = match boundaries {
        Some(polys) => Some(build_boundary_mask(polys)?),
        None => None,
    };

    if slices.is_empty() {
        return Ok(Vec::new());
    }

    let topo_aabb_xy = topo.aabb.xy();
    let base_aabb_xy = pit_base.aabb.xy();

    let overlap_exists = topo_aabb_xy.intersects(base_aabb_xy)
        && boundary_mask
            .as_ref()
            .is_none_or(|m| m.aabb.intersects(topo_aabb_xy) && m.aabb.intersects(base_aabb_xy));

    if !overlap_exists {
        let (boundary_area_m2, global_uncovered_area_m2) = match &boundary_mask {
            Some(mask) => (Some(mask.total_area_m2), mask.total_area_m2),
            None => (None, topo.area_2d()),
        };
        let seam_results: Vec<SeamGeomResult> = seams
            .iter()
            .map(|s| SeamGeomResult {
                name: s.name.to_string(),
                sg: s.sg,
                recovery: s.recovery,
                cot: s.cot,
                coal_volume_bcm: 0.0,
                coal_tonnage_mt: 0.0,
                coal_area_m2: 0.0,
                below_cot_volume_bcm: 0.0,
                below_cot_area_m2: 0.0,
                seam_covered_area_m2: 0.0,
                seam_uncovered_area_m2: 0.0,
                inverted_area_m2: 0.0,
                overlap_clamped_area_m2: 0.0,
            })
            .collect();
        return Ok(slices
            .iter()
            .map(|slice| ElevationMultiSeamResult {
                slice: slice.clone(),
                result: MultiSeamGeomResult {
                    total_excavation_bcm: 0.0,
                    total_coal_bcm: 0.0,
                    total_coal_ton: 0.0,
                    waste_bcm: 0.0,
                    stripping_ratio: None,
                    global_covered_area_m2: 0.0,
                    cut_footprint_area_m2: 0.0,
                    boundary_area_m2,
                    global_uncovered_area_m2,
                    seams: seam_results.clone(),
                    warnings: Vec::new(),
                },
            })
            .collect());
    }

    let base_bvh = FlatBvh::build(pit_base);
    let prepared_seams: Vec<PreparedSeam<'_>> = seams
        .iter()
        .map(|&input| {
            let overlap_aabb_xy = aabb2_intersection(input.roof.aabb.xy(), input.floor.aabb.xy());
            PreparedSeam {
                input,
                roof_bvh: FlatBvh::build(input.roof),
                floor_bvh: FlatBvh::build(input.floor),
                overlap_aabb_xy,
            }
        })
        .collect();

    let seam_count = prepared_seams.len();
    let slice_count = slices.len();
    const MULTI_SEAM_CHUNK_SIZE: usize = 512;
    let tri_count = topo.triangles.len();
    let num_chunks = tri_count.div_ceil(MULTI_SEAM_CHUNK_SIZE);

    let per_chunk: Vec<Vec<MultiSeamTriAccum>> = (0..num_chunks)
        .into_par_iter()
        .map_init(WorkerScratch::new, |scratch, chunk_idx| {
            let start = chunk_idx * MULTI_SEAM_CHUNK_SIZE;
            let end = (start + MULTI_SEAM_CHUNK_SIZE).min(tri_count);
            let mut slice_accs: Vec<MultiSeamTriAccum> = (0..slice_count)
                .map(|_| MultiSeamTriAccum::new(seam_count))
                .collect();

            for ti in start..end {
                let &[i0, i1, i2] = &topo.triangles[ti];
                let (Some(a0), Some(a1), Some(a2)) = (
                    topo.vertex_vec3(i0),
                    topo.vertex_vec3(i1),
                    topo.vertex_vec3(i2),
                ) else {
                    continue;
                };

                let tri_topo_bb = triangle_aabb2(a0.xy(), a1.xy(), a2.xy());
                if !tri_topo_bb.intersects(base_aabb_xy) {
                    continue;
                }
                if let Some(mask) = &boundary_mask {
                    if !tri_topo_bb.intersects(mask.aabb) {
                        continue;
                    }
                }

                scratch.base_cands.clear();
                base_bvh.query_aabb_2d(tri_topo_bb, &mut scratch.base_cands);
                if scratch.base_cands.is_empty() {
                    continue;
                }

                let frame = LocalFrame::new(a0);
                let tl0 = Vec3::ZERO;
                let tl1 = frame.to_local(a1);
                let tl2 = frame.to_local(a2);
                let Some(plane_topo) = PlaneZ::from_triangle_local(tl0, tl1, tl2) else {
                    continue;
                };
                let topo_poly = StackPoly2D::from_triangle(tl0.xy(), tl1.xy(), tl2.xy());

                for bi_idx in 0..scratch.base_cands.len() {
                    let bi = scratch.base_cands[bi_idx];
                    let Some(&[j0, j1, j2]) = pit_base.triangles.get(bi as usize) else {
                        continue;
                    };
                    let (Some(b0), Some(b1), Some(b2)) = (
                        pit_base.vertex_vec3(j0),
                        pit_base.vertex_vec3(j1),
                        pit_base.vertex_vec3(j2),
                    ) else {
                        continue;
                    };

                    let tri_base_bb = triangle_aabb2(b0.xy(), b1.xy(), b2.xy());
                    let Some(pair_bb) = aabb2_intersection(tri_topo_bb, tri_base_bb) else {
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
                    let Some(plane_base) = PlaneZ::from_triangle_local(bl0, bl1, bl2) else {
                        continue;
                    };

                    let base_poly = StackPoly2D::from_triangle(bl0.xy(), bl1.xy(), bl2.xy());
                    let overlap = clip_convex_by_convex_local(&topo_poly, &base_poly);
                    if overlap.is_empty() {
                        continue;
                    }

                    if let Some(mask) = &boundary_mask {
                        scratch.bnd_cands.clear();
                        mask.bvh.query_aabb_2d(pair_bb, &mut scratch.bnd_cands);
                        for bk_idx in 0..scratch.bnd_cands.len() {
                            let bk = scratch.bnd_cands[bk_idx];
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
                                handle_global_overlap_by_elevation(
                                    &clipped,
                                    plane_topo,
                                    plane_base,
                                    frame,
                                    &prepared_seams,
                                    slices,
                                    scratch,
                                    &mut slice_accs,
                                );
                            }
                        }
                    } else {
                        handle_global_overlap_by_elevation(
                            &overlap,
                            plane_topo,
                            plane_base,
                            frame,
                            &prepared_seams,
                            slices,
                            scratch,
                            &mut slice_accs,
                        );
                    }
                }
            }

            slice_accs
        })
        .collect();

    // Deterministic sequential Neumaier compensated summation per elevation slice.
    let ref_topo_area = if boundary_mask.is_none() {
        topo.area_2d()
    } else {
        0.0
    };

    let mut out = Vec::with_capacity(slice_count);
    for (ki, slice) in slices.iter().enumerate() {
        let mut total_excav = NeumaierSum::default();
        let mut cut_footprint = NeumaierSum::default();
        let mut global_covered = NeumaierSum::default();

        let mut seam_coal_vol = vec![NeumaierSum::default(); seam_count];
        let mut seam_coal_area = vec![NeumaierSum::default(); seam_count];
        let mut seam_below_cot_vol = vec![NeumaierSum::default(); seam_count];
        let mut seam_below_cot_area = vec![NeumaierSum::default(); seam_count];
        let mut seam_covered = vec![NeumaierSum::default(); seam_count];
        let mut seam_inverted = vec![NeumaierSum::default(); seam_count];
        let mut seam_overlap = vec![NeumaierSum::default(); seam_count];

        for chunk in &per_chunk {
            let acc = &chunk[ki];
            total_excav.add(acc.excavation_vol);
            cut_footprint.add(acc.cut_footprint_area);
            global_covered.add(acc.global_covered_area);
            for si in 0..seam_count {
                let s = acc.seams[si];
                seam_coal_vol[si].add(s.coal_vol);
                seam_coal_area[si].add(s.coal_area);
                seam_below_cot_vol[si].add(s.below_cot_vol);
                seam_below_cot_area[si].add(s.below_cot_area);
                seam_covered[si].add(s.seam_covered_area);
                seam_inverted[si].add(s.inverted_area);
                seam_overlap[si].add(s.overlap_clamped_area);
            }
        }

        let total_excavation_bcm = total_excav.total();
        let cut_footprint_area_m2 = cut_footprint.total();
        let global_covered_area_m2 = global_covered.total();

        let (boundary_area_m2, global_uncovered_area_m2) = match &boundary_mask {
            Some(mask) => (
                Some(mask.total_area_m2),
                (mask.total_area_m2 - global_covered_area_m2).max(0.0),
            ),
            None => (None, (ref_topo_area - global_covered_area_m2).max(0.0)),
        };

        let mut total_coal_bcm_sum = NeumaierSum::default();
        let mut total_coal_ton_sum = NeumaierSum::default();
        let mut seam_results = Vec::with_capacity(seam_count);
        let mut warnings = Vec::new();

        for (si, seam) in seams.iter().enumerate() {
            let coal_volume_bcm = seam_coal_vol[si].total();
            let coal_tonnage_mt = coal_volume_bcm * seam.sg * seam.recovery;
            let coal_area_m2 = seam_coal_area[si].total();
            let below_cot_volume_bcm = seam_below_cot_vol[si].total();
            let below_cot_area_m2 = seam_below_cot_area[si].total();
            let seam_covered_area_m2 = seam_covered[si].total();
            let seam_uncovered_area_m2 = (cut_footprint_area_m2 - seam_covered_area_m2).max(0.0);
            let inverted_area_m2 = seam_inverted[si].total();
            let overlap_clamped_area_m2 = seam_overlap[si].total();

            total_coal_bcm_sum.add(coal_volume_bcm);
            total_coal_ton_sum.add(coal_tonnage_mt);

            if overlap_clamped_area_m2 > 0.0 {
                warnings.push(SeamWarning {
                    severity: SeamWarningSeverity::HardWarning,
                    code: "SEAM_VERTICAL_OVERLAP".to_string(),
                    seam_name: seam.name.to_string(),
                    message: format!(
                        "seam '{}' roof exceeded upper seam floor ceiling over {:.3} m^2 in slice '{}'; clamped to prevent double-counting",
                        seam.name, overlap_clamped_area_m2, slice.label
                    ),
                    affected_area_m2: overlap_clamped_area_m2,
                });
            }
            if inverted_area_m2 > 0.0 {
                warnings.push(SeamWarning {
                    severity: SeamWarningSeverity::Warning,
                    code: "INVERTED_SEAM".to_string(),
                    seam_name: seam.name.to_string(),
                    message: format!(
                        "seam '{}' has floor above roof (inverted) over {:.3} m^2 in slice '{}'; thickness clamped to 0.0 m",
                        seam.name, inverted_area_m2, slice.label
                    ),
                    affected_area_m2: inverted_area_m2,
                });
            }

            seam_results.push(SeamGeomResult {
                name: seam.name.to_string(),
                sg: seam.sg,
                recovery: seam.recovery,
                cot: seam.cot,
                coal_volume_bcm,
                coal_tonnage_mt,
                coal_area_m2,
                below_cot_volume_bcm,
                below_cot_area_m2,
                seam_covered_area_m2,
                seam_uncovered_area_m2,
                inverted_area_m2,
                overlap_clamped_area_m2,
            });
        }

        let total_coal_bcm = total_coal_bcm_sum.total();
        let total_coal_ton = total_coal_ton_sum.total();
        let waste_bcm = (total_excavation_bcm - total_coal_bcm).max(0.0);
        let stripping_ratio = if total_coal_ton > SR_MIN_COAL_TON {
            Some(waste_bcm / total_coal_ton)
        } else {
            None
        };

        out.push(ElevationMultiSeamResult {
            slice: slice.clone(),
            result: MultiSeamGeomResult {
                total_excavation_bcm,
                total_coal_bcm,
                total_coal_ton,
                waste_bcm,
                stripping_ratio,
                global_covered_area_m2,
                cut_footprint_area_m2,
                boundary_area_m2,
                global_uncovered_area_m2,
                seams: seam_results,
                warnings,
            },
        });
    }

    Ok(out)
}
