//! Bootstrap the browser worker and hand it the shared queues.

use super::{CommandSender, MediaHost};
use super::{HostRuntimeError, Ordering, SharedHost, Startup, Wake, WorkerPorts};
pub use crate::clock::host_now;
use crate::host::browser::callbacks;
pub use crate::host::browser::{
    host_release_pending, host_window_active, package_disk_storage, package_overlapping,
    package_save, package_task, poll_package_task, register_package, register_packaged_disk,
    take_pointer_capture_loss, toggle_game_fullscreen,
};
use crate::worker::{WorkerLoop, WorkerWait};
use std::cell::Cell;
use std::sync::OnceLock;

#[cfg(feature = "browser-test-observation")]
#[path = "../../tests/support/browser_worker_exports.rs"]
mod browser_worker_exports;
#[cfg(feature = "browser-test-observation")]
pub(crate) use browser_worker_exports::observe_disk_recording_gates;
#[cfg(feature = "browser-test-observation")]
pub(crate) use browser_worker_exports::record_overlap_test_reply;

#[cfg(feature = "browser-test-observation")]
pub(crate) use browser_worker_exports::{observe_adf_replacement, observe_adf_reply};

#[derive(Debug)]
pub(super) struct Worker;

impl Worker {
    pub(super) fn start(
        startup: Startup,
        ports: WorkerPorts,
        context: Wake,
        media: impl MediaHost,
    ) -> Result<Self, HostRuntimeError> {
        start_web(startup, ports, context, media).map(|_| Self)
    }

    pub(super) fn is_finished(&self, shared: &SharedHost) -> bool {
        shared.stopped.load(Ordering::Acquire)
    }

    pub(super) fn join(&mut self) {}
}

const WEB_WAIT_FOR_EVENT: f64 = -1.0;
const WEB_STOPPED: f64 = -2.0;

struct WebOwner {
    worker: WorkerLoop,
    ports: WorkerPorts,
}

struct StartupSlot {
    sender: async_channel::Sender<(Startup, WorkerPorts)>,
    receiver: async_channel::Receiver<(Startup, WorkerPorts)>,
}

// The page initializes the handoff before launching the worker. The worker
// only reads the initialized channel and takes its startup values once.
static WEB_STARTUP: OnceLock<StartupSlot> = OnceLock::new();

enum OwnerSlot {
    Missing,
    Busy,
    Ready(Box<WebOwner>),
}

thread_local! {
    static WEB_OWNER: Cell<OwnerSlot> = const { Cell::new(OwnerSlot::Missing) };
}

fn with_web_owner<T>(work: impl FnOnce(&mut WebOwner) -> T) -> Result<T, &'static str> {
    match WEB_OWNER.replace(OwnerSlot::Busy) {
        OwnerSlot::Ready(mut owner) => {
            let result = work(&mut owner);
            WEB_OWNER.set(OwnerSlot::Ready(owner));
            Ok(result)
        }
        OwnerSlot::Busy => Err("Machine owner is busy"),
        OwnerSlot::Missing => {
            WEB_OWNER.set(OwnerSlot::Missing);
            Err("Machine owner is missing")
        }
    }
}

#[wasm_bindgen::prelude::wasm_bindgen(module = "/host_bridge.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    fn start_machine_worker(
        module: wasm_bindgen::JsValue,
        memory: wasm_bindgen::JsValue,
        notify: wasm_bindgen::JsValue,
        finished: wasm_bindgen::JsValue,
        input: wasm_bindgen::JsValue,
        overlap: wasm_bindgen::JsValue,
    ) -> Result<web_sys::Worker, wasm_bindgen::JsValue>;
    fn notify_gui();
    fn report_machine_failure(message: &str);
}

/// Installed once by the browser worker before it enters any machine work.
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn host_worker_start() -> Result<(), wasm_bindgen::JsValue> {
    std::panic::set_hook(Box::new(|info| {
        report_machine_failure(&info.to_string());
    }));
    let (startup, ports) = WEB_STARTUP
        .get()
        .and_then(|slot| slot.receiver.try_recv().ok())
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("Worker startup was already consumed"))?;
    let worker =
        WorkerLoop::initialize(startup).map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
    WEB_OWNER.set(OwnerSlot::Ready(Box::new(WebOwner { worker, ports })));
    Ok(())
}

fn start_web(
    startup: Startup,
    ports: WorkerPorts,
    context: Wake,
    media: impl MediaHost,
) -> Result<web_sys::Worker, HostRuntimeError> {
    let slot = WEB_STARTUP.get_or_init(|| {
        let (sender, receiver) = async_channel::bounded(1);
        StartupSlot { sender, receiver }
    });
    let commands = CommandSender {
        shared: ports.commands.0.clone(),
    };
    #[cfg(feature = "browser-test-observation")]
    browser_worker_exports::register_page_commands(&commands);
    let page = callbacks(&ports, context, commands, media);
    slot.sender
        .try_send((startup, ports))
        .map_err(|_| HostRuntimeError::StartupFailed)?;
    // JavaScript owns the callbacks until it receives the worker's final message.
    match start_machine_worker(
        wasm_bindgen::module(),
        wasm_bindgen::memory(),
        page.notify,
        page.finished,
        page.input,
        page.overlap,
    ) {
        Ok(worker) => Ok(worker),
        Err(_) => {
            let _ = slot.receiver.try_recv();
            Err(HostRuntimeError::StartupFailed)
        }
    }
}

/// Called only by the worker. Negative delays mean event wait or final teardown.
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn host_worker_tick() -> Result<f64, wasm_bindgen::JsValue> {
    let wait = with_web_owner(|WebOwner { worker, ports }| {
        let started = host_now();
        let (notify, wait) = worker.tick(ports, started, || host_now() - started);
        if notify {
            notify_gui();
        }
        wait
    })
    .map_err(wasm_bindgen::JsValue::from_str)?;
    match wait {
        WorkerWait::Event => Ok(WEB_WAIT_FOR_EVENT),
        WorkerWait::Delay(delay) => Ok(delay.as_secs_f64() * 1000.0),
        WorkerWait::Stop => {
            WEB_OWNER.set(OwnerSlot::Missing);
            Ok(WEB_STOPPED)
        }
    }
}
