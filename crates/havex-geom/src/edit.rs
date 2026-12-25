//! Pure `f64` CAD element editing operations (affine transforms, arrays, break,
//! subdivide, connect, continue, extend, drape, project, and parallel offset).
//!
//! All geometric calculations are performed inside a [`LocalFrame`] (origin at
//! the base point or input centroid) so large UTM coordinates
//! (`E ~ 500_000 m, N ~ 9_800_000 m`) retain sub-nanometer precision.

use crate::bvh::FlatBvh;
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::{orient2d_raw, segment_intersects_strict_raw};
use crate::raycast::pick_vertical;
use crate::section::{slice_surface_with_bvh, SectionPolyline};
use crate::tin::TinMesh;

/// Tolerance (in meters) used to detect coincident vertices/endpoints during
/// break and connect operations.
pub const EDIT_COINCIDENT_EPS: f64 = 1e-9;

/// Tolerance (in degrees) for treating a circular array sweep as a full 360° circle.
const FULL_CIRCLE_EPS_DEG: f64 = 1e-9;

/// Squared XY length threshold below which a segment is treated as zero-length in XY.
const ZERO_SEG_LEN_SQ_EPS: f64 = 1e-24;

/// Mode controlling how [`subdivide_polyline`] inserts interior vertices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SubdivideMode {
    /// Ensure every resulting segment has 3D length `<= L` (with `L > 0`).
    MaxLength(f64),
    /// Split every non-degenerate edge into exactly `N` equal segments (`N >= 1`).
    SegmentsPerEdge(usize),
}

/// Identifies one end of an open polyline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolylineEnd {
    Start,
    End,
}

/// Strategy for choosing which endpoints meet in [`connect_polylines`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectEndpoints {
    /// Automatically choose the closest pair of endpoints (measured in `LocalFrame`).
    AutoNearest,
    /// Connect the explicitly specified ends of the first and second polylines.
    Specified {
        first_end: PolylineEnd,
        second_end: PolylineEnd,
    },
}

#[inline]
fn validate_vec3(v: Vec3) -> Result<(), GeomError> {
    if !v.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(v.x, v.y, v.z));
    }
    Ok(())
}

fn validate_points(points: &[Vec3]) -> Result<(), GeomError> {
    if points.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &p in points {
        validate_vec3(p)?;
    }
    Ok(())
}

fn validate_polyline(vertices: &[Vec3]) -> Result<(), GeomError> {
    if vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    if vertices.len() < 2 {
        return Err(GeomError::InvalidParameter(
            "polyline requires at least 2 vertices".to_string(),
        ));
    }
    for &v in vertices {
        validate_vec3(v)?;
    }
    Ok(())
}

#[inline]
fn dist_3d_local(frame: LocalFrame, a: Vec3, b: Vec3) -> f64 {
    (frame.to_local(a) - frame.to_local(b)).length()
}

// ---------------------------------------------------------------------------
// 1. Affine transforms
// ---------------------------------------------------------------------------

/// Translate a single 3D point by `delta` inside a [`LocalFrame`] anchored at `point`.
pub fn translate_point(point: Vec3, delta: Vec3) -> Result<Vec3, GeomError> {
    validate_vec3(point)?;
    validate_vec3(delta)?;
    let frame = LocalFrame::new(point);
    let out = frame.to_world(frame.to_local(point) + delta);
    validate_vec3(out)?;
    Ok(out)
}

/// Translate a slice of 3D points by `delta` inside a [`LocalFrame`] anchored at the centroid.
pub fn translate_points(points: &[Vec3], delta: Vec3) -> Result<Vec<Vec3>, GeomError> {
    validate_points(points)?;
    validate_vec3(delta)?;
    let frame = LocalFrame::from_points(points).ok_or(GeomError::EmptyInput)?;
    let mut out = Vec::with_capacity(points.len());
    for &p in points {
        let translated = frame.to_world(frame.to_local(p) + delta);
        validate_vec3(translated)?;
        out.push(translated);
    }
    Ok(out)
}

/// Rotate a single 3D point counter-clockwise (CCW) by `angle_deg` degrees in the XY plane
/// around `base`. Elevation (`z`) is preserved unchanged.
///
/// Convention: positive `angle_deg` rotates CCW in the standard `(X = Easting, Y = Northing)`
/// plane:
/// - `x' = base.x + (x - base.x) * cos(θ) - (y - base.y) * sin(θ)`
/// - `y' = base.y + (x - base.x) * sin(θ) + (y - base.y) * cos(θ)`
/// - `z' = z`
pub fn rotate_xy_point(point: Vec3, base: Vec3, angle_deg: f64) -> Result<Vec3, GeomError> {
    validate_vec3(point)?;
    validate_vec3(base)?;
    if !angle_deg.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "rotation angle must be finite, got {angle_deg}"
        )));
    }
    let frame = LocalFrame::new(base);
    let (sin_a, cos_a) = angle_deg.to_radians().sin_cos();
    let local = frame.to_local(point);
    let rx = local.x * cos_a - local.y * sin_a;
    let ry = local.x * sin_a + local.y * cos_a;
    let out = Vec3::new(base.x + rx, base.y + ry, point.z);
    validate_vec3(out)?;
    Ok(out)
}

/// Rotate a slice of 3D points counter-clockwise (CCW) by `angle_deg` degrees in the XY plane
/// around `base`. Elevation (`z`) is preserved unchanged.
pub fn rotate_xy_points(
    points: &[Vec3],
    base: Vec3,
    angle_deg: f64,
) -> Result<Vec<Vec3>, GeomError> {
    validate_points(points)?;
    validate_vec3(base)?;
    if !angle_deg.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "rotation angle must be finite, got {angle_deg}"
        )));
    }
    let frame = LocalFrame::new(base);
    let (sin_a, cos_a) = angle_deg.to_radians().sin_cos();
    let mut out = Vec::with_capacity(points.len());
    for &p in points {
        let local = frame.to_local(p);
        let rx = local.x * cos_a - local.y * sin_a;
        let ry = local.x * sin_a + local.y * cos_a;
        let rotated = Vec3::new(base.x + rx, base.y + ry, p.z);
        validate_vec3(rotated)?;
        out.push(rotated);
    }
    Ok(out)
}

/// Scale a single 3D point relative to `base` using `scale_xy` for X/Y and `scale_z` for Z.
///
/// Rejects non-finite parameters and `scale_xy == 0.0`.
pub fn scale_point(
    point: Vec3,
    base: Vec3,
    scale_xy: f64,
    scale_z: f64,
) -> Result<Vec3, GeomError> {
    validate_vec3(point)?;
    validate_vec3(base)?;
    if !scale_xy.is_finite() || scale_xy == 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "scale_xy must be finite and non-zero, got {scale_xy}"
        )));
    }
    if !scale_z.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "scale_z must be finite, got {scale_z}"
        )));
    }
    let frame = LocalFrame::new(base);
    let local = frame.to_local(point);
    let scaled = Vec3::new(local.x * scale_xy, local.y * scale_xy, local.z * scale_z);
    let out = frame.to_world(scaled);
    validate_vec3(out)?;
    Ok(out)
}

