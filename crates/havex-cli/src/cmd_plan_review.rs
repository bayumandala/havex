use crate::cmd_inspect::{load_input, AsciiOverrideArgs, InputFormat};
use crate::cmd_volume::load_surface_tin_with_diagnostics;
use clap::{Args, ValueEnum};
use havex_domain::{
    CustomOverlaySpec, EdgeLengthMode, GeoRefCalibration, OverlayDashStyle,
    PlanReviewSummaryReport, PlanReviewZoneMetrics, SanitizeConfig,
};
use havex_geom::{compute_plan_review, BoundaryFeature, PlanReviewMode, PlanReviewOptions};
use havex_io::{
    apply_gps_zip_suffix, default_gps_presets_path, export_plan_review_zip,
    extract_boundary_features_with_mode, load_gps_presets, BoundaryHoleMode, PlanReviewExportInput,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum PlanReviewModeArg {
    Cut,
    Fill,
}

impl From<PlanReviewModeArg> for PlanReviewMode {
    fn from(value: PlanReviewModeArg) -> Self {
        match value {
            PlanReviewModeArg::Cut => Self::Cut,
            PlanReviewModeArg::Fill => Self::Fill,
        }
    }
}

#[derive(Debug, Args)]
pub struct PlanReviewArgs {
    /// Review mode: `cut` (Cut-Only excavation) or `fill` (Fill-Only embankment/dumping).
    #[arg(long, value_enum, default_value_t = PlanReviewModeArg::Cut)]
    pub mode: PlanReviewModeArg,
    /// Baseline surface file path (`Topo Awal`: DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub topo_prev: PathBuf,
    /// Target design surface file path (`Desain`: DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub design: PathBuf,
    /// Actual surveyed surface file path (`Topo Akhir`: DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub topo_actual: PathBuf,
    /// Optional master block boundaries file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub blocks: Option<PathBuf>,
    /// Repeatable custom 2D vector overlay formatted as `"Name:path:#HEX:dash"`
    /// where `dash` is `solid`, `dashed`, `dotted`, or `dashdot`.
    #[arg(long = "overlay")]
    pub overlays: Vec<String>,
    /// On-Design vertical tolerance in meters (`±tolerance`).
    #[arg(long, default_value_t = 0.5)]
    pub tolerance: f64,
    /// ΔZ elevation class interval in meters.
    #[arg(long, default_value_t = 1.0)]
    pub dz_interval: f64,
    /// Minimum ΔZ class bound in meters.
    #[arg(long, default_value_t = -5.0, allow_hyphen_values = true)]
    pub dz_min: f64,
    /// Maximum ΔZ class bound in meters.
    #[arg(long, default_value_t = 5.0, allow_hyphen_values = true)]
    pub dz_max: f64,
    /// Period / week label shown in reports and map header.
    #[arg(long, default_value = "Plan Review")]
    pub week_label: String,
    /// Include `viewer_payload.json` (`rc-viewer/2`) for Havvr Android Viewer (5-file ZIP).
    #[arg(long)]
    pub include_viewer: bool,
    /// Optional named GPS calibration preset to embed as `geo_ref` (auto-suffixes `_gps.zip`).
    #[arg(long)]
    pub gps_preset: Option<String>,
    /// Optional override path to `gps_presets.json` (defaults to `%LOCALAPPDATA%\Havex\gps_presets.json`).
    #[arg(long)]
    pub gps_presets_path: Option<PathBuf>,
    /// Optional output path for the exported `.zip` bundle.
    #[arg(long)]
    pub out_zip: Option<PathBuf>,
    /// Print summary result as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedOverlayArg {
    name: String,
    path: PathBuf,
    color_hex: String,
    dash: OverlayDashStyle,
}

fn parse_dash_style(raw: &str) -> Result<OverlayDashStyle, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "solid" | "-" => Ok(OverlayDashStyle::Solid),
        "dashed" | "--" => Ok(OverlayDashStyle::Dashed),
        "dotted" | ":" => Ok(OverlayDashStyle::Dotted),
        "dashdot" | "-." => Ok(OverlayDashStyle::DashDot),
        other => Err(format!(
            "invalid overlay dash style '{other}' (expected solid, dashed, dotted, or dashdot)"
        )),
    }
}

