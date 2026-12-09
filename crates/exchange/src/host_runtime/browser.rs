//! Browser worker bootstrap and DOM input callbacks.

use super::worker::{WorkerLoop, WorkerWait};
use super::{
    CommandSender, HostInputEvent, HostRuntimeError, Ordering, SharedHost, Startup, Wake,
    WorkerPorts,
};
use std::cell::Cell;
use std::sync::OnceLock;

#[cfg(feature = "browser-test-observation")]
#[path = "../../tests/support/browser_worker_exports.rs"]
mod browser_worker_exports;
#[cfg(feature = "browser-test-observation")]
pub(crate) use browser_worker_exports::observe_disk_recording_gates;
#[cfg(feature = "browser-test-observation")]
pub(super) use browser_worker_exports::record_overlap_test_reply;

#[cfg(feature = "browser-test-observation")]
pub(super) use browser_worker_exports::{
    observe_adf_ingress, observe_adf_replacement, observe_adf_reply,
};

#[derive(Debug)]
pub(super) struct Worker;

impl Worker {
    pub(super) fn start(
        startup: Startup,
        ports: WorkerPorts,
        context: Wake,
    ) -> Result<Self, HostRuntimeError> {
        start_web(startup, ports, context).map(|_| Self)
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
    pub fn take_pointer_capture_loss() -> bool;
    pub fn host_window_active() -> bool;
    pub fn host_release_pending() -> bool;
    pub(super) fn set_host_input_enabled(
        mouse: bool,
        gamepads: bool,
        interval_ms: f64,
        generation: u64,
    );
    pub fn host_now() -> f64;
    pub(super) fn wake_machine_worker();
    pub(super) fn retry_disk_dispatch();
    pub(super) fn host_task_delay() -> js_sys::Promise;
    pub fn register_package(id: &str);
    pub fn register_packaged_disk(id: &str, name: &str, bytes: &[u8]);
    pub fn package_task(action: &str, slot: &str, argument: &str) -> u32;
    pub fn poll_package_task(id: u32) -> Option<String>;
    pub fn package_overlapping() -> bool;
    pub fn toggle_game_fullscreen();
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
    let owner = startup
        .build()
        .map_err(|error| wasm_bindgen::JsValue::from_str(&error))?;
    WEB_OWNER.set(OwnerSlot::Ready(Box::new(WebOwner {
        worker: WorkerLoop::new(owner),
        ports,
    })));
    Ok(())
}

fn start_web(
    startup: Startup,
    ports: WorkerPorts,
    context: Wake,
) -> Result<web_sys::Worker, HostRuntimeError> {
    use wasm_bindgen::closure::Closure;
    const BIT_MOUSE_LEFT: u32 = 1;
    const BIT_MOUSE_RIGHT: u32 = 1 << 1;

    let slot = WEB_STARTUP.get_or_init(|| {
        let (sender, receiver) = async_channel::bounded(1);
        StartupSlot { sender, receiver }
    });
    let (sender, lifecycle) = ports.browser_handles(context);
    let commands = CommandSender {
        shared: ports.commands.0.clone(),
    };
    #[cfg(feature = "browser-test-observation")]
    browser_worker_exports::register_page_commands(&commands);
    let overlap =
        Closure::<dyn FnMut(bool) -> bool>::new(move |active| commands.try_game_overlap(active));
    let notifier = lifecycle.clone();
    let mut storage = crate::host_media::DiskWriteService::default();
    let notify = Closure::<dyn FnMut()>::new(move || {
        notifier.notify(&mut storage);
    });
    let input = Closure::<dyn FnMut(String, String, i32, i32, u32, u64) -> bool>::new(
        move |kind: String, code: String, dx, dy, bits, generation| {
            if kind == "pads" {
                return sender.browser_gamepads(&code, generation);
            }
            if kind == "key" {
                return sender.browser_key(&code, generation, bits != 0);
            }
            if kind == "focus" {
                sender.browser_focus(generation, bits != 0);
                return true;
            }
            let event = match kind.as_str() {
                "motion" => HostInputEvent::MouseMotion { port: 0, dx, dy },
                "mouse" => HostInputEvent::MouseButtons {
                    port: 0,
                    left: bits & BIT_MOUSE_LEFT != 0,
                    right: bits & BIT_MOUSE_RIGHT != 0,
                    middle: false,
                },
                "release" => HostInputEvent::ReleaseAll,
                "mouse-release" => HostInputEvent::ReleaseMouse { port: 0 },
                _ => return true,
            };
            sender.try_host_event(event, generation)
        },
    );
    let finished =
        Closure::<dyn FnMut(bool, String)>::new(move |success: bool, message: String| {
            lifecycle.finish(success, message);
        });
    slot.sender
        .try_send((startup, ports))
        .map_err(|_| HostRuntimeError::StartupFailed)?;
    // JavaScript owns the callbacks until it receives the worker's final message.
    match start_machine_worker(
        wasm_bindgen::module(),
        wasm_bindgen::memory(),
        notify.into_js_value(),
        finished.into_js_value(),
        input.into_js_value(),
        overlap.into_js_value(),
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
