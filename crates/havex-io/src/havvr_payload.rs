//! Bit-exact `rc-viewer/2` binary encoders and JSON payload builder for Havvr Android Viewer.
//!
//! Matches `havvr-desktop-havlabs/src/rainbow_contour/cross_section.py` and `exporter.py`:
//! - `q16-zlib-base64`: signed `<i2` (sentinel `-32768` = NaN, `[-32767, 32767]`), zlib level 6, base64.
//! - `mask-zlib`: `u8` (0/1), zlib level 6, base64.
//! - `tin-u16-zlib-v1`: unsigned `<u2` vertices & triangles (`nv <= 65535`), zlib level 6, base64.

use crate::error::IoError;
use crate::plan_map_render::{rainbow_bin_hex_colors, render_plan_map_png};
use base64::{engine::general_purpose::STANDARD as BASE64_STD, Engine as _};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use havex_domain::{
    CustomOverlaySpec, GeoRefCalibration, OverlayDashStyle, PlanReviewSummaryReport,
};
use havex_geom::{
    sample_tin_on_grid, BoundaryFeature, BoundaryPolygon, DzBinCategory, DzBinSpec, HotspotKind,
    PlanReviewGrid, PlanReviewMode, TinMesh,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};

/// Sentinel value representing `NaN` in `q16-zlib-base64` arrays.
pub const Q16_NAN_SENTINEL: i16 = -32768;
/// Maximum finite quantized integer magnitude in `q16-zlib-base64`.
pub const Q16_MAX_INT: i32 = 32767;
/// Default quantization step in meters (1 cm).
pub const Q16_DEFAULT_SCALE_M: f64 = 0.01;

/// Quantized 16-bit signed grid array encoded with zlib + base64 (`q16-zlib-base64`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Q16ZlibArray {
    pub offset: f64,
    pub scale: f64,
    pub data: String,
}

/// Quantized 3D TIN mesh encoded with uint16 little-endian + zlib + base64 (`tin-u16-zlib-v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TinU16ZlibSurface {
    pub nv: usize,
    pub nt: usize,
    pub x0: f64,
    pub y0: f64,
    pub z0: f64,
    pub xy_scale: f64,
    pub z_scale: f64,
    pub v: String,
    pub t: String,
}

/// Additional surface exported for display in the Havvr Viewer cross-section (`extra_surfaces[]`).
pub struct ExtraSectionSurfaceInput<'a> {
    pub name: String,
    pub color_hex: String,
    pub dash: OverlayDashStyle,
    pub tin: &'a TinMesh,
}

/// Input parameters for constructing a `rc-viewer/2` JSON payload.
pub struct ViewerPayloadInput<'a> {
    pub report: &'a PlanReviewSummaryReport,
    pub grid: &'a PlanReviewGrid,
    pub bins: &'a [DzBinSpec],
    pub show_topo_contours: bool,
    pub contour_minor_interval_m: f64,
    pub contour_major_interval_m: f64,
    pub show_design_boundary: bool,
    pub show_design_lines: bool,
    pub show_blocks: bool,
    pub design_boundary_rings: &'a [Vec<[f64; 2]>],
    pub design_lines: &'a [(Vec<[f64; 2]>, String)],
    pub eval_boundary: Option<&'a BoundaryPolygon>,
    pub master_blocks: &'a [BoundaryFeature],
    pub custom_overlays: &'a [CustomOverlaySpec],
    pub section_tins: Option<(&'a TinMesh, &'a TinMesh, &'a TinMesh)>,
    pub extra_section_surfaces: &'a [ExtraSectionSurfaceInput<'a>],
    pub geo_ref: Option<&'a GeoRefCalibration>,
    pub plan_png_max_px: u32,
}

fn zlib_compress_level6(raw: &[u8]) -> Result<Vec<u8>, IoError> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(6));
    encoder.write_all(raw)?;
    encoder.finish().map_err(IoError::Io)
}

