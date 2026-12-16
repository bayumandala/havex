use crate::cmd_inspect::{load_input, AsciiOverrideArgs, InputFormat, ZRuleArg};
use crate::cmd_tin::{filter_raw_by_layers, select_clip_features, EdgeModeArg};
use clap::Args;
use havex_domain::{
    BoundarySelection, EdgeLengthMode, GridSanitySummary, SanitizeConfig, VolumeConfig,
    VolumeRecipe, VolumeReport, VolumeRowReport,
};
use havex_geom::{
    build_cdt, compute_tin_volume, evaluate_grid_diff, filter_max_edge_length_with_options,
    BoundaryPolygon, TinMesh, TinVolumeResult,
};
use havex_io::{
    extract_boundary_features_with_mode, sanitize_raw_data, write_volume_report_csv,
    BoundaryHoleMode,
};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Args)]
pub struct VolumeArgs {
    /// Top surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub top: PathBuf,
    /// Bottom surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub bottom: PathBuf,
    /// Force building top TIN directly from `3DFACE` triangles instead of running 2.5D CDT.
    #[arg(long)]
    pub top_from_3dface: bool,
    /// Force building bottom TIN directly from `3DFACE` triangles instead of running 2.5D CDT.
    #[arg(long)]
    pub bottom_from_3dface: bool,
    /// Optional comma-separated list of layer names to include from the top surface file.
    #[arg(long, value_delimiter = ',')]
    pub top_layers: Vec<String>,
    /// Optional comma-separated list of layer names to include from the bottom surface file.
    #[arg(long, value_delimiter = ',')]
    pub bottom_layers: Vec<String>,
    /// Optional maximum edge length filter in meters (applied to both surfaces).
    #[arg(long)]
    pub max_edge_length: Option<f64>,
    /// Distance metric for `--max-edge-length` (`2d` or `3d`).
    #[arg(long, value_enum, default_value_t = EdgeModeArg::Plan2D)]
    pub edge_mode: EdgeModeArg,
    /// Exempt locked breakline edges from `--max-edge-length` removal.
    #[arg(long)]
    pub preserve_breaklines: bool,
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
    /// Minimum valid elevation (m).
    #[arg(long, default_value_t = -999.0)]
    pub min_z: f64,
    /// Maximum valid elevation (m).
    #[arg(long, default_value_t = 9_999.0)]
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
    /// Optional closed boundary polygon file (DXF/CSV/`.dat`) to restrict volume evaluation.
    #[arg(long)]
    pub clip_boundary: Option<PathBuf>,
    /// Optional layer name filter when reading `--clip-boundary`.
    #[arg(long)]
    pub clip_layer: Option<String>,
    /// Optional comma-separated 1-based boundary feature IDs to evaluate (default: all features).
    #[arg(long, value_delimiter = ',')]
    pub clip_ids: Vec<u32>,
    /// Optional comma-separated boundary feature labels (case-insensitive) to evaluate.
    #[arg(long, value_delimiter = ',')]
    pub clip_labels: Vec<String>,
    /// Maximum 2D distance (m) between first and last vertex to auto-detect a closed boundary loop.
    #[arg(long, default_value_t = 0.001)]
    pub close_tolerance: f64,
    /// Enable even-odd nesting to treat nested closed rings as interior holes (default: independent features).
    #[arg(long)]
    pub detect_holes: bool,
    /// Compute volume separately for each selected boundary polygon and include a `TOTAL` row.
    #[arg(long)]
    pub per_boundary: bool,
    /// Optional secondary grid sanity check with the given square cell size (meters).
    #[arg(long)]
    pub grid_check: Option<f64>,
    /// Optional output path to export the volume report as CSV.
    #[arg(long)]
    pub out_csv: Option<PathBuf>,
    /// Print volume report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

pub fn run_volume(args: &VolumeArgs) -> Result<(), String> {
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
    let edge_mode: EdgeLengthMode = args.edge_mode.into();

    let top_tin = load_surface_tin(
        &args.top,
        &args.top_layers,
        args.top_from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        edge_mode,
        args.preserve_breaklines,
    )
    .map_err(|e| format!("top surface error: {e}"))?;

    let bottom_tin = load_surface_tin(
        &args.bottom,
        &args.bottom_layers,
        args.bottom_from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        edge_mode,
        args.preserve_breaklines,
    )
    .map_err(|e| format!("bottom surface error: {e}"))?;

    let mut boundary_selection = BoundarySelection::None;
    let mut selected_polys: Vec<BoundaryPolygon> = Vec::new();
    let mut selected_labels: Vec<String> = Vec::new();

    if let Some(boundary_path) = &args.clip_boundary {
        let (b_raw, _b_rep) = load_input(
            boundary_path,
            InputFormat::Auto,
            args.bulge_chord_error,
            &AsciiOverrideArgs::default(),
        )
        .map_err(|e| format!("failed to read clip boundary: {e}"))?;

        let hole_mode = if args.detect_holes {
            BoundaryHoleMode::AutoNestedHoles
        } else {
            BoundaryHoleMode::Independent
        };
        let features = extract_boundary_features_with_mode(
            &b_raw,
            args.clip_layer.as_deref(),
            args.close_tolerance,
            hole_mode,
        )
        .map_err(|e| format!("failed to extract clip boundaries: {e}"))?;

        let layer_id = args
            .clip_layer
            .clone()
            .unwrap_or_else(|| boundary_path.display().to_string());

        let (polys, labels, selection) =
            select_clip_features(features, &args.clip_ids, &args.clip_labels, layer_id)
                .map_err(|e| e.to_string())?;
        if polys.is_empty() {
            return Err("no matching closed boundary features found".to_string());
        }
        selected_polys = polys;
        selected_labels = labels;
        boundary_selection = selection;
    } else if args.per_boundary {
        return Err("--per-boundary requires --clip-boundary".to_string());
    }

    let boundaries_opt = if selected_polys.is_empty() {
        None
    } else {
        Some(selected_polys.as_slice())
    };

    let (rows, total_result, total_row) = if args.per_boundary {
        let mut rows: Vec<VolumeRowReport> = Vec::with_capacity(selected_polys.len());
        let mut sum_cut = 0.0;
        let mut sum_fill = 0.0;
        let mut sum_cut_area = 0.0;
        let mut sum_fill_area = 0.0;
        let mut sum_coplanar_area = 0.0;
        let mut sum_covered_area = 0.0;
        let mut sum_boundary_area = 0.0;
        let mut sum_uncovered_area = 0.0;

        for (poly, label) in selected_polys.iter().zip(selected_labels.iter()) {
            let res = compute_tin_volume(&top_tin, &bottom_tin, Some(std::slice::from_ref(poly)))
                .map_err(|e| format!("volume error on boundary '{label}': {e}"))?;
            sum_cut += res.cut_volume_bcm;
            sum_fill += res.fill_volume_bcm;
            sum_cut_area += res.cut_area_m2;
            sum_fill_area += res.fill_area_m2;
            sum_coplanar_area += res.coplanar_area_m2;
            sum_covered_area += res.covered_area_m2;
            sum_boundary_area += res.boundary_area_m2.unwrap_or(0.0);
            sum_uncovered_area += res.uncovered_area_m2;
            rows.push(VolumeRowReport::from_result(label.clone(), res));
        }

        let total_res = TinVolumeResult {
            cut_volume_bcm: sum_cut,
            fill_volume_bcm: sum_fill,
            net_volume_bcm: sum_cut - sum_fill,
            cut_area_m2: sum_cut_area,
            fill_area_m2: sum_fill_area,
            coplanar_area_m2: sum_coplanar_area,
            covered_area_m2: sum_covered_area,
            boundary_area_m2: Some(sum_boundary_area),
            uncovered_area_m2: sum_uncovered_area,
        };
        let total_row = VolumeRowReport::from_result("TOTAL", total_res);
        (rows, total_res, total_row)
    } else {
        let res = compute_tin_volume(&top_tin, &bottom_tin, boundaries_opt)
            .map_err(|e| format!("volume calculation failed: {e}"))?;
        let label = if selected_labels.len() == 1 {
            selected_labels[0].clone()
        } else {
            "GLOBAL".to_string()
        };
        let row = VolumeRowReport::from_result(label, res);
        (vec![row.clone()], res, row)
    };

    let grid_sanity = if let Some(cell_size) = args.grid_check {
        let grid = evaluate_grid_diff(&top_tin, &bottom_tin, cell_size, boundaries_opt)
            .map_err(|e| format!("grid sanity check failed: {e}"))?;
        Some(GridSanitySummary::from_grid_diff(&grid, &total_result))
    } else {
        None
    };

    let computed_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let report = VolumeReport {
        recipe: VolumeRecipe {
            computed_at_unix,
            config: VolumeConfig {
                top_source: args.top.display().to_string(),
                bottom_source: args.bottom.display().to_string(),
                boundary_source: args.clip_boundary.as_ref().map(|p| p.display().to_string()),
                boundary_selection,
                per_boundary: args.per_boundary,
                grid_check_cell_size: args.grid_check,
            },
        },
        rows,
        total: total_row,
        grid_sanity,
        elapsed_ms,
    };

    if let Some(out_csv) = &args.out_csv {
        write_volume_report_csv(out_csv, &report)
            .map_err(|e| format!("failed to write CSV report: {e}"))?;
    }

    if args.json {
        let json_str = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("failed to serialize JSON report: {e}"))?;
        println!("{json_str}");
    } else {
        print_volume_report_text(&report, args.out_csv.as_deref());
    }

