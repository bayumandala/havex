use crate::diagnostics::{DiagnosticReport, QuarantinedPoint, Severity};
use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use havex_domain::{SanitizeConfig, ZAggregationRule};
use havex_geom::{triangle_area_2d_local, Aabb2, RawTriangleMesh, Vec2, Vec3};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};

/// Maximum allowed absolute XY coordinate (meters) to keep spatial grid indexing safe from overflow.
const MAX_SAFE_XY: f64 = 1e11;

/// Sanitized geometry output ready for Milestone 2 CDT triangulation.
#[derive(Debug, Clone, Default)]
pub struct SanitizedData {
    pub vertices: Vec<Vec3>,
    pub vertex_layers: Vec<String>,
    /// Deduplicated, non-crossing, remapped undirected breakline segments.
    pub breaklines: Vec<[u32; 2]>,
    /// Original polyline layer per breakline segment, synchronized 1:1 with `breaklines`.
    pub breakline_layers: Vec<String>,
    /// Validated `3DFACE` mesh with degenerate triangles removed.
    pub mesh: RawTriangleMesh,
}

/// Run the full deterministic sanitization pipeline on raw imported data.
pub fn sanitize_raw_data(
    raw: &RawImportData,
    config: &SanitizeConfig,
    report: &mut DiagnosticReport,
) -> Result<SanitizedData, IoError> {
    validate_config(config)?;

    // Step 1: Filter NaN/Inf, extreme XY, & Z outliers, collecting valid points and raw breaklines.
    let mut valid_points: Vec<(Vec3, String)> = Vec::new();
    let mut raw_segments: Vec<(usize, usize, String)> = Vec::new();

    for (idx, &pt) in raw.points.points.iter().enumerate() {
        let layer = raw
            .points
            .layers
            .get(idx)
            .cloned()
            .unwrap_or_else(|| "0".to_string());
        if let Some(reason) = check_outlier(pt, config) {
            let finite_loc = if pt.is_finite() { Some(pt) } else { None };
            report.quarantined_points.push(QuarantinedPoint {
                point: finite_loc,
                layer: layer.clone(),
                reason: reason.to_string(),
            });
            report.push_issue(
                Severity::Warning,
                "OUTLIER_POINT",
                format!("quarantined point ({}, {}, {}): {reason}", pt.x, pt.y, pt.z),
                finite_loc,
                Some(layer),
            );
            continue;
        }
        valid_points.push((pt, layer));
    }

    for poly in &raw.strings.polylines {
        let mut mapped_indices: Vec<Option<usize>> = Vec::with_capacity(poly.vertices.len());
        for &pt in &poly.vertices {
            if let Some(reason) = check_outlier(pt, config) {
                let finite_loc = if pt.is_finite() { Some(pt) } else { None };
                report.quarantined_points.push(QuarantinedPoint {
                    point: finite_loc,
                    layer: poly.layer.clone(),
                    reason: reason.to_string(),
                });
                report.push_issue(
                    Severity::Warning,
                    "OUTLIER_BREAKLINE_VERTEX",
                    format!(
                        "quarantined breakline vertex ({}, {}, {}): {reason}",
                        pt.x, pt.y, pt.z
                    ),
                    finite_loc,
                    Some(poly.layer.clone()),
                );
                mapped_indices.push(None);
            } else {
                let id = valid_points.len();
                valid_points.push((pt, poly.layer.clone()));
                mapped_indices.push(Some(id));
            }
        }

        let seg_count = poly.segment_count();
        for i in 0..seg_count {
            let a = mapped_indices[i];
            let b = mapped_indices[(i + 1) % mapped_indices.len()];
            if let (Some(u), Some(v)) = (a, b) {
                raw_segments.push((u, v, poly.layer.clone()));
            }
        }
    }

    // Step 2: Spatial snap & XY deduplication with deterministic spatial hash grid.
    let (mut vertices, mut vertex_layers, remap) = spatial_snap_xy(&valid_points, config, report);

    // Remap breaklines, preserving original polyline layer, dropping zero-length and duplicate edges.
    let mut unique_edges: BTreeMap<[u32; 2], String> = BTreeMap::new();
    for (u_raw, v_raw, layer) in raw_segments {
        let u = remap[u_raw];
        let v = remap[v_raw];
        if u == v {
            report.zero_length_segments_removed += 1;
            continue;
        }
        let edge = if u < v { [u, v] } else { [v, u] };
        match unique_edges.entry(edge) {
            Entry::Vacant(slot) => {
                slot.insert(layer);
            }
            Entry::Occupied(_) => {
                report.duplicate_segments_removed += 1;
            }
        }
    }
    let remapped_edges: Vec<([u32; 2], String)> = unique_edges.into_iter().collect();

    // Step 3: O(N log N) breakline crossing, T-junction, and collinear overlap auto-split via 2D BVH.
    let (breaklines, breakline_layers) = split_crossing_breaklines(
        &mut vertices,
        &mut vertex_layers,
        &remapped_edges,
        config,
        report,
    );

    // Step 4: Validate 3DFACE mesh (degenerate triangles + non-manifold edges).
    let mesh = validate_3dface_mesh(&raw.mesh, config, report);

    Ok(SanitizedData {
        vertices,
        vertex_layers,
        breaklines,
        breakline_layers,
        mesh,
    })
}

