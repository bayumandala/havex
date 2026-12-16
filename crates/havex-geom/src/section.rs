//! Exact `f64` cross-section slicer over `TinMesh` + `FlatBvh` (M5.1).
//!
//! Supports single straight lines and multi-segment polylines in full `f64` UTM coordinates
//! using local origin shifting (`LocalFrame`), iterative `FlatBvh::query_segment_2d` traversal,
//! explicit gap preservation, and aligned multi-seam thickness evaluation (`DEC-001`, `DEC-008`, `DEC-011`).

use crate::bvh::FlatBvh;
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::multi_seam::SEAM_ANOMALY_EPS;
use crate::predicates::barycentric_z;
use crate::tin::TinMesh;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Minimum valid segment length (meters) in a `SectionPolyline`.
const SECTION_SEG_LEN_EPS: f64 = 1e-12;

/// Minimum span length along chainage (meters) to keep a triangle intersection interval.
const SECTION_SPAN_EPS: f64 = 1e-11;

/// Maximum chainage gap (meters) treated as continuous across adjacent triangles or polyline bends.
const SECTION_GAP_EPS: f64 = 1e-7;

/// Elevation step threshold (meters) below which coincident endpoints are merged into a single sample.
const SECTION_Z_MERGE_EPS: f64 = 1e-9;

/// Validated 2D cross-section cut line (single segment or multi-segment polyline) in UTM `f64`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionPolyline {
    vertices: Vec<Vec2>,
    vertex_chainages: Vec<f64>,
    total_length: f64,
}

impl SectionPolyline {
    /// Construct a validated `SectionPolyline` from 2D UTM coordinates.
    ///
    /// Rejects fewer than 2 points, non-finite coordinates, or zero-length segments.
    pub fn new(vertices: Vec<Vec2>) -> Result<Self, GeomError> {
        if vertices.len() < 2 {
            return Err(GeomError::InvalidParameter(format!(
                "section polyline requires at least 2 vertices, got {}",
                vertices.len()
            )));
        }

        for &v in &vertices {
            if !v.is_finite() {
                return Err(GeomError::NonFiniteCoordinate(v.x, v.y, 0.0));
            }
        }

        let mut vertex_chainages = Vec::with_capacity(vertices.len());
        vertex_chainages.push(0.0);
        let mut cumulative = 0.0_f64;

        for (seg_idx, pair) in vertices.windows(2).enumerate() {
            let len = pair[0].distance(pair[1]);
            if !len.is_finite() || len <= SECTION_SEG_LEN_EPS {
                return Err(GeomError::InvalidParameter(format!(
                    "section polyline segment {seg_idx} has zero or degenerate length ({len})"
                )));
            }
            cumulative += len;
            vertex_chainages.push(cumulative);
        }

        Ok(Self {
            vertices,
            vertex_chainages,
            total_length: cumulative,
        })
    }

    /// Construct a single straight-line cross-section from `start` to `end`.
    pub fn from_line(start: Vec2, end: Vec2) -> Result<Self, GeomError> {
        Self::new(vec![start, end])
    }

    /// Construct a validated `SectionPolyline` from `[easting, northing]` pairs.
    pub fn from_arrays(points: &[[f64; 2]]) -> Result<Self, GeomError> {
        let vertices = points.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
        Self::new(vertices)
    }

    /// Ordered 2D UTM vertices of the cut line.
    #[inline]
    pub fn vertices(&self) -> &[Vec2] {
        &self.vertices
    }

    /// Cumulative horizontal chainage (meters) at each vertex.
    #[inline]
    pub fn vertex_chainages(&self) -> &[f64] {
        &self.vertex_chainages
    }

    /// Number of line segments (`vertices.len() - 1`).
    #[inline]
    pub fn segment_count(&self) -> usize {
        self.vertices.len().saturating_sub(1)
    }

    /// Total horizontal length of the cut line (meters).
    #[inline]
    pub fn total_length(&self) -> f64 {
        self.total_length
    }

