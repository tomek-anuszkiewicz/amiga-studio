//! Session manager navigation and tab composition.

mod configuration_selector;
mod configurations;
mod dialogs;
#[cfg(not(target_arch = "wasm32"))]
mod library;
#[cfg(target_arch = "wasm32")]
mod manual_setup;

use crate::layout::help::{Guide, Placement};
use crate::player::PlayerScreen;
use crate::EmulatorApp;

const SIDE_HELP_MIN_WINDOW_WIDTH: f32 = 940.0;

#[cfg(target_arch = "wasm32")]
const MANUAL_SETUP_HELP: &str = "Choose a configuration, Kickstart and disks for a manual launch.";

impl EmulatorApp {
    pub(crate) fn update_session_manager(&mut self, ui: &mut egui::Ui, first_pass: bool) {
        let ctx = ui.ctx().clone();
        #[cfg(not(target_arch = "wasm32"))]
        self.render_start_state_undo(ui, "start-state-undo");
        dialogs::limit_dialog_focus(self, &ctx);
        if first_pass {
            self.handle_keyboard_input(&ctx);
        }
        #[cfg(target_arch = "wasm32")]
        self.render_drive_disk_choice(&ctx);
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
                #[cfg(not(target_arch = "wasm32"))]
                if ui
                    .selectable_label(self.player.screen == PlayerScreen::Library, "Library")
                    .on_hover_text("Browse the desktop game library.")
                    .clicked()
                {
                    self.navigate_player(PlayerScreen::Library);
                }
                #[cfg(target_arch = "wasm32")]
                if ui
                    .selectable_label(self.player.screen == PlayerScreen::Setup, "Manual setup")
                    .on_hover_text(MANUAL_SETUP_HELP)
                    .clicked()
                {
                    self.navigate_player(PlayerScreen::Setup);
                }
                if ui
                    .selectable_label(
                        self.player.screen == PlayerScreen::Configuration,
                        "Configurations",
                    )
                    .on_hover_text("Manage Kickstarts and edit hardware and input settings.")
                    .clicked()
                {
                    self.navigate_player(PlayerScreen::Configuration);
                }
                ui.separator();
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new("Return to session").strong())
                            .selected(true),
                    )
                    .on_hover_text("Return to the same paused machine with its disks and progress.")
                    .clicked()
                {
                    self.navigate_player(PlayerScreen::Session);
                }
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
                #[cfg(target_arch = "wasm32")]
                PlayerScreen::Setup => self.render_manual_setup(ui),
                #[cfg(not(target_arch = "wasm32"))]
                PlayerScreen::Library => self.render_library(ui),
                PlayerScreen::Session => {}
            });
        });
        self.render_binding_recording(ui.ctx());
        self.render_kickstart_dialogs(ui.ctx());
    }
}

fn manager_guide(screen: PlayerScreen) -> Option<Guide> {
    match screen {
        #[cfg(not(target_arch = "wasm32"))]
        PlayerScreen::Library => Some(Guide::Library),
        PlayerScreen::Configuration => Some(Guide::Configurations),
        _ => None,
    }
}
