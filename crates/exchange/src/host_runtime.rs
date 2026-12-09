//! Four directional queues and machine-owner lifetime in native and browser builds.

use crate::host_commands::{
    FrontendEvent, HostCommand, HostEvent, HostRequest, HostStatus, HOST_QUEUE_CAPACITY,
};
use crate::host_failure::HostFailure;
use crate::host_input::{HostInputEvent, InputQueue};
use crate::host_owner::MachineOwner;
use crate::host_video::{FrameInfo, PictureChoice, RawFrame, VideoExchange, VideoExchangeError};
use crate::input_mapping::{GamepadRecorder, GamepadSample};
#[cfg(target_arch = "wasm32")]
use browser::Worker;
#[cfg(not(target_arch = "wasm32"))]
use native_worker::{Worker, NATIVE_GAMEPADS};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const HOST_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(1);

#[derive(Debug)]
enum CommandWork {
    Request(HostRequest),
    #[cfg(target_arch = "wasm32")]
    GameOverlap(bool),
    AwaitingReply,
    DeferredReply(crate::host_commands::HostReply),
    DiskWriteFinished(crate::host_media::DiskWriteFinished),
    AdfsPrepared(crate::host_media::AdfResult),
}

#[derive(Debug)]
struct Mailboxes {
    commands: VecDeque<CommandWork>,
    queued_commands: usize,
    pending_completions: bool,
    adf_errors: std::collections::BTreeMap<u64, Vec<String>>,
    adf_pending: Option<(u64, u64)>,
    events: VecDeque<HostEvent>,
    gameplay_enabled: bool,
    #[cfg(not(target_arch = "wasm32"))]
    input_view: crate::host_commands::ViewMode,
    #[cfg(target_arch = "wasm32")]
    input_poll_seconds: f64,
    outstanding_replies: usize,
    periodic_pending: bool,
    input: InputQueue,
    keyboard_enabled: bool,
    mouse_enabled: bool,
    frontend_enabled: bool,
    gamepad_enabled: bool,
    mapping: crate::input_mapping::InputMapping,
    gamepad_samples: Vec<GamepadSample>,
    gamepad_recorder: Option<GamepadRecorder>,
    input_generation: u64,
    input_barrier: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    gamepads_started_at: std::time::SystemTime,
}

