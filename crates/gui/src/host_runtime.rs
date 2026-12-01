//! Bounded host exchange and machine-owner lifetime on desktop and the web.

use crate::host_commands::{HostCommand, HostReply, HostRequest, HostStatus, HOST_QUEUE_CAPACITY};
use crate::host_failure::HostFailure;
use crate::host_input::{HostInputEvent, InputQueue};
use crate::host_owner::MachineOwner;
use crate::host_video::{FrameInfo, VideoExchange, VideoExchangeError, VideoRead};
use crate::input_mapping::{GamepadRecorder, GamepadSample};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

#[cfg(all(not(target_arch = "wasm32"), panic = "abort"))]
compile_error!("The native machine owner requires panic=unwind for fatal invariant reporting");

pub(crate) const HOST_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(1);
#[cfg(target_arch = "wasm32")]
const WEB_WAIT_FOR_EVENT: f64 = -1.0;
#[cfg(target_arch = "wasm32")]
const WEB_STOPPED: f64 = -2.0;

#[derive(Debug)]
struct Mailboxes {
    commands: VecDeque<HostRequest>,
    replies: VecDeque<HostReply>,
    status: HostStatus,
    disk_write_errors: [Option<Arc<str>>; config::FLOPPY_DRIVE_COUNT],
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

#[cfg(not(target_arch = "wasm32"))]
static NATIVE_GAMEPADS: Mutex<Option<HostInputSender>> = Mutex::new(None);
#[cfg(not(target_arch = "wasm32"))]
static NATIVE_GAMEPAD_LISTENER: std::sync::Once = std::sync::Once::new();
#[cfg(not(target_arch = "wasm32"))]
const MAX_NATIVE_SLEEP: std::time::Duration = std::time::Duration::from_millis(1);

#[derive(Debug)]
struct SharedHost {
    mailboxes: Mutex<Mailboxes>,
    video: VideoExchange,
    stop: AtomicBool,
    stopped: AtomicBool,
    // Failure publication never acquires the owner's locks.
    failure: HostFailure,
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
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<std::thread::JoinHandle<rtc::RtcBattery>>,
    #[cfg(target_arch = "wasm32")]
    worker: web_sys::Worker,
    status: HostStatus,
    disk_write_errors: [Option<Arc<str>>; config::FLOPPY_DRIVE_COUNT],
    next_request: u64,
    generation_barrier: Option<u64>,
    view_barrier: Option<(u64, u64)>,
}

impl HostRuntime {
    pub fn start(owner: MachineOwner, context: egui::Context) -> Result<Self, HostRuntimeError> {
        let spare = vec![0; owner.video_storage_len()];
        let status = owner.status();
        let shared = Arc::new(SharedHost {
            mailboxes: Mutex::new(Mailboxes {
                commands: VecDeque::with_capacity(HOST_QUEUE_CAPACITY),
                replies: VecDeque::with_capacity(HOST_QUEUE_CAPACITY),
                status,
                disk_write_errors: Default::default(),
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
            video: VideoExchange::new(spare),
            stop: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            failure: HostFailure::default(),
        });
        let worker_shared = shared.clone();
        let repaint = context.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let worker = std::thread::spawn(move || run_native(owner, worker_shared, context));
        #[cfg(target_arch = "wasm32")]
        let worker = start_web(owner, worker_shared, context)?;
        Ok(Self {
            shared,
            repaint,
            #[cfg(not(target_arch = "wasm32"))]
            worker: Some(worker),
            #[cfg(target_arch = "wasm32")]
            worker,
            status,
            disk_write_errors: Default::default(),
            next_request: 1,
            generation_barrier: None,
            view_barrier: None,
        })
    }

    pub fn status(&self) -> HostStatus {
        self.status
    }

    pub fn disk_write_error(&self, drive: usize) -> Option<String> {
        self.disk_write_errors
            .get(drive)?
            .as_deref()
            .map(str::to_owned)
    }

    pub fn input_sender(&self) -> HostInputSender {
        HostInputSender {
            shared: self.shared.clone(),
            repaint: self.repaint.clone(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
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

    fn wake_worker(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
        #[cfg(target_arch = "wasm32")]
        if self
            .worker
            .post_message(&wasm_bindgen::JsValue::NULL)
            .is_err()
        {
            self.shared.failure.mark_failed();
        }
    }

    pub(crate) fn view_pending(&self) -> bool {
        self.view_barrier.is_some()
    }

    pub fn submit(&mut self, command: HostCommand) -> Result<u64, HostBusy> {
        let switching = matches!(&command, HostCommand::SwitchView(_));
        if self.generation_barrier.is_some()
            || (switching && self.view_barrier.is_some())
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
                | HostCommand::RestorePlayer { .. }
                | HostCommand::LoadPlayerQuick { .. }
                | HostCommand::ReconfigurePorts(_)
                | HostCommand::QuickLoad { .. }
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
        let changing_view =
            matches!(&command, HostCommand::SwitchView(view) if *view != self.status.view);
        if changing_view {
            self.view_barrier = Some((id, self.status.view_epoch));
            mailboxes.mapping.release_for_view_change();
        } else if matches!(&command, HostCommand::Pause) {
            mailboxes.mapping.release();
        }
        if changing_view || matches!(&command, HostCommand::Pause) {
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
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.worker
                .as_ref()
                .is_some_and(|worker| worker.is_finished())
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.shared.stopped.load(Ordering::Acquire)
        }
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
            self.disk_write_errors = mailboxes.disk_write_errors.clone();
        }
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
        #[cfg(target_arch = "wasm32")]
        return Ok(self
            .shared
            .stopped
            .load(Ordering::Acquire)
            .then_some(self.status.battery));
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.is_finished())
            {
                return Ok(None);
            }
            match self.worker.take().map(|worker| worker.join()) {
                Some(Ok(battery)) => {
                    // Completion can race the GUI's last nonblocking poll. A
                    // caught fatal panic also returns normally from the thread.
                    if self.shared.failure.is_failed() {
                        return Err(self.shared.failure.error());
                    }
                    self.status.shutdown = true;
                    self.status.running = false;
                    self.status.continuous_run = false;
                    self.status.pause_pending = false;
                    self.status.battery = battery;
                    Ok(Some(battery))
                }
                Some(Err(_)) => Err(HostRuntimeError::WorkerStopped),
                None => Ok(None),
            }
        }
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
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct WorkerLoop {
    owner: MachineOwner,
    shared: Arc<SharedHost>,
    pending_reply: Option<HostReply>,
    processed_control: Option<u64>,
    #[cfg(target_arch = "wasm32")]
    pending_request: Option<HostRequest>,
}

enum WorkerWait {
    Event,
    Delay(std::time::Duration),
    Stop,
}

impl WorkerLoop {
    fn tick(&mut self, now: f64, elapsed: impl Fn() -> f64) -> (bool, WorkerWait) {
        if self.shared.stop.load(Ordering::Acquire) {
            return (false, WorkerWait::Stop);
        }
        let previous = self.owner.status();
        let Self {
            owner,
            shared,
            pending_reply,
            processed_control,
            #[cfg(target_arch = "wasm32")]
            pending_request,
        } = self;
        let mut notify = false;
        let mut contended = false;
        for _ in 0..HOST_QUEUE_CAPACITY {
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
            let request = match shared.mailboxes.try_lock() {
                Ok(mut mailboxes) => {
                    if let Some(reply) = pending_reply.take() {
                        if mailboxes.replies.len() == HOST_QUEUE_CAPACITY {
                            *pending_reply = Some(reply);
                            break;
                        }
                        mailboxes.replies.push_back(reply);
                        notify = true;
                    }
                    if owner.status().shutdown {
                        break;
                    }
                    if mailboxes.replies.len() == HOST_QUEUE_CAPACITY {
                        break;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let request = mailboxes.commands.pop_front();
                    #[cfg(target_arch = "wasm32")]
                    let request = pending_request
                        .take()
                        .or_else(|| mailboxes.commands.pop_front());
                    request
                }
                Err(TryLockError::WouldBlock) => {
                    contended = true;
                    break;
                }
                Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
            };
            let Some(request) = request else {
                break;
            };
            #[cfg(target_arch = "wasm32")]
            if request.generation == owner.status().generation
                && !owner.prepare_disk_command(&request.command)
            {
                *pending_request = Some(request);
                break;
            }
            if matches!(&request.command, HostCommand::Pause)
                || matches!(&request.command, HostCommand::SwitchView(view) if *view != owner.status().view)
            {
                *processed_control = Some(request.id);
            }
            *pending_reply = Some(owner.execute(request));
            #[cfg(target_arch = "wasm32")]
            owner.clear_disk_reads();
        }
        match shared.mailboxes.try_lock() {
            Ok(mut mailboxes) => {
                let status = owner.status();
                if previous.generation != status.generation
                    || mailboxes.input_generation != status.generation
                    || mailboxes.input_barrier.is_some()
                    || !status.gameplay_enabled()
                {
                    mailboxes.input.clear();
                } else {
                    while let Some(event) = mailboxes.input.pop() {
                        owner.collect_input(event);
                    }
                }
            }
            Err(TryLockError::WouldBlock) => contended = true,
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        }
        #[cfg(not(target_arch = "wasm32"))]
        owner.advance(now, &elapsed);
        #[cfg(target_arch = "wasm32")]
        if pending_request.is_none() {
            owner.advance(now, &elapsed);
        }
        match shared.mailboxes.try_lock() {
            Ok(mut mailboxes) => {
                match owner.publish(&shared.video) {
                    Ok(published) => notify |= published,
                    Err(_) => return Self::fail(shared),
                }
                let status = owner.status();
                if mailboxes.status.generation != status.generation {
                    mailboxes.mapping.release();
                    mailboxes.input.clear();
                    mailboxes.input_generation = status.generation;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        mailboxes.gamepads_started_at = std::time::SystemTime::now();
                    }
                }
                if !status.switch_pending && mailboxes.input_barrier == *processed_control {
                    mailboxes.input_barrier = None;
                }
                // Publication can be retried in a later tick after contention.
                // Wake the GUI when any queued replies become visible.
                notify |= mailboxes
                    .replies
                    .back()
                    .is_some_and(|reply| reply.status.revision > mailboxes.status.revision);
                notify |=
                    mailboxes.status.drive_reset_sequence != status.drive_reset_sequence
                        || mailboxes.status.drives.iter().zip(status.drives).any(
                            |(before, after)| before.activity_sequence != after.activity_sequence,
                        );
                mailboxes.status = status;
                for (drive, slot) in mailboxes.disk_write_errors.iter_mut().enumerate() {
                    let error = owner.disk_write_error(drive);
                    if slot.as_deref() != error {
                        *slot = error.map(Arc::from);
                    }
                }
            }
            Err(TryLockError::WouldBlock) => contended = true,
            Err(TryLockError::Poisoned(_)) => return Self::fail(shared),
        }
        let status = owner.status();
        notify |= previous.running != status.running
            || previous.view_epoch != status.view_epoch
            || previous.switch_pending != status.switch_pending;
        notify |= previous
            .drives
            .iter()
            .zip(status.drives)
            .any(|(before, after)| before.write_failed != after.write_failed);
        if owner.status().shutdown && pending_reply.is_none() {
            return (notify, WorkerWait::Stop);
        }
        #[cfg(target_arch = "wasm32")]
        if pending_request.is_some() && !contended {
            return (notify, WorkerWait::Event);
        }
        let wait = if contended {
            WorkerWait::Delay(HOST_RETRY_DELAY)
        } else if pending_reply.is_some() {
            WorkerWait::Event
        } else if let Some(delay) = owner.next_delay(now + elapsed()) {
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

#[cfg(not(target_arch = "wasm32"))]
fn run_native(
    owner: MachineOwner,
    shared: Arc<SharedHost>,
    context: egui::Context,
) -> rtc::RtcBattery {
    let clock = std::time::Instant::now();
    let mut worker = WorkerLoop {
        owner,
        shared,
        pending_reply: None,
        processed_control: None,
    };
    // The battery belongs to the last healthy owner boundary. Never inspect or
    // publish the partially advanced machine after a fatal failure.
    let battery = worker.owner.status().battery;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop {
        let started = std::time::Instant::now();
        let (notify, wait) = worker.tick(clock.elapsed().as_secs_f64(), || {
            started.elapsed().as_secs_f64()
        });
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
            WorkerWait::Stop => return worker.owner.status().battery,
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
            worker.shared.failure.record(message);
            battery
        }
    };
    worker.shared.stopped.store(true, Ordering::Release);
    context.request_repaint();
    battery
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(all(target_arch = "wasm32", feature = "game-fps-benchmark"))]
pub(crate) use browser::host_now;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{host_release_pending, host_window_active, take_pointer_capture_loss};
#[cfg(target_arch = "wasm32")]
use browser::{set_host_input_enabled, start_web};

mod input;

#[cfg(not(target_arch = "wasm32"))]
mod gamepads;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use gamepads::collect_native_gamepad;