/// Scale a slice of 3D points relative to `base` using `scale_xy` for X/Y and `scale_z` for Z.
///
/// Rejects empty `points`, non-finite parameters, and `scale_xy == 0.0`.
pub fn scale_points(
    points: &[Vec3],
    base: Vec3,
    scale_xy: f64,
    scale_z: f64,
) -> Result<Vec<Vec3>, GeomError> {
    validate_points(points)?;
    validate_vec3(base)?;
    if !scale_xy.is_finite() || scale_xy == 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "scale_xy must be finite and non-zero, got {scale_xy}"
        )));
    }
    if !scale_z.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "scale_z must be finite, got {scale_z}"
        )));
    }
    let frame = LocalFrame::new(base);
    let mut out = Vec::with_capacity(points.len());
    for &p in points {
        let local = frame.to_local(p);
        let scaled = Vec3::new(local.x * scale_xy, local.y * scale_xy, local.z * scale_z);
        let world = frame.to_world(scaled);
        validate_vec3(world)?;
        out.push(world);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 2. Arrays
// ---------------------------------------------------------------------------

/// Create `count` linearly translated copies of `points` at `1..=count` multiples of `step`.
pub fn linear_array(
    points: &[Vec3],
    step: Vec3,
    count: usize,
) -> Result<Vec<Vec<Vec3>>, GeomError> {
    validate_points(points)?;
    validate_vec3(step)?;
    if count == 0 {
        return Err(GeomError::InvalidParameter(
            "linear array count must be >= 1".to_string(),
        ));
    }
    let frame = LocalFrame::from_points(points).ok_or(GeomError::EmptyInput)?;
    let mut copies = Vec::with_capacity(count);
    for k in 1..=count {
        let offset = step.scale(k as f64);
        validate_vec3(offset)?;
        let mut copy = Vec::with_capacity(points.len());
        for &p in points {
            let world = frame.to_world(frame.to_local(p) + offset);
            validate_vec3(world)?;
            copy.push(world);
        }
        copies.push(copy);
    }
    Ok(copies)
}

/// Create `count` circularly arranged copies of `points` around `center` in the XY plane
/// (CCW positive angle, Z unchanged).
///
/// - For a full circle (`|total_angle_deg| >= 360.0 - 1e-9`), step is `total_angle_deg / count`,
///   producing `count` items at `k * step` for `k = 0..count`.
/// - For a partial arc (`|total_angle_deg| < 360.0 - 1e-9`), if `count == 1` the single angle
///   is `0.0`; otherwise step is `total_angle_deg / (count - 1)`, producing `count` items at
///   `k * step` for `k = 0..count`.
/// - When `rotate_elements` is `true`, each vertex is rotated around `center`.
/// - When `rotate_elements` is `false`, only the centroid of `points` is rotated around `center`
///   and every vertex is translated by `(rotated_centroid - centroid)` so element orientation is
///   preserved.
pub fn circular_array(
    points: &[Vec3],
    center: Vec3,
    count: usize,
    total_angle_deg: f64,
    rotate_elements: bool,
) -> Result<Vec<Vec<Vec3>>, GeomError> {
    validate_points(points)?;
    validate_vec3(center)?;
    if count == 0 {
        return Err(GeomError::InvalidParameter(
            "circular array count must be >= 1".to_string(),
        ));
    }
    if !total_angle_deg.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "total_angle_deg must be finite, got {total_angle_deg}"
        )));
    }

    let step_deg = if total_angle_deg.abs() >= 360.0 - FULL_CIRCLE_EPS_DEG {
        total_angle_deg / (count as f64)
    } else if count == 1 {
        0.0
    } else {
        total_angle_deg / ((count - 1) as f64)
    };

    let frame = LocalFrame::new(center);

    // Compute centroid in `LocalFrame::new(center)` to avoid UTM cancellation.
    let inv_n = 1.0 / (points.len() as f64);
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    for &p in points {
        let lp = frame.to_local(p);
        sum_x += lp.x;
        sum_y += lp.y;
    }
    let centroid_local_x = sum_x * inv_n;
    let centroid_local_y = sum_y * inv_n;

    let mut copies = Vec::with_capacity(count);
    for k in 0..count {
        let angle_deg = (k as f64) * step_deg;
        let (sin_a, cos_a) = angle_deg.to_radians().sin_cos();
        let mut copy = Vec::with_capacity(points.len());
        if rotate_elements {
            for &p in points {
                let lp = frame.to_local(p);
                let rx = lp.x * cos_a - lp.y * sin_a;
                let ry = lp.x * sin_a + lp.y * cos_a;
                let world = Vec3::new(center.x + rx, center.y + ry, p.z);
                validate_vec3(world)?;
                copy.push(world);
            }
        } else {
            let rot_cx = centroid_local_x * cos_a - centroid_local_y * sin_a;
            let rot_cy = centroid_local_x * sin_a + centroid_local_y * cos_a;
            let dx = rot_cx - centroid_local_x;
            let dy = rot_cy - centroid_local_y;
            for &p in points {
                let world = Vec3::new(p.x + dx, p.y + dy, p.z);
                validate_vec3(world)?;
                copy.push(world);
            }
        }
        copies.push(copy);
    }

    Ok(copies)
}

// ---------------------------------------------------------------------------
// 3. Break
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct PolylineProjection {
    seg_idx: usize,
    t: f64,
    point_world: Vec3,
    chainage_xy: f64,
}

fn project_point_onto_polyline_xy(
    vertices: &[Vec3],
    is_closed: bool,
    pick_point: Vec3,
    frame: LocalFrame,
) -> (PolylineProjection, f64) {
    let n = vertices.len();
    let seg_count = if is_closed { n } else { n - 1 };
    let pick_local = frame.to_local(pick_point);

    let mut best_seg = 0usize;
    let mut best_t = 0.0f64;
    let mut best_dist_sq = f64::INFINITY;
    let mut best_point_world = vertices[0];
    let mut best_chainage = 0.0f64;

    let mut cum_len = 0.0f64;

    for seg_idx in 0..seg_count {
        let next_idx = if is_closed {
            (seg_idx + 1) % n
        } else {
            seg_idx + 1
        };
        let a_world = vertices[seg_idx];
        let b_world = vertices[next_idx];
        let a = frame.to_local(a_world);
        let b = frame.to_local(b_world);

        let ab_x = b.x - a.x;
        let ab_y = b.y - a.y;
        let len_sq_xy = ab_x * ab_x + ab_y * ab_y;
        let seg_len_xy = len_sq_xy.sqrt();

        let (t, proj_local, dist_sq) = if len_sq_xy <= ZERO_SEG_LEN_SQ_EPS {
            let dx = pick_local.x - a.x;
            let dy = pick_local.y - a.y;
            (0.0, a, dx * dx + dy * dy)
        } else {
            let ap_x = pick_local.x - a.x;
            let ap_y = pick_local.y - a.y;
            let t = ((ap_x * ab_x + ap_y * ab_y) / len_sq_xy).clamp(0.0, 1.0);
            let px = a.x + t * ab_x;
            let py = a.y + t * ab_y;
            let pz = a.z + t * (b.z - a.z);
            let dx = pick_local.x - px;
            let dy = pick_local.y - py;
            (t, Vec3::new(px, py, pz), dx * dx + dy * dy)
        };

        if dist_sq < best_dist_sq {
            best_dist_sq = dist_sq;
            best_seg = seg_idx;
            if (proj_local - a).length() <= EDIT_COINCIDENT_EPS {
                best_t = 0.0;
                best_point_world = a_world;
                best_chainage = cum_len;
            } else if (proj_local - b).length() <= EDIT_COINCIDENT_EPS {
                best_t = 1.0;
                best_point_world = b_world;
                best_chainage = cum_len + seg_len_xy;
            } else {
                best_t = t;
                best_point_world = frame.to_world(proj_local);
                best_chainage = cum_len + t * seg_len_xy;
            }
        }

        cum_len += seg_len_xy;
    }

    (
        PolylineProjection {
            seg_idx: best_seg,
            t: best_t,
            point_world: best_point_world,
            chainage_xy: best_chainage,
        },
        cum_len,
    )
}

