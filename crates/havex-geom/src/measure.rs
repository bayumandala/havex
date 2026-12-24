//! Quantitative `f64` spatial measurement and surface profile analysis (A1).
//!
//! All spatial metrics are computed in a [`LocalFrame`] centered at the first point
//! to preserve full millimeter-level precision on large UTM coordinates.
//! Bearings follow the **Grid North** convention (`0° = +Northing`, clockwise).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::bvh::FlatBvh;
use crate::clip::clip_tin_to_boundary;
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::primitives::BoundaryPolygon;
use crate::section::SurfaceSectionProfile;
use crate::tin::TinMesh;

const DIST_EPS: f64 = 1e-12;
const AREA_EPS: f64 = 1e-12;
const GRADE_EPS: f64 = 1e-9;
const DEFAULT_CLIP_MIN_AREA: f64 = 1e-10;

/// Grid North bearing decomposed into Degrees, Minutes, and Seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BearingDms {
    pub degrees: u16,
    pub minutes: u8,
    pub seconds: f64,
}

impl BearingDms {
    /// Convert decimal degrees to normalized `[0°, 360°)` DMS with carry-over handling.
    pub fn from_decimal_degrees(deg: f64) -> Self {
        let norm = deg.rem_euclid(360.0);
        // Round to 0.01 arcsecond to prevent floating-point noise like 59.9999999".
        let mut total_centisec = (norm * 3600.0 * 100.0).round() as u64;
        let full_circle_centisec = 360 * 3600 * 100;
        if total_centisec >= full_circle_centisec {
            total_centisec %= full_circle_centisec;
        }
        let total_sec_int = total_centisec / 100;
        let frac_sec = (total_centisec % 100) as f64 / 100.0;
        let degrees = (total_sec_int / 3600) as u16;
        let minutes = ((total_sec_int % 3600) / 60) as u8;
        let seconds = (total_sec_int % 60) as f64 + frac_sec;
        Self {
            degrees,
            minutes,
            seconds,
        }
    }
}

impl fmt::Display for BearingDms {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total_sec =
            (f64::from(self.degrees) * 3600.0 + f64::from(self.minutes) * 60.0 + self.seconds)
                .round() as u64
                % (360 * 3600);
        let d = total_sec / 3600;
        let m = (total_sec % 3600) / 60;
        let s = total_sec % 60;
        write!(f, "{d:02}°{m:02}'{s:02}\"")
    }
}

/// Vertical direction classification between two points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlopeDirection {
    Up,
    Down,
    Level,
}

/// Straight-line Point-to-Point quantitative metrics in `f64`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PointToPointMetrics {
    pub p1: Vec3,
    pub p2: Vec3,
    pub midpoint: Vec3,
    pub delta_e: f64,
    pub delta_n: f64,
    pub delta_z: f64,
    pub distance_2d: f64,
    pub distance_3d: f64,
    /// Grid North bearing P1→P2 in decimal degrees `[0, 360)`; `None` if `distance_2d == 0`.
    pub bearing_deg: Option<f64>,
    /// Grid North bearing P1→P2 in DMS; `None` if `distance_2d == 0`.
    pub bearing_dms: Option<BearingDms>,
    /// Back bearing `(bearing + 180°) mod 360°`; `None` if `distance_2d == 0`.
    pub back_bearing_deg: Option<f64>,
    /// Signed grade percentage `(ΔZ / distance_2d) * 100`; `None` if vertical or identical.
    pub grade_percent: Option<f64>,
    /// Ratio `n` in `1:n` (`distance_2d / |ΔZ|`); `None` if flat or vertical.
    pub slope_ratio: Option<f64>,
    /// Signed slope angle in degrees `[-90, 90]`; `None` if points are identical.
    pub slope_angle_deg: Option<f64>,
    pub slope_direction: SlopeDirection,
}

/// Per-segment quantitative metrics within a polyline measurement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SegmentMetrics {
    pub index: usize,
    pub start: Vec3,
    pub end: Vec3,
    pub delta_e: f64,
    pub delta_n: f64,
    pub delta_z: f64,
    pub distance_2d: f64,
    pub distance_3d: f64,
    pub bearing_deg: Option<f64>,
    pub grade_percent: Option<f64>,
}

