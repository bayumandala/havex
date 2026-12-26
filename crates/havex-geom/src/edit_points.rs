//! Pure `f64` CAD vertex editing operations (Edit Z, Insert, Delete, Move,
//! Reverse, Reorder, Filter, and Global Drafting Constraints).
//!
//! All geometric calculations are performed inside a [`LocalFrame`] so large UTM
//! coordinates (`E ~ 500_000 m, N ~ 9_800_000 m`) retain sub-nanometer precision.

use crate::error::GeomError;
use crate::math::{LocalFrame, Vec3};
use crate::primitives::Polyline3D;

/// Squared length threshold below which a segment is treated as degenerate.
const ZERO_SEG_LEN_SQ_EPS: f64 = 1e-24;

/// Distance threshold below which a cursor offset from the reference point has no
/// well-defined horizontal direction.
const ZERO_DIR_EPS: f64 = 1e-12;

/// Global drafting constraints applied while placing or moving a point.
///
/// - `lock_distance_2d`: locks horizontal 2D distance `d >= 0` from the reference point.
/// - `lock_azimuth_deg`: locks horizontal direction using Grid North azimuth
///   (`0° = +Y / North`, `90° = +X / East`, clockwise).
/// - `lock_z`: locks world elevation `Z` (RL) to a fixed value.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DraftingConstraints {
    pub lock_distance_2d: Option<f64>,
    pub lock_azimuth_deg: Option<f64>,
    pub lock_z: Option<f64>,
}

/// Elevation editing mode for [`edit_polyline_z`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditZMode {
    /// Replace every vertex elevation with the given RL value.
    Absolute,
    /// Shift every vertex elevation by `delta_z`.
    Relative,
}

/// Vertex simplification / filtering criterion for [`identify_filtered_vertex_indices`]
/// and [`filter_polyline_vertices`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertexFilterMethod {
    /// 3D Euclidean distance between consecutive kept vertices.
    Slope3D,
    /// 2D horizontal (XY) distance between consecutive kept vertices.
    Horizontal2D,
    /// 3D perpendicular distance from vertex `v[i]` to neighbor segment `v[i-1]–v[i+1]`.
    FromSegment,
    /// 3D perpendicular distance from interior vertex `v[i]` to baseline `v[0]–v[n-1]`
    /// (open polylines only).
    FromLine,
    /// Absolute Easting (`|ΔX|`) difference between consecutive kept vertices.
    DeltaX,
    /// Absolute Northing (`|ΔY|`) difference between consecutive kept vertices.
    DeltaY,
    /// Absolute elevation (`|ΔZ|`) difference between consecutive kept vertices.
    DeltaZ,
}

#[inline]
fn validate_vec3(v: Vec3) -> Result<(), GeomError> {
    if !v.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(v.x, v.y, v.z));
    }
    Ok(())
}

fn validate_polyline_vertices(poly: &Polyline3D) -> Result<(), GeomError> {
    if poly.vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &v in &poly.vertices {
        validate_vec3(v)?;
    }
    Ok(())
}

/// Minimum allowed vertex count for a polyline or polygon (`3` for closed, `2` for open).
#[inline]
pub const fn min_vertices_for_polyline(closed: bool) -> usize {
    if closed {
        3
    } else {
        2
    }
}

// ---------------------------------------------------------------------------
// 1. Global Drafting Constraints
// ---------------------------------------------------------------------------

