use crate::aabb::Aabb2;
use crate::bvh::FlatBvh;
use crate::convex_clip::{
    clean_convex_poly_local, clip_convex_by_convex_local, integrate_linear_prism_volume,
    polygon_area_2d_local, split_convex_by_linear_threshold, PlaneZ, StackPoly2D, STACK_POLY_CAP,
};
use crate::error::GeomError;
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::orient2d_raw;
use crate::primitives::{BoundaryFeature, BoundaryPolygon};
use crate::tin::TinMesh;
use crate::volume::{
    aabb2_intersection, build_boundary_mask, triangle_aabb2, BoundaryMask, NeumaierSum,
    COPLANAR_DZ_EPS,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Standard adaptive grid spacing ladder (meters) for `rc-viewer/2` export.
pub const AUTO_GRID_SPACINGS: &[f64] = &[0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 8.0, 10.0];

/// Maximum comfortable cell dimension on mobile (`VIEWER_MAX_CELLS`).
pub const VIEWER_MAX_CELLS: usize = 1500;

/// Maximum grid cell count accepted by `sample_plan_review_grid`.
const MAX_SAMPLE_GRID_CELLS: usize = 25_000_000;

const EDGE_INTERSECT_DENOM_EPS: f64 = 1e-24;
const ZERO_PLANE: PlaneZ = PlaneZ {
    a: 0.0,
    b: 0.0,
    c: 0.0,
};

/// Review mode for 3-surface plan conformance evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanReviewMode {
    /// Cut-Only excavation review (`Z_target = min(Z_prev, Z_design)`).
    Cut,
    /// Fill-Only embankment/dumping review (`Z_target = max(Z_prev, Z_design)`).
    Fill,
}

/// Classification category of a ΔZ bin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DzBinCategory {
    Overdig,
    OnDesign,
    Underdig,
    Overfill,
    Underfill,
}

/// Ordered ΔZ class bin specification (`low = None` means `-inf`, `high = None` means `+inf`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DzBinSpec {
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub label: String,
    pub category: DzBinCategory,
}

/// Area and volume distribution for a single ΔZ class bin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DzClassGeomResult {
    pub bin: DzBinSpec,
    pub area_m2: f64,
    pub volume_bcm: f64,
}

/// Hotspot deviation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotspotKind {
    Overdig,
    Underdig,
    Overfill,
    Underfill,
}

/// Top extreme deviation point extracted with spatial non-maximum suppression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HotspotGeomResult {
    pub kind: HotspotKind,
    pub x: f64,
    pub y: f64,
    pub dz_m: f64,
    pub in_design: bool,
    pub block_name: Option<String>,
}

/// In-design metrics for Cut-Only mode (exact zero-residual volume reconciliation at `dZ = 0`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CutInDesignGeomMetrics {
    pub total_area_m2: f64,
    pub overdig_area_m2: f64,
    pub underdig_area_m2: f64,
    pub on_design_area_m2: f64,
    pub compliance_pct: f64,
    pub min_dz_m: Option<f64>,
    pub max_dz_m: Option<f64>,
    pub mean_dz_m: Option<f64>,
    pub planned_cut_volume_bcm: f64,
    pub actual_cut_volume_bcm: f64,
    pub overdig_volume_bcm: f64,
    pub underdig_volume_bcm: f64,
    pub on_design_volume_bcm: f64,
}

/// Out-of-design metrics for Cut-Only mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CutOutOfDesignGeomMetrics {
    pub total_area_m2: f64,
    pub unplanned_overdig_area_m2: f64,
    pub unplanned_overdig_volume_bcm: f64,
    pub out_of_design_fill_area_m2: f64,
    pub out_of_design_fill_volume_bcm: f64,
    pub unchanged_area_m2: f64,
}

/// In-design metrics for Fill-Only mode (exact zero-residual volume reconciliation at `dZ = 0`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FillInDesignGeomMetrics {
    pub total_area_m2: f64,
    pub overfill_area_m2: f64,
    pub underfill_area_m2: f64,
    pub on_design_area_m2: f64,
    pub compliance_pct: f64,
    pub min_dz_m: Option<f64>,
    pub max_dz_m: Option<f64>,
    pub mean_dz_m: Option<f64>,
    pub planned_fill_volume_bcm: f64,
    pub actual_fill_volume_bcm: f64,
    pub overfill_volume_bcm: f64,
    pub underfill_volume_bcm: f64,
    pub on_design_volume_bcm: f64,
}

/// Out-of-design metrics for Fill-Only mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FillOutOfDesignGeomMetrics {
    pub total_area_m2: f64,
    pub unplanned_fill_area_m2: f64,
    pub unplanned_fill_volume_bcm: f64,
    pub unchanged_area_m2: f64,
}

/// Combined In-Design + Out-of-Design metrics for a zone (total or per-block).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PlanReviewZoneGeomMetrics {
    Cut {
        in_design: CutInDesignGeomMetrics,
        out_of_design: CutOutOfDesignGeomMetrics,
    },
    Fill {
        in_design: FillInDesignGeomMetrics,
        out_of_design: FillOutOfDesignGeomMetrics,
    },
}

/// Per-block metrics row (either a named `BoundaryFeature` or `"Outside Master Block"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReviewBlockGeomResult {
    pub block_name: String,
    pub metrics: PlanReviewZoneGeomMetrics,
}

/// Complete exact 3-surface TIN-to-TIN plan review result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReviewGeomResult {
    pub mode: PlanReviewMode,
    pub tolerance_m: f64,
    pub totals: PlanReviewZoneGeomMetrics,
    pub elevation_classes: Vec<DzClassGeomResult>,
    pub per_block: Vec<PlanReviewBlockGeomResult>,
    pub hotspots: Vec<HotspotGeomResult>,
    pub new_cleared_area_m2: f64,
}

/// Configuration options for `compute_plan_review`.
#[derive(Debug, Clone)]
pub struct PlanReviewOptions<'a> {
    pub mode: PlanReviewMode,
    pub tolerance_m: f64,
    pub dz_interval_m: f64,
    pub dz_min_m: f64,
    pub dz_max_m: f64,
    pub max_hotspots_per_kind: usize,
    pub hotspot_min_sep_m: f64,
    pub eval_boundary: Option<&'a BoundaryPolygon>,
    pub blocks: &'a [BoundaryFeature],
}

impl Default for PlanReviewOptions<'_> {
    fn default() -> Self {
        Self {
            mode: PlanReviewMode::Cut,
            tolerance_m: 0.5,
            dz_interval_m: 1.0,
            dz_min_m: -5.0,
            dz_max_m: 5.0,
            max_hotspots_per_kind: 5,
            hotspot_min_sep_m: 15.0,
            eval_boundary: None,
            blocks: &[],
        }
    }
}

/// Regular grid sampled from the 3 TIN surfaces for `rc-viewer/2` export and 2D map rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReviewGrid {
    pub mode: PlanReviewMode,
    pub nx: usize,
    pub ny: usize,
    pub ds: f64,
    pub extent: Aabb2,
    pub xi: Vec<f64>,
    pub yi: Vec<f64>,
    pub z_topo_prev: Vec<f64>,
    pub z_design: Vec<f64>,
    pub z_target: Vec<f64>,
    pub z_actual: Vec<f64>,
    pub dz: Vec<f64>,
    pub design_mask: Vec<u8>,
}

