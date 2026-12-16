use crate::cmd_inspect::ZRuleArg;
use crate::cmd_tin::EdgeModeArg;
use crate::cmd_volume::{load_selected_boundaries, load_surface_tin_with_diagnostics};
use clap::Args;
use havex_domain::{ContourConfig, ContourRecipe, ContourSummary, SanitizeConfig};
use havex_geom::{
    clip_tin_to_boundaries, extract_contours, pick_vertical, raycast_all, raycast_nearest,
    ContourOptions, FlatBvh, Ray3D, RaycastHit, Vec3,
};
use havex_io::write_contours_dxf;
use serde::Serialize;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Args)]
pub struct ContourArgs {
    /// Input surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub input: PathBuf,
    /// Contour vertical interval in meters (must be > 0).
    #[arg(long)]
    pub interval: f64,
    /// Optional major (index) contour interval in meters (must be > 0).
    #[arg(long)]
    pub major_interval: Option<f64>,
    /// Optional minimum contour elevation bound in meters.
    #[arg(long, allow_hyphen_values = true)]
    pub z_min: Option<f64>,
    /// Optional maximum contour elevation bound in meters.
    #[arg(long, allow_hyphen_values = true)]
    pub z_max: Option<f64>,
    /// DXF layer name for major contours.
    #[arg(long, default_value = "CONTOUR_MAJOR")]
    pub major_layer: String,
    /// DXF layer name for minor contours.
    #[arg(long, default_value = "CONTOUR_MINOR")]
    pub minor_layer: String,
    /// Optional comma-separated list of layer names to include from multi-layer inputs.
    #[arg(long, value_delimiter = ',')]
    pub layers: Vec<String>,
    /// Force building TIN directly from `3DFACE` triangles instead of running 2.5D CDT.
    #[arg(long)]
    pub from_3dface: bool,
    /// Optional maximum edge length filter in meters.
    #[arg(long)]
    pub max_edge_length: Option<f64>,
    /// Distance metric for `--max-edge-length` (`2d` or `3d`).
    #[arg(long, value_enum, default_value_t = EdgeModeArg::Plan2D)]
    pub edge_mode: EdgeModeArg,
    /// Exempt locked breakline edges from `--max-edge-length` removal.
    #[arg(long)]
    pub preserve_breaklines: bool,
    /// Optional closed boundary polygon file (DXF/CSV/`.dat`) for exact TIN clipping before contouring.
    #[arg(long)]
    pub clip_boundary: Option<PathBuf>,
    /// Optional layer name filter when reading `--clip-boundary`.
    #[arg(long)]
    pub clip_layer: Option<String>,
    /// Optional comma-separated 1-based boundary feature IDs to clip against.
    #[arg(long, value_delimiter = ',')]
    pub clip_ids: Vec<u32>,
    /// Optional comma-separated boundary feature labels (case-insensitive) to clip against.
    #[arg(long, value_delimiter = ',')]
    pub clip_labels: Vec<String>,
    /// Maximum 2D distance (m) between first and last vertex to auto-detect a closed boundary loop.
    #[arg(long, default_value_t = 0.001)]
    pub close_tolerance: f64,
    /// Enable even-odd nesting to treat nested closed rings as interior holes.
    #[arg(long)]
    pub detect_holes: bool,
    /// XY spatial snap tolerance in meters.
    #[arg(long, default_value_t = 0.001)]
    pub snap_tolerance: f64,
    /// Z aggregation policy for snapped duplicate XY points.
    #[arg(long, value_enum, default_value_t = ZRuleArg::Average)]
    pub z_rule: ZRuleArg,
    /// Z conflict threshold in meters for snapped duplicates.
    #[arg(long, default_value_t = 0.05)]
    pub z_conflict_threshold: f64,
    /// Elevation difference threshold (m) for breakline crossing Hard Warnings.
    #[arg(long, default_value_t = 0.10)]
    pub breakline_z_warning: f64,
    /// Minimum valid elevation (m) for input sanitization.
    #[arg(long, default_value_t = -999.0, allow_hyphen_values = true)]
    pub min_z: f64,
    /// Maximum valid elevation (m) for input sanitization.
    #[arg(long, default_value_t = 9_999.0, allow_hyphen_values = true)]
    pub max_z: f64,
    /// Quarantine points with exact Z == 0.0.
    #[arg(long)]
    pub reject_zero_z: bool,
    /// Maximum chord error (m) for DXF `LWPOLYLINE` BULGE tessellation.
    #[arg(long, default_value_t = 0.05)]
    pub bulge_chord_error: f64,
    /// Minimum valid 2D triangle area (m^2).
    #[arg(long, default_value_t = 1e-10)]
    pub min_triangle_area: f64,
    /// Optional output path to export contours as ASCII DXF `LWPOLYLINE`.
    #[arg(long)]
    pub out_dxf: Option<PathBuf>,
    /// Print contour summary as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct PickArgs {
    /// Input surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub input: PathBuf,
    /// Easting (X) coordinate in UTM meters for vertical top-down pick.
    #[arg(long, allow_hyphen_values = true)]
    pub easting: Option<f64>,
    /// Northing (Y) coordinate in UTM meters for vertical top-down pick.
    #[arg(long, allow_hyphen_values = true)]
    pub northing: Option<f64>,
    /// 3D ray origin `"x,y,z"` in UTM meters (use together with `--direction`).
    #[arg(long, allow_hyphen_values = true)]
    pub origin: Option<String>,
    /// 3D ray direction `"dx,dy,dz"` (use together with `--origin`).
    #[arg(long, allow_hyphen_values = true)]
    pub direction: Option<String>,
    /// Return all ray intersections sorted by distance `t` instead of only the nearest hit.
    #[arg(long)]
    pub all: bool,
    /// Optional comma-separated list of layer names to include from multi-layer inputs.
    #[arg(long, value_delimiter = ',')]
    pub layers: Vec<String>,
    /// Force building TIN directly from `3DFACE` triangles instead of running 2.5D CDT.
    #[arg(long)]
    pub from_3dface: bool,
    /// Optional maximum edge length filter in meters.
    #[arg(long)]
    pub max_edge_length: Option<f64>,
    /// Distance metric for `--max-edge-length` (`2d` or `3d`).
    #[arg(long, value_enum, default_value_t = EdgeModeArg::Plan2D)]
    pub edge_mode: EdgeModeArg,
    /// Exempt locked breakline edges from `--max-edge-length` removal.
    #[arg(long)]
    pub preserve_breaklines: bool,
    /// Optional closed boundary polygon file (DXF/CSV/`.dat`) for exact TIN clipping.
    #[arg(long)]
    pub clip_boundary: Option<PathBuf>,
    /// Optional layer name filter when reading `--clip-boundary`.
    #[arg(long)]
    pub clip_layer: Option<String>,
    /// Optional comma-separated 1-based boundary feature IDs to clip against.
    #[arg(long, value_delimiter = ',')]
    pub clip_ids: Vec<u32>,
    /// Optional comma-separated boundary feature labels (case-insensitive) to clip against.
    #[arg(long, value_delimiter = ',')]
    pub clip_labels: Vec<String>,
    /// Maximum 2D distance (m) between first and last vertex to auto-detect a closed boundary loop.
    #[arg(long, default_value_t = 0.001)]
    pub close_tolerance: f64,
    /// Enable even-odd nesting to treat nested closed rings as interior holes.
    #[arg(long)]
    pub detect_holes: bool,
    /// Print raycast pick result as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Serialize)]
struct PickReport {
    source: String,
    mode: String,
    hit_count: usize,
    hits: Vec<RaycastHit>,
    elapsed_ms: f64,
}

pub fn run_contour(args: &ContourArgs) -> Result<(), String> {
    let start = Instant::now();

    let sanitize_cfg = SanitizeConfig {
        snap_tolerance: args.snap_tolerance,
        z_aggregation: args.z_rule.into(),
        z_conflict_threshold: args.z_conflict_threshold,
        breakline_z_warning_threshold: args.breakline_z_warning,
        min_z: args.min_z,
        max_z: args.max_z,
        reject_zero_z: args.reject_zero_z,
        bulge_chord_error: args.bulge_chord_error,
        min_triangle_area: args.min_triangle_area,
    };

    let (mut tin, _diag) = load_surface_tin_with_diagnostics(
        &args.input,
        &args.layers,
        args.from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        args.edge_mode.into(),
        args.preserve_breaklines,
    )?;

    if let Some(boundary_path) = &args.clip_boundary {
        let (selected_polys, _labels, _selection) = load_selected_boundaries(
            boundary_path,
            args.clip_layer.as_deref(),
            &args.clip_ids,
            &args.clip_labels,
            args.close_tolerance,
            args.detect_holes,
            args.bulge_chord_error,
        )?;
        let bvh = FlatBvh::build(&tin);
        tin = clip_tin_to_boundaries(&tin, &bvh, &selected_polys, args.min_triangle_area)
            .map_err(|e| format!("failed to clip TIN: {e}"))?;
    }

    let options = ContourOptions {
        interval: args.interval,
        major_interval: args.major_interval,
        z_min: args.z_min,
        z_max: args.z_max,
    };
    let result =
        extract_contours(&tin, &options).map_err(|e| format!("contour extraction failed: {e}"))?;

    if let Some(out_dxf) = &args.out_dxf {
        write_contours_dxf(
            out_dxf,
            &result.polylines,
            &args.major_layer,
            &args.minor_layer,
        )
        .map_err(|e| format!("failed to write contour DXF: {e}"))?;
    }

    let generated_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let recipe = ContourRecipe {
        source_path: args.input.display().to_string(),
        generated_at_unix,
        config: ContourConfig {
            interval: args.interval,
            major_interval: args.major_interval,
            z_min: args.z_min,
            z_max: args.z_max,
            major_layer: args.major_layer.clone(),
            minor_layer: args.minor_layer.clone(),
        },
    };
    let summary = ContourSummary::from_result(recipe, &result, elapsed_ms);

    if args.json {
        let json_str = serde_json::to_string_pretty(&summary)
            .map_err(|e| format!("failed to serialize contour summary JSON: {e}"))?;
        println!("{json_str}");
    } else {
        println!("Contour Extraction Summary");
        println!("  Source:          {}", summary.recipe.source_path);
        println!("  Interval:        {:.3} m", summary.recipe.config.interval);
        if let Some(maj) = summary.recipe.config.major_interval {
            println!("  Major Interval:  {:.3} m", maj);
        }
        println!("  Levels:          {}", summary.level_count);
        println!(
            "  Polylines:       {} (major: {}, minor: {}, closed: {})",
            summary.polyline_count, summary.major_count, summary.minor_count, summary.closed_count
        );
        println!("  Total Length 2D: {:.3} m", summary.total_length_2d_m);
        if let (Some(lo), Some(hi)) = (summary.min_level_z, summary.max_level_z) {
            println!("  Elevation Range: [{:.3}, {:.3}] m", lo, hi);
        }
        println!("  Duration:        {:.2} ms", summary.elapsed_ms);
        if let Some(out_dxf) = &args.out_dxf {
            println!("  Exported DXF:    {}", out_dxf.display());
        }
    }

    Ok(())
}

pub fn run_pick(args: &PickArgs) -> Result<(), String> {
    let start = Instant::now();

    let use_vertical = args.easting.is_some() || args.northing.is_some();
    let use_ray = args.origin.is_some() || args.direction.is_some();

    if use_vertical && use_ray {
        return Err(
            "specify either (--easting & --northing) OR (--origin & --direction), not both"
                .to_string(),
        );
    }
    if !use_vertical && !use_ray {
        return Err(
            "missing pick coordinates: provide either (--easting & --northing) or (--origin & --direction)"
                .to_string(),
        );
    }

    let sanitize_cfg = SanitizeConfig::default();
    let (mut tin, _diag) = load_surface_tin_with_diagnostics(
        &args.input,
        &args.layers,
        args.from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        args.edge_mode.into(),
        args.preserve_breaklines,
    )?;

    if let Some(boundary_path) = &args.clip_boundary {
        let (selected_polys, _labels, _selection) = load_selected_boundaries(
            boundary_path,
            args.clip_layer.as_deref(),
            &args.clip_ids,
            &args.clip_labels,
            args.close_tolerance,
            args.detect_holes,
            sanitize_cfg.bulge_chord_error,
        )?;
        let bvh = FlatBvh::build(&tin);
        tin = clip_tin_to_boundaries(&tin, &bvh, &selected_polys, sanitize_cfg.min_triangle_area)
            .map_err(|e| format!("failed to clip TIN: {e}"))?;
    }

    let bvh = FlatBvh::build(&tin);

    let (mode, hits): (String, Vec<RaycastHit>) = if use_vertical {
        let easting = args
            .easting
            .ok_or_else(|| "missing --easting for vertical pick".to_string())?;
        let northing = args
            .northing
            .ok_or_else(|| "missing --northing for vertical pick".to_string())?;
        let hit = pick_vertical(&tin, &bvh, easting, northing)
            .map_err(|e| format!("vertical pick failed: {e}"))?;
        ("vertical".to_string(), hit.into_iter().collect())
    } else {
        let origin_str = args
            .origin
            .as_deref()
            .ok_or_else(|| "missing --origin for 3D raycast pick".to_string())?;
        let dir_str = args
            .direction
            .as_deref()
            .ok_or_else(|| "missing --direction for 3D raycast pick".to_string())?;
        let origin = parse_vec3_csv(origin_str, "--origin")?;
        let direction = parse_vec3_csv(dir_str, "--direction")?;
        let ray = Ray3D::new(origin, direction).map_err(|e| format!("invalid ray: {e}"))?;

        if args.all {
            let all_hits =
                raycast_all(&tin, &bvh, ray).map_err(|e| format!("raycast_all failed: {e}"))?;
            ("ray_all".to_string(), all_hits)
        } else {
            let nearest = raycast_nearest(&tin, &bvh, ray)
                .map_err(|e| format!("raycast_nearest failed: {e}"))?;
            ("ray_nearest".to_string(), nearest.into_iter().collect())
        }
    };

    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let report = PickReport {
        source: args.input.display().to_string(),
        mode,
        hit_count: hits.len(),
        hits,
        elapsed_ms,
    };

    if args.json {
        let json_str = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("failed to serialize pick JSON: {e}"))?;
        println!("{json_str}");
    } else {
        println!("CPU Raycast Pick ({})", report.mode);
        println!("  Source:   {}", report.source);
        println!("  Hits:     {}", report.hit_count);
        for (idx, h) in report.hits.iter().enumerate() {
            println!(
                "  [{}] tri={} t={:.6} m  E={:.6}  N={:.6}  Z={:.6}  slope={:.3} deg",
                idx + 1,
                h.triangle_index,
                h.t,
                h.point.x,
                h.point.y,
                h.point.z,
                h.slope_deg
            );
        }
        println!("  Duration: {:.2} ms", report.elapsed_ms);
    }

    Ok(())
}

fn parse_vec3_csv(raw: &str, flag: &str) -> Result<Vec3, String> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(format!(
            "invalid {flag} '{raw}': expected 3 comma-separated numbers 'x,y,z'"
        ));
    }
    let x = parts[0]
        .parse::<f64>()
        .map_err(|_| format!("invalid X value '{}' in {flag}", parts[0]))?;
    let y = parts[1]
        .parse::<f64>()
        .map_err(|_| format!("invalid Y value '{}' in {flag}", parts[1]))?;
    let z = parts[2]
        .parse::<f64>()
        .map_err(|_| format!("invalid Z value '{}' in {flag}", parts[2]))?;
    Ok(Vec3::new(x, y, z))
}