    Ok(())
}

fn load_surface_tin(
    path: &Path,
    layers: &[String],
    force_3dface: bool,
    sanitize_cfg: &SanitizeConfig,
    max_edge_length: Option<f64>,
    edge_mode: EdgeLengthMode,
    preserve_breaklines: bool,
) -> Result<TinMesh, String> {
    let (raw_full, mut report) = load_input(
        path,
        InputFormat::Auto,
        sanitize_cfg.bulge_chord_error,
        &AsciiOverrideArgs::default(),
    )
    .map_err(|e| e.to_string())?;

    let raw = if layers.is_empty() {
        raw_full
    } else {
        filter_raw_by_layers(&raw_full, layers)
    };

    let sanitized =
        sanitize_raw_data(&raw, sanitize_cfg, &mut report).map_err(|e| e.to_string())?;

    let use_3dface = force_3dface
        || (sanitized.vertices.is_empty()
            && sanitized.breaklines.is_empty()
            && sanitized.mesh.triangle_count() > 0);

    let mut mesh = if use_3dface {
        TinMesh::from_raw_mesh(
            &sanitized.mesh,
            sanitize_cfg.snap_tolerance,
            sanitize_cfg.min_triangle_area,
        )
        .map_err(|e| e.to_string())?
    } else {
        build_cdt(
            &sanitized.vertices,
            &sanitized.breaklines,
            sanitize_cfg.min_triangle_area,
        )
        .map_err(|e| e.to_string())?
    };

    if let Some(max_edge) = max_edge_length {
        mesh = filter_max_edge_length_with_options(&mesh, max_edge, edge_mode, preserve_breaklines)
            .map_err(|e| e.to_string())?;
    }

    Ok(mesh)
}

