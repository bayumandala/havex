//! Pure `f64` CAD segment editing operations (Delete, Move, Move Centre,
//! Move Fixed, Intersect & Trim, Grade, Uniform Grade, and Rotate).
//!
//! All geometric calculations are performed inside a [`LocalFrame`] so large UTM
//! coordinates (`E ~ 500_000 m, N ~ 9_800_000 m`) retain sub-nanometer precision.

use crate::edit::EDIT_COINCIDENT_EPS;
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec3};
use crate::primitives::Polyline3D;

/// Squared XY length threshold below which a segment is treated as degenerate.
const ZERO_SEG_LEN_SQ_EPS: f64 = 1e-24;

/// Length threshold below which a 2D direction vector has no well-defined bearing.
const ZERO_DIR_EPS: f64 = 1e-12;

/// Normalized 2D cross-product (`|sin(theta)|`) threshold below which two
/// directions are treated as parallel / collinear.
const PARALLEL_CROSS_EPS: f64 = 1e-12;

/// Result of deleting a single segment from a [`Polyline3D`].
#[derive(Debug, Clone, PartialEq)]
pub enum DeleteSegmentResult {
    /// Closed polygon opened into a single open string with the same vertex count.
    OpenedSingle(Polyline3D),
    /// Open string split at an interior segment into two separate open strings (`>= 2` vertices each).
    SplitTwo(Polyline3D, Polyline3D),
    /// Open string shortened by removing an end segment (`>= 2` vertices remaining).
    Shortened(Polyline3D),
}

/// Movement mode for [`move_polyline_segment`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentMoveMode {
    /// Translate both endpoints of the segment by `(target - reference)`.
    Free,
    /// Project horizontal displacement perpendicular to the segment direction;
    /// segment length and azimuth are preserved.
    CentrePerpendicular,
    /// Move the segment parallel to its original bearing while preserving the
    /// azimuth of both adjacent segments. Falls back to perpendicular offset on
    /// any end without an adjacent segment or whose adjacent segment is
    /// parallel/collinear (`|cross| < 1e-12`).
    FixedAdjacentBearings,
}

/// Preview of the XY line-line intersection between two 3D segments (including
/// virtual extensions beyond `[0, 1]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentIntersectionPreview {
    /// Intersection point with elevation interpolated/extrapolated along segment 1.
    pub point_z1: Vec3,
    /// Intersection point with elevation interpolated/extrapolated along segment 2.
    pub point_z2: Vec3,
    /// Parameter along segment 1 (`0.0` at `a0`, `1.0` at `a1`).
    pub t1: f64,
    /// Parameter along segment 2 (`0.0` at `b0`, `1.0` at `b1`).
    pub t2: f64,
}

/// Which side of a polyline (relative to the clicked segment) to keep during trim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimKeepSide {
    /// Keep the portion from the start of the polyline up to the intersection point.
    KeepStart,
    /// Keep the portion from the intersection point to the end of the polyline.
    KeepEnd,
}

/// Output of [`intersect_and_trim_two_polylines`].
#[derive(Debug, Clone, PartialEq)]
pub enum IntersectTrimResult {
    /// Two separate trimmed polylines (when `connect == false` or either polyline is closed).
    Separate(Polyline3D, Polyline3D),
    /// Single merged open string (when `connect == true` and both inputs are open strings).
    Connected(Polyline3D),
}

/// Supported units for specifying segment grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradeUnit {
    /// Percentage grade (`rise / run * 100`, e.g. `10.0` -> `0.10` slope).
    Percent,
    /// Horizontal-to-vertical ratio `1:n` (`slope = 1.0 / n`, `0.0` rejected).
    RatioOneToN,
    /// Slope angle in degrees (`slope = tan(deg)`, `|deg| >= 90°` rejected).
    Degrees,
}

#[inline]
fn validate_vec3(v: Vec3) -> Result<(), GeomError> {
    if !v.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(v.x, v.y, v.z));
    }
    Ok(())
}

fn validate_polyline(poly: &Polyline3D) -> Result<(), GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    Ok(())
}

