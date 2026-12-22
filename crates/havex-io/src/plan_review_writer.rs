//! Plan Review report writers (`review_summary.json` v1.0, `review_summary.md`, `block_summary.csv`)
//! and adaptive ZIP bundler (`<= 10 MB` hard budget) for 4-file Report & 5-file Havvr Viewer bundles.

use crate::dxf_reader::RawImportData;
use crate::error::IoError;
use crate::havvr_payload::{
    build_viewer_payload, slugify_label, ExtraSectionSurfaceInput, ViewerPayloadInput,
};
use crate::plan_map_render::{
    fmt_bcm, fmt_ha, fmt_id_dec, fmt_pct, render_presentation_map_png, PlanMapRenderOptions,
    VIEWER_PLAN_PNG_MAX_PX,
};
use crate::safe_write::write_bytes_atomic_sibling;
use havex_domain::{
    CustomOverlaySpec, FillInDesignMetrics, FillOutOfDesignMetrics, GeoRefCalibration,
    InDesignMetrics, OutOfDesignMetrics, PlanReviewSummaryReport, PlanReviewZoneMetrics,
};
use havex_geom::{
    build_dz_bins, compute_auto_grid_extent, initial_auto_spacing, sample_plan_review_grid,
    BoundaryFeature, BoundaryPolygon, DzBinCategory, HotspotKind, PlanReviewGrid, PlanReviewMode,
    TinMesh, AUTO_GRID_SPACINGS,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Target safe ZIP size budget (9.5 MiB) for Havvr Android Viewer bundles.
pub const ZIP_BUDGET_TARGET_BYTES: usize = 9_961_472;
/// Hard maximum ZIP size budget (10.0 MiB) for Havvr Android Viewer bundles.
pub const ZIP_BUDGET_HARD_MAX_BYTES: usize = 10_485_760;

/// Metadata & options for exporting a Plan Review ZIP bundle.
pub struct PlanReviewExportInput<'a> {
    pub report: &'a PlanReviewSummaryReport,
    pub topo_prev: &'a TinMesh,
    pub design: &'a TinMesh,
    pub topo_actual: &'a TinMesh,
    pub dz_interval_m: f64,
    pub dz_min_m: f64,
    pub dz_max_m: f64,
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
    pub extra_section_surfaces: &'a [ExtraSectionSurfaceInput<'a>],
    pub input_filenames: BTreeMap<String, String>,
    pub include_viewer: bool,
    pub geo_ref: Option<&'a GeoRefCalibration>,
    /// Optional override for the adaptive ZIP target budget (defaults to `ZIP_BUDGET_TARGET_BYTES`).
    pub target_zip_bytes: Option<usize>,
}

/// Summary of an exported Plan Review ZIP bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanReviewExportResult {
    pub zip_path: PathBuf,
    pub zip_size_bytes: usize,
    pub effective_grid_spacing_m: f64,
    pub raster_max_px: u32,
    pub included_viewer: bool,
    pub included_tin: bool,
    pub included_gps: bool,
    pub warnings: Vec<String>,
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
fn clean_f(v: f64, digits: i32) -> Value {
    if v.is_finite() {
        json!(round_n(v, digits))
    } else {
        Value::Null
    }
}

#[inline]
fn clean_opt_f(v: Option<f64>, digits: i32) -> Value {
    match v {
        Some(x) if x.is_finite() => json!(round_n(x, digits)),
        _ => Value::Null,
    }
}

/// Format current UTC timestamp as ISO-8601 (`YYYY-MM-DDTHH:MM:SS+00:00`) and compact stamp (`YYYYMMDD_HHMMSS`).
fn utc_timestamps_now() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    let iso = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}+00:00");
    let compact = format!("{year:04}{month:02}{day:02}_{hour:02}{min:02}{sec:02}");
    (iso, compact)
}

/// Format current UTC timestamp as ISO-8601 with `Z` suffix (`YYYY-MM-DDTHH:MM:SSZ`).
pub(crate) fn utc_iso_z_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// Format current UTC date as `YYMMDD` (e.g. `261222`).
pub(crate) fn utc_yymmdd_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{:02}{:02}{:02}", year.rem_euclid(100), month, day)
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 -> `(year, month, day)`).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Suggest a default ZIP filename (`<Slug>_<YYYYMMDD_HHMMSS>.zip` or `_gps.zip` when GPS is active).
pub fn suggest_plan_review_zip_filename(period_label: &str, include_gps: bool) -> String {
    let slug = slugify_label(period_label);
    let (_, compact) = utc_timestamps_now();
    if include_gps {
        format!("{slug}_{compact}_gps.zip")
    } else {
        format!("{slug}_{compact}.zip")
    }
}

/// Ensure a ZIP output path ends with `_gps.zip` when `include_gps` is true (idempotent).
pub fn apply_gps_zip_suffix(path: &Path, include_gps: bool) -> PathBuf {
    if !include_gps {
        return path.to_path_buf();
    }
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return path.to_path_buf();
    };
    if stem.ends_with("_gps") {
        return path.to_path_buf();
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("zip");
    path.with_file_name(format!("{stem}_gps.{ext}"))
}

fn cut_in_design_json(m: &InDesignMetrics) -> Value {
    json!({
        "total_area_m2": clean_f(m.total_area_m2, 2),
        "total_area_ha": clean_f(m.total_area_m2 / 10_000.0, 4),
        "planned_cut_volume_bcm": clean_f(m.planned_cut_volume_bcm, 2),
        "actual_cut_volume_bcm": clean_f(m.actual_cut_volume_bcm, 2),
        "overdig_area_m2": clean_f(m.overdig_area_m2, 2),
        "overdig_area_ha": clean_f(m.overdig_area_m2 / 10_000.0, 4),
        "overdig_volume_bcm": clean_f(m.overdig_volume_bcm, 2),
        "underdig_area_m2": clean_f(m.underdig_area_m2, 2),
        "underdig_area_ha": clean_f(m.underdig_area_m2 / 10_000.0, 4),
        "underdig_volume_bcm": clean_f(m.underdig_volume_bcm, 2),
        "on_design_area_m2": clean_f(m.on_design_area_m2, 2),
        "on_design_area_ha": clean_f(m.on_design_area_m2 / 10_000.0, 4),
        "on_design_volume_bcm": clean_f(m.on_design_volume_bcm, 2),
        "compliance_pct": clean_f(m.compliance_pct, 2),
        "min_dz_m": clean_opt_f(m.min_dz_m, 3),
        "max_dz_m": clean_opt_f(m.max_dz_m, 3),
        "mean_dz_m": clean_opt_f(m.mean_dz_m, 3),
    })
}

