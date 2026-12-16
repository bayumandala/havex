use crate::math::{LocalFrame, Vec2, Vec3};
use robust::{incircle, orient2d, Coord};

#[inline]
fn to_coord(p: Vec2) -> Coord<f64> {
    Coord { x: p.x, y: p.y }
}

/// Exact Shewchuk `orient2d` on already locally shifted 2D coordinates.
/// Positive if `(a, b, c)` is counter-clockwise (CCW), negative if CW, zero if collinear.
#[inline]
pub fn orient2d_raw(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    orient2d(to_coord(a), to_coord(b), to_coord(c))
}

/// Exact Shewchuk `incircle` on already locally shifted 2D coordinates.
/// When `(a, b, c)` is CCW, positive if `d` lies strictly inside the circumcircle of `(a, b, c)`.
#[inline]
pub fn incircle_raw(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    incircle(to_coord(a), to_coord(b), to_coord(c), to_coord(d))
}

/// Adaptive-precision 2D orientation predicate shifted relative to `origin`.
/// Positive if `(a, b, c)` is strictly CCW, negative if CW, `0.0` if collinear.
#[inline]
pub fn orient2d_local(a: Vec2, b: Vec2, c: Vec2, origin: LocalFrame) -> f64 {
    orient2d_raw(
        origin.to_local_2d(a),
        origin.to_local_2d(b),
        origin.to_local_2d(c),
    )
}

/// Adaptive-precision 2D incircle predicate shifted relative to `origin`.
/// For CCW `(a, b, c)`, positive if `d` lies strictly inside the circumcircle.
#[inline]
pub fn incircle_local(a: Vec2, b: Vec2, c: Vec2, d: Vec2, origin: LocalFrame) -> f64 {
    incircle_raw(
        origin.to_local_2d(a),
        origin.to_local_2d(b),
        origin.to_local_2d(c),
        origin.to_local_2d(d),
    )
}

/// Returns `true` iff `(a, b, c)` is strictly counter-clockwise in XY projection.
#[inline]
pub fn is_ccw_2d(a: Vec2, b: Vec2, c: Vec2, origin: LocalFrame) -> bool {
    orient2d_local(a, b, c, origin) > 0.0
}

/// Robust inclusive 2D point-in-triangle test (interior or boundary) in XY projection.
/// Handles both CCW and CW triangles; returns `false` for degenerate (collinear) triangles.
#[inline]
pub fn point_in_triangle_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2, origin: LocalFrame) -> bool {
    let lp = origin.to_local_2d(p);
    let la = origin.to_local_2d(a);
    let lb = origin.to_local_2d(b);
    let lc = origin.to_local_2d(c);

    let tri = orient2d_raw(la, lb, lc);
    if tri > 0.0 {
        orient2d_raw(la, lb, lp) >= 0.0
            && orient2d_raw(lb, lc, lp) >= 0.0
            && orient2d_raw(lc, la, lp) >= 0.0
    } else if tri < 0.0 {
        orient2d_raw(la, lb, lp) <= 0.0
            && orient2d_raw(lb, lc, lp) <= 0.0
            && orient2d_raw(lc, la, lp) <= 0.0
    } else {
        false
    }
}

/// Returns `true` iff open 2D segments `(a, b)` and `(c, d)` strictly cross at an interior point.
/// Shared endpoints and collinear overlaps return `false`.
#[inline]
pub fn segment_intersects_strict_2d(
    a: Vec2,
    b: Vec2,
    c: Vec2,
    d: Vec2,
    origin: LocalFrame,
) -> bool {
    let la = origin.to_local_2d(a);
    let lb = origin.to_local_2d(b);
    let lc = origin.to_local_2d(c);
    let ld = origin.to_local_2d(d);
    segment_intersects_strict_raw(la, lb, lc, ld)
}

/// Strict open-segment crossing predicate on already locally shifted 2D coordinates.
#[inline]
pub fn segment_intersects_strict_raw(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o1 = orient2d_raw(a, b, c);
    let o2 = orient2d_raw(a, b, d);
    if !((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0)) {
        return false;
    }
    let o3 = orient2d_raw(c, d, a);
    let o4 = orient2d_raw(c, d, b);
    (o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0)
}

/// Interpolate elevation `Z` at 2D point `p` using exact `f64` barycentric coordinates
/// over triangle `(a, b, c)` after shifting XY relative to `origin`.
/// Returns `None` if the triangle is degenerate in XY projection.
#[inline]
pub fn barycentric_z(p: Vec2, a: Vec3, b: Vec3, c: Vec3, origin: LocalFrame) -> Option<f64> {
    let lp = origin.to_local_2d(p);
    let la = origin.to_local_2d(a.xy());
    let lb = origin.to_local_2d(b.xy());
    let lc = origin.to_local_2d(c.xy());

    let v0 = lb - la;
    let v1 = lc - la;
    let v2 = lp - la;

    let denom = v0.x * v1.y - v1.x * v0.y;
    if !denom.is_finite() || denom.abs() <= 1e-24 {
        return None;
    }
    let inv = 1.0 / denom;
    let w_b = (v2.x * v1.y - v1.x * v2.y) * inv;
    let w_c = (v0.x * v2.y - v2.x * v0.y) * inv;

    let z = a.z + w_b * (b.z - a.z) + w_c * (c.z - a.z);
    z.is_finite().then_some(z)
}