fn validate_config(config: &SanitizeConfig) -> Result<(), IoError> {
    if !config.snap_tolerance.is_finite() || config.snap_tolerance <= 0.0 {
        return Err(IoError::InvalidConfig(format!(
            "snap_tolerance must be positive and finite, got {}",
            config.snap_tolerance
        )));
    }
    if !config.min_triangle_area.is_finite() || config.min_triangle_area < 0.0 {
        return Err(IoError::InvalidConfig(format!(
            "min_triangle_area must be non-negative and finite, got {}",
            config.min_triangle_area
        )));
    }
    if !config.z_conflict_threshold.is_finite() || config.z_conflict_threshold < 0.0 {
        return Err(IoError::InvalidConfig(format!(
            "z_conflict_threshold must be non-negative and finite, got {}",
            config.z_conflict_threshold
        )));
    }
    if !config.breakline_z_warning_threshold.is_finite()
        || config.breakline_z_warning_threshold < 0.0
    {
        return Err(IoError::InvalidConfig(format!(
            "breakline_z_warning_threshold must be non-negative and finite, got {}",
            config.breakline_z_warning_threshold
        )));
    }
    if !config.min_z.is_finite() || !config.max_z.is_finite() || config.min_z > config.max_z {
        return Err(IoError::InvalidConfig(format!(
            "min_z ({}) and max_z ({}) must be finite with min_z <= max_z",
            config.min_z, config.max_z
        )));
    }
    Ok(())
}

fn check_outlier(pt: Vec3, config: &SanitizeConfig) -> Option<&'static str> {
    if !pt.is_finite() {
        return Some("non_finite_coordinate");
    }
    if pt.x.abs() > MAX_SAFE_XY || pt.y.abs() > MAX_SAFE_XY {
        return Some("xy_out_of_range");
    }
    if config.reject_zero_z && pt.z == 0.0 {
        return Some("zero_elevation_rejected");
    }
    if pt.z < config.min_z || pt.z > config.max_z {
        return Some("elevation_out_of_range");
    }
    None
}

struct SnapCluster {
    xy: Vec2,
    layer: String,
    z_first: f64,
    z_sum: f64,
    z_min: f64,
    z_max: f64,
    count: usize,
}