fn validate_segment_index(poly: &Polyline3D, segment_idx: usize) -> Result<usize, GeomError> {
    validate_polyline(poly)?;
    let seg_count = poly.segment_count();
    if seg_count == 0 {
        return Err(GeomError::InvalidParameter(
            "polyline requires at least 2 vertices to address a segment".to_string(),
        ));
    }
    if segment_idx >= seg_count {
        return Err(GeomError::InvalidParameter(format!(
            "segment_idx {segment_idx} out of bounds for polyline with {seg_count} segments"
        )));
    }
    Ok(seg_count)
}

#[inline]
fn dist_3d_local(frame: LocalFrame, a: Vec3, b: Vec3) -> f64 {
    (frame.to_local(a) - frame.to_local(b)).length()
}

fn clone_with_vertices(template: &Polyline3D, vertices: Vec<Vec3>, closed: bool) -> Polyline3D {
    Polyline3D {
        vertices,
        closed,
        layer: template.layer.clone(),
        string_id: template.string_id.clone(),
    }
}

// ---------------------------------------------------------------------------
// 1. Delete Segment
// ---------------------------------------------------------------------------

/// Delete a single segment (`segment_idx`) from `poly`.
///
/// - **Closed polygon (`closed && len >= 3`):** opens into 1 open string starting at
///   `(segment_idx + 1) % n` and ending at `segment_idx` (vertex count unchanged).
/// - **Open string — interior segment:** splits into 2 open strings (`>= 2` vertices each).
/// - **Open string — end segment:** drops the dangling end vertex if `>= 2` vertices remain.
/// - Rejects with [`GeomError::InsufficientVertices`] if no valid piece (`>= 2` vertices)
///   remains (e.g. deleting the only segment of a 2-vertex open string).
pub fn delete_polyline_segment(
    poly: &Polyline3D,
    segment_idx: usize,
) -> Result<DeleteSegmentResult, GeomError> {
    validate_segment_index(poly, segment_idx)?;

    let n = poly.vertices.len();
    if poly.closed && n >= 3 {
        let mut vertices = Vec::with_capacity(n);
        for offset in 1..=n {
            vertices.push(poly.vertices[(segment_idx + offset) % n]);
        }
        return Ok(DeleteSegmentResult::OpenedSingle(clone_with_vertices(
            poly, vertices, false,
        )));
    }

    let left = &poly.vertices[0..=segment_idx];
    let right = &poly.vertices[segment_idx + 1..];

    match (left.len() >= 2, right.len() >= 2) {
        (true, true) => Ok(DeleteSegmentResult::SplitTwo(
            clone_with_vertices(poly, left.to_vec(), false),
            clone_with_vertices(poly, right.to_vec(), false),
        )),
        (true, false) => Ok(DeleteSegmentResult::Shortened(clone_with_vertices(
            poly,
            left.to_vec(),
            false,
        ))),
        (false, true) => Ok(DeleteSegmentResult::Shortened(clone_with_vertices(
            poly,
            right.to_vec(),
            false,
        ))),
        (false, false) => Err(GeomError::InsufficientVertices {
            remaining: 1,
            minimum: 2,
            closed: false,
        }),
    }
}

// ---------------------------------------------------------------------------
// 2. Move Segment
// ---------------------------------------------------------------------------

