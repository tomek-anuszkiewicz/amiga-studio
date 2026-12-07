//! Bounded host exchange and machine-owner lifetime in native and browser builds.

use crate::host_commands::{
    HostCommand, HostReply, HostRequest, HostStatus, StorageFailures, HOST_QUEUE_CAPACITY,
};
use crate::host_failure::HostFailure;
use crate::host_input::{HostInputEvent, InputQueue};
use crate::host_owner::MachineOwner;
use crate::host_video::{FrameInfo, VideoExchange, VideoExchangeError, VideoRead};
use crate::input_mapping::{GamepadRecorder, GamepadSample};
#[cfg(target_arch = "wasm32")]
use browser::Worker;
#[cfg(not(target_arch = "wasm32"))]
use native_worker::{Worker, NATIVE_GAMEPADS};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

pub(crate) const HOST_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(1);

#[derive(Debug)]
struct Mailboxes {
    commands: VecDeque<HostRequest>,
    replies: VecDeque<HostReply>,
    status: HostStatus,
    storage_failures: StorageFailures,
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

impl Mailboxes {
    fn publish_status(&mut self, status: HostStatus, owner: &mut MachineOwner) -> bool {
        #[cfg(feature = "fps-benchmark")]
        let peak_finished = status.fps_peak_ready && !self.status.fps_peak_ready;
        self.status = status;
        let failures = owner.take_storage_reports();
        let notify = !failures.is_empty();
        for failure in failures {
            self.storage_failures.push(failure);
        }
        #[cfg(feature = "fps-benchmark")]
        let notify = notify || peak_finished;
        notify
    }

    fn gameplay_active(&self) -> bool {
        self.status.gameplay_enabled() && self.input_barrier.is_none()
    }

    fn gamepads_active(&self) -> bool {
        self.gamepad_enabled && self.gameplay_active()
    }