    /// Evaluate the 2D UTM coordinate `(E, N)` at a given cumulative `chainage`.
    /// Returns `None` if `chainage` is non-finite or outside `[0.0, total_length]`.
    pub fn point_at_chainage(&self, chainage: f64) -> Option<Vec2> {
        if !chainage.is_finite() {
            return None;
        }
        if chainage < -SECTION_GAP_EPS || chainage > self.total_length + SECTION_GAP_EPS {
            return None;
        }
        let c = chainage.clamp(0.0, self.total_length);
        let idx = self
            .vertex_chainages
            .partition_point(|&vc| vc <= c)
            .saturating_sub(1)
            .min(self.segment_count().saturating_sub(1));

        let c0 = self.vertex_chainages[idx];
        let c1 = self.vertex_chainages[idx + 1];
        let span = c1 - c0;
        let t = if span > 0.0 {
            ((c - c0) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let a = self.vertices[idx];
        let b = self.vertices[idx + 1];
        Some(a + (b - a).scale(t))
    }

    /// Evaluate the 2D UTM coordinate `(E, N)` and unit forward tangent vector at `chainage`.
    ///
    /// Uses `LocalFrame` anchored at the segment start to preserve full `f64` precision on large
    /// UTM coordinates. Returns `None` if `chainage` is non-finite or outside `[0.0, total_length]`.
    pub fn point_and_tangent_at_chainage(&self, chainage: f64) -> Option<(Vec2, Vec2)> {
        if !chainage.is_finite() {
            return None;
        }
        if chainage < -SECTION_GAP_EPS || chainage > self.total_length + SECTION_GAP_EPS {
            return None;
        }
        let c = chainage.clamp(0.0, self.total_length);
        let idx = self
            .vertex_chainages
            .partition_point(|&vc| vc <= c)
            .saturating_sub(1)
            .min(self.segment_count().saturating_sub(1));

        let c0 = self.vertex_chainages[idx];
        let c1 = self.vertex_chainages[idx + 1];
        let span = c1 - c0;
        let t = if span > 0.0 {
            ((c - c0) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let a = self.vertices[idx];
        let b = self.vertices[idx + 1];
        let frame = LocalFrame::new(Vec3::new(a.x, a.y, 0.0));
        let local_dir = frame.to_local_2d(b);
        let len = local_dir.length();
        if !len.is_finite() || len <= SECTION_SEG_LEN_EPS {
            return None;
        }
        let tangent = local_dir.scale(1.0 / len);
        let point = frame.to_world_2d(local_dir.scale(t));
        Some((point, tangent))
    }
}

/// Single sampled point along a sliced 2D cross-section surface profile.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SectionSample {
    /// Cumulative horizontal distance from start of cut line (meters).
    pub chainage: f64,
    /// UTM Easting (meters).
    pub easting: f64,
    /// UTM Northing (meters).
    pub northing: f64,
    /// Interpolated elevation / RL (meters).
    pub z: f64,
}

impl SectionSample {
    /// Return the 3D UTM position `(Easting, Northing, Z)`.
    #[inline]
    pub const fn position(&self) -> Vec3 {
        Vec3::new(self.easting, self.northing, self.z)
    }
}

/// One continuous, gap-free segment of a sliced surface profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionProfileSegment {
    pub samples: Vec<SectionSample>,
}

impl SectionProfileSegment {
    /// Starting chainage of this continuous segment.
    #[inline]
    pub fn start_chainage(&self) -> f64 {
        self.samples.first().map_or(0.0, |s| s.chainage)
    }

    /// Ending chainage of this continuous segment.
    #[inline]
    pub fn end_chainage(&self) -> f64 {
        self.samples.last().map_or(0.0, |s| s.chainage)
    }

    /// Horizontal span covered by this segment (meters).
    #[inline]
    pub fn length_2d(&self) -> f64 {
        (self.end_chainage() - self.start_chainage()).max(0.0)
    }

    /// Linearly interpolate elevation `Z` at `chainage` within this continuous segment.
    pub fn elevation_at(&self, chainage: f64) -> Option<f64> {
        if self.samples.len() < 2 || !chainage.is_finite() {
            return None;
        }
        let c_start = self.start_chainage();
        let c_end = self.end_chainage();
        if chainage < c_start - SECTION_GAP_EPS || chainage > c_end + SECTION_GAP_EPS {
            return None;
        }
        let c = chainage.clamp(c_start, c_end);
        let idx = self
            .samples
            .partition_point(|s| s.chainage <= c)
            .saturating_sub(1)
            .min(self.samples.len() - 2);

        let s0 = self.samples[idx];
        let s1 = self.samples[idx + 1];
        let dc = s1.chainage - s0.chainage;
        if dc <= SECTION_SPAN_EPS {
            Some(s0.z)
        } else {
            let t = ((c - s0.chainage) / dc).clamp(0.0, 1.0);
            Some(s0.z + t * (s1.z - s0.z))
        }
    }
}

/// Borrowed surface input for slicing one or more TIN surfaces simultaneously.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceSectionInput<'a> {
    pub name: &'a str,
    pub mesh: &'a TinMesh,
    pub bvh: &'a FlatBvh,
}

/// Sliced cross-section profile of a single `TinMesh` along a `SectionPolyline`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSectionProfile {
    pub name: String,
    /// Disjoint continuous profile segments (explicitly split across gaps).
    pub segments: Vec<SectionProfileSegment>,
    /// Total horizontal chainage covered by this surface (meters).
    pub total_covered_length_m: f64,
    pub z_min: Option<f64>,
    pub z_max: Option<f64>,
}

impl SurfaceSectionProfile {
    /// Returns `true` if the cut line did not intersect this surface.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Evaluate elevation `Z` at `chainage`, returning `None` inside gaps.
    pub fn elevation_at(&self, chainage: f64) -> Option<f64> {
        if !chainage.is_finite() {
            return None;
        }
        for seg in &self.segments {
            if chainage < seg.start_chainage() - SECTION_GAP_EPS {
                return None;
            }
            if let Some(z) = seg.elevation_at(chainage) {
                return Some(z);
            }
        }
        None
    }
}

/// Borrowed seam definition (ordered top-to-bottom stratigraphically) for section slicing.
#[derive(Debug, Clone, Copy)]
pub struct SeamSectionSpec<'a> {
    pub name: &'a str,
    pub roof: &'a TinMesh,
    pub roof_bvh: &'a FlatBvh,
    pub floor: &'a TinMesh,
    pub floor_bvh: &'a FlatBvh,
}

/// Single aligned sample along an evaluated coal seam cross-section interval.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeamSectionSample {
    pub chainage: f64,
    pub easting: f64,
    pub northing: f64,
    /// Clamped effective roof elevation (meters).
    pub z_roof: f64,
    /// Clamped effective floor elevation (meters), guaranteed `<= z_roof`.
    pub z_floor: f64,
    /// Effective vertical seam thickness `max(z_roof - z_floor, 0.0)` (meters).
    pub thickness: f64,
    /// `true` when raw/clamped floor exceeded roof (`DEC-008` inverted seam).
    pub is_inverted: bool,
}

/// Continuous gap-free coal seam polygon interval along a cross-section line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeamSectionInterval {
    pub samples: Vec<SeamSectionSample>,
}

impl SeamSectionInterval {
    #[inline]
    pub fn start_chainage(&self) -> f64 {
        self.samples.first().map_or(0.0, |s| s.chainage)
    }

    #[inline]
    pub fn end_chainage(&self) -> f64 {
        self.samples.last().map_or(0.0, |s| s.chainage)
    }

    #[inline]
    pub fn length_2d(&self) -> f64 {
        (self.end_chainage() - self.start_chainage()).max(0.0)
    }
}

/// Evaluated coal seam thickness & polygon profile along a cross-section line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeamSectionProfile {
    pub name: String,
    pub intervals: Vec<SeamSectionInterval>,
    pub covered_length_m: f64,
    /// Exact trapezoidal cross-sectional area `integral(thickness dc)` in `m^2`.
    pub cross_sectional_area_m2: f64,
    pub min_thickness_m: f64,
    pub max_thickness_m: f64,
    pub mean_thickness_m: f64,
    /// Total chainage length where seam was inverted (`z_floor > z_roof`, clamped to `0.0`).
    pub inverted_length_m: f64,
    /// Total chainage length where seam was clamped against an overlying seam (`DEC-008`).
    pub overlap_clamped_length_m: f64,
}

/// Combined multi-surface + multi-seam cross-section result ready for 2D rendering (M5.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSeamSectionResult {
    pub line: SectionPolyline,
    pub topo: Option<SurfaceSectionProfile>,
    pub pit_base: Option<SurfaceSectionProfile>,
    pub seam_roofs: Vec<SurfaceSectionProfile>,
    pub seam_floors: Vec<SurfaceSectionProfile>,
    pub seams: Vec<SeamSectionProfile>,
}

/// Elementary linear span produced by intersecting one cut-line segment with one TIN triangle.
#[derive(Debug, Clone, Copy)]
struct TriSpan {
    c0: f64,
    c1: f64,
    p0: Vec2,
    p1: Vec2,
    z0: f64,
    z1: f64,
    tri_idx: u32,
}

