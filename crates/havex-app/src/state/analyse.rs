use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use havex_geom::{
    intersect_ray_plane_z0, measure_point_to_point, measure_polyline,
    measure_surface_area_in_polygon, measure_surface_profile, pick_vertical,
    slice_surface_with_bvh, BoundaryPolygon, FlatBvh, PointToPointMetrics, Polyline3D,
    PolylineMetrics, SectionPolyline, SlopeDirection, SnapHit, SnapIndex,
    SurfaceAreaInPolygonMetrics, SurfaceProfileMetrics, SurfaceSectionProfile, TextAnnotation,
    TextKind, TinMesh, Vec2, Vec3,
};
use havex_io::{write_analyse_csv_with_delimiter, write_analyse_dxf, AnalyseCsvSection};
use havex_render::{Camera64, LineGeometry, LineKind, LineStyle, ProjectionMode};

use crate::worker::JobRequest;

use super::{
    AppError, AppState, BoundaryLayerState, InteractionMode, Measure3DResult, PickResult,
    MEASURE_OVERLAY_ID,
};

/// Default snap search radius in screen pixels.
pub const DEFAULT_SNAP_RADIUS_PX: f64 = 12.0;

/// Minimum allowed snap search radius in screen pixels.
pub const MIN_SNAP_RADIUS_PX: f64 = 2.0;

/// Maximum allowed snap search radius in screen pixels.
pub const MAX_SNAP_RADIUS_PX: f64 = 64.0;

/// Default grade exceedance threshold (%) for surface profile analysis.
pub const DEFAULT_GRADE_THRESHOLD_PERCENT: f64 = 10.0;

/// Maximum grade exceedance threshold (%) accepted by UI controls.
pub const MAX_GRADE_THRESHOLD_PERCENT: f64 = 1000.0;

/// Surfaces with triangle count `<= ANALYSE_SYNC_TRIANGLE_THRESHOLD` compute profile/area
/// synchronously; larger surfaces dispatch to the background `rayon` worker.
pub const ANALYSE_SYNC_TRIANGLE_THRESHOLD: usize = 20_000;

/// Identifies which Analyse measurement mode produced the currently active result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalyseMeasurementKind {
    PointToPoint,
    Polyline,
}

/// Elevation readout at a picked Analyse point for one displayed resident surface.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyseSurfaceElevationEntry {
    pub surface_id: String,
    pub surface_name: String,
    pub z: Option<f64>,
    /// Elevation difference `z - reference_z` (meters) against the reference surface at this point.
    pub delta_z_from_ref: Option<f64>,
}

/// Multi-surface elevation readouts at a single picked Analyse point (`P1`, `P2`, or `#1..#N`).
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysePointSurfaceElevations {
    pub label: String,
    pub point: Vec3,
    pub reference_z: Option<f64>,
    pub surfaces: Vec<AnalyseSurfaceElevationEntry>,
}

/// Structured key/value row shared between the Analyse dock panel, copy buttons, and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyseTableRow {
    pub label: String,
    pub value: String,
}

/// Format structured Analyse summary rows as tab-separated lines (`label\tvalue`).
pub fn format_analyse_rows_tsv(rows: &[AnalyseTableRow]) -> String {
    let mut out = String::new();
    for (idx, row) in rows.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&row.label);
        out.push('\t');
        out.push_str(&row.value);
    }
    out
}

/// Source primitive that produced a picked Analyse point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapSourceKind {
    Surface,
    Vertex,
    Segment,
    PlaneZ0,
}

impl SnapSourceKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Surface => "Surface",
            Self::Vertex => "Vertex",
            Self::Segment => "Segment",
            Self::PlaneZ0 => "Plane Z=0",
        }
    }
}

/// Exact `f64` UTM point picked by an Analyse tool along with its snap provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct PickedAnalysePoint {
    pub position: Vec3,
    pub source: SnapSourceKind,
    pub layer_name: Option<String>,
}

/// Snap dispatch mode for viewport point picking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapQueryMode {
    /// Left click: priority Vertex > Segment > Surface > Plane Z=0 (only enabled toggles).
    Auto,
    /// Bare `S` hotkey: force nearest Vertex within radius, falling back to Plane Z=0.
    ForceVertex,
    /// Bare `E` hotkey: force nearest Segment within radius, falling back to Plane Z=0.
    ForceSegment,
}

/// Live hover preview candidates shown in the 3D viewport during Analyse modes.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyseHoverPreview {
    /// Point that left-click would pick under current snap toggles.
    pub primary: Option<PickedAnalysePoint>,
    /// Nearest Vertex candidate within radius (for `S` hotkey preview).
    pub vertex_candidate: Option<PickedAnalysePoint>,
    /// Nearest Segment candidate within radius (for `E` hotkey preview).
    pub segment_candidate: Option<PickedAnalysePoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LayerSnapFingerprint {
    elevation_z_bits: u64,
    points_len: usize,
    strings_len: usize,
    features_len: usize,
    last_access_tick: u64,
}

struct CachedLayerSnapIndex {
    fingerprint: LayerSnapFingerprint,
    index: SnapIndex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HoverCacheKey {
    sx_px: i32,
    sy_px: i32,
    vw_px: i32,
    vh_px: i32,
    cam_target_bits: [u64; 3],
    cam_dist_bits: u64,
    cam_yaw_bits: u64,
    cam_pitch_bits: u64,
    cam_proj_ortho: bool,
    snap_flags: u8,
    radius_bits: u64,
}

/// State for Ribbon `Analyse` tools (Point-to-Point, Polyline/Area, snap settings, profile & lazy index cache).
pub struct AnalyseState {
    pub snap_surface: bool,
    pub snap_vertex: bool,
    pub snap_segment: bool,
    pub snap_radius_px: f64,
    pub active_measurement_kind: Option<AnalyseMeasurementKind>,
    pub p1_info: Option<PickedAnalysePoint>,
    pub p2_info: Option<PickedAnalysePoint>,
    pub p2p_metrics: Option<PointToPointMetrics>,
    pub polyline_points: Vec<PickedAnalysePoint>,
    pub polyline_closed: bool,
    pub polyline_finished: bool,
    pub polyline_metrics: Option<PolylineMetrics>,
    /// Manual reference surface ID override (`None` = Auto: follows first hit surface, fallback first displayed).
    pub profile_surface_id: Option<String>,
    /// Effective resolved reference surface ID used for the current profile/area metrics.
    pub resolved_profile_surface_id: Option<String>,
    /// Effective resolved reference surface display name.
    pub resolved_profile_surface_name: Option<String>,
    /// Grade threshold (%) for highlighting steep intervals along the reference surface profile.
    pub grade_threshold_percent: f64,
    /// Sliced surface profile along the active measurement path on the reference surface.
    pub surface_profile: Option<SurfaceSectionProfile>,
    /// Quantitative metrics derived from [`Self::surface_profile`].
    pub surface_profile_metrics: Option<SurfaceProfileMetrics>,
    /// 3D TIN surface area inside a closed polyline (`>= 3` points) on the reference surface.
    pub surface_area_metrics: Option<SurfaceAreaInPolygonMetrics>,
    /// Vertical elevations at each picked point across all displayed resident surfaces + ΔZ.
    pub point_surface_elevations: Vec<AnalysePointSurfaceElevations>,
    /// Monotonic generation counter to discard stale background worker outcomes.
    pub analyse_job_generation: u64,
    /// When `Some(gen)`, emits a `RESULT` block to Feedback once worker generation `gen` completes.
    pub pending_result_log_generation: Option<u64>,
    /// Worker job ID of the currently in-flight `ComputeAnalyseSurfaceMetrics` job, if any.
    pub analyse_job_id: Option<u64>,
    /// True while a background `ComputeAnalyseSurfaceMetrics` job is in flight for the latest generation.
    pub is_computing_surface_metrics: bool,
    /// Triangle count threshold at or below which surface profile/area runs synchronously.
    pub sync_triangle_threshold: usize,
    pub hover_preview: Option<AnalyseHoverPreview>,
    last_hover_key: Option<HoverCacheKey>,
    snap_index_cache: HashMap<String, CachedLayerSnapIndex>,
}

impl Default for AnalyseState {
    fn default() -> Self {
        Self {
            snap_surface: true,
            snap_vertex: false,
            snap_segment: false,
            snap_radius_px: DEFAULT_SNAP_RADIUS_PX,
            active_measurement_kind: None,
            p1_info: None,
            p2_info: None,
            p2p_metrics: None,
            polyline_points: Vec::new(),
            polyline_closed: false,
            polyline_finished: false,
            polyline_metrics: None,
            profile_surface_id: None,
            resolved_profile_surface_id: None,
            resolved_profile_surface_name: None,
            grade_threshold_percent: DEFAULT_GRADE_THRESHOLD_PERCENT,
            surface_profile: None,
            surface_profile_metrics: None,
            surface_area_metrics: None,
            point_surface_elevations: Vec::new(),
            analyse_job_generation: 0,
            pending_result_log_generation: None,
            analyse_job_id: None,
            is_computing_surface_metrics: false,
            sync_triangle_threshold: ANALYSE_SYNC_TRIANGLE_THRESHOLD,
            hover_preview: None,
            last_hover_key: None,
            snap_index_cache: HashMap::new(),
        }
    }
}

impl AnalyseState {
    /// Invalidate cached `SnapIndex` for a single layer (call on geometry change, removal, or eviction).
    pub fn invalidate_layer(&mut self, layer_id: &str) {
        self.snap_index_cache.remove(layer_id);
        self.last_hover_key = None;
    }

    /// Invalidate all cached layer `SnapIndex` entries (call on project reload / clear).
    pub fn invalidate_all(&mut self) {
        self.snap_index_cache.clear();
        self.last_hover_key = None;
    }

    /// Number of layers currently holding a cached `SnapIndex` (useful for diagnostics/tests).
    pub fn cached_snap_index_count(&self) -> usize {
        self.snap_index_cache.len()
    }

    /// Returns `true` if `layer_id` currently has a warm cached `SnapIndex`.
    pub fn has_cached_snap_index(&self, layer_id: &str) -> bool {
        self.snap_index_cache.contains_key(layer_id)
    }

