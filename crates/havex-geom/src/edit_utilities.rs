//! Pure `f64` CAD element utilities (Repair Data, Smooth String, Clip to Polygon,
//! and Set to Boundary).
//!
//! All geometric calculations are performed inside a [`LocalFrame`] so large UTM
//! coordinates (`E ~ 500_000 m, N ~ 9_800_000 m`) retain sub-nanometer precision.

use crate::aabb::Aabb2;
use crate::cdt::build_cdt;
use crate::edit_points::{delete_polyline_vertices, min_vertices_for_polyline};
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::{barycentric_z, orient2d_raw};
use crate::primitives::{BoundaryPolygon, Polyline3D};
use crate::tin::canonical_edge;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Default tolerance (in meters) for removing consecutive duplicate vertices.
pub const DEFAULT_DUPLICATE_POINT_TOL_M: f64 = 1e-6;

/// Hard cap on output vertex count for [`smooth_line_bezier`].
pub const MAX_BEZIER_SMOOTH_VERTICES: usize = 4093;

/// Maximum allowed isolated intersections per element in [`set_polyline_to_boundary`].
pub const MAX_SET_BOUNDARY_INTERSECTIONS: usize = 1000;

pub(crate) const COINCIDENT_EPS: f64 = 1e-9;
/// Minimum surviving segment length (1 µm) for boundary trims — safely above `f64` ULP at UTM
/// coordinates (`~1.86e-9 m` at `N ~ 9.8e6 m`) so trimming both sides never leaves a microscopic
/// phantom stub.
const BOUNDARY_TRIM_MIN_LEN_M: f64 = DEFAULT_DUPLICATE_POINT_TOL_M;
pub(crate) const ZERO_LEN_EPS: f64 = 1e-12;
pub(crate) const ZERO_LEN_SQ_EPS: f64 = 1e-24;
const PARALLEL_CROSS_EPS: f64 = 1e-12;
pub(crate) const SLIVER_AREA_EPS: f64 = 1e-10;
const PARAM_EPS: f64 = 1e-9;

// ---------------------------------------------------------------------------
// Public Types
// ---------------------------------------------------------------------------

/// Candidate loop produced when resolving a closed polygon 2D self-intersection.
#[derive(Debug, Clone, PartialEq)]
pub struct SelfIntersectionCandidate {
    pub kept_polygon: Polyline3D,
    pub intersection_point: Vec3,
}

/// Detected bay-shaped deviation in a polyline or polygon, indexed in the input polyline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbayedRegion {
    pub removed_indices: Vec<usize>,
    pub start_idx: usize,
    pub end_idx: usize,
}

/// Result of cubic Bezier smoothing via [`smooth_line_bezier`].
#[derive(Debug, Clone, PartialEq)]
pub struct BezierSmoothResult {
    pub polyline: Polyline3D,
    pub control_points: Vec<Vec3>,
    pub effective_multiplier: usize,
}

/// Clipping behavior for [`clip_polyline_to_polygon_2d`] and [`clip_point_to_polygon_2d`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipPolygonMode {
    DeleteOutside,
    DeleteInside,
    KeepBoth,
}

/// Target element scope for polygon clipping workflows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipScope {
    AllElements,
    SelectionSet,
    FenceElements,
}

/// Elevation assignment mode at the boundary intersection for [`set_polyline_to_boundary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryZMode {
    UseOriginalZ,
    UseBoundaryZ,
}

/// Operation mode for [`set_polyline_to_boundary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetBoundaryOp {
    SetAuto,
    TrimOnly,
    ExtendOnly,
}

/// Which end of an open polyline to trim or extend in [`set_polyline_to_boundary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolylineSide {
    StartSide,
    EndSide,
}

// ---------------------------------------------------------------------------
// Validation & Shared Helpers
// ---------------------------------------------------------------------------

#[inline]
fn validate_vec3(v: Vec3) -> Result<(), GeomError> {
    if !v.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(v.x, v.y, v.z));
    }
    Ok(())
}

fn validate_polyline_min(poly: &Polyline3D) -> Result<(), GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    let min_v = min_vertices_for_polyline(poly.closed);
    if poly.vertices.len() < min_v {
        return Err(GeomError::InsufficientVertices {
            remaining: poly.vertices.len(),
            minimum: min_v,
            closed: poly.closed,
        });
    }
    Ok(())
}

fn clone_with_vertices(template: &Polyline3D, vertices: Vec<Vec3>, closed: bool) -> Polyline3D {
    Polyline3D {
        vertices,
        closed,
        layer: template.layer.clone(),
        string_id: template.string_id.clone(),
    }
}

#[inline]
fn dist_3d_local(frame: LocalFrame, a: Vec3, b: Vec3) -> f64 {
    (frame.to_local(a) - frame.to_local(b)).length()
}

fn dedup_consecutive_3d_local(
    verts: &[Vec3],
    closed: bool,
    frame: LocalFrame,
    tol: f64,
) -> Vec<Vec3> {
    let mut out = Vec::with_capacity(verts.len());
    for &v in verts {
        if let Some(&prev) = out.last() {
            if dist_3d_local(frame, prev, v) <= tol {
                continue;
            }
        }
        out.push(v);
    }
    if closed {
        while out.len() > 1 {
            if let (Some(&first), Some(&last)) = (out.first(), out.last()) {
                if dist_3d_local(frame, first, last) <= tol {
                    out.pop();
                    continue;
                }
            }
            break;
        }
    }
    out
}

pub(crate) fn signed_area_2d_local_vec3(verts: &[Vec3]) -> f64 {
    let n = verts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = verts[i].xy();
        let b = verts[(i + 1) % n].xy();
        sum += a.cross(b);
    }
    0.5 * sum
}

pub(crate) fn signed_area_2d_local_vec2(ring: &[Vec2]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        sum += a.cross(b);
    }
    0.5 * sum
}

/// 2D segment-segment intersection for non-parallel segments.
/// Returns `(t1, t2)` in `[0, 1]` when segments intersect within `PARAM_EPS`.
pub(crate) fn segment_intersect_2d_params(
    a0: Vec2,
    a1: Vec2,
    b0: Vec2,
    b1: Vec2,
) -> Option<(f64, f64)> {
    let r = a1 - a0;
    let s = b1 - b0;
    let r_len_sq = r.length_sq();
    let s_len_sq = s.length_sq();
    if r_len_sq <= ZERO_LEN_SQ_EPS || s_len_sq <= ZERO_LEN_SQ_EPS {
        return None;
    }
    let denom = r.cross(s);
    let sin_angle = denom.abs() / (r_len_sq * s_len_sq).sqrt();
    if !sin_angle.is_finite() || sin_angle < PARALLEL_CROSS_EPS {
        return None;
    }
    let qmp = b0 - a0;
    let t1 = qmp.cross(s) / denom;
    let t2 = qmp.cross(r) / denom;
    if !t1.is_finite() || !t2.is_finite() {
        return None;
    }
    if (-PARAM_EPS..=1.0 + PARAM_EPS).contains(&t1) && (-PARAM_EPS..=1.0 + PARAM_EPS).contains(&t2)
    {
        Some((t1.clamp(0.0, 1.0), t2.clamp(0.0, 1.0)))
    } else {
        None
    }
}

pub(crate) fn point_on_segment_2d_param(p: Vec2, a: Vec2, b: Vec2, tol: f64) -> Option<f64> {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= ZERO_LEN_SQ_EPS {
        return None;
    }
    let len = len_sq.sqrt();
    let t = (p - a).dot(ab) / len_sq;
    if t < -tol / len || t > 1.0 + tol / len {
        return None;
    }
    let tc = t.clamp(0.0, 1.0);
    let proj = a + ab.scale(tc);
    if p.distance_sq(proj) <= tol * tol {
        Some(tc)
    } else {
        None
    }
}

pub(crate) fn segments_intersect_or_touch_2d(
    a0: Vec2,
    a1: Vec2,
    b0: Vec2,
    b1: Vec2,
    tol: f64,
) -> bool {
    if segment_intersect_2d_params(a0, a1, b0, b1).is_some() {
        return true;
    }
    point_on_segment_2d_param(a0, b0, b1, tol).is_some()
        || point_on_segment_2d_param(a1, b0, b1, tol).is_some()
        || point_on_segment_2d_param(b0, a0, a1, tol).is_some()
        || point_on_segment_2d_param(b1, a0, a1, tol).is_some()
}

// ---------------------------------------------------------------------------
// 1. Repair Data
// ---------------------------------------------------------------------------

/// Remove consecutive duplicate vertices within `tolerance` (3D distance in [`LocalFrame`]).
///
/// For closed polygons, trailing vertices matching `v[0]` within `tolerance` are also removed.
/// Enforces Minimum Vertex Guard (`>= 2` open, `>= 3` closed).
pub fn remove_duplicate_points(
    poly: &Polyline3D,
    tolerance: f64,
) -> Result<(Polyline3D, usize), GeomError> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(GeomError::InvalidTolerance(tolerance));
    }
    validate_polyline_min(poly)?;

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let orig_len = poly.vertices.len();
    let cleaned = dedup_consecutive_3d_local(&poly.vertices, poly.closed, frame, tolerance);
    let minimum = min_vertices_for_polyline(poly.closed);
    if cleaned.len() < minimum {
        return Err(GeomError::InsufficientVertices {
            remaining: cleaned.len(),
            minimum,
            closed: poly.closed,
        });
    }

    let removed = orig_len.saturating_sub(cleaned.len());
    Ok((clone_with_vertices(poly, cleaned, poly.closed), removed))
}

/// Detect 2D XY self-intersections in a closed polygon and return candidate kept loops.
///
/// Returns an empty `Vec` if `poly` is open, invalid, non-finite, or has no self-intersections.
pub fn find_self_intersection_candidates(poly: &Polyline3D) -> Vec<SelfIntersectionCandidate> {
    if !poly.closed || poly.vertices.len() < 4 {
        return Vec::new();
    }
    if poly.vertices.iter().any(|v| !v.is_finite()) {
        return Vec::new();
    }
    let Some(frame) = LocalFrame::from_points(&poly.vertices) else {
        return Vec::new();
    };
    let local: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let n = local.len();
    let mut candidates = Vec::new();

    for i in 0..n {
        let i_next = (i + 1) % n;
        let a0 = local[i];
        let a1 = local[i_next];

        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let j_next = (j + 1) % n;
            let b0 = local[j];
            let b1 = local[j_next];

            let Some((t1, _t2)) = segment_intersect_2d_params(a0.xy(), a1.xy(), b0.xy(), b1.xy())
            else {
                continue;
            };

            let inter_local = a0 + (a1 - a0).scale(t1);
            let inter_world = frame.to_world(inter_local);

            // Loop A: inter -> (i+1 ..= j)
            let mut loop_a_raw = Vec::with_capacity(j - i + 1);
            loop_a_raw.push(inter_world);
            loop_a_raw.extend_from_slice(&poly.vertices[(i + 1)..=j]);
            let loop_a = dedup_consecutive_3d_local(&loop_a_raw, true, frame, COINCIDENT_EPS);
            if loop_a.len() >= 3 {
                let local_a: Vec<Vec3> = loop_a.iter().map(|&v| frame.to_local(v)).collect();
                if signed_area_2d_local_vec3(&local_a).abs() > SLIVER_AREA_EPS {
                    candidates.push(SelfIntersectionCandidate {
                        kept_polygon: clone_with_vertices(poly, loop_a, true),
                        intersection_point: inter_world,
                    });
                }
            }

            // Loop B: inter -> (j+1 .. n-1, 0 ..= i)
            let mut loop_b_raw = Vec::with_capacity(n - (j - i) + 1);
            loop_b_raw.push(inter_world);
            loop_b_raw.extend_from_slice(&poly.vertices[(j + 1)..n]);
            loop_b_raw.extend_from_slice(&poly.vertices[0..=i]);
            let loop_b = dedup_consecutive_3d_local(&loop_b_raw, true, frame, COINCIDENT_EPS);
            if loop_b.len() >= 3 {
                let local_b: Vec<Vec3> = loop_b.iter().map(|&v| frame.to_local(v)).collect();
                if signed_area_2d_local_vec3(&local_b).abs() > SLIVER_AREA_EPS {
                    candidates.push(SelfIntersectionCandidate {
                        kept_polygon: clone_with_vertices(poly, loop_b, true),
                        intersection_point: inter_world,
                    });
                }
            }
        }
    }

    candidates
}

