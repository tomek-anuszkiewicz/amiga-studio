//! One keyboard pipeline: platform ingress, GUI command policy, then guest input.

use crate::host_input::{KeyboardEvent, INPUT_QUEUE_CAPACITY};
use crate::host_keys::{
    amiga_key_code, frontend_binding_name, frontend_key_position, host_key_name, HostKey,
};
use crate::keyboard_input::{with_inbox, KeyCommand, KeyRoute, KeyboardPolicy, COMMAND_SHORTCUTS};
use crate::player_config::FrontendAction;
use crate::EmulatorApp;

#[cfg(not(target_arch = "wasm32"))]
mod desktop;

#[cfg(target_arch = "wasm32")]
mod browser;

struct HostKeyboardState {
    focused: bool,
    dialog_open: bool,
    pause_pending: bool,
    native_mouse_captured: bool,
    #[cfg(not(target_arch = "wasm32"))]
    studio: crate::keyboard_input::StudioKeyboardPolicy,
}

const ZOOM_STEP: f32 = 0.25;
const MIN_ZOOM: f32 = 0.75;
const MAX_ZOOM: f32 = 2.5;

impl EmulatorApp {
    pub(crate) fn execution_help(&self) -> &'static str {
        #[cfg(not(target_arch = "wasm32"))]
        if self.host.status.running
            && !self.host.status.continuous_run
            && !self.host.status.pause_pending
        {
            return "Cancel the raster line step at the end of the current slice.";
        }
        if self.host.status.running {
            "Pause after the current video field completes."
        } else {
            "Resume the same machine and mounted disks at the selected speed."
        }
    }

    pub(crate) fn shortcut_tooltip(
        &self,
        response: egui::Response,
        action: KeyCommand,
        description: &'static str,
    ) -> egui::Response {
        response
            .on_hover_ui(|ui| {
                ui.label(description);
                let keys = self.shortcut_names(action);
                if !keys.is_empty() {
                    ui.label(format!("Keyboard: {}", keys.join(", ")));
                }
            })
            .on_disabled_hover_text(description)
    }

    fn shortcut_names(&self, action: KeyCommand) -> Vec<String> {
        let bindings = self.active_frontend_bindings();
        #[cfg(not(target_arch = "wasm32"))]
        if let KeyCommand::Studio(command) = action {
            let studio_active = self.host.studio_active(self.view_mode)
                && !self.host.status.running
                && self.host.can_edit();
            return command
                .shortcut_name(studio_active, &bindings)
                .into_iter()
                .collect();
        }
        let mut names = Vec::new();
        for (position, _) in COMMAND_SHORTCUTS.iter().filter(|(_, key)| *key == action) {
            let key = host_key_name(position);
            names.extend([format!("Ctrl+{key}"), format!("Command+{key}")]);
        }
        if let Some(frontend) = FrontendAction::EDITABLE_KEYS
            .into_iter()
            .find(|frontend| frontend.key_command() == Some(action))
        {
            let binding = bindings.binding(frontend);
            if frontend_key_position(binding).is_some() {
                names.push(frontend_binding_name(binding));
            }
        }
        names
    }

    fn active_frontend_bindings(&self) -> crate::player_config::FrontendBindings {
        self.player
            .active_configuration
            .as_ref()
            .map(|configuration| configuration.controls.host.frontend.clone())
            .unwrap_or_default()
    }

    pub(crate) fn handle_keyboard_input(&mut self, ctx: &egui::Context) {
        self.refresh_keyboard_policy(ctx);
        let decisions = with_inbox(ctx, |inbox| inbox.take());
        for decision in decisions {
            let generation = decision.generation;
            match decision.route {
                KeyRoute::Command { action, pressed } => {
                    if pressed && !self.editing_save_description() {
                        self.apply_key_command(action, ctx);
                    }
                }
                KeyRoute::Gameplay(event @ KeyboardEvent::Key { .. })
                    if !self.editing_save_description() =>
                {
                    #[cfg(not(target_arch = "wasm32"))]
                    if self.host.switch_pending() {
                        continue;
                    }
                    if self.host.keyboard_pending.len() == INPUT_QUEUE_CAPACITY {
                        self.host.keyboard_pending.clear();
                        self.host
                            .keyboard_pending
                            .push_back((KeyboardEvent::ReleaseAll, generation));
                    } else {
                        self.host.keyboard_pending.push_back((event, generation));
                    }
                }
                KeyRoute::Gameplay(KeyboardEvent::ReleaseAll) => {
                    self.player.captured = false;
                    self.host.keyboard_pending.clear();
                    self.host
                        .keyboard_pending
                        .push_back((KeyboardEvent::ReleaseAll, generation));
                }
                KeyRoute::Gameplay(_) | KeyRoute::Consumed | KeyRoute::Rejected(_) => {}
            }
        }
    }

    pub(crate) fn keyboard_policy(&self, ctx: &egui::Context) -> KeyboardPolicy {
        let focused_text = ctx
            .memory(|memory| memory.focused())
            .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
        let host = self.host_keyboard_state(ctx);
        let dialog = self.editing_save_description()
            || self.file_error.is_some()
            || host.dialog_open
            || ctx.memory(|memory| memory.top_modal_layer().is_some());
        let additional_guest_positions = self
            .player
            .active_configuration
            .iter()
            .flat_map(|configuration| &configuration.controls.host.keyboard)
            .filter_map(|(source, _)| match source {
                HostKey::Position(position) if amiga_key_code(position).is_none() => {
                    Some(position.clone())
                }
                _ => None,
            })
            .collect();
        KeyboardPolicy {
            focused: host.focused,
            gui_owns_input: focused_text || dialog,
            session: self.player.screen == crate::player::PlayerScreen::Session
                && self.host.error.is_none()
                && !self.host.status.shutdown,
            running: self.host.status.running,
            pause_pending: host.pause_pending,
            #[cfg(not(target_arch = "wasm32"))]
            studio: host.studio,
            native_mouse_captured: host.native_mouse_captured,
            bindings: self.active_frontend_bindings(),
            additional_guest_positions,
        }
    }

    fn refresh_keyboard_policy(&self, ctx: &egui::Context) {
        let policy = self.keyboard_policy(ctx);
        with_inbox(ctx, |inbox| {
            inbox.set_policy(policy, self.host.status.generation)
        });
    }

    pub(crate) fn apply_key_command(&mut self, action: KeyCommand, ctx: &egui::Context) {
        use KeyCommand::*;
        if matches!(action, Pause | LoadState) {
            self.host.keyboard_pending.clear();
        }
        match action {
            Release => self.player.captured = false,
            #[cfg(not(target_arch = "wasm32"))]
            Studio(command) => self.apply_studio_key_command(command),
            Pause => {
                self.player.captured = false;
                self.toggle_run();
            }
            QuickSave => self.quick_save(),
            QuickLoad => self.quick_load(),
            SaveState => self.open_save_state_dialog(),
            LoadState => self.open_load_state_dialog(),
            ZoomIn => self.set_interface_zoom((ctx.zoom_factor() + ZOOM_STEP).min(MAX_ZOOM), ctx),
            ZoomOut => self.set_interface_zoom((ctx.zoom_factor() - ZOOM_STEP).max(MIN_ZOOM), ctx),
            NormalZoom => self.set_interface_zoom(1.0, ctx),
        }
    }
}
