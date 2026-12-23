use crate::aabb::Aabb3;
use crate::error::GeomError;
use crate::math::{triangle_area_2d_local, LocalFrame, Vec2, Vec3};
use crate::predicates::{incircle_raw, orient2d_raw, segment_intersects_strict_raw};
use crate::tin::{canonical_ccw_triangle, canonical_edge, TinMesh};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

const NONE: u32 = u32::MAX;

/// Distance metric used by [`filter_max_edge_length`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeLengthMode {
    /// Horizontal 2D XY distance.
    #[default]
    Plan2D,
    /// Full 3D slope distance.
    Slope3D,
}

/// Scope of triangle removal when filtering by maximum edge length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeTrimScope {
    /// Iteratively peel only exterior triangles whose boundary edge exceeds `max_edge_length`
    /// (removes concave-bay bridge triangles without punching interior holes).
    #[default]
    BoundaryPeel,
    /// Remove any triangle anywhere in the mesh with an edge exceeding `max_edge_length`.
    AllTriangles,
}

#[derive(Debug, Clone, Copy)]
struct Tri {
    v: [u32; 3],
    /// `adj[k]` is the neighbor triangle across the edge opposite `v[k]`.
    adj: [u32; 3],
}

struct Triangulation {
    pts: Vec<Vec2>,
    tris: Vec<Tri>,
    vertex_to_tri: Vec<u32>,
    dup_remap: Vec<u32>,
    flip_stack: Vec<(u32, usize)>,
}

impl Triangulation {
    fn new(mut local_pts: Vec<Vec2>, super_pts: [Vec2; 3]) -> Self {
        let n = local_pts.len() as u32;
        local_pts.push(super_pts[0]);
        local_pts.push(super_pts[1]);
        local_pts.push(super_pts[2]);

        let mut vertex_to_tri = vec![NONE; local_pts.len()];
        vertex_to_tri[n as usize] = 0;
        vertex_to_tri[(n + 1) as usize] = 0;
        vertex_to_tri[(n + 2) as usize] = 0;
        let dup_remap: Vec<u32> = (0..local_pts.len() as u32).collect();

        let tris = vec![Tri {
            v: [n, n + 1, n + 2],
            adj: [NONE, NONE, NONE],
        }];

        Self {
            pts: local_pts,
            tris,
            vertex_to_tri,
            dup_remap,
            flip_stack: Vec::with_capacity(64),
        }
    }

    #[inline]
    fn set_vertex_tri(&mut self, v: u32, t: u32) {
        if let Some(slot) = self.vertex_to_tri.get_mut(v as usize) {
            *slot = t;
        }
    }

    #[inline]
    fn replace_neighbor(&mut self, tri_idx: u32, old_nb: u32, new_nb: u32) {
        if tri_idx == NONE {
            return;
        }
        let adj = &mut self.tris[tri_idx as usize].adj;
        if adj[0] == old_nb {
            adj[0] = new_nb;
        } else if adj[1] == old_nb {
            adj[1] = new_nb;
        } else if adj[2] == old_nb {
            adj[2] = new_nb;
        }
    }

    #[inline]
    fn find_neighbor_slot(&self, tri_idx: u32, target_nb: u32) -> Option<usize> {
        let adj = self.tris.get(tri_idx as usize)?.adj;
        if adj[0] == target_nb {
            Some(0)
        } else if adj[1] == target_nb {
            Some(1)
        } else if adj[2] == target_nb {
            Some(2)
        } else {
            None
        }
    }

    /// Locate a triangle containing point `p` by walking from `start_tri`.
    fn locate(&self, p: Vec2, start_tri: u32) -> Option<u32> {
        let mut cur = if (start_tri as usize) < self.tris.len() {
            start_tri
        } else {
            0
        };
        let max_steps = self.tris.len() + 32;

        for _ in 0..max_steps {
            let t = self.tris[cur as usize];
            let p0 = self.pts[t.v[0] as usize];
            let p1 = self.pts[t.v[1] as usize];
            let p2 = self.pts[t.v[2] as usize];

            // Edge 0 opposite v0 is (v1, v2)
            if orient2d_raw(p1, p2, p) < 0.0 && t.adj[0] != NONE {
                cur = t.adj[0];
                continue;
            }
            // Edge 1 opposite v1 is (v2, v0)
            if orient2d_raw(p2, p0, p) < 0.0 && t.adj[1] != NONE {
                cur = t.adj[1];
                continue;
            }
            // Edge 2 opposite v2 is (v0, v1)
            if orient2d_raw(p0, p1, p) < 0.0 && t.adj[2] != NONE {
                cur = t.adj[2];
                continue;
            }
            return Some(cur);
        }

        // Deterministic fallback linear scan if walk ever exceeds step budget.
        for (idx, t) in self.tris.iter().enumerate() {
            let p0 = self.pts[t.v[0] as usize];
            let p1 = self.pts[t.v[1] as usize];
            let p2 = self.pts[t.v[2] as usize];
            if orient2d_raw(p1, p2, p) >= 0.0
                && orient2d_raw(p2, p0, p) >= 0.0
                && orient2d_raw(p0, p1, p) >= 0.0
            {
                return Some(idx as u32);
            }
        }
        None
    }