/// Move both endpoints of `segment_idx` in `poly` according to `mode`, using
/// displacement `(target - reference)` evaluated inside a [`LocalFrame`].
pub fn move_polyline_segment(
    poly: &Polyline3D,
    segment_idx: usize,
    mode: SegmentMoveMode,
    reference: Vec3,
    target: Vec3,
) -> Result<Polyline3D, GeomError> {
    validate_segment_index(poly, segment_idx)?;
    validate_vec3(reference)?;
    validate_vec3(target)?;

    let n = poly.vertices.len();
    let is_closed = poly.closed && n >= 3;
    let i0 = segment_idx;
    let i1 = (segment_idx + 1) % n;

    let a_world = poly.vertices[i0];
    let b_world = poly.vertices[i1];
    let frame = LocalFrame::new(a_world);
    let a = Vec3::ZERO;
    let b = frame.to_local(b_world);
    let delta = LocalFrame::new(reference).to_local(target);

    let (new_a_local, new_b_local) = match mode {
        SegmentMoveMode::Free => (a + delta, b + delta),
        SegmentMoveMode::CentrePerpendicular | SegmentMoveMode::FixedAdjacentBearings => {
            let seg_len = b.x.hypot(b.y);
            if seg_len <= ZERO_DIR_EPS {
                return Err(GeomError::InvalidParameter(
                    "cannot compute perpendicular direction for zero-length XY segment".to_string(),
                ));
            }
            let ux = b.x / seg_len;
            let uy = b.y / seg_len;
            // Unit normal 90° CCW from segment direction u.
            let nx = -uy;
            let ny = ux;
            let perp_dist = delta.x * nx + delta.y * ny;
            let perp_dx = nx * perp_dist;
            let perp_dy = ny * perp_dist;

            if mode == SegmentMoveMode::CentrePerpendicular {
                (
                    Vec3::new(a.x + perp_dx, a.y + perp_dy, a.z + delta.z),
                    Vec3::new(b.x + perp_dx, b.y + perp_dy, b.z + delta.z),
                )
            } else {
                // FixedAdjacentBearings: slide each endpoint along its adjacent segment line
                // to meet the parallel shifted line `(X - A) · n_hat = perp_dist`.
                let prev_idx = if is_closed {
                    Some((i0 + n - 1) % n)
                } else if i0 > 0 {
                    Some(i0 - 1)
                } else {
                    None
                };
                let next_idx = if is_closed {
                    Some((i1 + 1) % n)
                } else if i1 + 1 < n {
                    Some(i1 + 1)
                } else {
                    None
                };

                let (ax, ay) = slide_along_adjacent_or_perp(
                    a,
                    prev_idx.map(|idx| frame.to_local(poly.vertices[idx])),
                    (ux, uy),
                    perp_dist,
                    (perp_dx, perp_dy),
                );
                let (bx, by) = slide_along_adjacent_or_perp(
                    b,
                    next_idx.map(|idx| frame.to_local(poly.vertices[idx])),
                    (ux, uy),
                    perp_dist,
                    (perp_dx, perp_dy),
                );

                (
                    Vec3::new(ax, ay, a.z + delta.z),
                    Vec3::new(bx, by, b.z + delta.z),
                )
            }
        }
    };

    let new_a = frame.to_world(new_a_local);
    let new_b = frame.to_world(new_b_local);
    validate_vec3(new_a)?;
    validate_vec3(new_b)?;

    let mut out = poly.clone();
    out.vertices[i0] = new_a;
    out.vertices[i1] = new_b;
    Ok(out)
}

/// Slide `endpoint` along the line connecting it with `neighbor` until it reaches the
/// parallel line shifted by `perp_dist` along `n_hat = (-uy, ux)`. Falls back to
/// `(perp_dx, perp_dy)` if there is no neighbor, the neighbor coincides in XY, or
/// the adjacent direction is parallel/collinear (`|cross| < PARALLEL_CROSS_EPS`).
fn slide_along_adjacent_or_perp(
    endpoint: Vec3,
    neighbor: Option<Vec3>,
    seg_unit: (f64, f64),
    perp_dist: f64,
    perp_delta: (f64, f64),
) -> (f64, f64) {
    let Some(nb) = neighbor else {
        return (endpoint.x + perp_delta.0, endpoint.y + perp_delta.1);
    };
    let dx = endpoint.x - nb.x;
    let dy = endpoint.y - nb.y;
    let len = dx.hypot(dy);
    if len <= ZERO_DIR_EPS {
        return (endpoint.x + perp_delta.0, endpoint.y + perp_delta.1);
    }
    let vx = dx / len;
    let vy = dy / len;
    // v · n_hat = vx * (-uy) + vy * ux = ux * vy - uy * vx = cross(u, v).
    let cross = seg_unit.0 * vy - seg_unit.1 * vx;
    if cross.abs() < PARALLEL_CROSS_EPS {
        return (endpoint.x + perp_delta.0, endpoint.y + perp_delta.1);
    }
    let s = perp_dist / cross;
    (endpoint.x + s * vx, endpoint.y + s * vy)
}

