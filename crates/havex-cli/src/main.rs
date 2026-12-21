mod cmd_benchmark;
mod cmd_contour;
mod cmd_export;
mod cmd_inspect;
mod cmd_plan_review;
mod cmd_section;
mod cmd_tin;
mod cmd_volume;

use clap::{Parser, Subcommand};
use cmd_benchmark::{run_verify_benchmark, VerifyBenchmarkArgs};
use cmd_contour::{run_contour, run_pick, ContourArgs, PickArgs};
use cmd_export::{run_export, ExportArgs};
use cmd_inspect::{run_inspect, run_sanitize, InspectArgs, SanitizeArgs};
use cmd_plan_review::{run_plan_review, PlanReviewArgs};
use cmd_section::{run_section, SectionArgs};
use cmd_tin::{run_build_tin, BuildTinArgs};
use cmd_volume::{run_overdig, run_sr, run_volume, OverdigArgs, SrArgs, VolumeArgs};
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(
    name = "havex-cli",
    version,
    about = "Havex headless mining spatial CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Inspect an input DXF, CSV, or `.dat` file and emit a diagnostic report.
    Inspect(InspectArgs),
    /// Parse and run deterministic sanitization on an input DXF, CSV, or `.dat` file.
    Sanitize(SanitizeArgs),
    /// Build, filter, clip, and export a 2.5D TIN mesh from survey data or `3DFACE` meshes.
    BuildTin(Box<BuildTinArgs>),
    /// Compute Exact TIN-to-TIN Cut/Fill volume between two surfaces with optional boundary & grid check.
    Volume(Box<VolumeArgs>),
    /// Compute analytical Multi-Seam Stripping Ratio (BCM/ton) with clamping and Cut-off Thickness (CoT).
    Sr(Box<SrArgs>),
    /// Compute analytical Overdig / On-Grade / Underdig volumes and areas against vertical tolerance.
    Overdig(Box<OverdigArgs>),
    /// Run a golden benchmark suite manifest and emit Phase 1 Gate verification reports.
    VerifyBenchmark(VerifyBenchmarkArgs),
    /// Extract vector elevation contours (isolines) from a surface TIN and optionally export to DXF.
    Contour(Box<ContourArgs>),
    /// Perform exact `f64` CPU raycast picking (vertical or 3D ray) against a surface TIN.
    Pick(Box<PickArgs>),
    /// Slice single or batch perpendicular cross-sections across one or more TIN surfaces/seams.
    Section(Box<SectionArgs>),
    /// Export TIN (`3DFACE`), contours, or cross-sections (DXF 2D/3D & CSV) from files or `.havex/` projects.
    Export(Box<ExportArgs>),
    /// Run Exact TIN-to-TIN 3-surface Plan Review (Cut/Fill) and export Report or Havvr Viewer (`rc-viewer/2`) ZIP.
    PlanReview(Box<PlanReviewArgs>),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result: Result<bool, String> = match &cli.command {
        Commands::Inspect(args) => run_inspect(args).map(|()| true).map_err(|e| e.to_string()),
        Commands::Sanitize(args) => run_sanitize(args).map(|()| true).map_err(|e| e.to_string()),
        Commands::BuildTin(args) => run_build_tin(args).map(|()| true),
        Commands::Volume(args) => run_volume(args).map(|()| true),
        Commands::Sr(args) => run_sr(args).map(|()| true),
        Commands::Overdig(args) => run_overdig(args).map(|()| true),
        Commands::VerifyBenchmark(args) => run_verify_benchmark(args),
        Commands::Contour(args) => run_contour(args).map(|()| true),
        Commands::Pick(args) => run_pick(args).map(|()| true),
        Commands::Section(args) => run_section(args).map(|()| true),
        Commands::Export(args) => run_export(args).map(|()| true),
        Commands::PlanReview(args) => run_plan_review(args).map(|()| true),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
