use crate::math::{Vec2, Vec3};
use crate::predicates::orient2d_raw;

/// Fixed stack capacity for convex 2D clipping polygons (zero heap allocation).
pub const STACK_POLY_CAP: usize = 16;

/// Minimum valid 2D polygon area (`1e-10 m^2`) below which sliver polygons are discarded.
pub const SLIVER_AREA_EPS: f64 = 1e-10;

const VERTEX_DEDUP_EPS_SQ: f64 = 1e-24;
const INTERSECT_DENOM_EPS: f64 = 1e-24;
const PLANE_DET_EPS: f64 = 1e-20;

/// Stack-allocated 2D convex polygon in local `f64` coordinates (zero heap allocation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackPoly2D {
    pts: [Vec2; STACK_POLY_CAP],
    len: usize,
}

impl Default for StackPoly2D {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl StackPoly2D {
    /// Create an empty polygon.
    #[inline]
    pub const fn new() -> Self {
        Self {
            pts: [Vec2::ZERO; STACK_POLY_CAP],
            len: 0,
        }
    }

    /// Create a polygon from three 2D vertices.
    #[inline]
    pub fn from_triangle(a: Vec2, b: Vec2, c: Vec2) -> Self {
        let mut poly = Self::new();
        poly.push_checked(a);
        poly.push_checked(b);
        poly.push_checked(c);
        poly
    }

    /// Append a vertex if it is finite and capacity allows. Never panics.
    #[inline]
    pub fn push_checked(&mut self, p: Vec2) -> bool {
        if self.len >= STACK_POLY_CAP || !p.is_finite() {
            return false;
        }
        self.pts[self.len] = p;
        self.len += 1;
        true
    }

    /// View active vertices as a slice.
    #[inline]
    pub fn as_slice(&self) -> &[Vec2] {
        &self.pts[..self.len]
    }

    /// Number of vertices in the polygon.
    #[inline]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if the polygon contains no vertices.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Reset vertex count to zero.
    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

/// Unsigned 2D area of a local-space polygon via fan cross products from `pts[0]`.
#[inline]
pub fn polygon_area_2d_local(poly: &StackPoly2D) -> f64 {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return 0.0;
    }
    let p0 = pts[0];
    let mut sum = 0.0;
    for k in 1..(pts.len() - 1) {
        let e1 = pts[k] - p0;
        let e2 = pts[k + 1] - p0;
        sum += e1.cross(e2);
    }
    0.5 * sum.abs()
}

/// Deduplicate consecutive coincident vertices and discard polygons with `< 3` unique vertices
/// or area `< SLIVER_AREA_EPS` (`1e-10 m^2`).
pub fn clean_convex_poly_local(poly: &StackPoly2D) -> StackPoly2D {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return StackPoly2D::new();
    }

    let mut out = StackPoly2D::new();
    for &p in pts {
        if !p.is_finite() {
            return StackPoly2D::new();
        }
        if out.len > 0 && out.pts[out.len - 1].distance_sq(p) <= VERTEX_DEDUP_EPS_SQ {
            continue;
        }
        if !out.push_checked(p) {
            break;
        }
    }
    while out.len >= 2 && out.pts[0].distance_sq(out.pts[out.len - 1]) <= VERTEX_DEDUP_EPS_SQ {
        out.len -= 1;
    }
    if out.len < 3 || polygon_area_2d_local(&out) < SLIVER_AREA_EPS {
        return StackPoly2D::new();
    }
    out
}

