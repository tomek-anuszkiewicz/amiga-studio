//! Native window close, pointer capture and controller polling.

use super::{
    activate_host_input, middle_button_pressed, publish_pending_keys, AppHost, HostEffect,
    HostReply, HostStatus,
};
use crate::host_commands::{HostCommand, StudioCommand};
use crate::host_input::InputQueue;
use crate::host_runtime::{HostInputSender, HostRuntime, HOST_RETRY_DELAY};
use crate::window_pointer::WindowPointer;
use crate::EmulatorApp;

pub(super) const NATIVE_POINTER_CAPTURE: bool = true;

#[derive(Debug, Default)]
pub(super) struct NativeInput {
    pub(super) release_generation: Option<u64>,
    pub(super) pending: InputQueue,
    pointer: WindowPointer,
    gamepads: bool,
}

impl NativeInput {
    fn poll(
        &mut self,
        ctx: &egui::Context,
        mouse: bool,
        sender: &HostInputSender,
        generation: u64,
        input_applied: bool,
        runtime: &HostRuntime,
    ) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(if mouse {
            egui::CursorGrab::Locked
        } else {
            egui::CursorGrab::None
        }));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!mouse));
        if mouse {
            for event in ctx.input(|input| input.events.clone()) {
                if let Some(event) = self.pointer.translate(&event, true) {
                    self.pending.push(event);
                }
            }
            if input_applied {
                while let Some(event) = self.pending.first() {
                    if !sender.try_host_event(event, generation) {
                        ctx.request_repaint_after(HOST_RETRY_DELAY);
                        break;
                    }
                    self.pending.pop();
                }
            }
        } else {
            self.pointer.release();
            self.pending.clear();
        }
        if self.gamepads && !runtime.start_native_gamepads() {
            ctx.request_repaint_after(HOST_RETRY_DELAY);
        }
    }

    fn reset(&mut self) {
        self.release_generation = None;
        self.pointer.release();
        self.pending.clear();
    }
}

impl AppHost {
    pub(super) fn resolve_pointer_capture(&self, ctx: &egui::Context, capture: bool) -> bool {
        let capture = capture && self.native_input.release_generation.is_none();
        let middle_pressed = middle_button_pressed(ctx);
        capture && !middle_pressed
    }

    pub(crate) fn enable_native_gamepads(&mut self) {
        self.native_input.gamepads = true;
    }

    pub(super) fn accept_native_status(&mut self, status: HostStatus) {
        if status.generation != self.status.generation {
            if !status.continuous_run {
                self.data = None;
            }
            self.inspector_revision = None;
            self.native_input.reset();
        }
        if status.view_epoch != self.status.view_epoch {
            self.data = None;
            self.inspector_revision = None;
        }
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
        let activated = activate_host_input(
            ctx,
            &mut self.player,
            &sender,
            &mut self.host.activation_pending,
            |recording| {
                sender.apply_input_activation(
                    gameplay,
                    mouse,
                    gameplay,
                    Some(frontend),
                    self.host.native_input.release_generation,
                    recording,
                )
            },
        );
        if activated {
            self.host.native_input.release_generation = None;
            publish_pending_keys(ctx, &mut self.host.keyboard_pending, |event, generation| {
                sender.try_keyboard_event(event, generation)
            });
        }
        self.host.native_input.poll(
            ctx,
            mouse,
            &sender,
            self.host.status.generation,
            activated,
            runtime,
        );
    }

    pub(super) fn poll_machine(&mut self, ctx: &egui::Context) -> Vec<(HostEffect, HostReply)> {
        let view = self.view_mode;
        let previous_inspection = self.host.inspector_revision;
        let Ok(started) = self.host.start_runtime(ctx) else {
            return Vec::new();
        };
        if started && self.host.studio_active(view) {
            // Capture stopped data before an initially queued Run.
            self.host.queued.push_front((
                HostCommand::Studio(StudioCommand::Inspect),
                HostEffect::Inspection,
            ));
            self.host.inspection.requested = true;
        }

        let mut completed = Vec::new();
        self.host.collect_replies(|host, effect, reply| {
            if matches!(effect, HostEffect::Inspection) {
                host.accept_inspection(view, reply);
            } else {
                completed.push((effect, reply));
            }
        });
        self.host.apply_studio_capacity(view);
        self.host.flush();
        self.host.poll_studio_inspection(view);
        if previous_inspection != self.host.inspector_revision
            && (self.host.inspector_revision.is_some() || self.host.data.is_none())
        {
            self.invalidate_inspection();
        }
        completed
    }

    pub(super) fn poll_close_request(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input.viewport().close_requested()) && !self.close_ready {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.closing && self.finish_start_state_deletions(true) {
                self.begin_native_shutdown();
            }
        }
    }

    pub(crate) fn close_after_storage_failure(&mut self) {
        if !self.closing {
            self.player.native.start_state_deletions.clear();
            self.begin_native_shutdown();
        }
    }

    fn begin_native_shutdown(&mut self) {
        self.closing = true;
        self.host.queue(HostCommand::Shutdown);
    }

    pub(super) fn poll_close_completion(&mut self, ctx: &egui::Context) {
        if self.closing {
            if let Some(runtime) = &mut self.host.runtime {
                match runtime.finish_shutdown() {
                    Ok(Some(battery)) => {
                        self.host.status = runtime.status();
                        self.host.status.battery = battery;
                        self.close_ready = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(error) => {
                        self.file_error = Some(format!("Machine worker failed: {error:?}"));
                        self.close_ready = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Ok(None) => ctx.request_repaint_after(HOST_RETRY_DELAY),
                }
            }
        }
    }
}
