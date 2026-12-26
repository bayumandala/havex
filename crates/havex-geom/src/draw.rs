//! Parametric `f64` CAD drawing builders for Ribbon `Home › Draw`.
//!
//! All spatial constructions execute inside a [`LocalFrame`] to preserve full `f64` precision
//! on large UTM coordinates (`E ~ 500_000 m`, `N ~ 9_800_000 m`).

use crate::error::GeomError;
use crate::math::{LocalFrame, Vec3};
use crate::primitives::Polyline3D;
use std::f64::consts::TAU;

/// Minimum non-degenerate XY radius / edge length (meters).
pub const DRAW_MIN_EXTENT_M: f64 = 1e-9;

/// Default chord tolerance for circle & arc tessellation (meters).
pub const DRAW_DEFAULT_CHORD_TOL_M: f64 = 0.05;

/// Minimum tessellation segments for a full circle.
pub const DRAW_MIN_CIRCLE_SEGMENTS: usize = 12;

/// Maximum tessellation segments for a full circle or arc.
pub const DRAW_MAX_CIRCLE_SEGMENTS: usize = 2048;

/// Maximum sides allowed for a regular polygon.
pub const DRAW_MAX_REGULAR_SIDES: usize = 128;

/// Maximum subdivisions per segment for Catmull-Rom spline curves.
pub const DRAW_MAX_SPLINE_SUBDIVISIONS: usize = 64;

fn validate_point(p: Vec3) -> Result<(), GeomError> {
    if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(p.x, p.y, p.z));
    }
    Ok(())
}

fn validate_chord_tol(chord_tol: f64) -> Result<(), GeomError> {
    if !chord_tol.is_finite() || chord_tol <= 0.0 {
        return Err(GeomError::InvalidTolerance(chord_tol));
    }
    Ok(())
}

/// Compute adaptive segment count for a circle of `radius` with max chord error `chord_tol`.
pub fn circle_segment_count(radius: f64, chord_tol: f64) -> Result<usize, GeomError> {
    validate_chord_tol(chord_tol)?;
    if !radius.is_finite() || radius < DRAW_MIN_EXTENT_M {
        return Err(GeomError::InvalidParameter(
            "radius must be finite and > 0".to_string(),
        ));
    }
    if chord_tol >= radius {
        return Ok(DRAW_MIN_CIRCLE_SEGMENTS);
    }
    let cos_half = (1.0 - chord_tol / radius).clamp(-1.0, 1.0);
    let max_step = 2.0 * cos_half.acos();
    if !max_step.is_finite() || max_step <= 1e-12 {
        return Ok(DRAW_MAX_CIRCLE_SEGMENTS);
    }
    let raw = (TAU / max_step).ceil() as usize;
    Ok(raw.clamp(DRAW_MIN_CIRCLE_SEGMENTS, DRAW_MAX_CIRCLE_SEGMENTS))
}

/// Build an axis-aligned XY rectangle from two opposite corners `p1` and `p2`.
pub fn build_rectangle_2pt(p1: Vec3, p2: Vec3) -> Result<Polyline3D, GeomError> {
    validate_point(p1)?;
    validate_point(p2)?;
    let frame = LocalFrame::new(p1);
    let l2 = frame.to_local(p2);
    if l2.x.abs() < DRAW_MIN_EXTENT_M || l2.y.abs() < DRAW_MIN_EXTENT_M {
        return Err(GeomError::InvalidParameter(
            "rectangle corners must differ in both X and Y".to_string(),
        ));
    }
    let z_mid = 0.5 * l2.z;
    let vertices = vec![
        p1,
        frame.to_world(Vec3::new(l2.x, 0.0, z_mid)),
        p2,
        frame.to_world(Vec3::new(0.0, l2.y, z_mid)),
    ];
    Ok(Polyline3D {
        vertices,
        closed: true,
        layer: String::new(),
        string_id: None,
    })
}

