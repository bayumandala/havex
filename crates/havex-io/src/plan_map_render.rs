//! Pure-Rust 2D cartographic renderer for Plan Review (`raster.png_base64` and `rainbow_contour_map.png`).
//!
//! Renders discrete rainbow ΔZ fills, Marching Squares isolines, optional Topo Akhir
//! elevation contours, vector overlays, UTM coordinate grid, scale bar, North arrow,
//! discrete legend, and KPI summary card using `tiny-skia` + `ab_glyph` + `png`.

use crate::error::IoError;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use havex_domain::{
    CustomOverlaySpec, OverlayDashStyle, PlanReviewSummaryReport, PlanReviewZoneMetrics,
};
use havex_geom::{
    BoundaryFeature, BoundaryPolygon, DzBinSpec, HotspotKind, PlanReviewGrid, PlanReviewMode,
};
use png::{BitDepth, ColorType, Encoder as PngEncoder};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, StrokeDash,
    Transform,
};

const FONT_REGULAR_BYTES: &[u8] = include_bytes!("../../havex-app/assets/fonts/Inter-Regular.ttf");
const FONT_MEDIUM_BYTES: &[u8] = include_bytes!("../../havex-app/assets/fonts/Inter-Medium.ttf");
const FONT_MONO_BYTES: &[u8] =
    include_bytes!("../../havex-app/assets/fonts/JetBrainsMono-Regular.ttf");

/// Default maximum pixel dimension for borderless Android viewer plan PNG.
pub const VIEWER_PLAN_PNG_MAX_PX: u32 = 1600;

/// Presentation map canvas dimensions (landscape).
pub const PRESENTATION_MAP_WIDTH_PX: u32 = 2400;
pub const PRESENTATION_MAP_HEIGHT_PX: u32 = 1650;

const OVERDIG_STOPS: [[f64; 3]; 5] = [
    [
        0x7F as f64 / 255.0,
        0x00 as f64 / 255.0,
        0x00 as f64 / 255.0,
    ], // #7F0000
    [
        0xD7 as f64 / 255.0,
        0x19 as f64 / 255.0,
        0x1C as f64 / 255.0,
    ], // #D7191C
    [
        0xF4 as f64 / 255.0,
        0x6D as f64 / 255.0,
        0x43 as f64 / 255.0,
    ], // #F46D43
    [
        0xFD as f64 / 255.0,
        0xAE as f64 / 255.0,
        0x61 as f64 / 255.0,
    ], // #FDAE61
    [
        0xFE as f64 / 255.0,
        0xE0 as f64 / 255.0,
        0x8B as f64 / 255.0,
    ], // #FEE08B
];

const ON_DESIGN_RGB: [u8; 3] = [102, 189, 99]; // #66BD63

const UNDERDIG_STOPS: [[f64; 3]; 5] = [
    [
        0xAB as f64 / 255.0,
        0xD9 as f64 / 255.0,
        0xE9 as f64 / 255.0,
    ], // #ABD9E9
    [
        0x74 as f64 / 255.0,
        0xAD as f64 / 255.0,
        0xD1 as f64 / 255.0,
    ], // #74ADD1
    [
        0x45 as f64 / 255.0,
        0x75 as f64 / 255.0,
        0xB4 as f64 / 255.0,
    ], // #4575B4
    [
        0x2B as f64 / 255.0,
        0x5C as f64 / 255.0,
        0x8F as f64 / 255.0,
    ], // #2B5C8F
    [
        0x08 as f64 / 255.0,
        0x30 as f64 / 255.0,
        0x6B as f64 / 255.0,
    ], // #08306B
];

/// Options controlling map overlays and contour rendering.
#[derive(Debug, Clone)]
pub struct PlanMapRenderOptions<'a> {
    pub show_topo_contours: bool,
    pub contour_minor_interval_m: f64,
    pub contour_major_interval_m: f64,
    pub show_design_boundary: bool,
    pub show_design_lines: bool,
    pub show_blocks: bool,
    pub show_block_labels: bool,
    pub show_kpi_box: bool,
    pub design_boundary_rings: &'a [Vec<[f64; 2]>],
    pub design_lines: &'a [(Vec<[f64; 2]>, String)],
    pub eval_boundary: Option<&'a BoundaryPolygon>,
    pub master_blocks: &'a [BoundaryFeature],
    pub custom_overlays: &'a [CustomOverlaySpec],
}

impl Default for PlanMapRenderOptions<'_> {
    fn default() -> Self {
        Self {
            show_topo_contours: true,
            contour_minor_interval_m: 1.0,
            contour_major_interval_m: 5.0,
            show_design_boundary: true,
            show_design_lines: true,
            show_blocks: true,
            show_block_labels: true,
            show_kpi_box: true,
            design_boundary_rings: &[],
            design_lines: &[],
            eval_boundary: None,
            master_blocks: &[],
            custom_overlays: &[],
        }
    }
}

// ============================================================================
// Indonesian Locale Number Formatting (Matching `formatting.py`)
// ============================================================================

/// Format a number as an integer with dot thousands separator (Indonesian locale).
pub fn fmt_id_int(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let rounded = value.round() as i64;
    let neg = rounded < 0;
    let digits = rounded.unsigned_abs().to_string();
    let grouped = group_thousands_dot(&digits);
    if neg {
        format!("-{grouped}")
    } else {
        grouped
    }
}

/// Format a number with dot thousands separator and comma decimal separator.
pub fn fmt_id_dec(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    if decimals == 0 {
        return fmt_id_int(value);
    }
    let formatted = format!("{:.*}", decimals, value);
    let (neg, body) = match formatted.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, formatted.as_str()),
    };
    let (int_part, frac_part) = match body.split_once('.') {
        Some((i, f)) => (i, f),
        None => (body, ""),
    };
    let grouped = group_thousands_dot(int_part);
    let sign = if neg && grouped != "0" || (neg && frac_part.chars().any(|c| c != '0')) {
        "-"
    } else {
        ""
    };
    format!("{sign}{grouped},{frac_part}")
}

/// Format OB volume in BCM as integer with dot thousands separator.
pub fn fmt_bcm(volume_bcm: f64) -> String {
    fmt_id_int(volume_bcm)
}

/// Convert area from m^2 to hectares and format with 2 decimal places (comma decimal).
pub fn fmt_ha(area_m2: f64) -> String {
    fmt_id_dec(area_m2 / 10_000.0, 2)
}

/// Format percentage with 1 decimal place and comma decimal separator.
pub fn fmt_pct(pct: f64) -> String {
    format!("{}%", fmt_id_dec(pct, 1))
}

fn group_thousands_dot(digits: &str) -> String {
    let bytes = digits.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(len + len / 3);
    let first = len % 3;
    if first > 0 {
        out.push_str(&digits[..first]);
    }
    let mut idx = first;
    while idx < len {
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(&digits[idx..idx + 3]);
        idx += 3;
    }
    out
}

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

// ============================================================================
// Discrete Rainbow Colormap (Matching `get_rainbow_colormap`)
// ============================================================================

