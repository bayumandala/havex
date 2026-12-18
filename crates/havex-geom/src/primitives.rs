use crate::aabb::{Aabb2, Aabb3};
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::orient2d_raw;
use serde::{Deserialize, Serialize};

/// Survey point cloud with optional code/layer tag per point.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PointCloud {
    pub points: Vec<Vec3>,
    pub layers: Vec<String>,
}

impl PointCloud {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, point: Vec3, layer: impl Into<String>) {
        self.points.push(point);
        self.layers.push(layer.into());
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn aabb(&self) -> Option<Aabb3> {
        Aabb3::from_points(&self.points)
    }
}

/// 3D polyline / mining string (crest, toe, fault, contour, boundary).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Polyline3D {
    pub vertices: Vec<Vec3>,
    pub closed: bool,
    pub layer: String,
    pub string_id: Option<String>,
}

impl Polyline3D {
    pub fn segment_count(&self) -> usize {
        if self.vertices.len() < 2 {
            return 0;
        }
        if self.closed && self.vertices.len() >= 3 {
            self.vertices.len()
        } else {
            self.vertices.len() - 1
        }
    }
}

/// Classification distinguishing plain CAD `TEXT` from annotative/annotation entities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextKind {
    /// Regular CAD text entity (e.g. plain DXF `TEXT` without annotative flags/conventions).
    #[default]
    Text,
    /// Annotation entity (e.g. DXF `AcadAnnotative`, `MTEXT`, `DIMENSION`, `MLEADER`, `ATTRIB`, or annotation layer/style).
    Annotation,
}

/// 3D text or annotation entity displayed in viewport without participating in surface/TIN generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextAnnotation {
    pub position: Vec3,
    pub text: String,
    pub height: f64,
    pub rotation_deg: f64,
    pub layer: String,
    #[serde(default)]
    pub kind: TextKind,
}

impl TextAnnotation {
    /// Returns `true` if this entry is classified as an annotation rather than plain CAD text.
    #[inline]
    pub fn is_annotation(&self) -> bool {
        self.kind == TextKind::Annotation
    }
}

/// Collection of 3D polylines / mining strings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StringSet {
    pub polylines: Vec<Polyline3D>,
}

impl StringSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total_vertices(&self) -> usize {
        self.polylines.iter().map(|p| p.vertices.len()).sum()
    }
}

/// Closed 2D evaluation/clipping boundary polygon with optional interior holes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoundaryPolygon {
    pub exterior: Vec<Vec2>,
    pub holes: Vec<Vec<Vec2>>,
}

impl BoundaryPolygon {
    /// 2D axis-aligned bounding box of the exterior ring.
    pub fn aabb(&self) -> Option<Aabb2> {
        Aabb2::from_points(&self.exterior)
    }

    /// Net 2D area (`exterior - sum(holes)`) in square meters, computed in a local shifted `f64` frame.
    pub fn area_2d(&self) -> f64 {
        if self.exterior.len() < 3 {
            return 0.0;
        }
        let Some(frame) = ring_local_frame(&self.exterior) else {
            return 0.0;
        };
        let ext_area = signed_ring_area_in_frame(&self.exterior, frame).abs();
        let holes_area: f64 = self
            .holes
            .iter()
            .filter(|h| h.len() >= 3)
            .map(|h| signed_ring_area_in_frame(h, frame).abs())
            .sum();
        (ext_area - holes_area).max(0.0)
    }

    /// Returns `true` iff `pt` lies inside or on the boundary of `exterior` and outside all `holes`.
    /// Evaluated in a local shifted `f64` coordinate frame for UTM precision.
    pub fn contains_point_2d(&self, pt: Vec2) -> bool {
        if !pt.is_finite() || self.exterior.len() < 3 {
            return false;
        }
        let Some(bb) = self.aabb() else {
            return false;
        };
        if !bb.contains_point(pt) {
            return false;
        }
        let Some(frame) = ring_local_frame(&self.exterior) else {
            return false;
        };
        let lp = frame.to_local_2d(pt);

        if !point_in_or_on_ring_local(lp, &self.exterior, frame) {
            return false;
        }
        for hole in &self.holes {
            if hole.len() >= 3 && point_strictly_inside_ring_local(lp, hole, frame) {
                return false;
            }
        }
        true
    }
}

