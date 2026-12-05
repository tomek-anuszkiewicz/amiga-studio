//! Undo banner for pending start-state deletions across all three views.

use crate::EmulatorApp;
use std::time::Duration;

impl EmulatorApp {
    pub(super) fn render_start_state_undo(&mut self, ui: &mut egui::Ui, panel_id: &str) {
        if self.player.desktop.start_state_deletions.is_empty() {
            return;
        }
        let now = self.player.desktop.start_state_deletion_time();
        let mut undo = None;
        egui::Panel::top(panel_id).show(ui, |ui| {
            for (index, pending) in self.player.desktop.start_state_deletions.iter().enumerate() {
                let remaining = pending.deadline.saturating_duration_since(now);
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "Deleting {} in {} s",
                        pending.label,
                        remaining.as_millis().div_ceil(1000)
                    ));
                    if ui
                        .add_enabled(!remaining.is_zero(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        undo = Some(index);
                    }
                });
                ui.ctx()
                    .request_repaint_after(remaining.min(Duration::from_secs(1)));
            }
        });
        if let Some(index) = undo {
            self.player.desktop.start_state_deletions.remove(index);
        }
    }
}
