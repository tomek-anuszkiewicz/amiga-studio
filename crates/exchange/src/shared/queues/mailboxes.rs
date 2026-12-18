//! Update the ordered control and status queues and synchronize input admission.
use super::{
    CommandWork, FrontendEvent, HostCommand, HostEvent, HostInputEvent, HostRequest, HostStatus,
    Mailboxes,
};
use crate::commands::HostReply;
use crate::input_mapping::{GamepadInfo, GamepadSample};
use std::collections::VecDeque;

impl Mailboxes {
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn queue_game_overlap(&mut self, active: bool) {
        if let Some(CommandWork::GameOverlap(pending)) = self
            .commands
            .iter_mut()
            .find(|work| matches!(work, CommandWork::GameOverlap(_)))
        {
            *pending = active;
        } else {
            self.commands.push_back(CommandWork::GameOverlap(active));
            self.queued_commands += 1;
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn take_game_overlap(&mut self) -> Option<bool> {
        let slot = self
            .commands
            .iter()
            .position(|work| matches!(work, CommandWork::GameOverlap(_)))?;
        let CommandWork::GameOverlap(active) = self.commands.remove(slot)? else {
            return None;
        };
        self.queued_commands -= 1;
        Some(active)
    }

    pub(crate) fn push_media_completion(
        &mut self,
        command: HostCommand,
    ) -> Result<(), HostCommand> {
        let work = match command {
            HostCommand::MediaPrepared(reply) => CommandWork::MediaPrepared(reply),
            HostCommand::DiskWriteFinished(outcome) => CommandWork::DiskWriteFinished(outcome),
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RestoreRomPrepared(reply) => CommandWork::RestoreRomPrepared(reply),
            command => return Err(command),
        };
        self.pending_completions = true;
        self.commands.push_back(work);
        Ok(())
    }

    pub(crate) fn supersedes_media(&self, request: &HostRequest) -> bool {
        self.commands.iter().any(|work| {
            let CommandWork::Request(next) = work else {
                return false;
            };
            if next.generation != request.generation {
                return false;
            }
            matches!(next.command, HostCommand::Shutdown)
                || request.command.selection_drive().is_some_and(|drive| {
                    next.command.selection_drive() == Some(drive)
                        || next.command.changes_generation()
                })
        })
    }

    pub(crate) fn take_request(&mut self) -> Option<HostRequest> {
        if !matches!(self.commands.front(), Some(CommandWork::Request(_))) {
            return None;
        }
        let CommandWork::Request(request) = self.commands.pop_front()? else {
            return None;
        };
        self.queued_commands -= 1;
        Some(request)
    }

    pub(crate) fn take_independent_request(&mut self, allow_clock: bool) -> Option<HostRequest> {
        let mut first_request = true;
        for slot in &mut self.commands {
            let CommandWork::Request(request) = slot else {
                continue;
            };
            let clock_in_order = allow_clock && first_request;
            first_request = false;
            let allowed = (clock_in_order && matches!(request.command, HostCommand::SupplyUtc(_)))
                || matches!(
                    request.command,
                    HostCommand::Pause
                        | HostCommand::PauseForNavigation
                        | HostCommand::CurrentPicture { .. }
                        | HostCommand::SaveDocument(_)
                );
            #[cfg(not(target_arch = "wasm32"))]
            let allowed = allowed
                || matches!(
                    request.command,
                    HostCommand::Studio(crate::commands::StudioCommand::Inspect)
                );
            if allowed {
                // Keep the command's slot so its reply follows every earlier submission.
                let CommandWork::Request(request) =
                    std::mem::replace(slot, CommandWork::AwaitingReply)
                else {
                    return None;
                };
                return Some(request);
            }
            if !matches!(
                request.command,
                HostCommand::Slower | HostCommand::Faster | HostCommand::SupplyUtc(_)
            ) {
                break;
            }
        }
        None
    }

    pub(crate) fn store_deferred_reply(&mut self, reply: HostReply) {
        if let Some(slot) = self
            .commands
            .iter_mut()
            .find(|work| matches!(work, CommandWork::AwaitingReply))
        {
            *slot = CommandWork::DeferredReply(reply);
        }
    }

    pub(crate) fn take_deferred_reply(&mut self) -> Option<HostReply> {
        if !matches!(self.commands.front(), Some(CommandWork::DeferredReply(_))) {
            return None;
        }
        let CommandWork::DeferredReply(reply) = self.commands.pop_front()? else {
            return None;
        };
        self.queued_commands -= 1;
        Some(reply)
    }

    pub(crate) fn synchronize_input(&mut self, status: HostStatus, processed_control: Option<u64>) {
        if self.input_generation != status.generation {
            self.mapping.release();
            self.input.clear();
            self.input_generation = status.generation;
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.gamepads_started_at = std::time::SystemTime::now();
            }
        }
        let control_complete = self.input_barrier == processed_control;
        #[cfg(not(target_arch = "wasm32"))]
        let control_complete = control_complete && !status.switch_pending;
        if control_complete {
            self.input_barrier = None;
        }
        self.gameplay_enabled = status.gameplay_enabled();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.input_view = status.view;
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.input_poll_seconds = status.input_poll_seconds;
        }
    }

