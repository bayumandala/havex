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
