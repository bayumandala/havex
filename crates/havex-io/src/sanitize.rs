use crate::diagnostics::{DiagnosticReport, QuarantinedPoint, Severity};
use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use havex_domain::{SanitizeConfig, ZAggregationRule};
use havex_geom::{triangle_area_2d_local, Aabb2, RawTriangleMesh, Vec2, Vec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Sanitized geometry output ready for Milestone 2 CDT triangulation.
#[derive(Debug, Clone, Default)]
pub struct SanitizedData {
    pub vertices: Vec<Vec3>,
    pub vertex_layers: Vec<String>,
    /// Deduplicated, non-crossing, remapped undirected breakline segments.
    pub breaklines: Vec<[u32; 2]>,
    /// Validated `3DFACE` mesh with degenerate triangles removed.
    pub mesh: RawTriangleMesh,
}

/// Run the full deterministic sanitization pipeline on raw imported data.
pub fn sanitize_raw_data(
    raw: &RawImportData,
    config: &SanitizeConfig,
    report: &mut DiagnosticReport,
) -> Result<SanitizedData, IoError> {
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

    // Step 1: Filter NaN/Inf & Z outliers, collecting valid points and raw breakline segments.
    let mut valid_points: Vec<(Vec3, String)> = Vec::new();
    let mut raw_segments: Vec<(usize, usize)> = Vec::new();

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
                raw_segments.push((u, v));
            }
        }
    }

    // Step 2: Spatial snap & XY deduplication with deterministic spatial hash grid.
    let (mut vertices, mut vertex_layers, remap) = spatial_snap_xy(&valid_points, config, report);

    // Remap breaklines, drop zero-length and duplicate segments deterministically.
    let mut unique_edges: BTreeSet<[u32; 2]> = BTreeSet::new();
    for (u_raw, v_raw) in raw_segments {
        let u = remap[u_raw];
        let v = remap[v_raw];
        if u == v {
            report.zero_length_segments_removed += 1;
            continue;
        }
        let edge = if u < v { [u, v] } else { [v, u] };
        if !unique_edges.insert(edge) {
            report.duplicate_segments_removed += 1;
        }
    }
    let remapped_edges: Vec<[u32; 2]> = unique_edges.into_iter().collect();

    // Step 3: O(N log N) breakline crossing detection & auto-split via 2D flat BVH.
    let breaklines = split_crossing_breaklines(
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
        mesh,
    })
}

fn check_outlier(pt: Vec3, config: &SanitizeConfig) -> Option<&'static str> {
    if !pt.is_finite() {
        return Some("non_finite_coordinate");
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
    edges: &[[u32; 2]],
    config: &SanitizeConfig,
    report: &mut DiagnosticReport,
) -> Vec<[u32; 2]> {
    if edges.len() < 2 {
        return edges.to_vec();
    }

    let aabbs: Vec<Aabb2> = edges
        .iter()
        .map(|&[u, v]| {
            Aabb2::from_two_points(vertices[u as usize].xy(), vertices[v as usize].xy()).pad(1e-9)
        })
        .collect();

    let bvh = SegBvh2D::build(&aabbs);
    let mut candidates = Vec::new();
    let mut splits_per_edge: BTreeMap<usize, Vec<(f64, u32)>> = BTreeMap::new();

    for (i, &[u1, v1]) in edges.iter().enumerate() {
        bvh.query(aabbs[i], &mut candidates);
        // Sort candidate indices for deterministic intersection vertex creation order.
        candidates.sort_unstable();

        for &j in &candidates {
            if j <= i {
                continue;
            }
            let [u2, v2] = edges[j];
            // Skip segments sharing an endpoint.
            if u1 == u2 || u1 == v2 || v1 == u2 || v1 == v2 {
                continue;
            }

            let a1 = vertices[u1 as usize];
            let b1 = vertices[v1 as usize];
            let a2 = vertices[u2 as usize];
            let b2 = vertices[v2 as usize];

            if let Some((t1, t2, ix_xy)) =
                segment_proper_intersection_2d(a1.xy(), b1.xy(), a2.xy(), b2.xy())
            {
                let z1 = a1.z + t1 * (b1.z - a1.z);
                let z2 = a2.z + t2 * (b2.z - a2.z);
                let z_avg = 0.5 * (z1 + z2);
                let z_diff = (z1 - z2).abs();
                let new_pt = Vec3::new(ix_xy.x, ix_xy.y, z_avg);
                let layer = vertex_layers
                    .get(u1 as usize)
                    .cloned()
                    .unwrap_or_else(|| "BREAKLINE".to_string());

                if z_diff > config.breakline_z_warning_threshold {
                    report.breakline_hard_warnings += 1;
                    report.quarantined_points.push(QuarantinedPoint {
                        point: Some(new_pt),
                        layer: layer.clone(),
                        reason: "breakline_crossing_z_mismatch".to_string(),
                    });
                    report.push_issue(
                        Severity::HardWarning,
                        "BREAKLINE_Z_MISMATCH",
                        format!(
                            "crossing breaklines differ in elevation by {:.4} m (z1={:.3}, z2={:.3}); averaged to {:.3}",
                            z_diff, z1, z2, z_avg
                        ),
                        Some(new_pt),
                        Some(layer.clone()),
                    );
                }

                let new_vid = vertices.len() as u32;
                vertices.push(new_pt);
                vertex_layers.push(layer);
                report.breakline_splits += 1;

                splits_per_edge.entry(i).or_default().push((t1, new_vid));
                splits_per_edge.entry(j).or_default().push((t2, new_vid));
            }
        }
    }

    if splits_per_edge.is_empty() {
        return edges.to_vec();
    }

    let mut final_edges: BTreeSet<[u32; 2]> = BTreeSet::new();
    for (idx, &[u, v]) in edges.iter().enumerate() {
        if let Some(splits) = splits_per_edge.get_mut(&idx) {
            splits.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut prev = u;
            for &(_, mid_v) in splits.iter() {
                if prev != mid_v {
                    let e = if prev < mid_v {
                        [prev, mid_v]
                    } else {
                        [mid_v, prev]
                    };
                    final_edges.insert(e);
                }
                prev = mid_v;
            }
            if prev != v {
                let e = if prev < v { [prev, v] } else { [v, prev] };
                final_edges.insert(e);
            }
        } else {
            let e = if u < v { [u, v] } else { [v, u] };
            final_edges.insert(e);
        }
    }

    final_edges.into_iter().collect()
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