// ---------------------------------------------------------------------------
// 3. Intersect & Trim
// ---------------------------------------------------------------------------

/// Compute the XY line-line intersection of two 3D segments `(a0, a1)` and `(b0, b1)`,
/// including virtual extensions (`t < 0` or `t > 1`), inside a [`LocalFrame`].
///
/// Returns `None` if any coordinate is non-finite, either segment is degenerate in XY,
/// or the two lines are parallel/collinear (`|sin(theta)| < 1e-12`).
pub fn compute_segment_intersection_xy(
    a0: Vec3,
    a1: Vec3,
    b0: Vec3,
    b1: Vec3,
) -> Option<SegmentIntersectionPreview> {
    if !(a0.is_finite() && a1.is_finite() && b0.is_finite() && b1.is_finite()) {
        return None;
    }
    let frame = LocalFrame::new(a0);
    let r = frame.to_local(a1);
    let q = frame.to_local(b0);
    let s = frame.to_local(b1) - q;

    let r_len_sq = r.x * r.x + r.y * r.y;
    let s_len_sq = s.x * s.x + s.y * s.y;
    if r_len_sq <= ZERO_SEG_LEN_SQ_EPS || s_len_sq <= ZERO_SEG_LEN_SQ_EPS {
        return None;
    }

    let denom = r.x * s.y - r.y * s.x;
    let sin_angle = denom.abs() / (r_len_sq * s_len_sq).sqrt();
    if !sin_angle.is_finite() || sin_angle < PARALLEL_CROSS_EPS {
        return None;
    }

    let t1 = (q.x * s.y - q.y * s.x) / denom;
    let t2 = (q.x * r.y - q.y * r.x) / denom;
    if !(t1.is_finite() && t2.is_finite()) {
        return None;
    }

    let ix = t1 * r.x;
    let iy = t1 * r.y;
    let z1 = t1 * r.z;
    let z2 = q.z + t2 * s.z;

    let point_z1 = frame.to_world(Vec3::new(ix, iy, z1));
    let point_z2 = frame.to_world(Vec3::new(ix, iy, z2));
    if !(point_z1.is_finite() && point_z2.is_finite()) {
        return None;
    }

    Some(SegmentIntersectionPreview {
        point_z1,
        point_z2,
        t1,
        t2,
    })
}

fn trim_single_polyline_at_intersection(
    poly: &Polyline3D,
    seg_idx: usize,
    keep: TrimKeepSide,
    intersection: Vec3,
) -> Result<Polyline3D, GeomError> {
    let n = poly.vertices.len();
    let is_closed = poly.closed && n >= 3;
    let frame = LocalFrame::new(intersection);

    if is_closed {
        let mut out = poly.clone();
        let target_idx = match keep {
            TrimKeepSide::KeepStart => (seg_idx + 1) % n,
            TrimKeepSide::KeepEnd => seg_idx,
        };
        out.vertices[target_idx] = intersection;
        return Ok(out);
    }

    let mut vertices = match keep {
        TrimKeepSide::KeepStart => {
            let mut v = poly.vertices[0..=seg_idx].to_vec();
            if let Some(last) = v.last_mut() {
                if dist_3d_local(frame, *last, intersection) <= EDIT_COINCIDENT_EPS {
                    *last = intersection;
                } else {
                    v.push(intersection);
                }
            }
            v
        }
        TrimKeepSide::KeepEnd => {
            let mut v = Vec::with_capacity(n - seg_idx);
            v.push(intersection);
            let next_idx = seg_idx + 1;
            let start_idx = if dist_3d_local(frame, poly.vertices[next_idx], intersection)
                <= EDIT_COINCIDENT_EPS
            {
                next_idx + 1
            } else {
                next_idx
            };
            if start_idx < n {
                v.extend_from_slice(&poly.vertices[start_idx..]);
            }
            v
        }
    };

    if vertices.len() < 2 {
        return Err(GeomError::InsufficientVertices {
            remaining: vertices.len(),
            minimum: 2,
            closed: false,
        });
    }

    vertices.shrink_to_fit();
    Ok(clone_with_vertices(poly, vertices, false))
}