    fn sample_gamepads(
        &mut self,
        samples: Vec<crate::input_mapping::GamepadSample>,
        active: bool,
        frontend_allowed: bool,
    ) -> bool {
        let actions_before = self.mapping.actions.len();
        let devices = samples
            .iter()
            .map(|pad| crate::input_mapping::GamepadInfo {
                identity: pad.identity.clone(),
                name: pad.name.clone(),
            })
            .collect();
        let recording_change = self
            .gamepad_recorder
            .as_mut()
            .is_some_and(|recorder| recorder.sample(&samples, frontend_allowed));
        let devices_changed = self.mapping.available != devices;
        for event in self.mapping.update_devices(devices) {
            self.push_input(event);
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

    fn resolve_input(&mut self, event: HostInputEvent) {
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

    fn push_input(&mut self, event: HostInputEvent) {
        if self.input_generation != self.status.generation {
            self.input.clear();
            self.input_generation = self.status.generation;
        }
        let overflow = self.input.overflow_count;
        self.input.push(event);
        if overflow != self.input.overflow_count {
            self.mapping.release();
        }
    }
}

#[derive(Debug)]
struct SharedHost {
    mailboxes: Mutex<Mailboxes>,
    video: VideoExchange,
    stop: AtomicBool,
    stopped: AtomicBool,
    // Failure publication never acquires the owner's locks.
    failure: HostFailure,
}

impl SharedHost {
    fn new(owner: &MachineOwner) -> Self {
        let status = owner.status();
        Self {
            mailboxes: Mutex::new(Mailboxes {
                commands: VecDeque::with_capacity(HOST_QUEUE_CAPACITY),
                replies: VecDeque::with_capacity(HOST_QUEUE_CAPACITY),
                status,
                storage_failures: Default::default(),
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
            video: VideoExchange::new(vec![0; owner.video_storage_len()]),
            stop: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            failure: HostFailure::default(),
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
    repaint: egui::Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostRuntimeError {
    WorkerStopped,
    StartupFailed,
    Fatal(String),
}

/// The GUI owns this handle; the worker exclusively owns the live machine.
#[derive(Debug)]
pub struct HostRuntime {
    shared: Arc<SharedHost>,
    repaint: egui::Context,
    worker: Worker,
    status: HostStatus,
    storage_failures: StorageFailures,
    next_request: u64,
    generation_barrier: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    view_barrier: Option<(u64, u64)>,
}

impl HostRuntime {
    pub fn start(owner: MachineOwner, context: egui::Context) -> Result<Self, HostRuntimeError> {
        Self::start_inner(
            owner,
            context,
            #[cfg(not(target_arch = "wasm32"))]
            None,
        )
    }

    /// Starts a desktop owner with its append-only runtime floppy error log.
    /// An unavailable application data directory is reported when a write is needed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start_with_floppy_log(
        owner: MachineOwner,
        context: egui::Context,
        data_directory: Option<std::path::PathBuf>,
    ) -> Result<Self, HostRuntimeError> {
        let log = floppy_log::Writer::new(data_directory, context.clone());
        Self::start_inner(owner, context, Some(log))
    }

    fn start_inner(
        owner: MachineOwner,
        context: egui::Context,
        #[cfg(not(target_arch = "wasm32"))] log: Option<floppy_log::Writer>,
    ) -> Result<Self, HostRuntimeError> {
        let status = owner.status();
        let shared = Arc::new(SharedHost::new(&owner));
        let worker_shared = shared.clone();
        let repaint = context.clone();
        let worker = Worker::start(
            owner,
            worker_shared,
            context,
            #[cfg(not(target_arch = "wasm32"))]
            log,
        )?;
        Ok(Self {
            shared,
            repaint,
            worker,
            status,
            storage_failures: Default::default(),
            next_request: 1,
            generation_barrier: None,
            #[cfg(not(target_arch = "wasm32"))]
            view_barrier: None,
        })
    }

    pub fn status(&self) -> HostStatus {
        self.status
    }

    pub(crate) fn take_storage_failures(&mut self) -> StorageFailures {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(failure) = self.worker.take_floppy_log_error() {
            self.storage_failures.push(failure);
        }
        std::mem::take(&mut self.storage_failures)
    }

    pub fn input_sender(&self) -> HostInputSender {
        HostInputSender {
            shared: self.shared.clone(),
            repaint: self.repaint.clone(),
        }
    }

    fn wake_worker(&self) {
        self.worker.wake(&self.shared);
    }

    pub fn submit(&mut self, command: HostCommand) -> Result<u64, HostBusy> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.view_pending() && matches!(&command, HostCommand::SwitchView(_)) {
            return Err(HostBusy(command));
        }
        if self.generation_barrier.is_some()
            || self.status.shutdown
            || self.shared.failure.is_failed()
            || self.shared.stopped.load(Ordering::Acquire)
        {
            return Err(HostBusy(command));
        }
        let changes_generation = matches!(
            &command,
            HostCommand::Reset
                | HostCommand::ResetWarm
                | HostCommand::ResetPlayer(_)
                | HostCommand::Launch { .. }
                | HostCommand::ReconfigurePorts(_)
                | HostCommand::QuickLoad { .. }
        );
        let changes_generation = changes_generation
            || matches!(
                &command,
                HostCommand::RestorePlayer { .. } | HostCommand::LoadPlayerQuick { .. }
            );
        let Ok(mut mailboxes) = self.shared.mailboxes.try_lock() else {
            return Err(HostBusy(command));
        };
        if mailboxes.commands.len() == HOST_QUEUE_CAPACITY
            || self.shared.stop.load(Ordering::Acquire)
        {
            return Err(HostBusy(command));
        }
        let id = self.next_request;
        self.next_request = self.next_request.wrapping_add(1);
        if changes_generation {
            self.generation_barrier = Some(id);
        }
        let pausing = matches!(
            &command,
            HostCommand::Pause | HostCommand::PauseForNavigation | HostCommand::SuspendForStorage
        );
        if pausing {
            mailboxes.mapping.release();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let changing_view = if matches!(&command, HostCommand::SwitchView(view) if *view != self.status.view)
        {
            self.view_barrier = Some((id, self.status.view_epoch));
            mailboxes.mapping.release_for_view_change();
            true
        } else {
            false
        };
        let release_input = pausing;
        #[cfg(not(target_arch = "wasm32"))]
        let release_input = release_input || changing_view;
        if release_input {
            mailboxes.input.clear();
            mailboxes.input_barrier = Some(id);
        }
        mailboxes
            .commands
            .push_back(self.status.request(id, command));
        drop(mailboxes);
        self.wake_worker();
        Ok(id)
    }

    fn is_worker_finished(&self) -> bool {
        self.worker.is_finished(&self.shared)
    }

    pub fn poll(&mut self) -> Result<Vec<HostReply>, HostRuntimeError> {
        if self.shared.failure.is_failed() {
            self.status.running = false;
            self.status.continuous_run = false;
            self.status.pause_pending = false;
            return Err(self.shared.failure.error());
        }
        let mut mailboxes = match self.shared.mailboxes.try_lock() {
            Ok(mailboxes) => mailboxes,
            Err(TryLockError::WouldBlock) => return Ok(Vec::new()),
            Err(TryLockError::Poisoned(_)) => {
                // Unwinding can poison the lock before the outer catch publishes
                // the diagnostic. Wait for that boundary instead of latching a
                // generic mailbox error that would hide the original failure.
                if let Some(error) = self.shared.failure.poll(|| self.is_worker_finished()) {
                    self.status.running = false;
                    self.status.continuous_run = false;
                    self.status.pause_pending = false;
                    return Err(error);
                }
                self.repaint.request_repaint_after(HOST_RETRY_DELAY);
                return Ok(Vec::new());
            }
        };
        // A command reply can be queued before the worker publishes the status
        // used by input ingress. Expose replies only after that publication.
        let published_replies = mailboxes
            .replies
            .iter()
            .take_while(|reply| reply.status.revision <= mailboxes.status.revision)
            .count();
        let generation_acknowledged = self.generation_barrier.is_none_or(|id| {
            mailboxes
                .replies
                .iter()
                .take(published_replies)
                .any(|reply| reply.id == id)
        });
        if (generation_acknowledged || mailboxes.status.generation == self.status.generation)
            && mailboxes.status.revision >= self.status.revision
        {
            self.status = mailboxes.status;
        }
        self.storage_failures
            .extend(std::mem::take(&mut mailboxes.storage_failures));
        if let Some(error) = self
            .shared
            .failure
            .poll(|| self.is_worker_finished() && !self.status.shutdown)
        {
            self.status.running = false;
            self.status.continuous_run = false;
            self.status.pause_pending = false;
            return Err(error);
        }
        let replies: Vec<HostReply> = mailboxes.replies.drain(..published_replies).collect();
        for reply in &replies {
            if reply.status.revision >= self.status.revision {
                self.status = reply.status;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((id, epoch)) = self.view_barrier {
            if self.status.view_epoch != epoch
                || replies
                    .iter()
                    .any(|reply| reply.id == id && !reply.status.switch_pending)
            {
                self.view_barrier = None;
            }
        }
        if replies
            .iter()
            .any(|reply| Some(reply.id) == self.generation_barrier)
        {
            self.generation_barrier = None;
        }
        drop(mailboxes);
        if !replies.is_empty() {
            self.wake_worker();
        }
        Ok(replies)
    }

    pub fn try_consume<T>(
        &mut self,
        read: impl FnOnce(FrameInfo, HostStatus, &[u32]) -> T,
    ) -> Result<VideoRead<T>, VideoExchangeError> {
        if self.shared.failure.is_failed() {
            return Ok(VideoRead::Pending);
        }
        if self.generation_barrier.is_some() {
            return Ok(VideoRead::Pending);
        }
        // Publication holds this same lock until matching status is visible.
        // The GUI only tries the lock, then releases it before pixel conversion.
        let mut mailboxes = match self.shared.mailboxes.try_lock() {
            Ok(mailboxes) => Some(mailboxes),
            Err(TryLockError::WouldBlock) => {
                // The ready-image notification may already have been consumed.
                // Retry contention once work can finish; an empty slot never polls.
                self.repaint.request_repaint_after(HOST_RETRY_DELAY);
                return Ok(VideoRead::Pending);
            }
            Err(TryLockError::Poisoned(_)) => {
                // Terminal reporting belongs to poll, after the owner boundary.
                self.repaint.request_repaint_after(HOST_RETRY_DELAY);
                return Ok(VideoRead::Pending);
            }
        };
        if let Some(mailboxes) = &mailboxes {
            if mailboxes.status.revision >= self.status.revision {
                self.status = mailboxes.status;
            }
        }
        let status = self.status;
        let result = self
            .shared
            .video
            .try_consume(status.generation, |info, pixels| {
                drop(mailboxes.take());
                read(info, status, pixels)
            })?;
        drop(mailboxes);
        Ok(result)
    }

    /// Finishes an acknowledged shutdown without waiting on an active worker.
    pub fn finish_shutdown(&mut self) -> Result<Option<rtc::RtcBattery>, HostRuntimeError> {
        if self.shared.failure.is_failed() {
            return Err(self.shared.failure.error());
        }
        self.worker.finish_shutdown(&self.shared, &mut self.status)
    }
}

impl Drop for HostRuntime {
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
        self.wake_worker();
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
        Arc, HostInputSender, HostRuntime, HostRuntimeError, HostStatus, MachineOwner, Mutex,
        Ordering, SharedHost,
    };
    use crate::host_commands::StorageFailure;

    #[cfg(panic = "abort")]
    compile_error!("The native machine owner requires panic=unwind for fatal invariant reporting");

    pub(super) static NATIVE_GAMEPADS: Mutex<Option<HostInputSender>> = Mutex::new(None);
    static NATIVE_GAMEPAD_LISTENER: std::sync::Once = std::sync::Once::new();
    const MAX_NATIVE_SLEEP: std::time::Duration = std::time::Duration::from_millis(1);

    impl HostRuntime {
        pub(crate) fn start_native_gamepads(&self) -> bool {
            let Ok(mut target) = NATIVE_GAMEPADS.try_lock() else {
                return false;
            };
            *target = Some(self.input_sender());
            NATIVE_GAMEPAD_LISTENER.call_once(|| {
                std::thread::spawn(crate::host_gamepads::listen_gamepads);
            });
            true
        }

        pub(crate) fn view_pending(&self) -> bool {
            self.view_barrier.is_some()
        }
    }

    #[derive(Debug)]
    pub(super) struct Worker {
        thread: Option<std::thread::JoinHandle<rtc::RtcBattery>>,
        log_errors: Option<async_channel::Receiver<StorageFailure>>,
    }

    impl Worker {
        pub(super) fn start(
            mut owner: MachineOwner,
            shared: Arc<SharedHost>,
            context: egui::Context,
            log: Option<floppy_log::Writer>,
        ) -> Result<Self, HostRuntimeError> {
            let (log_errors, log_task) = if let Some(log) = log {
                owner.attach_floppy_log(log.queue);
                (Some(log.errors), Some(log.task))
            } else {
                (None, None)
            };
            Ok(Self {
                thread: Some(std::thread::spawn(move || {
                    run_native(owner, shared, context, log_task)
                })),
                log_errors,
            })
        }

        pub(super) fn take_floppy_log_error(&self) -> Option<StorageFailure> {
            self.log_errors.as_ref()?.try_recv().ok()
        }

        pub(super) fn wake(&self, _shared: &SharedHost) {
            if let Some(worker) = &self.thread {
                worker.thread().unpark();
            }
        }

        pub(super) fn is_finished(&self, _shared: &SharedHost) -> bool {
            self.thread
                .as_ref()
                .is_some_and(|worker| worker.is_finished())
        }

        pub(super) fn finish_shutdown(
            &mut self,
            shared: &SharedHost,
            status: &mut HostStatus,
        ) -> Result<Option<rtc::RtcBattery>, HostRuntimeError> {
            if !self.is_finished(shared) {
                return Ok(None);
            }
            match self.thread.take().map(|worker| worker.join()) {
                Some(Ok(battery)) => {
                    // Completion can race the GUI's last nonblocking poll. A
                    // caught fatal panic also returns normally from the thread.
                    if shared.failure.is_failed() {
                        return Err(shared.failure.error());
                    }
                    status.shutdown = true;
                    status.running = false;
                    status.continuous_run = false;
                    status.pause_pending = false;
                    status.battery = battery;
                    Ok(Some(battery))
                }
                Some(Err(_)) => Err(HostRuntimeError::WorkerStopped),
                None => Ok(None),
            }
        }

        pub(super) fn join(&mut self) {
            if let Some(worker) = self.thread.take() {
                let _ = worker.join();
            }
        }
    }

    fn run_native(
        owner: MachineOwner,
        shared: Arc<SharedHost>,
        context: egui::Context,
        mut log_task: Option<floppy_log::LogTask>,
    ) -> rtc::RtcBattery {
        let clock = std::time::Instant::now();
        let mut worker = WorkerLoop::new(owner);
        // The battery belongs to the last healthy owner boundary. Never inspect or
        // publish the partially advanced machine after a fatal failure.
        let battery = worker.battery();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop {
            let started = std::time::Instant::now();
            let (notify, wait) = worker.tick(&shared, clock.elapsed().as_secs_f64(), || {
                started.elapsed().as_secs_f64()
            });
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
                WorkerWait::Stop => return worker.battery(),
            }
        }));
        let battery = match result {
            Ok(battery) => battery,
            Err(payload) => {
                let message = if let Some(message) = payload.downcast_ref::<String>() {
                    message.clone()
                } else if let Some(message) = payload.downcast_ref::<&str>() {
                    (*message).to_owned()
                } else {
                    "Machine owner panicked without a text diagnostic".to_owned()
                };
                shared.failure.record(message);
                battery
            }
        };
        // Dropping the owner closes the writer input. Finish queued appends
        // before reporting that native shutdown is complete.
        drop(worker);
        if let Some(log_task) = log_task {
            log_task.finish();
        }
        shared.stopped.store(true, Ordering::Release);
        context.request_repaint();
        battery
    }
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))]
pub(crate) use browser::host_now;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{host_release_pending, host_window_active, take_pointer_capture_loss};

mod input;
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