/// Identified 2D boundary polygon feature extracted from a multi-polygon source (e.g. mining blocks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoundaryFeature {
    /// 1-based deterministic feature identifier per source layer.
    pub id: u32,
    /// Block/feature label from `string_id`, or fallback `"<layer>#<id>"`.
    pub label: String,
    /// Original layer name from DXF/CSV/`.dat`.
    pub source_layer: String,
    /// Closed 2D polygon geometry (CCW exterior + CW holes).
    pub polygon: BoundaryPolygon,
    /// 2D bounding box of `polygon`.
    pub aabb: Aabb2,
    /// Net 2D area (`exterior - sum(holes)`) in square meters.
    pub area_2d: f64,
    /// Optional per-vertex elevation (`Z`, world RL meters) matching `polygon.exterior`.
    /// Empty means 2D-only; callers fall back to a constant display elevation.
    #[serde(default)]
    pub exterior_z: Vec<f64>,
    /// Optional per-vertex elevations matching `polygon.holes`.
    #[serde(default)]
    pub holes_z: Vec<Vec<f64>>,
}

impl BoundaryFeature {
    /// Per-vertex elevation for `polygon.exterior[idx]`, falling back to `fallback_z` if absent or non-finite.
    #[inline]
    pub fn exterior_vertex_z(&self, idx: usize, fallback_z: f64) -> f64 {
        self.exterior_z
            .get(idx)
            .copied()
            .filter(|z| z.is_finite())
            .unwrap_or(fallback_z)
    }

    /// Per-vertex elevation for `polygon.holes[hole_idx][idx]`, falling back to `fallback_z` if absent or non-finite.
    #[inline]
    pub fn hole_vertex_z(&self, hole_idx: usize, idx: usize, fallback_z: f64) -> f64 {
        self.holes_z
            .get(hole_idx)
            .and_then(|hz| hz.get(idx))
            .copied()
            .filter(|z| z.is_finite())
            .unwrap_or(fallback_z)
    }

    /// Finite `(min_z, max_z)` across stored per-vertex elevations, or `None` when 2D-only.
    pub fn elevation_range(&self) -> Option<(f64, f64)> {
        let mut min_z = f64::INFINITY;
        let mut max_z = f64::NEG_INFINITY;
        let mut any = false;
        for &z in self
            .exterior_z
            .iter()
            .chain(self.holes_z.iter().flat_map(|hz| hz.iter()))
        {
            if z.is_finite() {
                min_z = min_z.min(z);
                max_z = max_z.max(z);
                any = true;
            }
        }
        any.then_some((min_z, max_z))
    }

    /// 3D bounding box using stored per-vertex elevations when present, otherwise `fallback_z`.
    pub fn aabb_3d(&self, fallback_z: f64) -> Aabb3 {
        let (min_z, max_z) = self.elevation_range().unwrap_or((fallback_z, fallback_z));
        Aabb3::new(
            Vec3::new(self.aabb.min.x, self.aabb.min.y, min_z),
            Vec3::new(self.aabb.max.x, self.aabb.max.y, max_z),
        )
    }
}