fn sample_ramp(stops: &[[f64; 3]; 5], t: f64) -> [u8; 3] {
    let tc = t.clamp(0.0, 1.0);
    let max_idx = stops.len() - 1;
    let scaled = tc * (max_idx as f64);
    let idx = (scaled.floor() as usize).min(max_idx - 1);
    let frac = scaled - (idx as f64);
    let a = stops[idx];
    let b = stops[idx + 1];
    let r = ((a[0] + (b[0] - a[0]) * frac) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8;
    let g = ((a[1] + (b[1] - a[1]) * frac) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8;
    let bl = ((a[2] + (b[2] - a[2]) * frac) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8;
    [r, g, bl]
}

/// Compute discrete `[R, G, B]` colors for each ΔZ bin, matching `get_rainbow_colormap()` in `map_renderer.py`.
pub fn rainbow_bin_colors(bins: &[DzBinSpec], tolerance: f64) -> Vec<[u8; 3]> {
    let tol = tolerance.abs();
    let neg_count = bins
        .iter()
        .filter(|b| b.high.unwrap_or(f64::INFINITY) <= -tol + 1e-9)
        .count();
    let mid_count = bins
        .iter()
        .filter(|b| {
            b.low.unwrap_or(f64::NEG_INFINITY) <= 0.0 && 0.0 <= b.high.unwrap_or(f64::INFINITY)
        })
        .count();
    let pos_count = bins
        .iter()
        .filter(|b| b.low.unwrap_or(f64::NEG_INFINITY) >= tol - 1e-9)
        .count();

    let mut colors = Vec::with_capacity(bins.len());
    if neg_count == 1 {
        colors.push(sample_ramp(&OVERDIG_STOPS, 0.25));
    } else if neg_count > 1 {
        for i in 0..neg_count {
            let t = (i as f64) / ((neg_count - 1) as f64);
            colors.push(sample_ramp(&OVERDIG_STOPS, t));
        }
    }

    colors.extend(std::iter::repeat_n(ON_DESIGN_RGB, mid_count));

    if pos_count == 1 {
        colors.push(sample_ramp(&UNDERDIG_STOPS, 0.75));
    } else if pos_count > 1 {
        for i in 0..pos_count {
            let t = (i as f64) / ((pos_count - 1) as f64);
            colors.push(sample_ramp(&UNDERDIG_STOPS, t));
        }
    }

    // Fallback safety if a custom non-standard bin list doesn't match counts 1:1.
    while colors.len() < bins.len() {
        colors.push(ON_DESIGN_RGB);
    }
    colors.truncate(bins.len());
    colors
}

/// Return uppercase `#RRGGBB` hex colors per bin matching `get_rainbow_bin_hex_colors()`.
pub fn rainbow_bin_hex_colors(bins: &[DzBinSpec], tolerance: f64) -> Vec<String> {
    rainbow_bin_colors(bins, tolerance)
        .into_iter()
        .map(|[r, g, b]| format!("#{r:02X}{g:02X}{b:02X}"))
        .collect()
}

/// Compute a coordinate grid interval (multiple of 100 m) dividing Northing into at most `max_blocks`.
pub fn compute_grid_step(y_span: f64, max_blocks: usize) -> f64 {
    let span = y_span.max(1.0);
    let blocks = max_blocks.max(1) as f64;
    let raw = span / blocks;
    ((raw / 100.0).ceil() * 100.0).max(100.0)
}

fn classify_dz_bin(dz: f64, inner_edges: &[f64]) -> usize {
    for (idx, &edge) in inner_edges.iter().enumerate() {
        if dz < edge {
            return idx;
        }
    }
    inner_edges.len()
}

fn parse_hex_color(hex: &str, alpha: u8) -> Color {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        ) {
            return Color::from_rgba8(r, g, b, alpha);
        }
    }
    Color::from_rgba8(30, 41, 59, alpha)
}

// ============================================================================
// Rasterization & Marching Squares Helpers
// ============================================================================

#[derive(Clone, Copy)]
struct WorldToPx {
    xmin: f64,
    ymax: f64,
    scale_x: f64,
    scale_y: f64,
    offset_x: f64,
    offset_y: f64,
}

impl WorldToPx {
    #[allow(clippy::too_many_arguments)]
    fn new(
        xmin: f64,
        ymin: f64,
        xmax: f64,
        ymax: f64,
        px_x: f64,
        px_y: f64,
        px_w: f64,
        px_h: f64,
    ) -> Self {
        let w = (xmax - xmin).max(1e-9);
        let h = (ymax - ymin).max(1e-9);
        Self {
            xmin,
            ymax,
            scale_x: px_w / w,
            scale_y: px_h / h,
            offset_x: px_x,
            offset_y: px_y,
        }
    }

    #[inline]
    fn map(&self, wx: f64, wy: f64) -> (f32, f32) {
        let px = self.offset_x + (wx - self.xmin) * self.scale_x;
        let py = self.offset_y + (self.ymax - wy) * self.scale_y;
        (px as f32, py as f32)
    }
}

#[allow(clippy::too_many_arguments)]
fn bilinear_or_nearest(
    values: &[f64],
    nx: usize,
    ny: usize,
    x0: f64,
    y0: f64,
    ds: f64,
    wx: f64,
    wy: f64,
) -> Option<f64> {
    if nx == 0 || ny == 0 || ds <= 0.0 {
        return None;
    }
    let fx = (wx - x0) / ds;
    let fy = (wy - y0) / ds;
    if fx < -0.5 || fy < -0.5 || fx > (nx as f64) - 0.5 || fy > (ny as f64) - 0.5 {
        return None;
    }
    if nx >= 2
        && ny >= 2
        && fx >= 0.0
        && fy >= 0.0
        && fx <= (nx - 1) as f64
        && fy <= (ny - 1) as f64
    {
        let c0 = (fx.floor() as usize).min(nx - 2);
        let r0 = (fy.floor() as usize).min(ny - 2);
        let tx = fx - (c0 as f64);
        let ty = fy - (r0 as f64);
        let v00 = values[r0 * nx + c0];
        let v10 = values[r0 * nx + c0 + 1];
        let v01 = values[(r0 + 1) * nx + c0];
        let v11 = values[(r0 + 1) * nx + c0 + 1];
        if v00.is_finite() && v10.is_finite() && v01.is_finite() && v11.is_finite() {
            let v = (1.0 - tx) * (1.0 - ty) * v00
                + tx * (1.0 - ty) * v10
                + (1.0 - tx) * ty * v01
                + tx * ty * v11;
            return Some(v);
        }
    }
    let c = (fx + 0.5).floor() as isize;
    let r = (fy + 0.5).floor() as isize;
    if c >= 0 && r >= 0 && (c as usize) < nx && (r as usize) < ny {
        let v = values[(r as usize) * nx + (c as usize)];
        if v.is_finite() {
            return Some(v);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn rasterize_dz_fill(
    pixmap: &mut Pixmap,
    grid: &PlanReviewGrid,
    colors: &[[u8; 3]],
    inner_edges: &[f64],
    xmin: f64,
    ymin: f64,
    xmax: f64,
    ymax: f64,
    rect_x: u32,
    rect_y: u32,
    rect_w: u32,
    rect_h: u32,
) {
    if grid.nx == 0 || grid.ny == 0 || colors.is_empty() || rect_w == 0 || rect_h == 0 {
        return;
    }
    let x0 = grid.xi[0];
    let y0 = grid.yi[0];
    let ds = grid.ds;
    let w_world = (xmax - xmin).max(1e-9);
    let h_world = (ymax - ymin).max(1e-9);
    let pm_w = pixmap.width() as usize;
    let pm_h = pixmap.height() as usize;
    let data = pixmap.data_mut();

    for py_off in 0..rect_h {
        let py = (rect_y + py_off) as usize;
        if py >= pm_h {
            break;
        }
        let wy = ymax - ((py_off as f64 + 0.5) / (rect_h as f64)) * h_world;
        for px_off in 0..rect_w {
            let px = (rect_x + px_off) as usize;
            if px >= pm_w {
                break;
            }
            let wx = xmin + ((px_off as f64 + 0.5) / (rect_w as f64)) * w_world;
            if let Some(dz) = bilinear_or_nearest(&grid.dz, grid.nx, grid.ny, x0, y0, ds, wx, wy) {
                let bin_idx = classify_dz_bin(dz, inner_edges).min(colors.len() - 1);
                let [r, g, b] = colors[bin_idx];
                let idx = (py * pm_w + px) * 4;
                data[idx] = r;
                data[idx + 1] = g;
                data[idx + 2] = b;
                data[idx + 3] = 255;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_marching_squares_path(
    xi: &[f64],
    yi: &[f64],
    values: &[f64],
    nx: usize,
    ny: usize,
    levels: &[f64],
    proj: WorldToPx,
    stride: usize,
) -> Option<tiny_skia::Path> {
    if nx < 2 || ny < 2 || levels.is_empty() {
        return None;
    }
    let step = stride.max(1);
    let mut pb = PathBuilder::new();
    let mut has_seg = false;

    for &level in levels {
        let mut r = 0;
        while r + step < ny {
            let r1 = r + step;
            let y0 = yi[r];
            let y1 = yi[r1];
            let mut c = 0;
            while c + step < nx {
                let c1 = c + step;
                let v00 = values[r * nx + c];
                let v10 = values[r * nx + c1];
                let v11 = values[r1 * nx + c1];
                let v01 = values[r1 * nx + c];
                if !v00.is_finite() || !v10.is_finite() || !v11.is_finite() || !v01.is_finite() {
                    c += step;
                    continue;
                }
                let mut case = 0u8;
                if v00 >= level {
                    case |= 1;
                }
                if v10 >= level {
                    case |= 2;
                }
                if v11 >= level {
                    case |= 4;
                }
                if v01 >= level {
                    case |= 8;
                }
                if case == 0 || case == 15 {
                    c += step;
                    continue;
                }

                let x0 = xi[c];
                let x1 = xi[c1];
                let interp = |va: f64, vb: f64| -> f64 {
                    let denom = vb - va;
                    if denom.abs() < 1e-15 {
                        0.5
                    } else {
                        ((level - va) / denom).clamp(0.0, 1.0)
                    }
                };

                let edge_pt = |edge: u8| -> (f64, f64) {
                    match edge {
                        0 => (x0 + interp(v00, v10) * (x1 - x0), y0),
                        1 => (x1, y0 + interp(v10, v11) * (y1 - y0)),
                        2 => (x1 + interp(v11, v01) * (x0 - x1), y1),
                        _ => (x0, y1 + interp(v01, v00) * (y0 - y1)),
                    }
                };

                let segs: [(u8, u8); 2] = match case {
                    1 | 14 => [(3, 0), (255, 255)],
                    2 | 13 => [(0, 1), (255, 255)],
                    3 | 12 => [(3, 1), (255, 255)],
                    4 | 11 => [(1, 2), (255, 255)],
                    5 => {
                        let avg = 0.25 * (v00 + v10 + v11 + v01);
                        if avg >= level {
                            [(3, 2), (0, 1)]
                        } else {
                            [(3, 0), (1, 2)]
                        }
                    }
                    6 | 9 => [(0, 2), (255, 255)],
                    7 | 8 => [(2, 3), (255, 255)],
                    10 => {
                        let avg = 0.25 * (v00 + v10 + v11 + v01);
                        if avg >= level {
                            [(0, 3), (2, 1)]
                        } else {
                            [(0, 1), (2, 3)]
                        }
                    }
                    _ => [(255, 255), (255, 255)],
                };

                for (ea, eb) in segs {
                    if ea == 255 {
                        continue;
                    }
                    let (ax, ay) = edge_pt(ea);
                    let (bx, by) = edge_pt(eb);
                    let (pax, pay) = proj.map(ax, ay);
                    let (pbx, pby) = proj.map(bx, by);
                    pb.move_to(pax, pay);
                    pb.line_to(pbx, pby);
                    has_seg = true;
                }
                c += step;
            }
            r += step;
        }
    }

    if has_seg {
        pb.finish()
    } else {
        None
    }
}

fn draw_topo_contours_on_pixmap(
    pixmap: &mut Pixmap,
    grid: &PlanReviewGrid,
    minor_step_raw: f64,
    major_step_raw: f64,
    proj: WorldToPx,
    clip_mask: Option<&tiny_skia::Mask>,
    line_scale: f32,
) {
    let stride = if grid.ds < 5.0 {
        ((5.0 / grid.ds.max(0.1)).round() as usize).max(1)
    } else {
        1
    };
    let stride = if grid.ny >= 2 * stride && grid.nx >= 2 * stride {
        stride
    } else {
        1
    };

    let mut z_masked = vec![f64::NAN; grid.z_actual.len()];
    let mut z_lo = f64::INFINITY;
    let mut z_hi = f64::NEG_INFINITY;
    for (i, (&za, &dz)) in grid.z_actual.iter().zip(grid.dz.iter()).enumerate() {
        if za.is_finite() && dz.is_finite() {
            z_masked[i] = za;
            if za < z_lo {
                z_lo = za;
            }
            if za > z_hi {
                z_hi = za;
            }
        }
    }
    if !z_lo.is_finite() || !z_hi.is_finite() || z_hi - z_lo <= 1e-6 {
        return;
    }

    let minor_step = minor_step_raw.max(0.25);
    let major_step = major_step_raw.max(minor_step);

    let mut major_levels = Vec::new();
    let mut lvl = (z_lo / major_step).floor() * major_step;
    while lvl <= z_hi + major_step * 0.5 && major_levels.len() < 500 {
        if lvl >= z_lo && lvl <= z_hi {
            major_levels.push(lvl);
        }
        lvl += major_step;
    }

    let mut minor_levels = Vec::new();
    let mut lvl = (z_lo / minor_step).floor() * minor_step;
    while lvl <= z_hi + minor_step * 0.5 && minor_levels.len() < 1000 {
        if lvl >= z_lo && lvl <= z_hi && !major_levels.iter().any(|&m| (m - lvl).abs() <= 1e-6) {
            minor_levels.push(lvl);
        }
        lvl += minor_step;
    }

    if let Some(path) = build_marching_squares_path(
        &grid.xi,
        &grid.yi,
        &z_masked,
        grid.nx,
        grid.ny,
        &minor_levels,
        proj,
        stride,
    ) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(0x6B, 0x72, 0x80, 255);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 0.5 * line_scale,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), clip_mask);
    }

    if let Some(path) = build_marching_squares_path(
        &grid.xi,
        &grid.yi,
        &z_masked,
        grid.nx,
        grid.ny,
        &major_levels,
        proj,
        stride,
    ) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(0x37, 0x41, 0x51, 255);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 1.0 * line_scale,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), clip_mask);
    }
}

fn encode_pixmap_png(pixmap: &Pixmap) -> Result<Vec<u8>, IoError> {
    let w = pixmap.width();
    let h = pixmap.height();
    let src = pixmap.data();
    let mut rgba = vec![0u8; src.len()];
    // Un-premultiply RGBA for standard PNG output.
    for (dst_px, src_px) in rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0.iter())
    {
        let a = src_px[3];
        if a == 0 {
            dst_px[0] = 0;
            dst_px[1] = 0;
            dst_px[2] = 0;
            dst_px[3] = 0;
        } else if a == 255 {
            dst_px.copy_from_slice(src_px);
        } else {
            let af = f32::from(a);
            dst_px[0] = ((f32::from(src_px[0]) * 255.0 / af)
                .round()
                .clamp(0.0, 255.0)) as u8;
            dst_px[1] = ((f32::from(src_px[1]) * 255.0 / af)
                .round()
                .clamp(0.0, 255.0)) as u8;
            dst_px[2] = ((f32::from(src_px[2]) * 255.0 / af)
                .round()
                .clamp(0.0, 255.0)) as u8;
            dst_px[3] = a;
        }
    }

    let mut out = Vec::new();
    {
        let mut encoder = PngEncoder::new(&mut out, w, h);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        encoder.set_compression(png::Compression::Default);
        let mut writer = encoder
            .write_header()
            .map_err(|e| IoError::InvalidConfig(format!("PNG header encode error: {e}")))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| IoError::InvalidConfig(format!("PNG image encode error: {e}")))?;
    }
    Ok(out)
}

