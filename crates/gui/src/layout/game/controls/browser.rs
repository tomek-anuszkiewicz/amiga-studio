//! Browser Game control extensions and disk permission help.

use crate::EmulatorApp;

pub(super) const DISK_WRITE_ACCESS_REASON: &str =
    "Another mount holds the writable reservation for this disk.";

pub(super) fn has_active_library_game(app: &EmulatorApp) -> bool {
    app.player.active_configuration.is_some()
}

pub(super) fn render_capture_buttons(_app: &mut EmulatorApp, _ui: &mut egui::Ui) {}

pub(super) fn render_saved_progress(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    if ui
        .add_enabled(!app.player.busy, egui::Button::new("Save"))
        .clicked()
    {
        app.save_package_progress("ordinary");
    }
}