/// Intersect `seg1` of `poly1` with `seg2` of `poly2` in XY and trim both polylines
/// to the kept sides at the intersection point.
///
/// - When `use_z2 == false`, uses `Z1` interpolated/extrapolated along `seg1`;
///   when `use_z2 == true`, uses `Z2` along `seg2`.
/// - When `connect == true` and both polylines are open strings, merges them into a
///   single continuous open string (inheriting `poly1`'s `layer` and `string_id`)
///   without duplicating the intersection vertex.
#[allow(clippy::too_many_arguments)]
pub fn intersect_and_trim_two_polylines(
    poly1: &Polyline3D,
    seg1: usize,
    keep1: TrimKeepSide,
    poly2: &Polyline3D,
    seg2: usize,
    keep2: TrimKeepSide,
    use_z2: bool,
    connect: bool,
) -> Result<IntersectTrimResult, GeomError> {
    validate_segment_index(poly1, seg1)?;
    validate_segment_index(poly2, seg2)?;

    let n1 = poly1.vertices.len();
    let n2 = poly2.vertices.len();
    let a0 = poly1.vertices[seg1];
    let a1 = poly1.vertices[(seg1 + 1) % n1];
    let b0 = poly2.vertices[seg2];
    let b1 = poly2.vertices[(seg2 + 1) % n2];

    let preview = compute_segment_intersection_xy(a0, a1, b0, b1).ok_or_else(|| {
        GeomError::InvalidParameter(
            "segments are parallel, collinear, or degenerate in XY".to_string(),
        )
    })?;
    let pt = if use_z2 {
        preview.point_z2
    } else {
        preview.point_z1
    };

    let trimmed1 = trim_single_polyline_at_intersection(poly1, seg1, keep1, pt)?;
    let trimmed2 = trim_single_polyline_at_intersection(poly2, seg2, keep2, pt)?;

    if connect && !poly1.closed && !poly2.closed {
        let mut merged = trimmed1.vertices;
        if keep1 == TrimKeepSide::KeepEnd {
            merged.reverse();
        }
        let mut second = trimmed2.vertices;
        if keep2 == TrimKeepSide::KeepStart {
            second.reverse();
        }
        // Both sequences now meet at `pt` (`merged.last() == second.first() == pt`).
        if second.len() > 1 {
            merged.extend_from_slice(&second[1..]);
        }
        return Ok(IntersectTrimResult::Connected(clone_with_vertices(
            poly1, merged, false,
        )));
    }

    Ok(IntersectTrimResult::Separate(trimmed1, trimmed2))
}