fn cut_out_of_design_json(m: &OutOfDesignMetrics) -> Value {
    json!({
        "total_area_m2": clean_f(m.total_area_m2, 2),
        "total_area_ha": clean_f(m.total_area_m2 / 10_000.0, 4),
        "unplanned_overdig_area_m2": clean_f(m.unplanned_overdig_area_m2, 2),
        "unplanned_overdig_area_ha": clean_f(m.unplanned_overdig_area_m2 / 10_000.0, 4),
        "unplanned_overdig_volume_bcm": clean_f(m.unplanned_overdig_volume_bcm, 2),
        "out_of_design_fill_area_m2": clean_f(m.out_of_design_fill_area_m2, 2),
        "out_of_design_fill_volume_bcm": clean_f(m.out_of_design_fill_volume_bcm, 2),
        "unchanged_area_m2": clean_f(m.unchanged_area_m2, 2),
    })
}

fn fill_in_design_json(m: &FillInDesignMetrics) -> Value {
    json!({
        "total_area_m2": clean_f(m.total_area_m2, 2),
        "total_area_ha": clean_f(m.total_area_m2 / 10_000.0, 4),
        "planned_fill_volume_bcm": clean_f(m.planned_fill_volume_bcm, 2),
        "actual_fill_volume_bcm": clean_f(m.actual_fill_volume_bcm, 2),
        "overfill_area_m2": clean_f(m.overfill_area_m2, 2),
        "overfill_area_ha": clean_f(m.overfill_area_m2 / 10_000.0, 4),
        "overfill_volume_bcm": clean_f(m.overfill_volume_bcm, 2),
        "underfill_area_m2": clean_f(m.underfill_area_m2, 2),
        "underfill_area_ha": clean_f(m.underfill_area_m2 / 10_000.0, 4),
        "underfill_volume_bcm": clean_f(m.underfill_volume_bcm, 2),
        "on_design_area_m2": clean_f(m.on_design_area_m2, 2),
        "on_design_area_ha": clean_f(m.on_design_area_m2 / 10_000.0, 4),
        "on_design_volume_bcm": clean_f(m.on_design_volume_bcm, 2),
        "compliance_pct": clean_f(m.compliance_pct, 2),
        "min_dz_m": clean_opt_f(m.min_dz_m, 3),
        "max_dz_m": clean_opt_f(m.max_dz_m, 3),
        "mean_dz_m": clean_opt_f(m.mean_dz_m, 3),
    })
}

fn fill_out_of_design_json(m: &FillOutOfDesignMetrics) -> Value {
    json!({
        "total_area_m2": clean_f(m.total_area_m2, 2),
        "total_area_ha": clean_f(m.total_area_m2 / 10_000.0, 4),
        "unplanned_fill_area_m2": clean_f(m.unplanned_fill_area_m2, 2),
        "unplanned_fill_area_ha": clean_f(m.unplanned_fill_area_m2 / 10_000.0, 4),
        "unplanned_fill_volume_bcm": clean_f(m.unplanned_fill_volume_bcm, 2),
        "unchanged_area_m2": clean_f(m.unchanged_area_m2, 2),
    })
}

fn zone_metrics_pair(z: &PlanReviewZoneMetrics) -> (Value, Value) {
    match z {
        PlanReviewZoneMetrics::Cut {
            in_design,
            out_of_design,
        } => (
            cut_in_design_json(in_design),
            cut_out_of_design_json(out_of_design),
        ),
        PlanReviewZoneMetrics::Fill {
            in_design,
            out_of_design,
        } => (
            fill_in_design_json(in_design),
            fill_out_of_design_json(out_of_design),
        ),
    }
}

