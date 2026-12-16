use clap::{Args, ValueEnum};
use havex_domain::{SanitizeConfig, ZAggregationRule};
use havex_io::{
    read_ascii_file, read_dxf_file, sanitize_raw_data, AsciiFormatConfig, DiagnosticReport,
    DxfReadOptions, IoError, RawImportData,
};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum InputFormat {
    Auto,
    Dxf,
    Csv,
    Dat,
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
    /// Print diagnostic report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
    /// Optional path to write JSON diagnostic report.
    #[arg(long)]
    pub report_out: Option<PathBuf>,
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
    /// Print diagnostic report as JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
    /// Optional path to write JSON diagnostic report.
    #[arg(long)]
    pub report_out: Option<PathBuf>,
}

pub fn run_inspect(args: &InspectArgs) -> Result<(), IoError> {
    let (_raw, report) = load_input(&args.input, args.format, args.bulge_chord_error)?;
    emit_report(&report, args.json, args.report_out.as_deref())
}

pub fn run_sanitize(args: &SanitizeArgs) -> Result<(), IoError> {
    let (raw, mut report) = load_input(&args.input, args.format, args.bulge_chord_error)?;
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

fn load_input(
    path: &Path,
    format: InputFormat,
    bulge_chord_error: f64,
) -> Result<(RawImportData, DiagnosticReport), IoError> {
    let resolved = match format {
        InputFormat::Auto => infer_format(path),
        other => other,
    };
    match resolved {
        InputFormat::Dxf => read_dxf_file(path, &DxfReadOptions { bulge_chord_error }),
        InputFormat::Csv | InputFormat::Auto => {
            read_ascii_file(path, &AsciiFormatConfig::csv_xyz())
        }
        InputFormat::Dat => read_ascii_file(path, &AsciiFormatConfig::dat_survey()),
    }
}

fn infer_format(path: &Path) -> InputFormat {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("dxf") => InputFormat::Dxf,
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
