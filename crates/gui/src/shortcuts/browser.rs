use super::HostKeyboardState;
use crate::EmulatorApp;

impl EmulatorApp {
    pub(super) fn host_keyboard_state(&self, _ctx: &egui::Context) -> HostKeyboardState {
        HostKeyboardState {
            focused: crate::host_runtime::host_window_active(),
            dialog_open: self.file_picker.is_open(),
            pause_pending: self.host.pause_requested(),
            native_mouse_captured: false,
        }
    }
}