/// Break a polyline at the projection of `pick_point` onto its nearest XY segment
/// inside a [`LocalFrame`], linearly interpolating Z.
///
/// - Closed polyline (`closed && vertices.len() >= 3`): opens into 1 open polyline starting
///   and ending at the break point while preserving vertex order around the loop.
/// - Open polyline: splits into 2 open polylines at the break point without duplicating
///   coincident vertices (`<= 1e-9 m`). Returns [`GeomError::InvalidParameter`] if the break
///   point falls on the very first or very last vertex.
pub fn break_polyline_at(
    vertices: &[Vec3],
    closed: bool,
    pick_point: Vec3,
) -> Result<Vec<Vec<Vec3>>, GeomError> {
    validate_polyline(vertices)?;
    validate_vec3(pick_point)?;

    let frame = LocalFrame::from_points(vertices).ok_or(GeomError::EmptyInput)?;
    let is_closed = closed && vertices.len() >= 3;
    let (proj, _) = project_point_onto_polyline_xy(vertices, is_closed, pick_point, frame);

    if is_closed {
        let n = vertices.len();
        let mut out = Vec::with_capacity(n + 2);
        out.push(proj.point_world);
        for offset in 1..=n {
            let v = vertices[(proj.seg_idx + offset) % n];
            if offset == 1 && dist_3d_local(frame, v, proj.point_world) <= EDIT_COINCIDENT_EPS {
                continue;
            }
            if offset == n && dist_3d_local(frame, v, proj.point_world) <= EDIT_COINCIDENT_EPS {
                continue;
            }
            out.push(v);
        }
        out.push(proj.point_world);
        return Ok(vec![out]);
    }

    // Open polyline: split into prefix and suffix.
    let mut part1 = vertices[0..=proj.seg_idx].to_vec();
    if let Some(&last) = part1.last() {
        if dist_3d_local(frame, last, proj.point_world) > EDIT_COINCIDENT_EPS {
            part1.push(proj.point_world);
        }
    }

    let mut part2 = Vec::with_capacity(vertices.len() - proj.seg_idx);
    part2.push(proj.point_world);
    let next_idx = proj.seg_idx + 1;
    let start_idx =
        if dist_3d_local(frame, proj.point_world, vertices[next_idx]) <= EDIT_COINCIDENT_EPS {
            next_idx + 1
        } else {
            next_idx
        };
    if start_idx < vertices.len() {
        part2.extend_from_slice(&vertices[start_idx..]);
    }

    if part1.len() < 2 || part2.len() < 2 {
        return Err(GeomError::InvalidParameter(
            "break point falls on open polyline endpoint; cannot split into two valid polylines"
                .to_string(),
        ));
    }

    Ok(vec![part1, part2])
}

fn extract_closed_arc(
    vertices: &[Vec3],
    frame: LocalFrame,
    from: PolylineProjection,
    to: PolylineProjection,
) -> Vec<Vec3> {
    let n = vertices.len();
    let mut out = Vec::with_capacity(n + 2);
    out.push(from.point_world);

    if from.seg_idx == to.seg_idx && from.t <= to.t {
        if dist_3d_local(frame, from.point_world, to.point_world) > EDIT_COINCIDENT_EPS {
            out.push(to.point_world);
        }
        return out;
    }

    let steps = if from.seg_idx < to.seg_idx {
        to.seg_idx - from.seg_idx
    } else {
        n - from.seg_idx + to.seg_idx
    };

    for s in 0..steps {
        let v = vertices[(from.seg_idx + 1 + s) % n];
        if s == 0 && dist_3d_local(frame, v, from.point_world) <= EDIT_COINCIDENT_EPS {
            continue;
        }
        if s + 1 == steps && dist_3d_local(frame, v, to.point_world) <= EDIT_COINCIDENT_EPS {
            continue;
        }
        out.push(v);
    }

    out.push(to.point_world);
    out
}

/// Remove the portion of a polyline between the projections of `point_a` and `point_b`.
///
/// - Open polyline: removes the span between the two projected positions (ordered along
///   chainage), returning the remaining 0, 1, or 2 valid open polylines (`>= 2` vertices each).
/// - Closed polyline (`closed && vertices.len() >= 3`): removes the shorter arc along the
///   perimeter between the two projected positions, returning 1 open polyline for the
///   remaining arc. Returns [`GeomError::InvalidParameter`] if the two projected positions
///   coincide.
pub fn break_polyline_between(
    vertices: &[Vec3],
    closed: bool,
    point_a: Vec3,
    point_b: Vec3,
) -> Result<Vec<Vec<Vec3>>, GeomError> {
    validate_polyline(vertices)?;
    validate_vec3(point_a)?;
    validate_vec3(point_b)?;

    let frame = LocalFrame::from_points(vertices).ok_or(GeomError::EmptyInput)?;
    let is_closed = closed && vertices.len() >= 3;
    let (pa, total_len) = project_point_onto_polyline_xy(vertices, is_closed, point_a, frame);
    let (pb, _) = project_point_onto_polyline_xy(vertices, is_closed, point_b, frame);

    let (p1, p2) = match pa
        .seg_idx
        .cmp(&pb.seg_idx)
        .then_with(|| pa.t.total_cmp(&pb.t))
    {
        std::cmp::Ordering::Greater => (pb, pa),
        _ => (pa, pb),
    };

    if is_closed {
        let arc_forward = (p2.chainage_xy - p1.chainage_xy).max(0.0);
        let arc_wrap = (total_len - arc_forward).max(0.0);
        let coincide = dist_3d_local(frame, p1.point_world, p2.point_world) <= EDIT_COINCIDENT_EPS
            && (arc_forward <= EDIT_COINCIDENT_EPS || arc_wrap <= EDIT_COINCIDENT_EPS);
        if coincide {
            return Err(GeomError::InvalidParameter(
                "break points coincide on closed polyline".to_string(),
            ));
        }

        let remaining = if arc_forward <= arc_wrap {
            extract_closed_arc(vertices, frame, p2, p1)
        } else {
            extract_closed_arc(vertices, frame, p1, p2)
        };
        return Ok(vec![remaining]);
    }

    // Open polyline: keep [start..p1] and [p2..end] if each has >= 2 vertices.
    let mut result = Vec::with_capacity(2);

    let mut prefix = vertices[0..=p1.seg_idx].to_vec();
    if let Some(&last) = prefix.last() {
        if dist_3d_local(frame, last, p1.point_world) > EDIT_COINCIDENT_EPS {
            prefix.push(p1.point_world);
        }
    }
    if prefix.len() >= 2 {
        result.push(prefix);
    }

    let mut suffix = Vec::with_capacity(vertices.len() - p2.seg_idx);
    suffix.push(p2.point_world);
    let next_idx = p2.seg_idx + 1;
    let start_idx =
        if dist_3d_local(frame, p2.point_world, vertices[next_idx]) <= EDIT_COINCIDENT_EPS {
            next_idx + 1
        } else {
            next_idx
        };
    if start_idx < vertices.len() {
        suffix.extend_from_slice(&vertices[start_idx..]);
    }
    if suffix.len() >= 2 {
        result.push(suffix);
    }

    Ok(result)
}

// ---------------------------------------------------------------------------
// 4. Subdivide
// ---------------------------------------------------------------------------