/// Resolve a target 3D point from `raw_target` relative to `reference` under active
/// [`DraftingConstraints`] inside a [`LocalFrame`] anchored at `reference`.
///
/// Grid Azimuth convention: `0° = North (+Y)`, `90° = East (+X)`, clockwise:
/// `ΔE = d * sin(θ)`, `ΔN = d * cos(θ)`.
pub fn resolve_constrained_point(
    reference: Vec3,
    raw_target: Vec3,
    constraints: &DraftingConstraints,
) -> Result<Vec3, GeomError> {
    validate_vec3(reference)?;
    validate_vec3(raw_target)?;

    if let Some(d) = constraints.lock_distance_2d {
        if !d.is_finite() || d < 0.0 {
            return Err(GeomError::InvalidParameter(format!(
                "lock_distance_2d must be finite and >= 0, got {d}"
            )));
        }
    }
    if let Some(az) = constraints.lock_azimuth_deg {
        if !az.is_finite() {
            return Err(GeomError::InvalidParameter(format!(
                "lock_azimuth_deg must be finite, got {az}"
            )));
        }
    }
    if let Some(z) = constraints.lock_z {
        if !z.is_finite() {
            return Err(GeomError::InvalidParameter(format!(
                "lock_z must be finite, got {z}"
            )));
        }
    }

    let z = constraints.lock_z.unwrap_or(raw_target.z);
    let frame = LocalFrame::new(reference);
    let local = frame.to_local(raw_target);

    let (x, y) = match (constraints.lock_distance_2d, constraints.lock_azimuth_deg) {
        (Some(d), Some(az_deg)) => {
            let (sin_a, cos_a) = az_deg.to_radians().sin_cos();
            (reference.x + d * sin_a, reference.y + d * cos_a)
        }
        (None, Some(az_deg)) => {
            let (sin_a, cos_a) = az_deg.to_radians().sin_cos();
            // Project onto the ray originating at `reference` along Grid Azimuth `az_deg`.
            let t = (local.x * sin_a + local.y * cos_a).max(0.0);
            (reference.x + t * sin_a, reference.y + t * cos_a)
        }
        (Some(d), None) => {
            if d == 0.0 {
                (reference.x, reference.y)
            } else {
                let len = local.x.hypot(local.y);
                if len <= ZERO_DIR_EPS {
                    // Fallback to Grid North (azimuth 0°) when cursor coincides with reference.
                    (reference.x, reference.y + d)
                } else {
                    let scale = d / len;
                    (reference.x + local.x * scale, reference.y + local.y * scale)
                }
            }
        }
        (None, None) => (raw_target.x, raw_target.y),
    };

    let out = Vec3::new(x, y, z);
    validate_vec3(out)?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// 2. Edit Z
// ---------------------------------------------------------------------------

/// Edit elevation (`Z`) of every vertex in `poly` using `Absolute` or `Relative` mode.
pub fn edit_polyline_z(
    poly: &Polyline3D,
    mode: EditZMode,
    value: f64,
) -> Result<Polyline3D, GeomError> {
    validate_polyline_vertices(poly)?;
    if !value.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "elevation value must be finite, got {value}"
        )));
    }

    let mut out = poly.clone();
    for v in &mut out.vertices {
        match mode {
            EditZMode::Absolute => v.z = value,
            EditZMode::Relative => v.z += value,
        }
        validate_vec3(*v)?;
    }
    Ok(out)
}

