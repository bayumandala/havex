//! Havex desktop GUI application entrypoint (`eframe`/`egui` + `egui_dock` + `havex-render`).

use std::path::PathBuf;

fn main() -> Result<(), eframe::Error> {
    let startup_path = std::env::args_os().nth(1).map(PathBuf::from);
    havex_app::app::run_desktop_app_with_startup_path(startup_path)
}