/// Format a rounded float matching Python's `{val:g}` formatting for bin labels.
fn fmt_g(val: f64) -> String {
    let rounded = (val * 1e6).round() / 1e6;
    let normalized = if rounded == 0.0 { 0.0 } else { rounded };
    let s = format!("{normalized:.6}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Maximum total ΔZ bins accepted by `compute_plan_review` and `build_dz_bins`.
pub const MAX_DZ_BINS: usize = 4096;

/// Build ordered ΔZ bins from extreme overdig/overfill (`-inf`) to extreme underdig/underfill (`+inf`),
/// matching `havvr-desktop-havlabs/src/rainbow_contour/metrics.py::build_dz_bins`.
pub fn build_dz_bins(
    mode: PlanReviewMode,
    dz_min: f64,
    dz_max: f64,
    dz_interval: f64,
    tolerance: f64,
) -> Vec<DzBinSpec> {
    let tol = if tolerance.is_finite() {
        let t = tolerance.abs();
        if t == 0.0 {
            0.0
        } else {
            t
        }
    } else {
        0.5
    };
    let step = if dz_interval.is_finite() {
        dz_interval.max(0.1)
    } else {
        1.0
    };
    let lo_raw = if dz_min.is_finite() { dz_min } else { -5.0 };
    let hi_raw = if dz_max.is_finite() { dz_max } else { 5.0 };
    let lo_bound = lo_raw.min(-tol - step);
    let hi_bound = hi_raw.max(tol + step);

    let (neg_label, pos_label, neg_cat, pos_cat) = match mode {
        PlanReviewMode::Cut => (
            "Overdig",
            "Underdig",
            DzBinCategory::Overdig,
            DzBinCategory::Underdig,
        ),
        PlanReviewMode::Fill => (
            "Overfill",
            "Underfill",
            DzBinCategory::Overfill,
            DzBinCategory::Underfill,
        ),
    };

    let max_per_side = MAX_DZ_BINS / 2;
    let mut neg_edges = vec![if tol == 0.0 { 0.0 } else { -tol }];
    let mut cur = -tol - step;
    while cur > lo_bound - 1e-9 && neg_edges.len() < max_per_side {
        neg_edges.push((cur * 1e6).round() / 1e6);
        let next = cur - step;
        if next >= cur {
            break;
        }
        cur = next;
    }
    neg_edges.reverse();

    let mut pos_edges = vec![tol];
    let mut cur = tol + step;
    while cur < hi_bound + 1e-9 && pos_edges.len() < max_per_side {
        pos_edges.push((cur * 1e6).round() / 1e6);
        let next = cur + step;
        if next <= cur {
            break;
        }
        cur = next;
    }

    let mut bins = Vec::with_capacity(neg_edges.len() + pos_edges.len() + 1);
    let first_neg = neg_edges[0];
    bins.push(DzBinSpec {
        low: None,
        high: Some(first_neg),
        label: format!("< {} m ({neg_label})", fmt_g(first_neg)),
        category: neg_cat,
    });
    for w in neg_edges.windows(2) {
        let a = w[0];
        let b = w[1];
        bins.push(DzBinSpec {
            low: Some(a),
            high: Some(b),
            label: format!("{} to {} m", fmt_g(a), fmt_g(b)),
            category: neg_cat,
        });
    }
    bins.push(DzBinSpec {
        low: Some(-tol),
        high: Some(tol),
        label: format!("On-Design (±{} m)", fmt_g(tol)),
        category: DzBinCategory::OnDesign,
    });
    for w in pos_edges.windows(2) {
        let a = w[0];
        let b = w[1];
        bins.push(DzBinSpec {
            low: Some(a),
            high: Some(b),
            label: format!("+{} to +{} m", fmt_g(a), fmt_g(b)),
            category: pos_cat,
        });
    }
    let last_pos = pos_edges[pos_edges.len() - 1];
    bins.push(DzBinSpec {
        low: Some(last_pos),
        high: None,
        label: format!("> +{} m ({pos_label})", fmt_g(last_pos)),
        category: pos_cat,
    });
    bins
}

// ============================================================================
// Exact 2D Convex Polygon Splitting & Difference Helpers (Local Frame f64)
// ============================================================================

#[inline]
fn segment_line_intersect_local(p0: Vec2, p1: Vec2, e0: Vec2, e1: Vec2) -> Option<Vec2> {
    let r = p1 - p0;
    let s = e1 - e0;
    let denom = r.cross(s);
    if !denom.is_finite() || denom.abs() <= EDGE_INTERSECT_DENOM_EPS {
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

/// Split a convex polygon by the directed line `edge_a -> edge_b` into
/// `(inside: orient2d >= 0, outside: orient2d <= 0)`.
fn split_convex_by_edge_local(
    poly: &StackPoly2D,
    edge_a: Vec2,
    edge_b: Vec2,
) -> (StackPoly2D, StackPoly2D) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return (StackPoly2D::new(), StackPoly2D::new());
    }

    let mut inside = StackPoly2D::new();
    let mut outside = StackPoly2D::new();
    let mut prev = pts[pts.len() - 1];
    let mut prev_o = orient2d_raw(edge_a, edge_b, prev);

    for &curr in pts {
        let curr_o = orient2d_raw(edge_a, edge_b, curr);
        let prev_pos = prev_o > 0.0;
        let curr_pos = curr_o > 0.0;
        let prev_neg = prev_o < 0.0;
        let curr_neg = curr_o < 0.0;

        if (prev_pos && curr_neg) || (prev_neg && curr_pos) {
            if let Some(inter) = segment_line_intersect_local(prev, curr, edge_a, edge_b) {
                inside.push_checked(inter);
                outside.push_checked(inter);
            }
        }

        if curr_o >= 0.0 {
            inside.push_checked(curr);
        }
        if curr_o <= 0.0 {
            outside.push_checked(curr);
        }

        prev = curr;
        prev_o = curr_o;
    }

    (
        clean_convex_poly_local(&inside),
        clean_convex_poly_local(&outside),
    )
}

#[inline]
fn push_poly_bounded(poly: StackPoly2D, out: &mut Vec<StackPoly2D>) {
    if poly.is_empty() {
        return;
    }
    if poly.len() < STACK_POLY_CAP - 2 {
        out.push(poly);
        return;
    }
    // Fan-triangulate before vertex count approaches STACK_POLY_CAP so subsequent splits never overflow.
    let pts = poly.as_slice();
    let p0 = pts[0];
    for k in 1..(pts.len() - 1) {
        let tri = clean_convex_poly_local(&StackPoly2D::from_triangle(p0, pts[k], pts[k + 1]));
        if !tri.is_empty() {
            out.push(tri);
        }
    }
}

#[inline]
fn poly_aabb2_local(poly: &StackPoly2D) -> Aabb2 {
    let pts = poly.as_slice();
    let mut bb = Aabb2::new(pts[0], pts[0]);
    for &p in &pts[1..] {
        bb.expand_point(p);
    }
    bb
}

/// Partition `poly` against a triangle `tri` into `(poly ∩ tri)` (returned) and disjoint convex
/// remainder polygons outside `tri` (appended to `out_outside`).
fn partition_convex_by_triangle_local(
    poly: &StackPoly2D,
    tri: [Vec2; 3],
    tri_bb: Aabb2,
    out_outside: &mut Vec<StackPoly2D>,
) -> StackPoly2D {
    if poly.len() < 3 {
        return StackPoly2D::new();
    }
    if !poly_aabb2_local(poly).intersects(tri_bb) {
        out_outside.push(*poly);
        return StackPoly2D::new();
    }

    let o = orient2d_raw(tri[0], tri[1], tri[2]);
    let ccw = if o > 0.0 {
        tri
    } else if o < 0.0 {
        [tri[0], tri[2], tri[1]]
    } else {
        out_outside.push(*poly);
        return StackPoly2D::new();
    };

    let mut current = *poly;
    let edges = [(ccw[0], ccw[1]), (ccw[1], ccw[2]), (ccw[2], ccw[0])];
    for (ea, eb) in edges {
        if current.is_empty() {
            return StackPoly2D::new();
        }
        let (inside, outside) = split_convex_by_edge_local(&current, ea, eb);
        push_poly_bounded(outside, out_outside);
        current = inside;
    }
    current
}

/// Subtract a single triangle from a list of disjoint convex polygons, returning the inside pieces
/// in `inside_out` and leaving the exact disjoint remainder in `remaining`.
fn subtract_triangle_from_polys_local(
    remaining: &mut Vec<StackPoly2D>,
    scratch: &mut Vec<StackPoly2D>,
    inside_out: &mut Vec<StackPoly2D>,
    tri: [Vec2; 3],
) {
    inside_out.clear();
    if remaining.is_empty() {
        return;
    }
    let tri_bb = triangle_aabb2(tri[0], tri[1], tri[2]);
    scratch.clear();
    for poly in remaining.iter() {
        let inside = partition_convex_by_triangle_local(poly, tri, tri_bb, scratch);
        if !inside.is_empty() {
            inside_out.push(inside);
        }
    }
    std::mem::swap(remaining, scratch);
}

// ============================================================================
// Internal Accumulators (Per-Triangle Deterministic Reduction)
// ============================================================================

#[derive(Debug, Clone, Copy)]
struct InDesignAccum {
    total_area: f64,
    neg_area: f64, // overdig or overfill
    pos_area: f64, // underdig or underfill
    on_area: f64,
    signed_dz_vol: f64, // integral(dz dA) for exact area-weighted mean
    min_dz: f64,
    max_dz: f64,
    has_samples: bool,
    planned_vol: f64,
    actual_vol: f64,
    neg_vol: f64, // overdig_volume or overfill_volume
    pos_vol: f64, // underdig_volume or underfill_volume
}

impl Default for InDesignAccum {
    fn default() -> Self {
        Self {
            total_area: 0.0,
            neg_area: 0.0,
            pos_area: 0.0,
            on_area: 0.0,
            signed_dz_vol: 0.0,
            min_dz: f64::INFINITY,
            max_dz: f64::NEG_INFINITY,
            has_samples: false,
            planned_vol: 0.0,
            actual_vol: 0.0,
            neg_vol: 0.0,
            pos_vol: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct OutOfDesignAccum {
    total_area: f64,
    unplanned_area: f64,
    unplanned_vol: f64,
    extra_fill_area: f64, // Cut-Only: out_of_design_fill_area_m2
    extra_fill_vol: f64,  // Cut-Only: out_of_design_fill_volume_bcm
    unchanged_area: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct ZoneAccum {
    in_design: InDesignAccum,
    out_of_design: OutOfDesignAccum,
}

#[derive(Debug, Clone, Copy, Default)]
struct BinAccum {
    area: f64,
    vol: f64,
}

#[derive(Debug, Clone, Copy)]
struct HotspotCandidate {
    x: f64,
    y: f64,
    dz_m: f64,
    in_design: bool,
}

#[derive(Debug, Clone)]
struct TriPlanAccum {
    total: ZoneAccum,
    bins: Vec<BinAccum>,
    blocks: Vec<ZoneAccum>, // len == blocks.len() + 1 (last is "Outside Master Block") if blocks non-empty
    new_cleared_area: f64,
    neg_hotspots: Vec<HotspotCandidate>,
    pos_hotspots: Vec<HotspotCandidate>,
}

impl TriPlanAccum {
    fn new(bin_count: usize, block_count: usize) -> Self {
        let block_slots = if block_count > 0 { block_count + 1 } else { 0 };
        Self {
            total: ZoneAccum::default(),
            bins: vec![BinAccum::default(); bin_count],
            blocks: vec![ZoneAccum::default(); block_slots],
            new_cleared_area: 0.0,
            neg_hotspots: Vec::new(),
            pos_hotspots: Vec::new(),
        }
    }
}

#[inline]
fn field_min_max_on_poly(poly: &StackPoly2D, field: PlaneZ) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &p in poly.as_slice() {
        let v = field.eval(p);
        if v < lo {
            lo = v;
        }
        if v > hi {
            hi = v;
        }
    }
    (lo, hi)
}

/// Strictly partition a convex polygon into disjoint `(above, below)` halves at `field = threshold`
/// without double-counting coplanar polygons whose values lie entirely on `threshold`.
#[inline]
fn split_partition_linear(
    poly: &StackPoly2D,
    field: PlaneZ,
    threshold: f64,
) -> (StackPoly2D, StackPoly2D) {
    if poly.len() < 3 {
        return (StackPoly2D::new(), StackPoly2D::new());
    }
    let (lo, hi) = field_min_max_on_poly(poly, field);
    if lo >= threshold - COPLANAR_DZ_EPS {
        (*poly, StackPoly2D::new())
    } else if hi <= threshold + COPLANAR_DZ_EPS {
        (StackPoly2D::new(), *poly)
    } else {
        split_convex_by_linear_threshold(poly, field, threshold)
    }
}

#[inline]
fn integrate_abs_linear_volume(poly: &StackPoly2D, field: PlaneZ) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let (lo, hi) = field_min_max_on_poly(poly, field);
    if lo >= -COPLANAR_DZ_EPS {
        integrate_linear_prism_volume(poly, field).max(0.0)
    } else if hi <= COPLANAR_DZ_EPS {
        (-integrate_linear_prism_volume(poly, field)).max(0.0)
    } else {
        let (above, below) = split_partition_linear(poly, field, 0.0);
        let mut total = 0.0;
        if !above.is_empty() {
            total += integrate_linear_prism_volume(&above, field).max(0.0);
        }
        if !below.is_empty() {
            total += (-integrate_linear_prism_volume(&below, field)).max(0.0);
        }
        total
    }
}

/// Accumulate polygon area and `|dz|` volume into exact analytical ΔZ class bins.
fn accumulate_dz_bins(
    poly: &StackPoly2D,
    dz_field: PlaneZ,
    bin_edges: &[f64],
    bins_acc: &mut [BinAccum],
) {
    if poly.len() < 3 || bins_acc.is_empty() {
        return;
    }
    let (lo, hi) = field_min_max_on_poly(poly, dz_field);

    // Constant / flat polygon fast-path: assign to a single bin without splitting.
    if (hi - lo) <= COPLANAR_DZ_EPS {
        let mid = 0.5 * (lo + hi);
        let idx = if mid <= 0.0 {
            bin_edges.partition_point(|&e| e <= mid)
        } else {
            bin_edges.partition_point(|&e| e < mid)
        };
        if let Some(slot) = bins_acc.get_mut(idx) {
            slot.area += polygon_area_2d_local(poly);
            slot.vol += integrate_abs_linear_volume(poly, dz_field);
        }
        return;
    }

    // Fast path: entire polygon falls strictly within a single bin.
    let first_bin = bin_edges.partition_point(|&e| e <= lo + COPLANAR_DZ_EPS);
    let last_bin = bin_edges.partition_point(|&e| e < hi - COPLANAR_DZ_EPS);
    if first_bin == last_bin {
        if let Some(slot) = bins_acc.get_mut(first_bin) {
            slot.area += polygon_area_2d_local(poly);
            slot.vol += integrate_abs_linear_volume(poly, dz_field);
        }
        return;
    }

    // Split sequentially across each interior bin edge strictly crossed by (lo, hi).
    let mut rem = *poly;
    for (bin_idx, &edge) in bin_edges.iter().enumerate().take(last_bin).skip(first_bin) {
        if rem.is_empty() {
            return;
        }
        let (above, below) = split_partition_linear(&rem, dz_field, edge);
        if !below.is_empty() {
            if let Some(slot) = bins_acc.get_mut(bin_idx) {
                slot.area += polygon_area_2d_local(&below);
                slot.vol += integrate_abs_linear_volume(&below, dz_field);
            }
        }
        rem = above;
    }
    if !rem.is_empty() {
        if let Some(slot) = bins_acc.get_mut(last_bin) {
            slot.area += polygon_area_2d_local(&rem);
            slot.vol += integrate_abs_linear_volume(&rem, dz_field);
        }
    }
}

#[inline]
fn record_hotspot_candidates(
    poly: &StackPoly2D,
    dz_field: PlaneZ,
    tolerance: f64,
    in_design: bool,
    frame: LocalFrame,
    best_neg: &mut Option<HotspotCandidate>,
    best_pos: &mut Option<HotspotCandidate>,
) {
    for &lp in poly.as_slice() {
        let dz = dz_field.eval(lp);
        if dz < -tolerance {
            let replace = match best_neg {
                None => true,
                Some(prev) => dz < prev.dz_m,
            };
            if replace {
                let wp = frame.to_world_2d(lp);
                *best_neg = Some(HotspotCandidate {
                    x: wp.x,
                    y: wp.y,
                    dz_m: dz,
                    in_design,
                });
            }
        } else if dz > tolerance {
            let replace = match best_pos {
                None => true,
                Some(prev) => dz > prev.dz_m,
            };
            if replace {
                let wp = frame.to_world_2d(lp);
                *best_pos = Some(HotspotCandidate {
                    x: wp.x,
                    y: wp.y,
                    dz_m: dz,
                    in_design,
                });
            }
        }
    }
}

/// Accumulate In-Design areas, compliance, and min/max/mean statistics for a linear `dz_field`.
fn accumulate_in_design_areas_and_stats(
    poly: &StackPoly2D,
    dz_field: PlaneZ,
    tolerance: f64,
    acc: &mut InDesignAccum,
) {
    let pts = poly.as_slice();
    if pts.len() < 3 {
        return;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &p in pts {
        let v = dz_field.eval(p);
        if v < lo {
            lo = v;
        }
        if v > hi {
            hi = v;
        }
    }
    let area = polygon_area_2d_local(poly);
    acc.total_area += area;
    acc.signed_dz_vol += integrate_linear_prism_volume(poly, dz_field);
    acc.has_samples = true;
    if lo < acc.min_dz {
        acc.min_dz = lo;
    }
    if hi > acc.max_dz {
        acc.max_dz = hi;
    }

    if lo >= -tolerance - COPLANAR_DZ_EPS && hi <= tolerance + COPLANAR_DZ_EPS {
        acc.on_area += area;
        return;
    }

    let (ge_neg_tau, neg_poly) = split_partition_linear(poly, dz_field, -tolerance);
    if !neg_poly.is_empty() {
        acc.neg_area += polygon_area_2d_local(&neg_poly);
    }
    if !ge_neg_tau.is_empty() {
        let (pos_poly, on_poly) = split_partition_linear(&ge_neg_tau, dz_field, tolerance);
        if !on_poly.is_empty() {
            acc.on_area += polygon_area_2d_local(&on_poly);
        }
        if !pos_poly.is_empty() {
            acc.pos_area += polygon_area_2d_local(&pos_poly);
        }
    }
}

struct BinHotspotCtx<'a> {
    bin_edges: &'a [f64],
    bins_acc: &'a mut [BinAccum],
    frame: LocalFrame,
    best_neg: &'a mut Option<HotspotCandidate>,
    best_pos: &'a mut Option<HotspotCandidate>,
}

/// Accumulate exact Cut-Only In-Design metrics on a single convex polygon where all 3 planes exist.
fn accumulate_cut_in_design_zone(
    poly: &StackPoly2D,
    plane_actual: PlaneZ,
    plane_prev: PlaneZ,
    plane_design: PlaneZ,
    tolerance: f64,
    acc: &mut InDesignAccum,
    mut ctx: Option<&mut BinHotspotCtx<'_>>,
) {
    // Split on Z_prev - Z_design = 0 so Z_target = min(Z_prev, Z_design) is linear on each half.
    let prev_minus_design = plane_prev.sub(&plane_design);
    let (prev_ge_des, prev_lt_des) = split_partition_linear(poly, prev_minus_design, 0.0);

    let halves = [(prev_ge_des, plane_design), (prev_lt_des, plane_prev)];

    for (sub, plane_target) in halves {
        if sub.is_empty() {
            continue;
        }
        let dz_field = plane_actual.sub(&plane_target);
        accumulate_in_design_areas_and_stats(&sub, dz_field, tolerance, acc);

        if let Some(c) = ctx.as_deref_mut() {
            accumulate_dz_bins(&sub, dz_field, c.bin_edges, c.bins_acc);
            record_hotspot_candidates(
                &sub, dz_field, tolerance, true, c.frame, c.best_neg, c.best_pos,
            );
        }

        // Exact volume reconciliation at dZ_vol = 0 with Z_act_cut = min(Z_actual, Z_prev).
        let act_minus_prev = plane_actual.sub(&plane_prev);
        let (act_gt_prev, act_le_prev) = split_partition_linear(&sub, act_minus_prev, 0.0);

        let planned_field = plane_prev.sub(&plane_target); // >= 0 on `sub`

        if !act_le_prev.is_empty() {
            // Z_act_cut = Z_actual, actual_cut = Z_prev - Z_actual >= 0, dz_vol = Z_actual - Z_target
            let planned = integrate_linear_prism_volume(&act_le_prev, planned_field).max(0.0);
            let actual_field = plane_prev.sub(&plane_actual);
            let actual = integrate_linear_prism_volume(&act_le_prev, actual_field).max(0.0);
            acc.planned_vol += planned;
            acc.actual_vol += actual;

            let (under_p, over_p) = split_partition_linear(&act_le_prev, dz_field, 0.0);
            if !over_p.is_empty() {
                acc.neg_vol += (-integrate_linear_prism_volume(&over_p, dz_field)).max(0.0);
            }
            if !under_p.is_empty() {
                acc.pos_vol += integrate_linear_prism_volume(&under_p, dz_field).max(0.0);
            }
        }

        if !act_gt_prev.is_empty() {
            // Z_act_cut = Z_prev -> actual_cut = 0, dz_vol = Z_prev - Z_target = planned_cut >= 0
            let planned = integrate_linear_prism_volume(&act_gt_prev, planned_field).max(0.0);
            acc.planned_vol += planned;
            acc.pos_vol += planned;
        }
    }
}

/// Accumulate exact Cut-Only Out-of-Design metrics on a convex polygon outside all design triangles.
fn accumulate_cut_out_of_design_zone(
    poly: &StackPoly2D,
    plane_actual: PlaneZ,
    plane_prev: PlaneZ,
    tolerance: f64,
    acc: &mut OutOfDesignAccum,
    ctx: Option<&mut BinHotspotCtx<'_>>,
) {
    if poly.len() < 3 {
        return;
    }
    let dz_raw = plane_actual.sub(&plane_prev);
    let area = polygon_area_2d_local(poly);
    acc.total_area += area;

    // Areas at ±tolerance
    let (ge_neg_tau, neg_poly) = split_partition_linear(poly, dz_raw, -tolerance);
    if !neg_poly.is_empty() {
        acc.unplanned_area += polygon_area_2d_local(&neg_poly);
    }
    if !ge_neg_tau.is_empty() {
        let (pos_poly, on_poly) = split_partition_linear(&ge_neg_tau, dz_raw, tolerance);
        if !on_poly.is_empty() {
            acc.unchanged_area += polygon_area_2d_local(&on_poly);
        }
        if !pos_poly.is_empty() {
            acc.extra_fill_area += polygon_area_2d_local(&pos_poly);
        }
    }

    // Physical volumes at dZ = 0
    let (above_0, below_0) = split_partition_linear(poly, dz_raw, 0.0);
    if !below_0.is_empty() {
        acc.unplanned_vol += (-integrate_linear_prism_volume(&below_0, dz_raw)).max(0.0);
    }
    if !above_0.is_empty() {
        acc.extra_fill_vol += integrate_linear_prism_volume(&above_0, dz_raw).max(0.0);
    }

    // Cut-Only Option A for elevation_classes & hotspots outside design: clamp dz > 0 to 0.0
    if let Some(c) = ctx {
        if !below_0.is_empty() {
            accumulate_dz_bins(&below_0, dz_raw, c.bin_edges, c.bins_acc);
            record_hotspot_candidates(
                &below_0, dz_raw, tolerance, false, c.frame, c.best_neg, c.best_pos,
            );
        }
        if !above_0.is_empty() {
            accumulate_dz_bins(&above_0, ZERO_PLANE, c.bin_edges, c.bins_acc);
        }
    }
}

/// Accumulate exact Fill-Only In-Design metrics on a single convex polygon where all 3 planes exist.
fn accumulate_fill_in_design_zone(
    poly: &StackPoly2D,
    plane_actual: PlaneZ,
    plane_prev: PlaneZ,
    plane_design: PlaneZ,
    tolerance: f64,
    acc: &mut InDesignAccum,
    mut ctx: Option<&mut BinHotspotCtx<'_>>,
) {
    // Split on Z_design - Z_prev = 0 so Z_target = max(Z_prev, Z_design) is linear on each half.
    let des_minus_prev = plane_design.sub(&plane_prev);
    let (des_ge_prev, des_lt_prev) = split_partition_linear(poly, des_minus_prev, 0.0);

    let halves = [(des_ge_prev, plane_design), (des_lt_prev, plane_prev)];

    for (sub, plane_target) in halves {
        if sub.is_empty() {
            continue;
        }
        // Split on Z_actual - Z_prev = 0 so Z_act_fill = max(Z_actual, Z_prev) is linear on each piece.
        let act_minus_prev = plane_actual.sub(&plane_prev);
        let (act_ge_prev, act_lt_prev) = split_partition_linear(&sub, act_minus_prev, 0.0);

        let pieces = [(act_ge_prev, plane_actual), (act_lt_prev, plane_prev)];
        let planned_field = plane_target.sub(&plane_prev); // >= 0

        for (piece, plane_act_fill) in pieces {
            if piece.is_empty() {
                continue;
            }
            // Fill-Only sign convention: dZ = Z_target - Z_act_fill (neg = Overfill, pos = Underfill)
            let dz_field = plane_target.sub(&plane_act_fill);
            accumulate_in_design_areas_and_stats(&piece, dz_field, tolerance, acc);

            if let Some(c) = ctx.as_deref_mut() {
                accumulate_dz_bins(&piece, dz_field, c.bin_edges, c.bins_acc);
                record_hotspot_candidates(
                    &piece, dz_field, tolerance, true, c.frame, c.best_neg, c.best_pos,
                );
            }

            let actual_field = plane_act_fill.sub(&plane_prev); // >= 0
            acc.planned_vol += integrate_linear_prism_volume(&piece, planned_field).max(0.0);
            acc.actual_vol += integrate_linear_prism_volume(&piece, actual_field).max(0.0);

            let (under_p, over_p) = split_partition_linear(&piece, dz_field, 0.0);
            if !over_p.is_empty() {
                acc.neg_vol += (-integrate_linear_prism_volume(&over_p, dz_field)).max(0.0);
            }
            if !under_p.is_empty() {
                acc.pos_vol += integrate_linear_prism_volume(&under_p, dz_field).max(0.0);
            }
        }
    }
}

/// Accumulate exact Fill-Only Out-of-Design metrics on a convex polygon outside all design triangles.
fn accumulate_fill_out_of_design_zone(
    poly: &StackPoly2D,
    plane_actual: PlaneZ,
    plane_prev: PlaneZ,
    tolerance: f64,
    acc: &mut OutOfDesignAccum,
    mut ctx: Option<&mut BinHotspotCtx<'_>>,
) {
    if poly.len() < 3 {
        return;
    }
    let area = polygon_area_2d_local(poly);
    acc.total_area += area;

    // Z_target = Z_prev, Z_act_fill = max(Z_actual, Z_prev), dZ = Z_prev - Z_act_fill <= 0.
    let act_minus_prev = plane_actual.sub(&plane_prev);
    let (act_gt_prev, act_le_prev) = split_partition_linear(poly, act_minus_prev, 0.0);

    if !act_le_prev.is_empty() {
        // Z_act_fill = Z_prev -> dZ = 0 everywhere
        acc.unchanged_area += polygon_area_2d_local(&act_le_prev);
        if let Some(c) = ctx.as_deref_mut() {
            accumulate_dz_bins(&act_le_prev, ZERO_PLANE, c.bin_edges, c.bins_acc);
        }
    }

    if !act_gt_prev.is_empty() {
        // Z_act_fill = Z_actual > Z_prev -> dZ = Z_prev - Z_actual < 0
        let dz_field = plane_prev.sub(&plane_actual);
        acc.unplanned_vol += integrate_linear_prism_volume(&act_gt_prev, act_minus_prev).max(0.0);

        let (ge_neg_tau, neg_poly) = split_partition_linear(&act_gt_prev, dz_field, -tolerance);
        if !neg_poly.is_empty() {
            acc.unplanned_area += polygon_area_2d_local(&neg_poly);
        }
        if !ge_neg_tau.is_empty() {
            acc.unchanged_area += polygon_area_2d_local(&ge_neg_tau);
        }

        if let Some(c) = ctx {
            accumulate_dz_bins(&act_gt_prev, dz_field, c.bin_edges, c.bins_acc);
            record_hotspot_candidates(
                &act_gt_prev,
                dz_field,
                tolerance,
                false,
                c.frame,
                c.best_neg,
                c.best_pos,
            );
        }
    }
}

struct BlockPartitionBuffers {
    rem: Vec<StackPoly2D>,
    scratch: Vec<StackPoly2D>,
    inside: Vec<StackPoly2D>,
    tri_cands: Vec<u32>,
}

impl BlockPartitionBuffers {
    fn new() -> Self {
        Self {
            rem: Vec::with_capacity(8),
            scratch: Vec::with_capacity(8),
            inside: Vec::with_capacity(8),
            tri_cands: Vec::with_capacity(16),
        }
    }
}

/// Partition a leaf polygon across prioritized master blocks (plus `"Outside Master Block"`)
/// and accumulate into `block_accums`.
#[allow(clippy::too_many_arguments)]
fn distribute_to_blocks(
    poly: &StackPoly2D,
    mode: PlanReviewMode,
    in_design: bool,
    plane_actual: PlaneZ,
    plane_prev: PlaneZ,
    plane_design: Option<PlaneZ>,
    tolerance: f64,
    frame: LocalFrame,
    block_masks: &[BoundaryMask],
    block_accums: &mut [ZoneAccum],
    bufs: &mut BlockPartitionBuffers,
) {
    if block_masks.is_empty() || poly.is_empty() {
        return;
    }

    let local_bb = poly_aabb2_local(poly);
    let world_bb = Aabb2::new(
        frame.to_world_2d(local_bb.min),
        frame.to_world_2d(local_bb.max),
    );

    bufs.rem.clear();
    bufs.rem.push(*poly);

    let accum_piece = |piece: &StackPoly2D, zacc: &mut ZoneAccum| {
        if in_design {
            if let Some(pd) = plane_design {
                match mode {
                    PlanReviewMode::Cut => accumulate_cut_in_design_zone(
                        piece,
                        plane_actual,
                        plane_prev,
                        pd,
                        tolerance,
                        &mut zacc.in_design,
                        None,
                    ),
                    PlanReviewMode::Fill => accumulate_fill_in_design_zone(
                        piece,
                        plane_actual,
                        plane_prev,
                        pd,
                        tolerance,
                        &mut zacc.in_design,
                        None,
                    ),
                }
            }
        } else {
            match mode {
                PlanReviewMode::Cut => accumulate_cut_out_of_design_zone(
                    piece,
                    plane_actual,
                    plane_prev,
                    tolerance,
                    &mut zacc.out_of_design,
                    None,
                ),
                PlanReviewMode::Fill => accumulate_fill_out_of_design_zone(
                    piece,
                    plane_actual,
                    plane_prev,
                    tolerance,
                    &mut zacc.out_of_design,
                    None,
                ),
            }
        }
    };

    for (bid, bmask) in block_masks.iter().enumerate() {
        if bufs.rem.is_empty() {
            break;
        }
        if !world_bb.intersects(bmask.aabb) {
            continue;
        }
        bufs.tri_cands.clear();
        bmask.bvh.query_aabb_2d(world_bb, &mut bufs.tri_cands);
        for &tk in &bufs.tri_cands {
            if bufs.rem.is_empty() {
                break;
            }
            let Some(&[w0, w1, w2]) = bmask.triangles.get(tk as usize) else {
                continue;
            };
            let local_tri = [
                frame.to_local_2d(w0),
                frame.to_local_2d(w1),
                frame.to_local_2d(w2),
            ];
            subtract_triangle_from_polys_local(
                &mut bufs.rem,
                &mut bufs.scratch,
                &mut bufs.inside,
                local_tri,
            );
            for piece in &bufs.inside {
                accum_piece(piece, &mut block_accums[bid]);
            }
        }
    }

    // Remainder outside all master blocks
    if let Some(outside_slot) = block_accums.last_mut() {
        for piece in &bufs.rem {
            accum_piece(piece, outside_slot);
        }
    }
}

// ============================================================================
// Neumaier Reduction Helpers
// ============================================================================

#[derive(Default)]
struct NeumaierInDesign {
    total_area: NeumaierSum,
    neg_area: NeumaierSum,
    pos_area: NeumaierSum,
    on_area: NeumaierSum,
    signed_dz_vol: NeumaierSum,
    min_dz: Option<f64>,
    max_dz: Option<f64>,
    planned_vol: NeumaierSum,
    actual_vol: NeumaierSum,
    neg_vol: NeumaierSum,
    pos_vol: NeumaierSum,
}

impl NeumaierInDesign {
    fn add(&mut self, a: &InDesignAccum) {
        self.total_area.add(a.total_area);
        self.neg_area.add(a.neg_area);
        self.pos_area.add(a.pos_area);
        self.on_area.add(a.on_area);
        self.signed_dz_vol.add(a.signed_dz_vol);
        self.planned_vol.add(a.planned_vol);
        self.actual_vol.add(a.actual_vol);
        self.neg_vol.add(a.neg_vol);
        self.pos_vol.add(a.pos_vol);
        if a.has_samples {
            self.min_dz = Some(match self.min_dz {
                Some(m) => m.min(a.min_dz),
                None => a.min_dz,
            });
            self.max_dz = Some(match self.max_dz {
                Some(m) => m.max(a.max_dz),
                None => a.max_dz,
            });
        }
    }

    fn finish_cut(self) -> CutInDesignGeomMetrics {
        let total_area = self.total_area.total();
        let on_area = self.on_area.total();
        let compliance_pct = if total_area > 0.0 {
            (on_area / total_area) * 100.0
        } else {
            0.0
        };
        let mean_dz_m = if total_area > 0.0 {
            Some(self.signed_dz_vol.total() / total_area)
        } else {
            None
        };
        let planned = self.planned_vol.total();
        let underdig = self.pos_vol.total();
        let on_design_vol = (planned - underdig).max(0.0);
        CutInDesignGeomMetrics {
            total_area_m2: total_area,
            overdig_area_m2: self.neg_area.total(),
            underdig_area_m2: self.pos_area.total(),
            on_design_area_m2: on_area,
            compliance_pct,
            min_dz_m: self.min_dz,
            max_dz_m: self.max_dz,
            mean_dz_m,
            planned_cut_volume_bcm: planned,
            actual_cut_volume_bcm: self.actual_vol.total(),
            overdig_volume_bcm: self.neg_vol.total(),
            underdig_volume_bcm: underdig,
            on_design_volume_bcm: on_design_vol,
        }
    }

    fn finish_fill(self) -> FillInDesignGeomMetrics {
        let total_area = self.total_area.total();
        let on_area = self.on_area.total();
        let compliance_pct = if total_area > 0.0 {
            (on_area / total_area) * 100.0
        } else {
            0.0
        };
        let mean_dz_m = if total_area > 0.0 {
            Some(self.signed_dz_vol.total() / total_area)
        } else {
            None
        };
        let planned = self.planned_vol.total();
        let underfill = self.pos_vol.total();
        let on_design_vol = (planned - underfill).max(0.0);
        FillInDesignGeomMetrics {
            total_area_m2: total_area,
            overfill_area_m2: self.neg_area.total(),
            underfill_area_m2: self.pos_area.total(),
            on_design_area_m2: on_area,
            compliance_pct,
            min_dz_m: self.min_dz,
            max_dz_m: self.max_dz,
            mean_dz_m,
            planned_fill_volume_bcm: planned,
            actual_fill_volume_bcm: self.actual_vol.total(),
            overfill_volume_bcm: self.neg_vol.total(),
            underfill_volume_bcm: underfill,
            on_design_volume_bcm: on_design_vol,
        }
    }
}

#[derive(Default)]
struct NeumaierOutOfDesign {
    total_area: NeumaierSum,
    unplanned_area: NeumaierSum,
    unplanned_vol: NeumaierSum,
    extra_fill_area: NeumaierSum,
    extra_fill_vol: NeumaierSum,
    unchanged_area: NeumaierSum,
}

impl NeumaierOutOfDesign {
    fn add(&mut self, a: &OutOfDesignAccum) {
        self.total_area.add(a.total_area);
        self.unplanned_area.add(a.unplanned_area);
        self.unplanned_vol.add(a.unplanned_vol);
        self.extra_fill_area.add(a.extra_fill_area);
        self.extra_fill_vol.add(a.extra_fill_vol);
        self.unchanged_area.add(a.unchanged_area);
    }

    fn finish_cut(self) -> CutOutOfDesignGeomMetrics {
        CutOutOfDesignGeomMetrics {
            total_area_m2: self.total_area.total(),
            unplanned_overdig_area_m2: self.unplanned_area.total(),
            unplanned_overdig_volume_bcm: self.unplanned_vol.total(),
            out_of_design_fill_area_m2: self.extra_fill_area.total(),
            out_of_design_fill_volume_bcm: self.extra_fill_vol.total(),
            unchanged_area_m2: self.unchanged_area.total(),
        }
    }

    fn finish_fill(self) -> FillOutOfDesignGeomMetrics {
        FillOutOfDesignGeomMetrics {
            total_area_m2: self.total_area.total(),
            unplanned_fill_area_m2: self.unplanned_area.total(),
            unplanned_fill_volume_bcm: self.unplanned_vol.total(),
            unchanged_area_m2: self.unchanged_area.total(),
        }
    }
}

#[derive(Default)]
struct NeumaierZone {
    in_design: NeumaierInDesign,
    out_of_design: NeumaierOutOfDesign,
}

impl NeumaierZone {
    fn add(&mut self, z: &ZoneAccum) {
        self.in_design.add(&z.in_design);
        self.out_of_design.add(&z.out_of_design);
    }

    fn finish(self, mode: PlanReviewMode) -> PlanReviewZoneGeomMetrics {
        match mode {
            PlanReviewMode::Cut => PlanReviewZoneGeomMetrics::Cut {
                in_design: self.in_design.finish_cut(),
                out_of_design: self.out_of_design.finish_cut(),
            },
            PlanReviewMode::Fill => PlanReviewZoneGeomMetrics::Fill {
                in_design: self.in_design.finish_fill(),
                out_of_design: self.out_of_design.finish_fill(),
            },
        }
    }
}

fn zone_total_area(z: &PlanReviewZoneGeomMetrics) -> f64 {
    match z {
        PlanReviewZoneGeomMetrics::Cut {
            in_design,
            out_of_design,
        } => in_design.total_area_m2 + out_of_design.total_area_m2,
        PlanReviewZoneGeomMetrics::Fill {
            in_design,
            out_of_design,
        } => in_design.total_area_m2 + out_of_design.total_area_m2,
    }
}

// ============================================================================
// Public Entry Point: Exact 3-Surface TIN-to-TIN Plan Review
// ============================================================================

/// Compute exact analytical 3-surface TIN-to-TIN Plan Review (Cut-Only or Fill-Only).
///
/// Guarantees:
/// - Full `f64` precision with per-triangle `LocalFrame` origin shift (UTM translation invariant).
/// - Zero `.unwrap()`/`.expect()` panics.
/// - Bit-exact deterministic `rayon` parallelism via sequential Neumaier summation.
/// - Exact zero-residual volume reconciliation at `dZ = 0`:
///   - Cut-Only: `planned_cut - underdig = on_design` and `on_design + overdig = actual_cut`.
///   - Fill-Only: `planned_fill - underfill = on_design` and `on_design + overfill = actual_fill`.
pub fn compute_plan_review(
    topo_prev: &TinMesh,
    design: &TinMesh,
    topo_actual: &TinMesh,
    options: &PlanReviewOptions<'_>,
) -> Result<PlanReviewGeomResult, GeomError> {
    if !options.tolerance_m.is_finite() || options.tolerance_m < 0.0 {
        return Err(GeomError::InvalidTolerance(options.tolerance_m));
    }
    if !options.dz_interval_m.is_finite() || options.dz_interval_m <= 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "dz_interval_m must be finite and > 0, got {}",
            options.dz_interval_m
        )));
    }
    if !options.dz_min_m.is_finite()
        || !options.dz_max_m.is_finite()
        || options.dz_min_m >= options.dz_max_m
    {
        return Err(GeomError::InvalidParameter(format!(
            "dz_min_m ({}) must be finite and < dz_max_m ({})",
            options.dz_min_m, options.dz_max_m
        )));
    }
    let effective_step = options.dz_interval_m.max(0.1);
    let est_bins = ((options.dz_max_m - options.dz_min_m) / effective_step).ceil();
    if !est_bins.is_finite() || est_bins > MAX_DZ_BINS as f64 {
        return Err(GeomError::InvalidParameter(format!(
            "dz range [{}..{}] with interval {} exceeds maximum {} bins",
            options.dz_min_m, options.dz_max_m, options.dz_interval_m, MAX_DZ_BINS
        )));
    }
    if !options.hotspot_min_sep_m.is_finite() || options.hotspot_min_sep_m < 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "hotspot_min_sep_m must be finite and >= 0, got {}",
            options.hotspot_min_sep_m
        )));
    }
    if topo_prev.triangles.is_empty()
        || design.triangles.is_empty()
        || topo_actual.triangles.is_empty()
    {
        return Err(GeomError::EmptyInput);
    }

    let eval_mask: Option<BoundaryMask> = match options.eval_boundary {
        Some(bnd) => Some(build_boundary_mask(std::slice::from_ref(bnd))?),
        None => None,
    };

    let mut block_masks: Vec<BoundaryMask> = Vec::with_capacity(options.blocks.len());
    for blk in options.blocks {
        block_masks.push(build_boundary_mask(std::slice::from_ref(&blk.polygon))?);
    }

    let bins = build_dz_bins(
        options.mode,
        options.dz_min_m,
        options.dz_max_m,
        options.dz_interval_m,
        options.tolerance_m,
    );
    let bin_edges: Vec<f64> = bins.iter().filter_map(|b| b.high).collect();

    let prev_bvh = FlatBvh::build(topo_prev);
    let design_bvh = FlatBvh::build(design);
    let prev_aabb_xy = topo_prev.aabb.xy();
    let design_aabb_xy = design.aabb.xy();

    let tolerance = options.tolerance_m;
    let mode = options.mode;
    let bin_count = bins.len();
    let block_count = block_masks.len();

    const PLAN_REVIEW_CHUNK_SIZE: usize = 512;
    let tri_count = topo_actual.triangles.len();
    let num_chunks = tri_count.div_ceil(PLAN_REVIEW_CHUNK_SIZE);

    let per_chunk: Vec<TriPlanAccum> = (0..num_chunks)
        .into_par_iter()
        .map_init(
            || {
                (
                    Vec::<u32>::with_capacity(32),
                    Vec::<u32>::with_capacity(32),
                    Vec::<u32>::with_capacity(16),
                    Vec::<StackPoly2D>::with_capacity(16),
                    Vec::<StackPoly2D>::with_capacity(16),
                    Vec::<StackPoly2D>::with_capacity(16),
                    Vec::<StackPoly2D>::with_capacity(16),
                    Vec::<StackPoly2D>::with_capacity(16),
                    Vec::<StackPoly2D>::with_capacity(16),
                    BlockPartitionBuffers::new(),
                )
            },
            |(
                prev_cands,
                des_cands,
                eval_cands,
                act_uncovered,
                act_scratch,
                act_prev_pieces,
                out_of_des_rem,
                out_of_des_scratch,
                in_des_pieces,
                block_bufs,
            ),
             chunk_idx| {
                let start = chunk_idx * PLAN_REVIEW_CHUNK_SIZE;
                let end = (start + PLAN_REVIEW_CHUNK_SIZE).min(tri_count);
                let mut acc = TriPlanAccum::new(bin_count, block_count);

                for ti in start..end {
                    let mut tri_best_neg: Option<HotspotCandidate> = None;
                    let mut tri_best_pos: Option<HotspotCandidate> = None;

                    let &[i0, i1, i2] = &topo_actual.triangles[ti];
                    let (Some(a0), Some(a1), Some(a2)) = (
                        topo_actual.vertex_vec3(i0),
                        topo_actual.vertex_vec3(i1),
                        topo_actual.vertex_vec3(i2),
                    ) else {
                        continue;
                    };

                    let tri_act_bb = triangle_aabb2(a0.xy(), a1.xy(), a2.xy());
                    if let Some(mask) = &eval_mask {
                        if !tri_act_bb.intersects(mask.aabb) {
                            continue;
                        }
                    }

                    let frame = LocalFrame::new(a0);
                    let al0 = Vec3::ZERO;
                    let al1 = frame.to_local(a1);
                    let al2 = frame.to_local(a2);
                    let Some(plane_actual) = PlaneZ::from_triangle_local(al0, al1, al2) else {
                        continue;
                    };
                    let act_tri_poly = clean_convex_poly_local(&StackPoly2D::from_triangle(
                        al0.xy(),
                        al1.xy(),
                        al2.xy(),
                    ));
                    if act_tri_poly.is_empty() {
                        continue;
                    }

                    // 1. Clip actual triangle by eval_boundary (if present) into `act_uncovered`.
                    act_uncovered.clear();
                    if let Some(mask) = &eval_mask {
                        eval_cands.clear();
                        mask.bvh.query_aabb_2d(tri_act_bb, eval_cands);
                        for &ek in eval_cands.iter() {
                            let Some(&[w0, w1, w2]) = mask.triangles.get(ek as usize) else {
                                continue;
                            };
                            let ep = StackPoly2D::from_triangle(
                                frame.to_local_2d(w0),
                                frame.to_local_2d(w1),
                                frame.to_local_2d(w2),
                            );
                            let clipped = clip_convex_by_convex_local(&act_tri_poly, &ep);
                            if !clipped.is_empty() {
                                act_uncovered.push(clipped);
                            }
                        }
                        if act_uncovered.is_empty() {
                            continue;
                        }
                    } else {
                        act_uncovered.push(act_tri_poly);
                    }

                    // 2. Subtract topo_prev triangles from `act_uncovered`:
                    //    - inside pieces = `topo_actual ∩ topo_prev` -> evaluate In-Design vs Out-of-Design
                    //    - remaining pieces = `topo_actual \ topo_prev` -> `new_cleared_area_m2`
                    if tri_act_bb.intersects(prev_aabb_xy) {
                        prev_cands.clear();
                        prev_bvh.query_aabb_2d(tri_act_bb, prev_cands);

                        for &pi in prev_cands.iter() {
                            if act_uncovered.is_empty() {
                                break;
                            }
                            let Some(&[p0i, p1i, p2i]) = topo_prev.triangles.get(pi as usize)
                            else {
                                continue;
                            };
                            let (Some(p0), Some(p1), Some(p2)) = (
                                topo_prev.vertex_vec3(p0i),
                                topo_prev.vertex_vec3(p1i),
                                topo_prev.vertex_vec3(p2i),
                            ) else {
                                continue;
                            };
                            let tri_prev_bb = triangle_aabb2(p0.xy(), p1.xy(), p2.xy());
                            let Some(pair_bb) = aabb2_intersection(tri_act_bb, tri_prev_bb) else {
                                continue;
                            };

                            let pl0 = frame.to_local(p0);
                            let pl1 = frame.to_local(p1);
                            let pl2 = frame.to_local(p2);
                            let Some(plane_prev) = PlaneZ::from_triangle_local(pl0, pl1, pl2)
                            else {
                                continue;
                            };

                            subtract_triangle_from_polys_local(
                                act_uncovered,
                                act_scratch,
                                act_prev_pieces,
                                [pl0.xy(), pl1.xy(), pl2.xy()],
                            );
                            if act_prev_pieces.is_empty() {
                                continue;
                            }

                            // 3. Partition `act_prev_pieces` into In-Design vs Out-of-Design via design BVH.
                            out_of_des_rem.clear();
                            out_of_des_rem.extend_from_slice(act_prev_pieces);

                            if pair_bb.intersects(design_aabb_xy) {
                                des_cands.clear();
                                design_bvh.query_aabb_2d(pair_bb, des_cands);

                                for &di in des_cands.iter() {
                                    if out_of_des_rem.is_empty() {
                                        break;
                                    }
                                    let Some(&[d0i, d1i, d2i]) = design.triangles.get(di as usize)
                                    else {
                                        continue;
                                    };
                                    let (Some(d0), Some(d1), Some(d2)) = (
                                        design.vertex_vec3(d0i),
                                        design.vertex_vec3(d1i),
                                        design.vertex_vec3(d2i),
                                    ) else {
                                        continue;
                                    };
                                    let tri_des_bb = triangle_aabb2(d0.xy(), d1.xy(), d2.xy());
                                    if !pair_bb.intersects(tri_des_bb) {
                                        continue;
                                    }

                                    let dl0 = frame.to_local(d0);
                                    let dl1 = frame.to_local(d1);
                                    let dl2 = frame.to_local(d2);
                                    let Some(plane_design) =
                                        PlaneZ::from_triangle_local(dl0, dl1, dl2)
                                    else {
                                        continue;
                                    };

                                    subtract_triangle_from_polys_local(
                                        out_of_des_rem,
                                        out_of_des_scratch,
                                        in_des_pieces,
                                        [dl0.xy(), dl1.xy(), dl2.xy()],
                                    );

                                    for piece in in_des_pieces.iter() {
                                        let mut ctx = BinHotspotCtx {
                                            bin_edges: &bin_edges,
                                            bins_acc: &mut acc.bins,
                                            frame,
                                            best_neg: &mut tri_best_neg,
                                            best_pos: &mut tri_best_pos,
                                        };
                                        match mode {
                                            PlanReviewMode::Cut => accumulate_cut_in_design_zone(
                                                piece,
                                                plane_actual,
                                                plane_prev,
                                                plane_design,
                                                tolerance,
                                                &mut acc.total.in_design,
                                                Some(&mut ctx),
                                            ),
                                            PlanReviewMode::Fill => accumulate_fill_in_design_zone(
                                                piece,
                                                plane_actual,
                                                plane_prev,
                                                plane_design,
                                                tolerance,
                                                &mut acc.total.in_design,
                                                Some(&mut ctx),
                                            ),
                                        }
                                        if !block_masks.is_empty() {
                                            distribute_to_blocks(
                                                piece,
                                                mode,
                                                true,
                                                plane_actual,
                                                plane_prev,
                                                Some(plane_design),
                                                tolerance,
                                                frame,
                                                &block_masks,
                                                &mut acc.blocks,
                                                block_bufs,
                                            );
                                        }
                                    }
                                }
                            }

                            // Remaining pieces in `out_of_des_rem` are exact Out-of-Design.
                            for piece in out_of_des_rem.iter() {
                                let mut ctx = BinHotspotCtx {
                                    bin_edges: &bin_edges,
                                    bins_acc: &mut acc.bins,
                                    frame,
                                    best_neg: &mut tri_best_neg,
                                    best_pos: &mut tri_best_pos,
                                };
                                match mode {
                                    PlanReviewMode::Cut => accumulate_cut_out_of_design_zone(
                                        piece,
                                        plane_actual,
                                        plane_prev,
                                        tolerance,
                                        &mut acc.total.out_of_design,
                                        Some(&mut ctx),
                                    ),
                                    PlanReviewMode::Fill => accumulate_fill_out_of_design_zone(
                                        piece,
                                        plane_actual,
                                        plane_prev,
                                        tolerance,
                                        &mut acc.total.out_of_design,
                                        Some(&mut ctx),
                                    ),
                                }
                                if !block_masks.is_empty() {
                                    distribute_to_blocks(
                                        piece,
                                        mode,
                                        false,
                                        plane_actual,
                                        plane_prev,
                                        None,
                                        tolerance,
                                        frame,
                                        &block_masks,
                                        &mut acc.blocks,
                                        block_bufs,
                                    );
                                }
                            }
                        }
                    }

                    // 4. Anything left in `act_uncovered` is `topo_actual` outside `topo_prev`.
                    for rem_poly in act_uncovered.iter() {
                        acc.new_cleared_area += polygon_area_2d_local(rem_poly);
                    }

                    if let Some(c) = tri_best_neg {
                        acc.neg_hotspots.push(c);
                    }
                    if let Some(c) = tri_best_pos {
                        acc.pos_hotspots.push(c);
                    }
                }

                acc
            },
        )
        .collect();

    // Sequential deterministic Neumaier reduction in chunk index order.
    let mut total_zone = NeumaierZone::default();
    let mut bin_area_sums = vec![NeumaierSum::default(); bin_count];
    let mut bin_vol_sums = vec![NeumaierSum::default(); bin_count];
    let mut block_zones: Vec<NeumaierZone> = (0..if block_count > 0 { block_count + 1 } else { 0 })
        .map(|_| NeumaierZone::default())
        .collect();
    let mut new_cleared_sum = NeumaierSum::default();
    let mut neg_cands: Vec<HotspotCandidate> = Vec::new();
    let mut pos_cands: Vec<HotspotCandidate> = Vec::new();

    for tri_acc in &per_chunk {
        total_zone.add(&tri_acc.total);
        for (i, b) in tri_acc.bins.iter().enumerate() {
            bin_area_sums[i].add(b.area);
            bin_vol_sums[i].add(b.vol);
        }
        for (i, bz) in tri_acc.blocks.iter().enumerate() {
            block_zones[i].add(bz);
        }
        new_cleared_sum.add(tri_acc.new_cleared_area);
        neg_cands.extend_from_slice(&tri_acc.neg_hotspots);
        pos_cands.extend_from_slice(&tri_acc.pos_hotspots);
    }

    let totals = total_zone.finish(mode);

    let elevation_classes: Vec<DzClassGeomResult> = bins
        .into_iter()
        .enumerate()
        .map(|(i, bin)| DzClassGeomResult {
            bin,
            area_m2: bin_area_sums[i].total(),
            volume_bcm: bin_vol_sums[i].total(),
        })
        .collect();

    let mut per_block = Vec::new();
    if !options.blocks.is_empty() {
        for (i, bz) in block_zones.into_iter().enumerate() {
            let metrics = bz.finish(mode);
            if zone_total_area(&metrics) > 0.0 {
                let block_name = if i < options.blocks.len() {
                    options.blocks[i].label.clone()
                } else {
                    "Outside Master Block".to_string()
                };
                per_block.push(PlanReviewBlockGeomResult {
                    block_name,
                    metrics,
                });
            }
        }
    }

    // Deterministic hotspot NMS extraction.
    let (neg_kind, pos_kind) = match mode {
        PlanReviewMode::Cut => (HotspotKind::Overdig, HotspotKind::Underdig),
        PlanReviewMode::Fill => (HotspotKind::Overfill, HotspotKind::Underfill),
    };

    neg_cands.sort_by(|a, b| {
        a.dz_m
            .total_cmp(&b.dz_m)
            .then_with(|| a.x.total_cmp(&b.x))
            .then_with(|| a.y.total_cmp(&b.y))
    });
    pos_cands.sort_by(|a, b| {
        b.dz_m
            .total_cmp(&a.dz_m)
            .then_with(|| a.x.total_cmp(&b.x))
            .then_with(|| a.y.total_cmp(&b.y))
    });

    let mut hotspots = Vec::new();
    let min_sep = options.hotspot_min_sep_m;
    let max_per_kind = options.max_hotspots_per_kind;

    let find_block_name = |x: f64, y: f64| -> Option<String> {
        if options.blocks.is_empty() {
            return None;
        }
        let pt = Vec2::new(x, y);
        for blk in options.blocks {
            if blk.polygon.contains_point_2d(pt) {
                return Some(blk.label.clone());
            }
        }
        Some("Outside Master Block".to_string())
    };

    for (kind, cands) in [(neg_kind, &neg_cands), (pos_kind, &pos_cands)] {
        if max_per_kind == 0 {
            continue;
        }
        let mut picked: Vec<(f64, f64)> = Vec::with_capacity(max_per_kind);
        for cand in cands {
            if picked
                .iter()
                .any(|&(px, py)| (cand.x - px).hypot(cand.y - py) < min_sep)
            {
                continue;
            }
            picked.push((cand.x, cand.y));
            hotspots.push(HotspotGeomResult {
                kind,
                x: cand.x,
                y: cand.y,
                dz_m: cand.dz_m,
                in_design: cand.in_design,
                block_name: find_block_name(cand.x, cand.y),
            });
            if picked.len() >= max_per_kind {
                break;
            }
        }
    }

    Ok(PlanReviewGeomResult {
        mode,
        tolerance_m: tolerance,
        totals,
        elevation_classes,
        per_block,
        hotspots,
        new_cleared_area_m2: new_cleared_sum.total(),
    })
}