fn print_volume_report_text(report: &VolumeReport, out_csv: Option<&Path>) {
    println!("Exact TIN-to-TIN Volume Summary");
    println!("  Top Surface:     {}", report.recipe.config.top_source);
    println!("  Bottom Surface:  {}", report.recipe.config.bottom_source);
    if report.rows.len() > 1 {
        println!("  Per-Boundary Breakdown ({} rows):", report.rows.len());
        for row in &report.rows {
            println!(
                "    {:<16} cut={:.3} BCM  fill={:.3} BCM  net={:.3} BCM  covered={:.3} m^2  uncovered={:.3} m^2",
                row.label,
                row.cut_volume_bcm,
                row.fill_volume_bcm,
                row.net_volume_bcm,
                row.covered_area_m2,
                row.uncovered_area_m2
            );
        }
    }
    let t = &report.total;
    println!("  Total ({}):", t.label);
    println!("    Cut Volume:      {:.3} BCM", t.cut_volume_bcm);
    println!("    Fill Volume:     {:.3} BCM", t.fill_volume_bcm);
    println!("    Net Volume:      {:.3} BCM", t.net_volume_bcm);
    println!("    Cut Area:        {:.3} m^2", t.cut_area_m2);
    println!("    Fill Area:       {:.3} m^2", t.fill_area_m2);
    println!("    Coplanar Area:   {:.3} m^2", t.coplanar_area_m2);
    println!("    Covered Area:    {:.3} m^2", t.covered_area_m2);
    if let Some(ba) = t.boundary_area_m2 {
        println!("    Boundary Area:   {ba:.3} m^2");
    }
    println!("    Uncovered Area:  {:.3} m^2", t.uncovered_area_m2);

    if let Some(g) = &report.grid_sanity {
        let cut_dev = g
            .cut_deviation_pct
            .map_or_else(|| "N/A".to_string(), |v| format!("{v:.4}%"));
        let fill_dev = g
            .fill_deviation_pct
            .map_or_else(|| "N/A".to_string(), |v| format!("{v:.4}%"));
        println!(
            "  Grid Sanity Check (cell={:.3} m, {}x{}):",
            g.cell_size, g.nx, g.ny
        );
        println!(
            "    Grid Cut:        {:.3} BCM (dev: {})",
            g.cut_volume_bcm, cut_dev
        );
        println!(
            "    Grid Fill:       {:.3} BCM (dev: {})",
            g.fill_volume_bcm, fill_dev
        );
        println!("    Grid Net:        {:.3} BCM", g.net_volume_bcm);
        println!("    Grid Covered:    {:.3} m^2", g.covered_area_m2);
    }

    println!("  Duration:        {:.2} ms", report.elapsed_ms);
    if let Some(csv_path) = out_csv {
        println!("  Exported CSV:    {}", csv_path.display());
    }
}