/// Build a 3-point parallelogram (`p1 -> p2` base edge, `p2 -> p3` second edge).
///
/// When `orthogonal` is `true`, `p3` is projected onto the perpendicular of `p1 -> p2`
/// to produce a rotated rectangle.
pub fn build_parallelogram_3pt(
    p1: Vec3,
    p2: Vec3,
    p3: Vec3,
    orthogonal: bool,
) -> Result<Polyline3D, GeomError> {
    validate_point(p1)?;
    validate_point(p2)?;
    validate_point(p3)?;
    let frame = LocalFrame::new(p1);
    let l2 = frame.to_local(p2);
    let l3 = frame.to_local(p3);
    let base_len = l2.x.hypot(l2.y);
    if base_len < DRAW_MIN_EXTENT_M {
        return Err(GeomError::InvalidParameter(
            "base points P1 and P2 must not coincide".to_string(),
        ));
    }
    let raw_v = Vec3::new(l3.x - l2.x, l3.y - l2.y, l3.z - l2.z);
    let v = if orthogonal {
        let nx = -l2.y / base_len;
        let ny = l2.x / base_len;
        let proj = raw_v.x * nx + raw_v.y * ny;
        Vec3::new(nx * proj, ny * proj, raw_v.z)
    } else {
        raw_v
    };
    let area2 = (l2.x * v.y - l2.y * v.x).abs();
    if area2 < 1e-12 {
        return Err(GeomError::CollinearPoints);
    }
    let c3 = Vec3::new(l2.x + v.x, l2.y + v.y, l2.z + v.z);
    let c4 = Vec3::new(v.x, v.y, v.z);
    Ok(Polyline3D {
        vertices: vec![p1, p2, frame.to_world(c3), frame.to_world(c4)],
        closed: true,
        layer: String::new(),
        string_id: None,
    })
}

/// Build a regular N-sided polygon centered at `center` with its first vertex at `vertex`.
pub fn build_regular_polygon(
    center: Vec3,
    vertex: Vec3,
    sides: usize,
) -> Result<Polyline3D, GeomError> {
    validate_point(center)?;
    validate_point(vertex)?;
    if !(3..=DRAW_MAX_REGULAR_SIDES).contains(&sides) {
        return Err(GeomError::InvalidParameter(format!(
            "regular polygon sides must be in 3..={DRAW_MAX_REGULAR_SIDES}, got {sides}"
        )));
    }
    let frame = LocalFrame::new(center);
    let lv = frame.to_local(vertex);
    let radius = lv.x.hypot(lv.y);
    if radius < DRAW_MIN_EXTENT_M {
        return Err(GeomError::InvalidParameter(
            "regular polygon radius must be > 0".to_string(),
        ));
    }
    let start_angle = lv.y.atan2(lv.x);
    let mut vertices = Vec::with_capacity(sides);
    for i in 0..sides {
        let angle = start_angle + TAU * (i as f64) / (sides as f64);
        let (sin_a, cos_a) = angle.sin_cos();
        vertices.push(frame.to_world(Vec3::new(radius * cos_a, radius * sin_a, 0.0)));
    }
    Ok(Polyline3D {
        vertices,
        closed: true,
        layer: String::new(),
        string_id: None,
    })
}

fn tessellate_circle_local(
    frame: &LocalFrame,
    cx: f64,
    cy: f64,
    cz: f64,
    radius: f64,
    start_angle: f64,
    segments: usize,
) -> Polyline3D {
    let mut vertices = Vec::with_capacity(segments);
    for i in 0..segments {
        let angle = start_angle + TAU * (i as f64) / (segments as f64);
        let (sin_a, cos_a) = angle.sin_cos();
        vertices.push(frame.to_world(Vec3::new(cx + radius * cos_a, cy + radius * sin_a, cz)));
    }
    Polyline3D {
        vertices,
        closed: true,
        layer: String::new(),
        string_id: None,
    }
}

/// Build a closed tessellated circle from `center` and a point `radius_pt` on the circumference.
pub fn build_circle_center_radius(
    center: Vec3,
    radius_pt: Vec3,
    chord_tol: f64,
) -> Result<Polyline3D, GeomError> {
    validate_point(center)?;
    validate_point(radius_pt)?;
    let frame = LocalFrame::new(center);
    let lr = frame.to_local(radius_pt);
    let radius = lr.x.hypot(lr.y);
    let segments = circle_segment_count(radius, chord_tol)?;
    let start_angle = lr.y.atan2(lr.x);
    Ok(tessellate_circle_local(
        &frame,
        0.0,
        0.0,
        0.0,
        radius,
        start_angle,
        segments,
    ))
}

