//! Browser Game control extensions and disk permission help.

use crate::EmulatorApp;

pub(super) const DISK_WRITE_ACCESS_REASON: &str =
    "The browser has not granted write permission for this ADF.";

pub(super) fn has_active_library_game(_app: &EmulatorApp) -> bool {
    false
}

pub(super) fn render_capture_buttons(_app: &mut EmulatorApp, _ui: &mut egui::Ui) {}

pub(super) fn render_library_controls(_app: &mut EmulatorApp, _ui: &mut egui::Ui) {}
