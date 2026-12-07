//! Reports from the host storage boundaries.

use crate::host_commands::StorageFailure;
use crate::EmulatorApp;

impl EmulatorApp {
    pub(crate) fn render_storage_exhaustion(&mut self, ctx: &egui::Context) {
        let Some(failure) = &self.host.storage_reports.exhausted else {
            return;
        };
        let mut close = false;
        egui::Modal::new(egui::Id::unique("storage-exhausted")).show(ctx, |ui| {
            ui.heading("Storage space exhausted");
            render_failure(ui, failure);
            #[cfg(target_arch = "wasm32")]
            ui.label("The game will try to close this tab. If it stays open, close it yourself.");
            #[cfg(not(target_arch = "wasm32"))]
            ui.label("The application will close after pending disk writes finish.");
            close = ui.button("OK").clicked();
        });
        if close {
            self.host.storage_reports.exhausted = None;
            #[cfg(not(target_arch = "wasm32"))]
            self.close_after_storage_failure();
            #[cfg(target_arch = "wasm32")]
            if let Some(window) = web_sys::window() {
                let _ = window.close();
            }
        }
    }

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