// ============================================================================
// Public Entry Point 1: Borderless 1:1 Transparent Plan PNG (`raster.png_base64`)
// ============================================================================

/// Render borderless 1:1 transparent Plan View PNG (`raster.png_base64`) for Havvr Android viewer.
///
/// Draws discrete ΔZ fill, ΔZ bin contour lines (`#1E293B` alpha 0.45), and optional
/// `Topo Akhir` minor/major elevation contours.
#[allow(clippy::too_many_arguments)]
pub fn render_plan_map_png(
    grid: &PlanReviewGrid,
    bins: &[DzBinSpec],
    tolerance_m: f64,
    extent: [f64; 4],
    show_topo_contours: bool,
    contour_minor_interval_m: f64,
    contour_major_interval_m: f64,
    max_px: u32,
) -> Result<(Vec<u8>, u32, u32), IoError> {
    let [xmin, ymin, xmax, ymax] = extent;
    let w = (xmax - xmin).max(1e-6);
    let h = (ymax - ymin).max(1e-6);
    let max_px_clamped = max_px.max(64);
    let scale = (max_px_clamped as f64) / w.max(h);
    let w_px = ((w * scale).round() as u32).max(64);
    let h_px = ((h * scale).round() as u32).max(64);

    let mut pixmap = Pixmap::new(w_px, h_px).ok_or_else(|| {
        IoError::InvalidConfig(format!("failed to allocate {w_px}x{h_px} plan pixmap"))
    })?;

    let colors = rainbow_bin_colors(bins, tolerance_m);
    let inner_edges: Vec<f64> = bins
        .iter()
        .take(bins.len().saturating_sub(1))
        .filter_map(|b| b.high)
        .collect();

    rasterize_dz_fill(
        &mut pixmap,
        grid,
        &colors,
        &inner_edges,
        xmin,
        ymin,
        xmax,
        ymax,
        0,
        0,
        w_px,
        h_px,
    );

    let proj = WorldToPx::new(xmin, ymin, xmax, ymax, 0.0, 0.0, w_px as f64, h_px as f64);
    let line_scale = (max_px_clamped as f32 / 1200.0).max(0.6);

    if !inner_edges.is_empty() {
        if let Some(path) = build_marching_squares_path(
            &grid.xi,
            &grid.yi,
            &grid.dz,
            grid.nx,
            grid.ny,
            &inner_edges,
            proj,
            1,
        ) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(0x1E, 0x29, 0x3B, (0.45 * 255.0) as u8);
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 0.7 * line_scale,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    if show_topo_contours {
        draw_topo_contours_on_pixmap(
            &mut pixmap,
            grid,
            contour_minor_interval_m,
            contour_major_interval_m,
            proj,
            None,
            line_scale,
        );
    }

    let png_bytes = encode_pixmap_png(&pixmap)?;
    Ok((png_bytes, w_px, h_px))
}

// ============================================================================
// Text Rendering with `ab_glyph` (Horizontal, Rotated 90° CCW, and Halo)
// ============================================================================

#[derive(Clone, Copy)]
enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
enum VAlign {
    Top,
    Middle,
    Bottom,
}

fn measure_text_width(font: &FontRef<'_>, text: &str, px_size: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(px_size));
    let mut width = 0.0f32;
    let mut prev: Option<ab_glyph::GlyphId> = None;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            width += scaled.kern(p, gid);
        }
        width += scaled.h_advance(gid);
        prev = Some(gid);
    }
    width
}