fn zlib_decompress(compressed: &[u8]) -> Result<Vec<u8>, IoError> {
    let mut decoder = ZlibDecoder::new(compressed);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

#[inline]
fn round_n(v: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    let r = (v * factor).round() / factor;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

#[inline]
fn clean_opt_float(v: Option<f64>, digits: i32) -> Value {
    match v {
        Some(x) if x.is_finite() => json!(round_n(x, digits)),
        _ => Value::Null,
    }
}

/// Encode a row-major `f64` grid to `q16-zlib-base64` (1 cm default precision, `-32768` = NaN).
pub fn encode_q16_zlib(values: &[f64], default_scale: f64) -> Result<Q16ZlibArray, IoError> {
    if !default_scale.is_finite() || default_scale <= 0.0 {
        return Err(IoError::InvalidConfig(format!(
            "q16 default_scale must be finite and > 0, got {default_scale}"
        )));
    }

    let mut vmin = f64::INFINITY;
    let mut vmax = f64::NEG_INFINITY;
    let mut any_finite = false;
    for &v in values {
        if v.is_finite() {
            any_finite = true;
            if v < vmin {
                vmin = v;
            }
            if v > vmax {
                vmax = v;
            }
        }
    }

    let mut raw = Vec::with_capacity(values.len() * 2);
    if !any_finite {
        let sentinel = Q16_NAN_SENTINEL.to_le_bytes();
        for _ in 0..values.len() {
            raw.extend_from_slice(&sentinel);
        }
        let comp = zlib_compress_level6(&raw)?;
        return Ok(Q16ZlibArray {
            offset: 0.0,
            scale: default_scale,
            data: BASE64_STD.encode(comp),
        });
    }

    let span = vmax - vmin;
    let offset = round_n(0.5 * (vmin + vmax), 4);
    let usable_range = f64::from(2 * Q16_MAX_INT - 34);
    let scale = if span <= usable_range * default_scale {
        default_scale
    } else {
        ((span / usable_range) * 1000.0).ceil() / 1000.0
    };

    let sentinel = Q16_NAN_SENTINEL.to_le_bytes();
    for &v in values {
        if !v.is_finite() {
            raw.extend_from_slice(&sentinel);
        } else {
            let scaled = ((v - offset) / scale).round();
            let clamped = scaled.clamp(f64::from(-Q16_MAX_INT), f64::from(Q16_MAX_INT)) as i16;
            raw.extend_from_slice(&clamped.to_le_bytes());
        }
    }

    let comp = zlib_compress_level6(&raw)?;
    Ok(Q16ZlibArray {
        offset,
        scale,
        data: BASE64_STD.encode(comp),
    })
}

/// Decode a `q16-zlib-base64` array back into `Vec<f64>` with `NaN` preserved.
pub fn decode_q16_zlib(encoded: &Q16ZlibArray, expected_len: usize) -> Result<Vec<f64>, IoError> {
    let comp = BASE64_STD
        .decode(&encoded.data)
        .map_err(|e| IoError::InvalidConfig(format!("invalid q16 base64: {e}")))?;
    let raw = zlib_decompress(&comp)?;
    let expected_bytes = expected_len
        .checked_mul(2)
        .ok_or_else(|| IoError::InvalidConfig("q16 expected_len overflow".to_string()))?;
    if raw.len() != expected_bytes {
        return Err(IoError::InvalidConfig(format!(
            "q16 decompressed byte length mismatch: expected {expected_bytes}, got {}",
            raw.len()
        )));
    }
    let mut out = Vec::with_capacity(expected_len);
    for &chunk in raw.as_chunks::<2>().0 {
        let q = i16::from_le_bytes(chunk);
        if q == Q16_NAN_SENTINEL {
            out.push(f64::NAN);
        } else {
            out.push(encoded.offset + f64::from(q) * encoded.scale);
        }
    }
    Ok(out)
}

/// Encode a `u8` (0/1) mask using zlib level 6 + base64.
pub fn encode_mask_zlib(mask: &[u8]) -> Result<String, IoError> {
    let normalized: Vec<u8> = mask.iter().map(|&b| u8::from(b != 0)).collect();
    let comp = zlib_compress_level6(&normalized)?;
    Ok(BASE64_STD.encode(comp))
}

/// Decode a zlib + base64 `u8` mask.
pub fn decode_mask_zlib(encoded: &str, expected_len: usize) -> Result<Vec<u8>, IoError> {
    let comp = BASE64_STD
        .decode(encoded)
        .map_err(|e| IoError::InvalidConfig(format!("invalid mask base64: {e}")))?;
    let raw = zlib_decompress(&comp)?;
    if raw.len() != expected_len {
        return Err(IoError::InvalidConfig(format!(
            "mask decompressed byte length mismatch: expected {expected_len}, got {}",
            raw.len()
        )));
    }
    Ok(raw)
}

/// Encode a 3D `TinMesh` to `tin-u16-zlib-v1` (clipping triangles to `clip_extent` if provided).
///
/// Returns `Ok(None)` if the clipped mesh has `< 3` vertices, `< 1` triangle, or `> 65535` vertices.
pub fn encode_tin_u16_zlib(
    mesh: &TinMesh,
    clip_extent: Option<[f64; 4]>,
) -> Result<Option<TinU16ZlibSurface>, IoError> {
    if mesh.vertices.len() < 3 || mesh.triangles.is_empty() {
        return Ok(None);
    }

    let mut kept_tris: Vec<[u32; 3]> = Vec::new();
    for &[i0, i1, i2] in &mesh.triangles {
        let (Some(v0), Some(v1), Some(v2)) = (
            mesh.vertices.get(i0 as usize),
            mesh.vertices.get(i1 as usize),
            mesh.vertices.get(i2 as usize),
        ) else {
            continue;
        };
        if let Some([xmin, ymin, xmax, ymax]) = clip_extent {
            let tri_xmin = v0[0].min(v1[0]).min(v2[0]);
            let tri_xmax = v0[0].max(v1[0]).max(v2[0]);
            let tri_ymin = v0[1].min(v1[1]).min(v2[1]);
            let tri_ymax = v0[1].max(v1[1]).max(v2[1]);
            if tri_xmax < xmin || tri_xmin > xmax || tri_ymax < ymin || tri_ymin > ymax {
                continue;
            }
        }
        kept_tris.push([i0, i1, i2]);
    }

    if kept_tris.is_empty() {
        return Ok(None);
    }

    // Compact used vertices in deterministic sorted index order (matching `np.unique`).
    let mut index_map: BTreeMap<u32, u16> = BTreeMap::new();
    for &[i0, i1, i2] in &kept_tris {
        index_map.entry(i0).or_insert(0);
        index_map.entry(i1).or_insert(0);
        index_map.entry(i2).or_insert(0);
    }
    let nv = index_map.len();
    if !(3..=65_535).contains(&nv) {
        return Ok(None);
    }

    let mut compact_verts: Vec<[f64; 3]> = Vec::with_capacity(nv);
    for (new_idx, (&old_idx, slot)) in index_map.iter_mut().enumerate() {
        *slot = new_idx as u16;
        if let Some(&v) = mesh.vertices.get(old_idx as usize) {
            compact_verts.push(v);
        }
    }
    if compact_verts.len() != nv {
        return Ok(None);
    }

    let mut x0 = f64::INFINITY;
    let mut y0 = f64::INFINITY;
    let mut z0 = f64::INFINITY;
    let mut xmax = f64::NEG_INFINITY;
    let mut ymax = f64::NEG_INFINITY;
    let mut zmax = f64::NEG_INFINITY;
    for &[x, y, z] in &compact_verts {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Ok(None);
        }
        x0 = x0.min(x);
        y0 = y0.min(y);
        z0 = z0.min(z);
        xmax = xmax.max(x);
        ymax = ymax.max(y);
        zmax = zmax.max(z);
    }

    let span_xy = (xmax - x0).max(ymax - y0).max(1.0);
    let span_z = (zmax - z0).max(0.01);
    let xy_scale = (((span_xy / 65_000.0) * 1000.0).ceil() / 1000.0).max(0.05);
    let z_scale = (((span_z / 65_000.0) * 1000.0).ceil() / 1000.0).max(0.01);

    let mut v_raw = Vec::with_capacity(nv * 6);
    for &[x, y, z] in &compact_verts {
        let qx = ((x - x0) / xy_scale).round().clamp(0.0, 65_535.0) as u16;
        let qy = ((y - y0) / xy_scale).round().clamp(0.0, 65_535.0) as u16;
        let qz = ((z - z0) / z_scale).round().clamp(0.0, 65_535.0) as u16;
        v_raw.extend_from_slice(&qx.to_le_bytes());
        v_raw.extend_from_slice(&qy.to_le_bytes());
        v_raw.extend_from_slice(&qz.to_le_bytes());
    }

    let nt = kept_tris.len();
    let mut t_raw = Vec::with_capacity(nt * 6);
    for &[i0, i1, i2] in &kept_tris {
        let (Some(&a), Some(&b), Some(&c)) =
            (index_map.get(&i0), index_map.get(&i1), index_map.get(&i2))
        else {
            return Err(IoError::InvalidConfig(
                "internal vertex remap error during tin-u16-zlib-v1 encode".to_string(),
            ));
        };
        t_raw.extend_from_slice(&a.to_le_bytes());
        t_raw.extend_from_slice(&b.to_le_bytes());
        t_raw.extend_from_slice(&c.to_le_bytes());
    }

    let v_comp = zlib_compress_level6(&v_raw)?;
    let t_comp = zlib_compress_level6(&t_raw)?;

    Ok(Some(TinU16ZlibSurface {
        nv,
        nt,
        x0: round_n(x0, 4),
        y0: round_n(y0, 4),
        z0: round_n(z0, 4),
        xy_scale,
        z_scale,
        v: BASE64_STD.encode(v_comp),
        t: BASE64_STD.encode(t_comp),
    }))
}

/// Decoded TIN mesh vertex and triangle index vectors from `tin-u16-zlib-v1`.
pub type DecodedTinMesh = (Vec<[f64; 3]>, Vec<[u32; 3]>);

/// Decode a `tin-u16-zlib-v1` surface back into `(vertices, triangles)`.
pub fn decode_tin_u16_zlib(encoded: &TinU16ZlibSurface) -> Result<DecodedTinMesh, IoError> {
    let v_comp = BASE64_STD
        .decode(&encoded.v)
        .map_err(|e| IoError::InvalidConfig(format!("invalid tin vertex base64: {e}")))?;
    let t_comp = BASE64_STD
        .decode(&encoded.t)
        .map_err(|e| IoError::InvalidConfig(format!("invalid tin triangle base64: {e}")))?;
    let v_raw = zlib_decompress(&v_comp)?;
    let t_raw = zlib_decompress(&t_comp)?;

    let expected_v = encoded
        .nv
        .checked_mul(6)
        .ok_or_else(|| IoError::InvalidConfig("tin vertex byte length overflow".to_string()))?;
    let expected_t = encoded
        .nt
        .checked_mul(6)
        .ok_or_else(|| IoError::InvalidConfig("tin triangle byte length overflow".to_string()))?;
    if v_raw.len() != expected_v {
        return Err(IoError::InvalidConfig(format!(
            "tin vertex bytes mismatch: expected {expected_v}, got {}",
            v_raw.len()
        )));
    }
    if t_raw.len() != expected_t {
        return Err(IoError::InvalidConfig(format!(
            "tin triangle bytes mismatch: expected {expected_t}, got {}",
            t_raw.len()
        )));
    }

    let mut verts = Vec::with_capacity(encoded.nv);
    for &ch in v_raw.as_chunks::<6>().0 {
        let qx = u16::from_le_bytes([ch[0], ch[1]]);
        let qy = u16::from_le_bytes([ch[2], ch[3]]);
        let qz = u16::from_le_bytes([ch[4], ch[5]]);
        verts.push([
            encoded.x0 + f64::from(qx) * encoded.xy_scale,
            encoded.y0 + f64::from(qy) * encoded.xy_scale,
            encoded.z0 + f64::from(qz) * encoded.z_scale,
        ]);
    }

    let mut tris = Vec::with_capacity(encoded.nt);
    for &ch in t_raw.as_chunks::<6>().0 {
        let a = u16::from_le_bytes([ch[0], ch[1]]);
        let b = u16::from_le_bytes([ch[2], ch[3]]);
        let c = u16::from_le_bytes([ch[4], ch[5]]);
        tris.push([u32::from(a), u32::from(b), u32::from(c)]);
    }

    Ok((verts, tris))
}

/// Slugify a period label into a safe ASCII filename/viewer identifier.
pub fn slugify_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_underscore = true;
    for ch in text.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "rainbow_review".to_string()
    } else {
        trimmed.to_string()
    }
}

