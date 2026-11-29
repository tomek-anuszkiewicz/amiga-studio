//! Studio session dialogs and library feedback.

#[cfg(not(target_arch = "wasm32"))]
use crate::player::PlayerScreen;
use crate::EmulatorApp;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

const ERROR_DIALOG: &str = "studio-file-error-dialog";

pub(super) fn limit_error_focus(app: &EmulatorApp, ctx: &egui::Context) {
    if app.file_error.is_none() {
        return;
    }
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(ERROR_DIALOG));
    let focused = ctx.memory(|memory| memory.focused());
    let outside = focused.filter(|id| {
        ctx.read_response(*id)
            .is_none_or(|response| response.layer_id != layer)
    });
    ctx.memory_mut(|memory| {
        memory.set_modal_layer(layer);
        if let Some(id) = outside {
            memory.surrender_focus(id);
        }
    });
}

pub(super) fn render_error(app: &mut EmulatorApp, ctx: &egui::Context) {
    if let Some(error) = app.file_error.clone() {
        let title = if app.host.error.is_some() {
            "Emulation stopped"
        } else {
            "File operation failed"
        };
        egui::Window::new(title)
            .id(egui::Id::unique(ERROR_DIALOG))
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.colored_label(ui.visuals().error_fg_color, error);
                if ui
                    .button("Close")
                    .on_hover_text("Dismiss this error.")
                    .clicked()
                {
                    app.file_error = None;
                }
            });
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn render_native_dialogs(app: &mut EmulatorApp, ctx: &egui::Context) {
    app.render_studio_save_description(ctx);
    app.render_studio_start_state_name(ctx);
    app.render_studio_missing_configuration(ctx);
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn render_undo(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    app.render_studio_start_state_undo(ui);
}

#[cfg(not(target_arch = "wasm32"))]
impl EmulatorApp {
    fn render_studio_save_description(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.player.save_catalog.description else {
            return;
        };
        let dialog =
            egui::Modal::new(egui::Id::unique("studio-save-description")).show(ctx, |ui| {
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
            self.player.save_catalog.description = None;
        }
    }

    fn render_studio_start_state_name(&mut self, ctx: &egui::Context) {
        let Some(mut edit) = self.player.start_state_name.take() else {
            return;
        };
        let (title, confirm_label) = if edit.is_promotion() {
            ("Add to start states", "Add start state")
        } else {
            ("Rename start state", "Save name")
        };
        let mut confirm = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("studio-name-start-state")).show(ctx, |ui| {
            ui.heading(title);
            let label = ui.label("Start state name");
            let name =
                crate::keyboard_input::text_edit(ui, egui::TextEdit::singleline(&mut edit.name))
                    .labelled_by(label.id);
            if std::mem::take(&mut edit.focus_name) {
                name.request_focus();
            }
            if let Some(error) = &edit.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.horizontal(|ui| {
                confirm = ui
                    .add_enabled(
                        !edit.name.trim().is_empty(),
                        egui::Button::new(confirm_label),
                    )
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if !cancel && !modal.should_close() {
            self.complete_start_state_name(edit, confirm);
        }
    }

    fn render_studio_missing_configuration(&mut self, ctx: &egui::Context) {
        let Some(repair) = &mut self.player.missing_configuration else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        let mut configure = false;
        let dialog = egui::Modal::new(egui::Id::unique("studio-missing-game-configuration")).show(
            ctx,
            |ui| {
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
                    let selected = self
                        .player
                        .catalog
                        .configurations
                        .iter()
                        .find(|configuration| configuration.id == repair.replacement)
                        .map_or("Choose a configuration", |configuration| {
                            configuration.name.as_str()
                        });
                    egui::ComboBox::new("repair_configuration", "Game configuration")
                        .selected_text(selected)
                        .truncate()
                        .show_ui(ui, |ui| {
                            for configuration in &self.player.catalog.configurations {
                                ui.selectable_value(
                                    &mut repair.replacement,
                                    configuration.id.clone(),
                                    &configuration.name,
                                );
                            }
                        });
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
            },
        );
        if configure {
            self.player.missing_configuration = None;
            self.navigate_player(PlayerScreen::Configuration);
        } else if cancel || dialog.should_close() {
            self.player.missing_configuration = None;
        } else if save {
            self.repair_game_configuration();
        }
    }

    fn render_studio_start_state_undo(&mut self, ui: &mut egui::Ui) {
        if self.player.start_state_deletions.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut undo = None;
        egui::Panel::top("studio-start-state-undo").show(ui, |ui| {
            for (index, pending) in self.player.start_state_deletions.iter().enumerate() {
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
            self.player.start_state_deletions.remove(index);
        }
    }
}