    /// Insert vertex `vi` into the Delaunay triangulation, returning a recent triangle index.
    fn insert_vertex(&mut self, vi: u32, hint_tri: u32) -> Result<u32, GeomError> {
        let p = self.pts[vi as usize];
        let t_idx = self.locate(p, hint_tri).ok_or_else(|| {
            GeomError::DegenerateMesh(format!("failed to locate vertex {vi} in triangulation"))
        })?;

        let t = self.tris[t_idx as usize];
        let p0 = self.pts[t.v[0] as usize];
        let p1 = self.pts[t.v[1] as usize];
        let p2 = self.pts[t.v[2] as usize];

        // Skip exact duplicate XY points, recording canonical remap for breaklines.
        if p == p0 {
            self.dup_remap[vi as usize] = t.v[0];
            return Ok(t_idx);
        }
        if p == p1 {
            self.dup_remap[vi as usize] = t.v[1];
            return Ok(t_idx);
        }
        if p == p2 {
            self.dup_remap[vi as usize] = t.v[2];
            return Ok(t_idx);
        }

        let o0 = orient2d_raw(p1, p2, p); // edge 0 (opposite v0)
        let o1 = orient2d_raw(p2, p0, p); // edge 1 (opposite v1)
        let o2 = orient2d_raw(p0, p1, p); // edge 2 (opposite v2)

        let on_edge = if o0 == 0.0 {
            Some(0usize)
        } else if o1 == 0.0 {
            Some(1usize)
        } else if o2 == 0.0 {
            Some(2usize)
        } else {
            None
        };

        self.flip_stack.clear();

        if let Some(k) = on_edge {
            self.split_on_edge(t_idx, k, vi);
        } else {
            self.split_interior(t_idx, vi);
        }

        self.legalize_delaunay();
        Ok(self.vertex_to_tri[vi as usize])
    }

    fn split_interior(&mut self, t_idx: u32, vi: u32) {
        let t = self.tris[t_idx as usize];
        let [v0, v1, v2] = t.v;
        let [n0, n1, n2] = t.adj;

        let t0 = t_idx;
        let t1 = self.tris.len() as u32;
        let t2 = t1 + 1;

        self.tris[t0 as usize] = Tri {
            v: [v0, v1, vi],
            adj: [t1, t2, n2],
        };
        self.tris.push(Tri {
            v: [v1, v2, vi],
            adj: [t2, t0, n0],
        });
        self.tris.push(Tri {
            v: [v2, v0, vi],
            adj: [t0, t1, n1],
        });

        self.replace_neighbor(n0, t_idx, t1);
        self.replace_neighbor(n1, t_idx, t2);

        self.set_vertex_tri(v0, t0);
        self.set_vertex_tri(v1, t1);
        self.set_vertex_tri(v2, t2);
        self.set_vertex_tri(vi, t0);

        self.flip_stack.push((t0, 2));
        self.flip_stack.push((t1, 2));
        self.flip_stack.push((t2, 2));
    }

    fn split_on_edge(&mut self, t_idx: u32, k: usize, vi: u32) {
        let t = self.tris[t_idx as usize];
        let k1 = (k + 1) % 3;
        let k2 = (k + 2) % 3;
        let vc = t.v[k];
        let va = t.v[k1];
        let vb = t.v[k2];
        let n_ca = t.adj[k2]; // opposite vb, across (vc, va)
        let n_bc = t.adj[k1]; // opposite va, across (vb, vc)
        let u_idx = t.adj[k]; // neighbor across (va, vb)

        if u_idx == NONE {
            let t0 = t_idx;
            let t1 = self.tris.len() as u32;
            self.tris[t0 as usize] = Tri {
                v: [vc, va, vi],
                adj: [NONE, t1, n_ca],
            };
            self.tris.push(Tri {
                v: [vb, vc, vi],
                adj: [t0, NONE, n_bc],
            });
            self.replace_neighbor(n_bc, t_idx, t1);
            self.set_vertex_tri(vc, t0);
            self.set_vertex_tri(va, t0);
            self.set_vertex_tri(vb, t1);
            self.set_vertex_tri(vi, t0);
            self.flip_stack.push((t0, 2));
            self.flip_stack.push((t1, 2));
            return;
        }

        let Some(uk) = self.find_neighbor_slot(u_idx, t_idx) else {
            return;
        };
        let u = self.tris[u_idx as usize];
        let uk1 = (uk + 1) % 3;
        let uk2 = (uk + 2) % 3;
        let vd = u.v[uk];
        let n_db = u.adj[uk2]; // opposite va, across (vd, vb)
        let n_ad = u.adj[uk1]; // opposite vb, across (va, vd)

        let t0 = t_idx;
        let u0 = u_idx;
        let t1 = self.tris.len() as u32;
        let u1 = t1 + 1;

        self.tris[t0 as usize] = Tri {
            v: [vc, va, vi],
            adj: [u0, t1, n_ca],
        };
        self.tris[u0 as usize] = Tri {
            v: [va, vd, vi],
            adj: [u1, t0, n_ad],
        };
        self.tris.push(Tri {
            v: [vb, vc, vi],
            adj: [t0, u1, n_bc],
        });
        self.tris.push(Tri {
            v: [vd, vb, vi],
            adj: [t1, u0, n_db],
        });

        self.replace_neighbor(n_bc, t_idx, t1);
        self.replace_neighbor(n_db, u_idx, u1);

        self.set_vertex_tri(vc, t0);
        self.set_vertex_tri(va, t0);
        self.set_vertex_tri(vb, t1);
        self.set_vertex_tri(vd, u0);
        self.set_vertex_tri(vi, t0);

        self.flip_stack.push((t0, 2));
        self.flip_stack.push((t1, 2));
        self.flip_stack.push((u0, 2));
        self.flip_stack.push((u1, 2));
    }

