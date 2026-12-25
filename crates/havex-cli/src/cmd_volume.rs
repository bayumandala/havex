use crate::cmd_inspect::{load_input, AsciiOverrideArgs, InputFormat, ZRuleArg};
use crate::cmd_tin::{filter_raw_by_layers, select_clip_features, EdgeModeArg};
use clap::Args;
use havex_domain::{
    format_sr, BoundarySelection, EdgeLengthMode, EngineeringWarning, GridSanitySummary,
    MultiSeamConfig, MultiSeamSrBlockReport, MultiSeamSrRecipe, MultiSeamSrReport, OverdigConfig,
    OverdigRecipe, OverdigReport, OverdigRowReport, SanitizeConfig, SeamReport, SeamSpec, Severity,
    VolumeConfig, VolumeRecipe, VolumeReport, VolumeRowReport,
};
use havex_geom::{
    build_cdt, compute_multi_seam_sr, compute_overdig_underdig, compute_tin_volume,
    evaluate_grid_diff, filter_max_edge_length_with_options, BoundaryPolygon, OverdigGeomResult,
    SeamInput, TinMesh, TinVolumeResult, SR_MIN_COAL_TON,
};
use havex_io::{
    extract_boundary_features_with_mode, sanitize_raw_data, write_multi_seam_sr_csv,
    write_overdig_report_csv, write_volume_report_csv, BoundaryHoleMode, DiagnosticReport,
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

pub(crate) fn load_surface_tin_with_diagnostics(
    path: &Path,
    layers: &[String],
    force_3dface: bool,
    sanitize_cfg: &SanitizeConfig,
    max_edge_length: Option<f64>,
    edge_mode: EdgeLengthMode,
    preserve_breaklines: bool,
) -> Result<(TinMesh, DiagnosticReport), String> {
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

    Ok((mesh, report))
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
    load_surface_tin_with_diagnostics(
        path,
        layers,
        force_3dface,
        sanitize_cfg,
        max_edge_length,
        edge_mode,
        preserve_breaklines,
    )
    .map(|(mesh, _)| mesh)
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

#[derive(Debug, Args)]
pub struct SrArgs {
    /// Optional JSON config file (`MultiSeamConfig`) instead of `--topo`/`--pit-base`/`--seam`.
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Topography (upper) surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub topo: Option<PathBuf>,
    /// Pit base (lower) surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub pit_base: Option<PathBuf>,
    /// Force building topo TIN directly from `3DFACE` triangles.
    #[arg(long)]
    pub topo_from_3dface: bool,
    /// Force building pit base TIN directly from `3DFACE` triangles.
    #[arg(long)]
    pub pit_base_from_3dface: bool,
    /// Optional comma-separated layer names to include from topo surface file.
    #[arg(long, value_delimiter = ',')]
    pub topo_layers: Vec<String>,
    /// Optional comma-separated layer names to include from pit base surface file.
    #[arg(long, value_delimiter = ',')]
    pub pit_base_layers: Vec<String>,
    /// Repeatable coal seam specification ordered top-to-bottom: `name:roof_path:floor_path:sg:recovery:cot`.
    #[arg(long = "seam")]
    pub seams: Vec<String>,
    /// Optional maximum edge length filter in meters (applied to all loaded surfaces).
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
    /// Optional closed boundary polygon file (DXF/CSV/`.dat`) to restrict SR evaluation.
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
    /// Compute Multi-Seam SR separately for each selected boundary polygon and include a `TOTAL` block.
    #[arg(long)]
    pub per_boundary: bool,
    /// Optional output path to export the Multi-Seam SR report as CSV.
    #[arg(long)]
    pub out_csv: Option<PathBuf>,
    /// Print Multi-Seam SR report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct OverdigArgs {
    /// Actual survey surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub actual: PathBuf,
    /// Design surface file path (DXF ASCII, CSV, or `.dat`).
    #[arg(long)]
    pub design: PathBuf,
    /// Vertical tolerance `tau` in meters (`>= 0`, default `0.15`).
    #[arg(long, default_value_t = 0.15)]
    pub tolerance: f64,
    /// Force building actual TIN directly from `3DFACE` triangles.
    #[arg(long)]
    pub actual_from_3dface: bool,
    /// Force building design TIN directly from `3DFACE` triangles.
    #[arg(long)]
    pub design_from_3dface: bool,
    /// Optional comma-separated layer names to include from actual surface file.
    #[arg(long, value_delimiter = ',')]
    pub actual_layers: Vec<String>,
    /// Optional comma-separated layer names to include from design surface file.
    #[arg(long, value_delimiter = ',')]
    pub design_layers: Vec<String>,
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
    /// Optional closed boundary polygon file (DXF/CSV/`.dat`) to restrict overdig evaluation.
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
    /// Compute overdig/underdig separately for each selected boundary polygon and include a `TOTAL` row.
    #[arg(long)]
    pub per_boundary: bool,
    /// Optional secondary grid sanity check with the given square cell size (meters).
    #[arg(long)]
    pub grid_check: Option<f64>,
    /// Optional output path to export the overdig report as CSV.
    #[arg(long)]
    pub out_csv: Option<PathBuf>,
    /// Print overdig report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn load_selected_boundaries(
    boundary_path: &Path,
    clip_layer: Option<&str>,
    clip_ids: &[u32],
    clip_labels: &[String],
    close_tolerance: f64,
    detect_holes: bool,
    bulge_chord_error: f64,
) -> Result<(Vec<BoundaryPolygon>, Vec<String>, BoundarySelection), String> {
    let (b_raw, _b_rep) = load_input(
        boundary_path,
        InputFormat::Auto,
        bulge_chord_error,
        &AsciiOverrideArgs::default(),
    )
    .map_err(|e| format!("failed to read clip boundary: {e}"))?;

    let hole_mode = if detect_holes {
        BoundaryHoleMode::AutoNestedHoles
    } else {
        BoundaryHoleMode::Independent
    };
    let features =
        extract_boundary_features_with_mode(&b_raw, clip_layer, close_tolerance, hole_mode)
            .map_err(|e| format!("failed to extract clip boundaries: {e}"))?;

    let layer_id = clip_layer
        .map(str::to_string)
        .unwrap_or_else(|| boundary_path.display().to_string());

    let (polys, labels, selection) =
        select_clip_features(features, clip_ids, clip_labels, layer_id)
            .map_err(|e| e.to_string())?;
    if polys.is_empty() {
        return Err("no matching closed boundary features found".to_string());
    }
    Ok((polys, labels, selection))
}

/// Parse `--seam name:roof_path:floor_path:sg:recovery:cot`, preserving Windows drive letters (`C:\`).
fn parse_seam_arg(spec: &str) -> Result<SeamSpec, String> {
    let (name, rest) = spec.split_once(':').ok_or_else(|| {
        format!("invalid --seam '{spec}': expected name:roof_path:floor_path:sg:recovery:cot")
    })?;
    if name.trim().is_empty() {
        return Err(format!(
            "invalid --seam '{spec}': seam name cannot be empty"
        ));
    }

    let (rest, cot_str) = rest.rsplit_once(':').ok_or_else(|| {
        format!("invalid --seam '{spec}': expected name:roof_path:floor_path:sg:recovery:cot")
    })?;
    let (rest, rec_str) = rest.rsplit_once(':').ok_or_else(|| {
        format!("invalid --seam '{spec}': expected name:roof_path:floor_path:sg:recovery:cot")
    })?;
    let (paths_part, sg_str) = rest.rsplit_once(':').ok_or_else(|| {
        format!("invalid --seam '{spec}': expected name:roof_path:floor_path:sg:recovery:cot")
    })?;

    let sg: f64 = sg_str
        .parse()
        .map_err(|_| format!("invalid sg '{sg_str}' in --seam '{spec}'"))?;
    let recovery: f64 = rec_str
        .parse()
        .map_err(|_| format!("invalid recovery '{rec_str}' in --seam '{spec}'"))?;
    let cot: f64 = cot_str
        .parse()
        .map_err(|_| format!("invalid cot '{cot_str}' in --seam '{spec}'"))?;

    // Find the ':' separator between roof_path and floor_path that is NOT a Windows drive letter (`X:\` or `X:/`).
    let bytes = paths_part.as_bytes();
    let mut split_idx: Option<usize> = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if b != b':' {
            continue;
        }
        let is_drive_colon = idx > 0
            && bytes[idx - 1].is_ascii_alphabetic()
            && (idx == 1 || bytes[idx - 2] == b':')
            && bytes
                .get(idx + 1)
                .is_some_and(|&next| next == b'\\' || next == b'/');
        if !is_drive_colon {
            split_idx = Some(idx);
            break;
        }
    }

    let sep = split_idx.ok_or_else(|| {
        format!("invalid --seam '{spec}': could not separate roof_path and floor_path")
    })?;
    let roof_source = &paths_part[..sep];
    let floor_source = &paths_part[(sep + 1)..];
    if roof_source.is_empty() || floor_source.is_empty() {
        return Err(format!(
            "invalid --seam '{spec}': roof_path and floor_path cannot be empty"
        ));
    }

    Ok(SeamSpec {
        name: name.to_string(),
        roof_source: roof_source.to_string(),
        floor_source: floor_source.to_string(),
        roof_layers: Vec::new(),
        floor_layers: Vec::new(),
        roof_from_3dface: false,
        floor_from_3dface: false,
        sg,
        recovery,
        cot,
    })
}

pub fn run_sr(args: &SrArgs) -> Result<(), String> {
    let start = Instant::now();

    let mut cfg = if let Some(cfg_path) = &args.config {
        let content = std::fs::read_to_string(cfg_path)
            .map_err(|e| format!("failed to read SR config '{}': {e}", cfg_path.display()))?;
        serde_json::from_str::<MultiSeamConfig>(&content).map_err(|e| {
            format!(
                "failed to parse SR config JSON '{}': {e}",
                cfg_path.display()
            )
        })?
    } else {
        let topo = args
            .topo
            .as_ref()
            .ok_or_else(|| "--topo is required when --config is not provided".to_string())?;
        let pit_base = args
            .pit_base
            .as_ref()
            .ok_or_else(|| "--pit-base is required when --config is not provided".to_string())?;
        let mut parsed_seams = Vec::with_capacity(args.seams.len());
        for raw_spec in &args.seams {
            parsed_seams.push(parse_seam_arg(raw_spec)?);
        }
        MultiSeamConfig {
            topo_source: topo.display().to_string(),
            pit_base_source: pit_base.display().to_string(),
            topo_layers: args.topo_layers.clone(),
            pit_base_layers: args.pit_base_layers.clone(),
            topo_from_3dface: args.topo_from_3dface,
            pit_base_from_3dface: args.pit_base_from_3dface,
            seams: parsed_seams,
            boundary_source: args.clip_boundary.as_ref().map(|p| p.display().to_string()),
            boundary_selection: BoundarySelection::None,
            per_boundary: args.per_boundary,
        }
    };

    if let Some(b_path) = &args.clip_boundary {
        cfg.boundary_source = Some(b_path.display().to_string());
    }
    if args.per_boundary {
        cfg.per_boundary = true;
    }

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

    let topo_tin = load_surface_tin(
        Path::new(&cfg.topo_source),
        &cfg.topo_layers,
        cfg.topo_from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        edge_mode,
        args.preserve_breaklines,
    )
    .map_err(|e| format!("topo surface error: {e}"))?;

    let pit_base_tin = load_surface_tin(
        Path::new(&cfg.pit_base_source),
        &cfg.pit_base_layers,
        cfg.pit_base_from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        edge_mode,
        args.preserve_breaklines,
    )
    .map_err(|e| format!("pit_base surface error: {e}"))?;

    let mut loaded_seams: Vec<(TinMesh, TinMesh)> = Vec::with_capacity(cfg.seams.len());
    for seam in &cfg.seams {
        let roof_tin = load_surface_tin(
            Path::new(&seam.roof_source),
            &seam.roof_layers,
            seam.roof_from_3dface,
            &sanitize_cfg,
            args.max_edge_length,
            edge_mode,
            args.preserve_breaklines,
        )
        .map_err(|e| format!("seam '{}' roof error: {e}", seam.name))?;
        let floor_tin = load_surface_tin(
            Path::new(&seam.floor_source),
            &seam.floor_layers,
            seam.floor_from_3dface,
            &sanitize_cfg,
            args.max_edge_length,
            edge_mode,
            args.preserve_breaklines,
        )
        .map_err(|e| format!("seam '{}' floor error: {e}", seam.name))?;
        loaded_seams.push((roof_tin, floor_tin));
    }

    let seam_inputs: Vec<SeamInput<'_>> = cfg
        .seams
        .iter()
        .zip(loaded_seams.iter())
        .map(|(spec, (roof, floor))| SeamInput {
            name: &spec.name,
            roof,
            floor,
            sg: spec.sg,
            recovery: spec.recovery,
            cot: spec.cot,
        })
        .collect();

    let mut selected_polys: Vec<BoundaryPolygon> = Vec::new();
    let mut selected_labels: Vec<String> = Vec::new();
    if let Some(boundary_source) = &cfg.boundary_source {
        let (polys, labels, selection) = load_selected_boundaries(
            Path::new(boundary_source),
            args.clip_layer.as_deref(),
            &args.clip_ids,
            &args.clip_labels,
            args.close_tolerance,
            args.detect_holes,
            args.bulge_chord_error,
        )?;
        selected_polys = polys;
        selected_labels = labels;
        cfg.boundary_selection = selection;
    } else if cfg.per_boundary {
        return Err("--per-boundary requires --clip-boundary or boundary_source".to_string());
    }

    let boundaries_opt = if selected_polys.is_empty() {
        None
    } else {
        Some(selected_polys.as_slice())
    };

    let (rows, total) = if cfg.per_boundary {
        let mut rows: Vec<MultiSeamSrBlockReport> = Vec::with_capacity(selected_polys.len());
        let mut sum_excav = 0.0;
        let mut sum_coal_bcm = 0.0;
        let mut sum_coal_ton = 0.0;
        let mut sum_global_covered = 0.0;
        let mut sum_cut_footprint = 0.0;
        let mut sum_boundary_area = 0.0;
        let mut sum_global_uncovered = 0.0;
        let mut total_seams: Vec<SeamReport> = cfg
            .seams
            .iter()
            .map(|s| SeamReport {
                seam_name: s.name.clone(),
                sg: s.sg,
                recovery: s.recovery,
                cot_m: s.cot,
                coal_volume_bcm: 0.0,
                coal_tonnage_mt: 0.0,
                coal_area_m2: 0.0,
                below_cot_bcm: 0.0,
                below_cot_area_m2: 0.0,
                seam_covered_area_m2: 0.0,
                seam_uncovered_area_m2: 0.0,
                inverted_area_m2: 0.0,
                overlap_clamped_area_m2: 0.0,
            })
            .collect();
        let mut all_warnings: Vec<EngineeringWarning> = Vec::new();

        for (poly, label) in selected_polys.iter().zip(selected_labels.iter()) {
            let res = compute_multi_seam_sr(
                &topo_tin,
                &pit_base_tin,
                &seam_inputs,
                Some(std::slice::from_ref(poly)),
            )
            .map_err(|e| format!("SR calculation error on boundary '{label}': {e}"))?;
            let block = MultiSeamSrBlockReport::from_result(label.clone(), res);
            sum_excav += block.total_excavation_bcm;
            sum_coal_bcm += block.total_coal_bcm;
            sum_coal_ton += block.total_coal_ton;
            sum_global_covered += block.global_covered_area_m2;
            sum_cut_footprint += block.cut_footprint_area_m2;
            sum_boundary_area += block.boundary_area_m2.unwrap_or(0.0);
            sum_global_uncovered += block.global_uncovered_area_m2;
            for (tot_s, blk_s) in total_seams.iter_mut().zip(block.seams.iter()) {
                tot_s.coal_volume_bcm += blk_s.coal_volume_bcm;
                tot_s.coal_tonnage_mt += blk_s.coal_tonnage_mt;
                tot_s.coal_area_m2 += blk_s.coal_area_m2;
                tot_s.below_cot_bcm += blk_s.below_cot_bcm;
                tot_s.below_cot_area_m2 += blk_s.below_cot_area_m2;
                tot_s.seam_covered_area_m2 += blk_s.seam_covered_area_m2;
                tot_s.seam_uncovered_area_m2 += blk_s.seam_uncovered_area_m2;
                tot_s.inverted_area_m2 += blk_s.inverted_area_m2;
                tot_s.overlap_clamped_area_m2 += blk_s.overlap_clamped_area_m2;
            }
            for w in &block.warnings {
                all_warnings.push(EngineeringWarning {
                    severity: w.severity,
                    code: w.code.clone(),
                    message: format!("[{label}] {}", w.message),
                    affected_area_m2: w.affected_area_m2,
                });
            }
            rows.push(block);
        }

        let waste_bcm = (sum_excav - sum_coal_bcm).max(0.0);
        let stripping_ratio = if sum_coal_ton > SR_MIN_COAL_TON {
            Some(waste_bcm / sum_coal_ton)
        } else {
            None
        };
        let total = MultiSeamSrBlockReport {
            label: "TOTAL".to_string(),
            bench_label: None,
            min_z: None,
            max_z: None,
            total_excavation_bcm: sum_excav,
            total_coal_bcm: sum_coal_bcm,
            total_coal_ton: sum_coal_ton,
            waste_bcm,
            stripping_ratio,
            global_covered_area_m2: sum_global_covered,
            cut_footprint_area_m2: sum_cut_footprint,
            boundary_area_m2: Some(sum_boundary_area),
            global_uncovered_area_m2: sum_global_uncovered,
            seams: total_seams,
            warnings: all_warnings,
        };
        (rows, total)
    } else {
        let res = compute_multi_seam_sr(&topo_tin, &pit_base_tin, &seam_inputs, boundaries_opt)
            .map_err(|e| format!("Multi-Seam SR calculation failed: {e}"))?;
        let label = if selected_labels.len() == 1 {
            selected_labels[0].clone()
        } else {
            "GLOBAL".to_string()
        };
        let block = MultiSeamSrBlockReport::from_result(label, res);
        (vec![block.clone()], block)
    };

    let computed_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let report = MultiSeamSrReport {
        recipe: MultiSeamSrRecipe {
            computed_at_unix,
            config: cfg,
        },
        rows,
        total,
        elapsed_ms,
    };

    if let Some(out_csv) = &args.out_csv {
        write_multi_seam_sr_csv(out_csv, &report)
            .map_err(|e| format!("failed to write SR CSV report: {e}"))?;
    }

    if args.json {
        let json_str = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("failed to serialize SR JSON report: {e}"))?;
        println!("{json_str}");
    } else {
        print_sr_report_text(&report, args.out_csv.as_deref());
    }

    Ok(())
}

