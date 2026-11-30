//! Routes window events and machine data to the current screen.

use super::{preferences::AppearanceTarget, EmulatorApp};
use crate::host_video::VideoRead;
use crate::layout::{game, studio};
use crate::player::PlayerScreen;
use crate::video_frame::{convert_frame, VideoFrame};

impl EmulatorApp {
    /// Renders one complete UI frame using the latest owner data.
    pub fn update_ui(&mut self, ui: &mut egui::Ui) {
        let context = ui.ctx().clone();
        let ctx = &context;
        let first_pass = ctx.output(|output| output.num_completed_passes == 0);
        crate::keyboard_input::begin_editor_collection(ctx);
        self.poll_host(ctx, first_pass);
        self.poll_configuration_save(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        if first_pass {
            self.update_save_deletions(ctx);
            self.poll_library(ctx);
            self.finish_start_state_deletions(false);
            self.poll_save_times(ctx);
        }
        if first_pass && self.host.error.is_none() {
            self.read_video(ctx);
        }

        let capture_requested = if self.player.screen != PlayerScreen::Session {
            self.synchronize_appearance(ui, AppearanceTarget::Player, |theme, ctx| {
                theme.apply(ctx)
            });
            self.update_player_screen(ui, first_pass);
            false
        } else if self.host.status.view == crate::ViewMode::Developer {
            self.synchronize_appearance(ui, AppearanceTarget::Studio, studio::apply_theme);
            self.update_studio(ui, first_pass)
        } else {
            self.synchronize_appearance(ui, AppearanceTarget::Game, game::apply_theme);
            self.update_game(ui, first_pass)
        };
        self.finish_ui_pass(ctx, first_pass, capture_requested);
    }

    fn update_player_screen(&mut self, ui: &mut egui::Ui, first_pass: bool) {
        let ctx = ui.ctx().clone();
        #[cfg(not(target_arch = "wasm32"))]
        self.render_start_state_undo(ui, "start-state-undo");
        crate::layout::file_dialogs::limit_dialog_focus(self, &ctx);
        if first_pass {
            self.handle_keyboard_input(&ctx);
        }
        self.render_drive_disk_choice(&ctx);
        self.render_player_screen(ui);
        self.poll_window_actions(&ctx, first_pass);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.render_save_description(&ctx);
            self.render_start_state_name(&ctx);
            self.render_missing_configuration(&ctx);
        }
        crate::layout::file_dialogs::render(self, &ctx);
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
            if previous.view_epoch != status.view_epoch {
                self.inspection = None;
            }
            if previous.generation != status.generation {
                self.player.captured = false;
                if self.host.data.is_none() {
                    self.invalidate_inspection();
                }
            }
            if previous.running && !status.running {
                self.disassembly_view_addr = None;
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
