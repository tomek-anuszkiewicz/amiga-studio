//! Submit queued GUI commands and match the reply that releases a generation change.

use super::{AppHost, HostEffect, PendingCommand};
use crate::host_runtime::HOST_RETRY_DELAY;
#[cfg(not(target_arch = "wasm32"))]
use crate::player::PlayerEffect;
#[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))]
use crate::session::GameFps;
use exchange::commands::HostCommand;
#[cfg(not(target_arch = "wasm32"))]
use exchange::commands::{StudioCommand, ViewMode};

impl AppHost {
    pub(crate) fn flush(
        &mut self,
        #[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))] mut game_fps: Option<
            &mut GameFps,
        >,
    ) {
        for command in std::mem::take(&mut self.commands) {
            self.queue(command);
        }
        if self.error.is_some() || self.status.shutdown || !self.accepted_initial_status {
            return;
        }
        let Some(frontend) = &mut self.frontend else {
            return;
        };
        loop {
            if self.generation_barrier.is_some() {
                let Some((pause, effect)) = self.queued.iter_mut().find_map(|(command, effect)| {
                    if !matches!(effect, HostEffect::Pause) {
                        return None;
                    }
                    match command {
                        HostCommand::Pause => Some((HostCommand::Pause, effect)),
                        HostCommand::PauseForNavigation => {
                            Some((HostCommand::PauseForNavigation, effect))
                        }
                        _ => None,
                    }
                }) else {
                    break;
                };
                let id = self.next_request;
                if frontend
                    .commands
                    .try_send(self.status.request(id, pause))
                    .is_err()
                {
                    break;
                }
                self.next_request = id.wrapping_add(1);
                // Pause the outgoing machine while the disk settles. Submit the
                // original action in order using the status accepted at that time.
                *effect = HostEffect::PauseSubmittedEarly;
                self.pending.insert(
                    id,
                    PendingCommand {
                        effect: HostEffect::EarlyPause,
                        restores_picture: false,
                        refreshes_stopped_picture: false,
                        retries_interrupted_picture: false,
                    },
                );
                continue;
            }
            let Some((command, effect)) = self.queued.pop_front() else {
                break;
            };
            if let HostCommand::CurrentPicture { cck } = &command {
                if matches!(effect, HostEffect::Picture) && !self.picture.is_queued(*cck) {
                    continue;
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            let (command, effect) = {
                let run = matches!(&command, HostCommand::Run);
                let launch = matches!(&effect, HostEffect::Player(PlayerEffect::Launch { .. }));
                let switch = matches!(&command, HostCommand::SwitchView(_));
                if (run || launch || switch)
                    && (self.view_barrier.is_some() || self.status.switch_pending)
                {
                    self.queued.push_front((command, effect));
                    break;
                }
                if run && self.status.view == ViewMode::Developer && !self.inspection.requested {
                    self.queued.push_front((command, effect));
                    self.inspection.requested = true;
                    (
                        HostCommand::Studio(StudioCommand::Inspect),
                        HostEffect::Inspection,
                    )
                } else {
                    (command, effect)
                }
            };
            let id = self.next_request;
            let changes_generation = command.changes_generation();
            #[cfg(not(target_arch = "wasm32"))]
            let changes_view = command.changes_view(self.status);
            #[cfg(target_arch = "wasm32")]
            let changes_view = false;
            let restores_picture = command.restores_picture();
            let refreshes_stopped_picture = command.refreshes_stopped_picture();
            let starts_run = matches!(command, HostCommand::Run);
            let request = self.status.request(id, command);
            #[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))]
            let package_launch_generation = match (&request.command, game_fps.as_deref()) {
                (HostCommand::Launch { association, .. }, Some(run))
                    if association
                        .game_id
                        .as_deref()
                        .is_some_and(|game_id| run.awaits_browser_package(game_id)) =>
                {
                    Some(request.generation)
                }
                _ => None,
            };
            match frontend.commands.try_send(request) {
                Ok(()) => {
                    #[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))]
                    if let (Some(run), Some(generation)) =
                        (&mut game_fps, package_launch_generation)
                    {
                        run.record_browser_package_launch(generation);
                    }
                    self.next_request = id.wrapping_add(1);
                    if changes_generation {
                        self.generation_barrier = Some(id);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if changes_view {
                        self.view_barrier = Some((id, self.status.view_epoch));
                    }
                    let interrupts_picture = changes_generation || changes_view || starts_run;
                    let retries_interrupted_picture = interrupts_picture && !self.picture.is_idle();
                    if matches!(effect, HostEffect::Picture) {
                        self.picture.request_submitted(id, self.status.cck);
                    } else if interrupts_picture {
                        self.picture.invalidate_stop();
                    }
                    self.pending.insert(
                        id,
                        PendingCommand {
                            effect,
                            restores_picture,
                            refreshes_stopped_picture,
                            retries_interrupted_picture,
                        },
                    );
                }
                Err(busy) => {
                    self.queued.push_front((busy.0, effect));
                    break;
                }
            }
        }
    }

    pub(crate) fn request_submission_retry(&self, context: &egui::Context) {
        if !self.queued.is_empty()
            && self.error.is_none()
            && self.accepted_initial_status
            && (self.generation_barrier.is_none()
                || self
                    .queued
                    .iter()
                    .any(|(_, effect)| matches!(effect, HostEffect::Pause)))
        {
            context.request_repaint_after(HOST_RETRY_DELAY);
        }
    }
}
