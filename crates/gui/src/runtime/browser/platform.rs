//! Browser Worker replies and input delivery for the Player.

use super::{
    activate_host_input, middle_button_pressed, publish_pending_keys, AppHost, HostEffect,
    HostReply,
};
use crate::host_runtime::{host_release_pending, take_pointer_capture_loss};
use crate::EmulatorApp;
use exchange::commands::StorageFailure;
use exchange::Wake;
use wasm_bindgen::prelude::*;

pub(super) const NATIVE_POINTER_CAPTURE: bool = false;

pub(super) fn connect_keyboard(wake: Wake, context: &egui::Context) -> Wake {
    let ctx = context.clone();
    wake.with_browser_keyboard(move |kind, key, generation, focused| {
        let generation = Some(generation);
        match (kind, key) {
            ("focus", _) => {
                crate::keyboard_input::receive_focus(&ctx, focused, generation);
                ctx.request_repaint();
                true
            }
            ("key", Some(json)) => {
                let Ok(key) = serde_json::from_str(json) else {
                    return false;
                };
                crate::keyboard_input::receive_focus(&ctx, focused, generation);
                let handled = crate::keyboard_input::receive_key(&ctx, key, generation);
                ctx.request_repaint();
                handled
            }
            _ => false,
        }
    })
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(message: &str);
    #[wasm_bindgen(js_namespace = console, js_name = warn)]
    pub(super) fn report_disk_clock_warning(message: &str);
}

pub(super) fn report_floppy_failure(failure: &StorageFailure) {
    if let Some(drive) = failure.drive {
        let medium = failure.medium.as_deref().unwrap_or("Unknown disk");
        console_error(&format!(
            "{} (DF{drive}, {medium}). {} {}",
            failure.operation,
            failure.cause,
            failure.outcome.label()
        ));
    }
}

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
        let Some(endpoints) = &self.host.frontend else {
            return;
        };
        let sender = &endpoints.input;
        let mouse = self.player.captured;
        if activate_host_input(
            ctx,
            &mut self.player,
            sender,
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
            .collect_replies(ctx, |_, effect, reply| completed.push((effect, reply)));
        self.flush_host_commands();
        completed
    }
}