fn ring_local_frame(ring: &[Vec2]) -> Option<LocalFrame> {
    let mut count = 0usize;
    let mut sx = 0.0;
    let mut sy = 0.0;
    for &p in ring {
        if p.is_finite() {
            sx += p.x;
            sy += p.y;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let inv = 1.0 / (count as f64);
    Some(LocalFrame::new(Vec3::new(sx * inv, sy * inv, 0.0)))
}

fn signed_ring_area_in_frame(ring: &[Vec2], frame: LocalFrame) -> f64 {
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

fn point_on_ring_edge_local(lp: Vec2, ring: &[Vec2], frame: LocalFrame) -> bool {
    let n = ring.len();
    for i in 0..n {
        let a = frame.to_local_2d(ring[i]);
        let b = frame.to_local_2d(ring[(i + 1) % n]);
        let min_x = a.x.min(b.x) - 1e-12;
        let max_x = a.x.max(b.x) + 1e-12;
        let min_y = a.y.min(b.y) - 1e-12;
        let max_y = a.y.max(b.y) + 1e-12;
        if lp.x < min_x || lp.x > max_x || lp.y < min_y || lp.y > max_y {
            continue;
        }
        if orient2d_raw(a, b, lp) == 0.0 {
            return true;
        }
        let ab = b - a;
        let len_sq = ab.length_sq();
        if len_sq <= 1e-24 {
            if lp.distance_sq(a) <= 1e-20 {
                return true;
            }
        } else {
            let t = ((lp - a).dot(ab) / len_sq).clamp(0.0, 1.0);
            let proj = Vec2::new(a.x + t * ab.x, a.y + t * ab.y);
            if lp.distance_sq(proj) <= 1e-20 {
                return true;
            }
        }
    }
    false
}

fn point_in_ring_raycast_local(lp: Vec2, ring: &[Vec2], frame: LocalFrame) -> bool {
    let n = ring.len();
    let mut inside = false;
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let pi = frame.to_local_2d(ring[i]);
        let pj = frame.to_local_2d(ring[j]);
        if (pi.y > lp.y) != (pj.y > lp.y) {
            let x_int = pi.x + (lp.y - pi.y) * (pj.x - pi.x) / (pj.y - pi.y);
            if lp.x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn point_in_or_on_ring_local(lp: Vec2, ring: &[Vec2], frame: LocalFrame) -> bool {
    point_on_ring_edge_local(lp, ring, frame) || point_in_ring_raycast_local(lp, ring, frame)
}

fn point_strictly_inside_ring_local(lp: Vec2, ring: &[Vec2], frame: LocalFrame) -> bool {
    !point_on_ring_edge_local(lp, ring, frame) && point_in_ring_raycast_local(lp, ring, frame)
}

const OVERLAP_EPS: f64 = 1e-9;

fn collect_local_segments(poly: &BoundaryPolygon, frame: LocalFrame, out: &mut Vec<(Vec2, Vec2)>) {
    let mut push_ring = |ring: &[Vec2]| {
        let n = ring.len();
        if n < 3 {
            return;
        }
        for i in 0..n {
            let p0 = frame.to_local_2d(ring[i]);
            let p1 = frame.to_local_2d(ring[(i + 1) % n]);
            if p0.is_finite() && p1.is_finite() {
                out.push((p0, p1));
            }
        }
    };
    push_ring(&poly.exterior);
    for hole in &poly.holes {
        push_ring(hole);
    }
}

fn scanline_x_crossings(segs: &[(Vec2, Vec2)], y_mid: f64, out: &mut Vec<f64>) {
    out.clear();
    for &(p0, p1) in segs {
        if (p0.y < y_mid) != (p1.y < y_mid) {
            let dy = p1.y - p0.y;
            if dy.abs() > 1e-18 {
                let x = p0.x + (y_mid - p0.y) * (p1.x - p0.x) / dy;
                if x.is_finite() {
                    out.push(x);
                }
            }
        }
    }
    out.sort_by(f64::total_cmp);
}

/// Returns `true` iff two 2D boundary polygons have strictly positive overlapping interior area.
///
/// Adjacent polygons that only share edges or vertices return `false`.
/// Evaluated in a shared `LocalFrame` (`f64`) so large UTM coordinates retain full precision.
pub fn boundary_polygons_overlap_2d(a: &BoundaryPolygon, b: &BoundaryPolygon) -> bool {
    if a.exterior.len() < 3 || b.exterior.len() < 3 {
        return false;
    }
    let (Some(bb_a), Some(bb_b)) = (a.aabb(), b.aabb()) else {
        return false;
    };
    if bb_a.max.x <= bb_b.min.x + OVERLAP_EPS
        || bb_b.max.x <= bb_a.min.x + OVERLAP_EPS
        || bb_a.max.y <= bb_b.min.y + OVERLAP_EPS
        || bb_b.max.y <= bb_a.min.y + OVERLAP_EPS
    {
        return false;
    }
    let Some(frame) = ring_local_frame(&a.exterior) else {
        return false;
    };

    let mut segs_a = Vec::new();
    let mut segs_b = Vec::new();
    collect_local_segments(a, frame, &mut segs_a);
    collect_local_segments(b, frame, &mut segs_b);
    if segs_a.is_empty() || segs_b.is_empty() {
        return false;
    }

    let mut ys = Vec::with_capacity(segs_a.len() + segs_b.len() + 16);
    for &(p0, _) in &segs_a {
        ys.push(p0.y);
    }
    for &(p0, _) in &segs_b {
        ys.push(p0.y);
    }

    // Add y-coordinates of all segment-segment intersections so topology is invariant inside each y-slab.
    for &(a0, a1) in &segs_a {
        let a_min_x = a0.x.min(a1.x);
        let a_max_x = a0.x.max(a1.x);
        let a_min_y = a0.y.min(a1.y);
        let a_max_y = a0.y.max(a1.y);
        let da = a1 - a0;
        for &(b0, b1) in &segs_b {
            if a_max_x < b0.x.min(b1.x) - OVERLAP_EPS
                || b0.x.max(b1.x) < a_min_x - OVERLAP_EPS
                || a_max_y < b0.y.min(b1.y) - OVERLAP_EPS
                || b0.y.max(b1.y) < a_min_y - OVERLAP_EPS
            {
                continue;
            }
            let db = b1 - b0;
            let denom = da.cross(db);
            if denom.abs() <= 1e-18 {
                continue;
            }
            let diff = b0 - a0;
            let t = diff.cross(db) / denom;
            let u = diff.cross(da) / denom;
            if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
                let y_int = a0.y + t.clamp(0.0, 1.0) * da.y;
                if y_int.is_finite() {
                    ys.push(y_int);
                }
            }
        }
    }

    ys.sort_by(f64::total_cmp);
    let mut unique_ys: Vec<f64> = Vec::with_capacity(ys.len());
    for y in ys {
        if unique_ys
            .last()
            .is_none_or(|&prev| (y - prev).abs() > OVERLAP_EPS)
        {
            unique_ys.push(y);
        }
    }

    let mut xs_a = Vec::new();
    let mut xs_b = Vec::new();
    for pair in unique_ys.windows(2) {
        let y0 = pair[0];
        let y1 = pair[1];
        if y1 - y0 <= OVERLAP_EPS {
            continue;
        }
        let y_mid = 0.5 * (y0 + y1);
        scanline_x_crossings(&segs_a, y_mid, &mut xs_a);
        if xs_a.len() < 2 {
            continue;
        }
        scanline_x_crossings(&segs_b, y_mid, &mut xs_b);
        if xs_b.len() < 2 {
            continue;
        }

        let mut ia = 0usize;
        let mut ib = 0usize;
        while ia + 1 < xs_a.len() && ib + 1 < xs_b.len() {
            let a_lo = xs_a[ia];
            let a_hi = xs_a[ia + 1];
            let b_lo = xs_b[ib];
            let b_hi = xs_b[ib + 1];
            if a_hi.min(b_hi) - a_lo.max(b_lo) > OVERLAP_EPS {
                return true;
            }
            if a_hi <= b_hi {
                ia += 2;
            } else {
                ib += 2;
            }
        }
    }
    false
}

/// Raw triangle mesh loaded from external formats (e.g., DXF `3DFACE`) prior to TIN indexing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RawTriangleMesh {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub layers: Vec<String>,
}

impl RawTriangleMesh {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, layer: impl Into<String>) {
        let base = self.vertices.len() as u32;
        self.vertices.push(a);
        self.vertices.push(b);
        self.vertices.push(c);
        self.triangles.push([base, base + 1, base + 2]);
        self.layers.push(layer.into());
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> BoundaryPolygon {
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

    #[test]
    fn overlap_2d_disjoint_and_adjacent_return_false() {
        let a = rect(0.0, 0.0, 10.0, 10.0);
        let disjoint = rect(20.0, 0.0, 30.0, 10.0);
        let adjacent_edge = rect(10.0, 0.0, 20.0, 10.0);
        let touching_corner = rect(10.0, 10.0, 20.0, 20.0);

        assert!(!boundary_polygons_overlap_2d(&a, &disjoint));
        assert!(!boundary_polygons_overlap_2d(&a, &adjacent_edge));
        assert!(!boundary_polygons_overlap_2d(&a, &touching_corner));
    }

    #[test]
    fn overlap_2d_partial_identical_contained_and_utm_return_true() {
        let utm_e = 543_210.5;
        let utm_n = 9_876_540.25;
        let a = rect(utm_e, utm_n, utm_e + 100.0, utm_n + 100.0);
        let partial = rect(utm_e + 50.0, utm_n + 50.0, utm_e + 150.0, utm_n + 150.0);
        let identical = rect(utm_e, utm_n, utm_e + 100.0, utm_n + 100.0);
        let inner = rect(utm_e + 10.0, utm_n + 10.0, utm_e + 20.0, utm_n + 20.0);

        assert!(boundary_polygons_overlap_2d(&a, &partial));
        assert!(boundary_polygons_overlap_2d(&a, &identical));
        assert!(boundary_polygons_overlap_2d(&a, &inner));
        assert!(boundary_polygons_overlap_2d(&inner, &a));
    }

    #[test]
    fn overlap_2d_inside_hole_returns_false() {
        let donut = BoundaryPolygon {
            exterior: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(100.0, 0.0),
                Vec2::new(100.0, 100.0),
                Vec2::new(0.0, 100.0),
            ],
            holes: vec![vec![
                Vec2::new(20.0, 20.0),
                Vec2::new(20.0, 80.0),
                Vec2::new(80.0, 80.0),
                Vec2::new(80.0, 20.0),
            ]],
        };
        let inside_hole = rect(30.0, 30.0, 70.0, 70.0);
        let crosses_ring = rect(70.0, 30.0, 90.0, 70.0);

        assert!(!boundary_polygons_overlap_2d(&donut, &inside_hole));
        assert!(boundary_polygons_overlap_2d(&donut, &crosses_ring));
    }
}