// ============================================================================
// Adaptive Grid Sampler for `rc-viewer/2` & 2D Cartographic Rendering
// ============================================================================

/// Compute the automatic evaluation grid extent from the 3 TIN surfaces and optional `eval_boundary`.
///
/// Uses `eval_boundary`'s AABB when provided; otherwise uses `design`'s AABB expanded by
/// `max(10% of max dimension, 20 m)`, constrained to the overlap of `topo_prev` and `topo_actual`.
pub fn compute_auto_grid_extent(
    topo_prev: &TinMesh,
    design: &TinMesh,
    topo_actual: &TinMesh,
    eval_boundary: Option<&BoundaryPolygon>,
) -> Result<Aabb2, GeomError> {
    if topo_prev.triangles.is_empty()
        || design.triangles.is_empty()
        || topo_actual.triangles.is_empty()
    {
        return Err(GeomError::EmptyInput);
    }

    if let Some(bnd) = eval_boundary {
        return bnd.aabb().ok_or_else(|| {
            GeomError::InvalidBoundaryPolygon("could not compute eval_boundary AABB".to_string())
        });
    }

    let des_bb = design.aabb.xy();
    let span = (des_bb.max.x - des_bb.min.x).max(des_bb.max.y - des_bb.min.y);
    let margin = (0.10 * span).max(20.0);
    let expanded = Aabb2::new(
        Vec2::new(des_bb.min.x - margin, des_bb.min.y - margin),
        Vec2::new(des_bb.max.x + margin, des_bb.max.y + margin),
    );

    let prev_bb = topo_prev.aabb.xy();
    let act_bb = topo_actual.aabb.xy();
    if let Some(topo_overlap) = aabb2_intersection(prev_bb, act_bb) {
        if let Some(clamped) = aabb2_intersection(expanded, topo_overlap) {
            return Ok(clamped);
        }
    }

    Ok(des_bb)
}

