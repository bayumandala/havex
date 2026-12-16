use crate::aabb::Aabb2;
use crate::bvh::FlatBvh;
use crate::error::GeomError;
use crate::math::Vec2;
use crate::primitives::BoundaryPolygon;
use crate::tin::TinMesh;
use crate::volume::{NeumaierSum, COPLANAR_DZ_EPS};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

const MAX_GRID_CELLS: usize = 50_000_000;

/// Secondary regular-grid difference evaluation result used for fast sanity checks
/// against exact analytical TIN-to-TIN volumes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridDiffResult {
    pub cut_volume_bcm: f64,
    pub fill_volume_bcm: f64,
    pub net_volume_bcm: f64,
    pub covered_area_m2: f64,
    pub nx: usize,
    pub ny: usize,
    pub origin: Vec2,
    pub cell_size: f64,
    pub dz_samples: Vec<Option<f64>>,
}

/// Evaluate regular-grid elevation differences `dz = Z_top - Z_bottom` at cell centers
/// using `FlatBvh::query_point_xy` and deterministic `rayon` parallel sampling.
pub fn evaluate_grid_diff(
    top: &TinMesh,
    bottom: &TinMesh,
    cell_size: f64,
    boundaries: Option<&[BoundaryPolygon]>,
) -> Result<GridDiffResult, GeomError> {
    if !cell_size.is_finite() || cell_size <= 0.0 {
        return Err(GeomError::InvalidGridCellSize(cell_size));
    }
    if top.triangles.is_empty() || bottom.triangles.is_empty() {
        return Err(GeomError::EmptyInput);
    }

    let boundary_union_aabb = if let Some(polys) = boundaries {
        if polys.is_empty() {
            return Err(GeomError::InvalidBoundaryPolygon(
                "at least one boundary polygon is required".to_string(),
            ));
        }
        let mut union: Option<Aabb2> = None;
        for b in polys {
            if b.exterior.len() < 3 {
                return Err(GeomError::InvalidBoundaryPolygon(
                    "boundary exterior requires at least 3 vertices".to_string(),
                ));
            }
            let bb = b.aabb().ok_or_else(|| {
                GeomError::InvalidBoundaryPolygon("could not compute boundary AABB".to_string())
            })?;
            union = Some(match union {
                None => bb,
                Some(mut u) => {
                    u.expand_aabb(bb);
                    u
                }
            });
        }
        union
    } else {
        None
    };

    let mut eval_min_x = top.aabb.min.x.max(bottom.aabb.min.x);
    let mut eval_min_y = top.aabb.min.y.max(bottom.aabb.min.y);
    let mut eval_max_x = top.aabb.max.x.min(bottom.aabb.max.x);
    let mut eval_max_y = top.aabb.max.y.min(bottom.aabb.max.y);

    if let Some(b_bb) = boundary_union_aabb {
        eval_min_x = eval_min_x.max(b_bb.min.x);
        eval_min_y = eval_min_y.max(b_bb.min.y);
        eval_max_x = eval_max_x.min(b_bb.max.x);
        eval_max_y = eval_max_y.min(b_bb.max.y);
    }

    if eval_min_x > eval_max_x || eval_min_y > eval_max_y {
        return Ok(GridDiffResult {
            cut_volume_bcm: 0.0,
            fill_volume_bcm: 0.0,
            net_volume_bcm: 0.0,
            covered_area_m2: 0.0,
            nx: 0,
            ny: 0,
            origin: Vec2::ZERO,
            cell_size,
            dz_samples: Vec::new(),
        });
    }

    let origin = Vec2::new(eval_min_x, eval_min_y);
    let width = eval_max_x - eval_min_x;
    let height = eval_max_y - eval_min_y;
    let nx_f = (width / cell_size).ceil().max(1.0);
    let ny_f = (height / cell_size).ceil().max(1.0);
    if !nx_f.is_finite()
        || !ny_f.is_finite()
        || nx_f > (MAX_GRID_CELLS as f64)
        || ny_f > (MAX_GRID_CELLS as f64)
    {
        return Err(GeomError::InvalidParameter(format!(
            "grid dimensions ({nx_f} x {ny_f}) exceed maximum supported cell count ({MAX_GRID_CELLS})"
        )));
    }
    let nx = nx_f as usize;
    let ny = ny_f as usize;
    let total_cells = nx
        .checked_mul(ny)
        .ok_or_else(|| GeomError::InvalidParameter("grid cell count overflow".to_string()))?;
    if total_cells > MAX_GRID_CELLS {
        return Err(GeomError::InvalidParameter(format!(
            "grid cell count {total_cells} exceeds maximum {MAX_GRID_CELLS}"
        )));
    }

    let top_bvh = FlatBvh::build(top);
    let bottom_bvh = FlatBvh::build(bottom);

    let dz_samples: Vec<Option<f64>> = (0..total_cells)
        .into_par_iter()
        .map(|idx| {
            let ix = idx % nx;
            let iy = idx / nx;
            let pt = Vec2::new(
                origin.x + (ix as f64 + 0.5) * cell_size,
                origin.y + (iy as f64 + 0.5) * cell_size,
            );
            if let Some(polys) = boundaries {
                if !polys.iter().any(|b| b.contains_point_2d(pt)) {
                    return None;
                }
            }
            let (_, z_top) = top_bvh.query_point_xy(top, pt)?;
            let (_, z_bot) = bottom_bvh.query_point_xy(bottom, pt)?;
            Some(z_top - z_bot)
        })
        .collect();

    let cell_area = cell_size * cell_size;
    let mut cut_vol = NeumaierSum::default();
    let mut fill_vol = NeumaierSum::default();
    let mut covered_area = NeumaierSum::default();

    for sample in &dz_samples {
        if let Some(dz) = *sample {
            covered_area.add(cell_area);
            if dz > COPLANAR_DZ_EPS {
                cut_vol.add(dz * cell_area);
            } else if dz < -COPLANAR_DZ_EPS {
                fill_vol.add((-dz) * cell_area);
            }
        }
    }

    let cut_volume_bcm = cut_vol.total();
    let fill_volume_bcm = fill_vol.total();
    let net_volume_bcm = cut_volume_bcm - fill_volume_bcm;

    Ok(GridDiffResult {
        cut_volume_bcm,
        fill_volume_bcm,
        net_volume_bcm,
        covered_area_m2: covered_area.total(),
        nx,
        ny,
        origin,
        cell_size,
        dz_samples,
    })
}