fn print_sr_report_text(report: &MultiSeamSrReport, out_csv: Option<&Path>) {
    println!("Multi-Seam Stripping Ratio Summary");
    println!("  Topo Surface:       {}", report.recipe.config.topo_source);
    println!(
        "  Pit Base Surface:   {}",
        report.recipe.config.pit_base_source
    );
    if report.rows.len() > 1 {
        println!("  Per-Boundary Breakdown ({} rows):", report.rows.len());
        for row in &report.rows {
            println!(
                "    {:<16} excav={:.3} BCM  coal={:.3} BCM ({:.3} MT)  waste={:.3} BCM  SR={} BCM/t  uncov={:.3} m^2",
                row.label,
                row.total_excavation_bcm,
                row.total_coal_bcm,
                row.total_coal_ton,
                row.waste_bcm,
                format_sr(row.stripping_ratio),
                row.global_uncovered_area_m2
            );
        }
    }
    let t = &report.total;
    println!("  Total ({}):", t.label);
    println!(
        "    Total Excavation: {:.3} BCM (pure cut)",
        t.total_excavation_bcm
    );
    println!("    Total Coal Vol:   {:.3} BCM", t.total_coal_bcm);
    println!("    Total Coal Ton:   {:.3} MT", t.total_coal_ton);
    println!("    Waste Volume:     {:.3} BCM", t.waste_bcm);
    println!(
        "    Stripping Ratio:  {} BCM/ton",
        format_sr(t.stripping_ratio)
    );
    println!("    Global Covered:   {:.3} m^2", t.global_covered_area_m2);
    println!("    Cut Footprint:    {:.3} m^2", t.cut_footprint_area_m2);
    if let Some(ba) = t.boundary_area_m2 {
        println!("    Boundary Area:    {ba:.3} m^2");
    }
    println!(
        "    Global Uncovered: {:.3} m^2",
        t.global_uncovered_area_m2
    );

    if !t.seams.is_empty() {
        println!("  Per-Seam Breakdown ({} seams):", t.seams.len());
        for s in &t.seams {
            println!(
                "    {:<14} coal={:.3} BCM ({:.3} MT)  below_cot={:.3} BCM  cov={:.3} m^2  uncov={:.3} m^2  inv={:.3} m^2  ovlp={:.3} m^2",
                s.seam_name,
                s.coal_volume_bcm,
                s.coal_tonnage_mt,
                s.below_cot_bcm,
                s.seam_covered_area_m2,
                s.seam_uncovered_area_m2,
                s.inverted_area_m2,
                s.overlap_clamped_area_m2
            );
        }
    }

    if !t.warnings.is_empty() {
        println!("  Engineering Warnings ({}):", t.warnings.len());
        for w in &t.warnings {
            let tag = match w.severity {
                Severity::Info => "[INFO]",
                Severity::Warning => "[WARNING]",
                Severity::HardWarning => "[HARD WARNING]",
            };
            println!(
                "    {} {} (affected={:.3} m^2): {}",
                tag, w.code, w.affected_area_m2, w.message
            );
        }
    }

    println!("  Duration:           {:.2} ms", report.elapsed_ms);
    if let Some(csv_path) = out_csv {
        println!("  Exported CSV:       {}", csv_path.display());
    }
}