/// Remove matching messages while keeping both groups in their original order.
fn take_matching<T>(queue: &mut VecDeque<T>, matches: impl Fn(&T) -> bool) -> Vec<T> {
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

mod mailboxes;

#[derive(Debug)]
struct SharedHost {
    mailboxes: Mutex<Mailboxes>,
    video: VideoExchange,
    waiting_for_buffer: AtomicBool,
    disk_events_ready: AtomicBool,
    adf_events_ready: AtomicBool,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    recording_delivery: std::sync::OnceLock<RecordingDelivery>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    adf_trace: std::sync::OnceLock<AdfTrace>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: std::sync::OnceLock<std::thread::Thread>,
    stop: AtomicBool,
    stopped: AtomicBool,
    // Failure publication never acquires the owner's locks.
    failure: HostFailure,
}

impl SharedHost {
    fn wait_for_buffer_release(&self) {
        // Pair with the receiver's exchange below. If it already released its
        // buffer, the following slot check sees the completed reference drop.
        self.waiting_for_buffer.swap(true, Ordering::AcqRel);
    }

    fn buffer_released(&self) {
        if self.waiting_for_buffer.swap(false, Ordering::AcqRel) {
            self.wake_worker();
        }
    }

    fn new() -> Self {
        let status = Startup::default().initial_status();
        Self {
            mailboxes: Mutex::new(Mailboxes {
                queued_commands: 0,
                pending_completions: false,
                adf_errors: Default::default(),
                adf_pending: None,
                commands: VecDeque::with_capacity(HOST_QUEUE_CAPACITY),
                events: VecDeque::with_capacity(HOST_QUEUE_CAPACITY),
                gameplay_enabled: false,
                #[cfg(not(target_arch = "wasm32"))]
                input_view: status.view,
                #[cfg(target_arch = "wasm32")]
                input_poll_seconds: status.input_poll_seconds,
                outstanding_replies: 0,
                periodic_pending: false,
                input: Default::default(),
                keyboard_enabled: false,
                mouse_enabled: false,
                frontend_enabled: false,
                gamepad_enabled: false,
                mapping: Default::default(),
                gamepad_samples: Vec::new(),
                gamepad_recorder: None,
                input_generation: status.generation,
                input_barrier: None,
                #[cfg(not(target_arch = "wasm32"))]
                gamepads_started_at: std::time::SystemTime::now(),
            }),
            waiting_for_buffer: AtomicBool::new(false),
            disk_events_ready: AtomicBool::new(false),
            adf_events_ready: AtomicBool::new(false),
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
            recording_delivery: Default::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
            adf_trace: Default::default(),
            video: VideoExchange::new(
                vec![0; machine_loop::denise::frame_builder::FRAME_BUFFER_CAPACITY],
            ),
            #[cfg(not(target_arch = "wasm32"))]
            thread: Default::default(),
            stop: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            failure: HostFailure::default(),
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
#[path = "../tests/support/test_support/adf_trace.rs"]
mod adf_trace;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
pub use adf_trace::{AdfObservation, AdfTrace};

/// Holds closed tracks after they leave Exchange and before storage receives them.
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
#[derive(Debug, Clone, Default)]
pub struct RecordingDelivery(Arc<Mutex<RecordingDeliveryState>>);

#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
#[derive(Debug, Default)]
struct RecordingDeliveryState {
    released: bool,
    held: Vec<crate::host_media::ClosedTrack>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
impl RecordingDelivery {
    pub fn held(&self) -> usize {
        self.0.lock().map_or(0, |state| state.held.len())
    }

    pub fn release(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.released = true;
        }
    }

    fn take_released(&self) -> Vec<crate::host_media::ClosedTrack> {
        let Ok(mut state) = self.0.lock() else {
            return Vec::new();
        };
        if state.released {
            std::mem::take(&mut state.held)
        } else {
            Vec::new()
        }
    }

    fn hold(
        &self,
        tracks: Vec<crate::host_media::ClosedTrack>,
    ) -> Vec<crate::host_media::ClosedTrack> {
        let Ok(mut state) = self.0.lock() else {
            return tracks;
        };
        if state.released {
            let mut ready = std::mem::take(&mut state.held);
            ready.extend(tracks);
            ready
        } else {
            state.held.extend(tracks);
            Vec::new()
        }
    }
}

/// A rejected submission retains its owned command for retry by the GUI.
#[derive(Debug)]
pub struct HostBusy(pub HostCommand);

/// Event callbacks publish under the existing bounded host mailbox boundary.
#[derive(Debug, Clone)]
pub struct HostInputSender {
    shared: Arc<SharedHost>,
    repaint: Wake,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostRuntimeError {
    WorkerStopped,
    StartupFailed,
    Fatal(String),
}

/// Host integration supplies its repaint callback without granting the worker GUI access.
#[derive(Clone)]
pub struct Wake {
    repaint: Arc<dyn Fn(std::time::Duration) + Send + Sync>,
    #[cfg(target_arch = "wasm32")]
    keyboard: Option<Arc<dyn Fn(&str, Option<&str>, u64, bool) -> bool + Send + Sync>>,
}

impl std::fmt::Debug for Wake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Wake")
    }
}

impl Wake {
    pub fn new(callback: impl Fn(std::time::Duration) + Send + Sync + 'static) -> Self {
        Self {
            repaint: Arc::new(callback),
            #[cfg(target_arch = "wasm32")]
            keyboard: None,
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn with_browser_keyboard(
        mut self,
        callback: impl Fn(&str, Option<&str>, u64, bool) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.keyboard = Some(Arc::new(callback));
        self
    }

    fn request_repaint(&self) {
        (self.repaint)(std::time::Duration::ZERO);
    }

    fn request_repaint_after(&self, delay: std::time::Duration) {
        (self.repaint)(delay);
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
#[derive(Debug, Clone)]
pub struct ExecutionGate(Arc<AtomicBool>);
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
impl ExecutionGate {
    pub fn closed() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }
    pub fn open(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_open(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

mod startup;
pub use startup::Startup;

#[derive(Debug)]
pub struct Frontend {
    pub commands: CommandSender,
    pub input: HostInputSender,
    pub events: EventReceiver,
    pub pictures: PictureReceiver,
}
#[derive(Debug)]
pub struct WorkerEnds {
    ports: WorkerPorts,
    wake: Wake,
}

#[derive(Debug)]
struct WorkerPorts {
    commands: CommandReceiver,
    input: InputReceiver,
    events: EventSender,
    pictures: PictureSender,
}

#[cfg(target_arch = "wasm32")]
impl WorkerPorts {
    fn browser_handles(&self, wake: Wake) -> (HostInputSender, BrowserLifecycle) {
        (
            HostInputSender {
                shared: self.input.0.clone(),
                repaint: wake.clone(),
            },
            BrowserLifecycle {
                shared: self.events.0.clone(),
                wake,
            },
        )
    }
}

/// Page callbacks dispatch disk events and publish the worker's final outcome.
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct BrowserLifecycle {
    shared: Arc<SharedHost>,
    wake: Wake,
}

#[cfg(target_arch = "wasm32")]
impl BrowserLifecycle {
    fn notify(&self, storage: &mut crate::host_media::DiskWriteService) {
        crate::host_media::release_inactive_reservations();
        self.shared.dispatch_adf_reads();
        self.shared.dispatch_tracks(storage);
        self.wake.request_repaint();
    }

    fn finish(&self, success: bool, message: String) {
        crate::host_media::release_inactive_reservations();
        if !success {
            self.shared.failure.record(message);
        }
        self.shared.stopped.store(true, Ordering::Release);
        self.wake.request_repaint();
    }
}

#[derive(Debug)]
struct CommandReceiver(Arc<SharedHost>);
#[derive(Debug)]
struct InputReceiver(Arc<SharedHost>);
#[derive(Debug)]
struct EventSender(Arc<SharedHost>);
#[derive(Debug)]
struct PictureSender(Arc<SharedHost>);
#[derive(Debug)]
pub struct CommandSender {
    shared: Arc<SharedHost>,
}
#[derive(Debug)]
pub struct EventReceiver {
    shared: Arc<SharedHost>,
    wake: Wake,
}
#[derive(Debug)]
pub struct PictureReceiver {
    shared: Arc<SharedHost>,
    wake: Wake,
}
#[derive(Debug)]
pub struct Lifecycle {
    shared: Arc<SharedHost>,
    worker: Worker,
}

pub fn queues(wake: Wake) -> (Frontend, WorkerEnds) {
    let shared = Arc::new(SharedHost::new());
    (
        Frontend {
            commands: CommandSender {
                shared: shared.clone(),
            },
            input: HostInputSender {
                shared: shared.clone(),
                repaint: wake.clone(),
            },
            events: EventReceiver {
                shared: shared.clone(),
                wake: wake.clone(),
            },
            pictures: PictureReceiver {
                shared: shared.clone(),
                wake: wake.clone(),
            },
        },
        WorkerEnds {
            ports: WorkerPorts {
                commands: CommandReceiver(shared.clone()),
                input: InputReceiver(shared.clone()),
                events: EventSender(shared.clone()),
                pictures: PictureSender(shared),
            },
            wake,
        },
    )
}

pub fn start(ends: WorkerEnds, startup: Startup) -> Result<Lifecycle, HostRuntimeError> {
    let WorkerEnds { ports, wake } = ends;
    let shared = ports.commands.0.clone();
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    if let Some(delivery) = startup.recording_delivery.clone() {
        let _ = shared.recording_delivery.set(delivery);
    }
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    if let Some(trace) = startup.adf_trace.clone() {
        let _ = shared.adf_trace.set(trace);
    }
    let worker = Worker::start(startup, ports, wake)?;
    Ok(Lifecycle { shared, worker })
}

impl SharedHost {
    fn dispatch_adf_reads(self: &Arc<Self>) {
        if !self.adf_events_ready.load(Ordering::Acquire) {
            return;
        }
        let jobs = {
            #[cfg(not(target_arch = "wasm32"))]
            let Ok(mut boxes) = self.mailboxes.lock() else {
                return;
            };
            #[cfg(target_arch = "wasm32")]
            let mut boxes = match self.mailboxes.try_lock() {
                Ok(boxes) => boxes,
                Err(std::sync::TryLockError::WouldBlock) => {
                    browser::retry_disk_dispatch();
                    return;
                }
                Err(std::sync::TryLockError::Poisoned(_)) => return,
            };
            self.adf_events_ready.store(false, Ordering::Release);
            let jobs = take_matching(&mut boxes.events, |event| {
                matches!(event, HostEvent::ReadAdfs(_))
            });
            jobs.into_iter()
                .filter_map(|event| match event {
                    // A reset may obsolete the request before the host receives it.
                    HostEvent::ReadAdfs(job) if job.generation == boxes.input_generation => {
                        Some(job)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for job in jobs {
            let shared = self.clone();
            #[cfg(not(target_arch = "wasm32"))]
            blocking::unblock(move || {
                #[cfg(feature = "native-test-observation")]
                if let Some(trace) = shared.adf_trace.get() {
                    trace.before_read(job.request, job.generation);
                }
                let mut errors = Vec::new();
                let prepared = job.reads.read_on_host(&mut errors);
                if let Ok(mut boxes) = shared.mailboxes.lock() {
                    boxes.finish_adf_read(job.request, job.generation, prepared, errors);
                }
                shared.wake_worker();
            })
            .detach();
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(async move {
                let prepared = job.reads.read_on_host().await;
                loop {
                    match shared.mailboxes.try_lock() {
                        Ok(mut boxes) => {
                            boxes.finish_adf_read(
                                job.request,
                                job.generation,
                                prepared,
                                Vec::new(),
                            );
                            break;
                        }
                        Err(std::sync::TryLockError::Poisoned(_)) => return,
                        Err(std::sync::TryLockError::WouldBlock) => {}
                    }
                    let _ = wasm_bindgen_futures::JsFuture::from(browser::host_task_delay()).await;
                }
                crate::host_media::release_inactive_reservations();
                shared.wake_worker();
            });
        }
    }

    fn dispatch_tracks(self: &Arc<Self>, storage: &mut crate::host_media::DiskWriteService) {
        if !self.disk_events_ready.load(Ordering::Acquire) {
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
            if let Some(delivery) = self.recording_delivery.get() {
                for track in delivery.take_released() {
                    let shared = self.clone();
                    storage.submit(track, move |outcome| shared.return_disk_write(outcome));
                }
            }
            return;
        }
        let tracks: Vec<_> = {
            #[cfg(not(target_arch = "wasm32"))]
            let Ok(mut boxes) = self.mailboxes.lock() else {
                return;
            };
            #[cfg(target_arch = "wasm32")]
            let mut boxes = match self.mailboxes.try_lock() {
                Ok(boxes) => boxes,
                Err(std::sync::TryLockError::WouldBlock) => {
                    browser::retry_disk_dispatch();
                    return;
                }
                Err(std::sync::TryLockError::Poisoned(_)) => return,
            };
            self.disk_events_ready.store(false, Ordering::Release);
            take_matching(&mut boxes.events, |event| {
                matches!(event, HostEvent::ClosedTrack(_))
            })
            .into_iter()
            .filter_map(|event| match event {
                HostEvent::ClosedTrack(track) => Some(track),
                _ => None,
            })
            .collect()
        };
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        let tracks = match self.recording_delivery.get() {
            Some(gate) => gate.hold(tracks),
            None => tracks,
        };
        for track in tracks {
            let shared = self.clone();
            storage.submit(track, move |outcome| shared.return_disk_write(outcome));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn return_disk_write(self: Arc<Self>, outcome: crate::host_media::DiskWriteFinished) {
        if let Ok(mut boxes) = self.mailboxes.lock() {
            boxes.push_disk_write(outcome);
        }
        self.wake_worker();
    }

    #[cfg(target_arch = "wasm32")]
    fn return_disk_write(self: Arc<Self>, outcome: crate::host_media::DiskWriteFinished) {
        wasm_bindgen_futures::spawn_local(async move {
            loop {
                match self.mailboxes.try_lock() {
                    Ok(mut boxes) => {
                        boxes.push_disk_write(outcome);
                        break;
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => return,
                    Err(std::sync::TryLockError::WouldBlock) => {}
                }
                let _ = wasm_bindgen_futures::JsFuture::from(browser::host_task_delay()).await;
            }
            self.wake_worker();
        });
    }

    fn wake_worker(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
        #[cfg(target_arch = "wasm32")]
        browser::wake_machine_worker();
    }
}

impl CommandSender {
    fn try_command_mailboxes(&self) -> Option<std::sync::MutexGuard<'_, Mailboxes>> {
        if self.shared.failure.is_failed() || self.shared.stopped.load(Ordering::Acquire) {
            return None;
        }
        let mailboxes = self.shared.mailboxes.try_lock().ok()?;
        if mailboxes.queued_commands == HOST_QUEUE_CAPACITY
            || self.shared.stop.load(Ordering::Acquire)
        {
            return None;
        }
        Some(mailboxes)
    }

    #[cfg(target_arch = "wasm32")]
    fn try_game_overlap(&self, active: bool) -> bool {
        let Some(mut mailboxes) = self.try_command_mailboxes() else {
            return false;
        };
        mailboxes.queue_game_overlap(active);
        drop(mailboxes);
        self.shared.wake_worker();
        true
    }

    pub fn try_send(&mut self, request: HostRequest) -> Result<(), HostBusy> {
        let Some(mut mailboxes) = self.try_command_mailboxes() else {
            return Err(HostBusy(request.command));
        };
        let pausing = matches!(
            request.command,
            HostCommand::Pause | HostCommand::PauseForNavigation | HostCommand::SuspendForStorage
        );
        if pausing {
            mailboxes.mapping.release();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let changing_view =
            matches!(&request.command,HostCommand::SwitchView(view) if *view!=mailboxes.input_view);
        #[cfg(target_arch = "wasm32")]
        let changing_view = false;
        #[cfg(not(target_arch = "wasm32"))]
        if changing_view {
            mailboxes.mapping.release_for_view_change();
        }
        if pausing || changing_view {
            mailboxes.input.clear();
            mailboxes.input_barrier = Some(request.id);
        }
        mailboxes.queued_commands += 1;
        mailboxes.commands.push_back(CommandWork::Request(request));
        drop(mailboxes);
        self.shared.wake_worker();
        Ok(())
    }
}

impl EventReceiver {
    pub fn try_recv(&mut self) -> Result<Option<FrontendEvent>, HostRuntimeError> {
        if self.shared.failure.is_failed() {
            return Err(self.shared.failure.error());
        }
        let mut boxes = match self.shared.mailboxes.try_lock() {
            Ok(boxes) => boxes,
            Err(_) => {
                self.wake.request_repaint_after(HOST_RETRY_DELAY);
                return Ok(None);
            }
        };
        if matches!(
            boxes.events.front(),
            Some(HostEvent::ClosedTrack(_) | HostEvent::ReadAdfs(_))
        ) {
            // The platform adapter drains these in closure order even when draws stop.
            return Ok(None);
        }
        let event = boxes.events.pop_front().and_then(|event| match event {
            HostEvent::Frontend(FrontendEvent::Reply(mut reply)) => {
                if let Some(errors) = boxes.adf_errors.remove(&reply.id) {
                    crate::host_media::append_preparation_failures(&mut reply, errors);
                }
                Some(FrontendEvent::Reply(reply))
            }
            HostEvent::Frontend(event) => Some(event),
            HostEvent::RunningSample(status) => {
                boxes.periodic_pending = false;
                Some(FrontendEvent::StatusChanged(status))
            }
            HostEvent::ClosedTrack(_) | HostEvent::ReadAdfs(_) => None,
        });
        if matches!(event, Some(FrontendEvent::Reply(_))) {
            boxes.outstanding_replies -= 1;
        }
        drop(boxes);
        if event.is_some() {
            self.shared.wake_worker();
        }
        Ok(event)
    }
}

/// The borrow of the receiver admits one dequeued picture at a time.
#[derive(Debug)]
pub struct FrameReady<'a> {
    pub info: FrameInfo,
    frame: Option<RawFrame>,
    receiver: &'a PictureReceiver,
}
impl FrameReady<'_> {
    pub fn pixels(&self) -> &[u32] {
        self.frame.as_ref().map_or(&[], RawFrame::pixels)
    }
}
impl Drop for FrameReady<'_> {
    fn drop(&mut self) {
        drop(self.frame.take());
        self.receiver.shared.buffer_released();
    }
}

impl PictureReceiver {
    pub fn try_recv(&mut self) -> Result<Option<FrameReady<'_>>, VideoExchangeError> {
        self.take(|_| PictureChoice::Accept, false)
    }
    pub fn try_select(
        &mut self,
        choose: impl FnMut(FrameInfo) -> PictureChoice,
    ) -> Result<Option<FrameReady<'_>>, VideoExchangeError> {
        self.take(choose, true)
    }
    fn take(
        &mut self,
        choose: impl FnMut(FrameInfo) -> PictureChoice,
        newest: bool,
    ) -> Result<Option<FrameReady<'_>>, VideoExchangeError> {
        if self.shared.failure.is_failed() {
            return Ok(None);
        }
        let (frame, released) = self.shared.video.take(choose, newest, || {
            self.wake.request_repaint_after(HOST_RETRY_DELAY)
        })?;
        if released {
            self.shared.buffer_released();
        }
        Ok(frame.map(|frame| FrameReady {
            info: frame.info,
            frame: Some(frame),
            receiver: self,
        }))
    }
}

impl Lifecycle {
    pub fn error(&self) -> Option<HostRuntimeError> {
        self.shared.failure.poll(|| {
            self.worker.is_finished(&self.shared) && !self.shared.stopped.load(Ordering::Acquire)
        })
    }
    pub fn finish_shutdown(&mut self) -> Result<bool, HostRuntimeError> {
        if let Some(error) = self.error() {
            return Err(error);
        }
        Ok(self.shared.stopped.load(Ordering::Acquire) && self.worker.is_finished(&self.shared))
    }
}
impl Drop for Lifecycle {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(mut target) = NATIVE_GAMEPADS.lock() {
            if target
                .as_ref()
                .is_some_and(|sender| Arc::ptr_eq(&sender.shared, &self.shared))
            {
                *target = None;
            }
        }
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wake_worker();
        self.worker.join();
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod floppy_log;

#[cfg(not(target_arch = "wasm32"))]
mod native_worker {
    use super::floppy_log;
    use super::worker::{WorkerLoop, WorkerWait};
    use super::{
        HostInputSender, HostRuntimeError, MachineOwner, Mutex, Ordering, SharedHost, Startup,
        Wake, WorkerPorts,
    };
    use crate::host_commands::StorageFailure;

    #[cfg(panic = "abort")]
    compile_error!("The native machine owner requires panic=unwind for fatal invariant reporting");

    pub(super) static NATIVE_GAMEPADS: Mutex<Option<HostInputSender>> = Mutex::new(None);
    static NATIVE_GAMEPAD_LISTENER: std::sync::Once = std::sync::Once::new();
    const MAX_NATIVE_SLEEP: std::time::Duration = std::time::Duration::from_millis(1);

    impl HostInputSender {
        pub fn start_native_gamepads(&self) -> bool {
            let Ok(mut target) = NATIVE_GAMEPADS.try_lock() else {
                return false;
            };
            *target = Some(self.clone());
            NATIVE_GAMEPAD_LISTENER.call_once(|| {
                std::thread::spawn(crate::host_gamepads::listen_gamepads);
            });
            true
        }
    }

    #[derive(Debug)]
    pub(super) struct Worker {
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Worker {
        pub(super) fn start(
            mut startup: Startup,
            ports: WorkerPorts,
            context: Wake,
        ) -> Result<Self, HostRuntimeError> {
            let shared = ports.commands.0.clone();
            let directory = startup.floppy_log_directory.take();
            Ok(Self {
                thread: Some(std::thread::spawn(move || {
                    let _ = shared.thread.set(std::thread::current());
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(feature = "native-test-observation")]
                        let gate = startup.execution_gate.take();
                        let mut owner = startup.build()?;
                        #[cfg(feature = "native-test-observation")]
                        {
                            owner.execution_gate = gate;
                        }
                        let log = directory.map(|directory| {
                            let host = shared.clone();
                            let wake = context.clone();
                            floppy_log::Writer::new(
                                directory,
                                Wake::new(move |delay| {
                                    host.wake_worker();
                                    wake.request_repaint_after(delay);
                                }),
                            )
                        });
                        let (log_errors, log_task) = if let Some(log) = log {
                            owner.attach_floppy_log(log.queue);
                            (Some(log.errors), Some(log.task))
                        } else {
                            (None, None)
                        };
                        run_native(owner, ports, &context, log_errors, log_task);
                        Ok::<_, String>(())
                    }));
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(message)) => shared.failure.record(message),
                        Err(payload) => {
                            let text = payload
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                                .unwrap_or_else(|| {
                                    "Machine owner panicked without a text diagnostic".into()
                                });
                            shared.failure.record(text);
                        }
                    }
                    shared.stopped.store(true, Ordering::Release);
                    context.request_repaint();
                })),
            })
        }

        pub(super) fn is_finished(&self, _shared: &SharedHost) -> bool {
            self.thread
                .as_ref()
                .is_some_and(|worker| worker.is_finished())
        }

        pub(super) fn join(&mut self) {
            if let Some(worker) = self.thread.take() {
                let _ = worker.join();
            }
        }
    }

    fn run_native(
        owner: MachineOwner,
        ports: WorkerPorts,
        context: &Wake,
        log_errors: Option<async_channel::Receiver<StorageFailure>>,
        mut log_task: Option<floppy_log::LogTask>,
    ) {
        let shared = &ports.events.0;
        let mut storage = crate::host_media::DiskWriteService::default();
        let clock = std::time::Instant::now();
        let mut worker = WorkerLoop::new(owner);
        loop {
            if let Some(error) = log_errors
                .as_ref()
                .and_then(|errors| errors.try_recv().ok())
            {
                if let Ok(mut boxes) = shared.mailboxes.lock() {
                    boxes.events.push_back(super::HostEvent::Frontend(
                        super::FrontendEvent::StorageFailure(error),
                    ));
                    context.request_repaint();
                }
            }
            let started = std::time::Instant::now();
            let (notify, wait) = worker.tick(&ports, clock.elapsed().as_secs_f64(), || {
                started.elapsed().as_secs_f64()
            });
            shared.dispatch_adf_reads();
            shared.dispatch_tracks(&mut storage);
            if let Some(log_task) = &mut log_task {
                log_task.start_if_queued();
            }
            if notify {
                context.request_repaint();
            }
            match wait {
                WorkerWait::Event => std::thread::park(),
                // Windows address-based timed parking has a coarse timer quantum.
                // Sleep uses the high-resolution timer; bound waits to service commands.
                WorkerWait::Delay(delay) if !delay.is_zero() => {
                    std::thread::sleep(delay.min(MAX_NATIVE_SLEEP))
                }
                WorkerWait::Delay(_) => {}
                WorkerWait::Stop => break,
            }
        }
        drop(worker);
        if let Some(log_task) = log_task {
            log_task.finish();
        }
        if let Some(errors) = log_errors {
            if let Ok(mut boxes) = shared.mailboxes.lock() {
                while let Ok(error) = errors.try_recv() {
                    boxes.events.push_back(super::HostEvent::Frontend(
                        super::FrontendEvent::StorageFailure(error),
                    ));
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))]
pub use browser::host_now;
#[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
pub(crate) use browser::observe_disk_recording_gates;
#[cfg(target_arch = "wasm32")]
pub use browser::{
    host_release_pending, host_window_active, package_overlapping, package_task, poll_package_task,
    register_package, register_packaged_disk, take_pointer_capture_loss, toggle_game_fullscreen,
};

mod input;
#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
#[path = "../tests/support/native_runtime_fixture.rs"]
mod native_runtime_fixture;
mod worker;

#[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
#[path = "../tests/support/browser_owner_observation.rs"]
mod browser_owner_observation;

#[cfg(all(test, feature = "fps-benchmark", not(target_arch = "wasm32")))]
#[path = "../tests/support/test_host_runtime_peak_notification.rs"]
mod test_host_runtime_peak_notification;

#[cfg(not(target_arch = "wasm32"))]
mod gamepads;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use gamepads::collect_native_gamepad;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_host_runtime_regressions.rs"]
mod test_host_runtime_regressions;
