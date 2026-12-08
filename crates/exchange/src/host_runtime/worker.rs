//! Schedule the machine owner and publish its results to the host exchange.

use super::{CommandWork, SharedHost, WorkerPorts, HOST_RETRY_DELAY};
use crate::host_commands::{
    FrontendEvent, HostCommand, HostEvent, HostReply, HostRequest, HostStatus, HOST_QUEUE_CAPACITY,
};
use crate::host_owner::MachineOwner;
use std::sync::atomic::Ordering;
use std::sync::TryLockError;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_host_runtime_storage_notification.rs"]
mod test_host_runtime_storage_notification;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_host_runtime_boundaries.rs"]
mod test_host_runtime_boundaries;

pub(super) struct WorkerLoop {
    owner: MachineOwner,
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    diagnostic: super::browser_owner_observation::VideoObservation,
    last_sent: Option<HostStatus>,
    pending_reply: Option<HostReply>,
    processed_control: Option<u64>,
    mandatory_picture: bool,
    held_replies: std::collections::VecDeque<HostReply>,
    pending_request: Option<HostRequest>,
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    last_quick_restore: Option<Result<String, String>>,
}

pub(super) enum WorkerWait {
    Event,
    Delay(std::time::Duration),
    Stop,
}

impl WorkerLoop {
    pub(super) fn new(owner: MachineOwner) -> Self {
        Self {
            owner,
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            diagnostic: Default::default(),
            last_sent: None,
            pending_reply: None,
            processed_control: None,
            mandatory_picture: false,
            held_replies: Default::default(),
            pending_request: None,
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            last_quick_restore: None,
        }
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(super) fn observe_browser_owner(&self, quick_restore: bool) -> Result<String, String> {
        if quick_restore {
            return self
                .last_quick_restore
                .clone()
                .unwrap_or_else(|| Err("No progress restore has completed".into()));
        }
        super::browser_owner_observation::capture(&self.owner)
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(super) fn observe_video(&self, ports: &WorkerPorts) -> Result<String, String> {
        let boxes = ports
            .commands
            .0
            .mailboxes
            .lock()
            .map_err(|_| "Command storage is poisoned".to_string())?;
        let queued = boxes.commands.iter().any(|work| {
            matches!(
                work,
                CommandWork::Request(HostRequest {
                    command: HostCommand::CurrentPicture { .. },
                    ..
                })
            )
        });
        let picture = ports.pictures.0.video.observe_publication()?;
        self.diagnostic.capture(&self.owner, queued, picture)
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(super) fn arm_emulation_failure(&mut self) {
        self.owner.arm_emulation_failure();
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn set_game_overlap(&mut self, overlapping: bool) {
        self.owner.set_game_overlap(overlapping);
    }

    pub(super) fn tick(
        &mut self,
        ports: &WorkerPorts,
        now: f64,
        elapsed: impl Fn() -> f64,
    ) -> (bool, WorkerWait) {
        let shared = &ports.commands.0;
        if shared.stop.load(Ordering::Acquire) {
            return (false, WorkerWait::Stop);
        }
        let mut notify = false;
        let mut contended = false;
        let mut restore_needs_buffer = false;
        let completions: Vec<_> = match shared.mailboxes.try_lock() {
            Ok(mut boxes) => {
                if !std::mem::take(&mut boxes.pending_completions) {
                    Vec::new()
                } else {
                    super::take_matching(&mut boxes.commands, |work| {
                        matches!(work, CommandWork::DiskWriteFinished(_))
                    })
                    .into_iter()
                    .filter_map(|work| {
                        if let CommandWork::DiskWriteFinished(result) = work {
                            Some(result)
                        } else {
                            None
                        }
                    })
                    .collect()
                }
            }
            Err(TryLockError::WouldBlock) => {
                contended = true;
                Vec::new()
            }
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        };
        for result in completions {
            self.owner.complete_disk_write(result);
        }

        for _ in 0..=HOST_QUEUE_CAPACITY {
            let request = {
                let mut boxes = match shared.mailboxes.try_lock() {
                    Ok(boxes) => boxes,
                    Err(TryLockError::WouldBlock) => {
                        contended = true;
                        break;
                    }
                    Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
                };
                if self.last_sent.is_none() {
                    let status = self.owner.status();
                    boxes.synchronize_input(status, self.processed_control);
                    boxes.send_status(&mut self.last_sent, status);
                    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
                    if matches!(
                        boxes.events.back(),
                        Some(HostEvent::Frontend(FrontendEvent::StatusChanged(_)))
                    ) {
                        self.diagnostic.status(status);
                    }
                    notify = true;
                }
                if let Some(reply) = self.pending_reply.take() {
                    if self.owner.awaiting_picture(reply.id) && self.mandatory_picture {
                        self.pending_reply = Some(reply);
                        break;
                    }
                    boxes.synchronize_input(self.owner.status(), self.processed_control);
                    self.last_sent = Some(reply.status);
                    boxes
                        .events
                        .push_back(HostEvent::Frontend(FrontendEvent::Reply(reply)));
                    boxes.outstanding_replies += 1;
                    notify = true;
                }
                if self.pending_request.is_none() {
                    while boxes.outstanding_replies < HOST_QUEUE_CAPACITY {
                        let Some(reply) = self.held_replies.pop_front() else {
                            break;
                        };
                        boxes
                            .events
                            .push_back(HostEvent::Frontend(FrontendEvent::Reply(reply)));
                        boxes.outstanding_replies += 1;
                        notify = true;
                    }
                }
                if boxes.outstanding_replies >= HOST_QUEUE_CAPACITY || self.owner.status().shutdown
                {
                    break;
                }
                self.pending_request
                    .take()
                    .or_else(|| boxes.take_request(false, false))
            };
            let Some(mut request) = request else {
                break;
            };
            let current = self.owner.status();
            if request.command.restores_picture() && request.generation == current.generation {
                shared.wait_for_buffer_release();
                self.owner.release_previous_pixels();
                match ports.pictures.0.video.can_stage() {
                    Ok(true) => {}
                    Ok(false) => {
                        restore_needs_buffer = true;
                        self.pending_request = Some(request);
                        break;
                    }
                    Err(_) => return Self::fail(shared),
                }
            }
            let waiting = request.generation == current.generation
                && !self.owner.prepare_disk_command(&request.command);
            if waiting {
                let allow_clock = matches!(
                    request.command,
                    HostCommand::SaveSnapshot | HostCommand::QuickSave
                );
                self.pending_request = Some(request);
                let mut boxes = match shared.mailboxes.try_lock() {
                    Ok(boxes) => boxes,
                    Err(TryLockError::WouldBlock) => {
                        contended = true;
                        break;
                    }
                    Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
                };
                // Reserve the first reply slot for the dependent command. A Pause and its
                // read-only stopped observations can finish before that command settles.
                if boxes.outstanding_replies + self.held_replies.len() + 1 >= HOST_QUEUE_CAPACITY {
                    break;
                }
                let Some(independent) = boxes.take_request(true, allow_clock) else {
                    break;
                };
                request = independent;
            }
            let releases = matches!(
                request.command,
                HostCommand::Pause
                    | HostCommand::PauseForNavigation
                    | HostCommand::SuspendForStorage
            );
            #[cfg(not(target_arch = "wasm32"))]
            let releases = releases || request.command.changes_view(current);
            if releases {
                self.processed_control = Some(request.id);
            }
            self.mandatory_picture = request.command.restores_picture();
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            let quick_restore = self.mandatory_picture;
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            let is_pause = matches!(
                request.command,
                HostCommand::Pause | HostCommand::PauseForNavigation
            );
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            if let HostCommand::CurrentPicture { cck } = &request.command {
                self.diagnostic.current_picture(*cck);
            }
            let reply = self.owner.execute(request);
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            if is_pause && reply.value.is_ok() {
                self.diagnostic.pause_reply(reply.status);
            }
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            if quick_restore && reply.value.is_ok() {
                self.last_quick_restore =
                    Some(super::browser_owner_observation::capture(&self.owner));
            }
            if waiting {
                self.held_replies.push_back(reply);
                continue;
            }
            #[cfg(target_arch = "wasm32")]
            self.owner.clear_disk_reads();
            self.pending_reply = Some(reply);
            if self.mandatory_picture {
                match self.owner.publish(&ports.pictures.0.video) {
                    Ok(published) => notify |= published,
                    Err(_) => return Self::fail(shared),
                }
            }
        }
        let waiting_for_raster = self.mandatory_picture
            && self
                .pending_reply
                .as_ref()
                .is_some_and(|reply| self.owner.awaiting_picture(reply.id));
        let status = self.owner.status();
        match ports.input.0.mailboxes.try_lock() {
            Ok(mut boxes) => {
                if boxes.input_generation != status.generation
                    || boxes.input_barrier.is_some()
                    || !status.gameplay_enabled()
                {
                    boxes.input.clear();
                } else {
                    while let Some(event) = boxes.input.pop() {
                        self.owner.collect_input(event);
                    }
                }
            }
            Err(TryLockError::WouldBlock) => contended = true,
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        }
        if !waiting_for_raster {
            self.owner.advance(now, &elapsed);
        }
        if self.owner.has_requested_picture() {
            shared.wait_for_buffer_release();
        }
        let published = match self.owner.publish(&ports.pictures.0.video) {
            Ok(published) => published,
            Err(_) => return Self::fail(shared),
        };
        notify |= published;
        let next_picture_request = published && self.owner.has_requested_picture();
        if !restore_needs_buffer && !self.owner.has_requested_picture() {
            shared.waiting_for_buffer.store(false, Ordering::Release);
        }
        contended |= ports.pictures.0.video.take_writer_contention();
        let status = self.owner.status();
        match ports.events.0.mailboxes.try_lock() {
            Ok(mut boxes) => {
                // Replies become visible after the input generation and activation they promise.
                if self.pending_reply.is_none() {
                    boxes.synchronize_input(status, self.processed_control);
                    if boxes.send_status(&mut self.last_sent, status) {
                        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
                        if matches!(
                            boxes.events.back(),
                            Some(HostEvent::Frontend(FrontendEvent::StatusChanged(_)))
                        ) {
                            self.diagnostic.status(status);
                        }
                        notify = true;
                    }
                }
                for track in self.owner.take_closed_tracks() {
                    shared.disk_events_ready.store(true, Ordering::Release);
                    boxes.events.push_back(HostEvent::ClosedTrack(track));
                    notify = true;
                }
                for failure in self.owner.take_storage_reports() {
                    boxes
                        .events
                        .push_back(HostEvent::Frontend(FrontendEvent::StorageFailure(failure)));
                    notify = true;
                }
                if status.shutdown && self.pending_reply.is_none() {
                    boxes
                        .events
                        .push_back(HostEvent::Frontend(FrontendEvent::Shutdown(status)));
                    return (true, WorkerWait::Stop);
                }
            }
            Err(TryLockError::WouldBlock) => contended = true,
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        }
        let wait = if next_picture_request {
            WorkerWait::Delay(std::time::Duration::ZERO)
        } else if self.pending_reply.is_some() || contended {
            WorkerWait::Delay(HOST_RETRY_DELAY)
        } else if let Some(delay) = self.owner.next_delay(now + elapsed()) {
            WorkerWait::Delay(delay)
        } else {
            WorkerWait::Event
        };
        (notify, wait)
    }

    fn fail(shared: &SharedHost) -> (bool, WorkerWait) {
        shared.failure.mark_failed();
        (true, WorkerWait::Stop)
    }
}