/// Subdivide every edge of a polyline according to `mode`, linearly interpolating Z inside
/// a [`LocalFrame`].
///
/// - Uses 3D segment length in `LocalFrame` for [`SubdivideMode::MaxLength`] so every
///   resulting segment has 3D (and thus 2D) length `<= L`.
/// - Zero-length / duplicate consecutive vertices are preserved without NaN or panic.
/// - When `closed && vertices.len() >= 3`, also subdivides the closing edge `(last, first)`
///   and appends its interior vertices without duplicating `first`.
pub fn subdivide_polyline(
    vertices: &[Vec3],
    closed: bool,
    mode: SubdivideMode,
) -> Result<Vec<Vec3>, GeomError> {
    validate_polyline(vertices)?;
    match mode {
        SubdivideMode::MaxLength(max_len) => {
            if !max_len.is_finite() || max_len <= 0.0 {
                return Err(GeomError::InvalidParameter(format!(
                    "subdivide max length must be finite and > 0, got {max_len}"
                )));
            }
        }
        SubdivideMode::SegmentsPerEdge(n) => {
            if n == 0 {
                return Err(GeomError::InvalidParameter(
                    "subdivide segments per edge must be >= 1".to_string(),
                ));
            }
        }
    }

    let frame = LocalFrame::from_points(vertices).ok_or(GeomError::EmptyInput)?;
    let is_closed = closed && vertices.len() >= 3;
    let edge_count = if is_closed {
        vertices.len()
    } else {
        vertices.len() - 1
    };

    let mut out = Vec::with_capacity(vertices.len());
    out.push(vertices[0]);

    for i in 0..edge_count {
        let next_idx = if is_closed {
            (i + 1) % vertices.len()
        } else {
            i + 1
        };
        let a_world = vertices[i];
        let b_world = vertices[next_idx];
        let a = frame.to_local(a_world);
        let b = frame.to_local(b_world);
        let delta = b - a;
        let len_3d = delta.length();

        let subdivisions = if len_3d == 0.0 {
            1usize
        } else {
            match mode {
                SubdivideMode::MaxLength(max_len) => {
                    let mut n = ((len_3d / max_len).ceil() as usize).max(1);
                    while len_3d / (n as f64) > max_len {
                        n = n.saturating_add(1);
                    }
                    n
                }
                SubdivideMode::SegmentsPerEdge(n) => n,
            }
        };

        for k in 1..subdivisions {
            let t = (k as f64) / (subdivisions as f64);
            let p_local = a + delta.scale(t);
            out.push(frame.to_world(p_local));
        }

        if !(is_closed && i + 1 == edge_count) {
            out.push(b_world);
        }
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// 5. Connect & Continue
// ---------------------------------------------------------------------------

/// Connect two open polylines (`>= 2` vertices each) into a single open polyline.
///
/// Reverses `first` and/or `second` as needed so the chosen ends meet in the middle, and
/// deduplicates the meeting vertex if the two ends lie within `1e-9 m` (3D distance in
/// [`LocalFrame`]).
pub fn connect_polylines(
    first: &[Vec3],
    second: &[Vec3],
    mode: ConnectEndpoints,
) -> Result<Vec<Vec3>, GeomError> {
    validate_polyline(first)?;
    validate_polyline(second)?;

    let first_start = first[0];
    let first_end_pt = first[first.len() - 1];
    let second_start = second[0];
    let second_end_pt = second[second.len() - 1];

    let frame = LocalFrame::new(first_start);

    let (first_end, second_end) = match mode {
        ConnectEndpoints::Specified {
            first_end,
            second_end,
        } => (first_end, second_end),
        ConnectEndpoints::AutoNearest => {
            let candidates = [
                (
                    PolylineEnd::End,
                    PolylineEnd::Start,
                    (frame.to_local(first_end_pt) - frame.to_local(second_start)).length_sq(),
                ),
                (
                    PolylineEnd::End,
                    PolylineEnd::End,
                    (frame.to_local(first_end_pt) - frame.to_local(second_end_pt)).length_sq(),
                ),
                (
                    PolylineEnd::Start,
                    PolylineEnd::Start,
                    (frame.to_local(first_start) - frame.to_local(second_start)).length_sq(),
                ),
                (
                    PolylineEnd::Start,
                    PolylineEnd::End,
                    (frame.to_local(first_start) - frame.to_local(second_end_pt)).length_sq(),
                ),
            ];
            let mut best = (PolylineEnd::End, PolylineEnd::Start);
            let mut best_d2 = f64::INFINITY;
            for (fe, se, d2) in candidates {
                if d2 < best_d2 {
                    best_d2 = d2;
                    best = (fe, se);
                }
            }
            best
        }
    };

    let mut out = Vec::with_capacity(first.len() + second.len());
    match first_end {
        PolylineEnd::End => out.extend_from_slice(first),
        PolylineEnd::Start => out.extend(first.iter().rev().copied()),
    }

    let second_join_pt = match second_end {
        PolylineEnd::Start => second_start,
        PolylineEnd::End => second_end_pt,
    };
    let skip_first_of_second = out
        .last()
        .is_some_and(|&last| dist_3d_local(frame, last, second_join_pt) <= EDIT_COINCIDENT_EPS);

    match second_end {
        PolylineEnd::Start => {
            let skip = usize::from(skip_first_of_second);
            out.extend_from_slice(&second[skip..]);
        }
        PolylineEnd::End => {
            let skip = usize::from(skip_first_of_second);
            out.extend(second.iter().rev().skip(skip).copied());
        }
    }

    Ok(out)
}

/// Extend an open polyline by appending `new_vertices` at `End`, or prepending them in
/// reverse order at `Start` (so `new_vertices[0]` attaches to `vertices[0]` and
/// `new_vertices.last()` becomes the new start).
pub fn continue_polyline(
    vertices: &[Vec3],
    end: PolylineEnd,
    new_vertices: &[Vec3],
) -> Result<Vec<Vec3>, GeomError> {
    validate_polyline(vertices)?;
    validate_points(new_vertices)?;

    let mut out = Vec::with_capacity(vertices.len() + new_vertices.len());
    match end {
        PolylineEnd::End => {
            out.extend_from_slice(vertices);
            out.extend_from_slice(new_vertices);
        }
        PolylineEnd::Start => {
            out.extend(new_vertices.iter().rev().copied());
            out.extend_from_slice(vertices);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 6. Extend
// ---------------------------------------------------------------------------

/// Parameter tolerance on boundary segment `[0, 1]` endpoints during [`extend_polyline_to`].
const EXTEND_SEG_PARAM_EPS: f64 = 1e-9;

/// Scale-invariant parallel determinant tolerance for 2D ray-segment intersection.
const EXTEND_PARALLEL_EPS: f64 = 1e-12;

/// Extend the chosen end segment of an open polyline in XY inside a [`LocalFrame`] until
/// the nearest strictly forward intersection with `boundary_segments`.
///
/// - `PolylineEnd::Start` extends `vertices[1] -> vertices[0]` past `vertices[0]`.
/// - `PolylineEnd::End` extends `vertices[n-2] -> vertices[n-1]` past `vertices[n-1]`.
/// - New endpoint Z follows the exact 2D horizontal grade of the end segment.
/// - Replaces the chosen endpoint in place (no redundant collinear vertex).
/// - Returns `Ok(None)` when no forward intersection exists or `boundary_segments` is empty.
pub fn extend_polyline_to(
    vertices: &[Vec3],
    end: PolylineEnd,
    boundary_segments: &[(Vec3, Vec3)],
) -> Result<Option<Vec<Vec3>>, GeomError> {
    validate_polyline(vertices)?;
    for &(b0, b1) in boundary_segments {
        validate_vec3(b0)?;
        validate_vec3(b1)?;
    }

    let (p_prev, p_end, replace_idx) = match end {
        PolylineEnd::Start => (vertices[1], vertices[0], 0usize),
        PolylineEnd::End => {
            let n = vertices.len();
            (vertices[n - 2], vertices[n - 1], n - 1)
        }
    };

    let frame = LocalFrame::new(p_end);
    let prev_local_xy = frame.to_local_2d(p_prev.xy());
    // Ray origin is (0, 0) in `frame`; direction is `p_end - p_prev = -prev_local_xy`.
    let ray_vec = Vec2::new(-prev_local_xy.x, -prev_local_xy.y);
    let end_seg_xy_len_sq = ray_vec.length_sq();
    if !end_seg_xy_len_sq.is_finite() || end_seg_xy_len_sq <= ZERO_SEG_LEN_SQ_EPS {
        return Err(GeomError::InvalidParameter(
            "extend end segment has zero XY length".to_string(),
        ));
    }

    if boundary_segments.is_empty() {
        return Ok(None);
    }

    let end_seg_xy_len = end_seg_xy_len_sq.sqrt();
    let ray_dir = ray_vec.scale(1.0 / end_seg_xy_len);

    let mut best_t: Option<f64> = None;
    for &(b0, b1) in boundary_segments {
        let q0 = frame.to_local_2d(b0.xy());
        let q1 = frame.to_local_2d(b1.xy());
        let seg = q1 - q0;
        let seg_len_sq = seg.length_sq();
        if !seg_len_sq.is_finite() || seg_len_sq <= ZERO_SEG_LEN_SQ_EPS {
            continue;
        }
        let seg_len = seg_len_sq.sqrt();
        let denom = ray_dir.cross(seg);
        if !denom.is_finite() || denom.abs() <= EXTEND_PARALLEL_EPS * seg_len {
            continue;
        }
        let t = q0.cross(seg) / denom;
        let s = q0.cross(ray_dir) / denom;
        if !t.is_finite() || !s.is_finite() {
            continue;
        }
        if t > EDIT_COINCIDENT_EPS
            && (-EXTEND_SEG_PARAM_EPS..=1.0 + EXTEND_SEG_PARAM_EPS).contains(&s)
            && best_t.is_none_or(|cur| t < cur)
        {
            best_t = Some(t);
        }
    }

    let Some(t) = best_t else {
        return Ok(None);
    };

    let hit_xy = frame.to_world_2d(ray_dir.scale(t));
    let grade = (p_end.z - p_prev.z) / end_seg_xy_len;
    let new_end = Vec3::new(hit_xy.x, hit_xy.y, p_end.z + t * grade);
    validate_vec3(new_end)?;

    let mut out = vertices.to_vec();
    out[replace_idx] = new_end;
    Ok(Some(out))
}

// ---------------------------------------------------------------------------
// 7. Drape & Project
// ---------------------------------------------------------------------------

/// Result of draping or projecting vertices onto a TIN surface.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceElevationResult {
    pub vertices: Vec<Vec3>,
    /// Number of original input vertices that fell outside the TIN surface (Z kept unchanged).
    pub outside_vertex_count: usize,
    /// Number of new vertices inserted at TIN edge crossings (always 0 for project_to_surface).
    pub inserted_vertex_count: usize,
}

/// Project vertices (points or polyline) vertically onto a TIN surface without inserting
/// new vertices.
///
/// Original `(x, y)` coordinates are preserved exactly; vertices outside the TIN keep their
/// original `z` and increment `outside_vertex_count`.
pub fn project_to_surface(
    vertices: &[Vec3],
    tin: &TinMesh,
    bvh: &FlatBvh,
) -> Result<SurfaceElevationResult, GeomError> {
    validate_points(vertices)?;

    let mut out = Vec::with_capacity(vertices.len());
    let mut outside_vertex_count = 0usize;

    for &v in vertices {
        if let Some(hit) = pick_vertical(tin, bvh, v.x, v.y)? {
            out.push(Vec3::new(v.x, v.y, hit.point.z));
        } else {
            out.push(v);
            outside_vertex_count += 1;
        }
    }

    Ok(SurfaceElevationResult {
        vertices: out,
        outside_vertex_count,
        inserted_vertex_count: 0,
    })
}

/// Drape a polyline (or single point) onto a TIN surface, optionally inserting new vertices
/// at every TIN triangle edge crossing via [`slice_surface_with_bvh`].
///
/// - When `!insert_edge_intersections` or `vertices.len() == 1`, delegates to [`project_to_surface`].
/// - Original vertices outside the TIN keep their original Z and increment `outside_vertex_count`.
/// - When `closed && vertices.len() >= 3`, also drapes the closing edge `(last, first)` without
///   duplicating `vertices[0]` at the end.
pub fn drape_polyline(
    vertices: &[Vec3],
    closed: bool,
    tin: &TinMesh,
    bvh: &FlatBvh,
    insert_edge_intersections: bool,
) -> Result<SurfaceElevationResult, GeomError> {
    validate_points(vertices)?;

    if !insert_edge_intersections || vertices.len() == 1 {
        return project_to_surface(vertices, tin, bvh);
    }

    let mut draped_orig = Vec::with_capacity(vertices.len());
    let mut outside_vertex_count = 0usize;
    for &v in vertices {
        if let Some(hit) = pick_vertical(tin, bvh, v.x, v.y)? {
            draped_orig.push(Vec3::new(v.x, v.y, hit.point.z));
        } else {
            draped_orig.push(v);
            outside_vertex_count += 1;
        }
    }

    let is_closed = closed && vertices.len() >= 3;
    let edge_count = if is_closed {
        vertices.len()
    } else {
        vertices.len() - 1
    };

    let mut out = Vec::with_capacity(vertices.len());
    out.push(draped_orig[0]);
    let mut inserted_vertex_count = 0usize;

    for i in 0..edge_count {
        let next_idx = if is_closed {
            (i + 1) % vertices.len()
        } else {
            i + 1
        };
        let a_orig = vertices[i];
        let b_orig = vertices[next_idx];
        let frame = LocalFrame::new(a_orig);
        let seg_xy_len_sq = frame.to_local_2d(b_orig.xy()).length_sq();

        if seg_xy_len_sq > ZERO_SEG_LEN_SQ_EPS {
            let seg_xy_len = seg_xy_len_sq.sqrt();
            let seg_line = SectionPolyline::from_line(a_orig.xy(), b_orig.xy())?;
            let profile = slice_surface_with_bvh("drape", tin, bvh, &seg_line);

            for seg in &profile.segments {
                for sample in &seg.samples {
                    if sample.chainage > EDIT_COINCIDENT_EPS
                        && sample.chainage < seg_xy_len - EDIT_COINCIDENT_EPS
                    {
                        let pt = sample.position();
                        let is_dup = out.last().is_some_and(|&prev| {
                            (frame.to_local_2d(prev.xy()) - frame.to_local_2d(pt.xy())).length()
                                <= EDIT_COINCIDENT_EPS
                        });
                        if !is_dup {
                            out.push(pt);
                            inserted_vertex_count += 1;
                        }
                    }
                }
            }
        }

        if !(is_closed && i + 1 == edge_count) {
            out.push(draped_orig[next_idx]);
        }
    }

    Ok(SurfaceElevationResult {
        vertices: out,
        outside_vertex_count,
        inserted_vertex_count,
    })
}

/// Project vertices to a constant elevation `rl` while preserving exact `(x, y)` coordinates.
pub fn project_to_rl(vertices: &[Vec3], rl: f64) -> Result<Vec<Vec3>, GeomError> {
    validate_points(vertices)?;
    if !rl.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "target RL must be finite, got {rl}"
        )));
    }
    Ok(vertices.iter().map(|&v| Vec3::new(v.x, v.y, rl)).collect())
}