/// Intersect two distinct segments (`seg1 != seg2`) of the same polyline in XY and
/// trim the polyline at the intersection point.
///
/// - **Open polyline:**
///   - `(KeepStart, KeepEnd)` on `(lo, hi)` keeps the outer arms `[0..=lo, pt, hi+1..]` (open, `>= 2` vertices).
///   - `(KeepEnd, KeepStart)` on `(lo, hi)` keeps the interior loop `[pt, lo+1..=hi]` as a closed polygon (`>= 3` vertices).
/// - **Closed polygon:**
///   - `(KeepStart, KeepEnd)` on `(lo, hi)` keeps the wrap-around arc `[pt, (hi+1)%n..=lo]` (closed, `>= 3` vertices).
///   - `(KeepEnd, KeepStart)` on `(lo, hi)` keeps the forward arc `[pt, lo+1..=hi]` (closed, `>= 3` vertices).
pub fn intersect_and_trim_same_polyline(
    poly: &Polyline3D,
    seg1: usize,
    keep1: TrimKeepSide,
    seg2: usize,
    keep2: TrimKeepSide,
    use_z2: bool,
) -> Result<Polyline3D, GeomError> {
    validate_segment_index(poly, seg1)?;
    validate_segment_index(poly, seg2)?;
    if seg1 == seg2 {
        return Err(GeomError::InvalidParameter(
            "cannot intersect a segment with itself".to_string(),
        ));
    }

    let n = poly.vertices.len();
    let is_closed = poly.closed && n >= 3;
    let a0 = poly.vertices[seg1];
    let a1 = poly.vertices[(seg1 + 1) % n];
    let b0 = poly.vertices[seg2];
    let b1 = poly.vertices[(seg2 + 1) % n];

    let preview = compute_segment_intersection_xy(a0, a1, b0, b1).ok_or_else(|| {
        GeomError::InvalidParameter(
            "segments are parallel, collinear, or degenerate in XY".to_string(),
        )
    })?;
    let pt = if use_z2 {
        preview.point_z2
    } else {
        preview.point_z1
    };

    let (lo, keep_lo, hi, keep_hi) = if seg1 < seg2 {
        (seg1, keep1, seg2, keep2)
    } else {
        (seg2, keep2, seg1, keep1)
    };

    let frame = LocalFrame::new(pt);

    if !is_closed {
        match (keep_lo, keep_hi) {
            (TrimKeepSide::KeepStart, TrimKeepSide::KeepEnd) => {
                let mut out = poly.vertices[0..=lo].to_vec();
                if let Some(last) = out.last_mut() {
                    if dist_3d_local(frame, *last, pt) <= EDIT_COINCIDENT_EPS {
                        *last = pt;
                    } else {
                        out.push(pt);
                    }
                }
                let next_idx = hi + 1;
                let start_idx =
                    if dist_3d_local(frame, poly.vertices[next_idx], pt) <= EDIT_COINCIDENT_EPS {
                        next_idx + 1
                    } else {
                        next_idx
                    };
                if start_idx < n {
                    out.extend_from_slice(&poly.vertices[start_idx..]);
                }
                if out.len() < 2 {
                    return Err(GeomError::InsufficientVertices {
                        remaining: out.len(),
                        minimum: 2,
                        closed: false,
                    });
                }
                Ok(clone_with_vertices(poly, out, false))
            }
            (TrimKeepSide::KeepEnd, TrimKeepSide::KeepStart) => {
                let mut out = Vec::with_capacity(hi - lo + 1);
                out.push(pt);
                for &v in &poly.vertices[(lo + 1)..=hi] {
                    if let Some(&last) = out.last() {
                        if dist_3d_local(frame, last, v) <= EDIT_COINCIDENT_EPS {
                            continue;
                        }
                    }
                    out.push(v);
                }
                if out.len() > 1
                    && dist_3d_local(frame, out[0], out[out.len() - 1]) <= EDIT_COINCIDENT_EPS
                {
                    out.pop();
                }
                if out.len() < 3 {
                    return Err(GeomError::InsufficientVertices {
                        remaining: out.len(),
                        minimum: 3,
                        closed: true,
                    });
                }
                Ok(clone_with_vertices(poly, out, true))
            }
            _ => Err(GeomError::InvalidParameter(
                "incompatible trim keep sides for same-polyline intersection".to_string(),
            )),
        }
    } else {
        let mut out = Vec::with_capacity(n);
        out.push(pt);
        match (keep_lo, keep_hi) {
            (TrimKeepSide::KeepStart, TrimKeepSide::KeepEnd) => {
                // Wrap-around arc: (hi + 1) % n ..= lo
                let mut idx = (hi + 1) % n;
                loop {
                    let v = poly.vertices[idx];
                    if let Some(&last) = out.last() {
                        if dist_3d_local(frame, last, v) > EDIT_COINCIDENT_EPS {
                            out.push(v);
                        }
                    }
                    if idx == lo {
                        break;
                    }
                    idx = (idx + 1) % n;
                }
            }
            (TrimKeepSide::KeepEnd, TrimKeepSide::KeepStart) => {
                // Forward arc: lo + 1 ..= hi
                for &v in &poly.vertices[(lo + 1)..=hi] {
                    if let Some(&last) = out.last() {
                        if dist_3d_local(frame, last, v) > EDIT_COINCIDENT_EPS {
                            out.push(v);
                        }
                    }
                }
            }
            _ => {
                return Err(GeomError::InvalidParameter(
                    "incompatible trim keep sides for same-polyline intersection".to_string(),
                ));
            }
        }
        if out.len() > 1 && dist_3d_local(frame, out[0], out[out.len() - 1]) <= EDIT_COINCIDENT_EPS
        {
            out.pop();
        }
        if out.len() < 3 {
            return Err(GeomError::InsufficientVertices {
                remaining: out.len(),
                minimum: 3,
                closed: true,
            });
        }
        Ok(clone_with_vertices(poly, out, true))
    }
}