/// Compute 2D circumcenter `(cx, cy)` and `radius` in `LocalFrame::new(p1)`.
fn circumcircle_2d_local(l2: Vec3, l3: Vec3) -> Result<(f64, f64, f64), GeomError> {
    let d = 2.0 * (l2.x * l3.y - l2.y * l3.x);
    if !d.is_finite() || d.abs() < 1e-12 {
        return Err(GeomError::CollinearPoints);
    }
    let l2_sq = l2.x * l2.x + l2.y * l2.y;
    let l3_sq = l3.x * l3.x + l3.y * l3.y;
    let cx = (l2_sq * l3.y - l3_sq * l2.y) / d;
    let cy = (l2.x * l3_sq - l3.x * l2_sq) / d;
    let radius = cx.hypot(cy);
    if !radius.is_finite() || radius < DRAW_MIN_EXTENT_M {
        return Err(GeomError::CollinearPoints);
    }
    Ok((cx, cy, radius))
}

/// Build a closed tessellated circle passing through three non-collinear points `p1`, `p2`, `p3`.
pub fn build_circle_3pt(
    p1: Vec3,
    p2: Vec3,
    p3: Vec3,
    chord_tol: f64,
) -> Result<Polyline3D, GeomError> {
    validate_point(p1)?;
    validate_point(p2)?;
    validate_point(p3)?;
    let frame = LocalFrame::new(p1);
    let l2 = frame.to_local(p2);
    let l3 = frame.to_local(p3);
    let (cx, cy, radius) = circumcircle_2d_local(l2, l3)?;
    let segments = circle_segment_count(radius, chord_tol)?;
    let z_avg = (l2.z + l3.z) / 3.0;
    let start_angle = (-cy).atan2(-cx);
    Ok(tessellate_circle_local(
        &frame,
        cx,
        cy,
        z_avg,
        radius,
        start_angle,
        segments,
    ))
}

/// Build two concentric closed circles sharing `center`, with radii defined by `r1_pt` and `r2_pt`.
pub fn build_concentric_circles(
    center: Vec3,
    r1_pt: Vec3,
    r2_pt: Vec3,
    chord_tol: f64,
) -> Result<[Polyline3D; 2], GeomError> {
    validate_point(center)?;
    validate_point(r1_pt)?;
    validate_point(r2_pt)?;
    let frame = LocalFrame::new(center);
    let lr1 = frame.to_local(r1_pt);
    let lr2 = frame.to_local(r2_pt);
    let r1 = lr1.x.hypot(lr1.y);
    let r2 = lr2.x.hypot(lr2.y);
    if (r1 - r2).abs() < DRAW_MIN_EXTENT_M {
        return Err(GeomError::InvalidParameter(
            "concentric circle radii R1 and R2 must differ".to_string(),
        ));
    }
    let seg1 = circle_segment_count(r1, chord_tol)?;
    let seg2 = circle_segment_count(r2, chord_tol)?;
    let c1 = tessellate_circle_local(&frame, 0.0, 0.0, 0.0, r1, lr1.y.atan2(lr1.x), seg1);
    let c2 = tessellate_circle_local(&frame, 0.0, 0.0, 0.0, r2, lr2.y.atan2(lr2.x), seg2);
    Ok([c1, c2])
}

/// Normalize angle difference into `[0, TAU)`.
#[inline]
fn norm_ccw_delta(from: f64, to: f64) -> f64 {
    let mut d = (to - from) % TAU;
    if d < 0.0 {
        d += TAU;
    }
    d
}