// ---------------------------------------------------------------------------
// 8. Offset (2D Parallel + Delta Z)
// ---------------------------------------------------------------------------

/// Default miter-to-offset-distance ratio limit before falling back to a bevel join.
pub const DEFAULT_MITER_LIMIT: f64 = 4.0;

/// Parallel direction tolerance for segment tangent cross product during miter computation.
const OFFSET_PARALLEL_EPS: f64 = 1e-12;

/// Minimum signed XY area magnitude (m²) below which a closed polygon is treated as degenerate.
const OFFSET_MIN_AREA_EPS: f64 = 1e-18;

/// Side toward which [`offset_polyline`] shifts the polyline in the XY plane.
///
/// - For **open** polylines:
///   - `Left` shifts 90° CCW from segment direction `(-dy/len, dx/len)`.
///   - `Right` shifts 90° CW from segment direction `(dy/len, -dx/len)`.
///   - `Outward` is treated identically to `Left`, and `Inward` is treated identically to `Right`.
/// - For **closed** polylines (`closed && unique_vertices.len() >= 3`):
///   - `Outward` expands away from the polygon interior (`Right` for CCW winding, `Left` for CW winding).
///   - `Inward` shrinks toward the polygon interior (`Left` for CCW winding, `Right` for CW winding).
///   - `Left` and `Right` always follow the raw vertex/segment direction regardless of winding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffsetSide {
    Left,
    Right,
    Outward,
    Inward,
}

