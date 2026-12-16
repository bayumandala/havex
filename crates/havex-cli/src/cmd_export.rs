use crate::cmd_section::{
    build_section_dxf_options, execute_section_slicing, load_project_tin_surfaces,
    load_tin_surface, SectionArgs, SectionDxfModeArg, SectionExecutionResult,
};
use crate::cmd_tin::EdgeModeArg;
use clap::{Args, ValueEnum};
use havex_domain::SanitizeConfig;
use havex_geom::{extract_contours, ContourOptions};
use havex_io::{
    write_batch_sections_csv, write_batch_sections_dxf, write_contours_dxf_with_mode,
    write_section_csv, write_section_dxf, write_tin_dxf_3dface_with_breaklines, ContourDxfMode,
};
use serde::Serialize;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ExportKindArg {
    /// Export TIN mesh as ASCII DXF R12 `3DFACE` entities.
    #[value(name = "tin-dxf")]
    TinDxf,
    /// Extract elevation contours and export as ASCII DXF (`LWPOLYLINE` or `3D POLYLINE`).
    #[value(name = "contour-dxf")]
    ContourDxf,
    /// Slice single or batch cross-section and export as ASCII DXF (2D sheet or 3D UTM).
    #[value(name = "section-dxf")]
    SectionDxf,
    /// Slice single or batch cross-section and export sampled points as CSV.
    #[value(name = "section-csv")]
    SectionCsv,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ContourDxfModeArg {
    /// 2D `LWPOLYLINE` with elevation in group code `38`.
    #[value(name = "lwpolyline")]
    LwPolyline,
    /// Classic R12 3D `POLYLINE` + `VERTEX` + `SEQEND`.
    #[value(name = "3dpolyline")]
    Polyline3D,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// Export artifact type (`tin-dxf`, `contour-dxf`, `section-dxf`, `section-csv`).
    #[arg(long, value_enum)]
    pub kind: ExportKindArg,
    /// Output file path.
    #[arg(long)]
    pub out: PathBuf,
    /// Input surface file path (DXF ASCII, CSV, or `.dat`) for `tin-dxf`/`contour-dxf` or single-surface section.
    #[arg(long)]
    pub input: Option<PathBuf>,
    /// Optional `.havex/` project directory to export from.
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Optional comma-separated layer IDs or names when exporting from `--project`.
    #[arg(long, value_delimiter = ',')]
    pub project_layers: Vec<String>,
    /// Repeatable surface input (`PATH` or `NAME=PATH`) for `section-dxf` / `section-csv`.
    #[arg(long = "surface")]
    pub surfaces: Vec<String>,
    /// Optional Topo surface path for multi-seam section export.
    #[arg(long)]
    pub topo: Option<PathBuf>,
    /// Optional Pit Base surface path for multi-seam section export.
    #[arg(long)]
    pub pit_base: Option<PathBuf>,
    /// Repeatable seam specification (`NAME=ROOF_PATH,FLOOR_PATH`) for multi-seam section export.
    #[arg(long = "seam")]
    pub seams: Vec<String>,
    /// Force building input TIN directly from `3DFACE` triangles.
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
    /// DXF layer name for `tin-dxf` `3DFACE` export.
    #[arg(long, default_value = "HAVEX_TIN")]
    pub layer_name: String,
    /// Optional DXF layer name to also export breaklines as `LINE` entities in `tin-dxf`.
    #[arg(long)]
    pub breakline_layer: Option<String>,
    /// Contour vertical interval in meters (required for `contour-dxf`).
    #[arg(long)]
    pub contour_interval: Option<f64>,
    /// Optional major (index) contour interval in meters.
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
    /// DXF entity mode for `contour-dxf` (`lwpolyline` or `3dpolyline`).
    #[arg(long, value_enum, default_value_t = ContourDxfModeArg::LwPolyline)]
    pub contour_mode: ContourDxfModeArg,
    /// Single cross-section cut line (`e1,n1;e2,n2;...`) for `section-dxf`/`section-csv`.
    #[arg(long, allow_hyphen_values = true)]
    pub line: Option<String>,
    /// Single cross-section cut line file for `section-dxf`/`section-csv`.
    #[arg(long)]
    pub line_file: Option<PathBuf>,
    /// Batch baseline polyline (`e1,n1;e2,n2;...`) for `section-dxf`/`section-csv`.
    #[arg(long, allow_hyphen_values = true)]
    pub baseline: Option<String>,
    /// Batch baseline polyline file for `section-dxf`/`section-csv`.
    #[arg(long)]
    pub baseline_file: Option<PathBuf>,
    /// Batch station interval in meters.
    #[arg(long)]
    pub interval: Option<f64>,
    /// Batch symmetric corridor width in meters.
    #[arg(long)]
    pub width: Option<f64>,
    /// Batch left corridor width in meters.
    #[arg(long)]
    pub left_width: Option<f64>,
    /// Batch right corridor width in meters.
    #[arg(long)]
    pub right_width: Option<f64>,
    /// Batch start station offset in meters.
    #[arg(long, default_value_t = 0.0)]
    pub start_station: f64,
    /// Include baseline end station in batch mode.
    #[arg(long)]
    pub include_end: bool,
    /// Section identifier for single-section CSV export.
    #[arg(long, default_value = "SEC_001")]
    pub section_id: String,
    /// Cross-section DXF coordinate mode (`2d` sheet or `3d` UTM).
    #[arg(long, value_enum, default_value_t = SectionDxfModeArg::Utm3D)]
    pub dxf_mode: SectionDxfModeArg,
    /// Vertical exaggeration multiplier for `--dxf-mode 2d`.
    #[arg(long, default_value_t = 1.0)]
    pub ve: f64,
    /// Row spacing in meters for batch `--dxf-mode 2d` (`0` = auto).
    #[arg(long, default_value_t = 0.0)]
    pub row_spacing: f64,
    /// Column spacing in meters for batch `--dxf-mode 2d` (`0` = auto).
    #[arg(long, default_value_t = 0.0)]
    pub col_spacing: f64,
    /// Columns per row for batch `--dxf-mode 2d`.
    #[arg(long, default_value_t = 1)]
    pub columns: usize,
    /// Optional DXF layer name prefix for `section-dxf`.
    #[arg(long)]
    pub layer_prefix: Option<String>,
    /// Print export summary as JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Serialize)]
struct ExportSummaryReport {
    kind: String,
    output: String,
    entity_count: usize,
    elapsed_ms: f64,
}

pub fn run_export(args: &ExportArgs) -> Result<(), String> {
    let start = Instant::now();
    let (kind_label, entity_count) = match args.kind {
        ExportKindArg::TinDxf => {
            let surface = resolve_single_tin(args)?;
            write_tin_dxf_3dface_with_breaklines(
                &args.out,
                &surface.mesh,
                &args.layer_name,
                args.breakline_layer.as_deref(),
            )
            .map_err(|e| format!("failed to write TIN DXF: {e}"))?;
            ("tin-dxf", surface.mesh.triangles.len())
        }
        ExportKindArg::ContourDxf => {
            let interval = args.contour_interval.ok_or_else(|| {
                "--contour-interval is required for --kind contour-dxf".to_string()
            })?;
            let surface = resolve_single_tin(args)?;
            let opts = ContourOptions {
                interval,
                major_interval: args.major_interval,
                z_min: args.z_min,
                z_max: args.z_max,
            };
            let result = extract_contours(&surface.mesh, &opts)
                .map_err(|e| format!("contour extraction failed: {e}"))?;
            let mode = match args.contour_mode {
                ContourDxfModeArg::LwPolyline => ContourDxfMode::LwPolyline,
                ContourDxfModeArg::Polyline3D => ContourDxfMode::Polyline3D,
            };
            write_contours_dxf_with_mode(
                &args.out,
                &result.polylines,
                &args.major_layer,
                &args.minor_layer,
                mode,
            )
            .map_err(|e| format!("failed to write contour DXF: {e}"))?;
            ("contour-dxf", result.polylines.len())
        }
        ExportKindArg::SectionDxf => {
            let sec_args = to_section_args(args);
            let dxf_opts = build_section_dxf_options(
                args.dxf_mode,
                args.ve,
                args.row_spacing,
                args.col_spacing,
                args.columns,
                args.layer_prefix.clone(),
            )?;
            let (exec, _, _) = execute_section_slicing(&sec_args)?;
            let count = match &exec {
                SectionExecutionResult::Single { profiles, .. } => {
                    write_section_dxf(&args.out, profiles, &dxf_opts)
                        .map_err(|e| format!("failed to write section DXF: {e}"))?;
                    profiles.iter().map(|p| p.segments.len()).sum()
                }
                SectionExecutionResult::Batch { items } => {
                    write_batch_sections_dxf(&args.out, items, &dxf_opts)
                        .map_err(|e| format!("failed to write batch section DXF: {e}"))?;
                    items
                        .iter()
                        .flat_map(|it| it.profiles.iter())
                        .map(|p| p.segments.len())
                        .sum()
                }
            };
            ("section-dxf", count)
        }
        ExportKindArg::SectionCsv => {
            let sec_args = to_section_args(args);
            let (exec, _, _) = execute_section_slicing(&sec_args)?;
            let count = match &exec {
                SectionExecutionResult::Single {
                    section_id,
                    profiles,
                    multi_seam,
                } => {
                    let seams = multi_seam
                        .as_ref()
                        .map_or(&[][..], |ms| ms.seams.as_slice());
                    write_section_csv(&args.out, section_id, None, profiles, seams)
                        .map_err(|e| format!("failed to write section CSV: {e}"))?;
                    profiles
                        .iter()
                        .flat_map(|p| p.segments.iter())
                        .map(|s| s.samples.len())
                        .sum()
                }
                SectionExecutionResult::Batch { items } => {
                    write_batch_sections_csv(&args.out, items)
                        .map_err(|e| format!("failed to write batch section CSV: {e}"))?;
                    items
                        .iter()
                        .flat_map(|it| it.profiles.iter())
                        .flat_map(|p| p.segments.iter())
                        .map(|s| s.samples.len())
                        .sum()
                }
            };
            ("section-csv", count)
        }
    };

    let report = ExportSummaryReport {
        kind: kind_label.to_string(),
        output: args.out.display().to_string(),
        entity_count,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
    };

    if args.json {
        let json_str = serde_json::to_string_pretty(&report)
            .map_err(|e| format!("failed to serialize export summary JSON: {e}"))?;
        println!("{json_str}");
    } else {
        println!("Export Summary ({})", report.kind);
        println!("  Output:   {}", report.output);
        println!("  Entities: {}", report.entity_count);
        println!("  Duration: {:.2} ms", report.elapsed_ms);
    }

    Ok(())
}

fn resolve_single_tin(args: &ExportArgs) -> Result<crate::cmd_section::LoadedTinSurface, String> {
    match (&args.input, &args.project) {
        (Some(_), Some(_)) => Err("specify either --input OR --project, not both".to_string()),
        (Some(path), None) => {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("SURFACE");
            load_tin_surface(
                name,
                path,
                args.from_3dface,
                &SanitizeConfig::default(),
                args.max_edge_length,
                args.edge_mode,
                args.preserve_breaklines,
            )
        }
        (None, Some(project_dir)) => {
            let mut surfaces = load_project_tin_surfaces(project_dir, &args.project_layers)?;
            if surfaces.len() > 1 {
                return Err(format!(
                    "project contains {} TIN layers; specify --project-layers to select one",
                    surfaces.len()
                ));
            }
            Ok(surfaces.remove(0))
        }
        (None, None) => Err("specify --input <file> or --project <dir>".to_string()),
    }
}

fn to_section_args(args: &ExportArgs) -> SectionArgs {
    let mut surfaces = args.surfaces.clone();
    if let Some(ref input) = args.input {
        surfaces.push(input.display().to_string());
    }
    SectionArgs {
        surfaces,
        project: args.project.clone(),
        project_layers: args.project_layers.clone(),
        topo: args.topo.clone(),
        pit_base: args.pit_base.clone(),
        seams: args.seams.clone(),
        from_3dface: args.from_3dface,
        max_edge_length: args.max_edge_length,
        edge_mode: args.edge_mode,
        preserve_breaklines: args.preserve_breaklines,
        line: args.line.clone(),
        line_file: args.line_file.clone(),
        baseline: args.baseline.clone(),
        baseline_file: args.baseline_file.clone(),
        interval: args.interval,
        width: args.width,
        left_width: args.left_width,
        right_width: args.right_width,
        start_station: args.start_station,
        include_end: args.include_end,
        section_id: args.section_id.clone(),
        out_csv: None,
        out_dxf: None,
        dxf_mode: args.dxf_mode,
        ve: args.ve,
        row_spacing: args.row_spacing,
        col_spacing: args.col_spacing,
        columns: args.columns,
        layer_prefix: args.layer_prefix.clone(),
        json: args.json,
    }
}