/// Slice a single `TinMesh` using its prebuilt `FlatBvh` along `line`.
///
/// Uses local origin shifting (`LocalFrame`) per polyline segment, iterative BVH traversal,
/// and exact 2D Cyrus-Beck triangle clipping to handle interior crossings, vertex hits,
/// coplanar triangle edges, multi-segment bends, and gaps without false bridging.
pub fn slice_surface_with_bvh(
    name: &str,
    mesh: &TinMesh,
    bvh: &FlatBvh,
    line: &SectionPolyline,
) -> SurfaceSectionProfile {
    if mesh.triangles.is_empty() || bvh.is_empty() {
        return SurfaceSectionProfile {
            name: name.to_string(),
            segments: Vec::new(),
            total_covered_length_m: 0.0,
            z_min: None,
            z_max: None,
        };
    }

    let mut candidates: Vec<u32> = Vec::new();
    let mut all_spans: Vec<TriSpan> = Vec::new();

    for seg_idx in 0..line.segment_count() {
        let a = line.vertices[seg_idx];
        let b = line.vertices[seg_idx + 1];
        let seg_c0 = line.vertex_chainages[seg_idx];
        let seg_len = line.vertex_chainages[seg_idx + 1] - seg_c0;
        let dir = b - a;
        let frame = LocalFrame::new(Vec3::new(a.x, a.y, 0.0));

        candidates.clear();
        bvh.query_segment_2d(a, b, &mut candidates);
        if candidates.is_empty() {
            continue;
        }

        let mut seg_spans: Vec<TriSpan> = Vec::with_capacity(candidates.len());
        for &tri_idx in &candidates {
            let Some(&[i0, i1, i2]) = mesh.triangles.get(tri_idx as usize) else {
                continue;
            };
            let (Some(v0), Some(v1), Some(v2)) = (
                mesh.vertex_vec3(i0),
                mesh.vertex_vec3(i1),
                mesh.vertex_vec3(i2),
            ) else {
                continue;
            };

            if let Some((t0, t1)) = clip_segment_to_triangle_2d_local(dir, v0, v1, v2, frame) {
                let span_len = (t1 - t0) * seg_len;
                if span_len <= SECTION_SPAN_EPS {
                    continue;
                }
                let p0 = a + dir.scale(t0);
                let p1 = a + dir.scale(t1);
                let (Some(z0), Some(z1)) = (
                    barycentric_z(p0, v0, v1, v2, frame),
                    barycentric_z(p1, v0, v1, v2, frame),
                ) else {
                    continue;
                };
                seg_spans.push(TriSpan {
                    c0: seg_c0 + t0 * seg_len,
                    c1: seg_c0 + t1 * seg_len,
                    p0,
                    p1,
                    z0,
                    z1,
                    tri_idx,
                });
            }
        }

        // Deterministic ordering: earliest chainage first, then longest span, then smallest triangle index.
        seg_spans.sort_by(|x, y| {
            x.c0.total_cmp(&y.c0)
                .then_with(|| y.c1.total_cmp(&x.c1))
                .then_with(|| x.tri_idx.cmp(&y.tri_idx))
        });

        all_spans.extend(seg_spans);
    }

    build_surface_profile_from_spans(name, &all_spans)
}