fn spatial_snap_xy(
    points: &[(Vec3, String)],
    config: &SanitizeConfig,
    report: &mut DiagnosticReport,
) -> (Vec<Vec3>, Vec<String>, Vec<u32>) {
    if points.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new());
    }

    let origin = points[0].0.xy();
    let tol = config.snap_tolerance;
    let tol_sq = tol * tol;
    let inv_cell = 1.0 / tol;

    let mut grid: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
    let mut clusters: Vec<SnapCluster> = Vec::new();
    let mut remap: Vec<u32> = Vec::with_capacity(points.len());

    for (pt, layer) in points {
        let local = pt.xy() - origin;
        let cx = (local.x * inv_cell).floor() as i64;
        let cy = (local.y * inv_cell).floor() as i64;

        let mut matched: Option<u32> = None;
        let mut best_dist_sq = f64::INFINITY;

        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = grid.get(&(cx + dx, cy + dy)) {
                    for &cid in bucket {
                        let c = &clusters[cid as usize];
                        let d_sq = pt.xy().distance_sq(c.xy);
                        if d_sq <= tol_sq
                            && (d_sq < best_dist_sq
                                || (d_sq == best_dist_sq && matched.is_none_or(|m| cid < m)))
                        {
                            best_dist_sq = d_sq;
                            matched = Some(cid);
                        }
                    }
                }
            }
        }

        if let Some(cid) = matched {
            let c = &mut clusters[cid as usize];
            c.z_sum += pt.z;
            c.z_min = c.z_min.min(pt.z);
            c.z_max = c.z_max.max(pt.z);
            c.count += 1;
            report.snapped_duplicates += 1;
            remap.push(cid);
        } else {
            let cid = clusters.len() as u32;
            clusters.push(SnapCluster {
                xy: pt.xy(),
                layer: layer.clone(),
                z_first: pt.z,
                z_sum: pt.z,
                z_min: pt.z,
                z_max: pt.z,
                count: 1,
            });
            grid.entry((cx, cy)).or_default().push(cid);
            remap.push(cid);
        }
    }

    let mut vertices = Vec::with_capacity(clusters.len());
    let mut layers = Vec::with_capacity(clusters.len());
    for c in clusters {
        let z_diff = c.z_max - c.z_min;
        let z = match config.z_aggregation {
            ZAggregationRule::Average => c.z_sum / (c.count as f64),
            ZAggregationRule::Min => c.z_min,
            ZAggregationRule::Max => c.z_max,
            ZAggregationRule::Flag => c.z_first,
        };
        let v = Vec3::new(c.xy.x, c.xy.y, z);
        if c.count > 1 && z_diff > config.z_conflict_threshold {
            report.z_conflict_count += 1;
            report.push_issue(
                Severity::Warning,
                "SNAP_Z_CONFLICT",
                format!(
                    "snapped {} duplicate XY points with Z spread {:.4} m (min={:.3}, max={:.3})",
                    c.count, z_diff, c.z_min, c.z_max
                ),
                Some(v),
                Some(c.layer.clone()),
            );
        }
        vertices.push(v);
        layers.push(c.layer);
    }

    (vertices, layers, remap)
}

/// Spatial hash index for deduplicating split vertices against existing and newly created vertices.
struct VertexSpatialIndex {
    origin: Vec2,
    tol_sq: f64,
    inv_cell: f64,
    grid: HashMap<(i64, i64), Vec<u32>>,
}

impl VertexSpatialIndex {
    fn from_vertices(vertices: &[Vec3], tol: f64) -> Self {
        let origin = vertices.first().map(|v| v.xy()).unwrap_or(Vec2::ZERO);
        let inv_cell = 1.0 / tol;
        let mut grid: HashMap<(i64, i64), Vec<u32>> = HashMap::with_capacity(vertices.len());
        for (idx, v) in vertices.iter().enumerate() {
            let local = v.xy() - origin;
            let cx = (local.x * inv_cell).floor() as i64;
            let cy = (local.y * inv_cell).floor() as i64;
            grid.entry((cx, cy)).or_default().push(idx as u32);
        }
        Self {
            origin,
            tol_sq: tol * tol,
            inv_cell,
            grid,
        }
    }