/// Parse `"Name:path:#HEX:dash"` safely even when `path` contains a Windows drive letter (`C:\...`).
fn parse_overlay_arg(spec: &str) -> Result<ParsedOverlayArg, String> {
    let (name, rest) = spec.split_once(':').ok_or_else(|| {
        format!("invalid --overlay '{spec}': expected format \"Name:path:#HEX:dash\"")
    })?;
    if name.trim().is_empty() {
        return Err(format!("invalid --overlay '{spec}': name cannot be empty"));
    }

    let (rest_before_dash, dash_str) = rest.rsplit_once(':').ok_or_else(|| {
        format!("invalid --overlay '{spec}': missing dash style (expected \"Name:path:#HEX:dash\")")
    })?;
    let (path_str, color_str) = rest_before_dash.rsplit_once(':').ok_or_else(|| {
        format!("invalid --overlay '{spec}': missing color hex (expected \"Name:path:#HEX:dash\")")
    })?;

    if path_str.trim().is_empty() {
        return Err(format!("invalid --overlay '{spec}': path cannot be empty"));
    }
    let color = color_str.trim();
    if !color.starts_with('#') || color.len() != 7 {
        return Err(format!(
            "invalid --overlay '{spec}': color must be #RRGGBB, got '{color}'"
        ));
    }
    let dash = parse_dash_style(dash_str)?;

    Ok(ParsedOverlayArg {
        name: name.trim().to_string(),
        path: PathBuf::from(path_str.trim()),
        color_hex: color.to_ascii_uppercase(),
        dash,
    })
}

fn load_custom_overlay(parsed: &ParsedOverlayArg) -> Result<CustomOverlaySpec, String> {
    let (raw, _rep) = load_input(
        &parsed.path,
        InputFormat::Auto,
        0.05,
        &AsciiOverrideArgs::default(),
    )
    .map_err(|e| {
        format!(
            "failed to read overlay '{}' ({}): {e}",
            parsed.name,
            parsed.path.display()
        )
    })?;

    let mut paths: Vec<Vec<[f64; 2]>> = Vec::new();
    for poly in &raw.strings.polylines {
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
        if pts.len() >= 2 {
            paths.push(pts);
        }
    }
    Ok(CustomOverlaySpec {
        name: parsed.name.clone(),
        color_hex: parsed.color_hex.clone(),
        dash: parsed.dash,
        paths,
    })
}

fn load_blocks(path: &Path) -> Result<Vec<BoundaryFeature>, String> {
    let (raw, _rep) = load_input(path, InputFormat::Auto, 0.05, &AsciiOverrideArgs::default())
        .map_err(|e| format!("failed to read blocks '{}': {e}", path.display()))?;
    extract_boundary_features_with_mode(&raw, None, 0.001, BoundaryHoleMode::Independent).map_err(
        |e| {
            format!(
                "failed to extract block boundaries '{}': {e}",
                path.display()
            )
        },
    )
}