    /// Flip edge opposite local vertex `k` of triangle `t_idx`, returning the new diagonal `[p, d]`.
    fn flip_edge(&mut self, t_idx: u32, k: usize) -> Option<[u32; 2]> {
        let t = self.tris[t_idx as usize];
        let u_idx = t.adj[k];
        if u_idx == NONE {
            return None;
        }
        let uk = self.find_neighbor_slot(u_idx, t_idx)?;

        let k1 = (k + 1) % 3;
        let k2 = (k + 2) % 3;
        let p = t.v[k];
        let a = t.v[k1];
        let b = t.v[k2];
        let n_pa = t.adj[k2]; // across (p, a)
        let n_bp = t.adj[k1]; // across (b, p)

        let u = self.tris[u_idx as usize];
        let uk1 = (uk + 1) % 3;
        let uk2 = (uk + 2) % 3;
        let d = u.v[uk];
        let n_db = u.adj[uk2]; // across (d, b)
        let n_ad = u.adj[uk1]; // across (a, d)

        self.tris[t_idx as usize] = Tri {
            v: [p, a, d],
            adj: [n_ad, u_idx, n_pa],
        };
        self.tris[u_idx as usize] = Tri {
            v: [p, d, b],
            adj: [n_db, n_bp, t_idx],
        };

        self.replace_neighbor(n_ad, u_idx, t_idx);
        self.replace_neighbor(n_bp, t_idx, u_idx);

        self.set_vertex_tri(p, t_idx);
        self.set_vertex_tri(a, t_idx);
        self.set_vertex_tri(d, t_idx);
        self.set_vertex_tri(b, u_idx);

        Some([p, d])
    }

    fn legalize_delaunay(&mut self) {
        while let Some((t_idx, k)) = self.flip_stack.pop() {
            let t = self.tris[t_idx as usize];
            let u_idx = t.adj[k];
            if u_idx == NONE {
                continue;
            }
            let Some(uk) = self.find_neighbor_slot(u_idx, t_idx) else {
                continue;
            };

            let p = t.v[k];
            let a = t.v[(k + 1) % 3];
            let b = t.v[(k + 2) % 3];
            let d = self.tris[u_idx as usize].v[uk];

            let pp = self.pts[p as usize];
            let pa = self.pts[a as usize];
            let pb = self.pts[b as usize];
            let pd = self.pts[d as usize];

            // Strict incircle test: avoids infinite flips on cocircular grids.
            if incircle_raw(pp, pa, pb, pd) > 0.0
                && orient2d_raw(pp, pd, pa) < 0.0
                && orient2d_raw(pp, pd, pb) > 0.0
                && self.flip_edge(t_idx, k).is_some()
            {
                self.flip_stack.push((t_idx, 0));
                self.flip_stack.push((u_idx, 0));
            }
        }
    }

    /// Rebuild `vertex_to_tri` for all vertices currently referenced by triangles.
    fn rebuild_vertex_to_tri(&mut self) {
        self.vertex_to_tri.fill(NONE);
        for (ti, t) in self.tris.iter().enumerate() {
            let ti_u32 = ti as u32;
            for &v in &t.v {
                if let Some(slot) = self.vertex_to_tri.get_mut(v as usize) {
                    *slot = ti_u32;
                }
            }
        }
    }

    /// Collect all triangles incident to vertex `v` by orbiting around `v`.
    fn incident_triangles(&self, v: u32, out: &mut Vec<u32>) {
        out.clear();
        let start = match self.vertex_to_tri.get(v as usize).copied() {
            Some(t) if t != NONE => t,
            _ => return,
        };

        // Orbit CCW around `v`: if `v == t.v[i]`, edge `(v, t.v[(i+1)%3])` is opposite `(i+2)%3`,
        // so stepping to `t.adj[(i+2)%3]` moves CW; stepping to `t.adj[(i+1)%3]` moves CCW.
        let mut cur = start;
        let limit = self.tris.len() + 1;
        for _ in 0..limit {
            out.push(cur);
            let t = self.tris[cur as usize];
            let Some(pos) = vertex_pos(t.v, v) else {
                break;
            };
            let next = t.adj[(pos + 1) % 3];
            if next == NONE || next == start {
                if next == start {
                    return;
                }
                break;
            }
            cur = next;
        }

        // If we hit a boundary, also orbit in the opposite direction from `start`.
        let mut cur = start;
        for _ in 0..limit {
            let t = self.tris[cur as usize];
            let Some(pos) = vertex_pos(t.v, v) else {
                break;
            };
            let prev = t.adj[(pos + 2) % 3];
            if prev == NONE || prev == start {
                break;
            }
            out.push(prev);
            cur = prev;
        }
    }