    /// Clear hover preview and cache key.
    pub fn clear_hover(&mut self) {
        self.hover_preview = None;
        self.last_hover_key = None;
    }

    /// Clear active P2P metadata, polyline points/metrics, and surface profile/elevation caches.
    pub fn clear_measurements(&mut self) {
        self.active_measurement_kind = None;
        self.p1_info = None;
        self.p2_info = None;
        self.p2p_metrics = None;
        self.polyline_points.clear();
        self.polyline_finished = false;
        self.polyline_metrics = None;
        self.resolved_profile_surface_id = None;
        self.resolved_profile_surface_name = None;
        self.surface_profile = None;
        self.surface_profile_metrics = None;
        self.surface_area_metrics = None;
        self.point_surface_elevations.clear();
        self.analyse_job_generation = self.analyse_job_generation.wrapping_add(1);
        self.pending_result_log_generation = None;
        self.analyse_job_id = None;
        self.is_computing_surface_metrics = false;
    }

    /// Returns `true` if any P2P or Polyline point is currently active.
    pub fn has_any_points(&self) -> bool {
        self.p1_info.is_some() || self.p2_info.is_some() || !self.polyline_points.is_empty()
    }
}

fn boundary_fingerprint(bnd: &BoundaryLayerState) -> LayerSnapFingerprint {
    let (points_len, strings_len) = bnd.raw_data.as_ref().map_or((0, 0), |r| {
        (r.points.points.len(), r.strings.polylines.len())
    });
    LayerSnapFingerprint {
        elevation_z_bits: bnd.elevation_z.to_bits(),
        points_len,
        strings_len,
        features_len: bnd.features.len(),
        last_access_tick: bnd.last_access_tick,
    }
}

fn build_boundary_snap_index(bnd: &BoundaryLayerState) -> Option<SnapIndex> {
    let mut points: Vec<Vec3> = Vec::new();
    let mut owned_polylines: Vec<(Vec<Vec3>, bool)> = Vec::new();

    if let Some(ref raw) = bnd.raw_data {
        points.reserve(raw.points.points.len());
        for &pt in &raw.points.points {
            let z = if pt.z.is_finite() {
                pt.z
            } else {
                bnd.elevation_z
            };
            let p = Vec3::new(pt.x, pt.y, z);
            if p.is_finite() {
                points.push(p);
            }
        }
        for poly in &raw.strings.polylines {
            if poly.vertices.is_empty() {
                continue;
            }
            let verts: Vec<Vec3> = poly
                .vertices
                .iter()
                .filter_map(|&pt| {
                    let z = if pt.z.is_finite() {
                        pt.z
                    } else {
                        bnd.elevation_z
                    };
                    let p = Vec3::new(pt.x, pt.y, z);
                    p.is_finite().then_some(p)
                })
                .collect();
            if !verts.is_empty() {
                owned_polylines.push((verts, poly.closed));
            }
        }
    }

    for feat in &bnd.features {
        if !feat.polygon.exterior.is_empty() {
            let ext: Vec<Vec3> = feat
                .polygon
                .exterior
                .iter()
                .enumerate()
                .filter_map(|(i, &p2)| {
                    let z = feat.exterior_vertex_z(i, bnd.elevation_z);
                    let p = Vec3::new(p2.x, p2.y, z);
                    p.is_finite().then_some(p)
                })
                .collect();
            if !ext.is_empty() {
                owned_polylines.push((ext, true));
            }
        }
        for (hole_idx, hole) in feat.polygon.holes.iter().enumerate() {
            if hole.is_empty() {
                continue;
            }
            let ring: Vec<Vec3> = hole
                .iter()
                .enumerate()
                .filter_map(|(i, &p2)| {
                    let z = feat.hole_vertex_z(hole_idx, i, bnd.elevation_z);
                    let p = Vec3::new(p2.x, p2.y, z);
                    p.is_finite().then_some(p)
                })
                .collect();
            if !ring.is_empty() {
                owned_polylines.push((ring, true));
            }
        }
    }

    let poly_slices: Vec<(&[Vec3], bool)> = owned_polylines
        .iter()
        .map(|(verts, closed)| (verts.as_slice(), *closed))
        .collect();

    SnapIndex::build(&points, &poly_slices).ok()
}

fn project_world_to_screen_f64(
    camera: &Camera64,
    vp: glam::DMat4,
    world: Vec3,
    viewport_w: f64,
    viewport_h: f64,
) -> Option<(f64, f64)> {
    let origin = camera.project_origin;
    let p_rtc = glam::DVec4::new(
        world.x - origin[0],
        world.y - origin[1],
        world.z - origin[2],
        1.0,
    );
    let clip = vp * p_rtc;
    if !clip.w.is_finite() || clip.w <= 1e-9 {
        return None;
    }
    let ndc_z = clip.z / clip.w;
    if !(0.0..=1.0).contains(&ndc_z) {
        return None;
    }
    let sx = ((clip.x / clip.w) + 1.0) * 0.5 * viewport_w;
    let sy = (1.0 - (clip.y / clip.w)) * 0.5 * viewport_h;
    if sx.is_finite() && sy.is_finite() {
        Some((sx, sy))
    } else {
        None
    }
}

fn world_radius_for_depth(camera: &Camera64, depth_m: f64, viewport_h: f64, radius_px: f64) -> f64 {
    let vh = viewport_h.max(1.0);
    match camera.projection {
        ProjectionMode::Perspective => {
            let d = depth_m.clamp(camera.near.max(1e-3), camera.far.max(1.0));
            2.0 * d * (0.5 * camera.fov_y_rad).tan() * (radius_px / vh)
        }
        ProjectionMode::Orthographic => 2.0 * camera.ortho_half_height() * (radius_px / vh),
    }
}

fn estimate_layer_max_depth(camera: &Camera64, bnd: &BoundaryLayerState) -> f64 {
    let Some(aabb) = bnd.bounds_aabb else {
        return camera.distance.max(1.0) * 2.0;
    };
    let xs = [aabb.min.x, aabb.max.x];
    let ys = [aabb.min.y, aabb.max.y];
    let zs = [aabb.min.z, aabb.max.z];
    let mut max_d = camera.near.max(1.0);
    for &x in &xs {
        for &y in &ys {
            for &z in &zs {
                let d = camera.view_depth_world(Vec3::new(x, y, z));
                if d.is_finite() && d > max_d {
                    max_d = d;
                }
            }
        }
    }
    max_d.min(camera.far.max(1.0))
}

#[derive(Debug, Clone)]
struct RankedCandidate {
    point: PickedAnalysePoint,
    screen_dist_px: f64,
    ray_t: f64,
}

fn is_better_screen_candidate(
    cand_dist_px: f64,
    cand_ray_t: f64,
    current: &Option<RankedCandidate>,
) -> bool {
    let Some(cur) = current else {
        return true;
    };
    const PX_TIE_EPS: f64 = 1e-6;
    if (cand_dist_px - cur.screen_dist_px).abs() > PX_TIE_EPS {
        cand_dist_px < cur.screen_dist_px
    } else {
        cand_ray_t < cur.ray_t
    }
}

impl AppState {
    /// Invalidate cached `SnapIndex` for a boundary layer (when modified, removed, or evicted).
    pub fn invalidate_snap_index_for_layer(&mut self, layer_id: &str) {
        self.analyse.invalidate_layer(layer_id);
    }

    /// Ensure cached `SnapIndex` exists for each displayed, non-Cold boundary layer.
    /// NEVER hydrates Cold layers.
    fn ensure_displayed_boundary_snap_indices(&mut self) {
        let mut live_ids: Vec<String> = Vec::new();
        for bnd in &self.boundaries {
            if !bnd.is_displayed() || bnd.is_cold() {
                continue;
            }
            live_ids.push(bnd.id.clone());
            let fp = boundary_fingerprint(bnd);
            let needs_build = self
                .analyse
                .snap_index_cache
                .get(&bnd.id)
                .is_none_or(|c| c.fingerprint != fp);
            if needs_build {
                if let Some(index) = build_boundary_snap_index(bnd) {
                    self.analyse.snap_index_cache.insert(
                        bnd.id.clone(),
                        CachedLayerSnapIndex {
                            fingerprint: fp,
                            index,
                        },
                    );
                }
            }
        }

        // Prune evicted/removed layers from cache so stale Cold/deleted data never lingers.
        self.analyse
            .snap_index_cache
            .retain(|id, _| self.boundaries.iter().any(|b| b.id == *id && !b.is_cold()));
        let _ = live_ids;
    }