    fn find_or_insert(
        &mut self,
        vertices: &mut Vec<Vec3>,
        vertex_layers: &mut Vec<String>,
        pt: Vec3,
        layer: &str,
    ) -> u32 {
        let local = pt.xy() - self.origin;
        let cx = (local.x * self.inv_cell).floor() as i64;
        let cy = (local.y * self.inv_cell).floor() as i64;

        let mut matched: Option<u32> = None;
        let mut best_dist_sq = f64::INFINITY;

        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = self.grid.get(&(cx + dx, cy + dy)) {
                    for &vid in bucket {
                        let d_sq = pt.xy().distance_sq(vertices[vid as usize].xy());
                        if d_sq <= self.tol_sq
                            && (d_sq < best_dist_sq
                                || (d_sq == best_dist_sq && matched.is_none_or(|m| vid < m)))
                        {
                            best_dist_sq = d_sq;
                            matched = Some(vid);
                        }
                    }
                }
            }
        }

        if let Some(vid) = matched {
            return vid;
        }

        let new_vid = vertices.len() as u32;
        vertices.push(pt);
        vertex_layers.push(layer.to_string());
        self.grid.entry((cx, cy)).or_default().push(new_vid);
        new_vid
    }
}

/// Lightweight 2D flat BVH over breakline segments for O(N log N) crossing queries.
struct SegBvhNode {
    aabb: Aabb2,
    /// If `count > 0`, leaf covering `seg_indices[left_or_first .. left_or_first + count]`.
    /// Otherwise internal node with children `left_or_first` and `right`.
    left_or_first: usize,
    right: usize,
    count: usize,
}

struct SegBvh2D {
    nodes: Vec<SegBvhNode>,
    seg_indices: Vec<usize>,
}

impl SegBvh2D {
    fn build(aabbs: &[Aabb2]) -> Self {
        let mut seg_indices: Vec<usize> = (0..aabbs.len()).collect();
        let mut nodes = Vec::with_capacity(aabbs.len().saturating_mul(2));
        if !aabbs.is_empty() {
            Self::build_node(aabbs, &mut seg_indices, 0, aabbs.len(), &mut nodes);
        }
        Self { nodes, seg_indices }
    }

    fn build_node(
        aabbs: &[Aabb2],
        indices: &mut [usize],
        start: usize,
        end: usize,
        nodes: &mut Vec<SegBvhNode>,
    ) -> usize {
        let mut bb = aabbs[indices[start]];
        for &idx in &indices[start + 1..end] {
            bb.expand_aabb(aabbs[idx]);
        }

        let count = end - start;
        let node_idx = nodes.len();
        nodes.push(SegBvhNode {
            aabb: bb,
            left_or_first: start,
            right: 0,
            count,
        });

        if count <= 8 {
            return node_idx;
        }

        let ext_x = bb.max.x - bb.min.x;
        let ext_y = bb.max.y - bb.min.y;
        let split_x = ext_x >= ext_y;
        let mid = start + count / 2;
        indices[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            let ca = aabbs[a].center();
            let cb = aabbs[b].center();
            let va = if split_x { ca.x } else { ca.y };
            let vb = if split_x { cb.x } else { cb.y };
            va.total_cmp(&vb)
        });

        let left = Self::build_node(aabbs, indices, start, mid, nodes);
        let right = Self::build_node(aabbs, indices, mid, end, nodes);
        nodes[node_idx].left_or_first = left;
        nodes[node_idx].right = right;
        nodes[node_idx].count = 0;
        node_idx
    }

    /// Iterative BVH overlap query returning candidate segment indices.
    fn query(&self, target: Aabb2, out: &mut Vec<usize>) {
        out.clear();
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0usize; 64];
        let mut sp = 1usize;
        stack[0] = 0;

        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp]];
            if !node.aabb.intersects(target) {
                continue;
            }
            if node.count > 0 {
                let slice = &self.seg_indices[node.left_or_first..node.left_or_first + node.count];
                out.extend_from_slice(slice);
            } else if sp + 2 <= stack.len() {
                stack[sp] = node.left_or_first;
                stack[sp + 1] = node.right;
                sp += 2;
            }
        }
    }
}

