//! Browser Worker replies and input delivery for the Player.

use super::{
    activate_host_input, middle_button_pressed, publish_pending_keys, AppHost, HostEffect,
    HostReply,
};
use crate::host_runtime::{host_release_pending, take_pointer_capture_loss};
use crate::EmulatorApp;

pub(super) const NATIVE_POINTER_CAPTURE: bool = false;

impl AppHost {
    pub(super) fn resolve_pointer_capture(&self, ctx: &egui::Context, capture: bool) -> bool {
        let middle_pressed = middle_button_pressed(ctx);
        let capture_lost = take_pointer_capture_loss();
        capture && !middle_pressed && !capture_lost
    }

    pub(crate) fn switch_pending(&self) -> bool {
        false
    }
}

impl EmulatorApp {
    pub(super) fn publish_host_input(
        &mut self,
        ctx: &egui::Context,
        gameplay: bool,
        frontend: bool,
    ) {
        let Some(runtime) = &self.host.runtime else {
            return;
        };
        let sender = runtime.input_sender();
        let mouse = self.player.captured;
        if activate_host_input(
            ctx,
            &mut self.player,
            &sender,
            &mut self.host.activation_pending,
            |recording| {
                sender.apply_input_activation(gameplay, mouse, gameplay, Some(frontend), recording)
            },
        ) {
            publish_pending_keys(ctx, &mut self.host.keyboard_pending, |event, generation| {
                !host_release_pending() && sender.try_keyboard_event(event, generation)
            });
        }
    }

    pub(super) fn poll_machine(&mut self, ctx: &egui::Context) -> Vec<(HostEffect, HostReply)> {
        if self.host.start_runtime(ctx).is_err() {
            return Vec::new();
        }

        let mut completed = Vec::new();
        self.host
            .collect_replies(|_, effect, reply| completed.push((effect, reply)));
        self.host.flush();
        completed
    }
}