fn boundary_to_wkt(bnd: &BoundaryPolygon) -> String {
    let fmt_ring = |ring: &[havex_geom::Vec2]| -> String {
        let mut coords: Vec<String> = ring
            .iter()
            .map(|v| format!("{:.3} {:.3}", v.x, v.y))
            .collect();
        if let (Some(first), Some(last)) = (ring.first(), ring.last()) {
            if (first.x - last.x).abs() > 1e-9 || (first.y - last.y).abs() > 1e-9 {
                coords.push(format!("{:.3} {:.3}", first.x, first.y));
            }
        }
        format!("({})", coords.join(", "))
    };
    let mut rings = vec![fmt_ring(&bnd.exterior)];
    for h in &bnd.holes {
        rings.push(fmt_ring(h));
    }
    format!("POLYGON ({})", rings.join(", "))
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

/// Build `review_summary.json` (`schema_version: "1.0"`) matching `exporter.py`.
///
/// Cut mode omits top-level `review_mode`; Fill mode includes `"review_mode": "fill"`.
/// Adds non-breaking `metadata.volume_method = "exact_tin_to_tin"`.
#[allow(clippy::too_many_arguments)]
pub fn build_review_summary_json(
    report: &PlanReviewSummaryReport,
    grid: &PlanReviewGrid,
    dz_interval_m: f64,
    dz_min_m: f64,
    dz_max_m: f64,
    eval_boundary: Option<&BoundaryPolygon>,
    input_filenames: &BTreeMap<String, String>,
    extra_warnings: &[String],
) -> Value {
    let is_fill = report.mode == PlanReviewMode::Fill;
    let (generated_at_utc, _) = utc_timestamps_now();
    let eval_bounds = match eval_boundary.and_then(|b| b.aabb()) {
        Some(bb) => [bb.min.x, bb.min.y, bb.max.x, bb.max.y],
        None => [
            grid.extent.min.x,
            grid.extent.min.y,
            grid.extent.max.x,
            grid.extent.max.y,
        ],
    };

    let mut warnings = report.warnings.clone();
    warnings.extend(extra_warnings.iter().cloned());

    let mut meta = serde_json::Map::new();
    meta.insert("week_label".to_string(), json!(report.period_label));
    meta.insert("generated_at_utc".to_string(), json!(generated_at_utc));
    meta.insert(
        "sign_convention".to_string(),
        json!(if is_fill {
            "dZ = Z_target_fill - Z_actual_fill (negative = overfill/red, positive = underfill/blue)"
        } else {
            "dZ = Z_actual - Z_target (negative = overdig/red, positive = underdig/blue)"
        }),
    );
    meta.insert("grid_spacing_m".to_string(), json!(grid.ds));
    meta.insert("tolerance_m".to_string(), json!(report.tolerance_m));
    meta.insert("dz_interval_m".to_string(), json!(dz_interval_m));
    meta.insert("dz_range_m".to_string(), json!([dz_min_m, dz_max_m]));
    meta.insert(
        "eval_bounds".to_string(),
        json!([
            clean_f(eval_bounds[0], 3),
            clean_f(eval_bounds[1], 3),
            clean_f(eval_bounds[2], 3),
            clean_f(eval_bounds[3], 3),
        ]),
    );
    meta.insert(
        "eval_polygon_wkt".to_string(),
        match eval_boundary {
            Some(b) => json!(boundary_to_wkt(b)),
            None => Value::Null,
        },
    );
    meta.insert(
        "new_cleared_area_m2".to_string(),
        clean_f(report.new_cleared_area_m2, 2),
    );
    meta.insert("inputs".to_string(), json!(input_filenames));
    meta.insert("map_image".to_string(), json!("rainbow_contour_map.png"));
    meta.insert("warnings".to_string(), json!(warnings));
    meta.insert("volume_method".to_string(), json!("exact_tin_to_tin"));

    if is_fill {
        meta.insert("review_mode".to_string(), json!("Review Penimbunan"));
        meta.insert(
            "target_rule".to_string(),
            json!("max(Z_topo_prev, Z_design) inside design footprint; Z_topo_prev outside; fill-only"),
        );
    } else {
        meta.insert(
            "merge_rule".to_string(),
            json!(
                "cut_only: min(Z_topo_prev, Z_design) inside design footprint, Z_topo_prev outside"
            ),
        );
    }

    let (tot_in, tot_out) = zone_metrics_pair(&report.totals);
    let elevation_classes: Vec<Value> = report
        .elevation_classes
        .iter()
        .map(|c| {
            json!({
                "label": c.label,
                "dz_low_m": clean_opt_f(c.dz_low, 3),
                "dz_high_m": clean_opt_f(c.dz_high, 3),
                "category": dz_bin_category_str(c.category),
                "area_m2": clean_f(c.area_m2, 2),
                "area_ha": clean_f(c.area_m2 / 10_000.0, 4),
                "volume_bcm": clean_f(c.volume_bcm, 2),
            })
        })
        .collect();

    let per_block: Vec<Value> = report
        .per_block
        .iter()
        .map(|b| {
            let (bi, bo) = zone_metrics_pair(&b.metrics);
            json!({
                "block_name": b.block_name,
                "in_design": bi,
                "out_of_design": bo,
            })
        })
        .collect();

    let hotspots: Vec<Value> = report
        .hotspots
        .iter()
        .map(|h| {
            json!({
                "kind": hotspot_kind_str(h.kind),
                "easting_m": clean_f(h.x, 2),
                "northing_m": clean_f(h.y, 2),
                "dz_m": clean_f(h.dz_m, 3),
                "in_design": h.in_design,
                "block_name": h.block_name,
            })
        })
        .collect();

    let mut payload = serde_json::Map::new();
    payload.insert("schema_version".to_string(), json!("1.0"));
    if is_fill {
        payload.insert("review_mode".to_string(), json!("fill"));
    }
    payload.insert("metadata".to_string(), Value::Object(meta));
    payload.insert(
        "totals".to_string(),
        json!({
            "in_design": tot_in,
            "out_of_design": tot_out,
        }),
    );
    payload.insert(
        "elevation_classes".to_string(),
        Value::Array(elevation_classes),
    );
    payload.insert("per_block".to_string(), Value::Array(per_block));
    payload.insert("hotspots".to_string(), Value::Array(hotspots));
    Value::Object(payload)
}

fn j_f64(val: &Value, key: &str) -> f64 {
    val.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn j_str<'a>(val: &'a Value, key: &str) -> &'a str {
    val.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Render `review_summary.md` with Indonesian number formatting matching `exporter.py`.
pub fn build_review_summary_markdown(payload: &Value) -> String {
    let meta = payload.get("metadata").unwrap_or(&Value::Null);
    let totals = payload.get("totals").unwrap_or(&Value::Null);
    let ind = totals.get("in_design").unwrap_or(&Value::Null);
    let outd = totals.get("out_of_design").unwrap_or(&Value::Null);
    let is_fill = payload.get("review_mode").and_then(Value::as_str) == Some("fill");

    let week_label = j_str(meta, "week_label").trim();
    let grid_spacing = j_f64(meta, "grid_spacing_m");
    let tolerance = j_f64(meta, "tolerance_m");
    let dz_interval = j_f64(meta, "dz_interval_m");
    let new_cleared = j_f64(meta, "new_cleared_area_m2");

    let mut lines: Vec<String> = Vec::new();
    if is_fill {
        let report_title = if week_label
            .to_ascii_lowercase()
            .starts_with("review penimbunan")
        {
            week_label.to_string()
        } else {
            format!("Review Penimbunan | {week_label}")
        };
        lines.extend([
            format!("# {report_title}"),
            String::new(),
            "- **Peta Presentasi:** `rainbow_contour_map.png`".to_string(),
            format!(
                "- **Metode Volume:** `Exact TIN-to-TIN` | **Grid Viewer:** `{grid_spacing} m` | **Toleransi:** `±{tolerance} m` | **Interval ΔZ:** `{dz_interval} m`"
            ),
            format!("- **Aturan Target:** `{}`", j_str(meta, "target_rule")),
            format!("- **Konvensi:** `{}`", j_str(meta, "sign_convention")),
            String::new(),
            "## Ringkasan Penimbunan".to_string(),
            String::new(),
            "| Zona | Metrik | Luas (ha) | Volume (BCM) |".to_string(),
            "|---|---|---:|---:|".to_string(),
            format!(
                "| Dalam Desain | Target Fill | {} | {} |",
                fmt_ha(j_f64(ind, "total_area_m2")),
                fmt_bcm(j_f64(ind, "planned_fill_volume_bcm"))
            ),
            format!(
                "| Dalam Desain | Fill Aktual | {} | {} |",
                fmt_ha(j_f64(ind, "total_area_m2")),
                fmt_bcm(j_f64(ind, "actual_fill_volume_bcm"))
            ),
            format!(
                "| Dalam Desain | Overfill | {} | {} |",
                fmt_ha(j_f64(ind, "overfill_area_m2")),
                fmt_bcm(j_f64(ind, "overfill_volume_bcm"))
            ),
            format!(
                "| Dalam Desain | Underfill | {} | {} |",
                fmt_ha(j_f64(ind, "underfill_area_m2")),
                fmt_bcm(j_f64(ind, "underfill_volume_bcm"))
            ),
            format!(
                "| Dalam Desain | On-Design (Kesesuaian {}) | {} | {} |",
                fmt_pct(j_f64(ind, "compliance_pct")),
                fmt_ha(j_f64(ind, "on_design_area_m2")),
                fmt_bcm(j_f64(ind, "on_design_volume_bcm"))
            ),
            format!(
                "| Luar Desain | Unplanned Fill | {} | {} |",
                fmt_ha(j_f64(outd, "unplanned_fill_area_m2")),
                fmt_bcm(j_f64(outd, "unplanned_fill_volume_bcm"))
            ),
            String::new(),
        ]);

        if new_cleared > 0.0 {
            lines.push(format!(
                "> **Catatan Area Tanpa Baseline:** Terdeteksi area tanpa baseline topo awal seluas **{} ha** (tidak dihitung sebagai fill).",
                fmt_ha(new_cleared)
            ));
            lines.push(String::new());
        }

        if let Some(blocks) = payload.get("per_block").and_then(Value::as_array) {
            if !blocks.is_empty() {
                lines.extend([
                    "## Ringkasan per Blok".to_string(),
                    String::new(),
                    "| Blok | Target Fill | Fill Aktual | Overfill | Underfill | Kesesuaian (%) | Unplanned Fill |".to_string(),
                    "|---|---:|---:|---:|---:|---:|---:|".to_string(),
                ]);
                for b in blocks {
                    let bi = b.get("in_design").unwrap_or(&Value::Null);
                    let bo = b.get("out_of_design").unwrap_or(&Value::Null);
                    lines.push(format!(
                        "| {} | {} | {} | {} | {} | {} | {} |",
                        j_str(b, "block_name"),
                        fmt_bcm(j_f64(bi, "planned_fill_volume_bcm")),
                        fmt_bcm(j_f64(bi, "actual_fill_volume_bcm")),
                        fmt_bcm(j_f64(bi, "overfill_volume_bcm")),
                        fmt_bcm(j_f64(bi, "underfill_volume_bcm")),
                        fmt_pct(j_f64(bi, "compliance_pct")),
                        fmt_bcm(j_f64(bo, "unplanned_fill_volume_bcm")),
                    ));
                }
                lines.push(String::new());
            }
        }

        if let Some(hotspots) = payload.get("hotspots").and_then(Value::as_array) {
            if !hotspots.is_empty() {
                lines.extend([
                    "## Hotspot Deviasi Terbesar".to_string(),
                    String::new(),
                    "| Kategori | ΔZ (m) | Easting | Northing | Zona | Blok |".to_string(),
                    "|---|---:|---:|---:|---|---|".to_string(),
                ]);
                for h in hotspots {
                    let dz = j_f64(h, "dz_m");
                    let sign = if dz > 0.0 { "+" } else { "" };
                    let zone = if h.get("in_design").and_then(Value::as_bool).unwrap_or(false) {
                        "Dalam Desain"
                    } else {
                        "Luar Desain"
                    };
                    let blk = h.get("block_name").and_then(Value::as_str).unwrap_or("-");
                    lines.push(format!(
                        "| {} | {}{} | {} | {} | {} | {} |",
                        j_str(h, "kind").to_ascii_uppercase(),
                        sign,
                        fmt_id_dec(dz, 2),
                        fmt_id_dec(j_f64(h, "easting_m"), 1),
                        fmt_id_dec(j_f64(h, "northing_m"), 1),
                        zone,
                        blk
                    ));
                }
                lines.push(String::new());
            }
        }
    } else {
        lines.extend([
            format!("# Ringkasan Evaluasi Rainbow Contour | {week_label}"),
            String::new(),
            "- **Peta Presentasi:** `rainbow_contour_map.png`".to_string(),
            format!(
                "- **Metode Volume:** `Exact TIN-to-TIN` | **Grid Viewer:** `{grid_spacing} m` | **Toleransi On-Design:** `±{tolerance} m` | **Interval ΔZ:** `{dz_interval} m`"
            ),
            "- **Aturan Merge:** Cut-Only (`min(Topo Awal, Desain)` di dalam desain, `Topo Awal` di luar desain vs `Topo Akhir`)".to_string(),
            String::new(),
            "## 1. Ringkasan Total (Dalam Desain vs Luar Desain)".to_string(),
            String::new(),
            "| Zona | Metrik | Luas (ha) | Volume (BCM) |".to_string(),
            "|---|---|---:|---:|".to_string(),
            format!(
                "| **Dalam Desain** | Rencana Galian (Plan Cut) | {} | {} |",
                fmt_ha(j_f64(ind, "total_area_m2")),
                fmt_bcm(j_f64(ind, "planned_cut_volume_bcm"))
            ),
            format!(
                "| **Dalam Desain** | Aktual Tergali (Actual Cut) | {} | {} |",
                fmt_ha(j_f64(ind, "total_area_m2")),
                fmt_bcm(j_f64(ind, "actual_cut_volume_bcm"))
            ),
            format!(
                "| **Dalam Desain** | Overdig (Merah) | {} | {} |",
                fmt_ha(j_f64(ind, "overdig_area_m2")),
                fmt_bcm(j_f64(ind, "overdig_volume_bcm"))
            ),
            format!(
                "| **Dalam Desain** | Underdig (Biru) | {} | {} |",
                fmt_ha(j_f64(ind, "underdig_area_m2")),
                fmt_bcm(j_f64(ind, "underdig_volume_bcm"))
            ),
            format!(
                "| **Dalam Desain** | On-Design (Compliance **{}**) | {} | {} |",
                fmt_pct(j_f64(ind, "compliance_pct")),
                fmt_ha(j_f64(ind, "on_design_area_m2")),
                fmt_bcm(j_f64(ind, "on_design_volume_bcm"))
            ),
            format!(
                "| **Luar Desain** | Penggalian Luar Rencana (Unplanned Overdig) | {} | {} |",
                fmt_ha(j_f64(outd, "unplanned_overdig_area_m2")),
                fmt_bcm(j_f64(outd, "unplanned_overdig_volume_bcm"))
            ),
            String::new(),
        ]);

        if new_cleared > 0.0 {
            lines.push(format!(
                "> **Catatan Pembukaan Lahan Baru:** Terdeteksi area baru di luar baseline topo awal seluas **{} ha** (tidak dihitung ke volume ΔZ).",
                fmt_ha(new_cleared)
            ));
            lines.push(String::new());
        }

        let mut section_num = 1;
        if let Some(blocks) = payload.get("per_block").and_then(Value::as_array) {
            if !blocks.is_empty() {
                section_num += 1;
                lines.extend([
                    format!("## {section_num}. Evaluasi per Blok Penambangan"),
                    String::new(),
                    "| Blok | Plan Cut (BCM) | Actual Cut (BCM) | In-Design Overdig (BCM) | In-Design Underdig (BCM) | Compliance (%) | Out-of-Design Overdig (BCM) |".to_string(),
                    "|---|---:|---:|---:|---:|---:|---:|".to_string(),
                ]);
                for b in blocks {
                    let bi = b.get("in_design").unwrap_or(&Value::Null);
                    let bo = b.get("out_of_design").unwrap_or(&Value::Null);
                    lines.push(format!(
                        "| **{}** | {} | {} | {} | {} | {} | {} |",
                        j_str(b, "block_name"),
                        fmt_bcm(j_f64(bi, "planned_cut_volume_bcm")),
                        fmt_bcm(j_f64(bi, "actual_cut_volume_bcm")),
                        fmt_bcm(j_f64(bi, "overdig_volume_bcm")),
                        fmt_bcm(j_f64(bi, "underdig_volume_bcm")),
                        fmt_pct(j_f64(bi, "compliance_pct")),
                        fmt_bcm(j_f64(bo, "unplanned_overdig_volume_bcm")),
                    ));
                }
                lines.push(String::new());
            }
        }

        if let Some(hotspots) = payload.get("hotspots").and_then(Value::as_array) {
            if !hotspots.is_empty() {
                section_num += 1;
                lines.extend([
                    format!("## {section_num}. Hotspot Deviasi Terbesar"),
                    String::new(),
                    "| Kategori | ΔZ (m) | Easting (X) | Northing (Y) | Zona | Blok |".to_string(),
                    "|---|---:|---:|---:|---|---|".to_string(),
                ]);
                for h in hotspots {
                    let dz = j_f64(h, "dz_m");
                    let sign = if dz > 0.0 { "+" } else { "" };
                    let zone = if h.get("in_design").and_then(Value::as_bool).unwrap_or(false) {
                        "Dalam Desain"
                    } else {
                        "Luar Desain"
                    };
                    let blk = h.get("block_name").and_then(Value::as_str).unwrap_or("-");
                    lines.push(format!(
                        "| {} | {}{} | {} | {} | {} | {} |",
                        j_str(h, "kind").to_ascii_uppercase(),
                        sign,
                        fmt_id_dec(dz, 2),
                        fmt_id_dec(j_f64(h, "easting_m"), 1),
                        fmt_id_dec(j_f64(h, "northing_m"), 1),
                        zone,
                        blk
                    ));
                }
                lines.push(String::new());
            }
        }
    }

    if let Some(warnings) = meta.get("warnings").and_then(Value::as_array) {
        if !warnings.is_empty() {
            lines.push("## Catatan & Peringatan".to_string());
            lines.push(String::new());
            for w in warnings {
                if let Some(s) = w.as_str() {
                    lines.push(format!("- {s}"));
                }
            }
            lines.push(String::new());
        }
    }

    lines.join("\n")
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Build `block_summary.csv` with exact Cut & Fill column headers matching `exporter.py`.
pub fn build_block_summary_csv(report: &PlanReviewSummaryReport) -> String {
    let mut out = String::new();
    match report.mode {
        PlanReviewMode::Cut => {
            out.push_str(
                "block_name,in_design_area_m2,planned_cut_volume_bcm,actual_cut_volume_bcm,\
                 in_design_overdig_area_m2,in_design_overdig_volume_bcm,\
                 in_design_underdig_area_m2,in_design_underdig_volume_bcm,\
                 in_design_on_design_area_m2,compliance_pct,out_of_design_area_m2,\
                 out_of_design_overdig_area_m2,out_of_design_overdig_volume_bcm,\
                 out_of_design_fill_area_m2,out_of_design_fill_volume_bcm\n",
            );
            for b in &report.per_block {
                if let PlanReviewZoneMetrics::Cut {
                    in_design: bi,
                    out_of_design: bo,
                } = b.metrics
                {
                    out.push_str(&format!(
                        "{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}\n",
                        csv_escape(&b.block_name),
                        round_n(bi.total_area_m2, 2),
                        round_n(bi.planned_cut_volume_bcm, 2),
                        round_n(bi.actual_cut_volume_bcm, 2),
                        round_n(bi.overdig_area_m2, 2),
                        round_n(bi.overdig_volume_bcm, 2),
                        round_n(bi.underdig_area_m2, 2),
                        round_n(bi.underdig_volume_bcm, 2),
                        round_n(bi.on_design_area_m2, 2),
                        round_n(bi.compliance_pct, 2),
                        round_n(bo.total_area_m2, 2),
                        round_n(bo.unplanned_overdig_area_m2, 2),
                        round_n(bo.unplanned_overdig_volume_bcm, 2),
                        round_n(bo.out_of_design_fill_area_m2, 2),
                        round_n(bo.out_of_design_fill_volume_bcm, 2),
                    ));
                }
            }
        }
        PlanReviewMode::Fill => {
            out.push_str(
                "review_mode,block_name,in_design_area_m2,planned_fill_volume_bcm,actual_fill_volume_bcm,\
                 in_design_overfill_area_m2,in_design_overfill_volume_bcm,\
                 in_design_underfill_area_m2,in_design_underfill_volume_bcm,\
                 in_design_on_design_area_m2,compliance_pct,out_of_design_area_m2,\
                 unplanned_fill_area_m2,unplanned_fill_volume_bcm\n",
            );
            for b in &report.per_block {
                if let PlanReviewZoneMetrics::Fill {
                    in_design: bi,
                    out_of_design: bo,
                } = b.metrics
                {
                    out.push_str(&format!(
                        "fill,{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}\n",
                        csv_escape(&b.block_name),
                        round_n(bi.total_area_m2, 2),
                        round_n(bi.planned_fill_volume_bcm, 2),
                        round_n(bi.actual_fill_volume_bcm, 2),
                        round_n(bi.overfill_area_m2, 2),
                        round_n(bi.overfill_volume_bcm, 2),
                        round_n(bi.underfill_area_m2, 2),
                        round_n(bi.underfill_volume_bcm, 2),
                        round_n(bi.on_design_area_m2, 2),
                        round_n(bi.compliance_pct, 2),
                        round_n(bo.total_area_m2, 2),
                        round_n(bo.unplanned_fill_area_m2, 2),
                        round_n(bo.unplanned_fill_volume_bcm, 2),
                    ));
                }
            }
        }
    }
    out
}

fn pack_bundle_zip(
    map_png: &[u8],
    summary_json: &[u8],
    summary_md: &[u8],
    block_csv: &[u8],
    viewer_json: Option<&[u8]>,
) -> Result<Vec<u8>, IoError> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zf = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zf.start_file("rainbow_contour_map.png", opts)
            .map_err(|e| IoError::InvalidConfig(format!("ZIP start_file error: {e}")))?;
        zf.write_all(map_png)?;

        zf.start_file("review_summary.json", opts)
            .map_err(|e| IoError::InvalidConfig(format!("ZIP start_file error: {e}")))?;
        zf.write_all(summary_json)?;

        zf.start_file("review_summary.md", opts)
            .map_err(|e| IoError::InvalidConfig(format!("ZIP start_file error: {e}")))?;
        zf.write_all(summary_md)?;

        zf.start_file("block_summary.csv", opts)
            .map_err(|e| IoError::InvalidConfig(format!("ZIP start_file error: {e}")))?;
        zf.write_all(block_csv)?;

        if let Some(vj) = viewer_json {
            zf.start_file("viewer_payload.json", opts)
                .map_err(|e| IoError::InvalidConfig(format!("ZIP start_file error: {e}")))?;
            zf.write_all(vj)?;
        }

        zf.finish()
            .map_err(|e| IoError::InvalidConfig(format!("ZIP finish error: {e}")))?;
    }
    Ok(cursor.into_inner())
}