/// Build an open circular arc starting at `p1`, passing through `p2`, and ending at `p3`.
pub fn build_arc_3pt(
    p1: Vec3,
    p2: Vec3,
    p3: Vec3,
    chord_tol: f64,
) -> Result<Polyline3D, GeomError> {
    validate_point(p1)?;
    validate_point(p2)?;
    validate_point(p3)?;
    validate_chord_tol(chord_tol)?;
    let frame = LocalFrame::new(p1);
    let l2 = frame.to_local(p2);
    let l3 = frame.to_local(p3);
    let (cx, cy, radius) = circumcircle_2d_local(l2, l3)?;

    let a1 = (-cy).atan2(-cx);
    let a2 = (l2.y - cy).atan2(l2.x - cx);
    let a3 = (l3.y - cy).atan2(l3.x - cx);

    let ccw_12 = norm_ccw_delta(a1, a2);
    let ccw_13 = norm_ccw_delta(a1, a3);

    // Choose CCW if `p2` lies before `p3` moving CCW from `p1`; otherwise move CW.
    let (total_sweep, mid_frac) = if ccw_12 < ccw_13 {
        (ccw_13, if ccw_13 > 1e-12 { ccw_12 / ccw_13 } else { 0.5 })
    } else {
        let cw_13 = TAU - ccw_13;
        let cw_12 = TAU - ccw_12;
        (-cw_13, if cw_13 > 1e-12 { cw_12 / cw_13 } else { 0.5 })
    };

    let full_circle_segs = circle_segment_count(radius, chord_tol)?;
    let seg_count = ((full_circle_segs as f64) * (total_sweep.abs() / TAU))
        .ceil()
        .clamp(2.0, DRAW_MAX_CIRCLE_SEGMENTS as f64) as usize;

    let mut vertices = Vec::with_capacity(seg_count + 1);
    vertices.push(p1);
    for i in 1..seg_count {
        let t = (i as f64) / (seg_count as f64);
        let angle = a1 + total_sweep * t;
        let (sin_a, cos_a) = angle.sin_cos();
        let z_local = if t <= mid_frac && mid_frac > 1e-12 {
            l2.z * (t / mid_frac)
        } else if 1.0 - mid_frac > 1e-12 {
            let u = (t - mid_frac) / (1.0 - mid_frac);
            l2.z + (l3.z - l2.z) * u
        } else {
            l3.z * t
        };
        vertices.push(frame.to_world(Vec3::new(cx + radius * cos_a, cy + radius * sin_a, z_local)));
    }
    vertices.push(p3);

    Ok(Polyline3D {
        vertices,
        closed: false,
        layer: String::new(),
        string_id: None,
    })
}

/// Evaluate one centripetal Catmull-Rom segment between `p1` and `p2` at parameter `u in [0, 1]`.
fn catmull_rom_centripetal(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f64) -> Vec3 {
    let dt = |a: Vec3, b: Vec3| -> f64 {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let dz = b.z - a.z;
        let dist_sq = dx * dx + dy * dy + dz * dz;
        dist_sq.powf(0.25).max(1e-6)
    };
    let t0 = 0.0;
    let t1 = t0 + dt(p0, p1);
    let t2 = t1 + dt(p1, p2);
    let t3 = t2 + dt(p2, p3);
    let t = t1 + (t2 - t1) * u;

    let lerp_t = |a: Vec3, b: Vec3, ta: f64, tb: f64, tv: f64| -> Vec3 {
        let denom = tb - ta;
        if denom.abs() < 1e-12 {
            return a;
        }
        let w = (tv - ta) / denom;
        Vec3::new(
            a.x + (b.x - a.x) * w,
            a.y + (b.y - a.y) * w,
            a.z + (b.z - a.z) * w,
        )
    };

    let a1 = lerp_t(p0, p1, t0, t1, t);
    let a2 = lerp_t(p1, p2, t1, t2, t);
    let a3 = lerp_t(p2, p3, t2, t3, t);
    let b1 = lerp_t(a1, a2, t0, t2, t);
    let b2 = lerp_t(a2, a3, t1, t3, t);
    lerp_t(b1, b2, t1, t2, t)
}