/// Iteratively remove 2D XY self-intersecting loops from an open polyline, joining at the
/// intersection point with elevation interpolated linearly along the earlier segment.
pub fn remove_open_string_self_intersections(
    poly: &Polyline3D,
) -> Result<(Polyline3D, usize), GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    if poly.closed {
        return Err(GeomError::InvalidParameter(
            "remove_open_string_self_intersections requires an open polyline".to_string(),
        ));
    }
    if poly.vertices.len() < 2 {
        return Err(GeomError::InsufficientVertices {
            remaining: poly.vertices.len(),
            minimum: 2,
            closed: false,
        });
    }

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let mut local: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let mut removed_loops = 0usize;

    loop {
        let n = local.len();
        if n < 4 {
            break;
        }
        let mut found: Option<(usize, usize, Vec3)> = None;
        'outer: for i in 0..(n - 3) {
            let a0 = local[i];
            let a1 = local[i + 1];
            for j in (i + 2)..(n - 1) {
                let b0 = local[j];
                let b1 = local[j + 1];
                if let Some((t1, _t2)) =
                    segment_intersect_2d_params(a0.xy(), a1.xy(), b0.xy(), b1.xy())
                {
                    let inter = a0 + (a1 - a0).scale(t1);
                    found = Some((i, j, inter));
                    break 'outer;
                }
            }
        }

        let Some((i, j, inter)) = found else {
            break;
        };

        let mut next = Vec::with_capacity(n - (j - i) + 1);
        next.extend_from_slice(&local[0..=i]);
        let skip_inter = next
            .last()
            .is_some_and(|&prev| (prev - inter).length() <= COINCIDENT_EPS);
        if !skip_inter {
            next.push(inter);
        }
        for &v in &local[(j + 1)..] {
            if let Some(&prev) = next.last() {
                if (prev - v).length() <= COINCIDENT_EPS {
                    continue;
                }
            }
            next.push(v);
        }
        local = next;
        removed_loops += 1;
    }

    if local.len() < 2 {
        return Err(GeomError::InsufficientVertices {
            remaining: local.len(),
            minimum: 2,
            closed: false,
        });
    }

    let world_verts: Vec<Vec3> = local.into_iter().map(|v| frame.to_world(v)).collect();
    Ok((clone_with_vertices(poly, world_verts, false), removed_loops))
}

/// Identify vertex indices whose 2D XY interior angle is `< max_angle_deg`
/// (or adjacent to a zero-length XY edge).
///
/// For open polylines, endpoints `0` and `n - 1` are always preserved.
pub fn identify_spike_indices(
    poly: &Polyline3D,
    max_angle_deg: f64,
) -> Result<Vec<usize>, GeomError> {
    if !max_angle_deg.is_finite() || max_angle_deg <= 0.0 || max_angle_deg > 180.0 {
        return Err(GeomError::InvalidParameter(format!(
            "max_angle_deg must be finite and in (0, 180], got {max_angle_deg}"
        )));
    }
    validate_polyline_min(poly)?;

    let n = poly.vertices.len();
    if !poly.closed && n <= 2 {
        return Ok(Vec::new());
    }

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let local: Vec<Vec2> = poly
        .vertices
        .iter()
        .map(|&v| frame.to_local_2d(v.xy()))
        .collect();

    let mut spikes = Vec::new();
    let start = if poly.closed { 0 } else { 1 };
    let end = if poly.closed { n } else { n - 1 };

    for i in start..end {
        let prev = local[(i + n - 1) % n];
        let curr = local[i];
        let next = local[(i + 1) % n];

        let u = prev - curr;
        let v = next - curr;
        let lu = u.length();
        let lv = v.length();
        if lu <= ZERO_LEN_EPS || lv <= ZERO_LEN_EPS {
            spikes.push(i);
            continue;
        }
        let cos_theta = (u.dot(v) / (lu * lv)).clamp(-1.0, 1.0);
        let angle_deg = cos_theta.acos().to_degrees();
        if angle_deg < max_angle_deg {
            spikes.push(i);
        }
    }

    Ok(spikes)
}

/// Iteratively remove spike vertices whose 2D XY interior angle is `< max_angle_deg`,
/// enforcing Minimum Vertex Guard before committing each pass.
pub fn remove_spikes(
    poly: &Polyline3D,
    max_angle_deg: f64,
) -> Result<(Polyline3D, usize), GeomError> {
    let mut current = poly.clone();
    let mut total_removed = 0usize;

    loop {
        let spikes = identify_spike_indices(&current, max_angle_deg)?;
        if spikes.is_empty() {
            break;
        }
        current = delete_polyline_vertices(&current, &spikes)?;
        total_removed += spikes.len();
    }

    Ok((current, total_removed))
}