/// Default stroke color for auto-extracted pit design breaklines (`Garis Desain`).
pub const DEFAULT_DESIGN_LINE_COLOR_HEX: &str = "#1D4ED8";

#[inline]
fn rgba_f32_to_hex(rgba: [f32; 4]) -> String {
    let r = (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Extract 2D pit design lines from raw CAD data while preserving per-entity and per-layer colors.
pub fn extract_colored_design_lines_from_raw(
    raw: &RawImportData,
    fallback_color_hex: &str,
    use_entity_styles: bool,
) -> Vec<(Vec<[f64; 2]>, String)> {
    let mut out = Vec::new();
    for (idx, poly) in raw.strings.polylines.iter().enumerate() {
        if poly.vertices.len() < 2 {
            continue;
        }
        let mut pts: Vec<[f64; 2]> = poly
            .vertices
            .iter()
            .filter(|v| v.x.is_finite() && v.y.is_finite())
            .map(|v| [v.x, v.y])
            .collect();
        if poly.closed && pts.len() >= 3 {
            if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
                if (first[0] - last[0]).abs() > 1e-9 || (first[1] - last[1]).abs() > 1e-9 {
                    pts.push(first);
                }
            }
        }
        if pts.len() < 2 {
            continue;
        }

        let entity_color = if use_entity_styles {
            raw.polyline_styles
                .get(idx)
                .and_then(|s| s.as_ref())
                .and_then(|s| s.color)
        } else {
            None
        };
        let layer_color = raw.layer_styles.get(&poly.layer).and_then(|ls| ls.color);
        let color_hex = entity_color
            .or(layer_color)
            .map(rgba_f32_to_hex)
            .unwrap_or_else(|| fallback_color_hex.to_string());
        out.push((pts, color_hex));
    }
    out
}

#[inline]
fn aabb_overlaps_extent(min_x: f64, min_y: f64, max_x: f64, max_y: f64, ext: [f64; 4]) -> bool {
    max_x >= ext[0] && min_x <= ext[2] && max_y >= ext[1] && min_y <= ext[3]
}

/// Extract closed 2D boundary rings from a `TinMesh` (edges belonging to exactly 1 triangle).
/// Whole rings are filtered against `clip_extent` (if provided) so closed rings are never broken.
fn extract_tin_boundary_rings_2d(
    tin: &TinMesh,
    clip_extent: Option<[f64; 4]>,
) -> Vec<Vec<[f64; 2]>> {
    if tin.triangles.is_empty() || tin.vertices.len() < 3 {
        return Vec::new();
    }

    let mut edge_counts: HashMap<[u32; 2], u32> = HashMap::with_capacity(tin.triangles.len() * 2);
    for &[a, b, c] in &tin.triangles {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if u == v {
                continue;
            }
            let key = if u <= v { [u, v] } else { [v, u] };
            *edge_counts.entry(key).or_insert(0) += 1;
        }
    }

    let mut outgoing: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &[a, b, c] in &tin.triangles {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if u == v {
                continue;
            }
            let key = if u <= v { [u, v] } else { [v, u] };
            if edge_counts.get(&key).copied() == Some(1) {
                outgoing.entry(u).or_default().push(v);
            }
        }
    }
    for nexts in outgoing.values_mut() {
        nexts.sort_unstable();
    }

    let mut rings: Vec<Vec<[f64; 2]>> = Vec::new();
    while let Some(start) = outgoing
        .iter()
        .find_map(|(&k, v)| if !v.is_empty() { Some(k) } else { None })
    {
        let mut chain_idx: Vec<u32> = vec![start];
        let mut curr = start;
        let max_steps = edge_counts.len() + 2;
        for _ in 0..max_steps {
            let next = outgoing.get_mut(&curr).and_then(|v| {
                if v.is_empty() {
                    None
                } else {
                    Some(v.remove(0))
                }
            });
            let Some(nxt) = next else {
                break;
            };
            if nxt == start {
                break;
            }
            chain_idx.push(nxt);
            curr = nxt;
        }

        if chain_idx.len() < 3 {
            continue;
        }

        let mut ring: Vec<[f64; 2]> = Vec::with_capacity(chain_idx.len());
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for idx in chain_idx {
            if let Some(&v) = tin.vertices.get(idx as usize) {
                if v[0].is_finite() && v[1].is_finite() {
                    min_x = min_x.min(v[0]);
                    min_y = min_y.min(v[1]);
                    max_x = max_x.max(v[0]);
                    max_y = max_y.max(v[1]);
                    ring.push([v[0], v[1]]);
                }
            }
        }

        if ring.len() >= 3
            && clip_extent.is_none_or(|ext| aabb_overlaps_extent(min_x, min_y, max_x, max_y, ext))
        {
            rings.push(ring);
        }
    }

    rings
}

