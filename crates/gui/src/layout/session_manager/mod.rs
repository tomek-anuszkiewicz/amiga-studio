//! Session manager navigation and tab composition.

#[cfg(not(target_arch = "wasm32"))]
mod configuration_selector;
mod configurations;
mod dialogs;
#[cfg(not(target_arch = "wasm32"))]
mod library;
#[cfg(target_arch = "wasm32")]
mod packaged_library;

use crate::layout::help::{Guide, Placement};
use crate::layout::{CONFIGURATION_LABEL, LIBRARY_LABEL};
use crate::player::PlayerScreen;
use crate::EmulatorApp;

const SIDE_HELP_MIN_WINDOW_WIDTH: f32 = 940.0;

impl EmulatorApp {
    pub(crate) fn update_session_manager(&mut self, ui: &mut egui::Ui, first_pass: bool) {
        let ctx = ui.ctx().clone();
        #[cfg(not(target_arch = "wasm32"))]
        self.render_start_state_undo(ui, "start-state-undo");
        dialogs::limit_dialog_focus(self, &ctx);
        if first_pass {
            self.handle_keyboard_input(&ctx);
        }

        self.render_session_manager(ui);
        self.poll_window_actions(&ctx, first_pass);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.render_save_description(&ctx);
            self.render_start_state_name(&ctx);
            self.render_missing_configuration(&ctx);
        }
        dialogs::render(self, &ctx);
    }

    fn render_session_manager(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("player_navigation").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(self.player.screen == PlayerScreen::Library, LIBRARY_LABEL)
                    .on_hover_text(if cfg!(target_arch = "wasm32") {
                        "Browse this game's prepared starts and saves."
                    } else {
                        "Browse the game library."
                    })
                    .clicked()
                {
                    self.navigate_player(PlayerScreen::Library);
                }
                if ui
                    .selectable_label(
                        self.player.screen == PlayerScreen::Configuration,
                        CONFIGURATION_LABEL,
                    )
                    .on_hover_text("Edit input settings.")
                    .clicked()
                {
                    self.navigate_player(PlayerScreen::Configuration);
                }
                ui.separator();
                if ui
                    .add_enabled(
                        cfg!(not(target_arch = "wasm32"))
                            || self.player.active_configuration.is_some(),
                        egui::Button::new(egui::RichText::new("Return to session").strong())
                            .selected(true),
                    )
                    .on_hover_text("Return to the same paused machine with its disks and progress.")
                    .clicked()
                {
                    self.navigate_player(PlayerScreen::Session);
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.render_kickstart_actions(ui);
                let guide = manager_guide(self.player.screen);
                self.help.retain_for(guide);
                if let Some(guide) = guide {
                    self.help.button(ui, guide);
                }
            });
        });
        if self.player.screen == PlayerScreen::Configuration {
            self.render_configuration_actions(ui);
        }
        if !self.host.storage_reports.reports.is_empty() {
            egui::Panel::bottom("manager-storage-reports").show(ui, |ui| {
                self.render_storage_reports(ui, ui.viewport_rect().height() * 0.2);
            });
        }
        let placement = if ui.available_width() >= SIDE_HELP_MIN_WINDOW_WIDTH {
            Placement::Side
        } else {
            Placement::Below
        };
        self.help.show(ui, placement, |_| {});
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.player.screen {
                PlayerScreen::Configuration => {
                    let saving = self
                        .player
                        .editor
                        .as_ref()
                        .is_some_and(|editor| editor.saving);
                    ui.add_enabled_ui(!saving, |ui| self.render_configuration_editor(ui));
                }
                PlayerScreen::Library => self.render_library(ui),
                PlayerScreen::Session => {}
            });
        });
        self.render_binding_recording(ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        self.render_kickstart_dialogs(ui.ctx());
    }
}

fn manager_guide(screen: PlayerScreen) -> Option<Guide> {
    match screen {
        PlayerScreen::Library => Some(Guide::Library),
        PlayerScreen::Configuration => Some(Guide::Configurations),
        _ => None,
    }
}
