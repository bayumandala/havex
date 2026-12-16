mod cmd_inspect;
mod cmd_tin;
mod cmd_volume;

use clap::{Parser, Subcommand};
use cmd_inspect::{run_inspect, run_sanitize, InspectArgs, SanitizeArgs};
use cmd_tin::{run_build_tin, BuildTinArgs};
use cmd_volume::{run_volume, VolumeArgs};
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
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result: Result<(), String> = match &cli.command {
        Commands::Inspect(args) => run_inspect(args).map_err(|e| e.to_string()),
        Commands::Sanitize(args) => run_sanitize(args).map_err(|e| e.to_string()),
        Commands::BuildTin(args) => run_build_tin(args),
        Commands::Volume(args) => run_volume(args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