fn split_crossing_breaklines(
    vertices: &mut Vec<Vec3>,
    vertex_layers: &mut Vec<String>,
    edges: &[([u32; 2], String)],
    config: &SanitizeConfig,
    report: &mut DiagnosticReport,
) -> (Vec<[u32; 2]>, Vec<String>) {
    if edges.len() < 2 {
        let out_edges = edges.iter().map(|(e, _)| *e).collect();
        let out_layers = edges.iter().map(|(_, l)| l.clone()).collect();
        return (out_edges, out_layers);
    }

    let tol = config.snap_tolerance;
    let pad = tol.max(1e-9);
    let aabbs: Vec<Aabb2> = edges
        .iter()
        .map(|([u, v], _)| {
            Aabb2::from_two_points(vertices[*u as usize].xy(), vertices[*v as usize].xy()).pad(pad)
        })
        .collect();

    let bvh = SegBvh2D::build(&aabbs);
    let mut vertex_index = VertexSpatialIndex::from_vertices(vertices, tol);
    let mut candidates = Vec::new();
    let mut splits_per_edge: BTreeMap<usize, Vec<(f64, u32)>> = BTreeMap::new();

    for (i, ([u1, v1], layer1)) in edges.iter().enumerate() {
        let (u1, v1) = (*u1, *v1);
        bvh.query(aabbs[i], &mut candidates);
        // Sort candidate indices for deterministic intersection vertex creation order.
        candidates.sort_unstable();

        for &j in &candidates {
            if j <= i {
                continue;
            }
            let ([u2, v2], layer2) = &edges[j];
            let (u2, v2) = (*u2, *v2);

            let a1 = vertices[u1 as usize];
            let b1 = vertices[v1 as usize];
            let a2 = vertices[u2 as usize];
            let b2 = vertices[v2 as usize];

            // 1. Check endpoint-on-interior projections (handles T-junctions & collinear overlaps).
            let mut had_endpoint_hit = false;

            if u2 != u1 && u2 != v1 {
                if let Some((t1, z_on_1)) = project_point_onto_segment_interior(a2, a1, b1, tol) {
                    had_endpoint_hit = true;
                    record_z_mismatch_if_needed(a2, a2.z, z_on_1, layer1, config, report);
                    splits_per_edge.entry(i).or_default().push((t1, u2));
                    report.breakline_splits += 1;
                }
            }
            if v2 != u1 && v2 != v1 {
                if let Some((t1, z_on_1)) = project_point_onto_segment_interior(b2, a1, b1, tol) {
                    had_endpoint_hit = true;
                    record_z_mismatch_if_needed(b2, b2.z, z_on_1, layer1, config, report);
                    splits_per_edge.entry(i).or_default().push((t1, v2));
                    report.breakline_splits += 1;
                }
            }
            if u1 != u2 && u1 != v2 {
                if let Some((t2, z_on_2)) = project_point_onto_segment_interior(a1, a2, b2, tol) {
                    had_endpoint_hit = true;
                    record_z_mismatch_if_needed(a1, a1.z, z_on_2, layer2, config, report);
                    splits_per_edge.entry(j).or_default().push((t2, u1));
                    report.breakline_splits += 1;
                }
            }
            if v1 != u2 && v1 != v2 {
                if let Some((t2, z_on_2)) = project_point_onto_segment_interior(b1, a2, b2, tol) {
                    had_endpoint_hit = true;
                    record_z_mismatch_if_needed(b1, b1.z, z_on_2, layer2, config, report);
                    splits_per_edge.entry(j).or_default().push((t2, v1));
                    report.breakline_splits += 1;
                }
            }

            if had_endpoint_hit {
                continue;
            }

            // Skip proper interior intersection test if segments already share an endpoint.
            if u1 == u2 || u1 == v2 || v1 == u2 || v1 == v2 {
                continue;
            }

            // 2. Proper interior intersection in local `f64` coordinates.
            if let Some((t1, t2, ix_xy)) =
                segment_proper_intersection_2d(a1.xy(), b1.xy(), a2.xy(), b2.xy())
            {
                let z1 = a1.z + t1 * (b1.z - a1.z);
                let z2 = a2.z + t2 * (b2.z - a2.z);
                let z_avg = 0.5 * (z1 + z2);
                let new_pt = Vec3::new(ix_xy.x, ix_xy.y, z_avg);

                record_z_mismatch_if_needed(new_pt, z1, z2, layer1, config, report);

                let mid_vid = vertex_index.find_or_insert(vertices, vertex_layers, new_pt, layer1);
                report.breakline_splits += 1;

                if mid_vid != u1 && mid_vid != v1 {
                    splits_per_edge.entry(i).or_default().push((t1, mid_vid));
                }
                if mid_vid != u2 && mid_vid != v2 {
                    splits_per_edge.entry(j).or_default().push((t2, mid_vid));
                }
            }
        }
    }

    if splits_per_edge.is_empty() {
        let out_edges = edges.iter().map(|(e, _)| *e).collect();
        let out_layers = edges.iter().map(|(_, l)| l.clone()).collect();
        return (out_edges, out_layers);
    }

    let mut final_map: BTreeMap<[u32; 2], String> = BTreeMap::new();
    for (idx, ([u, v], layer)) in edges.iter().enumerate() {
        let (u, v) = (*u, *v);
        if let Some(splits) = splits_per_edge.get_mut(&idx) {
            splits.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut prev = u;
            for &(_, mid_v) in splits.iter() {
                if prev == mid_v {
                    continue;
                }
                let e = if prev < mid_v {
                    [prev, mid_v]
                } else {
                    [mid_v, prev]
                };
                match final_map.entry(e) {
                    Entry::Vacant(slot) => {
                        slot.insert(layer.clone());
                    }
                    Entry::Occupied(_) => {
                        report.duplicate_segments_removed += 1;
                    }
                }
                prev = mid_v;
            }
            if prev != v {
                let e = if prev < v { [prev, v] } else { [v, prev] };
                match final_map.entry(e) {
                    Entry::Vacant(slot) => {
                        slot.insert(layer.clone());
                    }
                    Entry::Occupied(_) => {
                        report.duplicate_segments_removed += 1;
                    }
                }
            }
        } else if u != v {
            let e = if u < v { [u, v] } else { [v, u] };
            match final_map.entry(e) {
                Entry::Vacant(slot) => {
                    slot.insert(layer.clone());
                }
                Entry::Occupied(_) => {
                    report.duplicate_segments_removed += 1;
                }
            }
        }
    }

    let mut out_edges = Vec::with_capacity(final_map.len());
    let mut out_layers = Vec::with_capacity(final_map.len());
    for (e, l) in final_map {
        out_edges.push(e);
        out_layers.push(l);
    }
    (out_edges, out_layers)
}

