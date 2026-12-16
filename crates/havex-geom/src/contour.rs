use crate::error::GeomError;
use crate::math::{LocalFrame, Vec3};
use crate::tin::{canonical_edge, TinMesh};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum number of contour elevation levels allowed in a single extraction
/// to prevent accidental OOM from pathological tiny intervals.
const MAX_CONTOUR_LEVELS: usize = 1_000_000;

/// Tolerance for comparing a contour level against an exact multiple of `major_interval`.
const MAJOR_LEVEL_REL_EPS: f64 = 1e-9;

/// Tolerance for snapping effective elevation bounds to exact multiples of `interval`.
const LEVEL_BOUND_EPS: f64 = 1e-12;

/// Minimum local 2D segment length squared to reject degenerate zero-length contour segments.
const MIN_SEG_LEN_SQ: f64 = 1e-24;

/// Configuration for extracting elevation contours (isolines) from a [`TinMesh`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourOptions {
    /// Contour vertical interval in meters (must be finite and `> 0.0`).
    pub interval: f64,
    /// Optional major (index) contour interval in meters (must be finite and `> 0.0` if set).
    pub major_interval: Option<f64>,
    /// Optional lower elevation bound in meters (inclusive).
    pub z_min: Option<f64>,
    /// Optional upper elevation bound in meters (inclusive).
    pub z_max: Option<f64>,
}

impl ContourOptions {
    /// Create contour options with a uniform vertical interval and no elevation bounds.
    pub const fn new(interval: f64) -> Self {
        Self {
            interval,
            major_interval: None,
            z_min: None,
            z_max: None,
        }
    }
}

/// Single stitched contour isoline in full `f64` UTM coordinates.
///
/// When `is_closed == true`, `points` stores the unique ring vertices without repeating
/// the opening vertex at the end (matching [`crate::Polyline3D`] and DXF `LWPOLYLINE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContourPolyline {
    pub elevation: f64,
    pub is_major: bool,
    pub is_closed: bool,
    pub points: Vec<Vec3>,
}

impl ContourPolyline {
    /// Number of line segments in this contour polyline.
    #[inline]
    pub fn segment_count(&self) -> usize {
        if self.points.len() < 2 {
            return 0;
        }
        if self.is_closed && self.points.len() >= 3 {
            self.points.len()
        } else {
            self.points.len() - 1
        }
    }

    /// Total 2D horizontal length in meters, computed in a local shifted `f64` frame.
    pub fn length_2d(&self) -> f64 {
        let n = self.points.len();
        if n < 2 {
            return 0.0;
        }
        let frame = LocalFrame::new(self.points[0]);
        let mut sum = 0.0;
        let mut comp = 0.0;
        let segs = self.segment_count();
        for i in 0..segs {
            let a = frame.to_local(self.points[i]).xy();
            let b = frame.to_local(self.points[(i + 1) % n]).xy();
            let len = a.distance(b);
            let t = sum + len;
            if sum.abs() >= len.abs() {
                comp += (sum - t) + len;
            } else {
                comp += (len - t) + sum;
            }
            sum = t;
        }
        sum + comp
    }
}

/// Deterministic output of [`extract_contours`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContourResult {
    /// Sorted ascending elevation levels that produced at least one contour polyline.
    pub levels: Vec<f64>,
    /// Stitched contour polylines, deterministically ordered by ascending elevation and geometry.
    pub polylines: Vec<ContourPolyline>,
}

impl ContourResult {
    /// Total 2D horizontal length across all extracted contour polylines (meters).
    pub fn total_length_2d(&self) -> f64 {
        let mut sum = 0.0;
        let mut comp = 0.0;
        for poly in &self.polylines {
            let len = poly.length_2d();
            let t = sum + len;
            if sum.abs() >= len.abs() {
                comp += (sum - t) + len;
            } else {
                comp += (len - t) + sum;
            }
            sum = t;
        }
        sum + comp
    }