/// Stack-allocated 2D Sutherland-Hodgman convex clipping of `subject` against CCW convex `clip_ccw`
/// in local `f64` space. Automatically performs vertex deduplication and sliver cleanup (`< 1e-10 m^2`).
pub fn clip_convex_by_convex_local(subject: &StackPoly2D, clip_ccw: &StackPoly2D) -> StackPoly2D {
    let clip_pts = clip_ccw.as_slice();
    if subject.len() < 3 || clip_pts.len() < 3 {
        return StackPoly2D::new();
    }

    let mut current = *subject;
    let mut next = StackPoly2D::new();
    let clip_n = clip_pts.len();

    for ci in 0..clip_n {
        if current.len() < 3 {
            return StackPoly2D::new();
        }
        let edge_a = clip_pts[ci];
        let edge_b = clip_pts[(ci + 1) % clip_n];

        next.clear();
        let cur_pts = current.as_slice();
        let mut prev = cur_pts[cur_pts.len() - 1];
        let mut prev_in = orient2d_raw(edge_a, edge_b, prev) >= 0.0;

        for &curr in cur_pts {
            let curr_in = orient2d_raw(edge_a, edge_b, curr) >= 0.0;
            if curr_in {
                if !prev_in {
                    if let Some(inter) = line_segment_intersect_local(prev, curr, edge_a, edge_b) {
                        next.push_checked(inter);
                    }
                }
                next.push_checked(curr);
            } else if prev_in {
                if let Some(inter) = line_segment_intersect_local(prev, curr, edge_a, edge_b) {
                    next.push_checked(inter);
                }
            }
            prev = curr;
            prev_in = curr_in;
        }

        current = next;
    }

    clean_convex_poly_local(&current)
}

#[inline]
fn line_segment_intersect_local(p0: Vec2, p1: Vec2, e0: Vec2, e1: Vec2) -> Option<Vec2> {
    let r = p1 - p0;
    let s = e1 - e0;
    let denom = r.cross(s);
    if !denom.is_finite() || denom.abs() <= INTERSECT_DENOM_EPS {
        return None;
    }
    let t = ((e0 - p0).cross(s) / denom).clamp(0.0, 1.0);
    let inter = Vec2::new(p0.x + t * r.x, p0.y + t * r.y);
    if inter.is_finite() {
        Some(inter)
    } else {
        None
    }
}

/// Linear elevation plane `z(x, y) = a*x + b*y + c` in a local shifted `f64` coordinate frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaneZ {
    pub a: f64,
    pub b: f64,
    pub c: f64,
}

impl PlaneZ {
    /// Construct a plane from three non-degenerate local-space 3D triangle vertices.
    /// Returns `None` if the triangle is degenerate in XY or produces non-finite coefficients.
    #[inline]
    pub fn from_triangle_local(p0: Vec3, p1: Vec3, p2: Vec3) -> Option<Self> {
        let u = p1 - p0;
        let v = p2 - p0;
        let denom = u.x * v.y - u.y * v.x;
        if !denom.is_finite() || denom.abs() <= PLANE_DET_EPS {
            return None;
        }
        let inv = 1.0 / denom;
        let a = (u.z * v.y - v.z * u.y) * inv;
        let b = (u.x * v.z - v.x * u.z) * inv;
        let c = p0.z - a * p0.x - b * p0.y;
        if a.is_finite() && b.is_finite() && c.is_finite() {
            Some(Self { a, b, c })
        } else {
            None
        }
    }

    /// Evaluate `z(p.x, p.y) = a * p.x + b * p.y + c`.
    #[inline]
    pub fn eval(&self, p: Vec2) -> f64 {
        self.a * p.x + self.b * p.y + self.c
    }

    /// Return the difference plane `self - other`.
    #[inline]
    pub fn sub(&self, other: &Self) -> Self {
        Self {
            a: self.a - other.a,
            b: self.b - other.b,
            c: self.c - other.c,
        }
    }
}

