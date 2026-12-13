//! Deliver media work to the attached host independently of picture updates.

#[cfg(target_arch = "wasm32")]
use super::browser;
use crate::commands::{
    CompletedTrack, DiskWriteFinished, FrontendEvent, HostCommand, HostEvent, HostRequest,
    MediaPrepared, MountAccepted, MountRetired, ReadMedia, StorageFailure,
};
use crate::media::DiskBindingId;
use crate::shared::queues::{take_matching, QueueHandle};
#[cfg(target_arch = "wasm32")]
use crate::shared::queues::{CommandSender, HostBusy};
use std::sync::atomic::Ordering;

/// Media work and binding notifications sent in worker event order.
#[derive(Debug)]
pub enum MediaEvent {
    Read(ReadMedia),
    Recording(CompletedTrack),
    Accepted(MountAccepted),
    Retired(MountRetired),
    Rejected(DiskBindingId),
}

/// Services media events without waiting for drawing or emulated clocks.
pub trait MediaHost: Send + 'static {
    fn service(&mut self, event: MediaEvent, responder: MediaResponder);
    fn stopped(&mut self) {}
}

/// Sends a detached storage result through the existing worker queue.
#[derive(Debug)]
pub struct MediaResponder {
    shared: QueueHandle,
}

impl MediaResponder {
    /// Record the start of a native host read at the existing test boundary.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn begin_read(&self, request: &ReadMedia) {
        #[cfg(feature = "native-test-observation")]
        if let Some(trace) = self.shared.adf_trace.get() {
            trace.before_read(request.request, request.generation);
        }
        #[cfg(not(feature = "native-test-observation"))]
        let _ = request;
    }

    /// Record the bytes read by the native host before it prepares tracks.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn observe_read(&self, request: &ReadMedia, bytes: &[u8]) {
        #[cfg(feature = "native-test-observation")]
        if let Some(trace) = self.shared.adf_trace.get() {
            trace.ingress(request, bytes);
        }
        #[cfg(not(feature = "native-test-observation"))]
        let _ = (request, bytes);
    }

    pub fn complete(self, command: HostCommand) {
        let reply = match &command {
            HostCommand::MediaPrepared(reply) => (reply.request, reply.generation),
            #[cfg(not(target_arch = "wasm32"))]
            HostCommand::RestoreRomPrepared(reply) => (reply.request, reply.generation),
            HostCommand::DiskWriteFinished(_) => (0, 0),
            _ => return,
        };
        let request = HostRequest {
            id: reply.0,
            generation: reply.1,
            #[cfg(not(target_arch = "wasm32"))]
            view_epoch: 0,
            command,
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(mut boxes) = self.shared.mailboxes.lock() {
            if !self.finished() && boxes.push_media_completion(request.command).is_ok() {
                drop(boxes);
                self.shared.wake_worker();
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(pending) = self.send(request) {
            self.retry(pending);
        }
    }

    fn finished(&self) -> bool {
        self.shared.stop.load(Ordering::Acquire)
            || self.shared.stopped.load(Ordering::Acquire)
            || self.shared.failure.is_failed()
    }

    #[cfg(target_arch = "wasm32")]
    fn send(&self, mut request: HostRequest) -> Option<HostRequest> {
        if self.finished() {
            return None;
        }
        let mut sender = CommandSender {
            shared: self.shared.clone(),
        };
        let id = request.id;
        let generation = request.generation;
        #[cfg(not(target_arch = "wasm32"))]
        let view_epoch = request.view_epoch;
        match sender.try_send(request) {
            Ok(()) => None,
            Err(HostBusy(command)) => {
                request = HostRequest {
                    id,
                    generation,
                    #[cfg(not(target_arch = "wasm32"))]
                    view_epoch,
                    command,
                };
                Some(request)
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn retry(self, mut request: HostRequest) {
        wasm_bindgen_futures::spawn_local(async move {
            loop {
                let _ = wasm_bindgen_futures::JsFuture::from(browser::host_task_delay()).await;
                let Some(pending) = self.send(request) else {
                    break;
                };
                request = pending;
            }
        });
    }
}

pub(super) fn is_media_event(event: &HostEvent) -> bool {
    match event {
        HostEvent::Frontend(
            FrontendEvent::ReadMedia(_)
            | FrontendEvent::CompletedTrack(_)
            | FrontendEvent::MountAccepted(_)
            | FrontendEvent::MountRetired(_)
            | FrontendEvent::BindingRejected(_),
        ) => true,
        #[cfg(not(target_arch = "wasm32"))]
        HostEvent::Frontend(FrontendEvent::ReadRestoreRom(_)) => true,
        _ => false,
    }
}

pub fn dispatch_media(shared: &QueueHandle, host: &mut impl MediaHost) {
    if shared.media_events_ready.load(Ordering::Acquire)
        || shared.disk_events_ready.load(Ordering::Acquire)
    {
        let events = {
            #[cfg(not(target_arch = "wasm32"))]
            let Ok(mut boxes) = shared.mailboxes.lock() else {
                return;
            };
            #[cfg(target_arch = "wasm32")]
            let mut boxes = match shared.mailboxes.try_lock() {
                Ok(boxes) => boxes,
                Err(std::sync::TryLockError::WouldBlock) => {
                    browser::retry_disk_dispatch();
                    return;
                }
                Err(std::sync::TryLockError::Poisoned(_)) => return,
            };
            shared.disk_events_ready.store(false, Ordering::Release);
            shared.media_events_ready.store(false, Ordering::Release);
            take_matching(&mut boxes.events, is_media_event)
        };
        for event in events {
            let HostEvent::Frontend(event) = event else {
                continue;
            };
            let event = match event {
                FrontendEvent::ReadMedia(request) => MediaEvent::Read(request),
                FrontendEvent::CompletedTrack(track) => {
                    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
                    if let Some(delivery) = shared.recording_delivery.get() {
                        for released in delivery.hold(vec![track]) {
                            host.service(MediaEvent::Recording(released), responder(shared));
                        }
                        continue;
                    }
                    MediaEvent::Recording(track)
                }
                FrontendEvent::MountAccepted(mount) => MediaEvent::Accepted(mount),
                FrontendEvent::MountRetired(mount) => MediaEvent::Retired(mount),
                FrontendEvent::BindingRejected(binding) => MediaEvent::Rejected(binding),
                #[cfg(not(target_arch = "wasm32"))]
                FrontendEvent::ReadRestoreRom(request) => {
                    let responder = responder(shared);
                    blocking::unblock(move || {
                        let outcome = crate::commands::RestoreRomPrepared {
                            request: request.request,
                            generation: request.generation,
                            rom: request.read_on_host(),
                        };
                        responder.complete(HostCommand::RestoreRomPrepared(outcome));
                    })
                    .detach();
                    continue;
                }
                _ => continue,
            };
            host.service(event, responder(shared));
        }
    }
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    if let Some(delivery) = shared.recording_delivery.get() {
        for track in delivery.take_released() {
            host.service(MediaEvent::Recording(track), responder(shared));
        }
    }
}

fn responder(shared: &QueueHandle) -> MediaResponder {
    MediaResponder {
        shared: shared.clone(),
    }
}

pub struct NoMediaHost;

impl MediaHost for NoMediaHost {
    fn service(&mut self, event: MediaEvent, responder: MediaResponder) {
        match event {
            MediaEvent::Read(request) => {
                responder.complete(HostCommand::MediaPrepared(MediaPrepared {
                    request: request.request,
                    generation: request.generation,
                    drive: request.drive,
                    disk_id: request.disk_id,
                    video: request.video,
                    disk: None,
                    binding: None,
                    selected_id: None,
                    error: Some("No host disk service is attached".into()),
                }))
            }
            MediaEvent::Recording(track) => {
                responder.complete(HostCommand::DiskWriteFinished(DiskWriteFinished {
                    mount_id: track.mount_id(),
                    binding: track.binding(),
                    drive: track.drive(),
                    sequence: track.sequence(),
                    writable: None,
                    result: Err(StorageFailure::unpublished(
                        "Write disk recording",
                        "No host disk service is attached",
                    )),
                }))
            }
            _ => {}
        }
    }
}