    /// Number of major (index) contour polylines.
    pub fn major_count(&self) -> usize {
        self.polylines.iter().filter(|p| p.is_major).count()
    }

    /// Number of minor contour polylines.
    pub fn minor_count(&self) -> usize {
        self.polylines.iter().filter(|p| !p.is_major).count()
    }

    /// Number of closed contour loops.
    pub fn closed_count(&self) -> usize {
        self.polylines.iter().filter(|p| p.is_closed).count()
    }
}

/// Topological key for a contour endpoint on a [`TinMesh`].
///
/// Using canonical mesh vertex/edge keys guarantees exact bit-for-bit endpoint matching
/// across adjacent triangles without floating-point distance heuristics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ContourNodeKey {
    Vertex(u32),
    Edge(u32, u32),
}

/// Extract vector contour polylines (isolines) directly from a [`TinMesh`] using
/// `f64` Marching Triangles in a local shifted frame (`LocalFrame`) with deterministic
/// topological polyline stitching.
///
/// - Uses the strict half-open classification (`z < z_k` vs `z >= z_k`) so vertices lying
///   exactly on `z_k` never create duplicate shared-edge segments, zero-length segments,
///   or flat horizontal triangle artifacts.
/// - Parallelized across elevation levels via `rayon` while preserving exact bit-for-bit
///   deterministic ordering across runs.
pub fn extract_contours(
    tin: &TinMesh,
    options: &ContourOptions,
) -> Result<ContourResult, GeomError> {
    if !options.interval.is_finite() || options.interval <= 0.0 {
        return Err(GeomError::InvalidContourInterval(options.interval));
    }
    if let Some(major) = options.major_interval {
        if !major.is_finite() || major <= 0.0 {
            return Err(GeomError::InvalidMajorContourInterval(major));
        }
    }
    if let Some(zmin) = options.z_min {
        if !zmin.is_finite() {
            return Err(GeomError::InvalidContourRange {
                z_min: zmin,
                z_max: options.z_max.unwrap_or(f64::INFINITY),
            });
        }
    }
    if let Some(zmax) = options.z_max {
        if !zmax.is_finite() {
            return Err(GeomError::InvalidContourRange {
                z_min: options.z_min.unwrap_or(f64::NEG_INFINITY),
                z_max: zmax,
            });
        }
    }
    if let (Some(zmin), Some(zmax)) = (options.z_min, options.z_max) {
        if zmin > zmax {
            return Err(GeomError::InvalidContourRange {
                z_min: zmin,
                z_max: zmax,
            });
        }
    }

    if tin.triangles.is_empty() || tin.vertices.is_empty() {
        return Ok(ContourResult::default());
    }

    let eff_min = options
        .z_min
        .map_or(tin.aabb.min.z, |z| z.max(tin.aabb.min.z));
    let eff_max = options
        .z_max
        .map_or(tin.aabb.max.z, |z| z.min(tin.aabb.max.z));

    if !eff_min.is_finite() || !eff_max.is_finite() || eff_min > eff_max {
        return Ok(ContourResult::default());
    }

    let inv_interval = 1.0 / options.interval;
    let raw_start = eff_min * inv_interval;
    let raw_end = eff_max * inv_interval;

    let k_start_f = if (raw_start - raw_start.round()).abs() <= LEVEL_BOUND_EPS {
        raw_start.round()
    } else {
        raw_start.ceil()
    };
    let k_end_f = if (raw_end - raw_end.round()).abs() <= LEVEL_BOUND_EPS {
        raw_end.round()
    } else {
        raw_end.floor()
    };

    if k_start_f > k_end_f {
        return Ok(ContourResult::default());
    }

    let level_span = k_end_f - k_start_f + 1.0;
    if !level_span.is_finite() || level_span > MAX_CONTOUR_LEVELS as f64 {
        return Err(GeomError::InvalidContourInterval(options.interval));
    }

    let k_start = k_start_f as i64;
    let k_end = k_end_f as i64;
    let candidate_levels: Vec<f64> = (k_start..=k_end)
        .map(|k| {
            let z = (k as f64) * options.interval;
            if z == 0.0 {
                0.0
            } else {
                z
            }
        })
        .collect();

    if candidate_levels.is_empty() {
        return Ok(ContourResult::default());
    }

    // Single LocalFrame centered on the TIN AABB prevents UTM catastrophic cancellation.
    let frame = LocalFrame::new(tin.aabb.center());

    let per_level: Vec<(f64, Vec<ContourPolyline>)> = if candidate_levels.len() <= 2 {
        candidate_levels
            .iter()
            .map(|&z_k| {
                let is_major = is_major_level(z_k, options.major_interval);
                let polys = extract_level_contours(tin, frame, z_k, is_major);
                (z_k, polys)
            })
            .collect()
    } else {
        candidate_levels
            .par_iter()
            .map(|&z_k| {
                let is_major = is_major_level(z_k, options.major_interval);
                let polys = extract_level_contours(tin, frame, z_k, is_major);
                (z_k, polys)
            })
            .collect()
    };

    let mut levels = Vec::new();
    let mut polylines = Vec::new();
    for (z_k, mut level_polys) in per_level {
        if !level_polys.is_empty() {
            levels.push(z_k);
            polylines.append(&mut level_polys);
        }
    }

    Ok(ContourResult { levels, polylines })
}

