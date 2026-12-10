//! Library's named start states and their name editor.

use crate::game_library::LibraryGame;
use crate::EmulatorApp;

enum StateAction {
    Load(String),
    Rename(String, String),
    Delete(String, String),
}

impl EmulatorApp {
    pub(super) fn render_named_start_states(
        &mut self,
        ui: &mut egui::Ui,
        game: &LibraryGame,
        available: bool,
        writable: bool,
    ) {
        ui.separator();
        ui.heading("Start states");
        if game.manifest.start_states.is_empty() {
            ui.label("Add a start state from saved progress.");
        }
        let mut action = None;
        let checking_saves = self.player.native.save_details.pending(false);
        for (index, state) in game.manifest.start_states.iter().enumerate() {
            let error = self.player.native.unavailable_start_states.get(&state.id);
            let pending = self.start_state_pending(game, &state.id);
            ui.push_id((index, &state.id), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            available
                                && !self.player.busy
                                && !pending
                                && !checking_saves
                                && error.is_none(),
                            egui::Button::new(format!("Load {}", state.name)),
                        )
                        .on_hover_text("Restore this saved machine and resume play.")
                        .clicked()
                    {
                        action = Some(StateAction::Load(state.id.clone()));
                    }
                    if ui
                        .add_enabled(
                            writable && !pending,
                            egui::Button::new(format!("Rename {}", state.name)),
                        )
                        .on_hover_text("Change the start state's display name.")
                        .clicked()
                    {
                        action = Some(StateAction::Rename(state.id.clone(), state.name.clone()));
                    }
                    if ui
                        .add_enabled(
                            writable && !pending,
                            egui::Button::new(format!("Delete {}", state.name)),
                        )
                        .on_hover_text("Remove this start state after the Undo period.")
                        .clicked()
                    {
                        action = Some(StateAction::Delete(state.id.clone(), state.name.clone()));
                    }
                });
                if let Some(error) = error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            });
        }
        match action {
            Some(StateAction::Load(id)) => self.start_named_state(game.clone(), id),
            Some(StateAction::Rename(id, name)) => self.begin_start_state_rename(game, id, name),
            Some(StateAction::Delete(id, name)) => {
                self.begin_start_state_deletion(game, id, &name);
                ui.ctx().request_repaint();
            }
            None => {}
        }
    }

    pub(in crate::layout::session_manager) fn render_start_state_name(
        &mut self,
        ctx: &egui::Context,
    ) {
        let Some(mut edit) = self.player.native.start_state_name.take() else {
            return;
        };
        let (title, confirm_label) = if edit.is_promotion() {
            ("Add to start states", "Add start state")
        } else {
            ("Rename start state", "Save name")
        };
        let mut confirm = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("name-start-state")).show(ctx, |ui| {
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
            self.complete_start_state_name(ctx, edit, confirm);
        }
    }
}
