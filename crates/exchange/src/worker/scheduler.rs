//! Schedule the machine owner and publish its results to the host exchange.

use super::machine::{FileRestore, MachineOwner};
use crate::commands::{
    FrontendEvent, HostCommand, HostEvent, HostReply, HostRequest, HostStatus, HOST_QUEUE_CAPACITY,
};
use crate::media::DiskBindingId;
use crate::shared::queues::{
    take_matching, CommandWork, SharedHost, WorkerPorts, HOST_RETRY_DELAY,
};
use crate::shared::storage::{PendingMedia, PreparedMedia};
use std::sync::atomic::Ordering;
use std::sync::TryLockError;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_host_runtime_storage_notification.rs"]
mod test_host_runtime_storage_notification;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_host_runtime_boundaries.rs"]
mod test_host_runtime_boundaries;

pub struct WorkerLoop {
    owner: MachineOwner,
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    diagnostic: super::browser_owner_observation::VideoObservation,
    last_sent: Option<HostStatus>,
    pending_reply: Option<HostReply>,
    processed_control: Option<u64>,
    mandatory_picture: bool,
    deferred_reply: Option<HostReply>,
    pending_request: Option<HostRequest>,
    pending_save: Option<Result<FileRestore, String>>,
    pending_media: Option<PendingMedia>,
    rejected_bindings: Vec<DiskBindingId>,
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    last_quick_restore: Option<Result<String, String>>,
}

enum MediaPreparation {
    Ready(Result<PreparedMedia, String>),
    Canceled,
}

pub enum WorkerWait {
    Event,
    Delay(std::time::Duration),
    Stop,
}