/// Slice multiple `TinMesh` surfaces simultaneously along `line`.
pub fn slice_surfaces(
    surfaces: &[SurfaceSectionInput<'_>],
    line: &SectionPolyline,
) -> Vec<SurfaceSectionProfile> {
    surfaces
        .iter()
        .map(|s| slice_surface_with_bvh(s.name, s.mesh, s.bvh, line))
        .collect()
}

/// Slice Topo (optional), Pit Base (optional), and ordered Multi-Seam Roof/Floor surfaces,
/// then evaluate aligned clamped seam thickness profiles (`DEC-008`).
pub fn slice_multi_seam_section(
    line: &SectionPolyline,
    topo: Option<(&str, &TinMesh, &FlatBvh)>,
    pit_base: Option<(&str, &TinMesh, &FlatBvh)>,
    seams: &[SeamSectionSpec<'_>],
) -> MultiSeamSectionResult {
    let topo_profile = topo.map(|(name, mesh, bvh)| slice_surface_with_bvh(name, mesh, bvh, line));
    let pit_base_profile =
        pit_base.map(|(name, mesh, bvh)| slice_surface_with_bvh(name, mesh, bvh, line));

    let mut seam_roofs = Vec::with_capacity(seams.len());
    let mut seam_floors = Vec::with_capacity(seams.len());
    for seam in seams {
        let roof_name = format!("{} (Roof)", seam.name);
        let floor_name = format!("{} (Floor)", seam.name);
        seam_roofs.push(slice_surface_with_bvh(
            &roof_name,
            seam.roof,
            seam.roof_bvh,
            line,
        ));
        seam_floors.push(slice_surface_with_bvh(
            &floor_name,
            seam.floor,
            seam.floor_bvh,
            line,
        ));
    }

    let seam_refs: Vec<(&str, &SurfaceSectionProfile, &SurfaceSectionProfile)> = seams
        .iter()
        .enumerate()
        .map(|(i, s)| (s.name, &seam_roofs[i], &seam_floors[i]))
        .collect();

    let seam_profiles = evaluate_seam_sections(
        line,
        topo_profile.as_ref(),
        pit_base_profile.as_ref(),
        &seam_refs,
    );

    MultiSeamSectionResult {
        line: line.clone(),
        topo: topo_profile,
        pit_base: pit_base_profile,
        seam_roofs,
        seam_floors,
        seams: seam_profiles,
    }
}

/// Evaluate aligned multi-seam thickness profiles from pre-sliced surface profiles.
///
/// Enforces:
/// - Automatic elevation clamping against `topo` (upper) and `pit_base` (lower) where present.
/// - Stratigraphic top-to-bottom ceiling clamping to prevent vertical overlap double-counting (`DEC-008`).
/// - Inverted seam clamping (`z_floor > z_roof` -> thickness `0.0`, `is_inverted = true`, `DEC-008`).
pub fn evaluate_seam_sections(
    line: &SectionPolyline,
    topo: Option<&SurfaceSectionProfile>,
    pit_base: Option<&SurfaceSectionProfile>,
    seam_profiles: &[(&str, &SurfaceSectionProfile, &SurfaceSectionProfile)],
) -> Vec<SeamSectionProfile> {
    let mut results = Vec::with_capacity(seam_profiles.len());
    // Running upper ceiling from previously evaluated overlying seams (piecewise-linear segments).
    let mut prev_seams_ceiling: Vec<SectionProfileSegment> = Vec::new();

    for &(seam_name, roof, floor) in seam_profiles {
        let ceiling_profile = if prev_seams_ceiling.is_empty() {
            None
        } else {
            Some(SurfaceSectionProfile {
                name: String::new(),
                segments: prev_seams_ceiling.clone(),
                total_covered_length_m: 0.0,
                z_min: None,
                z_max: None,
            })
        };

        let seam_res = evaluate_single_seam_section(
            seam_name,
            line,
            roof,
            floor,
            topo,
            pit_base,
            ceiling_profile.as_ref(),
        );

        // Update running ceiling with this seam's effective floor for subsequent underlying seams.
        prev_seams_ceiling = merge_ceiling_segments(&prev_seams_ceiling, &seam_res.intervals, line);
        results.push(seam_res);
    }

    results
}

/// Clip segment `[0, dir]` (in `LocalFrame` anchored at segment start) against triangle `(v0, v1, v2)`.
///
/// Uses exact 2D Cyrus-Beck half-plane clipping with scale-invariant parallel tolerance so
/// coplanar/collinear edges and vertex contacts are handled cleanly without precision loss.
fn clip_segment_to_triangle_2d_local(
    dir: Vec2,
    v0: Vec3,
    v1: Vec3,
    v2: Vec3,
    frame: LocalFrame,
) -> Option<(f64, f64)> {
    let a = frame.to_local_2d(v0.xy());
    let b = frame.to_local_2d(v1.xy());
    let c = frame.to_local_2d(v2.xy());

    let area2 = (b - a).cross(c - a);
    if !area2.is_finite() || area2.abs() <= 1e-24 {
        return None;
    }

    // Ensure CCW winding for half-plane sign convention.
    let edges = if area2 > 0.0 {
        [(a, b), (b, c), (c, a)]
    } else {
        [(a, c), (c, b), (b, a)]
    };

    let dir_len = dir.length();
    if dir_len <= SECTION_SEG_LEN_EPS {
        return None;
    }

    let mut t_min = 0.0_f64;
    let mut t_max = 1.0_f64;

    for (p, q) in edges {
        let e = q - p;
        let edge_len = e.length();
        if edge_len <= 1e-15 {
            return None;
        }
        // Inside half-plane condition: cross(e, t*dir - p) >= 0  <=>  den * t >= num
        let den = e.cross(dir);
        let num = e.cross(p);
        let scale_eps = 1e-12 * edge_len * dir_len;

        if den.abs() <= scale_eps {
            // Segment is parallel to edge (p, q): check if origin (t = 0) lies outside half-plane.
            // cross(e, -p) = -num.
            if -num < -scale_eps {
                return None;
            }
        } else {
            let t = num / den;
            if den > 0.0 {
                if t > t_min {
                    t_min = t;
                }
            } else if t < t_max {
                t_max = t;
            }
            if t_min > t_max + 1e-12 {
                return None;
            }
        }
    }

    let t0 = t_min.clamp(0.0, 1.0);
    let t1 = t_max.clamp(0.0, 1.0);
    if t1 > t0 {
        Some((t0, t1))
    } else {
        None
    }
}

/// Stitch ordered triangle spans into gap-preserving `SectionProfileSegment`s.
fn build_surface_profile_from_spans(name: &str, spans: &[TriSpan]) -> SurfaceSectionProfile {
    let mut segments: Vec<SectionProfileSegment> = Vec::new();
    let mut current: Vec<SectionSample> = Vec::new();

    for &span in spans {
        if let Some(&last) = current.last() {
            if span.c1 <= last.chainage + SECTION_SPAN_EPS {
                // Fully covered by previous span (e.g. collinear shared edge duplicate).
                continue;
            }

            if span.c0 > last.chainage + SECTION_GAP_EPS {
                // Explicit gap: flush current continuous segment and start a new one.
                if current.len() >= 2 {
                    segments.push(SectionProfileSegment {
                        samples: std::mem::take(&mut current),
                    });
                } else {
                    current.clear();
                }
                current.push(SectionSample {
                    chainage: span.c0,
                    easting: span.p0.x,
                    northing: span.p0.y,
                    z: span.z0,
                });
                current.push(SectionSample {
                    chainage: span.c1,
                    easting: span.p1.x,
                    northing: span.p1.y,
                    z: span.z1,
                });
            } else if span.c0 < last.chainage - SECTION_SPAN_EPS {
                // Slight numerical overlap: clip entry point to `last.chainage` to keep monotonicity.
                let dc = span.c1 - span.c0;
                let t = ((last.chainage - span.c0) / dc).clamp(0.0, 1.0);
                let z_entry = span.z0 + t * (span.z1 - span.z0);
                if (z_entry - last.z).abs() > SECTION_Z_MERGE_EPS {
                    let p_entry = span.p0 + (span.p1 - span.p0).scale(t);
                    current.push(SectionSample {
                        chainage: last.chainage,
                        easting: p_entry.x,
                        northing: p_entry.y,
                        z: z_entry,
                    });
                }
                current.push(SectionSample {
                    chainage: span.c1,
                    easting: span.p1.x,
                    northing: span.p1.y,
                    z: span.z1,
                });
            } else {
                // Adjacent span (within `SECTION_GAP_EPS`).
                if (span.z0 - last.z).abs() > SECTION_Z_MERGE_EPS {
                    current.push(SectionSample {
                        chainage: span.c0.max(last.chainage),
                        easting: span.p0.x,
                        northing: span.p0.y,
                        z: span.z0,
                    });
                }
                current.push(SectionSample {
                    chainage: span.c1,
                    easting: span.p1.x,
                    northing: span.p1.y,
                    z: span.z1,
                });
            }
        } else {
            current.push(SectionSample {
                chainage: span.c0,
                easting: span.p0.x,
                northing: span.p0.y,
                z: span.z0,
            });
            current.push(SectionSample {
                chainage: span.c1,
                easting: span.p1.x,
                northing: span.p1.y,
                z: span.z1,
            });
        }
    }

    if current.len() >= 2 {
        segments.push(SectionProfileSegment { samples: current });
    }

    let mut total_covered = 0.0_f64;
    let mut z_min: Option<f64> = None;
    let mut z_max: Option<f64> = None;

    for seg in &segments {
        total_covered += seg.length_2d();
        for s in &seg.samples {
            z_min = Some(z_min.map_or(s.z, |cur| cur.min(s.z)));
            z_max = Some(z_max.map_or(s.z, |cur| cur.max(s.z)));
        }
    }

    SurfaceSectionProfile {
        name: name.to_string(),
        segments,
        total_covered_length_m: total_covered,
        z_min,
        z_max,
    }
}

/// Evaluate a single seam's aligned thickness intervals along `line`.
fn evaluate_single_seam_section(
    name: &str,
    line: &SectionPolyline,
    roof: &SurfaceSectionProfile,
    floor: &SurfaceSectionProfile,
    topo: Option<&SurfaceSectionProfile>,
    pit_base: Option<&SurfaceSectionProfile>,
    ceiling: Option<&SurfaceSectionProfile>,
) -> SeamSectionProfile {
    let mut intervals: Vec<SeamSectionInterval> = Vec::new();
    let mut covered_length_m = 0.0_f64;
    let mut area_m2 = 0.0_f64;
    let mut min_thick = f64::INFINITY;
    let mut max_thick = 0.0_f64;
    let mut inverted_length_m = 0.0_f64;
    let mut overlap_clamped_length_m = 0.0_f64;

    // Pairwise overlap of continuous roof & floor segments.
    for r_seg in &roof.segments {
        let r0 = r_seg.start_chainage();
        let r1 = r_seg.end_chainage();
        for f_seg in &floor.segments {
            let f0 = f_seg.start_chainage();
            let f1 = f_seg.end_chainage();
            let c_start = r0.max(f0);
            let c_end = r1.min(f1);
            if c_end - c_start <= SECTION_SPAN_EPS {
                continue;
            }

            // Collect all breakpoints within [c_start, c_end] from all participating profiles.
            let mut breaks = Vec::new();
            breaks.push(c_start);
            breaks.push(c_end);
            collect_segment_breaks(&r_seg.samples, c_start, c_end, &mut breaks);
            collect_segment_breaks(&f_seg.samples, c_start, c_end, &mut breaks);
            if let Some(p) = topo {
                collect_profile_breaks(p, c_start, c_end, &mut breaks);
            }
            if let Some(p) = pit_base {
                collect_profile_breaks(p, c_start, c_end, &mut breaks);
            }
            if let Some(p) = ceiling {
                collect_profile_breaks(p, c_start, c_end, &mut breaks);
            }
            sort_and_dedup_chainages(&mut breaks);

            let mut interval_samples: Vec<SeamSectionSample> = Vec::new();

            for pair in breaks.windows(2) {
                let a = pair[0];
                let b = pair[1];
                if b - a <= SECTION_SPAN_EPS {
                    continue;
                }
                let mid = 0.5 * (a + b);

                let (Some(ra), Some(rb), Some(fa), Some(fb)) = (
                    r_seg.elevation_at(a),
                    r_seg.elevation_at(b),
                    f_seg.elevation_at(a),
                    f_seg.elevation_at(b),
                ) else {
                    continue;
                };

                // Optional linear bounds on [a, b] (present only if active at midpoint).
                let topo_lin = topo.and_then(|p| eval_linear_on_subinterval(p, a, b, mid));
                let base_lin = pit_base.and_then(|p| eval_linear_on_subinterval(p, a, b, mid));
                let ceil_lin = ceiling.and_then(|p| eval_linear_on_subinterval(p, a, b, mid));

                // Find exact internal linear crossing chainages inside (a, b).
                let mut sub_pts = [0.0_f64; 14];
                let mut sub_len = 0usize;
                sub_pts[sub_len] = a;
                sub_len += 1;
                sub_pts[sub_len] = b;
                sub_len += 1;

                let mut push_crossing = |c_opt: Option<f64>| {
                    if let Some(c) = c_opt {
                        if c > a + SECTION_SPAN_EPS
                            && c < b - SECTION_SPAN_EPS
                            && sub_len < sub_pts.len()
                        {
                            sub_pts[sub_len] = c;
                            sub_len += 1;
                        }
                    }
                };

                push_crossing(linear_crossing(a, b, ra, rb, fa, fb));
                if let Some((ta, tb)) = topo_lin {
                    push_crossing(linear_crossing(a, b, ra, rb, ta, tb));
                    push_crossing(linear_crossing(a, b, fa, fb, ta, tb));
                }
                if let Some((ba, bb)) = base_lin {
                    push_crossing(linear_crossing(a, b, ra, rb, ba, bb));
                    push_crossing(linear_crossing(a, b, fa, fb, ba, bb));
                }
                if let Some((ua, ub)) = ceil_lin {
                    push_crossing(linear_crossing(a, b, ra, rb, ua, ub));
                    push_crossing(linear_crossing(a, b, fa, fb, ua, ub));
                }
                if let (Some((ta, tb)), Some((ba, bb))) = (topo_lin, base_lin) {
                    push_crossing(linear_crossing(a, b, ta, tb, ba, bb));
                }
                if let (Some((ta, tb)), Some((ua, ub))) = (topo_lin, ceil_lin) {
                    push_crossing(linear_crossing(a, b, ta, tb, ua, ub));
                }
                if let (Some((ba, bb)), Some((ua, ub))) = (base_lin, ceil_lin) {
                    push_crossing(linear_crossing(a, b, ba, bb, ua, ub));
                }

                sub_pts[..sub_len].sort_by(f64::total_cmp);

                let dc_parent = b - a;
                let interp = |v0: f64, v1: f64, c: f64| -> f64 {
                    let t = ((c - a) / dc_parent).clamp(0.0, 1.0);
                    v0 + t * (v1 - v0)
                };

                for w in sub_pts[..sub_len].windows(2) {
                    let s0 = w[0];
                    let s1 = w[1];
                    let ds = s1 - s0;
                    if ds <= SECTION_SPAN_EPS {
                        continue;
                    }
                    let sm = 0.5 * (s0 + s1);

                    let eval_at = |c: f64| -> EvalSeamPoint {
                        let zr = interp(ra, rb, c);
                        let zf = interp(fa, fb, c);
                        let zt = topo_lin.map(|(v0, v1)| interp(v0, v1, c));
                        let zb = base_lin.map(|(v0, v1)| interp(v0, v1, c));
                        let zu = ceil_lin.map(|(v0, v1)| interp(v0, v1, c));
                        clamp_seam_elevation(zr, zf, zt, zb, zu)
                    };

                    let e0 = eval_at(s0);
                    let e1 = eval_at(s1);
                    let em = eval_at(sm);

                    covered_length_m += ds;
                    area_m2 += 0.5 * (e0.thickness + e1.thickness) * ds;
                    min_thick = min_thick.min(e0.thickness).min(e1.thickness);
                    max_thick = max_thick.max(e0.thickness).max(e1.thickness);
                    if em.is_inverted {
                        inverted_length_m += ds;
                    }
                    if em.overlap_clamped {
                        overlap_clamped_length_m += ds;
                    }

                    let Some(p0) = line.point_at_chainage(s0) else {
                        continue;
                    };
                    let Some(p1) = line.point_at_chainage(s1) else {
                        continue;
                    };

                    push_seam_sample(
                        &mut interval_samples,
                        SeamSectionSample {
                            chainage: s0,
                            easting: p0.x,
                            northing: p0.y,
                            z_roof: e0.z_roof,
                            z_floor: e0.z_floor,
                            thickness: e0.thickness,
                            is_inverted: em.is_inverted,
                        },
                    );
                    push_seam_sample(
                        &mut interval_samples,
                        SeamSectionSample {
                            chainage: s1,
                            easting: p1.x,
                            northing: p1.y,
                            z_roof: e1.z_roof,
                            z_floor: e1.z_floor,
                            thickness: e1.thickness,
                            is_inverted: em.is_inverted,
                        },
                    );
                }
            }

            if interval_samples.len() >= 2 {
                intervals.push(SeamSectionInterval {
                    samples: interval_samples,
                });
            }
        }
    }

    let (min_thickness_m, mean_thickness_m) = if covered_length_m > SECTION_SPAN_EPS {
        (min_thick, area_m2 / covered_length_m)
    } else {
        (0.0, 0.0)
    };

    SeamSectionProfile {
        name: name.to_string(),
        intervals,
        covered_length_m,
        cross_sectional_area_m2: area_m2,
        min_thickness_m,
        max_thickness_m: max_thick,
        mean_thickness_m,
        inverted_length_m,
        overlap_clamped_length_m,
    }
}

#[derive(Debug, Clone, Copy)]
struct EvalSeamPoint {
    z_roof: f64,
    z_floor: f64,
    thickness: f64,
    is_inverted: bool,
    overlap_clamped: bool,
}

/// Apply `[pit_base, topo]` clamping, overlying-seam ceiling clamping, and inverted-seam clamping (`DEC-008`).
#[inline]
fn clamp_seam_elevation(
    z_roof: f64,
    z_floor: f64,
    z_topo: Option<f64>,
    z_base: Option<f64>,
    z_ceiling: Option<f64>,
) -> EvalSeamPoint {
    let mut r = z_roof;
    let mut f = z_floor;

    if let Some(zb) = z_base {
        r = r.max(zb);
        f = f.max(zb);
    }
    if let Some(zt) = z_topo {
        r = r.min(zt);
        f = f.min(zt);
    }

    let mut overlap_clamped = false;
    if let Some(zu) = z_ceiling {
        if r > zu + SEAM_ANOMALY_EPS || f > zu + SEAM_ANOMALY_EPS {
            overlap_clamped = true;
        }
        r = r.min(zu);
        f = f.min(zu);
    }

    let is_inverted = f > r + SEAM_ANOMALY_EPS;
    if is_inverted || f > r {
        // Clamp thickness to 0.0 and collapse floor to roof so 2D polygons never self-intersect.
        EvalSeamPoint {
            z_roof: r,
            z_floor: r,
            thickness: 0.0,
            is_inverted,
            overlap_clamped,
        }
    } else {
        EvalSeamPoint {
            z_roof: r,
            z_floor: f,
            thickness: (r - f).max(0.0),
            is_inverted: false,
            overlap_clamped,
        }
    }
}

fn push_seam_sample(samples: &mut Vec<SeamSectionSample>, next: SeamSectionSample) {
    if let Some(last) = samples.last_mut() {
        if (next.chainage - last.chainage).abs() <= SECTION_SPAN_EPS
            && (next.z_roof - last.z_roof).abs() <= SECTION_Z_MERGE_EPS
            && (next.z_floor - last.z_floor).abs() <= SECTION_Z_MERGE_EPS
        {
            last.is_inverted |= next.is_inverted;
            return;
        }
    }
    samples.push(next);
}

/// Evaluate a surface profile linearly over `[a, b]` if it covers the sub-interval.
fn eval_linear_on_subinterval(
    profile: &SurfaceSectionProfile,
    a: f64,
    b: f64,
    mid: f64,
) -> Option<(f64, f64)> {
    // Check midpoint first to guarantee the segment spans the interior (not just touching an endpoint).
    profile.elevation_at(mid)?;
    let za = profile.elevation_at(a)?;
    let zb = profile.elevation_at(b)?;
    Some((za, zb))
}

/// Find chainage `c` in `(a, b)` where linear functions `f(c)` and `g(c)` intersect.
#[inline]
fn linear_crossing(a: f64, b: f64, fa: f64, fb: f64, ga: f64, gb: f64) -> Option<f64> {
    let d0 = fa - ga;
    let d1 = fb - gb;
    if (d0 > 0.0 && d1 < 0.0) || (d0 < 0.0 && d1 > 0.0) {
        let denom = d0 - d1;
        if denom.abs() > 1e-18 {
            let t = (d0 / denom).clamp(0.0, 1.0);
            return Some(a + t * (b - a));
        }
    }
    None
}

fn collect_segment_breaks(samples: &[SectionSample], c_start: f64, c_end: f64, out: &mut Vec<f64>) {
    for s in samples {
        if s.chainage > c_start + SECTION_SPAN_EPS && s.chainage < c_end - SECTION_SPAN_EPS {
            out.push(s.chainage);
        }
    }
}

fn collect_profile_breaks(
    profile: &SurfaceSectionProfile,
    c_start: f64,
    c_end: f64,
    out: &mut Vec<f64>,
) {
    for seg in &profile.segments {
        if seg.end_chainage() < c_start - SECTION_GAP_EPS
            || seg.start_chainage() > c_end + SECTION_GAP_EPS
        {
            continue;
        }
        collect_segment_breaks(&seg.samples, c_start, c_end, out);
    }
}

fn sort_and_dedup_chainages(breaks: &mut Vec<f64>) {
    breaks.sort_by(f64::total_cmp);
    let mut write = 0usize;
    for read in 0..breaks.len() {
        let c = breaks[read];
        if write == 0 || (c - breaks[write - 1]).abs() > SECTION_SPAN_EPS {
            breaks[write] = c;
            write += 1;
        }
    }
    breaks.truncate(write);
}

/// Merge a newly evaluated seam's effective floor into the running overlying-seam ceiling profile.
fn merge_ceiling_segments(
    prev: &[SectionProfileSegment],
    new_intervals: &[SeamSectionInterval],
    line: &SectionPolyline,
) -> Vec<SectionProfileSegment> {
    if new_intervals.is_empty() {
        return prev.to_vec();
    }

    let new_segs: Vec<SectionProfileSegment> = new_intervals
        .iter()
        .map(|iv| SectionProfileSegment {
            samples: iv
                .samples
                .iter()
                .map(|s| SectionSample {
                    chainage: s.chainage,
                    easting: s.easting,
                    northing: s.northing,
                    z: s.z_floor,
                })
                .collect(),
        })
        .collect();

    if prev.is_empty() {
        return new_segs;
    }

    let prev_profile = SurfaceSectionProfile {
        name: String::new(),
        segments: prev.to_vec(),
        total_covered_length_m: 0.0,
        z_min: None,
        z_max: None,
    };
    let new_profile = SurfaceSectionProfile {
        name: String::new(),
        segments: new_segs,
        total_covered_length_m: 0.0,
        z_min: None,
        z_max: None,
    };

    let mut breaks = Vec::new();
    for seg in prev_profile.segments.iter().chain(&new_profile.segments) {
        for s in &seg.samples {
            breaks.push(s.chainage);
        }
    }
    sort_and_dedup_chainages(&mut breaks);

    let mut merged: Vec<SectionProfileSegment> = Vec::new();
    let mut current: Vec<SectionSample> = Vec::new();

    for pair in breaks.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if b - a <= SECTION_SPAN_EPS {
            continue;
        }
        let mid = 0.5 * (a + b);
        let p_lin = eval_linear_on_subinterval(&prev_profile, a, b, mid);
        let n_lin = eval_linear_on_subinterval(&new_profile, a, b, mid);

        let mut sub_spans: [(f64, f64, f64, f64); 2] = [(0.0, 0.0, 0.0, 0.0); 2];
        let sub_count = match (p_lin, n_lin) {
            (Some((pa, pb)), Some((na, nb))) => {
                if let Some(cx) = linear_crossing(a, b, pa, pb, na, nb) {
                    if cx > a + SECTION_SPAN_EPS && cx < b - SECTION_SPAN_EPS {
                        let t = ((cx - a) / (b - a)).clamp(0.0, 1.0);
                        let zx = pa + t * (pb - pa);
                        sub_spans[0] = (a, cx, pa.min(na), zx);
                        sub_spans[1] = (cx, b, zx, pb.min(nb));
                        2
                    } else {
                        sub_spans[0] = (a, b, pa.min(na), pb.min(nb));
                        1
                    }
                } else {
                    sub_spans[0] = (a, b, pa.min(na), pb.min(nb));
                    1
                }
            }
            (Some((za, zb)), None) | (None, Some((za, zb))) => {
                sub_spans[0] = (a, b, za, zb);
                1
            }
            (None, None) => {
                if current.len() >= 2 {
                    merged.push(SectionProfileSegment {
                        samples: std::mem::take(&mut current),
                    });
                } else {
                    current.clear();
                }
                continue;
            }
        };

        for &(sa, sb, za, zb) in &sub_spans[..sub_count] {
            let (Some(p0), Some(p1)) = (line.point_at_chainage(sa), line.point_at_chainage(sb))
            else {
                continue;
            };

            if let Some(&last) = current.last() {
                if sa > last.chainage + SECTION_GAP_EPS {
                    if current.len() >= 2 {
                        merged.push(SectionProfileSegment {
                            samples: std::mem::take(&mut current),
                        });
                    } else {
                        current.clear();
                    }
                    current.push(SectionSample {
                        chainage: sa,
                        easting: p0.x,
                        northing: p0.y,
                        z: za,
                    });
                } else if (za - last.z).abs() > SECTION_Z_MERGE_EPS {
                    current.push(SectionSample {
                        chainage: sa,
                        easting: p0.x,
                        northing: p0.y,
                        z: za,
                    });
                }
            } else {
                current.push(SectionSample {
                    chainage: sa,
                    easting: p0.x,
                    northing: p0.y,
                    z: za,
                });
            }

            current.push(SectionSample {
                chainage: sb,
                easting: p1.x,
                northing: p1.y,
                z: zb,
            });
        }
    }

    if current.len() >= 2 {
        merged.push(SectionProfileSegment { samples: current });
    }
    merged
}

/// Configuration for batch auto-generation of perpendicular cross-sections along a baseline (M6.2).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BatchSectionConfig {
    /// Distance between consecutive stations along the baseline (meters, must be `> 0`).
    pub interval_m: f64,
    /// Perpendicular corridor width to the left of baseline forward tangent (meters, `>= 0`).
    pub left_width_m: f64,
    /// Perpendicular corridor width to the right of baseline forward tangent (meters, `>= 0`).
    pub right_width_m: f64,
    /// Starting station offset along the baseline (meters, default `0.0`).
    pub start_station_m: f64,
    /// Whether to append a final section at `baseline.total_length()` when it is not an exact
    /// multiple of `interval_m`.
    pub include_end_station: bool,
}

