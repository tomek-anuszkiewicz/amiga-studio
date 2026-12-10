//! Move storage work from the queues to the host filesystem or browser page.

#[cfg(target_arch = "wasm32")]
use super::browser;
use crate::host_commands::HostEvent;
use crate::shared::queues::{take_matching, QueueHandle};
use std::sync::atomic::Ordering;

pub fn dispatch_adf_reads(shared: &QueueHandle) {
    if !shared.adf_events_ready.load(Ordering::Acquire) {
        return;
    }
    let jobs = {
        #[cfg(not(target_arch = "wasm32"))]
        let Ok(mut boxes) = shared.mailboxes.lock() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        let mut boxes = match shared.mailboxes.try_lock() {
            Ok(boxes) => boxes,
            Err(std::sync::TryLockError::WouldBlock) => {
                browser::retry_disk_dispatch();
                return;
            }
            Err(std::sync::TryLockError::Poisoned(_)) => return,
        };
        shared.adf_events_ready.store(false, Ordering::Release);
        let jobs = take_matching(&mut boxes.events, |event| {
            matches!(event, HostEvent::ReadAdfs(_))
        });
        jobs.into_iter()
            .filter_map(|event| match event {
                // A reset may obsolete the request before the host receives it.
                HostEvent::ReadAdfs(job) if job.generation == boxes.input_generation => Some(job),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for job in jobs {
        let shared = shared.clone();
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
                        boxes.finish_adf_read(job.request, job.generation, prepared, Vec::new());
                        break;
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => return,
                    Err(std::sync::TryLockError::WouldBlock) => {}
                }
                let _ = wasm_bindgen_futures::JsFuture::from(browser::host_task_delay()).await;
            }
            crate::host::host_media::release_inactive_reservations();
            shared.wake_worker();
        });
    }
}

pub fn dispatch_tracks(
    shared: &QueueHandle,
    storage: &mut crate::host::host_media::DiskWriteService,
) {
    if !shared.disk_events_ready.load(Ordering::Acquire) {
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-test-observation"))]
        if let Some(delivery) = shared.recording_delivery.get() {
            for track in delivery.take_released() {
                let shared = shared.clone();
                storage.submit(track, move |outcome| return_disk_write(shared, outcome));
            }
        }
        return;
    }
    let tracks: Vec<_> = {
        #[cfg(not(target_arch = "wasm32"))]
        let Ok(mut boxes) = shared.mailboxes.lock() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        let mut boxes = match shared.mailboxes.try_lock() {
            Ok(boxes) => boxes,
            Err(std::sync::TryLockError::WouldBlock) => {
                browser::retry_disk_dispatch();
                return;
            }
            Err(std::sync::TryLockError::Poisoned(_)) => return,
        };
        shared.disk_events_ready.store(false, Ordering::Release);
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
    let tracks = match shared.recording_delivery.get() {
        Some(gate) => gate.hold(tracks),
        None => tracks,
    };
    for track in tracks {
        let shared = shared.clone();
        storage.submit(track, move |outcome| return_disk_write(shared, outcome));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn return_disk_write(shared: QueueHandle, outcome: crate::shared::storage::DiskWriteFinished) {
    if let Ok(mut boxes) = shared.mailboxes.lock() {
        boxes.push_disk_write(outcome);
    }
    shared.wake_worker();
}

#[cfg(target_arch = "wasm32")]
fn return_disk_write(shared: QueueHandle, outcome: crate::shared::storage::DiskWriteFinished) {
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            match shared.mailboxes.try_lock() {
                Ok(mut boxes) => {
                    boxes.push_disk_write(outcome);
                    break;
                }
                Err(std::sync::TryLockError::Poisoned(_)) => return,
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            let _ = wasm_bindgen_futures::JsFuture::from(browser::host_task_delay()).await;
        }
        shared.wake_worker();
    });
}