/// Quantitative metrics for an open or closed 3D polyline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolylineMetrics {
    /// Deduplicated vertices used for computation.
    pub point_count: usize,
    pub closed: bool,
    pub total_length_2d: f64,
    pub total_length_3d: f64,
    /// Closed 2D perimeter when `closed && point_count >= 3`.
    pub perimeter_2d: Option<f64>,
    /// Closed 3D perimeter when `closed && point_count >= 3`.
    pub perimeter_3d: Option<f64>,
    /// Elevation difference from start to end (`0.0` for closed polylines).
    pub delta_z_total: f64,
    pub z_min: f64,
    pub z_max: f64,
    /// Positive 2D shoelace area in m² when `closed && point_count >= 3`.
    pub plan_area_m2: Option<f64>,
    /// 2D plan centroid in UTM coordinates when `closed && point_count >= 3` and area > 0.
    pub plan_centroid: Option<Vec2>,
    pub segments: Vec<SegmentMetrics>,
}

/// Surface area metrics of a `TinMesh` clipped to a closed 2D polygon.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SurfaceAreaInPolygonMetrics {
    pub surface_area_3d_m2: f64,
    pub covered_plan_area_2d_m2: f64,
    pub clipped_triangle_count: usize,
}

/// Location and signed value of an extreme grade along a surface profile.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProfileGradeExtremum {
    pub start_chainage: f64,
    pub end_chainage: f64,
    pub mid_chainage: f64,
    pub grade_percent: f64,
}

/// Continuous chainage interval where `|grade_percent|` exceeds the configured threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProfileGradeExceedance {
    pub start_chainage: f64,
    pub end_chainage: f64,
    pub plan_length_m: f64,
    pub surface_length_3d_m: f64,
    pub peak_abs_grade_percent: f64,
}

/// Quantitative metrics derived from a [`SurfaceSectionProfile`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceProfileMetrics {
    /// Total 3D distance along the sampled surface segments (meters).
    pub surface_length_3d_m: f64,
    /// Total horizontal plan length covered by the surface (meters).
    pub covered_plan_length_m: f64,
    /// Percentage of `total_plan_length_m` covered by the TIN `[0, 100]`.
    pub coverage_percent: f64,
    /// Minimum (most negative / gentlest) signed grade along the profile.
    pub min_grade: Option<ProfileGradeExtremum>,
    /// Maximum (steepest positive) signed grade along the profile.
    pub max_grade: Option<ProfileGradeExtremum>,
    /// Maximum absolute grade percentage along the profile.
    pub max_abs_grade_percent: Option<f64>,
    /// Merged contiguous chainage intervals where `|grade_percent| > grade_threshold_percent`.
    pub grade_exceedances: Vec<ProfileGradeExceedance>,
}

/// Compute Grid North bearing in decimal degrees `[0, 360)` from horizontal deltas `(d_e, d_n)`.
/// Returns `None` when horizontal distance is zero.
#[inline]
pub fn grid_north_bearing_deg(delta_e: f64, delta_n: f64) -> Option<f64> {
    if delta_e.hypot(delta_n) <= DIST_EPS {
        return None;
    }
    let deg = delta_e.atan2(delta_n).to_degrees().rem_euclid(360.0);
    // Avoid `-0.0` or `360.0` due to floating-point rounding near 0.
    let clean = if (deg - 360.0).abs() <= 1e-12 || deg.abs() <= 1e-15 {
        0.0
    } else {
        deg
    };
    Some(clean)
}