#[allow(clippy::too_many_arguments)]
fn draw_text_raw(
    pixmap: &mut Pixmap,
    font: &FontRef<'_>,
    text: &str,
    x: f32,
    y: f32,
    px_size: f32,
    rgba: [u8; 4],
    halign: HAlign,
    valign: VAlign,
) {
    let scaled = font.as_scaled(PxScale::from(px_size));
    let text_w = measure_text_width(font, text, px_size);
    let ascent = scaled.ascent();
    let descent = scaled.descent();

    let start_x = match halign {
        HAlign::Left => x,
        HAlign::Center => x - text_w * 0.5,
        HAlign::Right => x - text_w,
    };
    let baseline_y = match valign {
        VAlign::Top => y + ascent,
        VAlign::Middle => y + (ascent + descent) * 0.5,
        VAlign::Bottom => y + descent,
    };

    let pm_w = pixmap.width() as i32;
    let pm_h = pixmap.height() as i32;
    let data = pixmap.data_mut();

    let mut pen_x = start_x;
    let mut prev: Option<ab_glyph::GlyphId> = None;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            pen_x += scaled.kern(p, gid);
        }
        let glyph =
            gid.with_scale_and_position(PxScale::from(px_size), ab_glyph::point(pen_x, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            let gx0 = bounds.min.x.floor() as i32;
            let gy0 = bounds.min.y.floor() as i32;
            outlined.draw(|dx, dy, cov| {
                let px = gx0 + dx as i32;
                let py = gy0 + dy as i32;
                if px < 0 || py < 0 || px >= pm_w || py >= pm_h {
                    return;
                }
                let src_a = (cov * f32::from(rgba[3]) / 255.0).clamp(0.0, 1.0);
                if src_a <= 0.001 {
                    return;
                }
                let idx = ((py as usize) * (pm_w as usize) + (px as usize)) * 4;
                blend_premul_pixel(data, idx, rgba[0], rgba[1], rgba[2], src_a);
            });
        }
        pen_x += scaled.h_advance(gid);
        prev = Some(gid);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_with_halo(
    pixmap: &mut Pixmap,
    font: &FontRef<'_>,
    text: &str,
    x: f32,
    y: f32,
    px_size: f32,
    rgba: [u8; 4],
    halo_rgba: [u8; 4],
    halign: HAlign,
    valign: VAlign,
) {
    const OFFSETS: [(f32, f32); 8] = [
        (-2.0, 0.0),
        (2.0, 0.0),
        (0.0, -2.0),
        (0.0, 2.0),
        (-1.5, -1.5),
        (1.5, -1.5),
        (-1.5, 1.5),
        (1.5, 1.5),
    ];
    for (ox, oy) in OFFSETS {
        draw_text_raw(
            pixmap,
            font,
            text,
            x + ox,
            y + oy,
            px_size,
            halo_rgba,
            halign,
            valign,
        );
    }
    draw_text_raw(pixmap, font, text, x, y, px_size, rgba, halign, valign);
}

#[allow(clippy::too_many_arguments)]
fn draw_text_rotated_ccw90(
    pixmap: &mut Pixmap,
    font: &FontRef<'_>,
    text: &str,
    cx: f32,
    cy: f32,
    px_size: f32,
    rgba: [u8; 4],
) {
    let text_w = measure_text_width(font, text, px_size).ceil() as u32 + 12;
    let text_h = (px_size * 1.5).ceil() as u32 + 8;
    let Some(mut tmp) = Pixmap::new(text_w.max(1), text_h.max(1)) else {
        return;
    };
    draw_text_raw(
        &mut tmp,
        font,
        text,
        (text_w as f32) * 0.5,
        (text_h as f32) * 0.5,
        px_size,
        rgba,
        HAlign::Center,
        VAlign::Middle,
    );

    // Rotate 90 degrees CCW: (u, v) in tmp -> (v, text_w - 1 - u) in dst centered at (cx, cy).
    let dst_w = pixmap.width() as i32;
    let dst_h = pixmap.height() as i32;
    let dst_data = pixmap.data_mut();
    let src_data = tmp.data();
    let ox = (cx - (text_h as f32) * 0.5).round() as i32;
    let oy = (cy - (text_w as f32) * 0.5).round() as i32;

    for v in 0..text_h {
        for u in 0..text_w {
            let s_idx = ((v * text_w + u) as usize) * 4;
            let sa = src_data[s_idx + 3];
            if sa == 0 {
                continue;
            }
            let dx = ox + v as i32;
            let dy = oy + (text_w - 1 - u) as i32;
            if dx < 0 || dy < 0 || dx >= dst_w || dy >= dst_h {
                continue;
            }
            let d_idx = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 4;
            let alpha = f32::from(sa) / 255.0;
            // Source is premultiplied; un-premultiply RGB before blending.
            let sr = ((f32::from(src_data[s_idx]) / alpha)
                .round()
                .clamp(0.0, 255.0)) as u8;
            let sg = ((f32::from(src_data[s_idx + 1]) / alpha)
                .round()
                .clamp(0.0, 255.0)) as u8;
            let sb = ((f32::from(src_data[s_idx + 2]) / alpha)
                .round()
                .clamp(0.0, 255.0)) as u8;
            blend_premul_pixel(dst_data, d_idx, sr, sg, sb, alpha);
        }
    }
}

#[inline]
fn blend_premul_pixel(data: &mut [u8], idx: usize, sr: u8, sg: u8, sb: u8, src_a: f32) {
    let inv_a = 1.0 - src_a;
    let dr = f32::from(data[idx]);
    let dg = f32::from(data[idx + 1]);
    let db = f32::from(data[idx + 2]);
    let da = f32::from(data[idx + 3]) / 255.0;

    let out_a = src_a + da * inv_a;
    let out_r = f32::from(sr) * src_a + dr * inv_a;
    let out_g = f32::from(sg) * src_a + dg * inv_a;
    let out_b = f32::from(sb) * src_a + db * inv_a;

    data[idx] = out_r.round().clamp(0.0, 255.0) as u8;
    data[idx + 1] = out_g.round().clamp(0.0, 255.0) as u8;
    data[idx + 2] = out_b.round().clamp(0.0, 255.0) as u8;
    data[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

// ============================================================================
// Stroke & Vector Drawing Helpers
// ============================================================================

fn stroke_for_dash(width: f32, dash: OverlayDashStyle) -> Stroke {
    let dash_pattern = match dash {
        OverlayDashStyle::Solid => None,
        OverlayDashStyle::Dashed => StrokeDash::new(vec![10.0, 6.0], 0.0),
        OverlayDashStyle::Dotted => StrokeDash::new(vec![2.5, 4.5], 0.0),
        OverlayDashStyle::DashDot => StrokeDash::new(vec![10.0, 4.5, 2.5, 4.5], 0.0),
    };
    Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash: dash_pattern,
        ..Stroke::default()
    }
}

fn draw_polyline_world(
    pixmap: &mut Pixmap,
    pts: &[[f64; 2]],
    closed: bool,
    proj: WorldToPx,
    color: Color,
    stroke: &Stroke,
    clip_mask: Option<&tiny_skia::Mask>,
) {
    if pts.len() < 2 {
        return;
    }
    let mut pb = PathBuilder::new();
    let (x0, y0) = proj.map(pts[0][0], pts[0][1]);
    pb.move_to(x0, y0);
    for p in &pts[1..] {
        let (x, y) = proj.map(p[0], p[1]);
        pb.line_to(x, y);
    }
    if closed {
        pb.close();
    }
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pixmap.stroke_path(&path, &paint, stroke, Transform::identity(), clip_mask);
    }
}

fn fill_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Color) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        let path = PathBuilder::from_rect(rect);
        let mut paint = Paint::default();
        paint.set_color(color);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn stroke_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Color, width: f32) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        let path = PathBuilder::from_rect(rect);
        let mut paint = Paint::default();
        paint.set_color(color);
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