#[inline]
fn is_major_level(z_k: f64, major_interval: Option<f64>) -> bool {
    let Some(major) = major_interval else {
        return false;
    };
    let ratio = z_k / major;
    (ratio - ratio.round()).abs() <= MAJOR_LEVEL_REL_EPS
}

/// Extract and stitch all contour polylines for a single elevation level `z_k`.
fn extract_level_contours(
    tin: &TinMesh,
    frame: LocalFrame,
    z_k: f64,
    is_major: bool,
) -> Vec<ContourPolyline> {
    let z_local = z_k - frame.origin.z;

    let mut node_positions: BTreeMap<ContourNodeKey, Vec3> = BTreeMap::new();
    let mut segment_set: BTreeSet<(ContourNodeKey, ContourNodeKey)> = BTreeSet::new();

    for &[i0, i1, i2] in &tin.triangles {
        let (Some(v0), Some(v1), Some(v2)) = (
            tin.vertex_vec3(i0),
            tin.vertex_vec3(i1),
            tin.vertex_vec3(i2),
        ) else {
            continue;
        };

        let z0 = v0.z;
        let z1 = v1.z;
        let z2 = v2.z;

        // Fast AABB-Z reject.
        let tri_min_z = z0.min(z1).min(z2);
        let tri_max_z = z0.max(z1).max(z2);
        if z_k < tri_min_z || z_k > tri_max_z {
            continue;
        }

        // Strict half-open classification: `< z_k` vs `>= z_k`.
        // Flat triangles at exact `z_k` have all three `>= z_k` -> 0 segments.
        let a0 = z0 >= z_k;
        let a1 = z1 >= z_k;
        let a2 = z2 >= z_k;
        if a0 == a1 && a1 == a2 {
            continue;
        }

        let verts = [(i0, v0, a0), (i1, v1, a1), (i2, v2, a2)];

        // Find the lone vertex on the opposite side of `z_k`.
        let (lone, other_a, other_b) = if a0 != a1 && a0 != a2 {
            (verts[0], verts[1], verts[2])
        } else if a1 != a0 && a1 != a2 {
            (verts[1], verts[2], verts[0])
        } else {
            (verts[2], verts[0], verts[1])
        };

        let (key_a, pt_a) =
            edge_crossing(lone.0, lone.1, other_a.0, other_a.1, frame, z_k, z_local);
        let (key_b, pt_b) =
            edge_crossing(lone.0, lone.1, other_b.0, other_b.1, frame, z_k, z_local);

        if key_a == key_b {
            continue;
        }

        let local_a = frame.to_local(pt_a).xy();
        let local_b = frame.to_local(pt_b).xy();
        if local_a.distance_sq(local_b) <= MIN_SEG_LEN_SQ {
            continue;
        }

        node_positions.entry(key_a).or_insert(pt_a);
        node_positions.entry(key_b).or_insert(pt_b);

        let canonical_seg = if key_a < key_b {
            (key_a, key_b)
        } else {
            (key_b, key_a)
        };
        segment_set.insert(canonical_seg);
    }

    if segment_set.is_empty() {
        return Vec::new();
    }

    let segments: Vec<(ContourNodeKey, ContourNodeKey)> = segment_set.into_iter().collect();
    stitch_segments(&segments, &node_positions, frame, z_k, is_major)
}