/// Configuration for [`offset_polyline`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffsetOptions {
    /// Horizontal offset distance in meters (must be finite and `>= 0.0`).
    pub distance: f64,
    /// Offset direction in the XY plane.
    pub side: OffsetSide,
    /// Constant elevation shift added to every output vertex's `z` (must be finite).
    pub delta_z: f64,
    /// Maximum allowed ratio `miter_distance / distance` before falling back to a bevel join
    /// (must be finite and `>= 1.0`).
    pub miter_limit: f64,
}

impl OffsetOptions {
    /// Create offset options with `delta_z = 0.0` and `miter_limit = DEFAULT_MITER_LIMIT`.
    pub const fn new(distance: f64, side: OffsetSide) -> Self {
        Self {
            distance,
            side,
            delta_z: 0.0,
            miter_limit: DEFAULT_MITER_LIMIT,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct LocalOffsetPt {
    xy: Vec2,
    z: f64,
}

#[derive(Debug, Clone, Copy)]
struct OffsetSegment {
    p0: LocalOffsetPt,
    p1: LocalOffsetPt,
    dir: Vec2,
}

#[inline]
fn signed_area_xy_local(pts: &[LocalOffsetPt]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let next = (i + 1) % n;
        sum += orient2d_raw(Vec2::ZERO, pts[i].xy, pts[next].xy);
    }
    0.5 * sum
}

fn dedup_consecutive_xy(pts: Vec<LocalOffsetPt>, closed: bool) -> Vec<LocalOffsetPt> {
    let eps_sq = EDIT_COINCIDENT_EPS * EDIT_COINCIDENT_EPS;
    let mut out: Vec<LocalOffsetPt> = Vec::with_capacity(pts.len());
    for p in pts {
        if let Some(last) = out.last() {
            if last.xy.distance_sq(p.xy) <= eps_sq {
                continue;
            }
        }
        out.push(p);
    }
    if closed {
        while out.len() > 1 {
            let first_xy = out[0].xy;
            let last_xy = out[out.len() - 1].xy;
            if first_xy.distance_sq(last_xy) <= eps_sq {
                out.pop();
            } else {
                break;
            }
        }
    }
    out
}

fn intersect_segments_local(
    a: LocalOffsetPt,
    b: LocalOffsetPt,
    c: LocalOffsetPt,
    d: LocalOffsetPt,
) -> Option<LocalOffsetPt> {
    let r = b.xy - a.xy;
    let s = d.xy - c.xy;
    let denom = r.cross(s);
    if !denom.is_finite() || denom.abs() <= ZERO_SEG_LEN_SQ_EPS {
        return None;
    }
    let ca = c.xy - a.xy;
    let t = (ca.cross(s) / denom).clamp(0.0, 1.0);
    let u = (ca.cross(r) / denom).clamp(0.0, 1.0);
    let xy = a.xy + r.scale(t);
    let z1 = a.z + t * (b.z - a.z);
    let z2 = c.z + u * (d.z - c.z);
    let z = 0.5 * (z1 + z2);
    if !xy.is_finite() || !z.is_finite() {
        return None;
    }
    Some(LocalOffsetPt { xy, z })
}

fn push_corner_join(
    out: &mut Vec<LocalOffsetPt>,
    prev: OffsetSegment,
    curr: OffsetSegment,
    corner: LocalOffsetPt,
    distance: f64,
    miter_limit: f64,
) {
    let cross = prev.dir.cross(curr.dir);
    let dot = prev.dir.dot(curr.dir);

    if !cross.is_finite() || cross.abs() <= OFFSET_PARALLEL_EPS {
        if dot > 0.0 {
            // Nearly collinear continuing in the same direction.
            let mid = Vec2::new(
                0.5 * (prev.p1.xy.x + curr.p0.xy.x),
                0.5 * (prev.p1.xy.y + curr.p0.xy.y),
            );
            out.push(LocalOffsetPt {
                xy: mid,
                z: corner.z,
            });
        } else {
            // Nearly antiparallel (180° hairpin turn): bevel fallback.
            out.push(prev.p1);
            out.push(curr.p0);
        }
        return;
    }

    let u = (curr.p0.xy - prev.p1.xy).cross(curr.dir) / cross;
    if !u.is_finite() {
        out.push(prev.p1);
        out.push(curr.p0);
        return;
    }

    let miter_xy = prev.p1.xy + prev.dir.scale(u);
    let miter_dist = miter_xy.distance(corner.xy);
    if !miter_xy.is_finite() || !miter_dist.is_finite() || miter_dist > miter_limit * distance {
        // Miter exceeds limit: bevel fallback (keep both offset endpoints).
        out.push(prev.p1);
        out.push(curr.p0);
    } else {
        out.push(LocalOffsetPt {
            xy: miter_xy,
            z: corner.z,
        });
    }
}

fn on_segment_param_local(p: Vec2, a: Vec2, b: Vec2) -> Option<f64> {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= ZERO_SEG_LEN_SQ_EPS {
        return None;
    }
    let ap = p - a;
    let t = ap.dot(ab) / len_sq;
    if !t.is_finite() || !(-1e-9..=1.0 + 1e-9).contains(&t) {
        return None;
    }
    let t_clamped = t.clamp(0.0, 1.0);
    let proj = a + ab.scale(t_clamped);
    if p.distance_sq(proj) <= EDIT_COINCIDENT_EPS * EDIT_COINCIDENT_EPS {
        Some(t_clamped)
    } else {
        None
    }
}

/// Detect strict crossing, T-junction touch, or collinear overlap between two non-adjacent
/// segments `(a, b)` and `(c, d)` in `LocalFrame` using Shewchuk `orient2d_raw` and
/// `segment_intersects_strict_raw`.
fn detect_non_adjacent_intersection(
    a: LocalOffsetPt,
    b: LocalOffsetPt,
    c: LocalOffsetPt,
    d: LocalOffsetPt,
) -> Option<LocalOffsetPt> {
    // Fast AABB reject with small tolerance.
    let min_ax = a.xy.x.min(b.xy.x) - EDIT_COINCIDENT_EPS;
    let max_ax = a.xy.x.max(b.xy.x) + EDIT_COINCIDENT_EPS;
    let min_ay = a.xy.y.min(b.xy.y) - EDIT_COINCIDENT_EPS;
    let max_ay = a.xy.y.max(b.xy.y) + EDIT_COINCIDENT_EPS;
    let min_cx = c.xy.x.min(d.xy.x);
    let max_cx = c.xy.x.max(d.xy.x);
    let min_cy = c.xy.y.min(d.xy.y);
    let max_cy = c.xy.y.max(d.xy.y);
    if max_ax < min_cx || max_cx < min_ax || max_ay < min_cy || max_cy < min_ay {
        return None;
    }

    if segment_intersects_strict_raw(a.xy, b.xy, c.xy, d.xy) {
        return intersect_segments_local(a, b, c, d);
    }

    // Check collinear overlap or endpoint-on-segment touch.
    let ab = b.xy - a.xy;
    let ab_len_sq = ab.length_sq();
    let cd = d.xy - c.xy;
    let cd_len_sq = cd.length_sq();
    if ab_len_sq <= ZERO_SEG_LEN_SQ_EPS || cd_len_sq <= ZERO_SEG_LEN_SQ_EPS {
        return None;
    }

    let o1 = orient2d_raw(a.xy, b.xy, c.xy);
    let o2 = orient2d_raw(a.xy, b.xy, d.xy);
    let ab_len = ab_len_sq.sqrt();
    let col_tol = EDIT_COINCIDENT_EPS * ab_len;

    if o1.abs() <= col_tol && o2.abs() <= col_tol {
        // Collinear segments: compute overlap interval along (a, b).
        let tc = (c.xy - a.xy).dot(ab) / ab_len_sq;
        let td = (d.xy - a.xy).dot(ab) / ab_len_sq;
        let t_lo = tc.min(td).max(0.0);
        let t_hi = tc.max(td).min(1.0);
        if t_lo <= t_hi + 1e-12 {
            let t_mid = (0.5 * (t_lo + t_hi)).clamp(0.0, 1.0);
            let xy = a.xy + ab.scale(t_mid);
            let u_mid = ((xy - c.xy).dot(cd) / cd_len_sq).clamp(0.0, 1.0);
            let z = 0.5 * ((a.z + t_mid * (b.z - a.z)) + (c.z + u_mid * (d.z - c.z)));
            if xy.is_finite() && z.is_finite() {
                return Some(LocalOffsetPt { xy, z });
            }
        }
        return None;
    }

    if let Some(t) = on_segment_param_local(c.xy, a.xy, b.xy) {
        return Some(LocalOffsetPt {
            xy: c.xy,
            z: 0.5 * ((a.z + t * (b.z - a.z)) + c.z),
        });
    }
    if let Some(t) = on_segment_param_local(d.xy, a.xy, b.xy) {
        return Some(LocalOffsetPt {
            xy: d.xy,
            z: 0.5 * ((a.z + t * (b.z - a.z)) + d.z),
        });
    }
    if let Some(u) = on_segment_param_local(a.xy, c.xy, d.xy) {
        return Some(LocalOffsetPt {
            xy: a.xy,
            z: 0.5 * (a.z + (c.z + u * (d.z - c.z))),
        });
    }
    if let Some(u) = on_segment_param_local(b.xy, c.xy, d.xy) {
        return Some(LocalOffsetPt {
            xy: b.xy,
            z: 0.5 * (b.z + (c.z + u * (d.z - c.z))),
        });
    }

    None
}

fn cleanup_open_self_intersections(mut pts: Vec<LocalOffsetPt>) -> Vec<LocalOffsetPt> {
    let max_iters = pts.len().saturating_add(16);
    for _ in 0..max_iters {
        let m = pts.len();
        if m < 4 {
            break;
        }
        let seg_count = m - 1;
        let mut found: Option<(usize, usize, LocalOffsetPt)> = None;
        'outer: for i in 0..seg_count {
            let a = pts[i];
            let b = pts[i + 1];
            for j in (i + 2)..seg_count {
                let c = pts[j];
                let d = pts[j + 1];
                if let Some(x) = detect_non_adjacent_intersection(a, b, c, d) {
                    // Ignore an open polyline whose start and end merely meet at its endpoints.
                    if i == 0
                        && j == seg_count - 1
                        && a.xy.distance_sq(d.xy) <= EDIT_COINCIDENT_EPS * EDIT_COINCIDENT_EPS
                        && x.xy.distance_sq(a.xy) <= EDIT_COINCIDENT_EPS * EDIT_COINCIDENT_EPS
                    {
                        continue;
                    }
                    found = Some((i, j, x));
                    break 'outer;
                }
            }
        }
        let Some((i, j, x)) = found else {
            break;
        };
        let mut next_pts = Vec::with_capacity(m - (j - i) + 1);
        next_pts.extend_from_slice(&pts[..=i]);
        next_pts.push(x);
        next_pts.extend_from_slice(&pts[(j + 1)..]);
        pts = dedup_consecutive_xy(next_pts, false);
    }
    pts
}

fn cleanup_closed_self_intersections(
    mut pts: Vec<LocalOffsetPt>,
    orig_sign: f64,
) -> Vec<LocalOffsetPt> {
    let max_iters = pts.len().saturating_add(16);
    for _ in 0..max_iters {
        let m = pts.len();
        if m < 4 {
            break;
        }
        let mut found: Option<(usize, usize, LocalOffsetPt)> = None;
        'outer: for i in 0..m {
            let a = pts[i];
            let b = pts[(i + 1) % m];
            for j in (i + 2)..m {
                if i == 0 && j == m - 1 {
                    continue;
                }
                let c = pts[j];
                let d = pts[(j + 1) % m];
                if let Some(x) = detect_non_adjacent_intersection(a, b, c, d) {
                    found = Some((i, j, x));
                    break 'outer;
                }
            }
        }
        let Some((i, j, x)) = found else {
            break;
        };

        // Split into two candidate loops at crossing point `x`.
        let mut loop1 = Vec::with_capacity(j - i + 1);
        loop1.push(x);
        loop1.extend_from_slice(&pts[(i + 1)..=j]);
        let loop1 = dedup_consecutive_xy(loop1, true);

        let mut loop2 = Vec::with_capacity(m - (j - i) + 1);
        loop2.push(x);
        if j + 1 < m {
            loop2.extend_from_slice(&pts[(j + 1)..]);
        }
        loop2.extend_from_slice(&pts[..=i]);
        let loop2 = dedup_consecutive_xy(loop2, true);

        let score1 = signed_area_xy_local(&loop1) * orig_sign;
        let score2 = signed_area_xy_local(&loop2) * orig_sign;
        pts = if score1 >= score2 { loop1 } else { loop2 };
    }
    pts
}