impl BatchSectionConfig {
    /// Construct a symmetric corridor configuration (`left_width_m = right_width_m = total_width_m / 2`).
    pub fn symmetric(interval_m: f64, total_width_m: f64) -> Self {
        let half = 0.5 * total_width_m;
        Self {
            interval_m,
            left_width_m: half,
            right_width_m: half,
            start_station_m: 0.0,
            include_end_station: false,
        }
    }

    /// Construct an asymmetric corridor configuration with explicit left and right widths.
    pub fn new(interval_m: f64, left_width_m: f64, right_width_m: f64) -> Self {
        Self {
            interval_m,
            left_width_m,
            right_width_m,
            start_station_m: 0.0,
            include_end_station: false,
        }
    }

    /// Validate all numeric parameters.
    pub fn validate(&self, baseline_length: f64) -> Result<(), GeomError> {
        if !self.interval_m.is_finite() || self.interval_m <= SECTION_SEG_LEN_EPS {
            return Err(GeomError::InvalidParameter(format!(
                "batch section interval_m must be finite and > 0, got {}",
                self.interval_m
            )));
        }
        if !self.left_width_m.is_finite() || self.left_width_m < 0.0 {
            return Err(GeomError::InvalidParameter(format!(
                "batch section left_width_m must be finite and >= 0, got {}",
                self.left_width_m
            )));
        }
        if !self.right_width_m.is_finite() || self.right_width_m < 0.0 {
            return Err(GeomError::InvalidParameter(format!(
                "batch section right_width_m must be finite and >= 0, got {}",
                self.right_width_m
            )));
        }
        let total_width = self.left_width_m + self.right_width_m;
        if !total_width.is_finite() || total_width <= SECTION_SEG_LEN_EPS {
            return Err(GeomError::InvalidParameter(format!(
                "batch section total corridor width (left + right) must be > 0, got {total_width}"
            )));
        }
        if !self.start_station_m.is_finite() || self.start_station_m < 0.0 {
            return Err(GeomError::InvalidParameter(format!(
                "batch section start_station_m must be finite and >= 0, got {}",
                self.start_station_m
            )));
        }
        if self.start_station_m > baseline_length + SECTION_GAP_EPS {
            return Err(GeomError::InvalidParameter(format!(
                "batch section start_station_m ({}) exceeds baseline length ({baseline_length})",
                self.start_station_m
            )));
        }
        Ok(())
    }
}