    /// Find `(tri_idx, opp_slot)` for undirected edge `(a, b)`.
    fn find_edge(&self, a: u32, b: u32, scratch: &mut Vec<u32>) -> Option<(u32, usize)> {
        self.incident_triangles(a, scratch);
        for &ti in scratch.iter() {
            let v = self.tris[ti as usize].v;
            if let Some(pa) = vertex_pos(v, a) {
                if v[(pa + 1) % 3] == b {
                    return Some((ti, (pa + 2) % 3));
                }
                if v[(pa + 2) % 3] == b {
                    return Some((ti, (pa + 1) % 3));
                }
            }
        }
        None
    }

    /// Recover all constraint segments via Sloan's edge-swap + local Delaunay restoration.
    fn recover_constraints(&mut self, breaklines: &[[u32; 2]]) -> Result<Vec<[u32; 2]>, GeomError> {
        self.rebuild_vertex_to_tri();

        let mut pending: VecDeque<[u32; 2]> = VecDeque::new();
        let mut initial_unique: BTreeSet<[u32; 2]> = BTreeSet::new();
        for &[u, v] in breaklines {
            if u != v {
                initial_unique.insert(canonical_edge(u, v));
            }
        }
        for e in initial_unique {
            pending.push_back(e);
        }

        let mut constrained: BTreeSet<[u32; 2]> = BTreeSet::new();
        let mut fan_scratch: Vec<u32> = Vec::with_capacity(32);

        while let Some([u, v]) = pending.pop_front() {
            let canon_uv = canonical_edge(u, v);
            if constrained.contains(&canon_uv) {
                continue;
            }
            if self.find_edge(u, v, &mut fan_scratch).is_some() {
                constrained.insert(canon_uv);
                continue;
            }

            let pu = self.pts[u as usize];
            let pv = self.pts[v as usize];
            let uv_vec = pv - pu;
            let uv_len_sq = uv_vec.length_sq();
            if uv_len_sq == 0.0 {
                continue;
            }

            // Walk from u to v to collect all crossing edges (or detect a collinear vertex w on (u, v)).
            self.incident_triangles(u, &mut fan_scratch);
            let mut split_vertex: Option<u32> = None;
            let mut start_cross: Option<(u32, u32, u32)> = None; // (tri_idx, right_v, left_v)

            for &ti in &fan_scratch {
                let t = self.tris[ti as usize];
                let Some(pos) = vertex_pos(t.v, u) else {
                    continue;
                };
                let r = t.v[(pos + 1) % 3];
                let l = t.v[(pos + 2) % 3];
                if r == v || l == v {
                    constrained.insert(canon_uv);
                    split_vertex = Some(NONE); // sentinel meaning already present
                    break;
                }
                let pr = self.pts[r as usize];
                let pl = self.pts[l as usize];
                let or = orient2d_raw(pu, pv, pr);
                let ol = orient2d_raw(pu, pv, pl);

                if or == 0.0 && point_strictly_between(pu, pv, pr) {
                    split_vertex = Some(r);
                    break;
                }
                if ol == 0.0 && point_strictly_between(pu, pv, pl) {
                    split_vertex = Some(l);
                    break;
                }
                if or < 0.0 && ol > 0.0 {
                    start_cross = Some((ti, r, l));
                    break;
                }
            }

            if let Some(w) = split_vertex {
                if w == NONE {
                    continue;
                }
                pending.push_front([w, v]);
                pending.push_front([u, w]);
                continue;
            }

            let Some((mut cur_tri, mut r, mut l)) = start_cross else {
                return Err(GeomError::ConstraintRecoveryFailed {
                    u,
                    v,
                    reason: "could not find starting triangle crossing constraint segment"
                        .to_string(),
                });
            };

            let mut crossing: VecDeque<[u32; 2]> = VecDeque::new();
            crossing.push_back([r, l]);

            let walk_limit = self.tris.len() + 16;
            let mut reached_v = false;
            let mut walk_split: Option<u32> = None;

            for _ in 0..walk_limit {
                let t = self.tris[cur_tri as usize];
                // Find the slot opposite edge (r, l)
                let Some(r_pos) = vertex_pos(t.v, r) else {
                    break;
                };
                let opp_slot = if t.v[(r_pos + 1) % 3] == l {
                    (r_pos + 2) % 3
                } else {
                    (r_pos + 1) % 3
                };
                let next_tri = t.adj[opp_slot];
                if next_tri == NONE {
                    break;
                }
                let Some(nk) = self.find_neighbor_slot(next_tri, cur_tri) else {
                    break;
                };
                let w = self.tris[next_tri as usize].v[nk];
                if w == v {
                    reached_v = true;
                    break;
                }
                let pw = self.pts[w as usize];
                let ow = orient2d_raw(pu, pv, pw);
                if ow == 0.0 && point_strictly_between(pu, pv, pw) {
                    walk_split = Some(w);
                    break;
                } else if ow > 0.0 {
                    l = w;
                } else {
                    r = w;
                }
                crossing.push_back([r, l]);
                cur_tri = next_tri;
            }

            if let Some(w) = walk_split {
                pending.push_front([w, v]);
                pending.push_front([u, w]);
                continue;
            }

            if !reached_v {
                return Err(GeomError::ConstraintRecoveryFailed {
                    u,
                    v,
                    reason: "walk along constraint segment did not reach target vertex".to_string(),
                });
            }

            // Sloan's edge swapping loop.
            let mut new_edges: Vec<[u32; 2]> = Vec::new();
            let max_swaps = crossing
                .len()
                .saturating_mul(crossing.len())
                .saturating_mul(8)
                + 128;
            let mut iters = 0usize;

            while let Some([ea, eb]) = crossing.pop_front() {
                iters += 1;
                if iters > max_swaps {
                    return Err(GeomError::ConstraintRecoveryFailed {
                        u,
                        v,
                        reason: "edge-swap iteration limit exceeded".to_string(),
                    });
                }

                let canon_e = canonical_edge(ea, eb);
                if constrained.contains(&canon_e) {
                    return Err(GeomError::ConstraintRecoveryFailed {
                        u,
                        v,
                        reason: format!(
                            "breakline crosses existing constrained edge [{}, {}]",
                            canon_e[0], canon_e[1]
                        ),
                    });
                }

                let Some((t_idx, k)) = self.find_edge(ea, eb, &mut fan_scratch) else {
                    // Already removed by an earlier swap.
                    continue;
                };
                let u_idx = self.tris[t_idx as usize].adj[k];
                if u_idx == NONE {
                    return Err(GeomError::ConstraintRecoveryFailed {
                        u,
                        v,
                        reason: "crossing edge lies on domain boundary".to_string(),
                    });
                }
                let Some(uk) = self.find_neighbor_slot(u_idx, t_idx) else {
                    continue;
                };

                let t = self.tris[t_idx as usize];
                let c = t.v[k];
                let a_t = t.v[(k + 1) % 3];
                let b_t = t.v[(k + 2) % 3];
                let d = self.tris[u_idx as usize].v[uk];

                let pc = self.pts[c as usize];
                let pd = self.pts[d as usize];
                let pa = self.pts[a_t as usize];
                let pb = self.pts[b_t as usize];

                // Check strict convexity of quad (c, a_t, d, b_t).
                if orient2d_raw(pc, pd, pa) < 0.0 && orient2d_raw(pc, pd, pb) > 0.0 {
                    if let Some([nc, nd]) = self.flip_edge(t_idx, k) {
                        let canon_new = canonical_edge(nc, nd);
                        if canon_new != canon_uv
                            && segment_intersects_strict_raw(
                                pu,
                                pv,
                                self.pts[nc as usize],
                                self.pts[nd as usize],
                            )
                        {
                            crossing.push_back([nc, nd]);
                        } else {
                            new_edges.push(canon_new);
                        }
                    }
                } else {
                    crossing.push_back([ea, eb]);
                }
            }

            if self.find_edge(u, v, &mut fan_scratch).is_none() {
                return Err(GeomError::ConstraintRecoveryFailed {
                    u,
                    v,
                    reason: "constraint edge absent after cavity swaps".to_string(),
                });
            }
            constrained.insert(canon_uv);

            // Local Delaunay restoration on non-constrained swapped edges.
            let max_passes = new_edges.len().saturating_mul(4) + 16;
            for _ in 0..max_passes {
                let mut flipped_any = false;
                for edge in &mut new_edges {
                    if *edge == canon_uv || constrained.contains(edge) {
                        continue;
                    }
                    let Some((t_idx, k)) = self.find_edge(edge[0], edge[1], &mut fan_scratch)
                    else {
                        continue;
                    };
                    let u_idx = self.tris[t_idx as usize].adj[k];
                    if u_idx == NONE {
                        continue;
                    }
                    let Some(uk) = self.find_neighbor_slot(u_idx, t_idx) else {
                        continue;
                    };

                    let t = self.tris[t_idx as usize];
                    let p = t.v[k];
                    let a = t.v[(k + 1) % 3];
                    let b = t.v[(k + 2) % 3];
                    let d = self.tris[u_idx as usize].v[uk];

                    let pp = self.pts[p as usize];
                    let pa = self.pts[a as usize];
                    let pb = self.pts[b as usize];
                    let pd = self.pts[d as usize];

                    if incircle_raw(pp, pa, pb, pd) > 0.0
                        && orient2d_raw(pp, pd, pa) < 0.0
                        && orient2d_raw(pp, pd, pb) > 0.0
                    {
                        if let Some([np, nd]) = self.flip_edge(t_idx, k) {
                            *edge = canonical_edge(np, nd);
                            flipped_any = true;
                        }
                    }
                }
                if !flipped_any {
                    break;
                }
            }
        }

        Ok(constrained.into_iter().collect())
    }
}