// ---------------------------------------------------------------------------
// 4. Grade & Uniform Grade
// ---------------------------------------------------------------------------

/// Convert a grade value in `unit` to dimensionless slope ratio (`ΔZ / dist_xy`).
///
/// Rejects non-finite values, `0.0` for [`GradeUnit::RatioOneToN`], and
/// `|deg| >= 90.0` for [`GradeUnit::Degrees`].
pub fn grade_value_to_slope(value: f64, unit: GradeUnit) -> Result<f64, GeomError> {
    if !value.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "grade value must be finite, got {value}"
        )));
    }
    let slope = match unit {
        GradeUnit::Percent => value / 100.0,
        GradeUnit::RatioOneToN => {
            if value == 0.0 {
                return Err(GeomError::InvalidParameter(
                    "grade ratio 1:n cannot be 0".to_string(),
                ));
            }
            1.0 / value
        }
        GradeUnit::Degrees => {
            if value.abs() >= 90.0 {
                return Err(GeomError::InvalidParameter(format!(
                    "grade angle in degrees must satisfy |deg| < 90, got {value}"
                )));
            }
            value.to_radians().tan()
        }
    };
    if !slope.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "computed slope ratio is non-finite for value {value}"
        )));
    }
    Ok(slope)
}

fn validate_vertex_range(
    poly: &Polyline3D,
    ordered_vertex_indices: &[usize],
) -> Result<(), GeomError> {
    validate_polyline(poly)?;
    if ordered_vertex_indices.len() < 2 {
        return Err(GeomError::InvalidParameter(
            "segment range requires at least 2 vertex indices".to_string(),
        ));
    }
    let n = poly.vertices.len();
    for &idx in ordered_vertex_indices {
        if idx >= n {
            return Err(GeomError::InvalidParameter(format!(
                "vertex index {idx} out of bounds for polyline with {n} vertices"
            )));
        }
    }
    Ok(())
}

/// Apply a constant grade (`value`, `unit`) along `ordered_vertex_indices` in `poly`.
///
/// - The first vertex `ordered_vertex_indices[0]` acts as the elevation anchor.
/// - Each subsequent vertex in the range is updated to `Z_k = Z_{k-1} + dist_xy * slope`.
/// - Vertices outside `ordered_vertex_indices` retain their original `Z` unchanged.
pub fn apply_grade_to_segment_range(
    poly: &Polyline3D,
    ordered_vertex_indices: &[usize],
    value: f64,
    unit: GradeUnit,
) -> Result<Polyline3D, GeomError> {
    validate_vertex_range(poly, ordered_vertex_indices)?;
    let slope = grade_value_to_slope(value, unit)?;
    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;

    let mut out = poly.clone();
    let mut cur_z = poly.vertices[ordered_vertex_indices[0]].z;

    for pair in ordered_vertex_indices.windows(2) {
        let a = frame.to_local(poly.vertices[pair[0]]);
        let b = frame.to_local(poly.vertices[pair[1]]);
        let dist_xy = (b.x - a.x).hypot(b.y - a.y);
        cur_z += dist_xy * slope;
        if !cur_z.is_finite() {
            return Err(GeomError::NonFiniteCoordinate(
                out.vertices[pair[1]].x,
                out.vertices[pair[1]].y,
                cur_z,
            ));
        }
        out.vertices[pair[1]].z = cur_z;
    }

    Ok(out)
}

