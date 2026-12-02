//! Keyboard and controller recording modal.

use crate::configuration_bindings::{finish_recording, RecordedInput};
use crate::input_mapping::{GamepadCapture, GamepadInput};
use crate::keyboard_input::{with_inbox, KeyRecording};
use crate::EmulatorApp;

impl EmulatorApp {
    pub(in crate::layout::session_manager) fn render_binding_recording(
        &mut self,
        ctx: &egui::Context,
    ) {
        if self
            .player
            .editor
            .as_ref()
            .and_then(|editor| editor.recording.as_ref())
            .is_none()
        {
            return;
        }
        let focused = self.keyboard_policy(ctx).focused;
        let sender = self
            .host
            .runtime
            .as_ref()
            .map(|runtime| runtime.input_sender());
        let Some(editor) = &mut self.player.editor else {
            return;
        };
        let Some(recording) = &mut editor.recording else {
            return;
        };
        if !focused || editor.saving || editor.destination.is_some() {
            finish_recording(editor, ctx);
            return;
        }
        let captured = if let Some(request) = &recording.controller {
            match sender
                .as_ref()
                .and_then(|sender| sender.take_gamepad_recording(request))
            {
                Some(GamepadCapture::Input(input)) => Some(RecordedInput::Controller(input)),
                Some(GamepadCapture::Unavailable) => {
                    editor.error = Some("Controller recording ended because the selected controller is unavailable.".into());
                    finish_recording(editor, ctx);
                    return;
                }
                None => None,
            }
        } else {
            match with_inbox(ctx, |inbox| inbox.take_recording()) {
                KeyRecording::Received(key) => Some(RecordedInput::Keyboard(key)),
                KeyRecording::Cancelled => {
                    finish_recording(editor, ctx);
                    return;
                }
                KeyRecording::Idle | KeyRecording::Waiting => None,
            }
        };
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("input-binding-recording")).show(ctx, |ui| {
            ui.set_max_width((ctx.viewport_rect().width() - 32.0).min(420.0));
            ui.heading(if recording.controller.is_some() {
                "Press a controller input"
            } else {
                "Press a key"
            });
            ui.label(&recording.label);
            if let Some(request) = &mut recording.controller {
                if let Some(pad) = self
                    .player
                    .gamepads
                    .iter()
                    .find(|pad| pad.identity == request.identity)
                {
                    ui.label(format!("Controller: {}", pad.name));
                }
                if matches!(request.input, GamepadInput::Axis { .. }) {
                    ui.label("Move the stick on the axis you want to use.");
                }
            }
            if let Some(error) = &recording.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            cancel = ui.button("Cancel recording").clicked();
        });
        if cancel {
            finish_recording(editor, ctx);
        } else if let Some(input) = captured {
            match recording.apply(&mut editor.catalog, input) {
                Ok(()) => finish_recording(editor, ctx),
                Err(error) => {
                    recording.error = Some(error);
                    ctx.request_repaint();
                }
            }
        }
    }
}
