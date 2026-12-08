//! Game session presentation and player controls.

mod appearance;
mod controls;
mod dialogs;
pub mod drive_activity;
mod screen;
mod toolbar;

pub use appearance::{apply as apply_theme, tokens};
pub use screen::GameTexture;

use crate::layout::help::{Guide, Placement};
use crate::player::PlayerScreen;
use crate::EmulatorApp;

const SIDE_HELP_MIN_REMAINING_WIDTH: f32 = 670.0;

impl EmulatorApp {
    pub(crate) fn update_game(&mut self, ui: &mut egui::Ui, first_pass: bool) -> bool {
        let ctx = ui.ctx().clone();
        dialogs::limit_error_focus(self, &ctx);
        #[cfg(not(target_arch = "wasm32"))]
        dialogs::render_undo(self, ui);

        self.help.retain_for(Some(Guide::Game));
        toolbar::render_toolbar(self, ui);
        let side_controls = ui.available_width() >= controls::SIDE_PANEL_MIN_WINDOW_WIDTH;
        if !side_controls {
            self.render_game_help(ui, Placement::Below);
        }
        // Capture buttons use the picture already shown in Game. Install a new
        // publication only after processing controls for that picture.
        self.render_player_controls(ui);
        if side_controls {
            let placement = if ui.available_width() >= SIDE_HELP_MIN_REMAINING_WIDTH {
                Placement::Side
            } else {
                Placement::Below
            };
            self.render_game_help(ui, placement);
        }
        if first_pass {
            self.handle_keyboard_input(&ctx);
        }

        self.game_texture
            .set_scale(self.game_appearance.screen_scale);
        if let Some(frame) = self
            .latest_video
            .as_ref()
            .filter(|frame| frame.matches(self.host.status))
        {
            self.game_texture.present(&ctx, frame);
            self.host.presented = Some(frame.info);
        }
        if !self.host.storage_reports.reports.is_empty() {
            egui::Panel::bottom("game-storage-reports").show(ui, |ui| {
                self.render_storage_reports(ui, ui.viewport_rect().height() * 0.2);
            });
        }
        let capture_requested = egui::CentralPanel::default()
            .show(ui, |ui| {
                screen::render_screen(
                    ui,
                    self.game_texture.image(),
                    self.game_appearance.screen_scale,
                )
            })
            .inner;
        self.poll_window_actions(&ctx, first_pass);
        #[cfg(not(target_arch = "wasm32"))]
        dialogs::render_native_dialogs(self, &ctx);
        dialogs::render_error(self, &ctx);
        capture_requested
    }

    fn render_game_help(&mut self, ui: &mut egui::Ui, placement: Placement) {
        let mut configure = false;
        let configure_enabled = !self.host.switch_pending();
        let (label, hover) = if cfg!(target_arch = "wasm32") {
            (
                "Open controls",
                "Pause the current machine and open Controls.",
            )
        } else {
            (
                "Open Configurations",
                "Pause the current machine and open Configurations.",
            )
        };
        self.help.show(ui, placement, |ui| {
            configure = ui
                .add_enabled(configure_enabled, egui::Button::new(label))
                .on_hover_text(hover)
                .clicked();
        });
        if configure {
            self.navigate_player(PlayerScreen::Configuration);
        }
    }
}
