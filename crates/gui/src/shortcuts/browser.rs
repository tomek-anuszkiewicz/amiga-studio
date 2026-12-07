use super::HostKeyboardState;
use crate::EmulatorApp;

impl EmulatorApp {
    pub(super) fn host_keyboard_state(&self, _ctx: &egui::Context) -> HostKeyboardState {
        HostKeyboardState {
            focused: crate::host_runtime::host_window_active(),
            dialog_open: self.player.browser.overlap,
            pause_pending: self.host.pause_requested(),
            native_mouse_captured: false,
        }
    }
}
