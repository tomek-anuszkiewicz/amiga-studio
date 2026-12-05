//! Manual launch controls and the disk archive selection dialog.

use super::configuration_selector::configuration_selector;
use super::configurations::kickstarts;
use crate::layout::disk_selector::{disk_dropdown, DRIVE_LABELS, READ_ONLY_LABEL};
use crate::EmulatorApp;

impl EmulatorApp {
    fn configuration_selector(&mut self, ui: &mut egui::Ui) {
        let before = self.player.catalog.selected.clone();
        configuration_selector(ui, &mut self.player.catalog);
        self.player.settings_dirty |= before != self.player.catalog.selected;
    }

    pub(super) fn render_manual_setup(&mut self, ui: &mut egui::Ui) {
        ui.heading("Manual machine setup");
        ui.label("Choose a configuration, Kickstart and optional disks. A ROM with empty drives is valid.");
        let previous = self.player.catalog.selected.clone();
        self.configuration_selector(ui);
        if previous != self.player.catalog.selected {
            self.player.manual_kickstart = None;
        }
        let Some(configuration) = self.player.catalog.selected().cloned() else {
            #[cfg(not(target_arch = "wasm32"))]
            ui.label("Choose a library or create a configuration in Configurations.");
            return;
        };
        let mut reference = self.player.manual_kickstart(&configuration).to_owned();
        kickstarts::selector(ui, &mut reference, &self.player.kickstarts);
        self.player.manual_kickstart = (reference != configuration.launch.rom).then_some(reference);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(error) = &self.player.desktop.kickstart_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        for (drive, label) in DRIVE_LABELS.into_iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                let drive_label = ui.label(label);
                if configuration.launch.drives[drive] {
                    ui.scope(|ui| {
                        let width = 110.0;
                        ui.set_max_width(width);
                        disk_dropdown(
                            ui,
                            ("setup_drive", drive),
                            &mut self.player.setup_mounted[drive],
                            &self.player.setup_disks,
                            width,
                            "Empty",
                        );
                    });
                    if ui.button("Select disk...").clicked() {
                        self.open_setup_disk(drive);
                    }
                } else {
                    ui.label("Disconnected");
                }
                let mut read_only = true;
                ui.add_enabled(false, egui::Checkbox::new(&mut read_only, READ_ONLY_LABEL))
                    .labelled_by(drive_label.id)
                    .on_disabled_hover_text("Every new session starts with write protection.");
            });
        }
        if let Err(error) = self.player.catalog.validate(&configuration) {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if ui
            .add_enabled(
                !self.player.busy && self.manual_ready(),
                egui::Button::new("Start"),
            )
            .clicked()
        {
            self.start_manual();
        }
        ui.label("For help choosing Kickstart, open Help in Configurations. For help playing, open Help in Game View.");
    }

    pub(super) fn render_drive_disk_choice(&mut self, ctx: &egui::Context) {
        let Some(choice) = &mut self.player.drive_disk_choice else {
            return;
        };
        let mut selected = None;
        let dialog = egui::Modal::new(egui::Id::unique("choose-drive-disk")).show(ctx, |ui| {
            ui.set_max_width((ctx.viewport_rect().width() - 40.0).min(520.0));
            ui.heading(format!("Choose a disk for DF{}", choice.drive));
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    for (index, image) in choice.selection.images.iter().enumerate() {
                        if ui.button(image.description().as_ref()).clicked() {
                            selected = Some(index);
                        }
                    }
                    for issue in &choice.selection.issues {
                        ui.colored_label(ui.visuals().error_fg_color, issue);
                    }
                });
            ui.button("Cancel").clicked()
        });
        if let Some(index) = selected {
            let image = choice.selection.images.swap_remove(index);
            let drive = choice.drive;
            self.player.drive_disk_choice = None;
            self.select_setup_disk(drive, image);
        } else if dialog.inner || dialog.should_close() {
            self.player.drive_disk_choice = None;
        }
    }
}