/// Compute straight-line Point-to-Point metrics in a [`LocalFrame`] centered at `p1`.
pub fn measure_point_to_point(p1: Vec3, p2: Vec3) -> Result<PointToPointMetrics, GeomError> {
    validate_finite(p1)?;
    validate_finite(p2)?;

    let frame = LocalFrame::new(p1);
    let d = frame.to_local(p2);
    let midpoint = frame.to_world(d.scale(0.5));

    let distance_2d = d.x.hypot(d.y);
    let distance_3d = distance_2d.hypot(d.z);

    let bearing_deg = grid_north_bearing_deg(d.x, d.y);
    let bearing_dms = bearing_deg.map(BearingDms::from_decimal_degrees);
    let back_bearing_deg = bearing_deg.map(|b| {
        let back = (b + 180.0).rem_euclid(360.0);
        if (back - 360.0).abs() <= 1e-12 || back.abs() <= 1e-15 {
            0.0
        } else {
            back
        }
    });

    let grade_percent = if distance_2d > DIST_EPS {
        Some((d.z / distance_2d) * 100.0)
    } else {
        None
    };

    let slope_ratio = if distance_2d > DIST_EPS && d.z.abs() > DIST_EPS {
        Some(distance_2d / d.z.abs())
    } else {
        None
    };

    let slope_angle_deg = if distance_3d <= DIST_EPS {
        None
    } else if distance_2d <= DIST_EPS {
        Some(if d.z > 0.0 { 90.0 } else { -90.0 })
    } else {
        Some(d.z.atan2(distance_2d).to_degrees())
    };

    let slope_direction = if d.z > DIST_EPS {
        SlopeDirection::Up
    } else if d.z < -DIST_EPS {
        SlopeDirection::Down
    } else {
        SlopeDirection::Level
    };

    Ok(PointToPointMetrics {
        p1,
        p2,
        midpoint,
        delta_e: d.x,
        delta_n: d.y,
        delta_z: d.z,
        distance_2d,
        distance_3d,
        bearing_deg,
        bearing_dms,
        back_bearing_deg,
        grade_percent,
        slope_ratio,
        slope_angle_deg,
        slope_direction,
    })
}

/// Compute quantitative metrics for an open or closed 3D polyline in a [`LocalFrame`].
///
/// Consecutive duplicate vertices (3D distance `<= 1e-12 m`) are removed before calculation.
/// For `closed == true`, a trailing vertex identical to the first vertex is also removed so
/// the closing segment is not duplicated. Plan area and centroid require `closed && unique >= 3`.
pub fn measure_polyline(points: &[Vec3], closed: bool) -> Result<PolylineMetrics, GeomError> {
    if points.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &p in points {
        validate_finite(p)?;
    }

    let frame = LocalFrame::new(points[0]);
    let mut unique: Vec<Vec3> = Vec::with_capacity(points.len());
    let mut unique_local: Vec<Vec3> = Vec::with_capacity(points.len());

    for &p in points {
        let lp = frame.to_local(p);
        let is_dup = unique_local
            .last()
            .is_some_and(|&prev| (lp - prev).length() <= DIST_EPS);
        if !is_dup {
            unique.push(p);
            unique_local.push(lp);
        }
    }

    if closed && unique.len() >= 2 {
        let first_local = unique_local[0];
        if let Some(&last_local) = unique_local.last() {
            if (last_local - first_local).length() <= DIST_EPS {
                unique.pop();
                unique_local.pop();
            }
        }
    }

    let point_count = unique.len();
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    for &p in &unique {
        if p.z < z_min {
            z_min = p.z;
        }
        if p.z > z_max {
            z_max = p.z;
        }
    }

    let seg_count = if point_count < 2 {
        0
    } else if closed {
        point_count
    } else {
        point_count - 1
    };

    let mut segments = Vec::with_capacity(seg_count);
    let mut total_length_2d = 0.0;
    let mut total_length_3d = 0.0;

    for i in 0..seg_count {
        let j = (i + 1) % point_count;
        let a = unique[i];
        let b = unique[j];
        let d = unique_local[j] - unique_local[i];
        let distance_2d = d.x.hypot(d.y);
        let distance_3d = distance_2d.hypot(d.z);
        let bearing_deg = grid_north_bearing_deg(d.x, d.y);
        let grade_percent = if distance_2d > DIST_EPS {
            Some((d.z / distance_2d) * 100.0)
        } else {
            None
        };

        total_length_2d += distance_2d;
        total_length_3d += distance_3d;

        segments.push(SegmentMetrics {
            index: i,
            start: a,
            end: b,
            delta_e: d.x,
            delta_n: d.y,
            delta_z: d.z,
            distance_2d,
            distance_3d,
            bearing_deg,
            grade_percent,
        });
    }

    let delta_z_total = if closed || point_count < 2 {
        0.0
    } else {
        unique_local[point_count - 1].z - unique_local[0].z
    };

    let (perimeter_2d, perimeter_3d, plan_area_m2, plan_centroid) = if closed && point_count >= 3 {
        let (area, centroid) = shoelace_area_and_centroid(&unique_local, frame);
        (
            Some(total_length_2d),
            Some(total_length_3d),
            Some(area),
            centroid,
        )
    } else {
        (None, None, None, None)
    };

    Ok(PolylineMetrics {
        point_count,
        closed,
        total_length_2d,
        total_length_3d,
        perimeter_2d,
        perimeter_3d,
        delta_z_total,
        z_min,
        z_max,
        plan_area_m2,
        plan_centroid,
        segments,
    })
}

