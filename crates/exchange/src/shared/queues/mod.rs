//! Bounded transport shared by the host and the emulation worker.

use super::host_failure::HostFailure;
use crate::host_commands::{
    FrontendEvent, HostCommand, HostEvent, HostRequest, HostStatus, HOST_QUEUE_CAPACITY,
};
use crate::host_input::{HostInputEvent, InputQueue};
use crate::host_video::VideoExchange;
use crate::input_mapping::{GamepadRecorder, GamepadSample};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub type QueueHandle = Arc<SharedHost>;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(module = "/host_bridge.js")]
extern "C" {
    fn wake_machine_worker();
}

#[cfg(not(target_arch = "wasm32"))]
pub static NATIVE_GAMEPADS: Mutex<Option<HostInputSender>> = Mutex::new(None);

#[cfg(not(target_arch = "wasm32"))]
pub fn same_queue(left: &QueueHandle, right: &QueueHandle) -> bool {
    Arc::ptr_eq(left, right)
}

pub const HOST_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(1);

#[derive(Debug)]
pub enum CommandWork {
    Request(HostRequest),
    #[cfg(target_arch = "wasm32")]
    GameOverlap(bool),
    AwaitingReply,
    DeferredReply(crate::host_commands::HostReply),
    DiskWriteFinished(crate::shared::storage::DiskWriteFinished),
    AdfsPrepared(crate::shared::storage::AdfResult),
}

#[derive(Debug)]
pub struct Mailboxes {
    pub(crate) commands: VecDeque<CommandWork>,
    pub(crate) queued_commands: usize,
    pub(crate) pending_completions: bool,
    pub(crate) adf_errors: std::collections::BTreeMap<u64, Vec<String>>,
    pub(crate) adf_pending: Option<(u64, u64)>,
    pub(crate) events: VecDeque<HostEvent>,
    pub(crate) gameplay_enabled: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) input_view: crate::host_commands::ViewMode,
    #[cfg(target_arch = "wasm32")]
    pub(crate) input_poll_seconds: f64,
    pub(crate) outstanding_replies: usize,
    pub(crate) periodic_pending: bool,
    pub(crate) input: InputQueue,
    pub(crate) keyboard_enabled: bool,
    pub(crate) mouse_enabled: bool,
    pub(crate) frontend_enabled: bool,
    pub(crate) gamepad_enabled: bool,
    pub(crate) mapping: crate::input_mapping::InputMapping,
    pub(crate) gamepad_samples: Vec<GamepadSample>,
    pub(crate) gamepad_recorder: Option<GamepadRecorder>,
    pub(crate) input_generation: u64,
    pub(crate) input_barrier: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) gamepads_started_at: std::time::SystemTime,
}

mod mailboxes;
pub use mailboxes::take_matching;

#[derive(Debug)]
pub struct SharedHost {
    pub(crate) mailboxes: Mutex<Mailboxes>,
    pub(crate) video: VideoExchange,
    pub(crate) waiting_for_buffer: AtomicBool,
    pub(crate) disk_events_ready: AtomicBool,
    pub(crate) adf_events_ready: AtomicBool,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub(crate) recording_delivery: std::sync::OnceLock<RecordingDelivery>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
    pub(crate) adf_trace: std::sync::OnceLock<AdfTrace>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) thread: std::sync::OnceLock<std::thread::Thread>,
    pub(crate) stop: AtomicBool,
    pub(crate) stopped: AtomicBool,
    // Failure publication never acquires the owner's locks.
    pub(crate) failure: HostFailure,
}

impl SharedHost {
    pub(crate) fn wait_for_buffer_release(&self) {
        // Pair with the receiver's exchange below. If it already released its
        // buffer, the following slot check sees the completed reference drop.
        self.waiting_for_buffer.swap(true, Ordering::AcqRel);
    }

    pub(crate) fn buffer_released(&self) {
        if self.waiting_for_buffer.swap(false, Ordering::AcqRel) {
            self.wake_worker();
        }
    }

    fn new() -> Self {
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
                input_view: Default::default(),
                #[cfg(target_arch = "wasm32")]
                input_poll_seconds: 0.0,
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
                input_generation: 0,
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
#[path = "../../../tests/support/test_support/adf_trace.rs"]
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
    held: Vec<crate::shared::storage::ClosedTrack>,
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

    pub(crate) fn take_released(&self) -> Vec<crate::shared::storage::ClosedTrack> {
        let Ok(mut state) = self.0.lock() else {
            return Vec::new();
        };
        if state.released {
            std::mem::take(&mut state.held)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn hold(
        &self,
        tracks: Vec<crate::shared::storage::ClosedTrack>,
    ) -> Vec<crate::shared::storage::ClosedTrack> {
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
    pub(crate) shared: Arc<SharedHost>,
    pub(crate) repaint: Wake,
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
    pub(crate) keyboard: Option<Arc<dyn Fn(&str, Option<&str>, u64, bool) -> bool + Send + Sync>>,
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

    pub(crate) fn request_repaint(&self) {
        (self.repaint)(std::time::Duration::ZERO);
    }

    pub(crate) fn request_repaint_after(&self, delay: std::time::Duration) {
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

#[derive(Debug)]
pub struct Frontend {
    pub commands: CommandSender,
    pub input: HostInputSender,
    pub events: EventReceiver,
    pub pictures: PictureReceiver,
}
#[derive(Debug)]
pub struct WorkerEnds {
    pub(crate) ports: WorkerPorts,
    pub(crate) wake: Wake,
}

#[derive(Debug)]
pub struct WorkerPorts {
    pub(crate) commands: CommandReceiver,
    pub(crate) input: InputReceiver,
    pub(crate) events: EventSender,
    pub(crate) pictures: PictureSender,
}

#[derive(Debug)]
pub struct CommandReceiver(pub(crate) Arc<SharedHost>);
#[derive(Debug)]
pub struct InputReceiver(pub(crate) Arc<SharedHost>);
#[derive(Debug)]
#[cfg_attr(not(target_arch = "wasm32"), derive(Clone))]
pub struct EventSender(pub(crate) Arc<SharedHost>);

#[derive(Debug)]
pub struct PictureSender(pub(crate) Arc<SharedHost>);
#[derive(Debug)]
pub struct CommandSender {
    pub(crate) shared: Arc<SharedHost>,
}
#[derive(Debug)]
pub struct EventReceiver {
    pub(crate) shared: Arc<SharedHost>,
    pub(crate) wake: Wake,
}
#[derive(Debug)]
pub struct PictureReceiver {
    pub(crate) shared: Arc<SharedHost>,
    pub(crate) wake: Wake,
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

impl SharedHost {
    pub(crate) fn wake_worker(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
        #[cfg(target_arch = "wasm32")]
        wake_machine_worker();
    }
}