/// Compute the exact contour crossing point and canonical topological key on edge `(idx_a, idx_b)`.
/// Always evaluates in canonical index order `(min, max)` in `LocalFrame` so adjacent triangles
/// produce bit-identical coordinates.
#[inline]
fn edge_crossing(
    idx_a: u32,
    va: Vec3,
    idx_b: u32,
    vb: Vec3,
    frame: LocalFrame,
    z_k: f64,
    z_local: f64,
) -> (ContourNodeKey, Vec3) {
    if va.z == z_k {
        return (ContourNodeKey::Vertex(idx_a), Vec3::new(va.x, va.y, z_k));
    }
    if vb.z == z_k {
        return (ContourNodeKey::Vertex(idx_b), Vec3::new(vb.x, vb.y, z_k));
    }

    let [u, v] = canonical_edge(idx_a, idx_b);
    let (vu, vv) = if u == idx_a { (va, vb) } else { (vb, va) };
    let lu = frame.to_local(vu);
    let lv = frame.to_local(vv);

    let dz = lv.z - lu.z;
    let t = if dz.abs() > 0.0 {
        ((z_local - lu.z) / dz).clamp(0.0, 1.0)
    } else {
        0.5
    };

    let lx = lu.x + t * (lv.x - lu.x);
    let ly = lu.y + t * (lv.y - lu.y);
    let world = Vec3::new(frame.origin.x + lx, frame.origin.y + ly, z_k);
    (ContourNodeKey::Edge(u, v), world)
}

/// Stitch sorted deduplicated undirected segments into canonically oriented open/closed polylines.
fn stitch_segments(
    segments: &[(ContourNodeKey, ContourNodeKey)],
    positions: &BTreeMap<ContourNodeKey, Vec3>,
    frame: LocalFrame,
    z_k: f64,
    is_major: bool,
) -> Vec<ContourPolyline> {
    let mut adj: BTreeMap<ContourNodeKey, Vec<usize>> = BTreeMap::new();
    for (seg_idx, &(a, b)) in segments.iter().enumerate() {
        adj.entry(a).or_default().push(seg_idx);
        adj.entry(b).or_default().push(seg_idx);
    }

    let mut used = vec![false; segments.len()];
    let mut polylines: Vec<ContourPolyline> = Vec::new();

    // Pass 1: Trace open chains starting from non-degree-2 nodes (endpoints and saddle junctions).
    let non_loop_starts: Vec<ContourNodeKey> = adj
        .iter()
        .filter(|(_, inc)| inc.len() != 2)
        .map(|(&k, _)| k)
        .collect();

    for start_key in non_loop_starts {
        loop {
            let next_seg = adj
                .get(&start_key)
                .and_then(|inc| inc.iter().copied().find(|&si| !used[si]));
            let Some(first_seg) = next_seg else {
                break;
            };
            if let Some(poly) = trace_chain(
                start_key, first_seg, segments, &adj, positions, &mut used, frame, z_k, is_major,
            ) {
                polylines.push(poly);
            }
        }
    }

    // Pass 2: Trace remaining pure degree-2 closed loops.
    for seg_idx in 0..segments.len() {
        if used[seg_idx] {
            continue;
        }
        let start_key = segments[seg_idx].0;
        if let Some(poly) = trace_chain(
            start_key, seg_idx, segments, &adj, positions, &mut used, frame, z_k, is_major,
        ) {
            polylines.push(poly);
        }
    }

    // Deterministic ordering of polylines within the same elevation level.
    polylines.sort_by(|a, b| {
        let a_first = a.points.first().copied().unwrap_or(Vec3::ZERO);
        let b_first = b.points.first().copied().unwrap_or(Vec3::ZERO);
        a.is_closed
            .cmp(&b.is_closed)
            .then_with(|| a_first.x.total_cmp(&b_first.x))
            .then_with(|| a_first.y.total_cmp(&b_first.y))
            .then_with(|| a.points.len().cmp(&b.points.len()))
    });

    polylines
}

