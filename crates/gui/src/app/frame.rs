//! Routes window events and machine data to the current screen.

use super::{preferences::AppearanceTarget, EmulatorApp};
use crate::host_video::VideoRead;
use crate::layout::game;
use crate::player::PlayerScreen;
use crate::video_frame::{convert_frame, VideoFrame};

impl EmulatorApp {
    /// Renders one complete UI frame using the latest owner data.
    pub fn update_ui(&mut self, ui: &mut egui::Ui) {
        let context = ui.ctx().clone();
        let ctx = &context;
        let first_pass = ctx.output(|output| output.num_completed_passes == 0);
        #[cfg(not(target_arch = "wasm32"))]
        crate::keyboard_input::begin_editor_collection(ctx);
        self.poll_host(ctx, first_pass);
        #[cfg(target_arch = "wasm32")]
        if first_pass {
            self.poll_browser_player(ctx);
        }
        self.poll_configuration_save(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        if first_pass {
            self.update_save_deletions(ctx);
            self.poll_library(ctx);
            self.finish_start_state_deletions(false);
            self.poll_save_times(ctx);
            self.poll_native_autosave(ctx);
        }
        if first_pass && self.host.error.is_none() {
            self.read_video(ctx);
        }

        let capture_requested = if self.player.screen != PlayerScreen::Session {
            self.synchronize_appearance(ui, AppearanceTarget::Player, |theme, ctx| {
                theme.apply(ctx)
            });
            self.update_session_manager(ui, first_pass);
            false
        } else {
            self.update_session_view(ui, first_pass)
        };
        self.render_storage_exhaustion(ctx);
        self.finish_ui_pass(ctx, first_pass, capture_requested);
        #[cfg(target_arch = "wasm32")]
        if self.player.browser.overlap && !self.host.storage_exhausted() {
            egui::Modal::new(egui::Id::unique("duplicate-game")).show(ctx, |ui| {
                ui.heading("This game is open in another tab");
                ui.label("Close the other copies to continue playing.");
            });
        }
    }

    fn update_session_view(&mut self, ui: &mut egui::Ui, first_pass: bool) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.host.status.view == crate::ViewMode::Developer {
            return self.render_studio_view(ui, first_pass);
        }
        self.synchronize_appearance(ui, AppearanceTarget::Game, game::apply_theme);
        self.update_game(ui, first_pass)
    }

    fn read_video(&mut self, ctx: &egui::Context) {
        let Some(runtime) = self.host.runtime.as_mut() else {
            return;
        };
        let result = runtime.try_consume(|info, status, pixels| {
            if !status.running && info.cck != status.cck {
                return None;
            }
            Some(VideoFrame {
                info,
                image: convert_frame(info, pixels).into(),
            })
        });
        let status = runtime.status();
        let previous = self.host.status;
        self.host.accept_status(status);
        if previous != status {
            #[cfg(not(target_arch = "wasm32"))]
            self.update_studio_status(previous);
            if previous.generation != status.generation {
                self.player.captured = false;
            }
            ctx.request_repaint();
        }
        match result {
            Ok(VideoRead::Frame(Some(frame))) => {
                self.latest_video = Some(frame);
            }
            Ok(_) => {}
            Err(error) => self.file_error = Some(format!("Could not read machine image: {error}")),
        }
    }
}