/// Analytically split a convex polygon along the exact straight line `field(x, y) = threshold`
/// into `(above_or_eq, below_or_eq)` without `NaN`, applying sliver cleanup to both halves.
pub fn split_convex_by_linear_threshold(
    poly: &StackPoly2D,
    field: PlaneZ,
    threshold: f64,
) -> (StackPoly2D, StackPoly2D) {
    let pts = poly.as_slice();
    if pts.len() < 3 || !threshold.is_finite() {
        return (StackPoly2D::new(), StackPoly2D::new());
    }

    let mut above = StackPoly2D::new();
    let mut below = StackPoly2D::new();

    let mut prev = pts[pts.len() - 1];
    let mut d_prev = field.eval(prev) - threshold;

    for &curr in pts {
        let d_curr = field.eval(curr) - threshold;

        if (d_prev > 0.0 && d_curr < 0.0) || (d_prev < 0.0 && d_curr > 0.0) {
            let denom = d_prev - d_curr;
            if denom.is_finite() && denom != 0.0 {
                let t = (d_prev / denom).clamp(0.0, 1.0);
                let inter = Vec2::new(
                    prev.x + t * (curr.x - prev.x),
                    prev.y + t * (curr.y - prev.y),
                );
                above.push_checked(inter);
                below.push_checked(inter);
            }
        }

        if d_curr >= 0.0 {
            above.push_checked(curr);
        }
        if d_curr <= 0.0 {
            below.push_checked(curr);
        }

        prev = curr;
        d_prev = d_curr;
    }

    (
        clean_convex_poly_local(&above),
        clean_convex_poly_local(&below),
    )
}

/// Exact signed prism volume integral over a convex polygon for a linear height field `dz_field`:
/// fan-triangulates from `pts[0]` and sums `area_k * (dz_0 + dz_1 + dz_2) / 3.0`.
#[inline]
pub fn integrate_linear_prism_volume(poly: &StackPoly2D, dz_field: PlaneZ) -> f64 {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return 0.0;
    }
    let p0 = pts[0];
    let z0 = dz_field.eval(p0);
    let mut vol = 0.0;
    for k in 1..(pts.len() - 1) {
        let p1 = pts[k];
        let p2 = pts[k + 1];
        let area = 0.5 * (p1 - p0).cross(p2 - p0).abs();
        let z1 = dz_field.eval(p1);
        let z2 = dz_field.eval(p2);
        vol += area * (z0 + z1 + z2) / 3.0;
    }
    vol
}

