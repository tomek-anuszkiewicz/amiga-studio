use super::HostKeyboardState;
use crate::host_commands::{HistoryCommand, HostCommand, StudioCommand};
use crate::keyboard_input::{StudioKeyCommand, StudioKeyboardPolicy};
use crate::{EmulatorApp, ViewMode};

impl EmulatorApp {
    pub(super) fn host_keyboard_state(&self, ctx: &egui::Context) -> HostKeyboardState {
        HostKeyboardState {
            focused: ctx.input(|input| input.focused),
            dialog_open: self.file_picker.is_open()
                || self.player.desktop.missing_configuration.is_some(),
            pause_pending: self.host.pause_requested()
                || self.host.switch_pending()
                || (self.host.status.running && !self.host.status.continuous_run),
            native_mouse_captured: self.player.captured,
            studio: StudioKeyboardPolicy {
                developer: self.host.studio_active(self.view_mode),
                can_edit: self.host.can_edit(),
            },
        }
    }

    pub(super) fn apply_studio_key_command(&mut self, command: StudioKeyCommand) {
        use StudioKeyCommand::*;
        let studio_command = match command {
            ToggleView => {
                self.set_view_mode(if self.view_mode == ViewMode::ScreenOnly {
                    ViewMode::Developer
                } else {
                    ViewMode::ScreenOnly
                });
                return;
            }
            Microcode => {
                self.studio.show_microcode = !self.studio.show_microcode;
                return;
            }
            Recording => {
                self.host.queue(HostCommand::Studio(StudioCommand::History(
                    HistoryCommand::ToggleRecording,
                )));
                return;
            }
            StepInstruction => StudioCommand::StepInstruction,
            HistoryBack => StudioCommand::History(HistoryCommand::Backward),
            StepCck => StudioCommand::StepCck,
            StepLine => StudioCommand::StepLine,
            StepField => StudioCommand::StepField,
        };
        self.studio.disassembly_view_addr = None;
        self.host.queue(HostCommand::Studio(studio_command));
    }
}
