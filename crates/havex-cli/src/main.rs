mod cmd_inspect;

use clap::{Parser, Subcommand};
use cmd_inspect::{run_inspect, run_sanitize, InspectArgs, SanitizeArgs};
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
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match &cli.command {
        Commands::Inspect(args) => run_inspect(args),
        Commands::Sanitize(args) => run_sanitize(args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