pub fn run_overdig(args: &OverdigArgs) -> Result<(), String> {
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

    let actual_tin = load_surface_tin(
        &args.actual,
        &args.actual_layers,
        args.actual_from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        edge_mode,
        args.preserve_breaklines,
    )
    .map_err(|e| format!("actual surface error: {e}"))?;

    let design_tin = load_surface_tin(
        &args.design,
        &args.design_layers,
        args.design_from_3dface,
        &sanitize_cfg,
        args.max_edge_length,
        edge_mode,
        args.preserve_breaklines,
    )
    .map_err(|e| format!("design surface error: {e}"))?;

    let mut boundary_selection = BoundarySelection::None;
    let mut selected_polys: Vec<BoundaryPolygon> = Vec::new();
    let mut selected_labels: Vec<String> = Vec::new();

    if let Some(boundary_path) = &args.clip_boundary {
        let (polys, labels, selection) = load_selected_boundaries(
            boundary_path,
            args.clip_layer.as_deref(),
            &args.clip_ids,
            &args.clip_labels,
            args.close_tolerance,
            args.detect_holes,
            args.bulge_chord_error,
        )?;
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

    let (rows, total_row) = if args.per_boundary {
        let mut rows: Vec<OverdigRowReport> = Vec::with_capacity(selected_polys.len());
        let mut sum_od_area = 0.0;
        let mut sum_od_vol = 0.0;
        let mut sum_od_exc = 0.0;
        let mut sum_og_area = 0.0;
        let mut sum_og_net = 0.0;
        let mut sum_ud_area = 0.0;
        let mut sum_ud_vol = 0.0;
        let mut sum_ud_exc = 0.0;
        let mut sum_cov = 0.0;
        let mut sum_bnd = 0.0;
        let mut sum_uncov = 0.0;
        let mut sum_weighted_dz = 0.0;
        let mut min_dz: Option<f64> = None;
        let mut max_dz: Option<f64> = None;

        for (poly, label) in selected_polys.iter().zip(selected_labels.iter()) {
            let res = compute_overdig_underdig(
                &actual_tin,
                &design_tin,
                args.tolerance,
                Some(std::slice::from_ref(poly)),
            )
            .map_err(|e| format!("overdig error on boundary '{label}': {e}"))?;
            sum_od_area += res.overdig_area_m2;
            sum_od_vol += res.overdig_volume_bcm;
            sum_od_exc += res.overdig_excess_beyond_tol_bcm;
            sum_og_area += res.on_grade_area_m2;
            sum_og_net += res.on_grade_net_volume_bcm;
            sum_ud_area += res.underdig_area_m2;
            sum_ud_vol += res.underdig_volume_bcm;
            sum_ud_exc += res.underdig_excess_beyond_tol_bcm;
            sum_cov += res.covered_area_m2;
            sum_bnd += res.boundary_area_m2.unwrap_or(0.0);
            sum_uncov += res.uncovered_area_m2;
            if let Some(m) = res.mean_dz_m {
                sum_weighted_dz += m * res.covered_area_m2;
            }
            if let Some(mn) = res.min_dz_m {
                min_dz = Some(min_dz.map_or(mn, |cur| cur.min(mn)));
            }
            if let Some(mx) = res.max_dz_m {
                max_dz = Some(max_dz.map_or(mx, |cur| cur.max(mx)));
            }
            rows.push(OverdigRowReport::from_result(label.clone(), res));
        }

        let mean_dz_m = if sum_cov > 0.0 {
            Some(sum_weighted_dz / sum_cov)
        } else {
            None
        };
        let total_res = OverdigGeomResult {
            tolerance_m: args.tolerance,
            overdig_area_m2: sum_od_area,
            overdig_volume_bcm: sum_od_vol,
            overdig_excess_beyond_tol_bcm: sum_od_exc,
            on_grade_area_m2: sum_og_area,
            on_grade_net_volume_bcm: sum_og_net,
            underdig_area_m2: sum_ud_area,
            underdig_volume_bcm: sum_ud_vol,
            underdig_excess_beyond_tol_bcm: sum_ud_exc,
            covered_area_m2: sum_cov,
            boundary_area_m2: Some(sum_bnd),
            uncovered_area_m2: sum_uncov,
            min_dz_m: min_dz,
            max_dz_m: max_dz,
            mean_dz_m,
        };
        (rows, OverdigRowReport::from_result("TOTAL", total_res))
    } else {
        let res =
            compute_overdig_underdig(&actual_tin, &design_tin, args.tolerance, boundaries_opt)
                .map_err(|e| format!("overdig calculation failed: {e}"))?;
        let label = if selected_labels.len() == 1 {
            selected_labels[0].clone()
        } else {
            "GLOBAL".to_string()
        };
        let row = OverdigRowReport::from_result(label, res);
        (vec![row.clone()], row)
    };

    let grid_sanity = if let Some(cell_size) = args.grid_check {
        let exact_vol = compute_tin_volume(&actual_tin, &design_tin, boundaries_opt)
            .map_err(|e| format!("exact reference volume for grid check failed: {e}"))?;
        let grid = evaluate_grid_diff(&actual_tin, &design_tin, cell_size, boundaries_opt)
            .map_err(|e| format!("grid sanity check failed: {e}"))?;
        Some(GridSanitySummary::from_grid_diff(&grid, &exact_vol))
    } else {
        None
    };

    let computed_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let report = OverdigReport {
        recipe: OverdigRecipe {
            computed_at_unix,
            config: OverdigConfig {
                actual_source: args.actual.display().to_string(),
                design_source: args.design.display().to_string(),
                tolerance_m: args.tolerance,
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
        write_overdig_report_csv(out_csv, &report)
            .map_err(|e| format!("failed to write overdig CSV report: {e}"))?;
    }

    if args.json {
        let json_str = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("failed to serialize overdig JSON report: {e}"))?;
        println!("{json_str}");
    } else {
        print_overdig_report_text(&report, args.out_csv.as_deref());
    }

    Ok(())
}

fn print_overdig_report_text(report: &OverdigReport, out_csv: Option<&Path>) {
    println!(
        "Overdig / Underdig Summary (dz = Z_actual - Z_design, tolerance = +/-{:.3} m)",
        report.recipe.config.tolerance_m
    );
    println!("  Actual Surface:  {}", report.recipe.config.actual_source);
    println!("  Design Surface:  {}", report.recipe.config.design_source);
    if report.rows.len() > 1 {
        println!("  Per-Boundary Breakdown ({} rows):", report.rows.len());
        for row in &report.rows {
            println!(
                "    {:<16} overdig={:.3} BCM ({:.3} m^2)  on_grade={:.3} m^2  underdig={:.3} BCM ({:.3} m^2)  uncov={:.3} m^2",
                row.label,
                row.overdig_volume_bcm,
                row.overdig_area_m2,
                row.on_grade_area_m2,
                row.underdig_volume_bcm,
                row.underdig_area_m2,
                row.uncovered_area_m2
            );
        }
    }
    let t = &report.total;
    println!("  Total ({}):", t.label);
    println!(
        "    Overdig (dz < -tau):  {:.3} BCM (excess: {:.3} BCM, area: {:.3} m^2)",
        t.overdig_volume_bcm, t.overdig_excess_beyond_tol_bcm, t.overdig_area_m2
    );
    println!(
        "    On-Grade (|dz|<=tau): net {:.3} BCM (area: {:.3} m^2)",
        t.on_grade_net_volume_bcm, t.on_grade_area_m2
    );
    println!(
        "    Underdig (dz > +tau): {:.3} BCM (excess: {:.3} BCM, area: {:.3} m^2)",
        t.underdig_volume_bcm, t.underdig_excess_beyond_tol_bcm, t.underdig_area_m2
    );
    println!("    Covered Area:         {:.3} m^2", t.covered_area_m2);
    if let Some(ba) = t.boundary_area_m2 {
        println!("    Boundary Area:        {ba:.3} m^2");
    }
    println!("    Uncovered Area:       {:.3} m^2", t.uncovered_area_m2);
    if let (Some(mn), Some(mx), Some(mean)) = (t.min_dz_m, t.max_dz_m, t.mean_dz_m) {
        println!("    dz Stats (m):         min={mn:.4}  max={mx:.4}  mean={mean:.4}");
    }
    if let Some(g) = &report.grid_sanity {
        println!(
            "  Grid Sanity Check (cell={:.3} m, {}x{}): pos_vol={:.3} BCM  neg_vol={:.3} BCM  net={:.3} BCM",
            g.cell_size, g.nx, g.ny, g.cut_volume_bcm, g.fill_volume_bcm, g.net_volume_bcm
        );
    }
    println!("  Duration:             {:.2} ms", report.elapsed_ms);
    if let Some(csv_path) = out_csv {
        println!("  Exported CSV:         {}", csv_path.display());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parse_seam_arg_supports_unix_and_windows_paths() {
        let unix = parse_seam_arg("S1:/tmp/roof.dxf:/tmp/floor.dxf:1.3:0.95:0.5").unwrap();
        assert_eq!(unix.name, "S1");
        assert_eq!(unix.roof_source, "/tmp/roof.dxf");
        assert_eq!(unix.floor_source, "/tmp/floor.dxf");
        assert_eq!(unix.sg, 1.3);
        assert_eq!(unix.recovery, 0.95);
        assert_eq!(unix.cot, 0.5);

        let win =
            parse_seam_arg(r"SEAM_A:E:\data\roof.dxf:E:\data\floor.dxf:1.35:1.0:0.25").unwrap();
        assert_eq!(win.name, "SEAM_A");
        assert_eq!(win.roof_source, r"E:\data\roof.dxf");
        assert_eq!(win.floor_source, r"E:\data\floor.dxf");
        assert_eq!(win.sg, 1.35);
        assert_eq!(win.recovery, 1.0);
        assert_eq!(win.cot, 0.25);
    }
}