    /// Query nearest Vertex and Segment candidates across displayed, non-Cold CAD/boundary layers
    /// plus the 3 vertices and 3 edges of the hit TIN triangle under cursor.
    fn query_vertex_and_segment_candidates(
        &mut self,
        screen: [f64; 2],
        viewport: [f64; 2],
        surface_hit: Option<&PickResult>,
        want_vertex: bool,
        want_segment: bool,
    ) -> Result<(Option<PickedAnalysePoint>, Option<PickedAnalysePoint>), AppError> {
        let [screen_x, screen_y] = screen;
        let [viewport_w, viewport_h] = viewport;
        if !want_vertex && !want_segment {
            return Ok((None, None));
        }
        let radius_px = self
            .analyse
            .snap_radius_px
            .clamp(MIN_SNAP_RADIUS_PX, MAX_SNAP_RADIUS_PX);
        let ray = self
            .camera
            .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
        let vp = self
            .camera
            .view_proj_reverse_z_f64(viewport_w / viewport_h)?;

        self.ensure_displayed_boundary_snap_indices();

        let mut best_vertex: Option<RankedCandidate> = None;
        let mut best_segment: Option<RankedCandidate> = None;

        let try_record = |hit: SnapHit,
                          source: SnapSourceKind,
                          layer_name: &str,
                          slot: &mut Option<RankedCandidate>| {
            let Some((px, py)) =
                project_world_to_screen_f64(&self.camera, vp, hit.position, viewport_w, viewport_h)
            else {
                return;
            };
            let screen_dist_px = (px - screen_x).hypot(py - screen_y);
            if screen_dist_px > radius_px {
                return;
            }
            if is_better_screen_candidate(screen_dist_px, hit.ray_t, slot) {
                *slot = Some(RankedCandidate {
                    point: PickedAnalysePoint {
                        position: hit.position,
                        source,
                        layer_name: Some(layer_name.to_string()),
                    },
                    screen_dist_px,
                    ray_t: hit.ray_t,
                });
            }
        };

        // 1. Displayed, non-Cold CAD / boundary layers via lazy SnapIndex.
        for bnd in &self.boundaries {
            if !bnd.is_displayed() || bnd.is_cold() {
                continue;
            }
            let Some(cached) = self.analyse.snap_index_cache.get(&bnd.id) else {
                continue;
            };
            if cached.index.is_empty() {
                continue;
            }
            let max_depth = estimate_layer_max_depth(&self.camera, bnd);
            let search_radius_m =
                world_radius_for_depth(&self.camera, max_depth, viewport_h, radius_px) * 1.1;

            if want_vertex {
                if let Ok(Some(hit)) = cached.index.query_nearest_vertex(ray, search_radius_m) {
                    try_record(hit, SnapSourceKind::Vertex, &bnd.name, &mut best_vertex);
                }
            }
            if want_segment {
                if let Ok(Some(hit)) = cached.index.query_nearest_segment(ray, search_radius_m) {
                    try_record(hit, SnapSourceKind::Segment, &bnd.name, &mut best_segment);
                }
            }
        }

        // 2. Hit TIN triangle (3 vertices + 3 edges) under cursor — never hydrates Cold surfaces.
        if let Some(pick) = surface_hit {
            if let Some(surf) = self
                .surfaces
                .iter()
                .find(|s| s.id == pick.layer_id && s.is_displayed())
            {
                if let Some(tin) = surf.active_tin() {
                    if let Some(&[i0, i1, i2]) = tin.triangles.get(pick.triangle_index as usize) {
                        if let (Some(&a), Some(&b), Some(&c)) = (
                            tin.vertices.get(i0 as usize),
                            tin.vertices.get(i1 as usize),
                            tin.vertices.get(i2 as usize),
                        ) {
                            let tri = [
                                Vec3::from_array(a),
                                Vec3::from_array(b),
                                Vec3::from_array(c),
                            ];
                            if let Ok(tri_idx) = SnapIndex::build(&[], &[(&tri, true)]) {
                                let tri_depth = pick.t.max(self.camera.near);
                                let search_radius_m = world_radius_for_depth(
                                    &self.camera,
                                    tri_depth * 1.1,
                                    viewport_h,
                                    radius_px,
                                ) * 1.1;
                                if want_vertex {
                                    if let Ok(Some(hit)) =
                                        tri_idx.query_nearest_vertex(ray, search_radius_m)
                                    {
                                        try_record(
                                            hit,
                                            SnapSourceKind::Vertex,
                                            &surf.name,
                                            &mut best_vertex,
                                        );
                                    }
                                }
                                if want_segment {
                                    if let Ok(Some(hit)) =
                                        tri_idx.query_nearest_segment(ray, search_radius_m)
                                    {
                                        try_record(
                                            hit,
                                            SnapSourceKind::Segment,
                                            &surf.name,
                                            &mut best_segment,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        Ok((best_vertex.map(|c| c.point), best_segment.map(|c| c.point)))
    }

    fn make_hover_cache_key(
        &self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
    ) -> HoverCacheKey {
        let snap_flags = (u8::from(self.analyse.snap_surface))
            | (u8::from(self.analyse.snap_vertex) << 1)
            | (u8::from(self.analyse.snap_segment) << 2);
        HoverCacheKey {
            sx_px: screen_x.round() as i32,
            sy_px: screen_y.round() as i32,
            vw_px: viewport_w.round() as i32,
            vh_px: viewport_h.round() as i32,
            cam_target_bits: [
                self.camera.target_rtc.x.to_bits(),
                self.camera.target_rtc.y.to_bits(),
                self.camera.target_rtc.z.to_bits(),
            ],
            cam_dist_bits: self.camera.distance.to_bits(),
            cam_yaw_bits: self.camera.yaw_rad.to_bits(),
            cam_pitch_bits: self.camera.pitch_rad.to_bits(),
            cam_proj_ortho: self.camera.projection == ProjectionMode::Orthographic,
            snap_flags,
            radius_bits: self.analyse.snap_radius_px.to_bits(),
        }
    }

    /// Update hover snap preview for Analyse modes (cached so idle cursor costs ~0 ms).
    pub fn update_analyse_hover_preview(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        surface_hit: Option<&PickResult>,
    ) -> Result<(), AppError> {
        let key = self.make_hover_cache_key(screen_x, screen_y, viewport_w, viewport_h);
        if self.analyse.last_hover_key == Some(key) {
            return Ok(());
        }

        let (vertex_candidate, segment_candidate) = self.query_vertex_and_segment_candidates(
            [screen_x, screen_y],
            [viewport_w, viewport_h],
            surface_hit,
            true,
            true,
        )?;

        let primary = if self.analyse.snap_vertex && vertex_candidate.is_some() {
            vertex_candidate.clone()
        } else if self.analyse.snap_segment && segment_candidate.is_some() {
            segment_candidate.clone()
        } else if self.analyse.snap_surface {
            if let Some(pick) = surface_hit {
                Some(PickedAnalysePoint {
                    position: pick.point,
                    source: SnapSourceKind::Surface,
                    layer_name: Some(pick.layer_name.clone()),
                })
            } else {
                let ray = self
                    .camera
                    .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
                intersect_ray_plane_z0(ray)?.map(|pos| PickedAnalysePoint {
                    position: pos,
                    source: SnapSourceKind::PlaneZ0,
                    layer_name: None,
                })
            }
        } else {
            let ray = self
                .camera
                .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
            intersect_ray_plane_z0(ray)?.map(|pos| PickedAnalysePoint {
                position: pos,
                source: SnapSourceKind::PlaneZ0,
                layer_name: None,
            })
        };

        self.analyse.hover_preview = Some(AnalyseHoverPreview {
            primary,
            vertex_candidate,
            segment_candidate,
        });
        self.analyse.last_hover_key = Some(key);
        Ok(())
    }

    /// Resolve a single Analyse pick at `(screen_x, screen_y)` using the requested [`SnapQueryMode`].
    ///
    /// - `Auto` (left click): Vertex > Segment > Surface > Plane Z=0 (only enabled toggles).
    /// - `ForceVertex` (`S`): nearest Vertex within radius, falling back to Plane Z=0.
    /// - `ForceSegment` (`E`): nearest Segment within radius, falling back to Plane Z=0.
    ///
    /// When falling back to Plane Z=0:
    /// - If the ray hits `Z = 0`, logs an `INFO` entry mentioning `"Plane Z=0"`.
    /// - If the ray is parallel to `Z = 0` or hits behind the camera, logs a `WARN` entry and returns `Ok(None)`.
    pub fn resolve_analyse_pick_screen_f64(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        mode: SnapQueryMode,
    ) -> Result<Option<PickedAnalysePoint>, AppError> {
        let surface_hit = self.pick_screen_f64(screen_x, screen_y, viewport_w, viewport_h)?;

        let (want_vertex, want_segment) = match mode {
            SnapQueryMode::Auto => (self.analyse.snap_vertex, self.analyse.snap_segment),
            SnapQueryMode::ForceVertex => (true, false),
            SnapQueryMode::ForceSegment => (false, true),
        };

        let (vertex_hit, segment_hit) = self.query_vertex_and_segment_candidates(
            [screen_x, screen_y],
            [viewport_w, viewport_h],
            surface_hit.as_ref(),
            want_vertex,
            want_segment,
        )?;

        let direct = match mode {
            SnapQueryMode::Auto => {
                if self.analyse.snap_vertex {
                    if let Some(v) = vertex_hit {
                        return Ok(Some(v));
                    }
                }
                if self.analyse.snap_segment {
                    if let Some(s) = segment_hit {
                        return Ok(Some(s));
                    }
                }
                if self.analyse.snap_surface {
                    surface_hit.map(|pick| PickedAnalysePoint {
                        position: pick.point,
                        source: SnapSourceKind::Surface,
                        layer_name: Some(pick.layer_name),
                    })
                } else {
                    None
                }
            }
            SnapQueryMode::ForceVertex => vertex_hit,
            SnapQueryMode::ForceSegment => segment_hit,
        };

        if let Some(hit) = direct {
            return Ok(Some(hit));
        }

        // Final fallback: intersect ray with horizontal plane Z = 0.
        let ray = self
            .camera
            .screen_to_world_ray(screen_x, screen_y, viewport_w, viewport_h)?;
        match intersect_ray_plane_z0(ray)? {
            Some(pt) => {
                self.log_info(format!(
                    "Snap fallback Plane Z=0: ({:.3}, {:.3}, {:.3})",
                    pt.x, pt.y, pt.z
                ));
                Ok(Some(PickedAnalysePoint {
                    position: pt,
                    source: SnapSourceKind::PlaneZ0,
                    layer_name: None,
                }))
            }
            None => {
                self.log_warn(
                    "Snap fallback Plane Z=0 failed: camera ray is parallel to Z=0 or behind camera — no point recorded.",
                );
                Ok(None)
            }
        }
    }

    /// Resolve a snapped point at `(screen_x, screen_y)` and record it into the active Analyse mode.
    pub fn pick_and_record_analyse_point(
        &mut self,
        screen_x: f64,
        screen_y: f64,
        viewport_w: f64,
        viewport_h: f64,
        mode: SnapQueryMode,
    ) -> Result<Option<PickedAnalysePoint>, AppError> {
        let picked =
            self.resolve_analyse_pick_screen_f64(screen_x, screen_y, viewport_w, viewport_h, mode)?;
        if let Some(ref pt) = picked {
            self.record_analyse_point(pt.clone());
        }
        Ok(picked)
    }

    /// Record a resolved Analyse point into `Measure3D` or `MeasurePolyline`.
    pub fn record_analyse_point(&mut self, picked: PickedAnalysePoint) {
        match self.interaction_mode {
            InteractionMode::MeasurePolyline => {
                self.record_polyline_point(picked);
            }
            _ => {
                self.record_measure_point_with_source(picked);
            }
        }
    }

    /// Record a P2P measurement point preserving its snap provenance and delegating metrics to `havex-geom`.
    pub fn record_measure_point_with_source(&mut self, picked: PickedAnalysePoint) {
        let point = picked.position;
        self.analyse.active_measurement_kind = Some(AnalyseMeasurementKind::PointToPoint);
        if self.measure_start.is_none() || self.measure_end.is_some() {
            self.measure_start = Some(point);
            self.measure_end = None;
            self.measure_result = None;
            self.analyse.p1_info = Some(picked);
            self.analyse.p2_info = None;
            self.analyse.p2p_metrics = None;
            self.analyse.surface_profile = None;
            self.analyse.surface_profile_metrics = None;
            self.analyse.surface_area_metrics = None;
            self.analyse.is_computing_surface_metrics = false;
            self.analyse.pending_result_log_generation = None;
            self.analyse.analyse_job_generation =
                self.analyse.analyse_job_generation.wrapping_add(1);
            self.line_manager.remove_layer_overlays(MEASURE_OVERLAY_ID);
            self.recompute_point_surface_elevations();
            self.status_message = format!(
                "Measure 3D P1 set: ({:.3}, {:.3}, {:.3}) — click second point",
                point.x, point.y, point.z
            );
        } else if let Some(p1) = self.measure_start {
            let res = Measure3DResult::compute(p1, point);
            self.measure_end = Some(point);
            self.measure_result = Some(res);
            self.analyse.p2_info = Some(picked);
            self.analyse.p2p_metrics = measure_point_to_point(p1, point).ok();
            self.rebuild_measure_overlay(p1, point);
            self.status_message = format!(
                "Measure 3D: 3D={:.3} m | 2D={:.3} m | dZ={:+.3} m | Slope={:.2} deg",
                res.distance_3d, res.distance_2d, res.delta_z, res.slope_deg
            );
            self.recompute_analyse_surface_metrics(true);
        }
    }

    /// Swap P1 and P2 of the active Point-to-Point measurement and recompute metrics + 3D overlay.
    pub fn swap_measure_p1_p2(&mut self) -> bool {
        let (Some(p1), Some(p2)) = (self.measure_start, self.measure_end) else {
            return false;
        };
        self.analyse.active_measurement_kind = Some(AnalyseMeasurementKind::PointToPoint);
        self.measure_start = Some(p2);
        self.measure_end = Some(p1);
        std::mem::swap(&mut self.analyse.p1_info, &mut self.analyse.p2_info);
        let res = Measure3DResult::compute(p2, p1);
        self.measure_result = Some(res);
        self.analyse.p2p_metrics = measure_point_to_point(p2, p1).ok();
        self.rebuild_measure_overlay(p2, p1);
        self.status_message = format!(
            "Swapped P1/P2: 3D={:.3} m | 2D={:.3} m | dZ={:+.3} m | Slope={:.2} deg",
            res.distance_3d, res.distance_2d, res.delta_z, res.slope_deg
        );
        self.recompute_analyse_surface_metrics(true);
        true
    }

    /// Append a point to the active Polyline / Area measurement.
    pub fn record_polyline_point(&mut self, picked: PickedAnalysePoint) {
        self.analyse.active_measurement_kind = Some(AnalyseMeasurementKind::Polyline);
        if self.analyse.polyline_finished {
            self.analyse.polyline_points.clear();
            self.analyse.polyline_finished = false;
            self.analyse.polyline_metrics = None;
        }
        let pos = picked.position;
        self.analyse.polyline_points.push(picked);
        self.recompute_polyline_state();
        let count = self.analyse.polyline_points.len();
        self.status_message = format!(
            "Polyline point #{count} set: ({:.3}, {:.3}, {:.3}) — Enter to finish, Backspace to undo",
            pos.x, pos.y, pos.z
        );
    }

    /// Remove the last picked point in the active Polyline (`Backspace` key).
    pub fn pop_analyse_polyline_point(&mut self) -> bool {
        if self.analyse.polyline_points.pop().is_none() {
            return false;
        }
        self.analyse.active_measurement_kind = Some(AnalyseMeasurementKind::Polyline);
        self.analyse.polyline_finished = false;
        self.recompute_polyline_state();
        let count = self.analyse.polyline_points.len();
        self.status_message = format!("Removed last polyline point ({count} remaining).");
        true
    }

    /// Toggle the `Closed` flag on the active Polyline and recompute metrics + 3D overlay.
    pub fn set_analyse_polyline_closed(&mut self, closed: bool) {
        if self.analyse.polyline_closed == closed {
            return;
        }
        self.analyse.polyline_closed = closed;
        if !self.analyse.polyline_points.is_empty() {
            self.analyse.active_measurement_kind = Some(AnalyseMeasurementKind::Polyline);
        }
        self.recompute_polyline_state();
    }

    /// Finish/commit the active Polyline (`Enter` key) and compute final metrics via `havex-geom`.
    pub fn finish_analyse_polyline(&mut self) -> Result<Option<PolylineMetrics>, AppError> {
        if self.analyse.polyline_points.len() < 2 {
            self.status_message =
                "Polyline requires at least 2 points before finishing.".to_string();
            return Ok(None);
        }
        self.analyse.active_measurement_kind = Some(AnalyseMeasurementKind::Polyline);
        let coords: Vec<Vec3> = self
            .analyse
            .polyline_points
            .iter()
            .map(|p| p.position)
            .collect();
        let metrics = measure_polyline(&coords, self.analyse.polyline_closed)?;
        self.analyse.polyline_metrics = Some(metrics.clone());
        self.analyse.polyline_finished = true;
        self.rebuild_polyline_overlay();
        if let Some(area) = metrics.plan_area_m2 {
            self.status_message = format!(
                "Polyline finished ({} pts, closed): Perim 2D={:.3} m | 3D={:.3} m | Area={:.3} m²",
                metrics.point_count, metrics.total_length_2d, metrics.total_length_3d, area
            );
        } else {
            self.status_message = format!(
                "Polyline finished ({} pts): 2D={:.3} m | 3D={:.3} m | dZ={:+.3} m",
                metrics.point_count,
                metrics.total_length_2d,
                metrics.total_length_3d,
                metrics.delta_z_total
            );
        }
        self.recompute_analyse_surface_metrics(true);
        Ok(Some(metrics))
    }

    /// Set manual reference surface override (`None` = Auto: follows first hit surface, fallback first displayed).
    pub fn set_analyse_profile_surface(&mut self, surface_id: Option<String>) {
        if self.analyse.profile_surface_id == surface_id {
            return;
        }
        self.analyse.profile_surface_id = surface_id;
        self.recompute_analyse_surface_metrics(false);
    }

    /// Set grade exceedance threshold (%) for surface profile analysis and immediately refresh metrics.
    pub fn set_analyse_grade_threshold(&mut self, threshold_percent: f64) {
        if !threshold_percent.is_finite() {
            return;
        }
        let clamped = threshold_percent.clamp(0.0, MAX_GRADE_THRESHOLD_PERCENT);
        if (self.analyse.grade_threshold_percent - clamped).abs() <= 1e-12 {
            return;
        }
        self.analyse.grade_threshold_percent = clamped;
        if let Some(ref profile) = self.analyse.surface_profile {
            if !self.analyse.is_computing_surface_metrics {
                if let Some(total_len) = self.active_analyse_plan_length() {
                    self.analyse.surface_profile_metrics =
                        measure_surface_profile(profile, total_len, clamped).ok();
                    return;
                }
            }
        }
        self.recompute_analyse_surface_metrics(false);
    }

    /// Send the active Analyse measurement path (P2P or Polyline) to Cross-Section 2D and trigger slicing.
    pub fn open_analyse_in_cross_section(&mut self) -> Result<bool, AppError> {
        let Some((pts_3d, _closed)) = self.active_analyse_path_3d() else {
            return Ok(false);
        };
        if pts_3d.len() < 2 {
            return Ok(false);
        }
        let pts_2d = dedup_2d_path(&pts_3d);
        if pts_2d.len() < 2 {
            return Ok(false);
        }
        let line = SectionPolyline::new(pts_2d)?;
        self.section.draft_points = pts_3d;
        self.section.active_line = Some(line);
        self.section.needs_fit_view = true;
        self.rebuild_section_line_overlay();
        self.dispatch_slice_section()?;
        Ok(true)
    }

    /// Recompute multi-surface point elevations, reference surface profile, and optional closed-polygon TIN area.
    pub fn recompute_analyse_surface_metrics(&mut self, log_result_on_complete: bool) {
        self.analyse.analyse_job_generation = self.analyse.analyse_job_generation.wrapping_add(1);
        let generation = self.analyse.analyse_job_generation;
        self.analyse.pending_result_log_generation = None;
        self.analyse.is_computing_surface_metrics = false;

        let resolved = self.resolve_profile_surface();
        self.analyse.resolved_profile_surface_id =
            resolved.as_ref().map(|(id, _, _, _)| id.clone());
        self.analyse.resolved_profile_surface_name =
            resolved.as_ref().map(|(_, name, _, _)| name.clone());

        self.recompute_point_surface_elevations();

        let Some((pts_3d, is_closed_polygon)) = self.active_analyse_path_3d() else {
            self.analyse.surface_profile = None;
            self.analyse.surface_profile_metrics = None;
            self.analyse.surface_area_metrics = None;
            return;
        };

        let path_2d = dedup_2d_path(&pts_3d);
        let line = if path_2d.len() >= 2 {
            SectionPolyline::new(path_2d).ok()
        } else {
            None
        };

        let polygon = if is_closed_polygon {
            let poly_2d = self.active_closed_polygon_exterior_2d();
            if poly_2d.len() >= 3 {
                Some(BoundaryPolygon {
                    exterior: poly_2d,
                    holes: Vec::new(),
                })
            } else {
                None
            }
        } else {
            None
        };

        let (Some((surface_id, surface_name, tin, bvh)), Some(line)) = (resolved, line) else {
            self.analyse.surface_profile = None;
            self.analyse.surface_profile_metrics = None;
            self.analyse.surface_area_metrics = None;
            if log_result_on_complete {
                self.emit_analyse_result_to_feedback();
            }
            return;
        };

        let threshold = self.analyse.grade_threshold_percent;
        if tin.triangle_count() <= self.analyse.sync_triangle_threshold {
            let profile = slice_surface_with_bvh(&surface_name, &tin, &bvh, &line);
            let profile_metrics =
                measure_surface_profile(&profile, line.total_length(), threshold).ok();
            let surface_area_metrics = polygon
                .as_ref()
                .and_then(|poly| measure_surface_area_in_polygon(&tin, &bvh, poly).ok());
            self.analyse.resolved_profile_surface_id = Some(surface_id);
            self.analyse.resolved_profile_surface_name = Some(surface_name);
            self.analyse.surface_profile = Some(profile);
            self.analyse.surface_profile_metrics = profile_metrics;
            self.analyse.surface_area_metrics = surface_area_metrics;
            if log_result_on_complete {
                self.emit_analyse_result_to_feedback();
            }
        } else {
            self.analyse.is_computing_surface_metrics = true;
            if log_result_on_complete {
                self.analyse.pending_result_log_generation = Some(generation);
            }
            let status = self.worker.submit(
                "Analyse Surface Profile",
                JobRequest::ComputeAnalyseSurfaceMetrics {
                    generation,
                    surface_id,
                    surface_name,
                    tin,
                    bvh,
                    line,
                    polygon,
                    grade_threshold_percent: threshold,
                },
            );
            self.analyse.analyse_job_id = Some(status.job_id);
            self.active_job = Some(status);
        }
    }

    /// Apply a completed background `ComputeAnalyseSurfaceMetrics` worker outcome.
    pub(super) fn apply_analyse_surface_metrics_result(
        &mut self,
        generation: u64,
        surface_id: String,
        surface_name: String,
        profile: SurfaceSectionProfile,
        profile_metrics: SurfaceProfileMetrics,
        surface_area_metrics: Option<SurfaceAreaInPolygonMetrics>,
    ) {
        if generation != self.analyse.analyse_job_generation {
            return;
        }
        self.analyse.resolved_profile_surface_id = Some(surface_id);
        self.analyse.resolved_profile_surface_name = Some(surface_name);
        self.analyse.surface_profile = Some(profile);
        self.analyse.surface_profile_metrics = Some(profile_metrics);
        self.analyse.surface_area_metrics = surface_area_metrics;
        self.analyse.analyse_job_id = None;
        self.analyse.is_computing_surface_metrics = false;
        if self.analyse.pending_result_log_generation == Some(generation) {
            self.analyse.pending_result_log_generation = None;
            self.emit_analyse_result_to_feedback();
        }
    }

    /// Emit the formatted Analyse `RESULT` block into the Feedback Console once.
    pub(super) fn emit_analyse_result_to_feedback(&mut self) {
        if let Some(block) = self.format_analyse_result_block() {
            self.log_result(block);
        }
    }

    /// Effective active Analyse measurement kind (P2P vs Polyline).
    pub fn effective_analyse_kind(&self) -> Option<AnalyseMeasurementKind> {
        if let Some(kind) = self.analyse.active_measurement_kind {
            match kind {
                AnalyseMeasurementKind::PointToPoint
                    if self.analyse.p2p_metrics.is_some()
                        || self.analyse.p1_info.is_some()
                        || self.measure_start.is_some() =>
                {
                    return Some(AnalyseMeasurementKind::PointToPoint);
                }
                AnalyseMeasurementKind::Polyline if !self.analyse.polyline_points.is_empty() => {
                    return Some(AnalyseMeasurementKind::Polyline);
                }
                _ => {}
            }
        }
        if self.analyse.p2p_metrics.is_some() || self.analyse.p1_info.is_some() {
            Some(AnalyseMeasurementKind::PointToPoint)
        } else if !self.analyse.polyline_points.is_empty() {
            Some(AnalyseMeasurementKind::Polyline)
        } else {
            None
        }
    }

    /// Returns `true` when there are at least 2 active points suitable for Cross-Section 2D.
    pub fn can_open_analyse_in_cross_section(&self) -> bool {
        self.active_analyse_path_3d()
            .is_some_and(|(pts, _)| dedup_2d_path(&pts).len() >= 2)
    }

    /// Build structured summary rows for the Analyse panel (shared by UI Copy and automated tests).
    pub fn analyse_summary_rows(&self) -> Vec<AnalyseTableRow> {
        let mut rows = Vec::new();
        match self.effective_analyse_kind() {
            Some(AnalyseMeasurementKind::PointToPoint) => {
                if let Some(ref m) = self.analyse.p2p_metrics {
                    rows.push(AnalyseTableRow {
                        label: "P1 (E, N, Z)".to_string(),
                        value: format_point_with_source(m.p1, self.analyse.p1_info.as_ref()),
                    });
                    rows.push(AnalyseTableRow {
                        label: "P2 (E, N, Z)".to_string(),
                        value: format_point_with_source(m.p2, self.analyse.p2_info.as_ref()),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Midpoint (E, N, Z)".to_string(),
                        value: format!(
                            "{:.3}, {:.3}, {:.3}",
                            m.midpoint.x, m.midpoint.y, m.midpoint.z
                        ),
                    });
                    rows.push(AnalyseTableRow {
                        label: "ΔE / ΔN / ΔZ (m)".to_string(),
                        value: format!("{:+.3} / {:+.3} / {:+.3}", m.delta_e, m.delta_n, m.delta_z),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Distance 2D (Plan)".to_string(),
                        value: format!("{:.3} m", m.distance_2d),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Distance 3D (Slope)".to_string(),
                        value: format!("{:.3} m", m.distance_3d),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Bearing (Grid N)".to_string(),
                        value: match (m.bearing_deg, m.bearing_dms) {
                            (Some(deg), Some(dms)) => format!("{deg:.3}° ({dms})"),
                            (Some(deg), None) => format!("{deg:.3}°"),
                            _ => "-".to_string(),
                        },
                    });
                    rows.push(AnalyseTableRow {
                        label: "Back Bearing".to_string(),
                        value: m
                            .back_bearing_deg
                            .map_or_else(|| "-".to_string(), |b| format!("{b:.3}°")),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Grade (%)".to_string(),
                        value: m
                            .grade_percent
                            .map_or_else(|| "Vertical".to_string(), |g| format!("{g:+.2} %")),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Slope Ratio (1:n)".to_string(),
                        value: m
                            .slope_ratio
                            .map_or_else(|| "-".to_string(), |r| format!("1:{r:.2}")),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Slope Angle & Dir".to_string(),
                        value: match m.slope_angle_deg {
                            Some(ang) => {
                                format!("{ang:+.2}° ({})", slope_dir_label(m.slope_direction))
                            }
                            None => slope_dir_label(m.slope_direction).to_string(),
                        },
                    });
                }
            }
            Some(AnalyseMeasurementKind::Polyline) => {
                if let Some(ref m) = self.analyse.polyline_metrics {
                    rows.push(AnalyseTableRow {
                        label: "Points".to_string(),
                        value: format!(
                            "{} ({})",
                            m.point_count,
                            if m.closed { "Closed" } else { "Open" }
                        ),
                    });
                    if let (Some(p2d), Some(p3d)) = (m.perimeter_2d, m.perimeter_3d) {
                        rows.push(AnalyseTableRow {
                            label: "Perimeter 2D".to_string(),
                            value: format!("{p2d:.3} m"),
                        });
                        rows.push(AnalyseTableRow {
                            label: "Perimeter 3D".to_string(),
                            value: format!("{p3d:.3} m"),
                        });
                    } else {
                        rows.push(AnalyseTableRow {
                            label: "Total Length 2D".to_string(),
                            value: format!("{:.3} m", m.total_length_2d),
                        });
                        rows.push(AnalyseTableRow {
                            label: "Total Length 3D".to_string(),
                            value: format!("{:.3} m", m.total_length_3d),
                        });
                    }
                    rows.push(AnalyseTableRow {
                        label: "ΔZ Total (Start→End)".to_string(),
                        value: format!("{:+.3} m", m.delta_z_total),
                    });
                    rows.push(AnalyseTableRow {
                        label: "Elevation Min / Max".to_string(),
                        value: format!("{:.3} m / {:.3} m", m.z_min, m.z_max),
                    });
                    if let Some(area) = m.plan_area_m2 {
                        rows.push(AnalyseTableRow {
                            label: "Plan Area (2D)".to_string(),
                            value: format!("{area:.3} m² ({:.4} ha)", area / 10_000.0),
                        });
                    }
                    if let Some(ref sa) = self.analyse.surface_area_metrics {
                        rows.push(AnalyseTableRow {
                            label: "Surface Area (3D TIN)".to_string(),
                            value: format!(
                                "{:.3} m² (plan covered {:.3} m²)",
                                sa.surface_area_3d_m2, sa.covered_plan_area_2d_m2
                            ),
                        });
                    }
                    if let Some(c) = m.plan_centroid {
                        rows.push(AnalyseTableRow {
                            label: "Plan Centroid (E, N)".to_string(),
                            value: format!("{:.3}, {:.3}", c.x, c.y),
                        });
                    }
                }
            }
            None => {}
        }

        if let (Some(sname), Some(pm)) = (
            self.analyse.resolved_profile_surface_name.as_deref(),
            self.analyse.surface_profile_metrics.as_ref(),
        ) {
            rows.push(AnalyseTableRow {
                label: "Reference Surface".to_string(),
                value: sname.to_string(),
            });
            rows.push(AnalyseTableRow {
                label: "Surface Length 3D".to_string(),
                value: format!("{:.3} m", pm.surface_length_3d_m),
            });
            rows.push(AnalyseTableRow {
                label: "Surface Coverage".to_string(),
                value: format!(
                    "{:.1} % ({:.3} m)",
                    pm.coverage_percent, pm.covered_plan_length_m
                ),
            });
            rows.push(AnalyseTableRow {
                label: "Profile Grade Min / Max".to_string(),
                value: match (pm.min_grade, pm.max_grade) {
                    (Some(mn), Some(mx)) => format!(
                        "{:+.2}% @ Ch {:.2}m / {:+.2}% @ Ch {:.2}m",
                        mn.grade_percent, mn.mid_chainage, mx.grade_percent, mx.mid_chainage
                    ),
                    _ => "-".to_string(),
                },
            });
            rows.push(AnalyseTableRow {
                label: format!(
                    "Grade > {:.1}% Ranges",
                    self.analyse.grade_threshold_percent
                ),
                value: format!("{} range(s)", pm.grade_exceedances.len()),
            });
        }

        rows
    }

    /// Format a deterministic, copy-ready multi-line `RESULT` block for the Feedback Console.
    pub fn format_analyse_result_block(&self) -> Option<String> {
        let kind = self.effective_analyse_kind()?;
        let mut lines: Vec<String> = Vec::new();
        match kind {
            AnalyseMeasurementKind::PointToPoint => {
                let m = self.analyse.p2p_metrics.as_ref()?;
                lines.push("=== ANALYSE RESULT: POINT-TO-POINT ===".to_string());
                lines.push(format!(
                    "P1       : {}",
                    format_point_with_source(m.p1, self.analyse.p1_info.as_ref())
                ));
                lines.push(format!(
                    "P2       : {}",
                    format_point_with_source(m.p2, self.analyse.p2_info.as_ref())
                ));
                lines.push(format!(
                    "Midpoint : ({:.3}, {:.3}, {:.3})",
                    m.midpoint.x, m.midpoint.y, m.midpoint.z
                ));
                lines.push(format!(
                    "Delta    : dE={:+.3} m | dN={:+.3} m | dZ={:+.3} m",
                    m.delta_e, m.delta_n, m.delta_z
                ));
                lines.push(format!(
                    "Distance : 2D={:.3} m | 3D={:.3} m",
                    m.distance_2d, m.distance_3d
                ));
                let bearing_str = match (m.bearing_deg, m.bearing_dms) {
                    (Some(deg), Some(dms)) => format!("{deg:.3}° ({dms})"),
                    (Some(deg), None) => format!("{deg:.3}°"),
                    _ => "-".to_string(),
                };
                let back_str = m
                    .back_bearing_deg
                    .map_or_else(|| "-".to_string(), |b| format!("{b:.3}°"));
                lines.push(format!("Bearing  : {bearing_str} | Back: {back_str}"));
                let grade_str = m
                    .grade_percent
                    .map_or_else(|| "Vertical".to_string(), |g| format!("{g:+.2}%"));
                let ratio_str = m
                    .slope_ratio
                    .map_or_else(|| "-".to_string(), |r| format!("1:{r:.2}"));
                let angle_str = m
                    .slope_angle_deg
                    .map_or_else(|| "-".to_string(), |a| format!("{a:+.2}°"));
                lines.push(format!(
                    "Slope    : Grade={grade_str} | Ratio={ratio_str} | Angle={angle_str} ({})",
                    slope_dir_label(m.slope_direction)
                ));
            }
            AnalyseMeasurementKind::Polyline => {
                let m = self.analyse.polyline_metrics.as_ref()?;
                lines.push(format!(
                    "=== ANALYSE RESULT: POLYLINE ({} pts, {}) ===",
                    m.point_count,
                    if m.closed { "Closed" } else { "Open" }
                ));
                if let (Some(p2d), Some(p3d)) = (m.perimeter_2d, m.perimeter_3d) {
                    lines.push(format!("Perimeter: 2D={p2d:.3} m | 3D={p3d:.3} m"));
                } else {
                    lines.push(format!(
                        "Length   : 2D={:.3} m | 3D={:.3} m",
                        m.total_length_2d, m.total_length_3d
                    ));
                }
                lines.push(format!(
                    "Elevation: dZ={:+.3} m | Zmin={:.3} m | Zmax={:.3} m",
                    m.delta_z_total, m.z_min, m.z_max
                ));
                if let Some(area) = m.plan_area_m2 {
                    lines.push(format!(
                        "Plan Area: {:.3} m² ({:.4} ha)",
                        area,
                        area / 10_000.0
                    ));
                }
                if let Some(ref sa) = self.analyse.surface_area_metrics {
                    lines.push(format!(
                        "Surf Area: {:.3} m² (covered plan {:.3} m²)",
                        sa.surface_area_3d_m2, sa.covered_plan_area_2d_m2
                    ));
                }
                if let Some(c) = m.plan_centroid {
                    lines.push(format!("Centroid : ({:.3}, {:.3})", c.x, c.y));
                }
                if !m.segments.is_empty() {
                    lines.push("Segments :".to_string());
                    for seg in &m.segments {
                        let brg = seg
                            .bearing_deg
                            .map_or_else(|| "-".to_string(), |b| format!("{b:.2}°"));
                        let grd = seg
                            .grade_percent
                            .map_or_else(|| "Vert".to_string(), |g| format!("{g:+.2}%"));
                        lines.push(format!(
                            "  #{:<2} dE={:+.3} dN={:+.3} dZ={:+.3} | 2D={:.3}m 3D={:.3}m | Brg={brg} | Grd={grd}",
                            seg.index + 1,
                            seg.delta_e,
                            seg.delta_n,
                            seg.delta_z,
                            seg.distance_2d,
                            seg.distance_3d
                        ));
                    }
                }
                if !m.vertex_angles.is_empty() {
                    lines.push("Interior Angles :".to_string());
                    for va in &m.vertex_angles {
                        let a2 = va
                            .angle_2d_deg
                            .map_or_else(|| "-".to_string(), |a| format!("{a:.2}°"));
                        let a3 = va
                            .angle_3d_deg
                            .map_or_else(|| "-".to_string(), |a| format!("{a:.2}°"));
                        lines.push(format!("  V{:<2} 2D={a2} | 3D={a3}", va.vertex_index + 1));
                    }
                }
            }
        }

        if let (Some(sname), Some(pm)) = (
            self.analyse.resolved_profile_surface_name.as_deref(),
            self.analyse.surface_profile_metrics.as_ref(),
        ) {
            lines.push(format!(
                "Profile ({sname}): 3D={:.3} m | Coverage={:.1}% | Threshold={:.1}%",
                pm.surface_length_3d_m, pm.coverage_percent, self.analyse.grade_threshold_percent
            ));
            if let (Some(mn), Some(mx)) = (pm.min_grade, pm.max_grade) {
                lines.push(format!(
                    "  Grade  : Min={:+.2}% @ Ch {:.2}m | Max={:+.2}% @ Ch {:.2}m",
                    mn.grade_percent, mn.mid_chainage, mx.grade_percent, mx.mid_chainage
                ));
            }
            if !pm.grade_exceedances.is_empty() {
                for (i, exc) in pm.grade_exceedances.iter().enumerate() {
                    lines.push(format!(
                        "  Exc #{}: Ch {:.2}–{:.2} m (len {:.2} m, peak {:.2}%)",
                        i + 1,
                        exc.start_chainage,
                        exc.end_chainage,
                        exc.plan_length_m,
                        exc.peak_abs_grade_percent
                    ));
                }
            }
        }

        if !self.analyse.point_surface_elevations.is_empty()
            && self
                .analyse
                .point_surface_elevations
                .iter()
                .any(|p| !p.surfaces.is_empty())
        {
            lines.push("Multi-Surface Elevations:".to_string());
            for pt_el in &self.analyse.point_surface_elevations {
                let parts: Vec<String> = pt_el
                    .surfaces
                    .iter()
                    .map(|s| match (s.z, s.delta_z_from_ref) {
                        (Some(z), Some(dz)) if dz.abs() > 1e-6 => {
                            format!("{}={z:.3}m (dZ={dz:+.3}m)", s.surface_name)
                        }
                        (Some(z), _) => format!("{}={z:.3}m", s.surface_name),
                        (None, _) => format!("{}=N/A", s.surface_name),
                    })
                    .collect();
                lines.push(format!("  {}: {}", pt_el.label, parts.join(" | ")));
            }
        }

        Some(lines.join("\n"))
    }

    /// Export the active Analyse measurement (Summary, Points, optional Segments, Surface Profile,
    /// and Multi-Surface Elevations) to a CSV file with full `f64` coordinates (6 decimals).
    pub fn export_analyse_csv(&self, path: &Path) -> Result<(), AppError> {
        let kind = self.effective_analyse_kind().ok_or_else(|| {
            AppError::InvalidParameter("No active Analyse measurement to export".to_string())
        })?;
        let summary_rows = self.analyse_summary_rows();
        if summary_rows.is_empty() {
            return Err(AppError::InvalidParameter(
                "No active Analyse measurement to export".to_string(),
            ));
        }

        let mut sections: Vec<AnalyseCsvSection<'_>> = Vec::new();
        sections.push(AnalyseCsvSection {
            title: "Summary",
            headers: &["Metric", "Value"],
            rows: summary_rows
                .into_iter()
                .map(|r| vec![r.label, r.value])
                .collect(),
        });

        let mut point_rows: Vec<Vec<String>> = Vec::new();
        match kind {
            AnalyseMeasurementKind::PointToPoint => {
                if let Some(ref m) = self.analyse.p2p_metrics {
                    point_rows.push(vec![
                        "P1".to_string(),
                        format!("{:.6}", m.p1.x),
                        format!("{:.6}", m.p1.y),
                        format!("{:.6}", m.p1.z),
                        format_source_label(self.analyse.p1_info.as_ref()),
                    ]);
                    point_rows.push(vec![
                        "P2".to_string(),
                        format!("{:.6}", m.p2.x),
                        format!("{:.6}", m.p2.y),
                        format!("{:.6}", m.p2.z),
                        format_source_label(self.analyse.p2_info.as_ref()),
                    ]);
                }
            }
            AnalyseMeasurementKind::Polyline => {
                for (idx, pt) in self.analyse.polyline_points.iter().enumerate() {
                    point_rows.push(vec![
                        format!("#{}", idx + 1),
                        format!("{:.6}", pt.position.x),
                        format!("{:.6}", pt.position.y),
                        format!("{:.6}", pt.position.z),
                        format_source_label(Some(pt)),
                    ]);
                }
            }
        }
        if !point_rows.is_empty() {
            sections.push(AnalyseCsvSection {
                title: "Points",
                headers: &["Point", "Easting_m", "Northing_m", "Elevation_m", "Source"],
                rows: point_rows,
            });
        }

        if kind == AnalyseMeasurementKind::Polyline {
            if let Some(ref poly) = self.analyse.polyline_metrics {
                if !poly.segments.is_empty() {
                    let seg_rows = poly
                        .segments
                        .iter()
                        .map(|seg| {
                            vec![
                                format!("{}", seg.index + 1),
                                format!("{:.6}", seg.delta_e),
                                format!("{:.6}", seg.delta_n),
                                format!("{:.6}", seg.delta_z),
                                format!("{:.6}", seg.distance_2d),
                                format!("{:.6}", seg.distance_3d),
                                seg.bearing_deg
                                    .map_or_else(String::new, |b| format!("{b:.4}")),
                                seg.grade_percent
                                    .map_or_else(String::new, |g| format!("{g:.4}")),
                            ]
                        })
                        .collect();
                    sections.push(AnalyseCsvSection {
                        title: "Segments",
                        headers: &[
                            "Segment",
                            "dE_m",
                            "dN_m",
                            "dZ_m",
                            "Dist2D_m",
                            "Dist3D_m",
                            "Bearing_deg",
                            "Grade_pct",
                        ],
                        rows: seg_rows,
                    });
                }
                if !poly.vertex_angles.is_empty() {
                    let angle_rows: Vec<Vec<String>> = poly
                        .vertex_angles
                        .iter()
                        .map(|va| {
                            vec![
                                format!("V{}", va.vertex_index + 1),
                                format!("{:.6}", va.position.x),
                                format!("{:.6}", va.position.y),
                                format!("{:.6}", va.position.z),
                                va.angle_2d_deg
                                    .map_or_else(String::new, |a| format!("{a:.4}")),
                                va.angle_3d_deg
                                    .map_or_else(String::new, |a| format!("{a:.4}")),
                            ]
                        })
                        .collect();
                    sections.push(AnalyseCsvSection {
                        title: "Interior Angles",
                        headers: &[
                            "Vertex",
                            "Easting_m",
                            "Northing_m",
                            "Elevation_m",
                            "Angle2D_deg",
                            "Angle3D_deg",
                        ],
                        rows: angle_rows,
                    });
                }
            }
        }

        if let Some(ref profile) = self.analyse.surface_profile {
            let mut prof_rows = Vec::new();
            for (seg_idx, seg) in profile.segments.iter().enumerate() {
                for s in &seg.samples {
                    prof_rows.push(vec![
                        format!("{seg_idx}"),
                        format!("{:.6}", s.chainage),
                        format!("{:.6}", s.easting),
                        format!("{:.6}", s.northing),
                        format!("{:.6}", s.z),
                    ]);
                }
            }
            if !prof_rows.is_empty() {
                sections.push(AnalyseCsvSection {
                    title: "Surface Profile",
                    headers: &[
                        "Segment",
                        "Chainage_m",
                        "Easting_m",
                        "Northing_m",
                        "Elevation_m",
                    ],
                    rows: prof_rows,
                });
            }
        }

        let mut multi_rows = Vec::new();
        for pt_el in &self.analyse.point_surface_elevations {
            for s in &pt_el.surfaces {
                multi_rows.push(vec![
                    pt_el.label.clone(),
                    s.surface_name.clone(),
                    s.z.map_or_else(String::new, |z| format!("{z:.6}")),
                    s.delta_z_from_ref
                        .map_or_else(String::new, |dz| format!("{dz:.6}")),
                ]);
            }
        }
        if !multi_rows.is_empty() {
            sections.push(AnalyseCsvSection {
                title: "Multi-Surface Elevations",
                headers: &["Point", "Surface", "Elevation_m", "DeltaZ_m"],
                rows: multi_rows,
            });
        }

        let delim = self.project_settings.export.csv_delimiter.as_char();
        write_analyse_csv_with_delimiter(path, &sections, delim)?;
        Ok(())
    }

    /// Export the active Analyse measurement as a 3D ASCII DXF R12 file (full `f64` coordinates,
    /// no local shift) containing the measurement 3D line/polyline, optional surface profile,
    /// and a primary metric `TEXT` annotation.
    pub fn export_analyse_dxf(&self, path: &Path) -> Result<(), AppError> {
        let kind = self.effective_analyse_kind().ok_or_else(|| {
            AppError::InvalidParameter("No active Analyse measurement to export".to_string())
        })?;

        let mut polylines: Vec<Polyline3D> = Vec::new();
        let mut labels: Vec<TextAnnotation> = Vec::new();

        match kind {
            AnalyseMeasurementKind::PointToPoint => {
                let m = self.analyse.p2p_metrics.as_ref().ok_or_else(|| {
                    AppError::InvalidParameter(
                        "No completed Point-to-Point measurement to export".to_string(),
                    )
                })?;
                polylines.push(Polyline3D {
                    vertices: vec![m.p1, m.p2],
                    closed: false,
                    layer: "ANALYSE_P2P".to_string(),
                    string_id: None,
                });
                let grade_str = m
                    .grade_percent
                    .map_or_else(|| "Vert".to_string(), |g| format!("{g:+.2}%"));
                let text = format!(
                    "2D={:.3}m 3D={:.3}m dZ={:+.3}m Grd={grade_str}",
                    m.distance_2d, m.distance_3d, m.delta_z
                );
                let height = (m.distance_2d * 0.03).clamp(0.5, 10.0);
                labels.push(TextAnnotation {
                    position: m.midpoint,
                    text,
                    height,
                    rotation_deg: 0.0,
                    layer: "ANALYSE_LABEL".to_string(),
                    kind: TextKind::Text,
                });
            }
            AnalyseMeasurementKind::Polyline => {
                let m = self.analyse.polyline_metrics.as_ref().ok_or_else(|| {
                    AppError::InvalidParameter(
                        "No active Polyline measurement to export".to_string(),
                    )
                })?;
                let verts: Vec<Vec3> = self
                    .analyse
                    .polyline_points
                    .iter()
                    .map(|p| p.position)
                    .collect();
                if verts.len() < 2 {
                    return Err(AppError::InvalidParameter(
                        "Polyline requires at least 2 points to export".to_string(),
                    ));
                }
                polylines.push(Polyline3D {
                    vertices: verts.clone(),
                    closed: m.closed,
                    layer: "ANALYSE_POLYLINE".to_string(),
                    string_id: None,
                });
                let z_mid = 0.5 * (m.z_min + m.z_max);
                let label_pos = if m.closed {
                    m.plan_centroid
                        .map(|c| Vec3::new(c.x, c.y, z_mid))
                        .unwrap_or_else(|| verts[verts.len() / 2])
                } else {
                    verts[verts.len() / 2]
                };
                let text = match (m.closed, m.plan_area_m2, m.perimeter_2d, m.perimeter_3d) {
                    (true, Some(area), Some(p2d), Some(p3d)) => {
                        format!("Area={area:.3}m2 Perim2D={p2d:.3}m 3D={p3d:.3}m")
                    }
                    _ => format!(
                        "Len2D={:.3}m Len3D={:.3}m dZ={:+.3}m",
                        m.total_length_2d, m.total_length_3d, m.delta_z_total
                    ),
                };
                let height = (m.total_length_2d * 0.025).clamp(0.5, 10.0);
                labels.push(TextAnnotation {
                    position: label_pos,
                    text,
                    height,
                    rotation_deg: 0.0,
                    layer: "ANALYSE_LABEL".to_string(),
                    kind: TextKind::Text,
                });
            }
        }

        if let Some(ref profile) = self.analyse.surface_profile {
            for seg in &profile.segments {
                if seg.samples.len() < 2 {
                    continue;
                }
                let vertices: Vec<Vec3> = seg
                    .samples
                    .iter()
                    .map(|s| Vec3::new(s.easting, s.northing, s.z))
                    .collect();
                polylines.push(Polyline3D {
                    vertices,
                    closed: false,
                    layer: "ANALYSE_PROFILE".to_string(),
                    string_id: None,
                });
            }
        }

        write_analyse_dxf(path, &polylines, &labels)?;
        Ok(())
    }

    fn resolve_profile_surface(&self) -> Option<(String, String, Arc<TinMesh>, Arc<FlatBvh>)> {
        if let Some(ref manual_id) = self.analyse.profile_surface_id {
            if let Some(surf) = self.surfaces.iter().find(|s| s.id == *manual_id) {
                if let (Some(tin), Some(bvh)) = (surf.active_tin_arc(), surf.active_bvh_arc()) {
                    return Some((surf.id.clone(), surf.name.clone(), tin, bvh));
                }
            }
        }

        // Auto mode: follow first picked point's hit surface if it was a Surface pick.
        let first_point = match self.effective_analyse_kind() {
            Some(AnalyseMeasurementKind::PointToPoint) => self.analyse.p1_info.as_ref(),
            Some(AnalyseMeasurementKind::Polyline) => self.analyse.polyline_points.first(),
            None => self
                .analyse
                .p1_info
                .as_ref()
                .or_else(|| self.analyse.polyline_points.first()),
        };

        if let Some(first) = first_point {
            if first.source == SnapSourceKind::Surface {
                if let Some(ref lname) = first.layer_name {
                    if let Some(surf) = self.surfaces.iter().find(|s| {
                        s.is_displayed()
                            && !s.is_cold()
                            && s.name == *lname
                            && s.active_tin().is_some()
                            && s.active_bvh().is_some()
                    }) {
                        if let (Some(tin), Some(bvh)) =
                            (surf.active_tin_arc(), surf.active_bvh_arc())
                        {
                            return Some((surf.id.clone(), surf.name.clone(), tin, bvh));
                        }
                    }
                    if let Some(surf) = self.surfaces.iter().find(|s| {
                        !s.is_cold()
                            && s.name == *lname
                            && s.active_tin().is_some()
                            && s.active_bvh().is_some()
                    }) {
                        if let (Some(tin), Some(bvh)) =
                            (surf.active_tin_arc(), surf.active_bvh_arc())
                        {
                            return Some((surf.id.clone(), surf.name.clone(), tin, bvh));
                        }
                    }
                }
            }
        }

        // Fallback: first displayed non-Cold resident surface.
        self.surfaces.iter().find_map(|s| {
            if !s.is_displayed() || s.is_cold() {
                return None;
            }
            let tin = s.active_tin_arc()?;
            let bvh = s.active_bvh_arc()?;
            Some((s.id.clone(), s.name.clone(), tin, bvh))
        })
    }

    fn recompute_point_surface_elevations(&mut self) {
        let mut points: Vec<(String, Vec3)> = Vec::new();
        match self.effective_analyse_kind() {
            Some(AnalyseMeasurementKind::PointToPoint) => {
                if let Some(p1) = self
                    .analyse
                    .p1_info
                    .as_ref()
                    .map(|p| p.position)
                    .or(self.measure_start)
                {
                    points.push(("P1".to_string(), p1));
                }
                if let Some(p2) = self
                    .analyse
                    .p2_info
                    .as_ref()
                    .map(|p| p.position)
                    .or(self.measure_end)
                {
                    points.push(("P2".to_string(), p2));
                }
            }
            Some(AnalyseMeasurementKind::Polyline) => {
                for (i, pt) in self.analyse.polyline_points.iter().enumerate() {
                    points.push((format!("#{}", i + 1), pt.position));
                }
            }
            None => {}
        }

        if points.is_empty() {
            self.analyse.point_surface_elevations.clear();
            return;
        }

        let displayed_surfaces: Vec<(String, String, &TinMesh, &FlatBvh)> = self
            .surfaces
            .iter()
            .filter_map(|s| {
                if !s.is_displayed() || s.is_cold() {
                    return None;
                }
                let tin = s.active_tin()?;
                let bvh = s.active_bvh()?;
                Some((s.id.clone(), s.name.clone(), tin, bvh))
            })
            .collect();

        let ref_surface_id = self.analyse.resolved_profile_surface_id.as_deref();
        let mut out = Vec::with_capacity(points.len());

        for (label, pt) in points {
            let mut raw_zs: Vec<(String, String, Option<f64>)> =
                Vec::with_capacity(displayed_surfaces.len());
            for (sid, sname, tin, bvh) in &displayed_surfaces {
                let z = pick_vertical(tin, bvh, pt.x, pt.y)
                    .ok()
                    .flatten()
                    .map(|hit| hit.point.z);
                raw_zs.push((sid.clone(), sname.clone(), z));
            }

            let reference_z = ref_surface_id
                .and_then(|rid| {
                    raw_zs
                        .iter()
                        .find(|(sid, _, _)| sid == rid)
                        .and_then(|(_, _, z)| *z)
                })
                .or_else(|| raw_zs.iter().find_map(|(_, _, z)| *z));

            let surfaces = raw_zs
                .into_iter()
                .map(|(surface_id, surface_name, z)| {
                    let delta_z_from_ref = match (z, reference_z) {
                        (Some(sv), Some(rv)) => Some(sv - rv),
                        _ => None,
                    };
                    AnalyseSurfaceElevationEntry {
                        surface_id,
                        surface_name,
                        z,
                        delta_z_from_ref,
                    }
                })
                .collect();

            out.push(AnalysePointSurfaceElevations {
                label,
                point: pt,
                reference_z,
                surfaces,
            });
        }

        self.analyse.point_surface_elevations = out;
    }

    fn active_analyse_path_3d(&self) -> Option<(Vec<Vec3>, bool)> {
        match self.effective_analyse_kind()? {
            AnalyseMeasurementKind::PointToPoint => {
                let (Some(p1), Some(p2)) = (self.measure_start, self.measure_end) else {
                    return None;
                };
                Some((vec![p1, p2], false))
            }
            AnalyseMeasurementKind::Polyline => {
                if self.analyse.polyline_points.len() < 2 {
                    return None;
                }
                let mut pts: Vec<Vec3> = self
                    .analyse
                    .polyline_points
                    .iter()
                    .map(|p| p.position)
                    .collect();
                let is_closed = self.analyse.polyline_closed && pts.len() >= 3;
                if is_closed {
                    if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                        if first.xy().distance(last.xy()) > 1e-11 {
                            pts.push(first);
                        }
                    }
                }
                Some((pts, is_closed))
            }
        }
    }

    fn active_closed_polygon_exterior_2d(&self) -> Vec<Vec2> {
        let mut pts = Vec::with_capacity(self.analyse.polyline_points.len());
        for p in &self.analyse.polyline_points {
            let v = p.position.xy();
            let is_dup = pts
                .last()
                .is_some_and(|prev: &Vec2| prev.distance(v) <= 1e-11);
            if !is_dup {
                pts.push(v);
            }
        }
        if pts.len() >= 2 {
            if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                if first.distance(last) <= 1e-11 {
                    pts.pop();
                }
            }
        }
        pts
    }

    fn active_analyse_plan_length(&self) -> Option<f64> {
        let (pts_3d, _) = self.active_analyse_path_3d()?;
        let path_2d = dedup_2d_path(&pts_3d);
        SectionPolyline::new(path_2d).ok().map(|l| l.total_length())
    }

    /// Cancel active Analyse measurement mode (`Esc` key).
    pub fn cancel_analyse_mode(&mut self) -> bool {
        match self.interaction_mode {
            InteractionMode::Measure3D => {
                self.interaction_mode = InteractionMode::Navigate;
                self.analyse.clear_hover();
                self.status_message = "Keluar dari mode ukur jarak 3D.".to_string();
                true
            }
            InteractionMode::MeasurePolyline => {
                self.interaction_mode = InteractionMode::Navigate;
                self.analyse.clear_hover();
                self.status_message = "Keluar dari mode ukur Polyline / Area.".to_string();
                true
            }
            _ => false,
        }
    }

    fn recompute_polyline_state(&mut self) {
        if self.analyse.polyline_points.is_empty() {
            self.analyse.polyline_metrics = None;
            self.analyse.surface_profile = None;
            self.analyse.surface_profile_metrics = None;
            self.analyse.surface_area_metrics = None;
            self.analyse.point_surface_elevations.clear();
            self.line_manager.remove_layer_overlays(MEASURE_OVERLAY_ID);
            return;
        }
        let coords: Vec<Vec3> = self
            .analyse
            .polyline_points
            .iter()
            .map(|p| p.position)
            .collect();
        self.analyse.polyline_metrics =
            measure_polyline(&coords, self.analyse.polyline_closed).ok();
        self.rebuild_polyline_overlay();
        self.recompute_analyse_surface_metrics(false);
    }

    pub(super) fn rebuild_polyline_overlay(&mut self) {
        let pts = &self.analyse.polyline_points;
        if pts.len() < 2 {
            self.line_manager.remove_layer_overlays(MEASURE_OVERLAY_ID);
            return;
        }
        let origin = self.project_origin.unwrap_or([0.0, 0.0, 0.0]);
        let color = [1.0, 0.92, 0.15, 1.0];
        let style = LineStyle {
            width_px: 2.25,
            dash_pattern: [0.0; 4],
        };
        let mut geom = LineGeometry::default();
        let mut has_points = false;
        let mut cum = 0.0_f64;

        for pair in pts.windows(2) {
            let a = pair[0].position;
            let b = pair[1].position;
            let d0 = cum as f32;
            cum += a.distance_3d(b);
            let d1 = cum as f32;
            geom.push_world_segment_styled(
                [a.x, a.y, a.z],
                [b.x, b.y, b.z],
                origin,
                color,
                style,
                d0,
                d1,
                &mut has_points,
            );
        }

        if self.analyse.polyline_closed && pts.len() >= 3 {
            if let (Some(last), Some(first)) = (pts.last(), pts.first()) {
                let a = last.position;
                let b = first.position;
                let d0 = cum as f32;
                cum += a.distance_3d(b);
                let d1 = cum as f32;
                geom.push_world_segment_styled(
                    [a.x, a.y, a.z],
                    [b.x, b.y, b.z],
                    origin,
                    color,
                    style,
                    d0,
                    d1,
                    &mut has_points,
                );
            }
        }

        self.line_manager
            .upsert_overlay(MEASURE_OVERLAY_ID, LineKind::Boundary, geom, true);
    }
}

fn dedup_2d_path(pts: &[Vec3]) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::with_capacity(pts.len());
    for &p in pts {
        let v = p.xy();
        let is_dup = out.last().is_some_and(|prev| prev.distance(v) <= 1e-11);
        if !is_dup {
            out.push(v);
        }
    }
    out
}

fn format_point_with_source(pos: Vec3, info: Option<&PickedAnalysePoint>) -> String {
    let base = format!("{:.3}, {:.3}, {:.3}", pos.x, pos.y, pos.z);
    match info {
        Some(p) => match p.layer_name.as_deref() {
            Some(layer) if !layer.is_empty() => {
                format!("{base} [{} · {layer}]", p.source.label())
            }
            _ => format!("{base} [{}]", p.source.label()),
        },
        None => base,
    }
}

fn format_source_label(info: Option<&PickedAnalysePoint>) -> String {
    match info {
        Some(p) => match p.layer_name.as_deref() {
            Some(layer) if !layer.is_empty() => format!("{} ({layer})", p.source.label()),
            _ => p.source.label().to_string(),
        },
        None => String::new(),
    }
}

fn slope_dir_label(dir: SlopeDirection) -> &'static str {
    match dir {
        SlopeDirection::Up => "Up (Naik)",
        SlopeDirection::Down => "Down (Turun)",
        SlopeDirection::Level => "Level (Datar)",
    }
}
