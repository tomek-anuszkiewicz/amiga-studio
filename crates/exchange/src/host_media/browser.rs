//! Read and update the browser's committed copy of a packaged disk.

use super::{ClosedTrack, DiskFile, OpenedAdf, WriteStartup};
use crate::host_commands::{StorageFailure, StorageOutcome};
use js_sys::{Array, Reflect, Uint8Array};
use save_state::disk_image::DiskImageFormat;
use std::task::Poll;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{prelude::wasm_bindgen, JsCast, JsValue};

#[derive(Debug)]
struct Reservation(std::sync::Arc<()>);

struct PageReservation {
    lease: std::sync::Weak<()>,
    file: u32,
    revision: f64,
}

thread_local! {
    static PAGE_RESERVATIONS: std::cell::RefCell<Vec<PageReservation>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl Reservation {
    fn register_on_page(file: u32, revision: f64) -> Self {
        let live = std::sync::Arc::new(());
        PAGE_RESERVATIONS.with_borrow_mut(|pending| {
            pending.push(PageReservation {
                lease: std::sync::Arc::downgrade(&live),
                file,
                revision,
            })
        });
        Self(live)
    }
}

pub fn release_inactive_reservations() {
    PAGE_RESERVATIONS.with_borrow_mut(|pending| {
        pending.retain(|reservation| {
            if reservation.lease.strong_count() > 0 {
                return true;
            }
            release_adf_write(reservation.file);
            false
        })
    });
}

#[derive(Debug)]
pub struct BoundAdf {
    pub file: DiskFile,
    pub writable: bool,
    reservation: Option<Reservation>,
    write_lease: std::sync::Weak<()>,
    name: String,
}

impl BoundAdf {
    pub fn same_file(&self, other: &Self) -> bool {
        self.file == other.file
    }
    pub fn name(&self) -> String {
        self.name.clone()
    }
    pub fn release_write(&mut self) {
        self.reservation = None;
        self.writable = false;
    }
    pub fn authorization_copy(&self) -> Self {
        Self {
            file: self.file.clone(),
            writable: false,
            reservation: None,
            write_lease: std::sync::Weak::new(),
            name: self.name.clone(),
        }
    }
}

#[wasm_bindgen(module = "/host_bridge.js")]
extern "C" {
    fn read_host_adf(file: u32, writable: bool) -> js_sys::Promise;
    fn release_adf_write(file: u32);
    fn write_host_track(
        file: u32,
        revision: f64,
        apply: &js_sys::Function,
        valid: &js_sys::Function,
    ) -> js_sys::Promise;
}

pub(super) async fn open_on_host(
    file: &DiskFile,
    writable: bool,
    allow_contention: bool,
) -> Result<OpenedAdf, String> {
    let id = file
        .browser_handle()
        .ok_or("The package disk is unavailable")?;
    let value = wasm_bindgen_futures::JsFuture::from(read_host_adf(id, writable))
        .await
        .map_err(|error| {
            error
                .as_string()
                .unwrap_or_else(|| "Could not read the packaged disk".into())
        })?;
    let Poll::Ready(value) = response(value) else {
        return Err("The browser did not return the disk image".into());
    };
    let value = value.map_err(|error| error.cause)?;
    let acquired = value.get(1).as_bool() == Some(true);
    if writable && !acquired && !allow_contention {
        return Err("Another mount has reserved this disk for writing".into());
    }
    let reservation = acquired
        .then(|| Reservation::register_on_page(id, value.get(2).as_f64().unwrap_or_default()));
    Ok(OpenedAdf {
        disk_id: None,
        binding: BoundAdf {
            file: file.clone(),
            writable: acquired,
            write_lease: reservation
                .as_ref()
                .map(|lease| std::sync::Arc::downgrade(&lease.0))
                .unwrap_or_default(),
            reservation,
            name: value
                .get(3)
                .as_string()
                .unwrap_or_else(|| "packaged disk".into()),
        },
        bytes: Uint8Array::new(&value.get(0)).to_vec(),
    })
}

fn response(value: JsValue) -> Poll<Result<Array, StorageFailure>> {
    if value.is_undefined() {
        return Poll::Pending;
    }
    Poll::Ready(value.dyn_into::<Array>().map_err(|error| {
        StorageFailure {
            operation: "Publish disk recording".into(),
            cause: Reflect::get(&error, &"cause".into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_else(|| "Invalid browser storage response".into()),
            outcome: if Reflect::get(&error, &"unknown".into())
                .ok()
                .and_then(|v| v.as_bool())
                == Some(true)
            {
                StorageOutcome::Unknown
            } else {
                StorageOutcome::NotPublished
            },
            space_exhausted: Reflect::get(&error, &"quota".into())
                .ok()
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            drive: None,
            medium: None,
        }
    }))
}

#[derive(Debug, Clone)]
pub struct BindingUpdate {
    writable: bool,
}

#[derive(Debug)]
pub(super) struct WriteBinding {
    file: u32,
    lease: std::sync::Weak<()>,
    update: BindingUpdate,
    revision: f64,
}

impl BoundAdf {
    pub(super) fn write_binding(&self) -> Self {
        Self {
            writable: self.writable,
            write_lease: self.write_lease.clone(),
            ..self.authorization_copy()
        }
    }

    fn into_write_target(self) -> Result<WriteBinding, String> {
        PAGE_RESERVATIONS.with_borrow(|reservations| {
            let reserved = reservations
                .iter()
                .find(|reservation| reservation.lease.ptr_eq(&self.write_lease))
                .ok_or("The disk writer reservation was lost")?;
            Ok(WriteBinding {
                file: reserved.file,
                lease: self.write_lease,
                revision: reserved.revision,
                update: BindingUpdate {
                    writable: self.writable,
                },
            })
        })
    }

    pub(crate) fn apply_update(&mut self, update: BindingUpdate) {
        if !update.writable {
            self.release_write();
        }
    }
}

/// The page holds the mount's binding here between batches. While a write is
/// awaiting browser storage the one active task owns the binding.
#[derive(Debug)]
pub(super) struct PageWriter {
    idle: async_channel::Receiver<PageWriteTarget>,
    park: async_channel::Sender<PageWriteTarget>,
}

#[derive(Debug)]
struct PageWriteTarget {
    jobs: async_channel::Receiver<super::WriteJob>,
    binding: Result<(WriteBinding, DiskImageFormat), String>,
}

impl PageWriter {
    pub(super) fn schedule(slot: &mut Option<Self>, first: Option<WriteStartup>) {
        if let Some(first) = first {
            let (park, idle) = async_channel::bounded(1);
            *slot = Some(Self {
                park: park.clone(),
                idle,
            });
            Self::run(
                PageWriteTarget {
                    jobs: first.jobs,
                    binding: first.binding.and_then(|(binding, format)| {
                        binding.into_write_target().map(|binding| (binding, format))
                    }),
                },
                park,
            );
        } else if let Some(writer) = slot {
            if let Ok(idle) = writer.idle.try_recv() {
                Self::run(idle, writer.park.clone());
            }
        }
    }

    fn run(mut startup: PageWriteTarget, park: async_channel::Sender<PageWriteTarget>) {
        wasm_bindgen_futures::spawn_local(async move {
            // The emulation worker can close this queue at the same time. An
            // async receive installs a shared listener whose mutex may park the page.
            while let Ok(job) = startup.jobs.try_recv() {
                let result = match (job.track.authorize(), startup.binding.as_mut()) {
                    (Err(error), _) => Err(error),
                    (_, Err(error)) => Err(StorageFailure::unpublished(
                        "Write disk recording",
                        error.clone(),
                    )),
                    (Ok(()), Ok((binding, format))) => commit(binding, &job.track, format).await,
                };
                let update = startup
                    .binding
                    .as_ref()
                    .ok()
                    .map(|(binding, _)| binding.update.clone());
                job.finish(update, result);
            }
            // The page submits jobs and returns the idle writer. A new job is
            // either in the batch above or uses this writer after its return.
            // Replacement drops the old slot, so its finished binding can be released.
            let _ = park.try_send(startup);
        });
    }
}

async fn commit(
    binding: &mut WriteBinding,
    track: &ClosedTrack,
    format: &DiskImageFormat,
) -> Result<Vec<u8>, StorageFailure> {
    let permit = track.jobs.clone();
    let valid = Closure::<dyn Fn() -> bool>::new(move || !permit.is_closed());
    let surface = track.surface();
    let clock = track.clock_hz();
    let format = format.clone();
    let positions = track.impulse_positions().to_vec();
    let apply = Closure::<dyn FnMut(Uint8Array) -> JsValue>::new(move |current: Uint8Array| {
        let mut bytes = current.to_vec();
        match format.apply_track_snapshot(&mut bytes, surface, clock, &positions) {
            Ok(true) => Uint8Array::from(bytes.as_slice()).into(),
            Ok(false) => JsValue::NULL,
            Err(error) => JsValue::from_str(&error),
        }
    });
    let promise = write_host_track(
        binding.file,
        binding.revision,
        apply.as_ref().unchecked_ref(),
        valid.as_ref().unchecked_ref(),
    );
    let value = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .unwrap_or_else(|error| error);
    if value.is_object() && !Array::is_array(&value) {
        if Reflect::get(&value, &"accessLost".into())
            .ok()
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            binding.update.writable = false;
        }
        if Reflect::get(&value, &"unknown".into())
            .ok()
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            binding.revision = -1.0;
        }
    }
    let Poll::Ready(result) = response(value) else {
        return Err(StorageFailure::unpublished(
            "Publish disk recording",
            "Missing browser storage response",
        ));
    };
    let result = result.map(|response| {
        binding.revision = response.get(2).as_f64().unwrap_or(binding.revision);
        Uint8Array::new(&response.get(0)).to_vec()
    });
    PAGE_RESERVATIONS.with_borrow_mut(|reservations| {
        if let Some(reserved) = reservations
            .iter_mut()
            .find(|reservation| reservation.lease.ptr_eq(&binding.lease))
        {
            reserved.revision = binding.revision;
        }
    });
    result
}
