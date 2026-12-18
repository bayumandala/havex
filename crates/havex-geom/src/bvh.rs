use crate::aabb::{Aabb2, Aabb3};
use crate::math::{LocalFrame, Vec2, Vec3};
use crate::predicates::{barycentric_z, point_in_triangle_2d};
use crate::tin::TinMesh;
use serde::{Deserialize, Serialize};

const LEAF_SIZE: usize = 4;
const TRAVERSAL_STACK_CAP: usize = 128;

/// Single node in a cache-friendly flat BVH array.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BvhNode {
    /// Full 3D AABB (serves both 2D XY and 3D queries).
    pub aabb: Aabb3,
    /// For internal nodes (`count == 0`): index of right child (`left_child = node_idx + 1`).
    /// For leaf nodes (`count > 0`): starting offset into `FlatBvh::prim_indices`.
    pub first_or_right: u32,
    /// `0` for internal nodes; `> 0` for leaf primitive count.
    pub count: u32,
}

/// Flat contiguous 2D/3D Bounding Volume Hierarchy over a [`TinMesh`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FlatBvh {
    pub nodes: Vec<BvhNode>,
    pub prim_indices: Vec<u32>,
}

#[derive(Clone, Copy)]
struct PrimInfo {
    index: u32,
    aabb: Aabb3,
    centroid: Vec3,
}

impl FlatBvh {
    /// Build a balanced flat BVH from all triangles of `mesh`.
    pub fn build(mesh: &TinMesh) -> Self {
        let mut prims: Vec<PrimInfo> = Vec::with_capacity(mesh.triangles.len());
        for (ti, &[i0, i1, i2]) in mesh.triangles.iter().enumerate() {
            let (Some(a), Some(b), Some(c)) = (
                mesh.vertex_vec3(i0),
                mesh.vertex_vec3(i1),
                mesh.vertex_vec3(i2),
            ) else {
                continue;
            };
            let mut bb = Aabb3::new(a, a);
            bb.expand_point(b);
            bb.expand_point(c);
            let centroid = Vec3::new(
                (a.x + b.x + c.x) / 3.0,
                (a.y + b.y + c.y) / 3.0,
                (a.z + b.z + c.z) / 3.0,
            );
            prims.push(PrimInfo {
                index: ti as u32,
                aabb: bb,
                centroid,
            });
        }
        Self::build_from_prims(prims)
    }

    /// Build a balanced flat BVH from an explicit slice of 3D AABBs.
    pub fn build_from_aabbs(aabbs: &[Aabb3]) -> Self {
        let prims: Vec<PrimInfo> = aabbs
            .iter()
            .enumerate()
            .map(|(i, &bb)| PrimInfo {
                index: i as u32,
                aabb: bb,
                centroid: bb.center(),
            })
            .collect();
        Self::build_from_prims(prims)
    }

    fn build_from_prims(mut prims: Vec<PrimInfo>) -> Self {
        if prims.is_empty() {
            return Self::default();
        }
        let n = prims.len();
        let mut bvh = Self {
            nodes: Vec::with_capacity((n / 2).max(1) + 16),
            prim_indices: Vec::with_capacity(n),
        };
        bvh.build_recursive(&mut prims);
        bvh.nodes.shrink_to_fit();
        bvh
    }

    fn build_recursive(&mut self, slice: &mut [PrimInfo]) -> u32 {
        let node_idx = self.nodes.len() as u32;
        let mut bounds = slice[0].aabb;
        let mut centroid_bounds = Aabb3::new(slice[0].centroid, slice[0].centroid);
        for p in slice.iter().skip(1) {
            bounds.expand_aabb(p.aabb);
            centroid_bounds.expand_point(p.centroid);
        }

        if slice.len() <= LEAF_SIZE {
            let first = self.prim_indices.len() as u32;
            for p in slice.iter() {
                self.prim_indices.push(p.index);
            }
            self.nodes.push(BvhNode {
                aabb: bounds,
                first_or_right: first,
                count: slice.len() as u32,
            });
            return node_idx;
        }

        // Choose longest centroid extent axis (prefer X, then Y, then Z).
        let ex = centroid_bounds.max.x - centroid_bounds.min.x;
        let ey = centroid_bounds.max.y - centroid_bounds.min.y;
        let ez = centroid_bounds.max.z - centroid_bounds.min.z;
        let axis = if ex >= ey && ex >= ez {
            0
        } else if ey >= ez {
            1
        } else {
            2
        };

        let mid = slice.len() / 2;
        slice.select_nth_unstable_by(mid, |a, b| {
            let ca = match axis {
                0 => a.centroid.x,
                1 => a.centroid.y,
                _ => a.centroid.z,
            };
            let cb = match axis {
                0 => b.centroid.x,
                1 => b.centroid.y,
                _ => b.centroid.z,
            };
            ca.total_cmp(&cb).then_with(|| a.index.cmp(&b.index))
        });

        // Reserve slot for current internal node; left child will be placed at `node_idx + 1`.
        self.nodes.push(BvhNode {
            aabb: bounds,
            first_or_right: 0,
            count: 0,
        });

        let (left_slice, right_slice) = slice.split_at_mut(mid);
        let _left = self.build_recursive(left_slice);
        let right = self.build_recursive(right_slice);
        self.nodes[node_idx as usize].first_or_right = right;
        node_idx
    }