/// Evaluate the minimum and maximum values of a linear `field` over the vertices of `poly`.
#[inline]
pub(crate) fn field_min_max(poly: &StackPoly2D, field: PlaneZ) -> (f64, f64) {
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &p in poly.as_slice() {
        let v = field.eval(p);
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    (min_v, max_v)
}

#[inline]
fn integrate_prism_in_z_slice_small(
    poly: &StackPoly2D,
    z_lo: PlaneZ,
    z_hi: PlaneZ,
    z_min_local: f64,
    z_max_local: f64,
    z_eps: f64,
) -> (f64, f64) {
    let (hi_min, hi_max) = field_min_max(poly, z_hi);
    if hi_max <= z_min_local + z_eps {
        return (0.0, 0.0);
    }
    let (lo_min, _) = field_min_max(poly, z_lo);
    if lo_min >= z_max_local - z_eps {
        return (0.0, 0.0);
    }

    // Fast path: entire prism lies inside [z_min_local, z_max_local].
    if hi_max <= z_max_local && lo_min >= z_min_local {
        let dz = z_hi.sub(&z_lo);
        let (_, max_dz) = field_min_max(poly, dz);
        if max_dz <= z_eps {
            return (0.0, 0.0);
        }
        let vol = integrate_linear_prism_volume(poly, dz).max(0.0);
        let area = if vol > 0.0 {
            polygon_area_2d_local(poly)
        } else {
            0.0
        };
        return (vol, area);
    }

    // Restrict to z_hi >= z_min_local.
    let active1 = if hi_min >= z_min_local {
        *poly
    } else {
        let (above, _) = split_convex_by_linear_threshold(poly, z_hi, z_min_local);
        above
    };
    if active1.is_empty() {
        return (0.0, 0.0);
    }

    // Restrict to z_lo <= z_max_local.
    let (lo1_min, lo1_max) = field_min_max(&active1, z_lo);
    if lo1_min >= z_max_local - z_eps {
        return (0.0, 0.0);
    }
    let active = if lo1_max <= z_max_local {
        active1
    } else {
        let (_, below) = split_convex_by_linear_threshold(&active1, z_lo, z_max_local);
        below
    };
    if active.is_empty() {
        return (0.0, 0.0);
    }

    let plane_zmin = PlaneZ {
        a: 0.0,
        b: 0.0,
        c: z_min_local,
    };
    let plane_zmax = PlaneZ {
        a: 0.0,
        b: 0.0,
        c: z_max_local,
    };

    // Split active into up to 2 pieces for upper = min(z_hi, z_max_local).
    let mut upper_pieces = [(StackPoly2D::new(), z_hi); 2];
    let mut upper_n = 0usize;
    let (ah_min, ah_max) = field_min_max(&active, z_hi);
    if ah_max <= z_max_local {
        upper_pieces[0] = (active, z_hi);
        upper_n = 1;
    } else if ah_min >= z_max_local {
        upper_pieces[0] = (active, plane_zmax);
        upper_n = 1;
    } else {
        let (above, below) = split_convex_by_linear_threshold(&active, z_hi, z_max_local);
        if !above.is_empty() {
            upper_pieces[upper_n] = (above, plane_zmax);
            upper_n += 1;
        }
        if !below.is_empty() {
            upper_pieces[upper_n] = (below, z_hi);
            upper_n += 1;
        }
    }

    // Split each upper piece into up to 2 pieces for lower = max(z_lo, z_min_local) and integrate.
    let mut total_vol = 0.0;
    let mut total_area = 0.0;

    for &(u_poly, u_plane) in &upper_pieces[..upper_n] {
        let (ul_min, ul_max) = field_min_max(&u_poly, z_lo);
        if ul_min >= z_min_local {
            let h_field = u_plane.sub(&z_lo);
            let (_, max_h) = field_min_max(&u_poly, h_field);
            if max_h > z_eps {
                let v = integrate_linear_prism_volume(&u_poly, h_field).max(0.0);
                if v > 0.0 {
                    total_vol += v;
                    total_area += polygon_area_2d_local(&u_poly);
                }
            }
        } else if ul_max <= z_min_local {
            let h_field = u_plane.sub(&plane_zmin);
            let (_, max_h) = field_min_max(&u_poly, h_field);
            if max_h > z_eps {
                let v = integrate_linear_prism_volume(&u_poly, h_field).max(0.0);
                if v > 0.0 {
                    total_vol += v;
                    total_area += polygon_area_2d_local(&u_poly);
                }
            }
        } else {
            let (above, below) = split_convex_by_linear_threshold(&u_poly, z_lo, z_min_local);
            if !above.is_empty() {
                let h_field = u_plane.sub(&z_lo);
                let (_, max_h) = field_min_max(&above, h_field);
                if max_h > z_eps {
                    let v = integrate_linear_prism_volume(&above, h_field).max(0.0);
                    if v > 0.0 {
                        total_vol += v;
                        total_area += polygon_area_2d_local(&above);
                    }
                }
            }
            if !below.is_empty() {
                let h_field = u_plane.sub(&plane_zmin);
                let (_, max_h) = field_min_max(&below, h_field);
                if max_h > z_eps {
                    let v = integrate_linear_prism_volume(&below, h_field).max(0.0);
                    if v > 0.0 {
                        total_vol += v;
                        total_area += polygon_area_2d_local(&below);
                    }
                }
            }
        }
    }

    (total_vol, total_area)
}

/// Exact zero-allocation analytical volume and contributing planimetric area of a vertical prism
/// `[z_lo(x, y), z_hi(x, y)]` (with `z_hi >= z_lo` on `poly`) clipped to horizontal elevation
/// slice `[z_min_local, z_max_local]` in `LocalFrame` Z coordinates.
///
/// Returns `(volume_bcm, contributing_area_m2)`.
#[inline]
pub(crate) fn integrate_prism_in_z_slice(
    poly: &StackPoly2D,
    z_lo: PlaneZ,
    z_hi: PlaneZ,
    z_min_local: f64,
    z_max_local: f64,
    z_eps: f64,
) -> (f64, f64) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return (0.0, 0.0);
    }
    // Reserve 4 vertices of headroom for up to 4 horizontal-plane linear splits.
    if pts.len() <= STACK_POLY_CAP - 4 {
        return integrate_prism_in_z_slice_small(poly, z_lo, z_hi, z_min_local, z_max_local, z_eps);
    }

    let p0 = pts[0];
    let mut vol = 0.0;
    let mut area = 0.0;
    for k in 1..(pts.len() - 1) {
        let tri = StackPoly2D::from_triangle(p0, pts[k], pts[k + 1]);
        if polygon_area_2d_local(&tri) >= SLIVER_AREA_EPS {
            let (v, a) =
                integrate_prism_in_z_slice_small(&tri, z_lo, z_hi, z_min_local, z_max_local, z_eps);
            vol += v;
            area += a;
        }
    }
    (vol, area)
}

