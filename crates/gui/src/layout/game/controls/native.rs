//! Library controls and disk permission help for native Game sessions.

use crate::game_library::{LibraryGame, PlayerSave, SaveKind};
use crate::EmulatorApp;

pub(super) const DISK_WRITE_ACCESS_REASON: &str = "Write access to this ADF is unavailable.";

pub(super) fn has_active_library_game(app: &EmulatorApp) -> bool {
    app.player.native.active_game.is_some()
}

pub(super) fn render_capture_buttons(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_width = ["Screenshot", "Cover"]
        .into_iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap(label.into(), font.clone(), ui.visuals().text_color())
                .size()
                .x
                .ceil()
        })
        .sum::<f32>();
    let width = text_width + 4.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x;
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            if ui
                .push_id("amiga-game-screenshot-button", |ui| {
                    ui.button("Screenshot")
                        .on_hover_text(
                            "Save the displayed Amiga image to this game's Screenshots folder.",
                        )
                        .clicked()
                })
                .inner
            {
                app.take_game_screenshot();
            }
            if ui
                .push_id("amiga-game-cover-button", |ui| {
                    ui.button("Cover")
                        .on_hover_text(
                            "Use the displayed Amiga image as the active game's library cover.",
                        )
                        .clicked()
                })
                .inner
            {
                app.capture_library_cover();
            }
        },
    );
}

pub(super) fn render_saved_progress(app: &mut EmulatorApp, ui: &mut egui::Ui) {
    if let Some(game) = app.player.native.active_game.clone() {
        render_session_saves(app, ui, &game);
    }
}

fn render_session_saves(app: &mut EmulatorApp, ui: &mut egui::Ui, game: &LibraryGame) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.heading("Saved progress");
        if ui
            .add_enabled(
                !app.player.busy && !app.host.storage_exhausted(),
                egui::Button::new("Save"),
            )
            .on_hover_text("Create a separate save of the current progress.")
            .clicked()
        {
            app.save_library_progress(SaveKind::Ordinary);
        }
    });
    if let Some(latest) = app
        .player
        .native
        .saves
        .iter()
        .filter_map(PlayerSave::timestamp)
        .max()
    {
        ui.label(format!(
            "Latest save: {}",
            app.player.native.save_catalog.times.label(latest)
        ));
    }
    let height = ui
        .available_height()
        .min(ui.viewport_rect().height() * 0.35);
    egui::ScrollArea::vertical()
        .id_salt("session-saves")
        .max_height(height.max(60.0))
        .auto_shrink([false, true])
        .show(ui, |ui| app.render_save_catalog(ui, game, true));
}
