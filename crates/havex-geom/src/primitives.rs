use crate::aabb::Aabb3;
use crate::math::{Vec2, Vec3};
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
