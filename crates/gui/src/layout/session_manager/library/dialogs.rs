//! Library dialogs for save descriptions and missing game configurations.

use crate::layout::session_manager::configuration_selector::choose_configuration;
use crate::player::PlayerScreen;
use crate::EmulatorApp;

const SAVE_DESCRIPTION_DIALOG: &str = "save-description";

impl EmulatorApp {
    pub(in crate::layout::session_manager) fn render_save_description(
        &mut self,
        ctx: &egui::Context,
    ) {
        let Some(draft) = &mut self.player.desktop.save_catalog.description else {
            return;
        };
        let dialog = egui::Modal::new(egui::Id::unique(SAVE_DESCRIPTION_DIALOG)).show(ctx, |ui| {
            ui.heading("Edit save description");
            let label = ui.label("Description");
            let editor = crate::keyboard_input::text_edit(
                ui,
                egui::TextEdit::singleline(&mut draft.text).desired_width(270.0),
            )
            .labelled_by(label.id);
            if std::mem::take(&mut draft.focus_text) {
                editor.request_focus();
            }
            ui.horizontal(|ui| {
                let save = ui.button("Save description").clicked();
                let cancel = ui.button("Cancel").clicked();
                (save, cancel)
            })
            .inner
        });
        let (save, cancel) = dialog.inner;
        if save {
            self.commit_save_description();
        } else if cancel || (!dialog.backdrop_response.clicked() && dialog.should_close()) {
            self.player.desktop.save_catalog.description = None;
        }
    }

    pub(in crate::layout::session_manager) fn render_missing_configuration(
        &mut self,
        ctx: &egui::Context,
    ) {
        let Some(repair) = &mut self.player.desktop.missing_configuration else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        let mut configure = false;
        let dialog =
            egui::Modal::new(egui::Id::unique("missing-game-configuration")).show(ctx, |ui| {
                ui.set_max_width((ctx.viewport_rect().width() - 40.0).min(430.0));
                ui.heading("Configuration missing");
                ui.label(format!(
                    "{} needs an existing configuration from this library.",
                    repair.game.manifest.title
                ));
                if self.player.catalog.configurations.is_empty() {
                    ui.label("Create a configuration for this library before starting the game.");
                    configure = ui.button("Open Configurations").clicked();
                } else {
                    choose_configuration(
                        ui,
                        "Game configuration",
                        &mut repair.replacement,
                        self.player.catalog.configurations.iter(),
                    );
                }
                if let Some(error) = &repair.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.horizontal_wrapped(|ui| {
                    save = ui
                        .add_enabled(
                            !repair.replacement.is_empty(),
                            egui::Button::new("Save reference and continue"),
                        )
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if configure {
            self.player.desktop.missing_configuration = None;
            self.navigate_player(PlayerScreen::Configuration);
        } else if cancel || dialog.should_close() {
            self.player.desktop.missing_configuration = None;
        } else if save {
            self.repair_game_configuration();
        }
    }
}