/// Compute 3D surface area and covered 2D plan area of a [`TinMesh`] inside a [`BoundaryPolygon`].
///
/// Reuses [`clip_tin_to_boundary`] without altering existing clipping behavior.
/// Returns zero area and zero triangles if the polygon does not overlap the TIN.
pub fn measure_surface_area_in_polygon(
    mesh: &TinMesh,
    bvh: &FlatBvh,
    polygon: &BoundaryPolygon,
) -> Result<SurfaceAreaInPolygonMetrics, GeomError> {
    match clip_tin_to_boundary(mesh, bvh, polygon, DEFAULT_CLIP_MIN_AREA) {
        Ok(clipped) => Ok(SurfaceAreaInPolygonMetrics {
            surface_area_3d_m2: clipped.area_3d(),
            covered_plan_area_2d_m2: clipped.area_2d(),
            clipped_triangle_count: clipped.triangle_count(),
        }),
        Err(GeomError::DegenerateMesh(_)) => Ok(SurfaceAreaInPolygonMetrics {
            surface_area_3d_m2: 0.0,
            covered_plan_area_2d_m2: 0.0,
            clipped_triangle_count: 0,
        }),
        Err(e) => Err(e),
    }
}

/// Compute quantitative profile metrics over an existing [`SurfaceSectionProfile`].
///
/// - `total_plan_length_m`: total horizontal length of the cut polyline (used for coverage `%`).
/// - `grade_threshold_percent`: non-negative threshold in `%`; contiguous sub-segments with
///   `|grade_percent| > grade_threshold_percent` are merged into [`ProfileGradeExceedance`] ranges.
pub fn measure_surface_profile(
    profile: &SurfaceSectionProfile,
    total_plan_length_m: f64,
    grade_threshold_percent: f64,
) -> Result<SurfaceProfileMetrics, GeomError> {
    if !total_plan_length_m.is_finite() || total_plan_length_m < 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "total_plan_length_m must be finite and >= 0, got {total_plan_length_m}"
        )));
    }
    if !grade_threshold_percent.is_finite() || grade_threshold_percent < 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "grade_threshold_percent must be finite and >= 0, got {grade_threshold_percent}"
        )));
    }

    let mut surface_length_3d_m = 0.0;
    let mut covered_plan_length_m = 0.0;
    let mut min_grade: Option<ProfileGradeExtremum> = None;
    let mut max_grade: Option<ProfileGradeExtremum> = None;
    let mut max_abs_grade_percent: Option<f64> = None;
    let mut grade_exceedances: Vec<ProfileGradeExceedance> = Vec::new();

    for seg in &profile.segments {
        if seg.samples.len() < 2 {
            continue;
        }
        let first_pos = seg.samples[0].position();
        validate_finite(first_pos)?;
        let frame = LocalFrame::new(first_pos);

        let mut active_exc: Option<ProfileGradeExceedance> = None;

        for pair in seg.samples.windows(2) {
            let s0 = pair[0];
            let s1 = pair[1];
            let p0 = s0.position();
            let p1 = s1.position();
            validate_finite(p1)?;
            if !s0.chainage.is_finite() || !s1.chainage.is_finite() {
                return Err(GeomError::InvalidParameter(
                    "non-finite chainage in SurfaceSectionProfile".to_string(),
                ));
            }

            let d_local = frame.to_local(p1) - frame.to_local(p0);
            let seg_len_3d = d_local.length();
            let d_ch = (s1.chainage - s0.chainage).max(0.0);

            surface_length_3d_m += seg_len_3d;
            covered_plan_length_m += d_ch;

            if d_ch <= DIST_EPS {
                continue;
            }

            let grade_pct = (d_local.z / d_ch) * 100.0;
            let abs_grade = grade_pct.abs();
            let extremum = ProfileGradeExtremum {
                start_chainage: s0.chainage,
                end_chainage: s1.chainage,
                mid_chainage: 0.5 * (s0.chainage + s1.chainage),
                grade_percent: grade_pct,
            };

            if min_grade.is_none_or(|cur| grade_pct < cur.grade_percent) {
                min_grade = Some(extremum);
            }
            if max_grade.is_none_or(|cur| grade_pct > cur.grade_percent) {
                max_grade = Some(extremum);
            }
            if max_abs_grade_percent.is_none_or(|cur| abs_grade > cur) {
                max_abs_grade_percent = Some(abs_grade);
            }

            if abs_grade > grade_threshold_percent + GRADE_EPS {
                if let Some(ref mut cur) = active_exc {
                    if (s0.chainage - cur.end_chainage).abs() <= 1e-6 {
                        cur.end_chainage = s1.chainage;
                        cur.plan_length_m += d_ch;
                        cur.surface_length_3d_m += seg_len_3d;
                        if abs_grade > cur.peak_abs_grade_percent {
                            cur.peak_abs_grade_percent = abs_grade;
                        }
                    } else {
                        grade_exceedances.push(*cur);
                        *cur = ProfileGradeExceedance {
                            start_chainage: s0.chainage,
                            end_chainage: s1.chainage,
                            plan_length_m: d_ch,
                            surface_length_3d_m: seg_len_3d,
                            peak_abs_grade_percent: abs_grade,
                        };
                    }
                } else {
                    active_exc = Some(ProfileGradeExceedance {
                        start_chainage: s0.chainage,
                        end_chainage: s1.chainage,
                        plan_length_m: d_ch,
                        surface_length_3d_m: seg_len_3d,
                        peak_abs_grade_percent: abs_grade,
                    });
                }
            } else if let Some(finished) = active_exc.take() {
                grade_exceedances.push(finished);
            }
        }

        if let Some(finished) = active_exc.take() {
            grade_exceedances.push(finished);
        }
    }

    let coverage_percent = if total_plan_length_m > DIST_EPS {
        ((covered_plan_length_m / total_plan_length_m) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };

    Ok(SurfaceProfileMetrics {
        surface_length_3d_m,
        covered_plan_length_m,
        coverage_percent,
        min_grade,
        max_grade,
        max_abs_grade_percent,
        grade_exceedances,
    })
}

fn shoelace_area_and_centroid(local_pts: &[Vec3], frame: LocalFrame) -> (f64, Option<Vec2>) {
    let n = local_pts.len();
    let mut signed_area2 = 0.0;
    let mut cx_acc = 0.0;
    let mut cy_acc = 0.0;

    for i in 0..n {
        let p = local_pts[i];
        let q = local_pts[(i + 1) % n];
        let cross = p.x * q.y - q.x * p.y;
        signed_area2 += cross;
        cx_acc += (p.x + q.x) * cross;
        cy_acc += (p.y + q.y) * cross;
    }

    let area = 0.5 * signed_area2.abs();
    let centroid = if signed_area2.abs() > AREA_EPS {
        let inv = 1.0 / (3.0 * signed_area2);
        Some(frame.to_world_2d(Vec2::new(cx_acc * inv, cy_acc * inv)))
    } else {
        None
    };

    (area, centroid)
}

#[inline]
fn validate_finite(p: Vec3) -> Result<(), GeomError> {
    if !p.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(p.x, p.y, p.z));
    }
    Ok(())
}