/// Shift elevation (`Z`) by `delta_z` for the specified vertex `indices` in `poly`.
///
/// Duplicate indices in `indices` are deduplicated so each selected vertex is shifted
/// at most once.
pub fn update_polyline_vertices_delta_z(
    poly: &Polyline3D,
    indices: &[usize],
    delta_z: f64,
) -> Result<Polyline3D, GeomError> {
    validate_polyline_vertices(poly)?;
    if !delta_z.is_finite() {
        return Err(GeomError::InvalidParameter(format!(
            "delta_z must be finite, got {delta_z}"
        )));
    }

    let n = poly.vertices.len();
    let mut selected = vec![false; n];
    for &idx in indices {
        if idx >= n {
            return Err(GeomError::InvalidParameter(format!(
                "vertex index {idx} out of bounds for polyline with {n} vertices"
            )));
        }
        selected[idx] = true;
    }

    let mut out = poly.clone();
    for (idx, is_sel) in selected.into_iter().enumerate() {
        if is_sel {
            out.vertices[idx].z += delta_z;
            validate_vec3(out.vertices[idx])?;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 3. Insert & Coincidence Finders
// ---------------------------------------------------------------------------

/// Insert `point` into segment `segment_index` of `poly` (between `v[segment_index]`
/// and `v[(segment_index + 1) % n]`).
pub fn insert_vertex_in_segment(
    poly: &Polyline3D,
    segment_index: usize,
    point: Vec3,
) -> Result<Polyline3D, GeomError> {
    validate_polyline_vertices(poly)?;
    validate_vec3(point)?;

    let seg_count = poly.segment_count();
    if seg_count == 0 {
        return Err(GeomError::InvalidParameter(
            "polyline requires at least 2 vertices to insert into a segment".to_string(),
        ));
    }
    if segment_index >= seg_count {
        return Err(GeomError::InvalidParameter(format!(
            "segment_index {segment_index} out of bounds for polyline with {seg_count} segments"
        )));
    }

    let mut out = poly.clone();
    out.vertices.insert(segment_index + 1, point);
    Ok(out)
}

/// Find all `(poly_idx, vertex_idx)` pairs across `polylines` whose 3D distance to
/// `target` (computed in [`LocalFrame`]) is `<= tolerance`.
pub fn find_coincident_vertices(
    polylines: &[Polyline3D],
    target: Vec3,
    tolerance: f64,
) -> Vec<(usize, usize)> {
    if !target.is_finite() || !tolerance.is_finite() || tolerance < 0.0 {
        return Vec::new();
    }
    let frame = LocalFrame::new(target);
    let tol_sq = tolerance * tolerance;
    let mut matches = Vec::new();

    for (poly_idx, poly) in polylines.iter().enumerate() {
        for (v_idx, &v) in poly.vertices.iter().enumerate() {
            if v.is_finite() && frame.to_local(v).length_sq() <= tol_sq {
                matches.push((poly_idx, v_idx));
            }
        }
    }
    matches
}

/// Find all `(poly_idx, segment_idx)` pairs across `polylines` whose 3D point-to-segment
/// distance to `target` (computed in [`LocalFrame`]) is `<= tolerance`.
pub fn find_coincident_segments(
    polylines: &[Polyline3D],
    target: Vec3,
    tolerance: f64,
) -> Vec<(usize, usize)> {
    if !target.is_finite() || !tolerance.is_finite() || tolerance < 0.0 {
        return Vec::new();
    }
    let frame = LocalFrame::new(target);
    let tol_sq = tolerance * tolerance;
    let mut matches = Vec::new();

    for (poly_idx, poly) in polylines.iter().enumerate() {
        let seg_count = poly.segment_count();
        let n = poly.vertices.len();
        for seg_idx in 0..seg_count {
            let a_w = poly.vertices[seg_idx];
            let b_w = poly.vertices[(seg_idx + 1) % n];
            if !a_w.is_finite() || !b_w.is_finite() {
                continue;
            }
            let a = frame.to_local(a_w);
            let b = frame.to_local(b_w);
            let ab = b - a;
            let ab_len_sq = ab.length_sq();
            let dist_sq = if ab_len_sq <= ZERO_SEG_LEN_SQ_EPS {
                a.length_sq()
            } else {
                let t = ((-a.dot(ab)) / ab_len_sq).clamp(0.0, 1.0);
                (a + ab.scale(t)).length_sq()
            };
            if dist_sq <= tol_sq {
                matches.push((poly_idx, seg_idx));
            }
        }
    }
    matches
}

// ---------------------------------------------------------------------------
// 4. Delete & Path Resolution
// ---------------------------------------------------------------------------

/// Delete the specified vertex `indices` from `poly`, enforcing the Minimum Vertex Guard
/// (`>= 2` for open polylines, `>= 3` for closed polygons).
pub fn delete_polyline_vertices(
    poly: &Polyline3D,
    indices: &[usize],
) -> Result<Polyline3D, GeomError> {
    validate_polyline_vertices(poly)?;

    let n = poly.vertices.len();
    let mut delete_mask = vec![false; n];
    let mut deleted_count = 0usize;
    for &idx in indices {
        if idx >= n {
            return Err(GeomError::InvalidParameter(format!(
                "vertex index {idx} out of bounds for polyline with {n} vertices"
            )));
        }
        if !delete_mask[idx] {
            delete_mask[idx] = true;
            deleted_count += 1;
        }
    }

    let remaining = n - deleted_count;
    let minimum = min_vertices_for_polyline(poly.closed);
    if remaining < minimum {
        return Err(GeomError::InsufficientVertices {
            remaining,
            minimum,
            closed: poly.closed,
        });
    }

    let mut out = poly.clone();
    out.vertices = poly
        .vertices
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (!delete_mask[i]).then_some(v))
        .collect();
    Ok(out)
}

/// Resolve the ordered inclusive list of vertex indices from `start` to `end`.
///
/// - For open polylines (`closed == false`), returns the unique path between `start` and `end`.
/// - For closed polygons (`closed == true`), steps forward (`direction >= 0`) or backward
///   (`direction < 0`) modulo `num_vertices`.
/// - When `start == end`, returns `vec![start]`.
/// - Returns an empty `Vec` if `num_vertices == 0` or `start`/`end` is out of bounds.
pub fn resolve_vertex_path_indices(
    num_vertices: usize,
    closed: bool,
    start: usize,
    end: usize,
    direction: i8,
) -> Vec<usize> {
    if num_vertices == 0 || start >= num_vertices || end >= num_vertices {
        return Vec::new();
    }
    if start == end {
        return vec![start];
    }

    if !closed {
        return if start < end {
            (start..=end).collect()
        } else {
            (end..=start).rev().collect()
        };
    }

    let mut path = Vec::with_capacity(num_vertices);
    let mut cur = start;
    path.push(cur);
    for _ in 0..num_vertices {
        if cur == end {
            break;
        }
        cur = if direction >= 0 {
            (cur + 1) % num_vertices
        } else {
            (cur + num_vertices - 1) % num_vertices
        };
        path.push(cur);
    }
    path
}

// ---------------------------------------------------------------------------
// 5. Move
// ---------------------------------------------------------------------------

/// Move a single vertex at `vertex_idx` in `poly` to `new_pos`.
pub fn move_polyline_vertex(
    poly: &Polyline3D,
    vertex_idx: usize,
    new_pos: Vec3,
) -> Result<Polyline3D, GeomError> {
    validate_polyline_vertices(poly)?;
    validate_vec3(new_pos)?;

    let n = poly.vertices.len();
    if vertex_idx >= n {
        return Err(GeomError::InvalidParameter(format!(
            "vertex_idx {vertex_idx} out of bounds for polyline with {n} vertices"
        )));
    }

    let mut out = poly.clone();
    out.vertices[vertex_idx] = new_pos;
    Ok(out)
}

// ---------------------------------------------------------------------------
// 6. Reverse & Reorder
// ---------------------------------------------------------------------------

/// Reverse the vertex order of `poly` (`v[0..n]` → `v[n-1..0]`).
pub fn reverse_polyline(poly: &Polyline3D) -> Polyline3D {
    let mut out = poly.clone();
    out.vertices.reverse();
    out
}

/// Reorder vertex sequence of `poly` so it starts at `start_idx` and proceeds toward
/// adjacent vertex `next_idx` (wrapping around modulo `len` for both closed polygons
/// and open strings).
///
/// Requires `poly.vertices.len() > 2` and `next_idx` adjacent to `start_idx` modulo `len`.
pub fn reorder_polyline(
    poly: &Polyline3D,
    start_idx: usize,
    next_idx: usize,
) -> Result<Polyline3D, GeomError> {
    validate_polyline_vertices(poly)?;

    let n = poly.vertices.len();
    if n <= 2 {
        return Err(GeomError::InvalidParameter(format!(
            "reorder requires more than 2 vertices, got {n}"
        )));
    }
    if start_idx >= n || next_idx >= n {
        return Err(GeomError::InvalidParameter(format!(
            "start_idx ({start_idx}) or next_idx ({next_idx}) out of bounds for {n} vertices"
        )));
    }

    let fwd_next = (start_idx + 1) % n;
    let bwd_next = (start_idx + n - 1) % n;

    let reordered: Vec<Vec3> = if next_idx == fwd_next {
        (0..n).map(|k| poly.vertices[(start_idx + k) % n]).collect()
    } else if next_idx == bwd_next {
        (0..n)
            .map(|k| poly.vertices[(start_idx + n - (k % n)) % n])
            .collect()
    } else {
        return Err(GeomError::InvalidParameter(format!(
            "next_idx ({next_idx}) must be adjacent to start_idx ({start_idx}) modulo {n}"
        )));
    };

    let mut out = poly.clone();
    out.vertices = reordered;
    Ok(out)
}

// ---------------------------------------------------------------------------
// 7. Filter
// ---------------------------------------------------------------------------

#[inline]
fn point_to_segment_distance_3d(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let ab_len_sq = ab.length_sq();
    if ab_len_sq <= ZERO_SEG_LEN_SQ_EPS {
        (p - a).length()
    } else {
        let t = ((p - a).dot(ab) / ab_len_sq).clamp(0.0, 1.0);
        (p - (a + ab.scale(t))).length()
    }
}

#[inline]
fn point_to_line_distance_3d(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let ab_len_sq = ab.length_sq();
    if ab_len_sq <= ZERO_SEG_LEN_SQ_EPS {
        (p - a).length()
    } else {
        (p - a).cross(ab).length() / ab_len_sq.sqrt()
    }
}

#[inline]
fn sequential_metric(a: Vec3, b: Vec3, method: VertexFilterMethod) -> f64 {
    match method {
        VertexFilterMethod::Slope3D => (b - a).length(),
        VertexFilterMethod::Horizontal2D => (b.xy() - a.xy()).length(),
        VertexFilterMethod::DeltaX => (b.x - a.x).abs(),
        VertexFilterMethod::DeltaY => (b.y - a.y).abs(),
        VertexFilterMethod::DeltaZ => (b.z - a.z).abs(),
        VertexFilterMethod::FromSegment | VertexFilterMethod::FromLine => 0.0,
    }
}

/// Identify vertex indices in `poly` that fall within `tolerance` under `method`.
///
/// - For open polylines, endpoints (`0` and `n - 1`) are always preserved.
/// - [`VertexFilterMethod::FromLine`] is valid only for open polylines.
/// - Does not reject when the remaining count falls below the Minimum Vertex Guard so UI
///   can preview candidate deletions; [`filter_polyline_vertices`] enforces the guard.
pub fn identify_filtered_vertex_indices(
    poly: &Polyline3D,
    method: VertexFilterMethod,
    tolerance: f64,
) -> Result<Vec<usize>, GeomError> {
    validate_polyline_vertices(poly)?;
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(GeomError::InvalidTolerance(tolerance));
    }
    if method == VertexFilterMethod::FromLine && poly.closed {
        return Err(GeomError::InvalidParameter(
            "FromLine vertex filter is only valid for open polylines".to_string(),
        ));
    }

    let n = poly.vertices.len();
    if (!poly.closed && n <= 2) || (poly.closed && n < 3) {
        return Ok(Vec::new());
    }

    let frame = LocalFrame::from_points(&poly.vertices).ok_or(GeomError::EmptyInput)?;
    let local: Vec<Vec3> = poly.vertices.iter().map(|&v| frame.to_local(v)).collect();
    let mut to_remove = Vec::new();

    match method {
        VertexFilterMethod::Slope3D
        | VertexFilterMethod::Horizontal2D
        | VertexFilterMethod::DeltaX
        | VertexFilterMethod::DeltaY
        | VertexFilterMethod::DeltaZ => {
            let mut prev_kept = 0usize;
            let end = if poly.closed { n } else { n - 1 };
            for i in 1..end {
                if sequential_metric(local[prev_kept], local[i], method) <= tolerance {
                    to_remove.push(i);
                } else {
                    prev_kept = i;
                }
            }
            if poly.closed
                && prev_kept != 0
                && sequential_metric(local[prev_kept], local[0], method) <= tolerance
            {
                to_remove.push(prev_kept);
                to_remove.sort_unstable();
            }
        }
        VertexFilterMethod::FromSegment => {
            if poly.closed {
                for i in 0..n {
                    let prev = local[(i + n - 1) % n];
                    let next = local[(i + 1) % n];
                    if point_to_segment_distance_3d(local[i], prev, next) <= tolerance {
                        to_remove.push(i);
                    }
                }
            } else {
                for i in 1..(n - 1) {
                    if point_to_segment_distance_3d(local[i], local[i - 1], local[i + 1])
                        <= tolerance
                    {
                        to_remove.push(i);
                    }
                }
            }
        }
        VertexFilterMethod::FromLine => {
            let a = local[0];
            let b = local[n - 1];
            for (i, &p) in local.iter().enumerate().take(n - 1).skip(1) {
                if point_to_line_distance_3d(p, a, b) <= tolerance {
                    to_remove.push(i);
                }
            }
        }
    }

    Ok(to_remove)
}

/// Filter vertices of `poly` using `method` and `tolerance`, returning the filtered
/// polyline and the number of removed vertices.
///
/// Enforces the Minimum Vertex Guard (`>= 2` open, `>= 3` closed).
pub fn filter_polyline_vertices(
    poly: &Polyline3D,
    method: VertexFilterMethod,
    tolerance: f64,
) -> Result<(Polyline3D, usize), GeomError> {
    let to_remove = identify_filtered_vertex_indices(poly, method, tolerance)?;
    let removed_count = to_remove.len();
    let filtered = delete_polyline_vertices(poly, &to_remove)?;
    Ok((filtered, removed_count))
}
