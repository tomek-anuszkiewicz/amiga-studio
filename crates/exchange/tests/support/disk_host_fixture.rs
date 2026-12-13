//! Connect native drive scenarios to the selected host through real media messages.

use super::MachineOwner;
use crate::commands::{
    CompletedTrack, DiskWriteFinished, FrontendEvent, HostEvent, HostReply, HostRequest,
    StorageFailure,
};
use crate::host::disk_dispatch::dispatch_media;
use crate::host_runtime::{queues, MediaEvent, MediaHost, MediaResponder, Wake};
use crate::machine_config::VideoStandard;
use crate::media::{DiskSource, PreparedDisk};
use crate::shared::{
    queues::{CommandWork, QueueHandle},
    storage::PendingMedia,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub type PrepareDisk = fn(&[u8], VideoStandard, Option<String>) -> Result<PreparedDisk, String>;
pub type ObservePublication =
    Box<dyn Fn(&CompletedTrack) -> Result<(), StorageFailure> + Send + Sync>;
struct PublicationHold {
    mount: u64,
    sequence: u64,
    started: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

pub(super) struct FixtureMedia(pub(super) Box<dyn MediaHost>);

impl MediaHost for FixtureMedia {
    fn service(&mut self, event: MediaEvent, responder: MediaResponder) {
        self.0.service(event, responder);
    }

    fn stopped(&mut self) {
        self.0.stopped();
    }
}

struct HostFixture {
    media: Option<FixtureMedia>,
    disk_file: fn(PathBuf) -> DiskSource,
    prepare_disk: PrepareDisk,
    publication: async_channel::Sender<PublicationHold>,
}

thread_local! {
    static HOST: Cell<Option<HostFixture>> = const { Cell::new(None) };
}

fn with_fixture<T>(f: impl FnOnce(&mut HostFixture) -> T) -> T {
    let mut fixture = HOST
        .take()
        .unwrap_or_else(|| panic!("Drive scenario needs a media host"));
    let result = f(&mut fixture);
    HOST.set(Some(fixture));
    result
}

pub(super) fn run_with_host<T>(
    run: impl FnOnce() -> T,
    new_media: impl FnOnce(ObservePublication) -> Box<dyn MediaHost>,
    disk_file: fn(PathBuf) -> DiskSource,
    prepare_disk: PrepareDisk,
) -> T {
    struct ClearHost;
    impl Drop for ClearHost {
        fn drop(&mut self) {
            HOST.set(None);
        }
    }

    let (publication, holds) = async_channel::unbounded::<PublicationHold>();
    let media = new_media(Box::new(move |track| {
        if let Ok(hold) = holds.try_recv() {
            assert_eq!(
                (track.mount_id(), track.sequence()),
                (hold.mount, hold.sequence),
                "The pending pause belongs to a different recording"
            );
            let closed = |error| StorageFailure::unpublished("Write disk recording", error);
            hold.started
                .send_blocking(())
                .map_err(|error| closed(error.to_string()))?;
            hold.release
                .recv_blocking()
                .map_err(|error| closed(error.to_string()))?;
        }
        Ok(())
    }));
    HOST.set(Some(HostFixture {
        media: Some(FixtureMedia(media)),
        disk_file,
        prepare_disk,
        publication,
    }));
    let _reset = ClearHost;
    run()
}

pub(super) fn take_media_host() -> FixtureMedia {
    with_fixture(|fixture| {
        fixture
            .media
            .take()
            .unwrap_or_else(|| panic!("Missing native media host"))
    })
}

pub(super) fn hold_publication(
    track: &CompletedTrack,
    started: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
) {
    with_fixture(|fixture| {
        fixture
            .publication
            .send_blocking(PublicationHold {
                mount: track.mount_id(),
                sequence: track.sequence(),
                started,
                release,
            })
            .unwrap();
    });
}

pub(super) fn disk_file(path: PathBuf) -> DiskSource {
    with_fixture(|fixture| (fixture.disk_file)(path))
}

pub(super) fn prepare_disk(
    bytes: &[u8],
    video: VideoStandard,
    name: Option<String>,
) -> Result<PreparedDisk, String> {
    with_fixture(|fixture| (fixture.prepare_disk)(bytes, video, name))
}

fn dispatch(events: impl IntoIterator<Item = FrontendEvent>) -> QueueHandle {
    let (front, _worker) = queues(Wake::new(|_| {}));
    let shared = front.commands.shared;
    shared
        .mailboxes
        .lock()
        .unwrap()
        .events
        .extend(events.into_iter().map(HostEvent::Frontend));
    shared.disk_events_ready.store(true, Ordering::Release);
    with_fixture(|fixture| {
        let media = fixture
            .media
            .as_mut()
            .unwrap_or_else(|| panic!("Missing native media host"));
        dispatch_media(&shared, media);
    });
    shared
}

fn next_completion(queue: &QueueHandle, deadline: Instant) -> CommandWork {
    loop {
        if let Some(command) = queue.mailboxes.lock().unwrap().commands.pop_front() {
            return command;
        }
        assert!(Instant::now() < deadline, "Missing a native host response");
        std::thread::yield_now();
    }
}

pub(super) fn deliver_worker_media(owner: &mut MachineOwner) {
    let lifecycle = owner.take_disk_lifecycle();
    if !lifecycle.is_empty() {
        dispatch(lifecycle);
    }
}

pub(super) fn execute_request(owner: &mut MachineOwner, request: HostRequest) -> HostReply {
    if request.generation != owner.status().generation {
        return owner.execute_prepared(request, Ok(Default::default()), None);
    }
    let decoded = owner.decode_file_restore(&request.command).transpose();
    let mut bindings = Vec::new();
    let prepared = match &decoded {
        Ok(saved) => owner
            .plan_media_reads(&request, saved.as_ref().map(|saved| &saved.state))
            .and_then(|plan| {
                deliver_worker_media(owner);
                if plan.is_empty() {
                    return Ok(Default::default());
                }
                let events = plan
                    .reads
                    .iter()
                    .cloned()
                    .map(FrontendEvent::ReadMedia)
                    .chain(plan.rom.iter().cloned().map(FrontendEvent::ReadRestoreRom));
                let queue = dispatch(events);
                let mut pending = PendingMedia::new(plan);
                let deadline = Instant::now() + Duration::from_secs(20);
                while !pending.is_ready() {
                    match next_completion(&queue, deadline) {
                        CommandWork::MediaPrepared(reply) => {
                            if let Some(binding) = pending.accept(reply) {
                                bindings.push(binding);
                            }
                        }
                        CommandWork::RestoreRomPrepared(reply) => pending.accept_rom(reply),
                        unexpected => panic!("Unexpected media command {unexpected:?}"),
                    }
                }
                bindings.extend(pending.bindings());
                pending.finish()
            }),
        Err(error) => Err(error.clone()),
    };
    let reply = owner.execute_prepared(request, prepared, decoded.ok().flatten());
    deliver_worker_media(owner);
    if !bindings.is_empty() {
        dispatch(
            bindings
                .into_iter()
                .filter(|&binding| !owner.has_disk_binding(binding))
                .map(FrontendEvent::BindingRejected),
        );
    }
    reply
}

pub(super) struct RecordingReply(QueueHandle);

impl RecordingReply {
    pub(super) fn recv_blocking(&self) -> Result<DiskWriteFinished, String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        match next_completion(&self.0, deadline) {
            CommandWork::DiskWriteFinished(result) => Ok(result),
            other => Err(format!(
                "Expected a native publication result, got {other:?}"
            )),
        }
    }

    pub(super) fn try_recv(&self) -> Result<DiskWriteFinished, async_channel::TryRecvError> {
        let mut mailbox = self.0.mailboxes.lock().unwrap();
        match mailbox.commands.pop_front() {
            Some(CommandWork::DiskWriteFinished(result)) => Ok(result),
            Some(other) => panic!("Expected a native publication result, got {other:?}"),
            None => Err(async_channel::TryRecvError::Empty),
        }
    }
}

pub(super) fn submit_recording(owner: &mut MachineOwner, track: CompletedTrack) -> RecordingReply {
    deliver_worker_media(owner);
    RecordingReply(dispatch([FrontendEvent::CompletedTrack(track)]))
}