/// Select the finest grid spacing from `AUTO_GRID_SPACINGS` satisfying `max(nx, ny) <= VIEWER_MAX_CELLS`.
pub fn initial_auto_spacing(extent: Aabb2) -> f64 {
    let max_dim = (extent.max.x - extent.min.x)
        .max(extent.max.y - extent.min.y)
        .max(0.0);
    for &ds in AUTO_GRID_SPACINGS {
        let cells = (max_dim / ds).ceil().max(1.0) as usize;
        if cells <= VIEWER_MAX_CELLS {
            return ds;
        }
    }
    (max_dim / (VIEWER_MAX_CELLS as f64)).ceil().max(10.0)
}

/// Sample `z_topo_prev`, `z_design`, `z_target`, `z_actual`, `dz`, and `design_mask` on a regular grid
/// using `FlatBvh` + `rayon`. Uncovered cells store `f64::NAN` and `design_mask = 0`.
pub fn sample_plan_review_grid(
    topo_prev: &TinMesh,
    design: &TinMesh,
    topo_actual: &TinMesh,
    mode: PlanReviewMode,
    extent: Aabb2,
    ds: f64,
) -> Result<PlanReviewGrid, GeomError> {
    if !ds.is_finite() || ds <= 0.0 {
        return Err(GeomError::InvalidGridCellSize(ds));
    }
    if topo_prev.triangles.is_empty()
        || design.triangles.is_empty()
        || topo_actual.triangles.is_empty()
    {
        return Err(GeomError::EmptyInput);
    }
    if !extent.min.is_finite()
        || !extent.max.is_finite()
        || extent.min.x > extent.max.x
        || extent.min.y > extent.max.y
    {
        return Err(GeomError::InvalidParameter(
            "invalid grid extent (non-finite or min > max)".to_string(),
        ));
    }

    let width = extent.max.x - extent.min.x;
    let height = extent.max.y - extent.min.y;
    let nx_f = (width / ds).ceil().max(1.0);
    let ny_f = (height / ds).ceil().max(1.0);
    if !nx_f.is_finite()
        || !ny_f.is_finite()
        || nx_f > (MAX_SAMPLE_GRID_CELLS as f64)
        || ny_f > (MAX_SAMPLE_GRID_CELLS as f64)
    {
        return Err(GeomError::InvalidParameter(format!(
            "plan review grid dimensions ({nx_f} x {ny_f}) exceed maximum supported cell count"
        )));
    }
    let nx = nx_f as usize;
    let ny = ny_f as usize;
    let total_cells = nx
        .checked_mul(ny)
        .ok_or_else(|| GeomError::InvalidParameter("grid cell count overflow".to_string()))?;
    if total_cells > MAX_SAMPLE_GRID_CELLS {
        return Err(GeomError::InvalidParameter(format!(
            "plan review grid cell count {total_cells} exceeds maximum {MAX_SAMPLE_GRID_CELLS}"
        )));
    }

    let xi: Vec<f64> = (0..nx)
        .map(|c| extent.min.x + (c as f64 + 0.5) * ds)
        .collect();
    let yi: Vec<f64> = (0..ny)
        .map(|r| extent.min.y + (r as f64 + 0.5) * ds)
        .collect();

    let prev_bvh = FlatBvh::build(topo_prev);
    let design_bvh = FlatBvh::build(design);
    let actual_bvh = FlatBvh::build(topo_actual);

    let cells: Vec<(f64, f64, f64, f64, f64, u8)> = (0..total_cells)
        .into_par_iter()
        .map(|idx| {
            let r = idx / nx;
            let c = idx % nx;
            let pt = Vec2::new(xi[c], yi[r]);

            let z_prev_opt = prev_bvh.query_point_xy(topo_prev, pt).map(|(_, z)| z);
            let z_des_opt = design_bvh.query_point_xy(design, pt).map(|(_, z)| z);
            let z_act_opt = actual_bvh.query_point_xy(topo_actual, pt).map(|(_, z)| z);

            let z_prev = z_prev_opt.unwrap_or(f64::NAN);
            let z_des = z_des_opt.unwrap_or(f64::NAN);
            let z_act = z_act_opt.unwrap_or(f64::NAN);

            let in_design = z_prev_opt.is_some() && z_des_opt.is_some();
            let design_mask = u8::from(in_design);

            let z_target = match (mode, z_prev_opt, z_des_opt) {
                (PlanReviewMode::Cut, Some(zp), Some(zd)) => zp.min(zd),
                (PlanReviewMode::Fill, Some(zp), Some(zd)) => zp.max(zd),
                (_, Some(zp), None) => zp,
                _ => f64::NAN,
            };

            let dz = match (mode, z_prev_opt, z_act_opt) {
                (PlanReviewMode::Cut, Some(_), Some(za)) if z_target.is_finite() => {
                    let raw = za - z_target;
                    if !in_design && raw > 0.0 {
                        0.0
                    } else {
                        raw
                    }
                }
                (PlanReviewMode::Fill, Some(zp), Some(za)) if z_target.is_finite() => {
                    let z_act_fill = za.max(zp);
                    z_target - z_act_fill
                }
                _ => f64::NAN,
            };

            (z_prev, z_des, z_target, z_act, dz, design_mask)
        })
        .collect();

    let mut z_topo_prev = Vec::with_capacity(total_cells);
    let mut z_design = Vec::with_capacity(total_cells);
    let mut z_target = Vec::with_capacity(total_cells);
    let mut z_actual = Vec::with_capacity(total_cells);
    let mut dz = Vec::with_capacity(total_cells);
    let mut design_mask = Vec::with_capacity(total_cells);

    for (zp, zd, zt, za, d, m) in cells {
        z_topo_prev.push(zp);
        z_design.push(zd);
        z_target.push(zt);
        z_actual.push(za);
        dz.push(d);
        design_mask.push(m);
    }

    Ok(PlanReviewGrid {
        mode,
        nx,
        ny,
        ds,
        extent,
        xi,
        yi,
        z_topo_prev,
        z_design,
        z_target,
        z_actual,
        dz,
        design_mask,
    })
}

/// Sample a single `TinMesh` onto an existing `(xi, yi)` row-major grid (`ny * nx`) in parallel,
/// returning `f64::NAN` outside the TIN footprint.
pub fn sample_tin_on_grid(tin: &TinMesh, xi: &[f64], yi: &[f64]) -> Vec<f64> {
    let nx = xi.len();
    let ny = yi.len();
    let total = nx.saturating_mul(ny);
    if total == 0 || tin.triangles.is_empty() {
        return vec![f64::NAN; total];
    }
    let bvh = FlatBvh::build(tin);
    (0..total)
        .into_par_iter()
        .map(|idx| {
            let r = idx / nx;
            let c = idx % nx;
            bvh.query_point_xy(tin, Vec2::new(xi[c], yi[r]))
                .map_or(f64::NAN, |(_, z)| z)
        })
        .collect()
}