/// Build a smooth centripetal Catmull-Rom spline passing through `points`.
pub fn build_spline_curve(
    points: &[Vec3],
    closed: bool,
    subdivisions_per_seg: usize,
) -> Result<Polyline3D, GeomError> {
    let min_pts = if closed { 3 } else { 2 };
    if points.len() < min_pts {
        return Err(GeomError::InsufficientVertices {
            remaining: points.len(),
            minimum: min_pts,
            closed,
        });
    }
    if !(1..=DRAW_MAX_SPLINE_SUBDIVISIONS).contains(&subdivisions_per_seg) {
        return Err(GeomError::InvalidParameter(format!(
            "spline subdivisions must be in 1..={DRAW_MAX_SPLINE_SUBDIVISIONS}, got {subdivisions_per_seg}"
        )));
    }
    for &p in points {
        validate_point(p)?;
    }

    if points.len() == 2 && !closed {
        return Ok(Polyline3D {
            vertices: points.to_vec(),
            closed: false,
            layer: String::new(),
            string_id: None,
        });
    }

    let frame = LocalFrame::new(points[0]);
    let local: Vec<Vec3> = points.iter().map(|&p| frame.to_local(p)).collect();
    let n = local.len();
    let seg_count = if closed { n } else { n - 1 };
    let mut vertices = Vec::with_capacity(seg_count * subdivisions_per_seg + 1);

    for seg in 0..seg_count {
        let (p0, p1, p2, p3) = if closed {
            (
                local[(seg + n - 1) % n],
                local[seg],
                local[(seg + 1) % n],
                local[(seg + 2) % n],
            )
        } else {
            let p1 = local[seg];
            let p2 = local[seg + 1];
            let p0 = if seg == 0 {
                Vec3::new(2.0 * p1.x - p2.x, 2.0 * p1.y - p2.y, 2.0 * p1.z - p2.z)
            } else {
                local[seg - 1]
            };
            let p3 = if seg + 2 >= n {
                Vec3::new(2.0 * p2.x - p1.x, 2.0 * p2.y - p1.y, 2.0 * p2.z - p1.z)
            } else {
                local[seg + 2]
            };
            (p0, p1, p2, p3)
        };

        vertices.push(frame.to_world(p1));
        for step in 1..subdivisions_per_seg {
            let u = (step as f64) / (subdivisions_per_seg as f64);
            let sample = catmull_rom_centripetal(p0, p1, p2, p3, u);
            vertices.push(frame.to_world(sample));
        }
    }
    if !closed {
        vertices.push(points[n - 1]);
    }

    Ok(Polyline3D {
        vertices,
        closed,
        layer: String::new(),
        string_id: None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const UTM_E: f64 = 500_000.0;
    const UTM_N: f64 = 9_800_000.0;

    fn utm(dx: f64, dy: f64, z: f64) -> Vec3 {
        Vec3::new(UTM_E + dx, UTM_N + dy, z)
    }

    fn shoelace_area(poly: &Polyline3D) -> f64 {
        let frame = LocalFrame::new(poly.vertices[0]);
        let pts: Vec<Vec3> = poly.vertices.iter().map(|&p| frame.to_local(p)).collect();
        let mut sum = 0.0;
        for i in 0..pts.len() {
            let j = (i + 1) % pts.len();
            sum += pts[i].x * pts[j].y - pts[j].x * pts[i].y;
        }
        0.5 * sum.abs()
    }

    #[test]
    fn rectangle_and_parallelogram_utm_analytical() {
        let rect = build_rectangle_2pt(utm(0.0, 0.0, 100.0), utm(40.0, 25.0, 100.0)).unwrap();
        assert!(rect.closed);
        assert_eq!(rect.vertices.len(), 4);
        assert!((shoelace_area(&rect) - 1000.0).abs() < 1e-9);

        let para = build_parallelogram_3pt(
            utm(0.0, 0.0, 10.0),
            utm(20.0, 0.0, 10.0),
            utm(25.0, 10.0, 10.0),
            false,
        )
        .unwrap();
        assert!((shoelace_area(&para) - 200.0).abs() < 1e-9);

        let ortho = build_parallelogram_3pt(
            utm(0.0, 0.0, 10.0),
            utm(20.0, 0.0, 10.0),
            utm(25.0, 10.0, 10.0),
            true,
        )
        .unwrap();
        assert!((shoelace_area(&ortho) - 200.0).abs() < 1e-9);
        assert!((ortho.vertices[2].x - (UTM_E + 20.0)).abs() < 1e-9);
    }

    #[test]
    fn regular_polygon_and_circles_utm_analytical() {
        let hex = build_regular_polygon(utm(0.0, 0.0, 50.0), utm(10.0, 0.0, 50.0), 6).unwrap();
        let expected_hex = 1.5 * 3.0_f64.sqrt() * 100.0;
        assert!((shoelace_area(&hex) - expected_hex).abs() < 1e-6);

        let circle =
            build_circle_center_radius(utm(0.0, 0.0, 50.0), utm(10.0, 0.0, 50.0), 0.01).unwrap();
        assert!(circle.closed);
        for v in &circle.vertices {
            let r = (v.x - UTM_E).hypot(v.y - UTM_N);
            assert!((r - 10.0).abs() < 1e-7);
        }
        let expected_ngon = 0.5
            * (circle.vertices.len() as f64)
            * 100.0
            * (TAU / (circle.vertices.len() as f64)).sin();
        assert!((shoelace_area(&circle) - expected_ngon).abs() < 1e-6);
        assert!((shoelace_area(&circle) - PI * 100.0).abs() < 0.5);

        let c3 = build_circle_3pt(
            utm(10.0, 0.0, 50.0),
            utm(0.0, 10.0, 50.0),
            utm(-10.0, 0.0, 50.0),
            0.01,
        )
        .unwrap();
        for v in &c3.vertices {
            let r = (v.x - UTM_E).hypot(v.y - UTM_N);
            assert!((r - 10.0).abs() < 1e-7);
        }

        let [inner, outer] = build_concentric_circles(
            utm(0.0, 0.0, 50.0),
            utm(5.0, 0.0, 50.0),
            utm(15.0, 0.0, 50.0),
            0.05,
        )
        .unwrap();
        assert!(shoelace_area(&outer) > shoelace_area(&inner));
    }

    #[test]
    fn arc_3pt_and_spline_utm_analytical() {
        let arc = build_arc_3pt(
            utm(10.0, 0.0, 10.0),
            utm(0.0, 10.0, 15.0),
            utm(-10.0, 0.0, 20.0),
            0.01,
        )
        .unwrap();
        assert!(!arc.closed);
        assert_eq!(arc.vertices[0], utm(10.0, 0.0, 10.0));
        assert_eq!(*arc.vertices.last().unwrap(), utm(-10.0, 0.0, 20.0));
        for v in &arc.vertices {
            let r = (v.x - UTM_E).hypot(v.y - UTM_N);
            assert!((r - 10.0).abs() < 1e-9);
            assert!(v.y >= UTM_N - 1e-9);
        }

        let ctrl = vec![
            utm(0.0, 0.0, 10.0),
            utm(10.0, 10.0, 12.0),
            utm(20.0, 0.0, 14.0),
            utm(30.0, 10.0, 16.0),
        ];
        let spline = build_spline_curve(&ctrl, false, 8).unwrap();
        assert!(!spline.closed);
        assert_eq!(spline.vertices.len(), 3 * 8 + 1);
        assert_eq!(spline.vertices[0], ctrl[0]);
        assert_eq!(spline.vertices[8], ctrl[1]);
        assert_eq!(spline.vertices[16], ctrl[2]);
        assert_eq!(spline.vertices[24], ctrl[3]);
    }

    #[test]
    fn degenerate_inputs_return_errors() {
        assert!(build_rectangle_2pt(utm(0.0, 0.0, 0.0), utm(0.0, 10.0, 0.0)).is_err());
        assert!(build_circle_3pt(
            utm(0.0, 0.0, 0.0),
            utm(5.0, 0.0, 0.0),
            utm(10.0, 0.0, 0.0),
            0.05
        )
        .is_err());
        assert!(build_arc_3pt(
            utm(0.0, 0.0, 0.0),
            utm(5.0, 0.0, 0.0),
            utm(10.0, 0.0, 0.0),
            0.05
        )
        .is_err());
        assert!(build_concentric_circles(
            utm(0.0, 0.0, 0.0),
            utm(5.0, 0.0, 0.0),
            utm(-5.0, 0.0, 0.0),
            0.05
        )
        .is_err());
        assert!(build_regular_polygon(utm(0.0, 0.0, 0.0), utm(5.0, 0.0, 0.0), 2).is_err());
    }
}
