use clap::{Args, ValueEnum};
use havex_domain::{SanitizeConfig, ZAggregationRule};
use havex_geom::BoundaryFeature;
use havex_io::{
    extract_boundary_features_with_mode, read_ascii_file, read_dgn_file, read_dxf_file,
    sanitize_raw_data, AsciiFormatConfig, BoundaryHoleMode, Delimiter, DgnReadOptions,
    DiagnosticReport, DxfReadOptions, IoError, RawImportData,
};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum InputFormat {
    Auto,
    Dxf,
    Dgn,
    Csv,
    Dat,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DelimiterArg {
    Auto,
    Comma,
    Semicolon,
    Tab,
    Whitespace,
}

impl From<DelimiterArg> for Delimiter {
    fn from(value: DelimiterArg) -> Self {
        match value {
            DelimiterArg::Auto => Self::Auto,
            DelimiterArg::Comma => Self::Comma,
            DelimiterArg::Semicolon => Self::Semicolon,
            DelimiterArg::Tab => Self::Tab,
            DelimiterArg::Whitespace => Self::Whitespace,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ZRuleArg {
    Average,
    Min,
    Max,
    Flag,
}

impl From<ZRuleArg> for ZAggregationRule {
    fn from(value: ZRuleArg) -> Self {
        match value {
            ZRuleArg::Average => Self::Average,
            ZRuleArg::Min => Self::Min,
            ZRuleArg::Max => Self::Max,
            ZRuleArg::Flag => Self::Flag,
        }
    }
}

/// Optional overrides for ASCII/CSV/`.dat` column mapping and delimiter.
#[derive(Debug, Clone, Default, Args)]
pub struct AsciiOverrideArgs {
    /// Override field delimiter for ASCII/CSV/`.dat` input.
    #[arg(long, value_enum)]
    pub delimiter: Option<DelimiterArg>,
    /// Zero-based column index for X (Easting).
    #[arg(long)]
    pub x_col: Option<usize>,
    /// Zero-based column index for Y (Northing).
    #[arg(long)]
    pub y_col: Option<usize>,
    /// Zero-based column index for Z (Elevation/RL).
    #[arg(long)]
    pub z_col: Option<usize>,
    /// Zero-based column index for Code/Layer.
    #[arg(long)]
    pub layer_col: Option<usize>,
    /// Zero-based column index for StringID.
    #[arg(long)]
    pub string_id_col: Option<usize>,
    /// Explicitly declare whether the first data row is a header (`true` or `false`).
    #[arg(long)]
    pub has_header: Option<bool>,
}

impl AsciiOverrideArgs {
    fn apply_to(&self, cfg: &mut AsciiFormatConfig) {
        if let Some(d) = self.delimiter {
            cfg.delimiter = d.into();
        }
        if let Some(c) = self.x_col {
            cfg.columns.x_col = c;
        }
        if let Some(c) = self.y_col {
            cfg.columns.y_col = c;
        }
        if let Some(c) = self.z_col {
            cfg.columns.z_col = c;
        }
        if let Some(c) = self.layer_col {
            cfg.columns.layer_col = Some(c);
        }
        if let Some(c) = self.string_id_col {
            cfg.columns.string_id_col = Some(c);
        }
        if let Some(h) = self.has_header {
            cfg.has_header = Some(h);
        }
    }
}

#[derive(Debug, Args)]
pub struct InspectArgs {
    /// Input file path (DXF ASCII, CSV, or `.dat`).
    pub input: PathBuf,
    /// Input format override (default: infer from file extension).
    #[arg(long, value_enum, default_value_t = InputFormat::Auto)]
    pub format: InputFormat,
    /// Maximum chord error (m) for DXF `LWPOLYLINE` BULGE tessellation.
    #[arg(long, default_value_t = 0.05)]
    pub bulge_chord_error: f64,
    #[command(flatten)]
    pub ascii: AsciiOverrideArgs,
    /// Print diagnostic report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
    /// Optional path to write JSON diagnostic report.
    #[arg(long)]
    pub report_out: Option<PathBuf>,
    /// Auto-detect and list all closed 2D boundary polygon features in the input.
    #[arg(long)]
    pub list_boundaries: bool,
    /// Maximum 2D distance (m) between first and last vertex to auto-detect a closed loop.
    #[arg(long, default_value_t = 0.01)]
    pub close_tolerance: f64,
    /// Enable even-odd nesting to treat nested closed rings as interior holes (default: independent features).
    #[arg(long)]
    pub detect_holes: bool,
}

#[derive(Debug, Args)]
pub struct SanitizeArgs {
    /// Input file path (DXF ASCII, CSV, or `.dat`).
    pub input: PathBuf,
    /// Input format override (default: infer from file extension).
    #[arg(long, value_enum, default_value_t = InputFormat::Auto)]
    pub format: InputFormat,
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
    #[command(flatten)]
    pub ascii: AsciiOverrideArgs,
    /// Print diagnostic report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
    /// Optional path to write JSON diagnostic report.
    #[arg(long)]
    pub report_out: Option<PathBuf>,
    /// Auto-detect and list all closed 2D boundary polygon features in the input.
    #[arg(long)]
    pub list_boundaries: bool,
    /// Maximum 2D distance (m) between first and last vertex to auto-detect a closed loop.
    #[arg(long, default_value_t = 0.01)]
    pub close_tolerance: f64,
    /// Enable even-odd nesting to treat nested closed rings as interior holes (default: independent features).
    #[arg(long)]
    pub detect_holes: bool,
}

#[derive(Serialize)]
struct InspectBoundariesOutput<'a> {
    report: &'a DiagnosticReport,
    boundaries: &'a [BoundaryFeature],
}

pub fn run_inspect(args: &InspectArgs) -> Result<(), IoError> {
    let (raw, report) = load_input(
        &args.input,
        args.format,
        args.bulge_chord_error,
        &args.ascii,
    )?;

    if !args.list_boundaries {
        return emit_report(&report, args.json, args.report_out.as_deref());
    }

    let hole_mode = if args.detect_holes {
        BoundaryHoleMode::AutoNestedHoles
    } else {
        BoundaryHoleMode::Independent
    };
    let boundaries =
        extract_boundary_features_with_mode(&raw, None, args.close_tolerance, hole_mode)?;
    let wrapper = InspectBoundariesOutput {
        report: &report,
        boundaries: &boundaries,
    };
    let json_text = serde_json::to_string_pretty(&wrapper)
        .map_err(|e| IoError::InvalidConfig(format!("failed to serialize report: {e}")))?;

    if let Some(out_path) = args.report_out.as_deref() {
        fs::write(out_path, &json_text)?;
    }

    if args.json {
        println!("{json_text}");
    } else {
        print!("{}", report.summary_text());
        println!("\nBoundary Features ({} detected):", boundaries.len());
        if boundaries.is_empty() {
            println!("  (none)");
        } else {
            println!(
                "  {:<4} {:<18} {:<16} {:>5} {:>14}  AABB (E_min..E_max, N_min..N_max)",
                "ID", "Label", "Layer", "Holes", "Area (m^2)"
            );
            for feat in &boundaries {
                println!(
                    "  {:<4} {:<18} {:<16} {:>5} {:>14.3}  [{:.3}..{:.3}, {:.3}..{:.3}]",
                    feat.id,
                    feat.label,
                    feat.source_layer,
                    feat.polygon.holes.len(),
                    feat.area_2d,
                    feat.aabb.min.x,
                    feat.aabb.max.x,
                    feat.aabb.min.y,
                    feat.aabb.max.y,
                );
            }
        }
    }
    Ok(())
}

pub fn run_sanitize(args: &SanitizeArgs) -> Result<(), IoError> {
    let (raw, mut report) = load_input(
        &args.input,
        args.format,
        args.bulge_chord_error,
        &args.ascii,
    )?;
    let cfg = SanitizeConfig {
        snap_tolerance: args.snap_tolerance,
        z_aggregation: args.z_rule.into(),
        z_conflict_threshold: args.z_conflict_threshold,
        breakline_z_warning_threshold: args.breakline_z_warning,
        min_z: args.min_z,
        max_z: args.max_z,
        reject_zero_z: args.reject_zero_z,
        bulge_chord_error: args.bulge_chord_error,
        ..SanitizeConfig::default()
    };
    let sanitized = sanitize_raw_data(&raw, &cfg, &mut report)?;
    if args.list_boundaries {
        let hole_mode = if args.detect_holes {
            BoundaryHoleMode::AutoNestedHoles
        } else {
            BoundaryHoleMode::Independent
        };
        let boundaries =
            extract_boundary_features_with_mode(&raw, None, args.close_tolerance, hole_mode)?;
        let wrapper = InspectBoundariesOutput {
            report: &report,
            boundaries: &boundaries,
        };
        let json_text = serde_json::to_string_pretty(&wrapper)
            .map_err(|e| IoError::InvalidConfig(format!("failed to serialize report: {e}")))?;
        if let Some(out_path) = args.report_out.as_deref() {
            fs::write(out_path, &json_text)?;
        }
        if args.json {
            println!("{json_text}");
        } else {
            print!("{}", report.summary_text());
            println!(
                "Sanitized Output: {} unique vertices, {} breakline segments, {} valid triangles",
                sanitized.vertices.len(),
                sanitized.breaklines.len(),
                sanitized.mesh.triangle_count()
            );
            println!("\nBoundary Features ({} detected):", boundaries.len());
            if boundaries.is_empty() {
                println!("  (none)");
            } else {
                println!(
                    "  {:<4} {:<18} {:<16} {:>5} {:>14}  AABB (E_min..E_max, N_min..N_max)",
                    "ID", "Label", "Layer", "Holes", "Area (m^2)"
                );
                for feat in &boundaries {
                    println!(
                        "  {:<4} {:<18} {:<16} {:>5} {:>14.3}  [{:.3}..{:.3}, {:.3}..{:.3}]",
                        feat.id,
                        feat.label,
                        feat.source_layer,
                        feat.polygon.holes.len(),
                        feat.area_2d,
                        feat.aabb.min.x,
                        feat.aabb.max.x,
                        feat.aabb.min.y,
                        feat.aabb.max.y,
                    );
                }
            }
        }
        return Ok(());
    }
    emit_report(&report, args.json, args.report_out.as_deref())?;
    if !args.json {
        println!(
            "Sanitized Output: {} unique vertices, {} breakline segments, {} valid triangles",
            sanitized.vertices.len(),
            sanitized.breaklines.len(),
            sanitized.mesh.triangle_count()
        );
    }
    Ok(())
}

pub(crate) fn load_input(
    path: &Path,
    format: InputFormat,
    bulge_chord_error: f64,
    ascii_overrides: &AsciiOverrideArgs,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let resolved = match format {
        InputFormat::Auto => infer_format(path),
        other => other,
    };
    match resolved {
        InputFormat::Dxf => read_dxf_file(path, &DxfReadOptions { bulge_chord_error }),
        InputFormat::Dgn => read_dgn_file(path, &DgnReadOptions::default()),
        InputFormat::Csv | InputFormat::Auto => {
            let mut cfg = AsciiFormatConfig::csv_xyz();
            ascii_overrides.apply_to(&mut cfg);
            read_ascii_file(path, &cfg)
        }
        InputFormat::Dat => {
            let mut cfg = AsciiFormatConfig::dat_survey();
            ascii_overrides.apply_to(&mut cfg);
            read_ascii_file(path, &cfg)
        }
    }
}

fn infer_format(path: &Path) -> InputFormat {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("dxf") => InputFormat::Dxf,
        Some("dgn") => InputFormat::Dgn,
        Some("dat") => InputFormat::Dat,
        _ => InputFormat::Csv,
    }
}

fn emit_report(
    report: &DiagnosticReport,
    as_json: bool,
    report_out: Option<&Path>,
) -> Result<(), IoError> {
    let json_text = serde_json::to_string_pretty(report)
        .map_err(|e| IoError::InvalidConfig(format!("failed to serialize report: {e}")))?;

    if let Some(out_path) = report_out {
        fs::write(out_path, &json_text)?;
    }
    if as_json {
        println!("{json_text}");
    } else {
        print!("{}", report.summary_text());
    }
    Ok(())
}