#[inline]
fn vertex_pos(v: [u32; 3], target: u32) -> Option<usize> {
    if v[0] == target {
        Some(0)
    } else if v[1] == target {
        Some(1)
    } else if v[2] == target {
        Some(2)
    } else {
        None
    }
}

#[inline]
fn point_strictly_between(a: Vec2, b: Vec2, p: Vec2) -> bool {
    let ab = b - a;
    let ap = p - a;
    let dot = ap.dot(ab);
    dot > 0.0 && dot < ab.length_sq()
}

/// Interleave lower 16 bits of `x` and `y` into a 32-bit Morton Z-order key.
#[inline]
fn morton_2d(x: u32, y: u32) -> u32 {
    fn spread(mut v: u32) -> u32 {
        v &= 0x0000_FFFF;
        v = (v | (v << 8)) & 0x00FF_00FF;
        v = (v | (v << 4)) & 0x0F0F_0F0F;
        v = (v | (v << 2)) & 0x3333_3333;
        v = (v | (v << 1)) & 0x5555_5555;
        v
    }
    spread(x) | (spread(y) << 1)
}

/// Build a deterministic 2.5D Constrained Delaunay Triangulation (CDT) in full `f64`
/// using Shewchuk adaptive-precision predicates in a local shifted coordinate frame.
pub fn build_cdt(
    vertices: &[Vec3],
    breaklines: &[[u32; 2]],
    min_triangle_area: f64,
) -> Result<TinMesh, GeomError> {
    if !min_triangle_area.is_finite() || min_triangle_area < 0.0 {
        return Err(GeomError::InvalidTolerance(min_triangle_area));
    }
    if vertices.len() < 3 {
        return Err(GeomError::InsufficientPoints {
            count: vertices.len(),
        });
    }
    for &v in vertices {
        if !v.is_finite() {
            return Err(GeomError::NonFiniteCoordinate(v.x, v.y, v.z));
        }
    }
    for &[u, v] in breaklines {
        if (u as usize) >= vertices.len() || (v as usize) >= vertices.len() {
            return Err(GeomError::InvalidBreaklineIndex {
                u,
                v,
                vertex_count: vertices.len(),
            });
        }
    }

    let frame = LocalFrame::from_points(vertices).ok_or(GeomError::EmptyInput)?;
    let local_pts: Vec<Vec2> = vertices
        .iter()
        .map(|&v| frame.to_local_2d(v.xy()))
        .collect();

    // Verify points are not all collinear in XY.
    let p0 = local_pts[0];
    let mut farthest_idx = 0usize;
    let mut farthest_d2 = 0.0;
    for (i, &p) in local_pts.iter().enumerate().skip(1) {
        let d2 = p0.distance_sq(p);
        if d2 > farthest_d2 {
            farthest_d2 = d2;
            farthest_idx = i;
        }
    }
    if farthest_d2 == 0.0 {
        return Err(GeomError::CollinearPoints);
    }
    let p1 = local_pts[farthest_idx];
    let mut has_area = false;
    for &p in &local_pts {
        if orient2d_raw(p0, p1, p) != 0.0 {
            has_area = true;
            break;
        }
    }
    if !has_area {
        return Err(GeomError::CollinearPoints);
    }

    // Compute local XY bounds for super-triangle and deterministic Morton ordering.
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &p in &local_pts {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    let dx = (max_x - min_x).max(1e-12);
    let dy = (max_y - min_y).max(1e-12);
    let span = dx.max(dy).max(1.0);
    let cx = 0.5 * (min_x + max_x);
    let cy = 0.5 * (min_y + max_y);

    // Deterministic Morton Z-order sorting for O(1) amortized walking point location.
    let mut order: Vec<(u32, u32)> = local_pts
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let nx = (((p.x - min_x) / dx).clamp(0.0, 1.0) * 65535.0) as u32;
            let ny = (((p.y - min_y) / dy).clamp(0.0, 1.0) * 65535.0) as u32;
            (morton_2d(nx, ny), i as u32)
        })
        .collect();
    order.sort_unstable_by(|&(ma, ia), &(mb, ib)| {
        ma.cmp(&mb)
            .then_with(|| {
                local_pts[ia as usize]
                    .x
                    .total_cmp(&local_pts[ib as usize].x)
            })
            .then_with(|| {
                local_pts[ia as usize]
                    .y
                    .total_cmp(&local_pts[ib as usize].y)
            })
            .then_with(|| ia.cmp(&ib))
    });

    // Large CCW super-triangle enclosing all points.
    let super_pts = [
        Vec2::new(cx - 20.0 * span, cy - 10.0 * span),
        Vec2::new(cx + 20.0 * span, cy - 10.0 * span),
        Vec2::new(cx, cy + 25.0 * span),
    ];

    let n = vertices.len() as u32;
    let mut tri_state = Triangulation::new(local_pts, super_pts);
    let mut hint = 0u32;

    for &(_, vi) in &order {
        hint = tri_state.insert_vertex(vi, hint)?;
    }

    let constrained_edges = if breaklines.is_empty() {
        Vec::new()
    } else {
        let remapped: Vec<[u32; 2]> = breaklines
            .iter()
            .filter_map(|&[u, v]| {
                let ru = tri_state.dup_remap.get(u as usize).copied().unwrap_or(u);
                let rv = tri_state.dup_remap.get(v as usize).copied().unwrap_or(v);
                (ru != rv).then_some([ru, rv])
            })
            .collect();
        if remapped.is_empty() {
            Vec::new()
        } else {
            tri_state.recover_constraints(&remapped)?
        }
    };

    // Strip super-triangle vertices and filter degenerate triangles.
    let mut triangles: Vec<[u32; 3]> = Vec::with_capacity(tri_state.tris.len());
    for t in &tri_state.tris {
        if t.v[0] >= n || t.v[1] >= n || t.v[2] >= n {
            continue;
        }
        let a = vertices[t.v[0] as usize];
        let b = vertices[t.v[1] as usize];
        let c = vertices[t.v[2] as usize];
        let orient = orient2d_raw(
            tri_state.pts[t.v[0] as usize],
            tri_state.pts[t.v[1] as usize],
            tri_state.pts[t.v[2] as usize],
        );
        if orient == 0.0 {
            continue;
        }
        let area = triangle_area_2d_local(a, b, c);
        if area < min_triangle_area {
            continue;
        }
        let ccw = if orient > 0.0 {
            t.v
        } else {
            [t.v[0], t.v[2], t.v[1]]
        };
        triangles.push(canonical_ccw_triangle(ccw));
    }

    if triangles.is_empty() {
        return Err(GeomError::DegenerateMesh(
            "CDT produced zero valid triangles above min_triangle_area".to_string(),
        ));
    }

    triangles.sort_unstable();
    triangles.dedup();

    // Verify all constrained edges are present in the final triangle topology.
    if !constrained_edges.is_empty() {
        let mut present_edges: BTreeSet<[u32; 2]> = BTreeSet::new();
        for &[a, b, c] in &triangles {
            present_edges.insert(canonical_edge(a, b));
            present_edges.insert(canonical_edge(b, c));
            present_edges.insert(canonical_edge(c, a));
        }
        for &edge in &constrained_edges {
            if !present_edges.contains(&edge) {
                return Err(GeomError::ConstraintRecoveryFailed {
                    u: edge[0],
                    v: edge[1],
                    reason: "constraint edge missing from final triangulated mesh".to_string(),
                });
            }
        }
    }

    let mut mesh = TinMesh {
        vertices: vertices.iter().map(|v| v.to_array()).collect(),
        triangles,
        aabb: Aabb3::new(Vec3::ZERO, Vec3::ZERO),
        breakline_edges: constrained_edges,
    };
    mesh.recompute_aabb();
    Ok(mesh)
}