fn validate_embayed_params(
    poly: &Polyline3D,
    max_neck_width: f64,
    remove_spikes_angle_deg: Option<f64>,
) -> Result<(), GeomError> {
    validate_polyline_min(poly)?;
    if !max_neck_width.is_finite() || max_neck_width <= 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "max_neck_width must be finite and > 0, got {max_neck_width}"
        )));
    }
    if let Some(ang) = remove_spikes_angle_deg {
        if !ang.is_finite() || ang <= 0.0 || ang > 180.0 {
            return Err(GeomError::InvalidParameter(format!(
                "remove_spikes_angle_deg must be finite and in (0, 180], got {ang}"
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct BayCandidate {
    start_pos: usize,
    end_pos: usize,
    removed_positions: Vec<usize>,
    excess_len: f64,
}

fn detect_embayed_positions_on_working(
    poly: &Polyline3D,
    max_neck_width: f64,
) -> Vec<(usize, usize, Vec<usize>)> {
    let m = poly.vertices.len();
    let min_keep = min_vertices_for_polyline(poly.closed);
    if m <= min_keep {
        return Vec::new();
    }
    let Some(frame) = LocalFrame::from_points(&poly.vertices) else {
        return Vec::new();
    };
    let pts: Vec<Vec2> = poly
        .vertices
        .iter()
        .map(|&v| frame.to_local_2d(v.xy()))
        .collect();

    let seg_count = poly.segment_count();
    let mut edge_len = Vec::with_capacity(seg_count);
    let mut total_len = 0.0;
    for i in 0..seg_count {
        let len = pts[i].distance(pts[(i + 1) % m]);
        edge_len.push(len);
        total_len += len;
    }

    let mut candidates: Vec<BayCandidate> = Vec::new();

    if !poly.closed {
        let mut cum = Vec::with_capacity(m);
        cum.push(0.0);
        for &l in &edge_len {
            let prev = cum.last().copied().unwrap_or(0.0);
            cum.push(prev + l);
        }
        for a in 0..(m - 2) {
            for b in (a + 2)..m {
                let k = b - a - 1;
                if m - k < min_keep {
                    continue;
                }
                let neck = pts[a].distance(pts[b]);
                let arc = cum[b] - cum[a];
                if neck <= max_neck_width && arc > neck * 1.5 && arc > COINCIDENT_EPS {
                    candidates.push(BayCandidate {
                        start_pos: a,
                        end_pos: b,
                        removed_positions: ((a + 1)..b).collect(),
                        excess_len: arc - neck,
                    });
                }
            }
        }
    } else {
        for a in 0..m {
            let mut arc = edge_len[a];
            for k in 1..=(m - min_keep) {
                let b = (a + k + 1) % m;
                let last_edge_idx = (a + k) % m;
                arc += edge_len[last_edge_idx];
                let other_arc = total_len - arc;
                if arc >= other_arc {
                    continue;
                }
                let neck = pts[a].distance(pts[b]);
                if neck <= max_neck_width && arc > neck * 1.5 && arc > COINCIDENT_EPS {
                    let removed_positions = (1..=k).map(|step| (a + step) % m).collect();
                    candidates.push(BayCandidate {
                        start_pos: a,
                        end_pos: b,
                        removed_positions,
                        excess_len: arc - neck,
                    });
                }
            }
        }
    }

    candidates.sort_by(|x, y| {
        y.removed_positions
            .len()
            .cmp(&x.removed_positions.len())
            .then_with(|| y.excess_len.total_cmp(&x.excess_len))
            .then_with(|| x.start_pos.cmp(&y.start_pos))
    });

    let mut removed_mask = vec![false; m];
    let mut endpoint_mask = vec![false; m];
    let mut remaining = m;
    let mut accepted = Vec::new();

    for cand in candidates {
        let k = cand.removed_positions.len();
        if remaining < min_keep + k {
            continue;
        }
        if removed_mask[cand.start_pos] || removed_mask[cand.end_pos] {
            continue;
        }
        if cand
            .removed_positions
            .iter()
            .any(|&pos| removed_mask[pos] || endpoint_mask[pos])
        {
            continue;
        }
        for &pos in &cand.removed_positions {
            removed_mask[pos] = true;
        }
        endpoint_mask[cand.start_pos] = true;
        endpoint_mask[cand.end_pos] = true;
        remaining -= k;
        accepted.push((cand.start_pos, cand.end_pos, cand.removed_positions));
    }

    accepted.sort_by_key(|(s, _, _)| *s);
    accepted
}

/// Detect non-overlapping bay-shaped embayed sections in `poly`.
///
/// If `remove_spikes_angle_deg` is `Some(ang)`, runs full iterative spike removal first
/// while tracking original vertex indices across every pass so preview indices match
/// [`remove_embayed_sections_auto`].
pub fn detect_embayed_sections(
    poly: &Polyline3D,
    max_neck_width: f64,
    remove_spikes_angle_deg: Option<f64>,
) -> Result<Vec<EmbayedRegion>, GeomError> {
    validate_embayed_params(poly, max_neck_width, remove_spikes_angle_deg)?;

    let mut working_poly = poly.clone();
    let mut working_indices: Vec<usize> = (0..poly.vertices.len()).collect();

    if let Some(ang) = remove_spikes_angle_deg {
        loop {
            let spikes = identify_spike_indices(&working_poly, ang)?;
            if spikes.is_empty() {
                break;
            }
            working_poly = delete_polyline_vertices(&working_poly, &spikes)?;
            let mut spike_mask = vec![false; working_indices.len()];
            for idx in spikes {
                if let Some(slot) = spike_mask.get_mut(idx) {
                    *slot = true;
                }
            }
            working_indices = working_indices
                .into_iter()
                .enumerate()
                .filter_map(|(pos, orig)| (!spike_mask[pos]).then_some(orig))
                .collect();
        }
    }

    let bays = detect_embayed_positions_on_working(&working_poly, max_neck_width);
    let regions = bays
        .into_iter()
        .map(|(start_pos, end_pos, removed_pos)| {
            let mut removed_indices: Vec<usize> = removed_pos
                .into_iter()
                .map(|pos| working_indices[pos])
                .collect();
            removed_indices.sort_unstable();
            EmbayedRegion {
                removed_indices,
                start_idx: working_indices[start_pos],
                end_idx: working_indices[end_pos],
            }
        })
        .collect();

    Ok(regions)
}

/// Automatically remove embayed sections (optionally preceded by iterative spike removal),
/// returning `(cleaned_polyline, total_removed_count)`.
pub fn remove_embayed_sections_auto(
    poly: &Polyline3D,
    max_neck_width: f64,
    remove_spikes_angle_deg: Option<f64>,
) -> Result<(Polyline3D, usize), GeomError> {
    validate_embayed_params(poly, max_neck_width, remove_spikes_angle_deg)?;

    let (after_spikes, spike_removed) = if let Some(ang) = remove_spikes_angle_deg {
        remove_spikes(poly, ang)?
    } else {
        (poly.clone(), 0)
    };

    let bays = detect_embayed_positions_on_working(&after_spikes, max_neck_width);
    let mut to_remove = Vec::new();
    for (_, _, positions) in bays {
        to_remove.extend(positions);
    }
    if to_remove.is_empty() {
        return Ok((after_spikes, spike_removed));
    }
    let embayed_removed = to_remove.len();
    let cleaned = delete_polyline_vertices(&after_spikes, &to_remove)?;
    Ok((cleaned, spike_removed + embayed_removed))
}

/// Manually remove intermediate vertices between `start_idx` and `end_idx`.
///
/// - On open polylines, removes `(min(start, end) + 1)..max(start, end)`.
/// - On closed polygons, removes the shorter XY arc between `start_idx` and `end_idx`
///   when `keep_alternate == false` (tie-breaking on forward `start -> end`), or the
///   complementary arc when `keep_alternate == true`.
pub fn remove_embayed_section_manual(
    poly: &Polyline3D,
    start_idx: usize,
    end_idx: usize,
    keep_alternate: bool,
) -> Result<Polyline3D, GeomError> {
    validate_polyline_min(poly)?;
    let n = poly.vertices.len();
    if start_idx >= n || end_idx >= n || start_idx == end_idx {
        return Err(GeomError::InvalidParameter(format!(
            "invalid manual embayed indices ({start_idx}, {end_idx}) for {n} vertices"
        )));
    }

    if !poly.closed {
        let lo = start_idx.min(end_idx);
        let hi = start_idx.max(end_idx);
        let to_remove: Vec<usize> = ((lo + 1)..hi).collect();
        return delete_polyline_vertices(poly, &to_remove);
    }

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let pts: Vec<Vec2> = poly
        .vertices
        .iter()
        .map(|&v| frame.to_local_2d(v.xy()))
        .collect();

    let arc_length_xy = |from: usize, to: usize| -> (f64, Vec<usize>) {
        let mut len = 0.0;
        let mut cur = from;
        let mut intermediate = Vec::new();
        for _ in 0..n {
            let nxt = (cur + 1) % n;
            len += pts[cur].distance(pts[nxt]);
            if nxt == to {
                break;
            }
            intermediate.push(nxt);
            cur = nxt;
        }
        (len, intermediate)
    };

    let (fwd_len, fwd_inter) = arc_length_xy(start_idx, end_idx);
    let (bwd_len, bwd_inter) = arc_length_xy(end_idx, start_idx);

    let fwd_is_default = fwd_len <= bwd_len + COINCIDENT_EPS;
    let remove_fwd = if keep_alternate {
        !fwd_is_default
    } else {
        fwd_is_default
    };

    let to_remove = if remove_fwd { fwd_inter } else { bwd_inter };
    delete_polyline_vertices(poly, &to_remove)
}

// ---------------------------------------------------------------------------
// 2. Smooth String
// ---------------------------------------------------------------------------

/// Default fast smoothing using 2-pass Chaikin corner-cutting inside [`LocalFrame`].
///
/// Preserves exact open string endpoints (`v[0]`, `v[n-1]`), smoothly interpolates `Z`,
/// and wraps closed polygons seamlessly.
pub fn smooth_string_default(poly: &Polyline3D) -> Result<Polyline3D, GeomError> {
    validate_polyline_min(poly)?;
    let n = poly.vertices.len();
    if !poly.closed && n == 2 {
        return Ok(poly.clone());
    }

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let mut pts: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();

    for _pass in 0..2 {
        let m = pts.len();
        let mut next = Vec::with_capacity(m * 2);
        if poly.closed {
            for i in 0..m {
                let p = pts[i];
                let q = pts[(i + 1) % m];
                next.push(p.scale(0.75) + q.scale(0.25));
                next.push(p.scale(0.25) + q.scale(0.75));
            }
        } else {
            next.push(pts[0]);
            for i in 0..(m - 1) {
                let p = pts[i];
                let q = pts[i + 1];
                if i > 0 {
                    next.push(p.scale(0.75) + q.scale(0.25));
                }
                if i + 1 < m - 1 {
                    next.push(p.scale(0.25) + q.scale(0.75));
                }
            }
            next.push(pts[m - 1]);
        }
        pts = next;
    }

    let mut world: Vec<Vec3> = pts.into_iter().map(|p| frame.to_world(p)).collect();
    if !poly.closed {
        if let (Some(first), Some(last)) = (poly.vertices.first(), poly.vertices.last()) {
            if let Some(slot) = world.first_mut() {
                *slot = *first;
            }
            if let Some(slot) = world.last_mut() {
                *slot = *last;
            }
        }
    }
    Ok(clone_with_vertices(poly, world, poly.closed))
}

#[inline]
fn eval_uniform_cubic_bspline(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f64) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    let omt = 1.0 - t;
    let w0 = (omt * omt * omt) / 6.0;
    let w1 = (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0;
    let w2 = (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0;
    let w3 = t3 / 6.0;
    p0.scale(w0) + p1.scale(w1) + p2.scale(w2) + p3.scale(w3)
}

/// Smooth approximation via uniform cubic B-spline resampling targeting
/// `round(n * sampling_factor)` vertices (`>= n`), preserving open endpoints and `closed`.
pub fn smooth_approximation(
    poly: &Polyline3D,
    sampling_factor: f64,
) -> Result<Polyline3D, GeomError> {
    validate_polyline_min(poly)?;
    if !sampling_factor.is_finite() || sampling_factor < 1.0 {
        return Err(GeomError::InvalidParameter(format!(
            "sampling_factor must be finite and >= 1.0, got {sampling_factor}"
        )));
    }

    let n = poly.vertices.len();
    let target_n = ((n as f64) * sampling_factor)
        .round()
        .clamp(n as f64, 100_000.0) as usize;

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let pts: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();

    let mut world = Vec::with_capacity(target_n);

    if poly.closed {
        for k in 0..target_n {
            let u = (k as f64) * (n as f64) / (target_n as f64);
            let span = (u.floor() as usize).min(n - 1);
            let t = u - (span as f64);
            let p0 = pts[(span + n - 1) % n];
            let p1 = pts[span];
            let p2 = pts[(span + 1) % n];
            let p3 = pts[(span + 2) % n];
            world.push(frame.to_world(eval_uniform_cubic_bspline(p0, p1, p2, p3, t)));
        }
    } else {
        let p_before = pts[0].scale(2.0) - pts[1];
        let p_after = pts[n - 1].scale(2.0) - pts[n - 2];
        let get_ctrl = |idx: isize| -> Vec3 {
            if idx < 0 {
                p_before
            } else if idx as usize >= n {
                p_after
            } else {
                pts[idx as usize]
            }
        };

        let spans = (n - 1) as f64;
        for k in 0..target_n {
            if k == 0 {
                world.push(poly.vertices[0]);
                continue;
            }
            if k + 1 == target_n {
                world.push(poly.vertices[n - 1]);
                continue;
            }
            let u = ((k as f64) / ((target_n - 1) as f64)) * spans;
            let span = (u.floor() as usize).min(n - 2);
            let t = u - (span as f64);
            let si = span as isize;
            let p0 = get_ctrl(si - 1);
            let p1 = get_ctrl(si);
            let p2 = get_ctrl(si + 1);
            let p3 = get_ctrl(si + 2);
            world.push(frame.to_world(eval_uniform_cubic_bspline(p0, p1, p2, p3, t)));
        }
    }

    Ok(clone_with_vertices(poly, world, poly.closed))
}

/// Construct a cubic Bezier curve passing through every original vertex of `poly`,
/// placing control handles perpendicular to the angle bisector (along smoothed tangents),
/// and enforcing the hard output vertex cap of `4093`.
pub fn smooth_line_bezier(
    poly: &Polyline3D,
    sample_factor: f64,
    vertex_multiplier: usize,
) -> Result<BezierSmoothResult, GeomError> {
    validate_polyline_min(poly)?;
    if !sample_factor.is_finite() || sample_factor <= 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "sample_factor must be finite and > 0, got {sample_factor}"
        )));
    }
    if vertex_multiplier < 1 {
        return Err(GeomError::InvalidParameter(
            "vertex_multiplier must be >= 1".to_string(),
        ));
    }
    let n = poly.vertices.len();
    if n > MAX_BEZIER_SMOOTH_VERTICES {
        return Err(GeomError::InvalidParameter(format!(
            "input vertex count {n} exceeds Bezier cap {MAX_BEZIER_SMOOTH_VERTICES}"
        )));
    }

    let seg_count = poly.segment_count();
    let extra_end = usize::from(!poly.closed);
    if seg_count + extra_end > MAX_BEZIER_SMOOTH_VERTICES {
        return Err(GeomError::InvalidParameter(format!(
            "input segment count {seg_count} exceeds Bezier vertex cap {MAX_BEZIER_SMOOTH_VERTICES}"
        )));
    }

    let max_mult = ((MAX_BEZIER_SMOOTH_VERTICES - extra_end) / seg_count).max(1);
    let effective_multiplier = vertex_multiplier.min(max_mult).max(1);

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let pts: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();

    let mut c_in = pts.clone();
    let mut c_out = pts.clone();
    let scale_k = (sample_factor / 10.0) * 0.5;

    for i in 0..n {
        if !poly.closed && i == 0 {
            let d = pts[1] - pts[0];
            let len = d.length();
            if len > ZERO_LEN_EPS {
                let u = d.scale(1.0 / len);
                c_out[0] = pts[0] + u.scale(scale_k * len);
            }
            continue;
        }
        if !poly.closed && i == n - 1 {
            let d = pts[n - 1] - pts[n - 2];
            let len = d.length();
            if len > ZERO_LEN_EPS {
                let u = d.scale(1.0 / len);
                c_in[n - 1] = pts[n - 1] - u.scale(scale_k * len);
            }
            continue;
        }

        let prev_pt = pts[(i + n - 1) % n];
        let curr_pt = pts[i];
        let next_pt = pts[(i + 1) % n];

        let d_in = curr_pt - prev_pt;
        let d_out = next_pt - curr_pt;
        let len_in = d_in.length();
        let len_out = d_out.length();
        if len_in <= ZERO_LEN_EPS || len_out <= ZERO_LEN_EPS {
            continue;
        }

        let u_in = d_in.scale(1.0 / len_in);
        let u_out = d_out.scale(1.0 / len_out);
        let sum = u_in + u_out;
        let sum_len = sum.length();
        if sum_len <= ZERO_LEN_EPS {
            // 180° U-turn: deterministic zero-offset fallback (no NaN).
            continue;
        }

        let tangent = sum.scale(1.0 / sum_len);
        let dist = scale_k * len_in.min(len_out);
        c_in[i] = curr_pt - tangent.scale(dist);
        c_out[i] = curr_pt + tangent.scale(dist);
    }

    let total_verts = seg_count * effective_multiplier + extra_end;
    let mut out_verts = Vec::with_capacity(total_verts);
    let mut control_points = Vec::with_capacity(seg_count * 2);

    for i in 0..seg_count {
        let next_idx = (i + 1) % n;
        let p0 = pts[i];
        let p1 = c_out[i];
        let p2 = c_in[next_idx];
        let p3 = pts[next_idx];

        control_points.push(frame.to_world(p1));
        control_points.push(frame.to_world(p2));

        out_verts.push(poly.vertices[i]);
        for k in 1..effective_multiplier {
            let t = (k as f64) / (effective_multiplier as f64);
            let u = 1.0 - t;
            let u2 = u * u;
            let t2 = t * t;
            let b = p0.scale(u2 * u)
                + p1.scale(3.0 * u2 * t)
                + p2.scale(3.0 * u * t2)
                + p3.scale(t2 * t);
            out_verts.push(frame.to_world(b));
        }
    }

    if !poly.closed {
        out_verts.push(poly.vertices[n - 1]);
    }

    Ok(BezierSmoothResult {
        polyline: clone_with_vertices(poly, out_verts, poly.closed),
        control_points,
        effective_multiplier,
    })
}

// ---------------------------------------------------------------------------
// 3. Clip to Polygon
// ---------------------------------------------------------------------------

/// Point classification against a 2D [`BoundaryPolygon`] under [`ClipPolygonMode`].
pub fn clip_point_to_polygon_2d(
    point: Vec3,
    boundary: &BoundaryPolygon,
    mode: ClipPolygonMode,
) -> bool {
    if !point.is_finite() {
        return false;
    }
    match mode {
        ClipPolygonMode::DeleteOutside => boundary.contains_point_2d(point.xy()),
        ClipPolygonMode::DeleteInside => !boundary.contains_point_2d(point.xy()),
        ClipPolygonMode::KeepBoth => true,
    }
}

/// Returns `true` iff `poly` intersects, touches, lies inside, or (if closed) encloses
/// `boundary` in 2D XY projection. Used for [`ClipScope::FenceElements`].
pub fn polyline_touches_or_inside_polygon_2d(
    poly: &Polyline3D,
    boundary: &BoundaryPolygon,
) -> bool {
    if poly.vertices.is_empty() || boundary.exterior.len() < 3 {
        return false;
    }
    if poly.vertices.iter().any(|v| !v.is_finite()) {
        return false;
    }
    let Some(b_bb) = boundary.aabb() else {
        return false;
    };
    let mut p_pts_2d = poly.vertices.iter().map(|v| v.xy());
    let Some(first_2d) = p_pts_2d.next() else {
        return false;
    };
    let mut p_bb = Aabb2::new(first_2d, first_2d);
    for p in p_pts_2d {
        p_bb.expand_point(p);
    }
    if !p_bb.intersects(b_bb) {
        return false;
    }

    for &v in &poly.vertices {
        if boundary.contains_point_2d(v.xy()) {
            return true;
        }
    }

    let Some(frame) = LocalFrame::from_points(&poly.vertices) else {
        return false;
    };
    let poly_local: Vec<Vec2> = poly
        .vertices
        .iter()
        .map(|&v| frame.to_local_2d(v.xy()))
        .collect();
    let ext_local: Vec<Vec2> = boundary
        .exterior
        .iter()
        .map(|&p| frame.to_local_2d(p))
        .collect();
    let holes_local: Vec<Vec<Vec2>> = boundary
        .holes
        .iter()
        .map(|h| h.iter().map(|&p| frame.to_local_2d(p)).collect())
        .collect();

    let p_segs = poly.segment_count();
    let pn = poly_local.len();
    for i in 0..p_segs {
        let a0 = poly_local[i];
        let a1 = poly_local[(i + 1) % pn];
        let en = ext_local.len();
        for j in 0..en {
            let b0 = ext_local[j];
            let b1 = ext_local[(j + 1) % en];
            if segments_intersect_or_touch_2d(a0, a1, b0, b1, COINCIDENT_EPS) {
                return true;
            }
        }
        for hole in &holes_local {
            let hn = hole.len();
            if hn < 3 {
                continue;
            }
            for j in 0..hn {
                let b0 = hole[j];
                let b1 = hole[(j + 1) % hn];
                if segments_intersect_or_touch_2d(a0, a1, b0, b1, COINCIDENT_EPS) {
                    return true;
                }
            }
        }
    }

    if poly.closed && pn >= 3 {
        for &bp in &ext_local {
            if point_in_ring_2d_local(bp, &poly_local) {
                return true;
            }
        }
    }

    false
}

fn validate_boundary_for_clip(boundary: &BoundaryPolygon) -> Result<LocalFrame, GeomError> {
    if boundary.exterior.len() < 3 {
        return Err(GeomError::InvalidBoundaryPolygon(format!(
            "exterior requires at least 3 vertices, got {}",
            boundary.exterior.len()
        )));
    }
    for &p in &boundary.exterior {
        if !p.is_finite() {
            return Err(GeomError::NonFiniteCoordinate(p.x, p.y, 0.0));
        }
    }
    for (hi, hole) in boundary.holes.iter().enumerate() {
        if hole.len() < 3 {
            return Err(GeomError::InvalidBoundaryPolygon(format!(
                "hole[{hi}] requires at least 3 vertices, got {}",
                hole.len()
            )));
        }
        for &p in hole {
            if !p.is_finite() {
                return Err(GeomError::NonFiniteCoordinate(p.x, p.y, 0.0));
            }
        }
    }
    if boundary.area_2d() <= SLIVER_AREA_EPS {
        return Err(GeomError::InvalidBoundaryPolygon(
            "boundary polygon area must be > 1e-10 m^2".to_string(),
        ));
    }

    let inv = 1.0 / (boundary.exterior.len() as f64);
    let mut sx = 0.0;
    let mut sy = 0.0;
    for &p in &boundary.exterior {
        sx += p.x;
        sy += p.y;
    }
    Ok(LocalFrame::new(Vec3::new(sx * inv, sy * inv, 0.0)))
}

pub(crate) fn point_in_ring_2d_local(pt: Vec2, ring: &[Vec2]) -> bool {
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

fn clip_open_polyline_to_polygon(
    poly: &Polyline3D,
    boundary: &BoundaryPolygon,
    mode: ClipPolygonMode,
    frame: LocalFrame,
) -> Result<Vec<Polyline3D>, GeomError> {
    let ext_local: Vec<Vec2> = boundary
        .exterior
        .iter()
        .map(|&p| frame.to_local_2d(p))
        .collect();
    let holes_local: Vec<Vec<Vec2>> = boundary
        .holes
        .iter()
        .map(|h| h.iter().map(|&p| frame.to_local_2d(p)).collect())
        .collect();

    let n = poly.vertices.len();
    let local: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();

    let mut inside_chains: Vec<Vec<Vec3>> = Vec::new();
    let mut outside_chains: Vec<Vec<Vec3>> = Vec::new();
    let mut cur_inside: Option<Vec<Vec3>> = None;
    let mut cur_outside: Option<Vec<Vec3>> = None;

    let flush_chain = |chain_opt: &mut Option<Vec<Vec3>>, out: &mut Vec<Vec<Vec3>>| {
        if let Some(ch) = chain_opt.take() {
            if ch.len() >= 2 {
                out.push(ch);
            }
        }
    };

    let push_subseg =
        |chain_opt: &mut Option<Vec<Vec3>>, out: &mut Vec<Vec<Vec3>>, p0_w: Vec3, p1_w: Vec3| {
            if let Some(ch) = chain_opt.as_mut() {
                if let Some(&last) = ch.last() {
                    if dist_3d_local(frame, last, p0_w) <= COINCIDENT_EPS {
                        if dist_3d_local(frame, last, p1_w) > COINCIDENT_EPS {
                            ch.push(p1_w);
                        }
                        return;
                    }
                }
                flush_chain(chain_opt, out);
            }
            if dist_3d_local(frame, p0_w, p1_w) > COINCIDENT_EPS {
                *chain_opt = Some(vec![p0_w, p1_w]);
            }
        };

    let collect_ring_cuts = |a2: Vec2, b2: Vec2, ring: &[Vec2], ts: &mut Vec<f64>| {
        let m = ring.len();
        for j in 0..m {
            let e0 = ring[j];
            let e1 = ring[(j + 1) % m];
            if let Some((t1, _)) = segment_intersect_2d_params(a2, b2, e0, e1) {
                ts.push(t1);
            } else {
                if let Some(t) = point_on_segment_2d_param(e0, a2, b2, COINCIDENT_EPS) {
                    ts.push(t);
                }
                if let Some(t) = point_on_segment_2d_param(e1, a2, b2, COINCIDENT_EPS) {
                    ts.push(t);
                }
            }
        }
    };

    for i in 0..(n - 1) {
        let a = local[i];
        let b = local[i + 1];
        let mut ts = vec![0.0, 1.0];
        collect_ring_cuts(a.xy(), b.xy(), &ext_local, &mut ts);
        for hole in &holes_local {
            collect_ring_cuts(a.xy(), b.xy(), hole, &mut ts);
        }
        ts.sort_by(f64::total_cmp);
        let mut unique_ts: Vec<f64> = Vec::with_capacity(ts.len());
        for t in ts {
            if unique_ts
                .last()
                .is_none_or(|&prev| (t - prev).abs() > ZERO_LEN_EPS)
            {
                unique_ts.push(t);
            }
        }

        for pair in unique_ts.windows(2) {
            let t0 = pair[0];
            let t1 = pair[1];
            if t1 - t0 <= ZERO_LEN_EPS {
                continue;
            }
            let p0_local = a + (b - a).scale(t0);
            let p1_local = a + (b - a).scale(t1);
            let p0_w = if t0 == 0.0 {
                poly.vertices[i]
            } else {
                frame.to_world(p0_local)
            };
            let p1_w = if t1 == 1.0 {
                poly.vertices[i + 1]
            } else {
                frame.to_world(p1_local)
            };

            let mid_w = frame.to_world_2d((p0_local.xy() + p1_local.xy()).scale(0.5));
            let inside = boundary.contains_point_2d(mid_w);
            if inside {
                flush_chain(&mut cur_outside, &mut outside_chains);
                push_subseg(&mut cur_inside, &mut inside_chains, p0_w, p1_w);
            } else {
                flush_chain(&mut cur_inside, &mut inside_chains);
                push_subseg(&mut cur_outside, &mut outside_chains, p0_w, p1_w);
            }
        }
    }

    flush_chain(&mut cur_inside, &mut inside_chains);
    flush_chain(&mut cur_outside, &mut outside_chains);

    let chosen = match mode {
        ClipPolygonMode::DeleteOutside => inside_chains,
        ClipPolygonMode::DeleteInside => outside_chains,
        ClipPolygonMode::KeepBoth => {
            let mut all = inside_chains;
            all.extend(outside_chains);
            all
        }
    };

    let mut out = Vec::with_capacity(chosen.len());
    for verts in chosen {
        let mut total_len = 0.0;
        for w in verts.windows(2) {
            total_len += dist_3d_local(frame, w[0], w[1]);
        }
        if verts.len() >= 2 && total_len > COINCIDENT_EPS {
            out.push(clone_with_vertices(poly, verts, false));
        }
    }
    Ok(out)
}

pub(crate) struct ArrangementVertex {
    pub(crate) pos: Vec3,
    pub(crate) has_poly_z: bool,
}

pub(crate) fn weld_arrangement_pt(
    xy: Vec2,
    z: f64,
    from_poly: bool,
    verts: &mut Vec<ArrangementVertex>,
    buckets: &mut BTreeMap<(i64, i64), Vec<usize>>,
) -> usize {
    let inv = 1.0 / COINCIDENT_EPS;
    let tol_sq = COINCIDENT_EPS * COINCIDENT_EPS;
    let bx = (xy.x * inv).floor() as i64;
    let by = (xy.y * inv).floor() as i64;

    for dx in -1..=1 {
        for dy in -1..=1 {
            if let Some(cands) = buckets.get(&(bx + dx, by + dy)) {
                for &cid in cands {
                    if verts[cid].pos.xy().distance_sq(xy) <= tol_sq {
                        if from_poly && !verts[cid].has_poly_z {
                            verts[cid].pos.z = z;
                            verts[cid].has_poly_z = true;
                        }
                        return cid;
                    }
                }
            }
        }
    }

    let id = verts.len();
    verts.push(ArrangementVertex {
        pos: Vec3::new(xy.x, xy.y, z),
        has_poly_z: from_poly,
    });
    buckets.entry((bx, by)).or_default().push(id);
    id
}

pub(crate) fn interpolate_z_from_poly(
    pt: Vec2,
    poly_tris: &[[Vec3; 3]],
    poly_ring: &[Vec3],
    zero_frame: LocalFrame,
) -> f64 {
    for tri in poly_tris {
        let a = tri[0];
        let b = tri[1];
        let c = tri[2];
        let min_x = a.x.min(b.x).min(c.x) - 1e-9;
        let max_x = a.x.max(b.x).max(c.x) + 1e-9;
        let min_y = a.y.min(b.y).min(c.y) - 1e-9;
        let max_y = a.y.max(b.y).max(c.y) + 1e-9;
        if pt.x < min_x || pt.x > max_x || pt.y < min_y || pt.y > max_y {
            continue;
        }
        let tri_o = orient2d_raw(a.xy(), b.xy(), c.xy());
        let inside = if tri_o > 0.0 {
            orient2d_raw(a.xy(), b.xy(), pt) >= -1e-9
                && orient2d_raw(b.xy(), c.xy(), pt) >= -1e-9
                && orient2d_raw(c.xy(), a.xy(), pt) >= -1e-9
        } else if tri_o < 0.0 {
            orient2d_raw(a.xy(), b.xy(), pt) <= 1e-9
                && orient2d_raw(b.xy(), c.xy(), pt) <= 1e-9
                && orient2d_raw(c.xy(), a.xy(), pt) <= 1e-9
        } else {
            false
        };
        if inside {
            if let Some(z) = barycentric_z(pt, a, b, c, zero_frame) {
                return z;
            }
        }
    }

    // Nearest edge fallback
    let n = poly_ring.len();
    let mut best_d2 = f64::INFINITY;
    let mut best_z = poly_ring.first().map_or(0.0, |v| v.z);
    for i in 0..n {
        let a = poly_ring[i];
        let b = poly_ring[(i + 1) % n];
        let ab = b.xy() - a.xy();
        let len_sq = ab.length_sq();
        let (t, d2) = if len_sq <= ZERO_LEN_SQ_EPS {
            (0.0, pt.distance_sq(a.xy()))
        } else {
            let t = ((pt - a.xy()).dot(ab) / len_sq).clamp(0.0, 1.0);
            let proj = a.xy() + ab.scale(t);
            (t, pt.distance_sq(proj))
        };
        if d2 < best_d2 {
            best_d2 = d2;
            best_z = a.z + t * (b.z - a.z);
        }
    }
    best_z
}

pub(crate) fn build_poly_tris_local(poly_local: &[Vec3]) -> Vec<[Vec3; 3]> {
    let n = poly_local.len();
    if n < 3 {
        return Vec::new();
    }
    let edges: Vec<[u32; 2]> = (0..n)
        .map(|i| canonical_edge(i as u32, ((i + 1) % n) as u32))
        .collect();
    let Ok(cdt) = build_cdt(poly_local, &edges, 1e-12) else {
        return Vec::new();
    };
    let ring_2d: Vec<Vec2> = poly_local.iter().map(|v| v.xy()).collect();
    let mut tris = Vec::with_capacity(cdt.triangles.len());
    for &[i0, i1, i2] in &cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            cdt.vertex_vec3(i0),
            cdt.vertex_vec3(i1),
            cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        let cent = Vec2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        if point_in_ring_2d_local(cent, &ring_2d) {
            tris.push([a, b, c]);
        }
    }
    tris
}

fn clip_tri_half_plane(
    tri: [Vec3; 3],
    cut_val: f64,
    vertical: bool,
    keep_less_equal: bool,
) -> Vec<[Vec3; 3]> {
    let coord = |p: Vec3| if vertical { p.x } else { p.y };
    let is_in = |p: Vec3| {
        let c = coord(p);
        if keep_less_equal {
            c <= cut_val + 1e-12
        } else {
            c >= cut_val - 1e-12
        }
    };
    let intersect = |a: Vec3, b: Vec3| -> Vec3 {
        let ca = coord(a);
        let cb = coord(b);
        let denom = cb - ca;
        if denom.abs() <= 1e-18 {
            a
        } else {
            let t = ((cut_val - ca) / denom).clamp(0.0, 1.0);
            a + (b - a).scale(t)
        }
    };

    let mut poly: Vec<Vec3> = Vec::with_capacity(4);
    for i in 0..3 {
        let curr = tri[i];
        let prev = tri[(i + 2) % 3];
        let curr_in = is_in(curr);
        let prev_in = is_in(prev);
        if curr_in {
            if !prev_in {
                poly.push(intersect(prev, curr));
            }
            poly.push(curr);
        } else if prev_in {
            poly.push(intersect(prev, curr));
        }
    }

    let mut dedup: Vec<Vec3> = Vec::with_capacity(poly.len());
    for p in poly {
        if dedup
            .last()
            .is_none_or(|prev| prev.xy().distance_sq(p.xy()) > ZERO_LEN_SQ_EPS)
        {
            dedup.push(p);
        }
    }
    if dedup.len() >= 2 && dedup[0].xy().distance_sq(dedup[dedup.len() - 1].xy()) <= ZERO_LEN_SQ_EPS
    {
        dedup.pop();
    }

    let mut out = Vec::new();
    if dedup.len() < 3 {
        return out;
    }
    for k in 1..(dedup.len() - 1) {
        let a = dedup[0];
        let b = dedup[k];
        let c = dedup[k + 1];
        let area = 0.5 * orient2d_raw(a.xy(), b.xy(), c.xy()).abs();
        if area > 1e-14 {
            if orient2d_raw(a.xy(), b.xy(), c.xy()) >= 0.0 {
                out.push([a, b, c]);
            } else {
                out.push([a, c, b]);
            }
        }
    }
    out
}

fn find_strict_interior_point_of_hole(cw_hole: &[Vec3]) -> Vec2 {
    // Convert to CCW for ear-clipping check.
    let mut ring: Vec<Vec2> = cw_hole.iter().rev().map(|v| v.xy()).collect();
    if ring.len() < 3 {
        return Vec2::ZERO;
    }
    if signed_area_2d_local_vec2(&ring) < 0.0 {
        ring.reverse();
    }
    let m = ring.len();
    for i in 0..m {
        let prev = ring[(i + m - 1) % m];
        let curr = ring[i];
        let next = ring[(i + 1) % m];
        if orient2d_raw(prev, curr, next) <= 1e-12 {
            continue;
        }
        let mut empty = true;
        for (j, &p) in ring.iter().enumerate() {
            if j == (i + m - 1) % m || j == i || j == (i + 1) % m {
                continue;
            }
            if orient2d_raw(prev, curr, p) >= 0.0
                && orient2d_raw(curr, next, p) >= 0.0
                && orient2d_raw(next, prev, p) >= 0.0
            {
                empty = false;
                break;
            }
        }
        if empty {
            return Vec2::new(
                (prev.x + curr.x + next.x) / 3.0,
                (prev.y + curr.y + next.y) / 3.0,
            );
        }
    }

    let inv = 1.0 / (m as f64);
    let mut sx = 0.0;
    let mut sy = 0.0;
    for p in &ring {
        sx += p.x;
        sy += p.y;
    }
    Vec2::new(sx * inv, sy * inv)
}

pub(crate) fn extract_simple_rings_from_tris(
    tris: &[[Vec3; 3]],
    depth: usize,
    out_rings: &mut Vec<Vec<Vec3>>,
) {
    if tris.is_empty() {
        return;
    }

    let mut verts: Vec<Vec3> = Vec::new();
    let mut buckets: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let inv = 1.0 / COINCIDENT_EPS;
    let tol_sq = COINCIDENT_EPS * COINCIDENT_EPS;

    let mut weld = |p: Vec3| -> usize {
        let bx = (p.x * inv).floor() as i64;
        let by = (p.y * inv).floor() as i64;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(cands) = buckets.get(&(bx + dx, by + dy)) {
                    for &cid in cands {
                        if verts[cid].xy().distance_sq(p.xy()) <= tol_sq {
                            return cid;
                        }
                    }
                }
            }
        }
        let id = verts.len();
        verts.push(p);
        buckets.entry((bx, by)).or_default().push(id);
        id
    };

    let mut tri_idx_list: Vec<[usize; 3]> = Vec::with_capacity(tris.len());
    let mut edge_to_tris: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();

    for &t in tris {
        let i0 = weld(t[0]);
        let i1 = weld(t[1]);
        let i2 = weld(t[2]);
        if i0 == i1 || i1 == i2 || i2 == i0 {
            continue;
        }
        let ti = tri_idx_list.len();
        let ccw = if orient2d_raw(t[0].xy(), t[1].xy(), t[2].xy()) >= 0.0 {
            [i0, i1, i2]
        } else {
            [i0, i2, i1]
        };
        tri_idx_list.push(ccw);
        for k in 0..3 {
            let u = ccw[k];
            let v = ccw[(k + 1) % 3];
            let key = (u.min(v), u.max(v));
            edge_to_tris.entry(key).or_default().push(ti);
        }
    }

    if tri_idx_list.is_empty() {
        return;
    }

    let mut visited = vec![false; tri_idx_list.len()];
    let mut queue = VecDeque::new();

    for start_t in 0..tri_idx_list.len() {
        if visited[start_t] {
            continue;
        }
        visited[start_t] = true;
        queue.push_back(start_t);
        let mut comp_tris = Vec::new();
        while let Some(t) = queue.pop_front() {
            comp_tris.push(t);
            let vs = tri_idx_list[t];
            for k in 0..3 {
                let u = vs[k];
                let v = vs[(k + 1) % 3];
                if let Some(nbs) = edge_to_tris.get(&(u.min(v), u.max(v))) {
                    for &nb in nbs {
                        if !visited[nb] {
                            visited[nb] = true;
                            queue.push_back(nb);
                        }
                    }
                }
            }
        }

        // Collect uncancelled boundary half-edges of this component.
        let mut directed_counts: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for &ti in &comp_tris {
            let vs = tri_idx_list[ti];
            for k in 0..3 {
                let u = vs[k];
                let v = vs[(k + 1) % 3];
                *directed_counts.entry((u, v)).or_insert(0) += 1;
            }
        }

        let mut out_adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &(u, v) in directed_counts.keys() {
            if !directed_counts.contains_key(&(v, u)) {
                out_adj.entry(u).or_default().push(v);
            }
        }

        let mut used_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
        let all_edges: Vec<(usize, usize)> = out_adj
            .iter()
            .flat_map(|(&u, vs)| vs.iter().map(move |&v| (u, v)))
            .collect();

        let mut comp_outer = Vec::new();
        let mut comp_holes = Vec::new();

        for (su, sv) in all_edges {
            if used_edges.contains(&(su, sv)) {
                continue;
            }
            used_edges.insert((su, sv));
            let mut loop_ids = vec![su];
            let mut prev = su;
            let mut curr = sv;

            let max_steps = directed_counts.len() + 4;
            for _ in 0..max_steps {
                if curr == su {
                    break;
                }
                loop_ids.push(curr);
                let Some(nexts) = out_adj.get(&curr) else {
                    break;
                };
                let candidates: Vec<usize> = nexts
                    .iter()
                    .copied()
                    .filter(|&nxt| !used_edges.contains(&(curr, nxt)))
                    .collect();
                if candidates.is_empty() {
                    break;
                }
                let next_v = if candidates.len() == 1 {
                    candidates[0]
                } else {
                    // Pick outgoing edge turning sharpest right (smallest interior angle).
                    let in_dir = (verts[curr].xy() - verts[prev].xy()).scale(-1.0);
                    let in_ang = in_dir.y.atan2(in_dir.x);
                    let mut best = candidates[0];
                    let mut best_delta = f64::INFINITY;
                    for &cand in &candidates {
                        let out_dir = verts[cand].xy() - verts[curr].xy();
                        let out_ang = out_dir.y.atan2(out_dir.x);
                        let mut delta = out_ang - in_ang;
                        while delta <= 0.0 {
                            delta += std::f64::consts::TAU;
                        }
                        if delta < best_delta {
                            best_delta = delta;
                            best = cand;
                        }
                    }
                    best
                };
                used_edges.insert((curr, next_v));
                prev = curr;
                curr = next_v;
            }

            if curr != su || loop_ids.len() < 3 {
                continue;
            }

            let mut ring_verts: Vec<Vec3> = Vec::with_capacity(loop_ids.len());
            for id in loop_ids {
                let p = verts[id];
                if ring_verts
                    .last()
                    .is_none_or(|last| last.xy().distance_sq(p.xy()) > tol_sq)
                {
                    ring_verts.push(p);
                }
            }
            if ring_verts.len() >= 2
                && ring_verts[0]
                    .xy()
                    .distance_sq(ring_verts[ring_verts.len() - 1].xy())
                    <= tol_sq
            {
                ring_verts.pop();
            }
            if ring_verts.len() < 3 {
                continue;
            }

            let s_area = signed_area_2d_local_vec3(&ring_verts);
            if s_area.abs() < SLIVER_AREA_EPS {
                continue;
            }
            if s_area > 0.0 {
                comp_outer.push(ring_verts);
            } else {
                comp_holes.push(ring_verts);
            }
        }

        if comp_holes.is_empty() || depth >= 32 {
            out_rings.extend(comp_outer);
            continue;
        }

        // Partition component with hole(s) into >= 2 simple hole-free closed rings.
        let p_hole = find_strict_interior_point_of_hole(&comp_holes[0]);
        let comp_world_tris: Vec<[Vec3; 3]> = comp_tris
            .iter()
            .map(|&ti| {
                let vs = tri_idx_list[ti];
                [verts[vs[0]], verts[vs[1]], verts[vs[2]]]
            })
            .collect();

        let vertical = depth.is_multiple_of(2);
        let cut_val = if vertical { p_hole.x } else { p_hole.y };

        let mut left_tris = Vec::new();
        let mut right_tris = Vec::new();
        for tri in &comp_world_tris {
            left_tris.extend(clip_tri_half_plane(*tri, cut_val, vertical, true));
            right_tris.extend(clip_tri_half_plane(*tri, cut_val, vertical, false));
        }

        if left_tris.is_empty() || right_tris.is_empty() {
            let alt_vertical = !vertical;
            let alt_val = if alt_vertical { p_hole.x } else { p_hole.y };
            left_tris.clear();
            right_tris.clear();
            for tri in &comp_world_tris {
                left_tris.extend(clip_tri_half_plane(*tri, alt_val, alt_vertical, true));
                right_tris.extend(clip_tri_half_plane(*tri, alt_val, alt_vertical, false));
            }
        }

        if left_tris.is_empty() || right_tris.is_empty() {
            out_rings.extend(comp_outer);
        } else {
            extract_simple_rings_from_tris(&left_tris, depth + 1, out_rings);
            extract_simple_rings_from_tris(&right_tris, depth + 1, out_rings);
        }
    }
}