/// Chain `TinMesh::breakline_edges` into contiguous 2D polylines (`Garis Desain`),
/// optionally filtered to edges overlapping `clip_extent`.
fn extract_tin_breakline_polylines_2d(
    tin: &TinMesh,
    clip_extent: Option<[f64; 4]>,
    color_hex: &str,
) -> Vec<(Vec<[f64; 2]>, String)> {
    if tin.breakline_edges.is_empty() || tin.vertices.len() < 2 {
        return Vec::new();
    }

    let mut filtered_edges: Vec<[u32; 2]> = Vec::new();
    for &[u, v] in &tin.breakline_edges {
        if u == v {
            continue;
        }
        let (Some(&a), Some(&b)) = (tin.vertices.get(u as usize), tin.vertices.get(v as usize))
        else {
            continue;
        };
        if !a[0].is_finite() || !a[1].is_finite() || !b[0].is_finite() || !b[1].is_finite() {
            continue;
        }
        if let Some(ext) = clip_extent {
            let min_x = a[0].min(b[0]);
            let max_x = a[0].max(b[0]);
            let min_y = a[1].min(b[1]);
            let max_y = a[1].max(b[1]);
            if !aabb_overlaps_extent(min_x, min_y, max_x, max_y, ext) {
                continue;
            }
        }
        filtered_edges.push([u, v]);
    }
    if filtered_edges.is_empty() {
        return Vec::new();
    }

    let mut adj: BTreeMap<u32, Vec<(u32, usize)>> = BTreeMap::new();
    for (edge_idx, &[u, v]) in filtered_edges.iter().enumerate() {
        adj.entry(u).or_default().push((v, edge_idx));
        adj.entry(v).or_default().push((u, edge_idx));
    }

    let mut used = vec![false; filtered_edges.len()];
    let mut out: Vec<(Vec<[f64; 2]>, String)> = Vec::new();

    let trace_from = |start: u32,
                      adj: &BTreeMap<u32, Vec<(u32, usize)>>,
                      used: &mut [bool],
                      tin: &TinMesh,
                      out: &mut Vec<(Vec<[f64; 2]>, String)>| {
        let Some(neighbors) = adj.get(&start) else {
            return;
        };
        for &(first_next, first_edge) in neighbors {
            if used[first_edge] {
                continue;
            }
            used[first_edge] = true;
            let mut chain: Vec<u32> = vec![start, first_next];
            let mut curr = first_next;
            while curr != start {
                let Some(nexts) = adj.get(&curr) else {
                    break;
                };
                if let Some(&(nxt, eidx)) = nexts.iter().find(|&&(_, ei)| !used[ei]) {
                    used[eidx] = true;
                    chain.push(nxt);
                    curr = nxt;
                } else {
                    break;
                }
            }
            let pts: Vec<[f64; 2]> = chain
                .into_iter()
                .filter_map(|idx| tin.vertices.get(idx as usize).map(|v| [v[0], v[1]]))
                .collect();
            if pts.len() >= 2 {
                out.push((pts, color_hex.to_string()));
            }
        }
    };

    // Pass 1: trace open strings & junctions (degree != 2) first.
    let non_deg2: Vec<u32> = adj
        .iter()
        .filter_map(|(&v, ns)| if ns.len() != 2 { Some(v) } else { None })
        .collect();
    for v in non_deg2 {
        trace_from(v, &adj, &mut used, tin, &mut out);
    }

    // Pass 2: trace remaining closed breakline loops (all degree == 2).
    let all_verts: Vec<u32> = adj.keys().copied().collect();
    for v in all_verts {
        trace_from(v, &adj, &mut used, tin, &mut out);
    }

    out
}

