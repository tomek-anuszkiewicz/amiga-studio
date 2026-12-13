//! Disk clock warnings shown in every application view.

use std::collections::VecDeque;

pub fn render_disk_clock_warning(ctx: &egui::Context, warnings: &mut VecDeque<String>) {
    let Some(warning) = warnings.front() else {
        return;
    };
    let dismiss = egui::Modal::new(egui::Id::unique("disk-clock-warning")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        ui.heading("Disk timing warning");
        ui.label(warning);
        ui.button("OK")
            .on_hover_text("Dismiss this warning.")
            .clicked()
    });
    if dismiss.inner || dismiss.should_close() {
        warnings.pop_front();
    }
}
