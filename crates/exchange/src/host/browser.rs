//! Browser page input, storage and lifecycle callbacks.

use super::disk_dispatch::{dispatch_adf_reads, dispatch_tracks};
use crate::host_input::HostInputEvent;
use crate::shared::queues::{CommandSender, HostInputSender, QueueHandle, Wake, WorkerPorts};
use std::sync::atomic::Ordering;
use wasm_bindgen::{closure::Closure, JsValue};

#[wasm_bindgen::prelude::wasm_bindgen(module = "/host_bridge.js")]
extern "C" {
    pub fn take_pointer_capture_loss() -> bool;
    pub fn host_window_active() -> bool;
    pub fn host_release_pending() -> bool;
    pub(crate) fn set_host_input_enabled(
        mouse: bool,
        gamepads: bool,
        interval_ms: f64,
        generation: u64,
    );
    pub(crate) fn retry_disk_dispatch();
    pub(crate) fn host_task_delay() -> js_sys::Promise;
    pub fn register_package(id: &str);
    pub fn register_packaged_disk(id: &str, name: &str, bytes: &[u8]);
    pub fn package_task(action: &str, slot: &str, argument: &str) -> u32;
    pub fn poll_package_task(id: u32) -> Option<String>;
    pub fn package_overlapping() -> bool;
    pub fn toggle_game_fullscreen();
}

fn browser_handles(ports: &WorkerPorts, wake: Wake) -> (HostInputSender, BrowserLifecycle) {
    (
        HostInputSender {
            shared: ports.input.0.clone(),
            repaint: wake.clone(),
        },
        BrowserLifecycle {
            shared: ports.events.0.clone(),
            wake,
        },
    )
}

/// Page callbacks dispatch disk events and publish the worker's final outcome.
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct BrowserLifecycle {
    shared: QueueHandle,
    wake: Wake,
}

#[cfg(target_arch = "wasm32")]
impl BrowserLifecycle {
    fn notify(&self, storage: &mut crate::host::host_media::DiskWriteService) {
        crate::host::host_media::release_inactive_reservations();
        dispatch_adf_reads(&self.shared);
        dispatch_tracks(&self.shared, storage);
        self.wake.request_repaint();
    }

    fn finish(&self, success: bool, message: String) {
        crate::host::host_media::release_inactive_reservations();
        if !success {
            self.shared.failure.record(message);
        }
        self.shared.stopped.store(true, Ordering::Release);
        self.wake.request_repaint();
    }
}

pub struct PageCallbacks {
    pub(crate) notify: JsValue,
    pub(crate) finished: JsValue,
    pub(crate) input: JsValue,
    pub(crate) overlap: JsValue,
}

pub fn callbacks(ports: &WorkerPorts, context: Wake, commands: CommandSender) -> PageCallbacks {
    const BIT_MOUSE_LEFT: u32 = 1;
    const BIT_MOUSE_RIGHT: u32 = 1 << 1;
    let (sender, lifecycle) = browser_handles(ports, context);
    let overlap =
        Closure::<dyn FnMut(bool) -> bool>::new(move |active| commands.try_game_overlap(active));
    let notifier = lifecycle.clone();
    let mut storage = crate::host::host_media::DiskWriteService::default();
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
    PageCallbacks {
        notify: notify.into_js_value(),
        finished: finished.into_js_value(),
        input: input.into_js_value(),
        overlap: overlap.into_js_value(),
    }
}