/// Remove triangles having at least one edge longer than `max_edge_length` (2D XY or 3D slope),
/// prune orphaned breakline edges, compact vertices, and recompute AABB.
pub fn filter_max_edge_length(
    mesh: &TinMesh,
    max_edge_length: f64,
    mode: EdgeLengthMode,
) -> Result<TinMesh, GeomError> {
    filter_max_edge_length_with_options(mesh, max_edge_length, mode, false)
}

/// Remove triangles having at least one edge longer than `max_edge_length` (2D XY or 3D slope).
///
/// When `preserve_breaklines` is `true`, edges registered in `mesh.breakline_edges` are exempt
/// from the length threshold so long straight bench crest/toe walls are not punched out;
/// a triangle is only removed if a non-breakline edge exceeds `max_edge_length`.
pub fn filter_max_edge_length_with_options(
    mesh: &TinMesh,
    max_edge_length: f64,
    mode: EdgeLengthMode,
    preserve_breaklines: bool,
) -> Result<TinMesh, GeomError> {
    filter_max_edge_length_scoped(
        mesh,
        max_edge_length,
        mode,
        preserve_breaklines,
        EdgeTrimScope::AllTriangles,
    )
}

/// Remove triangles exceeding `max_edge_length` with configurable `scope`:
/// - [`EdgeTrimScope::BoundaryPeel`]: iteratively peels only exterior triangles whose exposed
///   boundary edge exceeds `max_edge_length`, eliminating concave-hull bridge triangles without
///   punching holes in sparse interior regions.
/// - [`EdgeTrimScope::AllTriangles`]: removes any triangle anywhere in the mesh with an edge
///   exceeding `max_edge_length`.
pub fn filter_max_edge_length_scoped(
    mesh: &TinMesh,
    max_edge_length: f64,
    mode: EdgeLengthMode,
    preserve_breaklines: bool,
    scope: EdgeTrimScope,
) -> Result<TinMesh, GeomError> {
    if !max_edge_length.is_finite() || max_edge_length <= 0.0 {
        return Err(GeomError::InvalidParameter(format!(
            "max_edge_length must be finite and > 0, got {max_edge_length}"
        )));
    }
    let max_len_sq = max_edge_length * max_edge_length;

    let bl_set: HashSet<[u32; 2]> = if preserve_breaklines && !mesh.breakline_edges.is_empty() {
        mesh.breakline_edges
            .iter()
            .map(|&[u, v]| canonical_edge(u, v))
            .collect()
    } else {
        HashSet::new()
    };

    let edge_ok = |u: u32, v: u32, pu: Vec3, pv: Vec3| -> bool {
        if preserve_breaklines && bl_set.contains(&canonical_edge(u, v)) {
            return true;
        }
        let d_sq = match mode {
            EdgeLengthMode::Plan2D => pu.xy().distance_sq(pv.xy()),
            EdgeLengthMode::Slope3D => (pv - pu).length_sq(),
        };
        d_sq <= max_len_sq
    };

    let kept_tris: Vec<[u32; 3]> = match scope {
        EdgeTrimScope::AllTriangles => {
            let mut kept = Vec::with_capacity(mesh.triangles.len());
            for &[i0, i1, i2] in &mesh.triangles {
                let (Some(a), Some(b), Some(c)) = (
                    mesh.vertex_vec3(i0),
                    mesh.vertex_vec3(i1),
                    mesh.vertex_vec3(i2),
                ) else {
                    continue;
                };
                if edge_ok(i0, i1, a, b) && edge_ok(i1, i2, b, c) && edge_ok(i2, i0, c, a) {
                    kept.push([i0, i1, i2]);
                }
            }
            kept
        }
        EdgeTrimScope::BoundaryPeel => {
            let tri_count = mesh.triangles.len();
            let mut tri_edges: Vec<[[u32; 2]; 3]> = Vec::with_capacity(tri_count);
            let mut tri_edge_long: Vec<[bool; 3]> = Vec::with_capacity(tri_count);
            let mut valid_tri = vec![false; tri_count];
            let mut edge_tris: HashMap<[u32; 2], Vec<usize>> =
                HashMap::with_capacity(tri_count.saturating_mul(2));

            for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
                let (Some(a), Some(b), Some(c)) = (
                    mesh.vertex_vec3(i0),
                    mesh.vertex_vec3(i1),
                    mesh.vertex_vec3(i2),
                ) else {
                    tri_edges.push([[0, 0]; 3]);
                    tri_edge_long.push([false; 3]);
                    continue;
                };
                valid_tri[ti] = true;
                let edges = [
                    canonical_edge(i0, i1),
                    canonical_edge(i1, i2),
                    canonical_edge(i2, i0),
                ];
                let longs = [
                    !edge_ok(i0, i1, a, b),
                    !edge_ok(i1, i2, b, c),
                    !edge_ok(i2, i0, c, a),
                ];
                for e in edges {
                    edge_tris.entry(e).or_default().push(ti);
                }
                tri_edges.push(edges);
                tri_edge_long.push(longs);
            }

            let mut live_count: HashMap<[u32; 2], u32> = edge_tris
                .iter()
                .map(|(&e, tris)| (e, tris.len() as u32))
                .collect();

            let mut removed = vec![false; tri_count];
            let mut queued = vec![false; tri_count];
            let mut queue: VecDeque<usize> = VecDeque::new();

            for ti in 0..tri_count {
                if !valid_tri[ti] {
                    removed[ti] = true;
                    continue;
                }
                let peelable = (0..3).any(|k| {
                    tri_edge_long[ti][k]
                        && live_count.get(&tri_edges[ti][k]).copied().unwrap_or(0) == 1
                });
                if peelable {
                    queued[ti] = true;
                    queue.push_back(ti);
                }
            }

            while let Some(ti) = queue.pop_front() {
                if removed[ti] {
                    continue;
                }
                removed[ti] = true;
                for &e in &tri_edges[ti] {
                    let new_cnt = if let Some(cnt) = live_count.get_mut(&e) {
                        *cnt = cnt.saturating_sub(1);
                        *cnt
                    } else {
                        0
                    };
                    if new_cnt == 1 {
                        if let Some(nbs) = edge_tris.get(&e) {
                            for &nb in nbs {
                                if !removed[nb] && !queued[nb] {
                                    let nb_peelable = (0..3)
                                        .any(|k| tri_edges[nb][k] == e && tri_edge_long[nb][k]);
                                    if nb_peelable {
                                        queued[nb] = true;
                                        queue.push_back(nb);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let mut kept = Vec::with_capacity(tri_count);
            for (ti, &tri) in mesh.triangles.iter().enumerate() {
                if !removed[ti] {
                    kept.push(tri);
                }
            }
            kept
        }
    };

    if kept_tris.is_empty() {
        return Err(GeomError::DegenerateMesh(format!(
            "all triangles exceeded max_edge_length ({max_edge_length} m)"
        )));
    }

    let mut out = TinMesh {
        vertices: mesh.vertices.clone(),
        triangles: kept_tris,
        aabb: mesh.aabb,
        breakline_edges: mesh.breakline_edges.clone(),
    };
    out.retain_present_breaklines();
    out.compact_vertices();
    out.recompute_aabb();
    Ok(out)
}