// ============================================================================
// Public Entry Point 2: High-Resolution Presentation Map (`rainbow_contour_map.png`)
// ============================================================================

/// Render a high-resolution (`2400 x 1650`, white `#FFFFFF`) landscape presentation map PNG
/// visually matching `havvr-desktop-havlabs/src/rainbow_contour/map_renderer.py`.
pub fn render_presentation_map_png(
    report: &PlanReviewSummaryReport,
    grid: &PlanReviewGrid,
    bins: &[DzBinSpec],
    dz_interval_m: f64,
    options: &PlanMapRenderOptions<'_>,
) -> Result<Vec<u8>, IoError> {
    let w_px = PRESENTATION_MAP_WIDTH_PX;
    let h_px = PRESENTATION_MAP_HEIGHT_PX;
    let mut pixmap = Pixmap::new(w_px, h_px).ok_or_else(|| {
        IoError::InvalidConfig(format!(
            "failed to allocate {w_px}x{h_px} presentation pixmap"
        ))
    })?;
    pixmap.fill(Color::WHITE);

    let font_regular = FontRef::try_from_slice(FONT_REGULAR_BYTES)
        .map_err(|e| IoError::InvalidConfig(format!("failed to load Inter-Regular font: {e}")))?;
    let font_medium = FontRef::try_from_slice(FONT_MEDIUM_BYTES)
        .map_err(|e| IoError::InvalidConfig(format!("failed to load Inter-Medium font: {e}")))?;
    let font_mono = FontRef::try_from_slice(FONT_MONO_BYTES).map_err(|e| {
        IoError::InvalidConfig(format!("failed to load JetBrainsMono-Regular font: {e}"))
    })?;

    let w_f = w_px as f64;
    let h_f = h_px as f64;

    // Determine valid data extent.
    let (minx, miny, maxx, maxy, has_data) = if let Some(bnd) = options.eval_boundary {
        if let Some(bb) = bnd.aabb() {
            (
                bb.min.x,
                bb.min.y,
                bb.max.x,
                bb.max.y,
                grid.dz.iter().any(|v| v.is_finite()),
            )
        } else {
            (
                grid.extent.min.x,
                grid.extent.min.y,
                grid.extent.max.x,
                grid.extent.max.y,
                grid.dz.iter().any(|v| v.is_finite()),
            )
        }
    } else {
        let mut xlo = f64::INFINITY;
        let mut xhi = f64::NEG_INFINITY;
        let mut ylo = f64::INFINITY;
        let mut yhi = f64::NEG_INFINITY;
        for r in 0..grid.ny {
            for c in 0..grid.nx {
                if grid.dz[r * grid.nx + c].is_finite() {
                    let x = grid.xi[c];
                    let y = grid.yi[r];
                    if x < xlo {
                        xlo = x;
                    }
                    if x > xhi {
                        xhi = x;
                    }
                    if y < ylo {
                        ylo = y;
                    }
                    if y > yhi {
                        yhi = y;
                    }
                }
            }
        }
        if xlo.is_finite() && xhi.is_finite() && ylo.is_finite() && yhi.is_finite() {
            (xlo, ylo, xhi, yhi, true)
        } else {
            (
                grid.extent.min.x,
                grid.extent.min.y,
                grid.extent.max.x,
                grid.extent.max.y,
                false,
            )
        }
    };

    let pad_x = ((maxx - minx) * 0.04).max(grid.ds);
    let pad_y = ((maxy - miny) * 0.04).max(grid.ds);
    let xlim_lo = minx - pad_x;
    let xlim_hi = maxx + pad_x;
    let ylim_lo = miny - pad_y;
    let ylim_hi = maxy + pad_y;
    let x_span = (xlim_hi - xlim_lo).max(1.0);
    let y_span = (ylim_hi - ylim_lo).max(1.0);
    let data_ratio = x_span / y_span;

    // Document layout coordinates (in pixels, matching map_renderer.py proportions).
    let title_left = (w_f * 0.042) as f32;
    let map_left_f = w_f * 0.082;
    let doc_top_f = h_f * 0.115;
    let doc_bottom_f = h_f * 0.905;
    let max_map_w_f = w_f * 0.59;
    let max_map_h_f = doc_bottom_f - doc_top_f;

    let (actual_map_w, actual_map_h) = if max_map_h_f * data_ratio <= max_map_w_f {
        (max_map_h_f * data_ratio, max_map_h_f)
    } else {
        (max_map_w_f, max_map_w_f / data_ratio)
    };
    let actual_map_top = doc_top_f + (max_map_h_f - actual_map_h) * 0.5;
    let map_x = map_left_f.round() as u32;
    let map_y = actual_map_top.round() as u32;
    let map_w = (actual_map_w.round() as u32).max(100);
    let map_h = (actual_map_h.round() as u32).max(100);
    let map_right = (map_x + map_w) as f32;

    // Header (Title + Subtitle).
    let is_fill = report.mode == PlanReviewMode::Fill;
    let raw_label = report.period_label.trim();
    let week_title = if is_fill
        && !raw_label
            .to_ascii_lowercase()
            .starts_with("review penimbunan")
    {
        format!("REVIEW PENIMBUNAN | {raw_label}")
    } else {
        raw_label.to_string()
    };
    let map_title = format!("RAINBOW CONTOUR | {week_title}");
    let subtitle = format!(
        "Exact TIN-to-TIN  |  Toleransi ±{} m  |  Interval ΔZ {} m",
        fmt_g(report.tolerance_m),
        fmt_g(dz_interval_m)
    );
    draw_text_raw(
        &mut pixmap,
        &font_medium,
        &map_title,
        title_left,
        36.0,
        40.0,
        [0x0F, 0x17, 0x2A, 255],
        HAlign::Left,
        VAlign::Top,
    );
    draw_text_raw(
        &mut pixmap,
        &font_regular,
        &subtitle,
        title_left,
        88.0,
        24.0,
        [0x47, 0x55, 0x69, 255],
        HAlign::Left,
        VAlign::Top,
    );

    // Map background fill (#F8FAFC).
    fill_rect(
        &mut pixmap,
        map_x as f32,
        map_y as f32,
        map_w as f32,
        map_h as f32,
        Color::from_rgba8(0xF8, 0xFA, 0xFC, 255),
    );

    // Create clip mask restricted to the map frame.
    let mut clip_mask = tiny_skia::Mask::new(w_px, h_px);
    if let Some(mask) = clip_mask.as_mut() {
        if let Some(rect) = Rect::from_xywh(map_x as f32, map_y as f32, map_w as f32, map_h as f32)
        {
            let rect_path = PathBuilder::from_rect(rect);
            mask.fill_path(&rect_path, FillRule::Winding, false, Transform::identity());
        }
    }

    let proj = WorldToPx::new(
        xlim_lo,
        ylim_lo,
        xlim_hi,
        ylim_hi,
        map_x as f64,
        map_y as f64,
        map_w as f64,
        map_h as f64,
    );

    let colors = rainbow_bin_colors(bins, report.tolerance_m);
    let inner_edges: Vec<f64> = bins
        .iter()
        .take(bins.len().saturating_sub(1))
        .filter_map(|b| b.high)
        .collect();

    if has_data {
        rasterize_dz_fill(
            &mut pixmap,
            grid,
            &colors,
            &inner_edges,
            xlim_lo,
            ylim_lo,
            xlim_hi,
            ylim_hi,
            map_x,
            map_y,
            map_w,
            map_h,
        );

        // ΔZ bin isolines.
        if !inner_edges.is_empty() {
            if let Some(path) = build_marching_squares_path(
                &grid.xi,
                &grid.yi,
                &grid.dz,
                grid.nx,
                grid.ny,
                &inner_edges,
                proj,
                1,
            ) {
                let mut paint = Paint::default();
                paint.set_color_rgba8(0x1E, 0x29, 0x3B, (0.45 * 255.0) as u8);
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: 0.9,
                    ..Stroke::default()
                };
                pixmap.stroke_path(
                    &path,
                    &paint,
                    &stroke,
                    Transform::identity(),
                    clip_mask.as_ref(),
                );
            }
        }

        // Optional Topo Akhir elevation contours.
        if options.show_topo_contours {
            draw_topo_contours_on_pixmap(
                &mut pixmap,
                grid,
                options.contour_minor_interval_m,
                options.contour_major_interval_m,
                proj,
                clip_mask.as_ref(),
                1.2,
            );
        }
    } else {
        draw_text_raw(
            &mut pixmap,
            &font_medium,
            "Tidak ada data tumpang tindih pada area evaluasi yang dipilih.",
            (map_x + map_w / 2) as f32,
            (map_y + map_h / 2) as f32,
            26.0,
            [0x64, 0x74, 0x8B, 255],
            HAlign::Center,
            VAlign::Middle,
        );
    }

    // Legend entries collected from visible overlays.
    let mut overlay_legend: Vec<(String, Color, OverlayDashStyle)> = Vec::new();

    // Design boundary (thick black dashed).
    if options.show_design_boundary && !options.design_boundary_rings.is_empty() {
        let color = Color::from_rgba8(0x11, 0x18, 0x27, 255);
        let stroke = stroke_for_dash(2.6, OverlayDashStyle::Dashed);
        for ring in options.design_boundary_rings {
            draw_polyline_world(
                &mut pixmap,
                ring,
                true,
                proj,
                color,
                &stroke,
                clip_mask.as_ref(),
            );
        }
        overlay_legend.push(("Batas Desain".to_string(), color, OverlayDashStyle::Dashed));
    }

    // Design lines.
    if options.show_design_lines && !options.design_lines.is_empty() {
        let stroke = stroke_for_dash(1.6, OverlayDashStyle::Solid);
        let mut first_color = Color::from_rgba8(0x1D, 0x4E, 0xD8, 255);
        for (idx, (pts, hex)) in options.design_lines.iter().enumerate() {
            let color = parse_hex_color(hex, 230);
            if idx == 0 {
                first_color = color;
            }
            draw_polyline_world(
                &mut pixmap,
                pts,
                false,
                proj,
                color,
                &stroke,
                clip_mask.as_ref(),
            );
        }
        overlay_legend.push((
            "Garis Desain".to_string(),
            first_color,
            OverlayDashStyle::Solid,
        ));
    }

    // Master blocks (dashed outlines + halo labels).
    if options.show_blocks && !options.master_blocks.is_empty() {
        let blk_color = Color::from_rgba8(0x7A, 0x5A, 0x22, 255);
        let stroke = stroke_for_dash(2.0, OverlayDashStyle::Dashed);
        let mut visible_blocks: Vec<(f64, String)> = Vec::new();
        for blk in options.master_blocks {
            let ring: Vec<[f64; 2]> = blk.polygon.exterior.iter().map(|v| [v.x, v.y]).collect();
            draw_polyline_world(
                &mut pixmap,
                &ring,
                true,
                proj,
                blk_color,
                &stroke,
                clip_mask.as_ref(),
            );
            if let Some(bb) = blk.polygon.aabb() {
                let cy = 0.5 * (bb.min.y + bb.max.y);
                visible_blocks.push((cy, blk.label.clone()));
            }
        }
        overlay_legend.push((
            "Batas Blok Penambangan".to_string(),
            blk_color,
            OverlayDashStyle::Dashed,
        ));

        if options.show_block_labels && !visible_blocks.is_empty() {
            visible_blocks.sort_by(|a, b| a.0.total_cmp(&b.0));
            let right_margin = (maxx - minx).max(1.0).min((maxy - miny).max(1.0)) * 0.035;
            let label_x = maxx - right_margin;
            let north_clear_y = maxy - (maxy - miny).max(1.0) * 0.14;
            for (cy, bname) in visible_blocks {
                if cy > north_clear_y || cy < miny {
                    continue;
                }
                let (px, py) = proj.map(label_x, cy);
                draw_text_with_halo(
                    &mut pixmap,
                    &font_medium,
                    &bname,
                    px,
                    py,
                    20.0,
                    [0x0F, 0x17, 0x2A, 255],
                    [255, 255, 255, 255],
                    HAlign::Right,
                    VAlign::Middle,
                );
            }
        }
    }

    // Custom 2D overlays (polygons and open polylines/lines).
    for ov in options.custom_overlays {
        if ov.paths.is_empty() {
            continue;
        }
        let color = parse_hex_color(&ov.color_hex, 255);
        let stroke = stroke_for_dash(2.2, ov.dash);
        for path in &ov.paths {
            draw_polyline_world(
                &mut pixmap,
                path,
                false,
                proj,
                color,
                &stroke,
                clip_mask.as_ref(),
            );
        }
        overlay_legend.push((ov.name.clone(), color, ov.dash));
    }

    // Eval boundary outline.
    if let Some(eval_bnd) = options.eval_boundary {
        let ring: Vec<[f64; 2]> = eval_bnd.exterior.iter().map(|v| [v.x, v.y]).collect();
        let color = Color::from_rgba8(0x0F, 0x17, 0x2A, 255);
        let stroke = stroke_for_dash(2.8, OverlayDashStyle::Solid);
        draw_polyline_world(
            &mut pixmap,
            &ring,
            true,
            proj,
            color,
            &stroke,
            clip_mask.as_ref(),
        );
        overlay_legend.push((
            "Batas Area Evaluasi".to_string(),
            color,
            OverlayDashStyle::Solid,
        ));
    }

    // Hotspot markers (red for overdig/overfill, blue for underdig/underfill).
    for h in &report.hotspots {
        let (hx, hy) = proj.map(h.x, h.y);
        let is_over = matches!(h.kind, HotspotKind::Overdig | HotspotKind::Overfill);
        let fill_c = if is_over {
            Color::from_rgba8(0xDC, 0x26, 0x26, 255)
        } else {
            Color::from_rgba8(0x1D, 0x4E, 0xD8, 255)
        };
        if let Some(circle) = PathBuilder::from_circle(hx, hy, 7.0) {
            let mut fill_paint = Paint::default();
            fill_paint.set_color(fill_c);
            fill_paint.anti_alias = true;
            pixmap.fill_path(
                &circle,
                &fill_paint,
                FillRule::Winding,
                Transform::identity(),
                clip_mask.as_ref(),
            );
            let mut stroke_paint = Paint::default();
            stroke_paint.set_color(Color::WHITE);
            stroke_paint.anti_alias = true;
            let stroke = Stroke {
                width: 2.2,
                ..Stroke::default()
            };
            pixmap.stroke_path(
                &circle,
                &stroke_paint,
                &stroke,
                Transform::identity(),
                clip_mask.as_ref(),
            );
        }
        let sign = if h.dz_m > 0.0 { "+" } else { "" };
        let lbl = format!("{sign}{:.1}m", h.dz_m);
        draw_text_with_halo(
            &mut pixmap,
            &font_medium,
            &lbl,
            hx + 10.0,
            hy - 10.0,
            16.0,
            [0x0F, 0x17, 0x2A, 255],
            [255, 255, 255, 255],
            HAlign::Left,
            VAlign::Middle,
        );
    }

    // UTM Coordinate Grid (multiple of 100 m) & Axis Ticks.
    let grid_step = compute_grid_step(y_span, 4);
    let mut grid_pb = PathBuilder::new();
    let mut gx = (xlim_lo / grid_step).ceil() * grid_step;
    let mut x_ticks = Vec::new();
    while gx <= xlim_hi && x_ticks.len() < 40 {
        let (px, _) = proj.map(gx, ylim_lo);
        grid_pb.move_to(px, map_y as f32);
        grid_pb.line_to(px, (map_y + map_h) as f32);
        x_ticks.push((gx, px));
        gx += grid_step;
    }
    let mut gy = (ylim_lo / grid_step).ceil() * grid_step;
    let mut y_ticks = Vec::new();
    while gy <= ylim_hi && y_ticks.len() < 40 {
        let (_, py) = proj.map(xlim_lo, gy);
        grid_pb.move_to(map_x as f32, py);
        grid_pb.line_to((map_x + map_w) as f32, py);
        y_ticks.push((gy, py));
        gy += grid_step;
    }
    if let Some(grid_path) = grid_pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(0x1E, 0x29, 0x3B, (0.35 * 255.0) as u8);
        paint.anti_alias = true;
        let stroke = stroke_for_dash(1.0, OverlayDashStyle::Dashed);
        pixmap.stroke_path(
            &grid_path,
            &paint,
            &stroke,
            Transform::identity(),
            clip_mask.as_ref(),
        );
    }

    // Scale bar (bottom-left, 4.5% margin inside eval box) & North arrow (top-right, 4.5% margin).
    draw_scale_bar(&mut pixmap, &font_medium, minx, maxx, miny, maxy, proj);
    draw_north_arrow(&mut pixmap, &font_medium, minx, maxx, miny, maxy, proj);

    // Map border frame.
    stroke_rect(
        &mut pixmap,
        map_x as f32,
        map_y as f32,
        map_w as f32,
        map_h as f32,
        Color::from_rgba8(0x33, 0x41, 0x55, 255),
        2.0,
    );

    // Axis ticks & labels.
    let tick_y_base = (map_y + map_h) as f32;
    for (val, px) in x_ticks {
        let mut pb = PathBuilder::new();
        pb.move_to(px, tick_y_base);
        pb.line_to(px, tick_y_base + 8.0);
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(0x33, 0x41, 0x55, 255);
            pixmap.stroke_path(
                &p,
                &paint,
                &Stroke {
                    width: 1.5,
                    ..Stroke::default()
                },
                Transform::identity(),
                None,
            );
        }
        draw_text_raw(
            &mut pixmap,
            &font_regular,
            &fmt_id_int(val),
            px,
            tick_y_base + 14.0,
            20.0,
            [0x33, 0x41, 0x55, 255],
            HAlign::Center,
            VAlign::Top,
        );
    }
    draw_text_raw(
        &mut pixmap,
        &font_medium,
        "Easting (m)",
        (map_x + map_w / 2) as f32,
        tick_y_base + 48.0,
        24.0,
        [0x1E, 0x29, 0x3B, 255],
        HAlign::Center,
        VAlign::Top,
    );

    let tick_x_base = map_x as f32;
    for (val, py) in y_ticks {
        let mut pb = PathBuilder::new();
        pb.move_to(tick_x_base - 8.0, py);
        pb.line_to(tick_x_base, py);
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(0x33, 0x41, 0x55, 255);
            pixmap.stroke_path(
                &p,
                &paint,
                &Stroke {
                    width: 1.5,
                    ..Stroke::default()
                },
                Transform::identity(),
                None,
            );
        }
        draw_text_rotated_ccw90(
            &mut pixmap,
            &font_regular,
            &fmt_id_int(val),
            tick_x_base - 24.0,
            py,
            20.0,
            [0x33, 0x41, 0x55, 255],
        );
    }
    draw_text_rotated_ccw90(
        &mut pixmap,
        &font_medium,
        "Northing (m)",
        tick_x_base - 66.0,
        (map_y + map_h / 2) as f32,
        24.0,
        [0x1E, 0x29, 0x3B, 255],
    );

    // Right Sidebar Panel: Discrete Colorbar Legend + KPI Summary Card.
    let panel_left = map_right + (w_f * 0.028) as f32;
    let panel_right = (w_f * 0.965) as f32;
    let panel_w = (panel_right - panel_left).max(360.0);
    let mut cursor_y = doc_top_f as f32;

    let legend_title = if is_fill {
        "LEGENDA ΔZ (Overfill → Underfill)"
    } else {
        "LEGENDA ΔZ (Overdig → Underdig)"
    };
    draw_text_raw(
        &mut pixmap,
        &font_medium,
        legend_title,
        panel_left,
        cursor_y,
        24.0,
        [0x0F, 0x17, 0x2A, 255],
        HAlign::Left,
        VAlign::Top,
    );
    cursor_y += 38.0;

    let n_legend_items = bins.len() + overlay_legend.len();
    let max_legend_h = if options.show_kpi_box {
        (doc_bottom_f - doc_top_f) as f32 * 0.56
    } else {
        (doc_bottom_f - doc_top_f) as f32 * 0.92
    };
    let row_h = ((max_legend_h - 40.0) / (n_legend_items.max(1) as f32)).clamp(20.0, 32.0);
    let item_font = (row_h * 0.70).clamp(15.0, 21.0);

    for (i, bin) in bins.iter().enumerate() {
        let [r, g, b] = colors.get(i).copied().unwrap_or(ON_DESIGN_RGB);
        let sw_h = (row_h * 0.66).max(12.0);
        let sw_y = cursor_y + (row_h - sw_h) * 0.5;
        fill_rect(
            &mut pixmap,
            panel_left,
            sw_y,
            34.0,
            sw_h,
            Color::from_rgba8(r, g, b, 255),
        );
        stroke_rect(
            &mut pixmap,
            panel_left,
            sw_y,
            34.0,
            sw_h,
            Color::from_rgba8(0x33, 0x41, 0x55, 255),
            1.0,
        );
        draw_text_raw(
            &mut pixmap,
            &font_regular,
            &bin.label,
            panel_left + 46.0,
            cursor_y + row_h * 0.5,
            item_font,
            [0x0F, 0x17, 0x2A, 255],
            HAlign::Left,
            VAlign::Middle,
        );
        cursor_y += row_h;
    }

    for (name, color, dash) in &overlay_legend {
        let mid_y = cursor_y + row_h * 0.5;
        let mut pb = PathBuilder::new();
        pb.move_to(panel_left, mid_y);
        pb.line_to(panel_left + 34.0, mid_y);
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(*color);
            paint.anti_alias = true;
            let stroke = stroke_for_dash(2.4, *dash);
            pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
        }
        draw_text_raw(
            &mut pixmap,
            &font_regular,
            name,
            panel_left + 46.0,
            mid_y,
            item_font,
            [0x0F, 0x17, 0x2A, 255],
            HAlign::Left,
            VAlign::Middle,
        );
        cursor_y += row_h;
    }

    // KPI Summary Card.
    if options.show_kpi_box {
        let kpi_lines = build_kpi_lines(report);
        let kpi_top = (cursor_y + 18.0).min((doc_bottom_f as f32) - 240.0);
        let kpi_h = ((doc_bottom_f as f32) - kpi_top).max(200.0);
        fill_rect(
            &mut pixmap,
            panel_left,
            kpi_top,
            panel_w,
            kpi_h,
            Color::from_rgba8(0xF8, 0xFA, 0xFC, 255),
        );
        stroke_rect(
            &mut pixmap,
            panel_left,
            kpi_top,
            panel_w,
            kpi_h,
            Color::from_rgba8(0xCB, 0xD5, 0xE1, 255),
            2.0,
        );

        let pad = 18.0;
        let line_step = ((kpi_h - pad * 2.0) / (kpi_lines.len().max(1) as f32)).clamp(18.0, 30.0);
        let kpi_font = (line_step * 0.68).clamp(13.5, 19.5);
        let mut ky = kpi_top + pad;
        for (idx, line) in kpi_lines.iter().enumerate() {
            if !line.is_empty() {
                let f = if idx == 0 { &font_medium } else { &font_mono };
                draw_text_raw(
                    &mut pixmap,
                    f,
                    line,
                    panel_left + pad,
                    ky,
                    kpi_font,
                    [0x0F, 0x17, 0x2A, 255],
                    HAlign::Left,
                    VAlign::Top,
                );
            }
            ky += line_step;
        }
    }

    encode_pixmap_png(&pixmap)
}

