//! Browser worker bootstrap and DOM input callbacks.

use super::worker::{WorkerLoop, WorkerWait};
use super::{
    HostInputEvent, HostInputSender, HostRuntimeError, HostStatus, MachineOwner, Ordering,
    SharedHost,
};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
pub(super) struct Worker(web_sys::Worker);

impl Worker {
    pub(super) fn start(
        owner: MachineOwner,
        shared: Arc<SharedHost>,
        context: egui::Context,
    ) -> Result<Self, HostRuntimeError> {
        start_web(owner, shared, context).map(Self)
    }

    pub(super) fn wake(&self, shared: &SharedHost) {
        if self.0.post_message(&wasm_bindgen::JsValue::NULL).is_err() {
            shared.failure.mark_failed();
        }
    }

    pub(super) fn is_finished(&self, shared: &SharedHost) -> bool {
        shared.stopped.load(Ordering::Acquire)
    }

    pub(super) fn finish_shutdown(
        &mut self,
        shared: &SharedHost,
        status: &mut HostStatus,
    ) -> Result<Option<rtc::RtcBattery>, HostRuntimeError> {
        Ok(self.is_finished(shared).then_some(status.battery))
    }

    pub(super) fn join(&mut self) {}
}

const WEB_WAIT_FOR_EVENT: f64 = -1.0;
const WEB_STOPPED: f64 = -2.0;

struct WebOwner {
    worker: WorkerLoop,
    shared: Arc<SharedHost>,
}

static WEB_OWNER: Mutex<Option<WebOwner>> = Mutex::new(None);

#[cfg(feature = "browser-test-observation")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn host_worker_observe(quick_restore: bool) -> Result<String, wasm_bindgen::JsValue> {
    let slot = WEB_OWNER
        .try_lock()
        .map_err(|_| wasm_bindgen::JsValue::from_str("Machine owner is busy"))?;
    let owner = slot
        .as_ref()
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("Machine owner is missing"))?;
    owner
        .worker
        .observe_browser_owner(quick_restore)
        .map_err(|error| wasm_bindgen::JsValue::from_str(&error))
}

#[cfg(feature = "browser-test-observation")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn host_worker_test_panic() {
    config::fatal_emulation_error(format_args!("Browser worker verification panic"));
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
    ) -> Result<web_sys::Worker, wasm_bindgen::JsValue>;
    pub(crate) fn take_pointer_capture_loss() -> bool;
    pub(crate) fn host_window_active() -> bool;
    pub(crate) fn host_release_pending() -> bool;
    pub(super) fn set_host_input_enabled(
        mouse: bool,
        gamepads: bool,
        interval_ms: f64,
        generation: u64,
    );
    pub(crate) fn host_now() -> f64;
    fn notify_gui();
    fn report_machine_failure(message: &str);
}

/// Installed once by the browser worker before it enters any machine work.
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn host_worker_start() {
    std::panic::set_hook(Box::new(|info| {
        report_machine_failure(&info.to_string());
    }));
}

fn start_web(
    owner: MachineOwner,
    shared: Arc<SharedHost>,
    context: egui::Context,
) -> Result<web_sys::Worker, HostRuntimeError> {
    use wasm_bindgen::closure::Closure;
    const BIT_MOUSE_LEFT: u32 = 1;
    const BIT_MOUSE_RIGHT: u32 = 1 << 1;

    let mut slot = WEB_OWNER
        .try_lock()
        .map_err(|_| HostRuntimeError::StartupFailed)?;
    if slot.is_some() {
        return Err(HostRuntimeError::StartupFailed);
    }
    let notify_context = context.clone();
    let notify = Closure::<dyn FnMut()>::new(move || notify_context.request_repaint());
    let finished_shared = shared.clone();
    let sender = HostInputSender {
        shared: shared.clone(),
        repaint: context.clone(),
    };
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
            if !success {
                finished_shared.failure.record(message);
            }
            finished_shared.stopped.store(true, Ordering::Release);
            context.request_repaint();
        });
    *slot = Some(WebOwner {
        worker: WorkerLoop::new(owner),
        shared,
    });
    drop(slot);
    // JavaScript owns the callbacks until it receives the worker's final message.
    match start_machine_worker(
        wasm_bindgen::module(),
        wasm_bindgen::memory(),
        notify.into_js_value(),
        finished.into_js_value(),
        input.into_js_value(),
    ) {
        Ok(worker) => Ok(worker),
        Err(_) => {
            if let Ok(mut slot) = WEB_OWNER.try_lock() {
                *slot = None;
            }
            Err(HostRuntimeError::StartupFailed)
        }
    }
}

/// Called only by the worker. Negative delays mean event wait or final teardown.
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn host_worker_tick() -> Result<f64, wasm_bindgen::JsValue> {
    let mut slot = WEB_OWNER
        .try_lock()
        .map_err(|_| wasm_bindgen::JsValue::from_str("Machine owner is busy"))?;
    let WebOwner { worker, shared } = slot
        .as_mut()
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("Machine owner is missing"))?;
    let started = host_now();
    let (notify, wait) = worker.tick(shared, started, || host_now() - started);
    if notify {
        notify_gui();
    }
    match wait {
        WorkerWait::Event => Ok(WEB_WAIT_FOR_EVENT),
        WorkerWait::Delay(delay) => Ok(delay.as_secs_f64() * 1000.0),
        WorkerWait::Stop => {
            *slot = None;
            Ok(WEB_STOPPED)
        }
    }
}