/// Exact zero-allocation planimetric area of `poly` where `z_min_local <= plane(x, y) <= z_max_local`.
#[inline]
pub(crate) fn area_plane_in_z_slice(
    poly: &StackPoly2D,
    plane: PlaneZ,
    z_min_local: f64,
    z_max_local: f64,
) -> f64 {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return 0.0;
    }
    if pts.len() > STACK_POLY_CAP - 2 {
        let p0 = pts[0];
        let mut area = 0.0;
        for k in 1..(pts.len() - 1) {
            let tri = StackPoly2D::from_triangle(p0, pts[k], pts[k + 1]);
            if polygon_area_2d_local(&tri) >= SLIVER_AREA_EPS {
                area += area_plane_in_z_slice(&tri, plane, z_min_local, z_max_local);
            }
        }
        return area;
    }

    let (min_z, max_z) = field_min_max(poly, plane);
    if max_z < z_min_local || min_z > z_max_local {
        return 0.0;
    }
    let clipped_lo = if min_z >= z_min_local {
        *poly
    } else {
        split_convex_by_linear_threshold(poly, plane, z_min_local).0
    };
    if clipped_lo.is_empty() {
        return 0.0;
    }
    let (_, max_z2) = field_min_max(&clipped_lo, plane);
    let clipped = if max_z2 <= z_max_local {
        clipped_lo
    } else {
        split_convex_by_linear_threshold(&clipped_lo, plane, z_max_local).1
    };
    polygon_area_2d_local(&clipped)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn stack_poly_capacity_and_sliver_cleanup() {
        let mut p = StackPoly2D::new();
        for i in 0..20 {
            let ok = p.push_checked(Vec2::new(i as f64, 0.0));
            assert_eq!(ok, i < STACK_POLY_CAP);
        }
        assert_eq!(p.len(), STACK_POLY_CAP);
        assert!(!p.push_checked(Vec2::new(f64::NAN, 0.0)));

        // Sliver below 1e-10 m^2 is discarded.
        let sliver = StackPoly2D::from_triangle(
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.5, 1e-11),
        );
        assert!(clean_convex_poly_local(&sliver).is_empty());
    }

    #[test]
    fn clip_and_split_linear_threshold_exact() {
        let mut sq = StackPoly2D::new();
        sq.push_checked(Vec2::new(0.0, 0.0));
        sq.push_checked(Vec2::new(10.0, 0.0));
        sq.push_checked(Vec2::new(10.0, 10.0));
        sq.push_checked(Vec2::new(0.0, 10.0));

        // Field f(x, y) = 2x - 10, zero at x = 5.
        let field = PlaneZ {
            a: 2.0,
            b: 0.0,
            c: -10.0,
        };
        let (above, below) = split_convex_by_linear_threshold(&sq, field, 0.0);
        assert!((polygon_area_2d_local(&above) - 50.0).abs() < 1e-12);
        assert!((polygon_area_2d_local(&below) - 50.0).abs() < 1e-12);

        let cut_v = integrate_linear_prism_volume(&above, field);
        let fill_v = -integrate_linear_prism_volume(&below, field);
        assert!((cut_v - 250.0).abs() < 1e-12);
        assert!((fill_v - 250.0).abs() < 1e-12);
    }
}