fn simplify_dp_2d(pts: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    if pts.len() <= 2 || tol <= 0.0 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let tol_sq = tol * tol;

    let mut stack: Vec<(usize, usize)> = vec![(0, pts.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let a = pts[start];
        let b = pts[end];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len_sq = dx * dx + dy * dy;

        let mut max_d_sq = -1.0_f64;
        let mut max_idx = start;
        for (i, p) in pts.iter().enumerate().take(end).skip(start + 1) {
            let d_sq = if len_sq <= 1e-18 {
                (p[0] - a[0]).powi(2) + (p[1] - a[1]).powi(2)
            } else {
                let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
                let proj_x = a[0] + t * dx;
                let proj_y = a[1] + t * dy;
                (p[0] - proj_x).powi(2) + (p[1] - proj_y).powi(2)
            };
            if d_sq > max_d_sq {
                max_d_sq = d_sq;
                max_idx = i;
            }
        }
        if max_d_sq > tol_sq && max_idx > start && max_idx < end {
            keep[max_idx] = true;
            stack.push((start, max_idx));
            stack.push((max_idx, end));
        }
    }

    pts.iter()
        .enumerate()
        .filter_map(|(i, &p)| if keep[i] { Some(p) } else { None })
        .collect()
}

fn round_path_2d(pts: &[[f64; 2]], ds: f64, digits: i32) -> Vec<[f64; 2]> {
    let simplified = simplify_dp_2d(pts, ds * 0.5);
    simplified
        .into_iter()
        .map(|[x, y]| [round_n(x, digits), round_n(y, digits)])
        .collect()
}

fn dz_bin_category_str(cat: DzBinCategory) -> &'static str {
    match cat {
        DzBinCategory::Overdig => "overdig",
        DzBinCategory::OnDesign => "on_design",
        DzBinCategory::Underdig => "underdig",
        DzBinCategory::Overfill => "overfill",
        DzBinCategory::Underfill => "underfill",
    }
}

