use serde::{Deserialize, Serialize};
use std::ops::{Add, Sub};

/// 2D point/vector in `f64` (X = Easting, Y = Northing).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    #[inline]
    pub fn scale(self, s: f64) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
        }
    }

    #[inline]
    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    /// 2D signed cross product (z-component of 3D cross product).
    #[inline]
    pub fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }

    #[inline]
    pub fn length_sq(self) -> f64 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f64 {
        self.length_sq().sqrt()
    }

    #[inline]
    pub fn distance_sq(self, other: Self) -> f64 {
        (self - other).length_sq()
    }

    #[inline]
    pub fn distance(self, other: Self) -> f64 {
        self.distance_sq(other).sqrt()
    }
}

impl Add for Vec2 {
    type Output = Self;

    #[inline]
    fn add(self, other: Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
        }
    }
}

impl Sub for Vec2 {
    type Output = Self;

    #[inline]
    fn sub(self, other: Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
        }
    }
}

/// 3D point/vector in `f64` (X = Easting, Y = Northing, Z = Elevation/RL).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    #[inline]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub const fn xy(self) -> Vec2 {
        Vec2 {
            x: self.x,
            y: self.y,
        }
    }

    #[inline]
    pub const fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    #[inline]
    pub const fn from_array(v: [f64; 3]) -> Self {
        Self {
            x: v[0],
            y: v[1],
            z: v[2],
        }
    }

    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    #[inline]
    pub fn scale(self, s: f64) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
            z: self.z * s,
        }
    }

    #[inline]
    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    #[inline]
    pub fn cross(self, other: Self) -> Self {
        Self {
            x: self.y * other.z - self.z * other.y,
            y: self.z * other.x - self.x * other.z,
            z: self.x * other.y - self.y * other.x,
        }
    }

    #[inline]
    pub fn length_sq(self) -> f64 {
        self.x * self.x + self.y * self.y + self.z * self.z
    }

    #[inline]
    pub fn length(self) -> f64 {
        self.length_sq().sqrt()
    }

    #[inline]
    pub fn distance_2d(self, other: Self) -> f64 {
        self.xy().distance(other.xy())
    }

    #[inline]
    pub fn distance_3d(self, other: Self) -> f64 {
        (self - other).length()
    }
}

impl Add for Vec3 {
    type Output = Self;

    #[inline]
    fn add(self, other: Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
            z: self.z + other.z,
        }
    }
}

impl Sub for Vec3 {
    type Output = Self;

    #[inline]
    fn sub(self, other: Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
            z: self.z - other.z,
        }
    }
}

/// Local coordinate frame for shifting large UTM coordinates near the origin
/// before local geometric computations to prevent catastrophic cancellation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LocalFrame {
    pub origin: Vec3,
}

impl LocalFrame {
    #[inline]
    pub const fn new(origin: Vec3) -> Self {
        Self { origin }
    }

    /// Compute centroid origin from a slice of finite 3D points.
    pub fn from_points(points: &[Vec3]) -> Option<Self> {
        let mut count = 0usize;
        let mut sum_x = 0.0;
        let mut sum_y = 0.0;
        let mut sum_z = 0.0;
        for &p in points {
            if p.is_finite() {
                sum_x += p.x;
                sum_y += p.y;
                sum_z += p.z;
                count += 1;
            }
        }
        if count == 0 {
            return None;
        }
        let inv = 1.0 / (count as f64);
        Some(Self {
            origin: Vec3::new(sum_x * inv, sum_y * inv, sum_z * inv),
        })
    }

    #[inline]
    pub fn to_local(self, world: Vec3) -> Vec3 {
        world - self.origin
    }

    #[inline]
    pub fn to_world(self, local: Vec3) -> Vec3 {
        local + self.origin
    }

    #[inline]
    pub fn to_local_2d(self, world: Vec2) -> Vec2 {
        world - self.origin.xy()
    }

    #[inline]
    pub fn to_world_2d(self, local: Vec2) -> Vec2 {
        local + self.origin.xy()
    }
}

/// Unsigned 2D triangle area in XY projection, shifted locally around `a` for UTM precision.
#[inline]
pub fn triangle_area_2d_local(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    let ab = b.xy() - a.xy();
    let ac = c.xy() - a.xy();
    0.5 * ab.cross(ac).abs()
}

/// Unsigned 3D triangle area, shifted locally around `a` for UTM precision.
#[inline]
pub fn triangle_area_3d_local(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    let ab = b - a;
    let ac = c - a;
    0.5 * ab.cross(ac).length()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_area_utm_invariance() {
        let a = Vec3::new(0.0, 0.0, 10.0);
        let b = Vec3::new(10.0, 0.0, 10.0);
        let c = Vec3::new(0.0, 5.0, 10.0);
        let base_area = triangle_area_2d_local(a, b, c);
        assert!((base_area - 25.0).abs() < 1e-12);

        let shift = Vec3::new(500_000.0, 9_800_000.0, 150.0);
        let utm_area = triangle_area_2d_local(a + shift, b + shift, c + shift);
        assert!((utm_area - base_area).abs() < 1e-12);

        let utm_area_3d = triangle_area_3d_local(a + shift, b + shift, c + shift);
        assert!((utm_area_3d - 25.0).abs() < 1e-12);
    }

    #[test]
    fn local_frame_roundtrip_utm() {
        let pts = [
            Vec3::new(500_100.25, 9_800_200.5, 42.125),
            Vec3::new(500_200.75, 9_800_300.5, 52.875),
        ];
        let frame = LocalFrame::from_points(&pts);
        assert!(frame.is_some());
        if let Some(f) = frame {
            for p in pts {
                let back = f.to_world(f.to_local(p));
                assert!(back.distance_3d(p) < 1e-9);
            }
        }
    }
}