pub fn run_plan_review(args: &PlanReviewArgs) -> Result<(), String> {
    let start = Instant::now();
    let mode: PlanReviewMode = args.mode.into();
    let sanitize_cfg = SanitizeConfig::default();

    let (topo_prev, _) = load_surface_tin_with_diagnostics(
        &args.topo_prev,
        &[],
        false,
        &sanitize_cfg,
        None,
        EdgeLengthMode::Plan2D,
        false,
    )
    .map_err(|e| format!("topo-prev surface error: {e}"))?;

    let (design, _) = load_surface_tin_with_diagnostics(
        &args.design,
        &[],
        false,
        &sanitize_cfg,
        None,
        EdgeLengthMode::Plan2D,
        false,
    )
    .map_err(|e| format!("design surface error: {e}"))?;

    let (topo_actual, _) = load_surface_tin_with_diagnostics(
        &args.topo_actual,
        &[],
        false,
        &sanitize_cfg,
        None,
        EdgeLengthMode::Plan2D,
        false,
    )
    .map_err(|e| format!("topo-actual surface error: {e}"))?;

    let master_blocks = match &args.blocks {
        Some(p) => load_blocks(p)?,
        None => Vec::new(),
    };

    let mut custom_overlays = Vec::with_capacity(args.overlays.len());
    for raw_ov in &args.overlays {
        let parsed = parse_overlay_arg(raw_ov)?;
        custom_overlays.push(load_custom_overlay(&parsed)?);
    }

    let geo_ref: Option<GeoRefCalibration> = match &args.gps_preset {
        Some(preset_name) => {
            let presets_path = args
                .gps_presets_path
                .clone()
                .unwrap_or_else(default_gps_presets_path);
            let store = load_gps_presets(&presets_path).map_err(|e| {
                format!(
                    "failed to load GPS presets '{}': {e}",
                    presets_path.display()
                )
            })?;
            let entry = store.get(preset_name).ok_or_else(|| {
                format!(
                    "GPS preset '{}' not found in '{}'",
                    preset_name,
                    presets_path.display()
                )
            })?;
            Some(entry.calibration.clone())
        }
        None => None,
    };

    let options = PlanReviewOptions {
        mode,
        tolerance_m: args.tolerance,
        dz_interval_m: args.dz_interval,
        dz_min_m: args.dz_min,
        dz_max_m: args.dz_max,
        max_hotspots_per_kind: 5,
        hotspot_min_sep_m: 15.0,
        eval_boundary: None,
        blocks: &master_blocks,
    };

    let geom_result = compute_plan_review(&topo_prev, &design, &topo_actual, &options)
        .map_err(|e| format!("plan review computation failed: {e}"))?;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let report =
        PlanReviewSummaryReport::from_geom_result(&args.week_label, geom_result, elapsed_ms);

    let export_result = if let Some(out_zip_raw) = &args.out_zip {
        let target_zip = apply_gps_zip_suffix(out_zip_raw, geo_ref.is_some());
        let mut input_filenames = BTreeMap::new();
        input_filenames.insert(
            "topo_prev".to_string(),
            args.topo_prev.display().to_string(),
        );
        input_filenames.insert("design".to_string(), args.design.display().to_string());
        input_filenames.insert(
            "topo_actual".to_string(),
            args.topo_actual.display().to_string(),
        );
        if let Some(b) = &args.blocks {
            input_filenames.insert("blocks".to_string(), b.display().to_string());
        }

        let design_lines: Vec<(Vec<[f64; 2]>, String)> = load_input(
            &args.design,
            InputFormat::Auto,
            0.05,
            &AsciiOverrideArgs::default(),
        )
        .map(|(raw, _)| {
            havex_io::extract_colored_design_lines_from_raw(
                &raw,
                havex_io::DEFAULT_DESIGN_LINE_COLOR_HEX,
                true,
            )
        })
        .unwrap_or_default();

        let export_input = PlanReviewExportInput {
            report: &report,
            topo_prev: &topo_prev,
            design: &design,
            topo_actual: &topo_actual,
            dz_interval_m: args.dz_interval,
            dz_min_m: args.dz_min,
            dz_max_m: args.dz_max,
            show_topo_contours: true,
            contour_minor_interval_m: 1.0,
            contour_major_interval_m: 5.0,
            show_design_boundary: true,
            show_design_lines: true,
            show_blocks: !master_blocks.is_empty(),
            show_block_labels: true,
            show_kpi_box: true,
            design_boundary_rings: &[],
            design_lines: &design_lines,
            eval_boundary: None,
            master_blocks: &master_blocks,
            custom_overlays: &custom_overlays,
            extra_section_surfaces: &[],
            input_filenames,
            include_viewer: args.include_viewer,
            geo_ref: geo_ref.as_ref(),
            target_zip_bytes: None,
        };
        let res = export_plan_review_zip(&export_input, &target_zip)
            .map_err(|e| format!("failed to export plan review ZIP: {e}"))?;
        Some(res)
    } else {
        None
    };

    if args.json {
        let out_val = serde_json::json!({
            "report": report,
            "export": export_result.as_ref().map(|r| serde_json::json!({
                "zip_path": r.zip_path.display().to_string(),
                "zip_size_bytes": r.zip_size_bytes,
                "effective_grid_spacing_m": r.effective_grid_spacing_m,
                "raster_max_px": r.raster_max_px,
                "included_viewer": r.included_viewer,
                "included_tin": r.included_tin,
                "included_gps": r.included_gps,
                "warnings": r.warnings,
            })),
        });
        let s = serde_json::to_string_pretty(&out_val)
            .map_err(|e| format!("failed to serialize plan review JSON: {e}"))?;
        println!("{s}");
    } else {
        println!(
            "Plan Review ({:?}) — {} (Exact TIN-to-TIN, tol=±{:.2} m)",
            report.mode, report.period_label, report.tolerance_m
        );
        match report.totals {
            PlanReviewZoneMetrics::Cut {
                in_design: ind,
                out_of_design: outd,
            } => {
                println!(
                    "  In-Design:  plan={:.2} BCM  actual={:.2} BCM  overdig={:.2} BCM  underdig={:.2} BCM  compliance={:.1}%",
                    ind.planned_cut_volume_bcm,
                    ind.actual_cut_volume_bcm,
                    ind.overdig_volume_bcm,
                    ind.underdig_volume_bcm,
                    ind.compliance_pct
                );
                println!(
                    "  Out-Design: unplanned_overdig={:.2} BCM ({:.2} m^2)",
                    outd.unplanned_overdig_volume_bcm, outd.unplanned_overdig_area_m2
                );
            }
            PlanReviewZoneMetrics::Fill {
                in_design: ind,
                out_of_design: outd,
            } => {
                println!(
                    "  In-Design:  plan={:.2} BCM  actual={:.2} BCM  overfill={:.2} BCM  underfill={:.2} BCM  compliance={:.1}%",
                    ind.planned_fill_volume_bcm,
                    ind.actual_fill_volume_bcm,
                    ind.overfill_volume_bcm,
                    ind.underfill_volume_bcm,
                    ind.compliance_pct
                );
                println!(
                    "  Out-Design: unplanned_fill={:.2} BCM ({:.2} m^2)",
                    outd.unplanned_fill_volume_bcm, outd.unplanned_fill_area_m2
                );
            }
        }
        println!("  Duration:   {:.2} ms", report.elapsed_ms);
        if let Some(res) = export_result {
            println!(
                "  Export ZIP: {} ({} bytes, ds={} m, viewer={}, tin={}, gps={})",
                res.zip_path.display(),
                res.zip_size_bytes,
                res.effective_grid_spacing_m,
                res.included_viewer,
                res.included_tin,
                res.included_gps
            );
        }
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parse_overlay_arg_supports_unix_and_windows_paths() {
        let unix = parse_overlay_arg("Batas LOM:/tmp/lom.dxf:#111827:dashed").unwrap();
        assert_eq!(unix.name, "Batas LOM");
        assert_eq!(unix.path, PathBuf::from("/tmp/lom.dxf"));
        assert_eq!(unix.color_hex, "#111827");
        assert_eq!(unix.dash, OverlayDashStyle::Dashed);

        let win = parse_overlay_arg(r"Jalan:E:\mine\road.dxf:#ff00aa:dashdot").unwrap();
        assert_eq!(win.name, "Jalan");
        assert_eq!(win.path, PathBuf::from(r"E:\mine\road.dxf"));
        assert_eq!(win.color_hex, "#FF00AA");
        assert_eq!(win.dash, OverlayDashStyle::DashDot);
    }
}
