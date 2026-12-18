//! Start the platform worker and hand over its typed queue endpoints.

use crate::shared::queues::QueueHandle;
#[cfg(not(target_arch = "wasm32"))]
use crate::shared::queues::{same_queue, NATIVE_GAMEPADS};
use crate::shared::queues::{SharedHost, WorkerPorts};
#[cfg(target_arch = "wasm32")]
use browser::Worker;
#[cfg(not(target_arch = "wasm32"))]
use native_worker::Worker;
use std::sync::atomic::Ordering;

pub use crate::host::disk_dispatch::{MediaEvent, MediaHost, MediaResponder};
pub use crate::host::FrameReady;
pub use crate::shared::queues::{
    queues, CommandSender, EventReceiver, Frontend, HostBusy, HostInputSender, HostRuntimeError,
    PictureReceiver, Wake, WorkerEnds, HOST_RETRY_DELAY,
};
#[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
pub use crate::shared::queues::{AdfObservation, AdfTrace, ExecutionGate, RecordingDelivery};
pub use crate::shared::startup::Startup;
#[cfg(all(test, not(target_arch = "wasm32")))]
use crate::worker::MachineOwner;
pub use config::fatal_emulation_error;

/// Run document work from a native background task or a command-line tool.
#[cfg(not(target_arch = "wasm32"))]
pub fn edit_save_document(
    request: crate::save_metadata::SaveDocumentRequest,
) -> Result<crate::save_metadata::SaveDocumentReply, String> {
    crate::worker::save_codec::edit_save_document(request)
}

#[derive(Debug)]
pub struct Lifecycle {
    shared: QueueHandle,
    worker: Worker,
}

pub fn start(ends: WorkerEnds, startup: Startup) -> Result<Lifecycle, HostRuntimeError> {
    start_with_media(ends, startup, crate::host::disk_dispatch::NoMediaHost)
}

/// Start the worker and deliver storage requests and recordings to its host.
pub fn start_with_media(
    ends: WorkerEnds,
    startup: Startup,
    media: impl MediaHost,
) -> Result<Lifecycle, HostRuntimeError> {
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
    let worker = Worker::start(startup, ports, wake, media)?;
    Ok(Lifecycle { shared, worker })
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
                .is_some_and(|sender| same_queue(&sender.shared, &self.shared))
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
mod native_worker {
    use super::{
        HostInputSender, HostRuntimeError, MediaHost, Ordering, SharedHost, Startup, Wake,
        WorkerPorts, NATIVE_GAMEPADS,
    };
    use crate::host::disk_dispatch::dispatch_media;
    use crate::host::floppy_log;
    use crate::worker::{WorkerLoop, WorkerWait};
    #[cfg(panic = "abort")]
    compile_error!("The native machine owner requires panic=unwind for fatal invariant reporting");

    static NATIVE_GAMEPAD_LISTENER: std::sync::Once = std::sync::Once::new();
    const MAX_NATIVE_SLEEP: std::time::Duration = std::time::Duration::from_millis(1);

    impl HostInputSender {
        pub fn start_native_gamepads(&self) -> bool {
            let Ok(mut target) = NATIVE_GAMEPADS.try_lock() else {
                return false;
            };
            *target = Some(self.clone());
            NATIVE_GAMEPAD_LISTENER.call_once(|| {
                std::thread::spawn(crate::host::native_gamepads::listen_gamepads);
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
            mut media: impl MediaHost,
        ) -> Result<Self, HostRuntimeError> {
            let shared = ports.commands.0.clone();
            let directory = startup.floppy_log_directory.take();
            Ok(Self {
                thread: Some(std::thread::spawn(move || {
                    let _ = shared.thread.set(std::thread::current());
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut worker = WorkerLoop::initialize(startup)?;
                        let log_task = directory.map(|directory| {
                            let log = floppy_log::Writer::new(
                                directory,
                                ports.events.clone(),
                                context.clone(),
                            );
                            worker.attach_floppy_log(log.queue);
                            log.task
                        });
                        run_native(worker, ports, &context, log_task, &mut media);
                        Ok::<_, String>(())
                    }));
                    media.stopped();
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
        mut worker: WorkerLoop,
        ports: WorkerPorts,
        context: &Wake,
        mut log_task: Option<floppy_log::LogTask>,
        media: &mut impl MediaHost,
    ) {
        let shared = &ports.events.0;
        let clock = std::time::Instant::now();
        loop {
            let started = std::time::Instant::now();
            let (notify, wait) = worker.tick(&ports, clock.elapsed().as_secs_f64(), || {
                started.elapsed().as_secs_f64()
            });
            dispatch_media(shared, media);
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
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) mod browser;
#[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))]
pub use browser::host_now;
#[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
pub(crate) use browser::observe_disk_recording_gates;
#[cfg(target_arch = "wasm32")]
pub use browser::{
    host_release_pending, host_window_active, package_disk_storage, package_overlapping,
    package_save, package_task, poll_package_task, register_package, register_packaged_disk,
    take_pointer_capture_loss, toggle_game_fullscreen,
};

#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
#[path = "../../tests/support/native_runtime_fixture.rs"]
mod native_runtime_fixture;

#[cfg(all(test, feature = "fps-benchmark", not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_host_runtime_peak_notification.rs"]
mod test_host_runtime_peak_notification;