fn record_z_mismatch_if_needed(
    pt: Vec3,
    z1: f64,
    z2: f64,
    layer: &str,
    config: &SanitizeConfig,
    report: &mut DiagnosticReport,
) {
    let z_diff = (z1 - z2).abs();
    if z_diff > config.breakline_z_warning_threshold {
        report.breakline_hard_warnings += 1;
        report.quarantined_points.push(QuarantinedPoint {
            point: Some(pt),
            layer: layer.to_string(),
            reason: "breakline_crossing_z_mismatch".to_string(),
        });
        report.push_issue(
            Severity::HardWarning,
            "BREAKLINE_Z_MISMATCH",
            format!(
                "crossing breaklines differ in elevation by {:.4} m (z1={:.3}, z2={:.3}); averaged/resolved at {:.3}",
                z_diff, z1, z2, pt.z
            ),
            Some(pt),
            Some(layer.to_string()),
        );
    }
}

/// Project point `p` onto the interior of segment `(a, b)` in local `f64` XY coordinates.
/// Returns `Some((t, z_interpolated))` if `p` is within `tol` of the segment interior and
/// strictly away from endpoints `a` and `b`.
fn project_point_onto_segment_interior(p: Vec3, a: Vec3, b: Vec3, tol: f64) -> Option<(f64, f64)> {
    let tol_sq = tol * tol;
    if p.xy().distance_sq(a.xy()) <= tol_sq || p.xy().distance_sq(b.xy()) <= tol_sq {
        return None;
    }

    let d = b.xy() - a.xy();
    let len_sq = d.length_sq();
    if len_sq <= 1e-24 {
        return None;
    }

    let ap = p.xy() - a.xy();
    let t = ap.dot(d) / len_sq;
    const EPS: f64 = 1e-9;
    if t <= EPS || t >= 1.0 - EPS {
        return None;
    }

    let proj_xy = Vec2::new(a.x + t * d.x, a.y + t * d.y);
    if p.xy().distance_sq(proj_xy) <= tol_sq {
        let z_interp = a.z + t * (b.z - a.z);
        Some((t, z_interp))
    } else {
        None
    }
}