impl WorkerLoop {
    pub(crate) fn initialize(startup: crate::shared::startup::Startup) -> Result<Self, String> {
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        let (startup, gate) = {
            let mut startup = startup;
            let gate = startup.execution_gate.take();
            (startup, gate)
        };
        let owner = startup.build()?;
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        let mut owner = owner;
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        {
            owner.execution_gate = gate;
        }
        Ok(Self::new(owner))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn attach_floppy_log(
        &mut self,
        log: async_channel::Sender<crate::commands::FloppyLogEntry>,
    ) {
        self.owner.attach_floppy_log(log);
    }

    fn new(owner: MachineOwner) -> Self {
        Self {
            owner,
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            diagnostic: Default::default(),
            last_sent: None,
            pending_reply: None,
            processed_control: None,
            mandatory_picture: false,
            deferred_reply: None,
            pending_request: None,
            pending_save: None,
            pending_media: None,
            rejected_bindings: Vec::new(),
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            last_quick_restore: None,
        }
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(crate) fn observe_browser_owner(&self, quick_restore: bool) -> Result<String, String> {
        if quick_restore {
            return self
                .last_quick_restore
                .clone()
                .unwrap_or_else(|| Err("No progress restore has completed".into()));
        }
        super::browser_owner_observation::capture(&self.owner)
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(crate) fn observe_video(&self, ports: &WorkerPorts) -> Result<String, String> {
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
    pub(crate) fn observe_df0_track_zero(&self) -> Result<Vec<u32>, String> {
        super::browser_owner_observation::df0_track_zero(&self.owner)
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(crate) fn observe_guest_disk_read(&self) -> Result<String, String> {
        super::browser_owner_observation::guest_disk_read(&self.owner)
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(crate) fn arm_emulation_failure(&mut self) {
        self.owner.arm_emulation_failure();
    }

    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(crate) fn overlap_state(&self) -> (HostStatus, bool) {
        (self.owner.status(), self.owner.game_overlapping())
    }

    pub(crate) fn tick(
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
                    take_matching(&mut boxes.commands, |work| match work {
                        CommandWork::DiskWriteFinished(_) | CommandWork::MediaPrepared(_) => true,
                        #[cfg(not(target_arch = "wasm32"))]
                        CommandWork::RestoreRomPrepared(_) => true,
                        _ => false,
                    })
                }
            }
            Err(TryLockError::WouldBlock) => {
                contended = true;
                Vec::new()
            }
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        };
        for completion in completions {
            match completion {
                CommandWork::DiskWriteFinished(result) => self.owner.complete_disk_write(result),
                CommandWork::MediaPrepared(result) => {
                    let rejected = match &mut self.pending_media {
                        Some(pending) => pending.accept(result),
                        None => result.binding.map(|binding| binding.id),
                    };
                    if let Some(binding) = rejected {
                        self.rejected_bindings.push(binding);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                CommandWork::RestoreRomPrepared(result) => {
                    if let Some(pending) = &mut self.pending_media {
                        pending.accept_rom(result);
                    }
                }
                _ => {}
            }
        }

        for _ in 0..=HOST_QUEUE_CAPACITY {
            let (request, superseded) = {
                let mut boxes = match shared.mailboxes.try_lock() {
                    Ok(boxes) => boxes,
                    Err(TryLockError::WouldBlock) => {
                        contended = true;
                        break;
                    }
                    Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
                };
                // This page-wide control also applies when an ordinary request
                // is waiting for storage, a stopped picture, or reply space.
                #[cfg(target_arch = "wasm32")]
                if let Some(overlapping) = boxes.take_game_overlap() {
                    self.owner.set_game_overlap(overlapping);
                }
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
                    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
                    crate::host_runtime::browser::record_overlap_test_reply(&reply);
                    boxes
                        .events
                        .push_back(HostEvent::Frontend(FrontendEvent::Reply(reply)));
                    boxes.outstanding_replies += 1;
                    notify = true;
                }
                if let Some(reply) = self.deferred_reply.take() {
                    boxes.store_deferred_reply(reply);
                }
                if self.pending_request.is_none() {
                    while boxes.outstanding_replies < HOST_QUEUE_CAPACITY {
                        let Some(reply) = boxes.take_deferred_reply() else {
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
                let request = self.pending_request.take().or_else(|| boxes.take_request());
                let superseded = request.as_ref().is_some_and(|request| {
                    self.pending_media.as_ref().is_some_and(|pending| {
                        pending.key() == (request.id, request.generation)
                            && (self.owner.status().generation != request.generation
                                || boxes.supersedes_media(request))
                    })
                });
                (request, superseded)
            };
            let Some(mut request) = request else {
                break;
            };
            let current = self.owner.status();
            let current_generation = request.generation == current.generation;
            if current_generation && self.pending_save.is_none() {
                self.pending_save = self.owner.decode_file_restore(&request.command);
            }
            let mut waiting_for_picture = false;
            if current_generation && request.command.restores_picture() {
                shared.wait_for_buffer_release();
                self.owner.release_previous_pixels();
                match ports.pictures.0.video.can_stage() {
                    Ok(true) => {}
                    Ok(false) => {
                        restore_needs_buffer = true;
                        waiting_for_picture = true;
                    }
                    Err(_) => return Self::fail(shared),
                }
            }
            let waiting_for_writes =
                current_generation && !self.owner.prepare_disk_command(&request.command);
            let prepared = if superseded {
                self.cancel_pending_media();
                self.pending_save = None;
                Some(MediaPreparation::Canceled)
            } else if waiting_for_picture || waiting_for_writes {
                None
            } else {
                self.prepare_media(&request, current, shared)
            };
            let waiting = prepared.is_none();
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
                let Some(independent) = boxes.take_independent_request(allow_clock) else {
                    break;
                };
                request = independent;
            }
            let releases = matches!(
                request.command,
                HostCommand::Pause | HostCommand::PauseForNavigation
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
            #[cfg(any(
                all(not(target_arch = "wasm32"), feature = "native-test-observation"),
                all(target_arch = "wasm32", feature = "browser-test-observation")
            ))]
            let adf_trace = request
                .command
                .observes_disk_ingress()
                .then_some((request.id, request.generation));
            let reply =
                match prepared.unwrap_or_else(|| MediaPreparation::Ready(Ok(Default::default()))) {
                    MediaPreparation::Ready(prepared) => {
                        let saved = if waiting {
                            None
                        } else {
                            self.pending_save.take().and_then(Result::ok)
                        };
                        self.owner.execute_prepared(request, prepared, saved)
                    }
                    MediaPreparation::Canceled => {
                        self.mandatory_picture = false;
                        self.pending_save = None;
                        self.owner.cancel_media_request(request)
                    }
                };
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
            if let Some(trace) = shared.adf_trace.get().filter(|_| adf_trace.is_some()) {
                trace.record(crate::shared::queues::AdfObservation::Reply {
                    request: reply.id,
                    accepted: reply.value.is_ok(),
                });
            }
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            crate::host_runtime::browser::observe_adf_reply(adf_trace, &reply);
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            if is_pause && reply.value.is_ok() {
                self.diagnostic.pause_reply(reply.status);
            }
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            if quick_restore && self.mandatory_picture && reply.value.is_ok() {
                self.last_quick_restore =
                    Some(super::browser_owner_observation::capture(&self.owner));
            }
            if waiting {
                self.deferred_reply = Some(reply);
                continue;
            }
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
                for event in self.owner.take_disk_lifecycle() {
                    shared.disk_events_ready.store(true, Ordering::Release);
                    boxes.events.push_back(HostEvent::Frontend(event));
                    notify = true;
                }
                for binding in self.rejected_bindings.drain(..) {
                    if !self.owner.has_disk_binding(binding) {
                        shared.disk_events_ready.store(true, Ordering::Release);
                        boxes.events.push_back(HostEvent::Frontend(
                            FrontendEvent::BindingRejected(binding),
                        ));
                        notify = true;
                    }
                }
                if let Some(pending) = &mut self.pending_media {
                    if !pending.published {
                        shared.media_events_ready.store(true, Ordering::Release);
                        for read in &pending.plan.reads {
                            boxes
                                .events
                                .push_back(HostEvent::Frontend(FrontendEvent::ReadMedia(
                                    read.clone(),
                                )));
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(rom) = &pending.plan.rom {
                            boxes.events.push_back(HostEvent::Frontend(
                                FrontendEvent::ReadRestoreRom(rom.clone()),
                            ));
                        }
                        pending.published = true;
                        notify = true;
                    }
                }
                for track in self.owner.take_closed_tracks() {
                    shared.disk_events_ready.store(true, Ordering::Release);
                    boxes
                        .events
                        .push_back(HostEvent::Frontend(FrontendEvent::CompletedTrack(track)));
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
        } else if self.pending_reply.is_some()
            || self.deferred_reply.is_some()
            || self
                .pending_media
                .as_ref()
                .is_some_and(|pending| !pending.published)
            || contended
        {
            WorkerWait::Delay(HOST_RETRY_DELAY)
        } else if let Some(delay) = self.owner.next_delay(now + elapsed()) {
            WorkerWait::Delay(delay)
        } else {
            WorkerWait::Event
        };
        (notify, wait)
    }

    fn prepare_media(
        &mut self,
        request: &HostRequest,
        status: HostStatus,
        _shared: &SharedHost,
    ) -> Option<MediaPreparation> {
        let key = (request.id, request.generation);
        if request.generation != status.generation {
            self.cancel_pending_media();
            self.pending_save = None;
            return Some(MediaPreparation::Ready(Ok(Default::default())));
        }
        if let Some(pending) = &self.pending_media {
            if pending.key() == key {
                if !pending.is_ready() {
                    return None;
                }
                let pending = self.pending_media.take()?;
                self.rejected_bindings.extend(pending.bindings());
                return Some(MediaPreparation::Ready(pending.finish()));
            }
        }
        let saved = match &self.pending_save {
            Some(Ok(saved)) => Some(&saved.state),
            Some(Err(cause)) => return Some(MediaPreparation::Ready(Err(cause.clone()))),
            None => None,
        };
        let plan = match self.owner.plan_media_reads(request, saved) {
            Ok(plan) if !plan.is_empty() => plan,
            Ok(_) => return Some(MediaPreparation::Ready(Ok(Default::default()))),
            Err(cause) => return Some(MediaPreparation::Ready(Err(cause))),
        };
        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
        if let HostCommand::MountDisk { drive, disk_id, .. } = &request.command {
            crate::host_runtime::browser::observe_adf_replacement(
                request,
                *drive,
                disk_id.as_deref(),
            );
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        if let Some(trace) = _shared.adf_trace.get() {
            if let Some(drive) = request.command.selection_drive() {
                trace.record(crate::shared::queues::AdfObservation::ReplacementReady {
                    request: request.id,
                    generation: request.generation,
                    drive,
                    status: self.owner.status().drives[drive],
                });
            }
        }
        self.pending_media = Some(PendingMedia::new(plan));
        None
    }

    fn cancel_pending_media(&mut self) {
        if let Some(pending) = self.pending_media.take() {
            self.rejected_bindings.extend(pending.bindings());
        }
    }

    fn fail(shared: &SharedHost) -> (bool, WorkerWait) {
        shared.failure.mark_failed();
        (true, WorkerWait::Stop)
    }
}