#[allow(clippy::too_many_arguments)]
fn trace_chain(
    start_key: ContourNodeKey,
    first_seg: usize,
    segments: &[(ContourNodeKey, ContourNodeKey)],
    adj: &BTreeMap<ContourNodeKey, Vec<usize>>,
    positions: &BTreeMap<ContourNodeKey, Vec3>,
    used: &mut [bool],
    frame: LocalFrame,
    z_k: f64,
    is_major: bool,
) -> Option<ContourPolyline> {
    let mut keys: Vec<ContourNodeKey> = vec![start_key];
    let mut curr_seg = first_seg;
    let mut curr_key = start_key;

    loop {
        used[curr_seg] = true;
        let (a, b) = segments[curr_seg];
        let next_key = if a == curr_key { b } else { a };
        keys.push(next_key);
        curr_key = next_key;

        if curr_key == start_key {
            break;
        }

        let next_seg = adj
            .get(&curr_key)
            .and_then(|inc| inc.iter().copied().find(|&si| !used[si]));
        match next_seg {
            Some(si) => curr_seg = si,
            None => break,
        }
    }

    let is_closed = keys.len() >= 4 && keys.first() == keys.last();
    if is_closed {
        // Drop duplicate closing key so closed polylines store unique ring vertices.
        keys.pop();
    }

    let mut points: Vec<Vec3> = Vec::with_capacity(keys.len());
    for k in keys {
        if let Some(&pt) = positions.get(&k) {
            points.push(pt);
        }
    }
    if points.len() < 2 || (is_closed && points.len() < 3) {
        return None;
    }

    canonicalize_polyline_orientation(&mut points, is_closed, frame);

    Some(ContourPolyline {
        elevation: z_k,
        is_major,
        is_closed,
        points,
    })
}

fn canonicalize_polyline_orientation(points: &mut [Vec3], is_closed: bool, frame: LocalFrame) {
    if is_closed {
        let n = points.len();
        if n < 3 {
            return;
        }
        // Orient CCW in XY projection if non-zero area.
        let mut signed_area2 = 0.0;
        for i in 0..n {
            let a = frame.to_local(points[i]).xy();
            let b = frame.to_local(points[(i + 1) % n]).xy();
            signed_area2 += a.cross(b);
        }
        if signed_area2 < 0.0 {
            points.reverse();
        }
        // Rotate so lexicographically smallest (x, y) vertex is first.
        let mut min_idx = 0usize;
        for i in 1..n {
            let ord = points[i]
                .x
                .total_cmp(&points[min_idx].x)
                .then_with(|| points[i].y.total_cmp(&points[min_idx].y));
            if ord.is_lt() {
                min_idx = i;
            }
        }
        points.rotate_left(min_idx);
    } else if points.len() >= 2 {
        let first = points[0];
        let last = points[points.len() - 1];
        let ord = last
            .x
            .total_cmp(&first.x)
            .then_with(|| last.y.total_cmp(&first.y));
        if ord.is_lt() {
            points.reverse();
        }
    }
}