fn clip_closed_polygon_to_polygon(
    poly: &Polyline3D,
    boundary: &BoundaryPolygon,
    mode: ClipPolygonMode,
    frame: LocalFrame,
) -> Result<Vec<Polyline3D>, GeomError> {
    let poly_local_raw: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let mut poly_local = Vec::with_capacity(poly_local_raw.len());
    for v in poly_local_raw {
        if poly_local
            .last()
            .is_none_or(|prev: &Vec3| prev.xy().distance_sq(v.xy()) > ZERO_LEN_SQ_EPS)
        {
            poly_local.push(v);
        }
    }
    if poly_local.len() >= 2
        && poly_local[0]
            .xy()
            .distance_sq(poly_local[poly_local.len() - 1].xy())
            <= ZERO_LEN_SQ_EPS
    {
        poly_local.pop();
    }
    if poly_local.len() < 3 || signed_area_2d_local_vec3(&poly_local).abs() <= SLIVER_AREA_EPS {
        return Ok(Vec::new());
    }

    // Fast disjoint AABB check.
    let poly_bb = {
        let mut bb = Aabb2::new(poly_local[0].xy(), poly_local[0].xy());
        for v in &poly_local[1..] {
            bb.expand_point(v.xy());
        }
        bb
    };
    let ext_local: Vec<Vec2> = boundary
        .exterior
        .iter()
        .map(|&p| frame.to_local_2d(p))
        .collect();
    let bnd_bb = {
        let mut bb = Aabb2::new(ext_local[0], ext_local[0]);
        for &p in &ext_local[1..] {
            bb.expand_point(p);
        }
        bb
    };
    if !poly_bb.intersects(bnd_bb) {
        return match mode {
            ClipPolygonMode::DeleteOutside => Ok(Vec::new()),
            ClipPolygonMode::DeleteInside | ClipPolygonMode::KeepBoth => Ok(vec![poly.clone()]),
        };
    }

    let poly_tris = build_poly_tris_local(&poly_local);
    let zero_frame = LocalFrame::new(Vec3::ZERO);

    let mut verts: Vec<ArrangementVertex> = Vec::new();
    let mut buckets: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    // (u, v, is_poly_edge)
    let mut edges: Vec<(usize, usize, bool)> = Vec::new();

    // Add subject polygon edges.
    let pn = poly_local.len();
    let poly_ids: Vec<usize> = poly_local
        .iter()
        .map(|&v| weld_arrangement_pt(v.xy(), v.z, true, &mut verts, &mut buckets))
        .collect();
    for i in 0..pn {
        let u = poly_ids[i];
        let v = poly_ids[(i + 1) % pn];
        if u != v {
            edges.push((u, v, true));
        }
    }

    // Add boundary exterior + hole edges.
    let mut add_boundary_ring = |ring: &[Vec2]| {
        let ids: Vec<usize> = ring
            .iter()
            .map(|&p| {
                let z = interpolate_z_from_poly(p, &poly_tris, &poly_local, zero_frame);
                weld_arrangement_pt(p, z, false, &mut verts, &mut buckets)
            })
            .collect();
        let m = ids.len();
        for i in 0..m {
            let u = ids[i];
            let v = ids[(i + 1) % m];
            if u != v {
                edges.push((u, v, false));
            }
        }
    };
    add_boundary_ring(&ext_local);
    let holes_local: Vec<Vec<Vec2>> = boundary
        .holes
        .iter()
        .map(|h| h.iter().map(|&p| frame.to_local_2d(p)).collect())
        .collect();
    for h in &holes_local {
        add_boundary_ring(h);
    }

    // Planarize edges (crossings + vertex-on-edge touches).
    for _pass in 0..5 {
        let mut splits: Vec<Vec<(f64, usize)>> = vec![Vec::new(); edges.len()];
        let mut any_split = false;

        for i in 0..edges.len() {
            let (u1, v1, is_poly1) = edges[i];
            let a = verts[u1].pos.xy();
            let b = verts[v1].pos.xy();
            let bb1 = Aabb2::from_two_points(a, b);

            for j in (i + 1)..edges.len() {
                let (u2, v2, is_poly2) = edges[j];
                if (u1 == u2 && v1 == v2) || (u1 == v2 && v1 == u2) {
                    continue;
                }
                let c = verts[u2].pos.xy();
                let d = verts[v2].pos.xy();
                let bb2 = Aabb2::from_two_points(c, d);
                if bb1.max.x < bb2.min.x - COINCIDENT_EPS
                    || bb2.max.x < bb1.min.x - COINCIDENT_EPS
                    || bb1.max.y < bb2.min.y - COINCIDENT_EPS
                    || bb2.max.y < bb1.min.y - COINCIDENT_EPS
                {
                    continue;
                }

                // Check endpoint-on-edge splits (handles collinear overlaps & T-junctions).
                if u2 != u1 && u2 != v1 {
                    if let Some(t) = point_on_segment_2d_param(c, a, b, COINCIDENT_EPS) {
                        if t > 0.0
                            && t < 1.0
                            && c.distance(a) > COINCIDENT_EPS
                            && c.distance(b) > COINCIDENT_EPS
                        {
                            if is_poly1 && !verts[u2].has_poly_z {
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
                            if is_poly1 && !verts[v2].has_poly_z {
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
                            if is_poly2 && !verts[u1].has_poly_z {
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
                            if is_poly2 && !verts[v1].has_poly_z {
                                verts[v1].pos.z =
                                    verts[u2].pos.z + u * (verts[v2].pos.z - verts[u2].pos.z);
                                verts[v1].has_poly_z = true;
                            }
                            splits[j].push((u, v1));
                            any_split = true;
                        }
                    }
                }

                // Check interior crossings.
                if u1 != u2 && u1 != v2 && v1 != u2 && v1 != v2 {
                    if let Some((t1, t2)) = segment_intersect_2d_params(a, b, c, d) {
                        let p_xy = a + (b - a).scale(t1);
                        let (z, from_poly) = if is_poly1 {
                            (
                                verts[u1].pos.z + t1 * (verts[v1].pos.z - verts[u1].pos.z),
                                true,
                            )
                        } else if is_poly2 {
                            (
                                verts[u2].pos.z + t2 * (verts[v2].pos.z - verts[u2].pos.z),
                                true,
                            )
                        } else {
                            (
                                interpolate_z_from_poly(p_xy, &poly_tris, &poly_local, zero_frame),
                                false,
                            )
                        };
                        let vid = weld_arrangement_pt(p_xy, z, from_poly, &mut verts, &mut buckets);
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

        let mut next_map: BTreeMap<(usize, usize), bool> = BTreeMap::new();
        for (idx, &(u, v, is_poly)) in edges.iter().enumerate() {
            if splits[idx].is_empty() {
                if u != v {
                    let key = (u.min(v), u.max(v));
                    next_map
                        .entry(key)
                        .and_modify(|e| *e |= is_poly)
                        .or_insert(is_poly);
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
                        .and_modify(|e| *e |= is_poly)
                        .or_insert(is_poly);
                    prev = mid;
                }
            }
            if prev != v {
                let key = (prev.min(v), prev.max(v));
                next_map
                    .entry(key)
                    .and_modify(|e| *e |= is_poly)
                    .or_insert(is_poly);
            }
        }
        edges = next_map.into_iter().map(|((u, v), p)| (u, v, p)).collect();
    }

    let pts_3d: Vec<Vec3> = verts.iter().map(|v| v.pos).collect();
    let mut cdt_edges: Vec<[u32; 2]> = edges
        .iter()
        .filter(|&&(u, v, _)| u != v)
        .map(|&(u, v, _)| canonical_edge(u as u32, v as u32))
        .collect();
    cdt_edges.sort_unstable();
    cdt_edges.dedup();

    let cdt = build_cdt(&pts_3d, &cdt_edges, 1e-12)?;
    let poly_ring_2d: Vec<Vec2> = poly_local.iter().map(|v| v.xy()).collect();

    let mut inside_tris: Vec<[Vec3; 3]> = Vec::new();
    let mut outside_tris: Vec<[Vec3; 3]> = Vec::new();

    for &[i0, i1, i2] in &cdt.triangles {
        let (Some(a), Some(b), Some(c)) = (
            cdt.vertex_vec3(i0),
            cdt.vertex_vec3(i1),
            cdt.vertex_vec3(i2),
        ) else {
            continue;
        };
        if 0.5 * orient2d_raw(a.xy(), b.xy(), c.xy()).abs() <= 1e-14 {
            continue;
        }
        let cent = Vec2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        if !point_in_ring_2d_local(cent, &poly_ring_2d) {
            continue;
        }
        let in_boundary = point_in_ring_2d_local(cent, &ext_local)
            && !holes_local.iter().any(|h| point_in_ring_2d_local(cent, h));

        let ccw_tri = if orient2d_raw(a.xy(), b.xy(), c.xy()) >= 0.0 {
            [a, b, c]
        } else {
            [a, c, b]
        };

        if in_boundary {
            inside_tris.push(ccw_tri);
        } else {
            outside_tris.push(ccw_tri);
        }
    }

    let mut extracted_local_rings: Vec<Vec<Vec3>> = Vec::new();
    match mode {
        ClipPolygonMode::DeleteOutside => {
            extract_simple_rings_from_tris(&inside_tris, 0, &mut extracted_local_rings);
        }
        ClipPolygonMode::DeleteInside => {
            extract_simple_rings_from_tris(&outside_tris, 0, &mut extracted_local_rings);
        }
        ClipPolygonMode::KeepBoth => {
            extract_simple_rings_from_tris(&inside_tris, 0, &mut extracted_local_rings);
            extract_simple_rings_from_tris(&outside_tris, 0, &mut extracted_local_rings);
        }
    }

    let mut out = Vec::with_capacity(extracted_local_rings.len());
    for ring_local in extracted_local_rings {
        if ring_local.len() >= 3 && signed_area_2d_local_vec3(&ring_local).abs() >= SLIVER_AREA_EPS
        {
            let world_verts: Vec<Vec3> =
                ring_local.into_iter().map(|p| frame.to_world(p)).collect();
            out.push(clone_with_vertices(poly, world_verts, true));
        }
    }
    Ok(out)
}

/// Clip an open or closed [`Polyline3D`] in 2D XY projection against a [`BoundaryPolygon`]
/// (supporting holes) inside [`LocalFrame`], linearly interpolating `Z`.
///
/// Discards degenerate slivers (`< 2` open / `< 3` closed / area `< 1e-10 m²`).
/// For `DeleteInside` when `boundary` lies strictly inside a closed `poly`, partitions the
/// resulting annulus into `>= 2` simple non-overlapping closed `Polyline3D` rings.
pub fn clip_polyline_to_polygon_2d(
    poly: &Polyline3D,
    boundary: &BoundaryPolygon,
    mode: ClipPolygonMode,
) -> Result<Vec<Polyline3D>, GeomError> {
    validate_polyline_min(poly)?;
    let frame = validate_boundary_for_clip(boundary)?;

    if poly.closed {
        clip_closed_polygon_to_polygon(poly, boundary, mode, frame)
    } else {
        clip_open_polyline_to_polygon(poly, boundary, mode, frame)
    }
}

// ---------------------------------------------------------------------------
// 4. Set to Boundary
// ---------------------------------------------------------------------------

struct BoundaryHit {
    p_seg: usize,
    t: f64,
    point_world: Vec3,
}

fn collect_boundary_hits(
    p_local: &[Vec3],
    p_segs: usize,
    b_local: &[Vec3],
    b_segs: usize,
    frame: LocalFrame,
    z_mode: BoundaryZMode,
) -> Result<Vec<BoundaryHit>, GeomError> {
    let pn = p_local.len();
    let bn = b_local.len();
    let mut hits: Vec<BoundaryHit> = Vec::new();
    let mut total_intersections = 0usize;

    for p_seg in 0..p_segs {
        let a0 = p_local[p_seg];
        let a1 = p_local[(p_seg + 1) % pn];
        let r = a1.xy() - a0.xy();
        let r_len_sq = r.length_sq();
        if r_len_sq <= ZERO_LEN_SQ_EPS {
            continue;
        }
        for b_seg in 0..b_segs {
            let b0 = b_local[b_seg];
            let b1 = b_local[(b_seg + 1) % bn];
            let s = b1.xy() - b0.xy();
            let s_len_sq = s.length_sq();
            if s_len_sq <= ZERO_LEN_SQ_EPS {
                continue;
            }
            let denom = r.cross(s);
            let sin_angle = denom.abs() / (r_len_sq * s_len_sq).sqrt();
            if !sin_angle.is_finite() || sin_angle < PARALLEL_CROSS_EPS {
                // Parallel or collinear: do not divide by zero or inflate intersection count.
                continue;
            }
            let qmp = b0.xy() - a0.xy();
            let t = qmp.cross(s) / denom;
            let u = qmp.cross(r) / denom;
            if (-PARAM_EPS..=1.0 + PARAM_EPS).contains(&t)
                && (-PARAM_EPS..=1.0 + PARAM_EPS).contains(&u)
            {
                total_intersections += 1;
                if total_intersections > MAX_SET_BOUNDARY_INTERSECTIONS {
                    return Err(GeomError::InvalidParameter(format!(
                        "intersection count exceeds {MAX_SET_BOUNDARY_INTERSECTIONS} limit"
                    )));
                }
                let tc = t.clamp(0.0, 1.0);
                let uc = u.clamp(0.0, 1.0);
                let ix = a0.x + tc * r.x;
                let iy = a0.y + tc * r.y;
                let iz = match z_mode {
                    BoundaryZMode::UseOriginalZ => a0.z + tc * (a1.z - a0.z),
                    BoundaryZMode::UseBoundaryZ => b0.z + uc * (b1.z - b0.z),
                };
                let hit_world = frame.to_world(Vec3::new(ix, iy, iz));
                hits.push(BoundaryHit {
                    p_seg,
                    t: tc,
                    point_world: hit_world,
                });
            }
        }
    }

    Ok(hits)
}

/// Trim and/or extend an open [`Polyline3D`] (`poly`) to a reference `boundary` polyline/polygon
/// from the specified `side` (`StartSide` or `EndSide`), evaluated in [`LocalFrame`].
///
/// Returns `Ok(None)` if no applicable trim or forward-ray extend intersection exists (or if the
/// target end segment has zero XY length during extend). Rejects `> 1000` isolated intersections.
pub fn set_polyline_to_boundary(
    poly: &Polyline3D,
    boundary: &Polyline3D,
    side: PolylineSide,
    op: SetBoundaryOp,
    z_mode: BoundaryZMode,
) -> Result<Option<Polyline3D>, GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    if poly.closed {
        return Err(GeomError::InvalidParameter(
            "set_polyline_to_boundary requires an open polyline".to_string(),
        ));
    }
    if poly.vertices.len() < 2 {
        return Err(GeomError::InsufficientVertices {
            remaining: poly.vertices.len(),
            minimum: 2,
            closed: false,
        });
    }
    validate_polyline_min(boundary)?;

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let p_local: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let b_local: Vec<Vec3> = boundary
        .vertices
        .iter()
        .map(|&v| frame.to_local(v))
        .collect();

    let pn = p_local.len();
    let bn = b_local.len();
    let b_segs = boundary.segment_count();
    let hits = collect_boundary_hits(&p_local, pn - 1, &b_local, b_segs, frame, z_mode)?;

    if !hits.is_empty() && op != SetBoundaryOp::ExtendOnly {
        let chosen = match side {
            PolylineSide::StartSide => hits
                .iter()
                .min_by(|a, b| a.p_seg.cmp(&b.p_seg).then_with(|| a.t.total_cmp(&b.t))),
            PolylineSide::EndSide => hits
                .iter()
                .max_by(|a, b| a.p_seg.cmp(&b.p_seg).then_with(|| a.t.total_cmp(&b.t))),
        };

        if let Some(hit) = chosen {
            let mut new_verts = match side {
                PolylineSide::StartSide => {
                    let mut v = Vec::with_capacity(pn - hit.p_seg);
                    v.push(hit.point_world);
                    let rest_start = hit.p_seg + 1;
                    for &pt in &poly.vertices[rest_start..] {
                        if let Some(&prev) = v.last() {
                            if dist_3d_local(frame, prev, pt) <= COINCIDENT_EPS {
                                continue;
                            }
                        }
                        v.push(pt);
                    }
                    v
                }
                PolylineSide::EndSide => {
                    let mut v = poly.vertices[0..=hit.p_seg].to_vec();
                    if let Some(&last) = v.last() {
                        if dist_3d_local(frame, last, hit.point_world) <= COINCIDENT_EPS {
                            if let Some(slot) = v.last_mut() {
                                *slot = hit.point_world;
                            }
                        } else {
                            v.push(hit.point_world);
                        }
                    }
                    v
                }
            };

            new_verts =
                dedup_consecutive_3d_local(&new_verts, false, frame, BOUNDARY_TRIM_MIN_LEN_M);
            if new_verts.len() < 2
                || polyline_length_3d_local(&new_verts, frame) <= BOUNDARY_TRIM_MIN_LEN_M
            {
                return Err(GeomError::InsufficientVertices {
                    remaining: new_verts.len().min(1),
                    minimum: 2,
                    closed: false,
                });
            }
            return Ok(Some(clone_with_vertices(poly, new_verts, false)));
        }
    }

    if op == SetBoundaryOp::TrimOnly {
        return Ok(None);
    }

    // Extend: cast forward ray from chosen end segment.
    let (ray_from, ray_to) = match side {
        PolylineSide::StartSide => (p_local[1], p_local[0]),
        PolylineSide::EndSide => (p_local[pn - 2], p_local[pn - 1]),
    };
    let r = ray_to.xy() - ray_from.xy();
    let r_len_sq = r.length_sq();
    if r_len_sq <= ZERO_LEN_SQ_EPS {
        return Ok(None);
    }
    let r_len = r_len_sq.sqrt();

    let mut best_ext: Option<(f64, Vec3)> = None;
    for b_seg in 0..b_segs {
        let b0 = b_local[b_seg];
        let b1 = b_local[(b_seg + 1) % bn];
        let s = b1.xy() - b0.xy();
        let s_len_sq = s.length_sq();
        if s_len_sq <= ZERO_LEN_SQ_EPS {
            continue;
        }
        let denom = r.cross(s);
        let sin_angle = denom.abs() / (r_len * s_len_sq.sqrt());
        if !sin_angle.is_finite() || sin_angle < PARALLEL_CROSS_EPS {
            continue;
        }
        let qmp = b0.xy() - ray_to.xy();
        let t_ext = qmp.cross(s) / denom;
        let u = qmp.cross(r) / denom;
        if t_ext > PARAM_EPS && (-PARAM_EPS..=1.0 + PARAM_EPS).contains(&u) {
            let uc = u.clamp(0.0, 1.0);
            let ix = ray_to.x + t_ext * r.x;
            let iy = ray_to.y + t_ext * r.y;
            let iz = match z_mode {
                BoundaryZMode::UseOriginalZ => ray_to.z + t_ext * (ray_to.z - ray_from.z),
                BoundaryZMode::UseBoundaryZ => b0.z + uc * (b1.z - b0.z),
            };
            let hit_local = Vec3::new(ix, iy, iz);
            if hit_local.is_finite() && best_ext.as_ref().is_none_or(|(bt, _)| t_ext < *bt) {
                best_ext = Some((t_ext, hit_local));
            }
        }
    }

    let Some((_, hit_local)) = best_ext else {
        return Ok(None);
    };

    let hit_world = frame.to_world(hit_local);
    let mut out = poly.clone();
    match side {
        PolylineSide::StartSide => out.vertices[0] = hit_world,
        PolylineSide::EndSide => out.vertices[pn - 1] = hit_world,
    }
    Ok(Some(out))
}

/// Trim a closed [`Polyline3D`] polygon against a reference `boundary` polyline/polygon by
/// removing the perimeter arc between consecutive boundary intersections closest to
/// `trim_reference_point` (2D XY), automatically converting the remaining geometry into an
/// open polyline (`closed = false`), evaluated in [`LocalFrame`].
///
/// Returns `Ok(None)` if `op == SetBoundaryOp::ExtendOnly` (closed polygons cannot be extended)
/// or if fewer than 2 distinct boundary intersections exist. Rejects `> 1000` isolated
/// intersections.
pub fn trim_closed_polygon_to_boundary(
    poly: &Polyline3D,
    boundary: &Polyline3D,
    trim_reference_point: Vec3,
    op: SetBoundaryOp,
    z_mode: BoundaryZMode,
) -> Result<Option<Polyline3D>, GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    validate_vec3(trim_reference_point)?;
    if !poly.closed {
        return Err(GeomError::InvalidParameter(
            "trim_closed_polygon_to_boundary requires a closed polygon".to_string(),
        ));
    }
    if poly.vertices.len() < 3 {
        return Err(GeomError::InsufficientVertices {
            remaining: poly.vertices.len(),
            minimum: 3,
            closed: true,
        });
    }
    validate_polyline_min(boundary)?;

    if op == SetBoundaryOp::ExtendOnly {
        return Ok(None);
    }

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let p_local: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let b_local: Vec<Vec3> = boundary
        .vertices
        .iter()
        .map(|&v| frame.to_local(v))
        .collect();

    let pn = p_local.len();
    let b_segs = boundary.segment_count();
    let mut hits = collect_boundary_hits(&p_local, pn, &b_local, b_segs, frame, z_mode)?;

    hits.sort_by(|a, b| a.p_seg.cmp(&b.p_seg).then_with(|| a.t.total_cmp(&b.t)));
    let mut unique_hits: Vec<BoundaryHit> = Vec::with_capacity(hits.len());
    for hit in hits {
        if unique_hits.last().is_none_or(|prev| {
            frame
                .to_local_2d(prev.point_world.xy())
                .distance(frame.to_local_2d(hit.point_world.xy()))
                > BOUNDARY_TRIM_MIN_LEN_M
        }) {
            unique_hits.push(hit);
        }
    }
    if unique_hits.len() >= 2
        && frame
            .to_local_2d(unique_hits[0].point_world.xy())
            .distance(frame.to_local_2d(unique_hits[unique_hits.len() - 1].point_world.xy()))
            <= COINCIDENT_EPS
    {
        unique_hits.pop();
    }

    let k = unique_hits.len();
    if k < 2 {
        return Ok(None);
    }

    // Project `trim_reference_point` onto the polygon perimeter in 2D XY to identify which arc to trim.
    let ref_2d = frame.to_local_2d(trim_reference_point.xy());
    let mut best_d2 = f64::INFINITY;
    let mut best_seg = 0usize;
    let mut best_t = 0.0f64;
    for seg in 0..pn {
        let a = p_local[seg].xy();
        let b = p_local[(seg + 1) % pn].xy();
        let ab = b - a;
        let len_sq = ab.length_sq();
        let t = if len_sq <= ZERO_LEN_SQ_EPS {
            0.0
        } else {
            ((ref_2d - a).dot(ab) / len_sq).clamp(0.0, 1.0)
        };
        let proj = a + ab.scale(t);
        let d2 = ref_2d.distance_sq(proj);
        if d2 < best_d2 {
            best_d2 = d2;
            best_seg = seg;
            best_t = t;
        }
    }

    // Locate arc `c` (`unique_hits[c] -> unique_hits[(c + 1) % k]`) containing `(best_seg, best_t)`.
    let mut remove_arc = k - 1;
    for (idx, h) in unique_hits.iter().enumerate() {
        let cmp = h.p_seg.cmp(&best_seg).then_with(|| h.t.total_cmp(&best_t));
        if cmp != std::cmp::Ordering::Greater {
            remove_arc = idx;
        } else {
            break;
        }
    }

    let h_start = &unique_hits[(remove_arc + 1) % k];
    let h_end = &unique_hits[remove_arc];
    let h_start_2d = frame.to_local_2d(h_start.point_world.xy());
    let h_end_2d = frame.to_local_2d(h_end.point_world.xy());

    let mut new_verts = Vec::with_capacity(pn + 2);
    new_verts.push(h_start.point_world);

    let same_seg_forward = h_start.p_seg == h_end.p_seg && h_start.t <= h_end.t;
    if !same_seg_forward {
        let mut idx = (h_start.p_seg + 1) % pn;
        loop {
            let pt = poly.vertices[idx];
            let pt_2d = frame.to_local_2d(pt.xy());
            // Keep boundary-resolved Z at endpoints if a boundary passes through a polygon vertex.
            let coincides_start =
                new_verts.len() == 1 && pt_2d.distance(h_start_2d) <= COINCIDENT_EPS;
            let coincides_end = idx == h_end.p_seg && pt_2d.distance(h_end_2d) <= COINCIDENT_EPS;
            if !coincides_start && !coincides_end {
                new_verts.push(pt);
            }
            if idx == h_end.p_seg {
                break;
            }
            idx = (idx + 1) % pn;
        }
    }

    new_verts.push(h_end.point_world);
    new_verts = dedup_consecutive_3d_local(&new_verts, false, frame, BOUNDARY_TRIM_MIN_LEN_M);
    if new_verts.len() < 2 || polyline_length_3d_local(&new_verts, frame) <= BOUNDARY_TRIM_MIN_LEN_M
    {
        return Err(GeomError::InsufficientVertices {
            remaining: new_verts.len().min(1),
            minimum: 2,
            closed: false,
        });
    }

    Ok(Some(clone_with_vertices(poly, new_verts, false)))
}

fn polyline_length_3d_local(verts: &[Vec3], frame: LocalFrame) -> f64 {
    verts
        .windows(2)
        .map(|w| dist_3d_local(frame, w[0], w[1]))
        .sum()
}

/// Helper: project `ref_pt` (world) onto polyline `p_local` (`p_segs` segments) in 2D XY
/// inside `frame`, returning `(best_seg, best_t)` along the polyline.
fn project_point_onto_polyline_2d_local(
    p_local: &[Vec3],
    p_segs: usize,
    ref_pt: Vec3,
    frame: LocalFrame,
) -> (usize, f64) {
    let pn = p_local.len();
    let ref_2d = frame.to_local_2d(ref_pt.xy());
    let mut best_d2 = f64::INFINITY;
    let mut best_seg = 0usize;
    let mut best_t = 0.0f64;
    for seg in 0..p_segs {
        let a = p_local[seg].xy();
        let b = p_local[(seg + 1) % pn].xy();
        let ab = b - a;
        let len_sq = ab.length_sq();
        let t = if len_sq <= ZERO_LEN_SQ_EPS {
            0.0
        } else {
            ((ref_2d - a).dot(ab) / len_sq).clamp(0.0, 1.0)
        };
        let proj = a + ab.scale(t);
        let d2 = ref_2d.distance_sq(proj);
        if d2 < best_d2 {
            best_d2 = d2;
            best_seg = seg;
            best_t = t;
        }
    }
    (best_seg, best_t)
}

fn build_open_prefix_to_hit(
    poly: &Polyline3D,
    hit: &BoundaryHit,
    frame: LocalFrame,
) -> Option<Polyline3D> {
    let hit_2d = frame.to_local_2d(hit.point_world.xy());
    let mut verts = poly.vertices[0..=hit.p_seg].to_vec();
    if let Some(&last) = verts.last() {
        if frame.to_local_2d(last.xy()).distance(hit_2d) <= BOUNDARY_TRIM_MIN_LEN_M {
            if let Some(slot) = verts.last_mut() {
                *slot = hit.point_world;
            }
        } else {
            verts.push(hit.point_world);
        }
    }
    verts = dedup_consecutive_3d_local(&verts, false, frame, BOUNDARY_TRIM_MIN_LEN_M);
    if verts.len() < 2 || polyline_length_3d_local(&verts, frame) <= BOUNDARY_TRIM_MIN_LEN_M {
        return None;
    }
    Some(clone_with_vertices(poly, verts, false))
}

fn build_open_suffix_from_hit(
    poly: &Polyline3D,
    hit: &BoundaryHit,
    frame: LocalFrame,
) -> Option<Polyline3D> {
    let hit_2d = frame.to_local_2d(hit.point_world.xy());
    let mut verts = Vec::with_capacity(poly.vertices.len() - hit.p_seg);
    verts.push(hit.point_world);
    for (offset, &pt) in poly.vertices[(hit.p_seg + 1)..].iter().enumerate() {
        if offset == 0 && frame.to_local_2d(pt.xy()).distance(hit_2d) <= BOUNDARY_TRIM_MIN_LEN_M {
            continue;
        }
        if let Some(&prev) = verts.last() {
            if dist_3d_local(frame, prev, pt) <= BOUNDARY_TRIM_MIN_LEN_M {
                continue;
            }
        }
        verts.push(pt);
    }
    verts = dedup_consecutive_3d_local(&verts, false, frame, BOUNDARY_TRIM_MIN_LEN_M);
    if verts.len() < 2 || polyline_length_3d_local(&verts, frame) <= BOUNDARY_TRIM_MIN_LEN_M {
        return None;
    }
    Some(clone_with_vertices(poly, verts, false))
}

/// Interactive `Set to Boundary` / `Trim to Boundary` / `Extend to Boundary` on an open
/// [`Polyline3D`] using the exact clicked `click_point` (2D XY) in [`LocalFrame`].
///
/// - When trimming and the polyline crosses `boundary` at multiple points (`h_0 < h_1 < ... < h_{k-1}`):
///   - Clicking before `h_0` trims the start span (`[v_0..h_0]`), returning 1 open polyline.
///   - Clicking after `h_{k-1}` trims the end span (`[h_{k-1}..v_{n-1}]`), returning 1 open polyline.
///   - Clicking an interior span between `h_i` and `h_{i+1}` removes only that clicked interior
///     span, returning up to 2 open polylines (`[v_0..h_i]` and `[h_{i+1}..v_{n-1}]`).
/// - When no intersections exist (or `op == SetBoundaryOp::ExtendOnly`), delegates to
///   [`set_polyline_to_boundary`] using `fallback_side`.
pub fn set_open_polyline_at_point_to_boundary(
    poly: &Polyline3D,
    boundary: &Polyline3D,
    click_point: Vec3,
    fallback_side: PolylineSide,
    op: SetBoundaryOp,
    z_mode: BoundaryZMode,
) -> Result<Option<Vec<Polyline3D>>, GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    validate_vec3(click_point)?;
    if poly.closed {
        return Err(GeomError::InvalidParameter(
            "set_open_polyline_at_point_to_boundary requires an open polyline".to_string(),
        ));
    }
    if poly.vertices.len() < 2 {
        return Err(GeomError::InsufficientVertices {
            remaining: poly.vertices.len(),
            minimum: 2,
            closed: false,
        });
    }
    validate_polyline_min(boundary)?;

    if op == SetBoundaryOp::ExtendOnly {
        return Ok(
            set_polyline_to_boundary(poly, boundary, fallback_side, op, z_mode)?.map(|p| vec![p]),
        );
    }

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let p_local: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let b_local: Vec<Vec3> = boundary
        .vertices
        .iter()
        .map(|&v| frame.to_local(v))
        .collect();

    let pn = p_local.len();
    let b_segs = boundary.segment_count();
    let mut hits = collect_boundary_hits(&p_local, pn - 1, &b_local, b_segs, frame, z_mode)?;

    if hits.is_empty() {
        if op == SetBoundaryOp::TrimOnly {
            return Ok(None);
        }
        return Ok(
            set_polyline_to_boundary(poly, boundary, fallback_side, op, z_mode)?.map(|p| vec![p]),
        );
    }

    hits.sort_by(|a, b| a.p_seg.cmp(&b.p_seg).then_with(|| a.t.total_cmp(&b.t)));
    let mut unique_hits: Vec<BoundaryHit> = Vec::with_capacity(hits.len());
    for hit in hits {
        if unique_hits.last().is_none_or(|prev| {
            frame
                .to_local_2d(prev.point_world.xy())
                .distance(frame.to_local_2d(hit.point_world.xy()))
                > BOUNDARY_TRIM_MIN_LEN_M
        }) {
            unique_hits.push(hit);
        }
    }

    let (best_seg, best_t) =
        project_point_onto_polyline_2d_local(&p_local, pn - 1, click_point, frame);

    // Count how many distinct boundary crossings precede `(best_seg, best_t)`.
    let mut hits_before = 0usize;
    for h in &unique_hits {
        let cmp = h.p_seg.cmp(&best_seg).then_with(|| h.t.total_cmp(&best_t));
        if cmp != std::cmp::Ordering::Greater {
            hits_before += 1;
        } else {
            break;
        }
    }

    let mut pieces: Vec<Polyline3D> = Vec::with_capacity(2);
    if hits_before == 0 {
        // Clicked before first hit -> trim start span [v0 .. h_0].
        if let Some(suffix) = build_open_suffix_from_hit(poly, &unique_hits[0], frame) {
            pieces.push(suffix);
        }
    } else if hits_before >= unique_hits.len() {
        // Clicked after last hit -> trim end span [h_{k-1} .. v_{n-1}].
        if let Some(prefix) =
            build_open_prefix_to_hit(poly, &unique_hits[unique_hits.len() - 1], frame)
        {
            pieces.push(prefix);
        }
    } else {
        // Clicked interior span between h_{hits_before - 1} and h_{hits_before}.
        if let Some(prefix) = build_open_prefix_to_hit(poly, &unique_hits[hits_before - 1], frame) {
            pieces.push(prefix);
        }
        if let Some(suffix) = build_open_suffix_from_hit(poly, &unique_hits[hits_before], frame) {
            pieces.push(suffix);
        }
    }

    // Returning `Ok(Some(vec![]))` signals that trimming removed the entire remaining span
    // (0 surviving pieces > 1 µm), so the caller can delete the element cleanly without leaving
    // a 1-vertex or microscopic stub behind.
    Ok(Some(pieces))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utm_pt(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(500_000.0 + x, 9_800_000.0 + y, z)
    }

    #[test]
    fn duplicate_points_and_guard() {
        let poly = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 10.0),
                utm_pt(1e-7, 0.0, 10.0),
                utm_pt(10.0, 0.0, 10.0),
                utm_pt(10.0, 10.0, 10.0),
                utm_pt(0.0, 0.0, 10.0),
            ],
            closed: true,
            layer: "L".to_string(),
            string_id: None,
        };
        let Ok((cleaned, removed)) = remove_duplicate_points(&poly, DEFAULT_DUPLICATE_POINT_TOL_M)
        else {
            panic!("expected valid duplicate removal");
        };
        assert_eq!(removed, 2);
        assert_eq!(cleaned.vertices.len(), 3);

        let too_small = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 0.0),
                utm_pt(0.0, 0.0, 0.0),
                utm_pt(1.0, 0.0, 0.0),
            ],
            closed: true,
            layer: "L".to_string(),
            string_id: None,
        };
        assert!(matches!(
            remove_duplicate_points(&too_small, 1e-6),
            Err(GeomError::InsufficientVertices {
                remaining: 2,
                minimum: 3,
                closed: true
            })
        ));
    }

    #[test]
    fn bezier_hard_cap_4093() {
        let verts: Vec<Vec3> = (0..500)
            .map(|i| utm_pt(i as f64 * 2.0, (i as f64 * 0.1).sin(), 10.0))
            .collect();
        let poly = Polyline3D {
            vertices: verts,
            closed: false,
            layer: "L".to_string(),
            string_id: None,
        };
        let Ok(res) = smooth_line_bezier(&poly, 6.0, 20) else {
            panic!("expected valid bezier");
        };
        assert!(res.polyline.vertices.len() <= MAX_BEZIER_SMOOTH_VERTICES);
        assert_eq!(res.effective_multiplier, 8);
    }

    #[test]
    fn clip_interior_hole_partitions_into_multiple_simple_rings() {
        let outer = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 100.0),
                utm_pt(100.0, 0.0, 100.0),
                utm_pt(100.0, 100.0, 100.0),
                utm_pt(0.0, 100.0, 100.0),
            ],
            closed: true,
            layer: "L".to_string(),
            string_id: None,
        };
        let inner_hole = BoundaryPolygon {
            exterior: vec![
                utm_pt(30.0, 30.0, 0.0).xy(),
                utm_pt(70.0, 30.0, 0.0).xy(),
                utm_pt(70.0, 70.0, 0.0).xy(),
                utm_pt(30.0, 70.0, 0.0).xy(),
            ],
            holes: Vec::new(),
        };
        let Ok(parts) =
            clip_polyline_to_polygon_2d(&outer, &inner_hole, ClipPolygonMode::DeleteInside)
        else {
            panic!("expected valid interior hole partition");
        };
        assert!(parts.len() >= 2);
        let frame = LocalFrame::from_points(&outer.vertices).unwrap_or(LocalFrame::new(Vec3::ZERO));
        let total_area: f64 = parts
            .iter()
            .map(|p| {
                assert!(p.closed);
                assert!(p.vertices.len() >= 3);
                let l: Vec<Vec3> = p.vertices.iter().map(|&v| frame.to_local(v)).collect();
                signed_area_2d_local_vec3(&l).abs()
            })
            .sum();
        assert!((total_area - (10_000.0 - 1_600.0)).abs() < 1e-9);
    }

    #[test]
    fn self_intersections_closed_and_open_utm() {
        let fig8 = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 10.0),
                utm_pt(10.0, 10.0, 20.0),
                utm_pt(10.0, 0.0, 30.0),
                utm_pt(0.0, 10.0, 40.0),
            ],
            closed: true,
            layer: "L".to_string(),
            string_id: None,
        };
        let cands = find_self_intersection_candidates(&fig8);
        assert_eq!(cands.len(), 2);
        assert!(
            cands[0]
                .intersection_point
                .distance_3d(utm_pt(5.0, 5.0, 15.0))
                < 1e-9
        );

        let open_loop = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 10.0),
                utm_pt(10.0, 10.0, 20.0),
                utm_pt(10.0, 0.0, 30.0),
                utm_pt(0.0, 10.0, 40.0),
                utm_pt(20.0, 10.0, 50.0),
            ],
            closed: false,
            layer: "L".to_string(),
            string_id: None,
        };
        let Ok((cleaned, loops)) = remove_open_string_self_intersections(&open_loop) else {
            panic!("expected open self-intersection removal");
        };
        assert_eq!(loops, 1);
        assert_eq!(cleaned.vertices.len(), 4);
        assert!(cleaned.vertices[1].distance_3d(utm_pt(5.0, 5.0, 15.0)) < 1e-9);
    }

    #[test]
    fn embayed_small_polygon_guard_and_spike_index_tracking() {
        // Small 4-vertex polygon inside max_neck_width must never collapse below 3 vertices.
        let small_poly = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 0.0),
                utm_pt(1.0, 0.0, 0.0),
                utm_pt(1.0, 1.0, 0.0),
                utm_pt(0.0, 1.0, 0.0),
            ],
            closed: true,
            layer: "L".to_string(),
            string_id: None,
        };
        let Ok(regions) = detect_embayed_sections(&small_poly, 10.0, None) else {
            panic!("expected valid detect");
        };
        assert!(regions.is_empty());

        // Polyline with a spike followed by a bay: preview count == applied count.
        let poly = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 0.0),
                utm_pt(5.0, 0.0, 0.0),
                utm_pt(5.0, 10.0, 0.0), // spike? 0 deg if backtracks; let's make a sharp spike
                utm_pt(5.05, 0.0, 0.0),
                utm_pt(10.0, 0.0, 0.0),
                utm_pt(10.2, 8.0, 0.0),
                utm_pt(12.0, 8.0, 0.0),
                utm_pt(11.8, 0.0, 0.0),
                utm_pt(20.0, 0.0, 0.0),
            ],
            closed: false,
            layer: "L".to_string(),
            string_id: None,
        };
        let Ok(spikes) = identify_spike_indices(&poly, 20.0) else {
            panic!("expected spikes");
        };
        let Ok(bay_regions) = detect_embayed_sections(&poly, 3.0, Some(20.0)) else {
            panic!("expected bay regions");
        };
        let bay_removed: usize = bay_regions.iter().map(|r| r.removed_indices.len()).sum();
        let Ok((cleaned, total_removed)) = remove_embayed_sections_auto(&poly, 3.0, Some(20.0))
        else {
            panic!("expected auto embayed removal");
        };
        assert_eq!(total_removed, spikes.len() + bay_removed);
        assert!(cleaned.vertices.len() >= 2);
    }

    #[test]
    fn bezier_uturn_and_zero_segment_no_nan() {
        let poly = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 0.0),
                utm_pt(10.0, 0.0, 0.0),
                utm_pt(10.0, 0.0, 0.0), // zero-length segment
                utm_pt(0.0, 0.0, 0.0),  // 180 deg U-turn
            ],
            closed: false,
            layer: "L".to_string(),
            string_id: None,
        };
        let Ok(res) = smooth_line_bezier(&poly, 6.0, 5) else {
            panic!("expected valid bezier on degenerate input");
        };
        assert!(res.polyline.vertices.iter().all(|v| v.is_finite()));
        assert!(res.control_points.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn set_to_boundary_zero_xy_and_collinear_and_trim_guard() {
        let boundary = Polyline3D {
            vertices: vec![utm_pt(10.0, -5.0, 20.0), utm_pt(10.0, 5.0, 40.0)],
            closed: false,
            layer: "B".to_string(),
            string_id: None,
        };
        let zero_end = Polyline3D {
            vertices: vec![
                utm_pt(0.0, 0.0, 10.0),
                utm_pt(5.0, 0.0, 10.0),
                utm_pt(5.0, 0.0, 15.0),
            ],
            closed: false,
            layer: "L".to_string(),
            string_id: None,
        };
        let Ok(ext_none) = set_polyline_to_boundary(
            &zero_end,
            &boundary,
            PolylineSide::EndSide,
            SetBoundaryOp::ExtendOnly,
            BoundaryZMode::UseOriginalZ,
        ) else {
            panic!("expected Ok(None) for zero-XY end segment");
        };
        assert!(ext_none.is_none());

        // Collinear boundary must not divide by zero or trip >1000 guard.
        let collinear = Polyline3D {
            vertices: vec![utm_pt(0.0, 0.0, 10.0), utm_pt(10.0, 0.0, 10.0)],
            closed: false,
            layer: "L".to_string(),
            string_id: None,
        };
        let collinear_b = Polyline3D {
            vertices: vec![utm_pt(2.0, 0.0, 50.0), utm_pt(8.0, 0.0, 50.0)],
            closed: false,
            layer: "B".to_string(),
            string_id: None,
        };
        let Ok(col_res) = set_polyline_to_boundary(
            &collinear,
            &collinear_b,
            PolylineSide::EndSide,
            SetBoundaryOp::SetAuto,
            BoundaryZMode::UseBoundaryZ,
        ) else {
            panic!("collinear must not error");
        };
        assert!(col_res.is_none());

        // TrimOnly leaving < 2 vertices returns InsufficientVertices.
        let trim_tip = Polyline3D {
            vertices: vec![utm_pt(0.0, 0.0, 10.0), utm_pt(10.0, 0.0, 10.0)],
            closed: false,
            layer: "L".to_string(),
            string_id: None,
        };
        assert!(matches!(
            set_polyline_to_boundary(
                &trim_tip,
                &boundary,
                PolylineSide::StartSide,
                SetBoundaryOp::TrimOnly,
                BoundaryZMode::UseOriginalZ,
            ),
            Err(GeomError::InsufficientVertices {
                remaining: 1,
                minimum: 2,
                closed: false
            })
        ));
    }
}