/// Export a 4-file Report ZIP or 5-file Havvr Viewer ZIP (`<= 10 MB` adaptive budget).
pub fn export_plan_review_zip(
    input: &PlanReviewExportInput<'_>,
    out_zip: &Path,
) -> Result<PlanReviewExportResult, IoError> {
    let extent = compute_auto_grid_extent(
        input.topo_prev,
        input.design,
        input.topo_actual,
        input.eval_boundary,
    )
    .map_err(|e| IoError::InvalidConfig(format!("failed to compute grid extent: {e}")))?;

    let initial_ds = initial_auto_spacing(extent);
    let mut ds_ladder: Vec<f64> = AUTO_GRID_SPACINGS
        .iter()
        .copied()
        .filter(|&s| s >= initial_ds - 1e-9)
        .collect();
    if ds_ladder.is_empty() {
        ds_ladder.push(initial_ds);
    }

    let bins = build_dz_bins(
        input.report.mode,
        input.dz_min_m,
        input.dz_max_m,
        input.dz_interval_m,
        input.report.tolerance_m,
    );
    let block_csv_str = build_block_summary_csv(input.report);
    let block_csv_bytes = block_csv_str.as_bytes();

    // Sample initial grid for presentation map (always rendered at finest auto-spacing).
    let mut current_grid = sample_plan_review_grid(
        input.topo_prev,
        input.design,
        input.topo_actual,
        input.report.mode,
        extent,
        ds_ladder[0],
    )
    .map_err(|e| IoError::InvalidConfig(format!("failed to sample plan review grid: {e}")))?;

    let extent_arr = [extent.min.x, extent.min.y, extent.max.x, extent.max.y];
    let auto_design_boundary_rings =
        if input.show_design_boundary && input.design_boundary_rings.is_empty() {
            extract_tin_boundary_rings_2d(input.design, Some(extent_arr))
        } else {
            Vec::new()
        };
    let effective_design_boundary_rings: &[Vec<[f64; 2]>] =
        if input.design_boundary_rings.is_empty() {
            &auto_design_boundary_rings
        } else {
            input.design_boundary_rings
        };

    let auto_design_lines = if input.show_design_lines && input.design_lines.is_empty() {
        extract_tin_breakline_polylines_2d(
            input.design,
            Some(extent_arr),
            DEFAULT_DESIGN_LINE_COLOR_HEX,
        )
    } else {
        Vec::new()
    };
    let effective_design_lines: &[(Vec<[f64; 2]>, String)] = if input.design_lines.is_empty() {
        &auto_design_lines
    } else {
        input.design_lines
    };

    let map_opts = PlanMapRenderOptions {
        show_topo_contours: input.show_topo_contours,
        contour_minor_interval_m: input.contour_minor_interval_m,
        contour_major_interval_m: input.contour_major_interval_m,
        show_design_boundary: input.show_design_boundary,
        show_design_lines: input.show_design_lines,
        show_blocks: input.show_blocks,
        show_block_labels: input.show_block_labels,
        show_kpi_box: input.show_kpi_box,
        design_boundary_rings: effective_design_boundary_rings,
        design_lines: effective_design_lines,
        eval_boundary: input.eval_boundary,
        master_blocks: input.master_blocks,
        custom_overlays: input.custom_overlays,
    };
    let map_png_bytes = render_presentation_map_png(
        input.report,
        &current_grid,
        &bins,
        input.dz_interval_m,
        &map_opts,
    )?;

    if !input.include_viewer {
        let summary_val = build_review_summary_json(
            input.report,
            &current_grid,
            input.dz_interval_m,
            input.dz_min_m,
            input.dz_max_m,
            input.eval_boundary,
            &input.input_filenames,
            &[],
        );
        let summary_json_bytes = serde_json::to_vec_pretty(&summary_val).map_err(|e| {
            IoError::InvalidConfig(format!("failed to serialize review_summary.json: {e}"))
        })?;
        let summary_md_str = build_review_summary_markdown(&summary_val);
        let zip_bytes = pack_bundle_zip(
            &map_png_bytes,
            &summary_json_bytes,
            summary_md_str.as_bytes(),
            block_csv_bytes,
            None,
        )?;
        write_bytes_atomic_sibling(out_zip, &zip_bytes)?;
        return Ok(PlanReviewExportResult {
            zip_path: out_zip.to_path_buf(),
            zip_size_bytes: zip_bytes.len(),
            effective_grid_spacing_m: current_grid.ds,
            raster_max_px: 0,
            included_viewer: false,
            included_tin: false,
            included_gps: false,
            warnings: input.report.warnings.clone(),
        });
    }

    // Adaptive ZIP size budgeter for 5-file Havvr Viewer bundle (<= 10 MB hard limit).
    let target_bytes = input
        .target_zip_bytes
        .unwrap_or(ZIP_BUDGET_TARGET_BYTES)
        .min(ZIP_BUDGET_HARD_MAX_BYTES);

    // Build deterministic degradation schedule:
    // Stage 1: step up ds through ds_ladder at max_px = 1600, include_tin = true
    // Stage 2: lower max_px (1200 -> 960) at coarsest ds, include_tin = true
    // Stage 3: omit tin (include_tin = false) at coarsest ds, max_px = 960 -> 640
    let mut attempts: Vec<(f64, u32, bool)> = Vec::new();
    for &ds in &ds_ladder {
        attempts.push((ds, VIEWER_PLAN_PNG_MAX_PX, true));
    }
    let coarsest_ds = *ds_ladder.last().unwrap_or(&initial_ds);
    attempts.push((coarsest_ds, 1200, true));
    attempts.push((coarsest_ds, 960, true));
    attempts.push((coarsest_ds, 960, false));
    attempts.push((coarsest_ds * 2.0, 640, false));

    let mut chosen_zip: Option<Vec<u8>> = None;
    let mut chosen_ds = current_grid.ds;
    let mut chosen_max_px = VIEWER_PLAN_PNG_MAX_PX;
    let mut chosen_tin = true;
    let mut chosen_warnings: Vec<String> = Vec::new();

    for (ds, max_px, include_tin) in attempts {
        if (current_grid.ds - ds).abs() > 1e-9 {
            current_grid = sample_plan_review_grid(
                input.topo_prev,
                input.design,
                input.topo_actual,
                input.report.mode,
                extent,
                ds,
            )
            .map_err(|e| {
                IoError::InvalidConfig(format!(
                    "failed to resample plan review grid at ds={ds}: {e}"
                ))
            })?;
        }

        let mut extra_warnings = Vec::new();
        if !include_tin {
            extra_warnings.push(
                "3D TIN mesh (tin-u16-zlib-v1) omitted to keep Havvr Viewer ZIP within the 10 MB size budget."
                    .to_string(),
            );
        }

        let summary_val = build_review_summary_json(
            input.report,
            &current_grid,
            input.dz_interval_m,
            input.dz_min_m,
            input.dz_max_m,
            input.eval_boundary,
            &input.input_filenames,
            &extra_warnings,
        );
        let summary_json_bytes = serde_json::to_vec_pretty(&summary_val).map_err(|e| {
            IoError::InvalidConfig(format!("failed to serialize review_summary.json: {e}"))
        })?;
        let summary_md_str = build_review_summary_markdown(&summary_val);

        let viewer_input = ViewerPayloadInput {
            report: input.report,
            grid: &current_grid,
            bins: &bins,
            show_topo_contours: input.show_topo_contours,
            contour_minor_interval_m: input.contour_minor_interval_m,
            contour_major_interval_m: input.contour_major_interval_m,
            show_design_boundary: input.show_design_boundary,
            show_design_lines: input.show_design_lines,
            show_blocks: input.show_blocks,
            design_boundary_rings: effective_design_boundary_rings,
            design_lines: effective_design_lines,
            eval_boundary: input.eval_boundary,
            master_blocks: input.master_blocks,
            custom_overlays: input.custom_overlays,
            section_tins: if include_tin {
                Some((input.topo_prev, input.design, input.topo_actual))
            } else {
                None
            },
            extra_section_surfaces: input.extra_section_surfaces,
            geo_ref: input.geo_ref,
            plan_png_max_px: max_px,
        };
        let viewer_val = build_viewer_payload(&viewer_input)?;
        let viewer_json_bytes = serde_json::to_vec(&viewer_val).map_err(|e| {
            IoError::InvalidConfig(format!("failed to serialize viewer_payload.json: {e}"))
        })?;

        let zip_bytes = pack_bundle_zip(
            &map_png_bytes,
            &summary_json_bytes,
            summary_md_str.as_bytes(),
            block_csv_bytes,
            Some(&viewer_json_bytes),
        )?;

        let size = zip_bytes.len();
        chosen_ds = ds;
        chosen_max_px = max_px;
        chosen_tin = include_tin;
        chosen_warnings = input.report.warnings.clone();
        chosen_warnings.extend(extra_warnings);
        chosen_zip = Some(zip_bytes);

        if size <= target_bytes {
            break;
        }
    }

    let final_zip = chosen_zip.ok_or_else(|| {
        IoError::InvalidConfig("failed to build Havvr Viewer ZIP bundle".to_string())
    })?;
    if final_zip.len() > ZIP_BUDGET_HARD_MAX_BYTES {
        return Err(IoError::InvalidConfig(format!(
            "Havvr Viewer ZIP size ({} bytes) exceeds 10 MB hard budget ({} bytes)",
            final_zip.len(),
            ZIP_BUDGET_HARD_MAX_BYTES
        )));
    }

    write_bytes_atomic_sibling(out_zip, &final_zip)?;
    Ok(PlanReviewExportResult {
        zip_path: out_zip.to_path_buf(),
        zip_size_bytes: final_zip.len(),
        effective_grid_spacing_m: chosen_ds,
        raster_max_px: chosen_max_px,
        included_viewer: true,
        included_tin: chosen_tin,
        included_gps: input.geo_ref.is_some(),
        warnings: chosen_warnings,
    })
}