/// Linearly interpolate elevations of interior vertices along `ordered_vertex_indices`
/// proportional to cumulative horizontal (XY) distance so the range has a uniform grade.
///
/// - Start and end vertices of `ordered_vertex_indices` retain their exact original `Z`.
/// - Vertices outside `ordered_vertex_indices` retain their original `Z` unchanged.
pub fn apply_uniform_grade_to_segment_range(
    poly: &Polyline3D,
    ordered_vertex_indices: &[usize],
) -> Result<Polyline3D, GeomError> {
    validate_vertex_range(poly, ordered_vertex_indices)?;
    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;

    let count = ordered_vertex_indices.len();
    let mut cum_dist = Vec::with_capacity(count);
    cum_dist.push(0.0);
    let mut total_dist = 0.0;
    for pair in ordered_vertex_indices.windows(2) {
        let a = frame.to_local(poly.vertices[pair[0]]);
        let b = frame.to_local(poly.vertices[pair[1]]);
        total_dist += (b.x - a.x).hypot(b.y - a.y);
        cum_dist.push(total_dist);
    }

    let z_start = poly.vertices[ordered_vertex_indices[0]].z;
    let z_end = poly.vertices[ordered_vertex_indices[count - 1]].z;
    let dz = z_end - z_start;

    let mut out = poly.clone();
    for k in 1..(count - 1) {
        let t = if total_dist > 0.0 {
            cum_dist[k] / total_dist
        } else {
            (k as f64) / ((count - 1) as f64)
        };
        let z = z_start + t * dz;
        let idx = ordered_vertex_indices[k];
        if !z.is_finite() {
            return Err(GeomError::NonFiniteCoordinate(
                out.vertices[idx].x,
                out.vertices[idx].y,
                z,
            ));
        }
        out.vertices[idx].z = z;
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// 5. Rotate Segment
// ---------------------------------------------------------------------------

/// Rotate both endpoints of `segment_idx` in `poly` clockwise by `delta_rad_cw`
/// radians around `pivot` in the XY plane, preserving `Z` unchanged.
///
/// Clockwise convention matches Grid North azimuth (`+Y` North rotated `+π/2` CW -> `+X` East):
/// - `x' = pivot.x + (x - pivot.x) * cos(θ) + (y - pivot.y) * sin(θ)`
/// - `y' = pivot.y - (x - pivot.x) * sin(θ) + (y - pivot.y) * cos(θ)`
/// - `z' = z`
pub fn rotate_polyline_segment(
    poly: &Polyline3D,
    segment_idx: usize,
    pivot: Vec3,
    delta_rad_cw: f64,
) -> Result<Polyline3D, GeomError> {
    validate_segment_index(poly, segment_idx)?;
    validate_vec3(pivot)?;
    if !delta_rad_cw.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "rotation angle must be finite, got {delta_rad_cw}"
        )));
    }

    let n = poly.vertices.len();
    let i0 = segment_idx;
    let i1 = (segment_idx + 1) % n;

    let frame = LocalFrame::new(pivot);
    let (sin_a, cos_a) = delta_rad_cw.sin_cos();

    let rotate_pt = |p: Vec3| -> Result<Vec3, GeomError> {
        let local = frame.to_local(p);
        let rx = local.x * cos_a + local.y * sin_a;
        let ry = -local.x * sin_a + local.y * cos_a;
        let out = Vec3::new(pivot.x + rx, pivot.y + ry, p.z);
        validate_vec3(out)?;
        Ok(out)
    };

    let new_a = rotate_pt(poly.vertices[i0])?;
    let new_b = rotate_pt(poly.vertices[i1])?;

    let mut out = poly.clone();
    out.vertices[i0] = new_a;
    out.vertices[i1] = new_b;
    Ok(out)
}