/// Compute proper 2D segment-segment intersection in local `f64` coordinates relative to `a1`.
/// Returns `Some((t1, t2, world_xy))` with `t1, t2` strictly inside `(eps, 1 - eps)`.
fn segment_proper_intersection_2d(
    a1: Vec2,
    b1: Vec2,
    a2: Vec2,
    b2: Vec2,
) -> Option<(f64, f64, Vec2)> {
    // Shift locally to a1 to prevent catastrophic cancellation on UTM coordinates.
    let r = b1 - a1;
    let q = a2 - a1;
    let s = b2 - a2;

    let denom = r.cross(s);
    if denom.abs() <= 1e-12 {
        return None;
    }

    let t1 = q.cross(s) / denom;
    let t2 = q.cross(r) / denom;
    const EPS: f64 = 1e-9;

    if t1 > EPS && t1 < 1.0 - EPS && t2 > EPS && t2 < 1.0 - EPS {
        let ix = Vec2::new(a1.x + t1 * r.x, a1.y + t1 * r.y);
        Some((t1, t2, ix))
    } else {
        None
    }
}

fn validate_3dface_mesh(
    raw: &RawTriangleMesh,
    config: &SanitizeConfig,
    report: &mut DiagnosticReport,
) -> RawTriangleMesh {
    let mut clean = RawTriangleMesh::new();
    if raw.triangles.is_empty() {
        return clean;
    }

    // Quantize vertices to snap_tolerance for edge adjacency counting.
    let origin = raw
        .vertices
        .iter()
        .copied()
        .find(|v| v.is_finite())
        .unwrap_or(Vec3::ZERO);
    let inv_q = 1.0 / config.snap_tolerance.max(1e-9);
    let quantize = |v: Vec3| -> (i64, i64, i64) {
        let l = v - origin;
        (
            (l.x * inv_q).round() as i64,
            (l.y * inv_q).round() as i64,
            (l.z * inv_q).round() as i64,
        )
    };

    type EdgeKey = ((i64, i64, i64), (i64, i64, i64));
    let mut edge_counts: HashMap<EdgeKey, usize> = HashMap::new();

    for (ti, &[i0, i1, i2]) in raw.triangles.iter().enumerate() {
        let a = raw.vertices[i0 as usize];
        let b = raw.vertices[i1 as usize];
        let c = raw.vertices[i2 as usize];
        let layer = raw
            .layers
            .get(ti)
            .cloned()
            .unwrap_or_else(|| "0".to_string());

        if !a.is_finite() || !b.is_finite() || !c.is_finite() {
            report.degenerate_triangles_removed += 1;
            continue;
        }
        let area = triangle_area_2d_local(a, b, c);
        if area < config.min_triangle_area {
            report.degenerate_triangles_removed += 1;
            continue;
        }

        clean.push_triangle(a, b, c, layer);

        let qa = quantize(a);
        let qb = quantize(b);
        let qc = quantize(c);
        for (p, q) in [(qa, qb), (qb, qc), (qc, qa)] {
            let key = if p <= q { (p, q) } else { (q, p) };
            *edge_counts.entry(key).or_insert(0) += 1;
        }
    }

    let non_manifold = edge_counts.values().filter(|&&c| c > 2).count();
    if non_manifold > 0 {
        report.non_manifold_edges = non_manifold;
        report.push_issue(
            Severity::Warning,
            "NON_MANIFOLD_EDGES",
            format!("detected {non_manifold} non-manifold edge(s) shared by >2 triangles"),
            None,
            None,
        );
    }

    clean
}