/// Generated perpendicular cross-section line at a specific station along a baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchSectionLine {
    /// 0-based sequential index in the batch.
    pub index: usize,
    /// Stable human-readable identifier (e.g. `SEC_001`).
    pub id: String,
    /// Distance along the baseline (meters).
    pub station_m: f64,
    /// UTM point on the baseline at `station_m`.
    pub center: Vec2,
    /// Unit tangent vector of the baseline at `station_m`.
    pub tangent: Vec2,
    /// Unit normal vector pointing left-to-right along the cut line (`(tangent.y, -tangent.x)`).
    pub normal_right: Vec2,
    /// Distance from baseline centerline to left end of cut line (meters).
    pub left_width_m: f64,
    /// Distance from baseline centerline to right end of cut line (meters).
    pub right_width_m: f64,
    /// Generated perpendicular cut line from left edge (chainage `0`) to right edge.
    pub line: SectionPolyline,
}

/// Complete sliced result for one station in a batch cross-section run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchSectionItem {
    pub section_line: BatchSectionLine,
    /// Sliced surface profiles (for general multi-surface batch slicing).
    pub profiles: Vec<SurfaceSectionProfile>,
    /// Optional multi-seam slicing result (when sliced with `slice_batch_multi_seam`).
    pub multi_seam: Option<MultiSeamSectionResult>,
}

