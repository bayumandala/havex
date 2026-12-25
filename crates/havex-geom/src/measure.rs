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

/// Interior (included) angle at a shared polyline vertex between two consecutive segments.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VertexAngleMetrics {
    /// 0-based vertex index in the deduplicated polyline (`1..n-1` open, `0..n` closed).
    pub vertex_index: usize,
    pub position: Vec3,
    /// 2D horizontal interior angle in degrees `[0, 180]`; `None` if either adjacent segment is vertical.
    pub angle_2d_deg: Option<f64>,
    /// 3D spatial interior angle in degrees `[0, 180]`.
    pub angle_3d_deg: Option<f64>,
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
    /// Interior angles at vertices shared by two consecutive segments (populated when `segments.len() >= 2`).
    pub vertex_angles: Vec<VertexAngleMetrics>,
}

/// Min/max/average range for an element statistic with 1-based vertex index provenance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StatRange {
    pub min: f64,
    /// 1-based vertex index where `min` occurs (or start vertex of the segment).
    pub min_vertex: usize,
    pub max: f64,
    /// 1-based vertex index where `max` occurs (or start vertex of the segment).
    pub max_vertex: usize,
    pub average: f64,
}

/// Detected duplicate vertex pair within tolerance in an element.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DuplicateVertexEntry {
    /// 1-based index of the duplicate vertex.
    pub vertex_index: usize,
    /// 1-based index of the earlier vertex it matches.
    pub matches_vertex: usize,
    /// Whether the duplicate is immediately consecutive (`vertex_index == matches_vertex + 1`).
    pub consecutive: bool,
    /// 3D distance in meters between the two vertices.
    pub distance_m: f64,
    pub position: Vec3,
}

/// Comprehensive `f64` statistics for a picked CAD/TIN element (Element Statistics dialog).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementStatistics {
    pub vertex_count: usize,
    pub closed: bool,
    pub x: Option<StatRange>,
    pub y: Option<StatRange>,
    pub z: Option<StatRange>,
    pub grade_percent: Option<StatRange>,
    pub segment_length: Option<StatRange>,
    pub total_length_3d: f64,
    pub horizontal_length_2d: f64,
    pub vertical_length: f64,
    /// 2D XY plan area in m² (populated for closed polygons with `>= 3` unique vertices).
    pub area_plan_m2: Option<f64>,
    /// Projected polygon area perpendicular to camera view direction in m².
    pub area_view_m2: Option<f64>,
    /// Projected polygon area onto Newell best-fit 3D plane in m².
    pub area_in_plane_m2: Option<f64>,
    /// Area-weighted 3D centroid `(E, N, Z)` for polygons.
    pub weighted_centre: Option<Vec3>,
    /// Vertices within `duplicate_tol_m` of an earlier vertex.
    pub duplicates: Vec<DuplicateVertexEntry>,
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

    let vertex_angles = compute_polyline_vertex_angles(&unique, &unique_local, closed);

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
        vertex_angles,
    })
}