fn draw_scale_bar(
    pixmap: &mut Pixmap,
    font: &FontRef<'_>,
    xmin: f64,
    xmax: f64,
    ymin: f64,
    ymax: f64,
    proj: WorldToPx,
) {
    let width = (xmax - xmin).max(1.0);
    let height = (ymax - ymin).max(1.0);
    let target = width * 0.18;
    const NICE_STEPS: [f64; 12] = [
        5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0,
    ];
    let mut bar_idx = NICE_STEPS
        .iter()
        .position(|&s| s >= target)
        .unwrap_or(NICE_STEPS.len() - 1);
    if NICE_STEPS[bar_idx] > width * 0.4 && bar_idx > 0 {
        bar_idx -= 1;
    }
    let bar_len = NICE_STEPS[bar_idx];

    let margin = width.min(height) * 0.045;
    let x0 = xmin + margin;
    let y0 = ymin + margin;
    let bar_h = height * 0.012;

    let (px0, py1) = proj.map(x0, y0);
    let (px1, py0) = proj.map(x0 + bar_len, y0 + bar_h);
    let rw = (px1 - px0).max(10.0);
    let rh = (py1 - py0).max(6.0);

    fill_rect(
        pixmap,
        px0,
        py0,
        rw,
        rh,
        Color::from_rgba8(0x1E, 0x29, 0x3B, 255),
    );
    stroke_rect(pixmap, px0, py0, rw, rh, Color::WHITE, 2.0);

    let label = format!("{} m", fmt_id_int(bar_len));
    draw_text_with_halo(
        pixmap,
        font,
        &label,
        px0 + rw * 0.5,
        py0 - 6.0,
        20.0,
        [0x0F, 0x17, 0x2A, 255],
        [255, 255, 255, 255],
        HAlign::Center,
        VAlign::Bottom,
    );
}