/// Generate perpendicular cross-section lines along `baseline` at regular `config.interval_m` steps.
///
/// Each generated cut line runs from left (`center + n_left * left_width_m`, chainage `0`)
/// to right (`center + n_right * right_width_m`, chainage `left_width_m + right_width_m`)
/// where `n_right = (tangent.y, -tangent.x)` and `n_left = -n_right`, computed in `LocalFrame` `f64`.
pub fn generate_batch_section_lines(
    baseline: &SectionPolyline,
    config: &BatchSectionConfig,
) -> Result<Vec<BatchSectionLine>, GeomError> {
    let total_len = baseline.total_length();
    config.validate(total_len)?;

    let mut stations: Vec<f64> = Vec::new();
    let mut step_idx: u64 = 0;
    loop {
        let s = config.start_station_m + (step_idx as f64) * config.interval_m;
        if s > total_len + SECTION_GAP_EPS {
            break;
        }
        stations.push(s.min(total_len));
        step_idx += 1;
        // Guard against pathological tiny intervals causing unbounded allocation.
        if step_idx > 1_000_000 {
            return Err(GeomError::InvalidParameter(
                "batch section station count exceeds safety limit (1,000,000)".to_string(),
            ));
        }
    }

    if config.include_end_station {
        let needs_end = stations
            .last()
            .is_none_or(|&last| (total_len - last).abs() > SECTION_GAP_EPS);
        if needs_end {
            stations.push(total_len);
        }
    }

    let mut lines = Vec::with_capacity(stations.len());
    for (index, station_m) in stations.into_iter().enumerate() {
        let (center, tangent) = baseline
            .point_and_tangent_at_chainage(station_m)
            .ok_or_else(|| {
                GeomError::InvalidParameter(format!(
                    "failed to evaluate baseline tangent at station {station_m}"
                ))
            })?;

        // Right-hand perpendicular normal in XY (Easting, Northing): looking forward along `tangent`,
        // left is (-ty, tx) and right is (ty, -tx).
        let normal_right = Vec2::new(tangent.y, -tangent.x);
        let frame = LocalFrame::new(Vec3::new(center.x, center.y, 0.0));
        let p_start = frame.to_world_2d(normal_right.scale(-config.left_width_m));
        let p_end = frame.to_world_2d(normal_right.scale(config.right_width_m));
        let line = SectionPolyline::from_line(p_start, p_end)?;

        lines.push(BatchSectionLine {
            index,
            id: format!("SEC_{:03}", index + 1),
            station_m,
            center,
            tangent,
            normal_right,
            left_width_m: config.left_width_m,
            right_width_m: config.right_width_m,
            line,
        });
    }

    Ok(lines)
}

