//! Core `f64` spatial geometry primitives and utilities for Havex.

pub mod aabb;
pub mod error;
pub mod math;
pub mod primitives;

pub use aabb::{Aabb2, Aabb3};
pub use error::GeomError;
pub use math::{triangle_area_2d_local, triangle_area_3d_local, LocalFrame, Vec2, Vec3};
pub use primitives::{BoundaryPolygon, PointCloud, Polyline3D, RawTriangleMesh, StringSet};
