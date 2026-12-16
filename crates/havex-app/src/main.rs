//! Havex desktop GUI application entrypoint (`eframe`/`egui` + `egui_dock` + `havex-render`).

fn main() -> Result<(), eframe::Error> {
    havex_app::app::run_desktop_app()
}