fn draw_north_arrow(
    pixmap: &mut Pixmap,
    font: &FontRef<'_>,
    xmin: f64,
    xmax: f64,
    ymin: f64,
    ymax: f64,
    proj: WorldToPx,
) {
    let width = (xmax - xmin).max(1.0);
    let height = (ymax - ymin).max(1.0);
    let margin = width.min(height) * 0.045;
    let arrow_len = height * 0.045;
    let nx = xmax - margin;
    let ny_tip = ymax - margin;
    let ny_tail = ny_tip - arrow_len;

    let (tip_x, tip_y) = proj.map(nx, ny_tip);
    let (_, tail_y) = proj.map(nx, ny_tail);
    let half_w = 11.0;

    let mut pb = PathBuilder::new();
    pb.move_to(tip_x, tip_y);
    pb.line_to(tip_x - half_w, tail_y);
    pb.line_to(tip_x, tail_y - 8.0);
    pb.line_to(tip_x + half_w, tail_y);
    pb.close();

    if let Some(path) = pb.finish() {
        let mut fill_paint = Paint::default();
        fill_paint.set_color_rgba8(0x0F, 0x17, 0x2A, 255);
        fill_paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &fill_paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );

        let mut stroke_paint = Paint::default();
        stroke_paint.set_color(Color::WHITE);
        stroke_paint.anti_alias = true;
        pixmap.stroke_path(
            &path,
            &stroke_paint,
            &Stroke {
                width: 2.2,
                ..Stroke::default()
            },
            Transform::identity(),
            None,
        );
    }

    draw_text_with_halo(
        pixmap,
        font,
        "N",
        tip_x,
        tail_y + 4.0,
        24.0,
        [0x0F, 0x17, 0x2A, 255],
        [255, 255, 255, 255],
        HAlign::Center,
        VAlign::Top,
    );
}