fn compute_polyline_vertex_angles(
    unique: &[Vec3],
    unique_local: &[Vec3],
    closed: bool,
) -> Vec<VertexAngleMetrics> {
    let n = unique.len();
    if n < 3 {
        return Vec::new();
    }

    let range = if closed { 0..n } else { 1..(n - 1) };
    let mut angles = Vec::with_capacity(range.len());

    for idx in range {
        let prev = (idx + n - 1) % n;
        let next = (idx + 1) % n;
        let u = unique_local[prev] - unique_local[idx];
        let w = unique_local[next] - unique_local[idx];

        let u2_len = u.x.hypot(u.y);
        let w2_len = w.x.hypot(w.y);
        let angle_2d_deg = if u2_len > DIST_EPS && w2_len > DIST_EPS {
            let dot2 = u.x * w.x + u.y * w.y;
            let cross2 = (u.x * w.y - u.y * w.x).abs();
            Some(cross2.atan2(dot2).to_degrees().clamp(0.0, 180.0))
        } else {
            None
        };

        let u3_len = u.length();
        let w3_len = w.length();
        let angle_3d_deg = if u3_len > DIST_EPS && w3_len > DIST_EPS {
            let dot3 = u.dot(w);
            let cx = u.y * w.z - u.z * w.y;
            let cy = u.z * w.x - u.x * w.z;
            let cz = u.x * w.y - u.y * w.x;
            let cross3 = (cx * cx + cy * cy + cz * cz).sqrt();
            Some(cross3.atan2(dot3).to_degrees().clamp(0.0, 180.0))
        } else {
            None
        };

        angles.push(VertexAngleMetrics {
            vertex_index: idx,
            position: unique[idx],
            angle_2d_deg,
            angle_3d_deg,
        });
    }

    angles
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

/// Compute comprehensive `f64` statistics for a picked CAD/TIN element in a [`LocalFrame`].
///
/// - Preserves original 1-based vertex indices for min/max provenance and duplicate reporting.
/// - `view_direction`: optional camera look direction for `area_view_m2` projection.
/// - `duplicate_tol_m`: 3D distance tolerance in meters for duplicate vertex detection (e.g. `1e-3`).
pub fn compute_element_statistics(
    vertices: &[Vec3],
    closed: bool,
    view_direction: Option<Vec3>,
    duplicate_tol_m: f64,
) -> Result<ElementStatistics, GeomError> {
    if vertices.is_empty() {
        return Err(GeomError::EmptyInput);
    }
    for &p in vertices {
        validate_finite(p)?;
    }

    let n = vertices.len();
    let frame = LocalFrame::new(vertices[0]);
    let local: Vec<Vec3> = vertices.iter().map(|&p| frame.to_local(p)).collect();

    let mut x_min = f64::INFINITY;
    let mut x_min_i = 1usize;
    let mut x_max = f64::NEG_INFINITY;
    let mut x_max_i = 1usize;
    let mut x_sum_local = 0.0;

    let mut y_min = f64::INFINITY;
    let mut y_min_i = 1usize;
    let mut y_max = f64::NEG_INFINITY;
    let mut y_max_i = 1usize;
    let mut y_sum_local = 0.0;

    let mut z_min = f64::INFINITY;
    let mut z_min_i = 1usize;
    let mut z_max = f64::NEG_INFINITY;
    let mut z_max_i = 1usize;
    let mut z_sum_local = 0.0;

    // Check whether the polyline is effectively closed (explicit flag or identical endpoints).
    let endpoints_equal = n >= 2 && (local[n - 1] - local[0]).length() <= DIST_EPS;
    let effective_closed = closed || (n >= 4 && endpoints_equal);
    // Exclude structural closing vertex (duplicate of vertex #1) from coordinate averages.
    let avg_count = if endpoints_equal && n >= 4 { n - 1 } else { n };

    for (i, (&w, &l)) in vertices.iter().zip(local.iter()).enumerate() {
        let v1 = i + 1;
        if w.x < x_min {
            x_min = w.x;
            x_min_i = v1;
        }
        if w.x > x_max {
            x_max = w.x;
            x_max_i = v1;
        }
        if i < avg_count {
            x_sum_local += l.x;
        }

        if w.y < y_min {
            y_min = w.y;
            y_min_i = v1;
        }
        if w.y > y_max {
            y_max = w.y;
            y_max_i = v1;
        }
        if i < avg_count {
            y_sum_local += l.y;
        }

        if w.z < z_min {
            z_min = w.z;
            z_min_i = v1;
        }
        if w.z > z_max {
            z_max = w.z;
            z_max_i = v1;
        }
        if i < avg_count {
            z_sum_local += l.z;
        }
    }

    let inv_n = 1.0 / (avg_count as f64);
    let mean_world = frame.to_world(Vec3::new(
        x_sum_local * inv_n,
        y_sum_local * inv_n,
        z_sum_local * inv_n,
    ));

    let x_range = Some(StatRange {
        min: x_min,
        min_vertex: x_min_i,
        max: x_max,
        max_vertex: x_max_i,
        average: mean_world.x,
    });
    let y_range = Some(StatRange {
        min: y_min,
        min_vertex: y_min_i,
        max: y_max,
        max_vertex: y_max_i,
        average: mean_world.y,
    });
    let z_range = Some(StatRange {
        min: z_min,
        min_vertex: z_min_i,
        max: z_max,
        max_vertex: z_max_i,
        average: mean_world.z,
    });

    let seg_count = if n < 2 {
        0
    } else if closed && !endpoints_equal {
        n
    } else {
        n - 1
    };

    let mut total_length_3d = 0.0;
    let mut horizontal_length_2d = 0.0;
    let mut vertical_length = 0.0;

    let mut g_min = f64::INFINITY;
    let mut g_min_i = 0usize;
    let mut g_max = f64::NEG_INFINITY;
    let mut g_max_i = 0usize;
    let mut g_sum = 0.0;
    let mut g_count = 0usize;

    let mut s_min = f64::INFINITY;
    let mut s_min_i = 0usize;
    let mut s_max = f64::NEG_INFINITY;
    let mut s_max_i = 0usize;
    let mut s_sum = 0.0;
    let mut s_count = 0usize;

    for i in 0..seg_count {
        let j = (i + 1) % n;
        let d = local[j] - local[i];
        let d2 = d.x.hypot(d.y);
        let d3 = d2.hypot(d.z);
        total_length_3d += d3;
        horizontal_length_2d += d2;
        vertical_length += d.z.abs();

        let v1 = i + 1;
        if d3 > DIST_EPS {
            if d3 < s_min {
                s_min = d3;
                s_min_i = v1;
            }
            if d3 > s_max {
                s_max = d3;
                s_max_i = v1;
            }
            s_sum += d3;
            s_count += 1;
        }

        if d2 > DIST_EPS {
            let grade = (d.z / d2) * 100.0;
            if grade < g_min {
                g_min = grade;
                g_min_i = v1;
            }
            if grade > g_max {
                g_max = grade;
                g_max_i = v1;
            }
            g_sum += grade;
            g_count += 1;
        }
    }

    let grade_percent = if g_count > 0 {
        Some(StatRange {
            min: g_min,
            min_vertex: g_min_i,
            max: g_max,
            max_vertex: g_max_i,
            average: g_sum / (g_count as f64),
        })
    } else {
        None
    };

    let segment_length = if s_count > 0 {
        Some(StatRange {
            min: s_min,
            min_vertex: s_min_i,
            max: s_max,
            max_vertex: s_max_i,
            average: s_sum / (s_count as f64),
        })
    } else {
        None
    };

    // Polygon metrics (Area Plan, Area View, Area in Plane, Weighted Centre) via Newell's method.
    let (area_plan_m2, area_view_m2, area_in_plane_m2, weighted_centre) = if effective_closed {
        let mut ring_local: Vec<Vec3> = Vec::with_capacity(n);
        for &lp in &local {
            let is_dup = ring_local
                .last()
                .is_some_and(|&prev| (lp - prev).length() <= DIST_EPS);
            if !is_dup {
                ring_local.push(lp);
            }
        }
        if ring_local.len() >= 2
            && (ring_local[ring_local.len() - 1] - ring_local[0]).length() <= DIST_EPS
        {
            ring_local.pop();
        }

        if ring_local.len() >= 3 {
            let m = ring_local.len();
            let mut nx = 0.0;
            let mut ny = 0.0;
            let mut nz = 0.0;
            for i in 0..m {
                let p = ring_local[i];
                let q = ring_local[(i + 1) % m];
                nx += p.y * q.z - p.z * q.y;
                ny += p.z * q.x - p.x * q.z;
                nz += p.x * q.y - p.y * q.x;
            }
            let area_vec = Vec3::new(0.5 * nx, 0.5 * ny, 0.5 * nz);
            let area_plan = area_vec.z.abs();
            let area_plane = area_vec.length();
            let area_view = view_direction.and_then(|vd| {
                let len = vd.length();
                if vd.is_finite() && len > DIST_EPS {
                    let u = vd.scale(1.0 / len);
                    Some(area_vec.dot(u).abs())
                } else {
                    None
                }
            });

            // Area-weighted centroid: 2D shoelace for (X, Y) + area-weighted triangle Z.
            let (_, centroid_2d) = shoelace_area_and_centroid(&ring_local, frame);
            let weighted = if let Some(c2) = centroid_2d {
                let mut z_num = 0.0;
                let mut w_den = 0.0;
                let p0 = ring_local[0];
                for i in 1..(m - 1) {
                    let a = ring_local[i] - p0;
                    let b = ring_local[i + 1] - p0;
                    let tri_w = a.x * b.y - a.y * b.x;
                    let tri_z = (p0.z + ring_local[i].z + ring_local[i + 1].z) / 3.0;
                    z_num += tri_z * tri_w;
                    w_den += tri_w;
                }
                let cz = if w_den.abs() > AREA_EPS {
                    frame.origin.z + z_num / w_den
                } else {
                    mean_world.z
                };
                Some(Vec3::new(c2.x, c2.y, cz))
            } else {
                Some(mean_world)
            };

            (Some(area_plan), area_view, Some(area_plane), weighted)
        } else {
            (None, None, None, None)
        }
    } else {
        (None, None, None, None)
    };

    let duplicates = detect_duplicate_vertices(vertices, &local, duplicate_tol_m, endpoints_equal);

    Ok(ElementStatistics {
        vertex_count: n,
        closed: effective_closed,
        x: x_range,
        y: y_range,
        z: z_range,
        grade_percent,
        segment_length,
        total_length_3d,
        horizontal_length_2d,
        vertical_length,
        area_plan_m2,
        area_view_m2,
        area_in_plane_m2,
        weighted_centre,
        duplicates,
    })
}

fn detect_duplicate_vertices(
    vertices: &[Vec3],
    local: &[Vec3],
    tol_m: f64,
    endpoints_equal: bool,
) -> Vec<DuplicateVertexEntry> {
    use std::collections::HashMap;

    let tol = if tol_m.is_finite() && tol_m >= 0.0 {
        tol_m
    } else {
        1e-3
    };
    let tol_sq = tol * tol;
    let cell = tol.max(1e-6);
    let inv_cell = 1.0 / cell;

    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::with_capacity(vertices.len());
    let mut out = Vec::new();
    let n = vertices.len();

    for (i, &lp) in local.iter().enumerate() {
        // Closing vertex identical to vertex #1 on a closed ring is structural, not a duplicate.
        let skip_closing_match = endpoints_equal && i + 1 == n && n >= 4;

        let cx = (lp.x * inv_cell).floor() as i64;
        let cy = (lp.y * inv_cell).floor() as i64;
        let cz = (lp.z * inv_cell).floor() as i64;

        let mut best_match: Option<(usize, f64)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&(cx + dx, cy + dy, cz + dz)) {
                        for &prev_idx in bucket {
                            if skip_closing_match && prev_idx == 0 {
                                continue;
                            }
                            let d = lp - local[prev_idx];
                            let d_sq = d.dot(d);
                            if d_sq <= tol_sq {
                                let dist = d_sq.sqrt();
                                let replace = match best_match {
                                    None => true,
                                    Some((best_i, best_d)) => {
                                        // Prefer consecutive match, else smallest distance.
                                        let cur_consec = prev_idx + 1 == i;
                                        let best_consec = best_i + 1 == i;
                                        (cur_consec && !best_consec)
                                            || (cur_consec == best_consec && dist < best_d)
                                    }
                                };
                                if replace {
                                    best_match = Some((prev_idx, dist));
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some((prev_idx, dist)) = best_match {
            out.push(DuplicateVertexEntry {
                vertex_index: i + 1,
                matches_vertex: prev_idx + 1,
                consecutive: prev_idx + 1 == i,
                distance_m: dist,
                position: vertices[i],
            });
        }

        grid.entry((cx, cy, cz)).or_default().push(i);
    }

    out
}

#[inline]
fn validate_finite(p: Vec3) -> Result<(), GeomError> {
    if !p.is_finite() {
        return Err(GeomError::NonFiniteCoordinate(p.x, p.y, p.z));
    }
    Ok(())
}