    pub(crate) fn send_status(
        &mut self,
        last_sent: &mut Option<HostStatus>,
        status: HostStatus,
    ) -> bool {
        let significant = last_sent.is_none_or(|old| {
            old.generation != status.generation
                || old.running != status.running
                || old.continuous_run != status.continuous_run
                || old.pause_pending != status.pause_pending
                || old.manually_paused != status.manually_paused
                || old.shutdown != status.shutdown
                || old.halted != status.halted
                || old.stopped != status.stopped
                || old.ports != status.ports
                || old.drives != status.drives
                || old.drive_reset_sequence != status.drive_reset_sequence
                || old.has_quicksave != status.has_quicksave
        });
        #[cfg(not(target_arch = "wasm32"))]
        let significant = significant
            || last_sent.is_some_and(|old| {
                old.view_epoch != status.view_epoch || old.switch_pending != status.switch_pending
            });
        #[cfg(feature = "fps-benchmark")]
        let significant =
            significant || last_sent.is_some_and(|old| old.fps_peak_ready != status.fps_peak_ready);
        if !significant {
            if self.periodic_pending
                || last_sent.is_some_and(|mut old| {
                    old.revision = status.revision;
                    old == status
                })
            {
                return false;
            }
            self.periodic_pending = true;
            self.events.push_back(HostEvent::RunningSample(status));
        } else {
            self.events
                .push_back(HostEvent::Frontend(FrontendEvent::StatusChanged(status)));
        }
        *last_sent = Some(status);
        true
    }

    pub(crate) fn gameplay_active(&self) -> bool {
        self.gameplay_enabled && self.input_barrier.is_none()
    }

    pub(crate) fn gamepads_active(&self) -> bool {
        self.gamepad_enabled && self.gameplay_active()
    }

    pub(crate) fn sample_gamepads(
        &mut self,
        submitted_samples: Option<Vec<GamepadSample>>,
        active: bool,
        frontend_allowed: bool,
    ) -> bool {
        let actions_before = self.mapping.actions.len();
        // The native listener updates the retained samples under this mailbox lock.
        let reuse_devices = submitted_samples.is_none();
        let samples =
            submitted_samples.unwrap_or_else(|| std::mem::take(&mut self.gamepad_samples));
        let available = &self.mapping.available;
        let devices = (!reuse_devices
            || available.len() != samples.len()
            || available.iter().zip(&samples).any(|(device, sample)| {
                device.identity != sample.identity || device.name != sample.name
            }))
        .then(|| {
            samples
                .iter()
                .map(|pad| GamepadInfo {
                    identity: pad.identity.clone(),
                    name: pad.name.clone(),
                })
                .collect()
        });
        let recording_change = self
            .gamepad_recorder
            .as_mut()
            .is_some_and(|recorder| recorder.sample(&samples, frontend_allowed));
        let mut devices_changed = false;
        if let Some(devices) = devices {
            devices_changed = self.mapping.available != devices;
            for event in self.mapping.update_devices(devices) {
                self.push_input(event);
            }
        }
        for sample in &samples {
            self.mapping.frontend_gamepad(
                &sample.identity,
                &sample.buttons,
                self.frontend_enabled && frontend_allowed,
            );
            if active {
                for event in self.mapping.sample_gamepad(
                    &sample.identity,
                    &sample.axes,
                    &sample.buttons,
                    frontend_allowed,
                ) {
                    self.push_input(event);
                }
            }
        }
        self.gamepad_samples = samples;
        devices_changed || recording_change || self.mapping.actions.len() != actions_before
    }

    pub(crate) fn resolve_input(&mut self, event: HostInputEvent) {
        let events = match event {
            HostInputEvent::Key { code, pressed } => self.mapping.keyboard(code.into(), pressed),
            HostInputEvent::MouseMotion { .. } | HostInputEvent::MouseButtons { .. } => {
                self.mapping.pointer(event)
            }
            HostInputEvent::ReleaseMouse { port } => {
                self.mapping.mouse_release(port).into_iter().collect()
            }
            HostInputEvent::ReleaseAll => {
                self.mapping.release();
                vec![event]
            }
            _ => vec![event],
        };
        for event in events {
            self.push_input(event);
        }
    }

    pub(crate) fn push_input(&mut self, event: HostInputEvent) {
        let overflow = self.input.overflow_count;
        self.input.push(event);
        if overflow != self.input.overflow_count {
            self.mapping.release();
        }
    }
}

/// Remove matching messages while keeping both groups in their original order.
pub fn take_matching<T>(queue: &mut VecDeque<T>, matches: impl Fn(&T) -> bool) -> Vec<T> {
    let mut selected = Vec::new();
    for _ in 0..queue.len() {
        if let Some(item) = queue.pop_front() {
            if matches(&item) {
                selected.push(item);
            } else {
                queue.push_back(item);
            }
        }
    }
    selected
}