    /// Returns `true` if the BVH has no nodes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Query all candidate triangle indices whose 2D XY AABB overlaps `query`.
    /// Uses an iterative fixed-size stack (zero heap allocation during traversal).
    pub fn query_aabb_2d(&self, query: Aabb2, out: &mut Vec<u32>) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0u32; TRAVERSAL_STACK_CAP];
        let mut sp = 1usize;

        while sp > 0 {
            sp -= 1;
            let node_idx = stack[sp];
            let node = self.nodes[node_idx as usize];
            if !node.aabb.xy().intersects(query) {
                continue;
            }
            if node.count > 0 {
                let start = node.first_or_right as usize;
                let end = start + node.count as usize;
                out.extend_from_slice(&self.prim_indices[start..end]);
            } else {
                let left = node_idx + 1;
                let right = node.first_or_right;
                if sp + 2 <= TRAVERSAL_STACK_CAP {
                    stack[sp] = right;
                    stack[sp + 1] = left;
                    sp += 2;
                }
            }
        }
    }

    /// Find the triangle containing 2D point `pt` (using robust `point_in_triangle_2d`)
    /// and return `(triangle_index, interpolated_z)`.
    /// If `pt` lies on a shared edge/vertex, deterministically returns the smallest `triangle_index`.
    pub fn query_point_xy(&self, mesh: &TinMesh, pt: Vec2) -> Option<(u32, f64)> {
        if self.nodes.is_empty() || !pt.is_finite() {
            return None;
        }
        let mut stack = [0u32; TRAVERSAL_STACK_CAP];
        let mut sp = 1usize;
        let mut best: Option<(u32, f64)> = None;

        while sp > 0 {
            sp -= 1;
            let node_idx = stack[sp];
            let node = self.nodes[node_idx as usize];
            if !node.aabb.xy().contains_point(pt) {
                continue;
            }
            if node.count > 0 {
                let start = node.first_or_right as usize;
                let end = start + node.count as usize;
                for &tri_idx in &self.prim_indices[start..end] {
                    if let Some((best_idx, _)) = best {
                        if tri_idx >= best_idx {
                            continue;
                        }
                    }
                    let Some(&[i0, i1, i2]) = mesh.triangles.get(tri_idx as usize) else {
                        continue;
                    };
                    let (Some(a), Some(b), Some(c)) = (
                        mesh.vertex_vec3(i0),
                        mesh.vertex_vec3(i1),
                        mesh.vertex_vec3(i2),
                    ) else {
                        continue;
                    };
                    let frame = LocalFrame::new(a);
                    if point_in_triangle_2d(pt, a.xy(), b.xy(), c.xy(), frame) {
                        if let Some(z) = barycentric_z(pt, a, b, c, frame) {
                            best = Some((tri_idx, z));
                        }
                    }
                }
            } else {
                let left = node_idx + 1;
                let right = node.first_or_right;
                if sp + 2 <= TRAVERSAL_STACK_CAP {
                    stack[sp] = right;
                    stack[sp + 1] = left;
                    sp += 2;
                }
            }
        }
        best
    }

    /// Query all candidate triangle indices whose 2D XY AABB intersects segment `(a, b)`
    /// using a local-shifted 2D slab test.
    pub fn query_segment_2d(&self, a: Vec2, b: Vec2, out: &mut Vec<u32>) {
        if self.nodes.is_empty() || !a.is_finite() || !b.is_finite() {
            return;
        }
        let mut stack = [0u32; TRAVERSAL_STACK_CAP];
        let mut sp = 1usize;

        while sp > 0 {
            sp -= 1;
            let node_idx = stack[sp];
            let node = self.nodes[node_idx as usize];
            if !segment_intersects_aabb_2d_local(a, b, node.aabb.xy()) {
                continue;
            }
            if node.count > 0 {
                let start = node.first_or_right as usize;
                let end = start + node.count as usize;
                out.extend_from_slice(&self.prim_indices[start..end]);
            } else {
                let left = node_idx + 1;
                let right = node.first_or_right;
                if sp + 2 <= TRAVERSAL_STACK_CAP {
                    stack[sp] = right;
                    stack[sp + 1] = left;
                    sp += 2;
                }
            }
        }
    }
}

/// Exact local-shifted 2D segment-vs-AABB slab intersection test.
#[inline]
pub fn segment_intersects_aabb_2d_local(a: Vec2, b: Vec2, bb: Aabb2) -> bool {
    let d = b - a;
    let bmin = bb.min - a;
    let bmax = bb.max - a;

    let mut t_min = 0.0_f64;
    let mut t_max = 1.0_f64;

    if d.x == 0.0 {
        if 0.0 < bmin.x || 0.0 > bmax.x {
            return false;
        }
    } else {
        let inv_x = 1.0 / d.x;
        let mut t0 = bmin.x * inv_x;
        let mut t1 = bmax.x * inv_x;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        t_min = t_min.max(t0);
        t_max = t_max.min(t1);
        if t_min > t_max {
            return false;
        }
    }

    if d.y == 0.0 {
        if 0.0 < bmin.y || 0.0 > bmax.y {
            return false;
        }
    } else {
        let inv_y = 1.0 / d.y;
        let mut t0 = bmin.y * inv_y;
        let mut t1 = bmax.y * inv_y;
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        t_min = t_min.max(t0);
        t_max = t_max.min(t1);
        if t_min > t_max {
            return false;
        }
    }

    t_min <= t_max
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_bvh_nodes_are_shrunk_to_fit() {
        let aabbs: Vec<Aabb3> = (0..1_000)
            .map(|i| {
                let x = i as f64;
                Aabb3::new(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 1.0, 1.0))
            })
            .collect();
        let bvh = FlatBvh::build_from_aabbs(&aabbs);
        assert_eq!(bvh.nodes.capacity(), bvh.nodes.len());
        assert!(bvh.nodes.len() < aabbs.len());
    }
}