/// Generate perpendicular batch cross-sections along `baseline` and slice all `surfaces`
/// simultaneously via their prebuilt `FlatBvh` indexes in deterministic parallel order.
pub fn slice_batch_surfaces(
    baseline: &SectionPolyline,
    config: &BatchSectionConfig,
    surfaces: &[SurfaceSectionInput<'_>],
) -> Result<Vec<BatchSectionItem>, GeomError> {
    let lines = generate_batch_section_lines(baseline, config)?;
    let items: Vec<BatchSectionItem> = lines
        .into_par_iter()
        .map(|section_line| {
            let profiles = slice_surfaces(surfaces, &section_line.line);
            BatchSectionItem {
                section_line,
                profiles,
                multi_seam: None,
            }
        })
        .collect();
    Ok(items)
}

/// Generate perpendicular batch cross-sections along `baseline` and slice Topo, Pit Base,
/// and ordered Multi-Seam Roof/Floor surfaces simultaneously via `FlatBvh` in deterministic
/// parallel order (`DEC-008`).
pub fn slice_batch_multi_seam(
    baseline: &SectionPolyline,
    config: &BatchSectionConfig,
    topo: Option<(&str, &TinMesh, &FlatBvh)>,
    pit_base: Option<(&str, &TinMesh, &FlatBvh)>,
    seams: &[SeamSectionSpec<'_>],
) -> Result<Vec<BatchSectionItem>, GeomError> {
    let lines = generate_batch_section_lines(baseline, config)?;
    let items: Vec<BatchSectionItem> = lines
        .into_par_iter()
        .map(|section_line| {
            let ms = slice_multi_seam_section(&section_line.line, topo, pit_base, seams);
            let mut profiles = Vec::with_capacity(
                usize::from(ms.topo.is_some())
                    + usize::from(ms.pit_base.is_some())
                    + ms.seam_roofs.len()
                    + ms.seam_floors.len(),
            );
            if let Some(ref p) = ms.topo {
                profiles.push(p.clone());
            }
            if let Some(ref p) = ms.pit_base {
                profiles.push(p.clone());
            }
            profiles.extend(ms.seam_roofs.iter().cloned());
            profiles.extend(ms.seam_floors.iter().cloned());
            BatchSectionItem {
                section_line,
                profiles,
                multi_seam: Some(ms),
            }
        })
        .collect();
    Ok(items)
}