fn build_kpi_lines(report: &PlanReviewSummaryReport) -> Vec<String> {
    let mut lines = Vec::new();
    match report.totals {
        PlanReviewZoneMetrics::Cut {
            in_design: ind,
            out_of_design: outd,
        } => {
            let total_actual = ind.actual_cut_volume_bcm + outd.unplanned_overdig_volume_bcm;
            lines.push("RINGKASAN EVALUASI".to_string());
            lines.push("Dalam Desain (In-Design):".to_string());
            lines.push(format!(
                "  • Plan Cut  : {} BCM",
                fmt_bcm(ind.planned_cut_volume_bcm)
            ));
            lines.push(format!(
                "  • Actual Cut: {} BCM",
                fmt_bcm(ind.actual_cut_volume_bcm)
            ));
            lines.push(format!(
                "  • Overdig   : {} BCM ({} ha)",
                fmt_bcm(ind.overdig_volume_bcm),
                fmt_ha(ind.overdig_area_m2)
            ));
            lines.push(format!(
                "  • Underdig  : {} BCM ({} ha)",
                fmt_bcm(ind.underdig_volume_bcm),
                fmt_ha(ind.underdig_area_m2)
            ));
            lines.push(format!("  • Compliance: {}", fmt_pct(ind.compliance_pct)));
            lines.push(String::new());
            lines.push("Luar Desain (Out-of-Design):".to_string());
            lines.push(format!(
                "  • Unplanned Cut : {} BCM",
                fmt_bcm(outd.unplanned_overdig_volume_bcm)
            ));
            lines.push(format!(
                "  • Luas Unplanned: {} ha",
                fmt_ha(outd.unplanned_overdig_area_m2)
            ));
            if report.new_cleared_area_m2 > 0.0 {
                lines.push(format!(
                    "  • Pembukaan Baru: {} ha",
                    fmt_ha(report.new_cleared_area_m2)
                ));
            }
            lines.push(String::new());
            lines.push("Keseluruhan (In & Out-Design):".to_string());
            lines.push(format!(
                "  • Total Plan Cut  : {} BCM",
                fmt_bcm(ind.planned_cut_volume_bcm)
            ));
            lines.push(format!(
                "  • Total Actual Cut: {} BCM",
                fmt_bcm(total_actual)
            ));
        }
        PlanReviewZoneMetrics::Fill {
            in_design: ind,
            out_of_design: outd,
        } => {
            let total_fill = ind.actual_fill_volume_bcm + outd.unplanned_fill_volume_bcm;
            lines.push("RINGKASAN PENIMBUNAN".to_string());
            lines.push("Dalam Desain (In-Design):".to_string());
            lines.push(format!(
                "  • Target Fill : {} BCM",
                fmt_bcm(ind.planned_fill_volume_bcm)
            ));
            lines.push(format!(
                "  • Fill Aktual : {} BCM",
                fmt_bcm(ind.actual_fill_volume_bcm)
            ));
            lines.push(format!(
                "  • Overfill    : {} BCM ({} ha)",
                fmt_bcm(ind.overfill_volume_bcm),
                fmt_ha(ind.overfill_area_m2)
            ));
            lines.push(format!(
                "  • Underfill   : {} BCM ({} ha)",
                fmt_bcm(ind.underfill_volume_bcm),
                fmt_ha(ind.underfill_area_m2)
            ));
            lines.push(format!("  • Kesesuaian  : {}", fmt_pct(ind.compliance_pct)));
            lines.push(String::new());
            lines.push("Luar Desain (Out-of-Design):".to_string());
            lines.push(format!(
                "  • Unplanned Fill: {} BCM ({} ha)",
                fmt_bcm(outd.unplanned_fill_volume_bcm),
                fmt_ha(outd.unplanned_fill_area_m2)
            ));
            if report.new_cleared_area_m2 > 0.0 {
                lines.push(format!(
                    "  • Tanpa Baseline: {} ha",
                    fmt_ha(report.new_cleared_area_m2)
                ));
            }
            lines.push(String::new());
            lines.push("Keseluruhan (In & Out-Design):".to_string());
            lines.push(format!(
                "  • Total Fill Aktual: {} BCM",
                fmt_bcm(total_fill)
            ));
        }
    }
    lines
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use havex_geom::build_dz_bins;

    #[test]
    fn rainbow_colormap_matches_python_reference() {
        let bins = build_dz_bins(PlanReviewMode::Cut, -5.0, 5.0, 1.0, 0.5);
        let hex = rainbow_bin_hex_colors(&bins, 0.5);
        assert_eq!(hex.len(), bins.len());
        assert_eq!(hex[0], "#7F0000");
        assert_eq!(hex[hex.len() - 1], "#08306B");
        let on_idx = bins
            .iter()
            .position(|b| b.label.starts_with("On-Design"))
            .unwrap();
        assert_eq!(hex[on_idx], "#66BD63");
    }

    #[test]
    fn indonesian_formatting_helpers() {
        assert_eq!(fmt_id_int(1234567.4), "1.234.567");
        assert_eq!(fmt_id_dec(1234.567, 2), "1.234,57");
        assert_eq!(fmt_ha(25000.0), "2,50");
        assert_eq!(fmt_pct(87.65), "87,7%");
        assert_eq!(compute_grid_step(350.0, 4), 100.0);
        assert_eq!(compute_grid_step(900.0, 4), 300.0);
    }
}
