//! Game session presentation and player controls.

mod appearance;
mod controls;
mod dialogs;
pub(crate) mod drive_activity;
mod screen;
mod toolbar;

pub use appearance::{apply as apply_theme, tokens};
pub use screen::GameTexture;

use crate::EmulatorApp;

impl EmulatorApp {
    pub(crate) fn update_game(&mut self, ui: &mut egui::Ui, first_pass: bool) -> bool {
        let ctx = ui.ctx().clone();
        dialogs::limit_error_focus(self, &ctx);
        #[cfg(not(target_arch = "wasm32"))]
        dialogs::render_undo(self, ui);

        toolbar::render_toolbar(self, ui);
        // Capture buttons use the picture already shown in Game. Install a new
        // publication only after processing controls for that picture.
        self.render_player_controls(ui);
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
}
