//! Configuration action bar and save, discard and deletion dialogs.

#[cfg(not(target_arch = "wasm32"))]
use super::super::configuration_selector::choose_configuration;
use crate::EmulatorApp;

impl EmulatorApp {
    pub(in crate::layout::session_manager) fn render_configuration_actions(
        &mut self,
        ui: &mut egui::Ui,
    ) {
        let saving = self
            .player
            .editor
            .as_ref()
            .is_some_and(|editor| editor.saving);
        egui::Panel::bottom("configuration_actions").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !saving && !self.host.status.running && self.host.can_edit(),
                        egui::Button::new("Save"),
                    )
                    .on_hover_text(
                        "Validate and save all edits; update session controls while paused.",
                    )
                    .clicked()
                {
                    self.save_configuration_edit();
                }
                if ui
                    .add_enabled(!saving, egui::Button::new("Cancel"))
                    .on_hover_text("Discard all edits and return to the previous screen.")
                    .clicked()
                {
                    self.cancel_configuration_edit();
                }
                ui.label(if saving {
                    "Saving controls..."
                } else if cfg!(target_arch = "wasm32") {
                    "Controls apply to this game."
                } else {
                    "Launch changes apply next time. Controls apply to this session."
                });
            });
            if let Some(error) = self
                .player
                .editor
                .as_ref()
                .and_then(|editor| editor.error.as_ref())
            {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        });
        let ctx = ui.ctx();
        if self
            .player
            .editor
            .as_ref()
            .is_none_or(|editor| editor.destination.is_none() || editor.saving)
        {
            #[cfg(not(target_arch = "wasm32"))]
            self.render_configuration_deletion(ctx);
            return;
        }
        let mut save = false;
        let mut discard = false;
        let mut keep = false;
        egui::Modal::new(egui::Id::unique("unsaved-configuration")).show(ctx, |ui| {
            ui.set_max_width((ctx.viewport_rect().width() - 40.0).min(420.0));
            ui.heading("Unsaved configuration changes");
            ui.label("Save all edits before leaving, discard them, or keep editing.");
            ui.horizontal_wrapped(|ui| {
                save = ui.button("Save").clicked();
                discard = ui.button("Discard").clicked();
                keep = ui.button("Keep editing").clicked();
            });
        });
        if save {
            self.save_configuration_edit();
        } else if discard {
            self.discard_configuration_navigation();
        } else if keep {
            if let Some(editor) = &mut self.player.editor {
                editor.clear_destination();
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn render_configuration_deletion(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.player.editor else {
            return;
        };
        let Some(deletion) = &mut editor.transaction.deletion else {
            return;
        };
        let Some(target) = editor
            .catalog
            .configurations
            .iter()
            .find(|cfg| cfg.id == deletion.target)
        else {
            editor.transaction.deletion = None;
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let dialog =
            egui::Modal::new(egui::Id::unique("delete-library-configuration")).show(ctx, |ui| {
                ui.set_max_width((ctx.viewport_rect().width() - 40.0).min(470.0));
                ui.heading(format!("Delete {}?", target.name));
                let has_references = !deletion.affected.is_empty();
                if has_references {
                    ui.label("Choose the configuration these games will use for future launches.");
                    egui::ScrollArea::vertical()
                        .max_height(ctx.viewport_rect().height() * 0.35)
                        .show(ui, |ui| {
                            for game in &deletion.affected {
                                ui.label(&game.manifest.title);
                            }
                        });
                    let catalog = &editor.catalog.configurations;
                    if catalog.iter().all(|cfg| cfg.id == target.id) {
                        ui.label("Create another configuration before deleting this one.");
                    } else {
                        choose_configuration(
                            ui,
                            "Replacement configuration",
                            &mut deletion.replacement,
                            catalog.iter().filter(|cfg| cfg.id != target.id),
                        );
                    }
                } else {
                    ui.label("No games in this library use this configuration.");
                }
                ui.horizontal_wrapped(|ui| {
                    confirm = ui
                        .add_enabled(
                            !has_references || !deletion.replacement.is_empty(),
                            egui::Button::new("Confirm deletion"),
                        )
                        .clicked();
                    cancel = ui.button("Cancel deletion").clicked();
                });
            });
        if dialog.should_close() || cancel {
            editor.transaction.deletion = None;
        } else if confirm {
            self.delete_configuration();
        }
    }
}