/// Offset a 3D polyline parallel in the XY plane by `options.distance` and shift elevation
/// by `options.delta_z`, performing all 2D computations inside a [`LocalFrame`].
///
/// - Collapses consecutive duplicate/zero-length XY vertices within [`EDIT_COINCIDENT_EPS`]
///   (and the closing duplicate if `closed`).
/// - For `options.distance == 0.0`, returns the cleaned vertices with `z + options.delta_z`.
/// - Joins adjacent offset segments with a miter intersection, falling back to a bevel join
///   when miter distance exceeds `options.miter_limit * options.distance` or adjacent segments
///   are nearly antiparallel.
/// - Removes self-intersection loops using robust Shewchuk predicates in `LocalFrame`.
/// - Returns [`GeomError::InvalidParameter`] if inputs are invalid or a closed polygon
///   collapses completely under inward offset.
pub fn offset_polyline(
    vertices: &[Vec3],
    closed: bool,
    options: OffsetOptions,
) -> Result<Vec<Vec3>, GeomError> {
    validate_polyline(vertices)?;

    if !options.distance.is_finite() || options.distance < 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "offset distance must be finite and >= 0, got {}",
            options.distance
        )));
    }
    if !options.delta_z.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "offset delta_z must be finite, got {}",
            options.delta_z
        )));
    }
    if !options.miter_limit.is_finite() || options.miter_limit < 1.0 {
        return Err(GeomError::InvalidParameter(format!(
            "offset miter_limit must be finite and >= 1.0, got {}",
            options.miter_limit
        )));
    }

    let frame = LocalFrame::from_points(vertices).ok_or(GeomError::EmptyInput)?;
    let eps_sq = EDIT_COINCIDENT_EPS * EDIT_COINCIDENT_EPS;

    // Clean consecutive duplicate / zero-length XY vertices while keeping exact world coords.
    let mut cleaned_world: Vec<Vec3> = Vec::with_capacity(vertices.len());
    let mut cleaned_local: Vec<LocalOffsetPt> = Vec::with_capacity(vertices.len());
    for &v in vertices {
        let xy = frame.to_local_2d(v.xy());
        if let Some(last) = cleaned_local.last() {
            if last.xy.distance_sq(xy) <= eps_sq {
                continue;
            }
        }
        cleaned_world.push(v);
        cleaned_local.push(LocalOffsetPt { xy, z: v.z });
    }
    if closed {
        while cleaned_local.len() > 1 {
            let first_xy = cleaned_local[0].xy;
            let last_xy = cleaned_local[cleaned_local.len() - 1].xy;
            if first_xy.distance_sq(last_xy) <= eps_sq {
                cleaned_local.pop();
                cleaned_world.pop();
            } else {
                break;
            }
        }
    }

    let min_verts = if closed { 3 } else { 2 };
    if cleaned_local.len() < min_verts {
        return Err(GeomError::InvalidParameter(format!(
            "{} polyline requires at least {min_verts} distinct XY vertices, got {}",
            if closed { "closed" } else { "open" },
            cleaned_local.len()
        )));
    }

    if options.distance == 0.0 {
        let mut out = Vec::with_capacity(cleaned_world.len());
        for &v in &cleaned_world {
            let shifted = Vec3::new(v.x, v.y, v.z + options.delta_z);
            validate_vec3(shifted)?;
            out.push(shifted);
        }
        return Ok(out);
    }

    let orig_signed_area = if closed {
        let area = signed_area_xy_local(&cleaned_local);
        if !area.is_finite() || area.abs() <= OFFSET_MIN_AREA_EPS {
            return Err(GeomError::InvalidParameter(
                "closed polyline has zero XY area and cannot be offset".to_string(),
            ));
        }
        area
    } else {
        0.0
    };

    // sign = +1.0 -> Left (-dy/len, dx/len); sign = -1.0 -> Right (dy/len, -dx/len).
    let sign = if closed {
        match options.side {
            OffsetSide::Left => 1.0,
            OffsetSide::Right => -1.0,
            OffsetSide::Outward => {
                if orig_signed_area > 0.0 {
                    -1.0
                } else {
                    1.0
                }
            }
            OffsetSide::Inward => {
                if orig_signed_area > 0.0 {
                    1.0
                } else {
                    -1.0
                }
            }
        }
    } else {
        match options.side {
            OffsetSide::Left | OffsetSide::Outward => 1.0,
            OffsetSide::Right | OffsetSide::Inward => -1.0,
        }
    };

    let n = cleaned_local.len();
    let seg_count = if closed { n } else { n - 1 };
    let mut segs = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let next = if closed { (i + 1) % n } else { i + 1 };
        let a = cleaned_local[i];
        let b = cleaned_local[next];
        let delta = b.xy - a.xy;
        let len = delta.length();
        let dir = delta.scale(1.0 / len);
        let normal = Vec2::new(-dir.y * sign, dir.x * sign);
        let shift = normal.scale(options.distance);
        segs.push(OffsetSegment {
            p0: LocalOffsetPt {
                xy: a.xy + shift,
                z: a.z,
            },
            p1: LocalOffsetPt {
                xy: b.xy + shift,
                z: b.z,
            },
            dir,
        });
    }

    // Build raw offset polyline with miter / bevel joins.
    let mut raw = Vec::with_capacity(n + 2);
    if closed {
        let mut join_ranges: Vec<(usize, usize)> = Vec::with_capacity(n);
        for k in 0..n {
            let start = raw.len();
            let prev_idx = (k + n - 1) % n;
            push_corner_join(
                &mut raw,
                segs[prev_idx],
                segs[k],
                cleaned_local[k],
                options.distance,
                options.miter_limit,
            );
            join_ranges.push((start, raw.len() - 1));
        }
        // Detect total double-inversion collapse (e.g. square offset inward past half-width,
        // where both axes invert so signed area stays positive even though every edge reversed).
        let any_edge_forward = (0..n).any(|i| {
            let (_, edge_start_idx) = join_ranges[i];
            let (edge_end_idx, _) = join_ranges[(i + 1) % n];
            let edge_vec = raw[edge_end_idx].xy - raw[edge_start_idx].xy;
            edge_vec.dot(segs[i].dir) > EDIT_COINCIDENT_EPS
        });
        if !any_edge_forward {
            return Err(GeomError::InvalidParameter(
                "closed polyline collapsed completely under offset".to_string(),
            ));
        }
    } else {
        raw.push(segs[0].p0);
        for k in 1..(n - 1) {
            push_corner_join(
                &mut raw,
                segs[k - 1],
                segs[k],
                cleaned_local[k],
                options.distance,
                options.miter_limit,
            );
        }
        raw.push(segs[seg_count - 1].p1);
    }

    let deduped = dedup_consecutive_xy(raw, closed);
    let cleaned_offset = if closed {
        let orig_sign = orig_signed_area.signum();
        let resolved = cleanup_closed_self_intersections(deduped, orig_sign);
        if resolved.len() < 3 {
            return Err(GeomError::InvalidParameter(
                "closed polyline collapsed under offset (< 3 vertices remaining)".to_string(),
            ));
        }
        let final_area = signed_area_xy_local(&resolved);
        if !final_area.is_finite() || final_area * orig_sign <= OFFSET_MIN_AREA_EPS {
            return Err(GeomError::InvalidParameter(
                "closed polyline collapsed or inverted under offset".to_string(),
            ));
        }
        resolved
    } else {
        let resolved = cleanup_open_self_intersections(deduped);
        if resolved.len() < 2 {
            return Err(GeomError::InvalidParameter(
                "open polyline collapsed under offset (< 2 vertices remaining)".to_string(),
            ));
        }
        resolved
    };

    let mut out = Vec::with_capacity(cleaned_offset.len());
    for pt in cleaned_offset {
        let w_xy = frame.to_world_2d(pt.xy);
        let w = Vec3::new(w_xy.x, w_xy.y, pt.z + options.delta_z);
        validate_vec3(w)?;
        out.push(w);
    }
    Ok(out)
}
