//! Reports from the host storage boundaries.

use crate::host_commands::StorageFailure;
use crate::EmulatorApp;

impl EmulatorApp {
    pub(crate) fn render_storage_reports(&mut self, ui: &mut egui::Ui, max_height: f32) {
        if self.host.storage_reports.reports.is_empty() {
            return;
        }
        let was_open = self.host.storage_panel_open;
        ui.horizontal(|ui| {
            ui.strong("Storage errors");
            self.host.storage_panel_open ^= ui
                .button(if was_open { "Hide" } else { "Show" })
                .on_hover_text("Show or hide recent storage errors.")
                .clicked();
        });
        if was_open {
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(max_height)
                .show(ui, |ui| {
                    for failure in &self.host.storage_reports.reports {
                        render_failure(ui, failure);
                        ui.separator();
                    }
                });
        }
    }
}

fn render_failure(ui: &mut egui::Ui, failure: &StorageFailure) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(&failure.operation);
        if let Some(drive) = failure.drive {
            ui.label(format!("DF{drive}"));
        }
        if let Some(medium) = &failure.medium {
            ui.label(medium);
        }
    });
    ui.label(&failure.cause);
    ui.label(failure.outcome.label());
}