fn hotspot_kind_str(kind: HotspotKind) -> &'static str {
    match kind {
        HotspotKind::Overdig => "overdig",
        HotspotKind::Underdig => "underdig",
        HotspotKind::Overfill => "overfill",
        HotspotKind::Underfill => "underfill",
    }
}

/// Build the unified `rc-viewer/2` JSON payload for Havvr Android Viewer.
pub fn build_viewer_payload(input: &ViewerPayloadInput<'_>) -> Result<Value, IoError> {
    let grid = input.grid;
    if grid.nx == 0 || grid.ny == 0 || grid.xi.is_empty() || grid.yi.is_empty() {
        return Err(IoError::InvalidConfig(
            "cannot build viewer payload from empty grid".to_string(),
        ));
    }

    let x0 = grid.xi[0];
    let y0 = grid.yi[0];
    let ds = grid.ds;
    let extent = [
        x0 - ds * 0.5,
        y0 - ds * 0.5,
        x0 + ((grid.nx - 1) as f64) * ds + ds * 0.5,
        y0 + ((grid.ny - 1) as f64) * ds + ds * 0.5,
    ];

    let (png_bytes, width_px, height_px) = render_plan_map_png(
        grid,
        input.bins,
        input.report.tolerance_m,
        extent,
        input.show_topo_contours,
        input.contour_minor_interval_m,
        input.contour_major_interval_m,
        input.plan_png_max_px,
    )?;

    let (mode_str, mode_label, over_lbl, under_lbl) = match input.report.mode {
        PlanReviewMode::Cut => ("cut", "Review Penggalian", "Overdig", "Underdig"),
        PlanReviewMode::Fill => ("fill", "Review Penimbunan", "Overfill", "Underfill"),
    };

    let hex_colors = rainbow_bin_hex_colors(input.bins, input.report.tolerance_m);
    let bins_json: Vec<Value> = input
        .bins
        .iter()
        .zip(hex_colors.iter())
        .map(|(b, hex)| {
            json!({
                "label": b.label,
                "dz_low_m": clean_opt_float(b.low, 3),
                "dz_high_m": clean_opt_float(b.high, 3),
                "category": dz_bin_category_str(b.category),
                "color_hex": hex,
            })
        })
        .collect();

    let hotspots_json: Vec<Value> = input
        .report
        .hotspots
        .iter()
        .map(|h| {
            json!({
                "kind": hotspot_kind_str(h.kind),
                "easting_m": round_n(h.x, 2),
                "northing_m": round_n(h.y, 2),
                "dz_m": round_n(h.dz_m, 3),
                "in_design": h.in_design,
                "block_name": h.block_name,
            })
        })
        .collect();

    // Overlays.
    let design_boundary_json: Vec<Vec<[f64; 2]>> = if input.show_design_boundary {
        input
            .design_boundary_rings
            .iter()
            .map(|r| round_path_2d(r, ds, 2))
            .filter(|r| r.len() >= 2)
            .collect()
    } else {
        Vec::new()
    };

    let design_lines_json: Vec<Value> = if input.show_design_lines {
        input
            .design_lines
            .iter()
            .filter(|(pts, _)| pts.len() >= 2)
            .map(|(pts, color)| {
                let rounded = round_path_2d(pts, ds, 3);
                json!({
                    "pts": rounded,
                    "color": color,
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    let eval_area_json: Vec<Vec<[f64; 2]>> = match input.eval_boundary {
        Some(bnd) => {
            let mut rings = Vec::new();
            let outer: Vec<[f64; 2]> = bnd.exterior.iter().map(|v| [v.x, v.y]).collect();
            if outer.len() >= 3 {
                rings.push(round_path_2d(&outer, ds, 2));
            }
            for hole in &bnd.holes {
                let hr: Vec<[f64; 2]> = hole.iter().map(|v| [v.x, v.y]).collect();
                if hr.len() >= 3 {
                    rings.push(round_path_2d(&hr, ds, 2));
                }
            }
            rings
        }
        None => Vec::new(),
    };

    let blocks_json: Vec<Value> = if input.show_blocks {
        input
            .master_blocks
            .iter()
            .filter_map(|blk| {
                let outer: Vec<[f64; 2]> =
                    blk.polygon.exterior.iter().map(|v| [v.x, v.y]).collect();
                if outer.len() < 3 {
                    return None;
                }
                let mut rings = vec![round_path_2d(&outer, ds, 2)];
                for hole in &blk.polygon.holes {
                    let hr: Vec<[f64; 2]> = hole.iter().map(|v| [v.x, v.y]).collect();
                    if hr.len() >= 3 {
                        rings.push(round_path_2d(&hr, ds, 2));
                    }
                }
                Some(json!({
                    "name": blk.label,
                    "rings": rings,
                }))
            })
            .collect()
    } else {
        Vec::new()
    };

    let custom_json: Vec<Value> = input
        .custom_overlays
        .iter()
        .map(|ov| {
            let paths: Vec<Vec<[f64; 2]>> = ov
                .paths
                .iter()
                .map(|p| round_path_2d(p, ds, 2))
                .filter(|p| p.len() >= 2)
                .collect();
            json!({
                "name": ov.name,
                "color": ov.color_hex,
                "dash": ov.dash.as_str(),
                "paths": paths,
            })
        })
        .collect();

    // Default section line (horizontal across center of eval_boundary or extent).
    let (dl_minx, dl_miny, dl_maxx, dl_maxy) = match input.eval_boundary.and_then(|b| b.aabb()) {
        Some(bb) => (bb.min.x, bb.min.y, bb.max.x, bb.max.y),
        None => (extent[0], extent[1], extent[2], extent[3]),
    };
    let dl_w = dl_maxx - dl_minx;
    let dl_y = 0.5 * (dl_miny + dl_maxy);

    let step_m = (ds * 0.5).clamp(0.2, 2.0);
    let min_length_m = ds.max(1.0);

    let mut payload = json!({
        "schema": "rc-viewer/2",
        "mode": mode_str,
        "labels": {
            "title": input.report.period_label,
            "slug": slugify_label(&input.report.period_label),
            "mode_label": mode_label,
            "over": over_lbl,
            "under": under_lbl,
        },
        "tolerance_m": input.report.tolerance_m,
        "grid": {
            "nx": grid.nx,
            "ny": grid.ny,
            "x0": x0,
            "y0": y0,
            "ds": ds,
            "source_grid_spacing": ds,
            "downsample_factor": 1,
            "extent": extent,
        },
        "arrays": {
            "encoding": "q16-zlib-base64",
            "dz": encode_q16_zlib(&grid.dz, Q16_DEFAULT_SCALE_M)?,
            "z_topo_prev": encode_q16_zlib(&grid.z_topo_prev, Q16_DEFAULT_SCALE_M)?,
            "z_design": encode_q16_zlib(&grid.z_design, Q16_DEFAULT_SCALE_M)?,
            "z_target": encode_q16_zlib(&grid.z_target, Q16_DEFAULT_SCALE_M)?,
            "z_actual": encode_q16_zlib(&grid.z_actual, Q16_DEFAULT_SCALE_M)?,
            "design_mask": encode_mask_zlib(&grid.design_mask)?,
        },
        "raster": {
            "png_base64": BASE64_STD.encode(&png_bytes),
            "width_px": width_px,
            "height_px": height_px,
        },
        "overlays": {
            "design_boundary": design_boundary_json,
            "design_lines": design_lines_json,
            "eval_area": eval_area_json,
            "blocks": blocks_json,
            "custom": custom_json,
        },
        "default_line": {
            "a": [round_n(dl_minx + 0.05 * dl_w, 2), round_n(dl_y, 2)],
            "b": [round_n(dl_maxx - 0.05 * dl_w, 2), round_n(dl_y, 2)],
        },
        "section": {
            "step_m": step_m,
            "min_length_m": min_length_m,
            "ve_default": 1,
            "ve_options": [1, 2, 3, 4, 5],
        },
        "style": {
            "profile": {
                "topo_prev": "#64748B",
                "design": "#1D4ED8",
                "actual": "#0F172A",
            },
            "shade_over": "rgba(215,25,28,0.28)",
            "shade_under": "rgba(69,117,180,0.28)",
            "theme": {
                "bg": "#FAF9F6",
                "panel": "#F4F3EF",
                "line": "#EAE8E2",
                "primary": "#232B35",
                "text": "#1A1D21",
            },
        },
        "bins": bins_json,
        "hotspots": hotspots_json,
    });

    // Optional `tin` block (`tin-u16-zlib-v1`).
    if let Some((tin_prev, tin_design, tin_actual)) = input.section_tins {
        let mut surfaces = serde_json::Map::new();
        if let Some(enc) = encode_tin_u16_zlib(tin_prev, Some(extent))? {
            surfaces.insert("z_topo_prev".to_string(), json!(enc));
        }
        if let Some(enc) = encode_tin_u16_zlib(tin_design, Some(extent))? {
            surfaces.insert("z_design".to_string(), json!(enc));
        }
        if let Some(enc) = encode_tin_u16_zlib(tin_actual, Some(extent))? {
            surfaces.insert("z_actual".to_string(), json!(enc));
        }
        if !surfaces.is_empty() {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "tin".to_string(),
                    json!({
                        "encoding": "tin-u16-zlib-v1",
                        "surfaces": surfaces,
                    }),
                );
            }
        }
    }

    // Optional `extra_surfaces` array for additional cross-section surfaces (omitted when empty).
    if !input.extra_section_surfaces.is_empty() {
        let include_tin = input.section_tins.is_some();
        let mut extras_json: Vec<Value> = Vec::with_capacity(input.extra_section_surfaces.len());
        for (idx, extra) in input.extra_section_surfaces.iter().enumerate() {
            let z_vals = sample_tin_on_grid(extra.tin, &grid.xi, &grid.yi);
            let z_grid = encode_q16_zlib(&z_vals, Q16_DEFAULT_SCALE_M)?;
            let mut entry = serde_json::Map::new();
            entry.insert("id".to_string(), json!(format!("extra_{idx}")));
            entry.insert("name".to_string(), json!(extra.name));
            entry.insert("color".to_string(), json!(extra.color_hex));
            entry.insert("dash".to_string(), json!(extra.dash.as_str()));
            entry.insert("z_grid".to_string(), json!(z_grid));
            if include_tin {
                if let Some(enc) = encode_tin_u16_zlib(extra.tin, Some(extent))? {
                    entry.insert("tin".to_string(), json!(enc));
                }
            }
            extras_json.push(Value::Object(entry));
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("extra_surfaces".to_string(), Value::Array(extras_json));
        }
    }

    // Optional `geo_ref` block (omitted when None).
    if let Some(geo) = input.geo_ref {
        let epsg = geo
            .crs_epsg()
            .map_err(|e| IoError::InvalidConfig(format!("invalid geo_ref: {e}")))?;
        let hemi = geo
            .normalized_hemisphere()
            .map_err(|e| IoError::InvalidConfig(format!("invalid geo_ref hemisphere: {e}")))?;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "geo_ref".to_string(),
                json!({
                    "crs_epsg": epsg,
                    "utm_zone": geo.utm_zone,
                    "hemisphere": hemi.to_string(),
                    "transform": "translation",
                    "dx_m": round_n(geo.dx_m, 4),
                    "dy_m": round_n(geo.dy_m, 4),
                    "calibration_method": geo.calibration_method.trim(),
                    "max_residual_m": round_n(geo.max_residual_m, 4),
                    "control_points_count": geo.control_points_count,
                }),
            );
        }
    }

    Ok(payload)
}
